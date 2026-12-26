use super::*;
use std::io::Write;

unsafe extern "C" {
    fn yunshu_ios_session_delta(delta: i32, on_pause: extern "C" fn(i32));
    fn yunshu_ios_host_code() -> i32;
    fn yunshu_ios_set_fullscreen(
        controller: *mut std::ffi::c_void,
        webview: *mut std::ffi::c_void,
        enabled: i32,
    ) -> i32;
    fn yunshu_ios_rotate_session(controller: *mut std::ffi::c_void);
    fn yunshu_ios_foreground_share_start(
        server: *const std::ffi::c_char,
        fingerprint: *const std::ffi::c_char,
        expires: f64,
        lease: *const std::ffi::c_char,
        chinese: i32,
    ) -> i32;
    fn yunshu_ios_foreground_share_stop();
    fn yunshu_ios_update_broadcast_lease(lease: *const std::ffi::c_char);
    fn yunshu_ios_foreground_share_state(buffer: *mut u8, capacity: usize) -> i32;
    fn yunshu_ios_foreground_share_command(op: *const std::ffi::c_char) -> i32;
    fn yunshu_ios_scan_qr(
        controller: *mut std::ffi::c_void,
        chinese: i32,
        ctx: *mut std::ffi::c_void,
        cb: extern "C" fn(*mut std::ffi::c_void, i32, *const u8, usize),
    );
    fn yunshu_ios_share_file(
        controller: *mut std::ffi::c_void,
        path: *const std::ffi::c_char,
    ) -> i32;
    fn yunshu_ios_open_url(url: *const std::ffi::c_char) -> i32;
    fn yunshu_ios_set_theme(mode: i32);
    fn yunshu_ios_haptic(kind: i32);
    fn yunshu_ios_clipboard_read(buffer: *mut u8, capacity: usize) -> i32;
    fn yunshu_ios_clipboard_write(utf8: *const u8, len: usize);
    fn yunshu_ios_clipboard_poll_async(
        last_known_count: i64,
        ctx: *mut std::ffi::c_void,
        cb: extern "C" fn(*mut std::ffi::c_void, i64, *const u8, usize),
    );
}

struct SessionLifetime;

extern "C" fn session_paused(paused: i32) {
    airhand_link::controller::ios_lifecycle::APP_SWITCH.set_paused(paused != 0);
}

impl Drop for SessionLifetime {
    fn drop(&mut self) {
        unsafe { yunshu_ios_session_delta(-1, session_paused) };
    }
}

pub(super) fn session_guard() -> airhand_link::console::SessionGuard {
    unsafe { yunshu_ios_session_delta(1, session_paused) };
    Box::new(SessionLifetime)
}

#[tauri::command]
async fn set_fullscreen(window: tauri::WebviewWindow, on: bool) -> Result<(), String> {
    let (send, receive) = tokio::sync::oneshot::channel();
    window
        .with_webview(move |view| {
            // Both UIKit objects are borrowed only during this main-thread callback.
            let applied = unsafe {
                yunshu_ios_set_fullscreen(view.view_controller(), view.inner(), i32::from(on))
            };
            let _ = send.send(applied);
        })
        .map_err(|error| error.to_string())?;
    if matches!(receive.await, Ok(1)) {
        Ok(())
    } else {
        Err("iOS could not update session display preferences".into())
    }
}

#[tauri::command]
fn ios_rotate_session(window: tauri::WebviewWindow) -> Result<(), String> {
    window
        .with_webview(|view| unsafe { yunshu_ios_rotate_session(view.view_controller()) })
        .map_err(|error| error.to_string())
}

fn on_main_thread<T: Send + 'static>(app: AppHandle, operation: impl FnOnce() -> T + Send + 'static) -> Result<T, String> {
    let (send, receive) = std::sync::mpsc::sync_channel(1);
    app.run_on_main_thread(move || {
        let _ = send.send(operation());
    })
    .map_err(|error| error.to_string())?;
    receive
        .recv_timeout(std::time::Duration::from_secs(10))
        .map_err(|error| format!("iOS screen sharing did not respond: {error}"))
}

