//! 会话中转。会话由 [`super::registry`] 登记（[`Broker::add_session`]），从那时起：
//!
//! * 每条流的头只携带会话 ID 和通道编号。中转按通道设置优先级，成批转发已有的 `Bytes` 块（[`pipe`]），不解析负载；
//! * 控制和大块通道每端各一条常驻流；视频每帧一条流，每端同时开着的不超过 [`MAX_FRAME_STREAMS`]；
//! * 文件每次取用一条流，每端同时开着的不超过 [`MAX_FILE_STREAMS`]。当一条流超过服务器配置的
//!   `files::wire_size(file_limit)` 就两头都 reset（`files::reset::RELAY_LIMIT`）。服务器看不到内容，只能按单条流兜底：
//!   一次粘贴的总量由给的一方遵守；
//! * 一端 reset / 叫停了一条流，转给另一端的那条也用同一个错误码 reset / 叫停（文件流靠它说明原因）；
//! * 会话的数据报按开头的会话 ID 在两端之间原样转发（[`Broker::relay_datagrams`]）。
//!
//! 任何一端的控制通道（0 号）结束，整个会话结束：其它通道随之断开、不再转发数据报、归还会话槽位。
//! 两端的控制通道一直没都到的会话由 [`Broker::janitor`] 清掉。

