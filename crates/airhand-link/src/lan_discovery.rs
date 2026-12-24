//! 局域网 / Tailscale 零中转发现协议（UDP `DISCOVERY_PORT = 4435`，组播 `239.255.77.88` + 广播）。
//!
//! * 被控端启动直连监听后在后台常驻 [`LanResponder`]；
//! * 控制端扫描时通过 [`discover_lan`] 连发两次探测突发，收集响应并按 `hostKey` 去重。

use std::collections::{BTreeMap, BTreeSet};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::{Duration, Instant};

use airhand_proto::minicbor;
use serde::{Deserialize, Serialize};
use socket2::{Domain, Protocol, Socket, Type};
use tokio::net::UdpSocket;
use tracing::{debug, warn};

use crate::direct::{
    PathKind, canonical, classify_peer, is_lan_ip, is_tailscale_ip, local_direct_addrs,
};
use crate::tasks::OwnedTask;

/// 局域网发现 UDP 端口
pub const DISCOVERY_PORT: u16 = 4435;
/// 局域网发现 IPv4 组播地址（配合全局与子网定向广播，提升 AP 隔离关闭下的穿透率）
pub const MULTICAST_V4: Ipv4Addr = Ipv4Addr::new(239, 255, 77, 88);
/// 发现报文魔数（4 字节 ASCII `"AHLD"`）
const MAGIC: &[u8; 4] = b"AHLD";
const TAG_QUERY: u8 = 0;
const TAG_REPLY: u8 = 1;
const MAX_PACKET: usize = 4096;

/// 局域网 / Tailscale 扫描到的被控端节点
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveredHost {
    pub host_name: String,
    pub os: String,
    pub host_key: String,
    pub direct_port: u16,
    pub addrs: Vec<String>,
    pub path_kind: PathKind,
}

/// 被控端常驻 LAN 发现应答器（drop 时自动停止监听）
pub struct LanResponder {
    _task: OwnedTask<()>,
    _v6_task: Option<OwnedTask<()>>,
}

impl LanResponder {
    /// 在默认发现端口 [`DISCOVERY_PORT`]（UDP 4435）上启动应答器。端口被占用等错误降级为日志警告并返回 `None`。
    pub fn start(
        host_name: String,
        os: String,
        host_key: String,
        direct_port: u16,
    ) -> Option<Self> {
        Self::start_on(DISCOVERY_PORT, host_name, os, host_key, direct_port).map(|(r, _)| r)
    }

    /// 在指定端口启动应答器（`bind_port == 0` 供单元测试使用），返回 `(Responder, 实际端口)`。
    pub(crate) fn start_on(
        bind_port: u16,
        host_name: String,
        os: String,
        host_key: String,
        direct_port: u16,
    ) -> Option<(Self, u16)> {
        let sock = match Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP)) {
            Ok(s) => s,
            Err(e) => {
                warn!("couldn't create LAN discovery UDP socket: {e}");
                return None;
            }
        };
        // 注意：应答器监听 0.0.0.0:4435，绝不能在 Android 上绑定单一物理网络，
        // 否则经 Tailscale VPN 隧道发来的单播探测包会被内核拒之门外。
        let _ = sock.set_reuse_address(true);
        let _ = sock.set_broadcast(true);
        if let Err(e) = sock.bind(&SocketAddr::from((Ipv4Addr::UNSPECIFIED, bind_port)).into()) {
            warn!(port = bind_port, "couldn't bind LAN discovery socket: {e}");
            return None;
        }
        if let Err(e) = sock.join_multicast_v4(&MULTICAST_V4, &Ipv4Addr::UNSPECIFIED) {
            debug!(%MULTICAST_V4, "couldn't join LAN multicast group: {e}");
        }
        let std_sock: std::net::UdpSocket = sock.into();
        if let Err(e) = std_sock.set_nonblocking(true) {
            warn!("couldn't configure LAN discovery socket nonblocking: {e}");
            return None;
        }
        let udp = match UdpSocket::from_std(std_sock) {
            Ok(u) => u,
            Err(e) => {
                warn!("couldn't wrap LAN discovery socket: {e}");
                return None;
            }
        };
        let port = udp.local_addr().map_or(bind_port, |a| a.port());
        let task = spawn_responder(
            udp,
            host_name.clone(),
            os.clone(),
            host_key.clone(),
            direct_port,
        );
        let v6_task = Socket::new(Domain::IPV6, Type::DGRAM, Some(Protocol::UDP))
            .and_then(|sock| {
                sock.set_only_v6(true)?;
                sock.set_reuse_address(true)?;
                sock.bind(&SocketAddr::new(IpAddr::V6(Ipv6Addr::UNSPECIFIED), port).into())?;
                sock.set_nonblocking(true)?;
                Ok(sock)
            })
            .ok()
            .and_then(|sock| {
                let std_sock: std::net::UdpSocket = sock.into();
                UdpSocket::from_std(std_sock).ok()
            })
            .map(|udp| spawn_responder(udp, host_name, os, host_key, direct_port));
        Some((
            Self {
                _task: task,
                _v6_task: v6_task,
            },
            port,
        ))
    }
}

