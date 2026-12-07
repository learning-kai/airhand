//! Windows 锁屏远程自动解锁注入器（支持「登录选项」自动识别与切换 PIN / 密码）。
//!
//! 当 Windows 被控端以 SYSTEM 服务运行（见 `crate::winsvc`）且会话真正处于锁屏状态
//! （`desktop::is_session_locked()` 为 `true`，严格排除未锁屏的 UAC 弹窗）时，
//! 在独立 OS 线程上切到 `Winlogon` 安全桌面：
//! 1. 安全收起锁屏幕布（发送 `ControlLeft`，不产生可打印字符）；
//! 2. 通过 Windows UI Automation (`IUIAutomation`) 检查 `LogonUI.exe` 当前激活的输入框：
//!    - 若当前为人脸/指纹等无文本输入框界面，或激活的输入框与目标方式不匹配，
//!      自动展开「登录选项 / Sign-in options」并切换到对应的 PIN 或密码输入框并聚焦；
//!    - UIA 不可用时自动优雅退回直接注入，绝不影响解锁流程；
//! 3. 清空输入框、按节奏注入凭据，先观察 Windows Hello PIN 是否自动提交，必要时补按 Enter。
//!
//! 安全约束：
//! - 绝不记录 PIN/密码明文（连长度也不打印）；
//! - `UnlockSecret` 在函数返回后自动清零内存；
//! - 同一时刻最多只有一个解锁流程在运行（单飞锁）；
//! - 任一步检测到会话已解锁立即中止，绝不向已解锁桌面残留按键。

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use airhand_proto::session::{UnlockMethod, UnlockSecret};
use tracing::{debug, info, warn};
use windows::Win32::Foundation::RECT;
use windows::Win32::System::Com::{
    CLSCTX_ALL, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
    CoUninitialize,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationInvokePattern,
    IUIAutomationSelectionItemPattern, TreeScope_Children, TreeScope_Descendants,
    UIA_ButtonControlTypeId, UIA_ControlTypePropertyId, UIA_EditControlTypeId,
    UIA_HyperlinkControlTypeId, UIA_InvokePatternId, UIA_ListItemControlTypeId,
    UIA_RadioButtonControlTypeId, UIA_SelectionItemPatternId, UIA_TextControlTypeId,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBD_EVENT_FLAGS, KEYBDINPUT,
    KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE, KEYEVENTF_UNICODE,
    MOUSE_EVENT_FLAGS, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
    MOUSEEVENTF_MOVE, MOUSEEVENTF_VIRTUALDESK, MOUSEINPUT, SendInput, VIRTUAL_KEY, VK_CAPITAL,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN,
    SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
};
use windows::Win32::System::Variant::VARIANT;
use windows::core::Interface;

use super::desktop;
use super::input::{INJECTED, keymap};
use super::power;

const MAX_SECRET_BYTES: usize = 256;
const WAKE_SETTLE_MS: u64 = 120;
const CURTAIN_WAIT_MS: u64 = 420;
const UIA_STEP_WAIT_MS: u64 = 320;
const UIA_POLL_INTERVAL_MS: u64 = 220;
const UIA_MAX_PASSES: usize = 10;
/// UIA 准备阶段总时长硬预算：防止 LogonUI 动画/人脸扫描期间 FindAll 慢调用累积拖垮解锁体验
const UIA_TOTAL_BUDGET: Duration = Duration::from_secs(6);
const CHAR_PACE_MS: u64 = 18;
const AUTO_SUBMIT_POLL_STEPS: usize = 14; // 1400 ms: 给 Windows Hello PIN 自动提交留足时间（解锁后 100ms 内即返回）
const POST_ENTER_POLL_STEPS: usize = 45; // 4500 ms: 兼容现代待机唤醒 / 微软账户 / 域登录慢校验（解锁后 100ms 内即返回）
const POLL_STEP_MS: u64 = 100;
/// 防爆破/防 Windows 账户锁定冷却窗口（10 分钟）与窗口内允许的连续失败上限（达到 2 次即熔断，避免触发 Windows Hello 锁号）
const FAILURE_WINDOW: Duration = Duration::from_secs(10 * 60);
const MAX_CONSECUTIVE_FAILURES: usize = 2;

static UNLOCKING: AtomicBool = AtomicBool::new(false);
static UNLOCK_BREAKER: LazyLock<Mutex<UnlockBreaker>> =
    LazyLock::new(|| Mutex::new(UnlockBreaker::default()));

/// 锁屏自动解锁结果
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UnlockOutcome {
    /// 已成功解锁（同时清空失败计数）
    Unlocked,
    /// 本次未成功解锁，但尚未触发冷却熔断（或未实际尝试注入，如会话未锁屏/并发中）
    Failed,
    /// 短时间内连续失败达到上限，已暂停自动解锁以防触发 Windows 账户锁定，需人工介入或等待冷却
    RateLimited { retry_after_secs: u64 },
}

#[derive(Default)]
pub(crate) struct UnlockBreaker {
    failures: VecDeque<Instant>,
}

impl UnlockBreaker {
    fn prune(&mut self, now: Instant) {
        while let Some(&front) = self.failures.front() {
            if now.saturating_duration_since(front) >= FAILURE_WINDOW {
                self.failures.pop_front();
            } else {
                break;
            }
        }
    }

    fn retry_after(&self, now: Instant) -> Duration {
        let Some(&oldest) = self.failures.front() else {
            return Duration::ZERO;
        };
        let elapsed = now.saturating_duration_since(oldest);
        FAILURE_WINDOW.saturating_sub(elapsed).max(Duration::from_secs(1))
    }

    /// 检查当前是否处于冷却熔断期；返回 `Err(剩余冷却时长)` 表示必须拒绝本次自动解锁。
    pub(crate) fn check(&mut self, now: Instant) -> Result<(), Duration> {
        self.prune(now);
        if self.failures.len() >= MAX_CONSECUTIVE_FAILURES {
            Err(self.retry_after(now))
        } else {
            Ok(())
        }
    }

    /// 记录一次实际注入后仍未解锁的失败；若刚达到熔断阈值则返回剩余冷却时长。
    pub(crate) fn record_failure(&mut self, now: Instant) -> Option<Duration> {
        self.prune(now);
        self.failures.push_back(now);
        if self.failures.len() >= MAX_CONSECUTIVE_FAILURES {
            Some(self.retry_after(now))
        } else {
            None
        }
    }

