//! 画面、声音走哪条路（被控端决定，见 `airhand_proto` 的"直连"）。
//!
//! 被控端每 [`PROBE_EVERY`] 在中转、直连上各发一个探测（控制数据报 `HostDatagram::Probe`），控制端从同一条路回答（`Echo`），
//! 被控端就知道每条路的往返时延（和画面一样要经过中转的两段、中转本身）。每条路取最近 [`SAMPLES`] 次
//! （约 6 秒）里**最小**的：这是路本身的时延。画面走的那条路上难免排一点队（码率控制允许几十毫秒），
//! 拿排着队的时延去和闲着的那条比，就会换过去、那边又排上队、再换回来；排队归码率控制管（`crate::flow`），
//! 仅当两条路都有新探测结果、健康中转连续三次快过直连 100ms 以上时，才因延迟切走。
//!
//! * 直连有探测回声时优先走直连，首次需要量出稳定 RTT，之前掉线后需等 [`HOLD_AFTER_LOSS`]；
//! * 直连 [`dead_after`] 没有回声（断了，或者堵死了），马上换回中转，并且说明在途的帧丢了
//!   （[`Switch::lost`]：被控端随即编一个关键帧、不再等那些帧的确认）；之后 [`HOLD_AFTER_LOSS`] 内不换回去。

use std::collections::VecDeque;
use std::time::Duration;

use tokio::time::Instant;

use super::{PathKind, Via};

/// 多久探测一次
pub const PROBE_EVERY: Duration = Duration::from_millis(250);
/// 每条路取最近这么多次（约 6 秒）里最小的，既能滤除单帧排队，也能在网络好转后更快收敛到新的低延迟基准
pub const SAMPLES: usize = 24;
/// 至少这么多次才算量出来了
const MIN_SAMPLES: usize = 3;
/// 局域网 / 超低延迟 P2P 首轮探针直接秒切的安全 RTT 上限（毫秒）
const LAN_FAST_SWITCH_MS: f64 = 15.0;
/// 直连恢复后需持续收到回声的时间，与退避窗口并行计时
pub const SWITCH_AFTER: Duration = Duration::from_secs(2);
/// 直连首次出问题之后这么久不换回去；若短时间内连续掉直连，则按 [`HOLD_BACKOFF`] 指数退避防抖
pub const HOLD_AFTER_LOSS: Duration = Duration::from_secs(5);
const HOLD_BACKOFF: [Duration; 4] = [
    HOLD_AFTER_LOSS,
    Duration::from_secs(12),
    Duration::from_secs(20),
    Duration::from_secs(35),
];
/// 在直连上连续稳定运行超过这么久，重置连续掉线退避计数
const STABLE_DIRECT_RESET: Duration = Duration::from_secs(30);
const DIRECT_DEGRADED_RTT_RATIO: f64 = 1.5;
const DIRECT_DEGRADED_RTT_PAD_MS: f64 = 25.0;
const RELAY_ADVANTAGE_MS: f64 = 100.0;
const ROUTE_ADVANTAGE_SAMPLES: u8 = 3;
/// LAN 失去所有回声和数据且另一路已确认健康时，等六轮再恢复画面。
const LAN_FAILOVER_AFTER: Duration = Duration::from_millis(1500);

/// 一条路这么久没有回声/双向活跃确认就算断了：至少 5 秒（约 20 轮探测，过滤 Android Wi-Fi 后台扫描与公网瞬时突发），
/// 往返时延长的路按 10 个往返算，上限 8 秒保证真正黑洞时及时切回中转
pub fn dead_after(rtt_ms: Option<f64>) -> Duration {
    let rtt = Duration::from_secs_f64(rtt_ms.unwrap_or(0.0) / 1000.0);
    (rtt * 10).clamp(Duration::from_secs(5), Duration::from_secs(8))
}

/// 换路
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Switch {
    pub to: Via,
    /// 换走是因为直连断了：在途的帧到不了
    pub lost: bool,
}

#[derive(Default)]
struct Path {
    rtts: VecDeque<f64>,
    last: Option<Instant>,
    // ACK 只能证明路径活跃，不能替代新的 RTT 测量。
    last_sample: Option<Instant>,
}

