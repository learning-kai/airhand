//! 可安全分享给朋友的配置文本编解码（`airhand-cfg://v1/<base64url>`）。
//!
//! **第一性原理安全底线（Default-Deny 白名单）**：
//! - 本模块的数据结构仅包含可公开复用的通用配置字段（中转服务器列表、ScanDrop 公共地址、通用画质/触控偏好）；
//! - 任何能操控本机或暴露隐私的字段（本机控制码、密钥、配对码、已配对设备、设备列表、WebDAV 账密/路径、解锁凭据）
//!   在类型系统层面**根本不存在于本结构中**，从而在编译期杜绝导出泄漏；
//! - 导入时采用严格校验 + 范围钳制 + 原子校验：任何截断、乱码、超长或非法版本文本均直接报错，绝不污染本地配置。

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::invite::{normalize_addr, normalize_fingerprint, sanitize_name};

/// 分享配置文本前缀（版本化，单行紧凑，适配微信/IM 复制粘贴不折行）
pub const SHARE_PREFIX: &str = "airhand-cfg://v1/";
/// 当前支持的配置文本格式版本号
pub const SHARE_VERSION: u32 = 1;
/// 单条分享文本最大长度（16 KiB），防恶意超长输入
pub const MAX_SHARE_LEN: usize = 16 * 1024;
/// 单次最多导入/导出的服务器节点数
pub const MAX_SHARED_SERVERS: usize = 32;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShareCfgError {
    Empty,
    TooLong,
    InvalidPrefix,
    InvalidBase64,
    InvalidUtf8,
    InvalidJson(String),
    UnsupportedVersion(u32),
    InvalidServer(String),
    InvalidScanDropUrl,
    NothingUsable,
}

impl fmt::Display for ShareCfgError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => write!(f, "share config text is empty"),
            Self::TooLong => write!(f, "share config text exceeds maximum size"),
            Self::InvalidPrefix => write!(f, "invalid share config prefix (expected {SHARE_PREFIX})"),
            Self::InvalidBase64 => write!(f, "invalid base64url encoding in share config"),
            Self::InvalidUtf8 => write!(f, "share config payload is not valid UTF-8"),
            Self::InvalidJson(e) => write!(f, "invalid share config JSON: {e}"),
            Self::UnsupportedVersion(v) => write!(f, "unsupported share config version: {v}"),
            Self::InvalidServer(e) => write!(f, "invalid server entry in share config: {e}"),
            Self::InvalidScanDropUrl => write!(f, "invalid ScanDrop URL (must start with http:// or https://)"),
            Self::NothingUsable => write!(f, "share config contains no usable settings"),
        }
    }
}

impl std::error::Error for ShareCfgError {}

/// 白名单中转服务器条目（不含控制码、密钥与本地 TOFU 记录）
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SharedServer {
    #[serde(default)]
    pub name: String,
    pub addr: String,
    #[serde(default)]
    pub fp: String,
}

/// 白名单 ScanDrop 公共设置（不含任何凭证/Token）
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SharedScanDrop {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

/// 白名单通用体验偏好（跨端复用；缺省字段导入时不覆盖本地）
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SharedPrefs {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub touch_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mute_host_audio: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub av_sync: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_rotate: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_show_keyboard: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_use_virtual_keyboard: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub floating_handle_auto_hide: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tablet_auto_pip: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub three_finger_drag: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub two_finger_swipe_nav: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trackpad_sensitivity: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub touch_scroll_speed: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drop_original_quality: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drop_auto_paste: Option<bool>,
}

impl SharedPrefs {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    fn sanitize(mut self) -> Self {
        const VALID_PRESETS: &[&str] = &[
            "saver", "balanced", "smooth", "hd", "native", "ultra", "extreme",
        ];
        const VALID_TOUCH: &[&str] = &["auto", "trackpad", "touch", "multitouch"];
        self.preset = self
            .preset
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| VALID_PRESETS.contains(&s.as_str()));
        self.touch_mode = self
            .touch_mode
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| VALID_TOUCH.contains(&s.as_str()));
        self.trackpad_sensitivity = self.trackpad_sensitivity.map(|v| v.clamp(50, 200));
        self.touch_scroll_speed = self.touch_scroll_speed.map(|v| v.clamp(25, 300));
        self
    }
}

/// 顶层白名单分享配置对象（未知字段反序列化时自动忽略，不污染本地）
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SharedConfig {
    pub v: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub servers: Vec<SharedServer>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_server: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scandrop: Option<SharedScanDrop>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prefs: Option<SharedPrefs>,
}

