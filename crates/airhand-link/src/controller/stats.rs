//! 控制端端到端管线耗时统计与 RTT/2 时钟偏移校准（T0）。
//!
//! 统计各阶段 P50 / P95（毫秒）：
//! * `capture`：`capture_us → encode_start`（采集 + 送编排队）
//! * `encode`：`encode_start → encode_end`（编码耗时）
//! * `send`：`encode_end → send`（发包队列 + 写包前等待）
//! * `net`：`send → recv_complete`（经 RTT/2 时钟校准后的网络传输 + 重组耗时）
//!
//! 四段首尾相接：`capture + encode + send + net = (recv_complete + clock_offset) - capture_us`，
//! 与 Android / WebView 侧的 `recv_complete → decode_out → present` 拼合后覆盖完整 glass-to-glass 路径。

use std::collections::VecDeque;

use airhand_proto::media::FrameTiming;
use serde::Serialize;

/// 单个阶段的 P50 / P95 / P99 耗时（毫秒）
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StageMetric {
    pub p50: f32,
    pub p95: f32,
    pub p99: f32,
}

/// 端到端被控端+网络+解码渲染阶段耗时与冻屏率统计
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PipelineTimingStats {
    /// 采集到编码开始（ms）
    pub capture_ms: StageMetric,
    /// 编码耗时（ms）
    pub encode_ms: StageMetric,
    /// 编码完成到实际发送（ms）
    pub send_ms: StageMetric,
    /// 网络传输到完整收包（ms，完成 RTT/2 时钟校准后有效）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub net_ms: Option<StageMetric>,
    /// 解码耗时（ms，由前端/原生解码器回传时有效）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decode_ms: Option<StageMetric>,
    /// 渲染/上屏耗时（ms，由前端/原生渲染器回传时有效）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub render_ms: Option<StageMetric>,
    /// 冻屏率（最近窗口中帧间隔 > 100ms 且 <= 2000ms 的占比，0.0..=100.0）
    pub freeze_pct: f32,
    /// 最近窗口中触发冻屏（帧间隔 > 100ms）的帧次数
    pub freeze_count: u32,
}

/// 滑动窗口分位数统计（最近 `CAP` 帧）
#[derive(Debug, Clone)]
pub(super) struct StageWindow {
    samples: VecDeque<f32>,
    cap: usize,
}

impl StageWindow {
    pub fn new(cap: usize) -> Self {
        Self {
            samples: VecDeque::with_capacity(cap),
            cap: cap.max(1),
        }
    }

    pub fn push(&mut self, ms: f32) {
        if !ms.is_finite() || ms < 0.0 {
            return;
        }
        if self.samples.len() == self.cap {
            self.samples.pop_front();
        }
        self.samples.push_back(ms);
    }

    pub fn summary(&self) -> Option<StageMetric> {
        if self.samples.is_empty() {
            return None;
        }
        let mut sorted: Vec<f32> = self.samples.iter().copied().collect();
        sorted.sort_by(|a, b| a.total_cmp(b));
        Some(StageMetric {
            p50: percentile(&sorted, 0.50),
            p95: percentile(&sorted, 0.95),
            p99: percentile(&sorted, 0.99),
        })
    }
}

fn percentile(sorted: &[f32], q: f32) -> f32 {
    debug_assert!(!sorted.is_empty());
    let n = sorted.len();
    if n == 1 {
        return sorted[0];
    }
    let idx = ((n - 1) as f32 * q).round() as usize;
    sorted[idx.min(n - 1)]
}

/// 基于最小 RTT 窗口的 RTT/2 时钟偏移校准器。
///
/// 约定：`host_us ≈ ctrl_us + offset_us`（`offset_us: i64`）。
/// 收到 `Pong { t: ping_ctrl_us, host_us }`（本端当前时刻 `now_ctrl_us`）时：
/// * `rtt_us = now_ctrl_us - ping_ctrl_us`
/// * `sample_offset = host_us - (ping_ctrl_us + rtt_us / 2)`
///
/// 保留最近 16 次样本中 RTT 最小的那一次（最小 RTT 代表队列延迟最接近 0、往返最对称），
/// 从而避免单向排队抖动把网络耗时算偏。
#[derive(Debug, Default)]
pub(super) struct ClockSync {
    window: VecDeque<(u64, i64)>,
    best_offset_us: Option<i64>,
}

impl ClockSync {
    const WINDOW: usize = 16;

