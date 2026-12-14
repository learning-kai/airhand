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

struct Shared {
    relay: Connection,
    direct_only: bool,
    state: Mutex<State>,
    sbd: Mutex<SbdFuse>,
    /// 往现在这条直连上写画面失败了几次（[`Paths::report_broken`]）
    broken: watch::Sender<u64>,
    /// 最近一次在直连上收到经认证的双向活跃信号（`Echo` 或推进序号的 `Ack`）的单调时刻（微秒，0 表示尚无）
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
    /// 本端在直连上开的控制通道（的写任务）；写任务不在了就是 `None`，直连上不再发控制帧
    control: Option<mpsc::Sender<Bytes>>,
}

impl Paths {
    /// 只有中转（直连通了由直连任务接上，[`Paths::attach`]）
    pub fn new(relay: Connection) -> Self {
        Self(Arc::new(Shared {
            relay,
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
            relay: conn,
            direct_only: true,
            state: Mutex::new(State {
                direct: Some(Direct {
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
        self.direct()
            .map_or(PathKind::Relay, |d| classify_peer(d.remote_address()))
    }

    /// 采集当前会话的真实直连路径遥测：`(path_kind, rtt_ms, loss_pct_x100, direct_total_bytes)`。
    /// 仅当直连通道已建立且媒体计划正在使用直连时返回非 Relay 类型。
    pub fn direct_telemetry(&self) -> (PathKind, u32, u16, u64) {
        let st = self.0.state.lock().unwrap();
        let using_direct = matches!(
            st.plan,
            MediaPlan::Direct | MediaPlan::Overlap { target: Via::Direct, .. }
        );
        if using_direct && let Some(d) = st.direct.as_ref() {
            let kind = classify_peer(d.conn.remote_address());
            let rtt_ms = d.conn.rtt().as_millis().min(u32::MAX as u128) as u32;
            let stats = d.conn.stats();
            let sent = stats.path.sent_packets;
            let lost = stats.path.lost_packets;
            let loss_x100 = if sent > 0 {
                ((lost as u128 * 10_000) / (sent as u128)).min(10_000) as u16
            } else {
                0
            };
            let bytes = stats.udp_tx.bytes.saturating_add(stats.udp_rx.bytes);
            return (kind, rtt_ms, loss_x100, bytes);
        }
        (PathKind::Relay, 0, 0, 0)
    }

    pub fn relay(&self) -> &Connection {
        &self.0.relay
    }

    /// 通着的直连
    pub fn direct(&self) -> Option<Connection> {
        let st = self.0.state.lock().unwrap();
        st.direct.as_ref().map(|d| d.conn.clone())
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
    ) -> impl Future<Output = ()> + Send + 'static {
        let (tx, mut rx) = mpsc::channel::<Bytes>(MIRROR_QUEUE);
        self.0.direct_rx_us.store(0, Ordering::Relaxed);
        *self.0.state.lock().unwrap() = State {
            direct: Some(Direct {
                conn,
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

    /// 记录当前直连收到一次经认证的双向活跃信号（`Echo` 或推进序号的 `Ack`），防止 `Probe` 偶发丢包误判断连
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

    /// 控制通道的写任务每加密一帧就调用一次（`sealed`：带长度前缀的密文）：直连通着的话也从直连发一份。
    /// 直连上排不下就不发了（中转上还有一份）
    pub(crate) fn mirror(&self, sealed: &Bytes) {
        if self.0.direct_only {
            return;
        }
        let mut st = self.0.state.lock().unwrap();
        let Some(d) = &mut st.direct else { return };
        if let Some(c) = &d.control
            && let Err(mpsc::error::TrySendError::Closed(_)) = c.try_send(sealed.clone())
        {
            d.control = None;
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
        let Some(d) = self.seal(msg) else { return };
        if self.0.paths.is_direct_only() {
            if let Some(direct) = self.0.paths.direct()
                && let Err(e) = direct.send_datagram(d)
            {
                debug!("dropped a control datagram: {e}");
            }
            return;
        }
        if let Some(direct) = self.0.paths.direct() {
            let _ = direct.send_datagram(d.clone());
        }
        if let Err(e) = self.0.paths.relay().send_datagram(d) {
            debug!("dropped a control datagram: {e}");
        }
    }

    /// 只发在 `via` 这条路上（探测、回声：量的就是这条路）。直连没通时什么也不发
    pub fn send_on<T: Encode<()>>(&self, via: Via, msg: &T) {
        let paths = &self.0.paths;
        let direct = match via {
            Via::Relay => {
                if paths.is_direct_only() {
                    return;
                }
                None
            }
            Via::Direct => match paths.direct() {
                Some(conn) => Some(conn),
                None => return,
            },
        };
        if let Some(d) = self.seal(msg) {
            let _ = direct.as_ref().unwrap_or(paths.relay()).send_datagram(d);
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
    async fn overlap_mirrors_then_converges_to_target() {
        let (relay, _) = quic_pair().await;
        let (direct, _) = quic_pair().await;
        let ctl = direct.open_uni().await.unwrap();
        let paths = Paths::new(relay);
        let _task = paths.attach(direct, ctl);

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
}
