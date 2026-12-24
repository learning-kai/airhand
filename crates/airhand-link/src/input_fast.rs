//! 键鼠 `datagram::INPUT`（kind = 2）零阻塞发送与去重接收引擎（阶段 1）。
//!
//! * **状态覆盖类**（`MouseMove`）：携带单调 `seq`，接收端只执行更新的包，丢包直接跳过，0 队头阻塞；
//! * **增量类**（`MouseDelta` / `Wheel`）：每包携带最近 3 步增量（RED-3），丢 1~2 包时下一包自动补全，接收端按 `seq` 严格去重；
//! * **状态跳变类**（`Key` / `MouseButton` / `ReleaseAll`）：分配单调 `event_seq`，每包捎带最多 4 个未确认离散事件（RED-4），
//!   被控端按 `event_seq` 去重保序执行并通过 `HostDatagram::InputAck` 确认；连丢 4 包以上由轻量定时补发兜底。

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use airhand_proto::datagram;
use airhand_proto::input_dgram::{
    self, InputPacket, WireEvent, decode_packet, encode_packet, key_code_to_id, quantize_coord,
};
use airhand_proto::session::InputEvent;
use bytes::Bytes;
use tracing::debug;

use crate::clock::now_us;
use crate::paths::Paths;
use crate::secure::Sealer;

/// RED 窗口：每包最多捎带最近几个未确认离散事件（按键 / 鼠标按键 / ReleaseAll）
const DISCRETE_RED: usize = 4;
/// 增量类（MouseDelta / Wheel）每包携带的冗余深度
const DELTA_RED: usize = 3;
/// 离散事件未收到确认时，间隔多久定时重传一次（兜底连续 4+ 包全丢的极端情况）
pub const RETRANSMIT_INTERVAL: Duration = Duration::from_millis(25);
/// 单个离散事件最多尝试补发多久（超过说明连接已断或进入过时窗口）
const MAX_UNACKED_AGE: Duration = Duration::from_millis(1500);
/// 接收端乱序缓冲上限（避免极端跳号永久阻塞）
const MAX_REORDER_GAP: u32 = 16;

fn seq_gt(a: u32, b: u32) -> bool {
    a.wrapping_sub(b) as i32 > 0
}

fn seq_le(a: u32, b: u32) -> bool {
    a.wrapping_sub(b) as i32 <= 0
}

/// 纯逻辑状态（便于单元测试）
#[derive(Default)]
struct SenderState {
    mouse_seq: u32,
    delta_seq: u32,
    wheel_seq: u32,
    event_seq: u32,
    recent_deltas: VecDeque<(u32, i16, i16)>,
    recent_wheels: VecDeque<(u32, i16, i16)>,
    unacked_discrete: VecDeque<(u32, Instant, WireEvent)>,
}

impl SenderState {
    fn push_delta(&mut self, dx: i16, dy: i16) -> Vec<WireEvent> {
        self.delta_seq = self.delta_seq.wrapping_add(1);
        if self.recent_deltas.len() == DELTA_RED {
            self.recent_deltas.pop_front();
        }
        self.recent_deltas.push_back((self.delta_seq, dx, dy));
        let mut out = Vec::with_capacity(DISCRETE_RED + DELTA_RED);
        // 先放未确认的离散按键/鼠标按键，再放后续增量移动，保证接收端遇到缺口重传时先恢复按下状态再移动！
        self.append_unacked(&mut out);
        out.extend(
            self.recent_deltas
                .iter()
                .map(|&(seq, dx, dy)| WireEvent::MouseDelta { seq, dx, dy }),
        );
        out
    }

    fn push_wheel(&mut self, dx: i16, dy: i16) -> Vec<WireEvent> {
        self.wheel_seq = self.wheel_seq.wrapping_add(1);
        if self.recent_wheels.len() == DELTA_RED {
            self.recent_wheels.pop_front();
        }
        self.recent_wheels.push_back((self.wheel_seq, dx, dy));
        let mut out = Vec::with_capacity(DISCRETE_RED + DELTA_RED);
        self.append_unacked(&mut out);
        out.extend(
            self.recent_wheels
                .iter()
                .map(|&(seq, dx, dy)| WireEvent::Wheel { seq, dy, dx }),
        );
        out
    }

