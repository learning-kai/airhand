//! 连中转用的 UDP socket：quinn 照常用它收发；打洞时从**同一个** socket 发探测包（同一个本地端口，
//! 也就是服务器看到的那个 NAT 映射），对方的 NAT 才认得出来、放行之后的直连。
//!
//! 除基础收发外，本包装层统一提供四项零依赖传输增强：
//! 1. **ECN 黑洞规避**：始终清零出站 `ecn: None`，防止老旧网关/校园网丢弃带 `ECT(0)` 的 QUIC Initial；
//! 2. **双向 QUIC Long Header DPI 伪装（中转 + P2P 直连通用）**：收包侧始终自动解开 `obfs` 掩码并记住对端，
//!    发包侧仅对已启用伪装的目标（中转或 P2P 对端）的 Long Header 握手包加掩码；进入 1-RTT 后走零锁快路径；
//! 3. **同 socket 双栈 STUN 探测**（见 [`super::stun`]）；
//! 4. **抗 DPI 认证 Disco Ping / Pong 与 Peer-Reflexive (`prflx`) 发现**（见 [`super::disco`]）：
//!    收到合法 Disco Ping 时在 `poll_recv` 内微秒级原地秒回 Pong 并上报真实来源 `src_addr`。

use std::collections::HashMap;
use std::io::{self, IoSliceMut};
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use quinn::udp::{RecvMeta, Transmit};
use quinn::{AsyncUdpSocket, Runtime, UdpPoller};
use tokio::sync::{mpsc, oneshot};

use super::disco::{self, DiscoEvent, DiscoKind};

/// 兼容旧版客户端的 4 字节打洞包（首字节 0，旧版 quinn 静默丢弃且不回 Stateless Reset）
const LEGACY_PUNCH: [u8; 4] = [0, b'a', b'h', b'p'];

/// 已识别伪装对端的缓存有效期（握手通常 <2s，60s 足以覆盖整轮握手与重传）
const MASK_PEER_TTL: Duration = Duration::from_secs(60);
const MAX_MASKED_PEERS: usize = 256;

struct DiscoSession {
    id: u64,
    host_cert: [u8; 32],
    round: u32,
    is_host: bool,
    tx: mpsc::UnboundedSender<DiscoEvent>,
}

impl std::fmt::Debug for DiscoSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DiscoSession")
            .field("id", &self.id)
            .field("round", &self.round)
            .field("is_host", &self.is_host)
            .finish()
    }
}

/// 注销 Disco 会话的 RAII 守卫：离开作用域自动清理并恢复零开销路径
pub(crate) struct DiscoGuard {
    socket: Arc<PunchSocket>,
    id: u64,
}

impl Drop for DiscoGuard {
    fn drop(&mut self) {
        let mut sessions = self.socket.disco_sessions.lock().unwrap();
        sessions.retain(|s| s.id != self.id);
        self.socket
            .disco_active
            .store(sessions.len(), Ordering::Relaxed);
    }
}

/// 包了一层的 socket：ECN 清理 + 中转/P2P 双向 DPI 伪装 + 同 socket STUN + 认证 Disco Ping/Pong
#[derive(Debug)]
struct PunchSocket {
    inner: Arc<dyn AsyncUdpSocket>,
    /// 若连中转时命中了校园网 DPI 回退，此处记录中转服务器规范化地址（永久有效，不因 TTL 过期）
    relay_masked: Option<SocketAddr>,
    /// 该 socket 是否已绕过系统默认路由/代理 TUN 绑定至物理网卡（用于决定是否另建 Tailscale mesh socket）
    bypasses_system_route: bool,
    /// 需要对 QUIC Long Header 启用伪装的 P2P 对端地址表（收到对端伪装包、Disco 协商或主动标记时写入）
    masked_peers: Mutex<HashMap<SocketAddr, Instant>>,
    stun_active: AtomicUsize,
    stun_waiters: Mutex<HashMap<[u8; 12], oneshot::Sender<SocketAddr>>>,
    relay_probe_active: AtomicUsize,
    relay_probe_waiters: Mutex<
        HashMap<[u8; 8], oneshot::Sender<(airhand_proto::relay_fabric::RelayProbeResp, SocketAddr)>>,
    >,
    disco_active: AtomicUsize,
    disco_sessions: Mutex<Vec<DiscoSession>>,
    /// 测试用：只往这个地址发，发给别处的悄悄丢掉（模拟直连断了）
    #[cfg(feature = "test-hooks")]
    only_to: Mutex<Option<SocketAddr>>,
}

