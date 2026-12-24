//! Short-lived material from the authenticated /v1/me response. Only the
//! account service and a local, authenticated app process receive the keys.
//! A remote peer sees a MAC over one specific Noise initiation.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ring::hmac;
use serde::{Deserialize, Serialize};
use tokio::sync::{Mutex as AsyncMutex, watch};

use crate::secure::unhex32;

const MAX_LEASE_TTL_MS: i64 = 150_000;
const REFRESH_MARGIN_MS: i64 = 35_000;
const REFRESH_TIMEOUT: Duration = Duration::from_millis(3_500);
const FORCE_REFRESH_COOLDOWN: Duration = Duration::from_millis(1_500);

#[derive(Clone, Deserialize, Serialize)]
pub struct AccountLease {
    /// Authenticated account identity. It is carried inside the encrypted
    /// controller introduction and is never accepted without the lease MAC.
    #[serde(default)]
    account_id: Option<String>,
    current: String,
    previous: String,
    expires_at: i64,
}

impl std::fmt::Debug for AccountLease {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AccountLease([redacted])")
    }
}

#[derive(Clone)]
enum Refresher {
    Sync(Arc<dyn Fn() + Send + Sync>),
    Signal(Arc<dyn Fn() + Send + Sync>),
}

static ACTIVE: LazyLock<watch::Sender<Option<AccountLease>>> =
    LazyLock::new(|| watch::channel(None).0);
static REQUIRED: AtomicBool = AtomicBool::new(false);
static ACCOUNT_EPOCH: AtomicU64 = AtomicU64::new(0);

pub(crate) fn epoch() -> u64 {
    ACCOUNT_EPOCH.load(Ordering::Acquire)
}
static REFRESHER: LazyLock<Mutex<Option<Refresher>>> = LazyLock::new(Mutex::default);
static REFRESH_GATE: LazyLock<AsyncMutex<Option<(Instant, Option<String>)>>> =
    LazyLock::new(|| AsyncMutex::new(None));

/// Called before starting the controller or host, including the Windows agent.
/// A missing or expired lease must never switch an account build to open mode.
pub fn require_account() {
    REQUIRED.store(true, Ordering::Release);
}

pub fn required() -> bool {
    REQUIRED.load(Ordering::Acquire)
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_millis() as i64)
}

impl AccountLease {
    /// 用服务端 HTTP `Date` 响应头把 `expires_at` 折算到本机时钟，消除端侧时钟偏差导致的租约误判或早过期。
    pub fn anchor_server_clock(mut self, server_now_ms: i64) -> Self {
        self.anchor_server_clock_at(server_now_ms, now_ms());
        self
    }

    fn anchor_server_clock_at(&mut self, server_now_ms: i64, local_now_ms: i64) {
        if let Some(ttl) = self.expires_at.checked_sub(server_now_ms)
            && (1..=MAX_LEASE_TTL_MS).contains(&ttl)
        {
            self.expires_at = local_now_ms.saturating_add(ttl);
        }
    }

    pub fn limit_to(mut self, session_expiry: i64) -> Self {
        self.expires_at = self.expires_at.min(session_expiry);
        self
    }

    /// Return only a bounded, printable account identity suitable for binding
    /// the encrypted introduction to the authenticated lease.
    pub(crate) fn account_id(&self) -> Option<&str> {
        self.keys(now_ms())?;
        let id = self.account_id.as_deref()?;
        (1..=256)
            .contains(&id.len())
            .then_some(())
            .filter(|_| !id.chars().any(char::is_control))
            .map(|_| id)
    }

    fn keys(&self, now: i64) -> Option<[[u8; 32]; 2]> {
        let remaining = self.expires_at.checked_sub(now)?;
        if !(1..=MAX_LEASE_TTL_MS).contains(&remaining) {
            return None;
        }
        Some([unhex32(&self.current)?, unhex32(&self.previous)?])
    }

    fn proof_at(&self, binding: &[u8], now: i64) -> Option<Vec<u8>> {
        let mut proof = Vec::with_capacity(64);
        for key in self.keys(now)? {
            proof.extend_from_slice(&sign(&key, binding));
        }
        Some(proof)
    }

    fn accepts_at(&self, binding: &[u8], proof: &[u8], now: i64) -> bool {
        let Some(keys) = self.keys(now) else {
            return false;
        };
        // Either device may have refreshed first at a slot boundary.
        proof.len() == 64
            && keys
                .iter()
                .any(|key| proof.chunks_exact(32).any(|tag| verify(key, binding, tag)))
    }

    pub(crate) fn proof(&self, binding: &[u8]) -> Option<Vec<u8>> {
        self.proof_at(binding, now_ms())
    }

