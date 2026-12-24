//! 统一接收底座（DropSink）：运行于用户态托盘进程（非服务模式则在主进程）。
//!
//! * 负责场景一（ScanDrop）与场景二（Pad 相机直传）的智能分流、安全落盘、EXIF 转正、
//!   位图防爆（≤ 25 MiB 且 ≤ 25 MP）、高危可执行文件隔离、防剪贴板回环与临时图滚动清理；
//! * 本机最近 5 条记录仅驻留内存，绝不自动同步给对端。

use std::collections::VecDeque;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
#[cfg(not(target_os = "ios"))]
use image::ImageReader;
use serde::Serialize;
use tracing::{debug, info, warn};

const MAX_BITMAP_BYTES: u64 = 25 * 1024 * 1024;
const MAX_BITMAP_PIXELS: u64 = 25_000_000;
const MAX_RECORDS: usize = 20;
const CLEANUP_INTERVAL: Duration = Duration::from_secs(6 * 3600);

const DANGEROUS_EXTS: &[&str] = &[
    "exe", "bat", "cmd", "ps1", "vbs", "msi", "dmg", "pkg", "sh", "appimage",
];

static LAST_DROP_SEQ: AtomicU64 = AtomicU64::new(u64::MAX);
static NEXT_RECORD_ID: AtomicU64 = AtomicU64::new(1);

pub fn record_last_drop_seq(seq: u32) {
    LAST_DROP_SEQ.store(u64::from(seq), Ordering::Release);
}

pub fn is_last_drop_seq(seq: u32) -> bool {
    LAST_DROP_SEQ.load(Ordering::Acquire) == u64::from(seq)
}

#[derive(Clone, Default)]
pub struct PlatformHooks {
    pub mark_text_synced: Option<fn(u64)>,
    pub inject_paste: Option<fn()>,
    pub notify: Option<fn(&str, &str, bool)>,
    pub on_records_changed: Option<fn()>,
}

fn hooks_cell() -> &'static Mutex<PlatformHooks> {
    static HOOKS: OnceLock<Mutex<PlatformHooks>> = OnceLock::new();
    HOOKS.get_or_init(Mutex::default)
}

pub fn set_hooks(hooks: PlatformHooks) {
    *hooks_cell().lock().unwrap() = hooks;
}

