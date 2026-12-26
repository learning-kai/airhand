//! 配置。
//!
//! * 中转服务器地址和证书指纹的**默认值编译进程序**：构建时用环境变量覆盖，或者修改下面的默认值：
//!
//!   ```powershell
//!   $env:AIRHAND_SERVER="relay.example.com:4433"
//!   $env:AIRHAND_SERVER_FP="<服务器日志中打印的证书 SHA-256 指纹>"
//!   npm run tauri build
//!   ```
//!
//! * **配置文件 `config.toml`**（见 [`Settings`]）：可以手动改服务器地址和指纹；还保存着服务器分配的控制码
//!   （固定不变，见 `airhand_proto::signal` 的"固定控制码"）、控制台的"我的设备"（见 [`crate::devices`]），
//!   Windows 上还有开机自动启动（macOS 上是登录时自动启动的记录，见 [`autostart_default_pending`]），
//!   托盘菜单、控制台里选的界面语言（`language`，见 [`crate::i18n`]），托盘菜单里切换的结束远程后锁屏（`lock_on_end`）、不自动睡眠（`prevent_sleep`，macOS）、远程控制时暂停隔空投送（`pause_awdl`，macOS），
//!   托盘菜单、控制台里选的更新通道和要不要自动检查更新（`update_channel`、`check_updates`，见 [`crate::update`]）。所有数据都只在这一个文件里。位置（见 [`path`]）：
//!   * Windows：程序所在目录（安装目录）。为所有用户安装时文件由系统服务里的被控端维护（见 [`crate::winsvc`]），
//!     托盘进程没有写权限，控制台保存设备时经命名管道交给它写；仅为当前用户安装时（见 `crate::winsvc::user`）
//!     安装目录在用户自己的目录里，由托盘进程维护；
//!   * macOS：`~/Library/Application Support/app.airhand.client/`；Linux：`~/.config/airhand/`。只有本账户能读写（600）。
//! * 文件由 Airhand 维护，手动修改的内容和注释都会保留；改了设置要重新启动 Airhand 才生效。
//! * 文件不存在时（第一次运行、被删掉了）按默认配置重新生成：启动时检查一次，运行中每隔几秒检查一次（[`keep_file`]），
//!   控制码、开机自动启动、界面语言、我的设备、记下的服务器指纹从删掉之前的内容接着用，不会丢。
//! * 没有设置服务器证书指纹时，第一次连上服务器时记下它的指纹（`[server_trust]`，见 [`FileTrust`]），
//!   之后证书变了就拒绝连接。
//! * 端到端加密（见 `airhand_proto::handshake`）：本机作为被控端的身份密钥和配对码（`[host]`）、配对过的控制端
//!   （`[[paired]]`）、控制台的身份密钥（`[controller]`，Windows 上每个账户一把），也都在这个文件里，
//!   密钥和配对码加密保存（见 [`secret`]）。

use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, OnceLock, RwLock};
use std::time::Duration;

use airhand_link::LinkConfig;
use airhand_link::net::{MemoryTrust, Trust, TrustStore, format_fingerprint, parse_fingerprint};
use airhand_link::secure::Identity;
use airhand_proto::signal::Reclaim;
use anyhow::Result;
use toml_edit::{DocumentMut, Item};
use tracing::{error, info, warn};

use crate::i18n::Lang;

/// 编译进程序的中转服务器地址 `host:port`（UDP），`config.toml` 里没有设置（或私有版本锁定地址）时使用。
pub const DEFAULT_SERVER: &str = match option_env!("AIRHAND_SERVER") {
    Some(v) if !v.is_empty() => v,
    _ => airhand_link::edition::EDITION_SERVER,
};

/// 编译进程序的服务器证书 SHA-256 指纹（64 位十六进制，允许用 `:` 或空白分隔），`config.toml` 里没有设置时使用。
///
/// * 非空：严格校验，指纹不符直接拒绝连接（防中间人）。
/// * 为空：第一次连上服务器时记下它的指纹（`[server_trust]`），之后只认它。
pub const DEFAULT_SERVER_FP: &str = match option_env!("AIRHAND_SERVER_FP") {
    Some(v) if !v.is_empty() => v,
    _ => airhand_link::edition::EDITION_SERVER_FP,
};

/// 编译进程序的默认 ScanDrop 服务地址（公开版本为空，私有版本可预置默认地址）。
pub const DEFAULT_SCANDROP_URL: &str = match option_env!("AIRHAND_SCANDROP_URL") {
    Some(v) if !v.is_empty() => v,
    _ => airhand_link::edition::EDITION_SCANDROP_URL,
};

/// 编译进程序的多协调器地址串（可选，逗号分隔 `host1:4433#fp1,host2:4433#fp2`），用于双机无主多活故障转移。
pub const DEFAULT_SERVERS: &str = match option_env!("AIRHAND_SERVERS") {
    Some(v) if !v.is_empty() => v,
    _ => "",
};

/// 编译进程序的默认账号登录与云同步服务地址（支持逗号分隔多入口，公开版为空，私有定制版固定为专属后端）。
pub const DEFAULT_AUTH_URL: &str = match option_env!("AIRHAND_AUTH_URL") {
    Some(v) if !v.is_empty() => v,
    _ => airhand_link::edition::EDITION_AUTH_URL,
};

/// 是否锁定并隐藏中转服务器与 ScanDrop 服务地址相关设置（公开版为 `false`，私有定制版为 `true`）。
pub const LOCK_SERVERS: bool = match option_env!("AIRHAND_LOCK_SERVERS") {
    Some(v) if const_is_truthy(v) => true,
    Some(v) if const_is_falsy(v) => false,
    _ => airhand_link::edition::EDITION_LOCK_SERVERS,
};

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
struct PersistedCoordinator {
    server: String,
    #[serde(default)]
    fingerprint: String,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
struct EndpointFailoverState {
    #[serde(default)]
    auth_urls: Vec<String>,
    #[serde(default)]
    active_auth_idx: usize,
    #[serde(default)]
    coordinators: Vec<PersistedCoordinator>,
}

fn failover_state_path() -> Option<PathBuf> {
    path().and_then(|p| p.parent().map(|d| d.join("endpoints-state.json")))
}

fn failover_state() -> &'static Mutex<EndpointFailoverState> {
    static STATE: OnceLock<Mutex<EndpointFailoverState>> = OnceLock::new();
    STATE.get_or_init(|| {
        let loaded = failover_state_path()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|s| serde_json::from_str::<EndpointFailoverState>(&s).ok())
            .unwrap_or_default();
        Mutex::new(loaded)
    })
}

fn save_failover_state(st: &EndpointFailoverState) {
    let Some(path) = failover_state_path() else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(st) {
        let tmp = path.with_extension("json.tmp");
        if std::fs::write(&tmp, json).is_ok() {
            let _ = std::fs::rename(&tmp, &path);
        }
    }
}

fn parse_auth_urls_csv(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    for part in raw.split(',') {
        let u = normalize_scandrop_url_default(part.trim())
            .trim_end_matches('/')
            .to_string();
        if !u.is_empty() && !out.contains(&u) {
            out.push(u);
        }
    }
    out
}

/// 返回全部可用认证入口，按上次健康节点优先排序（支持 `/v1/me` 动态覆盖与磁盘持久化记忆）。
pub fn auth_urls() -> Vec<String> {
    let st = failover_state().lock().unwrap_or_else(|e| e.into_inner());
    let base: Vec<String> = if !st.auth_urls.is_empty() {
        st.auth_urls.clone()
    } else {
        parse_auth_urls_csv(DEFAULT_AUTH_URL)
    };
    if base.len() <= 1 {
        return base;
    }
    let start = st.active_auth_idx % base.len();
    let mut rotated = Vec::with_capacity(base.len());
    for i in 0..base.len() {
        rotated.push(base[(start + i) % base.len()].clone());
    }
    rotated
}

pub fn auth_url() -> String {
    auth_urls().into_iter().next().unwrap_or_default()
}

/// 记录本次健康响应的认证入口下标并持久化，避免旧节点永久退役后每次冷启动都等超时。
pub fn record_healthy_auth_url(url: &str) {
    let norm = url.trim().trim_end_matches('/');
    if norm.is_empty() {
        return;
    }
    let mut st = failover_state().lock().unwrap_or_else(|e| e.into_inner());
    let list: Vec<String> = if !st.auth_urls.is_empty() {
        st.auth_urls.clone()
    } else {
        parse_auth_urls_csv(DEFAULT_AUTH_URL)
    };
    if let Some(pos) = list.iter().position(|u| u == norm) {
        if st.active_auth_idx != pos {
            st.active_auth_idx = pos;
            save_failover_state(&st);
        }
    }
}

/// 收到 `/v1/me` 下发的最新 `auth_urls` 与 `coordinators` 时动态刷新本地持久化列表，无需重新发包即可平滑退役旧节点。
pub fn update_dynamic_endpoints(
    new_auth_urls: Option<Vec<String>>,
    new_coordinators: Option<Vec<(String, String)>>,
) {
    let mut st = failover_state().lock().unwrap_or_else(|e| e.into_inner());
    let mut changed = false;
    if let Some(urls) = new_auth_urls {
        let cleaned: Vec<String> = urls
            .into_iter()
            .map(|u| normalize_scandrop_url_default(u.trim()).trim_end_matches('/').to_string())
            .filter(|u| !u.is_empty())
            .collect();
        if !cleaned.is_empty() && st.auth_urls != cleaned {
            let cur_url = st.auth_urls.get(st.active_auth_idx).cloned();
            st.auth_urls = cleaned;
            st.active_auth_idx = cur_url
                .and_then(|u| st.auth_urls.iter().position(|x| x == &u))
                .unwrap_or(0);
            changed = true;
        }
    }
    if let Some(coords) = new_coordinators {
        let cleaned: Vec<PersistedCoordinator> = coords
            .into_iter()
            .filter(|(s, _)| !s.trim().is_empty())
            .map(|(s, fp)| PersistedCoordinator {
                server: s.trim().to_string(),
                fingerprint: fp.trim().to_string(),
            })
            .collect();
        if !cleaned.is_empty() && st.coordinators != cleaned {
            st.coordinators = cleaned;
            changed = true;
        }
    }
    if changed {
        save_failover_state(&st);
    }
}

/// 返回除 `primary_server` 之外的备用协调器列表（优先取 `/v1/me` 动态下发列表，其次取编译期 `AIRHAND_SERVERS`）。
pub fn fallback_coordinators_for(primary_server: &str) -> Vec<airhand_link::net::CoordinatorEndpoint> {
    let st = failover_state().lock().unwrap_or_else(|e| e.into_inner());
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    seen.insert(primary_server.trim().to_string());
    if !st.coordinators.is_empty() {
        for c in &st.coordinators {
            let s = c.server.trim();
            if s.is_empty() || !seen.insert(s.to_string()) {
                continue;
            }
            let fp = airhand_link::net::parse_fingerprint(&c.fingerprint).ok().flatten();
            out.push(airhand_link::net::CoordinatorEndpoint {
                server: s.to_string(),
                fingerprint: fp,
            });
        }
    } else if !DEFAULT_SERVERS.is_empty() {
        for ep in airhand_link::net::parse_servers_spec(DEFAULT_SERVERS) {
            if seen.insert(ep.server.clone()) {
                out.push(ep);
            }
        }
    }
    out
}

pub fn auth_required() -> bool {
    !auth_url().is_empty()
}

const fn const_is_truthy(s: &str) -> bool {
    let b = s.as_bytes();
    matches!(
        b,
        b"1" | b"true" | b"TRUE" | b"True" | b"yes" | b"YES" | b"on" | b"ON"
    )
}

const fn const_is_falsy(s: &str) -> bool {
    let b = s.as_bytes();
    matches!(
        b,
        b"0" | b"false" | b"FALSE" | b"False" | b"no" | b"NO" | b"off" | b"OFF"
    )
}

pub fn addresses_locked() -> bool {
    LOCK_SERVERS
}

pub fn normalize_scandrop_url_default(raw: &str) -> String {
    let t = raw.trim();
    if t.is_empty() {
        return String::new();
    }
    if t.contains("://") {
        t.to_string()
    } else {
        format!("https://{t}")
    }
}

// 指纹写错了在编译时就报错，而不是等到运行时连不上服务器（规则与 airhand_link::net::parse_fingerprint 相同）
const _: () = assert!(
    fingerprint_is_valid(DEFAULT_SERVER_FP),
    "AIRHAND_SERVER_FP must be the 64 hex digit fingerprint printed in the server log (`:` and spaces are allowed)"
);

const fn fingerprint_is_valid(s: &str) -> bool {
    let b = s.as_bytes();
    let (mut i, mut digits) = (0, 0);
    while i < b.len() {
        if b[i].is_ascii_hexdigit() {
            digits += 1;
        } else if !(b[i] == b':' || b[i].is_ascii_whitespace()) {
            return false;
        }
        i += 1;
    }
    digits == 0 || digits == 64
}

/// 产品版本
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// 配置文件名
#[cfg_attr(test, allow(dead_code))]
pub const FILE_NAME: &str = "config.toml";

/// 与 tauri.conf.json 的 `identifier` 相同：macOS 上配置目录以它命名（Apple 的建议）
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) const BUNDLE_ID: &str = "app.airhand.client";

/// 卸载中（见 [`freeze`]）：不再写配置文件，删掉了也不再重新生成
static FROZEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// 运行中多久检查一次配置文件还在不在
const KEEP_CHECK: Duration = if cfg!(test) {
    Duration::from_millis(50)
} else {
    Duration::from_secs(3)
};

/// 一条可命名的中转服务器配置（以规范化 `addr` 作为去重键）
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerProfile {
    #[serde(default)]
    pub name: String,
    pub addr: String,
    #[serde(default)]
    pub fp: String,
}

/// 进程启动时读到的配置。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    /// 中转服务器地址（`server`）
    pub server: String,
    /// 中转服务器证书指纹（`server_fp`），空字符串表示第一次连接时记下（见 [`FileTrust`]）
    pub server_fp: String,
    /// 已保存的多服务器配置列表（`[[servers]]`）
    pub servers: Vec<ServerProfile>,
    /// 当前激活的服务器地址（`active_server`，为空表示未配置态）
    pub active_server: String,
    /// Windows 网卡名称。留空时由系统选路。
    #[cfg(windows)]
    pub network_interface: Option<String>,
    /// 开机自动启动（`autostart`，Windows 安装版）。macOS 上以系统设置为准，这一项只是记录（见 [`autostart_default_pending`]）
    pub autostart: bool,
    /// 界面语言（`language`）：托盘菜单、控制台里选过的。`None`：没选过，跟随系统语言
    pub language: Option<Lang>,
    /// 允许控制端打开防窥模式（`privacy_mode`，Windows 装了虚拟显示器驱动时、macOS 有"辅助功能"权限时有用，
    /// 见 `host::virtual_display`）。
    /// 模板里没有它：要禁止时手动写上 `privacy_mode = false`
    pub privacy_mode: bool,
    /// 允许控制端创建扩展虚拟显示器（无线副屏，`extend_display`，默认允许）。
    /// 模板里没有它：要禁止时手动写上 `extend_display = false`
    pub extend_display: bool,
    /// 远程控制结束后锁屏（`lock_on_end`，被控端，见 `host::ending`）。模板里没有它：在托盘菜单里切换时写入
    /// （[`save_lock_on_end`]，马上生效，不用重新启动）
    pub lock_on_end: bool,
    /// 不自动睡眠（`prevent_sleep`，macOS 被控端，见 `host::power`）。模板里没有它：在菜单栏图标的菜单里切换时写入
    /// （[`save_prevent_sleep`]，马上生效，不用重新启动）
    pub prevent_sleep: bool,
    /// 远程控制时暂停隔空投送（`pause_awdl`，macOS，见 `awdl`）。模板里没有它：在菜单栏图标的菜单里切换时写入
    /// （[`save_pause_awdl`]，马上生效，不用重新启动）
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub pause_awdl: bool,
    /// 更新通道（`update_channel`，见 [`crate::update`]）：正式版（默认）或者预发布版。模板里没有它：在托盘菜单、
    /// 控制台里切换时写入（[`save_update`]，马上生效）
    pub update_channel: crate::update_channel::Channel,
    /// 自动检查更新（`check_updates`）。同上
    pub check_updates: bool,
    /// ScanDrop 服务地址（`scandrop_url`，默认空，首次开窗在浮窗填写并保存）
    pub scandrop_url: String,
    /// ScanDrop 浮窗全局快捷键（`scandrop_hotkey`，Windows/Linux 默认 Alt+Shift+Q，macOS 默认 Cmd+Shift+Y）
    pub scandrop_hotkey: String,
    /// 是否启用独立的文件快传悬浮窗（`scandrop_float_enabled`，默认 true）
    pub scandrop_float_enabled: bool,
    /// DropSink 临时图保留天数（`drop_temp_days`，默认 7，0 表示不自动清理）
    pub drop_temp_days: u32,
    /// 服务器分配的控制码和加密过的密钥（`[code]`），用 [`Settings::code`] 解开
    saved_code: Option<(i64, String)>,
}

