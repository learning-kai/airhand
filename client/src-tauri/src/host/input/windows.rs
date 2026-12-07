//! Windows `SendInput` 注入。
//!
//! 直接在会话专属高优先级注入线程（`airhand-inject`，`THREAD_PRIORITY_TIME_CRITICAL`）上同步执行 `SendInput`，
//! 省去二次跨线程投递与堆迁移开销；每 250 ms 复核一次输入桌面（UAC / 锁屏导致 `SendInput` 返回 0 时立即切桌面重试），
//! 并缓存虚拟屏幕坐标范围（每 2 秒或显示器几何变化时自动刷新），消除热路径 `GetSystemMetrics` 内核调用。

use std::collections::HashSet;
use std::time::{Duration, Instant};

use airhand_proto::session::{DisplayInfo, InputEvent, MouseButton};
use tracing::info;
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows::Win32::System::Shutdown::LockWorkStation;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBD_EVENT_FLAGS, KEYBDINPUT,
    KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE, KEYEVENTF_UNICODE,
    MOUSE_EVENT_FLAGS, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN,
    MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE,
    MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_VIRTUALDESK, MOUSEEVENTF_WHEEL,
    MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, MOUSEINPUT, SendInput, VIRTUAL_KEY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
};
use windows::core::{BOOL, s, w};

use super::keymap::{self, Key};

/// Windows `SendInput` 无法触发的系统级受保护组合键，必须走对应 Win32 API：
/// * `Win + L`：`SendInput` 注入的 Win+L 会被 Winlogon 忽略，需调用 `LockWorkStation()`；
/// * `Ctrl + Alt + Delete`：需通过 `sas.dll` 的 `SendSAS(FALSE)` 触发安全注意序列（服务模式下生效）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SystemShortcut {
    LockWorkstation,
    SecureAttention,
}

fn detect_system_shortcut(held: &HashSet<Key>, next: Key, down: bool) -> Option<SystemShortcut> {
    if !down {
        return None;
    }
    let meta_l = keymap::lookup("MetaLeft")?;
    let meta_r = keymap::lookup("MetaRight")?;
    let ctrl_l = keymap::lookup("ControlLeft")?;
    let ctrl_r = keymap::lookup("ControlRight")?;
    let alt_l = keymap::lookup("AltLeft")?;
    let alt_r = keymap::lookup("AltRight")?;
    let shift_l = keymap::lookup("ShiftLeft")?;
    let shift_r = keymap::lookup("ShiftRight")?;
    let key_l = keymap::lookup("KeyL")?;
    let key_del = keymap::lookup("Delete")?;

    let has_meta = held.contains(&meta_l) || held.contains(&meta_r);
    let has_ctrl = held.contains(&ctrl_l) || held.contains(&ctrl_r);
    let has_alt = held.contains(&alt_l) || held.contains(&alt_r);
    let has_shift = held.contains(&shift_l) || held.contains(&shift_r);

    if next == key_l && has_meta && !has_ctrl && !has_alt && !has_shift {
        return Some(SystemShortcut::LockWorkstation);
    }
    if next == key_del && has_ctrl && has_alt && !has_meta && !has_shift {
        return Some(SystemShortcut::SecureAttention);
    }
    None
}

/// 通过 Win32 `LockWorkStation()` 锁屏（替代被系统忽略的 `SendInput(Win+L)`）。
fn trigger_lock_workstation() {
    std::thread::Builder::new()
        .name("airhand-lock-hotkey".into())
        .spawn(|| {
            crate::host::desktop::follow();
            if let Err(e) = unsafe { LockWorkStation() } {
                info!("Win+L LockWorkStation failed: {e}");
            }
        })
        .ok();
}