    fn push_move(&mut self, stream: u8, x: f32, y: f32) -> Vec<WireEvent> {
        self.mouse_seq = self.mouse_seq.wrapping_add(1);
        let mut out = Vec::with_capacity(DISCRETE_RED + 1);
        // 先放未确认的离散按键（如前序包丢失的 MouseButton Down），再放本次最新坐标，杜绝先移动后按下导致拖窗失效！
        self.append_unacked(&mut out);
        out.push(WireEvent::MouseMove {
            stream,
            seq: self.mouse_seq,
            x_u16: quantize_coord(x),
            y_u16: quantize_coord(y),
        });
        out
    }

    fn push_discrete(&mut self, make: impl FnOnce(u32) -> WireEvent, now: Instant) -> Vec<WireEvent> {
        self.event_seq = self.event_seq.wrapping_add(1);
        let ev = make(self.event_seq);
        self.unacked_discrete.push_back((self.event_seq, now, ev));
        while self.unacked_discrete.len() > 32 {
            self.unacked_discrete.pop_front();
        }
        let mut out = Vec::with_capacity(DISCRETE_RED);
        self.append_unacked(&mut out);
        out
    }

    fn append_unacked(&self, out: &mut Vec<WireEvent>) {
        // 发送最早的未确认事件（最多 DISCRETE_RED 个），保证接收端遇到缺口时先补最旧的
        for &(_, _, ev) in self.unacked_discrete.iter().take(DISCRETE_RED) {
            out.push(ev);
        }
    }

    fn ack(&mut self, ack_seq: u32) {
        while self
            .unacked_discrete
            .front()
            .is_some_and(|&(s, _, _)| seq_le(s, ack_seq))
        {
            self.unacked_discrete.pop_front();
        }
    }

    fn retransmit(&mut self, now: Instant) -> Option<Vec<WireEvent>> {
        while self
            .unacked_discrete
            .front()
            .is_some_and(|&(_, at, _)| now.saturating_duration_since(at) > MAX_UNACKED_AGE)
        {
            self.unacked_discrete.pop_front();
        }
        if self.unacked_discrete.is_empty() {
            return None;
        }
        let mut out = Vec::with_capacity(DISCRETE_RED);
        self.append_unacked(&mut out);
        Some(out)
    }

    fn has_unacked(&self) -> bool {
        !self.unacked_discrete.is_empty()
    }
}

/// 控制端 `datagram::INPUT` 发送端。未协商开启前（对方为旧版或尚未收到 `HostHello`）保持关闭，
/// 调用方自动回退 `SessionLane::Control`。
#[derive(Clone)]
pub struct InputDatagramSender(Arc<SharedSender>);

struct SharedSender {
    session_id: u64,
    paths: Paths,
    sealer: Mutex<Sealer>,
    state: Mutex<SenderState>,
    enabled: AtomicBool,
    wake_retx: tokio::sync::Notify,
}

impl InputDatagramSender {
    pub fn new(session_id: u64, paths: Paths, sealer: Sealer) -> Self {
        Self(Arc::new(SharedSender {
            session_id,
            paths,
            sealer: Mutex::new(sealer),
            state: Mutex::default(),
            enabled: AtomicBool::new(false),
            wake_retx: tokio::sync::Notify::new(),
        }))
    }

    pub fn set_enabled(&self, on: bool) {
        self.0.enabled.store(on, Ordering::Release);
    }

    pub fn is_enabled(&self) -> bool {
        self.0.enabled.load(Ordering::Acquire)
    }

    pub fn on_ack(&self, ack_seq: u32) {
        self.0.state.lock().unwrap().ack(ack_seq);
    }

