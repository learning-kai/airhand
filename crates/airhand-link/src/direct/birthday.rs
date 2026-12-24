//! Tailscale 风格生日悖论（Birthday Paradox）多端口打洞引擎。
//!
//! 专治「随机对称型 NAT（NAT4）↔ 端口受限型 NAT（NAT3）」这一传统 ICE/单端口打洞几乎无解的硬骨头：
//! * **阶段 1（0–1.2s）** 仍走零额外 socket 的常规 Disco Ping/Pong + `prflx` 发现（IPv6 / 局域网 / Tailscale / NAT1-3 秒通）；
//! * 仅当阶段 1 未收到任何 Disco 响应且对端存在公网 IPv4 时，才自动启动本阶段：
//!   1. **主 socket 端口喷射**：从主 `PunchSocket` 向对端公网 IP 的 `1200` 个随机端口发 36 字节 Disco Ping（分两波温和限速，总流量 ~43 KB），打开本端 NAT3 洞口；
//!   2. **辅助 socket 池**：绑定 `128` 个轻量 IPv4 临时 UDP socket（不扩大内核缓冲，仅 ~500 KB 内存），向对端已知公网 `IP:port` 发 Disco Ping，在本端随机 NAT4 上打开 `128` 个外部端口洞口；
//!   3. 依据生日悖论数学：$1 - e^{-128 \times 1200 / 64512} \approx 90.7\%$ 单轮命中（两轮 $>99\%$）！
//!   4. 一旦任一辅助 socket 收到合法 Disco Ping/Pong：立刻销毁其余 `127` 个临时 socket，将胜出 socket 扩容至 8 MiB 缓冲并封装成带 DPI 伪装的独立 `quinn::Endpoint`，直接在已验证通畅的洞口上完成双向 mTLS QUIC 直连！

use std::collections::HashSet;
use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use quinn::{Connection, Endpoint, EndpointConfig, RecvStream};
use tokio::net::UdpSocket;
use tokio::task::JoinSet;
use tracing::{debug, info};

use super::disco::{self, DecodedDisco};
use super::socket::{self, Punch};
use super::tls::{self, Cert, SERVER_NAME};
use super::{canonical, stun};

/// 生日悖论探测参数（生产默认值与测试可覆盖配置）
#[derive(Debug, Clone, Copy)]
pub(crate) struct Config {
    pub aux_sockets: usize,
    pub spray_ports_per_wave: usize,
    pub spray_waves: usize,
    pub port_min: u16,
    pub port_max: u16,
    /// 测试中模拟本地回环 NAT4/NAT3 时允许对非公网 IPv4 运行
    #[allow(dead_code)]
    pub allow_non_public: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            aux_sockets: 192,
            spray_ports_per_wave: 700,
            spray_waves: 3,
            port_min: 1024,
            port_max: 65535,
            allow_non_public: false,
        }
    }
}

const AUX_BATCH_SIZE: usize = 16;
const AUX_BATCH_PACING: Duration = Duration::from_millis(12);
const AUX_KEEPALIVE: Duration = Duration::from_millis(1100);
const SPRAY_BATCH_SIZE: usize = 14;
const SPRAY_BATCH_PACING: Duration = Duration::from_millis(18);
const SPRAY_WAVE_GAP: Duration = Duration::from_millis(300);
const HANDOFF_TIMEOUT: Duration = Duration::from_secs(6);
const MAX_BIRTHDAY_TARGETS: usize = 4;
const MAX_SPRAY_IPS: usize = 3;
/// 局部端口聚集窗口半径（针对运营商 CGNAT 局部/顺序端口分配习惯，优先覆盖已知端口附近）
const LOCAL_PORT_RADIUS: u16 = 2048;

/// 为运营商 PBA（RFC 7422 256 端口连续块分配）与顺序对称 NAT 构造首波紧凑扫描端口：
/// 从 `base_port` 由近及远交错覆盖 `base_port ± 64` 及所属 256 端口对齐块 `[base & !0xff ..= base | 0xff]`。
pub(super) fn build_pba_sweep_ports(base_port: u16, port_min: u16, port_max: u16) -> Vec<u16> {
    if port_min >= port_max {
        return Vec::new();
    }
    let block_lo = (base_port & !0xff).max(port_min);
    let block_hi = (base_port | 0xff).min(port_max);
    let near_lo = base_port.saturating_sub(64).max(port_min);
    let near_hi = base_port.saturating_add(64).min(port_max);
    let lo = block_lo.min(near_lo);
    let hi = block_hi.max(near_hi);

    let mut out = Vec::with_capacity(usize::from(hi.saturating_sub(lo)) + 1);
    let max_delta = base_port.saturating_sub(lo).max(hi.saturating_sub(base_port));
    for d in 1..=max_delta {
        if let Some(p) = base_port.checked_add(d)
            && p >= lo
            && p <= hi
        {
            out.push(p);
        }
        if let Some(p) = base_port.checked_sub(d)
            && p >= lo
            && p <= hi
        {
            out.push(p);
        }
    }
    out
}

