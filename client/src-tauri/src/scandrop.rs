//! 原生双向 ScanDrop 客户端（场景一）：运行于用户态托盘进程。
//!
//! * 0ms 本地瞬时生成房间码与 AES-256-GCM 密钥并渲染二维码；
//! * 后台直连 ScanDrop 中继 WebSocket（`tokio-tungstenite` + `rustls`），支持指数退避断线重连；
//! * 借用 Tauri WebView2 (Chromium) 原生 WebRTC DataChannel 与手机端建立局域网/跨网 P2P 直连，不通时自动回退中继；
//! * 强制端到端加密（拒绝明文降级），支持文本、剪贴板位图（PNG）与 256 KiB 分块文件的双向收发；
//! * 浮窗按需创建，关闭或空闲 5 分钟后销毁 WebView 窗口并清零房间密钥。

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use anyhow::{Context, Result, bail};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use futures_util::{SinkExt, StreamExt};
use rand::Rng;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};
use tokio::sync::{Notify, OnceCell, mpsc};
use tokio_tungstenite::tungstenite::Message;
use tracing::{debug, info, warn};

#[cfg(not(target_os = "ios"))]
use crate::{remote_controllers_summary, push_to_remote_controllers_text, push_to_remote_controllers_files};
// ReplayKit publishes video; account-room delivery works independently of the broadcast session.
#[cfg(target_os = "ios")]
fn remote_controllers_summary() -> (usize, Option<String>) { (0, None) }
#[cfg(target_os = "ios")]
fn push_to_remote_controllers_files(_: Vec<PathBuf>) -> bool { false }
#[cfg(target_os = "ios")]
fn push_to_remote_controllers_text(_: String) -> bool { false }

pub const WINDOW_LABEL: &str = "scandrop";
const IDLE_DESTROY: Duration = Duration::from_secs(5 * 60);
const CHUNK_SIZE: usize = 256 * 1024;
const P2P_CHUNK_SIZE: usize = 32 * 1024;
const P2P_FRAME_TEXT: u8 = 1;
const DATA_CHANNEL_CAP: usize = 16;
const MAX_OOS_CHUNKS: usize = 64;
const BACKOFF_MS: [u64; 5] = [1000, 2000, 4000, 8000, 15000];

static OPEN_REMOTE_HOOK: OnceLock<Mutex<Option<AppHandle>>> = OnceLock::new();
static WINDOW_OPENING: AtomicBool = AtomicBool::new(false);
static WINDOW_CLOSING: AtomicBool = AtomicBool::new(false);
static LAST_OPEN_MS: AtomicU64 = AtomicU64::new(0);
static IDLE_WATCHER_RUNNING: AtomicBool = AtomicBool::new(false);
static WEBVIEW_DIRS: OnceLock<Mutex<Vec<PathBuf>>> = OnceLock::new();

struct WindowOpeningGuard;
impl Drop for WindowOpeningGuard {
    fn drop(&mut self) {
        WINDOW_OPENING.store(false, Ordering::Release);
    }
}

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(not(target_os = "ios"))]
fn remove_webview_dir(dir: &Path) {
    let mut list = webview_dirs().lock().unwrap();
    if let Some(pos) = list.iter().position(|p| p == dir) {
        let removed = list.remove(pos);
        drop(list);
        crate::ephemeral::remove_in_background(removed);
    }
}

fn webview_dirs() -> &'static Mutex<Vec<PathBuf>> {
    WEBVIEW_DIRS.get_or_init(Mutex::default)
}

// Advance under the room lock on every replacement and logout, even A → B → A.
static ROOM_GENERATION: AtomicU64 = AtomicU64::new(0);

pub(crate) fn cleanup_room_state() {
    {
        let mut guard = active_room().lock().unwrap();
        ROOM_GENERATION.fetch_add(1, Ordering::AcqRel);
        if let Some(mut old) = guard.take() {
            old.stop.store(true, Ordering::Release);
            old.key_bytes.fill(0);
            old.wake.notify_one();
        }
        cancel_room_transfers(|_| true);
    }
    pending_remote_drops().lock().unwrap().clear();
    emit_snapshot();
}

struct IdleWatcherGuard;
impl Drop for IdleWatcherGuard {
    fn drop(&mut self) {
        IDLE_WATCHER_RUNNING.store(false, Ordering::Release);
    }
}

#[cfg(not(target_os = "ios"))]
fn spawn_idle_watcher(app: AppHandle) {
    if IDLE_WATCHER_RUNNING.swap(true, Ordering::AcqRel) {
        return;
    }
    tauri::async_runtime::spawn(async move {
        let _guard = IdleWatcherGuard;
        loop {
            tokio::time::sleep(Duration::from_secs(30)).await;
            if app.get_webview_window(WINDOW_LABEL).is_none() {
                return;
            }
            let expired = {
                let guard = active_room().lock().unwrap();
                match guard.as_ref() {
                    Some(r) => r.account_owner.is_none() && r.last_activity.elapsed() >= IDLE_DESTROY,
                    None => return,
                }
            };
            if expired {
                info!("ScanDrop window idle for 5 minutes, destroying to free WebView2 memory");
                destroy_room_and_window(&app);
                return;
            }
        }
    });
}

/// Concurrent startup, verification and window requests share a lookup until the room changes.
struct AccountRoomLookup {
    generation: u64,
    done: OnceCell<()>,
}

fn room_lookup(slot: &Mutex<Weak<AccountRoomLookup>>, generation: u64) -> Arc<AccountRoomLookup> {
    let mut slot = slot.lock().unwrap();
    if let Some(pending) = slot.upgrade().filter(|lookup| lookup.generation == generation) {
        return pending;
    }
    let next = Arc::new(AccountRoomLookup { generation, done: OnceCell::new() });
    *slot = Arc::downgrade(&next);
    next
}

pub fn refresh_account_room() {
    if crate::config::auth_required() {
        tauri::async_runtime::spawn(ensure_account_room());
    }
}

pub async fn ensure_account_room() {
    static LOOKUP: Mutex<Weak<AccountRoomLookup>> = Mutex::new(Weak::new());
    let generation = {
        let guard = active_room().lock().unwrap();
        // A periodic account check must not interrupt an explicitly joined room.
        if guard.as_ref().is_some_and(|r| r.account_owner.is_none() && !r.qr_url.is_empty()) {
            return;
        }
        ROOM_GENERATION.load(Ordering::Acquire)
    };
    let lookup = room_lookup(&LOOKUP, generation);
    lookup.done.get_or_init(|| async {
        let Some(session) = crate::account::load_session() else { return };
        let Some(cfg) = crate::config::try_link() else { return };
        if crate::config::drop_settings().scandrop_url.is_empty() { return }
        let Some(creds) = airhand_link::net::account_room(&cfg).await else { return };
        let Some(ticket) = creds.ws_ticket.filter(|ticket| !ticket.is_empty()) else { return };
        if crate::account::current_token().as_deref() != Some(session.access_token.as_str()) { return }
        let room_id = creds.id.iter().map(|b| format!("{b:02x}")).collect::<String>();
        let room_key = URL_SAFE_NO_PAD.encode(creds.key);
        let _ = join_room(
            &room_id, &room_key, Some(&session.user_id), creds.relay_allowed, Some(ticket), generation,
        );
    }).await;
}

#[cfg(target_os = "ios")]
fn read_clipboard_preview_once() -> ClipboardPreview {
    ClipboardPreview { kind: "none".into(), summary: String::new(), text: None, image_width: None, image_height: None }
}

#[cfg(target_os = "ios")]
pub fn open_or_focus(app: &AppHandle) -> Result<()> {
    app.emit_to("main", "scandrop-offer-available", ())?;
    Ok(())
}

#[cfg(target_os = "ios")]
pub fn send_clipboard_now() -> Result<()> {
    bail!("Choose a file or paste text into the transfer view")
}

pub fn register_app(app: &AppHandle) {
    let cell = OPEN_REMOTE_HOOK.get_or_init(Mutex::default);
    *cell.lock().unwrap() = Some(app.clone());
}

