//! 零依赖 UPnP IGDv1/v2 + RFC 6886 NAT-PMP + RFC 6887 PCP 自动端口映射。
//!
//! 家用路由器开启 UPnP / NAT-PMP / PCP 时，自动为 QUIC 直连端口映射公网 UDP 端口（等价于 Full Cone NAT1），
//! 即使对端处于无 IPv6 的随机对称型 NAT（NAT4）也能直接打通直连。
//! 全程通过物理局域网网卡直达真实网关，免疫 Clash/Mihomo TUN Fake-IP 与 WSL/VMware 虚拟网卡组播劫持；
//! 路由器不支持或禁用时在 ~1 秒内静默返回 `None`，不影响任何流程。

use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, SocketAddrV4};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use rand::RngCore;
use socket2::{Domain, Protocol, Socket, Type};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpStream, UdpSocket};
use tracing::debug;

const SSDP_ADDR: SocketAddr = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::new(239, 255, 255, 250), 1900));
const SSDP_TIMEOUT: Duration = Duration::from_millis(550);
const HTTP_TIMEOUT: Duration = Duration::from_millis(1200);
const MAX_XML_BYTES: usize = 128 * 1024;
const CACHE_HIT_TTL: Duration = Duration::from_secs(900); // 成功映射在 15 分钟内复用
const CACHE_MISS_TTL: Duration = Duration::from_secs(30); // 未发现路由器时 30 秒后允许重试（适应切网）

const SERVICE_TYPES: &[&str] = &[
    "urn:schemas-upnp-org:service:WANIPConnection:2",
    "urn:schemas-upnp-org:service:WANIPConnection:1",
    "urn:schemas-upnp-org:service:WANPPPConnection:1",
];

struct CacheEntry {
    at: Instant,
    mapped: Option<SocketAddr>,
}

static CACHE: LazyLock<Mutex<HashMap<u16, CacheEntry>>> = LazyLock::new(Mutex::default);
static IN_FLIGHT: LazyLock<Mutex<HashSet<u16>>> = LazyLock::new(Mutex::default);

/// 后台异步预探测并缓存 `local_port` 的 UPnP / NAT-PMP / PCP 映射（去重、零阻塞）
pub(crate) fn spawn_prefetch(local_port: u16) {
    spawn_prefetch_inner(local_port, false);
}

fn spawn_prefetch_inner(local_port: u16, force: bool) {
    if local_port == 0 {
        return;
    }
    if !force {
        let cache = CACHE.lock().unwrap();
        if let Some(entry) = cache.get(&local_port) {
            let ttl = if entry.mapped.is_some() {
                CACHE_HIT_TTL
            } else {
                CACHE_MISS_TTL
            };
            if entry.at.elapsed() < ttl {
                return;
            }
        }
    }
    if !IN_FLIGHT.lock().unwrap().insert(local_port) {
        return;
    }
    tokio::spawn(async move {
        struct Guard(u16);
        impl Drop for Guard {
            fn drop(&mut self) {
                IN_FLIGHT.lock().unwrap().remove(&self.0);
            }
        }
        let _guard = Guard(local_port);
        let _ = try_map_udp_inner(local_port, force).await;
    });
}

/// 0ms 读取已缓存的 UPnP / NAT-PMP / PCP 映射；若尚未就绪则触发后台预取并立即返回 `None`
pub(crate) fn cached_map_udp(local_port: u16) -> Option<SocketAddr> {
    cached_map_udp_refresh(local_port, false)
}

