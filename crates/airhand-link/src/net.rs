//! QUIC 连接与信令握手（被控端与控制端共用）。
//!
//! # 服务器证书
//!
//! 配置了指纹（[`Trust::Pinned`]）就只认那一个。没有配置时**第一次连上时记下服务器的指纹**（[`Trust::FirstUse`]，
//! 由各端的 [`TrustStore`] 保存），之后只认它，证书变了就报 [`Problem::CertMismatch`]：
//! 第一次连接之后，中间人就冒充不了服务器了。记下的指纹跟着服务器地址走，换了服务器重新记。
//!
//! # 地址
//!
//! 服务器的域名可能同时有 IPv6 和 IPv4 地址，而本机不一定能用 IPv6：按 RFC 8305（Happy Eyeballs）
//! 把两种地址交替排好，每隔 250 ms 多试一个，先连上的那个胜出。
//!
//! # 直连
//!
//! 连中转的 UDP socket 也是打洞、直连用的那一个（服务器看到的就是它在 NAT 上的映射，见 [`crate::direct`]）：
//! [`Signal`] 带着它的 [`Endpoint`] 和 [`Punch`]。被控端在它上面接受控制端连过来的直连（[`crate::direct::DirectHub`]）。

use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::wire::read_frame;
use airhand_proto::framing;
use airhand_proto::signal::{ClientHello, ClientMsg, ServerHello};
use airhand_proto::{ALPN, MAX_SIGNAL_MSG, Role, SIGNAL_VERSION};
use anyhow::{Context, Result, anyhow, bail};
use quinn::crypto::rustls::QuicClientConfig;
use quinn::{
    ClientConfig, Connection, Endpoint, EndpointConfig, RecvStream, SendStream, TransportConfig,
    VarInt,
};
use rustls::DigitallySignedStruct;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::CryptoProvider;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::task::JoinSet;
use tracing::{info, warn};

use crate::direct::Punch;
use crate::problem::Problem;
use crate::udp::{InterfaceRoute, PhysicalRoutes};

/// 连接中转服务器所需的配置：桌面客户端编译进程序，网页控制台从环境变量读取。
/// 备用协调器节点（地址 + 可选固定 SHA-256 证书指纹）
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CoordinatorEndpoint {
    pub server: String,
    pub fingerprint: Option<[u8; 32]>,
}

/// 解析逗号分隔的多协调器列表：`host1:4433#fp1,host2:4433#fp2`（`#fp` 可选）。
pub fn parse_servers_spec(raw: &str) -> Vec<CoordinatorEndpoint> {
    let mut out = Vec::new();
    for entry in raw.split(',') {
        let entry = entry.trim();
        if entry.is_empty() {
            continue;
        }
        let (addr, fp_str) = match entry.split_once('#') {
            Some((a, f)) => (a.trim(), f.trim()),
            None => (entry, ""),
        };
        if addr.is_empty() {
            continue;
        }
        let fingerprint = if fp_str.is_empty() {
            None
        } else {
            parse_fingerprint(fp_str).ok().flatten()
        };
        out.push(CoordinatorEndpoint {
            server: addr.to_string(),
            fingerprint,
        });
    }
    out
}

#[derive(Clone)]
pub struct LinkConfig {
    /// 中转服务器地址 `host:port`（UDP）
    pub server: String,
    /// 怎样校验服务器的证书（见模块说明）
    pub trust: Trust,
    /// 告诉服务器的本机名称（被控端的托盘里显示"谁在控制"），空字符串表示不知道
    pub name: String,
    /// 本机操作系统，仅用于展示
    pub os: String,
    /// Reads current account credentials at admission time, only for a trusted first-party relay.
    pub relay_token: Option<Arc<dyn Fn() -> Option<String> + Send + Sync>>,
    /// 备用协调器列表（主节点失联时按 300ms Happy Eyeballs 并发自动故障转移）
    pub fallback_coordinators: Vec<CoordinatorEndpoint>,
    /// 跨重连共享的优先协调器下标（命中健康节点后下次直连，免去等待超时）
    pub preferred_coordinator: Arc<AtomicUsize>,
    /// Windows 上用户为 Airhand 指定的网卡名称。
    #[cfg(windows)]
    pub network_interface: Option<String>,
}

impl std::fmt::Debug for LinkConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LinkConfig")
            .field("server", &self.server)
            .field("pinned", &self.pinned())
            .field("name", &self.name)
            .field("os", &self.os)
            .finish()
    }
}

/// 怎样校验中转服务器的证书
#[derive(Clone)]
pub enum Trust {
    /// 配置了指纹：只认这一个
    Pinned([u8; 32]),
    /// 没有配置：第一次连上时记下服务器的指纹，之后只认它（Trust On First Use）
    FirstUse(Arc<dyn TrustStore>),
}

/// 第一次连上服务器时记下的证书指纹存在哪里（桌面版是 config.toml，Android 是应用的设置，网页控制台是数据目录里的文件）
pub trait TrustStore: Send + Sync + 'static {
    /// 之前为 `server` 记下的指纹
    fn load(&self, server: &str) -> Option<[u8; 32]>;
    /// 第一次连上 `server`：记下它的指纹
    fn save(&self, server: &str, fp: [u8; 32]);
}

/// 只记在内存里的 [`TrustStore`]（本次运行有效；测试、没有地方保存时用）
#[derive(Default)]
pub struct MemoryTrust(Mutex<Option<(String, [u8; 32])>>);

impl MemoryTrust {
    /// 预先知道的指纹（之前保存下来的），`server` 换了就不算数
    pub fn with(server: &str, fp: Option<[u8; 32]>) -> Self {
        Self(Mutex::new(fp.map(|fp| (server.to_string(), fp))))
    }
}

impl TrustStore for MemoryTrust {
    fn load(&self, server: &str) -> Option<[u8; 32]> {
        match &*self.0.lock().unwrap() {
            Some((s, fp)) if s == server => Some(*fp),
            _ => None,
        }
    }

    fn save(&self, server: &str, fp: [u8; 32]) {
        *self.0.lock().unwrap() = Some((server.to_string(), fp));
    }
}

impl LinkConfig {
    /// `fingerprint`：服务器日志里打印的 64 位十六进制指纹（允许用 `:` 或空白分隔）。
    /// 空字符串表示没有配置：第一次连上时记下服务器的指纹（先只记在内存里，用 [`LinkConfig::with_store`] 换成能保存下来的）。
    pub fn new(
        server: impl Into<String>,
        fingerprint: &str,
        name: impl Into<String>,
        os: impl Into<String>,
    ) -> Result<Self> {
        let trust = match parse_fingerprint(fingerprint)? {
            Some(fp) => Trust::Pinned(fp),
            None => Trust::FirstUse(Arc::new(MemoryTrust::default())),
        };
        Ok(Self {
            server: server.into(),
            trust,
            name: name.into(),
            os: os.into(),
            relay_token: None,
            fallback_coordinators: Vec::new(),
            preferred_coordinator: Arc::new(AtomicUsize::new(0)),
            #[cfg(windows)]
            network_interface: None,
        })
    }

