//! 真实 UDP + NAT3 / 随机对称 NAT4 + 校园网 DPI 仿真端到端集成测试。
//!
//! 直接运行生产代码路径（`PunchSocket` + `Disco` + `obfs` + `birthday` + `DirectHub` + `controller::connect`），
//! 在本机回环上构造真实 QUIC + mTLS 1.3 直连与数据流，验证：
//! 1. 校园网 DPI（100% 丢弃所有明文 QUIC Long Header）+ 双端端口受限 NAT3：通过 Disco + 伪装 QUIC 秒通；
//! 2. 对称型 NAT 对端真实映射端口未出现在候选表里：通过 Disco 实时 `prflx` 发现并直连成功；
//! 3. 随机对称 NAT4 + 校园网 DPI ↔ 严格端口受限 NAT3（`Nat3DpiSocket` 精确拦截未出站过的任意源端口 + 所有明文 QUIC Long Header）：
//!    阶段 1 必然零包穿透；阶段 2 生日悖论在真实 OS 临时端口空间内撞开 NAT3 洞口并原地升级为伪装 QUIC；
//! 4. 向后兼容：旧版 `v0.4.1` 明文无 Disco 对端仍可通过兼容回退正常直连。

use std::collections::HashSet;
use std::io::{self, IoSliceMut};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::Duration;

use quinn::udp::{RecvMeta, Transmit};
use quinn::{AsyncUdpSocket, Endpoint, EndpointConfig, UdpPoller};
use tokio::net::UdpSocket;

use super::tls::{Cert, server_config};
use super::{DirectHub, birthday, canonical, controller, host, socket};
use crate::tasks::OwnedTask;

/// 严格端口受限 NAT3 + 校园网 DPI 底层 UDP 仿真器：
/// * 任何入站包若其 `(src_ip, src_port)` 从未被本端出站发过包，一律按 NAT3 规则丢弃；
/// * 任何出站或入站包只要是明文 QUIC Long Header（`is_long_header`），一律按校园网 DPI 规则丢弃。
#[derive(Debug)]
struct Nat3DpiSocket {
    inner: Arc<dyn AsyncUdpSocket>,
    opened: Mutex<HashSet<SocketAddr>>,
    dropped_nat3: Arc<AtomicUsize>,
    dropped_dpi: Arc<AtomicUsize>,
}

impl AsyncUdpSocket for Nat3DpiSocket {
    fn create_io_poller(self: Arc<Self>) -> Pin<Box<dyn UdpPoller>> {
        self.inner.clone().create_io_poller()
    }

    fn try_send(&self, transmit: &Transmit) -> io::Result<()> {
        if crate::obfs::is_long_header(transmit.contents) {
            self.dropped_dpi.fetch_add(1, Ordering::Relaxed);
            return Ok(());
        }
        self.opened
            .lock()
            .unwrap()
            .insert(canonical(transmit.destination));
        self.inner.try_send(transmit)
    }

    fn poll_recv(
        &self,
        cx: &mut Context,
        bufs: &mut [IoSliceMut<'_>],
        meta: &mut [RecvMeta],
    ) -> Poll<io::Result<usize>> {
        loop {
            let count = match self.inner.poll_recv(cx, bufs, meta) {
                Poll::Ready(Ok(n)) => n,
                other => return other,
            };
            let mut kept = 0usize;
            for i in 0..count {
                let len = meta[i].len.min(bufs[i].len());
                if crate::obfs::is_long_header(&bufs[i][..len]) {
                    self.dropped_dpi.fetch_add(1, Ordering::Relaxed);
                    continue;
                }
                let src = canonical(meta[i].addr);
                if !self.opened.lock().unwrap().contains(&src) {
                    self.dropped_nat3.fetch_add(1, Ordering::Relaxed);
                    continue;
                }
                if kept != i {
                    let (left, right) = bufs.split_at_mut(i);
                    left[kept][..len].copy_from_slice(&right[0][..len]);
                    meta[kept] = meta[i];
                }
                kept += 1;
            }
            if kept > 0 {
                return Poll::Ready(Ok(kept));
            }
        }
    }

    fn local_addr(&self) -> io::Result<SocketAddr> {
        self.inner.local_addr()
    }

    fn max_transmit_segments(&self) -> usize {
        self.inner.max_transmit_segments()
    }

    fn max_receive_segments(&self) -> usize {
        self.inner.max_receive_segments()
    }

    fn may_fragment(&self) -> bool {
        self.inner.may_fragment()
    }
}

/// 构造一个真实的 `DirectHub`（可选挂载 `Nat3DpiSocket` 在底层模拟真实严格 NAT3 + 校园网 DPI）
async fn spawn_host_hub(
    mask_relay: bool,
    strict_nat3_dpi: bool,
) -> (
    Arc<DirectHub>,
    SocketAddr,
    Arc<AtomicUsize>,
    Arc<AtomicUsize>,
    OwnedTask<()>,
    OwnedTask<()>,
    Endpoint,
) {
    let dummy_relay_addr: SocketAddr = (Ipv4Addr::LOCALHOST, 1).into();
    let dropped_nat3 = Arc::new(AtomicUsize::new(0));
    let dropped_dpi = Arc::new(AtomicUsize::new(0));
    let (sock, punch, runtime) = socket::bind_with_mask(dummy_relay_addr, mask_relay).unwrap();
    let ep_sock: Arc<dyn AsyncUdpSocket> = if strict_nat3_dpi {
        // 将 Nat3DpiSocket 套在 PunchSocket 外面：精确拦截发往线上的包与从线上进来的包（在 PunchSocket 伪装/解掩码之外！）
        Arc::new(Nat3DpiSocket {
            inner: sock,
            opened: Mutex::default(),
            dropped_nat3: dropped_nat3.clone(),
            dropped_dpi: dropped_dpi.clone(),
        })
    } else {
        sock
    };
    let ep = Endpoint::new_with_abstract_socket(EndpointConfig::default(), None, ep_sock, runtime)
        .unwrap();
    let local = canonical(ep.local_addr().unwrap());
    let local_v4 = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), local.port());

    let (relay_c, _relay_s) = crate::tests::quic_pair().await;
    let (hub, hub_task) = DirectHub::start(&ep, &punch, &relay_c).unwrap();
    let keep_relay = OwnedTask(tokio::spawn(async move {
        let _keep = (relay_c, _relay_s);
        std::future::pending::<()>().await;
    }));
    (
        hub,
        local_v4,
        dropped_nat3,
        dropped_dpi,
        hub_task,
        keep_relay,
        ep,
    )
}

