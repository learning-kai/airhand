//! 零依赖 RFC 5389 双栈 STUN 探测与 NAT 穿透候选预测。
//!
//! 复用连中转的同一个 QUIC UDP socket（[`Punch`]）向国内双栈 STUN 发送 20 字节 Binding Request：
//! * 绕开 Android 11+ SELinux 禁止 `getifaddrs` 的限制，直接获取公网 IPv6 与精确 NAT 映射；
//! * 绕开电脑海外代理/TUN 分流污染，通过国内多线 STUN 拿回真实宽带/蜂窝出口；
//! * 数学识别顺序对称型 NAT（同 IP 递增端口）与校园/企业多出口 IP 池 NAT（同端口多 IP），
//!   自动合成少量低优先级预测候选，提高对端端口受限 NAT（NAT3）的放行概率。

use std::collections::{BTreeMap, BTreeSet};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;

use quinn::Endpoint;
use rand::RngCore;
use tokio::task::JoinSet;
use tracing::debug;

use super::socket::Punch;
use super::{canonical, usable_ip};

const MAGIC_COOKIE: [u8; 4] = [0x21, 0x12, 0xa4, 0x42];

/// 实测可用的国内双栈 + 多线 + 443 端口穿透 STUN（IPv4/IPv6 自动双栈探测）
const STUN_SERVERS: &[(&str, u16)] = &[
    ("stun.hitv.com", 3478),          // 电信双栈 IPv4 + IPv6（实测 ~23ms）
    ("stun.douyucdn.cn", 18000),      // 多线 IPv4（实测 ~19ms）
    ("stun.chat.bilibili.com", 3478), // 国内多线 IPv4（实测 ~22ms）
    ("stun.cloudflare.com", 3478),    // 全球双栈 IPv4 + IPv6
    ("stun.nextcloud.com", 443),      // 双栈 UDP 443 端口（穿透拦截 3478 的校园网防火墙）
];

const DNS_TIMEOUT: Duration = Duration::from_millis(800);
const PROBE_TIMEOUT: Duration = Duration::from_millis(1000);
const RETRANSMIT_AT: Duration = Duration::from_millis(250);
/// 收到足够多的 IPv4 反射后，若本机支持双栈但尚未收到 IPv6 反射，最多再额外等这么久（免去纯 IPv4 网络每次白等 1s）
const EARLY_EXIT_V6_GRACE: Duration = Duration::from_millis(280);

const MAX_PORT_PREDICTIONS: usize = 8;
const MAX_POOL_PREDICTIONS: usize = 12;

#[derive(Debug, Default, Clone)]
pub(super) struct ProbeResult {
    /// STUN 反射出的公网 IPv6 地址（无 NAT，直连首选）
    pub public_v6: Vec<SocketAddr>,
    /// STUN 反射出的真实外网 IPv4 地址
    pub public_v4: Vec<SocketAddr>,
    /// 基于顺序对称 NAT / 多出口 IP 池预测出的额外 IPv4 候选
    pub predicted_v4: Vec<SocketAddr>,
    /// 检测到非顺序随机对称型 NAT（同 IP 跨目标映射端口跳跃 > 16）：可提前触发 Birthday Paradox 多端口打洞
    pub hard_symmetric: bool,
}

/// 构造 20 字节 RFC 5389 STUN Binding Request
pub(super) fn build_binding_request(tx_id: [u8; 12]) -> [u8; 20] {
    let mut pkt = [0u8; 20];
    pkt[0] = 0x00;
    pkt[1] = 0x01; // Binding Request
    pkt[2] = 0x00;
    pkt[3] = 0x00; // Message Length = 0
    pkt[4..8].copy_from_slice(&MAGIC_COOKIE);
    pkt[8..20].copy_from_slice(&tx_id);
    pkt
}

