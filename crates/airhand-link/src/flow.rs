//! 被控端的在途控制和码率控制（桌面版和 Android 共用）。帧序号属于会话，不属于某个编码器或显示器：
//! 重建编码管线时接着用同一个 [`Flow`]。
//!
//! 端到端的拥塞控制只能在这里做：中转把 QUIC 连接拆成了两段，两段的拥塞控制各管各的。
//!
//! 控制端每收到一帧都确认（累积确认，几帧连着到时只确认最后一帧），确认里带着这一帧的**到达时刻**
//! （控制端的时钟，见 `ControllerDatagram::Ack`）：它的第一个字节到达和前一帧交出去这两个时刻里
//! 晚的那个（`crate::merge` 的"到达时刻"），也就是以前画面是一条有序流时读到这一帧开头的时刻。前面的帧在等重传时，
//! 后面的帧即使早就到了也算晚到：丢包等重传也算成排队（见下面的"到达时刻"）。从确认里知道三件事：
//!
//! * **往返时延**：发出到收到确认，含界面那一段（IPC、8 ms 的确认合并）。基础 RTT 是最近 [`MIN_RTT_WINDOW`]
//!   里的最小值（单调队列实现的滑动窗口最小值）；
//! * **排队时延**（[`FlowState::queue_delay`]）：到达时刻减去本端的发送时刻，是单向时延加上两边时钟之差（常数），
//!   再减去它最近 [`MIN_RTT_WINDOW`] 里的最小值，就是这一帧在路上多排了多久的队（本端 QUIC 的发送缓冲、中转、
//!   瓶颈链路的缓冲区，以及等前面的帧重传）。不含界面那一段、确认回来的路，也不含这一帧自己要传多久；
//! * **带宽**：两次确认之间控制端收到了多少字节。只有这一帧发出时前面的还没传完（它排的队比两次到达的间隔还长），
//!   这段时间链路才一直在忙，算出来的才是带宽；不然只是编码器出了多少。
//!
//! **码率**（[`FlowState::bitrate_kbps`]，编码器每帧取一次）随每次确认调整：
//!
//! * 最近 [`STANDING`] 次确认排的队都超过 [`QUEUE_HIGH_MS`]（取最小值，偶尔一帧慢不算），或者排着队、在途字节又已经
//!   挡住了要发的帧（在途字节把队压在门槛以下，码率却比带宽高，只好跳帧）：降到排队期间带宽的 85%，
//!   至少降 10%（量不出带宽时降 20%）。降了之后等一个往返加上排着的队再看：正在消下去就接着等；
//!   降了两次还是不见少，说明不是我们发多了（换了路由、别的下载占着路由器的缓冲区），以现在的单向时延为新的基准；
//! * 不排队（低于 [`QUEUE_LOW_MS`]），编码器也确实用到了估计值的一半以上：每秒约加 15%，接近上次拥塞时的带宽时
//!   每秒约 4%，不超过画质设置里的码率。画面静止、编码器用不了那么多时不加：没有证据说明网络撑得住；
//! * 估计值变化 5% 以上才交给编码器，不用每帧都重新配置编码器。
//!
//! **到达时刻**：只看排队，看不见不排队、直接丢包的网络。公网上（尤其家宽的上行）大流量的 UDP 常被限速
//! （令牌桶，超了就丢），这时只看每一帧自己什么时候开始到，码率一直顶在上限，一直丢、一直等重传：在一条被限到
//! 5 Mbps 的路上（往返 40 ms、上限 8 Mbps），帧的延迟从 35 ms 涨到 93 ms，帧率从 48 掉到 34。所以到达时刻含着等前面的帧
//! 重传（见上），丢包马上就体现成排队、码率马上降下来，和以前一条有序流时一样。代价是丢包多、带宽却够用时码率
//! 也降得多（随机丢 1% 时降到两成左右）：延迟优先。
//!
//! 每路控制端定时报告收完和停顿的帧数。被控端根据近期帧大小估计每帧的数据包数，换算为丢包率。
//! 超过 [`LOSS_HIGH`] 时每秒最多降一次。
//! * 超过 [`LOSS_LOW`]：不再往上加；
//! * 更少：不管。
//!
//! 关闭自适应时编码器使用设置的码率。在途窗口继续按链路估计限流。
//! 网络跟不上时少发几帧，不让延迟越积越多。
//!
//! **在途字节**（已发送、未确认）不超过 码率 × (基础 RTT + [`QUEUE_ALLOWANCE_MS`])：码率估高了、带宽突然掉了，
//! 网络里最多也只积压这么久的数据；编码器等着，等到了就编最新的画面。没有在途的帧时总能发一帧，关键帧再大也不会卡住。
//! 另外最多 [`MAX_WINDOW`] 帧、[`MAX_INFLIGHT_BYTES`] 字节：中转往控制端的连接上所有会话共用一个发送窗口，
//! 画面占满了它，同一连接上的 Bye 也写不进去。
//!
//! **换路**（中转 ⇄ 直连，见 `crate::direct`，[`FlowState::path_changed`]）：新的路时延不一样，基础 RTT、
//! 最小单向时延从头量（不然换到慢一点的路会被当成排队、白白降码率），换路之前发出的帧确认回来时不算样本
//! （它们走的是旧路）；码率的估计接着用。
//! 直连断了换回中转时，断在直连上的帧永远不会确认了：不再算在途，编码器马上能发下一帧（关键帧）。
//!
//! **等不到的帧**（帧流，控制端发了 `ControllerDatagram::Lost`，见 [`FlowState::lost`]）：控制端解到的最后一帧之后、
//! 在途的帧都作废，不再算在途（确认不会来了，它们的流也被放弃了）；下一帧怎么编见 [`crate::refs`]。
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

use airhand_proto::session::{QualitySettings, VideoReport};

use crate::lanes::Via;
use crate::refs::{LtrReport, Plan, Refs};

/// 在途帧数的上限（Android 的画面队列、控制端记到达时刻的环形缓冲都按它定大小）
pub const MAX_WINDOW: u32 = 32;
/// 在途字节的上限，与码率、RTT 无关（8 MiB 足以支撑 150–200 Mbps 超高码率与 2K/4K 关键帧突发）
pub const MAX_INFLIGHT_BYTES: usize = 8 * 1024 * 1024;
/// 控制心跳正常也不能永久占着未确认的视频；超过期限由会话关闭并重连。
pub const ACK_TIMEOUT: Duration = Duration::from_secs(20);
/// 基础 RTT、最小单向时延取这么长时间里的最小样本
pub const MIN_RTT_WINDOW: Duration = Duration::from_secs(10);
/// 在途字节按 基础 RTT 加上这么久 算：网络里最多排这么久的队（毫秒）
pub const QUEUE_ALLOWANCE_MS: f64 = 50.0;
/// 排队超过这么久算拥塞（毫秒）。比 [`QUEUE_ALLOWANCE_MS`] 小：在途字节卡住之前先降码率
pub const QUEUE_HIGH_MS: f64 = 30.0;
/// 排队少于这么久算通畅（毫秒）
pub const QUEUE_LOW_MS: f64 = 10.0;
/// 看最近这么多次确认排的队
pub const STANDING: usize = 3;
/// 还没有 RTT 样本时按这么多算（毫秒）
const DEFAULT_RTT_MS: f64 = 100.0;
/// 在途字节至少允许这么多
const MIN_WINDOW_BYTES: usize = 16 * 1024;
/// 编码器用了多少码率看最近这么久（控制端的时钟，微秒）；中间空了这么久（画面静止）就从头算
const RATE_SPAN_US: u64 = 1_000_000;
/// 至少这么长（微秒）才算得出编码器用了多少码率（短促滚屏也能很快采样恢复）
const MIN_RATE_SPAN_US: u64 = 30_000;
/// 丢包率超过这么多：降码率（见模块说明的"丢包"）
pub const LOSS_HIGH: f64 = 0.10;
/// 丢包率超过这么多：不再加码率
pub const LOSS_LOW: f64 = 0.02;
/// Keep the adaptive floor tied to a low-bandwidth quality tier even at high targets.
const ADAPTIVE_FLOOR_TARGET_MAX_KBPS: u32 = 6_000;
/// 因为丢包降码率至少隔这么久：报告里的丢包率是最近一秒的，同一段丢包不能降好几次
pub const LOSS_CUT_EVERY: Duration = Duration::from_secs(1);
/// 丢包率这么久没更新就不算数了（画面停着时控制端不报告）
const LOSS_TTL: Duration = Duration::from_secs(3);
/// 历史拥塞容量上限过期时间：避免短暂拥塞或抖动把恢复速度永久锁死在 8%–12%/s
const CAPACITY_TTL: Duration = Duration::from_secs(6);
/// 距离上次真实拥塞/丢包降码率超过此时间且无排队时，启用高恢复斜率以加速偶尔短滚屏回升
const CLEAN_RECOVERY_AFTER: Duration = Duration::from_secs(5);
/// 建连 / 换路冷启动缓启动起始封顶码率（kbps）与爬升时长
const WARM_START_RELAY_KBPS: u32 = 5_000;
const WARM_START_DIRECT_KBPS: u32 = 8_000;
const WARM_START_LAN_KBPS: u32 = 20_000;
const RELAY_FALLBACK_START_KBPS: u32 = 4_000;
const RELAY_FALLBACK_MAX_KBPS: f64 = 6_000.0;
const WARM_START_INIT: Duration = Duration::from_millis(2500);
const WARM_START_DIRECT: Duration = Duration::from_millis(2500);
const WARM_START_LAN: Duration = Duration::from_millis(800);
const WARM_START_RELAY_FALLBACK: Duration = Duration::from_millis(3500);

fn initial_warm_cap(via: Via) -> u32 {
    match via {
        Via::Relay => WARM_START_RELAY_KBPS,
        Via::Direct => WARM_START_DIRECT_KBPS,
    }
}

/// 缓启动向硬件编码器下发码率步进的最小间隔与步幅比例
const WARM_STEP_INTERVAL: Duration = Duration::from_millis(250);
const WARM_STEP_PCT: u32 = 15;
const WARM_STEP_MIN_KBPS: u32 = 500;

/// 拥塞感知、由真实 ACK 驱动的冷启动缓启动状态
#[derive(Debug, Clone, Copy)]
struct WarmStart {
    start_kbps: u32,
    current_kbps: f64,
    applied_kbps: u32,
    last_step: Option<Instant>,
    last_applied: Option<Instant>,
    duration: Duration,
    acks: u8,
}

impl WarmStart {
    fn new(start_kbps: u32, duration: Duration) -> Self {
        Self {
            start_kbps,
            current_kbps: start_kbps as f64,
            applied_kbps: start_kbps,
            last_step: None,
            last_applied: None,
            duration,
            acks: 0,
        }
    }

    fn advance(&mut self, target_kbps: u32, now: Instant) -> bool {
        if target_kbps <= self.start_kbps {
            self.applied_kbps = target_kbps;
            return true;
        }
        if self.acks < 2 {
            self.last_step = Some(now);
            return false;
        }
        let dt = self.last_step.map_or(0.0, |t| {
            now.saturating_duration_since(t).as_secs_f64().min(0.25)
        });
        self.last_step = Some(now);
        let ratio = (target_kbps as f64 / self.start_kbps.max(1) as f64).max(1.0);
        let frac = (dt / self.duration.as_secs_f64().max(0.05)).clamp(0.0, 1.0);
        self.current_kbps = (self.current_kbps * ratio.powf(frac)).min(target_kbps as f64);
        let done = self.current_kbps >= target_kbps as f64 * 0.995;
        if done {
            self.applied_kbps = target_kbps;
            self.last_applied = Some(now);
        } else {
            let rounded = self.current_kbps.round() as u32;
            let step_floor =
                (self.applied_kbps / (100 / WARM_STEP_PCT).max(1)).max(WARM_STEP_MIN_KBPS);
            let due = self
                .last_applied
                .is_none_or(|t| now.saturating_duration_since(t) >= WARM_STEP_INTERVAL);
            if due && rounded >= self.applied_kbps.saturating_add(step_floor) {
                self.applied_kbps = rounded.min(target_kbps);
                self.last_applied = Some(now);
            }
        }
        done
    }
}

/// `kbps` 的码率、`fps` 的帧率下平均一帧多少字节
pub fn frame_bytes(kbps: u32, fps: u8) -> usize {
    kbps as usize * 125 / fps.max(1) as usize
}

/// 最近 [`MIN_RTT_WINDOW`] 里的最小值：样本按时间排列、值严格递增，队头就是窗口里的最小值。
/// 窗口里只有一个样本时即使过了期也留着（画面静止时不发帧，没有新样本）
#[derive(Debug, Default)]
pub(crate) struct WindowMin(VecDeque<(f64, Instant)>);

impl WindowMin {
    pub(crate) fn push(&mut self, v: f64, now: Instant) {
        while self.0.back().is_some_and(|&(x, _)| x >= v) {
            self.0.pop_back();
        }
        self.0.push_back((v, now));
        while self.0.len() > 1
            && self
                .0
                .front()
                .is_some_and(|&(_, t)| now.duration_since(t) > MIN_RTT_WINDOW)
        {
            self.0.pop_front();
        }
    }

    pub(crate) fn get(&self) -> Option<f64> {
        self.0.front().map(|&(v, _)| v)
    }
}