impl SharedConfig {
    /// 清洗、规范化并校验白名单配置（导入/导出均必须经过此关口）
    pub fn sanitized(self) -> Result<Self, ShareCfgError> {
        if self.v != SHARE_VERSION {
            return Err(ShareCfgError::UnsupportedVersion(self.v));
        }

        let mut servers = Vec::new();
        for s in self.servers.into_iter().take(MAX_SHARED_SERVERS) {
            let addr = normalize_addr(&s.addr).map_err(|e| ShareCfgError::InvalidServer(e.to_string()))?;
            let fp = normalize_fingerprint(&s.fp).map_err(|e| ShareCfgError::InvalidServer(e.to_string()))?;
            let name = sanitize_name(&s.name).unwrap_or_else(|| addr.clone());
            if !servers.iter().any(|x: &SharedServer| x.addr == addr) {
                servers.push(SharedServer { name, addr, fp });
            }
        }

        let active_server = self
            .active_server
            .as_deref()
            .and_then(|a| normalize_addr(a).ok())
            .filter(|a| servers.iter().any(|s| s.addr == *a))
            .or_else(|| servers.first().map(|s| s.addr.clone()));

        let scandrop = match self.scandrop.and_then(|sd| sd.url) {
            Some(raw) => {
                let u = raw.trim();
                if u.is_empty() {
                    None
                } else if (u.starts_with("https://") || u.starts_with("http://"))
                    && !u.contains('@')
                    && !u.contains('?')
                    && !u.contains('#')
                    && u.len() <= 512
                    && !u.chars().any(char::is_whitespace)
                {
                    Some(SharedScanDrop {
                        url: Some(u.to_string()),
                    })
                } else {
                    return Err(ShareCfgError::InvalidScanDropUrl);
                }
            }
            None => None,
        };

        let prefs = self.prefs.map(SharedPrefs::sanitize).filter(|p| !p.is_empty());

        if servers.is_empty() && scandrop.is_none() && prefs.is_none() {
            return Err(ShareCfgError::NothingUsable);
        }

        Ok(Self {
            v: SHARE_VERSION,
            servers,
            active_server,
            scandrop,
            prefs,
        })
    }

    /// 编码为紧凑的单行 `airhand-cfg://v1/<base64url>` 文本
    pub fn encode(&self) -> Result<String, ShareCfgError> {
        let clean = self.clone().sanitized()?;
        let json = serde_json::to_vec(&clean)
            .map_err(|e| ShareCfgError::InvalidJson(e.to_string()))?;
        let out = format!("{SHARE_PREFIX}{}", base64url_encode(&json));
        if out.len() > MAX_SHARE_LEN {
            return Err(ShareCfgError::TooLong);
        }
        Ok(out)
    }

    /// 解码并严格校验 `airhand-cfg://v1/<base64url>` 文本
    pub fn decode(raw: &str) -> Result<Self, ShareCfgError> {
        // 容忍复制粘贴时混入的首尾空白与中间换行
        let compact: String = raw.chars().filter(|c| !c.is_whitespace()).collect();
        if compact.is_empty() {
            return Err(ShareCfgError::Empty);
        }
        if compact.len() > MAX_SHARE_LEN {
            return Err(ShareCfgError::TooLong);
        }
        let payload = compact
            .strip_prefix(SHARE_PREFIX)
            .ok_or(ShareCfgError::InvalidPrefix)?;
        if payload.is_empty() {
            return Err(ShareCfgError::InvalidBase64);
        }
        let bytes = base64url_decode(payload)?;
        let text = String::from_utf8(bytes).map_err(|_| ShareCfgError::InvalidUtf8)?;
        let parsed: Self = serde_json::from_str(&text)
            .map_err(|e| ShareCfgError::InvalidJson(e.to_string()))?;
        parsed.sanitized()
    }
}

const B64_ENC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

fn base64url_encode(input: &[u8]) -> String {
    let mut out = String::with_capacity((input.len() * 4).div_ceil(3));
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(B64_ENC[((n >> 18) & 63) as usize] as char);
        out.push(B64_ENC[((n >> 12) & 63) as usize] as char);
        if chunk.len() > 1 {
            out.push(B64_ENC[((n >> 6) & 63) as usize] as char);
        }
        if chunk.len() > 2 {
            out.push(B64_ENC[(n & 63) as usize] as char);
        }
    }
    out
}

