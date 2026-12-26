//! 控制端服务：维护与服务器的连接（自动重连），管理多个并发会话。
//!
//! 与界面无关。三种界面（桌面版的 WebView、网页控制台的浏览器、Android）用同一套接口：
//!
//! * 界面 → 服务：[`ControllerService::connect`] 开始会话（[`ConnectOptions`]），之后都是 [`Command`]（JSON 形状三边一样）；
//! * 服务 → 界面：会话的画面、光标、声音是媒体包（[`airhand_proto::media`]，原样转交），
//!   其它是 [`SessionEvent`]（JSON），都交给 [`SessionUi`]。
//!
//! 界面的 JSON 全都是 camelCase：字段名、枚举值（`"h264"`、`"android"`、`"quickSettings"`）、
//! 带字段的枚举用一个字段标明是哪一种（命令 `cmd`、事件和输入 `type`、问题和提示 `kind`）。
//! 样例见 `crates/airhand-link/tests/protocol.json`，三种界面的测试都读它。
//!
//! 界面和本服务可以在同一台电脑上（桌面版、Android），也可以是经网络连过来的浏览器（网页版），
//! 区别见 [`Frontend`]。
//!
//! # 被控端掉线后的重连
//!
//! 会话断了由控制台决定是否重连（再调用一次 [`ControllerService::connect`]）。连上时得到的重连凭证
//!（[`SessionInfo::resume`]，见 `airhand_proto::signal` 模块说明）由控制台保管，重连时带上：
//! 这样的重连不会被服务器当成猜码而限速。被控端不在线时 `connect` 返回 [`Problem::HostOffline`]，
//! 被控端重新上线时服务器通知，本服务调用 [`HostOnline`]，控制台这时再连一次即可，等待期间不需要反复尝试。
//! 与服务器的连接断过之后服务器不再记得谁在等谁，控制台在重新连上服务器时再连一次（还不在线的话会重新登记）。
//!
//! 凭证作废了（被控端的用户断开过所有控制端，或者换了控制码）时 `connect` 返回 [`Problem::Kicked`]：
//! 自动重连就此停下；用户自己要连的（例如从"我的设备"打开）就不带凭证再连一次。
//!
//! # 端到端加密
//!
//! `connect` 发起会话时就带着握手的第一条消息（[`crate::secure::initiate`]，协议见 `airhand_proto::handshake`），
//! 服务器批准之后在控制通道上做完（[`establish`]），之后每条通道的每一帧都是密文。本机的身份（[`Identity`]）由平台保存，
//! 启动服务时给进来；被控端的公钥由界面保管（"我的设备"，和重连凭证一样，见 [`ConnectOptions::host_key`]）：
//!
//! * 第一次连（界面没有它的公钥）：记下对方的公钥（[`SessionInfo::host_key`]），界面保存下来；
//! * 之后只认它：对不上返回 [`Problem::HostKeyChanged`]，不自动重连，由用户决定要不要相信新的身份
//!   （不带公钥再连一次）；
//! * 被控端要求配对时返回 [`Problem::PairingRequired`]：界面请用户输入对方托盘里的配对码，带着它再连一次
//!   （[`ConnectOptions::pairing`]）。账号版仅在双方已配对且验证为同账号时免输码；
//! * [`SessionInfo::safety`] 是安全码：被控端显示的是同一个，第一次连接时两边的人可以对一下。
//!
//! # 通道和数据报
//!
//! 一条服务器连接上可能有好几个会话：连接的 [`Router`] 按会话 ID 把被控端的通道（单向流）和数据报
//! （声音、控制数据报）交给对应的会话（见 [`crate::lanes`]），会话的 [`HostReceiver`] 把它们解密、交出来。
//!
//! # 直连
//!
//! 会话开始之后被控端发来候选地址，控制端从连服务器的那个 endpoint 连过去（见 [`crate::direct`]）。
//! 连上了对界面没有什么不同，只是更快；画面从直连来的时候 [`SessionEvent::Stats`] 的 `direct` 是 true。
//!
//! # 麦克风
//!
//! 被控端用 [`SessionEvent::Mic`] 说明它能不能接麦克风。
//! 界面打开麦克风（[`Command::Mic`]）之后自己采集、编码，把打好的声音包交给 [`ControllerService::mic`]：
//! 这里带上之前几包的副本、加密，发成声音数据报（走画面来的那条路）。界面不知道有冗余、有几条路。
//!
//! # 防窥模式
//!
//! 被控端用 [`SessionEvent::Privacy`] 说明它能不能开、开着没有（见 `airhand_proto::session` 的"防窥模式"），
//! 界面用 [`Command::Privacy`] 打开、关闭。断线重连时界面在连接选项里带上它（[`ConnectOptions::privacy`]）：
//! 被控端一开始就保持着，本机屏幕不会在重连的间隙露出来。

mod cursor;
#[cfg(any(target_os = "ios", test))]
pub mod ios_lifecycle;
mod link;
mod queue;
mod receiver;
mod session;
mod stats;

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::direct;
use crate::direct_listen;
use crate::files::{Files, Provider, RemoteOffer};
use crate::lan_discovery::DiscoveredHost;
use crate::lanes::Router;
use crate::secure::{self, Identity, InitiatorParams};
use crate::tasks::OwnedTask;
use crate::wire::{read_msg, write_msg};
use airhand_proto::files::FileMsg;
use airhand_proto::framing;
use airhand_proto::handshake::SEAL_OVERHEAD;
use airhand_proto::media;
use airhand_proto::session::{
    ClientDisplayPref, ControllerMsg, InputEvent, MAX_CLIPBOARD_TEXT, QualitySettings, StreamView,
};
use airhand_proto::signal::{
    ClientMsg, DevicePresence, MAX_WATCHED_DEVICES, ResumeToken, ServerMsg, SessionGrant,
    WatchedDevice, connect_outcome,
};
use airhand_proto::{MAX_SIGNAL_MSG, Role};
use anyhow::{Result, anyhow};
use bytes::Bytes;
use quinn::{Connection, Endpoint};
use serde::{Deserialize, Serialize};
use tokio::runtime::Handle;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::{AbortHandle, JoinHandle};
use tokio::time::Instant as TokioInstant;
use tracing::{debug, info, warn};

use crate::net::{self, LinkConfig, Reconnect, Report};
use crate::{Problem, ServerState};
pub use link::{Established, establish, establish_direct};
pub use receiver::{FromHost, HostReceiver};
pub use session::{NoticeView, SessionEvent, SessionUi, UiClosed};
pub use stats::{PipelineTimingStats, StageMetric};

/// 桌面版检查本机剪贴板变化的间隔
pub const CLIPBOARD_POLL: Duration = Duration::from_millis(300);

/// 大块通道（剪贴板）最多排着这么多条：网络慢的时候再复制，丢掉的是这一次（之前排着的发完了就轮到下一次）
const BULK_QUEUE: usize = 4;
/// 麦克风的声音包最多排着这么多个没发出去（约 320 ms），再多就丢：本来就是数据报
const MIC_QUEUE: usize = 16;
/// 本机刚公告了文件时，输入最多扣住这么久等被控端放好（见 [`ControllerService::command`] 的输入）
const HOLD_INPUT: Duration = Duration::from_secs(1);

/// 发给被控端的文件消息（见 [`crate::files::Peer`]）：控制通道上的经命令队列，大块通道上的（公告、列表）经大块通道。
/// 会话结束时（[`Files::close`]）放开它们
struct ControllerPeer(Mutex<Option<(queue::Sender, mpsc::Sender<Bytes>)>>);

impl crate::files::Peer for ControllerPeer {
    fn send(&self, msg: FileMsg) -> bool {
        let Some((tx, bulk)) = self.0.lock().unwrap().clone() else {
            return false;
        };
        let msg = ControllerMsg::Files(Some(msg));
        match msg.lane() {
            airhand_proto::SessionLane::Bulk => {
                let b = framing::encode_with_spare(&msg, SEAL_OVERHEAD);
                b.len() <= airhand_proto::MAX_BULK_MSG && bulk.try_send(Bytes::from(b)).is_ok()
            }
            _ => tx.send(msg).is_ok(),
        }
    }

    fn close(&self) {
        self.0.lock().unwrap().take();
    }
}

/// 本机剪贴板里有了什么（[`ClipboardSync::poll`]）
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Clip {
    Text(String),
    /// 复制了文件（用户选中的那几个路径，见 [`crate::files`]）
    Files(Vec<std::path::PathBuf>),
}

/// 本机剪贴板的双向同步（桌面版；实现见客户端的 `clipboard.rs`）。
pub trait ClipboardSync: Send + 'static {
    /// 每隔 [`CLIPBOARD_POLL`] 调用一次，只取已完成的读取结果；不得执行或等待系统剪贴板 IO。
    fn poll(&mut self) -> Option<Clip>;
    /// 写入被控端复制的文本
    fn apply(&self, text: String);
    /// 被控端复制了文件：放进本机剪贴板，本机有程序粘贴时才去取（见 [`crate::files`]）。放好了（放不了也要）调用
    /// [`RemoteOffer::ready`]。默认：这个平台放不了
    fn apply_files(&self, offer: RemoteOffer) {
        offer.ready();
    }
}

/// 控制台在哪里。
pub enum Frontend {
    /// 桌面控制台：本服务同步这台电脑的剪贴板
    Desktop {
        clipboard: Box<dyn ClipboardSync>,
        /// 是否同步剪贴板（之后可用 [`Command::ClipboardSync`] 切换）
        sync: bool,
    },
    /// 剪贴板由界面自己同步（网页控制台的浏览器、Android）：被控端复制的文本作为
    /// [`SessionEvent::Clipboard`] 交给界面，界面复制的文本用 [`Command::Clipboard`] 发给被控端。
    ///
    /// 不管哪种界面，画面都由界面在最后一段（IPC / 网络）之后确认（[`Command::Ack`]），
    /// 被控端的在途帧控制因此把这一段也算进去，这段慢的时候画面不会在中间越积越多。
    Browser,
}

/// 服务器通知：控制码为 `code` 的被控端重新上线了，在等它的会话（[`Problem::HostOffline`]）现在重连
pub type HostOnline = Arc<dyn Fn(u32) + Send + Sync>;

struct DeviceWatch {
    generation: u32,
    devices: Vec<WatchedDevice>,
    notify: Arc<dyn Fn(&DevicePresence) + Send + Sync>,
}

fn default_true() -> bool {
    true
}

