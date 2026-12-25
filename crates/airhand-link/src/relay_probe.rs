//! 零握手物理层并发探测网（M1：Relay Probe Mesh）。
//!
//! 职责：
//! 1. **16B → 24B 无状态 UDP 探测**：不建 QUIC/TLS 连接、不触发服务器状态分配，
//!    3-burst 60ms 间隔探测每个候选边缘节点，实测 `rtt_ms_x10`（0.1ms 精度）、`jitter_ms_x10 (P95 - P50)`、
//!    `loss_pct_x100` 并原地携带服务端实时带宽负载、CPU、在线会话数与 `draining` 排空标志；
//! 2. **双栈 + 物理网卡旁路**：自动过滤 Clash/Mihomo Fake-IP（`198.18.0.0/15`、`fc00::/18`），
//!    优先经真实物理网卡发出探测，避免把代理出口延迟误算成真实物理 RTT；
//! 3. **TCP/TLS 443 兜底探活**：当节点全部 UDP 地址超时且节点声明支持 `supports_tcp443` 时，
//!    自动测量 TCP 建连 RTT 并标记为 [`ProbeProto::TcpTls443`]；
//! 4. **分级熔断器（CircuitBreaker）**：不可达节点按 `60s → 180s → 300s` 指数退避，
//!    网络切换（Wi-Fi ↔ 5G）时一键清空熔断状态；
//! 5. **ε-greedy 探测调度器（ProbeScheduler）**：启动/切网全量扫描，空闲时 Top-4 + 1 随机探索，
//!    活跃中转期间每 10s 探测 Top-3 + 当前节点（防全网探针风暴）。

use std::collections::{HashMap, HashSet};
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use airhand_proto::relay_fabric::{
    PROBE_REQ_FLAG_IPV6, PROBE_REQ_FLAG_PORT443, PROBE_REQ_LEN, PROBE_RESP_LEN, ProbeProto,
    ProbeSample, ProbeVector, RelayDescriptor, RelayProbeReq, RelayProbeResp, decode_probe_resp,
    encode_probe_req,
};
use rand::Rng;
use tokio::net::{TcpStream, UdpSocket};
use tokio::sync::Semaphore;
use tokio::task::JoinSet;
use tracing::debug;

use crate::udp::PhysicalRoutes;

/// 探测调度与收发参数
#[derive(Debug, Clone)]
pub struct ProbeConfig {
    /// 单轮向每个候选节点发送的探测包数（默认 3，兼顾丢包与抖动采样）
    pub burst_count: usize,
    /// 同节点相邻探测包间隔（默认 60ms，避开单次瞬时微突发）
    pub burst_spacing: Duration,
    /// 每个探测包发出后等待回包的最长时间（默认 600ms）
    pub probe_timeout: Duration,
    /// UDP 全部超时后，尝试 TCP 443 兜底测速的超时（默认 800ms）
    pub tcp_probe_timeout: Duration,
    /// 最大并发探测节点数（默认 16）
    pub max_concurrency: usize,
    /// 检测到物理网卡路由时是否绑定物理网卡绕过代理 TUN（默认 true）
    pub bypass_tun: bool,
}

impl Default for ProbeConfig {
    fn default() -> Self {
        Self {
            burst_count: 3,
            burst_spacing: Duration::from_millis(60),
            probe_timeout: Duration::from_millis(600),
            tcp_probe_timeout: Duration::from_millis(800),
            max_concurrency: 16,
            bypass_tun: true,
        }
    }
}

/// 单个中继节点的完整探测结果（含服务端回包携带的实时负载遥测）
#[derive(Debug, Clone)]
pub struct RelayProbeResult {
    pub sample: ProbeSample,
    /// 本轮响应最快的实际可达地址
    pub best_addr: Option<SocketAddr>,
    /// 服务端实时 CPU 利用率（0..=10000 对应 0.00%..=100.00%）
    pub cpu_pct_x100: u16,
    /// 服务端当前活跃会话数
    pub active_sessions: u16,
    /// 服务端是否支持两跳骨干网转发
    pub supports_backbone: bool,
}

impl RelayProbeResult {
    pub fn reachable(&self) -> bool {
        self.sample.loss_pct_x100 < 10_000 && self.sample.rtt_ms_x10 < u16::MAX
    }
}