impl PunchSocket {
    fn remember_masked(&self, peer: SocketAddr) {
        let peer = crate::obfs::canonical_addr(peer);
        if self.relay_masked == Some(peer) {
            return;
        }
        let now = Instant::now();
        let mut map = self.masked_peers.lock().unwrap();
        if map.len() >= MAX_MASKED_PEERS {
            map.retain(|_, seen| now.duration_since(*seen) < MASK_PEER_TTL);
        }
        map.insert(peer, now);
    }

    fn forget_masked(&self, peer: SocketAddr) {
        let peer = crate::obfs::canonical_addr(peer);
        self.masked_peers.lock().unwrap().remove(&peer);
    }

    fn should_mask(&self, dest: SocketAddr) -> bool {
        let dest = crate::obfs::canonical_addr(dest);
        if self.relay_masked == Some(dest) {
            return true;
        }
        let map = self.masked_peers.lock().unwrap();
        map.get(&dest)
            .is_some_and(|seen| seen.elapsed() < MASK_PEER_TTL)
    }

    fn blocked_by_test_hook(&self, dest: SocketAddr) -> bool {
        #[cfg(feature = "test-hooks")]
        {
            self.only_to
                .lock()
                .unwrap()
                .is_some_and(|a| super::canonical(a) != super::canonical(dest))
        }
        #[cfg(not(feature = "test-hooks"))]
        {
            let _ = dest;
            false
        }
    }

    /// 处理单帧合法 Disco 包：命中活跃会话时立即原地回传 Pong（若为 Ping）并上报事件
    fn handle_disco(&self, pkt: &[u8], raw_from: SocketAddr) -> bool {
        let Some(decoded) = disco::try_decode(pkt) else {
            return false;
        };
        let peer = crate::obfs::canonical_addr(raw_from);
        let mut reply: Option<Vec<u8>> = None;
        let mut matched = false;

        {
            let sessions = self.disco_sessions.lock().unwrap();
            for s in sessions.iter() {
                if !decoded.verify(&s.host_cert, s.round, s.is_host) {
                    continue;
                }
                matched = true;
                match decoded.kind {
                    DiscoKind::Ping => {
                        if reply.is_none() {
                            reply = Some(disco::encode_pong_with_format(
                                decoded.wire_format,
                                &s.host_cert,
                                s.round,
                                s.is_host,
                                false,
                                decoded.tx_id,
                                Some(peer),
                            ));
                        }
                        let _ = s.tx.send(DiscoEvent::Ping {
                            from: peer,
                            supports_mask: decoded.supports_mask,
                            from_aux: decoded.from_aux,
                        });
                    }
                    DiscoKind::Pong => {
                        let _ = s.tx.send(DiscoEvent::Pong {
                            from: peer,
                            observed: decoded.observed,
                            supports_mask: decoded.supports_mask,
                            from_aux: decoded.from_aux,
                        });
                    }
                }
            }
        }

        if !matched {
            return false;
        }

        if decoded.supports_mask {
            self.remember_masked(peer);
        }

        if let Some(pong) = reply
            && !self.blocked_by_test_hook(raw_from)
        {
            let _ = self.inner.try_send(&Transmit {
                destination: raw_from,
                ecn: None,
                contents: &pong,
                segment_size: None,
                src_ip: None,
            });
        }
        true
    }
}

