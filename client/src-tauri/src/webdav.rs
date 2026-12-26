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
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use airhand_proto::session::QualitySettings;
use anyhow::{Context, Result, anyhow, bail};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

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
const REPO_WATCH_TIMEOUT: Duration = Duration::from_secs(35);

static SYNC_ACTION_LOCK: Mutex<()> = Mutex::new(());
static LEGACY_CONFIG_MIGRATION_LOCK: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct RepoWatchSnapshot {
    pub revision: String,
    pub profile_revisions: BTreeMap<String, String>,
}

/// Serialize manual, startup, periodic, and realtime sync actions within this process.
pub fn with_sync_lock<T>(action: impl FnOnce() -> Result<T>) -> Result<T> {
    let _guard = SYNC_ACTION_LOCK
        .lock()
        .map_err(|_| anyhow!("cloud sync lock is unavailable"))?;
    action()
}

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
    std::env::consts::OS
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
    /// 云端账号同步缓存的桌面端 Tailscale 在线节点列表（供 iOS 等无 CLI 端自动补全 SSH 扫描）
    #[serde(default)]
    pub cached_tailscale_peers: Vec<airhand_ssh::DiscoveredSshHost>,
    /// 当前账号作用域，仅驻留内存，不写入同步配置文件。
    #[serde(skip)]
    pub account_scope: Option<String>,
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
            cached_tailscale_peers: Vec::new(),
            account_scope: None,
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
    /// Server-merged preferences, independent of per-device timestamps.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preferences: Option<Value>,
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
    #[serde(default)]
    pub group: Option<String>,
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
            group: d.group.clone(),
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
            group: self
                .group
                .clone()
                .or_else(|| existing.and_then(|e| e.group.clone())),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct DeviceProfile {
    pub profile_id: String,
    /// Present only in an outgoing account patch. Empty means a device-only refresh.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changed_settings: Option<Vec<String>>,
    #[serde(default)]
    pub device_name: String,
    #[serde(default)]
    pub platform: String,
    #[serde(default)]
    pub host_code: Option<String>,
    /// 本机作为被控端的 Noise 公钥十六进制（供同账号其他端无需手连即可发起加密预览探测与直连验证）
    #[serde(default)]
    pub host_key: Option<String>,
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
    /// 已保存的 SSH / Linux 服务器列表（随账号 / WebDAV 跨端同步）
    #[serde(default)]
    pub ssh_hosts: Vec<crate::ssh::StoredSshHost>,
    /// 本机主动删除过的 SSH 主机 ID（用于跨端合并防复活）
    #[serde(default)]
    pub deleted_ssh_hosts: BTreeMap<String, i64>,
    /// 桌面端通过 `tailscale status --json` 发现的在线非手机节点列表，供同账号 Android 端自动补全 Tailscale SSH 扫描
    #[serde(default)]
    pub tailscale_peers: Vec<airhand_ssh::DiscoveredSshHost>,
}

