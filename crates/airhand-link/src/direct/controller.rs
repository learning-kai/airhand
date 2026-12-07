//! 控制端的直连（见 [`super`] 的模块说明）：被控端发来一轮候选地址和它的证书指纹（`HostMsg::Direct`），回答本端的
//! 地址和本端证书的指纹，通过三层递进穿透引擎建立直连：
//! 1. **阶段 1（0–1.2s）抗 DPI 双向 Disco Ping/Pong + `prflx` 实时发现**：立即向全部候选发送 36 字节认证 Disco Ping；
//!    任一候选（或未在候选表里的对端真实 NAT 映射 `prflx`）只要返回 Disco Ping/Pong，立刻为该地址开启 QUIC Long Header
//!    无特征掩码并直接向已确认畅通的洞口发起 mTLS 1.3 QUIC 握手；
//! 2. **旧版兼容回退（450ms / 1100ms）**：若对端未响应 Disco（例如官方 `v0.4.1`），自动回退发起明文 / 伪装 QUIC 握手；
//! 3. **阶段 2（1.2s 起，硬对称 NAT 提前至 400ms）Birthday Paradox 多端口突破**：对公网 IPv4 并发执行主 socket 随机端口喷射
//!    + 128 个轻量辅助 socket 池，攻克「随机对称型 NAT4 ↔ 端口受限 NAT3」。

use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{Duration, Instant};

use airhand_proto::SessionLane;
use airhand_proto::session::DirectOffer;
use anyhow::Result;
use quinn::{Connection, Endpoint};
use tokio::sync::mpsc;
use tokio::task::JoinSet;
use tracing::{debug, info, warn};

use super::birthday;
use super::disco::DiscoEvent;
use super::tls::{Cert, SERVER_NAME, client_config_for};
use super::{
    DirectDiag, PathKind, Paths, Punch, candidates, classify_peer, count_public_families,
    usable_with_mesh,
};
use crate::lanes::{Feed, accept_direct, open_lane};

/// 最多花这么久连被控端的直连（覆盖阶段 1 Disco + 阶段 2 Birthday Paradox + QUIC 握手）
const CONNECT_TIMEOUT: Duration = Duration::from_secs(14);
/// 若对端未响应 Disco（旧版 `v0.4.1` 或特殊过滤），在该延迟后启动兼容 QUIC 尝试
const LEGACY_WAVE1_DELAY: Duration = Duration::from_millis(450);
/// 第二波伪装 QUIC 回退延迟（应对远端单侧校园网 DPI 且 Disco 丢包的极端场景）
const LEGACY_WAVE2_DELAY: Duration = Duration::from_millis(1100);
/// 未收到 Disco 时启动阶段 2 生日悖论的延迟（已检测到硬对称 NAT 时提前触发）
const BIRTHDAY_DELAY_NORMAL: Duration = Duration::from_millis(1200);
const BIRTHDAY_DELAY_HARD_NAT: Duration = Duration::from_millis(400);
/// 控制端 Disco Ping 节拍
const PUNCH_EVERY: Duration = Duration::from_millis(150);
const PUNCHES: usize = 45;
/// 已验证洞口的 QUIC 握手若意外失败，允许隔一小段时间自动补拨一次
const REDIAL_MIN_GAP: Duration = Duration::from_millis(500);

/// 控制端会话的直连任务要的东西
pub(crate) struct Session {
    pub endpoint: Endpoint,
    pub punch: Punch,
    pub session_id: u64,
    /// 服务器看到的本机地址（`SessionGrant::observed`）
    pub observed: SocketAddr,
    /// 会话的两条路：直连通了接上去、断了拿下来
    pub paths: Paths,
    /// 直连上来的流、数据报交给这个会话
    pub feed: Feed,
    /// 被控端发来的候选地址（会话的读任务转过来的）
    pub offers: mpsc::Receiver<DirectOffer>,
    /// 回答被控端（`ControllerMsg::Direct`，排进命令队列）
    pub answer: Box<dyn Fn(DirectOffer) + Send + Sync>,
    /// 可选：预先生成好的直连自签名证书（避免冷启动建连时同步生成开销）
    pub cert: Option<Cert>,
    /// 可选：每轮 P2P 诊断快照回调（上报给前端界面用于排障）
    pub on_diag: Option<Box<dyn Fn(DirectDiag) + Send + Sync>>,
}