/// 远控端 `ControllerMsg::OpenScanDrop` 触发弹出桌面浮窗（关闭浮窗开关、锁屏或无托盘时静默忽略）
#[cfg(not(target_os = "ios"))]
pub fn open_from_remote() {
    if !crate::config::drop_settings().scandrop_float_enabled {
        return;
    }
    let Some(cell) = OPEN_REMOTE_HOOK.get() else {
        return;
    };
    let Some(app) = cell.lock().unwrap().clone() else {
        return;
    };
    let _ = open_or_focus(&app);
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipboardPreview {
    pub kind: String, // "none" | "text" | "image"
    pub summary: String,
    pub text: Option<String>,
    pub image_width: Option<usize>,
    pub image_height: Option<usize>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanDropSnapshot {
    pub room_generation: u64,
    pub configured: bool,
    pub scandrop_url: String,
    pub scandrop_url_locked: bool,
    pub scandrop_hotkey: String,
    pub scandrop_float_enabled: bool,
    pub drop_temp_days: u32,
    pub room_id: String,
    pub account_room: bool,
    pub relay_allowed: Option<bool>,
    pub self_client_id: Option<String>,
    pub qr_url: String,
    pub ws_connected: bool,
    pub peer_count: usize,
    pub peer_ids: Vec<String>,
    pub peer_name: Option<String>,
    pub peer_names: Vec<String>,
    pub remote_peer_count: usize,
    pub remote_peer_name: Option<String>,
    pub p2p_connected: bool,
    pub p2p_route: Option<String>,
    pub status_text: String,
    pub error_text: Option<String>,
    pub clip_preview: ClipboardPreview,
    pub auto_send_on_join: bool,
    pub records: Vec<crate::drop_sink::DropRecord>,
    pub incoming_transfers: Vec<IncomingTransferSummary>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IncomingTransferSummary {
    pub id: String,
    pub source: String,
    pub sender_name: String,
    pub files: Vec<IncomingFileSummary>,
    pub total_size: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IncomingFileSummary {
    pub name: String,
    pub size: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct EncPayload {
    enc: bool,
    iv: String,
    data: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct FileMeta {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sender_machine: Option<String>,
    name: String,
    size: u64,
    mime: String,
    total_chunks: u32,
}

struct IncomingTransfer {
    id: String,
    sender_id: String,
    name: String,
    size: u64,
    total_chunks: u32,
    sender_name: String,
    via_p2p: bool,
    dest: Option<PathBuf>,
    file: Option<File>,
    accepted: bool,
    ended: bool,
    received_bytes: u64,
    received_chunks: u32,
    next_contiguous: u32,
    oos: BTreeMap<u32, Vec<u8>>,
}

struct PendingRemoteDrop {
    offer: airhand_link::files::RemoteOffer,
    hint: airhand_proto::files::DropHint,
    summary: IncomingTransferSummary,
}

struct RoomState {
    account_owner: Option<String>,
    relay_allowed: Option<bool>,
    ws_ticket: Option<String>,
    room_id: String,
    self_client_id: Option<String>,
    key_bytes: [u8; 32],
    key_b64: String,
    key_fp: String,
    base_url: String,
    qr_url: String,
    ws_connected: bool,
    peers: HashMap<String, String>,
    same_machine_peers: HashSet<String>,
    p2p_connected: bool,
    p2p_peer_id: Option<String>,
    p2p_route: Option<String>,
    p2p_peers: HashMap<String, String>,
    status_text: String,
    error_text: Option<String>,
    clip_preview: ClipboardPreview,
    auto_send_on_join: bool,
    auto_sent_once: bool,
    last_activity: Instant,
    ctrl_tx: Option<mpsc::UnboundedSender<Message>>,
    data_tx: Option<mpsc::Sender<Message>>,
    stop: Arc<AtomicBool>,
    wake: Arc<Notify>,
}

fn active_room() -> &'static Mutex<Option<RoomState>> {
    static ROOM: OnceLock<Mutex<Option<RoomState>>> = OnceLock::new();
    ROOM.get_or_init(Mutex::default)
}

type OutChannel = tauri::ipc::Channel<tauri::ipc::Response>;
fn p2p_out_channel() -> &'static Mutex<Option<(String, OutChannel)>> {
    static CH: OnceLock<Mutex<Option<(String, OutChannel)>>> = OnceLock::new();
    CH.get_or_init(Mutex::default)
}

fn incoming_transfers() -> &'static Mutex<HashMap<String, IncomingTransfer>> {
    static MAP: OnceLock<Mutex<HashMap<String, IncomingTransfer>>> = OnceLock::new();
    MAP.get_or_init(Mutex::default)
}

fn pending_remote_drops() -> &'static Mutex<HashMap<String, PendingRemoteDrop>> {
    static MAP: OnceLock<Mutex<HashMap<String, PendingRemoteDrop>>> = OnceLock::new();
    MAP.get_or_init(Mutex::default)
}

fn incoming_transfer_summaries() -> Vec<IncomingTransferSummary> {
    let mut summaries: Vec<_> = incoming_transfers()
        .lock()
        .unwrap()
        .values()
        .filter(|tr| !tr.accepted)
        .map(|tr| IncomingTransferSummary {
            id: format!("scandrop:{}", tr.id),
            source: "scandrop".into(),
            sender_name: tr.sender_name.clone(),
            files: vec![IncomingFileSummary {
                name: tr.name.clone(),
                size: tr.size,
            }],
            total_size: tr.size,
        })
        .collect();
    summaries.extend(
        pending_remote_drops()
            .lock()
            .unwrap()
            .values()
            .map(|pending| pending.summary.clone()),
    );
    summaries.sort_by(|a, b| a.id.cmp(&b.id));
    summaries
}

/// Queue a remote-session file drop for explicit desktop acceptance.
pub fn queue_remote_drop(
    offer: airhand_link::files::RemoteOffer,
    mut hint: airhand_proto::files::DropHint,
) {
    let id = format!("remote:{}", offer.key());
    let files: Vec<_> = offer
        .items()
        .iter()
        .filter(|entry| entry.kind == airhand_proto::files::FileKind::File)
        .map(|entry| IncomingFileSummary {
            name: entry.name().to_owned(),
            size: entry.size,
        })
        .collect();
    if files.is_empty() {
        offer.ready();
        return;
    }
    let total_size = files.iter().map(|file| file.size).sum();
    hint.auto_paste = false;
    pending_remote_drops().lock().unwrap().insert(
        id.clone(),
        PendingRemoteDrop {
            offer,
            hint,
            summary: IncomingTransferSummary {
                id,
                source: "remoteSession".into(),
                sender_name: "Remote device".into(),
                files,
                total_size,
            },
        },
    );
    notify_records_changed();
    if let Some(app) = app_handle() {
        let _ = open_or_focus(&app);
    }
}

pub fn accept_incoming_transfer(id: &str) -> Result<()> {
    if id.starts_with("remote:") {
        let pending = pending_remote_drops()
            .lock()
            .unwrap()
            .remove(id)
            .context("incoming transfer is no longer available")?;
        pending.offer.ready();
        crate::drop_sink::ingest_remote_offer(pending.offer, pending.hint);
        notify_records_changed();
        return Ok(());
    }

    let transfer_id = id
        .strip_prefix("scandrop:")
        .context("invalid incoming transfer id")?;
    let (sender_id, via_p2p, cont, ended, completed) = {
        let mut transfers = incoming_transfers().lock().unwrap();
        let transfer = transfers
            .get_mut(transfer_id)
            .context("incoming transfer is no longer available")?;
        if transfer.accepted {
            return Ok(());
        }
        let dir = crate::drop_sink::target_dir_for_item(&transfer.name, None, true);
        let dest = crate::drop_sink::allocate_unique_path(&dir, &transfer.name)?;
        let file = File::options().write(true).create_new(true).open(&dest)?;
        transfer.dest = Some(dest);
        transfer.file = Some(file);
        transfer.accepted = true;
        write_contiguous_chunks(transfer)?;
        let completed = transfer.next_contiguous == transfer.total_chunks && transfer.oos.is_empty();
        (
            transfer.sender_id.clone(),
            transfer.via_p2p,
            transfer.next_contiguous as i64 - 1,
            transfer.ended,
            completed,
        )
    };
    send_data_json_prefer_p2p(
        serde_json::json!({
            "type": "file-accept",
            "to": sender_id,
            "transferId": transfer_id,
            "receivedIndex": cont,
            "contiguousIndex": cont,
            "chunkAcks": true,
        }),
        via_p2p,
    );
    if ended {
        finish_incoming_transfer(transfer_id, completed);
    }
    notify_records_changed();
    Ok(())
}

pub fn decline_incoming_transfer(id: &str) -> Result<()> {
    if id.starts_with("remote:") {
        if let Some(pending) = pending_remote_drops().lock().unwrap().remove(id) {
            pending.offer.ready();
        }
        notify_records_changed();
        return Ok(());
    }
    let transfer_id = id
        .strip_prefix("scandrop:")
        .context("invalid incoming transfer id")?;
    let removed = incoming_transfers().lock().unwrap().remove(transfer_id);
    if let Some(transfer) = removed {
        if let Some(file) = transfer.file {
            drop(file);
        }
        if let Some(dest) = transfer.dest {
            let _ = std::fs::remove_file(dest);
        }
        send_data_json_prefer_p2p(
            serde_json::json!({
                "type": "file-decline",
                "to": transfer.sender_id,
                "transferId": transfer_id,
            }),
            false,
        );
    }
    notify_records_changed();
    Ok(())
}

// Called under the room lock. Dropping the reply sender wakes a delivery that
// would otherwise wait five minutes for consent from a disconnected device.
fn cancel_room_transfers(cancel: impl Fn(&str) -> bool) {
    consent_waiters().lock().unwrap().retain(|_, (peer, _)| !cancel(peer));
    incoming_transfers().lock().unwrap().retain(|_, tr| {
        if !cancel(&tr.sender_id) {
            return true;
        }
        drop(tr.file.take());
        if let Some(dest) = tr.dest.take() {
            let _ = std::fs::remove_file(dest);
        }
        false
    });
}

fn reconcile_room_peers(room: &mut RoomState) {
    cancel_room_transfers(|peer| !room.peers.contains_key(peer));
    room.p2p_peers.retain(|peer, _| room.peers.contains_key(peer));
    refresh_p2p_route(room);
}

fn refresh_p2p_route(room: &mut RoomState) {
    let active = room.p2p_peers.iter().next();
    room.p2p_connected = active.is_some();
    room.p2p_peer_id = active.map(|(peer, _)| peer.clone());
    room.p2p_route = active.map(|(_, route)| route.clone());
    update_status_text(room);
}

fn send_p2p_raw(kind: u8, payload: &[u8]) -> bool {
    let ch = p2p_out_channel().lock().unwrap().clone();
    let Some((_, ch)) = ch else {
        return false;
    };
    let mut buf = Vec::with_capacity(1 + payload.len());
    buf.push(kind);
    buf.extend_from_slice(payload);
    ch.send(tauri::ipc::Response::new(buf)).is_ok()
}

fn send_p2p_json(self_id: Option<&str>, mut val: serde_json::Value) -> bool {
    if let Some(obj) = val.as_object_mut() {
        if let Some(id) = self_id {
            obj.entry("from".to_string())
                .or_insert_with(|| serde_json::Value::String(id.to_string()));
        }
        obj.entry("fromDevice".to_string())
            .or_insert_with(|| serde_json::Value::String(hostname_label()));
        obj.entry("fromKind".to_string())
            .or_insert_with(|| serde_json::Value::String("desktop".to_string()));
    }
    let text = val.to_string();
    send_p2p_raw(P2P_FRAME_TEXT, text.as_bytes())
}

fn send_data_json_prefer_p2p(val: serde_json::Value, prefer_p2p: bool) {
    let (p2p_ok, self_id, ctrl_tx) = {
        let guard = active_room().lock().unwrap();
        match guard.as_ref() {
            Some(r) => (val["to"].as_str().is_some_and(|peer| r.p2p_peers.contains_key(peer)), r.self_client_id.clone(), r.ctrl_tx.clone()),
            None => (false, None, None),
        }
    };
    if prefer_p2p && p2p_ok && send_p2p_json(self_id.as_deref(), val.clone()) {
        return;
    }
    if let Some(tx) = ctrl_tx {
        let _ = tx.send(Message::Text(val.to_string().into()));
    }
}

fn update_status_text(r: &mut RoomState) {
    if !r.ws_connected {
        return;
    }
    if r.peers.is_empty() {
        r.status_text = "已连接中继，等待手机加入…".into();
    } else if r.p2p_connected {
        r.status_text = match r.p2p_route.as_deref() {
            Some("lan") => "局域网 P2P 直连 · 端到端加密".into(),
            Some("ts") => "Tailscale P2P 直连 · 端到端加密".into(),
            Some("ipv6") => "IPv6 P2P 直连 · 端到端加密".into(),
            _ => "P2P 直连 · 端到端加密".into(),
        };
    } else {
        r.status_text = "手机已连接（中继）· 端到端加密".into();
    }
}

pub fn attach_p2p_channel(label: &str, on_out: OutChannel) -> bool {
    if !matches!(label, "main" | WINDOW_LABEL) { return false; }
    let mut slot = p2p_out_channel().lock().unwrap();
    if slot.as_ref().is_some_and(|(owner, _)| owner != label) { return false; }
    *slot = Some((label.to_owned(), on_out));
    true
}

#[cfg(not(target_os = "ios"))]
pub fn release_p2p_window(app: &AppHandle, label: &str) {
    let mut slot = p2p_out_channel().lock().unwrap();
    if !slot.as_ref().is_some_and(|(owner, _)| owner == label) { return; }
    *slot = None;
    drop(slot);
    if let Some(room) = active_room().lock().unwrap().as_mut() {
        room.p2p_peers.clear();
        room.p2p_connected = false;
        room.p2p_peer_id = None;
        room.p2p_route = None;
    }
    emit_snapshot();
    let other = if label == "main" { WINDOW_LABEL } else { "main" };
    let _ = app.emit_to(other, "scandrop://bridge-available", ());
}

pub fn send_rtc_signal(raw_json: &str) -> Result<()> {
    let tx = {
        let mut guard = active_room().lock().unwrap();
        let r = guard.as_mut().context("ScanDrop room is not active")?;
        r.last_activity = Instant::now();
        r.ctrl_tx.clone().context("ScanDrop WebSocket not connected")?
    };
    tx.send(Message::Text(raw_json.to_string().into()))
        .context("send rtc signal failed")?;
    Ok(())
}

pub fn set_p2p_state(
    room_id: &str,
    connected: bool,
    peer_id: Option<String>,
    route: Option<String>,
) {
    let updated = {
        let mut guard = active_room().lock().unwrap();
        if let Some(r) = guard.as_mut().filter(|r| r.room_id == room_id) {
            if connected {
                let valid_peer = peer_id.as_deref().is_some_and(|id| r.peers.contains_key(id));
                if !valid_peer {
                    return;
                }
            }
            let Some(peer_id) = peer_id else { return };
            let changed = if connected {
                r.p2p_peers.insert(peer_id.clone(), route.clone().unwrap_or_else(|| "wan".into())) != route.clone().or_else(|| Some("wan".into()))
            } else {
                r.p2p_peers.remove(&peer_id).is_some()
            };
            if !changed {
                return;
            }
            r.last_activity = Instant::now();
            refresh_p2p_route(r);
            true
        } else {
            false
        }
    };
    if updated {

        emit_snapshot();
    }
}

pub fn handle_p2p_text(raw: &str) {
    let room_id = {
        let guard = active_room().lock().unwrap();
        match guard.as_ref() {
            Some(r) => r.room_id.clone(),
            None => return,
        }
    };
    let Ok(val) = serde_json::from_str::<serde_json::Value>(raw) else {
        return;
    };
    handle_data_text(&room_id, &val, true);
}

pub fn handle_p2p_binary(bin: &[u8]) {
    let room_id = {
        let guard = active_room().lock().unwrap();
        match guard.as_ref() {
            Some(r) => r.room_id.clone(),
            None => return,
        }
    };
    handle_data_binary(&room_id, bin, true);
}

fn app_handle() -> Option<AppHandle> {
    OPEN_REMOTE_HOOK.get()?.lock().unwrap().clone()
}

fn emit_snapshot() {
    let Some(app) = app_handle() else {
        return;
    };
    let snap = current_snapshot();
    // 同时推送给主控制台（内嵌文件传输页）与独立悬浮窗
    let _ = app.emit_to(WINDOW_LABEL, "scandrop://state", &snap);
    let _ = app.emit_to("main", "scandrop://state", &snap);
}

pub fn notify_records_changed() {
    emit_snapshot();
}

/// 规范化 `scandrop_url`（保留子路径并补齐尾部 `/`），生成 `qr_url` 与 `ws_url`。
pub fn build_urls(raw_url: &str, room_id: &str, key_b64: &str, device: &str) -> Result<(String, String, String)> {
    let trimmed = raw_url.trim();
    if trimmed.is_empty() {
        bail!("scandrop_url is empty");
    }
    let with_scheme = if trimmed.contains("://") {
        trimmed.to_string()
    } else {
        format!("https://{trimmed}")
    };
    let no_frag = with_scheme.split('#').next().unwrap_or(&with_scheme);
    let no_query = no_frag.split('?').next().unwrap_or(no_frag);
    let base_url = if no_query.ends_with('/') {
        no_query.to_string()
    } else {
        format!("{no_query}/")
    };
    let ws_base = if let Some(rest) = base_url.strip_prefix("https://") {
        format!("wss://{rest}")
    } else if let Some(rest) = base_url.strip_prefix("http://") {
        format!("ws://{rest}")
    } else {
        bail!("unsupported scheme in scandrop_url: {trimmed}");
    };
    let qr_url = format!("{base_url}?room={room_id}#k={key_b64}");
    let encoded_dev: String = device
        .bytes()
        .flat_map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                vec![b as char]
            }
            _ => format!("%{b:02X}").chars().collect(),
        })
        .collect();
    let peer_kind = if cfg!(target_os = "ios") { "mobile" } else { "desktop" };
    let ws_url = format!("{ws_base}ws?room={room_id}&device={encoded_dev}&kind={peer_kind}");
    Ok((base_url, qr_url, ws_url))
}

fn random_room_id() -> String {
    // 必须使用全小写：ScanDrop 网页端（public/app.js）解析 ?room= 时会统一 .toLowerCase()，
    // 服务端房间表若区分大小写，大写房间码会导致电脑与手机落入不同房间。
    const CHARS: &[u8] = b"abcdefghjkmnpqrstuvwxyz23456789";
    let mut rng = rand::rng();
    (0..8)
        .map(|_| CHARS[rng.random_range(0..CHARS.len())] as char)
        .collect()
}

