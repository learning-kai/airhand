//! 给 QUIC 用的 UDP socket：中转服务器和客户端共用（客户端的打洞包装在 `direct::socket`）。
//!
//! 收发缓冲区要调大。系统默认的很小（Windows 几十 KB、Linux 约 208 KB），100 Mbps 的画面几毫秒就能填满：
//! 一次调度抖动就整批丢包，QUIC 随之重传、拥塞控制退让，画面卡一下、延迟跳一下。

use std::io;
use std::net::{SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(target_os = "android")]
use std::sync::atomic::AtomicU64;

use socket2::{Domain, Protocol, Socket, Type};
use tracing::{debug, warn};

/// Android 底层物理网络句柄（`Network.getNetworkHandle()`）。
/// 为 0 时表示未设置或使用系统默认路由；非 0 时对客户端新建的 UDP socket 调用 `android_setsocknetwork`
/// 直连绑定物理 Wi-Fi / 蜂窝 / 以太网，彻底绕过 Clash / Mihomo / FlClash / sing-box 等 Android VPN 全局/规则劫持。
#[cfg(target_os = "android")]
static ANDROID_PHYSICAL_NET_HANDLE: AtomicU64 = AtomicU64::new(0);

#[cfg(target_os = "android")]
pub fn set_android_physical_network(handle: u64) {
    ANDROID_PHYSICAL_NET_HANDLE.store(handle, Ordering::Release);
}

#[cfg(target_os = "android")]
pub fn android_physical_network() -> u64 {
    ANDROID_PHYSICAL_NET_HANDLE.load(Ordering::Acquire)
}

#[cfg(target_os = "android")]
fn bind_android_physical_fd(fd: std::os::fd::RawFd) {
    use std::sync::OnceLock;
    type SetSockNetworkFn = unsafe extern "C" fn(u64, libc::c_int) -> libc::c_int;
    let handle = ANDROID_PHYSICAL_NET_HANDLE.load(Ordering::Acquire);
    if handle == 0 {
        return;
    }
    static FN: OnceLock<Option<SetSockNetworkFn>> = OnceLock::new();
    let Some(func) = *FN.get_or_init(|| unsafe {
        let lib = libc::dlopen(c"libandroid.so".as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL);
        if lib.is_null() {
            return None;
        }
        let sym = libc::dlsym(lib, c"android_setsocknetwork".as_ptr());
        if sym.is_null() {
            return None;
        }
        Some(std::mem::transmute::<*mut libc::c_void, SetSockNetworkFn>(sym))
    }) else {
        return;
    };
    let rc = unsafe { func(handle, fd) };
    if rc != 0 {
        debug!(handle, rc, "android_setsocknetwork failed, falling back to default route");
    }
}

/// 绑定任意实现了 `AsRawFd` 的 socket 到 Android 底层物理网络（供 DNS/辅助 socket 共用）
#[cfg(target_os = "android")]
pub fn bind_socket_to_android_physical<S: std::os::fd::AsRawFd>(sock: &S) {
    bind_android_physical_fd(sock.as_raw_fd());
}

/// 想要的收发缓冲区大小。系统不给这么大时依次减半（macOS 的上限略小于 8 MiB）；
/// Linux 上超过 `net.core.rmem_max` / `wmem_max` 的部分会被悄悄截掉，见 [`bind`] 的警告
pub const BUFFER: usize = 8 << 20;
/// 减到这么小还设不上就算了，用系统的
const MIN_BUFFER: usize = 256 << 10;

/// Android `ConnectivityManager.LinkProperties` 注入的真实活动网卡地址（绕开 Android 11+ SELinux 禁止 `getifaddrs` 的限制）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AndroidLinkAddr {
    pub ip: std::net::IpAddr,
    pub prefix_len: u8,
    pub is_p2p: bool,
    pub name: String,
}

static ANDROID_LINK_INFO: std::sync::LazyLock<
    std::sync::RwLock<(
        Vec<AndroidLinkAddr>,
        Vec<(std::net::Ipv4Addr, std::net::Ipv4Addr)>,
    )>,
> = std::sync::LazyLock::new(Default::default);

