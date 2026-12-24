//! 注入线程：会话把输入交给它就接着处理别的，不等注入完。
//!
//! 注入是同步的，有的还很慢：X11 上输入键盘布局里没有的文字要临时绑定键码，每一段都要等 10–20 ms（见 `x11.rs`），
//! 一长段文字要好几秒。在会话的任务里直接注入的话，这期间会话什么也处理不了：Pong 发不出去，画面的确认没人处理
//! （在途帧窗口停住，画面卡住），本机用户断开控制端也要等它输完。读任务还会被堵住，后面的输入读得晚了，
//! 被 `InputClock` 当成网络上耽搁的过时输入丢掉——超长的文字输到一半变成了"释放所有按键"。
//!
//! 所以每个会话一个线程，[`Injector`] 在这个线程上创建、使用、释放：
//!
//! * 输入按交来的顺序排队。排着的有上限（[`MAX_QUEUED`]）：排不下的整批丢掉，并在那个位置松开所有按键
//!   （丢掉的里面可能有松开按键），排着的都注入完了才接着收——不会丢一批收一批、文字中间一块一块地缺；
//! * 会话结束（[`InjectorThread`] 被丢掉）时排着的不再注入，松开所有按键后线程结束。很长的一段文字分成小段交给
//!   注入器（[`TEXT_PIECE`]），每段之间看一眼会话是不是结束了：本机用户断开控制端之后，最多再输入一小段。

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex, RwLock, mpsc};
use std::time::{Duration, Instant};

use airhand_link::host::InputSink;
use airhand_proto::session::{DisplayInfo, InputEvent, MouseButton};
use tracing::{debug, warn};

use super::Injector;

/// 多控制端并发操作时的软性键鼠租约时长：
/// 当前活跃控制端在最后一次键鼠输入后的 1.2 秒内享有独占操作权，避免多台设备同时抢鼠标/打字串键；
/// 拖曳按住鼠标键时延长保护至 4 秒；空闲或断开后立即无感交接并自动释放前任修饰键。
const ARBITER_LEASE_IDLE: Duration = Duration::from_millis(1200);
const ARBITER_LEASE_DRAG: Duration = Duration::from_millis(4000);

#[derive(Default)]
struct ArbiterState {
    owner: Option<u64>,
    last_active: Option<Instant>,
    buttons_down: u8,
    owner_tx: Option<mpsc::Sender<Job>>,
}

struct InputArbiter {
    state: Mutex<ArbiterState>,
}

impl InputArbiter {
    fn new() -> Self {
        Self {
            state: Mutex::new(ArbiterState::default()),
        }
    }

    fn claim(
        &self,
        session_id: u64,
        events: &[InputEvent],
        self_tx: Option<mpsc::Sender<Job>>,
        now: Instant,
    ) -> bool {
        let mut g = self.state.lock().unwrap();
        let prev_owner = g.owner;
        if let Some(owner) = prev_owner
            && owner != session_id
        {
            let lease = if g.buttons_down > 0 {
                ARBITER_LEASE_DRAG
            } else {
                ARBITER_LEASE_IDLE
            };
            if g.last_active.is_some_and(|t| now.saturating_duration_since(t) < lease) {
                return false;
            }
            // 切换控制权前，先让上一位控制端松开所有按住的修饰键/鼠标键，防止 Shift/Ctrl 卡住
            if let Some(old_tx) = g.owner_tx.take() {
                let _ = old_tx.send(Job::ReleaseAll);
            }
            debug!(from = owner, to = session_id, "multi-controller input lease handed off");
            g.buttons_down = 0;
        }
        g.owner = Some(session_id);
        g.last_active = Some(now);
        if self_tx.is_some() {
            g.owner_tx = self_tx;
        }
        for ev in events {
            if let InputEvent::MouseButton { down, .. } = ev {
                if *down {
                    g.buttons_down = g.buttons_down.saturating_add(1);
                } else {
                    g.buttons_down = g.buttons_down.saturating_sub(1);
                }
            }
        }
        true
    }

    fn release_owner(&self, session_id: u64) {
        let mut g = self.state.lock().unwrap();
        if g.owner == Some(session_id) {
            g.owner = None;
            g.last_active = None;
            g.buttons_down = 0;
            g.owner_tx = None;
        }
    }
}

