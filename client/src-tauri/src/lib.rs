//! Airhand 客户端：同一个二进制既是被控端也是控制端。
//!
//! * 启动后默认是**被控端**：只有托盘图标，没有任何窗口；
//! * 托盘菜单可切换为**控制端**：打开现代化控制台，可同时控制多台电脑。控制台打开期间桌面被控服务照常运行；
//! * Windows 需要安装：为所有用户安装时被控端作为系统服务运行（见 `winsvc`），托盘只负责显示和操作；
//!   仅为当前用户安装时（见 `winsvc::user`）没有系统服务，和调试构建直接运行时一样，被控端在本进程里运行。
//!   macOS / Linux 的被控端一直在本进程里运行；
//! * macOS 的登录时自动启动是系统的登录项（见 [`login_item`]），第一次从"应用程序"文件夹运行时默认打开；
//! * 配置和数据只有一个 `config.toml`（见 [`config`]）：服务器设置、本机的控制码、控制台的"我的设备"
//!   （见 [`devices`]）。Windows 在安装目录，macOS 在 `~/Library/Application Support/app.airhand.client/`，
//!   Linux 在 `~/.config/airhand/`；被删掉了会自动重新生成。其余运行时产生的文件退出时删除（见 [`ephemeral`]）；
//! * 界面支持中文 / 英文，默认跟随系统语言，选过的记在 `config.toml` 里（见 [`i18n`]）；
//! * macOS 可以在远程控制时暂停 AWDL（隔空投送等用的 Wi-Fi 直连），走 Wi-Fi 时不再周期性地卡顿（见 `awdl`）；
//! * 自动检查更新（GitHub Releases，正式版 / 预发布版两个通道），托盘菜单、控制台里一键更新（见 [`update`]）。

// 最先声明：其它模块都要用到 `tr!`
#[macro_use]
mod i18n;
#[cfg(target_os = "macos")]
mod awdl;
#[cfg(not(target_os = "ios"))]
mod clipboard;
#[cfg(not(target_os = "ios"))]
mod clipfiles;
mod config;
mod console;
#[cfg(any(windows, target_os = "macos", target_os = "ios"))]
mod unlock_vault;
mod devices;
mod drop_sink;
#[cfg(not(target_os = "ios"))]
#[cfg(test)]
mod e2e;
#[cfg(not(target_os = "ios"))]
mod ephemeral;
#[cfg(not(target_os = "ios"))]
mod fullscreen;
#[cfg(not(target_os = "ios"))]
pub mod host;
#[cfg(target_os = "macos")]
mod login_item;
#[cfg(not(target_os = "ios"))]
mod pointer;
#[cfg(not(target_os = "ios"))]
mod popout;
mod scandrop;
#[cfg(not(target_os = "ios"))]
mod single_instance;
mod ssh;
pub mod status;
mod sysinfo;
#[cfg(not(target_os = "ios"))]
mod tray;
#[cfg(target_os = "macos")]
mod uninstall;
mod account;
#[cfg(not(target_os = "ios"))]
mod update;
mod webdav;
#[cfg(not(target_os = "ios"))]
mod window_size;
#[cfg(windows)]
mod winsvc;

#[cfg(not(target_os = "ios"))]
use std::path::PathBuf;
use std::sync::Mutex;
#[cfg(not(target_os = "ios"))]
use std::sync::atomic::AtomicBool;
use std::sync::atomic::{AtomicU64, Ordering};
#[cfg(not(target_os = "ios"))]
use std::time::Duration;

use airhand_link::secure::Identity;
use airhand_link::{Problem, ServerState};
use serde::Serialize;
#[cfg(not(target_os = "ios"))]
use tauri::webview::{PermissionKind, PermissionResponse};
#[cfg(windows)]
use tauri::Listener;
use tauri::{AppHandle, Emitter, Manager};
#[cfg(not(target_os = "ios"))]
use tauri::{RunEvent, WebviewUrl, WebviewWindowBuilder, WindowEvent};
use tracing::{info, warn};

#[cfg(not(target_os = "ios"))]
use host::{HostCmd, HostCode, HostService};
use i18n::Lang;
use status::{Mode, StatusHub};
#[cfg(not(target_os = "ios"))]
use status::HostStatus;

#[cfg(target_os = "ios")]
mod ios;
#[cfg(target_os = "ios")]
pub use ios::run;
#[cfg(target_os = "ios")]
use ios::{activate_authenticated_services, current_host_code_str, deactivate_authenticated_services};
mod update_channel;

const CONSOLE: &str = "main";

/// Keep account transitions, device persistence, and sync result application in one identity scope.
static ACCOUNT_SYNC_GATE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
static ACCOUNT_VERIFY_NOW: tokio::sync::Notify = tokio::sync::Notify::const_new();
static LANGUAGE_SAVE_GATE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
static LANGUAGE_PREFERENCE_REVISION: AtomicU64 = AtomicU64::new(0);
static LANGUAGE_EVENT_REVISION: AtomicU64 = AtomicU64::new(0);

#[cfg(not(target_os = "ios"))]
/// 正在退出（或卸载）：关掉控制台时不再切回被控端（见 [`on_console_destroyed`]）
static EXITING: AtomicBool = AtomicBool::new(false);

pub struct AppState {
    hub: StatusHub,
    services: Mutex<Services>,
    /// 本机的控制码：本进程里的被控端停下再启动（macOS / Linux 打开、关掉控制台）时接着用它
    #[cfg(not(target_os = "ios"))]
    host_code: HostCode,
    #[cfg(not(target_os = "ios"))]
    console_opening: AtomicBool,
    #[cfg(not(target_os = "ios"))]
    console_size: std::sync::OnceLock<Mutex<window_size::WindowSize>>,
    #[cfg(not(target_os = "ios"))]
    webview_dirs: Mutex<Vec<PathBuf>>,
    /// Windows 安装版：被控端在系统服务里运行（托盘只负责显示和操作），切换模式不影响它
    #[cfg_attr(not(windows), allow(dead_code))]
    #[cfg(not(target_os = "ios"))]
    service_mode: bool,
    /// 控制台连过来的 WebSocket 地址（第一次要的时候开始监听，见 [`console`]）
    console: tokio::sync::OnceCell<String>,
    /// 自动更新（启动时开始；这个构建没有更新源时没有，见 [`update`]）
    #[cfg(not(target_os = "ios"))]
    updater: std::sync::OnceLock<update::Updater>,
    /// 中转服务器配置代数：每次在控制台里保存新服务器时加 1，触发控制台 WebSocket 热重连
    server_gen: tokio::sync::watch::Sender<u64>,
    /// 从托盘菜单点击"中转服务器设置…"打开控制台时自动展开服务器面板
    #[cfg(not(target_os = "ios"))]
    open_server_panel: AtomicBool,
    /// 从托盘菜单点击"本机配对二维码…"打开控制台时自动弹出本机配对二维码
    #[cfg(not(target_os = "ios"))]
    open_host_qr: AtomicBool,
    /// 单实例锁：退出开始时立即释放，避免清理临时目录期间阻塞升级后刚拉起的新实例
    #[cfg(windows)]
    single_instance: Mutex<Option<single_instance::Guard>>,
}

#[derive(Default)]
struct Services {
    #[cfg(not(target_os = "ios"))]
    host: Option<Hosting>,
    /// 控制端模式：控制台的身份（端到端加密）。控制端服务每个控制台连接一个，在 [`console`] 里
    controller: Option<Identity>,
}

#[cfg(not(target_os = "ios"))]
/// 被控端在哪里运行
enum Hosting {
    /// 本进程里
    InProcess(HostService),
    /// Windows 安装版：系统服务里，托盘经命名管道和它通信
    #[cfg(windows)]
    Service(winsvc::ipc::AgentLink),
}

#[cfg(not(target_os = "ios"))]
/// 托盘菜单里对配对的操作
#[derive(Debug, Clone, Copy)]
enum PairingCmd {
    /// 换一个配对码（暂停了的配对随之恢复）
    NewCode,
    /// 忘掉所有配对过的控制端
    Forget,
}

#[cfg(not(target_os = "ios"))]
impl Hosting {
    fn send(&self, cmd: HostCmd) {
        match self {
            Hosting::InProcess(h) => h.send(cmd),
            #[cfg(windows)]
            Hosting::Service(link) => link.send(match cmd {
                HostCmd::KickAll => winsvc::ipc::ToAgent::KickAll,
                HostCmd::NewCode | HostCmd::GuestDisconnected => winsvc::ipc::ToAgent::NewCode,
            }),
        }
    }

    /// 托盘菜单里切换"结束远程后锁屏"（见 `host::ending`）。`hub`：本进程里的被控端用的状态（就是托盘的）
    fn decide_pairing(&self, id: u64, approved: bool) {
        match self {
            Hosting::InProcess(host) => host.gate().decide_pairing(id, approved),
            #[cfg(windows)]
            Hosting::Service(link) => link.send(if approved {
                winsvc::ipc::ToAgent::ApprovePairing { id }
            } else {
                winsvc::ipc::ToAgent::RejectPairing { id }
            }),
        }
    }

    fn set_lock_on_end(&self, hub: &StatusHub, on: bool) {
        match self {
            Hosting::InProcess(_) => {
                let hub = hub.clone();
                // 要写配置文件，不在主线程上做
                std::thread::spawn(move || host::set_lock_on_end(&hub, on));
            }
            #[cfg(windows)]
            Hosting::Service(link) => link.send(winsvc::ipc::ToAgent::SetLockOnEnd { on }),
        }
    }

    /// 菜单里切换"不自动睡眠"（macOS，见 `host::power`）。`hub`：本进程里的被控端用的状态（就是托盘的）
    fn set_prevent_sleep(&self, hub: &StatusHub, on: bool) {
        match self {
            Hosting::InProcess(_) => {
                let hub = hub.clone();
                // 要写配置文件，不在主线程上做
                std::thread::spawn(move || host::set_prevent_sleep(&hub, on));
            }
            // 服务里的被控端没有这一项（`HostStatus::prevent_sleep` 是 `None`，菜单里不显示）
            #[cfg(windows)]
            Hosting::Service(_) => {}
        }
    }

    fn pairing(&self, cmd: PairingCmd) {
        match self {
            Hosting::InProcess(h) => {
                let gate = h.gate().clone();
                // 要写配置文件，不在主线程上做
                std::thread::spawn(move || match cmd {
                    PairingCmd::NewCode => gate.new_pairing_code(),
                    PairingCmd::Forget => gate.forget_paired(),
                });
            }
            #[cfg(windows)]
            Hosting::Service(link) => link.send(match cmd {
                PairingCmd::NewCode => winsvc::ipc::ToAgent::NewPairingCode,
                PairingCmd::Forget => winsvc::ipc::ToAgent::ForgetPaired,
            }),
        }
    }

    fn push_files(&self, paths: Vec<PathBuf>) -> bool {
        if paths.is_empty() {
            return false;
        }
        match self {
            Hosting::InProcess(_) => host::push_files(paths),
            #[cfg(windows)]
            Hosting::Service(link) => {
                link.send(winsvc::ipc::ToAgent::PushDropFiles { paths });
                true
            }
        }
    }

    fn push_text(&self, text: String) -> bool {
        if text.is_empty() {
            return false;
        }
        match self {
            Hosting::InProcess(_) => host::push_text(text),
            #[cfg(windows)]
            Hosting::Service(link) => {
                link.send(winsvc::ipc::ToAgent::PushDropText { text });
                true
            }
        }
    }
}

// ───────────────────────────── 模式切换 ─────────────────────────────

#[cfg(not(target_os = "ios"))]
/// 切换控制台身份。被控服务独立运行，开关控制台不会中断传入会话。
fn switch_services(app: &AppHandle, mode: Mode) {
    let state = app.state::<AppState>();
    if !account::is_authenticated_local() {
        let mut sv = state.services.lock().unwrap();
        sv.controller = None;
        sv.host = None;
        state.hub.send_modify(|s| {
            s.mode = mode;
            s.controller = ServerState::Connecting;
            s.host = HostStatus::default();
        });
        return;
    }
    let current = state.hub.borrow().mode;
    if current != mode {
        info!(?mode, "switching mode");
        // Switching the console must not disconnect a peer already controlling this host.
        let mut sv = state.services.lock().unwrap();
        sv.controller = None;
        state.hub.send_modify(|s| {
            s.mode = mode;
            s.controller = ServerState::Connecting;
        });
        match mode {
            Mode::Host => {}
            Mode::Controller => {
                // 控制台的身份（端到端加密）：第一次用时生成，记进 config.toml。
                // 控制端服务在控制台连上来时启动（见 console）
                let (identity, new_key) = config::controller_identity();
                if let Some(key) = new_key {
                    save_controller_key(&sv, key);
                }
                sv.controller = Some(identity);
            }
        }
    }
}

/// 记下控制台新生成的身份。Windows 安装版：配置文件由服务里的被控端维护，经命名管道交给它写
#[cfg_attr(not(windows), allow(unused_variables))]
fn save_controller_key(sv: &Services, key: String) {
    #[cfg(windows)]
    if let Some(Hosting::Service(link)) = &sv.host {
        link.send(winsvc::ipc::ToAgent::SaveControllerKey { key });
        return;
    }
    std::thread::spawn(move || {
        if let Err(e) = config::save_controller_key(&key) {
            warn!("can't save the console's identity: {e:#}");
        }
    });
}

#[cfg(not(target_os = "ios"))]
fn set_mode(app: &AppHandle, mode: Mode) {
    switch_services(app, mode);
    match mode {
        Mode::Controller => open_console(app),
        Mode::Host => {
            if let Some(w) = app.get_webview_window(CONSOLE) {
                let _ = w.destroy();
            }
        }
    }
}

/// macOS：是否在程序坞里显示图标（也决定能不能用 Command+Tab 切换到控制台）。
/// 只有托盘图标时是"辅助程序"，打开控制台时变成普通程序。
#[cfg(target_os = "macos")]
fn show_in_dock(app: &AppHandle, visible: bool) {
    let policy = if visible {
        tauri::ActivationPolicy::Regular
    } else {
        tauri::ActivationPolicy::Accessory
    };
    let _ = app.set_activation_policy(policy);
}

#[cfg(not(target_os = "ios"))]
/// 控制台按登录用户保存的文件。Windows 为所有用户安装时，config.toml 由服务维护，且所有账户共用。
fn user_file(_app: &AppHandle, name: &str) -> Result<PathBuf, Problem> {
    #[cfg(windows)]
    {
        let dir = _app.path().app_local_data_dir().map_err(Problem::failed)?;
        Ok(dir.join(name))
    }
    #[cfg(not(windows))]
    config::path()
        .map(|p| p.with_file_name(name))
        .ok_or_else(|| Problem::failed("no configuration directory"))
}

#[cfg(not(target_os = "ios"))]
fn open_console(app: &AppHandle) {
    #[cfg(target_os = "macos")]
    {
        show_in_dock(app, true);
        let _ = app.show();
    }
    // 托盘双击可能请求打开两次。正在建窗或等首帧时，既不能再建一个，也不能提前显示空窗口。
    let opening = &app.state::<AppState>().console_opening;
    if opening.swap(true, Ordering::AcqRel) {
        return;
    }
    if let Some(w) = app.get_webview_window(CONSOLE) {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
        opening.store(false, Ordering::Release);
        return;
    }
    let app = app.clone();
    // Windows 上在主线程同步创建 WebView2 可能死锁，放到异步任务中创建
    tauri::async_runtime::spawn(async move {
        let handle = app.clone();
        let size = window_size::initial(&app);
        let min = window_size::MIN.cast::<f64>();
        let builder =
            WebviewWindowBuilder::new(&app, CONSOLE, WebviewUrl::App("index.html".into()))
                // 把对方的一个显示器放到单独的窗口里（见 popout）
                .on_new_window(move |url, features| popout::on_new_window(&handle, url, features));
        // WebView2 / WebKitGTK 需要一个数据目录（放在临时目录里，用完删除，见 ephemeral）；
        // macOS 的 WKWebView 没有这个概念，隐私模式下不保存网页数据（WebKit 自己在系统临时目录里建的目录见 ephemeral）
        #[cfg(not(target_os = "macos"))]
        let builder = {
            let dir = ephemeral::new_dir();
            app.state::<AppState>()
                .webview_dirs
                .lock()
                .unwrap()
                .push(dir.clone());
            builder.data_directory(dir)
        };
        let builder = builder
            .title(console_title())
            // 首屏就用当前语言与主题（之后的切换通过 lang-changed / theme-changed 事件跨窗口同步）
            .initialization_script(format!(
                "window.__AIRHAND_LANG__ = {:?}; window.__AIRHAND_THEME__ = {:?};",
                i18n::current().code(),
                current_theme_mode()
            ))
            .inner_size(size.width, size.height)
            .min_inner_size(min.width, min.height)
            .prevent_overflow()
            .center()
            .incognito(true)
            .theme(tauri_window_theme(&current_theme_mode()));
        // 无边框：标题栏就是控制台顶部的标签栏（拖动、双击最大化、窗口按钮都由界面处理）。
        // macOS 保留系统的红绿灯按钮，叠在标签栏左侧（垂直居中于 40px 高的标签栏）
        #[cfg(target_os = "macos")]
        let builder = builder
            .title_bar_style(tauri::TitleBarStyle::Overlay)
            .hidden_title(true)
            .traffic_light_position(tauri::LogicalPosition::new(16.0, 22.0));
        #[cfg(windows)]
        let builder = {
            let builder = builder.additional_browser_args("--no-proxy-server");
            if let Some(icon) = app.default_window_icon() {
                builder.icon(icon.clone()).expect("valid bundled Windows application icon")
            } else {
                builder
            }
        };
        #[cfg(not(target_os = "macos"))]
        let builder = builder.decorations(false);
        // WebView2 的导航完成、React 挂载都可能早于实际绘制。先监听再建窗，避免漏掉首帧出现白/空窗。
        #[cfg(windows)]
        let (builder, painted, listener) = {
            let (tx, rx) = tokio::sync::oneshot::channel();
            let id = app.once("console-painted", move |_| {
                let _ = tx.send(());
            });
            (builder.visible(false), rx, id)
        };
        let built = builder.build();
        #[cfg(windows)]
        {
            if built.is_ok() {
                let _ = tokio::time::timeout(Duration::from_secs(2), painted).await;
            }
            app.unlisten(listener);
        }
        match built {
            Ok(w) => {
                #[cfg(windows)]
                let _ = w.show();
                let _ = w.set_focus();
            }
            Err(e) => warn!("can't open the console: {e}"),
        }
        app.state::<AppState>()
            .console_opening
            .store(false, Ordering::Release);
    });
}

