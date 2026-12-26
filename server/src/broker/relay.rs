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
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use airhand_proto::files::{self, reset};
use airhand_proto::{
    MAX_FILE_STREAMS, MAX_FRAME_STREAMS, Role, SessionHeader, SessionLane, datagram,
};
use anyhow::{Context, Result, anyhow, bail};
use bytes::Bytes;
use quinn::{ReadError, RecvStream, SendStream, VarInt, WriteError};
use rand::Rng;
use std::sync::{Arc, OnceLock};
use tokio::sync::watch;
use tokio::time::timeout;
use tracing::{debug, info};

use super::limits::SlotGuard;
use super::{Broker, HANDSHAKE_TIMEOUT};

/// 两端的控制通道最多等这么久
// Allow the bounded local approval prompt to finish before expiring unstarted sessions.
const PENDING_TTL: Duration = Duration::from_secs(65);

/// Media may start while the original QUIC sockets negotiate a direct
/// path. One shared allowance covers both directions and all media lanes,
/// including datagrams served from the hot peer cache.
const ASSIST_WINDOW: Duration = Duration::from_secs(12);
const ASSIST_BYTES: u64 = 6 * 1024 * 1024;

struct AssistBudget {
    started: OnceLock<Instant>,
    remaining: AtomicU64,
}

impl AssistBudget {
    fn new() -> Self {
        Self {
            started: OnceLock::new(),
            remaining: AtomicU64::new(ASSIST_BYTES),
        }
    }

    fn take(&self, bytes: usize) -> bool {
        self.started.get_or_init(Instant::now).elapsed() < ASSIST_WINDOW
            && self.remaining.try_update(Ordering::Relaxed, Ordering::Relaxed, |left| {
                left.checked_sub(bytes as u64)
            }).is_ok()
    }
}

/// Only the two persistent ordered streams survive the window. They carry
/// duplicate control frames and clipboard text even after P2P takes over.
/// Pace them instead of resetting a healthy direct session on a burst.
struct AssistLane {
    budget: Arc<AssistBudget>,
    lane: SessionLane,
    ready: Instant,
}

impl AssistLane {
    async fn allow(&mut self, bytes: usize) -> bool {
        let rate = match self.lane {
            SessionLane::Video(_) => return self.budget.take(bytes),
            SessionLane::File => return false,
            SessionLane::Control => 32 * 1024,
            SessionLane::Bulk => 8 * 1024,
        };
        let now = Instant::now();
        if self.ready > now {
            tokio::time::sleep_until(self.ready.into()).await;
        }
        self.ready = self.ready.max(now - Duration::from_secs(1))
            + Duration::from_secs_f64(bytes as f64 / rate as f64);
        true
    }
}

/// 一个会话：从服务器批准开始，到任何一端的控制通道结束为止
pub(super) struct Session {
    /// 两端的连接（编号和连接）
    host: (u64, quinn::Connection),
    ctrl: (u64, quinn::Connection),
    created: Instant,
    /// 每一端开过哪些通道（第 i 位是 i 号通道），`[被控端, 控制端]`
    opened: [u8; 2],
    /// 每一端同时开着几条帧流（见模块说明），`[被控端, 控制端]`
    frames: [u16; 2],
    /// 每一端同时开着几条文件流
    files: [u16; 2],
    /// 这个会话的文件流一共转发了多少字节（会话结束时记进日志）
    file_bytes: Arc<AtomicU64>,
    /// 会话结束时告诉所有转发任务
    ended: watch::Sender<bool>,
    /// 被控端的一个会话槽位，会话结束时归还
    _slot: SlotGuard,
    label: String,
    assist: Option<Arc<AssistBudget>>,
}

const CONTROL: u8 = 1 << SessionLane::Control.number();

impl Session {
    pub(super) fn new(
        host: (u64, quinn::Connection),
        ctrl: (u64, quinn::Connection),
        slot: SlotGuard,
        label: String,
        assisted: bool,
    ) -> Self {
        Self {
            host,
            ctrl,
            created: Instant::now(),
            opened: [0; 2],
            frames: [0; 2],
            files: [0; 2],
            file_bytes: Arc::default(),
            ended: watch::Sender::new(false),
            _slot: slot,
            label,
            assist: assisted.then(|| Arc::new(AssistBudget::new())),
        }
    }

    /// 两端的控制通道都到了
    fn started(&self) -> bool {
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
    mut assist: Option<AssistLane>,
) {
    // 文件接收方可能在发送方等额度时取消，不能等下一次写入才叫停源流。
    let stopped = budget.is_some().then(|| tx.stopped());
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
            if let Some(limit) = &mut assist
                && !limit.allow(batch.iter().map(Bytes::len).sum()).await
            {
                return Err(Stop::OverLimit);
            }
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
        id
    }

