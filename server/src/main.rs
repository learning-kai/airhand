//! Airhand 中转服务器。
//!
//! 环境变量：
//! * `AIRHAND_LISTEN`        监听地址，默认 `0.0.0.0:4433`（UDP）
//! * `AIRHAND_CERT`          证书路径，默认 `data/cert.pem`，`data` 是服务端程序旁边的文件夹（不存在则自动创建，证书不存在则自动生成）
//! * `AIRHAND_KEY`           私钥路径，默认 `data/key.pem`（同上）
//! * `AIRHAND_DB`            SQLite 数据库（固定控制码的绑定表、作废了的控制码，见 [`codes`]），默认和证书放在同一个目录（默认 `data/airhand.db`）
//! * `AIRHAND_CERT_NAMES`    自动生成证书时的 SAN，逗号分隔，默认 `airhand,localhost`
//! * `AIRHAND_MAX_SESSIONS`  每台被控端最多同时被几个控制端连接，默认 8
//! * `AIRHAND_MAX_CONNS_PER_IP` 同一个来源（IPv4 地址 / IPv6 的 /64）最多同时有几条连接，默认 128
//!   （网页控制台每个标签页一条；公司出口 IP 后面可能有很多台被控端）
//! * `AIRHAND_NEW_CODES_PER_IP` 同一个来源（IPv4 地址 / IPv6 的 /48）10 分钟内最多分配几个新控制码，默认 30
//!   （取回原来的控制码不算）
//! * `AIRHAND_CONNECTS_PER_MINUTE` 同一个来源（IPv4 地址 / IPv6 的 /64）一分钟内最多向同一台被控端发起几个会话，默认 6
//!   （不低于 `AIRHAND_MAX_SESSIONS`；带重连凭证的也算）
//! * `AIRHAND_MAX_FILE_SIZE` 剪贴板传文件时一次粘贴经中转最多传多少，默认 `50MiB`（可以写 `512KiB`、`2GiB`、字节数；
//!   `0`：中转不传文件，只能走直连；`unlimited`：不限）。直连通着时不受它限制（见 `airhand_proto::files`）
//! * `AIRHAND_PUBLIC_ADDR`   对外提供给客户端连接的公网 `host:port`（设置后启动时自动输出配置码和终端二维码）
//! * `AIRHAND_SERVER_NAME`   写入配置码的可选节点名称
//! * `RUST_LOG`              日志级别，默认 `info`
//!
//! 子命令：
//! * `airhand-server invite <public_addr> [server_name]`  只读读取当前证书指纹，输出 `airhand://` 配置码与终端二维码（不影响正在运行的服务）

mod backbone;
mod broker;
mod codes;
mod telemetry;
mod ticket;
mod tls;

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use airhand_proto::{ALPN, BACKBONE_ALPN, RELAY_EDGE_ALPN};
use anyhow::{Context, Result};
use quinn::crypto::rustls::QuicServerConfig;
use quinn::{Endpoint, EndpointConfig, ServerConfig, TransportConfig, VarInt};
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use tracing::info;

fn env_or(key: &str, default: &str) -> String {
    std::env::var(key)
        .ok()
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| default.to_string())
}

/// 服务端程序旁边的 `data` 文件夹：证书、私钥和数据库默认都放在这里，不放在系统目录里。
/// 这里只算出路径，文件夹在真正要写文件时才创建（见 `tls::load_or_generate` 和 `codes`），
/// 所以三个路径都用环境变量指到别处时，程序旁边不会多出一个空文件夹。
/// 取不到程序自己的路径时退回当前目录下的 `data`。
fn default_data_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join("data")))
        .unwrap_or_else(|| PathBuf::from("data"))
}