    /// 成功解锁（包括人工解锁）后清空连续失败计数。
    pub(crate) fn record_success(&mut self) {
        self.failures.clear();
    }
}

/// 当检测到会话已解锁（自动解锁成功或本机人工解锁）时重置防锁定失败计数。
pub(crate) fn reset_failures() {
    UNLOCK_BREAKER
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .record_success();
}

struct UnlockGuard;

impl UnlockGuard {
    fn acquire() -> Option<Self> {
        UNLOCKING
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .ok()
            .map(|_| Self)
    }
}

impl Drop for UnlockGuard {
    fn drop(&mut self) {
        UNLOCKING.store(false, Ordering::Release);
    }
}

struct ComGuard(bool);

impl ComGuard {
    fn init() -> Self {
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        Self(hr.is_ok())
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CredKind {
    Pin,
    Password,
}

impl CredKind {
    fn other(self) -> Self {
        match self {
            Self::Pin => Self::Password,
            Self::Password => Self::Pin,
        }
    }
}

/// 根据用户选择的解锁方式（或自动启发式）推断优先使用的凭据类型。
/// - 指定 `Pin` / `Password` 时严格遵循用户选择；
/// - `Auto` 模式：4–12 位纯 ASCII 数字优先尝试 PIN，其余（含字母/符号或更长）优先尝试登录密码。
pub(crate) fn infer_preferred_kind(secret: &str, method: UnlockMethod) -> CredKind {
    match method {
        UnlockMethod::Pin => CredKind::Pin,
        UnlockMethod::Password => CredKind::Password,
        _ => {
            if (4..=12).contains(&secret.len()) && secret.bytes().all(|b| b.is_ascii_digit()) {
                CredKind::Pin
            } else {
                CredKind::Password
            }
        }
    }
}

/// 判断文本中是否包含独立单词 `pin`（避免匹配到 `spinning` 等无关英文词）。
fn contains_pin_word(lower: &str) -> bool {
    let bytes = lower.as_bytes();
    let mut i = 0;
    while i + 3 <= bytes.len() {
        if &bytes[i..i + 3] == b"pin" {
            let before_ok = i == 0 || !bytes[i - 1].is_ascii_alphabetic();
            let after_ok = i + 3 == bytes.len() || !bytes[i + 3].is_ascii_alphabetic();
            if before_ok && after_ok {
                return true;
            }
        }
        i += 1;
    }
    false
}

/// 将 `LogonUI.exe` 中输入框或凭据磁贴的可见名称分类为 PIN 或登录密码。
/// 明确排除「忘记密码/PIN」「图片密码」「指纹/人脸/安全密钥」「登录选项」等非目标项。
pub(crate) fn classify_label(text: &str) -> Option<CredKind> {
    let lower = text.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return None;
    }
    const EXCLUDE: &[&str] = &[
        "忘记",
        "忘記",
        "forgot",
        "reset",
        "重置",
        "图片",
        "圖片",
        "picture",
        "ピクチャ",
        "사진",
        "指纹",
        "指紋",
        "fingerprint",
        "人脸",
        "人臉",
        "面部",
        "face",
        "安全密钥",
        "安全金鑰",
        "security key",
        "fido",
        "智能卡",
        "smart card",
        "登录选项",
        "登入選項",
        "sign-in options",
        "signin options",
        "sign in options",
    ];
    if EXCLUDE.iter().any(|kw| lower.contains(kw)) {
        return None;
    }
    if contains_pin_word(&lower) {
        return Some(CredKind::Pin);
    }
    const PASSWORD_KWS: &[&str] = &[
        "密码",
        "密碼",
        "password",
        "パスワード",
        "암호",
        "kennwort",
        "mot de passe",
        "contraseña",
        "пароль",
    ];
    if PASSWORD_KWS.iter().any(|kw| lower.contains(kw)) {
        return Some(CredKind::Password);
    }
    None
}

/// 判断按钮/链接是否为 Windows 锁屏上的「登录选项 / Sign-in options」。
pub(crate) fn is_signin_options_label(text: &str) -> bool {
    let lower = text.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return false;
    }
    const OPTIONS_KWS: &[&str] = &[
        "登录选项",
        "登入選項",
        "其他登录方式",
        "使用其他方式",
        "选择其他方式",
        "sign-in options",
        "signin options",
        "sign in options",
        "other ways to sign in",
        "more choices",
        "サインイン オプション",
        "로그인 옵션",
        "anmeldeoptionen",
        "options de connexion",
        "opciones de inicio de sesión",
        "параметры входа",
    ];
    OPTIONS_KWS.iter().any(|kw| lower.contains(kw))
}

/// 判断按钮是否为 Windows 锁屏错密/生物识别超时提示屏上的「确定 / OK / 重试」按钮：
/// 该页面没有输入框，必须先点掉才能回到 PIN / 密码输入框。
pub(crate) fn is_dismiss_button_label(text: &str) -> bool {
    let lower = text.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return false;
    }
    matches!(
        lower.as_str(),
        "确定"
            | "確定"
            | "ok"
            | "重试"
            | "重試"
            | "再试一次"
            | "再試一次"
            | "try again"
            | "retry"
            | "取消"
            | "cancel"
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KeyAction {
    /// 物理键扫描码（数字与字母），`shift` 表示是否需要同时按住左 Shift
    Scan { code: &'static str, shift: bool },
    /// 符号、空格或非 ASCII 字符，通过 `KEYEVENTF_UNICODE` 注入，与键盘布局无关
    Unicode(char),
}

/// 将单个字符映射为注入动作：
/// - 数字 `0-9`：固定用物理扫描码 `Digit0`..`Digit9`（Windows Hello 数字 PIN 兼容且不受 Caps Lock 影响）；
/// - ASCII 字母：用物理扫描码 `KeyA`..`KeyZ`，结合 `caps_lock` 状态决定是否按 Shift，确保大小写绝对准确；
/// - 其余字符（符号、空格、非 ASCII）：走 `KEYEVENTF_UNICODE`，不受区域键盘布局差异影响。
pub(crate) fn char_to_key_action(c: char, caps_lock: bool) -> KeyAction {
    let digit = match c {
        '0' => Some("Digit0"),
        '1' => Some("Digit1"),
        '2' => Some("Digit2"),
        '3' => Some("Digit3"),
        '4' => Some("Digit4"),
        '5' => Some("Digit5"),
        '6' => Some("Digit6"),
        '7' => Some("Digit7"),
        '8' => Some("Digit8"),
        '9' => Some("Digit9"),
        _ => None,
    };
    if let Some(code) = digit {
        return KeyAction::Scan { code, shift: false };
    }
    let letter = match c.to_ascii_lowercase() {
        'a' => Some("KeyA"),
        'b' => Some("KeyB"),
        'c' => Some("KeyC"),
        'd' => Some("KeyD"),
        'e' => Some("KeyE"),
        'f' => Some("KeyF"),
        'g' => Some("KeyG"),
        'h' => Some("KeyH"),
        'i' => Some("KeyI"),
        'j' => Some("KeyJ"),
        'k' => Some("KeyK"),
        'l' => Some("KeyL"),
        'm' => Some("KeyM"),
        'n' => Some("KeyN"),
        'o' => Some("KeyO"),
        'p' => Some("KeyP"),
        'q' => Some("KeyQ"),
        'r' => Some("KeyR"),
        's' => Some("KeyS"),
        't' => Some("KeyT"),
        'u' => Some("KeyU"),
        'v' => Some("KeyV"),
        'w' => Some("KeyW"),
        'x' => Some("KeyX"),
        'y' => Some("KeyY"),
        'z' => Some("KeyZ"),
        _ => None,
    };
    if let Some(code) = letter {
        let shift = c.is_ascii_uppercase() ^ caps_lock;
        return KeyAction::Scan { code, shift };
    }
    KeyAction::Unicode(c)
}

fn mouse_input(flags: MOUSE_EVENT_FLAGS, dx: i32, dy: i32) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                mouseData: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: INJECTED,
            },
        },
    }
}