#[cfg(not(target_os = "ios"))]
fn console_title() -> String {
    tr!("AirHand控制台", "AirHand Console")
}

/// 切换界面语言（托盘菜单或控制台），记进配置文件：选过一次之后不再跟随系统语言。
fn set_lang(app: &AppHandle, lang: Lang) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        if let Err(error) = set_user_lang(&app, lang).await {
            warn!("can't save the UI language: {error}");
        }
    });
}

async fn set_user_lang(app: &AppHandle, lang: Lang) -> Result<LanguageChange, Problem> {
    let _save_guard = LANGUAGE_SAVE_GATE.lock().await;
    let state = app.state::<AppState>();
    LANGUAGE_PREFERENCE_REVISION.fetch_add(1, Ordering::AcqRel);
    let change = set_lang_state(app, &state, lang);
    save_language_async(&state, lang).await?;
    Ok(change)
}

async fn set_synced_lang(
    app: &AppHandle,
    lang: Lang,
    expected_revision: u64,
) -> Result<(), Problem> {
    let _save_guard = LANGUAGE_SAVE_GATE.lock().await;
    if LANGUAGE_PREFERENCE_REVISION.load(Ordering::Acquire) != expected_revision {
        return Ok(());
    }
    let state = app.state::<AppState>();
    set_lang_state(app, &state, lang);
    save_language_async(&state, lang).await
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
struct LanguageChange {
    lang: Lang,
    revision: u64,
}

fn set_lang_state(app: &AppHandle, state: &AppState, lang: Lang) -> LanguageChange {
    if i18n::set(lang) {
        info!(?lang, "switching UI language");
    }
    let change = LanguageChange {
        lang,
        revision: LANGUAGE_EVENT_REVISION.fetch_add(1, Ordering::AcqRel) + 1,
    };
    #[cfg(not(target_os = "ios"))]
    if let Some(window) = app.get_webview_window(CONSOLE) {
        let _ = window.set_title(&console_title());
    }
    let _ = app.emit_to(CONSOLE, "lang-changed", change);
    let _ = app.emit_to(scandrop::WINDOW_LABEL, "lang-changed", change);
    // 总是通知状态循环刷新托盘菜单：勾选项被点击时系统会自动翻转勾选状态，需要重建菜单恢复
    state.hub.send_modify(|_| {});
    change
}

async fn save_language_async(state: &AppState, lang: Lang) -> Result<(), Problem> {
    #[cfg(windows)]
    if state.service_mode {
        if let Some(Hosting::Service(link)) = &state.services.lock().unwrap().host {
            link.send(winsvc::ipc::ToAgent::SetLanguage { lang });
        }
        return Ok(());
    }
    #[cfg(not(windows))]
    let _ = state;

    let result = tauri::async_runtime::spawn_blocking(move || config::save_language(lang))
        .await
        .map_err(|error| Problem::failed(error.to_string()))?;
    result.map_err(|error| Problem::failed(format!("{error:#}")))
}

#[cfg(not(target_os = "ios"))]
/// 换更新通道 / 打开、关掉自动检查更新（托盘菜单、控制台），马上生效，记进 config.toml
fn set_update_prefs(app: &AppHandle, channel: Option<update::Channel>, auto_check: Option<bool>) {
    let state = app.state::<AppState>();
    if let Some(u) = state.updater.get() {
        if let Some(c) = channel {
            u.set_channel(c);
        }
        if let Some(on) = auto_check {
            u.set_auto_check(on);
        }
        let (channel, check) = {
            let st = state.hub.borrow();
            (st.update.channel, st.update.auto_check)
        };
        save_update_prefs(&state, channel, check);
    }
    // 勾选项被点击时系统会自动翻转勾选状态：按现在的设置重建菜单
    state.hub.send_modify(|_| {});
}

#[cfg(not(target_os = "ios"))]
/// 把更新的设置记进 config.toml。Windows 安装版：配置文件由服务里的被控端维护，经命名管道交给它写
fn save_update_prefs(state: &AppState, channel: update::Channel, check: bool) {
    #[cfg(windows)]
    if state.service_mode {
        if let Some(Hosting::Service(link)) = &state.services.lock().unwrap().host {
            link.send(winsvc::ipc::ToAgent::SetUpdate { channel, check });
        }
        return;
    }
    #[cfg(not(windows))]
    let _ = state;
    std::thread::spawn(move || {
        if let Err(e) = config::save_update(channel, check) {
            warn!("can't save the update settings: {e:#}");
        }
    });
}

#[cfg(not(target_os = "ios"))]
fn on_console_destroyed(app: &AppHandle) {
    let handle = app.clone();
    tauri::async_runtime::spawn_blocking(move || window_size::save(&handle));
    // 关闭控制台 = 回到默认的被控端模式。退出、卸载时关掉的不算：不要再启动被控端
    //（卸载时它连上服务器会把控制码写回配置文件）
    if !EXITING.load(Ordering::Acquire) {
        switch_services(app, Mode::Host);
    }
    // 弹出窗口里的画面是控制台画的，控制台没了它们也就没用了
    popout::close_all(app);
    #[cfg(target_os = "macos")]
    {
        // 全屏中被关掉时菜单栏和程序坞还藏着
        fullscreen::reset(app);
        show_in_dock(app, false);
    }
    let dirs: Vec<PathBuf> =
        std::mem::take(&mut *app.state::<AppState>().webview_dirs.lock().unwrap());
    for d in dirs {
        ephemeral::remove_in_background(d);
    }
}

#[cfg(not(target_os = "ios"))]
pub(crate) fn activate_authenticated_services(app: &AppHandle) {
    scandrop::refresh_account_room();
    if !account::is_authenticated_local() {
        return;
    }
    let state = app.state::<AppState>();
    let console_open = app.get_webview_window(CONSOLE).is_some();
    let mode = if console_open { Mode::Controller } else { Mode::Host };
    {
        let mut services = state.services.lock().unwrap();
        if services.host.is_none() {
            services.host = Some(if state.service_mode {
                start_service_link(app, &state.hub)
            } else {
                Hosting::InProcess(HostService::start(state.hub.clone(), state.host_code.clone()))
            });
        }
        if console_open && services.controller.is_none() {
            let (identity, new_key) = config::controller_identity();
            if let Some(key) = new_key {
                save_controller_key(&services, key);
            }
            services.controller = Some(identity);
        }
    }
    state.hub.send_modify(|s| {
        s.mode = mode;
    });
    state.server_gen.send_modify(|g| *g = g.wrapping_add(1));
    let st = account::load_state();
    let _ = app.emit_to(CONSOLE, "auth-changed", &st);
}

#[cfg(not(target_os = "ios"))]
pub(crate) fn deactivate_authenticated_services(app: &AppHandle, auth_state: &account::AccountState) {
    let state = app.state::<AppState>();
    let (old_host, old_ctrl) = {
        let mut sv = state.services.lock().unwrap();
        (sv.host.take(), sv.controller.take())
    };
    if old_host.is_some() || old_ctrl.is_some() {
        std::thread::spawn(move || {
            drop(old_host);
            drop(old_ctrl);
        });
    }
    state.hub.send_modify(|s| {
        s.host = HostStatus::default();
        s.controller = ServerState::Connecting;
    });
    state.server_gen.send_modify(|g| *g = g.wrapping_add(1));
    popout::close_all(app);
    scandrop::cleanup_room_state();
    scandrop::close_window(app);
    let _ = app.emit_to(CONSOLE, "auth-changed", auth_state);
    open_console(app);
}

#[cfg(not(target_os = "ios"))]
pub(crate) fn on_menu(app: &AppHandle, id: &str) {
    if !account::is_authenticated_local()
        && !matches!(id, "quit" | "lang_zh" | "lang_en")
    {
        open_console(app);
        return;
    }
    if let Some(raw) = id.strip_prefix("approve_pairing:")
        && let Ok(id) = raw.parse::<u64>()
    {
        if let Some(h) = &app.state::<AppState>().services.lock().unwrap().host {
            h.decide_pairing(id, true);
        }
        return;
    }
    if let Some(raw) = id.strip_prefix("reject_pairing:")
        && let Ok(id) = raw.parse::<u64>()
    {
        if let Some(h) = &app.state::<AppState>().services.lock().unwrap().host {
            h.decide_pairing(id, false);
        }
        return;
    }
    match id {
        // Windows 安装版从被控端模式打开控制台时，也要启动控制端服务，不能只创建窗口。
        "to_controller" | "console" => set_mode(app, Mode::Controller),
        "server_settings" => {
            if config::addresses_locked() {
                set_mode(app, Mode::Controller);
                return;
            }
            let state = app.state::<AppState>();
            if app.get_webview_window(CONSOLE).is_none()
                || state.console_opening.load(Ordering::Acquire)
            {
                state.open_server_panel.store(true, Ordering::Release);
            }
            set_mode(app, Mode::Controller);
            let _ = app.emit_to(CONSOLE, "open-server-panel", ());
        }
        "host_qr" => {
            let state = app.state::<AppState>();
            if app.get_webview_window(CONSOLE).is_none()
                || state.console_opening.load(Ordering::Acquire)
            {
                state.open_host_qr.store(true, Ordering::Release);
            }
            set_mode(app, Mode::Controller);
            let _ = app.emit_to(CONSOLE, "open-host-qr", ());
        }
        "to_host" => set_mode(app, Mode::Host),
        "lang_zh" => set_lang(app, Lang::Zh),
        "lang_en" => set_lang(app, Lang::En),
        "update_install" | "update_check" | "update_page" => {
            if let Some(u) = app.state::<AppState>().updater.get() {
                match id {
                    "update_install" => u.install(),
                    "update_check" => u.check(),
                    _ => u.open_page(),
                }
            }
        }
        "update_stable" => set_update_prefs(app, Some(update::Channel::Stable), None),
        "update_prerelease" => set_update_prefs(app, Some(update::Channel::Prerelease), None),
        "update_auto" => {
            let on = !app.state::<AppState>().hub.borrow().update.auto_check;
            set_update_prefs(app, None, Some(on));
        }
        "toggle_scandrop_float" => {
            let cur = config::drop_settings();
            let next = !cur.scandrop_float_enabled;
            let app_c = app.clone();
            tauri::async_runtime::spawn(async move {
                let _ = apply_drop_settings(
                    &app_c,
                    cur.scandrop_url,
                    cur.scandrop_hotkey,
                    next,
                    cur.drop_temp_days,
                )
                .await;
                app_c.state::<AppState>().hub.send_modify(|_| {});
            });
        }
        "scandrop" => {
            if let Err(e) = scandrop::open_or_focus(app) {
                warn!("can't open ScanDrop window: {e:#}");
            }
        }
        "kick_all" | "new_code" => {
            let cmd = if id == "kick_all" {
                HostCmd::KickAll
            } else {
                HostCmd::NewCode
            };
            if let Some(h) = &app.state::<AppState>().services.lock().unwrap().host {
                h.send(cmd);
            }
        }
        "lock_on_end" => {
            let state = app.state::<AppState>();
            let current = state.hub.borrow().host.lock_on_end;
            if let (Some(current), Some(h)) = (current, &state.services.lock().unwrap().host) {
                h.set_lock_on_end(&state.hub, !current);
            }
            // 勾选项被点击时系统会自动翻转勾选状态：先按原来的设置重建菜单，改好了（被控端确认后）再刷新
            state.hub.send_modify(|_| {});
        }
        #[cfg(windows)]
        "windows_sign_in" => {
            use windows::Win32::UI::Shell::ShellExecuteW;
            use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
            use windows::core::{PCWSTR, w};

            let result = unsafe {
                ShellExecuteW(
                    None,
                    w!("open"),
                    w!("ms-settings:signinoptions"),
                    PCWSTR::null(),
                    PCWSTR::null(),
                    SW_SHOWNORMAL,
                )
            };
            if result.0 as usize <= 32 {
                tracing::warn!("can't open Windows sign-in options ({})", result.0 as usize);
            }
        }
        "prevent_sleep" => {
            let state = app.state::<AppState>();
            let current = state.hub.borrow().host.prevent_sleep;
            if let (Some(current), Some(h)) = (current, &state.services.lock().unwrap().host) {
                h.set_prevent_sleep(&state.hub, !current);
            }
            // 同上：先按原来的设置重建菜单，改好了再刷新
            state.hub.send_modify(|_| {});
        }
        "new_pairing" | "forget_paired" => {
            let cmd = if id == "new_pairing" {
                PairingCmd::NewCode
            } else {
                PairingCmd::Forget
            };
            if let Some(h) = &app.state::<AppState>().services.lock().unwrap().host {
                h.pairing(cmd);
            }
        }
        #[cfg(windows)]
        "autostart" => {
            let state = app.state::<AppState>();
            let (user, service) = {
                let st = state.hub.borrow();
                (st.user_autostart, st.service.map(|s| s.autostart))
            };
            if let Some(current) = user {
                // 仅为当前用户安装：登录时自动启动是本用户的启动项，托盘自己改（先写配置文件：它为准）
                let hub = state.hub.clone();
                let on = !current;
                std::thread::spawn(move || {
                    match config::save_autostart(on)
                        .and_then(|()| winsvc::user::choose_autostart(on))
                    {
                        Ok(()) => {
                            info!(on, "autostart changed");
                            hub.send_modify(|s| s.user_autostart = Some(on));
                        }
                        Err(e) => warn!("can't change autostart: {e:#}"),
                    }
                });
            } else if let (Some(current), Some(Hosting::Service(link))) =
                (service, &state.services.lock().unwrap().host)
            {
                link.send(winsvc::ipc::ToAgent::SetAutostart { on: !current });
            }
            // 勾选项被点击时系统会自动翻转勾选状态：先按原来的设置重建菜单，改好了（被控端确认后）再刷新
            state.hub.send_modify(|_| {});
        }
        #[cfg(windows)]
        "start_service" => {
            std::thread::spawn(|| {
                if let Err(e) = winsvc::start() {
                    warn!("can't start the Airhand service: {e:#}");
                }
            });
        }
        #[cfg(target_os = "macos")]
        "autostart" => {
            let hub = app.state::<AppState>().hub.clone();
            // 等用户允许的也算"打开"：再点一下是去系统设置里允许（菜单里就是这么写的）
            let on = hub.borrow().login_item != Some(login_item::State::On);
            // 会经 XPC 问系统，不在主线程上等
            std::thread::spawn(move || match login_item::set(on, true) {
                Ok(s) => {
                    info!(state = ?s, "open at login changed");
                    record_login_item(s);
                    hub.send_modify(|st| st.login_item = Some(s));
                }
                Err(e) => {
                    warn!("{e}");
                    hub.send_modify(|_| {});
                }
            });
            // 勾选项被点击时系统会自动翻转勾选状态：先按原来的状态重建菜单，切换完了再刷新
            app.state::<AppState>().hub.send_modify(|_| {});
        }
        #[cfg(target_os = "macos")]
        "pause_awdl" => {
            awdl::toggle(app);
            // 勾选项被点击时系统会自动翻转勾选状态：先按原来的设置重建菜单，改好了再刷新
            app.state::<AppState>().hub.send_modify(|_| {});
        }
        #[cfg(target_os = "macos")]
        "repair_awdl" => awdl::repair(app),
        #[cfg(target_os = "macos")]
        "receive_files" => {
            let handle = app.clone();
            let _ = app.run_on_main_thread(move || clipfiles::macos::choose(&handle));
        }
        #[cfg(target_os = "macos")]
        "cancel_receive" => clipfiles::macos::cancel(),
        #[cfg(target_os = "macos")]
        "uninstall" => {
            // 对话框是模态的：等这次菜单事件处理完，再在主线程上弹出来
            let handle = app.clone();
            let _ = app.run_on_main_thread(move || uninstall_app(&handle));
        }
        #[cfg(target_os = "macos")]
        "perm_screen" => {
            host::macos::open_privacy_settings(host::macos::PrivacyPane::ScreenRecording)
        }
        #[cfg(target_os = "macos")]
        "perm_input" => host::macos::open_privacy_settings(host::macos::PrivacyPane::Accessibility),
        "copy_code" => {
            if let Some(code) = app.state::<AppState>().hub.borrow().host.code {
                match clipboard::set_text(&format!("{code:06}")) {
                    Ok(()) => info!("control code copied"),
                    Err(e) => warn!("copying failed: {e}"),
                }
            }
        }
        "copy_pairing" => {
            let pairing = app.state::<AppState>().hub.borrow().host.pairing.clone();
            if let Some(p) = pairing {
                match clipboard::set_text(&p) {
                    Ok(()) => info!("pairing code copied"),
                    Err(e) => warn!("copying failed: {e}"),
                }
            }
        }
        "quit" => {
            let state = app.state::<AppState>();
            // Windows 安装版：退出 = 被控端也停止（和直接运行时一样，退出后本机不能再被控制）
            #[cfg(windows)]
            if state.service_mode
                && let Err(e) = winsvc::stop()
            {
                warn!("can't stop the Airhand service: {e:#}");
            }
            let (old_host, old_ctrl) = {
                let mut sv = state.services.lock().unwrap();
                (sv.host.take(), sv.controller.take())
            };
            drop(old_host);
            drop(old_ctrl);
            app.exit(0);
        }
        _ => {}
    }
}

#[cfg(not(target_os = "ios"))]
pub(crate) fn on_tray_left_click(app: &AppHandle) {
    set_mode(app, Mode::Controller);
}

// ───────────────────────────── 托盘与控制台同源同步 / 配置文本分享 ─────────────────────────────

#[cfg(not(target_os = "ios"))]
/// 托盘与控制台共享的单一状态快照（与 `tray::refresh` 完全同源于 `AppState.hub`）
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
struct TraySnapshot {
    mode: Mode,
    shows_host: bool,
    host_server: ServerState,
    host_code: Option<u32>,
    pairing: Option<String>,
    pairing_locked: bool,
    paired: usize,
    controller_count: usize,
    controller_names: Vec<String>,
    pending_approvals: Vec<status::PendingApproval>,
    lock_on_end: Option<bool>,
    prevent_sleep: Option<bool>,
    autostart: Option<bool>,
    service_mode: bool,
    service_connected: bool,
    service_running: bool,
    service_elsewhere: bool,
    pause_awdl: Option<bool>,
    scandrop_float_enabled: bool,
    scandrop_configured: bool,
    scandrop_hotkey: String,
    direct_port: Option<u16>,
    direct_addrs: Vec<String>,
}

#[cfg(not(target_os = "ios"))]
fn build_tray_snapshot(st: &status::AppStatus) -> TraySnapshot {
    #[cfg(windows)]
    let autostart = st.user_autostart.or_else(|| st.service.map(|s| s.autostart));
    #[cfg(target_os = "macos")]
    let autostart = st.login_item.map(|s| s == login_item::State::On);
    #[cfg(all(not(windows), not(target_os = "macos")))]
    let autostart = None;

    #[cfg(target_os = "macos")]
    let pause_awdl = Some(awdl::view().enabled);
    #[cfg(not(target_os = "macos"))]
    let pause_awdl = None;

    let drop_cfg = config::drop_settings();

    let controller_names = st
        .host
        .controllers
        .iter()
        .map(|c| {
            let n = c.peer.name.trim();
            if n.is_empty() {
                c.peer.ip.to_string()
            } else {
                n.to_string()
            }
        })
        .collect();

    TraySnapshot {
        mode: st.mode,
        shows_host: st.shows_host(),
        host_server: st.host.server.clone(),
        host_code: st.host.code,
        pairing: st.host.pairing.clone(),
        pairing_locked: st.host.pairing_locked,
        paired: st.host.paired,
        controller_count: st.host.controllers.len(),
        controller_names,
        pending_approvals: st.host.pending_approvals.clone(),
        lock_on_end: st.host.lock_on_end,
        prevent_sleep: st.host.prevent_sleep,
        autostart,
        service_mode: st.service.is_some(),
        service_connected: st.service.is_some_and(|s| s.connected),
        service_running: st.service.is_some_and(|s| s.running),
        service_elsewhere: st.service.is_some_and(|s| s.elsewhere),
        pause_awdl,
        scandrop_float_enabled: drop_cfg.scandrop_float_enabled,
        scandrop_configured: !drop_cfg.scandrop_url.trim().is_empty(),
        scandrop_hotkey: drop_cfg.scandrop_hotkey,
        direct_port: st.host.direct_port,
        direct_addrs: st.host.direct_addrs.clone(),
    }
}

#[cfg(not(target_os = "ios"))]
#[tauri::command]
async fn tray_state(app: AppHandle) -> TraySnapshot {
    let st = app.state::<AppState>().hub.borrow().clone();
    let fallback = st.clone();
    tauri::async_runtime::spawn_blocking(move || build_tray_snapshot(&st))
        .await
        .unwrap_or_else(|_| build_tray_snapshot(&fallback))
}

#[cfg(not(target_os = "ios"))]
/// 控制台复用的托盘动作分发器：与右键托盘共用 `on_menu`，仅允许显式白名单动作 ID
#[tauri::command]
async fn tray_action(app: AppHandle, action: String) -> Result<(), Problem> {
    const ALLOWED: &[&str] = &[
        "scandrop",
        "toggle_scandrop_float",
        "host_qr",
        "server_settings",
        "copy_code",
        "copy_pairing",
        "new_code",
        "new_pairing",
        "forget_paired",
        "kick_all",
        "lock_on_end",
        "prevent_sleep",
        "autostart",
        "start_service",
        "pause_awdl",
        "repair_awdl",
        "windows_sign_in",
        "to_host",
        "quit",
    ];
    if !ALLOWED.contains(&action.as_str())
        && !action.starts_with("approve_pairing:")
        && !action.starts_with("reject_pairing:")
    {
        return Err(Problem::failed(format!("unsupported tray action: {action}")));
    }
    let a = app.clone();
    let act = action.clone();
    tauri::async_runtime::spawn_blocking(move || on_menu(&a, &act))
        .await
        .map_err(Problem::failed)?;
    Ok(())
}

#[cfg(not(target_os = "ios"))]
/// 导出可安全分享给朋友的紧凑配置文本（Default-Deny 严格白名单：仅服务器列表/指纹与 ScanDrop 公共地址）
#[tauri::command]
fn export_share_config() -> Result<String, Problem> {
    if config::addresses_locked() {
        return Err(Problem::failed("server addresses are locked in this edition"));
    }
    use airhand_link::share_cfg::{SharedConfig, SharedScanDrop, SharedServer};

    let (profiles, active) = config::server_profiles();
    let servers: Vec<SharedServer> = profiles
        .into_iter()
        .map(|p| SharedServer {
            name: p.name,
            addr: p.addr,
            fp: p.fp,
        })
        .collect();
    let drop_cfg = config::drop_settings();
    let sd_url = drop_cfg.scandrop_url.trim();
    // 若本地 ScanDrop 地址含凭证(@)或查询参数(?/#)，导出时主动省略以免泄露私有 Token
    let scandrop = if (sd_url.starts_with("https://") || sd_url.starts_with("http://"))
        && !sd_url.contains('@')
        && !sd_url.contains('?')
        && !sd_url.contains('#')
        && !sd_url.chars().any(char::is_whitespace)
    {
        Some(SharedScanDrop {
            url: Some(sd_url.to_string()),
        })
    } else {
        None
    };
    let payload = SharedConfig {
        v: airhand_link::share_cfg::SHARE_VERSION,
        servers,
        active_server: if active.trim().is_empty() {
            None
        } else {
            Some(active)
        },
        scandrop,
        prefs: None,
    };
    payload.encode().map_err(Problem::failed)
}

#[cfg(not(target_os = "ios"))]
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ShareImportResult {
    app: AppInfo,
    servers_imported: usize,
    scandrop_updated: bool,
}

#[cfg(not(target_os = "ios"))]
/// 校验并安全导入分享配置文本：先全量校验再合并，绝不触碰本机控制码、配对密钥、设备列表或 WebDAV 账密
#[tauri::command]
async fn import_share_config(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
    raw: String,
) -> Result<ShareImportResult, Problem> {
    if config::addresses_locked() {
        return Err(Problem::failed("server addresses are locked in this edition"));
    }
    let cfg = airhand_link::share_cfg::SharedConfig::decode(&raw).map_err(Problem::failed)?;

    let mut servers_imported = 0usize;
    let info = if !cfg.servers.is_empty() {
        let (mut merged, current_active) = config::server_profiles();
        for s in &cfg.servers {
            let key = s.addr.to_ascii_lowercase();
            if let Some(existing) = merged
                .iter_mut()
                .find(|e| e.addr.to_ascii_lowercase() == key)
            {
                if !s.name.is_empty() {
                    existing.name = s.name.clone();
                }
                if !s.fp.is_empty() {
                    existing.fp = s.fp.clone();
                }
            } else {
                merged.push(config::ServerProfile {
                    name: s.name.clone(),
                    addr: s.addr.clone(),
                    fp: s.fp.clone(),
                });
            }
            servers_imported += 1;
        }
        let next_active = cfg
            .active_server
            .clone()
            .filter(|a| !a.is_empty())
            .or_else(|| {
                if current_active.trim().is_empty() {
                    merged.first().map(|p| p.addr.clone())
                } else {
                    Some(current_active)
                }
            })
            .unwrap_or_default();
        save_servers(state, merged, next_active).await?
    } else {
        app_info()
    };

    let mut scandrop_updated = false;
    if let Some(sd) = cfg.scandrop {
        if let Some(url) = sd.url {
            let cur = config::drop_settings();
            scandrop_save_settings(app, url, cur.scandrop_hotkey, Some(cur.scandrop_float_enabled), cur.drop_temp_days)
                .await
                .map_err(Problem::failed)?;
            scandrop_updated = true;
        }
    }

    Ok(ShareImportResult {
        app: info,
        servers_imported,
        scandrop_updated,
    })
}

// ───────────────────────────── 前端命令 ─────────────────────────────

/// 控制台的 `appInfo`（经 WebSocket，见 [`console`]）
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AppInfo {
    version: &'static str,
    server: String,
    server_fp: String,
    pinned: bool,
    configured: bool,
    addresses_locked: bool,
    auth_required: bool,
    servers: Vec<config::ServerProfile>,
    active_server: String,
    hostname: String,
    lang: Lang,
    /// 配置文件（也保存着我的设备）的路径，控制台的菜单里显示
    config_path: Option<String>,
    direct_port: u16,
    direct_addrs: Vec<String>,
}

fn app_info() -> AppInfo {
    let locked = config::addresses_locked();
    let (server, server_fp) = if locked {
        (String::new(), String::new())
    } else {
        config::server_config()
    };
    let (servers, active_server) = if locked {
        (Vec::new(), String::new())
    } else {
        config::server_profiles()
    };
    let direct_port = airhand_link::direct_listen::DEFAULT_DIRECT_PORT;
    AppInfo {
        version: config::VERSION,
        server,
        server_fp,
        pinned: config::pinned(),
        configured: config::is_configured(),
        addresses_locked: locked,
        auth_required: config::auth_required(),
        servers,
        active_server,
        hostname: sysinfo::host_identity().0,
        lang: i18n::current(),
        config_path: config::path().map(|p| p.display().to_string()),
        direct_port,
        direct_addrs: airhand_link::direct::local_direct_addrs(direct_port),
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ParsedInvite {
    addr: String,
    fp: String,
    name: Option<String>,
    uri: String,
}

/// 解析 `airhand://server?...` 配置码或纯 `host:port`（复用 airhand-link 唯一解析器）
#[tauri::command]
fn parse_server_invite(input: String) -> Result<ParsedInvite, Problem> {
    if config::addresses_locked() {
        return Err(Problem::failed("server addresses are locked in this edition"));
    }
    let inv = airhand_link::invite::ServerInvite::parse(&input)
        .map_err(|e| Problem::failed(e.to_string()))?;
    let uri = inv.to_uri();
    Ok(ParsedInvite {
        addr: inv.addr,
        fp: inv.fp,
        name: inv.name,
        uri,
    })
}

/// 构造标准 `airhand://server?...` 配置码
#[tauri::command]
fn format_server_invite(
    addr: String,
    fp: String,
    name: Option<String>,
) -> Result<String, Problem> {
    if config::addresses_locked() {
        return Err(Problem::failed("server addresses are locked in this edition"));
    }
    let inv = airhand_link::invite::ServerInvite::new(&addr, &fp, name.as_deref())
        .map_err(|e| Problem::failed(e.to_string()))?;
    Ok(inv.to_uri())
}

/// 将配置码渲染为内联 SVG 二维码（本地生成，零外部网络请求）
#[tauri::command]
fn render_invite_qr_svg(uri: String) -> Result<String, Problem> {
    use qrcode::render::svg;
    let code = qrcode::QrCode::new(uri.as_bytes()).map_err(Problem::failed)?;
    let image = code
        .render::<svg::Color>()
        .min_dimensions(200, 200)
        .dark_color(svg::Color("#111827"))
        .light_color(svg::Color("#ffffff"))
        .quiet_zone(true)
        .build();
    Ok(image)
}

/// 保存多服务器配置列表与当前激活节点（整表幂等写入 config.toml；仅当生效节点或指纹实际变化时才热重连被控端与控制台，避免打开控制台触发 WebDAV 同步时闪断）
#[tauri::command]
async fn save_servers(
    state: tauri::State<'_, AppState>,
    servers: Vec<config::ServerProfile>,
    active_server: String,
) -> Result<AppInfo, Problem> {
    if config::addresses_locked() {
        return Err(Problem::failed("server addresses are locked in this edition"));
    }
    let (norm_servers, norm_active, mem_changed) =
        config::apply_servers_in_memory(&servers, &active_server)
            .map_err(|e| Problem::failed(format!("{e:#}")))?;

    #[cfg(windows)]
    if state.service_mode {
        let connected = state.hub.borrow().service.is_some_and(|s| s.connected);
        let sent = {
            let sv = state.services.lock().unwrap();
            match &sv.host {
                Some(Hosting::Service(link)) if connected => {
                    link.send(winsvc::ipc::ToAgent::SaveServers {
                        servers: norm_servers.clone(),
                        active_server: norm_active.clone(),
                    });
                    true
                }
                _ => false,
            }
        };
        if !sent {
            return Err(Problem::failed(
                "the Airhand service isn't reachable from this session",
            ));
        }
        if mem_changed {
            state.server_gen.send_modify(|g| *g = g.wrapping_add(1));
        }
        return Ok(app_info());
    }

    let s = norm_servers.clone();
    let a = norm_active.clone();
    let (_, _, saved_changed) = tauri::async_runtime::spawn_blocking(move || config::save_servers(&s, &a))
        .await
        .map_err(Problem::failed)?
        .map_err(|e| Problem::failed(format!("{e:#}")))?;

    if mem_changed || saved_changed {
        #[cfg(not(target_os = "ios"))]
        if let Some(Hosting::InProcess(h)) = &state.services.lock().unwrap().host {
            h.reload_server();
        }
        state.server_gen.send_modify(|g| *g = g.wrapping_add(1));
    }
    Ok(app_info())
}

/// 修改中转服务器地址与证书指纹：校验后写入 config.toml，仅当实际变更时热重连被控端与控制台
#[tauri::command]
async fn save_server(
    state: tauri::State<'_, AppState>,
    server: String,
    server_fp: String,
) -> Result<AppInfo, Problem> {
    if config::addresses_locked() {
        return Err(Problem::failed("server addresses are locked in this edition"));
    }
    let (norm_server, norm_fp, mem_changed) =
        config::apply_server_in_memory(&server, &server_fp)
            .map_err(|e| Problem::failed(format!("{e:#}")))?;

    #[cfg(windows)]
    if state.service_mode {
        let connected = state.hub.borrow().service.is_some_and(|s| s.connected);
        let sent = {
            let sv = state.services.lock().unwrap();
            match &sv.host {
                Some(Hosting::Service(link)) if connected => {
                    link.send(winsvc::ipc::ToAgent::SetServer {
                        server: norm_server.clone(),
                        server_fp: norm_fp.clone(),
                    });
                    true
                }
                _ => false,
            }
        };
        if !sent {
            return Err(Problem::failed(
                "the Airhand service isn't reachable from this session",
            ));
        }
        if mem_changed {
            state.server_gen.send_modify(|g| *g = g.wrapping_add(1));
        }
        return Ok(app_info());
    }

    let s = norm_server.clone();
    let f = norm_fp.clone();
    let (_, _, saved_changed) = tauri::async_runtime::spawn_blocking(move || config::save_server(&s, &f))
        .await
        .map_err(Problem::failed)?
        .map_err(|e| Problem::failed(format!("{e:#}")))?;

    if mem_changed || saved_changed {
        #[cfg(not(target_os = "ios"))]
        if let Some(Hosting::InProcess(h)) = &state.services.lock().unwrap().host {
            h.reload_server();
        }
        state.server_gen.send_modify(|g| *g = g.wrapping_add(1));
    }
    Ok(app_info())
}

#[cfg(not(target_os = "ios"))]
/// 读取并消费"从托盘菜单请求打开中转服务器设置面板"的标记
#[tauri::command]
fn take_open_server_panel(state: tauri::State<'_, AppState>) -> bool {
    state.open_server_panel.swap(false, Ordering::AcqRel)
}

#[cfg(not(target_os = "ios"))]
/// 读取并消费"从托盘菜单请求打开本机配对二维码"的标记
#[tauri::command]
fn take_open_host_qr(state: tauri::State<'_, AppState>) -> bool {
    state.open_host_qr.swap(false, Ordering::AcqRel)
}

#[cfg(not(target_os = "ios"))]
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct HostShareInfo {
    code: Option<String>,
    pairing: Option<String>,
    pairing_locked: bool,
    paired_count: usize,
    hostname: String,
    server: String,
    server_fp: String,
    sd_room: Option<String>,
    sd_key: Option<String>,
}

#[cfg(not(target_os = "ios"))]
/// 本机作为被控端的配对信息（一码双联：自动附带本机活跃 ScanDrop 房间与密钥，扫码一次同时配对远控与文件快传）
#[tauri::command]
async fn host_share_info(state: tauri::State<'_, AppState>) -> Result<HostShareInfo, Problem> {
    let (code, pairing, pairing_locked, paired_count) = {
        let st = state.hub.borrow();
        (
            st.host.code.map(|c| format!("{c:06}")),
            st.host.pairing.clone(),
            st.host.pairing_locked,
            st.host.paired,
        )
    };
    let (server, server_fp) = if config::addresses_locked() {
        (String::new(), String::new())
    } else {
        config::server_config()
    };
    let sd_creds = if account::is_authenticated_local() {
        tauri::async_runtime::spawn_blocking(scandrop::ensure_room_credentials)
            .await
            .ok()
            .flatten()
    } else {
        None
    };
    let (sd_room, sd_key) = match sd_creds {
        Some((r, k)) => (Some(r), Some(k)),
        None => (None, None),
    };
    Ok(HostShareInfo {
        code,
        pairing,
        pairing_locked,
        paired_count,
        hostname: sysinfo::host_identity().0,
        server,
        server_fp,
        sd_room,
        sd_key,
    })
}

#[tauri::command]
async fn scandrop_join_room(
    room_id: String,
    key_b64: String,
    account_room: Option<bool>,
) -> Result<scandrop::ScanDropSnapshot, Problem> {
    if !account::is_authenticated_local() {
        return Err(Problem::failed("AUTH:unauthorized"));
    }
    scandrop::join_room_from_invite(&room_id, &key_b64, account_room.unwrap_or(false))
        .await
        .map_err(|e| Problem::failed(format!("{e:#}")))
}

#[tauri::command]
async fn peer_direct_hints() -> Vec<String> {
    tauri::async_runtime::spawn_blocking(|| {
        let mut hints = webdav::cached_peer_direct_addrs();
        for d in devices::load() {
            let name = d.name.trim();
            if !name.is_empty() && !hints.iter().any(|x| x.eq_ignore_ascii_case(name)) {
                hints.push(name.to_string());
            }
        }
        hints
    })
    .await
    .unwrap_or_default()
}

/// 我的设备（配置文件里本账户的）
#[tauri::command]
async fn devices_load(
    state: tauri::State<'_, AppState>,
    expected_user_id: Option<String>,
) -> Result<Vec<devices::Device>, Problem> {
    let _scope_guard = ACCOUNT_SYNC_GATE.lock().await;
    if config::auth_required() && expected_user_id.is_none() {
        return Ok(Vec::new());
    }
    if let Some(expected_user_id) = expected_user_id.as_deref() {
        let current = account::load_state();
        if !current.logged_in || current.user_id != expected_user_id {
            return Ok(Vec::new());
        }
    }
    let self_code = current_host_code_str(&state);
    let account_user_id = expected_user_id.clone();
    let mut list = tauri::async_runtime::spawn_blocking(move || match account_user_id {
        Some(user_id) => devices::load_for_account(&user_id),
        None => devices::load(),
    })
        .await
        .unwrap_or_default();
    if let Some(sc) = self_code {
        list.retain(|d| d.code != sc);
    }
    Ok(list)
}

/// 保存我的设备（控制台传来整个列表）
#[tauri::command]
#[cfg_attr(not(windows), allow(unused_variables))]
async fn devices_save(
    state: tauri::State<'_, AppState>,
    devices: Vec<devices::Device>,
    expected_user_id: Option<String>,
) -> Result<(), Problem> {
    let _scope_guard = ACCOUNT_SYNC_GATE.lock().await;
    if config::auth_required() && expected_user_id.is_none() {
        return Ok(());
    }
    if let Some(expected_user_id) = expected_user_id.as_deref() {
        let current = account::load_state();
        if !current.logged_in || current.user_id != expected_user_id {
            return Ok(());
        }
    }
    devices_save_inner(state, devices, expected_user_id).await
}

async fn devices_save_inner(
    state: tauri::State<'_, AppState>,
    devices: Vec<devices::Device>,
    account_user_id: Option<String>,
) -> Result<(), Problem> {
    if let Some(user_id) = account_user_id {
        let incoming = devices.clone();
        let diff_devices = incoming.clone();
        tauri::async_runtime::spawn_blocking(move || {
            let previous = devices::load_for_account(&user_id);
            webdav::note_devices_diff(&previous, &diff_devices);
            devices::save_for_account(&user_id, &incoming)
        })
        .await
        .map_err(Problem::failed)?
        .map_err(|error| Problem::failed(format!("{error:#}")))?;
        return Ok(());
    }

    let incoming = devices.clone();
    let list = tauri::async_runtime::spawn_blocking(move || {
        let prev = devices::load();
        webdav::note_devices_diff(&prev, &incoming);
        devices::for_file(devices)
    })
    .await
    .map_err(Problem::failed)?
    .map_err(|e| Problem::failed(format!("{e:#}")))?;
    // Windows 安装版：配置文件在安装目录里，由服务里的被控端维护（托盘没有写权限），经命名管道交给它写
    #[cfg(windows)]
    if state.service_mode {
        let connected = state.hub.borrow().service.is_some_and(|s| s.connected);
        let sv = state.services.lock().unwrap();
        return match &sv.host {
            Some(Hosting::Service(link)) if connected => {
                link.send(winsvc::ipc::ToAgent::SaveDevices { devices: list });
                Ok(())
            }
            _ => Err(Problem::failed(
                "the Airhand service isn't reachable from this session",
            )),
        };
    }
    tauri::async_runtime::spawn_blocking(move || config::save_devices(&list))
        .await
        .map_err(Problem::failed)?
        .map_err(|e| Problem::failed(format!("{e:#}")))
}

#[cfg(not(target_os = "ios"))]
/// 控制台切换界面语言
static THEME_MODE: std::sync::OnceLock<Mutex<String>> = std::sync::OnceLock::new();

#[cfg(not(target_os = "ios"))]
pub(crate) fn current_theme_mode() -> String {
    THEME_MODE
        .get_or_init(|| Mutex::new("auto".to_string()))
        .lock()
        .unwrap()
        .clone()
}

#[cfg(not(target_os = "ios"))]
pub(crate) fn tauri_window_theme(mode: &str) -> Option<tauri::Theme> {
    match mode {
        "light" => Some(tauri::Theme::Light),
        "dark" => Some(tauri::Theme::Dark),
        _ => None,
    }
}

#[cfg(not(target_os = "ios"))]
#[tauri::command]
async fn set_theme_mode(app: AppHandle, window: tauri::WebviewWindow, mode: String) {
    let normalized = match mode.trim() {
        "light" => "light",
        "dark" => "dark",
        _ => "auto",
    }
    .to_string();
    let changed = {
        let cell = THEME_MODE.get_or_init(|| Mutex::new("auto".to_string()));
        let mut guard = cell.lock().unwrap();
        if *guard == normalized {
            false
        } else {
            *guard = normalized.clone();
            true
        }
    };
    // 主题未变化时立即返回，彻底杜绝跨窗口 theme-changed 事件回环风暴
    if !changed {
        return;
    }
    let sender = window.label().to_string();
    let wt = tauri_window_theme(&normalized);
    if let Some(w) = app.get_webview_window(CONSOLE) {
        let _ = w.set_theme(wt);
    }
    if let Some(w) = app.get_webview_window(scandrop::WINDOW_LABEL) {
        let _ = w.set_theme(wt);
    }
    if sender != CONSOLE {
        let _ = app.emit_to(CONSOLE, "theme-changed", &normalized);
    }
    if sender != scandrop::WINDOW_LABEL {
        let _ = app.emit_to(scandrop::WINDOW_LABEL, "theme-changed", &normalized);
    }
}

#[tauri::command]
async fn set_language(
    app: AppHandle,
    lang: Lang,
) -> Result<LanguageChange, Problem> {
    set_user_lang(&app, lang).await
}

/// 控制台和控制端服务之间的 WebSocket 地址：会话、画面、声音都走它，不走 Tauri 的 IPC（见 [`console`]）
#[tauri::command]
async fn console_url(app: AppHandle, state: tauri::State<'_, AppState>) -> Result<String, Problem> {
    state
        .console
        .get_or_try_init(|| console::listen(app.clone()))
        .await
        .cloned()
        .map_err(Problem::failed)
}

#[cfg(not(target_os = "ios"))]
/// 读取本机剪贴板文本（用于"粘贴到远端"）
#[tauri::command]
async fn clipboard_text() -> Result<String, Problem> {
    tauri::async_runtime::spawn_blocking(clipboard::get_text)
        .await
        .map_err(|_| Problem::NoClipboardText)?
        .map_err(|_| Problem::NoClipboardText)
}

#[cfg(not(target_os = "ios"))]
/// 控制台窗口进入 / 退出全屏（各系统要额外处理的地方见 [`fullscreen`]）
#[tauri::command]
fn set_fullscreen(window: tauri::WebviewWindow, on: bool) -> Result<(), Problem> {
    fullscreen::set(&window, on).map_err(Problem::failed)
}

#[cfg(not(target_os = "ios"))]
/// 控制台窗口是不是全屏（包括 macOS 上自己铺满屏幕的全屏，见 [`fullscreen`]）
#[tauri::command]
fn window_fullscreen(window: tauri::Window) -> Result<bool, Problem> {
    fullscreen::is_on(&window).map_err(Problem::failed)
}

#[cfg(not(target_os = "ios"))]
/// 把系统指针移到控制台网页里的 (x, y)（物理像素）。移不了时返回错误，界面改为持续滚动（见 [`pointer`]）
#[tauri::command]
fn warp_pointer(window: tauri::WebviewWindow, x: f64, y: f64) -> Result<(), Problem> {
    pointer::warp(&window, x, y).map_err(|e| Problem::failed(format!("{e:#}")))
}

#[cfg(not(target_os = "ios"))]
/// 弹出窗口进入 / 退出全屏（控制台调用，按 label 找窗口，见 [`popout`]）
#[tauri::command]
fn popout_set_fullscreen(app: AppHandle, label: String, on: bool) -> Result<(), Problem> {
    match popout::window(&app, &label) {
        Some(w) => w.set_fullscreen(on).map_err(Problem::failed),
        None => Ok(()),
    }
}

#[cfg(not(target_os = "ios"))]
/// 弹出窗口是不是全屏（已经关掉了的算不是）
#[tauri::command]
fn popout_fullscreen(app: AppHandle, label: String) -> Result<bool, Problem> {
    match popout::window(&app, &label) {
        Some(w) => w.is_fullscreen().map_err(Problem::failed),
        None => Ok(false),
    }
}

#[cfg(not(target_os = "ios"))]
/// 把弹出窗口拿到前面（最小化了的先还原）
#[tauri::command]
fn popout_focus(app: AppHandle, label: String) -> Result<(), Problem> {
    if let Some(w) = popout::window(&app, &label) {
        let _ = w.unminimize();
        w.set_focus().map_err(Problem::failed)?;
    }
    Ok(())
}

#[cfg(not(target_os = "ios"))]
/// 关掉弹出窗口
#[tauri::command]
fn popout_close(app: AppHandle, label: String) -> Result<(), Problem> {
    match popout::window(&app, &label) {
        Some(w) => w.destroy().map_err(Problem::failed),
        None => Ok(()),
    }
}

#[cfg(not(target_os = "ios"))]
/// 自动更新的状态（控制台的设置里显示；之后的变化是 `update-changed` 事件）
#[tauri::command]
fn update_status(state: tauri::State<'_, AppState>) -> update::UpdateStatus {
    state.hub.borrow().update.clone()
}

#[cfg(not(target_os = "ios"))]
/// 马上检查更新
#[tauri::command]
fn update_check(state: tauri::State<'_, AppState>) {
    if let Some(u) = state.updater.get() {
        u.check();
    }
}

#[cfg(not(target_os = "ios"))]
/// 下载、安装找到的新版本（这一份不能自己装时打开发布页面）
#[tauri::command]
fn update_install(state: tauri::State<'_, AppState>) {
    if let Some(u) = state.updater.get() {
        u.install();
    }
}

#[cfg(not(target_os = "ios"))]
/// 在浏览器里打开发布页面（新版本的更新说明）
#[tauri::command]
fn update_open_page(state: tauri::State<'_, AppState>) {
    if let Some(u) = state.updater.get() {
        u.open_page();
    }
}

#[cfg(not(target_os = "ios"))]
#[tauri::command]
fn update_set_channel(app: AppHandle, channel: update::Channel) {
    set_update_prefs(&app, Some(channel), None);
}

#[cfg(not(target_os = "ios"))]
#[tauri::command]
fn update_set_auto_check(app: AppHandle, on: bool) {
    set_update_prefs(&app, None, Some(on));
}

#[cfg(not(target_os = "ios"))]
#[tauri::command]
async fn switch_to_host(app: AppHandle) -> Result<(), Problem> {
    let a = app.clone();
    app.run_on_main_thread(move || set_mode(&a, Mode::Host))
        .map_err(Problem::failed)
}

#[cfg(not(target_os = "ios"))]
fn current_host_code_str(state: &AppState) -> Option<String> {
    let live = {
        let st = state.hub.borrow();
        st.host.code.map(|c| format!("{c:06}"))
    };
    live.or_else(config::saved_host_code_digits)
}

#[tauri::command]
async fn auth_state() -> account::AccountState {
    tauri::async_runtime::spawn_blocking(account::load_state)
        .await
        .unwrap_or_else(|_| account::AccountState::logged_out(None))
}

fn account_services_active(app: &AppHandle) -> bool {
    let state = app.state::<AppState>();
    let services = state.services.lock().unwrap();
    #[cfg(not(target_os = "ios"))]
    { services.host.is_some() }
    #[cfg(target_os = "ios")]
    { services.controller.is_some() }
}

fn start_account_verification(app: &AppHandle) {
    if !config::auth_required() {
        return;
    }
    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            // A login can happen after launch. An expired token must also stop running services.
            if account_services_active(&handle) || account::load_session().is_some() {
                auth_verify(handle.clone()).await;
            }
            tokio::select! {
                _ = ACCOUNT_VERIFY_NOW.notified() => {},
                _ = tokio::time::sleep(std::time::Duration::from_secs(40)) => {},
            }
        }
    });
}

