//! 画面、声音走哪条路（被控端决定，见 `airhand_proto` 的"直连"）。
//!
//! 被控端每 [`PROBE_EVERY`] 在中转、直连上各发一个探测（控制数据报 `HostDatagram::Probe`），控制端从同一条路回答（`Echo`），
//! 被控端就知道每条路的往返时延（和画面一样要经过中转的两段、中转本身）。每条路取最近 [`SAMPLES`] 次
//! （约 10 秒）里**最小**的：这是路本身的时延。画面走的那条路上难免排一点队（码率控制允许几十毫秒），
//! 拿排着队的时延去和闲着的那条比，就会换过去、那边又排上队、再换回来；排队归码率控制管（`crate::flow`），
//! 选路只看路本身。
//!
//! * 直连不比中转慢（最多慢 [`PREFER_DIRECT_MS`]：差不多时走直连，省下中转的流量）就换到直连。
//!   第一次是一量出来就换，之后要一直这样 [`SWITCH_AFTER`] 才换：免得来回切换；
//! * 中转比直连快出一截（[`back_margin`]）、一直这样 [`SWITCH_BACK_AFTER`]，换回中转；
//! * 直连 [`dead_after`] 没有回声（断了，或者堵死了），马上换回中转，并且说明在途的帧丢了
//!   （[`Switch::lost`]：被控端随即编一个关键帧、不再等那些帧的确认）；之后 [`HOLD_AFTER_LOSS`] 内不换回去。

use std::collections::VecDeque;
use std::time::Duration;

use tokio::time::Instant;

use super::{PathKind, Via};

/// 多久探测一次
pub const PROBE_EVERY: Duration = Duration::from_millis(250);
/// 每条路取最近这么多次（约 10 秒）里最小的
pub const SAMPLES: usize = 40;
/// 至少这么多次才算量出来了
const MIN_SAMPLES: usize = 3;
/// 局域网首轮探针直接秒切的安全 RTT 上限（毫秒）
const LAN_FAST_SWITCH_MS: f64 = 15.0;
/// 直连比中转慢不超过这么多（毫秒）也走直连（跨运营商直连虽可能比同城 BGP 中转多 30–70ms，但带宽远大于小水管自建中转）
pub const PREFER_DIRECT_MS: f64 = 80.0;
/// 直连一直不比中转慢这么久才换过去（第一次除外）
pub const SWITCH_AFTER: Duration = Duration::from_secs(3);
/// 中转一直明显更快这么久才换回中转
pub const SWITCH_BACK_AFTER: Duration = Duration::from_secs(5);
/// 直连首次出问题之后这么久不换回去；若短时间内连续掉直连，则按 [`HOLD_BACKOFF`] 指数退避防抖
pub const HOLD_AFTER_LOSS: Duration = Duration::from_secs(5);
const HOLD_BACKOFF: [Duration; 4] = [
    HOLD_AFTER_LOSS,
    Duration::from_secs(15),
    Duration::from_secs(30),
    Duration::from_secs(60),
];
/// 在直连上连续稳定运行超过这么久，重置连续掉线退避计数
const STABLE_DIRECT_RESET: Duration = Duration::from_secs(30);
/// LAN 失去所有回声和数据且另一路已确认健康时，等六轮再恢复画面。
const LAN_FAILOVER_AFTER: Duration = Duration::from_millis(1500);

/// 一条路这么久没有回声/双向活跃确认就算断了：至少 5 秒（约 20 轮探测，过滤 Android Wi-Fi 后台扫描与公网瞬时突发），
/// 往返时延长的路按 10 个往返算，上限 8 秒保证真正黑洞时及时切回中转
pub fn dead_after(rtt_ms: Option<f64>) -> Duration {
    let rtt = Duration::from_secs_f64(rtt_ms.unwrap_or(0.0) / 1000.0);
    (rtt * 10).clamp(Duration::from_secs(5), Duration::from_secs(8))
}

/// 中转要比直连快这么多（毫秒）才换回去：至少 120 ms，或者中转往返时延的 50%
pub fn back_margin(relay_ms: f64) -> f64 {
    (relay_ms * 0.5).max(120.0)
}