/// 熔断退避阶梯：60s → 180s → 300s
const BREAKER_BACKOFF: [Duration; 3] = [
    Duration::from_secs(60),
    Duration::from_secs(180),
    Duration::from_secs(300),
];

#[derive(Debug, Clone, Default)]
struct BreakerEntry {
    consecutive_failures: u32,
    open_until: Option<Instant>,
}

/// 节点级探测熔断器：防止客户端持续向黑洞/已下线节点发包
#[derive(Debug, Default, Clone)]
pub struct CircuitBreaker {
    entries: HashMap<u16, BreakerEntry>,
}

impl CircuitBreaker {
    pub fn new() -> Self {
        Self::default()
    }

    /// 判断节点在 `now` 时刻是否处于熔断冷却期
    pub fn is_open(&self, relay_id: u16, now: Instant) -> bool {
        self.entries
            .get(&relay_id)
            .and_then(|e| e.open_until)
            .is_some_and(|until| now < until)
    }

    /// 探测成功：立即关闭熔断并归零连续失败计数
    pub fn record_success(&mut self, relay_id: u16) {
        self.entries.remove(&relay_id);
    }

    /// 探测全部丢包/超时：按 `60s → 180s → 300s` 进入熔断冷却
    pub fn record_failure(&mut self, relay_id: u16, now: Instant) -> Duration {
        let entry = self.entries.entry(relay_id).or_default();
        let step = (entry.consecutive_failures as usize).min(BREAKER_BACKOFF.len() - 1);
        let backoff = BREAKER_BACKOFF[step];
        entry.consecutive_failures = entry.consecutive_failures.saturating_add(1);
        entry.open_until = Some(now + backoff);
        backoff
    }

    /// 网络切换（Wi-Fi ↔ 5G / 出口 IP 变化）时一键重置所有熔断状态，立即允许重新探活
    pub fn reset_on_network_change(&mut self) {
        self.entries.clear();
    }

    /// 当前所有处于熔断状态的节点 ID 列表（供诊断/遥测）
    pub fn open_relays(&self, now: Instant) -> Vec<u16> {
        self.entries
            .iter()
            .filter_map(|(&id, e)| e.open_until.filter(|&u| now < u).map(|_| id))
            .collect()
    }
}

/// 探测调度模式
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProbeMode {
    /// 启动或切网：全量并发扫描所有未熔断节点
    FullSweep,
    /// 空闲保活：Top-4 历史最优 + 1 个随机 ε-greedy 探索节点
    Idle,
    /// 正在走中转流媒体：当前节点 + Top-3 历史最优 + 周期性 1 个探索节点
    ActiveRelay { current_relay_id: u16 },
}

/// ε-greedy 探测调度器：在收敛速度与探测开销之间取得最优平衡
#[derive(Debug, Default)]
pub struct ProbeScheduler {
    last_rtt_x10: HashMap<u16, u16>,
    explore_cursor: usize,
}

impl ProbeScheduler {
    pub fn new() -> Self {
        Self::default()
    }

    /// 使用本轮实测结果刷新历史 RTT 缓存
    pub fn update_from_results(&mut self, results: &[RelayProbeResult]) {
        for r in results {
            if r.reachable() {
                self.last_rtt_x10.insert(r.sample.relay_id, r.sample.rtt_ms_x10);
            } else {
                self.last_rtt_x10.remove(&r.sample.relay_id);
            }
        }
    }

    /// 网络变化时清空历史 RTT 偏好，触发全量重新测速
    pub fn reset(&mut self) {
        self.last_rtt_x10.clear();
        self.explore_cursor = 0;
    }