/// 和 [`env_or`] 一样（没设置、或者只有空白就用默认值），但是给路径用的
fn env_path(key: &str, default: PathBuf) -> PathBuf {
    std::env::var(key)
        .ok()
        .filter(|v| !v.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or(default)
}

/// 针对实时画面优化的传输参数（客户端见 `crates/airhand-link/src/net.rs`）。
///
/// QUIC 的空闲超时取两端中较短的一个：客户端设置的更短（10 秒，2 秒保活），掉线检测以客户端为准；
/// 这里的值兜底那些不发保活的连接。
pub fn transport_config() -> TransportConfig {
    let mut t = TransportConfig::default();
    // 双向流只有信令流（以及复用边缘连接时多次出示票据）；会话的通道是单向流，控制和大块通道每端各一条，
    // 画面每帧一条（每个会话每端同时开着的不超过 MAX_FRAME_STREAMS 条）
    t.max_concurrent_bidi_streams(VarInt::from_u32(8));
    t.max_concurrent_uni_streams(VarInt::from_u32(1024));
    t.max_idle_timeout(Some(Duration::from_secs(30).try_into().unwrap()));
    t.keep_alive_interval(Some(Duration::from_secs(4)));
    t.initial_mtu(1200);
    t.min_mtu(1200);
    t.mtu_discovery_config(None);
    let mut ack_freq = quinn::AckFrequencyConfig::default();
    ack_freq.max_ack_delay(Some(Duration::from_millis(2)));
    ack_freq.reordering_threshold(VarInt::from_u32(2));
    t.ack_frequency_config(Some(ack_freq));
    // 服务器只转发：收到就转出去，窗口只要盖住一段链路的带宽时延积（100 Mbps × 300 ms ≈ 3.75 MB）。
    // 窗口就是服务器肯替一条连接缓存多少：不读数据的一方（或者故意这样做的攻击者）最多让服务器缓存
    // 接收 16 MiB + 发送 16 MiB，而不是几百 MiB。在途的画面由应用层 ACK 控制，不靠这里的窗口：
    // 每个会话最多 码率 × (RTT + 50 ms)、不超过 4 MiB（airhand_link::flow），画面占不满发送窗口，
    // 同一连接上的 Bye 还写得进去
    t.stream_receive_window(VarInt::from_u32(4 * 1024 * 1024));
    t.receive_window(VarInt::from_u32(16 * 1024 * 1024));
    t.send_window(16 * 1024 * 1024);
    // 多会话共享一条连接。限制声音及控制数据报的缓存，满时优先发新包。
    t.datagram_receive_buffer_size(Some(256 * 1024));
    t.datagram_send_buffer_size(256 * 1024);
    // BBR：在有随机丢包的网络（Wi-Fi/跨境）上比 Cubic 更能维持吞吐，且排队延迟更低
    t.initial_rtt(Duration::from_millis(50));
    t.congestion_controller_factory(Arc::new(quinn::congestion::BbrConfig::default()));
    t
}

/// 服务端 UDP 包装层：
/// 1. 清零出站 ECN 位，避免校园网/老旧网关丢弃带 ECT(0) 的握手回包；
/// 2. 自动识别经 `airhand_link::obfs` 伪装的 QUIC Long Header 握手包并用同等伪装回复握手阶段，
///    同时对明文客户端和进入 1-RTT 后的所有媒体数据包零开销原样直通（100% 兼容官方 v0.4.1 客户端）；
/// 3. **M1 无状态 16B→24B 物理层探活原地秒回**：拦截 `[0x00, b'a', b'h', b'r']` 探测包，
///    无锁读取 [`broker::fabric::ProbeMetrics`] 原子水位并原地回传 24B 响应，绝不进入 QUIC 协议栈。
#[derive(Debug)]
struct ServerUdpSocket {
    inner: Arc<dyn quinn::AsyncUdpSocket>,
    masked_peers: std::sync::Mutex<std::collections::HashMap<SocketAddr, std::time::Instant>>,
    probe_metrics: Arc<broker::fabric::ProbeMetrics>,
}

impl ServerUdpSocket {
    const MASK_TTL: Duration = Duration::from_secs(60);

    #[allow(dead_code)]
    fn new(inner: Arc<dyn quinn::AsyncUdpSocket>) -> Arc<Self> {
        Self::new_with_metrics(inner, broker::fabric::ProbeMetrics::new(1, false))
    }

    fn new_with_metrics(
        inner: Arc<dyn quinn::AsyncUdpSocket>,
        probe_metrics: Arc<broker::fabric::ProbeMetrics>,
    ) -> Arc<Self> {
        Arc::new(Self {
            inner,
            masked_peers: std::sync::Mutex::new(std::collections::HashMap::new()),
            probe_metrics,
        })
    }

    fn remember_masked(&self, peer: SocketAddr) {
        let now = std::time::Instant::now();
        let peer = airhand_link::obfs::canonical_addr(peer);
        let mut map = self.masked_peers.lock().unwrap();
        if map.len() >= 128 {
            map.retain(|_, seen| now.duration_since(*seen) < Self::MASK_TTL);
        }
        map.insert(peer, now);
    }

    fn is_masked(&self, peer: SocketAddr) -> bool {
        let peer = airhand_link::obfs::canonical_addr(peer);
        let map = self.masked_peers.lock().unwrap();
        map.get(&peer)
            .is_some_and(|seen| seen.elapsed() < Self::MASK_TTL)
    }
}

impl quinn::AsyncUdpSocket for ServerUdpSocket {
    fn create_io_poller(self: Arc<Self>) -> std::pin::Pin<Box<dyn quinn::UdpPoller>> {
        self.inner.clone().create_io_poller()
    }

    fn try_send(&self, transmit: &quinn::udp::Transmit) -> std::io::Result<()> {
        if airhand_link::obfs::is_long_header(transmit.contents)
            && self.is_masked(transmit.destination)
        {
            if let Some(seg) = transmit
                .segment_size
                .filter(|&s| s > 0 && s < transmit.contents.len())
            {
                for chunk in transmit.contents.chunks(seg) {
                    if airhand_link::obfs::is_long_header(chunk) {
                        let masked = airhand_link::obfs::mask_long_header(chunk);
                        self.inner.try_send(&quinn::udp::Transmit {
                            destination: transmit.destination,
                            ecn: None,
                            contents: &masked,
                            segment_size: None,
                            src_ip: transmit.src_ip,
                        })?;
                    } else {
                        self.inner.try_send(&quinn::udp::Transmit {
                            destination: transmit.destination,
                            ecn: None,
                            contents: chunk,
                            segment_size: None,
                            src_ip: transmit.src_ip,
                        })?;
                    }
                }
                return Ok(());
            }
            let masked = airhand_link::obfs::mask_long_header(transmit.contents);
            return self.inner.try_send(&quinn::udp::Transmit {
                destination: transmit.destination,
                ecn: None,
                contents: &masked,
                segment_size: None,
                src_ip: transmit.src_ip,
            });
        }
        self.inner.try_send(&quinn::udp::Transmit {
            destination: transmit.destination,
            ecn: None,
            contents: transmit.contents,
            segment_size: transmit.segment_size,
            src_ip: transmit.src_ip,
        })
    }

    fn poll_recv(
        &self,
        cx: &mut std::task::Context,
        bufs: &mut [std::io::IoSliceMut<'_>],
        meta: &mut [quinn::udp::RecvMeta],
    ) -> std::task::Poll<std::io::Result<usize>> {
        loop {
            let count = match self.inner.poll_recv(cx, bufs, meta) {
                std::task::Poll::Ready(Ok(n)) => n,
                other => return other,
            };
            if count == 0 {
                return std::task::Poll::Ready(Ok(0));
            }
            let mut kept = 0usize;
            for i in 0..count {
                let mut len = meta[i].len.min(bufs[i].len());
                // M1 无状态 16B→24B 边缘节点探活快路径（首字节 0x00 与 QUIC 完全正交，零堆分配原地秒回）
                if let Some(req) =
                    airhand_proto::relay_fabric::decode_probe_req(&bufs[i][..len])
                {
                    let resp = self.probe_metrics.build_probe_resp(req.nonce);
                    let wire = airhand_proto::relay_fabric::encode_probe_resp(&resp);
                    let _ = self.inner.try_send(&quinn::udp::Transmit {
                        destination: meta[i].addr,
                        ecn: None,
                        contents: &wire,
                        segment_size: None,
                        src_ip: meta[i].dst_ip,
                    });
                    continue;
                }
                if let Some(plain_len) = airhand_link::obfs::unmask_in_place(&mut bufs[i][..len]) {
                    meta[i].len = plain_len;
                    len = plain_len;
                    self.remember_masked(meta[i].addr);
                }
                if kept != i {
                    let copy_len = len.min(bufs[kept].len());
                    let (left, right) = bufs.split_at_mut(i);
                    left[kept][..copy_len].copy_from_slice(&right[0][..copy_len]);
                    meta[kept] = meta[i];
                    meta[kept].len = copy_len;
                }
                kept += 1;
            }
            if kept > 0 {
                return std::task::Poll::Ready(Ok(kept));
            }
        }
    }

    fn local_addr(&self) -> std::io::Result<SocketAddr> {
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

pub fn server_config(
    chain: Vec<CertificateDer<'static>>,
    key: PrivateKeyDer<'static>,
) -> Result<ServerConfig> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut tls = rustls::ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_no_client_auth()
        .with_single_cert(chain, key)
        .context("the certificate and private key don't match")?;
    tls.alpn_protocols = vec![ALPN.to_vec(), RELAY_EDGE_ALPN.to_vec(), BACKBONE_ALPN.to_vec()];
    tls.max_early_data_size = 0;

    let mut cfg = ServerConfig::with_crypto(Arc::new(QuicServerConfig::try_from(tls)?));
    cfg.transport_config(Arc::new(transport_config()));
    Ok(cfg)
}

#[tokio::main]
async fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("invite") {
        return run_invite_cmd(&args[2..]);
    }

    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();

    let listen: SocketAddr = env_or("AIRHAND_LISTEN", "0.0.0.0:4433")
        .parse()
        .context("invalid AIRHAND_LISTEN")?;
    let data_dir = default_data_dir();
    let cert_path = env_path("AIRHAND_CERT", data_dir.join("cert.pem"));
    let key_path = env_path("AIRHAND_KEY", data_dir.join("key.pem"));
    let db_path = match std::env::var("AIRHAND_DB") {
        Ok(v) if !v.trim().is_empty() => PathBuf::from(v),
        _ => cert_path
            .parent()
            .map(|d| d.join("airhand.db"))
            .unwrap_or_else(|| PathBuf::from("airhand.db")),
    };
    let names: Vec<String> = env_or("AIRHAND_CERT_NAMES", "airhand,localhost")
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    let max_sessions: usize = env_or("AIRHAND_MAX_SESSIONS", "8")
        .parse()
        .unwrap_or(8)
        .max(1);
    let number = |key: &str, default: usize| -> usize {
        env_or(key, &default.to_string())
            .parse()
            .unwrap_or(default)
            .max(1)
    };
    let max_conns_per_ip = number(
        "AIRHAND_MAX_CONNS_PER_IP",
        broker::Config::DEFAULT_MAX_CONNS_PER_IP,
    );
    let new_codes_per_ip = number(
        "AIRHAND_NEW_CODES_PER_IP",
        broker::Config::DEFAULT_NEW_CODES_PER_IP,
    );
    // 不低于每台被控端的会话数：不然同一个出口 IP 后面的人坐不满一台被控端
    let connects_per_minute = number(
        "AIRHAND_CONNECTS_PER_MINUTE",
        broker::Config::DEFAULT_CONNECTS_PER_MINUTE,
    )
    .max(max_sessions);
    let file_limit = match std::env::var("AIRHAND_MAX_FILE_SIZE") {
        Ok(v) if !v.trim().is_empty() => {
            parse_size(&v).with_context(|| format!("invalid AIRHAND_MAX_FILE_SIZE: {v:?}"))?
        }
        _ => Some(broker::Config::DEFAULT_FILE_LIMIT),
    };

    let mode_arg = args.iter().skip(1).find_map(|a| a.strip_prefix("--mode="));
    let mode_raw = mode_arg
        .map(str::to_string)
        .or_else(|| opt_env("AIRHAND_SERVER_MODE"))
        .unwrap_or_else(|| "hybrid".to_string());
    let server_mode = broker::fabric::ServerMode::parse(&mode_raw)?;
    let relay_id: u16 = opt_env("AIRHAND_RELAY_ID")
        .and_then(|s| s.parse().ok())
        .unwrap_or(1);

    let backbone_peers = match opt_env("AIRHAND_BACKBONE_PEERS") {
        Some(raw) => backbone::parse_backbone_peers(&raw)?,
        None => Vec::new(),
    };
    let supports_backbone = !backbone_peers.is_empty()
        || opt_env("AIRHAND_BACKBONE_ENABLE").is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
    let backbone_mesh = if server_mode.is_edge_relay() && supports_backbone {
        Some(backbone::BackboneMesh::new(relay_id, backbone_peers))
    } else {
        None
    };

    let ticket_key_path = env_path(
        "AIRHAND_TICKET_KEY",
        cert_path
            .parent()
            .map(|d| d.join("ticket_ed25519.pkcs8"))
            .unwrap_or_else(|| data_dir.join("ticket_ed25519.pkcs8")),
    );
    let ticket_authority = if server_mode.is_coordinator() {
        let auth = match opt_env("AIRHAND_TICKET_SEED_HEX") {
            Some(seed) => ticket::TicketAuthority::from_seed_hex(&seed)?,
            None => ticket::TicketAuthority::load_or_generate(&ticket_key_path)?,
        };
        info!(
            "Relay Fabric Ed25519 ticket pubkey: {}",
            auth.public_key_hex()
        );
        Some(Arc::new(auth))
    } else {
        None
    };
    let ticket_verifier = if server_mode.is_edge_relay() {
        if let Some(pub_hex) = opt_env("AIRHAND_TICKET_PUBKEY_HEX") {
            Some(Arc::new(ticket::TicketVerifier::from_hex(&pub_hex)?))
        } else if let Some(auth) = &ticket_authority {
            Some(Arc::new(auth.verifier()))
        } else {
            anyhow::bail!(
                "AIRHAND_TICKET_PUBKEY_HEX is required when running in --mode=relay (stateless edge)"
            );
        }
    } else {
        None
    };

    let probe_metrics = broker::fabric::ProbeMetrics::new(relay_id, supports_backbone);

    // Require account authorization before creating the public UDP listener (skipped in stateless relay mode).
    let broker = broker::Broker::new_with_fabric(
        broker::Config {
            max_sessions_per_host: max_sessions,
            db: server_mode.is_coordinator().then_some(db_path),
            max_conns_per_ip,
            new_codes_per_ip,
            connects_per_minute,
            file_limit,
        },
        broker::FabricConfig {
            mode: server_mode,
            relay_id,
            probe_metrics: probe_metrics.clone(),
            ticket_authority,
            ticket_verifier,
            backbone: backbone_mesh.clone(),
        },
    )?;
    broker.spawn_codes_sync();

    let cert = tls::load_or_generate(&cert_path, &key_path, &names)?;
    info!("Certificate SHA-256 fingerprint: {}", cert.fingerprint);
    log_share_invite(&cert.fingerprint);

    // 收发缓冲区调大了的 socket（见 airhand_link::udp；Linux 上还要在宿主机上调大 net.core.rmem_max / wmem_max）
    let socket = airhand_link::udp::bind(listen, false)
        .with_context(|| format!("can't listen on {listen}"))?;
    let runtime = quinn::default_runtime().context("no async runtime")?;
    let wrapped = ServerUdpSocket::new_with_metrics(
        runtime
            .wrap_udp_socket(socket)
            .with_context(|| format!("can't wrap UDP socket on {listen}"))?,
        probe_metrics,
    );
    let endpoint = Endpoint::new_with_abstract_socket(
        EndpointConfig::default(),
        Some(server_config(cert.chain, cert.key)?),
        wrapped,
        runtime,
    )
    .with_context(|| format!("can't listen on {listen}"))?;
    info!(
        mode = server_mode.as_str(),
        relay_id,
        supports_backbone,
        "AirHand server started on udp://{listen} (ECN-safe + DPI-camouflage + 16B/24B probe responder), up to {max_sessions} sessions per host"
    );
    match file_limit {
        None => info!("clipboard files: no limit on what the relay carries"),
        Some(0) => info!("clipboard files: not relayed (direct connections only)"),
        Some(n) => info!(
            "clipboard files: up to {} per paste through the relay (no limit on direct connections)",
            format_size(n)
        ),
    }

    tokio::spawn(broker.clone().janitor());
    telemetry::spawn_from_env(broker.clone(), listen, cert.fingerprint.clone());
    if let Some(mesh) = backbone_mesh {
        tokio::spawn(mesh.maintain_loop());
    }
    // Unix SIGUSR1：零中断优雅排空切换（toggle draining 并通知存量会话热迁）
    #[cfg(unix)]
    {
        let broker_drain = broker.clone();
        tokio::spawn(async move {
            use tokio::signal::unix::{SignalKind, signal};
            if let Ok(mut usr1) = signal(SignalKind::user_defined1()) {
                while usr1.recv().await.is_some() {
                    let next = !broker_drain.probe_metrics().is_draining();
                    broker_drain.set_draining(next);
                }
            }
        });
    }
    {
        let broker = broker.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(300));
            tick.tick().await;
            loop {
                tick.tick().await;
                let st = broker.stats();
                info!(
                    "status: {} host(s) online, {} session(s) ({} still starting), {} edge session(s), {} fixed control code(s), \
                     {} retired control code(s), {} of clipboard files relayed since startup",
                    st.hosts,
                    st.sessions,
                    st.starting,
                    broker.edge_session_count(),
                    st.fixed,
                    st.retired,
                    format_size(broker.relayed_file_bytes())
                );
            }
        });
    }

    let shutdown = shutdown_signal();
    tokio::pin!(shutdown);
    loop {
        tokio::select! {
            incoming = endpoint.accept() => {
                let Some(incoming) = incoming else { break };
                tokio::spawn(broker.clone().handle_incoming(incoming));
            }
            _ = &mut shutdown => {
                info!("shutting down…");
                break;
            }
        }
    }
    endpoint.close(VarInt::from_u32(0), b"server shutdown");
    let _ = tokio::time::timeout(Duration::from_secs(3), endpoint.wait_idle()).await;
    broker.flush_bindings().await;
    Ok(())
}


