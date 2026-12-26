//! 一个会话的两条路（两端共用，见 `airhand_proto` 的"直连"）：中转一直在，直连通了才有。
//!
//! * 控制通道的每一帧（[`Paths::mirror`]）、Ping / Pong / 画面确认（[`DatagramSender::send`]）两条路都发：
//!   中转上是完整的一份，直连上的那份先到就用它（接收端按计数合并、去重，见 `crate::merge`）；
//! * 画面、声音只走一条路（[`Paths::media`]），被控端的直连任务按两条路的时延决定（[`Paths::set_media`]）；
//!   往直连上写画面失败了，写任务告诉直连任务（[`Paths::report_broken`] / [`Paths::broken`]）；
//! * 探测和回声只发在要量的那条路上（[`DatagramSender::send_on`]）。
//!
//! 直连任务在直连通了、断了的时候改它（[`Paths::attach`] / [`Paths::detach`]），写任务每一帧、每个数据报看一眼。
//!
//! 声音发送时可短暂等发送缓冲。只关心最新值的控制数据报直接入队，满时由 QUIC 优先丢掉旧数据报。

use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use airhand_proto::minicbor::Encode;
use bytes::Bytes;
use quinn::{Connection, SendDatagramError, SendStream};
use tokio::sync::{mpsc, watch};
use tracing::debug;

use crate::direct::{PathKind, classify_peer};
use crate::lanes::Via;
use crate::secure::Sealer;

/// 直连上的控制通道最多排着这么多帧没写出去，再多就不写了（中转上还有一份）
const MIRROR_QUEUE: usize = 64;

/// 发一个数据报（见模块说明）：发送缓冲放得下就马上放进去；放不下就等空位，最多等 `wait`，等不到就算丢了（`Ok`）。
/// 连接断了是错误
pub(crate) async fn send_datagram(
    conn: &Connection,
    d: Bytes,
    wait: Duration,
) -> Result<(), SendDatagramError> {
    send_datagram_checked(conn, d, wait).await.map(|_| ())
}

/// 发一个数据报，返回 `Ok(true)` 表示触发了本地发送缓冲阻塞（供共享瓶颈熔断器感知）
pub(crate) async fn send_datagram_checked(
    conn: &Connection,
    d: Bytes,
    wait: Duration,
) -> Result<bool, SendDatagramError> {
    if conn.datagram_send_buffer_space() >= d.len() {
        conn.send_datagram(d)?;
        return Ok(false);
    }
    match tokio::time::timeout(wait, conn.send_datagram_wait(d)).await {
        Ok(r) => r.map(|()| true),
        Err(_) => {
            debug!("the datagram send buffer stayed full, dropped a datagram");
            Ok(true)
        }
    }
}

/// 为高优数据报（`CONTROL` / `INPUT` / `AUDIO`）保留的最小本地发送缓冲安全余量（32 KB）。
pub(crate) const VIDEO_FEC_HEADROOM: usize = 32 * 1024;

/// 中转跨路径 RS 校验分片允许占用的最大本地数据报排队字节（16 KB），
/// 防止校验分片在单 FIFO 中排长队拖慢 `Probe` / `Ping` / `Ack` / `Control`。
pub(crate) const RELAY_PARITY_MAX_QUEUE: usize = 16 * 1024;
pub(crate) const RELAY_PARITY_HEADROOM: usize =
    crate::net::DATAGRAM_SEND_BUFFER.saturating_sub(RELAY_PARITY_MAX_QUEUE);

/// 按物理路径特性限制 `VIDEO_FEC` 在 Quinn 单 FIFO `datagram_send_buffer` 中的最大排队字节上限：
/// Quinn 的 `DATAGRAM` 发送队列是无优先级的单 FIFO 且调度优先于 `STREAM`；若放任 `VIDEO_FEC` 填满 1 MiB 缓冲，
/// 公网限速下会产生 500–2000ms 本地队列堆积，直接饿死 `Probe`/`Echo`（触发假 `relay_fallback`）与可靠 IDR 帧流。
pub(crate) fn fec_max_datagram_queue(kind: PathKind) -> usize {
    match kind {
        PathKind::Lan => 384 * 1024,
        PathKind::Tailscale => 192 * 1024,
        PathKind::P2p | PathKind::Relay => 112 * 1024,
    }
}

/// 对应 [`fec_max_datagram_queue`] 的发送前必须保留的剩余缓冲空间（`DATAGRAM_SEND_BUFFER - max_queue`）。
pub(crate) fn fec_headroom_for(kind: PathKind) -> usize {
    crate::net::DATAGRAM_SEND_BUFFER
        .saturating_sub(fec_max_datagram_queue(kind))
        .max(VIDEO_FEC_HEADROOM)
}

/// 发一个低优数据报（如 `VIDEO_FEC`），强制为控制面保留 `headroom` 字节余量。
/// 返回 `Ok(true)` 表示触发了本地发送缓冲拥塞/丢弃（供共享瓶颈熔断器感知）。
pub(crate) async fn send_datagram_with_headroom(
    conn: &Connection,
    d: Bytes,
    headroom: usize,
    wait: Duration,
) -> Result<bool, SendDatagramError> {
    let need = d.len().saturating_add(headroom);
    if conn.datagram_send_buffer_space() >= need {
        conn.send_datagram(d)?;
        return Ok(false);
    }
    if wait.is_zero() {
        return Ok(true);
    }
    let deadline = Instant::now() + wait;
    loop {
        if let Some(reason) = conn.close_reason() {
            return Err(SendDatagramError::ConnectionLost(reason));
        }
        if conn.datagram_send_buffer_space() >= need {
            conn.send_datagram(d)?;
            return Ok(true);
        }
        let now = Instant::now();
        if now >= deadline {
            debug!("datagram buffer headroom exhausted, shed a VIDEO_FEC shard to protect control plane");
            return Ok(true);
        }
        tokio::time::sleep(Duration::from_millis(1).min(deadline - now)).await;
    }
}