fn get_hooks() -> PlatformHooks {
    hooks_cell().lock().unwrap().clone()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum DropKind {
    Url,
    Text,
    Image,
    File,
    Dangerous,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DropRecord {
    pub id: u64,
    pub kind: DropKind,
    pub title: String,
    pub preview: String,
    pub path: Option<String>,
    pub url: Option<String>,
    pub dangerous: bool,
    pub outgoing: bool,
    pub timestamp_ms: u64,
}

fn records_store() -> &'static Mutex<VecDeque<DropRecord>> {
    static RECORDS: OnceLock<Mutex<VecDeque<DropRecord>>> = OnceLock::new();
    RECORDS.get_or_init(Mutex::default)
}

pub fn recent_records() -> Vec<DropRecord> {
    records_store()
        .lock()
        .unwrap()
        .iter()
        .cloned()
        .collect()
}

pub fn clear_records() {
    {
        let mut store = records_store().lock().unwrap();
        if store.is_empty() {
            return;
        }
        store.clear();
    }
    if let Some(cb) = get_hooks().on_records_changed {
        cb();
    }
}

pub fn remove_record(id: u64) -> bool {
    let removed = {
        let mut store = records_store().lock().unwrap();
        let before = store.len();
        store.retain(|r| r.id != id);
        store.len() != before
    };
    if removed && let Some(cb) = get_hooks().on_records_changed {
        cb();
    }
    removed
}

pub fn record_outgoing(
    kind: DropKind,
    title: String,
    preview: String,
    path: Option<PathBuf>,
    url: Option<String>,
) {
    push_record_inner(kind, title, preview, path, url, false, true);
}

fn push_record(
    kind: DropKind,
    title: String,
    preview: String,
    path: Option<PathBuf>,
    url: Option<String>,
    dangerous: bool,
) {
    push_record_inner(kind, title, preview, path, url, dangerous, false);
}

fn push_record_inner(
    kind: DropKind,
    title: String,
    preview: String,
    path: Option<PathBuf>,
    url: Option<String>,
    dangerous: bool,
    outgoing: bool,
) {
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let rec = DropRecord {
        id: NEXT_RECORD_ID.fetch_add(1, Ordering::Relaxed),
        kind,
        title,
        preview,
        path: path.map(|p| p.to_string_lossy().into_owned()),
        url,
        dangerous,
        outgoing,
        timestamp_ms: now_ms,
    };
    {
        let mut store = records_store().lock().unwrap();
        store.push_front(rec);
        while store.len() > MAX_RECORDS {
            store.pop_back();
        }
    }
    if let Some(cb) = get_hooks().on_records_changed {
        cb();
    }
}

fn notify_user(title: &str, body: &str, dangerous: bool) {
    if let Some(cb) = get_hooks().notify {
        cb(title, body, dangerous);
    }
}

#[cfg(not(target_os = "ios"))]
fn mark_text_synced(text: &str) {
    let h = crate::clipboard::text_hash(text);
    crate::clipboard::mark_hash_synced(h);
    if let Some(cb) = get_hooks().mark_text_synced {
        cb(h);
    }
}

#[cfg(not(target_os = "ios"))]
fn trigger_auto_paste() {
    if is_screen_locked() {
        debug!("skipping auto-paste because the desktop is locked");
        return;
    }
    if let Some(cb) = get_hooks().inject_paste {
        cb();
    } else {
        crate::host::input::inject_paste();
    }
}

fn is_screen_locked() -> bool {
    #[cfg(windows)]
    {
        use windows::Win32::System::StationsAndDesktops::{
            CloseDesktop, OpenInputDesktop, DESKTOP_ACCESS_FLAGS,
        };
        unsafe {
            match OpenInputDesktop(Default::default(), false, DESKTOP_ACCESS_FLAGS(0x0001)) {
                Ok(h) => {
                    let _ = CloseDesktop(h);
                    false
                }
                Err(_) => true,
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        crate::host::macos::screen_locked().unwrap_or(false)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        false
    }
}

#[cfg(target_os = "ios")]
pub fn downloads_root() -> PathBuf {
    dirs::document_dir().expect("iOS application Documents directory").join("Yunshu")
}

#[cfg(not(target_os = "ios"))]
pub fn downloads_root() -> PathBuf {
    dirs::download_dir()
        .or_else(dirs::home_dir)
        .unwrap_or_else(std::env::temp_dir)
        .join("Yunshu")
}

pub fn temp_root() -> PathBuf {
    downloads_root().join("tmp")
}

/// 将内存文件/剪贴板截图写入临时目录并返回路径（供远控直传读取，并由临时目录滚动清理）
pub fn stage_outgoing_temp_file(raw_name: &str, data: &[u8]) -> Result<PathBuf> {
    let dest = allocate_unique_path(&temp_root(), raw_name)?;
    fs::write(&dest, data).with_context(|| format!("can't write {}", dest.display()))?;
    Ok(dest)
}

pub fn is_pure_url(text: &str) -> bool {
    let t = text.trim();
    !t.is_empty()
        && !t.contains('\n')
        && !t.contains('\r')
        && !t.chars().any(char::is_whitespace)
        && (t.starts_with("http://") || t.starts_with("https://"))
}

pub fn is_dangerous_filename(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    let Some((_, ext)) = lower.rsplit_once('.') else {
        return false;
    };
    DANGEROUS_EXTS.contains(&ext)
}

pub fn is_supported_image_name(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    let Some((_, ext)) = lower.rsplit_once('.') else {
        return false;
    };
    matches!(ext, "png" | "jpg" | "jpeg" | "webp")
}

/// 过滤路径穿越、非法字符与空白，确保只产生单段安全文件名。
pub fn sanitize_filename(raw: &str) -> String {
    let last = raw
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(raw)
        .trim();
    let cleaned: String = last
        .chars()
        .map(|c| match c {
            '\0' | '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c if c.is_control() => '_',
            _ => c,
        })
        .collect();
    let trimmed = cleaned.trim_matches(['.', ' ']);
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        "file".to_string()
    } else {
        trimmed.to_string()
    }
}

/// 在 `dir` 下分配不重名且防穿越的落盘路径（若已存在则自动追加 ` (1)`、` (2)`）。
pub fn allocate_unique_path(dir: &Path, raw_name: &str) -> Result<PathBuf> {
    fs::create_dir_all(dir).with_context(|| format!("can't create {}", dir.display()))?;
    let safe = sanitize_filename(raw_name);
    let candidate = dir.join(&safe);
    if !candidate.exists() {
        return Ok(candidate);
    }
    let (stem, ext) = match safe.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s.to_string(), Some(e.to_string())),
        _ => (safe, None),
    };
    for i in 1..=9999u32 {
        let name = match &ext {
            Some(e) => format!("{stem} ({i}).{e}"),
            None => format!("{stem} ({i})"),
        };
        let p = dir.join(name);
        if !p.exists() {
            return Ok(p);
        }
    }
    anyhow::bail!("too many duplicate files in {}", dir.display())
}

