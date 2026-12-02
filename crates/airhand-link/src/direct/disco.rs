//! 零依赖、抗 DPI、端到端认证的 P2P Disco Ping / Pong 双向探测协议。
//!
//! 解决传统盲发 4 字节打洞包的三大根本缺陷（对标 Tailscale Disco + WebRTC ICE 连通性检查）：
//! 1. **抗校园网 DPI**：线上首字节严格落在 `0x20..=0x3f`（Fixed Bit = 0，不是 QUIC Long Header `0x80..0xff`，
//!    也不与 STUN `0x00..0x03` / `obfs` `0x40..0x7f` / QUIC 1-RTT `0x40..0x7f` 冲突），
//!    全包高熵随机掩码、无任何固定魔数；旧版 `quinn` 收到也会静默丢弃且绝不回 Stateless Reset；
//! 2. **Peer-Reflexive（`prflx`）实时地址学习**：任一端从任意未预料到的 NAT 映射端口（例如对称 NAT / 多 IP 池）
//!    收到合法 Disco Ping 后，立即向该真实来源 `src_addr` 回传 Disco Pong 并上报，双方立刻发现并锁定真实洞口；
//! 3. **双向洞口确认 + 伪装能力协商**：收到 Disco Pong 即 100% 证明 `(local_socket ↔ peer_addr)` 双向 UDP 洞口已开，
//!    同时协商 `FLAG_SUPPORTS_MASK`，零延迟在已打通的洞口上直接发起伪装 QUIC 握手。

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use rand::RngCore;
use sha2::{Digest, Sha256};

/// 线上封装头部长度：4 字节随机 nonce（首字节 `0x20..=0x3f`）+ 6 字节快筛标签
const WIRE_HEADER: usize = 10;
/// 明文核心长度：1B kind + 1B flags + 16B session_mac + 8B tx_id
const CORE_LEN: usize = 26;
/// 最小合法原生 Disco 线上包长（Ping 无地址后缀 = 36 字节）
pub const MIN_WIRE_LEN: usize = WIRE_HEADER + CORE_LEN;
/// 最大合法原生 Disco 线上包长（IPv6 Pong = 10 + 26 + 1 + 16 + 2 = 55 字节）
pub const MAX_WIRE_LEN: usize = WIRE_HEADER + CORE_LEN + 19;

/// RFC 5389 STUN 伪装封装参数（与 WebRTC ICE 连通性检查线上格式完全一致）
const STUN_HEADER_LEN: usize = 20;
const STUN_MAGIC_COOKIE: [u8; 4] = [0x21, 0x12, 0xa4, 0x42];
/// Comprehension-optional 自定义属性（RFC 5389 §15：0x8000–0xFFFF）承载认证 Disco 载荷
const STUN_ATTR_DISCO: u16 = 0x8050;
pub const MIN_STUN_WIRE_LEN: usize = STUN_HEADER_LEN + 4 + MIN_WIRE_LEN;
pub const MAX_STUN_WIRE_LEN: usize = STUN_HEADER_LEN + 4 + ((MAX_WIRE_LEN + 3) & !3);

const WIRE_TAG_KEY: u64 = 0x7d3e_941b_2c6a_f085;
const WIRE_STREAM_KEY: u64 = 0xc491_3b7e_8052_d6a3;
const MAC_DOMAIN: &[u8] = b"airhand-disco-v1";

const KIND_PING: u8 = 1;
const KIND_PONG: u8 = 2;

const FLAG_FROM_HOST: u8 = 1 << 0;
const FLAG_SUPPORTS_MASK: u8 = 1 << 1;
const FLAG_AUX_SOCKET: u8 = 1 << 2;

const ADDR_NONE: u8 = 0;
const ADDR_V4: u8 = 4;
const ADDR_V6: u8 = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DiscoKind {
    Ping,
    Pong,
}

