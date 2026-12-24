//! 物理网卡自动选择与全局代理 TUN 绕行（T3）。
//!
//! 根因：Clash / Mihomo / sing-box / v2rayN 等工具开启 TUN 模式后，会创建 Wintun / utun 虚拟网卡
//! 并写入高优先级默认路由（常配合 `198.18.0.0/15` Fake-IP）。若 UDP socket 仅绑定 `0.0.0.0:0` 而未通过
//! `IP_UNICAST_IF` 显式绑定真实物理网卡，QUIC 中转、STUN 探测与直连发包都会被劫持进代理 TUN，
//! 导致直连失败、高延迟或完全不可达。
//!
//! 方案：
//! 1. 自动识别活动 TUN/代理虚拟网卡与 `198.18.0.0/15` Fake-IP 网段；
//! 2. 枚举带默认网关的真实物理网卡（排除 TUN/TAP/Wintun/容器/虚拟机网卡与 `198.18.0.0/15`），
//!    按路由 metric 优先选择有线/Wi-Fi 物理网卡；
//! 3. 当系统 DNS 返回 Fake-IP（`198.18.0.0/15`）时，通过物理网卡直连公共 DNS 解析真实中转 IP，
//!    并按「物理网卡优先 + 默认路由兜底」组织候选地址，同时保留用户手动 `network_interface` 覆盖；
//! 4. 输出 [`TunProxyInfo`]（含检测到的 TUN 网卡名、是否命中 Fake-IP、绕行物理网卡与 DIRECT 规则建议）供界面与日志提示。

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::Duration;

use if_addrs::Interface;
use serde::{Deserialize, Serialize};
use tracing::debug;

use crate::udp::InterfaceRoute;

/// 检测到的代理 TUN 信息与用户配置建议
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TunProxyInfo {
    /// 检测到的 TUN / 代理虚拟网卡名称（如 "Clash" / "Mihomo" / "utun3"）
    pub tun_nic: String,
    /// 是否检测到 Fake-IP 网段（198.18.0.0/15）
    pub fake_ip: bool,
    /// 自动选中用于绕行的物理网卡名称
    pub bypass_nic: Option<String>,
    /// 推荐添加到代理工具的 DIRECT 规则
    pub direct_rules: Vec<String>,
}

/// 自动物理网卡选路结果
#[derive(Debug, Clone)]
pub struct PhysicalSelection {
    pub name: String,
    pub v4: Option<InterfaceRoute>,
    pub v6: Option<InterfaceRoute>,
}

/// 全局代理/物理网卡探测快照
#[derive(Debug, Clone)]
pub struct NicDiscovery {
    pub physical: Option<PhysicalSelection>,
    pub tun: Option<TunProxyInfo>,
}

/// 判断 IP 是否位于代理工具广泛使用的 Fake-IP 网段：
/// * IPv4：`198.18.0.0/15`（Clash / Mihomo / sing-box 默认 Fake-IP 池）与 `28.0.0.0/8`（常见备用 Fake-IP 池）；
/// * IPv6：`fc00::/18`（sing-box / Mihomo 默认 IPv6 Fake-IP `fc00::/18`）。
pub fn is_fake_ip(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(v4) => {
            let [a, b, _, _] = v4.octets();
            (a == 198 && (b == 18 || b == 19)) || a == 28
        }
        IpAddr::V6(v6) => {
            let seg0 = v6.segments()[0];
            // fc00::/18 => 0xfc00..=0xfc00 with top 18 bits matching 1111_1100_0000_0000_00
            seg0 == 0xfc00 && (v6.segments()[1] & 0xc000) == 0
        }
    }
}

/// 按网卡名称判断是否为代理 TUN/TAP/Wintun 网卡
pub fn is_tun_proxy_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    // 排除 Tailscale/WireGuard/ZeroTier 等主动 P2P 组网（除非其本身挂 198.18/15）
    if ["tailscale", "wireguard", "zerotier", "easytier", "headscale"]
        .iter()
        .any(|k| lower.contains(k))
    {
        return false;
    }
    const TUN_KEYWORDS: &[&str] = &[
        "clash",
        "mihomo",
        "flclash",
        "sing-box",
        "singbox",
        "sing-tun",
        "v2ray",
        "xray",
        "nekobox",
        "nekoray",
        "wintun",
        "hiddify",
        "shadowrocket",
        "surge",
        "loon",
        "quantumult",
        "tun0",
        "tun1",
        "tun2",
        "tun3",
        "utun",
        "tap-windows",
        "tap0",
        "meta",
    ];
    TUN_KEYWORDS.iter().any(|k| lower.contains(k)) || lower == "tun" || lower == "tap"
}

/// 容器、虚拟机桥接与非真实物理上网网卡
pub fn is_container_or_virtual_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    const VIRTUAL_KEYWORDS: &[&str] = &[
        "docker",
        "veth",
        "br-",
        "wsl",
        "vboxnet",
        "vmnet",
        "virbr",
        "podman",
        "hyper-v",
        "default switch",
        "cni0",
        "flannel",
        "calico",
        "loopback",
        "teredo",
        "isatap",
        "bluetooth",
        "virtualbox",
        "vmware",
        "npcap",
        "awdl",
        "llw",
        "anpi",
        "bridge",
        "feth",
        "vmenet",
        "gif0",
        "stf0",
    ];
    VIRTUAL_KEYWORDS.iter().any(|k| lower.contains(k)) || lower == "ap1"
}