    /// 附加备用协调器列表（用于双机无主多活故障转移）
    pub fn with_fallbacks(mut self, fallbacks: Vec<CoordinatorEndpoint>) -> Self {
        self.fallback_coordinators = fallbacks;
        self
    }

    /// 设置初始优先协调器下标（例如从磁盘恢复上次健康的节点）
    pub fn with_preferred_coordinator(self, idx: usize) -> Self {
        self.preferred_coordinator.store(idx, Ordering::Relaxed);
        self
    }

    /// 读取当前胜出的健康协调器下标（0 表示主节点，>=1 表示备用节点）
    pub fn preferred_coordinator_index(&self) -> usize {
        self.preferred_coordinator.load(Ordering::Relaxed)
    }

    /// 构造包含主节点与全部备用节点的 [`crate::relay_pool::CoordinatorPool`]
    pub fn coordinator_pool(&self) -> crate::relay_pool::CoordinatorPool {
        let mut nodes = Vec::with_capacity(1 + self.fallback_coordinators.len());
        let mut primary = self.clone();
        primary.fallback_coordinators.clear();
        nodes.push(primary);
        for fb in &self.fallback_coordinators {
            if fb.server.trim().is_empty() || fb.server == self.server {
                continue;
            }
            let trust = match fb.fingerprint {
                Some(fp) => Trust::Pinned(fp),
                None => match &self.trust {
                    Trust::FirstUse(store) => Trust::FirstUse(store.clone()),
                    Trust::Pinned(_) => Trust::FirstUse(Arc::new(MemoryTrust::default())),
                },
            };
            nodes.push(LinkConfig {
                server: fb.server.clone(),
                trust,
                name: self.name.clone(),
                os: self.os.clone(),
                relay_token: self.relay_token.clone(),
                fallback_coordinators: Vec::new(),
                preferred_coordinator: self.preferred_coordinator.clone(),
                #[cfg(windows)]
                network_interface: self.network_interface.clone(),
            });
        }
        crate::relay_pool::CoordinatorPool::new(nodes)
            .with_shared_preferred(self.preferred_coordinator.clone())
    }

    /// 没有配置指纹时，第一次连上时记下的指纹存进 `store`（配置了指纹时不用它）
    pub fn with_store(mut self, store: Arc<dyn TrustStore>) -> Self {
        if let Trust::FirstUse(_) = self.trust {
            self.trust = Trust::FirstUse(store);
        }
        self
    }

    /// Credentials are scoped to a build-configured relay and its certificate, independent of TOFU.
    pub fn matches_pinned_relay(&self, addr: &str, fingerprint: &str) -> bool {
        let Trust::Pinned(actual) = self.trust else {
            return false;
        };
        let Ok(expected_addr) = crate::invite::normalize_addr(addr) else {
            return false;
        };
        crate::invite::normalize_addr(&self.server).ok().as_ref() == Some(&expected_addr)
            && parse_fingerprint(fingerprint).ok().flatten() == Some(actual)
    }

    /// 是否配置了固定的指纹（否则是第一次连上时记下的，见模块说明）
    pub fn pinned(&self) -> bool {
        matches!(self.trust, Trust::Pinned(_))
    }

    /// Read the current login at request time, never for first-use trust.
    pub(crate) fn account_token(&self) -> Option<airhand_proto::signal::RelayToken> {
        if !self.pinned() {
            return None;
        }
        (self.relay_token.as_ref()?)().map(Into::into)
    }

    /// 这次连接认哪个指纹：配置的，或者之前记下的；`None` 表示第一次连接，记下对方的
    fn expected(&self) -> Option<[u8; 32]> {
        match &self.trust {
            Trust::Pinned(fp) => Some(*fp),
            Trust::FirstUse(store) => store.load(&self.server),
        }
    }
}

/// 指纹写成 64 位小写十六进制（保存、日志里用）
pub fn format_fingerprint(fp: &[u8; 32]) -> String {
    fp.iter().map(|b| format!("{b:02x}")).collect()
}

/// 解析证书指纹：64 位十六进制，允许用 `:` 或空白分隔；空字符串表示没有配置（`None`）。
pub fn parse_fingerprint(s: &str) -> Result<Option<[u8; 32]>> {
    if let Some(c) = s
        .chars()
        .find(|c| !c.is_ascii_hexdigit() && *c != ':' && !c.is_ascii_whitespace())
    {
        bail!("the server certificate fingerprint contains {c:?}: expected 64 hex digits");
    }
    let hex: Vec<u8> = s.bytes().filter(u8::is_ascii_hexdigit).collect();
    if hex.is_empty() {
        return Ok(None);
    }
    if hex.len() != 64 {
        bail!(
            "the server certificate fingerprint must be 64 hex digits, got {}",
            hex.len()
        );
    }
    let mut out = [0u8; 32];
    for (b, pair) in out.iter_mut().zip(hex.chunks(2)) {
        *b = u8::from_str_radix(std::str::from_utf8(pair)?, 16)?;
    }
    Ok(Some(out))
}

/// 与服务器的连接状态（托盘 / 控制台按各自的界面语言显示）
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "lowercase")]
pub enum ServerState {
    /// 尚未配置中转服务器（首次启动引导态，不发起连接）
    Unconfigured,
    Connecting,
    Connected,
    /// 断开的原因（类型，由托盘 / 控制台按各自的界面语言显示）
    Disconnected {
        reason: Problem,
    },
}

/// 连接状态变化的回调
pub type Report = Arc<dyn Fn(ServerState) + Send + Sync>;

pub struct Signal {
    pub account_devices: bool,
    pub direct_lookup: bool,
    pub direct_auth: bool,
    pub relay_fabric: bool,
    pub conn: Connection,
    pub send: SendStream,
    pub recv: RecvStream,
    /// 一次粘贴经中转最多传多少（剪贴板里的文件，见 `airhand_proto::files`）：`None` 不限
    pub file_limit: Option<u64>,
    /// 连服务器的 endpoint：直连也用它（同一个 socket，见模块说明的"直连"）
    pub endpoint: Endpoint,
    /// 从这个 socket 发打洞包
    pub punch: Punch,
    /// 当前连接使用的本地网卡名称（如果能识别）
    pub nic: Option<String>,
    /// 检测到的全局代理 TUN 信息与绕行建议（仅检测到 TUN/Fake-IP 时为 `Some`）
    pub tun_proxy: Option<crate::nic::TunProxyInfo>,
}

/// 数据报的发送缓冲（见 [`transport_config`]），直连也一样。
/// 留足空间容纳单帧 `VIDEO_FEC` 突发，同时由发送端预留 [`crate::paths::VIDEO_FEC_HEADROOM`] 给高优控制/心跳/音频数据报，
/// 避免 16 KB 小缓冲被视频分片顶满后静默驱逐 `Probe`/`Ping`/`Ack`。
pub(crate) const DATAGRAM_SEND_BUFFER: usize = 1024 * 1024;

