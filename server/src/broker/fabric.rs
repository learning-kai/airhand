//! Airhand Global Relay Fabric 服务端控制面与无状态边缘数据面核心逻辑（M1–M4）。
//!
//! * **锁安全**：本模块所有状态均放在独立的 `Broker::fabric: Mutex<FabricState>` 中，
//!   **永不与 `Ranked` 锁交叉嵌套、永不跨 `.await` 持锁**，确保零死锁。
//! * **三种运行模式**：
//!   - [`ServerMode::Hybrid`]（默认）：单机/兼容模式，同时承担控制面与边缘中转；
//!   - [`ServerMode::Signal`]：纯控制面协调器（控制码、探测向量汇聚、`RouteSolver` 联合求解、Ed25519 签票）；
//!   - [`ServerMode::Relay`]：纯无状态边缘中转（零 SQLite、仅需 Ed25519 公钥本地 40µs 验签、支持两跳骨干网转发）。

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use airhand_proto::relay_fabric::{
    BackboneEdge, BackboneStreamHeader, DEFAULT_TICKET_TTL_SECS, MigrateReason,
    PROBE_RESP_FLAG_BACKBONE, PROBE_RESP_FLAG_DRAINING, PROBE_RESP_FLAG_HEALTHY, ProbeVector,
    RelayDescriptor, RelayProbeResp, RelayRoute, RelayTicket, RouteSolver,
};
use airhand_proto::signal::ServerMsg;
use airhand_proto::{Role, SessionHeader, SessionLane, datagram};
use bytes::Bytes;
use quinn::{Connection, RecvStream, VarInt};
use rand::Rng;
use tokio::sync::watch;
use tracing::{debug, info, warn};

use super::{Broker, SignalTx};

/// 边缘中转会话配对记录的默认空闲/半配对存活时间
const EDGE_SESSION_TTL: Duration = Duration::from_secs(90);

/// 服务端节点运行模式
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ServerMode {
    /// 兼容默认：同时承担信令协调与边缘中转
    #[default]
    Hybrid,
    /// 纯控制面协调器（签发 Ed25519 票据并引导客户端前往最优边缘节点）
    Signal,
    /// 纯无状态边缘中转（无需 SQLite / Auth 回源，仅本地验证 Ed25519 票据）
    Relay,
}

impl ServerMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Hybrid => "hybrid",
            Self::Signal => "signal",
            Self::Relay => "relay",
        }
    }

    pub fn parse(raw: &str) -> anyhow::Result<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "" | "hybrid" => Ok(Self::Hybrid),
            "signal" | "coordinator" => Ok(Self::Signal),
            "relay" | "edge" => Ok(Self::Relay),
            other => anyhow::bail!("invalid server mode {other:?} (expected hybrid, signal, or relay)"),
        }
    }

    pub fn is_coordinator(self) -> bool {
        matches!(self, Self::Hybrid | Self::Signal)
    }

    pub fn is_edge_relay(self) -> bool {
        matches!(self, Self::Hybrid | Self::Relay)
    }
}

/// 共享给 UDP `poll_recv` 热路径的无锁原子水位指标（零堆分配、<100ns 生成 24B 探活回包）
#[derive(Debug)]
pub struct ProbeMetrics {
    pub relay_id: AtomicU16,
    pub load_bps_pct_x100: AtomicU16,
    pub cpu_pct_x100: AtomicU16,
    pub active_sessions: AtomicU16,
    pub draining: AtomicBool,
    pub supports_backbone: AtomicBool,
}

impl ProbeMetrics {
    pub fn new(relay_id: u16, supports_backbone: bool) -> Arc<Self> {
        Arc::new(Self {
            relay_id: AtomicU16::new(relay_id),
            load_bps_pct_x100: AtomicU16::new(0),
            cpu_pct_x100: AtomicU16::new(0),
            active_sessions: AtomicU16::new(0),
            draining: AtomicBool::new(false),
            supports_backbone: AtomicBool::new(supports_backbone),
        })
    }

    /// 供 `ServerUdpSocket::poll_recv` 原地无锁构造 24B 探活回包
    #[inline]
    pub fn build_probe_resp(&self, nonce: [u8; 8]) -> RelayProbeResp {
        let mut flags = PROBE_RESP_FLAG_HEALTHY;
        if self.draining.load(Ordering::Relaxed) {
            flags |= PROBE_RESP_FLAG_DRAINING;
        }
        if self.supports_backbone.load(Ordering::Relaxed) {
            flags |= PROBE_RESP_FLAG_BACKBONE;
        }
        RelayProbeResp {
            nonce,
            load_bps_pct_x100: self.load_bps_pct_x100.load(Ordering::Relaxed),
            cpu_pct_x100: self.cpu_pct_x100.load(Ordering::Relaxed),
            active_sessions: self.active_sessions.load(Ordering::Relaxed),
            flags,
            relay_id: self.relay_id.load(Ordering::Relaxed),
        }
    }