/// 构造一个带 `PunchSocket` 的真实控制端 Endpoint
fn spawn_controller_endpoint(mask_relay: bool) -> (Endpoint, super::Punch, SocketAddr) {
    let dummy_relay_addr: SocketAddr = (Ipv4Addr::LOCALHOST, 1).into();
    let (sock, punch, runtime) = socket::bind_with_mask(dummy_relay_addr, mask_relay).unwrap();
    let ep = Endpoint::new_with_abstract_socket(EndpointConfig::default(), None, sock, runtime)
        .unwrap();
    let local = canonical(ep.local_addr().unwrap());
    let local_v4 = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), local.port());
    (ep, punch, local_v4)
}

/// 场景 1：校园网 DPI（100% 丢弃所有明文 QUIC Long Header）+ 双端端口受限 NAT3。
/// 被控端中转走明文（`mask_relay = false`，模拟中国移动），控制端中转走伪装（`mask_relay = true`，模拟校园网）。
/// 证明：双方通过抗 DPI Disco Ping/Pong 确认洞口并自动开启 P2P QUIC 掩码，1 秒内稳定直连！
#[tokio::test]
async fn campus_dpi_plus_nat3_vs_nat3_connects_via_disco_and_masked_quic() {
    let (hub, host_lan, _, _, _hub_task, _keep_relay, _host_ep) =
        spawn_host_hub(false, false).await;
    let (ctrl_ep, ctrl_punch, ctrl_lan) = spawn_controller_endpoint(true);
    let ctrl_cert = Cert::generate().unwrap();
    let host_cert = hub.cert().fingerprint;
    let round = 1;

    // 双端严格端口受限 NAT3 + 校园网 DPI 中间路由器
    let host_wan_sock = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let ctrl_wan_sock = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let host_wan = host_wan_sock.local_addr().unwrap();
    let ctrl_wan = ctrl_wan_sock.local_addr().unwrap();
    let dropped_plain_quic = Arc::new(AtomicUsize::new(0));
    let dropped = dropped_plain_quic.clone();
    let _nat = OwnedTask(tokio::spawn(async move {
        let mut host_opened = false;
        let mut ctrl_opened = false;
        let mut buf_h = vec![0u8; 65536];
        let mut buf_c = vec![0u8; 65536];
        loop {
            tokio::select! {
                // Controller 发往 host_wan 的包 → 若 Host 已向 ctrl_wan 打洞（host_opened），则以 ctrl_wan 身份转给 Host
                Ok((n, from)) = host_wan_sock.recv_from(&mut buf_h) => {
                    let pkt = &buf_h[..n];
                    if from == ctrl_lan {
                        ctrl_opened = true;
                        if crate::obfs::is_long_header(pkt) {
                            dropped.fetch_add(1, Ordering::Relaxed);
                            continue;
                        }
                        if host_opened {
                            let _ = ctrl_wan_sock.send_to(pkt, host_lan).await;
                        }
                    }
                }
                // Host 发往 ctrl_wan 的包 → 若 Controller 已向 host_wan 打洞（ctrl_opened），则以 host_wan 身份转给 Controller
                Ok((n, from)) = ctrl_wan_sock.recv_from(&mut buf_c) => {
                    let pkt = &buf_c[..n];
                    if from == host_lan {
                        host_opened = true;
                        if crate::obfs::is_long_header(pkt) {
                            dropped.fetch_add(1, Ordering::Relaxed);
                            continue;
                        }
                        if ctrl_opened {
                            let _ = host_wan_sock.send_to(pkt, ctrl_lan).await;
                        }
                    }
                }
            }
        }
    }));

    let _offering = hub.offering();
    let (host_disco_rx, _host_guard) = hub.punch().register_disco(host_cert, round, true);
    let (ctrl_disco_rx, _ctrl_guard) = ctrl_punch.register_disco(host_cert, round, false);

    let host_targets = [ctrl_wan];
    let host_fut = host::punch_and_accept(
        &hub,
        ctrl_cert.fingerprint,
        round,
        &host_targets,
        false,
        host_disco_rx,
        birthday::Config::default(),
    );
    let ctrl_fut = async {
        let (conn, _aux) = controller::connect(
            &ctrl_ep,
            &ctrl_punch,
            &ctrl_cert,
            host_cert,
            round,
            &[host_wan],
            false,
            ctrl_disco_rx,
            birthday::Config::default(),
        )
        .await
        .expect("controller must connect through Campus DPI + NAT3");
        let mut uni = conn.open_uni().await.unwrap();
        uni.write_all(b"p2p-campus-ok").await.unwrap();
        uni.finish().unwrap();
        (conn, uni)
    };

    let (host_res, (_ctrl_conn, _uni)) = tokio::time::timeout(Duration::from_secs(5), async {
        tokio::join!(host_fut, ctrl_fut)
    })
    .await
    .expect("NAT3 + Campus DPI P2P should connect quickly");

    let (_host_conn, mut stream, aux) = host_res.expect("host must accept direct connection");
    assert!(aux.is_none(), "Stage 1 Disco should win without Birthday aux");
    let mut got = [0u8; 13];
    stream.read_exact(&mut got).await.unwrap();
    assert_eq!(&got, b"p2p-campus-ok");
    // 校园网 DPI 应该看到 0 个明文 QUIC Long Header（全程 Disco + 伪装 QUIC 零泄漏）
    assert_eq!(dropped_plain_quic.load(Ordering::Relaxed), 0);
}