/// 界面对一个会话的操作。JSON：`{"cmd": "input", "sid": 1, "events": [{"type": "releaseAll"}]}`，三种界面一样
/// （桌面版和网页版经 WebSocket，见 [`crate::console`]；Android 经 JNI）。
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "cmd", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Command {
    /// 输入事件（同一批里相邻的鼠标移动会合并）
    Input {
        sid: u32,
        events: Vec<InputEvent>,
    },
    Settings {
        sid: u32,
        settings: QualitySettings,
    },
    /// 请被控端马上给第 `stream` 路画面编一个关键帧（解码器出错、刚切回这个会话）
    Keyframe {
        sid: u32,
        #[serde(default)]
        stream: u8,
    },
    /// 只看被控端的第 `index` 个显示器（这一路画面的大小只看画质设置）
    Display {
        sid: u32,
        index: u8,
    },
    /// 看被控端的哪几个显示器：第 `i` 项是第 `i` 路画面，带着它按显示的大小要的短边上限
    /// （见 `airhand_proto::session` 的"多屏"）
    View {
        sid: u32,
        streams: Vec<StreamView>,
    },
    /// 开启 / 关闭被控端的声音
    Audio {
        sid: u32,
        enabled: bool,
    },
    /// 打开 / 关闭本机的麦克风（见模块说明的"麦克风"）：打开之后界面把声音包交给 [`ControllerService::mic`]。
    /// 被控端不支持时什么也不做
    Mic {
        sid: u32,
        enabled: bool,
    },
    /// 打开 / 关闭被控端的防窥模式（见模块说明的"防窥模式"）。被控端不支持时什么也不做
    Privacy {
        sid: u32,
        on: bool,
    },
    /// 运行中重协商客户端显示参数（旋转/分屏，不销毁 Surface）
    DisplayPref {
        sid: u32,
        display: ClientDisplayPref,
    },
    /// 向被控端发送锁屏解锁凭据（仅通过端到端加密控制流传输）
    Unlock {
        sid: u32,
        secret: airhand_proto::session::UnlockSecret,
        #[serde(default = "default_true")]
        submit: bool,
        #[serde(default)]
        method: airhand_proto::session::UnlockMethod,
    },
    /// 把界面复制的文本发给被控端（网页版、Android：剪贴板由界面自己读）。走大块通道，网络慢、
    /// 前面还排着好几次没发完时丢掉这一次
    Clipboard {
        sid: u32,
        text: String,
    },
    /// 打开 / 关闭剪贴板同步（桌面版：由本服务同步这台电脑的剪贴板）
    ClipboardSync {
        sid: u32,
        enabled: bool,
    },
    /// 界面这边的剪贴板换成了文字以外的东西、清空了（网页版、Android：界面自己读剪贴板）：之前公告的文件不再是最新的
    /// （公告文件见 [`ControllerService::offer_files`]）
    ClipboardCleared {
        sid: u32,
    },
    /// 界面收到了第 `stream` 路画面的第 `seq` 帧（累积确认），见 [`SessionUi::packet`]
    Ack {
        sid: u32,
        seq: u32,
        #[serde(default)]
        stream: u8,
    },
    /// 断开会话（先松开所有按着的键）
    Disconnect {
        sid: u32,
    },
    /// 请被控端在桌面弹出双向 ScanDrop 浮窗
    OpenScanDrop {
        sid: u32,
    },
    /// 静音 / 取消静音被控端本机扬声器（仅控制端播放声音）
    MuteHostAudio {
        sid: u32,
        muted: bool,
    },
    /// 下发剪贴板同步策略给被控端（源头拦截普通剪贴板文本/文件推送）
    ClipboardPolicy {
        sid: u32,
        text: bool,
        files: bool,
    },
    /// 开启 / 调整 / 关闭被控端的扩展虚拟显示器（无线副屏，`spec = null` 关闭）
    Extend {
        sid: u32,
        #[serde(default)]
        spec: Option<airhand_proto::session::VirtualDisplaySpec>,
    },
    /// 向被控端发送远程电源控制操作（锁屏 / 睡眠 / 重启 / 关机）
    Power {
        sid: u32,
        action: airhand_proto::session::PowerAction,
    },
    /// 远端文件系统浏览/读写请求（走大块通道）
    Fs {
        sid: u32,
        req_id: u32,
        req: airhand_proto::remote::FsReq,
    },
    /// 远端交互式终端操作（打开 / 输入 / 缩放 / 关闭）
    Term {
        sid: u32,
        ctrl: airhand_proto::remote::TermCtrl,
    },
    /// 当前会话处于中转时，主动通知被控端跳过退避立即发起新一轮 P2P 直连探测与升级
    RetryDirect {
        sid: u32,
    },
    /// 本机网卡变化。先在原连接上确认对端是否可达，允许 QUIC 自行迁移。
    NetworkChanged {
        sid: u32,
    },
}

impl Command {
    /// 这个命令针对的会话
    pub fn sid(&self) -> u32 {
        match self {
            Command::Input { sid, .. }
            | Command::Settings { sid, .. }
            | Command::Keyframe { sid, .. }
            | Command::Display { sid, .. }
            | Command::View { sid, .. }
            | Command::Audio { sid, .. }
            | Command::Mic { sid, .. }
            | Command::Privacy { sid, .. }
            | Command::DisplayPref { sid, .. }
            | Command::Unlock { sid, .. }
            | Command::Clipboard { sid, .. }
            | Command::ClipboardSync { sid, .. }
            | Command::ClipboardCleared { sid }
            | Command::Ack { sid, .. }
            | Command::Disconnect { sid }
            | Command::OpenScanDrop { sid }
            | Command::MuteHostAudio { sid, .. }
            | Command::ClipboardPolicy { sid, .. }
            | Command::Extend { sid, .. }
            | Command::Power { sid, .. }
            | Command::Fs { sid, .. }
            | Command::Term { sid, .. }
            | Command::NetworkChanged { sid }
            | Command::RetryDirect { sid } => *sid,
        }
    }
}

type Pending = Arc<Mutex<HashMap<u32, oneshot::Sender<Result<SessionGrant, Problem>>>>>;

/// 怎样连这台被控端（除了控制码），开始时的画质和声音。界面保管这些，下次连时带上。
///
/// JSON 是 camelCase，三种界面一样：`connect` 命令是它的字段加上 `code`（和各自的通道需要的，例如网页版的 `ch`）
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectOptions {
    /// 重连凭证：之前连上这个控制码时得到的（[`SessionInfo::resume`]），第一次连接时为 `None`
    #[serde(default)]
    pub resume: Option<ResumeToken>,
    /// 之前记下的被控端公钥（[`SessionInfo::host_key`]，64 位十六进制）：只认它（见模块说明的"端到端加密"）
    #[serde(default)]
    pub host_key: Option<String>,
    /// 配对码（被控端要求配对时用户输入的，6 位数字）
    #[serde(default)]
    pub pairing: Option<String>,
    /// 开始时的画质：在端到端握手里交给被控端，它一开始就按这个建编码器
    #[serde(default)]
    pub settings: QualitySettings,
    /// 开始时要不要声音（同上）
    #[serde(default)]
    pub audio: bool,
    /// 开始时看哪几个显示器（同上，见 [`Command::View`]）；空的是只看主显示器
    #[serde(default)]
    pub view: Vec<StreamView>,
    /// 开始时要不要防窥模式（见模块说明的"防窥模式"）：重连时带上界面现在的开关
    #[serde(default)]
    pub privacy: bool,
    /// 首帧前预协商的客户端显示参数（像素/DPI/刷新率）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display: Option<ClientDisplayPref>,
    /// 开始时是否静音被控端本机扬声器（仅控制端播放声音）
    #[serde(default)]
    pub mute_host_audio: bool,
    /// 开始时要不要扩展虚拟显示器（无线副屏）：重连时带上当前规格
    #[serde(default)]
    pub extend: Option<airhand_proto::session::VirtualDisplaySpec>,
    /// 仅文件快传静默通道（不采集/编码画面声音、不唤醒显示器、不触发防窥或断开锁屏）
    #[serde(default)]
    pub transfer_only: bool,
}

#[derive(Clone)]
struct Live {
    account_devices: bool,
    direct_lookup: bool,
    direct_auth: bool,
    lookups: Arc<Mutex<HashMap<u32, mpsc::Sender<ServerMsg>>>>,
    conn: Connection,
    /// 连服务器的 endpoint：直连也从它发起（同一个 socket，见 [`crate::direct`]）
    endpoint: Endpoint,
    /// 同 socket 打洞与双栈 STUN 探测句柄
    punch: direct::Punch,
    /// 被控端的通道、数据报按会话交给会话
    router: Arc<Router>,
    tx: mpsc::Sender<ClientMsg>,
    pending: Pending,
    /// 一次粘贴经中转最多传多少（服务器在版本握手里说的，见 `airhand_proto::files`）
    file_limit: Option<u64>,
    /// 本机当前用于信令/传输的网卡名称
    nic: Option<String>,
    /// 检测到的全局代理 TUN 信息
    tun_proxy: Option<crate::nic::TunProxyInfo>,
    /// 预先生成的直连自签名证书（连上服务器即备妥，避免发起会话时临时生成延迟）
    direct_cert: Option<Arc<direct::tls::Cert>>,
    /// Global Relay Fabric 实时探活与 Make-Before-Break 热迁移调度器
    fabric: Arc<crate::relay_pool::FabricClient>,
}

struct SessionHandle {
    host_key: [u8; 32],
    direct_only: bool,
    power_available: Arc<AtomicBool>,
    tx: queue::Sender,
    /// 大块通道（剪贴板）：编码好的消息
    bulk: mpsc::Sender<Bytes>,
    /// 零阻塞键鼠数据报通道（对端支持 `CAP_INPUT_DATAGRAM` 时自动启用）
    input_dgram: crate::input_fast::InputDatagramSender,
    task: AbortHandle,
    /// 桌面版：是否同步剪贴板
    clipboard: Option<Arc<AtomicBool>>,
    /// 每一路画面的帧什么时候到的：确认时带上（见 [`session::Arrivals`]）
    arrivals: Arc<Mutex<Vec<session::Arrivals>>>,
    /// 画面确认（控制数据报）
    feedback: Arc<session::Feedback>,
    mic: Mic,
    files: Files,
    /// 本机刚公告了文件、对方还没放好时扣住的输入（见 [`ControllerService::command`] 的输入）
    held: Arc<Mutex<Option<VecDeque<ControllerMsg>>>>,
    /// 被控端剪贴板里最新的文件（网页版、Android 从这里取，见 [`ControllerService::remote_files`]）
    remote: Arc<Mutex<Option<RemoteOffer>>>,
}

/// 一个会话的麦克风
struct Mic {
    tx: mpsc::Sender<Bytes>,
    /// 界面打开了麦克风（[`Command::Mic`]）：关着的时候交过来的包不发
    on: AtomicBool,
}

