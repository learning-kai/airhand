//! TCP/TLS 443 兜底隧道与防队头阻塞（Anti-HOLB）丢旧帧队列。
//!
//! 当用户身处一刀切封禁所有 UDP 的公司/医院/酒店内网时，标准 QUIC/UDP（含 DPI 伪装）均无法连通。
//! 本模块提供：
//! 1. **极简 2 字节大端长度前缀帧**封装 QUIC UDP 数据报，运行在标准 TLS 1.3 / TCP 443 之上；
//! 2. **防队头阻塞雪崩队列（[`AntiHolbQueue`]）**：TCP 发送侧仅允许最多排 [`MAX_QUEUED_DATAGRAMS`]（4）个数据报；
//!    一旦 TCP 发生写阻塞/缓冲积压，应用层主动丢弃队列中最旧的 1-RTT 媒体数据报、优先保住握手包（Long Header）与最新帧/输入，
//!    彻底避免传统 TCP 隧道丢包后累积数秒延迟的雪崩效应；
//! 3. 客户端侧 [`TcpTlsSocket`] 实现 `quinn::AsyncUdpSocket`，与现有 QUIC 会话、E2E 加密、中转 Broker 100% 透明兼容。

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};

/// TCP 隧道 TLS ALPN 标识
pub const TCP_TUNNEL_ALPN: &[u8] = b"airhand-tcp-v1";

/// TCP 发送队列上限（约 1~2 帧）：超过即主动丢弃最旧的 1-RTT 包，防 HOLB 延迟雪崩
pub const MAX_QUEUED_DATAGRAMS: usize = 4;

/// 单个长度前缀封装的数据报上限（与 UDP 负载上限对齐）
pub const MAX_DATAGRAM_LEN: usize = 65535;

/// 判断是否是 QUIC Long Header 握手包（首字节 bit 7 == 1）
#[inline]
pub fn is_quic_long_header(pkt: &[u8]) -> bool {
    pkt.first().is_some_and(|&b| (b & 0x80) != 0)
}

/// 应用层防 HOLB 丢旧帧队列（客户端与服务端共用）。
///
/// 规则：
/// * 队列未满时直接入队；
/// * 队列满时（TCP 写阻塞），优先淘汰队列中**最旧的 1-RTT（Short Header）数据报**；
/// * 若队列中全是握手包且新来的也是握手包，淘汰最旧的一条；若队列满且全是握手包而新来的是 1-RTT，直接丢弃新包以保护握手完成。
#[derive(Debug)]
pub struct AntiHolbQueue {
    cap: usize,
    buf: VecDeque<Vec<u8>>,
    dropped_stale: AtomicU64,
}

impl Default for AntiHolbQueue {
    fn default() -> Self {
        Self::new(MAX_QUEUED_DATAGRAMS)
    }
}

impl AntiHolbQueue {
    pub fn new(cap: usize) -> Self {
        let cap = cap.max(1);
        Self {
            cap,
            buf: VecDeque::with_capacity(cap),
            dropped_stale: AtomicU64::new(0),
        }
    }

    /// 入队一个数据报。若发生防 HOLB 丢弃，返回 `true`。
    pub fn push(&mut self, pkt: Vec<u8>) -> bool {
        if pkt.is_empty() || pkt.len() > MAX_DATAGRAM_LEN {
            return false;
        }
        if self.buf.len() < self.cap {
            self.buf.push_back(pkt);
            return false;
        }
        let incoming_lh = is_quic_long_header(&pkt);
        // 优先淘汰队列里最旧的 1-RTT 非握手包
        if let Some(pos) = self.buf.iter().position(|p| !is_quic_long_header(p)) {
            self.buf.remove(pos);
            self.buf.push_back(pkt);
            self.dropped_stale.fetch_add(1, Ordering::Relaxed);
            return true;
        }
        // 队列中全是握手包：新包也是握手包则淘汰最旧的；否则保护握手，丢弃 1-RTT
        if incoming_lh {
            self.buf.pop_front();
            self.buf.push_back(pkt);
        }
        self.dropped_stale.fetch_add(1, Ordering::Relaxed);
        true
    }

