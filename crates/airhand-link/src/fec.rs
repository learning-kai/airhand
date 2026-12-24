//! 视频 `datagram::VIDEO_FEC`（kind = 3）纯 Rust Clean-Room MIT Reed-Solomon 前向纠错引擎（阶段 3）。
//!
//! * 在有限域 $\mathrm{GF}(2^8)$（本原多项式 `0x11D`）上使用系统型 **Cauchy 矩阵**编码；
//! * 任意 $k \le 48$ 数据片、$m \le 24$ 校验片，只要收到任意 $k$ 片即可在亚毫秒内 0 RTT 原地恢复整块数据；
//! * 大关键帧自动拆分为多个独立 FEC 块（每块最多 48 数据片），无单帧大小上限；
//! * 接收端维护原始分片丢包率（`raw_shards_recv` / `raw_shards_lost`）与 FEC 零重传恢复帧数（`fec_recovered`），
//!   并结合自适应超时及时通知 `Lost` 走 LTR 恢复。

use std::collections::BTreeMap;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use airhand_proto::fec_dgram::{
    FecShardHeader, HEADER_LEN, MAX_DATA_SHARDS, MAX_PARITY_SHARDS,
};

// ───────────────────────────── GF(2^8) 查表 ─────────────────────────────

const POLY: u16 = 0x11D;

struct GfTables {
    exp: [u8; 512],
    log: [u8; 256],
    mul: Box<[[u8; 256]; 256]>,
}

static GF: LazyLock<GfTables> = LazyLock::new(|| {
    let mut exp = [0u8; 512];
    let mut log = [0u8; 256];
    let mut x: u16 = 1;
    for i in 0..255 {
        exp[i] = x as u8;
        exp[i + 255] = x as u8;
        log[x as usize] = i as u8;
        x <<= 1;
        if x & 0x100 != 0 {
            x ^= POLY;
        }
    }
    exp[510] = exp[0];
    exp[511] = exp[1];

    let mut mul = Box::new([[0u8; 256]; 256]);
    for a in 1..256 {
        let la = log[a] as usize;
        for b in 1..256 {
            mul[a][b] = exp[la + log[b] as usize];
        }
    }
    GfTables { exp, log, mul }
});

#[inline(always)]
fn gf_mul(a: u8, b: u8) -> u8 {
    GF.mul[a as usize][b as usize]
}

#[inline(always)]
fn gf_inv(a: u8) -> u8 {
    debug_assert_ne!(a, 0);
    let idx = 255 - GF.log[a as usize] as usize;
    GF.exp[idx]
}

/// `dst[i] ^= gf_mul(src[i], coef)` —— 热循环按 8 字节展开便于编译器向量化
#[inline]
fn gf_mul_add_slice(dst: &mut [u8], src: &[u8], coef: u8) {
    debug_assert_eq!(dst.len(), src.len());
    if coef == 0 {
        return;
    }
    if coef == 1 {
        for (d, &s) in dst.iter_mut().zip(src.iter()) {
            *d ^= s;
        }
        return;
    }
    let row = &GF.mul[coef as usize];
    let mut d_chunks = dst.chunks_exact_mut(8);
    let mut s_chunks = src.chunks_exact(8);
    for (dc, sc) in d_chunks.by_ref().zip(s_chunks.by_ref()) {
        dc[0] ^= row[sc[0] as usize];
        dc[1] ^= row[sc[1] as usize];
        dc[2] ^= row[sc[2] as usize];
        dc[3] ^= row[sc[3] as usize];
        dc[4] ^= row[sc[4] as usize];
        dc[5] ^= row[sc[5] as usize];
        dc[6] ^= row[sc[6] as usize];
        dc[7] ^= row[sc[7] as usize];
    }
    for (d, &s) in d_chunks
        .into_remainder()
        .iter_mut()
        .zip(s_chunks.remainder().iter())
    {
        *d ^= row[s as usize];
    }
}

