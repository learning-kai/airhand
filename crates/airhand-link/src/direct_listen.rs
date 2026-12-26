//! 局域网 / Tailscale 零中转直接监听与直拨模块（ALPN = [`airhand_proto::LAN_ALPN`]，默认端口 UDP `4434`）。
//!
//! * 被控端常驻 [`DirectListener`]：不配置中转服务器也持续监听直连，并联动 [`LanResponder`] 响应局域网扫描；
//! * 控制端通过 [`dial_direct`] 直接拨号 `ip[:port]` 或 Tailscale MagicDNS 域名，不经过任何中转信令服务器；
//! * 外层 mTLS（`AnyServer`/`AnyClient`）只保证传输签名与证书指纹提取，真正的设备身份校验与配对由内层 Noise_IK/XX + 配对门控以及 round-0 外层证书指纹绑定完成。

use std::future::Future;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use airhand_proto::minicbor;
use airhand_proto::session::ByeReason;
use airhand_proto::signal::Peer;
use airhand_proto::{DIRECT_PAIRING_CODE, MAX_SIGNAL_MSG, SESSION_VERSION};
use anyhow::{Context, Result, anyhow, bail};
use futures_util::{StreamExt, stream};
use quinn::{Connection, Endpoint, EndpointConfig};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinSet;
use tracing::{debug, info};

use crate::direct::tls::{
    Cert, SERVER_NAME, lan_client_config, lan_server_config, peer_fingerprint,
};
use crate::direct::{PathKind, canonical, classify_peer, local_direct_addrs};
use crate::host::Incoming;
use crate::lan_discovery::LanResponder;
use crate::lanes::{Router, Via};
use crate::tasks::OwnedTask;
use crate::udp;
use crate::wire::{read_frame, write_frame};

/// 默认局域网 / Tailscale 零中转直连 QUIC 监听端口
pub const DEFAULT_DIRECT_PORT: u16 = 4434;
const PREHANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);
const DIAL_TIMEOUT: Duration = Duration::from_secs(6);
const SYSTEM_ROUTE_DELAY: Duration = Duration::from_millis(180);
const FIRST_DIRECT_SESSION_ID: u64 = 1u64 << 62;

#[derive(Debug, Clone)]
struct DirectConnectReq {
    version: u16,
    init: Vec<u8>,
}

#[derive(Debug, Clone)]
struct DirectConnectResp {
    session_id: u64,
    host_name: String,
    host_os: String,
    error: Option<String>,
}

/// 被控端常驻直连监听器（drop 时自动停止监听并注销局域网发现应答器）
pub struct DirectListener {
    port: u16,
    kick_tx: watch::Sender<ByeReason>,
    probe: DirectProbe,
    _accept_task: OwnedTask<()>,
    _responder: Option<LanResponder>,
}

/// 控制端直拨成功后返回的已就绪直连句柄
pub struct DirectDialed {
    pub endpoint: Endpoint,
    pub conn: Connection,
    pub router: Arc<Router>,
    pub _router_task: OwnedTask<()>,
    pub session_id: u64,
    pub host_name: String,
    pub host_os: String,
    pub path_kind: PathKind,
    pub local_cert_fp: [u8; 32],
    pub remote_cert_fp: [u8; 32],
}

impl DirectListener {
    /// 启动无中转直连监听：优先绑定 `port`（若已被占用则退避至系统临时端口，确保单机多开也能工作）。
    pub fn start<S, F>(
        port: u16,
        identity_pub_hex: String,
        host_name: String,
        host_os: String,
        enable_discovery: bool,
        session: S,
    ) -> Result<Self>
    where
        S: Fn(Incoming) -> F + Send + Sync + 'static,
        F: Future<Output = ()> + Send + 'static,
    {
        let cert = Cert::generate()?;
        let host_cert_fp = cert.fingerprint;
        let server_cfg = lan_server_config(&cert)?;
        let sock = bind_direct_socket(port)?;
        let (socket, punch, runtime) = crate::direct::socket::wrap_std(sock, None)?;
        let endpoint = Endpoint::new_with_abstract_socket(
            EndpointConfig::default(),
            Some(server_cfg),
            socket,
            runtime,
        )?;
        let actual_port = endpoint.local_addr()?.port();
        if actual_port != 0 {
            crate::direct::spawn_upnp_prefetch(actual_port);
        }

        let responder = if enable_discovery && actual_port != 0 {
            LanResponder::start(
                host_name.clone(),
                host_os.clone(),
                identity_pub_hex,
                actual_port,
            )
        } else {
            None
        };

        let (kick_tx, _) = watch::channel(ByeReason::Kicked);
        let session = Arc::new(session);
        let next_sid = Arc::new(AtomicU64::new(FIRST_DIRECT_SESSION_ID));
        let ep = endpoint.clone();
        let kick_src = kick_tx.clone();
        let h_name = host_name;
        let h_os = host_os;

        let accept_task = OwnedTask(tokio::spawn(async move {
            let mut active = JoinSet::new();
            let (_tx_wake, _rx_wake) = mpsc::channel::<()>(1);
            loop {
                tokio::select! {
                    Some(_) = active.join_next(), if !active.is_empty() => {}
                    incoming_conn = ep.accept() => {
                        let Some(connecting) = incoming_conn else {
                            break;
                        };
                        let session = session.clone();
                        let next_sid = next_sid.clone();
                        let kick = kick_src.subscribe();
                        let host_name = h_name.clone();
                        let host_os = h_os.clone();
                        active.spawn(async move {
                            if let Err(e) = accept_one(
                                connecting,
                                host_cert_fp,
                                next_sid,
                                kick,
                                host_name,
                                host_os,
                                session,
                            )
                            .await
                            {
                                debug!("ignored direct connection attempt: {e:#}");
                            }
                        });
                    }
                }
            }
        }));

        info!(port = actual_port, "zero-relay direct listener started");
        Ok(Self {
            port: actual_port,
            kick_tx,
            probe: DirectProbe { endpoint, punch },
            _accept_task: accept_task,
            _responder: responder,
        })
    }

