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
const LIST_DIRECTORY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(8);
const MAX_LIST_DIRECTORY_WORKERS: usize = 4;
static ACTIVE_LIST_DIRECTORY_WORKERS: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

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
        FsReq::Snapshot { .. } => FsResp::Snapshot {
            data: Vec::new(),
            width: 0,
            height: 0,
            locked: false,
        },
    }
}

fn mtime_ms(meta: &fs::Metadata) -> Option<u64> {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
}

#[cfg(windows)]
pub(crate) fn is_windows_system_profile(p: &Path) -> bool {
    let low = p.to_string_lossy().to_lowercase();
    low.contains("\\systemprofile")
        || low.contains("\\localservice")
        || low.contains("\\networkservice")
}

/// 返回当前活跃交互用户的家目录：
/// 当 Windows 被控端以 `LocalSystem` 系统服务运行时，`dirs::home_dir()` 会落在
/// `C:\WINDOWS\system32\config\systemprofile`；此时通过活动控制台会话令牌查询真实登录用户的
/// Profile 目录（失败时回退扫描 `C:\Users` 下最近的真实用户目录），让远端终端和资源管理器默认进入用户目录。
pub(crate) fn active_user_home_dir() -> Option<PathBuf> {
    let dir = dirs::home_dir();
    #[cfg(windows)]
    {
        let is_system_profile = dir
            .as_deref()
            .map(is_windows_system_profile)
            .unwrap_or(true);
        if is_system_profile {
            if let Some(real) = windows_active_console_profile() {
                return Some(real);
            }
            if let Some(real) = windows_fallback_users_dir() {
                return Some(real);
            }
        }
    }
    dir
}

/// 为 Windows 系统服务下的子终端进程构造当前活跃登录用户的完整 Unicode 环境变量块
///（包含真实的 `USERPROFILE`、`HOMEPATH`、`APPDATA`、用户 `PATH`，并补齐 `TERM`/`COLORTERM`），
/// 同时可选返回对应的用户主令牌供 `CreateProcessAsUserW` 使用。
#[cfg(windows)]
pub(crate) struct ActiveUserLaunchContext {
    pub token: windows::Win32::Foundation::HANDLE,
    /// 以双 NUL 结尾的 UTF-16 环境块，直接传给 `CreateProcessAsUserW` / `CreateProcessW`
    env_utf16: Vec<u16>,
}

#[cfg(windows)]
impl ActiveUserLaunchContext {
    pub fn env_ptr(&self) -> *const std::ffi::c_void {
        self.env_utf16.as_ptr() as *const std::ffi::c_void
    }

    /// 尝试查询当前活跃登录用户关联的 UAC 管理员提权令牌（`TokenLinkedToken`），
    /// 并复制为主令牌供 `CreateProcessAsUserW` 以「真实用户 + 管理员权限」启动终端；
    /// 调用方负责在不需要时 `CloseHandle`。
    pub fn duplicate_elevated_token(&self) -> Option<windows::Win32::Foundation::HANDLE> {
        use std::ffi::c_void;
        use windows::Win32::Foundation::{CloseHandle, HANDLE};
        use windows::Win32::Security::{
            DuplicateTokenEx, GetTokenInformation, SecurityImpersonation, TOKEN_ALL_ACCESS,
            TOKEN_LINKED_TOKEN, TokenLinkedToken, TokenPrimary,
        };
        unsafe {
            let mut linked = TOKEN_LINKED_TOKEN::default();
            let mut ret_len = 0u32;
            let ok = GetTokenInformation(
                self.token,
                TokenLinkedToken,
                Some(&mut linked as *mut _ as *mut c_void),
                std::mem::size_of::<TOKEN_LINKED_TOKEN>() as u32,
                &mut ret_len,
            )
            .is_ok();
            if !ok || linked.LinkedToken.is_invalid() || linked.LinkedToken.0.is_null() {
                return None;
            }
            let mut primary = HANDLE::default();
            let dup = DuplicateTokenEx(
                linked.LinkedToken,
                TOKEN_ALL_ACCESS,
                None,
                SecurityImpersonation,
                TokenPrimary,
                &mut primary,
            )
            .is_ok();
            let _ = CloseHandle(linked.LinkedToken);
            if dup && !primary.is_invalid() && !primary.0.is_null() {
                Some(primary)
            } else {
                None
            }
        }
    }
}