/// 解析 RFC 5389 Binding Success Response，提取 `(tx_id, mapped_addr)`（支持 IPv4 和 IPv6）
pub(super) fn parse_binding_response(pkt: &[u8]) -> Option<([u8; 12], SocketAddr)> {
    if pkt.len() < 20 {
        return None;
    }
    // 0x0101 = Binding Success Response
    if pkt[0] != 0x01 || pkt[1] != 0x01 || pkt[4..8] != MAGIC_COOKIE {
        return None;
    }
    let msg_len = u16::from_be_bytes([pkt[2], pkt[3]]) as usize;
    let end = (20 + msg_len).min(pkt.len());
    let mut tx_id = [0u8; 12];
    tx_id.copy_from_slice(&pkt[8..20]);

    let mut mapped: Option<SocketAddr> = None;
    let mut offset = 20usize;
    while offset + 4 <= end {
        let attr_type = u16::from_be_bytes([pkt[offset], pkt[offset + 1]]);
        let attr_len = u16::from_be_bytes([pkt[offset + 2], pkt[offset + 3]]) as usize;
        let val_start = offset + 4;
        let val_end = val_start.saturating_add(attr_len);
        if val_end > end {
            break;
        }
        let val = &pkt[val_start..val_end];

        if attr_type == 0x0020 {
            // XOR-MAPPED-ADDRESS（首选）
            if let Some(addr) = decode_xor_mapped(val, &tx_id) {
                return Some((tx_id, addr));
            }
        } else if attr_type == 0x0001 && mapped.is_none() {
            // MAPPED-ADDRESS（兼容回退）
            mapped = decode_plain_mapped(val);
        }

        // 属性按 4 字节对齐
        let padded = (attr_len + 3) & !3;
        offset = val_start.saturating_add(padded);
    }

    mapped.map(|addr| (tx_id, addr))
}

fn decode_xor_mapped(val: &[u8], tx_id: &[u8; 12]) -> Option<SocketAddr> {
    if val.len() < 8 {
        return None;
    }
    let family = val[1];
    let xport = u16::from_be_bytes([val[2], val[3]]) ^ 0x2112;
    if xport == 0 {
        return None;
    }
    match family {
        0x01 => {
            let ip = Ipv4Addr::new(
                val[4] ^ MAGIC_COOKIE[0],
                val[5] ^ MAGIC_COOKIE[1],
                val[6] ^ MAGIC_COOKIE[2],
                val[7] ^ MAGIC_COOKIE[3],
            );
            Some(SocketAddr::new(IpAddr::V4(ip), xport))
        }
        0x02 if val.len() >= 20 => {
            let mut mask = [0u8; 16];
            mask[0..4].copy_from_slice(&MAGIC_COOKIE);
            mask[4..16].copy_from_slice(tx_id);
            let mut octets = [0u8; 16];
            for i in 0..16 {
                octets[i] = val[4 + i] ^ mask[i];
            }
            Some(SocketAddr::new(IpAddr::V6(Ipv6Addr::from(octets)), xport))
        }
        _ => None,
    }
}

fn decode_plain_mapped(val: &[u8]) -> Option<SocketAddr> {
    if val.len() < 8 {
        return None;
    }
    let family = val[1];
    let port = u16::from_be_bytes([val[2], val[3]]);
    if port == 0 {
        return None;
    }
    match family {
        0x01 => Some(SocketAddr::new(
            IpAddr::V4(Ipv4Addr::new(val[4], val[5], val[6], val[7])),
            port,
        )),
        0x02 if val.len() >= 20 => {
            let mut octets = [0u8; 16];
            octets.copy_from_slice(&val[4..20]);
            Some(SocketAddr::new(IpAddr::V6(Ipv6Addr::from(octets)), port))
        }
        _ => None,
    }
}