/// 线上承载格式：原生高熵帧（`0x20..=0x3f`）或 RFC 5389 STUN 伪装帧（与 WebRTC ICE 同构）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WireFormat {
    Native,
    Stun,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DecodedDisco {
    pub kind: DiscoKind,
    pub wire_format: WireFormat,
    pub from_host: bool,
    pub supports_mask: bool,
    pub from_aux: bool,
    pub mac: [u8; 16],
    pub tx_id: [u8; 8],
    pub observed: Option<SocketAddr>,
}

/// 经 `PunchSocket` 校验并上报给 `host::establish` / `controller::connect` 的实时双向探测事件
#[derive(Debug, Clone)]
pub(crate) enum DiscoEvent {
    /// 收到对端发来的 Disco Ping（`PunchSocket` 已原地秒回 Pong）
    Ping {
        from: SocketAddr,
        supports_mask: bool,
        from_aux: bool,
    },
    /// 收到对端回传的 Disco Pong（双向洞口已 100% 确认打开）
    Pong {
        from: SocketAddr,
        observed: Option<SocketAddr>,
        supports_mask: bool,
        from_aux: bool,
    },
}

#[inline]
fn mix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

#[inline]
fn wire_tag(nonce: [u8; 4]) -> [u8; 6] {
    let h = mix64(WIRE_TAG_KEY ^ u32::from_le_bytes(nonce) as u64).to_le_bytes();
    [h[0], h[1], h[2], h[3], h[4], h[5]]
}

#[inline]
fn xor_stream(nonce: [u8; 4], data: &mut [u8]) {
    let base = WIRE_STREAM_KEY ^ ((u32::from_le_bytes(nonce) as u64) << 32);
    for (idx, chunk) in data.chunks_mut(8).enumerate() {
        let ks = mix64(base ^ idx as u64).to_le_bytes();
        for (b, k) in chunk.iter_mut().zip(ks.iter()) {
            *b ^= *k;
        }
    }
}

fn next_nonce() -> [u8; 4] {
    let mut nonce = [0u8; 4];
    rand::rng().fill_bytes(&mut nonce);
    // 首字节强制落在 0x20..=0x3f（bit7=0, bit6=0, bit5=1）：
    // - 非 QUIC Long Header (0x80..0xff) → 规避校园网 QUIC Initial DPI
    // - 非 QUIC Short Header (0x40..0x7f) → 热路径 1-RTT 媒体包 1 条指令跳过，旧版 quinn 静默忽略且不回 Stateless Reset
    // - 非 STUN (0x00..0x03) → 零冲突
    nonce[0] = 0x20 | (nonce[0] & 0x1f);
    nonce
}

pub(crate) fn random_tx_id() -> [u8; 8] {
    let mut id = [0u8; 8];
    rand::rng().fill_bytes(&mut id);
    id
}

fn compute_mac(
    host_cert: &[u8; 32],
    round: u32,
    kind: u8,
    flags: u8,
    tx_id: &[u8; 8],
) -> [u8; 16] {
    let mut h = Sha256::new();
    h.update(MAC_DOMAIN);
    h.update(host_cert);
    h.update(round.to_be_bytes());
    h.update([kind, flags]);
    h.update(tx_id);
    let digest = h.finalize();
    let mut out = [0u8; 16];
    out.copy_from_slice(&digest[..16]);
    out
}

/// 构造一帧抗 DPI 掩码后的原生 Disco Ping（36 字节）
pub(crate) fn encode_ping(
    host_cert: &[u8; 32],
    round: u32,
    from_host: bool,
    from_aux: bool,
    tx_id: [u8; 8],
) -> Vec<u8> {
    encode_frame(
        host_cert,
        round,
        KIND_PING,
        from_host,
        true,
        from_aux,
        tx_id,
        None,
    )
}

