//! 边缘中转持久连接池（M2/M3）与多协调器主备故障转移（M4）。
//!
//! * [`RelayPool`]：按 `relay_id` 复用持久化 QUIC 连接（支持多会话复用与热迁移预热），
//!   每条连接严格固定节点证书指纹（`RelayDescriptor::cert_fp`），并封装
//!   [`RelayPool::present_ticket`] 一键完成无状态 Ed25519 票据出示与 `TicketAccepted` 确认；
//! * [`CoordinatorPool`]：多协调器（`signal` 节点）Happy Eyeballs 并发竞速与自动故障转移，
//!   当主协调器宕机时无缝切到备协调器，**完全不影响正在边缘中转上流转的活跃音视频会话**。

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use airhand_proto::framing;
use airhand_proto::relay_fabric::{RelayDescriptor, RelayTicket};
use airhand_proto::signal::{ClientHello, ClientMsg, ServerHello, ServerMsg};
use airhand_proto::{ALPN, MAX_SIGNAL_MSG, RELAY_EDGE_ALPN, SIGNAL_VERSION};
use quinn::{Connection, Endpoint};
use tokio::task::JoinSet;
use tracing::{debug, info, warn};

use crate::direct::Punch;
use crate::net::{self, LinkConfig, Signal};
use crate::problem::Problem;
use crate::udp::PhysicalRoutes;
use crate::wire::{read_frame, read_msg};

/// 边缘连接池中单节点的持久化连接句柄
#[derive(Clone)]
pub struct PooledEdge {
    pub relay_id: u16,
    pub cert_fp: [u8; 32],
    pub endpoint: Endpoint,
    pub punch: Punch,
    pub conn: Connection,
    last_used: Instant,
}

impl PooledEdge {
    pub fn is_alive(&self) -> bool {
        self.conn.close_reason().is_none()
    }
}

/// 票据校验通过后的边缘中转会话连接（可直接送入 `Paths::begin_relay_migration`）
pub struct EdgeSession {
    pub relay_id: u16,
    pub session_id: u64,
    pub relay_epoch: u32,
    pub conn: Connection,
    pub endpoint: Endpoint,
    pub punch: Punch,
    /// 保持边缘中转信令双向流存活，防止服务端提前判定客户端离线并销毁边缘会话
    _signal_send: quinn::SendStream,
}

/// 边缘中转 QUIC 持久连接池（按 `relay_id` 多路复用，支持热迁移预热与空闲回收）
#[derive(Clone, Default)]
pub struct RelayPool {
    inner: Arc<Mutex<HashMap<u16, PooledEdge>>>,
    routes: Option<PhysicalRoutes>,
}

impl RelayPool {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_physical_routes(mut self, routes: Option<PhysicalRoutes>) -> Self {
        self.routes = routes;
        self
    }

    /// 复用已有活跃边缘连接，或按节点证书指纹建立新的 QUIC 连接
    pub async fn get_or_connect(
        &self,
        desc: &RelayDescriptor,
    ) -> std::result::Result<PooledEdge, Problem> {
        {
            let mut map = self.inner.lock().unwrap();
            if let Some(entry) = map.get_mut(&desc.id) {
                if entry.is_alive() && entry.cert_fp == desc.cert_fp {
                    entry.last_used = Instant::now();
                    return Ok(entry.clone());
                }
                map.remove(&desc.id);
            }
        }

        let alpns = vec![RELAY_EDGE_ALPN.to_vec(), ALPN.to_vec()];
        let (endpoint, punch, conn) =
            net::connect_pinned_edge(&desc.addrs, desc.cert_fp, alpns, self.routes).await?;

        let pooled = PooledEdge {
            relay_id: desc.id,
            cert_fp: desc.cert_fp,
            endpoint,
            punch,
            conn,
            last_used: Instant::now(),
        };
        self.inner.lock().unwrap().insert(desc.id, pooled.clone());
        info!(relay_id = desc.id, region = %desc.region, "connected to edge relay");
        Ok(pooled)
    }

    /// 向目标边缘中转出示 Ed25519 签名票据，等待 `ServerMsg::TicketAccepted` 后返回就绪会话连接。
    /// 若池中复用连接已半开/失效，自动重建一次连接重试。
    pub async fn present_ticket(
        &self,
        desc: &RelayDescriptor,
        ticket: RelayTicket,
        name: &str,
        os: &str,
    ) -> std::result::Result<EdgeSession, Problem> {
        let mut last_err: Option<Problem> = None;
        for attempt in 0..2 {
            let edge = self.get_or_connect(desc).await?;
            match send_ticket_handshake(&edge.conn, &ticket, name, os).await {
                Ok((session_id, relay_epoch, signal_send)) => {
                    return Ok(EdgeSession {
                        relay_id: desc.id,
                        session_id,
                        relay_epoch,
                        conn: edge.conn,
                        endpoint: edge.endpoint,
                        punch: edge.punch,
                        _signal_send: signal_send,
                    });
                }
                Err(e) => {
                    debug!(
                        relay_id = desc.id,
                        attempt,
                        "edge ticket presentation failed: {e:?}"
                    );
                    self.remove(desc.id);
                    last_err = Some(e);
                    if attempt == 0 && !matches!(last_err, Some(Problem::CertMismatch)) {
                        continue;
                    }
                    break;
                }
            }
        }
        Err(last_err.unwrap_or_else(|| Problem::ServerUnreachable {
            detail: "failed to present relay ticket".into(),
        }))
    }

