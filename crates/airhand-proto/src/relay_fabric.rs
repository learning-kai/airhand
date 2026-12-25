//! Airhand Global Relay Fabric 协议与全局联合路由求解器（纯无 IO 实现）。
//!
//! 涵盖四块核心能力：
//! 1. **16B/24B 无状态物理层 UDP 探测包**（[`RelayProbeReq`] / [`RelayProbeResp`]）：
//!    字节前缀 `[0x00, b'a', b'h', b'r']` / `[0x00, b'a', b'h', b'R']`，与 QUIC、STUN、Disco、Legacy Punch
//!    完全正交，在服务端 UDP `poll_recv` 热路径微秒级原地回声并携带节点实时水位与排空状态；
//! 2. **多节点目录、探测向量与骨干互测矩阵**（[`RelayDescriptor`] / [`ProbeVector`] / [`BackboneEdge`]）；
//! 3. **Ed25519 无状态中转票据**（[`RelayTicketPayload`] / [`RelayTicket`]）：
//!    控制面签发、边缘节点本地 40µs 验签，支持单跳与跨节点两跳骨干路由；
//! 4. **全局联合路由求解器**（[`RouteSolver`]）：
//!    同时评估单跳最优与两跳骨干（Argo 模式），集成凸负载惩罚、协议惩罚、
//!    Power-of-Two-Choices 抖动均衡以及 Make-Before-Break 迟滞迁移门控。

use minicbor::{Decode, Encode};
use serde::{Deserialize, Serialize};

use crate::Role;
use crate::cbor::open_enum;

// ───────────────────────────── 16B / 24B 无状态 UDP 探测 ─────────────────────────────

pub const PROBE_REQ_MAGIC: [u8; 4] = [0x00, b'a', b'h', b'r'];
pub const PROBE_RESP_MAGIC: [u8; 4] = [0x00, b'a', b'h', b'R'];
pub const PROBE_REQ_LEN: usize = 16;
pub const PROBE_RESP_LEN: usize = 24;

pub const PROBE_REQ_FLAG_IPV6: u8 = 1 << 0;
pub const PROBE_REQ_FLAG_OBFS: u8 = 1 << 1;
pub const PROBE_REQ_FLAG_PORT443: u8 = 1 << 2;

