//! 信令与会话中转。
//!
//! 服务器只做三件事：
//! 1. 为被控端分配 6 位控制码（断线重连可取回原控制码；保存了控制码的被控端一直为它保留，见 [`crate::codes`]）；
//! 2. 控制端按控制码发起会话时通知被控端；
//! 3. 把一端开过来的通道（单向流）转给另一端，以 `Bytes` 块为单位零拷贝透传；会话的数据报（声音、探测，见
//!    `airhand_proto::datagram`）按开头的会话 ID 在两端之间原样转发（见 [`relay`]）。
//!
//! 中转只读会话 ID 和通道编号，据此设置优先级、限制并发；不解析端到端密文或握手。任一端的控制通道结束时关闭会话。
//! 文件流另外受 [`Config::file_limit`] 约束，服务器在 Hello 中告知客户端。
//!
//! 信令版本必须一致，见 `airhand_proto::signal`。
//!
//! 防暴力猜码：控制码不存在算一次猜错（[`FAIL_LIMIT`]），并且晚 400 ms 回答。控制码存在、但被控端还没准备好
//! （正在注册、正在断开）时回答得一模一样（也算猜错、也晚回答），不能靠回答的快慢看出控制码存在。
//! 之前连上过的控制端带着重连凭证重连（见 `airhand_proto::signal` 模块说明的"重连凭证"）：凭证证明它本来就知道这个
//! 控制码，这些请求不算猜错、不受猜码限速的影响，被控端不在线时服务器记下它们（[`Waiter`]），被控端重新上线时通知它们重连。
//!
//! 控制码对了的请求也限速：每批准一个，被控端就要开一个会话（做一次端到端握手，带着配对码的还要占一次配对名额），
//! 并且占着它的一个会话槽位——控制端一直不开控制通道的话，占到超时（[`relay`]）为止。不限速的话，知道控制码的人
//! 反复发起连接，就能一直占满它的会话槽位。所以同一个来源（[`limiter_key`]）一分钟内向同一台被控端发起的会话
//! 最多 [`Config::connects_per_minute`] 个，再多回答 `RateLimited`。带凭证的请求也算：凭证只说明它不是在猜码。
//! 只数批准了的请求，被限速的来源本来就连上过这个控制码，这个回答不透露控制码存不存在。
//!
//! 注册不能用来探测控制码：取回控制码要出示密钥，密钥由服务器签名（[`Broker::issue_secret`]），
//! 控制码空闲时也只认服务器为**这个控制码**签发过的密钥，对不上就分配一个新的——回答和控制码有没有人用无关。
//! 新分配的控制码按来源限量（[`Config::new_codes_per_ip`]），防止批量占用控制码。
//!
//! 资源：每个来源同时最多 [`Config::max_conns_per_ip`] 条连接；QUIC 的流控窗口按"转发"来定（见 `main.rs`），
//! 不读数据的一方最多让服务器替它缓存几 MiB，而不是几百 MiB。
//!
//! # 分成几块
//!
//! * [`registry`]（控制码登记）：被控端注册、取回控制码、换密钥、放弃控制码；控制端按控制码发起会话、等被控端上线；
//! * [`relay`]（会话中转）：一端的通道转给另一端，数据报按会话 ID 转发；
//! * [`limits`]（限速）：每个来源的连接数、猜错控制码的次数、新分配的控制码、向同一台被控端发起的会话，
//!   每台被控端的会话数；
//! * [`tokens`]（凭证）：控制码的密钥、重连凭证（服务器签名、常数时间比较）。
//!
//! 这里（`mod.rs`）是一条连接的入口：版本握手，然后按角色交给 [`registry`]。
//!
//! # 锁
//!
//! 状态都在 [`Broker`] 的几把同步锁里，拿着锁从不 `await`。同时拿几把的时候按 [`lock::Rank`] 的顺序：
//!
//! ```text
//! hosts → reserved → sessions → bindings → waiters → failures → connects → new_codes → conns
//! ```
//!
//! 实际会同时拿的：`register` 拿着 hosts、reserved、bindings 去数 new_codes；`connect` 拿着 hosts 去拿 failures、
//! connects、sessions、waiters（拿着 hosts 才不会错过同时发生的上线）；`announce` 拿着 hosts 去拿 waiters；
//! 清理绑定表时拿着 hosts 去拿 bindings。别的都只拿一把。调试构建（包括测试）里每次加锁都会检查这个顺序
//! （见 [`lock`]），按相反的顺序拿会直接 panic，而不是偶尔死锁。

use std::collections::HashMap;
use std::future::Future;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use airhand_link::wire::{read_frame, write_msg};
use airhand_proto::framing;
use airhand_proto::signal::{ClientHello, DevicePresence, ServerHello, ServerMsg};
use airhand_proto::{MAX_SIGNAL_MSG, Role, SIGNAL_VERSION};
use anyhow::{Context, Result, bail};
use quinn::{SendStream, VarInt};
use tokio::sync::{Semaphore, mpsc, watch};
use tokio::time::timeout;
use tracing::{debug, info, warn};

use crate::codes::{Barrier, Bindings};

pub mod fabric;
mod limits;
mod lock;
mod presence;
mod registry;
mod relay;
#[cfg(test)]
mod tests;
mod tokens;

use limits::{Limiter, limiter_key};
use lock::{Rank, Ranked};
use registry::{HostConn, HostEntry, Reserved, Waiter};
use relay::Session;

#[cfg(test)]
type AuthFuture = Pin<Box<dyn Future<Output = bool> + Send>>;

trait RelayAuthorizer: Send + Sync {
    #[cfg(test)]
    fn allowed(&self, token: Option<String>) -> AuthFuture;
    fn account(
        &self,
        _token: String,
    ) -> Pin<Box<dyn Future<Output = Option<VerifiedAccount>> + Send>> {
        Box::pin(async { None })
    }
}

/// 纯无状态边缘中转模式使用的空鉴权器（边缘节点仅靠 Ed25519 票据本地验签，无需回源 Auth）
struct NoopRelayAuthorizer;

impl RelayAuthorizer for NoopRelayAuthorizer {
    #[cfg(test)]
    fn allowed(&self, _token: Option<String>) -> AuthFuture {
        Box::pin(async { false })
    }
}

struct HttpRelayAuthorizer {
    me_url: String,
    agent: ureq::Agent,
    in_flight: Arc<Semaphore>,
}