fn keybd(vk: u16, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(vk),
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: INJECTED,
            },
        },
    }
}

fn key_input(code: &str, down: bool) -> Option<INPUT> {
    let k = keymap::lookup(code)?;
    let up = if down {
        KEYBD_EVENT_FLAGS(0)
    } else {
        KEYEVENTF_KEYUP
    };
    Some(match k {
        keymap::Key::Scan(sc, ext) => {
            let ext = if ext {
                KEYEVENTF_EXTENDEDKEY
            } else {
                KEYBD_EVENT_FLAGS(0)
            };
            keybd(0, sc, KEYEVENTF_SCANCODE | ext | up)
        }
        keymap::Key::Vk(vk) => keybd(vk, 0, up),
    })
}

fn send_inputs(batch: &[INPUT]) -> bool {
    if batch.is_empty() {
        return true;
    }
    let sent = crate::host::dpi_aware(|| unsafe {
        SendInput(batch, std::mem::size_of::<INPUT>() as i32)
    });
    if sent > 0 {
        return true;
    }
    // 可能刚从锁屏幕布切换了输入桌面，重新挂载后重试一次
    if desktop::follow() {
        let retry = crate::host::dpi_aware(|| unsafe {
            SendInput(batch, std::mem::size_of::<INPUT>() as i32)
        });
        return retry > 0;
    }
    false
}

/// 在物理像素坐标 `(px, py)` 处执行一次左键单击（作为 UIA `Invoke` / `Select` 之外的兜底点击）。
fn click_screen_point(px: i32, py: i32) -> bool {
    let (vx, vy, vw, vh) = crate::host::dpi_aware(|| unsafe {
        (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN).max(2),
            GetSystemMetrics(SM_CYVIRTUALSCREEN).max(2),
        )
    });
    let nx = (((px - vx) as f64) * 65535.0 / (vw - 1) as f64)
        .round()
        .clamp(0.0, 65535.0) as i32;
    let ny = (((py - vy) as f64) * 65535.0 / (vh - 1) as f64)
        .round()
        .clamp(0.0, 65535.0) as i32;
    let abs = MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK;
    send_inputs(&[
        mouse_input(abs, nx, ny),
        mouse_input(MOUSEEVENTF_LEFTDOWN, 0, 0),
        mouse_input(MOUSEEVENTF_LEFTUP, 0, 0),
    ])
}

fn tap_key(code: &str) -> bool {
    let (Some(d), Some(u)) = (key_input(code, true), key_input(code, false)) else {
        return false;
    };
    send_inputs(&[d, u])
}

fn send_chord(modifier: &str, code: &str) -> bool {
    let (Some(md), Some(kd), Some(ku), Some(mu)) = (
        key_input(modifier, true),
        key_input(code, true),
        key_input(code, false),
        key_input(modifier, false),
    ) else {
        return false;
    };
    send_inputs(&[md, kd, ku, mu])
}

fn send_unicode_char(c: char) -> bool {
    let mut buf = [0u16; 2];
    let units = c.encode_utf16(&mut buf);
    let mut batch = Vec::with_capacity(units.len() * 2);
    for &u in units.iter() {
        batch.push(keybd(0, u, KEYEVENTF_UNICODE));
        batch.push(keybd(0, u, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP));
    }
    send_inputs(&batch)
}

fn caps_lock_on() -> bool {
    unsafe { (GetKeyState(i32::from(VK_CAPITAL.0)) & 1) != 0 }
}

/// 等待 `ms` 毫秒，期间每 `POLL_STEP_MS` 检查一次是否已解锁；若已解锁立即返回 `true`。
fn sleep_checking_unlocked(ms: u64) -> bool {
    let steps = (ms / POLL_STEP_MS) as usize;
    for _ in 0..steps {
        thread::sleep(Duration::from_millis(POLL_STEP_MS));
        if !desktop::is_session_locked() {
            return true;
        }
    }
    let rem = ms % POLL_STEP_MS;
    if rem > 0 {
        thread::sleep(Duration::from_millis(rem));
        if !desktop::is_session_locked() {
            return true;
        }
    }
    !desktop::is_session_locked()
}

/// 等待 `steps * POLL_STEP_MS`，期间每步检查一次是否已解锁；若已解锁立即返回 `true`。
fn wait_until_unlocked(steps: usize) -> bool {
    for _ in 0..steps {
        thread::sleep(Duration::from_millis(POLL_STEP_MS));
        if !desktop::is_session_locked() {
            return true;
        }
    }
    !desktop::is_session_locked()
}

// ───────────────────────────── LogonUI UI Automation ─────────────────────────────

fn element_visible(el: &IUIAutomationElement) -> bool {
    unsafe {
        let enabled = el.CurrentIsEnabled().map(|b| b.as_bool()).unwrap_or(true);
        let offscreen = el
            .CurrentIsOffscreen()
            .map(|b| b.as_bool())
            .unwrap_or(false);
        if !enabled || offscreen {
            return false;
        }
        el.CurrentBoundingRectangle()
            .map(|r| r.right > r.left && r.bottom > r.top)
            .unwrap_or(true)
    }
}

