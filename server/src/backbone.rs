//! 边缘中转间持久 BBR QUIC 骨干网（M4：Argo 两跳智能路由数据面）。
//!
//! 当客户端跨运营商/跨境访问且 `Host ↔ R_a ══(Backbone)══ R_b ↔ Controller` 总代价显著优于任意单跳中转时：
//! 1. 每台启用骨干网的边缘节点按 `AIRHAND_BACKBONE_PEERS`（格式 `id@host:port#64位证书指纹,...`）
//!    与对端边缘节点维持常驻 BBR QUIC 隧道（ALPN = [`airhand_proto::BACKBONE_ALPN`]），严格校验证书指纹；
//! 2. 每 5 秒采集隧道实测 `rtt_ms_x10`、`jitter_ms_x10`、`loss_pct_x100` 生成 [`BackboneEdge`] 矩阵
//!    $W[R_a, R_b]$ 上报给控制面求解器；
//! 3. 会话单向流按 13 字节 [`BackboneStreamHeader`]（`session_id | relay_epoch | lane`）在节点间零拷贝转发，
//!    会话数据报按 4 字节 `relay_epoch` 前缀直接透传，全程零额外端到端加解密开销。

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use airhand_proto::BACKBONE_ALPN;
use airhand_proto::relay_fabric::{BACKBONE_DGRAM_PREFIX, BackboneEdge, BackboneStreamHeader};
use anyhow::{Context, Result, anyhow};
use bytes::{BufMut, Bytes, BytesMut};
use quinn::crypto::rustls::QuicClientConfig;
use quinn::{ClientConfig, Connection, Endpoint, RecvStream, TransportConfig, VarInt};
use rustls::DigitallySignedStruct;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::CryptoProvider;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use sha2::{Digest, Sha256};
use tokio::time::timeout;
use tracing::{debug, info, warn};

use crate::ticket::parse_hex_32;

/// 骨干隧道双向流首包握手魔数：`[b'A', b'B', relay_id_lo, relay_id_hi]`
const BACKBONE_HELLO_MAGIC: [u8; 2] = [b'A', b'B'];

/// 配置的对端骨干节点
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackbonePeer {
    pub relay_id: u16,
    pub addr: String,
    pub cert_fp: [u8; 32],
}

/// 解析环境变量 `AIRHAND_BACKBONE_PEERS`：`1@203.0.113.10:4433#<64hex>,2@198.51.100.20:4433#<64hex>`
pub fn parse_backbone_peers(raw: &str) -> Result<Vec<BackbonePeer>> {
    let mut out = Vec::new();
    for item in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        let (id_str, rest) = item
            .split_once('@')
            .with_context(|| format!("invalid backbone peer {item:?}, expected id@host:port#fp"))?;
        let (addr, fp_hex) = rest
            .split_once('#')
            .with_context(|| format!("invalid backbone peer {item:?}, missing #fingerprint"))?;
        let relay_id: u16 = id_str
            .trim()
            .parse()
            .with_context(|| format!("invalid backbone peer relay_id {id_str:?}"))?;
        let cert_fp = parse_hex_32(fp_hex)
            .with_context(|| format!("invalid backbone peer fingerprint for relay {relay_id}"))?;
        out.push(BackbonePeer {
            relay_id,
            addr: addr.trim().to_string(),
            cert_fp,
        });
    }
    Ok(out)
}

#[derive(Debug)]
struct PinnedBackboneVerifier {
    provider: Arc<CryptoProvider>,
    expected_fp: [u8; 32],
}

impl ServerCertVerifier for PinnedBackboneVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> std::result::Result<ServerCertVerified, rustls::Error> {
        let got: [u8; 32] = Sha256::digest(end_entity.as_ref()).into();
        if got == self.expected_fp {
            Ok(ServerCertVerified::assertion())
        } else {
            Err(rustls::Error::General(
                "backbone peer certificate fingerprint mismatch".into(),
            ))
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

fn backbone_transport() -> TransportConfig {
    let mut t = TransportConfig::default();
    t.max_concurrent_bidi_streams(VarInt::from_u32(4));
    t.max_concurrent_uni_streams(VarInt::from_u32(2048));
    t.max_idle_timeout(Some(Duration::from_secs(30).try_into().unwrap()));
    t.keep_alive_interval(Some(Duration::from_secs(3)));
    t.initial_mtu(1200);
    t.min_mtu(1200);
    t.mtu_discovery_config(None);
    t.stream_receive_window(VarInt::from_u32(8 * 1024 * 1024));
    t.receive_window(VarInt::from_u32(32 * 1024 * 1024));
    t.send_window(32 * 1024 * 1024);
    t.datagram_receive_buffer_size(Some(512 * 1024));
    t.datagram_send_buffer_size(512 * 1024);
    t.congestion_controller_factory(Arc::new(quinn::congestion::BbrConfig::default()));
    t
}

fn backbone_client_config(expected_fp: [u8; 32]) -> Result<ClientConfig> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut tls = rustls::ClientConfig::builder_with_provider(provider.clone())
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(PinnedBackboneVerifier {
            provider,
            expected_fp,
        }))
        .with_no_client_auth();
    tls.alpn_protocols = vec![BACKBONE_ALPN.to_vec()];
    let mut cfg = ClientConfig::new(Arc::new(QuicClientConfig::try_from(tls)?));
    cfg.transport_config(Arc::new(backbone_transport()));
    Ok(cfg)
}