impl HttpRelayAuthorizer {
    fn from_env() -> Result<Self> {
        let base = std::env::var("AIRHAND_AUTH_URL").ok();
        let local_port = std::env::var("AIRHAND_AUTH_LOCAL_PORT").ok();
        let me_url = Self::resolve_me_url(base.as_deref(), local_port.as_deref())?;
        Ok(Self::new(me_url))
    }

    fn new(me_url: String) -> Self {
        // Only the transport is shared. Each admission gets a fresh /v1/me response.
        let agent = ureq::Agent::new_with_config(
            ureq::Agent::config_builder()
                .proxy(None)
                .timeout_global(Some(AUTH_HTTP_TIMEOUT))
                .max_redirects(0)
                .build(),
        );
        Self {
            me_url,
            agent,
            in_flight: Arc::new(Semaphore::new(MAX_AUTH_REQUESTS)),
        }
    }

    fn resolve_me_url(base: Option<&str>, local_port: Option<&str>) -> Result<String> {
        let base = base.map(str::trim).filter(|value| !value.is_empty());
        let local_port = local_port.map(str::trim).filter(|value| !value.is_empty());
        if base.is_some() && local_port.is_some() {
            bail!("configure only one of AIRHAND_AUTH_URL and AIRHAND_AUTH_LOCAL_PORT");
        }
        if let Some(port) = local_port {
            let port: u16 = port
                .parse()
                .context("AIRHAND_AUTH_LOCAL_PORT must be a valid non-zero TCP port")?;
            if port == 0 {
                bail!("AIRHAND_AUTH_LOCAL_PORT must be a valid non-zero TCP port");
            }
            return Ok(format!(
                "http://{}:{port}/v1/me",
                std::net::Ipv4Addr::LOCALHOST
            ));
        }

        let Some(base) = base.map(str::trim).filter(|value| !value.is_empty()) else {
            bail!("set AIRHAND_AUTH_URL or AIRHAND_AUTH_LOCAL_PORT before starting the broker");
        };
        let Some(authority_and_path) = base.strip_prefix("https://") else {
            bail!("AIRHAND_AUTH_URL must use HTTPS");
        };
        if authority_and_path.is_empty()
            || authority_and_path
                .chars()
                .any(|ch| ch.is_whitespace() || ch.is_control() || matches!(ch, '?' | '#' | '\\'))
        {
            bail!("AIRHAND_AUTH_URL is not a valid HTTPS base URL");
        }
        let authority = authority_and_path.split('/').next().unwrap_or_default();
        if authority.is_empty() || authority.contains('@') || !Self::valid_auth_authority(authority)
        {
            bail!("AIRHAND_AUTH_URL must contain a valid HTTPS host without credentials");
        }

        let base = base.trim_end_matches('/');
        if base.len() <= "https://".len() {
            bail!("AIRHAND_AUTH_URL must contain a host");
        }
        Ok(format!("{base}/v1/me"))
    }

    fn valid_auth_authority(authority: &str) -> bool {
        if let Some(address) = authority.strip_prefix('[') {
            let Some((address, suffix)) = address.split_once(']') else {
                return false;
            };
            return address.parse::<std::net::Ipv6Addr>().is_ok()
                && (suffix.is_empty()
                    || suffix.strip_prefix(':').is_some_and(Self::valid_auth_port));
        }

        let (host, port) = authority
            .rsplit_once(':')
            .map_or((authority, None), |(host, port)| (host, Some(port)));
        Self::valid_auth_host(host) && port.is_none_or(Self::valid_auth_port)
    }

    fn valid_auth_host(host: &str) -> bool {
        let host = host.strip_suffix('.').unwrap_or(host);
        !host.is_empty()
            && host.len() <= 253
            && host.split('.').all(|label| {
                !label.is_empty()
                    && label.len() <= 63
                    && label.as_bytes()[0].is_ascii_alphanumeric()
                    && label.as_bytes()[label.len() - 1].is_ascii_alphanumeric()
                    && label
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
            })
    }

    fn valid_auth_port(port: &str) -> bool {
        port.parse::<u16>().is_ok_and(|port| port != 0)
    }

    fn check_blocking(
        agent: ureq::Agent,
        me_url: String,
        token: String,
    ) -> Option<VerifiedAccount> {
        let response = match agent
            .get(&me_url)
            .header("Authorization", &format!("Bearer {token}"))
            .call()
        {
            Ok(response) if response.status() == 200 => response,
            _ => return None,
        };
        let mut response = response;
        let body = match response
            .body_mut()
            .with_config()
            .limit(MAX_AUTH_RESPONSE_BYTES)
            .read_to_string()
        {
            Ok(body) => body,
            Err(_) => return None,
        };
        let value: serde_json::Value = serde_json::from_str(&body).ok()?;
        let id = value.get("id")?.as_str()?.to_owned();
        if id.trim().is_empty()
            || id.len() > 256
            || id.chars().any(char::is_control)
            || value
                .get("disabled")
                .is_some_and(|v| v.as_bool() != Some(false))
            || value.get("ok").is_some_and(|v| v.as_bool() != Some(true))
        {
            return None;
        }
        Some(VerifiedAccount {
            id,
            assist_allowed: value.get("relay_allowed").and_then(|v| v.as_bool()) == Some(false),
            relay_allowed: value.get("relay_allowed").and_then(|value| value.as_bool())
                == Some(true),
        })
    }
}

struct VerifiedAccount {
    id: String,
    relay_allowed: bool,
    assist_allowed: bool,
}

impl RelayAuthorizer for HttpRelayAuthorizer {
    #[cfg(test)]
    fn allowed(&self, token: Option<String>) -> AuthFuture {
        let Some(token) = token else {
            return Box::pin(async { false });
        };
        let lookup = self.lookup(token);
        Box::pin(async move { lookup.await.is_some_and(|account| account.relay_allowed) })
    }

    fn account(
        &self,
        token: String,
    ) -> Pin<Box<dyn Future<Output = Option<VerifiedAccount>> + Send>> {
        self.lookup(token)
    }
}

impl HttpRelayAuthorizer {
    fn lookup(
        &self,
        token: String,
    ) -> Pin<Box<dyn Future<Output = Option<VerifiedAccount>> + Send>> {
        let Some(token) = Some(token).filter(|token| {
            !token.is_empty()
                && token.len() <= MAX_AUTH_TOKEN_BYTES
                && token.bytes().all(|byte| (0x21..=0x7e).contains(&byte))
        }) else {
            return Box::pin(async { None });
        };
        let Ok(permit) = self.in_flight.clone().try_acquire_owned() else {
            return Box::pin(async { None });
        };
        let me_url = self.me_url.clone();
        let agent = self.agent.clone();
        Box::pin(async move {
            tokio::task::spawn_blocking(move || {
                let _permit = permit;
                Self::check_blocking(agent, me_url, token)
            })
            .await
            .ok()
            .flatten()
        })
    }
}