/// 发出去、还没确认的一帧
#[derive(Debug, Clone, Copy)]
struct Sent {
    seq: u32,
    at: Instant,
    bytes: usize,
    /// 在它之前一共发了多少字节
    before: u64,
}

/// 一次带着到达时刻的确认
#[derive(Debug, Clone, Copy)]
struct Sample {
    /// 这一帧的到达时刻（控制端的时钟，微秒，见模块说明）
    arrived: u64,
    /// 在它之前一共发了多少字节：流是有序的，到这个时刻控制端已经收到了这么多
    before: u64,
    /// 它排了多久的队（毫秒）
    queue: f64,
}

#[derive(Debug)]
pub struct FlowState {
    sent: u32,
    acked: u32,
    pending: VecDeque<Sent>,
    pending_bytes: usize,
    /// 一共发了多少字节
    total: u64,
    srtt_ms: f64,
    min_rtt: WindowMin,
    /// 把发送时刻换成毫秒的起点（和控制端的到达时刻相减）
    epoch: Instant,
    /// 单向时延（到达时刻 − 发送时刻，含两边时钟之差，毫秒）的最小值
    min_owd: WindowMin,
    /// 最近的确认（[`RATE_SPAN_US`] 之内）
    samples: VecDeque<Sample>,
    rate: Rate,
    /// 编码器用估计的码率（不然用画质设置里的）
    adaptive: bool,
    /// 上次调码率以来，在途字节挡住过要发的帧（[`FlowState::note_blocked`]）
    blocked: bool,
    /// 换了路（[`FlowState::path_changed`]）：这一帧和之前发的走的是旧路，确认时不算时延样本
    old_path: Option<u32>,
    /// 每一帧参考哪一帧、等不到帧时怎么恢复（见 [`crate::refs`]）
    refs: Refs,
    /// 每帧的估计包数和上一个报告，用于从帧停顿率估计丢包。
    packets_per_frame: f64,
    last_report: Option<(Instant, VideoReport)>,
    /// `datagram::VIDEO_FEC` 平滑原始分片丢包率（供发送端自适应 FEC 冗余率使用）
    raw_loss_rate: f64,
    /// 最近一次发生超时驱逐后尚未消费的关键帧恢复标记
    pruned_need_key: bool,
    /// 连续未收到真实 ACK 的起始时刻（独立于单帧租约驱逐，保证 20s 会话级 ack_stalled 兜底有效）
    stalled_since: Option<Instant>,
    /// 建连 / 换路冷启动缓启动窗口（由真实 ACK 与链路拥塞信号共同驱动）
    warm_start: Option<WarmStart>,
    /// 当前媒体发送路径与分路径带宽记忆 `[Relay, Direct]`，防止中转与直连互相污染码率估计
    current_path: Via,
    saved_rates: [Option<(f64, Option<f64>)>; 2],
    /// 上一次到达样本的原始单向时延与平滑抖动（毫秒），用于连续自适应排队阈值
    last_owd_ms: Option<f64>,
    owd_jitter_ms: f64,
    /// 最近一次完整的常驻排队时延（毫秒），供丢包归因 FEC 查询
    last_standing_ms: f64,
}

impl Default for FlowState {
    fn default() -> Self {
        Self {
            sent: 0,
            acked: 0,
            pending: VecDeque::new(),
            pending_bytes: 0,
            total: 0,
            srtt_ms: 0.0,
            min_rtt: WindowMin::default(),
            epoch: Instant::now(),
            min_owd: WindowMin::default(),
            samples: VecDeque::new(),
            rate: Rate::new(QualitySettings::default().bitrate_kbps),
            adaptive: true,
            blocked: false,
            old_path: None,
            refs: Refs::default(),
            packets_per_frame: 1.0,
            last_report: None,
            raw_loss_rate: 0.0,
            pruned_need_key: false,
            stalled_since: None,
            warm_start: None,
            current_path: Via::Relay,
            saved_rates: [None, None],
            last_owd_ms: None,
            owd_jitter_ms: 0.0,
            last_standing_ms: 0.0,
        }
    }
}

impl FlowState {
    pub fn on_sent(&mut self, seq: u32, bytes: usize) {
        self.on_sent_at(seq, bytes, Instant::now());
    }

    fn on_sent_at(&mut self, seq: u32, bytes: usize, now: Instant) {
        // 约 1200 字节有效载荷一个 QUIC 包，使用平滑值以减小关键帧的影响。
        self.packets_per_frame =
            0.9 * self.packets_per_frame + 0.1 * bytes.div_ceil(1200).max(1) as f64;
        // Android shares a sequence across subscribers, so skipped numbers are
        // not in-flight frames. Never use sent - acked as the queue length.
        if self.pending.is_empty() {
            self.acked = seq.wrapping_sub(1);
        }
        self.sent = seq;
        self.pending.push_back(Sent {
            seq,
            at: now,
            bytes,
            before: self.total,
        });
        self.pending_bytes += bytes;
        self.total += bytes as u64;
        if self.stalled_since.is_none() {
            self.stalled_since = Some(now);
        }
    }

    /// 控制端确认到了第 `seq` 帧（累积）。`arrived`：这一帧的到达时刻（控制端的时钟，微秒，见模块说明）
    pub fn on_ack(&mut self, seq: u32, arrived: Option<u64>) {
        self.on_ack_at(seq, arrived, Instant::now());
    }

    fn on_ack_at(&mut self, seq: u32, arrived: Option<u64>, now: Instant) {
        if seq.wrapping_sub(self.acked) as i32 <= 0 || seq.wrapping_sub(self.sent) as i32 > 0 {
            return;
        }
        self.acked = seq;
        self.refs.acked(seq);
        let mut acked = None;
        while let Some(&f) = self.pending.front() {
            if f.seq.wrapping_sub(seq) as i32 > 0 {
                break;
            }
            self.pending.pop_front();
            self.pending_bytes -= f.bytes;
            if f.seq == seq {
                acked = Some(f);
            }
        }
        self.stalled_since = if self.pending.is_empty() {
            None
        } else {
            Some(now)
        };
        let Some(f) = acked else { return };
        // 旧路上发的帧：时延是旧路的，不能拿来当新路的基准
        if let Some(last) = self.old_path {
            if f.seq.wrapping_sub(last) as i32 <= 0 {
                return;
            }
            self.old_path = None;
        }
        let rtt = now.saturating_duration_since(f.at).as_secs_f64() * 1000.0;
        if let Some(w) = self.warm_start.as_mut() {
            w.acks = w.acks.saturating_add(1);
        }
        self.srtt_ms = if self.srtt_ms == 0.0 {
            rtt
        } else {
            self.srtt_ms * 0.875 + rtt * 0.125
        };
        self.min_rtt.push(rtt, now);
        if let Some(arrived) = arrived {
            self.on_arrival(f, arrived, now);
        } else if let Some(mut w) = self.warm_start {
            if !self.rate.lossy(now) {
                let done = w.advance(self.rate.target, now);
                self.warm_start = if done || self.rate.estimate <= w.current_kbps {
                    None
                } else {
                    Some(w)
                };
            } else {
                w.last_step = Some(now);
                self.warm_start = Some(w);
            }
        }
    }

    fn on_arrival(&mut self, f: Sent, arrived: u64, now: Instant) {
        let sent = f.at.saturating_duration_since(self.epoch).as_secs_f64() * 1000.0;
        let owd = arrived as f64 / 1000.0 - sent;
        if let Some(prev) = self.last_owd_ms {
            // 仅将中小幅包间波动纳入环境抖动估计，避免丢包重传或拥塞尖峰反过来抬高拥塞阈值
            let delta = (owd - prev).abs().min(20.0);
            self.owd_jitter_ms = self.owd_jitter_ms * 0.875 + delta * 0.125;
        }
        self.last_owd_ms = Some(owd);
        self.min_owd.push(owd, now);
        let queue = owd - self.min_owd.get().unwrap_or(owd);
        // 中间空了很久（画面静止）：之前的样本和现在接不上
        if self
            .samples
            .back()
            .is_some_and(|s| arrived.saturating_sub(s.arrived) > RATE_SPAN_US)
        {
            self.samples.clear();
        }
        self.samples.push_back(Sample {
            arrived,
            before: f.before,
            queue,
        });
        while self
            .samples
            .front()
            .is_some_and(|s| arrived.saturating_sub(s.arrived) > RATE_SPAN_US)
        {
            self.samples.pop_front();
        }
        let n = self.samples.len();
        if n < STANDING {
            if let Some(w) = self.warm_start.as_mut() {
                w.last_step.get_or_insert(now);
            }
            return;
        }
        let standing = self
            .samples
            .range(n - STANDING..)
            .map(|s| s.queue)
            .fold(f64::INFINITY, f64::min);
        self.last_standing_ms = standing;
        let (queue_low, queue_high, _) = self.queue_thresholds();
        let was_blocked = std::mem::take(&mut self.blocked);
        let signals = Signals {
            standing,
            busy: self.busy_kbps(),
            used: self.used_kbps(),
            srtt: self.srtt_ms,
            blocked: was_blocked,
            queue_low,
            queue_high,
        };
        if self.rate.update(now, signals) == Verdict::Rebase {
            self.min_owd = WindowMin::default();
            self.min_owd.push(owd, now);
            self.samples.clear();
            self.last_standing_ms = 0.0;
            self.last_owd_ms = Some(owd);
        }
        if let Some(mut w) = self.warm_start {
            if standing > queue_high || (was_blocked && standing > queue_low) {
                self.rate.estimate = self
                    .rate
                    .estimate
                    .min(w.current_kbps * 0.9)
                    .max(self.rate.floor());
                self.rate.apply();
                self.warm_start = None;
            } else if self.rate.lossy(now) {
                w.last_step = Some(now);
                self.warm_start = Some(w);
            } else {
                let done = w.advance(self.rate.target, now);
                self.warm_start = if done || self.rate.estimate <= w.current_kbps {
                    None
                } else {
                    Some(w)
                };
            }
        }
    }

    /// 链路一直在忙的那几段（这一帧排的队比和上一次到达的间隔还长）里的交付速率：就是带宽（kbps）
    fn busy_kbps(&self) -> Option<f64> {
        let n = self.samples.len();
        let recent = self.samples.range(n.saturating_sub(STANDING + 1)..);
        // 大面积白屏/低熵桌面每帧极小（1–3 KB），单帧体积不足以撑满链路上一段持续交付测量；
        // 过滤低于阈值的小帧间隔，防止短暂调度/Wi-Fi 抖动把极低信源码率误判成链路瓶颈带宽。
        let min_busy_bytes = (frame_bytes(self.rate.applied, 60) / 3).clamp(1_200, 4_096) as u64;
        let (mut bytes, mut us) = (0u64, 0u64);
        for (a, b) in recent.clone().zip(recent.skip(1)) {
            let gap = b.arrived.saturating_sub(a.arrived);
            let delta = b.before.saturating_sub(a.before);
            if delta >= min_busy_bytes && b.queue * 1000.0 >= gap as f64 {
                bytes += delta;
                us += gap;
            }
        }
        (us > 0 && bytes > 0).then(|| bytes as f64 * 8000.0 / us as f64)
    }

    /// 最近控制端收到画面的速率（kbps）：编码器实际用了多少码率
    fn used_kbps(&self) -> Option<f64> {
        let (first, last) = (self.samples.front()?, self.samples.back()?);
        let us = last.arrived.saturating_sub(first.arrived);
        (us >= MIN_RATE_SPAN_US).then(|| (last.before - first.before) as f64 * 8000.0 / us as f64)
    }

    /// 最近确认的一帧在网络上比最快的时候多排了多久（毫秒，见模块说明）；控制端没报到达时刻时为 `None`
    pub fn queue_delay(&self) -> Option<f64> {
        self.samples.back().map(|s| s.queue)
    }

    /// 画质设置里的码率（上限）、要不要自适应。
    /// 若建连首秒正处于冷启动缓启动中（如 Android 收到 Hello 后自动协商编码器/帧率发来 `Settings`），
    /// 保留进行中的缓启动曲线，避免刚发 1 帧就因 `total > 0` 被清空保护直接满速冲爆中转或 P2P。
    pub fn set_target(&mut self, kbps: u32, adaptive: bool) {
        let init_cap = initial_warm_cap(self.current_path);
        if adaptive && self.total > 0 && kbps > self.rate.target {
            // 在线升档只提高上限。受限链路保留已测容量、退避和丢包状态；
            // 之前能跑满的链路从当前编码速率继续探测，避免首个大帧塞满发送队列。
            let at_ceiling = self.rate.applied == self.rate.target;
            self.rate.target = kbps;
            if at_ceiling {
                self.warm_start.get_or_insert_with(|| {
                    WarmStart::new(self.rate.applied.max(300), WARM_START_DIRECT)
                });
                self.rate.estimate = kbps as f64;
                self.rate.applied = kbps;
            }
        } else if kbps != self.rate.target {
            let prev_warm = self.warm_start;
            let prev_est = self.rate.estimate;
            let prev_target = self.rate.target;
            self.rate = Rate::new(kbps);
            if adaptive {
                if self.total == 0 {
                    self.warm_start =
                        (kbps > init_cap).then(|| WarmStart::new(init_cap, WARM_START_INIT));
                } else if let Some(mut w) = prev_warm {
                    if kbps as f64 > w.current_kbps {
                        w.start_kbps = w.start_kbps.min(kbps);
                        w.applied_kbps = w.applied_kbps.min(kbps);
                        self.warm_start = Some(w);
                    } else {
                        self.warm_start = None;
                    }
                } else if kbps < prev_target && prev_est < prev_target as f64 * 0.95 {
                    self.rate.estimate = prev_est.min(kbps as f64).max(self.rate.floor());
                    self.rate.apply();
                    self.warm_start = None;
                } else {
                    self.warm_start = None;
                }
            } else {
                self.warm_start = None;
            }
        } else if adaptive && self.total == 0 && self.warm_start.is_none() && kbps > init_cap {
            self.warm_start = Some(WarmStart::new(init_cap, WARM_START_INIT));
        }
        if !adaptive {
            self.warm_start = None;
        }
        self.adaptive = adaptive;
    }