#[cfg(windows)]
impl Drop for ActiveUserLaunchContext {
    fn drop(&mut self) {
        if !self.token.is_invalid() && !self.token.0.is_null() {
            unsafe {
                let _ = windows::Win32::Foundation::CloseHandle(self.token);
            }
            self.token = windows::Win32::Foundation::HANDLE::default();
        }
    }
}

/// 将 Windows `CreateEnvironmentBlock` 返回的双 NUL 结尾 UTF-16 环境块复制为可编辑 `Vec<u16>`，
/// 并确保包含 `TERM=xterm-256color` 与 `COLORTERM=truecolor`，让 `codex` / `claude` 等 TUI CLI 识别真彩终端。
#[cfg(windows)]
unsafe fn clone_env_with_term_defaults(raw: *const u16) -> Vec<u16> {
    let mut entries: Vec<String> = Vec::new();
    let mut p = raw;
    loop {
        let mut len = 0usize;
        while unsafe { *p.add(len) } != 0 {
            len += 1;
        }
        if len == 0 {
            break;
        }
        let slice = unsafe { std::slice::from_raw_parts(p, len) };
        entries.push(String::from_utf16_lossy(slice));
        p = unsafe { p.add(len + 1) };
    }

    let has_term = entries.iter().any(|e| {
        e.split_once('=')
            .map(|(name, _)| name.eq_ignore_ascii_case("TERM"))
            .unwrap_or(false)
    });
    let has_colorterm = entries.iter().any(|e| {
        e.split_once('=')
            .map(|(name, _)| name.eq_ignore_ascii_case("COLORTERM"))
            .unwrap_or(false)
    });
    if !has_term {
        entries.push("TERM=xterm-256color".to_string());
    }
    if !has_colorterm {
        entries.push("COLORTERM=truecolor".to_string());
    }

    // Windows 要求环境块按键名（不区分大小写，按大写码点序）排序
    entries.sort_by(|a, b| {
        let key = |s: &str| {
            let split_at = if s.starts_with('=') {
                s[1..].find('=').map(|i| i + 1)
            } else {
                s.find('=')
            };
            split_at.map(|i| &s[..i]).unwrap_or(s).to_ascii_uppercase()
        };
        key(a).cmp(&key(b))
    });

    let mut out: Vec<u16> = Vec::new();
    for e in entries {
        out.extend(e.encode_utf16());
        out.push(0);
    }
    out.push(0);
    out
}