    pub fn probe(&self) -> DirectProbe {
        self.probe.clone()
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn addrs(&self) -> Vec<String> {
        local_direct_addrs(self.port)
    }

    /// 断开当前所有经直连连入的会话
    pub fn kick_all(&self, reason: ByeReason) {
        self.kick_tx.send_replace(reason);
    }
}

async fn accept_one<S, F>(
    connecting: quinn::Incoming,
    host_cert_fp: [u8; 32],
    next_sid: Arc<AtomicU64>,
    kick: watch::Receiver<ByeReason>,
    host_name: String,
    host_os: String,
    session: Arc<S>,
) -> Result<()>
where
    S: Fn(Incoming) -> F + Send + Sync + 'static,
    F: Future<Output = ()> + Send + 'static,
{
    let conn = tokio::time::timeout(PREHANDSHAKE_TIMEOUT, connecting)
        .await
        .context("direct QUIC accept timed out")??;
    let peer_cert_fp =
        peer_fingerprint(&conn).context("direct client did not present a TLS certificate")?;
    let (mut send, mut recv) = tokio::time::timeout(PREHANDSHAKE_TIMEOUT, conn.accept_bi())
        .await
        .context("direct control handshake stream timed out")??;
    let mut buf = Vec::new();
    let got = tokio::time::timeout(
        PREHANDSHAKE_TIMEOUT,
        read_frame(&mut recv, MAX_SIGNAL_MSG, &mut buf),
    )
    .await
    .context("reading DirectConnectReq timed out")??;
    if !got {
        bail!("direct handshake stream closed unexpectedly");
    }
    let req = decode_req(&buf).context("malformed DirectConnectReq")?;
    if req.version != SESSION_VERSION {
        let resp = encode_resp(&DirectConnectResp {
            session_id: 0,
            host_name,
            host_os,
            error: Some(format!(
                "session version mismatch (host {SESSION_VERSION}, controller {})",
                req.version
            )),
        });
        let _ = write_frame(&mut send, &resp).await;
        let _ = send.finish();
        bail!("session version mismatch on direct listener");
    }

    let session_id = next_sid.fetch_add(1, Ordering::Relaxed);
    let resp = encode_resp(&DirectConnectResp {
        session_id,
        host_name,
        host_os,
        error: None,
    });
    write_frame(&mut send, &resp).await?;
    let _ = send.finish();

    let (router, _router_task) = Router::start_via(&conn, Via::Direct);
    let peer = Peer {
        name: String::new(),
        ip: canonical(conn.remote_address()).ip(),
    };
    session(Incoming {
        conn,
        router,
        session_id,
        init: req.init,
        code: DIRECT_PAIRING_CODE,
        peer,
        kick,
        direct: None,
        direct_only: true,
        direct_cert_binding: Some((host_cert_fp, peer_cert_fp)),
        file_limit: None,
        nic: None,
        fabric: None,
    })
    .await;
    Ok(())
}

enum DialAttempt {
    Connected(DirectDialed),
    Rejected(anyhow::Error),
    Retryable(anyhow::Error),
}

struct DirectTransport {
    endpoint: Endpoint,
    conn: Connection,
    local_cert_fp: [u8; 32],
}

async fn connect_transport(target: SocketAddr, endpoint: &Endpoint, cfg: quinn::ClientConfig, timeout: Duration) -> Result<Connection> {
    let connect_target = if endpoint.local_addr().is_ok_and(|l| l.is_ipv6()) {
        match target {
            SocketAddr::V4(v4) => SocketAddr::new(IpAddr::V6(v4.ip().to_ipv6_mapped()), v4.port()),
            v6 => v6,
        }
    } else {
        target
    };
    let connecting = endpoint.connect_with(cfg, connect_target, SERVER_NAME)?;
    Ok(tokio::time::timeout(timeout, connecting).await.map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "direct QUIC handshake timed out"))??)
}