fn element_labels(uia: &IUIAutomation, el: &IUIAutomationElement) -> Vec<String> {
    let mut out = Vec::with_capacity(4);
    unsafe {
        if let Ok(s) = el.CurrentName() {
            let t = s.to_string();
            if !t.trim().is_empty() {
                out.push(t);
            }
        }
        if let Ok(s) = el.CurrentHelpText() {
            let t = s.to_string();
            if !t.trim().is_empty() {
                out.push(t);
            }
        }
        if let Ok(s) = el.CurrentAutomationId() {
            let t = s.to_string();
            if !t.trim().is_empty() {
                out.push(t);
            }
        }
        // Windows 11 XAML LogonUI 经常把可见标题放在 Button / ListItem 的子 Text 元素里
        if let Ok(cond) =
            uia.CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(UIA_TextControlTypeId.0))
            && let Ok(children) = el.FindAll(TreeScope_Children, &cond)
        {
            let len = children.Length().unwrap_or(0).min(6);
            for i in 0..len {
                if let Ok(ch) = children.GetElement(i)
                    && let Ok(s) = ch.CurrentName()
                {
                    let t = s.to_string();
                    if !t.trim().is_empty() {
                        out.push(t);
                    }
                }
            }
        }
    }
    out
}

fn classify_element(uia: &IUIAutomation, el: &IUIAutomationElement) -> Option<CredKind> {
    for lbl in element_labels(uia, el) {
        if let Some(k) = classify_label(&lbl) {
            return Some(k);
        }
    }
    None
}

fn element_rect(el: &IUIAutomationElement) -> Option<RECT> {
    unsafe {
        let r = el.CurrentBoundingRectangle().ok()?;
        (r.right > r.left && r.bottom > r.top).then_some(r)
    }
}

fn find_by_control_types(
    uia: &IUIAutomation,
    root: &IUIAutomationElement,
    types: &[i32],
) -> Vec<IUIAutomationElement> {
    let mut cond = None;
    for &ct in types {
        let Ok(c) =
            (unsafe { uia.CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(ct)) })
        else {
            continue;
        };
        cond = match cond {
            None => Some(c),
            Some(prev) => unsafe { uia.CreateOrCondition(&prev, &c) }.ok().or(Some(prev)),
        };
    }
    let Some(cond) = cond else {
        return Vec::new();
    };
    let Ok(arr) = (unsafe { root.FindAll(TreeScope_Descendants, &cond) }) else {
        return Vec::new();
    };
    let len = unsafe { arr.Length() }.unwrap_or(0);
    let mut out = Vec::with_capacity(len.max(0) as usize);
    for i in 0..len {
        if let Ok(el) = unsafe { arr.GetElement(i) } {
            out.push(el);
        }
    }
    out
}

/// 单次扫描 LogonUI 作用域内交互控件，避免每轮多次全桌面 `TreeScope_Descendants` 遍历造成数秒卡顿。
struct LogonSnapshot {
    active_edit: Option<(IUIAutomationElement, Option<CredKind>, bool)>,
    target_tile: Option<IUIAutomationElement>,
    other_tile: Option<IUIAutomationElement>,
    signin_options: Option<IUIAutomationElement>,
    dismiss_button: Option<IUIAutomationElement>,
}

/// 优先以当前前台窗口（`LogonUI` 主窗口）作为 UIA 扫描根，缩小子树规模；取不到时回退桌面根节点。
fn logon_scan_root(uia: &IUIAutomation) -> Option<IUIAutomationElement> {
    unsafe {
        let fg = GetForegroundWindow();
        if !fg.0.is_null()
            && let Ok(el) = uia.ElementFromHandle(fg)
        {
            return Some(el);
        }
        uia.GetRootElement().ok()
    }
}

/// O(1) 极速路径：直接检查当前焦点元素是否已经是合规的 PIN / 密码输入框，省去整棵 UIA 树遍历与幕布等待。
fn focused_matching_edit(
    uia: &IUIAutomation,
    wanted: CredKind,
    method: UnlockMethod,
) -> Option<IUIAutomationElement> {
    unsafe {
        let el = uia.GetFocusedElement().ok()?;
        let ct = el.CurrentControlType().ok()?;
        if ct != UIA_EditControlTypeId || !element_visible(&el) {
            return None;
        }
        let is_pwd = el.CurrentIsPassword().map(|b| b.as_bool()).unwrap_or(false);
        let kind = classify_element(uia, &el);
        let ok = match kind {
            Some(k) if k == wanted => true,
            None if is_pwd && method == UnlockMethod::Auto => true,
            _ => false,
        };
        ok.then_some(el)
    }
}

/// 检查当前是否仍存在可见的密码/PIN 输入框（用于判断 Windows Hello PIN 是否已自动提交进入“欢迎”加载态）。
fn has_visible_edit_quick(uia: &IUIAutomation) -> Option<bool> {
    unsafe {
        if let Ok(el) = uia.GetFocusedElement()
            && el.CurrentControlType().ok() == Some(UIA_EditControlTypeId)
            && element_visible(&el)
        {
            return Some(true);
        }
    }
    let root = logon_scan_root(uia)?;
    let edits = find_by_control_types(uia, &root, &[UIA_EditControlTypeId.0]);
    Some(edits.into_iter().any(|el| element_visible(&el)))
}

