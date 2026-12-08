//! WebDAV 跨端配置复用、备份、恢复与多设备选择性同步。
//!
//! * 远端存储单一 JSON 文档（默认 `airhand-sync.json`，`schemaVersion = 2`），天然兼容坚果云、Nextcloud、
//!   Alist、群晖、Caddy/Nginx 等所有标准 WebDAV 服务，不依赖目录 `PROPFIND` 列表差异；
//! * 每台设备以稳定 `profileId` 独立保存自己的配置与设备列表（互不覆盖），其它设备拉取时可自由选择：
//!   - 来源档案：「全部设备汇总 (`__all__`)」或指定某台设备（如 A-Windows / B-Android）；
//!   - 勾选同步项：`syncDevices`（被控端连接列表）、`syncServer`（中转服务器与指纹）、`syncSettings`（通用与平台偏好）；
//! * 从别的设备复用连接列表时自动排除本机自身控制码，并将来源设备自身（若带有效控制码）一并纳入候选；
//! * 本地 WebDAV 凭据单独保存在当前用户配置目录（Windows 上密码经 DPAPI 加密），绝不上传到 WebDAV。

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use airhand_proto::session::QualitySettings;
use anyhow::{Context, Result, anyhow, bail};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::devices::{self, Device};

pub const SCHEMA_VERSION: u32 = 2;
pub const DEFAULT_REMOTE_FILE: &str = "airhand-sync.json";
pub const SOURCE_ALL: &str = "__all__";
pub const DEFAULT_BACKUP_RETENTION: u32 = 5;
pub const MIN_BACKUP_RETENTION: u32 = 1;
pub const MAX_BACKUP_RETENTION: u32 = 50;
pub const DEFAULT_AUTO_SYNC_INTERVAL_MIN: u32 = 30;
const AUTO_SYNC_ARCHIVE_COOLDOWN_MS: i64 = 60_000;
const HTTP_TIMEOUT: Duration = Duration::from_secs(15);

fn default_true() -> bool {
    true
}

fn default_remote_file() -> String {
    DEFAULT_REMOTE_FILE.to_string()
}

fn default_source_profile() -> String {
    SOURCE_ALL.to_string()
}

fn default_backup_retention() -> u32 {
    DEFAULT_BACKUP_RETENTION
}

fn default_auto_sync_interval_min() -> u32 {
    DEFAULT_AUTO_SYNC_INTERVAL_MIN
}

pub fn clamp_retention(v: u32) -> u32 {
    v.clamp(MIN_BACKUP_RETENTION, MAX_BACKUP_RETENTION)
}

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// 当前平台标识（与 Android / Desktop 跨端一致）
pub fn current_platform() -> &'static str {
    if cfg!(windows) {
        "windows"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else {
        "linux"
    }
}

/// 本机 WebDAV 连接与同步偏好（本地保存，绝不上传至远端）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WebDavConfig {
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub password: String,
    #[serde(default = "default_remote_file")]
    pub remote_file: String,
    #[serde(default)]
    pub profile_id: String,
    #[serde(default)]
    pub auto_sync: bool,
    /// 自动同步周期（分钟）：0 = 仅启动/变更触发，>0 = 按周期定时合并同步
    #[serde(default = "default_auto_sync_interval_min")]
    pub auto_sync_interval_min: u32,
    /// 远端留存备份总份数（含当前最新主文件，范围 1..=50；1 表示仅覆盖保留最新 1 份）
    #[serde(default = "default_backup_retention")]
    pub backup_retention: u32,
    #[serde(default = "default_true")]
    pub sync_devices: bool,
    #[serde(default = "default_true")]
    pub sync_server: bool,
    #[serde(default = "default_true")]
    pub sync_settings: bool,
    #[serde(default = "default_source_profile")]
    pub source_profile: String,
    #[serde(default)]
    pub last_sync_at: i64,
    #[serde(default)]
    pub last_sync_status: String,
    /// 本机主动删除过的设备控制码（用于合并同步防复活）
    #[serde(default)]
    pub deleted_devices: BTreeMap<String, i64>,
    /// 云端账号同步缓存的其他设备直连地址（含 Tailscale 100.x IP，供扫描自动发现）
    #[serde(default)]
    pub cached_peer_direct_addrs: Vec<String>,
}

impl Default for WebDavConfig {
    fn default() -> Self {
        let account_mode = crate::config::auth_required();
        Self {
            url: String::new(),
            username: String::new(),
            password: String::new(),
            remote_file: default_remote_file(),
            profile_id: String::new(),
            auto_sync: account_mode,
            auto_sync_interval_min: DEFAULT_AUTO_SYNC_INTERVAL_MIN,
            backup_retention: if account_mode { 1 } else { DEFAULT_BACKUP_RETENTION },
            sync_devices: true,
            sync_server: !account_mode && !crate::config::addresses_locked(),
            sync_settings: true,
            source_profile: default_source_profile(),
            last_sync_at: 0,
            last_sync_status: String::new(),
            deleted_devices: BTreeMap::new(),
            cached_peer_direct_addrs: Vec::new(),
        }
    }
}

/// 单次同步/恢复勾选范围
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncSelection {
    #[serde(default = "default_source_profile")]
    pub source_profile: String,
    #[serde(default = "default_true")]
    pub sync_devices: bool,
    #[serde(default = "default_true")]
    pub sync_server: bool,
    #[serde(default = "default_true")]
    pub sync_settings: bool,
    /// 可选：指定从某份历史备份快照文件恢复（空/None 表示从最新主文件恢复）
    #[serde(default)]
    pub backup_file: Option<String>,
}

impl Default for SyncSelection {
    fn default() -> Self {
        Self {
            source_profile: default_source_profile(),
            sync_devices: true,
            sync_server: true,
            sync_settings: true,
            backup_file: None,
        }
    }
}

/// 留存在 WebDAV 上的历史备份快照索引条目
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BackupEntry {
    pub file_name: String,
    pub created_at: i64,
    #[serde(default)]
    pub device_name: String,
    #[serde(default)]
    pub platform: String,
    #[serde(default)]
    pub profile_count: usize,
}

/// 测试连接返回结果（远端设备档案列表 + 历史备份快照清单）
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct WebDavTestResult {
    pub profiles: Vec<RemoteProfileSummary>,
    pub backups: Vec<BackupEntry>,
}

/// 远端档案摘要（给前端下拉框/选择列表展示）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteProfileSummary {
    pub profile_id: String,
    pub device_name: String,
    pub platform: String,
    #[serde(default)]
    pub host_code: Option<String>,
    pub device_count: usize,
    pub updated_at: i64,
    pub is_self: bool,
}

/// 远端多设备同步文档（Desktop 与 Android 100% 共用）
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SyncDocument {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    #[serde(default)]
    pub updated_at: i64,
    #[serde(default)]
    pub latest_profile_id: String,
    #[serde(default)]
    pub profiles: BTreeMap<String, DeviceProfile>,
    /// 留存的历史备份快照清单（最新在前，便于各端不依赖 PROPFIND 即可按版本恢复与自动清理）
    #[serde(default)]
    pub backups: Vec<BackupEntry>,
}

fn default_schema_version() -> u32 {
    SCHEMA_VERSION
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ServerProfile {
    #[serde(default)]
    pub server: String,
    #[serde(default)]
    pub fingerprint: String,
    #[serde(default)]
    pub trusted_server: String,
    #[serde(default)]
    pub trusted_fp: String,
    /// 多服务器配置列表（新版本写入，旧版本自动忽略）
    #[serde(default)]
    pub servers: Vec<crate::config::ServerProfile>,
    /// 当前激活节点地址（新版本写入）
    #[serde(default)]
    pub active_server: String,
}

/// 跨端统一保存的被控设备条目（兼容 Desktop 与 Android 字段）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SyncDevice {
    pub code: String,
    #[serde(default)]
    pub alias: Option<String>,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub os: String,
    #[serde(default)]
    pub host_key: Option<String>,
    #[serde(default)]
    pub last_used: i64,
    #[serde(default)]
    pub swap_ctrl_command: bool,
    #[serde(default)]
    pub mouse: Option<String>,
    #[serde(default)]
    pub quality: Option<QualitySettings>,
    // Android 专有字段（桌面端透传保留，避免覆盖安卓设备锁屏解锁选项）
    #[serde(default)]
    pub auto_unlock: bool,
    #[serde(default = "default_true")]
    pub unlock_auto_submit: bool,
    #[serde(default)]
    pub unlock_method: Option<String>,
}