pub fn target_dir_for_item(name: &str, batch_dir: Option<&str>, _from_scandrop: bool) -> PathBuf {
    let root = downloads_root();
    if let Some(batch) = batch_dir.filter(|s| !s.trim().is_empty()) {
        return root.join(sanitize_filename(batch));
    }
    #[cfg(not(target_os = "ios"))]
    if is_supported_image_name(name) && !is_dangerous_filename(name) {
        return temp_root();
    }
    #[cfg(target_os = "ios")]
    let _ = name;
    root
}

fn preview_chars(s: &str, max_chars: usize) -> String {
    let compact: String = s
        .chars()
        .map(|c| if c == '\n' || c == '\r' || c == '\t' { ' ' } else { c })
        .take(max_chars + 1)
        .collect();
    if compact.chars().count() > max_chars {
        let head: String = compact.chars().take(max_chars).collect();
        format!("{head}…")
    } else {
        compact
    }
}

/// 接收文本 / URL（不落盘，写剪贴板前提前登记防回环哈希）。
#[cfg(not(target_os = "ios"))]
pub fn ingest_text(text: &str, auto_paste: bool) -> Result<()> {
    let trimmed = text.trim();
    if is_pure_url(trimmed) {
        mark_text_synced(trimmed);
        crate::clipboard::set_text(trimmed).context("write URL to clipboard")?;
        let preview = preview_chars(trimmed, 48);
        push_record(
            DropKind::Url,
            "链接已复制".to_string(),
            preview.clone(),
            None,
            Some(trimmed.to_string()),
            false,
        );
        notify_user("AirHand", &format!("已复制链接：{preview}"), false);
    } else {
        mark_text_synced(text);
        crate::clipboard::set_text(text).context("write text to clipboard")?;
        let preview = preview_chars(text, 24);
        push_record(
            DropKind::Text,
            "文本已复制".to_string(),
            preview.clone(),
            None,
            None,
            false,
        );
        notify_user("AirHand", &format!("已复制：{preview}"), false);
    }
    if auto_paste {
        trigger_auto_paste();
    }
    Ok(())
}

#[derive(Debug, Clone)]
pub struct ReceivedFile {
    pub name: String,
    pub path: PathBuf,
    pub size: u64,
}

#[cfg(target_os = "ios")]
fn format_size(size: u64) -> String {
    if size < 1024 {
        format!("{size} B")
    } else if size < 1024 * 1024 {
        format!("{:.1} KB", size as f64 / 1024.0)
    } else if size < 1024 * 1024 * 1024 {
        format!("{:.1} MB", size as f64 / (1024.0 * 1024.0))
    } else {
        format!("{:.2} GB", size as f64 / (1024.0 * 1024.0 * 1024.0))
    }
}

#[cfg(target_os = "ios")]
pub fn ingest_saved_files(files: Vec<ReceivedFile>, _: bool) -> Result<()> {
    for file in files {
        let dangerous = is_dangerous_filename(&file.name);
        let kind = if dangerous {
            DropKind::Dangerous
        } else if is_supported_image_name(&file.name) {
            DropKind::Image
        } else {
            DropKind::File
        };
        push_record(kind, file.name, format_size(file.size), Some(file.path), None, dangerous);
    }
    Ok(())
}

#[cfg(target_os = "ios")]
pub fn ingest_text(text: &str, _: bool) -> Result<()> {
    let trimmed = text.trim();
    crate::ios::write_clipboard_text(if is_pure_url(trimmed) { trimmed } else { text });
    if is_pure_url(trimmed) {
        push_record(
            DropKind::Url,
            preview_chars(trimmed, 48),
            trimmed.to_owned(),
            None,
            Some(trimmed.to_owned()),
            false,
        );
    } else {
        push_record(
            DropKind::Text,
            preview_chars(text, 48),
            text.to_owned(),
            None,
            None,
            false,
        );
    }
    Ok(())
}