/// 系统型 Cauchy 编码矩阵的第 `parity_row` 行（$0 \le p < m$）、第 `col` 列（$0 \le c < k$）：
/// $C_{p,c} = \frac{1}{(k + p) \oplus c}$，由于 $k + p \ge k > c$，分母恒不为 0 且所有子方阵均满秩可逆。
#[inline(always)]
fn cauchy_entry(k: usize, parity_row: usize, col: usize) -> u8 {
    let denom = ((k + parity_row) ^ col) as u8;
    gf_inv(denom)
}

/// 对一个连续数据块进行系统型 RS-FEC 编码：返回 `k + m` 个等长分片（前 `k` 个为原始数据片，末片补零；后 `m` 个为校验片）。
pub fn encode_block(block: &[u8], k: usize, m: usize) -> Vec<Vec<u8>> {
    assert!((1..=MAX_DATA_SHARDS).contains(&k));
    assert!(m <= MAX_PARITY_SHARDS);
    assert!(!block.is_empty());
    let shard_len = block.len().div_ceil(k);
    let mut shards = Vec::with_capacity(k + m);
    for i in 0..k {
        let mut s = vec![0u8; shard_len];
        let start = i * shard_len;
        if start < block.len() {
            let end = (start + shard_len).min(block.len());
            s[..end - start].copy_from_slice(&block[start..end]);
        }
        shards.push(s);
    }
    for p in 0..m {
        let mut parity = vec![0u8; shard_len];
        for (c, data) in shards[..k].iter().enumerate() {
            let coef = cauchy_entry(k, p, c);
            gf_mul_add_slice(&mut parity, data, coef);
        }
        shards.push(parity);
    }
    shards
}

/// 从任意收到的至少 `k` 个分片中恢复原始块（返回 `(恢复出的原始字节, 是否使用了校验片恢复)`）。
pub fn decode_block(
    shards: &[Option<Vec<u8>>],
    k: usize,
    m: usize,
    orig_len: usize,
) -> Option<(Vec<u8>, bool)> {
    if shards.len() < k + m || k == 0 || k > MAX_DATA_SHARDS || m > MAX_PARITY_SHARDS {
        return None;
    }
    // 快路径：前 k 个数据片全部到齐，零矩阵运算直接拼接
    if shards[..k].iter().all(Option::is_some) {
        let mut out = Vec::with_capacity(orig_len);
        for s in shards[..k].iter().flatten() {
            let rem = orig_len.saturating_sub(out.len());
            if rem == 0 {
                break;
            }
            out.extend_from_slice(&s[..s.len().min(rem)]);
        }
        return (out.len() == orig_len).then_some((out, false));
    }

    // 收集前 k 个可用分片索引与切片
    let mut present: Vec<(usize, &[u8])> = Vec::with_capacity(k);
    for (idx, s) in shards.iter().enumerate() {
        if let Some(buf) = s {
            present.push((idx, buf.as_slice()));
            if present.len() == k {
                break;
            }
        }
    }
    if present.len() < k {
        return None;
    }
    let shard_len = present[0].1.len();
    if shard_len == 0 || present.iter().any(|(_, s)| s.len() != shard_len) {
        return None;
    }
    if orig_len > shard_len * k {
        return None;
    }

    // 构造 k × k 子矩阵 A（行对应收到的分片）并用高斯-约旦消元求逆 A^{-1}
    let mut mat = vec![0u8; k * k];
    let mut inv = vec![0u8; k * k];
    for (r, &(idx, _)) in present.iter().enumerate() {
        inv[r * k + r] = 1;
        if idx < k {
            mat[r * k + idx] = 1;
        } else {
            let p = idx - k;
            for c in 0..k {
                mat[r * k + c] = cauchy_entry(k, p, c);
            }
        }
    }

    for col in 0..k {
        let pivot = (col..k).find(|&r| mat[r * k + col] != 0)?;
        if pivot != col {
            for c in 0..k {
                mat.swap(col * k + c, pivot * k + c);
                inv.swap(col * k + c, pivot * k + c);
            }
        }
        let diag = mat[col * k + col];
        if diag != 1 {
            let factor = gf_inv(diag);
            for c in 0..k {
                mat[col * k + c] = gf_mul(mat[col * k + c], factor);
                inv[col * k + c] = gf_mul(inv[col * k + c], factor);
            }
        }
        for r in 0..k {
            if r == col {
                continue;
            }
            let factor = mat[r * k + col];
            if factor == 0 {
                continue;
            }
            for c in 0..k {
                let m_val = mat[col * k + c];
                if m_val != 0 {
                    mat[r * k + c] ^= gf_mul(factor, m_val);
                }
                let i_val = inv[col * k + c];
                if i_val != 0 {
                    inv[r * k + c] ^= gf_mul(factor, i_val);
                }
            }
        }
    }

    // 重建缺失的数据片并拼接输出
    let mut out = Vec::with_capacity(orig_len);
    let mut tmp = vec![0u8; shard_len];
    for data_idx in 0..k {
        let rem = orig_len.saturating_sub(out.len());
        if rem == 0 {
            break;
        }
        if let Some(existing) = &shards[data_idx] {
            out.extend_from_slice(&existing[..existing.len().min(rem)]);
        } else {
            tmp.fill(0);
            for (r, &(_, src)) in present.iter().enumerate() {
                let coef = inv[data_idx * k + r];
                gf_mul_add_slice(&mut tmp, src, coef);
            }
            out.extend_from_slice(&tmp[..shard_len.min(rem)]);
        }
    }
    Some((out, true))
}