impl SyncDevice {
    pub fn from_desktop(d: &Device) -> Self {
        Self {
            code: d.code.clone(),
            alias: d.alias.clone(),
            name: d.name.clone(),
            os: d.os.clone(),
            host_key: d.host_key.clone(),
            last_used: d.last_used,
            swap_ctrl_command: d.swap_ctrl_command,
            mouse: d.mouse.clone(),
            quality: d.quality,
            auto_unlock: false,
            unlock_auto_submit: true,
            unlock_method: None,
        }
    }

    pub fn to_desktop(&self, existing: Option<&Device>) -> Device {
        Device {
            code: self.code.clone(),
            alias: self
                .alias
                .clone()
                .or_else(|| existing.and_then(|e| e.alias.clone())),
            name: if !self.name.is_empty() {
                self.name.clone()
            } else {
                existing.map(|e| e.name.clone()).unwrap_or_default()
            },
            os: if !self.os.is_empty() {
                self.os.clone()
            } else {
                existing.map(|e| e.os.clone()).unwrap_or_default()
            },
            // resume 凭证绑定本机，不从其它设备覆盖
            resume: existing.and_then(|e| e.resume),
            host_key: self
                .host_key
                .clone()
                .or_else(|| existing.and_then(|e| e.host_key.clone())),
            last_used: self.last_used,
            quality: self
                .quality
                .or_else(|| existing.and_then(|e| e.quality)),
            mouse: self
                .mouse
                .clone()
                .or_else(|| existing.and_then(|e| e.mouse.clone())),
            swap_ctrl_command: self.swap_ctrl_command,
            server: existing.and_then(|e| e.server.clone()),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct DeviceProfile {
    pub profile_id: String,
    #[serde(default)]
    pub device_name: String,
    #[serde(default)]
    pub platform: String,
    #[serde(default)]
    pub host_code: Option<String>,
    #[serde(default)]
    pub host_os: String,
    #[serde(default)]
    pub updated_at: i64,
    #[serde(default)]
    pub server: Option<ServerProfile>,
    #[serde(default)]
    pub shared: Option<Value>,
    #[serde(default)]
    pub desktop: Option<Value>,
    #[serde(default)]
    pub android: Option<Value>,
    #[serde(default)]
    pub devices: Vec<SyncDevice>,
    #[serde(default)]
    pub deleted_devices: BTreeMap<String, i64>,
    /// 本机直连地址（含 Tailscale 100.x 与局域网 IP:port），供同账号其他设备零配置扫描发现
    #[serde(default)]
    pub direct_addrs: Vec<String>,
    /// 本机被控端公钥（64 位小写 hex）：同账号设备自动固定对方身份，免首次 TOFU 确认
    #[serde(default)]
    pub host_pubkey: Option<String>,
    /// 本机控制端公钥（64 位小写 hex）：同账号其他设备同步后自动加入信任列表，免输 6 位配对码
    #[serde(default)]
    pub controller_pubkey: Option<String>,
}

/// 前端传来的桌面偏好快照（保存在 WebView localStorage 的项）
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct FrontendPrefs {
    #[serde(default)]
    pub shared: Option<Value>,
    #[serde(default)]
    pub desktop: Option<Value>,
}

/// 同步 / 恢复 / 测试后的返回结果
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncActionResult {
    pub ok: bool,
    pub message: String,
    pub synced_at: i64,
    pub profiles: Vec<RemoteProfileSummary>,
    #[serde(default)]
    pub backups: Vec<BackupEntry>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub applied_devices: Option<Vec<Device>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub applied_server: Option<ServerProfile>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub applied_shared: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub applied_desktop: Option<Value>,
}

// ───────────────────────────── 本地配置持久化 ─────────────────────────────

fn config_path() -> Option<PathBuf> {
    let dir = dirs::config_dir()?;
    Some(dir.join("airhand").join("webdav.json"))
}

fn generate_profile_id(hostname: &str) -> String {
    let clean: String = hostname
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(16)
        .map(|c| c.to_ascii_lowercase())
        .collect();
    let mut rnd = [0u8; 3];
    rand::rng().fill_bytes(&mut rnd);
    let suffix = format!("{:02x}{:02x}{:02x}", rnd[0], rnd[1], rnd[2]);
    let name = if clean.is_empty() {
        "device".to_string()
    } else {
        clean
    };
    format!("{}-{}-{}", current_platform(), name, suffix)
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredWebDavConfig {
    #[serde(flatten)]
    cfg: WebDavConfig,
    /// Windows 下 DPAPI 密文；存在时优先解密还原到 `cfg.password`
    #[serde(default)]
    password_sealed: Option<String>,
}

pub fn load_config() -> WebDavConfig {
    let mut cfg = config_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|s| serde_json::from_str::<StoredWebDavConfig>(&s).ok())
        .map(|mut stored| {
            if let Some(sealed) = stored.password_sealed.as_deref() {
                if let Ok(plain) = crate::config::secret::open_device_code(sealed) {
                    stored.cfg.password = plain;
                }
            }
            stored.cfg
        })
        .unwrap_or_default();
    if cfg.remote_file.trim().is_empty() {
        cfg.remote_file = default_remote_file();
    }
    if cfg.source_profile.trim().is_empty() {
        cfg.source_profile = default_source_profile();
    }
    if crate::config::auth_required() {
        cfg.remote_file = default_remote_file();
        cfg.source_profile = default_source_profile();
        cfg.backup_retention = 1;
        cfg.sync_server = false;
        cfg.auto_sync = true;
        cfg.sync_devices = true;
        if cfg.auto_sync_interval_min == 0 || cfg.auto_sync_interval_min > 2 {
            cfg.auto_sync_interval_min = 2;
        }
    } else {
        cfg.backup_retention = clamp_retention(cfg.backup_retention);
    }
    if cfg.profile_id.trim().is_empty() {
        let host = crate::sysinfo::host_identity().0;
        cfg.profile_id = generate_profile_id(&host);
        let _ = save_config(&cfg);
    }
    cfg
}

pub fn cached_peer_direct_addrs() -> Vec<String> {
    load_config().cached_peer_direct_addrs
}

pub fn collect_peer_direct_addrs(doc: &SyncDocument, self_profile_id: &str) -> Vec<String> {
    let mut out = std::collections::BTreeSet::new();
    for (pid, prof) in &doc.profiles {
        if pid == self_profile_id || prof.profile_id == self_profile_id {
            continue;
        }
        for addr in &prof.direct_addrs {
            let trimmed = addr.trim();
            if !trimmed.is_empty() {
                out.insert(trimmed.to_string());
            }
        }
    }
    out.into_iter().take(64).collect()
}

pub fn save_config(cfg: &WebDavConfig) -> Result<()> {
    let path = config_path().ok_or_else(|| anyhow!("cannot resolve user config directory"))?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut disk = cfg.clone();
    if disk.remote_file.trim().is_empty() {
        disk.remote_file = default_remote_file();
    }
    if disk.source_profile.trim().is_empty() {
        disk.source_profile = default_source_profile();
    }
    disk.backup_retention = clamp_retention(disk.backup_retention);
    if disk.profile_id.trim().is_empty() {
        let host = crate::sysinfo::host_identity().0;
        disk.profile_id = generate_profile_id(&host);
    }
    let password_sealed = if !disk.password.is_empty() {
        crate::config::secret::seal_device_code(&disk.password).ok()
    } else {
        None
    };
    if password_sealed.is_some() {
        disk.password.clear();
    }
    let stored = StoredWebDavConfig {
        cfg: disk,
        password_sealed,
    };
    let text = serde_json::to_string_pretty(&stored)?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text.as_bytes())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
    }
    std::fs::rename(&tmp, &path).or_else(|_| {
        let _ = std::fs::remove_file(&path);
        std::fs::rename(&tmp, &path)
    })?;
    Ok(())
}

/// 记录设备列表的增删变更（供删除墓碑同步使用）
pub fn note_devices_diff(prev: &[Device], next: &[Device]) {
    let next_codes: std::collections::HashSet<&str> = next.iter().map(|d| d.code.as_str()).collect();
    let mut cfg = load_config();
    let mut changed = false;
    let now = now_ms();
    for p in prev {
        if !next_codes.contains(p.code.as_str()) {
            cfg.deleted_devices.insert(p.code.clone(), now);
            changed = true;
        }
    }
    for n in next {
        if cfg.deleted_devices.remove(&n.code).is_some() {
            changed = true;
        }
    }
    if cfg.deleted_devices.len() > 200 {
        // 保留最新的 200 条墓碑
        let mut pairs: Vec<(String, i64)> = cfg.deleted_devices.into_iter().collect();
        pairs.sort_by_key(|(_, ts)| std::cmp::Reverse(*ts));
        pairs.truncate(200);
        cfg.deleted_devices = pairs.into_iter().collect();
        changed = true;
    }
    if changed {
        let _ = save_config(&cfg);
    }
}

// ───────────────────────────── WebDAV HTTP 客户端 ─────────────────────────────

pub fn remote_file_url(base_url: &str, remote_file: &str) -> Result<String> {
    let base = base_url.trim();
    if base.is_empty() {
        bail!("WebDAV URL is empty");
    }
    if !base.starts_with("http://") && !base.starts_with("https://") {
        bail!("WebDAV URL must start with http:// or https://");
    }
    let file = remote_file.trim().trim_start_matches('/');
    let file = if file.is_empty() {
        DEFAULT_REMOTE_FILE
    } else {
        file
    };
    // 如果用户直接填了以 .json 结尾的完整文件 URL，直接使用
    if base.to_ascii_lowercase().ends_with(".json") {
        return Ok(base.to_string());
    }
    let trimmed = base.trim_end_matches('/');
    Ok(format!("{trimmed}/{file}"))
}

fn parent_collection_url(file_url: &str) -> Option<String> {
    let idx = file_url.rfind('/')?;
    let scheme_end = file_url.find("://")? + 3;
    if idx <= scheme_end {
        return None;
    }
    Some(file_url[..=idx].to_string())
}

/// 将主同步文件 URL 的文件名替换为同目录下的快照文件名
pub fn sibling_file_url(main_file_url: &str, sibling_name: &str) -> Result<String> {
    let clean = sibling_name
        .trim()
        .rsplit('/')
        .next()
        .unwrap_or("")
        .trim();
    if clean.is_empty() || clean == "." || clean == ".." || clean.contains('\\') {
        bail!("invalid backup snapshot filename");
    }
    let parent = parent_collection_url(main_file_url)
        .ok_or_else(|| anyhow!("cannot resolve WebDAV parent directory"))?;
    Ok(format!("{parent}{clean}"))
}

/// 将 Unix 毫秒时间戳格式化为 UTC 紧凑字符串 `YYYYMMDD-HHMMSS-mmm`（零外部依赖）
pub fn format_utc_compact(ms: i64) -> String {
    let clamped = ms.max(0) as u64;
    let total_secs = clamped / 1000;
    let millis = clamped % 1000;
    let secs_of_day = total_secs % 86_400;
    let hour = secs_of_day / 3600;
    let minute = (secs_of_day % 3600) / 60;
    let second = secs_of_day % 60;

    // Howard Hinnant civil-from-days algorithm (days since 1970-01-01)
    let z = (total_secs / 86_400) as i64 + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let mut y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    if m <= 2 {
        y += 1;
    }
    format!("{y:04}{m:02}{d:02}-{hour:02}{minute:02}{second:02}-{millis:03}")
}

/// 根据主文件名与时间戳生成同目录历史备份快照文件名
pub fn backup_snapshot_filename(main_file_url: &str, created_at_ms: i64) -> String {
    let base = main_file_url
        .rsplit('/')
        .next()
        .unwrap_or(DEFAULT_REMOTE_FILE);
    let stem = base
        .strip_suffix(".json")
        .or_else(|| base.strip_suffix(".JSON"))
        .unwrap_or(base);
    let stem = if stem.is_empty() { "airhand-sync" } else { stem };
    format!("{stem}.bak-{}.json", format_utc_compact(created_at_ms))
}

fn auth_header(username: &str, password: &str) -> Option<String> {
    if username.is_empty() && password.is_empty() {
        return None;
    }
    let raw = format!("{username}:{password}");
    Some(format!("Basic {}", STANDARD.encode(raw.as_bytes())))
}

fn http_agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(HTTP_TIMEOUT))
        .http_status_as_error(false)
        .proxy(None)
        .build()
        .into()
}

