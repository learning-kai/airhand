//! 边缘中转持久连接池（M2/M3）与多协调器主备故障转移（M4）。
//!
//! * [`RelayPool`]：按 `relay_id` 复用持久化 QUIC 连接（支持多会话复用与热迁移预热），
//!   每条连接严格固定节点证书指纹（`RelayDescriptor::cert_fp`），并封装
//!   [`RelayPool::present_ticket`] 一键完成无状态 Ed25519 票据出示与 `TicketAccepted` 确认；
//! * [`CoordinatorPool`]：多协调器（`signal` 节点）Happy Eyeballs 并发竞速与自动故障转移，
//!   当主协调器宕机时无缝切到备协调器，**完全不影响正在边缘中转上流转的活跃音视频会话**。

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use airhand_proto::framing;
use airhand_proto::relay_fabric::{RelayDescriptor, RelayTicket};
use airhand_proto::signal::{ClientHello, ClientMsg, ServerHello, ServerMsg};
use airhand_proto::{ALPN, MAX_SIGNAL_MSG, RELAY_EDGE_ALPN, SIGNAL_VERSION};
use quinn::{Connection, Endpoint};
use tokio::task::JoinSet;
use tracing::{debug, info, warn};

use crate::direct::Punch;
use crate::net::{self, LinkConfig, Signal};
use crate::problem::Problem;
use crate::udp::PhysicalRoutes;
use crate::wire::{read_frame, read_msg};

/// 边缘连接池中单节点的持久化连接句柄
#[derive(Clone)]
pub struct PooledEdge {
    pub relay_id: u16,
    pub cert_fp: [u8; 32],
    pub endpoint: Endpoint,
    pub punch: Punch,
    pub conn: Connection,
    last_used: Instant,
}

impl PooledEdge {
    pub fn is_alive(&self) -> bool {
        self.conn.close_reason().is_none()
    }
}

/// 票据校验通过后的边缘中转会话连接（可直接送入 `Paths::begin_relay_migration`）
pub struct EdgeSession {
    pub relay_id: u16,
    pub session_id: u64,
    pub relay_epoch: u32,
    pub conn: Connection,
    pub endpoint: Endpoint,
    pub punch: Punch,
    /// 保持边缘中转信令双向流存活，防止服务端提前判定客户端离线并销毁边缘会话
    _signal_send: quinn::SendStream,
}

/// 边缘中转 QUIC 持久连接池（按 `relay_id` 多路复用，支持热迁移预热与空闲回收）
#[derive(Clone, Default)]
pub struct RelayPool {
    inner: Arc<Mutex<HashMap<u16, PooledEdge>>>,
    routes: Option<PhysicalRoutes>,
}

impl RelayPool {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_physical_routes(mut self, routes: Option<PhysicalRoutes>) -> Self {
        self.routes = routes;
        self
    }

    /// 复用已有活跃边缘连接，或按节点证书指纹建立新的 QUIC 连接
    pub async fn get_or_connect(
        &self,
        desc: &RelayDescriptor,
    ) -> std::result::Result<PooledEdge, Problem> {
        {
            let mut map = self.inner.lock().unwrap();
            if let Some(entry) = map.get_mut(&desc.id) {
                if entry.is_alive() && entry.cert_fp == desc.cert_fp {
                    entry.last_used = Instant::now();
                    return Ok(entry.clone());
                }
                map.remove(&desc.id);
            }
        }

        let alpns = vec![RELAY_EDGE_ALPN.to_vec(), ALPN.to_vec()];
        let (endpoint, punch, conn) =
            net::connect_pinned_edge(&desc.addrs, desc.cert_fp, alpns, self.routes).await?;

        let pooled = PooledEdge {
            relay_id: desc.id,
            cert_fp: desc.cert_fp,
            endpoint,
            punch,
            conn,
            last_used: Instant::now(),
        };
        self.inner.lock().unwrap().insert(desc.id, pooled.clone());
        info!(relay_id = desc.id, region = %desc.region, "connected to edge relay");
        Ok(pooled)
    }