pub fn default_scandrop_hotkey() -> &'static str {
    if cfg!(target_os = "macos") {
        "Cmd+Shift+Y"
    } else {
        "Alt+Shift+Q"
    }
}

impl Default for Settings {
    fn default() -> Self {
        let default_addr = airhand_link::invite::normalize_addr(DEFAULT_SERVER).unwrap_or_default();
        let default_fp = airhand_link::invite::normalize_fingerprint(DEFAULT_SERVER_FP).unwrap_or_default();
        let default_servers = if default_addr.is_empty() {
            Vec::new()
        } else {
            vec![ServerProfile {
                name: default_addr.clone(),
                addr: default_addr.clone(),
                fp: default_fp.clone(),
            }]
        };
        Self {
            server: default_addr.clone(),
            server_fp: default_fp,
            servers: default_servers,
            active_server: default_addr,
            #[cfg(windows)]
            network_interface: None,
            autostart: true,
            language: None,
            privacy_mode: true,
            extend_display: true,
            lock_on_end: true,
            prevent_sleep: false,
            pause_awdl: false,
            update_channel: crate::update_channel::Channel::Stable,
            check_updates: true,
            scandrop_url: normalize_scandrop_url_default(DEFAULT_SCANDROP_URL),
            scandrop_hotkey: default_scandrop_hotkey().to_string(),
            scandrop_float_enabled: true,
            drop_temp_days: 7,
            saved_code: None,
        }
    }
}

impl Settings {
    /// 保存的控制码和取回它用的密钥。密钥只有保存它的账户（安装版是服务里的被控端，SYSTEM）解得开，
    /// 解不开（例如配置文件是从别的电脑拷来的）时返回 `None`：让服务器重新分配一个
    pub fn code(&self) -> Option<Reclaim> {
        let (code, secret) = self.saved_code.as_ref()?;
        match (u32::try_from(*code), secret::open(secret)) {
            (Ok(code), Ok(secret)) => Some(Reclaim { code, secret }),
            (_, Err(e)) => {
                warn!("can't use the saved control code ({e:#}), getting a new one");
                None
            }
            _ => {
                warn!("invalid saved control code {code}, getting a new one");
                None
            }
        }
    }
}

/// 配置文件的路径：
/// * Windows：程序所在目录（安装目录）下的 `config.toml`。为所有用户安装时被控端（系统服务）和所有账户共用，
///   仅为当前用户安装时只有这个用户用；
/// * macOS：`~/Library/Application Support/app.airhand.client/config.toml`（Apple 的建议：
///   Application Support 下以 bundle ID 命名的目录）；
/// * Linux：`$XDG_CONFIG_HOME/airhand/config.toml`，默认 `~/.config/airhand/config.toml`（XDG 基础目录规范）。
///
/// 找不到用户目录时（极少见）返回 `None`：这次运行不保存任何东西
pub fn path() -> Option<PathBuf> {
    #[cfg(all(windows, not(test)))]
    {
        let exe = std::env::current_exe().ok()?;
        Some(exe.parent()?.join(FILE_NAME))
    }
    #[cfg(all(not(windows), not(test)))]
    {
        let base = dirs::config_dir()?;
        #[cfg(target_os = "macos")]
        let dir = base.join(BUNDLE_ID);
        #[cfg(not(target_os = "macos"))]
        let dir = base.join("airhand");
        Some(dir.join(FILE_NAME))
    }
    // 测试默认不读写配置文件（每次都是新的控制码）；测试配置文件本身时在那个测试的线程里指定一个临时路径
    #[cfg(test)]
    TEST_PATH.with(|p| p.borrow().clone())
}

#[cfg(test)]
thread_local! {
    static TEST_PATH: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}
/// 测试结束时让 [`keep_file`] 的线程退出
#[cfg(test)]
static STOP_KEEPING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// 配置文件现在的内容（不存在、读不了时为 `None`）
pub fn read_text() -> Option<String> {
    std::fs::read_to_string(path()?).ok()
}

/// 控制码会不会保存下来（有配置文件）：保存的话，注册时请服务器一直为它保留（`Register::keep`）
pub fn persistent() -> bool {
    path().is_some()
}

/// 进程启动时读到的配置（之后的修改，例如更换控制码，由各自的模块记在内存里）。
///
/// 第一次用到界面语言时也会读它（[`crate::i18n::current`]），所以读配置时不能用 `tr!`
pub fn settings() -> &'static Settings {
    static SETTINGS: LazyLock<Settings> = LazyLock::new(|| {
        let Some(path) = path() else {
            return Settings::default();
        };
        match std::fs::read_to_string(&path) {
            Ok(text) => parse(&text).unwrap_or_else(|e| {
                error!("{}: {e:#}; using the defaults", path.display());
                Settings::default()
            }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Settings::default(),
            Err(e) => {
                error!("can't read {}: {e}; using the defaults", path.display());
                Settings::default()
            }
        }
    });
    &SETTINGS
}

fn parse(text: &str) -> Result<Settings> {
    let doc: DocumentMut = text.parse()?;
    let mut s = Settings::default();
    if let Some(v) = doc.get("server").and_then(|v| v.as_str())
        && !v.trim().is_empty()
    {
        s.server = v.trim().to_string();
    }
    if let Some(v) = doc.get("server_fp").and_then(|v| v.as_str()) {
        s.server_fp = v.to_string();
    }
    #[cfg(windows)]
    if let Some(v) = doc.get("network_interface").and_then(|v| v.as_str()) {
        s.network_interface = Some(v.trim().to_string()).filter(|name| !name.is_empty());
    }
    if let Some(v) = doc.get("autostart").and_then(|v| v.as_bool()) {
        s.autostart = v;
    }
    if let Some(v) = doc.get("privacy_mode").and_then(|v| v.as_bool()) {
        s.privacy_mode = v;
    }
    if let Some(v) = doc.get("extend_display").and_then(|v| v.as_bool()) {
        s.extend_display = v;
    }
    if let Some(v) = doc.get("lock_on_end").and_then(|v| v.as_bool()) {
        s.lock_on_end = v;
    }
    if let Some(v) = doc.get("prevent_sleep").and_then(|v| v.as_bool()) {
        s.prevent_sleep = v;
    }
    if let Some(v) = doc.get("pause_awdl").and_then(|v| v.as_bool()) {
        s.pause_awdl = v;
    }
    if let Some(v) = doc.get("update_channel").and_then(|v| v.as_str()) {
        match crate::update_channel::Channel::from_code(v) {
            Some(c) => s.update_channel = c,
            None => warn!("config.toml: unknown update_channel {v:?}, using the stable channel"),
        }
    }
    if let Some(v) = doc.get("check_updates").and_then(|v| v.as_bool()) {
        s.check_updates = v;
    }
    if !LOCK_SERVERS
        && let Some(v) = doc.get("scandrop_url").and_then(|v| v.as_str())
        && (!v.trim().is_empty() || DEFAULT_SCANDROP_URL.is_empty())
    {
        s.scandrop_url = v.trim().to_string();
    }
    if let Some(v) = doc.get("scandrop_hotkey").and_then(|v| v.as_str())
        && !v.trim().is_empty()
    {
        s.scandrop_hotkey = v.trim().to_string();
    }
    if let Some(v) = doc.get("scandrop_float_enabled").and_then(|v| v.as_bool()) {
        s.scandrop_float_enabled = v;
    }
    if let Some(v) = doc.get("drop_temp_days").and_then(|v| v.as_integer())
        && let Ok(days) = u32::try_from(v)
    {
        s.drop_temp_days = days;
    }
    if let Some(v) = doc.get("language").and_then(|v| v.as_str()) {
        s.language = Lang::from_code(v);
        if s.language.is_none() {
            warn!("config.toml: unknown language {v:?}, following the system language");
        }
    }
    if let Some(t) = doc.get("code").and_then(|v| v.as_table_like()) {
        let code = t.get("code").and_then(|v| v.as_integer());
        let secret = t.get("secret").and_then(|v| v.as_str());
        if let (Some(code), Some(secret)) = (code, secret) {
            s.saved_code = Some((code, secret.to_string()));
        }
    }

    if LOCK_SERVERS {
        let def = Settings::default();
        s.servers = def.servers;
        s.active_server = def.active_server;
        s.server = def.server;
        s.server_fp = def.server_fp;
        s.scandrop_url = def.scandrop_url;
        return Ok(s);
    }

    // 解析 [[servers]] 多服务器列表与 active_server；若无 [[servers]] 则从旧的 server / server_fp 无损迁移
    let mut parsed_servers = Vec::new();
    if let Some(arr) = doc.get("servers").and_then(|v| v.as_array_of_tables()) {
        for t in arr.iter() {
            let Some(raw_addr) = t.get("addr").and_then(|v| v.as_str()) else {
                continue;
            };
            let Ok(addr) = airhand_link::invite::normalize_addr(raw_addr) else {
                continue;
            };
            let fp = t
                .get("fp")
                .and_then(|v| v.as_str())
                .and_then(|f| airhand_link::invite::normalize_fingerprint(f).ok())
                .unwrap_or_default();
            let name = t
                .get("name")
                .and_then(|v| v.as_str())
                .and_then(airhand_link::invite::sanitize_name)
                .unwrap_or_else(|| addr.clone());
            if !parsed_servers.iter().any(|p: &ServerProfile| p.addr == addr) {
                parsed_servers.push(ServerProfile { name, addr, fp });
            }
        }
    }

    if !parsed_servers.is_empty() {
        let active = doc
            .get("active_server")
            .and_then(|v| v.as_str())
            .and_then(|a| airhand_link::invite::normalize_addr(a).ok())
            .filter(|a| parsed_servers.iter().any(|p| p.addr == *a))
            .unwrap_or_else(|| parsed_servers[0].addr.clone());
        let cur = parsed_servers
            .iter()
            .find(|p| p.addr == active)
            .cloned()
            .unwrap();
        s.servers = parsed_servers;
        s.active_server = cur.addr.clone();
        s.server = cur.addr;
        s.server_fp = cur.fp;
    } else if !s.server.trim().is_empty() {
        if let Ok(addr) = airhand_link::invite::normalize_addr(&s.server) {
            let fp = airhand_link::invite::normalize_fingerprint(&s.server_fp)
                .unwrap_or_else(|_| s.server_fp.trim().to_string());
            s.server = addr.clone();
            s.server_fp = fp.clone();
            s.active_server = addr.clone();
            s.servers = vec![ServerProfile {
                name: addr.clone(),
                addr,
                fp,
            }];
        }
    } else {
        s.servers.clear();
        s.active_server.clear();
        s.server.clear();
        s.server_fp.clear();
    }

    Ok(s)
}

struct ServerRuntime {
    servers: Vec<ServerProfile>,
    active_server: String,
    server: String,
    server_fp: String,
    link: Option<Arc<LinkConfig>>,
}

fn normalize_server_profiles(
    servers: &[ServerProfile],
    active_server: &str,
) -> Result<(Vec<ServerProfile>, String)> {
    let mut out: Vec<ServerProfile> = Vec::new();
    for p in servers {
        let addr = airhand_link::invite::normalize_addr(&p.addr)
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        let fp = airhand_link::invite::normalize_fingerprint(&p.fp)
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        let name = airhand_link::invite::sanitize_name(&p.name).unwrap_or_else(|| addr.clone());
        if let Some(existing) = out.iter_mut().find(|e| e.addr == addr) {
            existing.name = name;
            existing.fp = fp;
        } else {
            out.push(ServerProfile { name, addr, fp });
        }
    }

    let active = if active_server.trim().is_empty() {
        out.first().map(|p| p.addr.clone()).unwrap_or_default()
    } else {
        let norm = airhand_link::invite::normalize_addr(active_server)
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        if out.iter().any(|p| p.addr == norm) {
            norm
        } else {
            out.first().map(|p| p.addr.clone()).unwrap_or_default()
        }
    };
    Ok((out, active))
}

fn build_server_runtime_from_list(
    servers: Vec<ServerProfile>,
    active_server: String,
) -> Result<ServerRuntime> {
    if active_server.is_empty() {
        return Ok(ServerRuntime {
            servers,
            active_server: String::new(),
            server: String::new(),
            server_fp: String::new(),
            link: None,
        });
    }
    let active = servers
        .iter()
        .find(|p| p.addr == active_server)
        .ok_or_else(|| anyhow::anyhow!("active server not found in servers list"))?;
    let (name, os) = crate::sysinfo::host_identity();
    let mut link = LinkConfig::new(active.addr.clone(), &active.fp, name, os)?
        .with_store(Arc::new(FileTrust::default()));
    let is_first_party = link.matches_pinned_relay(DEFAULT_SERVER, DEFAULT_SERVER_FP)
        || LOCK_SERVERS;
    if is_first_party {
        link = link.with_fallbacks(fallback_coordinators_for(&active.addr));
        if auth_required() {
            link.relay_token = Some(Arc::new(crate::account::current_token));
        }
    }
    #[cfg(windows)]
    let link = LinkConfig {
        network_interface: settings().network_interface.clone(),
        ..link
    };
    Ok(ServerRuntime {
        server: active.addr.clone(),
        server_fp: active.fp.clone(),
        servers,
        active_server,
        link: Some(Arc::new(link)),
    })
}

fn server_runtime() -> &'static RwLock<ServerRuntime> {
    static RUNTIME: OnceLock<RwLock<ServerRuntime>> = OnceLock::new();
    RUNTIME.get_or_init(|| {
        let s = settings();
        let rt = build_server_runtime_from_list(s.servers.clone(), s.active_server.clone())
            .unwrap_or_else(|e| {
                // 指纹写错了：不能因此就不校验证书。用一个不可能对得上的指纹，连接时报"证书指纹不匹配"
                error!("config.toml: invalid server settings ({e:#}), refusing to connect");
                let (name, os) = crate::sysinfo::host_identity();
                ServerRuntime {
                    servers: s.servers.clone(),
                    active_server: s.active_server.clone(),
                    server: s.server.clone(),
                    server_fp: s.server_fp.clone(),
                    link: if s.server.is_empty() {
                        None
                    } else {
                        Some(Arc::new(LinkConfig {
                            fallback_coordinators: Vec::new(),
                            preferred_coordinator: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
                            #[cfg(windows)]
                            network_interface: s.network_interface.clone(),
                            server: s.server.clone(),
                            trust: Trust::Pinned([0; 32]),
                            relay_token: None,
                            name,
                            os,
                        }))
                    },
                }
            });
        RwLock::new(rt)
    })
}