fn spawn_responder(
    udp: UdpSocket,
    host_name: String,
    os: String,
    host_key: String,
    direct_port: u16,
) -> OwnedTask<()> {
    OwnedTask(tokio::spawn(async move {
        let mut buf = [0u8; MAX_PACKET];
        loop {
            let Ok((n, src)) = udp.recv_from(&mut buf).await else {
                break;
            };
            let Some(nonce) = decode_query(&buf[..n]) else {
                continue;
            };
            let mut addrs = local_direct_addrs(direct_port);
            // 若探测来自 Tailscale 对端，仅返回本机 Tailscale 隧道地址，避免把对端不可达的私网 LAN 段混入导致误判为局域网
            if is_tailscale_ip(src.ip()) {
                let ts_only: Vec<String> = addrs
                    .iter()
                    .filter(|s| {
                        s.parse::<SocketAddr>()
                            .ok()
                            .is_some_and(|a| is_tailscale_ip(a.ip()))
                    })
                    .cloned()
                    .collect();
                if !ts_only.is_empty() {
                    addrs = ts_only;
                }
            }
            let src_addr = canonical(SocketAddr::new(src.ip(), direct_port));
            // 仅在本机回环单元测试时补入 src_addr；绝不把远端扫描方的 src.ip() 当作本机地址发回给对方
            if src_addr.ip().is_loopback() && !addrs.contains(&src_addr.to_string()) {
                addrs.push(src_addr.to_string());
            }
            let pkt = encode_reply(nonce, &host_name, &os, &host_key, direct_port, &addrs);
            let _ = udp.send_to(&pkt, src).await;
        }
    }))
}

/// 主动扫描局域网（及同一账号/网格路由可达节点）内运行 Airhand 的被控端。
pub async fn discover_lan(timeout: Duration) -> Vec<DiscoveredHost> {
    discover_lan_with_hints(timeout, Vec::new()).await
}

/// 主动扫描局域网与 Tailscale 在线被控端，并额外探测提示列表中的 IP / 主机名（如云同步记录的 Tailscale 地址与已保存设备名）。
pub async fn discover_lan_with_hints(timeout: Duration, hints: Vec<String>) -> Vec<DiscoveredHost> {
    discover_lan_on_with_hints(DISCOVERY_PORT, Vec::new(), hints, timeout).await
}

fn open_scan_udp(
    #[cfg_attr(not(target_os = "android"), allow(unused_variables))] physical_only: bool,
) -> Option<UdpSocket> {
    let sock = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP)).ok()?;
    #[cfg(target_os = "android")]
    if physical_only {
        crate::udp::bind_socket_to_android_physical(&sock);
    }
    let _ = sock.set_broadcast(true);
    sock.bind(&SocketAddr::from((Ipv4Addr::UNSPECIFIED, 0)).into())
        .ok()?;
    let std_sock: std::net::UdpSocket = sock.into();
    std_sock.set_nonblocking(true).ok()?;
    UdpSocket::from_std(std_sock).ok()
}

fn open_scan_udp_v6() -> Option<UdpSocket> {
    // Keep this socket on the system route so Android VPN-backed Tailscale traffic can use it.
    let sock = Socket::new(Domain::IPV6, Type::DGRAM, Some(Protocol::UDP)).ok()?;
    sock.set_only_v6(true).ok()?;
    sock.bind(&SocketAddr::new(IpAddr::V6(Ipv6Addr::UNSPECIFIED), 0).into())
        .ok()?;
    let std_sock: std::net::UdpSocket = sock.into();
    std_sock.set_nonblocking(true).ok()?;
    UdpSocket::from_std(std_sock).ok()
}

/// 从任意文本（如 Tailscale LocalAPI `/localapi/v0/status` 响应或 `tailscale status --json` 输出）中提取合法的 Tailscale 对端 IPv4。
pub(crate) fn extract_tailscale_v4s(
    text: &str,
    self_ts_ip: Option<Ipv4Addr>,
) -> BTreeSet<Ipv4Addr> {
    const QUAD100: Ipv4Addr = Ipv4Addr::new(100, 100, 100, 100);
    let mut out = BTreeSet::new();
    for token in text.split(|c: char| !c.is_ascii_digit() && c != '.') {
        if !token.starts_with("100.") || token.len() < 9 || token.len() > 15 {
            continue;
        }
        if let Ok(ip) = token.parse::<Ipv4Addr>()
            && is_tailscale_ip(IpAddr::V4(ip))
            && ip != QUAD100
            && self_ts_ip != Some(ip)
        {
            out.insert(ip);
        }
    }
    out
}

/// 从 Tailscale Quad100 `/api/data` JSON 中提取 `TailnetName`（如 `tail000000.ts.net`）。
pub(crate) fn extract_tailnet_name(text: &str) -> Option<String> {
    let key = "\"TailnetName\"";
    let pos = text.find(key)?;
    let rest = &text[pos + key.len()..];
    let colon = rest.find(':')?;
    let after = rest[colon + 1..].trim_start();
    let quoted = after.strip_prefix('"')?;
    let end = quoted.find('"')?;
    let domain = quoted[..end]
        .trim()
        .trim_end_matches('.')
        .to_ascii_lowercase();
    if domain.is_empty() || !domain.contains('.') {
        return None;
    }
    if domain
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.')
    {
        Some(domain)
    } else {
        None
    }
}

fn sanitize_dns_label(raw: &str) -> Option<String> {
    let s = raw.trim().trim_end_matches('.').to_ascii_lowercase();
    if s.is_empty() || s.len() > 120 {
        return None;
    }
    if s.contains('.') {
        let valid = s
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.');
        return valid.then_some(s);
    }
    let clean: String = s
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '-'
            }
        })
        .collect();
    let trimmed = clean.trim_matches('-').to_string();
    if trimmed.is_empty() || trimmed.len() > 63 {
        None
    } else {
        Some(trimmed)
    }
}

fn extract_tailscale_peer_ips_v6(text: &str, self_ts_ip: Option<Ipv6Addr>) -> BTreeSet<Ipv6Addr> {
    let mut out = BTreeSet::new();
    for token in text.split(|c: char| !(c.is_ascii_hexdigit() || c == ':' || c == '.')) {
        if token.len() < 8 || token.len() > 64 {
            continue;
        }
        let Ok(ip) = token.parse::<Ipv6Addr>() else {
            continue;
        };
        if is_tailscale_ip(IpAddr::V6(ip)) && self_ts_ip != Some(ip) {
            out.insert(ip);
        }
    }
    out
}

