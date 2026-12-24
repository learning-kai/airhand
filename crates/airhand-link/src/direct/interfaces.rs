//! 用活动网卡补全直连候选。系统访问中转或公网时选择的出口可能全在 VPN 上。

use std::collections::{BTreeMap, BTreeSet};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use airhand_proto::session::MAX_DIRECT_ADDRS;
use if_addrs::{IfAddr, IfOperStatus, Ifv4Addr, Ifv6Addr, Interface};
use tracing::debug;

fn synthesize_android_interfaces(addrs: &[crate::udp::AndroidLinkAddr]) -> Vec<Interface> {
    addrs
        .iter()
        .map(|entry| {
            let addr = match entry.ip.to_canonical() {
                IpAddr::V4(ip) => {
                    let prefix = entry.prefix_len.min(32);
                    let mask = if prefix == 0 {
                        0u32
                    } else {
                        !0u32 << (32 - prefix)
                    };
                    IfAddr::V4(Ifv4Addr {
                        ip,
                        netmask: Ipv4Addr::from(mask),
                        prefixlen: prefix,
                        broadcast: None,
                    })
                }
                IpAddr::V6(ip) => {
                    let prefix = entry.prefix_len.min(128);
                    let mask = if prefix == 0 {
                        0u128
                    } else {
                        !0u128 << (128 - prefix)
                    };
                    IfAddr::V6(Ifv6Addr {
                        ip,
                        netmask: Ipv6Addr::from(mask),
                        prefixlen: prefix,
                        broadcast: None,
                    })
                }
            };
            Interface {
                name: entry.name.clone(),
                addr,
                index: None,
                oper_status: IfOperStatus::Up,
                is_p2p: entry.is_p2p,
                #[cfg(windows)]
                adapter_name: entry.name.clone(),
            }
        })
        .collect()
}

/// 同步枚举本机活动网卡，并自动合并 Android `LinkProperties` 注入的地址（解决 Android 11+ SELinux 禁止 `getifaddrs` 导致局域网直连、IPv6 与 UPnP 失效的问题）。
pub(crate) fn enumerate_sync() -> Option<Vec<Interface>> {
    let mut interfaces = match if_addrs::get_if_addrs() {
        Ok(list) => list,
        Err(e) => {
            debug!(%e, "couldn't enumerate network interfaces for the direct path");
            Vec::new()
        }
    };
    let injected = crate::udp::android_link_addrs();
    if !injected.is_empty() {
        let mut seen: BTreeSet<(IpAddr, bool)> = interfaces
            .iter()
            .map(|i| (i.ip().to_canonical(), i.is_p2p()))
            .collect();
        for synth in synthesize_android_interfaces(&injected) {
            if seen.insert((synth.ip().to_canonical(), synth.is_p2p())) {
                interfaces.push(synth);
            }
        }
    }
    if interfaces.is_empty() {
        None
    } else {
        Some(interfaces)
    }
}

/// 系统枚举可能阻塞。枚举失败时照样发中转观察到的地址、STUN 反射地址和路由选出的地址。
pub(super) async fn enumerate() -> Option<Vec<Interface>> {
    tokio::task::spawn_blocking(enumerate_sync)
        .await
        .ok()
        .flatten()
}