impl Path {
    fn sample(&mut self, rtt_ms: f64, now: Instant) {
        if self.rtts.len() == SAMPLES {
            self.rtts.pop_front();
        }
        self.rtts.push_back(rtt_ms);
        self.last_sample = Some(now);
        self.last = Some(now);
    }

    /// 刷新已建基线路径的活跃时刻（如收到经认证的控制数据报），不污染 RTT 样本
    fn touch(&mut self, now: Instant) {
        if self.last.is_some_and(|prev| now > prev) {
            self.last = Some(now);
        }
    }

    /// 最近这些次里最小的（毫秒，路本身的时延）；次数还不够时为 `None`
    fn rtt(&self) -> Option<f64> {
        if self.rtts.len() < MIN_SAMPLES {
            return None;
        }
        self.rtts.iter().copied().reduce(f64::min)
    }

    /// 最近一次探测的瞬时往返时延（毫秒），用于实时感知单路拥塞劣化（如中转被打满）
    fn latest_rtt(&self) -> Option<f64> {
        self.rtts.back().copied()
    }

    fn fresh_sample(&self, now: Instant) -> bool {
        self.last_sample
            .is_some_and(|at| now.saturating_duration_since(at) <= PROBE_EVERY * 3)
    }

    /// 最近有回声或真实数据
    fn alive(&self, now: Instant) -> bool {
        self.last
            .is_some_and(|t| now.saturating_duration_since(t) < dead_after(self.rtt()))
    }
}

/// 一条直连从通了到断了，画面、声音走哪条路（见模块说明）
pub struct Selector {
    relay: Path,
    direct: Path,
    media: Via,
    direct_kind: PathKind,
    /// 掉线后从何时开始重新持续收到直连回声
    recovered_since: Option<Instant>,
    /// 这之前不换到直连（它刚出过问题）
    hold_until: Option<Instant>,
    /// 走过直连了（第一次换过去不用等）
    used_direct: bool,
    /// 当前这次切入直连的时刻（稳定满 [`STABLE_DIRECT_RESET`] 后复位退避）
    direct_since: Option<Instant>,
    /// 连续非正常掉直连次数（用于指数退避防抖，防止每 5 秒反复横跳）
    loss_streak: usize,
    faster_relay_samples: u8,
    last_comparison: Option<Instant>,
}

impl Default for Selector {
    fn default() -> Self {
        Self::with_direct_kind(PathKind::P2p)
    }
}

impl Selector {
    pub fn with_direct_kind(direct_kind: PathKind) -> Self {
        Self {
            relay: Path::default(),
            direct: Path::default(),
            media: Via::Relay,
            direct_kind,
            recovered_since: None,
            hold_until: None,
            used_direct: false,
            direct_since: None,
            loss_streak: 0,
            faster_relay_samples: 0,
            last_comparison: None,
        }
    }

    /// 局域网或超低延迟 P2P 首轮探测 <= 15ms 时，第 1 个 Echo 即可触发快速切换
    pub fn can_fast_switch_lan(&self) -> bool {
        self.direct_kind != PathKind::Relay
            && !self.used_direct
            && self.hold_until.is_none()
            && self
                .direct
                .latest_rtt()
                .is_some_and(|r| r <= LAN_FAST_SWITCH_MS)
    }

    /// 现在走哪条路
    pub fn media(&self) -> Via {
        self.media
    }

    /// 一条路的往返时延（毫秒），给日志看
    pub fn rtt(&self, via: Via) -> Option<f64> {
        self.path(via).rtt()
    }

    /// 一条路最近一次探测的瞬时往返时延（毫秒），供 SBD 熔断器实时感知劣化
    pub fn latest_rtt(&self, via: Via) -> Option<f64> {
        self.path(via).latest_rtt()
    }

    fn path(&self, via: Via) -> &Path {
        match via {
            Via::Relay => &self.relay,
            Via::Direct => &self.direct,
        }
    }