/// 更新由 Android `ConnectivityManager.LinkProperties` 采集的物理/Mesh 网卡地址与 IPv4 默认网关表。
pub fn set_android_link_info(
    addrs: Vec<AndroidLinkAddr>,
    gateways: Vec<(std::net::Ipv4Addr, std::net::Ipv4Addr)>,
) {
    if let Ok(mut guard) = ANDROID_LINK_INFO.write() {
        *guard = (addrs, gateways);
    }
}

/// 读取 Android 注入的活动网卡地址列表（非 Android 平台默认为空）。
pub fn android_link_addrs() -> Vec<AndroidLinkAddr> {
    ANDROID_LINK_INFO
        .read()
        .map(|g| g.0.clone())
        .unwrap_or_default()
}

/// 读取 Android 注入的物理局域网 `(lan_ip, gateway_ip)` 列表，供 UPnP / NAT-PMP / PCP 在 Wi-Fi 平板/手机上直达家用路由器。
pub fn android_lan_gateways() -> Vec<(std::net::Ipv4Addr, std::net::Ipv4Addr)> {
    ANDROID_LINK_INFO
        .read()
        .map(|g| g.1.clone())
        .unwrap_or_default()
}

/// 绑定一个 UDP socket，收发缓冲区尽量调大到 [`BUFFER`]。`dual`：IPv6 的 socket 同时收发 IPv4（关掉 `IPV6_V6ONLY`）
pub fn bind(addr: SocketAddr, dual: bool) -> io::Result<UdpSocket> {
    bind_configured(addr, dual, |_| Ok(()))
}

#[cfg(feature = "client")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InterfaceRoute {
    pub ip: std::net::IpAddr,
    #[cfg(any(windows, target_os = "macos", target_os = "ios"))]
    pub index: u32,
}

/// 物理默认网关的双栈接口绑定信息：用于创建 `[::]:0`（`IPV6_V6ONLY = 0`）双栈直连 socket，
/// 在彻底绕过 Clash / Mihomo / sing-box 等代理 TUN 规则的同时，完整保留 IPv4 + 公网 IPv6 双栈 P2P 与 UPnP！
#[cfg(feature = "client")]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct PhysicalRoutes {
    pub v4: Option<InterfaceRoute>,
    pub v6: Option<InterfaceRoute>,
}

#[cfg(feature = "client")]
impl PhysicalRoutes {
    pub fn single(route: InterfaceRoute) -> Self {
        if route.ip.is_ipv6() {
            Self {
                v4: None,
                v6: Some(route),
            }
        } else {
            Self {
                v4: Some(route),
                v6: None,
            }
        }
    }

    pub fn for_peer(self, peer: SocketAddr) -> Option<InterfaceRoute> {
        if peer.is_ipv6() {
            self.v6.or(self.v4)
        } else {
            self.v4.or(self.v6)
        }
    }
}

