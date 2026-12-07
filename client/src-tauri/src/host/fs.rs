//! 远端文件系统浏览与读写（资源管理器、任意路径文件/文件夹访问与常见格式预览的数据来源）。
//!
//! 所有阻塞磁盘操作都在 `tokio::task::spawn_blocking` 中执行，绝不阻塞会话事件循环。

use std::fs::{self, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use airhand_proto::remote::{FS_MAX_CHUNK, FsEntry, FsReq, FsResp, FsRoot};

/// 最多返回多少条目录项，防止超大目录撑爆单帧 `MAX_BULK_MSG`
const MAX_LIST_ENTRIES: usize = 4000;

pub fn handle_fs(req: FsReq) -> FsResp {
    match req {
        FsReq::Roots => list_roots(),
        FsReq::List { path } => list_dir(&path),
        FsReq::Read { path, offset, len } => read_chunk(&path, offset, len),
        FsReq::Write {
            path,
            offset,
            data,
            truncate,
        } => write_chunk(&path, offset, &data, truncate),
        FsReq::Mkdir { path } => make_dir(&path),
        FsReq::Delete { path } => delete_path(&path),
        FsReq::Rename { from, to } => rename_path(&from, &to),
    }
}

fn mtime_ms(meta: &fs::Metadata) -> Option<u64> {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
}

fn list_roots() -> FsResp {
    let mut roots: Vec<FsRoot> = Vec::new();
    let home = dirs::home_dir()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();

    let mut push_shortcut = |label: &str, dir: Option<PathBuf>| {
        if let Some(p) = dir
            && p.exists()
        {
            roots.push(FsRoot {
                label: label.to_string(),
                path: p.to_string_lossy().to_string(),
                kind: "shortcut".to_string(),
            });
        }
    };

    push_shortcut("Desktop", dirs::desktop_dir());
    push_shortcut("Downloads", dirs::download_dir());
    push_shortcut("Documents", dirs::document_dir());
    push_shortcut("Home", dirs::home_dir());

    #[cfg(windows)]
    {
        for drive in windows_drives() {
            roots.push(FsRoot {
                label: drive.clone(),
                path: drive,
                kind: "drive".to_string(),
            });
        }
        FsResp::Roots {
            roots,
            home,
            sep: "\\".to_string(),
        }
    }

    #[cfg(not(windows))]
    {
        roots.push(FsRoot {
            label: "/".to_string(),
            path: "/".to_string(),
            kind: "drive".to_string(),
        });
        FsResp::Roots {
            roots,
            home,
            sep: "/".to_string(),
        }
    }
}

#[cfg(windows)]
fn windows_drives() -> Vec<String> {
    use windows::Win32::Storage::FileSystem::GetLogicalDrives;
    let mask = unsafe { GetLogicalDrives() };
    let mut out = Vec::new();
    for i in 0..26u8 {
        if (mask & (1u32 << i)) != 0 {
            let letter = (b'A' + i) as char;
            out.push(format!("{letter}:\\"));
        }
    }
    out
}

fn normalize_list_path(raw: &str) -> String {
    let trimmed = raw.trim();
    #[cfg(windows)]
    {
        if trimmed.len() == 2 && trimmed.as_bytes()[1] == b':' {
            return format!("{trimmed}\\");
        }
    }
    trimmed.to_string()
}

fn list_dir(raw_path: &str) -> FsResp {
    let path_str = normalize_list_path(raw_path);

    // 空路径：Windows 返回所有盘符列表，类 Unix 列出根目录 `/`
    if path_str.is_empty() {
        #[cfg(windows)]
        {
            let entries = windows_drives()
                .into_iter()
                .map(|d| FsEntry {
                    name: d.clone(),
                    path: d,
                    is_dir: true,
                    size: 0,
                    mtime: None,
                })
                .collect();
            return FsResp::Listing {
                path: String::new(),
                parent: None,
                entries,
            };
        }
        #[cfg(not(windows))]
        {
            return list_dir("/");
        }
    }

    let target = Path::new(&path_str);
    let rd = match fs::read_dir(target) {
        Ok(r) => r,
        Err(e) => {
            return FsResp::Err {
                message: format!("{path_str}: {e}"),
            };
        }
    };

    let mut entries: Vec<FsEntry> = Vec::new();
    for item in rd.flatten() {
        if entries.len() >= MAX_LIST_ENTRIES {
            break;
        }
        let p = item.path();
        let name = item.file_name().to_string_lossy().to_string();
        let meta = item.metadata().ok();
        let is_dir = meta
            .as_ref()
            .map(|m| m.is_dir())
            .or_else(|| item.file_type().ok().map(|ft| ft.is_dir()))
            .unwrap_or(false);
        let size = if is_dir {
            0
        } else {
            meta.as_ref().map_or(0, |m| m.len())
        };
        let mtime = meta.as_ref().and_then(mtime_ms);
        entries.push(FsEntry {
            name,
            path: p.to_string_lossy().to_string(),
            is_dir,
            size,
            mtime,
        });
    }

    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });

    let parent = compute_parent(target);
    FsResp::Listing {
        path: path_str,
        parent,
        entries,
    }
}

fn compute_parent(path: &Path) -> Option<String> {
    if let Some(p) = path.parent() {
        let s = p.to_string_lossy().to_string();
        if !s.is_empty() && s != path.to_string_lossy() {
            return Some(s);
        }
    }
    #[cfg(windows)]
    {
        // 在 `C:\` 根目录点上一级回到「此电脑（盘符列表）」
        if !path.as_os_str().is_empty() {
            return Some(String::new());
        }
    }
    None
}