pub(crate) fn update_broadcast_lease(
    lease: Option<&airhand_link::account_pairing::AccountLease>,
) {
    let cstr = lease
        .and_then(|value| serde_json::to_vec(value).ok())
        .and_then(|value| std::ffi::CString::new(value).ok());
    unsafe {
        yunshu_ios_update_broadcast_lease(cstr.as_ref().map_or(std::ptr::null(), |s| s.as_ptr()));
    }
}

#[tauri::command]
async fn ios_share_start(app: AppHandle) -> Result<(), String> {
    let _guard = ACCOUNT_SYNC_GATE.lock().await;
    if airhand_link::account_pairing::needs_refresh() {
        let _ = tokio::task::spawn_blocking(account::verify_session).await;
    }
    let expires = account::broadcast_expiry().ok_or("Sign in before sharing this device")?;
    let lease = airhand_link::account_pairing::subscribe().borrow().as_ref()
        .and_then(|value| serde_json::to_vec(value).ok())
        .and_then(|value| std::ffi::CString::new(value).ok());
    let chinese = i32::from(i18n::is_zh());
    let (server, fingerprint) = config::server_config();
    if server.trim().is_empty() {
        return Err("Configure a relay server before sharing this device".into());
    }
    let server = std::ffi::CString::new(server).map_err(|_| "invalid relay address")?;
    let fingerprint = std::ffi::CString::new(fingerprint).map_err(|_| "invalid server fingerprint")?;
    let accepted = on_main_thread(app, move || unsafe {
        yunshu_ios_foreground_share_start(
            server.as_ptr(), fingerprint.as_ptr(), expires,
            lease.as_ref().map_or(std::ptr::null(), |value| value.as_ptr()), chinese,
        )
    })?;
    if accepted != 1 {
        return Err("iOS could not start screen sharing. Check the ReplayKit consent and try again.".into());
    }
    Ok(())
}

#[tauri::command]
async fn ios_share_stop(app: AppHandle) {
    let _ = on_main_thread(app, || unsafe {
        yunshu_ios_foreground_share_stop();
    });
}

#[tauri::command]
async fn ios_share_state(app: AppHandle) -> Result<serde_json::Value, String> {
    if !account::is_authenticated_local() {
        return Err("Sign in before viewing screen sharing details".into());
    }
    on_main_thread(app, || {
        let mut buffer = vec![0u8; 8192];
        let length = unsafe { yunshu_ios_foreground_share_state(buffer.as_mut_ptr(), buffer.len()) };
        if length < 0 || length as usize > buffer.len() {
            return Err("Could not read screen sharing status".to_string());
        }
        serde_json::from_slice(&buffer[..length as usize]).map_err(|error| error.to_string())
    })?
}

#[tauri::command]
async fn ios_share_command(app: AppHandle, op: String) -> Result<(), String> {
    if !account::is_authenticated_local() { return Err("Sign in before managing shared access".into()); }
    let op = std::ffi::CString::new(op).map_err(|_| "invalid share command")?;
    let ok = on_main_thread(app, move || unsafe {
        yunshu_ios_foreground_share_command(op.as_ptr())
    })?;
    if ok == 1 {
        Ok(())
    } else {
        Err("Screen sharing command is unavailable right now".into())
    }
}

extern "C" fn qr_scan_complete(
    ctx: *mut std::ffi::c_void,
    status: i32,
    utf8: *const u8,
    len: usize,
) {
    if ctx.is_null() {
        return;
    }
    let sender = unsafe { Box::from_raw(ctx as *mut tokio::sync::oneshot::Sender<Result<Option<String>, String>>) };
    let text = if !utf8.is_null() && len > 0 {
        let bytes = unsafe { std::slice::from_raw_parts(utf8, len) };
        Some(String::from_utf8_lossy(bytes).into_owned())
    } else {
        None
    };
    let result = match status {
        1 => Ok(text),
        0 => Ok(None),
        _ => Err(text.unwrap_or_else(|| "QR scanner unavailable".to_string())),
    };
    let _ = sender.send(result);
}