/// 一个会话的两条路（见模块说明）。复制出来的是同一个
#[derive(Clone)]
pub struct Paths(Arc<Shared>);

/// 共享瓶颈熔断器（Shared Bottleneck Detection Fuse）：
/// 当本地 Wi-Fi / 上行宽带饱和或中转自身劣化时，自动熔断跨路径 FEC 冗余并指数退避，防止反噬控制面与延迟。
const SBD_STALL_WINDOW: Duration = Duration::from_millis(200);
const SBD_STALL_LIMIT: u32 = 3;
const SBD_COOLDOWN_STEPS: [Duration; 4] = [
    Duration::from_secs(5),
    Duration::from_secs(15),
    Duration::from_secs(30),
    Duration::from_secs(60),
];
const SBD_STREAK_RESET: Duration = Duration::from_secs(60);

#[derive(Default)]
struct SbdFuse {
    window_start: Option<Instant>,
    wait_stalls: u32,
    degraded_ticks: u8,
    cool_down_until: Option<Instant>,
    trip_streak: usize,
    last_trip: Option<Instant>,
}

impl SbdFuse {
    fn trip(&mut self, now: Instant) {
        if self
            .last_trip
            .is_some_and(|t| now.saturating_duration_since(t) >= SBD_STREAK_RESET)
        {
            self.trip_streak = 0;
        }
        let cooldown = SBD_COOLDOWN_STEPS[self.trip_streak.min(SBD_COOLDOWN_STEPS.len() - 1)];
        self.trip_streak = self.trip_streak.saturating_add(1);
        self.last_trip = Some(now);
        self.cool_down_until = Some(now + cooldown);
        self.wait_stalls = 0;
        self.window_start = None;
        self.degraded_ticks = 0;
    }

    fn record_stall(&mut self, now: Instant) {
        if self
            .window_start
            .is_none_or(|t| now.saturating_duration_since(t) > SBD_STALL_WINDOW)
        {
            self.window_start = Some(now);
            self.wait_stalls = 0;
        }
        self.wait_stalls += 1;
        if self.wait_stalls >= SBD_STALL_LIMIT {
            self.trip(now);
        }
    }

    fn record_path_health(&mut self, direct_degraded: bool, relay_degraded: bool, now: Instant) {
        // 中转自身出现明显劣化（例如小带宽 VPS 被跨路校验片灌满）或双路同步劣化时，均触发跨路冗余熔断
        if relay_degraded || (direct_degraded && relay_degraded) {
            self.degraded_ticks = self.degraded_ticks.saturating_add(1);
            if self.degraded_ticks >= 2 {
                self.trip(now);
            }
        } else {
            self.degraded_ticks = 0;
        }
    }

    fn is_tripped(&self, now: Instant) -> bool {
        self.cool_down_until.is_some_and(|until| now < until)
    }
}

struct RelaySlot {
    active: Connection,
    active_relay_id: u16,
    epoch: u32,
    active_control: Option<mpsc::Sender<Bytes>>,
    active_bulk: Option<mpsc::Sender<Bytes>>,
    migrating: Option<MigratingRelay>,
}

struct MigratingRelay {
    conn: Connection,
    relay_id: u16,
    epoch: u32,
    control: Option<mpsc::Sender<Bytes>>,
    bulk: Option<mpsc::Sender<Bytes>>,
    overlap_until: Instant,
}

struct Shared {
    relay: Mutex<RelaySlot>,
    direct_only: bool,
    state: Mutex<State>,
    sbd: Mutex<SbdFuse>,
    /// 往现在这条直连上写画面失败了几次（[`Paths::report_broken`]）
    broken: watch::Sender<u64>,
    /// 最近一次在直连上收到经认证的双向活跃信号的单调时刻（微秒，0 表示尚无）
    direct_rx_us: AtomicU64,
}

/// 媒体（画面、声音）发送路径计划
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MediaPlan {
    /// 仅走中转
    #[default]
    RelayOnly,
    /// 软切换重叠期：在 `until` 之前同时发直连和中转（接收端去重），到期后切至 `target`
    Overlap { until: Instant, target: Via },
    /// 仅走直连
    Direct,
}

#[derive(Default)]
struct State {
    direct: Option<Direct>,
    /// 画面、声音发送计划
    plan: MediaPlan,
}

struct Direct {
    conn: Connection,
    kind: PathKind,
    /// 本端在直连上开的控制通道（的写任务）；写任务不在了就是 `None`，直连上不再发控制帧
    control: Option<mpsc::Sender<Bytes>>,
}

impl Paths {
    /// 只有中转（直连通了由直连任务接上，[`Paths::attach`]）
    pub fn new(relay: Connection) -> Self {
        Self(Arc::new(Shared {
            relay: Mutex::new(RelaySlot {
                active: relay,
                active_relay_id: 0,
                epoch: 0,
                active_control: None,
                active_bulk: None,
                migrating: None,
            }),
            direct_only: false,
            state: Mutex::default(),
            sbd: Mutex::default(),
            broken: watch::Sender::new(0),
            direct_rx_us: AtomicU64::new(0),
        }))
    }