// ───────────────────────────── 动态冗余率 & 分帧打包 ─────────────────────────────

/// 按原始分片丢包率计算 P 帧动态 FEC 冗余比例：
/// - 丢包 `< 0.2%`：10% 轻冗余；
/// - `0.2% ~ 5%+`：`clamp(2.5 * loss + 0.12, 0.12, 0.35)`。
pub fn adaptive_parity_ratio(raw_loss: f64) -> f64 {
    if !raw_loss.is_finite() || raw_loss < 0.002 {
        0.10
    } else {
        (2.5 * raw_loss + 0.12).clamp(0.12, 0.35)
    }
}

/// 结合 OWD 常驻排队时延与 RTT 的丢包归因动态 FEC 冗余比例：
/// * 极低丢包（`< 0.1%`）：干净局域网（RTT `<= 12ms`）降至 `5%`，干净公网降至 `8%`；
/// * 低排队丢包（`standing <= 15ms`）：属无线干扰或随机丢包，给予充足冗余实现 0-RTT 原地恢复；
/// * 高排队丢包（`standing >= 25ms`）：属队列溢出拥塞丢包，平滑衰减校验比例（最少 `5%`）避免雪崩并交由 Flow 降码率；
/// * `15ms ~ 25ms` 之间连续线性过渡，消除阈值临界振荡。
pub fn adaptive_parity_ratio_attributed(
    raw_loss: f64,
    standing_queue_ms: f64,
    rtt_ms: f64,
) -> f64 {
    let loss = if raw_loss.is_finite() && raw_loss > 0.0 {
        raw_loss
    } else {
        0.0
    };
    let standing = if standing_queue_ms.is_finite() && standing_queue_ms > 0.0 {
        standing_queue_ms
    } else {
        0.0
    };
    let rtt = if rtt_ms.is_finite() && rtt_ms > 0.0 {
        rtt_ms
    } else {
        0.0
    };
    if loss < 0.001 {
        return if rtt > 0.0 && rtt <= 12.0 { 0.05 } else { 0.08 };
    }
    let base = adaptive_parity_ratio(loss);
    let low_queue_target = if loss >= 0.15 {
        // On a clean-queue Wi-Fi path, this is random radio loss rather
        // than congestion. 35% parity can repair at most 25.9% of shards,
        // so at the 26.5% loss seen in the field every frame fails.
        0.50
    } else if loss > crate::flow::LOSS_HIGH {
        base.min(0.25)
    } else {
        base
    };
    if standing <= 15.0 {
        return low_queue_target;
    }
    if standing >= 25.0 {
        let t = ((standing - 25.0) / 20.0).clamp(0.0, 1.0);
        let mut scaled = (base * (1.0 - 0.70 * t)).max(0.05);
        if standing >= 35.0 {
            scaled = scaled.min(0.10);
        }
        if loss > crate::flow::LOSS_HIGH {
            scaled = scaled.min(0.05);
        }
        return scaled.max(0.05);
    }
    let mix = ((standing - 15.0) / 10.0).clamp(0.0, 1.0);
    let mid_target = base.min(0.20);
    (low_queue_target * (1.0 - mix) + mid_target * mix).max(0.05)
}

