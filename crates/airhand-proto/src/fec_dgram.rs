//! `datagram::VIDEO_FEC`（kind = 3）分片子头编解码。
//!
//! 加密前明文（小端）：
//! ```text
//! [stream: u8][seq: u32][block: u8][total_blk: u8][shard_idx: u8]
//! [data_cnt k: u8][parity_cnt m: u8][orig_block_len: u32][payload: shard_len]
//! ```
//! 固定子头共 14 字节；同一 `(stream, seq, block)` 的所有分片长度相同，末片数据零填充至 `shard_len`。

/// 固定子头字节数
pub const HEADER_LEN: usize = 14;
/// 每个 FEC 块最多的数据分片数（避免单块矩阵过大）
pub const MAX_DATA_SHARDS: usize = 48;
/// 每个 FEC 块最多的校验分片数
pub const MAX_PARITY_SHARDS: usize = 24;
/// 单帧最多拆成的 FEC 块数
pub const MAX_BLOCKS: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FecShardHeader {
    pub stream: u8,
    pub seq: u32,
    pub block: u8,
    pub total_blocks: u8,
    pub shard_idx: u8,
    pub data_shards: u8,
    pub parity_shards: u8,
    pub orig_block_len: u32,
}

impl FecShardHeader {
    pub fn encode(&self) -> [u8; HEADER_LEN] {
        let mut buf = [0u8; HEADER_LEN];
        buf[0] = self.stream;
        buf[1..5].copy_from_slice(&self.seq.to_le_bytes());
        buf[5] = self.block;
        buf[6] = self.total_blocks;
        buf[7] = self.shard_idx;
        buf[8] = self.data_shards;
        buf[9] = self.parity_shards;
        buf[10..14].copy_from_slice(&self.orig_block_len.to_le_bytes());
        buf
    }

    pub fn decode(buf: &[u8]) -> Option<(Self, &[u8])> {
        if buf.len() <= HEADER_LEN {
            return None;
        }
        let h = Self {
            stream: buf[0],
            seq: u32::from_le_bytes(buf[1..5].try_into().ok()?),
            block: buf[5],
            total_blocks: buf[6],
            shard_idx: buf[7],
            data_shards: buf[8],
            parity_shards: buf[9],
            orig_block_len: u32::from_le_bytes(buf[10..14].try_into().ok()?),
        };
        let k = h.data_shards as usize;
        let m = h.parity_shards as usize;
        if h.total_blocks == 0
            || h.total_blocks as usize > MAX_BLOCKS
            || h.block >= h.total_blocks
            || k == 0
            || k > MAX_DATA_SHARDS
            || m > MAX_PARITY_SHARDS
            || (h.shard_idx as usize) >= k + m
            || h.orig_block_len == 0
        {
            return None;
        }
        let payload = &buf[HEADER_LEN..];
        let max_plain = payload.len().checked_mul(k)?;
        if (h.orig_block_len as usize) > max_plain {
            return None;
        }
        Some((h, payload))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fec_header_roundtrip_and_validation() {
        let h = FecShardHeader {
            stream: 0,
            seq: 12345,
            block: 1,
            total_blocks: 3,
            shard_idx: 2,
            data_shards: 4,
            parity_shards: 2,
            orig_block_len: 3500,
        };
        let mut pkt = h.encode().to_vec();
        pkt.extend_from_slice(&[0x5a; 1000]);
        let (dec, payload) = FecShardHeader::decode(&pkt).unwrap();
        assert_eq!(dec, h);
        assert_eq!(payload.len(), 1000);
        // Invalid shard_idx >= k+m rejected
        let mut bad = pkt.clone();
        bad[7] = 6;
        assert!(FecShardHeader::decode(&bad).is_none());
        // orig_block_len > k * shard_len rejected
        let mut bad_len = pkt.clone();
        bad_len[10..14].copy_from_slice(&5000u32.to_le_bytes());
        assert!(FecShardHeader::decode(&bad_len).is_none());
    }
}