#[cfg(test)]
struct TestRelayAuthorizer(bool);

#[cfg(test)]
impl RelayAuthorizer for TestRelayAuthorizer {
    fn allowed(&self, token: Option<String>) -> AuthFuture {
        let allowed = self.0 && token.as_deref() == Some(TEST_ACCOUNT_TOKEN);
        Box::pin(async move { allowed })
    }

    fn account(
        &self,
        token: String,
    ) -> Pin<Box<dyn Future<Output = Option<VerifiedAccount>> + Send>> {
        let verified = token == TEST_ACCOUNT_TOKEN;
        let relay_allowed = self.0;
        Box::pin(async move {
            verified.then(|| VerifiedAccount {
                id: "test-account".to_owned(),
                relay_allowed,
                assist_allowed: !relay_allowed,
            })
        })
    }
}

#[cfg(test)]
const TEST_ACCOUNT_TOKEN: &str = "test-account-token";

/// 握手、等第一条消息、等会话头最多等这么久
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);

/// 绑定变化等待落盘的最长时间（超过了记日志，按内存里的状态继续）
const PERSIST_WAIT: Duration = Duration::from_secs(6);

const AUTH_TIMEOUT: Duration = Duration::from_secs(4);
const AUTH_HTTP_TIMEOUT: Duration = Duration::from_secs(3);
const MAX_AUTH_TOKEN_BYTES: usize = 8 * 1024;
const MAX_AUTH_RESPONSE_BYTES: u64 = 32 * 1024;
const MAX_AUTH_REQUESTS: usize = 16;

/// 关闭连接的原因（QUIC 的应用错误码）
mod close {
    pub const REPLACED: u32 = 2;
    pub const SIGNAL: u32 = 3;
    pub const REGISTER_REFUSED: u32 = 4;
    pub const TOO_MANY_CONNECTIONS: u32 = 5;
}

pub struct Config {
    pub max_sessions_per_host: usize,
    /// 固定控制码的绑定表文件，`None` 表示只在内存里
    pub db: Option<std::path::PathBuf>,
    /// 同一个来源（[`limiter_key`]）最多同时有这么多条连接。网页控制台每个标签页一条，
    /// 一个公司的出口 IP 后面可能有很多台被控端，所以默认值比较宽
    pub max_conns_per_ip: usize,
    /// 同一个来源（[`limits::registration_key`]）10 分钟内最多分配这么多个**新**控制码（取回自己原来的控制码不算）
    pub new_codes_per_ip: usize,
    /// 同一个来源（[`limiter_key`]）一分钟内最多向同一台被控端发起这么多个会话（见模块说明）。
    /// 不应该比 `max_sessions_per_host` 小：不然同一个出口 IP 后面的人坐不满一台被控端
    pub connects_per_minute: usize,
    /// 一次粘贴（剪贴板里的一个文件公告）经中转最多传这么多字节的内容（`None`：不限；`Some(0)`：中转不传文件，
    /// 只能走直连）。在版本握手里告诉客户端（`ServerHello::file_limit`）；服务器按单条文件流兜底（见 [`relay`]）
    pub file_limit: Option<u64>,
}

impl Config {
    pub const DEFAULT_MAX_CONNS_PER_IP: usize = 128;
    pub const DEFAULT_NEW_CODES_PER_IP: usize = 30;
    /// 发起之后不开流的会话占着槽位到配对超时（20 多秒）：一分钟 6 个，平均占着 2 个多，
    /// 一个来源靠它占不满默认的 4 个槽位。正常使用（输错配对码再试、断线重连）到不了这个数
    pub const DEFAULT_CONNECTS_PER_MINUTE: usize = 6;
    /// 剪贴板里的文件经中转的上限：50 MiB（大的走直连，见 `airhand_proto::files` 的"走哪条路"）
    pub const DEFAULT_FILE_LIMIT: u64 = 50 << 20;
}

/// Bounded signaling output. A non-reading peer is disconnected on overflow,
/// rather than retaining arbitrarily many replies or silently losing grants.
#[derive(Clone)]
struct SignalTx {
    tx: mpsc::Sender<ServerMsg>,
    /// 列表只需要最新快照。大批设备同时变动也不占用 ConnectResult / Incoming 的队列。
    presence: watch::Sender<DevicePresence>,
    conn: quinn::Connection,
}

const DIRECT_RENDEZVOUS_TTL: Duration = Duration::from_secs(8);
const DIRECT_RENDEZVOUS_MAX_TOTAL_BYTES: usize = 16 * 1024;
const DIRECT_RENDEZVOUS_MAX_FRAME_BYTES: usize = 4096;
const DIRECT_RENDEZVOUS_MAX_FRAMES: u8 = 8;
const DIRECT_RENDEZVOUS_MAX_ACTIVE: usize = 128;
const DIRECT_RENDEZVOUS_MAX_PER_HOST: usize = 4;
const DIRECT_RENDEZVOUS_MAX_PER_CONTROLLER: usize = 8;

struct DirectRendezvous {
    request_id: u32,
    controller_conn_id: u64,
    host_conn_id: u64,
    controller: SignalTx,
    host: SignalTx,
    started: Instant,
    total_bytes: usize,
    frames: u8,
    controller_replied: bool,
    exchanged: Arc<std::sync::atomic::AtomicBool>,
}

#[derive(Default)]
struct DirectRendezvousState {
    by_id: HashMap<u64, DirectRendezvous>,
    by_controller: HashMap<(u64, u32), u64>,
}

impl DirectRendezvousState {
    fn finish(&mut self, id: u64) {
        if let Some(r) = self.by_id.remove(&id) {
            self.by_controller
                .remove(&(r.controller_conn_id, r.request_id));
            let _ = r.controller.send(ServerMsg::DirectRendezvousEnded {
                req_id: r.request_id,
            });
            let _ = r
                .host
                .send(ServerMsg::DirectRendezvousHostEnded { rendezvous_id: id });
        }
    }
}

impl SignalTx {
    pub(super) fn send(&self, msg: ServerMsg) -> Result<(), ()> {
        self.tx.try_send(msg).map_err(|_| {
            self.conn
                .close(VarInt::from_u32(close::SIGNAL), b"signal queue overflow");
        })
    }
}