struct Inner {
    cfg: Arc<LinkConfig>,
    /// 本机的身份（端到端握手里的静态密钥）：被控端据此认出配对过的控制端
    identity: Identity,
    rt: Handle,
    live: Mutex<Option<Live>>,
    network_changed: tokio::sync::Notify,
    sessions: Mutex<HashMap<u32, SessionHandle>>,
    // Last authenticated local routes, for unicast discovery on networks
    // where broadcast delivery is unreliable. Never used as proof of identity.
    recent_direct: Mutex<VecDeque<([u8; 32], std::net::IpAddr)>>,
    next_req: AtomicU32,
    next_sid: AtomicU32,
    host_online: HostOnline,
    /// 与具体的信令连接无关。替换订阅不等待网络；掉线期间只保留最后一份。
    devices: watch::Sender<Option<DeviceWatch>>,
}

pub struct ControllerService {
    inner: Arc<Inner>,
    task: JoinHandle<()>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionInfo {
    pub sid: u32,
    pub code: String,
    pub host_name: String,
    pub host_os: String,
    /// 重连凭证：这个会话断了之后重连时交给 [`ControllerService::connect`]
    pub resume: ResumeToken,
    /// 被控端的公钥（64 位十六进制）：界面保存下来，之后连它时带上（[`ConnectOptions::host_key`]）
    pub host_key: String,
    /// 安全码（见模块说明的"端到端加密"）
    pub safety: String,
}

const CONNECT_BUDGET: Duration = Duration::from_secs(12);
const DIRECT_DISCOVERY_BUDGET: Duration = Duration::from_millis(1500);
const DIRECT_DISCOVERY_REPLY_WINDOW: Duration = Duration::from_millis(350);
const LAN_DIAL_BUDGET: Duration = Duration::from_millis(2400);
const P2P_DIAL_BUDGET: Duration = Duration::from_millis(3800);
const RELAY_RESERVE: Duration = Duration::from_secs(2);

fn is_direct_transport_failure(error: &anyhow::Error) -> bool {
    if error.chain().any(|cause| {
        cause.is::<std::io::Error>()
            || cause.is::<quinn::ConnectionError>()
            || cause.is::<quinn::ConnectError>()
    }) {
        return true;
    }
    let message = format!("{error:#}").to_ascii_lowercase();
    message.contains("direct handshake closed by peer")
}

fn intro_for_options(
    name: &str,
    os: &str,
    opts: &ConnectOptions,
) -> airhand_proto::handshake::ControllerIntro {
    let mut intro = if opts.transfer_only {
        secure::controller_intro_full(
            name,
            os,
            QualitySettings::default(),
            false,
            Vec::new(),
            false,
            None,
            false,
            None,
        )
    } else {
        secure::controller_intro_full(
            name,
            os,
            opts.settings,
            opts.audio,
            opts.view.clone(),
            opts.privacy,
            opts.display,
            opts.mute_host_audio,
            opts.extend,
        )
    };
    if opts.transfer_only {
        intro.caps |= airhand_proto::session::CAP_TRANSFER_ONLY;
    }
    intro
}

impl ControllerService {
    /// 在 `rt` 上启动服务：连接服务器并在掉线后自动重连，连接状态的变化通过 `report` 通知，
    /// 在等的被控端上线了通过 `host_online` 通知。`identity` 是本机的身份（平台保存，见模块说明的"端到端加密"）。
    /// 服务被 drop 时断开所有会话和连接。
    pub fn start(
        cfg: Arc<LinkConfig>,
        rt: Handle,
        report: Report,
        host_online: HostOnline,
        identity: Identity,
    ) -> Self {
        let inner = Arc::new(Inner {
            cfg,
            identity,
            rt: rt.clone(),
            live: Mutex::default(),
            network_changed: tokio::sync::Notify::new(),
            sessions: Mutex::default(),
            recent_direct: Mutex::default(),
            next_req: AtomicU32::new(0),
            next_sid: AtomicU32::new(0),
            host_online,
            devices: watch::Sender::new(None),
        });
        let task = rt.spawn(run(inner.clone(), report));
        Self { inner, task }
    }

    /// 替换本服务器上订阅的设备。与等待重连的会话无关；空列表取消订阅。
    /// 界面在服务器断开时清除快照，重连后的快照仍带着当前的 `generation`。
    pub fn watch_devices(
        &self,
        generation: u32,
        devices: Vec<WatchedDevice>,
        notify: impl Fn(&DevicePresence) + Send + Sync + 'static,
    ) -> Result<(), Problem> {
        if devices.len() > MAX_WATCHED_DEVICES {
            return Err(Problem::failed("too many watched devices"));
        }
        self.inner.devices.send_replace(Some(DeviceWatch {
            generation,
            devices,
            notify: Arc::new(notify),
        }));
        Ok(())
    }

    /// 连接控制码为 `code` 的被控端（用户输入的样子，允许空格 / 短横线）。
    /// `opts`：重连凭证、记下的被控端公钥、配对码、开始时的画质和声音（见 [`ConnectOptions`]）
    pub async fn connect(
        &self,
        code: &str,
        opts: ConnectOptions,
        ui: Arc<dyn SessionUi>,
        frontend: Frontend,
    ) -> Result<SessionInfo, Problem> {
        let attempt = crate::account_pairing::PairingAttempt::prepare(
            opts.host_key.as_deref(),
            opts.pairing.as_deref(),
        )
        .await;
        let mut frontend = Some(frontend);
        match self
            .connect_once(code, opts.clone(), ui.clone(), &mut frontend)
            .await
        {
            Err(Problem::PairingRequired) if frontend.is_some() => {
                if let Some(attempt) = attempt
                    && attempt.retry().await
                {
                    self.connect_once(code, opts, ui, &mut frontend).await
                } else {
                    Err(Problem::PairingRequired)
                }
            }
            other => other,
        }
    }

    async fn connect_once(
        &self,
        code: &str,
        mut opts: ConnectOptions,
        ui: Arc<dyn SessionUi>,
        frontend: &mut Option<Frontend>,
    ) -> Result<SessionInfo, Problem> {
        let deadline = TokioInstant::now() + CONNECT_BUDGET;
        let handshake_deadline = if opts
            .pairing
            .as_deref()
            .is_some_and(|p| !p.trim().is_empty())
        {
            deadline + secure::APPROVAL_TIMEOUT
        } else {
            deadline
        };
        // Leave time for an authorized relay even when multiple interfaces are unreachable.
        let direct_deadline = deadline - RELAY_RESERVE;
        let parsed_code = airhand_proto::parse_code(code).ok_or(Problem::InvalidCode)?;
        if opts.resume == Some([0; 16]) {
            opts.resume = None;
        }
        let saved_host_key = opts
            .host_key
            .as_deref()
            .filter(|key| !key.trim().is_empty())
            .and_then(secure::unhex32);
        let broker_online = self.inner.live.lock().unwrap().is_some();

        // Only use standalone zero-relay LAN direct discovery when the broker is unavailable.
        // When a relay broker is connected, prefer the original dual-leg relay-first connect path:
        // instant first frame (~200-400ms) + full background P2P punching + seamless hot upgrade
        // + zero-disconnect fallback to relay on P2P drops.
        if !broker_online
            && let Some(saved_host_key) =
                saved_host_key.filter(|key| key != self.inner.identity.public())
        {
            let discovery_deadline = (TokioInstant::now() + DIRECT_DISCOVERY_BUDGET).min(deadline);
            let hint = self
                .inner
                .recent_direct
                .lock()
                .unwrap()
                .iter()
                .find(|(key, _)| *key == saved_host_key)
                .map(|(_, ip)| *ip);
            if let Ok(hosts) = tokio::time::timeout_at(
                discovery_deadline,
                crate::lan_discovery::discover_known_host(
                    DIRECT_DISCOVERY_REPLY_WINDOW,
                    &secure::hex(&saved_host_key),
                    hint,
                ),
            )
            .await
            {
                let connected = self
                    .dial_discovered_known_host(hosts, saved_host_key, &opts, direct_deadline)
                    .await?;
                if let Some((dialed, mut initiator)) = connected {
                    initiator.pin_rendezvous_host(saved_host_key);
                    let link = match tokio::time::timeout_at(
                        handshake_deadline,
                        establish_direct(
                            &dialed.router,
                            &dialed.conn,
                            dialed.session_id,
                            initiator,
                        ),
                    )
                    .await
                    {
                        Ok(Ok(link)) => link,
                        Ok(Err(error)) => {
                            return Err(Problem::from_error(error, Problem::failed));
                        }
                        Err(_) => return Err(Problem::ServerTimeout),
                    };

                    let code = airhand_proto::format_code(parsed_code);
                    let resume = opts.resume.unwrap_or([0; 16]);
                    return Ok(self.finish_direct_session(
                        dialed,
                        link,
                        code,
                        resume,
                        ui,
                        frontend.take().expect("frontend available"),
                    ));
                }
            }
        }

        let resolved_code = if opts
            .pairing
            .as_deref()
            .is_none_or(|pin| pin.trim().is_empty())
        {
            if let Some(key) = saved_host_key {
                self.account_device_code(key).await
            } else {
                None
            }
        } else {
            None
        };
        if resolved_code
            .as_deref()
            .is_some_and(|resolved| resolved != code)
        {
            opts.resume = None;
        }
        let code = resolved_code.as_deref().unwrap_or(code);
        let parsed_code = airhand_proto::parse_code(code).ok_or(Problem::InvalidCode)?;

        // Fast dual-leg path (original AirHand algorithm): connect via relay immediately,
        // launching full background STUN/NAT4/Disco/DPI-masked P2P punching with seamless failover.
        // Fall back to pre-session DirectRendezvous only if the account is strictly P2P-only
        // (`Problem::DirectRequired`).
        if broker_online {
            match tokio::time::timeout_at(
                handshake_deadline,
                self.connect_via_relay(code, opts.clone(), ui.clone(), frontend, None),
            )
            .await
            {
                Ok(Err(Problem::DirectRequired)) => {}
                Ok(result) => return result,
                Err(_) => return Err(Problem::ServerTimeout),
            }
        }

        let mut rendezvous_host = None;
        let lookup_live = self
            .inner
            .live
            .lock()
            .unwrap()
            .clone()
            .filter(|live| live.direct_lookup);
        if let Some(live) = lookup_live {
            let pairing = opts
                .pairing
                .as_deref()
                .filter(|s| !s.is_empty())
                .map(|s| airhand_proto::parse_pairing(s).ok_or(Problem::PairingFailed))
                .transpose()?;
            let intro = intro_for_options(&self.inner.cfg.name, &self.inner.cfg.os, &opts);
            if opts.host_key.as_deref().is_some_and(|s| !s.is_empty()) && saved_host_key.is_none() {
                return Err(Problem::HostKeyChanged);
            }
            let (initiator, init) = secure::initiate(InitiatorParams {
                code: parsed_code,
                me: &self.inner.identity,
                host_key: saved_host_key,
                pairing: pairing.as_deref(),
                intro: &intro,
            })
            .map_err(Problem::failed)?;
            let req_id = self.inner.next_req.fetch_add(1, Ordering::Relaxed);
            let (reply, replies) = mpsc::channel(12);
            {
                let mut lookups = live.lookups.lock().unwrap();
                if lookups.len() >= 8 {
                    return Err(Problem::failed("too many pending direct connections"));
                }
                lookups.insert(req_id, reply);
            }
            struct LookupGuard(Live, u32);
            impl Drop for LookupGuard {
                fn drop(&mut self) {
                    self.0.lookups.lock().unwrap().remove(&self.1);
                    let _ = self
                        .0
                        .tx
                        .try_send(ClientMsg::DirectRendezvousCancel { req_id: self.1 });
                }
            }
            let _lookup_guard = LookupGuard(live.clone(), req_id);
            let start = ClientMsg::DirectRendezvousStart {
                account_token: if live.direct_auth {
                    self.inner.cfg.account_token()
                } else {
                    None
                },
                req_id,
                code: parsed_code,
                resume: opts.resume,
                init,
            };
            live.tx.try_send(start).map_err(|_| server_gone())?;
            let relay = live.conn.remote_address();
            let relay_masked = live.punch.relay_is_masked();
            let mut connector = None;
            let candidates = async {
                connector = direct_listen::DirectConnector::new(relay, relay_masked)
                    .await
                    .ok();
                match &connector {
                    Some(connector) => connector.candidates(relay).await,
                    None => Vec::new(),
                }
            };
            let lookup =
                crate::rendezvous::lookup(req_id, live.tx.clone(), replies, initiator, candidates);
            let lookup_deadline =
                (TokioInstant::now() + Duration::from_secs(6)).min(direct_deadline);
            match tokio::time::timeout_at(lookup_deadline, lookup).await {
                Ok(Ok((key, addrs))) => {
                    // A separate session handshake follows address negotiation.
                    // Reuse the entered PIN only inside this call and pin the
                    // authenticated host even if we fall back to the relay.
                    rendezvous_host = Some((key, req_id));
                    opts.host_key = Some(secure::hex(&key));
                    let until = (TokioInstant::now() + P2P_DIAL_BUDGET).min(direct_deadline);
                    let addrs = addrs
                        .into_iter()
                        .map(direct::canonical)
                        .filter(|addr| crate::rendezvous::valid_candidate(*addr))
                        .collect();
                    if let Some((dialed, mut noise)) = self
                        .try_direct_candidates(addrs, &opts, connector.as_ref(), until)
                        .await?
                    {
                        noise.pin_rendezvous_host(key);
                        let link = tokio::time::timeout_at(
                            handshake_deadline,
                            establish_direct(
                                &dialed.router,
                                &dialed.conn,
                                dialed.session_id,
                                noise,
                            ),
                        )
                        .await
                        .map_err(|_| Problem::ServerTimeout)?
                        .map_err(|e| Problem::from_error(e, Problem::failed))?;
                        return Ok(self.finish_direct_session(
                            dialed,
                            link,
                            airhand_proto::format_code(parsed_code),
                            opts.resume.unwrap_or([0; 16]),
                            ui,
                            frontend.take().expect("frontend available"),
                        ));
                    }
                }
                Ok(Err(e)) if e.downcast_ref::<Problem>().is_some() => {
                    return Err(Problem::from_error(e, Problem::failed));
                }
                _ => {}
            }
        }
        match tokio::time::timeout_at(
            handshake_deadline,
            self.connect_via_relay(code, opts, ui, frontend, rendezvous_host),
        )
        .await
        {
            Ok(result) => result,
            Err(_) => Err(Problem::ServerTimeout),
        }
    }

