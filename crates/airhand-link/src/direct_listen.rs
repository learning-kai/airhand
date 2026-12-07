//! 局域网 / Tailscale 零中转直接监听与直拨模块（ALPN = [`airhand_proto::LAN_ALPN`]，默认端口 UDP `4434`）。
//!
//! * 被控端常驻 [`DirectListener`]：不配置中转服务器也持续监听直连，并联动 [`LanResponder`] 响应局域网扫描；
//! * 控制端通过 [`dial_direct`] 直接拨号 `ip[:port]` 或 Tailscale MagicDNS 域名，不经过任何中转信令服务器；
//! * 外层 mTLS（`AnyServer`/`AnyClient`）只保证传输签名与证书指纹提取，真正的设备身份校验与配对由内层 Noise_IK/XX + 配对门控以及 round-0 外层证书指纹绑定完成。

use std::future::Future;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use airhand_proto::minicbor;
use airhand_proto::session::ByeReason;
use airhand_proto::signal::Peer;
use airhand_proto::{DIRECT_PAIRING_CODE, MAX_SIGNAL_MSG, SESSION_VERSION};
use anyhow::{Context, Result, anyhow, bail};
use quinn::{Connection, Endpoint, EndpointConfig};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinSet;
use tracing::{debug, info};

use crate::direct::tls::{Cert, SERVER_NAME, lan_client_config, lan_server_config, peer_fingerprint};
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
const LAN_PRIMARY_DIAL_TIMEOUT: Duration = Duration::from_millis(2500);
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
    _endpoint: Endpoint,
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
        let runtime =
            quinn::default_runtime().ok_or_else(|| anyhow!("no async runtime available"))?;
        let sock = bind_direct_socket(port)?;
        let endpoint = Endpoint::new(EndpointConfig::default(), Some(server_cfg), sock, runtime)?;
        let actual_port = endpoint.local_addr()?.port();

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
            _endpoint: endpoint,
            _accept_task: accept_task,
            _responder: responder,
        })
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
        telemetry_tx: None,
    })
    .await;
    Ok(())
}

enum DialAttempt {
    Connected(DirectDialed),
    Rejected(anyhow::Error),
    Retryable(anyhow::Error),
}