pub fn transport_config() -> TransportConfig {
    let mut t = TransportConfig::default();
    // 服务器不开双向流（信令流是客户端开的）；会话的通道是服务器转过来的单向流，每个会话每端几条，
    // 画面每帧一条（见 airhand_proto::session 的"帧流"），控制台同时开着好几个会话
    t.max_concurrent_bidi_streams(VarInt::from_u32(0));
    t.max_concurrent_uni_streams(VarInt::from_u32(1024));
    // 与服务端 30s 空闲超时对齐：每 2 秒保活刷新 NAT 映射，容忍 Wi-Fi 漫游/路由瞬时抖动不断线
    t.max_idle_timeout(Some(Duration::from_secs(30).try_into().unwrap()));
    t.keep_alive_interval(Some(Duration::from_secs(2)));
    t.stream_receive_window(VarInt::from_u32(16 * 1024 * 1024));
    t.receive_window(VarInt::from_u32(64 * 1024 * 1024));
    t.send_window(64 * 1024 * 1024);
    // 限制声音和控制数据报的排队时延。
    t.datagram_send_buffer_size(DATAGRAM_SEND_BUFFER);
    // 公网中转固定 1200B MTU 并关闭向上 PMTUD，彻底消除 PPPoE 1492 / IPv6 1280 路径黑洞丢包
    t.initial_mtu(1200);
    t.min_mtu(1200);
    t.mtu_discovery_config(None);
    // 国内直连/单跳中转 RTT 通常在 10–60ms；降低默认 333ms 初始 RTT，加快建连初期 BBR 爬坡与首包重传恢复
    t.initial_rtt(Duration::from_millis(50));
    // 降低对端延迟 ACK 上限并允许公网单包轻度乱序，防 Wi-Fi/ECMP 乱序误判丢包
    let mut ack_freq = quinn::AckFrequencyConfig::default();
    ack_freq.max_ack_delay(Some(Duration::from_millis(2)));
    ack_freq.reordering_threshold(VarInt::from_u32(2));
    t.ack_frequency_config(Some(ack_freq));
    // 中转路径保持保守 32 KiB 初始窗口，保护小带宽中转与家宽上行不因 BBR 2.885x 启动打满丢包
    let mut bbr = quinn::congestion::BbrConfig::default();
    bbr.initial_window(32 * 1024);
    t.congestion_controller_factory(Arc::new(bbr));
    t
}

/// 一次连接尝试的证书校验结果（TLS 错误经过 QUIC 之后只剩一段文字，用这些来可靠地识别）
#[derive(Default)]
struct Seen {
    /// 证书指纹不符
    mismatch: AtomicBool,
    /// 服务器出示的证书的指纹
    fp: Mutex<Option<[u8; 32]>>,
}

/// `expected`：只认这个指纹；`None` 表示第一次连接，什么证书都接受（指纹记在 `seen` 里）
fn tls_client_config(
    expected: Option<[u8; 32]>,
    seen: Arc<Seen>,
    alpn: Vec<u8>,
) -> Result<rustls::ClientConfig> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut tls = rustls::ClientConfig::builder_with_provider(provider.clone())
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(PinnedVerifier {
            provider,
            pin: expected,
            seen,
        }))
        .with_no_client_auth();
    tls.alpn_protocols = vec![alpn];
    Ok(tls)
}

/// `expected`：只认这个指纹；`None` 表示第一次连接，什么证书都接受（指纹记在 `seen` 里）
fn client_config_with_alpns(
    expected: Option<[u8; 32]>,
    seen: Arc<Seen>,
    alpns: Vec<Vec<u8>>,
) -> Result<ClientConfig> {
    let first = alpns.first().cloned().unwrap_or_else(|| ALPN.to_vec());
    let mut tls = tls_client_config(expected, seen, first)?;
    tls.alpn_protocols = alpns;
    let mut cfg = ClientConfig::new(Arc::new(QuicClientConfig::try_from(tls)?));
    cfg.transport_config(Arc::new(transport_config()));
    Ok(cfg)
}

/// `expected`：只认这个指纹；`None` 表示第一次连接，什么证书都接受（指纹记在 `seen` 里）
fn client_config(expected: Option<[u8; 32]>, seen: Arc<Seen>) -> Result<ClientConfig> {
    client_config_with_alpns(expected, seen, vec![ALPN.to_vec()])
}

/// 解析服务器地址，返回 (全部地址，按连接的先后排好, SNI)。
async fn resolve(addr: &str) -> Result<(Vec<SocketAddr>, String)> {
    let host = addr
        .rsplit_once(':')
        .map(|(h, _)| h)
        .unwrap_or(addr)
        .trim_matches(['[', ']']);
    let sni = if host.parse::<std::net::IpAddr>().is_ok() {
        "airhand".to_string()
    } else {
        host.to_string()
    };
    let addrs: Vec<SocketAddr> =
        tokio::time::timeout(Duration::from_secs(5), tokio::net::lookup_host(addr))
            .await
            .map_err(|_| anyhow!("DNS lookup timed out for {addr}"))?
            .with_context(|| format!("can't resolve {addr}"))?
            .filter(|a| !is_proxy_fake_ip(a.ip()))
            .collect();
    if addrs.is_empty() {
        bail!("{addr} has no usable IP address (check proxy Fake-IP settings)");
    }
    Ok((interleave(addrs), sni))
}

/// 过滤 Clash / Mihomo / sing-box / Surge 等透明代理下发的 Fake-IP（`198.18.0.0/15`、`fc00::/18`），
/// 确保 QUIC 中转与直连彻底绕过代理劫持。
fn is_proxy_fake_ip(ip: std::net::IpAddr) -> bool {
    match ip.to_canonical() {
        std::net::IpAddr::V4(v4) => {
            let o = v4.octets();
            o[0] == 198 && (o[1] == 18 || o[1] == 19)
        }
        std::net::IpAddr::V6(v6) => {
            let s = v6.segments();
            s[0] == 0xfc00 && (s[1] & 0xc000) == 0
        }
    }
}

/// RFC 8305：去掉重复的地址，IPv6 和 IPv4 交替排列，系统给的第一个地址的类型排在前面
fn interleave(addrs: Vec<SocketAddr>) -> Vec<SocketAddr> {
    let mut unique: Vec<SocketAddr> = Vec::with_capacity(addrs.len());
    for a in addrs {
        if !unique.contains(&a) {
            unique.push(a);
        }
    }
    let first_v6 = unique.first().is_some_and(SocketAddr::is_ipv6);
    let (mut a, mut b): (Vec<_>, Vec<_>) =
        unique.into_iter().partition(|x| x.is_ipv6() == first_v6);
    a.reverse();
    b.reverse();
    let mut out = Vec::with_capacity(a.len() + b.len());
    while let Some(x) = a.pop() {
        out.push(x);
        if let Some(y) = b.pop() {
            out.push(y);
        }
    }
    out.extend(b.into_iter().rev());
    out
}

type RelayAddress = (SocketAddr, Option<PhysicalRoutes>);