    pub(crate) fn accepts(&self, binding: &[u8], proof: &[u8]) -> bool {
        self.accepts_at(binding, proof, now_ms())
    }
}

pub fn set_active(lease: Option<AccountLease>) {
    let lease = lease.filter(|value| value.keys(now_ms()).is_some());
    ACTIVE.send_modify(|active| {
        if active.as_ref().and_then(|l| l.account_id.as_deref())
            != lease.as_ref().and_then(|l| l.account_id.as_deref())
        {
            ACCOUNT_EPOCH.fetch_add(1, Ordering::AcqRel);
        }
        *active = lease;
    });
}

/// 注册同步按需刷新回调：在握手前租约缺失/临近过期，或被控端因休眠/Doze/密钥轮转未命中时单飞调用 `/v1/me`。
pub fn register_refresher(refresher: Option<Arc<dyn Fn() + Send + Sync>>) {
    *REFRESHER.lock().unwrap() = refresher.map(Refresher::Sync);
}

/// 注册非阻塞信号型刷新回调（如 Windows `--agent` 经命名管道唤醒托盘、Android JNI 唤醒 Kotlin 线程），
/// 回调本身仅发出刷新信号，由本异步函数直接等待 `ACTIVE` 通道收到新租约，避免在阻塞线程内调用 `block_on`。
pub fn register_signal_refresher(refresher: Option<Arc<dyn Fn() + Send + Sync>>) {
    *REFRESHER.lock().unwrap() = refresher.map(Refresher::Signal);
}

/// 当前进程需要账号同源鉴权，但内存租约为空、已过期或剩余不足 35 秒时返回 true。
pub fn needs_refresh() -> bool {
    if !required() {
        return false;
    }
    let now = now_ms();
    match ACTIVE.borrow().as_ref() {
        Some(lease) => match lease.expires_at.checked_sub(now) {
            Some(rem) if rem > REFRESH_MARGIN_MS && rem <= MAX_LEASE_TTL_MS => false,
            _ => true,
        },
        None => true,
    }
}

/// 返回当前有效租约的主键指纹（仅用于判断刷新后租约是否发生变化，绝不外泄密钥）。
pub(crate) fn current_fingerprint() -> Option<String> {
    let now = now_ms();
    ACTIVE
        .borrow()
        .as_ref()
        .and_then(|lease| lease.keys(now).map(|_| lease.current.clone()))
}

/// 单飞触发一次按需租约刷新（并发握手合并为一次 `/v1/me` 请求，最多等待 3.5 秒）。
/// 返回刷新完成后当前是否持有合法未过期租约。
pub(crate) async fn refresh_now(force: bool) -> bool {
    if !required() {
        return false;
    }
    if !force && !needs_refresh() {
        return true;
    }
    let mut last_done = REFRESH_GATE.lock().await;
    if !force && !needs_refresh() {
        return true;
    }
    if force
        && let Some((at, ref fp)) = *last_done
        && at.elapsed() < FORCE_REFRESH_COOLDOWN
        && fp.is_some()
        && current_fingerprint().as_ref() == fp.as_ref()
    {
        return true;
    }
    let refresher = REFRESHER.lock().unwrap().clone();
    let Some(refresher) = refresher else {
        return current_fingerprint().is_some();
    };
    match refresher {
        Refresher::Sync(f) => {
            let _ = tokio::time::timeout(REFRESH_TIMEOUT, tokio::task::spawn_blocking(move || f()))
                .await;
        }
        Refresher::Signal(f) => {
            let mut rx = ACTIVE.subscribe();
            let _ = rx.borrow_and_update();
            f();
            // Reconnecting agents first clear the old lease. That notification
            // must revoke it immediately, but is not a completed refresh.
            let _ = tokio::time::timeout(REFRESH_TIMEOUT, async {
                while rx.changed().await.is_ok() {
                    if rx
                        .borrow_and_update()
                        .as_ref()
                        .is_some_and(|lease| lease.keys(now_ms()).is_some())
                    {
                        break;
                    }
                }
            })
            .await;
        }
    }
    let fp = current_fingerprint();
    *last_done = Some((Instant::now(), fp.clone()));
    fp.is_some()
}

/// Track notifications from *before* the handshake. A refresh may finish while
/// waiting for the peer, and renewal in the same slot retains the same keys.
pub(crate) struct PairingAttempt(watch::Receiver<Option<AccountLease>>);