#[cfg(windows)]
pub(crate) fn active_user_launch_context() -> Option<ActiveUserLaunchContext> {
    // 仅在系统服务（--agent / systemprofile）环境下切换为活跃登录用户身份；
    // 普通用户态安装直接继承当前用户身份与环境即可。
    let is_sys = crate::winsvc::is_agent()
        || dirs::home_dir()
            .as_deref()
            .map(is_windows_system_profile)
            .unwrap_or(false);
    if !is_sys {
        return None;
    }

    use std::ffi::c_void;
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
    use windows::core::{PCSTR, PCWSTR};

    type GetActiveSessionFn = unsafe extern "system" fn() -> u32;
    type QueryUserTokenFn = unsafe extern "system" fn(u32, *mut HANDLE) -> i32;
    type CreateEnvBlockFn = unsafe extern "system" fn(*mut *mut c_void, HANDLE, i32) -> i32;
    type DestroyEnvBlockFn = unsafe extern "system" fn(*mut c_void) -> i32;

    unsafe {
        let k32: Vec<u16> = "kernel32.dll\0".encode_utf16().collect();
        let h_k32 = GetModuleHandleW(PCWSTR(k32.as_ptr())).ok()?;
        let get_sid: GetActiveSessionFn = std::mem::transmute(GetProcAddress(
            h_k32,
            PCSTR(b"WTSGetActiveConsoleSessionId\0".as_ptr()),
        )?);
        let sid = get_sid();
        if sid == 0xFFFF_FFFF {
            return None;
        }

        let wts: Vec<u16> = "wtsapi32.dll\0".encode_utf16().collect();
        let h_wts = LoadLibraryW(PCWSTR(wts.as_ptr())).ok()?;
        let query_token: QueryUserTokenFn = std::mem::transmute(GetProcAddress(
            h_wts,
            PCSTR(b"WTSQueryUserToken\0".as_ptr()),
        )?);

        let userenv: Vec<u16> = "userenv.dll\0".encode_utf16().collect();
        let h_userenv = LoadLibraryW(PCWSTR(userenv.as_ptr())).ok()?;
        let create_env: CreateEnvBlockFn = std::mem::transmute(GetProcAddress(
            h_userenv,
            PCSTR(b"CreateEnvironmentBlock\0".as_ptr()),
        )?);
        let destroy_env: DestroyEnvBlockFn = std::mem::transmute(GetProcAddress(
            h_userenv,
            PCSTR(b"DestroyEnvironmentBlock\0".as_ptr()),
        )?);

        let mut token = HANDLE::default();
        if query_token(sid, &mut token) == 0 || token.is_invalid() {
            return None;
        }
        let mut env_ptr: *mut c_void = std::ptr::null_mut();
        let ok = create_env(&mut env_ptr, token, 0) != 0;
        if !ok || env_ptr.is_null() {
            let _ = CloseHandle(token);
            return None;
        }
        let env_utf16 = clone_env_with_term_defaults(env_ptr as *const u16);
        let _ = destroy_env(env_ptr);
        Some(ActiveUserLaunchContext { token, env_utf16 })
    }
}

#[cfg(windows)]
fn windows_active_console_profile() -> Option<PathBuf> {
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
    use windows::core::{PCSTR, PCWSTR};

    type GetActiveSessionFn = unsafe extern "system" fn() -> u32;
    type QueryUserTokenFn = unsafe extern "system" fn(u32, *mut HANDLE) -> i32;
    type GetProfileDirFn = unsafe extern "system" fn(HANDLE, *mut u16, *mut u32) -> i32;

    unsafe {
        let k32: Vec<u16> = "kernel32.dll\0".encode_utf16().collect();
        let h_k32 = GetModuleHandleW(PCWSTR(k32.as_ptr())).ok()?;
        let get_sid: GetActiveSessionFn = std::mem::transmute(GetProcAddress(
            h_k32,
            PCSTR(b"WTSGetActiveConsoleSessionId\0".as_ptr()),
        )?);
        let sid = get_sid();
        if sid == 0xFFFF_FFFF {
            return None;
        }

        let wts: Vec<u16> = "wtsapi32.dll\0".encode_utf16().collect();
        let h_wts = LoadLibraryW(PCWSTR(wts.as_ptr())).ok()?;
        let query_token: QueryUserTokenFn = std::mem::transmute(GetProcAddress(
            h_wts,
            PCSTR(b"WTSQueryUserToken\0".as_ptr()),
        )?);

        let userenv: Vec<u16> = "userenv.dll\0".encode_utf16().collect();
        let h_userenv = LoadLibraryW(PCWSTR(userenv.as_ptr())).ok()?;
        let get_profile: GetProfileDirFn = std::mem::transmute(GetProcAddress(
            h_userenv,
            PCSTR(b"GetUserProfileDirectoryW\0".as_ptr()),
        )?);

        let mut token = HANDLE::default();
        if query_token(sid, &mut token) == 0 || token.is_invalid() {
            return None;
        }
        let mut buf = vec![0u16; 512];
        let mut len = buf.len() as u32;
        let ok = get_profile(token, buf.as_mut_ptr(), &mut len) != 0;
        let _ = CloseHandle(token);
        if !ok || len <= 1 {
            return None;
        }
        let end = buf
            .iter()
            .position(|&c| c == 0)
            .unwrap_or((len as usize).saturating_sub(1));
        let path = PathBuf::from(String::from_utf16_lossy(&buf[..end]));
        path.is_dir().then_some(path)
    }
}

