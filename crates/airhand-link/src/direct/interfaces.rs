//! 用活动网卡补全直连候选。系统访问中转或公网时选择的出口可能全在 VPN 上。

use std::collections::{BTreeMap, BTreeSet};
use std::net::{IpAddr, SocketAddr};

use airhand_proto::session::MAX_DIRECT_ADDRS;
use if_addrs::Interface;
use tracing::debug;

/// 系统枚举可能阻塞。枚举失败时照样发中转观察到的地址、STUN 反射地址和路由选出的地址。
pub(super) async fn enumerate() -> Option<Vec<Interface>> {
    let interfaces = tokio::task::spawn_blocking(if_addrs::get_if_addrs)
        .await
        .map_err(std::io::Error::other)
        .and_then(|r| r);
    match interfaces {
        Ok(interfaces) => Some(interfaces),
        Err(e) => {
            debug!(%e, "couldn't enumerate network interfaces for the direct path");
            None
        }
    }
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
        if iface.is_p2p() || is_junk_virtual_iface(&iface.name) {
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
fn is_junk_virtual_iface(name: &str) -> bool {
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
}