/// 将完整一帧（明文：`VideoHeader + 码流`，不含 4 字节流长度前缀）切分为多个 `datagram::VIDEO_FEC` 明文包。
/// 返回的分片按交错顺序（块间交错 + 数据/校验）排放，抗连续突发丢包。
pub fn split_frame(
    stream: u8,
    seq: u32,
    frame: &[u8],
    max_shard_payload: usize,
    parity_ratio: f64,
    is_key: bool,
) -> Option<Vec<Vec<u8>>> {
    if frame.is_empty() || max_shard_payload < 64 {
        return None;
    }
    let total_data_shards = frame.len().div_ceil(max_shard_payload);
    let total_blocks = total_data_shards.div_ceil(MAX_DATA_SHARDS);
    if total_blocks > airhand_proto::fec_dgram::MAX_BLOCKS {
        return None;
    }
    let eff_ratio = if is_key {
        parity_ratio.max(0.25).min(0.40)
    } else {
        parity_ratio.clamp(0.04, 0.50)
    };
    let block_bytes = frame.len().div_ceil(total_blocks);
    let mut per_block: Vec<Vec<Vec<u8>>> = Vec::with_capacity(total_blocks);

    for b in 0..total_blocks {
        let start = b * block_bytes;
        if start >= frame.len() {
            break;
        }
        let end = (start + block_bytes).min(frame.len());
        let slice = &frame[start..end];
        let k = slice.len().div_ceil(max_shard_payload).clamp(1, MAX_DATA_SHARDS);
        let m = ((k as f64 * eff_ratio).ceil() as usize).clamp(1, MAX_PARITY_SHARDS);
        let shards = encode_block(slice, k, m);
        let mut pkts = Vec::with_capacity(k + m);
        for (idx, payload) in shards.into_iter().enumerate() {
            let hdr = FecShardHeader {
                stream,
                seq,
                block: b as u8,
                total_blocks: total_blocks as u8,
                shard_idx: idx as u8,
                data_shards: k as u8,
                parity_shards: m as u8,
                orig_block_len: slice.len() as u32,
            };
            let mut pkt = Vec::with_capacity(HEADER_LEN + payload.len());
            pkt.extend_from_slice(&hdr.encode());
            pkt.extend_from_slice(&payload);
            pkts.push(pkt);
        }
        per_block.push(pkts);
    }

    // 若实际切出的块数少于预算（极短边界情况），修正 total_blocks 字段
    let actual_blocks = per_block.len() as u8;
    for pkts in &mut per_block {
        for pkt in pkts {
            pkt[6] = actual_blocks;
        }
    }

    // 块间轮转交错输出：相邻 UDP 包分散到不同 FEC 块，单次 Wi-Fi 微突发不会集中打穿同一块
    let total_pkts: usize = per_block.iter().map(Vec::len).sum();
    let mut out = Vec::with_capacity(total_pkts);
    let max_len = per_block.iter().map(Vec::len).max().unwrap_or(0);
    for round in 0..max_len {
        for block_pkts in &mut per_block {
            if round < block_pkts.len() {
                out.push(std::mem::take(&mut block_pkts[round]));
            }
        }
    }
    Some(out)
}