fn global_arbiter() -> &'static InputArbiter {
    static ARBITER: LazyLock<InputArbiter> = LazyLock::new(InputArbiter::new);
    &ARBITER
}

#[cfg(test)]
static NEXT_INJECTOR_ID: AtomicU64 = AtomicU64::new(1 << 48);

/// 排着还没注入完的输入最多占这么多字节（见 [`cost`]）。平时线程跟得上，排着的不到一批；
/// 只有文字输得慢的时候才会排起来
const MAX_QUEUED: usize = 4 << 20;

/// 一次交给注入器的文字最多这么多个字符。每个事件、每段文字之间都检查取消，
/// 包括前端已经分好的小段：不能把一整批小段重新合成一次不可取消的调用。
const TEXT_PIECE: usize = 512;

/// 注入器：各平台的 [`Injector`]（测试里是假的）
pub(super) trait Inject {
    fn handle(&mut self, events: &[InputEvent], display: &DisplayInfo);
    fn release_all(&mut self);
}

impl Inject for Injector {
    fn handle(&mut self, events: &[InputEvent], display: &DisplayInfo) {
        Injector::handle(self, events, display);
    }

    fn release_all(&mut self) {
        Injector::release_all(self);
    }
}

enum Job {
    Input {
        events: Vec<InputEvent>,
        /// 每一路画面对应的显示器（见 [`display_for`]）
        displays: Vec<DisplayInfo>,
        /// 这一批的 [`cost`]
        cost: usize,
    },
    ReleaseAll,
}

/// 会话和注入线程都看得到的
struct Shared {
    /// 排着的（包括正在注入的那一批）占了多少字节
    queued: AtomicUsize,
    /// 会话结束了：排着的不再注入
    closed: AtomicBool,
    /// 输入活动计数（供内容感知码率引擎 `ContentRate` 毫秒级唤醒恢复满码率）
    activity: AtomicU64,
}

struct ExpressState {
    session_id: u64,
    arbiter: Option<&'static InputArbiter>,
    tx: Mutex<Option<mpsc::Sender<Job>>>,
    displays: RwLock<Vec<DisplayInfo>>,
    dropping: AtomicBool,
    shared: Arc<Shared>,
    /// 左键抬起或触摸抬起时递增，通知会话按需探测远端文本输入焦点（供手机端自动弹出软键盘）
    click_tx: tokio::sync::watch::Sender<u64>,
}

impl ExpressState {
    fn submit(&self, events: Vec<InputEvent>, displays: &[DisplayInfo]) {
        if displays.is_empty() || self.shared.closed.load(Ordering::Acquire) {
            return;
        }
        if let Some(arbiter) = self.arbiter {
            let self_tx = self.tx.lock().unwrap().clone();
            if !arbiter.claim(self.session_id, &events, self_tx, Instant::now()) {
                return;
            }
        }
        self.shared.activity.fetch_add(1, Ordering::Relaxed);
        let clicked = events.iter().any(|ev| {
            matches!(
                ev,
                InputEvent::MouseButton {
                    button: MouseButton::Left,
                    down: false,
                }
            )
        });
        let cost = cost(&events);
        let queued = self.shared.queued.load(Ordering::Acquire);
        let dropping = self.dropping.load(Ordering::Acquire);
        let room = !dropping || queued == 0;
        if !room || queued.saturating_add(cost) > MAX_QUEUED {
            if !self.dropping.swap(true, Ordering::AcqRel) {
                warn!(
                    queued,
                    "input arrives faster than it can be injected, dropping it until the backlog is gone"
                );
                self.send(Job::ReleaseAll);
            }
            return;
        }
        self.dropping.store(false, Ordering::Release);
        self.shared.queued.fetch_add(cost, Ordering::AcqRel);
        self.send(Job::Input {
            events,
            displays: displays.to_vec(),
            cost,
        });
        if clicked {
            self.click_tx.send_modify(|v| *v = v.wrapping_add(1));
        }
    }

    fn send(&self, job: Job) {
        let mut guard = self.tx.lock().unwrap();
        if let Some(tx) = guard.as_ref()
            && tx.send(job).is_err()
        {
            warn!("the input thread is gone, this controller's input will be ignored");
            *guard = None;
        }
    }
}