/// GRO 合并收包缓冲区的安全解掩码：
/// 绝大多数 GRO 槽位均为 1-RTT 媒体包（首分片解掩码在 ~5ns 返回 `None` 并零拷贝直通）；
/// 若恰好合并了多帧等长伪装握手包，逐分片原地解开并同步收缩 `stride`。
fn unmask_gro_slot(buf: &mut [u8], len: usize, stride: usize) -> Option<(usize, usize)> {
    if stride <= crate::obfs::OVERHEAD || stride >= len {
        return None;
    }
    // 快筛第一个分片：普通 1-RTT 视频包直接返回 None
    if (buf[0] & 0xc0) != 0x40 {
        return None;
    }
    let first_plain = crate::obfs::unmask_in_place(&mut buf[..stride])?;
    let mut write_pos = first_plain;
    let mut read_pos = stride;
    while read_pos < len {
        let end = (read_pos + stride).min(len);
        let chunk_len = end - read_pos;
        let plain_len = if let Some(p) = crate::obfs::unmask_in_place(&mut buf[read_pos..end]) {
            p
        } else {
            chunk_len
        };
        buf.copy_within(read_pos..read_pos + plain_len, write_pos);
        write_pos += plain_len;
        read_pos = end;
    }
    Some((write_pos, first_plain))
}

impl AsyncUdpSocket for PunchSocket {
    fn create_io_poller(self: Arc<Self>) -> Pin<Box<dyn UdpPoller>> {
        self.inner.clone().create_io_poller()
    }

    fn try_send(&self, transmit: &Transmit) -> io::Result<()> {
        if self.blocked_by_test_hook(transmit.destination) {
            return Ok(());
        }
        // 热路径优化：先判断本次发包是否包含任何 QUIC Long Header；
        // 进入 1-RTT 后 99.99% 的视频/音频/输入包直接跳过锁与掩码，完整保留 GSO 与零拷贝
        let seg = transmit
            .segment_size
            .filter(|&s| s > 0 && s < transmit.contents.len());
        let has_long_header = match seg {
            Some(s) => transmit.contents.chunks(s).any(crate::obfs::is_long_header),
            None => crate::obfs::is_long_header(transmit.contents),
        };

        if has_long_header && self.should_mask(transmit.destination) {
            if let Some(seg) = seg {
                for chunk in transmit.contents.chunks(seg) {
                    if crate::obfs::is_long_header(chunk) {
                        let masked = crate::obfs::mask_long_header(chunk);
                        self.inner.try_send(&Transmit {
                            destination: transmit.destination,
                            ecn: None,
                            contents: &masked,
                            segment_size: None,
                            src_ip: transmit.src_ip,
                        })?;
                    } else {
                        self.inner.try_send(&Transmit {
                            destination: transmit.destination,
                            ecn: None,
                            contents: chunk,
                            segment_size: None,
                            src_ip: transmit.src_ip,
                        })?;
                    }
                }
                return Ok(());
            } else {
                let masked = crate::obfs::mask_long_header(transmit.contents);
                return self.inner.try_send(&Transmit {
                    destination: transmit.destination,
                    ecn: None,
                    contents: &masked,
                    segment_size: None,
                    src_ip: transmit.src_ip,
                });
            }
        }

        // 规避校园网/老旧网关对 QUIC Initial ECT(0) 的 ECN 黑洞丢包：始终清零 outgoing ECN 位
        self.inner.try_send(&Transmit {
            destination: transmit.destination,
            ecn: None,
            contents: transmit.contents,
            segment_size: transmit.segment_size,
            src_ip: transmit.src_ip,
        })
    }

