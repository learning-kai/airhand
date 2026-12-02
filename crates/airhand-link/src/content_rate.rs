//! 无像素回读「内容自适应码率（Content-Adaptive Bitrate）」控制器（阶段 3）。
//!
//! 完全基于编码器零成本输出的每帧字节数（`bytes`）和平均量化参数（`avg_qp`）运行：
//! * 连续 3.5 秒处于低负载（`ema_load <= 0.22`）且画面清晰（`ema_qp < 36`）时，将活跃码率平滑下调至
//!   `max(1.25 * ema_output_kbps, 0.45 * ceiling_kbps)`（最低不低于 4 Mbps），显著降低静态桌面下的队列占用与功耗；
//! * 连续 2 帧高负载（`ema_load >= 0.50`）、`avg_qp >= 36`、或收到键鼠操作突发信号时，下一帧立即无条件满血恢复 `ceiling_kbps`，零模糊感。

use std::time::{Duration, Instant};

/// 静态桌面持续低负载这么久后开始平滑降流
const STATIC_HOLD: Duration = Duration::from_millis(3500);
/// 收到键鼠操作后保持满码率这么久（防止刚开始滚动/打字/拖窗时偏糊）
const INPUT_BURST_HOLD: Duration = Duration::from_millis(1500);
/// 静态降流最低兜底码率（kbps）
const FLOOR_KBPS: u32 = 4_000;
/// 静态降流相对上限的最低比例
const MIN_CEILING_RATIO: f64 = 0.45;
/// 静态输出码率的安全余量倍数
const OUTPUT_HEADROOM: f64 = 1.25;
/// 进入低负载状态的 EMA 负载阈值
const LOW_LOAD_THRESH: f64 = 0.22;
/// 立即满血恢复的 EMA 负载阈值
const HIGH_LOAD_THRESH: f64 = 0.50;
/// 量化参数告警阈值（超过说明当前码率偏紧，立即恢复满血）
const HIGH_QP_THRESH: f64 = 36.0;

#[derive(Debug, Clone)]
pub struct ContentRate {
    ceiling_kbps: u32,
    target_kbps: u32,
    ema_load: f64,
    ema_output_kbps: f64,
    ema_qp: f64,
    has_qp: bool,
    low_since: Option<Instant>,
    high_streak: u32,
    input_burst_until: Option<Instant>,
}

impl ContentRate {
    pub fn new(ceiling_kbps: u32) -> Self {
        Self {
            ceiling_kbps,
            target_kbps: ceiling_kbps,
            ema_load: 0.5,
            ema_output_kbps: ceiling_kbps as f64,
            ema_qp: 24.0,
            has_qp: false,
            low_since: None,
            high_streak: 0,
            input_burst_until: None,
        }
    }

    /// 画质设置的码率上限变化时更新（重新满血）
    pub fn set_ceiling(&mut self, ceiling_kbps: u32) {
        if self.ceiling_kbps != ceiling_kbps {
            self.ceiling_kbps = ceiling_kbps;
            self.target_kbps = ceiling_kbps;
            self.low_since = None;
            self.high_streak = 0;
        }
    }

    /// 收到键鼠突发操作（点击/滚轮/按键）：立刻恢复满码率并在 `INPUT_BURST_HOLD` 内保持满血
    pub fn on_input_activity(&mut self, now: Instant) {
        self.input_burst_until = Some(now + INPUT_BURST_HOLD);
        self.low_since = None;
        self.target_kbps = self.ceiling_kbps;
    }

