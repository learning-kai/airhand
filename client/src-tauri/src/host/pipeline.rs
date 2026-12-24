//! 编码管线（每个会话的每一路画面一个线程，见 `airhand_proto::session` 的"多屏"）：取最新帧 → 节流 → 在途控制 → 编码 → 发送。
//!
//! 低延迟的关键：
//! * 永远只编码**最新**的一帧，旧帧直接丢弃，不排队；
//! * 帧率按画面的时间戳节流（见 [`super::pace`]），处理花的时间不会累积成延迟；
//! * 在途（已发送未确认）字节受限，网络变慢时编码器等待而不是把数据堆进缓冲区；
//! * 码率按网络上的排队和带宽估计每帧调整（见 [`airhand_link::flow`]）；
//! * 每一帧参考哪一帧写进画面包头；控制端等不到帧时，编码器支持长期参考帧就从控制端有的那一帧恢复（参考帧失效），
//!   不支持就编关键帧（见 [`airhand_link::refs`]）。
//!
//! 画面停下来之后补画质：画面大面积变化（切换窗口、滚动）时，码率控制只能给这一帧分到大约一帧的码率，
//! 文字是糊的；采集只在画面变化时才有新帧，不补的话控制端就一直停在这一帧上。把最后一帧再编几次，
//! 编码器只需要补残差，几帧之内就接近原画（实测 VideoToolbox H.264、4 Mbps、2880×1800 缩到 1080p 的文字：
//! 42 dB → 58 dB，补的几帧一共约 40 KB）。编码器偶尔丢掉的帧（返回空）也靠这一步补发。

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use airhand_link::flow::Flow;
use airhand_link::host::{Outbox, SendError};
use airhand_link::rate_control::RateController;
use airhand_link::refs::Plan;
use airhand_proto::media::{self, FrameTiming, VideoHeader};
use airhand_proto::session::{HostMsg, HostStats, Notice, QualitySettings};
use bytes::Bytes;
use tokio::sync::mpsc;
use tracing::{info, warn};

use super::capture::{self, Frame};
use super::cursor::{Reported, SharedCursor};
use super::encoder::{Encoder, LtrControl};
use super::input::InputActivity;
use super::pace::Pacer;

/// 画面停下来之后，同一帧最多再编这么多次（高码率档位首帧已足够清晰，减少冗余编码占用）
const REFINE_FRAMES: u8 = 8;
const REFINE_FRAMES_HIGH_BITRATE: u8 = 4;
/// 画面静止这么久之后才开始补：400ms 避开连续打字词间停顿，避免与键入回显抢占编码器
const REFINE_AFTER: Duration = Duration::from_millis(400);
/// 补的这一帧不到这么大，说明已经没什么可补的了
const REFINE_DONE_BYTES: usize = 512;

pub struct Pipeline {
    ctrl: Arc<Ctrl>,
    thread: Option<std::thread::JoinHandle<()>>,
}

struct Ctrl {
    settings: Mutex<QualitySettings>,
    settings_ver: AtomicU64,
    force_key: AtomicBool,
    /// 最近发出去的关键帧的序号（0：还没有）：控制端要的关键帧已经在路上了就不再编（见 [`Pipeline::request_keyframe`]）
    last_key: AtomicU32,
    stop: AtomicBool,
    flow: Arc<Flow>,
    /// 会话的光标（整个会话一份，几路画面谁报的算数见 [`SharedCursor`]）
    cursor: Arc<Mutex<SharedCursor>>,
    /// 键鼠输入活动序号（供内容感知码率控制 `ContentRate` 毫秒级唤醒恢复满码率）
    activity: InputActivity,
    /// 对端是否支持 `CAP_HDR10`
    hdr_allowed: bool,
    /// 本机当前用于传输的物理网卡名
    nic: String,
}