fn scan_logon_controls(
    uia: &IUIAutomation,
    root: &IUIAutomationElement,
    wanted: CredKind,
) -> LogonSnapshot {
    let elements = find_by_control_types(
        uia,
        root,
        &[
            UIA_EditControlTypeId.0,
            UIA_ButtonControlTypeId.0,
            UIA_HyperlinkControlTypeId.0,
            UIA_ListItemControlTypeId.0,
            UIA_RadioButtonControlTypeId.0,
            UIA_TextControlTypeId.0,
        ],
    );
    let mut snap = LogonSnapshot {
        active_edit: None,
        target_tile: None,
        other_tile: None,
        signin_options: None,
        dismiss_button: None,
    };
    let mut fallback_edit: Option<(IUIAutomationElement, Option<CredKind>, bool)> = None;
    let other = wanted.other();

    for el in elements {
        if !element_visible(&el) {
            continue;
        }
        let Ok(ct) = (unsafe { el.CurrentControlType() }) else {
            continue;
        };
        if ct == UIA_EditControlTypeId {
            let is_pwd = unsafe { el.CurrentIsPassword().map(|b| b.as_bool()).unwrap_or(false) };
            let kind = classify_element(uia, &el);
            if kind == Some(wanted) {
                snap.active_edit = Some((el, kind, is_pwd));
            } else if kind.is_some() && snap.active_edit.is_none() {
                snap.active_edit = Some((el, kind, is_pwd));
            } else if is_pwd && fallback_edit.as_ref().is_none_or(|(_, _, p)| !*p) {
                fallback_edit = Some((el, None, true));
            } else if fallback_edit.is_none() {
                fallback_edit = Some((el, None, is_pwd));
            }
            continue;
        }

        let labels = element_labels(uia, &el);
        if labels.is_empty() {
            continue;
        }
        if snap.signin_options.is_none()
            && [
                UIA_ButtonControlTypeId,
                UIA_HyperlinkControlTypeId,
                UIA_ListItemControlTypeId,
                UIA_TextControlTypeId,
            ]
            .contains(&ct)
            && labels.iter().any(|l| is_signin_options_label(l))
        {
            snap.signin_options = Some(el);
            continue;
        }
        if ct == UIA_ButtonControlTypeId
            && snap.dismiss_button.is_none()
            && labels.iter().any(|l| is_dismiss_button_label(l))
        {
            snap.dismiss_button = Some(el);
            continue;
        }
        if [
            UIA_ListItemControlTypeId,
            UIA_ButtonControlTypeId,
            UIA_RadioButtonControlTypeId,
            UIA_HyperlinkControlTypeId,
        ]
        .contains(&ct)
        {
            let kind = labels.iter().find_map(|l| classify_label(l));
            if kind == Some(wanted) && snap.target_tile.is_none() {
                snap.target_tile = Some(el);
            } else if kind == Some(other) && snap.other_tile.is_none() {
                snap.other_tile = Some(el);
            }
        }
    }

    if snap.active_edit.is_none() {
        snap.active_edit = fallback_edit;
    }
    snap
}

/// 激活一个 UIA 按钮/磁贴：
/// 优先 `Invoke`；对于 `ListItem`（Win11 `LogonUI` 中仅 `Select` 常只高亮而不切换凭据提供程序），
/// 额外点击其边界中心坐标确保真正触发切换。
fn activate_element(el: &IUIAutomationElement, click_fallback: bool) -> bool {
    let mut invoked = false;
    unsafe {
        if let Ok(unk) = el.GetCurrentPattern(UIA_InvokePatternId)
            && let Ok(inv) = unk.cast::<IUIAutomationInvokePattern>()
            && inv.Invoke().is_ok()
        {
            invoked = true;
        }
        if !invoked
            && let Ok(unk) = el.GetCurrentPattern(UIA_SelectionItemPatternId)
            && let Ok(sel) = unk.cast::<IUIAutomationSelectionItemPattern>()
            && sel.Select().is_ok()
        {
            // ListItem 的 Select 在 Win11 锁屏上可能只选中高亮不触发切换：同时补一次中心点击
            if let Some(r) = element_rect(el) {
                let _ = click_screen_point((r.left + r.right) / 2, (r.top + r.bottom) / 2);
            }
            return true;
        }
    }
    if invoked {
        return true;
    }
    if click_fallback
        && let Some(r) = element_rect(el)
    {
        return click_screen_point((r.left + r.right) / 2, (r.top + r.bottom) / 2);
    }
    false
}