fn read_chunk(path_str: &str, offset: u64, len: u32) -> FsResp {
    let want = (len as usize).clamp(1, FS_MAX_CHUNK);
    let mut file = match fs::File::open(path_str) {
        Ok(f) => f,
        Err(e) => {
            return FsResp::Err {
                message: format!("{path_str}: {e}"),
            };
        }
    };
    let total = file.metadata().map(|m| m.len()).unwrap_or(0);
    if offset >= total {
        return FsResp::Data {
            data: Vec::new(),
            offset,
            total,
            eof: true,
        };
    }
    if let Err(e) = file.seek(SeekFrom::Start(offset)) {
        return FsResp::Err {
            message: format!("seek failed: {e}"),
        };
    }
    let to_read = want.min((total - offset) as usize);
    let mut buf = vec![0u8; to_read];
    let mut filled = 0;
    while filled < to_read {
        match file.read(&mut buf[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => {
                return FsResp::Err {
                    message: format!("read failed: {e}"),
                };
            }
        }
    }
    buf.truncate(filled);
    let eof = offset + filled as u64 >= total || filled == 0;
    FsResp::Data {
        data: buf,
        offset,
        total,
        eof,
    }
}

fn write_chunk(path_str: &str, offset: u64, data: &[u8], truncate: bool) -> FsResp {
    if data.len() > FS_MAX_CHUNK {
        return FsResp::Err {
            message: "chunk exceeds maximum size".to_string(),
        };
    }
    let path = Path::new(path_str);
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
        && !parent.exists()
        && let Err(e) = fs::create_dir_all(parent)
    {
        return FsResp::Err {
            message: format!("create parent dir failed: {e}"),
        };
    }
    let mut file = match OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(truncate && offset == 0)
        .open(path)
    {
        Ok(f) => f,
        Err(e) => {
            return FsResp::Err {
                message: format!("{path_str}: {e}"),
            };
        }
    };
    if offset > 0
        && let Err(e) = file.seek(SeekFrom::Start(offset))
    {
        return FsResp::Err {
            message: format!("seek failed: {e}"),
        };
    }
    if let Err(e) = file.write_all(data) {
        return FsResp::Err {
            message: format!("write failed: {e}"),
        };
    }
    FsResp::Ok {
        written: data.len() as u64,
    }
}

fn make_dir(path_str: &str) -> FsResp {
    match fs::create_dir_all(path_str) {
        Ok(()) => FsResp::Ok { written: 0 },
        Err(e) => FsResp::Err {
            message: format!("{path_str}: {e}"),
        },
    }
}

fn is_protected_root_path(path: &Path) -> bool {
    let trimmed = path.to_string_lossy().trim().to_string();
    if trimmed.is_empty() {
        return true;
    }
    // 拦截根目录（如 `/`、`C:\`、`\\server\share`）防止误删整盘
    path.parent().is_none()
}

fn delete_path(path_str: &str) -> FsResp {
    let p = Path::new(path_str);
    if is_protected_root_path(p) {
        return FsResp::Err {
            message: format!("refusing to delete root path: {path_str}"),
        };
    }
    let res = match fs::symlink_metadata(p) {
        Ok(m) if m.is_dir() => fs::remove_dir_all(p),
        Ok(_) => fs::remove_file(p),
        Err(e) => Err(e),
    };
    match res {
        Ok(()) => FsResp::Ok { written: 0 },
        Err(e) => FsResp::Err {
            message: format!("{path_str}: {e}"),
        },
    }
}

fn rename_path(from: &str, to: &str) -> FsResp {
    match fs::rename(from, to) {
        Ok(()) => FsResp::Ok { written: 0 },
        Err(e) => FsResp::Err {
            message: format!("{e}"),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fs_write_read_list_rename_delete_roundtrip() {
        let dir = std::env::temp_dir().join(format!("airhand_fs_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        assert!(matches!(
            handle_fs(FsReq::Mkdir {
                path: dir.to_string_lossy().to_string()
            }),
            FsResp::Ok { .. }
        ));
        let file = dir.join("sample.txt");
        let file_s = file.to_string_lossy().to_string();
        assert!(matches!(
            handle_fs(FsReq::Write {
                path: file_s.clone(),
                offset: 0,
                data: b"hello ".to_vec(),
                truncate: true,
            }),
            FsResp::Ok { written: 6 }
        ));
        assert!(matches!(
            handle_fs(FsReq::Write {
                path: file_s.clone(),
                offset: 6,
                data: b"airhand".to_vec(),
                truncate: false,
            }),
            FsResp::Ok { written: 7 }
        ));
        match handle_fs(FsReq::Read {
            path: file_s.clone(),
            offset: 0,
            len: 64,
        }) {
            FsResp::Data {
                data, total, eof, ..
            } => {
                assert_eq!(data, b"hello airhand");
                assert_eq!(total, 13);
                assert!(eof);
            }
            other => panic!("unexpected: {other:?}"),
        }
        match handle_fs(FsReq::List {
            path: dir.to_string_lossy().to_string(),
        }) {
            FsResp::Listing { entries, .. } => {
                assert_eq!(entries.len(), 1);
                assert_eq!(entries[0].name, "sample.txt");
                assert_eq!(entries[0].size, 13);
            }
            other => panic!("unexpected: {other:?}"),
        }
        let renamed = dir.join("renamed.txt").to_string_lossy().to_string();
        assert!(matches!(
            handle_fs(FsReq::Rename {
                from: file_s,
                to: renamed.clone(),
            }),
            FsResp::Ok { .. }
        ));
        assert!(matches!(
            handle_fs(FsReq::Delete {
                path: dir.to_string_lossy().to_string(),
            }),
            FsResp::Ok { .. }
        ));
    }
}