    pub fn is_draining(&self) -> bool {
        self.draining.load(Ordering::Relaxed)
    }
}

/// 控制面记录的会话路由元信息（供热迁移与排空重调度使用）
#[derive(Clone)]
pub(super) struct SessionRouteMeta {
    pub(super) host_conn_id: u64,
    pub(super) ctrl_conn_id: u64,
    pub(super) host_tx: SignalTx,
    pub(super) ctrl_tx: SignalTx,
    pub(super) route: RelayRoute,
    pub(super) epoch: u32,
}

use std::sync::atomic::AtomicU64;

/// 无状态边缘中转会话通道字节计数器
#[derive(Clone, Default)]
pub(super) struct EdgeByteCounters {
    pub(super) video_bytes: Arc<AtomicU64>,
    pub(super) file_bytes: Arc<AtomicU64>,
    pub(super) audio_bytes: Arc<AtomicU64>,
    pub(super) ctrl_bytes: Arc<AtomicU64>,
}

/// 无状态边缘中转会话槽位（按 `(session_id, relay_epoch)` 配对）
pub(super) struct EdgeSessionSlot {
    pub(super) session_id: u64,
    pub(super) relay_epoch: u32,
    pub(super) host: Option<(u64, Connection)>,
    pub(super) ctrl: Option<(u64, Connection)>,
    /// 对端所在的边缘节点 ID（单跳等于本节点；两跳骨干时指向对端边缘节点）
    pub(super) peer_relay_id: u16,
    pub(super) max_kbps: u32,
    pub(super) created: Instant,
    pub(super) ended: watch::Sender<bool>,
    pub(super) counters: EdgeByteCounters,
}

/// 边缘中转转发目标（单跳本地转发，或经两跳骨干隧道转发给对端边缘节点）
pub(super) enum EdgeForwardTarget {
    Local {
        peer: Connection,
        ended: watch::Receiver<bool>,
        counters: EdgeByteCounters,
    },
    Backbone {
        peer_relay_id: u16,
        relay_epoch: u32,
        ended: watch::Receiver<bool>,
        counters: EdgeByteCounters,
    },
}

pub(super) struct FabricState {
    pub(super) directory_gen: u64,
    pub(super) relays: Vec<RelayDescriptor>,
    pub(super) cluster_backbone: Vec<BackboneEdge>,
    pub(super) probe_vectors: HashMap<u64, ProbeVector>,
    pub(super) fabric_peers: HashMap<u64, SignalTx>,
    pub(super) session_routes: HashMap<u64, SessionRouteMeta>,
    pub(super) edge_sessions: HashMap<(u64, u32), EdgeSessionSlot>,
    pub(super) peer_notify: Arc<tokio::sync::Notify>,
}

impl Default for FabricState {
    fn default() -> Self {
        Self {
            directory_gen: 0,
            relays: Vec::new(),
            cluster_backbone: Vec::new(),
            probe_vectors: HashMap::new(),
            fabric_peers: HashMap::new(),
            session_routes: HashMap::new(),
            edge_sessions: HashMap::new(),
            peer_notify: Arc::new(tokio::sync::Notify::new()),
        }
    }
}

impl Broker {
    pub fn server_mode(&self) -> ServerMode {
        self.mode
    }

    pub fn backbone_edges(&self) -> Vec<BackboneEdge> {
        self.backbone
            .as_ref()
            .map(|b| b.edges())
            .unwrap_or_default()
    }

    /// 更新全网边缘中转池与骨干边列表（可由 `auth-server` 遥测同步或测试直接注入）。
    /// 当节点池发生实际变化时，自动向全部已连线的 Fabric 客户端推送新版 `ServerMsg::RelayDirectory`，
    /// 并对处于新排空节点上的存量会话触发无感热迁。
    pub fn update_relay_directory(
        &self,
        relays: Vec<RelayDescriptor>,
        cluster_backbone: Vec<BackboneEdge>,
    ) {
        let (peers, newly_draining) = {
            let mut f = self.fabric.lock().unwrap();
            if f.relays == relays && f.cluster_backbone == cluster_backbone {
                return;
            }
            let prev_draining: std::collections::HashSet<u16> = f
                .relays
                .iter()
                .filter(|r| r.draining)
                .map(|r| r.id)
                .collect();
            let newly_draining: Vec<u16> = relays
                .iter()
                .filter(|r| r.draining && !prev_draining.contains(&r.id))
                .map(|r| r.id)
                .collect();
            f.directory_gen = f.directory_gen.saturating_add(1);
            f.relays = relays;
            f.cluster_backbone = cluster_backbone;
            let peers: Vec<SignalTx> = f.fabric_peers.values().cloned().collect();
            (peers, newly_draining)
        };
        if let Some(dir_msg) = self.relay_directory_snapshot() {
            for tx in peers {
                let _ = tx.send(dir_msg.clone());
            }
        }
        for drained_id in newly_draining {
            self.trigger_drain_migrations_for(drained_id);
        }
    }