fn is_usable_unicast(ip: IpAddr) -> bool {
    let ip = ip.to_canonical();
    if is_fake_ip(ip) || ip.is_loopback() || ip.is_unspecified() || ip.is_multicast() {
        return false;
    }
    match ip {
        IpAddr::V4(v4) => !v4.is_link_local() && !v4.is_broadcast(),
        IpAddr::V6(v6) => (v6.segments()[0] & 0xffc0) != 0xfe80,
    }
}

/// 生成给用户的 DIRECT 规则提示
pub fn build_direct_rules(server: &str) -> Vec<String> {
    let host = server
        .rsplit_once(':')
        .map(|(h, _)| h)
        .unwrap_or(server)
        .trim_matches(['[', ']']);
    let mut rules = vec!["PROCESS-NAME,airhand.exe,DIRECT".to_string()];
    if !host.is_empty() {
        if host.parse::<IpAddr>().is_ok() {
            rules.push(format!("IP-CIDR,{host}/32,DIRECT"));
        } else {
            rules.push(format!("DOMAIN,{host},DIRECT"));
        }
    }
    rules.push("IP-CIDR,192.168.0.0/16,DIRECT".to_string());
    rules
}

/// 默认网关信息：接口索引 -> 最小路由 metric
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GatewayMetric {
    pub has_v4_gw: bool,
    pub has_v6_gw: bool,
    pub metric: u32,
}

/// 查询具有默认路由（0.0.0.0/0 或 ::/0）的物理网关接口，并收集带有全局/拆分路由（`0.0.0.0/0`、`0.0.0.0/1`、`128.0.0.0/1`）但无真实网关的自定义名称 TUN 接口索引。
#[cfg(windows)]
fn default_gateway_interfaces() -> (HashMap<u32, GatewayMetric>, std::collections::HashSet<u32>) {
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        FreeMibTable, GetIpForwardTable2, MIB_IPFORWARD_TABLE2,
    };
    use windows_sys::Win32::Networking::WinSock::{AF_INET, AF_INET6, AF_UNSPEC};

    let mut out: HashMap<u32, GatewayMetric> = HashMap::new();
    let mut tun_indices: std::collections::HashSet<u32> = std::collections::HashSet::new();
    let mut table: *mut MIB_IPFORWARD_TABLE2 = std::ptr::null_mut();
    let status = unsafe { GetIpForwardTable2(AF_UNSPEC, &mut table) };
    if status != 0 || table.is_null() {
        return (out, tun_indices);
    }
    unsafe {
        let count = (*table).NumEntries as usize;
        let rows = std::slice::from_raw_parts((*table).Table.as_ptr(), count);
        for row in rows {
            let prefix_len = row.DestinationPrefix.PrefixLength;
            let family = row.DestinationPrefix.Prefix.si_family;
            // Clash / Mihomo / sing-box TUN 常用 0.0.0.0/0 或 0.0.0.0/1 + 128.0.0.0/1 劫持全网流量
            if prefix_len > 1 {
                continue;
            }
            let (is_v4, is_v6, has_nexthop) = if family == AF_INET {
                let nh = Ipv4Addr::from(u32::from_be(row.NextHop.Ipv4.sin_addr.S_un.S_addr));
                (true, false, !nh.is_unspecified())
            } else if family == AF_INET6 {
                let nh = std::net::Ipv6Addr::from(row.NextHop.Ipv6.sin6_addr.u.Byte);
                (false, true, !nh.is_unspecified())
            } else {
                continue;
            };
            if !has_nexthop {
                tun_indices.insert(row.InterfaceIndex);
                continue;
            }
            if prefix_len != 0 {
                // 带网关但写成 /1 的通常是 TUN 虚拟网关（如 198.18.0.2 / 172.19.0.2），也记入疑似 TUN
                tun_indices.insert(row.InterfaceIndex);
                continue;
            }
            let entry = out.entry(row.InterfaceIndex).or_insert(GatewayMetric {
                has_v4_gw: false,
                has_v6_gw: false,
                metric: u32::MAX,
            });
            entry.has_v4_gw |= is_v4;
            entry.has_v6_gw |= is_v6;
            entry.metric = entry.metric.min(row.Metric);
        }
        FreeMibTable(table.cast());
    }
    (out, tun_indices)
}

#[cfg(windows)]
fn windows_v4_default_gateways() -> Vec<(u32, u32, Ipv4Addr)> {
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        FreeMibTable, GetIpForwardTable2, MIB_IPFORWARD_TABLE2,
    };
    use windows_sys::Win32::Networking::WinSock::AF_INET;

    let mut out = Vec::new();
    let mut table: *mut MIB_IPFORWARD_TABLE2 = std::ptr::null_mut();
    let status = unsafe { GetIpForwardTable2(AF_INET, &mut table) };
    if status != 0 || table.is_null() {
        return out;
    }
    unsafe {
        let count = (*table).NumEntries as usize;
        let rows = std::slice::from_raw_parts((*table).Table.as_ptr(), count);
        for row in rows {
            if row.DestinationPrefix.PrefixLength != 0 {
                continue;
            }
            let nh = Ipv4Addr::from(u32::from_be(row.NextHop.Ipv4.sin_addr.S_un.S_addr));
            if nh.is_unspecified() || nh.is_loopback() || is_fake_ip(IpAddr::V4(nh)) {
                continue;
            }
            out.push((row.Metric, row.InterfaceIndex, nh));
        }
        FreeMibTable(table.cast());
    }
    out.sort_unstable_by_key(|&(metric, idx, _)| (metric, idx));
    out
}