/// 构造一帧 RFC 5389 STUN Binding Request 封装的 Disco Ping（60 字节，与 WebRTC ICE 连通性检查同构）
pub(crate) fn encode_stun_ping(
    host_cert: &[u8; 32],
    round: u32,
    from_host: bool,
    from_aux: bool,
    tx_id: [u8; 8],
) -> Vec<u8> {
    let inner = encode_ping(host_cert, round, from_host, from_aux, tx_id);
    wrap_stun(0x0001, &tx_id, &inner)
}

/// 构造一帧抗 DPI 掩码后的原生 Disco Pong（43 字节 IPv4 / 55 字节 IPv6）
pub(crate) fn encode_pong(
    host_cert: &[u8; 32],
    round: u32,
    from_host: bool,
    from_aux: bool,
    tx_id: [u8; 8],
    observed: Option<SocketAddr>,
) -> Vec<u8> {
    encode_frame(
        host_cert,
        round,
        KIND_PONG,
        from_host,
        true,
        from_aux,
        tx_id,
        observed,
    )
}

/// 构造一帧 RFC 5389 STUN Binding Response 封装的 Disco Pong
pub(crate) fn encode_stun_pong(
    host_cert: &[u8; 32],
    round: u32,
    from_host: bool,
    from_aux: bool,
    tx_id: [u8; 8],
    observed: Option<SocketAddr>,
) -> Vec<u8> {
    let inner = encode_pong(host_cert, round, from_host, from_aux, tx_id, observed);
    wrap_stun(0x0101, &tx_id, &inner)
}

/// 按指定线上格式构造 Disco Pong（回包始终匹配收到 Ping 的穿透格式）
#[allow(clippy::too_many_arguments)]
pub(crate) fn encode_pong_with_format(
    format: WireFormat,
    host_cert: &[u8; 32],
    round: u32,
    from_host: bool,
    from_aux: bool,
    tx_id: [u8; 8],
    observed: Option<SocketAddr>,
) -> Vec<u8> {
    match format {
        WireFormat::Native => encode_pong(host_cert, round, from_host, from_aux, tx_id, observed),
        WireFormat::Stun => {
            encode_stun_pong(host_cert, round, from_host, from_aux, tx_id, observed)
        }
    }
}

fn wrap_stun(msg_type: u16, tx_id: &[u8; 8], inner: &[u8]) -> Vec<u8> {
    let padded_len = (inner.len() + 3) & !3;
    let msg_len = (4 + padded_len) as u16;
    let mut stun_tx = [0u8; 12];
    stun_tx[..8].copy_from_slice(tx_id);
    rand::rng().fill_bytes(&mut stun_tx[8..]);

    let mut out = Vec::with_capacity(STUN_HEADER_LEN + msg_len as usize);
    out.extend_from_slice(&msg_type.to_be_bytes());
    out.extend_from_slice(&msg_len.to_be_bytes());
    out.extend_from_slice(&STUN_MAGIC_COOKIE);
    out.extend_from_slice(&stun_tx);
    out.extend_from_slice(&STUN_ATTR_DISCO.to_be_bytes());
    out.extend_from_slice(&(inner.len() as u16).to_be_bytes());
    out.extend_from_slice(inner);
    out.resize(STUN_HEADER_LEN + msg_len as usize, 0);
    out
}