pub const PROBE_RESP_FLAG_HEALTHY: u8 = 1 << 0;
pub const PROBE_RESP_FLAG_DRAINING: u8 = 1 << 1;
pub const PROBE_RESP_FLAG_BACKBONE: u8 = 1 << 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RelayProbeReq {
    pub nonce: [u8; 8],
    pub flags: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RelayProbeResp {
    pub nonce: [u8; 8],
    /// 节点当前带宽利用率（百分比 × 100，例如 7525 表示 75.25%，上限 10000）
    pub load_bps_pct_x100: u16,
    /// 节点当前 CPU 利用率（百分比 × 100）
    pub cpu_pct_x100: u16,
    /// 当前活跃会话数
    pub active_sessions: u16,
    /// 标志位（[`PROBE_RESP_FLAG_HEALTHY`] / [`PROBE_RESP_FLAG_DRAINING`] / [`PROBE_RESP_FLAG_BACKBONE`]）
    pub flags: u8,
    /// 边缘中转节点 ID
    pub relay_id: u16,
}

impl RelayProbeResp {
    #[inline]
    pub const fn is_healthy(&self) -> bool {
        (self.flags & PROBE_RESP_FLAG_HEALTHY) != 0
    }

    #[inline]
    pub const fn is_draining(&self) -> bool {
        (self.flags & PROBE_RESP_FLAG_DRAINING) != 0
    }

    #[inline]
    pub const fn supports_backbone(&self) -> bool {
        (self.flags & PROBE_RESP_FLAG_BACKBONE) != 0
    }
}

#[inline]
pub fn looks_like_probe_req(pkt: &[u8]) -> bool {
    pkt.len() == PROBE_REQ_LEN && pkt[..4] == PROBE_REQ_MAGIC
}

#[inline]
pub fn looks_like_probe_resp(pkt: &[u8]) -> bool {
    pkt.len() == PROBE_RESP_LEN && pkt[..4] == PROBE_RESP_MAGIC
}

#[inline]
pub fn encode_probe_req(req: &RelayProbeReq) -> [u8; PROBE_REQ_LEN] {
    let mut out = [0u8; PROBE_REQ_LEN];
    out[0..4].copy_from_slice(&PROBE_REQ_MAGIC);
    out[4..12].copy_from_slice(&req.nonce);
    out[12] = req.flags;
    out
}

#[inline]
pub fn decode_probe_req(pkt: &[u8]) -> Option<RelayProbeReq> {
    if !looks_like_probe_req(pkt) {
        return None;
    }
    let mut nonce = [0u8; 8];
    nonce.copy_from_slice(&pkt[4..12]);
    Some(RelayProbeReq {
        nonce,
        flags: pkt[12],
    })
}

#[inline]
pub fn encode_probe_resp(resp: &RelayProbeResp) -> [u8; PROBE_RESP_LEN] {
    let mut out = [0u8; PROBE_RESP_LEN];
    out[0..4].copy_from_slice(&PROBE_RESP_MAGIC);
    out[4..12].copy_from_slice(&resp.nonce);
    out[12..14].copy_from_slice(&resp.load_bps_pct_x100.to_le_bytes());
    out[14..16].copy_from_slice(&resp.cpu_pct_x100.to_le_bytes());
    out[16..18].copy_from_slice(&resp.active_sessions.to_le_bytes());
    out[18] = resp.flags;
    out[19..21].copy_from_slice(&resp.relay_id.to_le_bytes());
    out
}

#[inline]
pub fn decode_probe_resp(pkt: &[u8]) -> Option<RelayProbeResp> {
    if !looks_like_probe_resp(pkt) {
        return None;
    }
    let mut nonce = [0u8; 8];
    nonce.copy_from_slice(&pkt[4..12]);
    Some(RelayProbeResp {
        nonce,
        load_bps_pct_x100: u16::from_le_bytes([pkt[12], pkt[13]]),
        cpu_pct_x100: u16::from_le_bytes([pkt[14], pkt[15]]),
        active_sessions: u16::from_le_bytes([pkt[16], pkt[17]]),
        flags: pkt[18],
        relay_id: u16::from_le_bytes([pkt[19], pkt[20]]),
    })
}

// ───────────────────────────── 节点目录、探测向量与骨干矩阵 ─────────────────────────────

open_enum! {
    /// 客户端探测该边缘节点实际可达的最优传输协议
    pub enum ProbeProto {
        UdpPlain = 0 => "udpPlain",
        UdpMasked = 1 => "udpMasked",
        Udp443 = 2 => "udp443",
        TcpTls443 = 3 => "tcpTls443",
    }
}

open_enum! {
    /// 触发会话级 Make-Before-Break 热切换的原因
    pub enum MigrateReason {
        BetterRoute = 0 => "betterRoute",
        Degraded = 1 => "degraded",
        Draining = 2 => "draining",
        PathLost = 3 => "pathLost",
        NetworkChanged = 4 => "networkChanged",
    }
}

/// 单个边缘中转节点描述符（由控制面 / auth-server 下发）
#[derive(Encode, Decode, Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct RelayDescriptor {
    #[n(0)]
    pub id: u16,
    #[n(1)]
    pub name: String,
    #[n(2)]
    pub region: String,
    /// 可拨号地址列表（支持同时列出 IPv4 / IPv6 / 443 端口）
    #[n(3)]
    pub addrs: Vec<String>,
    /// 该边缘节点独立的 TLS 证书 SHA-256 指纹（用于严格固定校验）
    #[cbor(n(4), with = "minicbor::bytes")]
    pub cert_fp: [u8; 32],
    /// 节点额定带宽上限（Mbps），用于计算负载率与 P2C 余量加权
    #[n(5)]
    pub bandwidth_cap_mbps: u32,
    /// 当前控制面汇总的带宽利用率（百分比 × 100）
    #[n(6)]
    pub load_pct_x100: u16,
    /// 是否正在维护排空（排空节点不分配新会话并通知存量会话热迁）
    #[n(7)]
    pub draining: bool,
    /// 是否支持 TCP/TLS 443 兜底隧道
    #[n(8)]
    pub supports_tcp443: bool,
    /// 是否加入 Relay-to-Relay 骨干网（支持两跳 Argo 路由）
    #[n(9)]
    pub supports_backbone: bool,
}

/// 客户端对单个边缘节点的实时探测样本
#[derive(Encode, Decode, Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct ProbeSample {
    #[n(0)]
    pub relay_id: u16,
    /// 最小 RTT（毫秒 × 10，例如 125 = 12.5ms）
    #[n(1)]
    pub rtt_ms_x10: u16,
    /// 抖动（P95 - P50，毫秒 × 10）
    #[n(2)]
    pub jitter_ms_x10: u16,
    /// 丢包率（百分比 × 100，例如 250 = 2.50%）
    #[n(3)]
    pub loss_pct_x100: u16,
    /// 可达协议类型
    #[n(4)]
    pub proto: ProbeProto,
    /// 是否通过 IPv6 测得
    #[n(5)]
    pub ipv6: bool,
    /// 探测回包中自带的节点瞬时负载（百分比 × 100）
    #[n(6)]
    pub load_pct_x100: u16,
    /// 探测回包中自带的排空标志
    #[n(7)]
    pub draining: bool,
}