/// 实现 `airhand_link::host::InputSink`，供读任务在收到 `datagram::INPUT` 时零拷贝直投注入线程。
struct FastInputSink(Arc<ExpressState>);

impl InputSink for FastInputSink {
    fn inject(&self, events: Vec<InputEvent>) {
        let displays = self.0.displays.read().unwrap().clone();
        self.0.submit(events, &displays);
    }
}

fn raise_input_priority() {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::System::Threading::{
            GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL,
        };
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
    }
    #[cfg(not(windows))]
    crate::host::capture::raise_priority();
}

/// 一个会话的注入线程（见模块说明）。丢掉时松开所有按键
pub struct InjectorThread {
    state: Arc<ExpressState>,
}

impl InjectorThread {
    pub fn for_session(session_id: u64) -> Self {
        Self::spawn_for(session_id, Some(global_arbiter()), Injector::new)
    }

    /// `make` 在注入线程上调用：注入器不用能在线程之间传（单元测试各跑各的，不共享全局多控制端仲裁器）
    #[cfg(test)]
    fn spawn<I: Inject>(make: impl FnOnce() -> I + Send + 'static) -> Self {
        Self::spawn_for(NEXT_INJECTOR_ID.fetch_add(1, Ordering::Relaxed), None, make)
    }

    fn spawn_for<I: Inject>(
        session_id: u64,
        arbiter: Option<&'static InputArbiter>,
        make: impl FnOnce() -> I + Send + 'static,
    ) -> Self {
        let (tx, rx) = mpsc::channel();
        let shared = Arc::new(Shared {
            queued: AtomicUsize::new(0),
            closed: AtomicBool::new(false),
            activity: AtomicU64::new(0),
        });
        let sh = shared.clone();
        let spawned = std::thread::Builder::new()
            .name("airhand-inject".into())
            .spawn(move || {
                raise_input_priority();
                run(make(), rx, &sh);
            });
        if let Err(e) = &spawned {
            warn!("can't start the input thread, this controller's input will be ignored: {e}");
        }
        let (click_tx, _) = tokio::sync::watch::channel(0u64);
        Self {
            state: Arc::new(ExpressState {
                session_id,
                arbiter,
                tx: Mutex::new(spawned.is_ok().then_some(tx)),
                displays: RwLock::new(Vec::new()),
                dropping: AtomicBool::new(false),
                shared,
                click_tx,
            }),
        }
    }

    /// 订阅左键点击 / 触摸抬起通知（供会话在点击后异步探测文本输入框焦点）
    #[cfg(any(windows, target_os = "macos"))]
    pub fn click_receiver(&self) -> tokio::sync::watch::Receiver<u64> {
        self.state.click_tx.subscribe()
    }

    /// 更新当前各路画面对应的显示器列表，供 `datagram::INPUT` 极速直通路径坐标换算使用。
    pub fn set_displays(&self, displays: Vec<DisplayInfo>) {
        *self.state.displays.write().unwrap() = displays;
    }

    /// 返回给 `airhand_link::host::Platform::input_sink` 的直通注入句柄（绕过会话主循环）
    pub fn sink(&self) -> Arc<dyn InputSink> {
        Arc::new(FastInputSink(self.state.clone()))
    }

    /// 获取可跨线程共享的输入活动读取器
    pub fn activity_reader(&self) -> InputActivity {
        InputActivity(self.state.shared.clone())
    }

    /// 把一批输入排给注入线程，不等它注入。`displays`：现在每一路画面对应的显示器（第 `i` 项是第 `i` 路，
    /// 坐标换算用，见 [`display_for`]），不能是空的
    pub fn handle(&mut self, events: Vec<InputEvent>, displays: &[DisplayInfo]) {
        self.state.submit(events, displays);
    }

    /// 排在前面的输入都注入完之后，松开所有按着的键
    pub fn release_all(&mut self) {
        self.state.send(Job::ReleaseAll);
    }

    /// 马上取消尚未注入的事件，并唤醒空闲线程。停止编码器之前就应调用。
    pub fn cancel(&mut self) {
        self.state.shared.closed.store(true, Ordering::Release);
        *self.state.tx.lock().unwrap() = None;
        if let Some(arbiter) = self.state.arbiter {
            arbiter.release_owner(self.state.session_id);
        }
    }
}