async fn complete_direct_dial(endpoint: Endpoint, conn: Connection, local_cert_fp: [u8;32], init: Vec<u8>) -> DialAttempt {
    let Some(remote_cert_fp) = peer_fingerprint(&conn) else {
        conn.close(0u32.into(), b"no cert");
        return DialAttempt::Retryable(anyhow!("missing TLS certificate on direct connection"));
    };
    let (mut send, mut recv) =
        match tokio::time::timeout(PREHANDSHAKE_TIMEOUT, conn.open_bi()).await {
            Ok(Ok(bi)) => bi,
            Ok(Err(e)) => {
                conn.close(0u32.into(), b"bi");
                return DialAttempt::Retryable(anyhow!(e));
            }
            Err(_) => {
                conn.close(0u32.into(), b"bi timeout");
                return DialAttempt::Retryable(anyhow!("timed out opening pre-handshake stream"));
            }
        };
    let req_bytes = encode_req(&DirectConnectReq {
        version: SESSION_VERSION,
        init,
    });
    if let Err(e) = write_frame(&mut send, &req_bytes).await {
        conn.close(0u32.into(), b"req");
        return DialAttempt::Retryable(anyhow!(e));
    }
    let _ = send.finish();
    let mut buf = Vec::new();
    let got = match tokio::time::timeout(
        PREHANDSHAKE_TIMEOUT,
        read_frame(&mut recv, MAX_SIGNAL_MSG, &mut buf),
    )
    .await
    {
        Ok(Ok(g)) => g,
        Ok(Err(e)) => {
            conn.close(0u32.into(), b"resp");
            return DialAttempt::Retryable(anyhow!(e));
        }
        Err(_) => {
            conn.close(0u32.into(), b"resp timeout");
            return DialAttempt::Retryable(anyhow!("timed out waiting for DirectConnectResp"));
        }
    };
    if !got {
        conn.close(0u32.into(), b"eof");
        return DialAttempt::Retryable(anyhow!("direct handshake closed by peer"));
    }
    let resp = match decode_resp(&buf).context("malformed DirectConnectResp") {
        Ok(r) => r,
        Err(e) => {
            conn.close(0u32.into(), b"bad resp");
            return DialAttempt::Retryable(e);
        }
    };
    if let Some(err) = resp.error {
        conn.close(0u32.into(), b"rejected");
        return DialAttempt::Rejected(anyhow!("{err}"));
    }
    let path_kind = classify_peer(canonical(conn.remote_address()));
    let (router, router_task) = Router::start_via(&conn, Via::Direct);
    DialAttempt::Connected(DirectDialed {
        endpoint,
        conn,
        router,
        _router_task: router_task,
        session_id: resp.session_id,
        host_name: resp.host_name,
        host_os: resp.host_os,
        path_kind,
        local_cert_fp,
        remote_cert_fp,
    })
}

/// A listener's existing UDP socket can publish STUN candidates without a relay session.
#[derive(Clone)]
pub struct DirectProbe {
    endpoint: Endpoint,
    punch: crate::direct::Punch,
}

impl DirectProbe {
    pub(crate) async fn candidates(&self, relay: SocketAddr) -> Vec<SocketAddr> {
        let port = self
            .endpoint
            .local_addr()
            .map(|addr| addr.port())
            .unwrap_or(0);
        let ipv6 = self.endpoint.local_addr().is_ok_and(|addr| addr.is_ipv6());
        let mut candidates: Vec<SocketAddr> = local_direct_addrs(port)
            .into_iter()
            .filter_map(|a| a.parse().ok())
            .collect();
        if let Some(interfaces) = crate::direct::interfaces::enumerate_sync() {
            for interface in interfaces
                .into_iter()
                .filter(|interface| {
                    interface.is_oper_up()
                        && !interface.is_p2p()
                        && !crate::direct::interfaces::is_junk_virtual_iface(&interface.name)
                })
            {
                if let IpAddr::V6(ip) = interface.ip().to_canonical()
                    && crate::direct::stun::is_global_v6(ip)
                {
                    let addr = SocketAddr::new(IpAddr::V6(ip), port);
                    if !candidates.contains(&addr) {
                        candidates.push(addr);
                    }
                }
            }
        }
        if let Some(upnp_mapped) = crate::direct::cached_upnp_map_udp(port)
            && !candidates.contains(&upnp_mapped)
        {
            candidates.push(upnp_mapped);
        }
        let mapped = crate::direct::stun::probe(
            &self.punch,
            &self.endpoint,
            SocketAddr::new(Ipv4Addr::UNSPECIFIED.into(), port),
            relay,
        )
        .await;
        for addr in mapped
            .public_v6
            .into_iter()
            .chain(mapped.public_v4)
            .chain(mapped.predicted_v4)
        {
            if !candidates.contains(&addr) {
                candidates.push(addr);
            }
        }
        candidates.retain(|addr| ipv6 || addr.is_ipv4());
        // Multi-homed tablets often return many LAN and IPv6 privacy
        // addresses. Keep a slot for each usable route before the wire cap.
        candidates = ordered_candidates(candidates);
        candidates.truncate(32);
        candidates
    }

