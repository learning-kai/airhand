//! Airhand 的 Android 核心：Kotlin 经 JNI（`app.airhand.android.core.Native`）调用。
//!
//! 控制端、被控端的网络部分和 iOS 共用（`crates/airhand-mobile`），这里只是 JNI 的包装：
//! * [`ctl`]：控制端（看 / 操作别的设备），包装 `airhand_link` 的控制端服务；
//! * [`host`]：被控端（手机被别人看 / 操作）：网络部分在这里，采集、编码、注入输入在 Kotlin 那边；
//! * 句柄：`start` 返回一个 `long`，之后的调用都带着它；`stop` 之后作废。
//!
//! 数据交换尽量简单：命令和事件是 JSON 字符串，画面 / 声音是字节数组（Rust → Kotlin）或直接缓冲区（Kotlin → Rust）。
//! Rust 不回调 Java：Kotlin 的线程用 `poll*` 阻塞地取（见 [`queue`]）。

pub use airhand_mobile::{ctl, files, hex, host, queue, rt, unhex};

use std::collections::HashMap;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Condvar, LazyLock, Mutex, Once};
use std::time::Duration;

use airhand_proto::session::Codec;
use jni::JNIEnv;
use jni::objects::{JByteBuffer, JClass, JString};
use jni::sys::{JNI_FALSE, JNI_TRUE, jboolean, jbyteArray, jint, jlong, jstring};

use ctl::Ctl;
use host::Host;

// ───────────────────────────── 句柄 ─────────────────────────────

static NEXT: AtomicI64 = AtomicI64::new(1);
static CTLS: LazyLock<Mutex<HashMap<i64, Arc<Ctl>>>> = LazyLock::new(Mutex::default);
static HOSTS: LazyLock<Mutex<HashMap<i64, Arc<Host>>>> = LazyLock::new(Mutex::default);
static LEASE_REFRESH_STATE: LazyLock<(Mutex<(u64, u64)>, Condvar)> =
    LazyLock::new(|| (Mutex::new((0, 0)), Condvar::new()));
static LEASE_REFRESHER_REGISTERED: Once = Once::new();

fn signal_lease_refresh() {
    let (lock, cv) = &*LEASE_REFRESH_STATE;
    let mut state = lock.lock().unwrap();
    state.0 = state.0.wrapping_add(1);
    cv.notify_all();
}

fn ctl(h: jlong) -> Option<Arc<Ctl>> {
    CTLS.lock().unwrap().get(&h).cloned()
}

fn host(h: jlong) -> Option<Arc<Host>> {
    HOSTS.lock().unwrap().get(&h).cloned()
}

fn get_string(env: &mut JNIEnv, s: &JString) -> Option<String> {
    if s.is_null() {
        return None;
    }
    env.get_string(s).ok().map(Into::into)
}

fn new_string(env: &mut JNIEnv, s: Option<String>) -> jstring {
    match s {
        Some(s) => env
            .new_string(s)
            .map(|s| s.into_raw())
            .unwrap_or(std::ptr::null_mut()),
        None => std::ptr::null_mut(),
    }
}

fn throw(env: &mut JNIEnv, msg: impl AsRef<str>) {
    let _ = env.throw_new("java/lang/IllegalArgumentException", msg.as_ref());
}

fn timeout(ms: jint) -> Duration {
    Duration::from_millis(ms.max(0) as u64)
}

/// JNI 入口不能让 panic 穿出去：记日志，返回默认值
fn guard<T>(default: T, f: impl FnOnce() -> T) -> T {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).unwrap_or(default)
}