    /// 尝试走 `datagram::INPUT` 发送单个事件；若未开启、或事件无法编码进数据报（如 `Text`/`Touch`/`System`/生僻键名）则返回 `false`，由调用方回退控制流。
    pub fn try_send_event(&self, ev: &InputEvent) -> bool {
        if !self.is_enabled() {
            return false;
        }
        let events = match ev {
            InputEvent::MouseMove { x, y, stream } => {
                self.0.state.lock().unwrap().push_move(*stream, *x, *y)
            }
            InputEvent::MouseDelta { dx, dy } => {
                let Ok(dx) = i16::try_from(*dx) else {
                    return false;
                };
                let Ok(dy) = i16::try_from(*dy) else {
                    return false;
                };
                self.0.state.lock().unwrap().push_delta(dx, dy)
            }
            InputEvent::Wheel { dx, dy } => self.0.state.lock().unwrap().push_wheel(*dx, *dy),
            InputEvent::MouseButton { button, down } => {
                if !button.is_known() {
                    return false;
                }
                let code = button.code() as u8;
                let evs = self.0.state.lock().unwrap().push_discrete(
                    |event_seq| WireEvent::MouseButton {
                        event_seq,
                        button: code,
                        down: *down,
                    },
                    Instant::now(),
                );
                self.0.wake_retx.notify_one();
                evs
            }
            InputEvent::Key { code, down } => {
                let Some(code_id) = key_code_to_id(code) else {
                    return false;
                };
                let evs = self.0.state.lock().unwrap().push_discrete(
                    |event_seq| WireEvent::Key {
                        event_seq,
                        down: *down,
                        code_id,
                    },
                    Instant::now(),
                );
                self.0.wake_retx.notify_one();
                evs
            }
            InputEvent::ReleaseAll => {
                let evs = self
                    .0
                    .state
                    .lock()
                    .unwrap()
                    .push_discrete(|event_seq| WireEvent::ReleaseAll { event_seq }, Instant::now());
                self.0.wake_retx.notify_one();
                evs
            }
            InputEvent::Text { .. } | InputEvent::Touch { .. } | InputEvent::System { .. } => {
                return false;
            }
        };
        self.send_wire(&events);
        true
    }

    /// 尝试整批走 `datagram::INPUT`；将同批事件（例如 `[MouseMove(hit), MouseButton(Down)]`）合并进同一个原子数据报发出，
    /// 彻底杜绝点击按下或松开与坐标分拆成两包在网络上乱序/丢包导致的拖窗落空或缩放粘滞。
    pub fn try_send_batch(&self, events: &[InputEvent]) -> bool {
        if !self.is_enabled() || events.is_empty() {
            return false;
        }
        let all_fast = events.iter().all(|e| match e {
            InputEvent::MouseMove { .. }
            | InputEvent::Wheel { .. }
            | InputEvent::ReleaseAll => true,
            InputEvent::MouseDelta { dx, dy } => i16::try_from(*dx).is_ok() && i16::try_from(*dy).is_ok(),
            InputEvent::MouseButton { button, .. } => button.is_known(),
            InputEvent::Key { code, .. } => key_code_to_id(code).is_some(),
            _ => false,
        });
        if !all_fast {
            return false;
        }
        if events.len() == 1 {
            return self.try_send_event(&events[0]);
        }

        let now = Instant::now();
        let mut has_new_discrete = false;
        let wire_batches: Vec<Vec<WireEvent>> = {
            let mut st = self.0.state.lock().unwrap();
            let mut chunks: Vec<Vec<WireEvent>> = Vec::new();
            let mut cur: Vec<WireEvent> = Vec::with_capacity(DISCRETE_RED + events.len());
            let mut cur_bytes = input_dgram::HEADER_LEN;
            // 包头先捎带旧的未确认离散事件，确保接收端先补齐历史缺口再执行本批坐标与按键
            st.append_unacked(&mut cur);
            for w in &cur {
                cur_bytes += w.encoded_len();
            }

            let mut push_one = |w: WireEvent, st_ref: &SenderState| {
                let len = w.encoded_len();
                if cur.len() >= 240 || cur_bytes + len > MAX_INPUT_PLAIN {
                    chunks.push(std::mem::take(&mut cur));
                    cur_bytes = input_dgram::HEADER_LEN;
                    st_ref.append_unacked(&mut cur);
                    for u in &cur {
                        cur_bytes += u.encoded_len();
                    }
                }
                cur.push(w);
                cur_bytes += len;
            };

            for ev in events {
                match ev {
                    InputEvent::MouseMove { x, y, stream } => {
                        st.mouse_seq = st.mouse_seq.wrapping_add(1);
                        let w = WireEvent::MouseMove {
                            stream: *stream,
                            seq: st.mouse_seq,
                            x_u16: quantize_coord(*x),
                            y_u16: quantize_coord(*y),
                        };
                        push_one(w, &st);
                    }
                    InputEvent::MouseDelta { dx, dy } => {
                        let (Ok(dx), Ok(dy)) = (i16::try_from(*dx), i16::try_from(*dy)) else {
                            continue;
                        };
                        let seq = st.delta_seq.wrapping_add(1);
                        st.delta_seq = seq;
                        if st.recent_deltas.len() == DELTA_RED {
                            st.recent_deltas.pop_front();
                        }
                        st.recent_deltas.push_back((seq, dx, dy));
                        for &(seq, rdx, rdy) in &st.recent_deltas {
                            push_one(WireEvent::MouseDelta { seq, dx: rdx, dy: rdy }, &st);
                        }
                    }
                    InputEvent::Wheel { dx, dy } => {
                        let seq = st.wheel_seq.wrapping_add(1);
                        st.wheel_seq = seq;
                        if st.recent_wheels.len() == DELTA_RED {
                            st.recent_wheels.pop_front();
                        }
                        st.recent_wheels.push_back((seq, *dx, *dy));
                        for &(seq, rdx, rdy) in &st.recent_wheels {
                            push_one(WireEvent::Wheel { seq, dx: rdx, dy: rdy }, &st);
                        }
                    }
                    InputEvent::MouseButton { button, down } => {
                        let code = button.code() as u8;
                        let eseq = st.event_seq.wrapping_add(1);
                        st.event_seq = eseq;
                        let w = WireEvent::MouseButton {
                            event_seq: eseq,
                            button: code,
                            down: *down,
                        };
                        st.unacked_discrete.push_back((eseq, now, w));
                        while st.unacked_discrete.len() > 32 {
                            st.unacked_discrete.pop_front();
                        }
                        has_new_discrete = true;
                        push_one(w, &st);
                    }
                    InputEvent::Key { code, down } => {
                        let Some(code_id) = key_code_to_id(code) else {
                            continue;
                        };
                        let eseq = st.event_seq.wrapping_add(1);
                        st.event_seq = eseq;
                        let w = WireEvent::Key {
                            event_seq: eseq,
                            down: *down,
                            code_id,
                        };
                        st.unacked_discrete.push_back((eseq, now, w));
                        while st.unacked_discrete.len() > 32 {
                            st.unacked_discrete.pop_front();
                        }
                        has_new_discrete = true;
                        push_one(w, &st);
                    }
                    InputEvent::ReleaseAll => {
                        let eseq = st.event_seq.wrapping_add(1);
                        st.event_seq = eseq;
                        let w = WireEvent::ReleaseAll {
                            event_seq: eseq,
                        };
                        st.unacked_discrete.push_back((eseq, now, w));
                        while st.unacked_discrete.len() > 32 {
                            st.unacked_discrete.pop_front();
                        }
                        has_new_discrete = true;
                        push_one(w, &st);
                    }
                    _ => {}
                }
            }
            if !cur.is_empty() {
                chunks.push(cur);
            }
            chunks
        };

        if has_new_discrete {
            self.0.wake_retx.notify_one();
        }
        for chunk in &wire_batches {
            self.send_wire(chunk);
        }
        true
    }

