//! 控制台的"我的设备"：连接过的电脑，保存在 config.toml 的 `[[device]]` 里（和控制码等设置在同一个文件，见 [`crate::config`]）。
//!
//! ```toml
//! [[device]]
//! code = "482913"
//! name = "DESIGN-WS"
//! alias = "设计部"
//! os = "Windows 11 Pro"
//! last_used = 2026-11-08T10:20:30Z
//! quality = { fps = 30, bitrate_kbps = 4000, max_short = 1080, adaptive = true, codec = "h264" }
//! mouse = "game"
//! resume = "q83vEjRWeJCrze8SNFZ4kA=="
//! host_key = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08"
//! ```
//!
//! `mouse` 是上次用的鼠标模式（控制台的"桌面" / "游戏"，没有就是"自动"）。
//! `swap_ctrl_command = true`：操作这台 Mac 时互换 Ctrl 和 Command；默认关闭。
//!
//! `host_key` 是那台电脑的端到端加密公钥（第一次连上时记下，见 `airhand_link::controller` 的"端到端加密"）：
//! 之后只认它，对不上就警告。是公钥，不用加密。
//!
//! 控制码能直接控制那台电脑，相当于钥匙：
//! * Windows：config.toml 在安装目录里，本机的所有账户都能读，所以 `code` 用**当前用户**的 DPAPI 加密，
//!   别的账户、别的电脑都解不开。解不开的（别的账户保存的）原样保留，不显示；
//! * macOS / Linux：文件在用户自己的目录里，权限 600（见 [`crate::config`]），`code` 直接写 6 位数字。
//!
//! 手动添加时 `code` 写 6 位数字在所有平台上都可以。

use airhand_proto::session::{Codec, QualitySettings};
use airhand_proto::signal::ResumeToken;
use anyhow::Result;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use toml_edit::{Datetime, InlineTable, Item, Table, Value};
use tracing::warn;

/// 每个账户最多保存多少台（控制台也按这个数截断）
pub const MAX: usize = 50;
/// 文件里最多多少项（含 Windows 上别的账户保存的）
pub const MAX_IN_FILE: usize = 200;
/// 名称等文字的长度上限（字符）
const MAX_TEXT: usize = 200;
/// 加密后的 `code` 的长度上限
const MAX_CODE: usize = 1024;

static ACCOUNT_DEVICE_LOCK: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));

/// 一台设备。和控制台之间是 JSON（camelCase）；`code` 在内存里是 6 位数字，写进文件之前才加密（[`seal`]）
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Device {
    pub code: String,
    /// 用户起的名字（为空时显示对方的设备名）
    #[serde(default)]
    pub alias: Option<String>,
    /// 对方的设备名
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub os: String,
    /// 重连凭证：对方不在线时等它上线，不算猜码
    #[serde(default)]
    pub resume: Option<ResumeToken>,
    /// 对方的端到端加密公钥（64 位十六进制）
    #[serde(default)]
    pub host_key: Option<String>,
    /// 最后一次连接的时间（Unix 毫秒）
    #[serde(default)]
    pub last_used: i64,
    /// 上次用的画质
    #[serde(default)]
    pub quality: Option<QualitySettings>,
    /// 上次用的鼠标模式："desktop" / "game"，`None` 是自动（不认识的也当自动，见 [`mouse_mode`]）
    #[serde(default)]
    pub mouse: Option<String>,
    #[serde(default)]
    pub swap_ctrl_command: bool,
    /// 所属中转服务器（规范化 `host:port`），空表示兼容旧配置
    #[serde(default)]
    pub server: Option<String>,
    /// 设备分组名（空表示未分组，随账号 / WebDAV 跨端同步）
    #[serde(default)]
    pub group: Option<String>,
}

/// 认识的鼠标模式（自动是默认，不记）
fn mouse_mode(s: &str) -> Option<&'static str> {
    match s.trim() {
        "desktop" => Some("desktop"),
        "game" => Some("game"),
        _ => None,
    }
}

/// 6 位数字、不以 0 开头（与 airhand_proto::parse_code 相同）
pub fn valid_code(code: &str) -> bool {
    code.len() == 6 && code.bytes().all(|b| b.is_ascii_digit()) && !code.starts_with('0')
}