fn random_key() -> ([u8; 32], String, String) {
    let mut key = [0u8; 32];
    rand::rng().fill(&mut key);
    let b64 = URL_SAFE_NO_PAD.encode(key);
    let fp = b64.chars().take(8).collect();
    (key, b64, fp)
}

// Include a room secret so the tag cannot correlate the device across rooms.
fn machine_tag(room: &str, key: &[u8; 32]) -> String {
    let mut digest = Sha256::new();
    digest.update(b"yunshu/scandrop/machine/v1\0");
    digest.update(room.as_bytes());
    digest.update(b"\0");
    digest.update(crate::sysinfo::transfer_identity().as_bytes());
    digest.update(key);
    URL_SAFE_NO_PAD.encode(digest.finalize())
}

fn encrypt_bytes(key: &[u8; 32], plain: &[u8]) -> Result<([u8; 12], Vec<u8>)> {
    let cipher = Aes256Gcm::new_from_slice(key).context("bad AES key")?;
    let mut iv = [0u8; 12];
    rand::rng().fill(&mut iv);
    let nonce = Nonce::from_slice(&iv);
    let ct = cipher
        .encrypt(nonce, plain)
        .map_err(|_| anyhow::anyhow!("AES-GCM encrypt failed"))?;
    Ok((iv, ct))
}

fn decrypt_bytes(key: &[u8; 32], iv: &[u8], ct: &[u8]) -> Result<Vec<u8>> {
    if iv.len() != 12 {
        bail!("invalid IV length {}", iv.len());
    }
    let cipher = Aes256Gcm::new_from_slice(key).context("bad AES key")?;
    let nonce = Nonce::from_slice(iv);
    cipher
        .decrypt(nonce, ct)
        .map_err(|_| anyhow::anyhow!("AES-GCM decrypt failed"))
}

fn encrypt_payload(key: &[u8; 32], plain: &[u8]) -> Result<EncPayload> {
    let (iv, ct) = encrypt_bytes(key, plain)?;
    Ok(EncPayload {
        enc: true,
        iv: URL_SAFE_NO_PAD.encode(iv),
        data: URL_SAFE_NO_PAD.encode(ct),
    })
}

fn decrypt_payload(key: &[u8; 32], payload: &EncPayload) -> Result<Vec<u8>> {
    if !payload.enc {
        bail!("plaintext payload refused (E2EE required)");
    }
    let iv = URL_SAFE_NO_PAD.decode(&payload.iv)?;
    let ct = URL_SAFE_NO_PAD.decode(&payload.data)?;
    decrypt_bytes(key, &iv, &ct)
}

/// 与 `scan-drop/public/app.js` `packChunkFrame` 字节级对齐：
/// `[2B idLen BE][idBytes UTF-8][4B chunkIndex BE][1B ivLen=12][12B ivBytes][ciphertext+tag]`
pub fn pack_chunk_frame(transfer_id: &str, chunk_index: u32, iv: &[u8; 12], cipher: &[u8]) -> Vec<u8> {
    let id_bytes = transfer_id.as_bytes();
    let mut out = Vec::with_capacity(2 + id_bytes.len() + 4 + 1 + 12 + cipher.len());
    out.extend_from_slice(&(id_bytes.len() as u16).to_be_bytes());
    out.extend_from_slice(id_bytes);
    out.extend_from_slice(&chunk_index.to_be_bytes());
    out.push(12u8);
    out.extend_from_slice(iv);
    out.extend_from_slice(cipher);
    out
}

pub fn unpack_chunk_frame(buf: &[u8]) -> Result<(String, u32, Vec<u8>, &[u8])> {
    if buf.len() < 7 {
        bail!("chunk frame too short");
    }
    let id_len = u16::from_be_bytes([buf[0], buf[1]]) as usize;
    let mut off = 2;
    let id_end = off + id_len;
    if buf.len() < id_end + 5 {
        bail!("truncated chunk header");
    }
    let id = std::str::from_utf8(&buf[off..id_end])?.to_string();
    off = id_end;
    let chunk_index = u32::from_be_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]]);
    off += 4;
    let iv_len = buf[off] as usize;
    off += 1;
    if buf.len() < off + iv_len {
        bail!("truncated chunk IV");
    }
    let iv = buf[off..off + iv_len].to_vec();
    let payload = &buf[off + iv_len..];
    Ok((id, chunk_index, iv, payload))
}

#[cfg(not(target_os = "ios"))]
fn read_clipboard_preview_once() -> ClipboardPreview {
    if let Some(files) = crate::clipboard::read_copied_files_any() {
        let first = files
            .first()
            .and_then(|p| p.file_name())
            .and_then(|s| s.to_str())
            .unwrap_or("file");
        let summary = if files.len() == 1 {
            format!("文件：{first}")
        } else {
            format!("{} 个文件：{first} 等", files.len())
        };
        return ClipboardPreview {
            kind: "files".into(),
            summary,
            text: None,
            image_width: None,
            image_height: None,
        };
    }
    if let Ok((w, h, _)) = crate::clipboard::read_image_rgba() {
        return ClipboardPreview {
            kind: "image".into(),
            summary: format!("截图位图 ({w}×{h})"),
            text: None,
            image_width: Some(w),
            image_height: Some(h),
        };
    }
    if let Ok(text) = crate::clipboard::get_text() {
        let trimmed = text.trim();
        if !trimmed.is_empty() {
            let preview: String = trimmed.chars().take(30).collect();
            let summary = if trimmed.chars().count() > 30 {
                format!("{preview}…")
            } else {
                preview
            };
            return ClipboardPreview {
                kind: "text".into(),
                summary,
                text: Some(text),
                image_width: None,
                image_height: None,
            };
        }
    }
    ClipboardPreview {
        kind: "none".into(),
        summary: "剪贴板暂无可发送内容".into(),
        text: None,
        image_width: None,
        image_height: None,
    }
}

fn hostname_label() -> String {
    let (name, os) = crate::sysinfo::host_identity();
    if name.is_empty() { os } else { name }
}

pub fn current_snapshot() -> ScanDropSnapshot {
    let cfg = crate::config::drop_settings();
    let url_locked = crate::config::addresses_locked();
    let exposed_url = if url_locked {
        String::new()
    } else {
        cfg.scandrop_url.clone()
    };
    let records = crate::drop_sink::recent_records();
    let incoming_transfers = incoming_transfer_summaries();
    let (remote_peer_count, remote_peer_name) = remote_controllers_summary();
    let guard = active_room().lock().unwrap();
    if let Some(r) = guard.as_ref() {
        let mut peer_names: Vec<_> = r.peers.values().cloned().collect();
        peer_names.sort();
        let peer_name = peer_names.first().cloned();
        let mut peer_ids: Vec<String> = r.peers.keys().cloned().collect();
        peer_ids.sort();
        ScanDropSnapshot {
            room_generation: ROOM_GENERATION.load(Ordering::Acquire),
            configured: !r.base_url.is_empty(),
            scandrop_url: exposed_url,
            scandrop_url_locked: url_locked,
            scandrop_hotkey: cfg.scandrop_hotkey,
            scandrop_float_enabled: cfg.scandrop_float_enabled,
            drop_temp_days: cfg.drop_temp_days,
            room_id: r.room_id.clone(),
            account_room: r.account_owner.is_some(),
            relay_allowed: r.relay_allowed,
            self_client_id: r.self_client_id.clone(),
            qr_url: r.qr_url.clone(),
            ws_connected: r.ws_connected,
            peer_count: r.peers.len(),
            peer_ids,
            peer_name,
            peer_names,
            remote_peer_count,
            remote_peer_name,
            p2p_connected: r.p2p_connected,
            p2p_route: r.p2p_route.clone(),
            status_text: r.status_text.clone(),
            error_text: r.error_text.clone(),
            clip_preview: r.clip_preview.clone(),
            auto_send_on_join: r.auto_send_on_join,
            records,
            incoming_transfers,
        }
    } else {
        ScanDropSnapshot {
            room_generation: ROOM_GENERATION.load(Ordering::Acquire),
            configured: !cfg.scandrop_url.trim().is_empty(),
            scandrop_url: exposed_url,
            scandrop_url_locked: url_locked,
            scandrop_hotkey: cfg.scandrop_hotkey,
            scandrop_float_enabled: cfg.scandrop_float_enabled,
            drop_temp_days: cfg.drop_temp_days,
            room_id: String::new(),
            account_room: false,
            relay_allowed: None,
            self_client_id: None,
            qr_url: String::new(),
            ws_connected: false,
            peer_count: 0,
            peer_ids: Vec::new(),
            peer_name: None,
            peer_names: Vec::new(),
            remote_peer_count,
            remote_peer_name,
            p2p_connected: false,
            p2p_route: None,
            status_text: "未启动".into(),
            error_text: None,
            clip_preview: ClipboardPreview {
                kind: "none".into(),
                summary: String::new(),
                text: None,
                image_width: None,
                image_height: None,
            },
            auto_send_on_join: false,
            records,
            incoming_transfers,
        }
    }
}

/// 确保后端已启动 ScanDrop 房间并返回最新快照（供主窗口内嵌页与独立浮窗单次异步调用，不阻塞主线程）
pub async fn ensure_room_and_snapshot() -> ScanDropSnapshot {
    let needs_start = {
        let mut guard = active_room().lock().unwrap();
        if let Some(r) = guard.as_mut() {
            r.last_activity = Instant::now();
            r.qr_url.is_empty() && !crate::config::drop_settings().scandrop_url.trim().is_empty()
        } else {
            true
        }
    };
    if needs_start && crate::config::auth_required() {
        ensure_account_room().await;
    } else if needs_start {
        start_or_refresh_room();
    } else {
        spawn_clipboard_preview_refresh();
    }
    current_snapshot()
}

/// 在全屏/游戏窗口前台运行时智能隐藏悬浮球/悬浮窗，退出全屏后自动恢复
#[cfg(windows)]
fn is_foreground_fullscreen() -> bool {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
    };
    use windows::Win32::UI::Shell::{
        QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetClassNameW, GetDesktopWindow, GetForegroundWindow, GetShellWindow, GetWindowRect,
        GetWindowThreadProcessId,
    };

    unsafe {
        if let Ok(state) = SHQueryUserNotificationState() {
            if state == QUNS_RUNNING_D3D_FULL_SCREEN {
                return true;
            }
        }
        let fg = GetForegroundWindow();
        if fg.0.is_null() || fg == GetDesktopWindow() || fg == GetShellWindow() {
            return false;
        }
        // 不把本程序自身窗口当成全屏游戏
        let mut fg_pid = 0u32;
        GetWindowThreadProcessId(fg, Some(&mut fg_pid));
        if fg_pid == std::process::id() {
            return false;
        }
        let mut cls = [0u16; 64];
        let len = GetClassNameW(fg, &mut cls) as usize;
        if len > 0 {
            let name = String::from_utf16_lossy(&cls[..len]);
            if matches!(name.as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd") {
                return false;
            }
        }
        let mut rect = RECT::default();
        if GetWindowRect(fg, &mut rect).is_err() {
            return false;
        }
        let mon = MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(mon, &mut info).as_bool() {
            return false;
        }
        let m = info.rcMonitor;
        rect.left <= m.left && rect.top <= m.top && rect.right >= m.right && rect.bottom >= m.bottom
    }
}

#[cfg(not(windows))]
fn is_foreground_fullscreen() -> bool {
    false
}

static FULLSCREEN_WATCHER_RUNNING: AtomicBool = AtomicBool::new(false);

struct FullscreenWatcherGuard;
impl Drop for FullscreenWatcherGuard {
    fn drop(&mut self) {
        FULLSCREEN_WATCHER_RUNNING.store(false, Ordering::Release);
    }
}

/// 轮询前台全屏/游戏状态：检测到其他应用全屏时自动隐藏独立快传浮窗，退出全屏后恢复显示
#[cfg(not(target_os = "ios"))]
fn spawn_fullscreen_watcher(app: AppHandle) {
    if FULLSCREEN_WATCHER_RUNNING.swap(true, Ordering::AcqRel) {
        return;
    }
    tauri::async_runtime::spawn(async move {
        let _guard = FullscreenWatcherGuard;
        let mut hidden_for_fs = false;
        loop {
            tokio::time::sleep(Duration::from_millis(1200)).await;
            if WINDOW_CLOSING.load(Ordering::Acquire) {
                return;
            }
            let Some(win) = app.get_webview_window(WINDOW_LABEL) else {
                return;
            };
            let opened_recently = now_unix_ms().saturating_sub(LAST_OPEN_MS.load(Ordering::Acquire)) < 4_000;
            let fs = tokio::task::spawn_blocking(is_foreground_fullscreen)
                .await
                .unwrap_or(false);
            if fs && !hidden_for_fs {
                if !opened_recently && !win.is_focused().unwrap_or(false) && win.is_visible().unwrap_or(false) {
                    let _ = win.hide();
                    hidden_for_fs = true;
                }
            } else if !fs && hidden_for_fs {
                if !WINDOW_CLOSING.load(Ordering::Acquire) {
                    let _ = win.show();
                }
                hidden_for_fs = false;
            }
        }
    });
}