#[allow(clippy::too_many_arguments)]
fn encode_frame(
    host_cert: &[u8; 32],
    round: u32,
    kind: u8,
    from_host: bool,
    supports_mask: bool,
    from_aux: bool,
    tx_id: [u8; 8],
    observed: Option<SocketAddr>,
) -> Vec<u8> {
    let mut flags = 0u8;
    if from_host {
        flags |= FLAG_FROM_HOST;
    }
    if supports_mask {
        flags |= FLAG_SUPPORTS_MASK;
    }
    if from_aux {
        flags |= FLAG_AUX_SOCKET;
    }
    let mac = compute_mac(host_cert, round, kind, flags, &tx_id);
    let nonce = next_nonce();
    let tag = wire_tag(nonce);

    let mut out = Vec::with_capacity(MAX_WIRE_LEN);
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&tag);
    out.push(kind);
    out.push(flags);
    out.extend_from_slice(&mac);
    out.extend_from_slice(&tx_id);

    if let Some(addr) = observed.map(crate::obfs::canonical_addr) {
        match addr {
            SocketAddr::V4(v4) => {
                out.push(ADDR_V4);
                out.extend_from_slice(&v4.ip().octets());
                out.extend_from_slice(&v4.port().to_be_bytes());
            }
            SocketAddr::V6(v6) => {
                out.push(ADDR_V6);
                out.extend_from_slice(&v6.ip().octets());
                out.extend_from_slice(&v6.port().to_be_bytes());
            }
        }
    } else if kind == KIND_PONG {
        out.push(ADDR_NONE);
    }

    xor_stream(nonce, &mut out[WIRE_HEADER..]);
    out
}

/// 极速判断一个 UDP 载荷是否可能是 Disco 帧（原生 `0x20..=0x3f` 或 STUN 伪装 `0x00/0x01 0x01`）；
/// 对所有 QUIC 1-RTT (`0x40..0x7f`) / Long Header (`0x80..0xff`) 包 0 开销返回 false。
#[inline]
pub(crate) fn looks_like_disco(pkt: &[u8]) -> bool {
    if pkt.is_empty() {
        return false;
    }
    let b0 = pkt[0];
    if (b0 & 0xe0) == 0x20 {
        return (MIN_WIRE_LEN..=MAX_WIRE_LEN).contains(&pkt.len());
    }
    if (b0 == 0x00 || b0 == 0x01) && (MIN_STUN_WIRE_LEN..=MAX_STUN_WIRE_LEN).contains(&pkt.len()) {
        return pkt[1] == 0x01 && pkt[4..8] == STUN_MAGIC_COOKIE;
    }
    false
}

/// 校验外层快筛标签并解开 Disco 载荷（同时支持原生格式与 RFC 5389 STUN 伪装格式）；非 Disco 包在纳秒级返回 `None`
pub(crate) fn try_decode(pkt: &[u8]) -> Option<DecodedDisco> {
    if !looks_like_disco(pkt) {
        return None;
    }
    if (pkt[0] & 0xe0) == 0x20 {
        return decode_native(pkt, WireFormat::Native);
    }
    decode_stun(pkt)
}

fn decode_stun(pkt: &[u8]) -> Option<DecodedDisco> {
    if pkt.len() < MIN_STUN_WIRE_LEN || pkt[1] != 0x01 || pkt[4..8] != STUN_MAGIC_COOKIE {
        return None;
    }
    let msg_len = u16::from_be_bytes([pkt[2], pkt[3]]) as usize;
    let end = STUN_HEADER_LEN.checked_add(msg_len)?;
    if end > pkt.len() {
        return None;
    }
    let mut offset = STUN_HEADER_LEN;
    while offset + 4 <= end {
        let attr_type = u16::from_be_bytes([pkt[offset], pkt[offset + 1]]);
        let attr_len = u16::from_be_bytes([pkt[offset + 2], pkt[offset + 3]]) as usize;
        let val_start = offset + 4;
        let val_end = val_start.checked_add(attr_len)?;
        if val_end > end {
            return None;
        }
        if attr_type == STUN_ATTR_DISCO {
            return decode_native(&pkt[val_start..val_end], WireFormat::Stun);
        }
        let padded = (attr_len + 3) & !3;
        offset = val_start.checked_add(padded)?;
    }
    None
}