    /// 编码器当前使用的码率。
    pub fn bitrate_kbps(&self) -> u32 {
        if self.adaptive {
            match self.warm_start {
                Some(w) => self.rate.applied.min(w.applied_kbps.max(300)),
                None => self.rate.applied,
            }
        } else {
            self.rate.target
        }
    }

    /// 两个相邻报告约覆盖一秒。样本过少时保留已有的码率估计。
    /// `VIDEO_FEC` 模式下 `stalled == 0`，由 `raw_loss_rate` 独立驱动降码率防止限速链路雪崩。
    /// 使用快升慢降非对称指数平滑，突变丢包 1 个周期内迅速拉起冗余保护。
    pub fn feedback(&mut self, report: VideoReport, now: Instant) {
        let mut fec_loss: Option<f64> = None;
        if let Some(raw) = report.raw_loss_rate() {
            if self.raw_loss_rate == 0.0 {
                self.raw_loss_rate = raw;
            } else if raw > self.raw_loss_rate {
                self.raw_loss_rate = self.raw_loss_rate * 0.35 + raw * 0.65;
            } else {
                self.raw_loss_rate = self.raw_loss_rate * 0.75 + raw * 0.25;
            }
            if report
                .raw_shards_recv
                .saturating_add(report.raw_shards_lost)
                >= 20
            {
                // Keep the slow decay for FEC sizing, but stop penalizing a
                // recovered path after a full clean sample with no queue growth.
                fec_loss = Some(if raw <= LOSS_LOW && self.standing_queue_ms() < 4.0 {
                    raw
                } else {
                    self.raw_loss_rate
                });
            }
        }
        let mut stream_loss: Option<f64> = None;
        if report.frames > 0 && report.stalled <= report.frames {
            let prior = self
                .last_report
                .replace((now, report))
                .filter(|(at, _)| now.saturating_duration_since(*at) < Duration::from_secs(1))
                .map(|(_, r)| r)
                .unwrap_or_default();
            let frames = u64::from(report.frames) + u64::from(prior.frames);
            if frames >= 20 {
                let stalled = u64::from(report.stalled) + u64::from(prior.stalled);
                let clean = 1.0 - stalled as f64 / frames as f64;
                stream_loss = Some(1.0 - clean.powf(1.0 / self.packets_per_frame));
            }
        }
        // If FEC recovered the dropped shards into complete frames and the
        // direct path has almost no queue, random Wi-Fi loss is already
        // masked. Keep its raw loss signal for parity sizing, but do not cut
        // encoder bitrate as if the path were congested. Real frame stalls
        // and queue growth still take the congestion response below.
        if report.fec_recovered > 0
            && stream_loss.is_some_and(|loss| loss == 0.0)
            && self.standing_queue_ms() < 12.0
        {
            fec_loss = None;
        }
        if let Some(loss) = match (stream_loss, fec_loss) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        } {
            if loss > LOSS_HIGH
                && let Some(w) = self.warm_start.take()
            {
                // Collapse the warm-start ceiling to the actual sending budget.
                // on_loss below applies the loss penalty once per reporting window.
                self.rate.estimate = self.rate.estimate.min(w.current_kbps).max(self.rate.floor());
                self.rate.apply();
            }
            self.rate.on_loss(loss, now);
        }
    }

    pub fn raw_loss_rate(&self) -> f64 {
        self.raw_loss_rate
    }

    /// 近期持续单向排队时延（毫秒），供 FEC 丢包归因区分“无排队随机丢包”与“队列溢出拥塞丢包”。
    pub fn standing_queue_ms(&self) -> f64 {
        if self.samples.len() >= STANDING {
            self.last_standing_ms
        } else {
            self.samples.back().map_or(0.0, |s| s.queue)
        }
    }

    /// 根据实时 `min_rtt` 与 `owd_jitter_ms` 连续映射计算 `(queue_low, queue_high, allowance)`（毫秒）：
    /// * 无 RTT 样本时保持稳健默认阈值 `(10, 30, 50)`；
    /// * 低 RTT 干净链路自动收紧排队余量（最低 `12ms / 22ms`），压低无线局域网缓冲延迟；
    /// * 高 RTT / 蜂窝高抖动公网平滑放宽（最高 `42ms / 60ms`），避免无线基站毛刺引发误砍码率与锯齿。
    pub fn queue_thresholds(&self) -> (f64, f64, f64) {
        let Some(min_rtt) = self.min_rtt.get() else {
            return (QUEUE_LOW_MS, QUEUE_HIGH_MS, QUEUE_ALLOWANCE_MS);
        };
        let jitter_pad = (0.8 * self.owd_jitter_ms).min(10.0);
        // 干净局域网（min_rtt <= 5ms）进一步收紧排队上限与在途余量（8ms / 16ms），压低缓冲粘滞感；
        // 高 RTT / 高抖动广域网保持 36–60ms 保护余量，防止公网抖动误降码率
        let high = (8.0 + 0.40 * min_rtt + jitter_pad).clamp(8.0, 42.0);
        let low = (high * 0.35).clamp(3.0, 15.0);
        let allowance = (high + 8.0 + 0.12 * min_rtt).clamp(16.0, 60.0);
        (low, high, allowance)
    }

    /// 平均一帧多少字节（按编码器现在的码率）
    pub fn frame_bytes(&self, fps: u8) -> usize {
        frame_bytes(self.bitrate_kbps(), fps)
    }

    pub fn inflight(&self) -> u32 {
        self.pending.len() as u32
    }

    pub fn ack_stalled(&self) -> bool {
        self.pending
            .front()
            .is_some_and(|f| f.at.elapsed() > ACK_TIMEOUT)
            || self
                .stalled_since
                .is_some_and(|t| t.elapsed() > ACK_TIMEOUT)
    }

    /// 在途字节的上限：码率 × (基础 RTT + 自适应排队余量)。
    ///
    /// 关闭自适应时严格以用户设定的 `rate.target` 计算预算，避免短暂抖动或丢包把估测码率压低后
    /// 通过 `wait_window` 反向限流、拉垮固定码率与帧率。
    pub fn window_bytes(&self) -> usize {
        let rtt = self.min_rtt.get().unwrap_or(DEFAULT_RTT_MS);
        let (_, _, allowance) = self.queue_thresholds();
        let budget_kbps = if self.adaptive {
            match self.warm_start {
                Some(w) => self.rate.estimate.min(w.current_kbps),
                None => self.rate.estimate,
            }
        } else {
            self.rate.target as f64
        };
        // kbps × ms / 8 = 字节
        let bytes = budget_kbps * (rtt + allowance) / 8.0;
        (bytes as usize).clamp(MIN_WINDOW_BYTES, MAX_INFLIGHT_BYTES)
    }

    /// 在途字节挡住了要发的帧（编码器得等、这个会话跳过一帧）：码率控制把它算作拥塞的迹象（见模块说明）
    pub fn note_blocked(&mut self) {
        self.blocked = true;
    }

    /// 单帧在途租约上限：远大于正常 RTT 抖动，但远小于 20s 的会话级 ACK_TIMEOUT
    fn pending_lease(&self) -> Duration {
        let srtt_ms = if self.srtt_ms > 0.0 {
            self.srtt_ms
        } else {
            DEFAULT_RTT_MS
        };
        let ms = (srtt_ms * 4.0).clamp(600.0, 2000.0) as u64;
        Duration::from_millis(ms)
    }

    /// 驱逐超过租约仍未收到 ACK 的僵尸在途帧，打破 wait_window / wait_room 死锁。
    /// 返回 true 表示发生过驱逐（调用方应触发关键帧恢复）。
    pub fn prune_expired(&mut self, now: Instant) -> bool {
        let lease = self.pending_lease();
        let mut pruned = false;
        while self
            .pending
            .front()
            .is_some_and(|f| now.saturating_duration_since(f.at) > lease)
        {
            if let Some(f) = self.pending.pop_front() {
                self.pending_bytes = self.pending_bytes.saturating_sub(f.bytes);
                pruned = true;
            }
        }
        if pruned {
            self.pruned_need_key = true;
            self.note_blocked();
        }
        pruned
    }

    /// 消费“因超时驱逐需要补关键帧”的标记
    pub fn take_pruned_key(&mut self) -> bool {
        std::mem::take(&mut self.pruned_need_key)
    }

    /// 能不能再发编码器出的 `bytes` 字节的一帧。没有在途的帧时总能发
    pub fn can_send(&self, bytes: usize) -> bool {
        self.pending.is_empty()
            || (self.pending.len() < MAX_WINDOW as usize
                && self.pending_bytes + bytes <= self.window_bytes())
    }

    /// 带帧长下限保护的在途窗口判定（防止低 RTT / 中低码率时被单帧大关键帧或切屏帧自锁）
    pub fn can_send_with_floor(&self, bytes: usize, floor: usize) -> bool {
        self.pending.is_empty()
            || (self.pending.len() < MAX_WINDOW as usize
                && self.pending_bytes + bytes
                    <= self.window_bytes().max(floor.min(MAX_INFLIGHT_BYTES)))
    }

    /// 编码前在途许可判定：
    /// * 已完成至少一次单向时延测量、链路几乎无排队且在途仅 1 帧时，允许第 2 帧流水线起编，
    ///   防止大白屏/低码率后突然滚屏被窄窗口硬卡 1 个 RTT 并误触发 `note_blocked()` 砍码率；
    /// * 否则回落到带 `2 * avg_frame_bytes` 下限保护的在途窗口判定。
    pub fn can_start_encode(&self, fps: u8) -> bool {
        if self.pending.is_empty() {
            return true;
        }
        if self.pending.len() >= MAX_WINDOW as usize {
            return false;
        }
        let f = self.frame_bytes(fps);
        let (queue_low, _, _) = self.queue_thresholds();
        if self.last_owd_ms.is_some()
            && self.pending.len() == 1
            && self.standing_queue_ms() < queue_low
            && self.pending_bytes + f <= MAX_INFLIGHT_BYTES
        {
            return true;
        }
        self.can_send_with_floor(f, 2 * f)
    }

    /// 编码后已知真实字节数时的防自锁判定：
    /// * 含 `2 * avg_frame_bytes` 下限保护，对齐编码前 `wait_window` 契约；
    /// * 单帧体积突发大于整个窗口时，只要前序在途余额已足够薄（`<= min(avg, eff_window/2)`）即直接放行。
    pub fn can_send_encoded(&self, bytes: usize, fps: u8) -> bool {
        if self.pending.is_empty() {
            return true;
        }
        if self.pending.len() >= MAX_WINDOW as usize {
            return false;
        }
        let (queue_low, _, _) = self.queue_thresholds();
        // 链路无排队且在途仅 1 帧时，允许已编好的突发帧直接流水线发出，避免低码率/低熵画面交互时硬卡 1 个 RTT（慢一拍）
        if self.pending.len() == 1
            && self.standing_queue_ms() < queue_low
            && self.pending_bytes + bytes <= MAX_INFLIGHT_BYTES
        {
            return true;
        }
        let avg = self.frame_bytes(fps);
        let eff_window = self.window_bytes().max((2 * avg).min(MAX_INFLIGHT_BYTES));
        if bytes <= eff_window {
            self.pending_bytes + bytes <= eff_window
        } else {
            self.pending_bytes <= avg.min(eff_window / 2)
                && self.pending_bytes + bytes <= MAX_INFLIGHT_BYTES
        }
    }

    /// 在途的、第 `after` 帧之后的帧都作废（控制端等不到它们了，见模块说明的"等不到的帧"）：不再算在途
    pub fn abandon(&mut self, after: u32) {
        let before = self.pending.len();
        self.pending
            .retain(|f| f.seq.wrapping_sub(after) as i32 <= 0);
        if self.pending.len() != before {
            self.pending_bytes = self.pending.iter().map(|f| f.bytes).sum();
            if self.pending.is_empty() {
                self.stalled_since = None;
            }
        }
    }

    /// 控制端交给解码器的最后一帧是 `decoded`，之后的等不到了（`ControllerDatagram::Lost`）。返回 `true`：
    /// 在途的、`decoded` 之后的帧作废了，它们的流也该放弃；`false`：恢复帧已经在路上了，重复的请求；或者只能编关键帧、
    /// 等不到的帧还会重传、这是第一次报告（见 [`crate::refs`]）
    pub fn lost(&mut self, decoded: u32, now: Instant) -> bool {
        self.lost_with_hint(decoded, false, now)
    }

    /// 带无重传提示的丢帧处理（`immediate == true` 时在无可用 LTR 槽位下直接旁路 `KeyframeGate`）。
    pub fn lost_with_hint(&mut self, decoded: u32, immediate: bool, now: Instant) -> bool {
        let srtt = if self.srtt_ms > 0.0 {
            self.srtt_ms
        } else {
            DEFAULT_RTT_MS
        };
        if !self.refs.lost_with_hint(decoded, srtt, immediate, now) {
            return false;
        }
        self.abandon(decoded);
        true
    }

    /// (平滑的 RTT, 基础 RTT)，毫秒；还没有样本时是 0
    pub fn rtt(&self) -> (f64, f64) {
        (self.srtt_ms, self.min_rtt.get().unwrap_or(0.0))
    }

    /// 这一路画面停了（不再看这个显示器，见 `airhand_proto::session` 的"多屏"）：在途的帧不用再等确认了，
    /// 晚到的确认也不算。码率估计留着：再看这个显示器时接着用（新的编码管线从关键帧开始）
    pub fn stopped(&mut self) {
        self.pending.clear();
        self.pending_bytes = 0;
        self.acked = self.sent;
        self.stalled_since = None;
        self.pruned_need_key = false;
        self.last_owd_ms = None;
        self.owd_jitter_ms = 0.0;
        self.last_standing_ms = 0.0;
    }

    /// 画面换了一条路（见模块说明的"换路"）。`lost`：旧路断了，在途的帧不会确认了
    pub fn path_changed(&mut self, lost: bool) {
        let target = if lost { Via::Relay } else { self.current_path };
        self.path_changed_to(target, lost, None);
    }

    /// 画面换路并注入新路径已测得的基准 RTT（毫秒），避免切换瞬间因无样本退回 `DEFAULT_RTT_MS` 造成在途窗口震荡
    pub fn path_changed_with_rtt(&mut self, lost: bool, initial_rtt_ms: Option<f64>) {
        let target = if lost { Via::Relay } else { self.current_path };
        self.path_changed_to(target, lost, initial_rtt_ms);
    }

    /// 画面切换到明确的目标路径 `to`（`Via::Relay` / `Via::Direct`）并注入基准 RTT：
    /// * 分路径保存/恢复已学习的带宽估计，杜绝直连高码率在回退中转瞬间灌爆小带宽中转；
    /// * 清除旧路径残留的 `raw_loss_rate` 与拥塞状态，防止旧路丢包记忆误伤新路；
    /// * 按目标路径（局域网 / 公网直连 / 中转回退）启动对应的拥塞感知冷启动缓启动窗口。
    pub fn path_changed_to(&mut self, to: Via, lost: bool, initial_rtt_ms: Option<f64>) {
        if self.total > 0 {
            let cur_eff = self.warm_start.map_or(self.rate.estimate, |w| {
                self.rate.estimate.min(w.current_kbps)
            });
            let saved_est = if lost {
                (cur_eff * 0.75).max(self.rate.floor())
            } else {
                cur_eff
            };
            self.saved_rates[self.current_path as usize] = Some((saved_est, self.rate.capacity));
        }

        self.min_rtt = WindowMin::default();
        self.min_owd = WindowMin::default();
        self.samples.clear();
        self.last_owd_ms = None;
        self.owd_jitter_ms = 0.0;
        self.last_standing_ms = 0.0;
        // 还在旧路上的帧确认回来时不算时延样本（旧路快的话，新路会被当成一直在排队）
        self.old_path = Some(self.sent);
        self.last_report = None;
        self.packets_per_frame = 1.0;
        self.raw_loss_rate = 0.0;
        self.current_path = to;

        if self.adaptive {
            self.rate.reset_transients();
            match to {
                Via::Relay => {
                    let saved = self.saved_rates[Via::Relay as usize];
                    let base = saved
                        .map(|(e, _)| e)
                        .unwrap_or(RELAY_FALLBACK_MAX_KBPS)
                        .min(self.rate.target as f64)
                        .max(self.rate.floor());
                    self.rate.estimate = base;
                    self.rate.capacity = saved.and_then(|(_, c)| c);
                    self.rate.applied = self.rate.estimate.round() as u32;
                    if self.rate.target > RELAY_FALLBACK_START_KBPS
                        && self.rate.estimate > RELAY_FALLBACK_START_KBPS as f64
                    {
                        self.warm_start = Some(WarmStart::new(
                            RELAY_FALLBACK_START_KBPS,
                            WARM_START_RELAY_FALLBACK,
                        ));
                    } else {
                        self.warm_start = None;
                    }
                }
                Via::Direct => {
                    let saved = self.saved_rates[Via::Direct as usize];
                    let (est, cap) = match saved {
                        Some((e, c)) => (e.min(self.rate.target as f64).max(self.rate.floor()), c),
                        None => (self.rate.target as f64, None),
                    };
                    self.rate.estimate = est;
                    self.rate.capacity = cap;
                    self.rate.applied = self.rate.estimate.round() as u32;
                    let (start, dur) = if initial_rtt_ms.is_some_and(|r| r <= 5.0) {
                        (WARM_START_LAN_KBPS, WARM_START_LAN)
                    } else {
                        (WARM_START_DIRECT_KBPS, WARM_START_DIRECT)
                    };
                    if self.rate.target > start && self.rate.estimate > start as f64 {
                        self.warm_start = Some(WarmStart::new(start, dur));
                    } else {
                        self.warm_start = None;
                    }
                }
            }
        }
        if let Some(rtt) = initial_rtt_ms.filter(|r| r.is_finite() && *r > 0.0) {
            let clamped = rtt.clamp(1.0, 2000.0);
            self.min_rtt.push(clamped, Instant::now());
            self.srtt_ms = clamped;
        }
        if lost {
            self.pending.clear();
            self.pending_bytes = 0;
            self.acked = self.sent;
            self.stalled_since = None;
        }
    }
}

