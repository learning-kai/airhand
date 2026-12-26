//! 会话的通道和数据报从哪里来、往哪里去（两端共用，中转和直连共用）。
//!
//! 每端为自己要发的每条通道开一条**单向流**（[`open_lane`]），开头是会话头（[`SessionHeader`]）。中转上，服务器按会话 ID
//! 向另一端开一条单向流、写同样的头、转发；直连上，流本来就是另一端开的。所以收的一端不管哪条路，做的都是
//! "接受单向流、读会话头、交给那个会话的那条通道"：中转连接上由 [`Router`] 做（一条连接上可能有好几个会话），
//! 直连上由 [`accept_direct`] 做（一条直连只属于一个会话）。数据报也一样按会话 ID 和种类分发。
//!
//! 一个会话在收的一端是一个 [`Inbox`]：每条通道一个信箱（中转、直连上来的流都放进来，交给 [`crate::merge::Merge`]
//! 合并），声音、控制数据报各一个信箱。
//! 往里放东西的是 [`Feed`]（两条路各拿一个）。
//!
//! 视频每帧一条单向流，同一路视频的帧流进入同一个信箱。

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use airhand_proto::{SessionHeader, SessionLane, datagram};
use anyhow::{Context, Result};
use bytes::Bytes;
use quinn::{Connection, RecvStream, SendStream};
use tokio::sync::mpsc;
use tokio::task::JoinSet;

use crate::tasks::OwnedTask;

/// 东西从哪条路来（画面、声音走哪条路）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Via {
    Relay = 0,
    Direct = 1,
}

/// 对方开过来的一条流
pub struct LaneStream {
    pub recv: RecvStream,
    pub via: Via,
}

/// 一条通道的流：中转上的一条，直连上的（每次直连通了一条），还有帧流
pub type LaneStreams = mpsc::UnboundedReceiver<LaneStream>;

/// 每个会话最多排着这么多个还没交出去的声音数据报。再多就丢：本来就可能丢
const AUDIO_QUEUE: usize = 16;
/// 控制数据报（120fps 双路确认每秒可达 240+ 个，再加上探测和回声，留足队列防挤丢 Echo）
const CONTROL_QUEUE: usize = 256;
/// 键鼠高优数据报信箱（120/240Hz 触控/外接鼠标高频采样 + 双路竞速）
const INPUT_QUEUE: usize = 256;
/// 视频 FEC 分片数据报信箱（120fps 高码率突发分片）
const VIDEO_FEC_QUEUE: usize = 2048;
/// 读会话头最多等这么久
const HEADER_TIMEOUT: Duration = Duration::from_secs(5);
/// 会话还没登记就先到了的流（中转转过来的时候，本端还没处理完服务器的回答）：最多留这么多条、这么久
const EARLY_STREAMS: usize = 16;
const EARLY_TTL: Duration = Duration::from_secs(10);

/// 往一个会话放东西（见模块说明）
#[derive(Clone)]
pub struct Feed {
    /// 按通道的编号（[`SessionLane::number`]）
    lanes: [mpsc::UnboundedSender<LaneStream>; SessionLane::COUNT],
    audio: mpsc::Sender<Bytes>,
    control: mpsc::Sender<(Via, Bytes)>,
    input: mpsc::Sender<Bytes>,
    video_fec: mpsc::Sender<(Via, Bytes)>,
}