/// 当前是否已配置中转服务器
pub fn is_configured() -> bool {
    server_runtime()
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .link
        .is_some()
}

/// 当前生效的中转服务器地址和指纹（修改后立即更新，无需重启）
pub fn server_config() -> (String, String) {
    let rt = server_runtime().read().unwrap_or_else(|e| e.into_inner());
    (rt.server.clone(), rt.server_fp.clone())
}

/// 当前已保存的多服务器列表与激活地址
pub fn server_profiles() -> (Vec<ServerProfile>, String) {
    let rt = server_runtime().read().unwrap_or_else(|e| e.into_inner());
    (rt.servers.clone(), rt.active_server.clone())
}

/// 校验并仅在内存中更新多服务器列表（Windows 安装版由托盘先校验并刷新控制端，写文件交给 SYSTEM 服务）。
/// 返回 `(规范化列表, 激活地址, 当前生效中转地址或指纹是否真正发生了变化)`。
pub fn apply_servers_in_memory(
    servers: &[ServerProfile],
    active_server: &str,
) -> Result<(Vec<ServerProfile>, String, bool)> {
    if LOCK_SERVERS {
        anyhow::bail!("server address is locked in this edition");
    }
    let (norm_list, norm_active) = normalize_server_profiles(servers, active_server)?;
    let rt = build_server_runtime_from_list(norm_list.clone(), norm_active.clone())?;
    let mut guard = server_runtime().write().unwrap_or_else(|e| e.into_inner());
    let active_changed = guard.server != rt.server || guard.server_fp != rt.server_fp;
    *guard = rt;
    Ok((norm_list, norm_active, active_changed))
}

/// 校验、写入 config.toml 并立即更新内存中的多服务器列表。
/// 保留每个已有节点（按规范化 `addr` 匹配）的固定控制码 `code`/`code_secret` 与 `trusted_fp`。
/// 返回 `(规范化列表, 激活地址, 当前生效中转地址或指纹是否真正发生了变化)`。
pub fn save_servers(
    servers: &[ServerProfile],
    active_server: &str,
) -> Result<(Vec<ServerProfile>, String, bool)> {
    if LOCK_SERVERS {
        anyhow::bail!("server address is locked in this edition");
    }
    let (norm_list, norm_active) = normalize_server_profiles(servers, active_server)?;
    let rt = build_server_runtime_from_list(norm_list.clone(), norm_active.clone())?;
    let active_addr = rt.server.clone();
    let active_fp = rt.server_fp.clone();
    let prev_cfg = server_config();
    let mut trust_cleared = false;

    edit(|doc| {
        // 先收集旧 [[servers]] 中按 addr 保存的私有状态（固定控制码与 TOFU 指纹），升级/切换绝不丢失
        let mut preserved: std::collections::HashMap<
            String,
            (Option<i64>, Option<String>, Option<String>),
        > = std::collections::HashMap::new();
        if let Some(arr) = doc.get("servers").and_then(|v| v.as_array_of_tables()) {
            for t in arr.iter() {
                if let Some(addr) = t
                    .get("addr")
                    .and_then(|v| v.as_str())
                    .and_then(|a| airhand_link::invite::normalize_addr(a).ok())
                {
                    let code = t.get("code").and_then(|v| v.as_integer());
                    let secret = t
                        .get("code_secret")
                        .and_then(|v| v.as_str())
                        .map(str::to_string);
                    let trusted_fp = t
                        .get("trusted_fp")
                        .and_then(|v| v.as_str())
                        .map(str::to_string);
                    preserved.insert(addr, (code, secret, trusted_fp));
                }
            }
        }
        // 兼容旧版顶层 [code]：若原 server 尚未在 [[servers]] 中，迁移其控制码
        if let Some(prev_srv) = doc
            .get("server")
            .and_then(|v| v.as_str())
            .and_then(|a| airhand_link::invite::normalize_addr(a).ok())
        {
            if !preserved.contains_key(&prev_srv) {
                if let Some(t) = doc.get("code").and_then(|v| v.as_table_like()) {
                    let code = t.get("code").and_then(|v| v.as_integer());
                    let secret = t.get("secret").and_then(|v| v.as_str()).map(str::to_string);
                    if code.is_some() && secret.is_some() {
                        preserved.insert(prev_srv, (code, secret, None));
                    }
                }
            }
        }

        let prev_server = doc
            .get("server")
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string());

        // 同步顶层兼容字段 server / server_fp / active_server
        put_setting(
            doc,
            "server",
            toml_edit::value(active_addr.as_str()),
            server_note,
        );
        put_setting(
            doc,
            "server_fp",
            toml_edit::value(active_fp.as_str()),
            server_fp_note,
        );
        put_setting(
            doc,
            "active_server",
            toml_edit::value(norm_active.as_str()),
            active_server_note,
        );

        // 重写 [[servers]] 表数组并回填每个节点保留的 code/code_secret/trusted_fp
        doc.remove("servers");
        if !norm_list.is_empty() {
            let mut arr = toml_edit::ArrayOfTables::new();
            for p in &norm_list {
                let mut t = toml_edit::Table::new();
                t["name"] = toml_edit::value(p.name.as_str());
                t["addr"] = toml_edit::value(p.addr.as_str());
                t["fp"] = toml_edit::value(p.fp.as_str());
                if let Some((code, secret, trusted_fp)) = preserved.get(&p.addr) {
                    if p.fp.is_empty() {
                        if let Some(tfp) = trusted_fp.as_deref().filter(|s| !s.is_empty()) {
                            t["trusted_fp"] = toml_edit::value(tfp);
                        }
                    }
                    if let (Some(c), Some(sec)) = (code, secret) {
                        t["code"] = toml_edit::value(*c);
                        t["code_secret"] = toml_edit::value(sec.as_str());
                    }
                }
                arr.push(t);
            }
            doc["servers"] = Item::ArrayOfTables(arr);
        }

        if prev_server.as_deref() != Some(active_addr.as_str()) || !active_fp.is_empty() {
            if doc.remove("server_trust").is_some() && prev_server.as_deref() != Some(active_addr.as_str()) {
                trust_cleared = true;
            }
        }
        Ok(())
    })?;

    let mut guard = server_runtime().write().unwrap_or_else(|e| e.into_inner());
    let active_changed = prev_cfg.0 != rt.server
        || prev_cfg.1 != rt.server_fp
        || guard.server != rt.server
        || guard.server_fp != rt.server_fp
        || trust_cleared;
    *guard = rt;
    Ok((norm_list, norm_active, active_changed))
}

fn active_server_note() -> String {
    tr!(
        "# 当前激活的中转服务器地址（对应 [[servers]] 里的 addr）
",
        "# Active relay server address (matches `addr` in [[servers]])
"
    )
}

/// 校验并仅在内存中更新单条中转服务器配置（向后兼容旧接口）
pub fn apply_server_in_memory(server: &str, server_fp: &str) -> Result<(String, String, bool)> {
    let addr = airhand_link::invite::normalize_addr(server).map_err(|e| anyhow::anyhow!("{e}"))?;
    let fp = airhand_link::invite::normalize_fingerprint(server_fp)
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    let (mut list, _) = server_profiles();
    if let Some(existing) = list.iter_mut().find(|p| p.addr == addr) {
        existing.fp = fp.clone();
    } else {
        list.push(ServerProfile {
            name: addr.clone(),
            addr: addr.clone(),
            fp: fp.clone(),
        });
    }
    let (_, _, changed) = apply_servers_in_memory(&list, &addr)?;
    Ok((addr, fp, changed))
}

/// 校验、写入 config.toml 并立即更新内存中的中转服务器配置（向后兼容旧接口，自动 Upsert 进 [[servers]]）
pub fn save_server(server: &str, server_fp: &str) -> Result<(String, String, bool)> {
    let addr = airhand_link::invite::normalize_addr(server).map_err(|e| anyhow::anyhow!("{e}"))?;
    let fp = airhand_link::invite::normalize_fingerprint(server_fp)
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    let (mut list, _) = server_profiles();
    if let Some(existing) = list.iter_mut().find(|p| p.addr == addr) {
        existing.fp = fp.clone();
    } else {
        list.push(ServerProfile {
            name: addr.clone(),
            addr: addr.clone(),
            fp: fp.clone(),
        });
    }
    let (_, _, changed) = save_servers(&list, &addr)?;
    Ok((addr, fp, changed))
}

fn server_note() -> String {
    tr!(
        "# 中转服务器地址 host:port（UDP），在控制台里修改时记下\n",
        "# Relay server address host:port (UDP), saved when edited in the console\n"
    )
}

fn server_fp_note() -> String {
    tr!(
        "# 中转服务器证书 SHA-256 指纹（留空则首次连接自动信任），在控制台里修改时记下\n",
        "# Relay server certificate SHA-256 fingerprint (blank = trust on first use), saved when edited in the console\n"
    )
}

/// 连接中转服务器用的配置；未配置服务器时返回 `None`
pub fn try_link() -> Option<Arc<LinkConfig>> {
    server_runtime()
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .link
        .clone()
}

/// 未配置中转服务器时的零中转占位配置（允许跳过引导并直接使用 LAN / Tailscale 直连）
pub fn direct_only_link() -> Arc<LinkConfig> {
    let (name, os) = crate::sysinfo::host_identity();
    Arc::new(LinkConfig {
        fallback_coordinators: Vec::new(),
        preferred_coordinator: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
        #[cfg(windows)]
        network_interface: settings().network_interface.clone(),
        server: String::new(),
        relay_token: None,
        trust: Trust::FirstUse(Arc::new(airhand_link::net::MemoryTrust::default())),
        name,
        os,
    })
}

/// 连接中转服务器用的配置（保留给确定已配置的调用方）
#[allow(dead_code)]
pub fn link() -> Arc<LinkConfig> {
    try_link().expect("relay server is not configured")
}

/// 是否配置了固定的服务器证书指纹（否则第一次连接时记下，控制台据此说明）
pub fn pinned() -> bool {
    try_link().is_some_and(|l| l.pinned())
}

/// 第一次连上服务器时记下的证书指纹：存在 config.toml 的 `[server_trust]` 里（服务器地址 + 指纹，
/// 换了服务器就重新记）。每次连接前重新读文件：Windows 上配置文件由系统服务里的被控端维护，
/// 控制台（用户进程）写不进去，它自己记下的只在内存里，之后用被控端记下的那一个
#[derive(Default)]
struct FileTrust(MemoryTrust);

impl TrustStore for FileTrust {
    fn load(&self, server: &str) -> Option<[u8; 32]> {
        let fp = read_text()
            .as_deref()
            .and_then(|t| saved_trust(t, server))
            .or_else(|| self.0.load(server))?;
        self.0.save(server, fp);
        Some(fp)
    }

    fn save(&self, server: &str, fp: [u8; 32]) {
        self.0.save(server, fp);
        if let Err(e) = edit(|doc| {
            put_trust(doc, server, &fp);
            Ok(())
        }) {
            // Windows 的控制台进程：配置文件在安装目录里，由服务里的被控端记下
            info!("can't save the server certificate fingerprint ({e:#}), keeping it in memory");
        }
    }
}

/// 为 `server` 记下的 TOFU 指纹：优先查 `[[servers]]` 中对应节点，再回退旧 `[server_trust]`
fn saved_trust(text: &str, server: &str) -> Option<[u8; 32]> {
    let doc: DocumentMut = text.parse().ok()?;
    let norm = airhand_link::invite::normalize_addr(server).unwrap_or_else(|_| server.trim().to_string());
    if let Some(arr) = doc.get("servers").and_then(|v| v.as_array_of_tables()) {
        for t in arr.iter() {
            let a = t
                .get("addr")
                .and_then(|v| v.as_str())
                .and_then(|s| airhand_link::invite::normalize_addr(s).ok());
            if a.as_deref() == Some(norm.as_str()) {
                if let Some(fp_str) = t.get("trusted_fp").and_then(|v| v.as_str()) {
                    if let Ok(Some(fp)) = parse_fingerprint(fp_str) {
                        return Some(fp);
                    }
                }
            }
        }
    }
    let t = doc.get("server_trust")?.as_table_like()?;
    let legacy = t
        .get("server")?
        .as_str()
        .and_then(|s| airhand_link::invite::normalize_addr(s).ok());
    if legacy.as_deref() != Some(norm.as_str()) {
        return None;
    }
    parse_fingerprint(t.get("fp")?.as_str()?).ok()?
}

fn put_trust(doc: &mut DocumentMut, server: &str, fp: &[u8; 32]) {
    let norm = airhand_link::invite::normalize_addr(server).unwrap_or_else(|_| server.trim().to_string());
    let hex = format_fingerprint(fp);
    if let Some(arr) = doc.get_mut("servers").and_then(|v| v.as_array_of_tables_mut()) {
        for t in arr.iter_mut() {
            let matches = t
                .get("addr")
                .and_then(|v| v.as_str())
                .and_then(|s| airhand_link::invite::normalize_addr(s).ok())
                .as_deref()
                == Some(norm.as_str());
            if matches {
                t["trusted_fp"] = toml_edit::value(hex.as_str());
            }
        }
    }
    let item = doc.entry("server_trust").or_insert_with(|| {
        let mut t = toml_edit::Table::new();
        t.decor_mut().set_prefix(format!("\n{}", trust_comment()));
        Item::Table(t)
    });
    if !item.is_table() {
        *item = Item::Table(toml_edit::Table::new());
    }
    item["server"] = toml_edit::value(norm.as_str());
    item["fp"] = toml_edit::value(hex.as_str());
}

/// 写在 `[server_trust]` 前面的说明
fn trust_comment() -> String {
    tr!(
        "# 第一次连上中转服务器时记下的证书指纹（没有设置 server_fp 时使用）：之后服务器的证书变了就拒绝连接，防止有人冒充服务器。\n# 服务器确实换了证书时，删掉这一段（或者写上新的 server_fp），然后重新启动 Airhand\n",
        "# Certificate fingerprint remembered on the first connection to the relay server (used when server_fp isn't set): if the server's certificate changes later, Airhand refuses to connect, so nobody can impersonate the server.\n# If the server really got a new certificate, delete this section (or set the new server_fp) and restart Airhand\n"
    )
}

// ───────────────────────────── 写配置 ─────────────────────────────

/// 新建配置文件时的内容（按系统语言写注释）
fn template() -> String {
    let fp = if LOCK_SERVERS || DEFAULT_SERVER_FP.is_empty() {
        tr!(
            "（未设置，第一次连接时记住服务器的证书）",
            "(none, the server's certificate is remembered on the first connection)"
        )
    } else {
        DEFAULT_SERVER_FP.to_string()
    };
    let server = if LOCK_SERVERS {
        "(locked)"
    } else {
        DEFAULT_SERVER
    };
    #[cfg(not(windows))]
    {
        template_user(server, &fp)
    }
    #[cfg(windows)]
    {
        template_windows(server, &fp)
    }
}