/// Relay Fabric 运行配置（M1–M4）
pub struct FabricConfig {
    pub mode: fabric::ServerMode,
    pub relay_id: u16,
    pub probe_metrics: Arc<fabric::ProbeMetrics>,
    pub ticket_authority: Option<Arc<crate::ticket::TicketAuthority>>,
    pub ticket_verifier: Option<Arc<crate::ticket::TicketVerifier>>,
    pub backbone: Option<Arc<crate::backbone::BackboneMesh>>,
}

impl Default for FabricConfig {
    fn default() -> Self {
        let authority = Arc::new(
            crate::ticket::TicketAuthority::generate()
                .expect("Ed25519 keypair generation"),
        );
        let verifier = Arc::new(authority.verifier());
        Self {
            mode: fabric::ServerMode::Hybrid,
            relay_id: 1,
            probe_metrics: fabric::ProbeMetrics::new(1, false),
            ticket_authority: Some(authority),
            ticket_verifier: Some(verifier),
            backbone: None,
        }
    }
}

pub struct Broker {
    cfg: Config,
    relay_authorizer: Arc<dyn RelayAuthorizer>,
    /// 给控制码密钥签名的服务器密钥（随数据库保存，见 [`Bindings::server_key`]）
    key: [u8; 32],
    /// Global Relay Fabric 运行模式、节点号、票据签发/验签器与骨干网格
    pub(crate) mode: fabric::ServerMode,
    pub(crate) relay_id: u16,
    pub(crate) probe_metrics: Arc<fabric::ProbeMetrics>,
    pub(crate) ticket_authority: Option<Arc<crate::ticket::TicketAuthority>>,
    pub(crate) ticket_verifier: Option<Arc<crate::ticket::TicketVerifier>>,
    pub(crate) backbone: Option<Arc<crate::backbone::BackboneMesh>>,
    fabric: Mutex<fabric::FabricState>,
    // 锁的先后见模块说明的"锁"（按字段的顺序排）
    /// 在线的被控端（控制码 → 登记）
    hosts: Ranked<HashMap<u32, HostEntry>>,
    /// 掉线后保留着的控制码
    reserved: Ranked<HashMap<u32, Reserved>>,
    /// 会话（会话 ID → 两端），从服务器批准到控制通道结束：转发通道和数据报用
    sessions: Ranked<HashMap<u64, Session>>,
    /// Temporary, bounded Noise handshakes used only to discover direct endpoints.
    direct_rendezvous: Mutex<DirectRendezvousState>,
    next_direct_rendezvous: AtomicU64,
    /// 固定的控制码
    bindings: Ranked<Bindings>,
    /// 控制码 → 等它上线的控制端
    waiters: Ranked<HashMap<u32, Vec<Waiter>>>,
    /// 控制码 → 订阅它在线状态的控制端
    watchers: Ranked<presence::Watchers>,
    /// 猜错控制码（按 [`limiter_key`]）
    failures: Limiter,
    /// 批准了的连接请求（按 [`limiter_key`] 和控制码）
    connects: Limiter<(std::net::IpAddr, u32)>,
    /// 新分配的控制码（按 [`limits::registration_key`]）
    new_codes: Limiter,
    /// 每个来源（[`limiter_key`]）现在有几条连接
    conns: Ranked<HashMap<std::net::IpAddr, usize>>,
    next_conn: AtomicU64,
    started_at: Instant,
    /// 启动以来各通道一共转发了多少字节（实时遥测）
    video_bytes: Arc<AtomicU64>,
    file_bytes: Arc<AtomicU64>,
    audio_bytes: Arc<AtomicU64>,
    ctrl_bytes: Arc<AtomicU64>,
    direct_bytes: Arc<AtomicU64>,
    sessions_started: AtomicU64,
    sessions_ended: AtomicU64,
    /// 管理员远程同步的实时 IP 黑名单（2s 生效，立即拒连）
    blocked_ips: Mutex<std::collections::HashSet<std::net::IpAddr>>,
    /// 管理员动态下发的中继文件上限覆盖：`-1` 沿用启动配置，`-2` 不限，`>=0` 字节上限
    file_limit_override: std::sync::atomic::AtomicI64,
    last_remote_codes_pull_ms: AtomicU64,
}

/// 实时遥测快照（推送给 auth-server 管理控制台）
#[derive(Debug, Clone)]
pub struct TelemetrySnapshot {
    pub relay_id: u16,
    pub mode: String,
    pub relay_addr: String,
    pub server_name: Option<String>,
    pub ticket_pubkey_hex: Option<String>,
    pub uptime_sec: u64,
    pub hosts_online: usize,
    pub sessions_active: usize,
    pub sessions_starting: usize,
    pub fixed_codes: usize,
    pub retired_codes: usize,
    pub total_video_bytes: u64,
    pub total_file_bytes: u64,
    pub total_audio_bytes: u64,
    pub total_ctrl_bytes: u64,
    pub total_direct_bytes: u64,
    pub sessions_started_total: u64,
    pub sessions_ended_total: u64,
    pub file_limit_bytes: Option<u64>,
    pub blocked_ips_count: usize,
    pub hosts: Vec<TelemetryHost>,
    pub sessions: Vec<TelemetrySession>,
    pub edge_sessions: Vec<TelemetryEdgeSession>,
}

#[derive(Debug, Clone)]
pub struct TelemetryHost {
    pub code: u32,
    pub name: String,
    pub os: String,
    pub ip: String,
    pub rtt_ms: u32,
    pub uptime_sec: u64,
    pub active_sessions: usize,
    pub ready: bool,
}

#[derive(Debug, Clone)]
pub struct TelemetrySession {
    pub session_id: u64,
    pub host_code: u32,
    pub host_name: String,
    pub host_os: String,
    pub host_ip: String,
    pub ctrl_name: String,
    pub ctrl_os: String,
    pub ctrl_ip: String,
    pub started: bool,
    pub duration_sec: u64,
    pub host_rtt_ms: u32,
    pub ctrl_rtt_ms: u32,
    pub loss_pct: f64,
    pub video_bytes: u64,
    pub file_bytes: u64,
    pub audio_bytes: u64,
    pub ctrl_bytes: u64,
    pub frame_streams: u16,
    pub file_streams: u16,
    pub direct_path: String,
    pub direct_rtt_ms: u32,
    pub direct_loss_pct: f64,
    pub direct_bytes: u64,
    /// Global Relay Fabric 当前路由（让监控后台精确展示流量走哪台/哪两台服务器）
    pub host_relay_id: u16,
    pub ctrl_relay_id: u16,
    pub relay_epoch: u32,
    pub route_kind: &'static str,
}