#[cfg(windows)]
async fn interface_addresses(name: &str, addrs: Vec<SocketAddr>) -> Result<Vec<RelayAddress>> {
    let ifaces = tokio::task::spawn_blocking(if_addrs::get_if_addrs).await??;
    let mut routes = [None; 2];
    for iface in ifaces
        .iter()
        .filter(|i| i.name.eq_ignore_ascii_case(name) && i.is_oper_up())
    {
        let ip = iface.ip();
        if let Some(index) = iface.index
            && crate::direct::usable_ip(ip)
        {
            routes[usize::from(ip.is_ipv6())].get_or_insert(InterfaceRoute { ip, index });
        }
    }
    let phys = PhysicalRoutes {
        v4: routes[0],
        v6: routes[1],
    };
    let addrs: Vec<_> = addrs
        .into_iter()
        .filter(|addr| routes[usize::from(addr.is_ipv6())].is_some())
        .map(|addr| (addr, Some(phys)))
        .collect();
    anyhow::ensure!(
        !addrs.is_empty(),
        "network interface {name:?} has no usable address for the relay"
    );
    Ok(addrs)
}

/// 连上了的一个地址：endpoint、打洞用的句柄、连接、对方证书的指纹
type Attempt = (Endpoint, Punch, Connection, [u8; 32]);

#[derive(Clone, Copy)]
enum AttemptMode {
    UdpPlain,
    UdpMasked,
    TcpTlsFallback,
}

/// 连上服务器的一个地址（QUIC over UDP 或 TCP/TLS 443 防 HOLB 兜底隧道）
async fn attempt(
    (addr, routes): RelayAddress,
    mode: AttemptMode,
    sni: Arc<str>,
    expected: Option<[u8; 32]>,
    mismatch: Arc<AtomicBool>,
) -> Result<Attempt> {
    let seen = Arc::new(Seen::default());
    let (socket, punch, runtime, masked, is_tcp) = match mode {
        AttemptMode::UdpPlain | AttemptMode::UdpMasked => {
            let masked = matches!(mode, AttemptMode::UdpMasked);
            let (socket, punch, runtime) = if crate::direct::is_tailscale_ip(addr.ip()) {
                crate::direct::bind_system_route(addr)
            } else {
                crate::direct::bind_relay(addr, masked, routes)
            }
            .with_context(|| match routes.and_then(|r| r.for_peer(addr)) {
                Some(route) => format!("can't bind a UDP socket to {}", route.ip),
                None => "can't create a UDP socket".into(),
            })?;
            (socket, punch, runtime, masked, false)
        }
        AttemptMode::TcpTlsFallback => {
            let tcp_seen = Arc::new(Seen::default());
            let tls_cfg = Arc::new(tls_client_config(
                expected,
                tcp_seen.clone(),
                crate::tcp_fallback::TCP_TUNNEL_ALPN.to_vec(),
            )?);
            let tcp_sock = crate::tcp_fallback::client::TcpTlsSocket::connect(addr, &sni, tls_cfg)
                .await
                .inspect_err(|_| {
                    if tcp_seen.mismatch.load(Ordering::Relaxed) {
                        mismatch.store(true, Ordering::Relaxed);
                    }
                })?;
            let (_, punch, runtime) = crate::direct::bind_relay(addr, false, None)
                .context("can't create auxiliary punch handle for TCP fallback")?;
            (
                tcp_sock as Arc<dyn quinn::AsyncUdpSocket>,
                punch,
                runtime,
                false,
                true,
            )
        }
    };
    let mut endpoint =
        Endpoint::new_with_abstract_socket(EndpointConfig::default(), None, socket, runtime)
            .context("can't create a QUIC endpoint")?;
    endpoint.set_default_client_config(client_config(expected, seen.clone())?);
    let result = endpoint.connect(addr, &sni)?.await;
    if seen.mismatch.load(Ordering::Relaxed) {
        mismatch.store(true, Ordering::Relaxed);
    }
    let conn = result.with_context(|| format!("can't connect to {addr}"))?;
    let fp = seen
        .fp
        .lock()
        .unwrap()
        .ok_or_else(|| anyhow!("{addr} didn't present a certificate"))?;
    info!(%addr, masked, is_tcp, "QUIC relay handshake completed");
    Ok((endpoint, punch, conn, fp))
}

/// Happy Eyeballs（RFC 8305）+ 校园网 DPI 伪装 + TCP/TLS 443 防 HOLB 自动竞速回退：
/// 1. 先按标准明文 QUIC（已清零 ECN 防黑洞）每隔 250 ms 依次尝试各地址；
/// 2. 随后并发发起 Long Header 无特征伪装握手（绕过拦截 QUIC Initial 的校园网/企业网 DPI）；
/// 3. 若所有 UDP 均被企业/医院/酒店防火墙一刀切封禁，自动回退到 TCP/TLS 443 防 HOLB 隧道。
async fn connect_any(
    server: &str,
    addrs: Vec<RelayAddress>,
    sni: String,
    expected: Option<[u8; 32]>,
    mismatch: Arc<AtomicBool>,
) -> Result<Attempt> {
    const PLAIN_STAGGER: Duration = Duration::from_millis(250);
    const MASKED_STAGGER: Duration = Duration::from_millis(500);
    const TCP_STAGGER: Duration = Duration::from_millis(900);
    type Attempts = JoinSet<Result<Attempt>>;
    let sni: Arc<str> = sni.into();
    let candidates: Vec<(RelayAddress, AttemptMode)> = addrs
        .iter()
        .map(|&a| (a, AttemptMode::UdpPlain))
        .chain(
            addrs
                .iter()
                .filter(|(addr, _)| !crate::direct::is_tailscale_ip(addr.ip()))
                .map(|&a| (a, AttemptMode::UdpMasked)),
        )
        .chain(
            addrs
                .iter()
                .filter(|(addr, _)| !crate::direct::is_tailscale_ip(addr.ip()))
                .map(|&a| (a, AttemptMode::TcpTlsFallback)),
        )
        .collect();
    let mut next = candidates.into_iter().peekable();
    let mut tasks: Attempts = JoinSet::new();
    let mut last_err: Option<anyhow::Error> = None;
    let spawn = |tasks: &mut Attempts, (addr, mode): (RelayAddress, AttemptMode)| {
        tasks.spawn(attempt(
            addr,
            mode,
            sni.clone(),
            expected,
            mismatch.clone(),
        ));
    };
    if let Some(first) = next.next() {
        spawn(&mut tasks, first);
    }
    let deadline = tokio::time::sleep(CONNECT_TIMEOUT);
    tokio::pin!(deadline);
    loop {
        let wait = match next.peek().map(|&(_, mode)| mode) {
            Some(AttemptMode::UdpMasked) => MASKED_STAGGER,
            Some(AttemptMode::TcpTlsFallback) => TCP_STAGGER,
            _ => PLAIN_STAGGER,
        };
        let stagger = tokio::time::sleep(wait);
        tokio::select! {
            _ = &mut deadline => {
                return Err(last_err.unwrap_or_else(|| anyhow!("timed out connecting to {server}")));
            }
            Some(done) = tasks.join_next() => match done {
                // 返回时 tasks 被丢掉，其它还在进行的尝试随之取消
                Ok(Ok(won)) => return Ok(won),
                Ok(Err(e)) => {
                    last_err = Some(e);
                    match next.next() {
                        Some(cand) => spawn(&mut tasks, cand),
                        None if tasks.is_empty() => return Err(last_err.unwrap()),
                        None => {}
                    }
                }
                Err(e) => return Err(anyhow!("connection attempt failed: {e}")),
            },
            _ = stagger, if next.peek().is_some() => {
                if let Some(cand) = next.next() {
                    spawn(&mut tasks, cand);
                }
            }
        }
    }
}

