//! Ed25519 无状态中转票据签发（[`TicketAuthority`]）与边缘本地验签（[`TicketVerifier`]）（M2）。
//!
//! * 控制面（`signal` / `hybrid`）持有 Ed25519 私钥，按 `RelayTicketPayload::signing_bytes()` 签发 60 秒短效票据；
//! * 边缘节点（`relay`）仅需配置 32 字节公钥（`AIRHAND_TICKET_PUBKEY_HEX`），无需任何 SQLite 或回源查库，
//!   在本地 ~40µs 内完成 Ed25519 验签、过期检查、目标节点匹配与防重放/单调 `relay_epoch` 校验。

use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use airhand_proto::Role;
use airhand_proto::relay_fabric::{
    DEFAULT_TICKET_TTL_SECS, RelayRoute, RelayTicket, RelayTicketPayload,
};
use anyhow::{Context, Result, bail};
use ring::rand::SystemRandom;
use ring::signature::{self, Ed25519KeyPair, KeyPair, UnparsedPublicKey};

/// 允许的节点间轻微时钟偏差（秒）
const CLOCK_SKEW_SECS: u64 = 15;
/// 防重放表的最大保留容量（超出时按过期时间裁剪）
const MAX_REPLAY_ENTRIES: usize = 65_536;

/// 控制面票据签发器（持有 Ed25519 私钥）
pub struct TicketAuthority {
    keypair: Ed25519KeyPair,
    pubkey: [u8; 32],
}

impl std::fmt::Debug for TicketAuthority {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TicketAuthority")
            .field("pubkey", &self.public_key_hex())
            .finish()
    }
}

impl TicketAuthority {
    /// 生成内存随机 Ed25519 密钥对（测试或临时节点用）
    pub fn generate() -> Result<Self> {
        let rng = SystemRandom::new();
        let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng)
            .map_err(|_| anyhow::anyhow!("failed to generate Ed25519 ticket keypair"))?;
        Self::from_pkcs8(pkcs8.as_ref())
    }

    /// 从 32 字节原始种子（64 位十六进制）确定性构造密钥对（便于多协调器 Active-Active 共享同一签发密钥）
    pub fn from_seed_hex(hex: &str) -> Result<Self> {
        let seed = parse_hex_32(hex).context("invalid AIRHAND_TICKET_SEED_HEX")?;
        let keypair = Ed25519KeyPair::from_seed_unchecked(&seed)
            .map_err(|_| anyhow::anyhow!("invalid Ed25519 seed"))?;
        let pubkey: [u8; 32] = keypair
            .public_key()
            .as_ref()
            .try_into()
            .context("unexpected Ed25519 public key length")?;
        Ok(Self { keypair, pubkey })
    }

    /// 从 PKCS#8 文件加载密钥对；文件不存在时自动生成并持久化（0600 权限）
    pub fn load_or_generate(path: &Path) -> Result<Self> {
        if path.exists() {
            let bytes = std::fs::read(path)
                .with_context(|| format!("failed to read ticket key at {}", path.display()))?;
            return Self::from_pkcs8(&bytes);
        }
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent).with_context(|| {
                format!("failed to create ticket key dir {}", parent.display())
            })?;
        }
        let rng = SystemRandom::new();
        let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng)
            .map_err(|_| anyhow::anyhow!("failed to generate Ed25519 ticket keypair"))?;
        std::fs::write(path, pkcs8.as_ref())
            .with_context(|| format!("failed to write ticket key to {}", path.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
        }
        Self::from_pkcs8(pkcs8.as_ref())
    }

    fn from_pkcs8(bytes: &[u8]) -> Result<Self> {
        let keypair = Ed25519KeyPair::from_pkcs8_maybe_unchecked(bytes)
            .map_err(|_| anyhow::anyhow!("invalid Ed25519 PKCS#8 ticket key"))?;
        let pubkey: [u8; 32] = keypair
            .public_key()
            .as_ref()
            .try_into()
            .context("unexpected Ed25519 public key length")?;
        Ok(Self { keypair, pubkey })
    }

    #[allow(dead_code)]
    pub fn public_key_bytes(&self) -> [u8; 32] {
        self.pubkey
    }

    pub fn public_key_hex(&self) -> String {
        format_hex_32(&self.pubkey)
    }

    /// 构造与本签发器配套的本地验签器
    pub fn verifier(&self) -> TicketVerifier {
        TicketVerifier::new(self.pubkey)
    }

    /// 签发单张票据
    pub fn sign(&self, payload: RelayTicketPayload) -> RelayTicket {
        let msg = payload.signing_bytes();
        let sig_raw = self.keypair.sign(&msg);
        let mut sig = [0u8; 64];
        sig.copy_from_slice(sig_raw.as_ref());
        RelayTicket { payload, sig }
    }

    /// 为一次会话或热迁移一次性签发 `(host_ticket, ctrl_ticket)` 成对票据
    pub fn issue_pair(
        &self,
        session_id: u64,
        relay_epoch: u32,
        route: RelayRoute,
        max_kbps: u32,
        ttl_secs: u64,
    ) -> (RelayTicket, RelayTicket) {
        let ttl = if ttl_secs == 0 {
            DEFAULT_TICKET_TTL_SECS
        } else {
            ttl_secs
        };
        let expires_unix_s = unix_now_s().saturating_add(ttl);
        let (host_relay, host_peer) = route.relay_for(Role::Host);
        let (ctrl_relay, ctrl_peer) = route.relay_for(Role::Controller);

        let host_ticket = self.sign(RelayTicketPayload {
            session_id,
            relay_epoch,
            relay_id: host_relay,
            peer_relay_id: host_peer,
            role: Role::Host,
            max_kbps,
            expires_unix_s,
        });
        let ctrl_ticket = self.sign(RelayTicketPayload {
            session_id,
            relay_epoch,
            relay_id: ctrl_relay,
            peer_relay_id: ctrl_peer,
            role: Role::Controller,
            max_kbps,
            expires_unix_s,
        });
        (host_ticket, ctrl_ticket)
    }
}