    fn poll_recv(
        &self,
        cx: &mut Context,
        bufs: &mut [IoSliceMut<'_>],
        meta: &mut [RecvMeta],
    ) -> Poll<io::Result<usize>> {
        let stun_on = self.stun_active.load(Ordering::Relaxed) > 0;
        let disco_on = self.disco_active.load(Ordering::Relaxed) > 0;
        let relay_probe_on = self.relay_probe_active.load(Ordering::Relaxed) > 0;

        loop {
            let count = match self.inner.poll_recv(cx, bufs, meta) {
                Poll::Ready(Ok(n)) => n,
                other => return other,
            };
            if count == 0 {
                return Poll::Ready(Ok(0));
            }

            let mut kept = 0usize;
            for i in 0..count {
                let mut len = meta[i].len.min(bufs[i].len());
                let stride = meta[i].stride;

                if stride > 0 && stride < len {
                    // GRO 多包合并路径：1-RTT 媒体包纳秒级原样放行；若内核恰巧把多帧等长 Disco/STUN 包合并，逐分片拦截
                    if let Some((new_len, new_stride)) = unmask_gro_slot(&mut bufs[i], len, stride)
                    {
                        meta[i].len = new_len;
                        meta[i].stride = new_stride;
                        len = new_len;
                        self.remember_masked(meta[i].addr);
                    } else if (disco_on || stun_on || relay_probe_on)
                        && len > 0
                        && (bufs[i][0] & 0xc0) != 0x40
                    {
                        let mut all_consumed = true;
                        let mut pos = 0usize;
                        while pos < len {
                            let end = (pos + stride).min(len);
                            let seg = &bufs[i][pos..end];
                            let mut consumed = false;
                            if relay_probe_on
                                && airhand_proto::relay_fabric::looks_like_probe_resp(seg)
                                && let Some(resp) =
                                    airhand_proto::relay_fabric::decode_probe_resp(seg)
                            {
                                let mut waiters = self.relay_probe_waiters.lock().unwrap();
                                if let Some(tx) = waiters.remove(&resp.nonce) {
                                    self.relay_probe_active
                                        .store(waiters.len(), Ordering::Relaxed);
                                    let _ = tx.send((resp, crate::obfs::canonical_addr(meta[i].addr)));
                                    consumed = true;
                                }
                            } else if disco_on
                                && disco::looks_like_disco(seg)
                                && self.handle_disco(seg, meta[i].addr)
                            {
                                consumed = true;
                            } else if stun_on
                                && let Some((tx_id, mapped)) =
                                    super::stun::parse_binding_response(seg)
                            {
                                let mut waiters = self.stun_waiters.lock().unwrap();
                                if let Some(tx) = waiters.remove(&tx_id) {
                                    self.stun_active.store(waiters.len(), Ordering::Relaxed);
                                    let _ = tx.send(mapped);
                                    consumed = true;
                                }
                            }
                            if !consumed {
                                all_consumed = false;
                            }
                            pos = end;
                        }
                        if all_consumed {
                            continue;
                        }
                    }
                } else {
                    // 单包路径：
                    // 0) 拦截同 socket 24B 边缘节点无状态探活回包（零锁快路径）
                    if relay_probe_on
                        && airhand_proto::relay_fabric::looks_like_probe_resp(&bufs[i][..len])
                        && let Some(resp) =
                            airhand_proto::relay_fabric::decode_probe_resp(&bufs[i][..len])
                    {
                        let matched = {
                            let mut waiters = self.relay_probe_waiters.lock().unwrap();
                            if let Some(tx) = waiters.remove(&resp.nonce) {
                                self.relay_probe_active
                                    .store(waiters.len(), Ordering::Relaxed);
                                let _ = tx.send((resp, crate::obfs::canonical_addr(meta[i].addr)));
                                true
                            } else {
                                false
                            }
                        };
                        if matched {
                            continue;
                        }
                    }

                    // 1) 自动解开中转或 P2P 对端的 QUIC Long Header 伪装并登记该对端（双向兼容）
                    if let Some(plain_len) = crate::obfs::unmask_in_place(&mut bufs[i][..len]) {
                        meta[i].len = plain_len;
                        if meta[i].stride > plain_len || meta[i].stride == 0 {
                            meta[i].stride = plain_len;
                        }
                        len = plain_len;
                        self.remember_masked(meta[i].addr);
                    }

                    // 2) 拦截并处理认证 Disco Ping/Pong（仅在打洞窗口内启用，1 条位运算过滤所有 1-RTT 包）
                    if disco_on
                        && disco::looks_like_disco(&bufs[i][..len])
                        && self.handle_disco(&bufs[i][..len], meta[i].addr)
                    {
                        continue;
                    }

                    // 3) 拦截同 socket STUN Binding Response
                    if stun_on
                        && let Some((tx_id, mapped)) =
                            super::stun::parse_binding_response(&bufs[i][..len])
                    {
                        let matched = {
                            let mut waiters = self.stun_waiters.lock().unwrap();
                            if let Some(tx) = waiters.remove(&tx_id) {
                                self.stun_active.store(waiters.len(), Ordering::Relaxed);
                                let _ = tx.send(mapped);
                                true
                            } else {
                                false
                            }
                        };
                        if matched {
                            continue;
                        }
                    }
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

/// 从连中转（或 Birthday 胜出）的 socket 发打洞包 / Disco Ping-Pong / 同 socket 双栈 STUN 探测包
#[derive(Clone, Debug)]
pub struct Punch(Arc<PunchSocket>);

impl Punch {
    /// 往 `to` 发兼容旧版的 4 字节打洞包
    #[allow(dead_code)]
    pub(crate) fn send(&self, to: SocketAddr) {
        self.send_raw(to, &LEGACY_PUNCH);
    }

    /// 往 `to` 发一帧带端到端认证与 DPI 伪装的原生 Disco Ping
    pub(crate) fn send_disco_ping(
        &self,
        to: SocketAddr,
        host_cert: &[u8; 32],
        round: u32,
        from_host: bool,
        from_aux: bool,
    ) {
        let pkt = disco::encode_ping(host_cert, round, from_host, from_aux, disco::random_tx_id());
        self.send_raw(to, &pkt);
    }

    /// 往 `to` 发一帧 RFC 5389 STUN 伪装封装的认证 Disco Ping（穿透仅放行 WebRTC STUN ICE 的严格校园/企业防火墙）
    pub(crate) fn send_disco_ping_stun(
        &self,
        to: SocketAddr,
        host_cert: &[u8; 32],
        round: u32,
        from_host: bool,
        from_aux: bool,
    ) {
        let pkt =
            disco::encode_stun_ping(host_cert, round, from_host, from_aux, disco::random_tx_id());
        self.send_raw(to, &pkt);
    }

    /// 往 `to` 发一帧带端到端认证与 DPI 伪装的 Disco Pong（用于辅 socket 胜出后主动宣告 `prflx` 洞口）
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn send_disco_pong_with_format(
        &self,
        format: disco::WireFormat,
        to: SocketAddr,
        host_cert: &[u8; 32],
        round: u32,
        from_host: bool,
        from_aux: bool,
        tx_id: [u8; 8],
        observed: Option<SocketAddr>,
    ) {
        let pkt = disco::encode_pong_with_format(
            format, host_cert, round, from_host, from_aux, tx_id, observed,
        );
        self.send_raw(to, &pkt);
    }

    /// 往 `to` 发原始 UDP 载荷（用于 Disco、打洞包和同 socket RFC 5389 STUN 探测）
    pub(crate) fn send_raw(&self, to: SocketAddr, contents: &[u8]) {
        // 双栈的 socket 只认 IPv6 的地址（IPv4 写成映射地址），quinn 自己发的包也是这样
        let to = match (to, self.0.local_addr()) {
            (SocketAddr::V4(v4), Ok(SocketAddr::V6(_))) => {
                SocketAddr::new(v4.ip().to_ipv6_mapped().into(), v4.port())
            }
            _ => to,
        };
        let _ = self.0.try_send(&Transmit {
            destination: to,
            ecn: None,
            contents,
            segment_size: None,
            src_ip: None,
        });
    }

    /// 为指定 P2P 对端地址开启 QUIC Long Header DPI 伪装（收到 Disco 确认或已知本端处于校园网 DPI 时调用）
    pub(crate) fn enable_mask_for(&self, peer: SocketAddr) {
        self.0.remember_masked(peer);
    }

    /// 取消对指定 P2P 对端的 Long Header 伪装（用于兼容仅放行标准明文 QUIC 的严格企业防火墙回退）
    pub(crate) fn disable_mask_for(&self, peer: SocketAddr) {
        self.0.forget_masked(peer);
    }

    /// 连中转时是否触发了 DPI 伪装回退（为 true 说明当前出口网络明确拦截明文 QUIC Initial）
    pub(crate) fn relay_is_masked(&self) -> bool {
        self.0.relay_masked.is_some()
    }

    /// 注册一轮 Disco 双向探测会话；返回实时事件流与 RAII 注销守卫
    pub(crate) fn register_disco(
        &self,
        host_cert: [u8; 32],
        round: u32,
        is_host: bool,
    ) -> (mpsc::UnboundedReceiver<DiscoEvent>, DiscoGuard) {
        static NEXT_ID: AtomicU64 = AtomicU64::new(1);
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::unbounded_channel();
        {
            let mut sessions = self.0.disco_sessions.lock().unwrap();
            sessions.push(DiscoSession {
                id,
                host_cert,
                round,
                is_host,
                tx,
            });
            self.0.disco_active.store(sessions.len(), Ordering::Relaxed);
        }
        (
            rx,
            DiscoGuard {
                socket: self.0.clone(),
                id,
            },
        )
    }

    /// 注册一个 STUN 事务 ID 等待反射结果
    pub(crate) fn register_stun(&self, tx_id: [u8; 12]) -> oneshot::Receiver<SocketAddr> {
        let (tx, rx) = oneshot::channel();
        let mut waiters = self.0.stun_waiters.lock().unwrap();
        waiters.insert(tx_id, tx);
        self.0.stun_active.store(waiters.len(), Ordering::Relaxed);
        rx
    }

    /// 清理超时的 STUN 事务 ID
    pub(crate) fn unregister_stun(&self, tx_id: &[u8; 12]) {
        let mut waiters = self.0.stun_waiters.lock().unwrap();
        if waiters.remove(tx_id).is_some() {
            self.0.stun_active.store(waiters.len(), Ordering::Relaxed);
        }
    }

    /// 通过当前在用 socket 发送一帧 16B 边缘中转无状态探测包，并等待对应的 24B 回包
    pub fn register_relay_probe(
        &self,
        nonce: [u8; 8],
    ) -> oneshot::Receiver<(airhand_proto::relay_fabric::RelayProbeResp, SocketAddr)> {
        let (tx, rx) = oneshot::channel();
        let mut waiters = self.0.relay_probe_waiters.lock().unwrap();
        waiters.insert(nonce, tx);
        self.0
            .relay_probe_active
            .store(waiters.len(), Ordering::Relaxed);
        rx
    }

    /// 清理超时的中转探测 nonce
    pub fn unregister_relay_probe(&self, nonce: &[u8; 8]) {
        let mut waiters = self.0.relay_probe_waiters.lock().unwrap();
        if waiters.remove(nonce).is_some() {
            self.0
                .relay_probe_active
                .store(waiters.len(), Ordering::Relaxed);
        }
    }

    /// 通过当前 NAT 映射 socket 向目标边缘节点发出一帧 16B 无状态探测包
    pub fn send_relay_probe(
        &self,
        to: SocketAddr,
        req: &airhand_proto::relay_fabric::RelayProbeReq,
    ) {
        let pkt = airhand_proto::relay_fabric::encode_probe_req(req);
        self.send_raw(to, &pkt);
    }

    /// 当前主 socket 是否绕过系统默认路由直接绑定了底层物理网卡（Windows/macOS 物理网卡或 Android 物理网络）
    pub(crate) fn bypasses_system_route(&self) -> bool {
        #[cfg(target_os = "android")]
        if crate::udp::android_physical_network() != 0 {
            return true;
        }
        self.0.bypasses_system_route
    }

    /// 测试用：这个 socket 只往 `addr` 发包（`None`：恢复正常），发给别处的悄悄丢掉。
    /// 让被控端只能和中转说话，就模拟出直连突然断了
    #[cfg(feature = "test-hooks")]
    pub fn only_to(&self, addr: Option<SocketAddr>) {
        *self.0.only_to.lock().unwrap() = addr;
    }
}

/// [`bind`] 的结果：交给 quinn 的 socket、打洞用的句柄、quinn 的运行时
pub(crate) type Bound = (Arc<dyn AsyncUdpSocket>, Punch, Arc<dyn Runtime>);

/// 绑定一个给 quinn 用、也能打洞的 UDP socket：双栈的；开不了双栈时按 `peer`（要连的服务器）的地址族开
#[allow(dead_code)]
pub(crate) fn bind(peer: SocketAddr) -> io::Result<Bound> {
    bind_with_mask(peer, false)
}

/// 同 [`bind`]；`mask_relay` 为 true 时对发往 `peer` 的 QUIC Long Header 握手包启用无特征掩码以绕过校园网 DPI
pub(crate) fn bind_with_mask(peer: SocketAddr, mask_relay: bool) -> io::Result<Bound> {
    bind_relay(peer, mask_relay, None)
}

pub(crate) fn bind_relay(
    peer: SocketAddr,
    mask_relay: bool,
    routes: Option<crate::udp::PhysicalRoutes>,
) -> io::Result<Bound> {
    let bypasses_system_route = routes.is_some();
    let socket = match routes {
        Some(routes) => crate::udp::bind_physical_dual(routes, peer)?,
        None => crate::udp::bind((Ipv6Addr::UNSPECIFIED, 0).into(), true).or_else(|_| {
            let any: SocketAddr = if peer.is_ipv6() {
                (Ipv6Addr::UNSPECIFIED, 0).into()
            } else {
                (Ipv4Addr::UNSPECIFIED, 0).into()
            };
            crate::udp::bind(any, false)
        })?,
    };
    wrap_socket(
        socket,
        mask_relay.then(|| crate::obfs::canonical_addr(peer)),
        None,
        bypasses_system_route,
    )
}

/// 绑定走系统默认路由的直连 socket（Android 上不绑死物理网卡，确保 Tailscale VpnService 等 Mesh 路由可达）。
pub(crate) fn bind_system_route(peer: SocketAddr) -> io::Result<Bound> {
    let socket = crate::udp::bind_system_route((Ipv6Addr::UNSPECIFIED, 0).into(), true).or_else(
        |_| {
            let any: SocketAddr = if peer.is_ipv6() {
                (Ipv6Addr::UNSPECIFIED, 0).into()
            } else {
                (Ipv4Addr::UNSPECIFIED, 0).into()
            };
            crate::udp::bind_system_route(any, false)
        },
    )?;
    wrap_socket(socket, None, None, false)
}

/// 将已绑定好的标准 UDP socket（例如 Birthday Paradox 胜出的辅 socket）包装成带 ECN/DPI 伪装与 Disco 的 `quinn` socket
pub(crate) fn wrap_std(
    socket: std::net::UdpSocket,
    initial_masked_peer: Option<SocketAddr>,
) -> io::Result<Bound> {
    crate::udp::enlarge_socket(&socket);
    wrap_socket(socket, None, initial_masked_peer, false)
}

fn wrap_socket(
    socket: std::net::UdpSocket,
    relay_masked: Option<SocketAddr>,
    initial_masked_peer: Option<SocketAddr>,
    bypasses_system_route: bool,
) -> io::Result<Bound> {
    let runtime =
        quinn::default_runtime().ok_or_else(|| io::Error::other("no async runtime found"))?;
    let mut initial_map = HashMap::new();
    if let Some(peer) = initial_masked_peer {
        initial_map.insert(crate::obfs::canonical_addr(peer), Instant::now());
    }
    let socket = Arc::new(PunchSocket {
        inner: runtime.wrap_udp_socket(socket)?,
        relay_masked,
        bypasses_system_route,
        masked_peers: Mutex::new(initial_map),
        stun_active: AtomicUsize::new(0),
        stun_waiters: Mutex::default(),
        relay_probe_active: AtomicUsize::new(0),
        relay_probe_waiters: Mutex::default(),
        disco_active: AtomicUsize::new(0),
        disco_sessions: Mutex::default(),
        #[cfg(feature = "test-hooks")]
        only_to: Default::default(),
    });
    Ok((socket.clone(), Punch(socket), runtime))
}

#[cfg(test)]
pub(crate) fn wrap_async_for_test(
    inner: Arc<dyn AsyncUdpSocket>,
) -> (Arc<dyn AsyncUdpSocket>, Punch) {
    let socket = Arc::new(PunchSocket {
        inner,
        relay_masked: None,
        bypasses_system_route: false,
        masked_peers: Mutex::default(),
        stun_active: AtomicUsize::new(0),
        stun_waiters: Mutex::default(),
        relay_probe_active: AtomicUsize::new(0),
        relay_probe_waiters: Mutex::default(),
        disco_active: AtomicUsize::new(0),
        disco_sessions: Mutex::default(),
        #[cfg(feature = "test-hooks")]
        only_to: Default::default(),
    });
    (socket.clone(), Punch(socket))
}