fn proxy_fallback_agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(HTTP_TIMEOUT))
        .http_status_as_error(false)
        .build()
        .into()
}

fn account_sync_mode() -> bool {
    crate::config::auth_required()
}

fn account_repo_url() -> Result<String> {
    let base = crate::config::auth_url();
    if base.is_empty() {
        bail!("AUTH:not_configured");
    }
    Ok(format!("{base}/v1/repo/{DEFAULT_REMOTE_FILE}"))
}

fn resolve_sync_endpoint(cfg: &WebDavConfig) -> Result<(String, Option<String>)> {
    if account_sync_mode() {
        let token = crate::account::current_token()
            .ok_or_else(|| anyhow!("AUTH:unauthorized"))?;
        return Ok((account_repo_url()?, Some(format!("Bearer {token}"))));
    }
    Ok((
        remote_file_url(&cfg.url, &cfg.remote_file)?,
        auth_header(&cfg.username, &cfg.password),
    ))
}

fn resolve_auth_header(cfg: &WebDavConfig) -> Result<Option<String>> {
    if account_sync_mode() {
        let token = crate::account::current_token()
            .ok_or_else(|| anyhow!("AUTH:unauthorized"))?;
        return Ok(Some(format!("Bearer {token}")));
    }
    Ok(auth_header(&cfg.username, &cfg.password))
}

fn call_with_fallback<F>(mut f: F) -> Result<(u16, String)>
where
    F: FnMut(&ureq::Agent) -> Result<(u16, String)>,
{
    match f(&http_agent()) {
        Ok(v) => Ok(v),
        Err(first_err) if account_sync_mode() => match f(&proxy_fallback_agent()) {
            Ok(v) => Ok(v),
            Err(_) => Err(first_err),
        },
        Err(e) => Err(e),
    }
}

fn handle_account_http_failure(code: u16, body: &str) -> anyhow::Error {
    if account_sync_mode() && (code == 401 || code == 403) {
        crate::account::clear_session();
        let val: Value = serde_json::from_str(body).unwrap_or(Value::Null);
        return anyhow!("{}", crate::account::map_api_error(code, &val));
    }
    if code == 401 || code == 403 {
        anyhow!("WebDAV authentication failed (HTTP {code})")
    } else {
        anyhow!("Cloud sync server returned HTTP {code}")
    }
}

pub fn test_connection(cfg: &WebDavConfig) -> Result<WebDavTestResult> {
    let (file_url, auth) = resolve_sync_endpoint(cfg)?;

    let (code, body) = call_with_fallback(|agent| {
        let mut req = agent.get(&file_url);
        if let Some(a) = &auth {
            req = req.header("Authorization", a);
        }
        let mut resp = req.call().context("cloud sync request failed")?;
        let st = resp.status().as_u16();
        let txt = resp.body_mut().read_to_string().unwrap_or_default();
        Ok((st, txt))
    })?;
    match code {
        200 => {
            let doc: SyncDocument =
                serde_json::from_str(&body).context("remote sync file is not valid JSON")?;
            Ok(WebDavTestResult {
                profiles: list_profiles(&doc, &cfg.profile_id),
                backups: if account_sync_mode() {
                    Vec::new()
                } else {
                    sorted_backups(&doc.backups)
                },
            })
        }
        404 => {
            if !account_sync_mode()
                && let Some(parent) = parent_collection_url(&file_url)
            {
                let agent = http_agent();
                let mut opt = agent.options(&parent);
                if let Some(a) = &auth {
                    opt = opt.header("Authorization", a);
                }
                if let Ok(r) = opt.call() {
                    let st = r.status().as_u16();
                    if st == 401 || st == 403 {
                        bail!("WebDAV authentication failed (HTTP {st})");
                    }
                }
            }
            Ok(WebDavTestResult::default())
        }
        401 | 403 => Err(handle_account_http_failure(code, &body)),
        other => Err(handle_account_http_failure(other, &body)),
    }
}