/// 同 [`cached_map_udp`]；当 `force_refresh` 为 true（如重试轮次/网络切换后）且上次未命中时，
/// 立即忽略 miss 缓存并在后台重新探测家用路由器映射。
pub(super) fn cached_map_udp_refresh(local_port: u16, force_refresh: bool) -> Option<SocketAddr> {
    if local_port == 0 {
        return None;
    }
    {
        let cache = CACHE.lock().unwrap();
        if let Some(entry) = cache.get(&local_port) {
            if let Some(mapped) = entry.mapped
                && entry.at.elapsed() < CACHE_HIT_TTL
            {
                return Some(mapped);
            }
            if !force_refresh && entry.at.elapsed() < CACHE_MISS_TTL {
                return None;
            }
        }
    }
    spawn_prefetch_inner(local_port, force_refresh);
    None
}

/// 尝试通过局域网 UPnP IGD / NAT-PMP / PCP 映射 UDP `local_port`，成功时返回路由器公网 `IP:port`。
async fn try_map_udp_inner(local_port: u16, force: bool) -> Option<SocketAddr> {
    if local_port == 0 {
        return None;
    }
    if !force {
        let cache = CACHE.lock().unwrap();
        if let Some(entry) = cache.get(&local_port) {
            let ttl = if entry.mapped.is_some() {
                CACHE_HIT_TTL
            } else {
                CACHE_MISS_TTL
            };
            if entry.at.elapsed() < ttl {
                return entry.mapped;
            }
        }
    }

    let gateways = tokio::task::spawn_blocking(crate::nic::physical_lan_v4_gateways)
        .await
        .unwrap_or_default();

    let mapped = tokio::time::timeout(Duration::from_millis(2500), async {
        let upnp = discover_and_map(local_port, &gateways);
        let pmp = nat_pmp_map(local_port, &gateways);
        let pcp = pcp_map(local_port, &gateways);
        tokio::pin!(upnp);
        tokio::pin!(pmp);
        tokio::pin!(pcp);
        let mut upnp_done = false;
        let mut pmp_done = false;
        let mut pcp_done = false;
        loop {
            tokio::select! {
                res = &mut upnp, if !upnp_done => {
                    upnp_done = true;
                    if let Some(addr) = res {
                        return Some(addr);
                    }
                    if pmp_done && pcp_done { return None; }
                }
                res = &mut pmp, if !pmp_done => {
                    pmp_done = true;
                    if let Some(addr) = res {
                        return Some(addr);
                    }
                    if upnp_done && pcp_done { return None; }
                }
                res = &mut pcp, if !pcp_done => {
                    pcp_done = true;
                    if let Some(addr) = res {
                        return Some(addr);
                    }
                    if upnp_done && pmp_done { return None; }
                }
            }
        }
    })
    .await
    .ok()
    .flatten();

    CACHE.lock().unwrap().insert(
        local_port,
        CacheEntry {
            at: Instant::now(),
            mapped,
        },
    );
    if let Some(addr) = mapped {
        debug!(%addr, local_port, "UPnP/NAT-PMP/PCP UDP port mapping active");
    }
    mapped
}

fn candidate_gateways(gateways: &[(Ipv4Addr, Ipv4Addr)]) -> Vec<(Ipv4Addr, Ipv4Addr)> {
    if !gateways.is_empty() {
        return gateways.to_vec();
    }
    let Some(local_ip) = local_ip_for(SocketAddr::new(IpAddr::V4(Ipv4Addr::new(223, 5, 5, 5)), 53))
    else {
        return Vec::new();
    };
    if !local_ip.is_private() || crate::nic::is_fake_ip(IpAddr::V4(local_ip)) {
        return Vec::new();
    }
    let o = local_ip.octets();
    vec![(local_ip, Ipv4Addr::new(o[0], o[1], o[2], 1))]
}

fn bind_lan_udp(lan_ip: Ipv4Addr) -> Option<UdpSocket> {
    let sock = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP)).ok()?;
    #[cfg(target_os = "android")]
    crate::udp::bind_socket_to_android_physical(&sock);
    sock.bind(&SocketAddr::V4(SocketAddrV4::new(lan_ip, 0)).into())
        .ok()?;
    let std_sock: std::net::UdpSocket = sock.into();
    std_sock.set_nonblocking(true).ok()?;
    UdpSocket::from_std(std_sock).ok()
}