/// 将枚举到的网卡地址按优先级补进候选列表，并为高优先级预测候选保留 `reserve` 个槽位。
pub(super) fn append_with_reserve(
    out: &mut Vec<SocketAddr>,
    local: SocketAddr,
    round: u32,
    interfaces: &[Interface],
    reserve: usize,
) {
    let mut by_interface: BTreeMap<_, BTreeSet<(u8, SocketAddr)>> = BTreeMap::new();
    for iface in interfaces.iter().filter(|i| i.is_oper_up()) {
        if is_junk_virtual_iface(&iface.name) {
            continue;
        }
        let ip = iface.ip().to_canonical();
        if ip.is_loopback() || !super::usable_ip(ip) || (ip.is_ipv6() && local.is_ipv4()) {
            continue;
        }
        let tier = ip_tier(ip);
        // Tailscale / WireGuard / ZeroTier 等 P2P 组网虚拟网卡权重等同物理网卡
        let deprioritize_p2p = iface.is_p2p() && !is_mesh_vpn_iface(&iface.name) && tier != 2;
        by_interface
            .entry((deprioritize_p2p, &iface.name))
            .or_default()
            .insert((tier, SocketAddr::new(ip, local.port())));
    }

    // 优先确保公网 IPv6（tier 0）和公网 IPv4（tier 1）排在最前，随后每块网卡轮流取一个地址，
    // 再取第二个；同层里物理网卡与 Mesh VPN（Tailscale 等）优先于普通隧道。
    let mut extra = Vec::new();
    for ((deprioritize_p2p, _), addrs) in by_interface {
        for (ordinal, (tier, addr)) in addrs.into_iter().enumerate() {
            // 公网 IPv6 / 公网 IPv4 无条件前置；其余地址按网卡轮转避免单块多 IP 虚拟网卡占满名额
            let bucket = if tier <= 1 { 0u8 } else { 1u8 };
            extra.push((bucket, ordinal, tier, deprioritize_p2p, addr));
        }
    }
    extra.sort_unstable();
    let mut seen: BTreeSet<_> = out.iter().copied().collect();
    extra.retain(|(_, _, _, _, addr)| seen.insert(*addr));

    let cap = MAX_DIRECT_ADDRS.saturating_sub(reserve);
    let room = cap.saturating_sub(out.len());
    if room == 0 {
        return;
    }
    if extra.len() > room {
        let skip = u64::from(round.saturating_sub(1)) * room as u64 % extra.len() as u64;
        extra.rotate_left(skip as usize);
    }
    out.extend(extra.into_iter().take(room).map(|(_, _, _, _, addr)| addr));
}

#[cfg(test)]
fn append(out: &mut Vec<SocketAddr>, local: SocketAddr, round: u32, interfaces: &[Interface]) {
    append_with_reserve(out, local, round, interfaces, 0);
}

/// 提取物理网卡上的 RFC 1918 私网 IPv4 地址（排除 P2P VPN 与代理/容器虚拟网卡），用于候选槽位保底
pub(super) fn private_lan_v4s(
    interfaces: &[Interface],
    port: u16,
    limit: usize,
) -> Vec<SocketAddr> {
    let mut out = Vec::new();
    if port == 0 || limit == 0 {
        return out;
    }
    let mut seen = BTreeSet::new();
    for iface in interfaces.iter().filter(|i| i.is_oper_up()) {
        if !physical_lan_interface(iface) {
            continue;
        }
        if let IpAddr::V4(v4) = iface.ip().to_canonical()
            && v4.is_private()
            && super::usable_ip(IpAddr::V4(v4))
        {
            let addr = SocketAddr::new(IpAddr::V4(v4), port);
            if seen.insert(addr) {
                out.push(addr);
                if out.len() >= limit {
                    break;
                }
            }
        }
    }
    out
}

/// 提取物理网卡上的公网单播 IPv6 地址（`2000::/3`，排除代理 TUN 与容器/虚拟机网卡），
/// 确保 Windows/macOS 在 Clash/Mihomo TUN 接管默认路由时仍能优先通告真实公网 IPv6。
pub(super) fn global_v6s(
    interfaces: &[Interface],
    port: u16,
    limit: usize,
) -> Vec<SocketAddr> {
    let mut out = Vec::new();
    if port == 0 || limit == 0 {
        return out;
    }
    let mut seen = BTreeSet::new();
    for iface in interfaces.iter().filter(|i| i.is_oper_up()) {
        if !physical_lan_interface(iface) {
            continue;
        }
        if let IpAddr::V6(v6) = iface.ip().to_canonical()
            && super::stun::is_global_v6(v6)
            && super::usable_ip(IpAddr::V6(v6))
        {
            let addr = SocketAddr::new(IpAddr::V6(v6), port);
            if seen.insert(addr) {
                out.push(addr);
                if out.len() >= limit {
                    break;
                }
            }
        }
    }
    out
}

/// 判断本机是否存在多个不同物理局域网私网 IPv4 子网（例如同时插网线 + 开 Wi-Fi 热点 / USB 共享），
/// 此时主 socket 若被 `IP_UNICAST_IF` 绑在单一默认网关物理网卡上，需启用未绑定的系统路由辅助 socket 承接次网段局域网直连。
pub(super) fn has_multi_lan_subnets(interfaces: &[Interface]) -> bool {
    let mut subnets = BTreeSet::new();
    for iface in interfaces.iter().filter(|i| i.is_oper_up()) {
        if !physical_lan_interface(iface) {
            continue;
        }
        if let IpAddr::V4(v4) = iface.ip().to_canonical()
            && v4.is_private()
            && !v4.is_loopback()
            && !v4.is_link_local()
            && super::usable_ip(IpAddr::V4(v4))
        {
            let o = v4.octets();
            subnets.insert([o[0], o[1], o[2]]);
            if subnets.len() >= 2 {
                return true;
            }
        }
    }
    false
}