fn opt_env(key: &str) -> Option<String> {
    std::env::var(key)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

/// 将字符串渲染为终端可扫描的 Unicode 半块二维码
fn render_qr_terminal(payload: &str) -> Result<String> {
    use qrcode::render::unicode;
    let code = qrcode::QrCode::new(payload.as_bytes()).context("failed to encode QR code")?;
    Ok(code
        .render::<unicode::Dense1x2>()
        .dark_color(unicode::Dense1x2::Light)
        .light_color(unicode::Dense1x2::Dark)
        .quiet_zone(true)
        .build())
}

/// 启动日志中输出客户端配置码与二维码（未配置 AIRHAND_PUBLIC_ADDR 时输出按需生成命令，不画假二维码）
fn log_share_invite(fingerprint: &str) {
    let Some(public_addr) = opt_env("AIRHAND_PUBLIC_ADDR") else {
        info!(
            "Share server config: set AIRHAND_PUBLIC_ADDR=<your-host:4433> or run:              docker compose exec airhand airhand-server invite <your-host:4433> [name]"
        );
        return;
    };
    let name = opt_env("AIRHAND_SERVER_NAME");
    match airhand_link::invite::ServerInvite::new(&public_addr, fingerprint, name.as_deref()) {
        Ok(invite) => {
            let uri = invite.to_uri();
            info!("Client invite URI: {uri}");
            match render_qr_terminal(&uri) {
                Ok(qr) => info!("Scan with the AirHand mobile app:\n{qr}"),
                Err(e) => tracing::warn!("failed to render QR code: {e:#}"),
            }
        }
        Err(e) => {
            tracing::warn!("invalid AIRHAND_PUBLIC_ADDR ({public_addr:?}): {e}");
        }
    }
}

/// 只读子命令：`airhand-server invite <public_addr> [server_name]`
fn run_invite_cmd(args: &[String]) -> Result<()> {
    if matches!(args.first().map(String::as_str), Some("-h" | "--help")) {
        println!("Usage: airhand-server invite <public_addr> [server_name]");
        println!("Example: airhand-server invite relay.example.com:4433 \"My Relay\"");
        println!("Reads AIRHAND_CERT (default: data/cert.pem) read-only without starting the server.");
        return Ok(());
    }

    let addr = args
        .first()
        .cloned()
        .or_else(|| opt_env("AIRHAND_PUBLIC_ADDR"))
        .context("missing <public_addr> (e.g. airhand-server invite relay.example.com:4433 [name])")?;
    let name = args
        .get(1)
        .cloned()
        .or_else(|| opt_env("AIRHAND_SERVER_NAME"));

    let data_dir = default_data_dir();
    let cert_path = env_path("AIRHAND_CERT", data_dir.join("cert.pem"));
    let fp = tls::read_fingerprint(&cert_path)?;
    let invite = airhand_link::invite::ServerInvite::new(&addr, &fp, name.as_deref())
        .context("invalid invite parameters")?;
    let uri = invite.to_uri();
    let qr = render_qr_terminal(&uri)?;

    println!("Invite URI:\n{uri}\n");
    println!("QR Code (scan with the AirHand mobile app):\n{qr}");
    Ok(())
}

/// 解析大小：字节数，或者带单位（`KiB` / `MiB` / `GiB`，`K` / `KB` / `M` / `MB` / `G` / `GB` 也按 1024 算，不分大小写）。
/// `unlimited` / `none` 是不限（`None`）
fn parse_size(s: &str) -> Result<Option<u64>> {
    let s = s.trim().to_ascii_lowercase();
    if s == "unlimited" || s == "none" {
        return Ok(None);
    }
    let split = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
    let (digits, unit) = s.split_at(split);
    let n: u64 = digits.parse().context("not a number")?;
    let shift = match unit.trim() {
        "" | "b" => 0,
        "k" | "kb" | "kib" => 10,
        "m" | "mb" | "mib" => 20,
        "g" | "gb" | "gib" => 30,
        "t" | "tb" | "tib" => 40,
        other => anyhow::bail!("unknown unit {other:?}"),
    };
    let n = n.checked_mul(1 << shift).context("too large")?;
    Ok(Some(n))
}

/// 日志里的大小（二进制单位，一位小数）
fn format_size(n: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut v = n as f64;
    let mut unit = 0;
    while v >= 1024.0 && unit < UNITS.len() - 1 {
        v /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{n} B")
    } else {
        format!("{v:.1} {}", UNITS[unit])
    }
}

async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut term = signal(SignalKind::terminate()).expect("signal");
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {},
            _ = term.recv() => {},
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

#[cfg(test)]
mod size_tests {
    use super::*;

    #[test]
    fn sizes() {
        assert_eq!(parse_size("50MiB").unwrap(), Some(50 << 20));
        assert_eq!(parse_size(" 512 kb ").unwrap(), Some(512 << 10));
        assert_eq!(parse_size("2G").unwrap(), Some(2 << 30));
        assert_eq!(parse_size("1048576").unwrap(), Some(1 << 20));
        assert_eq!(parse_size("0").unwrap(), Some(0));
        assert_eq!(parse_size("Unlimited").unwrap(), None);
        assert!(parse_size("lots").is_err());
        assert!(parse_size("5 parsecs").is_err());
        assert!(parse_size("99999999999999999999").is_err());
        assert_eq!(format_size(50 << 20), "50.0 MiB");
        assert_eq!(format_size(12), "12 B");
    }

    /// 端到端验证：模拟校园网防火墙丢弃所有明文 QUIC Long Header 包（双向，首字节 bit7 == 1），
    /// 客户端在 500ms 后自动切到无特征伪装握手并穿过防火墙完成 Airhand 信令建连；同时明文客户端直连照常可用。
    #[tokio::test]
    async fn dpi_blocked_campus_wifi_connects_via_masked_fallback() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let dir = std::env::temp_dir().join(format!(
            "airhand-dpi-test-{}-{}",
            std::process::id(),
            rand::random::<u32>()
        ));
        let cert = tls::load_or_generate(
            &dir.join("cert.pem"),
            &dir.join("key.pem"),
            &["localhost".into(), "127.0.0.1".into(), "airhand".into()],
        )
        .unwrap();
        let fp = cert.fingerprint.clone();
        let runtime = quinn::default_runtime().unwrap();
        let raw = airhand_link::udp::bind("127.0.0.1:0".parse().unwrap(), false).unwrap();
        let wrapped = ServerUdpSocket::new(runtime.wrap_udp_socket(raw).unwrap());
        let endpoint = Endpoint::new_with_abstract_socket(
            EndpointConfig::default(),
            Some(server_config(cert.chain, cert.key).unwrap()),
            wrapped,
            runtime,
        )
        .unwrap();
        let server_addr = endpoint.local_addr().unwrap();

        let broker = broker::Broker::new_for_test(broker::Config {
            max_sessions_per_host: 4,
            db: None,
            max_conns_per_ip: broker::Config::DEFAULT_MAX_CONNS_PER_IP,
            new_codes_per_ip: broker::Config::DEFAULT_NEW_CODES_PER_IP,
            connects_per_minute: broker::Config::DEFAULT_CONNECTS_PER_MINUTE,
            file_limit: Some(broker::Config::DEFAULT_FILE_LIMIT),
        })
        .unwrap();
        let accept_task = {
            let endpoint = endpoint.clone();
            let broker = broker.clone();
            tokio::spawn(async move {
                while let Some(incoming) = endpoint.accept().await {
                    tokio::spawn(broker.clone().handle_incoming(incoming));
                }
            })
        };

        // 1. 模拟校园网 DPI 代理：双向丢弃所有明文 QUIC Long Header 包（首字节 bit7 == 1），仅放行非 Long Header 包
        let dropped_plain = Arc::new(AtomicUsize::new(0));
        let forwarded_masked = Arc::new(AtomicUsize::new(0));
        let proxy = Arc::new(tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap());
        let proxy_addr = proxy.local_addr().unwrap();
        let dpi_task = {
            let proxy = proxy.clone();
            let dropped = dropped_plain.clone();
            let forwarded = forwarded_masked.clone();
            tokio::spawn(async move {
                // 每个 client 源地址分配一个独立上游 socket，实现完整 NAT + DPI 过滤
                let mut by_client: std::collections::HashMap<
                    SocketAddr,
                    Arc<tokio::net::UdpSocket>,
                > = std::collections::HashMap::new();
                let mut buf = vec![0u8; 65536];
                while let Ok((n, from)) = proxy.recv_from(&mut buf).await {
                    if n > 0 && airhand_link::obfs::is_long_header(&buf[..n]) {
                        dropped.fetch_add(1, Ordering::Relaxed);
                        continue;
                    }
                    forwarded.fetch_add(1, Ordering::Relaxed);
                    let up = by_client.entry(from).or_insert_with(|| {
                        let std_sock = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
                        std_sock.set_nonblocking(true).unwrap();
                        let s = Arc::new(tokio::net::UdpSocket::from_std(std_sock).unwrap());
                        let s_read = s.clone();
                        let proxy_back = proxy.clone();
                        let dropped_back = dropped.clone();
                        tokio::spawn(async move {
                            let mut rbuf = vec![0u8; 65536];
                            while let Ok((m, _)) = s_read.recv_from(&mut rbuf).await {
                                // 反向也做严格 DPI：若服务端发出明文 Long Header 也丢弃！
                                if m > 0 && airhand_link::obfs::is_long_header(&rbuf[..m]) {
                                    dropped_back.fetch_add(1, Ordering::Relaxed);
                                    continue;
                                }
                                let _ = proxy_back.send_to(&rbuf[..m], from).await;
                            }
                        });
                        s
                    });
                    let _ = up.send_to(&buf[..n], server_addr).await;
                }
            })
        };

        // 穿过严苛 DPI 代理连接：必须自动切到伪装握手并在 3 秒内建连成功！
        let cfg =
            airhand_link::LinkConfig::new(proxy_addr.to_string(), &fp, "pad", "Android 14").unwrap();
        let sig = tokio::time::timeout(
            Duration::from_secs(3),
            airhand_link::net::connect_signal(&cfg, airhand_proto::Role::Controller, None),
        )
        .await
        .expect("connect through campus DPI proxy must not time out")
        .expect("connect through campus DPI proxy must succeed");
        assert!(
            dropped_plain.load(Ordering::Relaxed) >= 1,
            "plain QUIC Initial should have been dropped by simulated campus DPI"
        );
        assert!(forwarded_masked.load(Ordering::Relaxed) >= 1);
        sig.conn.close(VarInt::from_u32(0), b"done");

        // 2. 同时验证普通明文直连到同一服务端也能正常工作（向后兼容官方客户端）
        let cfg_direct =
            airhand_link::LinkConfig::new(server_addr.to_string(), &fp, "pc", "Windows 11")
                .unwrap();
        let sig2 = tokio::time::timeout(
            Duration::from_secs(3),
            airhand_link::net::connect_signal(
                &cfg_direct,
                airhand_proto::Role::Controller,
                None,
            ),
        )
        .await
        .expect("plain connect must not time out")
        .expect("plain connect must succeed");
        sig2.conn.close(VarInt::from_u32(0), b"done");

        dpi_task.abort();
        accept_task.abort();
        endpoint.close(VarInt::from_u32(0), b"test end");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn read_fingerprint_is_read_only_and_matches_generated_cert() {
        let dir = std::env::temp_dir().join(format!(
            "airhand-invite-test-{}-{}",
            std::process::id(),
            rand::random::<u32>()
        ));
        let cert_path = dir.join("cert.pem");
        let key_path = dir.join("key.pem");

        // 证书不存在时必须报错，且绝不能偷偷创建文件
        assert!(tls::read_fingerprint(&cert_path).is_err());
        assert!(!cert_path.exists());

        let loaded = tls::load_or_generate(
            &cert_path,
            &key_path,
            &["localhost".into(), "airhand".into()],
        )
        .unwrap();
        let read_only_fp = tls::read_fingerprint(&cert_path).unwrap();
        assert_eq!(read_only_fp, loaded.fingerprint);

        let inv = airhand_link::invite::ServerInvite::new(
            "relay.example.com:4433",
            &read_only_fp,
            Some("测试节点"),
        )
        .unwrap();
        let qr = render_qr_terminal(&inv.to_uri()).unwrap();
        assert!(qr.lines().count() > 10);

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// M1 端到端验证：真实 `ServerUdpSocket` + `quinn::Endpoint` 在 `poll_recv` 原地秒回 16B→24B 探活包，
    /// 携带实时负载、CPU、会话数与骨干能力，并在切换 `draining` 后立即向探测端反映排空状态。
    #[tokio::test]
    async fn server_udp_socket_answers_stateless_16b_probe_with_live_metrics_and_draining() {
        use std::sync::atomic::Ordering;

        let dir = std::env::temp_dir().join(format!(
            "airhand-probe-e2e-{}-{}",
            std::process::id(),
            rand::random::<u32>()
        ));
        let cert = tls::load_or_generate(
            &dir.join("cert.pem"),
            &dir.join("key.pem"),
            &["localhost".into(), "airhand".into()],
        )
        .unwrap();
        let metrics = broker::fabric::ProbeMetrics::new(42, true);
        metrics.load_bps_pct_x100.store(3450, Ordering::Relaxed);
        metrics.cpu_pct_x100.store(1200, Ordering::Relaxed);
        metrics.active_sessions.store(9, Ordering::Relaxed);

        let sock = airhand_link::udp::bind("127.0.0.1:0".parse().unwrap(), false).unwrap();
        let runtime = quinn::default_runtime().unwrap();
        let wrapped = ServerUdpSocket::new_with_metrics(
            runtime.wrap_udp_socket(sock).unwrap(),
            metrics.clone(),
        );
        let endpoint = Endpoint::new_with_abstract_socket(
            EndpointConfig::default(),
            Some(server_config(cert.chain, cert.key).unwrap()),
            wrapped,
            runtime,
        )
        .unwrap();
        let server_addr = endpoint.local_addr().unwrap();

        let desc = airhand_proto::relay_fabric::RelayDescriptor {
            id: 42,
            name: "edge-42".into(),
            region: "cn-east".into(),
            addrs: vec![server_addr.to_string()],
            cert_fp: [0u8; 32],
            bandwidth_cap_mbps: 1000,
            load_pct_x100: 0,
            draining: false,
            supports_tcp443: false,
            supports_backbone: true,
        };
        let prober = airhand_link::relay_probe::RelayProber::new(
            airhand_link::relay_probe::ProbeConfig {
                burst_count: 3,
                burst_spacing: Duration::from_millis(10),
                probe_timeout: Duration::from_millis(200),
                tcp_probe_timeout: Duration::from_millis(100),
                max_concurrency: 4,
                bypass_tun: false,
            },
        );

        let res1 = prober.probe_relay(&desc).await;
        assert!(res1.reachable());
        assert_eq!(res1.sample.relay_id, 42);
        assert_eq!(res1.sample.load_pct_x100, 3450);
        assert_eq!(res1.cpu_pct_x100, 1200);
        assert_eq!(res1.active_sessions, 9);
        assert!(!res1.sample.draining);
        assert!(res1.supports_backbone);

        // 动态切入 draining 排空态后，下一次探活必须立即返回 draining = true
        metrics.draining.store(true, Ordering::Relaxed);
        let res2 = prober.probe_relay(&desc).await;
        assert!(res2.reachable());
        assert!(res2.sample.draining);

        endpoint.close(VarInt::from_u32(0), b"done");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// M2 端到端验证：纯无状态边缘中转（`ServerMode::Relay`，零 SQLite / 零 Auth 回源）
    /// 仅持 Ed25519 公钥本地验签准入 Host 与 Controller，并零拷贝双向转发单向流与数据报。
    #[tokio::test]
    async fn stateless_edge_relay_accepts_ed25519_tickets_and_relays_streams_and_datagrams() {
        let dir = std::env::temp_dir().join(format!(
            "airhand-edge-e2e-{}-{}",
            std::process::id(),
            rand::random::<u32>()
        ));
        let cert = tls::load_or_generate(
            &dir.join("cert.pem"),
            &dir.join("key.pem"),
            &["localhost".into(), "airhand".into()],
        )
        .unwrap();
        let fp = airhand_link::net::parse_fingerprint(&cert.fingerprint)
            .unwrap()
            .unwrap();

        let authority = ticket::TicketAuthority::generate().unwrap();
        let verifier = Arc::new(authority.verifier());

        // 注意：完全不设 AIRHAND_AUTH_URL，直接以纯无状态 Relay 模式启动！
        let edge_broker = broker::Broker::new_with_fabric(
            broker::Config {
                max_sessions_per_host: 8,
                db: None,
                max_conns_per_ip: 64,
                new_codes_per_ip: 30,
                connects_per_minute: 30,
                file_limit: None,
            },
            broker::FabricConfig {
                mode: broker::fabric::ServerMode::Relay,
                relay_id: 7,
                probe_metrics: broker::fabric::ProbeMetrics::new(7, false),
                ticket_authority: None,
                ticket_verifier: Some(verifier),
                backbone: None,
            },
        )
        .unwrap();

        let sock = airhand_link::udp::bind("127.0.0.1:0".parse().unwrap(), false).unwrap();
        let runtime = quinn::default_runtime().unwrap();
        let wrapped = ServerUdpSocket::new_with_metrics(
            runtime.wrap_udp_socket(sock).unwrap(),
            edge_broker.probe_metrics().clone(),
        );
        let endpoint = Endpoint::new_with_abstract_socket(
            EndpointConfig::default(),
            Some(server_config(cert.chain, cert.key).unwrap()),
            wrapped,
            runtime,
        )
        .unwrap();
        let addr = endpoint.local_addr().unwrap();

        let ep_srv = endpoint.clone();
        let b_srv = edge_broker.clone();
        let srv_task = tokio::spawn(async move {
            while let Some(inc) = ep_srv.accept().await {
                tokio::spawn(b_srv.clone().handle_incoming(inc));
            }
        });

        let desc = airhand_proto::relay_fabric::RelayDescriptor {
            id: 7,
            name: "edge-7".into(),
            region: "jp-tok".into(),
            addrs: vec![addr.to_string()],
            cert_fp: fp,
            bandwidth_cap_mbps: 1000,
            load_pct_x100: 0,
            draining: false,
            supports_tcp443: false,
            supports_backbone: false,
        };

        let session_id = 0x1122_3344_5566_7788u64;
        let (host_ticket, ctrl_ticket) = authority.issue_pair(
            session_id,
            1,
            airhand_proto::relay_fabric::RelayRoute::SingleHop { relay_id: 7 },
            0,
            60,
        );

        let host_pool = airhand_link::relay_pool::RelayPool::new();
        let ctrl_pool = airhand_link::relay_pool::RelayPool::new();
        let host_sess = host_pool
            .present_ticket(&desc, host_ticket, "host-pc", "linux")
            .await
            .unwrap();
        let ctrl_sess = ctrl_pool
            .present_ticket(&desc, ctrl_ticket, "ctrl-mac", "macos")
            .await
            .unwrap();
        assert_eq!(host_sess.session_id, session_id);
        assert_eq!(ctrl_sess.session_id, session_id);
        assert_eq!(edge_broker.edge_session_count(), 1);

        // 1. 验证数据报双向透传
        let mut dgram = airhand_proto::datagram::header(session_id, airhand_proto::datagram::AUDIO).to_vec();
        dgram.extend_from_slice(b"edge-audio-payload");
        host_sess.conn.send_datagram(bytes::Bytes::from(dgram.clone())).unwrap();
        let got_dgram = tokio::time::timeout(Duration::from_secs(2), ctrl_sess.conn.read_datagram())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(got_dgram.as_ref(), dgram.as_slice());

        // 2. 验证单向媒体流零拷贝透传
        let hdr = airhand_proto::SessionHeader {
            session_id,
            lane: airhand_proto::SessionLane::Video(0),
        };
        let mut send_uni = host_sess.conn.open_uni().await.unwrap();
        send_uni.write_all(&hdr.encode()).await.unwrap();
        send_uni.write_all(b"edge-video-frame").await.unwrap();
        send_uni.finish().unwrap();

        let mut recv_uni = tokio::time::timeout(Duration::from_secs(2), ctrl_sess.conn.accept_uni())
            .await
            .unwrap()
            .unwrap();
        let mut got_hdr = [0u8; airhand_proto::SessionHeader::LEN];
        recv_uni.read_exact(&mut got_hdr).await.unwrap();
        assert_eq!(airhand_proto::SessionHeader::decode(&got_hdr), Some(hdr));
        let payload = recv_uni.read_to_end(1024).await.unwrap();
        assert_eq!(payload, b"edge-video-frame");

        srv_task.abort();
        endpoint.close(VarInt::from_u32(0), b"done");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// M2/M3/M4 端到端验证：协调器接收 Host 与 Controller 的 `ProbeVector` 及 `RequestRelayMigrate`，
    /// 通过 `RouteSolver` 自动选出两跳骨干最优路径（Argo 模式），向两端下发带有效 Ed25519 票据的 `RelaySwitch`。
    #[tokio::test]
    async fn coordinator_solves_probe_vectors_and_dispatches_relay_switch_on_migrate() {
        use airhand_proto::relay_fabric::{
            BackboneEdge, MigrateReason, ProbeProto, ProbeSample, ProbeVector, RelayDescriptor,
            RelayRoute,
        };
        use airhand_proto::signal::{ClientMsg, ServerMsg};

        let dir = std::env::temp_dir().join(format!(
            "airhand-coord-e2e-{}-{}",
            std::process::id(),
            rand::random::<u32>()
        ));
        let cert = tls::load_or_generate(
            &dir.join("cert.pem"),
            &dir.join("key.pem"),
            &["localhost".into(), "airhand".into()],
        )
        .unwrap();

        let authority = Arc::new(ticket::TicketAuthority::generate().unwrap());
        let verifier = authority.verifier();
        let coord_broker = broker::Broker::new_for_test_with_fabric(
            broker::Config {
                max_sessions_per_host: 8,
                db: None,
                max_conns_per_ip: 64,
                new_codes_per_ip: 30,
                connects_per_minute: 30,
                file_limit: None,
            },
            broker::FabricConfig {
                mode: broker::fabric::ServerMode::Signal,
                relay_id: 1,
                probe_metrics: broker::fabric::ProbeMetrics::new(1, false),
                ticket_authority: Some(authority.clone()),
                ticket_verifier: None,
                backbone: None,
            },
        )
        .unwrap();

        // 注入 2 台具备骨干互联能力的边缘节点（节点 10 在上海、节点 20 在东京，骨干专线 25ms）
        let relays = vec![
            RelayDescriptor {
                id: 10,
                name: "shanghai".into(),
                region: "cn-sh".into(),
                addrs: vec!["203.0.113.10:4433".into()],
                cert_fp: [0x10u8; 32],
                bandwidth_cap_mbps: 1000,
                load_pct_x100: 1000,
                draining: false,
                supports_tcp443: true,
                supports_backbone: true,
            },
            RelayDescriptor {
                id: 20,
                name: "tokyo".into(),
                region: "jp-tok".into(),
                addrs: vec!["198.51.100.20:4433".into()],
                cert_fp: [0x20u8; 32],
                bandwidth_cap_mbps: 1000,
                load_pct_x100: 1000,
                draining: false,
                supports_tcp443: true,
                supports_backbone: true,
            },
        ];
        let backbone = vec![BackboneEdge {
            from_relay: 10,
            to_relay: 20,
            rtt_ms_x10: 250, // 25.0ms 骨干专线
            jitter_ms_x10: 10,
            loss_pct_x100: 0,
            load_pct_x100: 500,
        }];
        coord_broker.update_relay_directory(relays, backbone);

        let sock = airhand_link::udp::bind("127.0.0.1:0".parse().unwrap(), false).unwrap();
        let runtime = quinn::default_runtime().unwrap();
        let wrapped = ServerUdpSocket::new_with_metrics(
            runtime.wrap_udp_socket(sock).unwrap(),
            coord_broker.probe_metrics().clone(),
        );
        let endpoint = Endpoint::new_with_abstract_socket(
            EndpointConfig::default(),
            Some(server_config(cert.chain, cert.key).unwrap()),
            wrapped,
            runtime,
        )
        .unwrap();
        let addr = endpoint.local_addr().unwrap();

        let ep_srv = endpoint.clone();
        let b_srv = coord_broker.clone();
        let srv_task = tokio::spawn(async move {
            while let Some(inc) = ep_srv.accept().await {
                tokio::spawn(b_srv.clone().handle_incoming(inc));
            }
        });

        let cfg = airhand_link::LinkConfig::new(addr.to_string(), &cert.fingerprint, "node", "linux")
            .unwrap();
        let mut host_sig = airhand_link::net::connect_signal(
            &cfg,
            airhand_proto::Role::Host,
            Some(&ClientMsg::Register {
                reclaim: None,
                keep: false,
                rekey: false,
            }),
        )
        .await
        .unwrap();

        // Host 先收到 Registered（零破坏兼容旧客户端），再宣告 Fabric 能力拉取 RelayDirectory
        let mut hbuf = Vec::new();
        let first_h: ServerMsg = airhand_link::wire::read_msg(
            &mut host_sig.recv,
            airhand_proto::MAX_SIGNAL_MSG,
            &mut hbuf,
        )
        .await
        .unwrap()
        .unwrap();
        let ServerMsg::Registered { code: host_code, .. } = first_h else {
            panic!("expected Registered first, got {first_h:?}");
        };
        assert!(host_code != 0);

        airhand_link::wire::write_msg(
            &mut host_sig.send,
            &ClientMsg::ReportProbeVector {
                vector: ProbeVector::default(),
            },
        )
        .await
        .unwrap();
        let dir_h: ServerMsg = airhand_link::wire::read_msg(
            &mut host_sig.recv,
            airhand_proto::MAX_SIGNAL_MSG,
            &mut hbuf,
        )
        .await
        .unwrap()
        .unwrap();
        assert!(matches!(dir_h, ServerMsg::RelayDirectory { ref relays, .. } if relays.len() == 2));

        // Host 上报探测向量：到上海 10ms，到东京绕公网 180ms
        airhand_link::wire::write_msg(
            &mut host_sig.send,
            &ClientMsg::ReportProbeVector {
                vector: ProbeVector {
                    measured_at_unix_ms: 1000,
                    samples: vec![
                        ProbeSample {
                            relay_id: 10,
                            rtt_ms_x10: 100,
                            jitter_ms_x10: 5,
                            loss_pct_x100: 0,
                            proto: ProbeProto::UdpPlain,
                            ipv6: false,
                            load_pct_x100: 1000,
                            draining: false,
                        },
                        ProbeSample {
                            relay_id: 20,
                            rtt_ms_x10: 1800,
                            jitter_ms_x10: 100,
                            loss_pct_x100: 200,
                            proto: ProbeProto::UdpPlain,
                            ipv6: false,
                            load_pct_x100: 1000,
                            draining: false,
                        },
                    ],
                },
            },
        )
        .await
        .unwrap();

        let mut ctrl_sig =
            airhand_link::net::connect_signal(&cfg, airhand_proto::Role::Controller, None)
                .await
                .unwrap();
        let mut cbuf = Vec::new();
        // Controller 宣告 Fabric 能力并拉取 RelayDirectory
        airhand_link::wire::write_msg(
            &mut ctrl_sig.send,
            &ClientMsg::ReportProbeVector {
                vector: ProbeVector::default(),
            },
        )
        .await
        .unwrap();
        let first_c: ServerMsg = airhand_link::wire::read_msg(
            &mut ctrl_sig.recv,
            airhand_proto::MAX_SIGNAL_MSG,
            &mut cbuf,
        )
        .await
        .unwrap()
        .unwrap();
        assert!(matches!(first_c, ServerMsg::RelayDirectory { .. }));

        // Controller 上报探测向量：到东京 12ms，到上海绕公网 190ms
        airhand_link::wire::write_msg(
            &mut ctrl_sig.send,
            &ClientMsg::ReportProbeVector {
                vector: ProbeVector {
                    measured_at_unix_ms: 1000,
                    samples: vec![
                        ProbeSample {
                            relay_id: 10,
                            rtt_ms_x10: 1900,
                            jitter_ms_x10: 100,
                            loss_pct_x100: 200,
                            proto: ProbeProto::UdpPlain,
                            ipv6: false,
                            load_pct_x100: 1000,
                            draining: false,
                        },
                        ProbeSample {
                            relay_id: 20,
                            rtt_ms_x10: 120,
                            jitter_ms_x10: 5,
                            loss_pct_x100: 0,
                            proto: ProbeProto::UdpPlain,
                            ipv6: false,
                            load_pct_x100: 1000,
                            draining: false,
                        },
                    ],
                },
            },
        )
        .await
        .unwrap();

        // 稍等控制面落入探测向量，随后 Controller 发起 Connect
        tokio::time::sleep(Duration::from_millis(30)).await;
        airhand_link::wire::write_msg(
            &mut ctrl_sig.send,
            &ClientMsg::Connect {
                req_id: 1,
                code: host_code,
                resume: None,
                init: vec![1, 2, 3],
                relay_token: Some("test-account-token".to_string().into()),
                assist_lookup: None,
            },
        )
        .await
        .unwrap();

        // Controller 应收到 ConnectResult + RelaySwitch(BackboneTwoHop { 10, 20 })
        let grant_msg: ServerMsg = airhand_link::wire::read_msg(
            &mut ctrl_sig.recv,
            airhand_proto::MAX_SIGNAL_MSG,
            &mut cbuf,
        )
        .await
        .unwrap()
        .unwrap();
        let session_id = match grant_msg {
            ServerMsg::ConnectResult {
                grant: Some(g), ..
            } => g.session_id,
            other => panic!("expected ConnectResult grant, got {other:?}"),
        };

        let ctrl_switch: ServerMsg = tokio::time::timeout(
            Duration::from_secs(2),
            airhand_link::wire::read_msg(
                &mut ctrl_sig.recv,
                airhand_proto::MAX_SIGNAL_MSG,
                &mut cbuf,
            ),
        )
        .await
        .unwrap()
        .unwrap()
        .unwrap();
        let (c_epoch, c_ticket, c_route) = match ctrl_switch {
            ServerMsg::RelaySwitch {
                session_id: sid,
                relay_epoch,
                ticket,
                target,
                route,
            } => {
                assert_eq!(sid, session_id);
                assert_eq!(target.id, 20);
                (relay_epoch, ticket, route)
            }
            other => panic!("expected RelaySwitch for controller, got {other:?}"),
        };
        assert_eq!(
            c_route,
            RelayRoute::BackboneTwoHop {
                host_relay_id: 10,
                ctrl_relay_id: 20
            }
        );
        assert!(verifier.verify(&c_ticket, 20).is_ok());

        // Host 应收到 Incoming + 配套 RelaySwitch（指向节点 10，对端 20）
        let inc_msg: ServerMsg = airhand_link::wire::read_msg(
            &mut host_sig.recv,
            airhand_proto::MAX_SIGNAL_MSG,
            &mut hbuf,
        )
        .await
        .unwrap()
        .unwrap();
        assert!(matches!(inc_msg, ServerMsg::Incoming { .. }));
        let host_switch: ServerMsg = tokio::time::timeout(
            Duration::from_secs(2),
            airhand_link::wire::read_msg(
                &mut host_sig.recv,
                airhand_proto::MAX_SIGNAL_MSG,
                &mut hbuf,
            ),
        )
        .await
        .unwrap()
        .unwrap()
        .unwrap();
        match host_switch {
            ServerMsg::RelaySwitch {
                session_id: sid,
                relay_epoch,
                ticket,
                target,
                route,
            } => {
                assert_eq!(sid, session_id);
                assert_eq!(relay_epoch, c_epoch);
                assert_eq!(target.id, 10);
                assert_eq!(route, c_route);
                assert!(verifier.verify(&ticket, 10).is_ok());
            }
            other => panic!("expected RelaySwitch for host, got {other:?}"),
        }

        // Controller 主动发起 RequestRelayMigrate（模拟节点 20 排空）：协调器必须递增 epoch 切回单跳节点 10！
        airhand_link::wire::write_msg(
            &mut ctrl_sig.send,
            &ClientMsg::RequestRelayMigrate {
                session_id,
                current_epoch: c_epoch,
                current_relay_id: 20,
                reason: MigrateReason::Draining,
                vector: ProbeVector::default(),
            },
        )
        .await
        .unwrap();
        let migrated: ServerMsg = tokio::time::timeout(
            Duration::from_secs(2),
            airhand_link::wire::read_msg(
                &mut ctrl_sig.recv,
                airhand_proto::MAX_SIGNAL_MSG,
                &mut cbuf,
            ),
        )
        .await
        .unwrap()
        .unwrap()
        .unwrap();
        match migrated {
            ServerMsg::RelaySwitch {
                relay_epoch,
                target,
                route,
                ticket,
                ..
            } => {
                assert_eq!(relay_epoch, c_epoch + 1);
                assert_eq!(target.id, 10);
                assert_eq!(route, RelayRoute::SingleHop { relay_id: 10 });
                assert!(verifier.verify(&ticket, 10).is_ok());
            }
            other => panic!("expected migrated RelaySwitch, got {other:?}"),
        }

        srv_task.abort();
        endpoint.close(VarInt::from_u32(0), b"done");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 完整实时闭环端到端验证：
    /// 协调器（Hybrid, ID=1, 高负载）+ 无状态边缘节点（Relay, ID=20, 仅持 Ed25519 公钥）+
    /// 真实 Host/Controller `FabricClient` + `Router` + `Paths` + `Merge` + `write_lane`/`write_bulk_lane`：
    /// 1. `update_relay_directory` 动态下发多节点池 → 两端自动 16B→24B UDP 探活并上报 `ProbeVector`；
    /// 2. 建连后协调器自动求解最优边缘节点 #20 并下发 `RelaySwitch`；
    /// 3. 两端无感完成 300ms Make-Before-Break 切换（`active_relay_id == 20`）；
    /// 4. 切换提交后，加密控制帧与大块帧继续经由边缘节点 #20 零丢包、零断连到达对端！
    #[tokio::test]
    async fn live_fabric_clients_auto_probe_and_mbb_migrate_to_edge_relay() {
        use airhand_proto::relay_fabric::RelayDescriptor;
        use airhand_proto::signal::{ClientMsg, ServerMsg};
        use airhand_proto::{Role, SessionLane};
        use bytes::Bytes;
        use std::sync::atomic::Ordering;

        let dir = std::env::temp_dir().join(format!(
            "airhand-live-mbb-{}-{}",
            std::process::id(),
            rand::random::<u32>()
        ));
        let coord_cert = tls::load_or_generate(
            &dir.join("coord-cert.pem"),
            &dir.join("coord-key.pem"),
            &["localhost".into(), "airhand".into()],
        )
        .unwrap();
        let edge_cert = tls::load_or_generate(
            &dir.join("edge-cert.pem"),
            &dir.join("edge-key.pem"),
            &["localhost".into(), "airhand".into()],
        )
        .unwrap();
        let coord_fp = airhand_link::net::parse_fingerprint(&coord_cert.fingerprint)
            .unwrap()
            .unwrap();
        let edge_fp = airhand_link::net::parse_fingerprint(&edge_cert.fingerprint)
            .unwrap()
            .unwrap();

        let authority = Arc::new(ticket::TicketAuthority::generate().unwrap());
        let verifier = Arc::new(authority.verifier());

        // 1. 协调器（Hybrid, ID=1，负载高 88%，引导最优求解器选中空闲边缘 #20）
        let coord_metrics = broker::fabric::ProbeMetrics::new(1, false);
        coord_metrics.load_bps_pct_x100.store(8800, Ordering::Relaxed);
        let coord_broker = broker::Broker::new_for_test_with_fabric(
            broker::Config {
                max_sessions_per_host: 8,
                db: None,
                max_conns_per_ip: 64,
                new_codes_per_ip: 30,
                connects_per_minute: 30,
                file_limit: None,
            },
            broker::FabricConfig {
                mode: broker::fabric::ServerMode::Hybrid,
                relay_id: 1,
                probe_metrics: coord_metrics,
                ticket_authority: Some(authority.clone()),
                ticket_verifier: Some(verifier.clone()),
                backbone: None,
            },
        )
        .unwrap();

        // 2. 纯无状态边缘节点（Relay, ID=20，零 DB / 零 Auth，仅持 Ed25519 公钥）
        let edge_broker = broker::Broker::new_with_fabric(
            broker::Config {
                max_sessions_per_host: 8,
                db: None,
                max_conns_per_ip: 64,
                new_codes_per_ip: 30,
                connects_per_minute: 30,
                file_limit: None,
            },
            broker::FabricConfig {
                mode: broker::fabric::ServerMode::Relay,
                relay_id: 20,
                probe_metrics: broker::fabric::ProbeMetrics::new(20, false),
                ticket_authority: None,
                ticket_verifier: Some(verifier.clone()),
                backbone: None,
            },
        )
        .unwrap();

        let runtime = quinn::default_runtime().unwrap();
        let coord_sock = airhand_link::udp::bind("127.0.0.1:0".parse().unwrap(), false).unwrap();
        let coord_ep = Endpoint::new_with_abstract_socket(
            EndpointConfig::default(),
            Some(server_config(coord_cert.chain, coord_cert.key).unwrap()),
            ServerUdpSocket::new_with_metrics(
                runtime.wrap_udp_socket(coord_sock).unwrap(),
                coord_broker.probe_metrics().clone(),
            ),
            runtime.clone(),
        )
        .unwrap();
        let coord_addr = coord_ep.local_addr().unwrap();

        let edge_sock = airhand_link::udp::bind("127.0.0.1:0".parse().unwrap(), false).unwrap();
        let edge_ep = Endpoint::new_with_abstract_socket(
            EndpointConfig::default(),
            Some(server_config(edge_cert.chain, edge_cert.key).unwrap()),
            ServerUdpSocket::new_with_metrics(
                runtime.wrap_udp_socket(edge_sock).unwrap(),
                edge_broker.probe_metrics().clone(),
            ),
            runtime,
        )
        .unwrap();
        let edge_addr = edge_ep.local_addr().unwrap();

        let coord_task = {
            let ep = coord_ep.clone();
            let b = coord_broker.clone();
            tokio::spawn(async move {
                while let Some(inc) = ep.accept().await {
                    tokio::spawn(b.clone().handle_incoming(inc));
                }
            })
        };
        let edge_task = {
            let ep = edge_ep.clone();
            let b = edge_broker.clone();
            tokio::spawn(async move {
                while let Some(inc) = ep.accept().await {
                    tokio::spawn(b.clone().handle_incoming(inc));
                }
            })
        };

        // 注入两节点目录（模拟管理后台保存了新边缘服务器 #20）
        coord_broker.update_relay_directory(
            vec![
                RelayDescriptor {
                    id: 1,
                    name: "Main-Hybrid".into(),
                    region: "us-west".into(),
                    addrs: vec![coord_addr.to_string()],
                    cert_fp: coord_fp,
                    bandwidth_cap_mbps: 1000,
                    load_pct_x100: 8800,
                    draining: false,
                    supports_tcp443: true,
                    supports_backbone: false,
                },
                RelayDescriptor {
                    id: 20,
                    name: "Tokyo-Edge".into(),
                    region: "jp-tok".into(),
                    addrs: vec![edge_addr.to_string()],
                    cert_fp: edge_fp,
                    bandwidth_cap_mbps: 1000,
                    load_pct_x100: 500,
                    draining: false,
                    supports_tcp443: true,
                    supports_backbone: false,
                },
            ],
            vec![],
        );

        let cfg = airhand_link::LinkConfig::new(
            coord_addr.to_string(),
            &coord_cert.fingerprint,
            "live-node",
            "linux",
        )
        .unwrap();

        // 3. 启动真实 Host 信令 + FabricClient
        let mut host_sig = airhand_link::net::connect_signal(
            &cfg,
            Role::Host,
            Some(&ClientMsg::Register {
                reclaim: None,
                keep: false,
                rekey: false,
            }),
        )
        .await
        .unwrap();
        assert!(host_sig.relay_fabric);
        let mut hbuf = Vec::new();
        let ServerMsg::Registered { code: host_code, .. } = airhand_link::wire::read_msg(
            &mut host_sig.recv,
            airhand_proto::MAX_SIGNAL_MSG,
            &mut hbuf,
        )
        .await
        .unwrap()
        .unwrap()
        else {
            panic!("expected Registered");
        };
        let (host_router, _host_router_task) = airhand_link::lanes::Router::start(&host_sig.conn);
        let (host_tx, mut host_rx) = tokio::sync::mpsc::channel::<ClientMsg>(32);
        let (host_fabric, _host_fabric_task) = airhand_link::relay_pool::FabricClient::start(
            host_router.clone(),
            host_tx,
            "host".into(),
            "linux".into(),
            None,
            host_sig.relay_fabric,
        );
        let (inc_tx, mut inc_rx) = tokio::sync::mpsc::channel::<u64>(4);
        let mut host_send = host_sig.send;
        let mut host_recv = host_sig.recv;
        let host_fabric_r = host_fabric.clone();
        let host_sig_task = tokio::spawn(async move {
            let mut buf = Vec::new();
            loop {
                tokio::select! {
                    Some(out) = host_rx.recv() => {
                        if airhand_link::wire::write_msg(&mut host_send, &out).await.is_err() {
                            break;
                        }
                    }
                    msg = airhand_link::wire::read_msg::<_, ServerMsg>(&mut host_recv, airhand_proto::MAX_SIGNAL_MSG, &mut buf) => {
                        match msg {
                            Ok(Some(ServerMsg::RelayDirectory { generation, relays, .. })) => {
                                host_fabric_r.on_directory(generation, relays);
                            }
                            Ok(Some(ServerMsg::RelaySwitch { session_id, relay_epoch, ticket, target, route })) => {
                                host_fabric_r.on_relay_switch(session_id, relay_epoch, ticket, target, route);
                            }
                            Ok(Some(ServerMsg::Incoming { session_id, .. })) => {
                                let _ = inc_tx.send(session_id).await;
                            }
                            Ok(Some(_)) => {}
                            _ => break,
                        }
                    }
                }
            }
        });

        // 4. 启动真实 Controller 信令 + FabricClient
        let ctrl_sig = airhand_link::net::connect_signal(&cfg, Role::Controller, None)
            .await
            .unwrap();
        assert!(ctrl_sig.relay_fabric);
        let (ctrl_router, _ctrl_router_task) = airhand_link::lanes::Router::start(&ctrl_sig.conn);
        let (ctrl_tx, mut ctrl_rx) = tokio::sync::mpsc::channel::<ClientMsg>(32);
        let (ctrl_fabric, _ctrl_fabric_task) = airhand_link::relay_pool::FabricClient::start(
            ctrl_router.clone(),
            ctrl_tx.clone(),
            "ctrl".into(),
            "linux".into(),
            None,
            ctrl_sig.relay_fabric,
        );
        let (grant_tx, mut grant_rx) = tokio::sync::mpsc::channel::<u64>(4);
        let mut ctrl_send = ctrl_sig.send;
        let mut ctrl_recv = ctrl_sig.recv;
        let ctrl_fabric_r = ctrl_fabric.clone();
        let ctrl_sig_task = tokio::spawn(async move {
            let mut buf = Vec::new();
            loop {
                tokio::select! {
                    Some(out) = ctrl_rx.recv() => {
                        if airhand_link::wire::write_msg(&mut ctrl_send, &out).await.is_err() {
                            break;
                        }
                    }
                    msg = airhand_link::wire::read_msg::<_, ServerMsg>(&mut ctrl_recv, airhand_proto::MAX_SIGNAL_MSG, &mut buf) => {
                        match msg {
                            Ok(Some(ServerMsg::RelayDirectory { generation, relays, .. })) => {
                                ctrl_fabric_r.on_directory(generation, relays);
                            }
                            Ok(Some(ServerMsg::RelaySwitch { session_id, relay_epoch, ticket, target, route })) => {
                                ctrl_fabric_r.on_relay_switch(session_id, relay_epoch, ticket, target, route);
                            }
                            Ok(Some(ServerMsg::ConnectResult { grant: Some(g), .. })) => {
                                let _ = grant_tx.send(g.session_id).await;
                            }
                            Ok(Some(_)) => {}
                            _ => break,
                        }
                    }
                }
            }
        });

        // 等两端自动完成首轮 16B→24B UDP 探活并上报 ProbeVector
        tokio::time::sleep(Duration::from_millis(250)).await;

        // 5. Controller 发起连接，两端建立真实 Control+Bulk 流与 Paths/Merge
        ctrl_tx
            .send(ClientMsg::Connect {
                req_id: 1,
                code: host_code,
                resume: None,
                init: vec![1, 2, 3, 4],
                assist_lookup: None,
                relay_token: Some("test-account-token".to_string().into()),
            })
            .await
            .unwrap();
        let session_id = tokio::time::timeout(Duration::from_secs(3), grant_rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            tokio::time::timeout(Duration::from_secs(3), inc_rx.recv())
                .await
                .unwrap()
                .unwrap(),
            session_id
        );

        let (host_inbox, _host_reg) = host_router.register(session_id);
        let (ctrl_inbox, _ctrl_reg) = ctrl_router.register(session_id);

        let host_ctl_send = airhand_link::lanes::open_lane(&host_sig.conn, session_id, SessionLane::Control)
            .await
            .unwrap();
        let host_bulk_send = airhand_link::lanes::open_lane(&host_sig.conn, session_id, SessionLane::Bulk)
            .await
            .unwrap();
        let ctrl_ctl_send = airhand_link::lanes::open_lane(&ctrl_sig.conn, session_id, SessionLane::Control)
            .await
            .unwrap();
        let ctrl_bulk_send = airhand_link::lanes::open_lane(&ctrl_sig.conn, session_id, SessionLane::Bulk)
            .await
            .unwrap();

        let host_paths = airhand_link::paths::Paths::new(host_sig.conn.clone());
        let ctrl_paths = airhand_link::paths::Paths::new(ctrl_sig.conn.clone());
        let _host_guard = host_fabric.register_session(session_id, host_paths.clone());
        let _ctrl_guard = ctrl_fabric.register_session(session_id, ctrl_paths.clone());

        // 建立双向加密通道（Host -> Controller）验证热迁后控制与大块通道无缝续传
        let (ctl_sealer, ctl_opener) = airhand_link::secure::test_lane(true);
        let (bulk_sealer, bulk_opener) = airhand_link::secure::test_lane(true);
        let (h_ctl_tx, h_ctl_rx) = tokio::sync::mpsc::channel::<Bytes>(16);
        let (h_bulk_tx, h_bulk_rx) = tokio::sync::mpsc::channel::<Bytes>(16);
        let h_ctl_writer = tokio::spawn(airhand_link::transport::write_lane(
            host_ctl_send,
            h_ctl_rx,
            ctl_sealer,
            Some(host_paths.clone()),
        ));
        let h_bulk_writer = tokio::spawn(airhand_link::transport::write_bulk_lane(
            host_bulk_send,
            h_bulk_rx,
            bulk_sealer,
            host_paths.clone(),
        ));
        let mut ctrl_ctl_merge =
            airhand_link::merge::Merge::new(SessionLane::Control, ctl_opener, ctrl_inbox.control);
        let mut ctrl_bulk_merge =
            airhand_link::merge::Merge::new(SessionLane::Bulk, bulk_opener, ctrl_inbox.bulk);
        // 保活 Controller 端流，避免 coordinator 提前回收会话
        let _keep = (ctrl_ctl_send, ctrl_bulk_send, host_inbox);

        // 等待两端自动完成 Make-Before-Break 热迁移至无状态边缘节点 #20
        let migrated_ok = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if host_paths.active_relay_id() == 20 && ctrl_paths.active_relay_id() == 20 {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(30)).await;
            }
        })
        .await;
        assert!(
            migrated_ok.is_ok(),
            "both sides should auto-migrate to edge #20 (host={}, ctrl={})",
            host_paths.active_relay_id(),
            ctrl_paths.active_relay_id()
        );
        assert!(host_paths.relay_epoch() >= 1);
        assert!(ctrl_paths.relay_epoch() >= 1);
        assert_eq!(edge_broker.edge_session_count(), 1);

        // 6. 热迁移提交后继续发送控制帧与大块帧，必须经由边缘节点 #20 完整送达对端
        let ctl_frame = airhand_proto::framing::encode(&airhand_proto::session::HostMsg::Clipboard {
            text: "after-mbb-ctl".into(),
        });
        let bulk_frame = airhand_proto::framing::encode(&airhand_proto::session::HostMsg::Clipboard {
            text: "after-mbb-bulk".into(),
        });
        h_ctl_tx.send(Bytes::from(ctl_frame)).await.unwrap();
        h_bulk_tx.send(Bytes::from(bulk_frame)).await.unwrap();

        let got_ctl = tokio::time::timeout(Duration::from_secs(2), ctrl_ctl_merge.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let got_bulk = tokio::time::timeout(Duration::from_secs(2), ctrl_bulk_merge.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert!(!got_ctl.data.is_empty());
        assert!(!got_bulk.data.is_empty());

        drop((h_ctl_tx, h_bulk_tx));
        let _ = tokio::time::timeout(Duration::from_secs(2), h_ctl_writer).await;
        let _ = tokio::time::timeout(Duration::from_secs(2), h_bulk_writer).await;
        host_sig_task.abort();
        ctrl_sig_task.abort();
        coord_task.abort();
        edge_task.abort();
        coord_ep.close(VarInt::from_u32(0), b"done");
        edge_ep.close(VarInt::from_u32(0), b"done");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