/// Direct endpoints must come from a paired session. A six-digit relay code
/// remains valid for older entries that predate saved host keys.
fn valid_target(device: &Device) -> bool {
    valid_code(&device.code)
        || (device.code.len() <= 260
            && device.host_key.as_deref().and_then(host_key).is_some()
            && airhand_link::invite::normalize_addr(&device.code).is_ok())
}

fn clip(s: &str) -> String {
    s.trim().chars().take(MAX_TEXT).collect()
}

/// 整理控制台发来的列表：去掉无效的、重复的（按 code 与 host_key 去重合并），按最后连接时间排序，最多 [`MAX`] 台
pub fn normalize(mut list: Vec<Device>) -> Vec<Device> {
    list.retain(valid_target);
    list.sort_by_key(|d| std::cmp::Reverse(d.last_used));
    for d in &mut list {
        d.server = d
            .server
            .as_deref()
            .and_then(|s| airhand_link::invite::normalize_addr(s).ok());
        d.name = clip(&d.name);
        d.os = clip(&d.os);
        d.alias = d.alias.as_deref().map(clip).filter(|a| !a.is_empty());
        d.group = d.group.as_deref().map(clip).filter(|g| !g.is_empty());
        d.host_key = d.host_key.as_deref().and_then(host_key);
        if !valid_code(&d.code) || d.resume == Some([0; 16]) {
            d.resume = None;
        }
        d.mouse = d.mouse.as_deref().and_then(mouse_mode).map(Into::into);
    }
    let mut out: Vec<Device> = Vec::with_capacity(list.len().min(MAX));
    for d in list {
        let dup_idx = out.iter().position(|prev| {
            (prev.server == d.server && prev.code == d.code)
                || (prev.server == d.server
                    && prev.host_key.is_some()
                    && prev.host_key == d.host_key)
        });
        if let Some(idx) = dup_idx {
            let prev = &mut out[idx];
            if !valid_code(&prev.code) && valid_code(&d.code) {
                prev.code = d.code;
                prev.resume = d.resume;
            }
            if prev.alias.is_none() {
                prev.alias = d.alias;
            }
            if prev.group.is_none() {
                prev.group = d.group;
            }
            if prev.name.is_empty() {
                prev.name = d.name;
            }
            if prev.os.is_empty() {
                prev.os = d.os;
            }
            if prev.resume.is_none() {
                prev.resume = d.resume;
            }
            if prev.quality.is_none() {
                prev.quality = d.quality;
            }
            if prev.mouse.is_none() {
                prev.mouse = d.mouse;
            }
            if prev.host_key.is_none() {
                prev.host_key = d.host_key;
            }
        } else {
            out.push(d);
            if out.len() >= MAX {
                break;
            }
        }
    }
    out
}

/// 64 位十六进制的公钥（小写）；不像样的不要
fn host_key(s: &str) -> Option<String> {
    let k = s.trim().to_ascii_lowercase();
    airhand_link::secure::unhex32(&k).map(|_| k)
}

// ───────────────────────────── 读 ─────────────────────────────

/// 配置文件里本账户的设备（文件不存在、没有设备时为空）
pub fn load() -> Vec<Device> {
    let Some(text) = crate::config::read_text() else {
        return Vec::new();
    };
    let Ok(doc) = text.parse::<toml_edit::DocumentMut>() else {
        warn!("config.toml isn't valid TOML, can't read the saved devices");
        return Vec::new();
    };
    let list = entries(&doc).into_iter().filter_map(open).collect();
    normalize(list)
}