pub fn download_doc_at(cfg: &WebDavConfig, file_url: &str) -> Result<Option<SyncDocument>> {
    let auth = resolve_auth_header(cfg)?;
    let (code, body) = call_with_fallback(|agent| {
        let mut req = agent.get(file_url);
        if let Some(a) = &auth {
            req = req.header("Authorization", a);
        }
        let mut resp = req.call().context("cloud sync GET failed")?;
        let st = resp.status().as_u16();
        let txt = resp.body_mut().read_to_string().unwrap_or_default();
        Ok((st, txt))
    })?;
    match code {
        200 => {
            let doc: SyncDocument =
                serde_json::from_str(&body).context("invalid cloud sync JSON")?;
            Ok(Some(doc))
        }
        404 => Ok(None),
        401 | 403 => Err(handle_account_http_failure(code, &body)),
        other => Err(handle_account_http_failure(other, &body)),
    }
}

pub fn download_doc(cfg: &WebDavConfig) -> Result<Option<SyncDocument>> {
    let (file_url, _) = resolve_sync_endpoint(cfg)?;
    download_doc_at(cfg, &file_url)
}

pub fn upload_doc_at(cfg: &WebDavConfig, file_url: &str, doc: &SyncDocument) -> Result<()> {
    let body = serde_json::to_string_pretty(doc)?;
    let auth = resolve_auth_header(cfg)?;

    let do_put = || -> Result<(u16, String)> {
        call_with_fallback(|agent| {
            let mut req = agent
                .put(file_url)
                .header("Content-Type", "application/json; charset=utf-8");
            if let Some(a) = &auth {
                req = req.header("Authorization", a);
            }
            let mut resp = req.send(body.as_bytes()).context("cloud sync PUT failed")?;
            let st = resp.status().as_u16();
            let txt = resp.body_mut().read_to_string().unwrap_or_default();
            Ok((st, txt))
        })
    };

    let (mut status, mut resp_body) = do_put()?;
    if !account_sync_mode() && (status == 404 || status == 409) {
        if let Some(parent) = parent_collection_url(file_url) {
            let agent = http_agent();
            let mut b = ureq::http::Request::builder().method("MKCOL").uri(&parent);
            if let Some(a) = &auth {
                b = b.header("Authorization", a);
            }
            if let Ok(req) = b.body(()) {
                let _ = agent.run(req);
            }
            let r = do_put()?;
            status = r.0;
            resp_body = r.1;
        }
    }
    if (200..300).contains(&status) {
        Ok(())
    } else {
        Err(handle_account_http_failure(status, &resp_body))
    }
}

#[allow(dead_code)]
pub fn upload_doc(cfg: &WebDavConfig, doc: &SyncDocument) -> Result<()> {
    let (file_url, _) = resolve_sync_endpoint(cfg)?;
    upload_doc_at(cfg, &file_url, doc)
}

fn delete_remote_url(cfg: &WebDavConfig, file_url: &str) {
    let agent = http_agent();
    let mut req = agent.delete(file_url);
    if let Some(a) = auth_header(&cfg.username, &cfg.password) {
        req = req.header("Authorization", &a);
    }
    let _ = req.call();
}

fn sorted_backups(list: &[BackupEntry]) -> Vec<BackupEntry> {
    let mut out: Vec<BackupEntry> = list.to_vec();
    out.sort_by(|a, b| {
        b.created_at
            .cmp(&a.created_at)
            .then_with(|| b.file_name.cmp(&a.file_name))
    });
    let mut seen = std::collections::HashSet::new();
    out.retain(|e| !e.file_name.trim().is_empty() && seen.insert(e.file_name.clone()));
    out
}

/// 在覆盖主文件前，按 `cfg.backup_retention` 留存上一版快照并自动删除超额的最旧历史备份
fn archive_and_prune(
    cfg: &WebDavConfig,
    prev_doc: Option<&SyncDocument>,
    next_doc: &mut SyncDocument,
    create_snapshot: bool,
) -> Result<()> {
    if account_sync_mode() {
        // 私有账号云同步：同一账号仅保留唯一一份云端配置文件，供所有设备复用，不生成历史快照副本
        let main_url = account_repo_url()?;
        next_doc.backups.clear();
        return upload_doc_at(cfg, &main_url, next_doc);
    }
    let main_url = remote_file_url(&cfg.url, &cfg.remote_file)?;
    let keep_history = clamp_retention(cfg.backup_retention).saturating_sub(1) as usize;
    let mut backups = prev_doc
        .map(|d| sorted_backups(&d.backups))
        .unwrap_or_default();

    if create_snapshot && keep_history > 0 {
        if let Some(prev) = prev_doc.filter(|d| !d.profiles.is_empty()) {
            let mut snapshot = prev.clone();
            snapshot.backups.clear();
            let snap_ts = if prev.updated_at > 0 {
                prev.updated_at
            } else {
                now_ms()
            };
            let mut file_name = backup_snapshot_filename(&main_url, snap_ts);
            if backups.iter().any(|b| b.file_name == file_name) {
                file_name = backup_snapshot_filename(&main_url, now_ms().max(snap_ts + 1));
            }
            let snap_url = sibling_file_url(&main_url, &file_name)?;
            upload_doc_at(cfg, &snap_url, &snapshot)?;

            let latest_profile = prev
                .profiles
                .get(&prev.latest_profile_id)
                .or_else(|| prev.profiles.values().max_by_key(|p| p.updated_at));
            backups.insert(
                0,
                BackupEntry {
                    file_name,
                    created_at: snap_ts,
                    device_name: latest_profile
                        .map(|p| p.device_name.clone())
                        .unwrap_or_default(),
                    platform: latest_profile
                        .map(|p| p.platform.clone())
                        .unwrap_or_default(),
                    profile_count: prev.profiles.len(),
                },
            );
            backups = sorted_backups(&backups);
        }
    }

    // 超出留存份数（总份数 = 1 份最新主文件 + keep_history 份历史快照）时自动清理最旧快照
    while backups.len() > keep_history {
        if let Some(expired) = backups.pop() {
            if let Ok(expired_url) = sibling_file_url(&main_url, &expired.file_name) {
                delete_remote_url(cfg, &expired_url);
            }
        }
    }

    next_doc.backups = backups;
    upload_doc_at(cfg, &main_url, next_doc)
}

// ───────────────────────────── 多档案合并与选择性复用 ─────────────────────────────

pub fn list_profiles(doc: &SyncDocument, self_profile_id: &str) -> Vec<RemoteProfileSummary> {
    let mut out: Vec<RemoteProfileSummary> = doc
        .profiles
        .values()
        .map(|p| RemoteProfileSummary {
            profile_id: p.profile_id.clone(),
            device_name: if p.device_name.is_empty() {
                p.profile_id.clone()
            } else {
                p.device_name.clone()
            },
            platform: p.platform.clone(),
            host_code: p.host_code.clone(),
            device_count: p.devices.len(),
            updated_at: p.updated_at,
            is_self: p.profile_id == self_profile_id,
        })
        .collect();
    out.sort_by_key(|p| std::cmp::Reverse(p.updated_at));
    out
}