    async fn account_device_code(&self, key: [u8; 32]) -> Option<String> {
        let live = self
            .inner
            .live
            .lock()
            .unwrap()
            .clone()
            .filter(|live| live.account_devices)?;
        let token = self.inner.cfg.account_token()?;
        let req_id = self.inner.next_req.fetch_add(1, Ordering::Relaxed);
        let (tx, mut rx) = mpsc::channel(1);
        {
            let mut pending = live.lookups.lock().unwrap();
            if pending.len() >= 8 {
                return None;
            }
            pending.insert(req_id, tx);
        }
        struct PendingLookup(Live, u32);
        impl Drop for PendingLookup {
            fn drop(&mut self) {
                self.0.lookups.lock().unwrap().remove(&self.1);
            }
        }
        let _pending = PendingLookup(live.clone(), req_id);
        live.tx
            .try_send(ClientMsg::AccountDevice { req_id, token, key })
            .ok()?;
        match tokio::time::timeout(Duration::from_secs(2), rx.recv()).await {
            Ok(Some(ServerMsg::AccountDevice {
                code: Some(code), ..
            })) => Some(airhand_proto::format_code(code)),
            _ => None,
        }
    }

    async fn dial_discovered_known_host(
        &self,
        hosts: Vec<DiscoveredHost>,
        saved_host_key: [u8; 32],
        opts: &ConnectOptions,
        deadline: TokioInstant,
    ) -> Result<Option<(direct_listen::DirectDialed, secure::Initiator)>, Problem> {
        let expected_key = secure::hex(&saved_host_key);
        let addrs = hosts
            .into_iter()
            .filter(|host| host.host_key.eq_ignore_ascii_case(&expected_key))
            .flat_map(|host| host.addrs)
            .filter_map(|addr| addr.parse().ok())
            .collect();
        let until = (TokioInstant::now() + LAN_DIAL_BUDGET).min(deadline);
        self.try_direct_candidates(addrs, opts, None, until).await
    }

    async fn try_direct_candidates(
        &self,
        addrs: Vec<std::net::SocketAddr>,
        opts: &ConnectOptions,
        connector: Option<&direct_listen::DirectConnector>,
        deadline: TokioInstant,
    ) -> Result<Option<(direct_listen::DirectDialed, secure::Initiator)>, Problem> {
        if addrs.is_empty() || TokioInstant::now() >= deadline {
            return Ok(None);
        }
        let (initiator, init) = self.direct_request(opts)?;
        // Use the full rendezvous budget on slow Wi-Fi, while preserving
        // the outer deadline reserved for assisted negotiation.
        let remaining = deadline.saturating_duration_since(TokioInstant::now());
        let dial = direct_listen::dial_candidates(addrs, init, connector, remaining);
        match tokio::time::timeout_at(deadline, dial).await {
            Err(_) => Ok(None),
            Ok(Err(error)) if is_direct_transport_failure(&error) => Ok(None),
            Ok(Err(error)) => Err(Problem::from_error(error, Problem::failed)),
            Ok(Ok(dialed)) => Ok(Some((dialed, initiator))),
        }
    }