/// 跨线程无锁读取键鼠输入活动序号（每批键鼠注入自增 1），供 `ContentRate` 毫秒级恢复码率。
#[derive(Clone)]
pub struct InputActivity(Arc<Shared>);

impl InputActivity {
    pub fn seq(&self) -> u64 {
        self.0.activity.load(Ordering::Relaxed)
    }
}

impl Drop for InjectorThread {
    fn drop(&mut self) {
        // 排着的不再注入。发送端随之丢掉，线程醒来后松开所有按键、结束（不在这里等它：这里是会话的任务）
        self.state.shared.closed.store(true, Ordering::Release);
        *self.state.tx.lock().unwrap() = None;
        if let Some(arbiter) = self.state.arbiter {
            arbiter.release_owner(self.state.session_id);
        }
    }
}

/// 一批输入排着的时候大约占多少字节
fn cost(events: &[InputEvent]) -> usize {
    events
        .iter()
        .map(|e| {
            size_of::<InputEvent>()
                + match e {
                    InputEvent::Text { text } => text.len(),
                    InputEvent::Key { code, .. } => code.len(),
                    _ => 0,
                }
        })
        .sum()
}

/// 注入线程：按顺序注入，直到会话结束
fn run<I: Inject>(mut injector: I, jobs: mpsc::Receiver<Job>, shared: &Shared) {
    while let Ok(job) = jobs.recv() {
        if shared.closed.load(Ordering::Acquire) {
            break;
        }
        match job {
            Job::Input {
                events,
                displays,
                cost,
            } => {
                inject(&mut injector, &events, &displays, shared);
                shared.queued.fetch_sub(cost, Ordering::AcqRel);
            }
            Job::ReleaseAll => injector.release_all(),
        }
    }
    injector.release_all();
}

/// 一个输入事件按哪个显示器换算坐标（`displays` 的第 `i` 项是第 `i` 路画面的，见 `airhand_proto::session` 的"多屏"）：
/// 绝对移动按它说的那一路（没有这一路的按第 0 路），别的（触摸）按第 0 路；键盘、相对移动用不到它
fn display_for<'a>(event: &InputEvent, displays: &'a [DisplayInfo]) -> &'a DisplayInfo {
    let stream = match event {
        InputEvent::MouseMove { stream, .. } => *stream as usize,
        _ => 0,
    };
    displays.get(stream).unwrap_or(&displays[0])
}