/// 动态调用 `sas.dll!SendSAS(FALSE)` 触发 Ctrl+Alt+Del（仅系统服务/有权限上下文生效；无 `sas.dll` 时返回 false）。
fn trigger_send_sas() -> bool {
    type FnSendSas = unsafe extern "system" fn(BOOL);
    unsafe {
        let Ok(lib) = LoadLibraryExW(w!("sas.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) else {
            return false;
        };
        let Some(proc) = GetProcAddress(lib, s!("SendSAS")) else {
            return false;
        };
        let send_sas: FnSendSas = std::mem::transmute(proc);
        send_sas(BOOL(0));
        true
    }
}

/// 注入的每个事件都带着的记号（`dwExtraInfo`）：防窥模式挡住本机键盘鼠标时，只放过带着它的注入输入
/// （见 `host::virtual_display` 的 `block`）。别的程序也能注入输入（屏幕键盘、按键精灵），只看"是不是注入的"不够
pub(crate) const INJECTED: usize = 0x4169_7248; // "AirH"

const FOLLOW_EVERY: Duration = Duration::from_millis(250);
/// 键盘或鼠标按键注入使用更短的桌面复核间隔：锁屏/解锁/UAC 切换瞬间 SendInput 仍可能返回 >0 但落入旧桌面
const FOLLOW_EVERY_INTERACTIVE: Duration = Duration::from_millis(40);
const METRICS_TTL: Duration = Duration::from_secs(2);

pub struct WinInjector {
    keys: HashSet<Key>,
    buttons: HashSet<MouseButton>,
    batch: Vec<INPUT>,
    last_follow: Instant,
    vscreen: Option<(Instant, (i32, i32, u32, u32), (i32, i32, i32, i32))>,
    last_abs: Option<(i32, i32)>,
}

impl Default for WinInjector {
    fn default() -> Self {
        Self {
            keys: HashSet::new(),
            buttons: HashSet::new(),
            batch: Vec::with_capacity(16),
            last_follow: Instant::now()
                .checked_sub(Duration::from_secs(1))
                .unwrap_or_else(Instant::now),
            vscreen: None,
            last_abs: None,
        }
    }
}

fn mouse(flags: MOUSE_EVENT_FLAGS, dx: i32, dy: i32, data: u32) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                mouseData: data,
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

fn key_input(k: Key, down: bool) -> INPUT {
    let up = if down {
        KEYBD_EVENT_FLAGS(0)
    } else {
        KEYEVENTF_KEYUP
    };
    match k {
        Key::Scan(sc, ext) => {
            let ext = if ext {
                KEYEVENTF_EXTENDEDKEY
            } else {
                KEYBD_EVENT_FLAGS(0)
            };
            keybd(0, sc, KEYEVENTF_SCANCODE | ext | up)
        }
        Key::Vk(vk) => keybd(vk, 0, up),
    }
}

/// 注入单次 `Ctrl+V`（用于场景二可选自动粘贴；Windows 服务模式下由 `--agent` 在 SYSTEM 上下文统一注入，覆盖普通与管理员窗口）。
pub fn inject_paste() {
    crate::host::desktop::follow();
    let inputs = [
        keybd(0x11, 0, KEYBD_EVENT_FLAGS(0)), // VK_CONTROL down
        keybd(0x56, 0, KEYBD_EVENT_FLAGS(0)), // 'V' down
        keybd(0x56, 0, KEYEVENTF_KEYUP),      // 'V' up
        keybd(0x11, 0, KEYEVENTF_KEYUP),      // VK_CONTROL up
    ];
    unsafe {
        let _ = SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
    }
}

fn button_flags(b: MouseButton, down: bool) -> (MOUSE_EVENT_FLAGS, u32) {
    match (b, down) {
        (MouseButton::Left, true) => (MOUSEEVENTF_LEFTDOWN, 0),
        (MouseButton::Left, false) => (MOUSEEVENTF_LEFTUP, 0),
        (MouseButton::Right, true) => (MOUSEEVENTF_RIGHTDOWN, 0),
        (MouseButton::Right, false) => (MOUSEEVENTF_RIGHTUP, 0),
        (MouseButton::Middle, true) => (MOUSEEVENTF_MIDDLEDOWN, 0),
        (MouseButton::Middle, false) => (MOUSEEVENTF_MIDDLEUP, 0),
        (MouseButton::Back, true) => (MOUSEEVENTF_XDOWN, 1),
        (MouseButton::Back, false) => (MOUSEEVENTF_XUP, 1),
        (MouseButton::Forward, true) => (MOUSEEVENTF_XDOWN, 2),
        (MouseButton::Forward, false) => (MOUSEEVENTF_XUP, 2),
        // 不会用到：不认识的按钮不注入（见 handle）
        (MouseButton::Unknown(_), _) => (MOUSE_EVENT_FLAGS(0), 0),
    }
}

impl WinInjector {
    fn virtual_screen(&mut self, d: &DisplayInfo) -> (i32, i32, i32, i32) {
        let geom = (d.x, d.y, d.width, d.height);
        if let Some((at, prev_geom, metrics)) = self.vscreen
            && prev_geom == geom
            && at.elapsed() < METRICS_TTL
        {
            return metrics;
        }
        let metrics = crate::host::dpi_aware(|| unsafe {
            (
                GetSystemMetrics(SM_XVIRTUALSCREEN),
                GetSystemMetrics(SM_YVIRTUALSCREEN),
                GetSystemMetrics(SM_CXVIRTUALSCREEN).max(2),
                GetSystemMetrics(SM_CYVIRTUALSCREEN).max(2),
            )
        });
        self.vscreen = Some((Instant::now(), geom, metrics));
        metrics
    }

    /// 把显示器内的归一化坐标换算为 SendInput 使用的虚拟桌面绝对坐标（0..=65535）。
    fn to_absolute(&mut self, d: &DisplayInfo, x: f32, y: f32) -> (i32, i32) {
        let (vx, vy, vw, vh) = self.virtual_screen(d);
        let px = d.x as f64 + x.clamp(0.0, 1.0) as f64 * (d.width.max(1) - 1) as f64;
        let py = d.y as f64 + y.clamp(0.0, 1.0) as f64 * (d.height.max(1) - 1) as f64;
        let nx = ((px - vx as f64) * 65535.0 / (vw - 1) as f64).round() as i32;
        let ny = ((py - vy as f64) * 65535.0 / (vh - 1) as f64).round() as i32;
        (nx.clamp(0, 65535), ny.clamp(0, 65535))
    }

    pub fn handle(&mut self, events: &[InputEvent], display: &DisplayInfo) {
        self.batch.clear();
        for ev in events {
            match ev {
                InputEvent::MouseMove { x, y, .. } => {
                    let (nx, ny) = self.to_absolute(display, *x, *y);
                    self.last_abs = Some((nx, ny));
                    self.batch.push(mouse(
                        MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                        nx,
                        ny,
                        0,
                    ));
                }
                // 相对移动：和真鼠标一样注入（游戏读原始输入或者光标的位移都对得上），
                // 光标的移动按系统的指针速度 / 加速设置走
                InputEvent::MouseDelta { dx, dy } => {
                    self.last_abs = None;
                    self.batch.push(mouse(MOUSEEVENTF_MOVE, *dx, *dy, 0));
                }
                InputEvent::MouseButton { button, down } => {
                    // 不认识的按钮（对方版本新增的）HostStreams 已经滤掉了，这里再防一手
                    if !button.is_known() {
                        continue;
                    }
                    if *down {
                        self.buttons.insert(*button);
                    } else {
                        self.buttons.remove(button);
                    }
                    let (f, data) = button_flags(*button, *down);
                    // WebView2 / DirectComposition 无边框窗口在单纯 (0,0) 按键注入时若前序绝对移动被合并或同帧命中测试尚未同步，
                    // 可能把点击落到旧窗口或穿透；附带最近一次绝对虚拟桌面坐标可确保命中测试 100% 锁定当前指针位置。
                    if let Some((nx, ny)) = self.last_abs {
                        self.batch.push(mouse(
                            f | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                            nx,
                            ny,
                            data,
                        ));
                    } else {
                        self.batch.push(mouse(f, 0, 0, data));
                    }
                }
                InputEvent::Wheel { dx, dy } => {
                    if *dy != 0 {
                        self.batch
                            .push(mouse(MOUSEEVENTF_WHEEL, 0, 0, *dy as i32 as u32));
                    }
                    if *dx != 0 {
                        self.batch
                            .push(mouse(MOUSEEVENTF_HWHEEL, 0, 0, *dx as i32 as u32));
                    }
                }
                InputEvent::Key { code, down } => {
                    let Some(k) = keymap::lookup(code) else {
                        continue;
                    };
                    if let Some(shortcut) = detect_system_shortcut(&self.keys, k, *down) {
                        match shortcut {
                            SystemShortcut::LockWorkstation => {
                                // 先松开已按下的修饰键（尤其是 Win 键）并立即冲刷，避免锁屏后卡键
                                self.push_release_all();
                                self.flush();
                                trigger_lock_workstation();
                                continue;
                            }
                            SystemShortcut::SecureAttention => {
                                self.push_release_all();
                                self.flush();
                                if trigger_send_sas() {
                                    continue;
                                }
                            }
                        }
                    }
                    if *down {
                        self.keys.insert(k);
                    } else if !self.keys.remove(&k) {
                        // 没按下过的键不发送抬起，避免干扰本地用户
                        continue;
                    }
                    self.batch.push(key_input(k, *down));
                }
                InputEvent::Text { text } => {
                    for unit in text.encode_utf16() {
                        self.batch.push(keybd(0, unit, KEYEVENTF_UNICODE));
                        self.batch
                            .push(keybd(0, unit, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP));
                    }
                }
                InputEvent::ReleaseAll => self.push_release_all(),
                // 桌面被控端不声明触摸和系统操作（HostHello），控制端不会发
                InputEvent::Touch { .. } | InputEvent::System { .. } => {}
            }
        }
        self.flush();
    }

    fn push_release_all(&mut self) {
        for k in std::mem::take(&mut self.keys) {
            self.batch.push(key_input(k, false));
        }
        for b in std::mem::take(&mut self.buttons) {
            let (f, data) = button_flags(b, false);
            self.batch.push(mouse(f, 0, 0, data));
        }
    }

    pub fn release_all(&mut self) {
        self.batch.clear();
        self.push_release_all();
        self.flush();
    }

    fn flush(&mut self) {
        if self.batch.is_empty() {
            return;
        }
        let interactive = self.batch.iter().any(|inp| {
            inp.r#type == INPUT_KEYBOARD
                || (inp.r#type == INPUT_MOUSE
                    && unsafe { inp.Anonymous.mi.dwFlags }
                        != (MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK)
                    && unsafe { inp.Anonymous.mi.dwFlags } != MOUSEEVENTF_MOVE)
        });
        let follow_interval = if interactive {
            FOLLOW_EVERY_INTERACTIVE
        } else {
            FOLLOW_EVERY
        };
        if self.last_follow.elapsed() >= follow_interval {
            crate::host::desktop::follow();
            self.last_follow = Instant::now();
        }
        let sent = crate::host::dpi_aware(|| unsafe {
            SendInput(&self.batch, std::mem::size_of::<INPUT>() as i32)
        });
        if (sent as usize) < self.batch.len() {
            crate::host::desktop::follow();
            self.last_follow = Instant::now();
            let done = sent as usize;
            let rest = &self.batch[done..];
            crate::host::dpi_aware(|| unsafe {
                SendInput(rest, std::mem::size_of::<INPUT>() as i32);
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(names: &[&str]) -> HashSet<Key> {
        names
            .iter()
            .map(|n| keymap::lookup(n).expect("known key"))
            .collect()
    }

    #[test]
    fn detects_win_l_and_ctrl_alt_del_only_when_exact_modifiers_held() {
        let key_l = keymap::lookup("KeyL").unwrap();
        let key_del = keymap::lookup("Delete").unwrap();

        assert_eq!(
            detect_system_shortcut(&set(&["MetaLeft"]), key_l, true),
            Some(SystemShortcut::LockWorkstation)
        );
        assert_eq!(
            detect_system_shortcut(&set(&["MetaRight"]), key_l, true),
            Some(SystemShortcut::LockWorkstation)
        );
        // 松开时不触发
        assert_eq!(
            detect_system_shortcut(&set(&["MetaLeft"]), key_l, false),
            None
        );
        // 带有额外修饰键（如 Ctrl+Win+L）时不误拦截
        assert_eq!(
            detect_system_shortcut(&set(&["ControlLeft", "MetaLeft"]), key_l, true),
            None
        );
        // Ctrl+Alt+Del 识别
        assert_eq!(
            detect_system_shortcut(&set(&["ControlLeft", "AltLeft"]), key_del, true),
            Some(SystemShortcut::SecureAttention)
        );
        assert_eq!(
            detect_system_shortcut(&set(&["ControlRight", "AltRight"]), key_del, true),
            Some(SystemShortcut::SecureAttention)
        );
        assert_eq!(
            detect_system_shortcut(&set(&["ControlLeft", "ShiftLeft"]), key_del, true),
            None
        );
    }
}