    async fn connect_via_relay(
        &self,
        code: &str,
        opts: ConnectOptions,
        ui: Arc<dyn SessionUi>,
        frontend: &mut Option<Frontend>,
        rendezvous_host: Option<([u8; 32], u32)>,
    ) -> Result<SessionInfo, Problem> {
        let code = airhand_proto::parse_code(code).ok_or(Problem::InvalidCode)?;
        let pairing = match opts.pairing.as_deref().map(str::trim) {
            None | Some("") => None,
            Some(p) => Some(airhand_proto::parse_pairing(p).ok_or(Problem::PairingFailed)?),
        };
        let host_key = match opts.host_key.as_deref() {
            None | Some("") => None,
            Some(k) => {
                Some(secure::unhex32(k).ok_or_else(|| Problem::failed("invalid saved host key"))?)
            }
        };
        // 端到端握手的第一条消息随请求一起发给服务器，它转给被控端（见模块说明的"端到端加密"）。
        // 开始时的画质和声音在介绍里：被控端一开始就按它建编码器，不用先按默认设置建一个再重建
        let intro = intro_for_options(&self.inner.cfg.name, &self.inner.cfg.os, &opts);
        let (mut initiator, init) = secure::initiate(InitiatorParams {
            code,
            me: &self.inner.identity,
            host_key,
            pairing: pairing.as_deref(),
            intro: &intro,
        })
        .map_err(Problem::failed)?;
        if let Some((key, _)) = rendezvous_host {
            initiator.pin_rendezvous_host(key);
        }
        let resume = opts.resume;
        let live = self
            .inner
            .live
            .lock()
            .unwrap()
            .clone()
            .ok_or(Problem::NotConnected)?;
        direct::spawn_prefetch(
            live.punch.clone(),
            live.endpoint.clone(),
            live.conn.remote_address(),
        );
        let req_id = self.inner.next_req.fetch_add(1, Ordering::Relaxed);
        let (otx, orx) = oneshot::channel();
        {
            let mut pending = live.pending.lock().unwrap();
            if pending.len() >= 64 {
                return Err(Problem::failed("too many pending connections"));
            }
            pending.insert(req_id, otx);
        }
        // Also remove cancelled requests, not just requests that time out.
        struct RequestGuard(Pending, u32);
        impl Drop for RequestGuard {
            fn drop(&mut self) {
                self.0.lock().unwrap().remove(&self.1);
            }
        }
        let _request = RequestGuard(live.pending.clone(), req_id);
        live.tx
            .try_send(ClientMsg::Connect {
                assist_lookup: rendezvous_host.map(|(_, id)| id),
                relay_token: self.inner.cfg.account_token(),
                req_id,
                code,
                resume,
                init,
            })
            .map_err(|_| server_gone())?;
        let grant = match tokio::time::timeout(Duration::from_secs(10), orx).await {
            Ok(Ok(Ok(g))) => g,
            Ok(Ok(Err(e))) => return Err(e),
            Ok(Err(_)) => return Err(server_gone()),
            Err(_) => {
                live.pending.lock().unwrap().remove(&req_id);
                return Err(Problem::ServerTimeout);
            }
        };

        // 在控制通道上做完握手：确认对方的身份、让对方确认本机
        let link = establish(&live.router, &live.conn, grant.session_id, initiator)
            .await
            .map_err(|e| Problem::from_error(e, Problem::failed))?;
        let (peer, safety) = (link.peer, link.safety.clone());
        let arrivals = Arc::new(Mutex::new(session::arrivals()));

        let sid = self.inner.next_sid.fetch_add(1, Ordering::Relaxed) + 1;
        let (tx, rx) = queue::channel();
        let (bulk_tx, bulk_rx) = mpsc::channel(BULK_QUEUE);
        let (mic_tx, mic_rx) = mpsc::channel(MIC_QUEUE);
        let mic = Mic {
            tx: mic_tx,
            on: AtomicBool::new(false),
        };
        let (file_keys, file_streams) = link.files;
        let (files, files_task) = Files::start(
            grant.session_id,
            link.paths.clone(),
            file_keys,
            live.file_limit,
            ControllerPeer(Mutex::new(Some((tx.clone(), bulk_tx.clone())))),
            file_streams,
        );
        let remote: Arc<Mutex<Option<RemoteOffer>>> = Arc::default();
        // Ping、画面确认：控制数据报，中转上发、直连通着时直连上也发
        let feedback = Arc::new(session::Feedback::new(link.datagrams));
        // 直连：等被控端发来候选地址
        let (offers_tx, offers) = mpsc::channel(4);
        let answer = tx.clone();
        let diag_ui = ui.clone();
        let recent_inner = self.inner.clone();
        let direct = direct::controller::run(direct::controller::Session {
            endpoint: live.endpoint.clone(),
            punch: live.punch.clone(),
            session_id: grant.session_id,
            observed: grant.observed,
            paths: link.paths.clone(),
            feed: link.feed,
            offers,
            answer: Box::new(move |offer| {
                let _ = answer.send(ControllerMsg::Direct(offer));
            }),
            cert: live
                .direct_cert
                .as_deref()
                .map(direct::tls::Cert::clone_cert),
            on_diag: Some(Box::new(move |d| {
                let _ = diag_ui.event(SessionEvent::DirectDiag {
                    round: d.round,
                    stage: d.stage,
                    ours_v6: d.ours_v6,
                    ours_v4: d.ours_v4,
                    theirs_v6: d.theirs_v6,
                    theirs_v4: d.theirs_v4,
                    hard_nat: d.hard_nat,
                    relay_masked: d.relay_masked,
                    disco_rx: d.disco_rx,
                    birthday: d.birthday,
                    peer: d.peer,
                    detail: d.detail,
                });
            })),
            on_connected: Some(Box::new(move |addr, kind| {
                if matches!(kind, direct::PathKind::Lan | direct::PathKind::Tailscale) {
                    let mut recent = recent_inner.recent_direct.lock().unwrap();
                    recent.retain(|(key, _)| *key != peer);
                    recent.push_front((peer, direct::canonical(addr).ip()));
                    recent.truncate(50);
                }
            })),
        });
        let (mode, clipboard) = match frontend.take().expect("frontend available") {
            Frontend::Desktop { clipboard, sync } => {
                let enabled = Arc::new(AtomicBool::new(sync));
                let mode = session::Mode::Desktop {
                    clip: Arc::new(Mutex::new(clipboard)),
                    enabled: enabled.clone(),
                };
                (mode, Some(enabled))
            }
            Frontend::Browser => (session::Mode::Browser, None),
        };
        let input_dgram = link.input_dgram.clone();
        let power_available = Arc::new(AtomicBool::new(false));
        let fabric_guard = live
            .fabric
            .register_session(grant.session_id, link.paths.clone());
        let io = session::SessionIo {
            assisted: grant.assisted == Some(true),
            power_available: power_available.clone(),
            control: link.control,
            bulk: (link.bulk.0, bulk_rx, link.bulk.1),
            bulk_tx: bulk_tx.clone(),
            recv: link.receiver,
            ui,
            mode,
            arrivals: arrivals.clone(),
            feedback: feedback.clone(),
            input_dgram: link.input_dgram,
            paths: link.paths,
            direct: session::Direct {
                offers: offers_tx,
                task: Box::pin(direct),
            },
            mic: (grant.session_id, mic_rx, link.mic),
            files: (files.clone(), files_task),
            remote: remote.clone(),
            nic: live.nic.clone(),
            tun_proxy: live.tun_proxy.clone(),
        };
        let registration = link.registration;
        let inner = self.inner.clone();
        let tx2 = tx.clone();
        // Hold the registry lock until insertion; a fast EOF must not remove a
        // not-yet-inserted entry and leave a dead handle behind.
        let mut sessions = self.inner.sessions.lock().unwrap();
        let handle = self.inner.rt.spawn(async move {
            // 会话结束或者被中止时随之注销
            let _registration = registration;
            let _fabric = fabric_guard;
            session::run(sid, io, tx2, rx).await;
            inner.sessions.lock().unwrap().remove(&sid);
        });
        sessions.insert(
            sid,
            SessionHandle {
                host_key: peer,
                direct_only: false,
                power_available,
                tx,
                bulk: bulk_tx,
                input_dgram,
                task: handle.abort_handle(),
                clipboard,
                arrivals,
                feedback,
                mic,
                files,
                held: Arc::default(),
                remote,
            },
        );
        info!(sid, code, host = %grant.host_name, %safety, "session established");
        Ok(SessionInfo {
            sid,
            code: airhand_proto::format_code(code),
            host_name: grant.host_name,
            host_os: grant.host_os,
            resume: grant.resume,
            host_key: secure::hex(&peer),
            safety,
        })
    }

    /// 零中转局域网 / Tailscale 直连：`addr` 为 `ip[:port]` 或 MagicDNS 域名（省略端口默认 `4434`）。
    /// 不依赖中转服务器即可建连，配对/身份公钥校验及端到端 Noise 密钥派生规则完全一致。
    pub async fn connect_direct(
        &self,
        addr: &str,
        opts: ConnectOptions,
        ui: Arc<dyn SessionUi>,
        frontend: Frontend,
    ) -> Result<SessionInfo, Problem> {
        let attempt = crate::account_pairing::PairingAttempt::prepare(
            opts.host_key.as_deref(),
            opts.pairing.as_deref(),
        )
        .await;
        let mut frontend = Some(frontend);
        match self
            .connect_direct_once(addr, &opts, ui.clone(), &mut frontend)
            .await
        {
            Err(Problem::PairingRequired) if frontend.is_some() => {
                if let Some(attempt) = attempt
                    && attempt.retry().await
                {
                    self.connect_direct_once(addr, &opts, ui, &mut frontend)
                        .await
                } else {
                    Err(Problem::PairingRequired)
                }
            }
            other => other,
        }
    }

    async fn connect_direct_once(
        &self,
        addr: &str,
        opts: &ConnectOptions,
        ui: Arc<dyn SessionUi>,
        frontend: &mut Option<Frontend>,
    ) -> Result<SessionInfo, Problem> {
        let (initiator, init) = self.direct_request(opts)?;
        let budget = CONNECT_BUDGET
            + if opts
                .pairing
                .as_deref()
                .is_some_and(|p| !p.trim().is_empty())
            {
                secure::APPROVAL_TIMEOUT
            } else {
                Duration::ZERO
            };
        let (dialed, link) = tokio::time::timeout(budget, async {
            let dialed = direct_listen::dial_direct(addr, init).await?;
            let link = establish_direct(&dialed.router, &dialed.conn, dialed.session_id, initiator)
                .await?;
            anyhow::Ok((dialed, link))
        })
        .await
        .map_err(|_| Problem::ServerTimeout)?
        .map_err(|e| Problem::from_error(e, Problem::failed))?;

        let resume = opts.resume.unwrap_or([0; 16]);
        let peer_addr = dialed.conn.remote_address().to_string();
        Ok(self.finish_direct_session(
            dialed,
            link,
            peer_addr,
            resume,
            ui,
            frontend.take().expect("frontend available"),
        ))
    }

    fn direct_request(
        &self,
        opts: &ConnectOptions,
    ) -> Result<(secure::Initiator, Vec<u8>), Problem> {
        let pairing = match opts.pairing.as_deref().map(str::trim) {
            None | Some("") => None,
            Some(p) => Some(airhand_proto::parse_pairing(p).ok_or(Problem::PairingFailed)?),
        };
        let host_key = match opts.host_key.as_deref() {
            None | Some("") => None,
            Some(k) => {
                Some(secure::unhex32(k).ok_or_else(|| Problem::failed("invalid saved host key"))?)
            }
        };
        let intro = intro_for_options(&self.inner.cfg.name, &self.inner.cfg.os, opts);
        secure::initiate(InitiatorParams {
            code: airhand_proto::DIRECT_PAIRING_CODE,
            me: &self.inner.identity,
            host_key,
            pairing: pairing.as_deref(),
            intro: &intro,
        })
        .map_err(Problem::failed)
    }

