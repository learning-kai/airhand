//! 受邀用户账号认证、白名单校验与跨端扫码登录客户端（对接自建 `airhand-auth` 服务）。
//!
//! * 仅当 `config::auth_required()` 为 true（私有定制版内置 `EDITION_AUTH_URL`）时启用；
//! * 本地会话令牌保存在当前用户配置目录 `airhand/account.json`（Windows 上经 DPAPI 加密，Unix 上 0600 权限）；
//! * 所有 HTTP 请求均先走直连（绕过 Clash/Mihomo 代理），传输层失败时自动回退系统代理，且均带严格超时，绝不卡死界面；
//! * 支持手机号验证码登录/注册（可同步设密码）、密码登录、短信重置密码、登录后改密码、Android 扫码授权 Windows 登录。

use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

const DIRECT_TIMEOUT: Duration = Duration::from_secs(9);
const FALLBACK_TIMEOUT: Duration = Duration::from_secs(8);
const OFFLINE_GRACE_MS: i64 = 7 * 24 * 60 * 60 * 1000;

static SESSION_LOCK: Mutex<()> = Mutex::new(());

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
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
    pub poll_secret: String,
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
    if cfg!(windows) {
        "windows"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else {
        "linux"
    }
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
    let dir = dirs::config_dir()?;
    Some(dir.join("airhand").join("account.json"))
}

pub fn load_session() -> Option<AccountSession> {
    let _g = SESSION_LOCK.lock().unwrap();
    let path = session_path()?;
    let raw = std::fs::read_to_string(path).ok()?;
    let mut stored: StoredAccountSession = serde_json::from_str(&raw).ok()?;
    if let Some(sealed) = stored.token_sealed.as_deref()
        && let Ok(plain) = crate::config::secret::open_device_code(sealed)
    {
        stored.session.access_token = plain;
    }
    if stored.session.access_token.trim().is_empty() {
        return None;
    }
    if stored.session.expires_at > 0 && stored.session.expires_at <= now_ms() {
        return None;
    }
    Some(stored.session)
}

pub fn save_session(session: &AccountSession) -> Result<()> {
    let _g = SESSION_LOCK.lock().unwrap();
    let path = session_path().ok_or_else(|| anyhow!("cannot resolve user config directory"))?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut disk = session.clone();
    let token_sealed = if !disk.access_token.is_empty() {
        crate::config::secret::seal_device_code(&disk.access_token).ok()
    } else {
        None
    };
    if token_sealed.is_some() {
        disk.access_token.clear();
    }
    let stored = StoredAccountSession {
        session: disk,
        token_sealed,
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

pub fn clear_session() {
    let _g = SESSION_LOCK.lock().unwrap();
    if let Some(path) = session_path() {
        let _ = std::fs::remove_file(path);
    }
}

pub fn current_token() -> Option<String> {
    load_session().map(|s| s.access_token)
}

pub fn is_authenticated_local() -> bool {
    if !crate::config::auth_required() {
        return true;
    }
    load_session().is_some()
}

pub fn load_state() -> AccountState {
    if !crate::config::auth_required() {
        return AccountState::disabled();
    }
    match load_session() {
        Some(s) => AccountState::from_session(&s, false),
        None => AccountState::logged_out(None),
    }
}

// ───────────────────────────── HTTP 辅助（直连优先 + 系统代理兜底） ─────────────────────────────

fn direct_agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(DIRECT_TIMEOUT))
        .http_status_as_error(false)
        .proxy(None)
        .build()
        .into()
}

fn system_proxy_agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(FALLBACK_TIMEOUT))
        .http_status_as_error(false)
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