    /// 按当前模式从目录中选出本轮需要探测的节点子集
    pub fn select_targets(
        &mut self,
        relays: &[RelayDescriptor],
        mode: ProbeMode,
        breaker: &CircuitBreaker,
        now: Instant,
    ) -> Vec<RelayDescriptor> {
        let candidates: Vec<&RelayDescriptor> = relays
            .iter()
            .filter(|r| !breaker.is_open(r.id, now))
            .collect();

        if matches!(mode, ProbeMode::FullSweep) || candidates.len() <= 5 {
            return candidates.into_iter().cloned().collect();
        }

        // 按历史最小 RTT 排序（无历史记录的节点排在末尾等待 ε-greedy 探索）
        let mut ranked = candidates.clone();
        ranked.sort_by_key(|r| (self.last_rtt_x10.get(&r.id).copied().unwrap_or(u16::MAX), r.id));

        let mut picked_ids: HashSet<u16> = HashSet::new();
        let mut picked: Vec<RelayDescriptor> = Vec::new();

        let top_k = match mode {
            ProbeMode::Idle => 4,
            ProbeMode::ActiveRelay { current_relay_id } => {
                if let Some(cur) = candidates.iter().find(|r| r.id == current_relay_id) {
                    picked_ids.insert(cur.id);
                    picked.push((*cur).clone());
                }
                3
            }
            ProbeMode::FullSweep => unreachable!(),
        };

        let target_base = top_k + usize::from(matches!(mode, ProbeMode::ActiveRelay { .. }));
        for r in &ranked {
            if picked.len() >= target_base {
                break;
            }
            if picked_ids.insert(r.id) {
                picked.push((*r).clone());
            }
        }

        // ε-greedy：从剩余未入选节点中轮转挑选 1 个做探索，确保新上线/恢复的低延迟节点能被发现
        let rest: Vec<&RelayDescriptor> = ranked
            .into_iter()
            .filter(|r| !picked_ids.contains(&r.id))
            .collect();
        if !rest.is_empty() {
            let idx = self.explore_cursor % rest.len();
            self.explore_cursor = self.explore_cursor.wrapping_add(1);
            picked.push(rest[idx].clone());
        }

        picked
    }
}

/// 并发无状态探测执行器
#[derive(Debug, Clone)]
pub struct RelayProber {
    config: ProbeConfig,
    physical_routes: Option<PhysicalRoutes>,
}

impl RelayProber {
    pub fn new(config: ProbeConfig) -> Self {
        Self {
            config,
            physical_routes: None,
        }
    }

    pub fn with_physical_routes(mut self, routes: Option<PhysicalRoutes>) -> Self {
        self.physical_routes = routes;
        self
    }

    /// 并发探测一批候选节点，自动更新熔断器，返回可直接上报的 [`ProbeVector`] 与详细遥测结果
    pub async fn probe_many(
        &self,
        relays: &[RelayDescriptor],
        breaker: &mut CircuitBreaker,
    ) -> (ProbeVector, Vec<RelayProbeResult>) {
        let now = Instant::now();
        let sem = Arc::new(Semaphore::new(self.config.max_concurrency.max(1)));
        let mut set = JoinSet::new();

        for relay in relays {
            if breaker.is_open(relay.id, now) {
                continue;
            }
            let sem = sem.clone();
            let prober = self.clone();
            let desc = relay.clone();
            set.spawn(async move {
                let _permit = sem.acquire_owned().await.ok();
                prober.probe_relay(&desc).await
            });
        }

        let mut results = Vec::new();
        while let Some(res) = set.join_next().await {
            if let Ok(r) = res {
                let ts = Instant::now();
                if r.reachable() {
                    breaker.record_success(r.sample.relay_id);
                } else {
                    breaker.record_failure(r.sample.relay_id, ts);
                }
                results.push(r);
            }
        }

        results.sort_by_key(|r| (r.sample.rtt_ms_x10, r.sample.loss_pct_x100, r.sample.relay_id));
        let samples = results
            .iter()
            .filter(|r| r.reachable())
            .map(|r| r.sample.clone())
            .collect();
        (
            ProbeVector {
                measured_at_unix_ms: unix_now_ms(),
                samples,
            },
            results,
        )
    }

    /// 探测单个中继节点的所有候选地址（IPv6 + IPv4 交替，UDP 优先，全超时且允许时自动回退 TCP 443）
    pub async fn probe_relay(&self, relay: &RelayDescriptor) -> RelayProbeResult {
        let addrs = resolve_relay_addrs(&relay.addrs).await;
        if addrs.is_empty() {
            return unreachable_result(relay);
        }

        // 并发向同一节点的全部解析地址（例如同时有 IPv6 和 IPv4）做 UDP 探测，取最优结果
        let mut best: Option<RelayProbeResult> = None;
        let mut set = JoinSet::new();
        for addr in addrs.iter().copied() {
            let cfg = self.config.clone();
            let routes = if self.config.bypass_tun {
                self.physical_routes
            } else {
                None
            };
            let relay_id = relay.id;
            set.spawn(async move { probe_udp_addr(relay_id, addr, &cfg, routes).await });
        }

        while let Some(joined) = set.join_next().await {
            if let Ok(Some(res)) = joined {
                let better = match &best {
                    None => true,
                    Some(prev) => {
                        (res.sample.loss_pct_x100, res.sample.rtt_ms_x10)
                            < (prev.sample.loss_pct_x100, prev.sample.rtt_ms_x10)
                    }
                };
                if better {
                    best = Some(res);
                }
            }
        }

        if let Some(res) = best
            && res.reachable()
        {
            return res;
        }

        // UDP 全部不可达且节点支持 TCP/TLS 443 隧道兜底：测 TCP 建连 RTT
        if relay.supports_tcp443 {
            if let Some(tcp_res) =
                probe_tcp_fallback(relay, &addrs, self.config.tcp_probe_timeout).await
            {
                return tcp_res;
            }
        }

        unreachable_result(relay)
    }
}