/// 零依赖 RFC 6886 NAT-PMP 端口映射（OpenWrt / 小米 / 华硕 / Apple 等家用路由器 2ms 级 Full Cone 映射）
async fn nat_pmp_map(local_port: u16, gateways: &[(Ipv4Addr, Ipv4Addr)]) -> Option<SocketAddr> {
    for (lan_ip, gw_ip) in candidate_gateways(gateways) {
        let gw = SocketAddr::V4(SocketAddrV4::new(gw_ip, 5351));
        let Some(sock) = bind_lan_udp(lan_ip) else {
            continue;
        };
        if sock.connect(gw).await.is_err() {
            continue;
        }

        // 1. 查询路由器外网 IP（opcode 0）
        let mut buf = [0u8; 32];
        if sock.send(&[0u8, 0u8]).await.is_err() {
            continue;
        }
        let Ok(Ok(n)) = tokio::time::timeout(Duration::from_millis(240), sock.recv(&mut buf)).await
        else {
            continue;
        };
        if n < 12 || buf[0] != 0 || buf[1] != 128 || buf[2] != 0 || buf[3] != 0 {
            continue;
        }
        let ext_ip = Ipv4Addr::new(buf[8], buf[9], buf[10], buf[11]);
        if !super::stun::is_public_v4(IpAddr::V4(ext_ip)) {
            continue;
        }

        // 2. 请求 UDP 端口映射（opcode 1，租期 3600 秒）
        let mut req = [0u8; 12];
        req[0] = 0;
        req[1] = 1; // UDP
        req[4..6].copy_from_slice(&local_port.to_be_bytes());
        req[6..8].copy_from_slice(&local_port.to_be_bytes());
        req[8..12].copy_from_slice(&3600u32.to_be_bytes());
        if sock.send(&req).await.is_err() {
            continue;
        }
        let Ok(Ok(n)) = tokio::time::timeout(Duration::from_millis(240), sock.recv(&mut buf)).await
        else {
            continue;
        };
        if n < 16 || buf[0] != 0 || buf[1] != 129 || buf[2] != 0 || buf[3] != 0 {
            continue;
        }
        let mapped_port = u16::from_be_bytes([buf[10], buf[11]]);
        if mapped_port != 0 {
            return Some(SocketAddr::new(IpAddr::V4(ext_ip), mapped_port));
        }
    }
    None
}

fn build_pcp_map_request(lan_ip: Ipv4Addr, local_port: u16, nonce: [u8; 12]) -> [u8; 60] {
    let mut req = [0u8; 60];
    req[0] = 2; // PCP version 2 (RFC 6887)
    req[1] = 1; // opcode MAP (R=0)
    req[4..8].copy_from_slice(&3600u32.to_be_bytes()); // lifetime = 3600s
    req[8..24].copy_from_slice(&lan_ip.to_ipv6_mapped().octets());
    req[24..36].copy_from_slice(&nonce);
    req[36] = 17; // UDP
    req[40..42].copy_from_slice(&local_port.to_be_bytes()); // internal port
    req[42..44].copy_from_slice(&local_port.to_be_bytes()); // suggested external port
    req[44..60].copy_from_slice(&Ipv4Addr::UNSPECIFIED.to_ipv6_mapped().octets());
    req
}

fn parse_pcp_map_response(buf: &[u8], expected_nonce: &[u8; 12]) -> Option<SocketAddr> {
    if buf.len() < 60 {
        return None;
    }
    // version=2, R=1|MAP=1 (0x81), result=SUCCESS (0)
    if buf[0] != 2 || buf[1] != 0x81 || buf[3] != 0 {
        return None;
    }
    if &buf[24..36] != expected_nonce {
        return None;
    }
    let assigned_port = u16::from_be_bytes([buf[42], buf[43]]);
    if assigned_port == 0 {
        return None;
    }
    let mut ip_bytes = [0u8; 16];
    ip_bytes.copy_from_slice(&buf[44..60]);
    let ip = IpAddr::V6(Ipv6Addr::from(ip_bytes)).to_canonical();
    let valid = match ip {
        IpAddr::V4(_) => super::stun::is_public_v4(ip),
        IpAddr::V6(v6) => super::stun::is_global_v6(v6),
    };
    valid.then_some(SocketAddr::new(ip, assigned_port))
}