/// 一路画面的编码管线要的东西
pub struct Config {
    /// 第几路画面（写进画面包头和编码器信息）
    pub stream: u8,
    /// 看哪个显示器
    pub display: u8,
    /// 这一路的画质（短边上限已经和这一路按显示的大小要的取了较严的）
    pub settings: QualitySettings,
    /// 这一路画面的发送队列
    pub video: mpsc::Sender<Bytes>,
    /// 控制消息（编码器、采集失败和光标状态走控制通道，光标图像走大块通道：形状图像有几十 KB，不能挡控制消息）
    pub out: Outbox,
    /// 这一路的在途控制和码率（会话一开始就建好，换显示器时接着用）
    pub flow: Arc<Flow>,
    pub cursor: Arc<Mutex<SharedCursor>>,
    /// 键鼠输入活动读取器（零锁检测交互爆发）
    pub activity: InputActivity,
    /// 控制端是否声明支持 `CAP_HDR10`
    pub hdr_allowed: bool,
    /// 当前活跃网卡名称（供 Stats HUD 显示）
    pub nic: Option<String>,
}

impl Pipeline {
    pub fn start(config: Config) -> Self {
        let Config {
            stream,
            display,
            settings,
            video,
            out,
            flow,
            cursor,
            activity,
            hdr_allowed,
            nic,
        } = config;
        let ctrl = Arc::new(Ctrl {
            settings: Mutex::new(settings),
            settings_ver: AtomicU64::new(0),
            force_key: AtomicBool::new(true),
            last_key: AtomicU32::new(0),
            stop: AtomicBool::new(false),
            flow,
            cursor,
            activity,
            hdr_allowed,
            nic: nic.unwrap_or_default(),
        });
        let c = ctrl.clone();
        let thread = std::thread::Builder::new()
            .name(format!("airhand-encoder-{stream}"))
            .spawn(move || run(c, stream, display, video, out))
            .expect("spawn encoder");
        Self {
            ctrl,
            thread: Some(thread),
        }
    }

    pub fn update_settings(&self, s: QualitySettings) {
        *self.ctrl.settings.lock().unwrap() = s;
        self.ctrl.settings_ver.fetch_add(1, Ordering::Release);
    }

    /// 要一个关键帧。`after`：控制端收到的最后一帧：在那之后已经发过关键帧（还在路上）就不再编。
    /// 解码出错、换路缺了帧、界面切回来各自会要，一个往返里的几次请求只编一个；`None`：一定要编
    pub fn request_keyframe(&self, after: Option<u32>) {
        let sent = self.ctrl.last_key.load(Ordering::Acquire);
        if let Some(after) = after
            && sent != 0
            && sent.wrapping_sub(after) as i32 > 0
        {
            return;
        }
        self.ctrl.force_key.store(true, Ordering::Release);
    }

    /// Join off the async worker before replacing a pipeline: old encoded frames
    /// must not interleave with the new encoder's keyframe.
    pub async fn stop(mut self) {
        self.ctrl.stop.store(true, Ordering::Release);
        self.ctrl.flow.wake();
        if let Some(thread) = self.thread.take() {
            let _ = tokio::task::spawn_blocking(move || thread.join()).await;
        }
    }
}

impl Drop for Pipeline {
    fn drop(&mut self) {
        self.ctrl.stop.store(true, Ordering::Release);
        self.ctrl.flow.wake();
    }
}

// ───────────────────────────── 编码线程 ─────────────────────────────

fn send_cancellable(out: &mpsc::Sender<Bytes>, stop: &AtomicBool, mut bytes: Bytes) -> bool {
    loop {
        if stop.load(Ordering::Acquire) {
            return false;
        }
        match out.try_send(bytes) {
            Ok(()) => return true,
            Err(mpsc::error::TrySendError::Closed(_)) => return false,
            Err(mpsc::error::TrySendError::Full(b)) => {
                bytes = b;
                std::thread::sleep(Duration::from_millis(1));
            }
        }
    }
}

/// 发一条控制消息；控制通道排满了（网络跟不上）就等着，直到管线被停下
fn send_msg_cancellable(out: &Outbox, stop: &AtomicBool, msg: &HostMsg) -> bool {
    let msg = Outbox::encode(msg);
    loop {
        if stop.load(Ordering::Acquire) {
            return false;
        }
        match out.send_encoded(msg.clone()) {
            Ok(()) => return true,
            Err(SendError::Closed | SendError::TooLarge) => return false,
            Err(SendError::Full) => std::thread::sleep(Duration::from_millis(5)),
        }
    }
}

