//! QUIC 数据报：`会话 ID（u64 LE）| 种类 u8 | 密封单元`，没有流上的长度前缀。
//!
//! 中转只看会话 ID：发送方是这个会话的一端就原样转给另一端，否则丢掉。
//! 两条路使用同一格式，种类决定使用哪把端到端加密密钥（见 [`crate::handshake`]）。

/// 开头的会话 ID 和种类。
pub const HEADER: usize = 9;
/// 声音，至多包含三包 Opus（见 [`crate::media`]）。
pub const AUDIO: u8 = 0;
/// 控制数据报（Ping、Pong、画面确认、探测等）。
pub const CONTROL: u8 = 1;
/// 高频无阻塞输入数据报（鼠标移动、滚轮、按键 RED 冗余）。
pub const INPUT: u8 = 2;
/// 视频分片 + Reed-Solomon FEC 前向纠错数据报。
pub const VIDEO_FEC: u8 = 3;
/// 两段路径的 MTU 可能不一样，转发按同一个保守上限。
pub const MAX: usize = 1000;

pub fn header(session_id: u64, kind: u8) -> [u8; HEADER] {
    let mut h = [0; HEADER];
    h[..8].copy_from_slice(&session_id.to_le_bytes());
    h[8] = kind;
    h
}

pub fn session(d: &[u8]) -> Option<u64> {
    Some(u64::from_le_bytes(*d.first_chunk::<8>()?))
}

pub fn kind(d: &[u8]) -> Option<u8> {
    d.get(8).copied()
}

/// 视频 FEC 分片固定子头（14 字节，小端）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FecHeader {
    pub stream: u8,
    pub seq: u32,
    pub block: u8,
    pub total_blocks: u8,
    pub shard_idx: u8,
    pub data_shards: u8,
    pub parity_shards: u8,
    pub orig_block_len: u32,
}

impl FecHeader {
    pub const LEN: usize = 14;

    pub fn encode(&self) -> [u8; Self::LEN] {
        let mut out = [0u8; Self::LEN];
        out[0] = self.stream;
        out[1..5].copy_from_slice(&self.seq.to_le_bytes());
        out[5] = self.block;
        out[6] = self.total_blocks;
        out[7] = self.shard_idx;
        out[8] = self.data_shards;
        out[9] = self.parity_shards;
        out[10..14].copy_from_slice(&self.orig_block_len.to_le_bytes());
        out
    }

    pub fn decode(b: &[u8]) -> Option<Self> {
        if b.len() < Self::LEN {
            return None;
        }
        let h = Self {
            stream: b[0],
            seq: u32::from_le_bytes(b[1..5].try_into().ok()?),
            block: b[5],
            total_blocks: b[6],
            shard_idx: b[7],
            data_shards: b[8],
            parity_shards: b[9],
            orig_block_len: u32::from_le_bytes(b[10..14].try_into().ok()?),
        };
        if h.data_shards == 0
            || h.total_blocks == 0
            || h.block >= h.total_blocks
            || h.shard_idx >= h.data_shards.saturating_add(h.parity_shards)
        {
            return None;
        }
        Some(h)
    }
}

/// 紧凑二进制输入数据报事件（不走 CBOR/JSON，零分配快路径）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FastInput {
    MouseMove {
        stream: u8,
        seq: u32,
        x_q16: u16,
        y_q16: u16,
    },
    MouseDelta {
        seq: u32,
        dx: i16,
        dy: i16,
    },
    Wheel {
        seq: u32,
        dx: i16,
        dy: i16,
    },
    MouseButton {
        event_seq: u32,
        button: u8,
        down: bool,
    },
    Key {
        event_seq: u32,
        down: bool,
        code_id: u16,
    },
}