// ───────────────────────────── 接收端重组器 ─────────────────────────────

/// 单个 FEC 块重组槽
struct BlockSlot {
    k: usize,
    m: usize,
    orig_len: usize,
    shards: Vec<Option<Vec<u8>>>,
    received: usize,
    highest_idx: usize,
    completed: Option<(Vec<u8>, bool)>,
}

impl BlockSlot {
    fn new(h: FecShardHeader) -> Self {
        let k = h.data_shards as usize;
        let m = h.parity_shards as usize;
        Self {
            k,
            m,
            orig_len: h.orig_block_len as usize,
            shards: vec![None; k + m],
            received: 0,
            highest_idx: 0,
            completed: None,
        }
    }

    /// 插入一个分片；返回 `true` 表示是新片（非重复）
    fn insert(&mut self, idx: usize, payload: &[u8]) -> bool {
        if idx >= self.shards.len() || self.shards[idx].is_some() {
            return false;
        }
        self.shards[idx] = Some(payload.to_vec());
        self.received += 1;
        if idx > self.highest_idx {
            self.highest_idx = idx;
        }
        if self.completed.is_none() && self.received >= self.k {
            self.completed = decode_block(&self.shards, self.k, self.m, self.orig_len);
        }
        true
    }

    /// 估算本块在收齐前或过期时缺失的原始分片数
    fn estimated_lost(&self) -> u32 {
        if self.completed.is_some() {
            // 收到 idx <= highest_idx 中的空洞即为真实丢片数（不把尚在路上的尾部冗余片误算作丢包）
            let span = (self.highest_idx + 1).min(self.shards.len());
            span.saturating_sub(self.received) as u32
        } else {
            (self.k + self.m).saturating_sub(self.received) as u32
        }
    }
}

struct FrameAssembly {
    total_blocks: usize,
    blocks: Vec<Option<BlockSlot>>,
    done_blocks: usize,
    first_arrived_us: u64,
    first_at: Instant,
    direct: bool,
}

/// FEC 周期遥测快照（随 `VideoReport` 上报被控端并供 UI 诊断浮窗展示）
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FecMetrics {
    pub raw_shards_recv: u32,
    pub raw_shards_lost: u32,
    pub fec_recovered: u32,
}

/// 单路视频的 `datagram::VIDEO_FEC` 重组器。
pub struct FecReassembler {
    frames: BTreeMap<u32, FrameAssembly>,
    /// 已完成交付或已过期的最大帧序号（防止迟到分片重建旧帧）
    completed_upto: Option<u32>,
    max_seen_seq: Option<u32>,
    metrics: FecMetrics,
}

/// 一帧通过 `VIDEO_FEC` 恢复完成后的输出
pub struct ReassembledFrame {
    pub seq: u32,
    pub data: Vec<u8>,
    pub arrived: u64,
    pub direct: bool,
    pub recovered_by_fec: bool,
}

const MAX_ACTIVE_FRAMES: usize = 16;

impl Default for FecReassembler {
    fn default() -> Self {
        Self {
            frames: BTreeMap::new(),
            completed_upto: None,
            max_seen_seq: None,
            metrics: FecMetrics::default(),
        }
    }
}