/// 挑选适合生日悖论多端口探测的对端公网 IPv4 端点列表（优先覆盖多出口 IP 池如移动 CGNAT 多公网 IP）
pub(crate) fn target_public_v4s(addrs: &[SocketAddr], allow_non_public: bool) -> Vec<SocketAddr> {
    let mut out = Vec::with_capacity(MAX_BIRTHDAY_TARGETS);
    let mut seen_ips: HashSet<IpAddr> = HashSet::new();
    // 第一轮优先收集不同公网 IP 的首个端点，确保多 IP 出口 NAT 池全部被覆盖
    for &a in addrs {
        if out.len() >= MAX_BIRTHDAY_TARGETS {
            break;
        }
        if a.is_ipv4()
            && a.port() != 0
            && (allow_non_public || stun::is_public_v4(a.ip()))
            && seen_ips.insert(a.ip())
        {
            out.push(a);
        }
    }
    // 第二轮补足同 IP 不同端口（例如顺序对称 NAT 观测到的多个端口）
    for &a in addrs {
        if out.len() >= MAX_BIRTHDAY_TARGETS {
            break;
        }
        if a.is_ipv4()
            && a.port() != 0
            && (allow_non_public || stun::is_public_v4(a.ip()))
            && !out.contains(&a)
        {
            out.push(a);
        }
    }
    out
}

/// 从主 `PunchSocket` 向对端公网 IP 列表温和喷射 Disco Ping（原生高熵 + RFC 5389 STUN 伪装交替）：
/// 25% 集中于已知端口附近 ±2048（速杀顺序/聚集型 CGNAT），75% 均匀分布全临时端口（生日悖论攻克真随机 NAT4）。
pub(crate) async fn spray_main_socket(
    punch: Punch,
    peer_targets: Vec<SocketAddr>,
    host_cert: [u8; 32],
    round: u32,
    from_host: bool,
    cfg: Config,
) {
    // 按不同公网 IP 去重（每个 IP 记住参考端口以供局部聚集探测）
    let mut spray_ips: Vec<(IpAddr, u16)> = Vec::new();
    for a in &peer_targets {
        if spray_ips.len() >= MAX_SPRAY_IPS {
            break;
        }
        if !spray_ips.iter().any(|(ip, _)| *ip == a.ip()) {
            spray_ips.push((a.ip(), a.port()));
        }
    }
    if spray_ips.is_empty() {
        return;
    }

    let mut used: HashSet<(IpAddr, u16)> =
        HashSet::with_capacity(cfg.spray_ports_per_wave * cfg.spray_waves + peer_targets.len());
    for a in &peer_targets {
        used.insert((a.ip(), a.port()));
    }
    let span = u32::from(cfg.port_max.saturating_sub(cfg.port_min)) + 1;
    let per_ip_wave = (cfg.spray_ports_per_wave / spray_ips.len()).max(1);
    let prefer_stun = punch.relay_is_masked();

    for wave in 0..cfg.spray_waves {
        if wave > 0 {
            tokio::time::sleep(SPRAY_WAVE_GAP).await;
        }
        let mut probes: Vec<SocketAddr> = Vec::with_capacity(cfg.spray_ports_per_wave);
        for &(ip, base_port) in &spray_ips {
            let count = per_ip_wave.min(span.saturating_sub(1) as usize);
            let mut added = 0usize;
            // 第 1 波优先由近及远扫满 256 端口 PBA 块（速杀国内三大运营商 PBA CGNAT 与顺序对称 NAT）
            if wave == 0 && span > 512 {
                let pba_quota = (count / 2).min(280);
                for p in build_pba_sweep_ports(base_port, cfg.port_min, cfg.port_max) {
                    if added >= pba_quota {
                        break;
                    }
                    if used.insert((ip, p)) {
                        probes.push(SocketAddr::new(ip, p));
                        added += 1;
                    }
                }
            }
            let local_quota = if span > u32::from(LOCAL_PORT_RADIUS) * 2 {
                (count / 5).min(count.saturating_sub(added))
            } else {
                0
            };
            let local_target = added + local_quota;
            let lo = base_port.saturating_sub(LOCAL_PORT_RADIUS).max(cfg.port_min);
            let hi = base_port.saturating_add(LOCAL_PORT_RADIUS).min(cfg.port_max);
            let mut tries = 0usize;
            if lo < hi {
                while added < local_target && tries < local_quota * 4 {
                    tries += 1;
                    let p = rand::random_range(lo..=hi);
                    if used.insert((ip, p)) {
                        probes.push(SocketAddr::new(ip, p));
                        added += 1;
                    }
                }
            }
            tries = 0;
            while added < count && tries < count * 4 {
                tries += 1;
                let p = rand::random_range(cfg.port_min..=cfg.port_max);
                if used.insert((ip, p)) {
                    probes.push(SocketAddr::new(ip, p));
                    added += 1;
                }
            }
        }
        debug!(
            ips = spray_ips.len(),
            wave = wave + 1,
            probes = probes.len(),
            from_host,
            prefer_stun,
            "birthday paradox port spray wave started"
        );
        let mut seq = 0usize;
        for chunk in probes.chunks(SPRAY_BATCH_SIZE) {
            for &dst in chunk {
                // 检测到校园网 DPI 时偏置 75% 走 RFC 5389 STUN 伪装帧，防止 STUN 白名单丢弃一半喷射包
                let send_stun = if prefer_stun {
                    !seq.is_multiple_of(4)
                } else {
                    !seq.is_multiple_of(2)
                };
                if send_stun {
                    punch.send_disco_ping_stun(dst, &host_cert, round, from_host, false);
                } else {
                    punch.send_disco_ping(dst, &host_cert, round, from_host, false);
                }
                seq += 1;
            }
            tokio::time::sleep(SPRAY_BATCH_PACING).await;
        }
    }
}

