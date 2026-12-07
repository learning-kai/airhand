//! 编码内容感知与码率上限守护（ContentRate）。
//!
//! 严格区分「信源熵（Source Entropy）」与「信道容量（Channel Capacity）」：
//! * 在静止或大面积纯白/纯色桌面下，硬件编码器与增量采集自然只输出极小的 Skip 帧或 0 帧，
//!   本身几乎不占用链路带宽；
//! * 若因此人为压低编码器 `target_kbps`，既省不了额外流量，反而会缩水 VBV 码流突发池并触发
//!   硬件编码器运行时 `reconfigure`，导致偶尔滚屏/切屏时首几帧骤糊或掉帧；
//! * 因此 `ContentRate` 仅记录编码负荷与 QP 遥测，并始终将 `target_kbps` 保持为可用网络上限 `ceiling_kbps`，
//!   让静态后的首次滚动无需等待降升恢复即可满清直出。

use std::time::Instant;

#[derive(Debug, Clone)]
pub struct ContentRate {
    ceiling_kbps: u32,
    target_kbps: u32,
    #[allow(dead_code)]
    ema_load: f64,
    #[allow(dead_code)]
    ema_output_kbps: f64,
    #[allow(dead_code)]
    ema_qp: f64,
    #[allow(dead_code)]
    has_qp: bool,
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
        }
    }

    /// 画质设置或网络拥塞控制给出的码率上限变化时立即同步
    pub fn set_ceiling(&mut self, ceiling_kbps: u32) {
        if self.ceiling_kbps != ceiling_kbps {
            self.ceiling_kbps = ceiling_kbps;
            self.target_kbps = ceiling_kbps;
        }
    }

    /// 收到键鼠突发操作（点击/滚轮/按键）：确保立即处于当前上限
    pub fn on_input_activity(&mut self, _now: Instant) {
        self.target_kbps = self.ceiling_kbps;
    }

    /// 编码出一帧后更新内部遥测状态，并始终返回当前可用网络上限 `ceiling_kbps`
    pub fn on_frame(
        &mut self,
        bytes: usize,
        avg_qp: Option<u8>,
        key: bool,
        ceiling_kbps: u32,
        fps: u8,
        _now: Instant,
    ) -> u32 {
        self.set_ceiling(ceiling_kbps);
        let fps = fps.max(1) as f64;
        let ceiling_expected_bytes = (ceiling_kbps as f64 * 125.0 / fps).max(1.0);
        let ceiling_load = (bytes as f64 / ceiling_expected_bytes).clamp(0.0, 2.0);
        let instant_kbps = bytes as f64 * 8.0 * fps / 1000.0;

        if !key {
            self.ema_load = self.ema_load * 0.80 + ceiling_load * 0.20;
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
        }

        self.target_kbps = self.ceiling_kbps;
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
    use std::time::Duration;

    #[test]
    fn static_white_screen_preserves_full_ceiling_and_vbv_headroom() {
        let ceiling = 30_000u32;
        let fps = 60u8;
        let mut cr = ContentRate::new(ceiling);
        let t0 = Instant::now();
        // 大面积静止纯白桌面：编码器每帧仅输出 ~1.5-3 KB（远低于 30 Mbps 均值）
        for i in 0..600 {
            let t = t0 + Duration::from_millis(i * 20); // 12 seconds total
            cr.on_frame(1_800, Some(18), false, ceiling, fps, t);
        }
        // 绝不因画面静态/低熵主动下调编码器码率上限，保留完整 VBV 池应对随时到来的滚屏
        assert_eq!(cr.target_kbps(), ceiling);
        assert_eq!(cr.effective_kbps(ceiling), ceiling);
    }

    #[test]
    fn network_ceiling_changes_propagate_immediately() {
        let mut cr = ContentRate::new(30_000);
        let t0 = Instant::now();
        cr.on_frame(2_000, Some(18), false, 8_000, 60, t0);
        assert_eq!(cr.target_kbps(), 8_000);
        assert_eq!(cr.effective_kbps(8_000), 8_000);

        cr.set_ceiling(25_000);
        assert_eq!(cr.target_kbps(), 25_000);
        cr.on_input_activity(t0 + Duration::from_secs(1));
        assert_eq!(cr.target_kbps(), 25_000);
    }
}