/// 枚举真实物理局域网 IPv4 接口及其默认网关 `(local_lan_v4, gateway_v4)`（彻底绕开代理 TUN Fake-IP 与虚拟网卡）。
/// 供 UPnP SSDP 组播接口绑定、RFC 6886 NAT-PMP 与 RFC 6887 PCP 直接向真实家用路由器申请端口映射。
pub(crate) fn physical_lan_v4_gateways() -> Vec<(Ipv4Addr, Ipv4Addr)> {
    let mut out: Vec<(Ipv4Addr, Ipv4Addr)> = Vec::new();
    for (lan_ip, gw_ip) in crate::udp::android_lan_gateways() {
        if lan_ip.is_private()
            && !lan_ip.is_loopback()
            && !lan_ip.is_link_local()
            && !is_fake_ip(IpAddr::V4(lan_ip))
            && gw_ip.is_private()
            && gw_ip != lan_ip
            && !is_fake_ip(IpAddr::V4(gw_ip))
            && !out.contains(&(lan_ip, gw_ip))
        {
            out.push((lan_ip, gw_ip));
        }
    }
    let Ok(ifaces) = if_addrs::get_if_addrs() else {
        out.truncate(6);
        return out;
    };
    let mut phys_by_idx: HashMap<u32, Ipv4Addr> = HashMap::new();
    let mut phys_lans: Vec<Ipv4Addr> = Vec::new();
    for iface in ifaces.iter().filter(|i| i.is_oper_up()) {
        if iface.is_p2p()
            || is_tun_proxy_name(&iface.name)
            || is_mesh_vpn_name(&iface.name)
            || is_container_or_virtual_name(&iface.name)
        {
            continue;
        }
        if let IpAddr::V4(v4) = iface.ip().to_canonical()
            && v4.is_private()
            && !v4.is_loopback()
            && !v4.is_link_local()
            && !is_fake_ip(IpAddr::V4(v4))
        {
            if let Some(idx) = iface.index {
                phys_by_idx.entry(idx).or_insert(v4);
            }
            if !phys_lans.contains(&v4) {
                phys_lans.push(v4);
            }
        }
    }

    #[cfg(windows)]
    {
        for (_, idx, gw) in windows_v4_default_gateways() {
            if let Some(&lan_ip) = phys_by_idx.get(&idx)
                && gw.is_private()
                && !out.contains(&(lan_ip, gw))
            {
                out.push((lan_ip, gw));
            }
        }
    }
    #[cfg(not(windows))]
    let _ = phys_by_idx;

    for lan_ip in phys_lans {
        let o = lan_ip.octets();
        let gw1 = Ipv4Addr::new(o[0], o[1], o[2], 1);
        if gw1 != lan_ip && !out.contains(&(lan_ip, gw1)) {
            out.push((lan_ip, gw1));
        }
        let gw254 = Ipv4Addr::new(o[0], o[1], o[2], 254);
        if gw254 != lan_ip && !out.contains(&(lan_ip, gw254)) {
            out.push((lan_ip, gw254));
        }
    }
    out.truncate(6);
    out
}

#[cfg(not(windows))]
fn default_gateway_interfaces() -> (HashMap<u32, GatewayMetric>, std::collections::HashSet<u32>) {
    (HashMap::new(), std::collections::HashSet::new())
}

fn is_mesh_vpn_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    ["tailscale", "wireguard", "zerotier", "easytier", "headscale"]
        .iter()
        .any(|k| lower.contains(k))
}

/// 纯逻辑物理网卡选择与 TUN 检测（可直接单元测试）
#[cfg(test)]
pub(crate) fn discover_from(
    interfaces: &[Interface],
    gateways: &HashMap<u32, GatewayMetric>,
    server: &str,
) -> NicDiscovery {
    discover_from_with_tuns(interfaces, gateways, &std::collections::HashSet::new(), server)
}