    /// 导出当前目录快照（含本地骨干网格实测边），用于连接建连后下发 `ServerMsg::RelayDirectory`
    pub fn relay_directory_snapshot(&self) -> Option<ServerMsg> {
        let f = self.fabric.lock().unwrap();
        if f.relays.is_empty() {
            return None;
        }
        let mut backbone = f.cluster_backbone.clone();
        if let Some(mesh) = &self.backbone {
            for e in mesh.edges() {
                if !backbone
                    .iter()
                    .any(|b| b.from_relay == e.from_relay && b.to_relay == e.to_relay)
                {
                    backbone.push(e);
                }
            }
        }
        Some(ServerMsg::RelayDirectory {
            generation: f.directory_gen,
            relays: f.relays.clone(),
            backbone,
        })
    }

    /// 切换节点优雅排空状态（可由 `SIGUSR1` 或 `auth-server` 管理后台触发）。
    /// 当从健康切入排空态时，立即通知正在本节点承载的所有活跃会话向健康替代节点发起 Make-Before-Break 热迁移。
    pub fn set_draining(&self, draining: bool) {
        let prev = self.probe_metrics.draining.swap(draining, Ordering::Relaxed);
        if prev == draining {
            return;
        }
        info!(relay_id = self.relay_id, draining, "updated relay draining state");
        if draining {
            self.trigger_drain_migrations();
        }
    }

    /// 将当前路由落在被排空节点上的所有活跃会话重新求解并推送 `RelaySwitch`
    pub fn trigger_drain_migrations(&self) {
        self.trigger_drain_migrations_for(self.relay_id);
    }

    /// 将当前路由落在指定排空节点 `drained_relay_id` 上的所有活跃会话重新求解并推送 `RelaySwitch`
    pub fn trigger_drain_migrations_for(&self, drained_relay_id: u16) {
        let affected: Vec<(u64, u32)> = {
            let f = self.fabric.lock().unwrap();
            f.session_routes
                .iter()
                .filter_map(|(&sid, meta)| {
                    let uses = match meta.route {
                        RelayRoute::SingleHop { relay_id } => relay_id == drained_relay_id,
                        RelayRoute::BackboneTwoHop {
                            host_relay_id,
                            ctrl_relay_id,
                        } => host_relay_id == drained_relay_id || ctrl_relay_id == drained_relay_id,
                    };
                    uses.then_some((sid, meta.epoch))
                })
                .collect()
        };
        for (sid, epoch) in affected {
            let _ = self.solve_and_switch_session(
                sid,
                epoch,
                MigrateReason::Draining,
                Some(drained_relay_id),
            );
        }
    }

    /// 登记客户端具备 Global Relay Fabric 能力并缓存其探测向量：
    /// * 空向量表示建连后的首次能力宣告，立即回复当前 `ServerMsg::RelayDirectory`；
    /// * 非空向量更新探测数据，若该客户端上有尚未切入最优边缘的活跃会话则立即重算一次路由。
    pub(super) fn record_probe_vector(&self, conn_id: u64, tx: &SignalTx, vector: ProbeVector) {
        let is_opt_in = vector.samples.is_empty();
        let sessions_to_check: Vec<(u64, u32)> = {
            let mut f = self.fabric.lock().unwrap();
            f.fabric_peers.insert(conn_id, tx.clone());
            if !is_opt_in {
                f.probe_vectors.insert(conn_id, vector);
                if f.relays.len() > 1 || self.mode == ServerMode::Signal {
                    f.session_routes
                        .iter()
                        .filter(|(_, m)| {
                            (m.host_conn_id == conn_id || m.ctrl_conn_id == conn_id)
                                && f.fabric_peers.contains_key(&m.host_conn_id)
                                && f.fabric_peers.contains_key(&m.ctrl_conn_id)
                        })
                        .map(|(&sid, m)| (sid, m.epoch))
                        .collect()
                } else {
                    Vec::new()
                }
            } else {
                Vec::new()
            }
        };
        if is_opt_in {
            if self.mode.is_coordinator()
                && let Some(dir_msg) = self.relay_directory_snapshot()
            {
                let _ = tx.send(dir_msg);
            }
            return;
        }
        for (sid, epoch) in sessions_to_check {
            if epoch == 0 {
                let _ = self.solve_and_switch_session(sid, 0, MigrateReason::BetterRoute, None);
            }
        }
    }