fn unreachable_result(relay: &RelayDescriptor) -> RelayProbeResult {
    RelayProbeResult {
        sample: ProbeSample {
            relay_id: relay.id,
            rtt_ms_x10: u16::MAX,
            jitter_ms_x10: u16::MAX,
            loss_pct_x100: 10_000,
            proto: ProbeProto::UdpPlain,
            ipv6: false,
            load_pct_x100: relay.load_pct_x100,
            draining: relay.draining,
        },
        best_addr: None,
        cpu_pct_x100: 0,
        active_sessions: 0,
        supports_backbone: relay.supports_backbone,
    }
}

async fn resolve_relay_addrs(raw_addrs: &[String]) -> Vec<SocketAddr> {
    let mut resolved = Vec::new();
    for raw in raw_addrs {
        if let Ok(sa) = raw.parse::<SocketAddr>() {
            if !crate::nic::is_fake_ip(sa.ip()) && !resolved.contains(&sa) {
                resolved.push(sa);
            }
            continue;
        }
        if let Ok(Ok(iter)) =
            tokio::time::timeout(Duration::from_secs(2), tokio::net::lookup_host(raw)).await
        {
            for sa in iter {
                if !crate::nic::is_fake_ip(sa.ip()) && !resolved.contains(&sa) {
                    resolved.push(sa);
                }
            }
        }
    }
    // IPv6 优先与 IPv4 交替，尽量优先发现无 NAT 直线 IPv6 链路
    let (v6, v4): (Vec<_>, Vec<_>) = resolved.into_iter().partition(SocketAddr::is_ipv6);
    let mut out = Vec::with_capacity(v6.len() + v4.len());
    let mut i6 = v6.into_iter();
    let mut i4 = v4.into_iter();
    loop {
        match (i6.next(), i4.next()) {
            (Some(a), Some(b)) => {
                out.push(a);
                out.push(b);
            }
            (Some(a), None) => out.push(a),
            (None, Some(b)) => out.push(b),
            (None, None) => break,
        }
    }
    out
}

fn bind_probe_udp(
    target: SocketAddr,
    routes: Option<PhysicalRoutes>,
) -> std::io::Result<UdpSocket> {
    let std_sock = match routes {
        Some(r) if !crate::direct::is_tailscale_ip(target.ip()) => {
            crate::udp::bind_physical_dual(r, target).or_else(|_| bind_plain_udp(target))?
        }
        _ => bind_plain_udp(target)?,
    };
    std_sock.set_nonblocking(true)?;
    UdpSocket::from_std(std_sock)
}

fn bind_plain_udp(target: SocketAddr) -> std::io::Result<std::net::UdpSocket> {
    let any: SocketAddr = if target.is_ipv6() {
        (Ipv6Addr::UNSPECIFIED, 0).into()
    } else {
        (Ipv4Addr::UNSPECIFIED, 0).into()
    };
    crate::udp::bind(any, false)
}

