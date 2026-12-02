//! 直连：在中转之外再打通一条两端之间的路（协议见 `airhand_proto` 的"直连"）。
//!
//! * [`Punch`]（`socket`）：连中转的那个 UDP socket 也用来打洞（同一个端口、同一个 NAT 映射）；
//! * `tls`：直连的 QUIC 配置和证书。两端各有一张临时生成的自签名证书，指纹在加密的控制通道上交换
//!   （`DirectOffer::cert`），TLS 双向认证只认它：握手完成时就知道对面是谁，中间人冒充不了任何一边
//!   （和 WebRTC 把 DTLS 证书的指纹放进信令里一样）；
//! * 直连上对方的流和数据报由 [`crate::lanes::accept_direct`] 交给会话，和中转上来的放在一起合并（`crate::merge`）；
//! * 本端往哪条路发由会话的 [`Paths`] 决定：直连通了接上去（控制通道每一帧、Ping / Pong / 确认两条路都发），
//!   断了拿下来；
//! * 候选地址两种地址族都给（[`candidates`]）：连中转的 socket 是双栈的（`socket::bind`），中转走 IPv4 时
//!   两端也能用公网 IPv6 直连：IPv6 一般没有 NAT，打洞只是让两边的防火墙放行，IPv4 打不通（对称 NAT、运营商级 NAT）时往往通；
//! * 画面、声音走哪条路由被控端决定（[`Paths::media`]，`select` 里的规则）：它在两条路上各发探测
//!   （`HostDatagram::Probe`），控制端从同一条路弹回来（见 [`crate::controller::HostReceiver`]）；
//! * [`host`]：被控端这边（[`DirectHub`]：一条服务器连接上接受直连；每个会话一个任务：发候选地址、打洞、换路）；
//!   [`controller`]：控制端这边（回答候选地址、发起连接、弹回探测）。
//!
//! 直连断了（换了网络、NAT 的映射变了）会话照常在中转上继续：控制通道中转上本来就有完整的一份，
//! 画面由被控端改回中转、编一个关键帧。之后被控端再发一轮候选地址，通了就接着用。

mod birthday;
pub mod controller;
mod disco;
pub mod host;
mod interfaces;
pub mod select;
mod socket;
mod stun;
pub(crate) mod tls;
mod upnp;

use std::collections::BTreeSet;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use airhand_proto::session::MAX_DIRECT_ADDRS;
use quinn::{Connection, Endpoint};

pub use crate::lanes::Via;
pub use crate::paths::Paths;
pub use host::{DirectHub, HostLink};
pub use socket::Punch;
pub(crate) use socket::bind_with_mask;

/// 问路由用的国内公网地址（阿里 DNS，避免海外代理/TUN 分流污染；UDP connect 不发包）
const PUBLIC_V4: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(223, 5, 5, 5)), 53);
const PUBLIC_V6: SocketAddr = SocketAddr::new(
    IpAddr::V6(Ipv6Addr::new(0x2400, 0x3200, 0, 0, 0, 0, 0, 1)),
    53,
);
/// Tailscale MagicDNS（UDP connect 仅查内核路由表不发包；Android 11+ getifaddrs 受 SELinux 限制时仍能自动发现本机 100.x / fd7a:: 地址）
const TAILSCALE_V4: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(100, 100, 100, 100)), 53);
const TAILSCALE_V6: SocketAddr = SocketAddr::new(
    IpAddr::V6(Ipv6Addr::new(0xfd7a, 0x115c, 0xa1e0, 0, 0, 0, 0, 0x0053)),
    53,
);

/// 候选地址收集结果（附带 NAT 诊断信号以加速阶段 2 生日悖论触发）
#[derive(Debug, Clone)]
pub(crate) struct Gathered {
    pub addrs: Vec<SocketAddr>,
    pub hard_symmetric: bool,
}

/// 控制端每轮 P2P 打洞的本地诊断快照（通过 `SessionEvent::DirectDiag` 呈现给界面，不改变任何线上协议）
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DirectDiag {
    pub round: u32,
    pub stage: String,
    pub ours_v6: u8,
    pub ours_v4: u8,
    pub theirs_v6: u8,
    pub theirs_v4: u8,
    pub hard_nat: bool,
    pub relay_masked: bool,
    pub disco_rx: u32,
    pub birthday: bool,
    pub peer: Option<String>,
    pub detail: Option<String>,
}