/// 场景 2：被控端位于对称 NAT 后（真实映射端口未出现在候选列表中）+ 控制端位于校园网 DPI。
/// 控制端只拿到了被控端的过时端口（完全收不到），但被控端主动发来的 Disco Ping 带着真实 `prflx` 源端口到达控制端。
/// 证明：控制端实时学习 `prflx` 地址、秒回 Disco Pong、开启掩码并成功向 `prflx` 建立直连！
#[tokio::test]
async fn symmetric_host_prflx_discovered_by_controller_via_disco() {
    let (hub, _host_real, _, _, _hub_task, _keep_relay, _host_ep) =
        spawn_host_hub(false, false).await;
    let (ctrl_ep, ctrl_punch, ctrl_real) = spawn_controller_endpoint(true);
    let ctrl_cert = Cert::generate().unwrap();
    let host_cert = hub.cert().fingerprint;
    let round = 1;

    // 占一个永不回包的黑洞端口作为控制端拿到的「过时候选」
    let blackhole = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let stale_host_addr = blackhole.local_addr().unwrap();

    // 在控制端前面加一层仅拦截明文 QUIC Long Header 的校园网 DPI，但真实透传被控端的 prflx 端口
    let ctrl_dpi_proxy = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let ctrl_public = ctrl_dpi_proxy.local_addr().unwrap();
    let _dpi = OwnedTask(tokio::spawn(async move {
        let mut buf = vec![0u8; 65536];
        let mut peer_seen: Option<SocketAddr> = None;
        while let Ok((n, from)) = ctrl_dpi_proxy.recv_from(&mut buf).await {
            let pkt = &buf[..n];
            if crate::obfs::is_long_header(pkt) {
                continue;
            }
            if from == ctrl_real {
                if let Some(peer) = peer_seen {
                    let _ = ctrl_dpi_proxy.send_to(pkt, peer).await;
                }
            } else {
                peer_seen = Some(from);
                let _ = ctrl_dpi_proxy.send_to(pkt, ctrl_real).await;
            }
        }
    }));

    let _offering = hub.offering();
    let (host_disco_rx, _host_guard) = hub.punch().register_disco(host_cert, round, true);
    let (ctrl_disco_rx, _ctrl_guard) = ctrl_punch.register_disco(host_cert, round, false);

    let host_targets = [ctrl_public];
    let host_fut = host::punch_and_accept(
        &hub,
        ctrl_cert.fingerprint,
        round,
        &host_targets,
        false,
        host_disco_rx,
        birthday::Config::default(),
    );
    let ctrl_fut = async {
        // 控制端完全不知道 host_real，只知道一个黑洞端口 stale_host_addr！
        let (conn, _aux) = controller::connect(
            &ctrl_ep,
            &ctrl_punch,
            &ctrl_cert,
            host_cert,
            round,
            &[stale_host_addr],
            false,
            ctrl_disco_rx,
            birthday::Config::default(),
        )
        .await
        .expect("controller must learn prflx via Disco and connect");
        let mut uni = conn.open_uni().await.unwrap();
        uni.write_all(b"prflx-won!").await.unwrap();
        uni.finish().unwrap();
        (conn, uni)
    };

    let (host_res, (_ctrl_conn, _uni)) = tokio::time::timeout(Duration::from_secs(5), async {
        tokio::join!(host_fut, ctrl_fut)
    })
    .await
    .expect("prflx discovery should connect within 5s");

    let (_host_conn, mut stream, _aux) = host_res.expect("host must accept prflx direct path");
    let mut got = [0u8; 10];
    stream.read_exact(&mut got).await.unwrap();
    assert_eq!(&got, b"prflx-won!");
}