    pub fn record(&mut self, ping_ctrl_us: u64, now_ctrl_us: u64, host_us: u64) -> Option<i64> {
        if host_us == 0 || now_ctrl_us < ping_ctrl_us {
            return self.best_offset_us;
        }
        let rtt_us = now_ctrl_us - ping_ctrl_us;
        let midpoint = ping_ctrl_us.saturating_add(rtt_us / 2);
        let offset_us = (host_us as i128 - midpoint as i128).clamp(i64::MIN as i128, i64::MAX as i128) as i64;
        if self.window.len() == Self::WINDOW {
            self.window.pop_front();
        }
        self.window.push_back((rtt_us, offset_us));
        self.best_offset_us = self
            .window
            .iter()
            .min_by_key(|(rtt, _)| *rtt)
            .map(|(_, off)| *off);
        self.best_offset_us
    }

    pub fn offset_us(&self) -> Option<i64> {
        self.best_offset_us
    }
}

/// 帧间隔超过 100ms 视为一次冻屏（超过 2000ms 视为桌面静止无变化，不计入冻屏）
const FREEZE_THRESHOLD_MS: f32 = 100.0;
const STATIC_IDLE_GAP_MS: f32 = 2000.0;

/// 聚合主机采集/编码/发送、网络传输、解码/渲染阶段耗时与冻屏率
pub(super) struct PipelineTracker {
    capture: StageWindow,
    encode: StageWindow,
    send: StageWindow,
    net: StageWindow,
    decode: StageWindow,
    render: StageWindow,
    last_recv_us: Option<u64>,
    intervals: VecDeque<bool>,
}

impl Default for PipelineTracker {
    fn default() -> Self {
        Self {
            capture: StageWindow::new(240),
            encode: StageWindow::new(240),
            send: StageWindow::new(240),
            net: StageWindow::new(240),
            decode: StageWindow::new(240),
            render: StageWindow::new(240),
            last_recv_us: None,
            intervals: VecDeque::with_capacity(240),
        }
    }
}

impl PipelineTracker {
    /// 记录一帧的端到端阶段时间戳。返回各阶段（ms）用于校验与调试。
    pub fn record(
        &mut self,
        capture_us: u64,
        timing: FrameTiming,
        recv_complete_us: u64,
        clock_offset_us: Option<i64>,
    ) -> (f32, f32, f32, Option<f32>) {
        let cap_ms = timing.encode_start_us as f32 / 1000.0;
        let enc_us = timing.encode_end_us.saturating_sub(timing.encode_start_us);
        let enc_ms = enc_us as f32 / 1000.0;
        let send_delta_us = if timing.send_us >= timing.encode_end_us {
            timing.send_us - timing.encode_end_us
        } else {
            0
        };
        let send_ms = send_delta_us as f32 / 1000.0;
        self.capture.push(cap_ms);
        self.encode.push(enc_ms);
        self.send.push(send_ms);

        if let Some(prev) = self.last_recv_us {
            if recv_complete_us >= prev {
                let gap_ms = (recv_complete_us - prev) as f32 / 1000.0;
                if gap_ms <= STATIC_IDLE_GAP_MS {
                    if self.intervals.len() == 240 {
                        self.intervals.pop_front();
                    }
                    self.intervals.push_back(gap_ms > FREEZE_THRESHOLD_MS);
                }
            }
        }
        self.last_recv_us = Some(recv_complete_us);

        let net_ms = clock_offset_us.map(|off| {
            let host_send_us = capture_us.saturating_add(timing.send_us.max(timing.encode_end_us) as u64);
            let recv_in_host_us = (recv_complete_us as i128) + (off as i128);
            let delta_us = (recv_in_host_us - host_send_us as i128).max(0);
            // 超过 10 秒视为时钟跳变异常样本，不污染分位数
            let ms = delta_us as f32 / 1000.0;
            if ms <= 10_000.0 {
                self.net.push(ms);
            }
            ms
        });
        (cap_ms, enc_ms, send_ms, net_ms)
    }

    /// 记录解码/渲染端耗时（毫秒），供原生或网页解码管线补齐完整 glass-to-glass 遥测
    #[allow(dead_code)]
    pub fn record_decode_render(&mut self, decode_ms: Option<f32>, render_ms: Option<f32>) {
        if let Some(d) = decode_ms {
            self.decode.push(d);
        }
        if let Some(r) = render_ms {
            self.render.push(r);
        }
    }