    pub(crate) fn punch_candidates(&self, candidates: Vec<SocketAddr>) -> OwnedTask<()> {
        let punch = self.punch.clone();
        OwnedTask(tokio::spawn(async move {
            // Both peers use the socket advertised by STUN. Send both lightweight 4B punch
            // and 20B RFC 5389 STUN Binding Request so STUN-only campus firewalls also open pinholes.
            let mut tx_id = [0u8; 12];
            rand::RngCore::fill_bytes(&mut rand::rng(), &mut tx_id);
            let stun_punch = crate::direct::stun::build_binding_request(tx_id);
            for i in 0..36 {
                for addr in &candidates {
                    punch.send(*addr);
                    if i < 6 || i % 2 == 0 {
                        punch.send_raw(*addr, &stun_punch);
                    }
                }
                tokio::time::sleep(Duration::from_millis(90)).await;
            }
        }))
    }
}

pub(crate) struct DirectConnector {
    probe: DirectProbe,
    cert: Cert,
    relay_masked: bool,
}

impl DirectConnector {
    pub(crate) async fn new(relay: SocketAddr, relay_masked: bool) -> Result<Self> {
        let cert = Cert::generate()?;
        let routes = if relay.ip().is_loopback() {
            None
        } else {
            crate::nic::discover(&relay.to_string())
                .await
                .physical
                .map(|p| udp::PhysicalRoutes { v4: p.v4, v6: p.v6 })
        };
        let (socket, punch, runtime) = crate::direct::bind_relay(relay, false, routes)?;
        let endpoint =
            Endpoint::new_with_abstract_socket(EndpointConfig::default(), None, socket, runtime)?;
        Ok(Self {
            probe: DirectProbe { endpoint, punch },
            cert,
            relay_masked,
        })
    }

    pub(crate) async fn candidates(&self, relay: SocketAddr) -> Vec<SocketAddr> {
        // Tailscale and LAN dials choose their own route. Only advertise the
        // public candidates of this physically-bound socket for NAT traversal.
        self.probe
            .candidates(relay)
            .await
            .into_iter()
            .filter(|addr| classify_peer(*addr) == PathKind::P2p)
            .collect()
    }

    fn can_punch(&self, target: SocketAddr) -> bool {
        classify_peer(target) == PathKind::P2p
            && (target.is_ipv4()
                || self
                    .probe
                    .endpoint
                    .local_addr()
                    .is_ok_and(|addr| addr.is_ipv6()))
    }
}

/// 控制端直拨指定 `ip[:port]` 或 Tailscale MagicDNS 域名（未指定端口时默认 `:4434`）。
pub async fn dial_direct(addr: &str, init: Vec<u8>) -> Result<DirectDialed> {
    let addrs = resolve_target_addrs(addr).await?;
    if addrs.is_empty() {
        bail!("invalid or unresolvable direct address");
    }
    dial_candidates(addrs, init, None, DIAL_TIMEOUT).await
}

/// Keep the responding address first, then give each other path a slot before
/// trying more interfaces of the same kind (e.g. virtual LAN adapters).
fn ordered_candidates(addrs: Vec<SocketAddr>) -> Vec<SocketAddr> {
    let mut seen = std::collections::HashSet::new();
    let mut first = Vec::new();
    let mut rest = Vec::new();
    for addr in addrs
        .into_iter()
        .map(canonical)
        .filter(|addr| seen.insert(*addr))
    {
        let kind = classify_peer(addr);
        if first.iter().any(|a: &SocketAddr| {
            classify_peer(*a) == kind && a.is_ipv4() == addr.is_ipv4()
        }) {
            rest.push(addr);
        } else {
            first.push(addr);
        }
    }
    first.extend(rest);
    first
}

/// Race only QUIC transports. Even when several interfaces answer together,
/// exactly one candidate at a time receives a session request or pairing proof.
pub(crate) async fn dial_candidates(
    addrs: Vec<SocketAddr>,
    init: Vec<u8>,
    connector: Option<&DirectConnector>,
    timeout: Duration,
) -> Result<DirectDialed> {
    let targets = ordered_candidates(addrs);
    let physical = match targets.iter().copied().find(|a| {
        !a.ip().is_loopback()
            && classify_peer(*a) != PathKind::Tailscale
            && !connector.is_some_and(|c| c.can_punch(*a))
    }) {
        Some(target) => crate::nic::discover(&target.to_string()).await.physical,
        None => None,
    };
    let cert = Cert::generate()?;
    let attempts = stream::iter(targets)
        .map(|target| connect_candidate(target, &cert, physical.as_ref(), connector, timeout))
        .buffer_unordered(8);
    tokio::pin!(attempts);
    let mut last_err = None;
    while let Some(result) = attempts.next().await {
        let transport = match result {
            Ok(transport) => transport,
            Err(error) => {
                last_err = Some(error);
                continue;
            }
        };
        match complete_direct_dial(
            transport.endpoint,
            transport.conn,
            transport.local_cert_fp,
            init.clone(),
        )
        .await
        {
            DialAttempt::Connected(dialed) => return Ok(dialed),
            DialAttempt::Rejected(error) => return Err(error),
            DialAttempt::Retryable(error) => last_err = Some(error),
        }
    }
    Err(last_err.unwrap_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::AddrNotAvailable,
            "no direct routes available",
        )
        .into()
    }))
}