/// W3C `KeyboardEvent.code` 紧凑映射表（覆盖全部常见物理键，每键仅占 2 字节）。
const KEY_CODES: &[&str] = &[
    "KeyA", "KeyB", "KeyC", "KeyD", "KeyE", "KeyF", "KeyG", "KeyH", "KeyI", "KeyJ", "KeyK", "KeyL",
    "KeyM", "KeyN", "KeyO", "KeyP", "KeyQ", "KeyR", "KeyS", "KeyT", "KeyU", "KeyV", "KeyW", "KeyX",
    "KeyY", "KeyZ", "Digit0", "Digit1", "Digit2", "Digit3", "Digit4", "Digit5", "Digit6", "Digit7",
    "Digit8", "Digit9", "Enter", "Escape", "Backspace", "Tab", "Space", "Minus", "Equal",
    "BracketLeft", "BracketRight", "Backslash", "Semicolon", "Quote", "Backquote", "Comma",
    "Period", "Slash", "CapsLock", "F1", "F2", "F3", "F4", "F5", "F6", "F7", "F8", "F9", "F10",
    "F11", "F12", "PrintScreen", "ScrollLock", "Pause", "Insert", "Home", "PageUp", "Delete",
    "End", "PageDown", "ArrowRight", "ArrowLeft", "ArrowDown", "ArrowUp", "NumLock",
    "NumpadDivide", "NumpadMultiply", "NumpadSubtract", "NumpadAdd", "NumpadEnter", "Numpad1",
    "Numpad2", "Numpad3", "Numpad4", "Numpad5", "Numpad6", "Numpad7", "Numpad8", "Numpad9",
    "Numpad0", "NumpadDecimal", "ControlLeft", "ShiftLeft", "AltLeft", "MetaLeft",
    "ControlRight", "ShiftRight", "AltRight", "MetaRight", "ContextMenu",
];

pub fn key_code_to_id(code: &str) -> Option<u16> {
    KEY_CODES.iter().position(|&c| c == code).map(|i| i as u16)
}

pub fn id_to_key_code(id: u16) -> Option<&'static str> {
    KEY_CODES.get(id as usize).copied()
}

pub fn encode_fast_inputs(t_ms: u32, events: &[FastInput], out: &mut Vec<u8>) {
    let count = events.len().min(u8::MAX as usize) as u8;
    out.push(0); // flags
    out.extend_from_slice(&t_ms.to_le_bytes());
    out.push(count);
    for ev in events.iter().take(count as usize) {
        match *ev {
            FastInput::MouseMove {
                stream,
                seq,
                x_q16,
                y_q16,
            } => {
                out.push(1);
                out.push(stream);
                out.extend_from_slice(&seq.to_le_bytes());
                out.extend_from_slice(&x_q16.to_le_bytes());
                out.extend_from_slice(&y_q16.to_le_bytes());
            }
            FastInput::MouseDelta { seq, dx, dy } => {
                out.push(2);
                out.extend_from_slice(&seq.to_le_bytes());
                out.extend_from_slice(&dx.to_le_bytes());
                out.extend_from_slice(&dy.to_le_bytes());
            }
            FastInput::Wheel { seq, dx, dy } => {
                out.push(3);
                out.extend_from_slice(&seq.to_le_bytes());
                out.extend_from_slice(&dx.to_le_bytes());
                out.extend_from_slice(&dy.to_le_bytes());
            }
            FastInput::MouseButton {
                event_seq,
                button,
                down,
            } => {
                out.push(4);
                out.extend_from_slice(&event_seq.to_le_bytes());
                out.push((button & 0x7f) | if down { 0x80 } else { 0 });
            }
            FastInput::Key {
                event_seq,
                down,
                code_id,
            } => {
                out.push(5);
                out.extend_from_slice(&event_seq.to_le_bytes());
                out.push(u8::from(down));
                out.extend_from_slice(&code_id.to_le_bytes());
            }
        }
    }
}