fn decode_native(pkt: &[u8], wire_format: WireFormat) -> Option<DecodedDisco> {
    if !(MIN_WIRE_LEN..=MAX_WIRE_LEN).contains(&pkt.len()) || (pkt[0] & 0xe0) != 0x20 {
        return None;
    }
    let nonce = [pkt[0], pkt[1], pkt[2], pkt[3]];
    if pkt[4..WIRE_HEADER] != wire_tag(nonce) {
        return None;
    }
    let mut plain = [0u8; MAX_WIRE_LEN - WIRE_HEADER];
    let payload_len = pkt.len() - WIRE_HEADER;
    plain[..payload_len].copy_from_slice(&pkt[WIRE_HEADER..]);
    xor_stream(nonce, &mut plain[..payload_len]);

    let kind = match plain[0] {
        KIND_PING => DiscoKind::Ping,
        KIND_PONG => DiscoKind::Pong,
        _ => return None,
    };
    let flags = plain[1];
    let mut mac = [0u8; 16];
    mac.copy_from_slice(&plain[2..18]);
    let mut tx_id = [0u8; 8];
    tx_id.copy_from_slice(&plain[18..26]);

    let observed = if payload_len == CORE_LEN {
        None
    } else {
        let rest = &plain[CORE_LEN..payload_len];
        match rest[0] {
            ADDR_NONE if rest.len() == 1 => None,
            ADDR_V4 if rest.len() == 7 => {
                let ip = Ipv4Addr::new(rest[1], rest[2], rest[3], rest[4]);
                let port = u16::from_be_bytes([rest[5], rest[6]]);
                (port != 0).then_some(SocketAddr::new(IpAddr::V4(ip), port))
            }
            ADDR_V6 if rest.len() == 19 => {
                let mut octets = [0u8; 16];
                octets.copy_from_slice(&rest[1..17]);
                let port = u16::from_be_bytes([rest[17], rest[18]]);
                (port != 0).then_some(SocketAddr::new(IpAddr::V6(Ipv6Addr::from(octets)), port))
            }
            _ => return None,
        }
    };

    Some(DecodedDisco {
        kind,
        wire_format,
        from_host: (flags & FLAG_FROM_HOST) != 0,
        supports_mask: (flags & FLAG_SUPPORTS_MASK) != 0,
        from_aux: (flags & FLAG_AUX_SOCKET) != 0,
        mac,
        tx_id,
        observed,
    })
}