async fn probe_udp_addr(
    relay_id: u16,
    addr: SocketAddr,
    cfg: &ProbeConfig,
    routes: Option<PhysicalRoutes>,
) -> Option<RelayProbeResult> {
    let sock = match bind_probe_udp(addr, routes) {
        Ok(s) => s,
        Err(e) => {
            debug!(relay_id, %addr, "relay probe socket bind failed: {e}");
            return None;
        }
    };
    let send_target = match (addr, sock.local_addr()) {
        (SocketAddr::V4(v4), Ok(SocketAddr::V6(_))) => {
            SocketAddr::new(v4.ip().to_ipv6_mapped().into(), v4.port())
        }
        _ => addr,
    };

    let burst = cfg.burst_count.max(1);
    let mut pending: HashMap<[u8; 8], Instant> = HashMap::with_capacity(burst);
    let mut rtts_us: Vec<u64> = Vec::with_capacity(burst);
    let mut last_resp: Option<RelayProbeResp> = None;

    let mut flags = 0u8;
    if addr.is_ipv6() {
        flags |= PROBE_REQ_FLAG_IPV6;
    }
    if addr.port() == 443 {
        flags |= PROBE_REQ_FLAG_PORT443;
    }
    let proto = if addr.port() == 443 {
        ProbeProto::Udp443
    } else {
        ProbeProto::UdpPlain
    };

    let mut recv_buf = [0u8; 128];

    // 交错发送 burst_count 帧，边发边收，确保总时长 <= burst*spacing + probe_timeout
    for seq in 0..burst {
        let mut nonce = [0u8; 8];
        rand::rng().fill(&mut nonce);
        let sent_at = Instant::now();
        let req = RelayProbeReq { nonce, flags };
        let pkt: [u8; PROBE_REQ_LEN] = encode_probe_req(&req);
        if sock.send_to(&pkt, send_target).await.is_ok() {
            pending.insert(nonce, sent_at);
        }

        if seq + 1 < burst && !cfg.burst_spacing.is_zero() {
            let next_send = sent_at + cfg.burst_spacing;
            while Instant::now() < next_send {
                let remain = next_send.saturating_duration_since(Instant::now());
                match tokio::time::timeout(remain, sock.recv_from(&mut recv_buf)).await {
                    Ok(Ok((n, _from))) if n >= PROBE_RESP_LEN => {
                        if let Some(resp) = decode_probe_resp(&recv_buf[..n])
                            && let Some(t0) = pending.remove(&resp.nonce)
                        {
                            rtts_us.push(t0.elapsed().as_micros() as u64);
                            last_resp = Some(resp);
                        }
                    }
                    Ok(Ok(_)) => continue,
                    Ok(Err(_)) | Err(_) => break,
                }
            }
        }
    }

    let deadline = Instant::now() + cfg.probe_timeout;
    while !pending.is_empty() && Instant::now() < deadline {
        let remain = deadline.saturating_duration_since(Instant::now());
        match tokio::time::timeout(remain, sock.recv_from(&mut recv_buf)).await {
            Ok(Ok((n, _from))) if n >= PROBE_RESP_LEN => {
                if let Some(resp) = decode_probe_resp(&recv_buf[..n])
                    && let Some(t0) = pending.remove(&resp.nonce)
                {
                    rtts_us.push(t0.elapsed().as_micros() as u64);
                    last_resp = Some(resp);
                }
            }
            Ok(Ok(_)) => continue,
            Ok(Err(_)) | Err(_) => break,
        }
    }

    if rtts_us.is_empty() {
        return None;
    }

    rtts_us.sort_unstable();
    let rtt_ms_x10 = ((rtts_us[0] + 50) / 100).clamp(1, u16::MAX as u64) as u16;
    let p50_us = percentile_us(&rtts_us, 50);
    let p95_us = percentile_us(&rtts_us, 95);
    let jitter_ms_x10 =
        ((p95_us.saturating_sub(p50_us) + 50) / 100).min(u16::MAX as u64) as u16;
    let received = rtts_us.len();
    let lost = burst.saturating_sub(received);
    let loss_pct_x100 = ((lost * 10_000) / burst) as u16;

    let resp = last_resp.unwrap();
    Some(RelayProbeResult {
        sample: ProbeSample {
            relay_id: if resp.relay_id != 0 {
                resp.relay_id
            } else {
                relay_id
            },
            rtt_ms_x10,
            jitter_ms_x10,
            loss_pct_x100,
            proto,
            ipv6: addr.is_ipv6(),
            load_pct_x100: resp.load_bps_pct_x100,
            draining: resp.is_draining(),
        },
        best_addr: Some(addr),
        cpu_pct_x100: resp.cpu_pct_x100,
        active_sessions: resp.active_sessions,
        supports_backbone: resp.supports_backbone(),
    })
}

