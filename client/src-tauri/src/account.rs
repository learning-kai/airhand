//! 受邀用户账号认证、白名单校验与跨端扫码登录客户端（对接自建 `airhand-auth` 服务）。
//!
//! * 仅当 `config::auth_required()` 为 true（私有定制版内置 `EDITION_AUTH_URL`）时启用；
//! * 本地会话令牌保存在当前用户配置目录 `airhand/account.json`（Windows 上经 DPAPI 加密，Unix 上 0600 权限）；
//! * 所有 HTTP 请求均先走直连（绕过 Clash/Mihomo 代理），传输层失败时自动回退系统代理，且均带严格超时，绝不卡死界面；
//! * 支持手机号验证码登录/注册（可同步设密码）、密码登录、短信重置密码、登录后改密码、Android 扫码授权 Windows 登录。

use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use airhand_link::account_pairing::{self, AccountLease};
use anyhow::{Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const DIRECT_TIMEOUT: Duration = Duration::from_secs(9);
const FALLBACK_TIMEOUT: Duration = Duration::from_secs(8);
const OFFLINE_GRACE_MS: i64 = 7 * 24 * 60 * 60 * 1000;

struct PendingQr {
    id: String,
    secret: String,
    deadline: std::time::Instant,
}

#[derive(Default)]
struct LoginState {
    generation: u64,
    qr: Option<PendingQr>,
}

impl LoginState {
    fn reset(&mut self) -> u64 {
        self.qr = None;
        self.generation = self.generation.wrapping_add(1);
        self.generation
    }

    fn active_qr(&self, id: &str) -> Result<&PendingQr> {
        self.qr
            .as_ref()
            .filter(|qr| qr.id == id && qr.deadline > std::time::Instant::now())
            .ok_or_else(|| anyhow!("AUTH:qr_expired"))
    }
}

static SESSION_LOCK: Mutex<LoginState> = Mutex::new(LoginState {
    generation: 0,
    qr: None,
});

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[derive(Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct AccountSession {
    #[serde(default)]
    pub access_token: String,
    #[serde(default)]
    pub user_id: String,
    #[serde(default)]
    pub phone: String,
    #[serde(default)]
    pub password_set: bool,
    #[serde(default)]
    pub verified_at: i64,
    #[serde(default)]
    pub expires_at: i64,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredAccountSession {
    #[serde(flatten)]
    session: AccountSession,
    #[serde(default)]
    token_sealed: Option<String>,
    #[serde(default)]
    token_key: Option<String>,
}

impl StoredAccountSession {
    fn encode(session: &AccountSession) -> Result<Self> {
        let mut disk = session.clone();
        // Device-code sealing is DPAPI on Windows. On Unix that helper is a
        // passthrough, so preserve the token in the owner-only session file.
        let token_sealed = if cfg!(windows) && !disk.access_token.is_empty() {
            Some(crate::config::secret::seal_device_code(&disk.access_token)?)
        } else {
            None
        };
        #[cfg(any(target_os = "macos", target_os = "ios"))]
        let token_key = (!disk.access_token.is_empty()).then(|| session_key(&disk.user_id));
        #[cfg(not(any(target_os = "macos", target_os = "ios")))]
        let token_key = None;
        if token_sealed.is_some() || token_key.is_some() {
            disk.access_token.clear();
        }
        Ok(Self {
            session: disk,
            token_sealed,
            token_key,
        })
    }

    fn decode(mut self) -> AccountSession {
        if let Some(sealed) = self.token_sealed.as_deref() {
            #[cfg(windows)]
            {
                self.session.access_token =
                    crate::config::secret::open_device_code(sealed).unwrap_or_default();
            }
            // Older Apple builds placed the passthrough token in tokenSealed.
            #[cfg(not(windows))]
            if self.session.access_token.is_empty() {
                self.session.access_token = sealed.to_string();
            }
        }
        self.session
    }
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
fn token_key(token: &str) -> String {
    sha256_hex(token.as_bytes())
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
fn session_key(user_id: &str) -> String {
    sha256_hex(format!("airhand-account:{user_id}").as_bytes())
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
fn sha256_hex(value: &[u8]) -> String {
    Sha256::digest(value)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
fn read_keychain_token_for(account: &str) -> Result<Option<String>> {
    #[cfg(target_os = "macos")]
    use security_framework::passwords::get_generic_password;
    #[cfg(target_os = "ios")]
    use security_framework::passwords::{PasswordOptions, generic_password};
    const SERVICE: &str = "app.airhand.client.account";
    const ITEM_NOT_FOUND: i32 = -25300;
    #[cfg(target_os = "ios")]
    let result = {
        let mut options = PasswordOptions::new_generic_password(SERVICE, account);
        options.use_protected_keychain();
        generic_password(options)
    };
    #[cfg(target_os = "macos")]
    let result = get_generic_password(SERVICE, account);
    match result {
        Ok(bytes) => Ok(Some(String::from_utf8(bytes)?)),
        Err(error) if error.code() == ITEM_NOT_FOUND => Ok(None),
        Err(error) => Err(error.into()),
    }
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
fn write_keychain_token_for(account: &str, token: &str) -> Result<()> {
    #[cfg(target_os = "ios")]
    {
        use security_framework::passwords::{PasswordOptions, set_generic_password_options};
        let mut options =
            PasswordOptions::new_generic_password("app.airhand.client.account", account);
        options.use_protected_keychain();
        set_generic_password_options(token.as_bytes(), options)?;
    }
    #[cfg(target_os = "macos")]
    {
        use security_framework::passwords::set_generic_password;
        set_generic_password("app.airhand.client.account", account, token.as_bytes())?;
    }
    Ok(())
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
fn delete_keychain_token_for(account: &str) -> Result<()> {
    #[cfg(target_os = "macos")]
    use security_framework::passwords::delete_generic_password;
    #[cfg(target_os = "ios")]
    use security_framework::passwords::{PasswordOptions, delete_generic_password_options};
    const ITEM_NOT_FOUND: i32 = -25300;
    #[cfg(target_os = "ios")]
    let result = {
        let mut options =
            PasswordOptions::new_generic_password("app.airhand.client.account", account);
        options.use_protected_keychain();
        delete_generic_password_options(options)
    };
    #[cfg(target_os = "macos")]
    let result = delete_generic_password("app.airhand.client.account", account);
    match result {
        Ok(_) => Ok(()),
        Err(error) if error.code() == ITEM_NOT_FOUND => Ok(()),
        Err(error) => Err(error.into()),
    }
}

/// 暴露给前端渲染的账号状态（绝不向 WebView 暴露明文 JWT token）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AccountState {
    pub enabled: bool,
    pub logged_in: bool,
    pub offline_grace: bool,
    pub user_id: String,
    pub phone: String,
    pub password_set: bool,
    #[serde(default)]
    pub notice: Option<String>,
    #[serde(default)]
    pub saved_accounts: Vec<SavedAccount>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SavedAccount {
    pub user_id: String,
    pub phone: String,
    pub active: bool,
}

impl AccountState {
    pub fn disabled() -> Self {
        Self {
            enabled: false,
            logged_in: true,
            offline_grace: false,
            user_id: String::new(),
            phone: String::new(),
            password_set: false,
            notice: None,
            saved_accounts: Vec::new(),
        }
    }

    pub fn logged_out(notice: Option<String>) -> Self {
        Self {
            enabled: crate::config::auth_required(),
            logged_in: false,
            offline_grace: false,
            user_id: String::new(),
            phone: String::new(),
            password_set: false,
            notice,
            saved_accounts: saved_accounts(None),
        }
    }

    fn from_session(s: &AccountSession, offline_grace: bool) -> Self {
        Self {
            enabled: crate::config::auth_required(),
            logged_in: true,
            offline_grace,
            user_id: s.user_id.clone(),
            phone: s.phone.clone(),
            password_set: s.password_set,
            notice: None,
            saved_accounts: saved_accounts(Some(&s.user_id)),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SmsSendResult {
    pub ok: bool,
    pub phone: String,
    pub expires_in: u64,
    #[serde(default)]
    pub retry_after: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptchaChallenge {
    pub challenge_id: String,
    pub width: u32,
    pub height: u32,
    pub piece_size: u32,
    pub y: u32,
    pub bg_png: String,
    pub piece_png: String,
    pub expires_in: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptchaVerifyResult {
    pub ok: bool,
    pub captcha_token: String,
    pub expires_in: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QrCreateResult {
    pub qr_id: String,
    pub qr_payload: String,
    pub expires_in: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QrPollResult {
    pub status: String, // "pending" | "scanned" | "approved" | "rejected" | "expired"
    #[serde(default)]
    pub phone_masked: Option<String>,
    #[serde(default)]
    pub expires_in: Option<u64>,
    #[serde(default)]
    pub account: Option<AccountState>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QrScanResult {
    pub qr_id: String,
    pub device_name: String,
    pub platform: String,
    pub phone: String,
    pub expires_in: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoggedInSession {
    pub id: String,
    pub device_name: String,
    pub platform: String,
    pub ip: String,
    pub created_at: i64,
    pub last_seen_at: i64,
    pub expires_at: i64,
    pub is_current: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionListResult {
    pub current_session_id: Option<String>,
    pub sessions: Vec<LoggedInSession>,
}

fn current_platform_str() -> &'static str {
    std::env::consts::OS
}

fn current_device_name() -> String {
    let name = crate::sysinfo::host_identity().0;
    let trimmed = name.trim();
    if trimmed.is_empty() {
        current_platform_str().to_string()
    } else {
        trimmed.to_string()
    }
}

fn session_path() -> Option<PathBuf> {
    #[cfg(target_os = "ios")]
    let dir = std::env::var_os("HOME")
        .map(PathBuf::from)?
        .join("Library")
        .join("Application Support")
        .join("app.airhand.client");
    #[cfg(not(target_os = "ios"))]
    let dir = dirs::config_dir()?;
    #[cfg(target_os = "ios")]
    return Some(dir.join("account.json"));
    #[cfg(not(target_os = "ios"))]
    Some(dir.join("airhand").join("account.json"))
}

pub fn load_session() -> Option<AccountSession> {
    let _g = SESSION_LOCK.lock().unwrap();
    read_session()
}

fn valid_token(token: &str) -> bool {
    !token.is_empty() && token.len() <= 8192 && token.bytes().all(|b| b.is_ascii_graphic())
}

fn saved_session_path(user_id: &str) -> Option<PathBuf> {
    if user_id.is_empty() {
        return None;
    }
    let parent = session_path()?.parent()?.join("accounts");
    let key = Sha256::digest(user_id.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    Some(parent.join(format!("{key}.json")))
}

fn saved_accounts(active_user_id: Option<&str>) -> Vec<SavedAccount> {
    let mut sessions = Vec::new();
    if let Some(session) = read_session()
        && valid_token(&session.access_token)
        && !session.user_id.is_empty()
        && session.expires_at > now_ms()
    {
        sessions.push(session);
    }
    if let Some(directory) = session_path().and_then(|path| path.parent().map(|p| p.join("accounts")))
        && let Ok(entries) = std::fs::read_dir(directory)
    {
        for entry in entries.flatten() {
            if !entry.file_type().is_ok_and(|kind| kind.is_file())
                || entry.path().extension().is_none_or(|extension| extension != "json")
            {
                continue;
            }
            if let Some(session) = read_session_file(&entry.path())
                && !sessions.iter().any(|existing| existing.user_id == session.user_id)
            {
                sessions.push(session);
            }
        }
    }
    let mut accounts = sessions
        .into_iter()
        .filter(|session| !session.user_id.is_empty() && session.expires_at > now_ms())
        .map(|session| SavedAccount {
            active: active_user_id == Some(session.user_id.as_str()),
            user_id: session.user_id,
            phone: session.phone,
        })
        .collect::<Vec<_>>();
    accounts.sort_by(|left, right| {
        right
            .active
            .cmp(&left.active)
            .then_with(|| left.phone.to_lowercase().cmp(&right.phone.to_lowercase()))
    });
    accounts
}

// Call only with SESSION_LOCK held. Verification performs network I/O outside the lock.
fn read_session() -> Option<AccountSession> {
    let path = session_path()?;
    read_session_file(&path)
}

fn read_session_file(path: &std::path::Path) -> Option<AccountSession> {
    let raw = std::fs::read_to_string(path).ok()?;
    let stored: StoredAccountSession = serde_json::from_str(&raw).ok()?;
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    let session = {
        if let Some(expected_key) = stored.token_key.as_deref() {
            let token = read_keychain_token_for(expected_key).ok().flatten()?;
            let stable_key = session_key(&stored.session.user_id);
            if token_key(&token) != expected_key && stable_key != expected_key {
                return None;
            }
            let mut session = stored.session;
            session.access_token = token;
            if expected_key != stable_key {
                write_session_file(path, &session).ok()?;
                if !keychain_token_referenced(expected_key, path) {
                    let _ = delete_keychain_token_for(expected_key);
                }
            }
            session
        } else {
            // Migrate legacy plaintext and passthrough-token files to Keychain.
            let session = stored.decode();
            if !valid_token(&session.access_token) {
                return None;
            }
            write_session_file(path, &session).ok()?;
            session
        }
    };
    #[cfg(not(any(target_os = "macos", target_os = "ios")))]
    let session = stored.decode();
    if !valid_token(&session.access_token) {
        return None;
    }
    if session.expires_at <= now_ms() {
        return None;
    }
    Some(session)
}

fn write_session(session: &AccountSession) -> Result<()> {
    let active_path = session_path().ok_or_else(|| anyhow!("AUTH:storage_error:path"))?;
    if let Some(previous) = read_session_file(&active_path)
        && previous.user_id != session.user_id
    {
        if let Some(path) = saved_session_path(&previous.user_id) {
            write_session_file(&path, &previous)?;
        }
    }
    if let Some(path) = saved_session_path(&session.user_id) {
        write_session_file(&path, session)?;
    }
    write_session_file(&active_path, session)
}

// Only the authenticated /v1/me response can install a lease. Keep it out
// of AccountSession, saved accounts and the WebView's AccountState.
fn save_verified_session(
    session: &AccountSession,
    response: &Value,
    server_now_ms: Option<i64>,
) -> Result<()> {
    write_session(session)?;
    let lease = response
        .get("pairing_lease")
        .and_then(|value| serde_json::from_value::<AccountLease>(value.clone()).ok())
        .map(|lease| {
            let anchored = match server_now_ms {
                Some(srv_ms) => lease.anchor_server_clock(srv_ms),
                None => lease,
            };
            anchored.limit_to(session.expires_at)
        });
    #[cfg(target_os = "ios")]
    crate::ios::update_broadcast_lease(lease.as_ref());
    account_pairing::set_active(lease);
    Ok(())
}

fn save_new_login(session: &AccountSession) -> Result<()> {
    #[cfg(target_os = "ios")]
    crate::ios::update_broadcast_lease(None);
    account_pairing::set_active(None);
    write_session(session)?;
    crate::ACCOUNT_VERIFY_NOW.notify_one();
    Ok(())
}

fn write_session_file(path: &std::path::Path, session: &AccountSession) -> Result<()> {
    let stored =
        StoredAccountSession::encode(session).map_err(|_| anyhow!("AUTH:storage_error:encode"))?;
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    let (new_key, previous_key) = {
        let new_key = session_key(&session.user_id);
        let previous_key = std::fs::read_to_string(path)
            .ok()
            .and_then(|raw| serde_json::from_str::<StoredAccountSession>(&raw).ok())
            .and_then(|stored| stored.token_key);
        write_keychain_token_for(&new_key, &session.access_token)
            .map_err(|_| anyhow!("AUTH:storage_error:keychain_write"))?;
        (new_key, previous_key)
    };
    let result = write_stored_session(path, &stored)
        .map_err(|_| anyhow!("AUTH:storage_error:session_file"));
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    {
        if result.is_ok() {
            if let Some(previous_key) = previous_key.filter(|key| key != &new_key)
                && !keychain_token_referenced(&previous_key, path)
            {
                delete_keychain_token_for(&previous_key)
                    .map_err(|_| anyhow!("AUTH:storage_error:keychain_cleanup"))?;
            }
        } else if previous_key.as_deref() != Some(new_key.as_str()) {
            let _ = delete_keychain_token_for(&new_key);
        }
    }
    result
}

fn write_stored_session(path: &std::path::Path, stored: &StoredAccountSession) -> Result<()> {
    use std::io::Write;

    let parent = path
        .parent()
        .ok_or_else(|| anyhow!("invalid session path"))?;
    std::fs::create_dir_all(parent)?;
    // Create the file private from the first byte. A failed replace leaves the old file intact.
    let mut staged = tempfile::NamedTempFile::new_in(parent)?;
    serde_json::to_writer_pretty(&mut staged, stored)?;
    staged.flush()?;
    let temporary = staged.into_temp_path();
    replace_session_file(&temporary, path)?;
    Ok(())
}

fn replace_session_file(temporary: &std::path::Path, destination: &std::path::Path) -> Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows::Win32::Storage::FileSystem::{
            MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
        };
        use windows::core::PCWSTR;

        let from: Vec<u16> = temporary.as_os_str().encode_wide().chain(Some(0)).collect();
        let to: Vec<u16> = destination
            .as_os_str()
            .encode_wide()
            .chain(Some(0))
            .collect();
        unsafe {
            MoveFileExW(
                PCWSTR(from.as_ptr()),
                PCWSTR(to.as_ptr()),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
        }
        .map_err(|error| anyhow!("session file replacement failed: {error}"))?;
        return Ok(());
    }

    #[cfg(not(windows))]
    std::fs::rename(temporary, destination)
        .map_err(|error| anyhow!("session file replacement failed: {error}"))
}

fn remove_session() {
    #[cfg(target_os = "ios")]
    crate::ios::update_broadcast_lease(None);
    account_pairing::set_active(None);
    let active_user_id = active_session_user_id_from_disk();
    let removed_active = match session_path() {
        Some(path) => match std::fs::remove_file(&path) {
            Ok(()) => true,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => true,
            Err(_) => false,
        },
        None => true,
    };
    if removed_active && let Some(user_id) = active_user_id {
        if let Some(path) = saved_session_path(&user_id) {
            remove_session_file(&path);
        }
    }
}

fn active_session_user_id_from_disk() -> Option<String> {
    let raw = std::fs::read_to_string(session_path()?).ok()?;
    let stored: StoredAccountSession = serde_json::from_str(&raw).ok()?;
    (!stored.session.user_id.is_empty()).then_some(stored.session.user_id)
}

fn remove_session_file(path: &std::path::Path) {
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    let keychain_key = std::fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str::<StoredAccountSession>(&raw).ok())
        .and_then(|stored| stored.token_key);
    let removed = match std::fs::remove_file(path) {
        Ok(()) => true,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => true,
        Err(_) => false,
    };
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    if removed
        && let Some(key) = keychain_key
        && !keychain_token_referenced(&key, path)
    {
        let _ = delete_keychain_token_for(&key);
    }
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
fn keychain_token_referenced(key: &str, excluded_path: &std::path::Path) -> bool {
    let mut paths = Vec::new();
    if let Some(active) = session_path() {
        paths.push(active);
    }
    if let Some(accounts) = session_path().and_then(|path| path.parent().map(|p| p.join("accounts")))
        && let Ok(entries) = std::fs::read_dir(accounts)
    {
        paths.extend(entries.flatten().map(|entry| entry.path()));
    }
    paths.into_iter().any(|path| {
        path != excluded_path
            && std::fs::read_to_string(path)
                .ok()
                .and_then(|raw| serde_json::from_str::<StoredAccountSession>(&raw).ok())
                .and_then(|stored| stored.token_key)
                .is_some_and(|stored_key| stored_key == key)
    })
}

pub fn clear_if_current(token: &str) {
    let _g = SESSION_LOCK.lock().unwrap();
    if read_session().is_some_and(|s| s.access_token == token) {
        remove_session();
    }
}

pub fn current_session() -> Option<AccountSession> {
    load_session().filter(|s| offline_valid(s, now_ms()))
}

pub fn current_token() -> Option<String> {
    current_session().map(|s| s.access_token)
}

#[cfg(target_os = "ios")]
pub fn broadcast_expiry() -> Option<f64> {
    if !crate::config::auth_required() {
        return Some(f64::MAX);
    }
    let session = current_session()?;
    let deadline = session.expires_at.min(session.verified_at.saturating_add(OFFLINE_GRACE_MS));
    Some(deadline as f64 / 1000.0)
}

pub fn is_authenticated_local() -> bool {
    if !crate::config::auth_required() {
        return true;
    }
    current_session().is_some()
}

pub fn load_state() -> AccountState {
    if !crate::config::auth_required() {
        return AccountState::disabled();
    }
    match load_session().filter(|s| offline_valid(s, now_ms())) {
        Some(s) => AccountState::from_session(&s, false),
        None => AccountState::logged_out(None),
    }
}

pub fn switch_saved_account(user_id: &str) -> Result<AccountState> {
    if !crate::config::auth_required() {
        bail!("AUTH:disabled");
    }
    let user_id = user_id.trim();
    if user_id.is_empty() || user_id.len() > 256 {
        bail!("AUTH:account_not_found");
    }
    let path = saved_session_path(user_id).ok_or_else(|| anyhow!("AUTH:account_not_found"))?;
    let snapshot = {
        let _guard = SESSION_LOCK.lock().unwrap();
        read_session_file(&path).filter(|session| session.user_id == user_id)
    }
    .ok_or_else(|| anyhow!("AUTH:account_not_found"))?;
    if snapshot.expires_at <= now_ms() {
        let _guard = SESSION_LOCK.lock().unwrap();
        remove_session_file(&path);
        bail!("AUTH:session_expired");
    }

    let (status, value, server_now_ms) =
        request_json_with_date("GET", "/v1/me", Some(&snapshot.access_token), None)?;
    let mut verified = snapshot.clone();
    if status != 200 || !apply_verification(&mut verified, &value, now_ms()) {
        if is_explicit_auth_rejection(status, &value) {
            let _guard = SESSION_LOCK.lock().unwrap();
            remove_session_file(&path);
        }
        if status == 200 && !value.is_object() {
            bail!("AUTH:invalid_response");
        }
        bail!("{}", map_api_error(status, &value));
    }

    let _guard = SESSION_LOCK.lock().unwrap();
    let latest = read_session_file(&path).ok_or_else(|| anyhow!("AUTH:account_changed"))?;
    if latest.access_token != snapshot.access_token || latest.user_id != snapshot.user_id {
        bail!("AUTH:account_changed");
    }
    save_verified_session(&verified, &value, server_now_ms)?;
    Ok(AccountState::from_session(&verified, false))
}

// ───────────────────────────── HTTP 辅助（直连优先 + 系统代理兜底） ─────────────────────────────

fn direct_agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(DIRECT_TIMEOUT))
        .http_status_as_error(false)
        .max_redirects(0)
        .proxy(None)
        .build()
        .into()
}

fn system_proxy_agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(FALLBACK_TIMEOUT))
        .http_status_as_error(false)
        .max_redirects(0)
        .build()
        .into()
}

fn api_base() -> Result<String> {
    let base = crate::config::auth_url();
    if base.is_empty() {
        bail!("auth_not_configured");
    }
    Ok(base)
}

/// 解析标准 RFC 7231 HTTP `Date` 头（如 `Tue, 22 Dec 2026 04:15:30 GMT`）为 UTC 毫秒时间戳，
/// 供账号配对租约抵消设备本地时钟偏差。
fn parse_http_date_ms(raw: &str) -> Option<i64> {
    let parts: Vec<&str> = raw.split_whitespace().collect();
    if parts.len() < 5 {
        return None;
    }
    let day: i64 = parts[1].parse().ok()?;
    let month: i64 = match parts[2] {
        "Jan" => 1,
        "Feb" => 2,
        "Mar" => 3,
        "Apr" => 4,
        "May" => 5,
        "Jun" => 6,
        "Jul" => 7,
        "Aug" => 8,
        "Sep" => 9,
        "Oct" => 10,
        "Nov" => 11,
        "Dec" => 12,
        _ => return None,
    };
    let year: i64 = parts[3].parse().ok()?;
    let mut hms = parts[4].split(':');
    let hour: i64 = hms.next()?.parse().ok()?;
    let min: i64 = hms.next()?.parse().ok()?;
    let sec: i64 = hms.next()?.parse().ok()?;
    if !(1..=31).contains(&day)
        || !(1970..=2200).contains(&year)
        || !(0..=23).contains(&hour)
        || !(0..=59).contains(&min)
        || !(0..=60).contains(&sec)
    {
        return None;
    }
    // Howard Hinnant civil-from-days inverse algorithm (UTC days since 1970-01-01)
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let m_adj = if month > 2 { month - 3 } else { month + 9 };
    let doy = (153 * m_adj + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let secs = days * 86_400 + hour * 3_600 + min * 60 + sec.min(59);
    secs.checked_mul(1_000)
}

/// 发送 JSON HTTP 请求：先无代理直连，仅当网络/连接失败时回退系统代理（兼容 Clash/Mihomo 与公司代理）
pub(crate) fn request_json(
    method: &str,
    path: &str,
    bearer: Option<&str>,
    body: Option<&Value>,
) -> Result<(u16, Value)> {
    let (status, val, _) = request_json_with_date(method, path, bearer, body)?;
    Ok((status, val))
}

fn request_json_with_date(
    method: &str,
    path: &str,
    bearer: Option<&str>,
    body: Option<&Value>,
) -> Result<(u16, Value, Option<i64>)> {
    let bases = crate::config::auth_urls();
    if bases.is_empty() {
        bail!("auth_not_configured");
    }
    let payload = body.map(|v| serde_json::to_string(v)).transpose()?;
    let dev_name_hdr = url_encode_component(&current_device_name());
    let platform_hdr = current_platform_str();

    let parse_resp = |(status, text, server_now_ms): (u16, String, Option<i64>)| {
        let val: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        (status, val, server_now_ms)
    };
    let should_retry_via_proxy = |status: u16, val: &Value| -> bool {
        (status == 200 && !val.is_object())
            || (300..=399).contains(&status)
            || (status == 403 && !val.is_object())
    };
    // 仅对网关/源站不可达（502/503/504）或网络错误触发跨入口故障转移，绝不重放 4xx 业务/鉴权错误
    let is_gateway_failover_status = |status: u16| matches!(status, 502 | 503 | 504);

    let mut last_resp: Option<(u16, Value, Option<i64>)> = None;
    for base in &bases {
        let url = format!("{base}{path}");
        let send_once = |agent: &ureq::Agent| -> Result<(u16, String, Option<i64>)> {
            let mut resp = match method {
                "GET" => {
                    let mut r = agent
                        .get(&url)
                        .header("X-Airhand-Device", &dev_name_hdr)
                        .header("X-Airhand-Platform", platform_hdr);
                    if let Some(tok) = bearer {
                        r = r.header("Authorization", &format!("Bearer {tok}"));
                        if path == "/v1/me" {
                            r = r.header("X-Yunshu-Pairing", "1");
                        }
                    }
                    r.call()?
                }
                "POST" => {
                    let mut r = agent
                        .post(&url)
                        .header("Content-Type", "application/json; charset=utf-8")
                        .header("X-Airhand-Device", &dev_name_hdr)
                        .header("X-Airhand-Platform", platform_hdr);
                    if let Some(tok) = bearer {
                        r = r.header("Authorization", &format!("Bearer {tok}"));
                    }
                    r.send(payload.as_deref().unwrap_or("{}").as_bytes())?
                }
                other => bail!("unsupported method {other}"),
            };
            let status = resp.status().as_u16();
            let server_now_ms = resp
                .headers()
                .get("date")
                .and_then(|v| v.to_str().ok())
                .and_then(parse_http_date_ms);
            let body_res = resp
                .body_mut()
                .with_config()
                .limit(1024 * 1024)
                .read_to_string();
            let text = if (200..=299).contains(&status) {
                body_res?
            } else {
                body_res.unwrap_or_default()
            };
            Ok((status, text, server_now_ms))
        };

        let attempt = match send_once(&direct_agent()) {
            Ok(res) => {
                let primary = parse_resp(res);
                if should_retry_via_proxy(primary.0, &primary.1) {
                    match send_once(&system_proxy_agent()) {
                        Ok(fb_raw) => {
                            let fb = parse_resp(fb_raw);
                            if !should_retry_via_proxy(fb.0, &fb.1) || fb.1.is_object() {
                                Some(fb)
                            } else {
                                Some(primary)
                            }
                        }
                        Err(_) => Some(primary),
                    }
                } else {
                    Some(primary)
                }
            }
            Err(_) => send_once(&system_proxy_agent()).ok().map(parse_resp),
        };

        if let Some(res) = attempt {
            if is_gateway_failover_status(res.0) {
                last_resp = Some(res);
                continue;
            }
            crate::config::record_healthy_auth_url(base);
            return Ok(res);
        }
    }
    if let Some(res) = last_resp {
        return Ok(res);
    }
    bail!("AUTH:network_error")
}

/// 仅当服务端明确返回 401，或返回合法 JSON 对象的 403 时才视作真实鉴权拒绝，防止代理/WAF/认证门户 HTML 403 误踢下线。
pub(crate) fn is_explicit_auth_rejection(status: u16, val: &Value) -> bool {
    status == 401 || (status == 403 && val.is_object())
}

/// 把服务端错误码转换成稳定前缀消息，方便前端按中英文精准提示
pub fn map_api_error(status: u16, val: &Value) -> String {
    let code = val.get("error").and_then(|v| v.as_str()).unwrap_or("");
    let detail = val.get("detail").and_then(|v| v.as_str()).unwrap_or("");
    let retry = val.get("retry_after").and_then(|v| v.as_u64());
    match code {
        "not_allowed" => "AUTH:not_allowed".to_string(),
        "user_disabled" => "AUTH:user_disabled".to_string(),
        "session_revoked" => "AUTH:session_revoked".to_string(),
        "unauthorized" => "AUTH:unauthorized".to_string(),
        "invalid_phone" => "AUTH:invalid_phone".to_string(),
        "invalid_credentials" => "AUTH:invalid_credentials".to_string(),
        "invalid_current_password" => "AUTH:invalid_current_password".to_string(),
        "otp_expired" => "AUTH:otp_expired".to_string(),
        "otp_invalid" => "AUTH:otp_invalid".to_string(),
        "too_many_attempts" => "AUTH:too_many_attempts".to_string(),
        "cooldown" => format!("AUTH:cooldown:{}", retry.unwrap_or(60)),
        "password_length" => "AUTH:password_length".to_string(),
        "password_complexity" => format!("AUTH:password_complexity:{detail}"),
        "sms_unavailable" | "sms_not_configured" | "sms_verify_unavailable" => {
            "AUTH:sms_unavailable".to_string()
        }
        "qr_expired" | "qr_not_found" => "AUTH:qr_expired".to_string(),
        "qr_already_used" => "AUTH:qr_already_used".to_string(),
        "captcha_required" => "AUTH:captcha_required".to_string(),
        "captcha_invalid" | "captcha_expired" => "AUTH:captcha_expired".to_string(),
        "captcha_failed" => "AUTH:captcha_failed".to_string(),
        "rate_limited" => "AUTH:rate_limited".to_string(),
        "" => format!("AUTH:http_{status}"),
        _ => format!("AUTH:http_{status}"),
    }
}

fn valid_identity(user: &Value) -> Option<&str> {
    if user
        .get("disabled")
        .is_some_and(|v| v.as_bool() != Some(false))
        || user.get("ok").is_some_and(|v| v.as_bool() != Some(true))
    {
        return None;
    }
    user.get("id")?.as_str().filter(|id| {
        !id.is_empty() && id.len() <= 256 && id.trim() == *id && !id.chars().any(char::is_control)
    })
}

fn parse_session(val: &Value, now: i64) -> Result<AccountSession> {
    if val.get("ok").is_some_and(|v| v.as_bool() != Some(true)) {
        bail!("AUTH:invalid_response");
    }
    let token = val
        .get("access_token")
        .and_then(|v| v.as_str())
        .filter(|s| valid_token(s))
        .ok_or_else(|| anyhow!("AUTH:invalid_response"))?;
    let user = val.get("user").unwrap_or(&Value::Null);
    let user_id = valid_identity(user)
        .ok_or_else(|| anyhow!("AUTH:invalid_response"))?
        .to_owned();
    let phone = user
        .get("phone")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let password_set = val
        .get("password_set")
        .and_then(|v| v.as_bool())
        .or_else(|| user.get("password_set").and_then(|v| v.as_bool()))
        .unwrap_or(false);
    let expires_at = val
        .get("expires_in")
        .and_then(|v| v.as_i64())
        .filter(|v| *v > 0)
        .and_then(|v| v.checked_mul(1000))
        .and_then(|v| now.checked_add(v))
        .ok_or_else(|| anyhow!("AUTH:invalid_response"))?;
    Ok(AccountSession {
        access_token: token.to_string(),
        user_id,
        phone,
        password_set,
        verified_at: now,
        expires_at,
    })
}

fn parse_and_store_session(val: &Value) -> Result<AccountState> {
    let session = parse_session(val, now_ms())?;
    let mut login = SESSION_LOCK.lock().unwrap();
    login.reset();
    save_new_login(&session)?;
    Ok(AccountState::from_session(&session, false))
}

// ───────────────────────────── 业务操作 ─────────────────────────────

pub fn captcha_challenge(purpose: &str) -> Result<CaptchaChallenge> {
    let (status, val) = request_json(
        "POST",
        "/v1/auth/captcha/challenge",
        None,
        Some(&json!({ "purpose": purpose.trim() })),
    )?;
    if status != 200 || val.get("ok").and_then(|v| v.as_bool()) != Some(true) {
        bail!("{}", map_api_error(status, &val));
    }
    Ok(CaptchaChallenge {
        challenge_id: val
            .get("challenge_id")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        width: val.get("width").and_then(|v| v.as_u64()).unwrap_or(300) as u32,
        height: val.get("height").and_then(|v| v.as_u64()).unwrap_or(140) as u32,
        piece_size: val.get("piece_size").and_then(|v| v.as_u64()).unwrap_or(52) as u32,
        y: val.get("y").and_then(|v| v.as_u64()).unwrap_or(40) as u32,
        bg_png: val
            .get("bg_png")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        piece_png: val
            .get("piece_png")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        expires_in: val
            .get("expires_in")
            .and_then(|v| v.as_u64())
            .unwrap_or(120),
    })
}

pub fn captcha_verify(
    challenge_id: &str,
    x: i64,
    duration_ms: u64,
    trail: &[[i64; 3]],
) -> Result<CaptchaVerifyResult> {
    let body = json!({
        "challenge_id": challenge_id.trim(),
        "x": x,
        "duration_ms": duration_ms,
        "trail": trail,
    });
    let (status, val) = request_json("POST", "/v1/auth/captcha/verify", None, Some(&body))?;
    if status != 200 || val.get("ok").and_then(|v| v.as_bool()) != Some(true) {
        bail!("{}", map_api_error(status, &val));
    }
    Ok(CaptchaVerifyResult {
        ok: true,
        captcha_token: val
            .get("captcha_token")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        expires_in: val
            .get("expires_in")
            .and_then(|v| v.as_u64())
            .unwrap_or(180),
    })
}

pub fn send_sms(phone: &str, captcha_token: &str) -> Result<SmsSendResult> {
    let body = json!({
        "phone": phone.trim(),
        "captcha_token": captcha_token.trim(),
    });
    let (status, val) = request_json("POST", "/v1/auth/sms/send", None, Some(&body))?;
    if status != 200 || val.get("ok").and_then(|v| v.as_bool()) != Some(true) {
        bail!("{}", map_api_error(status, &val));
    }
    Ok(SmsSendResult {
        ok: true,
        phone: val
            .get("phone")
            .and_then(|v| v.as_str())
            .unwrap_or(phone.trim())
            .to_string(),
        expires_in: val
            .get("expires_in")
            .and_then(|v| v.as_u64())
            .unwrap_or(300),
        retry_after: val.get("retry_after").and_then(|v| v.as_u64()),
    })
}

pub fn verify_sms(
    phone: &str,
    code: &str,
    password: Option<&str>,
    captcha_token: &str,
) -> Result<AccountState> {
    let mut body = json!({
        "phone": phone.trim(),
        "code": code.trim(),
        "captcha_token": captcha_token.trim(),
        "device_name": current_device_name(),
        "platform": current_platform_str(),
    });
    if let Some(pw) = password.filter(|s| !s.is_empty()) {
        body["password"] = Value::String(pw.to_string());
    }
    let (status, val) = request_json("POST", "/v1/auth/sms/verify", None, Some(&body))?;
    if status != 200 || val.get("ok").and_then(|v| v.as_bool()) != Some(true) {
        bail!("{}", map_api_error(status, &val));
    }
    parse_and_store_session(&val)
}

pub fn login_password(phone: &str, password: &str, captcha_token: &str) -> Result<AccountState> {
    let body = json!({
        "phone": phone.trim(),
        "password": password,
        "captcha_token": captcha_token.trim(),
        "device_name": current_device_name(),
        "platform": current_platform_str(),
    });
    let (status, val) = request_json("POST", "/v1/auth/password/login", None, Some(&body))?;
    if status != 200 || val.get("ok").and_then(|v| v.as_bool()) != Some(true) {
        bail!("{}", map_api_error(status, &val));
    }
    parse_and_store_session(&val)
}

pub fn reset_password(
    phone: &str,
    code: &str,
    password: &str,
    captcha_token: &str,
) -> Result<AccountState> {
    let body = json!({
        "phone": phone.trim(),
        "code": code.trim(),
        "password": password,
        "captcha_token": captcha_token.trim(),
        "device_name": current_device_name(),
        "platform": current_platform_str(),
    });
    let (status, val) = request_json("POST", "/v1/auth/password/reset", None, Some(&body))?;
    if status != 200 || val.get("ok").and_then(|v| v.as_bool()) != Some(true) {
        bail!("{}", map_api_error(status, &val));
    }
    parse_and_store_session(&val)
}

pub fn set_password(password: &str, current_password: Option<&str>) -> Result<AccountState> {
    let mut session = load_session().ok_or_else(|| anyhow!("AUTH:unauthorized"))?;
    let mut body = json!({ "password": password });
    if let Some(cur) = current_password.filter(|s| !s.is_empty()) {
        body["current_password"] = Value::String(cur.to_string());
    }
    let (status, val) = request_json(
        "POST",
        "/v1/auth/password/set",
        Some(&session.access_token),
        Some(&body),
    )?;
    if is_explicit_auth_rejection(status, &val) {
        let code = val.get("error").and_then(|v| v.as_str()).unwrap_or("");
        if code != "invalid_current_password" {
            clear_if_current(&session.access_token);
        }
        bail!("{}", map_api_error(status, &val));
    }
    if status != 200 || val.get("ok").and_then(|v| v.as_bool()) != Some(true) {
        bail!("{}", map_api_error(status, &val));
    }
    session.password_set = true;
    session.verified_at = now_ms();
    let _g = SESSION_LOCK.lock().unwrap();
    if !read_session().is_some_and(|s| s.access_token == session.access_token) {
        bail!("AUTH:unauthorized");
    }
    write_session(&session)?;
    Ok(AccountState::from_session(&session, false))
}

pub fn qr_create(device_name: &str) -> Result<QrCreateResult> {
    let generation = SESSION_LOCK.lock().unwrap().reset();
    let platform = current_platform_str();
    let body = json!({
        "device_name": device_name.trim(),
        "platform": platform,
    });
    let (status, val) = request_json("POST", "/v1/auth/qr/create", None, Some(&body))?;
    if status != 200 || val.get("ok").and_then(|v| v.as_bool()) != Some(true) {
        bail!("{}", map_api_error(status, &val));
    }
    let field = |name: &str| -> Result<String> {
        let s = val
            .get(name)
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty() && s.len() <= 8192)
            .ok_or_else(|| anyhow!("AUTH:invalid_response"))?;
        Ok(s.to_string())
    };
    let qr_id = field("qr_id")?;
    let secret = field("poll_secret")?;
    let qr_payload = field("qr_payload")?;
    let expires_in = val
        .get("expires_in")
        .and_then(Value::as_u64)
        .filter(|n| *n > 0)
        .ok_or_else(|| anyhow!("AUTH:invalid_response"))?;
    let deadline = std::time::Instant::now()
        .checked_add(Duration::from_secs(expires_in))
        .ok_or_else(|| anyhow!("AUTH:invalid_response"))?;
    let mut login = SESSION_LOCK.lock().unwrap();
    if login.generation != generation {
        bail!("AUTH:qr_expired");
    }
    login.qr = Some(PendingQr {
        id: qr_id.clone(),
        secret,
        deadline,
    });
    Ok(QrCreateResult {
        qr_id,
        qr_payload,
        expires_in,
    })
}

pub fn qr_cancel(id: &str) {
    let mut login = SESSION_LOCK.lock().unwrap();
    if login.qr.as_ref().is_some_and(|qr| qr.id == id) {
        login.reset();
    }
}

pub fn qr_poll(qr_id: &str) -> Result<QrPollResult> {
    let (generation, path) = {
        let login = SESSION_LOCK.lock().unwrap();
        let qr = login.active_qr(qr_id)?;
        (
            login.generation,
            format!(
                "/v1/auth/qr/poll?id={}&secret={}",
                url_encode_component(qr_id),
                url_encode_component(&qr.secret),
            ),
        )
    };
    let (status, val) = request_json("GET", &path, None, None)?;
    if status != 200 {
        bail!("{}", map_api_error(status, &val));
    }
    let st = val
        .get("status")
        .and_then(|v| v.as_str())
        .unwrap_or("expired")
        .to_string();
    let phone_masked = val
        .get("phone_masked")
        .and_then(|v| v.as_str())
        .map(ToString::to_string);
    let expires_in = val.get("expires_in").and_then(|v| v.as_u64());
    let mut login = SESSION_LOCK.lock().unwrap();
    if login.generation != generation {
        bail!("AUTH:qr_expired");
    }
    login.active_qr(qr_id)?;
    let account = match st.as_str() {
        "approved" => {
            login.reset();
            let session = parse_session(&val, now_ms())?;
            save_new_login(&session)?;
            Some(AccountState::from_session(&session, false))
        }
        "rejected" | "expired" => {
            login.reset();
            None
        }
        "scanned" | "pending" => None,
        _ => bail!("AUTH:invalid_response"),
    };
    Ok(QrPollResult {
        status: st,
        phone_masked,
        expires_in,
        account,
    })
}

/// 已登录设备（iPhone / Android / 桌面端）扫描另一台设备的登录二维码，先标记已扫码并拉取设备信息。
pub fn qr_scan(qr_id: &str) -> Result<QrScanResult> {
    let session = load_session().ok_or_else(|| anyhow!("AUTH:unauthorized"))?;
    let trimmed = qr_id.trim();
    if trimmed.is_empty() {
        bail!("AUTH:qr_expired");
    }
    let body = json!({ "qr_id": trimmed });
    let (status, val) = request_json(
        "POST",
        "/v1/auth/qr/scan",
        Some(&session.access_token),
        Some(&body),
    )?;
    if is_explicit_auth_rejection(status, &val) {
        clear_if_current(&session.access_token);
        bail!("{}", map_api_error(status, &val));
    }
    if status != 200 || val.get("ok").and_then(Value::as_bool) != Some(true) {
        bail!("{}", map_api_error(status, &val));
    }
    Ok(QrScanResult {
        qr_id: val
            .get("qr_id")
            .and_then(Value::as_str)
            .unwrap_or(trimmed)
            .to_string(),
        device_name: val
            .get("device_name")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("Desktop PC")
            .to_string(),
        platform: val
            .get("platform")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("windows")
            .to_string(),
        phone: val
            .get("phone")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&session.phone)
            .to_string(),
        expires_in: val.get("expires_in").and_then(Value::as_u64).unwrap_or(180),
    })
}

/// 已登录设备点击「确认登录电脑」或「拒绝」授权。
pub fn qr_confirm(qr_id: &str, approve: bool) -> Result<String> {
    let session = load_session().ok_or_else(|| anyhow!("AUTH:unauthorized"))?;
    let trimmed = qr_id.trim();
    if trimmed.is_empty() {
        bail!("AUTH:qr_expired");
    }
    let action = if approve { "approve" } else { "reject" };
    let body = json!({
        "qr_id": trimmed,
        "action": action,
    });
    let (status, val) = request_json(
        "POST",
        "/v1/auth/qr/confirm",
        Some(&session.access_token),
        Some(&body),
    )?;
    if is_explicit_auth_rejection(status, &val) {
        clear_if_current(&session.access_token);
        bail!("{}", map_api_error(status, &val));
    }
    if status != 200 || val.get("ok").and_then(Value::as_bool) != Some(true) {
        bail!("{}", map_api_error(status, &val));
    }
    Ok(val
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or(if approve { "approved" } else { "rejected" })
        .to_string())
}

/// 启动或恢复前台时向认证服务端校验当前会话与白名单状态。
///
/// * 200：刷新用户信息与验证时间；
/// * 401/403（过期 / 被移出白名单 / 账号禁用）：立即清除本地会话并返回未登录状态 + 原因；
/// * 网络错误：若令牌未过期且 7 天内验证过，允许短暂离线宽限，否则保持未登录。
fn offline_valid(session: &AccountSession, now: i64) -> bool {
    session.expires_at > now
        && session.verified_at > 0
        && session.verified_at <= now
        && now.saturating_sub(session.verified_at) <= OFFLINE_GRACE_MS
}

fn apply_verification(session: &mut AccountSession, val: &Value, now: i64) -> bool {
    let Some(id) = valid_identity(val) else {
        return false;
    };
    if (!session.user_id.is_empty() && session.user_id != id) || session.expires_at <= now {
        return false;
    }
    session.user_id = id.to_owned();
    if let Some(phone) = val
        .get("phone")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        session.phone = phone.to_owned();
    }
    let dyn_auth_urls = val
        .get("server_config")
        .and_then(|sc| sc.get("auth_urls"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect::<Vec<_>>()
        });
    let dyn_coordinators = val
        .get("coordinators")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|c| {
                    let addr = c
                        .get("addrs")
                        .and_then(Value::as_array)
                        .and_then(|a| a.first())
                        .and_then(Value::as_str)?;
                    let fp = c.get("cert_fp").and_then(Value::as_str).unwrap_or("");
                    Some((addr.to_string(), fp.to_string()))
                })
                .collect::<Vec<_>>()
        });
    if dyn_auth_urls.is_some() || dyn_coordinators.is_some() {
        crate::config::update_dynamic_endpoints(dyn_auth_urls, dyn_coordinators);
    }
    if let Some(ps) = val.get("password_set").and_then(Value::as_bool) {
        session.password_set = ps;
    }
    session.verified_at = now;
    true
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum VerifyFailureAction {
    OfflineGrace,
    Revoke(String),
}

fn classify_verify_failure(
    status: Option<u16>,
    val: &Value,
    expected_user_id: &str,
    grace_ok: bool,
) -> VerifyFailureAction {
    if status == Some(200) && val.is_object() {
        if val.get("disabled") == Some(&Value::Bool(true)) {
            return VerifyFailureAction::Revoke("AUTH:user_disabled".to_string());
        }
        if val.get("ok") == Some(&Value::Bool(false)) {
            let err = val.get("error").and_then(Value::as_str).unwrap_or("");
            if matches!(
                err,
                "not_allowed" | "user_disabled" | "session_revoked" | "unauthorized"
            ) {
                return VerifyFailureAction::Revoke(map_api_error(200, val));
            }
            return if grace_ok {
                VerifyFailureAction::OfflineGrace
            } else {
                VerifyFailureAction::Revoke("AUTH:invalid_response".to_string())
            };
        }
        if let Some(id) = val.get("id").and_then(Value::as_str)
            && !id.trim().is_empty()
            && !expected_user_id.is_empty()
            && id != expected_user_id
        {
            return VerifyFailureAction::Revoke("AUTH:account_changed".to_string());
        }
        return if grace_ok {
            VerifyFailureAction::OfflineGrace
        } else {
            VerifyFailureAction::Revoke("AUTH:invalid_response".to_string())
        };
    }
    if let Some(st) = status
        && is_explicit_auth_rejection(st, val)
    {
        return VerifyFailureAction::Revoke(map_api_error(st, val));
    }
    if grace_ok {
        return VerifyFailureAction::OfflineGrace;
    }
    let notice = match status {
        None | Some(300..=399 | 408 | 429 | 500..=599) => "AUTH:network_error".to_string(),
        Some(200) => "AUTH:invalid_response".to_string(),
        Some(st) => map_api_error(st, val),
    };
    VerifyFailureAction::Revoke(notice)
}

pub fn verify_session() -> AccountState {
    if !crate::config::auth_required() {
        return AccountState::disabled();
    }
    let Some(snapshot) = load_session() else {
        return AccountState::logged_out(None);
    };
    let result = request_json_with_date("GET", "/v1/me", Some(&snapshot.access_token), None);
    let _g = SESSION_LOCK.lock().unwrap();
    let Some(mut session) = read_session() else {
        return AccountState::logged_out(None);
    };
    // A late response from a previous login must neither revoke nor replace the current login.
    if snapshot.access_token != session.access_token {
        return AccountState::from_session(&session, false);
    }
    let now = now_ms();
    let grace_ok = offline_valid(&session, now);
    let notice = match result {
        Ok((200, val, server_now_ms)) if val.is_object() && apply_verification(&mut session, &val, now) => {
            if save_verified_session(&session, &val, server_now_ms).is_ok() {
                return AccountState::from_session(&session, false);
            }
            if grace_ok {
                return AccountState::from_session(&session, true);
            }
            "AUTH:storage_error".to_string()
        }
        Ok((status, val, _)) => match classify_verify_failure(Some(status), &val, &session.user_id, grace_ok) {
            VerifyFailureAction::OfflineGrace => return AccountState::from_session(&session, true),
            VerifyFailureAction::Revoke(msg) => msg,
        },
        Err(_) => match classify_verify_failure(None, &Value::Null, &session.user_id, grace_ok) {
            VerifyFailureAction::OfflineGrace => return AccountState::from_session(&session, true),
            VerifyFailureAction::Revoke(msg) => msg,
        },
    };
    remove_session();
    AccountState::logged_out(Some(notice))
}

fn parse_session_list(val: &Value) -> SessionListResult {
    let current_session_id = val
        .get("current_session_id")
        .and_then(|v| v.as_str())
        .map(ToString::to_string);
    let sessions = val
        .get("sessions")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|item| {
                    let id = item.get("id")?.as_str()?.to_string();
                    Some(LoggedInSession {
                        id,
                        device_name: item
                            .get("device_name")
                            .and_then(|v| v.as_str())
                            .unwrap_or("AirHand")
                            .to_string(),
                        platform: item
                            .get("platform")
                            .and_then(|v| v.as_str())
                            .unwrap_or("unknown")
                            .to_string(),
                        ip: item
                            .get("ip")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string(),
                        created_at: item.get("created_at").and_then(|v| v.as_i64()).unwrap_or(0),
                        last_seen_at: item
                            .get("last_seen_at")
                            .and_then(|v| v.as_i64())
                            .unwrap_or(0),
                        expires_at: item.get("expires_at").and_then(|v| v.as_i64()).unwrap_or(0),
                        is_current: item
                            .get("is_current")
                            .and_then(|v| v.as_bool())
                            .unwrap_or(false),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    SessionListResult {
        current_session_id,
        sessions,
    }
}

pub fn list_sessions() -> Result<SessionListResult> {
    let session = load_session().ok_or_else(|| anyhow!("AUTH:unauthorized"))?;
    let (status, val) = request_json(
        "GET",
        "/v1/auth/sessions",
        Some(&session.access_token),
        None,
    )?;
    if is_explicit_auth_rejection(status, &val) {
        clear_if_current(&session.access_token);
        bail!("{}", map_api_error(status, &val));
    }
    if status != 200 || val.get("ok").and_then(|v| v.as_bool()) != Some(true) {
        bail!("{}", map_api_error(status, &val));
    }
    Ok(parse_session_list(&val))
}

pub fn revoke_session(session_id: &str) -> Result<SessionListResult> {
    let session = load_session().ok_or_else(|| anyhow!("AUTH:unauthorized"))?;
    let body = json!({ "session_id": session_id.trim() });
    let (status, val) = request_json(
        "POST",
        "/v1/auth/sessions/revoke",
        Some(&session.access_token),
        Some(&body),
    )?;
    if is_explicit_auth_rejection(status, &val) {
        clear_if_current(&session.access_token);
        bail!("{}", map_api_error(status, &val));
    }
    if status != 200 || val.get("ok").and_then(|v| v.as_bool()) != Some(true) {
        bail!("{}", map_api_error(status, &val));
    }
    Ok(parse_session_list(&val))
}

pub fn revoke_other_sessions() -> Result<SessionListResult> {
    let session = load_session().ok_or_else(|| anyhow!("AUTH:unauthorized"))?;
    let body = json!({ "all_others": true });
    let (status, val) = request_json(
        "POST",
        "/v1/auth/sessions/revoke",
        Some(&session.access_token),
        Some(&body),
    )?;
    if is_explicit_auth_rejection(status, &val) {
        clear_if_current(&session.access_token);
        bail!("{}", map_api_error(status, &val));
    }
    if status != 200 || val.get("ok").and_then(|v| v.as_bool()) != Some(true) {
        bail!("{}", map_api_error(status, &val));
    }
    Ok(parse_session_list(&val))
}

pub fn logout() -> AccountState {
    let current = {
        let mut login = SESSION_LOCK.lock().unwrap();
        login.reset();
        let session = read_session();
        remove_session();
        session
    };
    if let Some(session) = current {
        std::thread::spawn(move || {
            let _ = request_json(
                "POST",
                "/v1/auth/logout",
                Some(&session.access_token),
                Some(&json!({})),
            );
        });
    }
    AccountState::logged_out(None)
}

fn url_encode_component(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_account_session_preserves_token_and_identity() {
        let session = AccountSession {
            access_token: "disposable-account-roundtrip".into(),
            user_id: "fixture-user".into(),
            expires_at: now_ms() + 60_000,
            ..Default::default()
        };
        let json = serde_json::to_string(&StoredAccountSession::encode(&session).unwrap()).unwrap();
        let stored: StoredAccountSession = serde_json::from_str(&json).unwrap();
        #[cfg(any(target_os = "macos", target_os = "ios"))]
        {
            let expected_key = session_key(&session.user_id);
            assert!(stored.session.access_token.is_empty());
            assert_eq!(stored.token_key.as_deref(), Some(expected_key.as_str()));
            assert!(json.find(&session.access_token).is_none());
        }
        #[cfg(not(any(target_os = "macos", target_os = "ios")))]
        {
            let restored = stored.decode();
            assert_eq!(restored.access_token, session.access_token);
            assert_eq!(restored.user_id, session.user_id);
            assert_eq!(restored.expires_at, session.expires_at);
        }
    }

    #[cfg(not(windows))]
    #[test]
    fn restores_legacy_unix_passthrough_token() {
        let stored: StoredAccountSession = serde_json::from_value(json!({
            "accessToken": "",
            "tokenSealed": "disposable-legacy-token",
            "userId": "fixture-user"
        }))
        .unwrap();
        let restored = stored.decode();
        assert_eq!(restored.access_token, "disposable-legacy-token");
        let encoded = StoredAccountSession::encode(&restored).unwrap();
        #[cfg(any(target_os = "macos", target_os = "ios"))]
        {
            let expected_key = session_key("fixture-user");
            assert!(encoded.session.access_token.is_empty());
            assert_eq!(encoded.token_key.as_deref(), Some(expected_key.as_str()));
        }
        #[cfg(not(any(target_os = "macos", target_os = "ios")))]
        {
            assert!(encoded.token_sealed.is_none());
            assert_eq!(encoded.session.access_token, "disposable-legacy-token");
        }
    }

    #[test]
    fn session_file_replacement_overwrites_existing_file() {
        let directory = tempfile::tempdir().unwrap();
        let destination = directory.path().join("account.json");
        let temporary = directory.path().join("account.json.tmp");
        std::fs::write(&destination, b"old-session").unwrap();
        std::fs::write(&temporary, b"new-session").unwrap();

        replace_session_file(&temporary, &destination).unwrap();

        assert_eq!(std::fs::read(&destination).unwrap(), b"new-session");
        assert!(!temporary.exists());
    }

    #[test]
    fn qr_poll_is_bound_to_one_challenge_and_expiry() {
        let mut state = LoginState::default();
        state.qr = Some(PendingQr {
            id: "qr1".to_owned(),
            secret: "test-only".to_owned(),
            deadline: std::time::Instant::now() + Duration::from_secs(30),
        });
        assert!(state.active_qr("qr1").is_ok());
        assert!(state.active_qr("old").is_err());
        state.qr.as_mut().unwrap().deadline = std::time::Instant::now();
        assert!(state.active_qr("qr1").is_err());
        let previous = state.generation;
        state.reset();
        assert_ne!(state.generation, previous);
        assert!(state.qr.is_none());
    }

    #[test]
    fn invalid_logins_do_not_create_or_extend_sessions() {
        let login = json!({"access_token":"fixture","expires_in":60,"user":{"id":"alice"}});
        let mut active = parse_session(&login, 100).unwrap();
        assert_eq!(active.expires_at, 60100);
        for field in [
            json!(0),
            json!(-1),
            json!(i64::MAX),
            json!("12"),
            Value::Null,
        ] {
            let mut bad = login.clone();
            bad["expires_in"] = field;
            assert!(parse_session(&bad, 100).is_err());
        }
        for bad in [
            json!({}),
            json!({"id":" "}),
            json!({"id":"alice","disabled":true}),
            json!({"id":"alice","disabled":"no"}),
            json!({"id":"alice","ok":false}),
            json!({"id":"mallory"}),
            json!({"id":123}),
        ] {
            assert!(!apply_verification(&mut active, &bad, 200));
            assert_eq!(active.verified_at, 100);
            assert_eq!(active.user_id, "alice");
        }
        assert!(!valid_token("x\r\ny"));
        assert!(apply_verification(
            &mut active,
            &json!({"id":"alice","disabled":false}),
            300
        ));
        assert_eq!(active.verified_at, 300);
        assert!(!apply_verification(
            &mut active,
            &json!({"id":"alice"}),
            60100
        ));
    }

    #[test]
    fn grace_is_bounded_by_both_expiry_and_last_verification() {
        let mut session = AccountSession {
            verified_at: 10,
            expires_at: i64::MAX,
            ..Default::default()
        };
        assert!(!offline_valid(&session, 9));
        assert!(offline_valid(&session, 10 + OFFLINE_GRACE_MS));
        assert!(!offline_valid(&session, 11 + OFFLINE_GRACE_MS));
        session.expires_at = 30;
        assert!(!offline_valid(&session, 30));
    }

    #[test]
    fn maps_allowlist_and_cooldown_errors() {
        assert_eq!(
            map_api_error(403, &json!({ "error": "not_allowed" })),
            "AUTH:not_allowed"
        );
        assert_eq!(
            map_api_error(429, &json!({ "error": "cooldown", "retry_after": 45 })),
            "AUTH:cooldown:45"
        );
        assert_eq!(
            map_api_error(
                400,
                &json!({ "error": "password_complexity", "detail": "need digit" })
            ),
            "AUTH:password_complexity:need digit"
        );
    }

    #[test]
    fn encodes_query_component_safely() {
        assert_eq!(url_encode_component("abc-123_XYZ"), "abc-123_XYZ");
        assert_eq!(url_encode_component("a+b=c&d"), "a%2Bb%3Dc%26d");
    }

    #[test]
    fn parses_rfc7231_http_date_header() {
        assert_eq!(parse_http_date_ms("Thu, 01 Jan 1970 00:00:00 GMT"), Some(0));
        assert_eq!(
            parse_http_date_ms("Thu, 29 Feb 2024 12:00:00 GMT"),
            Some(1_709_208_000_000)
        );
        assert_eq!(
            parse_http_date_ms("Tue, 22 Dec 2026 04:15:30 GMT"),
            Some(1_797_912_930_000)
        );
        assert_eq!(parse_http_date_ms(""), None);
        assert_eq!(parse_http_date_ms("not-a-date"), None);
        assert_eq!(parse_http_date_ms("Thu, 32 Jan 2026 00:00:00 GMT"), None);
    }

    #[test]
    fn verify_failure_keeps_offline_grace_on_transient_glitches_and_revokes_on_auth_rejection() {
        assert_eq!(
            classify_verify_failure(Some(401), &json!({"error": "unauthorized"}), "u1", true),
            VerifyFailureAction::Revoke("AUTH:unauthorized".into())
        );
        assert_eq!(
            classify_verify_failure(Some(403), &json!({"error": "not_allowed"}), "u1", true),
            VerifyFailureAction::Revoke("AUTH:not_allowed".into())
        );
        assert_eq!(
            classify_verify_failure(Some(200), &json!({"disabled": true}), "u1", true),
            VerifyFailureAction::Revoke("AUTH:user_disabled".into())
        );
        assert_eq!(
            classify_verify_failure(Some(200), &json!({"id": "u2"}), "u1", true),
            VerifyFailureAction::Revoke("AUTH:account_changed".into())
        );
        // 断流空体 200 / 门户 HTML 200 / 302 跳转 / HTML 403 WAF 在宽限期内必须保留登录态
        assert_eq!(
            classify_verify_failure(Some(200), &Value::Null, "u1", true),
            VerifyFailureAction::OfflineGrace
        );
        assert_eq!(
            classify_verify_failure(Some(302), &Value::Null, "u1", true),
            VerifyFailureAction::OfflineGrace
        );
        assert_eq!(
            classify_verify_failure(Some(403), &Value::Null, "u1", true),
            VerifyFailureAction::OfflineGrace
        );
        assert_eq!(
            classify_verify_failure(None, &Value::Null, "u1", true),
            VerifyFailureAction::OfflineGrace
        );
        // 宽限期耗尽后才会要求重新登录
        assert_eq!(
            classify_verify_failure(Some(200), &Value::Null, "u1", false),
            VerifyFailureAction::Revoke("AUTH:invalid_response".into())
        );
        assert_eq!(
            classify_verify_failure(Some(302), &Value::Null, "u1", false),
            VerifyFailureAction::Revoke("AUTH:network_error".into())
        );
    }
}