    /// 主动移除指定边缘节点连接（例如收到 draining / 节点故障时）
    pub fn remove(&self, relay_id: u16) -> Option<PooledEdge> {
        self.inner.lock().unwrap().remove(&relay_id)
    }

    /// 清理超过 `max_idle` 未使用或已断开的边缘连接
    pub fn evict_idle(&self, max_idle: Duration) -> usize {
        let now = Instant::now();
        let mut map = self.inner.lock().unwrap();
        let before = map.len();
        map.retain(|_, e| e.is_alive() && now.saturating_duration_since(e.last_used) < max_idle);
        before - map.len()
    }

    /// 当前池中活跃边缘连接数
    pub fn len(&self) -> usize {
        self.inner
            .lock()
            .unwrap()
            .values()
            .filter(|e| e.is_alive())
            .count()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

async fn send_ticket_handshake(
    conn: &Connection,
    ticket: &RelayTicket,
    name: &str,
    os: &str,
) -> std::result::Result<(u64, u32, quinn::SendStream), Problem> {
    let (mut send, mut recv) = conn.open_bi().await.map_err(|e| Problem::ServerUnreachable {
        detail: format!("can't open ticket stream on edge relay: {e}"),
    })?;
    let hello = ClientHello::new(ticket.payload.role, name.to_string(), os.to_string());
    let mut out = framing::encode(&hello);
    framing::append_msg(
        &mut out,
        &ClientMsg::PresentRelayTicket {
            ticket: ticket.clone(),
        },
    );
    send.write_all(&out)
        .await
        .map_err(|e| Problem::ServerUnreachable {
            detail: format!("failed writing ticket handshake: {e}"),
        })?;

    let mut buf = Vec::new();
    let got_hello = tokio::time::timeout(
        Duration::from_secs(5),
        read_frame(&mut recv, MAX_SIGNAL_MSG, &mut buf),
    )
    .await
    .map_err(|_| Problem::ServerUnreachable {
        detail: "edge relay hello timed out".into(),
    })?
    .map_err(|e| Problem::ServerUnreachable {
        detail: format!("edge relay hello failed: {e}"),
    })?;
    if !got_hello {
        return Err(Problem::ServerUnreachable {
            detail: "edge relay closed stream before ServerHello".into(),
        });
    }
    let sh: ServerHello = framing::decode_known(&buf).map_err(|e| Problem::ServerUnreachable {
        detail: format!("invalid ServerHello from edge relay: {e}"),
    })?;
    if sh.version != SIGNAL_VERSION {
        return Err(Problem::Incompatible {
            server: sh.version,
            client: SIGNAL_VERSION,
        });
    }

    let msg: Option<ServerMsg> = tokio::time::timeout(
        Duration::from_secs(5),
        read_msg(&mut recv, MAX_SIGNAL_MSG, &mut buf),
    )
    .await
    .map_err(|_| Problem::ServerUnreachable {
        detail: "edge relay TicketAccepted timed out".into(),
    })?
    .map_err(|e| Problem::ServerUnreachable {
        detail: format!("edge relay ticket response failed: {e}"),
    })?;

    match msg {
        Some(ServerMsg::TicketAccepted {
            session_id,
            relay_epoch,
            ..
        }) => Ok((session_id, relay_epoch, send)),
        other => Err(Problem::ServerUnreachable {
            detail: format!("unexpected edge relay ticket response: {other:?}"),
        }),
    }
}

/// 多协调器（`signal` 节点）Active-Active Happy Eyeballs 连接池（M4）。
///
/// 协调器只负责信令、控制码目录与路由决策，不承载媒体数据面；
/// 任意单协调器故障时，客户端按 300ms 阶梯并发切换到健康协调器，正在边缘中转上运行的会话零中断。
#[derive(Clone)]
pub struct CoordinatorPool {
    coordinators: Arc<Vec<LinkConfig>>,
    preferred: Arc<AtomicUsize>,
    stagger: Duration,
}

impl CoordinatorPool {
    pub fn new(coordinators: Vec<LinkConfig>) -> Self {
        Self {
            coordinators: Arc::new(coordinators),
            preferred: Arc::new(AtomicUsize::new(0)),
            stagger: Duration::from_millis(300),
        }
    }

    pub fn with_stagger(mut self, stagger: Duration) -> Self {
        self.stagger = stagger;
        self
    }

    pub fn len(&self) -> usize {
        self.coordinators.len()
    }

    pub fn is_empty(&self) -> bool {
        self.coordinators.is_empty()
    }

    pub fn preferred_index(&self) -> usize {
        self.preferred.load(Ordering::Relaxed)
    }

    /// 按上次健康节点优先、其余节点 300ms 阶梯并发的 Happy Eyeballs 策略连入任一健康协调器。
    /// 返回 `(胜出的协调器下标, Signal)`。
    pub async fn connect_any(
        &self,
        role: airhand_proto::Role,
        first: Option<ClientMsg>,
    ) -> std::result::Result<(usize, Signal), Problem> {
        let n = self.coordinators.len();
        if n == 0 {
            return Err(Problem::ServerUnreachable {
                detail: "coordinator pool is empty".into(),
            });
        }
        let start = self.preferred.load(Ordering::Relaxed) % n;
        let order: Vec<usize> = (0..n).map(|offset| (start + offset) % n).collect();
        let mut next = order.into_iter().peekable();
        let mut tasks: JoinSet<(usize, std::result::Result<Signal, Problem>)> = JoinSet::new();

        let spawn_coord = |tasks: &mut JoinSet<(usize, std::result::Result<Signal, Problem>)>,
                           idx: usize,
                           cfg: LinkConfig,
                           first: Option<ClientMsg>| {
            tasks.spawn(async move {
                let res = net::connect_signal(&cfg, role, first.as_ref()).await;
                (idx, res)
            });
        };

        if let Some(first_idx) = next.next() {
            spawn_coord(
                &mut tasks,
                first_idx,
                self.coordinators[first_idx].clone(),
                first.clone(),
            );
        }

        let mut last_err: Option<Problem>;
        loop {
            let stagger = tokio::time::sleep(self.stagger);
            tokio::select! {
                Some(done) = tasks.join_next() => match done {
                    Ok((idx, Ok(signal))) => {
                        self.preferred.store(idx, Ordering::Relaxed);
                        info!(coordinator_idx = idx, server = %self.coordinators[idx].server, "connected to coordinator");
                        return Ok((idx, signal));
                    }
                    Ok((idx, Err(err))) => {
                        warn!(coordinator_idx = idx, server = %self.coordinators[idx].server, "coordinator attempt failed: {err:?}");
                        last_err = Some(err);
                        if let Some(next_idx) = next.next() {
                            spawn_coord(&mut tasks, next_idx, self.coordinators[next_idx].clone(), first.clone());
                        } else if tasks.is_empty() {
                            return Err(last_err.unwrap());
                        }
                    }
                    Err(e) => {
                        last_err = Some(Problem::ServerUnreachable {
                            detail: format!("coordinator task failed: {e}"),
                        });
                        if tasks.is_empty() && next.peek().is_none() {
                            return Err(last_err.unwrap());
                        }
                    }
                },
                _ = stagger, if next.peek().is_some() => {
                    if let Some(next_idx) = next.next() {
                        spawn_coord(&mut tasks, next_idx, self.coordinators[next_idx].clone(), first.clone());
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use airhand_proto::Role;
    use airhand_proto::relay_fabric::RelayTicketPayload;
    use quinn::crypto::rustls::QuicServerConfig;
    use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
    use sha2::{Digest, Sha256};

    fn make_mock_server_endpoint(alpns: Vec<Vec<u8>>) -> (Endpoint, [u8; 32], std::net::SocketAddr) {
        let generated = rcgen::generate_simple_self_signed(vec!["airhand".into(), "localhost".into()])
            .unwrap();
        let der = CertificateDer::from(generated.cert.der().to_vec());
        let fp: [u8; 32] = Sha256::digest(der.as_ref()).into();
        let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(
            generated.signing_key.serialize_der(),
        ));
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let mut tls = rustls::ServerConfig::builder_with_provider(provider)
            .with_protocol_versions(&[&rustls::version::TLS13])
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![der], key)
            .unwrap();
        tls.alpn_protocols = alpns;
        let mut cfg =
            quinn::ServerConfig::with_crypto(Arc::new(QuicServerConfig::try_from(tls).unwrap()));
        let mut transport = crate::net::transport_config();
        transport.max_concurrent_bidi_streams(quinn::VarInt::from_u32(16));
        cfg.transport_config(Arc::new(transport));
        let ep = Endpoint::server(cfg, "127.0.0.1:0".parse().unwrap()).unwrap();
        let addr = ep.local_addr().unwrap();
        (ep, fp, addr)
    }

    #[tokio::test]
    async fn relay_pool_reuses_connection_enforces_pin_and_presents_ticket() {
        let (ep, fp, addr) = make_mock_server_endpoint(vec![RELAY_EDGE_ALPN.to_vec(), ALPN.to_vec()]);
        let server_task = tokio::spawn(async move {
            while let Some(inc) = ep.accept().await {
                tokio::spawn(async move {
                    let Ok(conn) = inc.await else { return };
                    while let Ok((mut send, mut recv)) = conn.accept_bi().await {
                        let mut buf = Vec::new();
                        let _ = read_frame(&mut recv, MAX_SIGNAL_MSG, &mut buf).await;
                        let msg: Option<ClientMsg> =
                            read_msg(&mut recv, MAX_SIGNAL_MSG, &mut buf).await.unwrap();
                        let mut out = framing::encode(&ServerHello::new(None));
                        if let Some(ClientMsg::PresentRelayTicket { ticket }) = msg {
                            framing::append_msg(
                                &mut out,
                                &ServerMsg::TicketAccepted {
                                    session_id: ticket.payload.session_id,
                                    relay_epoch: ticket.payload.relay_epoch,
                                    peer_ready: true,
                                },
                            );
                        }
                        let _ = send.write_all(&out).await;
                        let _ = send.finish();
                    }
                });
            }
        });

        let pool = RelayPool::new();
        let good_desc = RelayDescriptor {
            id: 11,
            name: "local-edge".into(),
            region: "local-edge".into(),
            addrs: vec![addr.to_string()],
            cert_fp: fp,
            bandwidth_cap_mbps: 1000,
            load_pct_x100: 0,
            draining: false,
            supports_tcp443: false,
            supports_backbone: true,
        };

        // 1. 严格指纹校验：错误指纹必须被拒绝并返回 CertMismatch
        let mut bad_desc = good_desc.clone();
        bad_desc.id = 12;
        bad_desc.cert_fp = [0x99u8; 32];
        let err = pool.get_or_connect(&bad_desc).await.err().unwrap();
        assert_eq!(err, Problem::CertMismatch);

        // 2. 正确指纹：首次建立连接，第二次复用同一 stable_id
        let e1 = pool.get_or_connect(&good_desc).await.unwrap();
        let e2 = pool.get_or_connect(&good_desc).await.unwrap();
        assert_eq!(e1.conn.stable_id(), e2.conn.stable_id());
        assert_eq!(pool.len(), 1);

        // 3. 出示无状态票据并收到 TicketAccepted
        let ticket = RelayTicket {
            payload: RelayTicketPayload {
                session_id: 9001,
                relay_epoch: 2,
                relay_id: 11,
                peer_relay_id: 11,
                role: Role::Controller,
                max_kbps: 50_000,
                expires_unix_s: 2_000_000_000,
            },
            sig: [7u8; 64],
        };
        let sess = pool
            .present_ticket(&good_desc, ticket, "test-ctrl", "linux")
            .await
            .unwrap();
        assert_eq!(sess.session_id, 9001);
        assert_eq!(sess.relay_epoch, 2);
        assert_eq!(sess.conn.stable_id(), e1.conn.stable_id());

        server_task.abort();
    }

    #[tokio::test]
    async fn coordinator_pool_failover_to_healthy_backup() {
        let (ep, fp, good_addr) = make_mock_server_endpoint(vec![ALPN.to_vec()]);
        let server_task = tokio::spawn(async move {
            if let Some(inc) = ep.accept().await {
                let conn = inc.await.unwrap();
                let (mut send, mut recv) = conn.accept_bi().await.unwrap();
                let mut buf = Vec::new();
                let _ = read_frame(&mut recv, MAX_SIGNAL_MSG, &mut buf).await;
                let out = framing::encode(&ServerHello::new(None));
                let _ = send.write_all(&out).await;
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
        });

        // 0 号协调器指向一个无监听黑洞 UDP 端口；1 号协调器健康
        let dead_sock = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let dead_addr = dead_sock.local_addr().unwrap();

        let fp_hex = net::format_fingerprint(&fp);
        let c0 = LinkConfig::new(dead_addr.to_string(), &fp_hex, "host", "linux").unwrap();
        let c1 = LinkConfig::new(good_addr.to_string(), &fp_hex, "host", "linux").unwrap();
        let pool = CoordinatorPool::new(vec![c0, c1]).with_stagger(Duration::from_millis(80));

        let (idx, _sig) = pool.connect_any(Role::Host, None).await.unwrap();
        assert_eq!(idx, 1, "should automatically fail over to healthy coordinator #1");
        assert_eq!(pool.preferred_index(), 1);

        server_task.abort();
        drop(dead_sock);
    }
}