fn activate_after_account_login(app: &AppHandle, state: &account::AccountState, previous_user: &str) {
    if state.logged_in && !previous_user.is_empty() && previous_user != state.user_id {
        deactivate_authenticated_services(app, state);
    }
    activate_authenticated_services(app);
}

#[tauri::command]
async fn auth_verify(app: AppHandle) -> account::AccountState {
    let _scope_guard = ACCOUNT_SYNC_GATE.lock().await;
    tauri::async_runtime::spawn_blocking(move || {
        let st = account::verify_session();
        if !st.enabled {
            return st;
        }
        let current = account::load_state();
        if st.logged_in != current.logged_in || st.user_id != current.user_id {
            return current;
        }
        let active = account_services_active(&app);
        if st.logged_in && !active {
            activate_authenticated_services(&app);
        } else if !st.logged_in && active {
            deactivate_authenticated_services(&app, &st);
        } else if st.logged_in {
            // Do not bump server_gen or interrupt a healthy connection on routine refresh.
            if !st.offline_grace {
                scandrop::refresh_account_room();
            }
            let _ = app.emit_to(CONSOLE, "auth-changed", &st);
        }
        st
    })
    .await
    .unwrap_or_else(|_| account::AccountState::logged_out(None))
}

#[tauri::command]
async fn auth_captcha_challenge(purpose: String) -> Result<account::CaptchaChallenge, Problem> {
    tauri::async_runtime::spawn_blocking(move || account::captcha_challenge(&purpose))
        .await
        .map_err(Problem::failed)?
        .map_err(|e| Problem::failed(format!("{e:#}")))
}

