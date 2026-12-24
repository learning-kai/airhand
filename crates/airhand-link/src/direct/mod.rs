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
pub(crate) mod interfaces;
pub mod select;
pub(crate) mod socket;
pub(crate) mod stun;
pub(crate) mod tls;
mod upnp;

use std::collections::BTreeSet;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use airhand_proto::session::MAX_DIRECT_ADDRS;
use quinn::{Connection, Endpoint};
use serde::{Deserialize, Serialize};

pub use crate::lanes::Via;
pub use crate::paths::Paths;
pub use host::{DirectHub, HostLink};
pub use socket::Punch;
pub(crate) use socket::{bind_relay, bind_system_route};
pub(crate) use upnp::{
    cached_map_udp as cached_upnp_map_udp, spawn_prefetch as spawn_upnp_prefetch,
};

/// 控制端在中转态主动唤醒被控端立即发起新一轮 P2P 探测的哨兵轮次号（兼容旧版被控端，不会与 `round == 0` 零中转绑定或 `1..` 正常轮次冲突）。
pub(crate) const RETRY_DIRECT_ROUND: u32 = u32::MAX;

/// 媒体传输实际走的路径类型（按对端 IP 语义分类，不改变线上协议）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PathKind {
    #[default]
    Relay,
    Lan,
    Tailscale,
    P2p,
}

/// 问路由用的国内公网地址（阿里 DNS，避免海外代理/TUN 分流污染；UDP connect 不发包）
const PUBLIC_V4: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(223, 5, 5, 5)), 53);
const PUBLIC_V6: SocketAddr = SocketAddr::new(
    IpAddr::V6(Ipv6Addr::new(0x2400, 0x3200, 0, 0, 0, 0, 0, 1)),
    53,
);
/// Tailscale MagicDNS（UDP connect 仅查内核路由表不发包；Android 11+ getifaddrs 受 SELinux 限制时仍能自动发现本机 100.x / fd7a:: 地址）
pub(crate) const TAILSCALE_V4: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(100, 100, 100, 100)), 53);
pub(crate) const TAILSCALE_V6: SocketAddr = SocketAddr::new(
    IpAddr::V6(Ipv6Addr::new(0xfd7a, 0x115c, 0xa1e0, 0, 0, 0, 0, 0x0053)),
    53,
);

/// 判断 IP 是否属于 Tailscale 网段（CGNAT `100.64.0.0/10` 或 ULA `fd7a:115c:a1e0::/48`）。
pub fn is_tailscale_ip(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            o[0] == 100 && (64..=127).contains(&o[1])
        }
        IpAddr::V6(v6) => {
            let seg = v6.segments();
            seg[0] == 0xfd7a && seg[1] == 0x115c && seg[2] == 0xa1e0
        }
    }
}

/// 判断 IP 是否属于物理局域网或本机内网地址（排除 Tailscale）。
pub fn is_lan_ip(ip: IpAddr) -> bool {
    let ip = ip.to_canonical();
    if is_tailscale_ip(ip) {
        return false;
    }
    match ip {
        IpAddr::V4(v4) => v4.is_private() || v4.is_loopback() || v4.is_link_local(),
        IpAddr::V6(v6) => {
            v6.is_loopback()
                || (v6.segments()[0] & 0xfe00) == 0xfc00
                || v6.is_unicast_link_local()
        }
    }
}

/// 按对端 SocketAddr 识别物理链路类别。
pub fn classify_peer(addr: SocketAddr) -> PathKind {
    let ip = addr.ip().to_canonical();
    if is_tailscale_ip(ip) {
        PathKind::Tailscale
    } else if is_lan_ip(ip) {
        PathKind::Lan
    } else {
        PathKind::P2p
    }
}

/// 查询系统路由表或活动接口判断本机当前是否存在 Tailscale 隧道路由（无实际 UDP 发包）。
pub(crate) fn has_tailscale_route() -> bool {
    route_ip(TAILSCALE_V4).is_some_and(is_tailscale_ip)
        || route_ip(TAILSCALE_V6).is_some_and(is_tailscale_ip)
        || interfaces::enumerate_sync().is_some_and(|ifaces| {
            ifaces
                .iter()
                .any(|i| i.is_oper_up() && is_tailscale_ip(i.ip().to_canonical()))
        })
}