async fn dial_once(
    target: SocketAddr,
    sock: std::net::UdpSocket,
    cfg: quinn::ClientConfig,
    runtime: Arc<dyn quinn::Runtime>,
    local_cert_fp: [u8; 32],
    init: Vec<u8>,
    dial_timeout: Duration,
) -> DialAttempt {
    let endpoint = match Endpoint::new(EndpointConfig::default(), None, sock, runtime) {
        Ok(ep) => ep,
        Err(e) => return DialAttempt::Retryable(anyhow!(e)),
    };
    let connect_target = if endpoint.local_addr().is_ok_and(|l| l.is_ipv6()) {
        match target {
            SocketAddr::V4(v4) => SocketAddr::new(IpAddr::V6(v4.ip().to_ipv6_mapped()), v4.port()),
            v6 => v6,
        }
    } else {
        target
    };
    let connecting = match endpoint.connect_with(cfg, connect_target, SERVER_NAME) {
        Ok(c) => c,
        Err(e) => return DialAttempt::Retryable(anyhow!(e)),
    };
    let conn = match tokio::time::timeout(dial_timeout, connecting).await {
        Ok(Ok(c)) => c,
        Ok(Err(e)) => return DialAttempt::Retryable(anyhow!(e)),
        Err(_) => return DialAttempt::Retryable(anyhow!("timed out connecting to {target}")),
    };
    let Some(remote_cert_fp) = peer_fingerprint(&conn) else {
        conn.close(0u32.into(), b"no cert");
        return DialAttempt::Retryable(anyhow!("missing TLS certificate from {target}"));
    };
    let (mut send, mut recv) = match tokio::time::timeout(PREHANDSHAKE_TIMEOUT, conn.open_bi()).await {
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

/// 控制端直拨指定 `ip[:port]` 或 Tailscale MagicDNS 域名（未指定端口时默认 `:4434`）。
pub async fn dial_direct(addr: &str, init: Vec<u8>) -> Result<DirectDialed> {
    let addrs = resolve_target_addrs(addr).await?;
    if addrs.is_empty() {
        bail!("invalid or unresolvable direct address");
    }
    let cert = Cert::generate()?;
    let runtime =
        quinn::default_runtime().ok_or_else(|| anyhow!("no async runtime available"))?;

    let phys = crate::nic::discover(addr).await.physical;
    let mut last_err = None;
    for target in addrs {
        let kind = classify_peer(target);
        let use_system_only = kind == PathKind::Tailscale || target.ip().is_loopback();
        if use_system_only {
            let cfg = lan_client_config(&cert, kind)?;
            let sock = udp::bind_system_route((Ipv6Addr::UNSPECIFIED, 0).into(), true)
                .or_else(|_| udp::bind_system_route((Ipv4Addr::UNSPECIFIED, 0).into(), false))?;
            match dial_once(
                target,
                sock,
                cfg,
                runtime.clone(),
                cert.fingerprint,
                init.clone(),
                DIAL_TIMEOUT,
            )
            .await
            {
                DialAttempt::Connected(d) => return Ok(d),
                DialAttempt::Rejected(e) => return Err(e),
                DialAttempt::Retryable(e) => last_err = Some(e),
            }
            continue;
        }

        // 局域网直连：优先按同子网物理网卡选路（避免多网卡时默认网关发错口），
        // 其次默认物理网卡/Android 物理网络；若首轮超时或失败，立即回退系统默认路由兜底。
        let primary_route = crate::nic::same_subnet_route(target.ip()).or_else(|| {
            phys.as_ref()
                .and_then(|p| if target.is_ipv6() { p.v6 } else { p.v4 })
        });
        let primary_sock = match primary_route.map(udp::bind_interface) {
            Some(Ok(s)) => Ok(s),
            _ => udp::bind((Ipv6Addr::UNSPECIFIED, 0).into(), true)
                .or_else(|_| udp::bind((Ipv4Addr::UNSPECIFIED, 0).into(), false)),
        };
        if let Ok(sock) = primary_sock {
            let cfg = lan_client_config(&cert, kind)?;
            match dial_once(
                target,
                sock,
                cfg,
                runtime.clone(),
                cert.fingerprint,
                init.clone(),
                LAN_PRIMARY_DIAL_TIMEOUT,
            )
            .await
            {
                DialAttempt::Connected(d) => return Ok(d),
                DialAttempt::Rejected(e) => return Err(e),
                DialAttempt::Retryable(e) => {
                    debug!(%target, err = %e, "LAN primary interface dial failed, retrying via system route");
                    last_err = Some(e);
                }
            }
        }

        if let Ok(fallback_sock) = udp::bind_system_route((Ipv6Addr::UNSPECIFIED, 0).into(), true)
            .or_else(|_| udp::bind_system_route((Ipv4Addr::UNSPECIFIED, 0).into(), false))
        {
            let cfg = lan_client_config(&cert, kind)?;
            match dial_once(
                target,
                fallback_sock,
                cfg,
                runtime.clone(),
                cert.fingerprint,
                init.clone(),
                DIAL_TIMEOUT,
            )
            .await
            {
                DialAttempt::Connected(d) => return Ok(d),
                DialAttempt::Rejected(e) => return Err(e),
                DialAttempt::Retryable(e) => last_err = Some(e),
            }
        }
    }

    Err(last_err.unwrap_or_else(|| anyhow!("failed to connect directly to {addr}")))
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
    let _ = enc.array(2).and_then(|e| e.u16(req.version)?.bytes(&req.init));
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

        let dialed = dial_direct(&target, init).await.expect("dial direct succeeds");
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
            if let crate::controller::FromHost::Control(airhand_proto::session::HostMsg::Direct(offer)) = msg {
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
        assert!(done_rx.await.unwrap(), "single_crypto should activate after round-0 cert binding");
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