/// 零依赖 RFC 6887 PCP v2 MAP 端口映射（现代 OpenWrt / ASUS / UniFi / ISP 网关）
async fn pcp_map(local_port: u16, gateways: &[(Ipv4Addr, Ipv4Addr)]) -> Option<SocketAddr> {
    for (lan_ip, gw_ip) in candidate_gateways(gateways) {
        let gw = SocketAddr::V4(SocketAddrV4::new(gw_ip, 5351));
        let Some(sock) = bind_lan_udp(lan_ip) else {
            continue;
        };
        if sock.connect(gw).await.is_err() {
            continue;
        }
        let mut nonce = [0u8; 12];
        rand::rng().fill_bytes(&mut nonce);
        let req = build_pcp_map_request(lan_ip, local_port, nonce);
        if sock.send(&req).await.is_err() {
            continue;
        }
        let mut buf = [0u8; 128];
        let Ok(Ok(n)) = tokio::time::timeout(Duration::from_millis(260), sock.recv(&mut buf)).await
        else {
            continue;
        };
        if let Some(mapped) = parse_pcp_map_response(&buf[..n], &nonce) {
            return Some(mapped);
        }
    }
    None
}

async fn discover_and_map(
    local_port: u16,
    gateways: &[(Ipv4Addr, Ipv4Addr)],
) -> Option<SocketAddr> {
    let locations = ssdp_discover(gateways).await;
    for location in locations {
        if let Some(mapped) = map_igd_location(&location, local_port).await {
            return Some(mapped);
        }
    }
    None
}

async fn map_igd_location(location: &str, local_port: u16) -> Option<SocketAddr> {
    let (host, port, path) = parse_http_url(location)?;
    let router_addr: SocketAddr = tokio::net::lookup_host((host.as_str(), port))
        .await
        .ok()?
        .find(|a| a.is_ipv4())?;

    let local_ip = local_ip_for(router_addr)?;
    if crate::nic::is_fake_ip(IpAddr::V4(local_ip)) {
        return None;
    }
    let desc_xml = http_get(router_addr, &host, port, &path).await?;
    let (service_type, control_path) = extract_control_url(&desc_xml, &path)?;

    // 1. 优先请求与本机同端口的 UDP 映射；若路由器报端口冲突（如 718），自动改试备用外部端口
    let alt_port = local_port.wrapping_add(10000).max(10000);
    let mut mapped_port = None;
    for ext_port in [local_port, alt_port] {
        let add_body = format!(
            "<?xml version=\"1.0\"?>\
             <s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" \
             s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\">\
             <s:Body><u:AddPortMapping xmlns:u=\"{service_type}\">\
             <NewRemoteHost></NewRemoteHost>\
             <NewExternalPort>{ext_port}</NewExternalPort>\
             <NewProtocol>UDP</NewProtocol>\
             <NewInternalPort>{local_port}</NewInternalPort>\
             <NewInternalClient>{local_ip}</NewInternalClient>\
             <NewEnabled>1</NewEnabled>\
             <NewPortMappingDescription>AirhandDirect</NewPortMappingDescription>\
             <NewLeaseDuration>3600</NewLeaseDuration>\
             </u:AddPortMapping></s:Body></s:Envelope>"
        );
        if soap_post(
            router_addr,
            &host,
            port,
            &control_path,
            &format!("\"{service_type}#AddPortMapping\""),
            &add_body,
        )
        .await
        .is_some()
        {
            mapped_port = Some(ext_port);
            break;
        }
    }
    let mapped_port = mapped_port?;

    // 2. 查询路由器外网 IP
    let ip_body = format!(
        "<?xml version=\"1.0\"?>\
         <s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" \
         s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\">\
         <s:Body><u:GetExternalIPAddress xmlns:u=\"{service_type}\"/>\
         </s:Body></s:Envelope>"
    );
    let ip_resp = soap_post(
        router_addr,
        &host,
        port,
        &control_path,
        &format!("\"{service_type}#GetExternalIPAddress\""),
        &ip_body,
    )
    .await?;
    let ext_ip: Ipv4Addr = extract_xml_tag(&ip_resp, "NewExternalIPAddress")?
        .trim()
        .parse()
        .ok()?;
    if !super::stun::is_public_v4(IpAddr::V4(ext_ip)) {
        return None;
    }
    Some(SocketAddr::new(IpAddr::V4(ext_ip), mapped_port))
}