#[derive(Default)]
struct MeshState {
    peers: HashMap<u16, BackbonePeer>,
    conns: HashMap<u16, Connection>,
    edges: HashMap<u16, BackboneEdge>,
    last_rtt_us: HashMap<u16, u64>,
}

/// 边缘中转间常驻骨干网格管理器
pub struct BackboneMesh {
    local_relay_id: u16,
    state: Mutex<MeshState>,
    outbound: Mutex<Option<Endpoint>>,
}

impl std::fmt::Debug for BackboneMesh {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let st = self.state.lock().unwrap();
        f.debug_struct("BackboneMesh")
            .field("local_relay_id", &self.local_relay_id)
            .field("peers", &st.peers.len())
            .field("active_conns", &st.conns.len())
            .finish()
    }
}

impl BackboneMesh {
    pub fn new(local_relay_id: u16, peers: Vec<BackbonePeer>) -> Arc<Self> {
        let mut st = MeshState::default();
        for p in peers {
            if p.relay_id != 0 && p.relay_id != local_relay_id {
                st.peers.insert(p.relay_id, p);
            }
        }
        Arc::new(Self {
            local_relay_id,
            state: Mutex::new(st),
            outbound: Mutex::new(None),
        })
    }

    #[allow(dead_code)]
    pub fn local_relay_id(&self) -> u16 {
        self.local_relay_id
    }

    #[allow(dead_code)]
    pub fn has_peers(&self) -> bool {
        let st = self.state.lock().unwrap();
        !st.peers.is_empty() || !st.conns.is_empty()
    }

    #[allow(dead_code)]
    pub fn upsert_peer(&self, peer: BackbonePeer) {
        if peer.relay_id == 0 || peer.relay_id == self.local_relay_id {
            return;
        }
        self.state.lock().unwrap().peers.insert(peer.relay_id, peer);
    }

    /// 登记对端主动连入的骨干隧道连接
    pub fn register_connection(&self, peer_relay_id: u16, conn: Connection) {
        if peer_relay_id == 0 || peer_relay_id == self.local_relay_id {
            return;
        }
        let mut st = self.state.lock().unwrap();
        st.conns.insert(peer_relay_id, conn.clone());
        Self::refresh_edge_locked(&mut st, self.local_relay_id, peer_relay_id, &conn);
    }

    /// 获取已就绪的对端骨干连接（如果配置了 peer 但尚未建连则按需拨号）
    pub async fn get_or_connect(&self, peer_relay_id: u16) -> Result<Connection> {
        if let Some(conn) = self.live_conn(peer_relay_id) {
            return Ok(conn);
        }
        let peer = self
            .state
            .lock()
            .unwrap()
            .peers
            .get(&peer_relay_id)
            .cloned()
            .ok_or_else(|| anyhow!("unknown backbone peer relay {peer_relay_id}"))?;
        self.dial_peer(&peer).await
    }

    /// 仅取当前内存中已建立的活跃骨干连接（无锁阻塞、不触发拨号，用于数据报快路径）
    pub fn live_conn(&self, peer_relay_id: u16) -> Option<Connection> {
        let mut st = self.state.lock().unwrap();
        if let Some(conn) = st.conns.get(&peer_relay_id) {
            if conn.close_reason().is_none() {
                return Some(conn.clone());
            }
            st.conns.remove(&peer_relay_id);
            st.edges.remove(&peer_relay_id);
        }
        None
    }

    fn ensure_outbound_endpoint(&self) -> Result<Endpoint> {
        let mut guard = self.outbound.lock().unwrap();
        if let Some(ep) = guard.as_ref() {
            return Ok(ep.clone());
        }
        let sock = airhand_link::udp::bind("0.0.0.0:0".parse().unwrap(), false)
            .context("failed to bind backbone outbound UDP socket")?;
        let ep = Endpoint::new(
            quinn::EndpointConfig::default(),
            None,
            sock,
            Arc::new(quinn::TokioRuntime),
        )?;
        *guard = Some(ep.clone());
        Ok(ep)
    }