/// 码率控制收到的信号（见模块说明）
#[derive(Debug, Clone, Copy)]
struct Signals {
    /// 最近 [`STANDING`] 次确认里排队最少的（毫秒）
    standing: f64,
    /// 排着队时量到的带宽（kbps）
    busy: Option<f64>,
    /// 编码器最近实际用了多少码率（kbps）
    used: Option<f64>,
    /// 平滑的 RTT（毫秒）
    srtt: f64,
    /// 在途字节挡住过要发的帧
    blocked: bool,
    /// 连续自适应低排队阈值（毫秒）
    queue_low: f64,
    /// 连续自适应高排队拥塞阈值（毫秒）
    queue_high: f64,
}

#[derive(Debug, PartialEq)]
enum Verdict {
    Keep,
    /// 排队降不下来：以现在的单向时延为新的基准
    Rebase,
}

#[derive(Debug)]
struct Rate {
    /// 画质设置里的码率（上限）
    target: u32,
    /// 估计值（kbps）
    estimate: f64,
    /// 交给编码器的（kbps）
    applied: u32,
    /// 上次往上加的时刻（一直不排队时才有）
    raised: Option<Instant>,
    /// 降了之后，这之前不再动
    hold: Option<Instant>,
    /// 这一轮排队（超过 [`QUEUE_HIGH_MS`] 到降回 [`QUEUE_LOW_MS`] 以下）里降了几次、上次看时排了多久
    episode: Option<(u32, f64)>,
    /// 本轮排队开始前的 `(estimate, capacity)` 快照：若最终判定为路由/基准变化并 `Rebase`，则立即撤销误降
    episode_start: Option<(f64, Option<f64>)>,
    /// 上次拥塞时量到的带宽（kbps）：估计值接近它时慢慢加
    capacity: Option<f64>,
    /// 最近一次记录 `capacity` 的时刻，用于超时过期解除保守慢爬锁
    capacity_at: Option<Instant>,
    /// 最近报告的丢包率和报告的时刻（见模块说明的"丢包"）
    loss: Option<(f64, Instant)>,
    /// 上次因为丢包降码率的时刻
    loss_cut: Option<Instant>,
    /// 最近一次真实拥塞或丢包降码率的时刻，用于区分“震荡链路”与“长期干净链路”的恢复斜率
    last_cut: Option<Instant>,
}

impl Rate {
    fn new(target: u32) -> Self {
        Self {
            target,
            estimate: target as f64,
            applied: target,
            raised: None,
            hold: None,
            episode: None,
            episode_start: None,
            capacity: None,
            capacity_at: None,
            loss: None,
            loss_cut: None,
            last_cut: None,
        }
    }

    fn reset_transients(&mut self) {
        self.raised = None;
        self.hold = None;
        self.episode = None;
        self.episode_start = None;
        self.loss = None;
        self.loss_cut = None;
    }

    /// 报告了最近的丢包率（见模块说明的"丢包"）：太多了就降
    fn on_loss(&mut self, loss: f64, now: Instant) {
        self.loss = Some((loss, now));
        if loss <= LOSS_HIGH || self.loss_cut.is_some_and(|t| now < t + LOSS_CUT_EVERY) {
            return;
        }
        self.loss_cut = Some(now);
        self.last_cut = Some(now);
        self.raised = None;
        self.estimate = (self.estimate * (1.0 - loss.min(1.0) / 2.0)).max(self.floor());
        self.apply();
    }

    /// 最近丢包不少（超过 [`LOSS_LOW`]）：不再往上加
    fn lossy(&self, now: Instant) -> bool {
        self.loss
            .is_some_and(|(l, at)| l > LOSS_LOW && now < at + LOSS_TTL)
    }

    /// 保留低画质下限，同时允许高画质目标在弱链路上充分降码率。
    fn floor(&self) -> f64 {
        (self.target.min(ADAPTIVE_FLOOR_TARGET_MAX_KBPS) / 6)
            .max(300)
            .min(self.target) as f64
    }

    fn update(&mut self, now: Instant, s: Signals) -> Verdict {
        let held = self.hold.is_some_and(|t| now < t);
        // 降了之后多久再看：一个往返加上排着的队
        let wait = Duration::from_secs_f64(((s.srtt + s.standing) / 1000.0).clamp(0.1, 1.0));
        if s.standing > s.queue_high || (s.blocked && s.standing > s.queue_low) {
            self.raised = None;
            if held {
                return Verdict::Keep;
            }
            match self.episode {
                // 降过之后正在消下去：再等等
                Some((times, last)) if s.standing < last * 0.8 => {
                    self.episode = Some((times, s.standing));
                    self.hold = Some(now + wait);
                    return Verdict::Keep;
                }
                // 降了两次还是不见少：不是我们发多了；仅在未测出明显低于原估测的真实瓶颈时撤销误降
                Some((times, last)) if times >= 2 && s.standing <= last * 1.1 => {
                    if let Some((est, cap)) = self.episode_start.take()
                        && s.busy.is_none_or(|b| b >= est * 0.85)
                    {
                        self.estimate = est.min(self.target as f64);
                        self.capacity = cap;
                        if cap.is_none() {
                            self.capacity_at = None;
                        }
                        self.apply();
                    }
                    self.episode = None;
                    self.hold = None;
                    self.episode_start = None;
                    return Verdict::Rebase;
                }
                _ => {}
            }
            // 纯低熵信源受限期间未撑满带宽也未发生窗口阻塞：仅推进 episode 检测并在必要时触发 Rebase，不误砍码率
            if !s.blocked && s.busy.is_none() && s.used.is_some_and(|u| u < self.estimate * 0.20) {
                let times = self.episode.map_or(0, |(t, _)| t);
                self.episode = Some((times + 1, s.standing));
                self.hold = Some(now + wait);
                return Verdict::Keep;
            }
            self.episode_start
                .get_or_insert((self.estimate, self.capacity));
            let next = match s.busy {
                Some(busy) => (busy * 0.85).min(self.estimate * 0.9),
                None => self.estimate * 0.8,
            };
            self.estimate = next.max(self.floor());
            self.last_cut = Some(now);
            if let Some(busy) = s.busy {
                self.capacity = Some(busy);
                self.capacity_at = Some(now);
            }
            let times = self.episode.map_or(0, |(t, _)| t);
            self.episode = Some((times + 1, s.standing));
            self.hold = Some(now + wait);
        } else if s.standing < s.queue_low {
            self.episode = None;
            self.episode_start = None;
            if held {
                self.raised = None;
                return Verdict::Keep;
            }
            let clean_stretch = self
                .last_cut
                .is_none_or(|t| now.saturating_duration_since(t) >= CLEAN_RECOVERY_AFTER);
            if clean_stretch
                && !self.lossy(now)
                && self
                    .capacity_at
                    .is_some_and(|at| now.saturating_duration_since(at) >= CAPACITY_TTL)
            {
                self.capacity = None;
                self.capacity_at = None;
            }
            let dt = self.raised.map_or(0.0, |t| {
                now.saturating_duration_since(t).as_secs_f64().min(0.25)
            });
            self.raised = Some(now);
            if !self.lossy(now)
                && let Some(u) = s.used
            {
                let near = self.capacity.is_some_and(|c| self.estimate >= c * 0.9);
                if u >= self.estimate * 0.5 {
                    let (per_sec, add) = if near {
                        (0.08, 200.0)
                    } else if clean_stretch && s.standing < s.queue_low * 0.5 {
                        (0.85, 350.0)
                    } else {
                        (0.30, 200.0)
                    };
                    self.estimate =
                        (self.estimate * (1.0 + per_sec * dt) + add * dt).min(self.target as f64);
                } else if u >= self.estimate * 0.15 && s.standing < s.queue_low * 0.5 {
                    // 低熵/相似背景（大面积纯白、编辑器、文档）偶尔滚动时实际输出常低于 50% 估计值；
                    // 长期干净链路完全无排队时允许快速恢复，避免短促滚屏仍处于低码率。
                    let (per_sec, add) = if near {
                        (0.06, 150.0)
                    } else if clean_stretch {
                        (0.45, 250.0)
                    } else {
                        (0.18, 150.0)
                    };
                    self.estimate =
                        (self.estimate * (1.0 + per_sec * dt) + add * dt).min(self.target as f64);
                }
                // 超过上次拥塞时的带宽不少了：网络变好了
                if self.capacity.is_some_and(|c| self.estimate > c * 1.2) {
                    self.capacity = None;
                    self.capacity_at = None;
                }
            }
        } else {
            // 排着一点队：不加也不降
            self.raised = None;
        }
        self.apply();
        Verdict::Keep
    }