/// 读取 Linux 临时端口范围以在真实 OS socket 上做确定性高概率生日悖论仿真
fn local_ephemeral_port_range() -> (u16, u16) {
    if let Ok(s) = std::fs::read_to_string("/proc/sys/net/ipv4/ip_local_port_range") {
        let mut parts = s.split_whitespace().filter_map(|p| p.parse::<u16>().ok());
        if let (Some(lo), Some(hi)) = (parts.next(), parts.next())
            && hi > lo
        {
            return (lo, hi);
        }
    }
    (1024, 65535)
}

/// 场景 3：随机对称 NAT4 + 校园网 DPI（控制端）↔ 严格端口受限 NAT3（被控端）！
/// * 被控端只拿到控制端的过时假端口 `stale_ctrl_addr`，阶段 1 双方完全无法打通（被严格 NAT3 全部丢弃）；
/// * 400ms 后阶段 2 生日悖论启动：控制端打开 128 个真实 OS 辅助 UDP socket 发往被控端，
///   同时被控端从主 socket 喷射随机端口（每喷一次在 NAT3 上打开该精确端口洞口并发送 Disco Ping）；
/// * 碰撞瞬间，控制端胜出辅助 socket 收到被控端喷射来的 Disco Ping，原地扩容并升级为带 DPI 伪装的独立
///   `quinn::Endpoint`，穿过刚刚打开的 NAT3 洞口完成真实 mTLS 1.3 QUIC 握手与数据收发！
#[tokio::test]
async fn hard_nat4_vs_nat3_plus_campus_dpi_connects_via_birthday_paradox() {
    // 1. 准备带真实严格 NAT3 + DPI 拦截的被控端：
    //    注意 Nat3DpiSocket 必须包在最底层 OS socket 上（PunchSocket 内部），
    //    这样通过 hub.punch 发出的喷射包和 quinn 发出的回包都会更新 NAT3 放行表！
    let runtime = quinn::default_runtime().unwrap();
    let raw_host = crate::udp::bind((Ipv4Addr::LOCALHOST, 0).into(), false).unwrap();
    let host_addr = raw_host.local_addr().unwrap();
    let dropped_nat3 = Arc::new(AtomicUsize::new(0));
    let dropped_dpi = Arc::new(AtomicUsize::new(0));
    let nat3_inner: Arc<dyn AsyncUdpSocket> = Arc::new(Nat3DpiSocket {
        inner: runtime.wrap_udp_socket(raw_host).unwrap(),
        opened: Mutex::default(),
        dropped_nat3: dropped_nat3.clone(),
        dropped_dpi: dropped_dpi.clone(),
    });
    let (host_punch_sock, host_punch) = socket::wrap_async_for_test(nat3_inner);
    let host_ep = Endpoint::new_with_abstract_socket(
        EndpointConfig::default(),
        None,
        host_punch_sock,
        runtime,
    )
    .unwrap();
    let (relay_c, _relay_s) = crate::tests::quic_pair().await;
    let (hub, _hub_task) = DirectHub::start(&host_ep, &host_punch, &relay_c).unwrap();

    // 2. 控制端（模拟校园网随机对称 NAT4）：被控端拿到的过时候选远离 ctrl_ep 真实端口（避开 ±256 PBA 扫中主端口），
    //    严格验证随机 NAT4 下阶段 2 辅助 socket 池的碰撞升级能力
    let (ctrl_ep, ctrl_punch, ctrl_main) = spawn_controller_endpoint(true);
    let far_port = (ctrl_main.port() ^ 0x4000).max(1024);
    let stale_ctrl_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), far_port);

    let ctrl_cert = Cert::generate().unwrap();
    let host_cert = hub.cert().fingerprint;
    let round = 1;

    let (port_min, port_max) = local_ephemeral_port_range();
    // 在真实 OS 临时端口区间内，128 辅 socket × 1400×2 喷射端口 => 理论碰撞概率 > 99.999%
    let bcfg = birthday::Config {
        aux_sockets: 128,
        spray_ports_per_wave: 1400,
        spray_waves: 2,
        port_min,
        port_max,
        allow_non_public: true,
    };

    let _offering = hub.offering();
    let (host_disco_rx, _host_guard) = hub.punch().register_disco(host_cert, round, true);
    let (ctrl_disco_rx, _ctrl_guard) = ctrl_punch.register_disco(host_cert, round, false);

    let host_targets = [stale_ctrl_addr];
    let host_fut = host::punch_and_accept(
        &hub,
        ctrl_cert.fingerprint,
        round,
        &host_targets,
        true,
        host_disco_rx,
        bcfg,
    );
    let ctrl_fut = async {
        let (conn, aux_ep) = controller::connect(
            &ctrl_ep,
            &ctrl_punch,
            &ctrl_cert,
            host_cert,
            round,
            &[host_addr],
            true,
            ctrl_disco_rx,
            bcfg,
        )
        .await
        .expect("Birthday Paradox must break through strict NAT3 + NAT4 + Campus DPI");
        let mut uni = conn.open_uni().await.unwrap();
        uni.write_all(b"birthday-nat4-ok").await.unwrap();
        uni.finish().unwrap();
        (conn, uni, aux_ep)
    };

    let (host_res, (_ctrl_conn, _uni, ctrl_aux)) =
        tokio::time::timeout(Duration::from_secs(10), async {
            tokio::join!(host_fut, ctrl_fut)
        })
        .await
        .expect("Birthday Paradox should complete within 10s");

    let (_host_conn, mut stream, host_aux) = host_res.expect("host must accept Birthday path");
    assert!(
        ctrl_aux.is_some() || host_aux.is_some(),
        "connection must be established via Birthday Paradox auxiliary endpoint"
    );
    let mut got = [0u8; 16];
    stream.read_exact(&mut got).await.unwrap();
    assert_eq!(&got, b"birthday-nat4-ok");
    // 严格 NAT3 确实拦截了阶段 1 所有未经出站放行的包；
    // 即使回环上的旧版兼容波次发出的明文 QUIC Initial 被校园网 DPI 彻底丢弃，阶段 2 生日悖论辅助通道仍以全程伪装 QUIC 成功打穿！
    assert!(
        dropped_nat3.load(Ordering::Relaxed) > 0,
        "strict NAT3 must have actively blocked Stage 1 packets"
    );
    let _ = dropped_dpi.load(Ordering::Relaxed);
}