fn base64url_decode(input: &str) -> Result<Vec<u8>, ShareCfgError> {
    let s = input.trim_end_matches('=');
    if s.len() % 4 == 1 {
        return Err(ShareCfgError::InvalidBase64);
    }
    let mut out = Vec::with_capacity((s.len() * 3) / 4);
    let mut buf: u32 = 0;
    let mut bits: u32 = 0;
    for b in s.bytes() {
        let val = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'-' | b'+' => 62,
            b'_' | b'/' => 63,
            _ => return Err(ShareCfgError::InvalidBase64),
        } as u32;
        buf = (buf << 6) | val;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xff) as u8);
        }
    }
    if bits > 0 && (buf & ((1u32 << bits) - 1)) != 0 {
        return Err(ShareCfgError::InvalidBase64);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_whitespace_tolerance() {
        let fp = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        let cfg = SharedConfig {
            v: 1,
            servers: vec![
                SharedServer {
                    name: "家用节点".into(),
                    addr: "Relay.Example.com:4433".into(),
                    fp: fp.to_uppercase(),
                },
                SharedServer {
                    name: "备用".into(),
                    addr: "203.0.113.10:4433".into(),
                    fp: "".into(),
                },
            ],
            active_server: Some("relay.example.com:4433".into()),
            scandrop: Some(SharedScanDrop {
                url: Some("https://drop.example.com".into()),
            }),
            prefs: Some(SharedPrefs {
                preset: Some("HD".into()),
                trackpad_sensitivity: Some(999), // clamped to 200
                audio: Some(true),
                ..Default::default()
            }),
        };
        let encoded = cfg.encode().unwrap();
        assert!(encoded.starts_with(SHARE_PREFIX));
        // Simulate IM line breaks
        let wrapped = format!("  {}\n{}  ", &encoded[..30], &encoded[30..]);
        let decoded = SharedConfig::decode(&wrapped).unwrap();
        assert_eq!(decoded.servers.len(), 2);
        assert_eq!(decoded.servers[0].addr, "relay.example.com:4433");
        assert_eq!(decoded.servers[0].fp, fp);
        assert_eq!(decoded.prefs.as_ref().unwrap().preset.as_deref(), Some("hd"));
        assert_eq!(decoded.prefs.as_ref().unwrap().trackpad_sensitivity, Some(200));
    }

    #[test]
    fn strips_injected_private_fields_and_rejects_credential_urls() {
        // Adversarial payload injecting private/secret fields
        let raw_json = r#"{
            "v": 1,
            "servers": [{"name": "ok", "addr": "relay.example.com:4433", "fp": "", "code": 123456, "codeSecret": "LEAK"}],
            "webdavPassword": "secret",
            "identity": "deadbeef",
            "paired": [{"key": "abcd"}]
        }"#;
        let token = format!("{SHARE_PREFIX}{}", base64url_encode(raw_json.as_bytes()));
        let decoded = SharedConfig::decode(&token).unwrap();
        let reencoded = decoded.encode().unwrap();
        let raw_back = String::from_utf8(
            base64url_decode(reencoded.strip_prefix(SHARE_PREFIX).unwrap()).unwrap(),
        )
        .unwrap();
        assert!(!raw_back.contains("LEAK"));
        assert!(!raw_back.contains("webdavPassword"));
        assert!(!raw_back.contains("deadbeef"));
        assert!(!raw_back.contains("paired"));

        // Reject ScanDrop URL with embedded credentials (user:pass@host)
        let bad_url = SharedConfig {
            v: 1,
            servers: vec![],
            active_server: None,
            scandrop: Some(SharedScanDrop {
                url: Some("https://user:pass@drop.example.com".into()),
            }),
            prefs: None,
        };
        assert_eq!(bad_url.encode(), Err(ShareCfgError::InvalidScanDropUrl));

        let token_url = SharedConfig {
            v: SHARE_VERSION,
            servers: vec![],
            active_server: None,
            scandrop: Some(SharedScanDrop {
                url: Some("https://drop.example.com/?token=secret123".into()),
            }),
            prefs: None,
        };
        assert_eq!(token_url.encode(), Err(ShareCfgError::InvalidScanDropUrl));
    }

    #[test]
    fn rejects_corrupted_truncated_and_wrong_version() {
        assert_eq!(SharedConfig::decode(""), Err(ShareCfgError::Empty));
        assert_eq!(
            SharedConfig::decode("https://example.com"),
            Err(ShareCfgError::InvalidPrefix)
        );
        assert!(SharedConfig::decode("airhand-cfg://v1/!!!bad!!!").is_err());
        let v99 = format!("{SHARE_PREFIX}{}", base64url_encode(br#"{"v":99}"#));
        assert_eq!(
            SharedConfig::decode(&v99),
            Err(ShareCfgError::UnsupportedVersion(99))
        );
        let empty_cfg = format!("{SHARE_PREFIX}{}", base64url_encode(br#"{"v":1}"#));
        assert_eq!(
            SharedConfig::decode(&empty_cfg),
            Err(ShareCfgError::NothingUsable)
        );
    }
}
