//! 零依赖 UPnP IGD 自动端口映射（SSDP + SOAP）。
//!
//! 家用路由器开启 UPnP 时，自动为 QUIC 直连端口映射公网 UDP 端口（等价于 Full Cone NAT1），
//! 即使对端处于无 IPv6 的随机对称型 NAT（NAT4）也能直接打通直连。
//! 路由器不支持或禁用 UPnP 时在 ~1 秒内静默返回 `None`，不影响任何流程。

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpStream, UdpSocket};
use tracing::debug;

const SSDP_ADDR: SocketAddr = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::new(239, 255, 255, 250), 1900));
const SSDP_TIMEOUT: Duration = Duration::from_millis(500);
const HTTP_TIMEOUT: Duration = Duration::from_millis(1200);
const MAX_XML_BYTES: usize = 128 * 1024;
const CACHE_HIT_TTL: Duration = Duration::from_secs(900); // 成功映射在 15 分钟内复用
const CACHE_MISS_TTL: Duration = Duration::from_secs(45); // 未发现路由器时 45 秒后允许重试（适应切网）

const SERVICE_TYPES: &[&str] = &[
    "urn:schemas-upnp-org:service:WANIPConnection:1",
    "urn:schemas-upnp-org:service:WANIPConnection:2",
    "urn:schemas-upnp-org:service:WANPPPConnection:1",
];

struct CacheEntry {
    at: Instant,
    mapped: Option<SocketAddr>,
}

static CACHE: LazyLock<Mutex<HashMap<u16, CacheEntry>>> = LazyLock::new(Mutex::default);