struct AuxWinner {
    socket: UdpSocket,
    peer: SocketAddr,
    decoded: DecodedDisco,
}

/// 打开 `cfg.aux_sockets` 个轻量 IPv4 临时 UDP socket，向 `peer_targets` 发双格式 Disco Ping 并等待任意一个命中回包。
/// 优先绑定真实默认网关物理网卡（与 Android 底层物理网络），防止辅助 socket 池在 Clash / Mihomo 全局 TUN 下被代理劫持。
/// 一旦命中，立刻丢弃 `JoinSet` 释放其余全部临时 socket。
async fn race_aux_sockets(
    peer_targets: Vec<SocketAddr>,
    host_cert: [u8; 32],
    round: u32,
    is_host: bool,
    cfg: Config,
) -> Option<AuxWinner> {
    if peer_targets.is_empty() {
        return None;
    }
    let only_loopback = peer_targets.iter().all(|a| a.ip().is_loopback());
    #[cfg(target_os = "android")]
    let phys_route = {
        let _ = only_loopback;
        None
    };
    #[cfg(not(target_os = "android"))]
    let phys_route = if only_loopback {
        None
    } else {
        crate::nic::discover("")
            .await
            .physical
            .and_then(|p| p.v4)
    };
    let aux_count = cfg.aux_sockets;
    let sockets = tokio::task::spawn_blocking(move || {
        let mut out = Vec::with_capacity(aux_count);
        for _ in 0..aux_count {
            let std_sock = match crate::udp::bind_lightweight(phys_route) {
                Ok(s) => s,
                Err(_) if phys_route.is_some() => match crate::udp::bind_lightweight(None) {
                    Ok(s) => s,
                    Err(_) => break,
                },
                Err(_) => break,
            };
            if std_sock.set_nonblocking(true).is_err() {
                continue;
            }
            match UdpSocket::from_std(std_sock) {
                Ok(s) => out.push(s),
                Err(_) => break,
            }
        }
        out
    })
    .await
    .unwrap_or_default();
    if sockets.is_empty() {
        return None;
    }
    debug!(
        targets = ?peer_targets,
        bound = sockets.len(),
        is_host,
        "birthday paradox auxiliary socket pool active"
    );

    let mut tasks = JoinSet::new();
    for (idx, sock) in sockets.into_iter().enumerate() {
        let targets = peer_targets.clone();
        let initial_delay = AUX_BATCH_PACING * (idx / AUX_BATCH_SIZE) as u32;
        tasks.spawn(async move {
            if !initial_delay.is_zero() {
                tokio::time::sleep(initial_delay).await;
            }
            for (t_idx, &dst) in targets.iter().enumerate() {
                if t_idx == 0 {
                    // 主公网目标首轮同时发原生 + STUN 双格式，确保 STUN 白名单校园网下 100% 辅助端口立即可打开洞口
                    let p1 = disco::encode_ping(&host_cert, round, is_host, true, disco::random_tx_id());
                    let p2 = disco::encode_stun_ping(
                        &host_cert,
                        round,
                        is_host,
                        true,
                        disco::random_tx_id(),
                    );
                    let _ = sock.send_to(&p1, dst).await;
                    let _ = sock.send_to(&p2, dst).await;
                } else {
                    let pkt = if (idx + t_idx).is_multiple_of(2) {
                        disco::encode_ping(&host_cert, round, is_host, true, disco::random_tx_id())
                    } else {
                        disco::encode_stun_ping(
                            &host_cert,
                            round,
                            is_host,
                            true,
                            disco::random_tx_id(),
                        )
                    };
                    let _ = sock.send_to(&pkt, dst).await;
                }
            }

            let mut buf = [0u8; 256];
            let mut keepalive = tokio::time::interval(AUX_KEEPALIVE);
            keepalive.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            // 跳过第 0 次立即触发
            keepalive.tick().await;
            let mut ka_tick = idx;

            loop {
                tokio::select! {
                    recv = sock.recv_from(&mut buf) => {
                        let Ok((n, from)) = recv else {
                            return None;
                        };
                        if let Some(decoded) = disco::try_decode(&buf[..n])
                            && decoded.verify(&host_cert, round, is_host)
                        {
                            return Some(AuxWinner {
                                socket: sock,
                                peer: canonical(from),
                                decoded,
                            });
                        }
                    }
                    _ = keepalive.tick() => {
                        ka_tick = ka_tick.wrapping_add(1);
                        for &dst in &targets {
                            let pkt = if ka_tick.is_multiple_of(2) {
                                disco::encode_ping(
                                    &host_cert,
                                    round,
                                    is_host,
                                    true,
                                    disco::random_tx_id(),
                                )
                            } else {
                                disco::encode_stun_ping(
                                    &host_cert,
                                    round,
                                    is_host,
                                    true,
                                    disco::random_tx_id(),
                                )
                            };
                            let _ = sock.send_to(&pkt, dst).await;
                        }
                    }
                }
            }
        });
    }

    while let Some(res) = tasks.join_next().await {
        if let Ok(Some(winner)) = res {
            // 立刻丢弃其余所有临时 socket，释放文件描述符
            drop(tasks);
            return Some(winner);
        }
    }
    None
}