fn discover_from_with_tuns(
    interfaces: &[Interface],
    gateways: &HashMap<u32, GatewayMetric>,
    tun_route_indices: &std::collections::HashSet<u32>,
    server: &str,
) -> NicDiscovery {
    let mut tun_nic: Option<String> = None;
    let mut fake_ip_seen = false;

    for iface in interfaces.iter().filter(|i| i.is_oper_up()) {
        let ip = iface.ip().to_canonical();
        let by_route = iface
            .index
            .is_some_and(|idx| tun_route_indices.contains(&idx) && !gateways.contains_key(&idx))
            && !is_mesh_vpn_name(&iface.name);
        if is_fake_ip(ip) {
            fake_ip_seen = true;
            if tun_nic.is_none() {
                tun_nic = Some(iface.name.clone());
            }
        } else if is_tun_proxy_name(&iface.name) || by_route {
            // macOS / iOS 系统自带空闲 utun0/utun1/utun2 仅挂 fe80:: 链路本地地址；
            // Tailscale 也会使用 utun* 并分配 100.64/10 或 fd7a:115c:a1e0::/48。
            // 仅当 utun 确实承载非链路本地单播（非 Tailscale）地址时才视为活动代理 TUN，
            // 避免 Mac/iPhone 无代理时误触发物理单口绑定导致 Wi-Fi/5G 切换与 USB 网卡选路异常。
            let lower = iface.name.to_ascii_lowercase();
            let is_idle_apple_utun = lower.starts_with("utun")
                && (!is_usable_unicast(ip) || crate::direct::is_tailscale_ip(ip));
            if !is_idle_apple_utun && tun_nic.is_none() {
                tun_nic = Some(iface.name.clone());
            }
        }
    }

    // 聚合候选物理网卡（排除 TUN、容器/虚拟机、P2P 隧道、Fake-IP、不可用地址）
    struct Candidate {
        name: String,
        has_gw: bool,
        metric: u32,
        wired_bonus: u8,
        v4: Option<InterfaceRoute>,
        v6: Option<InterfaceRoute>,
    }

    let mut by_name: HashMap<String, Candidate> = HashMap::new();
    for iface in interfaces.iter().filter(|i| i.is_oper_up()) {
        let is_tun_route = iface
            .index
            .is_some_and(|idx| tun_route_indices.contains(&idx) && !gateways.contains_key(&idx));
        if iface.is_p2p()
            || is_tun_proxy_name(&iface.name)
            || is_container_or_virtual_name(&iface.name)
            || is_tun_route
        {
            continue;
        }
        let ip = iface.ip().to_canonical();
        if !is_usable_unicast(ip) {
            continue;
        }
        let Some(index) = iface.index else {
            continue;
        };
        let gw = gateways.get(&index);
        let has_gw = gw.is_some();
        let metric = gw.map_or(u32::MAX, |g| g.metric);
        let lower = iface.name.to_ascii_lowercase();
        let wired_bonus = if lower.contains("ethernet")
            || lower.contains("以太网")
            || lower.starts_with("eth")
            || lower.starts_with("enp")
            || lower.starts_with("eno")
            || lower == "en0"
        {
            0
        } else if lower.contains("wi-fi")
            || lower.contains("wifi")
            || lower.contains("wlan")
            || lower == "en1"
            || lower.starts_with("pdp_ip")
        {
            1
        } else {
            2
        };
        let entry = by_name.entry(iface.name.clone()).or_insert(Candidate {
            name: iface.name.clone(),
            has_gw,
            metric,
            wired_bonus,
            v4: None,
            v6: None,
        });
        let route = InterfaceRoute {
            ip,
            #[cfg(any(windows, target_os = "macos", target_os = "ios"))]
            index,
        };
        if ip.is_ipv4() {
            entry.v4.get_or_insert(route);
        } else {
            let is_global = matches!(ip, IpAddr::V6(v6) if crate::direct::stun::is_global_v6(v6));
            let cur_global = entry
                .v6
                .is_some_and(|r| matches!(r.ip, IpAddr::V6(v6) if crate::direct::stun::is_global_v6(v6)));
            if entry.v6.is_none() || (is_global && !cur_global) {
                entry.v6 = Some(route);
            }
        }
        entry.has_gw |= has_gw;
        entry.metric = entry.metric.min(metric);
    }

    // 排序优先级：有默认网关 > 有 IPv4 > 路由 metric 更小 > 有线优先于无线 > 名称字典序
    let best = by_name
        .into_values()
        .filter(|c| c.v4.is_some() || c.v6.is_some())
        .min_by_key(|c| (!c.has_gw, c.v4.is_none(), c.metric, c.wired_bonus, c.name.clone()));

    let physical = best.map(|c| PhysicalSelection {
        name: c.name,
        v4: c.v4,
        v6: c.v6,
    });

    let tun = tun_nic.map(|tun_name| TunProxyInfo {
        tun_nic: tun_name,
        fake_ip: fake_ip_seen,
        bypass_nic: physical.as_ref().map(|p| p.name.clone()),
        direct_rules: build_direct_rules(server),
    });

    NicDiscovery { physical, tun }
}

/// Return the matching prefix length only for a usable peer address on this link.
pub(crate) fn on_link_prefix(iface: &Interface, target: IpAddr) -> Option<u32> {
    let target = target.to_canonical();
    if !iface.is_oper_up()
        || !is_usable_unicast(iface.ip())
        || !is_usable_unicast(target)
        || iface.ip().to_canonical() == target
    {
        return None;
    }
    match (&iface.addr, target) {
        (if_addrs::IfAddr::V4(v4), IpAddr::V4(peer)) => {
            let prefix = u32::from(v4.prefixlen);
            let mask = u32::MAX.checked_shl(32u32.checked_sub(prefix)?)?;
            let peer = u32::from(peer);
            let host_bits = peer & !mask;
            ((u32::from(v4.ip) ^ peer) & mask == 0
                && (prefix >= 31 || (host_bits != 0 && host_bits != !mask)))
                .then_some(prefix)
        }
        (if_addrs::IfAddr::V6(v6), IpAddr::V6(peer)) => {
            let prefix = u32::from(v6.prefixlen);
            let mask = u128::MAX.checked_shl(128u32.checked_sub(prefix)?)?;
            ((u128::from(v6.ip) ^ u128::from(peer)) & mask == 0).then_some(prefix)
        }
        _ => None,
    }
}