    /// 登记一条新建立的会话路由元信息；若当前是多节点集群且会话双方均支持 Relay Fabric，
    /// 立即联合求解并向两端推送 `ServerMsg::RelaySwitch` 引导无缝切入最优边缘中转。
    pub(super) fn register_session_route(
        &self,
        session_id: u64,
        host_conn_id: u64,
        host_tx: SignalTx,
        ctrl_conn_id: u64,
        ctrl_tx: SignalTx,
    ) {
        let default_route = RelayRoute::SingleHop {
            relay_id: self.relay_id,
        };
        let should_solve = {
            let mut f = self.fabric.lock().unwrap();
            f.session_routes.insert(
                session_id,
                SessionRouteMeta {
                    host_conn_id,
                    ctrl_conn_id,
                    host_tx,
                    ctrl_tx,
                    route: default_route,
                    epoch: 0,
                },
            );
            let both_capable = f.fabric_peers.contains_key(&host_conn_id)
                && f.fabric_peers.contains_key(&ctrl_conn_id);
            self.mode == ServerMode::Signal || (f.relays.len() > 1 && both_capable)
        };
        if should_solve {
            let _ = self.solve_and_switch_session(session_id, 0, MigrateReason::BetterRoute, None);
        }
    }

    /// 处理客户端发起的 `ClientMsg::RequestRelayMigrate`
    pub(super) fn handle_migrate_request(
        &self,
        conn_id: u64,
        tx: &SignalTx,
        session_id: u64,
        current_epoch: u32,
        current_relay_id: u16,
        reason: MigrateReason,
        vector: ProbeVector,
    ) {
        if !vector.samples.is_empty() {
            let mut f = self.fabric.lock().unwrap();
            f.fabric_peers.insert(conn_id, tx.clone());
            f.probe_vectors.insert(conn_id, vector);
        }
        let exclude = matches!(reason, MigrateReason::Draining | MigrateReason::PathLost)
            .then_some(current_relay_id)
            .filter(|&id| id != 0);
        let _ = self.solve_and_switch_session(session_id, current_epoch, reason, exclude);
    }

    /// 联合求解最优单跳/两跳路由，递增 `relay_epoch`，签发 Ed25519 成对票据并向会话两端推送 `ServerMsg::RelaySwitch`
    pub fn solve_and_switch_session(
        &self,
        session_id: u64,
        min_epoch: u32,
        reason: MigrateReason,
        exclude_relay_id: Option<u16>,
    ) -> Option<RelayRoute> {
        let authority = self.ticket_authority.as_ref()?;
        let local_backbone = self
            .backbone
            .as_ref()
            .map(|b| b.edges())
            .unwrap_or_default();

        let (meta, relays, backbone, host_vec, ctrl_vec) = {
            let f = self.fabric.lock().unwrap();
            let meta = f.session_routes.get(&session_id)?.clone();
            if meta.epoch > min_epoch && min_epoch > 0 {
                return None;
            }
            let mut relays = f.relays.clone();
            for r in &mut relays {
                if r.id == self.relay_id && self.probe_metrics.is_draining() {
                    r.draining = true;
                }
                if exclude_relay_id == Some(r.id) {
                    r.draining = true;
                }
            }
            let mut backbone = f.cluster_backbone.clone();
            for e in local_backbone {
                if !backbone
                    .iter()
                    .any(|b| b.from_relay == e.from_relay && b.to_relay == e.to_relay)
                {
                    backbone.push(e);
                }
            }
            let host_vec = f
                .probe_vectors
                .get(&meta.host_conn_id)
                .cloned()
                .unwrap_or_default();
            let ctrl_vec = f
                .probe_vectors
                .get(&meta.ctrl_conn_id)
                .cloned()
                .unwrap_or_default();
            (meta, relays, backbone, host_vec, ctrl_vec)
        };

        let solver = RouteSolver::default();
        let rand_unit: f64 = rand::rng().random();
        let picked = solver.pick_route(&relays, &backbone, &host_vec, &ctrl_vec, rand_unit)?;

        // 如果已经在最优节点（包括 Hybrid 初始本身就落在本节点）且非强制排空，不必做无效切换
        if picked.route == meta.route
            && (meta.epoch > 0 || self.mode == ServerMode::Hybrid)
            && !matches!(reason, MigrateReason::Draining | MigrateReason::PathLost)
        {
            return None;
        }

        let (host_relay_id, _) = picked.route.relay_for(Role::Host);
        let (ctrl_relay_id, _) = picked.route.relay_for(Role::Controller);
        let host_desc = relays.iter().find(|r| r.id == host_relay_id)?.clone();
        let ctrl_desc = relays.iter().find(|r| r.id == ctrl_relay_id)?.clone();

        let new_epoch = {
            let mut f = self.fabric.lock().unwrap();
            let entry = f.session_routes.get_mut(&session_id)?;
            entry.epoch = entry.epoch.max(min_epoch).saturating_add(1);
            entry.route = picked.route;
            entry.epoch
        };

        let (host_ticket, ctrl_ticket) = authority.issue_pair(
            session_id,
            new_epoch,
            picked.route,
            0,
            DEFAULT_TICKET_TTL_SECS,
        );

        let _ = meta.host_tx.send(ServerMsg::RelaySwitch {
            session_id,
            relay_epoch: new_epoch,
            ticket: host_ticket,
            target: host_desc,
            route: picked.route,
        });
        let _ = meta.ctrl_tx.send(ServerMsg::RelaySwitch {
            session_id,
            relay_epoch: new_epoch,
            ticket: ctrl_ticket,
            target: ctrl_desc,
            route: picked.route,
        });
        info!(
            session_id,
            new_epoch,
            route = ?picked.route,
            score_ms = format_args!("{:.1}", picked.score_ms),
            ?reason,
            "dispatched RelaySwitch with Ed25519 tickets to host and controller"
        );
        Some(picked.route)
    }