#[tauri::command]
async fn auth_captcha_verify(
    challenge_id: String,
    x: i64,
    duration_ms: u64,
    trail: Vec<[i64; 3]>,
) -> Result<account::CaptchaVerifyResult, Problem> {
    tauri::async_runtime::spawn_blocking(move || {
        account::captcha_verify(&challenge_id, x, duration_ms, &trail)
    })
    .await
    .map_err(Problem::failed)?
    .map_err(|e| Problem::failed(format!("{e:#}")))
}

#[tauri::command]
async fn auth_send_sms(phone: String, captcha_token: String) -> Result<account::SmsSendResult, Problem> {
    tauri::async_runtime::spawn_blocking(move || account::send_sms(&phone, &captcha_token))
        .await
        .map_err(Problem::failed)?
        .map_err(|e| Problem::failed(format!("{e:#}")))
}

#[tauri::command]
async fn auth_verify_sms(
    app: AppHandle,
    phone: String,
    code: String,
    password: Option<String>,
    captcha_token: String,
) -> Result<account::AccountState, Problem> {
    let _scope_guard = ACCOUNT_SYNC_GATE.lock().await;
    let previous_user = account::load_state().user_id;
    let st = tauri::async_runtime::spawn_blocking(move || {
        account::verify_sms(&phone, &code, password.as_deref(), &captcha_token)
    })
    .await
    .map_err(Problem::failed)?
    .map_err(|e| Problem::failed(format!("{e:#}")))?;
    let app_c = app.clone();
    let state_for_activation = st.clone();
    let _ = tauri::async_runtime::spawn_blocking(move || {
        activate_after_account_login(&app_c, &state_for_activation, &previous_user)
    })
    .await;
    Ok(st)
}