    async fn dial_peer(&self, peer: &BackbonePeer) -> Result<Connection> {
        let addr: SocketAddr = tokio::net::lookup_host(&peer.addr)
            .await
            .with_context(|| format!("can't resolve backbone peer {}", peer.addr))?
            .next()
            .ok_or_else(|| anyhow!("no address resolved for backbone peer {}", peer.addr))?;
        let ep = self.ensure_outbound_endpoint()?;
        let cfg = backbone_client_config(peer.cert_fp)?;
        let conn = timeout(
            Duration::from_secs(5),
            ep.connect_with(cfg, addr, "airhand")?,
        )
        .await
        .map_err(|_| anyhow!("backbone connect to {} timed out", peer.addr))??;

        // 发送 4 字节骨干身份问候，让对端也能对称登记本节点 relay_id
        let (mut send, mut recv) = conn.open_bi().await?;
        let id_bytes = self.local_relay_id.to_le_bytes();
        send.write_all(&[
            BACKBONE_HELLO_MAGIC[0],
            BACKBONE_HELLO_MAGIC[1],
            id_bytes[0],
            id_bytes[1],
        ])
        .await?;
        let _ = send.finish();
        let mut ack = [0u8; 4];
        let _ = timeout(Duration::from_secs(2), recv.read_exact(&mut ack)).await;

        self.register_connection(peer.relay_id, conn.clone());
        info!(
            local = self.local_relay_id,
            peer = peer.relay_id,
            addr = %addr,
            "backbone QUIC tunnel established"
        );
        Ok(conn)
    }

    fn refresh_edge_locked(
        st: &mut MeshState,
        local_id: u16,
        peer_id: u16,
        conn: &Connection,
    ) {
        let rtt_us = conn.rtt().as_micros() as u64;
        let prev_us = st.last_rtt_us.insert(peer_id, rtt_us).unwrap_or(rtt_us);
        let jitter_us = rtt_us.abs_diff(prev_us);
        let stats = conn.stats();
        let sent = stats.path.sent_packets.max(1);
        let lost = stats.path.lost_packets.min(sent);
        let loss_pct_x100 = ((lost * 10_000) / sent).min(10_000) as u16;
        let edge = BackboneEdge {
            from_relay: local_id,
            to_relay: peer_id,
            rtt_ms_x10: ((rtt_us + 50) / 100).clamp(1, u16::MAX as u64) as u16,
            jitter_ms_x10: ((jitter_us + 50) / 100).min(u16::MAX as u64) as u16,
            loss_pct_x100,
            load_pct_x100: 0,
        };
        st.edges.insert(peer_id, edge);
    }

    /// 导出当前所有活跃骨干互测边（供上报给控制面及本地 `RouteSolver`）
    pub fn edges(&self) -> Vec<BackboneEdge> {
        let mut st = self.state.lock().unwrap();
        let live: Vec<(u16, Connection)> = st
            .conns
            .iter()
            .filter(|(_, c)| c.close_reason().is_none())
            .map(|(&id, c)| (id, c.clone()))
            .collect();
        for (peer_id, conn) in live {
            Self::refresh_edge_locked(&mut st, self.local_relay_id, peer_id, &conn);
        }
        st.edges.values().cloned().collect()
    }

    /// 后台维护任务：每 5 秒重连断线的对端骨干节点并刷新实测矩阵 $W[R_a, R_b]$
    pub async fn maintain_loop(self: Arc<Self>) {
        let mut tick = tokio::time::interval(Duration::from_secs(5));
        loop {
            tick.tick().await;
            let peers: Vec<BackbonePeer> =
                self.state.lock().unwrap().peers.values().cloned().collect();
            for peer in peers {
                if let Some(conn) = self.live_conn(peer.relay_id) {
                    let mut st = self.state.lock().unwrap();
                    Self::refresh_edge_locked(&mut st, self.local_relay_id, peer.relay_id, &conn);
                } else if let Err(e) = self.dial_peer(&peer).await {
                    debug!(peer = peer.relay_id, addr = %peer.addr, "backbone dial failed: {e:#}");
                }
            }
        }
    }