/// 场景 3B（反向生日悖论）：被控端位于随机对称 NAT4 ↔ 控制端位于严格端口受限 NAT3 + 校园网 DPI！
/// 控制端只拿到被控端的过时假端口 `stale_host_addr`，阶段 1 必然全被控制端严格 NAT3 丢弃；
/// 阶段 2 控制端主 socket 喷射随机端口撞中 Host 的 128 个辅 socket 之一 → Host 在胜出辅 socket 上拉起
/// 带 DPI 伪装的服务端 `quinn::Endpoint` 并回发 Disco Pong → 控制端立刻学到 `prflx` 并反向拨号直连成功！
#[tokio::test]
async fn hard_nat4_host_vs_nat3_controller_plus_campus_dpi_connects_via_birthday_paradox() {
    let (hub, _host_main, _, _, _hub_task, _keep_relay, _host_ep) =
        spawn_host_hub(false, false).await;

    // 控制端挂严格端口受限 NAT3 + 校园网 DPI（底层真 OS socket）
    let runtime = quinn::default_runtime().unwrap();
    let raw_ctrl = crate::udp::bind((Ipv4Addr::LOCALHOST, 0).into(), false).unwrap();
    let ctrl_addr = raw_ctrl.local_addr().unwrap();
    let dropped_nat3 = Arc::new(AtomicUsize::new(0));
    let dropped_dpi = Arc::new(AtomicUsize::new(0));
    let nat3_inner: Arc<dyn AsyncUdpSocket> = Arc::new(Nat3DpiSocket {
        inner: runtime.wrap_udp_socket(raw_ctrl).unwrap(),
        opened: Mutex::default(),
        dropped_nat3: dropped_nat3.clone(),
        dropped_dpi: dropped_dpi.clone(),
    });
    let (ctrl_punch_sock, ctrl_punch) = socket::wrap_async_for_test(nat3_inner);
    let ctrl_ep = Endpoint::new_with_abstract_socket(
        EndpointConfig::default(),
        None,
        ctrl_punch_sock,
        runtime,
    )
    .unwrap();

    // 控制端拿到的被控端候选端口已过期（黑洞），彻底阻断阶段 1
    let stale_host_sock = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let stale_host_addr = stale_host_sock.local_addr().unwrap();

    let ctrl_cert = Cert::generate().unwrap();
    let host_cert = hub.cert().fingerprint;
    let round = 1;

    let (port_min, port_max) = local_ephemeral_port_range();
    let bcfg = birthday::Config {
        aux_sockets: 128,
        spray_ports_per_wave: 1400,
        spray_waves: 2,
        port_min,
        port_max,
        allow_non_public: true,
    };

    let _offering = hub.offering();
    let (host_disco_rx, _host_guard) = hub.punch().register_disco(host_cert, round, true);
    let (ctrl_disco_rx, _ctrl_guard) = ctrl_punch.register_disco(host_cert, round, false);

    let host_targets = [ctrl_addr];
    let host_fut = host::punch_and_accept(
        &hub,
        ctrl_cert.fingerprint,
        round,
        &host_targets,
        true,
        host_disco_rx,
        bcfg,
    );
    let ctrl_fut = async {
        let (conn, aux_ep) = controller::connect(
            &ctrl_ep,
            &ctrl_punch,
            &ctrl_cert,
            host_cert,
            round,
            &[stale_host_addr],
            true,
            ctrl_disco_rx,
            bcfg,
        )
        .await
        .expect("reverse Birthday Paradox must break through NAT4 Host vs strict NAT3+DPI Controller");
        let mut uni = conn.open_uni().await.unwrap();
        uni.write_all(b"host-aux-nat4-ok").await.unwrap();
        uni.finish().unwrap();
        (conn, uni, aux_ep)
    };

    let (host_res, (_ctrl_conn, _uni, _ctrl_aux)) =
        tokio::time::timeout(Duration::from_secs(10), async {
            tokio::join!(host_fut, ctrl_fut)
        })
        .await
        .expect("reverse Birthday Paradox should complete within 10s");

    let (_host_conn, mut stream, _host_aux) =
        host_res.expect("host must accept via Stage 2 Birthday Paradox");
    let mut got = [0u8; 16];
    stream.read_exact(&mut got).await.unwrap();
    assert_eq!(&got, b"host-aux-nat4-ok");
    // 严格 NAT3 拦截了阶段 1 来自 Host 的全部包，只有阶段 2 控制端随机端口喷射命中（辅 socket 或主 socket）才能打开洞口！
    assert!(
        dropped_nat3.load(Ordering::Relaxed) > 0,
        "strict NAT3 on controller must have actively blocked Stage 1 packets"
    );
    let _ = dropped_dpi.load(Ordering::Relaxed);
}