#[tauri::command]
async fn auth_login_password(
    app: AppHandle,
    phone: String,
    password: String,
    captcha_token: String,
) -> Result<account::AccountState, Problem> {
    let _scope_guard = ACCOUNT_SYNC_GATE.lock().await;
    let previous_user = account::load_state().user_id;
    let st = tauri::async_runtime::spawn_blocking(move || {
        account::login_password(&phone, &password, &captcha_token)
    })
    .await
    .map_err(Problem::failed)?
    .map_err(|e| Problem::failed(format!("{e:#}")))?;
    let app_c = app.clone();
    let state_for_activation = st.clone();
    let _ = tauri::async_runtime::spawn_blocking(move || {
        activate_after_account_login(&app_c, &state_for_activation, &previous_user)
    })
    .await;
    Ok(st)
}

#[tauri::command]
async fn auth_reset_password(
    app: AppHandle,
    phone: String,
    code: String,
    password: String,
    captcha_token: String,
) -> Result<account::AccountState, Problem> {
    let _scope_guard = ACCOUNT_SYNC_GATE.lock().await;
    let previous_user = account::load_state().user_id;
    let st = tauri::async_runtime::spawn_blocking(move || {
        account::reset_password(&phone, &code, &password, &captcha_token)
    })
    .await
    .map_err(Problem::failed)?
    .map_err(|e| Problem::failed(format!("{e:#}")))?;
    let app_c = app.clone();
    let state_for_activation = st.clone();
    let _ = tauri::async_runtime::spawn_blocking(move || {
        activate_after_account_login(&app_c, &state_for_activation, &previous_user)
    })
    .await;
    Ok(st)
}

#[tauri::command]
async fn auth_set_password(
    app: AppHandle,
    password: String,
    current_password: Option<String>,
) -> Result<account::AccountState, Problem> {
    let res = tauri::async_runtime::spawn_blocking(move || {
        account::set_password(&password, current_password.as_deref())
    })
    .await
    .map_err(Problem::failed)?;
    match res {
        Ok(st) => {
            let _ = app.emit_to(CONSOLE, "auth-changed", &st);
            Ok(st)
        }
        Err(e) => {
            let msg = format!("{e:#}");
            if msg.contains("AUTH:not_allowed")
                || msg.contains("AUTH:user_disabled")
                || msg.contains("AUTH:unauthorized")
            {
                let st = account::AccountState::logged_out(Some(msg.clone()));
                deactivate_authenticated_services(&app, &st);
            }
            Err(Problem::failed(msg))
        }
    }
}

#[tauri::command]
async fn auth_qr_create(device_name: Option<String>) -> Result<account::QrCreateResult, Problem> {
    let name = device_name
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| sysinfo::host_identity().0);
    tauri::async_runtime::spawn_blocking(move || account::qr_create(&name))
        .await
        .map_err(Problem::failed)?
        .map_err(|e| Problem::failed(format!("{e:#}")))
}

#[tauri::command]
fn auth_qr_cancel(qr_id: String) {
    account::qr_cancel(&qr_id);
}

#[tauri::command]
async fn auth_qr_scan(qr_id: String) -> Result<account::QrScanResult, Problem> {
    tauri::async_runtime::spawn_blocking(move || account::qr_scan(&qr_id))
        .await
        .map_err(Problem::failed)?
        .map_err(|e| Problem::failed(format!("{e:#}")))
}

#[tauri::command]
async fn auth_qr_confirm(qr_id: String, approve: bool) -> Result<String, Problem> {
    tauri::async_runtime::spawn_blocking(move || account::qr_confirm(&qr_id, approve))
        .await
        .map_err(Problem::failed)?
        .map_err(|e| Problem::failed(format!("{e:#}")))
}

#[tauri::command]
async fn auth_qr_poll(
    app: AppHandle,
    qr_id: String,
) -> Result<account::QrPollResult, Problem> {
    let _scope_guard = ACCOUNT_SYNC_GATE.lock().await;
    let previous_user = account::load_state().user_id;
    let res = tauri::async_runtime::spawn_blocking(move || account::qr_poll(&qr_id))
        .await
        .map_err(Problem::failed)?
        .map_err(|e| Problem::failed(format!("{e:#}")))?;
    if res.status == "approved" {
        // Return the verified account state to the WebView immediately. On iOS,
        // controller identity and Keychain work can block while the native
        // login flow is waiting for this IPC call to finish. The session has
        // already been written by `account::qr_poll`, so service activation is
        // safe to continue in the blocking pool after the response is sent.
        let app_c = app.clone();
        if let Some(state) = res.account.clone() {
            let _ = tauri::async_runtime::spawn_blocking(move || {
                activate_after_account_login(&app_c, &state, &previous_user)
            });
        }
    }
    Ok(res)
}

#[tauri::command]
async fn auth_sessions(app: AppHandle) -> Result<account::SessionListResult, Problem> {
    let res = tauri::async_runtime::spawn_blocking(account::list_sessions)
        .await
        .map_err(Problem::failed)?;
    match res {
        Ok(list) => Ok(list),
        Err(e) => {
            let msg = format!("{e:#}");
            check_sync_auth_revoke(&app, &msg);
            Err(Problem::failed(msg))
        }
    }
}

#[tauri::command]
async fn auth_revoke_session(
    app: AppHandle,
    session_id: String,
) -> Result<account::SessionListResult, Problem> {
    let res = tauri::async_runtime::spawn_blocking(move || account::revoke_session(&session_id))
        .await
        .map_err(Problem::failed)?;
    match res {
        Ok(list) => Ok(list),
        Err(e) => {
            let msg = format!("{e:#}");
            check_sync_auth_revoke(&app, &msg);
            Err(Problem::failed(msg))
        }
    }
}

#[tauri::command]
async fn auth_revoke_other_sessions(app: AppHandle) -> Result<account::SessionListResult, Problem> {
    let res = tauri::async_runtime::spawn_blocking(account::revoke_other_sessions)
        .await
        .map_err(Problem::failed)?;
    match res {
        Ok(list) => Ok(list),
        Err(e) => {
            let msg = format!("{e:#}");
            check_sync_auth_revoke(&app, &msg);
            Err(Problem::failed(msg))
        }
    }
}

#[tauri::command]
async fn auth_logout(app: AppHandle) -> account::AccountState {
    let _scope_guard = ACCOUNT_SYNC_GATE.lock().await;
    let st = tauri::async_runtime::spawn_blocking(account::logout)
        .await
        .unwrap_or_else(|_| account::AccountState::logged_out(None));
    let app_c = app.clone();
    let st_c = st.clone();
    let _ = tauri::async_runtime::spawn_blocking(move || deactivate_authenticated_services(&app_c, &st_c)).await;
    st
}

#[tauri::command]
async fn auth_switch_saved_account(
    app: AppHandle,
    user_id: String,
) -> Result<account::AccountState, Problem> {
    let _scope_guard = ACCOUNT_SYNC_GATE.lock().await;
    let state = tauri::async_runtime::spawn_blocking(move || account::switch_saved_account(&user_id))
        .await
        .map_err(Problem::failed)?
        .map_err(|error| Problem::failed(format!("{error:#}")))?;
    let app_handle = app.clone();
    let state_for_restart = state.clone();
    tauri::async_runtime::spawn_blocking(move || {
        deactivate_authenticated_services(&app_handle, &state_for_restart);
        activate_authenticated_services(&app_handle);
    })
    .await
    .map_err(Problem::failed)?;
    Ok(state)
}

fn check_sync_auth_revoke(app: &AppHandle, err_msg: &str) {
    if account::is_authenticated_local() {
        return;
    }
    if err_msg.contains("AUTH:not_allowed")
        || err_msg.contains("AUTH:user_disabled")
        || err_msg.contains("AUTH:session_revoked")
        || err_msg.contains("AUTH:unauthorized")
    {
        let st = account::AccountState::logged_out(Some(err_msg.to_string()));
        deactivate_authenticated_services(app, &st);
    }
}

fn sync_config_for(expected_user_id: Option<&str>) -> Result<webdav::WebDavConfig, Problem> {
    webdav::ensure_current_account_scope(expected_user_id).map_err(Problem::failed)?;
    let cfg = webdav::load_config();
    if cfg.account_scope.as_deref() != expected_user_id {
        return Err(Problem::failed("AUTH:account_changed"));
    }
    Ok(cfg)
}

#[tauri::command]
async fn webdav_load_config(expected_user_id: Option<String>) -> Result<webdav::WebDavConfig, Problem> {
    let _scope_guard = ACCOUNT_SYNC_GATE.lock().await;
    tauri::async_runtime::spawn_blocking(move || sync_config_for(expected_user_id.as_deref()))
        .await
        .map_err(Problem::failed)?
}

#[tauri::command]
async fn webdav_save_config(
    mut config: webdav::WebDavConfig,
    expected_user_id: Option<String>,
) -> Result<webdav::WebDavConfig, Problem> {
    let _scope_guard = ACCOUNT_SYNC_GATE.lock().await;
    let existing = sync_config_for(expected_user_id.as_deref())?;
    tauri::async_runtime::spawn_blocking(move || {
        // A settings panel may have stayed open while a background sync finished.
        // Only preferences belong to that panel, never identity or sync metadata.
        config.account_scope = existing.account_scope;
        config.profile_id = existing.profile_id;
        config.deleted_devices = existing.deleted_devices;
        config.cached_peer_direct_addrs = existing.cached_peer_direct_addrs;
        config.last_sync_at = existing.last_sync_at;
        config.last_sync_status = existing.last_sync_status;
        webdav::save_config(&config)?;
        Ok::<_, anyhow::Error>(webdav::load_config())
    })
    .await
    .map_err(Problem::failed)?
    .map_err(|e| Problem::failed(format!("{e:#}")))
}

#[tauri::command]
async fn webdav_test(
    app: AppHandle,
    mut config: webdav::WebDavConfig,
    expected_user_id: Option<String>,
) -> Result<webdav::WebDavTestResult, Problem> {
    let existing = webdav_load_config(expected_user_id.clone()).await?;
    config.account_scope = existing.account_scope;
    config.profile_id = existing.profile_id;
    let res = tauri::async_runtime::spawn_blocking(move || webdav::test_connection(&config))
    .await
    .map_err(Problem::failed)?;
    webdav::ensure_current_account_scope(expected_user_id.as_deref()).map_err(Problem::failed)?;
    res.map_err(|e| {
        let msg = format!("{e:#}");
        check_sync_auth_revoke(&app, &msg);
        Problem::failed(msg)
    })
}

#[tauri::command]
async fn webdav_backup(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
    frontend: webdav::FrontendPrefs,
    expected_user_id: Option<String>,
) -> Result<webdav::SyncActionResult, Problem> {
    let _scope_guard = ACCOUNT_SYNC_GATE.lock().await;
    let cfg = sync_config_for(expected_user_id.as_deref())?;
    let host_code = current_host_code_str(&state);
    let account_scope = cfg.account_scope.clone();
    let devices_scope = account_scope.clone();
    let res = tauri::async_runtime::spawn_blocking(move || {
        webdav::with_sync_lock(|| {
            let local_devices = match devices_scope.as_deref() {
                Some(user_id) => devices::load_for_account(user_id),
                None => devices::load(),
            };
            webdav::backup_now(&cfg, &local_devices, host_code, &frontend)
        })
    })
    .await
    .map_err(Problem::failed)?;
    let result = res.map_err(|e| {
        let msg = format!("{e:#}");
        check_sync_auth_revoke(&app, &msg);
        Problem::failed(msg)
    })?;
    webdav::ensure_current_account_scope(account_scope.as_deref())
        .map_err(|error| Problem::failed(format!("{error:#}")))?;
    Ok(result)
}

async fn apply_webdav_result(
    app: &AppHandle,
    state: &tauri::State<'_, AppState>,
    res: &webdav::SyncActionResult,
    account_user_id: Option<&str>,
    language_revision: u64,
) -> Result<(), Problem> {
    if let Some(devs) = &res.applied_devices {
        devices_save_inner(state.clone(), devs.clone(), account_user_id.map(str::to_owned)).await?;
    }
    if let Some(srv) = &res.applied_server
        && !config::addresses_locked()
    {
        if !srv.servers.is_empty() {
            let (local_profiles, local_active) = config::server_profiles();
            let mut merged = local_profiles.clone();
            for remote in &srv.servers {
                let Ok(addr) = airhand_link::invite::normalize_addr(&remote.addr) else {
                    continue;
                };
                let fp = airhand_link::invite::normalize_fingerprint(&remote.fp).unwrap_or_default();
                let name = airhand_link::invite::sanitize_name(&remote.name)
                    .unwrap_or_else(|| addr.clone());
                if let Some(existing) = merged.iter_mut().find(|p| p.addr == addr) {
                    existing.name = name;
                    if !fp.is_empty() {
                        existing.fp = fp;
                    }
                } else {
                    merged.push(config::ServerProfile { name, addr, fp });
                }
            }
            let next_active = if !srv.active_server.trim().is_empty() {
                airhand_link::invite::normalize_addr(&srv.active_server).unwrap_or(local_active.clone())
            } else if !srv.server.trim().is_empty() {
                airhand_link::invite::normalize_addr(&srv.server).unwrap_or(local_active.clone())
            } else {
                local_active.clone()
            };
            if merged != local_profiles || next_active != local_active {
                save_servers(state.clone(), merged, next_active).await?;
            }
        } else if !srv.server.trim().is_empty() {
            let (cur_srv, cur_fp) = config::server_config();
            let norm_srv = airhand_link::invite::normalize_addr(&srv.server).unwrap_or_default();
            let norm_fp = airhand_link::invite::normalize_fingerprint(&srv.fingerprint).unwrap_or_default();
            if !norm_srv.is_empty() && (norm_srv != cur_srv || norm_fp != cur_fp) {
                save_server(state.clone(), norm_srv, norm_fp).await?;
            }
        }
    }
    if let Some(desk) = res.applied_desktop.as_ref().and_then(|v| v.as_object()) {
        if let Some(lang_str) = desk.get("language").and_then(|v| v.as_str()) {
            let lang = match lang_str {
                "en" => Some(Lang::En),
                "zh" => Some(Lang::Zh),
                _ => None,
            };
            if let Some(l) = lang {
                set_synced_lang(app, l, language_revision).await?;
            }
        }
        #[cfg(not(target_os = "ios"))]
        if let Some(lock_on_end) = desk.get("lockOnEnd").and_then(|v| v.as_bool()) {
            if let Some(h) = &state.services.lock().unwrap().host {
                h.set_lock_on_end(&state.hub, lock_on_end);
            }
        }
        #[cfg(not(target_os = "ios"))]
        if let Some(prevent_sleep) = desk.get("preventSleep").and_then(|v| v.as_bool()) {
            if let Some(h) = &state.services.lock().unwrap().host {
                h.set_prevent_sleep(&state.hub, prevent_sleep);
            }
        }
        #[cfg(not(target_os = "ios"))]
        {
            let chan = desk
                .get("updateChannel")
                .and_then(|v| serde_json::from_value::<update::Channel>(v.clone()).ok());
            let auto_check = desk.get("checkUpdates").and_then(|v| v.as_bool());
            if chan.is_some() || auto_check.is_some() {
                set_update_prefs(app, chan, auto_check);
            }
        }
    }
    Ok(())
}

