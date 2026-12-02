//! 纯 Rust $\mathrm{GF}(2^8)$ 系统型 Cauchy Reed-Solomon 前向纠错（FEC）编解码器与视频分片重组器。
//!
//! * 零外部 GPL 依赖（100% MIT 净室实现）；
//! * 预计算 64 KiB $\mathrm{GF}(2^8)$ 乘法查表，无丢包时零矩阵运算，丢包 $\le m$ 片时 0 RTT 原地恢复整帧；
//! * 支持大关键帧多块分片（每块最多 [`MAX_DATA_SHARDS`] 片）与动态冗余率自适应。

use std::collections::{BTreeMap, VecDeque};
use std::time::{Duration, Instant};

use airhand_proto::datagram::FecHeader;

/// 每块最多的数据分片数（48 × 1100 B ≈ 52.8 KB；大关键帧自动拆为多个块并行恢复）
pub const MAX_DATA_SHARDS: usize = 48;
/// 每块最多的校验分片数
pub const MAX_PARITY_SHARDS: usize = 24;

// ───────────────────────────── GF(2^8) 有限域查表 (poly = 0x11d) ─────────────────────────────

struct Gf256 {
    exp: [u8; 512],
    log: [u8; 256],
    mul: [[u8; 256]; 256],
    inv: [u8; 256],
}

static GF: std::sync::LazyLock<Gf256> = std::sync::LazyLock::new(|| {
    let mut exp = [0u8; 512];
    let mut log = [0u8; 256];
    let mut x = 1u16;
    for i in 0..255 {
        exp[i] = x as u8;
        exp[i + 255] = x as u8;
        log[x as usize] = i as u8;
        x <<= 1;
        if x & 0x100 != 0 {
            x ^= 0x11d;
        }
    }
    let mut mul = [[0u8; 256]; 256];
    let mut inv = [0u8; 256];
    for a in 1..256 {
        inv[a] = exp[255 - log[a] as usize];
        for b in 1..256 {
            mul[a][b] = exp[log[a] as usize + log[b] as usize];
        }
    }
    Gf256 { exp, log, mul, inv }
});

#[inline]
fn gf_mul_slice_add(dst: &mut [u8], src: &[u8], coeff: u8) {
    if coeff == 0 {
        return;
    }
    if coeff == 1 {
        for (d, s) in dst.iter_mut().zip(src.iter()) {
            *d ^= *s;
        }
        return;
    }
    let row = &GF.mul[coeff as usize];
    for (d, s) in dst.iter_mut().zip(src.iter()) {
        *d ^= row[*s as usize];
    }
}

/// Cauchy 生成矩阵第 `p` 个校验行（`0 <= p < m`）、第 `j` 列（`0 <= j < k`）系数：
/// $M_{p,j} = 1 / ((k + p) \oplus j)$，保证任意 $k \times k$ 子矩阵可逆。
#[inline]
fn cauchy_coeff(k: usize, p: usize, j: usize) -> u8 {
    let denom = ((k + p) ^ j) as u8;
    GF.inv[denom as usize]
}

/// 根据帧大小、是否关键帧、当前原始丢包率以及单包有效载荷上限计算 `(data_shards, parity_shards)`。
pub fn plan_block_shards(
    block_len: usize,
    shard_payload: usize,
    is_key: bool,
    raw_loss: f64,
) -> (u8, u8) {
    let k = block_len.div_ceil(shard_payload.max(1)).clamp(1, MAX_DATA_SHARDS);
    let ratio = if is_key {
        (raw_loss * 2.5 + 0.25).clamp(0.25, 0.45)
    } else if raw_loss > 0.002 {
        (raw_loss * 2.5 + 0.12).clamp(0.12, 0.35)
    } else {
        0.10
    };
    let m = ((k as f64 * ratio).ceil() as usize).clamp(1, MAX_PARITY_SHARDS);
    (k as u8, m as u8)
}