/// 从远端文档按所选来源档案提取设备列表，并按需与本机列表智能合并。
///
/// * 自动排除 `self_host_code`（避免设备把自己加进自己的连接列表）；
/// * 若来源是其他设备档案且该设备公开了自己的 `host_code`，自动将其作为可连接主机一并带入（满足 A/B/C 互连复用）；
/// * `merge_with_local == true`（智能同步）时按 `last_used` 合并并尊重 `deleted_devices` 删除墓碑；
/// * `merge_with_local == false`（恢复覆盖）时以所选来源档案为主，但保留本机已有的 `resume` 重连凭证。
/// 同账号零配对互信与自动吊销：
/// 1. 将同步文档中其他活跃同账号设备的 `controller_pubkey` 自动加入本机受信任控制端列表（标记 `source = "account"`）；
/// 2. 若某台此前通过账号互信加入的设备已不在活跃档案中（被踢出/注销），自动吊销其公钥；手动 6 位码配对不受影响。
fn trust_same_account_controllers(doc: &SyncDocument, self_profile_id: &str) -> usize {
    let mut sec = crate::config::host_security();
    let mut active_keys = std::collections::HashSet::new();
    let mut added = 0usize;
    let ts = now_ms();
    for prof in doc.profiles.values() {
        if prof.profile_id == self_profile_id {
            continue;
        }
        let Some(raw_key) = prof.controller_pubkey.as_deref() else {
            continue;
        };
        let key = raw_key.trim().to_ascii_lowercase();
        if airhand_link::secure::unhex32(&key).is_none() {
            continue;
        }
        active_keys.insert(key.clone());
        if sec.pairing.paired.iter().any(|p| p.key == key) {
            continue;
        }
        let name: String = if prof.device_name.trim().is_empty() {
            format!("Same-Account ({})", prof.platform)
        } else {
            prof.device_name.chars().take(64).collect()
        };
        sec.pairing.paired.push(crate::config::Paired {
            key,
            name,
            since: ts,
            source: Some("account".to_string()),
        });
        added += 1;
    }
    let before_len = sec.pairing.paired.len();
    sec.pairing.paired.retain(|p| {
        p.source.as_deref() != Some("account") || active_keys.contains(&p.key)
    });
    let revoked = before_len.saturating_sub(sec.pairing.paired.len());
    if added > 0 || revoked > 0 {
        if let Err(e) = crate::config::save_pairing_state(&sec.pairing) {
            tracing::warn!("webdav: failed to persist same-account trusted controllers: {e:#}");
            return 0;
        }
        if revoked > 0 {
            tracing::info!(revoked, "webdav: revoked removed same-account controller pubkeys");
        }
    }
    added
}

pub fn select_devices(
    doc: &SyncDocument,
    source_profile: &str,
    self_profile_id: &str,
    self_host_code: Option<&str>,
    local_devices: &[Device],
    local_deleted: &BTreeMap<String, i64>,
    merge_with_local: bool,
) -> Vec<Device> {
    let local_map: HashMap<&str, &Device> = local_devices
        .iter()
        .map(|d| (d.code.as_str(), d))
        .collect();

    let mut remote_candidates: HashMap<String, SyncDevice> = HashMap::new();
    let mut all_deleted: BTreeMap<String, i64> = if merge_with_local {
        local_deleted.clone()
    } else {
        BTreeMap::new()
    };

    let selected_profiles: Vec<&DeviceProfile> = if source_profile == SOURCE_ALL {
        doc.profiles.values().collect()
    } else if let Some(p) = doc.profiles.get(source_profile) {
        vec![p]
    } else if let Some(p) = doc.profiles.get(&doc.latest_profile_id) {
        vec![p]
    } else {
        doc.profiles.values().collect()
    };

    let mut self_codes: std::collections::HashSet<String> = std::collections::HashSet::new();
    if let Some(c) = self_host_code.filter(|s| devices::valid_code(s)) {
        self_codes.insert(c.to_string());
    }
    if let Some(p) = doc.profiles.get(self_profile_id)
        && let Some(c) = p.host_code.as_deref().filter(|s| devices::valid_code(s))
    {
        self_codes.insert(c.to_string());
    }

    let mut insert_candidate = |cand: SyncDevice| {
        if !devices::valid_code(&cand.code) {
            return;
        }
        if self_codes.contains(&cand.code) {
            return;
        }
        remote_candidates
            .entry(cand.code.clone())
            .and_modify(|cur| {
                let take_new = cand.last_used > cur.last_used;
                if take_new {
                    let prev = cur.clone();
                    *cur = cand.clone();
                    if cur.alias.is_none() {
                        cur.alias = prev.alias;
                    }
                    if cur.host_key.is_none() {
                        cur.host_key = prev.host_key;
                    }
                    if cur.quality.is_none() {
                        cur.quality = prev.quality;
                    }
                    if cur.mouse.is_none() {
                        cur.mouse = prev.mouse;
                    }
                    if cur.unlock_method.is_none() {
                        cur.unlock_method = prev.unlock_method;
                    }
                } else {
                    if cur.alias.is_none() {
                        cur.alias = cand.alias.clone();
                    }
                    if cur.host_key.is_none() {
                        cur.host_key = cand.host_key.clone();
                    }
                    if cur.quality.is_none() {
                        cur.quality = cand.quality;
                    }
                    if cur.mouse.is_none() {
                        cur.mouse = cand.mouse.clone();
                    }
                    if cur.unlock_method.is_none() {
                        cur.unlock_method = cand.unlock_method.clone();
                    }
                }
            })
            .or_insert(cand);
    };

    for prof in &selected_profiles {
        for (code, ts) in &prof.deleted_devices {
            all_deleted
                .entry(code.clone())
                .and_modify(|v| *v = (*v).max(*ts))
                .or_insert(*ts);
        }
        for d in &prof.devices {
            insert_candidate(d.clone());
        }
        // 来源设备本身若带有效控制码且不是本机，一并纳入可复用列表（如 C 从 B 同步，自动带上 B 自身）
        if prof.profile_id != self_profile_id
            && let Some(hc) = prof.host_code.as_deref()
            && devices::valid_code(hc)
            && !self_codes.contains(hc)
        {
            insert_candidate(SyncDevice {
                code: hc.to_string(),
                alias: None,
                name: prof.device_name.clone(),
                os: prof.host_os.clone(),
                host_key: prof.host_pubkey.clone(),
                last_used: prof.updated_at.min(now_ms()),
                swap_ctrl_command: false,
                mouse: None,
                quality: None,
                auto_unlock: false,
                unlock_auto_submit: true,
                unlock_method: None,
            });
        }
    }

    let mut out_map: HashMap<String, Device> = HashMap::new();
    if merge_with_local {
        for d in local_devices {
            if self_codes.contains(&d.code) {
                continue;
            }
            if let Some(&del_ts) = all_deleted.get(&d.code)
                && del_ts > d.last_used
            {
                continue;
            }
            out_map.insert(d.code.clone(), d.clone());
        }
    }

    for (code, remote) in remote_candidates {
        if merge_with_local
            && let Some(&del_ts) = all_deleted.get(&code)
            && del_ts > remote.last_used
        {
            continue;
        }
        let existing = local_map.get(code.as_str()).copied();
        let converted = remote.to_desktop(existing);
        out_map
            .entry(code)
            .and_modify(|cur| {
                if converted.last_used >= cur.last_used {
                    let prev_resume = cur.resume;
                    let prev_quality = cur.quality;
                    let prev_mouse = cur.mouse.clone();
                    *cur = converted.clone();
                    if cur.resume.is_none() {
                        cur.resume = prev_resume;
                    }
                    if cur.quality.is_none() {
                        cur.quality = prev_quality;
                    }
                    if cur.mouse.is_none() {
                        cur.mouse = prev_mouse;
                    }
                } else {
                    if cur.alias.is_none() {
                        cur.alias = converted.alias.clone();
                    }
                    if cur.host_key.is_none() {
                        cur.host_key = converted.host_key.clone();
                    }
                }
            })
            .or_insert(converted);
    }

    devices::normalize(out_map.into_values().collect())
}