/// 连接到无状态边缘中转节点（Edge Relay）：
/// * 强制校验节点 32 字节 SHA-256 证书指纹（拒绝任何不匹配证书，防止伪造中转）；
/// * 支持同时声明 `RELAY_EDGE_ALPN` 与 `ALPN`（兼容 `relay` 与 `hybrid` 两种服务端模式）；
/// * 自动继承双栈 Happy Eyeballs、ECN 清零、DPI 伪装与 TCP/TLS 443 兜底能力。
pub(crate) async fn connect_pinned_edge(
    raw_addrs: &[String],
    expected_fp: [u8; 32],
    alpns: Vec<Vec<u8>>,
    routes: Option<PhysicalRoutes>,
) -> std::result::Result<(Endpoint, Punch, Connection), Problem> {
    let mut resolved: Vec<RelayAddress> = Vec::new();
    let mut sni: Option<String> = None;
    for raw in raw_addrs {
        if let Ok(sa) = raw.parse::<SocketAddr>() {
            if !crate::nic::is_fake_ip(sa.ip()) && !resolved.iter().any(|(a, _)| *a == sa) {
                resolved.push((sa, routes));
            }
            continue;
        }
        if let Ok((addrs, host_sni)) = resolve(raw).await {
            if sni.is_none() {
                sni = Some(host_sni);
            }
            for sa in addrs {
                if !resolved.iter().any(|(a, _)| *a == sa) {
                    resolved.push((sa, routes));
                }
            }
        }
    }
    if resolved.is_empty() {
        return Err(Problem::ServerUnreachable {
            detail: format!("no usable address for edge relay ({raw_addrs:?})"),
        });
    }
    let sni: Arc<str> = sni.unwrap_or_else(|| "airhand".to_string()).into();
    let mismatch = Arc::new(AtomicBool::new(false));
    let mut tasks: JoinSet<Result<Attempt>> = JoinSet::new();
    let mut candidates: Vec<(RelayAddress, AttemptMode)> = Vec::new();
    for &a in &resolved {
        candidates.push((a, AttemptMode::UdpPlain));
    }
    for &a in &resolved {
        if !crate::direct::is_tailscale_ip(a.0.ip()) {
            candidates.push((a, AttemptMode::UdpMasked));
        }
    }
    for &a in &resolved {
        if !crate::direct::is_tailscale_ip(a.0.ip()) {
            candidates.push((a, AttemptMode::TcpTlsFallback));
        }
    }
    let mut next = candidates.into_iter().peekable();
    let spawn_one = |tasks: &mut JoinSet<Result<Attempt>>,
                     (addr_route, mode): (RelayAddress, AttemptMode),
                     alpns: Vec<Vec<u8>>,
                     sni: Arc<str>,
                     mismatch: Arc<AtomicBool>| {
        tasks.spawn(async move {
            let (addr, phys) = addr_route;
            let seen = Arc::new(Seen::default());
            let (socket, punch, runtime) = match mode {
                AttemptMode::UdpPlain | AttemptMode::UdpMasked => {
                    let masked = matches!(mode, AttemptMode::UdpMasked);
                    if crate::direct::is_tailscale_ip(addr.ip()) {
                        crate::direct::bind_system_route(addr)?
                    } else {
                        crate::direct::bind_relay(addr, masked, phys)?
                    }
                }
                AttemptMode::TcpTlsFallback => {
                    let tcp_seen = Arc::new(Seen::default());
                    let tls_cfg = Arc::new(tls_client_config(
                        Some(expected_fp),
                        tcp_seen.clone(),
                        crate::tcp_fallback::TCP_TUNNEL_ALPN.to_vec(),
                    )?);
                    let tcp_sock =
                        crate::tcp_fallback::client::TcpTlsSocket::connect(addr, &sni, tls_cfg)
                            .await
                            .inspect_err(|_| {
                                if tcp_seen.mismatch.load(Ordering::Relaxed) {
                                    mismatch.store(true, Ordering::Relaxed);
                                }
                            })?;
                    let (_, punch, runtime) = crate::direct::bind_relay(addr, false, None)?;
                    (tcp_sock as Arc<dyn quinn::AsyncUdpSocket>, punch, runtime)
                }
            };
            let mut endpoint = Endpoint::new_with_abstract_socket(
                EndpointConfig::default(),
                None,
                socket,
                runtime,
            )?;
            endpoint.set_default_client_config(client_config_with_alpns(
                Some(expected_fp),
                seen.clone(),
                alpns,
            )?);
            let res = endpoint.connect(addr, &sni)?.await;
            if seen.mismatch.load(Ordering::Relaxed) {
                mismatch.store(true, Ordering::Relaxed);
            }
            let conn = res.with_context(|| format!("can't connect to edge relay {addr}"))?;
            let fp = seen
                .fp
                .lock()
                .unwrap()
                .ok_or_else(|| anyhow!("{addr} didn't present a certificate"))?;
            Ok((endpoint, punch, conn, fp))
        });
    };

    if let Some(first) = next.next() {
        spawn_one(&mut tasks, first, alpns.clone(), sni.clone(), mismatch.clone());
    }
    let deadline = tokio::time::sleep(CONNECT_TIMEOUT);
    tokio::pin!(deadline);
    let mut last_err: Option<anyhow::Error> = None;
    let won = loop {
        let wait = match next.peek().map(|&(_, mode)| mode) {
            Some(AttemptMode::UdpMasked) => Duration::from_millis(450),
            Some(AttemptMode::TcpTlsFallback) => Duration::from_millis(850),
            _ => Duration::from_millis(200),
        };
        let stagger = tokio::time::sleep(wait);
        tokio::select! {
            _ = &mut deadline => {
                break Err(last_err.unwrap_or_else(|| anyhow!("timed out connecting to edge relay")));
            }
            Some(done) = tasks.join_next() => match done {
                Ok(Ok(attempt)) => break Ok(attempt),
                Ok(Err(e)) => {
                    if mismatch.load(Ordering::Relaxed) {
                        break Err(e);
                    }
                    last_err = Some(e);
                    match next.next() {
                        Some(c) => spawn_one(&mut tasks, c, alpns.clone(), sni.clone(), mismatch.clone()),
                        None if tasks.is_empty() => break Err(last_err.unwrap()),
                        None => {}
                    }
                }
                Err(e) => break Err(anyhow!("edge relay attempt failed: {e}")),
            },
            _ = stagger, if next.peek().is_some() => {
                if let Some(c) = next.next() {
                    spawn_one(&mut tasks, c, alpns.clone(), sni.clone(), mismatch.clone());
                }
            }
        }
    };
    match won {
        Ok((ep, punch, conn, _fp)) => Ok((ep, punch, conn)),
        Err(e) => {
            if mismatch.load(Ordering::Relaxed) {
                Err(Problem::CertMismatch)
            } else {
                Err(Problem::from_error(e, |detail| Problem::ServerUnreachable { detail }))
            }
        }
    }
}