#[tauri::command]
async fn webdav_restore(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
    selection: webdav::SyncSelection,
    frontend: webdav::FrontendPrefs,
    expected_user_id: Option<String>,
) -> Result<webdav::SyncActionResult, Problem> {
    let language_revision = LANGUAGE_PREFERENCE_REVISION.load(Ordering::Acquire);
    let _scope_guard = ACCOUNT_SYNC_GATE.lock().await;
    let cfg = sync_config_for(expected_user_id.as_deref())?;
    let host_code = current_host_code_str(&state);
    let account_scope = cfg.account_scope.clone();
    let devices_scope = account_scope.clone();
    let res = tauri::async_runtime::spawn_blocking(move || {
        webdav::with_sync_lock(|| {
            let local_devices = match devices_scope.as_deref() {
                Some(user_id) => devices::load_for_account(user_id),
                None => devices::load(),
            };
            webdav::pull_or_sync(&cfg, &selection, &local_devices, host_code, &frontend, false)
        })
    })
    .await
    .map_err(Problem::failed)?
    .map_err(|e| {
        let msg = format!("{e:#}");
        check_sync_auth_revoke(&app, &msg);
        Problem::failed(msg)
    })?;
    webdav::ensure_current_account_scope(account_scope.as_deref())
        .map_err(|error| Problem::failed(format!("{error:#}")))?;
    apply_webdav_result(
        &app,
        &state,
        &res,
        account_scope.as_deref(),
        language_revision,
    )
    .await?;
    Ok(res)
}

#[tauri::command]
async fn webdav_sync(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
    selection: webdav::SyncSelection,
    frontend: webdav::FrontendPrefs,
    expected_user_id: Option<String>,
) -> Result<webdav::SyncActionResult, Problem> {
    let language_revision = LANGUAGE_PREFERENCE_REVISION.load(Ordering::Acquire);
    let _scope_guard = ACCOUNT_SYNC_GATE.lock().await;
    let cfg = sync_config_for(expected_user_id.as_deref())?;
    let host_code = current_host_code_str(&state);
    let account_scope = cfg.account_scope.clone();
    let devices_scope = account_scope.clone();
    let res = tauri::async_runtime::spawn_blocking(move || {
        webdav::with_sync_lock(|| {
            let local_devices = match devices_scope.as_deref() {
                Some(user_id) => devices::load_for_account(user_id),
                None => devices::load(),
            };
            webdav::pull_or_sync(&cfg, &selection, &local_devices, host_code, &frontend, true)
        })
    })
    .await
    .map_err(Problem::failed)?
    .map_err(|e| {
        let msg = format!("{e:#}");
        check_sync_auth_revoke(&app, &msg);
        Problem::failed(msg)
    })?;
    webdav::ensure_current_account_scope(account_scope.as_deref())
        .map_err(|error| Problem::failed(format!("{error:#}")))?;
    apply_webdav_result(
        &app,
        &state,
        &res,
        account_scope.as_deref(),
        language_revision,
    )
    .await?;
    Ok(res)
}

#[tauri::command]
async fn webdav_pull_remote(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
    frontend: webdav::FrontendPrefs,
    expected_user_id: Option<String>,
) -> Result<webdav::SyncActionResult, Problem> {
    let language_revision = LANGUAGE_PREFERENCE_REVISION.load(Ordering::Acquire);
    let _scope_guard = ACCOUNT_SYNC_GATE.lock().await;
    let cfg = sync_config_for(expected_user_id.as_deref())?;
    let host_code = current_host_code_str(&state);
    let account_scope = cfg.account_scope.clone();
    let devices_scope = account_scope.clone();
    let selection = webdav::SyncSelection {
        source_profile: webdav::SOURCE_ALL.to_owned(),
        sync_devices: cfg.sync_devices,
        sync_server: false,
        sync_settings: cfg.sync_settings,
        backup_file: None,
    };
    let res = tauri::async_runtime::spawn_blocking(move || {
        webdav::with_sync_lock(|| {
            let local_devices = match devices_scope.as_deref() {
                Some(user_id) => devices::load_for_account(user_id),
                None => devices::load(),
            };
            webdav::pull_remote_changes(&cfg, &selection, &local_devices, host_code, &frontend)
        })
    })
    .await
    .map_err(Problem::failed)?
    .map_err(|error| {
        let message = format!("{error:#}");
        check_sync_auth_revoke(&app, &message);
        Problem::failed(message)
    })?;
    webdav::ensure_current_account_scope(account_scope.as_deref())
        .map_err(|error| Problem::failed(format!("{error:#}")))?;
    apply_webdav_result(
        &app,
        &state,
        &res,
        account_scope.as_deref(),
        language_revision,
    )
    .await?;
    Ok(res)
}

#[tauri::command]
async fn webdav_watch(
    app: AppHandle,
    revision: Option<String>,
    expected_user_id: Option<String>,
) -> Result<webdav::RepoWatchSnapshot, Problem> {
    // Capture the authenticated account, then release the gate for the long poll.
    let cfg = webdav_load_config(expected_user_id).await?;
    tauri::async_runtime::spawn_blocking(move || {
        webdav::watch_account_repo(&cfg, revision.as_deref())
    })
    .await
    .map_err(Problem::failed)?
    .map_err(|error| {
        let message = format!("{error:#}");
        check_sync_auth_revoke(&app, &message);
        Problem::failed(message)
    })
}

// ───────────────────────────── 入口 ─────────────────────────────

#[cfg(not(target_os = "ios"))]
pub fn run() {
    if config::auth_required() {
        airhand_link::account_pairing::require_account();
    }
    // Windows：系统服务（--agent）以登录用户身份拉起的轻量 ConPTY 代理子进程（见 host::term::pty_helper_cli）
    #[cfg(windows)]
    if let Some(code) = host::term::pty_helper_cli() {
        std::process::exit(code);
    }
    // Windows：安装程序给卸载程序的环境变量不往下传（见 winsvc::forget_installer_env）
    #[cfg(windows)]
    winsvc::forget_installer_env();
    // Windows：安装包和服务管理器用的命令行（--install、--service、--agent……）
    #[cfg(windows)]
    if let Some(code) = winsvc::cli() {
        std::process::exit(code);
    }
    // macOS：被控端起来看、换补屏的虚拟显示器的模式的子进程（见 host::virtual_display）
    #[cfg(target_os = "macos")]
    if let Some(code) = host::virtual_display::cli() {
        std::process::exit(code);
    }
    if config::auth_required() {
        airhand_link::account_pairing::register_refresher(Some(std::sync::Arc::new(|| {
            let _ = account::verify_session();
        })));
    }
    init_logging();
    // Windows：为所有用户安装的 Airhand 由系统服务运行被控端；仅为当前用户安装的（没有系统服务）和调试构建直接运行时
    // 一样，被控端在本进程里运行。发布版没有安装时不能运行，提示运行安装程序
    #[cfg(windows)]
    let service_mode = winsvc::installed_here();
    #[cfg(windows)]
    let user_install = !service_mode && winsvc::user::installed_here();
    #[cfg(all(windows, not(debug_assertions)))]
    if !service_mode && !user_install {
        winsvc::show_not_installed();
        return;
    }
    // 这台电脑（被别的用户）为所有用户安装了 Airhand：被控端在它的系统服务里运行，仅为当前用户安装的这一份让开
    // （否则两个被控端同时运行）。在占用单实例之前检查：登录时两份一起启动的话，不能挡住为所有用户安装的那份托盘
    #[cfg(windows)]
    if user_install && winsvc::service_present() {
        winsvc::user::step_aside();
        return;
    }
    // 被控端在本进程里运行：双显卡电脑上桌面复制要找对显卡，在用到 DXGI 之前（见 host::capture::ignore_gpu_preference）
    #[cfg(windows)]
    if !service_mode {
        host::capture::ignore_gpu_preference();
    }
    #[cfg(not(windows))]
    let service_mode = false;
    // 自动更新：这一份是怎么装的，决定能不能自己装新版本（见 update::Target）
    #[cfg(windows)]
    let update_target = update::Target::detect(service_mode, user_install);
    #[cfg(not(windows))]
    let update_target = update::Target::detect(service_mode, false);
    let wait_prev = std::env::args().any(|a| a == "--wait-prev");
    let Some(instance) = (if wait_prev {
        single_instance::acquire_with_wait(Duration::from_secs(10))
    } else {
        single_instance::acquire()
    }) else {
        // 已经有一个实例在运行（托盘里），直接退出
        return;
    };
    // 配置文件由本进程维护（Windows 安装版由服务里的被控端维护，见 winsvc::agent）：
    // 不存在时按默认配置生成，运行中被删掉了也会重新生成
    if !service_mode {
        if let Err(e) = config::ensure_file() {
            warn!("can't create the configuration file: {e:#}");
        }
        config::keep_file();
    }
    // 仅为当前用户安装：按 config.toml 设置登录时自动启动（手动改过配置文件的话以文件为准，也顺带更新程序的位置）
    #[cfg(windows)]
    let user_autostart = user_install.then(|| {
        let on = config::settings().autostart;
        if let Err(e) = winsvc::user::apply_autostart(on) {
            warn!("can't apply the autostart setting: {e:#}");
        }
        on
    });
    enable_dpi_awareness();
    // 先清理上次残留的目录，再创建本次的（同一个前缀）
    ephemeral::sweep_stale();
    #[cfg(target_os = "macos")]
    if let Err(e) = host::mic::cleanup_stale() {
        warn!("removing a stale virtual microphone: {e}");
    }
    #[cfg(target_os = "linux")]
    ephemeral::isolate_caches();
    // Linux：上次被强制结束时留下的剪贴板文件挂载点（FUSE）
    #[cfg(target_os = "linux")]
    clipfiles::linux::sweep_stale();

    let hub = status::new_hub();
    hub.send_modify(|s| s.update = update::initial(&update_target));
    #[cfg(windows)]
    hub.send_modify(|s| s.user_autostart = user_autostart);
    #[cfg(target_os = "macos")]
    clipfiles::macos::init(&hub);
    #[cfg(target_os = "macos")]
    awdl::init(&hub);
    let app = tauri::Builder::default()
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, _shortcut, event| {
                    if event.state == tauri_plugin_global_shortcut::ShortcutState::Pressed
                        && account::is_authenticated_local()
                        && let Err(e) = scandrop::toggle_window(app)
                    {
                        warn!("ScanDrop hotkey toggle failed: {e:#}");
                    }
                })
                .build(),
        )
        .manage(AppState {
            hub: hub.clone(),
            services: Mutex::default(),
            host_code: HostCode::default(),
            console_opening: AtomicBool::new(false),
            console_size: Default::default(),
            webview_dirs: Mutex::default(),
            service_mode,
            console: Default::default(),
            updater: Default::default(),
            server_gen: tokio::sync::watch::Sender::new(0),
            open_server_panel: AtomicBool::new(false),
            open_host_qr: AtomicBool::new(false),
            #[cfg(windows)]
            single_instance: Mutex::new(None),
        })
        // 控制台的麦克风（把本机的麦克风发给对方，见 client/src/lib/mic.ts）：用户在连接里打开了才会用到，
        // 直接允许，不再弹 WebView 自己的询问（控制台的数据目录是临时的，不然每次打开控制台都要问一遍）
        .on_permission_request(|_, kind| match kind {
            PermissionKind::Microphone => PermissionResponse::Allow,
            _ => PermissionResponse::Default,
        })
        .invoke_handler(tauri::generate_handler![
            console_url,
            set_language,
            set_theme_mode,
            clipboard_text,
            set_fullscreen,
            window_fullscreen,
            warp_pointer,
            popout_set_fullscreen,
            popout_fullscreen,
            popout_focus,
            popout_close,
            switch_to_host,
            devices_load,
            #[cfg(any(windows, target_os = "macos"))]
            unlock_vault::saved_device_unlock,
            devices_save,
            save_server,
            save_servers,
            parse_server_invite,
            format_server_invite,
            render_invite_qr_svg,
            take_open_server_panel,
            take_open_host_qr,
            host_share_info,
            update_status,
            update_check,
            update_install,
            update_open_page,
            update_set_channel,
            update_set_auto_check,
            scandrop_state,
            scandrop_decide_download,
            scandrop_ensure_room,
            scandrop_join_room,
            peer_direct_hints,
            auth_state,
            auth_verify,
            auth_captcha_challenge,
            auth_captcha_verify,
            auth_send_sms,
            auth_verify_sms,
            auth_login_password,
            auth_reset_password,
            auth_set_password,
            auth_qr_create,
            auth_qr_poll,
            auth_qr_cancel,
            auth_qr_scan,
            auth_qr_confirm,
            auth_sessions,
            auth_revoke_session,
            auth_revoke_other_sessions,
            auth_logout,
            auth_switch_saved_account,
            scandrop_set_compact,
            scandrop_open_window,
            scandrop_close_window,
            scandrop_set_float_enabled,
            scandrop_save_settings,
            scandrop_set_auto_send,
            scandrop_refresh_clipboard,
            scandrop_send_clipboard,
            scandrop_send_text,
            scandrop_send_blob,
            scandrop_send_files,
            scandrop_clear_records,
            scandrop_remove_record,
            scandrop_refresh,
            scandrop_open_folder,
            scandrop_open_file,
            scandrop_open_url,
            scandrop_copy_record,
            scandrop_p2p_attach,
            scandrop_rtc_signal,
            scandrop_p2p_state,
            scandrop_p2p_text,
            scandrop_p2p_binary,
            webdav_load_config,
            webdav_save_config,
            ssh::ssh_connect,
            ssh::ssh_input,
            ssh::ssh_resize,
            ssh::ssh_close,
            ssh::ssh_sftp,
            ssh::ssh_exec_quick,
            ssh::ssh_power,
            ssh::ssh_classify_network,
            ssh::ssh_discover_tailscale,
            ssh::ssh_probe_targets,
            ssh::ssh_list_hosts,
            ssh::ssh_save_host,
            ssh::ssh_delete_host,
            ssh::ssh_import_hosts,
            webdav_test,
            webdav_backup,
            webdav_restore,
            webdav_sync,
            webdav_pull_remote,
            webdav_watch,
            tray_state,
            tray_action,
            export_share_config,
            import_share_config,
        ])
        .setup(move |app| {
            let handle = app.handle().clone();
            scandrop::register_app(&handle);
            scandrop::refresh_account_room();
            if tray::available() {
                tray::create(&handle)?;
            }
            #[cfg(target_os = "linux")]
            exit_on_signals(handle.clone());
            // Windows：安装包升级、卸载这一份 Airhand 时让托盘退出（见 winsvc::watch_quit）
            #[cfg(windows)]
            {
                let h = handle.clone();
                winsvc::watch_quit(move || h.exit(0));
            }
            // 私有版强制登录门禁：未登录时不启动被控端与服务，并自动弹出主窗口展示登录页；已登录时启动服务并异步向后端核验白名单
            if account::is_authenticated_local() {
                let hosting = if service_mode {
                    start_service_link(&handle, &hub)
                } else {
                    let code = app.state::<AppState>().host_code.clone();
                    Hosting::InProcess(HostService::start(hub.clone(), code))
                };
                app.state::<AppState>().services.lock().unwrap().host = Some(hosting);
            } else {
                open_console(&handle);
            }
            start_account_verification(&handle);
            register_drop_hooks(&handle);
            drop_sink::spawn_temp_cleanup();
            let drop_cfg = config::drop_settings();
            if drop_cfg.scandrop_float_enabled {
                register_scandrop_hotkey(&handle, &drop_cfg.scandrop_hotkey);
            }
            // 自动更新：macOS / Linux 换好了新版本之后退出（重新打开已经安排好了）；
            // Windows 由安装包停下这一份、装好后重新打开托盘
            let h = handle.clone();
            if let Some(u) = update::start(hub.clone(), update_target, move || h.exit(0)) {
                let _ = app.state::<AppState>().updater.set(u);
            }
            // 仅调试构建：方便开发时直接进入控制端
            let dev_controller =
                cfg!(debug_assertions) && std::env::var_os("AIRHAND_DEV_CONTROLLER").is_some();
            if dev_controller {
                set_mode(&handle, Mode::Controller);
            }
            #[cfg(target_os = "macos")]
            {
                watch_permissions(hub.clone());
                login_item_startup(hub.clone());
            }

            // 状态变化时刷新托盘；语言事件在更新语言状态时直接发送
            let mut rx = hub.subscribe();
            tauri::async_runtime::spawn(async move {
                let mut update = None;
                let mut last_tray: Option<TraySnapshot> = None;
                loop {
                    let st = rx.borrow_and_update().clone();
                    tray::refresh(&handle, &st);
                    let st_for_snap = st.clone();
                    let tray_snap = tauri::async_runtime::spawn_blocking(move || build_tray_snapshot(&st_for_snap))
                        .await
                        .unwrap_or_else(|_| build_tray_snapshot(&st));
                    if last_tray.as_ref() != Some(&tray_snap) {
                        let controllers_changed = last_tray.as_ref().is_none_or(|prev| {
                            prev.controller_count != tray_snap.controller_count
                                || prev.controller_names != tray_snap.controller_names
                        });
                        let new_approval = tray_snap.pending_approvals.iter().any(|request| {
                            last_tray.as_ref().is_none_or(|last| {
                                !last.pending_approvals.iter().any(|r| r.id == request.id)
                            })
                        });
                        if new_approval { open_console(&handle); }
                        let _ = handle.emit_to(CONSOLE, "tray-state", &tray_snap);
                        last_tray = Some(tray_snap);
                        if controllers_changed {
                            scandrop::notify_records_changed();
                        }
                    }
                    if update.as_ref() != Some(&st.update) {
                        let _ = handle.emit_to(CONSOLE, "update-changed", &st.update);
                        update = Some(st.update);
                    }
                    if rx.changed().await.is_err() {
                        break;
                    }
                }
            });
            Ok(())
        })
        .on_window_event(|window, event| {
            match event {
                WindowEvent::Resized(size) if window.label() == CONSOLE => {
                    window_size::resized(window, *size);
                }
                WindowEvent::Destroyed => {
                    scandrop::release_p2p_window(window.app_handle(), window.label());
                    if window.label() == CONSOLE {
                        on_console_destroyed(window.app_handle());
                    }
                }
                _ => {}
            }
        })
        .build(tauri::generate_context!())
        .expect("can't initialize Tauri");
    // 单实例一直占到进程退出（或 RunEvent::Exit 开头立即释放，避免清理临时目录阻塞升级重启）。
    // 仅为当前用户安装时，如果运行中别的用户为所有用户安装了 Airhand，watch_service_installed 会提前从 AppState 取出释放
    #[cfg(not(windows))]
    let mut instance = Some(instance);
    #[cfg(windows)]
    {
        *app.state::<AppState>().single_instance.lock().unwrap() = Some(instance);
    }
    #[cfg(windows)]
    if user_install {
        watch_service_installed(app.handle().clone());
    }
    // macOS：和其它平台一样启动后只有托盘（菜单栏）图标，程序坞里没有图标；打开控制台时才显示。
    // 打包的 .app 在 Info.plist 里声明了 LSUIElement，这里是给直接运行的可执行文件用的
    #[cfg(target_os = "macos")]
    let app = {
        let mut app = app;
        app.set_activation_policy(tauri::ActivationPolicy::Accessory);
        app
    };

    app.run(move |app, event| match event {
        #[cfg(target_os = "macos")]
        RunEvent::Ready if !login_item::launched_at_login() => set_mode(app, Mode::Controller),
        #[cfg(target_os = "macos")]
        RunEvent::Reopen { .. } => set_mode(app, Mode::Controller),
        // 托盘程序：关闭所有窗口时不退出
        RunEvent::ExitRequested {
            code: None, api, ..
        } => api.prevent_exit(),
        RunEvent::Exit => {
            window_size::save(app);
            EXITING.store(true, Ordering::Release);
            let state = app.state::<AppState>();
            // 先释放单实例互斥量，再清理 WebView2 临时目录（最多耗时数秒），防止升级后拉起的新实例误判重复退出
            #[cfg(windows)]
            drop(state.single_instance.lock().unwrap().take());
            // The Mach port belongs to this event loop thread.
            #[cfg(not(windows))]
            drop(instance.take());
            {
                let mut sv = state.services.lock().unwrap();
                sv.host = None;
                sv.controller = None;
            }
            // 还有远程控制就当它结束了：先锁屏（见 host::ending），
            // 再让虚拟显示器恢复原样（被控端在本进程里运行时；没用过它就什么也不做）
            host::ending::shutdown();
            host::virtual_display::shutdown();
            popout::close_all(app);
            scandrop::shutdown(app);
            if let Some(w) = app.get_webview_window(CONSOLE) {
                let _ = w.destroy();
            }
            let dirs: Vec<PathBuf> = std::mem::take(&mut *state.webview_dirs.lock().unwrap());
            for d in dirs {
                ephemeral::remove_with_retry(&d, Duration::from_secs(3));
            }
            #[cfg(target_os = "macos")]
            if let Err(e) = clipfiles::macos::shutdown() {
                warn!("cleaning up received files: {e}");
            }
            #[cfg(any(target_os = "macos", target_os = "linux"))]
            if let Err(e) = host::mic::shutdown() {
                warn!("stopping the virtual microphone: {e}");
            }
            // Linux：对方复制的文件所在的 FUSE 文件系统。挂载在静态变量里，退出时不会自己卸
            #[cfg(target_os = "linux")]
            clipfiles::linux::shutdown();
            // Linux：托盘图标、GStreamer 缓存所在的目录（内存盘 XDG_RUNTIME_DIR 里），退出时删掉
            #[cfg(target_os = "linux")]
            ephemeral::remove_with_retry(&ephemeral::process_dir(), Duration::from_secs(1));
        }
        _ => {}
    });
}