// ───────────────────────────── 通用 ─────────────────────────────

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_airhand_android_core_Native_init(
    mut env: JNIEnv,
    _: JClass,
    filter: JString,
) {
    let filter = get_string(&mut env, &filter).unwrap_or_else(|| "info".into());
    rt::init_logging(&filter);
    tracing::info!(
        version = env!("CARGO_PKG_VERSION"),
        protocol = airhand_proto::SIGNAL_VERSION,
        "airhand native library loaded"
    );
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_airhand_android_core_Native_protocolVersion(
    _: JNIEnv,
    _: JClass,
) -> jint {
    airhand_proto::SIGNAL_VERSION as jint
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_airhand_android_core_Native_setPhysicalNetwork(
    _: JNIEnv,
    _: JClass,
    handle: jlong,
) {
    #[cfg(target_os = "android")]
    airhand_link::udp::set_android_physical_network(handle as u64);
    #[cfg(not(target_os = "android"))]
    let _ = handle;
}

/// 注入 Android `ConnectivityManager.LinkProperties` 采集到的物理/Tailscale 活动网卡地址与 IPv4 默认网关，
/// 绕开 Android 11+ SELinux 禁止原生 `getifaddrs()` 导致的局域网直连、IPv6 探测与 UPnP/NAT-PMP 失效问题。
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_airhand_android_core_Native_setAndroidLinkInfo(
    mut env: JNIEnv,
    _: JClass,
    json: JString,
) {
    #[derive(serde::Deserialize)]
    struct AddrItem {
        ip: String,
        prefix: u8,
        #[serde(default)]
        p2p: bool,
        #[serde(default)]
        name: String,
    }
    #[derive(serde::Deserialize)]
    struct GatewayItem {
        lan: String,
        gw: String,
    }
    #[derive(serde::Deserialize)]
    struct Payload {
        #[serde(default)]
        addrs: Vec<AddrItem>,
        #[serde(default)]
        gateways: Vec<GatewayItem>,
    }
    let Some(raw) = get_string(&mut env, &json) else {
        return;
    };
    let Ok(payload) = serde_json::from_str::<Payload>(&raw) else {
        return;
    };
    let addrs = payload
        .addrs
        .into_iter()
        .filter_map(|item| {
            let ip = item.ip.parse::<std::net::IpAddr>().ok()?;
            Some(airhand_link::udp::AndroidLinkAddr {
                ip,
                prefix_len: item.prefix,
                is_p2p: item.p2p,
                name: if item.name.is_empty() {
                    "wlan0".into()
                } else {
                    item.name
                },
            })
        })
        .collect();
    let gateways = payload
        .gateways
        .into_iter()
        .filter_map(|g| {
            let lan = g.lan.parse::<std::net::Ipv4Addr>().ok()?;
            let gw = g.gw.parse::<std::net::Ipv4Addr>().ok()?;
            Some((lan, gw))
        })
        .collect();
    airhand_link::udp::set_android_link_info(addrs, gateways);
}

/// 校验服务器证书指纹：合法返回 null，否则返回原因（英文）
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_airhand_android_core_Native_checkFingerprint(
    mut env: JNIEnv,
    _: JClass,
    fp: JString,
) -> jstring {
    let fp = get_string(&mut env, &fp).unwrap_or_default();
    let r = airhand_link::net::parse_fingerprint(&fp)
        .err()
        .map(|e| e.to_string());
    new_string(&mut env, r)
}

// ───────────────────────────── 控制端 ─────────────────────────────

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_airhand_android_core_Native_ctlStart(
    mut env: JNIEnv,
    _: JClass,
    cfg: JString,
) -> jlong {
    let Some(cfg) = get_string(&mut env, &cfg) else {
        throw(&mut env, "null config");
        return 0;
    };
    let cfg: ctl::LinkSettings = match serde_json::from_str(&cfg) {
        Ok(c) => c,
        Err(e) => {
            throw(&mut env, format!("bad config: {e}"));
            return 0;
        }
    };
    match guard(Err(anyhow::anyhow!("panic")), || Ctl::start(&cfg)) {
        Ok(c) => {
            let h = NEXT.fetch_add(1, Ordering::Relaxed);
            CTLS.lock().unwrap().insert(h, c);
            h
        }
        Err(e) => {
            throw(&mut env, format!("{e:#}"));
            0
        }
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_airhand_android_core_Native_setAccountLease(
    mut env: JNIEnv,
    _: JClass,
    json: JString,
    session_expiry: jlong,
) {
    use airhand_link::account_pairing::{self, AccountLease};
    account_pairing::require_account();
    LEASE_REFRESHER_REGISTERED.call_once(|| {
        account_pairing::register_signal_refresher(Some(Arc::new(signal_lease_refresh)));
    });
    let lease = get_string(&mut env, &json)
        .and_then(|value| serde_json::from_str::<AccountLease>(&value).ok())
        .map(|lease| lease.limit_to(session_expiry));
    account_pairing::set_active(lease);
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_airhand_android_core_Native_awaitLeaseRefreshRequest(
    _: JNIEnv,
    _: JClass,
    timeout_ms: jint,
) -> jboolean {
    guard(JNI_FALSE, || {
        let (lock, cv) = &*LEASE_REFRESH_STATE;
        let wait = timeout(timeout_ms);
        let mut state = lock.lock().unwrap();
        if state.1 != state.0 {
            state.1 = state.0;
            return JNI_TRUE;
        }
        if wait.is_zero() {
            return JNI_FALSE;
        }
        let (mut state, _) = cv
            .wait_timeout_while(state, wait, |s| s.1 == s.0)
            .unwrap();
        if state.1 != state.0 {
            state.1 = state.0;
            JNI_TRUE
        } else {
            JNI_FALSE
        }
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_airhand_android_core_Native_ctlSetRelayToken(
    mut env: JNIEnv,
    _: JClass,
    h: jlong,
    token: JString,
) {
    if let Some(c) = ctl(h) {
        c.set_relay_token(get_string(&mut env, &token));
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_airhand_android_core_Native_accountTransferRoom(
    mut env: JNIEnv, _: JClass, token: JString,
) -> jstring {
    let token = get_string(&mut env, &token);
    let value = guard(None, || {
        use airhand_link::edition::{EDITION_SERVER, EDITION_SERVER_FP};
        use base64::Engine;
        let mut link = airhand_link::LinkConfig::new(EDITION_SERVER, EDITION_SERVER_FP, "", "android").ok()?;
        if !link.matches_pinned_relay(EDITION_SERVER, EDITION_SERVER_FP) { return None }
        link.relay_token = Some(Arc::new(move || token.clone()));
        let room = rt::rt().block_on(airhand_link::net::account_room(&link))?;
        let id = room.id.iter().map(|b| format!("{b:02x}")).collect::<String>();
        let key = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(room.key);
        Some(serde_json::json!({"id": id, "key": key, "relayAllowed": room.relay_allowed == Some(true), "wsTicket": room.ws_ticket}).to_string())
    });
    new_string(&mut env, value)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_airhand_android_core_Native_ctlStop(
    _: JNIEnv,
    _: JClass,
    h: jlong,
) {
    let c = CTLS.lock().unwrap().remove(&h);
    // 在运行时外面 drop：ControllerService 的 Drop 只是中止任务
    drop(c);
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_airhand_android_core_Native_ctlPollEvent(
    mut env: JNIEnv,
    _: JClass,
    h: jlong,
    timeout_ms: jint,
) -> jstring {
    let Some(c) = ctl(h) else {
        return std::ptr::null_mut();
    };
    let e = guard(None, || c.poll_event(timeout(timeout_ms)));
    new_string(&mut env, e)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_airhand_android_core_Native_ctlCall(
    mut env: JNIEnv,
    _: JClass,
    h: jlong,
    json: JString,
) -> jstring {
    let json = get_string(&mut env, &json).unwrap_or_default();
    let r = match ctl(h) {
        Some(c) => guard(
            r#"{"err":{"kind":"failed","detail":"panic"}}"#.to_string(),
            || c.call(&json),
        ),
        None => r#"{"err":{"kind":"notConnected"}}"#.to_string(),
    };
    new_string(&mut env, Some(r))
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_airhand_android_core_Native_ctlPollSession(
    env: JNIEnv,
    _: JClass,
    h: jlong,
    sid: jint,
    timeout_ms: jint,
) -> jbyteArray {
    let Some(c) = ctl(h) else {
        return std::ptr::null_mut();
    };
    match guard(None, || c.poll_session(sid as u32, timeout(timeout_ms))) {
        Some(b) => env
            .byte_array_from_slice(&b)
            .map(|a| a.into_raw())
            .unwrap_or(std::ptr::null_mut()),
        None => std::ptr::null_mut(),
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_airhand_android_core_Native_ctlPollSessionBuf(
    env: JNIEnv,
    _: JClass,
    h: jlong,
    sid: jint,
    buf: jni::objects::JByteBuffer,
    timeout_ms: jint,
) -> jint {
    let Some(c) = ctl(h) else {
        return -1;
    };
    let Ok(ptr) = env.get_direct_buffer_address(&buf) else {
        return -1;
    };
    let Ok(cap) = env.get_direct_buffer_capacity(&buf) else {
        return -1;
    };
    if ptr.is_null() || cap == 0 {
        return -1;
    }
    // SAFETY: Caller passes a pinned Java DirectByteBuffer with at least `cap` writable bytes for the call duration.
    let dst = unsafe { std::slice::from_raw_parts_mut(ptr, cap) };
    match guard(airhand_mobile::PopIntoResult::Empty, || {
        c.poll_session_into(sid as u32, dst, timeout(timeout_ms))
    }) {
        airhand_mobile::PopIntoResult::Written(n) => n as jint,
        airhand_mobile::PopIntoResult::Empty => 0,
        airhand_mobile::PopIntoResult::TooSmall(needed) => {
            -(needed.min((i32::MAX - 1) as usize) as jint) - 1
        }
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_airhand_android_core_Native_ctlAck(
    _: JNIEnv,
    _: JClass,
    h: jlong,
    sid: jint,
    seq: jint,
) {
    if let Some(c) = ctl(h) {
        c.ack(sid as u32, seq as u32);
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_airhand_android_core_Native_ctlKey(
    mut env: JNIEnv,
    _: JClass,
    h: jlong,
    sid: jint,
    code: JString,
    down: jboolean,
) {
    let Some(c) = ctl(h) else {
        return;
    };
    let Some(code) = get_string(&mut env, &code) else {
        return;
    };
    guard((), || c.key(sid as u32, code, down == JNI_TRUE));
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_airhand_android_core_Native_ctlSendMouseMove(
    _: JNIEnv,
    _: JClass,
    h: jlong,
    sid: jint,
    x: jni::sys::jfloat,
    y: jni::sys::jfloat,
) {
    if let Some(c) = ctl(h) {
        guard((), || c.mouse_move(sid as u32, x, y));
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_airhand_android_core_Native_ctlSendMouseDelta(
    _: JNIEnv,
    _: JClass,
    h: jlong,
    sid: jint,
    dx: jint,
    dy: jint,
) {
    if let Some(c) = ctl(h) {
        guard((), || c.mouse_delta(sid as u32, dx, dy));
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_airhand_android_core_Native_ctlSendMouseButton(
    _: JNIEnv,
    _: JClass,
    h: jlong,
    sid: jint,
    button: jint,
    down: jboolean,
) {
    if let Some(c) = ctl(h) {
        guard((), || {
            c.mouse_button(sid as u32, button.clamp(0, 255) as u8, down == JNI_TRUE)
        });
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_airhand_android_core_Native_ctlSendWheel(
    _: JNIEnv,
    _: JClass,
    h: jlong,
    sid: jint,
    dx: jint,
    dy: jint,
) {
    if let Some(c) = ctl(h) {
        guard((), || {
            c.wheel(
                sid as u32,
                dx.clamp(i16::MIN as i32, i16::MAX as i32) as i16,
                dy.clamp(i16::MIN as i32, i16::MAX as i32) as i16,
            )
        });
    }
}

// ───────────────────────────── 剪贴板里的文件（见 files） ─────────────────────────────

/// 列出对方复制的文件里的目录（`path` 是 JSON 数组）：`{"entries":[...]}` 或 `{"error":"..."}`。阻塞的
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_airhand_android_core_Native_filesList(
    mut env: JNIEnv,
    _: JClass,
    key: jlong,
    path: JString,
    recursive: jboolean,
) -> jstring {
    let path = get_string(&mut env, &path).unwrap_or_default();
    let r = guard(r#"{"error":"io"}"#.to_string(), || {
        files::list(key, &path, recursive == JNI_TRUE)
    });
    new_string(&mut env, Some(r))
}

/// 打开对方的一个文件（读的时候才取）：文件的编号，公告不在了是 0
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_airhand_android_core_Native_filesOpen(
    mut env: JNIEnv,
    _: JClass,
    key: jlong,
    path: JString,
    size: jlong,
    mtime: jlong,
) -> jlong {
    let path = get_string(&mut env, &path).unwrap_or_default();
    guard(0, || files::open(key, &path, size, mtime))
}

/// 从 `offset` 开始读到 `buf` 的前 `len` 个字节里：读了多少（0 是到末尾了），出错是负数。阻塞的
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_airhand_android_core_Native_filesRead(
    env: JNIEnv,
    _: JClass,
    file: jlong,
    offset: jlong,
    buf: jni::objects::JByteArray,
    len: jint,
) -> jint {
    let mut tmp = vec![0u8; len.max(0) as usize];
    let n = guard(-1, || files::read(file, offset.max(0) as u64, &mut tmp));
    if n > 0 {
        // SAFETY: u8 和 i8 一样大
        let signed = unsafe { std::slice::from_raw_parts(tmp.as_ptr().cast::<i8>(), n as usize) };
        if env.set_byte_array_region(&buf, 0, signed).is_err() {
            return -1;
        }
    }
    n.clamp(i32::MIN as i64, i32::MAX as i64) as jint
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_airhand_android_core_Native_filesClose(
    _: JNIEnv,
    _: JClass,
    file: jlong,
) {
    files::close(file);
}

/// 对方复制的文件放进手机的剪贴板了（放不了也要说）
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_airhand_android_core_Native_filesReady(
    _: JNIEnv,
    _: JClass,
    key: jlong,
) {
    guard((), || files::ready(key));
}

// ───────────────────────────── 被控端 ─────────────────────────────

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_airhand_android_core_Native_hostStart(
    mut env: JNIEnv,
    _: JClass,
    cfg: JString,
) -> jlong {
    let Some(cfg) = get_string(&mut env, &cfg) else {
        throw(&mut env, "null config");
        return 0;
    };
    let cfg: host::HostConfig = match serde_json::from_str(&cfg) {
        Ok(c) => c,
        Err(e) => {
            throw(&mut env, format!("bad config: {e}"));
            return 0;
        }
    };
    match guard(Err(anyhow::anyhow!("panic")), || Host::start(cfg)) {
        Ok(host) => {
            let h = NEXT.fetch_add(1, Ordering::Relaxed);
            HOSTS.lock().unwrap().insert(h, host);
            h
        }
        Err(e) => {
            throw(&mut env, format!("{e:#}"));
            0
        }
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_airhand_android_core_Native_hostStop(
    _: JNIEnv,
    _: JClass,
    h: jlong,
) {
    let host = HOSTS.lock().unwrap().remove(&h);
    drop(host);
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_airhand_android_core_Native_hostPollEvent(
    mut env: JNIEnv,
    _: JClass,
    h: jlong,
    timeout_ms: jint,
) -> jstring {
    let Some(host) = host(h) else {
        return std::ptr::null_mut();
    };
    let e = guard(None, || host.poll_event(timeout(timeout_ms)));
    new_string(&mut env, e)
}

/// 执行 [`host::Op`]。参数不对时抛 IllegalArgumentException
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_airhand_android_core_Native_hostCall(
    mut env: JNIEnv,
    _: JClass,
    h: jlong,
    json: JString,
) {
    let json = get_string(&mut env, &json).unwrap_or_default();
    if let Some(host) = host(h)
        && let Err(e) = guard(Ok(()), || host.call(&json))
    {
        throw(&mut env, format!("{e:#}"));
    }
}

/// 渲染线程每一轮调用：有变化时返回 [`host::video::Tick`] 的 JSON，否则 null
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_airhand_android_core_Native_hostTick(
    mut env: JNIEnv,
    _: JClass,
    h: jlong,
) -> jstring {
    let Some(host) = host(h) else {
        return std::ptr::null_mut();
    };
    let t = guard(None, || host.video_hub().tick());
    new_string(&mut env, t.and_then(|t| serde_json::to_string(&t).ok()))
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_airhand_android_core_Native_hostWaitWindow(
    _: JNIEnv,
    _: JClass,
    h: jlong,
    timeout_ms: jint,
) -> jboolean {
    let Some(host) = host(h) else {
        return JNI_TRUE;
    };
    if guard(true, || host.video_hub().wait_window(timeout(timeout_ms))) {
        JNI_TRUE
    } else {
        JNI_FALSE
    }
}

fn direct_slice<'a>(env: &JNIEnv, buf: &JByteBuffer, offset: jint, len: jint) -> Option<&'a [u8]> {
    let ptr = env.get_direct_buffer_address(buf).ok()?;
    let cap = env.get_direct_buffer_capacity(buf).ok()?;
    let (offset, len) = (usize::try_from(offset).ok()?, usize::try_from(len).ok()?);
    if offset.checked_add(len)? > cap {
        return None;
    }
    // SAFETY: 直接缓冲区在这次 JNI 调用期间有效，范围已经检查过
    Some(unsafe { std::slice::from_raw_parts(ptr.add(offset), len) })
}

/// 编码器的一个输出。`flags`：bit0 = 关键帧，bit1 = 参数集（codec config）；`codec`：0 H.264 / 1 HEVC / 2 AV1
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub extern "system" fn Java_app_airhand_android_core_Native_hostVideo(
    env: JNIEnv,
    _: JClass,
    h: jlong,
    buf: JByteBuffer,
    offset: jint,
    len: jint,
    flags: jint,
    capture_us: jlong,
    codec: jint,
    width: jint,
    height: jint,
) {
    let Some(host) = host(h) else { return };
    let Some(data) = direct_slice(&env, &buf, offset, len) else {
        tracing::warn!("hostVideo: bad buffer");
        return;
    };
    let codec = match codec {
        1 => Codec::H265,
        2 => Codec::AV1,
        _ => Codec::H264,
    };
    guard((), || {
        host.video_hub().push(
            data,
            flags & 1 != 0,
            flags & 2 != 0,
            capture_us.max(0) as u64,
            codec,
            width.clamp(0, u16::MAX as i32) as u16,
            height.clamp(0, u16::MAX as i32) as u16,
        )
    });
}

/// 一个 Opus 包
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_airhand_android_core_Native_hostAudio(
    env: JNIEnv,
    _: JClass,
    h: jlong,
    buf: JByteBuffer,
    offset: jint,
    len: jint,
    capture_us: jlong,
) {
    let Some(host) = host(h) else { return };
    let Some(data) = direct_slice(&env, &buf, offset, len) else {
        return;
    };
    guard((), || host.audio_hub().push(data, capture_us.max(0) as u64));
}

/// 解析 `airhand://server?...` 配置码或纯 `host:port`（返回统一 JSON，与桌面端共享解析逻辑）
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_airhand_android_core_Native_parseServerInvite(
    mut env: JNIEnv,
    _: JClass,
    input: JString,
) -> jstring {
    let input = get_string(&mut env, &input).unwrap_or_default();
    let json = airhand_mobile::parse_server_invite_json(&input);
    new_string(&mut env, Some(json))
}

/// 生成标准 `airhand://server?...` 配置码（返回统一 JSON）
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_airhand_android_core_Native_formatServerInvite(
    mut env: JNIEnv,
    _: JClass,
    addr: JString,
    fp: JString,
    name: JString,
) -> jstring {
    let addr = get_string(&mut env, &addr).unwrap_or_default();
    let fp = get_string(&mut env, &fp).unwrap_or_default();
    let name = get_string(&mut env, &name).filter(|s| !s.trim().is_empty());
    let json = airhand_mobile::format_server_invite_json(&addr, &fp, name.as_deref());
    new_string(&mut env, Some(json))
}

// ───────────────────────────── 原生 SSH / SFTP / 实时探针 ─────────────────────────────

static SSH_MGR: LazyLock<Arc<airhand_ssh::SshManager>> =
    LazyLock::new(|| Arc::new(airhand_ssh::SshManager::new()));
static SSH_EVENTS: LazyLock<queue::Queue<String>> = LazyLock::new(|| queue::Queue::new(1024));

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_airhand_android_core_Native_sshConnect(
    mut env: JNIEnv,
    _: JClass,
    config_json: JString,
) -> jlong {
    let Some(raw) = get_string(&mut env, &config_json) else {
        throw(&mut env, "null ssh config");
        return 0;
    };
    let cfg: airhand_ssh::SshConnectConfig = match serde_json::from_str(&raw) {
        Ok(c) => c,
        Err(e) => {
            throw(&mut env, format!("bad ssh config: {e}"));
            return 0;
        }
    };
    guard(0, || {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let mgr = SSH_MGR.clone();
        let sid = rt::rt().block_on(async move {
            let sid = mgr.connect(cfg, tx).await;
            tokio::spawn(async move {
                while let Some(ev) = rx.recv().await {
                    if let Ok(line) = serde_json::to_string(&ev) {
                        SSH_EVENTS.push(line);
                    }
                }
            });
            sid
        });
        sid as jlong
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_airhand_android_core_Native_sshPollEvent(
    mut env: JNIEnv,
    _: JClass,
    timeout_ms: jint,
) -> jstring {
    let ev = guard(None, || SSH_EVENTS.pop(timeout(timeout_ms)));
    new_string(&mut env, ev)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_airhand_android_core_Native_sshInput(
    mut env: JNIEnv,
    _: JClass,
    sid: jlong,
    data_b64: JString,
) -> jboolean {
    let Some(b64) = get_string(&mut env, &data_b64) else {
        return JNI_FALSE;
    };
    use base64::Engine as _;
    let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(b64.as_bytes()) else {
        return JNI_FALSE;
    };
    let ok = guard(false, || {
        rt::rt().block_on(SSH_MGR.send_input(sid as u64, bytes))
    });
    if ok { JNI_TRUE } else { JNI_FALSE }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_airhand_android_core_Native_sshResize(
    _: JNIEnv,
    _: JClass,
    sid: jlong,
    cols: jint,
    rows: jint,
) -> jboolean {
    let ok = guard(false, || {
        rt::rt().block_on(SSH_MGR.resize(sid as u64, cols.max(20) as u32, rows.max(6) as u32))
    });
    if ok { JNI_TRUE } else { JNI_FALSE }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_airhand_android_core_Native_sshClose(
    _: JNIEnv,
    _: JClass,
    sid: jlong,
) {
    guard((), || {
        rt::rt().block_on(SSH_MGR.close(sid as u64));
    });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_airhand_android_core_Native_sshSftp(
    mut env: JNIEnv,
    _: JClass,
    sid: jlong,
    req_json: JString,
) -> jstring {
    let raw = get_string(&mut env, &req_json).unwrap_or_default();
    let resp = guard(
        airhand_ssh::SftpResp::Err {
            message: "sftp panic".into(),
        },
        || {
            let req: airhand_ssh::SftpReq = match serde_json::from_str(&raw) {
                Ok(r) => r,
                Err(e) => {
                    return airhand_ssh::SftpResp::Err {
                        message: format!("bad sftp req: {e}"),
                    };
                }
            };
            rt::rt().block_on(SSH_MGR.sftp_call(sid as u64, req))
        },
    );
    let json = serde_json::to_string(&resp).unwrap_or_else(|_| r#"{"kind":"err","message":"serialize"}"#.into());
    new_string(&mut env, Some(json))
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_airhand_android_core_Native_sshPower(
    mut env: JNIEnv, _: JClass, sid: jlong, action: JString,
) -> jstring {
    let action = get_string(&mut env, &action).unwrap_or_default();
    let json = guard(serde_json::json!({"ok": false, "error": "SSH request interrupted; outcome unknown"}), || {
        let action = match action.as_str() {
            "restart" => airhand_ssh::SshPowerAction::Restart,
            "shutdown" => airhand_ssh::SshPowerAction::Shutdown,
            _ => return serde_json::json!({"ok": false, "error": "Unsupported SSH power action"}),
        };
        match rt::rt().block_on(SSH_MGR.power(sid as u64, action)) {
            Ok(()) => serde_json::json!({"ok": true}),
            Err(e) => serde_json::json!({"ok": false, "error": format!("{e:#}")}),
        }
    });
    new_string(&mut env, Some(json.to_string()))
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_airhand_android_core_Native_sshExecQuick(
    mut env: JNIEnv,
    _: JClass,
    sid: jlong,
    cmd: JString,
) -> jstring {
    let cmd = get_string(&mut env, &cmd).unwrap_or_default();
    let out = guard(String::new(), || {
        rt::rt()
            .block_on(SSH_MGR.exec_quick(sid as u64, &cmd))
            .unwrap_or_default()
    });
    new_string(&mut env, Some(out))
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_airhand_android_core_Native_sshClassifyNetwork(
    mut env: JNIEnv,
    _: JClass,
    host: JString,
) -> jstring {
    let host = get_string(&mut env, &host).unwrap_or_default();
    new_string(&mut env, Some(airhand_ssh::classify_network(&host).to_string()))
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_airhand_android_core_Native_sshProbeTargets(
    mut env: JNIEnv,
    _: JClass,
    targets_json: JString,
) -> jstring {
    let raw = get_string(&mut env, &targets_json).unwrap_or_default();
    let res = guard(Vec::new(), || {
        #[derive(serde::Deserialize)]
        struct ProbeItem {
            host: String,
            #[serde(default)]
            dns_name: String,
            #[serde(default)]
            os: String,
            #[serde(default = "default_ssh_port")]
            port: u16,
        }
        fn default_ssh_port() -> u16 {
            22
        }
        let items: Vec<ProbeItem> = serde_json::from_str(&raw).unwrap_or_default();
        let tuples = items
            .into_iter()
            .map(|x| (x.host, x.dns_name, x.os, x.port))
            .collect();
        rt::rt().block_on(airhand_ssh::probe_ssh_targets(tuples))
    });
    let json = serde_json::to_string(&res).unwrap_or_else(|_| "[]".into());
    new_string(&mut env, Some(json))
}