fn open_ssdp_socket(lan_ip: Option<Ipv4Addr>) -> Option<UdpSocket> {
    let sock = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP)).ok()?;
    #[cfg(target_os = "android")]
    crate::udp::bind_socket_to_android_physical(&sock);
    let bind_ip = lan_ip.unwrap_or(Ipv4Addr::UNSPECIFIED);
    sock.bind(&SocketAddr::V4(SocketAddrV4::new(bind_ip, 0)).into())
        .ok()?;
    if let Some(ip) = lan_ip {
        let _ = sock.set_multicast_if_v4(&ip);
    }
    let std_sock: std::net::UdpSocket = sock.into();
    std_sock.set_nonblocking(true).ok()?;
    UdpSocket::from_std(std_sock).ok()
}

async fn ssdp_discover(gateways: &[(Ipv4Addr, Ipv4Addr)]) -> Vec<String> {
    let mut lan_ips: Vec<Ipv4Addr> = Vec::new();
    for &(lan_ip, _) in gateways {
        if !lan_ips.contains(&lan_ip) {
            lan_ips.push(lan_ip);
        }
    }
    let mut sockets = Vec::new();
    for ip in lan_ips.into_iter().take(2) {
        if let Some(s) = open_ssdp_socket(Some(ip)) {
            sockets.push(s);
        }
    }
    if sockets.is_empty()
        && let Some(s) = open_ssdp_socket(None)
    {
        sockets.push(s);
    }
    if sockets.is_empty() {
        return Vec::new();
    }

    const SEARCH_TARGETS: &[&str] = &[
        "urn:schemas-upnp-org:device:InternetGatewayDevice:1",
        "urn:schemas-upnp-org:device:InternetGatewayDevice:2",
        "urn:schemas-upnp-org:service:WANIPConnection:1",
        "urn:schemas-upnp-org:service:WANPPPConnection:1",
    ];
    for sock in &sockets {
        for st in SEARCH_TARGETS {
            let msg = format!(
                "M-SEARCH * HTTP/1.1\r\n\
                 HOST: 239.255.255.250:1900\r\n\
                 MAN: \"ssdp:discover\"\r\n\
                 MX: 1\r\n\
                 ST: {st}\r\n\r\n"
            );
            let _ = sock.send_to(msg.as_bytes(), SSDP_ADDR).await;
        }
    }

    let mut locations: Vec<String> = Vec::new();
    let deadline = Instant::now() + SSDP_TIMEOUT;
    let mut tasks = tokio::task::JoinSet::new();
    for sock in sockets {
        tasks.spawn(async move {
            let mut found = Vec::new();
            let mut buf = [0u8; 2048];
            while let Some(rem) = deadline.checked_duration_since(Instant::now()) {
                let Ok(Ok((n, _))) = tokio::time::timeout(rem, sock.recv_from(&mut buf)).await
                else {
                    break;
                };
                let text = String::from_utf8_lossy(&buf[..n]);
                for line in text.lines() {
                    if let Some((k, v)) = line.split_once(':')
                        && k.trim().eq_ignore_ascii_case("location")
                    {
                        let loc = v.trim();
                        if loc.starts_with("http://") && !found.iter().any(|x| x == loc) {
                            found.push(loc.to_owned());
                            if found.len() >= 6 {
                                return found;
                            }
                        }
                    }
                }
            }
            found
        });
    }
    while let Some(Ok(list)) = tasks.join_next().await {
        for loc in list {
            if !locations.contains(&loc) {
                locations.push(loc);
            }
        }
    }
    locations
}