    fn note_loss(&mut self, now: Instant) {
        self.direct = Path::default();
        self.recovered_since = None;
        if self
            .direct_since
            .is_some_and(|since| now.saturating_duration_since(since) >= STABLE_DIRECT_RESET)
        {
            self.loss_streak = 0;
        }
        let hold = HOLD_BACKOFF[self.loss_streak.min(HOLD_BACKOFF.len() - 1)];
        self.loss_streak = self.loss_streak.saturating_add(1);
        self.direct_since = None;
        self.faster_relay_samples = 0;
        self.hold_until = Some(now + hold);
    }

    /// `via` 上的探测弹回来了，用了 `rtt_ms`
    pub fn sample(&mut self, via: Via, rtt_ms: f64, now: Instant) {
        match via {
            Via::Relay => self.relay.sample(rtt_ms, now),
            Via::Direct => self.direct.sample(rtt_ms, now),
        }
    }

    /// 媒体通道（如直连视频 ACK/保活）收到了真实数据，刷新 `via` 的活跃时间，避免单向高负载下误判探针失联
    pub fn touch(&mut self, via: Via, now: Instant) {
        match via {
            Via::Relay => self.relay.touch(now),
            Via::Direct => self.direct.touch(now),
        }
    }

    /// 往直连上写画面失败了，画面的写任务放弃了直连上的流（还没送到的帧随之丢了）：当它断了。
    /// 不管现在走的是哪条路都是一次"断了"：丢了的帧要靠关键帧补上，码率控制也不能再等它们的确认
    pub fn broken(&mut self, now: Instant) -> Switch {
        self.media = Via::Relay;
        self.note_loss(now);
        Switch {
            to: Via::Relay,
            lost: true,
        }
    }

    fn direct_is_degraded(&self) -> bool {
        self.direct
            .latest_rtt()
            .zip(self.direct.rtt())
            .is_some_and(|(latest, baseline)| {
                latest > baseline * DIRECT_DEGRADED_RTT_RATIO + DIRECT_DEGRADED_RTT_PAD_MS
            })
    }

    fn relay_is_fresh_and_healthy(&self, now: Instant) -> bool {
        self.relay.fresh_sample(now)
            && self
                .relay
                .latest_rtt()
                .zip(self.relay.rtt())
                .is_some_and(|(latest, baseline)| {
                    latest <= baseline * DIRECT_DEGRADED_RTT_RATIO + DIRECT_DEGRADED_RTT_PAD_MS
                })
    }

    fn relay_is_materially_faster(&self, now: Instant) -> bool {
        self.relay_is_fresh_and_healthy(now)
            && self
                .direct
                .latest_rtt()
                .zip(self.relay.latest_rtt())
                .is_some_and(|(direct, relay)| relay + RELAY_ADVANTAGE_MS < direct)
    }

    fn faster_relay_fallback(&mut self, now: Instant) -> Option<Switch> {
        if !self.direct.fresh_sample(now) || !self.relay_is_materially_faster(now) {
            self.faster_relay_samples = 0;
            return None;
        }
        // 两路的回声异步到达。定时器重复执行时，同一个慢样本只能计一次。
        if self.direct.last_sample <= self.last_comparison
            || self.relay.last_sample <= self.last_comparison
        {
            return None;
        }
        self.last_comparison = Some(now);
        self.faster_relay_samples += 1;
        if self.faster_relay_samples < ROUTE_ADVANTAGE_SAMPLES {
            return None;
        }

        self.faster_relay_samples = 0;
        self.direct_since = None;
        self.recovered_since = None;
        self.media = Via::Relay;
        Some(Switch {
            to: Via::Relay,
            lost: false,
        })
    }