/// 客户端向控制面上报的探测向量
#[derive(Encode, Decode, Serialize, Deserialize, Debug, Clone, Default, PartialEq, Eq)]
pub struct ProbeVector {
    #[n(0)]
    pub measured_at_unix_ms: u64,
    #[n(1)]
    pub samples: Vec<ProbeSample>,
}

/// 边缘中转节点间的骨干互测边（$W[R_a, R_b]$）
#[derive(Encode, Decode, Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct BackboneEdge {
    #[n(0)]
    pub from_relay: u16,
    #[n(1)]
    pub to_relay: u16,
    /// 骨干 RTT（毫秒 × 10）
    #[n(2)]
    pub rtt_ms_x10: u16,
    /// 骨干抖动（毫秒 × 10）
    #[n(3)]
    pub jitter_ms_x10: u16,
    /// 骨干丢包率（百分比 × 100）
    #[n(4)]
    pub loss_pct_x100: u16,
    /// 骨干链路负载（百分比 × 100）
    #[n(5)]
    pub load_pct_x100: u16,
}

/// 联合求解器输出的最终中转拓扑
#[derive(Encode, Decode, Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub enum RelayRoute {
    /// 单跳中转：Host ↔ R* ↔ Controller
    #[n(0)]
    SingleHop {
        #[n(0)]
        relay_id: u16,
    },
    /// 两跳骨干（Argo 模式）：Host ↔ R_host ══(Backbone)══ R_ctrl ↔ Controller
    #[n(1)]
    BackboneTwoHop {
        #[n(0)]
        host_relay_id: u16,
        #[n(1)]
        ctrl_relay_id: u16,
    },
}

impl RelayRoute {
    pub const fn relay_for(self, role: Role) -> (u16, u16) {
        match (self, role) {
            (Self::SingleHop { relay_id }, _) => (relay_id, relay_id),
            (
                Self::BackboneTwoHop {
                    host_relay_id,
                    ctrl_relay_id,
                },
                Role::Host,
            ) => (host_relay_id, ctrl_relay_id),
            (
                Self::BackboneTwoHop {
                    host_relay_id,
                    ctrl_relay_id,
                },
                _,
            ) => (ctrl_relay_id, host_relay_id),
        }
    }
}

// ───────────────────────────── Ed25519 无状态中转票据 ─────────────────────────────

pub const TICKET_SIGNING_DOMAIN: &[u8] = b"airhand-relay-ticket-v1\0";
pub const DEFAULT_TICKET_TTL_SECS: u64 = 60;

/// 无状态中转准入票据负载（受控制面 Ed25519 签名保护）
#[derive(Encode, Decode, Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct RelayTicketPayload {
    #[n(0)]
    pub session_id: u64,
    /// 每次 Make-Before-Break 迁移严格递增，防止旧票据重放与跨代混淆
    #[n(1)]
    pub relay_epoch: u32,
    /// 本端应接入的边缘节点 ID
    #[n(2)]
    pub relay_id: u16,
    /// 对端接入的边缘节点 ID（单跳时等于 `relay_id`；两跳骨干时为对端边缘节点）
    #[n(3)]
    pub peer_relay_id: u16,
    /// 本端角色（Host / Controller）
    #[n(4)]
    pub role: Role,
    /// 边缘节点准入码率保护上限（kbps，0 表示不限）
    #[n(5)]
    pub max_kbps: u32,
    /// 票据过期时间戳（Unix 秒）
    #[n(6)]
    pub expires_unix_s: u64,
}

impl RelayTicketPayload {
    /// 生成确定性规范签名输入字节（固定大端布局 + 域分离前缀），跨语言/跨版本稳定无歧义
    pub fn signing_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(TICKET_SIGNING_DOMAIN.len() + 29);
        out.extend_from_slice(TICKET_SIGNING_DOMAIN);
        out.extend_from_slice(&self.session_id.to_be_bytes());
        out.extend_from_slice(&self.relay_epoch.to_be_bytes());
        out.extend_from_slice(&self.relay_id.to_be_bytes());
        out.extend_from_slice(&self.peer_relay_id.to_be_bytes());
        out.push(match self.role {
            Role::Host => 0,
            Role::Controller => 1,
            Role::Unknown(v) => v as u8,
        });
        out.extend_from_slice(&self.max_kbps.to_be_bytes());
        out.extend_from_slice(&self.expires_unix_s.to_be_bytes());
        out
    }
}

mod serde_sig64 {
    use serde::{Deserializer, Serializer, de};