/// 控制端生日悖论突破：
/// 并发执行「主 socket 端口喷射」+「辅助 socket 池竞速」；若辅助 socket 命中，原地升级为带 DPI 伪装的 QUIC 连接。
pub(crate) async fn run_controller(
    main_punch: Punch,
    peer_targets: Vec<SocketAddr>,
    cert: &Cert,
    host_cert: [u8; 32],
    round: u32,
    cfg: Config,
) -> Result<(Connection, Endpoint)> {
    let spray = spray_main_socket(main_punch, peer_targets.clone(), host_cert, round, false, cfg);
    let aux = race_aux_sockets(peer_targets, host_cert, round, false, cfg);

    // 喷射任务与辅 socket 竞速并发执行；即使喷射先结束也继续等待辅 socket 命中直至外层超时
    let winner = tokio::select! {
        w = aux => w,
        () = async {
            spray.await;
            std::future::pending::<()>().await
        } => unreachable!(),
    }
    .ok_or_else(|| anyhow!("birthday paradox auxiliary pool exited without match"))?;

    let local_aux = winner.socket.local_addr().ok();
    info!(
        peer = %winner.peer,
        ?local_aux,
        format = ?winner.decoded.wire_format,
        round,
        "birthday paradox matched on controller auxiliary socket, upgrading to masked QUIC"
    );

    let std_sock = winner
        .socket
        .into_std()
        .context("can't convert winning controller aux socket")?;
    let initial_mask = winner.decoded.supports_mask.then_some(winner.peer);
    let (wrapped, aux_punch, runtime) = socket::wrap_std(std_sock, initial_mask)
        .context("can't wrap winning controller aux socket")?;
    let aux_endpoint =
        Endpoint::new_with_abstract_socket(EndpointConfig::default(), None, wrapped, runtime)
            .context("can't create birthday controller endpoint")?;

    // 先连发 2 帧同格式 Disco Pong 并在 QUIC 握手期补发 2 帧，抵御丢包乱序、确保对端洞口与掩码表就绪
    let tx_id = winner.decoded.tx_id;
    let fmt = winner.decoded.wire_format;
    let peer = winner.peer;
    for _ in 0..2 {
        aux_punch.send_disco_pong_with_format(
            fmt,
            peer,
            &host_cert,
            round,
            false,
            true,
            tx_id,
            Some(peer),
        );
    }

    let client_cfg = tls::client_config(cert, host_cert)?;
    let connecting = aux_endpoint.connect_with(client_cfg, peer, SERVER_NAME)?;
    let refresher = async {
        for delay_ms in [35u64, 95] {
            tokio::time::sleep(Duration::from_millis(delay_ms)).await;
            aux_punch.send_disco_pong_with_format(
                fmt,
                peer,
                &host_cert,
                round,
                false,
                true,
                tx_id,
                Some(peer),
            );
        }
        std::future::pending::<()>().await
    };
    let conn = tokio::time::timeout(HANDOFF_TIMEOUT, async {
        tokio::select! {
            res = connecting => res,
            () = refresher => unreachable!(),
        }
    })
    .await
    .map_err(|_| anyhow!("birthday auxiliary QUIC handshake timed out"))??;

    Ok((conn, aux_endpoint))
}