    fn finish_direct_session(
        &self,
        dialed: direct_listen::DirectDialed,
        link: Established,
        code: String,
        resume: ResumeToken,
        ui: Arc<dyn SessionUi>,
        frontend: Frontend,
    ) -> SessionInfo {
        let (peer, safety) = (link.peer, link.safety.clone());
        if matches!(
            dialed.path_kind,
            direct::PathKind::Lan | direct::PathKind::Tailscale
        ) {
            let mut recent = self.inner.recent_direct.lock().unwrap();
            recent.retain(|(key, _)| *key != peer);
            recent.push_front((peer, direct::canonical(dialed.conn.remote_address()).ip()));
            recent.truncate(50);
        }
        let arrivals = Arc::new(Mutex::new(session::arrivals()));
        let sid = self.inner.next_sid.fetch_add(1, Ordering::Relaxed) + 1;
        let (tx, rx) = queue::channel();
        let (bulk_tx, bulk_rx) = mpsc::channel(BULK_QUEUE);
        let (mic_tx, mic_rx) = mpsc::channel(MIC_QUEUE);
        let mic = Mic {
            tx: mic_tx,
            on: AtomicBool::new(false),
        };
        let (file_keys, file_streams) = link.files;
        let (files, files_task) = Files::start(
            dialed.session_id,
            link.paths.clone(),
            file_keys,
            None,
            ControllerPeer(Mutex::new(Some((tx.clone(), bulk_tx.clone())))),
            file_streams,
        );
        let remote: Arc<Mutex<Option<RemoteOffer>>> = Arc::default();
        let feedback = Arc::new(session::Feedback::new(link.datagrams));
        let (offers_tx, mut offers) = mpsc::channel::<airhand_proto::session::DirectOffer>(4);

        let answer = tx.clone();
        let dial_endpoint = dialed.endpoint;
        let dial_router_task = dialed._router_task;
        let bind_conn = dialed.conn.clone();
        let local_cert_fp = dialed.local_cert_fp;
        let remote_cert_fp = dialed.remote_cert_fp;
        let direct = async move {
            let _ep = dial_endpoint;
            let _rt = dial_router_task;
            while let Some(offer) = offers.recv().await {
                if offer.round == 0 {
                    if offer.cert != remote_cert_fp {
                        warn!(sid, "zero-relay direct cert binding mismatch; closing");
                        bind_conn.close(1u32.into(), b"cert mismatch");
                        return;
                    }
                    let _ =
                        answer.send(ControllerMsg::Direct(airhand_proto::session::DirectOffer {
                            round: 0,
                            addrs: Vec::new(),
                            cert: local_cert_fp,
                        }));
                    break;
                }
            }
            std::future::pending::<()>().await
        };

        let (mode, clipboard) = match frontend {
            Frontend::Desktop { clipboard, sync } => {
                let enabled = Arc::new(AtomicBool::new(sync));
                let mode = session::Mode::Desktop {
                    clip: Arc::new(Mutex::new(clipboard)),
                    enabled: enabled.clone(),
                };
                (mode, Some(enabled))
            }
            Frontend::Browser => (session::Mode::Browser, None),
        };
        let input_dgram = link.input_dgram.clone();
        let nic = None;
        let power_available = Arc::new(AtomicBool::new(false));
        let io = session::SessionIo {
            assisted: false,
            power_available: power_available.clone(),
            control: link.control,
            bulk: (link.bulk.0, bulk_rx, link.bulk.1),
            bulk_tx: bulk_tx.clone(),
            recv: link.receiver,
            ui,
            mode,
            arrivals: arrivals.clone(),
            feedback: feedback.clone(),
            input_dgram: link.input_dgram,
            paths: link.paths,
            direct: session::Direct {
                offers: offers_tx,
                task: Box::pin(direct),
            },
            mic: (dialed.session_id, mic_rx, link.mic),
            files: (files.clone(), files_task),
            remote: remote.clone(),
            nic,
            tun_proxy: None,
        };
        let registration = link.registration;
        let inner = self.inner.clone();
        let tx2 = tx.clone();
        let mut sessions = self.inner.sessions.lock().unwrap();
        let handle = self.inner.rt.spawn(async move {
            let _registration = registration;
            session::run(sid, io, tx2, rx).await;
            inner.sessions.lock().unwrap().remove(&sid);
        });
        sessions.insert(
            sid,
            SessionHandle {
                host_key: peer,
                direct_only: true,
                power_available,
                tx,
                bulk: bulk_tx,
                input_dgram,
                task: handle.abort_handle(),
                clipboard,
                arrivals,
                feedback,
                mic,
                files,
                held: Arc::default(),
                remote,
            },
        );
        let peer_addr = dialed.conn.remote_address().to_string();
        info!(sid, addr = %peer_addr, host = %dialed.host_name, %safety, "direct zero-relay session established");
        SessionInfo {
            sid,
            code,
            host_name: dialed.host_name,
            host_os: dialed.host_os,
            resume,
            host_key: secure::hex(&peer),
            safety,
        }
    }

    /// 扫描局域网 / 同网格直连可达的被控端节点
    pub async fn discover_lan(&self, timeout_ms: u64) -> Vec<DiscoveredHost> {
        self.discover_lan_with_hints(timeout_ms, Vec::new()).await
    }

    /// 扫描局域网 / Tailscale 在线被控端（支持额外传入已知 Tailscale IP 或主机名提示，并自动过滤本机）
    pub async fn discover_lan_with_hints(
        &self,
        timeout_ms: u64,
        hints: Vec<String>,
    ) -> Vec<DiscoveredHost> {
        let self_key = secure::hex(self.inner.identity.public());
        let mut hosts = crate::lan_discovery::discover_lan_with_hints(
            Duration::from_millis(timeout_ms.clamp(100, 5000)),
            hints,
        )
        .await;
        hosts.retain(|h| !h.host_key.eq_ignore_ascii_case(&self_key));
        hosts
    }

    /// Authenticated Noise identity of this live session.
    pub fn session_host_key(&self, sid: u32) -> Option<String> {
        self.inner
            .sessions
            .lock()
            .unwrap()
            .get(&sid)
            .map(|session| secure::hex(&session.host_key))
    }

    /// 执行界面的命令
    pub fn command(&self, cmd: Command) -> Result<(), Problem> {
        let msg = match cmd {
            Command::Input { sid, events } => return self.input(sid, queue::input(events)),
            Command::Settings { sid, settings } => {
                (sid, ControllerMsg::Settings(settings.sanitized()))
            }
            Command::Keyframe { sid, stream } => {
                let sessions = self.inner.sessions.lock().unwrap();
                let s = sessions.get(&sid).ok_or(Problem::NoSession)?;
                // 没有这一路（界面的毛病）：不要
                let Some(after) = s
                    .arrivals
                    .lock()
                    .unwrap()
                    .get(stream as usize)
                    .map(|a| a.last())
                else {
                    return Ok(());
                };
                return s.tx.send(ControllerMsg::RequestKeyframe { after, stream });
            }
            Command::Display { sid, index } => (sid, ControllerMsg::SelectDisplay { index }),
            Command::View { sid, mut streams } => {
                streams.truncate(airhand_proto::MAX_STREAMS as usize);
                (sid, ControllerMsg::View { streams })
            }
            Command::Audio { sid, enabled } => (sid, ControllerMsg::Audio { enabled }),
            Command::Privacy { sid, on } => (sid, ControllerMsg::Privacy { on }),
            Command::DisplayPref { sid, display } => (sid, ControllerMsg::DisplayPref(display)),
            Command::Unlock {
                sid,
                secret,
                submit,
                method,
            } => (
                sid,
                ControllerMsg::Unlock {
                    secret,
                    submit,
                    method,
                },
            ),
            Command::OpenScanDrop { sid } => (sid, ControllerMsg::OpenScanDrop),
            Command::MuteHostAudio { sid, muted } => (sid, ControllerMsg::MuteHostAudio { muted }),
            Command::ClipboardPolicy { sid, text, files } => {
                (sid, ControllerMsg::ClipboardPolicy { text, files })
            }
            Command::Extend { sid, spec } => (
                sid,
                ControllerMsg::Extend {
                    spec: spec.map(airhand_proto::session::VirtualDisplaySpec::sanitized),
                },
            ),
            Command::Power { sid, action } => {
                let sessions = self.inner.sessions.lock().unwrap();
                let session = sessions.get(&sid).ok_or(Problem::NoSession)?;
                if !session.power_available.load(Ordering::Acquire) || !action.is_known() {
                    return Err(Problem::failed(
                        "this host has not advertised power controls",
                    ));
                }
                return session.tx.send(ControllerMsg::Power { action });
            }
            Command::Term { sid, ctrl } => {
                if let airhand_proto::remote::TermCtrl::Input { ref data, .. } = ctrl
                    && data.len() > airhand_proto::remote::TERM_MAX_INPUT
                {
                    return Err(Problem::failed("terminal input chunk too large"));
                }
                (sid, ControllerMsg::Term(ctrl))
            }
            Command::NetworkChanged { sid } => {
                let sessions = self.inner.sessions.lock().unwrap();
                let session = sessions.get(&sid).ok_or(Problem::NoSession)?;
                session.feedback.network_changed.notify_one();
                self.inner.network_changed.notify_one();
                return Ok(());
            }
            Command::RetryDirect { sid } => {
                let sessions = self.inner.sessions.lock().unwrap();
                let s = sessions.get(&sid).ok_or(Problem::NoSession)?;
                if s.direct_only {
                    return Ok(());
                }
                return s
                    .tx
                    .send(ControllerMsg::Direct(airhand_proto::session::DirectOffer {
                        round: crate::direct::RETRY_DIRECT_ROUND,
                        addrs: Vec::new(),
                        cert: [0; 32],
                    }));
            }
            Command::Fs { sid, req_id, req } => {
                let sessions = self.inner.sessions.lock().unwrap();
                let s = sessions.get(&sid).ok_or(Problem::NoSession)?;
                let msg = ControllerMsg::Fs { req_id, req };
                let b = framing::encode_with_spare(&msg, airhand_proto::handshake::SEAL_OVERHEAD);
                if b.len() > airhand_proto::MAX_BULK_MSG {
                    return Err(Problem::failed("fs request exceeds bulk message limit"));
                }
                s.bulk
                    .try_send(Bytes::from(b))
                    .map_err(|_| Problem::failed("bulk channel busy"))?;
                return Ok(());
            }
            Command::Mic { sid, enabled } => {
                let sessions = self.inner.sessions.lock().unwrap();
                let s = sessions.get(&sid).ok_or(Problem::NoSession)?;
                s.mic.on.store(enabled, Ordering::Relaxed);
                return s.tx.send(ControllerMsg::Mic { enabled });
            }
            Command::Clipboard { sid, text } => {
                let sessions = self.inner.sessions.lock().unwrap();
                let s = sessions.get(&sid).ok_or(Problem::NoSession)?;
                // 文字取代之前公告的文件
                s.files.withdraw();
                send_clipboard(&s.bulk, text);
                return Ok(());
            }
            Command::ClipboardSync { sid, enabled } => {
                let sessions = self.inner.sessions.lock().unwrap();
                let s = sessions.get(&sid).ok_or(Problem::NoSession)?;
                // 网页版、Android 没有这个开关：剪贴板由界面自己决定发不发
                if let Some(c) = &s.clipboard {
                    c.store(enabled, Ordering::Relaxed);
                }
                return Ok(());
            }
            Command::ClipboardCleared { sid } => {
                let sessions = self.inner.sessions.lock().unwrap();
                let s = sessions.get(&sid).ok_or(Problem::NoSession)?;
                s.files.withdraw();
                return Ok(());
            }
            Command::Ack { sid, seq, stream } => return self.ack(sid, stream, seq),
            Command::Disconnect { sid } => {
                self.disconnect(sid);
                return Ok(());
            }
        };
        self.send(msg.0, msg.1)
    }

    /// 零 JSON 鼠标绝对坐标直通（优先走 `datagram::INPUT`，旧被控端或文件剪贴板等待时自动回退控制流）
    pub fn fast_mouse_move(&self, sid: u32, stream: u8, x: f32, y: f32) -> Result<(), Problem> {
        self.fast_event(sid, InputEvent::MouseMove { x, y, stream })
    }

    /// 零 JSON 鼠标相对位移直通
    pub fn fast_mouse_delta(&self, sid: u32, dx: i32, dy: i32) -> Result<(), Problem> {
        self.fast_event(sid, InputEvent::MouseDelta { dx, dy })
    }