/// 一个会话收的一端（见模块说明）
pub struct Inbox {
    pub control: LaneStreams,
    /// 画面的每一路（第 `i` 项是第 `i` 路，一共 [`airhand_proto::MAX_STREAMS`] 路）
    pub video: Vec<LaneStreams>,
    pub bulk: LaneStreams,
    /// 文件通道：剪贴板里的文件，每次取用一条帧流（见 `airhand_proto::files`）
    pub files: LaneStreams,
    /// 声音数据报（整个数据报，还是密文）
    pub audio: mpsc::Receiver<Bytes>,
    /// 控制数据报（同上）和它从哪条路来（探测要从同一条路弹回去）。直连通着时 Ping、Pong、确认两条路各来一份，
    /// 后到的那份解密时被当成重放丢掉
    pub datagrams: mpsc::Receiver<(Via, Bytes)>,
    /// 高频无阻塞键鼠输入数据报（`datagram::INPUT`，还是密文）
    pub input: mpsc::Receiver<Bytes>,
    /// 视频 RS-FEC 分片数据报（`datagram::VIDEO_FEC`，还是密文）和来源路径
    pub video_fec: mpsc::Receiver<(Via, Bytes)>,
    /// 直连上来的流、数据报也放进来
    pub feed: Feed,
}

impl Inbox {
    pub fn new() -> Self {
        let mut streams = [const { None }; SessionLane::COUNT];
        let lanes = std::array::from_fn(|i| {
            let (tx, rx) = mpsc::unbounded_channel();
            streams[i] = Some(rx);
            tx
        });
        let mut take = |lane: SessionLane| streams[lane.number() as usize].take().unwrap();
        let control = take(SessionLane::Control);
        let bulk = take(SessionLane::Bulk);
        let files = take(SessionLane::File);
        let video = (0..airhand_proto::MAX_STREAMS)
            .map(|s| take(SessionLane::Video(s)))
            .collect();
        let (audio_tx, audio) = mpsc::channel(AUDIO_QUEUE);
        let (datagrams_tx, datagrams) = mpsc::channel(CONTROL_QUEUE);
        let (input_tx, input) = mpsc::channel(INPUT_QUEUE);
        let (video_fec_tx, video_fec) = mpsc::channel(VIDEO_FEC_QUEUE);
        Self {
            control,
            video,
            bulk,
            files,
            audio,
            datagrams,
            input,
            video_fec,
            feed: Feed {
                lanes,
                audio: audio_tx,
                control: datagrams_tx,
                input: input_tx,
                video_fec: video_fec_tx,
            },
        }
    }
}

impl Default for Inbox {
    fn default() -> Self {
        Self::new()
    }
}

impl Feed {
    /// 通道不再接收时通知对方停发。
    fn stream(&self, lane: SessionLane, recv: RecvStream, via: Via) {
        let s = LaneStream { recv, via };
        if let Err(mpsc::error::SendError(s)) = self.lanes[lane.number() as usize].send(s) {
            stop(s.recv);
        }
    }

    /// 一个数据报到了。会话跟不上就丢掉：数据报本来就可能丢
    pub fn datagram(&self, d: Bytes, via: Via) {
        match datagram::kind(&d) {
            Some(datagram::AUDIO) => {
                let _ = self.audio.try_send(d);
            }
            Some(datagram::CONTROL) => {
                let _ = self.control.try_send((via, d));
            }
            Some(datagram::INPUT) => {
                let _ = self.input.try_send(d);
            }
            Some(datagram::VIDEO_FEC) => {
                let _ = self.video_fec.try_send((via, d));
            }
            Some(datagram::VIDEO_FEC_DIRECT) if matches!(via, Via::Direct) => {
                let _ = self.video_fec.try_send((via, d));
            }
            _ => {}
        }
    }
}

fn stop(mut recv: RecvStream) {
    let _ = recv.stop(0u32.into());
}

/// 开一条本端发的通道：一条单向流，开头写好会话头。开流、写会话头各最多等 [`HEADER_TIMEOUT`]
/// （写会话头也会被流量控制挡住）；会话头没写完就 reset 这条流
pub async fn open_lane(
    conn: &Connection,
    session_id: u64,
    lane: SessionLane,
) -> Result<SendStream> {
    let mut send = tokio::time::timeout(HEADER_TIMEOUT, conn.open_uni())
        .await
        .context("timed out opening a session lane")??;
    send.set_priority(lane.priority())?;
    let header = SessionHeader::new(session_id, lane).encode();
    let written = tokio::time::timeout(HEADER_TIMEOUT, send.write_all(&header))
        .await
        .context("timed out writing a session header")
        .and_then(|r| r.map_err(Into::into));
    if written.is_err() {
        let _ = send.reset(0u32.into());
    }
    written.map(|()| send)
}