/// 自动探测当前 Tailscale 组网内的在线对端节点（全平台并行：桌面端 CLI + Quad100 + 账号/设备提示 + Windows 邻居表）。
pub async fn discover_tailscale_peer_ips(hints: &[String]) -> (Vec<IpAddr>, Vec<IpAddr>) {
    const QUAD100: Ipv4Addr = Ipv4Addr::new(100, 100, 100, 100);
    let self_ts_ip = std::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))
        .ok()
        .and_then(|s| {
            s.connect(crate::direct::TAILSCALE_V4).ok()?;
            match s.local_addr().ok()?.ip() {
                IpAddr::V4(v4) if is_tailscale_ip(IpAddr::V4(v4)) => Some(v4),
                _ => None,
            }
        });

    let mut ts_peers = BTreeSet::new();
    let mut lan_peers = BTreeSet::new();
    let mut host_hints: BTreeSet<String> = BTreeSet::new();
    let self_ts_ip_v6 =
        std::net::UdpSocket::bind(SocketAddr::new(IpAddr::V6(Ipv6Addr::UNSPECIFIED), 0))
            .ok()
            .and_then(|s| {
                s.connect(crate::direct::TAILSCALE_V6).ok()?;
                match s.local_addr().ok()?.ip() {
                    IpAddr::V6(v6) if is_tailscale_ip(IpAddr::V6(v6)) => Some(v6),
                    _ => None,
                }
            });

    for raw in hints {
        let s = raw.trim();
        if s.is_empty() {
            continue;
        }
        let parsed_ip = s
            .parse::<SocketAddr>()
            .ok()
            .map(|a| a.ip())
            .or_else(|| s.parse::<IpAddr>().ok());
        if let Some(IpAddr::V6(v6)) = parsed_ip {
            if is_tailscale_ip(IpAddr::V6(v6)) && self_ts_ip_v6 != Some(v6) {
                ts_peers.insert(IpAddr::V6(v6));
            }
            continue;
        }
        if let Some(IpAddr::V4(v4)) = parsed_ip {
            if is_tailscale_ip(IpAddr::V4(v4)) && v4 != QUAD100 && self_ts_ip != Some(v4) {
                ts_peers.insert(IpAddr::V4(v4));
            } else if v4.is_private() && !v4.is_loopback() {
                lan_peers.insert(IpAddr::V4(v4));
            }
            continue;
        }
        let host_part = s.split(':').next().unwrap_or(s);
        if let Some(label) = sanitize_dns_label(host_part) {
            host_hints.insert(label);
        }
    }

    if self_ts_ip.is_none() && self_ts_ip_v6.is_none() {
        return (
            ts_peers.into_iter().collect(),
            lan_peers.into_iter().take(64).collect(),
        );
    }

    // 1. 并发探测 Quad100 `/api/data`（获取 TailnetName 用于 MagicDNS，跨平台含无 Root Android）与桌面端 `tailscale status --json`
    let quad100 = SocketAddr::from((QUAD100, 80));
    let quad_probe = async {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let mut stream = tokio::net::TcpStream::connect(quad100).await.ok()?;
        let _ = stream.set_nodelay(true);
        let req = concat!(
            "GET /api/data HTTP/1.1\r\n",
            "Host: 100.100.100.100\r\n",
            "Connection: close\r\n\r\n"
        );
        stream.write_all(req.as_bytes()).await.ok()?;
        let mut resp = Vec::with_capacity(4096);
        let mut limited = stream.take(64 * 1024);
        let _ = limited.read_to_end(&mut resp).await;
        if resp.is_empty() {
            return None;
        }
        Some(String::from_utf8_lossy(&resp).into_owned())
    };

    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    let cli_probe = async move {
        let task = tokio::task::spawn_blocking(move || {
            let candidates: Vec<String> = if cfg!(windows) {
                vec![
                    "tailscale".into(),
                    r"C:\Program Files\Tailscale\tailscale.exe".into(),
                    r"C:\Program Files (x86)\Tailscale\tailscale.exe".into(),
                ]
            } else if cfg!(target_os = "macos") {
                let mut list = vec![
                    "tailscale".into(),
                    "/Applications/Tailscale.app/Contents/MacOS/Tailscale".into(),
                    "/opt/homebrew/bin/tailscale".into(),
                    "/usr/local/bin/tailscale".into(),
                ];
                if let Ok(home) = std::env::var("HOME") {
                    let trimmed = home.trim();
                    if !trimmed.is_empty() {
                        list.push(format!(
                            "{trimmed}/Applications/Tailscale.app/Contents/MacOS/Tailscale"
                        ));
                    }
                }
                list
            } else {
                vec![
                    "tailscale".into(),
                    "/usr/bin/tailscale".into(),
                    "/usr/local/bin/tailscale".into(),
                ]
            };
            for bin in &candidates {
                let mut cmd = std::process::Command::new(bin);
                cmd.args(["status", "--json"]);
                #[cfg(windows)]
                {
                    use std::os::windows::process::CommandExt;
                    cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
                }
                if let Ok(out) = cmd.output()
                    && out.status.success()
                    && !out.stdout.is_empty()
                {
                    let txt = String::from_utf8_lossy(&out.stdout);
                    let mut found: BTreeSet<_> = extract_tailscale_v4s(&txt, self_ts_ip)
                        .into_iter()
                        .map(IpAddr::V4)
                        .collect();
                    found.extend(
                        extract_tailscale_peer_ips_v6(&txt, self_ts_ip_v6)
                            .into_iter()
                            .map(IpAddr::V6),
                    );
                    if !found.is_empty() {
                        return found;
                    }
                }
            }
            BTreeSet::<IpAddr>::new()
        });
        tokio::time::timeout(Duration::from_millis(550), task)
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or_default()
    };

    #[cfg(any(target_os = "ios", target_os = "android"))]
    let cli_probe = async { BTreeSet::<IpAddr>::new() };

    let (quad_body, cli_ips) = tokio::join!(
        tokio::time::timeout(Duration::from_millis(240), quad_probe),
        cli_probe,
    );
    ts_peers.extend(cli_ips);

    let tailnet_domain = quad_body.ok().flatten().and_then(|body| {
        ts_peers.extend(
            extract_tailscale_v4s(&body, self_ts_ip)
                .into_iter()
                .map(IpAddr::V4),
        );
        ts_peers.extend(
            extract_tailscale_peer_ips_v6(&body, self_ts_ip_v6)
                .into_iter()
                .map(IpAddr::V6),
        );
        extract_tailnet_name(&body)
    });

    // 2. 通过 Tailscale MagicDNS 解析已知设备主机名（`<name>.<tailnet>` 与 `<name>`），在无 Root Android 上也能自动发现 Tailscale 节点
    if !host_hints.is_empty() {
        let mut dns_names = BTreeSet::new();
        for h in host_hints {
            if h.contains('.') {
                dns_names.insert(h);
            } else {
                if let Some(ref domain) = tailnet_domain {
                    dns_names.insert(format!("{h}.{domain}"));
                }
                dns_names.insert(h);
            }
        }
        // Bound simultaneous resolver requests while visiting every supplied device name.
        for names in dns_names.into_iter().collect::<Vec<_>>().chunks(16) {
            let mut set = tokio::task::JoinSet::new();
            for name in names.iter().cloned() {
                set.spawn(async move {
                    tokio::time::timeout(Duration::from_millis(260),
                        tokio::net::lookup_host((name.as_str(), DISCOVERY_PORT)))
                        .await.ok().and_then(Result::ok)
                        .map(|iter| iter.map(|addr| addr.ip()).collect::<Vec<_>>())
                        .unwrap_or_default()
                });
            }
            while let Some(Ok(ips)) = set.join_next().await {
                for ip in ips {
                    let is_self = match ip {
                        IpAddr::V4(v4) => v4 == QUAD100 || self_ts_ip == Some(v4),
                        IpAddr::V6(v6) => ip == crate::direct::TAILSCALE_V6.ip() || self_ts_ip_v6 == Some(v6),
                    };
                    if is_tailscale_ip(ip) && !is_self { ts_peers.insert(ip); }
                }
            }
        }
    }

    // 3. Windows 系统邻居表（ARP 缓存）补充：即使 CLI/LocalAPI 不可用也能捞出最近通信过的 100.64.0.0/10 节点
    #[cfg(windows)]
    {
        use windows_sys::Win32::NetworkManagement::IpHelper::{
            FreeMibTable, GetIpNetTable2, MIB_IPNET_TABLE2,
        };
        use windows_sys::Win32::Networking::WinSock::AF_INET;
        unsafe {
            let mut table: *mut MIB_IPNET_TABLE2 = std::ptr::null_mut();
            if GetIpNetTable2(AF_INET, &mut table) == 0 && !table.is_null() {
                let count = (*table).NumEntries as usize;
                let rows = std::slice::from_raw_parts((*table).Table.as_ptr(), count);
                for row in rows {
                    let ip = Ipv4Addr::from(u32::from_be(row.Address.Ipv4.sin_addr.S_un.S_addr));
                    if is_tailscale_ip(IpAddr::V4(ip)) && ip != QUAD100 && self_ts_ip != Some(ip) {
                        ts_peers.insert(IpAddr::V4(ip));
                    }
                }
                FreeMibTable(table.cast());
            }
        }
    }

    (
        ts_peers.into_iter().collect(),
        lan_peers.into_iter().take(64).collect(),
    )
}