    pub fn pop(&mut self) -> Option<Vec<u8>> {
        self.buf.pop_front()
    }

    pub fn is_empty(&self) -> bool {
        self.buf.is_empty()
    }

    pub fn len(&self) -> usize {
        self.buf.len()
    }

    pub fn dropped_stale(&self) -> u64 {
        self.dropped_stale.load(Ordering::Relaxed)
    }
}

/// 客户端侧 TLS-over-TCP 443 虚拟 UDP Socket（实现 `quinn::AsyncUdpSocket`）
#[cfg(feature = "client")]
pub mod client {
    use std::collections::VecDeque;
    use std::io::{self, IoSliceMut, Read, Write};
    use std::net::{IpAddr, Ipv4Addr, SocketAddr};
    use std::pin::Pin;
    use std::sync::{Arc, Mutex};
    use std::task::{Context, Poll, Waker};

    use anyhow::{Context as _, Result};
    use quinn::udp::{RecvMeta, Transmit};
    use quinn::{AsyncUdpSocket, UdpPoller};
    use rustls::pki_types::ServerName;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpStream;
    use tokio::sync::Notify;
    use tracing::{debug, info};

    use super::{AntiHolbQueue, MAX_DATAGRAM_LEN};

    struct Shared {
        tx_queue: Mutex<AntiHolbQueue>,
        tx_notify: Notify,
        rx_queue: Mutex<VecDeque<Vec<u8>>>,
        rx_waker: Mutex<Option<Waker>>,
        closed: Mutex<Option<io::ErrorKind>>,
        peer_addr: SocketAddr,
        local_addr: SocketAddr,
    }

    #[derive(Debug)]
    pub struct TcpTlsSocket {
        shared: Arc<Shared>,
    }