    /// 无状态边缘中转处理 `ClientMsg::PresentRelayTicket`：
    /// 1. 本地 40µs Ed25519 验签 + TTL + 防重放校验（零 DB/零 Auth 回源）；
    /// 2. 按 `(session_id, relay_epoch)` 登记 Host / Controller 连接；
    /// 3. 返回 `ServerMsg::TicketAccepted { session_id, relay_epoch, peer_ready }`。
    pub(super) fn handle_present_ticket(
        &self,
        conn_id: u64,
        conn: &Connection,
        tx: &SignalTx,
        ticket: RelayTicket,
    ) {
        if !self.mode.is_edge_relay() {
            warn!(conn_id, "received PresentRelayTicket on signal-only coordinator");
            return;
        }
        let Some(verifier) = &self.ticket_verifier else {
            warn!(conn_id, "edge relay has no TicketVerifier configured");
            return;
        };
        if let Err(err) = verifier.verify(&ticket, self.relay_id) {
            warn!(conn_id, %err, "rejected invalid relay ticket");
            conn.close(VarInt::from_u32(super::close::SIGNAL), b"invalid relay ticket");
            return;
        }
        let p = ticket.payload;
        let is_two_hop = p.peer_relay_id != 0 && p.peer_relay_id != p.relay_id;

        let (peer_ready, notify) = {
            let mut f = self.fabric.lock().unwrap();
            let slot = f
                .edge_sessions
                .entry((p.session_id, p.relay_epoch))
                .or_insert_with(|| EdgeSessionSlot {
                    session_id: p.session_id,
                    relay_epoch: p.relay_epoch,
                    host: None,
                    ctrl: None,
                    peer_relay_id: p.peer_relay_id,
                    max_kbps: p.max_kbps,
                    created: Instant::now(),
                    ended: watch::Sender::new(false),
                    counters: EdgeByteCounters::default(),
                });
            match p.role {
                Role::Host => slot.host = Some((conn_id, conn.clone())),
                _ => slot.ctrl = Some((conn_id, conn.clone())),
            }
            slot.peer_relay_id = p.peer_relay_id;
            slot.max_kbps = p.max_kbps;
            let ready = if is_two_hop {
                self.backbone
                    .as_ref()
                    .is_some_and(|b| b.live_conn(p.peer_relay_id).is_some())
            } else {
                slot.host.is_some() && slot.ctrl.is_some()
            };
            (ready, f.peer_notify.clone())
        };
        notify.notify_waiters();

        self.refresh_probe_session_count();
        let _ = tx.send(ServerMsg::TicketAccepted {
            session_id: p.session_id,
            relay_epoch: p.relay_epoch,
            peer_ready,
        });
        info!(
            conn_id,
            session_id = p.session_id,
            relay_epoch = p.relay_epoch,
            role = ?p.role,
            peer_relay_id = p.peer_relay_id,
            peer_ready,
            "accepted stateless Ed25519 relay ticket"
        );
    }