    /// 无中转直连模式（LAN / Tailscale 零中转，仅有一条直连连接）
    pub fn new_direct_only(conn: Connection) -> Self {
        let direct_conn = conn.clone();
        Self(Arc::new(Shared {
            relay: Mutex::new(RelaySlot {
                active: conn,
                active_relay_id: 0,
                epoch: 0,
                active_control: None,
                active_bulk: None,
                migrating: None,
            }),
            direct_only: true,
            state: Mutex::new(State {
                direct: Some(Direct {
                    kind: classify_peer(direct_conn.remote_address()),
                    conn: direct_conn,
                    control: None,
                }),
                plan: MediaPlan::Direct,
            }),
            sbd: Mutex::default(),
            broken: watch::Sender::new(0),
            direct_rx_us: AtomicU64::new(0),
        }))
    }

    /// 是否处于零中转直连模式
    pub fn is_direct_only(&self) -> bool {
        self.0.direct_only
    }

    /// 当前直连路径类型（无直连时返回 [`PathKind::Relay`]）
    pub fn direct_path_kind(&self) -> PathKind {
        self.0
            .state
            .lock()
            .unwrap()
            .direct
            .as_ref()
            .map_or(PathKind::Relay, |d| d.kind)
    }

    /// 当前活跃中转连接（热迁移提交后会原子切换至新边缘节点）
    pub fn relay(&self) -> Connection {
        self.0.relay.lock().unwrap().active.clone()
    }

    /// 当前活跃中转纪元（单调递增，用于防乱序/防重放）
    pub fn relay_epoch(&self) -> u32 {
        self.0.relay.lock().unwrap().epoch
    }

    /// 当前活跃中转节点 ID（`0` 表示初始/未分配）
    pub fn active_relay_id(&self) -> u16 {
        self.0.relay.lock().unwrap().active_relay_id
    }

    /// 记录初始中转节点 ID
    pub fn set_active_relay_id(&self, relay_id: u16) {
        self.0.relay.lock().unwrap().active_relay_id = relay_id;
    }

    /// Make-Before-Break 迁移窗口内正在预热镜像的新中转连接（无迁移时为 `None`）
    pub fn migrating_relay(&self) -> Option<Connection> {
        let mut slot = self.0.relay.lock().unwrap();
        let m = slot.migrating.as_ref()?;
        if m.conn.close_reason().is_some() {
            slot.migrating = None;
            return None;
        }
        Some(m.conn.clone())
    }

    /// 是否正处于 Make-Before-Break 中转热迁移重叠期
    pub fn is_migrating(&self) -> bool {
        self.0.relay.lock().unwrap().migrating.is_some()
    }

