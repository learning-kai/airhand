//! 控制端一个会话的链路：服务器批准之后，在控制通道上做完端到端握手、开好本端的通道、建好接收端。
//! [`super::ControllerService`] 用它，测试和调试工具也可以直接用（自己决定发什么、怎么处理收到的）。

use std::sync::Arc;

use airhand_proto::SessionLane;
use airhand_proto::handshake::PublicKey;
use anyhow::Result;
use quinn::{Connection, SendStream};

use super::receiver::HostReceiver;
use crate::input_fast::InputDatagramSender;
use crate::lanes::{Feed, LaneStreams, Registration, Router, Via, first_stream, open_lane};
use crate::merge::Merge;
use crate::paths::{DatagramSender, Paths};
use crate::secure::{FileKeys, Initiator, STEP_TIMEOUT, Sealer};
use tokio::sync::mpsc;

/// 握手做完了、本端的通道开好了的会话（见模块说明）
pub struct Established {
    pub session_id: u64,
    /// 被控端的公钥、安全码（见 `airhand_proto::handshake`）
    pub peer: PublicKey,
    pub safety: String,
    /// 本端的控制通道（写的一半）和它的加密端（已经发出了确认，计数接着往下数）
    pub control: (SendStream, Sealer),
    /// 本端的大块通道
    pub bulk: (SendStream, Sealer),
    /// 会话的两条路：现在只有中转，直连通了由直连任务接上（见 [`crate::direct`]）
    pub paths: Paths,
    /// 发控制数据报（Ping、画面确认）
    pub datagrams: DatagramSender,
    /// 零阻塞键鼠数据报发送端（`datagram::INPUT`，对端支持 `CAP_INPUT_DATAGRAM` 时启用）
    pub input_dgram: InputDatagramSender,
    /// 麦克风声音数据报的加密端，见 `airhand_proto::session` 的“麦克风”。
    pub mic: Sealer,
    /// 被控端发来的东西（被控端的探测在里面就弹回去了）
    pub receiver: HostReceiver,
    /// 直连上来的流、数据报交给这个会话
    pub feed: Feed,
    /// 剪贴板里的文件：每次取用的密钥，被控端开过来的文件流（见 [`crate::files`]）
    pub files: (FileKeys, LaneStreams),
    /// 在中转连接上的登记：丢掉之后不再收这个会话的东西
    pub registration: Registration,
}

/// 服务器批准了会话 `session_id`（发起时的握手是 `initiator`）：等被控端在控制通道上回答、做完握手、开好通道。
/// 失败时的错误是 [`crate::Problem`]（对方身份变了、要配对码……，见 [`Initiator::finish`]）或者网络错误
pub async fn establish(
    router: &Arc<Router>,
    conn: &Connection,
    session_id: u64,
    initiator: Initiator,
) -> Result<Established> {
    establish_inner(router, conn, session_id, initiator, false).await
}

/// 零中转局域网 / Tailscale 直连握手建立控制端会话通道（[`Paths::new_direct_only`]）
pub async fn establish_direct(
    router: &Arc<Router>,
    conn: &Connection,
    session_id: u64,
    initiator: Initiator,
) -> Result<Established> {
    establish_inner(router, conn, session_id, initiator, true).await
}

async fn establish_inner(
    router: &Arc<Router>,
    conn: &Connection,
    session_id: u64,
    initiator: Initiator,
    direct_only: bool,
) -> Result<Established> {
    let (mut inbox, registration) = router.register(session_id);
    let mut control_in = first_stream(&mut inbox.control, STEP_TIMEOUT).await?;
    let mut control = open_lane(conn, session_id, SessionLane::Control).await?;
    let done = initiator.finish(&mut control_in, &mut control).await?;
    let bulk = open_lane(conn, session_id, SessionLane::Bulk).await?;
    let mut secured = done.secured;
    let paths = if direct_only {
        Paths::new_direct_only(conn.clone())
    } else {
        Paths::new(conn.clone())
    };
    let datagrams = DatagramSender::new(session_id, paths.clone(), secured.datagrams.sealer);
    let input_dgram = InputDatagramSender::new(session_id, paths.clone(), secured.input.sealer);
    let mut control_merge = Merge::control(done.opener, inbox.control, direct_only);
    control_merge.add(
        control_in,
        if direct_only { Via::Direct } else { Via::Relay },
    )?;
    // 画面的每一路（见 airhand_proto::session 的"多屏"）：各自的帧流、FEC 分片队列和密钥
    let mut fec_txs = Vec::with_capacity(secured.video.len());
    let video = std::mem::take(&mut secured.video)
        .into_iter()
        .zip(inbox.video.drain(..))
        .enumerate()
        .map(|(stream, (keys, streams))| {
            let (fec_tx, fec_rx) = mpsc::channel(2048);
            fec_txs.push(fec_tx);
            Merge::new(SessionLane::Video(stream as u8), keys.opener, streams).with_fec(fec_rx)
        })
        .collect();
    let receiver = HostReceiver::new(
        control_merge,
        Merge::new(SessionLane::Bulk, secured.bulk.opener, inbox.bulk),
        video,
        (inbox.audio, secured.audio.opener),
        (inbox.video_fec, secured.video_fec.opener),
        fec_txs,
        (inbox.datagrams, secured.datagrams.opener),
        datagrams.clone(),
    );
    Ok(Established {
        session_id,
        peer: secured.peer,
        safety: secured.safety,
        control: (control, done.sealer),
        bulk: (bulk, secured.bulk.sealer),
        paths,
        datagrams,
        input_dgram,
        mic: secured.audio.sealer,
        receiver,
        feed: inbox.feed,
        files: (secured.files, inbox.files),
        registration,
    })
}