    /// 查找无状态边缘会话的转发目标（单跳对端连接或两跳骨干节点），按最高有效 `relay_epoch` 匹配
    pub(super) fn edge_target_for(
        &self,
        session_id: u64,
        conn_id: u64,
    ) -> Option<EdgeForwardTarget> {
        let f = self.fabric.lock().unwrap();
        let best = f
            .edge_sessions
            .values()
            .filter(|s| {
                s.session_id == session_id
                    && (s.host.as_ref().is_some_and(|(id, _)| *id == conn_id)
                        || s.ctrl.as_ref().is_some_and(|(id, _)| *id == conn_id))
            })
            .max_by_key(|s| s.relay_epoch)?;

        let ended = best.ended.subscribe();
        let counters = best.counters.clone();
        let is_two_hop = best.peer_relay_id != 0
            && self.relay_id != 0
            && best.peer_relay_id != self.relay_id;
        if is_two_hop {
            return Some(EdgeForwardTarget::Backbone {
                peer_relay_id: best.peer_relay_id,
                relay_epoch: best.relay_epoch,
                ended,
                counters,
            });
        }
        let peer = if best.host.as_ref().is_some_and(|(id, _)| *id == conn_id) {
            best.ctrl.as_ref().map(|(_, c)| c.clone())
        } else {
            best.host.as_ref().map(|(_, c)| c.clone())
        }?;
        Some(EdgeForwardTarget::Local {
            peer,
            ended,
            counters,
        })
    }

    /// 等待无状态边缘会话的对端到达（消除一端先到 20ms 开流时对端票据尚未抵达的竞态）：
    /// 若本连接根本没有该 `session_id` 的合法票据，立即返回 `None` 零等待拒绝。
    pub(super) async fn wait_edge_target_for(
        &self,
        session_id: u64,
        conn_id: u64,
        max_wait: Duration,
    ) -> Option<EdgeForwardTarget> {
        let deadline = tokio::time::Instant::now() + max_wait;
        loop {
            if let Some(target) = self.edge_target_for(session_id, conn_id) {
                return Some(target);
            }
            let notify = {
                let f = self.fabric.lock().unwrap();
                let has_own_ticket = f.edge_sessions.values().any(|s| {
                    s.session_id == session_id
                        && (s.host.as_ref().is_some_and(|(id, _)| *id == conn_id)
                            || s.ctrl.as_ref().is_some_and(|(id, _)| *id == conn_id))
                });
                if !has_own_ticket {
                    return None;
                }
                f.peer_notify.clone()
            };
            let notified = notify.notified();
            // 双重检查，防 notify 丢失
            if let Some(target) = self.edge_target_for(session_id, conn_id) {
                return Some(target);
            }
            let now = tokio::time::Instant::now();
            if now >= deadline {
                return None;
            }
            let _ = tokio::time::timeout(deadline - now, notified).await;
        }
    }

    /// 接收对端边缘节点经骨干隧道转来的单向流并交付给本节点的客户端
    pub fn deliver_backbone_stream(
        self: &Arc<Self>,
        hdr: BackboneStreamHeader,
        mut recv: RecvStream,
    ) {
        let Some(lane) = SessionLane::from_u8(hdr.lane) else {
            let _ = recv.stop(VarInt::from_u32(1));
            return;
        };
        let me = self.clone();
        tokio::spawn(async move {
            let deadline = tokio::time::Instant::now() + super::HANDSHAKE_TIMEOUT;
            let target = loop {
                let (found, notify) = {
                    let f = me.fabric.lock().unwrap();
                    let hit = f.edge_sessions.get(&(hdr.session_id, hdr.relay_epoch)).and_then(
                        |slot| {
                            let conn = slot
                                .host
                                .as_ref()
                                .or(slot.ctrl.as_ref())
                                .map(|(_, c)| c.clone())?;
                            Some((conn, slot.ended.subscribe()))
                        },
                    );
                    (hit, f.peer_notify.clone())
                };
                if let Some(t) = found {
                    break Some(t);
                }
                let notified = notify.notified();
                let now = tokio::time::Instant::now();
                if now >= deadline {
                    break None;
                }
                let _ = tokio::time::timeout(deadline - now, notified).await;
            };
            let Some((peer_conn, mut ended)) = target else {
                debug!(
                    session_id = hdr.session_id,
                    epoch = hdr.relay_epoch,
                    "dropping backbone stream: no matching local edge session"
                );
                let _ = recv.stop(VarInt::from_u32(1));
                return;
            };
            let Ok(mut send) = peer_conn.open_uni().await else {
                let _ = recv.stop(VarInt::from_u32(0));
                return;
            };
            let _ = send.set_priority(lane.priority());
            let sh = SessionHeader {
                session_id: hdr.session_id,
                lane,
            };
            if send.write_all(&sh.encode()).await.is_err() {
                let _ = recv.stop(VarInt::from_u32(0));
                return;
            }
            let mut chunks = [const { Bytes::new() }; 16];
            loop {
                let copy_next = tokio::select! {
                    _ = async { let _ = ended.wait_for(|e| *e).await; } => {
                        let _ = send.reset(VarInt::from_u32(0));
                        let _ = recv.stop(VarInt::from_u32(0));
                        return;
                    }
                    r = recv.read_chunks(&mut chunks) => r,
                };
                match copy_next {
                    Ok(Some(n)) => {
                        if send.write_all_chunks(&mut chunks[..n]).await.is_err() {
                            let _ = recv.stop(VarInt::from_u32(0));
                            return;
                        }
                    }
                    Ok(None) => {
                        let _ = send.finish();
                        return;
                    }
                    Err(quinn::ReadError::Reset(code)) => {
                        let _ = send.reset(code);
                        return;
                    }
                    Err(_) => {
                        let _ = send.reset(VarInt::from_u32(0));
                        return;
                    }
                }
            }
        });
    }