/// 连上服务器（QUIC + TLS，所有地址一起算）最多等这么久
const CONNECT_TIMEOUT: Duration = Duration::from_secs(8);

/// 连接服务器并完成 Hello 握手。
///
/// `first`：紧跟着 Hello 发的第一条消息（被控端的 `Register`），不等服务器回答 Hello，省一个往返。
/// 服务器按顺序读；版本不兼容时它回答完就关掉，这条消息也就没人看了。
///
/// 失败时返回的 [`Problem`]：证书指纹不符 → `CertMismatch`，版本不一致 → `Incompatible`，
/// 其它（解析地址、网络、超时……）→ `ServerUnreachable`。
pub async fn connect_signal(
    cfg: &LinkConfig,
    role: Role,
    first: Option<&ClientMsg>,
) -> std::result::Result<Signal, Problem> {
    let mismatch = Arc::new(AtomicBool::new(false));
    handshake(cfg, role, first, mismatch.clone())
        .await
        .map_err(|e| {
            if mismatch.load(Ordering::Relaxed) {
                Problem::CertMismatch
            } else {
                Problem::from_error(e, |detail| Problem::ServerUnreachable { detail })
            }
        })
}

/// 当配置了备用协调器时自动走 [`crate::relay_pool::CoordinatorPool`] Happy Eyeballs 并发故障转移；
/// 否则直接走单节点 [`connect_signal`]（零额外开销）。
pub async fn connect_signal_pooled(
    cfg: &LinkConfig,
    role: Role,
    first: Option<&ClientMsg>,
) -> std::result::Result<Signal, Problem> {
    if cfg.fallback_coordinators.is_empty() {
        return connect_signal(cfg, role, first).await;
    }
    let (_idx, sig) = cfg
        .coordinator_pool()
        .connect_any(role, first.cloned())
        .await?;
    Ok(sig)
}

/// Obtain this login's transfer room independently of control/host mode. An old
/// broker may ignore the extension. Time out without creating a control session.
pub async fn account_room(cfg: &LinkConfig) -> Option<airhand_proto::signal::AccountRoom> {
    use airhand_proto::signal::ServerMsg;
    let request = ClientMsg::AccountRoom {
        token: cfg.account_token()?,
    };
    tokio::time::timeout(Duration::from_secs(10), async {
        let mut signal = connect_signal_pooled(cfg, Role::Controller, Some(&request))
            .await
            .ok()?;
        let mut buf = Vec::new();
        loop {
            match crate::wire::read_msg::<_, ServerMsg>(
                &mut signal.recv,
                airhand_proto::MAX_SIGNAL_MSG,
                &mut buf,
            )
            .await
            .ok()??
            {
                ServerMsg::AccountRoom { room } => return room,
                ServerMsg::RelayDirectory { .. } => continue,
                _ => return None,
            }
        }
    })
    .await
    .ok()
    .flatten()
}