    /// 向目标边缘中转出示 Ed25519 签名票据，等待 `ServerMsg::TicketAccepted` 后返回就绪会话连接。
    /// 若池中复用连接已半开/失效，自动重建一次连接重试。
    pub async fn present_ticket(
        &self,
        desc: &RelayDescriptor,
        ticket: RelayTicket,
        name: &str,
        os: &str,
    ) -> std::result::Result<EdgeSession, Problem> {
        let mut last_err: Option<Problem> = None;
        for attempt in 0..2 {
            let edge = self.get_or_connect(desc).await?;
            match send_ticket_handshake(&edge.conn, &ticket, name, os).await {
                Ok((session_id, relay_epoch, signal_send)) => {
                    return Ok(EdgeSession {
                        relay_id: desc.id,
                        session_id,
                        relay_epoch,
                        conn: edge.conn,
                        endpoint: edge.endpoint,
                        punch: edge.punch,
                        _signal_send: signal_send,
                    });
                }
                Err(e) => {
                    debug!(
                        relay_id = desc.id,
                        attempt,
                        "edge ticket presentation failed: {e:?}"
                    );
                    self.remove(desc.id);
                    last_err = Some(e);
                    if attempt == 0 && !matches!(last_err, Some(Problem::CertMismatch)) {
                        continue;
                    }
                    break;
                }
            }
        }
        Err(last_err.unwrap_or_else(|| Problem::ServerUnreachable {
            detail: "failed to present relay ticket".into(),
        }))
    }

    /// 主动移除指定边缘节点连接（例如收到 draining / 节点故障时）
    pub fn remove(&self, relay_id: u16) -> Option<PooledEdge> {
        self.inner.lock().unwrap().remove(&relay_id)
    }

    /// 清理超过 `max_idle` 未使用或已断开的边缘连接
    pub fn evict_idle(&self, max_idle: Duration) -> usize {
        let now = Instant::now();
        let mut map = self.inner.lock().unwrap();
        let before = map.len();
        map.retain(|_, e| e.is_alive() && now.saturating_duration_since(e.last_used) < max_idle);
        before - map.len()
    }