#[derive(Debug, Clone)]
pub struct TelemetryEdgeSession {
    pub session_id: u64,
    pub relay_epoch: u32,
    pub peer_relay_id: u16,
    pub host_ip: String,
    pub ctrl_ip: String,
    pub host_rtt_ms: u32,
    pub ctrl_rtt_ms: u32,
    pub duration_sec: u64,
    pub video_bytes: u64,
    pub file_bytes: u64,
    pub audio_bytes: u64,
    pub ctrl_bytes: u64,
}

/// 服务器现在的状况（[`Broker::stats`]）
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Stats {
    /// 连着服务器的被控端（包括正在注册的、正在断开的）
    pub hosts: usize,
    /// 会话：从服务器批准连接请求，到任何一端的控制通道结束（画面走直连的也算）
    pub sessions: usize,
    /// 其中两端的控制通道还没都到的（正在建立，一直建立不起来的 20 秒后清掉）
    pub starting: usize,
    /// 固定的控制码：绑定给了保存控制码的被控端，不管它在不在线（见 [`crate::codes`]）
    pub fixed: usize,
    /// 作废了的控制码（被控端更换了控制码，见 [`crate::codes`]）
    pub retired: usize,
}

async fn writer_loop(
    mut send: SendStream,
    mut rx: mpsc::Receiver<ServerMsg>,
    mut snapshots: watch::Receiver<DevicePresence>,
) {
    loop {
        let msg = tokio::select! {
            biased;
            msg = rx.recv() => match msg {
                Some(msg) => msg,
                None => break,
            },
            Ok(()) = snapshots.changed() => {
                ServerMsg::DevicePresence(snapshots.borrow_and_update().clone())
            }
        };
        if write_msg(&mut send, &msg).await.is_err() {
            break;
        }
    }
}

impl Broker {
    pub fn new(cfg: Config) -> Result<Arc<Self>> {
        Self::new_with_fabric(cfg, FabricConfig::default())
    }

    /// 按指定 Relay Fabric 模式初始化 Broker：
    /// * `Hybrid` / `Signal`：连接 `AIRHAND_AUTH_URL` / `AIRHAND_AUTH_LOCAL_PORT` 与 SQLite 绑定库；
    /// * `Relay`（纯无状态边缘节点）：无需 `AIRHAND_AUTH_URL`、无需 SQLite，仅依赖 Ed25519 公钥本地验签！
    pub fn new_with_fabric(mut cfg: Config, fabric_cfg: FabricConfig) -> Result<Arc<Self>> {
        let authorizer: Arc<dyn RelayAuthorizer> = if fabric_cfg.mode == fabric::ServerMode::Relay {
            cfg.db = None;
            Arc::new(NoopRelayAuthorizer)
        } else {
            Arc::new(HttpRelayAuthorizer::from_env()?)
        };
        Self::new_with_authorizer_and_fabric(cfg, authorizer, fabric_cfg)
    }

    fn new_with_authorizer(
        cfg: Config,
        relay_authorizer: Arc<dyn RelayAuthorizer>,
    ) -> Result<Arc<Self>> {
        Self::new_with_authorizer_and_fabric(cfg, relay_authorizer, FabricConfig::default())
    }

    fn new_with_authorizer_and_fabric(
        cfg: Config,
        relay_authorizer: Arc<dyn RelayAuthorizer>,
        fabric_cfg: FabricConfig,
    ) -> Result<Arc<Self>> {
        let remote_sync = cfg
            .db
            .is_some()
            .then(crate::codes::RemoteSyncConfig::from_env)
            .flatten();
        let bindings = Bindings::open_with_remote(cfg.db.as_deref(), remote_sync)?;
        Ok(Arc::new(Self {
            cfg,
            relay_authorizer,
            key: bindings.server_key(),
            mode: fabric_cfg.mode,
            relay_id: fabric_cfg.relay_id,
            probe_metrics: fabric_cfg.probe_metrics,
            ticket_authority: fabric_cfg.ticket_authority,
            ticket_verifier: fabric_cfg.ticket_verifier,
            backbone: fabric_cfg.backbone,
            fabric: Mutex::default(),
            hosts: Ranked::default_with(Rank::Hosts),
            reserved: Ranked::default_with(Rank::Reserved),
            sessions: Ranked::default_with(Rank::Sessions),
            direct_rendezvous: Mutex::default(),
            next_direct_rendezvous: AtomicU64::new(1),
            bindings: Ranked::new(Rank::Bindings, bindings),
            waiters: Ranked::default_with(Rank::Waiters),
            watchers: Ranked::default_with(Rank::Watchers),
            failures: Limiter::new(Rank::Failures, limits::FAIL_WINDOW),
            connects: Limiter::new(Rank::Connects, limits::CONNECT_WINDOW),
            new_codes: Limiter::new(Rank::NewCodes, limits::NEW_CODE_WINDOW),
            conns: Ranked::default_with(Rank::Conns),
            next_conn: AtomicU64::new(1),
            started_at: Instant::now(),
            video_bytes: Arc::default(),
            file_bytes: Arc::default(),
            audio_bytes: Arc::default(),
            ctrl_bytes: Arc::default(),
            direct_bytes: Arc::default(),
            sessions_started: AtomicU64::new(0),
            sessions_ended: AtomicU64::new(0),
            blocked_ips: Mutex::default(),
            file_limit_override: std::sync::atomic::AtomicI64::new(-1),
            last_remote_codes_pull_ms: AtomicU64::new(0),
        }))
    }

    #[cfg(test)]
    pub(super) fn new_for_test(cfg: Config) -> Result<Arc<Self>> {
        Self::new_with_authorizer(cfg, Arc::new(TestRelayAuthorizer(true)))
    }

    #[cfg(test)]
    pub(super) fn new_for_test_with_fabric(
        cfg: Config,
        fabric_cfg: FabricConfig,
    ) -> Result<Arc<Self>> {
        Self::new_with_authorizer_and_fabric(cfg, Arc::new(TestRelayAuthorizer(true)), fabric_cfg)
    }