/// 切换独立浮窗为「文件传输球」紧凑模式 / 完整展开模式
#[cfg(not(target_os = "ios"))]
pub fn set_window_compact(app: &AppHandle, compact: bool) -> Result<()> {
    let Some(win) = app.get_webview_window(WINDOW_LABEL) else {
        return Ok(());
    };
    if compact {
        let _ = win.set_resizable(false);
        let _ = win.set_min_size(Some(tauri::LogicalSize::new(56.0, 56.0)));
        let _ = win.set_size(tauri::LogicalSize::new(62.0, 62.0));
    } else {
        let _ = win.set_min_size(Some(tauri::LogicalSize::new(320.0, 420.0)));
        let _ = win.set_size(tauri::LogicalSize::new(376.0, 540.0));
        let _ = win.set_resizable(true);
    }
    Ok(())
}

/// 确保已有活跃 ScanDrop 房间并返回 `(room_id, key_b64)`（供本机一码双联配对二维码嵌入，扫一次同时配对远控与文件快传）
pub fn ensure_room_credentials() -> Option<(String, String)> {
    if crate::config::drop_settings().scandrop_url.trim().is_empty() {
        return None;
    }
    let credentials = || {
        let mut guard = active_room().lock().unwrap();
        let room = guard.as_mut()?;
        if room.account_owner.is_some() || room.qr_url.is_empty() || room.key_b64.is_empty() {
            return None;
        }
        room.last_activity = Instant::now();
        Some((room.room_id.clone(), room.key_b64.clone()))
    };
    let existing = credentials();
    if existing.is_some() || crate::config::auth_required() {
        return existing;
    }
    start_or_refresh_room();
    credentials()
}

/// 加入对端提供的指定 ScanDrop 房间（用于 Windows 扫描/导入 Android 一码双联二维码时自动连入快传房间）
pub fn join_room_with_credentials(raw_room_id: &str, raw_key_b64: &str) -> Result<ScanDropSnapshot> {
    join_room(raw_room_id, raw_key_b64, None, None, None, ROOM_GENERATION.load(Ordering::Acquire))
}

/// Join an account room only after the broker confirms that its credentials belong to
/// the currently authenticated account. The room key in the QR is not sufficient to
/// enter an account room because the WebSocket admission ticket remains server-issued.
pub async fn join_room_from_invite(
    raw_room_id: &str,
    raw_key_b64: &str,
    account_room: bool,
) -> Result<ScanDropSnapshot> {
    if !account_room {
        return join_room_with_credentials(raw_room_id, raw_key_b64);
    }
    let room_id = raw_room_id.trim().to_ascii_lowercase();
    if room_id.len() != 32 || !room_id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        bail!("invalid account room id");
    }

    let generation = ROOM_GENERATION.load(Ordering::Acquire);
    let session = crate::account::load_session().ok_or_else(|| anyhow::anyhow!("AUTH:unauthorized"))?;
    let cfg = crate::config::try_link().ok_or_else(|| anyhow::anyhow!("account relay is not configured"))?;
    let credentials = airhand_link::net::account_room(&cfg)
        .await
        .ok_or_else(|| anyhow::anyhow!("account room authorization failed"))?;
    let expected_room = credentials.id.iter().map(|byte| format!("{byte:02x}")).collect::<String>();
    let expected_key = URL_SAFE_NO_PAD.encode(credentials.key);
    let supplied_key = raw_key_b64.trim().trim_end_matches('=');
    let key_matches = supplied_key.len() == expected_key.len()
        && supplied_key
            .bytes()
            .zip(expected_key.bytes())
            .fold(0u8, |difference, (left, right)| difference | (left ^ right))
            == 0;
    if room_id != expected_room || !key_matches {
        bail!("account room belongs to a different account");
    }
    if crate::account::current_token().as_deref() != Some(session.access_token.as_str()) {
        bail!("account session changed during room lookup");
    }
    let ticket = credentials
        .ws_ticket
        .filter(|value| !value.is_empty())
        .ok_or_else(|| anyhow::anyhow!("account room authorization ticket is missing"))?;
    join_room(
        &room_id,
        &expected_key,
        Some(&session.user_id),
        credentials.relay_allowed,
        Some(ticket),
        generation,
    )
}

fn join_room(
    raw_room_id: &str,
    raw_key_b64: &str,
    owner: Option<&str>,
    relay_allowed: Option<bool>,
    ws_ticket: Option<String>,
    generation: u64,
) -> Result<ScanDropSnapshot> {
    let cfg = crate::config::drop_settings();
    if cfg.scandrop_url.trim().is_empty() {
        bail!("ScanDrop service URL is not configured");
    }
    let room_id = raw_room_id.trim().to_ascii_lowercase();
    if room_id.is_empty()
        || room_id.len() > 32
        || !room_id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        bail!("invalid ScanDrop room id");
    }
    let key_b64 = raw_key_b64.trim().trim_end_matches('=').to_string();
    let decoded = URL_SAFE_NO_PAD
        .decode(&key_b64)
        .context("invalid ScanDrop room key")?;
    if decoded.len() != 32 {
        bail!("invalid ScanDrop key length");
    }
    let mut key_bytes = [0u8; 32];
    key_bytes.copy_from_slice(&decoded);
    let key_fp: String = key_b64.chars().take(8).collect();
    let host = hostname_label();
    let (base_url, mut qr_url, ws_url) = build_urls(&cfg.scandrop_url, &room_id, &key_b64, &host)?;
    if owner.is_some() {
        qr_url = format!("{base_url}?room={room_id}&account=1#k={key_b64}");
    }

    let stop = Arc::new(AtomicBool::new(false));
    let wake = Arc::new(Notify::new());
    let preview = ClipboardPreview {
        kind: "none".into(),
        summary: "正在读取剪贴板…".into(),
        text: None,
        image_width: None,
        image_height: None,
    };

    {
        let mut guard = active_room().lock().unwrap();
        if owner.is_some() {
            if crate::account::load_session().as_ref().map(|session| session.user_id.as_str()) != owner
                || ws_ticket.as_deref().is_none_or(str::is_empty)
            {
                bail!("account session changed during room lookup");
            }
            if let Some(room) = guard.as_mut().filter(|room| {
                room.account_owner.as_deref() == owner && room.room_id == room_id
                    && room.key_b64 == key_b64 && room.base_url == base_url
            }) {
                if ROOM_GENERATION.load(Ordering::Acquire) == generation {
                    room.ws_ticket = ws_ticket;
                    room.relay_allowed = relay_allowed;
                }
                drop(guard);
                return Ok(current_snapshot());
            }
        }
        if ROOM_GENERATION.load(Ordering::Acquire) != generation {
            bail!("room changed during lookup");
        }
        ROOM_GENERATION.fetch_add(1, Ordering::AcqRel);
        if let Some(mut old) = guard.take() {
            old.stop.store(true, Ordering::Release);
            old.key_bytes.fill(0);
            old.wake.notify_one();
        }
        cancel_room_transfers(|_| true);
        *guard = Some(RoomState {
            account_owner: owner.map(str::to_owned),
            relay_allowed,
            ws_ticket,
            room_id: room_id.clone(),
            self_client_id: None,
            key_bytes,
            key_b64,
            key_fp,
            base_url,
            qr_url,
            ws_connected: false,
            peers: HashMap::new(),
            same_machine_peers: HashSet::new(),
            p2p_connected: false,
            p2p_peer_id: None,
            p2p_route: None,
            p2p_peers: HashMap::new(),
            status_text: "正在连接中继…".to_string(),
            error_text: None,
            clip_preview: preview,
            auto_send_on_join: false,
            auto_sent_once: false,
            last_activity: Instant::now(),
            ctrl_tx: None,
            data_tx: None,
            stop: stop.clone(),
            wake: wake.clone(),
        });
    }

    tauri::async_runtime::spawn(run_ws_loop(room_id, ws_url, stop, wake));
    emit_snapshot();
    spawn_clipboard_preview_refresh();
    Ok(current_snapshot())
}

pub fn start_or_refresh_room() {
    let generation = {
        let guard = active_room().lock().unwrap();
        if guard.as_ref().is_some_and(|r| r.account_owner.is_some()) {
            refresh_account_room();
            return;
        }
        ROOM_GENERATION.load(Ordering::Acquire)
    };
    let cfg = crate::config::drop_settings();
    let preview = ClipboardPreview {
        kind: "none".into(),
        summary: "正在读取剪贴板…".into(),
        text: None,
        image_width: None,
        image_height: None,
    };
    let room_id = random_room_id();
    let (key_bytes, key_b64, key_fp) = random_key();
    let host = hostname_label();

    let (base_url, qr_url, ws_url, err_text) = if cfg.scandrop_url.trim().is_empty() {
        (String::new(), String::new(), String::new(), None)
    } else {
        match build_urls(&cfg.scandrop_url, &room_id, &key_b64, &host) {
            Ok((b, q, w)) => (b, q, w, None),
            Err(e) => (String::new(), String::new(), String::new(), Some(e.to_string())),
        }
    };

    let stop = Arc::new(AtomicBool::new(false));
    let wake = Arc::new(Notify::new());
    let should_spawn = !ws_url.is_empty();
    let status_text = if should_spawn {
        "正在连接中继…".to_string()
    } else {
        "请先填写 ScanDrop 服务地址".to_string()
    };

    {
        let mut guard = active_room().lock().unwrap();
        if ROOM_GENERATION.load(Ordering::Acquire) != generation { return; }
        ROOM_GENERATION.fetch_add(1, Ordering::AcqRel);
        if let Some(mut old) = guard.take() {
            old.stop.store(true, Ordering::Release);
            old.key_bytes.fill(0);
            old.wake.notify_one();
        }
        cancel_room_transfers(|_| true);
        *guard = Some(RoomState {
            account_owner: None,
            relay_allowed: None,
            ws_ticket: None,
            room_id: room_id.clone(),
            self_client_id: None,
            key_bytes,
            key_b64,
            key_fp,
            base_url,
            qr_url,
            ws_connected: false,
            peers: HashMap::new(),
            same_machine_peers: HashSet::new(),
            p2p_connected: false,
            p2p_peer_id: None,
            p2p_route: None,
            p2p_peers: HashMap::new(),
            status_text,
            error_text: err_text,
            clip_preview: preview,
            auto_send_on_join: false,
            auto_sent_once: false,
            last_activity: Instant::now(),
            ctrl_tx: None,
            data_tx: None,
            stop: stop.clone(),
            wake: wake.clone(),
        });
    }

    if should_spawn {
        tauri::async_runtime::spawn(run_ws_loop(room_id, ws_url, stop, wake));
    }
    emit_snapshot();
    spawn_clipboard_preview_refresh();
}