    /// 零 JSON 鼠标按键直通
    pub fn fast_mouse_button(
        &self,
        sid: u32,
        button: airhand_proto::session::MouseButton,
        down: bool,
    ) -> Result<(), Problem> {
        self.fast_event(sid, InputEvent::MouseButton { button, down })
    }

    /// 零 JSON 滚轮直通
    pub fn fast_wheel(&self, sid: u32, dx: i16, dy: i16) -> Result<(), Problem> {
        self.fast_event(sid, InputEvent::Wheel { dx, dy })
    }

    /// 零 JSON 键盘按键直通
    pub fn fast_key(&self, sid: u32, code: String, down: bool) -> Result<(), Problem> {
        self.fast_event(sid, InputEvent::Key { code, down })
    }

    fn fast_event(&self, sid: u32, ev: InputEvent) -> Result<(), Problem> {
        {
            let sessions = self.inner.sessions.lock().unwrap();
            let s = sessions.get(&sid).ok_or(Problem::NoSession)?;
            let held = s.held.lock().unwrap();
            if held.is_none() && !s.files.awaiting_ready() && s.input_dgram.try_send_event(&ev) {
                return Ok(());
            }
        }
        self.input(sid, queue::input(vec![ev]))
    }

    fn send(&self, sid: u32, msg: ControllerMsg) -> Result<(), Problem> {
        let sessions = self.inner.sessions.lock().unwrap();
        let s = sessions.get(&sid).ok_or(Problem::NoSession)?;
        s.tx.send(msg)
    }

    /// 一批输入。本机刚公告了文件、被控端还没放好时（最多 [`HOLD_INPUT`]）先扣住，之后的输入也排在后面：
    /// 公告走大块通道、输入走控制通道，刚复制完就在远端按粘贴的话，粘贴键不能赶在公告前面
    /// （见 `airhand_proto::files` 的"公告"）
    fn input(&self, sid: u32, msg: ControllerMsg) -> Result<(), Problem> {
        let sessions = self.inner.sessions.lock().unwrap();
        let s = sessions.get(&sid).ok_or(Problem::NoSession)?;
        let mut held = s.held.lock().unwrap();
        if let Some(q) = held.as_mut() {
            q.push_back(msg);
            return Ok(());
        }
        if !s.files.awaiting_ready() {
            drop(held);
            if let ControllerMsg::Input { ref events, .. } = msg
                && s.input_dgram.try_send_batch(events)
            {
                return Ok(());
            }
            return s.tx.send(msg);
        }
        *held = Some(VecDeque::from([msg]));
        let (files, held, tx) = (s.files.clone(), s.held.clone(), s.tx.clone());
        self.inner.rt.spawn(async move {
            if !files.await_ready(HOLD_INPUT).await {
                debug!(
                    "the host didn't confirm the clipboard files in time, sending the input anyway"
                );
            }
            // 按顺序发出去；发的时候又来了的也排在后面一起发，空了才不再扣
            loop {
                let next = {
                    let mut held = held.lock().unwrap();
                    match held.as_mut().and_then(VecDeque::pop_front) {
                        Some(m) => m,
                        None => {
                            *held = None;
                            break;
                        }
                    }
                };
                if tx.send(next).is_err() {
                    held.lock().unwrap().take();
                    break;
                }
            }
        });
        Ok(())
    }

    /// 界面这边复制了文件（由 `provider` 读）：公告给被控端，它粘贴时才来取。
    pub fn offer_files(&self, sid: u32, provider: Arc<dyn Provider>) -> Result<(), Problem> {
        let sessions = self.inner.sessions.lock().unwrap();
        let s = sessions.get(&sid).ok_or(Problem::NoSession)?;
        s.files.offer(provider);
        Ok(())
    }

    /// 场景二（移动端相机直传）：携带 `DropHint` 公告文件，被控端走 `DropSink` 独立通道直接落盘。
    pub fn offer_drop_files(
        &self,
        sid: u32,
        provider: Arc<dyn Provider>,
        hint: airhand_proto::files::DropHint,
    ) -> Result<(), Problem> {
        let sessions = self.inner.sessions.lock().unwrap();
        let s = sessions.get(&sid).ok_or(Problem::NoSession)?;
        s.files
            .offer_with_hint(provider, Some(hint))
            .ok_or_else(|| Problem::failed("no readable files were provided"))?;
        Ok(())
    }

    /// 被控端剪贴板里最新的文件（网页版、Android：界面收到 [`SessionEvent::ClipboardFiles`] 之后从这里取）。
    /// 编号不是 `clip` 的（已经被新的取代了）不给
    pub fn remote_files(&self, sid: u32, clip: u32) -> Result<RemoteOffer, Problem> {
        let sessions = self.inner.sessions.lock().unwrap();
        let s = sessions.get(&sid).ok_or(Problem::NoSession)?;
        let offer = s.remote.lock().unwrap().clone();
        offer
            .filter(|o| o.clip() == clip)
            .ok_or_else(|| Problem::failed("these clipboard files are no longer available"))
    }

    /// 界面收到了第 `stream` 路的这一帧（[`Command::Ack`]；Android 每帧走一次 JNI，不经过 JSON）。确认是累积的，
    /// 带着这一帧开始从网络上到达的时刻，发成控制数据报（见 `ControllerDatagram::Ack`）
    pub fn ack(&self, sid: u32, stream: u8, seq: u32) -> Result<(), Problem> {
        let sessions = self.inner.sessions.lock().unwrap();
        let s = sessions.get(&sid).ok_or(Problem::NoSession)?;
        let arrived = s
            .arrivals
            .lock()
            .unwrap()
            .get_mut(stream as usize)
            .and_then(|a| a.take(seq));
        let Some(arrived) = arrived else {
            // 不是这个会话交出去的帧（界面的毛病），或者已经确认过了：确认是累积的，不用再发
            debug!(
                sid,
                stream, seq, "ignoring an acknowledgement for an unknown frame"
            );
            return Ok(());
        };
        s.feedback.ack(stream, seq, arrived);
        Ok(())
    }

    /// 界面采集、编码好的一个麦克风声音包（`airhand_proto::media` 格式：头 + Opus 包，见模块说明的"麦克风"）。
    /// 麦克风没打开、包不对、网络跟不上（排满了）时丢掉。
    pub fn mic(&self, sid: u32, packet: Bytes) -> Result<(), Problem> {
        let sessions = self.inner.sessions.lock().unwrap();
        let s = sessions.get(&sid).ok_or(Problem::NoSession)?;
        if !s.mic.on.load(Ordering::Relaxed) {
            return Ok(());
        }
        if packet.len() > media::MAX_AUDIO_PACKET || media::AudioHeader::decode(&packet).is_none() {
            debug!(
                sid,
                len = packet.len(),
                "ignoring a malformed microphone packet"
            );
            return Ok(());
        }
        if let Err(mpsc::error::TrySendError::Full(_)) = s.mic.tx.try_send(packet) {
            debug!(sid, "the microphone queue is full, dropping a packet");
        }
        Ok(())
    }

    /// 是否有正在进行的上传、等待确认或下载文件传输
    pub fn files_busy(&self, sid: u32) -> bool {
        self.inner
            .sessions
            .lock()
            .unwrap()
            .get(&sid)
            .is_some_and(|s| s.files.is_busy())
    }