/// 尝试通过局域网 UPnP IGD 映射 UDP `local_port`，成功时返回路由器公网 `IP:port`。
pub(super) async fn try_map_udp(local_port: u16) -> Option<SocketAddr> {
    if local_port == 0 {
        return None;
    }
    {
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

    let mapped = tokio::time::timeout(Duration::from_millis(2500), async {
        let upnp = discover_and_map(local_port);
        let pmp = nat_pmp_map(local_port);
        tokio::pin!(upnp);
        tokio::pin!(pmp);
        let mut upnp_done = false;
        let mut pmp_done = false;
        loop {
            tokio::select! {
                res = &mut upnp, if !upnp_done => {
                    upnp_done = true;
                    if let Some(addr) = res {
                        return Some(addr);
                    }
                    if pmp_done { return None; }
                }
                res = &mut pmp, if !pmp_done => {
                    pmp_done = true;
                    if let Some(addr) = res {
                        return Some(addr);
                    }
                    if upnp_done { return None; }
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
        debug!(%addr, local_port, "UPnP/NAT-PMP UDP port mapping active");
    }
    mapped
}

/// 零依赖 RFC 6886 NAT-PMP 端口映射（OpenWrt / 小米 / 华硕 / Apple 等家用路由器 2ms 级 Full Cone 映射）
async fn nat_pmp_map(local_port: u16) -> Option<SocketAddr> {
    let local_ip = local_ip_for(SocketAddr::new(IpAddr::V4(Ipv4Addr::new(223, 5, 5, 5)), 53))?;
    if !local_ip.is_private() {
        return None;
    }
    let o = local_ip.octets();
    let gw = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::new(o[0], o[1], o[2], 1), 5351));
    let sock = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).await.ok()?;
    sock.connect(gw).await.ok()?;

    // 1. 查询路由器外网 IP（opcode 0）
    let mut buf = [0u8; 32];
    sock.send(&[0u8, 0u8]).await.ok()?;
    let n = tokio::time::timeout(Duration::from_millis(250), sock.recv(&mut buf))
        .await
        .ok()?
        .ok()?;
    if n < 12 || buf[0] != 0 || buf[1] != 128 || buf[2] != 0 || buf[3] != 0 {
        return None;
    }
    let ext_ip = Ipv4Addr::new(buf[8], buf[9], buf[10], buf[11]);
    if !super::stun::is_public_v4(IpAddr::V4(ext_ip)) {
        return None;
    }

    // 2. 请求 UDP 端口映射（opcode 1，租期 3600 秒）
    let mut req = [0u8; 12];
    req[0] = 0;
    req[1] = 1; // UDP
    req[4..6].copy_from_slice(&local_port.to_be_bytes());
    req[6..8].copy_from_slice(&local_port.to_be_bytes());
    req[8..12].copy_from_slice(&3600u32.to_be_bytes());
    sock.send(&req).await.ok()?;
    let n = tokio::time::timeout(Duration::from_millis(250), sock.recv(&mut buf))
        .await
        .ok()?
        .ok()?;
    if n < 16 || buf[0] != 0 || buf[1] != 129 || buf[2] != 0 || buf[3] != 0 {
        return None;
    }
    let mapped_port = u16::from_be_bytes([buf[10], buf[11]]);
    if mapped_port == 0 {
        return None;
    }
    Some(SocketAddr::new(IpAddr::V4(ext_ip), mapped_port))
}

async fn discover_and_map(local_port: u16) -> Option<SocketAddr> {
    let location = ssdp_discover().await?;
    let (host, port, path) = parse_http_url(&location)?;
    let router_addr: SocketAddr = tokio::net::lookup_host((host.as_str(), port))
        .await
        .ok()?
        .find(|a| a.is_ipv4())?;

    let local_ip = local_ip_for(router_addr)?;
    let desc_xml = http_get(router_addr, &host, port, &path).await?;
    let (service_type, control_path) = extract_control_url(&desc_xml, &path)?;

    // 1. 请求 UPnP 添加 UDP 端口映射（租约 3600 秒）
    let add_body = format!(
        "<?xml version=\"1.0\"?>\
         <s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" \
         s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\">\
         <s:Body><u:AddPortMapping xmlns:u=\"{service_type}\">\
         <NewRemoteHost></NewRemoteHost>\
         <NewExternalPort>{local_port}</NewExternalPort>\
         <NewProtocol>UDP</NewProtocol>\
         <NewInternalPort>{local_port}</NewInternalPort>\
         <NewInternalClient>{local_ip}</NewInternalClient>\
         <NewEnabled>1</NewEnabled>\
         <NewPortMappingDescription>AirhandDirect</NewPortMappingDescription>\
         <NewLeaseDuration>3600</NewLeaseDuration>\
         </u:AddPortMapping></s:Body></s:Envelope>"
    );
    let _ = soap_post(
        router_addr,
        &host,
        port,
        &control_path,
        &format!("\"{service_type}#AddPortMapping\""),
        &add_body,
    )
    .await?;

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
    Some(SocketAddr::new(IpAddr::V4(ext_ip), local_port))
}

async fn ssdp_discover() -> Option<String> {
    let sock = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).await.ok()?;
    for st in [
        "urn:schemas-upnp-org:device:InternetGatewayDevice:1",
        "urn:schemas-upnp-org:service:WANIPConnection:1",
    ] {
        let msg = format!(
            "M-SEARCH * HTTP/1.1\r\n\
             HOST: 239.255.255.250:1900\r\n\
             MAN: \"ssdp:discover\"\r\n\
             MX: 1\r\n\
             ST: {st}\r\n\r\n"
        );
        let _ = sock.send_to(msg.as_bytes(), SSDP_ADDR).await;
    }

    let mut buf = [0u8; 2048];
    let deadline = Instant::now() + SSDP_TIMEOUT;
    while let Some(rem) = deadline.checked_duration_since(Instant::now()) {
        let Ok(Ok((n, _))) = tokio::time::timeout(rem, sock.recv_from(&mut buf)).await else {
            break;
        };
        let text = String::from_utf8_lossy(&buf[..n]);
        for line in text.lines() {
            if let Some((k, v)) = line.split_once(':')
                && k.trim().eq_ignore_ascii_case("location")
            {
                let loc = v.trim();
                if loc.starts_with("http://") {
                    return Some(loc.to_owned());
                }
            }
        }
    }
    None
}

fn local_ip_for(router: SocketAddr) -> Option<Ipv4Addr> {
    let s = std::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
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