/// 按目标地址查找同一子网的本机物理网卡路由（最长掩码优先），
/// 避免多网卡环境下（如同时连接有线与 Wi-Fi、USB 共享网络）因默认网关指向另一网段而把局域网直连包发错网卡。
pub fn same_subnet_route(target: IpAddr) -> Option<InterfaceRoute> {
    let ifaces = if_addrs::get_if_addrs().ok()?;
    let mut best: Option<(u32, bool, InterfaceRoute)> = None;
    for iface in ifaces {
        if iface.is_p2p() || is_tun_proxy_name(&iface.name) || is_mesh_vpn_name(&iface.name) {
            continue;
        }
        let Some(prefix) = on_link_prefix(&iface, target) else {
            continue;
        };
        #[cfg(any(windows, target_os = "macos", target_os = "ios"))]
        let Some(index) = iface.index else {
            continue;
        };
        let route = InterfaceRoute {
            ip: iface.ip(),
            #[cfg(any(windows, target_os = "macos", target_os = "ios"))]
            index,
        };
        let is_virtual = is_container_or_virtual_name(&iface.name);
        let replace = match best {
            None => true,
            Some((best_prefix, best_virt, _)) => (prefix, !is_virtual) > (best_prefix, !best_virt),
        };
        if replace {
            best = Some((prefix, is_virtual, route));
        }
    }
    best.map(|(_, _, r)| r)
}

/// 在阻塞线程池上探测当前系统的物理网卡与 TUN 代理状态
pub async fn discover(server: &str) -> NicDiscovery {
    let server = server.to_string();
    tokio::task::spawn_blocking(move || {
        let Ok(ifaces) = if_addrs::get_if_addrs() else {
            return NicDiscovery {
                physical: None,
                tun: None,
            };
        };
        let (gws, tun_indices) = default_gateway_interfaces();
        discover_from_with_tuns(&ifaces, &gws, &tun_indices, &server)
    })
    .await
    .unwrap_or(NicDiscovery {
        physical: None,
        tun: None,
    })
}

/// 通过物理网卡（或 Android 底层物理网络）直连公共 DNS 做最小 RFC 1035 A 记录解析，
/// 拿到服务器的真实公网 IP，彻底绕过 Clash / Mihomo 全局/规则模式下的 Fake-IP 与 DNS 劫持。
pub async fn resolve_a_over_interface(
    host: &str,
    port: u16,
    route: Option<InterfaceRoute>,
) -> Vec<SocketAddr> {
    if host.is_empty() || host.parse::<IpAddr>().is_ok() {
        return Vec::new();
    }
    let host = host.to_string();
    tokio::task::spawn_blocking(move || resolve_a_blocking(&host, port, route))
        .await
        .unwrap_or_default()
}

fn resolve_a_blocking(host: &str, port: u16, route: Option<InterfaceRoute>) -> Vec<SocketAddr> {
    let Ok(sock) = crate::udp::bind_lightweight(route) else {
        return Vec::new();
    };
    let _ = sock.set_write_timeout(Some(Duration::from_millis(200)));
    let txid: u16 = rand::random();
    let Some(query) = build_dns_a_query(host, txid) else {
        return Vec::new();
    };
    const DNS_SERVERS: [SocketAddr; 4] = [
        SocketAddr::new(IpAddr::V4(Ipv4Addr::new(223, 5, 5, 5)), 53),
        SocketAddr::new(IpAddr::V4(Ipv4Addr::new(119, 29, 29, 29)), 53),
        SocketAddr::new(IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1)), 53),
        SocketAddr::new(IpAddr::V4(Ipv4Addr::new(8, 8, 8, 8)), 53),
    ];
    // 并发扇出到 4 台公共 DNS（走物理网卡绕过代理 DNS），首包即返，消除串行 4×750ms 超时卡顿
    let mut sent = 0usize;
    for dns in DNS_SERVERS {
        if sock.send_to(&query, dns).is_ok() {
            sent += 1;
        }
    }
    if sent == 0 {
        return Vec::new();
    }
    let deadline = std::time::Instant::now() + Duration::from_millis(500);
    let mut buf = [0u8; 512];
    loop {
        let Some(rem) = deadline.checked_duration_since(std::time::Instant::now()) else {
            break;
        };
        if rem.is_zero() {
            break;
        }
        let _ = sock.set_read_timeout(Some(rem));
        match sock.recv_from(&mut buf) {
            Ok((n, from)) => {
                let ips = parse_dns_a_response(&buf[..n], txid);
                let real: Vec<SocketAddr> = ips
                    .into_iter()
                    .filter(|ip| !is_fake_ip(IpAddr::V4(*ip)) && !ip.is_unspecified())
                    .map(|ip| SocketAddr::new(IpAddr::V4(ip), port))
                    .collect();
                if !real.is_empty() {
                    debug!(%host, dns = %from, addrs = ?real, "resolved real server IP over physical NIC bypassing proxy DNS");
                    return real;
                }
            }
            Err(_) => break,
        }
    }
    Vec::new()
}