fn local_ip_for(router: SocketAddr) -> Option<Ipv4Addr> {
    let s = std::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    #[cfg(target_os = "android")]
    crate::udp::bind_socket_to_android_physical(&s);
    s.connect(router).ok()?;
    match s.local_addr().ok()?.ip() {
        IpAddr::V4(v4) if !v4.is_loopback() && !v4.is_unspecified() => Some(v4),
        _ => None,
    }
}

fn parse_http_url(url: &str) -> Option<(String, u16, String)> {
    let rest = url.strip_prefix("http://")?;
    let (hostport, path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, "/"),
    };
    let (host, port) = match hostport.rsplit_once(':') {
        Some((h, p)) => (h.to_owned(), p.parse::<u16>().ok()?),
        None => (hostport.to_owned(), 80),
    };
    if host.is_empty() {
        return None;
    }
    Some((host, port, path.to_owned()))
}

async fn http_get(addr: SocketAddr, host: &str, port: u16, path: &str) -> Option<String> {
    let mut stream = tokio::time::timeout(HTTP_TIMEOUT, TcpStream::connect(addr))
        .await
        .ok()?
        .ok()?;
    let req = format!(
        "GET {path} HTTP/1.0\r\nHost: {host}:{port}\r\nConnection: close\r\n\r\n"
    );
    tokio::time::timeout(HTTP_TIMEOUT, stream.write_all(req.as_bytes()))
        .await
        .ok()?
        .ok()?;
    read_http_body(&mut stream).await
}

async fn soap_post(
    addr: SocketAddr,
    host: &str,
    port: u16,
    path: &str,
    soap_action: &str,
    body: &str,
) -> Option<String> {
    let mut stream = tokio::time::timeout(HTTP_TIMEOUT, TcpStream::connect(addr))
        .await
        .ok()?
        .ok()?;
    let req = format!(
        "POST {path} HTTP/1.0\r\n\
         Host: {host}:{port}\r\n\
         Content-Type: text/xml; charset=\"utf-8\"\r\n\
         SOAPAction: {soap_action}\r\n\
         Content-Length: {}\r\n\
         Connection: close\r\n\r\n\
         {body}",
        body.len()
    );
    tokio::time::timeout(HTTP_TIMEOUT, stream.write_all(req.as_bytes()))
        .await
        .ok()?
        .ok()?;
    read_http_body(&mut stream).await
}

async fn read_http_body(stream: &mut TcpStream) -> Option<String> {
    let mut raw = Vec::new();
    let mut buf = [0u8; 4096];
    let deadline = Instant::now() + HTTP_TIMEOUT;
    while raw.len() < MAX_XML_BYTES {
        let rem = deadline.checked_duration_since(Instant::now())?;
        let n = tokio::time::timeout(rem, stream.read(&mut buf))
            .await
            .ok()?
            .ok()?;
        if n == 0 {
            break;
        }
        raw.extend_from_slice(&buf[..n]);
    }
    let text = String::from_utf8_lossy(&raw);
    let (hdr, body) = text.split_once("\r\n\r\n")?;
    let status_line = hdr.lines().next()?;
    if !status_line.contains(" 200 ") {
        return None;
    }
    Some(body.to_owned())
}