    /// 启动 Make-Before-Break 双槽热迁移（M3）：
    /// * 校验 `new_epoch > current_epoch` 防乱序；
    /// * 在重叠窗口 `overlap`（建议 300ms）内同步将控制帧、数据报与媒体帧镜像至新中转；
    /// * 返回往新中转控制通道写镜像帧的异步任务（提交或回滚后自动结束）。
    pub fn begin_relay_migration(
        &self,
        new_relay: Connection,
        new_relay_id: u16,
        new_epoch: u32,
        mut control: SendStream,
        overlap: Duration,
    ) -> Option<impl Future<Output = ()> + Send + 'static> {
        if self.0.direct_only {
            return None;
        }
        let (tx, mut rx) = mpsc::channel::<Bytes>(MIRROR_QUEUE);
        {
            let mut slot = self.0.relay.lock().unwrap();
            if new_epoch <= slot.epoch {
                return None;
            }
            if let Some(existing) = &slot.migrating
                && new_epoch <= existing.epoch
            {
                return None;
            }
            slot.migrating = Some(MigratingRelay {
                conn: new_relay,
                relay_id: new_relay_id,
                epoch: new_epoch,
                control: Some(tx),
                bulk: None,
                overlap_until: Instant::now() + overlap,
            });
        }
        Some(async move {
            while let Some(b) = rx.recv().await {
                if control.write_chunk(b).await.is_err() {
                    return;
                }
            }
            let _ = control.finish();
        })
    }

    /// 启动同时携带控制通道与大块（剪贴板）通道的 Make-Before-Break 双槽热迁移，
    /// 提交后新中转的 `control` 与 `bulk` 写任务会继续承接该会话的全部后续流量。
    pub fn begin_relay_migration_with_bulk(
        &self,
        new_relay: Connection,
        new_relay_id: u16,
        new_epoch: u32,
        mut control: SendStream,
        mut bulk: SendStream,
        overlap: Duration,
    ) -> Option<(
        impl Future<Output = ()> + Send + 'static,
        impl Future<Output = ()> + Send + 'static,
    )> {
        if self.0.direct_only {
            return None;
        }
        let (ctl_tx, mut ctl_rx) = mpsc::channel::<Bytes>(MIRROR_QUEUE);
        let (bulk_tx, mut bulk_rx) = mpsc::channel::<Bytes>(MIRROR_QUEUE);
        {
            let mut slot = self.0.relay.lock().unwrap();
            if new_epoch <= slot.epoch {
                return None;
            }
            if let Some(existing) = &slot.migrating
                && new_epoch <= existing.epoch
            {
                return None;
            }
            slot.migrating = Some(MigratingRelay {
                conn: new_relay,
                relay_id: new_relay_id,
                epoch: new_epoch,
                control: Some(ctl_tx),
                bulk: Some(bulk_tx),
                overlap_until: Instant::now() + overlap,
            });
        }
        let ctl_task = async move {
            while let Some(b) = ctl_rx.recv().await {
                if control.write_chunk(b).await.is_err() {
                    return;
                }
            }
            let _ = control.finish();
        };
        let bulk_task = async move {
            while let Some(b) = bulk_rx.recv().await {
                if bulk.write_chunk(b).await.is_err() {
                    return;
                }
            }
            let _ = bulk.finish();
        };
        Some((ctl_task, bulk_task))
    }

    /// 收到新中转首帧视频 Ack（或重叠期安全收敛）后原子提交热迁移：
    /// 将 `migrating` 提升为新的 `active`（含控制/大块流句柄），返回旧中转连接供调用方优雅排空关闭。
    pub fn commit_relay_migration(&self, epoch: u32) -> Option<Connection> {
        let mut slot = self.0.relay.lock().unwrap();
        let matches = slot.migrating.as_ref().is_some_and(|m| m.epoch == epoch);
        if !matches {
            return None;
        }
        let migrating = slot.migrating.take()?;
        let old_active = std::mem::replace(&mut slot.active, migrating.conn);
        slot.active_relay_id = migrating.relay_id;
        slot.epoch = migrating.epoch;
        if let Some(ctl) = migrating.control {
            slot.active_control = Some(ctl);
        }
        if let Some(bulk) = migrating.bulk {
            slot.active_bulk = Some(bulk);
        }
        Some(old_active)
    }

    /// 热迁移提交后的当前活跃边缘控制通道写句柄（未迁移过时为 `None`，沿用初始 `SendStream`）
    pub(crate) fn active_control_tx(&self) -> Option<mpsc::Sender<Bytes>> {
        self.0.relay.lock().unwrap().active_control.clone()
    }

    /// 热迁移提交后的当前活跃边缘大块通道写句柄（未迁移过时为 `None`，沿用初始 `SendStream`）
    pub(crate) fn active_bulk_tx(&self) -> Option<mpsc::Sender<Bytes>> {
        self.0.relay.lock().unwrap().active_bulk.clone()
    }

    /// 会话正常结束时关闭已迁移的控制通道写端，触发对端边缘流干净 FIN
    pub(crate) fn finish_active_control(&self) {
        self.0.relay.lock().unwrap().active_control = None;
    }

    /// 会话正常结束时关闭已迁移的大块通道写端
    pub(crate) fn finish_active_bulk(&self) {
        self.0.relay.lock().unwrap().active_bulk = None;
    }

    /// 备中转握手失败或验证超时时静默回滚：清除 `migrating` 槽位，完全不打断原有 `active` 连接。
    /// 传入 `epoch == 0` 表示无条件回滚当前挂起的迁移。
    pub fn rollback_relay_migration(&self, epoch: u32) -> bool {
        let mut slot = self.0.relay.lock().unwrap();
        let should_clear = slot
            .migrating
            .as_ref()
            .is_some_and(|m| epoch == 0 || m.epoch == epoch);
        if should_clear {
            slot.migrating = None;
            true
        } else {
            false
        }
    }

    /// 迁移重叠窗口是否已到达预设截止时刻
    pub fn migration_overlap_expired(&self) -> bool {
        self.0
            .relay
            .lock()
            .unwrap()
            .migrating
            .as_ref()
            .is_some_and(|m| Instant::now() >= m.overlap_until)
    }

    /// 通着的直连
    pub fn direct(&self) -> Option<Connection> {
        let st = self.0.state.lock().unwrap();
        st.direct.as_ref().map(|d| d.conn.clone())
    }

    /// A direct-only session stores the same connection in both slots.
    /// Mirror traffic only when there really are two independent routes.
    pub(crate) fn additional_direct(&self) -> Option<Connection> {
        if self.0.direct_only {
            None
        } else {
            self.direct()
        }
    }

    pub(crate) fn send_datagram(&self, packet: Bytes) {
        if let Some(direct) = self.additional_direct() {
            let _ = direct.send_datagram(packet.clone());
        }
        if let Some(migrating) = self.migrating_relay() {
            let _ = migrating.send_datagram(packet.clone());
        }
        if let Err(error) = self.relay().send_datagram(packet) {
            debug!("dropped a session datagram: {error}");
        }
    }

    /// 画面、声音现在走的直连；`None`：走中转
    pub fn media(&self) -> Option<Connection> {
        self.media_plan().0
    }

    /// 画面、声音当前的双路发送计划：`(直连连接, 是否同时发中转)`。
    /// * `RelayOnly` -> `(None, true)`
    /// * `Overlap`（未过期）-> `(Some(direct), true)`，到期后自动收敛到 `target`
    /// * `Direct` -> `(Some(direct), false)`
    pub(crate) fn media_plan(&self) -> (Option<Connection>, bool) {
        let mut st = self.0.state.lock().unwrap();
        let Some(direct) = st.direct.as_ref().map(|d| d.conn.clone()) else {
            st.plan = MediaPlan::RelayOnly;
            return (None, true);
        };
        if self.0.direct_only {
            st.plan = MediaPlan::Direct;
            return (Some(direct), false);
        }
        match st.plan {
            MediaPlan::RelayOnly => (None, true),
            MediaPlan::Direct => (Some(direct), false),
            MediaPlan::Overlap { until, target } => {
                if Instant::now() < until {
                    (Some(direct), true)
                } else {
                    st.plan = if target == Via::Direct {
                        MediaPlan::Direct
                    } else {
                        MediaPlan::RelayOnly
                    };
                    if target == Via::Direct {
                        (Some(direct), false)
                    } else {
                        (None, true)
                    }
                }
            }
        }
    }

    /// 直连通了：从现在起控制通道的每一帧也写进 `control`（本端在直连上开的控制通道），控制数据报也从 `conn` 发；
    /// 画面、声音还在中转上（[`Paths::set_media`]）。返回往直连上写控制帧的任务（直连断了、[`Paths::detach`] 之后结束）
    pub(crate) fn attach(
        &self,
        conn: Connection,
        mut control: SendStream,
        kind: PathKind,
    ) -> impl Future<Output = ()> + Send + 'static {
        let (tx, mut rx) = mpsc::channel::<Bytes>(MIRROR_QUEUE);
        self.0.direct_rx_us.store(0, Ordering::Relaxed);
        *self.0.state.lock().unwrap() = State {
            direct: Some(Direct {
                conn,
                kind,
                control: Some(tx),
            }),
            plan: MediaPlan::RelayOnly,
        };
        async move {
            while let Some(b) = rx.recv().await {
                if control.write_chunk(b).await.is_err() {
                    return;
                }
            }
            let _ = control.finish();
        }
    }

    /// 直连断了：只剩中转，画面、声音也回到中转（零中转模式忽略）
    pub(crate) fn detach(&self) {
        if self.0.direct_only {
            return;
        }
        self.0.direct_rx_us.store(0, Ordering::Relaxed);
        *self.0.state.lock().unwrap() = State::default();
    }

    /// 记录当前直连收到一次经认证的双向活跃信号，防止 Probe 偶发丢包误判断连
    pub(crate) fn note_direct_rx(&self) {
        let now = crate::clock::now_us().max(1);
        self.0.direct_rx_us.store(now, Ordering::Relaxed);
    }

    /// 距最近一次直连双向活跃信号过去了多久（尚无记录时返回 `None`）
    pub(crate) fn direct_rx_age(&self) -> Option<Duration> {
        let last = self.0.direct_rx_us.load(Ordering::Relaxed);
        if last == 0 {
            return None;
        }
        let elapsed_us = crate::clock::now_us().saturating_sub(last);
        Some(Duration::from_micros(elapsed_us))
    }

    /// 画面、声音立即换到 `via` 上（直连没通时只能是中转；零中转模式固定直连）
    pub(crate) fn set_media(&self, via: Via) {
        let mut st = self.0.state.lock().unwrap();
        if self.0.direct_only && st.direct.is_some() {
            st.plan = MediaPlan::Direct;
            return;
        }
        st.plan = if via == Via::Direct && st.direct.is_some() {
            MediaPlan::Direct
        } else {
            MediaPlan::RelayOnly
        };
    }

    /// 进入软切换重叠期：在 `duration` 内同时发直连和中转，结束后自动收敛到 `target`
    #[cfg(test)]
    pub(crate) fn start_overlap(&self, target: Via, duration: Duration) {
        let mut st = self.0.state.lock().unwrap();
        if st.direct.is_some() && !duration.is_zero() {
            st.plan = MediaPlan::Overlap {
                until: Instant::now() + duration,
                target,
            };
        } else {
            st.plan = if target == Via::Direct && st.direct.is_some() {
                MediaPlan::Direct
            } else {
                MediaPlan::RelayOnly
            };
        }
    }

    /// 控制通道的写任务每加密一帧就调用一次（`sealed`：带长度前缀的密文）：
    /// * 直连通着的话从直连也发一份；
    /// * 正处于 Make-Before-Break 中转热迁移窗口的话也镜像到新中转；
    /// 排不下就不发了（主中转上还有一份）。
    pub(crate) fn mirror(&self, sealed: &Bytes) {
        if self.0.direct_only {
            return;
        }
        {
            let mut st = self.0.state.lock().unwrap();
            if let Some(d) = &mut st.direct
                && let Some(c) = &d.control
                && let Err(mpsc::error::TrySendError::Closed(_)) = c.try_send(sealed.clone())
            {
                d.control = None;
            }
        }
        {
            let mut slot = self.0.relay.lock().unwrap();
            if let Some(m) = &mut slot.migrating
                && let Some(c) = &m.control
                && let Err(mpsc::error::TrySendError::Closed(_)) = c.try_send(sealed.clone())
            {
                m.control = None;
            }
        }
    }

    /// 大块（剪贴板）通道在 Make-Before-Break 热迁移重叠期同步镜像到新中转
    pub(crate) fn mirror_bulk(&self, sealed: &Bytes) {
        if self.0.direct_only {
            return;
        }
        let mut slot = self.0.relay.lock().unwrap();
        if let Some(m) = &mut slot.migrating
            && let Some(b) = &m.bulk
            && let Err(mpsc::error::TrySendError::Closed(_)) = b.try_send(sealed.clone())
        {
            m.bulk = None;
        }
    }

    /// 往直连 `conn` 上写画面失败了（画面的写任务已经放弃了它上面的流）：告诉直连任务（[`Paths::broken`]）。
    /// 不是现在这条直连的（之前那条的）不算
    pub(crate) fn report_broken(&self, conn: &Connection) {
        let current = self
            .0
            .state
            .lock()
            .unwrap()
            .direct
            .as_ref()
            .is_some_and(|d| d.conn.stable_id() == conn.stable_id());
        if current {
            self.0.broken.send_modify(|n| *n += 1);
        }
    }

    /// 记录一次本地数据报发送缓冲阻塞（200ms 内达到 3 次自动熔断跨路冗余 5 秒）
    pub(crate) fn record_datagram_stall(&self) {
        self.0.sbd.lock().unwrap().record_stall(Instant::now());
    }

    /// 记录双路健康度（连续 2 个周期双路同步劣化则判定共享瓶颈并熔断跨路冗余）
    pub(crate) fn record_path_health(&self, direct_degraded: bool, relay_degraded: bool) {
        self.0
            .sbd
            .lock()
            .unwrap()
            .record_path_health(direct_degraded, relay_degraded, Instant::now());
    }

    /// 共享瓶颈熔断器是否处于冷却期
    pub(crate) fn sbd_tripped(&self) -> bool {
        self.0.sbd.lock().unwrap().is_tripped(Instant::now())
    }

    /// 当前是否允许通过中转发送跨路径 RS 校验分片（仅直连常态且未触发共享瓶颈熔断时开启）
    pub(crate) fn cross_path_parity_enabled(&self) -> bool {
        if self.0.direct_only {
            return false;
        }
        let st = self.0.state.lock().unwrap();
        matches!(st.plan, MediaPlan::Direct) && st.direct.is_some() && !self.sbd_tripped()
    }

    /// [`Paths::report_broken`] 报告的失败，从现在起（之前报告的不算）
    pub(crate) fn broken(&self) -> watch::Receiver<u64> {
        self.0.broken.subscribe()
    }
}