    pub fn serialize<S: Serializer>(bytes: &[u8; 64], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_bytes(bytes)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<[u8; 64], D::Error> {
        struct Visitor;
        impl<'de> de::Visitor<'de> for Visitor {
            type Value = [u8; 64];
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a 64-byte Ed25519 signature")
            }
            fn visit_bytes<E: de::Error>(self, v: &[u8]) -> Result<Self::Value, E> {
                v.try_into()
                    .map_err(|_| E::invalid_length(v.len(), &self))
            }
            fn visit_seq<A: de::SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let mut out = [0u8; 64];
                for (i, slot) in out.iter_mut().enumerate() {
                    *slot = seq
                        .next_element()?
                        .ok_or_else(|| de::Error::invalid_length(i, &self))?;
                }
                Ok(out)
            }
        }
        d.deserialize_any(Visitor)
    }
}

/// 完整已签名票据（边缘中转本地验签，无需回源查库）
#[derive(Encode, Decode, Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct RelayTicket {
    #[n(0)]
    pub payload: RelayTicketPayload,
    #[cbor(n(1), with = "minicbor::bytes")]
    #[serde(with = "serde_sig64")]
    pub sig: [u8; 64],
}

// ───────────────────────────── 两跳骨干转发帧头 ─────────────────────────────

/// 骨干隧道单向流开头 13 字节：`session_id u64 LE | relay_epoch u32 LE | lane u8`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BackboneStreamHeader {
    pub session_id: u64,
    pub relay_epoch: u32,
    pub lane: u8,
}

impl BackboneStreamHeader {
    pub const LEN: usize = 13;

    pub fn encode(self) -> [u8; Self::LEN] {
        let mut out = [0u8; Self::LEN];
        out[0..8].copy_from_slice(&self.session_id.to_le_bytes());
        out[8..12].copy_from_slice(&self.relay_epoch.to_le_bytes());
        out[12] = self.lane;
        out
    }

    pub fn decode(b: &[u8; Self::LEN]) -> Self {
        Self {
            session_id: u64::from_le_bytes(b[0..8].try_into().unwrap()),
            relay_epoch: u32::from_le_bytes(b[8..12].try_into().unwrap()),
            lane: b[12],
        }
    }
}

/// 骨干数据报头：`relay_epoch u32 LE | 原会话数据报(9B header + payload)`
pub const BACKBONE_DGRAM_PREFIX: usize = 4;

// ───────────────────────────── 全局联合路由求解器 ─────────────────────────────

/// 路由求解权重与门控常量（对应第一性原理公式）
#[derive(Debug, Clone, Copy)]
pub struct SolverConfig {
    /// 抖动惩罚系数（默认 2.5）
    pub jitter_weight: f64,
    /// 丢包惩罚系数（默认 800.0，1% 丢包 = +8ms，10% 丢包 = +80ms）
    pub loss_weight: f64,
    /// 两跳骨干固有换乘开销（默认 10ms，防止与单跳打平时无意义多跳）
    pub two_hop_overhead_ms: f64,
    /// Power-of-Two-Choices 带宽加权随机平局窗口（毫秒，默认 8ms）
    pub p2c_tie_window_ms: f64,
    /// Make-Before-Break 热切换相对收益门槛（默认 0.78，即至少快 22%）
    pub migrate_ratio: f64,
    /// Make-Before-Break 热切换绝对收益门槛（默认 15ms）
    pub migrate_min_gain_ms: f64,
    /// 触发劣化逃生的单向/最大丢包率门槛（默认 4.0%）
    pub degraded_loss_pct: f64,
}

impl Default for SolverConfig {
    fn default() -> Self {
        Self {
            jitter_weight: 2.5,
            loss_weight: 800.0,
            two_hop_overhead_ms: 10.0,
            p2c_tie_window_ms: 8.0,
            migrate_ratio: 0.78,
            migrate_min_gain_ms: 15.0,
            degraded_loss_pct: 4.0,
        }
    }
}

/// 单条候选路由的评估结果
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScoredRoute {
    pub route: RelayRoute,
    /// 综合代价（等效毫秒，越小越优）
    pub score_ms: f64,
    /// 预计端到端往返延迟（毫秒）
    pub estimated_rtt_ms: f64,
    /// 瓶颈节点剩余带宽（Mbps），供 P2C 加权均衡使用
    pub headroom_mbps: f64,
}

/// 分段凸负载惩罚 $P_{\text{load}}$（毫秒）：
/// * `< 65%`：0 ms
/// * `65%..85%`：线性 0 → 40 ms
/// * `85%..95%`：陡峭 40 → 250 ms
/// * `>= 95%` 或 `draining`：`None`（禁止分配新会话）
pub fn load_penalty_ms(load_pct_x100: u16, draining: bool) -> Option<f64> {
    if draining {
        return None;
    }
    let pct = f64::from(load_pct_x100) / 100.0;
    if pct >= 95.0 {
        None
    } else if pct >= 85.0 {
        Some(40.0 + (pct - 85.0) * 21.0)
    } else if pct >= 65.0 {
        Some((pct - 65.0) * 2.0)
    } else {
        Some(0.0)
    }
}