async fn connect_transport_with_dpi_race(
    target: SocketAddr,
    endpoint: &Endpoint,
    punch: &crate::direct::Punch,
    cert: &Cert,
    kind: PathKind,
    force_mask: bool,
    timeout: Duration,
) -> Result<Connection> {
    if force_mask {
        punch.enable_mask_for(target);
        let cfg = lan_client_config(cert, kind)?;
        return connect_transport(target, endpoint, cfg, timeout).await;
    }
    let cfg_plain = lan_client_config(cert, kind)?;
    let plain = connect_transport(target, endpoint, cfg_plain, timeout);
    if kind != PathKind::P2p || target.ip().is_loopback() {
        return plain.await;
    }
    let masked_delay = Duration::from_millis(550);
    let masked = async {
        tokio::time::sleep(masked_delay).await;
        let rem = timeout.saturating_sub(masked_delay);
        if rem.is_zero() {
            bail!("masked fallback budget exhausted");
        }
        punch.enable_mask_for(target);
        let cfg_masked = lan_client_config(cert, kind)?;
        connect_transport(target, endpoint, cfg_masked, rem).await
    };
    tokio::pin!(plain);
    tokio::pin!(masked);
    let mut plain_done = false;
    let mut masked_done = false;
    loop {
        tokio::select! {
            res = &mut plain, if !plain_done => {
                plain_done = true;
                match res {
                    Ok(conn) => return Ok(conn),
                    Err(e) if masked_done => return Err(e),
                    Err(_) => {}
                }
            }
            res = &mut masked, if !masked_done => {
                masked_done = true;
                match res {
                    Ok(conn) => return Ok(conn),
                    Err(e) if plain_done => return Err(e),
                    Err(_) => {}
                }
            }
        }
    }
}

async fn connect_candidate(
    target: SocketAddr,
    cert: &Cert,
    physical: Option<&crate::nic::PhysicalSelection>,
    connector: Option<&DirectConnector>,
    timeout: Duration,
) -> Result<DirectTransport> {
    let kind = classify_peer(target);
    if let Some(connector) = connector.filter(|c| c.can_punch(target)) {
        // Public paths must reuse the socket and certificate advertised during rendezvous.
        // Keep punching NAT pinholes across the dial window alongside QUIC Initial + DPI mask race.
        let mut tx_id = [0u8; 12];
        rand::RngCore::fill_bytes(&mut rand::rng(), &mut tx_id);
        let stun_punch = crate::direct::stun::build_binding_request(tx_id);
        connector.probe.punch.send(target);
        connector.probe.punch.send_raw(target, &stun_punch);
        let punch_keep = connector.probe.punch.clone();
        let punch_task = OwnedTask(tokio::spawn(async move {
            for delay_ms in [120u64, 220, 340, 480] {
                tokio::time::sleep(Duration::from_millis(delay_ms)).await;
                punch_keep.send(target);
                punch_keep.send_raw(target, &stun_punch);
            }
        }));
        let endpoint = connector.probe.endpoint.clone();
        let conn = connect_transport_with_dpi_race(
            target,
            &endpoint,
            &connector.probe.punch,
            &connector.cert,
            kind,
            connector.relay_masked,
            timeout,
        )
        .await?;
        drop(punch_task);
        return Ok(DirectTransport {
            endpoint,
            conn,
            local_cert_fp: connector.cert.fingerprint,
        });
    }
    let wildcard = if target.is_ipv6() {
        SocketAddr::from((Ipv6Addr::UNSPECIFIED, 0))
    } else {
        SocketAddr::from((Ipv4Addr::UNSPECIFIED, 0))
    };
    let system = udp::bind_system_route(wildcard, false);
    let mut sockets = Vec::with_capacity(2);
    if kind != PathKind::Tailscale && !target.ip().is_loopback() {
        let route = crate::nic::same_subnet_route(target.ip())
            .or_else(|| physical.and_then(|p| if target.is_ipv6() { p.v6 } else { p.v4 }));
        let primary = match route.map(udp::bind_interface) {
            Some(Ok(socket)) => Ok(socket),
            _ => udp::bind(wildcard, false),
        };
        if let Ok(socket) = primary {
            sockets.push((socket, Duration::ZERO));
        }
    }
    if sockets.is_empty() {
        sockets.push((system?, Duration::ZERO));
    } else if let Ok(socket) = system {
        sockets.push((socket, SYSTEM_ROUTE_DELAY));
    }
    let routes = stream::iter(sockets)
        .map(|(socket, delay)| async move {
            if !delay.is_zero() {
                tokio::time::sleep(delay).await;
            }
            // 使用 PunchSocket 统一清零 ECN（规避老旧路由/校园网 ECT(0) 黑洞）并支持公网 P2P DPI 掩码竞速
            let (wrapped, punch, runtime) = crate::direct::socket::wrap_std(socket, None)?;
            let endpoint = Endpoint::new_with_abstract_socket(
                EndpointConfig::default(),
                None,
                wrapped,
                runtime,
            )?;
            let conn = connect_transport_with_dpi_race(
                target, &endpoint, &punch, cert, kind, false, timeout,
            )
            .await?;
            anyhow::Ok(DirectTransport {
                endpoint,
                conn,
                local_cert_fp: cert.fingerprint,
            })
        })
        .buffer_unordered(2);
    tokio::pin!(routes);
    let mut last_error = None;
    while let Some(result) = routes.next().await {
        match result {
            Ok(transport) => return Ok(transport),
            Err(error) => last_error = Some(error),
        }
    }
    Err(last_error.expect("at least one socket was bound"))
}