use std::collections::HashMap;
use std::sync::atomic::{AtomicU8, AtomicU16, AtomicU32, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use airhand_proto::files::{self, reset};
use airhand_proto::{
    MAX_FILE_STREAMS, MAX_FRAME_STREAMS, Role, SessionHeader, SessionLane, datagram,
};
use anyhow::{Context, Result, anyhow, bail};
use bytes::Bytes;
use quinn::{ReadError, RecvStream, SendStream, VarInt, WriteError};
use rand::Rng;
use std::sync::Arc;
use tokio::sync::watch;
use tokio::time::timeout;
use tracing::{debug, info};

use super::limits::SlotGuard;
use super::{Broker, HANDSHAKE_TIMEOUT};

/// 两端的控制通道最多等这么久
const PENDING_TTL: Duration = Duration::from_secs(20);

/// 一个会话：从服务器批准开始，到任何一端的控制通道结束为止
pub(super) struct Session {
    /// 两端的连接（编号和连接）
    pub(super) host: (u64, quinn::Connection),
    pub(super) ctrl: (u64, quinn::Connection),
    pub(super) created: Instant,
    /// 每一端开过哪些通道（第 i 位是 i 号通道），`[被控端, 控制端]`
    opened: [u8; 2],
    /// 每一端同时开着几条帧流（见模块说明），`[被控端, 控制端]`
    pub(super) frames: [u16; 2],
    /// 每一端同时开着几条文件流
    pub(super) files: [u16; 2],
    /// 这个会话的视频流/FEC一共转发了多少字节
    pub(super) video_bytes: Arc<AtomicU64>,
    /// 这个会话的文件流一共转发了多少字节（会话结束时记进日志）
    pub(super) file_bytes: Arc<AtomicU64>,
    /// 这个会话的音频数据报一共转发了多少字节
    pub(super) audio_bytes: Arc<AtomicU64>,
    /// 这个会话的控制/输入/大块通道一共转发了多少字节
    pub(super) ctrl_bytes: Arc<AtomicU64>,
    /// 客户端上报的直连路径类型：0=Relay/未直连, 1=P2p, 2=Lan, 3=Tailscale
    pub(super) direct_path: AtomicU8,
    /// 客户端上报的直连 RTT（毫秒）
    pub(super) direct_rtt_ms: AtomicU32,
    /// 客户端上报的直连丢包率（百分之一百分点，如 25 = 0.25%）
    pub(super) direct_loss_x100: AtomicU16,
    /// 客户端上报的直连累计总字节数（tx + rx）
    pub(super) direct_bytes: AtomicU64,
    /// 会话结束时告诉所有转发任务
    ended: watch::Sender<bool>,
    /// 被控端的一个会话槽位，会话结束时归还
    _slot: SlotGuard,
    label: String,
    pub(super) host_code: u32,
    pub(super) host_name: String,
    pub(super) host_os: String,
    pub(super) ctrl_name: String,
    pub(super) ctrl_os: String,
}

const CONTROL: u8 = 1 << SessionLane::Control.number();

impl Session {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn new(
        host: (u64, quinn::Connection),
        ctrl: (u64, quinn::Connection),
        slot: SlotGuard,
        label: String,
        host_code: u32,
        host_name: String,
        host_os: String,
        ctrl_name: String,
        ctrl_os: String,
    ) -> Self {
        Self {
            host,
            ctrl,
            created: Instant::now(),
            opened: [0; 2],
            frames: [0; 2],
            files: [0; 2],
            video_bytes: Arc::default(),
            file_bytes: Arc::default(),
            audio_bytes: Arc::default(),
            ctrl_bytes: Arc::default(),
            direct_path: AtomicU8::new(0),
            direct_rtt_ms: AtomicU32::new(0),
            direct_loss_x100: AtomicU16::new(0),
            direct_bytes: AtomicU64::new(0),
            ended: watch::Sender::new(false),
            _slot: slot,
            label,
            host_code,
            host_name,
            host_os,
            ctrl_name,
            ctrl_os,
        }
    }

    /// 两端的控制通道都到了
    pub(super) fn started(&self) -> bool {
        self.opened.iter().all(|o| o & CONTROL != 0)
    }

    /// 连接 `conn_id` 发来的东西转给谁；不是这个会话的两端时为 `None`
    fn peer_of(&self, conn_id: u64) -> Option<&quinn::Connection> {
        if conn_id == self.host.0 {
            Some(&self.ctrl.1)
        } else if conn_id == self.ctrl.0 {
            Some(&self.host.1)
        } else {
            None
        }
    }
}

fn reject(recv: RecvStream) {
    reject_with(recv, 1);
}

fn reject_with(mut recv: RecvStream, code: u32) {
    let _ = recv.stop(VarInt::from_u32(code));
}

/// 一条文件流最多转发多少字节、转发了的记在哪里（见模块说明）
pub(super) struct Budget {
    /// 还能转发多少（`None`：不限）
    left: Option<u64>,
    /// 接收方取消时立即叫停源流（文件流用）
    stop_on_cancel: bool,
    /// 这个会话的、整个服务器的
    counted: [Arc<AtomicU64>; 2],
}

/// [`pipe`] 为什么停下来：另一端也用同一个错误码断开
enum Stop {
    /// 发的一端 reset 了（带着它的错误码）
    Reset(VarInt),
    /// 收的一端叫停了
    Stopped(VarInt),
    /// 超过了文件流的上限
    OverLimit,
    /// 连接断了、会话结束了……
    Other,
}

/// 把 `rx` 转进 `tx`，直到 `rx` 结束（之后结束 `tx`）、出错或者会话结束（之后两头都断开）。
/// 一头 reset / 叫停了，另一头用同一个错误码；有 `budget` 时超过了就两头都用 [`reset::RELAY_LIMIT`]
async fn pipe(
    mut rx: RecvStream,
    mut tx: SendStream,
    mut ended: watch::Receiver<bool>,
    mut budget: Option<Budget>,
) {
    // 文件接收方可能在发送方等额度时取消，不能等下一次写入才叫停源流。
    let stopped = budget
        .as_ref()
        .is_some_and(|b| b.stop_on_cancel)
        .then(|| tx.stopped());
    let copy = async {
        let mut chunks = [const { Bytes::new() }; 16];
        loop {
            // 只批量处理已经可读的块，不等凑满。两端 QUIC 每批各拿一次连接锁。
            let n = match rx.read_chunks(&mut chunks).await {
                Ok(Some(n)) => n,
                Ok(None) => return Ok(()),
                Err(ReadError::Reset(code)) => return Err(Stop::Reset(code)),
                Err(_) => return Err(Stop::Other),
            };
            let batch = &mut chunks[..n];
            if let Some(b) = &mut budget {
                let n = batch.iter().map(|chunk| chunk.len() as u64).sum();
                if let Some(left) = &mut b.left {
                    *left = left.checked_sub(n).ok_or(Stop::OverLimit)?;
                }
                for c in &b.counted {
                    c.fetch_add(n, Ordering::Relaxed);
                }
            }
            match tx.write_all_chunks(batch).await {
                Ok(()) => {}
                Err(WriteError::Stopped(code)) => return Err(Stop::Stopped(code)),
                Err(_) => return Err(Stop::Other),
            }
        }
    };
    let r = tokio::select! {
        r = copy => r,
        _ = ended.wait_for(|e| *e) => Err(Stop::Other),
        r = async {
            match stopped {
                Some(stopped) => stopped.await,
                None => std::future::pending().await,
            }
        } => Err(match r {
            Ok(Some(code)) => Stop::Stopped(code),
            _ => Stop::Other,
        }),
    };
    let zero = VarInt::from_u32(0);
    let limit = VarInt::from_u32(reset::RELAY_LIMIT);
    let (reset_with, stop_with) = match r {
        Ok(()) => {
            let _ = tx.finish();
            return;
        }
        Err(Stop::Reset(code)) => (code, zero),
        Err(Stop::Stopped(code)) => (zero, code),
        Err(Stop::OverLimit) => (limit, limit),
        Err(Stop::Other) => (zero, zero),
    };
    let _ = tx.reset(reset_with);
    let _ = rx.stop(stop_with);
}

impl Broker {
    /// 登记一个新会话，从现在起转发它的通道和数据报。返回随机挑的会话 ID（挑和登记在同一把锁里，不会撞上别的会话）
    pub(super) fn add_session(&self, s: Session) -> u64 {
        let mut sessions = self.sessions.lock();
        let mut rng = rand::rng();
        let id = loop {
            let id: u64 = rng.random();
            if id != 0 && !sessions.contains_key(&id) {
                break id;
            }
        };
        sessions.insert(id, s);
        self.sessions_started.fetch_add(1, Ordering::Relaxed);
        id
    }

    /// 结束一个会话：转发任务随之断开各自的通道，不再转发数据报，归还会话槽位
    pub(super) fn end_session(&self, id: u64) {
        let s = self.sessions.lock().remove(&id);
        if let Some(s) = s {
            self.sessions_ended.fetch_add(1, Ordering::Relaxed);
            s.ended.send_replace(true);
            let file_bytes = s.file_bytes.load(Ordering::Relaxed);
            if file_bytes > 0 {
                info!(
                    session_id = id,
                    file_bytes,
                    "{}: session ended, {} of clipboard files relayed",
                    s.label,
                    crate::format_size(file_bytes)
                );
            } else {
                info!(session_id = id, "{}: session ended", s.label);
            }
        }
    }

    /// 更新客户端上报的会话直连遥测（仅允许该会话两端的连接上报）
    pub(super) fn record_direct_telemetry(
        &self,
        conn_id: u64,
        session_id: u64,
        path_kind: u8,
        direct_rtt_ms: u32,
        direct_loss_pct_x100: u16,
        direct_bytes: u64,
    ) {
        let sessions = self.sessions.lock();
        let Some(s) = sessions.get(&session_id) else {
            return;
        };
        if s.host.0 != conn_id && s.ctrl.0 != conn_id {
            return;
        }
        s.direct_path.store(path_kind.min(3), Ordering::Relaxed);
        s.direct_rtt_ms.store(direct_rtt_ms, Ordering::Relaxed);
        s.direct_loss_x100
            .store(direct_loss_pct_x100.min(10_000), Ordering::Relaxed);
        let prev = s.direct_bytes.swap(direct_bytes, Ordering::Relaxed);
        if direct_bytes > prev {
            self.direct_bytes
                .fetch_add(direct_bytes - prev, Ordering::Relaxed);
        }
    }

    /// (会话, 其中两端的控制通道还没都到的)
    pub(super) fn session_counts(&self) -> (usize, usize) {
        let sessions = self.sessions.lock();
        let starting = sessions.values().filter(|s| !s.started()).count();
        (sessions.len(), starting)
    }

    /// 两端的控制通道一直没都到的会话
    pub(super) fn expire_sessions(&self, now: Instant) {
        let expired: Vec<u64> = self
            .sessions
            .lock()
            .iter()
            .filter(|(_, s)| !s.started() && now - s.created > PENDING_TTL)
            .map(|(id, _)| *id)
            .collect();
        for id in expired {
            debug!(session_id = id, "the session never started");
            self.end_session(id);
        }
    }

    /// 转发连接 `conn_id` 发来的数据报：开头的会话 ID 是这条连接所在的会话，就原样转给会话的另一端，否则丢掉。
    /// 数据报本来就可能丢：另一端的发送缓冲满了、太大了，都直接丢掉。
    ///
    /// 声音、画面确认、Ping 每个会话每秒几百个：这条连接自己记着它的会话的另一端（`peers`），
    /// 不用每个数据报都拿一次全局的 `sessions` 锁。会话结束时 `ended` 变了（会话丢掉之后发送端也没了），
    /// 记着的就作废；作废的记录在下一次查全局表时清掉
    /// 中转出向数据报缓冲为高优数据报（`CONTROL` / `INPUT` / `AUDIO`）预留的最小安全余量（8 KB）。
    /// 当剩余缓冲空间不足该阈值时，主动丢弃低优 `VIDEO_FEC` 分片，防止视频冗余流量挤丢鼠标输入、音频与心跳确认。
    const VIDEO_FEC_BUFFER_HEADROOM: usize = 8 * datagram::MAX;

    #[inline]
    fn should_forward_datagram(kind: Option<u8>, payload_len: usize, buffer_space: usize) -> bool {
        match kind {
            Some(datagram::VIDEO_FEC) => {
                buffer_space >= payload_len.saturating_add(Self::VIDEO_FEC_BUFFER_HEADROOM)
            }
            // CONTROL / INPUT / AUDIO（及未知高优控制类）始终放行
            _ => true,
        }
    }

    #[inline]
    fn forward_datagram(
        &self,
        to: &quinn::Connection,
        d: Bytes,
        video_bytes: &AtomicU64,
        audio_bytes: &AtomicU64,
        ctrl_bytes: &AtomicU64,
    ) {
        let kind = datagram::kind(&d);
        let len = d.len() as u64;
        if !Self::should_forward_datagram(kind, d.len(), to.datagram_send_buffer_space()) {
            debug!(
                len = d.len(),
                space = to.datagram_send_buffer_space(),
                "shedding low-priority VIDEO_FEC datagram to protect control/input/audio headroom"
            );
            return;
        }
        if to.send_datagram(d).is_ok() {
            match kind {
                Some(datagram::VIDEO_FEC) => {
                    video_bytes.fetch_add(len, Ordering::Relaxed);
                    self.video_bytes.fetch_add(len, Ordering::Relaxed);
                }
                Some(datagram::AUDIO) => {
                    audio_bytes.fetch_add(len, Ordering::Relaxed);
                    self.audio_bytes.fetch_add(len, Ordering::Relaxed);
                }
                _ => {
                    ctrl_bytes.fetch_add(len, Ordering::Relaxed);
                    self.ctrl_bytes.fetch_add(len, Ordering::Relaxed);
                }
            }
        }
    }

    pub(super) async fn relay_datagrams(self: Arc<Self>, conn: quinn::Connection, conn_id: u64) {
        type DatagramPeer = (
            quinn::Connection,
            watch::Receiver<bool>,
            Arc<AtomicU64>,
            Arc<AtomicU64>,
            Arc<AtomicU64>,
        );
        let mut peers: HashMap<u64, DatagramPeer> = HashMap::new();
        let live = |ended: &watch::Receiver<bool>| matches!(ended.has_changed(), Ok(false));
        while let Ok(d) = conn.read_datagram().await {
            let Some(session_id) = datagram::session(&d) else {
                continue;
            };
            if let Some((to, ended, vb, ab, cb)) = peers.get(&session_id)
                && live(ended)
            {
                self.forward_datagram(to, d, vb, ab, cb);
                continue;
            }
            peers.retain(|_, (_, ended, _, _, _)| live(ended));
            let found = self.sessions.lock().get(&session_id).and_then(|s| {
                let to = s.peer_of(conn_id)?.clone();
                Some((
                    to,
                    s.ended.subscribe(),
                    s.video_bytes.clone(),
                    s.audio_bytes.clone(),
                    s.ctrl_bytes.clone(),
                ))
            });
            if let Some((to, ended, vb, ab, cb)) = found {
                self.forward_datagram(&to, d, &vb, &ab, &cb);
                peers.insert(session_id, (to, ended, vb, ab, cb));
            }
        }
    }

    /// 接受连接 `conn_id`（角色是 `role`）开过来的通道，各自转给会话的另一端
    pub(super) async fn accept_lanes(
        self: Arc<Self>,
        conn: quinn::Connection,
        conn_id: u64,
        role: Role,
    ) {
        let mut tasks = tokio::task::JoinSet::new();
        loop {
            tokio::select! {
                stream = conn.accept_uni() => {
                    let Ok(recv) = stream else { break };
                    let me = self.clone();
                    tasks.spawn(async move {
                        if let Err(e) = me.forward(conn_id, role, recv).await {
                            debug!(conn_id, "session lane rejected: {e:#}");
                        }
                    });
                }
                Some(_) = tasks.join_next() => {}
            }
        }
    }

    /// 会话 `session_id` 的被控端现在开着几条帧流（测试用）
    #[cfg(test)]
    pub(super) fn host_frame_streams(&self, session_id: u64) -> u16 {
        self.sessions
            .lock()
            .get(&session_id)
            .map_or(0, |s| s.frames[0])
    }

    /// 一条帧流转发完了（或者没转成）：会话 `session_id` 第 `side` 端开着的帧流（`file`：文件流）少了一条
    fn frame_done(&self, session_id: u64, side: usize, file: bool) {
        if let Some(s) = self.sessions.lock().get_mut(&session_id) {
            let n = if file {
                &mut s.files[side]
            } else {
                &mut s.frames[side]
            };
            *n = n.saturating_sub(1);
        }
    }

    /// 会话 `session_id` 的文件流一共转发了多少字节（测试用）
    #[cfg(test)]
    pub(super) fn session_file_bytes(&self, session_id: u64) -> u64 {
        self.sessions
            .lock()
            .get(&session_id)
            .map_or(0, |s| s.file_bytes.load(Ordering::Relaxed))
    }

    /// 一条通道（或者一条帧流）：读会话头，向会话的另一端开一条单向流、写同样的会话头，转发到结束。
    /// 控制通道结束时整个会话结束
    async fn forward(
        self: Arc<Self>,
        conn_id: u64,
        role: Role,
        mut recv: RecvStream,
    ) -> Result<()> {
        let mut hdr = [0u8; SessionHeader::LEN];
        timeout(HANDSHAKE_TIMEOUT, recv.read_exact(&mut hdr))
            .await
            .context("timed out reading the session header")??;
        let Some(h) = SessionHeader::decode(&hdr) else {
            reject(recv);
            bail!("invalid session header");
        };
        let session_id = h.session_id;
        let lane = h.lane;
        let file = lane == SessionLane::File;
        // 文件流的上限（会话头之后的字节，见模块说明）：上限是 0 的服务器不转文件
        let file_budget = file.then(|| self.cfg.file_limit.map(files::wire_size));
        if file && self.cfg.file_limit == Some(0) {
            reject_with(recv, reset::RELAY_LIMIT);
            bail!("this server doesn't relay files");
        }
        let found = {
            let mut sessions = self.sessions.lock();
            sessions.get_mut(&session_id).and_then(|s| {
                let side = match role {
                    Role::Host if s.host.0 == conn_id => 0,
                    Role::Controller if s.ctrl.0 == conn_id => 1,
                    _ => return None,
                };
                if file {
                    // 文件流：另外数，上限小得多
                    if s.files[side] >= MAX_FILE_STREAMS {
                        return Some(Err("too many file streams are open"));
                    }
                    s.files[side] += 1;
                } else if matches!(lane, SessionLane::Video(_)) {
                    if s.frames[side] >= MAX_FRAME_STREAMS {
                        return Some(Err("too many frame streams are open"));
                    }
                    s.frames[side] += 1;
                } else {
                    let bit = 1 << lane.number();
                    if s.opened[side] & bit != 0 {
                        return Some(Err("the lane was opened twice"));
                    }
                    s.opened[side] |= bit;
                }
                let peer = s.peer_of(conn_id).expect("one of the two ends").clone();
                let budget = Some(match lane {
                    SessionLane::File => Budget {
                        left: file_budget.flatten(),
                        stop_on_cancel: true,
                        counted: [s.file_bytes.clone(), self.file_bytes.clone()],
                    },
                    SessionLane::Video(_) => Budget {
                        left: None,
                        stop_on_cancel: false,
                        counted: [s.video_bytes.clone(), self.video_bytes.clone()],
                    },
                    SessionLane::Control | SessionLane::Bulk => Budget {
                        left: None,
                        stop_on_cancel: false,
                        counted: [s.ctrl_bytes.clone(), self.ctrl_bytes.clone()],
                    },
                });
                Some(Ok((peer, s.ended.subscribe(), side, budget)))
            })
        };
        let (peer, ended, side, budget) = match found {
            Some(Ok(found)) => found,
            Some(Err(why)) => {
                reject(recv);
                bail!("session lane {lane:?} rejected: {why}");
            }
            None => {
                reject(recv);
                bail!("no such session on this connection: {session_id}");
            }
        };
        let open = async {
            let mut send = peer.open_uni().await?;
            send.set_priority(lane.priority())?;
            send.write_all(&h.encode()).await?;
            anyhow::Ok(send)
        };
        let piped = match timeout(HANDSHAKE_TIMEOUT, open).await {
            Ok(Ok(send)) => {
                pipe(recv, send, ended, budget).await;
                Ok(())
            }
            r => {
                reject(recv);
                Err(anyhow!("can't open the lane to the other end: {r:?}"))
            }
        };
        match lane {
            SessionLane::Video(_) | SessionLane::File => self.frame_done(session_id, side, file),
            SessionLane::Control => self.end_session(session_id),
            SessionLane::Bulk => {}
        }
        piped
    }
}