/// 协议惩罚 $P_{\text{proto}}$（毫秒）
pub fn proto_penalty_ms(proto: ProbeProto) -> f64 {
    match proto {
        ProbeProto::UdpPlain => 0.0,
        ProbeProto::Udp443 => 2.0,
        ProbeProto::UdpMasked => 5.0,
        ProbeProto::TcpTls443 => 60.0,
        ProbeProto::Unknown(_) => 40.0,
    }
}

fn leg_cost(sample: &ProbeSample, cfg: &SolverConfig) -> f64 {
    let rtt = f64::from(sample.rtt_ms_x10) / 10.0;
    let jit = f64::from(sample.jitter_ms_x10) / 10.0;
    let loss_frac = f64::from(sample.loss_pct_x100) / 10_000.0;
    rtt + cfg.jitter_weight * jit + cfg.loss_weight * loss_frac + proto_penalty_ms(sample.proto)
}

fn effective_load(relay: &RelayDescriptor, sample: Option<&ProbeSample>) -> (u16, bool) {
    let sample_load = sample.map_or(0, |s| s.load_pct_x100);
    let draining = relay.draining || sample.is_some_and(|s| s.draining);
    (relay.load_pct_x100.max(sample_load), draining)
}

fn headroom_mbps(relay: &RelayDescriptor, load_pct_x100: u16) -> f64 {
    let cap = f64::from(relay.bandwidth_cap_mbps.max(10));
    let used_frac = (f64::from(load_pct_x100) / 10_000.0).clamp(0.0, 0.99);
    (cap * (1.0 - used_frac)).max(1.0)
}

/// 全局联合路由求解器：同时评估单跳与两跳骨干，输出排序后的候选集及 P2C 最终决策
pub struct RouteSolver {
    pub cfg: SolverConfig,
}

impl Default for RouteSolver {
    fn default() -> Self {
        Self {
            cfg: SolverConfig::default(),
        }
    }
}

impl RouteSolver {
    pub fn new(cfg: SolverConfig) -> Self {
        Self { cfg }
    }

    /// 列出所有可行路由（单跳 + 两跳骨干），按 `score_ms` 从低到高排序
    pub fn rank_routes(
        &self,
        relays: &[RelayDescriptor],
        backbone: &[BackboneEdge],
        host_vec: &ProbeVector,
        ctrl_vec: &ProbeVector,
    ) -> Vec<ScoredRoute> {
        use std::collections::HashMap;
        let relay_map: HashMap<u16, &RelayDescriptor> = relays.iter().map(|r| (r.id, r)).collect();
        let host_map: HashMap<u16, &ProbeSample> =
            host_vec.samples.iter().map(|s| (s.relay_id, s)).collect();
        let ctrl_map: HashMap<u16, &ProbeSample> =
            ctrl_vec.samples.iter().map(|s| (s.relay_id, s)).collect();

        let mut scored = Vec::new();

        // 1. 单跳候选：Host ↔ R_i ↔ Controller
        for relay in relays {
            let (Some(h), Some(c)) = (host_map.get(&relay.id), ctrl_map.get(&relay.id)) else {
                continue;
            };
            let (h_load, h_drain) = effective_load(relay, Some(h));
            let (c_load, c_drain) = effective_load(relay, Some(c));
            let load = h_load.max(c_load);
            let Some(p_load) = load_penalty_ms(load, h_drain || c_drain) else {
                continue;
            };
            let rtt_h = f64::from(h.rtt_ms_x10) / 10.0;
            let rtt_c = f64::from(c.rtt_ms_x10) / 10.0;
            let jit_h = f64::from(h.jitter_ms_x10) / 10.0;
            let jit_c = f64::from(c.jitter_ms_x10) / 10.0;
            let max_loss = f64::from(h.loss_pct_x100.max(c.loss_pct_x100)) / 10_000.0;
            let score = (rtt_h + rtt_c)
                + self.cfg.jitter_weight * (jit_h + jit_c)
                + self.cfg.loss_weight * max_loss
                + p_load
                + proto_penalty_ms(h.proto)
                + proto_penalty_ms(c.proto);
            scored.push(ScoredRoute {
                route: RelayRoute::SingleHop { relay_id: relay.id },
                score_ms: score,
                estimated_rtt_ms: rtt_h + rtt_c,
                headroom_mbps: headroom_mbps(relay, load),
            });
        }

        // 2. 两跳骨干候选（Argo 模式）：Host ↔ R_a ══(Backbone)══ R_b ↔ Controller
        for edge in backbone {
            if edge.from_relay == edge.to_relay {
                continue;
            }
            let (Some(&ra), Some(&rb)) = (
                relay_map.get(&edge.from_relay),
                relay_map.get(&edge.to_relay),
            ) else {
                continue;
            };
            if !ra.supports_backbone || !rb.supports_backbone {
                continue;
            }
            let (Some(h), Some(c)) = (host_map.get(&ra.id), ctrl_map.get(&rb.id)) else {
                continue;
            };
            let (la, da) = effective_load(ra, Some(h));
            let (lb, db) = effective_load(rb, Some(c));
            let (Some(pa), Some(pb), Some(pe)) = (
                load_penalty_ms(la, da),
                load_penalty_ms(lb, db),
                load_penalty_ms(edge.load_pct_x100, false),
            ) else {
                continue;
            };
            let b_rtt = f64::from(edge.rtt_ms_x10) / 10.0;
            let b_jit = f64::from(edge.jitter_ms_x10) / 10.0;
            let b_loss = f64::from(edge.loss_pct_x100) / 10_000.0;
            let b_cost = b_rtt + self.cfg.jitter_weight * b_jit + self.cfg.loss_weight * b_loss + pe;

            let score = leg_cost(h, &self.cfg)
                + b_cost
                + leg_cost(c, &self.cfg)
                + pa
                + pb
                + self.cfg.two_hop_overhead_ms;
            let est_rtt = (f64::from(h.rtt_ms_x10) + f64::from(c.rtt_ms_x10)) / 10.0 + b_rtt;
            let bottleneck = headroom_mbps(ra, la).min(headroom_mbps(rb, lb));
            scored.push(ScoredRoute {
                route: RelayRoute::BackboneTwoHop {
                    host_relay_id: ra.id,
                    ctrl_relay_id: rb.id,
                },
                score_ms: score,
                estimated_rtt_ms: est_rtt,
                headroom_mbps: bottleneck,
            });
        }

        // 3. 退化兜底：若任一端尚未上报探测向量，则按已有单端样本或节点健康度排序
        if scored.is_empty() {
            for relay in relays {
                let sample = host_map
                    .get(&relay.id)
                    .copied()
                    .or_else(|| ctrl_map.get(&relay.id).copied());
                let (load, draining) = effective_load(relay, sample);
                let Some(p_load) = load_penalty_ms(load, draining) else {
                    continue;
                };
                let base = sample.map_or(100.0, |s| leg_cost(s, &self.cfg));
                let est_rtt = sample.map_or(100.0, |s| f64::from(s.rtt_ms_x10) / 10.0);
                scored.push(ScoredRoute {
                    route: RelayRoute::SingleHop { relay_id: relay.id },
                    score_ms: base + p_load,
                    estimated_rtt_ms: est_rtt,
                    headroom_mbps: headroom_mbps(relay, load),
                });
            }
        }

        scored.sort_by(|a, b| a.score_ms.total_cmp(&b.score_ms));
        scored
    }