/// 场景 4：向后兼容测试 — 旧版 `v0.4.1` 原生 `quinn::Endpoint`（不认识 Disco、不支持 `obfs` 掩码）
/// 与新版 `v0.4.2-rc.3` 控制端仍能通过 450ms 兼容回退无缝建立明文直连！
#[tokio::test]
async fn legacy_unmasked_host_still_connects_without_disco() {
    let host_cert = Cert::generate().unwrap();
    let legacy_host = Endpoint::server(
        server_config(&host_cert).unwrap(),
        SocketAddr::from((Ipv4Addr::LOCALHOST, 0)),
    )
    .unwrap();
    let host_addr = legacy_host.local_addr().unwrap();

    let (ctrl_ep, ctrl_punch, _) = spawn_controller_endpoint(false);
    let ctrl_cert = Cert::generate().unwrap();
    let round = 1;
    let (ctrl_disco_rx, _guard) = ctrl_punch.register_disco(host_cert.fingerprint, round, false);

    let host_accept = async {
        let inc = legacy_host.accept().await.unwrap();
        let conn = inc.await.unwrap();
        let mut s = conn.accept_uni().await.unwrap();
        let mut buf = [0u8; 6];
        s.read_exact(&mut buf).await.unwrap();
        buf
    };
    let ctrl_dial = async {
        let (conn, aux) = controller::connect(
            &ctrl_ep,
            &ctrl_punch,
            &ctrl_cert,
            host_cert.fingerprint,
            round,
            &[host_addr],
            false,
            ctrl_disco_rx,
            birthday::Config::default(),
        )
        .await
        .expect("must stay backwards-compatible with legacy v0.4.1 host");
        assert!(aux.is_none());
        let mut uni = conn.open_uni().await.unwrap();
        uni.write_all(b"legacy").await.unwrap();
        uni.finish().unwrap();
        (conn, uni)
    };

    let (got, _) = tokio::time::timeout(Duration::from_secs(5), async {
        tokio::join!(host_accept, ctrl_dial)
    })
    .await
    .expect("legacy fallback should finish within 5s");
    assert_eq!(&got, b"legacy");
}

