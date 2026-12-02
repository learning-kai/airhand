//! `datagram::INPUT`（kind = 2）紧凑二进制编码：零 CBOR/JSON 开销，供键鼠高优数据报快车道使用。
//!
//! 线格式（小端）：
//! ```text
//! [flags: u8][time_us: u64 LE][count: u8][Event[0..count]]
//!
//! Event（首字节 tag）：
//!   0x01 MouseMove   : [stream: u8][seq: u32][x_u16: u16][y_u16: u16]   (10 B)
//!   0x02 MouseDelta  : [seq: u32][dx: i16][dy: i16]                     (9 B)
//!   0x03 Wheel       : [seq: u32][dx: i16][dy: i16]                     (9 B)
//!   0x04 MouseButton : [event_seq: u32][btn_and_down: u8]               (6 B)
//!   0x05 Key         : [event_seq: u32][down: u8][code_id: u16]         (8 B)
//!   0x06 ReleaseAll  : [event_seq: u32]                                 (5 B)
//! ```

use crate::session::{InputEvent, MouseButton};

/// 数据报内固定头部字节数：`flags(1) + time_us(8) + count(1)`
pub const HEADER_LEN: usize = 10;

pub const TAG_MOUSE_MOVE: u8 = 0x01;
pub const TAG_MOUSE_DELTA: u8 = 0x02;
pub const TAG_WHEEL: u8 = 0x03;
pub const TAG_MOUSE_BUTTON: u8 = 0x04;
pub const TAG_KEY: u8 = 0x05;
pub const TAG_RELEASE_ALL: u8 = 0x06;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WireEvent {
    MouseMove {
        stream: u8,
        seq: u32,
        x_u16: u16,
        y_u16: u16,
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
    ReleaseAll {
        event_seq: u32,
    },
}

impl WireEvent {
    pub fn encoded_len(self) -> usize {
        match self {
            Self::MouseMove { .. } => 10,
            Self::MouseDelta { .. } => 9,
            Self::Wheel { .. } => 9,
            Self::MouseButton { .. } => 6,
            Self::Key { .. } => 8,
            Self::ReleaseAll { .. } => 5,
        }
    }

    pub fn to_input_event(self) -> Option<InputEvent> {
        match self {
            Self::MouseMove {
                stream,
                x_u16,
                y_u16,
                ..
            } => Some(InputEvent::MouseMove {
                x: x_u16 as f32 / 65535.0,
                y: y_u16 as f32 / 65535.0,
                stream,
            }),
            Self::MouseDelta { dx, dy, .. } => Some(InputEvent::MouseDelta {
                dx: dx as i32,
                dy: dy as i32,
            }),
            Self::Wheel { dx, dy, .. } => Some(InputEvent::Wheel { dx, dy }),
            Self::MouseButton { button, down, .. } => {
                let button = MouseButton::from_code(button as u32);
                button
                    .is_known()
                    .then_some(InputEvent::MouseButton { button, down })
            }
            Self::Key { down, code_id, .. } => {
                let code = key_code_from_id(code_id)?;
                Some(InputEvent::Key {
                    code: code.to_string(),
                    down,
                })
            }
            Self::ReleaseAll { .. } => Some(InputEvent::ReleaseAll),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InputPacket {
    pub flags: u8,
    pub time_us: u64,
    pub events: Vec<WireEvent>,
}

/// 将归一化浮点坐标（0..=1）量化为 `u16`（0..=65535）
pub fn quantize_coord(v: f32) -> u16 {
    (v.clamp(0.0, 1.0) * 65535.0).round() as u16
}

/// 编码一包 `datagram::INPUT` 明文。若 `events.len() > 255` 则截断为 255。
pub fn encode_packet(flags: u8, time_us: u64, events: &[WireEvent]) -> Vec<u8> {
    let count = events.len().min(u8::MAX as usize);
    let cap = HEADER_LEN + events[..count].iter().map(|e| e.encoded_len()).sum::<usize>();
    let mut out = Vec::with_capacity(cap);
    out.push(flags);
    out.extend_from_slice(&time_us.to_le_bytes());
    out.push(count as u8);
    for &ev in &events[..count] {
        match ev {
            WireEvent::MouseMove {
                stream,
                seq,
                x_u16,
                y_u16,
            } => {
                out.push(TAG_MOUSE_MOVE);
                out.push(stream);
                out.extend_from_slice(&seq.to_le_bytes());
                out.extend_from_slice(&x_u16.to_le_bytes());
                out.extend_from_slice(&y_u16.to_le_bytes());
            }
            WireEvent::MouseDelta { seq, dx, dy } => {
                out.push(TAG_MOUSE_DELTA);
                out.extend_from_slice(&seq.to_le_bytes());
                out.extend_from_slice(&dx.to_le_bytes());
                out.extend_from_slice(&dy.to_le_bytes());
            }
            WireEvent::Wheel { seq, dx, dy } => {
                out.push(TAG_WHEEL);
                out.extend_from_slice(&seq.to_le_bytes());
                out.extend_from_slice(&dx.to_le_bytes());
                out.extend_from_slice(&dy.to_le_bytes());
            }
            WireEvent::MouseButton {
                event_seq,
                button,
                down,
            } => {
                out.push(TAG_MOUSE_BUTTON);
                out.extend_from_slice(&event_seq.to_le_bytes());
                out.push((button & 0x7f) | if down { 0x80 } else { 0 });
            }
            WireEvent::Key {
                event_seq,
                down,
                code_id,
            } => {
                out.push(TAG_KEY);
                out.extend_from_slice(&event_seq.to_le_bytes());
                out.push(u8::from(down));
                out.extend_from_slice(&code_id.to_le_bytes());
            }
            WireEvent::ReleaseAll { event_seq } => {
                out.push(TAG_RELEASE_ALL);
                out.extend_from_slice(&event_seq.to_le_bytes());
            }
        }
    }
    out
}

/// 解码一包 `datagram::INPUT` 明文；长度不足或含非法 tag 时返回 `None`。
pub fn decode_packet(buf: &[u8]) -> Option<InputPacket> {
    if buf.len() < HEADER_LEN {
        return None;
    }
    let flags = buf[0];
    let time_us = u64::from_le_bytes(buf[1..9].try_into().ok()?);
    let count = buf[9] as usize;
    let mut off = HEADER_LEN;
    let mut events = Vec::with_capacity(count);
    for _ in 0..count {
        let tag = *buf.get(off)?;
        off += 1;
        let ev = match tag {
            TAG_MOUSE_MOVE => {
                let s = buf.get(off..off + 9)?;
                off += 9;
                WireEvent::MouseMove {
                    stream: s[0],
                    seq: u32::from_le_bytes(s[1..5].try_into().ok()?),
                    x_u16: u16::from_le_bytes(s[5..7].try_into().ok()?),
                    y_u16: u16::from_le_bytes(s[7..9].try_into().ok()?),
                }
            }
            TAG_MOUSE_DELTA => {
                let s = buf.get(off..off + 8)?;
                off += 8;
                WireEvent::MouseDelta {
                    seq: u32::from_le_bytes(s[0..4].try_into().ok()?),
                    dx: i16::from_le_bytes(s[4..6].try_into().ok()?),
                    dy: i16::from_le_bytes(s[6..8].try_into().ok()?),
                }
            }
            TAG_WHEEL => {
                let s = buf.get(off..off + 8)?;
                off += 8;
                WireEvent::Wheel {
                    seq: u32::from_le_bytes(s[0..4].try_into().ok()?),
                    dx: i16::from_le_bytes(s[4..6].try_into().ok()?),
                    dy: i16::from_le_bytes(s[6..8].try_into().ok()?),
                }
            }
            TAG_MOUSE_BUTTON => {
                let s = buf.get(off..off + 5)?;
                off += 5;
                let event_seq = u32::from_le_bytes(s[0..4].try_into().ok()?);
                let b = s[4];
                WireEvent::MouseButton {
                    event_seq,
                    button: b & 0x7f,
                    down: b & 0x80 != 0,
                }
            }
            TAG_KEY => {
                let s = buf.get(off..off + 7)?;
                off += 7;
                WireEvent::Key {
                    event_seq: u32::from_le_bytes(s[0..4].try_into().ok()?),
                    down: s[4] != 0,
                    code_id: u16::from_le_bytes(s[5..7].try_into().ok()?),
                }
            }
            TAG_RELEASE_ALL => {
                let s = buf.get(off..off + 4)?;
                off += 4;
                WireEvent::ReleaseAll {
                    event_seq: u32::from_le_bytes(s[0..4].try_into().ok()?),
                }
            }
            _ => return None,
        };
        events.push(ev);
    }
    if off != buf.len() {
        return None;
    }
    Some(InputPacket {
        flags,
        time_us,
        events,
    })
}

/// W3C `KeyboardEvent.code` 静态双向编号表（1..=N）。表外罕见键自动走 Control Stream 兜底。
const KEY_CODES: &[&str] = &[
    // 1..=26: Letters
    "KeyA", "KeyB", "KeyC", "KeyD", "KeyE", "KeyF", "KeyG", "KeyH", "KeyI", "KeyJ", "KeyK", "KeyL",
    "KeyM", "KeyN", "KeyO", "KeyP", "KeyQ", "KeyR", "KeyS", "KeyT", "KeyU", "KeyV", "KeyW", "KeyX",
    "KeyY", "KeyZ",
    // 27..=36: Digits
    "Digit0", "Digit1", "Digit2", "Digit3", "Digit4", "Digit5", "Digit6", "Digit7", "Digit8",
    "Digit9",
    // 37..=60: Function keys
    "F1", "F2", "F3", "F4", "F5", "F6", "F7", "F8", "F9", "F10", "F11", "F12",
    "F13", "F14", "F15", "F16", "F17", "F18", "F19", "F20", "F21", "F22", "F23", "F24",
    // Modifiers
    "ShiftLeft", "ShiftRight", "ControlLeft", "ControlRight", "AltLeft", "AltRight", "MetaLeft",
    "MetaRight",
    // Editing & navigation
    "Enter", "Escape", "Backspace", "Tab", "Space", "CapsLock", "PrintScreen", "ScrollLock",
    "Pause", "Insert", "Home", "PageUp", "Delete", "End", "PageDown", "ArrowRight", "ArrowLeft",
    "ArrowDown", "ArrowUp", "ContextMenu",
    // Punctuation
    "Minus", "Equal", "BracketLeft", "BracketRight", "Backslash", "Semicolon", "Quote",
    "Backquote", "Comma", "Period", "Slash", "IntlBackslash", "IntlRo", "IntlYen",
    // Numpad
    "NumLock", "NumpadDivide", "NumpadMultiply", "NumpadSubtract", "NumpadAdd", "NumpadEnter",
    "Numpad1", "Numpad2", "Numpad3", "Numpad4", "Numpad5", "Numpad6", "Numpad7", "Numpad8",
    "Numpad9", "Numpad0", "NumpadDecimal", "NumpadEqual", "NumpadComma",
    // Media & system
    "AudioVolumeMute", "AudioVolumeDown", "AudioVolumeUp", "MediaTrackNext", "MediaTrackPrevious",
    "MediaStop", "MediaPlayPause",
];

pub fn key_code_to_id(code: &str) -> Option<u16> {
    KEY_CODES
        .iter()
        .position(|&c| c == code)
        .map(|i| (i + 1) as u16)
}

pub fn key_code_from_id(id: u16) -> Option<&'static str> {
    if id == 0 {
        return None;
    }
    KEY_CODES.get((id - 1) as usize).copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_all_input_wire_events() {
        let key_a = key_code_to_id("KeyA").unwrap();
        let meta_l = key_code_to_id("MetaLeft").unwrap();
        let events = vec![
            WireEvent::MouseMove {
                stream: 1,
                seq: 42,
                x_u16: quantize_coord(0.5),
                y_u16: quantize_coord(0.25),
            },
            WireEvent::MouseDelta {
                seq: 43,
                dx: -12,
                dy: 34,
            },
            WireEvent::Wheel {
                seq: 44,
                dx: 15,
                dy: -120,
            },
            WireEvent::MouseButton {
                event_seq: 100,
                button: MouseButton::Right.code() as u8,
                down: true,
            },
            WireEvent::Key {
                event_seq: 101,
                down: true,
                code_id: key_a,
            },
            WireEvent::Key {
                event_seq: 102,
                down: false,
                code_id: meta_l,
            },
            WireEvent::ReleaseAll { event_seq: 103 },
        ];
        let wire = encode_packet(0x01, 123_456_789, &events);
        assert_eq!(wire.len(), HEADER_LEN + 10 + 9 + 9 + 6 + 8 + 8 + 5);
        let decoded = decode_packet(&wire).unwrap();
        assert_eq!(decoded.flags, 0x01);
        assert_eq!(decoded.time_us, 123_456_789);
        assert_eq!(decoded.events, events);
        // Truncated packets fail cleanly
        for cut in 0..wire.len() {
            assert!(decode_packet(&wire[..cut]).is_none(), "cut={cut}");
        }
        // Extra trailing bytes rejected
        let mut extra = wire.clone();
        extra.push(0);
        assert!(decode_packet(&extra).is_none());
        // Conversion back to InputEvent
        assert_eq!(
            events[4].to_input_event(),
            Some(InputEvent::Key {
                code: "KeyA".into(),
                down: true
            })
        );
        assert_eq!(
            events[3].to_input_event(),
            Some(InputEvent::MouseButton {
                button: MouseButton::Right,
                down: true
            })
        );
    }
}