#[cfg(windows)]
fn windows_fallback_users_dir() -> Option<PathBuf> {
    let users = Path::new("C:\\Users");
    let entries = fs::read_dir(users).ok()?;
    let mut best: Option<(std::time::SystemTime, PathBuf)> = None;
    for entry in entries.flatten() {
        let p = entry.path();
        if !p.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_lowercase();
        if matches!(
            name.as_str(),
            "public" | "default" | "default user" | "all users" | "defaultapppool"
        ) {
            continue;
        }
        // 优先选择带 Desktop 子目录的真实登录用户目录
        if !p.join("Desktop").is_dir() && !p.join("Downloads").is_dir() {
            continue;
        }
        let mtime = entry
            .metadata()
            .and_then(|m| m.modified())
            .unwrap_or(UNIX_EPOCH);
        if best.as_ref().map(|(t, _)| mtime > *t).unwrap_or(true) {
            best = Some((mtime, p));
        }
    }
    best.map(|(_, p)| p)
}

fn list_roots() -> FsResp {
    let mut roots: Vec<FsRoot> = Vec::new();
    let active_home = active_user_home_dir();
    let home = active_home
        .as_ref()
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

    let from_active = |sub: &str, fallback: Option<PathBuf>| {
        active_home
            .as_ref()
            .map(|h| h.join(sub))
            .filter(|p| p.is_dir())
            .or(fallback)
    };

    push_shortcut("Desktop", from_active("Desktop", dirs::desktop_dir()));
    push_shortcut("Downloads", from_active("Downloads", dirs::download_dir()));
    push_shortcut("Documents", from_active("Documents", dirs::document_dir()));
    push_shortcut("Home", active_home);

    #[cfg(target_os = "macos")]
    if let Ok(volumes) = fs::read_dir("/Volumes") {
        for volume in volumes.flatten() {
            let path = volume.path();
            if volume.file_type().is_ok_and(|ty| ty.is_dir()) {
                roots.push(FsRoot {
                    label: volume.file_name().to_string_lossy().into_owned(),
                    path: path.to_string_lossy().into_owned(),
                    kind: "drive".to_string(),
                });
            }
        }
    }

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
    let (resolved_target, entries) = match read_directory_with_timeout(target) {
        Ok(result) => result,
        Err(e) => {
            return FsResp::Err {
                message: format!("{}: {e}", target.display()),
            };
        }
    };

    let parent = compute_parent(&resolved_target);
    FsResp::Listing {
        path: path_str,
        parent,
        entries,
    }
}

struct ListingWorkerPermit;

impl ListingWorkerPermit {
    fn acquire() -> std::io::Result<Self> {
        use std::sync::atomic::Ordering;

        let mut active = ACTIVE_LIST_DIRECTORY_WORKERS.load(Ordering::Relaxed);
        loop {
            if active >= MAX_LIST_DIRECTORY_WORKERS {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::WouldBlock,
                    "too many directory scans are still running",
                ));
            }
            match ACTIVE_LIST_DIRECTORY_WORKERS.compare_exchange_weak(
                active,
                active + 1,
                Ordering::AcqRel,
                Ordering::Relaxed,
            ) {
                Ok(_) => return Ok(Self),
                Err(current) => active = current,
            }
        }
    }
}

impl Drop for ListingWorkerPermit {
    fn drop(&mut self) {
        ACTIVE_LIST_DIRECTORY_WORKERS.fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
    }
}

fn read_directory_with_timeout(target: &Path) -> std::io::Result<(PathBuf, Vec<FsEntry>)> {
    let target = target.to_path_buf();
    let permit = ListingWorkerPermit::acquire()?;
    let (sender, receiver) = std::sync::mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("directory-listing".to_string())
        .spawn(move || {
            let _permit = permit;
            #[cfg(unix)]
            let resolved_target = std::fs::canonicalize(&target).unwrap_or(target);
            #[cfg(not(unix))]
            let resolved_target = target;
            let result =
                read_directory_entries(&resolved_target).map(|entries| (resolved_target, entries));
            let _ = sender.send(result);
        })?;
    match receiver.recv_timeout(LIST_DIRECTORY_TIMEOUT) {
        Ok(result) => result,
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => Err(std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            "directory scan exceeded the time limit",
        )),
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
            Err(std::io::Error::other("directory scan worker failed"))
        }
    }
}