#[cfg(not(target_os = "ios"))]
/// Windows 安装版：被控端在系统服务里运行。打开 Airhand 时服务没有运行就启动它；服务停止后托盘也退出。
#[cfg(windows)]
fn start_service_link(app: &AppHandle, hub: &StatusHub) -> Hosting {
    hub.send_modify(|s| {
        s.service = Some(status::ServiceStatus {
            connected: false,
            running: false,
            elsewhere: false,
            autostart: config::settings().autostart,
        })
    });
    std::thread::spawn(|| {
        if let Err(e) = winsvc::start() {
            warn!("can't start the Airhand service: {e:#}");
        }
    });
    // 剪贴板里的文件：替服务里的被控端（SYSTEM）放进剪贴板、以登录的用户的身份读文件（见 winsvc::clip）
    // 任务一直跑到进程退出（不等它）
    drop(winsvc::clip::start_tray());
    let app = app.clone();
    Hosting::Service(winsvc::ipc::AgentLink::start(hub.clone(), move || {
        app.exit(0)
    }))
}

/// Windows 仅为当前用户安装：每隔一会儿看看这台电脑是不是（被别的用户）为所有用户安装了 Airhand。
/// 装了的话这一份让开（不能两个被控端同时运行），先把占着的、看得到的东西都放掉，再问用户要不要卸载这一份，然后退出：
/// * 停下本进程里的被控端和控制端，不再写配置文件；
/// * 关掉控制台、弹出窗口，拿掉托盘图标：被控端停了，菜单里的控制码、连接状态都不对了；
/// * 放开单实例（`instance`）：问的时候为所有用户安装的那份托盘就能打开了（例如那边安装程序的完成页上点"运行 Airhand"）
#[cfg(windows)]
fn watch_service_installed(app: AppHandle) {
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(Duration::from_secs(15));
            if winsvc::service_present() {
                break;
            }
        }
        info!("Airhand got installed for all users, this copy steps aside");
        // 关掉控制台时不要切回被控端（见 on_console_destroyed）
        EXITING.store(true, Ordering::Release);
        {
            let state = app.state::<AppState>();
            let mut sv = state.services.lock().unwrap();
            sv.host = None;
            sv.controller = None;
        }
        config::freeze();
        // 窗口和托盘图标要在主线程上关，关完了再往下走（主线程卡住的话最多等几秒）
        let (closed, wait) = std::sync::mpsc::channel();
        let handle = app.clone();
        let _ = app.run_on_main_thread(move || {
            popout::close_all(&handle);
            scandrop::shutdown(&handle);
            if let Some(w) = handle.get_webview_window(CONSOLE) {
                let _ = w.destroy();
            }
            tray::remove(&handle);
            let _ = closed.send(());
        });
        let _ = wait.recv_timeout(Duration::from_secs(5));
        if let Some(guard) = app.state::<AppState>().single_instance.lock().unwrap().take() {
            guard.release();
        }
        winsvc::user::step_aside();
        app.exit(0);
    });
}

#[cfg(not(target_os = "ios"))]
#[cfg(not(windows))]
fn start_service_link(_app: &AppHandle, _hub: &StatusHub) -> Hosting {
    unreachable!("the host only runs as a service on Windows")
}

/// macOS：用户在系统设置里授予 / 收回权限、打开 / 关掉登录时自动启动时刷新托盘菜单
/// （菜单里有未授权的提示、登录时自动启动的勾选）。
#[cfg(target_os = "macos")]
fn watch_permissions(hub: StatusHub) {
    tauri::async_runtime::spawn(async move {
        let mut last = host::macos::permissions();
        loop {
            tokio::time::sleep(Duration::from_secs(2)).await;
            let now = host::macos::permissions();
            if now != last {
                info!(
                    screen = now.screen,
                    input = now.input,
                    "macOS permissions changed"
                );
                last = now;
                hub.send_modify(|_| {});
            }
            // 问系统要几毫秒到几十毫秒（XPC），不占用异步运行时的线程
            let Ok(item) = tokio::task::spawn_blocking(login_item::state).await else {
                continue;
            };
            let before = hub.borrow().login_item;
            // 还没查过（启动时由 login_item_startup 查）或者没变：不动
            if before.is_none() || item == before {
                continue;
            }
            info!(state = ?item, "open at login changed in System Settings");
            if let Some(s) = item {
                record_login_item(s);
            }
            hub.send_modify(|st| st.login_item = item);
        }
    });
}

/// macOS：启动时查一下登录时自动启动的状态。第一次从"应用程序"文件夹运行时（config.toml 里还没有 `autostart`）
/// 和 Windows 一样默认打开，只做这一次：之后用户在菜单或者系统设置里关掉了就一直关着（见 [`login_item`]）。
#[cfg(target_os = "macos")]
fn login_item_startup(hub: StatusHub) {
    use login_item::State;
    std::thread::spawn(move || {
        let mut state = login_item::state();
        if config::autostart_default_pending() {
            match state {
                Some(State::Off) => match login_item::set(true, false) {
                    Ok(s) => {
                        info!(state = ?s, "open at login: on by default (first run from the Applications folder)");
                        record_login_item(s);
                        state = Some(s);
                    }
                    // 没记下来：下次启动再试
                    Err(e) => warn!("{e}"),
                },
                // 已经登记过（例如删掉重装）：照现在的记下来，不改
                Some(s @ (State::On | State::NeedsApproval)) => record_login_item(s),
                // 不是 App、还不在"应用程序"文件夹里：放进去之后第一次运行时再做
                Some(State::NotInstalled) | None => {}
            }
        }
        hub.send_modify(|st| st.login_item = state);
    });
}

/// macOS：菜单里的"卸载 Airhand…"。确认之后停掉被控端和控制端、配置文件不再写入，再按顺序清理（见 [`uninstall`]），
/// 最后告诉用户结果并退出
#[cfg(target_os = "macos")]
fn uninstall_app(app: &AppHandle) {
    let Some(mtm) = objc2::MainThreadMarker::new() else {
        return;
    };
    if !uninstall::confirm(mtm) {
        return;
    }
    info!("uninstalling");
    EXITING.store(true, Ordering::Release);
    let state = app.state::<AppState>();
    {
        // 正在控制本机的连接断开，控制台的会话也断开
        let mut sv = state.services.lock().unwrap();
        sv.host = None;
        sv.controller = None;
    }
    if let Some(w) = app.get_webview_window(CONSOLE) {
        let _ = w.destroy();
    }
    // 还没完全停下的被控端不能再把配置文件写回去，删掉也不再重新生成
    config::freeze();
    // 菜单栏图标要在删偏好设置之前拿掉（见 tray::remove）
    tray::remove(app);
    let plan = uninstall::Plan {
        bundle: login_item::bundle(),
        bundle_id: config::BUNDLE_ID.into(),
        exe_name: std::env::current_exe()
            .ok()
            .and_then(|p| Some(p.file_name()?.to_string_lossy().into_owned()))
            .unwrap_or_else(|| "airhand".into()),
        config_dir: config::path().and_then(|p| Some(p.parent()?.to_path_buf())),
    };
    let problems = uninstall::run(&plan);
    uninstall::done(mtm, &problems);
    app.exit(0);
}

/// macOS：把登录时自动启动的状态记进 config.toml（只是记录，以系统设置为准）
#[cfg(target_os = "macos")]
fn record_login_item(s: login_item::State) {
    let on = match s {
        login_item::State::On => true,
        login_item::State::Off | login_item::State::NeedsApproval => false,
        login_item::State::NotInstalled => return,
    };
    if let Err(e) = config::save_autostart(on) {
        warn!("can't save the open at login setting: {e:#}");
    }
}

fn init_logging() {
    let filter = tracing_subscriber::EnvFilter::try_from_env("AIRHAND_LOG")
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info,quinn=warn,quinn_proto=warn"));
    // 只输出到 stderr，绝不写日志文件
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .try_init();
}

/// Linux：收到 SIGTERM（注销/关机）、SIGINT（终端里按 Ctrl+C）、SIGHUP 时正常退出，照样清理临时目录。
///
/// 信号处理函数里只做一件事：往管道里写一个字节（异步信号安全），由单独的线程读到后通知事件循环退出。
#[cfg(target_os = "linux")]
fn exit_on_signals(app: AppHandle) {
    #[cfg(not(target_os = "ios"))]
use std::sync::atomic::{AtomicI32, Ordering};
    static PIPE: AtomicI32 = AtomicI32::new(-1);

    extern "C" fn on_signal(_: libc::c_int) {
        let fd = PIPE.load(Ordering::Relaxed);
        if fd >= 0 {
            unsafe { libc::write(fd, [1u8].as_ptr().cast(), 1) };
        }
    }

    let mut fds = [0; 2];
    if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
        return;
    }
    PIPE.store(fds[1], Ordering::Relaxed);
    unsafe {
        let mut sa: libc::sigaction = std::mem::zeroed();
        sa.sa_sigaction = on_signal as extern "C" fn(libc::c_int) as libc::sighandler_t;
        sa.sa_flags = libc::SA_RESTART;
        libc::sigemptyset(&mut sa.sa_mask);
        for sig in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
            libc::sigaction(sig, &sa, std::ptr::null_mut());
        }
    }
    std::thread::spawn(move || {
        let mut b = [0u8; 1];
        loop {
            match unsafe { libc::read(fds[0], b.as_mut_ptr().cast(), 1) } {
                1 => break,
                -1 if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted => {
                    continue;
                }
                _ => return,
            }
        }
        info!("received an exit signal");
        app.exit(0);
    });
}