/// 对方在这条通道上开的第一条流（中转上的那条）。握手用：那时还没有直连
pub async fn first_stream(lane: &mut LaneStreams, wait: Duration) -> Result<RecvStream> {
    let s = tokio::time::timeout(wait, lane.recv())
        .await
        .context("the peer didn't open its lane")?
        .context("the session ended")?;
    Ok(s.recv)
}

/// 读一条流开头的会话头；读不出来（超时、不是会话头）就叫对方别发了
async fn header(mut recv: RecvStream) -> Option<(SessionHeader, RecvStream)> {
    let mut b = [0u8; SessionHeader::LEN];
    let read = tokio::time::timeout(HEADER_TIMEOUT, recv.read_exact(&mut b)).await;
    match read {
        Ok(Ok(())) => match SessionHeader::decode(&b) {
            Some(h) => Some((h, recv)),
            None => {
                stop(recv);
                None
            }
        },
        _ => {
            stop(recv);
            None
        }
    }
}

/// 一条连接上的会话：按会话 ID 把对方的流、数据报交给会话（见模块说明）
pub struct Router {
    state: Mutex<RouterState>,
    via: Via,
}

#[derive(Default)]
struct RouterState {
    sessions: HashMap<u64, Feed>,
    early: VecDeque<(Instant, SessionHeader, RecvStream)>,
    attached: std::collections::HashSet<usize>,
}

/// 会话在 [`Router`] 上的登记，丢掉时注销（之后来的流、数据报都不要了）
pub struct Registration {
    router: Arc<Router>,
    session_id: u64,
}

impl Drop for Registration {
    fn drop(&mut self) {
        self.router
            .state
            .lock()
            .unwrap()
            .sessions
            .remove(&self.session_id);
    }
}

impl Router {
    /// 开始分发中转连接 `conn` 上对方的流和数据报（标记为 `Via::Relay`）。返回的任务丢掉时停止
    pub fn start(conn: &Connection) -> (Arc<Self>, OwnedTask<()>) {
        Self::start_via(conn, Via::Relay)
    }

    /// 开始分发连接 `conn` 上对方的流和数据报并指定路径标签 `via`（零中转直连用 `Via::Direct`）
    pub fn start_via(conn: &Connection, via: Via) -> (Arc<Self>, OwnedTask<()>) {
        let mut st = RouterState::default();
        st.attached.insert(conn.stable_id());
        let router = Arc::new(Self {
            state: Mutex::new(st),
            via,
        });
        let task = OwnedTask(tokio::spawn(router.clone().run(conn.clone())));
        (router, task)
    }

    /// 将额外的中转连接（如 Make-Before-Break 热迁移目标边缘节点连接）挂载到同一 [`Router`]，
    /// 幂等去重（按 `conn.stable_id()`）；连接关闭后自动清理，零泄漏。
    pub fn attach(self: &Arc<Self>, conn: &Connection) {
        let id = conn.stable_id();
        {
            let mut st = self.state.lock().unwrap();
            if !st.attached.insert(id) {
                return;
            }
        }
        let router = self.clone();
        let conn = conn.clone();
        tokio::spawn(async move {
            router.clone().run(conn).await;
            router.state.lock().unwrap().attached.remove(&id);
        });
    }