async fn probe_tcp_fallback(
    relay: &RelayDescriptor,
    addrs: &[SocketAddr],
    timeout: Duration,
) -> Option<RelayProbeResult> {
    let mut best: Option<(u16, SocketAddr)> = None;
    for &addr in addrs {
        let t0 = Instant::now();
        if let Ok(Ok(stream)) = tokio::time::timeout(timeout, TcpStream::connect(addr)).await {
            drop(stream);
            let rtt_x10 = ((t0.elapsed().as_micros() as u64 + 50) / 100)
                .clamp(1, u16::MAX as u64) as u16;
            if best.is_none_or(|(prev, _)| rtt_x10 < prev) {
                best = Some((rtt_x10, addr));
            }
        }
    }
    best.map(|(rtt_ms_x10, addr)| RelayProbeResult {
        sample: ProbeSample {
            relay_id: relay.id,
            rtt_ms_x10,
            jitter_ms_x10: 0,
            loss_pct_x100: 0,
            proto: ProbeProto::TcpTls443,
            ipv6: addr.is_ipv6(),
            load_pct_x100: relay.load_pct_x100,
            draining: relay.draining,
        },
        best_addr: Some(addr),
        cpu_pct_x100: 0,
        active_sessions: 0,
        supports_backbone: relay.supports_backbone,
    })
}

fn percentile_us(sorted: &[u64], pct: usize) -> u64 {
    if sorted.is_empty() {
        return 0;
    }
    let idx = ((sorted.len() - 1) * pct + 50) / 100;
    sorted[idx.min(sorted.len() - 1)]
}