/// 接收已安全落盘的一批文件/图片，执行智能分流、EXIF 转正、位图防爆、高危隔离与剪贴板写入。
#[cfg(not(target_os = "ios"))]
pub fn ingest_saved_files(files: Vec<ReceivedFile>, auto_paste: bool) -> Result<()> {
    if files.is_empty() {
        return Ok(());
    }
    let mut dangerous_files = Vec::new();
    let mut safe_files = Vec::new();
    for f in files {
        if is_dangerous_filename(&f.name) {
            dangerous_files.push(f);
        } else {
            safe_files.push(f);
        }
    }

    for df in &dangerous_files {
        push_record(
            DropKind::Dangerous,
            df.name.clone(),
            "已保存可执行文件，未自动打开".to_string(),
            Some(df.path.clone()),
            None,
            true,
        );
        notify_user(
            "AirHand安全提示",
            &format!("已保存可执行文件 {}，未写入剪贴板且未自动打开", df.name),
            true,
        );
    }

    if safe_files.is_empty() {
        return Ok(());
    }

    // 单张常见图片尝试走位图（≤ 25 MiB 且 ≤ 25 MP）；超限或多文件统一写文件引用
    if safe_files.len() == 1 && is_supported_image_name(&safe_files[0].name) {
        let img_file = &safe_files[0];
        match try_write_bitmap(&img_file.path, img_file.size) {
            Ok(true) => {
                push_record(
                    DropKind::Image,
                    img_file.name.clone(),
                    "图片已复制到剪贴板".to_string(),
                    Some(img_file.path.clone()),
                    None,
                    false,
                );
                notify_user("AirHand", &format!("图片已复制：{}", img_file.name), false);
                if auto_paste && dangerous_files.is_empty() {
                    trigger_auto_paste();
                }
                return Ok(());
            }
            Ok(false) => {
                // 超限降级写文件引用
                let paths = vec![img_file.path.clone()];
                let seq = crate::clipboard::set_local_files(&paths)?;
                record_last_drop_seq(seq);
                push_record(
                    DropKind::Image,
                    img_file.name.clone(),
                    "已落盘并复制文件引用".to_string(),
                    Some(img_file.path.clone()),
                    None,
                    false,
                );
                notify_user(
                    "AirHand",
                    &format!("{} 已落盘并复制文件引用", img_file.name),
                    false,
                );
                if auto_paste && dangerous_files.is_empty() {
                    trigger_auto_paste();
                }
                return Ok(());
            }
            Err(e) => {
                warn!(path = %img_file.path.display(), "image decode failed, falling back to file drop: {e:#}");
            }
        }
    }

    let paths: Vec<PathBuf> = safe_files.iter().map(|f| f.path.clone()).collect();
    let seq = crate::clipboard::set_local_files(&paths)?;
    record_last_drop_seq(seq);
    let summary = if safe_files.len() == 1 {
        safe_files[0].name.clone()
    } else {
        format!("{} 等 {} 个文件", safe_files[0].name, safe_files.len())
    };
    push_record(
        DropKind::File,
        summary.clone(),
        "已保存到下载目录并复制文件引用".to_string(),
        Some(safe_files[0].path.clone()),
        None,
        false,
    );
    notify_user("AirHand", &format!("已保存并复制：{summary}"), false);
    if auto_paste && dangerous_files.is_empty() {
        trigger_auto_paste();
    }
    Ok(())
}

/// 若图片 ≤ 25 MiB 且 ≤ 25 MP，按 EXIF 方向转正后写入剪贴板位图并返回 `Ok(true)`；超限返回 `Ok(false)`。
#[cfg(not(target_os = "ios"))]
fn try_write_bitmap(path: &Path, size_bytes: u64) -> Result<bool> {
    if size_bytes > MAX_BITMAP_BYTES {
        return Ok(false);
    }
    let reader = ImageReader::open(path)?.with_guessed_format()?;
    let (w, h) = reader.into_dimensions()?;
    if u64::from(w) * u64::from(h) > MAX_BITMAP_PIXELS {
        return Ok(false);
    }
    let mut img = ImageReader::open(path)?.with_guessed_format()?.decode()?;
    let orientation = read_exif_orientation(path).unwrap_or(1);
    img = apply_exif_orientation(img, orientation);
    let rgba = img.into_rgba8();
    let (rw, rh) = rgba.dimensions();
    crate::clipboard::set_image_rgba(rw as usize, rh as usize, rgba.into_raw())?;
    Ok(true)
}