fn bind_direct_socket(port: u16) -> std::io::Result<std::net::UdpSocket> {
    // 监听 socket 走系统默认路由（Android 上不强制绑死单一物理网卡），
    // 确保同时接收物理局域网 Wi-Fi/以太网与 Tailscale VPN 隧道连入的直连握手包。
    if port != 0 {
        if let Ok(s) = udp::bind_system_route((Ipv6Addr::UNSPECIFIED, port).into(), true) {
            return Ok(s);
        }
        if let Ok(s) = udp::bind_system_route((Ipv4Addr::UNSPECIFIED, port).into(), false) {
            return Ok(s);
        }
    }
    udp::bind_system_route((Ipv6Addr::UNSPECIFIED, 0).into(), true)
        .or_else(|_| udp::bind_system_route((Ipv4Addr::UNSPECIFIED, 0).into(), false))
}

/// 清理直连输入地址中的首尾空白及意外重复拼接的端口后缀（例如 `[192.168.3.59:4434]:4434` 或 `192.168.3.59:4434:4434`）。
pub fn sanitize_direct_target(raw: &str) -> String {
    let mut s = raw.trim().to_string();
    if s.is_empty() {
        return s;
    }
    // 修复 `[ipv4_or_host:port]:port2`（旧版界面误把已带端口的 IPv4 当作裸 IPv6 加方括号并二次拼接端口）
    if let Some(rest) = s.strip_prefix('[')
        && let Some((inside, tail)) = rest.split_once(']')
        && inside.matches(':').count() == 1
        && tail.starts_with(':')
    {
        if inside.parse::<SocketAddr>().is_ok() {
            return inside.to_string();
        }
        s = inside.to_string();
    }
    // 修复 `host_or_ipv4:port1:port2` 重复端口拼接（仅当首段不含冒号且末尾连续两段均为合法端口号时剥离冗余端口）
    while let Some((head, last_port)) = s.rsplit_once(':') {
        if last_port.parse::<u16>().is_err() {
            break;
        }
        if let Some((host_part, first_port)) = head.rsplit_once(':')
            && !host_part.is_empty()
            && !host_part.contains(':')
            && !host_part.starts_with('[')
            && first_port.parse::<u16>().is_ok()
        {
            s = head.to_string();
        } else {
            break;
        }
    }
    s
}

async fn resolve_target_addrs(raw: &str) -> Result<Vec<SocketAddr>> {
    let sanitized = sanitize_direct_target(raw);
    let trimmed = sanitized.trim();
    if trimmed.is_empty() {
        bail!("empty target address");
    }
    if let Ok(s) = trimmed.parse::<SocketAddr>() {
        return Ok(vec![canonical(s)]);
    }
    let clean_ip = trimmed.trim_start_matches('[').trim_end_matches(']');
    if let Ok(ip) = clean_ip.parse::<IpAddr>() {
        return Ok(vec![canonical(SocketAddr::new(ip, DEFAULT_DIRECT_PORT))]);
    }
    let with_port = if trimmed.contains(':') {
        trimmed.to_string()
    } else {
        format!("{trimmed}:{DEFAULT_DIRECT_PORT}")
    };
    let mut resolved: Vec<SocketAddr> = tokio::net::lookup_host(&with_port)
        .await
        .with_context(|| format!("couldn't resolve {with_port}"))?
        .map(canonical)
        .collect();
    resolved.sort_by_key(|a| match classify_peer(*a) {
        PathKind::Lan => 0u8,
        PathKind::Tailscale => 1,
        PathKind::P2p => 2,
        PathKind::Relay => 3,
    });
    resolved.dedup();
    Ok(resolved)
}

fn encode_req(req: &DirectConnectReq) -> Vec<u8> {
    let mut out = Vec::with_capacity(16 + req.init.len());
    let mut enc = minicbor::Encoder::new(&mut out);
    let _ = enc
        .array(2)
        .and_then(|e| e.u16(req.version)?.bytes(&req.init));
    out
}

fn decode_req(buf: &[u8]) -> Option<DirectConnectReq> {
    let mut dec = minicbor::Decoder::new(buf);
    let len = dec.array().ok()??;
    if len < 2 {
        return None;
    }
    let version = dec.u16().ok()?;
    let init = dec.bytes().ok()?.to_vec();
    Some(DirectConnectReq { version, init })
}

fn encode_resp(resp: &DirectConnectResp) -> Vec<u8> {
    let mut out = Vec::with_capacity(64);
    let mut enc = minicbor::Encoder::new(&mut out);
    let _ = enc.array(4).and_then(|e| {
        let e = e
            .u64(resp.session_id)?
            .str(&resp.host_name)?
            .str(&resp.host_os)?;
        match &resp.error {
            Some(err) => e.str(err),
            None => e.null(),
        }
    });
    out
}