/// 建立一条绑定到物理默认网关网卡（绕过 Clash/Mihomo 系统代理环境变量与全局 TUN）的直连 TCP 连接。
/// 若绑定物理网卡失败或物理直连超时，自动回退普通系统直连（仍绝不读取 `HTTP_PROXY`/`HTTPS_PROXY`/`ALL_PROXY`）。
pub async fn connect_tcp_direct(host: &str, port: u16, timeout: Duration) -> std::io::Result<tokio::net::TcpStream> {
    use socket2::{Domain, Protocol, Socket, Type};

    let discovery = discover(&format!("{host}:{port}")).await;
    let phys_v4 = discovery.physical.as_ref().and_then(|p| p.v4);
    let phys_v6 = discovery.physical.as_ref().and_then(|p| p.v6);

    let mut addrs: Vec<SocketAddr> = Vec::new();
    if let Ok(ip) = host.trim_matches(['[', ']']).parse::<IpAddr>() {
        addrs.push(SocketAddr::new(ip, port));
    } else {
        if let Ok(Ok(iter)) = tokio::time::timeout(
            Duration::from_secs(4),
            tokio::net::lookup_host((host, port)),
        )
        .await
        {
            addrs.extend(iter);
        }
        let has_fake_or_tun = discovery.tun.is_some()
            || addrs.is_empty()
            || addrs.iter().any(|a| is_fake_ip(a.ip()));
        if has_fake_or_tun {
            #[cfg(target_os = "android")]
            let can_direct_dns = phys_v4.is_some() || crate::udp::android_physical_network() != 0;
            #[cfg(not(target_os = "android"))]
            let can_direct_dns = phys_v4.is_some();
            if can_direct_dns {
                let direct_v4 = resolve_a_over_interface(host, port, phys_v4).await;
                for a in direct_v4.into_iter().rev() {
                    if !addrs.contains(&a) {
                        addrs.insert(0, a);
                    }
                }
            }
        }
        addrs.retain(|a| !is_fake_ip(a.ip()));
    }

    if addrs.is_empty() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::AddrNotAvailable,
            format!("no direct IP address resolved for {host}:{port}"),
        ));
    }

    let mut last_err: Option<std::io::Error> = None;

    // 1. 优先通过物理网卡显式绑定发起 TCP 连接（彻底绕开 Clash/Mihomo 全局 TUN 路由劫持）
    for &target in &addrs {
        let route = if target.is_ipv6() { phys_v6 } else { phys_v4 };
        if let Some(route) = route {
            let attempt = async {
                let sock = Socket::new(Domain::for_address(target), Type::STREAM, Some(Protocol::TCP))?;
                sock.set_nonblocking(true)?;
                let _ = sock.set_tcp_nodelay(true);
                #[cfg(target_os = "android")]
                crate::udp::bind_socket_to_android_physical(&sock);
                #[cfg(any(target_os = "macos", target_os = "ios"))]
                {
                    use std::os::fd::AsRawFd;
                    let (level, option) = if target.is_ipv4() {
                        (libc::IPPROTO_IP, libc::IP_BOUND_IF)
                    } else {
                        (libc::IPPROTO_IPV6, libc::IPV6_BOUND_IF)
                    };
                    let index = route.index;
                    let rc = unsafe {
                        libc::setsockopt(
                            sock.as_raw_fd(),
                            level,
                            option,
                            (&raw const index).cast(),
                            size_of::<u32>() as libc::socklen_t,
                        )
                    };
                    if rc != 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                }
                #[cfg(windows)]
                {
                    use std::os::windows::io::AsRawSocket;
                    use windows_sys::Win32::Networking::WinSock::{
                        IP_UNICAST_IF, IPPROTO_IP, IPPROTO_IPV6, IPV6_UNICAST_IF, WSAGetLastError,
                        setsockopt,
                    };
                    let (level, option, index) = if target.is_ipv4() {
                        (IPPROTO_IP, IP_UNICAST_IF, route.index.to_be())
                    } else {
                        (IPPROTO_IPV6, IPV6_UNICAST_IF, route.index)
                    };
                    let rc = unsafe {
                        setsockopt(
                            sock.as_raw_socket() as _,
                            level,
                            option,
                            (&raw const index).cast(),
                            size_of::<u32>() as i32,
                        )
                    };
                    if rc != 0 {
                        return Err(std::io::Error::from_raw_os_error(unsafe { WSAGetLastError() }));
                    }
                }
                sock.bind(&SocketAddr::new(route.ip, 0).into())?;
                let tcp_sock = tokio::net::TcpSocket::from_std_stream(sock.into());
                tcp_sock.connect(target).await
            };
            match tokio::time::timeout(timeout, attempt).await {
                Ok(Ok(stream)) => {
                    let _ = stream.set_nodelay(true);
                    return Ok(stream);
                }
                Ok(Err(e)) => last_err = Some(e),
                Err(_) => {
                    last_err = Some(std::io::Error::new(
                        std::io::ErrorKind::TimedOut,
                        "direct TCP connect timed out",
                    ));
                }
            }
        }
    }

    // 2. 兜底：使用普通系统路由直连（兼容仅经内网专网路由可达的自建节点）
    for &target in &addrs {
        match tokio::time::timeout(timeout, tokio::net::TcpStream::connect(target)).await {
            Ok(Ok(stream)) => {
                let _ = stream.set_nodelay(true);
                return Ok(stream);
            }
            Ok(Err(e)) => last_err = Some(e),
            Err(_) => {
                last_err = Some(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "TCP connect timed out",
                ));
            }
        }
    }

    Err(last_err.unwrap_or_else(|| std::io::Error::other("direct TCP connect failed")))
}

