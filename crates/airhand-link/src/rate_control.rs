//! 统一码率与帧率决策器（单一真相源，`RateController`）。
//!
//! 将网络拥塞控制（[`Flow`]）、内容复杂度感知（[`ContentRate`]）与用户画质配置（[`QualitySettings`]）
//! 收敛到唯一出口 [`RateDecision`]：
//! * **自适应开启（`adaptive = true`）**：`encoder_kbps = min(net_estimate_kbps, content_rate_kbps, user_cap_kbps)`，
//!   `pacer_kbps = encoder_kbps`，`fps = user_fps`；
//! * **自适应关闭（`adaptive = false`）**：`encoder_kbps = user_target_kbps`、`pacer_kbps = user_target_kbps`、
//!   `fps = user_fps`，内容自适应与拥塞估测均不介入降速，发送平滑只做突发整形、绝不低于目标码率限流。

use std::time::Instant;

use airhand_proto::session::QualitySettings;

use crate::content_rate::ContentRate;
use crate::flow::Flow;

/// 统一码率与帧率决策输出（编码器、发包平滑、采集/节流与 Stats HUD 的唯一真相源）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RateDecision {
    /// 编码器应立即生效的目标码率（kbps）
    pub encoder_kbps: u32,
    /// 发包/突发平滑参考码率（kbps）；自适应关闭时恒等于用户目标码率
    pub pacer_kbps: u32,
    /// 目标帧率（fps）
    pub fps: u8,
    /// 当前是否处于自适应模式
    pub adaptive: bool,
}

#[derive(Debug, Clone)]
pub struct RateController {
    user_kbps: u32,
    user_fps: u8,
    adaptive: bool,
    content: ContentRate,
    last: RateDecision,
}

impl RateController {
    pub fn new(settings: QualitySettings) -> Self {
        let user_kbps = settings.bitrate_kbps;
        let user_fps = settings.fps.max(1);
        let adaptive = settings.adaptive;
        let decision = RateDecision {
            encoder_kbps: user_kbps,
            pacer_kbps: user_kbps,
            fps: user_fps,
            adaptive,
        };
        Self {
            user_kbps,
            user_fps,
            adaptive,
            content: ContentRate::new(user_kbps),
            last: decision,
        }
    }

    /// 原子更新用户画质配置并同步到 `Flow` 在途控制器
    pub fn update_settings(&mut self, settings: QualitySettings, flow: &Flow) -> RateDecision {
        self.user_kbps = settings.bitrate_kbps;
        self.user_fps = settings.fps.max(1);
        self.adaptive = settings.adaptive;
        flow.set_target(self.user_kbps, self.adaptive);
        self.content.set_ceiling(self.user_kbps);
        self.decide(flow.bitrate_kbps())
    }

    /// 键鼠交互突发信号：在自适应模式下立即唤醒内容自适应满血恢复
    pub fn on_input_activity(&mut self, now: Instant) {
        self.content.on_input_activity(now);
    }

    /// 编码完一帧后反馈真实码流字节与 QP。
    /// 自适应关闭时直接保持用户目标码率，避免静态画面把固定码率拉低。
    pub fn on_encoded_frame(
        &mut self,
        bytes: usize,
        avg_qp: Option<u8>,
        key: bool,
        net_kbps: u32,
        now: Instant,
    ) {
        if !self.adaptive {
            return;
        }
        let ceiling = net_kbps.min(self.user_kbps);
        self.content
            .on_frame(bytes, avg_qp, key, ceiling, self.user_fps, now);
    }

    /// 计算当前唯一真相源决策 `{ encoder_kbps, pacer_kbps, fps, adaptive }`
    pub fn decide(&mut self, net_kbps: u32) -> RateDecision {
        let decision = if self.adaptive {
            let net_capped = net_kbps.min(self.user_kbps);
            let enc = self.content.effective_kbps(net_capped).min(self.user_kbps);
            RateDecision {
                encoder_kbps: enc,
                // 发送步调保持网络可用上限，避免静态降流后突然滚屏吐出大帧时被 pacer 反向卡住
                pacer_kbps: net_capped,
                fps: self.user_fps,
                adaptive: true,
            }
        } else {
            RateDecision {
                encoder_kbps: self.user_kbps,
                pacer_kbps: self.user_kbps,
                fps: self.user_fps,
                adaptive: false,
            }
        };
        self.last = decision;
        decision
    }

    pub fn decision(&self) -> RateDecision {
        self.last
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn settings(kbps: u32, fps: u8, adaptive: bool) -> QualitySettings {
        QualitySettings {
            bitrate_kbps: kbps,
            fps,
            adaptive,
            ..QualitySettings::default()
        }
    }

    #[test]
    fn adaptive_off_locks_encoder_and_pacer_to_user_target() {
        let s = settings(50_000, 60, false);
        let flow = Flow::default();
        let mut rc = RateController::new(s);
        rc.update_settings(s, &flow);
        let t0 = Instant::now();

        // 即使静态场景持续 10 秒且网络估测跌到 4 Mbps，关闭自适应时必须严格锁定用户目标码率与帧率
        for i in 0..300 {
            rc.on_encoded_frame(2_000, Some(18), false, 4_000, t0 + Duration::from_millis(i * 33));
            let d = rc.decide(4_000);
            assert_eq!(d.encoder_kbps, 50_000);
            assert_eq!(d.pacer_kbps, 50_000);
            assert_eq!(d.fps, 60);
            assert!(!d.adaptive);
        }
    }

    #[test]
    fn adaptive_on_takes_min_of_net_content_and_user_cap() {
        let s = settings(30_000, 60, true);
        let flow = Flow::default();
        let mut rc = RateController::new(s);
        rc.update_settings(s, &flow);
        let t0 = Instant::now();

        // 1. 网络估测高于上限时仍受 user_cap 约束
        let d = rc.decide(80_000);
        assert_eq!(d.encoder_kbps, 30_000);
        assert_eq!(d.pacer_kbps, 30_000);

        // 2. 静态桌面持续 7 秒：内容自适应温和降流至 75%，且 pacer_kbps 保持网络上限防滚屏卡顿
        for i in 0..350 {
            rc.on_encoded_frame(3_000, Some(20), false, 30_000, t0 + Duration::from_millis(i * 20));
        }
        let static_dec = rc.decide(30_000);
        assert_eq!(static_dec.encoder_kbps, 22_500);
        assert_eq!(static_dec.pacer_kbps, 30_000);

        // 3. 网络拥塞降到 8 Mbps：立刻取 min(net=8000, content, cap=30000)
        let congested = rc.decide(8_000);
        assert_eq!(congested.encoder_kbps, 8_000);
        assert_eq!(congested.pacer_kbps, 8_000);

        // 4. 输入突发 + 网络恢复：下一帧立即满血恢复到 30 Mbps
        rc.on_input_activity(t0 + Duration::from_secs(7));
        let restored = rc.decide(30_000);
        assert_eq!(restored.encoder_kbps, 30_000);
        assert_eq!(restored.pacer_kbps, 30_000);
    }
}