    /// 结束一个会话：转发任务随之断开各自的通道，不再转发数据报，归还会话槽位
    pub(super) fn end_session(&self, id: u64) {
        let s = self.sessions.lock().remove(&id);
        if let Some(s) = s {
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
    fn forward_datagram(to: &quinn::Connection, d: Bytes) {
        let kind = datagram::kind(&d);
        if !Self::should_forward_datagram(kind, d.len(), to.datagram_send_buffer_space()) {
            debug!(
                len = d.len(),
                space = to.datagram_send_buffer_space(),
                "shedding low-priority VIDEO_FEC datagram to protect control/input/audio headroom"
            );
            return;
        }
        let _ = to.send_datagram(d);
    }

    pub(super) async fn relay_datagrams(self: Arc<Self>, conn: quinn::Connection, conn_id: u64) {
        enum TargetKind {
            Local {
                conn: quinn::Connection,
                assist: Option<Arc<AssistBudget>>,
            },
            Backbone {
                peer_relay_id: u16,
                relay_epoch: u32,
            },
        }
        struct Target {
            kind: TargetKind,
            ended: watch::Receiver<bool>,
        }
        let mut peers = HashMap::<u64, Target>::new();
        let live = |ended: &watch::Receiver<bool>| matches!(ended.has_changed(), Ok(false));
        while let Ok(d) = conn.read_datagram().await {
            let Some(session_id) = datagram::session(&d) else {
                continue;
            };
            if !peers.get(&session_id).is_some_and(|t| live(&t.ended)) {
                peers.retain(|_, t| live(&t.ended));
                let found = self
                    .sessions
                    .lock()
                    .get(&session_id)
                    .and_then(|s| {
                        Some(Target {
                            kind: TargetKind::Local {
                                conn: s.peer_of(conn_id)?.clone(),
                                assist: s.assist.clone(),
                            },
                            ended: s.ended.subscribe(),
                        })
                    })
                    .or_else(|| {
                        self.edge_target_for(session_id, conn_id).map(|t| match t {
                            super::fabric::EdgeForwardTarget::Local { peer, ended } => Target {
                                kind: TargetKind::Local {
                                    conn: peer,
                                    assist: None,
                                },
                                ended,
                            },
                            super::fabric::EdgeForwardTarget::Backbone {
                                peer_relay_id,
                                relay_epoch,
                                ended,
                            } => Target {
                                kind: TargetKind::Backbone {
                                    peer_relay_id,
                                    relay_epoch,
                                },
                                ended,
                            },
                        })
                    });
                let Some(target) = found else { continue };
                peers.insert(session_id, target);
            }
            match &peers[&session_id].kind {
                TargetKind::Local { conn: to, assist } => {
                    if assist.as_ref().is_none_or(|a| a.take(d.len())) {
                        Self::forward_datagram(to, d);
                    }
                }
                TargetKind::Backbone {
                    peer_relay_id,
                    relay_epoch,
                } => {
                    if let Some(mesh) = &self.backbone {
                        let _ = mesh.forward_datagram(*peer_relay_id, *relay_epoch, &d);
                    }
                }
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
                if file && s.assist.is_some() {
                    return Some(Err("P2P bootstrap does not relay files"));
                }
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
                let budget = file_budget.map(|left| Budget {
                    left,
                    counted: [s.file_bytes.clone(), self.file_bytes.clone()],
                });
                let assist = s.assist.clone().map(|budget| AssistLane {
                    lane,
                    budget,
                    ready: Instant::now(),
                });
                Some(Ok((peer, s.ended.subscribe(), side, budget, assist)))
            })
        };
        let (peer, ended, side, budget, assist) = match found {
            Some(Ok(found)) => found,
            Some(Err(why)) => {
                reject(recv);
                bail!("session lane {lane:?} rejected: {why}");
            }
            None => {
                // 回退查无状态边缘中转会话表（支持单跳边缘转发与 M4 两跳骨干转发；短等对端票据到达消除竞态）
                if let Some(edge_target) = self
                    .wait_edge_target_for(session_id, conn_id, HANDSHAKE_TIMEOUT)
                    .await
                {
                    return match edge_target {
                        super::fabric::EdgeForwardTarget::Local { peer, ended } => {
                            let open = async {
                                let mut send = peer.open_uni().await?;
                                send.set_priority(lane.priority())?;
                                send.write_all(&h.encode()).await?;
                                anyhow::Ok(send)
                            };
                            match timeout(HANDSHAKE_TIMEOUT, open).await {
                                Ok(Ok(send)) => {
                                    pipe(recv, send, ended, None, None).await;
                                    Ok(())
                                }
                                r => {
                                    reject(recv);
                                    Err(anyhow!("can't open edge relay lane: {r:?}"))
                                }
                            }
                        }
                        super::fabric::EdgeForwardTarget::Backbone {
                            peer_relay_id,
                            relay_epoch,
                            ended: _,
                        } => {
                            let Some(mesh) = &self.backbone else {
                                reject(recv);
                                bail!("backbone mesh not configured for two-hop session {session_id}");
                            };
                            let bhdr = airhand_proto::relay_fabric::BackboneStreamHeader {
                                session_id,
                                relay_epoch,
                                lane: lane.number(),
                            };
                            mesh.forward_stream(peer_relay_id, bhdr, recv).await
                        }
                    };
                }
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
                pipe(recv, send, ended, budget, assist).await;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn assisted_media_is_bounded_across_streams_datagrams_and_time() {
        let mut budget = AssistBudget::new();
        assert!(budget.started.get().is_none(), "local approval does not consume media time");
        assert!(budget.take(ASSIST_BYTES as usize - 1));
        assert!(budget.started.get().is_some());
        assert!(!budget.take(2));
        assert!(budget.take(1));
        assert!(!budget.take(1));
        budget.remaining.store(100, Ordering::Relaxed);
        budget.started = OnceLock::from(Instant::now() - ASSIST_WINDOW);
        assert!(!budget.take(1));
    }
}