/// 通过连中转的同一个 QUIC UDP socket 并行执行双栈 STUN 探测并预测 NAT 候选
pub(super) async fn probe(
    punch: &Punch,
    endpoint: &Endpoint,
    observed: SocketAddr,
) -> ProbeResult {
    let allow_v6 = endpoint
        .local_addr()
        .map(|a| a.is_ipv6())
        .unwrap_or(false);

    // 1. 并行解析所有国内双栈 STUN（限时 800ms，解析出一个 IPv4 和一个 IPv6 即可）
    let mut dns_tasks = JoinSet::new();
    for &(host, port) in STUN_SERVERS {
        dns_tasks.spawn(async move {
            let res = tokio::time::timeout(DNS_TIMEOUT, tokio::net::lookup_host((host, port)))
                .await
                .ok()
                .and_then(|r| r.ok());
            let mut v4 = None;
            let mut v6 = None;
            if let Some(iter) = res {
                for addr in iter {
                    let a = canonical(addr);
                    if a.is_ipv4() && v4.is_none() {
                        v4 = Some(a);
                    } else if a.is_ipv6() && v6.is_none() {
                        v6 = Some(a);
                    }
                    if v4.is_some() && v6.is_some() {
                        break;
                    }
                }
            }
            (v4, v6)
        });
    }

    let mut targets = Vec::new();
    let mut has_v6_target = false;
    while let Some(Ok((v4, v6))) = dns_tasks.join_next().await {
        if let Some(a) = v4
            && !targets.contains(&a)
        {
            targets.push(a);
        }
        if allow_v6
            && let Some(a) = v6
            && !targets.contains(&a)
        {
            has_v6_target = true;
            targets.push(a);
        }
    }

    if targets.is_empty() {
        return ProbeResult::default();
    }

    // 2. 并行从同一 QUIC socket 发 STUN Binding Request，收集反射地址（集齐关键结果后提前返回，不白等慢节点超时）
    let mut probe_tasks = JoinSet::new();
    for target in targets {
        let punch = punch.clone();
        probe_tasks.spawn(async move {
            let mut tx_id = [0u8; 12];
            rand::rng().fill_bytes(&mut tx_id);
            let req = build_binding_request(tx_id);
            let mut rx = punch.register_stun(tx_id);

            punch.send_raw(target, &req);
            let got = tokio::select! {
                res = &mut rx => res.ok(),
                _ = tokio::time::sleep(RETRANSMIT_AT) => {
                    punch.send_raw(target, &req);
                    tokio::time::timeout(PROBE_TIMEOUT.saturating_sub(RETRANSMIT_AT), rx)
                        .await
                        .ok()
                        .and_then(|r| r.ok())
                }
            };
            punch.unregister_stun(&tx_id);
            got.map(canonical)
        });
    }

    let mut mapped = Vec::new();
    let mut v4_hits = 0usize;
    let mut v6_hits = 0usize;
    let mut early_deadline: Option<tokio::time::Instant> = None;
    let hard_deadline = tokio::time::Instant::now() + PROBE_TIMEOUT + Duration::from_millis(120);

    loop {
        let stop_at = early_deadline.map_or(hard_deadline, |e| e.min(hard_deadline));
        let next = tokio::time::timeout_at(stop_at, probe_tasks.join_next()).await;
        let Ok(Some(res)) = next else {
            break;
        };
        if let Ok(Some(addr)) = res
            && usable_ip(addr.ip())
            && addr.port() != 0
        {
            match addr {
                SocketAddr::V4(_) if is_public_v4(addr.ip()) => v4_hits += 1,
                SocketAddr::V6(v6) if is_global_v6(*v6.ip()) => v6_hits += 1,
                _ => {}
            }
            mapped.push(addr);
            if v4_hits >= 2 {
                if !has_v6_target || v6_hits >= 1 {
                    break;
                }
                if early_deadline.is_none() {
                    early_deadline = Some(tokio::time::Instant::now() + EARLY_EXIT_V6_GRACE);
                }
            }
        }
    }
    probe_tasks.abort_all();

    let result = classify_and_predict(&mapped, canonical(observed));
    debug!(
        v6 = ?result.public_v6,
        v4 = ?result.public_v4,
        predicted = ?result.predicted_v4,
        hard_symmetric = result.hard_symmetric,
        "STUN dual-stack probe finished"
    );
    result
}