/// 提取除 `primary_ip` 之外的其他物理局域网私网 IPv4 地址（配合未绑定辅助 `mesh_port` 实现多网卡局域网零中转直连）。
pub(super) fn secondary_lan_v4s(
    interfaces: &[Interface],
    primary_ip: Option<IpAddr>,
    port: u16,
    limit: usize,
) -> Vec<SocketAddr> {
    let mut out = Vec::new();
    if port == 0 || limit == 0 {
        return out;
    }
    let primary_v4 = primary_ip.and_then(|ip| match ip.to_canonical() {
        IpAddr::V4(v4) => Some(v4),
        _ => None,
    });
    let mut seen = BTreeSet::new();
    for iface in interfaces.iter().filter(|i| i.is_oper_up()) {
        if !physical_lan_interface(iface) {
            continue;
        }
        if let IpAddr::V4(v4) = iface.ip().to_canonical()
            && v4.is_private()
            && super::usable_ip(IpAddr::V4(v4))
            && primary_v4 != Some(v4)
        {
            let addr = SocketAddr::new(IpAddr::V4(v4), port);
            if seen.insert(addr) {
                out.push(addr);
                if out.len() >= limit {
                    break;
                }
            }
        }
    }
    out
}

fn physical_lan_interface(iface: &Interface) -> bool {
    !iface.is_p2p() && !is_mesh_vpn_iface(&iface.name) && !is_junk_virtual_iface(&iface.name)
}

/// Match only addresses advertised by this peer, using interfaces the session socket can use.
pub(super) fn on_link_peers(
    interfaces: &[Interface],
    bound_ip: IpAddr,
    peers: &[SocketAddr],
) -> Vec<SocketAddr> {
    let bound_ip = bound_ip.to_canonical();
    peers.iter().copied()
        .filter(|peer| is_on_link(interfaces, bound_ip, peer.ip()))
        .collect()
}

fn is_on_link(interfaces: &[Interface], bound_ip: IpAddr, ip: IpAddr) -> bool {
    let ip = ip.to_canonical();
    !super::is_tailscale_ip(ip)
        && !interfaces.iter().any(|i| i.ip().to_canonical() == ip)
        && interfaces.iter().any(|i| {
            physical_lan_interface(i)
                && (bound_ip.is_unspecified() || bound_ip == i.ip().to_canonical())
                && crate::nic::on_link_prefix(i, ip).is_some()
        })
}

/// Classify the authenticated connection, including on-link globally scoped IPv6.
pub(super) fn connected_kind(interfaces: &[Interface], conn: &quinn::Connection) -> super::PathKind {
    let peer = super::canonical(conn.remote_address());
    let local = conn.local_ip().map(|ip| ip.to_canonical());
    if is_on_link(interfaces, local.unwrap_or(IpAddr::V6(std::net::Ipv6Addr::UNSPECIFIED)), peer.ip()) {
        super::PathKind::Lan
    } else {
        super::classify_peer(peer)
    }
}

/// 地址优先级：公网 IPv6 > 公网 IPv4 > Tailscale/CGNAT Mesh > 局域网 IPv4 > ULA IPv6
fn ip_tier(ip: IpAddr) -> u8 {
    match ip {
        IpAddr::V6(v6) if super::stun::is_global_v6(v6) => 0,
        IpAddr::V4(_) if super::stun::is_public_v4(ip) => 1,
        IpAddr::V4(v4) if is_cgnat_mesh(v4) => 2,
        IpAddr::V4(_) => 3,
        IpAddr::V6(_) => 4,
    }
}

fn is_cgnat_mesh(ip: std::net::Ipv4Addr) -> bool {
    let o = ip.octets();
    o[0] == 100 && (64..=127).contains(&o[1])
}

fn is_mesh_vpn_iface(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    ["tailscale", "wireguard", "zerotier", "easytier", "headscale"]
        .iter()
        .any(|k| lower.contains(k))
}