#[cfg(test)]
pub(crate) async fn discover_lan_on(
    port: u16,
    extra_targets: Vec<SocketAddr>,
    timeout: Duration,
) -> Vec<DiscoveredHost> {
    discover_lan_on_with_hints(port, extra_targets, Vec::new(), timeout).await
}

fn collect_local_self_ips() -> BTreeSet<IpAddr> {
    let mut self_ips = BTreeSet::new();
    if let Ok(ifaces) = if_addrs::get_if_addrs() {
        for iface in ifaces {
            let ip = iface.addr.ip().to_canonical();
            if !ip.is_unspecified() {
                self_ips.insert(ip);
            }
        }
    }
    for probe in [
        crate::direct::TAILSCALE_V4,
        SocketAddr::from((Ipv4Addr::new(192, 168, 1, 1), 80)),
        SocketAddr::from((Ipv4Addr::new(10, 0, 0, 1), 80)),
        crate::direct::TAILSCALE_V6,
    ] {
        let bind_addr = match probe.ip() {
            IpAddr::V4(_) => SocketAddr::from((Ipv4Addr::UNSPECIFIED, 0)),
            IpAddr::V6(_) => SocketAddr::new(IpAddr::V6(Ipv6Addr::UNSPECIFIED), 0),
        };
        if let Ok(s) = std::net::UdpSocket::bind(bind_addr)
            && s.connect(probe).is_ok()
            && let Ok(local) = s.local_addr()
        {
            let ip = local.ip().to_canonical();
            if !ip.is_unspecified() {
                self_ips.insert(ip);
            }
        }
    }
    self_ips
}

fn is_self_reply(src_ip: IpAddr, raw_addrs: &[String], self_ips: &BTreeSet<IpAddr>) -> bool {
    let src_canon = src_ip.to_canonical();
    if src_canon.is_loopback() || self_ips.contains(&src_canon) {
        return true;
    }
    let mut parsed_any = false;
    let mut all_local = true;
    for raw in raw_addrs {
        if let Ok(sock) = raw.parse::<SocketAddr>() {
            let ip = canonical(sock).ip();
            parsed_any = true;
            if !ip.is_loopback() && !self_ips.contains(&ip) {
                all_local = false;
                break;
            }
        }
    }
    parsed_any && all_local
}