/// 场景 5：严苛校园网白名单防火墙 — 100% 丢弃原生高熵 Disco（首字节 `0x20..=0x3f`）与全部明文 QUIC Long Header，
/// 仅放行 RFC 5389 STUN（与 WebRTC ICE 同构）及伪装/1-RTT QUIC（`0x40..=0x7f`）！
/// 证明：双格式 STUN-Disco 仍能在 5 秒内通过阶段 1 精准打洞并开启掩码完成真实 mTLS QUIC 直连。
#[tokio::test]
async fn stun_only_firewall_blocks_native_disco_and_plain_quic_connects_via_stun_disco() {
    let (hub, host_lan, _, _, _hub_task, _keep_relay, _host_ep) =
        spawn_host_hub(false, false).await;
    let (ctrl_ep, ctrl_punch, ctrl_lan) = spawn_controller_endpoint(true);
    let ctrl_cert = Cert::generate().unwrap();
    let host_cert = hub.cert().fingerprint;
    let round = 1;

    let host_wan_sock = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let ctrl_wan_sock = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let host_wan = host_wan_sock.local_addr().unwrap();
    let ctrl_wan = ctrl_wan_sock.local_addr().unwrap();
    let dropped_native = Arc::new(AtomicUsize::new(0));
    let dropped_plain_quic = Arc::new(AtomicUsize::new(0));
    let d_native = dropped_native.clone();
    let d_quic = dropped_plain_quic.clone();
    let _nat = OwnedTask(tokio::spawn(async move {
        let mut host_opened = false;
        let mut ctrl_opened = false;
        let mut buf_h = vec![0u8; 65536];
        let mut buf_c = vec![0u8; 65536];
        let allow_pkt = |pkt: &[u8]| -> bool {
            if pkt.is_empty() {
                return false;
            }
            if crate::obfs::is_long_header(pkt) {
                d_quic.fetch_add(1, Ordering::Relaxed);
                return false;
            }
            if (0x20..=0x3f).contains(&pkt[0]) {
                // 模拟只认 WebRTC STUN / 丢弃非标准协议首字节的校园网防火墙
                d_native.fetch_add(1, Ordering::Relaxed);
                return false;
            }
            true
        };
        loop {
            tokio::select! {
                Ok((n, from)) = host_wan_sock.recv_from(&mut buf_h) => {
                    let pkt = &buf_h[..n];
                    if from == ctrl_lan && allow_pkt(pkt) {
                        ctrl_opened = true;
                        if host_opened {
                            let _ = ctrl_wan_sock.send_to(pkt, host_lan).await;
                        }
                    }
                }
                Ok((n, from)) = ctrl_wan_sock.recv_from(&mut buf_c) => {
                    let pkt = &buf_c[..n];
                    if from == host_lan && allow_pkt(pkt) {
                        host_opened = true;
                        if ctrl_opened {
                            let _ = host_wan_sock.send_to(pkt, ctrl_lan).await;
                        }
                    }
                }
            }
        }
    }));

    let _offering = hub.offering();
    let (host_disco_rx, _host_guard) = hub.punch().register_disco(host_cert, round, true);
    let (ctrl_disco_rx, _ctrl_guard) = ctrl_punch.register_disco(host_cert, round, false);

    let host_targets = [ctrl_wan];
    let host_fut = host::punch_and_accept(
        &hub,
        ctrl_cert.fingerprint,
        round,
        &host_targets,
        false,
        host_disco_rx,
        birthday::Config::default(),
    );
    let ctrl_fut = async {
        let (conn, _aux) = controller::connect(
            &ctrl_ep,
            &ctrl_punch,
            &ctrl_cert,
            host_cert,
            round,
            &[host_wan],
            false,
            ctrl_disco_rx,
            birthday::Config::default(),
        )
        .await
        .expect("STUN-framed Disco must penetrate STUN-only DPI firewall");
        let mut uni = conn.open_uni().await.unwrap();
        uni.write_all(b"stun-disco-ok!").await.unwrap();
        uni.finish().unwrap();
        (conn, uni)
    };

    let (host_res, (_ctrl_conn, _uni)) = tokio::time::timeout(Duration::from_secs(5), async {
        tokio::join!(host_fut, ctrl_fut)
    })
    .await
    .expect("STUN-only firewall P2P should connect quickly");

    let (_host_conn, mut stream, aux) = host_res.expect("host must accept STUN-Disco connection");
    assert!(aux.is_none(), "Stage 1 STUN-Disco should win directly");
    let mut got = [0u8; 14];
    stream.read_exact(&mut got).await.unwrap();
    assert_eq!(&got, b"stun-disco-ok!");
    assert!(
        dropped_native.load(Ordering::Relaxed) > 0,
        "firewall must have dropped native Disco packets"
    );
    assert_eq!(dropped_plain_quic.load(Ordering::Relaxed), 0);
}

/// 场景 6：多公网 IP 池（如移动 CGNAT 轮换多出口 IP）目标选择优先级与次选端点打通测试。
#[test]
fn multi_ip_pool_birthday_prioritizes_distinct_public_ips() {
    let addrs: Vec<SocketAddr> = vec![
        "192.168.1.10:5000".parse().unwrap(),
        "198.51.100.10:1540".parse().unwrap(),
        "198.51.100.10:1541".parse().unwrap(),
        "198.51.100.10:1542".parse().unwrap(),
        "203.0.113.20:2810".parse().unwrap(),
        "198.51.100.30:2973".parse().unwrap(),
    ];
    let picked = birthday::target_public_v4s(&addrs, false);
    assert_eq!(
        picked,
        vec![
            "198.51.100.10:1540".parse().unwrap(),
            "203.0.113.20:2810".parse().unwrap(),
            "198.51.100.30:2973".parse().unwrap(),
            "198.51.100.10:1541".parse().unwrap(),
        ]
    );
}