/// 将一块原始数据编码为 `k + m` 个等长分片（前 `k` 个为数据分片，后 `m` 个为校验分片）。
pub fn encode_block(data: &[u8], k: usize, m: usize) -> Vec<Vec<u8>> {
    debug_assert!(k >= 1 && k <= MAX_DATA_SHARDS && m <= MAX_PARITY_SHARDS);
    let shard_len = data.len().div_ceil(k).max(1);
    let mut shards = Vec::with_capacity(k + m);
    for i in 0..k {
        let start = i * shard_len;
        let end = (start + shard_len).min(data.len());
        let mut s = vec![0u8; shard_len];
        if start < data.len() {
            s[..end - start].copy_from_slice(&data[start..end]);
        }
        shards.push(s);
    }
    let _ = (&GF.exp, &GF.log); // ensure lazy init
    for p in 0..m {
        let mut parity = vec![0u8; shard_len];
        for j in 0..k {
            let c = cauchy_coeff(k, p, j);
            gf_mul_slice_add(&mut parity, &shards[j], c);
        }
        shards.push(parity);
    }
    shards
}

/// 从任意收到的 `k` 个以上分片恢复原始数据块（截断至 `orig_len`）。
pub fn decode_block(shards: &[Option<Vec<u8>>], k: usize, orig_len: usize) -> Option<Vec<u8>> {
    if shards.len() < k || k == 0 {
        return None;
    }
    // 快路径：所有数据分片均已收到，零矩阵计算直接拼接
    if shards[..k].iter().all(Option::is_some) {
        let mut out = Vec::with_capacity(orig_len);
        for s in &shards[..k] {
            let slice = s.as_ref().unwrap();
            let take = slice.len().min(orig_len.saturating_sub(out.len()));
            out.extend_from_slice(&slice[..take]);
        }
        return Some(out);
    }

    // 收集前 k 个已到达的分片行号与内容
    let mut rows: Vec<(usize, &[u8])> = Vec::with_capacity(k);
    let mut shard_len = 0usize;
    for (idx, slot) in shards.iter().enumerate() {
        if let Some(buf) = slot {
            if shard_len == 0 {
                shard_len = buf.len();
            } else if buf.len() != shard_len {
                return None;
            }
            rows.push((idx, buf.as_slice()));
            if rows.len() == k {
                break;
            }
        }
    }
    if rows.len() < k || shard_len == 0 {
        return None;
    }

    // 构造增广矩阵 [A | I] 并做高斯消元求 A^-1
    let mut mat = vec![vec![0u8; 2 * k]; k];
    for (r, &(row_idx, _)) in rows.iter().enumerate() {
        if row_idx < k {
            mat[r][row_idx] = 1;
        } else {
            let p = row_idx - k;
            for j in 0..k {
                mat[r][j] = cauchy_coeff(k, p, j);
            }
        }
        mat[r][k + r] = 1;
    }

    for col in 0..k {
        let mut pivot = col;
        while pivot < k && mat[pivot][col] == 0 {
            pivot += 1;
        }
        if pivot == k {
            return None;
        }
        if pivot != col {
            mat.swap(pivot, col);
        }
        let inv = GF.inv[mat[col][col] as usize];
        if inv != 1 {
            let row_slice = &GF.mul[inv as usize];
            for v in &mut mat[col][col..2 * k] {
                *v = row_slice[*v as usize];
            }
        }
        let pivot_row = mat[col].clone();
        for (r, row) in mat.iter_mut().enumerate() {
            if r == col {
                continue;
            }
            let factor = row[col];
            if factor != 0 {
                gf_mul_slice_add(&mut row[col..2 * k], &pivot_row[col..2 * k], factor);
            }
        }
    }

    // 按需只还原缺失的数据分片，已收到的数据分片直接复用
    let mut recovered: Vec<Vec<u8>> = Vec::with_capacity(k);
    for i in 0..k {
        if let Some(existing) = &shards[i] {
            recovered.push(existing.clone());
        } else {
            let mut out_shard = vec![0u8; shard_len];
            for (r, &(_, src)) in rows.iter().enumerate() {
                gf_mul_slice_add(&mut out_shard, src, mat[i][k + r]);
            }
            recovered.push(out_shard);
        }
    }

    let mut out = Vec::with_capacity(orig_len);
    for s in recovered {
        let take = s.len().min(orig_len.saturating_sub(out.len()));
        out.extend_from_slice(&s[..take]);
    }
    Some(out)
}