pub(crate) async fn discover_lan_on_with_hints(
    port: u16,
    extra_targets: Vec<SocketAddr>,
    hints: Vec<String>,
    timeout: Duration,
) -> Vec<DiscoveredHost> {
    scan(port, extra_targets, hints, timeout, None).await
}

/// A saved peer can answer on the LAN while the mesh resolver is still busy.
/// Discovery supplies addresses only. The Noise handshake verifies the saved key.
pub(crate) async fn discover_known_host(
    timeout: Duration,
    key: &str,
    hint: Option<IpAddr>,
) -> Vec<DiscoveredHost> {
    let targets = hint
        .into_iter()
        .map(|ip| SocketAddr::new(ip, DISCOVERY_PORT))
        .collect();
    scan(DISCOVERY_PORT, targets, Vec::new(), timeout, Some(key)).await
}

async fn scan(
    port: u16,
    extra_targets: Vec<SocketAddr>,
    hints: Vec<String>,
    timeout: Duration,
    wanted_key: Option<&str>,
) -> Vec<DiscoveredHost> {
    let Some(lan_udp) = open_scan_udp(true) else {
        warn!("couldn't open LAN scan UDP socket");
        return Vec::new();
    };
    // 第二条系统默认路由 socket：用于发送单播探测到 Tailscale 100.64.0.0/10 隧道节点，
    // 同时在局域网广播/单播探测时作为兜底（避免 Android/多网卡下物理路由与系统路由不一致漏扫）。
    let ts_udp = open_scan_udp(false);
    let ts_udp_v6 = open_scan_udp_v6();
    let self_ips = if port == DISCOVERY_PORT {
        collect_local_self_ips()
    } else {
        BTreeSet::new()
    };

    let nonce: u32 = rand::random();
    let query = encode_query(nonce);
    let mut lan_targets = BTreeSet::new();
    let mut ts_targets = BTreeSet::new();
    for a in extra_targets {
        if a.is_ipv6() || is_tailscale_ip(a.ip()) || a.ip().is_loopback() {
            ts_targets.insert(a);
        }
        if a.is_ipv4() && !is_tailscale_ip(a.ip()) {
            lan_targets.insert(a);
        }
    }
    lan_targets.insert(SocketAddr::from((Ipv4Addr::BROADCAST, port)));
    lan_targets.insert(SocketAddr::from((MULTICAST_V4, port)));
    if let Ok(ifaces) = if_addrs::get_if_addrs() {
        for iface in ifaces.into_iter().filter(|i| i.is_oper_up()) {
            if let if_addrs::IfAddr::V4(v4) = iface.addr
                && v4.ip.is_private()
                && !v4.ip.is_loopback()
            {
                let mask = u32::from(v4.netmask);
                if mask >= 0xFFFF_0000 && mask < 0xFFFF_FFFF {
                    let bcast = Ipv4Addr::from(u32::from(v4.ip) | !mask);
                    lan_targets.insert(SocketAddr::from((bcast, port)));
                }
            }
        }
    }

    // 先立即发出第一轮局域网广播/组播探测（0ms 起步），同时在系统默认路由 socket 兜底补发
    for &t in &lan_targets {
        let _ = lan_udp.send_to(&query, t).await;
        if let Some(ref sys) = ts_udp {
            let _ = sys.send_to(&query, t).await;
        }
    }

    let peers = discover_tailscale_peer_ips(&hints);
    tokio::pin!(peers);
    let mut resolving = port == DISCOVERY_PORT;
    let route_sock = ts_udp.as_ref().unwrap_or(&lan_udp);
    let probe_v6 = ts_udp_v6.as_ref();
    let probe_query = &query;
    let send_probe = |target: SocketAddr| async move {
        let socket = if target.is_ipv6() {
            probe_v6
        } else {
            Some(route_sock)
        };
        if let Some(socket) = socket {
            let _ = socket.send_to(probe_query, target).await;
        }
    };
    for &target in &ts_targets {
        send_probe(target).await;
    }

    let total = timeout.clamp(Duration::from_millis(80), Duration::from_secs(5));
    let mut deadline = Instant::now() + total;
    let mut second_burst = Instant::now() + total.min(Duration::from_millis(250));
    let mut second_sent = false;
    let mut found: BTreeMap<String, DiscoveredHost> = BTreeMap::new();
    let mut lan_buf = [0u8; MAX_PACKET];
    let mut ts_buf = [0u8; MAX_PACKET];
    let mut ts_v6_buf = [0u8; MAX_PACKET];

    let record_packet = |pkt: &[u8], src: SocketAddr| {
        if let Some((reply_nonce, host_name, os, host_key, direct_port, addrs)) = decode_reply(pkt)
        {
            if reply_nonce != nonce
                || direct_port == 0
                || wanted_key.is_some_and(|key| !host_key.eq_ignore_ascii_case(key))
            {
                return None;
            }
            // 真实扫描自动剔除本机自身应答（保留单元测试在非默认端口上的回环自测）
            if port == DISCOVERY_PORT && is_self_reply(src.ip(), &addrs, &self_ips) {
                return None;
            }
            return Some(normalize_discovered(
                host_name,
                os,
                host_key,
                direct_port,
                addrs,
                src.ip(),
            ));
        }
        None
    };

    loop {
        let now = Instant::now();
        if !resolving && now >= deadline {
            break;
        }
        let step = if !second_sent {
            second_burst.saturating_duration_since(now)
        } else {
            deadline.saturating_duration_since(now)
        };
        let sleep_step = tokio::time::sleep(step);
        tokio::pin!(sleep_step);
        let reply = tokio::select! {
            (ts_ips, hint_lan_ips) = &mut peers, if resolving => {
                resolving = false;
                for ip in ts_ips {
                    let target = SocketAddr::new(ip, port);
                    if ts_targets.insert(target) {
                        send_probe(target).await;
                    }
                }
                for ip in hint_lan_ips {
                    let target = SocketAddr::new(ip, port);
                    if lan_targets.insert(target) {
                        let _ = lan_udp.send_to(&query, target).await;
                        send_probe(target).await;
                    }
                }
                // Preserve the full reply window for late DNS/mesh candidates.
                deadline = Instant::now() + total;
                if !ts_targets.is_empty() || !second_sent {
                    second_burst = Instant::now() + total.min(Duration::from_millis(250));
                    second_sent = false;
                }
                continue;
            }
            res = lan_udp.recv_from(&mut lan_buf) => {
                match res {
                    Ok((n, src)) => record_packet(&lan_buf[..n], src),
                    Err(_) => break,
                }
            }
            Some(res) = async {
                match &ts_udp {
                    Some(u) => Some(u.recv_from(&mut ts_buf).await),
                    None => None,
                }
            } => {
                res.ok().and_then(|(n, src)| record_packet(&ts_buf[..n], src))
            }
            Some(res) = async {
                match &ts_udp_v6 {
                    Some(u) => Some(u.recv_from(&mut ts_v6_buf).await),
                    None => None,
                }
            } => {
                res.ok().and_then(|(n, src)| record_packet(&ts_v6_buf[..n], src))
            }
            () = &mut sleep_step, if !resolving || !second_sent => {
                if !second_sent {
                    second_sent = true;
                    for &t in &lan_targets {
                        let _ = lan_udp.send_to(&query, t).await;
                        if let Some(ref sys) = ts_udp {
                            let _ = sys.send_to(&query, t).await;
                        }
                    }
                    for &t in &ts_targets {
                        send_probe(t).await;
                    }
                }
                continue;
            }
        };
        if let Some(host) = reply {
            if wanted_key.is_some() && !host.addrs.is_empty() {
                return vec![host];
            }
            found
                .entry(host.host_key.clone())
                .and_modify(|prev| merge_discovered(prev, &host))
                .or_insert(host);
        }
    }

    let mut out: Vec<DiscoveredHost> = found.into_values().collect();
    out.sort_by(|a, b| {
        a.host_name
            .cmp(&b.host_name)
            .then(a.host_key.cmp(&b.host_key))
    });
    out
}