struct DiagTracker<'a> {
    base: DirectDiag,
    disco_rx: AtomicU32,
    birthday: AtomicBool,
    emit: &'a (dyn Fn(DirectDiag) + Send + Sync),
}

impl<'a> DiagTracker<'a> {
    fn snapshot(&self, stage: &str, peer: Option<String>, detail: Option<String>) -> DirectDiag {
        DirectDiag {
            stage: stage.to_string(),
            disco_rx: self.disco_rx.load(Ordering::Relaxed),
            birthday: self.birthday.load(Ordering::Relaxed),
            peer,
            detail,
            ..self.base.clone()
        }
    }

    fn emit(&self, stage: &str, peer: Option<String>, detail: Option<String>) {
        (self.emit)(self.snapshot(stage, peer, detail));
    }
}

/// 会话的直连任务（见模块说明）。被控端不再发候选地址（会话结束）时返回
pub(crate) async fn run(s: Session) {
    let Session {
        endpoint,
        punch,
        session_id,
        observed,
        paths,
        feed,
        mut offers,
        answer,
        cert,
        on_diag,
    } = s;
    let cert = match cert {
        Some(c) => c,
        None => match Cert::generate() {
            Ok(c) => c,
            Err(e) => {
                warn!(session_id, "direct paths are unavailable: {e:#}");
                return;
            }
        },
    };
    let bypasses_route = punch.bypasses_system_route()
        || endpoint
            .local_addr()
            .is_ok_and(|a| !a.ip().is_unspecified());
    let mut next: Option<DirectOffer> = None;
    loop {
        let offer = match next.take() {
            Some(o) => o,
            None => match offers.recv().await {
                Some(o) => o,
                None => return,
            },
        };
        let started = Instant::now();
        let peer_has_ts = offer
            .addrs
            .iter()
            .any(|a| classify_peer(super::canonical(*a)) == PathKind::Tailscale);
        let mesh = if bypasses_route
            && !observed.ip().is_loopback()
            && (peer_has_ts || super::has_tailscale_route())
        {
            super::bind_system_route(super::TAILSCALE_V4)
                .and_then(|(sock, mpunch, runtime)| {
                    Endpoint::new_with_abstract_socket(
                        quinn::EndpointConfig::default(),
                        None,
                        sock,
                        runtime,
                    )
                    .map(|ep| (ep, mpunch))
                })
                .ok()
        } else {
            None
        };
        let mesh_port = mesh
            .as_ref()
            .and_then(|(ep, _)| ep.local_addr().ok().map(|a| a.port()));
        let ours = candidates(&endpoint, &punch, paths.relay(), observed, offer.round, mesh_port).await;
        // 先注册 Disco 会话再发 answer：被控端一收到就会发 Disco Ping，确保首包即秒回 Pong
        let (disco_rx, disco_guard) = punch.register_disco(offer.cert, offer.round, false);
        let mesh_disco = mesh
            .as_ref()
            .map(|(_, mp)| mp.register_disco(offer.cert, offer.round, false));
        let (mesh_ep, mesh_punch) = match mesh {
            Some((ep, mp)) => (Some(ep), Some(mp)),
            None => (None, None),
        };
        let (mesh_disco_rx, _mesh_disco_guard) = match mesh_disco {
            Some((rx, g)) => (Some(rx), Some(g)),
            None => (None, None),
        };
        let addrs = usable_with_mesh(&offer.addrs, &endpoint, mesh_ep.as_ref());
        let (ours_v6, ours_v4) = count_public_families(&ours.addrs);
        let (theirs_v6, theirs_v4) = count_public_families(&addrs);
        let relay_masked = punch.relay_is_masked();
        info!(
            session_id,
            round = offer.round,
            ours = ?ours.addrs,
            theirs = ?addrs,
            hard_symmetric = ours.hard_symmetric,
            relay_masked,
            "host offered a direct P2P path"
        );
        let diag = on_diag.as_deref().map(|emit| DiagTracker {
            base: DirectDiag {
                round: offer.round,
                stage: "probing".to_string(),
                ours_v6,
                ours_v4,
                theirs_v6,
                theirs_v4,
                hard_nat: ours.hard_symmetric,
                relay_masked,
                disco_rx: 0,
                birthday: false,
                peer: None,
                detail: None,
            },
            disco_rx: AtomicU32::new(0),
            birthday: AtomicBool::new(false),
            emit,
        });
        if let Some(ref d) = diag {
            d.emit("probing", None, None);
        }
        answer(DirectOffer {
            round: offer.round,
            addrs: ours.addrs,
            cert: cert.fingerprint,
        });
        let conn = tokio::select! {
            c = connect_with_diag(
                &endpoint,
                &punch,
                &cert,
                offer.cert,
                offer.round,
                &addrs,
                ours.hard_symmetric,
                disco_rx,
                birthday::Config::default(),
                diag.as_ref(),
                mesh_ep,
                mesh_punch,
                mesh_disco_rx,
            ) => c,
            // 被控端已经开始下一轮了
            o = offers.recv() => {
                drop(_mesh_disco_guard);
                drop(disco_guard);
                next = o;
                if next.is_none() { return; }
                continue;
            }
        };
        drop(_mesh_disco_guard);
        drop(disco_guard);
        let (conn, aux_endpoint) = match conn {
            Ok(c) => c,
            Err(e) => {
                info!(
                    session_id,
                    round = offer.round,
                    elapsed_ms = started.elapsed().as_millis() as u64,
                    "no direct path this round: {e:#}"
                );
                if let Some(ref d) = diag {
                    d.emit("failed", None, Some(format!("{e:#}")));
                }
                continue;
            }
        };
        // 被控端用的是这边开了控制通道的那一条：开不了就用不上
        let send = match open_lane(&conn, session_id, SessionLane::Control).await {
            Ok(s) => s,
            Err(e) => {
                debug!(session_id, "can't open the direct lanes: {e:#}");
                if let Some(ref d) = diag {
                    d.emit("failed", Some(conn.remote_address().to_string()), Some(format!("lanes: {e:#}")));
                }
                conn.close(0u32.into(), b"lanes");
                if let Some(ep) = aux_endpoint {
                    ep.close(0u32.into(), b"lanes");
                }
                continue;
            }
        };
        let peer_addr = conn.remote_address();
        info!(
            session_id,
            round = offer.round,
            peer = %peer_addr,
            via_birthday = aux_endpoint.is_some(),
            elapsed_ms = started.elapsed().as_millis() as u64,
            "direct path established"
        );
        if let Some(ref d) = diag {
            if aux_endpoint.is_some() {
                d.birthday.store(true, Ordering::Relaxed);
            }
            d.emit("connected", Some(peer_addr.to_string()), None);
        }
        let mut tasks = JoinSet::new();
        tasks.spawn(accept_direct(conn.clone(), session_id, feed.clone(), None));
        tasks.spawn(paths.attach(conn.clone(), send));
        tokio::select! {
            e = conn.closed() => info!(session_id, "direct path closed: {e}"),
            o = offers.recv() => next = o,
        }
        paths.detach();
        drop(tasks);
        conn.close(0u32.into(), b"closed");
        if let Some(ep) = aux_endpoint {
            ep.close(0u32.into(), b"closed");
        }
        if next.is_none() && offers.is_closed() {
            return;
        }
    }
}