    /// 接收对端边缘节点经骨干隧道转来的数据报并交付给本节点的客户端
    pub fn deliver_backbone_datagram(&self, relay_epoch: u32, raw_dgram: Bytes) {
        let Some(session_id) = datagram::session(&raw_dgram) else {
            return;
        };
        let peer_conn = {
            let f = self.fabric.lock().unwrap();
            f.edge_sessions
                .get(&(session_id, relay_epoch))
                .and_then(|slot| {
                    slot.host
                        .as_ref()
                        .or(slot.ctrl.as_ref())
                        .map(|(_, c)| c.clone())
                })
        };
        if let Some(conn) = peer_conn {
            let _ = conn.send_datagram(raw_dgram);
        }
    }

    /// 连接断开时清理其探测向量与关联的边缘会话/路由表项
    pub(super) fn cleanup_conn_fabric(&self, conn_id: u64) {
        {
            let mut f = self.fabric.lock().unwrap();
            f.probe_vectors.remove(&conn_id);
            f.fabric_peers.remove(&conn_id);
            f.session_routes
                .retain(|_, m| m.host_conn_id != conn_id && m.ctrl_conn_id != conn_id);
            f.edge_sessions.retain(|_, slot| {
                let hit_host = slot.host.as_ref().is_some_and(|(id, _)| *id == conn_id);
                let hit_ctrl = slot.ctrl.as_ref().is_some_and(|(id, _)| *id == conn_id);
                if hit_host || hit_ctrl {
                    let _ = slot.ended.send(true);
                    false
                } else {
                    true
                }
            });
        }
        self.refresh_probe_session_count();
    }

    /// 周期性清理未完成配对的过期边缘会话（由 `Broker::janitor` 调用）
    pub(super) fn expire_edge_sessions(&self, now: Instant) {
        {
            let mut f = self.fabric.lock().unwrap();
            f.edge_sessions.retain(|_, slot| {
                let both_gone = slot.host.as_ref().is_none_or(|(_, c)| c.close_reason().is_some())
                    && slot.ctrl.as_ref().is_none_or(|(_, c)| c.close_reason().is_some());
                let half_stale = (slot.host.is_none() || slot.ctrl.is_none())
                    && slot.peer_relay_id == self.relay_id
                    && now.saturating_duration_since(slot.created) >= EDGE_SESSION_TTL;
                if both_gone || half_stale {
                    let _ = slot.ended.send(true);
                    false
                } else {
                    true
                }
            });
        }
        self.refresh_probe_session_count();
    }

    pub(super) fn refresh_probe_session_count(&self) {
        let local_sessions = self.sessions.lock().len();
        let edge_sessions = self.fabric.lock().unwrap().edge_sessions.len();
        let total = local_sessions.saturating_add(edge_sessions).min(u16::MAX as usize) as u16;
        self.probe_metrics
            .active_sessions
            .store(total, Ordering::Relaxed);
    }

    /// 供遥测与健康检查读取本节点无状态边缘会话数
    pub fn edge_session_count(&self) -> usize {
        self.fabric.lock().unwrap().edge_sessions.len()
    }

    pub(super) fn remove_session_route(&self, session_id: u64) {
        self.fabric.lock().unwrap().session_routes.remove(&session_id);
    }

    /// 查询指定会话当前的 Fabric 路由与代际（供遥测上报展示流量实际经过哪台/哪两台服务器）
    pub(super) fn session_route_for(&self, session_id: u64) -> Option<(RelayRoute, u32)> {
        let f = self.fabric.lock().unwrap();
        let meta = f.session_routes.get(&session_id)?;
        Some((meta.route, meta.epoch))
    }