    /// 将本地边缘节点收到的单向流经骨干隧道零拷贝转发给对端边缘节点
    pub async fn forward_stream(
        &self,
        peer_relay_id: u16,
        header: BackboneStreamHeader,
        mut recv: RecvStream,
    ) -> Result<()> {
        let conn = self.get_or_connect(peer_relay_id).await?;
        let mut send = conn.open_uni().await?;
        send.write_all(&header.encode()).await?;
        let mut chunks = [const { Bytes::new() }; 16];
        loop {
            match recv.read_chunks(&mut chunks).await {
                Ok(Some(n)) => {
                    if send.write_all_chunks(&mut chunks[..n]).await.is_err() {
                        let _ = recv.stop(VarInt::from_u32(0));
                        break;
                    }
                }
                Ok(None) => {
                    let _ = send.finish();
                    break;
                }
                Err(quinn::ReadError::Reset(code)) => {
                    let _ = send.reset(code);
                    break;
                }
                Err(_) => {
                    let _ = send.reset(VarInt::from_u32(0));
                    break;
                }
            }
        }
        Ok(())
    }

    /// 将本地边缘节点收到的原始会话数据报封装 4B `relay_epoch` 头后经骨干隧道转发给对端边缘节点
    pub fn forward_datagram(
        &self,
        peer_relay_id: u16,
        relay_epoch: u32,
        raw_session_dgram: &[u8],
    ) -> bool {
        let Some(conn) = self.live_conn(peer_relay_id) else {
            return false;
        };
        let mut buf = BytesMut::with_capacity(BACKBONE_DGRAM_PREFIX + raw_session_dgram.len());
        buf.put_u32_le(relay_epoch);
        buf.put_slice(raw_session_dgram);
        conn.send_datagram(buf.freeze()).is_ok()
    }