/// 发送 JSON HTTP 请求：先无代理直连，仅当网络/连接失败时回退系统代理（兼容 Clash/Mihomo 与公司代理）
pub(crate) fn request_json(
    method: &str,
    path: &str,
    bearer: Option<&str>,
    body: Option<&Value>,
) -> Result<(u16, Value)> {
    let base = api_base()?;
    let url = format!("{base}{path}");
    let payload = body.map(|v| serde_json::to_string(v)).transpose()?;

    let dev_name_hdr = url_encode_component(&current_device_name());
    let platform_hdr = current_platform_str();
    let send_once = |agent: &ureq::Agent| -> Result<(u16, String)> {
        let mut resp = match method {
            "GET" => {
                let mut r = agent
                    .get(&url)
                    .header("X-Airhand-Device", &dev_name_hdr)
                    .header("X-Airhand-Platform", platform_hdr);
                if let Some(tok) = bearer {
                    r = r.header("Authorization", &format!("Bearer {tok}"));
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
        let text = resp.body_mut().read_to_string().unwrap_or_default();
        Ok((status, text))
    };

    let (status, text) = match send_once(&direct_agent()) {
        Ok(res) => res,
        Err(first_err) => match send_once(&system_proxy_agent()) {
            Ok(res) => res,
            Err(_) => return Err(first_err).context("network_error"),
        },
    };
    let val: Value = serde_json::from_str(&text).unwrap_or_else(|_| json!({ "raw": text }));
    Ok((status, val))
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
        "invalid_phone" | "invalid_email" => "AUTH:invalid_phone".to_string(),
        "invalid_credentials" => "AUTH:invalid_credentials".to_string(),
        "invalid_current_password" => "AUTH:invalid_current_password".to_string(),
        "otp_expired" => "AUTH:otp_expired".to_string(),
        "otp_invalid" => "AUTH:otp_invalid".to_string(),
        "too_many_attempts" => "AUTH:too_many_attempts".to_string(),
        "cooldown" => format!("AUTH:cooldown:{}", retry.unwrap_or(60)),
        "password_length" => "AUTH:password_length".to_string(),
        "password_complexity" => format!("AUTH:password_complexity:{detail}"),
        "sms_unavailable" | "sms_not_configured" | "sms_verify_unavailable" | "email_unavailable" | "email_not_configured" => {
            "AUTH:sms_unavailable".to_string()
        }
        "qr_expired" | "qr_not_found" => "AUTH:qr_expired".to_string(),
        "qr_already_used" => "AUTH:qr_already_used".to_string(),
        "captcha_required" => "AUTH:captcha_required".to_string(),
        "captcha_invalid" | "captcha_expired" => "AUTH:captcha_expired".to_string(),
        "captcha_failed" => "AUTH:captcha_failed".to_string(),
        "rate_limited" => "AUTH:rate_limited".to_string(),
        "" => format!("AUTH:http_{status}"),
        other => format!("AUTH:{other}"),
    }
}

fn apply_server_config_from_response(val: &Value) {
    if crate::config::addresses_locked() {
        return;
    }
    let Some(cfg) = val.get("server_config").and_then(|v| v.as_object()) else {
        return;
    };
    let server = cfg
        .get("server")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or("");
    let server_fp = cfg
        .get("server_fp")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or("");
    if !server.is_empty() {
        let (cur_server, cur_fp) = crate::config::server_config();
        if cur_server != server || (!server_fp.is_empty() && cur_fp != server_fp) {
            let fp_to_save = if server_fp.is_empty() {
                cur_fp.as_str()
            } else {
                server_fp
            };
            let _ = crate::config::save_server(server, fp_to_save);
        }
    }
    let scandrop_url = cfg
        .get("scandrop_url")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or("");
    if !scandrop_url.is_empty() {
        let cur_drop = crate::config::drop_settings();
        if cur_drop.scandrop_url != scandrop_url {
            let _ = crate::config::save_drop_settings(
                scandrop_url,
                &cur_drop.scandrop_hotkey,
                cur_drop.scandrop_float_enabled,
                cur_drop.drop_temp_days,
            );
        }
    }
}

fn parse_and_store_session(val: &Value) -> Result<AccountState> {
    let token = val
        .get("access_token")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow!("AUTH:invalid_response"))?;
    let user = val.get("user").unwrap_or(&Value::Null);
    let user_id = user
        .get("id")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let phone = user
        .get("email")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .or_else(|| user.get("phone").and_then(|v| v.as_str()))
        .unwrap_or("")
        .to_string();
    let password_set = val
        .get("password_set")
        .and_then(|v| v.as_bool())
        .or_else(|| user.get("password_set").and_then(|v| v.as_bool()))
        .unwrap_or(false);
    let expires_in = val
        .get("expires_in")
        .and_then(|v| v.as_i64())
        .unwrap_or(30 * 24 * 3600);
    let now = now_ms();
    let session = AccountSession {
        access_token: token.to_string(),
        user_id,
        phone,
        password_set,
        verified_at: now,
        expires_at: now + expires_in.saturating_mul(1000),
    };
    save_session(&session)?;
    apply_server_config_from_response(val);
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
        expires_in: val.get("expires_in").and_then(|v| v.as_u64()).unwrap_or(120),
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
        expires_in: val.get("expires_in").and_then(|v| v.as_u64()).unwrap_or(180),
    })
}