/// 判断本机是否存在多个物理局域网私网 IPv4 子网（例如网线 + Wi-Fi 热点 / USB 共享网络）。
pub(super) fn has_multi_lan_subnets() -> bool {
    interfaces::enumerate_sync().is_some_and(|ifaces| interfaces::has_multi_lan_subnets(&ifaces))
}

pub(super) fn is_private_lan_v4(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(v4) => {
            v4.is_private()
                && !v4.is_loopback()
                && !v4.is_link_local()
                && !crate::nic::is_fake_ip(IpAddr::V4(v4))
        }
        IpAddr::V6(_) => false,
    }
}

/// 枚举本机可用于直接连接的局域网与 Tailscale 地址（`ip:port` 字符串，按局域网 IPv4 → Tailscale 排序并去重）。
pub fn local_direct_addrs(port: u16) -> Vec<String> {
    if port == 0 {
        return Vec::new();
    }
    let mut addrs = Vec::new();
    if let Some(ifaces) = interfaces::enumerate_sync() {
        for a in interfaces::private_lan_v4s(&ifaces, port, 8) {
            if !addrs.contains(&a) {
                addrs.push(a);
            }
        }
        for iface in ifaces.into_iter().filter(|i| i.is_oper_up() && i.is_p2p()) {
            let ip = iface.ip().to_canonical();
            if is_tailscale_ip(ip) {
                let addr = SocketAddr::new(ip, port);
                if !addrs.contains(&addr) {
                    addrs.push(addr);
                }
            }
        }
    }
    if let Some(IpAddr::V4(v4)) = route_ip(TAILSCALE_V4)
        && is_tailscale_ip(IpAddr::V4(v4))
    {
        let a = SocketAddr::new(IpAddr::V4(v4), port);
        if !addrs.contains(&a) {
            addrs.push(a);
        }
    }
    if let Some(IpAddr::V6(v6)) = route_ip(TAILSCALE_V6)
        && is_tailscale_ip(IpAddr::V6(v6))
    {
        let a = SocketAddr::new(IpAddr::V6(v6), port);
        if !addrs.contains(&a) {
            addrs.push(a);
        }
    }
    addrs.into_iter().map(|a| a.to_string()).collect()
}