#[cfg(not(target_os = "ios"))]
fn apply_exif_orientation(img: image::DynamicImage, orientation: u16) -> image::DynamicImage {
    match orientation {
        2 => img.fliph(),
        3 => img.rotate180(),
        4 => img.flipv(),
        5 => img.rotate90().fliph(),
        6 => img.rotate90(),
        7 => img.rotate270().fliph(),
        8 => img.rotate270(),
        _ => img,
    }
}

/// 轻量 JPEG EXIF Orientation (Tag 0x0112) 读取，不引入额外重型依赖。
pub fn read_exif_orientation(path: &Path) -> Option<u16> {
    let mut f = File::open(path).ok()?;
    let mut head = [0u8; 2];
    f.read_exact(&mut head).ok()?;
    if head != [0xFF, 0xD8] {
        return None;
    }
    loop {
        let mut marker = [0u8; 2];
        if f.read_exact(&mut marker).is_err() || marker[0] != 0xFF {
            return None;
        }
        while marker[1] == 0xFF {
            f.read_exact(&mut marker[1..2]).ok()?;
        }
        let m = marker[1];
        if m == 0xDA || m == 0xD9 {
            return None;
        }
        let mut len_buf = [0u8; 2];
        f.read_exact(&mut len_buf).ok()?;
        let seg_len = u16::from_be_bytes(len_buf) as usize;
        if seg_len < 2 {
            return None;
        }
        if m == 0xE1 {
            let payload_len = seg_len - 2;
            if payload_len > 65_536 {
                return None;
            }
            let mut buf = vec![0u8; payload_len];
            f.read_exact(&mut buf).ok()?;
            if buf.starts_with(b"Exif\0\0") {
                return parse_tiff_orientation(&buf[6..]);
            }
        } else {
            f.seek(SeekFrom::Current((seg_len - 2) as i64)).ok()?;
        }
    }
}

fn parse_tiff_orientation(tiff: &[u8]) -> Option<u16> {
    if tiff.len() < 8 {
        return None;
    }
    let le = match &tiff[0..2] {
        b"II" => true,
        b"MM" => false,
        _ => return None,
    };
    let u16_at = |off: usize| -> Option<u16> {
        let b: [u8; 2] = tiff.get(off..off + 2)?.try_into().ok()?;
        Some(if le { u16::from_le_bytes(b) } else { u16::from_be_bytes(b) })
    };
    let u32_at = |off: usize| -> Option<u32> {
        let b: [u8; 4] = tiff.get(off..off + 4)?.try_into().ok()?;
        Some(if le { u32::from_le_bytes(b) } else { u32::from_be_bytes(b) })
    };
    if u16_at(2)? != 42 {
        return None;
    }
    let ifd_off = u32_at(4)? as usize;
    let count = u16_at(ifd_off)? as usize;
    for i in 0..count {
        let entry = ifd_off + 2 + i * 12;
        if u16_at(entry)? == 0x0112 {
            return u16_at(entry + 8);
        }
    }
    None
}

/// 清理 `tmp_dir` 中修改时间早于 `retention_days` 天的文件（0 表示不清理）。
pub fn cleanup_temp_dir(tmp_dir: &Path, retention_days: u32) -> usize {
    if retention_days == 0 {
        return 0;
    }
    let max_age = Duration::from_secs(u64::from(retention_days) * 86_400);
    let now = SystemTime::now();
    let Ok(entries) = fs::read_dir(tmp_dir) else {
        return 0;
    };
    let mut removed = 0;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let Ok(modified) = meta.modified() else {
            continue;
        };
        if now.duration_since(modified).is_ok_and(|age| age > max_age)
            && fs::remove_file(&path).is_ok()
        {
            removed += 1;
        }
    }
    removed
}

pub fn spawn_temp_cleanup() {
    tauri::async_runtime::spawn(async move {
        loop {
            let days = crate::config::drop_settings().drop_temp_days;
            let tmp = temp_root();
            let removed = tokio::task::spawn_blocking(move || cleanup_temp_dir(&tmp, days))
                .await
                .unwrap_or(0);
            if removed > 0 {
                info!(removed, days, "cleaned up expired DropSink temp images");
            }
            tokio::time::sleep(CLEANUP_INTERVAL).await;
        }
    });
}