    /// 处理一条进入本节点的骨干隧道连接（`ALPN == BACKBONE_ALPN`）
    pub async fn serve_inbound<FS, FD>(
        self: Arc<Self>,
        conn: Connection,
        on_stream: FS,
        on_datagram: FD,
    ) where
        FS: Fn(BackboneStreamHeader, RecvStream) + Send + Sync + 'static,
        FD: Fn(u32, Bytes) + Send + Sync + 'static,
    {
        // 读取首条双向流上的 4B 问候以识别对端 relay_id
        if let Ok(Ok((mut send, mut recv))) = timeout(Duration::from_secs(5), conn.accept_bi()).await
        {
            let mut hello = [0u8; 4];
            if timeout(Duration::from_secs(2), recv.read_exact(&mut hello))
                .await
                .is_ok_and(|r| r.is_ok())
                && hello[0..2] == BACKBONE_HELLO_MAGIC
            {
                let peer_id = u16::from_le_bytes([hello[2], hello[3]]);
                let id_bytes = self.local_relay_id.to_le_bytes();
                let _ = send
                    .write_all(&[
                        BACKBONE_HELLO_MAGIC[0],
                        BACKBONE_HELLO_MAGIC[1],
                        id_bytes[0],
                        id_bytes[1],
                    ])
                    .await;
                let _ = send.finish();
                self.register_connection(peer_id, conn.clone());
                info!(
                    local = self.local_relay_id,
                    peer = peer_id,
                    "accepted inbound backbone QUIC tunnel"
                );
            } else {
                warn!("invalid backbone hello packet");
                conn.close(VarInt::from_u32(1), b"invalid backbone hello");
                return;
            }
        }

        let on_stream = Arc::new(on_stream);
        let on_datagram = Arc::new(on_datagram);

        let dgram_conn = conn.clone();
        let dgram_task = tokio::spawn(async move {
            while let Ok(pkt) = dgram_conn.read_datagram().await {
                if pkt.len() <= BACKBONE_DGRAM_PREFIX {
                    continue;
                }
                let epoch = u32::from_le_bytes(pkt[0..4].try_into().unwrap());
                on_datagram(epoch, pkt.slice(BACKBONE_DGRAM_PREFIX..));
            }
        });

        while let Ok(mut recv) = conn.accept_uni().await {
            let cb = on_stream.clone();
            tokio::spawn(async move {
                let mut hdr_buf = [0u8; BackboneStreamHeader::LEN];
                if recv.read_exact(&mut hdr_buf).await.is_ok() {
                    let hdr = BackboneStreamHeader::decode(&hdr_buf);
                    cb(hdr, recv);
                }
            });
        }
        dgram_task.abort();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use quinn::crypto::rustls::QuicServerConfig;
    use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
    use tokio::sync::mpsc;

    fn make_backbone_server() -> (Endpoint, [u8; 32], SocketAddr) {
        let cert = rcgen::generate_simple_self_signed(vec!["airhand".into()]).unwrap();
        let der = CertificateDer::from(cert.cert.der().to_vec());
        let fp: [u8; 32] = Sha256::digest(der.as_ref()).into();
        let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(cert.signing_key.serialize_der()));
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let mut tls = rustls::ServerConfig::builder_with_provider(provider)
            .with_protocol_versions(&[&rustls::version::TLS13])
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![der], key)
            .unwrap();
        tls.alpn_protocols = vec![BACKBONE_ALPN.to_vec()];
        let mut cfg =
            quinn::ServerConfig::with_crypto(Arc::new(QuicServerConfig::try_from(tls).unwrap()));
        cfg.transport_config(Arc::new(backbone_transport()));
        let ep = Endpoint::server(cfg, "127.0.0.1:0".parse().unwrap()).unwrap();
        let addr = ep.local_addr().unwrap();
        (ep, fp, addr)
    }

    #[test]
    fn parse_peers_format() {
        let fp = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        let raw = format!("2@203.0.113.2:4433#{fp}, 3@[2001:db8::3]:4433#{fp}");
        let peers = parse_backbone_peers(&raw).unwrap();
        assert_eq!(peers.len(), 2);
        assert_eq!(peers[0].relay_id, 2);
        assert_eq!(peers[0].addr, "203.0.113.2:4433");
        assert_eq!(peers[1].relay_id, 3);
        assert_eq!(peers[1].addr, "[2001:db8::3]:4433");
    }

    #[tokio::test]
    async fn two_node_backbone_forwards_streams_datagrams_and_reports_edges() {
        let (ep_b, fp_b, addr_b) = make_backbone_server();
        let mesh_b = BackboneMesh::new(2, vec![]);
        let (stream_tx, mut stream_rx) = mpsc::unbounded_channel::<(BackboneStreamHeader, Vec<u8>)>();
        let (dgram_tx, mut dgram_rx) = mpsc::unbounded_channel::<(u32, Bytes)>();

        let mesh_b_srv = mesh_b.clone();
        let srv_task = tokio::spawn(async move {
            let inc = ep_b.accept().await.unwrap();
            let conn = inc.await.unwrap();
            mesh_b_srv
                .serve_inbound(
                    conn,
                    move |hdr, mut recv| {
                        let tx = stream_tx.clone();
                        tokio::spawn(async move {
                            let data = recv.read_to_end(1024).await.unwrap();
                            let _ = tx.send((hdr, data));
                        });
                    },
                    move |epoch, payload| {
                        let _ = dgram_tx.send((epoch, payload));
                    },
                )
                .await;
        });

        let mesh_a = BackboneMesh::new(
            1,
            vec![BackbonePeer {
                relay_id: 2,
                addr: addr_b.to_string(),
                cert_fp: fp_b,
            }],
        );
        // 拨号建立 A -> B 骨干隧道
        let conn = mesh_a.get_or_connect(2).await.unwrap();
        assert!(conn.close_reason().is_none());

        // 1. 骨干数据报转发
        assert!(mesh_a.forward_datagram(2, 5, b"hello-backbone-dgram"));
        let (got_epoch, got_dgram) = timeout(Duration::from_secs(2), dgram_rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(got_epoch, 5);
        assert_eq!(got_dgram.as_ref(), b"hello-backbone-dgram");

        // 2. 骨干单向流零拷贝转发（通过本地回环 QUIC 流模拟客户端入流）
        let (ep_local, fp_local, addr_local) = make_backbone_server();
        let local_client = Endpoint::client("127.0.0.1:0".parse().unwrap()).unwrap();
        let (c_conn, s_conn) = tokio::join!(
            async {
                local_client
                    .connect_with(backbone_client_config(fp_local).unwrap(), addr_local, "airhand")
                    .unwrap()
                    .await
                    .unwrap()
            },
            async { ep_local.accept().await.unwrap().await.unwrap() }
        );
        let mut c_uni = c_conn.open_uni().await.unwrap();
        c_uni.write_all(b"frame-payload-bytes").await.unwrap();
        c_uni.finish().unwrap();
        let s_recv = s_conn.accept_uni().await.unwrap();

        let hdr = BackboneStreamHeader {
            session_id: 7777,
            relay_epoch: 5,
            lane: 2,
        };
        mesh_a.forward_stream(2, hdr, s_recv).await.unwrap();

        let (got_hdr, got_data) = timeout(Duration::from_secs(2), stream_rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(got_hdr, hdr);
        assert_eq!(got_data, b"frame-payload-bytes");

        // 3. 互测骨干边已就绪
        let edges = mesh_a.edges();
        assert_eq!(edges.len(), 1);
        assert_eq!(edges[0].from_relay, 1);
        assert_eq!(edges[0].to_relay, 2);
        assert!(edges[0].rtt_ms_x10 >= 1);

        srv_task.abort();
    }
}