fn normalize_discovered(
    host_name: String,
    os: String,
    host_key: String,
    direct_port: u16,
    raw_addrs: Vec<String>,
    src_ip: IpAddr,
) -> DiscoveredHost {
    let mut addrs: Vec<SocketAddr> = raw_addrs
        .into_iter()
        .filter_map(|s| s.parse::<SocketAddr>().ok())
        .map(canonical)
        .filter(|a| a.port() != 0)
        .collect();
    let src_sock = canonical(SocketAddr::new(src_ip, direct_port));
    if is_tailscale_ip(src_sock.ip()) {
        // 对端经由 Tailscale 隧道回包：仅保留已验证的 Tailscale 地址，剔除未在当前局域网验证过的私网 LAN 段，
        // 避免第二波探测 merge 或列表展示时把 Tailscale 设备误判为局域网。
        addrs.retain(|a| is_tailscale_ip(a.ip()));
        addrs.retain(|a| *a != src_sock);
        addrs.insert(0, src_sock);
    } else {
        addrs.sort_by_key(|a| path_rank(classify_peer(*a)));
        // 优先把实际回包的已验证局域网源地址置顶，避免被控端存在多网卡/虚拟网段（如 WSL/Hyper-V）时
        // 列表把不可达内网 IP 排在首位导致点击局域网直连超时。
        if is_lan_ip(src_sock.ip()) || src_sock.ip().is_loopback() {
            addrs.retain(|a| *a != src_sock);
            addrs.insert(0, src_sock);
        }
    }
    addrs.dedup();
    let path_kind = addrs
        .first()
        .copied()
        .map(classify_peer)
        .unwrap_or_else(|| classify_peer(src_sock));
    DiscoveredHost {
        host_name,
        os,
        host_key,
        direct_port,
        addrs: addrs.into_iter().map(|a| a.to_string()).collect(),
        path_kind,
    }
}

fn merge_discovered(prev: &mut DiscoveredHost, next: &DiscoveredHost) {
    let has_verified_lan = prev.path_kind == PathKind::Lan || next.path_kind == PathKind::Lan;
    for a in &next.addrs {
        if !prev.addrs.contains(a) {
            prev.addrs.push(a.clone());
        }
    }
    let mut parsed: Vec<SocketAddr> = prev
        .addrs
        .iter()
        .filter_map(|s| s.parse::<SocketAddr>().ok())
        .collect();
    if !has_verified_lan {
        // 双方均非真实局域网回包时，剔除未验证的私网 LAN 地址并始终保持 Tailscale 主地址与 path_kind
        parsed.retain(|a| is_tailscale_ip(a.ip()) || !is_lan_ip(a.ip()));
        parsed.sort_by_key(|a| if is_tailscale_ip(a.ip()) { 0u8 } else { 1u8 });
    } else {
        parsed.sort_by_key(|a| path_rank(classify_peer(*a)));
    }
    parsed.dedup();
    if let Some(first) = parsed.first() {
        prev.path_kind = classify_peer(*first);
    }
    prev.addrs = parsed.into_iter().map(|a| a.to_string()).collect();
}

fn path_rank(k: PathKind) -> u8 {
    match k {
        PathKind::Lan => 0,
        PathKind::Tailscale => 1,
        PathKind::P2p => 2,
        PathKind::Relay => 3,
    }
}