impl PairingAttempt {
    pub(crate) async fn prepare(host_key: Option<&str>, pairing: Option<&str>) -> Option<Self> {
        if !required() {
            return None;
        }
        if needs_refresh() {
            refresh_now(false).await;
        }
        if !host_key.is_some_and(|s| unhex32(s).is_some())
            || pairing.is_some_and(|s| !s.trim().is_empty())
        {
            return None;
        }
        Some(Self(subscribe()))
    }

    /// Consumed once. The next handshake must still authenticate the pinned
    /// host and both account proofs normally, including after an account switch.
    pub(crate) async fn retry(self) -> bool {
        if self.0.has_changed().unwrap_or(false)
            && self
                .0
                .borrow()
                .as_ref()
                .is_some_and(|lease| lease.keys(now_ms()).is_some())
        {
            return true;
        }
        if REFRESHER.lock().unwrap().is_none() {
            return false;
        }
        refresh_now(true).await
    }
}

/// The Windows tray and its host agent run in different processes.
pub fn subscribe() -> watch::Receiver<Option<AccountLease>> {
    ACTIVE.subscribe()
}

pub(crate) fn active() -> Option<AccountLease> {
    ACTIVE.borrow().clone()
}

/// Current authenticated account identity, if the short-lived lease carries one.
pub(crate) fn account_id() -> Option<String> {
    active().and_then(|lease| lease.account_id().map(str::to_owned))
}

pub(crate) fn sign(key: &[u8; 32], binding: &[u8]) -> Vec<u8> {
    let mac = hmac::Key::new(hmac::HMAC_SHA256, key);
    hmac::sign(&mac, binding).as_ref().to_vec()
}

pub(crate) fn verify(key: &[u8; 32], binding: &[u8], proof: &[u8]) -> bool {
    let mac = hmac::Key::new(hmac::HMAC_SHA256, key);
    hmac::verify(&mac, binding, proof).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lease(current: &str, previous: &str) -> AccountLease {
        AccountLease {
            account_id: Some("test-account".into()),
            current: current.repeat(32),
            previous: previous.repeat(32),
            expires_at: 121_000,
        }
    }

    #[tokio::test]
    async fn retry_only_for_pinned_devices_with_valid_lease() {
        let host = "aa".repeat(32);
        let mut fresh = lease("ab", "aa");
        fresh.expires_at = now_ms() + 90_000;
        let (leases, rx) = watch::channel(Some(fresh.clone()));
        let attempt = PairingAttempt(rx);
        leases.send_replace(Some(fresh));
        assert!(attempt.retry().await);
        let revoked = PairingAttempt(leases.subscribe());
        leases.send_replace(None);
        assert!(!revoked.retry().await);
        assert!(
            PairingAttempt::prepare(Some(&host), Some("123456"))
                .await
                .is_none()
        );
        assert!(PairingAttempt::prepare(None, None).await.is_none());
    }

    #[test]
    fn same_account_proofs_expire_and_are_bound_to_one_handshake() {
        let first = lease("ab", "aa");
        let next = lease("ac", "ab");
        let other = lease("de", "df");
        let proof = first.proof_at(b"hello", 1_000).unwrap();
        assert!(first.accepts_at(b"hello", &proof, 1_000));
        assert!(next.accepts_at(b"hello", &proof, 1_000));
        assert!(first.accepts_at(b"hello", &next.proof_at(b"hello", 1_000).unwrap(), 1_000));
        assert!(lease("ff", "aa").accepts_at(b"hello", &proof, 1_000));
        assert!(!other.accepts_at(b"hello", &proof, 1_000));
        assert!(!first.accepts_at(b"other", &proof, 1_000));
        assert!(!first.accepts_at(b"hello", &proof[..32], 1_000));
        assert!(!first.accepts_at(b"hello", &proof, 121_000));
        assert!(first.limit_to(2_000).proof_at(b"hello", 2_000).is_none());
        assert!(lease("--", "aa").proof_at(b"hello", 1_000).is_none());
        assert!(!format!("{next:?}").contains(&next.current));

        // 时钟偏差折算：即使设备墙钟比服务器慢 5 分钟，锚定服务端时间后租约仍保持有效 120s TTL
        let mut skewed = AccountLease {
            account_id: Some("test-account".into()),
            current: "ab".repeat(32),
            previous: "aa".repeat(32),
            expires_at: 1_000_000 + 120_000,
        };
        assert!(skewed.proof_at(b"hello", 1_000_000 - 300_000).is_none());
        skewed.anchor_server_clock_at(1_000_000, 1_000_000 - 300_000);
        assert!(skewed.proof_at(b"hello", 1_000_000 - 300_000).is_some());
        assert!(
            skewed
                .proof_at(b"hello", 1_000_000 - 300_000 + 120_000)
                .is_none()
        );
    }
}