fn decode_resp(buf: &[u8]) -> Option<DirectConnectResp> {
    let mut dec = minicbor::Decoder::new(buf);
    let len = dec.array().ok()??;
    if len < 4 {
        return None;
    }
    let session_id = dec.u64().ok()?;
    let host_name = dec.str().ok()?.to_string();
    let host_os = dec.str().ok()?.to_string();
    let error = match dec.datatype().ok()? {
        minicbor::data::Type::Null => {
            let _ = dec.null().ok()?;
            None
        }
        _ => Some(dec.str().ok()?.to_string()),
    };
    Some(DirectConnectResp {
        session_id,
        host_name,
        host_os,
        error,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controller::establish_direct;
    use crate::host::{Gate, HostStreams};
    use crate::secure::{self, Identity, InitiatorParams};

    struct AllowAny(Identity);
    impl Gate for AllowAny {
        fn identity(&self) -> Identity {
            self.0.clone()
        }

        fn is_known(&self, _: &airhand_proto::handshake::PublicKey) -> bool {
            true
        }
    }

    #[tokio::test]
    async fn zero_relay_direct_listener_penetrates_campus_dpi() {
        let host_id = Identity::generate();
        let host_gate = Arc::new(AllowAny(host_id.clone()));
        use std::sync::atomic::AtomicUsize;
        let listener = DirectListener::start(
            0,
            secure::hex(host_id.public()),
            "dpi-host".into(),
            "linux".into(),
            false,
            move |inc| {
                let gate = host_gate.clone();
                async move {
                    if let Ok((streams, _)) = HostStreams::open(&inc, 4, 4, &*gate).await {
                        tokio::time::sleep(Duration::from_millis(80)).await;
                        let _ = streams.close(inc.session_id, Ok(())).await;
                    }
                }
            },
        )
        .unwrap();
        let real_host = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), listener.port());
        let dpi_sock = tokio::net::UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let dpi_addr = dpi_sock.local_addr().unwrap();
        let dropped_plain = Arc::new(AtomicUsize::new(0));
        let dropped = dropped_plain.clone();
        let _dpi = OwnedTask(tokio::spawn(async move {
            let mut buf = vec![0u8; 65536];
            let mut client_addr: Option<SocketAddr> = None;
            while let Ok((n, from)) = dpi_sock.recv_from(&mut buf).await {
                if crate::obfs::is_long_header(&buf[..n]) {
                    dropped.fetch_add(1, Ordering::Relaxed);
                    continue;
                }
                if from == real_host {
                    if let Some(c) = client_addr {
                        let _ = dpi_sock.send_to(&buf[..n], c).await;
                    }
                } else {
                    client_addr = Some(from);
                    let _ = dpi_sock.send_to(&buf[..n], real_host).await;
                }
            }
        }));

        // 验证 DirectConnector 开启 relay_masked=true 时穿过 100% 拦截明文 QUIC Initial 的校园网 DPI
        let connector = DirectConnector::new(dpi_addr, true).await.unwrap();
        let ctrl_id = Identity::generate();
        let intro = secure::controller_intro("ctrl", "linux", Default::default(), false, Vec::new(), false);
        let (initiator, init) = secure::initiate(InitiatorParams {
            code: DIRECT_PAIRING_CODE,
            me: &ctrl_id,
            host_key: Some(*host_id.public()),
            pairing: None,
            intro: &intro,
        })
        .unwrap();
        let cfg = lan_client_config(&connector.cert, PathKind::P2p).unwrap();
        connector.probe.punch.enable_mask_for(dpi_addr);
        let conn = connect_transport(dpi_addr, &connector.probe.endpoint, cfg, Duration::from_secs(3))
            .await
            .expect("masked zero-relay dial must penetrate Campus DPI");
        let dialed = match complete_direct_dial(
            connector.probe.endpoint.clone(),
            conn,
            connector.cert.fingerprint,
            init,
        )
        .await
        {
            DialAttempt::Connected(d) => d,
            DialAttempt::Rejected(e) | DialAttempt::Retryable(e) => panic!("dial failed: {e:#}"),
        };
        let _link = establish_direct(&dialed.router, &dialed.conn, dialed.session_id, initiator)
            .await
            .expect("Noise handshake over masked zero-relay direct path must succeed");
        assert_eq!(dropped_plain.load(Ordering::Relaxed), 0);
    }

    #[tokio::test]
    async fn direct_listener_and_dialer_complete_noise_and_cert_binding() {
        let host_id = Identity::generate();
        let host_id_gate = host_id.clone();
        let ctl_id = Identity::generate();
        let (done_tx, done_rx) = tokio::sync::oneshot::channel::<bool>();
        let done_tx = Arc::new(std::sync::Mutex::new(Some(done_tx)));

        let listener = DirectListener::start(
            0,
            secure::hex(host_id.public()),
            "DirectHost".into(),
            "linux".into(),
            false,
            move |inc| {
                let done_tx = done_tx.clone();
                let gate = AllowAny(host_id_gate.clone());
                async move {
                    assert!(inc.direct_only);
                    assert_eq!(inc.code, DIRECT_PAIRING_CODE);
                    let (streams, _admitted) = HostStreams::open(&inc, 4, 4, &gate)
                        .await
                        .expect("open direct host streams");
                    streams.started().notify_one();
                    // Wait until single_crypto flips after round-0 cert binding completes
                    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
                    while !streams.single_crypto_enabled() {
                        if tokio::time::Instant::now() >= deadline {
                            break;
                        }
                        tokio::time::sleep(Duration::from_millis(15)).await;
                    }
                    let enabled = streams.single_crypto_enabled();
                    if let Some(tx) = done_tx.lock().unwrap().take() {
                        let _ = tx.send(enabled);
                    }
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    let _ = streams.close(inc.session_id, Ok(())).await;
                }
            },
        )
        .expect("direct listener binds");

        let target = format!("127.0.0.1:{}", listener.port());
        let intro = secure::controller_intro(
            "DirectCtl",
            "linux",
            Default::default(),
            false,
            vec![],
            false,
        );
        let (initiator, init) = secure::initiate(InitiatorParams {
            code: DIRECT_PAIRING_CODE,
            me: &ctl_id,
            host_key: None,
            pairing: None,
            intro: &intro,
        })
        .unwrap();

        let dialed = dial_direct(&target, init)
            .await
            .expect("dial direct succeeds");
        assert_eq!(dialed.host_name, "DirectHost");
        let est = establish_direct(&dialed.router, &dialed.conn, dialed.session_id, initiator)
            .await
            .expect("establish_direct succeeds");
        let (mut ctl_send, mut ctl_sealer) = est.control;
        let mut recv = est.receiver;

        // Receive HostHello + round-0 DirectOffer over Noise
        use tokio::io::AsyncWriteExt;
        let mut verified = false;
        while let Ok(msg) = recv.recv().await {
            if let crate::controller::FromHost::Control(airhand_proto::session::HostMsg::Direct(
                offer,
            )) = msg
            {
                assert_eq!(offer.round, 0);
                assert_eq!(offer.cert, dialed.remote_cert_fp);
                let reply = airhand_proto::session::ControllerMsg::Direct(
                    airhand_proto::session::DirectOffer {
                        round: 0,
                        addrs: Vec::new(),
                        cert: dialed.local_cert_fp,
                    },
                );
                let mut buf = airhand_proto::framing::encode(&reply);
                ctl_sealer.seal_frame(&mut buf).unwrap();
                ctl_send.write_all(&buf).await.unwrap();
                verified = true;
                break;
            }
        }
        assert!(verified);
        assert!(
            done_rx.await.unwrap(),
            "single_crypto should activate after round-0 cert binding"
        );
    }

    #[test]
    fn distinct_paths_get_a_first_attempt_before_extra_lan_adapters() {
        let lan = "192.168.0.2:4434".parse().unwrap();
        let other = "172.18.0.2:4434".parse().unwrap();
        let mesh = "[fd7a:115c:a1e0::2]:4434".parse().unwrap();
        let wan = "203.0.113.4:4434".parse().unwrap();
        let duplicate = "[::ffff:192.168.0.2]:4434".parse().unwrap();
        assert_eq!(
            ordered_candidates(vec![lan, other, duplicate, mesh, wan, other]),
            vec![lan, mesh, wan, other],
        );
    }

    #[test]
    fn first_dial_batch_includes_both_public_families_on_a_busy_tablet() {
        let mut addrs: Vec<SocketAddr> = (1..45)
            .map(|i| format!("[2001:db8::{i}]:4434").parse().unwrap())
            .collect();
        let v4 = "203.0.113.4:4434".parse().unwrap();
        let lan = "192.168.1.15:4434".parse().unwrap();
        let mesh = "100.84.7.8:4434".parse().unwrap();
        addrs.extend([lan, mesh, v4]);
        let ordered = ordered_candidates(addrs);
        assert!(ordered[..4].contains(&v4));
        assert!(ordered[..4].contains(&lan));
        assert!(ordered[..4].contains(&mesh));
    }

    #[tokio::test]
    async fn resolve_target_addrs_heals_duplicate_ports_and_bracketed_ipv4() {
        let expected: SocketAddr = "192.168.3.59:4434".parse().unwrap();
        for raw in [
            "192.168.3.59",
            "192.168.3.59:4434",
            "[192.168.3.59:4434]:4434",
            "192.168.3.59:4434:4434",
            "  192.168.3.59:4434:4434  ",
        ] {
            let addrs = resolve_target_addrs(raw).await.expect(raw);
            assert_eq!(addrs, vec![expected], "failed on input: {raw}");
        }
        let v6_bare = resolve_target_addrs("fe80::1").await.unwrap();
        assert_eq!(v6_bare[0].port(), DEFAULT_DIRECT_PORT);
        let v6_with_port = resolve_target_addrs("[fe80::1]:4434").await.unwrap();
        assert_eq!(v6_with_port[0].port(), 4434);
    }
}