/// 立即隐藏并异步销毁悬浮窗（不强制清空正在给主窗口内嵌页使用的房间，由 Destroyed 回调统一按主窗状态决定）
#[cfg(not(target_os = "ios"))]
pub fn close_window(app: &AppHandle) {
    let main_open = app.get_webview_window("main").is_some();
    if !main_open && !active_room().lock().unwrap().as_ref().is_some_and(|room| room.account_owner.is_some()) {
        cleanup_room_state();
    }
    if WINDOW_CLOSING.swap(true, Ordering::AcqRel) {
        if let Some(win) = app.get_webview_window(WINDOW_LABEL) {
            let _ = win.hide();
        }
        return;
    }
    let app = app.clone();
    // 放到异步任务中先 hide 再 destroy，避免从悬浮窗自身 IPC 命令同步 destroy() 时在 Windows WebView2 上死锁
    tauri::async_runtime::spawn(async move {
        if let Some(win) = app.get_webview_window(WINDOW_LABEL) {
            let _ = win.hide();
            if win.destroy().is_err() {
                let _ = win.close();
            }
        } else {
            WINDOW_CLOSING.store(false, Ordering::Release);
        }
        // 兜底：若系统未触发 Destroyed 回调，等待最多 1.5s 后复位 WINDOW_CLOSING 防止永久锁死
        for _ in 0..30 {
            if !WINDOW_CLOSING.load(Ordering::Acquire) || app.get_webview_window(WINDOW_LABEL).is_none() {
                WINDOW_CLOSING.store(false, Ordering::Release);
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        WINDOW_CLOSING.store(false, Ordering::Release);
    });
}

#[cfg(not(target_os = "ios"))]
pub fn destroy_room_and_window(app: &AppHandle) {
    cleanup_room_state();
    close_window(app);
}

/// 进程退出或让位时同步销毁浮窗并清理临时 WebView 数据目录
#[cfg(not(target_os = "ios"))]
pub fn shutdown(app: &AppHandle) {
    cleanup_room_state();
    if let Some(win) = app.get_webview_window(WINDOW_LABEL) {
        let _ = win.destroy();
    }
    let dirs = std::mem::take(&mut *webview_dirs().lock().unwrap());
    for d in dirs {
        crate::ephemeral::remove_with_retry(&d, Duration::from_secs(3));
    }
}

#[cfg(not(target_os = "ios"))]
pub fn open_or_focus(app: &AppHandle) -> Result<()> {
    LAST_OPEN_MS.store(now_unix_ms(), Ordering::Release);

    // 若旧窗口正在销毁中，绝不复活垂死句柄，进入下方异步分支等旧窗口销毁完毕后再新建
    if !WINDOW_CLOSING.load(Ordering::Acquire)
        && let Some(win) = app.get_webview_window(WINDOW_LABEL)
    {
        let has_room = {
            let mut guard = active_room().lock().unwrap();
            if let Some(r) = guard.as_mut() {
                r.last_activity = Instant::now();
                true
            } else {
                false
            }
        };
        if !has_room {
            tauri::async_runtime::spawn(ensure_room_and_snapshot());
        } else {
            emit_snapshot();
            spawn_clipboard_preview_refresh();
        }
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            if !WINDOW_CLOSING.load(Ordering::Acquire)
                && let Some(w) = app.get_webview_window(WINDOW_LABEL)
            {
                let _ = w.unminimize();
                let _ = w.show();
                let _ = w.set_focus();
            }
        });
        drop(win);
        return Ok(());
    }

    // 防止连续双击或快捷键连按并发建两个窗口
    if WINDOW_OPENING.swap(true, Ordering::AcqRel) {
        return Ok(());
    }

    let app = app.clone();
    // Windows 上在主线程同步创建 WebView2 会死锁（与 open_console 相同），必须放到异步任务中创建
    tauri::async_runtime::spawn(async move {
        let _opening_guard = WindowOpeningGuard;

        // 若旧窗口正在销毁，先等待最多 600ms 让 WebView2 完成释放，避免标签冲突或复用僵死窗口
        for _ in 0..30 {
            if !WINDOW_CLOSING.load(Ordering::Acquire) && app.get_webview_window(WINDOW_LABEL).is_none() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        // 等待期间如果窗口最终存活且未在关闭，直接聚焦返回
        if !WINDOW_CLOSING.load(Ordering::Acquire)
            && let Some(w) = app.get_webview_window(WINDOW_LABEL)
        {
            let _ = w.unminimize();
            let _ = w.show();
            let _ = w.set_focus();
            return;
        }

        // 确保房间存在并刷新活跃时间（避免空闲监测刚打开就误杀）
        let has_room = {
            let mut guard = active_room().lock().unwrap();
            if let Some(r) = guard.as_mut() {
                r.last_activity = Instant::now();
                true
            } else {
                false
            }
        };
        if !has_room {
            tauri::async_runtime::spawn(ensure_room_and_snapshot());
        }

        let mut builder = WebviewWindowBuilder::new(
            &app,
            WINDOW_LABEL,
            WebviewUrl::App("index.html?scandrop=1".into()),
        );
        // 每个窗口实例绑定自己独立的临时目录，销毁时只清理自己的目录，绝不误删新窗口的目录导致 WebView2 闪退
        #[cfg(not(target_os = "macos"))]
        let own_dir: Option<PathBuf> = {
            let dir = crate::ephemeral::new_dir();
            webview_dirs().lock().unwrap().push(dir.clone());
            builder = builder.data_directory(dir.clone());
            Some(dir)
        };
        #[cfg(target_os = "macos")]
        let own_dir: Option<PathBuf> = None;

        #[cfg(windows)]
        let builder = builder.additional_browser_args("--no-proxy-server");

        let built = builder
            .title("AirHand × ScanDrop")
            .initialization_script(format!(
                "window.__AIRHAND_LANG__ = {:?}; window.__AIRHAND_THEME__ = {:?};",
                crate::i18n::current().code(),
                crate::current_theme_mode()
            ))
            .decorations(false)
            .shadow(true)
            .incognito(true)
            .theme(crate::tauri_window_theme(&crate::current_theme_mode()))
            .inner_size(372.0, 536.0)
            .min_inner_size(320.0, 420.0)
            .center()
            .resizable(true)
            .always_on_top(true)
            .build();

        match built {
            Ok(win) => {
                LAST_OPEN_MS.store(now_unix_ms(), Ordering::Release);
                let _ = win.set_focus();
                let app_for_ev = app.clone();
                let dir_for_ev = own_dir.clone();
                win.on_window_event(move |ev| match ev {
                    tauri::WindowEvent::CloseRequested { api, .. } => {
                        // 拦截系统/前端 close()，改走先 hide 再异步 destroy，杜绝 Windows WebView2 关闭卡死或关不掉
                        api.prevent_close();
                        close_window(&app_for_ev);
                    }
                    tauri::WindowEvent::Destroyed => {
                        WINDOW_CLOSING.store(false, Ordering::Release);
                        // 主控制台还开着时保留房间供内嵌「文件快传」页继续使用；仅清理本窗口自己的临时目录
                        let main_open = app_for_ev.get_webview_window("main").is_some();
                        if !main_open && !active_room().lock().unwrap().as_ref().is_some_and(|room| room.account_owner.is_some()) {
                            cleanup_room_state();
                        }
                        if let Some(d) = dir_for_ev.as_deref() {
                            remove_webview_dir(d);
                        }
                    }
                    _ => {}
                });
                spawn_idle_watcher(app.clone());
                spawn_fullscreen_watcher(app.clone());
            }
            Err(e) => {
                warn!("can't open ScanDrop window: {e:#}");
                let main_open = app.get_webview_window("main").is_some();
                if !main_open && !active_room().lock().unwrap().as_ref().is_some_and(|room| room.account_owner.is_some()) {
                    cleanup_room_state();
                }
                if let Some(d) = own_dir.as_deref() {
                    remove_webview_dir(d);
                }
            }
        }
    });

    Ok(())
}

#[cfg(not(target_os = "ios"))]
pub fn toggle_window(app: &AppHandle) -> Result<()> {
    if !crate::config::drop_settings().scandrop_float_enabled {
        return Ok(());
    }
    if !WINDOW_CLOSING.load(Ordering::Acquire)
        && let Some(win) = app.get_webview_window(WINDOW_LABEL)
        && win.is_visible().unwrap_or(false)
    {
        close_window(app);
        return Ok(());
    }
    open_or_focus(app)
}

fn spawn_clipboard_preview_refresh() {
    static REFRESHING: AtomicBool = AtomicBool::new(false);
    if REFRESHING.swap(true, Ordering::AcqRel) {
        return;
    }
    tauri::async_runtime::spawn(async {
        struct Guard;
        impl Drop for Guard {
            fn drop(&mut self) {
                REFRESHING.store(false, Ordering::Release);
            }
        }
        let _guard = Guard;
        if let Ok(Ok(preview)) = tokio::time::timeout(
            Duration::from_millis(900),
            tokio::task::spawn_blocking(read_clipboard_preview_once),
        )
        .await
        {
            let updated = {
                let mut guard = active_room().lock().unwrap();
                if let Some(r) = guard.as_mut() {
                    r.clip_preview = preview;
                    r.last_activity = Instant::now();
                    true
                } else {
                    false
                }
            };
            if updated {
                emit_snapshot();
            }
        } else {
            // 剪贴板被其他应用占用或延迟渲染卡住时立即回退提示，绝不一直停留在「正在读取剪贴板…」
            let updated = {
                let mut guard = active_room().lock().unwrap();
                if let Some(r) = guard.as_mut() {
                    if r.clip_preview.summary.contains("正在读取") {
                        r.clip_preview = ClipboardPreview {
                            kind: "none".into(),
                            summary: "剪贴板繁忙，可点击右侧刷新".into(),
                            text: None,
                            image_width: None,
                            image_height: None,
                        };
                        true
                    } else {
                        false
                    }
                } else {
                    false
                }
            };
            if updated {
                emit_snapshot();
            }
        }
    });
}

pub fn refresh_clipboard_preview() {
    spawn_clipboard_preview_refresh();
}

fn has_scandrop_peer() -> bool {
    let guard = active_room().lock().unwrap();
    guard
        .as_ref()
        .is_some_and(|r| r.ws_connected && !r.peers.is_empty())
}

pub fn send_text_message(text: &str) -> Result<()> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        bail!("text is empty");
    }
    let has_drop = has_scandrop_peer();
    let via_remote = !has_drop && push_to_remote_controllers_text(trimmed.to_string());
    let via_scandrop = if has_drop {
        send_text_to_room(trimmed)?;
        true
    } else {
        false
    };
    if !via_remote && !via_scandrop {
        bail!("尚未连接手机或平板，请先扫码配对或在手机端连接本机");
    }
    if let Some(r) = active_room().lock().unwrap().as_mut() {
        r.last_activity = Instant::now();
    }
    let is_url = crate::drop_sink::is_pure_url(trimmed);
    let preview: String = trimmed.chars().take(120).collect();
    crate::drop_sink::record_outgoing(
        if is_url {
            crate::drop_sink::DropKind::Url
        } else {
            crate::drop_sink::DropKind::Text
        },
        if is_url {
            if via_remote && !via_scandrop {
                "已远控直传链接".into()
            } else {
                "已发送链接".into()
            }
        } else if via_remote && !via_scandrop {
            "已远控直传文本".into()
        } else {
            "已发送文本".into()
        },
        preview,
        None,
        is_url.then(|| trimmed.to_string()),
    );
    Ok(())
}

pub fn send_blob_file(name: &str, mime: &str, data: Vec<u8>) -> Result<()> {
    let safe_name = if name.trim().is_empty() { "file" } else { name.trim() };
    let mime_str = if mime.trim().is_empty() {
        "application/octet-stream"
    } else {
        mime.trim()
    };
    let size = data.len();
    let has_remote = remote_controllers_summary().0 > 0;
    let has_drop = has_scandrop_peer();
    if !has_remote && !has_drop {
        bail!("尚未连接手机或平板，请先扫码配对或在手机端连接本机");
    }
    let mut staged_path: Option<PathBuf> = None;
    let mut via_remote = false;
    if has_remote && !has_drop {
        let temp_path = crate::drop_sink::stage_outgoing_temp_file(safe_name, &data)?;
        if push_to_remote_controllers_files(vec![temp_path.clone()]) {
            via_remote = true;
            staged_path = Some(temp_path);
        }
    }
    let mut via_scandrop = false;
    if has_drop {
        send_memory_file_to_room(safe_name, mime_str, &data)?;
        via_scandrop = true;
    }
    if !via_remote && !via_scandrop {
        bail!("尚未连接手机或平板，请先扫码配对或在手机端连接本机");
    }
    if let Some(r) = active_room().lock().unwrap().as_mut() {
        r.last_activity = Instant::now();
    }
    let is_img = mime_str.starts_with("image/");
    let prefix = if via_remote && !via_scandrop {
        "已远控直传"
    } else {
        "已发送"
    };
    crate::drop_sink::record_outgoing(
        if is_img {
            crate::drop_sink::DropKind::Image
        } else {
            crate::drop_sink::DropKind::File
        },
        safe_name.to_string(),
        format!("{prefix} · {}", format_bytes(size as u64)),
        staged_path,
        None,
    );
    Ok(())
}

fn format_bytes(n: u64) -> String {
    if n < 1024 {
        format!("{n} B")
    } else if n < 1024 * 1024 {
        format!("{:.1} KB", n as f64 / 1024.0)
    } else {
        format!("{:.1} MB", n as f64 / (1024.0 * 1024.0))
    }
}

pub fn set_auto_send_on_join(on: bool) {
    let mut guard = active_room().lock().unwrap();
    if let Some(r) = guard.as_mut() {
        r.auto_send_on_join = on;
        r.last_activity = Instant::now();
    }
    drop(guard);
    emit_snapshot();
}

#[cfg(not(target_os = "ios"))]
pub fn send_clipboard_now() -> Result<()> {
    let fresh = read_clipboard_preview_once();
    {
        let mut guard = active_room().lock().unwrap();
        if let Some(r) = guard.as_mut() {
            r.last_activity = Instant::now();
            r.clip_preview = fresh.clone();
        }
    }
    emit_snapshot();
    match fresh.kind.as_str() {
        "files" => {
            let files = crate::clipboard::read_copied_files_any()
                .context("剪贴板中暂无可发送文件")?;
            send_local_files(files)?;
        }
        "text" => {
            if let Some(text) = fresh.text {
                send_text_message(&text)?;
            }
        }
        "image" => {
            let (w, h, rgba) = crate::clipboard::read_image_rgba()?;
            let mut png_bytes = Vec::new();
            image::DynamicImage::ImageRgba8(
                image::RgbaImage::from_raw(w as u32, h as u32, rgba)
                    .context("invalid clipboard RGBA image")?,
            )
            .write_to(&mut std::io::Cursor::new(&mut png_bytes), image::ImageFormat::Png)?;
            let ts = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let name = format!("clipboard_{ts}.png");
            send_blob_file(&name, "image/png", png_bytes)?;
        }
        _ => bail!("剪贴板暂无可发送内容"),
    }
    Ok(())
}

#[cfg(not(target_os = "ios"))]
pub fn send_local_files(paths: Vec<PathBuf>) -> Result<()> {
    let files: Vec<PathBuf> = paths.into_iter().filter(|p| p.is_file()).collect();
    if files.is_empty() {
        bail!("未检测到可发送的文件（暂不支持直接拖入空文件夹）");
    }
    let has_remote = remote_controllers_summary().0 > 0;
    let has_drop = has_scandrop_peer();
    if !has_remote && !has_drop {
        bail!("尚未连接手机或平板，请先扫码配对或在手机端连接本机");
    }

    let via_remote = if has_remote && !has_drop {
        push_to_remote_controllers_files(files.clone())
    } else {
        false
    };

    if has_drop {
        let files_for_drop = files.clone();
        tauri::async_runtime::spawn(async move {
            for path in files_for_drop {
                let name = path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("file")
                    .to_string();
                let size = tokio::fs::metadata(&path).await.map(|m| m.len()).unwrap_or(0);
                if let Err(e) =
                    offer_to_room(&name, "application/octet-stream", size, TransferSource::Disk(path.clone()))
                {
                    warn!(path = %path.display(), "ScanDrop send file failed: {e:#}");
                    break;
                }
                let ext = path
                    .extension()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                let kind = if matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp") {
                    crate::drop_sink::DropKind::Image
                } else {
                    crate::drop_sink::DropKind::File
                };
                crate::drop_sink::record_outgoing(
                    kind,
                    name,
                    format!("已发送 · {}", format_bytes(size)),
                    Some(path),
                    None,
                );
            }
        });
        return Ok(());
    }

    if !via_remote {
        bail!("未能推送到远控设备，请确认手机/平板仍处于连接状态");
    }
    if let Some(r) = active_room().lock().unwrap().as_mut() {
        r.last_activity = Instant::now();
    }
    for path in files {
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("file")
            .to_string();
        let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let kind = if matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp") {
            crate::drop_sink::DropKind::Image
        } else {
            crate::drop_sink::DropKind::File
        };
        crate::drop_sink::record_outgoing(
            kind,
            name,
            format!("已远控直传 · {}", format_bytes(size)),
            Some(path),
            None,
        );
    }
    Ok(())
}