    /// 估计值变化 5% 以上（往下的都是）才交给编码器
    fn apply(&mut self) {
        let e = self.estimate.round() as u32;
        if e < self.applied || e >= self.applied + self.applied / 20 || e == self.target {
            self.applied = e;
        }
    }
}

#[derive(Default)]
pub struct Flow {
    state: Mutex<FlowState>,
    cv: Condvar,
}

impl Flow {
    /// Assign and record the next session-wide frame before exposing it to the receiver.
    pub fn sent(&self, bytes: usize) -> u32 {
        let mut state = self.state.lock().unwrap();
        let seq = state.sent.wrapping_add(1);
        state.on_sent(seq, bytes);
        seq
    }
    /// 下一帧怎么编（见 [`crate::refs`]）：`slots` 是编码器能控制的长期参考帧槽位数
    pub fn plan(&self, slots: u8) -> Plan {
        self.state.lock().unwrap().refs.plan(slots, Instant::now())
    }

    /// 控制端等不到帧了，还没编出恢复帧：画面静止时也要编一帧
    pub fn recovering(&self) -> bool {
        self.state.lock().unwrap().refs.recovering()
    }

    /// 编码器按 `plan` 编出了一帧（[`Flow::sent`]，另外记下它参考哪一帧）。返回 (序号, 参考帧)
    pub fn sent_frame(
        &self,
        bytes: usize,
        key: bool,
        plan: Plan,
        report: Option<LtrReport>,
    ) -> (u32, Option<u32>) {
        let now = Instant::now();
        let mut state = self.state.lock().unwrap();
        let seq = state.sent.wrapping_add(1);
        state.on_sent_at(seq, bytes, now);
        let reference = state.refs.encoded(seq, key, plan, report, now);
        (seq, reference)
    }

    /// 见 [`FlowState::lost`]
    pub fn lost(&self, decoded: u32) -> bool {
        self.lost_with_hint(decoded, false)
    }

    /// 见 [`FlowState::lost_with_hint`]
    pub fn lost_with_hint(&self, decoded: u32, immediate: bool) -> bool {
        let abandoned =
            self.state
                .lock()
                .unwrap()
                .lost_with_hint(decoded, immediate, Instant::now());
        self.cv.notify_all();
        abandoned
    }

    pub fn standing_queue_ms(&self) -> f64 {
        self.state.lock().unwrap().standing_queue_ms()
    }

    pub fn srtt_ms(&self) -> f64 {
        self.state.lock().unwrap().srtt_ms
    }

    /// A frame assigned a sequence but cancelled before enqueueing needs no ACK.
    pub fn discard(&self, seq: u32) {
        let mut state = self.state.lock().unwrap();
        if let Some(index) = state.pending.iter().position(|f| f.seq == seq) {
            let f = state.pending.remove(index).unwrap();
            state.pending_bytes -= f.bytes;
            state.total -= f.bytes as u64;
            if state.pending.is_empty() {
                state.stalled_since = None;
            }
        }
        drop(state);
        self.cv.notify_all();
    }
    pub fn ack(&self, seq: u32, arrived: Option<u64>) {
        self.state.lock().unwrap().on_ack(seq, arrived);
        self.cv.notify_all();
    }
    pub fn wake(&self) {
        self.cv.notify_all();
    }
    /// 编码之前：等到在途的少到能再发平均大小的一帧（含干净链路流水线与 2 倍帧长下限保护）
    pub fn wait_window(&self, fps: u8, stop: &AtomicBool, timeout: Duration) -> bool {
        let mut state = self.state.lock().unwrap();
        state.prune_expired(Instant::now());
        if !state.can_start_encode(fps) {
            let (queue_low, _, _) = state.queue_thresholds();
            let avg = state.frame_bytes(fps);
            let eff_window = state.window_bytes().max((2 * avg).min(MAX_INFLIGHT_BYTES));
            if state.standing_queue_ms() >= queue_low || state.pending_bytes >= eff_window / 2 {
                state.note_blocked();
            }
        }
        let (mut state, _) = self
            .cv
            .wait_timeout_while(state, timeout, |s| {
                !s.can_start_encode(fps) && !stop.load(Ordering::Acquire)
            })
            .unwrap();
        if !state.can_start_encode(fps) {
            state.prune_expired(Instant::now());
        }
        !stop.load(Ordering::Acquire) && state.can_start_encode(fps)
    }
    /// 编码后知道真实大小，再等字节预算；等待期间必须保留这一帧，否则后续增量帧失去参考。
    pub fn wait_room(&self, bytes: usize, stop: &AtomicBool, timeout: Duration) -> bool {
        self.wait_until(stop, timeout, |s| s.can_send(bytes))
    }
    /// 编码后带帧率与帧长下限保护的发送许可等待：
    /// 单帧切屏/IDR 突发即使大于当前窄窗口也不会无端自锁或误记 `note_blocked()` 砍码率。
    pub fn wait_room_for_fps(
        &self,
        bytes: usize,
        fps: u8,
        stop: &AtomicBool,
        timeout: Duration,
    ) -> bool {
        let mut state = self.state.lock().unwrap();
        state.prune_expired(Instant::now());
        if !state.can_send_encoded(bytes, fps) {
            let avg = state.frame_bytes(fps);
            let eff_window = state.window_bytes().max((2 * avg).min(MAX_INFLIGHT_BYTES));
            if state.pending_bytes >= eff_window / 2 {
                state.note_blocked();
            }
        }
        let (mut state, _) = self
            .cv
            .wait_timeout_while(state, timeout, |s| {
                !s.can_send_encoded(bytes, fps) && !stop.load(Ordering::Acquire)
            })
            .unwrap();
        if !state.can_send_encoded(bytes, fps) {
            state.prune_expired(Instant::now());
        }
        !stop.load(Ordering::Acquire) && state.can_send_encoded(bytes, fps)
    }
    /// 驱逐超时僵尸帧并唤醒等待线程；返回 true 表示需要强制关键帧恢复
    pub fn prune_expired(&self) -> bool {
        let pruned = self.state.lock().unwrap().prune_expired(Instant::now());
        if pruned {
            self.cv.notify_all();
        }
        pruned
    }

    /// 消费此前 wait_window/wait_room 中由超时驱逐触发的关键帧恢复标记
    pub fn take_pruned_key(&self) -> bool {
        self.state.lock().unwrap().take_pruned_key()
    }

    fn wait_until(
        &self,
        stop: &AtomicBool,
        timeout: Duration,
        ready: impl Fn(&FlowState) -> bool,
    ) -> bool {
        let mut state = self.state.lock().unwrap();
        state.prune_expired(Instant::now());
        if !ready(&state) {
            state.note_blocked();
        }
        let (mut state, _) = self
            .cv
            .wait_timeout_while(state, timeout, |s| {
                !ready(s) && !stop.load(Ordering::Acquire)
            })
            .unwrap();
        if !ready(&state) {
            state.prune_expired(Instant::now());
        }
        !stop.load(Ordering::Acquire) && ready(&state)
    }
    pub fn ack_stalled(&self) -> bool {
        self.state.lock().unwrap().ack_stalled()
    }
    /// 见 [`FlowState::stopped`]
    pub fn stopped(&self) {
        self.state.lock().unwrap().stopped();
        self.cv.notify_all();
    }

    /// 见 [`FlowState::path_changed`]
    pub fn path_changed(&self, lost: bool) {
        self.state.lock().unwrap().path_changed(lost);
        self.cv.notify_all();
    }

    /// 见 [`FlowState::path_changed_with_rtt`]
    pub fn path_changed_with_rtt(&self, lost: bool, initial_rtt_ms: Option<f64>) {
        self.state
            .lock()
            .unwrap()
            .path_changed_with_rtt(lost, initial_rtt_ms);
        self.cv.notify_all();
    }

    /// 见 [`FlowState::path_changed_to`]
    pub fn path_changed_to(&self, to: Via, lost: bool, initial_rtt_ms: Option<f64>) {
        self.state
            .lock()
            .unwrap()
            .path_changed_to(to, lost, initial_rtt_ms);
        self.cv.notify_all();
    }
    /// 见 [`FlowState::set_target`]
    pub fn set_target(&self, kbps: u32, adaptive: bool) {
        self.state.lock().unwrap().set_target(kbps, adaptive);
        self.cv.notify_all();
    }
    /// 见 [`FlowState::bitrate_kbps`]
    pub fn bitrate_kbps(&self) -> u32 {
        self.state.lock().unwrap().bitrate_kbps()
    }

    /// 用户设定的目标码率（kbps）
    pub fn target_kbps(&self) -> u32 {
        self.state.lock().unwrap().rate.target
    }

    /// 当前是否开启自适应码率
    pub fn is_adaptive(&self) -> bool {
        self.state.lock().unwrap().adaptive
    }

    /// 见 [`FlowState::feedback`]
    pub fn feedback(&self, report: VideoReport) {
        self.state.lock().unwrap().feedback(report, Instant::now());
        // 更新码率估计后重新检查在途窗口
        self.cv.notify_all();
    }

    /// 最近平滑原始分片丢包率（`datagram::VIDEO_FEC` 动态冗余率使用）
    pub fn raw_loss_rate(&self) -> f64 {
        self.state.lock().unwrap().raw_loss_rate()
    }