impl DecodedDisco {
    /// 校验该 Disco 帧是否属于指定 `(host_cert, round)` 且来自对端方向（防止自发自收反射）
    pub(crate) fn verify(&self, host_cert: &[u8; 32], round: u32, local_is_host: bool) -> bool {
        if self.from_host == local_is_host {
            return false;
        }
        let kind = match self.kind {
            DiscoKind::Ping => KIND_PING,
            DiscoKind::Pong => KIND_PONG,
        };
        let mut flags = 0u8;
        if self.from_host {
            flags |= FLAG_FROM_HOST;
        }
        if self.supports_mask {
            flags |= FLAG_SUPPORTS_MASK;
        }
        if self.from_aux {
            flags |= FLAG_AUX_SOCKET;
        }
        let expected = compute_mac(host_cert, round, kind, flags, &self.tx_id);
        // 常量时间异或比较
        let mut diff = 0u8;
        for (a, b) in self.mac.iter().zip(expected.iter()) {
            diff |= a ^ b;
        }
        diff == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ping_and_pong_roundtrip_and_hide_signature() {
        let cert = [0x42u8; 32];
        let tx = [1, 2, 3, 4, 5, 6, 7, 8];

        let ping = encode_ping(&cert, 1, false, false, tx);
        assert_eq!(ping.len(), MIN_WIRE_LEN);
        assert_eq!(ping[0] & 0xe0, 0x20);
        assert!(!crate::obfs::is_long_header(&ping));
        assert!(crate::obfs::unmask_in_place(&mut ping.clone()).is_none());

        let decoded = try_decode(&ping).expect("valid ping");
        assert_eq!(decoded.kind, DiscoKind::Ping);
        assert_eq!(decoded.wire_format, WireFormat::Native);
        assert!(!decoded.from_host);
        assert!(decoded.supports_mask);
        assert!(!decoded.from_aux);
        assert_eq!(decoded.tx_id, tx);
        assert_eq!(decoded.observed, None);
        assert!(decoded.verify(&cert, 1, true));
        // 拒绝同向反射、错误轮次与错误证书
        assert!(!decoded.verify(&cert, 1, false));
        assert!(!decoded.verify(&cert, 2, true));
        assert!(!decoded.verify(&[0x99u8; 32], 1, true));

        let obs_v4: SocketAddr = "198.51.100.7:41234".parse().unwrap();
        let pong4 = encode_pong(&cert, 1, true, true, tx, Some(obs_v4));
        assert_eq!(pong4[0] & 0xe0, 0x20);
        let d4 = try_decode(&pong4).expect("valid v4 pong");
        assert_eq!(d4.kind, DiscoKind::Pong);
        assert_eq!(d4.wire_format, WireFormat::Native);
        assert!(d4.from_host);
        assert!(d4.from_aux);
        assert_eq!(d4.observed, Some(obs_v4));
        assert!(d4.verify(&cert, 1, false));

        let obs_v6: SocketAddr = "[2001:db8::9]:55000".parse().unwrap();
        let pong6 = encode_pong(&cert, 3, true, false, tx, Some(obs_v6));
        let d6 = try_decode(&pong6).expect("valid v6 pong");
        assert_eq!(d6.observed, Some(obs_v6));
        assert!(d6.verify(&cert, 3, false));
    }

    #[test]
    fn stun_framed_disco_roundtrip_looks_like_rfc5389_stun() {
        let cert = [0x7au8; 32];
        let tx = [9, 8, 7, 6, 5, 4, 3, 2];

        let sping = encode_stun_ping(&cert, 2, false, false, tx);
        assert_eq!(&sping[0..2], &[0x00, 0x01]);
        assert_eq!(&sping[4..8], &STUN_MAGIC_COOKIE);
        assert_eq!(sping.len() % 4, 0);
        assert!(crate::direct::stun::parse_binding_response(&sping).is_none());

        let d = try_decode(&sping).expect("valid stun ping");
        assert_eq!(d.kind, DiscoKind::Ping);
        assert_eq!(d.wire_format, WireFormat::Stun);
        assert!(d.verify(&cert, 2, true));

        let obs: SocketAddr = "203.0.113.5:51234".parse().unwrap();
        let spong = encode_stun_pong(&cert, 2, true, true, tx, Some(obs));
        assert_eq!(&spong[0..2], &[0x01, 0x01]);
        assert_eq!(&spong[4..8], &STUN_MAGIC_COOKIE);
        assert_eq!(spong.len() % 4, 0);
        // 公网 STUN 响应解析器不会把我们的 Disco Pong 当成普通 XOR-MAPPED 响应误消费
        assert!(crate::direct::stun::parse_binding_response(&spong).is_none());

        let dp = try_decode(&spong).expect("valid stun pong");
        assert_eq!(dp.kind, DiscoKind::Pong);
        assert_eq!(dp.wire_format, WireFormat::Stun);
        assert!(dp.from_host);
        assert!(dp.from_aux);
        assert_eq!(dp.observed, Some(obs));
        assert!(dp.verify(&cert, 2, false));
    }

    #[test]
    fn never_collides_with_quic_or_stun() {
        let quic_short = [0x45u8; 40];
        let quic_long = [0xc3u8; 40];
        let mut plain_stun = vec![0x01, 0x01, 0x00, 0x0c, 0x21, 0x12, 0xa4, 0x42];
        plain_stun.extend_from_slice(&[0x11u8; 56]);
        assert!(try_decode(&quic_short).is_none());
        assert!(try_decode(&quic_long).is_none());
        assert!(try_decode(&plain_stun).is_none());
    }
}