    pub fn snapshot(&self) -> Option<PipelineTimingStats> {
        let freeze_count = self.intervals.iter().filter(|&&f| f).count() as u32;
        let freeze_pct = if self.intervals.is_empty() {
            0.0
        } else {
            (freeze_count as f32 / self.intervals.len() as f32) * 100.0
        };
        Some(PipelineTimingStats {
            capture_ms: self.capture.summary()?,
            encode_ms: self.encode.summary()?,
            send_ms: self.send.summary()?,
            net_ms: self.net.summary(),
            decode_ms: self.decode.summary(),
            render_ms: self.render.summary(),
            freeze_pct,
            freeze_count,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stage_window_computes_exact_p50_and_p95() {
        let mut w = StageWindow::new(100);
        for i in 1..=100 {
            w.push(i as f32);
        }
        let s = w.summary().unwrap();
        assert!((s.p50 - 50.0).abs() <= 1.0, "{s:?}");
        assert!((s.p95 - 95.0).abs() <= 1.0, "{s:?}");
        assert!((s.p99 - 99.0).abs() <= 1.0, "{s:?}");
    }

    #[test]
    fn tracker_measures_freeze_rate_and_decode_render() {
        let mut tracker = PipelineTracker::default();
        let t = FrameTiming {
            frame_id: 1,
            encode_start_us: 1_000,
            encode_end_us: 3_000,
            send_us: 3_500,
        };
        // 4 frames: gaps = 16ms (ok), 150ms (freeze), 16ms (ok), 3500ms (static idle, ignored)
        tracker.record(1_000_000, t, 1_000_000, None);
        tracker.record(1_016_000, t, 1_016_000, None);
        tracker.record(1_166_000, t, 1_166_000, None);
        tracker.record(1_182_000, t, 1_182_000, None);
        tracker.record(4_682_000, t, 4_682_000, None);
        tracker.record_decode_render(Some(4.2), Some(1.8));
        let snap = tracker.snapshot().unwrap();
        assert_eq!(snap.freeze_count, 1);
        assert!((snap.freeze_pct - 33.3333).abs() < 0.1, "{snap:?}");
        assert!((snap.decode_ms.unwrap().p99 - 4.2).abs() < 0.01);
        assert!((snap.render_ms.unwrap().p99 - 1.8).abs() < 0.01);
    }

    #[test]
    fn clock_sync_picks_min_rtt_sample_and_stage_sum_matches_glass_to_glass() {
        let mut sync = ClockSync::default();
        // 真实时钟差：host = ctrl + 50_000_000 us（50 秒）
        const TRUE_OFFSET: i64 = 50_000_000;
        // 对称样本：RTT = 20ms (单程 10ms)
        let t1 = 1_000_000u64;
        let host_rx = (t1 as i64 + 10_000 + TRUE_OFFSET) as u64;
        let t2 = t1 + 20_000;
        let off = sync.record(t1, t2, host_rx).unwrap();
        assert_eq!(off, TRUE_OFFSET);

        // 混入一次严重非对称抖动样本（下行排队 40ms，RTT = 60ms）：最小 RTT 窗口应保持精确偏移
        let t3 = 2_000_000u64;
        let host_rx_2 = (t3 as i64 + 10_000 + TRUE_OFFSET) as u64;
        let t4 = t3 + 60_000;
        let off2 = sync.record(t3, t4, host_rx_2).unwrap();
        assert_eq!(off2, TRUE_OFFSET);

        // 模拟一帧：capture=100ms(host), enc_start=+2.5ms, enc_end=+6.0ms, send=+6.8ms, 网络单程=10.2ms
        // 总计 host capture → ctrl recv_complete = 17.0ms
        let mut tracker = PipelineTracker::default();
        let capture_us = (3_000_000i64 + TRUE_OFFSET) as u64;
        let timing = FrameTiming {
            frame_id: 42,
            encode_start_us: 2_500,
            encode_end_us: 6_000,
            send_us: 6_800,
        };
        let recv_complete_us = 3_000_000u64 + 6_800 + 10_200;
        let (cap, enc, send, net) =
            tracker.record(capture_us, timing, recv_complete_us, sync.offset_us());
        let sum = cap + enc + send + net.unwrap();
        let actual_g2g_to_recv_ms = 17.0f32;
        assert!(
            (sum - actual_g2g_to_recv_ms).abs() < 0.01,
            "stage sum {sum} != {actual_g2g_to_recv_ms}"
        );
        let snap = tracker.snapshot().unwrap();
        assert!((snap.capture_ms.p50 - 2.5).abs() < 0.01);
        assert!((snap.encode_ms.p50 - 3.5).abs() < 0.01);
        assert!((snap.send_ms.p50 - 0.8).abs() < 0.01);
        assert!((snap.net_ms.unwrap().p50 - 10.2).abs() < 0.01);
    }
}
