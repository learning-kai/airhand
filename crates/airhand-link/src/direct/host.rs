//! 被控端的直连（见 [`super`] 的模块说明）。
//!
//! * [`DirectHub`]：被控端和服务器的一条连接上一个。在连中转的 endpoint 上接受控制端连过来的直连（自动兼容明文与
//!   DPI 伪装 QUIC Long Header），按控制端证书指纹交给对应会话；
//! * [`run`]：每个会话一个任务。先在主 `PunchSocket` 上注册抗 DPI 认证 Disco 会话，再发候选地址（[`HostMsg::Direct`]），
//!   收到控制端回答后并发执行：
//!   1. 阶段 1 双向 Disco Ping/Pong + 实时 `prflx` 地址学习；
//!   2. 若阶段 1 静默且对端存在公网 IPv4，自动启动阶段 2 Birthday Paradox 多端口打洞与辅助 `quinn::Endpoint` 接管；
//!   3. 通了之后接到会话的 [`Paths`] 上，按 [`Selector`] 无感切到高带宽直连。

use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant as StdInstant};

use airhand_proto::SessionLane;
use airhand_proto::session::{DirectOffer, HostDatagram, HostMsg};
use anyhow::{Context, Result};
use quinn::{Connection, Endpoint, RecvStream};
use tokio::sync::{Notify, Semaphore, mpsc};
use tokio::task::JoinSet;
use tokio::time::Instant;
use tracing::{debug, info, warn};

use super::birthday;
use super::disco::DiscoEvent;
use super::select::{PROBE_EVERY, Selector, Switch};
use super::tls::{self, Cert};
use super::{PathKind, Punch, Via, candidates, classify_peer, usable_with_mesh};
use crate::clock::now_us;
use crate::host::{Acks, Outbox, Request};
use crate::lanes::{Feed, accept_direct, open_lane};
use crate::paths::{DatagramSender, Paths};
use crate::tasks::OwnedTask;