/// Read the active Yunshu account's local device list. Signed-in account data is
/// stored separately from the legacy, device-wide config so account switches
/// cannot expose or overwrite another account's saved devices.
pub fn load_for_account(user_id: &str) -> Vec<Device> {
    let Ok(_guard) = ACCOUNT_DEVICE_LOCK.lock() else {
        return Vec::new();
    };
    let Some(path) = account_devices_path(user_id) else {
        return Vec::new();
    };
    if path.exists() {
        return read_account_devices(&path);
    }

    let Some(base_dir) = account_devices_dir() else {
        return Vec::new();
    };
    // Claim the old shared list before copying it. The marker and source are
    // retained so a failed write can be retried without assigning it elsewhere.
    let owner_path = base_dir.join("legacy-device-owner");
    if !claim_legacy_device_owner_at(&owner_path, user_id).unwrap_or(false) {
        return Vec::new();
    }
    let legacy = load();
    if legacy.is_empty() {
        return Vec::new();
    }
    if save_account_devices_locked(&path, &legacy).is_err() {
        warn!("could not migrate legacy saved devices into account storage");
        return Vec::new();
    }
    read_account_devices(&path)
}

/// Persist one account's device list without touching any other account's data.
pub fn save_for_account(user_id: &str, devices: &[Device]) -> Result<()> {
    let _guard = ACCOUNT_DEVICE_LOCK
        .lock()
        .map_err(|_| anyhow::anyhow!("account device store lock is unavailable"))?;
    let path = account_devices_path(user_id)
        .ok_or_else(|| anyhow::anyhow!("cannot resolve account device storage directory"))?;
    save_account_devices_locked(&path, devices)
}

fn account_devices_dir() -> Option<PathBuf> {
    Some(dirs::config_dir()?.join("airhand").join("accounts"))
}

fn account_devices_path(user_id: &str) -> Option<PathBuf> {
    Some(account_devices_path_in(&account_devices_dir()?, user_id))
}

fn account_devices_path_in(base_dir: &Path, user_id: &str) -> PathBuf {
    base_dir.join(format!("devices-{}.json", account_key(user_id)))
}