fn build_dns_a_query(host: &str, txid: u16) -> Option<Vec<u8>> {
    let mut pkt = Vec::with_capacity(64);
    pkt.extend_from_slice(&txid.to_be_bytes());
    pkt.extend_from_slice(&0x0100u16.to_be_bytes()); // standard recursive query
    pkt.extend_from_slice(&1u16.to_be_bytes()); // QDCOUNT = 1
    pkt.extend_from_slice(&[0; 6]); // AN/NS/AR = 0
    for label in host.trim_end_matches('.').split('.') {
        if label.is_empty() || label.len() > 63 {
            return None;
        }
        pkt.push(label.len() as u8);
        pkt.extend_from_slice(label.as_bytes());
    }
    pkt.push(0);
    pkt.extend_from_slice(&1u16.to_be_bytes()); // QTYPE = A
    pkt.extend_from_slice(&1u16.to_be_bytes()); // QCLASS = IN
    Some(pkt)
}

fn parse_dns_a_response(buf: &[u8], expected_txid: u16) -> Vec<Ipv4Addr> {
    if buf.len() < 12 {
        return Vec::new();
    }
    let txid = u16::from_be_bytes([buf[0], buf[1]]);
    if txid != expected_txid {
        return Vec::new();
    }
    let qdcount = u16::from_be_bytes([buf[4], buf[5]]) as usize;
    let ancount = u16::from_be_bytes([buf[6], buf[7]]) as usize;
    let mut pos = 12usize;
    for _ in 0..qdcount {
        pos = match skip_dns_name(buf, pos) {
            Some(p) if p + 4 <= buf.len() => p + 4,
            _ => return Vec::new(),
        };
    }
    let mut out = Vec::new();
    for _ in 0..ancount {
        pos = match skip_dns_name(buf, pos) {
            Some(p) if p + 10 <= buf.len() => p,
            _ => break,
        };
        let rtype = u16::from_be_bytes([buf[pos], buf[pos + 1]]);
        let rclass = u16::from_be_bytes([buf[pos + 2], buf[pos + 3]]);
        let rdlen = u16::from_be_bytes([buf[pos + 8], buf[pos + 9]]) as usize;
        pos += 10;
        if pos + rdlen > buf.len() {
            break;
        }
        if rtype == 1 && rclass == 1 && rdlen == 4 {
            out.push(Ipv4Addr::new(
                buf[pos],
                buf[pos + 1],
                buf[pos + 2],
                buf[pos + 3],
            ));
        }
        pos += rdlen;
    }
    out
}