// ───────────────────────────── 视频帧 FEC 重组器 ─────────────────────────────

struct BlockCollector {
    k: u8,
    orig_len: usize,
    shards: Vec<Option<Vec<u8>>>,
    received: usize,
    decoded: Option<Vec<u8>>,
}

struct FrameCollector {
    total_blocks: u8,
    first_arrived_us: u64,
    first_at: Instant,
    blocks: Vec<Option<BlockCollector>>,
    completed_blocks: u8,
}

/// 控制端 FEC 视频分片重组器（按 `(stream, seq)` 收集，凑齐立即 0-RTT 还原整帧）。
pub struct FecReceiver {
    frames: BTreeMap<(u8, u32), FrameCollector>,
    completed_order: VecDeque<(u8, u32)>,
    total_shards_rx: u64,
    fec_recovered_blocks: u64,
    dropped_frames: u64,
}

impl Default for FecReceiver {
    fn default() -> Self {
        Self {
            frames: BTreeMap::new(),
            completed_order: VecDeque::new(),
            total_shards_rx: 0,
            fec_recovered_blocks: 0,
            dropped_frames: 0,
        }
    }
}

pub struct FecStatsSnapshot {
    pub total_shards: u64,
    pub recovered_blocks: u64,
    pub dropped_frames: u64,
}

impl FecReceiver {
    /// 投递一个解封后的 `datagram::VIDEO_FEC` 负载（以 `FecHeader` 开头）。
    /// 若整帧所有块均已凑齐，返回 `(stream, seq, first_arrived_us, assembled_frame_bytes)`。
    pub fn push(&mut self, payload: &[u8], now_us: u64) -> Option<(u8, u32, u64, Vec<u8>)> {
        let hdr = FecHeader::decode(payload)?;
        let shard_data = payload.get(FecHeader::LEN..)?;
        if shard_data.is_empty() {
            return None;
        }
        self.total_shards_rx += 1;
        let now = Instant::now();
        self.evict_stale(now);

        let key = (hdr.stream, hdr.seq);
        if self.completed_order.contains(&key) {
            return None;
        }
        let frame = self.frames.entry(key).or_insert_with(|| FrameCollector {
            total_blocks: hdr.total_blocks,
            first_arrived_us: now_us,
            first_at: now,
            blocks: (0..hdr.total_blocks).map(|_| None).collect(),
            completed_blocks: 0,
        });
        if hdr.block as usize >= frame.blocks.len() {
            return None;
        }
        let block_slot = &mut frame.blocks[hdr.block as usize];
        let total_n = hdr.data_shards as usize + hdr.parity_shards as usize;
        let blk = block_slot.get_or_insert_with(|| BlockCollector {
            k: hdr.data_shards,
            orig_len: hdr.orig_block_len as usize,
            shards: vec![None; total_n],
            received: 0,
            decoded: None,
        });
        if blk.decoded.is_some() {
            return None;
        }
        let idx = hdr.shard_idx as usize;
        if idx >= blk.shards.len() || blk.shards[idx].is_some() {
            return None;
        }
        blk.shards[idx] = Some(shard_data.to_vec());
        blk.received += 1;

        if blk.received >= blk.k as usize {
            let had_loss = blk.shards[..blk.k as usize].iter().any(Option::is_none);
            if let Some(decoded) = decode_block(&blk.shards, blk.k as usize, blk.orig_len) {
                if had_loss {
                    self.fec_recovered_blocks += 1;
                }
                blk.decoded = Some(decoded);
                blk.shards.clear();
                frame.completed_blocks += 1;
            }
        }

        if frame.completed_blocks == frame.total_blocks {
            let done = self.frames.remove(&key)?;
            let total_len: usize = done
                .blocks
                .iter()
                .filter_map(|b| b.as_ref().and_then(|x| x.decoded.as_ref()).map(Vec::len))
                .sum();
            let mut out = Vec::with_capacity(total_len);
            for b in done.blocks {
                if let Some(mut bc) = b
                    && let Some(data) = bc.decoded.take()
                {
                    out.extend_from_slice(&data);
                }
            }
            self.completed_order.push_back(key);
            if self.completed_order.len() > 256 {
                self.completed_order.pop_front();
            }
            return Some((hdr.stream, hdr.seq, done.first_arrived_us, out));
        }
        None
    }