pub fn decode_fast_inputs(b: &[u8]) -> Option<(u32, Vec<FastInput>)> {
    if b.len() < 6 {
        return None;
    }
    let _flags = b[0];
    let t_ms = u32::from_le_bytes(b[1..5].try_into().ok()?);
    let count = b[5] as usize;
    let mut pos = 6usize;
    let mut out = Vec::with_capacity(count.min(32));
    for _ in 0..count {
        let tag = *b.get(pos)?;
        pos += 1;
        match tag {
            1 => {
                let s = b.get(pos..pos + 9)?;
                pos += 9;
                out.push(FastInput::MouseMove {
                    stream: s[0],
                    seq: u32::from_le_bytes(s[1..5].try_into().ok()?),
                    x_q16: u16::from_le_bytes(s[5..7].try_into().ok()?),
                    y_q16: u16::from_le_bytes(s[7..9].try_into().ok()?),
                });
            }
            2 => {
                let s = b.get(pos..pos + 8)?;
                pos += 8;
                out.push(FastInput::MouseDelta {
                    seq: u32::from_le_bytes(s[0..4].try_into().ok()?),
                    dx: i16::from_le_bytes(s[4..6].try_into().ok()?),
                    dy: i16::from_le_bytes(s[6..8].try_into().ok()?),
                });
            }
            3 => {
                let s = b.get(pos..pos + 8)?;
                pos += 8;
                out.push(FastInput::Wheel {
                    seq: u32::from_le_bytes(s[0..4].try_into().ok()?),
                    dx: i16::from_le_bytes(s[4..6].try_into().ok()?),
                    dy: i16::from_le_bytes(s[6..8].try_into().ok()?),
                });
            }
            4 => {
                let s = b.get(pos..pos + 5)?;
                pos += 5;
                out.push(FastInput::MouseButton {
                    event_seq: u32::from_le_bytes(s[0..4].try_into().ok()?),
                    button: s[4] & 0x7f,
                    down: (s[4] & 0x80) != 0,
                });
            }
            5 => {
                let s = b.get(pos..pos + 7)?;
                pos += 7;
                out.push(FastInput::Key {
                    event_seq: u32::from_le_bytes(s[0..4].try_into().ok()?),
                    down: s[4] != 0,
                    code_id: u16::from_le_bytes(s[5..7].try_into().ok()?),
                });
            }
            _ => return None,
        }
    }
    Some((t_ms, out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn datagram_layout() {
        let d = [8, 7, 6, 5, 4, 3, 2, 1, CONTROL, 9];
        assert_eq!(header(0x0102_0304_0506_0708, CONTROL), d[..HEADER]);
        assert_eq!(session(&d), Some(0x0102_0304_0506_0708));
        assert_eq!(kind(&d), Some(CONTROL));
        assert_eq!(session(&d[..7]), None);
        assert_eq!(kind(&d[..8]), None);
    }

    #[test]
    fn fec_header_roundtrip() {
        let h = FecHeader {
            stream: 1,
            seq: 42_000,
            block: 0,
            total_blocks: 2,
            shard_idx: 3,
            data_shards: 10,
            parity_shards: 3,
            orig_block_len: 11_234,
        };
        let enc = h.encode();
        assert_eq!(FecHeader::decode(&enc), Some(h));
    }

    #[test]
    fn fast_input_roundtrip() {
        let events = vec![
            FastInput::MouseMove {
                stream: 0,
                seq: 10,
                x_q16: 32768,
                y_q16: 16384,
            },
            FastInput::MouseDelta {
                seq: 11,
                dx: -12,
                dy: 24,
            },
            FastInput::Wheel {
                seq: 12,
                dx: 0,
                dy: 120,
            },
            FastInput::MouseButton {
                event_seq: 1,
                button: 0,
                down: true,
            },
            FastInput::Key {
                event_seq: 2,
                down: true,
                code_id: key_code_to_id("Escape").unwrap(),
            },
        ];
        let mut buf = Vec::new();
        encode_fast_inputs(999, &events, &mut buf);
        let (t, got) = decode_fast_inputs(&buf).unwrap();
        assert_eq!(t, 999);
        assert_eq!(got, events);
    }
}