    fn send_wire(&self, events: &[WireEvent]) {
        if events.is_empty() {
            return;
        }
        let plain = encode_packet(0, now_us(), events);
        let sealed = {
            let mut sealer = self.0.sealer.lock().unwrap();
            match sealer.seal_datagram(self.0.session_id, datagram::INPUT, &plain) {
                Ok(b) => Bytes::from(b),
                Err(e) => {
                    debug!("can't seal input datagram: {e:#}");
                    return;
                }
            }
        };
        self.0.paths.send_datagram(sealed);
    }

    /// 后台补发循环：仅当存在未确认离散事件时才每 25ms 唤醒重传，空闲时零 CPU/定时器唤醒。
    pub async fn run_retransmit(&self) {
        loop {
            if !self.0.state.lock().unwrap().has_unacked() {
                self.0.wake_retx.notified().await;
            }
            tokio::time::sleep(RETRANSMIT_INTERVAL).await;
            let batch = self.0.state.lock().unwrap().retransmit(Instant::now());
            if let Some(events) = batch {
                self.send_wire(&events);
            }
        }
    }
}

/// 被控端 `datagram::INPUT` 去重与保序接收状态机。
pub struct InputDatagramReceiver {
    last_mouse_seq: u32,
    last_delta_seq: u32,
    last_wheel_seq: u32,
    /// 已按序交付给注入器的最大离散事件序号
    delivered_event_seq: u32,
    /// 乱序早到的离散事件暂存表
    pending_discrete: BTreeMap<u32, InputEvent>,
}

impl Default for InputDatagramReceiver {
    fn default() -> Self {
        Self {
            last_mouse_seq: 0,
            last_delta_seq: 0,
            last_wheel_seq: 0,
            delivered_event_seq: 0,
            pending_discrete: BTreeMap::new(),
        }
    }
}

/// 一次解码得到的可立即注入事件及需要回传的累积 `InputAck` 序号
pub struct DecodedInput {
    pub time_us: u64,
    pub events: Vec<InputEvent>,
    pub ack_seq: Option<u32>,
}