fn encode_query(nonce: u32) -> Vec<u8> {
    let mut out = Vec::from(MAGIC.as_slice());
    let mut enc = minicbor::Encoder::new(&mut out);
    let _ = enc.array(2).and_then(|e| e.u8(TAG_QUERY)?.u32(nonce));
    out
}

fn decode_query(buf: &[u8]) -> Option<u32> {
    let body = buf.strip_prefix(MAGIC)?;
    let mut dec = minicbor::Decoder::new(body);
    let len = dec.array().ok()??;
    if len < 2 {
        return None;
    }
    let tag = dec.u8().ok()?;
    if tag != TAG_QUERY {
        return None;
    }
    dec.u32().ok()
}

fn encode_reply(
    nonce: u32,
    host_name: &str,
    os: &str,
    host_key: &str,
    direct_port: u16,
    addrs: &[String],
) -> Vec<u8> {
    let mut out = Vec::from(MAGIC.as_slice());
    let mut enc = minicbor::Encoder::new(&mut out);
    let _ = enc.array(7).and_then(|e| {
        let e = e
            .u8(TAG_REPLY)?
            .u32(nonce)?
            .str(host_name)?
            .str(os)?
            .str(host_key)?
            .u16(direct_port)?
            .array(addrs.len() as u64)?;
        for a in addrs {
            e.str(a)?;
        }
        Ok(())
    });
    out
}