/// 票据校验失败原因
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TicketError {
    WrongRelay { expected: u16, got: u16 },
    Expired,
    InvalidSignature,
    StaleOrReplayedEpoch { last_epoch: u32, got_epoch: u32 },
}

impl std::fmt::Display for TicketError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::WrongRelay { expected, got } => {
                write!(f, "ticket is for relay {got}, not this relay ({expected})")
            }
            Self::Expired => write!(f, "relay ticket has expired"),
            Self::InvalidSignature => write!(f, "invalid Ed25519 ticket signature"),
            Self::StaleOrReplayedEpoch {
                last_epoch,
                got_epoch,
            } => write!(
                f,
                "stale or replayed relay_epoch {got_epoch} (already saw {last_epoch})"
            ),
        }
    }
}

impl std::error::Error for TicketError {}

/// 边缘中转无状态本地验签器（仅持有 32 字节 Ed25519 公钥 + 有界防重放表）
pub struct TicketVerifier {
    pubkey: [u8; 32],
    /// `(session_id, role_byte) -> (max_seen_epoch, expires_unix_s)`
    seen: Mutex<HashMap<(u64, u8), (u32, u64)>>,
}

impl std::fmt::Debug for TicketVerifier {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TicketVerifier")
            .field("pubkey", &format_hex_32(&self.pubkey))
            .finish()
    }
}

impl TicketVerifier {
    pub fn new(pubkey: [u8; 32]) -> Self {
        Self {
            pubkey,
            seen: Mutex::default(),
        }
    }

    pub fn from_hex(hex: &str) -> Result<Self> {
        let pubkey = parse_hex_32(hex).context("invalid AIRHAND_TICKET_PUBKEY_HEX")?;
        Ok(Self::new(pubkey))
    }

    pub fn public_key_hex(&self) -> String {
        format_hex_32(&self.pubkey)
    }

    /// 校验票据签名、目标节点、有效期与单调 `relay_epoch`（`expected_relay_id == 0` 时跳过节点号比对）
    pub fn verify(
        &self,
        ticket: &RelayTicket,
        expected_relay_id: u16,
    ) -> std::result::Result<(), TicketError> {
        self.verify_at(ticket, expected_relay_id, unix_now_s())
    }