    fn evict_stale(&mut self, now: Instant) {
        const TTL: Duration = Duration::from_millis(400);
        let before = self.frames.len();
        self.frames
            .retain(|_, f| now.saturating_duration_since(f.first_at) < TTL);
        let dropped = before.saturating_sub(self.frames.len());
        self.dropped_frames += dropped as u64;
    }

    pub fn stats(&self) -> FecStatsSnapshot {
        FecStatsSnapshot {
            total_shards: self.total_shards_rx,
            recovered_blocks: self.fec_recovered_blocks,
            dropped_frames: self.dropped_frames,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rs_recovers_missing_data_and_parity_shards() {
        let payload: Vec<u8> = (0..12_345).map(|i| (i * 31 + 7) as u8).collect();
        let (k, m) = (12, 4);
        let shards = encode_block(&payload, k, m);
        assert_eq!(shards.len(), k + m);

        // 丢掉 4 个分片（包含数据分片 0, 5, 11 和校验分片 13）
        let mut rx: Vec<Option<Vec<u8>>> = shards.into_iter().map(Some).collect();
        rx[0] = None;
        rx[5] = None;
        rx[11] = None;
        rx[13] = None;

        let recovered = decode_block(&rx, k, payload.len()).expect("must recover with k shards");
        assert_eq!(recovered, payload);
    }

    #[test]
    fn fec_receiver_reassembles_multi_block_frame_with_loss() {
        let frame: Vec<u8> = (0..90_000).map(|i| (i % 251) as u8).collect();
        let chunk_size = 40_000;
        let blocks: Vec<&[u8]> = frame.chunks(chunk_size).collect();
        let total_blocks = blocks.len() as u8;
        let mut rx = FecReceiver::default();
        let mut assembled = None;

        for (b_idx, blk) in blocks.iter().enumerate() {
            let (k, m) = plan_block_shards(blk.len(), 1000, true, 0.02);
            let shards = encode_block(blk, k as usize, m as usize);
            for (s_idx, s) in shards.into_iter().enumerate() {
                // 故意丢掉每块的第 0、第 2 片
                if s_idx == 0 || s_idx == 2 {
                    continue;
                }
                let hdr = FecHeader {
                    stream: 0,
                    seq: 7,
                    block: b_idx as u8,
                    total_blocks,
                    shard_idx: s_idx as u8,
                    data_shards: k,
                    parity_shards: m,
                    orig_block_len: blk.len() as u32,
                };
                let mut pkt = Vec::with_capacity(FecHeader::LEN + s.len());
                pkt.extend_from_slice(&hdr.encode());
                pkt.extend_from_slice(&s);
                if let Some(res) = rx.push(&pkt, 12345) {
                    assembled = Some(res);
                }
            }
        }

        let (stream, seq, arrived, got) = assembled.expect("frame must assemble");
        assert_eq!((stream, seq, arrived), (0, 7, 12345));
        assert_eq!(got, frame);
        assert!(rx.stats().recovered_blocks >= total_blocks as u64);
    }
}