#[tauri::command]
async fn ios_scan_qr(window: tauri::WebviewWindow) -> Result<Option<String>, String> {
    let chinese = i32::from(i18n::is_zh());
    let (tx, rx) = tokio::sync::oneshot::channel::<Result<Option<String>, String>>();
    let ctx_addr = Box::into_raw(Box::new(tx)) as usize;
    if let Err(error) = window.with_webview(move |view| unsafe {
        yunshu_ios_scan_qr(
            view.view_controller(),
            chinese,
            ctx_addr as *mut std::ffi::c_void,
            qr_scan_complete,
        );
    }) {
        // Reclaim context if main-thread dispatch failed before Swift took ownership.
        let _ = unsafe {
            Box::from_raw(
                ctx_addr as *mut tokio::sync::oneshot::Sender<Result<Option<String>, String>>,
            )
        };
        return Err(error.to_string());
    }
    rx.await.map_err(|_| "QR scanner closed unexpectedly".to_string())?
}

#[tauri::command]
async fn ios_share_file(window: tauri::WebviewWindow, path: String) -> Result<(), String> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err("missing file path".into());
    }
    let cpath = std::ffi::CString::new(trimmed).map_err(|_| "invalid file path")?;
    let (tx, rx) = tokio::sync::oneshot::channel();
    window
        .with_webview(move |view| {
            let ok = unsafe { yunshu_ios_share_file(view.view_controller(), cpath.as_ptr()) };
            let _ = tx.send(ok);
        })
        .map_err(|e| e.to_string())?;
    if matches!(rx.await, Ok(1)) {
        Ok(())
    } else {
        Err("Unable to open iOS share sheet for this file".into())
    }
}

#[tauri::command]
async fn ios_open_url(app: AppHandle, url: String) -> Result<(), String> {
    if !drop_sink::is_pure_url(&url) {
        return Err("invalid URL".into());
    }
    let curl = std::ffi::CString::new(url.trim()).map_err(|_| "invalid URL")?;
    let ok = on_main_thread(app, move || unsafe { yunshu_ios_open_url(curl.as_ptr()) })?;
    if ok == 1 {
        Ok(())
    } else {
        Err("Unable to open URL".into())
    }
}

#[tauri::command]
fn ios_set_theme(app: AppHandle, mode: String) {
    let code = match mode.as_str() {
        "light" => 1,
        "dark" => 2,
        _ => 0,
    };
    let _ = app.run_on_main_thread(move || unsafe {
        yunshu_ios_set_theme(code);
    });
}

#[tauri::command]
fn ios_haptic(app: AppHandle, kind: Option<String>) {
    let code = match kind.as_deref() {
        Some("light") => 1,
        Some("medium") => 2,
        _ => 0,
    };
    let _ = app.run_on_main_thread(move || unsafe {
        yunshu_ios_haptic(code);
    });
}

pub(crate) fn write_clipboard_text(text: &str) {
    let bytes = text.as_bytes();
    unsafe {
        yunshu_ios_clipboard_write(bytes.as_ptr(), bytes.len());
    }
}

#[tauri::command]
async fn clipboard_text(app: AppHandle) -> Result<String, Problem> {
    let res = on_main_thread(app, || {
        let mut buf = vec![0u8; 256 * 1024];
        let len = unsafe { yunshu_ios_clipboard_read(buf.as_mut_ptr(), buf.len()) };
        if len < 0 || (len as usize) > buf.len() {
            return None;
        }
        Some(String::from_utf8_lossy(&buf[..len as usize]).into_owned())
    })
    .map_err(|_| Problem::NoClipboardText)?;
    res.ok_or(Problem::NoClipboardText)
}

#[tauri::command]
fn ios_clipboard_write(text: String) {
    write_clipboard_text(&text);
}