/// 候选地址收集结果（附带 NAT 诊断信号以加速阶段 2 生日悖论触发）
#[derive(Debug, Clone)]
pub(crate) struct Gathered {
    pub addrs: Vec<SocketAddr>,
    pub hard_symmetric: bool,
    interfaces: Vec<if_addrs::Interface>,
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
/// 2. 经 UPnP IGD 映射的 Full Cone 公网 IPv4、中转服务器观测地址、物理局域网私网 IPv4、多线国内 STUN 反射 IPv4；
/// 3. Tailscale Mesh 路由出口（兼容 Android 11+ SELinux 与代理 TUN 绑定时的独立 mesh 端口）、默认路由出口与物理局域网网卡；
/// 4. 顺序对称型 NAT 端口步长预测与多出口 IP 池邻近地址预测（仅在检测到对应 NAT 规律时附加）。
pub(crate) async fn candidates(
    endpoint: &Endpoint,
    punch: &Punch,
    relay: &Connection,
    observed: SocketAddr,
    round: u32,
    mesh_port: Option<u16>,
) -> Gathered {
    let observed = canonical(observed);
    let Ok(local) = endpoint.local_addr() else {
        return Gathered {
            addrs: vec![observed],
            hard_symmetric: false,
            interfaces: Vec::new(),
        };
    };
    let relay_addr = canonical(relay.remote_address());
    let is_loopback = relay_addr.ip().is_loopback() || observed.ip().is_loopback();

    let bound = !local.ip().is_unspecified();
    let upnp_allowed = !is_loopback && (!bound || is_private_lan_v4(local.ip()));
    let upnp_addr = if upnp_allowed {
        upnp::cached_map_udp_refresh(local.port(), round > 1)
    } else {
        None
    };
    // 首轮复用后台预热 STUN 缓存（0ms）；重试轮次（round > 1）强制刷新 STUN，及时捕获切网/NAT 变化/新 IPv6。
    let (stun_res, ifaces) = if is_loopback {
        (
            stun::ProbeResult::default(),
            interfaces::enumerate().await,
        )
    } else {
        tokio::join!(
            stun::probe_with_refresh(punch, endpoint, observed, relay_addr, round > 1),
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

    // Reserve space for actual local interfaces even when many public addresses are offered.
    if bound {
        push_unique(local);
    } else if let Some(ifaces) = &ifaces {
        for lan in interfaces::private_lan_v4s(ifaces, local.port(), 2) {
            push_unique(lan);
        }
    }

    // 1. 公网 IPv6 最高优先级（无 NAT，跨运营商也能秒通；同时兜底物理网卡直采以防 TUN 遮蔽 route_ip）
    for a in &stun_res.public_v6 {
        push_unique(*a);
    }
    if local.is_ipv6() && !is_loopback {
        if let Some(ifaces) = &ifaces {
            for v6 in interfaces::global_v6s(ifaces, local.port(), 2) {
                push_unique(v6);
            }
        }
        if !bound
            && let Some(IpAddr::V6(v6)) = route_ip_physical(PUBLIC_V6)
            && stun::is_global_v6(v6)
        {
            push_unique(SocketAddr::new(IpAddr::V6(v6), local.port()));
        }
    }
    if let SocketAddr::V6(v6) = observed
        && stun::is_global_v6(*v6.ip())
    {
        push_unique(observed);
    }

    // 2. UPnP Full Cone 映射 + 物理局域网私网 IPv4 保底槽位（最多 2 个，防被挤出）+ 国内多线 STUN 反射 IPv4 + 中转观测地址。
    // 若中转走代理导致 observed 与 STUN 真实宽带出口不在同一 /16，优先将局域网与 STUN 真实公网 IPv4 排在前面！
    if let Some(mapped) = upnp_addr {
        push_unique(mapped);
    }
    let observed_looks_proxied = matches!(observed.ip(), IpAddr::V4(o4) if !stun_res.public_v4.is_empty()
        && stun_res.public_v4.iter().all(|s| match s.ip() {
            IpAddr::V4(s4) => s4.octets()[0] != o4.octets()[0] || s4.octets()[1] != o4.octets()[1],
            _ => false,
        }));
    if !observed_looks_proxied {
        push_unique(observed);
    }
    for a in &stun_res.public_v4 {
        push_unique(*a);
    }
    if observed_looks_proxied {
        push_unique(observed);
    }

    // 3. Tailscale Mesh 与次物理局域网（多网卡热点/USB 共享）地址：
    //    主 socket 绑定单一默认网关物理网卡时，经未绑定系统路由的辅助 `mesh_port` 承接 Tailscale 及次网段局域网直连。
    let ts_port = if punch.bypasses_system_route() || bound {
        mesh_port
    } else {
        Some(local.port())
    };
    if let Some(ts_port) = ts_port
        && ts_port != 0
        && !is_loopback
    {
        if let Some(IpAddr::V4(v4)) = route_ip(TAILSCALE_V4)
            && is_tailscale_ip(IpAddr::V4(v4))
        {
            push_unique(SocketAddr::new(IpAddr::V4(v4), ts_port));
        }
        if (local.is_ipv6() || mesh_port.is_some())
            && let Some(IpAddr::V6(v6)) = route_ip(TAILSCALE_V6)
            && is_tailscale_ip(IpAddr::V6(v6))
        {
            push_unique(SocketAddr::new(IpAddr::V6(v6), ts_port));
        }
        if let Some(ifaces) = &ifaces {
            for iface in ifaces.iter().filter(|i| i.is_oper_up()) {
                let ip = iface.ip().to_canonical();
                if is_tailscale_ip(ip) && (ip.is_ipv4() || local.is_ipv6() || mesh_port.is_some()) {
                    push_unique(SocketAddr::new(ip, ts_port));
                }
            }
        }
        if (punch.bypasses_system_route() || bound)
            && let Some(mp) = mesh_port
            && let Some(ifaces) = &ifaces
        {
            let primary_ip = if bound {
                Some(local.ip())
            } else {
                route_ip_physical(PUBLIC_V4)
            };
            for lan in interfaces::secondary_lan_v4s(ifaces, primary_ip, mp, 2) {
                push_unique(lan);
            }
        }
    }

    // 4. 底层物理路由出口地址（Android 下经 android_setsocknetwork 绕过 VPN TUN 恢复真实 Wi-Fi LAN & 5G IPv6）
    if !bound {
        for to in [relay_addr, PUBLIC_V4, PUBLIC_V6] {
            if to.is_ipv6() && local.is_ipv4() {
                continue;
            }
            if let Some(ip) = route_ip_physical(to) {
                push_unique(SocketAddr::new(ip, local.port()));
            }
        }
    }

    // 5. 活动网卡补全（为 NAT 预测候选保留少量槽位，同时优先保留公网 IPv6 / Tailscale / 物理 LAN）
    let reserve = stun_res.predicted_v4.len().min(12);
    out.truncate(MAX_DIRECT_ADDRS.saturating_sub(reserve));
    if !bound && let Some(ifaces) = &ifaces {
        interfaces::append_with_reserve(&mut out, local, round, ifaces, reserve);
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
        interfaces: ifaces.unwrap_or_default(),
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

/// 绕过 VPN / 代理 TUN 询问物理网络出口 IP（Android 下绑定物理 Wi-Fi/蜂窝网络句柄），
/// 避免开启 Clash/sing-box VPN 时误取到 `172.19.0.1` 而丢掉真实局域网 IPv4 和公网 IPv6。
pub(super) fn route_ip_physical(to: SocketAddr) -> Option<IpAddr> {
    let bind: SocketAddr = if to.is_ipv4() {
        (Ipv4Addr::UNSPECIFIED, 0).into()
    } else {
        (Ipv6Addr::UNSPECIFIED, 0).into()
    };
    let s = std::net::UdpSocket::bind(bind).ok()?;
    #[cfg(target_os = "android")]
    crate::udp::bind_socket_to_android_physical(&s);
    s.connect(to).ok()?;
    let ip = s.local_addr().ok()?.ip();
    usable_ip(ip).then_some(ip)
}

/// 可用的单播地址。排除未指定/组播/广播/IPv6 链路本地，以及所有代理 TUN 常用的 Fake-IP 网段（198.18.0.0/15、28.0.0.0/8 等）。
pub(crate) fn usable_ip(ip: IpAddr) -> bool {
    if crate::nic::is_fake_ip(ip) {
        return false;
    }
    match ip {
        IpAddr::V4(ip) => !(ip.is_unspecified() || ip.is_multicast() || ip.is_broadcast()),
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
    usable_with_mesh(theirs, endpoint, None)
}

pub(crate) fn usable_with_mesh(
    theirs: &[SocketAddr],
    endpoint: &Endpoint,
    mesh: Option<&Endpoint>,
) -> Vec<SocketAddr> {
    let Ok(local) = endpoint.local_addr() else {
        return Vec::new();
    };
    let mesh_v6 = mesh
        .and_then(|ep| ep.local_addr().ok())
        .is_some_and(|a| a.is_ipv6());
    let mut seen = BTreeSet::new();
    theirs
        .iter()
        .take(MAX_DIRECT_ADDRS)
        .map(|a| canonical(*a))
        .filter(|a| {
            a.port() != 0
                && (a.is_ipv4() || local.is_ipv6() || (mesh_v6 && is_tailscale_ip(a.ip())))
        })
        .filter(|a| usable_ip(a.ip()))
        .filter(|a| seen.insert(*a))
        .collect()
}

/// 后台异步预热 STUN 与 UPnP 映射缓存（控制端连上中转与发起会话时复用，消除首轮打洞冷启动阻塞）
pub(crate) fn spawn_prefetch(punch: Punch, endpoint: Endpoint, relay_addr: SocketAddr) {
    if relay_addr.ip().is_loopback() {
        return;
    }
    if let Ok(local) = endpoint.local_addr()
        && (local.ip().is_unspecified() || is_private_lan_v4(local.ip()))
        && local.port() != 0
    {
        upnp::spawn_prefetch(local.port());
    }
    stun::spawn_prefetch(punch, endpoint, relay_addr);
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

    #[test]
    fn topology_classification_handles_lan_tailscale_and_p2p() {
        assert_eq!(
            classify_peer("192.168.1.25:4434".parse().unwrap()),
            PathKind::Lan
        );
        assert_eq!(
            classify_peer("10.0.0.5:4434".parse().unwrap()),
            PathKind::Lan
        );
        assert_eq!(
            classify_peer("100.88.12.34:4434".parse().unwrap()),
            PathKind::Tailscale
        );
        assert_eq!(
            classify_peer("[fd7a:115c:a1e0::12]:4434".parse().unwrap()),
            PathKind::Tailscale
        );
        assert_eq!(
            classify_peer("203.0.113.5:5000".parse().unwrap()),
            PathKind::P2p
        );
        assert!(!is_lan_ip("100.88.12.34".parse().unwrap()));
        assert!(!is_tailscale_ip("192.168.1.2".parse().unwrap()));
    }
}