    /// 每次探测之后看一看要不要换路
    pub fn decide(&mut self, now: Instant) -> Option<Switch> {
        let lan_lost = self.direct_kind == PathKind::Lan
            && self
                .direct
                .last
                .is_some_and(|at| now.saturating_duration_since(at) >= LAN_FAILOVER_AFTER)
            && self.relay_is_fresh_and_healthy(now);
        let (to, lost) = match self.media {
            Via::Direct if lan_lost || !self.direct.alive(now) => (Via::Relay, true),
            Via::Direct => {
                if let Some(switch) = self.faster_relay_fallback(now) {
                    return Some(switch);
                }
                if self.direct_since.is_some_and(|since| {
                    now.saturating_duration_since(since) >= STABLE_DIRECT_RESET
                }) {
                    self.loss_streak = 0;
                }
                // Keep healthy direct preferred. Fall back only after a fresh, healthy relay
                // proves materially faster for several consecutive probes.
                return None;
            }
            Via::Relay => {
                if !self.direct.fresh_sample(now)
                    || (self.direct.rtt().is_none() && !self.can_fast_switch_lan())
                {
                    self.recovered_since = None;
                    return None;
                }
                // Preserve P2P preference when paths are close, but don't move media to a
                // consistently much slower direct route and then bounce back on the next probes.
                if self.relay_is_materially_faster(now)
                    || (self.relay_is_fresh_and_healthy(now) && self.direct_is_degraded())
                {
                    self.recovered_since = None;
                    return None;
                }
                let since = *self.recovered_since.get_or_insert(now);
                if self.hold_until.is_some_and(|t| now < t)
                    || (self.used_direct && now.saturating_duration_since(since) < SWITCH_AFTER)
                {
                    return None;
                }
                self.used_direct = true;
                (Via::Direct, false)
            }
        };
        self.media = to;
        self.recovered_since = None;
        if to == Via::Direct {
            self.direct_since = Some(now);
            self.faster_relay_samples = 0;
            self.last_comparison = Some(now);
        } else if lost {
            self.note_loss(now);
        } else {
            self.direct_since = None;
        }
        Some(Switch { to, lost })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn degraded_direct_falls_back_to_healthier_relay_then_recovers() {
        let mut s = Selector::default();
        let mut now = Instant::now();
        assert_eq!(
            run(&mut s, &mut now, 3, Some(150.0), Some(50.0)),
            [to(Via::Direct, false)]
        );

        assert!(run(&mut s, &mut now, 1, Some(150.0), Some(1200.0)).is_empty());
        assert!(run(&mut s, &mut now, 1, Some(150.0), Some(50.0)).is_empty());
        assert!(run(&mut s, &mut now, 2, Some(150.0), Some(1200.0)).is_empty());
        assert_eq!(
            run(&mut s, &mut now, 1, Some(150.0), Some(1200.0)),
            [to(Via::Relay, false)]
        );
        assert_eq!(s.media(), Via::Relay);

        assert!(run(&mut s, &mut now, 4, Some(150.0), Some(1200.0)).is_empty());
        assert!(run(&mut s, &mut now, 8, Some(150.0), Some(50.0)).is_empty());
        assert_eq!(
            run(&mut s, &mut now, 1, Some(150.0), Some(50.0)),
            [to(Via::Direct, false)]
        );
    }

    #[test]
    fn direct_stays_selected_when_relay_is_not_materially_better() {
        let mut s = Selector::default();
        let mut now = Instant::now();
        assert_eq!(
            run(&mut s, &mut now, 3, Some(250.0), Some(50.0)),
            [to(Via::Direct, false)]
        );
        assert!(run(&mut s, &mut now, 20, Some(1150.0), Some(1200.0)).is_empty());
        assert_eq!(s.media(), Via::Direct);
    }

    #[test]
    fn a_stably_high_latency_direct_path_yields_to_a_materially_faster_relay() {
        let mut s = Selector::default();
        let mut now = Instant::now();
        assert_eq!(
            run(&mut s, &mut now, 3, None, Some(250.0)),
            [to(Via::Direct, false)]
        );
        assert!(run(&mut s, &mut now, 4, Some(50.0), Some(250.0)).is_empty());
        assert_eq!(
            run(&mut s, &mut now, 1, Some(50.0), Some(250.0)),
            [to(Via::Relay, false)]
        );
        assert_eq!(s.media(), Via::Relay);
    }

    #[test]
    fn a_known_faster_relay_prevents_switching_to_a_slower_direct_path() {
        let mut s = Selector::default();
        let mut now = Instant::now();
        assert!(run(&mut s, &mut now, 5, Some(50.0), Some(250.0)).is_empty());
        assert_eq!(s.media(), Via::Relay);
    }

    #[test]
    fn one_slow_echo_does_not_count_as_three_probes() {
        for missing_direct in [true, false] {
            let mut s = Selector::default();
            let mut now = Instant::now();
            run(&mut s, &mut now, 3, Some(40.0), Some(25.0));
            run(&mut s, &mut now, 1, Some(40.0), Some(300.0));
            for _ in 0..4 {
                now += PROBE_EVERY;
                s.touch(Via::Direct, now);
                if missing_direct {
                    s.sample(Via::Relay, 40.0, now);
                } else {
                    s.sample(Via::Direct, 300.0, now);
                }
                assert_eq!(s.decide(now), None);
            }
            assert_eq!(s.media(), Via::Direct);
            assert!(run(&mut s, &mut now, 2, Some(40.0), Some(300.0)).is_empty());
            assert_eq!(
                run(&mut s, &mut now, 1, Some(40.0), Some(300.0)),
                [to(Via::Relay, false)]
            );
        }
    }

    #[test]
    fn third_echo_jitter_does_not_block_the_only_media_path() {
        let mut s = Selector::default();
        let mut now = Instant::now();
        run(&mut s, &mut now, 2, None, Some(35.0));
        assert_eq!(
            run(&mut s, &mut now, 1, None, Some(210.0)),
            [to(Via::Direct, false)]
        );
    }

    #[test]
    fn degraded_direct_without_relay_permission_stays_direct() {
        let mut s = Selector::default();
        let mut now = Instant::now();
        assert!(run(&mut s, &mut now, 2, None, Some(50.0)).is_empty());
        assert_eq!(s.media(), Via::Relay);
        assert_eq!(
            run(&mut s, &mut now, 1, None, Some(50.0)),
            [to(Via::Direct, false)]
        );
        assert_eq!(s.media(), Via::Direct);
        assert!(run(&mut s, &mut now, 12, None, Some(1200.0)).is_empty());
        assert_eq!(s.media(), Via::Direct);
    }

    /// 按 [`PROBE_EVERY`] 往前走，两条路各回一次声（`None`：没有回声），返回这期间的换路
    fn run(
        s: &mut Selector,
        now: &mut Instant,
        ticks: usize,
        relay: Option<f64>,
        direct: Option<f64>,
    ) -> Vec<Switch> {
        let mut out = Vec::new();
        for _ in 0..ticks {
            *now += PROBE_EVERY;
            if let Some(r) = relay {
                s.sample(Via::Relay, r, *now);
            }
            if let Some(d) = direct {
                s.sample(Via::Direct, d, *now);
            }
            out.extend(s.decide(*now));
        }
        out
    }

    fn to(via: Via, lost: bool) -> Switch {
        Switch { to: via, lost }
    }

    /// 直连更快：一量出来就换过去；直连慢不了多少也走直连
    #[test]
    fn a_faster_direct_path_is_used_as_soon_as_it_is_measured() {
        let mut s = Selector::default();
        let mut now = Instant::now();
        // 量出来之前不换
        assert!(run(&mut s, &mut now, 2, Some(80.0), Some(20.0)).is_empty());
        assert_eq!(
            run(&mut s, &mut now, 1, Some(80.0), Some(20.0)),
            [to(Via::Direct, false)]
        );
        assert_eq!(s.media(), Via::Direct);
        let mut s = Selector::default();
        let switches = run(&mut s, &mut now, 4, Some(30.0), Some(31.5));
        assert_eq!(switches, [to(Via::Direct, false)]);
    }

    /// 健康直连优先于中转，即使直连 RTT 更高
    #[test]
    fn a_responding_direct_path_is_preferred_over_a_faster_relay() {
        let mut s = Selector::default();
        let mut now = Instant::now();
        let switches = run(&mut s, &mut now, 3, Some(30.0), Some(130.0));
        assert_eq!(switches, [to(Via::Direct, false)]);
        assert_eq!(s.media(), Via::Direct);
    }

    /// 画面走的直连上排着队（码率控制允许的那几十毫秒）：不算直连变慢，不换回中转
    #[test]
    fn queueing_on_the_media_path_does_not_make_it_flap() {
        let mut s = Selector::default();
        let mut now = Instant::now();
        run(&mut s, &mut now, 3, Some(40.0), Some(25.0));
        assert_eq!(s.media(), Via::Direct);
        // 直连上大多数探测都排在画面后面（25 + 30 ms），偶尔有一个没排队
        for _ in 0..20 {
            assert!(run(&mut s, &mut now, 9, Some(40.0), Some(55.0)).is_empty());
            assert!(run(&mut s, &mut now, 1, Some(40.0), Some(25.0)).is_empty());
        }
    }

    /// 中继没有持续快出 100ms 时继续使用直连，避免链路切换抖动。
    #[test]
    fn direct_stays_selected_when_relay_is_not_materially_faster() {
        let mut s = Selector::default();
        let mut now = Instant::now();
        run(&mut s, &mut now, 3, Some(50.0), Some(20.0));
        assert_eq!(s.media(), Via::Direct);
        assert!(run(&mut s, &mut now, SAMPLES + 16, Some(20.0), Some(110.0)).is_empty());
        assert_eq!(s.media(), Via::Direct);
    }

    /// 直连没有回声了：短暂丢 3 个探针不误切，连续超 dead_after 才换回中转，之后先等 HOLD_AFTER_LOSS
    #[test]
    fn a_dead_direct_path_fails_over_immediately() {
        let mut s = Selector::default();
        let mut now = Instant::now();
        run(&mut s, &mut now, 3, Some(50.0), Some(20.0));
        assert_eq!(s.media(), Via::Direct);
        // 偶发丢 8 个探针（2s）不应误杀直连
        assert!(run(&mut s, &mut now, 8, Some(50.0), None).is_empty());
        // 持续失联达到 5.0s（共 20 个周期）后立即切回中转
        let switches = run(&mut s, &mut now, 12, Some(50.0), None);
        assert_eq!(switches, [to(Via::Relay, true)]);
        // 很快又通了：先等 HOLD_AFTER_LOSS
        let ticks = (HOLD_AFTER_LOSS.as_millis() / PROBE_EVERY.as_millis()) as usize;
        let held = run(&mut s, &mut now, ticks - 4, Some(50.0), Some(20.0));
        assert!(held.is_empty(), "{held:?}");
        let back = run(&mut s, &mut now, 20, Some(50.0), Some(20.0));
        assert_eq!(back, [to(Via::Direct, false)]);
        // 往直连上写失败：也一样；已经在中转上了也算（写任务丢掉了直连上的帧）
        assert_eq!(s.broken(now), to(Via::Relay, true));
        assert_eq!(s.media(), Via::Relay);
        assert_eq!(s.broken(now), to(Via::Relay, true));
        assert!(run(&mut s, &mut now, 4, Some(50.0), Some(20.0)).is_empty());
    }

    /// 短时间内连续掉直连时触发指数退避（5s -> 15s -> 30s），杜绝反复横跳
    #[test]
    fn repeated_direct_losses_back_off_exponentially() {
        let mut s = Selector::default();
        let mut now = Instant::now();
        run(&mut s, &mut now, 3, Some(50.0), Some(20.0));
        assert_eq!(s.media(), Via::Direct);
        // 第 1 次掉直连：保持 5s（dead_after = 5s = 20 ticks）
        assert_eq!(
            run(&mut s, &mut now, 20, Some(50.0), None),
            [to(Via::Relay, true)]
        );
        let back1 = run(&mut s, &mut now, 36, Some(50.0), Some(20.0));
        assert_eq!(back1, [to(Via::Direct, false)]);
        // 未稳定满 30s 再次掉直连：退避升至 12s（前 11s 绝不切回直连）
        assert_eq!(
            run(&mut s, &mut now, 20, Some(50.0), None),
            [to(Via::Relay, true)]
        );
        assert!(run(&mut s, &mut now, 44, Some(50.0), Some(20.0)).is_empty());
        let back2 = run(&mut s, &mut now, 20, Some(50.0), Some(20.0));
        assert_eq!(back2, [to(Via::Direct, false)]);
    }

    /// 中转上的探测没有回声：直连通着就走直连，不会因为量不出中转而一直等
    #[test]
    fn a_silent_relay_does_not_block_the_direct_path() {
        let mut s = Selector::default();
        let mut now = Instant::now();
        let switches = run(&mut s, &mut now, 3, None, Some(20.0));
        assert_eq!(switches, [to(Via::Direct, false)]);
        // 直连上一直没有中转可比：不换回去
        assert!(run(&mut s, &mut now, 20, None, Some(25.0)).is_empty());
    }

    #[test]
    fn timeouts_scale_with_the_path() {
        assert_eq!(dead_after(None), Duration::from_millis(5000));
        assert_eq!(dead_after(Some(20.0)), Duration::from_millis(5000));
        assert_eq!(dead_after(Some(600.0)), Duration::from_secs(6));
        assert_eq!(dead_after(Some(2000.0)), Duration::from_secs(8));
    }

    #[test]
    fn lan_failover_needs_silence_and_a_working_relay() {
        let mut now = Instant::now();
        for relay in [None, Some(38.0)] {
            let mut s = Selector::with_direct_kind(PathKind::Lan);
            run(&mut s, &mut now, 3, relay, Some(4.0));
            assert!(run(&mut s, &mut now, 5, relay, None).is_empty());
            s.touch(Via::Direct, now);
            assert!(run(&mut s, &mut now, 5, relay, None).is_empty());
            let changes = run(&mut s, &mut now, 1, relay, None);
            if relay.is_some() {
                assert_eq!(changes, [to(Via::Relay, true)]);
            } else {
                assert!(changes.is_empty());
                assert_eq!(s.media(), Via::Direct);
            }
        }
    }

    #[test]
    fn lan_fast_switches_on_first_low_rtt_echo() {
        let mut s = Selector::with_direct_kind(PathKind::Lan);
        let mut now = Instant::now() + PROBE_EVERY;
        s.sample(Via::Relay, 25.0, now);
        s.sample(Via::Direct, 1.5, now);
        assert!(s.can_fast_switch_lan());
        assert_eq!(s.decide(now), Some(to(Via::Direct, false)));
        assert_eq!(s.media(), Via::Direct);

        // High RTT (>15ms) waits for normal 3-sample calibration
        let mut slow_lan = Selector::with_direct_kind(PathKind::Lan);
        now += PROBE_EVERY;
        slow_lan.sample(Via::Direct, 20.0, now);
        assert!(!slow_lan.can_fast_switch_lan());
        assert_eq!(slow_lan.decide(now), None);
    }

    #[test]
    fn healthy_recovery_counts_during_hold_but_stale_echoes_do_not() {
        let mut selector = Selector::with_direct_kind(PathKind::Tailscale);
        let mut now = Instant::now();
        let switched = [to(Via::Direct, false)];
        assert_eq!(
            run(&mut selector, &mut now, 1, Some(42.), Some(8.)),
            switched
        );
        selector.broken(now);
        let ticks = (HOLD_AFTER_LOSS.as_millis() / PROBE_EVERY.as_millis()) as usize;
        assert!(run(&mut selector, &mut now, ticks - 1, Some(42.), Some(8.)).is_empty());
        assert_eq!(
            run(&mut selector, &mut now, 1, Some(42.), Some(8.)),
            switched
        );
        selector.broken(now);
        assert!(run(&mut selector, &mut now, 44, Some(42.), Some(8.)).is_empty());
        assert!(run(&mut selector, &mut now, 5, Some(42.), None).is_empty());
        assert!(run(&mut selector, &mut now, 1, Some(42.), Some(8.)).is_empty());
    }

    #[test]
    fn tailscale_direct_is_preferred_even_when_its_rtt_is_higher() {
        let mut s = Selector::with_direct_kind(PathKind::Tailscale);
        let mut now = Instant::now();
        let switches = run(&mut s, &mut now, 3, Some(40.0), Some(110.0));
        assert_eq!(switches, [to(Via::Direct, false)]);
        assert_eq!(s.media(), Via::Direct);
    }
}