/// 非服务模式（如 macOS / Linux / Windows 便携模式）直接从 `RemoteOffer` 流式拉取并交给 `DropSink`。
pub fn ingest_remote_offer(
    offer: airhand_link::files::RemoteOffer,
    hint: airhand_proto::files::DropHint,
) {
    let rt = offer.runtime().clone();
    rt.spawn(async move {
        let items = offer.items().to_vec();
        let mut received = Vec::with_capacity(items.len());
        for entry in items {
            if entry.kind != airhand_proto::files::FileKind::File {
                continue;
            }
            let name = entry.name().to_string();
            let dir = target_dir_for_item(&name, hint.batch_dir.as_deref(), false);
            let Ok(dest) = allocate_unique_path(&dir, &name) else {
                continue;
            };
            let mut rf = offer.open(entry.path.clone(), entry.size, entry.mtime);
            let mut out = match tokio::fs::File::create(&dest).await {
                Ok(f) => f,
                Err(e) => {
                    warn!(name, "DropSink failed to create {}: {e}", dest.display());
                    continue;
                }
            };
            let mut total = 0u64;
            let mut failed = false;
            let mut buf = vec![0u8; 64 * 1024];
            loop {
                match rf.read(&mut buf).await {
                    Ok(0) => break,
                    Ok(n) => {
                        use tokio::io::AsyncWriteExt;
                        if out.write_all(&buf[..n]).await.is_err() {
                            failed = true;
                            break;
                        }
                        total += n as u64;
                    }
                    Err(e) => {
                        warn!(name, "DropSink stream read failed: {e:?}");
                        failed = true;
                        break;
                    }
                }
            }
            if failed {
                let _ = tokio::fs::remove_file(&dest).await;
                continue;
            }
            received.push(ReceivedFile {
                name,
                path: dest,
                size: total,
            });
        }
        if !received.is_empty() {
            let auto_paste = hint.auto_paste;
            let _ = tokio::task::spawn_blocking(move || ingest_saved_files(received, auto_paste))
                .await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_urls_and_dangerous_extensions() {
        assert!(is_pure_url("https://example.com/a?b=1"));
        assert!(is_pure_url("  http://192.168.1.2:8080/x  "));
        assert!(!is_pure_url("https://a.com\nhttps://b.com"));
        assert!(!is_pure_url("check https://a.com"));
        assert!(!is_pure_url("123456"));

        assert!(is_dangerous_filename("payload.EXE"));
        assert!(is_dangerous_filename("install.ps1"));
        assert!(is_dangerous_filename("app.AppImage"));
        assert!(!is_dangerous_filename("photo.jpg"));
        assert!(!is_dangerous_filename("report.pdf"));
    }

    #[test]
    fn prevents_path_traversal_and_deduplicates_filenames() {
        assert_eq!(sanitize_filename("../../etc/passwd"), "passwd");
        assert_eq!(sanitize_filename(r"C:\evil\..\run.exe"), "run.exe");
        assert_eq!(sanitize_filename(".."), "file");

        let dir = std::env::temp_dir().join(format!("airhand_drop_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let p1 = allocate_unique_path(&dir, "shot.jpg").unwrap();
        fs::write(&p1, b"1").unwrap();
        let p2 = allocate_unique_path(&dir, "shot.jpg").unwrap();
        assert_ne!(p1, p2);
        assert!(p2.file_name().unwrap().to_string_lossy().contains("shot (1).jpg"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn exif_orientation_rotation_and_oversize_downgrade() {
        let dir = std::env::temp_dir().join(format!("airhand_exif_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        // 构造一个 2x1 图像并验证 rotate90 变为 1x2
        let img = image::DynamicImage::ImageRgba8(image::RgbaImage::new(2, 1));
        let rotated = apply_exif_orientation(img, 6);
        assert_eq!((rotated.width(), rotated.height()), (1, 2));

        // 超过 25 MiB 的文件大小直接降级为文件引用（返回 Ok(false)）
        let dummy = dir.join("huge.png");
        fs::write(&dummy, b"not-even-decoded").unwrap();
        assert!(!try_write_bitmap(&dummy, MAX_BITMAP_BYTES + 1).unwrap());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn temp_cleanup_removes_only_expired_files() {
        let dir = std::env::temp_dir().join(format!("airhand_tmp_clean_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let fresh = dir.join("fresh.png");
        fs::write(&fresh, b"ok").unwrap();
        assert_eq!(cleanup_temp_dir(&dir, 7), 0);
        assert!(fresh.exists());
        let _ = fs::remove_dir_all(&dir);
    }
}