/// 从所选来源档案中提取可复用的服务器与设置（跨平台共享 `shared`，同平台额外复用 `desktop`）
pub fn select_settings(
    doc: &SyncDocument,
    source_profile: &str,
) -> (Option<ServerProfile>, Option<Value>, Option<Value>) {
    let pick_profile = |id: &str| -> Option<&DeviceProfile> {
        if id != SOURCE_ALL {
            return doc.profiles.get(id);
        }
        if let Some(p) = doc.profiles.get(&doc.latest_profile_id) {
            return Some(p);
        }
        doc.profiles.values().max_by_key(|p| p.updated_at)
    };
    let primary = pick_profile(source_profile);
    let server = primary.and_then(|p| p.server.clone()).or_else(|| {
        doc.profiles
            .values()
            .filter(|p| p.server.is_some())
            .max_by_key(|p| p.updated_at)
            .and_then(|p| p.server.clone())
    });
    let shared = primary.and_then(|p| p.shared.clone()).or_else(|| {
        doc.profiles
            .values()
            .filter(|p| p.shared.is_some())
            .max_by_key(|p| p.updated_at)
            .and_then(|p| p.shared.clone())
    });
    let desktop = primary.and_then(|p| p.desktop.clone()).or_else(|| {
        if source_profile == SOURCE_ALL {
            doc.profiles
                .values()
                .filter(|p| p.desktop.is_some())
                .max_by_key(|p| p.updated_at)
                .and_then(|p| p.desktop.clone())
        } else {
            None
        }
    });
    (server, shared, desktop)
}

/// 组装本机（Desktop）档案快照
pub fn build_local_profile(
    cfg: &WebDavConfig,
    local_devices: &[Device],
    host_code: Option<String>,
    frontend: &FrontendPrefs,
) -> DeviceProfile {
    let locked = crate::config::addresses_locked();
    let (hostname, host_os) = crate::sysinfo::host_identity();
    let (server, fingerprint) = if locked {
        (String::new(), String::new())
    } else {
        crate::config::server_config()
    };
    let (servers_list, active_server) = if locked {
        (Vec::new(), String::new())
    } else {
        crate::config::server_profiles()
    };
    let settings = crate::config::settings();
    let drop_cfg = crate::config::drop_settings();

    let mut desktop_obj = frontend
        .desktop
        .as_ref()
        .and_then(|v| v.as_object())
        .cloned()
        .unwrap_or_default();
    desktop_obj.insert(
        "language".into(),
        Value::String(crate::i18n::current().code().to_string()),
    );
    desktop_obj.insert("lockOnEnd".into(), Value::Bool(settings.lock_on_end));
    desktop_obj.insert("preventSleep".into(), Value::Bool(settings.prevent_sleep));
    desktop_obj.insert("pauseAwdl".into(), Value::Bool(settings.pause_awdl));
    desktop_obj.insert(
        "updateChannel".into(),
        serde_json::to_value(settings.update_channel).unwrap_or(Value::String("stable".into())),
    );
    desktop_obj.insert("checkUpdates".into(), Value::Bool(settings.check_updates));
    if !locked {
        desktop_obj.insert(
            "scandropUrl".into(),
            Value::String(drop_cfg.scandrop_url.clone()),
        );
    } else {
        desktop_obj.remove("scandropUrl");
    }
    desktop_obj.insert(
        "scandropHotkey".into(),
        Value::String(drop_cfg.scandrop_hotkey.clone()),
    );
    desktop_obj.insert(
        "dropTempDays".into(),
        Value::Number(drop_cfg.drop_temp_days.into()),
    );

    let self_devices: Vec<SyncDevice> = local_devices
        .iter()
        .filter(|d| host_code.as_deref() != Some(d.code.as_str()))
        .map(SyncDevice::from_desktop)
        .collect();

    DeviceProfile {
        profile_id: cfg.profile_id.clone(),
        device_name: hostname,
        platform: current_platform().to_string(),
        host_code,
        host_os,
        updated_at: now_ms(),
        server: if locked {
            None
        } else {
            Some(ServerProfile {
                server,
                fingerprint,
                trusted_server: String::new(),
                trusted_fp: String::new(),
                servers: servers_list,
                active_server,
            })
        },
        shared: frontend.shared.clone(),
        desktop: Some(Value::Object(desktop_obj)),
        android: None,
        devices: self_devices,
        deleted_devices: cfg.deleted_devices.clone(),
        direct_addrs: airhand_link::direct::local_direct_addrs(
            airhand_link::direct_listen::DEFAULT_DIRECT_PORT,
        ),
        host_pubkey: crate::config::host_security().key.map(|k| {
            airhand_link::secure::hex(airhand_link::secure::Identity::from_private(k).public())
        }),
        controller_pubkey: Some(airhand_link::secure::hex(
            crate::config::controller_identity().0.public(),
        )),
    }
}

/// 备份本机当前配置与设备列表到 WebDAV（保留其他设备的档案，并按 `backup_retention` 自动留存与清理历史份）
pub fn backup_now(
    cfg: &WebDavConfig,
    local_devices: &[Device],
    host_code: Option<String>,
    frontend: &FrontendPrefs,
) -> Result<SyncActionResult> {
    let prev_doc = download_doc(cfg)?;
    let mut doc = prev_doc.clone().unwrap_or_else(|| SyncDocument {
        schema_version: SCHEMA_VERSION,
        updated_at: 0,
        latest_profile_id: String::new(),
        profiles: BTreeMap::new(),
        backups: Vec::new(),
    });
    let effective_host_code = host_code
        .or_else(|| {
            doc.profiles
                .get(&cfg.profile_id)
                .and_then(|p| p.host_code.clone())
        })
        .or_else(crate::config::saved_host_code_digits);
    let mut profile = build_local_profile(cfg, local_devices, effective_host_code, frontend);
    // 若远端已有本机条目里的 android 透传字段（极少见），保留
    if let Some(prev) = doc.profiles.get(&cfg.profile_id) {
        if profile.android.is_none() {
            profile.android = prev.android.clone();
        }
    }
    let ts = profile.updated_at;
    doc.schema_version = SCHEMA_VERSION;
    doc.updated_at = ts;
    doc.latest_profile_id = cfg.profile_id.clone();
    doc.profiles.insert(cfg.profile_id.clone(), profile);
    archive_and_prune(cfg, prev_doc.as_ref(), &mut doc, true)?;

    let mut updated_cfg = cfg.clone();
    updated_cfg.cached_peer_direct_addrs = collect_peer_direct_addrs(&doc, &cfg.profile_id);
    updated_cfg.last_sync_at = ts;
    updated_cfg.last_sync_status = "ok".into();
    let _ = save_config(&updated_cfg);

    let profiles = list_profiles(&doc, &cfg.profile_id);
    let backups = if account_sync_mode() {
        Vec::new()
    } else {
        sorted_backups(&doc.backups)
    };
    Ok(SyncActionResult {
        ok: true,
        message: "backup_ok".to_string(),
        synced_at: ts,
        profiles,
        backups,
        applied_devices: None,
        applied_server: None,
        applied_shared: None,
        applied_desktop: None,
    })
}

/// 合并同步时判断是否应从远端覆盖本机服务器/偏好设置：
/// 避免用本机自己的旧云端快照或在本地上次同步之前已同步过的旧档案反向回滚本机刚修改的设置。
fn should_pull_remote_settings_on_merge(
    doc: &SyncDocument,
    source_profile: &str,
    self_profile_id: &str,
    local_last_sync_at: i64,
) -> bool {
    let target = if source_profile != SOURCE_ALL {
        doc.profiles.get(source_profile)
    } else {
        doc.profiles
            .get(&doc.latest_profile_id)
            .or_else(|| doc.profiles.values().max_by_key(|p| p.updated_at))
    };
    let Some(prof) = target else {
        return false;
    };
    if prof.profile_id == self_profile_id {
        return false;
    }
    if source_profile != SOURCE_ALL {
        return local_last_sync_at <= 0 || prof.updated_at > local_last_sync_at;
    }
    prof.updated_at > local_last_sync_at
}