impl InputDatagramReceiver {
    pub fn receive(&mut self, plain: &[u8]) -> Option<DecodedInput> {
        let pkt = decode_packet(plain)?;
        Some(self.apply(pkt))
    }

    pub fn apply(&mut self, pkt: InputPacket) -> DecodedInput {
        let mut events = Vec::with_capacity(pkt.events.len());
        let mut saw_discrete = false;

        let flush_ready_discrete = |this: &mut Self, out: &mut Vec<InputEvent>| {
            if let Some(&max_seq) = this.pending_discrete.keys().next_back()
                && max_seq.wrapping_sub(this.delivered_event_seq) > MAX_REORDER_GAP
            {
                this.delivered_event_seq = max_seq.wrapping_sub(1);
                let floor = this.delivered_event_seq;
                this.pending_discrete.retain(|&k, _| seq_gt(k, floor));
            }
            loop {
                let next = this.delivered_event_seq.wrapping_add(1);
                if let Some(ie) = this.pending_discrete.remove(&next) {
                    this.delivered_event_seq = next;
                    out.push(ie);
                } else {
                    break;
                }
            }
        };

        for ev in pkt.events {
            match ev {
                WireEvent::MouseMove { seq, .. } => {
                    if seq_gt(seq, self.last_mouse_seq) {
                        self.last_mouse_seq = seq;
                        if let Some(ie) = ev.to_input_event() {
                            events.push(ie);
                        }
                    }
                }
                WireEvent::MouseDelta { seq, .. } => {
                    if seq_gt(seq, self.last_delta_seq) {
                        self.last_delta_seq = seq;
                        if let Some(ie) = ev.to_input_event() {
                            events.push(ie);
                        }
                    }
                }
                WireEvent::Wheel { seq, .. } => {
                    if seq_gt(seq, self.last_wheel_seq) {
                        self.last_wheel_seq = seq;
                        if let Some(ie) = ev.to_input_event() {
                            events.push(ie);
                        }
                    }
                }
                WireEvent::MouseButton { event_seq, .. }
                | WireEvent::Key { event_seq, .. }
                | WireEvent::ReleaseAll { event_seq } => {
                    saw_discrete = true;
                    if seq_le(event_seq, self.delivered_event_seq) {
                        continue;
                    }
                    if let Some(ie) = ev.to_input_event() {
                        self.pending_discrete.insert(event_seq, ie);
                        // 立即在包内当前位置交付所有连续就绪的离散事件，严格保持与包内前后 MouseMove 的相对顺序！
                        flush_ready_discrete(self, &mut events);
                    }
                }
            }
        }

        flush_ready_discrete(self, &mut events);

        let ack_seq = (saw_discrete && self.delivered_event_seq != 0)
            .then_some(self.delivered_event_seq);
        DecodedInput {
            time_us: pkt.time_us,
            events,
            ack_seq,
        }
    }
}

/// 检查一包原始密文是否超过 `datagram::INPUT` 允许的最大明文长度
pub const MAX_INPUT_PLAIN: usize =
    datagram::MAX - datagram::HEADER - airhand_proto::handshake::SEAL_OVERHEAD;