struct IosClipState {
    last_count: i64,
    in_flight: bool,
    pending: Option<String>,
    last_hash: u64,
}

fn clip_hash(s: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}

extern "C" fn ios_clipboard_poll_done(
    ctx: *mut std::ffi::c_void,
    count: i64,
    utf8: *const u8,
    len: usize,
) {
    if ctx.is_null() {
        return;
    }
    let state = unsafe { std::sync::Arc::from_raw(ctx as *const Mutex<IosClipState>) };
    let mut g = state.lock().unwrap_or_else(|e| e.into_inner());
    g.in_flight = false;
    g.last_count = count;
    if !utf8.is_null() && len > 0 {
        let bytes = unsafe { std::slice::from_raw_parts(utf8, len) };
        let text = String::from_utf8_lossy(bytes).into_owned();
        if text.len() <= airhand_proto::session::MAX_CLIPBOARD_TEXT {
            let h = clip_hash(&text);
            if h != g.last_hash {
                g.last_hash = h;
                g.pending = Some(text);
            }
        }
    }
}

pub(crate) struct IosClipSync {
    state: std::sync::Arc<Mutex<IosClipState>>,
}

impl IosClipSync {
    pub(crate) fn new() -> Self {
        Self {
            state: std::sync::Arc::new(Mutex::new(IosClipState {
                last_count: -1,
                in_flight: false,
                pending: None,
                last_hash: 0,
            })),
        }
    }
}

impl airhand_link::controller::ClipboardSync for IosClipSync {
    fn poll(&mut self) -> Option<airhand_link::controller::Clip> {
        let mut g = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(text) = g.pending.take() {
            return Some(airhand_link::controller::Clip::Text(text));
        }
        if !g.in_flight {
            g.in_flight = true;
            let last_count = g.last_count;
            let ctx = std::sync::Arc::into_raw(self.state.clone()) as *mut std::ffi::c_void;
            drop(g);
            unsafe {
                yunshu_ios_clipboard_poll_async(last_count, ctx, ios_clipboard_poll_done);
            }
        }
        None
    }

    fn apply(&self, text: String) {
        {
            let mut g = self.state.lock().unwrap_or_else(|e| e.into_inner());
            g.last_hash = clip_hash(&text);
        }
        write_clipboard_text(&text);
    }
}

fn stop_foreground_sharing(app: &AppHandle) {
    let app = app.clone();
    let _ = app.run_on_main_thread(|| unsafe {
        yunshu_ios_foreground_share_stop();
    });
}

pub(super) fn current_host_code_str(_: &AppState) -> Option<String> {
    let code = unsafe { yunshu_ios_host_code() };
    (100_000..=999_999).contains(&code).then(|| code.to_string())
}

pub(super) fn activate_authenticated_services(app: &AppHandle) {
    if !account::is_authenticated_local() {
        return;
    }
    scandrop::refresh_account_room();
    let state = app.state::<AppState>();
    let mut services = state.services.lock().unwrap();
    if services.controller.is_none() {
        let (identity, key) = config::controller_identity();
        if let Some(key) = key {
            save_controller_key(&services, key);
        }
        services.controller = Some(identity);
    }
    drop(services);
    let _ = app.emit_to(CONSOLE, "auth-changed", account::load_state());
}

pub(super) fn deactivate_authenticated_services(app: &AppHandle, auth: &account::AccountState) {
    stop_foreground_sharing(app);
    scandrop::cleanup_room_state();
    let state = app.state::<AppState>();
    state.services.lock().unwrap().controller = None;
    state.server_gen.send_modify(|g| *g = g.wrapping_add(1));
    tauri::async_runtime::spawn(ssh::manager().close_all());
    let _ = app.emit_to(CONSOLE, "auth-changed", auth);
}