fn unix_now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use airhand_proto::relay_fabric::{
        PROBE_RESP_FLAG_BACKBONE, PROBE_RESP_FLAG_DRAINING, PROBE_RESP_FLAG_HEALTHY,
        decode_probe_req, encode_probe_resp,
    };

    async fn spawn_mock_probe_responder(
        relay_id: u16,
        load_x100: u16,
        cpu_x100: u16,
        sessions: u16,
        flags: u8,
        delay: Duration,
    ) -> (SocketAddr, tokio::task::JoinHandle<()>) {
        let sock = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let addr = sock.local_addr().unwrap();
        let handle = tokio::spawn(async move {
            let mut buf = [0u8; 128];
            while let Ok((n, from)) = sock.recv_from(&mut buf).await {
                if let Some(req) = decode_probe_req(&buf[..n]) {
                    if !delay.is_zero() {
                        tokio::time::sleep(delay).await;
                    }
                    let resp = RelayProbeResp {
                        nonce: req.nonce,
                        load_bps_pct_x100: load_x100,
                        cpu_pct_x100: cpu_x100,
                        active_sessions: sessions,
                        flags,
                        relay_id,
                    };
                    let out = encode_probe_resp(&resp);
                    let _ = sock.send_to(&out, from).await;
                }
            }
        });
        (addr, handle)
    }

    fn make_desc(id: u16, addr: SocketAddr) -> RelayDescriptor {
        RelayDescriptor {
            id,
            name: format!("node-{id}"),
            region: format!("r-{id}"),
            addrs: vec![addr.to_string()],
            cert_fp: [id as u8; 32],
            bandwidth_cap_mbps: 1000,
            load_pct_x100: 0,
            draining: false,
            supports_tcp443: false,
            supports_backbone: true,
        }
    }

    #[tokio::test]
    async fn prober_measures_rtt_load_and_draining_concurrently() {
        let (addr1, h1) = spawn_mock_probe_responder(
            1,
            2500,
            1200,
            14,
            PROBE_RESP_FLAG_HEALTHY | PROBE_RESP_FLAG_BACKBONE,
            Duration::from_millis(2),
        )
        .await;
        let (addr2, h2) = spawn_mock_probe_responder(
            2,
            7800,
            4500,
            88,
            PROBE_RESP_FLAG_HEALTHY | PROBE_RESP_FLAG_DRAINING,
            Duration::from_millis(25),
        )
        .await;
        // 黑洞端口（绑定但不回包）
        let dead_sock = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let dead_addr = dead_sock.local_addr().unwrap();

        let relays = vec![
            make_desc(1, addr1),
            make_desc(2, addr2),
            make_desc(3, dead_addr),
        ];
        let prober = RelayProber::new(ProbeConfig {
            burst_count: 3,
            burst_spacing: Duration::from_millis(15),
            probe_timeout: Duration::from_millis(150),
            tcp_probe_timeout: Duration::from_millis(100),
            max_concurrency: 8,
            bypass_tun: false,
        });
        let mut breaker = CircuitBreaker::new();
        let (vec, results) = prober.probe_many(&relays, &mut breaker).await;

        h1.abort();
        h2.abort();
        drop(dead_sock);

        // 可达节点应有 2 个，且按 RTT 排序（1 < 2）
        assert_eq!(vec.samples.len(), 2);
        assert_eq!(vec.samples[0].relay_id, 1);
        assert_eq!(vec.samples[1].relay_id, 2);
        assert!(vec.samples[0].rtt_ms_x10 < vec.samples[1].rtt_ms_x10);
        assert_eq!(vec.samples[0].loss_pct_x100, 0);

        let r1 = results.iter().find(|r| r.sample.relay_id == 1).unwrap();
        assert_eq!(r1.sample.load_pct_x100, 2500);
        assert_eq!(r1.cpu_pct_x100, 1200);
        assert_eq!(r1.active_sessions, 14);
        assert!(!r1.sample.draining);
        assert!(r1.supports_backbone);

        let r2 = results.iter().find(|r| r.sample.relay_id == 2).unwrap();
        assert!(r2.sample.draining);
        assert_eq!(r2.sample.load_pct_x100, 7800);

        // 不可达节点 3 应自动熔断
        assert!(breaker.is_open(3, Instant::now()));
        assert!(!breaker.is_open(1, Instant::now()));
    }

    #[test]
    fn circuit_breaker_backoff_and_network_change_reset() {
        let mut breaker = CircuitBreaker::new();
        let t0 = Instant::now();

        assert_eq!(breaker.record_failure(7, t0), Duration::from_secs(60));
        assert!(breaker.is_open(7, t0 + Duration::from_secs(59)));
        assert!(!breaker.is_open(7, t0 + Duration::from_secs(61)));

        let t1 = t0 + Duration::from_secs(61);
        assert_eq!(breaker.record_failure(7, t1), Duration::from_secs(180));
        assert!(breaker.is_open(7, t1 + Duration::from_secs(179)));

        let t2 = t1 + Duration::from_secs(181);
        assert_eq!(breaker.record_failure(7, t2), Duration::from_secs(300));
        assert!(breaker.is_open(7, t2 + Duration::from_secs(299)));

        // 网络切换一键清零熔断
        breaker.reset_on_network_change();
        assert!(!breaker.is_open(7, t2 + Duration::from_secs(1)));
        assert_eq!(
            breaker.record_failure(7, t2 + Duration::from_secs(1)),
            Duration::from_secs(60)
        );
    }

    #[test]
    fn scheduler_epsilon_greedy_selection() {
        let relays: Vec<RelayDescriptor> = (1..=8)
            .map(|id| make_desc(id, SocketAddr::from(([127, 0, 0, 1], 4400 + id))))
            .collect();
        let breaker = CircuitBreaker::new();
        let now = Instant::now();
        let mut sched = ProbeScheduler::new();

        // 填充历史 RTT（id 越小越快）
        for id in 1..=8u16 {
            sched.last_rtt_x10.insert(id, id * 100);
        }

        // FullSweep 选全量 8 个
        let full = sched.select_targets(&relays, ProbeMode::FullSweep, &breaker, now);
        assert_eq!(full.len(), 8);

        // Idle 选 Top-4 + 1 随机探索 = 5 个，且两次调用探索节点轮转
        let idle1 = sched.select_targets(&relays, ProbeMode::Idle, &breaker, now);
        let idle2 = sched.select_targets(&relays, ProbeMode::Idle, &breaker, now);
        assert_eq!(idle1.len(), 5);
        assert_eq!(idle2.len(), 5);
        let ids1: Vec<u16> = idle1.iter().map(|r| r.id).collect();
        let ids2: Vec<u16> = idle2.iter().map(|r| r.id).collect();
        assert_eq!(&ids1[..4], &[1, 2, 3, 4]);
        assert_ne!(
            ids1[4], ids2[4],
            "epsilon-greedy should rotate exploration targets"
        );

        // ActiveRelay 必须包含当前中转节点（即使当前节点不是 Top-3）
        let active = sched.select_targets(
            &relays,
            ProbeMode::ActiveRelay { current_relay_id: 7 },
            &breaker,
            now,
        );
        assert!(active.iter().any(|r| r.id == 7));
        assert!(active.iter().any(|r| r.id == 1));
    }
}