/// 过滤代理 TUN（Clash/Mihomo/Sing-box/Wintun/Surge/utun 等）和容器/虚拟机桥接网卡，避免浪费直连候选槽位
pub(crate) fn is_junk_virtual_iface(name: &str) -> bool {
    if is_mesh_vpn_iface(name) {
        return false;
    }
    if crate::nic::is_tun_proxy_name(name) || crate::nic::is_container_or_virtual_name(name) {
        return true;
    }
    let lower = name.to_ascii_lowercase();
    const EXTRA_JUNK: &[&str] = &[
        "awdl",
        "llw",
        "anpi",
        "teredo",
        "isatap",
        "default switch",
        "cni0",
        "flannel",
        "calico",
    ];
    EXTRA_JUNK.iter().any(|k| lower.contains(k))
}

#[cfg(test)]
mod tests {
    use super::*;
    use if_addrs::{IfAddr, IfOperStatus, Ifv4Addr, Ifv6Addr};
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

    fn iface(name: &str, ip: &str) -> Interface {
        let addr = match ip.parse().unwrap() {
            IpAddr::V4(ip) => IfAddr::V4(Ifv4Addr {
                ip,
                netmask: Ipv4Addr::UNSPECIFIED,
                prefixlen: 0,
                broadcast: None,
            }),
            IpAddr::V6(ip) => IfAddr::V6(Ifv6Addr {
                ip,
                netmask: Ipv6Addr::UNSPECIFIED,
                prefixlen: 0,
                broadcast: None,
            }),
        };
        Interface {
            name: name.to_owned(),
            addr,
            index: None,
            oper_status: IfOperStatus::Up,
            is_p2p: false,
            #[cfg(windows)]
            adapter_name: name.to_owned(),
        }
    }

    #[test]
    fn only_advertised_peers_on_an_active_physical_prefix_get_a_head_start() {
        let mut wifi = iface("Wi-Fi", "192.0.2.10");
        if let IfAddr::V4(ref mut a) = wifi.addr {
            a.prefixlen = 24;
        }
        let mut ethernet = iface("Ethernet", "2001:db8:1::1");
        if let IfAddr::V6(ref mut a) = ethernet.addr {
            a.prefixlen = 64;
        }
        let mut virtual_nic = iface("VMware", "198.51.100.1");
        if let IfAddr::V4(ref mut a) = virtual_nic.addr {
            a.prefixlen = 24;
        }
        let interfaces = [wifi.clone(), ethernet, virtual_nic];
        let peers = ["192.0.2.8:80", "[2001:db8:1::7]:80", "198.51.100.5:80",
            "[2001:db8:2::2]:80", "192.0.2.10:80", "192.0.2.255:80", "192.0.2.0:80"]
            .map(|s| s.parse::<SocketAddr>().unwrap());
        let any = IpAddr::V6(Ipv6Addr::UNSPECIFIED);
        assert_eq!(on_link_peers(&interfaces, any, &peers), peers[..2]);
        assert_eq!(on_link_peers(&interfaces, wifi.ip(), &peers), peers[..1]);
        for name in ["Tailscale", "utun2", "docker0"] {
            wifi.name = name.to_owned();
            assert!(on_link_peers(&[wifi.clone()], any, &peers).is_empty());
        }
        wifi.name = "Wi-Fi".to_owned();
        wifi.oper_status = IfOperStatus::Down;
        assert!(on_link_peers(&[wifi], any, &peers).is_empty());
        assert!(on_link_peers(&[iface("Ethernet", "192.0.2.1")], any, &peers).is_empty());
    }

    #[test]
    fn a_vpn_default_route_still_offers_the_other_lan_interfaces() {
        let observed = "203.0.113.10:43000".parse().unwrap();
        let vpn = "10.8.0.2:5000".parse().unwrap();
        let mut out = vec![observed, vpn];
        let mut tunnel = iface("vpn", "10.8.0.2");
        tunnel.is_p2p = true;
        let interfaces = [
            tunnel,
            iface("ethernet", "192.168.50.4"),
            iface("ethernet", "::ffff:192.168.50.4"),
            iface("wifi", "fd00::4"),
            iface("wan", "203.0.113.10"),
        ];
        append(&mut out, "[::]:5000".parse().unwrap(), 1, &interfaces);
        assert_eq!(out[..2], [observed, vpn]);
        assert_eq!(out.len(), 5);
        for a in ["192.168.50.4:5000", "[fd00::4]:5000", "203.0.113.10:5000"] {
            assert!(out.contains(&a.parse().unwrap()));
        }
    }