pub(crate) fn count_public_families(addrs: &[SocketAddr]) -> (u8, u8) {
    let mut v6 = 0u8;
    let mut v4 = 0u8;
    for &a in addrs {
        match a {
            SocketAddr::V6(s) if stun::is_global_v6(*s.ip()) => v6 = v6.saturating_add(1),
            SocketAddr::V4(_) if stun::is_public_v4(a.ip()) => v4 = v4.saturating_add(1),
            _ => {}
        }
    }
    (v6, v4)
}

/// 每轮交换的候选地址按穿透成功率从高到低排布（最多 [`MAX_DIRECT_ADDRS`] 个）：
/// 1. 公网 IPv6（STUN 双栈反射 + 路由出口）：绕开 CGNAT / NAT4，直连首选；
/// 2. 经 UPnP IGD 映射的 Full Cone 公网 IPv4、中转服务器观测地址、多线国内 STUN 反射 IPv4；
/// 3. Tailscale Mesh 路由出口（兼容 Android 11+ SELinux）、默认路由出口与物理局域网网卡；
/// 4. 顺序对称型 NAT 端口步长预测与多出口 IP 池邻近地址预测（仅在检测到对应 NAT 规律时附加）。
pub(crate) async fn candidates(
    endpoint: &Endpoint,
    punch: &Punch,
    relay: &Connection,
    observed: SocketAddr,
    round: u32,
) -> Gathered {
    let observed = canonical(observed);
    let Ok(local) = endpoint.local_addr() else {
        return Gathered {
            addrs: vec![observed],
            hard_symmetric: false,
        };
    };
    let relay_addr = canonical(relay.remote_address());
    let is_loopback = relay_addr.ip().is_loopback() || observed.ip().is_loopback();

    // 并发执行双栈 STUN 探测、UPnP IGD 端口映射、活动网卡枚举（本地回环测试跳过外部网络探测）
    let (stun_res, upnp_addr, ifaces) = if is_loopback {
        (
            stun::ProbeResult::default(),
            None,
            interfaces::enumerate().await,
        )
    } else {
        tokio::join!(
            stun::probe(punch, endpoint, observed),
            upnp::try_map_udp(local.port()),
            interfaces::enumerate(),
        )
    };

    let mut out = Vec::with_capacity(MAX_DIRECT_ADDRS);
    let mut push_unique = |a: SocketAddr| {
        let a = canonical(a);
        if a.port() != 0
            && usable_ip(a.ip())
            && !(a.is_ipv6() && local.is_ipv4())
            && !out.contains(&a)
        {
            out.push(a);
        }
    };

    // 1. 公网 IPv6 最高优先级（无 NAT，跨运营商也能秒通）
    for a in &stun_res.public_v6 {
        push_unique(*a);
    }
    if local.is_ipv6()
        && let Some(IpAddr::V6(v6)) = route_ip(PUBLIC_V6)
        && stun::is_global_v6(v6)
    {
        push_unique(SocketAddr::new(IpAddr::V6(v6), local.port()));
    }
    if let SocketAddr::V6(v6) = observed
        && stun::is_global_v6(*v6.ip())
    {
        push_unique(observed);
    }

    // 2. UPnP Full Cone 映射 + 中转观测地址 + 国内多线 STUN 反射 IPv4
    if let Some(mapped) = upnp_addr {
        push_unique(mapped);
    }
    push_unique(observed);
    for a in &stun_res.public_v4 {
        push_unique(*a);
    }

    // 3. Tailscale Mesh 隧道地址（Android 11+ 无 getifaddrs 权限也能通过路由表零发包发现）
    if !is_loopback {
        if let Some(IpAddr::V4(v4)) = route_ip(TAILSCALE_V4) {
            let o = v4.octets();
            if o[0] == 100 && (64..=127).contains(&o[1]) {
                push_unique(SocketAddr::new(IpAddr::V4(v4), local.port()));
            }
        }
        if local.is_ipv6()
            && let Some(IpAddr::V6(v6)) = route_ip(TAILSCALE_V6)
        {
            let seg = v6.segments();
            if seg[0] == 0xfd7a && seg[1] == 0x115c && seg[2] == 0xa1e0 {
                push_unique(SocketAddr::new(IpAddr::V6(v6), local.port()));
            }
        }
    }

    // 4. 系统默认路由出口地址（避开海外目标，减少代理 TUN 干扰）
    for to in [relay_addr, PUBLIC_V4, PUBLIC_V6] {
        if to.is_ipv6() && local.is_ipv4() {
            continue;
        }
        if let Some(ip) = route_ip(to) {
            push_unique(SocketAddr::new(ip, local.port()));
        }
    }

    // 5. 活动网卡补全（为 NAT 预测候选保留少量槽位，同时优先保留公网 IPv6 / Tailscale / 物理 LAN）
    let reserve = stun_res.predicted_v4.len().min(12);
    out.truncate(MAX_DIRECT_ADDRS.saturating_sub(reserve));
    if let Some(ifaces) = ifaces {
        interfaces::append_with_reserve(&mut out, local, round, &ifaces, reserve);
    }

    // 6. 附加对称 NAT / 多出口 IP 池预测候选到剩余槽位
    for a in stun_res.predicted_v4 {
        if out.len() >= MAX_DIRECT_ADDRS {
            break;
        }
        let a = canonical(a);
        if a.port() != 0 && usable_ip(a.ip()) && !out.contains(&a) {
            out.push(a);
        }
    }

    out.truncate(MAX_DIRECT_ADDRS);
    Gathered {
        addrs: out,
        hard_symmetric: stun_res.hard_symmetric,
    }
}