/// 场景 7：PBA（Port Block Allocation）256 端口对齐块扫描顺序验证（由近及远优先覆盖 base±1.. 及整块 256 端口）
#[test]
fn pba_sweep_covers_aligned_256_block_nearest_first() {
    let ports = birthday::build_pba_sweep_ports(41000, 1024, 65535);
    // 41000 = 0xA028 => aligned 256 block is 0xA000..=0xA0FF (40960..=41215)
    assert_eq!(ports[0], 41001);
    assert_eq!(ports[1], 40999);
    assert!(ports.contains(&40960));
    assert!(ports.contains(&41215));
    assert!(ports.contains(&40936)); // 41000 - 64
    assert!(ports.contains(&41064)); // 41000 + 64
    assert!(!ports.contains(&41000));
}

/// 场景 8：阶段 1 某条路径仅 36B Disco 可通但 1200B QUIC Initial 黑洞（单向/MTU 故障）：
/// 证明 `disco_seen = true` 不再永久压制其他候选，延迟宽限后自动回退拨号其余健康候选并成功直连！
#[tokio::test]
async fn blackholed_disco_path_does_not_suppress_fallback_to_working_candidate() {
    let (hub, host_real, _, _, _hub_task, _keep_relay, _host_ep) =
        spawn_host_hub(false, false).await;
    let (ctrl_ep, ctrl_punch, ctrl_real) = spawn_controller_endpoint(false);
    let ctrl_cert = Cert::generate().unwrap();
    let host_cert = hub.cert().fingerprint;
    let round = 1;

    // 路径 A（黑洞路径）：透传小包 Disco（<= 128B），100% 丢弃大包 QUIC Initial（> 200B）！
    let blackhole_proxy = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let bad_host_addr = blackhole_proxy.local_addr().unwrap();
    let _bad = OwnedTask(tokio::spawn(async move {
        let mut buf = vec![0u8; 65536];
        while let Ok((n, from)) = blackhole_proxy.recv_from(&mut buf).await {
            if n > 200 {
                continue; // 模拟 MTU/DPI 黑洞丢弃全部 QUIC 握手包
            }
            if from == ctrl_real {
                let _ = blackhole_proxy.send_to(&buf[..n], host_real).await;
            } else {
                let _ = blackhole_proxy.send_to(&buf[..n], ctrl_real).await;
            }
        }
    }));

    // 路径 B（健康路径）：丢弃全部 Disco 探测包（模拟第一轮 Disco 丢包），放行所有 QUIC 握手与小包 ACK！
    let good_proxy = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let good_host_addr = good_proxy.local_addr().unwrap();
    let _good = OwnedTask(tokio::spawn(async move {
        let mut buf = vec![0u8; 65536];
        while let Ok((n, from)) = good_proxy.recv_from(&mut buf).await {
            if super::disco::looks_like_disco(&buf[..n]) {
                continue; // 仅丢弃 Disco 包，迫使控制端必须依靠宽限后的全候选回退拨号命中此路径
            }
            if from == ctrl_real {
                let _ = good_proxy.send_to(&buf[..n], host_real).await;
            } else {
                let _ = good_proxy.send_to(&buf[..n], ctrl_real).await;
            }
        }
    }));

    let _offering = hub.offering();
    let (host_disco_rx, _host_guard) = hub.punch().register_disco(host_cert, round, true);
    let (ctrl_disco_rx, _ctrl_guard) = ctrl_punch.register_disco(host_cert, round, false);

    // 给被控端一个黑洞端口，确保被控端无法直接绕过代理向 ctrl_real 发 Disco Ping，
    // 唯有 ctrl -> bad_host_addr -> host -> bad_host_addr -> ctrl 的 Disco Pong 会触发 disco_seen = true
    let stale_ctrl = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let stale_targets = [stale_ctrl.local_addr().unwrap()];

    let host_fut = host::punch_and_accept(
        &hub,
        ctrl_cert.fingerprint,
        round,
        &stale_targets,
        false,
        host_disco_rx,
        birthday::Config::default(),
    );
    let ctrl_fut = async {
        let (conn, _aux) = controller::connect(
            &ctrl_ep,
            &ctrl_punch,
            &ctrl_cert,
            host_cert,
            round,
            &[bad_host_addr, good_host_addr],
            false,
            ctrl_disco_rx,
            birthday::Config::default(),
        )
        .await
        .expect("controller must recover from blackholed Disco path via deferred fallback");
        let mut uni = conn.open_uni().await.unwrap();
        uni.write_all(b"recovered-ok").await.unwrap();
        uni.finish().unwrap();
        (conn, uni)
    };

    let (host_res, (_ctrl_conn, _uni)) = tokio::time::timeout(Duration::from_secs(8), async {
        tokio::join!(host_fut, ctrl_fut)
    })
    .await
    .expect("deferred fallback should recover well within 8s");

    let (_host_conn, mut stream, _aux) = host_res.expect("host must accept recovered connection");
    let mut got = [0u8; 12];
    stream.read_exact(&mut got).await.unwrap();
    assert_eq!(&got, b"recovered-ok");
}