async fn handshake(
    cfg: &LinkConfig,
    role: Role,
    first: Option<&ClientMsg>,
    mismatch: Arc<AtomicBool>,
) -> Result<Signal> {
    let (mut resolved_addrs, sni) = match resolve(&cfg.server).await {
        Ok(res) => res,
        Err(e) => {
            // 当 Clash / Mihomo 全局或规则 DNS 劫持超时/拒绝时，允许后续经物理网卡直接查询公共 DNS 恢复
            let host = cfg
                .server
                .rsplit_once(':')
                .map(|(h, _)| h)
                .unwrap_or(&cfg.server)
                .trim_matches(['[', ']']);
            if host.parse::<std::net::IpAddr>().is_ok() {
                return Err(e);
            }
            warn!(server = %cfg.server, "system DNS resolve failed ({e:#}), attempting direct physical-NIC DNS");
            (Vec::new(), host.to_string())
        }
    };
    let default_route =
        |addrs: Vec<SocketAddr>| addrs.into_iter().map(|addr| (addr, None)).collect();
    #[cfg(windows)]
    let explicit_iface = cfg.network_interface.as_deref().filter(|s| !s.is_empty());
    #[cfg(not(windows))]
    let explicit_iface: Option<&str> = None;

    let mut auto_nic: Option<String> = None;
    let mut tun_proxy: Option<crate::nic::TunProxyInfo> = None;

    // Mesh destinations need the OS tunnel, including when Android has a bound
    // physical network. Avoid a doomed physical attempt and external DNS lookup.
    let mesh_only = !resolved_addrs.is_empty()
        && resolved_addrs
            .iter()
            .all(|a| crate::direct::is_tailscale_ip(a.ip()));
    let addrs: Vec<RelayAddress> = if mesh_only {
        default_route(resolved_addrs)
    } else if let Some(name) = explicit_iface {
        #[cfg(windows)]
        {
            interface_addresses(name, resolved_addrs).await?
        }
        #[cfg(not(windows))]
        {
            let _ = name;
            default_route(resolved_addrs)
        }
    } else {
        let discovery = crate::nic::discover(&cfg.server).await;
        let any_fake_ip = resolved_addrs
            .iter()
            .any(|a| crate::nic::is_fake_ip(a.ip()));
        let all_fake_ip = !resolved_addrs.is_empty()
            && resolved_addrs
                .iter()
                .all(|a| crate::nic::is_fake_ip(a.ip()));
        if let Some(mut tun) = discovery.tun {
            if any_fake_ip {
                tun.fake_ip = true;
            }
            warn!(
                tun = %tun.tun_nic,
                fake_ip = tun.fake_ip,
                bypass_nic = ?tun.bypass_nic,
                rules = ?tun.direct_rules,
                "TUN proxy detected; forcing direct UDP binding to physical NIC"
            );
            tun_proxy = Some(tun);
        }

        // 若系统 DNS 失败、返回了 Fake-IP（198.18.0.0/15 等）或检测到代理 TUN（含 Android VPN），
        // 直接经底层物理网卡/物理网络向公共 DNS 解析真实服务器 IP，彻底免疫全局/规则 DNS 污染。
        let need_direct_dns = resolved_addrs.is_empty() || any_fake_ip || tun_proxy.is_some();
        #[cfg(target_os = "android")]
        let need_direct_dns = need_direct_dns || crate::udp::android_physical_network() != 0;

        if need_direct_dns
            && let Some(port) = cfg
                .server
                .rsplit_once(':')
                .and_then(|(_, p)| p.parse::<u16>().ok())
        {
            let v4_route = discovery.physical.as_ref().and_then(|p| p.v4);
            #[cfg(target_os = "android")]
            let can_query = v4_route.is_some() || crate::udp::android_physical_network() != 0;
            #[cfg(not(target_os = "android"))]
            let can_query = v4_route.is_some();

            if can_query {
                let real = crate::nic::resolve_a_over_interface(&sni, port, v4_route).await;
                if !real.is_empty() {
                    info!(
                        server = %cfg.server,
                        nic = ?discovery.physical.as_ref().map(|p| &p.name),
                        real = ?real,
                        "resolved real relay IP via direct physical network DNS"
                    );
                    let mut merged = real;
                    for a in resolved_addrs {
                        if !crate::nic::is_fake_ip(a.ip()) && !merged.contains(&a) {
                            merged.push(a);
                        }
                    }
                    resolved_addrs = merged;
                }
            }
        }

        // 剔除所有代理 Fake-IP（除非真的没有任何真实地址时才保留兜底）
        if resolved_addrs
            .iter()
            .any(|a| !crate::nic::is_fake_ip(a.ip()))
        {
            resolved_addrs.retain(|a| !crate::nic::is_fake_ip(a.ip()));
        } else if all_fake_ip {
            warn!(server = %cfg.server, "only Fake-IP resolved; falling back to system route");
        }

        if resolved_addrs.is_empty() {
            bail!("{} has no usable IP address", cfg.server);
        }

        // Android 底层通过 android_setsocknetwork 将双栈 [::]:0 直接绑定至物理网络，
        // 不应按不含网关表的 if_addrs 做单栈 IPv4 绑定，以免丢失 IPv6 P2P。
        #[cfg(target_os = "android")]
        {
            if let Some(phys) = discovery.physical {
                auto_nic = Some(phys.name);
            }
            default_route(resolved_addrs)
        }
        #[cfg(not(target_os = "android"))]
        // Windows 具备精确默认网关路由表（GetIpForwardTable2），始终优先双栈绑定物理网卡以绕过含自定义名称的 TUN；
        // macOS / iOS / Linux 无网关 metric 表且存在 USB 扩展坞/Wi-Fi↔5G 切换，仅在检测到真实代理 TUN 或 Fake-IP 时
        // 绑定物理网卡双栈旁路，无代理时保持未绑定双栈 [::]:0 兼顾全网卡漫游、IPv6 与 Tailscale！
        if let Some(phys) = discovery.physical
            && (cfg!(windows) || tun_proxy.is_some() || any_fake_ip)
        {
            let phys_routes = PhysicalRoutes {
                v4: phys.v4,
                v6: phys.v6,
            };
            let mut candidates: Vec<RelayAddress> = Vec::new();
            for &addr in &resolved_addrs {
                if crate::nic::is_fake_ip(addr.ip()) || crate::direct::is_tailscale_ip(addr.ip()) {
                    continue;
                }
                let has_family = if addr.is_ipv6() {
                    phys.v6.is_some()
                } else {
                    phys.v4.is_some()
                };
                if has_family {
                    candidates.push((addr, Some(phys_routes)));
                }
            }
            if !candidates.is_empty() {
                auto_nic = Some(phys.name.clone());
                // 物理网卡优先，默认系统路由作为兜底（兼容仅通过企业内网专网路由可达的自建中转）
                candidates.extend(default_route(resolved_addrs));
                candidates
            } else {
                default_route(resolved_addrs)
            }
        } else {
            default_route(resolved_addrs)
        }
    };
    let expected = cfg.expected();
    let (endpoint, punch, conn, fp) =
        connect_any(&cfg.server, addrs, sni, expected, mismatch).await?;
    let (mut send, mut recv) = conn.open_bi().await?;
    let hello = ClientHello::new(role, cfg.name.clone(), cfg.os.clone());
    let mut out = framing::encode(&hello);
    if let Some(m) = first {
        framing::append_msg(&mut out, m);
    }
    send.write_all(&out).await?;
    let mut buf = Vec::new();
    let got = tokio::time::timeout(
        Duration::from_secs(8),
        read_frame(&mut recv, MAX_SIGNAL_MSG, &mut buf),
    )
    .await
    .map_err(|_| anyhow!("server handshake timed out"))??;
    if !got {
        bail!("the server closed the connection during the handshake");
    }
    let resp: ServerHello =
        framing::decode_known(&buf).context("unexpected answer from the server")?;
    // 对方说的是 Airhand 的协议（版本对不上也算）：第一次连接的话，记下它的指纹
    if let (Trust::FirstUse(store), None) = (&cfg.trust, expected) {
        info!(server = %cfg.server, fingerprint = %format_fingerprint(&fp), "first connection to this server, remembering its certificate");
        store.save(&cfg.server, fp);
    }
    if resp.version != SIGNAL_VERSION {
        return Err(Problem::Incompatible {
            server: resp.version,
            client: SIGNAL_VERSION,
        }
        .into());
    }
    let nic = {
        let local = endpoint.local_addr().ok();
        let peer = conn.remote_address();
        let detected = tokio::task::spawn_blocking(move || detect_active_nic(local, peer))
            .await
            .ok()
            .flatten();
        detected
            .or_else(|| explicit_iface.map(str::to_string))
            .or(auto_nic)
    };
    Ok(Signal {
        conn,
        send,
        recv,
        file_limit: resp.file_limit,
        direct_lookup: resp.direct_lookup.unwrap_or(false),
        direct_auth: resp.direct_auth.unwrap_or(false),
        account_devices: resp.account_devices.unwrap_or(false),
        relay_fabric: resp.relay_fabric.unwrap_or(false),
        endpoint,
        punch,
        nic,
        tun_proxy,
    })
}

/// 根据已连接的对端地址或本地绑定地址，解析当前生效的本地网卡名（供 HUD 与排障展示）。
fn detect_active_nic(local: Option<SocketAddr>, peer: SocketAddr) -> Option<String> {
    let mut ip = local.map(|a| a.ip()).filter(|ip| !ip.is_unspecified());
    if ip.is_none() {
        let bind = if peer.is_ipv6() {
            "[::]:0"
        } else {
            "0.0.0.0:0"
        };
        if let Ok(sock) = std::net::UdpSocket::bind(bind)
            && sock.connect(peer).is_ok()
            && let Ok(addr) = sock.local_addr()
            && !addr.ip().is_unspecified()
        {
            ip = Some(addr.ip());
        }
    }
    let ip = ip?;
    let ifaces = if_addrs::get_if_addrs().ok()?;
    ifaces.into_iter().find(|i| i.ip() == ip).map(|i| i.name)
}

/// 证书固定校验器：只比较叶子证书的 SHA-256 指纹，但仍然校验 TLS 1.3 握手签名。
/// `pin` 为 `None`（第一次连接）时什么证书都接受，指纹记进 `seen`。
struct PinnedVerifier {
    provider: Arc<CryptoProvider>,
    pin: Option<[u8; 32]>,
    seen: Arc<Seen>,
}

impl std::fmt::Debug for PinnedVerifier {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PinnedVerifier")
            .field("pin", &self.pin.map(|p| format_fingerprint(&p)))
            .finish()
    }
}