/// Windows 的模板：文件在安装目录里，由系统服务（仅为当前用户安装时是托盘进程）维护
#[cfg(windows)]
fn template_windows(server: &str, fp: &str) -> String {
    tr!(
        r#"# Airhand 配置文件。修改后要重新启动 Airhand 才生效（托盘菜单"退出"，然后再打开 Airhand）。
# 这个文件由 Airhand 维护（保存控制码、开机自动启动、界面语言、控制台的"我的设备"），手动修改的内容和注释都会保留。
# 不小心删掉了也没关系：Airhand 会按默认配置重新生成，控制码和我的设备不会丢。

# 中转服务器地址 host:port（UDP）。不设置时使用编译进程序的地址：{server}
# server = "relay.example.com:4433"

# 中转服务器证书的 SHA-256 指纹（服务器日志里打印的 64 位十六进制，可以用 : 或空格分隔）。
# 设为 "" 表示不固定指纹：第一次连接时记住服务器的证书（下面的 [server_trust]），之后证书变了就拒绝连接。不设置时使用编译进程序的指纹：{fp}
# server_fp = ""

# 指定 Airhand 远控使用的网卡，名称见 netsh interface show interface。
# network_interface = "WLAN"

# 开机自动启动。为所有用户安装时：开机后被控端服务自动运行（登录之前也能被控制），登录后显示托盘图标；
# 仅为当前用户安装时：这个用户登录后自动打开 Airhand。托盘菜单里也可以切换
autostart = true

# 控制码：第一次连上服务器时由服务器分配，之后一直使用同一个（重启、掉线、升级都不变）。
# 托盘菜单"更换控制码"会换一个新的；删掉 code 和 secret 则下次启动时重新分配。
# secret 是取回这个控制码的凭据，用 Windows DPAPI 加密过，只有这台电脑上的 Airhand 能解开
[code]
"#,
        r#"# Airhand configuration. Restart Airhand after editing it (tray menu "Quit", then open Airhand again).
# Airhand maintains this file (it saves the control code, the autostart setting, the UI language and the console's "My devices"); your edits and comments are kept.
# If it gets deleted by accident, Airhand recreates it with the default settings, keeping the control code and your devices.

# Relay server address host:port (UDP). Without it the address built into the program is used: {server}
# server = "relay.example.com:4433"

# SHA-256 fingerprint of the relay server certificate (the 64 hex digits printed in the server log, `:` and spaces are allowed).
# "" means no fixed fingerprint: the server's certificate is remembered on the first connection ([server_trust] below) and a different one is refused later. Without it the built-in fingerprint is used: {fp}
# server_fp = ""

# Network adapter for Airhand remote sessions. List names with netsh interface show interface.
# network_interface = "Wi-Fi"

# Start with Windows. Installed for all users: the host service runs after boot (the computer can be controlled before anyone signs in),
# and the tray icon shows up after signing in. Installed just for one user: Airhand opens when that user signs in. Can also be changed in the tray menu
autostart = true

# Control code: assigned by the server the first time, then always the same (across restarts, disconnects and upgrades).
# "Change control code" in the tray menu gets a new one; delete code and secret to get a new one at the next start.
# secret proves to the server that this computer owns the code. It's encrypted with Windows DPAPI, only Airhand on this computer can read it
[code]
"#
    )
}

/// macOS / Linux 的模板：文件在用户自己的目录里，没有开机自动启动
#[cfg(not(windows))]
fn template_user(server: &str, fp: &str) -> String {
    let quit = if cfg!(target_os = "macos") {
        tr!(
            "菜单栏图标的菜单里选\"退出\"",
            "\"Quit\" in the menu bar icon's menu"
        )
    } else {
        tr!("托盘菜单\"退出\"", "tray menu \"Quit\"")
    };
    tr!(
        r#"# Airhand 配置文件。修改后要重新启动 Airhand 才生效（{quit}，然后再打开 Airhand）。
# 这个文件由 Airhand 维护（保存控制码、界面语言和控制台的"我的设备"），手动修改的内容和注释都会保留。
# 不小心删掉了也没关系：Airhand 会按默认配置重新生成，控制码和我的设备不会丢。
# 里面的控制码能用来控制电脑，所以只有你的账户能读写这个文件（权限 600），不要发给别人。

# 中转服务器地址 host:port（UDP）。不设置时使用编译进程序的地址：{server}
# server = "relay.example.com:4433"

# 中转服务器证书的 SHA-256 指纹（服务器日志里打印的 64 位十六进制，可以用 : 或空格分隔）。
# 设为 "" 表示不固定指纹：第一次连接时记住服务器的证书（下面的 [server_trust]），之后证书变了就拒绝连接。不设置时使用编译进程序的指纹：{fp}
# server_fp = ""

# 本机的控制码：第一次连上服务器时由服务器分配，之后一直使用同一个（重启、掉线、升级都不变）。
# 菜单里"更换控制码"会换一个新的；删掉 code 和 secret 则下次启动时重新分配。
# secret 是取回这个控制码的凭据
[code]
"#,
        r#"# Airhand configuration. Restart Airhand after editing it ({quit}, then open Airhand again).
# Airhand maintains this file (it saves the control code, the UI language and the console's "My devices"); your edits and comments are kept.
# If it gets deleted by accident, Airhand recreates it with the default settings, keeping the control code and your devices.
# The control codes in it can be used to control computers, so only your account can read and write it (mode 600). Don't share it.

# Relay server address host:port (UDP). Without it the address built into the program is used: {server}
# server = "relay.example.com:4433"

# SHA-256 fingerprint of the relay server certificate (the 64 hex digits printed in the server log, `:` and spaces are allowed).
# "" means no fixed fingerprint: the server's certificate is remembered on the first connection ([server_trust] below) and a different one is refused later. Without it the built-in fingerprint is used: {fp}
# server_fp = ""

# This computer's control code: assigned by the server the first time, then always the same (across restarts, disconnects and upgrades).
# "Change control code" in the menu gets a new one; delete code and secret to get a new one at the next start.
# secret proves to the server that this computer owns the code
[code]
"#
    )
}

/// 写在第一台设备前面的说明
fn devices_comment() -> String {
    #[cfg(windows)]
    let how = tr!(
        "code 用你的 Windows 账户加密过，别的账户、别的电脑解不开；手动添加时直接写 6 位数字。",
        "code is encrypted with your Windows account; other accounts and computers can't read it. To add one by hand, just write the 6 digits."
    );
    #[cfg(not(windows))]
    let how = tr!(
        "code 是对方的控制码，有了它就能控制那台电脑。",
        "code is the remote computer's control code: anyone who has it can control that computer."
    );
    tr!(
        "# 我的设备：控制台连接过的电脑，连上时自动保存（\"新建连接\"页里的\"我的设备\"，最多 50 台）。\n# {how}\n",
        "# My devices: computers the console has connected to, saved automatically (\"My devices\" on the New connection page, up to 50).\n# {how}\n"
    )
}

/// 本进程最近一次读到 / 写入的配置文件内容。文件被删掉时从这里接着用控制码、开机自动启动、我的设备（见 [`regenerate`]）。
/// 同时也是读改写配置文件的锁：被控端保存控制码、控制台保存设备可能同时发生
static LAST: Mutex<Option<String>> = Mutex::new(None);

fn last() -> MutexGuard<'static, Option<String>> {
    LAST.lock().unwrap_or_else(|e| e.into_inner())
}

/// 按模板（默认配置）生成配置文件的内容。`before` 是文件被删掉之前的内容：服务器等设置回到默认，
/// 状态接着用——开机自动启动（Windows）、选过的界面语言、结束远程后锁屏、不自动睡眠、远程控制时暂停隔空投送、本机的控制码、我的设备。只搬值，模板里的说明和顺序不动
fn regenerate(before: Option<&str>) -> Result<DocumentMut> {
    let mut doc: DocumentMut = template().parse()?;
    let Some(old) = before.and_then(|t| t.parse::<DocumentMut>().ok()) else {
        return Ok(doc);
    };
    // Windows 的模板里有；macOS 的模板里没有，之前有的话（已经按默认打开过登录时自动启动）照样加上
    if let Some(on) = old.get("autostart").and_then(Item::as_bool)
        && (doc.contains_key("autostart") || cfg!(target_os = "macos"))
    {
        put_autostart(&mut doc, on);
    }
    if let Some(lang) = old
        .get("language")
        .and_then(Item::as_str)
        .and_then(Lang::from_code)
    {
        put_language(&mut doc, lang);
    }
    if let Some(on) = old.get("lock_on_end").and_then(Item::as_bool) {
        put_lock_on_end(&mut doc, on);
    }
    if let Some(on) = old.get("prevent_sleep").and_then(Item::as_bool) {
        put_prevent_sleep(&mut doc, on);
    }
    if let Some(on) = old.get("pause_awdl").and_then(Item::as_bool) {
        put_pause_awdl(&mut doc, on);
    }
    if let Some(c) = old
        .get("update_channel")
        .and_then(Item::as_str)
        .and_then(crate::update_channel::Channel::from_code)
    {
        put_update_channel(&mut doc, c);
    }
    if let Some(on) = old.get("check_updates").and_then(Item::as_bool) {
        put_check_updates(&mut doc, on);
    }
    if let Some(item) = old.get("active_server").filter(|i| i.is_value()) {
        doc["active_server"] = item.clone();
    }
    if let Some(item) = old.get("servers").filter(|i| i.is_array_of_tables()) {
        doc["servers"] = item.clone();
    }
    if let (Some(from), Some(to)) = (
        old.get("code").and_then(Item::as_table_like),
        doc.get_mut("code").and_then(Item::as_table_like_mut),
    ) {
        for (k, v) in from.iter() {
            to.insert(k, v.clone());
        }
    }
    // 记下的服务器指纹：不重新记（重新记的话，那一次连接就防不了中间人）
    if let Some((server, fp)) = old.get("server_trust").and_then(|t| {
        let server = t.get("server")?.as_str()?.to_string();
        let fp = parse_fingerprint(t.get("fp")?.as_str()?).ok()??;
        Some((server, fp))
    }) {
        put_trust(&mut doc, &server, &fp);
    }
    // 端到端加密的身份、配对码、配对过的控制端：丢了的话控制端会认为本机"身份变了"，配对过的也要重新配对
    for key in ["host", "controller"] {
        if let Some(item) = old.get(key).filter(|i| i.is_table()) {
            doc[key] = item.clone();
        }
    }
    if let Some(item) = old.get("paired").filter(|i| i.is_array_of_tables()) {
        doc["paired"] = item.clone();
    }
    // 设备写在最后，前面有自己的说明
    if let Some(item) = old.get("device").filter(|i| i.is_array_of_tables()) {
        doc["device"] = item.clone();
    }
    Ok(doc)
}

/// 修改配置文件（不存在时按默认配置重新生成）。没有配置文件时什么也不做
fn edit(f: impl FnOnce(&mut DocumentMut) -> Result<()>) -> Result<()> {
    match path() {
        Some(path) => edit_at(&path, f),
        None => Ok(()),
    }
}

fn edit_at(path: &Path, f: impl FnOnce(&mut DocumentMut) -> Result<()>) -> Result<()> {
    let mut last = last();
    if FROZEN.load(std::sync::atomic::Ordering::Acquire) {
        return Ok(());
    }
    let mut doc = match std::fs::read_to_string(path) {
        // 用户写坏了的文件不覆盖：这次就不保存了
        Ok(text) => text.parse::<DocumentMut>().map_err(|e| {
            anyhow::anyhow!("{} isn't valid TOML, leaving it alone: {e}", path.display())
        })?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => regenerate(last.as_deref())?,
        Err(e) => return Err(e.into()),
    };
    f(&mut doc)?;
    let text = doc.to_string();
    write(path, &text)?;
    *last = Some(text);
    Ok(())
}

/// 先写临时文件再改名：写到一半断电也不会把配置文件弄坏。目录不存在时创建（macOS / Linux 第一次运行、
/// 整个目录被删掉了）；macOS / Linux 上目录只有本账户能进（700），文件只有本账户能读写（600）
fn write(path: &Path, text: &str) -> Result<()> {
    if let Some(dir) = path.parent() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(dir)?;
        }
        #[cfg(not(unix))]
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("toml.tmp");
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let _ = std::fs::remove_file(&tmp);
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)?;
        // umask 只会去掉权限，这里再明确设一次
        f.set_permissions(std::fs::Permissions::from_mode(0o600))?;
        f.write_all(text.as_bytes())?;
        f.sync_all()?;
    }
    #[cfg(not(unix))]
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

/// 配置文件不存在时按默认配置新建，存在时记下它的内容（见 [`keep_file`]）。
/// 维护配置文件的进程启动时调用（Windows 安装版是服务里的被控端，其它情况是托盘进程），安装时也调用
pub fn ensure_file() -> Result<()> {
    let Some(path) = path() else {
        return Ok(());
    };
    match std::fs::read_to_string(&path) {
        Ok(text) => {
            if text.parse::<DocumentMut>().is_ok() {
                *last() = Some(text);
            }
            Ok(())
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            edit(|_| Ok(()))?;
            info!("created {}", path.display());
            Ok(())
        }
        Err(e) => Err(e.into()),
    }
}