/// 问路由用的本机出口 IP：UDP 的 connect 不发包，只是选好路由。没有路由、只有链路本地地址时为 `None`
fn route_ip(to: SocketAddr) -> Option<IpAddr> {
    let bind: SocketAddr = if to.is_ipv4() {
        (Ipv4Addr::UNSPECIFIED, 0).into()
    } else {
        (Ipv6Addr::UNSPECIFIED, 0).into()
    };
    let s = std::net::UdpSocket::bind(bind).ok()?;
    s.connect(to).ok()?;
    let ip = s.local_addr().ok()?.ip();
    usable_ip(ip).then_some(ip)
}

/// 可用的单播地址。排除未指定/组播/广播/IPv6 链路本地，以及代理 TUN 常用的 Fake-IP 网段（198.18.0.0/15）。
fn usable_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            let o = ip.octets();
            let is_fake_ip = o[0] == 198 && (o[1] == 18 || o[1] == 19);
            !(ip.is_unspecified() || ip.is_multicast() || ip.is_broadcast() || is_fake_ip)
        }
        IpAddr::V6(ip) => !(ip.is_unspecified() || ip.is_multicast() || ip.is_unicast_link_local()),
    }
}

/// IPv4 映射的 IPv6 地址（双栈的 socket 看到的 IPv4 对端）写成 IPv4
pub(crate) fn canonical(a: SocketAddr) -> SocketAddr {
    SocketAddr::new(a.ip().to_canonical(), a.port())
}

/// 对方的候选地址里本端用得上的：本端的 socket 说得了的地址族（双栈的两种都行，只有 IPv4 的只要 IPv4），
/// 不是 0.0.0.0、组播、广播、代理 Fake-IP，保留发送方优先级去重，最多 [`MAX_DIRECT_ADDRS`] 个
pub(crate) fn usable(theirs: &[SocketAddr], endpoint: &Endpoint) -> Vec<SocketAddr> {
    let Ok(local) = endpoint.local_addr() else {
        return Vec::new();
    };
    let mut seen = BTreeSet::new();
    theirs
        .iter()
        .take(MAX_DIRECT_ADDRS)
        .map(|a| canonical(*a))
        .filter(|a| (a.is_ipv4() || local.is_ipv6()) && a.port() != 0)
        .filter(|a| usable_ip(a.ip()))
        .filter(|a| seen.insert(*a))
        .collect()
}

#[cfg(test)]
#[path = "tests.rs"]
mod integration_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mapped_addresses_are_canonical() {
        let mapped: SocketAddr = "[::ffff:203.0.113.9]:5000".parse().unwrap();
        assert_eq!(canonical(mapped), "203.0.113.9:5000".parse().unwrap());
        let v6: SocketAddr = "[2001:db8::1]:5000".parse().unwrap();
        assert_eq!(canonical(v6), v6);
    }
}