/// M3 中转热迁移迟滞状态机控制器：
/// * 普通收益切换：必须连续 3 个探测周期新路由得分 `< 0.78×` 且绝对收益 `>= 15ms`，并受最小冷却期约束（默认 20s），彻底防抖动乒乓；
/// * 紧急切换（节点排空 `draining`、丢包 `> 4%` 或节点失联）：绕过冷却期与迟滞计数，立即触发迁移。
#[derive(Debug, Clone)]
pub struct RelayMigrationController {
    config: airhand_proto::relay_fabric::SolverConfig,
    better_streak: u8,
    last_migration: Option<Instant>,
    min_cooldown: Duration,
}

impl Default for RelayMigrationController {
    fn default() -> Self {
        Self {
            config: airhand_proto::relay_fabric::SolverConfig::default(),
            better_streak: 0,
            last_migration: None,
            min_cooldown: Duration::from_secs(20),
        }
    }
}

impl RelayMigrationController {
    pub fn new(
        config: airhand_proto::relay_fabric::SolverConfig,
        min_cooldown: Duration,
    ) -> Self {
        Self {
            config,
            better_streak: 0,
            last_migration: None,
            min_cooldown,
        }
    }

    /// 评估当前周期是否应向协调器请求切换中转节点
    pub fn evaluate(
        &mut self,
        current: airhand_proto::relay_fabric::ScoredRoute,
        best: airhand_proto::relay_fabric::ScoredRoute,
        current_draining: bool,
        current_loss_pct: f64,
        current_dead: bool,
        now: Instant,
    ) -> Option<airhand_proto::relay_fabric::MigrateReason> {
        use airhand_proto::relay_fabric::{MigrateReason, RouteSolver};

        if current_dead {
            self.better_streak = 0;
            self.last_migration = Some(now);
            return Some(MigrateReason::PathLost);
        }

        let in_cooldown = self
            .last_migration
            .is_some_and(|t| now.saturating_duration_since(t) < self.min_cooldown);

        let solver = RouteSolver::new(self.config.clone());
        let qualifies_better = current.route != best.route
            && best.score_ms < current.score_ms * self.config.migrate_ratio
            && (current.score_ms - best.score_ms) >= self.config.migrate_min_gain_ms;
        if qualifies_better {
            self.better_streak = self.better_streak.saturating_add(1);
        } else {
            self.better_streak = 0;
        }

        let decision = solver.evaluate_migration(
            current,
            best,
            current_draining,
            current_loss_pct,
            self.better_streak,
        );

        match decision {
            Some(reason @ (MigrateReason::Draining | MigrateReason::Degraded)) => {
                self.better_streak = 0;
                self.last_migration = Some(now);
                Some(reason)
            }
            Some(MigrateReason::BetterRoute) if !in_cooldown => {
                self.better_streak = 0;
                self.last_migration = Some(now);
                Some(MigrateReason::BetterRoute)
            }
            _ => None,
        }
    }