fn read_directory_entries(target: &Path) -> std::io::Result<Vec<FsEntry>> {
    let rd = match fs::read_dir(target) {
        Ok(r) => r,
        Err(e) => return Err(e),
    };

    let mut entries: Vec<FsEntry> = Vec::new();
    for item in rd {
        if entries.len() >= MAX_LIST_ENTRIES {
            break;
        }
        let Ok(item) = item else {
            continue;
        };
        let p = item.path();
        let name = item.file_name().to_string_lossy().to_string();
        let file_type = item.file_type().ok();
        // macOS exposes directories such as /tmp and /var through symbolic links.
        // fs::metadata follows symlinks and also populates directory mtime consistently with Windows.
        #[cfg(unix)]
        let meta = fs::metadata(&p).ok();
        #[cfg(not(unix))]
        let meta = item.metadata().ok();
        let is_dir = meta
            .as_ref()
            .map(|m| m.is_dir())
            .or_else(|| file_type.as_ref().map(|ft| ft.is_dir()))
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

    Ok(entries)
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

fn delete_path(path_str: &str) -> FsResp {
    let p = Path::new(path_str);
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

    #[cfg(unix)]
    #[test]
    fn directory_symlinks_can_be_opened_and_removed_as_links() {
        let tmp = tempfile::tempdir().unwrap();
        let target = tmp.path().join("folder");
        let alias = tmp.path().join("shortcut");
        fs::create_dir(&target).unwrap();
        fs::write(target.join("file"), b"contents").unwrap();
        std::os::unix::fs::symlink(&target, &alias).unwrap();
        let FsResp::Listing { entries, .. } = list_dir(tmp.path().to_str().unwrap()) else {
            panic!("list")
        };
        assert!(
            entries
                .iter()
                .any(|entry| entry.name == "shortcut" && entry.is_dir)
        );
        let FsResp::Listing { entries, .. } = list_dir(alias.to_str().unwrap()) else {
            panic!("open link")
        };
        assert_eq!(entries[0].name, "file");
        assert!(matches!(
            delete_path(alias.to_str().unwrap()),
            FsResp::Ok { .. }
        ));
        assert_eq!(fs::read(target.join("file")).unwrap(), b"contents");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn mac_roots_and_permission_errors_use_the_current_user() {
        use std::os::unix::fs::PermissionsExt;

        let FsResp::Roots { roots, home, sep } = list_roots() else {
            panic!("expected Unix file-system roots");
        };
        assert_eq!(sep, "/");
        assert!(
            roots
                .iter()
                .any(|root| root.kind == "drive" && root.path == "/")
        );
        assert!(!home.is_empty() && Path::new(&home).is_absolute());
        assert!(
            roots
                .iter()
                .any(|root| root.kind == "shortcut" && root.label == "Home" && root.path == home)
        );
        assert_eq!(compute_parent(Path::new("/")), None);

        // Hosted macOS runners run as an ordinary user. Skip the permission
        // assertion if a locally configured test process is the superuser.
        if unsafe { libc::geteuid() } == 0 {
            return;
        }
        let temp = tempfile::tempdir().expect("create isolated test directory");
        let protected = temp.path().join("protected");
        fs::create_dir(&protected).expect("create protected test directory");
        fs::set_permissions(&protected, fs::Permissions::from_mode(0)).unwrap();
        let result = list_dir(protected.to_str().expect("UTF-8 temporary path"));
        fs::set_permissions(&protected, fs::Permissions::from_mode(0o700)).unwrap();
        let FsResp::Err { message } = result else {
            panic!("an inaccessible directory must return its filesystem error");
        };
        assert!(message.contains("Permission denied"), "{message}");
    }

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