/// 关掉编码器。卡住了的硬件编码器关掉时可能要等一会儿（这期间这一路画面停着）：太久的记一笔
fn drop_encoder(enc: &mut Option<Encoder>) {
    let started = Instant::now();
    *enc = None;
    let took = started.elapsed();
    if took > Duration::from_millis(500) {
        warn!(
            took_ms = took.as_millis() as u64,
            "closing the encoder took long"
        );
    }
}

fn run(ctrl: Arc<Ctrl>, stream: u8, screen: u8, video: mpsc::Sender<Bytes>, out: Outbox) {
    capture::raise_priority();
    let mut settings = *ctrl.settings.lock().unwrap();
    let mut ver = ctrl.settings_ver.load(Ordering::Acquire);
    let hdr_allowed = ctrl.hdr_allowed;
    #[cfg(windows)]
    let mut _hdr_guard = (hdr_allowed && settings.hdr).then(capture::HdrCaptureGuard::acquire);
    // 控制端的游戏模式要光标画进画面：读带光标的那一路（见 capture 的"带光标的画面"）
    let mut draw = settings.draw_cursor;
    let mut sub = capture::subscribe(screen, settings.fps, settings.max_short, draw);
    let mut enc: Option<Encoder> = None;
    // 硬件编码器连续失败时改用软件编码；GPU 零拷贝连续失败时硬件编码器改用内存里的画面
    let mut hw_failures = 0u32;
    let mut gpu_failures = 0u32;
    let (mut frame_seq, mut cursor_seq, mut shape_seq) = (0u64, 0u64, 0u64);
    // 光标有变化还没发出去（大块通道的队列满了）：下一轮再发最新的
    let mut cursor_pending = false;
    let mut last_frame: Option<Arc<Frame>> = None;
    let mut pacer = Pacer::new(settings.fps);
    // 统一码率与帧率决策器（单一真相源）：输出 { encoder_kbps, pacer_kbps, fps, adaptive }
    let mut rate_ctrl = RateController::new(settings);
    let mut decision = rate_ctrl.update_settings(settings, &ctrl.flow);
    let mut last_input_seq = ctrl.activity.seq();
    let mut reported_error: Option<String> = None;
    // 补画质：还要补几次、最早什么时候补、上一帧是否是静态补画质帧
    let mut refine_left = 0u8;
    let mut refine_due = Instant::now();
    let mut last_was_refine = false;
    // T0 观测：帧号、每秒实际编码帧率、采集/送编丢帧数、当前生效码率
    let mut frame_id = 0u32;
    let mut stats_since = Instant::now();
    let mut stats_frames = 0u32;
    let mut stats_capture_drops = 0u32;
    info!(stream, screen, ?settings, ?decision, hdr_allowed, "encoding pipeline started");

    // 控制通道的队列满了（网络跟不上）就等着，直到管线被停下
    let send = |msg: &HostMsg| send_msg_cancellable(&out, &ctrl.stop, msg);
    let notice = |n: Notice| send(&HostMsg::Notice(Some(n)));

    while !ctrl.stop.load(Ordering::Acquire) {
        let stats_elapsed = stats_since.elapsed();
        if stats_elapsed >= Duration::from_secs(1) {
            let actual_fps = stats_frames as f32 / stats_elapsed.as_secs_f32().max(0.001);
            let _ = out.send(&HostMsg::Stats(HostStats {
                stream,
                target_kbps: settings.bitrate_kbps,
                encoder_kbps: decision.encoder_kbps,
                target_fps: decision.fps,
                actual_fps,
                capture_drops: stats_capture_drops,
                nic: ctrl.nic.clone(),
            }));
            stats_since = Instant::now();
            stats_frames = 0;
            stats_capture_drops = 0;
        }
        let cur_input_seq = ctrl.activity.seq();
        if cur_input_seq != last_input_seq {
            last_input_seq = cur_input_seq;
            rate_ctrl.on_input_activity(Instant::now());
        }
        let v = ctrl.settings_ver.load(Ordering::Acquire);
        if v != ver {
            ver = v;
            let prev_short = settings.max_short;
            settings = *ctrl.settings.lock().unwrap();
            #[cfg(windows)]
            {
                let want_hdr = hdr_allowed && settings.hdr;
                if want_hdr && _hdr_guard.is_none() {
                    _hdr_guard = Some(capture::HdrCaptureGuard::acquire());
                } else if !want_hdr {
                    _hdr_guard = None;
                }
            }
            // 只有 macOS 在采集时缩放，其余平台改分辨率不用换采集
            let resized = cfg!(target_os = "macos") && settings.max_short != prev_short;
            if resized || settings.draw_cursor != draw {
                // 换一路采集：旧的画面不再用，等新的一路的第一帧（采集一开始就会给）；光标状态重新发。
                // 只是要不要光标变了：画面只差一个光标，接着编增量帧，不用关键帧
                info!(
                    max_short = settings.max_short,
                    draw = settings.draw_cursor,
                    "switching the capture"
                );
                if resized {
                    ctrl.force_key.store(true, Ordering::Release);
                }
                draw = settings.draw_cursor;
                sub = capture::subscribe(screen, settings.fps, settings.max_short, draw);
                (frame_seq, cursor_seq, shape_seq) = (0, 0, 0);
                last_frame = None;
                refine_left = 0;
                last_was_refine = false;
            }
            sub.set_fps(settings.fps);
            pacer.set_fps(settings.fps);
            decision = rate_ctrl.update_settings(settings, &ctrl.flow);
            if let Some(e) = &mut enc {
                e.set_bitrate(decision.encoder_kbps);
                // 需要重建编码器（例如换了编码格式或 HDR 开关）：用上一帧马上重建，画面静止时也立即生效，
                // 控制端也能马上收到新的 HostMsg::Encoder（界面上显示的是实际在用的格式）
                if let Some(f) = &last_frame
                    && !e.compatible(f, &settings, hdr_allowed)
                {
                    ctrl.force_key.store(true, Ordering::Release);
                }
            }
            info!(?settings, ?decision, "quality settings updated");
        }

        let wait = if refine_left > 0 {
            refine_due
                .saturating_duration_since(Instant::now())
                .clamp(Duration::from_millis(1), Duration::from_millis(40))
        } else {
            Duration::from_millis(40)
        };
        let slot = sub.slot();
        let (fs, cs) = slot.wait_change(frame_seq, cursor_seq, wait, draw);

        // 光标变化：可见性和形状引用走控制通道（只留最新值）；控制端还没有的形状（动画光标第一次转到的帧）
        // 先把图像排进大块通道，和剪贴板共用：队列满了不等，下一轮再发最新形状（见 CursorCache）。
        // 同时看好几个显示器时只听光标所在的那一路（见 SharedCursor）
        if cs > cursor_seq {
            cursor_seq = cs;
            cursor_pending = true;
        }
        if cursor_pending {
            let c = slot.cursor();
            let shape = match &c.shape {
                Some(s) if c.shape_seq > shape_seq => Some(s.as_ref()),
                _ => None,
            };
            let reported =
                ctrl.cursor
                    .lock()
                    .unwrap()
                    .report(stream, c.here, &out, c.visibility, shape);
            match reported {
                Ok(Reported::Sent) => {
                    shape_seq = c.shape_seq;
                    cursor_pending = false;
                }
                // 不归这一路管：之后归它管的时候形状要重发一遍（别的一路可能换过形状）
                Ok(Reported::Ignored) => {
                    shape_seq = 0;
                    cursor_pending = false;
                }
                Err(e) => {
                    // 没发出去的图像由 CursorCache 忘掉；可见性已经独立发送。
                    if matches!(e, SendError::Closed | SendError::TooLarge) {
                        break;
                    }
                }
            }
        }

        let force = ctrl.force_key.load(Ordering::Acquire);
        if fs <= frame_seq {
            if let Some(err) = slot.error()
                && reported_error.as_ref() != Some(&err)
            {
                if !notice(Notice::CaptureFailed {
                    detail: err.clone(),
                }) {
                    break;
                }
                reported_error = Some(err);
            }
            // 画面静止时，若最后一帧（如直连不可靠 VIDEO_FEC 尾帧）超过租约仍未收到 ACK，
            // 立即驱逐并补发关键帧恢复，避免静态画面卡死并在 20s 后误触发 ack_stalled 断开会话。
            let pruned = ctrl.flow.prune_expired();
            let tail_lost = ctrl.flow.take_pruned_key() || pruned;
            if tail_lost {
                ctrl.force_key.store(true, Ordering::Release);
            }
            // 画面静止但控制端需要关键帧（例如解码器重置）、等不到帧了要恢复，或者该补画质了：重新编码上一帧
            let refine = refine_left > 0 && Instant::now() >= refine_due;
            let recover = ctrl.flow.recovering();
            if !((force || tail_lost || refine || recover) && last_frame.is_some()) {
                continue;
            }
        } else if reported_error.take().is_some() {
            // 报告过采集失败，现在又有新画面了：让控制端撤下提示
            if !notice(Notice::CaptureRecovered) {
                break;
            }
        }

        // 帧率节流：按画面的时间戳排时间线（见 pace），不按上一帧编完的时刻。
        // 若上一帧仅为静止补画质帧而此刻刚出现真实新画面（例如键盘打字刚落屏），跳过等待立即编码，省去 12–25ms 回显延迟
        let fresh_ready = fs > frame_seq;
        if !(fresh_ready && last_was_refine) {
            let wait = pacer.wait(Instant::now());
            if !wait.is_zero() {
                capture::sleep_precise(wait);
            }
        }
        // 在途控制：网络跟不上时在这里等待（期间新的画面会覆盖旧画面，不会排队）
        while !ctrl
            .flow
            .wait_window(settings.fps, &ctrl.stop, Duration::from_millis(10))
        {
            if ctrl.stop.load(Ordering::Acquire) {
                return;
            }
            if stats_since.elapsed() >= Duration::from_secs(1) {
                let actual_fps = stats_frames as f32 / stats_since.elapsed().as_secs_f32().max(0.001);
                let _ = out.send(&HostMsg::Stats(HostStats {
                    stream,
                    target_kbps: settings.bitrate_kbps,
                    encoder_kbps: decision.encoder_kbps,
                    target_fps: decision.fps,
                    actual_fps,
                    capture_drops: stats_capture_drops,
                    nic: ctrl.nic.clone(),
                }));
                stats_since = Instant::now();
                stats_frames = 0;
                stats_capture_drops = 0;
            }
            if ctrl.settings_ver.load(Ordering::Acquire) != ver {
                break;
            }
        }
        if ctrl.flow.take_pruned_key() {
            ctrl.force_key.store(true, Ordering::Release);
        }
        if ctrl.settings_ver.load(Ordering::Acquire) != ver {
            continue;
        }
        // 取等待期间到达的最新一帧；没有的话重新编码上一帧（关键帧、补画质）
        let (frame, fresh) = match slot.try_newer(frame_seq, draw) {
            Some((s, f)) => {
                if frame_seq > 0 && s > frame_seq + 1 {
                    stats_capture_drops = stats_capture_drops
                        .saturating_add((s - frame_seq - 1).min(u32::MAX as u64) as u32);
                }
                frame_seq = s;
                (f, true)
            }
            None => match &last_frame {
                Some(f) => (f.clone(), false),
                None => continue,
            },
        };
        let started = Instant::now();
        pacer.done(if fresh { frame.captured } else { started });

        let mut force = ctrl.force_key.swap(false, Ordering::AcqRel);
        // 刚从 wait_change / wait_window 醒来时再次检测键鼠/滚轮输入，确保滚屏第 1 帧就以满血码率编码
        let cur_input_seq = ctrl.activity.seq();
        if cur_input_seq != last_input_seq {
            last_input_seq = cur_input_seq;
            rate_ctrl.on_input_activity(started);
        }
        decision = rate_ctrl.decide(ctrl.flow.bitrate_kbps());
        if !enc
            .as_ref()
            .is_some_and(|e| e.compatible(&frame, &settings, hdr_allowed))
        {
            drop_encoder(&mut enc);
            match Encoder::new(
                &frame,
                &settings,
                decision.encoder_kbps,
                hw_failures < 3,
                gpu_failures < 2,
                hdr_allowed,
            ) {
                Ok(e) => {
                    let mut info = e.info().clone();
                    info.stream = stream;
                    if !send(&HostMsg::Encoder(info)) {
                        break;
                    }
                    enc = Some(e);
                    force = true;
                }
                Err(e) => {
                    warn!("can't create the encoder: {e:#}");
                    ctrl.force_key.store(true, Ordering::Release);
                    std::thread::sleep(Duration::from_millis(500));
                    continue;
                }
            }
        }
        let e = enc.as_mut().unwrap();
        // 单一真相源（RateController）：自适应开启取 min(net, content, cap)；关闭则锁定用户目标码率
        e.set_bitrate(decision.encoder_kbps);
        // 参考帧：控制端等不到帧时从它有的长期参考帧恢复（做不到就编关键帧），平时隔一阵标一个长期参考帧
        let plan = ctrl.flow.plan(e.ltr_slots());
        force |= plan.key;
        let plan = if force {
            Plan {
                key: true,
                ..Plan::default()
            }
        } else {
            if plan.mark.is_some() || plan.recover.is_some() {
                e.set_ltr(LtrControl {
                    mark: plan.mark,
                    recover: plan.recover,
                });
            }
            plan
        };

        // 新画面、关键帧之后从头开始补；补的帧本身只减次数
        if fresh || force {
            refine_left = if settings.bitrate_kbps >= 15_000 {
                REFINE_FRAMES_HIGH_BITRATE
            } else {
                REFINE_FRAMES
            };
            refine_due = started + REFINE_AFTER;
            last_was_refine = false;
        } else {
            refine_left = refine_left.saturating_sub(1);
            last_was_refine = true;
        }
        let encode_start = Instant::now();
        match e.encode(&frame, force) {
            Ok(Some(ef)) => {
                let encode_end = Instant::now();
                if ctrl.stop.load(Ordering::Acquire) {
                    break;
                }
                stats_frames = stats_frames.saturating_add(1);
                rate_ctrl.on_encoded_frame(
                    ef.data.len(),
                    ef.avg_qp,
                    ef.key,
                    ctrl.flow.bitrate_kbps(),
                    encode_end,
                );
                let size = media::MAX_HEADER_LEN + ef.data.len();
                if size > media::MAX_VIDEO_PACKET {
                    notice(Notice::CaptureFailed {
                        detail: "encoded frame exceeds the video budget".into(),
                    });
                    break;
                }
                while !ctrl
                    .flow
                    .wait_room_for_fps(size, decision.fps, &ctrl.stop, Duration::from_millis(10))
                {
                    if ctrl.stop.load(Ordering::Acquire) {
                        return;
                    }
                    // Apply a pending encoder/resolution change as soon as
                    // possible. Re-encode the latest frame and let the
                    // encoded-frame window below pace its new keyframe.
                    if ctrl.settings_ver.load(Ordering::Acquire) != ver
                        || ctrl.force_key.load(Ordering::Acquire)
                    {
                        break;
                    }
                    if stats_since.elapsed() >= Duration::from_secs(1) {
                        let actual_fps = stats_frames as f32 / stats_since.elapsed().as_secs_f32().max(0.001);
                        let _ = out.send(&HostMsg::Stats(HostStats {
                            stream,
                            target_kbps: settings.bitrate_kbps,
                            encoder_kbps: decision.encoder_kbps,
                            target_fps: decision.fps,
                            actual_fps,
                            capture_drops: stats_capture_drops,
                            nic: ctrl.nic.clone(),
                        }));
                        stats_since = Instant::now();
                        stats_frames = 0;
                        stats_capture_drops = 0;
                    }
                }
                if ctrl.flow.take_pruned_key() {
                    ctrl.force_key.store(true, Ordering::Release);
                }
                let (seq, reference) = ctrl.flow.sent_frame(size, ef.key, plan, ef.ltr);
                if ef.key {
                    ctrl.last_key.store(seq, Ordering::Release);
                }
                let info = e.info();
                let len = ef.data.len();
                if !fresh && !force && len < REFINE_DONE_BYTES {
                    refine_left = 0;
                }
                // 重新编码的上一帧就是现在的画面（画面一直没变），采集时间记为现在：
                // 控制端按采集时间做音画同步，用旧的时间会以为这一帧严重滞后，让声音跟着多等
                let capture_us = super::clock::us(if fresh { frame.captured } else { started });
                let enc_start_us = super::clock::us(encode_start)
                    .saturating_sub(capture_us)
                    .min(u32::MAX as u64) as u32;
                let enc_end_us = super::clock::us(encode_end)
                    .saturating_sub(capture_us)
                    .min(u32::MAX as u64) as u32;
                frame_id = frame_id.wrapping_add(1);
                let header = VideoHeader {
                    seq,
                    stream,
                    key: ef.key,
                    codec: info.codec,
                    width: info.width as u16,
                    height: info.height as u16,
                    capture_us,
                    reference,
                    color: ef.color,
                    timing: Some(FrameTiming {
                        frame_id,
                        encode_start_us: enc_start_us,
                        encode_end_us: enc_end_us,
                        send_us: 0,
                    }),
                };
                let packet = Bytes::from(media::frame(&header.encode(), &[&ef.data]));
                if !send_cancellable(&video, &ctrl.stop, packet) {
                    ctrl.flow.discard(seq);
                    break;
                }
            }
            Ok(None) => {
                stats_capture_drops = stats_capture_drops.saturating_add(1);
                if force {
                    ctrl.force_key.store(true, Ordering::Release);
                }
            }
            Err(err) => {
                warn!(
                    gpu = e.uses_gpu(),
                    "encoding failed, recreating the encoder: {err:#}"
                );
                if e.uses_gpu() {
                    gpu_failures += 1;
                } else if e.info().hardware {
                    hw_failures += 1;
                }
                drop_encoder(&mut enc);
                ctrl.force_key.store(true, Ordering::Release);
            }
        }
        last_frame = Some(frame);
    }
    info!(stream, screen, "encoding pipeline stopped");
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stopping_encoder_interrupts_a_full_output_queue() {
        let (tx, _rx) = mpsc::channel(1);
        tx.try_send(Bytes::from_static(b"old")).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let thread =
            std::thread::spawn(move || send_cancellable(&tx, &flag, Bytes::from_static(b"new")));
        stop.store(true, Ordering::Release);
        assert!(!thread.join().unwrap());
    }

    /// 控制通道排满了：编码线程等着，直到有空位或者管线被停下；写任务不在了就不等了
    #[test]
    fn control_messages_wait_for_room_or_stop() {
        use airhand_link::host::queue;
        use airhand_proto::session::Notice;
        let (out, mut control, _bulk) = queue::channel();
        let n = HostMsg::Notice(Some(Notice::NoDisplays));
        while out.send(&n).is_ok() {}
        let stop = Arc::new(AtomicBool::new(false));
        let (o, s) = (out.clone(), stop.clone());
        let waiting = std::thread::spawn(move || send_msg_cancellable(&o, &s, &n));
        std::thread::sleep(Duration::from_millis(30));
        assert!(!waiting.is_finished());
        // 写任务发走了一条：放进去了
        assert!(control.try_recv().is_some());
        assert!(waiting.join().unwrap());

        let n = HostMsg::Notice(Some(Notice::NoDisplays));
        let (o, s) = (out.clone(), stop.clone());
        let waiting = std::thread::spawn(move || send_msg_cancellable(&o, &s, &n));
        std::thread::sleep(Duration::from_millis(30));
        stop.store(true, Ordering::Release);
        assert!(!waiting.join().unwrap());

        drop(control);
        stop.store(false, Ordering::Release);
        assert!(!send_msg_cancellable(&out, &stop, &HostMsg::Notice(None)));
    }
}