pub fn send_sms(phone: &str, captcha_token: &str) -> Result<SmsSendResult> {
    let body = json!({
        "email": phone.trim(),
        "phone": phone.trim(),
        "captcha_token": captcha_token.trim(),
    });
    let (status, val) = request_json("POST", "/v1/auth/email/send", None, Some(&body))?;
    if status != 200 || val.get("ok").and_then(|v| v.as_bool()) != Some(true) {
        bail!("{}", map_api_error(status, &val));
    }
    Ok(SmsSendResult {
        ok: true,
        phone: val
            .get("email")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .or_else(|| val.get("phone").and_then(|v| v.as_str()))
            .unwrap_or(phone.trim())
            .to_string(),
        expires_in: val.get("expires_in").and_then(|v| v.as_u64()).unwrap_or(300),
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
        "email": phone.trim(),
        "phone": phone.trim(),
        "code": code.trim(),
        "captcha_token": captcha_token.trim(),
        "device_name": current_device_name(),
        "platform": current_platform_str(),
    });
    if let Some(pw) = password.filter(|s| !s.is_empty()) {
        body["password"] = Value::String(pw.to_string());
    }
    let (status, val) = request_json("POST", "/v1/auth/email/verify", None, Some(&body))?;
    if status != 200 || val.get("ok").and_then(|v| v.as_bool()) != Some(true) {
        bail!("{}", map_api_error(status, &val));
    }
    parse_and_store_session(&val)
}