/// Tailscale 疑退回 DERP 中继（直连基线 RTT > 80ms）时收紧回退门槛，避免死守慢 DERP
fn back_margin_for(kind: PathKind, relay_ms: f64, direct_ms: f64) -> f64 {
    if kind == PathKind::Tailscale && direct_ms > 80.0 {
        (relay_ms * 0.3).max(35.0)
    } else {
        back_margin(relay_ms)
    }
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

    /// 刷新已建基线路径的活跃时刻（如收到推进序号的画面 ACK），不污染 RTT 样本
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

    /// 最近有回声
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
    /// 另一条路从这时起一直比现在走的好
    better_since: Option<Instant>,
    /// 这之前不换到直连（它刚出过问题）
    hold_until: Option<Instant>,
    /// 走过直连了（第一次换过去不用等）
    used_direct: bool,
    /// 当前这次切入直连的时刻（稳定满 [`STABLE_DIRECT_RESET`] 后复位退避）
    direct_since: Option<Instant>,
    /// 连续非正常掉直连次数（用于指数退避防抖，防止每 5 秒反复横跳）
    loss_streak: usize,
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
            better_since: None,
            hold_until: None,
            used_direct: false,
            direct_since: None,
            loss_streak: 0,
        }
    }

    /// 局域网首轮探测 <= 15ms（覆盖有线与常见 Wi-Fi 局域网）时，第 1 个 Echo 即可触发快速切换
    pub fn can_fast_switch_lan(&self) -> bool {
        self.direct_kind == PathKind::Lan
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
        if self
            .direct_since
            .is_some_and(|since| now.saturating_duration_since(since) >= STABLE_DIRECT_RESET)
        {
            self.loss_streak = 0;
        }
        let hold = HOLD_BACKOFF[self.loss_streak.min(HOLD_BACKOFF.len() - 1)];
        self.loss_streak = self.loss_streak.saturating_add(1);
        self.direct_since = None;
        self.hold_until = Some(now + hold);
    }

    /// `via` 上的探测弹回来了，用了 `rtt_ms`
    pub fn sample(&mut self, via: Via, rtt_ms: f64, now: Instant) {
        match via {
            Via::Relay => self.relay.sample(rtt_ms, now),
            Via::Direct => self.direct.sample(rtt_ms, now),
        }
    }

    /// `via` 上收到了经认证的双向活跃信号（如推进序号的画面确认），刷新活跃度防 Probe 偶发丢包误判断连
    pub fn touch(&mut self, via: Via, now: Instant) {
        match via {
            Via::Relay => self.relay.touch(now),
            Via::Direct => self.direct.touch(now),
        }
    }

    /// 往直连上写画面失败了，画面的写任务放弃了直连上的流（还没送到的帧随之丢了）：当它断了。
    /// 不管现在走的是哪条路都是一次"断了"：丢了的帧要靠关键帧补上，码率控制也不能再等它们的确认
    pub fn broken(&mut self, now: Instant) -> Switch {
        self.direct.last = None;
        self.media = Via::Relay;
        self.better_since = None;
        self.note_loss(now);
        Switch {
            to: Via::Relay,
            lost: true,
        }
    }

    /// 每次探测之后看一看要不要换路
    pub fn decide(&mut self, now: Instant) -> Option<Switch> {
        let direct_alive = self.direct.alive(now);
        let lan_lost = self.direct_kind == PathKind::Lan
            && self
                .direct
                .last
                .is_some_and(|at| now.saturating_duration_since(at) >= LAN_FAILOVER_AFTER)
            && self.relay.alive(now)
            && self.relay.fresh_sample(now);
        let (to, lost) = match self.media {
            Via::Direct if lan_lost || !direct_alive => (Via::Relay, true),
            Via::Direct => {
                if self
                    .direct_since
                    .is_some_and(|since| now.saturating_duration_since(since) >= STABLE_DIRECT_RESET)
                {
                    self.loss_streak = 0;
                }
                let (Some(d), Some(r)) = (self.direct.rtt(), self.relay.rtt()) else {
                    self.better_since = None;
                    return None;
                };
                if !(self.relay.alive(now) && r + back_margin_for(self.direct_kind, r, d) < d) {
                    self.better_since = None;
                    return None;
                }
                let since = *self.better_since.get_or_insert(now);
                if now.saturating_duration_since(since) < SWITCH_BACK_AFTER {
                    return None;
                }
                (Via::Relay, false)
            }
            Via::Relay => {
                let held = self.hold_until.is_some_and(|t| now < t);
                let direct_rtt = if held || !direct_alive {
                    None
                } else {
                    self.direct.rtt().or_else(|| {
                        (self.direct_kind == PathKind::Lan && !self.used_direct)
                            .then(|| self.direct.latest_rtt().filter(|&r| r <= LAN_FAST_SWITCH_MS))
                            .flatten()
                    })
                };
                let Some(d) = direct_rtt else {
                    self.better_since = None;
                    return None;
                };
                let prefer_ms = if self.direct_kind == PathKind::Tailscale && d > 80.0 {
                    15.0
                } else {
                    PREFER_DIRECT_MS
                };
                // 中转上的探测没有回声（量不出来）：直连通着就走直连
                let better = match self.relay.rtt() {
                    Some(r) if self.relay.alive(now) => d <= r + prefer_ms,
                    _ => true,
                };
                if !better {
                    self.better_since = None;
                    return None;
                }
                let since = *self.better_since.get_or_insert(now);
                if self.used_direct && now.saturating_duration_since(since) < SWITCH_AFTER {
                    return None;
                }
                self.used_direct = true;
                (Via::Direct, false)
            }
        };
        self.media = to;
        self.better_since = None;
        if to == Via::Direct {
            self.direct_since = Some(now);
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

    /// 直连比中转慢很多（超过 PREFER_DIRECT_MS，例如严重绕路）：一直走中转；仅慢一点点（<= 80ms）则仍优先直连
    #[test]
    fn a_slower_direct_path_is_not_used() {
        let mut s = Selector::default();
        let mut now = Instant::now();
        assert!(run(&mut s, &mut now, 40, Some(30.0), Some(130.0)).is_empty());
        assert_eq!(s.media(), Via::Relay);

        // 跨运营商直连比同城 BGP 中转慢 55ms（<= 80ms）：依然优先切到高带宽直连
        let mut s2 = Selector::default();
        let switches = run(&mut s2, &mut now, 4, Some(20.0), Some(75.0));
        assert_eq!(switches, [to(Via::Direct, false)]);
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

    /// 直连本身严重变慢了（换了劣质路由）：中转一直明显更快（超出 back_margin）才换回去；直连又变快了也要等一会儿才换回来
    #[test]
    fn switches_back_only_when_the_relay_is_clearly_faster_for_a_while() {
        let mut s = Selector::default();
        let mut now = Instant::now();
        run(&mut s, &mut now, 3, Some(50.0), Some(20.0));
        assert_eq!(s.media(), Via::Direct);
        // 慢一些但仍在 back_margin(50.0) = 120ms 之内（50 + 120 = 170）：不换
        assert!(run(&mut s, &mut now, 60, Some(50.0), Some(150.0)).is_empty());
        // 一直明显更慢（200 > 170）：最快的那次也比中转慢（旧的样本出了窗口）之后再等一会儿才换
        let ticks = SAMPLES + (SWITCH_BACK_AFTER.as_millis() / PROBE_EVERY.as_millis()) as usize;
        let early = run(&mut s, &mut now, SAMPLES - 1, Some(50.0), Some(200.0));
        assert!(early.is_empty(), "{early:?}");
        let switches = run(&mut s, &mut now, ticks, Some(50.0), Some(200.0));
        assert_eq!(switches, [to(Via::Relay, false)]);
        // 又快回来了：不会马上换回去，过一会儿才换
        let quick = run(&mut s, &mut now, 4, Some(50.0), Some(20.0));
        assert!(quick.is_empty(), "{quick:?}");
        let later = run(&mut s, &mut now, 16, Some(50.0), Some(20.0));
        assert_eq!(later, [to(Via::Direct, false)]);
    }

    /// 直连没有回声了：短暂丢 6 个探针不误切，连续超 dead_after (5s) 才换回中转，之后先等 HOLD_AFTER_LOSS
    #[test]
    fn a_dead_direct_path_fails_over_immediately() {
        let mut s = Selector::default();
        let mut now = Instant::now();
        run(&mut s, &mut now, 3, Some(50.0), Some(20.0));
        assert_eq!(s.media(), Via::Direct);
        // 偶发丢 12 个探针（3.0s）不应误杀直连
        assert!(run(&mut s, &mut now, 12, Some(50.0), None).is_empty());
        // 持续失联达到 5.0s（共 20 个周期）后立即切回中转
        let switches = run(&mut s, &mut now, 8, Some(50.0), None);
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
        // 第 1 次掉直连：保持 5s
        assert_eq!(
            run(&mut s, &mut now, 20, Some(50.0), None),
            [to(Via::Relay, true)]
        );
        let back1 = run(&mut s, &mut now, 36, Some(50.0), Some(20.0));
        assert_eq!(back1, [to(Via::Direct, false)]);
        // 未稳定满 30s 再次掉直连：退避升至 15s（前 14s 绝不切回直连）
        assert_eq!(
            run(&mut s, &mut now, 20, Some(50.0), None),
            [to(Via::Relay, true)]
        );
        assert!(run(&mut s, &mut now, 56, Some(50.0), Some(20.0)).is_empty());
        let back2 = run(&mut s, &mut now, 20, Some(50.0), Some(20.0));
        assert_eq!(back2, [to(Via::Direct, false)]);
    }

    /// 直连正在持续交付画面（不断收到推进序号的 ACK 触发 touch）时，即便 Probe/Echo 突发丢包也不得误判掉线
    #[test]
    fn touch_keeps_active_direct_path_alive_without_polluting_rtt() {
        let mut s = Selector::default();
        let mut now = Instant::now();
        // 未收到过真实 Echo 前，touch 不能伪造基线或触发切入直连
        s.touch(Via::Direct, now);
        assert_eq!(s.rtt(Via::Direct), None);
        assert_eq!(s.media(), Via::Relay);

        run(&mut s, &mut now, 3, Some(50.0), Some(18.0));
        assert_eq!(s.media(), Via::Direct);
        // 连续 24 个周期（6 秒）没有 Echo，但持续有直连推进 ACK 刷新 touch：保持直连且 RTT 基线不变
        for _ in 0..24 {
            now += PROBE_EVERY;
            s.sample(Via::Relay, 50.0, now);
            s.touch(Via::Direct, now);
            assert!(s.decide(now).is_none());
        }
        assert_eq!(s.media(), Via::Direct);
        assert_eq!(s.rtt(Via::Direct), Some(18.0));
        // 一旦连 ACK 也停止（真正黑洞），5.0s 后立即切回中转
        assert_eq!(
            run(&mut s, &mut now, 20, Some(50.0), None),
            [to(Via::Relay, true)]
        );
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
        assert_eq!(dead_after(None), Duration::from_secs(5));
        assert_eq!(dead_after(Some(20.0)), Duration::from_secs(5));
        assert_eq!(dead_after(Some(600.0)), Duration::from_secs(6));
        assert_eq!(dead_after(Some(2000.0)), Duration::from_secs(8));
        assert_eq!(back_margin(20.0), 120.0);
        assert_eq!(back_margin(300.0), 150.0);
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

        // Typical Wi-Fi LAN (<=15ms) also fast-switches on first Echo
        let mut wifi_lan = Selector::with_direct_kind(PathKind::Lan);
        now += PROBE_EVERY;
        wifi_lan.sample(Via::Direct, 12.0, now);
        assert!(wifi_lan.can_fast_switch_lan());
        assert_eq!(wifi_lan.decide(now), Some(to(Via::Direct, false)));

        // High RTT (>15ms) waits for normal 3-sample calibration
        let mut slow_lan = Selector::with_direct_kind(PathKind::Lan);
        now += PROBE_EVERY;
        slow_lan.sample(Via::Direct, 25.0, now);
        assert!(!slow_lan.can_fast_switch_lan());
        assert_eq!(slow_lan.decide(now), None);
    }

    #[test]
    fn tailscale_derp_uses_tighter_prefer_and_back_margin() {
        let mut s = Selector::with_direct_kind(PathKind::Tailscale);
        let mut now = Instant::now();
        // Direct Tailscale DERP at 110ms vs Relay at 40ms -> delta 70ms (>15ms DERP threshold) stays on Relay
        assert!(run(&mut s, &mut now, 5, Some(40.0), Some(110.0)).is_empty());
        assert_eq!(s.media(), Via::Relay);

        // Once on Tailscale, if direct degrades to 120ms vs Relay 40ms (40 + max(35, 12) = 75 < 120), switches back
        let mut s2 = Selector::with_direct_kind(PathKind::Tailscale);
        run(&mut s2, &mut now, 3, Some(40.0), Some(20.0));
        assert_eq!(s2.media(), Via::Direct);
        let ticks = SAMPLES + (SWITCH_BACK_AFTER.as_millis() / PROBE_EVERY.as_millis()) as usize;
        let back = run(&mut s2, &mut now, ticks, Some(40.0), Some(120.0));
        assert_eq!(back, [to(Via::Relay, false)]);
    }
}