    impl std::fmt::Debug for Shared {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.debug_struct("TcpTlsShared")
                .field("peer_addr", &self.peer_addr)
                .field("local_addr", &self.local_addr)
                .finish()
        }
    }

    impl TcpTlsSocket {
        /// 建立到 `peer` 的 TLS 1.3 TCP 隧道并返回实现 `quinn::AsyncUdpSocket` 的适配器。
        /// `tls_cfg` 复用与 QUIC 相同的证书指纹校验器（Pinned / TOFU）。
        pub async fn connect(
            peer: SocketAddr,
            sni: &str,
            tls_cfg: Arc<rustls::ClientConfig>,
        ) -> Result<Arc<Self>> {
            let mut tcp = TcpStream::connect(peer)
                .await
                .with_context(|| format!("TCP 443 fallback connect failed to {peer}"))?;
            let _ = tcp.set_nodelay(true);
            let local_addr = tcp
                .local_addr()
                .unwrap_or_else(|_| SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0));

            let server_name = ServerName::try_from(sni.to_string())
                .or_else(|_| ServerName::try_from("airhand".to_string()))
                .context("invalid SNI for TCP TLS fallback")?;
            let mut tls = rustls::ClientConnection::new(tls_cfg, server_name)
                .context("failed to init rustls ClientConnection")?;

            // 完成 TLS 1.3 握手
            complete_tls_handshake(&mut tcp, &mut tls).await?;
            info!(%peer, "TCP/TLS 443 fallback tunnel established (anti-HOLB drop-old-frames active)");

            let shared = Arc::new(Shared {
                tx_queue: Mutex::new(AntiHolbQueue::default()),
                tx_notify: Notify::new(),
                rx_queue: Mutex::new(VecDeque::with_capacity(64)),
                rx_waker: Mutex::new(None),
                closed: Mutex::new(None),
                peer_addr: peer,
                local_addr,
            });

            let bg = shared.clone();
            tokio::spawn(async move {
                let err_kind = run_tls_io_loop(tcp, tls, &bg).await;
                *bg.closed.lock().unwrap() = Some(err_kind);
                if let Some(w) = bg.rx_waker.lock().unwrap().take() {
                    w.wake();
                }
                debug!(%peer, ?err_kind, "TCP/TLS 443 fallback loop exited");
            });

            Ok(Arc::new(Self { shared }))
        }
    }

    async fn flush_tls_write(
        tcp: &mut TcpStream,
        tls: &mut rustls::ClientConnection,
        out_buf: &mut Vec<u8>,
    ) -> io::Result<()> {
        out_buf.clear();
        while tls.wants_write() {
            let n = tls.write_tls(out_buf)?;
            if n == 0 {
                break;
            }
        }
        if !out_buf.is_empty() {
            tcp.write_all(out_buf).await?;
        }
        Ok(())
    }

    async fn complete_tls_handshake(
        tcp: &mut TcpStream,
        tls: &mut rustls::ClientConnection,
    ) -> Result<()> {
        let mut out_buf = Vec::with_capacity(4096);
        let mut in_buf = [0u8; 8192];
        while tls.is_handshaking() {
            flush_tls_write(tcp, tls, &mut out_buf).await?;
            if tls.wants_read() {
                let n = tcp.read(&mut in_buf).await?;
                if n == 0 {
                    anyhow::bail!("TCP/TLS 443 peer closed during handshake");
                }
                let mut slice = &in_buf[..n];
                while !slice.is_empty() {
                    let consumed = tls.read_tls(&mut slice)?;
                    if consumed == 0 {
                        break;
                    }
                    tls.process_new_packets()?;
                }
            }
        }
        flush_tls_write(tcp, tls, &mut out_buf).await?;
        Ok(())
    }

    async fn run_tls_io_loop(
        mut tcp: TcpStream,
        mut tls: rustls::ClientConnection,
        shared: &Shared,
    ) -> io::ErrorKind {
        let mut net_in = [0u8; 16384];
        let mut plain_buf = Vec::with_capacity(65536);
        let mut wire_out = Vec::with_capacity(16384);
        let mut tmp = [0u8; 8192];

        loop {
            // 先把队列里的所有待发数据报打入 TLS 写缓冲
            loop {
                let next_pkt = shared.tx_queue.lock().unwrap().pop();
                let Some(pkt) = next_pkt else { break };
                let len = (pkt.len() as u16).to_be_bytes();
                if tls.writer().write_all(&len).is_err() || tls.writer().write_all(&pkt).is_err() {
                    return io::ErrorKind::BrokenPipe;
                }
            }
            if let Err(e) = flush_tls_write(&mut tcp, &mut tls, &mut wire_out).await {
                return e.kind();
            }

            tokio::select! {
                _ = shared.tx_notify.notified() => {}
                res = tcp.read(&mut net_in) => {
                    let n = match res {
                        Ok(0) => return io::ErrorKind::UnexpectedEof,
                        Ok(n) => n,
                        Err(e) => return e.kind(),
                    };
                    let mut slice = &net_in[..n];
                    while !slice.is_empty() {
                        match tls.read_tls(&mut slice) {
                            Ok(0) => break,
                            Ok(_) => {}
                            Err(e) => return e.kind(),
                        }
                        if tls.process_new_packets().is_err() {
                            return io::ErrorKind::InvalidData;
                        }
                        loop {
                            match tls.reader().read(&mut tmp) {
                                Ok(0) => break,
                                Ok(m) => plain_buf.extend_from_slice(&tmp[..m]),
                                Err(ref e) if e.kind() == io::ErrorKind::WouldBlock => break,
                                Err(e) => return e.kind(),
                            }
                        }
                    }
                    // 拆出 2 字节长度前缀的完整 QUIC 数据报
                    let mut woke = false;
                    while plain_buf.len() >= 2 {
                        let dlen = u16::from_be_bytes([plain_buf[0], plain_buf[1]]) as usize;
                        if dlen == 0 || dlen > MAX_DATAGRAM_LEN {
                            return io::ErrorKind::InvalidData;
                        }
                        if plain_buf.len() < 2 + dlen {
                            break;
                        }
                        let pkt = plain_buf[2..2 + dlen].to_vec();
                        plain_buf.drain(..2 + dlen);
                        let mut rx = shared.rx_queue.lock().unwrap();
                        if rx.len() < 256 {
                            rx.push_back(pkt);
                            woke = true;
                        }
                    }
                    if woke {
                        if let Some(w) = shared.rx_waker.lock().unwrap().take() {
                            w.wake();
                        }
                    }
                }
            }
        }
    }

    #[derive(Debug)]
    struct ReadyPoller;

    impl UdpPoller for ReadyPoller {
        fn poll_writable(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
            Poll::Ready(Ok(()))
        }
    }

    impl AsyncUdpSocket for TcpTlsSocket {
        fn create_io_poller(self: Arc<Self>) -> Pin<Box<dyn UdpPoller>> {
            Box::pin(ReadyPoller)
        }

        fn try_send(&self, transmit: &Transmit) -> io::Result<()> {
            if let Some(kind) = *self.shared.closed.lock().unwrap() {
                return Err(io::Error::new(kind, "TCP/TLS 443 tunnel closed"));
            }
            let push_one = |chunk: &[u8]| {
                if chunk.is_empty() || chunk.len() > MAX_DATAGRAM_LEN {
                    return;
                }
                self.shared.tx_queue.lock().unwrap().push(chunk.to_vec());
            };
            if let Some(seg) = transmit
                .segment_size
                .filter(|&s| s > 0 && s < transmit.contents.len())
            {
                for chunk in transmit.contents.chunks(seg) {
                    push_one(chunk);
                }
            } else {
                push_one(transmit.contents);
            }
            self.shared.tx_notify.notify_one();
            Ok(())
        }

        fn poll_recv(
            &self,
            cx: &mut Context<'_>,
            bufs: &mut [IoSliceMut<'_>],
            meta: &mut [RecvMeta],
        ) -> Poll<io::Result<usize>> {
            let mut rx = self.shared.rx_queue.lock().unwrap();
            if rx.is_empty() {
                if let Some(kind) = *self.shared.closed.lock().unwrap() {
                    return Poll::Ready(Err(io::Error::new(kind, "TCP/TLS 443 tunnel closed")));
                }
                *self.shared.rx_waker.lock().unwrap() = Some(cx.waker().clone());
                return Poll::Pending;
            }
            let max_n = bufs.len().min(meta.len());
            let mut count = 0;
            while count < max_n {
                let Some(pkt) = rx.pop_front() else { break };
                let n = pkt.len().min(bufs[count].len());
                bufs[count][..n].copy_from_slice(&pkt[..n]);
                meta[count] = RecvMeta {
                    addr: self.shared.peer_addr,
                    len: n,
                    stride: n,
                    ecn: None,
                    dst_ip: Some(self.shared.local_addr.ip()),
                };
                count += 1;
            }
            Poll::Ready(Ok(count))
        }

        fn local_addr(&self) -> io::Result<SocketAddr> {
            Ok(self.shared.local_addr)
        }

        fn max_transmit_segments(&self) -> usize {
            1
        }

        fn max_receive_segments(&self) -> usize {
            1
        }

        fn may_fragment(&self) -> bool {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anti_holb_queue_evicts_oldest_1rtt_and_protects_handshake() {
        let mut q = AntiHolbQueue::new(3);
        let lh = |id: u8| vec![0xC0, id]; // QUIC Long Header
        let sh = |id: u8| vec![0x40, id]; // QUIC Short Header (1-RTT)

        assert!(!q.push(lh(1)));
        assert!(!q.push(sh(2)));
        assert!(!q.push(sh(3)));
        assert_eq!(q.len(), 3);

        // 新 1-RTT 到达时应淘汰最旧的 1-RTT (sh(2))，保住握手包 lh(1)
        assert!(q.push(sh(4)));
        assert_eq!(q.dropped_stale(), 1);
        assert_eq!(q.pop(), Some(lh(1)));
        assert_eq!(q.pop(), Some(sh(3)));
        assert_eq!(q.pop(), Some(sh(4)));
        assert_eq!(q.pop(), None);
    }
}