/// 注入一批输入。太长的文字（见 [`TEXT_PIECE`]）分成小段，会话结束了就不再往下输
fn inject<I: Inject>(
    injector: &mut I,
    events: &[InputEvent],
    displays: &[DisplayInfo],
    shared: &Shared,
) {
    for event in events {
        if shared.closed.load(Ordering::Acquire) {
            return;
        }
        let display = display_for(event, displays);
        let InputEvent::Text { text } = event else {
            injector.handle(std::slice::from_ref(event), display);
            continue;
        };
        let mut rest = text.as_str();
        while !rest.is_empty() {
            if shared.closed.load(Ordering::Acquire) {
                return;
            }
            let end = rest
                .char_indices()
                .nth(TEXT_PIECE)
                .map_or(rest.len(), |(at, _)| at);
            let (piece, tail) = rest.split_at(end);
            if piece.len() == text.len() {
                injector.handle(std::slice::from_ref(event), display);
            } else {
                injector.handle(&[InputEvent::Text { text: piece.into() }], display);
            }
            rest = tail;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[derive(Debug, PartialEq)]
    enum Call {
        Input(Vec<InputEvent>),
        ReleaseAll,
    }

    /// 假的注入器：每注入一批先记下来，再等一个许可才算注入完（像 X11 上输入文字那样慢）
    struct Slow {
        calls: mpsc::Sender<Call>,
        permits: mpsc::Receiver<()>,
    }

    impl Inject for Slow {
        fn handle(&mut self, events: &[InputEvent], _: &DisplayInfo) {
            let _ = self.calls.send(Call::Input(events.to_vec()));
            let _ = self.permits.recv();
        }

        fn release_all(&mut self) {
            let _ = self.calls.send(Call::ReleaseAll);
        }
    }

    /// 注入器那边发生了什么，什么时候让它注入完一批
    struct Probe {
        calls: mpsc::Receiver<Call>,
        permits: mpsc::Sender<()>,
    }

    impl Probe {
        /// 注入器接下来做的事
        fn next(&self) -> Call {
            self.calls
                .recv_timeout(Duration::from_secs(5))
                .expect("the injector wasn't called")
        }

        /// 注入器还卡在上一批上（或者没事可做）
        fn idle(&self) -> bool {
            matches!(self.calls.try_recv(), Err(mpsc::TryRecvError::Empty))
        }

        /// 让注入器注入完 `n` 批
        fn permit(&self, n: usize) {
            for _ in 0..n {
                self.permits.send(()).unwrap();
            }
        }

        /// 注入线程结束了（注入器被丢掉了）
        fn ended(&self) -> bool {
            matches!(
                self.calls.recv_timeout(Duration::from_secs(5)),
                Err(mpsc::RecvTimeoutError::Disconnected)
            )
        }
    }

    fn start() -> (InjectorThread, Probe) {
        let (calls_tx, calls) = mpsc::channel();
        let (permits, permits_rx) = mpsc::channel();
        let thread = InjectorThread::spawn(move || Slow {
            calls: calls_tx,
            permits: permits_rx,
        });
        (thread, Probe { calls, permits })
    }

    fn display() -> DisplayInfo {
        DisplayInfo {
            index: 0,
            name: "test".into(),
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
            primary: true,
        }
    }

    fn text(s: &str) -> InputEvent {
        InputEvent::Text { text: s.into() }
    }

    fn key(code: &str, down: bool) -> InputEvent {
        InputEvent::Key {
            code: code.into(),
            down,
        }
    }

    /// 多屏：绝对移动按它说的那一路画面的显示器换算，没有那一路时按第 0 路；别的事件按第 0 路
    #[test]
    fn moves_use_the_display_of_their_stream() {
        let second = DisplayInfo {
            index: 1,
            name: "second".into(),
            x: 1920,
            ..display()
        };
        let displays = [display(), second];
        let mv = |stream| InputEvent::MouseMove {
            x: 0.5,
            y: 0.5,
            stream,
        };
        assert_eq!(display_for(&mv(1), &displays).name, "second");
        assert_eq!(display_for(&mv(0), &displays).name, "test");
        assert_eq!(display_for(&mv(3), &displays).name, "test");
        assert_eq!(display_for(&key("KeyA", true), &displays).name, "test");
    }

    /// 会话把输入交出去就返回，注入器还卡在前一批上也一样；注入的顺序就是交来的顺序
    #[test]
    fn handing_input_over_does_not_wait_for_the_injector() {
        let (mut thread, probe) = start();
        let d = display();
        thread.handle(vec![text("slow")], std::slice::from_ref(&d));
        assert_eq!(probe.next(), Call::Input(vec![text("slow")]));
        thread.handle(vec![key("KeyA", true)], std::slice::from_ref(&d));
        thread.release_all();
        thread.handle(vec![key("KeyA", false)], std::slice::from_ref(&d));
        assert!(probe.idle());
        probe.permit(3);
        assert_eq!(probe.next(), Call::Input(vec![key("KeyA", true)]));
        assert_eq!(probe.next(), Call::ReleaseAll);
        assert_eq!(probe.next(), Call::Input(vec![key("KeyA", false)]));
    }

    /// 会话结束：排着的不再注入，松开所有按键，线程结束
    #[test]
    fn ending_the_session_drops_queued_input_and_releases_the_keys() {
        let (mut thread, probe) = start();
        let d = display();
        thread.handle(vec![key("KeyA", true)], std::slice::from_ref(&d));
        assert_eq!(probe.next(), Call::Input(vec![key("KeyA", true)]));
        thread.handle(vec![text("never typed")], std::slice::from_ref(&d));
        thread.handle(vec![text("neither is this")], std::slice::from_ref(&d));
        drop(thread);
        probe.permit(1);
        assert_eq!(probe.next(), Call::ReleaseAll);
        assert!(probe.ended());
    }

    /// 排不下的输入整批丢掉，在那个位置松开所有按键；排着的都注入完了才接着收
    #[test]
    fn a_backlog_that_is_too_long_is_cut_off_and_the_keys_are_released() {
        let (mut thread, probe) = start();
        let d = display();
        thread.handle(vec![key("ShiftLeft", true)], std::slice::from_ref(&d));
        assert_eq!(probe.next(), Call::Input(vec![key("ShiftLeft", true)]));
        thread.handle(
            vec![text(&"x".repeat(MAX_QUEUED))],
            std::slice::from_ref(&d),
        );
        // 前面的还没注入完：排得下的也不收
        thread.handle(vec![key("KeyB", true)], std::slice::from_ref(&d));
        probe.permit(1);
        assert_eq!(probe.next(), Call::ReleaseAll);
        assert!(probe.idle());
        thread.handle(vec![key("KeyC", true)], std::slice::from_ref(&d));
        assert_eq!(probe.next(), Call::Input(vec![key("KeyC", true)]));
    }

    /// 正常前端一次发送 64 个 512 字符的事件：断开后不能继续执行这一批的剩余事件。
    #[test]
    fn frontend_text_chunks_remain_cancellable_inside_a_batch() {
        let (mut thread, probe) = start();
        let piece = text(&"界".repeat(TEXT_PIECE));
        thread.handle(vec![piece.clone(); 64], &[display()]);
        assert_eq!(probe.next(), Call::Input(vec![piece]));
        drop(thread);
        probe.permit(1);
        assert_eq!(probe.next(), Call::ReleaseAll);
        assert!(probe.ended());
    }

    /// 太长的文字分成小段输：一个字不少，和前后的事件的先后不变；会话结束了就不再往下输
    #[test]
    fn long_text_is_typed_in_pieces_and_stops_when_the_session_ends() {
        let long = "界".repeat(TEXT_PIECE * 2 + 7);
        let batch = vec![
            key("ShiftLeft", true),
            text(&long),
            text("short"),
            key("ShiftLeft", false),
        ];
        let (mut thread, probe) = start();
        probe.permit(6);
        thread.handle(batch.clone(), &[display()]);
        assert_eq!(probe.next(), Call::Input(vec![key("ShiftLeft", true)]));
        let mut typed = String::new();
        for chars in [TEXT_PIECE, TEXT_PIECE, 7] {
            let Call::Input(events) = probe.next() else {
                panic!("expected a piece of the text");
            };
            let [InputEvent::Text { text }] = &events[..] else {
                panic!("expected a piece of the text, got {events:?}");
            };
            assert_eq!(text.chars().count(), chars);
            typed += text;
        }
        assert_eq!(typed, long);
        assert_eq!(probe.next(), Call::Input(vec![text("short")]));
        assert_eq!(probe.next(), Call::Input(vec![key("ShiftLeft", false)]));
        drop(thread);
        assert_eq!(probe.next(), Call::ReleaseAll);
        assert!(probe.ended());

        // 输第一段的时候会话结束了
        let (mut thread, probe) = start();
        thread.handle(batch, &[display()]);
        probe.permit(1);
        assert_eq!(probe.next(), Call::Input(vec![key("ShiftLeft", true)]));
        assert!(matches!(probe.next(), Call::Input(_)));
        drop(thread);
        probe.permit(1);
        assert_eq!(probe.next(), Call::ReleaseAll);
        assert!(probe.ended());
    }

    #[test]
    fn multi_controller_input_arbiter_fair_lease_and_handoff() {
        let arbiter = InputArbiter::new();
        let t0 = Instant::now();
        let (tx1, rx1) = mpsc::channel();
        let (tx2, _rx2) = mpsc::channel();

        // 控制端 1 开始输入 -> 获得租约
        assert!(arbiter.claim(1, &[key("KeyA", true)], Some(tx1.clone()), t0));
        // 300ms 内控制端 2 并发输入 -> 礼貌抑制，不抢鼠标/不串键
        assert!(!arbiter.claim(2, &[key("KeyB", true)], Some(tx2.clone()), t0 + Duration::from_millis(300)));
        // 1.3s 空闲后控制端 2 接管 -> 自动释放前任修饰键
        assert!(arbiter.claim(2, &[key("KeyB", true)], Some(tx2.clone()), t0 + Duration::from_millis(1300)));
        assert!(matches!(rx1.try_recv(), Ok(Job::ReleaseAll)));

        // 控制端 2 断开后 -> 控制端 1 0ms 立即接管
        arbiter.release_owner(2);
        assert!(arbiter.claim(1, &[key("KeyC", true)], Some(tx1), t0 + Duration::from_millis(1310)));
    }
}