/// 若双方均存在局域网私网 IPv4 候选，收到公网 Pong 时最多宽限这么久再拨公网，优先让物理私网 IPv4 胜出防 Hairpin 抢跑
const LAN_PREFER_GRACE: Duration = Duration::from_millis(25);

fn is_rfc1918_v4(ip: IpAddr) -> bool {
    matches!(ip, IpAddr::V4(v4) if v4.is_private())
}

fn is_local_or_mesh(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || (o[0] == 100 && (64..=127).contains(&o[1]))
        }
        IpAddr::V6(v6) => v6.is_loopback() || (v6.segments()[0] & 0xfe00) == 0xfc00,
    }
}

/// 往被控端的候选地址与实时发现的 `prflx` 地址建立直连（先连上的胜出；其余随之取消）。
/// 返回 `(Connection, Option<Endpoint>)`：若通过 Birthday Paradox 辅助 socket 胜出，调用方需保持辅助 `Endpoint` 存活。
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub(super) async fn connect(
    endpoint: &Endpoint,
    punch: &Punch,
    cert: &Cert,
    host: [u8; 32],
    round: u32,
    addrs: &[SocketAddr],
    hard_symmetric: bool,
    disco_rx: mpsc::UnboundedReceiver<DiscoEvent>,
    birthday_cfg: birthday::Config,
) -> Result<(Connection, Option<Endpoint>)> {
    connect_with_diag(
        endpoint,
        punch,
        cert,
        host,
        round,
        addrs,
        hard_symmetric,
        disco_rx,
        birthday_cfg,
        None,
        None,
        None,
        None,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn connect_with_diag(
    endpoint: &Endpoint,
    punch: &Punch,
    cert: &Cert,
    host: [u8; 32],
    round: u32,
    addrs: &[SocketAddr],
    hard_symmetric: bool,
    mut disco_rx: mpsc::UnboundedReceiver<DiscoEvent>,
    birthday_cfg: birthday::Config,
    diag: Option<&DiagTracker<'_>>,
    mut mesh_endpoint: Option<Endpoint>,
    mesh_punch: Option<Punch>,
    mut mesh_disco_rx: Option<mpsc::UnboundedReceiver<DiscoEvent>>,
) -> Result<(Connection, Option<Endpoint>)> {
    if addrs.is_empty() {
        anyhow::bail!("the host has no usable address");
    }
    let cfg_p2p = client_config_for(cert, host, PathKind::P2p)?;
    let cfg_lan = client_config_for(cert, host, PathKind::Lan)?;
    let cfg_ts = client_config_for(cert, host, PathKind::Tailscale)?;
    let relay_masked = punch.relay_is_masked();
    let peer_pubs = birthday::target_public_v4s(addrs, birthday_cfg.allow_non_public);
    let peer_hard_sym = super::stun::looks_hard_symmetric(addrs);
    let birthday_delay = if hard_symmetric || peer_hard_sym {
        BIRTHDAY_DELAY_HARD_NAT
    } else {
        BIRTHDAY_DELAY_NORMAL
    };
    let local_has_lan = super::route_ip_physical(super::PUBLIC_V4).is_some_and(is_rfc1918_v4);
    let has_lan_candidate = local_has_lan && addrs.iter().any(|a| is_rfc1918_v4(a.ip()));
    let started_at = Instant::now();
    let send_punch = |addr: SocketAddr| -> &Punch {
        if classify_peer(addr) == PathKind::Tailscale
            && let Some(mp) = mesh_punch.as_ref()
        {
            mp
        } else {
            punch
        }
    };

    let last_err: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
    let res = tokio::time::timeout(CONNECT_TIMEOUT, async {
        // 立即发首轮双格式 Disco Ping（0ms，原生高熵 + RFC 5389 STUN 伪装），让两端洞口第一时间建立
        for &addr in addrs {
            let p = send_punch(addr);
            p.send_disco_ping(addr, &host, round, false, false);
            p.send_disco_ping_stun(addr, &host, round, false, false);
        }

        let mut attempts: JoinSet<(Result<Connection, quinn::ConnectionError>, bool)> = JoinSet::new();
        let mut birthday_task: JoinSet<Result<(Connection, Endpoint)>> = JoinSet::new();
        let mut dialed_at: HashMap<SocketAddr, Instant> = HashMap::new();
        let mut punch_targets: Vec<SocketAddr> = addrs.to_vec();
        let mut known_set: HashSet<SocketAddr> = addrs.iter().copied().collect();
        let mut disco_seen = false;
        let mut legacy_wave1_fired = false;
        let mut legacy_wave2_fired = false;
        let mut birthday_started = false;
        let mut punch_count: usize = 1;
        let mut deferred_wan: Vec<SocketAddr> = Vec::new();
        let mut lan_grace_done = !has_lan_candidate;

        let dial = |attempts: &mut JoinSet<(Result<Connection, quinn::ConnectionError>, bool)>,
                    dialed_at: &mut HashMap<SocketAddr, Instant>,
                    mep: Option<&Endpoint>,
                    addr: SocketAddr,
                    force: bool| {
            let now = Instant::now();
            if !force
                && dialed_at
                    .get(&addr)
                    .is_some_and(|t| now.duration_since(*t) < REDIAL_MIN_GAP)
            {
                return;
            }
            dialed_at.insert(addr, now);
            let kind = classify_peer(addr);
            let cfg = match kind {
                PathKind::Tailscale => &cfg_ts,
                PathKind::Lan => &cfg_lan,
                _ => &cfg_p2p,
            };
            let (target_ep, via_mesh) = match (kind == PathKind::Tailscale, mep) {
                (true, Some(mep)) => (mep, true),
                _ => (endpoint, false),
            };
            if let Ok(connecting) = target_ep.connect_with(cfg.clone(), addr, SERVER_NAME) {
                attempts.spawn(async move { (connecting.await, via_mesh) });
            }
        };

        let punch_sleep = tokio::time::sleep(Duration::from_millis(25));
        tokio::pin!(punch_sleep);
        let lan_grace = tokio::time::sleep(LAN_PREFER_GRACE);
        tokio::pin!(lan_grace);
        let legacy_wave1 = tokio::time::sleep(LEGACY_WAVE1_DELAY);
        tokio::pin!(legacy_wave1);
        let legacy_wave2 = tokio::time::sleep(LEGACY_WAVE2_DELAY);
        tokio::pin!(legacy_wave2);
        let birthday_sleep = tokio::time::sleep(birthday_delay);
        tokio::pin!(birthday_sleep);

        loop {
            tokio::select! {
                Some(ev) = async {
                    match mesh_disco_rx.as_mut() {
                        Some(m) => tokio::select! {
                            v = disco_rx.recv() => v,
                            v = m.recv() => v,
                        },
                        None => disco_rx.recv().await,
                    }
                } => {
                    let (peer, observed_self, supports_mask, from_aux, kind_label) = match ev {
                        DiscoEvent::Pong { from, observed, supports_mask, from_aux } => {
                            (from, observed, supports_mask, from_aux, "pong")
                        }
                        DiscoEvent::Ping { from, supports_mask, from_aux } => {
                            (from, None, supports_mask, from_aux, "ping")
                        }
                    };
                    let is_prflx = known_set.insert(peer);
                    if is_prflx {
                        punch_targets.push(peer);
                    }
                    let rx_total = if let Some(d) = diag {
                        d.disco_rx.fetch_add(1, Ordering::Relaxed) + 1
                    } else {
                        0
                    };
                    if !disco_seen || is_prflx || from_aux {
                        info!(
                            round,
                            %peer,
                            ?observed_self,
                            kind = kind_label,
                            supports_mask,
                            from_aux,
                            prflx = is_prflx,
                            "controller verified P2P pinhole via Disco, dialing QUIC"
                        );
                    }
                    if !disco_seen && let Some(d) = diag {
                        d.emit(
                            "disco",
                            Some(peer.to_string()),
                            Some(format!("{kind_label}#{rx_total}")),
                        );
                    }
                    disco_seen = true;
                    if supports_mask {
                        send_punch(peer).enable_mask_for(peer);
                    }
                    // 若是私网 IPv4 或宽限窗口已满，立即发起 QUIC；否则暂缓公网拨号 45ms 让私网优先抢跑
                    if is_rfc1918_v4(peer.ip())
                        || lan_grace_done
                        || started_at.elapsed() >= LAN_PREFER_GRACE
                    {
                        dial(&mut attempts, &mut dialed_at, mesh_endpoint.as_ref(), peer, false);
                    } else if !deferred_wan.contains(&peer) {
                        deferred_wan.push(peer);
                    }
                }

                _ = &mut lan_grace, if !lan_grace_done => {
                    lan_grace_done = true;
                    for addr in std::mem::take(&mut deferred_wan) {
                        dial(&mut attempts, &mut dialed_at, mesh_endpoint.as_ref(), addr, false);
                    }
                }

                Some(done) = attempts.join_next(), if !attempts.is_empty() => {
                    match done {
                        Ok((Ok(conn), via_mesh)) => {
                            let aux = if via_mesh { mesh_endpoint.take() } else { None };
                            return Ok((conn, aux));
                        }
                        Ok((Err(e), _)) => {
                            debug!(round, "direct QUIC attempt failed: {e}");
                            *last_err.lock().unwrap() = Some(e.to_string());
                        }
                        Err(e) => {
                            *last_err.lock().unwrap() = Some(e.to_string());
                        }
                    }
                }

                Some(done) = birthday_task.join_next(), if !birthday_task.is_empty() => {
                    match done {
                        Ok(Ok((conn, aux_ep))) => return Ok((conn, Some(aux_ep))),
                        Ok(Err(e)) => {
                            debug!(round, "birthday controller task ended: {e:#}");
                            *last_err.lock().unwrap() = Some(format!("{e:#}"));
                        }
                        Err(e) => {
                            *last_err.lock().unwrap() = Some(e.to_string());
                        }
                    }
                }

                _ = &mut punch_sleep, if punch_count < PUNCHES => {
                    punch_count += 1;
                    for &addr in &punch_targets {
                        let p = send_punch(addr);
                        if punch_count <= 3 {
                            p.send_disco_ping(addr, &host, round, false, false);
                            p.send_disco_ping_stun(addr, &host, round, false, false);
                        } else if punch_count.is_multiple_of(2) {
                            p.send_disco_ping_stun(addr, &host, round, false, false);
                        } else {
                            p.send_disco_ping(addr, &host, round, false, false);
                        }
                    }
                    let next_gap = match punch_count {
                        2 => Duration::from_millis(35),
                        3 => Duration::from_millis(50),
                        _ => PUNCH_EVERY,
                    };
                    punch_sleep
                        .as_mut()
                        .reset(tokio::time::Instant::now() + next_gap);
                }

                _ = &mut legacy_wave1, if !legacy_wave1_fired => {
                    legacy_wave1_fired = true;
                    if !disco_seen {
                        debug!(
                            round,
                            relay_masked,
                            "no Disco reply yet, starting fallback QUIC wave 1"
                        );
                        for &addr in addrs {
                            // 若本端连中转已命中校园网 DPI，则对公网 WAN 候选直接启用 Long Header 掩码；
                            // 局域网/Tailscale 保留明文以兼容旧版 v0.4.1
                            if relay_masked && !is_local_or_mesh(addr.ip()) {
                                send_punch(addr).enable_mask_for(addr);
                            }
                            dial(&mut attempts, &mut dialed_at, mesh_endpoint.as_ref(), addr, true);
                        }
                    }
                }

                _ = &mut legacy_wave2, if !legacy_wave2_fired => {
                    legacy_wave2_fired = true;
                    if !disco_seen {
                        debug!(round, "no Disco reply yet, starting masked QUIC wave 2");
                        for &addr in addrs {
                            if !is_local_or_mesh(addr.ip()) {
                                send_punch(addr).enable_mask_for(addr);
                            }
                            dial(&mut attempts, &mut dialed_at, mesh_endpoint.as_ref(), addr, true);
                        }
                    }
                }

                _ = &mut birthday_sleep, if !birthday_started => {
                    birthday_started = true;
                    if !disco_seen && !peer_pubs.is_empty() {
                        info!(
                            round,
                            targets = ?peer_pubs,
                            hard_symmetric,
                            "Stage 1 Disco quiet, starting Stage 2 Birthday Paradox NAT4 punch"
                        );
                        if let Some(d) = diag {
                            d.birthday.store(true, Ordering::Relaxed);
                            d.emit("birthday", None, None);
                        }
                        let p = punch.clone();
                        let c = cert.clone_cert();
                        let targets = peer_pubs.clone();
                        birthday_task.spawn(async move {
                            birthday::run_controller(p, targets, &c, host, round, birthday_cfg)
                                .await
                        });
                    }
                }
            }
        }
    })
    .await;
    match res {
        Ok(inner) => inner,
        Err(_) => match last_err.into_inner().unwrap() {
            Some(detail) => anyhow::bail!("timed out connecting the direct path (last: {detail})"),
            None => anyhow::bail!("timed out connecting the direct path"),
        },
    }
}