    pub fn streak(&self) -> u8 {
        self.better_streak
    }
}

/// 发控制数据报（`airhand_proto::datagram::CONTROL`）：加密之后从两条路或者指定的一条路发出去。丢了就丢了
#[derive(Clone)]
pub struct DatagramSender(Arc<Datagrams>);

struct Datagrams {
    session_id: u64,
    paths: Paths,
    sealer: Mutex<Sealer>,
}

impl DatagramSender {
    /// `sealer`：`Secured::datagrams` 的发送端
    pub fn new(session_id: u64, paths: Paths, sealer: Sealer) -> Self {
        Self(Arc::new(Datagrams {
            session_id,
            paths,
            sealer: Mutex::new(sealer),
        }))
    }

    /// 两条路都发**同一份**（同一个计数，对方的重放窗口挡掉后到的那份）：总是走更快的那条。Ping、Pong、画面确认用它
    pub fn send<T: Encode<()>>(&self, msg: &T) {
        if let Some(packet) = self.seal(msg) {
            self.0.paths.send_datagram(packet);
        }
    }

    /// 只发在 `via` 这条路上（探测、回声：量的就是这条路）。直连没通时什么也不发
    pub fn send_on<T: Encode<()>>(&self, via: Via, msg: &T) {
        let paths = &self.0.paths;
        let target = match via {
            Via::Relay => {
                if paths.is_direct_only() {
                    return;
                }
                paths.relay()
            }
            Via::Direct => match paths.direct() {
                Some(conn) => conn,
                None => return,
            },
        };
        if let Some(d) = self.seal(msg) {
            let _ = target.send_datagram(d);
        }
    }