    /// 断开会话（[`Command::Disconnect`]）
    pub fn disconnect(&self, sid: u32) {
        if let Some(s) = self.inner.sessions.lock().unwrap().remove(&sid) {
            let _ = s.tx.send(queue::input(vec![InputEvent::ReleaseAll]));
            // 给写任务一点时间把"释放按键"发出去
            let task = s.task;
            self.inner.rt.spawn(async move {
                tokio::time::sleep(Duration::from_millis(150)).await;
                task.abort();
            });
        }
    }
}

/// 把剪贴板文本排进大块通道（见 [`Command::Clipboard`]）。太大的、空的不发；前面还排着好几次没发完时丢掉这一次
fn send_clipboard(bulk: &mpsc::Sender<Bytes>, text: String) {
    if text.is_empty() || text.len() > MAX_CLIPBOARD_TEXT {
        return;
    }
    let msg = framing::encode_with_spare(&ControllerMsg::Clipboard { text }, SEAL_OVERHEAD);
    if let Err(mpsc::error::TrySendError::Full(_)) = bulk.try_send(Bytes::from(msg)) {
        warn!("the clipboard lane is busy (slow network), dropped this clipboard update");
    }
}

/// 等待连接结果时与服务器的连接断了
fn server_gone() -> Problem {
    Problem::ServerLost {
        detail: "the connection closed while waiting for the answer".into(),
    }
}

impl Drop for ControllerService {
    fn drop(&mut self) {
        for (_, s) in self.inner.sessions.lock().unwrap().drain() {
            s.task.abort();
        }
        self.task.abort();
    }
}

async fn run(inner: Arc<Inner>, report: Report) {
    if inner.cfg.server.trim().is_empty() {
        report(ServerState::Unconfigured);
        std::future::pending::<()>().await;
        return;
    }
    let mut reconnect = Reconnect::new(report.clone());
    loop {
        reconnect.begin();
        // 控制端不会主动要求重连：控制流正常结束也算掉线
        let result = connect_once(&inner, &report)
            .await
            .and_then(|()| Err(anyhow!("the server closed the control stream")));
        let live = inner.live.lock().unwrap().take();
        if let Some(live) = live {
            // 让所有等待中的连接请求立即失败
            live.pending.lock().unwrap().clear();
            live.lookups.lock().unwrap().clear();
        }
        tokio::select! {
            () = reconnect.end("controller", result) => {}
            () = inner.network_changed.notified() => {}
        }
    }
}

async fn connect_once(inner: &Arc<Inner>, report: &Report) -> Result<()> {
    let sig = net::connect_signal_pooled(&inner.cfg, Role::Controller, None).await?;
    direct::spawn_prefetch(
        sig.punch.clone(),
        sig.endpoint.clone(),
        sig.conn.remote_address(),
    );
    let direct_cert = direct::tls::Cert::generate().ok().map(Arc::new);
    let (tx, mut rx) = mpsc::channel::<ClientMsg>(64);
    let pending: Pending = Arc::default();
    let lookups: Arc<Mutex<HashMap<u32, mpsc::Sender<ServerMsg>>>> = Arc::default();
    // 被控端的通道、数据报按会话 ID 交给会话（见模块说明的"通道和数据报"）
    let (router, _router): (_, OwnedTask<()>) = Router::start(&sig.conn);
    let (fabric, _fabric_task) = crate::relay_pool::FabricClient::start(
        router.clone(),
        tx.clone(),
        inner.cfg.name.clone(),
        inner.cfg.os.clone(),
        None,
        sig.relay_fabric,
    );
    *inner.live.lock().unwrap() = Some(Live {
        conn: sig.conn.clone(),
        endpoint: sig.endpoint.clone(),
        punch: sig.punch.clone(),
        router,
        tx,
        pending: pending.clone(),
        file_limit: sig.file_limit,
        account_devices: sig.account_devices,
        direct_lookup: sig.direct_lookup,
        direct_auth: sig.direct_auth,
        lookups: lookups.clone(),
        nic: sig.nic.clone(),
        tun_proxy: sig.tun_proxy.clone(),
        direct_cert,
        fabric: fabric.clone(),
    });
    report(ServerState::Connected);
    info!("controller connected to the server");

    let mut send = sig.send;
    let mut recv = sig.recv;
    let mut devices = inner.devices.subscribe();
    if devices
        .borrow()
        .as_ref()
        .is_some_and(|w| !w.devices.is_empty())
    {
        devices.mark_changed();
    }
    // 空闲的信令连接也可能仍绑定旧网卡。给 QUIC 的两秒保活留出往返时间，
    // 确认没有收到任何新包才重建，避免拿失效连接做公网地址交换。
    let signal_stale = async {
        loop {
            inner.network_changed.notified().await;
            // 等旧链路的尾包到齐，避免把它们当作新网卡可用的证据。
            tokio::time::sleep(Duration::from_millis(250)).await;
            let received = sig.conn.stats().udp_rx.datagrams;
            tokio::time::sleep(Duration::from_secs(3)).await;
            if sig.conn.stats().udp_rx.datagrams == received {
                return;
            }
        }
    };
    let inner = inner.clone();
    let writer = async move {
        loop {
            let m = tokio::select! {
                m = rx.recv() => match m {
                    Some(m) => m,
                    None => break,
                },
                Ok(()) = devices.changed() => {
                    let current = devices.borrow_and_update();
                    let Some(w) = current.as_ref() else { continue };
                    ClientMsg::WatchDevices { generation: w.generation, devices: w.devices.clone() }
                }
            };
            write_msg(&mut send, &m).await?;
        }
        anyhow::Ok(())
    };
    let reader = async move {
        let mut buf = Vec::new();
        while let Some(m) = read_msg::<_, ServerMsg>(&mut recv, MAX_SIGNAL_MSG, &mut buf).await? {
            match m {
                ServerMsg::RelayDirectory {
                    generation, relays, ..
                } => {
                    fabric.on_directory(generation, relays);
                }
                ServerMsg::RelaySwitch {
                    session_id,
                    relay_epoch,
                    ticket,
                    target,
                    route,
                } => {
                    fabric.on_relay_switch(session_id, relay_epoch, ticket, target, route);
                }
                msg @ (ServerMsg::AccountDevice { req_id, .. }
                | ServerMsg::DirectRendezvousStarted { req_id, .. }
                | ServerMsg::DirectRendezvousData { req_id, .. }
                | ServerMsg::DirectRendezvousEnded { req_id }) => {
                    let mut lookups = lookups.lock().unwrap();
                    if let Some(reply) = lookups.get(&req_id) {
                        if reply.try_send(msg).is_err() {
                            lookups.remove(&req_id);
                        }
                    }
                }
                ServerMsg::ConnectResult {
                    req_id,
                    grant,
                    error,
                } => {
                    if let Some(tx) = pending.lock().unwrap().remove(&req_id) {
                        let _ = tx.send(connect_outcome(grant, error).map_err(Problem::from));
                    }
                }
                ServerMsg::HostOnline { code } => {
                    info!(code, "a host we were waiting for is back");
                    (inner.host_online)(code);
                }
                ServerMsg::DevicePresence(snapshot) => {
                    let notify = inner
                        .devices
                        .borrow()
                        .as_ref()
                        .filter(|w| w.generation == snapshot.generation)
                        .map(|w| w.notify.clone());
                    if let Some(notify) = notify {
                        notify(&snapshot);
                    }
                }
                other => warn!("ignoring server message: {other:?}"),
            }
        }
        anyhow::Ok(())
    };
    tokio::select! {
        r = reader => r,
        r = writer => r,
        () = signal_stale => {
            sig.conn.close(0u32.into(), b"network changed");
            Err(Problem::ServerLost { detail: "signaling route became unreachable".into() }.into())
        }
        e = sig.conn.closed() => Err(anyhow!(e)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use airhand_proto::session::CAP_TRANSFER_ONLY;

    struct KnownControllerGate {
        identity: Identity,
        controller: [u8; 32],
    }

    impl crate::host::Gate for KnownControllerGate {
        fn identity(&self) -> Identity {
            self.identity.clone()
        }

        fn is_known(&self, key: &airhand_proto::handshake::PublicKey) -> bool {
            *key == self.controller
        }
    }

    struct TestSessionUi;

    impl SessionUi for TestSessionUi {
        fn packet(&self, _: Vec<u8>) -> Result<(), UiClosed> {
            Ok(())
        }

        fn event(&self, _: SessionEvent) -> Result<(), UiClosed> {
            Ok(())
        }
    }

    #[test]
    fn connect_options_transfer_only_defaults_false_and_deserializes() {
        let bare: ConnectOptions = serde_json::from_str("{}").unwrap();
        assert!(!bare.transfer_only);

        let flagged: ConnectOptions = serde_json::from_str(r#"{"transferOnly":true}"#).unwrap();
        assert!(flagged.transfer_only);
    }

    #[test]
    fn transfer_only_intro_strips_media_and_sets_cap_bit() {
        let opts = ConnectOptions {
            audio: true,
            privacy: true,
            mute_host_audio: true,
            view: vec![StreamView::display(1)],
            transfer_only: true,
            ..Default::default()
        };
        let intro = intro_for_options("Phone", "Android 15", &opts);
        assert!(!intro.audio);
        assert!(!intro.privacy);
        assert!(!intro.mute_host_audio);
        assert!(intro.view.is_empty());
        assert!(intro.display.is_none());
        assert!(intro.extend.is_none());
        assert_ne!(intro.caps & CAP_TRANSFER_ONLY, 0);
    }

    #[test]
    fn direct_fallback_classifier_only_accepts_transport_failures() {
        assert!(is_direct_transport_failure(&anyhow::Error::new(
            std::io::Error::new(std::io::ErrorKind::ConnectionRefused, "refused")
        )));
        assert!(is_direct_transport_failure(&anyhow!(
            "direct handshake closed by peer"
        )));
        assert!(is_direct_transport_failure(&anyhow::Error::new(
            quinn::ConnectError::InvalidRemoteAddress("[2001:db8::1]:4434".parse().unwrap())
        )));
        assert!(!is_direct_transport_failure(&anyhow!("wrong pairing code")));
        assert!(!is_direct_transport_failure(&anyhow!(
            "host identity changed"
        )));
    }

    #[tokio::test]
    async fn saved_host_key_direct_connection_succeeds_without_a_broker_session() {
        use crate::direct_listen::DirectListener;
        use crate::host::HostStreams;

        let controller_identity = Identity::generate();
        let host_identity = Identity::generate();
        let host_gate = KnownControllerGate {
            identity: host_identity.clone(),
            controller: *controller_identity.public(),
        };
        let listener = DirectListener::start(
            0,
            secure::hex(host_identity.public()),
            "SavedHost".into(),
            "windows".into(),
            false,
            move |incoming| {
                let gate = KnownControllerGate {
                    identity: host_gate.identity.clone(),
                    controller: host_gate.controller,
                };
                async move {
                    let Ok((streams, _admitted)) = HostStreams::open(&incoming, 4, 4, &gate).await
                    else {
                        return;
                    };
                    streams.started().notify_one();
                    tokio::time::sleep(Duration::from_secs(4)).await;
                    let _ = streams.close(incoming.session_id, Ok(())).await;
                }
            },
        )
        .expect("direct listener starts");

        let cfg = Arc::new(LinkConfig {
            server: String::new(),
            trust: crate::net::Trust::Pinned([0; 32]),
            name: "Controller".into(),
            os: "windows".into(),
            relay_token: None,
            fallback_coordinators: Vec::new(),
            preferred_coordinator: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            #[cfg(windows)]
            network_interface: None,
        });
        let service = ControllerService::start(
            cfg,
            Handle::current(),
            Arc::new(|_| {}),
            Arc::new(|_| {}),
            controller_identity,
        );
        let saved_host_key = *host_identity.public();
        let opts = ConnectOptions {
            host_key: Some(secure::hex(&saved_host_key)),
            resume: Some([9; 16]),
            ..Default::default()
        };
        // A stale VPN address silently drops packets. It must not consume the
        // whole discovery budget before a working LAN address gets a turn.
        let silent = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let stale = silent.local_addr().unwrap().to_string();
        let hosts = vec![
            DiscoveredHost {
                host_name: "OtherHost".into(),
                os: "linux".into(),
                host_key: {
                    let other = Identity::generate();
                    secure::hex(other.public())
                },
                direct_port: listener.port(),
                addrs: vec!["127.0.0.1:1".into()],
                path_kind: direct::PathKind::Lan,
            },
            DiscoveredHost {
                host_name: "SavedHost".into(),
                os: "windows".into(),
                host_key: secure::hex(&saved_host_key),
                direct_port: listener.port(),
                addrs: vec![
                    stale.clone(),
                    stale,
                    format!("127.0.0.1:{}", listener.port()),
                ],
                path_kind: direct::PathKind::Lan,
            },
        ];

        let (dialed, initiator) = service
            .dial_discovered_known_host(
                hosts,
                saved_host_key,
                &opts,
                TokioInstant::now() + Duration::from_secs(1),
            )
            .await
            .expect("known host transport connects")
            .expect("exact saved host key is discovered");
        let link = establish_direct(&dialed.router, &dialed.conn, dialed.session_id, initiator)
            .await
            .expect("known host authentication completes");
        let info = service.finish_direct_session(
            dialed,
            link,
            "123456".into(),
            opts.resume.unwrap(),
            Arc::new(TestSessionUi),
            Frontend::Browser,
        );

        assert_eq!(info.code, "123456");
        assert_eq!(info.resume, [9; 16]);
        assert_eq!(info.host_key, secure::hex(&saved_host_key));
        let event = serde_json::json!({ "cmd": "networkChanged", "sid": info.sid });
        service
            .command(serde_json::from_value(event).unwrap())
            .unwrap();
        tokio::time::sleep(Duration::from_millis(1800)).await;
        // 静止桌面没有新视频，跨过探测窗口后仍可依靠 Pong 保持同一个会话。
        assert_eq!(service.session_host_key(info.sid), Some(info.host_key));
        service.disconnect(info.sid);
    }
}