fn extract_control_url(xml: &str, base_path: &str) -> Option<(String, String)> {
    let mut rest = xml;
    while let Some(s_idx) = rest.find("<service>") {
        let after = &rest[s_idx + 9..];
        let Some(e_idx) = after.find("</service>") else {
            break;
        };
        let block = &after[..e_idx];
        rest = &after[e_idx + 10..];
        let Some(st) = extract_xml_tag(block, "serviceType") else {
            continue;
        };
        let st = st.trim();
        if !SERVICE_TYPES.iter().any(|want| st.eq_ignore_ascii_case(want)) {
            continue;
        }
        let Some(ctrl) = extract_xml_tag(block, "controlURL") else {
            continue;
        };
        let ctrl = ctrl.trim();
        let path = if ctrl.starts_with('/') {
            ctrl.to_owned()
        } else if let Some((_, _, p)) = parse_http_url(ctrl) {
            p
        } else {
            let dir = base_path.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
            format!("{dir}/{ctrl}")
        };
        return Some((st.to_owned(), path));
    }
    None
}

fn extract_xml_tag<'a>(xml: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    if let Some(s) = xml.find(&open) {
        let after = &xml[s + open.len()..];
        if let Some(e) = after.find(&close) {
            return Some(&after[..e]);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pcp_v2_map_request_and_response_roundtrip() {
        let lan = Ipv4Addr::new(192, 168, 1, 42);
        let nonce = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12];
        let req = build_pcp_map_request(lan, 4434, nonce);
        assert_eq!(req[0], 2);
        assert_eq!(req[1], 1);
        assert_eq!(req[36], 17);
        assert_eq!(u16::from_be_bytes([req[40], req[41]]), 4434);
        assert_eq!(&req[24..36], &nonce);

        let mut resp = [0u8; 60];
        resp[0] = 2;
        resp[1] = 0x81;
        resp[3] = 0;
        resp[24..36].copy_from_slice(&nonce);
        resp[42..44].copy_from_slice(&54434u16.to_be_bytes());
        resp[44..60].copy_from_slice(&Ipv4Addr::new(203, 0, 113, 77).to_ipv6_mapped().octets());
        assert_eq!(
            parse_pcp_map_response(&resp, &nonce),
            Some("203.0.113.77:54434".parse().unwrap())
        );

        // Wrong nonce / error code / private IP must be rejected
        assert_eq!(parse_pcp_map_response(&resp, &[0u8; 12]), None);
        let mut err_resp = resp;
        err_resp[3] = 7;
        assert_eq!(parse_pcp_map_response(&err_resp, &nonce), None);
        let mut priv_resp = resp;
        priv_resp[44..60]
            .copy_from_slice(&Ipv4Addr::new(192, 168, 0, 1).to_ipv6_mapped().octets());
        assert_eq!(parse_pcp_map_response(&priv_resp, &nonce), None);
    }

    #[test]
    fn extracts_wanppp_and_igd2_control_urls() {
        let ppp_xml = "<root><service><serviceType>urn:schemas-upnp-org:service:WANPPPConnection:1</serviceType><controlURL>ctl/PPPConn</controlURL></service></root>";
        assert_eq!(
            extract_control_url(ppp_xml, "/igd/desc.xml"),
            Some((
                "urn:schemas-upnp-org:service:WANPPPConnection:1".to_string(),
                "/igd/ctl/PPPConn".to_string()
            ))
        );
        let igd2_xml = "<root><service><serviceType>urn:schemas-upnp-org:service:WANIPConnection:2</serviceType><controlURL>/upnp/control/WANIPConn1</controlURL></service></root>";
        assert_eq!(
            extract_control_url(igd2_xml, "/rootDesc.xml"),
            Some((
                "urn:schemas-upnp-org:service:WANIPConnection:2".to_string(),
                "/upnp/control/WANIPConn1".to_string()
            ))
        );
    }
}