/// 运行中配置文件被删掉了（文件或者整个目录）：几秒之内按默认配置重新生成，控制码、开机自动启动、
/// 我的设备从删掉之前的内容接着用。只在维护配置文件的进程里调用（见 [`ensure_file`]）
pub fn keep_file() {
    let Some(path) = path() else {
        return;
    };
    let spawned = std::thread::Builder::new()
        .name("airhand-config".into())
        .spawn(move || {
            let mut seen = None;
            loop {
                std::thread::sleep(KEEP_CHECK);
                #[cfg(test)]
                if STOP_KEEPING.load(std::sync::atomic::Ordering::Relaxed) {
                    return;
                }
                if FROZEN.load(std::sync::atomic::Ordering::Acquire) {
                    return;
                }
                match std::fs::metadata(&path) {
                    Ok(m) => {
                        // 文件变了（包括手动修改）：记下新的内容，删掉之后接着用的是最新的
                        let modified = m.modified().ok();
                        if modified != seen {
                            seen = modified;
                            let mut last = last();
                            if let Ok(text) = std::fs::read_to_string(&path)
                                && text.parse::<DocumentMut>().is_ok()
                            {
                                *last = Some(text);
                            }
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                        seen = None;
                        match edit_at(&path, |_| Ok(())) {
                            Ok(()) => info!("{} was deleted, recreated it", path.display()),
                            Err(e) => warn!("can't recreate {}: {e:#}", path.display()),
                        }
                    }
                    Err(_) => {}
                }
            }
        });
    if let Err(e) = spawned {
        warn!("can't watch the configuration file: {e}");
    }
}

/// 卸载（macOS 菜单里的"卸载 Airhand…"）、Windows 仅为当前用户安装的那一份给为所有用户安装的那份让开时：
/// 从现在起不再写配置文件，配置文件被删掉也不再重新生成。还在运行的东西（例如正在停下来的被控端保存控制码）
/// 也写不回去。返回时，正在写的那一次已经写完
#[cfg(any(target_os = "macos", windows))]
pub fn freeze() {
    let _wait = last();
    FROZEN.store(true, std::sync::atomic::Ordering::Release);
}

/// 读取指定中转服务器保存的固定控制码（按 `server_addr` 隔离，切换节点绝不串码）
pub fn code_for_server(server_addr: &str) -> Option<Reclaim> {
    let norm = airhand_link::invite::normalize_addr(server_addr).ok()?;
    let text = read_text()?;
    let doc: DocumentMut = text.parse().ok()?;
    if let Some(arr) = doc.get("servers").and_then(|v| v.as_array_of_tables()) {
        for t in arr.iter() {
            let matches = t
                .get("addr")
                .and_then(|v| v.as_str())
                .and_then(|s| airhand_link::invite::normalize_addr(s).ok())
                .as_deref()
                == Some(norm.as_str());
            if matches
                && let Some(c) = t.get("code").and_then(|v| v.as_integer())
                && let Some(sec) = t.get("code_secret").and_then(|v| v.as_str())
            {
                return match (u32::try_from(c), secret::open(sec)) {
                    (Ok(code), Ok(secret)) => Some(Reclaim { code, secret }),
                    _ => None,
                };
            }
        }
    }
    // 兼容顶层 [code]：优先匹配 [code].server，其次匹配顶层 server；
    // 若两者均未写（例如私有版 LOCK_SERVERS 或默认模板中 `# server = ...` 处于注释状态），
    // 则当目标就是默认或当前激活服务器时允许取回，避免每次重启/更新都丢失固定控制码。
    if let Some(t) = doc.get("code").and_then(|v| v.as_table_like()) {
        let code_srv = t
            .get("server")
            .and_then(|v| v.as_str())
            .and_then(|s| airhand_link::invite::normalize_addr(s).ok());
        let legacy_srv = doc
            .get("server")
            .and_then(|v| v.as_str())
            .and_then(|s| airhand_link::invite::normalize_addr(s).ok());
        let default_srv = airhand_link::invite::normalize_addr(DEFAULT_SERVER).ok();
        let active_srv = airhand_link::invite::normalize_addr(&server_config().0).ok();
        let owner_matches = if let Some(srv) = code_srv {
            srv == norm
        } else if let Some(srv) = legacy_srv {
            srv == norm
        } else {
            default_srv.as_deref() == Some(norm.as_str())
                || active_srv.as_deref() == Some(norm.as_str())
        };
        if owner_matches
            && let Some(c) = t.get("code").and_then(|v| v.as_integer())
            && let Some(sec) = t.get("secret").and_then(|v| v.as_str())
        {
            return match (u32::try_from(c), secret::open(sec)) {
                (Ok(code), Ok(secret)) => Some(Reclaim { code, secret }),
                _ => None,
            };
        }
    }
    None
}

/// 读取当前中转服务器已保存的 6 位明文控制码（无需解密 `code_secret`，在 Windows SYSTEM 服务模式下同样可用）
pub fn saved_host_code_digits() -> Option<String> {
    let (srv, _) = server_config();
    let norm = airhand_link::invite::normalize_addr(&srv).ok()?;
    let text = read_text()?;
    let doc: DocumentMut = text.parse().ok()?;
    if let Some(arr) = doc.get("servers").and_then(|v| v.as_array_of_tables()) {
        for t in arr.iter() {
            let matches = t
                .get("addr")
                .and_then(|v| v.as_str())
                .and_then(|s| airhand_link::invite::normalize_addr(s).ok())
                .as_deref()
                == Some(norm.as_str());
            if matches
                && let Some(c) = t.get("code").and_then(|v| v.as_integer())
                && let Ok(code) = u32::try_from(c)
                && code < 1_000_000
            {
                return Some(format!("{code:06}"));
            }
        }
    }
    if let Some(t) = doc.get("code").and_then(|v| v.as_table_like())
        && let Some(c) = t.get("code").and_then(|v| v.as_integer())
        && let Ok(code) = u32::try_from(c)
        && code < 1_000_000
    {
        let code_srv = t
            .get("server")
            .and_then(|v| v.as_str())
            .and_then(|s| airhand_link::invite::normalize_addr(s).ok());
        let legacy_srv = doc
            .get("server")
            .and_then(|v| v.as_str())
            .and_then(|s| airhand_link::invite::normalize_addr(s).ok());
        let owner_matches = if let Some(srv) = code_srv {
            srv == norm
        } else {
            legacy_srv.is_none() || legacy_srv.as_deref() == Some(norm.as_str())
        };
        if owner_matches {
            return Some(format!("{code:06}"));
        }
    }
    None
}

/// 按指定 `server_addr` 保存服务器分配的控制码，避免热切换瞬间旧连接回调写串新节点
pub fn save_code_for_server(server_addr: &str, code: Option<Reclaim>) -> Result<()> {
    let norm = airhand_link::invite::normalize_addr(server_addr).ok();
    let sealed = match code {
        Some(r) => Some((i64::from(r.code), secret::seal(&r.secret)?)),
        None => None,
    };
    edit(|doc| {
        let mut wrote_in_profile = false;
        if let (Some(target), Some(arr)) = (
            norm.as_deref(),
            doc.get_mut("servers").and_then(|v| v.as_array_of_tables_mut()),
        ) {
            for t in arr.iter_mut() {
                let matches = t
                    .get("addr")
                    .and_then(|v| v.as_str())
                    .and_then(|s| airhand_link::invite::normalize_addr(s).ok())
                    .as_deref()
                    == Some(target);
                if matches {
                    match &sealed {
                        Some((c, sec)) => {
                            t["code"] = toml_edit::value(*c);
                            t["code_secret"] = toml_edit::value(sec.as_str());
                        }
                        None => {
                            t.remove("code");
                            t.remove("code_secret");
                        }
                    }
                    wrote_in_profile = true;
                }
            }
        }
        // 同时镜像到顶层 [code]（仅当是当前激活服务器或尚未启用 [[servers]]）
        let is_active = norm.as_deref() == Some(server_config().0.as_str()) || !wrote_in_profile;
        if is_active {
            let table = doc
                .entry("code")
                .or_insert(toml_edit::table())
                .as_table_mut()
                .ok_or_else(|| anyhow::anyhow!("`code` in config.toml must be a table"))?;
            match &sealed {
                Some((c, sec)) => {
                    table["code"] = toml_edit::value(*c);
                    table["secret"] = toml_edit::value(sec.as_str());
                    if let Some(target) = norm.as_deref() {
                        table["server"] = toml_edit::value(target);
                    }
                }
                None => {
                    table.remove("code");
                    table.remove("secret");
                    table.remove("server");
                }
            }
        }
        Ok(())
    })
}

/// 保存服务器分配的控制码；`None` 表示放弃了原来的控制码（下次启动时重新分配）
pub fn save_code(code: Option<Reclaim>) -> Result<()> {
    let active = server_config().0;
    save_code_for_server(&active, code)
}

/// 保存开机自动启动的设置（macOS：登录时自动启动的记录）
#[cfg_attr(target_os = "linux", allow(dead_code))]
pub fn save_autostart(on: bool) -> Result<()> {
    edit(|doc| {
        put_autostart(doc, on);
        Ok(())
    })
}

/// macOS：还没有按默认打开过登录时自动启动（配置文件里还没有 `autostart`）。
///
/// macOS 的模板里没有这一项：第一次从"应用程序"文件夹运行时，Airhand 和 Windows 一样默认打开登录时自动启动，
/// 然后记下 `autostart`，之后再也不会自己打开——用户关掉了就一直关着（见 [`crate::login_item`]）。
/// 配置文件不存在、写坏了时返回 `false`：判断不了，宁可不打开
#[cfg(target_os = "macos")]
pub fn autostart_default_pending() -> bool {
    read_text()
        .and_then(|t| t.parse::<DocumentMut>().ok())
        .is_some_and(|doc| !doc.contains_key("autostart"))
}

/// 写入 `autostart`（macOS 的模板里没有，加上时带一段说明）
fn put_autostart(doc: &mut DocumentMut, on: bool) {
    put_setting(doc, "autostart", toml_edit::value(on), autostart_note);
}

/// 保存选的界面语言（托盘菜单、控制台里切换的）
pub fn save_language(lang: Lang) -> Result<()> {
    edit(|doc| {
        put_language(doc, lang);
        Ok(())
    })
}

/// 写入 `language`（模板里没有：没选过就跟随系统语言。加上时带一段说明）
fn put_language(doc: &mut DocumentMut, lang: Lang) {
    put_setting(
        doc,
        "language",
        toml_edit::value(lang.code()),
        language_note,
    );
}

/// 保存"结束远程后锁屏"（托盘菜单里切换的）
pub fn save_lock_on_end(on: bool) -> Result<()> {
    edit(|doc| {
        put_lock_on_end(doc, on);
        Ok(())
    })
}

/// 写入 `lock_on_end`（模板里没有：默认锁屏。加上时带一段说明）
fn put_lock_on_end(doc: &mut DocumentMut, on: bool) {
    put_setting(doc, "lock_on_end", toml_edit::value(on), lock_on_end_note);
}

/// `lock_on_end` 前面的说明
fn lock_on_end_note() -> String {
    tr!(
        "# 远程控制结束后锁屏（控制端断开；断线的话等它重连 30 秒），防窥模式也随之退出。在托盘菜单\"结束远程后锁屏\"里切换时记下\n",
        "# Lock the screen when the remote control ends (the controller disconnects; if it dropped, after 30 seconds for it to reconnect), which also ends privacy mode. Saved when you switch \"Lock screen when remote control ends\" in the tray menu\n"
    )
}

/// 保存"不自动睡眠"（菜单栏图标的菜单里切换的，macOS）
pub fn save_prevent_sleep(on: bool) -> Result<()> {
    edit(|doc| {
        put_prevent_sleep(doc, on);
        Ok(())
    })
}

/// 写入 `prevent_sleep`（模板里没有：默认照常睡眠。加上时带一段说明）
fn put_prevent_sleep(doc: &mut DocumentMut, on: bool) {
    put_setting(
        doc,
        "prevent_sleep",
        toml_edit::value(on),
        prevent_sleep_note,
    );
}

/// `prevent_sleep` 前面的说明
fn prevent_sleep_note() -> String {
    tr!(
        "# 不自动睡眠（macOS）：Airhand 作为被控端运行、接着外接电源时，电脑不因为空闲而睡眠，一直能被连接（显示器照常熄灭）。在菜单栏图标的菜单\"不自动睡眠\"里切换时记下\n",
        "# Prevent automatic sleeping (macOS): while Airhand runs as a host on a power adapter, the computer doesn't sleep when idle, so it can always be reached (the display still turns off). Saved when you switch \"Prevent automatic sleeping\" in the menu bar icon's menu\n"
    )
}

/// 保存"远程控制时暂停隔空投送"（菜单栏图标的菜单里切换的，macOS）
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn save_pause_awdl(on: bool) -> Result<()> {
    edit(|doc| {
        put_pause_awdl(doc, on);
        Ok(())
    })
}

/// 写入 `pause_awdl`（模板里没有：默认不暂停。加上时带一段说明）
fn put_pause_awdl(doc: &mut DocumentMut, on: bool) {
    put_setting(doc, "pause_awdl", toml_edit::value(on), pause_awdl_note);
}

/// `pause_awdl` 前面的说明
fn pause_awdl_note() -> String {
    tr!(
        "# 远程控制时暂停隔空投送（macOS）：用 Wi-Fi 联网、被远程控制或者控制别的电脑时暂停 AWDL（隔空投送、隔空播放、随航、通用控制等用的 Wi-Fi 直连），远程控制不再周期性地卡顿，结束后恢复。要装一个小组件，在菜单栏图标的菜单\"远程控制时暂停隔空投送\"里打开、关掉时记下\n",
        "# Pause AirDrop during remote control (macOS): while on Wi-Fi and being controlled or controlling another computer, pause AWDL (the Wi-Fi peer-to-peer link of AirDrop, AirPlay, Sidecar, Universal Control and the like) so remote control doesn't stutter now and then; it resumes afterwards. Needs a small helper; saved when you switch \"Pause AirDrop during remote control\" in the menu bar icon's menu\n"
    )
}

/// 保存更新的设置：更新通道、要不要自动检查（托盘菜单、控制台里切换的，见 [`crate::update`]）
pub fn save_update(channel: crate::update_channel::Channel, check: bool) -> Result<()> {
    edit(|doc| {
        put_update_channel(doc, channel);
        put_check_updates(doc, check);
        Ok(())
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DropSettings {
    pub scandrop_url: String,
    pub scandrop_hotkey: String,
    pub scandrop_float_enabled: bool,
    pub drop_temp_days: u32,
}

fn drop_runtime() -> &'static std::sync::RwLock<DropSettings> {
    static RT: OnceLock<std::sync::RwLock<DropSettings>> = OnceLock::new();
    RT.get_or_init(|| {
        let s = settings();
        std::sync::RwLock::new(DropSettings {
            scandrop_url: s.scandrop_url.clone(),
            scandrop_hotkey: s.scandrop_hotkey.clone(),
            scandrop_float_enabled: s.scandrop_float_enabled,
            drop_temp_days: s.drop_temp_days,
        })
    })
}

pub fn drop_settings() -> DropSettings {
    drop_runtime()
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

pub fn set_drop_settings_runtime(
    scandrop_url: &str,
    scandrop_hotkey: &str,
    scandrop_float_enabled: bool,
    drop_temp_days: u32,
) {
    let url = if LOCK_SERVERS {
        normalize_scandrop_url_default(DEFAULT_SCANDROP_URL)
    } else {
        scandrop_url.trim().to_string()
    };
    let hk = if scandrop_hotkey.trim().is_empty() {
        default_scandrop_hotkey().to_string()
    } else {
        scandrop_hotkey.trim().to_string()
    };
    *drop_runtime().write().unwrap_or_else(|e| e.into_inner()) = DropSettings {
        scandrop_url: url,
        scandrop_hotkey: hk,
        scandrop_float_enabled,
        drop_temp_days,
    };
}

pub fn save_drop_settings(
    scandrop_url: &str,
    scandrop_hotkey: &str,
    scandrop_float_enabled: bool,
    drop_temp_days: u32,
) -> Result<()> {
    let url = if LOCK_SERVERS {
        normalize_scandrop_url_default(DEFAULT_SCANDROP_URL)
    } else {
        scandrop_url.trim().to_string()
    };
    let hk = if scandrop_hotkey.trim().is_empty() {
        default_scandrop_hotkey().to_string()
    } else {
        scandrop_hotkey.trim().to_string()
    };
    edit(|doc| {
        if !LOCK_SERVERS {
            put_setting(
                doc,
                "scandrop_url",
                toml_edit::value(url.as_str()),
                scandrop_url_note,
            );
        }
        put_setting(
            doc,
            "scandrop_hotkey",
            toml_edit::value(hk.as_str()),
            scandrop_hotkey_note,
        );
        put_setting(
            doc,
            "scandrop_float_enabled",
            toml_edit::value(scandrop_float_enabled),
            scandrop_float_enabled_note,
        );
        put_setting(
            doc,
            "drop_temp_days",
            toml_edit::value(i64::from(drop_temp_days)),
            drop_temp_days_note,
        );
        Ok(())
    })?;
    set_drop_settings_runtime(&url, &hk, scandrop_float_enabled, drop_temp_days);
    Ok(())
}

fn scandrop_float_enabled_note() -> String {
    tr!(
        "# 是否启用桌面独立文件快传悬浮窗（默认 true）\n",
        "# Enable the standalone desktop file-transfer floating window (default true)\n"
    )
}

fn scandrop_url_note() -> String {
    tr!(
        "# ScanDrop 服务地址（可选）：用于二维码跨端快传，例如 https://drop.example.com/\n",
        "# ScanDrop server URL (optional): used for QR code quick drop, e.g. https://drop.example.com/\n"
    )
}

fn scandrop_hotkey_note() -> String {
    tr!(
        "# ScanDrop 浮窗全局快捷键（Windows/Linux 默认 Alt+Shift+Q，macOS 默认 Cmd+Shift+Y）\n",
        "# Global shortcut for the ScanDrop floating window (Alt+Shift+Q on Windows/Linux, Cmd+Shift+Y on macOS)\n"
    )
}

fn drop_temp_days_note() -> String {
    tr!(
        "# DropSink 临时图片保留天数（默认 7 天，0 表示不自动清理 Downloads/Airhand/tmp/）\n",
        "# Retention days for temporary images in Downloads/Airhand/tmp/ (default 7, 0 disables cleanup)\n"
    )
}

/// 写入 `update_channel`（模板里没有：默认正式版。加上时带一段说明）
fn put_update_channel(doc: &mut DocumentMut, channel: crate::update_channel::Channel) {
    put_setting(
        doc,
        "update_channel",
        toml_edit::value(channel.code()),
        update_channel_note,
    );
}

/// 写入 `check_updates`（模板里没有：默认自动检查。加上时带一段说明）
fn put_check_updates(doc: &mut DocumentMut, on: bool) {
    put_setting(
        doc,
        "check_updates",
        toml_edit::value(on),
        check_updates_note,
    );
}

/// `update_channel` 前面的说明
fn update_channel_note() -> String {
    tr!(
        "# 更新通道：\"stable\"（正式版，默认）或 \"prerelease\"（预发布版：也升级到正在测试的 -rc 版本，新功能来得早，可能不稳定）。在托盘菜单、控制台的设置里切换时记下。只往新版本升级：换回正式版不会降级\n",
        "# Update channel: \"stable\" (releases, the default) or \"prerelease\" (also the -rc versions being tested: new features sooner, possibly unstable). Saved when you switch it in the tray menu or the console's settings. Updates only go forward: switching back to stable doesn't downgrade\n"
    )
}

/// `check_updates` 前面的说明
fn check_updates_note() -> String {
    tr!(
        "# 自动检查更新（启动后和每 6 小时问一次 GitHub）。发现新版本只提示，点了\"更新\"才下载安装。在托盘菜单、控制台的设置里切换时记下\n",
        "# Check for updates automatically (asks GitHub after starting and every 6 hours). A new version is only announced; it's downloaded and installed when you click \"Update\". Saved when you switch it in the tray menu or the console's settings\n"
    )
}

/// `language` 前面的说明
fn language_note() -> String {
    tr!(
        "# 界面语言：\"zh\"（简体中文）或 \"en\"（English），在托盘菜单或控制台里切换时记下。删掉这一项就跟随系统语言\n",
        "# UI language: \"zh\" (Simplified Chinese) or \"en\" (English), saved when you switch it in the tray menu or the console. Delete this line to follow the system language\n"
    )
}

/// 写入文件开头的一项设置（`key = value`）。已经有了就只改值；没有（模板里没有）时加上 `note()` 这段说明，
/// 排在已有的设置后面；一项设置都没有时放在文件开头的说明后面
/// （直接插入的话 toml_edit 会把它排在整个文件的第一行，开头的说明前面）
fn put_setting(doc: &mut DocumentMut, key: &str, value: Item, note: fn() -> String) {
    if let Some(item) = doc.get_mut(key) {
        *item = value;
        return;
    }
    let note = note();
    // 文件开头的说明属于排在最前面的那一项：已经有别的值（例如用户写了 server）时是那个值，
    // 否则是第一个表（模板里的 [code]），这时在最后一个空行处分开，前半段（开头的说明）移到这一项前面
    let has_values = doc.iter().any(|(_, item)| item.is_value());
    let mut prefix = format!("\n{note}");
    if !has_values
        && let Some((_, item)) = doc.iter_mut().find(|(_, item)| item.is_table())
        && let Some(table) = item.as_table_mut()
    {
        let old = table
            .decor()
            .prefix()
            .and_then(|p| p.as_str())
            .unwrap_or_default()
            .to_string();
        let (head, tail) = old
            .rfind("\n\n")
            .map_or((old.as_str(), ""), |i| old.split_at(i + 1));
        prefix = format!("{head}\n{note}");
        table
            .decor_mut()
            .set_prefix(format!("\n{}", tail.trim_start_matches('\n')));
    }
    doc.insert(key, value);
    if let Some(mut key) = doc.as_table_mut().key_mut(key) {
        key.leaf_decor_mut().set_prefix(prefix);
    }
}

/// macOS 上 `autostart` 前面的说明
fn autostart_note() -> String {
    tr!(
        "# 登录时自动启动（\"系统设置 → 通用 → 登录项\"里的\"登录时打开\"）。第一次从\"应用程序\"文件夹运行时默认打开。\n# 以系统设置为准：在菜单栏图标的菜单里切换、或者在系统设置里改，这里都会跟着更新；只改这一项不起作用\n",
        "# Open at login (\"Open at Login\" in System Settings → General → Login Items). Turned on the first time Airhand runs from the Applications folder.\n# System Settings is what counts: switch it in the menu bar icon's menu or in System Settings and this line follows; editing only this line has no effect\n"
    )
}

/// 保存控制台的"我的设备"：整个列表换成 `list`（[`crate::devices::for_file`] 整理过的，`code` 已经加密）
pub fn save_devices(list: &[crate::devices::Device]) -> Result<()> {
    edit(|doc| {
        put_devices(doc, list);
        Ok(())
    })
}

fn put_devices(doc: &mut DocumentMut, list: &[crate::devices::Device]) {
    let mut arr = toml_edit::ArrayOfTables::new();
    for t in list
        .iter()
        .take(crate::devices::MAX_IN_FILE)
        .filter_map(crate::devices::to_table)
    {
        arr.push(t);
    }
    if let Some(first) = arr.get_mut(0) {
        first
            .decor_mut()
            .set_prefix(format!("\n{}", devices_comment()));
    }
    doc.remove("device");
    if !arr.is_empty() {
        doc.insert("device", Item::ArrayOfTables(arr));
    }
}

// ───────────────────────────── 端到端加密的身份和配对 ─────────────────────────────

pub use airhand_link::host::{Paired, PairingState};

/// 本机作为被控端的端到端状态（`[host]` 和 `[[paired]]`）
#[derive(Debug, Default)]
pub struct HostSecurity {
    /// 身份密钥（私钥）；没有、解不开时为 `None`
    pub key: Option<[u8; 32]>,
    /// 配对码（没有、解不开时是空的：换一个新的，配对过的控制端照样记得）、有没有暂停、配对过的控制端
    pub pairing: PairingState,
}
/// 写在 `[host]` 前面的说明
fn host_comment() -> String {
    tr!(
        "# 本机作为被控端的端到端加密身份（key）和配对码（pairing），由 Airhand 维护，都是加密保存的。\n# 删掉 key 会生成新的身份：连过本机的控制端会提示本机的身份变了\n",
        "# This computer's end-to-end encryption identity as a host (key) and its pairing code (pairing). Maintained by Airhand, stored encrypted.\n# Deleting key creates a new identity: controllers that connected before will warn that this computer's identity changed\n"
    )
}

/// 写在第一个 `[[paired]]` 前面的说明
fn paired_comment() -> String {
    tr!(
        "# 配对过的控制端（它们的公钥）：不用配对码就能连本机。删掉一项就是忘掉那个控制端\n",
        "# Paired controllers (their public keys): they can connect without the pairing code. Delete an entry to forget that controller\n"
    )
}

/// 本机作为被控端的端到端状态（每次重新读文件）。密钥解不开（例如配置文件是从别的电脑拷来的）当作没有
pub fn host_security() -> HostSecurity {
    let Some(doc) = read_text().and_then(|t| t.parse::<DocumentMut>().ok()) else {
        return HostSecurity::default();
    };
    host_security_in(&doc)
}

fn host_security_in(doc: &DocumentMut) -> HostSecurity {
    let mut s = HostSecurity::default();
    if let Some(t) = doc.get("host").and_then(Item::as_table_like) {
        let open = |k: &str, kind| {
            let text = t.get(k)?.as_str()?;
            match secret::open_bytes(text, kind) {
                Ok(b) => Some(b),
                Err(e) => {
                    warn!("config.toml: can't read [host] {k} ({e:#})");
                    None
                }
            }
        };
        s.key = open("key", secret::Kind::HostKey).and_then(|b| <[u8; 32]>::try_from(b).ok());
        s.pairing.code = open("pairing", secret::Kind::Pairing)
            .and_then(|b| String::from_utf8(b).ok())
            .and_then(|p| airhand_proto::parse_pairing(&p))
            .unwrap_or_default();
        s.pairing.locked = t
            .get("pairing_locked")
            .and_then(Item::as_bool)
            .unwrap_or(false);
    }
    if let Some(arr) = doc.get("paired").and_then(Item::as_array_of_tables) {
        s.pairing.paired = arr
            .iter()
            .filter_map(|t| {
                let key = t.get("key")?.as_str()?.trim().to_ascii_lowercase();
                airhand_link::secure::unhex32(&key)?;
                Some(Paired {
                    key,
                    name: t
                        .get("name")
                        .and_then(Item::as_str)
                        .unwrap_or_default()
                        .chars()
                        .take(64)
                        .collect(),
                    since: match t.get("since") {
                        Some(Item::Value(toml_edit::Value::Datetime(d))) => {
                            crate::devices::to_millis(d.value()).unwrap_or(0)
                        }
                        _ => 0,
                    },
                    account_id: t.get("account_id").and_then(Item::as_str).map(str::to_owned),
                })
            })
            .collect();
    }
    s
}

/// 保存本机作为被控端的身份密钥
pub fn save_host_key(key: &[u8; 32]) -> Result<()> {
    let sealed = secret::seal_bytes(key, secret::Kind::HostKey)?;
    edit(|doc| {
        host_table(doc)?["key"] = toml_edit::value(sealed);
        Ok(())
    })
}

/// 保存配对状态：配对码和它有没有暂停（`[host]`），配对过的控制端（`[[paired]]`，整个换掉）
pub fn save_pairing_state(s: &PairingState) -> Result<()> {
    let sealed = secret::seal_bytes(s.code.as_bytes(), secret::Kind::Pairing)?;
    edit(|doc| {
        let t = host_table(doc)?;
        t["pairing"] = toml_edit::value(sealed);
        t["pairing_locked"] = toml_edit::value(s.locked);
        put_paired(doc, &s.paired);
        Ok(())
    })
}

fn put_paired(doc: &mut DocumentMut, list: &[Paired]) {
    let mut arr = toml_edit::ArrayOfTables::new();
    for p in list.iter().take(airhand_link::host::pairing::MAX_PAIRED) {
        let mut t = toml_edit::Table::new();
        t["key"] = toml_edit::value(&p.key);
        t["name"] = toml_edit::value(&p.name);
        if let Some(dt) = crate::devices::from_millis(p.since) {
            t["since"] = toml_edit::value(dt);
        }
        if let Some(account_id) = &p.account_id {
            t["account_id"] = toml_edit::value(account_id);
        }
        arr.push(t);
    }
    if let Some(first) = arr.get_mut(0) {
        first
            .decor_mut()
            .set_prefix(format!("\n{}", paired_comment()));
    }
    doc.remove("paired");
    if !arr.is_empty() {
        doc.insert("paired", Item::ArrayOfTables(arr));
    }
}

fn host_table(doc: &mut DocumentMut) -> Result<&mut toml_edit::Table> {
    let item = doc.entry("host").or_insert_with(|| {
        let mut t = toml_edit::Table::new();
        t.decor_mut().set_prefix(format!("\n{}", host_comment()));
        Item::Table(t)
    });
    item.as_table_mut()
        .ok_or_else(|| anyhow::anyhow!("`host` in config.toml must be a table"))
}

/// 控制台的身份（端到端握手里的静态密钥）：`[controller]` 里这个账户解得开的那一把。
///
/// Windows 上配置文件是所有账户共用的，每个账户一把，用各自的 DPAPI 加密（和我的设备里的控制码一样）。
/// 没有就生成一把，返回要保存的那一项（加密过的）：调用方自己写进去（[`save_controller_key`]），
/// Windows 安装版经命名管道交给服务里的被控端写
pub fn controller_identity() -> (Identity, Option<String>) {
    let doc = read_text().and_then(|t| t.parse::<DocumentMut>().ok());
    let found = doc.as_ref().and_then(|doc| {
        doc.get("controller")?
            .get("keys")?
            .as_array()?
            .iter()
            .filter_map(|v| v.as_str())
            .find_map(|s| secret::open_bytes(s, secret::Kind::ControllerKey).ok())
            .and_then(|b| <[u8; 32]>::try_from(b).ok())
    });
    if let Some(k) = found {
        return (Identity::from_private(k), None);
    }
    let id = Identity::generate();
    let sealed = match secret::seal_bytes(id.private(), secret::Kind::ControllerKey) {
        Ok(s) => Some(s),
        Err(e) => {
            warn!("can't encrypt the console's identity ({e:#}), it's only kept until restart");
            None
        }
    };
    (id, sealed)
}

/// `[controller]` 里最多这么多把（Windows 上每个账户一把）
const MAX_CONTROLLER_KEYS: usize = 32;

/// 记下控制台的身份（[`controller_identity`] 返回的那一项）。别的账户的原样保留
pub fn save_controller_key(sealed: &str) -> Result<()> {
    let sealed = sealed.trim();
    anyhow::ensure!(
        !sealed.is_empty() && sealed.len() <= 1024 && !sealed.contains(['\n', '\r']),
        "invalid controller key"
    );
    edit(|doc| {
        let item = doc.entry("controller").or_insert_with(|| {
            let mut t = toml_edit::Table::new();
            t.decor_mut()
                .set_prefix(format!("\n{}", controller_comment()));
            Item::Table(t)
        });
        let t = item
            .as_table_mut()
            .ok_or_else(|| anyhow::anyhow!("`controller` in config.toml must be a table"))?;
        let mut keys = t
            .get("keys")
            .and_then(Item::as_array)
            .cloned()
            .unwrap_or_default();
        if !keys.iter().any(|v| v.as_str() == Some(sealed)) {
            keys.push(sealed);
        }
        while keys.len() > MAX_CONTROLLER_KEYS {
            keys.remove(0);
        }
        t["keys"] = toml_edit::value(keys);
        Ok(())
    })
}

/// 写在 `[controller]` 前面的说明
fn controller_comment() -> String {
    tr!(
        "# 控制台的端到端加密身份（加密保存，Windows 上每个账户一把）。配对过的电脑靠它认出这个控制台；删掉了就要重新配对\n",
        "# The console's end-to-end encryption identity (stored encrypted, one per account on Windows). Paired computers recognize this console by it; delete it and you'll have to pair again\n"
    )
}

/// 加密保存的东西：取回控制码用的密钥、"我的设备"里的控制码、端到端加密的身份密钥和配对码。
///
/// Windows：config.toml 在安装目录里，本机所有账户都能读，所以用 DPAPI 加密（只有同一个账户能解开：
/// 被控端的密钥是 SYSTEM，设备的控制码是保存它的用户），配置文件被别人读到、拷走也没用。
/// macOS / Linux：文件只有本账户能读（600），不加密。
pub(crate) mod secret {
    use anyhow::{Result, bail};
    use base64::Engine;
    use base64::engine::general_purpose::STANDARD;

    #[cfg(windows)]
    const ENTROPY: &[u8] = b"airhand control code secret v1";
    #[cfg(windows)]
    const DEVICE_ENTROPY: &[u8] = b"airhand saved device code v1";

    /// 端到端加密用到的密文：各用各的 DPAPI 熵，不能互相冒充
    #[derive(Debug, Clone, Copy)]
    pub enum Kind {
        /// 本机作为被控端的身份密钥（Windows：SYSTEM 的 DPAPI）
        HostKey,
        /// 配对码（同上）
        Pairing,
        /// 控制台的身份密钥（Windows：用户的 DPAPI）
        ControllerKey,
        /// SSH 主机凭据（Windows：用户的 DPAPI）
        SshCredentials,
    }

    #[cfg(windows)]
    fn entropy(kind: Kind) -> &'static [u8] {
        match kind {
            Kind::HostKey => b"airhand host identity v1",
            Kind::Pairing => b"airhand pairing code v1",
            Kind::ControllerKey => b"airhand console identity v1",
            Kind::SshCredentials => b"airhand SSH credentials v1",
        }
    }

    /// 加密保存一段字节（Windows：DPAPI；macOS / Linux：文件只有本账户能读，只是 base64）
    pub fn seal_bytes(data: &[u8], kind: Kind) -> Result<String> {
        #[cfg(windows)]
        {
            Ok(STANDARD.encode(dpapi(data, entropy(kind), true)?))
        }
        #[cfg(not(windows))]
        {
            let _ = kind;
            Ok(STANDARD.encode(data))
        }
    }

    pub fn open_bytes(text: &str, kind: Kind) -> Result<Vec<u8>> {
        let raw = STANDARD.decode(text.trim())?;
        #[cfg(windows)]
        let raw = dpapi(&raw, entropy(kind), false)?;
        #[cfg(not(windows))]
        let _ = kind;
        Ok(raw)
    }

    pub fn seal(secret: &[u8; 16]) -> Result<String> {
        #[cfg(windows)]
        {
            Ok(STANDARD.encode(dpapi(secret, ENTROPY, true)?))
        }
        #[cfg(not(windows))]
        {
            Ok(STANDARD.encode(secret))
        }
    }

    pub fn open(text: &str) -> Result<[u8; 16]> {
        let raw = STANDARD.decode(text.trim())?;
        #[cfg(windows)]
        let raw = dpapi(&raw, ENTROPY, false)?;
        match <[u8; 16]>::try_from(raw.as_slice()) {
            Ok(s) => Ok(s),
            Err(_) => bail!("the secret has the wrong length"),
        }
    }

    /// "我的设备"里的控制码写进文件之前（macOS / Linux 原样）
    pub fn seal_device_code(code: &str) -> Result<String> {
        #[cfg(windows)]
        {
            Ok(STANDARD.encode(dpapi(code.as_bytes(), DEVICE_ENTROPY, true)?))
        }
        #[cfg(not(windows))]
        {
            Ok(code.to_string())
        }
    }

    /// 解开加密过的控制码（6 位数字的不用解，调用方直接用）。macOS / Linux 不加密，这里总是失败
    pub fn open_device_code(text: &str) -> Result<String> {
        #[cfg(windows)]
        {
            let raw = dpapi(&STANDARD.decode(text.trim())?, DEVICE_ENTROPY, false)?;
            Ok(String::from_utf8(raw)?)
        }
        #[cfg(not(windows))]
        {
            bail!("{text:?} isn't a control code")
        }
    }

    #[cfg(windows)]
    fn dpapi(data: &[u8], entropy: &[u8], protect: bool) -> Result<Vec<u8>> {
        use anyhow::Context;
        use windows::Win32::Foundation::{HLOCAL, LocalFree};
        use windows::Win32::Security::Cryptography::{
            CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
        };

        let input = CRYPT_INTEGER_BLOB {
            cbData: data.len() as u32,
            pbData: data.as_ptr() as *mut u8,
        };
        let entropy = CRYPT_INTEGER_BLOB {
            cbData: entropy.len() as u32,
            pbData: entropy.as_ptr() as *mut u8,
        };
        let mut out = CRYPT_INTEGER_BLOB::default();
        unsafe {
            if protect {
                CryptProtectData(
                    &input,
                    windows::core::w!("Airhand"),
                    Some(&entropy),
                    None,
                    None,
                    CRYPTPROTECT_UI_FORBIDDEN,
                    &mut out,
                )
                .context("CryptProtectData")?;
            } else {
                CryptUnprotectData(
                    &input,
                    None,
                    Some(&entropy),
                    None,
                    None,
                    CRYPTPROTECT_UI_FORBIDDEN,
                    &mut out,
                )
                .context("CryptUnprotectData (was config.toml copied from another computer?)")?;
            }
            let bytes = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
            LocalFree(Some(HLOCAL(out.pbData.cast())));
            Ok(bytes)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The file path is thread-local, but the recovery snapshot is process-wide.
    fn use_test_file(file: &Path) -> MutexGuard<'static, ()> {
        static FILE_TEST: Mutex<()> = Mutex::new(());
        let guard = FILE_TEST.lock().unwrap_or_else(|e| e.into_inner());
        *last() = None;
        TEST_PATH.with(|p| *p.borrow_mut() = Some(file.to_owned()));
        guard
    }

    /// 第一次连上服务器时记下的指纹：跟着服务器地址走，再记只改值，文件被删掉重新生成时接着用
    #[test]
    fn server_trust_roundtrip_and_survives_regeneration() {
        let mut doc: DocumentMut = template().parse().unwrap();
        put_trust(&mut doc, "relay.example.com:4433", &[0xab; 32]);
        let text = doc.to_string();
        assert!(text.contains(&trust_comment()));
        assert_eq!(
            saved_trust(&text, "relay.example.com:4433"),
            Some([0xab; 32])
        );
        assert_eq!(saved_trust(&text, "other:4433"), None);
        put_trust(&mut doc, "other:4433", &[1; 32]);
        let text = doc.to_string();
        assert_eq!(text.lines().filter(|l| *l == "[server_trust]").count(), 1);
        assert_eq!(text.matches(trust_comment().as_str()).count(), 1);
        assert_eq!(saved_trust(&text, "other:4433"), Some([1; 32]));
        let again = regenerate(Some(&text)).unwrap().to_string();
        assert_eq!(saved_trust(&again, "other:4433"), Some([1; 32]));
        assert!(parse(&again).is_ok());
    }

    #[test]
    fn fingerprint_check_matches_the_parser() {
        let hex = "ab".repeat(32);
        for s in [
            String::new(),
            hex.clone(),
            ["AB"; 32].join(":"),
            format!(" {hex}\n"),
            "ab".repeat(31),
            format!("sha256: {hex}"),
            "é".into(),
        ] {
            assert_eq!(
                super::fingerprint_is_valid(&s),
                airhand_link::net::parse_fingerprint(&s).is_ok(),
                "{s:?}"
            );
        }
    }

    /// 模板就是默认配置；保存控制码、开关自动启动之后能读回来，用户的修改和注释都还在
    #[test]
    fn template_and_edits_roundtrip() {
        let mut text = template();
        assert_eq!(parse(&text).unwrap(), Settings::default());

        // 用户改了服务器地址，加了自己的注释
        text = text.replacen(
            "# server = \"relay.example.com:4433\"",
            "# 我的服务器\nserver = \"relay.example.com:4433\"",
            1,
        );
        let edit = |text: &str, f: &dyn Fn(&mut DocumentMut) -> Result<()>| {
            let mut doc: DocumentMut = text.parse().unwrap();
            f(&mut doc).unwrap();
            doc.to_string()
        };
        let code = Reclaim {
            code: 123_456,
            secret: [7; 16],
        };
        text = edit(&text, &|doc| {
            let t = doc["code"].as_table_mut().unwrap();
            t["code"] = toml_edit::value(i64::from(code.code));
            t["secret"] = toml_edit::value(secret::seal(&code.secret)?);
            doc["autostart"] = toml_edit::value(false);
            Ok(())
        });
        let s = parse(&text).unwrap();
        if addresses_locked() {
            assert_eq!(s.server, DEFAULT_SERVER);
        } else {
            assert_eq!(s.server, "relay.example.com:4433");
        }
        assert_eq!(s.code(), Some(code));
        assert!(!s.autostart);
        assert!(text.contains("# 我的服务器"));

        // 放弃控制码：表还在（注释也在），只是没有内容
        text = edit(&text, &|doc| {
            let t = doc["code"].as_table_mut().unwrap();
            t.remove("code");
            t.remove("secret");
            Ok(())
        });
        assert_eq!(parse(&text).unwrap().code(), None);
        assert!(text.contains("[code]"));

        // 别的账户 / 别的电脑加密的密钥打不开：当作没有控制码
        let foreign = "[code]\ncode = 123456\nsecret = \"AAAA\"\n";
        assert_eq!(parse(foreign).unwrap().code(), None);
    }

    /// 远程控制结束后默认锁屏（模板里没有这一项）；在托盘菜单里关掉时记下，带一段说明，之后只改值；
    /// 文件被删掉重新生成时接着用
    #[test]
    fn lock_on_end_is_saved() {
        let tpl = template();
        assert!(!tpl.contains("lock_on_end"));
        assert!(parse(&tpl).unwrap().lock_on_end);

        let mut doc: DocumentMut = tpl.parse().unwrap();
        put_lock_on_end(&mut doc, false);
        let text = doc.to_string();
        let note = lock_on_end_note();
        let note = note.lines().next().unwrap();
        let at = |s: &str| text.find(s).unwrap_or_else(|| panic!("missing {s:?}"));
        assert!(at(note) < at("lock_on_end = false"));
        assert!(at("lock_on_end = false") < at("[code]"));
        assert!(!parse(&text).unwrap().lock_on_end);

        put_lock_on_end(&mut doc, true);
        let text = doc.to_string();
        assert_eq!(text.matches(note).count(), 1);
        assert_eq!(text.matches("lock_on_end = ").count(), 1);
        assert!(parse(&text).unwrap().lock_on_end);

        put_lock_on_end(&mut doc, false);
        let again = regenerate(Some(&doc.to_string())).unwrap().to_string();
        assert!(!parse(&again).unwrap().lock_on_end);
    }

    /// 不自动睡眠默认关（模板里没有这一项）；在菜单里打开时记下，带一段说明，之后只改值；
    /// 文件被删掉重新生成时接着用
    #[test]
    fn prevent_sleep_is_saved() {
        let tpl = template();
        assert!(!tpl.contains("prevent_sleep"));
        assert!(!parse(&tpl).unwrap().prevent_sleep);

        let mut doc: DocumentMut = tpl.parse().unwrap();
        put_prevent_sleep(&mut doc, true);
        let text = doc.to_string();
        let note = prevent_sleep_note();
        let note = note.lines().next().unwrap();
        let at = |s: &str| text.find(s).unwrap_or_else(|| panic!("missing {s:?}"));
        assert!(at(note) < at("prevent_sleep = true"));
        assert!(at("prevent_sleep = true") < at("[code]"));
        assert!(parse(&text).unwrap().prevent_sleep);

        put_prevent_sleep(&mut doc, false);
        let text = doc.to_string();
        assert_eq!(text.matches(note).count(), 1);
        assert_eq!(text.matches("prevent_sleep = ").count(), 1);
        assert!(!parse(&text).unwrap().prevent_sleep);

        put_prevent_sleep(&mut doc, true);
        let again = regenerate(Some(&doc.to_string())).unwrap().to_string();
        assert!(parse(&again).unwrap().prevent_sleep);
    }

    /// 远程控制时暂停隔空投送默认关（模板里没有这一项）；在菜单里打开时记下，带一段说明，之后只改值；
    /// 文件被删掉重新生成时接着用
    #[test]
    fn pause_awdl_is_saved() {
        let tpl = template();
        assert!(!tpl.contains("pause_awdl"));
        assert!(!parse(&tpl).unwrap().pause_awdl);

        let mut doc: DocumentMut = tpl.parse().unwrap();
        put_pause_awdl(&mut doc, true);
        let text = doc.to_string();
        let note = pause_awdl_note();
        let note = note.lines().next().unwrap();
        let at = |s: &str| text.find(s).unwrap_or_else(|| panic!("missing {s:?}"));
        assert!(at(note) < at("pause_awdl = true"));
        assert!(at("pause_awdl = true") < at("[code]"));
        assert!(parse(&text).unwrap().pause_awdl);

        put_pause_awdl(&mut doc, false);
        let text = doc.to_string();
        assert_eq!(text.matches(note).count(), 1);
        assert_eq!(text.matches("pause_awdl = ").count(), 1);
        assert!(!parse(&text).unwrap().pause_awdl);

        put_pause_awdl(&mut doc, true);
        let again = regenerate(Some(&doc.to_string())).unwrap().to_string();
        assert!(parse(&again).unwrap().pause_awdl);
    }

    /// 更新的设置默认是正式版、自动检查（模板里没有）；切换时记下，带说明，之后只改值；
    /// 文件被删掉重新生成时接着用；认不出来的通道当作正式版
    #[test]
    fn update_settings_are_saved() {
        use crate::update_channel::Channel;
        let tpl = template();
        assert!(!tpl.contains("update_channel") && !tpl.contains("check_updates"));
        let s = parse(&tpl).unwrap();
        assert_eq!((s.update_channel, s.check_updates), (Channel::Stable, true));

        let mut doc: DocumentMut = tpl.parse().unwrap();
        put_update_channel(&mut doc, Channel::Prerelease);
        put_check_updates(&mut doc, false);
        let text = doc.to_string();
        let at = |s: &str| text.find(s).unwrap_or_else(|| panic!("missing {s:?}"));
        assert!(
            at(update_channel_note().lines().next().unwrap())
                < at("update_channel = \"prerelease\"")
        );
        assert!(at("check_updates = false") < at("[code]"));
        let s = parse(&text).unwrap();
        assert_eq!(
            (s.update_channel, s.check_updates),
            (Channel::Prerelease, false)
        );

        put_update_channel(&mut doc, Channel::Stable);
        let text = doc.to_string();
        assert_eq!(text.matches("update_channel = ").count(), 1);
        assert_eq!(parse(&text).unwrap().update_channel, Channel::Stable);

        put_update_channel(&mut doc, Channel::Prerelease);
        let again = parse(&regenerate(Some(&doc.to_string())).unwrap().to_string()).unwrap();
        assert_eq!(
            (again.update_channel, again.check_updates),
            (Channel::Prerelease, false)
        );

        let odd = parse(&format!("update_channel = \"beta\"\n{tpl}")).unwrap();
        assert_eq!(odd.update_channel, Channel::Stable);
    }

    fn device(code: &str) -> crate::devices::Device {
        crate::devices::Device {
            code: code.into(),
            alias: None,
            name: format!("PC-{code}"),
            os: "macOS 15.3".into(),
            resume: None,
            last_used: 1_762_597_230_000,
            quality: None,
            mouse: None,
            swap_ctrl_command: false,
            host_key: None,
            server: None,
            group: None,
        }
    }

    /// 被控端的身份、配对码、配对过的控制端、控制台的身份：保存之后读得回来，文件被删掉重新生成时接着用
    #[test]
    fn security_state_roundtrip_and_survives_regeneration() {
        let mut doc: DocumentMut = template().parse().unwrap();
        let key = [9u8; 32];
        host_table(&mut doc).unwrap()["key"] =
            toml_edit::value(secret::seal_bytes(&key, secret::Kind::HostKey).unwrap());
        let t = host_table(&mut doc).unwrap();
        t["pairing"] =
            toml_edit::value(secret::seal_bytes(b"482913", secret::Kind::Pairing).unwrap());
        t["pairing_locked"] = toml_edit::value(true);
        let paired = vec![Paired {
            key: "cd".repeat(32),
            name: "DESIGN-PC".into(),
            since: 1_762_597_230_000,
            account_id: None,
        }];
        put_paired(&mut doc, &paired);
        let text = doc.to_string();
        assert!(text.contains(&host_comment()));
        assert!(text.contains(&paired_comment()));
        let s = host_security_in(&text.parse().unwrap());
        assert_eq!(s.key, Some(key));
        let state = PairingState {
            code: "482913".into(),
            locked: true,
            paired: paired.clone(),
        };
        assert_eq!(s.pairing, state);
        // 设置不受影响
        assert_eq!(parse(&text).unwrap(), Settings::default());
        // 文件被删掉之后重新生成：身份和配对都还在
        let again = regenerate(Some(&text)).unwrap();
        let s = host_security_in(&again);
        assert_eq!(s.key, Some(key));
        assert_eq!(s.pairing, state);

        // 一次保存整个配对状态：更换控制码之后没有配对过的了，[[paired]] 也没了，身份不动
        let mut doc = again;
        let next = PairingState {
            code: "731205".into(),
            locked: false,
            paired: Vec::new(),
        };
        let sealed = secret::seal_bytes(next.code.as_bytes(), secret::Kind::Pairing).unwrap();
        let t = host_table(&mut doc).unwrap();
        t["pairing"] = toml_edit::value(sealed);
        t["pairing_locked"] = toml_edit::value(next.locked);
        put_paired(&mut doc, &next.paired);
        let text = doc.to_string();
        assert!(!text.contains("[[paired]]"));
        let s = host_security_in(&text.parse().unwrap());
        assert_eq!((s.key, s.pairing), (Some(key), next));
    }

    /// 选过的界面语言：写在设置后面、带一段说明，再选只改值；文件被删掉重新生成时接着用；没写、写错了就跟随系统语言
    #[test]
    fn language_is_saved() {
        assert_eq!(parse("").unwrap().language, None);
        assert_eq!(parse("language = \"en\"").unwrap().language, Some(Lang::En));
        assert_eq!(
            parse("language = \" zh \"").unwrap().language,
            Some(Lang::Zh)
        );
        assert_eq!(parse("language = \"fr\"").unwrap().language, None);

        let tpl = template();
        let mut doc: DocumentMut = tpl.parse().unwrap();
        put_language(&mut doc, Lang::En);
        let text = doc.to_string();
        let note = language_note();
        let note = note.lines().next().unwrap();
        let at = |s: &str| text.find(s).unwrap_or_else(|| panic!("missing {s:?}"));
        assert!(
            text.starts_with(tpl.lines().next().unwrap()),
            "开头的说明不在第一行了"
        );
        assert!(at(note) < at("language = \"en\""));
        assert!(at("language = \"en\"") < at("[code]"));
        // Windows 的模板里有 autostart：排在它后面
        #[cfg(windows)]
        assert!(at("autostart = true") < at(note));
        for line in tpl.lines().filter(|l| !l.is_empty()) {
            assert!(text.contains(line), "少了 {line:?}");
        }
        assert_eq!(parse(&text).unwrap().language, Some(Lang::En));

        put_language(&mut doc, Lang::Zh);
        let text = doc.to_string();
        assert_eq!(text.matches(note).count(), 1);
        assert_eq!(text.matches("language = ").count(), 1);
        let s = parse(&text).unwrap();
        assert_eq!(s.language, Some(Lang::Zh));
        assert_eq!(
            s,
            Settings {
                language: Some(Lang::Zh),
                ..Settings::default()
            }
        );

        let again = regenerate(Some(&text)).unwrap().to_string();
        assert_eq!(parse(&again).unwrap().language, Some(Lang::Zh));
        assert_eq!(again.matches("language = ").count(), 1);
    }

    /// 我的设备写在 [code] 后面，带一段说明；再次保存时整个换掉，说明只有一份；删光了就没有 [[device]]
    #[test]
    fn devices_in_the_file() {
        let mut doc: DocumentMut = template().parse().unwrap();
        put_devices(&mut doc, &[device("482913"), device("731205")]);
        let text = doc.to_string();
        assert_eq!(text.matches("[[device]]").count(), 2);
        assert!(text.find("[code]").unwrap() < text.find("[[device]]").unwrap());
        let comment = devices_comment();
        let first_line = comment.lines().next().unwrap();
        assert!(text.contains(first_line));
        let reread: DocumentMut = text.parse().unwrap();
        assert_eq!(
            crate::devices::entries(&reread),
            vec![device("482913"), device("731205")]
        );
        // 设置不受影响
        assert_eq!(parse(&text).unwrap(), Settings::default());

        let mut doc = reread;
        put_devices(&mut doc, &[device("731205")]);
        let text = doc.to_string();
        assert_eq!(text.matches("[[device]]").count(), 1);
        assert_eq!(text.matches(first_line).count(), 1);

        let mut doc: DocumentMut = text.parse().unwrap();
        put_devices(&mut doc, &[]);
        assert!(!doc.to_string().contains("[[device]]"));
        assert!(doc.to_string().contains("[code]"));
    }

    /// 文件被删掉后重新生成：服务器等设置回到默认，控制码、开机自动启动、我的设备接着用
    #[test]
    fn regenerate_keeps_state() {
        let mut doc: DocumentMut = template().parse().unwrap();
        doc["server"] = toml_edit::value("relay.example.com:4433");
        doc["autostart"] = toml_edit::value(false);
        let code = Reclaim {
            code: 654_321,
            secret: [9; 16],
        };
        let t = doc["code"].as_table_mut().unwrap();
        t["code"] = toml_edit::value(i64::from(code.code));
        t["secret"] = toml_edit::value(secret::seal(&code.secret).unwrap());
        put_devices(&mut doc, &[device("482913")]);
        let before = doc.to_string();

        let after = regenerate(Some(&before)).unwrap().to_string();
        let s = parse(&after).unwrap();
        assert_eq!(s.server, DEFAULT_SERVER);
        assert_eq!(s.code(), Some(code));
        // 开机自动启动（Windows）、登录时自动启动的记录（macOS）接着用；Linux 没有这一项，是默认值
        assert_eq!(s.autostart, cfg!(target_os = "linux"));
        assert_eq!(
            crate::devices::entries(&after.parse().unwrap()),
            vec![device("482913")]
        );
        // 模板的注释都还在，而且在原来的位置
        let tpl = template();
        let secret_note = tpl.lines().find(|l| l.starts_with("# secret")).unwrap();
        assert!(after.lines().next().unwrap().starts_with("# Airhand"));
        assert!(after.find(secret_note).unwrap() < after.find("[code]").unwrap());

        // 之前的文件是手写的、没有注释：生成的文件照样有说明
        let bare = format!(
            "[code]\ncode = 654321\nsecret = \"{}\"\n",
            secret::seal(&code.secret).unwrap()
        );
        let after = regenerate(Some(&bare)).unwrap().to_string();
        assert!(after.contains(secret_note));
        assert_eq!(parse(&after).unwrap().code(), Some(code));

        // 不知道之前的内容（或者之前的内容坏了）：就是默认配置
        assert_eq!(regenerate(None).unwrap().to_string(), template());
        assert_eq!(regenerate(Some("[code")).unwrap().to_string(), template());
    }

    /// macOS / Linux 的模板里没有 autostart（macOS 上有没有它表示是否已经按默认打开过登录时自动启动）。
    /// 加上时带一段说明，排在文件开头的说明后面、[code] 的说明前面；之后只改值
    #[test]
    #[cfg(not(windows))]
    fn autostart_goes_after_the_header() {
        let tpl = template();
        let mut doc: DocumentMut = tpl.parse().unwrap();
        assert!(!doc.contains_key("autostart"));
        put_autostart(&mut doc, true);
        let text = doc.to_string();
        println!("{text}");
        let note = autostart_note();
        let note = note.lines().next().unwrap();
        let first_line = tpl.lines().next().unwrap();
        let fp_line = tpl.lines().find(|l| l.starts_with("# server_fp")).unwrap();
        let code_note = tpl
            .lines()
            .rev()
            .skip_while(|l| !l.starts_with("[code]"))
            .skip(1)
            .take_while(|l| l.starts_with('#'))
            .last()
            .unwrap();
        let at = |s: &str| text.find(s).unwrap_or_else(|| panic!("missing {s:?}"));
        assert!(text.starts_with(first_line), "开头的说明不在第一行了");
        assert!(at(fp_line) < at(note));
        assert!(at(note) < at("autostart = true"));
        assert!(at("autostart = true") < at(code_note));
        assert!(at(code_note) < at("[code]"));
        // 空行隔开，不和前后的说明挤在一起
        assert!(text.contains(&format!("\n\n{note}")));
        assert!(text.contains(&format!("autostart = true\n\n{code_note}")));
        // 模板里原有的说明一行都不少
        for line in tpl.lines().filter(|l| !l.is_empty()) {
            assert!(text.contains(line), "少了 {line:?}");
        }
        assert!(parse(&text).unwrap().autostart);

        // 再改只改值，说明只有一份
        put_autostart(&mut doc, false);
        let text = doc.to_string();
        assert_eq!(text.matches(note).count(), 1);
        assert!(!parse(&text).unwrap().autostart);

        // 用户自己写了 server：加在它后面，开头的说明不动
        let mine = tpl.replacen(
            "# server = \"relay.example.com:4433\"",
            "server = \"relay.example.com:4433\"",
            1,
        );
        let mut doc: DocumentMut = mine.parse().unwrap();
        put_autostart(&mut doc, true);
        let text = doc.to_string();
        assert!(text.starts_with(first_line));
        assert!(text.find("server = ").unwrap() < text.find("autostart = true").unwrap());
        let s = parse(&text).unwrap();
        assert!(s.autostart);
        assert_eq!(s.server, "relay.example.com:4433");
    }

    /// 真正的文件：
    /// * 没有时按默认配置生成（macOS / Linux：目录 700、文件 600），保存的控制码和设备读得回来；
    /// * 运行中文件、或者整个目录被删掉，很快就按默认配置重新生成，控制码和设备还在，删之前手动改过的也在
    #[test]
    fn file_lifecycle() {
        use std::time::Instant;
        let root = std::env::temp_dir().join(format!(
            "airhand-config-test-{:016x}",
            rand::random::<u64>()
        ));
        let dir = root.join("airhand");
        let file = dir.join(FILE_NAME);
        let _guard = use_test_file(&file);
        let wait_for = |what: &str, ok: &dyn Fn() -> bool| {
            let deadline = Instant::now() + Duration::from_secs(5);
            while !ok() {
                assert!(Instant::now() < deadline, "timed out waiting for {what}");
                std::thread::sleep(Duration::from_millis(10));
            }
        };
        #[cfg(unix)]
        let mode = |p: &Path| {
            use std::os::unix::fs::PermissionsExt;
            std::fs::metadata(p).unwrap().permissions().mode() & 0o777
        };

        // 第一次运行：目录和文件都没有
        ensure_file().unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), template());
        #[cfg(unix)]
        {
            assert_eq!(mode(&file), 0o600);
            assert_eq!(mode(&dir), 0o700);
        }

        let code = Reclaim {
            code: 654_321,
            secret: [3; 16],
        };
        save_code(Some(code)).unwrap();
        let mut d = device("482913");
        save_devices(&crate::devices::for_file(vec![d.clone()]).unwrap()).unwrap();
        assert_eq!(crate::devices::load(), vec![d.clone()]);
        assert_eq!(parse(&read_text().unwrap()).unwrap().code(), Some(code));
        // Windows：文件里没有明文的控制码
        #[cfg(windows)]
        assert!(!read_text().unwrap().contains("code = \"482913\""));
        #[cfg(not(windows))]
        assert!(read_text().unwrap().contains("code = \"482913\""));

        keep_file();
        std::fs::remove_file(&file).unwrap();
        wait_for("the file to be recreated", &|| file.exists());
        let text = read_text().unwrap();
        assert!(text.starts_with("# Airhand"));
        assert_eq!(parse(&text).unwrap().code(), Some(code));
        assert_eq!(crate::devices::load(), vec![d.clone()]);

        // 手动给设备起了个名字，然后整个目录被删掉
        let edited = text.replace(
            "name = \"PC-482913\"",
            "name = \"PC-482913\"\nalias = \"书房\"",
        );
        assert_ne!(edited, text);
        std::fs::write(&file, edited).unwrap();
        d.alias = Some("书房".into());
        wait_for("the edit to be noticed", &|| {
            last().as_deref().is_some_and(|t| t.contains("书房"))
        });
        std::fs::remove_dir_all(&dir).unwrap();
        wait_for("the directory to be recreated", &|| file.exists());
        assert_eq!(crate::devices::load(), vec![d]);
        assert_eq!(parse(&read_text().unwrap()).unwrap().code(), Some(code));
        #[cfg(unix)]
        {
            assert_eq!(mode(&file), 0o600);
            assert_eq!(mode(&dir), 0o700);
        }

        STOP_KEEPING.store(true, std::sync::atomic::Ordering::Relaxed);
        std::thread::sleep(KEEP_CHECK * 4);
        TEST_PATH.with(|p| *p.borrow_mut() = None);
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// macOS 的配置目录以 bundle ID 命名，要和 tauri.conf.json 一致
    #[test]
    fn bundle_id_matches_tauri_conf() {
        let conf = include_str!("../tauri.conf.json");
        assert!(conf.contains(&format!("\"identifier\": \"{BUNDLE_ID}\"")));
    }

    #[test]
    fn save_server_validates_and_persists() {
        assert!(airhand_link::invite::normalize_addr("").is_err());
        assert!(airhand_link::invite::normalize_addr("example.com").is_err());
        assert!(airhand_link::invite::normalize_addr("example.com:0").is_err());
        assert!(airhand_link::invite::normalize_addr("example.com:70000").is_err());
        assert!(airhand_link::invite::normalize_addr("has space:4433").is_err());
        assert_eq!(
            airhand_link::invite::normalize_addr(" 203.0.113.10:4433 ").unwrap(),
            "203.0.113.10:4433"
        );
        assert_eq!(airhand_link::invite::normalize_addr("[::1]:4433").unwrap(), "[::1]:4433");

        let root = std::env::temp_dir().join(format!("airhand-srv-{}", rand::random::<u64>()));
        let file = root.join(FILE_NAME);
        let _guard = use_test_file(&file);
        let fp = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        assert!(save_server("203.0.113.10:4433", "not-a-fp").is_err());
        if addresses_locked() {
            assert!(save_server("203.0.113.10:4433", fp).is_err());
            assert_eq!(server_config(), (DEFAULT_SERVER.into(), DEFAULT_SERVER_FP.into()));
        } else {
            save_server("203.0.113.10:4433", fp).unwrap();
            let text = read_text().unwrap();
            let parsed = parse(&text).unwrap();
            assert_eq!(parsed.server, "203.0.113.10:4433");
            assert_eq!(parsed.server_fp, fp);
            assert_eq!(server_config(), ("203.0.113.10:4433".into(), fp.into()));
            // 换服务器且清空指纹时，旧的 [server_trust] 不会残留
            save_server("relay.example.com:4433", "").unwrap();
            let text2 = read_text().unwrap();
            let parsed2 = parse(&text2).unwrap();
            assert_eq!(parsed2.server, "relay.example.com:4433");
            assert_eq!(parsed2.server_fp, "");
        }
        TEST_PATH.with(|p| *p.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// 默认模板（注释掉 `server`、没有 `[[servers]]`）下，重启/升级后必须仍能通过 `code_for_server` 取回固定控制码，绝不轮换
    #[test]
    fn code_for_server_reclaims_from_default_template() {
        let root = std::env::temp_dir().join(format!("airhand-code-{}", rand::random::<u64>()));
        let file = root.join(FILE_NAME);
        let _guard = use_test_file(&file);
        ensure_file().unwrap();

        let (active_srv, _) = server_config();
        let target = if active_srv.is_empty() {
            "relay.example.com:4433".to_string()
        } else {
            active_srv.clone()
        };
        let reclaim = Reclaim {
            code: 632_971,
            secret: [7; 16],
        };
        save_code_for_server(&target, Some(reclaim)).unwrap();
        assert_eq!(code_for_server(&target), Some(reclaim));
        // 换到另一个服务器地址时绝不串码
        assert_eq!(code_for_server("other.example.com:4433"), None);

        // 模拟旧版 config.toml（只有 [code] code/secret，没有 [code].server 也没有顶层 server）
        let legacy_doc = format!(
            "{}\ncode = {}\nsecret = {:?}\n",
            template(),
            reclaim.code,
            secret::seal(&reclaim.secret).unwrap()
        );
        std::fs::write(&file, legacy_doc).unwrap();
        if !active_srv.is_empty() {
            assert_eq!(code_for_server(&active_srv), Some(reclaim));
        }

        TEST_PATH.with(|p| *p.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(&root);
    }
}