fn account_key(user_id: &str) -> String {
    Sha256::digest(user_id.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn claim_legacy_device_owner_at(marker_path: &Path, user_id: &str) -> Result<bool> {
    use std::io::Write;

    let owner = account_key(user_id);
    if let Ok(existing) = std::fs::read_to_string(marker_path) {
        return Ok(existing.trim() == owner);
    }

    let parent = marker_path
        .parent()
        .ok_or_else(|| anyhow::anyhow!("legacy device migration marker path is invalid"))?;
    std::fs::create_dir_all(parent)?;
    let mut options = std::fs::OpenOptions::new();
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

fn read_account_devices(path: &Path) -> Vec<Device> {
    let Some(text) = std::fs::read_to_string(path).ok() else {
        return Vec::new();
    };
    let Ok(stored) = serde_json::from_str::<Vec<Device>>(&text) else {
        warn!("account device file is invalid JSON");
        return Vec::new();
    };
    normalize(stored.into_iter().filter_map(open).collect())
}

fn save_account_devices_locked(path: &Path, devices: &[Device]) -> Result<()> {
    let Some(parent) = path.parent() else {
        anyhow::bail!("account device storage directory is unavailable");
    };
    std::fs::create_dir_all(parent)?;
    let sealed = normalize(devices.to_vec())
        .into_iter()
        .map(seal)
        .collect::<Result<Vec<_>>>()?;
    let data = serde_json::to_vec(&sealed)?;
    write_atomic(path, &data)
}

fn write_atomic(path: &Path, data: &[u8]) -> Result<()> {
    let Some(parent) = path.parent() else {
        anyhow::bail!("storage directory is unavailable");
    };
    std::fs::create_dir_all(parent)?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, data)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
    }
    if std::fs::rename(&tmp, path).is_err() {
        if path.exists() {
            std::fs::remove_file(path)?;
        }
        std::fs::rename(&tmp, path)?;
    }
    Ok(())
}

/// 文件里的所有项（`code` 还没解密）
pub fn entries(doc: &toml_edit::DocumentMut) -> Vec<Device> {
    let Some(arr) = doc.get("device").and_then(Item::as_array_of_tables) else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(from_table)
        .take(MAX_IN_FILE)
        .collect()
}

fn from_table(t: &Table) -> Option<Device> {
    let str_of = |k: &str| {
        t.get(k)
            .and_then(Item::as_str)
            .map(clip)
            .unwrap_or_default()
    };
    let code = t.get("code")?.as_str()?.trim().to_string();
    if code.is_empty() || code.len() > MAX_CODE {
        return None;
    }
    let alias = str_of("alias");
    let group = str_of("group");
    Some(Device {
        code,
        alias: (!alias.is_empty()).then_some(alias),
        name: str_of("name"),
        os: str_of("os"),
        resume: t
            .get("resume")
            .and_then(Item::as_str)
            .and_then(|s| STANDARD.decode(s.trim()).ok())
            .and_then(|b| ResumeToken::try_from(b.as_slice()).ok()),
        last_used: match t.get("last_used") {
            Some(Item::Value(Value::Datetime(d))) => to_millis(d.value()).unwrap_or(0),
            Some(Item::Value(Value::Integer(i))) => *i.value(),
            _ => 0,
        },
        quality: t.get("quality").and_then(quality_from),
        mouse: t
            .get("mouse")
            .and_then(Item::as_str)
            .and_then(mouse_mode)
            .map(Into::into),
        swap_ctrl_command: t.get("swap_ctrl_command").and_then(Item::as_bool) == Some(true),
        host_key: t.get("host_key").and_then(Item::as_str).and_then(host_key),
        server: t
            .get("server")
            .and_then(Item::as_str)
            .and_then(|s| airhand_link::invite::normalize_addr(s).ok()),
        group: (!group.is_empty()).then_some(group),
    })
}

fn quality_from(item: &Item) -> Option<QualitySettings> {
    let t = item.as_table_like()?;
    let int = |k: &str| t.get(k).and_then(Item::as_integer);
    // 和界面的 JSON 一样的名字（"h264"）；之前的版本写的是 "H264"，也认
    let codec = Codec::from_name(&t.get("codec").and_then(Item::as_str)?.to_ascii_lowercase())?;
    Some(QualitySettings {
        fps: u8::try_from(int("fps")?)
            .ok()
            .filter(|f| (1..=QualitySettings::MAX_FPS).contains(f))?,
        bitrate_kbps: u32::try_from(int("bitrate_kbps")?).ok()?,
        max_short: u16::try_from(int("max_short")?).ok()?,
        adaptive: t.get("adaptive").and_then(Item::as_bool)?,
        codec,
        // 画不画光标跟着鼠标模式走（上面的 `mouse`），不算画质
        draw_cursor: false,
        hdr: t.get("hdr").and_then(Item::as_bool).unwrap_or(false),
    })
}

/// 控制码和已配对的直连地址可以是明文，Windows 保存时统一用 DPAPI 加密。
/// 解不开（别的账户保存的、坏了的）返回 `None`
fn open(mut d: Device) -> Option<Device> {
    if !valid_target(&d) {
        d.code = crate::config::secret::open_device_code(&d.code).ok()?;
        if !valid_target(&d) {
            return None;
        }
    }
    Some(d)
}

// ───────────────────────────── 写 ─────────────────────────────

/// 准备写进文件的完整列表：本账户的设备（`code` 加密后），Windows 上再加上文件里别的账户的设备（原样）
pub fn for_file(mine: Vec<Device>) -> Result<Vec<Device>> {
    let mine = normalize(mine);
    let mut out = Vec::with_capacity(mine.len());
    for d in &mine {
        out.push(seal(d.clone())?);
    }
    // 别的账户保存的（本账户解不开）原样保留；本账户的以控制台发来的为准（删掉的就不要了）
    #[cfg(windows)]
    if let Some(doc) =
        crate::config::read_text().and_then(|t| t.parse::<toml_edit::DocumentMut>().ok())
    {
        out.extend(
            entries(&doc)
                .into_iter()
                .filter(|e| open(e.clone()).is_none()),
        );
    }
    out.truncate(MAX_IN_FILE);
    Ok(out)
}

fn seal(mut d: Device) -> Result<Device> {
    d.code = crate::config::secret::seal_device_code(&d.code)?;
    Ok(d)
}

/// 写进 config.toml 的一项。文字太长、`code` 不像样的直接丢掉（Windows 上这份列表来自命名管道，要再检查一遍）
pub fn to_table(d: &Device) -> Option<Table> {
    let code = d.code.trim();
    if code.is_empty() || code.len() > MAX_CODE || code.contains(['\n', '\r']) {
        return None;
    }
    let mut t = Table::new();
    t["code"] = toml_edit::value(code);
    t["name"] = toml_edit::value(clip(&d.name));
    if let Some(a) = d.alias.as_deref().map(clip).filter(|a| !a.is_empty()) {
        t["alias"] = toml_edit::value(a);
    }
    if let Some(g) = d.group.as_deref().map(clip).filter(|g| !g.is_empty()) {
        t["group"] = toml_edit::value(g);
    }
    if !d.os.trim().is_empty() {
        t["os"] = toml_edit::value(clip(&d.os));
    }
    if let Some(dt) = from_millis(d.last_used) {
        t["last_used"] = toml_edit::value(dt);
    }
    if let Some(q) = &d.quality {
        let mut it = InlineTable::new();
        it.insert("fps", i64::from(q.fps).into());
        it.insert("bitrate_kbps", i64::from(q.bitrate_kbps).into());
        it.insert("max_short", i64::from(q.max_short).into());
        it.insert("adaptive", q.adaptive.into());
        it.insert("codec", q.codec.or_h264().name().unwrap_or("h264").into());
        t["quality"] = toml_edit::value(it);
    }
    if let Some(m) = d.mouse.as_deref().and_then(mouse_mode) {
        t["mouse"] = toml_edit::value(m);
    }
    if d.swap_ctrl_command {
        t["swap_ctrl_command"] = toml_edit::value(true);
    }
    if let Some(r) = &d.resume {
        t["resume"] = toml_edit::value(STANDARD.encode(r));
    }
    if let Some(k) = d.host_key.as_deref().and_then(host_key) {
        t["host_key"] = toml_edit::value(k);
    }
    if let Some(srv) = d
        .server
        .as_deref()
        .and_then(|s| airhand_link::invite::normalize_addr(s).ok())
    {
        t["server"] = toml_edit::value(srv);
    }
    Some(t)
}

// ───────────────────────────── 时间 ─────────────────────────────
// last_used 写成 TOML 的日期时间（UTC），人也看得懂。不为这点功能引入日期库：公历换算用的是
// Howard Hinnant 的 days_from_civil / civil_from_days

pub(crate) fn to_millis(d: &Datetime) -> Option<i64> {
    let date = d.date?;
    let (y, m, day) = (
        i64::from(date.year),
        i64::from(date.month),
        i64::from(date.day),
    );
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let (h, min, s) = d.time.map_or((0, 0, 0), |t| {
        (
            i64::from(t.hour),
            i64::from(t.minute),
            i64::from(t.second.unwrap_or(0)),
        )
    });
    let offset_min = match d.offset {
        Some(toml_edit::Offset::Custom { minutes }) => i64::from(minutes),
        _ => 0,
    };
    Some(((days * 24 + h) * 60 + min - offset_min) * 60_000 + s * 1000)
}

pub(crate) fn from_millis(ms: i64) -> Option<Datetime> {
    if ms <= 0 {
        return None;
    }
    let secs = ms.div_euclid(1000);
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    Some(Datetime {
        date: Some(toml_edit::Date {
            year: u16::try_from(year).ok()?,
            month: month as u8,
            day: day as u8,
        }),
        time: Some(toml_edit::Time {
            hour: (rem / 3600) as u8,
            minute: (rem / 60 % 60) as u8,
            second: Some((rem % 60) as u8),
            nanosecond: None,
        }),
        offset: Some(toml_edit::Offset::Z),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(code: &str, last_used: i64) -> Device {
        Device {
            code: code.into(),
            alias: None,
            name: format!("PC-{code}"),
            os: "Windows 11".into(),
            resume: Some([7; 16]),
            last_used,
            quality: Some(QualitySettings {
                fps: 60,
                bitrate_kbps: 8000,
                max_short: 1080,
                adaptive: true,
                codec: Codec::H265,
                draw_cursor: false,
                hdr: false,
            }),
            mouse: Some("game".into()),
            swap_ctrl_command: true,
            host_key: Some("ab".repeat(32)),
            server: None,
            group: None,
        }
    }

    #[test]
    fn account_device_files_are_isolated() {
        let dir = tempfile::tempdir().unwrap();
        let path_a = account_devices_path_in(dir.path(), "account-a");
        let path_b = account_devices_path_in(dir.path(), "account-b");

        save_account_devices_locked(&path_a, &[device("111111", 1)]).unwrap();
        save_account_devices_locked(&path_b, &[device("222222", 2)]).unwrap();

        assert_eq!(
            read_account_devices(&path_a)
                .iter()
                .map(|d| d.code.as_str())
                .collect::<Vec<_>>(),
            ["111111"]
        );
        assert_eq!(
            read_account_devices(&path_b)
                .iter()
                .map(|d| d.code.as_str())
                .collect::<Vec<_>>(),
            ["222222"]
        );
    }

    #[test]
    fn legacy_device_list_is_claimed_once_and_owner_can_retry() {
        let directory = tempfile::tempdir().unwrap();
        let marker_path = directory
            .path()
            .join("accounts")
            .join("legacy-device-owner");

        assert!(claim_legacy_device_owner_at(&marker_path, "first-account").unwrap());
        assert!(claim_legacy_device_owner_at(&marker_path, "first-account").unwrap());
        assert!(!claim_legacy_device_owner_at(&marker_path, "second-account").unwrap());
        assert_eq!(
            std::fs::read_to_string(marker_path).unwrap(),
            account_key("first-account")
        );
    }

    #[test]
    fn concurrent_accounts_cannot_both_claim_the_legacy_device_list() {
        let directory = tempfile::tempdir().unwrap();
        let marker_path = directory
            .path()
            .join("accounts")
            .join("legacy-device-owner");
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
        let first_path = marker_path.clone();
        let first_barrier = barrier.clone();
        let first = std::thread::spawn(move || {
            first_barrier.wait();
            claim_legacy_device_owner_at(&first_path, "first-account").unwrap()
        });
        let second_path = marker_path.clone();
        let second_barrier = barrier.clone();
        let second = std::thread::spawn(move || {
            second_barrier.wait();
            claim_legacy_device_owner_at(&second_path, "second-account").unwrap()
        });
        let first_claimed = first.join().unwrap();
        let second_claimed = second.join().unwrap();

        assert_ne!(first_claimed, second_claimed);
        let winner = if first_claimed {
            ("first-account", "second-account")
        } else {
            ("second-account", "first-account")
        };
        assert_eq!(
            std::fs::read_to_string(&marker_path).unwrap(),
            account_key(winner.0)
        );
        assert!(claim_legacy_device_owner_at(&marker_path, winner.0).unwrap());
        assert!(!claim_legacy_device_owner_at(&marker_path, winner.1).unwrap());
    }

    #[test]
    fn datetime_roundtrip() {
        for ms in [1_000, 951_782_400_000, 1_762_597_230_000, 4_102_444_799_000] {
            let dt = from_millis(ms).unwrap();
            assert_eq!(to_millis(&dt), Some(ms), "{dt}");
        }
        assert_eq!(
            from_millis(1_762_597_230_000).unwrap().to_string(),
            "2025-11-08T10:20:30Z"
        );
        // 别的时区写的也认
        let dt: Datetime = "2025-11-08T18:20:30+08:00".parse().unwrap();
        assert_eq!(to_millis(&dt), Some(1_762_597_230_000));
        assert_eq!(from_millis(0), None);
    }

    #[test]
    fn table_roundtrip() {
        let mut d = device("482913", 1_762_597_230_000);
        d.alias = Some("设计部".into());
        let t = to_table(&d).unwrap();
        assert_eq!(from_table(&t), Some(d.clone()));
        // 没有可选项的也行
        let bare = Device {
            alias: None,
            os: String::new(),
            resume: None,
            quality: None,
            mouse: None,
            swap_ctrl_command: false,
            last_used: 0,
            host_key: None,
            ..d.clone()
        };
        let bare_table = to_table(&bare).unwrap();
        assert!(!bare_table.contains_key("swap_ctrl_command"));
        assert_eq!(from_table(&bare_table), Some(bare));
        assert!(t.to_string().contains("mouse = \"game\""));
        // 自动（默认）和不认识的鼠标模式不写进文件，读回来是自动
        for m in ["auto", "warp"] {
            let other = Device {
                mouse: Some(m.into()),
                ..d.clone()
            };
            let t = to_table(&other).unwrap();
            assert!(!t.to_string().contains("mouse"), "{m}");
            assert_eq!(from_table(&t).unwrap().mouse, None);
            assert_eq!(normalize(vec![other])[0].mouse, None);
        }
    }

    #[test]
    fn hand_written_entries() {
        let doc: toml_edit::DocumentMut = r#"
[[device]]
code = "123456"

[[device]]
code = "654321"
name = "Mac"
last_used = 2026-01-02T03:04:05Z
quality = { fps = 999, bitrate_kbps = 1, max_short = 0, adaptive = true, codec = "H264" }

[[device]]
code = "777777"
quality = { fps = 30, bitrate_kbps = 4000, max_short = 720, adaptive = false, codec = "H265" }

[[device]]
name = "no code"
"#
        .parse()
        .unwrap();
        let list = entries(&doc);
        assert_eq!(list.len(), 3);
        assert_eq!(list[0].code, "123456");
        assert_eq!(list[1].name, "Mac");
        assert!(list[1].last_used > 0);
        // 帧率超出范围：画质整个不要，用控制台的默认
        assert_eq!(list[1].quality, None);
        assert_eq!(list[2].quality.map(|q| q.codec), Some(Codec::H265));
        assert!(list.into_iter().all(|d| open(d).is_some()));
    }

    #[test]
    fn normalize_dedups_sorts_and_caps() {
        let mut list: Vec<Device> = (0..60)
            .map(|i| Device {
                host_key: Some(format!("{:064x}", 100_000 + i)),
                ..device(&format!("{}", 100_000 + i), i)
            })
            .collect();
        list.push(Device {
            host_key: Some(format!("{:064x}", 100_059)),
            ..device("100059", 1_000)
        });
        // 相同 host_key 不同控制码的同一主机也会自动去重合并
        list.push(Device {
            host_key: Some(format!("{:064x}", 100_059)),
            alias: Some("工作站".into()),
            ..device("299999", 500)
        });
        list.push(device("012345", 5));
        list.push(device("12345", 5));
        let out = normalize(list);
        assert_eq!(out.len(), MAX);
        assert_eq!(out[0].code, "100059");
        assert_eq!(out[0].last_used, 1_000);
        assert_eq!(out[0].alias.as_deref(), Some("工作站"));
        assert!(out.iter().all(|d| valid_code(&d.code)));
    }

    #[test]
    fn paired_direct_targets_roundtrip_and_keep_the_relay_token() {
        for addr in [
            "office.ts.net:4434",
            "192.168.1.5:4455",
            "[fd7a:115c:a1e0::2]:4434",
        ] {
            let d = device(addr, 2_000);
            let sealed = seal(d.clone()).unwrap();
            assert_eq!(
                open(from_table(&to_table(&sealed).unwrap()).unwrap()),
                Some(d.clone())
            );
            let mut coded = device("482913", 1_000);
            coded.resume = Some([3; 16]);
            let list = normalize(vec![d.clone(), coded]);
            assert_eq!(list.len(), 1);
            assert_eq!(list[0].code, "482913");
            assert_eq!(list[0].resume, Some([3; 16]));
            assert_eq!(list[0].last_used, 2_000);
            assert!(
                normalize(vec![Device {
                    host_key: None,
                    ..d
                }])
                .is_empty()
            );
        }
        assert!(normalize(vec![device("invalid:99999", 1)]).is_empty());
    }

    /// 加密过的 code 写进文件、再读回来能解开（Windows：DPAPI；其它平台：原样）。时间只保存到秒
    #[test]
    fn sealed_code_roundtrip() {
        let d = device("482913", 1_762_597_230_000);
        let sealed = seal(d.clone()).unwrap();
        #[cfg(windows)]
        assert_ne!(sealed.code, "482913");
        let back = from_table(&to_table(&sealed).unwrap()).unwrap();
        assert_eq!(open(back), Some(d));
        // 坏了的解不开：不显示（Windows 上原样保留）
        let broken = Device {
            code: "AAAA".into(),
            ..device("482913", 1)
        };
        assert_eq!(open(broken), None);
    }
}