    fn seal<T: Encode<()>>(&self, msg: &T) -> Option<Bytes> {
        let d = &self.0;
        let sealed = d.sealer.lock().unwrap().seal_control(d.session_id, msg);
        sealed
            .inspect_err(|e| debug!("can't seal a control datagram: {e:#}"))
            .ok()
            .map(Bytes::from)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::quic_pair;

    #[tokio::test]
    async fn direct_only_datagrams_arrive_once() {
        let (direct, peer) = quic_pair().await;
        let paths = Paths::new_direct_only(direct);
        assert!(paths.additional_direct().is_none());
        for packet in [b"one", b"two"] {
            paths.send_datagram(Bytes::from_static(packet));
        }
        for packet in [b"one", b"two"] {
            let got = tokio::time::timeout(Duration::from_secs(1), peer.read_datagram())
                .await
                .unwrap()
                .unwrap();
            assert_eq!(got.as_ref(), packet);
        }
    }

    #[tokio::test]
    async fn overlap_mirrors_then_converges_to_target() {
        let (relay, _) = quic_pair().await;
        let (direct, _) = quic_pair().await;
        let ctl = direct.open_uni().await.unwrap();
        let paths = Paths::new(relay);
        let _task = paths.attach(direct, ctl, PathKind::Lan);
        assert_eq!(paths.direct_path_kind(), PathKind::Lan);

        assert!(paths.media_plan().0.is_none());
        assert!(paths.media_plan().1);

        paths.start_overlap(Via::Direct, Duration::from_millis(40));
        let (d, r) = paths.media_plan();
        assert!(d.is_some() && r, "during overlap both direct and relay should be active");

        tokio::time::sleep(Duration::from_millis(55)).await;
        let (d, r) = paths.media_plan();
        assert!(d.is_some() && !r, "after overlap expires should converge to Direct only");

        paths.start_overlap(Via::Relay, Duration::from_millis(40));
        let (d, r) = paths.media_plan();
        assert!(d.is_some() && r);

        tokio::time::sleep(Duration::from_millis(55)).await;
        let (d, r) = paths.media_plan();
        assert!(d.is_none() && r, "after overlap expires should converge to Relay only");
    }

    #[test]
    fn sbd_fuse_trips_on_stalls_and_simultaneous_degradation() {
        let mut fuse = SbdFuse::default();
        let t0 = Instant::now();
        assert!(!fuse.is_tripped(t0));

        fuse.record_stall(t0);
        fuse.record_stall(t0 + Duration::from_millis(20));
        assert!(!fuse.is_tripped(t0 + Duration::from_millis(20)));
        fuse.record_stall(t0 + Duration::from_millis(40));
        assert!(fuse.is_tripped(t0 + Duration::from_millis(40)));
        assert!(!fuse.is_tripped(t0 + Duration::from_secs(6)));

        let t1 = t0 + Duration::from_secs(10);
        fuse.record_path_health(true, false, t1);
        assert!(!fuse.is_tripped(t1));
        fuse.record_path_health(true, true, t1 + Duration::from_millis(100));
        assert!(!fuse.is_tripped(t1 + Duration::from_millis(100)));
        fuse.record_path_health(true, true, t1 + Duration::from_millis(200));
        assert!(fuse.is_tripped(t1 + Duration::from_millis(200)));
        // 连续第二次熔断应指数退避至 15s（t1 + 10s 仍在冷却期）
        assert!(fuse.is_tripped(t1 + Duration::from_secs(10)));
        assert!(!fuse.is_tripped(t1 + Duration::from_secs(16)));

        // 单侧中转劣化（如小水管 VPS 被跨路校验片打慢，直连仍正常）也必须触发熔断
        let t2 = t1 + Duration::from_secs(20);
        fuse.record_path_health(false, true, t2);
        assert!(!fuse.is_tripped(t2));
        fuse.record_path_health(false, true, t2 + Duration::from_millis(100));
        assert!(fuse.is_tripped(t2 + Duration::from_millis(100)));
    }

    #[tokio::test]
    async fn make_before_break_relay_migration_mirrors_commits_and_rolls_back() {
        let (relay_a, peer_a) = quic_pair().await;
        let (relay_b, peer_b) = quic_pair().await;
        let (relay_c, _peer_c) = quic_pair().await;
        let paths = Paths::new(relay_a.clone());
        paths.set_active_relay_id(1);
        assert_eq!(paths.relay_epoch(), 0);
        assert_eq!(paths.active_relay_id(), 1);
        assert!(!paths.is_migrating());

        // 拒绝非单调递增 epoch（0 <= 0）
        let ctl_bad = relay_c.open_uni().await.unwrap();
        assert!(
            paths
                .begin_relay_migration(relay_c.clone(), 2, 0, ctl_bad, Duration::from_millis(300))
                .is_none()
        );

        // 启动 Make-Before-Break 热迁移至 epoch=1（节点 2）
        let ctl_b = relay_b.open_uni().await.unwrap();
        let mirror_task = tokio::spawn(
            paths
                .begin_relay_migration(relay_b.clone(), 2, 1, ctl_b, Duration::from_millis(300))
                .unwrap(),
        );
        assert!(paths.is_migrating());
        assert_eq!(
            paths.migrating_relay().unwrap().stable_id(),
            relay_b.stable_id()
        );

        // 重叠期内：数据报与控制帧同时发往旧中转 A 和新中转 B
        paths.send_datagram(Bytes::from_static(b"mbb-dgram"));
        let got_a = tokio::time::timeout(Duration::from_secs(1), peer_a.read_datagram())
            .await
            .unwrap()
            .unwrap();
        let got_b = tokio::time::timeout(Duration::from_secs(1), peer_b.read_datagram())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(got_a.as_ref(), b"mbb-dgram");
        assert_eq!(got_b.as_ref(), b"mbb-dgram");

        paths.mirror(&Bytes::from_static(b"mbb-ctrl"));
        let mut peer_b_ctl = tokio::time::timeout(Duration::from_secs(1), peer_b.accept_uni())
            .await
            .unwrap()
            .unwrap();
        let mut buf = [0u8; 8];
        tokio::time::timeout(Duration::from_secs(1), peer_b_ctl.read_exact(&mut buf))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(&buf, b"mbb-ctrl");

        // 原子提交：active 切换至 relay_b，返回旧连接 relay_a；控制流句柄提升为活跃控制流继续承载后续帧
        let old = paths.commit_relay_migration(1).unwrap();
        assert_eq!(old.stable_id(), relay_a.stable_id());
        assert_eq!(paths.relay().stable_id(), relay_b.stable_id());
        assert_eq!(paths.active_relay_id(), 2);
        assert_eq!(paths.relay_epoch(), 1);
        assert!(!paths.is_migrating());
        paths
            .active_control_tx()
            .expect("promoted active control sender")
            .send(Bytes::from_static(b"post-mbb"))
            .await
            .unwrap();
        let mut buf2 = [0u8; 8];
        tokio::time::timeout(Duration::from_secs(1), peer_b_ctl.read_exact(&mut buf2))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(&buf2, b"post-mbb");
        paths.finish_active_control();
        let _ = mirror_task.await;

        // 再次发起向 C（epoch=2）的迁移但主动静默回滚：active 必须稳如磐石仍为 B
        let ctl_c = relay_c.open_uni().await.unwrap();
        let _t_c = tokio::spawn(
            paths
                .begin_relay_migration(relay_c, 3, 2, ctl_c, Duration::from_millis(300))
                .unwrap(),
        );
        assert!(paths.is_migrating());
        assert!(paths.rollback_relay_migration(2));
        assert!(!paths.is_migrating());
        assert_eq!(paths.relay().stable_id(), relay_b.stable_id());
        assert_eq!(paths.relay_epoch(), 1);
    }

    #[test]
    fn migration_controller_hysteresis_and_urgent_override() {
        use airhand_proto::relay_fabric::{MigrateReason, RelayRoute, ScoredRoute};

        let mut ctl = RelayMigrationController::default();
        let t0 = Instant::now();
        let mk = |id: u16, score_ms: f64| ScoredRoute {
            route: RelayRoute::SingleHop { relay_id: id },
            score_ms,
            estimated_rtt_ms: score_ms,
            headroom_mbps: 500.0,
        };

        // 收益显著（100ms -> 60ms），需要连续 3 个采样周期才触发 BetterRoute
        assert_eq!(ctl.evaluate(mk(1, 100.0), mk(2, 60.0), false, 0.0, false, t0), None);
        assert_eq!(ctl.streak(), 1);
        assert_eq!(
            ctl.evaluate(mk(1, 100.0), mk(2, 60.0), false, 0.0, false, t0 + Duration::from_secs(2)),
            None
        );
        assert_eq!(ctl.streak(), 2);
        assert_eq!(
            ctl.evaluate(mk(1, 100.0), mk(2, 60.0), false, 0.0, false, t0 + Duration::from_secs(4)),
            Some(MigrateReason::BetterRoute)
        );

        // 冷却期（20s）内即使连续 3 次也不再频繁乒乓切换
        for i in 1..=4 {
            assert_eq!(
                ctl.evaluate(
                    mk(1, 100.0),
                    mk(2, 50.0),
                    false,
                    0.0,
                    false,
                    t0 + Duration::from_secs(4 + i),
                ),
                None
            );
        }

        // 但紧急事件（节点排空 / 高丢包 / 失联）必须立即绕过冷却期触发迁移
        assert_eq!(
            ctl.evaluate(
                mk(1, 100.0),
                mk(2, 95.0),
                true,
                0.0,
                false,
                t0 + Duration::from_secs(10),
            ),
            Some(MigrateReason::Draining)
        );
        assert_eq!(
            ctl.evaluate(
                mk(1, 100.0),
                mk(2, 95.0),
                false,
                5.0,
                false,
                t0 + Duration::from_secs(11),
            ),
            Some(MigrateReason::Degraded)
        );
        assert_eq!(
            ctl.evaluate(
                mk(1, 100.0),
                mk(2, 95.0),
                false,
                0.0,
                true,
                t0 + Duration::from_secs(12),
            ),
            Some(MigrateReason::PathLost)
        );
    }
}