    /// 启动后台定期控制码快照同步任务（仅当配置了 AIRHAND_CODES_SYNC_URL 时生效）
    pub fn spawn_codes_sync(self: &Arc<Self>) {
        if self.bindings.lock().remote_config().is_none() {
            return;
        }
        let broker = Arc::clone(self);
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(Duration::from_secs(30));
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            ticker.tick().await; // 跳过启动即刻 tick（启动时已拉过一次）
            loop {
                ticker.tick().await;
                broker.refresh_codes_from_remote(Duration::from_secs(10)).await;
            }
        });
    }

    /// 按需/定期拉取远端共享控制码快照，受 min_interval 节流保护，避免高频回源
    pub(super) async fn refresh_codes_from_remote(&self, min_interval: Duration) {
        let Some(cfg) = self.bindings.lock().remote_config().cloned() else {
            return;
        };
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64);
        let min_ms = min_interval.as_millis() as u64;
        let prev = self.last_remote_codes_pull_ms.load(Ordering::Relaxed);
        if now_ms.saturating_sub(prev) < min_ms {
            return;
        }
        if self
            .last_remote_codes_pull_ms
            .compare_exchange(prev, now_ms, Ordering::Relaxed, Ordering::Relaxed)
            .is_err()
        {
            return;
        }
        match tokio::task::spawn_blocking(move || crate::codes::fetch_remote_snapshot(&cfg)).await {
            Ok(Ok(snap)) => {
                let merged = self.bindings.lock().merge_remote_snapshot(snap);
                if merged > 0 {
                    info!("remote codes sync: merged {merged} updated control code(s)");
                }
            }
            Ok(Err(e)) => {
                warn!("remote codes sync pull failed: {e}");
            }
            Err(e) => {
                warn!("remote codes sync task join failed: {e}");
            }
        }
    }

    pub fn mode(&self) -> fabric::ServerMode {
        self.mode
    }

    pub fn relay_id(&self) -> u16 {
        self.relay_id
    }

    pub fn probe_metrics(&self) -> &Arc<fabric::ProbeMetrics> {
        &self.probe_metrics
    }

    pub fn ticket_authority(&self) -> Option<&Arc<crate::ticket::TicketAuthority>> {
        self.ticket_authority.as_ref()
    }

    pub fn ticket_pubkey_hex(&self) -> Option<String> {
        self.ticket_authority
            .as_ref()
            .map(|a| a.public_key_hex())
            .or_else(|| self.ticket_verifier.as_ref().map(|v| v.public_key_hex()))
    }

    pub fn effective_file_limit(&self) -> Option<u64> {
        match self.file_limit_override.load(Ordering::Relaxed) {
            -1 => self.cfg.file_limit,
            -2 => None,
            v if v >= 0 => Some(v as u64),
            _ => self.cfg.file_limit,
        }
    }

    /// 管理员动态调整中继文件大小限制（`None` 表示不限，`Some(0)` 禁止中转文件）
    pub fn admin_set_file_limit(&self, limit: Option<u64>) {
        let raw = match limit {
            None => -2,
            Some(v) => v.min(i64::MAX as u64) as i64,
        };
        self.file_limit_override.store(raw, Ordering::Relaxed);
        info!(relay_id = self.relay_id, ?limit, "admin updated runtime relay file limit");
    }

    /// 管理员同步最新 IP 黑名单，实时阻断恶意来源
    pub fn admin_sync_ip_blacklist(&self, ips: Vec<std::net::IpAddr>) {
        let canonical: std::collections::HashSet<std::net::IpAddr> =
            ips.into_iter().map(|ip| ip.to_canonical()).collect();
        *self.blocked_ips.lock().unwrap() = canonical;
    }

    /// 管理员强制终止指定活跃会话（同时覆盖本地中转与无状态边缘会话）
    pub fn admin_kill_session(&self, session_id: u64) -> bool {
        let had_local = self.sessions.lock().contains_key(&session_id);
        if had_local {
            self.end_session(session_id);
        }
        let had_edge = self.admin_kill_edge_session(session_id);
        if had_local || had_edge {
            info!(relay_id = self.relay_id, session_id, "admin terminated live session");
        }
        had_local || had_edge
    }

    /// 管理员强制踢下线指定控制码对应的在线被控端，并切断其全部活跃会话
    pub fn admin_kick_host(&self, code: u32) -> bool {
        let conn = {
            let hosts = self.hosts.lock();
            hosts.get(&code).map(|h| h.conn.clone())
        };
        let Some(conn) = conn else {
            return false;
        };
        conn.close(VarInt::from_u32(close::SIGNAL), b"kicked by admin");
        let sids: Vec<u64> = {
            let sessions = self.sessions.lock();
            sessions
                .iter()
                .filter(|(_, s)| s.host_code == code)
                .map(|(&sid, _)| sid)
                .collect()
        };
        for sid in sids {
            self.end_session(sid);
        }
        info!(relay_id = self.relay_id, code, "admin kicked online host");
        true
    }

    /// 采集本节点的完整实时 NOC 遥测快照（严格独立按序加锁，永不跨 await）
    pub fn telemetry_snapshot(
        &self,
        relay_addr: &str,
        server_name: Option<&str>,
    ) -> TelemetrySnapshot {
        let now = Instant::now();
        let hosts: Vec<TelemetryHost> = {
            let map = self.hosts.lock();
            map.iter()
                .map(|(&code, h)| TelemetryHost {
                    code,
                    name: h.name.clone(),
                    os: h.os.clone(),
                    ip: h.conn.remote_address().ip().to_canonical().to_string(),
                    rtt_ms: h.conn.rtt().as_millis().min(u32::MAX as u128) as u32,
                    uptime_sec: now.saturating_duration_since(h.connected_at).as_secs(),
                    active_sessions: h.sessions.load(Ordering::Relaxed),
                    ready: h.ready,
                })
                .collect()
        };
        let (mut sessions, sessions_starting) = {
            let map = self.sessions.lock();
            let mut starting = 0usize;
            let mut list = Vec::with_capacity(map.len());
            for (&session_id, s) in map.iter() {
                let started = s.started();
                if !started {
                    starting += 1;
                }
                let h_stats = s.host.1.stats();
                let c_stats = s.ctrl.1.stats();
                let sent = h_stats.path.sent_packets + c_stats.path.sent_packets;
                let lost = h_stats.path.lost_packets + c_stats.path.lost_packets;
                let loss_pct = if sent > 0 {
                    ((lost as f64) * 100.0 / (sent as f64)).min(100.0)
                } else {
                    0.0
                };
                list.push(TelemetrySession {
                    session_id,
                    host_code: s.host_code,
                    host_name: s.host_name.clone(),
                    host_os: s.host_os.clone(),
                    host_ip: s.host.1.remote_address().ip().to_canonical().to_string(),
                    ctrl_name: s.ctrl_name.clone(),
                    ctrl_os: s.ctrl_os.clone(),
                    ctrl_ip: s.ctrl.1.remote_address().ip().to_canonical().to_string(),
                    started,
                    duration_sec: now.saturating_duration_since(s.created).as_secs(),
                    host_rtt_ms: s.host.1.rtt().as_millis().min(u32::MAX as u128) as u32,
                    ctrl_rtt_ms: s.ctrl.1.rtt().as_millis().min(u32::MAX as u128) as u32,
                    loss_pct,
                    video_bytes: s.video_bytes.load(Ordering::Relaxed),
                    file_bytes: s.file_bytes.load(Ordering::Relaxed),
                    audio_bytes: s.audio_bytes.load(Ordering::Relaxed),
                    ctrl_bytes: s.ctrl_bytes.load(Ordering::Relaxed),
                    frame_streams: s.frames[0].saturating_add(s.frames[1]),
                    file_streams: s.files[0].saturating_add(s.files[1]),
                    direct_path: s.direct_path_str().to_string(),
                    direct_rtt_ms: s.direct_rtt_ms.load(Ordering::Relaxed),
                    direct_loss_pct: f64::from(s.direct_loss_pct_x100.load(Ordering::Relaxed)) / 100.0,
                    direct_bytes: s.direct_bytes.load(Ordering::Relaxed),
                    host_relay_id: self.relay_id,
                    ctrl_relay_id: self.relay_id,
                    relay_epoch: 0,
                    route_kind: "single",
                });
            }
            (list, starting)
        };
        // 单独读取 fabric 路由表填充每条会话当前实际经过的边缘节点与代际（绝不嵌套锁）
        for s in &mut sessions {
            if let Some((route, epoch)) = self.session_route_for(s.session_id) {
                s.relay_epoch = epoch;
                match route {
                    airhand_proto::relay_fabric::RelayRoute::SingleHop { relay_id } => {
                        s.host_relay_id = relay_id;
                        s.ctrl_relay_id = relay_id;
                        s.route_kind = "single";
                    }
                    airhand_proto::relay_fabric::RelayRoute::BackboneTwoHop {
                        host_relay_id,
                        ctrl_relay_id,
                    } => {
                        s.host_relay_id = host_relay_id;
                        s.ctrl_relay_id = ctrl_relay_id;
                        s.route_kind = "two_hop";
                    }
                }
            }
        }
        let edge_sessions = self.edge_sessions_snapshot(now);
        let (fixed_codes, retired_codes) = {
            let bindings = self.bindings.lock();
            (bindings.len(), bindings.retired_len())
        };
        let blocked_ips_count = self.blocked_ips.lock().unwrap().len();
        TelemetrySnapshot {
            relay_id: self.relay_id,
            mode: self.mode.as_str().to_string(),
            relay_addr: relay_addr.to_string(),
            server_name: server_name.map(str::to_string),
            ticket_pubkey_hex: self.ticket_pubkey_hex(),
            uptime_sec: now.saturating_duration_since(self.started_at).as_secs(),
            hosts_online: hosts.len(),
            sessions_active: sessions.len().max(edge_sessions.len()),
            sessions_starting,
            fixed_codes,
            retired_codes,
            total_video_bytes: self.video_bytes.load(Ordering::Relaxed),
            total_file_bytes: self.file_bytes.load(Ordering::Relaxed),
            total_audio_bytes: self.audio_bytes.load(Ordering::Relaxed),
            total_ctrl_bytes: self.ctrl_bytes.load(Ordering::Relaxed),
            total_direct_bytes: self.direct_bytes.load(Ordering::Relaxed),
            sessions_started_total: self.sessions_started.load(Ordering::Relaxed),
            sessions_ended_total: self.sessions_ended.load(Ordering::Relaxed),
            file_limit_bytes: self.effective_file_limit(),
            blocked_ips_count,
            hosts,
            sessions,
            edge_sessions,
        }
    }

    async fn verify_account(&self, token: String) -> Option<VerifiedAccount> {
        timeout(AUTH_TIMEOUT, self.relay_authorizer.account(token))
            .await
            .ok()
            .flatten()
    }

    async fn account_room(&self, token: String) -> Option<airhand_proto::signal::AccountRoom> {
        let account = self.verify_account(token).await?;
        let room_id = tokens::hmac_sha256(
            &self.key,
            &[b"yunshu account room id v1\0", account.id.as_bytes()],
        );
        let id: [u8; 16] = room_id[..16].try_into().ok()?;
        let key = tokens::hmac_sha256(
            &self.key,
            &[b"yunshu account room key v1\0", account.id.as_bytes()],
        );
        let room_hex = id
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        let expires = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?
            .as_secs()
            + 90;
        let payload = format!(
            "v1.{room_hex}.{expires}.{}",
            u8::from(account.relay_allowed)
        );
        let signing = tokens::hmac_sha256(&self.key, &[b"yunshu scandrop ticket signing v1\0"]);
        let mac = tokens::hmac_sha256(&signing, &[payload.as_bytes()]);
        let mac_hex = mac
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        Some(airhand_proto::signal::AccountRoom {
            id,
            key,
            relay_allowed: Some(account.relay_allowed),
            ws_ticket: Some(format!("{payload}.{mac_hex}")),
        })
    }

    /// 周期性清理过期数据。
    pub async fn janitor(self: Arc<Self>) {
        let mut tick = tokio::time::interval(Duration::from_secs(5));
        let mut next_expiry = Instant::now();
        loop {
            tick.tick().await;
            let now = Instant::now();
            self.expire_reserved(now);
            self.expire_sessions(now);
            self.expire_edge_sessions(now);
            {
                let mut state = self.direct_rendezvous.lock().unwrap();
                let expired: Vec<_> = state
                    .by_id
                    .iter()
                    .filter(|(_, r)| {
                        r.started.elapsed() >= DIRECT_RENDEZVOUS_TTL
                            || r.controller.conn.close_reason().is_some()
                            || r.host.conn.close_reason().is_some()
                    })
                    .map(|(id, _)| *id)
                    .collect();
                for id in expired {
                    state.finish(id)
                }
            }
            self.failures.cleanup();
            self.connects.cleanup();
            self.new_codes.cleanup();
            if now >= next_expiry {
                self.expire_bindings();
                next_expiry = now + Duration::from_secs(3600);
            }
        }
    }

    /// 等绑定表落盘（在任何 broker 锁之外等）。超时记日志，按内存里的状态继续
    async fn persisted(&self, barrier: Barrier) {
        if !barrier.wait(PERSIST_WAIT).await {
            warn!(
                "control code database: still not written after {} s, carrying on without waiting \
                 (the change already applies, and is still being written)",
                PERSIST_WAIT.as_secs()
            );
        }
    }

    /// 等到现在为止的绑定变化都落盘（退出时调用）
    pub async fn flush_bindings(&self) {
        let barrier = self.bindings.lock().barrier();
        self.persisted(barrier).await;
    }

    /// 服务器现在的状况（定时记进日志）
    pub fn stats(&self) -> Stats {
        // 一把一把地拿（写在一个表达式里的话，几把锁的守卫会一直活到表达式结束，同时拿着）
        let hosts = self.hosts.lock().len();
        let (sessions, starting) = self.session_counts();
        let (fixed, retired) = {
            let bindings = self.bindings.lock();
            (bindings.len(), bindings.retired_len())
        };
        Stats {
            hosts,
            sessions,
            starting,
            fixed,
            retired,
        }
    }

    /// 启动以来文件流（剪贴板里的文件）一共经中转转发了多少字节
    pub fn relayed_file_bytes(&self) -> u64 {
        self.file_bytes.load(Ordering::Relaxed)
    }

    pub async fn handle_incoming(self: Arc<Self>, incoming: quinn::Incoming) {
        let peer = incoming.remote_address();
        let conn = match timeout(HANDSHAKE_TIMEOUT, incoming).await {
            Ok(Ok(c)) => c,
            Ok(Err(e)) => {
                debug!(%peer, "handshake failed: {e}");
                return;
            }
            Err(_) => {
                debug!(%peer, "handshake timed out");
                return;
            }
        };

        // M4 节点间骨干网隧道分流（ALPN == BACKBONE_ALPN）
        let alpn_is_backbone = conn
            .handshake_data()
            .and_then(|d| d.downcast::<quinn::crypto::rustls::HandshakeData>().ok())
            .and_then(|d| d.protocol)
            .is_some_and(|p| p.as_slice() == airhand_proto::BACKBONE_ALPN);
        if alpn_is_backbone {
            if let Some(mesh) = self.backbone.clone() {
                let broker_s = self.clone();
                let broker_d = self.clone();
                mesh.serve_inbound(
                    conn,
                    move |hdr, recv| broker_s.deliver_backbone_stream(hdr, recv),
                    move |epoch, payload| broker_d.deliver_backbone_datagram(epoch, payload),
                )
                .await;
            } else {
                conn.close(VarInt::from_u32(close::SIGNAL), b"backbone not enabled");
            }
            return;
        }

        // 管理员实时 IP 黑名单拦截（2s 内全集群生效）
        let canonical_ip = peer.ip().to_canonical();
        if self.blocked_ips.lock().unwrap().contains(&canonical_ip) {
            info!(%peer, "rejected connection from admin-blocked IP");
            conn.close(
                VarInt::from_u32(close::TOO_MANY_CONNECTIONS),
                b"ip blocked by admin",
            );
            return;
        }

        // 握手完成之后才算（地址已经验证过，伪造源地址占不了别人的名额）
        let Some(_slot) = self.admit(limiter_key(peer.ip())) else {
            info!(%peer, "too many connections from this network, refusing");
            conn.close(
                VarInt::from_u32(close::TOO_MANY_CONNECTIONS),
                b"too many connections from this network",
            );
            return;
        };
        if let Err(e) = self.handle_conn(conn.clone(), peer).await {
            debug!(%peer, "connection ended: {e:#}");
        }
        conn.close(VarInt::from_u32(0), b"bye");
    }

    async fn handle_conn(
        self: &Arc<Self>,
        conn: quinn::Connection,
        peer: SocketAddr,
    ) -> Result<()> {
        let conn_id = self.next_conn.fetch_add(1, Ordering::Relaxed);
        let (mut send, mut recv) = timeout(HANDSHAKE_TIMEOUT, conn.accept_bi())
            .await
            .context("timed out waiting for the control stream")??;
        let mut buf = Vec::new();
        let got = timeout(
            HANDSHAKE_TIMEOUT,
            read_frame(&mut recv, MAX_SIGNAL_MSG, &mut buf),
        )
        .await
        .context("timed out waiting for Hello")??;
        if !got {
            bail!("peer closed the stream");
        }
        let ClientHello {
            version,
            role,
            mut name,
            mut os,
        } = framing::decode_known(&buf).context("the first message must be Hello")?;
        let mut hello = ServerHello::new(self.effective_file_limit());
        hello.direct_lookup = Some(true);
        hello.direct_auth = Some(true);
        hello.account_devices = Some(true);
        hello.relay_fabric = self.mode.is_coordinator().then_some(true);
        write_msg(&mut send, &hello).await?;
        if version != SIGNAL_VERSION {
            info!(%peer, version, "rejected client: signal version mismatch");
            send.finish()?;
            // 等 Hello 被确认送达再关闭，不靠固定延时。
            let _ = timeout(HANDSHAKE_TIMEOUT, send.stopped()).await;
            return Ok(());
        }
        anyhow::ensure!(role.is_known(), "unknown role {role:?}");
        for field in [&mut name, &mut os] {
            if let Some((end, _)) = field.char_indices().nth(64) {
                field.truncate(end);
            }
        }
        info!(%peer, conn_id, ?role, %name, %os, version, "client connected");

        let (tx, rx) = mpsc::channel::<ServerMsg>(64);
        let (presence, snapshots) = watch::channel(DevicePresence::default());
        let tx = SignalTx {
            tx,
            presence,
            conn: conn.clone(),
        };
        let writer_conn = conn.clone();
        let writer = tokio::spawn(async move {
            writer_loop(send, rx, snapshots).await;
            writer_conn.close(VarInt::from_u32(close::SIGNAL), b"signal writer ended");
        });
        let acceptor = tokio::spawn(self.clone().accept_lanes(conn.clone(), conn_id, role));
        let datagrams = tokio::spawn(self.clone().relay_datagrams(conn.clone(), conn_id));

        // 被控端注册到的控制码：断开时按它直接找到自己的登记，不用遍历所有被控端
        let mut host_code = None;
        let res = match role {
            Role::Host => {
                let host = HostConn {
                    conn: &conn,
                    conn_id,
                    peer,
                    name: &name,
                    os: &os,
                    tx: &tx,
                };
                self.host_loop(&host, recv, &mut buf, &mut host_code).await
            }
            _ => {
                self.controller_loop(conn_id, peer, name, os, tx, recv, &mut buf)
                    .await
            }
        };

        acceptor.abort();
        datagrams.abort();
        writer.abort();
        self.cleanup_conn_fabric(conn_id);
        if let Some(code) = host_code {
            self.unregister(conn_id, code);
        }
        info!(%peer, conn_id, ?role, "client disconnected");
        res
    }
}