fn send_text_to_room(text: &str) -> Result<()> {
    let (key, peers, tx, self_id, relay_allowed) = {
        let mut guard = active_room().lock().unwrap();
        let r = guard.as_mut().context("ScanDrop room is not active")?;
        r.last_activity = Instant::now();
        let tx = r.ctrl_tx.clone().context("ScanDrop WebSocket not connected")?;
        let peers: Vec<_> = r.peers.keys().map(|peer| (peer.clone(),r.p2p_peers.contains_key(peer))).collect();
        (r.key_bytes, peers, tx, r.self_client_id.clone(), r.relay_allowed == Some(true))
    };
    let payload = encrypt_payload(&key, text.as_bytes())?;
    let mut sent = false;
    for (peer, direct) in peers {
        let msg = serde_json::json!({"type":"text", "to":peer, "payload":payload});
        if direct && send_p2p_json(self_id.as_deref(), msg.clone()) {
            sent = true;
        } else if relay_allowed {
            sent |= tx.send(Message::Text(msg.to_string().into())).is_ok();
        }
    }
    if !sent { bail!("no recipient has an available transfer path"); }
    Ok(())
}

#[derive(Clone)]
enum TransferSource { Memory(Arc<[u8]>), Disk(PathBuf) }

fn send_memory_file_to_room(name: &str, mime: &str, data: &[u8]) -> Result<()> {
    offer_to_room(name, mime, data.len() as u64, TransferSource::Memory(Arc::from(data)))
}

// Each recipient gets a separately addressed invitation and must opt in. Bytes are
// framed in targeted text messages so a room-wide binary broadcast cannot reach others.
fn offer_to_room(name: &str, mime: &str, size: u64, source: TransferSource) -> Result<()> {
    let guard = active_room().lock().unwrap();
    let room = guard.as_ref().context("ScanDrop room is not active")?;
    let sender = room.self_client_id.clone().context("ScanDrop is connecting")?;
    let tx = room.data_tx.clone().context("ScanDrop is disconnected")?;
    let peers: Vec<_> = room.peers.keys().filter(|peer| **peer != sender && !room.same_machine_peers.contains(*peer)).collect();
    if peers.is_empty() { bail!("no connected devices") }
    let sender_machine = Some(machine_tag(&room.room_id, &room.key_bytes));
    // Route policy is evaluated per recipient below. A peer that has no P2P
    // path must not prevent other peers with a usable path from receiving.
    let require_p2p = room.relay_allowed != Some(true);
    let total_chunks = u32::try_from(size.div_ceil(P2P_CHUNK_SIZE as u64))?;
    let meta = encrypt_payload(&room.key_bytes, &serde_json::to_vec(&FileMeta {
        sender_machine, name: name.to_owned(), size, mime: mime.to_owned(), total_chunks,
    })?)?;
    for peer in peers {
        let route = FileRoute { room: room.room_id.clone(), sender: sender.clone(), peer: peer.clone(), tx: tx.clone(), require_p2p };
        let id = format!("{:032x}", rand::random::<u128>());
        let key = room.key_bytes;
        let meta = meta.clone();
        let source = source.clone();
        tauri::async_runtime::spawn(async move {
            let _ = deliver_to_peer(route, id, key, meta, size, source).await;
        });
    }
    Ok(())
}

struct FileRoute { room: String, sender: String, peer: String, tx: mpsc::Sender<Message>, require_p2p: bool }
impl FileRoute {
    fn direct_ready(&self) -> Result<bool> {
        let room = active_room().lock().unwrap();
        let r = room.as_ref().filter(|r| {
            r.room_id == self.room
                && r.data_tx.as_ref().is_some_and(|tx| tx.same_channel(&self.tx))
                && r.self_client_id.as_deref() == Some(self.sender.as_str())
                && r.peers.contains_key(&self.peer)
                && !r.same_machine_peers.contains(&self.peer)
        }).context("recipient disconnected")?;
        Ok(r.p2p_peers.contains_key(&self.peer))
    }

    async fn send(&self, mut value: serde_json::Value) -> Result<()> {
        value["to"] = self.peer.clone().into();
        if self.direct_ready()? && send_p2p_json(Some(&self.sender), value.clone()) { return Ok(()) }
        if self.require_p2p && value["type"] == "file-chunk" {
            // An invitation can wake a closed WebView. Allow its ICE session to form after consent.
            let deadline = tokio::time::Instant::now() + Duration::from_secs(12);
            while tokio::time::Instant::now() < deadline {
                tokio::time::sleep(Duration::from_millis(100)).await;
                if self.direct_ready()? && send_p2p_json(Some(&self.sender), value.clone()) { return Ok(()); }
            }
            bail!("接收设备的 P2P 直连已断开，文件没有通过中继发送");
        }
        self.tx.send(Message::Text(value.to_string().into())).await.context("room disconnected")
    }
}

fn consent_waiters() -> &'static Mutex<HashMap<String, (String, tokio::sync::oneshot::Sender<bool>)>> {
    static WAITERS: OnceLock<Mutex<HashMap<String, (String, tokio::sync::oneshot::Sender<bool>)>>> = OnceLock::new();
    WAITERS.get_or_init(Mutex::default)
}

async fn deliver_to_peer(route: FileRoute, id: String, key: [u8; 32], meta: EncPayload, size: u64, source: TransferSource) -> Result<()> {
    use tokio::io::{AsyncRead, AsyncReadExt};
    let (reply, answer) = tokio::sync::oneshot::channel();
    consent_waiters().lock().unwrap().insert(id.clone(), (route.peer.clone(), reply));
    struct Cleanup(String);
    impl Drop for Cleanup { fn drop(&mut self) { consent_waiters().lock().unwrap().remove(&self.0); } }
    let _cleanup = Cleanup(id.clone());
    route.send(serde_json::json!({"type":"file-offer", "transferId":id, "meta":meta})).await?;
    if !tokio::time::timeout(Duration::from_secs(300), answer).await?? { return Ok(()) }
    let mut reader: Box<dyn AsyncRead + Unpin + Send> = match source {
        TransferSource::Disk(path) => Box::new(tokio::fs::File::open(path).await?),
        TransferSource::Memory(bytes) => Box::new(std::io::Cursor::new(bytes)),
    };
    let mut buf = vec![0; P2P_CHUNK_SIZE];
    let mut remaining = size;
    let mut index = 0u32;
    while remaining > 0 {
        let n = remaining.min(buf.len() as u64) as usize;
        reader.read_exact(&mut buf[..n]).await?;
        let (iv, cipher) = encrypt_bytes(&key, &buf[..n])?;
        let frame = URL_SAFE_NO_PAD.encode(pack_chunk_frame(&id, index, &iv, &cipher));
        route.send(serde_json::json!({"type":"file-chunk", "transferId":id, "frame":frame})).await?;
        remaining -= n as u64;
        index += 1;
    }
    route.send(serde_json::json!({"type":"file-end", "transferId":id})).await
}

/// 通过绑定到物理网卡的直连 TCP 建立 ScanDrop WebSocket 连接；若物理绑定在部分虚拟网关/企业专网环境无法握手，自动无缝回退系统默认直连路由。
async fn connect_ws_direct(
    ws_url: &str,
) -> Result<(
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
    tokio_tungstenite::tungstenite::handshake::client::Response,
)> {
    let parsed = tauri::Url::parse(ws_url).context("invalid ScanDrop WebSocket URL")?;
    let host = parsed
        .host_str()
        .context("ScanDrop WebSocket URL missing host")?;
    let default_port = if parsed.scheme().eq_ignore_ascii_case("wss") {
        443
    } else {
        80
    };
    let port = parsed.port().unwrap_or(default_port);

    if let Ok(Ok(tcp)) = tokio::time::timeout(
        Duration::from_millis(3200),
        airhand_link::nic::connect_tcp_direct(host, port, Duration::from_millis(2800)),
    )
    .await
    {
        if let Ok(ok) = tokio::time::timeout(
            Duration::from_millis(3500),
            tokio_tungstenite::client_async_tls(ws_url, tcp),
        )
        .await
            && let Ok(pair) = ok
        {
            return Ok(pair);
        }
    }

    // 兜底：使用系统默认路由连接并完成 TLS + WebSocket 握手（仍不走 HTTP_PROXY 环境变量）
    let tcp = tokio::time::timeout(
        Duration::from_millis(3200),
        tokio::net::TcpStream::connect((host, port)),
    )
    .await
    .context("ScanDrop TCP connect timed out")??;
    let _ = tcp.set_nodelay(true);
    let (stream, resp) = tokio::time::timeout(
        Duration::from_millis(3800),
        tokio_tungstenite::client_async_tls(ws_url, tcp),
    )
    .await
    .context("ScanDrop TLS/WS handshake timed out")??;
    Ok((stream, resp))
}

async fn run_ws_loop(room_id: String, ws_url: String, stop: Arc<AtomicBool>, wake: Arc<Notify>) {
    let mut attempt = 0usize;
    let mut connected_before = false;
    while !stop.load(Ordering::Acquire) {
        // Account room tickets are short-lived. Refresh before every reconnect
        // and accept the result only for the same authenticated account and room.
        let account = {
            let guard = active_room().lock().unwrap();
            let Some(room) = guard.as_ref().filter(|r| Arc::ptr_eq(&r.stop, &stop)) else { return };
            room.account_owner.clone().map(|owner| (owner, room.ws_ticket.clone()))
        };
        let room_ticket = if let Some((owner, cached)) = account {
            let ticket = if attempt == 0 && !connected_before { cached } else {
                let refreshed = async {
                    let session = crate::account::load_session()?;
                    if session.user_id != owner { return None; }
                    let cfg = crate::config::try_link()?;
                    let creds = airhand_link::net::account_room(&cfg).await?;
                    if crate::account::current_token().as_deref() != Some(session.access_token.as_str())
                        || creds.id.iter().map(|b| format!("{b:02x}")).collect::<String>() != room_id { return None; }
                    creds.ws_ticket.filter(|value| !value.is_empty())
                }.await;
                if let Some(ticket) = &refreshed {
                    if let Some(r) = active_room().lock().unwrap().as_mut().filter(|r| Arc::ptr_eq(&r.stop, &stop)) {
                        r.ws_ticket = Some(ticket.clone());
                    }
                }
                refreshed
            };
            if ticket.is_none() {
                tokio::time::sleep(Duration::from_millis(BACKOFF_MS[attempt.min(BACKOFF_MS.len() - 1)])).await;
                attempt = attempt.saturating_add(1);
                continue;
            }
            ticket
        } else { None };
        let connection = tokio::select! {
            biased;
            _ = wake.notified() => break,
            result = tokio::time::timeout(Duration::from_secs(9), connect_ws_direct(&ws_url)) => result,
        };
        let connect_error = match connection {
            Ok(Ok((ws_stream, _))) => {
                info!(room = %room_id, "ScanDrop WebSocket connected");
                let (mut ws_write, mut ws_read) = ws_stream.split();
                if let Some(ticket) = room_ticket.as_ref() {
                    if ws_write.send(Message::Text(serde_json::json!({"type":"room-auth", "ticket":ticket}).to_string().into())).await.is_err() {
                        continue;
                    }
                }
                attempt = 0;
                connected_before = true;
                let (ctrl_tx, mut ctrl_rx) = mpsc::unbounded_channel::<Message>();
                let (data_tx, mut data_rx) = mpsc::channel::<Message>(DATA_CHANNEL_CAP);

                let (key_fp, machine) = {
                    let mut guard = active_room().lock().unwrap();
                    let Some(r) = guard.as_mut().filter(|r| Arc::ptr_eq(&r.stop, &stop)) else {
                        return;
                    };
                    r.self_client_id = None;
                    r.peers.clear();
                    r.same_machine_peers.clear();
                    r.p2p_connected = false;
                    r.p2p_peer_id = None;
                    r.p2p_route = None;
                    r.p2p_peers.clear();
                    r.ws_connected = true;
                    r.error_text = None;
                    r.status_text = "已连接中继，等待手机加入…".into();
                    r.ctrl_tx = Some(ctrl_tx.clone());
                    r.data_tx = Some(data_tx.clone());
                    (r.key_fp.clone(), machine_tag(&r.room_id, &r.key_bytes))
                };
                emit_snapshot();

                let hello = serde_json::json!({
                    "type": "crypto-hello",
                    "e2ee": true,
                    "keyFp": key_fp,
                    "machineTag": machine,
                    "noRtc": false,
                    "reply": false,
                });
                let _ = ctrl_tx.send(Message::Text(hello.to_string().into()));
                loop {
                    tokio::select! {
                        biased;
                        _ = wake.notified() => {
                            if stop.load(Ordering::Acquire) {
                                break;
                            }
                        }
                        Some(msg) = ctrl_rx.recv() => {
                            if ws_write.send(msg).await.is_err() {
                                break;
                            }
                        }
                        frame = ws_read.next() => {
                            match frame {
                                Some(Ok(Message::Text(txt))) => {
                                    handle_ws_text(&room_id, &txt, &ctrl_tx);
                                }
                                Some(Ok(Message::Binary(bin))) => {
                                    handle_data_binary(&room_id, &bin, false);
                                }
                                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                                _ => {}
                            }
                        }
                        Some(msg) = data_rx.recv() => {
                            if let Some(r) = active_room().lock().unwrap().as_mut().filter(|r| r.room_id == room_id) {
                                r.last_activity = Instant::now();
                            }
                            if ws_write.send(msg).await.is_err() {
                                break;
                            }
                        }
                    }
                }
                None
            }
            Ok(Err(e)) => {
                debug!(room = %room_id, "ScanDrop WS connect failed: {e}");
                Some(format!("连接中继失败：{e}"))
            }
            Err(_) => Some("连接中继超时".into()),
        };

        {
            let mut guard = active_room().lock().unwrap();
            let Some(r) = guard.as_mut().filter(|r| Arc::ptr_eq(&r.stop, &stop)) else {
                return;
            };
            cancel_room_transfers(|_| true);
            r.ws_connected = false;
            r.self_client_id = None;
            r.peers.clear();
            r.same_machine_peers.clear();
            r.p2p_connected = false;
            r.p2p_peer_id = None;
            r.p2p_route = None;
            r.p2p_peers.clear();
            r.ctrl_tx = None;
            r.data_tx = None;
            if !stop.load(Ordering::Acquire) {
                r.status_text = "正在重连中继…".into();
                r.error_text = connect_error;
            }
        }
        // 状态快照也需要房间锁，必须在解锁后发送。
        emit_snapshot();
        if stop.load(Ordering::Acquire) { break; }
        let delay = Duration::from_millis(BACKOFF_MS[attempt.min(BACKOFF_MS.len() - 1)]);
        attempt = attempt.saturating_add(1);
        tokio::select! {
            _ = tokio::time::sleep(delay) => {}
            _ = wake.notified() => {}
        }
    }
}