/// 按用户勾选范围从 WebDAV 恢复（支持最新或指定历史快照）或智能合并同步（先拉取合并再上传本机档案）
pub fn pull_or_sync(
    cfg: &WebDavConfig,
    selection: &SyncSelection,
    local_devices: &[Device],
    host_code: Option<String>,
    frontend: &FrontendPrefs,
    upload_after_merge: bool,
) -> Result<SyncActionResult> {
    let (main_url, _) = resolve_sync_endpoint(cfg)?;
    let existing_doc = download_doc_at(cfg, &main_url)?;
    let Some(prev_doc) = existing_doc else {
        if upload_after_merge {
            return backup_now(cfg, local_devices, host_code, frontend);
        }
        bail!(if account_sync_mode() {
            "no cloud backup found for this account yet"
        } else {
            "no backup found on WebDAV server yet"
        });
    };

    // 恢复时若用户指定了历史快照文件（仅公开版 WebDAV 支持），则从该快照读取配置与设备列表
    let source_doc = if !upload_after_merge && !account_sync_mode() {
        if let Some(snap_name) = selection
            .backup_file
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let snap_url = sibling_file_url(&main_url, snap_name)?;
            download_doc_at(cfg, &snap_url)?
                .ok_or_else(|| anyhow!("selected backup snapshot was not found on WebDAV"))?
        } else {
            prev_doc.clone()
        }
    } else {
        prev_doc.clone()
    };

    let effective_host_code = host_code
        .or_else(|| {
            source_doc
                .profiles
                .get(&cfg.profile_id)
                .and_then(|p| p.host_code.clone())
        })
        .or_else(crate::config::saved_host_code_digits);

    if selection.sync_devices {
        trust_same_account_controllers(&source_doc, &cfg.profile_id);
    }

    let applied_devices = if selection.sync_devices {
        Some(select_devices(
            &source_doc,
            &selection.source_profile,
            &cfg.profile_id,
            effective_host_code.as_deref(),
            local_devices,
            &cfg.deleted_devices,
            upload_after_merge,
        ))
    } else {
        None
    };

    let pull_settings = !upload_after_merge
        || should_pull_remote_settings_on_merge(
            &source_doc,
            &selection.source_profile,
            &cfg.profile_id,
            cfg.last_sync_at,
        );
    let (raw_server, raw_shared, raw_desktop) =
        select_settings(&source_doc, &selection.source_profile);
    let applied_server = if pull_settings && selection.sync_server && !crate::config::addresses_locked() {
        raw_server.filter(|s| !s.server.trim().is_empty())
    } else {
        None
    };
    let applied_shared = if pull_settings && selection.sync_settings {
        raw_shared
    } else {
        None
    };
    let applied_desktop = if pull_settings && selection.sync_settings {
        raw_desktop
    } else {
        None
    };

    let ts = now_ms();
    let mut doc = prev_doc.clone();
    if upload_after_merge {
        let merged_devices = applied_devices.as_deref().unwrap_or(local_devices);
        let merged_frontend = FrontendPrefs {
            shared: applied_shared.clone().or_else(|| frontend.shared.clone()),
            desktop: applied_desktop.clone().or_else(|| frontend.desktop.clone()),
        };
        let mut profile = build_local_profile(cfg, merged_devices, effective_host_code, &merged_frontend);
        if let Some(srv) = &applied_server {
            profile.server = Some(srv.clone());
        }
        profile.updated_at = ts;
        doc.schema_version = SCHEMA_VERSION;
        doc.updated_at = ts;
        doc.latest_profile_id = cfg.profile_id.clone();
        doc.profiles.insert(cfg.profile_id.clone(), profile);
        let should_archive = prev_doc.updated_at > 0
            && ts.saturating_sub(prev_doc.updated_at) >= AUTO_SYNC_ARCHIVE_COOLDOWN_MS;
        archive_and_prune(cfg, Some(&prev_doc), &mut doc, should_archive)?;
    }

    let mut updated_cfg = cfg.clone();
    updated_cfg.cached_peer_direct_addrs = collect_peer_direct_addrs(&doc, &cfg.profile_id);
    updated_cfg.last_sync_at = ts;
    updated_cfg.last_sync_status = "ok".into();
    let _ = save_config(&updated_cfg);

    let profiles = list_profiles(&doc, &cfg.profile_id);
    let backups = if account_sync_mode() {
        Vec::new()
    } else {
        sorted_backups(&doc.backups)
    };
    Ok(SyncActionResult {
        ok: true,
        message: if upload_after_merge {
            "sync_ok".to_string()
        } else {
            "restore_ok".to_string()
        },
        synced_at: ts,
        profiles,
        backups,
        applied_devices,
        applied_server,
        applied_shared,
        applied_desktop,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dev(code: &str, name: &str, last_used: i64) -> SyncDevice {
        SyncDevice {
            code: code.into(),
            alias: None,
            name: name.into(),
            os: "OS".into(),
            host_key: None,
            last_used,
            swap_ctrl_command: false,
            mouse: None,
            quality: None,
            auto_unlock: false,
            unlock_auto_submit: true,
            unlock_method: None,
        }
    }

    #[test]
    fn remote_url_joins_cleanly() {
        assert_eq!(
            remote_file_url("https://dav.example.com/dav/Airhand", "airhand-sync.json").unwrap(),
            "https://dav.example.com/dav/Airhand/airhand-sync.json"
        );
        assert_eq!(
            remote_file_url("https://dav.example.com/dav/Airhand/", "/custom.json").unwrap(),
            "https://dav.example.com/dav/Airhand/custom.json"
        );
        assert_eq!(
            remote_file_url("https://dav.example.com/dav/my.json", "airhand-sync.json").unwrap(),
            "https://dav.example.com/dav/my.json"
        );
        assert!(remote_file_url("ftp://bad", "a.json").is_err());
    }

    #[test]
    fn selective_profile_reuse_excludes_self_and_includes_peer_host() {
        // 场景：A(Windows, 111111) 有 [B=222222, C=333333]；B(Android, 222222) 有 [A=111111, C=333333]。
        // 当 C(Android, 333333) 从 B 同步连接列表时，应自动排除自身 333333，并得到 A(111111) 与 B(222222)！
        let mut doc = SyncDocument {
            schema_version: SCHEMA_VERSION,
            updated_at: 2000,
            latest_profile_id: "android-b".into(),
            profiles: BTreeMap::new(),
            backups: Vec::new(),
        };
        doc.profiles.insert(
            "win-a".into(),
            DeviceProfile {
                profile_id: "win-a".into(),
                device_name: "PC-A".into(),
                platform: "windows".into(),
                host_code: Some("111111".into()),
                host_os: "Windows 11".into(),
                updated_at: 1000,
                devices: vec![dev("222222", "Tab-B", 1000), dev("333333", "Phone-C", 900)],
                ..Default::default()
            },
        );
        doc.profiles.insert(
            "android-b".into(),
            DeviceProfile {
                profile_id: "android-b".into(),
                device_name: "Tab-B".into(),
                platform: "android".into(),
                host_code: Some("222222".into()),
                host_os: "Android 15".into(),
                updated_at: 2000,
                devices: vec![dev("111111", "PC-A", 1900), dev("333333", "Phone-C", 1800)],
                ..Default::default()
            },
        );

        let result = select_devices(
            &doc,
            "android-b",
            "android-c",
            Some("333333"),
            &[],
            &BTreeMap::new(),
            false,
        );
        let codes: Vec<&str> = result.iter().map(|d| d.code.as_str()).collect();
        assert!(codes.contains(&"111111"), "应包含 B 列表中的 A");
        assert!(codes.contains(&"222222"), "应包含来源设备 B 自身");
        assert!(!codes.contains(&"333333"), "不应把本机 C 自身加进列表");
    }

    #[test]
    fn merge_respects_deletion_tombstones_and_preserves_local_resume() {
        let mut doc = SyncDocument::default();
        doc.profiles.insert(
            "win-a".into(),
            DeviceProfile {
                profile_id: "win-a".into(),
                device_name: "PC-A".into(),
                platform: "windows".into(),
                updated_at: 3000,
                devices: vec![dev("444444", "OldHost", 1000), dev("555555", "KeepHost", 2500)],
                ..Default::default()
            },
        );
        let mut local_deleted = BTreeMap::new();
        local_deleted.insert("444444".to_string(), 2000); // 2000 > 1000 -> 已删除不复活

        let local = vec![Device {
            code: "555555".into(),
            alias: Some("本地备注".into()),
            name: "KeepHost".into(),
            os: "Windows".into(),
            resume: Some(airhand_proto::signal::ResumeToken::from([7u8; 16])),
            host_key: None,
            last_used: 2000,
            quality: None,
            mouse: Some("game".into()),
            swap_ctrl_command: false,
            server: None,
        }];

        let merged = select_devices(
            &doc,
            SOURCE_ALL,
            "win-self",
            None,
            &local,
            &local_deleted,
            true,
        );
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].code, "555555");
        assert_eq!(
            merged[0].resume,
            Some(airhand_proto::signal::ResumeToken::from([7u8; 16]))
        );
        assert_eq!(merged[0].mouse.as_deref(), Some("game"));
    }

    #[test]
    fn utc_compact_and_snapshot_filename_format_cleanly() {
        assert_eq!(format_utc_compact(0), "19700101-000000-000");
        assert_eq!(
            format_utc_compact(1_733_409_275_123),
            "20241205-143435-123"
        );
        assert_eq!(
            backup_snapshot_filename("https://dav.example.com/dav/airhand-sync.json", 0),
            "airhand-sync.bak-19700101-000000-000.json"
        );
        assert_eq!(
            sibling_file_url(
                "https://dav.example.com/dav/airhand-sync.json",
                "airhand-sync.bak-19700101-000000-000.json"
            )
            .unwrap(),
            "https://dav.example.com/dav/airhand-sync.bak-19700101-000000-000.json"
        );
    }

    #[test]
    #[ignore = "requires live WebDAV env vars AIRHAND_WEBDAV_TEST_URL/USER/PASS"]
    fn live_webdav_roundtrip_and_cleanup() {
        let url = std::env::var("AIRHAND_WEBDAV_TEST_URL").expect("AIRHAND_WEBDAV_TEST_URL");
        let username = std::env::var("AIRHAND_WEBDAV_TEST_USER").unwrap_or_default();
        let password = std::env::var("AIRHAND_WEBDAV_TEST_PASS").unwrap_or_default();
        let remote_file = format!("airhand-sync-selftest-{}.json", now_ms());

        let cfg_a = WebDavConfig {
            url: url.clone(),
            username: username.clone(),
            password: password.clone(),
            remote_file: remote_file.clone(),
            profile_id: "windows-device-a".into(),
            backup_retention: 2, // 保留最新 1 份 + 历史 1 份（共 2 份）
            ..Default::default()
        };
        let cfg_b = WebDavConfig {
            url: url.clone(),
            username: username.clone(),
            password: password.clone(),
            remote_file: remote_file.clone(),
            profile_id: "android-device-b".into(),
            backup_retention: 2,
            ..Default::default()
        };
        let cfg_c = WebDavConfig {
            url,
            username,
            password,
            remote_file,
            profile_id: "android-device-c".into(),
            backup_retention: 2,
            ..Default::default()
        };

        let cleanup = |cfg: &WebDavConfig, extra_snaps: &[String]| {
            if let Ok(main_url) = remote_file_url(&cfg.url, &cfg.remote_file) {
                for name in extra_snaps {
                    if let Ok(u) = sibling_file_url(&main_url, name) {
                        delete_remote_url(cfg, &u);
                    }
                }
                if let Ok(Some(doc)) = download_doc_at(cfg, &main_url) {
                    for b in &doc.backups {
                        if let Ok(u) = sibling_file_url(&main_url, &b.file_name) {
                            delete_remote_url(cfg, &u);
                        }
                    }
                }
                delete_remote_url(cfg, &main_url);
            }
        };

        let mut seen_snaps: Vec<String> = Vec::new();

        // 1. Test connection before file exists (404 + OPTIONS check)
        let initial = test_connection(&cfg_a).expect("initial WebDAV test_connection");
        assert!(initial.profiles.is_empty());
        assert!(initial.backups.is_empty());

        // 2. Backup #1: Device A (Windows, 111111) backs up [B=222222, C=333333]
        let a_devs = vec![
            Device {
                code: "222222".into(),
                alias: Some("Tab-B".into()),
                name: "Tab-B".into(),
                os: "Android 15".into(),
                resume: None,
                host_key: None,
                last_used: 1000,
                quality: None,
                mouse: None,
                swap_ctrl_command: false,
                server: None,
            },
            Device {
                code: "333333".into(),
                alias: Some("Phone-C".into()),
                name: "Phone-C".into(),
                os: "Android 15".into(),
                resume: None,
                host_key: None,
                last_used: 900,
                quality: None,
                mouse: None,
                swap_ctrl_command: false,
                server: None,
            },
        ];
        let a_res = backup_now(
            &cfg_a,
            &a_devs,
            Some("111111".into()),
            &FrontendPrefs {
                shared: Some(serde_json::json!({"muteHostAudio": true, "localCursor": false})),
                desktop: Some(serde_json::json!({"enhance": "medium"})),
            },
        );
        if a_res.is_err() {
            cleanup(&cfg_a, &seen_snaps);
        }
        let a_res = a_res.expect("backup_now #1 device A");
        assert_eq!(a_res.profiles.len(), 1);
        assert_eq!(a_res.backups.len(), 0);

        // 3. Backup #2: Device B backs up -> archives Backup #1 (1 history + 1 latest = 2)
        let b_devs = vec![
            Device {
                code: "111111".into(),
                alias: Some("PC-A".into()),
                name: "PC-A".into(),
                os: "Windows 11".into(),
                resume: None,
                host_key: None,
                last_used: 2000,
                quality: None,
                mouse: None,
                swap_ctrl_command: false,
                server: None,
            },
            Device {
                code: "333333".into(),
                alias: Some("Phone-C".into()),
                name: "Phone-C".into(),
                os: "Android 15".into(),
                resume: None,
                host_key: None,
                last_used: 1800,
                quality: None,
                mouse: None,
                swap_ctrl_command: false,
                server: None,
            },
        ];
        let b_res = backup_now(
            &cfg_b,
            &b_devs,
            Some("222222".into()),
            &FrontendPrefs {
                shared: Some(serde_json::json!({"muteHostAudio": false, "localCursor": true})),
                desktop: None,
            },
        );
        if b_res.is_err() {
            cleanup(&cfg_a, &seen_snaps);
        }
        let b_res = b_res.expect("backup_now #2 device B");
        assert_eq!(b_res.profiles.len(), 2);
        assert_eq!(b_res.backups.len(), 1, "retention=2 should keep 1 historical snapshot");
        let snap1 = b_res.backups[0].file_name.clone();
        seen_snaps.push(snap1.clone());

        // 4. Backup #3: Device A backs up again with retention=2 -> archives #2 and auto-deletes snap1!
        let a2_res = backup_now(
            &cfg_a,
            &a_devs,
            Some("111111".into()),
            &FrontendPrefs {
                shared: Some(serde_json::json!({"muteHostAudio": false})),
                desktop: None,
            },
        );
        if a2_res.is_err() {
            cleanup(&cfg_a, &seen_snaps);
        }
        let a2_res = a2_res.expect("backup_now #3 device A");
        assert_eq!(a2_res.backups.len(), 1, "retention=2 should prune oldest snapshot");
        let snap2 = a2_res.backups[0].file_name.clone();
        assert_ne!(snap1, snap2);
        seen_snaps.push(snap2.clone());

        // Verify snap1 was actually deleted on WebDAV
        let main_url = remote_file_url(&cfg_a.url, &cfg_a.remote_file).unwrap();
        let snap1_url = sibling_file_url(&main_url, &snap1).unwrap();
        let snap1_gone = download_doc_at(&cfg_a, &snap1_url).unwrap();
        assert!(snap1_gone.is_none(), "expired snapshot should be deleted from WebDAV");

        // 5. Device C selectively restores ONLY devices from Device B inside historical snapshot snap2
        let c_res = pull_or_sync(
            &cfg_c,
            &SyncSelection {
                source_profile: "android-device-b".into(),
                sync_devices: true,
                sync_server: false,
                sync_settings: false,
                backup_file: Some(snap2),
            },
            &[],
            Some("333333".into()),
            &FrontendPrefs::default(),
            false,
        );
        cleanup(&cfg_a, &seen_snaps);
        let c_res = c_res.expect("pull_or_sync device C from historical snap2");
        assert!(c_res.applied_server.is_none());
        assert!(c_res.applied_shared.is_none());
        let applied = c_res.applied_devices.expect("applied_devices");
        let codes: Vec<&str> = applied.iter().map(|d| d.code.as_str()).collect();
        assert!(codes.contains(&"111111"), "should include A from B's list");
        assert!(codes.contains(&"222222"), "should include source device B itself");
        assert!(!codes.contains(&"333333"), "should auto-exclude C itself");
    }
}
