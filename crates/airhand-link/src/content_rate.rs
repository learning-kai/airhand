//! 零像素回读内容自适应码率控制器（Clean-Room MIT 实现）。
//!
//! 根据编码器每帧输出字节数（`bytes`）与硬件平均量化参数（`avg_qp`）判断桌面是否处于静态/低活动状态：
//! * 连续 4 秒处于低负载且画质无压力时，平滑下调编码器目标码率，减少校园网路由缓冲占用与发热；
//! * 一旦画面出现动态变化（窗口拖动、网页滚动、游戏）或 QP 升高，或收到键鼠点击/滚轮突发信号，
//!   **下一帧立即无条件恢复到上限码率**，零模糊感。

#[derive(Debug, Clone)]
pub struct ContentAdaptiveRate {
    ceiling_kbps: u32,
    current_kbps: u32,
    fps: u32,
    enabled: bool,
    reduced: bool,
    quiet_frames: u32,
    active_frames: u32,
    pressure_frames: u32,
    cooldown_frames: u32,
    ema_load: f64,
    ema_output_kbps: f64,
    ema_qp: f64,
}

impl ContentAdaptiveRate {
    pub fn new(ceiling_kbps: u32, fps: u8, enabled: bool) -> Self {
        Self {
            ceiling_kbps,
            current_kbps: ceiling_kbps,
            fps: u32::from(fps.max(1)),
            enabled,
            reduced: false,
            quiet_frames: 0,
            active_frames: 0,
            pressure_frames: 0,
            cooldown_frames: 0,
            ema_load: 1.0,
            ema_output_kbps: ceiling_kbps as f64,
            ema_qp: 0.0,
        }
    }

    pub fn set_limits(&mut self, ceiling_kbps: u32, fps: u8, enabled: bool) {
        self.enabled = enabled;
        self.fps = u32::from(fps.max(1));
        if ceiling_kbps != self.ceiling_kbps {
            self.ceiling_kbps = ceiling_kbps;
            self.current_kbps = ceiling_kbps;
            self.reduced = false;
            self.quiet_frames = 0;
            self.active_frames = 0;
            self.pressure_frames = 0;
            self.cooldown_frames = self.fps;
            self.ema_output_kbps = ceiling_kbps as f64;
        }
        if !enabled && self.reduced {
            self.current_kbps = self.ceiling_kbps;
            self.reduced = false;
        }
    }

    /// 键鼠突发活动（点击/滚轮/按键）时立即恢复满码率，确保交互瞬间无任何压缩模糊。
    pub fn poke_activity(&mut self) {
        if self.reduced {
            self.current_kbps = self.ceiling_kbps;
            self.reduced = false;
            self.quiet_frames = 0;
            self.cooldown_frames = self.fps;
        }
    }

    /// 当前内容自适应建议的编码器目标码率（kbps）。
    pub fn target_kbps(&self) -> u32 {
        if self.enabled {
            self.current_kbps.min(self.ceiling_kbps)
        } else {
            self.ceiling_kbps
        }
    }

    /// 每帧编码完成后喂入字节数与 QP，返回是否建议调整码率。
    pub fn observe(&mut self, bytes: usize, avg_qp: Option<u32>, is_key: bool) -> Option<u32> {
        if !self.enabled || self.ceiling_kbps == 0 || is_key {
            return None;
        }
        let fps = self.fps.max(1) as f64;
        let sample_kbps = (bytes as f64 * 8.0 * fps / 1000.0).min(self.ceiling_kbps as f64 * 2.0);
        self.ema_output_kbps = 0.875 * self.ema_output_kbps + 0.125 * sample_kbps;

        let expected_bytes = (self.current_kbps.max(1) as f64 * 1000.0 / 8.0 / fps).max(1.0);
        let load = (bytes as f64 / expected_bytes).min(2.0);
        self.ema_load = 0.875 * self.ema_load + 0.125 * load;

        if let Some(qp) = avg_qp.filter(|&q| q > 0) {
            let q = (qp as f64).min(51.0);
            self.ema_qp = if self.ema_qp == 0.0 {
                q
            } else {
                0.875 * self.ema_qp + 0.125 * q
            };
        }

        if self.cooldown_frames > 0 {
            self.cooldown_frames -= 1;
            return None;
        }

        let pressure = self.ema_qp >= 36.0;
        self.pressure_frames = if pressure {
            self.pressure_frames.saturating_add(1)
        } else {
            0
        };
        self.quiet_frames = if self.ema_load <= 0.22 && !pressure {
            self.quiet_frames.saturating_add(1)
        } else {
            0
        };
        self.active_frames = if self.ema_load >= 0.50 {
            self.active_frames.saturating_add(1)
        } else {
            0
        };

        if !self.reduced && self.quiet_frames >= self.fps.saturating_mul(4) {
            self.quiet_frames = 0;
            let floor = ((self.ceiling_kbps as f64 * 0.45) as u32)
                .max(4_000)
                .min(self.ceiling_kbps);
            let demand = ((self.ema_output_kbps * 1.25) as u32).min(self.ceiling_kbps);
            let target = demand.max(floor);
            let benefit = ((self.ceiling_kbps as f64 * 0.15) as u32).max(1_000);
            if self.current_kbps > target && self.current_kbps - target >= benefit {
                self.current_kbps = target;
                self.reduced = true;
                self.cooldown_frames = self.fps.saturating_mul(2);
                return Some(target);
            }
        }

        if self.reduced && (self.active_frames >= 2 || self.pressure_frames >= 2) {
            self.active_frames = 0;
            self.pressure_frames = 0;
            self.current_kbps = self.ceiling_kbps;
            self.reduced = false;
            self.cooldown_frames = self.fps;
            return Some(self.ceiling_kbps);
        }

        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reduces_on_static_desktop_and_snaps_back_on_motion() {
        let mut r = ContentAdaptiveRate::new(20_000, 60, true);
        // 4 秒极低码率静止画面（每帧 ~1 KB）
        let mut lowered = None;
        for _ in 0..260 {
            if let Some(v) = r.observe(1_000, Some(18), false) {
                lowered = Some(v);
            }
        }
        let low = lowered.expect("should reduce bitrate during static desktop");
        assert!(low < 20_000 && low >= 9_000);

        // 冷却过后，突然出现高动态帧（每帧 35 KB）应在 2 帧内立即恢复上限
        let mut restored = None;
        for _ in 0..130 {
            if let Some(v) = r.observe(35_000, Some(26), false) {
                restored = Some(v);
            }
        }
        assert_eq!(restored, Some(20_000));
        assert_eq!(r.target_kbps(), 20_000);
    }
}