/// 被控端生日悖论突破：
/// 并发执行「主 socket 端口喷射」+「辅助 socket 池竞速」；若辅助 socket 命中，
/// 原地升级为带 DPI 伪装的服务端 `quinn::Endpoint`，主动发 Disco Pong 通知控制端 `prflx` 地址并接受其直连。
pub(crate) async fn run_host(
    main_punch: Punch,
    peer_targets: Vec<SocketAddr>,
    cert: &Cert,
    controller_cert: [u8; 32],
    round: u32,
    cfg: Config,
) -> Result<(Connection, RecvStream, Endpoint)> {
    let host_cert = cert.fingerprint;
    let spray = spray_main_socket(main_punch, peer_targets.clone(), host_cert, round, true, cfg);
    let aux = race_aux_sockets(peer_targets, host_cert, round, true, cfg);

    let winner = tokio::select! {
        w = aux => w,
        () = async {
            spray.await;
            std::future::pending::<()>().await
        } => unreachable!(),
    }
    .ok_or_else(|| anyhow!("birthday paradox auxiliary pool exited without match"))?;

    let local_aux = winner.socket.local_addr().ok();
    info!(
        peer = %winner.peer,
        ?local_aux,
        format = ?winner.decoded.wire_format,
        round,
        "birthday paradox matched on host auxiliary socket, accepting masked QUIC"
    );

    let std_sock = winner
        .socket
        .into_std()
        .context("can't convert winning host aux socket")?;
    let initial_mask = winner.decoded.supports_mask.then_some(winner.peer);
    let (wrapped, aux_punch, runtime) = socket::wrap_std(std_sock, initial_mask)
        .context("can't wrap winning host aux socket")?;
    let server_cfg = tls::server_config(cert)?;
    let aux_endpoint = Endpoint::new_with_abstract_socket(
        EndpointConfig::default(),
        Some(server_cfg),
        wrapped,
        runtime,
    )
    .context("can't create birthday host endpoint")?;

    // 建好服务端 Endpoint 之后再连续发同格式 Disco Pong 通知控制端本端辅 socket 的公网 prflx 映射
    let tx_id = winner.decoded.tx_id;
    let fmt = winner.decoded.wire_format;
    let peer = winner.peer;
    let announce = async move {
        for delay_ms in [0u64, 50, 120, 250, 450, 800, 1200, 1800] {
            if delay_ms > 0 {
                tokio::time::sleep(Duration::from_millis(delay_ms)).await;
            }
            aux_punch.send_disco_pong_with_format(
                fmt,
                peer,
                &host_cert,
                round,
                true,
                true,
                tx_id,
                Some(peer),
            );
        }
        std::future::pending::<()>().await
    };

    let accept = async {
        while let Some(incoming) = aux_endpoint.accept().await {
            let Ok(connecting) = incoming.accept() else {
                continue;
            };
            let Ok(conn) = connecting.await else {
                continue;
            };
            if tls::peer_fingerprint(&conn) != Some(controller_cert) {
                conn.close(0u32.into(), b"unexpected peer");
                continue;
            }
            if let Ok(first) = conn.accept_uni().await {
                return Ok((conn, first));
            }
        }
        Err(anyhow!("birthday host endpoint closed before accepting peer"))
    };

    let (conn, first) = tokio::time::timeout(HANDOFF_TIMEOUT, async {
        tokio::select! {
            res = accept => res,
            () = announce => unreachable!(),
        }
    })
    .await
    .map_err(|_| anyhow!("birthday host accept timed out"))??;

    Ok((conn, first, aux_endpoint))
}