/// 前端传来的桌面偏好快照（保存在 WebView localStorage 的项）
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct FrontendPrefs {
    #[serde(default)]
    pub shared: Option<Value>,
    #[serde(default)]
    pub desktop: Option<Value>,
    #[serde(default)]
    pub pending_local_settings: bool,
    #[serde(default)]
    pub changed_settings: Vec<String>,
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

fn config_path(account_scope: Option<&str>) -> Option<PathBuf> {
    let dir = dirs::config_dir()?;
    let dir = dir.join("airhand");
    match account_scope {
        Some(account_id) => Some(
            dir.join("accounts")
                .join(format!("webdav-{}.json", account_scope_key(account_id))),
        ),
        None => Some(dir.join("webdav.json")),
    }
}

fn account_scope_key(account_id: &str) -> String {
    Sha256::digest(account_id.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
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

impl StoredWebDavConfig {
    fn encode(mut cfg: WebDavConfig) -> Self {
        let password_sealed = if cfg!(windows) && !cfg.password.is_empty() {
            crate::config::secret::seal_device_code(&cfg.password).ok()
        } else {
            None
        };
        if password_sealed.is_some() {
            cfg.password.clear();
        }
        Self { cfg, password_sealed }
    }

    fn decode(mut self) -> WebDavConfig {
        if let Some(sealed) = self.password_sealed.as_deref() {
            #[cfg(windows)]
            if let Ok(plain) = crate::config::secret::open_device_code(sealed) {
                self.cfg.password = plain;
            }
            #[cfg(not(windows))]
            if self.cfg.password.is_empty() {
                self.cfg.password = sealed.to_string();
            }
        }
        self.cfg
    }
}

pub fn load_config() -> WebDavConfig {
    let account_scope = if crate::config::auth_required() {
        crate::account::load_session().map(|session| session.user_id)
    } else {
        None
    };
    let scoped_path = config_path(account_scope.as_deref());
    let scoped_config_exists = scoped_path.as_ref().is_some_and(|path| path.exists());
    let stored_config = |path: Option<PathBuf>| {
        path.and_then(|path| std::fs::read_to_string(path).ok())
            .and_then(|text| serde_json::from_str::<StoredWebDavConfig>(&text).ok())
            .map(StoredWebDavConfig::decode)
    };
    let mut cfg = match (account_scope.as_deref(), scoped_config_exists) {
        (Some(_), true) => stored_config(scoped_path),
        (Some(user_id), false) => {
            let legacy = stored_config(config_path(None));
            let can_migrate = legacy.is_some()
                && LEGACY_CONFIG_MIGRATION_LOCK
                    .lock()
                    .ok()
                    .is_some_and(|_guard| claim_legacy_webdav_owner(user_id));
            Some(if can_migrate {
                migrate_legacy_config_for_account(legacy.as_ref().expect("checked above"))
            } else {
                WebDavConfig::default()
            })
        }
        (None, _) => stored_config(config_path(None)),
    }
    .unwrap_or_default();
    cfg.account_scope = account_scope;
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

/// Assign the old device-wide sync preferences to the first account that migrates them.
/// The marker stores only a hash, and create_new prevents competing accounts from claiming it.
fn claim_legacy_webdav_owner(user_id: &str) -> bool {
    let Some(marker_path) = config_path(None)
        .and_then(|path| path.parent().map(|parent| parent.join("accounts")))
        .map(|directory| directory.join("legacy-webdav-owner"))
    else {
        return false;
    };
    claim_legacy_webdav_owner_at(&marker_path, user_id).unwrap_or(false)
}

fn claim_legacy_webdav_owner_at(marker_path: &Path, user_id: &str) -> Result<bool> {
    let owner = account_scope_key(user_id);
    if let Ok(existing) = std::fs::read_to_string(marker_path) {
        return Ok(existing.trim() == owner);
    }
    let parent = marker_path
        .parent()
        .ok_or_else(|| anyhow!("legacy WebDAV migration marker path is invalid"))?;
    std::fs::create_dir_all(parent)?;
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    match options.open(marker_path) {
        Ok(mut marker) => {
            if let Err(error) = marker
                .write_all(owner.as_bytes())
                .and_then(|_| marker.sync_all())
            {
                let _ = std::fs::remove_file(marker_path);
                return Err(error.into());
            }
            Ok(true)
        }
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            Ok(std::fs::read_to_string(marker_path)?.trim() == owner)
        }
        Err(error) => Err(error.into()),
    }
}

fn migrate_legacy_config_for_account(legacy: &WebDavConfig) -> WebDavConfig {
    let mut scoped = WebDavConfig::default();
    scoped.auto_sync = legacy.auto_sync;
    scoped.auto_sync_interval_min = legacy.auto_sync_interval_min;
    scoped.sync_devices = legacy.sync_devices;
    scoped.sync_settings = legacy.sync_settings;
    scoped
}

pub fn cached_peer_direct_addrs() -> Vec<String> {
    let cfg = load_config();
    if cfg.sync_devices { cfg.cached_peer_direct_addrs } else { Vec::new() }
}

#[allow(dead_code)]
pub fn cached_tailscale_peers() -> Vec<airhand_ssh::DiscoveredSshHost> {
    let cfg = load_config();
    if cfg.sync_devices { cfg.cached_tailscale_peers } else { Vec::new() }
}

pub fn collect_tailscale_peers(
    doc: &SyncDocument,
    self_profile_id: &str,
) -> Vec<airhand_ssh::DiscoveredSshHost> {
    let mut by_host: BTreeMap<String, airhand_ssh::DiscoveredSshHost> = BTreeMap::new();
    for (pid, prof) in &doc.profiles {
        if pid == self_profile_id || prof.profile_id == self_profile_id {
            continue;
        }
        for peer in &prof.tailscale_peers {
            let host = peer.host.trim();
            if host.is_empty() {
                continue;
            }
            let key = host.to_ascii_lowercase();
            let entry = by_host.entry(key).or_insert_with(|| peer.clone());
            if entry.hostname.trim().is_empty() && !peer.hostname.trim().is_empty() {
                entry.hostname.clone_from(&peer.hostname);
            }
            if entry.dns_name.trim().is_empty() && !peer.dns_name.trim().is_empty() {
                entry.dns_name.clone_from(&peer.dns_name);
            }
            if entry.os.trim().is_empty() && !peer.os.trim().is_empty() {
                entry.os.clone_from(&peer.os);
            }
            entry.tailscale_ssh |= peer.tailscale_ssh;
            entry.ssh_open |= peer.ssh_open;
        }
    }
    by_host.into_values().take(128).collect()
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
    let path = config_path(cfg.account_scope.as_deref())
        .ok_or_else(|| anyhow!("cannot resolve user config directory"))?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut disk = cfg.clone();
    if !disk.sync_devices {
        disk.cached_peer_direct_addrs.clear();
        disk.cached_tailscale_peers.clear();
    }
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
    let stored = StoredWebDavConfig::encode(disk);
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
        if devices::valid_code(&p.code) && !next_codes.contains(p.code.as_str()) {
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
        .max_redirects(if account_sync_mode() { 0 } else { 10 })
        .proxy(None)
        .build()
        .into()
}

fn proxy_fallback_agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(HTTP_TIMEOUT))
        .http_status_as_error(false)
        .max_redirects(if account_sync_mode() { 0 } else { 10 })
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

fn account_repo_changes_url() -> Result<String> {
    let base = crate::config::auth_url();
    if base.is_empty() {
        bail!("AUTH:not_configured");
    }
    Ok(format!("{base}/v1/repo/changes"))
}

fn repo_watch_agent(direct: bool) -> ureq::Agent {
    let builder = ureq::Agent::config_builder()
        .timeout_global(Some(REPO_WATCH_TIMEOUT))
        .http_status_as_error(false)
        .max_redirects(0);
    if direct {
        builder.proxy(None).build().into()
    } else {
        builder.build().into()
    }
}

fn request_repo_watch(
    agent: &ureq::Agent,
    url: &str,
    token: &str,
    revision: Option<&str>,
) -> Result<(u16, String)> {
    let mut request = agent
        .get(url)
        .header("Authorization", &format!("Bearer {token}"));
    if let Some(revision) = revision {
        request = request.header("If-None-Match", revision);
    }
    let mut response = request
        .call()
        .context("account sync watch request failed")?;
    let status = response.status().as_u16();
    let body = response.body_mut().read_to_string().unwrap_or_default();
    Ok((status, body))
}

/// Wait for a change to this authenticated account's shared sync document.
pub fn watch_account_repo(cfg: &WebDavConfig, revision: Option<&str>) -> Result<RepoWatchSnapshot> {
    if !account_sync_mode() {
        bail!("AUTH:disabled");
    }
    let session = current_sync_session(cfg)?;
    let url = account_repo_changes_url()?;
    let (status, body) = match request_repo_watch(
        &repo_watch_agent(true),
        &url,
        &session.access_token,
        revision,
    ) {
        Ok(response) => response,
        Err(first_error) => match request_repo_watch(
            &repo_watch_agent(false),
            &url,
            &session.access_token,
            revision,
        ) {
            Ok(response) => response,
            Err(_) => return Err(first_error),
        },
    };
    if status == 401 || status == 403 {
        let value: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
        if crate::account::is_explicit_auth_rejection(status, &value) {
            crate::account::clear_if_current(&session.access_token);
        }
        return Err(anyhow!("{}", crate::account::map_api_error(status, &value)));
    }
    if status != 200 {
        bail!("account sync watch returned HTTP {status}");
    }
    let snapshot: RepoWatchSnapshot =
        serde_json::from_str(&body).context("account sync watch response is invalid")?;
    ensure_sync_account(cfg)?;
    Ok(snapshot)
}

fn resolve_sync_endpoint(cfg: &WebDavConfig) -> Result<(String, Option<String>)> {
    if account_sync_mode() {
        let session = current_sync_session(cfg)?;
        let token = session.access_token;
        return Ok((account_repo_url()?, Some(format!("Bearer {token}"))));
    }
    Ok((
        remote_file_url(&cfg.url, &cfg.remote_file)?,
        auth_header(&cfg.username, &cfg.password),
    ))
}

fn resolve_auth_header(cfg: &WebDavConfig) -> Result<Option<String>> {
    if account_sync_mode() {
        return Ok(Some(format!(
            "Bearer {}",
            current_sync_session(cfg)?.access_token
        )));
    }
    Ok(auth_header(&cfg.username, &cfg.password))
}

fn current_sync_session(cfg: &WebDavConfig) -> Result<crate::account::AccountSession> {
    let session = crate::account::load_session().ok_or_else(|| anyhow!("AUTH:unauthorized"))?;
    if cfg.account_scope.as_deref() != Some(session.user_id.as_str()) {
        bail!("AUTH:account_changed");
    }
    Ok(session)
}

fn ensure_sync_account(cfg: &WebDavConfig) -> Result<()> {
    if account_sync_mode() {
        current_sync_session(cfg)?;
    }
    Ok(())
}

pub fn ensure_current_account_scope(account_scope: Option<&str>) -> Result<()> {
    if !account_sync_mode() {
        return Ok(());
    }
    let current = crate::account::load_session()
        .ok_or_else(|| anyhow!("AUTH:unauthorized"))?;
    if account_scope != Some(current.user_id.as_str()) {
        bail!("AUTH:account_changed");
    }
    Ok(())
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

fn handle_account_http_failure(code: u16, body: &str, auth: Option<&str>) -> anyhow::Error {
    if account_sync_mode() && (code == 401 || code == 403) {
        let val: Value = serde_json::from_str(body).unwrap_or(Value::Null);
        if crate::account::is_explicit_auth_rejection(code, &val)
            && let Some(token) = auth.and_then(|s| s.strip_prefix("Bearer "))
        {
            crate::account::clear_if_current(token);
        }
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
        other => Err(handle_account_http_failure(other, &body, auth.as_deref())),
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
        other => Err(handle_account_http_failure(other, &body, auth.as_deref())),
    }
}

pub fn download_doc(cfg: &WebDavConfig) -> Result<Option<SyncDocument>> {
    let (file_url, _) = resolve_sync_endpoint(cfg)?;
    download_doc_at(cfg, &file_url)
}

pub fn upload_doc_at(cfg: &WebDavConfig, file_url: &str, doc: &SyncDocument) -> Result<()> {
    let body = if account_sync_mode() {
        serde_json::to_string(doc)?
    } else {
        serde_json::to_string_pretty(doc)?
    };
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
        Err(handle_account_http_failure(status, &resp_body, auth.as_deref()))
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

/// The account service merges this profile with the latest set under a per-user lock.
fn account_upload_document(doc: &SyncDocument, profile_id: &str) -> Result<SyncDocument> {
    let local = doc.profiles.get(profile_id)
        .ok_or_else(|| anyhow!("missing local sync profile"))?;
    Ok(SyncDocument {
        schema_version: doc.schema_version,
        updated_at: local.updated_at,
        latest_profile_id: profile_id.to_owned(),
        profiles: BTreeMap::from([(profile_id.to_owned(), local.clone())]),
        preferences: None,
        backups: Vec::new(),
    })
}

fn preserve_disabled_account_scopes(
    cfg: &WebDavConfig,
    previous: Option<&SyncDocument>,
    next: &mut SyncDocument,
) -> Result<()> {
    let profile = next.profiles.get_mut(&cfg.profile_id)
        .ok_or_else(|| anyhow!("missing local sync profile"))?;
    let empty = DeviceProfile::default();
    let old = previous
        .and_then(|document| document.profiles.get(&cfg.profile_id))
        .unwrap_or(&empty);
    if !cfg.sync_devices {
        profile.host_code.clone_from(&old.host_code);
        profile.direct_addrs.clone_from(&old.direct_addrs);
        profile.tailscale_peers.clone_from(&old.tailscale_peers);
        profile.devices.clone_from(&old.devices);
        profile.deleted_devices.clone_from(&old.deleted_devices);
        profile.ssh_hosts.clone_from(&old.ssh_hosts);
        profile.deleted_ssh_hosts.clone_from(&old.deleted_ssh_hosts);
    }
    if !cfg.sync_settings {
        profile.changed_settings = Some(Vec::new());
        profile.shared.clone_from(&old.shared);
        profile.desktop.clone_from(&old.desktop);
        profile.android.clone_from(&old.android);
    }
    if !cfg.sync_server {
        profile.server.clone_from(&old.server);
    }
    Ok(())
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
        preserve_disabled_account_scopes(cfg, prev_doc, next_doc)?;
        let local = account_upload_document(next_doc, &cfg.profile_id)?;
        return upload_doc_at(cfg, &main_url, &local);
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
                    if cur.group.is_none() {
                        cur.group = prev.group;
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
                    if cur.group.is_none() {
                        cur.group = cand.group.clone();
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
                host_key: prof.host_key.clone(),
                last_used: prof.updated_at.min(now_ms()),
                swap_ctrl_command: false,
                mouse: None,
                quality: None,
                auto_unlock: false,
                unlock_auto_submit: true,
                unlock_method: None,
                group: None,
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
                    if cur.group.is_none() {
                        cur.group = converted.group.clone();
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

/// 从远端文档合并 SSH / Linux 主机列表（按 ID 及 `username@host:port` 去重，尊重删除墓碑 `deleted_ssh_hosts`）
pub fn select_ssh_hosts(
    doc: &SyncDocument,
    source_profile: &str,
    local_hosts: &[crate::ssh::StoredSshHost],
    local_deleted: &BTreeMap<String, i64>,
    merge_with_local: bool,
) -> (Vec<crate::ssh::StoredSshHost>, BTreeMap<String, i64>) {
    let selected_profiles: Vec<&DeviceProfile> = if source_profile == SOURCE_ALL {
        doc.profiles.values().collect()
    } else if let Some(p) = doc.profiles.get(source_profile) {
        vec![p]
    } else if let Some(p) = doc.profiles.get(&doc.latest_profile_id) {
        vec![p]
    } else {
        doc.profiles.values().collect()
    };

    let mut all_deleted: BTreeMap<String, i64> = if merge_with_local {
        local_deleted.clone()
    } else {
        BTreeMap::new()
    };
    let mut by_id: HashMap<String, crate::ssh::StoredSshHost> = HashMap::new();

    if merge_with_local {
        for h in local_hosts {
            if !h.id.trim().is_empty() && !h.host.trim().is_empty() {
                by_id.insert(h.id.clone(), h.clone());
            }
        }
    }

    for prof in &selected_profiles {
        for (id, ts) in &prof.deleted_ssh_hosts {
            all_deleted
                .entry(id.clone())
                .and_modify(|v| *v = (*v).max(*ts))
                .or_insert(*ts);
        }
        for h in &prof.ssh_hosts {
            if h.id.trim().is_empty() || h.host.trim().is_empty() {
                continue;
            }
            let mut candidate = h.clone();
            if !candidate.has_credentials()
                && let Some(local) = local_hosts
                    .iter()
                    .find(|local| local.endpoint_key() == candidate.endpoint_key())
            {
                candidate.apply_credentials(local.credentials());
            }
            by_id
                .entry(candidate.id.clone())
                .and_modify(|cur| {
                    if candidate.effective_ts() > cur.effective_ts() {
                        *cur = candidate.clone();
                    }
                })
                .or_insert(candidate);
        }
    }

    // 过滤已被删除墓碑覆盖的条目
    if merge_with_local {
        by_id.retain(|id, h| match all_deleted.get(id) {
            Some(&del_ts) => h.effective_ts() >= del_ts,
            None => true,
        });
    }

    // 若两台设备独立添加了同一 `username@host:port`，保留最新修改的一条
    let mut by_endpoint: HashMap<String, crate::ssh::StoredSshHost> = HashMap::new();
    for h in by_id.into_values() {
        let ep = h.endpoint_key();
        by_endpoint
            .entry(ep)
            .and_modify(|cur| {
                if h.effective_ts() > cur.effective_ts() {
                    *cur = h.clone();
                }
            })
            .or_insert(h);
    }

    let merged = crate::ssh::normalize_ssh_hosts(by_endpoint.into_values().collect());
    (merged, all_deleted)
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
    let mut desktop = primary.and_then(|p| p.desktop.clone()).or_else(|| {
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
    if let Some(obj) = desktop.as_mut().and_then(Value::as_object_mut) {
        for key in DEVICE_LOCAL_DESKTOP_SETTINGS {
            obj.remove(*key);
        }
    }
    (server, shared, desktop)
}

/// 只属于某台电脑本机的设置：锁屏、防睡眠、暂停隔空投送、ScanDrop 地址/热键/保留天数。
/// 这些值来自那台电脑的 `config.toml`，随云同步带到别的设备会强行改掉对方本机的行为
/// （例如把另一台电脑的“结束远程后自动锁屏”打开），所以既不发布，也不应用。
pub(crate) const DEVICE_LOCAL_DESKTOP_SETTINGS: &[&str] = &[
    "lockOnEnd",
    "preventSleep",
    "pauseAwdl",
    "scandropUrl",
    "scandropHotkey",
    "dropTempDays",
];

/// Merge changes to unrelated fields while keeping edits still queued on this device.
fn account_preferences(
    doc: &SyncDocument,
    pending: &[String],
) -> (Option<Value>, Option<Value>) {
    let (_, legacy_shared, legacy_desktop) = select_settings(doc, SOURCE_ALL);
    let mut shared = doc.preferences.as_ref().and_then(|p| p.get("shared")).cloned()
        .or(legacy_shared).unwrap_or_else(|| serde_json::json!({}));
    let mut desktop = doc.preferences.as_ref().and_then(|p| p.get("desktop")).cloned()
        .or(legacy_desktop).unwrap_or_else(|| serde_json::json!({}));
    if doc.preferences.is_none() {
        if let Some(android) = doc.profiles.get(&doc.latest_profile_id).and_then(|p| p.android.as_ref()) {
            if let Some(obj) = shared.as_object_mut() {
                for (key, alias) in [("themeMode", "themeMode"), ("autoClipboardSync", "enableClipboardSync")] {
                    if let Some(value) = android.get(alias) {
                        obj.entry(key).or_insert_with(|| value.clone());
                    }
                }
                if let Some(show) = android.get("autoShowKeyboard").and_then(Value::as_bool) {
                    let keyboard = if !show { "off" } else if android.get("autoUseVirtualKeyboard") == Some(&Value::Bool(true)) {
                        "virtual"
                    } else {
                        "system"
                    };
                    obj.entry("autoKeyboard").or_insert_with(|| Value::String(keyboard.into()));
                }
            }
        }
    }
    // Shared values supersede platform aliases from earlier clients.
    if let Some(obj) = desktop.as_object_mut() {
        for key in ["autoKeyboard", "themeMode"] {
            if let Some(value) = shared.get(key) {
                obj.insert(key.into(), value.clone());
            }
        }
        // 旧版同步文档里可能还留着其他电脑的本机设置，一律不应用。
        for key in DEVICE_LOCAL_DESKTOP_SETTINGS {
            obj.remove(*key);
        }
    }
    let filtered = |mut section: Value, name: &str| {
        let obj = section.as_object_mut()?;
        obj.retain(|key, _| !pending.iter().any(|edit| edit == "*" || edit == &format!("{name}.{key}")));
        (!obj.is_empty()).then_some(section)
    };
    (filtered(shared, "shared"), filtered(desktop, "desktop"))
}

fn overlay_settings(local: &Option<Value>, changes: &Option<Value>) -> Option<Value> {
    let mut merged = local.as_ref().and_then(Value::as_object).cloned().unwrap_or_default();
    if let Some(remote) = changes.as_ref().and_then(Value::as_object) {
        merged.extend(remote.clone());
    }
    (!merged.is_empty()).then_some(Value::Object(merged))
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
    desktop_obj.insert(
        "updateChannel".into(),
        serde_json::to_value(settings.update_channel).unwrap_or(Value::String("stable".into())),
    );
    desktop_obj.insert("checkUpdates".into(), Value::Bool(settings.check_updates));
    // 锁屏 / 防睡眠 / 暂停隔空投送 / ScanDrop 是本机设置，不随云同步发布（见 DEVICE_LOCAL_DESKTOP_SETTINGS）。
    for key in DEVICE_LOCAL_DESKTOP_SETTINGS {
        desktop_obj.remove(*key);
    }

    let self_devices: Vec<SyncDevice> = local_devices
        .iter()
        .filter(|d| devices::valid_code(&d.code) && host_code.as_deref() != Some(d.code.as_str()))
        .map(SyncDevice::from_desktop)
        .collect();

    let ssh_store = if cfg.sync_devices {
        crate::ssh::load_hosts_store_for_scope(cfg.account_scope.as_deref())
    } else {
        crate::ssh::SshHostsFile::default()
    };
    #[cfg(target_os = "ios")]
    let tailscale_peers = Vec::new();
    #[cfg(not(target_os = "ios"))]
    let tailscale_peers = if cfg.sync_devices {
        airhand_ssh::list_tailscale_peers_sync()
    } else {
        Vec::new()
    };

    #[cfg(target_os = "ios")]
    let host_key: Option<String> = None;
    #[cfg(not(target_os = "ios"))]
    let host_key = crate::config::host_security().key.map(|k| {
        airhand_link::secure::hex(airhand_link::secure::Identity::from_private(k).public())
    });

    DeviceProfile {
        profile_id: cfg.profile_id.clone(),
        changed_settings: account_sync_mode().then(|| frontend.changed_settings.clone()),
        device_name: hostname,
        platform: current_platform().to_string(),
        host_code,
        host_key,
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
        #[cfg(target_os = "ios")]
        direct_addrs: Vec::new(),
        #[cfg(not(target_os = "ios"))]
        direct_addrs: airhand_link::direct::local_direct_addrs(
            airhand_link::direct_listen::DEFAULT_DIRECT_PORT,
        ),
        ssh_hosts: crate::ssh::public_hosts(&ssh_store.hosts),
        deleted_ssh_hosts: ssh_store.deleted,
        tailscale_peers,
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
    ensure_sync_account(cfg)?;
    upload_backup(cfg, local_devices, host_code, frontend, prev_doc, true)
}

fn upload_backup(
    cfg: &WebDavConfig,
    local_devices: &[Device],
    host_code: Option<String>,
    frontend: &FrontendPrefs,
    prev_doc: Option<SyncDocument>,
    overwrite: bool,
) -> Result<SyncActionResult> {
    let mut doc = prev_doc.clone().unwrap_or_else(|| SyncDocument {
        schema_version: SCHEMA_VERSION,
        updated_at: 0,
        latest_profile_id: String::new(),
        profiles: BTreeMap::new(),
        preferences: None,
        backups: Vec::new(),
    });
    let effective_host_code = host_code
        .or_else(|| {
            doc.profiles
                .get(&cfg.profile_id)
                .and_then(|p| p.host_code.clone())
        })
        .or_else(crate::config::saved_host_code_digits)
        .filter(|_| !cfg!(target_os = "ios"));
    let mut profile = build_local_profile(cfg, local_devices, effective_host_code, frontend);
    if account_sync_mode() && cfg.sync_settings && overwrite {
        profile.changed_settings = Some(vec!["*".to_owned()]);
    }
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
    if cfg.sync_devices {
        updated_cfg.cached_peer_direct_addrs = collect_peer_direct_addrs(&doc, &cfg.profile_id);
        updated_cfg.cached_tailscale_peers = collect_tailscale_peers(&doc, &cfg.profile_id);
    }
    updated_cfg.last_sync_at = ts;
    updated_cfg.last_sync_status = "ok".into();
    save_config(&updated_cfg)?;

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
    pull_or_sync_mode(
        cfg,
        selection,
        local_devices,
        host_code,
        frontend,
        upload_after_merge,
        upload_after_merge,
    )
}

/// Apply newer account data from the shared document without publishing this device's profile.
pub fn pull_remote_changes(
    cfg: &WebDavConfig,
    selection: &SyncSelection,
    local_devices: &[Device],
    host_code: Option<String>,
    frontend: &FrontendPrefs,
) -> Result<SyncActionResult> {
    if !account_sync_mode() {
        bail!("AUTH:disabled");
    }
    let upload_local = selection.sync_settings && frontend.pending_local_settings;
    pull_or_sync_mode(
        cfg,
        selection,
        local_devices,
        host_code,
        frontend,
        upload_local,
        true,
    )
}

fn pull_or_sync_mode(
    cfg: &WebDavConfig,
    selection: &SyncSelection,
    local_devices: &[Device],
    host_code: Option<String>,
    frontend: &FrontendPrefs,
    upload_after_merge: bool,
    merge_with_local: bool,
) -> Result<SyncActionResult> {
    if account_sync_mode()
        && (selection.sync_devices != cfg.sync_devices
            || selection.sync_settings != cfg.sync_settings
            || selection.sync_server
            || selection.source_profile != SOURCE_ALL)
    {
        bail!("sync settings changed");
    }
    let (main_url, _) = resolve_sync_endpoint(cfg)?;
    let existing_doc = download_doc_at(cfg, &main_url)?;
    ensure_sync_account(cfg)?;
    let Some(prev_doc) = existing_doc else {
        if upload_after_merge {
            // A concurrent first upload from another device must not turn
            // automatic initialization into an explicit overwrite.
            return upload_backup(cfg, local_devices, host_code, frontend, None, false);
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
        .or_else(crate::config::saved_host_code_digits)
        .filter(|_| !cfg!(target_os = "ios"));

    let applied_devices = if selection.sync_devices {
        // 同步合并 SSH / Linux 主机库并立即落盘，确保后续上传的本地档案包含最新合并结果
        crate::ssh::update_hosts_for_sync(cfg.account_scope.as_deref(), |local| {
            let (hosts, deleted) = select_ssh_hosts(
                &source_doc,
                &selection.source_profile,
                &local.hosts,
                &local.deleted,
                merge_with_local,
            );
            crate::ssh::SshHostsFile { hosts, deleted }
        })?;
        Some(select_devices(
            &source_doc,
            &selection.source_profile,
            &cfg.profile_id,
            effective_host_code.as_deref(),
            local_devices,
            &cfg.deleted_devices,
            merge_with_local,
        ))
    } else {
        None
    };

    let pull_settings = !(frontend.pending_local_settings && upload_after_merge)
        && (!merge_with_local
        || should_pull_remote_settings_on_merge(
            &source_doc,
            &selection.source_profile,
            &cfg.profile_id,
            cfg.last_sync_at,
        ));
    let (raw_server, raw_shared, raw_desktop) =
        select_settings(&source_doc, &selection.source_profile);
    let applied_server = if pull_settings && selection.sync_server && !crate::config::addresses_locked() {
        raw_server.filter(|s| !s.server.trim().is_empty())
    } else {
        None
    };
    let (applied_shared, applied_desktop) = if !selection.sync_settings {
        (None, None)
    } else if account_sync_mode() && selection.source_profile == SOURCE_ALL {
        let pending = if merge_with_local { frontend.changed_settings.as_slice() } else { &[] };
        account_preferences(&source_doc, pending)
    } else if pull_settings {
        (raw_shared, raw_desktop)
    } else {
        (None, None)
    };

    let ts = now_ms();
    let mut doc = prev_doc.clone();
    if upload_after_merge {
        let merged_devices = applied_devices.as_deref().unwrap_or(local_devices);
        let merged_frontend = FrontendPrefs {
            shared: overlay_settings(&frontend.shared, &applied_shared),
            desktop: overlay_settings(&frontend.desktop, &applied_desktop),
            ..frontend.clone()
        };
        let mut profile = build_local_profile(cfg, merged_devices, effective_host_code, &merged_frontend);
        if account_sync_mode() {
            profile.desktop = overlay_settings(&profile.desktop, &applied_desktop);
        }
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

    ensure_sync_account(cfg)?;
    let mut updated_cfg = cfg.clone();
    if cfg.sync_devices && selection.sync_devices {
        updated_cfg.cached_peer_direct_addrs = collect_peer_direct_addrs(&doc, &cfg.profile_id);
        updated_cfg.cached_tailscale_peers = collect_tailscale_peers(&doc, &cfg.profile_id);
    }
    updated_cfg.last_sync_at = ts;
    updated_cfg.last_sync_status = "ok".into();
    save_config(&updated_cfg)?;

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
        } else if merge_with_local {
            "pull_ok".to_string()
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

    #[test]
    fn account_upload_only_sends_the_local_profile() {
        let mut doc = SyncDocument::default();
        for id in ["desktop", "phone"] {
            doc.profiles.insert(id.to_owned(), DeviceProfile {
                profile_id: id.to_owned(),
                updated_at: 37,
                ..Default::default()
            });
        }
        let upload = account_upload_document(&doc, "desktop").unwrap();
        assert_eq!(upload.profiles.len(), 1);
        assert_eq!(upload.latest_profile_id, "desktop");
        assert_eq!(upload.updated_at, 37);
        assert!(!upload.profiles.contains_key("phone"));
        assert_eq!(doc.profiles.len(), 2);
        assert!(account_upload_document(&doc, "missing").is_err());
    }

    #[test]
    fn account_edits_are_merged_per_field_and_ignore_device_timestamps() {
        let doc: SyncDocument = serde_json::from_value(serde_json::json!({
            "preferences": {
                "shared": {"themeMode":"dark", "autoClipboardSync":false, "autoKeyboard":"virtual"},
                "desktop": {"themeMode":"light", "autoKeyboard":"off", "enhance":"medium"}
            },
            "profiles": {"pc":{"profileId":"pc","updatedAt":9000,"shared":{"autoClipboardSync":true}}}
        })).unwrap();
        let (shared, desktop) = account_preferences(&doc, &["shared.autoClipboardSync".into()]);
        let local = Some(serde_json::json!({"autoClipboardSync": true}));
        assert_eq!(overlay_settings(&local, &shared).unwrap()["autoClipboardSync"], true);
        let desktop = desktop.unwrap();
        assert_eq!(desktop["themeMode"], "dark");
        assert_eq!(desktop["autoKeyboard"], "virtual");
        assert_eq!(desktop["enhance"], "medium");
        assert_eq!(account_preferences(&doc, &[]).0.unwrap()["autoClipboardSync"], false);
        assert_eq!(account_preferences(&doc, &["*".into()]), (None, None));
    }

    #[test]
    fn legacy_android_preferences_are_compatible_with_desktop() {
        let doc: SyncDocument = serde_json::from_value(serde_json::json!({
            "latestProfileId":"phone",
            "profiles":{"phone":{"profileId":"phone","android":{
                "enableClipboardSync":false, "themeMode":"dark", "autoShowKeyboard":true, "autoUseVirtualKeyboard":true
            }}}
        })).unwrap();
        let (shared, desktop) = account_preferences(&doc, &[]);
        assert_eq!(shared.unwrap()["autoClipboardSync"], false);
        assert_eq!(desktop.unwrap(), serde_json::json!({"themeMode":"dark","autoKeyboard":"virtual"}));
    }

    #[test]
    fn device_local_desktop_settings_never_reach_other_devices() {
        // 旧版同步文档里带着锁屏 / 防睡眠 / 快传等本机设置，同步时必须丢弃。
        let doc: SyncDocument = serde_json::from_value(serde_json::json!({
            "preferences": {
                "shared": {"themeMode": "dark"},
                "desktop": {
                    "themeMode": "light", "autoKeyboard": "virtual", "enhance": "medium",
                    "lockOnEnd": true, "preventSleep": true, "pauseAwdl": true,
                    "scandropUrl": "https://drop.example", "scandropHotkey": "Ctrl+Alt+D",
                    "dropTempDays": 7, "updateChannel": "stable", "checkUpdates": true
                }
            },
            "profiles": {"pc": {"profileId": "pc", "updatedAt": 1, "desktop": {
                "themeMode": "light", "lockOnEnd": true, "preventSleep": true,
                "pauseAwdl": true, "scandropUrl": "https://drop.example",
                "scandropHotkey": "Ctrl+Alt+D", "dropTempDays": 7
            }}}
        })).unwrap();

        let (_, merged) = account_preferences(&doc, &[]);
        let merged = merged.unwrap();
        for key in DEVICE_LOCAL_DESKTOP_SETTINGS {
            assert!(merged.get(*key).is_none(), "account sync leaked {key}");
        }
        assert_eq!(merged["themeMode"], "dark");
        assert_eq!(merged["autoKeyboard"], "virtual");
        assert_eq!(merged["enhance"], "medium");
        assert_eq!(merged["updateChannel"], "stable");

        let (_, _, legacy) = select_settings(&doc, "pc");
        let legacy = legacy.unwrap();
        for key in DEVICE_LOCAL_DESKTOP_SETTINGS {
            assert!(legacy.get(*key).is_none(), "legacy sync leaked {key}");
        }
        assert_eq!(legacy["themeMode"], "light");
    }

    #[test]
    fn disabled_account_sync_scopes_preserve_cloud_data_and_do_not_publish_new_data() {
        let cfg = WebDavConfig {
            profile_id: "desktop".into(),
            sync_devices: false,
            sync_settings: false,
            sync_server: false,
            ..Default::default()
        };
        let old = DeviceProfile {
            profile_id: "desktop".into(),
            host_code: Some("123456".into()),
            direct_addrs: vec!["192.0.2.1:8123".into()],
            shared: Some(serde_json::json!({"localCursor": true})),
            desktop: Some(serde_json::json!({"themeMode": "dark"})),
            server: Some(ServerProfile { server: "old.example".into(), ..Default::default() }),
            devices: vec![dev("123456", "old-device", 1)],
            deleted_devices: BTreeMap::from([("654321".into(), 2)]),
            ..Default::default()
        };
        let previous = SyncDocument {
            profiles: BTreeMap::from([("desktop".into(), old.clone())]),
            ..Default::default()
        };
        let incoming = DeviceProfile {
            profile_id: "desktop".into(),
            host_code: Some("999999".into()),
            direct_addrs: vec!["192.0.2.2:8123".into()],
            shared: Some(serde_json::json!({"localCursor": false})),
            desktop: Some(serde_json::json!({"themeMode": "light"})),
            server: Some(ServerProfile { server: "new.example".into(), ..Default::default() }),
            devices: vec![dev("999999", "new-device", 3)],
            ..Default::default()
        };
        let mut next = SyncDocument {
            profiles: BTreeMap::from([("desktop".into(), incoming)]),
            ..Default::default()
        };
        preserve_disabled_account_scopes(&cfg, Some(&previous), &mut next).unwrap();
        let profile = next.profiles.get("desktop").unwrap();
        assert_eq!(profile.shared, old.shared);
        assert_eq!(profile.desktop, old.desktop);
        assert_eq!(profile.server.as_ref().unwrap().server, "old.example");
        assert_eq!(profile.host_code, old.host_code);
        assert_eq!(profile.direct_addrs, old.direct_addrs);
        assert_eq!(profile.devices, old.devices);
        assert_eq!(profile.deleted_devices, old.deleted_devices);

        let mut first_upload = SyncDocument {
            profiles: BTreeMap::from([("desktop".into(), DeviceProfile {
                profile_id: "desktop".into(),
                shared: Some(serde_json::json!({"localCursor": true})),
                server: old.server.clone(),
                host_code: old.host_code.clone(),
                direct_addrs: old.direct_addrs.clone(),
                devices: old.devices.clone(),
                ..Default::default()
            })]),
            ..Default::default()
        };
        preserve_disabled_account_scopes(&cfg, None, &mut first_upload).unwrap();
        let profile = first_upload.profiles.get("desktop").unwrap();
        assert!(profile.shared.is_none());
        assert!(profile.server.is_none());
        assert!(profile.devices.is_empty());
        assert!(profile.host_code.is_none());
        assert!(profile.direct_addrs.is_empty());
    }

    #[test]
    fn legacy_webdav_config_migrates_preferences_without_identity_or_credentials() {
        let legacy = WebDavConfig {
            url: "https://dav.example.invalid/private".into(),
            username: "other-account-user".into(),
            password: "other-account-password".into(),
            remote_file: "other-account-sync.json".into(),
            profile_id: "other-device-profile".into(),
            auto_sync: false,
            auto_sync_interval_min: 17,
            backup_retention: 12,
            sync_devices: false,
            sync_server: true,
            sync_settings: false,
            source_profile: "other-account-profile".into(),
            last_sync_at: 1234,
            last_sync_status: "other-account-status".into(),
            deleted_devices: BTreeMap::from([("123456".into(), 1234)]),
            cached_peer_direct_addrs: vec!["100.64.0.1:8123".into()],
            cached_tailscale_peers: Vec::new(),
            account_scope: None,
        };

        let scoped = migrate_legacy_config_for_account(&legacy);

        assert!(scoped.url.is_empty());
        assert!(scoped.username.is_empty());
        assert!(scoped.password.is_empty());
        assert_eq!(scoped.remote_file, DEFAULT_REMOTE_FILE);
        assert!(scoped.profile_id.is_empty());
        assert_eq!(scoped.auto_sync, legacy.auto_sync);
        assert_eq!(scoped.auto_sync_interval_min, legacy.auto_sync_interval_min);
        assert_eq!(scoped.sync_devices, legacy.sync_devices);
        assert_eq!(scoped.sync_settings, legacy.sync_settings);
        assert!(scoped.last_sync_at == 0);
        assert!(scoped.last_sync_status.is_empty());
        assert!(scoped.deleted_devices.is_empty());
        assert!(scoped.cached_peer_direct_addrs.is_empty());
    }

    #[test]
    fn legacy_webdav_config_can_only_be_claimed_by_the_first_account() {
        let directory = tempfile::tempdir().expect("temporary migration directory");
        let marker_path = directory
            .path()
            .join("accounts")
            .join("legacy-webdav-owner");

        assert!(claim_legacy_webdav_owner_at(&marker_path, "first-account").unwrap());
        assert!(claim_legacy_webdav_owner_at(&marker_path, "first-account").unwrap());
        assert!(!claim_legacy_webdav_owner_at(&marker_path, "second-account").unwrap());

        let stored_owner = std::fs::read_to_string(marker_path).unwrap();
        assert_eq!(stored_owner, account_scope_key("first-account"));
    }

    #[test]
    fn stored_webdav_password_survives_serialization() {
        let cfg = WebDavConfig {
            username: "fixture-user".into(),
            password: "disposable-dav-password".into(),
            ..Default::default()
        };
        let raw = serde_json::to_string(&StoredWebDavConfig::encode(cfg.clone())).unwrap();
        let stored: StoredWebDavConfig = serde_json::from_str(&raw).unwrap();
        assert_eq!(stored.decode(), cfg);
    }

    #[cfg(not(windows))]
    #[test]
    fn restores_legacy_unix_webdav_password() {
        let stored = StoredWebDavConfig {
            cfg: WebDavConfig::default(),
            password_sealed: Some("disposable-legacy-dav-password".into()),
        };
        let cfg = stored.decode();
        assert_eq!(cfg.password, "disposable-legacy-dav-password");
        assert!(StoredWebDavConfig::encode(cfg).password_sealed.is_none());
    }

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
            group: None,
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
            preferences: None,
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
            group: None,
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
                group: None,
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
                group: None,
            },
        ];
        let a_res = backup_now(
            &cfg_a,
            &a_devs,
            Some("111111".into()),
            &FrontendPrefs {
                shared: Some(serde_json::json!({"muteHostAudio": true, "localCursor": false})),
                desktop: Some(serde_json::json!({"enhance": "medium"})),
                ..Default::default()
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
                group: None,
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
                group: None,
            },
        ];
        let b_res = backup_now(
            &cfg_b,
            &b_devs,
            Some("222222".into()),
            &FrontendPrefs {
                shared: Some(serde_json::json!({"muteHostAudio": false, "localCursor": true})),
                desktop: None,
                ..Default::default()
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
                ..Default::default()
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

    #[test]
    fn select_ssh_hosts_merges_dedups_and_respects_tombstones() {
        let mk = |id: &str, name: &str, host: &str, ts: i64| crate::ssh::StoredSshHost {
            id: id.into(),
            name: name.into(),
            host: host.into(),
            port: 22,
            username: "root".into(),
            auth_type: "password".into(),
            password: "pw".into(),
            private_key: String::new(),
            passphrase: String::new(),
            jump: None,
            group: Some("生产环境".into()),
            last_used: ts,
            updated_at: ts,
        };
        let mut doc = SyncDocument {
            schema_version: SCHEMA_VERSION,
            updated_at: 5000,
            latest_profile_id: "android-b".into(),
            profiles: BTreeMap::new(),
            preferences: None,
            backups: Vec::new(),
        };
        let mut remote_del = BTreeMap::new();
        remote_del.insert("old-del".to_string(), 4000);
        doc.profiles.insert(
            "android-b".into(),
            DeviceProfile {
                profile_id: "android-b".into(),
                updated_at: 5000,
                ssh_hosts: vec![
                    mk("h-remote", "ProdBox", "100.88.1.10", 3000),
                    mk("h-dup-2", "SameEpNew", "100.88.1.20", 3500),
                ],
                deleted_ssh_hosts: remote_del,
                ..Default::default()
            },
        );
        let local = vec![
            mk("old-del", "DeletedOnPhone", "100.88.1.99", 1000),
            mk("h-dup-1", "SameEpOld", "100.88.1.20", 2000),
            mk("h-local", "LocalBox", "192.168.1.50", 2500),
        ];
        let (merged, del) = select_ssh_hosts(&doc, SOURCE_ALL, &local, &BTreeMap::new(), true);
        let names: Vec<&str> = merged.iter().map(|h| h.name.as_str()).collect();
        assert_eq!(merged.len(), 3);
        assert!(names.contains(&"ProdBox"));
        assert!(names.contains(&"SameEpNew"));
        assert!(names.contains(&"LocalBox"));
        assert!(!names.contains(&"DeletedOnPhone"));
        assert_eq!(del.get("old-del"), Some(&4000));
    }

    #[test]
    fn ssh_metadata_sync_preserves_matching_local_credentials() {
        let make = |name: &str, password: &str, updated_at: i64| crate::ssh::StoredSshHost {
            id: "shared-host".into(),
            name: name.into(),
            host: "100.64.0.42".into(),
            port: 22,
            username: "root".into(),
            auth_type: "password".into(),
            password: password.into(),
            private_key: String::new(),
            passphrase: String::new(),
            jump: None,
            group: None,
            last_used: updated_at,
            updated_at,
        };
        let remote = make("Updated label", "", 20);
        let mut doc = SyncDocument {
            schema_version: SCHEMA_VERSION,
            updated_at: 20,
            latest_profile_id: "other-device".into(),
            preferences: None,
            profiles: BTreeMap::from([(
                "other-device".into(),
                DeviceProfile {
                    profile_id: "other-device".into(),
                    ssh_hosts: vec![remote],
                    ..Default::default()
                },
            )]),
            backups: Vec::new(),
        };
        doc.updated_at = 20;
        let local = vec![make("Old label", "local-secret", 10)];

        let (merged, _) = select_ssh_hosts(&doc, SOURCE_ALL, &local, &BTreeMap::new(), true);

        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].name, "Updated label");
        assert_eq!(merged[0].password, "local-secret");
    }
}