/// 聚焦输入框：先调 UIA `SetFocus`，若仍未拿到键盘焦点则点击其中心并再确认。
fn focus_edit(el: &IUIAutomationElement) {
    let _ = unsafe { el.SetFocus() };
    let focused = unsafe {
        el.CurrentHasKeyboardFocus()
            .map(|b| b.as_bool())
            .unwrap_or(false)
    };
    if !focused
        && let Some(r) = element_rect(el)
    {
        let _ = click_screen_point((r.left + r.right) / 2, (r.top + r.bottom) / 2);
        thread::sleep(Duration::from_millis(80));
        let _ = unsafe { el.SetFocus() };
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CredentialPrep {
    /// 等待或切换期间会话已经解锁（例如 Windows Hello 人脸刚好识别通过）
    AlreadyUnlocked,
    /// 已确认目标文本输入框可见并已聚焦，可以安全注入凭据
    ReadyToType,
    /// UIA 正常工作，但多次重试后仍未见到匹配的文本输入框（例如卡在人脸识别或弹窗）：禁止盲输以防误锁
    NotReady,
    /// UIA COM 不可用（旧环境或策略限制），允许按旧路径直接注入
    UiaUnavailable,
}

fn edit_matches_policy(
    kind: Option<CredKind>,
    is_pwd: bool,
    wanted: CredKind,
    method: UnlockMethod,
    allow_fallback: bool,
) -> bool {
    match kind {
        Some(k) if k == wanted => true,
        Some(_) => method == UnlockMethod::Auto && allow_fallback,
        None => is_pwd && allow_fallback,
    }
}

/// 使用 UI Automation 轮询检查 `LogonUI` 状态，在卡住 Windows Hello 人脸/指纹或切错方式时，
/// 耐心展开「登录选项」并切换到目标 PIN/密码输入框并验证其出现后再允许输入；若始终无输入框则安全中止。
fn ensure_logon_credential_field(
    uia: &IUIAutomation,
    secret: &str,
    method: UnlockMethod,
) -> CredentialPrep {
    let wanted = infer_preferred_kind(secret, method);
    let started = Instant::now();
    let mut opened_options = false;
    let mut clicked_options_coords = false;
    let mut retried_curtain = 0u8;
    let mut dismiss_clicks = 0u8;
    let mut tile_clicks = 0u8;

    for pass in 0..UIA_MAX_PASSES {
        if !desktop::is_session_locked() {
            return CredentialPrep::AlreadyUnlocked;
        }
        if pass > 0 && started.elapsed() >= UIA_TOTAL_BUDGET {
            warn!(pass, elapsed_ms = started.elapsed().as_millis() as u64, "UIA credential prep reached time budget");
            break;
        }
        let _ = desktop::follow();

        // 0. 极速路径：若当前焦点已是匹配的目标输入框，跳过整棵树遍历直接允许输入
        if let Some(focused) = focused_matching_edit(uia, wanted, method) {
            debug!(pass, ?wanted, "fast-path: focused element already matches target credential edit");
            focus_edit(&focused);
            return CredentialPrep::ReadyToType;
        }

        let Some(root) = logon_scan_root(uia) else {
            return CredentialPrep::UiaUnavailable;
        };

        let snap = scan_logon_controls(uia, &root, wanted);
        let active_kind = snap.active_edit.as_ref().and_then(|(_, k, _)| *k);
        let active_pwd = snap.active_edit.as_ref().is_some_and(|(_, _, p)| *p);
        debug!(
            pass,
            ?method,
            ?wanted,
            has_edit = snap.active_edit.is_some(),
            ?active_kind,
            active_pwd,
            has_tile = snap.target_tile.is_some(),
            has_opts = snap.signin_options.is_some(),
            has_dismiss = snap.dismiss_button.is_some(),
            opened_options,
            "inspected LogonUI credential state"
        );

        // 1. 已经处于完全匹配的目标输入框：直接聚焦并允许输入
        if let Some((ref edit, Some(kind), _)) = snap.active_edit
            && kind == wanted
        {
            focus_edit(edit);
            return CredentialPrep::ReadyToType;
        }

        // 2. 优先查找已展开的目标凭据磁贴（或人脸界面下直达的「PIN / 使用 PIN」按钮）
        if let Some(ref target_tile) = snap.target_tile
            && tile_clicks < 3
        {
            info!(pass, ?wanted, "switching Windows lock-screen credential provider to target tile");
            tile_clicks += 1;
            let force_click = tile_clicks >= 2;
            if force_click {
                if let Some(r) = element_rect(target_tile) {
                    let _ = click_screen_point((r.left + r.right) / 2, (r.top + r.bottom) / 2);
                } else {
                    let _ = activate_element(target_tile, true);
                }
            } else {
                let _ = activate_element(target_tile, true);
            }
            if sleep_checking_unlocked(UIA_STEP_WAIT_MS) {
                return CredentialPrep::AlreadyUnlocked;
            }
            continue;
        }

        // 3. 若当前停留在错密/人脸超时等「确定 / OK / 重试」提示页（无输入框），先点掉回到输入框
        if snap.active_edit.is_none()
            && let Some(ref dismiss) = snap.dismiss_button
            && dismiss_clicks < 2
        {
            info!(pass, "dismissing LogonUI error/retry dialog button before unlocking");
            dismiss_clicks += 1;
            let _ = activate_element(dismiss, true);
            if sleep_checking_unlocked(UIA_STEP_WAIT_MS) {
                return CredentialPrep::AlreadyUnlocked;
            }
            continue;
        }

        // 4. 尚未展开「登录选项」：查找并点击它（解决 Windows Hello 人脸识别界面无输入框的问题）
        if (!opened_options || (!clicked_options_coords && pass >= 2))
            && let Some(ref opts) = snap.signin_options
        {
            if !opened_options {
                info!(pass, ?wanted, "opening Windows Sign-in options to escape Face/wrong provider");
                let _ = activate_element(opts, true);
                opened_options = true;
            } else {
                // 若第一次 Invoke 未展开磁贴，改用物理坐标再点一次（Win11 XAML Hyperlink/Text 兜底）
                info!(pass, ?wanted, "re-clicking Windows Sign-in options via screen coordinates");
                if let Some(r) = element_rect(opts) {
                    let _ = click_screen_point((r.left + r.right) / 2, (r.top + r.bottom) / 2);
                }
                clicked_options_coords = true;
            }
            if sleep_checking_unlocked(UIA_STEP_WAIT_MS) {
                return CredentialPrep::AlreadyUnlocked;
            }
            continue;
        }

        // 5. Auto 模式下若已展开登录选项仍找不到目标磁贴，允许回退到另一种文本凭据（PIN <-> 密码）
        if opened_options
            && method == UnlockMethod::Auto
            && snap.active_edit.is_none()
            && let Some(ref other_tile) = snap.other_tile
            && tile_clicks < 3
        {
            info!(pass, fallback = ?wanted.other(), "target tile absent in Auto mode; falling back to other text credential");
            tile_clicks += 1;
            let _ = activate_element(other_tile, true);
            if sleep_checking_unlocked(UIA_STEP_WAIT_MS) {
                return CredentialPrep::AlreadyUnlocked;
            }
            continue;
        }

        // 6. Auto 模式下存在无标签密码框且屏幕上无「登录选项」与目标磁贴：可安全接受
        if let Some((ref edit, None, true)) = snap.active_edit
            && method == UnlockMethod::Auto
            && snap.signin_options.is_none()
            && snap.target_tile.is_none()
        {
            focus_edit(edit);
            return CredentialPrep::ReadyToType;
        }

        // 7. 什么控件都没看到（锁屏幕布动画未退、刚从熄屏唤醒、或锁屏壁纸小组件挡住）：
        // 第 1 次补发 Escape（既能收幕布也能关闭错误弹窗且绝不输入字符），第 2 次补发 ControlLeft + 屏幕安全区轻点
        if snap.active_edit.is_none() && !opened_options && retried_curtain < 2 {
            retried_curtain += 1;
            if retried_curtain == 1 {
                debug!(pass, "LogonUI controls not visible yet; sending Escape to dismiss curtain/dialog");
                let _ = tap_key("Escape");
            } else {
                debug!(pass, "LogonUI still on curtain; re-nudging display and sending ControlLeft");
                power::nudge_display_on_current_thread(true);
                let _ = tap_key("ControlLeft");
            }
            if sleep_checking_unlocked(CURTAIN_WAIT_MS) {
                return CredentialPrep::AlreadyUnlocked;
            }
            continue;
        }

        if sleep_checking_unlocked(UIA_POLL_INTERVAL_MS) {
            return CredentialPrep::AlreadyUnlocked;
        }
    }

    // 最终验收：必须确认存在合规的文本输入框才允许输入，否则坚决中止绝不盲输（防止卡人脸时乱敲导致误锁）
    let _ = desktop::follow();
    if let Some(focused) = focused_matching_edit(uia, wanted, method) {
        focus_edit(&focused);
        return CredentialPrep::ReadyToType;
    }
    if let Some(root) = logon_scan_root(uia) {
        let snap = scan_logon_controls(uia, &root, wanted);
        if let Some((edit, kind, is_pwd)) = snap.active_edit
            && edit_matches_policy(kind, is_pwd, wanted, method, opened_options)
        {
            focus_edit(&edit);
            return CredentialPrep::ReadyToType;
        }
    }

    warn!(
        ?method,
        ?wanted,
        opened_options,
        elapsed_ms = started.elapsed().as_millis() as u64,
        "aborting auto-unlock before typing: target PIN/password input field never appeared (Windows Hello Face or dialog may be active)"
    );
    CredentialPrep::NotReady
}

/// 在独立 OS 线程上执行 Windows 锁屏解锁序列（带防账户锁定熔断器）。
pub(crate) fn run_windows_unlock(
    secret: UnlockSecret,
    submit: bool,
    method: UnlockMethod,
) -> UnlockOutcome {
    let raw = secret.0.as_str();
    if raw.is_empty() || raw.len() > MAX_SECRET_BYTES {
        return UnlockOutcome::Failed;
    }
    if !desktop::is_session_locked() {
        info!("skipping unlock: Windows session is not locked");
        reset_failures();
        return UnlockOutcome::Failed;
    }
    // 10 分钟内连续失败达到上限时直接熔断，防止继续向 Winlogon 注入错密把 Windows 账户打锁
    if let Err(wait) = UNLOCK_BREAKER
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .check(Instant::now())
    {
        let retry_after_secs = wait.as_secs().max(1);
        warn!(
            retry_after_secs,
            "skipping auto-unlock: anti-lockout cooldown active, manual unlock required"
        );
        return UnlockOutcome::RateLimited { retry_after_secs };
    }
    let Some(_guard) = UnlockGuard::acquire() else {
        info!("skipping unlock: another unlock attempt is already in progress");
        return UnlockOutcome::Failed;
    };

    power::wake_display();

    if !desktop::follow() {
        warn!(
            "unlock aborted: cannot attach to Winlogon desktop (is Airhand running as SYSTEM service?)"
        );
        return UnlockOutcome::Failed;
    }

    match perform_unlock_sequence(raw, submit, method) {
        AttemptOutcome::Unlocked => {
            reset_failures();
            return UnlockOutcome::Unlocked;
        }
        AttemptOutcome::AbortedBeforeTyping => {
            // 未向 Windows 输入任何凭据（例如仍停留在人脸识别界面），不计入防账户锁定失败次数
            return UnlockOutcome::Failed;
        }
        AttemptOutcome::FailedAfterTyping => {}
    }

    let tripped = UNLOCK_BREAKER
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .record_failure(Instant::now());
    if let Some(wait) = tripped {
        let retry_after_secs = wait.as_secs().max(1);
        warn!(
            retry_after_secs,
            "consecutive Windows unlock failures reached limit; pausing auto-unlock to prevent account lockout"
        );
        UnlockOutcome::RateLimited { retry_after_secs }
    } else {
        UnlockOutcome::Failed
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AttemptOutcome {
    Unlocked,
    AbortedBeforeTyping,
    FailedAfterTyping,
}

fn release_stuck_modifiers() {
    let mut batch = Vec::with_capacity(6);
    for code in [
        "ShiftLeft",
        "ShiftRight",
        "ControlLeft",
        "ControlRight",
        "AltLeft",
        "AltRight",
    ] {
        if let Some(inp) = key_input(code, false) {
            batch.push(inp);
        }
    }
    let _ = send_inputs(&batch);
}

fn perform_unlock_sequence(raw: &str, submit: bool, method: UnlockMethod) -> AttemptOutcome {
    // 0. 在当前已附着到 Winlogon 的线程上同步轻推一次显示器点亮，避免首次按键仅用于唤醒熄屏而被系统吞掉
    power::nudge_display_on_current_thread(true);
    if sleep_checking_unlocked(WAKE_SETTLE_MS) {
        return AttemptOutcome::Unlocked;
    }

    let _com = ComGuard::init();
    let uia: Option<IUIAutomation> = unsafe {
        CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)
            .or_else(|_| CoCreateInstance(&CUIAutomation, None, CLSCTX_ALL))
            .ok()
    };
    let wanted = infer_preferred_kind(raw, method);

    // 1. 若焦点尚未在目标输入框上，发左 Ctrl 安全收起锁屏幕布；已在输入框上则直接跳过 420ms 幕布等待！
    let already_focused = uia
        .as_ref()
        .and_then(|u| focused_matching_edit(u, wanted, method));
    if let Some(edit) = already_focused {
        debug!(?wanted, "unlock fast-path: credential input already focused, skipping curtain wait");
        focus_edit(&edit);
    } else {
        if !tap_key("ControlLeft") {
            warn!("unlock aborted: failed to dismiss lock curtain via SendInput");
            return AttemptOutcome::AbortedBeforeTyping;
        }
        if sleep_checking_unlocked(CURTAIN_WAIT_MS) {
            return AttemptOutcome::Unlocked;
        }

        // 2. 通过 UI Automation 极速识别并切换到 PIN / 密码输入框（处理人脸/指纹、错密确定弹窗或上次选错登录选项）
        let _ = desktop::follow();
        if let Some(ref u) = uia {
            match ensure_logon_credential_field(u, raw, method) {
                CredentialPrep::AlreadyUnlocked => return AttemptOutcome::Unlocked,
                CredentialPrep::NotReady => return AttemptOutcome::AbortedBeforeTyping,
                CredentialPrep::ReadyToType | CredentialPrep::UiaUnavailable => {}
            }
        }
    }

    // 3. 释放可能卡住的修饰键（高延迟丢包或 Win+L 后残留），清空输入框中可能残留的字符（Ctrl+A -> Backspace）
    let _ = desktop::follow();
    release_stuck_modifiers();
    let _ = send_chord("ControlLeft", "KeyA");
    thread::sleep(Duration::from_millis(25));
    let _ = tap_key("Backspace");
    thread::sleep(Duration::from_millis(50));

    // 4. 逐字符注入 PIN / 密码
    let caps = caps_lock_on();
    for ch in raw.chars() {
        if !desktop::is_session_locked() {
            return AttemptOutcome::Unlocked;
        }
        let ok = match char_to_key_action(ch, caps) {
            KeyAction::Scan { code, shift: false } => tap_key(code),
            KeyAction::Scan { code, shift: true } => send_chord("ShiftLeft", code),
            KeyAction::Unicode(c) => send_unicode_char(c),
        };
        if !ok {
            warn!("unlock aborted: SendInput returned 0 while typing credential");
            return AttemptOutcome::FailedAfterTyping;
        }
        thread::sleep(Duration::from_millis(CHAR_PACE_MS));
    }

    // 5. 先观察 Windows Hello PIN 是否已自动提交并解锁；若已解锁绝不再补按 Enter
    if wait_until_unlocked(AUTO_SUBMIT_POLL_STEPS) {
        return AttemptOutcome::Unlocked;
    }

    // 6. 检查输入框是否仍在屏幕上：若输入框已消失说明系统正在“欢迎”校验中，无需误补 Enter，直接等待解锁完成
    let still_showing_edit = uia
        .as_ref()
        .and_then(has_visible_edit_quick)
        .unwrap_or(true);
    if submit && still_showing_edit && desktop::is_session_locked() {
        let _ = desktop::follow();
        let _ = tap_key("Enter");
    }
    if wait_until_unlocked(POST_ENTER_POLL_STEPS) {
        return AttemptOutcome::Unlocked;
    }

    if !desktop::is_session_locked() {
        AttemptOutcome::Unlocked
    } else {
        AttemptOutcome::FailedAfterTyping
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_digits_letters_and_symbols() {
        assert_eq!(
            char_to_key_action('0', false),
            KeyAction::Scan {
                code: "Digit0",
                shift: false
            }
        );
        assert_eq!(
            char_to_key_action('7', true),
            KeyAction::Scan {
                code: "Digit7",
                shift: false
            }
        );
        assert_eq!(
            char_to_key_action('a', false),
            KeyAction::Scan {
                code: "KeyA",
                shift: false
            }
        );
        assert_eq!(
            char_to_key_action('A', false),
            KeyAction::Scan {
                code: "KeyA",
                shift: true
            }
        );
        // Caps Lock 开启时翻转 Shift，保证大小写准确
        assert_eq!(
            char_to_key_action('a', true),
            KeyAction::Scan {
                code: "KeyA",
                shift: true
            }
        );
        assert_eq!(
            char_to_key_action('A', true),
            KeyAction::Scan {
                code: "KeyA",
                shift: false
            }
        );
        // 符号与非 ASCII 走 Unicode，不受键盘布局影响
        assert_eq!(char_to_key_action('@', false), KeyAction::Unicode('@'));
        assert_eq!(char_to_key_action(' ', false), KeyAction::Unicode(' '));
        assert_eq!(char_to_key_action('中', false), KeyAction::Unicode('中'));
    }

    #[test]
    fn infers_and_classifies_logon_options() {
        assert_eq!(
            infer_preferred_kind("123456", UnlockMethod::Auto),
            CredKind::Pin
        );
        assert_eq!(
            infer_preferred_kind("Pass@123", UnlockMethod::Auto),
            CredKind::Password
        );
        // 显式指定优先于启发式（例如字母数字 PIN 或纯数字登录密码）
        assert_eq!(
            infer_preferred_kind("Abc123", UnlockMethod::Pin),
            CredKind::Pin
        );
        assert_eq!(
            infer_preferred_kind("123456", UnlockMethod::Password),
            CredKind::Password
        );

        assert_eq!(classify_label("PIN"), Some(CredKind::Pin));
        assert_eq!(classify_label("Windows Hello PIN"), Some(CredKind::Pin));
        assert_eq!(classify_label("输入 PIN"), Some(CredKind::Pin));
        assert_eq!(classify_label("密码"), Some(CredKind::Password));
        assert_eq!(classify_label("Password"), Some(CredKind::Password));
        assert_eq!(classify_label("登入密碼"), Some(CredKind::Password));

        // 绝不误选忘记链接、图片密码、生物识别或「登录选项」自身
        assert_eq!(classify_label("我忘记了我的 PIN"), None);
        assert_eq!(classify_label("I forgot my PIN"), None);
        assert_eq!(classify_label("图片密码"), None);
        assert_eq!(classify_label("Picture password"), None);
        assert_eq!(classify_label("Windows Hello 指纹"), None);
        assert_eq!(classify_label("登录选项"), None);
        assert_eq!(classify_label("spinning"), None);

        assert!(is_signin_options_label("登录选项"));
        assert!(is_signin_options_label("其他登录方式"));
        assert!(is_signin_options_label("Sign-in options"));
        assert!(is_signin_options_label("Other ways to sign in"));
        assert!(!is_signin_options_label("PIN"));

        assert!(is_dismiss_button_label("确定"));
        assert!(is_dismiss_button_label("OK"));
        assert!(is_dismiss_button_label("Try again"));
        assert!(is_dismiss_button_label("再试一次"));
        assert!(!is_dismiss_button_label("登录选项"));
        assert!(!is_dismiss_button_label("PIN"));

        // 严格防误输策略校验：显式选 PIN 时绝不往密码框盲输；无标签非密码框绝不盲输
        assert!(edit_matches_policy(Some(CredKind::Pin), true, CredKind::Pin, UnlockMethod::Pin, false));
        assert!(!edit_matches_policy(Some(CredKind::Password), true, CredKind::Pin, UnlockMethod::Pin, true));
        assert!(!edit_matches_policy(None, false, CredKind::Pin, UnlockMethod::Auto, true));
        assert!(edit_matches_policy(Some(CredKind::Password), true, CredKind::Pin, UnlockMethod::Auto, true));
        assert!(!edit_matches_policy(Some(CredKind::Password), true, CredKind::Pin, UnlockMethod::Auto, false));
    }

    #[test]
    fn rejects_empty_secret_without_touching_input() {
        assert_eq!(
            run_windows_unlock(UnlockSecret(String::new()), true, UnlockMethod::Auto),
            UnlockOutcome::Failed
        );
    }

    #[test]
    fn breaker_trips_after_two_failures_in_window_and_resets_on_success_or_expiry() {
        let mut b = UnlockBreaker::default();
        let t0 = Instant::now();
        assert!(b.check(t0).is_ok());
        // 第 1 次失败尚未熔断
        assert!(b.record_failure(t0).is_none());
        assert!(b.check(t0 + Duration::from_secs(10)).is_ok());
        // 10 分钟内第 2 次连续失败立即触发熔断（距第 1 次失败已过 30s，剩余约 570s）
        let wait = b
            .record_failure(t0 + Duration::from_secs(30))
            .expect("should trip breaker on 2nd failure");
        assert_eq!(wait.as_secs(), 570);
        assert!(b.check(t0 + Duration::from_secs(60)).is_err());
        // 超过 10 分钟窗口后自动恢复
        assert!(b.check(t0 + FAILURE_WINDOW + Duration::from_secs(1)).is_ok());
        // 成功解锁（或人工介入解锁）立刻清空失败计数
        assert!(b.record_failure(t0 + FAILURE_WINDOW + Duration::from_secs(2)).is_some());
        b.record_success();
        assert!(b.check(t0 + FAILURE_WINDOW + Duration::from_secs(3)).is_ok());
    }
}