    /// 编码出一帧后更新状态，返回建议活跃码率（kbps）
    pub fn on_frame(
        &mut self,
        bytes: usize,
        avg_qp: Option<u8>,
        key: bool,
        ceiling_kbps: u32,
        fps: u8,
        now: Instant,
    ) -> u32 {
        self.set_ceiling(ceiling_kbps);
        let fps = fps.max(1) as f64;
        let expected_bytes = (ceiling_kbps as f64 * 125.0 / fps).max(1.0);
        let instant_load = (bytes as f64 / expected_bytes).clamp(0.0, 2.0);
        let instant_kbps = bytes as f64 * 8.0 * fps / 1000.0;

        // 关键帧瞬时字节很大，不把关键帧当成普通运动污染稳态均值，但直接唤醒满血
        if key {
            self.low_since = None;
            self.target_kbps = self.ceiling_kbps;
            return self.target_kbps;
        }

        self.ema_load = self.ema_load * 0.80 + instant_load * 0.20;
        self.ema_output_kbps = self.ema_output_kbps * 0.85 + instant_kbps * 0.15;
        if let Some(qp) = avg_qp {
            let qp = qp as f64;
            if self.has_qp {
                self.ema_qp = self.ema_qp * 0.75 + qp * 0.25;
            } else {
                self.ema_qp = qp;
                self.has_qp = true;
            }
        }

        let in_burst = self.input_burst_until.is_some_and(|until| now < until);
        let qp_high = avg_qp.is_some_and(|q| q as f64 >= HIGH_QP_THRESH)
            || (self.has_qp && self.ema_qp >= HIGH_QP_THRESH);

        if instant_load >= HIGH_LOAD_THRESH || self.ema_load >= HIGH_LOAD_THRESH {
            self.high_streak = self.high_streak.saturating_add(1);
        } else {
            self.high_streak = 0;
        }

        // 满血瞬间恢复条件：2 帧高负载、QP 偏高、或键鼠交互窗口内
        if in_burst || qp_high || self.high_streak >= 2 {
            self.low_since = None;
            self.target_kbps = self.ceiling_kbps;
            return self.target_kbps;
        }

        // 静态桌面平滑降流条件：低负载 + 清晰画质持续 3.5 秒以上
        let qp_clean = !self.has_qp || self.ema_qp < HIGH_QP_THRESH;
        if self.ema_load <= LOW_LOAD_THRESH && qp_clean && self.ceiling_kbps > FLOOR_KBPS {
            let since = *self.low_since.get_or_insert(now);
            if now.saturating_duration_since(since) >= STATIC_HOLD {
                let desired = (self.ema_output_kbps * OUTPUT_HEADROOM)
                    .max(self.ceiling_kbps as f64 * MIN_CEILING_RATIO)
                    .max(FLOOR_KBPS as f64)
                    .min(self.ceiling_kbps as f64)
                    .round() as u32;
                // 每次平滑向目标靠拢，避免单帧剧烈跳变
                if desired < self.target_kbps {
                    let step = ((self.target_kbps - desired) / 4).max(200);
                    self.target_kbps = self.target_kbps.saturating_sub(step).max(desired);
                } else {
                    self.target_kbps = desired;
                }
            }
        } else if self.ema_load > LOW_LOAD_THRESH * 1.35 {
            self.low_since = None;
        }

        self.target_kbps
    }

    pub fn target_kbps(&self) -> u32 {
        self.target_kbps
    }

    /// 与网络拥塞控制 `flow_kbps` 取较小值
    pub fn effective_kbps(&self, flow_kbps: u32) -> u32 {
        flow_kbps.min(self.target_kbps)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn static_scene_lowers_bitrate_and_motion_restores_instantly() {
        let ceiling = 30_000u32;
        let fps = 60u8;
        let mut cr = ContentRate::new(ceiling);
        let t0 = Instant::now();
        // Expected bytes per frame at 30 Mbps / 60 fps = 62,500 B.
        // Static desktop emits ~3,000 B per frame (load ~0.048) with low QP = 20.
        for i in 0..300 {
            let t = t0 + Duration::from_millis(i * 20); // 6 seconds total
            cr.on_frame(3_000, Some(20), false, ceiling, fps, t);
        }
        // Should drop toward 45% of 30,000 = 13,500 kbps
        assert!(
            cr.target_kbps() <= 15_000 && cr.target_kbps() >= 13_500,
            "got {}",
            cr.target_kbps()
        );

        // Sudden motion (2 high-load frames): restores immediately to full ceiling!
        let t_move = t0 + Duration::from_secs(7);
        cr.on_frame(45_000, Some(24), false, ceiling, fps, t_move);
        cr.on_frame(45_000, Some(24), false, ceiling, fps, t_move + Duration::from_millis(16));
        assert_eq!(cr.target_kbps(), ceiling);
    }

    #[test]
    fn high_qp_or_input_burst_restores_full_ceiling_immediately() {
        let ceiling = 20_000u32;
        let mut cr = ContentRate::new(ceiling);
        let t0 = Instant::now();
        for i in 0..300 {
            cr.on_frame(1_500, Some(18), false, ceiling, 60, t0 + Duration::from_millis(i * 20));
        }
        assert!(cr.target_kbps() < ceiling);
        // High QP restores in 1 frame
        cr.on_frame(2_000, Some(38), false, ceiling, 60, t0 + Duration::from_secs(7));
        assert_eq!(cr.target_kbps(), ceiling);

        // Drop again, then input burst restores immediately
        for i in 0..300 {
            cr.on_frame(1_500, Some(18), false, ceiling, 60, t0 + Duration::from_secs(8) + Duration::from_millis(i * 20));
        }
        assert!(cr.target_kbps() < ceiling);
        cr.on_input_activity(t0 + Duration::from_secs(15));
        assert_eq!(cr.target_kbps(), ceiling);
    }
}