    /// 带 Power-of-Two-Choices 带宽余量均衡的最终路由选择（`random_unit` ∈ `[0.0, 1.0)`）
    pub fn pick_route(
        &self,
        relays: &[RelayDescriptor],
        backbone: &[BackboneEdge],
        host_vec: &ProbeVector,
        ctrl_vec: &ProbeVector,
        random_unit: f64,
    ) -> Option<ScoredRoute> {
        let ranked = self.rank_routes(relays, backbone, host_vec, ctrl_vec);
        let best = *ranked.first()?;
        if let Some(&second) = ranked.get(1)
            && (second.score_ms - best.score_ms) < self.cfg.p2c_tie_window_ms
        {
            let total = best.headroom_mbps + second.headroom_mbps;
            if total > 0.0 {
                let roll = random_unit.clamp(0.0, 0.999_999) * total;
                if roll >= best.headroom_mbps {
                    return Some(second);
                }
            }
        }
        Some(best)
    }

    /// 评估当前路由是否满足 Make-Before-Break 热切换条件
    pub fn evaluate_migration(
        &self,
        current: ScoredRoute,
        best_candidate: ScoredRoute,
        current_draining: bool,
        current_loss_pct: f64,
        consecutive_better_ticks: u8,
    ) -> Option<MigrateReason> {
        if current.route == best_candidate.route {
            return None;
        }
        if current_draining {
            return Some(MigrateReason::Draining);
        }
        if current_loss_pct >= self.cfg.degraded_loss_pct
            && best_candidate.score_ms < current.score_ms
        {
            return Some(MigrateReason::Degraded);
        }
        let gain = current.score_ms - best_candidate.score_ms;
        if best_candidate.score_ms < current.score_ms * self.cfg.migrate_ratio
            && gain >= self.cfg.migrate_min_gain_ms
            && consecutive_better_ticks >= 3
        {
            return Some(MigrateReason::BetterRoute);
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn relay(id: u16, name: &str, cap: u32, load_pct: u16, draining: bool, backbone: bool) -> RelayDescriptor {
        RelayDescriptor {
            id,
            name: name.into(),
            region: name.into(),
            addrs: vec![format!("203.0.113.{id}:4433")],
            cert_fp: [id as u8; 32],
            bandwidth_cap_mbps: cap,
            load_pct_x100: load_pct * 100,
            draining,
            supports_tcp443: true,
            supports_backbone: backbone,
        }
    }

    fn sample(relay_id: u16, rtt_ms: u16, jit_ms: u16, loss_pct_x100: u16, proto: ProbeProto) -> ProbeSample {
        ProbeSample {
            relay_id,
            rtt_ms_x10: rtt_ms * 10,
            jitter_ms_x10: jit_ms * 10,
            loss_pct_x100,
            proto,
            ipv6: false,
            load_pct_x100: 0,
            draining: false,
        }
    }

    #[test]
    fn probe_wire_roundtrip_is_orthogonal_to_quic_and_stun() {
        let req = RelayProbeReq {
            nonce: [1, 2, 3, 4, 5, 6, 7, 8],
            flags: PROBE_REQ_FLAG_IPV6 | PROBE_REQ_FLAG_PORT443,
        };
        let raw_req = encode_probe_req(&req);
        assert_eq!(raw_req[0] & 0xc0, 0); // 绝不与 QUIC 1-RTT (0x40..0x7f) 或 Long Header (>=0x80) 冲突
        assert_eq!(decode_probe_req(&raw_req), Some(req));
        assert!(!looks_like_probe_resp(&raw_req));

        let resp = RelayProbeResp {
            nonce: req.nonce,
            load_bps_pct_x100: 4250,
            cpu_pct_x100: 1800,
            active_sessions: 37,
            flags: PROBE_RESP_FLAG_HEALTHY | PROBE_RESP_FLAG_BACKBONE,
            relay_id: 7,
        };
        let raw_resp = encode_probe_resp(&resp);
        assert_eq!(decode_probe_resp(&raw_resp), Some(resp));
        assert!(resp.is_healthy());
        assert!(!resp.is_draining());
        assert!(resp.supports_backbone());
    }

    #[test]
    fn solver_picks_joint_optimal_over_single_side_closest() {
        let relays = vec![
            relay(1, "shanghai", 200, 20, false, false),
            relay(2, "beijing", 200, 20, false, false),
            relay(3, "hk", 200, 20, false, false),
        ];
        // Host 离上海最近(12ms)，Controller 离北京最近(10ms)；联合总延迟北京(35+10=45ms) 胜过上海(12+40=52ms)
        let host = ProbeVector {
            measured_at_unix_ms: 1000,
            samples: vec![
                sample(1, 12, 1, 0, ProbeProto::UdpPlain),
                sample(2, 35, 1, 0, ProbeProto::UdpPlain),
                sample(3, 45, 2, 0, ProbeProto::UdpPlain),
            ],
        };
        let ctrl = ProbeVector {
            measured_at_unix_ms: 1000,
            samples: vec![
                sample(1, 40, 1, 0, ProbeProto::UdpPlain),
                sample(2, 10, 1, 0, ProbeProto::UdpPlain),
                sample(3, 85, 2, 0, ProbeProto::UdpPlain),
            ],
        };
        let solver = RouteSolver::default();
        let ranked = solver.rank_routes(&relays, &[], &host, &ctrl);
        assert_eq!(ranked[0].route, RelayRoute::SingleHop { relay_id: 2 });
        assert!(ranked[0].score_ms < ranked[1].score_ms);
    }

    #[test]
    fn solver_picks_two_hop_argo_backbone_under_cross_border_loss() {
        let relays = vec![
            relay(1, "shanghai", 500, 15, false, true),
            relay(2, "us-west", 500, 15, false, true),
        ];
        // 晚高峰跨境公网直连丢包严重（12% / 15%），各自到就近边缘均为 0% 丢包
        let host = ProbeVector {
            measured_at_unix_ms: 1000,
            samples: vec![
                sample(1, 15, 1, 0, ProbeProto::UdpPlain),
                sample(2, 220, 15, 1200, ProbeProto::UdpPlain),
            ],
        };
        let ctrl = ProbeVector {
            measured_at_unix_ms: 1000,
            samples: vec![
                sample(1, 230, 18, 1500, ProbeProto::UdpPlain),
                sample(2, 20, 1, 0, ProbeProto::UdpPlain),
            ],
        };
        // 上海 <-> 美西有优质 CN2/IPLC 骨干（145ms, 1ms 抖动, 0.1% 丢包）
        let backbone = vec![BackboneEdge {
            from_relay: 1,
            to_relay: 2,
            rtt_ms_x10: 1450,
            jitter_ms_x10: 10,
            loss_pct_x100: 10,
            load_pct_x100: 2500,
        }];
        let solver = RouteSolver::default();
        let best = solver.pick_route(&relays, &backbone, &host, &ctrl, 0.1).unwrap();
        assert_eq!(
            best.route,
            RelayRoute::BackboneTwoHop {
                host_relay_id: 1,
                ctrl_relay_id: 2
            }
        );
    }

    #[test]
    fn solver_skips_draining_and_overloaded_nodes_and_applies_p2c() {
        let relays = vec![
            relay(1, "hot", 100, 96, false, false),
            relay(2, "draining", 100, 10, true, false),
            relay(3, "small-free", 50, 10, false, false),
            relay(4, "big-free", 500, 10, false, false),
        ];
        let host = ProbeVector {
            measured_at_unix_ms: 1000,
            samples: vec![
                sample(1, 5, 0, 0, ProbeProto::UdpPlain),
                sample(2, 5, 0, 0, ProbeProto::UdpPlain),
                sample(3, 20, 1, 0, ProbeProto::UdpPlain),
                sample(4, 22, 1, 0, ProbeProto::UdpPlain),
            ],
        };
        let ctrl = ProbeVector {
            measured_at_unix_ms: 1000,
            samples: vec![
                sample(1, 5, 0, 0, ProbeProto::UdpPlain),
                sample(2, 5, 0, 0, ProbeProto::UdpPlain),
                sample(3, 20, 1, 0, ProbeProto::UdpPlain),
                sample(4, 22, 1, 0, ProbeProto::UdpPlain),
            ],
        };
        let solver = RouteSolver::default();
        let ranked = solver.rank_routes(&relays, &[], &host, &ctrl);
        assert_eq!(ranked.len(), 2); // 节点 1（过载）与节点 2（排空）均被剔除
        assert_eq!(ranked[0].route, RelayRoute::SingleHop { relay_id: 3 });
        assert_eq!(ranked[1].route, RelayRoute::SingleHop { relay_id: 4 });

        // 分差 4ms < 8ms 触发 P2C：高随机数偏向余量 10 倍大的节点 4
        let picked_low = solver.pick_route(&relays, &[], &host, &ctrl, 0.01).unwrap();
        let picked_high = solver.pick_route(&relays, &[], &host, &ctrl, 0.85).unwrap();
        assert_eq!(picked_low.route, RelayRoute::SingleHop { relay_id: 3 });
        assert_eq!(picked_high.route, RelayRoute::SingleHop { relay_id: 4 });
    }

    #[test]
    fn migration_hysteresis_blocks_jitter_and_triggers_on_drain_or_sustained_gain() {
        let solver = RouteSolver::default();
        let cur = ScoredRoute {
            route: RelayRoute::SingleHop { relay_id: 1 },
            score_ms: 100.0,
            estimated_rtt_ms: 100.0,
            headroom_mbps: 100.0,
        };
        let slightly_better = ScoredRoute {
            route: RelayRoute::SingleHop { relay_id: 2 },
            score_ms: 90.0,
            estimated_rtt_ms: 90.0,
            headroom_mbps: 100.0,
        };
        let much_better = ScoredRoute {
            route: RelayRoute::SingleHop { relay_id: 2 },
            score_ms: 60.0,
            estimated_rtt_ms: 60.0,
            headroom_mbps: 100.0,
        };
        // 小波动绝不迁移
        assert_eq!(solver.evaluate_migration(cur, slightly_better, false, 0.0, 5), None);
        // 显著更优但未满 3 轮不迁移
        assert_eq!(solver.evaluate_migration(cur, much_better, false, 0.0, 2), None);
        // 连续 3 轮达标 -> 触发 BetterRoute
        assert_eq!(
            solver.evaluate_migration(cur, much_better, false, 0.0, 3),
            Some(MigrateReason::BetterRoute)
        );
        // 排空状态立刻迁移（无需等 3 轮）
        assert_eq!(
            solver.evaluate_migration(cur, slightly_better, true, 0.0, 0),
            Some(MigrateReason::Draining)
        );
        // 丢包劣化立刻迁移
        assert_eq!(
            solver.evaluate_migration(cur, slightly_better, false, 5.2, 0),
            Some(MigrateReason::Degraded)
        );
    }

    #[test]
    fn ticket_signing_bytes_are_deterministic_and_cbor_roundtrips() {
        let ticket = RelayTicket {
            payload: RelayTicketPayload {
                session_id: 42,
                relay_epoch: 3,
                relay_id: 1,
                peer_relay_id: 2,
                role: Role::Host,
                max_kbps: 20_000,
                expires_unix_s: 1_900_000_000,
            },
            sig: [0xab; 64],
        };
        let bytes = minicbor::to_vec(&ticket).unwrap();
        let decoded: RelayTicket = minicbor::decode(&bytes).unwrap();
        assert_eq!(decoded, ticket);
        assert_eq!(decoded.payload.signing_bytes(), ticket.payload.signing_bytes());
    }
}