fn handle_ws_text(
    room_id: &str,
    txt: &str,
    out_tx: &mpsc::UnboundedSender<Message>,
) {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(txt) else {
        return;
    };
    let current = |room: &&mut RoomState| {
        room.room_id == room_id && room.ctrl_tx.as_ref().is_some_and(|tx| tx.same_channel(out_tx))
    };
    let kind = val.get("type").and_then(|v| v.as_str()).unwrap_or("");
    match kind {
        "welcome" | "peers" | "peer-joined" => {
            let mut should_auto_send = false;
            let mut new_peers: Vec<String> = Vec::new();
            let mut local_fp = String::new();
            let mut machine = String::new();
            {
                let mut guard = active_room().lock().unwrap();
                if let Some(r) = guard.as_mut().filter(current) {
                    r.last_activity = Instant::now();
                    local_fp = r.key_fp.clone();
                    machine = machine_tag(&r.room_id, &r.key_bytes);
                    if kind == "welcome" {
                        if let Some(self_id) = val.get("clientId").and_then(|v| v.as_str()) {
                            r.self_client_id = Some(self_id.to_string());
                        }
                    }
                    if kind == "welcome" || kind == "peers" {
                        let prev = std::mem::take(&mut r.peers);
                        if let Some(arr) = val.get("peers").and_then(|v| v.as_array()) {
                            for p in arr {
                                if let Some(id) = p.get("clientId").and_then(|v| v.as_str()) {
                                    if r.self_client_id.as_deref() == Some(id) || r.same_machine_peers.contains(id) {
                                        continue;
                                    }
                                    let dev = p.get("device").and_then(|v| v.as_str()).unwrap_or("手机");
                                    if !prev.contains_key(id) {
                                        new_peers.push(id.to_string());
                                    }
                                    r.peers.insert(id.to_string(), dev.to_string());
                                }
                            }
                        }
                    } else if let Some(id) = val.get("clientId").and_then(|v| v.as_str()) {
                        if r.self_client_id.as_deref() != Some(id) && !r.same_machine_peers.contains(id) {
                            let dev = val.get("device").and_then(|v| v.as_str()).unwrap_or("手机");
                            if !r.peers.contains_key(id) {
                                new_peers.push(id.to_string());
                            }
                            r.peers.insert(id.to_string(), dev.to_string());
                        }
                    }
                    if !r.peers.is_empty() {
                        if r.auto_send_on_join && !r.auto_sent_once {
                            r.auto_sent_once = true;
                            should_auto_send = true;
                        }
                    }
                    reconcile_room_peers(r);
                }
            }
            for peer_id in new_peers {
                let hello = serde_json::json!({
                    "type": "crypto-hello",
                    "to": peer_id,
                    "e2ee": true,
                    "keyFp": local_fp,
                    "machineTag": machine,
                    "noRtc": false,
                    "reply": false,
                });
                let _ = out_tx.send(Message::Text(hello.to_string().into()));
            }
            emit_snapshot();
            if should_auto_send {
                tokio::task::spawn_blocking(|| {
                    let _ = send_clipboard_now();
                });
            }
        }
        "peer-left" => {
            if let Some(id) = val.get("clientId").and_then(|v| v.as_str()) {
                let mut guard = active_room().lock().unwrap();
                if let Some(r) = guard.as_mut().filter(current) {
                    r.peers.remove(id);
                    r.same_machine_peers.remove(id);
                    reconcile_room_peers(r);
                }
            }

            emit_snapshot();
        }
        "crypto-hello" => {
            let remote_e2ee = val.get("e2ee").and_then(|v| v.as_bool()).unwrap_or(false);
            let remote_fp = val.get("keyFp").and_then(|v| v.as_str()).unwrap_or("");
            let is_reply = val.get("reply").and_then(|v| v.as_bool()).unwrap_or(false);
            let from = val.get("from").and_then(|v| v.as_str()).unwrap_or("");
            let (local_fp, machine, removed) = {
                let mut guard = active_room().lock().unwrap();
                let Some(r) = guard.as_mut().filter(current) else {
                    return;
                };
                if !remote_e2ee || (!remote_fp.is_empty() && remote_fp != r.key_fp) {
                    r.error_text = Some("端到端密钥不匹配，已拒绝明文降级，请重新扫码".into());
                    r.stop.store(true, Ordering::Release);
                    r.wake.notify_one();
                    drop(guard);
                    emit_snapshot();
                    return;
                }
                let machine = machine_tag(&r.room_id, &r.key_bytes);
                let same_machine = !from.is_empty() && val["machineTag"].as_str() == Some(machine.as_str());
                if same_machine {
                    r.same_machine_peers.insert(from.to_owned());
                    r.peers.remove(from);
                    reconcile_room_peers(r);
                }
                (r.key_fp.clone(), machine, same_machine)
            };
            if removed { emit_snapshot(); }
            if !is_reply && !from.is_empty() {
                let reply = serde_json::json!({
                    "type": "crypto-hello",
                    "to": from,
                    "e2ee": true,
                    "keyFp": local_fp,
                    "machineTag": machine,
                    "noRtc": false,
                    "reply": true,
                });
                let _ = out_tx.send(Message::Text(reply.to_string().into()));
            }
        }
        "rtc-offer" | "rtc-answer" | "rtc-ice" | "rtc-bye" | "rtc-reprobe" => {
            if let Some(app) = app_handle() {
                let owner = p2p_out_channel().lock().unwrap().as_ref().map(|(label, _)| label.clone());
                if let Some(label) = owner { let _ = app.emit_to(label, "scandrop://rtc-signal", &val); }
            }
        }
        _ => {
            handle_data_text(room_id, &val, false);
        }
    }
}

fn handle_data_text(room_id: &str, val: &serde_json::Value, via_p2p: bool) {
    let Some(relay_allowed) = active_room().lock().unwrap().as_ref().filter(|r| {
        r.room_id == room_id
            && val["to"].as_str().is_none_or(|id| r.self_client_id.as_deref() == Some(id))
            && val["from"].as_str().is_none_or(|id| r.self_client_id.as_deref() != Some(id) && !r.same_machine_peers.contains(id))
    }).map(|r| r.relay_allowed == Some(true)) else { return; };
    let kind = val.get("type").and_then(|v| v.as_str()).unwrap_or("");
    let payload = matches!(kind, "file-chunk" | "text");
    if payload && !relay_allowed && !via_p2p { return; }
    match kind {
        "text" => {
            let Some(payload_val) = val.get("payload") else {
                return;
            };
            let Ok(payload) = serde_json::from_value::<EncPayload>(payload_val.clone()) else {
                return;
            };
            let key = {
                let mut guard = active_room().lock().unwrap();
                let Some(r) = guard.as_mut().filter(|r| r.room_id == room_id) else {
                    return;
                };
                r.last_activity = Instant::now();
                r.key_bytes
            };
            match decrypt_payload(&key, &payload) {
                Ok(plain) => {
                    if let Ok(text) = String::from_utf8(plain) {
                        let _ = crate::drop_sink::ingest_text(&text, false);
                        emit_snapshot();
                    }
                }
                Err(e) => warn!("ScanDrop text decrypt failed: {e:#}"),
            }
        }
        "file-accept" | "file-decline" => {
            if let (Some(id), Some(from)) = (val["transferId"].as_str(), val["from"].as_str()) {
                let mut waiting = consent_waiters().lock().unwrap();
                if waiting.get(id).is_some_and(|(peer, _)| peer == from) {
                    if let Some((_, tx)) = waiting.remove(id) { let _ = tx.send(kind == "file-accept"); }
                }
                drop(waiting);
                if kind == "file-decline" {
                    let removed = {
                        let mut incoming = incoming_transfers().lock().unwrap();
                        if incoming.get(id).is_some_and(|tr| tr.sender_id == from) {
                            incoming.remove(id)
                        } else {
                            None
                        }
                    };
                    if let Some(tr) = removed {
                        if let Some(dest) = tr.dest {
                            drop(tr.file);
                            let _ = std::fs::remove_file(dest);
                        }
                        notify_records_changed();
                    }
                }
            }
        }
        "file-chunk" => {
            let (Some(id), Some(from), Some(frame)) = (val["transferId"].as_str(), val["from"].as_str(), val["frame"].as_str()) else { return };
            if frame.len() > 512 * 1024 || !incoming_transfers().lock().unwrap().get(id).is_some_and(|tr| tr.accepted && tr.sender_id == from) { return }
            if let Ok(bytes) = URL_SAFE_NO_PAD.decode(frame) && unpack_chunk_frame(&bytes).is_ok_and(|(tid, ..)| tid == id) {
                handle_data_binary(room_id, &bytes, via_p2p);
            }
        }
        "file-offer" | "file-start" => {
            let Some(tid) = val.get("transferId").and_then(|v| v.as_str()) else {
                return;
            };
            {
                let incoming = incoming_transfers().lock().unwrap();
                if let Some(existing) = incoming.get(tid) {
                    if existing.accepted {
                        let sender_id = existing.sender_id.clone();
                        let cont = existing.next_contiguous as i64 - 1;
                        drop(incoming);
                        send_data_json_prefer_p2p(
                            serde_json::json!({
                                "type": "file-ack",
                                "to": sender_id,
                                "transferId": tid,
                                "receivedIndex": cont,
                                "contiguousIndex": cont,
                            }),
                            via_p2p,
                        );
                    }
                    return;
                }
            }
            let Some(meta_val) = val.get("meta") else {
                return;
            };
            let Ok(payload) = serde_json::from_value::<EncPayload>(meta_val.clone()) else {
                return;
            };
            let sender_id = val
                .get("from")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let key = {
                let mut guard = active_room().lock().unwrap();
                let Some(r) = guard.as_mut().filter(|r| r.room_id == room_id) else {
                    return;
                };
                r.last_activity = Instant::now();
                r.key_bytes
            };
            let Ok(plain) = decrypt_payload(&key, &payload) else {
                return;
            };
            if sender_id.is_empty() || tid.len() > 96 { return }
            let Ok(meta) = serde_json::from_slice::<FileMeta>(&plain) else {
                return;
            };
            if meta.sender_machine.as_deref() == Some(machine_tag(room_id, &key).as_str())
                || meta.name.is_empty()
                || meta.name.len() > 255
                || meta.name.contains(['/', '\\', '\0'])
                || meta.total_chunks > 1_000_000
                || (meta.size == 0) != (meta.total_chunks == 0)
            {
                return;
            }
            let raw_sender_name = val
                .get("fromDevice")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .map(ToOwned::to_owned);
            {
                // A peer may have left while its encrypted metadata was being decoded.
                let room = active_room().lock().unwrap();
                let Some(peer_label) = room.as_ref().and_then(|r| {
                    if r.room_id == room_id && r.key_bytes == key {
                        r.peers.get(&sender_id).cloned()
                    } else {
                        None
                    }
                }) else {
                    return;
                };
                let sender_name: String = raw_sender_name
                    .or_else(|| {
                        let trimmed = peer_label.trim();
                        (!trimmed.is_empty()).then(|| trimmed.to_owned())
                    })
                    .unwrap_or_else(|| "ScanDrop device".to_string())
                    .chars()
                    .take(64)
                    .collect();
                let mut incoming = incoming_transfers().lock().unwrap();
                if incoming.len() >= 64 || incoming.contains_key(tid) { return }
                incoming.insert(
                    tid.to_string(),
                    IncomingTransfer {
                        id: tid.to_string(),
                        sender_id: sender_id.clone(),
                        sender_name,
                        via_p2p,
                        name: meta.name,
                        size: meta.size,
                        total_chunks: meta.total_chunks,
                        dest: None,
                        file: None,
                        accepted: false,
                        ended: false,
                        received_bytes: 0,
                        received_chunks: 0,
                        next_contiguous: 0,
                        oos: BTreeMap::new(),
                    },
                );
            }
            notify_records_changed();
            if let Some(app) = app_handle() {
                let _ = open_or_focus(&app);
            }
        }
        "file-end" => {
            let Some(tid) = val.get("transferId").and_then(|v| v.as_str()) else {
                return;
            };
            let finish = {
                let mut incoming = incoming_transfers().lock().unwrap();
                if let Some(tr) = incoming.get_mut(tid) {
                    if val["from"].as_str() != Some(tr.sender_id.as_str()) { return }
                    tr.ended = true;
                    tr.accepted
                } else {
                    false
                }
            };
            if finish {
                let complete = incoming_transfers()
                    .lock()
                    .unwrap()
                    .get(tid)
                    .is_some_and(|tr| tr.next_contiguous == tr.total_chunks && tr.oos.is_empty());
                finish_incoming_transfer(tid, complete);
                emit_snapshot();
            }
        }
        _ => {}
    }
}