/// 绑定双栈 `[::]:0` 物理直连 UDP socket：同时设置 IPv4 与 IPv6 物理网卡出接口（绕过代理 TUN），
/// 避免单栈绑定导致 IPv6 P2P 被禁用或 IPv6 中转时 IPv4 打洞失败。若系统不支持双栈选项，自动回退单栈绑定。
#[cfg(feature = "client")]
pub fn bind_physical_dual(routes: PhysicalRoutes, peer: SocketAddr) -> io::Result<UdpSocket> {
    #[cfg(windows)]
    {
        let any6: SocketAddr = (std::net::Ipv6Addr::UNSPECIFIED, 0).into();
        let dual = bind_configured(any6, true, |s| {
            use std::os::windows::io::AsRawSocket;
            use windows_sys::Win32::Networking::WinSock::{
                IP_UNICAST_IF, IPPROTO_IP, IPPROTO_IPV6, IPV6_UNICAST_IF, WSAGetLastError,
                setsockopt,
            };
            if let Some(r4) = routes.v4 {
                let idx = r4.index.to_be();
                let rc = unsafe {
                    setsockopt(
                        s.as_raw_socket() as _,
                        IPPROTO_IP,
                        IP_UNICAST_IF,
                        (&raw const idx).cast(),
                        size_of::<u32>() as i32,
                    )
                };
                if rc != 0 {
                    return Err(io::Error::from_raw_os_error(unsafe { WSAGetLastError() }));
                }
            }
            if let Some(r6) = routes.v6 {
                let idx = r6.index;
                let rc = unsafe {
                    setsockopt(
                        s.as_raw_socket() as _,
                        IPPROTO_IPV6,
                        IPV6_UNICAST_IF,
                        (&raw const idx).cast(),
                        size_of::<u32>() as i32,
                    )
                };
                if rc != 0 {
                    debug!(
                        err = %io::Error::from_raw_os_error(unsafe { WSAGetLastError() }),
                        "IPV6_UNICAST_IF on dual-stack socket failed, continuing with IPv4 physical bind"
                    );
                }
            }
            Ok(())
        });
        if let Ok(sock) = dual {
            return Ok(sock);
        }
    }
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    {
        let any6: SocketAddr = (std::net::Ipv6Addr::UNSPECIFIED, 0).into();
        let dual = bind_configured(any6, true, |s| {
            use std::os::fd::AsRawFd;
            if let Some(r4) = routes.v4 {
                let idx = r4.index;
                let rc = unsafe {
                    libc::setsockopt(
                        s.as_raw_fd(),
                        libc::IPPROTO_IP,
                        libc::IP_BOUND_IF,
                        (&raw const idx).cast(),
                        size_of::<u32>() as libc::socklen_t,
                    )
                };
                if rc != 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            if let Some(r6) = routes.v6 {
                let idx = r6.index;
                let rc = unsafe {
                    libc::setsockopt(
                        s.as_raw_fd(),
                        libc::IPPROTO_IPV6,
                        libc::IPV6_BOUND_IF,
                        (&raw const idx).cast(),
                        size_of::<u32>() as libc::socklen_t,
                    )
                };
                if rc != 0 {
                    debug!(
                        err = %io::Error::last_os_error(),
                        "IPV6_BOUND_IF on dual-stack socket failed, continuing with IPv4 physical bind"
                    );
                }
            }
            Ok(())
        });
        if let Ok(sock) = dual {
            return Ok(sock);
        }
    }
    #[cfg(target_os = "android")]
    {
        // Android 通过 android_setsocknetwork 将双栈 [::]:0 直接绑定到底层物理网络，
        // 避免按未含网关表的 if_addrs 单栈绑定导致 IPv6 P2P 失效。
        let _ = routes;
        let any6: SocketAddr = (std::net::Ipv6Addr::UNSPECIFIED, 0).into();
        if let Ok(sock) = bind(any6, true) {
            return Ok(sock);
        }
        let any: SocketAddr = if peer.is_ipv6() {
            (std::net::Ipv6Addr::UNSPECIFIED, 0).into()
        } else {
            (std::net::Ipv4Addr::UNSPECIFIED, 0).into()
        };
        return bind(any, false);
    }
    #[cfg(not(any(windows, target_os = "macos", target_os = "ios", target_os = "android")))]
    {
        // Linux 等非 Windows/Apple/Android 平台保持双栈 [::]:0，避免单栈绑定导致 IPv6 P2P 失效。
        let _ = (routes, peer);
        let any6: SocketAddr = (std::net::Ipv6Addr::UNSPECIFIED, 0).into();
        if let Ok(sock) = bind(any6, true) {
            return Ok(sock);
        }
    }
    #[cfg(not(target_os = "android"))]
    if let Some(primary) = routes.for_peer(peer) {
        bind_interface(primary)
    } else {
        bind((std::net::Ipv6Addr::UNSPECIFIED, 0).into(), true)
    }
}

#[cfg(feature = "client")]
pub fn bind_interface(route: InterfaceRoute) -> io::Result<UdpSocket> {
    let addr = SocketAddr::new(route.ip, 0);
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    return bind_configured(addr, false, |s| {
        use std::os::fd::AsRawFd;
        let (level, option) = if addr.is_ipv4() {
            (libc::IPPROTO_IP, libc::IP_BOUND_IF)
        } else {
            (libc::IPPROTO_IPV6, libc::IPV6_BOUND_IF)
        };
        let index = route.index;
        let result = unsafe {
            libc::setsockopt(
                s.as_raw_fd(),
                level,
                option,
                (&raw const index).cast(),
                size_of::<u32>() as libc::socklen_t,
            )
        };
        if result != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    });
    #[cfg(not(any(windows, target_os = "macos", target_os = "ios")))]
    return bind(addr, false);
    #[cfg(windows)]
    bind_configured(addr, false, |s| {
        use std::os::windows::io::AsRawSocket;
        use windows_sys::Win32::Networking::WinSock::{
            IP_UNICAST_IF, IPPROTO_IP, IPPROTO_IPV6, IPV6_UNICAST_IF, WSAGetLastError, setsockopt,
        };

        // Winsock 接受 IPv4 网络字节序的接口索引，IPv6 则是主机字节序。
        let (level, option, index) = if addr.is_ipv4() {
            (IPPROTO_IP, IP_UNICAST_IF, route.index.to_be())
        } else {
            (IPPROTO_IPV6, IPV6_UNICAST_IF, route.index)
        };
        let result = unsafe {
            setsockopt(
                s.as_raw_socket() as _,
                level,
                option,
                (&raw const index).cast(),
                size_of::<u32>() as i32,
            )
        };
        if result != 0 {
            return Err(io::Error::from_raw_os_error(unsafe { WSAGetLastError() }));
        }
        Ok(())
    })
}

/// 绑定轻量临时 UDP socket（不扩大 8 MiB 缓冲区，用于 Birthday Paradox 160 端口并发打洞与直连 DNS 查询），
/// 同时保留物理网卡 `IP_UNICAST_IF` / `IP_BOUND_IF` 与 Android `android_setsocknetwork` 强制直连绑定。
#[cfg(feature = "client")]
pub fn bind_lightweight(route: Option<InterfaceRoute>) -> io::Result<UdpSocket> {
    if let Some(route) = route {
        let addr = SocketAddr::new(route.ip, 0);
        let s = Socket::new(Domain::for_address(addr), Type::DGRAM, Some(Protocol::UDP))?;
        #[cfg(target_os = "android")]
        {
            use std::os::fd::AsRawFd;
            bind_android_physical_fd(s.as_raw_fd());
        }
        #[cfg(any(target_os = "macos", target_os = "ios"))]
        {
            use std::os::fd::AsRawFd;
            let (level, option) = if addr.is_ipv4() {
                (libc::IPPROTO_IP, libc::IP_BOUND_IF)
            } else {
                (libc::IPPROTO_IPV6, libc::IPV6_BOUND_IF)
            };
            let index = route.index;
            let rc = unsafe {
                libc::setsockopt(
                    s.as_raw_fd(),
                    level,
                    option,
                    (&raw const index).cast(),
                    size_of::<u32>() as libc::socklen_t,
                )
            };
            if rc != 0 {
                return Err(io::Error::last_os_error());
            }
        }
        #[cfg(windows)]
        {
            use std::os::windows::io::AsRawSocket;
            use windows_sys::Win32::Networking::WinSock::{
                IP_UNICAST_IF, IPPROTO_IP, IPPROTO_IPV6, IPV6_UNICAST_IF, WSAGetLastError,
                setsockopt,
            };
            let (level, option, index) = if addr.is_ipv4() {
                (IPPROTO_IP, IP_UNICAST_IF, route.index.to_be())
            } else {
                (IPPROTO_IPV6, IPV6_UNICAST_IF, route.index)
            };
            let rc = unsafe {
                setsockopt(
                    s.as_raw_socket() as _,
                    level,
                    option,
                    (&raw const index).cast(),
                    size_of::<u32>() as i32,
                )
            };
            if rc != 0 {
                return Err(io::Error::from_raw_os_error(unsafe { WSAGetLastError() }));
            }
        }
        s.bind(&addr.into())?;
        return Ok(s.into());
    }

    let addr: SocketAddr = (std::net::Ipv4Addr::UNSPECIFIED, 0).into();
    let s = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    #[cfg(target_os = "android")]
    {
        use std::os::fd::AsRawFd;
        bind_android_physical_fd(s.as_raw_fd());
    }
    s.bind(&addr.into())?;
    Ok(s.into())
}

/// 绑定走系统默认路由表的 UDP socket（在 Android 上跳过 `android_setsocknetwork`，以便直连 Tailscale 等本地 Mesh VpnService）。
pub fn bind_system_route(addr: SocketAddr, dual: bool) -> io::Result<UdpSocket> {
    bind_configured_inner(addr, dual, false, |_| Ok(()))
}

fn bind_configured(
    addr: SocketAddr,
    dual: bool,
    configure: impl FnOnce(&Socket) -> io::Result<()>,
) -> io::Result<UdpSocket> {
    bind_configured_inner(addr, dual, true, configure)
}

fn bind_configured_inner(
    addr: SocketAddr,
    dual: bool,
    #[cfg_attr(not(target_os = "android"), allow(unused_variables))] bypass_android_vpn: bool,
    configure: impl FnOnce(&Socket) -> io::Result<()>,
) -> io::Result<UdpSocket> {
    let s = Socket::new(Domain::for_address(addr), Type::DGRAM, Some(Protocol::UDP))?;
    #[cfg(target_os = "android")]
    if bypass_android_vpn {
        use std::os::fd::AsRawFd;
        bind_android_physical_fd(s.as_raw_fd());
    }
    configure(&s)?;
    if dual {
        s.set_only_v6(false)?;
    }
    enlarge(|n| s.set_recv_buffer_size(n));
    enlarge(|n| s.set_send_buffer_size(n));
    s.bind(&addr.into())?;
    let (recv, send) = (
        s.recv_buffer_size().unwrap_or(0),
        s.send_buffer_size().unwrap_or(0),
    );
    debug!(%addr, recv, send, "UDP socket buffers");
    // Linux 报告的是设上的两倍；被 rmem_max 截掉的话远小于想要的
    static WARNED: AtomicBool = AtomicBool::new(false);
    if recv.min(send) < BUFFER / 2 && !WARNED.swap(true, Ordering::Relaxed) {
        warn!(
            recv,
            send,
            "the system capped the UDP socket buffers (Linux: raise net.core.rmem_max and net.core.wmem_max to {BUFFER}); \
             high bitrates may drop packets"
        );
    }
    Ok(s.into())
}

/// 扩大一个已绑定的标准 UDP socket 的收发缓冲区（供 Birthday Paradox 胜出辅 socket 升级为高带宽直连通道使用）
pub fn enlarge_socket(s: &UdpSocket) {
    let sock = socket2::SockRef::from(s);
    enlarge(|n| sock.set_recv_buffer_size(n));
    enlarge(|n| sock.set_send_buffer_size(n));
}

/// 从 [`BUFFER`] 开始试，设不上就减半
fn enlarge(set: impl Fn(usize) -> io::Result<()>) {
    let mut n = BUFFER;
    while n >= MIN_BUFFER && set(n).is_err() {
        n /= 2;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(all(windows, feature = "client"))]
    #[test]
    fn sends_on_the_selected_windows_interface() {
        let iface = if_addrs::get_if_addrs()
            .unwrap()
            .into_iter()
            .find(|i| i.ip() == std::net::Ipv4Addr::LOCALHOST && i.index.is_some())
            .unwrap();
        let sender = bind_interface(InterfaceRoute {
            ip: iface.ip(),
            index: iface.index.unwrap(),
        })
        .unwrap();
        let receiver = UdpSocket::bind((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
        receiver
            .set_read_timeout(Some(std::time::Duration::from_secs(1)))
            .unwrap();
        sender
            .send_to(b"airhand", receiver.local_addr().unwrap())
            .unwrap();
        let mut buf = [0; 7];
        let (n, from) = receiver.recv_from(&mut buf).unwrap();
        assert_eq!(&buf[..n], b"airhand");
        assert_eq!(from, sender.local_addr().unwrap());
    }

    #[test]
    fn buffers_are_enlarged() {
        let s = bind((std::net::Ipv4Addr::LOCALHOST, 0).into(), false).unwrap();
        let r = socket2::SockRef::from(&s);
        // 系统可能截掉一部分（Linux 的 rmem_max），但不会比默认的还小
        assert!(r.recv_buffer_size().unwrap() >= MIN_BUFFER.min(200 << 10));
        assert!(s.local_addr().unwrap().port() != 0);
    }
}