    /// 登记一个会话：之后（以及之前先到了的）这个会话的流、数据报都交给返回的 [`Inbox`]
    pub fn register(self: &Arc<Self>, session_id: u64) -> (Inbox, Registration) {
        let inbox = Inbox::new();
        let mut st = self.state.lock().unwrap();
        st.sessions.insert(session_id, inbox.feed.clone());
        let early = std::mem::take(&mut st.early);
        for (at, h, recv) in early {
            if h.session_id == session_id {
                inbox.feed.stream(h.lane, recv, self.via);
            } else {
                st.early.push_back((at, h, recv));
            }
        }
        drop(st);
        let reg = Registration {
            router: self.clone(),
            session_id,
        };
        (inbox, reg)
    }

    fn stream(&self, h: SessionHeader, recv: RecvStream) {
        let mut st = self.state.lock().unwrap();
        if let Some(feed) = st.sessions.get(&h.session_id) {
            return feed.stream(h.lane, recv, self.via);
        }
        let now = Instant::now();
        while st
            .early
            .front()
            .is_some_and(|(at, ..)| now.duration_since(*at) > EARLY_TTL)
            || st.early.len() >= EARLY_STREAMS
        {
            if let Some((_, _, old)) = st.early.pop_front() {
                stop(old);
            }
        }
        st.early.push_back((now, h, recv));
    }

    fn datagram(&self, d: Bytes) {
        let Some(session_id) = datagram::session(&d) else {
            return;
        };
        // try_send 不等待；在同一把锁内分发，无需逐包克隆整个 Feed。
        if let Some(feed) = self.state.lock().unwrap().sessions.get(&session_id) {
            feed.datagram(d, self.via);
        }
    }

    async fn run(self: Arc<Self>, conn: Connection) {
        let mut headers = JoinSet::new();
        loop {
            tokio::select! {
                s = conn.accept_uni() => match s {
                    Ok(recv) => {
                        headers.spawn(header(recv));
                    }
                    Err(_) => break,
                },
                d = conn.read_datagram() => match d {
                    Ok(d) => self.datagram(d),
                    Err(_) => break,
                },
                // 只匹配 `Some(_)`：写成 `Some(Ok(Some(..)))` 的话，一条读不出会话头的流会让这个分支在这一轮 select
                // 里停用，之后读好了会话头的流要等下一个数据报、下一条新流才处理
                Some(r) = headers.join_next() => {
                    if let Ok(Some((h, recv))) = r {
                        self.stream(h, recv);
                    }
                }
            }
        }
        // 连接关闭时排空已在途的 header 读取任务，避免已到达的拒绝帧（如 PairingRequired）被直接丢弃
        while let Some(r) = headers.join_next().await {
            if let Ok(Some((h, recv))) = r {
                self.stream(h, recv);
            }
        }
    }
}