fn write_contiguous_chunks(transfer: &mut IncomingTransfer) -> Result<()> {
    let Some(file) = transfer.file.as_mut() else {
        bail!("incoming transfer has not been accepted");
    };
    while let Some(chunk) = transfer.oos.remove(&transfer.next_contiguous) {
        file.write_all(&chunk)?;
        transfer.next_contiguous += 1;
    }
    Ok(())
}

fn finish_incoming_transfer(transfer_id: &str, complete: bool) {
    let Some(mut transfer) = incoming_transfers().lock().unwrap().remove(transfer_id) else {
        return;
    };
    if let Some(mut file) = transfer.file.take() {
        let _ = file.flush();
    }
    let dest = transfer.dest.take();
    if complete && transfer.received_bytes == transfer.size {
        if let Some(path) = dest {
            let _ = crate::drop_sink::ingest_saved_files(
                vec![crate::drop_sink::ReceivedFile {
                    name: transfer.name,
                    path,
                    size: transfer.size,
                }],
                false,
            );
        }
    } else if let Some(path) = dest {
        warn!(
            transfer_id,
            contiguous = transfer.next_contiguous,
            total = transfer.total_chunks,
            oos = transfer.oos.len(),
            "ScanDrop incomplete accepted transfer discarded"
        );
        let _ = std::fs::remove_file(path);
    }
}

fn handle_data_binary(room_id: &str, bin: &[u8], via_p2p: bool) {
    let Ok((tid, idx, iv, cipher)) = unpack_chunk_frame(bin) else {
        return;
    };
    let key = {
        let mut guard = active_room().lock().unwrap();
        let Some(r) = guard.as_mut().filter(|r| r.room_id == room_id) else {
            return;
        };
        r.last_activity = Instant::now();
        r.key_bytes
    };
    if !incoming_transfers().lock().unwrap().get(&tid).is_some_and(|tr| tr.accepted) { return }
    let Ok(plain) = decrypt_bytes(&key, &iv, cipher) else {
        return;
    };
    let mut reject_before_accept = false;
    let ack_info = {
        let mut incoming = incoming_transfers().lock().unwrap();
        let Some(tr) = incoming.get_mut(&tid) else {
            return;
        };
        if idx < tr.next_contiguous || tr.oos.contains_key(&idx) {
            return;
        }
        if !tr.accepted { return }
        if idx >= tr.total_chunks || plain.len() > CHUNK_SIZE || tr.oos.len() >= MAX_OOS_CHUNKS
            || tr.received_bytes.saturating_add(plain.len() as u64) > tr.size {
            reject_before_accept = true;
            None
        } else {
            tr.received_bytes += plain.len() as u64;
            tr.received_chunks += 1;
            tr.oos.insert(idx, plain);
            if write_contiguous_chunks(tr).is_err() {
                reject_before_accept = true;
                None
            } else {
                let is_complete = tr.next_contiguous == tr.total_chunks && tr.oos.is_empty();
                let should_ack = is_complete || !via_p2p || tr.received_chunks == 1 || idx % 4 == 0;
                if should_ack {
                    Some((tr.sender_id.clone(), tr.id.clone(), tr.next_contiguous as i64 - 1))
                } else {
                    None
                }
            }
        }
    };
    if reject_before_accept {
        let id = format!("scandrop:{tid}");
        let _ = decline_incoming_transfer(&id);
        return;
    }
    if let Some((sender_id, transfer_id, cont)) = ack_info {
        send_data_json_prefer_p2p(
            serde_json::json!({
                "type": "file-ack",
                "to": sender_id,
                "transferId": transfer_id,
                "receivedIndex": idx,
                "contiguousIndex": cont,
            }),
            via_p2p,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn independent_recipients_receive_bytes_only_after_their_own_acceptance() {
        let (tx, mut events) = mpsc::channel(12);
        let (control, _) = mpsc::unbounded_channel();
        let key = [21; 32];
        let name = "consent-test";
        let room = RoomState {
            account_owner: Some("test".into()), relay_allowed: Some(true), ws_ticket: Some("test-ticket".into()),
            room_id: name.into(), self_client_id: Some("sender".into()),
            key_bytes: key, key_b64: String::new(), key_fp: String::new(), base_url: String::new(), qr_url: String::new(),
            ws_connected: true, same_machine_peers: HashSet::new(), peers: [("acceptor".into(), "Device A".into()), ("decliner".into(), "Device B".into())].into_iter().collect(),
            p2p_connected: false, p2p_peer_id: None, p2p_route: None, p2p_peers: HashMap::new(), status_text: String::new(), error_text: None,
            clip_preview: ClipboardPreview { kind: String::new(), summary: String::new(), text: None, image_width: None, image_height: None },
            auto_send_on_join: false, auto_sent_once: false, last_activity: Instant::now(), ctrl_tx: Some(control.clone()), data_tx: Some(tx),
            stop: Arc::new(AtomicBool::new(false)), wake: Arc::new(Notify::new()),
        };
        *active_room().lock().unwrap() = Some(room);
        let own_tag = machine_tag(name, &key);
        handle_ws_text(name, &serde_json::json!({
            "type": "peer-joined", "clientId": "other-window", "device": "Local device"
        }).to_string(), &control);
        handle_ws_text(name, &serde_json::json!({
            "type": "crypto-hello", "from": "other-window", "e2ee": true, "machineTag": own_tag
        }).to_string(), &control);
        handle_ws_text(name, &serde_json::json!({
            "type": "peer-joined", "clientId": "other-window", "device": "Local device"
        }).to_string(), &control);
        send_memory_file_to_room("sample.txt", "text/plain", b"wanted").unwrap();
        let mut offers = HashMap::new();
        for _ in 0..2 {
            let event = tokio::time::timeout(Duration::from_secs(2), events.recv()).await.unwrap().unwrap();
            let val: serde_json::Value = serde_json::from_str(event.to_text().unwrap()).unwrap();
            assert_eq!(val["type"], "file-offer");
            offers.insert(val["to"].as_str().unwrap().to_owned(), val["transferId"].as_str().unwrap().to_owned());
        }
        assert_eq!(offers.len(), 2);
        assert!(offers.contains_key("acceptor") && offers.contains_key("decliner"));
        assert!(events.try_recv().is_err());
        for (peer, kind, id) in [("decliner", "file-accept", &offers["acceptor"]), ("decliner", "file-decline", &offers["decliner"])] {
            handle_data_text(name, &serde_json::json!({"from":peer,"to":"sender","type":kind,"transferId":id}), false);
        }
        assert!(events.try_recv().is_err());
        handle_data_text(name, &serde_json::json!({"from":"acceptor","to":"sender","type":"file-accept","transferId":offers["acceptor"]}), false);
        for kind in ["file-chunk", "file-end"] {
            let event = tokio::time::timeout(Duration::from_secs(2), events.recv()).await.unwrap().unwrap();
            let val: serde_json::Value = serde_json::from_str(event.to_text().unwrap()).unwrap();
            assert_eq!(val["type"], kind);
            assert_eq!(val["to"], "acceptor");
            if kind == "file-chunk" {
                let bytes = URL_SAFE_NO_PAD.decode(val["frame"].as_str().unwrap()).unwrap();
                let (id, index, iv, ct) = unpack_chunk_frame(&bytes).unwrap();
                assert_eq!(id, offers["acceptor"]); assert_eq!(index, 0);
                assert_eq!(decrypt_bytes(&key, &iv, ct).unwrap(), b"wanted");
            }
        }
        assert!(events.try_recv().is_err());
        // Both inbound invitations and outbound consent waits belong to a
        // specific peer, even if the server only sends a full roster update.
        let meta = encrypt_payload(&key, &serde_json::to_vec(&FileMeta {
            sender_machine: None, name: "pending.txt".into(), size: 1, mime: "text/plain".into(), total_chunks: 1,
        }).unwrap()).unwrap();
        let mut replies = HashMap::new();
        for peer in ["acceptor", "decliner"] {
            handle_data_text(name, &serde_json::json!({
                "type": "file-offer", "from": peer, "to": "sender", "transferId": peer, "meta": meta,
            }), false);
            let (reply, receiver) = tokio::sync::oneshot::channel();
            consent_waiters().lock().unwrap().insert(peer.into(), (peer.into(), reply));
            replies.insert(peer, receiver);
            set_p2p_state(name, true, Some(peer.into()), Some("lan".into()));
        }
        assert_eq!(incoming_transfer_summaries().len(), 2);
        let (stale, _) = mpsc::unbounded_channel();
        let leave = r#"{"type":"peer-left","clientId":"decliner"}"#;
        handle_ws_text(name, leave, &stale);
        assert_eq!(incoming_transfer_summaries().len(), 2);
        handle_ws_text(name, leave, &control);
        assert!(replies.remove("decliner").unwrap().await.is_err());
        assert_eq!(incoming_transfer_summaries()[0].id, "scandrop:acceptor");
        assert_eq!(active_room().lock().unwrap().as_ref().unwrap().p2p_peer_id.as_deref(), Some("acceptor"));
        assert!(consent_waiters().lock().unwrap().contains_key("acceptor"));
        handle_ws_text(name, r#"{"type":"peers","peers":[]}"#, &control);
        assert!(replies.remove("acceptor").unwrap().await.is_err());
        assert!(incoming_transfer_summaries().is_empty());
        assert!(!active_room().lock().unwrap().as_ref().unwrap().p2p_connected);
        cleanup_room_state();
    }

    #[test]
    fn account_room_lookups_share_requests_only_until_switch_or_completion() {
        let slot = Mutex::new(Weak::new());
        let first = room_lookup(&slot, 0);
        assert!(Arc::ptr_eq(&first, &room_lookup(&slot, 0)));
        let switched = room_lookup(&slot, 1);
        assert!(!Arc::ptr_eq(&first, &switched));
        drop(first);
        assert!(Arc::ptr_eq(&switched, &room_lookup(&slot, 1)));
        drop(switched);
        assert!(slot.lock().unwrap().upgrade().is_none());
    }

    #[test]
    fn random_room_id_is_lowercase() {
        let id = random_room_id();
        assert_eq!(id.len(), 8);
        assert_eq!(id, id.to_ascii_lowercase());
    }

    #[test]
    fn normalizes_subpath_urls() {
        let (base, qr, ws) =
            build_urls("https://example.com/scandrop", "ABCD1234", "k123", "My PC").unwrap();
        assert_eq!(base, "https://example.com/scandrop/");
        assert_eq!(qr, "https://example.com/scandrop/?room=ABCD1234#k=k123");
        assert_eq!(
            ws,
            "wss://example.com/scandrop/ws?room=ABCD1234&device=My%20PC&kind=desktop"
        );

        let (base2, _, ws2) = build_urls("http://127.0.0.1:3000/", "ROOM", "k", "host").unwrap();
        assert_eq!(base2, "http://127.0.0.1:3000/");
        assert_eq!(ws2, "ws://127.0.0.1:3000/ws?room=ROOM&device=host&kind=desktop");
    }

    #[test]
    fn chunk_frame_and_aes_gcm_roundtrip() {
        let (key, _, _) = random_key();
        let plain = b"hello scandrop binary chunk";
        let (iv, ct) = encrypt_bytes(&key, plain).unwrap();
        let packed = pack_chunk_frame("tr-9", 42, &iv, &ct);
        let (tid, idx, got_iv, got_ct) = unpack_chunk_frame(&packed).unwrap();
        assert_eq!(tid, "tr-9");
        assert_eq!(idx, 42);
        assert_eq!(got_iv.as_slice(), &iv);
        let decrypted = decrypt_bytes(&key, &got_iv, got_ct).unwrap();
        assert_eq!(decrypted, plain);
    }
}