impl ServerCertVerifier for PinnedVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        let got: [u8; 32] = Sha256::digest(end_entity.as_ref()).into();
        *self.seen.fp.lock().unwrap() = Some(got);
        match self.pin {
            None => Ok(ServerCertVerified::assertion()),
            Some(pin) if got == pin => Ok(ServerCertVerified::assertion()),
            Some(_) => {
                self.seen.mismatch.store(true, Ordering::Relaxed);
                Err(rustls::Error::General(
                    "server certificate fingerprint mismatch".into(),
                ))
            }
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

/// 与服务器的断线重连（被控端、控制端共用）：
///
/// ```ignore
/// let mut reconnect = Reconnect::new(report.clone());
/// loop {
///     reconnect.begin();
///     let result = connect_once(..).await; // 一直运行到断开
///     reconnect.end("host", result).await;
/// }
/// ```
///
/// 带抖动的指数退避（0.5 → 10 秒）；连上后稳定超过 20 秒再断开就从头开始；
/// 版本不一致这类重试也没用的问题每分钟才重试一次。
pub struct Reconnect {
    report: Report,
    delay: Duration,
    started: Instant,
}

impl Reconnect {
    const FIRST: Duration = Duration::from_millis(500);
    const MAX: Duration = Duration::from_secs(10);
    const STABLE: Duration = Duration::from_secs(20);
    const FATAL: Duration = Duration::from_secs(60);

    pub fn new(report: Report) -> Self {
        Self {
            report,
            delay: Self::FIRST,
            started: Instant::now(),
        }
    }

    /// 开始一次连接
    pub fn begin(&mut self) {
        (self.report)(ServerState::Connecting);
        self.started = Instant::now();
    }

    /// 一次连接结束。`Ok` 表示需要立即重连（例如更换控制码）；`Err` 表示掉线：记录原因，等待后返回。
    ///
    /// [`connect_signal`] 的错误本身就是 [`Problem`]；其它（连上之后的）错误算作"连接断开"。
    pub async fn end(&mut self, role: &str, result: Result<()>) {
        let Err(err) = result else {
            self.delay = Self::FIRST;
            return;
        };
        let reason = Problem::from_error(err, |detail| Problem::ServerLost { detail });
        warn!("{role} disconnected from the server: {reason}");
        let wait = if reason.is_fatal() {
            Self::FATAL
        } else {
            if self.started.elapsed() > Self::STABLE {
                self.delay = Self::FIRST;
            }
            let d = self.delay;
            self.delay = (d * 2).min(Self::MAX);
            d + Duration::from_millis(rand::random_range(0..=d.as_millis() as u64 / 4))
        };
        (self.report)(ServerState::Disconnected { reason });
        tokio::time::sleep(wait).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn account_tokens_require_both_release_address_and_pin() {
        let pin = "ab".repeat(32);
        let trusted = LinkConfig::new("relay.example.com:4433", &pin, "test", "test").unwrap();
        assert!(trusted.matches_pinned_relay("relay.example.com:4433", &pin));
        assert!(!trusted.matches_pinned_relay("other.example.com:4433", &pin));
        assert!(!trusted.matches_pinned_relay("relay.example.com:4433", &"cd".repeat(32)));
        assert!(!trusted.matches_pinned_relay("relay.example.com:4433", ""));
        let tofu = LinkConfig::new("relay.example.com:4433", "", "test", "test").unwrap();
        assert!(!tofu.matches_pinned_relay("relay.example.com:4433", &pin));
    }

    #[test]
    fn fingerprint() {
        let hex = "3a".repeat(32);
        assert_eq!(parse_fingerprint(&hex).unwrap(), Some([0x3a; 32]));
        // 冒号、空白分隔，大小写都可以
        let colons = ["3A"; 32].join(":");
        assert_eq!(parse_fingerprint(&colons).unwrap(), Some([0x3a; 32]));
        assert_eq!(
            parse_fingerprint(&format!(" {} \n", ["3a"; 32].join(" "))).unwrap(),
            Some([0x3a; 32])
        );
        assert_eq!(parse_fingerprint("").unwrap(), None);
        assert_eq!(parse_fingerprint("  ").unwrap(), None);
        assert!(parse_fingerprint(&"3a".repeat(31)).is_err());
        // 整行日志粘贴进来：报错而不是从里面凑出 64 个"十六进制"字符
        assert!(parse_fingerprint(&format!("fingerprint: {hex}")).is_err());
        assert_eq!(format_fingerprint(&[0x3a; 32]), hex);
    }

    #[test]
    fn addresses_alternate_between_families() {
        let a = |s: &str| s.parse::<SocketAddr>().unwrap();
        let (v6a, v6b, v4a, v4b, v4c) = (
            a("[2001:db8::1]:4433"),
            a("[2001:db8::2]:4433"),
            a("192.0.2.1:4433"),
            a("192.0.2.2:4433"),
            a("192.0.2.3:4433"),
        );
        assert_eq!(
            interleave(vec![v6a, v6b, v4a, v4b, v4c, v4a]),
            [v6a, v4a, v6b, v4b, v4c]
        );
        assert_eq!(interleave(vec![v4a, v6a, v4b]), [v4a, v6a, v4b]);
        assert_eq!(interleave(vec![v4a]), [v4a]);
    }

    #[test]
    fn first_use_trust_never_reads_login_credentials() {
        let mut cfg = LinkConfig::new("relay.example.com:4433", "", "test", "test").unwrap();
        cfg.relay_token = Some(Arc::new(|| panic!("read token without pin")));
        assert!(cfg.account_token().is_none());
    }

    #[test]
    fn trust_follows_the_server_address() {
        let store = MemoryTrust::with("a:1", Some([1; 32]));
        assert_eq!(store.load("a:1"), Some([1; 32]));
        assert_eq!(store.load("b:1"), None);
        store.save("b:1", [2; 32]);
        assert_eq!(store.load("a:1"), None);
        assert_eq!(store.load("b:1"), Some([2; 32]));

        let cfg = LinkConfig::new("a:1", "", "n", "o").unwrap();
        assert!(!cfg.pinned());
        assert_eq!(cfg.expected(), None);
        let cfg = cfg.with_store(Arc::new(MemoryTrust::with("a:1", Some([3; 32]))));
        assert_eq!(cfg.expected(), Some([3; 32]));
        let pinned = LinkConfig::new("a:1", &"ab".repeat(32), "n", "o")
            .unwrap()
            .with_store(Arc::new(MemoryTrust::with("a:1", Some([3; 32]))));
        assert!(pinned.pinned());
        assert_eq!(pinned.expected(), Some([0xab; 32]));
    }

    #[test]
    fn parse_servers_spec_parses_multiple_endpoints_with_optional_fingerprints() {
        let fp1 = "11".repeat(32);
        let fp2 = "22".repeat(32);
        let raw = format!("a.example.com:4433#{fp1}, b.example.com:4433 , c.example.com:4433#{fp2}");
        let parsed = parse_servers_spec(&raw);
        assert_eq!(parsed.len(), 3);
        assert_eq!(parsed[0].server, "a.example.com:4433");
        assert_eq!(parsed[0].fingerprint, Some([0x11; 32]));
        assert_eq!(parsed[1].server, "b.example.com:4433");
        assert_eq!(parsed[1].fingerprint, None);
        assert_eq!(parsed[2].server, "c.example.com:4433");
        assert_eq!(parsed[2].fingerprint, Some([0x22; 32]));
    }

}