/// 一条直连上对方的流和数据报都交给会话 `session_id`（直连只属于一个会话）。`first`：已经接受了的第一条流
/// （被控端靠它认出控制端用的是哪一条直连，见 `direct::host`）。直连断了就结束
pub async fn accept_direct(
    conn: Connection,
    session_id: u64,
    feed: Feed,
    first: Option<RecvStream>,
) {
    let mut headers = JoinSet::new();
    if let Some(recv) = first {
        headers.spawn(header(recv));
    }
    loop {
        tokio::select! {
            s = conn.accept_uni() => match s {
                Ok(recv) => {
                    headers.spawn(header(recv));
                }
                Err(_) => break,
            },
            d = conn.read_datagram() => match d {
                Ok(d) if datagram::session(&d) == Some(session_id) => feed.datagram(d, Via::Direct),
                Ok(_) => {}
                Err(_) => break,
            },
            // 只匹配 `Some(_)`（见 Router::run）
            Some(r) = headers.join_next() => match r {
                Ok(Some((h, recv))) if h.session_id == session_id => {
                    feed.stream(h.lane, recv, Via::Direct);
                }
                Ok(Some((_, recv))) => stop(recv),
                _ => {}
            },
        }
    }
    // 直连关闭时排空已在途的 header 读取任务，确保握手拒绝帧等短流仍能投递给会话
    while let Some(r) = headers.join_next().await {
        match r {
            Ok(Some((h, recv))) if h.session_id == session_id => {
                feed.stream(h.lane, recv, Via::Direct);
            }
            Ok(Some((_, recv))) => stop(recv),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 一条读不出会话头的流（这里是读到一半被对方 reset 了）不能挡住之后的流：
    /// 会话建立时还没有数据报，挡住了就要等到握手超时
    #[tokio::test]
    async fn a_broken_lane_does_not_hold_up_the_next_one() {
        let (client, server) = crate::tests::quic_pair().await;
        let (router, _task) = Router::start(&server);
        let (mut inbox, _registration) = router.register(7);
        let header = SessionHeader::new(7, SessionLane::Control).encode();
        let mut broken = client.open_uni().await.unwrap();
        broken.write_all(&header[..4]).await.unwrap();
        let mut lane = client.open_uni().await.unwrap();
        lane.write_all(&header[..8]).await.unwrap();
        // 两条流都在等会话头的后半截；先断的那条先有结果
        tokio::time::sleep(Duration::from_millis(100)).await;
        broken.reset(0u32.into()).unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
        lane.write_all(&header[8..]).await.unwrap();
        let got = tokio::time::timeout(Duration::from_secs(2), inbox.control.recv()).await;
        assert!(
            matches!(
                got,
                Ok(Some(LaneStream {
                    via: Via::Relay,
                    ..
                }))
            ),
            "the lane was held up"
        );
    }

    #[tokio::test]
    async fn video_fec_direct_only_accepted_on_direct_via_and_router_tags_via() {
        let mut inbox = Inbox::new();
        let mut direct_pkt = Vec::from(datagram::header(42, datagram::VIDEO_FEC_DIRECT));
        direct_pkt.extend_from_slice(b"payload");
        let b = Bytes::from(direct_pkt);

        // Must be dropped on Via::Relay
        inbox.feed.datagram(b.clone(), Via::Relay);
        assert!(inbox.video_fec.try_recv().is_err());

        // Must be delivered on Via::Direct
        inbox.feed.datagram(b.clone(), Via::Direct);
        let (via, got) = inbox.video_fec.try_recv().expect("direct packet accepted");
        assert_eq!(via, Via::Direct);
        assert_eq!(got, b);

        // Router::start_via with Via::Direct tags incoming control stream as Via::Direct
        let (client, server) = crate::tests::quic_pair().await;
        let (router, _task) = Router::start_via(&server, Via::Direct);
        let (mut rinbox, _reg) = router.register(8);
        let header = SessionHeader::new(8, SessionLane::Control).encode();
        let mut lane = client.open_uni().await.unwrap();
        lane.write_all(&header).await.unwrap();
        let s = tokio::time::timeout(Duration::from_secs(2), rinbox.control.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(s.via, Via::Direct);
    }

    /// 对端发完一条短控制流（如 PairingRequired 拒绝帧）后立即关闭连接，
    /// Router::run 必须排空已在途的 header 读取任务并把这条流交给会话。
    #[tokio::test]
    async fn router_drains_inflight_header_when_connection_closes() {
        let (client, server) = crate::tests::quic_pair().await;
        let (router, _task) = Router::start_via(&server, Via::Direct);
        let (mut inbox, _reg) = router.register(99);
        let mut send = open_lane(&client, 99, SessionLane::Control).await.unwrap();
        send.write_all(b"pairing-required").await.unwrap();
        send.finish().unwrap();
        let _ = tokio::time::timeout(Duration::from_millis(500), send.stopped()).await;
        client.close(0u32.into(), b"rejected");

        let mut lane = tokio::time::timeout(Duration::from_secs(2), inbox.control.recv())
            .await
            .expect("control lane must be delivered before timeout")
            .expect("control lane must not be dropped");
        let payload = lane.recv.read_to_end(1024).await.unwrap();
        assert_eq!(payload, b"pairing-required");
    }
}