    /// 当前池中活跃边缘连接数
    pub fn len(&self) -> usize {
        self.inner
            .lock()
            .unwrap()
            .values()
            .filter(|e| e.is_alive())
            .count()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

async fn send_ticket_handshake(
    conn: &Connection,
    ticket: &RelayTicket,
    name: &str,
    os: &str,
) -> std::result::Result<(u64, u32, quinn::SendStream), Problem> {
    let (mut send, mut recv) = conn.open_bi().await.map_err(|e| Problem::ServerUnreachable {
        detail: format!("can't open ticket stream on edge relay: {e}"),
    })?;
    let hello = ClientHello::new(ticket.payload.role, name.to_string(), os.to_string());
    let mut out = framing::encode(&hello);
    framing::append_msg(
        &mut out,
        &ClientMsg::PresentRelayTicket {
            ticket: ticket.clone(),
        },
    );
    send.write_all(&out)
        .await
        .map_err(|e| Problem::ServerUnreachable {
            detail: format!("failed writing ticket handshake: {e}"),
        })?;

    let mut buf = Vec::new();
    let got_hello = tokio::time::timeout(
        Duration::from_secs(5),
        read_frame(&mut recv, MAX_SIGNAL_MSG, &mut buf),
    )
    .await
    .map_err(|_| Problem::ServerUnreachable {
        detail: "edge relay hello timed out".into(),
    })?
    .map_err(|e| Problem::ServerUnreachable {
        detail: format!("edge relay hello failed: {e}"),
    })?;
    if !got_hello {
        return Err(Problem::ServerUnreachable {
            detail: "edge relay closed stream before ServerHello".into(),
        });
    }
    let sh: ServerHello = framing::decode_known(&buf).map_err(|e| Problem::ServerUnreachable {
        detail: format!("invalid ServerHello from edge relay: {e}"),
    })?;
    if sh.version != SIGNAL_VERSION {
        return Err(Problem::Incompatible {
            server: sh.version,
            client: SIGNAL_VERSION,
        });
    }

    let msg: Option<ServerMsg> = tokio::time::timeout(
        Duration::from_secs(5),
        read_msg(&mut recv, MAX_SIGNAL_MSG, &mut buf),
    )
    .await
    .map_err(|_| Problem::ServerUnreachable {
        detail: "edge relay TicketAccepted timed out".into(),
    })?
    .map_err(|e| Problem::ServerUnreachable {
        detail: format!("edge relay ticket response failed: {e}"),
    })?;

    match msg {
        Some(ServerMsg::TicketAccepted {
            session_id,
            relay_epoch,
            ..
        }) => Ok((session_id, relay_epoch, send)),
        other => Err(Problem::ServerUnreachable {
            detail: format!("unexpected edge relay ticket response: {other:?}"),
        }),
    }
}

/// 多协调器（`signal` 节点）Active-Active Happy Eyeballs 连接池（M4）。
///
/// 协调器只负责信令、控制码目录与路由决策，不承载媒体数据面；
/// 任意单协调器故障时，客户端按 300ms 阶梯并发切换到健康协调器，正在边缘中转上运行的会话零中断。
#[derive(Clone)]
pub struct CoordinatorPool {
    coordinators: Arc<Vec<LinkConfig>>,
    preferred: Arc<AtomicUsize>,
    stagger: Duration,
}

impl CoordinatorPool {
    pub fn new(coordinators: Vec<LinkConfig>) -> Self {
        Self {
            coordinators: Arc::new(coordinators),
            preferred: Arc::new(AtomicUsize::new(0)),
            stagger: Duration::from_millis(300),
        }
    }

    pub fn with_stagger(mut self, stagger: Duration) -> Self {
        self.stagger = stagger;
        self
    }

    pub fn with_shared_preferred(mut self, preferred: Arc<AtomicUsize>) -> Self {
        self.preferred = preferred;
        self
    }

    pub fn len(&self) -> usize {
        self.coordinators.len()
    }

    pub fn is_empty(&self) -> bool {
        self.coordinators.is_empty()
    }

    pub fn preferred_index(&self) -> usize {
        self.preferred.load(Ordering::Relaxed)
    }

    /// 按上次健康节点优先、其余节点 300ms 阶梯并发的 Happy Eyeballs 策略连入任一健康协调器。
    /// 返回 `(胜出的协调器下标, Signal)`。
    pub async fn connect_any(
        &self,
        role: airhand_proto::Role,
        first: Option<ClientMsg>,
    ) -> std::result::Result<(usize, Signal), Problem> {
        let n = self.coordinators.len();
        if n == 0 {
            return Err(Problem::ServerUnreachable {
                detail: "coordinator pool is empty".into(),
            });
        }
        let start = self.preferred.load(Ordering::Relaxed) % n;
        let order: Vec<usize> = (0..n).map(|offset| (start + offset) % n).collect();
        let mut next = order.into_iter().peekable();
        let mut tasks: JoinSet<(usize, std::result::Result<Signal, Problem>)> = JoinSet::new();

        let spawn_coord = |tasks: &mut JoinSet<(usize, std::result::Result<Signal, Problem>)>,
                           idx: usize,
                           cfg: LinkConfig,
                           first: Option<ClientMsg>| {
            tasks.spawn(async move {
                let res = net::connect_signal(&cfg, role, first.as_ref()).await;
                (idx, res)
            });
        };

        if let Some(first_idx) = next.next() {
            spawn_coord(
                &mut tasks,
                first_idx,
                self.coordinators[first_idx].clone(),
                first.clone(),
            );
        }

        let mut last_err: Option<Problem>;
        loop {
            let stagger = tokio::time::sleep(self.stagger);
            tokio::select! {
                Some(done) = tasks.join_next() => match done {
                    Ok((idx, Ok(signal))) => {
                        self.preferred.store(idx, Ordering::Relaxed);
                        info!(coordinator_idx = idx, server = %self.coordinators[idx].server, "connected to coordinator");
                        return Ok((idx, signal));
                    }
                    Ok((idx, Err(err))) => {
                        warn!(coordinator_idx = idx, server = %self.coordinators[idx].server, "coordinator attempt failed: {err:?}");
                        last_err = Some(err);
                        if let Some(next_idx) = next.next() {
                            spawn_coord(&mut tasks, next_idx, self.coordinators[next_idx].clone(), first.clone());
                        } else if tasks.is_empty() {
                            return Err(last_err.unwrap());
                        }
                    }
                    Err(e) => {
                        last_err = Some(Problem::ServerUnreachable {
                            detail: format!("coordinator task failed: {e}"),
                        });
                        if tasks.is_empty() && next.peek().is_none() {
                            return Err(last_err.unwrap());
                        }
                    }
                },
                _ = stagger, if next.peek().is_some() => {
                    if let Some(next_idx) = next.next() {
                        spawn_coord(&mut tasks, next_idx, self.coordinators[next_idx].clone(), first.clone());
                    }
                }
            }
        }
    }
}

/// 热迁移重叠双发时长（Make-Before-Break 窗口）
const MBB_OVERLAP: Duration = Duration::from_millis(300);
/// 多节点探测常规周期
const PERIODIC_PROBE_INTERVAL: Duration = Duration::from_secs(25);

#[derive(Clone)]
struct PendingSwitch {
    session_id: u64,
    relay_epoch: u32,
    ticket: RelayTicket,
    target: RelayDescriptor,
    route: airhand_proto::relay_fabric::RelayRoute,
}

#[derive(Default)]
struct FabricClientState {
    generation: u64,
    relays: Vec<RelayDescriptor>,
    sessions: HashMap<u64, crate::paths::Paths>,
    pending_switches: HashMap<u64, PendingSwitch>,
    active_edges: HashMap<u64, EdgeSession>,
    migration_ctrl: HashMap<u64, crate::paths::RelayMigrationController>,
}

/// 会话在 [`FabricClient`] 中的生命周期守卫，丢弃时自动注销会话并释放对应边缘中转会话句柄。
pub struct FabricSessionGuard {
    fabric: Arc<FabricClient>,
    session_id: u64,
}

impl Drop for FabricSessionGuard {
    fn drop(&mut self) {
        let mut st = self.fabric.state.lock().unwrap();
        st.sessions.remove(&self.session_id);
        st.pending_switches.remove(&self.session_id);
        st.active_edges.remove(&self.session_id);
        st.migration_ctrl.remove(&self.session_id);
    }
}

/// Host 与 Controller 共用的 Global Relay Fabric 实时运行调度器：
/// * 建连即发送空 `ReportProbeVector` 宣告支持 Fabric 并拉取全网 `RelayDirectory`；
/// * 收到目录后并发执行 16B UDP 物理层探活并周期上报 `ProbeVector`（含自动迟滞触发 `RequestRelayMigrate`）；
/// * 收到 `ServerMsg::RelaySwitch` 时自动通过 [`RelayPool`] 持 Ed25519 票据建连目标边缘中转、
///   挂载到会话 [`crate::lanes::Router`]，并执行 300ms Make-Before-Break 双发重叠 + 原子提交切换。
pub struct FabricClient {
    router: Arc<crate::lanes::Router>,
    pool: RelayPool,
    signal_tx: tokio::sync::mpsc::Sender<ClientMsg>,
    name: String,
    os: String,
    prober: crate::relay_probe::RelayProber,
    dir_wake: Arc<tokio::sync::Notify>,
    state: Mutex<FabricClientState>,
}

impl FabricClient {
    /// 启动实时 Fabric 调度器（返回句柄与后台探测任务，连接断开丢弃任务时自动停止）。
    pub fn start(
        router: Arc<crate::lanes::Router>,
        signal_tx: tokio::sync::mpsc::Sender<ClientMsg>,
        name: String,
        os: String,
        routes: Option<PhysicalRoutes>,
        enabled: bool,
    ) -> (Arc<Self>, crate::tasks::OwnedTask<()>) {
        let client = Arc::new(Self {
            router,
            pool: RelayPool::new().with_physical_routes(routes),
            signal_tx,
            name,
            os,
            prober: crate::relay_probe::RelayProber::new(
                crate::relay_probe::ProbeConfig::default(),
            )
            .with_physical_routes(routes),
            dir_wake: Arc::new(tokio::sync::Notify::new()),
            state: Mutex::default(),
        });
        // 仅当服务端在 ServerHello 中宣告支持 relay_fabric 时，才发送空向量拉取目录（零破坏兼容旧服务端与测试桩）
        if enabled {
            let _ = client.signal_tx.try_send(ClientMsg::ReportProbeVector {
                vector: airhand_proto::relay_fabric::ProbeVector::default(),
            });
        }
        let runner = client.clone();
        let task = crate::tasks::OwnedTask(tokio::spawn(async move {
            runner.probe_loop().await;
        }));
        (client, task)
    }

    /// 收到协调器下发的 `ServerMsg::RelayDirectory` 时更新候选池并立即触发一轮并发探活
    pub fn on_directory(&self, generation: u64, relays: Vec<RelayDescriptor>) {
        let should_wake = {
            let mut st = self.state.lock().unwrap();
            if generation < st.generation && !st.relays.is_empty() {
                return;
            }
            st.generation = generation;
            st.relays = relays;
            !st.relays.is_empty()
        };
        if should_wake {
            self.dir_wake.notify_one();
        }
    }

    /// 登记一个已建立的会话 [`crate::paths::Paths`]；若 `RelaySwitch` 先于 Noise 握手到达则立即执行热迁。
    pub fn register_session(
        self: &Arc<Self>,
        session_id: u64,
        paths: crate::paths::Paths,
    ) -> FabricSessionGuard {
        let pending = {
            let mut st = self.state.lock().unwrap();
            st.sessions.insert(session_id, paths.clone());
            st.pending_switches.remove(&session_id)
        };
        if let Some(sw) = pending {
            self.spawn_migration(sw, paths);
        }
        FabricSessionGuard {
            fabric: self.clone(),
            session_id,
        }
    }

    /// 收到协调器下发的 `ServerMsg::RelaySwitch`：若会话已登记则立刻发起 Make-Before-Break 热迁，否则暂存待握手完成后触发。
    pub fn on_relay_switch(
        self: &Arc<Self>,
        session_id: u64,
        relay_epoch: u32,
        ticket: RelayTicket,
        target: RelayDescriptor,
        route: airhand_proto::relay_fabric::RelayRoute,
    ) {
        let sw = PendingSwitch {
            session_id,
            relay_epoch,
            ticket,
            target,
            route,
        };
        let ready_paths = {
            let mut st = self.state.lock().unwrap();
            if let Some(paths) = st.sessions.get(&session_id).cloned() {
                if relay_epoch <= paths.relay_epoch() {
                    return;
                }
                Some(paths)
            } else {
                let keep = st
                    .pending_switches
                    .get(&session_id)
                    .is_none_or(|prev| relay_epoch > prev.relay_epoch);
                if keep {
                    st.pending_switches.insert(session_id, sw.clone());
                }
                None
            }
        };
        if let Some(paths) = ready_paths {
            self.spawn_migration(sw, paths);
        }
    }

    fn spawn_migration(self: &Arc<Self>, sw: PendingSwitch, paths: crate::paths::Paths) {
        let me = self.clone();
        tokio::spawn(async move {
            me.execute_migration(sw, paths).await;
        });
    }

    async fn execute_migration(self: Arc<Self>, sw: PendingSwitch, paths: crate::paths::Paths) {
        if paths.is_direct_only() || sw.relay_epoch <= paths.relay_epoch() {
            return;
        }
        let edge = match self
            .pool
            .present_ticket(&sw.target, sw.ticket, &self.name, &self.os)
            .await
        {
            Ok(edge) => edge,
            Err(err) => {
                warn!(
                    session_id = sw.session_id,
                    relay_id = sw.target.id,
                    relay_epoch = sw.relay_epoch,
                    ?err,
                    "edge relay ticket presentation failed; keeping active relay untouched"
                );
                return;
            }
        };

        // 先挂载接收路由器，再向新边缘打开控制与大块通道，确保对端经新边缘发来的任何流/数据报零丢失
        self.router.attach(&edge.conn);

        let control = match crate::lanes::open_lane(
            &edge.conn,
            sw.session_id,
            airhand_proto::SessionLane::Control,
        )
        .await
        {
            Ok(s) => s,
            Err(err) => {
                warn!(
                    session_id = sw.session_id,
                    relay_id = sw.target.id,
                    "failed to open migrated control lane: {err:#}"
                );
                return;
            }
        };
        let bulk = match crate::lanes::open_lane(
            &edge.conn,
            sw.session_id,
            airhand_proto::SessionLane::Bulk,
        )
        .await
        {
            Ok(s) => s,
            Err(err) => {
                warn!(
                    session_id = sw.session_id,
                    relay_id = sw.target.id,
                    "failed to open migrated bulk lane: {err:#}"
                );
                return;
            }
        };

        let Some((ctl_task, bulk_task)) = paths.begin_relay_migration_with_bulk(
            edge.conn.clone(),
            sw.target.id,
            sw.relay_epoch,
            control,
            bulk,
            MBB_OVERLAP,
        ) else {
            return;
        };
        tokio::spawn(ctl_task);
        tokio::spawn(bulk_task);

        // Make-Before-Break 重叠期：新旧中转双发去重，平滑收敛后原子提交
        tokio::time::sleep(MBB_OVERLAP).await;

        if paths.commit_relay_migration(sw.relay_epoch).is_some() {
            let mut st = self.state.lock().unwrap();
            if st.sessions.contains_key(&sw.session_id) {
                st.active_edges.insert(sw.session_id, edge);
            }
            info!(
                session_id = sw.session_id,
                relay_id = sw.target.id,
                region = %sw.target.region,
                relay_epoch = sw.relay_epoch,
                route = ?sw.route,
                "committed Make-Before-Break edge relay migration"
            );
        }
    }

    async fn probe_loop(self: Arc<Self>) {
        let mut breaker = crate::relay_probe::CircuitBreaker::new();
        let mut tick = tokio::time::interval(PERIODIC_PROBE_INTERVAL);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        // 首次等到目录到达后再探测，避免空转
        self.dir_wake.notified().await;
        loop {
            let relays = self.state.lock().unwrap().relays.clone();
            if !relays.is_empty() {
                let (vector, _results) = self.prober.probe_many(&relays, &mut breaker).await;
                if !vector.samples.is_empty() {
                    debug!(
                        samples = vector.samples.len(),
                        "reporting relay probe vector to coordinator"
                    );
                    if self
                        .signal_tx
                        .send(ClientMsg::ReportProbeVector {
                            vector: vector.clone(),
                        })
                        .await
                        .is_err()
                    {
                        return;
                    }
                    self.evaluate_active_migrations(&relays, &vector).await;
                }
            }
            tokio::select! {
                _ = self.dir_wake.notified() => {}
                _ = tick.tick() => {}
            }
        }
    }

    async fn evaluate_active_migrations(
        &self,
        relays: &[RelayDescriptor],
        vector: &airhand_proto::relay_fabric::ProbeVector,
    ) {
        use airhand_proto::relay_fabric::{
            ProbeSample, RelayRoute, ScoredRoute, load_penalty_ms, proto_penalty_ms,
        };

        if relays.len() < 2 || vector.samples.is_empty() {
            return;
        }
        let score_leg = |sample: &ProbeSample, load_x100: u16| -> (f64, f64) {
            let rtt = f64::from(sample.rtt_ms_x10) / 10.0;
            let jit = f64::from(sample.jitter_ms_x10) / 10.0;
            let loss = f64::from(sample.loss_pct_x100) / 100.0;
            let load = load_penalty_ms(load_x100, false).unwrap_or(500.0);
            let score = rtt + 2.0 * jit + 400.0 * (loss / 100.0) + load + proto_penalty_ms(sample.proto);
            (score, rtt)
        };

        let now = Instant::now();
        let mut requests = Vec::new();

        {
            let mut st = self.state.lock().unwrap();
            let sessions: Vec<(u64, u16, u32)> = st
                .sessions
                .iter()
                .filter(|(_, p)| !p.is_direct_only())
                .map(|(&sid, p)| (sid, p.active_relay_id(), p.relay_epoch()))
                .collect();

            // 找出本端视角的最优单跳节点
            let best_local = relays
                .iter()
                .filter(|r| !r.draining)
                .filter_map(|r| {
                    let s = vector.samples.iter().find(|s| s.relay_id == r.id)?;
                    if s.draining {
                        return None;
                    }
                    let (score, rtt) = score_leg(s, r.load_pct_x100.max(s.load_pct_x100));
                    Some((r.id, score, rtt))
                })
                .min_by(|a, b| a.1.total_cmp(&b.1));

            let Some((best_id, best_score, best_rtt)) = best_local else {
                return;
            };

            for (sid, cur_id, cur_epoch) in sessions {
                if cur_id == 0 {
                    continue;
                }
                let cur_desc = relays.iter().find(|r| r.id == cur_id);
                let cur_sample = vector.samples.iter().find(|s| s.relay_id == cur_id);
                let cur_draining = cur_desc.is_some_and(|r| r.draining)
                    || cur_sample.is_some_and(|s| s.draining);
                let cur_dead = cur_sample.is_none();
                let cur_loss = cur_sample.map_or(100.0, |s| s.loss_pct_x100 as f64 / 100.0);
                let (cur_score, cur_rtt) = cur_sample.map_or((10_000.0, 10_000.0), |s| {
                    let load = cur_desc
                        .map_or(s.load_pct_x100, |r| r.load_pct_x100.max(s.load_pct_x100));
                    score_leg(s, load)
                });
                let ctrl = st.migration_ctrl.entry(sid).or_default();
                if let Some(reason) = ctrl.evaluate(
                    ScoredRoute {
                        route: RelayRoute::SingleHop { relay_id: cur_id },
                        score_ms: cur_score,
                        estimated_rtt_ms: cur_rtt,
                        headroom_mbps: 100.0,
                    },
                    ScoredRoute {
                        route: RelayRoute::SingleHop { relay_id: best_id },
                        score_ms: best_score,
                        estimated_rtt_ms: best_rtt,
                        headroom_mbps: 100.0,
                    },
                    cur_draining,
                    cur_loss,
                    cur_dead,
                    now,
                ) {
                    requests.push(ClientMsg::RequestRelayMigrate {
                        session_id: sid,
                        current_epoch: cur_epoch,
                        current_relay_id: cur_id,
                        reason,
                        vector: vector.clone(),
                    });
                }
            }
        }

        for req in requests {
            let _ = self.signal_tx.send(req).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use airhand_proto::Role;
    use airhand_proto::relay_fabric::RelayTicketPayload;
    use quinn::crypto::rustls::QuicServerConfig;
    use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
    use sha2::{Digest, Sha256};

    fn make_mock_server_endpoint(alpns: Vec<Vec<u8>>) -> (Endpoint, [u8; 32], std::net::SocketAddr) {
        let generated = rcgen::generate_simple_self_signed(vec!["airhand".into(), "localhost".into()])
            .unwrap();
        let der = CertificateDer::from(generated.cert.der().to_vec());
        let fp: [u8; 32] = Sha256::digest(der.as_ref()).into();
        let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(
            generated.signing_key.serialize_der(),
        ));
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let mut tls = rustls::ServerConfig::builder_with_provider(provider)
            .with_protocol_versions(&[&rustls::version::TLS13])
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![der], key)
            .unwrap();
        tls.alpn_protocols = alpns;
        let mut cfg =
            quinn::ServerConfig::with_crypto(Arc::new(QuicServerConfig::try_from(tls).unwrap()));
        let mut transport = crate::net::transport_config();
        transport.max_concurrent_bidi_streams(quinn::VarInt::from_u32(16));
        cfg.transport_config(Arc::new(transport));
        let ep = Endpoint::server(cfg, "127.0.0.1:0".parse().unwrap()).unwrap();
        let addr = ep.local_addr().unwrap();
        (ep, fp, addr)
    }

    #[tokio::test]
    async fn relay_pool_reuses_connection_enforces_pin_and_presents_ticket() {
        let (ep, fp, addr) = make_mock_server_endpoint(vec![RELAY_EDGE_ALPN.to_vec(), ALPN.to_vec()]);
        let server_task = tokio::spawn(async move {
            while let Some(inc) = ep.accept().await {
                tokio::spawn(async move {
                    let Ok(conn) = inc.await else { return };
                    while let Ok((mut send, mut recv)) = conn.accept_bi().await {
                        let mut buf = Vec::new();
                        let _ = read_frame(&mut recv, MAX_SIGNAL_MSG, &mut buf).await;
                        let msg: Option<ClientMsg> =
                            read_msg(&mut recv, MAX_SIGNAL_MSG, &mut buf).await.unwrap();
                        let mut out = framing::encode(&ServerHello::new(None));
                        if let Some(ClientMsg::PresentRelayTicket { ticket }) = msg {
                            framing::append_msg(
                                &mut out,
                                &ServerMsg::TicketAccepted {
                                    session_id: ticket.payload.session_id,
                                    relay_epoch: ticket.payload.relay_epoch,
                                    peer_ready: true,
                                },
                            );
                        }
                        let _ = send.write_all(&out).await;
                        let _ = send.finish();
                    }
                });
            }
        });

        let pool = RelayPool::new();
        let good_desc = RelayDescriptor {
            id: 11,
            name: "local-edge".into(),
            region: "local-edge".into(),
            addrs: vec![addr.to_string()],
            cert_fp: fp,
            bandwidth_cap_mbps: 1000,
            load_pct_x100: 0,
            draining: false,
            supports_tcp443: false,
            supports_backbone: true,
        };

        // 1. 严格指纹校验：错误指纹必须被拒绝并返回 CertMismatch
        let mut bad_desc = good_desc.clone();
        bad_desc.id = 12;
        bad_desc.cert_fp = [0x99u8; 32];
        let err = pool.get_or_connect(&bad_desc).await.err().unwrap();
        assert_eq!(err, Problem::CertMismatch);

        // 2. 正确指纹：首次建立连接，第二次复用同一 stable_id
        let e1 = pool.get_or_connect(&good_desc).await.unwrap();
        let e2 = pool.get_or_connect(&good_desc).await.unwrap();
        assert_eq!(e1.conn.stable_id(), e2.conn.stable_id());
        assert_eq!(pool.len(), 1);

        // 3. 出示无状态票据并收到 TicketAccepted
        let ticket = RelayTicket {
            payload: RelayTicketPayload {
                session_id: 9001,
                relay_epoch: 2,
                relay_id: 11,
                peer_relay_id: 11,
                role: Role::Controller,
                max_kbps: 50_000,
                expires_unix_s: 2_000_000_000,
            },
            sig: [7u8; 64],
        };
        let sess = pool
            .present_ticket(&good_desc, ticket, "test-ctrl", "linux")
            .await
            .unwrap();
        assert_eq!(sess.session_id, 9001);
        assert_eq!(sess.relay_epoch, 2);
        assert_eq!(sess.conn.stable_id(), e1.conn.stable_id());

        server_task.abort();
    }

    #[tokio::test]
    async fn coordinator_pool_failover_to_healthy_backup() {
        let (ep, fp, good_addr) = make_mock_server_endpoint(vec![ALPN.to_vec()]);
        let server_task = tokio::spawn(async move {
            if let Some(inc) = ep.accept().await {
                let conn = inc.await.unwrap();
                let (mut send, mut recv) = conn.accept_bi().await.unwrap();
                let mut buf = Vec::new();
                let _ = read_frame(&mut recv, MAX_SIGNAL_MSG, &mut buf).await;
                let out = framing::encode(&ServerHello::new(None));
                let _ = send.write_all(&out).await;
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
        });

        // 0 号协调器指向一个无监听黑洞 UDP 端口；1 号协调器健康
        let dead_sock = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let dead_addr = dead_sock.local_addr().unwrap();

        let fp_hex = net::format_fingerprint(&fp);
        let c0 = LinkConfig::new(dead_addr.to_string(), &fp_hex, "host", "linux").unwrap();
        let c1 = LinkConfig::new(good_addr.to_string(), &fp_hex, "host", "linux").unwrap();
        let pool = CoordinatorPool::new(vec![c0, c1]).with_stagger(Duration::from_millis(80));

        let (idx, _sig) = pool.connect_any(Role::Host, None).await.unwrap();
        assert_eq!(idx, 1, "should automatically fail over to healthy coordinator #1");
        assert_eq!(pool.preferred_index(), 1);

        server_task.abort();
        drop(dead_sock);
    }
}