/// 根据 STUN 反射结果 + 中转观察地址，拆出公网 IPv6 / IPv4 并计算对称 NAT / 多 IP 池预测候选
pub(super) fn classify_and_predict(mapped: &[SocketAddr], observed: SocketAddr) -> ProbeResult {
    let mut out = ProbeResult::default();
    let mut v6_seen = BTreeSet::new();
    let mut v4_seen = BTreeSet::new();

    for &addr in mapped {
        match addr {
            SocketAddr::V6(v6) if is_global_v6(*v6.ip()) && v6_seen.insert(addr) => {
                out.public_v6.push(addr);
            }
            SocketAddr::V4(_) if is_public_v4(addr.ip()) && v4_seen.insert(addr) => {
                out.public_v4.push(addr);
            }
            _ => {}
        }
    }

    // 把中转服务器看到的 IPv4 也纳入 NAT 规律分析（相当于多一个独立目标观测点！）
    let mut all_v4 = out.public_v4.clone();
    if observed.is_ipv4() && is_public_v4(observed.ip()) && !all_v4.contains(&observed) {
        all_v4.push(observed);
    }

    // 分析 1：同 IP 多端口 → 顺序对称型 NAT 端口步长预测
    let mut ports_by_ip: BTreeMap<Ipv4Addr, BTreeSet<u16>> = BTreeMap::new();
    // 分析 2：同端口多 IP → 校园/企业多出口 IP 池 NAT 邻近地址预测
    let mut ips_by_port: BTreeMap<u16, BTreeSet<Ipv4Addr>> = BTreeMap::new();

    for addr in &all_v4 {
        if let SocketAddr::V4(v4) = addr {
            ports_by_ip.entry(*v4.ip()).or_default().insert(v4.port());
            ips_by_port.entry(v4.port()).or_default().insert(*v4.ip());
        }
    }

    let mut predicted = Vec::new();
    let mut pred_seen: BTreeSet<SocketAddr> = all_v4.iter().copied().collect();

    // 1) 顺序对称型 NAT 步长预测
    for (ip, ports) in &ports_by_ip {
        if ports.len() < 2 {
            continue;
        }
        let sorted: Vec<u16> = ports.iter().copied().collect();
        let min_diff = sorted
            .windows(2)
            .filter_map(|w| w[1].checked_sub(w[0]).filter(|&d| d > 0))
            .min()
            .unwrap_or(1);

        if (1..=16).contains(&min_diff) {
            let min_p = *sorted.first().unwrap();
            let max_p = *sorted.last().unwrap();
            let guesses = [
                max_p.checked_add(min_diff),
                max_p.checked_add(min_diff.saturating_mul(2)),
                max_p.checked_add(1),
                max_p.checked_add(2),
                max_p.checked_add(3),
                max_p.checked_add(4),
                min_p.checked_sub(min_diff),
                min_p.checked_sub(1),
            ];
            let mut added = 0usize;
            for p in guesses.into_iter().flatten() {
                if added >= MAX_PORT_PREDICTIONS {
                    break;
                }
                if p < 1024 {
                    continue;
                }
                let cand = SocketAddr::new(IpAddr::V4(*ip), p);
                if pred_seen.insert(cand) {
                    predicted.push(cand);
                    added += 1;
                }
            }
        } else if min_diff > 16 {
            out.hard_symmetric = true;
        }
    }

    // 2) 多出口 IP 池 NAT（固定端口、邻近 /28 出口 IP 轮换）预测
    let mut pool_added = 0usize;
    for (&port, ips) in &ips_by_port {
        if ips.len() < 2 || pool_added >= MAX_POOL_PREDICTIONS {
            continue;
        }
        let mut by_slash24: BTreeMap<[u8; 3], Vec<u8>> = BTreeMap::new();
        for ip in ips {
            let o = ip.octets();
            by_slash24.entry([o[0], o[1], o[2]]).or_default().push(o[3]);
        }
        for (prefix, mut lasts) in by_slash24 {
            lasts.sort_unstable();
            let lo = lasts[0].saturating_sub(2).max(1);
            let hi = lasts[lasts.len() - 1].saturating_add(3).min(254);
            for oct in lo..=hi {
                if pool_added >= MAX_POOL_PREDICTIONS {
                    break;
                }
                let ip = Ipv4Addr::new(prefix[0], prefix[1], prefix[2], oct);
                let cand = SocketAddr::new(IpAddr::V4(ip), port);
                if pred_seen.insert(cand) {
                    predicted.push(cand);
                    pool_added += 1;
                }
            }
        }
    }

    out.predicted_v4 = predicted;
    out
}

pub(super) fn is_global_v6(ip: Ipv6Addr) -> bool {
    let seg0 = ip.segments()[0];
    // 2000::/3 全球单播公网 IPv6
    (seg0 & 0xe000) == 0x2000
}