/// 同时最多这么多条还没交给会话的直连（握手中、等控制端的回答到）
const MAX_ARRIVING: usize = 32;
/// 发了候选地址之后最多等控制端的回答这么久
const ANSWER_TIMEOUT: Duration = Duration::from_secs(10);
/// 收到控制端的回答之后最多等它连过来这么久（覆盖阶段 1 Disco + 阶段 2 Birthday Paradox + QUIC 握手）
const CONNECT_TIMEOUT: Duration = Duration::from_secs(14);
/// 公网候选没有收到 Disco 时尽早启动多端口探测，减少 relay 阶段等待。
const BIRTHDAY_DELAY_NORMAL: Duration = Duration::from_millis(500);
const BIRTHDAY_DELAY_HARD_NAT: Duration = Duration::from_millis(400);
/// 若阶段 1 已收到 Disco 但该路径 QUIC 握手持续未完成（例如单向通/MTU 黑洞），额外宽限这么久后仍启动阶段 2 突破
const BIRTHDAY_GRACE_AFTER_DISCO: Duration = Duration::from_millis(2400);
/// Disco Ping 每隔这么久发一轮，发这么多轮（首轮 0ms+40ms 双连发抢先打开 NAT3 洞口）
const PUNCH_EVERY: Duration = Duration::from_millis(100);
const PUNCHES: usize = 60;
/// 直连断了之后过这么久再来一轮
const RETRY_AFTER_LOSS: Duration = Duration::from_secs(2);
/// 公网打洞失败后更快刷新映射，连续失败时逐步拉长间隔以控制探测流量。
const RETRY_BACKOFF: [Duration; 5] = [
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(4),
    Duration::from_secs(8),
    Duration::from_secs(15),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ServeExit {
    /// 直连通道未打开成功
    Failed,
    /// 直连自然结束或僵死断开，短暂停顿后重试
    RetryLater,
    /// 控制端主动请求立即重探 P2P，跳过退避立刻发起下一轮
    RetryNow,
}

#[derive(Default)]
struct HubState {
    /// 正在发候选地址的会话有几个：只有这时才接受直连
    offering: usize,
    /// 控制端的证书指纹 → 等它连过来的会话
    expecting: HashMap<[u8; 32], mpsc::Sender<Connection>>,
}

/// 被控端和服务器的一条连接上的直连（见模块说明）
pub struct DirectHub {
    endpoint: Endpoint,
    punch: Punch,
    relay: Connection,
    bypasses_route: bool,
    arriving: Arc<Semaphore>,
    /// 主 socket 绑定物理网卡时，动态按需开启未绑定系统路由的辅助 socket，承接 Tailscale 与次物理网段局域网直连
    mesh: Mutex<Option<(Endpoint, Punch, OwnedTask<()>)>>,
    cert: Cert,
    lan_cfg: Arc<quinn::ServerConfig>,
    ts_cfg: Arc<quinn::ServerConfig>,
    state: Mutex<HubState>,
    /// 有会话开始等控制端了
    expected: Notify,
}

/// 交给每个会话的直连（[`crate::host::Incoming::direct`]）
#[derive(Clone)]
pub struct HostLink {
    pub hub: Arc<DirectHub>,
    /// 服务器看到的本机地址（`ServerMsg::Incoming::observed`）
    pub observed: SocketAddr,
}

/// 一个会话在发候选地址（[`DirectHub::offering`]），丢掉时不再算
pub(super) struct Offering(Arc<DirectHub>);

impl Drop for Offering {
    fn drop(&mut self) {
        self.0.state.lock().unwrap().offering -= 1;
    }
}

/// 一个会话在等证书指纹是这个的控制端连过来（[`DirectHub::expect`]），丢掉时不再等
pub(super) struct Expecting(Arc<DirectHub>, [u8; 32]);

impl Drop for Expecting {
    fn drop(&mut self) {
        self.0.state.lock().unwrap().expecting.remove(&self.1);
    }
}

impl DirectHub {
    /// 在被控端和服务器的连接上开始接受直连（`endpoint`、`punch`、`relay` 是 [`crate::net::Signal`] 里的）。
    /// 返回的任务丢掉时停止
    pub fn start(
        endpoint: &Endpoint,
        punch: &Punch,
        relay: &Connection,
    ) -> Result<(Arc<Self>, OwnedTask<()>)> {
        let cert = Cert::generate()?;
        endpoint.set_server_config(Some(tls::server_config(&cert)?));
        let lan_cfg = Arc::new(tls::server_config_for(&cert, PathKind::Lan)?);
        let ts_cfg = Arc::new(tls::server_config_for(&cert, PathKind::Tailscale)?);
        let bypasses_route = punch.bypasses_system_route()
            || endpoint
                .local_addr()
                .is_ok_and(|a| !a.ip().is_unspecified());
        let arriving = Arc::new(Semaphore::new(MAX_ARRIVING));
        let hub = Arc::new(Self {
            endpoint: endpoint.clone(),
            punch: punch.clone(),
            relay: relay.clone(),
            bypasses_route,
            arriving: arriving.clone(),
            mesh: Mutex::default(),
            cert,
            lan_cfg,
            ts_cfg,
            state: Mutex::default(),
            expected: Notify::new(),
        });
        hub.ensure_mesh(&[], false);
        let primary_ep = hub.endpoint.clone();
        let hub_primary = hub.clone();
        let task = OwnedTask(tokio::spawn(async move {
            hub_primary.accept_on(&primary_ep, &arriving).await;
        }));
        if !relay.remote_address().ip().is_loopback()
            && let Ok(local) = endpoint.local_addr()
            && local.port() != 0
        {
            super::stun::spawn_prefetch(
                punch.clone(),
                endpoint.clone(),
                super::canonical(relay.remote_address()),
            );
            if local.ip().is_unspecified() || super::is_private_lan_v4(local.ip()) {
                super::upnp::spawn_prefetch(local.port());
            }
        }
        Ok((hub, task))
    }

    /// 按需动态拉起未绑定物理网卡的系统路由辅助 socket：
    /// 即使软件启动后再开启 Tailscale、电脑多网卡热点/USB 共享、或首轮物理口直连失败需按系统路由兜底（企业专网/切换网卡），都能立即打通！
    pub(super) fn ensure_mesh(self: &Arc<Self>, peer_addrs: &[SocketAddr], force_fallback: bool) {
        let bypasses = self.bypasses_route || self.punch.bypasses_system_route();
        if !bypasses || self.relay.remote_address().ip().is_loopback() {
            return;
        }
        if self.mesh.lock().unwrap().is_some() {
            return;
        }
        let peer_has_ts = peer_addrs
            .iter()
            .any(|a| classify_peer(super::canonical(*a)) == PathKind::Tailscale);
        let need_mesh = force_fallback
            || peer_has_ts
            || super::has_tailscale_route()
            || super::has_multi_lan_subnets();
        if !need_mesh {
            return;
        }
        let mesh_cfg =
            tls::server_config_for(&self.cert, PathKind::Tailscale).map_err(std::io::Error::other);
        let created = mesh_cfg.and_then(|cfg| {
            super::bind_system_route(super::TAILSCALE_V4).and_then(|(sock, mpunch, runtime)| {
                Endpoint::new_with_abstract_socket(
                    quinn::EndpointConfig::default(),
                    Some(cfg),
                    sock,
                    runtime,
                )
                .map(|ep| (ep, mpunch))
            })
        });
        match created {
            Ok((ep, mpunch)) => {
                let mut guard = self.mesh.lock().unwrap();
                if guard.is_some() {
                    ep.close(0u32.into(), b"dup");
                    return;
                }
                if let Ok(addr) = ep.local_addr() {
                    info!(%addr, "started secondary unbound Tailscale/multi-LAN direct socket");
                }
                let accept_hub = self.clone();
                let accept_ep = ep.clone();
                let arriving = self.arriving.clone();
                let accept_task = OwnedTask(tokio::spawn(async move {
                    accept_hub.accept_on(&accept_ep, &arriving).await;
                }));
                *guard = Some((ep, mpunch, accept_task));
            }
            Err(e) => {
                debug!("couldn't start secondary Tailscale/multi-LAN direct socket: {e:#}");
            }
        }
    }

    pub(super) fn mesh_port(&self) -> Option<u16> {
        self.mesh
            .lock()
            .unwrap()
            .as_ref()
            .and_then(|(ep, _, _)| ep.local_addr().ok().map(|a| a.port()))
    }

    pub(super) fn mesh_endpoint(&self) -> Option<Endpoint> {
        self.mesh
            .lock()
            .unwrap()
            .as_ref()
            .map(|(ep, _, _)| ep.clone())
    }

    pub(super) fn mesh_punch(&self) -> Option<Punch> {
        self.mesh
            .lock()
            .unwrap()
            .as_ref()
            .map(|(_, p, _)| p.clone())
    }

    pub(super) fn offering(self: &Arc<Self>) -> Offering {
        self.state.lock().unwrap().offering += 1;
        Offering(self.clone())
    }

    pub(super) fn expect(
        self: &Arc<Self>,
        controller: [u8; 32],
    ) -> (mpsc::Receiver<Connection>, Expecting) {
        let (tx, rx) = mpsc::channel(4);
        self.state.lock().unwrap().expecting.insert(controller, tx);
        self.expected.notify_waiters();
        (rx, Expecting(self.clone(), controller))
    }

    #[cfg(test)]
    pub(super) fn cert(&self) -> &Cert {
        &self.cert
    }

    #[cfg(test)]
    pub(super) fn punch(&self) -> &Punch {
        &self.punch
    }

    async fn accept_on(self: &Arc<Self>, ep: &Endpoint, arriving: &Arc<Semaphore>) {
        while let Some(incoming) = ep.accept().await {
            let wanted = self.state.lock().unwrap().offering > 0;
            let permit = arriving.clone().try_acquire_owned();
            let (true, Ok(permit)) = (wanted, permit) else {
                incoming.refuse();
                continue;
            };
            let hub = self.clone();
            tokio::spawn(async move {
                let _permit = permit;
                let from = incoming.remote_address();
                match tokio::time::timeout(CONNECT_TIMEOUT, hub.arrive(incoming)).await {
                    Ok(Ok(())) => {}
                    Ok(Err(e)) => debug!(%from, "refused a direct connection: {e:#}"),
                    Err(_) => debug!(%from, "a direct connection isn't expected by any session"),
                }
            });
        }
    }

    /// 控制端连过来：按来源网段选择最优传输参数握手，按证书指纹交给在等它的会话
    async fn arrive(&self, incoming: quinn::Incoming) -> Result<()> {
        let from = super::canonical(incoming.remote_address());
        let connecting = match classify_peer(from) {
            PathKind::Lan => incoming.accept_with(self.lan_cfg.clone())?,
            PathKind::Tailscale => incoming.accept_with(self.ts_cfg.clone())?,
            _ => incoming.accept()?,
        };
        let conn = connecting.await?;
        let fp = tls::peer_fingerprint(&conn).context("no client certificate")?;
        loop {
            let expected = self.expected.notified();
            let to = self.state.lock().unwrap().expecting.get(&fp).cloned();
            if let Some(to) = to {
                return to.send(conn).await.ok().context("the session ended");
            }
            expected.await;
        }
    }
}

/// 会话的直连任务要的东西（[`crate::host::HostStreams`] 给）
pub(crate) struct Session {
    pub link: HostLink,
    pub session_id: u64,
    /// 会话的两条路：直连通了接上去、断了拿下来，画面、声音走哪条由这里决定
    pub paths: Paths,
    /// 发探测（控制数据报，每条路各一个）
    pub datagrams: DatagramSender,
    /// 弹回来的探测：从哪条路来、发出的时刻（`ControllerDatagram::Echo`，读任务转过来的）
    pub echoes: mpsc::Receiver<(Via, u64)>,
    /// 直连上来的流、数据报交给会话
    pub feed: Feed,
    /// 发 [`HostMsg::Direct`]
    pub out: Outbox,
    /// 控制端的回答（[`airhand_proto::session::ControllerMsg::Direct`]，读任务转过来的）
    pub answers: mpsc::Receiver<DirectOffer>,
    /// 画面的确认交给谁（平台的，会话开始时才有）：换路时告诉它
    pub acks: Arc<OnceLock<Arc<dyn Acks>>>,
    /// 直连断了要一个关键帧：交给会话
    pub keyframe: mpsc::WeakSender<Request>,
    /// 会话开始了（发了 Hello）才开始：之前不把本机的地址告诉控制端
    pub started: Arc<Notify>,
}

/// 休眠 `wait`，若期间控制端发来 `RETRY_DIRECT_ROUND` 唤醒信号则立即结束等待并重置退避；返回 false 表示通道关闭。
async fn sleep_or_retry_nudge(
    answers: &mut mpsc::Receiver<DirectOffer>,
    wait: Duration,
    failures: &mut usize,
    session_id: u64,
) -> bool {
    let timer = tokio::time::sleep(wait);
    tokio::pin!(timer);
    loop {
        tokio::select! {
            _ = &mut timer => return true,
            msg = answers.recv() => match msg {
                Some(a) if a.round == super::RETRY_DIRECT_ROUND => {
                    info!(session_id, "controller requested immediate P2P upgrade from relay");
                    *failures = 0;
                    return true;
                }
                Some(_) => {}
                None => return false,
            },
        }
    }
}

/// 会话的直连任务（见模块说明）。会话结束时被丢掉
pub(crate) async fn run(mut s: Session) {
    s.started.notified().await;
    let mut round = 0u32;
    let mut failures: usize = 0;
    loop {
        round = round.wrapping_add(1);
        if round == 0 || round == super::RETRY_DIRECT_ROUND {
            round = 1;
        }
        let started = StdInstant::now();
        let hub = s.link.hub.clone();
        hub.ensure_mesh(&[], round >= 2);
        let ours = candidates(
            &hub.endpoint,
            &hub.punch,
            &hub.relay,
            s.link.observed,
            round,
            hub.mesh_port(),
        )
        .await;
        info!(
            session_id = s.session_id,
            round,
            ours = ?ours.addrs,
            hard_symmetric = ours.hard_symmetric,
            relay_masked = hub.punch.relay_is_masked(),
            "offering a direct P2P path"
        );
        // 先开始接受直连并注册 Disco 会话再发 offer：控制端一收到就会发 Disco Ping / 连过来
        let offering = hub.offering();
        let (disco_rx, disco_guard) = hub.punch.register_disco(hub.cert.fingerprint, round, true);
        let mesh_disco = hub
            .mesh_punch()
            .map(|p| p.register_disco(hub.cert.fingerprint, round, true));
        let (mesh_disco_rx, _mesh_disco_guard) = match mesh_disco {
            Some((rx, g)) => (Some(rx), Some(g)),
            None => (None, None),
        };
        let offer = DirectOffer {
            round,
            addrs: ours.addrs,
            cert: hub.cert.fingerprint,
        };
        if s.out.send(&HostMsg::Direct(offer)).is_err() {
            return;
        }
        let conn = establish(&mut s, round, ours.hard_symmetric, disco_rx, mesh_disco_rx).await;
        drop(_mesh_disco_guard);
        drop(disco_guard);
        drop(offering);
        let outcome = match conn {
            Some((conn, first, aux_endpoint)) => {
                info!(
                    session_id = s.session_id,
                    round,
                    peer = %conn.remote_address(),
                    via_birthday = aux_endpoint.is_some(),
                    elapsed_ms = started.elapsed().as_millis() as u64,
                    "direct path established"
                );
                let kind = super::interfaces::connected_kind(&ours.interfaces, &conn);
                let res = serve(&mut s, conn, first, kind).await;
                if let Some(ep) = aux_endpoint {
                    ep.close(0u32.into(), b"closed");
                }
                res
            }
            None => ServeExit::Failed,
        };
        match outcome {
            ServeExit::RetryNow => {
                failures = 0;
                continue;
            }
            ServeExit::RetryLater => {
                failures = 0;
                if !sleep_or_retry_nudge(
                    &mut s.answers,
                    RETRY_AFTER_LOSS,
                    &mut failures,
                    s.session_id,
                )
                .await
                {
                    return;
                }
                continue;
            }
            ServeExit::Failed => {}
        }
        // 没连上，或者连上了却用不了：静默指数退避后在后台继续尝试直连，同时随时响应控制端主动升级 P2P 请求
        let wait = RETRY_BACKOFF[failures.min(RETRY_BACKOFF.len() - 1)];
        failures = failures.saturating_add(1);
        info!(
            session_id = s.session_id,
            round,
            elapsed_ms = started.elapsed().as_millis() as u64,
            retry_in_secs = wait.as_secs(),
            "no direct path this round, retrying in background"
        );
        if !sleep_or_retry_nudge(&mut s.answers, wait, &mut failures, s.session_id).await {
            return;
        }
    }
}

/// 等控制端回答这一轮、执行 Disco 双向打洞与阶段 2 生日悖论突破、等控制端连过来。
async fn establish(
    s: &mut Session,
    round: u32,
    hard_symmetric: bool,
    disco_rx: mpsc::UnboundedReceiver<DiscoEvent>,
    mesh_disco_rx: Option<mpsc::UnboundedReceiver<DiscoEvent>>,
) -> Option<(Connection, RecvStream, Option<Endpoint>)> {
    let answer = tokio::time::timeout(ANSWER_TIMEOUT, async {
        loop {
            let a = s.answers.recv().await?;
            if a.round == round {
                return Some(a);
            }
        }
    })
    .await
    .ok()
    .flatten()?;
    let hub = s.link.hub.clone();
    hub.ensure_mesh(&answer.addrs, round >= 2);
    let mesh_ep = hub.mesh_endpoint();
    let addrs = usable_with_mesh(&answer.addrs, &hub.endpoint, mesh_ep.as_ref());
    info!(
        session_id = s.session_id,
        round,
        theirs = ?addrs,
        "received peer direct answer, starting Disco punch"
    );
    punch_and_accept_with_mesh(
        &hub,
        answer.cert,
        round,
        &addrs,
        hard_symmetric,
        disco_rx,
        mesh_disco_rx,
        birthday::Config::default(),
    )
    .await
}

/// 被控端核心打洞与接管流程（同时供生产会话与真实 NAT/DPI 仿真集成测试复用）
#[cfg_attr(not(test), allow(dead_code))]
#[allow(clippy::too_many_arguments)]
pub(super) async fn punch_and_accept(
    hub: &Arc<DirectHub>,
    controller_cert: [u8; 32],
    round: u32,
    addrs: &[SocketAddr],
    hard_symmetric: bool,
    disco_rx: mpsc::UnboundedReceiver<DiscoEvent>,
    birthday_cfg: birthday::Config,
) -> Option<(Connection, RecvStream, Option<Endpoint>)> {
    punch_and_accept_with_mesh(
        hub,
        controller_cert,
        round,
        addrs,
        hard_symmetric,
        disco_rx,
        None,
        birthday_cfg,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn punch_and_accept_with_mesh(
    hub: &Arc<DirectHub>,
    controller_cert: [u8; 32],
    round: u32,
    addrs: &[SocketAddr],
    hard_symmetric: bool,
    mut disco_rx: mpsc::UnboundedReceiver<DiscoEvent>,
    mut mesh_disco_rx: Option<mpsc::UnboundedReceiver<DiscoEvent>>,
    birthday_cfg: birthday::Config,
) -> Option<(Connection, RecvStream, Option<Endpoint>)> {
    let (mut arrived, _expecting) = hub.expect(controller_cert);
    let host_cert = hub.cert.fingerprint;
    let peer_pubs = birthday::target_public_v4s(addrs, birthday_cfg.allow_non_public);
    let peer_hard_sym = super::stun::looks_hard_symmetric(addrs);
    let birthday_delay = if hard_symmetric || peer_hard_sym {
        BIRTHDAY_DELAY_HARD_NAT
    } else {
        BIRTHDAY_DELAY_NORMAL
    };
    let mesh_punch = hub.mesh_punch();
    let send_punches = |to: SocketAddr, native: bool, stun: bool| {
        let kind = classify_peer(to);
        if kind == PathKind::Tailscale
            && let Some(mp) = mesh_punch.as_ref()
        {
            if native {
                mp.send_disco_ping(to, &host_cert, round, true, false);
            }
            if stun {
                mp.send_disco_ping_stun(to, &host_cert, round, true, false);
            }
            return;
        }
        if native {
            hub.punch
                .send_disco_ping(to, &host_cert, round, true, false);
        }
        if stun {
            hub.punch
                .send_disco_ping_stun(to, &host_cert, round, true, false);
        }
        if (kind == PathKind::Lan || round >= 2)
            && let Some(mp) = mesh_punch.as_ref()
        {
            if native {
                mp.send_disco_ping(to, &host_cert, round, true, false);
            }
            if stun {
                mp.send_disco_ping_stun(to, &host_cert, round, true, false);
            }
        }
    };

    tokio::time::timeout(CONNECT_TIMEOUT, async {
        // 立刻发首轮双格式认证 Disco Ping（原生高熵 + RFC 5389 STUN 伪装），抢先撕开被控端 NAT3/防火墙洞口
        for &a in addrs {
            send_punches(a, true, true);
        }

        let mut punch_targets: Vec<SocketAddr> = addrs.to_vec();
        let mut known_set: HashSet<SocketAddr> = addrs.iter().copied().collect();
        let mut disco_seen = false;
        let mut birthday_deferred = false;
        let mut birthday_started = false;
        let mut punch_count: usize = 1;
        let mut birthday_task: JoinSet<Result<(Connection, RecvStream, Endpoint)>> = JoinSet::new();

        let punch_sleep = tokio::time::sleep(Duration::from_millis(40));
        tokio::pin!(punch_sleep);
        let birthday_sleep = tokio::time::sleep(birthday_delay);
        tokio::pin!(birthday_sleep);
        let chosen_fut = chosen(&mut arrived);
        tokio::pin!(chosen_fut);

        loop {
            tokio::select! {
                res = &mut chosen_fut => {
                    return res.map(|(conn, first)| (conn, first, None));
                }

                Some(done) = birthday_task.join_next(), if !birthday_task.is_empty() => {
                    match done {
                        Ok(Ok((conn, first, aux_ep))) => {
                            return Some((conn, first, Some(aux_ep)));
                        }
                        Ok(Err(e)) => {
                            debug!(round, "birthday host task ended: {e:#}");
                        }
                        Err(e) => {
                            debug!(round, "birthday host task panicked/cancelled: {e}");
                        }
                    }
                }

                Some((ev, from_mesh)) = async {
                    match mesh_disco_rx.as_mut() {
                        Some(m) => tokio::select! {
                            v = disco_rx.recv() => v.map(|e| (e, false)),
                            v = m.recv() => v.map(|e| (e, true)),
                        },
                        None => disco_rx.recv().await.map(|e| (e, false)),
                    }
                } => {
                    let (peer, supports_mask, from_aux, kind_label) = match ev {
                        DiscoEvent::Ping { from, supports_mask, from_aux } => {
                            (from, supports_mask, from_aux, "ping")
                        }
                        DiscoEvent::Pong { from, supports_mask, from_aux, .. } => {
                            (from, supports_mask, from_aux, "pong")
                        }
                    };
                    let is_prflx = known_set.insert(peer);
                    if is_prflx {
                        punch_targets.push(peer);
                    }
                    if !disco_seen || is_prflx || from_aux {
                        info!(
                            round,
                            %peer,
                            kind = kind_label,
                            supports_mask,
                            from_aux,
                            from_mesh,
                            prflx = is_prflx,
                            "host verified P2P pinhole via Disco"
                        );
                    }
                    disco_seen = true;
                    let p = if from_mesh {
                        mesh_punch.as_ref().unwrap_or(&hub.punch)
                    } else {
                        &hub.punch
                    };
                    if supports_mask {
                        p.enable_mask_for(peer);
                    }
                    // 对新发现的 prflx 立即补发双格式 Disco Ping 巩固双向洞口
                    if is_prflx {
                        p.send_disco_ping(peer, &host_cert, round, true, false);
                        p.send_disco_ping_stun(peer, &host_cert, round, true, false);
                    }
                }

                _ = &mut punch_sleep, if punch_count < PUNCHES => {
                    punch_count += 1;
                    for &a in &punch_targets {
                        if punch_count <= 3 {
                            send_punches(a, true, true);
                        } else if punch_count.is_multiple_of(2) {
                            send_punches(a, false, true);
                        } else {
                            send_punches(a, true, false);
                        }
                    }
                    punch_sleep
                        .as_mut()
                        .reset(Instant::now() + PUNCH_EVERY);
                }

                _ = &mut birthday_sleep, if !birthday_started => {
                    if disco_seen && !birthday_deferred {
                        // 阶段 1 已收到 Disco 但 QUIC 尚未完成：短暂宽限后再决定是否启动阶段 2，防止坏/单向路径永久压制生日悖论
                        birthday_deferred = true;
                        birthday_sleep
                            .as_mut()
                            .reset(Instant::now() + BIRTHDAY_GRACE_AFTER_DISCO);
                        continue;
                    }
                    birthday_started = true;
                    if !peer_pubs.is_empty() {
                        info!(
                            round,
                            targets = ?peer_pubs,
                            hard_symmetric,
                            disco_seen,
                            "starting Stage 2 Birthday Paradox NAT4 punch on host"
                        );
                        let p = hub.punch.clone();
                        let c = hub.cert.clone_cert();
                        let targets = peer_pubs.clone();
                        birthday_task.spawn(async move {
                            birthday::run_host(
                                p,
                                targets,
                                &c,
                                controller_cert,
                                round,
                                birthday_cfg,
                            )
                            .await
                        });
                    }
                }
            }
        }
    })
    .await
    .ok()
    .flatten()
}

/// 控制端连过来的直连里它用的那一条，和它在上面开的第一条流。
///
/// 它往本端的每个地址都发起连接，好几个地址通到这里时（同一台电脑的不同地址、局域网的 IPv4 和 IPv6……）会连上好几条。
/// 它用它那边先连上的那条，马上在上面开控制通道，其余的关掉；这边要是也拿先连上的那条，两边的"先"不一定是同一条：
/// 这边用着它已经关掉的那条，它用着这边不要的那条，直连通了却用不上。所以这边等的是第一条开了流的连接。
/// 其余的连接随之丢掉（关掉）。`arrived` 没有连接要来了时返回 `None`
async fn chosen(arrived: &mut mpsc::Receiver<Connection>) -> Option<(Connection, RecvStream)> {
    let mut opened = JoinSet::new();
    loop {
        tokio::select! {
            Some(conn) = arrived.recv() => {
                opened.spawn(async move {
                    let first = conn.accept_uni().await;
                    (conn, first)
                });
            }
            // 只匹配 `Some(_)`：没被选中、被关掉的连接不能让这个分支在这一轮 select 里停用（见 lanes 的 Router::run）
            Some(r) = opened.join_next() => {
                if let Ok((conn, Ok(first))) = r {
                    return Some((conn, first));
                }
            }
            else => return None,
        }
    }
}

/// 直连建好初期按此间隔快速发前 10 个探针（50ms 内完成快速定标秒切直连），随后恢复 250ms 稳态
const FAST_PROBE_EVERY: Duration = Duration::from_millis(25);
const FAST_PROBE_TICKS: u8 = 10;
/// 直连掉回中转后，若连续这么久零回声且零直连入包（如对端切网 Wi-Fi↔5G / NAT 重映射），
/// 主动关闭僵死直连并立即重开新一轮 P2P 协商（同时保留足够宽限避免 iOS/Android 短暂切后台 15s 误拆直连）。
const DEAD_DIRECT_RECONNECT: Duration = Duration::from_secs(15);

/// 直连通着的时候：两条路上探测，按 [`Selector`] 换路，直到直连断了。`first`：控制端在它上面开的第一条流。
async fn serve(s: &mut Session, conn: Connection, first: RecvStream, kind: PathKind) -> ServeExit {
    let mut tasks = JoinSet::new();
    tasks.spawn(accept_direct(
        conn.clone(),
        s.session_id,
        s.feed.clone(),
        Some(first),
    ));
    match open_lane(&conn, s.session_id, SessionLane::Control).await {
        Ok(send) => {
            tasks.spawn(s.paths.attach(conn.clone(), send, kind));
        }
        Err(e) => {
            warn!(
                session_id = s.session_id,
                "can't open the direct lanes: {e:#}"
            );
            conn.close(0u32.into(), b"lanes");
            return ServeExit::Failed;
        }
    }
    let mut sel = Selector::with_direct_kind(kind);
    // 往这条直连上写画面失败了（之前报告的都是别的直连的）
    let mut broken = s.paths.broken();
    let mut fast_ticks = 0u8;
    let mut direct_dead_since: Option<Instant> = None;
    let mut exit_reason = ServeExit::RetryLater;
    let tick = tokio::time::sleep(Duration::ZERO);
    tokio::pin!(tick);
    loop {
        let switch = tokio::select! {
            _ = &mut tick => {
                // 两条路上各发一个探测，控制端从同一条路弹回来
                let probe = HostDatagram::Probe { t: now_us() };
                s.datagrams.send_on(Via::Relay, &probe);
                s.datagrams.send_on(Via::Direct, &probe);
                if let (Some(d_rtt), Some(r_rtt), Some(bd), Some(br)) = (
                    sel.latest_rtt(Via::Direct),
                    sel.latest_rtt(Via::Relay),
                    sel.rtt(Via::Direct),
                    sel.rtt(Via::Relay),
                ) {
                    let direct_degraded = d_rtt > bd * 1.5 + 25.0;
                    let relay_degraded = r_rtt > br * 1.5 + 25.0;
                    s.paths.record_path_health(direct_degraded, relay_degraded);
                }
                let next_step = if sel.rtt(Via::Direct).is_none() && fast_ticks < FAST_PROBE_TICKS {
                    fast_ticks = fast_ticks.saturating_add(1);
                    FAST_PROBE_EVERY
                } else {
                    PROBE_EVERY
                };
                let now = Instant::now();
                let recent_direct_rx = s.paths.direct_rx_age().is_some_and(|age| {
                    if let Some(at) = now.checked_sub(age) {
                        sel.touch(Via::Direct, at);
                    }
                    age < Duration::from_secs(5)
                });
                tick.as_mut().reset(now + next_step);
                let sw = sel.decide(now);
                if sel.media() == Via::Direct || recent_direct_rx {
                    direct_dead_since = None;
                } else if let Some(since) = direct_dead_since {
                    if now.saturating_duration_since(since) >= DEAD_DIRECT_RECONNECT {
                        info!(
                            session_id = s.session_id,
                            dead_secs = DEAD_DIRECT_RECONNECT.as_secs(),
                            "direct path stayed unreachable after fallback; renegotiating P2P"
                        );
                        break;
                    }
                } else if sw.is_some_and(|w| w.to == Via::Relay && w.lost) {
                    direct_dead_since = Some(now);
                }
                sw
            }
            e = s.echoes.recv() => {
                let Some((via, t)) = e else { break };
                let rtt = now_us().saturating_sub(t) as f64 / 1000.0;
                let now = Instant::now();
                if via == Via::Direct {
                    direct_dead_since = None;
                }
                sel.sample(via, rtt, now);
                // 凑够直连第 3 个样本（或局域网首探 <=15ms）的瞬间立即判定切换，省去等待下一次 tick 的 50–250ms
                if sel.media() == Via::Relay
                    && (sel.rtt(Via::Direct).is_some() || sel.can_fast_switch_lan())
                {
                    sel.decide(now)
                } else {
                    None
                }
            }
            ans = s.answers.recv() => {
                match ans {
                    Some(a) if a.round == super::RETRY_DIRECT_ROUND && sel.media() == Via::Relay => {
                        info!(session_id = s.session_id, "controller requested fresh P2P path while fallen back to relay");
                        exit_reason = ServeExit::RetryNow;
                        break;
                    }
                    Some(_) => None,
                    None => break,
                }
            }
            r = broken.changed() => {
                if r.is_err() {
                    break;
                }
                let now = Instant::now();
                direct_dead_since.get_or_insert(now);
                Some(sel.broken(now))
            }
            e = conn.closed() => {
                info!(session_id = s.session_id, "direct path closed: {e}");
                break;
            }
        };
        if let Some(sw) = switch {
            info!(
                session_id = s.session_id,
                to = ?sw.to,
                lost = sw.lost,
                relay_ms = ?sel.rtt(Via::Relay),
                direct_ms = ?sel.rtt(Via::Direct),
                "video and audio switch paths"
            );
            apply(s, sw, sel.rtt(sw.to));
            // 切出已经失联的局域网时立即重新交换公网候选，避免等待旧网卡恢复。
            if sw.lost && kind == PathKind::Lan {
                exit_reason = ServeExit::RetryNow;
                break;
            }
        }
    }
    if sel.media() == Via::Direct {
        apply(
            s,
            Switch {
                to: Via::Relay,
                lost: true,
            },
            sel.rtt(Via::Relay),
        );
    }
    s.paths.detach();
    conn.close(0u32.into(), b"closed");
    exit_reason
}

/// 换路：
/// * 立即切换单一发送路径（控制通道与音频本来就一直双发不断，视频依赖 `Merge` 跨路有序拼接，消除 300ms 2x 带宽双发冲击）；
/// * 直连异常断开（`sw.lost`）立即切回中转并触发关键帧兜底；
/// * 同时把新路径已测得的基准 RTT 注入 `Acks`，避免在途窗口瞬时震荡。
fn apply(s: &Session, sw: Switch, target_rtt_ms: Option<f64>) {
    s.paths.set_media(sw.to);
    if let Some(acks) = s.acks.get() {
        acks.path_changed_to(sw.to, sw.lost, target_rtt_ms);
    }
    if sw.lost
        && let Some(tx) = s.keyframe.upgrade()
    {
        let _ = tx.try_send(Request::Keyframe(None));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::quic_pair;

    /// 控制端从两个地址都连上了：先到这边的那条它没选（还没来得及关），它在后到的那条上开了控制通道。
    /// 这边要用后那条，而不是先连上的那条（那样两边用的不是同一条，直连通了却用不上）
    #[tokio::test]
    async fn the_host_uses_the_connection_the_controller_chose() {
        let (_ignored, first) = quic_pair().await;
        let (picked, second) = quic_pair().await;
        let want = second.stable_id();
        let (tx, mut arrived) = mpsc::channel(1);
        tokio::spawn(async move {
            tx.send(first).await.unwrap();
            tx.send(second).await.unwrap();
        });
        let controller = async {
            tokio::time::sleep(Duration::from_millis(50)).await;
            let mut lane = picked.open_uni().await.unwrap();
            lane.write_all(b"lane").await.unwrap();
            lane
        };
        let (got, _lane) = tokio::join!(
            tokio::time::timeout(Duration::from_secs(5), chosen(&mut arrived)),
            controller
        );
        let (conn, mut stream) = got.unwrap().unwrap();
        assert_eq!(conn.stable_id(), want);
        let mut b = [0u8; 4];
        stream.read_exact(&mut b).await.unwrap();
        assert_eq!(&b, b"lane");
    }

    /// 一条连接也没来、也不会再来了：不等
    #[tokio::test]
    async fn no_connection_no_choice() {
        let (tx, mut arrived) = mpsc::channel::<Connection>(1);
        drop(tx);
        assert!(chosen(&mut arrived).await.is_none());
    }

    /// 中转退避期间收到控制端 `RETRY_DIRECT_ROUND` 唤醒信号立即醒来并清零失败计数
    #[tokio::test]
    async fn retry_direct_nudge_wakes_backoff_immediately() {
        let (tx, mut rx) = mpsc::channel(4);
        let mut failures = 4usize;
        let started = StdInstant::now();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(30)).await;
            let _ = tx
                .send(DirectOffer {
                    round: super::super::RETRY_DIRECT_ROUND,
                    addrs: Vec::new(),
                    cert: [0; 32],
                })
                .await;
        });
        let alive = sleep_or_retry_nudge(&mut rx, Duration::from_secs(30), &mut failures, 1).await;
        assert!(alive);
        assert_eq!(failures, 0);
        assert!(started.elapsed() < Duration::from_secs(2));
    }
}