impl FecReassembler {
    /// 推入一个解密后的 `VIDEO_FEC` 分片；若该帧所有块均凑齐，立即返回完整帧。
    pub fn push(
        &mut self,
        plain: &[u8],
        arrived_us: u64,
        now: Instant,
        direct: bool,
    ) -> Option<ReassembledFrame> {
        let (h, payload) = FecShardHeader::decode(plain)?;
        if let Some(done) = self.completed_upto
            && h.seq.wrapping_sub(done) as i32 <= 0
        {
            return None;
        }
        if self
            .max_seen_seq
            .is_none_or(|m| h.seq.wrapping_sub(m) as i32 > 0)
        {
            self.max_seen_seq = Some(h.seq);
        }

        // 限制同时在途重组帧数，淘汰最旧未完成帧
        while self.frames.len() >= MAX_ACTIVE_FRAMES && !self.frames.contains_key(&h.seq) {
            if let Some((&oldest_seq, _)) = self.frames.iter().next() {
                if let Some(old) = self.frames.remove(&oldest_seq) {
                    self.account_expired(&old);
                }
            }
        }

        let asm = self.frames.entry(h.seq).or_insert_with(|| FrameAssembly {
            total_blocks: h.total_blocks as usize,
            blocks: (0..h.total_blocks as usize).map(|_| None).collect(),
            done_blocks: 0,
            first_arrived_us: arrived_us,
            first_at: now,
            direct,
        });
        // 跨路径 RS 校验片走中转时可能先于直连数据片到达：只要该帧有任一分片来自直连，仍判定为直连帧，避免 HUD 假闪跳
        asm.direct |= direct;
        if asm.total_blocks != h.total_blocks as usize {
            return None;
        }
        let b_idx = h.block as usize;
        let slot = asm.blocks[b_idx].get_or_insert_with(|| BlockSlot::new(h));
        let was_done = slot.completed.is_some();
        if !slot.insert(h.shard_idx as usize, payload) {
            return None;
        }
        self.metrics.raw_shards_recv += 1;
        if !was_done && slot.completed.is_some() {
            asm.done_blocks += 1;
        }

        if asm.done_blocks < asm.total_blocks {
            return None;
        }

        let asm = self.frames.remove(&h.seq)?;
        let mut data = Vec::new();
        let mut any_fec = false;
        for slot in asm.blocks.into_iter().flatten() {
            self.metrics.raw_shards_lost += slot.estimated_lost();
            if let Some((bytes, used_fec)) = slot.completed {
                any_fec |= used_fec;
                data.extend_from_slice(&bytes);
            }
        }
        if any_fec {
            self.metrics.fec_recovered += 1;
        }
        if self
            .completed_upto
            .is_none_or(|c| h.seq.wrapping_sub(c) as i32 > 0)
        {
            self.completed_upto = Some(h.seq);
        }
        Some(ReassembledFrame {
            seq: h.seq,
            data,
            arrived: asm.first_arrived_us,
            direct: asm.direct,
            recovered_by_fec: any_fec,
        })
    }

    /// 清理超时且已被新帧超越的残缺旧帧，返回是否有帧过期（调用方据此尽快触发 `Lost` / LTR）。
    pub fn expire(&mut self, now: Instant, rtt_ms: f64) -> bool {
        let Some(max_seq) = self.max_seen_seq else {
            return false;
        };
        let timeout = Duration::from_secs_f64((rtt_ms * 0.8 / 1000.0).clamp(0.012, 0.15));
        let expired_seqs: Vec<u32> = self
            .frames
            .iter()
            .filter(|&(&seq, asm)| {
                max_seq.wrapping_sub(seq) as i32 > 0
                    && now.saturating_duration_since(asm.first_at) >= timeout
            })
            .map(|(&seq, _)| seq)
            .collect();
        let any = !expired_seqs.is_empty();
        for seq in expired_seqs {
            if let Some(old) = self.frames.remove(&seq) {
                self.account_expired(&old);
            }
            if self
                .completed_upto
                .is_none_or(|c| seq.wrapping_sub(c) as i32 > 0)
            {
                self.completed_upto = Some(seq);
            }
        }
        any
    }

    fn account_expired(&mut self, asm: &FrameAssembly) {
        for slot in asm.blocks.iter().flatten() {
            self.metrics.raw_shards_lost += slot.estimated_lost();
        }
    }