    /// 在途的帧有几个（测试用）
    #[cfg(test)]
    pub(crate) fn inflight_for_test(&self) -> u32 {
        self.state.lock().unwrap().inflight()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 一路画面停了（多屏时不再看这个显示器）：在途的帧不再算，晚到的确认也不算；之后发的照常算
    #[test]
    fn a_stopped_stream_forgets_its_frames_in_flight() {
        let mut f = FlowState::default();
        f.on_sent(1, 100);
        f.on_sent(2, 100);
        f.stopped();
        assert_eq!(f.inflight(), 0);
        assert!(!f.ack_stalled());
        f.on_ack(2, None);
        assert_eq!(f.inflight(), 0);
        f.on_sent(3, 100);
        assert_eq!(f.inflight(), 1);
        f.on_ack(3, None);
        assert_eq!(f.inflight(), 0);
    }

    #[test]
    fn rejects_future_and_stale_ack_and_counts_only_sent_frames() {
        let mut f = FlowState::default();
        f.on_ack(100, None);
        assert_eq!(f.inflight(), 0);
        f.on_sent(1, 100);
        f.on_ack(100, None);
        assert_eq!(f.inflight(), 1);
        f.on_ack(1, None);
        f.on_sent(1000, 100);
        assert_eq!(f.inflight(), 1);
        f.on_ack(1, None);
        assert_eq!(f.inflight(), 1);
        f.on_ack(1000, None);
        assert_eq!(f.inflight(), 0);
    }

    #[test]
    fn sequence_survives_pipeline_replacement_and_wraps() {
        let f = Flow::default();
        assert_eq!(f.sent(100), 1);
        // A replacement pipeline uses the same session flow, including late ACKs.
        assert_eq!(f.sent(100), 2);
        f.ack(1, None);
        assert!(f.wait_window(60, &AtomicBool::new(false), Duration::ZERO));
        let mut state = FlowState::default();
        state.on_sent(u32::MAX, 100);
        state.on_sent(0, 100);
        state.on_ack(0, None);
        assert_eq!(state.inflight(), 0);
    }

    /// 直连断了：断在上面的帧不再占着窗口，之后（新路上）的确认照常；迟到的旧确认不算。
    /// 只是换了路（两条都通）：在途的照样等确认，时延的基准从头量
    #[test]
    fn a_lost_path_frees_the_window() {
        let f = Flow::default();
        let stop = AtomicBool::new(false);
        let window = f.state.lock().unwrap().window_bytes();
        let lost = f.sent(window);
        assert!(!f.wait_room(1, &stop, Duration::ZERO));
        f.path_changed(false);
        assert!(!f.wait_room(1, &stop, Duration::ZERO));
        f.path_changed(true);
        assert!(f.wait_room(window, &stop, Duration::ZERO));
        let next = f.sent(100);
        f.ack(lost, Some(1));
        assert_eq!(f.state.lock().unwrap().inflight(), 1);
        f.ack(next, Some(2));
        assert_eq!(f.state.lock().unwrap().inflight(), 0);
        {
            let s = f.state.lock().unwrap();
            assert!(s.min_owd.get().is_some() && s.min_rtt.get().is_some());
        }
        // 换到一条慢一些的路：旧路上的帧确认回来时不算样本，新路上的才算
        let old = f.sent(100);
        f.path_changed(false);
        {
            let s = f.state.lock().unwrap();
            assert!(s.min_owd.get().is_none() && s.min_rtt.get().is_none());
        }
        let new = f.sent(100);
        f.ack(old, Some(10_000));
        assert!(f.state.lock().unwrap().min_owd.get().is_none());
        assert_eq!(f.state.lock().unwrap().inflight(), 1);
        f.ack(new, Some(90_000));
        let s = f.state.lock().unwrap();
        assert!(s.min_owd.get().is_some() && s.min_rtt.get().is_some());
        assert_eq!(s.queue_delay(), Some(0.0));
    }

    /// 控制端等不到帧了：它解到的那一帧之后在途的帧不再占着窗口；之后的确认照常，作废了的帧的确认不算
    #[test]
    fn lost_frames_free_the_window() {
        let f = Flow::default();
        let stop = AtomicBool::new(false);
        let window = f.state.lock().unwrap().window_bytes();
        let mut seqs = Vec::new();
        for _ in 0..4 {
            let plan = f.plan(0);
            seqs.push(f.sent_frame(window / 4, false, plan, None).0);
        }
        assert!(!f.wait_room(window / 4, &stop, Duration::ZERO));
        f.ack(seqs[0], Some(1));
        // 控制端解到了第 2 帧（它的确认还在路上），之后的等不到了。编码器不能控制长期参考帧，只能编关键帧：
        // 第一次报告先不管（重传多半还在路上），在途的帧照样等着
        assert!(!f.lost(seqs[1]));
        assert!(!f.recovering());
        assert_eq!(f.state.lock().unwrap().inflight(), 3);
        // 控制端重报了：第 3、4 帧作废
        let again = Instant::now() + crate::refs::KEY_REPEAT_MIN;
        assert!(f.state.lock().unwrap().lost(seqs[1], again));
        assert_eq!(f.state.lock().unwrap().inflight(), 1);
        assert_eq!(f.state.lock().unwrap().pending_bytes, window / 4);
        // 恢复：编码器不能控制长期参考帧，编关键帧；关键帧在路上时重复的请求不算
        assert!(f.recovering());
        assert!(f.plan(0).key);
        let (key, reference) = f.sent_frame(100, true, f.plan(0), None);
        assert_eq!(reference, None);
        assert!(!f.recovering());
        assert!(!f.lost(seqs[1]));
        assert_eq!(f.state.lock().unwrap().inflight(), 2);
        // 作废了的帧的确认（控制端跳过它们时替界面确认的）：确认了第 2 帧，不动关键帧
        f.ack(seqs[3], Some(2));
        assert_eq!(f.state.lock().unwrap().inflight(), 1);
        f.ack(key, Some(3));
        assert_eq!(f.state.lock().unwrap().inflight(), 0);
        // 之后的增量帧参考关键帧
        assert_eq!(f.sent_frame(100, false, f.plan(0), None).1, Some(key));
    }

    #[test]
    fn a_loss_burst_cuts_the_warm_budget_once_and_clean_reports_release_the_hold() {
        let mut flow = FlowState::default();
        flow.rate = Rate::new(100_000);
        flow.warm_start = Some(WarmStart::new(8_000, WARM_START_DIRECT));
        let now = Instant::now();
        flow.feedback(VideoReport {
            raw_shards_recv: 600,
            raw_shards_lost: 400,
            ..Default::default()
        }, now);
        assert_eq!(flow.bitrate_kbps(), 6_400);
        let clean = now + Duration::from_millis(1100);
        flow.feedback(VideoReport {
            raw_shards_recv: 1000,
            ..Default::default()
        }, clean);
        assert_eq!(flow.bitrate_kbps(), 6_400);
        assert!(!flow.rate.lossy(clean));
        assert!(flow.raw_loss_rate() > LOSS_HIGH);
    }

    #[test]
    fn recovered_random_fec_loss_keeps_rate_only_when_the_queue_is_clean() {
        let report = VideoReport {
            frames: 60,
            stalled: 0,
            raw_shards_recv: 300,
            raw_shards_lost: 100,
            fec_recovered: 30,
        };
        let now = Instant::now();
        let mut wireless = FlowState::default();
        wireless.rate = Rate::new(8000);
        wireless.feedback(report, now);
        assert_eq!(wireless.bitrate_kbps(), 8000);
        assert!(wireless.raw_loss_rate() > LOSS_HIGH);

        let mut congested = FlowState::default();
        congested.rate = Rate::new(8000);
        congested.samples.push_back(Sample {
            arrived: 0,
            before: 0,
            queue: 20.0,
        });
        congested.feedback(report, now);
        assert!(congested.bitrate_kbps() < 8000);
    }

    /// 丢包：超过 LOSS_HIGH 降（每 LOSS_CUT_EVERY 最多一次），LOSS_LOW 到 LOSS_HIGH 之间不再加，少了照常加
    #[test]
    fn heavy_loss_cuts_and_moderate_loss_holds_the_bitrate() {
        let mut r = Rate::new(10_000);
        let t0 = Instant::now();
        r.on_loss(0.2, t0);
        assert_eq!(r.applied, 9_000);
        // 同一段丢包的下一次报告：不再降
        r.on_loss(0.2, t0 + LOSS_CUT_EVERY / 2);
        assert_eq!(r.applied, 9_000);
        r.on_loss(0.2, t0 + LOSS_CUT_EVERY);
        assert_eq!(r.applied, 8_100);
        // 丢得再多也不低于下限
        for i in 2..40 {
            r.on_loss(1.0, t0 + LOSS_CUT_EVERY * i);
        }
        assert_eq!(r.estimate, r.floor());

        let mut r = Rate::new(10_000);
        r.on_loss(0.2, t0);
        let calm = |used| Signals {
            standing: 0.0,
            busy: None,
            used: Some(used),
            srtt: 50.0,
            blocked: false,
            queue_low: QUEUE_LOW_MS,
            queue_high: QUEUE_HIGH_MS,
        };
        let grows = |r: &mut Rate, at: Instant| {
            let before = r.estimate;
            r.update(at, calm(r.estimate));
            r.update(at + Duration::from_millis(100), calm(r.estimate));
            r.raised = None;
            r.estimate > before
        };
        // 5%：不降，也不加
        let t1 = t0 + LOSS_CUT_EVERY * 2;
        r.on_loss(0.05, t1);
        assert_eq!(r.applied, 9_000);
        assert!(!grows(&mut r, t1));
        // 不怎么丢了：照常加
        r.on_loss(0.01, t1 + Duration::from_secs(1));
        assert!(grows(&mut r, t1 + Duration::from_secs(1)));
        // 丢包率很久没更新（画面停了、控制端不报告）：不算数
        r.on_loss(0.05, t1 + Duration::from_secs(2));
        assert!(!grows(&mut r, t1 + Duration::from_secs(2)));
        assert!(grows(&mut r, t1 + Duration::from_secs(2) + LOSS_TTL));
    }

    #[test]
    fn stream_reports_need_enough_recent_frames() {
        let mut f = FlowState::default();
        let now = Instant::now();
        let r = VideoReport {
            frames: 10,
            stalled: 5,
            ..Default::default()
        };
        let target = f.bitrate_kbps();
        f.feedback(r, now);
        f.feedback(r, now + Duration::from_secs(3));
        assert_eq!(f.bitrate_kbps(), target);
        f.feedback(r, now + Duration::from_millis(3500));
        assert_eq!(f.bitrate_kbps(), target * 3 / 4);
    }

    #[test]
    fn missing_video_ack_expires_even_when_control_still_works() {
        let mut flow = FlowState::default();
        flow.on_sent(1, 100);
        flow.pending.front_mut().unwrap().at =
            Instant::now() - ACK_TIMEOUT - Duration::from_secs(1);
        assert!(flow.ack_stalled());
        flow.on_ack(1, None);
        assert!(!flow.ack_stalled());
    }

    /// 在途字节按 码率 × (基础 RTT + 允许排的队) 算；没有在途的帧时再大也能发一帧
    #[test]
    fn the_window_is_bytes_at_the_current_rate() {
        let mut f = FlowState::default();
        f.set_target(4000, true);
        // 还没有 RTT 样本：按 100 ms 算，4000 kbps × 150 ms = 75 000 字节
        assert_eq!(f.window_bytes(), 75_000);
        // min_rtt = 30 ms, jitter = 0 ms -> allowance = 31.6 ms -> 4000 * 61.6 / 8 = 30_800 字节
        f.min_rtt.push(30.0, Instant::now());
        assert_eq!(f.window_bytes(), 30_800);
        assert!(f.can_send(10 * 1024 * 1024));
        f.on_sent(1, 20_800);
        assert!(f.can_send(10_000));
        assert!(!f.can_send(10_001));
        f.on_ack(1, None);
        assert!(f.can_send(10 * 1024 * 1024));
        // 很慢的码率也至少有 16 KiB；很快的码率、很长的 RTT 也不超过上限
        f.set_target(100, true);
        assert_eq!(f.window_bytes(), MIN_WINDOW_BYTES);
        f.set_target(100_000, true);
        // 上限测试模拟已完成升档的稳态。
        f.warm_start = None;
        f.min_rtt.push(5_000.0, Instant::now() + MIN_RTT_WINDOW * 2);
        assert_eq!(f.window_bytes(), MAX_INFLIGHT_BYTES);
        // 帧数也有上限
        f.set_target(4000, true);
        let mut f2 = FlowState::default();
        for seq in 1..=MAX_WINDOW {
            assert!(f2.can_send(1));
            f2.on_sent(seq, 1);
        }
        assert!(!f2.can_send(1));
    }

    #[test]
    fn byte_budget_is_released_by_ack_and_cancelled_frames() {
        let f = Flow::default();
        let stop = AtomicBool::new(false);
        let window = f.state.lock().unwrap().window_bytes();
        let seq = f.sent(window - 100);
        assert!(f.wait_room(100, &stop, Duration::ZERO));
        assert!(!f.wait_room(101, &stop, Duration::ZERO));
        f.ack(seq, None);
        assert!(f.wait_room(MAX_INFLIGHT_BYTES * 2, &stop, Duration::ZERO));
        let seq = f.sent(window);
        assert!(!f.wait_window(60, &stop, Duration::ZERO));
        f.discard(seq);
        assert!(f.wait_window(60, &stop, Duration::ZERO));
        assert_eq!(f.state.lock().unwrap().total, (window - 100) as u64);
    }

    #[test]
    fn stopped_pipeline_cannot_emit_another_frame() {
        assert!(!Flow::default().wait_window(30, &AtomicBool::new(true), Duration::ZERO));
    }

    #[test]
    fn min_rtt_is_a_sliding_window_minimum() {
        let mut f = FlowState::default();
        let t0 = Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        f.min_rtt.push(50.0, at(0));
        f.min_rtt.push(120.0, at(1));
        f.min_rtt.push(80.0, at(2));
        assert_eq!(f.rtt().1, 50.0);
        // 50 过了窗口：最小值是窗口里剩下的 80，而不是刚来的那个样本
        f.min_rtt.push(200.0, at(11));
        assert_eq!(f.rtt().1, 80.0);
        f.min_rtt.push(300.0, at(13));
        assert_eq!(f.rtt().1, 200.0);
        // 很久没有样本（画面静止）也保留最后的值，下一个样本来了再替换
        f.min_rtt.push(250.0, at(100));
        assert_eq!(f.rtt().1, 250.0);
    }

    /// 到达时刻和发送时刻不在同一个时钟上：只看比最快的时候慢了多少
    #[test]
    fn queue_delay_is_relative_to_the_fastest_frame() {
        let mut f = FlowState::default();
        assert_eq!(f.queue_delay(), None);
        // 控制端的时钟比这边早了一小时；第 1 帧网络上用了 20 ms，第 2 帧 70 ms
        let skew = 3_600_000_000u64;
        let sent = |f: &mut FlowState, seq: u32, at_ms: u64| {
            f.on_sent(seq, 100);
            f.pending.back_mut().unwrap().at = f.epoch + Duration::from_millis(at_ms);
        };
        sent(&mut f, 1, 0);
        f.on_ack(1, Some(skew + 20_000));
        assert_eq!(f.queue_delay(), Some(0.0));
        sent(&mut f, 2, 100);
        f.on_ack(2, Some(skew + 170_000));
        assert!((f.queue_delay().unwrap() - 50.0).abs() < 1e-6);
        // 没报到达时刻的确认不动它
        sent(&mut f, 3, 200);
        f.on_ack(3, None);
        assert!((f.queue_delay().unwrap() - 50.0).abs() < 1e-6);
    }

    // ───────────────────────────── 码率控制 ─────────────────────────────

    /// 模拟的一条路：瓶颈链路有 `kbps` 的带宽和无限大的缓冲区，单程 `prop_ms`
    struct Link {
        kbps: f64,
        prop_ms: f64,
        /// 瓶颈链路什么时候发完手里的（毫秒）
        free: f64,
    }

    impl Link {
        fn new(kbps: f64, prop_ms: f64) -> Self {
            Self {
                kbps,
                prop_ms,
                free: 0.0,
            }
        }

        /// `at` 毫秒时发出一帧：返回 (开始到达控制端, 确认回到被控端) 的时刻（毫秒）
        fn send(&mut self, at: f64, bytes: usize) -> (f64, f64) {
            let start = at.max(self.free);
            self.free = start + bytes as f64 * 8.0 / self.kbps;
            (start + self.prop_ms, self.free + 2.0 * self.prop_ms)
        }
    }

    /// 一个跑着的会话：编码器每帧按 [`FlowState::bitrate_kbps`] 出一帧，在途字节不够就跳过这一帧，
    /// 控制端每帧都确认
    struct Sim {
        f: FlowState,
        link: Link,
        t0: Instant,
        /// 现在（毫秒）
        now: f64,
        seq: u32,
        /// (确认回来的时刻, 序号, 开始到达的时刻（控制端的时钟，微秒）)
        acks: VecDeque<(f64, u32, u64)>,
        /// 最近一秒发出的每一帧：(发出的时刻, 排了多久的队)，毫秒
        queues: VecDeque<(f64, f64)>,
        fps: u8,
    }

    impl Sim {
        fn new(target: u32, link: Link) -> Self {
            let mut f = FlowState::default();
            f.set_target(target, true);
            let t0 = f.epoch;
            Self {
                f,
                link,
                t0,
                now: 0.0,
                seq: 0,
                acks: VecDeque::new(),
                queues: VecDeque::new(),
                fps: 60,
            }
        }

        fn at(&self, ms: f64) -> Instant {
            self.t0 + Duration::from_secs_f64(ms / 1000.0)
        }

        /// 跑 `secs` 秒
        fn run(&mut self, secs: f64) {
            let frame = 1000.0 / self.fps as f64;
            let end = self.now + secs * 1000.0;
            while self.now < end {
                while let Some(&(t, seq, arrived)) = self.acks.front() {
                    if t > self.now {
                        break;
                    }
                    self.acks.pop_front();
                    self.f.on_ack_at(seq, Some(arrived), self.at(t));
                }
                let bytes = frame_bytes(self.f.bitrate_kbps(), self.fps);
                if !self.f.can_send(bytes) {
                    self.f.note_blocked();
                } else {
                    self.seq += 1;
                    self.f.on_sent_at(self.seq, bytes, self.at(self.now));
                    let (first, ack) = self.link.send(self.now, bytes);
                    // 控制端的时钟比这边早 5 秒
                    let arrived = ((first + 5000.0) * 1000.0) as u64;
                    self.acks.push_back((ack, self.seq, arrived));
                    self.queues
                        .push_back((self.now, first - self.link.prop_ms - self.now));
                }
                self.now += frame;
                while self
                    .queues
                    .front()
                    .is_some_and(|&(t, _)| t < self.now - 1000.0)
                {
                    self.queues.pop_front();
                }
            }
        }

        /// 最近一秒排队最长的一帧（毫秒）
        fn worst_queue(&self) -> f64 {
            self.queues.iter().map(|&(_, q)| q).fold(0.0, f64::max)
        }
    }

    /// 网络通畅：一直是画质设置里的码率，不排队
    #[test]
    fn a_clear_path_keeps_the_target() {
        let mut s = Sim::new(8000, Link::new(50_000.0, 20.0));
        s.run(10.0);
        assert_eq!(s.f.bitrate_kbps(), 8000);
        assert!(s.worst_queue() < 1.0, "{}", s.worst_queue());
    }

    /// 带宽比码率低：几百毫秒之内降到带宽以下，之后围着带宽上下，排队不超过允许的
    #[test]
    fn follows_a_bandwidth_drop_quickly() {
        let mut s = Sim::new(8000, Link::new(50_000.0, 20.0));
        s.run(3.0);
        s.link.kbps = 3000.0;
        s.run(0.5);
        let kbps = s.f.bitrate_kbps();
        assert!(kbps <= 3000, "{kbps}");
        s.run(10.0);
        let kbps = s.f.bitrate_kbps();
        assert!((2000..=3400).contains(&kbps), "{kbps}");
        assert!(s.worst_queue() < 80.0, "{}", s.worst_queue());
        // 带宽回来了：逐步回到画质设置里的码率
        s.link.kbps = 50_000.0;
        s.run(15.0);
        assert_eq!(s.f.bitrate_kbps(), 8000);
    }

    /// 一开始码率就比带宽高：在途字节限住了排队，码率很快降下来
    #[test]
    fn starts_too_high() {
        let mut s = Sim::new(8000, Link::new(2000.0, 40.0));
        s.run(2.0);
        let kbps = s.f.bitrate_kbps();
        assert!(kbps <= 2000, "{kbps}");
        s.run(10.0);
        assert!(s.worst_queue() < 100.0, "{}", s.worst_queue());
    }

    /// 路本身变慢了（换了路由，单程多了 40 ms）：降两次之后以新的时延为基准，再回到原来的码率
    #[test]
    fn a_slower_route_is_not_congestion() {
        let mut s = Sim::new(4000, Link::new(50_000.0, 20.0));
        s.run(3.0);
        s.link.prop_ms = 60.0;
        let mut low = u32::MAX;
        for _ in 0..30 {
            s.run(0.1);
            low = low.min(s.f.bitrate_kbps());
        }
        // 只降了两次
        assert!((2800..4000).contains(&low), "{low}");
        s.run(10.0);
        assert_eq!(s.f.bitrate_kbps(), 4000);
        assert!(s.worst_queue() < 1.0, "{}", s.worst_queue());
    }

    /// 偶尔一帧慢（Wi-Fi 的抖动）不算拥塞：看的是最近几帧里最少的
    #[test]
    fn a_single_slow_frame_is_not_congestion() {
        let mut r = Rate::new(4000);
        let now = Instant::now();
        let s = |standing| Signals {
            standing,
            busy: None,
            used: Some(4000.0),
            srtt: 50.0,
            blocked: false,
            queue_low: QUEUE_LOW_MS,
            queue_high: QUEUE_HIGH_MS,
        };
        // 最小值低于门槛：不降
        r.update(now, s(QUEUE_HIGH_MS));
        assert_eq!(r.applied, 4000);
        r.update(now, s(QUEUE_HIGH_MS + 1.0));
        assert_eq!(r.applied, 3200);
    }

    /// 在途字节把队压在门槛以下、只好跳帧：也算拥塞。没排队时被挡住不算（大的关键帧独自在路上）
    #[test]
    fn window_limited_while_queueing_is_congestion() {
        let now = Instant::now();
        let s = |standing, blocked| Signals {
            standing,
            busy: Some(3000.0),
            used: Some(4000.0),
            srtt: 50.0,
            blocked,
            queue_low: QUEUE_LOW_MS,
            queue_high: QUEUE_HIGH_MS,
        };
        let mut r = Rate::new(4000);
        r.update(now, s(QUEUE_LOW_MS - 1.0, true));
        r.update(now, s(QUEUE_HIGH_MS - 1.0, false));
        assert_eq!(r.applied, 4000);
        r.update(now, s(QUEUE_LOW_MS + 1.0, true));
        assert_eq!(r.applied, 2550);
    }

    /// 画面静止、编码器用不了多少码率时不往上加；用起来了才加
    #[test]
    fn no_raise_without_evidence() {
        let mut r = Rate::new(4000);
        r.estimate = 1000.0;
        r.applied = 1000;
        let t0 = Instant::now();
        let idle = Signals {
            standing: 0.0,
            busy: None,
            used: Some(100.0),
            srtt: 50.0,
            blocked: false,
            queue_low: QUEUE_LOW_MS,
            queue_high: QUEUE_HIGH_MS,
        };
        for i in 0..100 {
            r.update(t0 + Duration::from_millis(i * 100), idle);
        }
        assert_eq!(r.applied, 1000);
        for i in 100..200 {
            let busy = Signals {
                used: Some(r.estimate),
                ..idle
            };
            r.update(t0 + Duration::from_millis(i * 100), busy);
        }
        assert!(r.applied > 2500, "{}", r.applied);
    }

    /// 关闭自适应：编码器与在途窗口均严格按用户设定的目标码率工作，短暂抖动/丢包绝不限流降帧；
    /// 重新打开自适应后立即切回网络估测；码率目标变化时重置估测。
    #[test]
    fn fixed_bitrate() {
        let mut s = Sim::new(8000, Link::new(2000.0, 20.0));
        s.f.set_target(8000, false);
        s.run(5.0);
        assert_eq!(s.f.bitrate_kbps(), 8000);
        // 在途窗口按用户目标 8000 kbps 计算，不被降速后的网络估测（< 3000 kbps）压扁
        let fixed_window = s.f.window_bytes();
        s.f.set_target(8000, true);
        assert!(s.f.bitrate_kbps() < 3000, "{}", s.f.bitrate_kbps());
        let adaptive_window = s.f.window_bytes();
        assert!(
            fixed_window > adaptive_window * 2,
            "fixed window {fixed_window} should not be throttled down to adaptive window {adaptive_window}"
        );
        s.f.set_target(1000, true);
        assert_eq!(s.f.bitrate_kbps(), 1000);
    }

    /// 关闭自适应 + 足够带宽 + 丢包/抖动冲击：保持稳定目标码率与满帧率不掉帧
    #[test]
    fn fixed_bitrate_holds_target_and_fps_under_jitter_and_loss() {
        let mut s = Sim::new(30_000, Link::new(100_000.0, 10.0));
        s.f.set_target(30_000, false);
        s.run(1.0);
        // 注入高丢包报告（若是自适应会直接砍码率）
        let t = s.at(s.now);
        s.f.feedback(
            VideoReport {
                frames: 60,
                stalled: 20,
                fec_recovered: 0,
                raw_shards_recv: 100,
                raw_shards_lost: 25,
            },
            t,
        );
        let before = s.seq;
        s.run(2.0);
        let sent = s.seq - before;
        assert_eq!(s.f.bitrate_kbps(), 30_000);
        // 2 秒 @ 60fps 应稳定发出约 120 帧，不被窗口限流砍半
        assert!(
            sent >= 115,
            "fixed bitrate dropped fps under loss: sent={sent}"
        );
    }

    /// 往上加的时候不是每一点变化都交给编码器
    #[test]
    fn small_changes_are_not_applied() {
        let mut r = Rate::new(4000);
        r.estimate = 2000.0;
        r.applied = 2000;
        r.estimate = 2090.0;
        r.apply();
        assert_eq!(r.applied, 2000);
        r.estimate = 2100.0;
        r.apply();
        assert_eq!(r.applied, 2100);
        r.estimate = 2099.0;
        r.apply();
        assert_eq!(r.applied, 2099);
    }

    #[test]
    fn adaptive_queue_thresholds_scale_with_rtt_and_jitter() {
        let mut f = FlowState::default();
        // 无样本时保持稳健默认值
        assert_eq!(
            f.queue_thresholds(),
            (QUEUE_LOW_MS, QUEUE_HIGH_MS, QUEUE_ALLOWANCE_MS)
        );
        // 干净局域网（min_rtt = 2ms, jitter = 0）：自动收紧队列压低延迟
        let now = Instant::now();
        f.min_rtt.push(2.0, now);
        let (low_lan, high_lan, allow_lan) = f.queue_thresholds();
        assert!(high_lan <= 13.0 && allow_lan <= 28.0);
        assert!(low_lan < high_lan);
        // 高抖动公网（min_rtt = 50ms, jitter = 12ms）：平滑放宽保护阈值防锯齿砍码率
        f.min_rtt.push(50.0, now + MIN_RTT_WINDOW * 2);
        f.owd_jitter_ms = 12.0;
        let (_, high_wan, allow_wan) = f.queue_thresholds();
        assert!(high_wan >= 36.0 && allow_wan >= 50.0);
    }

    #[test]
    fn wait_room_for_fps_handles_oversized_frame_without_false_congestion() {
        let f = Flow::default();
        {
            let mut s = f.state.lock().unwrap();
            s.set_target(12_000, true);
            s.warm_start = None;
            s.min_rtt.push(4.0, Instant::now()); // window ~ 40 KB, avg frame @ 60fps = 25 KB
        }
        let stop = AtomicBool::new(false);
        // 在途只有 10 KB（< avg 25 KB 及 eff_window/2），切屏突然编出 80 KB 大 P 帧：不应被锁死也不得误记 blocked 砍码率
        let seq1 = f.sent(10_000);
        assert!(f.wait_room_for_fps(80_000, 60, &stop, Duration::ZERO));
        assert!(!f.state.lock().unwrap().blocked);
        // 若在途已超过 avg，暂时等待但也绝不能误记 blocked（当在途未达半窗）
        let seq2 = f.sent(16_000); // pending = 26_000 > avg(25_000), eff_window = 50_000 -> wait without blocked until close
        assert!(!f.wait_room_for_fps(80_000, 60, &stop, Duration::ZERO));
        f.ack(seq1, None);
        f.ack(seq2, None);
        assert!(f.wait_room_for_fps(80_000, 60, &stop, Duration::ZERO));
    }

    /// 低熵/相似背景画面：实际输出仅 25%~40% 估计码率且链路零排队时，估测码率能平滑恢复而非永久锁死
    #[test]
    fn uniform_background_low_entropy_recovers_bitrate() {
        let mut r = Rate::new(16_000);
        r.estimate = 3_000.0;
        r.applied = 3_000;
        let t0 = Instant::now();
        for i in 0..80 {
            let s = Signals {
                standing: 0.0,
                busy: None,
                used: Some(r.estimate * 0.30),
                srtt: 20.0,
                blocked: false,
                queue_low: QUEUE_LOW_MS,
                queue_high: QUEUE_HIGH_MS,
            };
            r.update(t0 + Duration::from_millis(i * 100), s);
        }
        assert!(
            r.applied > 9_000,
            "low-entropy scene should recover bitrate, got {}",
            r.applied
        );
    }

    /// 链路无排队且在途只有 1 帧时，低码率下的突发交互帧直接放行，不硬卡 1 个 RTT
    #[test]
    fn can_send_encoded_does_not_stall_on_single_inflight_when_clean() {
        let mut f = FlowState::default();
        f.set_target(3_000, true);
        f.min_rtt.push(15.0, Instant::now());
        // 发出一帧 12KB 在途帧，尚未排队
        f.on_sent(1, 12_000);
        // 紧接着来一帧 48KB 滚屏突发帧：链路无排队且仅 1 帧在途，应立刻放行
        assert!(f.can_send_encoded(48_000, 60));
    }

    /// 大面积纯白/低熵画面仅输出 ~2 KB 小帧时，遭遇 25ms 调度/Wi-Fi 抖动绝不能把信源码率误判为链路瓶颈砍掉码率
    #[test]
    fn white_screen_jitter_does_not_poison_bitrate() {
        let mut f = FlowState::default();
        f.set_target(30_000, true);
        f.warm_start = None;
        let t0 = f.epoch;
        let skew_us = 1_000_000u64;
        // 先建立正常 RTT/OWD 基准（min_rtt = 20ms, OWD = 10ms）
        for i in 0..10u64 {
            let seq = (i + 1) as u32;
            let sent_ms = i * 20;
            f.on_sent_at(seq, 2_000, t0 + Duration::from_millis(sent_ms));
            f.on_ack_at(
                seq,
                Some(skew_us + sent_ms * 1000 + 10_000),
                t0 + Duration::from_millis(sent_ms + 20),
            );
        }
        // 紧接着出现持续 25ms 的轻度单向抖动，但每帧依然只有 2 KB（纯白/静止主导）
        for i in 10..40u64 {
            let seq = (i + 1) as u32;
            let sent_ms = i * 20;
            f.on_sent_at(seq, 2_000, t0 + Duration::from_millis(sent_ms));
            f.on_ack_at(
                seq,
                Some(skew_us + sent_ms * 1000 + 35_000),
                t0 + Duration::from_millis(sent_ms + 45),
            );
        }
        assert_eq!(f.bitrate_kbps(), 30_000);
    }

    /// 历史拥塞降流后，偶尔短促滚屏（250ms 级突发 + 2s 停顿）能在干净链路上零卡顿流水线并发并快速拉回码率
    #[test]
    fn occasional_short_scroll_recovers_fast_without_wait_window_stall() {
        let f = Flow::default();
        let t0 = f.state.lock().unwrap().epoch;
        {
            let mut s = f.state.lock().unwrap();
            s.set_target(30_000, true);
            s.warm_start = None;
            s.min_rtt.push(15.0, t0);
            s.last_owd_ms = Some(10.0);
            s.rate.estimate = 6_000.0;
            s.rate.applied = 6_000;
            s.rate.capacity = Some(6_500.0);
            s.rate.capacity_at = Some(t0);
            s.rate.last_cut = Some(t0);
        }
        let stop = AtomicBool::new(false);
        // 已有 1 帧较大突发帧在途且链路无排队时，wait_window 允许第 2 帧流水线起编且不误记 blocked
        let s1 = f.sent(40_000);
        assert!(f.wait_window(60, &stop, Duration::ZERO));
        assert!(!f.state.lock().unwrap().blocked);
        f.ack(s1, None);

        // 经过 CLEAN_RECOVERY_AFTER 与 CAPACITY_TTL 后，进行 3 次间隔 2 秒、每次仅 260ms 的短促滚屏
        let mut s = f.state.lock().unwrap();
        let skew_us = 2_000_000u64;
        let mut seq = 100u32;
        for burst in 0..3u64 {
            let base_ms = 7_000 + burst * 2_000;
            for step in 0..14u64 {
                seq += 1;
                let sent_ms = base_ms + step * 20;
                // 每次短促滚屏输出 ~20 KB/帧（约 8 Mbps），链路干净无排队
                s.on_sent_at(seq, 20_000, t0 + Duration::from_millis(sent_ms));
                s.on_ack_at(
                    seq,
                    Some(skew_us + sent_ms * 1000 + 8_000),
                    t0 + Duration::from_millis(sent_ms + 16),
                );
            }
        }
        assert!(
            s.bitrate_kbps() >= 10_000,
            "occasional short scrolls should recover quickly, got {}",
            s.bitrate_kbps()
        );
    }

    /// 降流两次排队仍不消退并触发 Rebase 时，应立即还原该轮误降的码率上限而非留待慢爬恢复
    #[test]
    fn rebase_restores_pre_episode_bitrate() {
        let mut r = Rate::new(20_000);
        let t0 = Instant::now();
        let s = Signals {
            standing: 60.0,
            busy: Some(50_000.0),
            used: Some(20_000.0),
            srtt: 60.0,
            blocked: false,
            queue_low: QUEUE_LOW_MS,
            queue_high: QUEUE_HIGH_MS,
        };
        assert_eq!(r.update(t0, s), Verdict::Keep);
        assert_eq!(r.applied, 18_000);
        assert_eq!(r.update(t0 + Duration::from_millis(200), s), Verdict::Keep);
        assert_eq!(r.applied, 16_200);
        assert_eq!(
            r.update(t0 + Duration::from_millis(400), s),
            Verdict::Rebase
        );
        assert_eq!(r.estimate, 20_000.0);
        assert_eq!(r.applied, 20_000);
    }

    #[test]
    fn warm_start_caps_bitrate_and_window_and_survives_post_hello_settings() {
        let mut f = FlowState::default();
        f.set_target(40_000, true);
        assert_eq!(f.bitrate_kbps(), WARM_START_RELAY_KBPS);
        assert_eq!(f.window_bytes(), 93_750);

        f.on_sent(1, 30_000);
        f.set_target(28_000, true);
        assert_eq!(f.bitrate_kbps(), WARM_START_RELAY_KBPS);
        assert_eq!(f.window_bytes(), 93_750);
    }

    #[test]
    fn relay_fallback_isolates_direct_rate_and_clamps_conservatively() {
        let mut f = FlowState::default();
        f.set_target(35_000, true);
        f.path_changed_to(Via::Direct, false, Some(16.0));
        assert_eq!(f.bitrate_kbps(), WARM_START_DIRECT_KBPS);
        f.warm_start = None;
        f.rate.estimate = 35_000.0;
        f.rate.applied = 35_000;
        f.raw_loss_rate = 0.05;
        f.on_sent(1, 50_000);

        f.path_changed_to(Via::Relay, true, Some(22.0));
        assert_eq!(f.bitrate_kbps(), RELAY_FALLBACK_START_KBPS);
        assert!(f.rate.estimate <= RELAY_FALLBACK_MAX_KBPS);
        assert_eq!(f.raw_loss_rate(), 0.0);
        assert!(
            f.window_bytes() < 60_000,
            "relay fallback window too wide: {}",
            f.window_bytes()
        );

        f.path_changed_to(Via::Direct, false, Some(2.0));
        assert_eq!(f.bitrate_kbps(), WARM_START_LAN_KBPS);
    }

    #[test]
    fn extreme_quality_uses_a_conservative_relay_warm_start() {
        assert_eq!(Rate::new(150_000).floor(), 1_000.0);
        let mut sim = Sim::new(150_000, Link::new(1_200.0, 20.0));
        assert_eq!(sim.f.bitrate_kbps(), WARM_START_RELAY_KBPS);

        sim.run(10.0);
        assert!(
            sim.worst_queue() < 120.0,
            "relay queue reached {:.1} ms",
            sim.worst_queue()
        );

        sim.link.kbps = 300_000.0;
        sim.f.path_changed_to(Via::Direct, false, Some(61.0));
        assert_eq!(sim.f.bitrate_kbps(), WARM_START_DIRECT_KBPS);
        sim.run(3.0);
        assert_eq!(sim.f.bitrate_kbps(), 150_000);
        assert!(
            sim.worst_queue() < 120.0,
            "public direct queue reached {:.1} ms",
            sim.worst_queue()
        );
    }

    #[test]
    fn high_refresh_direct_streams_reach_their_budget_without_building_a_queue() {
        for fps in [144, 165, 180, 240] {
            let mut sim = Sim::new(12_000, Link::new(300_000.0, 5.0));
            sim.f.path_changed_to(Via::Direct, false, Some(10.0));
            sim.run(3.0);
            sim.fps = fps;
            sim.f.set_target(150_000, true);
            sim.run(3.0);
            let before = sim.seq;
            sim.run(1.0);
            let frames = sim.seq - before;
            let queue = sim.worst_queue();
            eprintln!("fps={fps} frames={frames} kbps={} queue={queue:.1}ms", sim.f.bitrate_kbps());
            assert_eq!(sim.f.bitrate_kbps(), 150_000);
            assert!(frames + 1 >= u32::from(fps));
            assert!(queue < 10.0);
        }
    }

    #[test]
    fn raising_quality_does_not_burst_past_the_active_link() {
        for bandwidth in [24_000.0, 300_000.0] {
            let mut sim = Sim::new(20_000, Link::new(bandwidth, 5.0));
            sim.f.path_changed_to(Via::Direct, false, Some(10.0));
            sim.fps = 90;
            sim.run(3.0);
            let previous = sim.f.bitrate_kbps();
            let before = sim.seq;
            sim.fps = 120;
            sim.f.set_target(150_000, true);
            let initial = sim.f.bitrate_kbps();
            sim.run(1.0);
            let frames = sim.seq - before;
            let queued = sim.worst_queue();
            eprintln!("link={bandwidth} initial={initial} frames={frames} queued={queued:.1}ms");
            assert!(initial <= previous);
            assert!(frames >= 105, "only {frames} frames in the first second");
            assert!(queued < 35.0, "queue grew to {queued:.1} ms");
            sim.run(2.0);
            if bandwidth > 150_000.0 {
                assert_eq!(sim.f.bitrate_kbps(), 150_000);
            } else {
                assert!(sim.f.bitrate_kbps() < 30_000);
            }
        }
    }

    #[test]
    fn raising_a_cap_preserves_a_congested_paths_estimate() {
        let mut sim = Sim::new(60_000, Link::new(12_000.0, 18.0));
        sim.run(6.0);
        let before = sim.f.bitrate_kbps();
        assert!(before < 20_000);
        sim.f.set_target(150_000, true);
        assert_eq!(sim.f.bitrate_kbps(), before);
        sim.f.set_target(150_000, false);
        assert_eq!(sim.f.bitrate_kbps(), 150_000);
        sim.f.set_target(150_000, true);
        assert_eq!(sim.f.bitrate_kbps(), before);
    }

    #[test]
    fn high_quality_lan_switch_recovers_quickly_without_queueing() {
        let mut sim = Sim::new(150_000, Link::new(300_000.0, 1.0));
        sim.f.path_changed_to(Via::Direct, false, Some(2.0));
        assert_eq!(sim.f.bitrate_kbps(), WARM_START_LAN_KBPS);

        sim.run(1.0);
        assert_eq!(sim.f.bitrate_kbps(), 150_000);
        assert!(
            sim.worst_queue() < 15.0,
            "LAN queue reached {:.1} ms",
            sim.worst_queue()
        );
    }

    #[test]
    fn warm_start_exits_and_locks_on_congestion() {
        let mut s = Sim::new(40_000, Link::new(6_000.0, 20.0));
        s.run(4.0);
        let kbps = s.f.bitrate_kbps();
        assert!(
            kbps <= 7_000,
            "should converge near 6 Mbps bottleneck, got {kbps}"
        );
        assert!(
            s.worst_queue() < 100.0,
            "worst queue too high: {}",
            s.worst_queue()
        );
    }

    #[test]
    fn warm_start_quantizes_encoder_bitrate_steps() {
        let mut f = FlowState::default();
        f.set_target(30_000, true);
        let t0 = Instant::now();
        let mut last_kbps = f.bitrate_kbps();
        let mut transitions = 0usize;
        for i in 1..=200u32 {
            let sent_at = t0 + Duration::from_millis(i as u64 * 16);
            let ack_at = sent_at + Duration::from_millis(20);
            f.on_sent_at(i, 12_000, sent_at);
            f.on_ack_at(
                i,
                Some(ack_at.duration_since(t0).as_micros() as u64),
                ack_at,
            );
            let cur = f.bitrate_kbps();
            if cur != last_kbps {
                assert!(cur > last_kbps, "warm-start bitrate should be monotonic");
                transitions += 1;
                last_kbps = cur;
            }
        }
        assert_eq!(
            last_kbps, 30_000,
            "should finish ramp at full target bitrate"
        );
        assert!(
            transitions <= 12,
            "expected <= 12 stepped encoder reconfigures during warm-start, got {transitions}"
        );
    }
}