pub(super) fn is_public_v4(ip: IpAddr) -> bool {
    let IpAddr::V4(v4) = ip else { return false };
    let o = v4.octets();
    !(v4.is_private()
        || v4.is_loopback()
        || v4.is_link_local()
        || v4.is_broadcast()
        || v4.is_multicast()
        || v4.is_unspecified()
        || (o[0] == 100 && (64..=127).contains(&o[1])))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ipv4_and_ipv6_xor_mapped_responses() {
        let tx = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12];
        // IPv4: 203.0.113.48:1555 (RFC 5737 TEST-NET-3)
        let port: u16 = 1555;
        let xport = (port ^ 0x2112).to_be_bytes();
        let ip = [203u8, 0, 113, 48];
        let mut pkt = vec![0x01, 0x01, 0x00, 0x0c, 0x21, 0x12, 0xa4, 0x42];
        pkt.extend_from_slice(&tx);
        pkt.extend_from_slice(&[0x00, 0x20, 0x00, 0x08, 0x00, 0x01, xport[0], xport[1]]);
        for i in 0..4 {
            pkt.push(ip[i] ^ MAGIC_COOKIE[i]);
        }
        let (got_tx, got_addr) = parse_binding_response(&pkt).expect("valid v4 stun");
        assert_eq!(got_tx, tx);
        assert_eq!(got_addr, "203.0.113.48:1555".parse::<SocketAddr>().unwrap());

        // IPv6: [2001:db8:8a28:1416:f9a9:ec36:284e:ced0]:52866 (RFC 3849)
        let v6: Ipv6Addr = "2001:db8:8a28:1416:f9a9:ec36:284e:ced0".parse().unwrap();
        let port6: u16 = 52866;
        let xport6 = (port6 ^ 0x2112).to_be_bytes();
        let mut mask = [0u8; 16];
        mask[0..4].copy_from_slice(&MAGIC_COOKIE);
        mask[4..16].copy_from_slice(&tx);
        let mut pkt6 = vec![0x01, 0x01, 0x00, 0x18, 0x21, 0x12, 0xa4, 0x42];
        pkt6.extend_from_slice(&tx);
        pkt6.extend_from_slice(&[0x00, 0x20, 0x00, 0x14, 0x00, 0x02, xport6[0], xport6[1]]);
        let v6_oct = v6.octets();
        for i in 0..16 {
            pkt6.push(v6_oct[i] ^ mask[i]);
        }
        let (got_tx6, got_addr6) = parse_binding_response(&pkt6).expect("valid v6 stun");
        assert_eq!(got_tx6, tx);
        assert_eq!(
            got_addr6,
            "[2001:db8:8a28:1416:f9a9:ec36:284e:ced0]:52866"
                .parse::<SocketAddr>()
                .unwrap()
        );
    }

    #[test]
    fn predicts_sequential_symmetric_nat_and_multi_ip_pool() {
        // Sequential symmetric NAT: ports 40100, 40102 (+2 stride)
        let mapped = vec![
            "198.51.100.34:40100".parse().unwrap(),
            "198.51.100.34:40102".parse().unwrap(),
        ];
        let res = classify_and_predict(&mapped, "198.51.100.34:40100".parse().unwrap());
        assert!(res.predicted_v4.contains(&"198.51.100.34:40104".parse().unwrap()));
        assert!(res.predicted_v4.contains(&"198.51.100.34:40106".parse().unwrap()));

        // Multi-IP NAT pool: same port 5712 across 192.0.2.3/.5 + 203.0.113.42
        let pool = vec![
            "192.0.2.3:5712".parse().unwrap(),
            "192.0.2.5:5712".parse().unwrap(),
            "203.0.113.42:5712".parse().unwrap(),
        ];
        let res2 = classify_and_predict(&pool, "203.0.113.42:5712".parse().unwrap());
        assert!(res2.predicted_v4.contains(&"192.0.2.4:5712".parse().unwrap()));
        assert!(res2.predicted_v4.contains(&"203.0.113.43:5712".parse().unwrap()));
        assert!(!res2.hard_symmetric);

        // Random Hard Symmetric NAT4: non-sequential large port jumps (33587 vs 51922)
        let hard = vec![
            "198.51.100.9:33587".parse().unwrap(),
            "198.51.100.9:51922".parse().unwrap(),
        ];
        let res3 = classify_and_predict(&hard, "198.51.100.9:41877".parse().unwrap());
        assert!(res3.hard_symmetric);
    }
}