fn decode_reply(buf: &[u8]) -> Option<(u32, String, String, String, u16, Vec<String>)> {
    let body = buf.strip_prefix(MAGIC)?;
    let mut dec = minicbor::Decoder::new(body);
    let len = dec.array().ok()??;
    if len < 7 {
        return None;
    }
    if dec.u8().ok()? != TAG_REPLY {
        return None;
    }
    let nonce = dec.u32().ok()?;
    let host_name = dec.str().ok()?.chars().take(64).collect();
    let os = dec.str().ok()?.chars().take(32).collect();
    let host_key = dec.str().ok()?.chars().take(128).collect();
    let direct_port = dec.u16().ok()?;
    let count = dec.array().ok()??.min(16);
    let mut addrs = Vec::with_capacity(count as usize);
    for _ in 0..count {
        if let Ok(a) = dec.str() {
            addrs.push(a.to_string());
        }
    }
    Some((nonce, host_name, os, host_key, direct_port, addrs))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn known_peer_discovery_finishes_on_the_matching_reply() {
        let (_resp, port) =
            LanResponder::start_on(0, "TestHost".into(), "linux".into(), "ab".repeat(32), 4434)
                .expect("loopback responder binds");
        let target = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
        let found = tokio::time::timeout(
            Duration::from_secs(1),
            scan(
                port,
                vec![target],
                vec![],
                Duration::from_secs(4),
                Some(&"AB".repeat(32)),
            ),
        )
        .await
        .expect("known peer should not wait for the scan deadline");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].host_key, "ab".repeat(32));
        let unrelated = scan(
            port,
            vec![target],
            vec![],
            Duration::from_millis(100),
            Some(&"cd".repeat(32)),
        )
        .await;
        assert!(unrelated.is_empty());
    }

    #[tokio::test]
    async fn responder_and_scan_roundtrip_on_loopback() {
        let (_resp, scan_port) =
            LanResponder::start_on(0, "TestHost".into(), "linux".into(), "ab".repeat(32), 4434)
                .expect("loopback responder binds");

        let found = discover_lan_on(
            scan_port,
            vec![SocketAddr::from((Ipv4Addr::LOCALHOST, scan_port))],
            Duration::from_millis(300),
        )
        .await;

        assert_eq!(found.len(), 1);
        let host = &found[0];
        assert_eq!(host.host_name, "TestHost");
        assert_eq!(host.os, "linux");
        assert_eq!(host.host_key, "ab".repeat(32));
        assert_eq!(host.direct_port, 4434);
        assert!(!host.addrs.is_empty());
        assert!(host.addrs[0].ends_with(":4434"));
    }

    #[test]
    fn extracts_tailscale_peer_ips_and_skips_self_and_quad100() {
        let sample = r#"
        HTTP/1.1 200 OK
        Content-Type: application/json

        {
          "Self": { "TailscaleIPs": ["100.88.1.10", "fd7a:115c:a1e0::1"] },
          "MagicDNSSuffix": "tail123.ts.net",
          "Peer": {
            "nodekey:aaa": { "HostName": "office-pc", "TailscaleIPs": ["100.101.42.7", "fd7a:115c:a1e0::2"] },
            "nodekey:bbb": { "HostName": "nas", "TailscaleIPs": ["100.64.0.9", "100.100.100.100", "192.168.1.5"] }
          }
        }
        "#;
        let self_ip: Ipv4Addr = "100.88.1.10".parse().unwrap();
        let peers = extract_tailscale_v4s(sample, Some(self_ip));
        let expected: BTreeSet<Ipv4Addr> = [
            "100.64.0.9".parse().unwrap(),
            "100.101.42.7".parse().unwrap(),
        ]
        .into_iter()
        .collect();
        assert_eq!(peers, expected);
    }

    #[test]
    fn extracts_tailscale_ipv6_peers_and_skips_self_and_non_tailnet_addresses() {
        let IpAddr::V6(self_octets) = crate::direct::TAILSCALE_V6.ip() else {
            unreachable!();
        };
        let mut first_peer_octets = self_octets.octets();
        let mut second_peer_octets = self_octets.octets();
        let mut outside_tailnet_octets = self_octets.octets();
        first_peer_octets[15] = 1;
        second_peer_octets[15] = 2;
        outside_tailnet_octets[0] = 0xfd;
        outside_tailnet_octets[1] = 0x00;
        let self_ip = Ipv6Addr::from(self_octets);
        let first_peer = Ipv6Addr::from(first_peer_octets);
        let second_peer = Ipv6Addr::from(second_peer_octets);
        let outside_tailnet = Ipv6Addr::from(outside_tailnet_octets);
        let sample = format!(
            r#"{{"Self":{{"TailscaleIPs":["{self_ip}"]}},"Peer":{{"a":{{"TailscaleIPs":["{first_peer}"]}},"b":{{"TailscaleIPs":["{second_peer}","{outside_tailnet}"]}}}}}}"#
        );
        let peers = extract_tailscale_peer_ips_v6(&sample, Some(self_ip));
        let expected: BTreeSet<Ipv6Addr> = [first_peer, second_peer].into_iter().collect();
        assert_eq!(peers, expected);
    }

    #[test]
    fn tailscale_ipv6_reply_keeps_a_dialable_tailnet_address() {
        let IpAddr::V6(service) = crate::direct::TAILSCALE_V6.ip() else { unreachable!() };
        let mut octets = service.octets();
        octets[15] = 0x20;
        let peer = IpAddr::V6(Ipv6Addr::from(octets));
        let endpoint = SocketAddr::new(peer, 4434).to_string();
        let host = normalize_discovered(
            "MacHost".into(), "macos".into(), "34".repeat(32), 4434,
            vec![SocketAddr::new(Ipv4Addr::LOCALHOST.into(), 4434).to_string(), endpoint.clone()], peer,
        );
        assert_eq!(host.path_kind, PathKind::Tailscale);
        assert_eq!(host.addrs, vec![endpoint]);
        assert!(host.addrs[0].parse::<SocketAddr>().is_ok());
    }

    #[tokio::test]
    async fn responder_and_scan_roundtrip_over_ipv6_loopback() {
        let Some((_responder, scan_port)) = LanResponder::start_on(
            0,
            "TestHostV6".into(),
            "macos".into(),
            "12".repeat(32),
            4434,
        ) else {
            // Some CI hosts disable IPv6 loopback. The IPv6 peer extraction test still runs there.
            return;
        };

        let found = discover_lan_on(
            scan_port,
            vec![SocketAddr::new(IpAddr::V6(Ipv6Addr::LOCALHOST), scan_port)],
            Duration::from_millis(300),
        )
        .await;

        assert_eq!(found.len(), 1);
        assert_eq!(found[0].host_name, "TestHostV6");
        assert_eq!(found[0].path_kind, PathKind::Lan);
    }

    #[test]
    fn tailscale_source_reply_prioritizes_tailscale_addr_over_unreachable_lan_subnet() {
        let mut host = normalize_discovered(
            "RemotePC".into(),
            "windows".into(),
            "cd".repeat(32),
            4434,
            vec!["192.168.3.59:4434".into(), "100.92.15.8:4434".into()],
            IpAddr::V4("100.92.15.8".parse().unwrap()),
        );
        assert_eq!(host.path_kind, PathKind::Tailscale);
        assert_eq!(host.addrs, vec!["100.92.15.8:4434".to_string()]);

        // 模拟 420ms 第二波探测回包合并：仍保持 Tailscale，不被误判为局域网
        let wave2 = normalize_discovered(
            "RemotePC".into(),
            "windows".into(),
            "cd".repeat(32),
            4434,
            vec!["192.168.3.59:4434".into(), "100.92.15.8:4434".into()],
            IpAddr::V4("100.92.15.8".parse().unwrap()),
        );
        merge_discovered(&mut host, &wave2);
        assert_eq!(host.path_kind, PathKind::Tailscale);
        assert_eq!(host.addrs, vec!["100.92.15.8:4434".to_string()]);

        // 若同一台设备同时也经真实物理局域网应答，才合法升级为局域网并保留 Tailscale 兜底
        let lan_reply = normalize_discovered(
            "RemotePC".into(),
            "windows".into(),
            "cd".repeat(32),
            4434,
            vec!["192.168.3.59:4434".into(), "100.92.15.8:4434".into()],
            IpAddr::V4("192.168.3.59".parse().unwrap()),
        );
        merge_discovered(&mut host, &lan_reply);
        assert_eq!(host.path_kind, PathKind::Lan);
        assert_eq!(host.addrs[0], "192.168.3.59:4434");
        assert!(host.addrs.contains(&"100.92.15.8:4434".to_string()));
    }

    #[test]
    fn lan_reply_promotes_verified_source_ip_ahead_of_other_lan_nics() {
        let host = normalize_discovered(
            "DualNicPC".into(),
            "windows".into(),
            "ef".repeat(32),
            4434,
            vec!["172.24.0.1:4434".into(), "192.168.3.59:4434".into()],
            IpAddr::V4("192.168.3.59".parse().unwrap()),
        );
        assert_eq!(host.path_kind, PathKind::Lan);
        assert_eq!(host.addrs[0], "192.168.3.59:4434");
    }

    #[test]
    fn self_reply_filter_excludes_local_lan_tailscale_and_loopback() {
        let self_ips: BTreeSet<IpAddr> = [
            "192.168.3.10".parse().unwrap(),
            "100.88.1.10".parse().unwrap(),
        ]
        .into_iter()
        .collect();
        assert!(is_self_reply("127.0.0.1".parse().unwrap(), &[], &self_ips));
        assert!(is_self_reply(
            "192.168.3.10".parse().unwrap(),
            &["192.168.3.10:4434".into()],
            &self_ips
        ));
        assert!(is_self_reply(
            "100.88.1.10".parse().unwrap(),
            &["100.88.1.10:4434".into()],
            &self_ips
        ));
        assert!(!is_self_reply(
            "192.168.3.59".parse().unwrap(),
            &["192.168.3.59:4434".into()],
            &self_ips
        ));
        assert!(!is_self_reply(
            "100.92.15.8".parse().unwrap(),
            &["100.92.15.8:4434".into()],
            &self_ips
        ));
    }
}