    pub fn verify_at(
        &self,
        ticket: &RelayTicket,
        expected_relay_id: u16,
        now_unix_s: u64,
    ) -> std::result::Result<(), TicketError> {
        let p = &ticket.payload;
        if expected_relay_id != 0 && p.relay_id != expected_relay_id {
            return Err(TicketError::WrongRelay {
                expected: expected_relay_id,
                got: p.relay_id,
            });
        }
        if now_unix_s > p.expires_unix_s.saturating_add(CLOCK_SKEW_SECS) {
            return Err(TicketError::Expired);
        }
        let msg = p.signing_bytes();
        let peer_pk = UnparsedPublicKey::new(&signature::ED25519, &self.pubkey);
        peer_pk
            .verify(&msg, &ticket.sig)
            .map_err(|_| TicketError::InvalidSignature)?;

        let role_byte = match p.role {
            Role::Host => 0,
            Role::Controller => 1,
            Role::Unknown(v) => v as u8,
        };
        let mut seen = self.seen.lock().unwrap();
        if seen.len() >= MAX_REPLAY_ENTRIES {
            seen.retain(|_, &mut (_, exp)| now_unix_s <= exp.saturating_add(CLOCK_SKEW_SECS));
        }
        let key = (p.session_id, role_byte);
        if let Some(&(last_epoch, _)) = seen.get(&key)
            && p.relay_epoch <= last_epoch
        {
            return Err(TicketError::StaleOrReplayedEpoch {
                last_epoch,
                got_epoch: p.relay_epoch,
            });
        }
        seen.insert(key, (p.relay_epoch, p.expires_unix_s));
        Ok(())
    }
}

pub fn parse_hex_32(s: &str) -> Result<[u8; 32]> {
    let hex: Vec<u8> = s
        .bytes()
        .filter(|b| !b.is_ascii_whitespace() && *b != b':')
        .collect();
    if hex.len() != 64 || !hex.iter().all(u8::is_ascii_hexdigit) {
        bail!("expected 64 hex digits (32 bytes), got {} chars", hex.len());
    }
    let mut out = [0u8; 32];
    for (slot, pair) in out.iter_mut().zip(hex.chunks(2)) {
        *slot = u8::from_str_radix(std::str::from_utf8(pair)?, 16)?;
    }
    Ok(out)
}

pub fn format_hex_32(bytes: &[u8; 32]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn unix_now_s() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ed25519_sign_verify_and_tamper_rejection() {
        let auth = TicketAuthority::generate().unwrap();
        let verifier = TicketVerifier::from_hex(&auth.public_key_hex()).unwrap();
        let (host_t, ctrl_t) = auth.issue_pair(
            42,
            1,
            RelayRoute::BackboneTwoHop {
                host_relay_id: 10,
                ctrl_relay_id: 20,
            },
            30_000,
            60,
        );

        assert_eq!(host_t.payload.relay_id, 10);
        assert_eq!(host_t.payload.peer_relay_id, 20);
        assert_eq!(ctrl_t.payload.relay_id, 20);
        assert_eq!(ctrl_t.payload.peer_relay_id, 10);

        // 正确节点验签通过
        assert!(verifier.verify(&host_t, 10).is_ok());
        assert!(verifier.verify(&ctrl_t, 20).is_ok());

        // 同一 (session_id, role, epoch) 重放必须拒绝
        assert_eq!(
            verifier.verify(&host_t, 10),
            Err(TicketError::StaleOrReplayedEpoch {
                last_epoch: 1,
                got_epoch: 1
            })
        );

        // 篡改负载（例如改 max_kbps）必须验签失败
        let mut tampered = host_t.clone();
        tampered.payload.relay_epoch = 2;
        tampered.payload.max_kbps = 999_999;
        assert_eq!(
            verifier.verify(&tampered, 10),
            Err(TicketError::InvalidSignature)
        );

        // 过期票据必须拒绝
        let (expired_t, _) = auth.issue_pair(99, 1, RelayRoute::SingleHop { relay_id: 5 }, 0, 10);
        let future = expired_t.payload.expires_unix_s + CLOCK_SKEW_SECS + 5;
        assert_eq!(
            verifier.verify_at(&expired_t, 5, future),
            Err(TicketError::Expired)
        );

        // 错误节点 ID 必须拒绝
        assert_eq!(
            verifier.verify(&expired_t, 6),
            Err(TicketError::WrongRelay {
                expected: 6,
                got: 5
            })
        );
    }

    #[test]
    fn deterministic_seed_matches_across_coordinators() {
        let seed = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        let coord1 = TicketAuthority::from_seed_hex(seed).unwrap();
        let coord2 = TicketAuthority::from_seed_hex(seed).unwrap();
        assert_eq!(coord1.public_key_hex(), coord2.public_key_hex());

        let (t1, _) = coord1.issue_pair(77, 3, RelayRoute::SingleHop { relay_id: 1 }, 0, 60);
        let edge = coord2.verifier();
        assert!(edge.verify(&t1, 1).is_ok());
    }
}