fn skip_dns_name(buf: &[u8], mut pos: usize) -> Option<usize> {
    let mut steps = 0;
    while pos < buf.len() && steps < 128 {
        steps += 1;
        let len = buf[pos];
        if len == 0 {
            return Some(pos + 1);
        }
        if len & 0xC0 == 0xC0 {
            return (pos + 2 <= buf.len()).then_some(pos + 2);
        }
        pos += 1 + len as usize;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use if_addrs::{IfAddr, IfOperStatus, Ifv4Addr};

    fn v4_iface(name: &str, ip: &str, index: u32, p2p: bool) -> Interface {
        Interface {
            name: name.to_owned(),
            addr: IfAddr::V4(Ifv4Addr {
                ip: ip.parse().unwrap(),
                netmask: Ipv4Addr::new(255, 255, 255, 0),
                prefixlen: 24,
                broadcast: None,
            }),
            index: Some(index),
            oper_status: IfOperStatus::Up,
            is_p2p: p2p,
            #[cfg(windows)]
            adapter_name: name.to_owned(),
        }
    }

    #[test]
    fn excludes_tun_fake_ip_and_selects_physical_gateway_nic() {
        let ifaces = vec![
            v4_iface("Mihomo", "198.18.0.1", 99, false),
            v4_iface("vEthernet (WSL)", "172.25.0.1", 50, false),
            v4_iface("WLAN", "192.168.1.50", 12, false),
            v4_iface("Ethernet", "192.168.1.20", 7, false),
        ];
        let mut gws = HashMap::new();
        gws.insert(
            12,
            GatewayMetric {
                has_v4_gw: true,
                has_v6_gw: false,
                metric: 35,
            },
        );
        gws.insert(
            7,
            GatewayMetric {
                has_v4_gw: true,
                has_v6_gw: false,
                metric: 15,
            },
        );

        let d = discover_from(&ifaces, &gws, "relay.airhand.dev:4433");
        let phys = d.physical.expect("should select physical NIC");
        assert_eq!(phys.name, "Ethernet");
        assert_eq!(phys.v4.unwrap().ip, IpAddr::V4(Ipv4Addr::new(192, 168, 1, 20)));

        let tun = d.tun.expect("should detect Mihomo TUN");
        assert_eq!(tun.tun_nic, "Mihomo");
        assert!(tun.fake_ip);
        assert_eq!(tun.bypass_nic.as_deref(), Some("Ethernet"));
        assert!(tun.direct_rules.iter().any(|r| r.contains("airhand.exe")));
        assert!(tun.direct_rules.iter().any(|r| r.contains("relay.airhand.dev")));
    }

    #[test]
    fn detects_fake_ip_range_accurately() {
        assert!(is_fake_ip("198.18.0.1".parse().unwrap()));
        assert!(is_fake_ip("198.19.255.254".parse().unwrap()));
        assert!(!is_fake_ip("198.17.0.1".parse().unwrap()));
        assert!(!is_fake_ip("198.20.0.1".parse().unwrap()));
        assert!(!is_fake_ip("192.168.1.1".parse().unwrap()));
    }

    #[test]
    fn dns_a_query_and_response_roundtrip() {
        let q = build_dns_a_query("relay.example.com", 0x1234).unwrap();
        assert_eq!(&q[0..2], &[0x12, 0x34]);
        // 构造一个包含 1 条 A 记录 (203.0.113.42) 的应答包
        let mut resp = q.clone();
        resp[2] = 0x81;
        resp[3] = 0x80;
        resp[7] = 1; // ANCOUNT = 1
        // compressed pointer to offset 12 + TYPE A + CLASS IN + TTL 60 + RDLEN 4 + IP
        resp.extend_from_slice(&[
            0xC0, 0x0C, 0x00, 0x01, 0x00, 0x01, 0x00, 0x00, 0x00, 0x3C, 0x00, 0x04, 203, 0, 113,
            42,
        ]);
        let ips = parse_dns_a_response(&resp, 0x1234);
        assert_eq!(ips, vec![Ipv4Addr::new(203, 0, 113, 42)]);
        assert!(parse_dns_a_response(&resp, 0x9999).is_empty());
    }

    #[test]
    fn excludes_apple_virtual_nics_and_prefers_global_ipv6_over_ula() {
        use if_addrs::Ifv6Addr;
        let v6_iface = |name: &str, ip: &str, index: u32| Interface {
            name: name.to_owned(),
            addr: IfAddr::V6(Ifv6Addr {
                ip: ip.parse().unwrap(),
                netmask: std::net::Ipv6Addr::UNSPECIFIED,
                prefixlen: 64,
                broadcast: None,
            }),
            index: Some(index),
            oper_status: IfOperStatus::Up,
            is_p2p: false,
            #[cfg(windows)]
            adapter_name: name.to_owned(),
        };

        let ifaces = vec![
            v4_iface("bridge100", "192.168.64.1", 1, false),
            v4_iface("awdl0", "169.254.10.1", 2, false),
            v4_iface("ap1", "192.168.2.1", 3, false),
            v4_iface("anpi0", "192.168.3.1", 4, false),
            v4_iface("en0", "192.168.1.88", 5, false),
            v6_iface("en0", "fd00::88", 5),
            v6_iface("en0", "2001:db8::88", 5),
        ];
        // macOS/Linux 下 gateways 为空时仍必须精准选中 en0 且优先全局公网 IPv6
        let d = discover_from(&ifaces, &HashMap::new(), "relay.airhand.dev:4433");
        let phys = d.physical.expect("should select en0 over Apple virtual bridges");
        assert_eq!(phys.name, "en0");
        assert_eq!(phys.v4.unwrap().ip, IpAddr::V4(Ipv4Addr::new(192, 168, 1, 88)));
        assert_eq!(phys.v6.unwrap().ip, "2001:db8::88".parse::<IpAddr>().unwrap());
    }

    #[test]
    fn ignores_idle_link_local_and_tailscale_utun_but_detects_active_proxy_utun() {
        use if_addrs::Ifv6Addr;
        let v6_iface = |name: &str, ip: &str, index: u32| Interface {
            name: name.to_owned(),
            addr: IfAddr::V6(Ifv6Addr {
                ip: ip.parse().unwrap(),
                netmask: std::net::Ipv6Addr::UNSPECIFIED,
                prefixlen: 64,
                broadcast: None,
            }),
            index: Some(index),
            oper_status: IfOperStatus::Up,
            is_p2p: true,
            #[cfg(windows)]
            adapter_name: name.to_owned(),
        };
        let clean = vec![
            v6_iface("utun0", "fe80::1", 10),
            v4_iface("utun1", "100.100.1.2", 11, true),
            v4_iface("en0", "192.168.1.22", 5, false),
        ];
        let d_clean = discover_from(&clean, &HashMap::new(), "relay.airhand.dev:4433");
        assert!(d_clean.tun.is_none(), "idle system utun and Tailscale utun must not trigger proxy TUN");

        let proxied = vec![
            v6_iface("utun0", "fe80::1", 10),
            v4_iface("utun3", "198.18.0.1", 12, true),
            v4_iface("en0", "192.168.1.22", 5, false),
        ];
        let d_proxied = discover_from(&proxied, &HashMap::new(), "relay.airhand.dev:4433");
        let tun = d_proxied.tun.expect("active Fake-IP utun must trigger proxy TUN");
        assert_eq!(tun.tun_nic, "utun3");
        assert!(tun.fake_ip);
    }
}