/// 辅助校验：仅测试和日志用
pub fn is_valid_input_packet(plain: &[u8]) -> bool {
    plain.len() <= MAX_INPUT_PLAIN && plain.len() >= input_dgram::HEADER_LEN
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mouse_move_ignores_out_of_order_and_stale() {
        let mut s = SenderState::default();
        let mut r = InputDatagramReceiver::default();
        let p1 = encode_packet(0, 10, &s.push_move(0, 0.1, 0.2));
        let p2 = encode_packet(0, 20, &s.push_move(0, 0.5, 0.6));
        // p2 arrives first
        let d2 = r.receive(&p2).unwrap();
        assert_eq!(d2.events.len(), 1);
        // p1 arrives late -> dropped cleanly
        let d1 = r.receive(&p1).unwrap();
        assert!(d1.events.is_empty());
    }

    #[test]
    fn mouse_delta_red3_recovers_lost_packets_without_duplication() {
        let mut s = SenderState::default();
        let mut r = InputDatagramReceiver::default();
        let _lost1 = encode_packet(0, 10, &s.push_delta(5, -2));
        let _lost2 = encode_packet(0, 20, &s.push_delta(3, 1));
        let p3 = encode_packet(0, 30, &s.push_delta(4, 0));
        // Even with 2 consecutive packets lost, p3 carries all 3 deltas in order!
        let d3 = r.receive(&p3).unwrap();
        assert_eq!(
            d3.events,
            vec![
                InputEvent::MouseDelta { dx: 5, dy: -2 },
                InputEvent::MouseDelta { dx: 3, dy: 1 },
                InputEvent::MouseDelta { dx: 4, dy: 0 },
            ]
        );
        // Next packet repeats deltas 2 & 3 -> only delta 4 executes
        let p4 = encode_packet(0, 40, &s.push_delta(-1, 2));
        let d4 = r.receive(&p4).unwrap();
        assert_eq!(d4.events, vec![InputEvent::MouseDelta { dx: -1, dy: 2 }]);
    }

    #[test]
    fn discrete_keys_red4_survive_three_consecutive_drops_and_ack_prunes() {
        let mut s = SenderState::default();
        let mut r = InputDatagramReceiver::default();
        let now = Instant::now();
        let ka = key_code_to_id("KeyA").unwrap();
        let kb = key_code_to_id("KeyB").unwrap();
        let _drop1 = s.push_discrete(|event_seq| WireEvent::Key { event_seq, down: true, code_id: ka }, now);
        let _drop2 = s.push_discrete(|event_seq| WireEvent::Key { event_seq, down: false, code_id: ka }, now);
        let _drop3 = s.push_discrete(|event_seq| WireEvent::Key { event_seq, down: true, code_id: kb }, now);
        let p4 = encode_packet(
            0,
            100,
            &s.push_discrete(|event_seq| WireEvent::Key { event_seq, down: false, code_id: kb }, now),
        );
        let dec = r.receive(&p4).unwrap();
        assert_eq!(dec.ack_seq, Some(4));
        assert_eq!(
            dec.events,
            vec![
                InputEvent::Key { code: "KeyA".into(), down: true },
                InputEvent::Key { code: "KeyA".into(), down: false },
                InputEvent::Key { code: "KeyB".into(), down: true },
                InputEvent::Key { code: "KeyB".into(), down: false },
            ]
        );
        // Duplicate delivery produces zero duplicate key injections
        let dup = r.receive(&p4).unwrap();
        assert!(dup.events.is_empty());
        assert_eq!(dup.ack_seq, Some(4));
        // Ack prunes unacked queue
        s.ack(4);
        assert!(!s.has_unacked());
    }

    #[test]
    fn batch_preserves_exact_move_and_button_order_for_window_drag_and_resize() {
        use airhand_proto::session::MouseButton;
        let mut s = SenderState::default();
        let mut r = InputDatagramReceiver::default();
        let now = Instant::now();

        // Simulate clicking and dragging a window border: [MouseMove(border), MouseButton(Left, down)]
        s.mouse_seq = s.mouse_seq.wrapping_add(1);
        let mv1 = WireEvent::MouseMove {
            stream: 0,
            seq: s.mouse_seq,
            x_u16: quantize_coord(0.5),
            y_u16: quantize_coord(0.5),
        };
        s.event_seq = s.event_seq.wrapping_add(1);
        let down = WireEvent::MouseButton {
            event_seq: s.event_seq,
            button: MouseButton::Left.code() as u8,
            down: true,
        };
        s.unacked_discrete.push_back((s.event_seq, now, down));
        let p_click = encode_packet(0, 100, &[mv1, down]);

        // Simulate packet loss of p_click, followed by a drag MouseMove:
        // push_move prepends unacked `down` BEFORE the new move so Windows receives button-down BEFORE drag!
        let drag_wire = s.push_move(0, 0.75, 0.5);
        let p_drag = encode_packet(0, 110, &drag_wire);
        let dec = r.receive(&p_drag).unwrap();
        assert_eq!(dec.events.len(), 2);
        assert_eq!(
            dec.events[0],
            InputEvent::MouseButton {
                button: MouseButton::Left,
                down: true,
            }
        );
        assert!(matches!(dec.events[1], InputEvent::MouseMove { .. }));

        // And when p_click is NOT lost, `[MouseMove, MouseButton]` stays in exact `[MouseMove, MouseButton]` order!
        let mut r2 = InputDatagramReceiver::default();
        let dec2 = r2.receive(&p_click).unwrap();
        assert_eq!(dec2.events.len(), 2);
        assert!(matches!(dec2.events[0], InputEvent::MouseMove { .. }));
        assert_eq!(
            dec2.events[1],
            InputEvent::MouseButton {
                button: MouseButton::Left,
                down: true,
            }
        );
    }
}