// Files.app exposes this app's Documents directory. Commit a complete download
// under a fresh name, even when two sessions receive the same filename.
#[tauri::command]
async fn save_download(app: AppHandle, request: tauri::ipc::Request<'_>) -> Result<String, String> {
    let name = request
        .headers()
        .get("x-filename")
        .and_then(|h| h.to_str().ok())
        .and_then(|s| {
            use base64::Engine;
            base64::engine::general_purpose::STANDARD.decode(s).ok()
        })
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .ok_or("invalid filename")?;
    if !airhand_proto::files::valid_name(&name) {
        return Err("invalid filename".into());
    }
    let tauri::ipc::InvokeBody::Raw(bytes) = request.body() else {
        return Err("expected file contents".into());
    };
    let data = bytes.clone();
    let dir = app.path().document_dir().map_err(|e| e.to_string())?;
    tauri::async_runtime::spawn_blocking(move || -> std::io::Result<String> {
        std::fs::create_dir_all(&dir)?;
        let mut staged = tempfile::NamedTempFile::new_in(&dir)?;
        staged.write_all(&data)?;
        let path = std::path::Path::new(&name);
        let stem = path.file_stem().unwrap_or_default().to_string_lossy();
        let extension = path
            .extension()
            .map(|s| format!(".{}", s.to_string_lossy()))
            .unwrap_or_default();
        for i in 0u32.. {
            let candidate = if i == 0 {
                name.clone()
            } else {
                format!("{stem} ({i}){extension}")
            };
            let dest = dir.join(&candidate);
            match staged.persist_noclobber(&dest) {
                Ok(_) => return Ok(dest.to_string_lossy().into_owned()),
                Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists => staged = e.file,
                Err(e) => return Err(e.error),
            }
        }
        Err(std::io::Error::other("too many duplicate files"))
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())
}

#[tauri::mobile_entry_point]
pub fn run() {
    if config::auth_required() {
        airhand_link::account_pairing::require_account();
        airhand_link::account_pairing::register_refresher(Some(std::sync::Arc::new(|| {
            let _ = account::verify_session();
        })));
    }
    // Link the shared Swift host ABI into Tauri's single Rust static library.
    debug_assert_eq!(airhand_ios::ah_protocol_version(), airhand_proto::SIGNAL_VERSION as i32);
    std::hint::black_box(airhand_ios::ah_host_start as *const ());
    init_logging();
    let hub = status::new_hub();
    hub.send_modify(|s| s.mode = Mode::Controller);
    tauri::Builder::default()
        .manage(AppState {
            hub,
            services: Mutex::default(),
            console: Default::default(),
            server_gen: tokio::sync::watch::Sender::new(0),
        })
        .setup(|app| {
            config::ensure_file()?;
            scandrop::register_app(app.handle());
            activate_authenticated_services(app.handle());
            start_account_verification(app.handle());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            console_url,
            scandrop_join_room,
            scandrop_state,
            scandrop_decide_download,
            scandrop_ensure_room,
            scandrop_save_settings,
            scandrop_send_text,
            scandrop_send_blob,
            scandrop_clear_records,
            scandrop_remove_record,
            scandrop_refresh,
            scandrop_p2p_attach,
            scandrop_rtc_signal,
            scandrop_p2p_state,
            scandrop_p2p_text,
            scandrop_p2p_binary,

            clipboard_text,
            ios_clipboard_write,
            set_language,
            devices_load,
            unlock_vault::saved_device_unlock,
            devices_save,
            save_server,
            save_servers,
            parse_server_invite,
            format_server_invite,
            render_invite_qr_svg,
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
            webdav_load_config,
            webdav_save_config,
            webdav_test,
            webdav_backup,
            webdav_restore,
            webdav_sync,
            webdav_pull_remote,
            webdav_watch,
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
            set_fullscreen,
            ios_rotate_session,
            ios_share_start,
            ios_share_stop,
            ios_share_state,
            ios_share_command,
            ios_scan_qr,
            ios_share_file,
            ios_open_url,
            ios_set_theme,
            ios_haptic,
            save_download,
        ])
        .run(tauri::generate_context!())
        .expect("start Airhand controller");
}