#[cfg(not(target_os = "ios"))]
pub(crate) fn enable_dpi_awareness() {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::UI::HiDpi::{
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
        };
        // 清单中已声明；这里再设置一次以防万一（已设置时会返回错误，忽略即可）
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

#[cfg(not(target_os = "ios"))]
static DROP_APP: std::sync::OnceLock<Mutex<Option<AppHandle>>> = std::sync::OnceLock::new();

#[cfg(not(target_os = "ios"))]
fn register_drop_hooks(app: &AppHandle) {
    *DROP_APP.get_or_init(Mutex::default).lock().unwrap() = Some(app.clone());
    drop_sink::set_hooks(drop_sink::PlatformHooks {
        mark_text_synced: Some(hook_mark_text_synced),
        inject_paste: Some(hook_inject_paste),
        notify: None,
        on_records_changed: Some(scandrop::notify_records_changed),
    });
}

#[cfg(not(target_os = "ios"))]
fn hook_mark_text_synced(hash: u64) {
    #[cfg(windows)]
    if let Some(app) = DROP_APP.get().and_then(|m| m.lock().unwrap().clone())
        && let Some(Hosting::Service(link)) = &app.state::<AppState>().services.lock().unwrap().host
    {
        link.send(winsvc::ipc::ToAgent::MarkClipboardSynced { hash });
        return;
    }
    crate::clipboard::mark_hash_synced(hash);
}

#[cfg(not(target_os = "ios"))]
fn hook_inject_paste() {
    #[cfg(windows)]
    if let Some(app) = DROP_APP.get().and_then(|m| m.lock().unwrap().clone())
        && let Some(Hosting::Service(link)) = &app.state::<AppState>().services.lock().unwrap().host
    {
        link.send(winsvc::ipc::ToAgent::InjectPaste);
        return;
    }
    host::input::inject_paste();
}

#[cfg(not(target_os = "ios"))]
/// 查询当前已连上本机被控端的远控控制端数量与首个设备名（供独立传文件悬浮窗显示与直传分流）
pub(crate) fn remote_controllers_summary() -> (usize, Option<String>) {
    let Some(app) = DROP_APP.get().and_then(|m| m.lock().unwrap().clone()) else {
        return (0, None);
    };
    let state = app.state::<AppState>();
    let st = state.hub.borrow();
    let count = st.host.controllers.len();
    let name = st.host.controllers.first().map(|c| {
        let n = c.peer.name.trim();
        if n.is_empty() {
            c.peer.ip.to_string()
        } else {
            n.to_string()
        }
    });
    (count, name)
}

#[cfg(not(target_os = "ios"))]
/// 通过当前活跃远控会话向已连接控制端直接推送文件（无需额外扫描 ScanDrop 二维码）
pub(crate) fn push_to_remote_controllers_files(paths: Vec<PathBuf>) -> bool {
    if paths.is_empty() {
        return false;
    }
    let Some(app) = DROP_APP.get().and_then(|m| m.lock().unwrap().clone()) else {
        return false;
    };
    let state = app.state::<AppState>();
    if state.hub.borrow().host.controllers.is_empty() {
        return false;
    }
    state
        .services
        .lock()
        .unwrap()
        .host
        .as_ref()
        .is_some_and(|h| h.push_files(paths))
}

#[cfg(not(target_os = "ios"))]
/// 通过当前活跃远控会话向已连接控制端直接推送文本
pub(crate) fn push_to_remote_controllers_text(text: String) -> bool {
    if text.is_empty() {
        return false;
    }
    let Some(app) = DROP_APP.get().and_then(|m| m.lock().unwrap().clone()) else {
        return false;
    };
    let state = app.state::<AppState>();
    if state.hub.borrow().host.controllers.is_empty() {
        return false;
    }
    state
        .services
        .lock()
        .unwrap()
        .host
        .as_ref()
        .is_some_and(|h| h.push_text(text))
}

#[cfg(not(target_os = "ios"))]
fn register_scandrop_hotkey(app: &AppHandle, hotkey: &str) {
    use tauri_plugin_global_shortcut::GlobalShortcutExt;
    let gs = app.global_shortcut();
    let _ = gs.unregister_all();
    let trimmed = hotkey.trim();
    if trimmed.is_empty() {
        return;
    }
    if let Err(e) = gs.register(trimmed) {
        warn!(hotkey = trimmed, "failed to register ScanDrop global shortcut: {e}");
    }
}

async fn apply_drop_settings(
    app: &AppHandle,
    scandrop_url: String,
    scandrop_hotkey: String,
    scandrop_float_enabled: bool,
    drop_temp_days: u32,
) -> Result<(), String> {
    let prev = config::drop_settings();
    let effective_url = if config::addresses_locked() {
        prev.scandrop_url.clone()
    } else {
        scandrop_url
    };
    let relay_changed = prev.scandrop_url != effective_url.trim();
    let scandrop_url = effective_url;
    let is_service = {
        #[cfg(windows)]
        {
            matches!(
                app.state::<AppState>().services.lock().unwrap().host,
                Some(Hosting::Service(_))
            )
        }
        #[cfg(not(windows))]
        {
            false
        }
    };

    if is_service {
        #[cfg(windows)]
        {
            config::set_drop_settings_runtime(
                &scandrop_url,
                &scandrop_hotkey,
                scandrop_float_enabled,
                drop_temp_days,
            );
            if let Some(Hosting::Service(link)) =
                &app.state::<AppState>().services.lock().unwrap().host
            {
                link.send(winsvc::ipc::ToAgent::SetDropSettings {
                    scandrop_url: scandrop_url.clone(),
                    scandrop_hotkey: scandrop_hotkey.clone(),
                    scandrop_float_enabled,
                    drop_temp_days,
                });
            }
        }
    } else {
        let u = scandrop_url.clone();
        let hk = scandrop_hotkey.clone();
        tauri::async_runtime::spawn_blocking(move || {
            config::save_drop_settings(&u, &hk, scandrop_float_enabled, drop_temp_days)
        })
        .await
        .map_err(|e| format!("{e:#}"))?
        .map_err(|e| format!("{e:#}"))?;
    }

    #[cfg(not(target_os = "ios"))]
    if scandrop_float_enabled {
        register_scandrop_hotkey(app, &scandrop_hotkey);
    } else {
        register_scandrop_hotkey(app, "");
    }
    #[cfg(target_os = "ios")]
    let _ = app;
    if relay_changed {
        scandrop::start_or_refresh_room();
    } else {
        scandrop::notify_records_changed();
    }
    Ok(())
}

#[tauri::command]
async fn scandrop_decide_download(id: String, accept: bool) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        if accept { scandrop::accept_incoming_transfer(&id) } else { scandrop::decline_incoming_transfer(&id) }
    }).await.map_err(|e| e.to_string())?.map_err(|e| e.to_string())
}

#[tauri::command]
async fn scandrop_state() -> scandrop::ScanDropSnapshot {
    tauri::async_runtime::spawn_blocking(scandrop::current_snapshot)
        .await
        .unwrap_or_else(|_| scandrop::current_snapshot())
}

#[tauri::command]
async fn scandrop_ensure_room() -> scandrop::ScanDropSnapshot {
    if !account::is_authenticated_local() {
        return tauri::async_runtime::spawn_blocking(scandrop::current_snapshot)
            .await
            .unwrap_or_else(|_| scandrop::current_snapshot());
    }
    scandrop::ensure_room_and_snapshot().await
}

#[cfg(not(target_os = "ios"))]
#[tauri::command]
async fn scandrop_set_compact(app: AppHandle, compact: bool) -> Result<(), String> {
    let app_c = app.clone();
    tauri::async_runtime::spawn(async move {
        let _ = scandrop::set_window_compact(&app_c, compact);
    });
    Ok(())
}

#[cfg(not(target_os = "ios"))]
#[tauri::command]
async fn scandrop_open_window(app: AppHandle) -> Result<(), String> {
    if !account::is_authenticated_local() {
        open_console(&app);
        return Err("AUTH:unauthorized".into());
    }
    scandrop::open_or_focus(&app).map_err(|e| format!("{e:#}"))
}

#[cfg(not(target_os = "ios"))]
#[tauri::command]
async fn scandrop_close_window(app: AppHandle) -> Result<(), String> {
    scandrop::close_window(&app);
    Ok(())
}

#[cfg(not(target_os = "ios"))]
#[tauri::command]
async fn scandrop_set_float_enabled(app: AppHandle, enabled: bool) -> Result<(), String> {
    let cur = config::drop_settings();
    let res = apply_drop_settings(
        &app,
        cur.scandrop_url,
        cur.scandrop_hotkey,
        enabled,
        cur.drop_temp_days,
    )
    .await;
    app.state::<AppState>().hub.send_modify(|_| {});
    res
}

#[tauri::command]
async fn scandrop_save_settings(
    app: AppHandle,
    scandrop_url: String,
    scandrop_hotkey: String,
    scandrop_float_enabled: Option<bool>,
    drop_temp_days: u32,
) -> Result<(), String> {
    let enabled = scandrop_float_enabled.unwrap_or_else(|| config::drop_settings().scandrop_float_enabled);
    let res = apply_drop_settings(&app, scandrop_url, scandrop_hotkey, enabled, drop_temp_days).await;
    app.state::<AppState>().hub.send_modify(|_| {});
    res
}

#[cfg(not(target_os = "ios"))]
#[tauri::command]
async fn scandrop_set_auto_send(on: bool) {
    let _ = tauri::async_runtime::spawn_blocking(move || scandrop::set_auto_send_on_join(on)).await;
}

#[cfg(not(target_os = "ios"))]
#[tauri::command]
async fn scandrop_refresh_clipboard() {
    scandrop::refresh_clipboard_preview();
}

#[cfg(not(target_os = "ios"))]
#[tauri::command]
async fn scandrop_send_clipboard() -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(scandrop::send_clipboard_now)
        .await
        .map_err(|e| format!("{e:#}"))?
        .map_err(|e| format!("{e:#}"))
}

#[tauri::command]
async fn scandrop_send_text(text: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || scandrop::send_text_message(&text))
        .await
        .map_err(|e| format!("{e:#}"))?
        .map_err(|e| format!("{e:#}"))
}

fn percent_decode_header(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (
                (bytes[i + 1] as char).to_digit(16),
                (bytes[i + 2] as char).to_digit(16),
            )
        {
            out.push(((hi << 4) | lo) as u8);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[tauri::command]
async fn scandrop_send_blob(request: tauri::ipc::Request<'_>) -> Result<(), String> {
    let (name, mime, data) = match request.body() {
        tauri::ipc::InvokeBody::Raw(bytes) => {
            let headers = request.headers();
            let name = headers
                .get("x-file-name")
                .and_then(|v| v.to_str().ok())
                .map(percent_decode_header)
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "file".to_string());
            let mime = headers
                .get("x-file-mime")
                .and_then(|v| v.to_str().ok())
                .map(str::to_string)
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "application/octet-stream".to_string());
            (name, mime, bytes.clone())
        }
        tauri::ipc::InvokeBody::Json(val) => {
            let name = val
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("file")
                .to_string();
            let mime = val
                .get("mime")
                .and_then(|v| v.as_str())
                .unwrap_or("application/octet-stream")
                .to_string();
            let data: Vec<u8> = val
                .get("data")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|x| x.as_u64().map(|n| n as u8))
                        .collect()
                })
                .ok_or_else(|| "missing file data".to_string())?;
            (name, mime, data)
        }
    };
    tauri::async_runtime::spawn_blocking(move || scandrop::send_blob_file(&name, &mime, data))
        .await
        .map_err(|e| format!("{e:#}"))?
        .map_err(|e| format!("{e:#}"))
}

#[cfg(not(target_os = "ios"))]
#[tauri::command]
async fn scandrop_send_files(paths: Vec<String>) -> Result<(), String> {
    let bufs: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
    tauri::async_runtime::spawn_blocking(move || scandrop::send_local_files(bufs))
        .await
        .map_err(|e| format!("{e:#}"))?
        .map_err(|e| format!("{e:#}"))
}

#[tauri::command]
async fn scandrop_clear_records() {
    let _ = tauri::async_runtime::spawn_blocking(drop_sink::clear_records).await;
}

#[tauri::command]
async fn scandrop_remove_record(id: u64) {
    let _ = tauri::async_runtime::spawn_blocking(move || drop_sink::remove_record(id)).await;
}

#[tauri::command]
async fn scandrop_refresh() -> scandrop::ScanDropSnapshot {
    tauri::async_runtime::spawn_blocking(|| {
        if account::is_authenticated_local() {
            scandrop::start_or_refresh_room();
        }
        scandrop::current_snapshot()
    })
    .await
    .unwrap_or_else(|_| scandrop::current_snapshot())
}

#[cfg(windows)]
fn shell_open_windows(target: &str) {
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    use windows::core::{HSTRING, PCWSTR, w};

    let wide = HSTRING::from(target);
    let result = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            &wide,
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    if result.0 as usize <= 32 {
        warn!(target, code = result.0 as usize, "ShellExecuteW failed");
    }
}

#[cfg(not(target_os = "ios"))]
#[tauri::command]
async fn scandrop_open_folder(path: String) {
    let _ = tauri::async_runtime::spawn_blocking(move || {
        let p = PathBuf::from(&path);
        #[cfg(windows)]
        {
            if p.is_file() {
                let mut arg = std::ffi::OsString::from("/select,");
                arg.push(&p);
                let _ = std::process::Command::new("explorer").arg(arg).spawn();
            } else {
                let _ = std::process::Command::new("explorer").arg(&p).spawn();
            }
        }
        #[cfg(not(windows))]
        {
            #[cfg(target_os = "macos")]
            {
                if p.is_file() {
                    let _ = std::process::Command::new("/usr/bin/open")
                        .arg("-R")
                        .arg(&p)
                        .spawn();
                } else {
                    let _ = std::process::Command::new("/usr/bin/open").arg(&p).spawn();
                }
            }
            #[cfg(target_os = "linux")]
            {
                let target = if p.is_file() {
                    p.parent().map(PathBuf::from).unwrap_or(p)
                } else {
                    p
                };
                let _ = std::process::Command::new("xdg-open").arg(&target).spawn();
            }
        }
    })
    .await;
}

#[cfg(not(target_os = "ios"))]
#[tauri::command]
async fn scandrop_open_file(path: String) {
    let _ = tauri::async_runtime::spawn_blocking(move || {
        let p = PathBuf::from(&path);
        if !p.is_file() {
            return;
        }
        let name = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
        if drop_sink::is_dangerous_filename(name) {
            return;
        }
        #[cfg(windows)]
        if let Some(s) = p.to_str() {
            shell_open_windows(s);
        }
        #[cfg(target_os = "macos")]
        let _ = std::process::Command::new("/usr/bin/open").arg(&p).spawn();
        #[cfg(target_os = "linux")]
        let _ = std::process::Command::new("xdg-open").arg(&p).spawn();
    })
    .await;
}

#[cfg(not(target_os = "ios"))]
#[tauri::command]
async fn scandrop_open_url(url: String) {
    if !drop_sink::is_pure_url(&url) {
        return;
    }
    let trimmed = url.trim().to_string();
    let _ = tauri::async_runtime::spawn_blocking(move || {
        #[cfg(windows)]
        shell_open_windows(&trimmed);
        #[cfg(target_os = "macos")]
        let _ = std::process::Command::new("/usr/bin/open").arg(&trimmed).spawn();
        #[cfg(target_os = "linux")]
        let _ = std::process::Command::new("xdg-open").arg(&trimmed).spawn();
    })
    .await;
}

#[cfg(not(target_os = "ios"))]
#[tauri::command]
async fn scandrop_copy_record(id: u64) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let rec = drop_sink::recent_records()
            .into_iter()
            .find(|r| r.id == id)
            .ok_or_else(|| "record not found".to_string())?;
        if rec.dangerous {
            return Err("executable files are not copied automatically".into());
        }
        if let Some(url) = rec.url {
            return drop_sink::ingest_text(&url, false).map_err(|e| format!("{e:#}"));
        }
        if let Some(path) = rec.path {
            let p = PathBuf::from(&path);
            let size = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
            return drop_sink::ingest_saved_files(
                vec![drop_sink::ReceivedFile {
                    name: rec.title,
                    path: p,
                    size,
                }],
                false,
            )
            .map_err(|e| format!("{e:#}"));
        }
        drop_sink::ingest_text(&rec.preview, false).map_err(|e| format!("{e:#}"))
    })
    .await
    .map_err(|e| format!("{e:#}"))?
}

#[tauri::command]
async fn scandrop_p2p_attach(window: tauri::WebviewWindow, on_out: tauri::ipc::Channel<tauri::ipc::Response>) -> bool {
    scandrop::attach_p2p_channel(window.label(), on_out)
}

#[tauri::command]
async fn scandrop_rtc_signal(raw: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || scandrop::send_rtc_signal(&raw))
        .await
        .map_err(|e| format!("{e:#}"))?
        .map_err(|e| format!("{e:#}"))
}

#[tauri::command]
async fn scandrop_p2p_state(
    room_id: String,
    connected: bool,
    peer_id: Option<String>,
    route: Option<String>,
) {
    let _ = tauri::async_runtime::spawn_blocking(move || {
        scandrop::set_p2p_state(&room_id, connected, peer_id, route);
    })
    .await;
}

#[tauri::command]
async fn scandrop_p2p_text(raw: String) {
    let _ = tauri::async_runtime::spawn_blocking(move || scandrop::handle_p2p_text(&raw)).await;
}

#[tauri::command]
async fn scandrop_p2p_binary(request: tauri::ipc::Request<'_>) -> Result<(), String> {
    let tauri::ipc::InvokeBody::Raw(bytes) = request.body() else {
        return Err("expected raw binary body".into());
    };
    let owned = bytes.to_vec();
    let _ = tauri::async_runtime::spawn_blocking(move || scandrop::handle_p2p_binary(&owned)).await;
    Ok(())
}