pub fn login_password(phone: &str, password: &str, captcha_token: &str) -> Result<AccountState> {
    let body = json!({
        "email": phone.trim(),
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
        "email": phone.trim(),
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
    if status == 401 || status == 403 {
        let code = val.get("error").and_then(|v| v.as_str()).unwrap_or("");
        if code != "invalid_current_password" {
            clear_session();
        }
        bail!("{}", map_api_error(status, &val));
    }
    if status != 200 || val.get("ok").and_then(|v| v.as_bool()) != Some(true) {
        bail!("{}", map_api_error(status, &val));
    }
    session.password_set = true;
    session.verified_at = now_ms();
    save_session(&session)?;
    Ok(AccountState::from_session(&session, false))
}

pub fn qr_create(device_name: &str) -> Result<QrCreateResult> {
    let platform = if cfg!(windows) {
        "windows"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else {
        "linux"
    };
    let body = json!({
        "device_name": device_name.trim(),
        "platform": platform,
    });
    let (status, val) = request_json("POST", "/v1/auth/qr/create", None, Some(&body))?;
    if status != 200 || val.get("ok").and_then(|v| v.as_bool()) != Some(true) {
        bail!("{}", map_api_error(status, &val));
    }
    Ok(QrCreateResult {
        qr_id: val
            .get("qr_id")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        poll_secret: val
            .get("poll_secret")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        qr_payload: val
            .get("qr_payload")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        expires_in: val.get("expires_in").and_then(|v| v.as_u64()).unwrap_or(180),
    })
}

pub fn qr_poll(qr_id: &str, poll_secret: &str) -> Result<QrPollResult> {
    let path = format!(
        "/v1/auth/qr/poll?id={}&secret={}",
        url_encode_component(qr_id),
        url_encode_component(poll_secret),
    );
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
        .get("email_masked")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .or_else(|| val.get("phone_masked").and_then(|v| v.as_str()))
        .map(ToString::to_string);
    let expires_in = val.get("expires_in").and_then(|v| v.as_u64());
    let account = if st == "approved" {
        Some(parse_and_store_session(&val)?)
    } else {
        None
    };
    Ok(QrPollResult {
        status: st,
        phone_masked,
        expires_in,
        account,
    })
}

/// 启动或恢复前台时向认证服务端校验当前会话与白名单状态。
///
/// * 200：刷新用户信息与验证时间；
/// * 401/403（过期 / 被移出白名单 / 账号禁用）：立即清除本地会话并返回未登录状态 + 原因；
/// * 网络错误：若令牌未过期且 7 天内验证过，允许短暂离线宽限，否则保持未登录。
pub fn verify_session() -> AccountState {
    if !crate::config::auth_required() {
        return AccountState::disabled();
    }
    let Some(mut session) = load_session() else {
        return AccountState::logged_out(None);
    };
    match request_json("GET", "/v1/me", Some(&session.access_token), None) {
        Ok((200, val)) => {
            if let Some(id) = val.get("id").and_then(|v| v.as_str())
                && !id.is_empty()
            {
                session.user_id = id.to_string();
            }
            if let Some(phone) = val
                .get("email")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .or_else(|| val.get("phone").and_then(|v| v.as_str()))
                && !phone.is_empty()
            {
                session.phone = phone.to_string();
            }
            if let Some(ps) = val.get("password_set").and_then(|v| v.as_bool()) {
                session.password_set = ps;
            }
            session.verified_at = now_ms();
            let _ = save_session(&session);
            apply_server_config_from_response(&val);
            AccountState::from_session(&session, false)
        }
        Ok((status @ (401 | 403), val)) => {
            clear_session();
            let err = map_api_error(status, &val);
            AccountState::logged_out(Some(err))
        }
        Ok(_) | Err(_) => {
            let now = now_ms();
            if session.verified_at > 0 && now.saturating_sub(session.verified_at) <= OFFLINE_GRACE_MS {
                AccountState::from_session(&session, true)
            } else {
                AccountState::logged_out(Some("AUTH:network_error".to_string()))
            }
        }
    }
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
                        last_seen_at: item.get("last_seen_at").and_then(|v| v.as_i64()).unwrap_or(0),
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
    let (status, val) = request_json("GET", "/v1/auth/sessions", Some(&session.access_token), None)?;
    if status == 401 || status == 403 {
        clear_session();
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
    if status == 401 || status == 403 {
        clear_session();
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
    if status == 401 || status == 403 {
        clear_session();
        bail!("{}", map_api_error(status, &val));
    }
    if status != 200 || val.get("ok").and_then(|v| v.as_bool()) != Some(true) {
        bail!("{}", map_api_error(status, &val));
    }
    Ok(parse_session_list(&val))
}

pub fn logout() -> AccountState {
    if let Some(session) = load_session() {
        let _ = request_json("POST", "/v1/auth/logout", Some(&session.access_token), Some(&json!({})));
    }
    clear_session();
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
            map_api_error(400, &json!({ "error": "password_complexity", "detail": "need digit" })),
            "AUTH:password_complexity:need digit"
        );
    }

    #[test]
    fn encodes_query_component_safely() {
        assert_eq!(url_encode_component("abc-123_XYZ"), "abc-123_XYZ");
        assert_eq!(url_encode_component("a+b=c&d"), "a%2Bb%3Dc%26d");
    }
}