    /// 取走本周期累积的 FEC 统计（重置为 0）
    pub fn take_metrics(&mut self) -> FecMetrics {
        std::mem::take(&mut self.metrics)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rs_cauchy_recovers_arbitrary_erasures_up_to_m() {
        let orig: Vec<u8> = (0..30_123).map(|i| ((i * 73 + 19) & 0xff) as u8).collect();
        let (k, m) = (28, 6);
        let shards = encode_block(&orig, k, m);
        assert_eq!(shards.len(), k + m);

        // Fast path (no loss)
        let all: Vec<Option<Vec<u8>>> = shards.iter().cloned().map(Some).collect();
        let (dec, used_fec) = decode_block(&all, k, m, orig.len()).unwrap();
        assert_eq!(dec, orig);
        assert!(!used_fec);

        // Drop 6 data shards (maximum recoverable erasures!)
        let mut erased: Vec<Option<Vec<u8>>> = shards.iter().cloned().map(Some).collect();
        for idx in [0, 3, 7, 15, 22, 27] {
            erased[idx] = None;
        }
        let (dec, used_fec) = decode_block(&erased, k, m, orig.len()).unwrap();
        assert_eq!(dec, orig);
        assert!(used_fec);

        // Drop 4 data shards + 2 parity shards (mixed erasures)
        let mut mixed: Vec<Option<Vec<u8>>> = shards.iter().cloned().map(Some).collect();
        for idx in [1, 10, 20, 27, 29, 33] {
            mixed[idx] = None;
        }
        let (dec, used_fec) = decode_block(&mixed, k, m, orig.len()).unwrap();
        assert_eq!(dec, orig);
        assert!(used_fec);

        // Drop 7 shards (> m) -> unrecoverable
        mixed[2] = None;
        assert!(decode_block(&mixed, k, m, orig.len()).is_none());
    }

    #[test]
    fn multi_block_large_keyframe_reassembles_under_random_loss() {
        // 220 KB 2K/4K keyframe -> splits into multiple independent blocks
        let frame: Vec<u8> = (0..220_000).map(|i| ((i * 31 + 7) & 0xff) as u8).collect();
        let pkts = split_frame(0, 99, &frame, 1100, 0.25, true).unwrap();
        assert!(pkts.len() > 240);

        let mut rx = FecReassembler::default();
        let now = Instant::now();
        let mut got = None;
        // Drop every 7th packet (~14% loss, well within 25% keyframe FEC redundancy)
        for (i, pkt) in pkts.iter().enumerate() {
            if i % 7 == 0 {
                continue;
            }
            if let Some(f) = rx.push(pkt, 1000 + i as u64, now, true) {
                got = Some(f);
                break;
            }
        }
        let got = got.expect("multi-block keyframe should recover under 14% loss");
        assert_eq!(got.seq, 99);
        assert_eq!(got.data, frame);
        assert!(got.recovered_by_fec);
        let m = rx.take_metrics();
        assert_eq!(m.fec_recovered, 1);
        assert!(m.raw_shards_recv > 0);
        assert!(m.raw_shards_lost > 0);
    }

    #[test]
    fn adaptive_parity_scales_with_loss() {
        assert_eq!(adaptive_parity_ratio(0.0), 0.10);
        assert_eq!(adaptive_parity_ratio(0.001), 0.10);
        assert!((adaptive_parity_ratio(0.03) - 0.195).abs() < 1e-6);
        assert_eq!(adaptive_parity_ratio(0.20), 0.35);
    }

    #[test]
    fn cross_path_relay_parity_first_preserves_direct_flag() {
        let frame: Vec<u8> = (0..6000).map(|i| (i & 0xff) as u8).collect();
        let pkts = split_frame(0, 42, &frame, 1000, 0.25, false).unwrap();
        let mut rx = FecReassembler::default();
        let now = Instant::now();
        // 先推入来自中转的末片（校验片），再推入来自直连的数据片
        assert!(rx.push(pkts.last().unwrap(), 100, now, false).is_none());
        let mut got = None;
        for (i, pkt) in pkts[..pkts.len() - 1].iter().enumerate() {
            if let Some(f) = rx.push(pkt, 101 + i as u64, now, true) {
                got = Some(f);
                break;
            }
        }
        let got = got.expect("frame should reassemble");
        assert!(got.direct, "direct frame must not flip to relay when parity arrives first");
        assert_eq!(got.data, frame);
    }

    #[test]
    fn attributed_parity_reduces_on_clean_lan_and_congested_wan() {
        // 极低丢包下：干净局域网降到 5%，干净公网降到 8%
        assert!((adaptive_parity_ratio_attributed(0.0, 1.0, 3.0) - 0.05).abs() < 1e-6);
        assert!((adaptive_parity_ratio_attributed(0.0, 2.0, 35.0) - 0.08).abs() < 1e-6);
        // 无线干扰低排队丢包（3% loss, 5ms standing queue）：给足约 19.5% 冗余 0-RTT 自愈
        assert!(adaptive_parity_ratio_attributed(0.03, 5.0, 40.0) >= 0.19);
        // 拥塞队列溢出丢包（3% loss, 38ms standing queue）：主动压低冗余防雪崩
        assert!(adaptive_parity_ratio_attributed(0.03, 38.0, 40.0) <= 0.10);
        // 极端高丢包 + 高排队：直接封顶到最低 5%
        assert!((adaptive_parity_ratio_attributed(0.15, 40.0, 40.0) - 0.05).abs() < 1e-6);
        // High random loss on a clean queue needs enough parity to exceed
        // the observed loss ratio. The crowded-queue case remains conservative.
        assert!((adaptive_parity_ratio_attributed(0.265, 5.0, 40.0) - 0.50).abs() < 1e-6);
        assert!(adaptive_parity_ratio_attributed(0.265, 34.0, 40.0) <= 0.05);
    }

    #[test]
    fn high_random_wifi_loss_recovers_frames_with_half_parity() {
        let frame: Vec<u8> = (0..90_000).map(|i| ((i * 43 + 7) & 0xff) as u8).collect();
        let pkts = split_frame(0, 129, &frame, 1100, 0.50, false).unwrap();
        let mut rx = FecReassembler::default();
        let now = Instant::now();
        let mut recovered = None;
        for (index, packet) in pkts.iter().enumerate() {
            let (header, _) = FecShardHeader::decode(packet).unwrap();
            if header.shard_idx % 3 == 0 {
                continue;
            }
            if let Some(frame) = rx.push(packet, 3000 + index as u64, now, true) {
                recovered = Some(frame);
                break;
            }
        }
        let recovered = recovered.expect("a 33% distributed shard loss fits 50% parity");
        assert_eq!(recovered.seq, 129);
        assert_eq!(recovered.data, frame);
        assert!(recovered.recovered_by_fec);
    }

    #[test]
    fn multi_block_200kb_lan_pframe_recovers_under_5pct_loss() {
        // 200 KiB high-bitrate 2K/4K 120fps LAN P-frame across 1320B LAN shards
        let frame: Vec<u8> = (0..204_800).map(|i| ((i * 17 + 3) & 0xff) as u8).collect();
        let pkts = split_frame(0, 128, &frame, 1320, 0.12, false).unwrap();
        assert!(pkts.len() > 160);

        let mut rx = FecReassembler::default();
        let now = Instant::now();
        let mut got = None;
        // Drop every 21st shard (~4.8% loss, distributed across the 4 interleaved blocks; k=39, m=5)
        for (i, pkt) in pkts.iter().enumerate() {
            if i % 21 == 0 {
                continue;
            }
            if let Some(f) = rx.push(pkt, 2000 + i as u64, now, true) {
                got = Some(f);
                break;
            }
        }
        let got = got.expect("200 KiB LAN P-frame should recover under 5% loss");
        assert_eq!(got.seq, 128);
        assert_eq!(got.data, frame);
        assert!(got.recovered_by_fec);
    }
}