    #[test]
    fn filters_inactive_interfaces_and_unusable_addresses_for_the_socket() {
        let mut down = iface("offline", "192.168.1.4");
        down.oper_status = IfOperStatus::Down;
        let mut interfaces = vec![down];
        for ip in [
            "0.0.0.0",
            "127.0.0.1",
            "224.0.0.1",
            "255.255.255.255",
            "::",
            "::1",
            "ff02::1",
            "fe80::1",
            "198.18.0.1",
            "169.254.1.2",
            "fd00::2",
        ] {
            interfaces.push(iface("ethernet", ip));
        }
        let mut out = Vec::new();
        append(&mut out, "0.0.0.0:5000".parse().unwrap(), 1, &interfaces);
        let v4 = "169.254.1.2:5000".parse().unwrap();
        assert_eq!(out, [v4]);
        out.clear();
        append(&mut out, "[::]:5000".parse().unwrap(), 1, &interfaces);
        assert_eq!(out, [v4, "[fd00::2]:5000".parse().unwrap()]);
    }

    #[test]
    fn prioritizes_global_ipv6_and_skips_proxy_and_container_nics() {
        let mut ts = iface("Tailscale", "100.76.1.2");
        ts.is_p2p = true;
        let interfaces = [
            iface("Clash", "198.18.0.1"),
            iface("Mihomo", "198.19.0.1"),
            iface("docker0", "172.17.0.1"),
            iface("vEthernet (WSL)", "172.24.0.1"),
            iface("ethernet", "192.168.1.10"),
            iface("wifi", "2001:db8::99"),
            ts,
        ];
        let mut out = Vec::new();
        append(&mut out, "[::]:5000".parse().unwrap(), 1, &interfaces);
        assert_eq!(out.len(), 3);
        // 公网 IPv6 排第一，随后 Tailscale 和局域网 IPv4，代理/容器网卡被彻底剔除
        assert_eq!(out[0], "[2001:db8::99]:5000".parse().unwrap());
        assert!(out.contains(&"100.76.1.2:5000".parse().unwrap()));
        assert!(out.contains(&"192.168.1.10:5000".parse().unwrap()));
    }

    #[test]
    fn retries_rotate_overflow_without_filling_the_first_offer_with_aliases() {
        let overflow_count = MAX_DIRECT_ADDRS + 8;
        let mut interfaces: Vec<_> = (1..=overflow_count)
            .map(|n| iface("virtual", &format!("10.0.0.{n}")))
            .collect();
        let lan = "192.168.1.4:5000".parse().unwrap();
        interfaces.push(iface("ethernet", "192.168.1.4"));
        let observed = "203.0.113.7:45000".parse().unwrap();
        let route = "10.8.0.1:5000".parse().unwrap();
        let mut offered = BTreeSet::new();
        for round in 1..=3 {
            let mut out = vec![observed, route];
            append(&mut out, "[::]:5000".parse().unwrap(), round, &interfaces);
            assert_eq!(out.len(), MAX_DIRECT_ADDRS);
            assert_eq!(out[..2], [observed, route]);
            if round == 1 {
                assert!(out.contains(&lan));
            }
            offered.extend(out);
            interfaces.reverse();
        }
        assert_eq!(offered.len(), interfaces.len() + 2);
    }

    #[test]
    fn synthesized_android_link_addrs_enable_on_link_and_global_v6() {
        let injected = vec![
            crate::udp::AndroidLinkAddr {
                ip: "192.168.50.42".parse().unwrap(),
                prefix_len: 24,
                is_p2p: false,
                name: "wlan0".into(),
            },
            crate::udp::AndroidLinkAddr {
                ip: "2409:8a00:1234::88".parse().unwrap(),
                prefix_len: 64,
                is_p2p: false,
                name: "wlan0".into(),
            },
            crate::udp::AndroidLinkAddr {
                ip: "100.88.1.9".parse().unwrap(),
                prefix_len: 32,
                is_p2p: true,
                name: "tailscale0".into(),
            },
        ];
        let ifaces = synthesize_android_interfaces(&injected);
        let lans = private_lan_v4s(&ifaces, 5000, 4);
        assert_eq!(lans, vec!["192.168.50.42:5000".parse().unwrap()]);
        let v6s = global_v6s(&ifaces, 5000, 4);
        assert_eq!(v6s, vec!["[2409:8a00:1234::88]:5000".parse().unwrap()]);
        let peer_lan: SocketAddr = "192.168.50.9:5000".parse().unwrap();
        let peer_wan: SocketAddr = "203.0.113.5:5000".parse().unwrap();
        assert_eq!(
            on_link_peers(&ifaces, IpAddr::V6(Ipv6Addr::UNSPECIFIED), &[peer_lan, peer_wan]),
            vec![peer_lan]
        );
    }
}