    /// 导出本节点正在承载的全部无状态边缘会话实时遥测快照
    pub(super) fn edge_sessions_snapshot(&self, now: Instant) -> Vec<super::TelemetryEdgeSession> {
        let f = self.fabric.lock().unwrap();
        f.edge_sessions
            .values()
            .map(|slot| super::TelemetryEdgeSession {
                session_id: slot.session_id,
                relay_epoch: slot.relay_epoch,
                peer_relay_id: slot.peer_relay_id,
                host_ip: slot
                    .host
                    .as_ref()
                    .map(|(_, c)| c.remote_address().ip().to_canonical().to_string())
                    .unwrap_or_default(),
                ctrl_ip: slot
                    .ctrl
                    .as_ref()
                    .map(|(_, c)| c.remote_address().ip().to_canonical().to_string())
                    .unwrap_or_default(),
                host_rtt_ms: slot
                    .host
                    .as_ref()
                    .map(|(_, c)| c.rtt().as_millis().min(u32::MAX as u128) as u32)
                    .unwrap_or(0),
                ctrl_rtt_ms: slot
                    .ctrl
                    .as_ref()
                    .map(|(_, c)| c.rtt().as_millis().min(u32::MAX as u128) as u32)
                    .unwrap_or(0),
                duration_sec: now.saturating_duration_since(slot.created).as_secs(),
                video_bytes: slot.counters.video_bytes.load(Ordering::Relaxed),
                file_bytes: slot.counters.file_bytes.load(Ordering::Relaxed),
                audio_bytes: slot.counters.audio_bytes.load(Ordering::Relaxed),
                ctrl_bytes: slot.counters.ctrl_bytes.load(Ordering::Relaxed),
            })
            .collect()
    }

    /// 管理员远程强制迁移指定会话到目标边缘节点（支持单跳或两跳骨干手工调度）
    pub fn admin_force_migrate_session(
        &self,
        session_id: u64,
        target_host_relay_id: u16,
        target_ctrl_relay_id: Option<u16>,
    ) -> bool {
        let Some(authority) = self.ticket_authority.as_ref() else {
            return false;
        };
        let ctrl_id = target_ctrl_relay_id
            .filter(|&id| id > 0)
            .unwrap_or(target_host_relay_id);
        let route = if ctrl_id == target_host_relay_id {
            RelayRoute::SingleHop {
                relay_id: target_host_relay_id,
            }
        } else {
            RelayRoute::BackboneTwoHop {
                host_relay_id: target_host_relay_id,
                ctrl_relay_id: ctrl_id,
            }
        };

        let (meta, host_desc, ctrl_desc, new_epoch) = {
            let mut f = self.fabric.lock().unwrap();
            let Some(host_desc) = f
                .relays
                .iter()
                .find(|r| r.id == target_host_relay_id)
                .cloned()
            else {
                return false;
            };
            let Some(ctrl_desc) = f.relays.iter().find(|r| r.id == ctrl_id).cloned() else {
                return false;
            };
            let Some(entry) = f.session_routes.get_mut(&session_id) else {
                return false;
            };
            entry.epoch = entry.epoch.saturating_add(1);
            entry.route = route;
            (entry.clone(), host_desc, ctrl_desc, entry.epoch)
        };

        let (host_ticket, ctrl_ticket) = authority.issue_pair(
            session_id,
            new_epoch,
            route,
            0,
            DEFAULT_TICKET_TTL_SECS,
        );
        let _ = meta.host_tx.send(ServerMsg::RelaySwitch {
            session_id,
            relay_epoch: new_epoch,
            ticket: host_ticket,
            target: host_desc,
            route,
        });
        let _ = meta.ctrl_tx.send(ServerMsg::RelaySwitch {
            session_id,
            relay_epoch: new_epoch,
            ticket: ctrl_ticket,
            target: ctrl_desc,
            route,
        });
        info!(
            session_id,
            new_epoch,
            ?route,
            "admin forced Make-Before-Break relay migration"
        );
        true
    }

    /// 管理员强制向全部在线 Fabric 客户端重推当前多节点目录
    pub fn admin_broadcast_directory(&self) -> usize {
        let Some(dir_msg) = self.relay_directory_snapshot() else {
            return 0;
        };
        let peers: Vec<SignalTx> = {
            let f = self.fabric.lock().unwrap();
            f.fabric_peers.values().cloned().collect()
        };
        let count = peers.len();
        for tx in peers {
            let _ = tx.send(dir_msg.clone());
        }
        count
    }

    /// 管理员强制终止本节点承载的无状态边缘中转会话
    pub fn admin_kill_edge_session(&self, session_id: u64) -> bool {
        let mut killed = false;
        {
            let mut f = self.fabric.lock().unwrap();
            f.edge_sessions.retain(|&(sid, _), slot| {
                if sid == session_id {
                    let _ = slot.ended.send(true);
                    killed = true;
                    false
                } else {
                    true
                }
            });
        }
        if killed {
            self.refresh_probe_session_count();
        }
        killed
    }
}
