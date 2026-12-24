import { Channel, invoke } from "@tauri-apps/api/core";
import type { UnlistenFn } from "@tauri-apps/api/event";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";

export interface ScanDropRtcSnapshot {
  roomId: string;
  wsConnected: boolean;
  selfClientId?: string | null;
  peerIds: string[];
}

interface RtcSignalMessage {
  type: string;
  from?: string;
  sid?: string;
  silent?: boolean;
  sdp?: RTCSessionDescriptionInit;
  candidate?: RTCIceCandidateInit | null;
}

interface PeerConnectionState {
  remoteId: string;
  sid: string;
  pc: RTCPeerConnection | null;
  dc: RTCDataChannel | null;
  status: "waiting" | "probing" | "open" | "relay";
  remoteDescSet: boolean;
  pendingRemoteIce: (RTCIceCandidateInit | null)[];
  connectTimer: number | null;
  statsTimer: number | null;
  rxChain: Promise<void>;
  outQueue: (string | ArrayBuffer)[];
}

const RTC_ICE_SERVERS: RTCIceServer[] = [
  { urls: "stun:stun.hitv.com:3478" },
  { urls: "stun:stun.miwifi.com:3478" },
  { urls: "stun:stun.douyucdn.cn:18000" },
  { urls: "stun:stun.cloudflare.com:3478" },
];

const P2P_FRAME_TEXT = 1;
const P2P_FRAME_BINARY = 2;
const P2P_CONNECT_TIMEOUT_MS = 10_000;
const DC_BUFFERED_HIGH_WATER = 1024 * 1024;
const DC_BUFFERED_LOW_WATER = 256 * 1024;

function randomSid(): string {
  const bytes = new Uint8Array(6);
  crypto.getRandomValues(bytes);
  return Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("");
}

function isPrivateOrLocalIp(addr: string): boolean {
  const ip = addr.trim().toLowerCase();
  if (!ip) return false;
  if (ip.endsWith(".local")) return true;
  if (
    ip.startsWith("10.") ||
    ip.startsWith("192.168.") ||
    ip.startsWith("169.254.") ||
    /^172\.(1[6-9]|2\d|3[01])\./.test(ip)
  ) {
    return true;
  }
  return ip.startsWith("fe80:") || ip.startsWith("fc") || ip.startsWith("fd") || ip === "::1";
}

function isTailscaleIp(addr: string): boolean {
  return /^100\.(6[4-9]|[7-9]\d|1[01]\d|12[0-7])\./.test(addr.trim());
}

function isGlobalIpv6(addr: string): boolean {
  const ip = addr.trim().toLowerCase();
  return ip.includes(":") && /^[23][0-9a-f]{0,3}:/.test(ip);
}

/**
 * Keep one WebRTC DataChannel per room peer so account rooms can transfer to
 * several online devices simultaneously. The relay WebSocket only carries
 * signalling. File data sent for a P2P-only account is routed by its peer id.
 */
export class ScanDropRtcBridge {
  private readonly connections = new Map<string, PeerConnectionState>();
  private readonly retryCounts = new Map<string, number>();
  private readonly retryTimers = new Map<string, number>();
  private roomId = "";
  private selfClientId = "";
  private unlistenSignal: UnlistenFn | null = null;
  private unlistenAvailable: UnlistenFn | null = null;
  private started = false;
  private latestSnap: ScanDropRtcSnapshot | null = null;
  private disposed = false;
  private lastNotified = new Set<string>();
  private readonly textDecoder = new TextDecoder();

  async start(): Promise<void> {
    const outChannel = new Channel<ArrayBuffer>();
    outChannel.onmessage = (buf) => this.handleRustOutbound(buf);

    if (this.disposed) return;
    this.unlistenSignal = await getCurrentWebviewWindow().listen<RtcSignalMessage>("scandrop://rtc-signal", (ev) => {
      void this.handleSignal(ev.payload);
    });
    if (this.disposed) {
      this.unlistenSignal();
      this.unlistenSignal = null;
      return;
    }
    const claim = async () => {
      if (this.disposed || this.started) return;
      this.started = await invoke<boolean>("scandrop_p2p_attach", { onOut: outChannel });
      if (this.started && this.latestSnap) this.reconcile(this.latestSnap);
    };
    this.unlistenAvailable = await getCurrentWebviewWindow().listen("scandrop://bridge-available", () => void claim());
    if (this.disposed) { this.unlistenAvailable(); return; }
    await claim();
  }

  reconcile(snap: ScanDropRtcSnapshot): void {
    if (this.disposed) return;
    this.latestSnap = snap;
    if (!this.started) return;

    const nextRoom = snap.roomId || "";
    const nextSelf = snap.selfClientId || "";
    const nextPeers = new Set(snap.peerIds || []);
    if (this.roomId !== nextRoom || this.selfClientId !== nextSelf) this.teardownAll(false);
    this.roomId = nextRoom;
    this.selfClientId = nextSelf;

    if (!snap.wsConnected || !nextSelf) {
      this.teardownAll(false);
      return;
    }

    for (const peerId of this.connections.keys()) {
      if (!nextPeers.has(peerId)) this.teardownPeer(peerId, true);
    }
    for (const peerId of nextPeers) {
      if (this.connections.has(peerId)) continue;
      // Keep the same deterministic offerer rule used by the ScanDrop web peer.
      if (nextSelf < peerId) {
        void this.startOffer(peerId, false);
      } else {
        const state = this.newState(peerId, randomSid(), "waiting");
        this.connections.set(peerId, state);
        this.scheduleTimeout(state);
        // Give an existing offer time to arrive before asking the peer to retry.
        window.setTimeout(() => {
          if (this.connections.get(peerId) === state && state.status === "waiting") {
            this.sendSignal({ type: "rtc-reprobe", to: peerId, sid: state.sid });
          }
        }, 1200);
      }
    }
  }

  dispose(): void {
    this.disposed = true;
    this.teardownAll(true);
    this.unlistenAvailable?.();
    this.unlistenSignal?.();
    this.unlistenSignal = null;
  }

  private newState(remoteId: string, sid: string, status: PeerConnectionState["status"]): PeerConnectionState {
    return {
      remoteId,
      sid,
      pc: null,
      dc: null,
      status,
      remoteDescSet: false,
      pendingRemoteIce: [],
      connectTimer: null,
      statsTimer: null,
      rxChain: Promise.resolve(),
      outQueue: [],
    };
  }

  private sendSignal(payload: Record<string, unknown>): void {
    void invoke("scandrop_rtc_signal", { raw: JSON.stringify(payload) }).catch(() => {});
  }

  private notifyState(connected: boolean, peerId: string, route: string | null): void {
    if (!this.roomId) return;
    const key = `${this.roomId}|${peerId}`;
    if (connected) this.lastNotified.add(key);
    else if (!this.lastNotified.delete(key)) return;
    void invoke("scandrop_p2p_state", {
      roomId: this.roomId,
      connected,
      peerId,
      route,
    }).catch(() => {});
  }

  private clearTimers(state: PeerConnectionState): void {
    if (state.connectTimer !== null) window.clearTimeout(state.connectTimer);
    if (state.statsTimer !== null) window.clearTimeout(state.statsTimer);
    state.connectTimer = null;
    state.statsTimer = null;
  }

  private scheduleTimeout(state: PeerConnectionState): void {
    this.clearTimers(state);
    const sid = state.sid;
    state.connectTimer = window.setTimeout(() => {
      if (this.connections.get(state.remoteId) === state && state.sid === sid && state.status !== "open") {
        this.teardownPeer(state.remoteId, true, true);
      }
    }, P2P_CONNECT_TIMEOUT_MS);
  }

  private teardownPeer(peerId: string, notifyPeer: boolean, preserveFailed = false): void {
    const state = this.connections.get(peerId);
    if (!state) return;
    this.clearTimers(state);
    if (notifyPeer && state.sid) this.sendSignal({ type: "rtc-bye", to: peerId, sid: state.sid });
    const wasOpen = state.status === "open";
    if (state.dc) {
      state.dc.onopen = null;
      state.dc.onmessage = null;
      state.dc.onclose = null;
      state.dc.onerror = null;
      state.dc.onbufferedamountlow = null;
      try { state.dc.close(); } catch {}
      state.dc = null;
    }
    if (state.pc) {
      state.pc.onicecandidate = null;
      state.pc.ondatachannel = null;
      state.pc.onconnectionstatechange = null;
      state.pc.oniceconnectionstatechange = null;
      try { state.pc.close(); } catch {}
      state.pc = null;
    }
    if (preserveFailed) {
      state.status = "relay";
      state.remoteDescSet = false;
      state.pendingRemoteIce = [];
      state.outQueue = [];
      const retries = this.retryCounts.get(peerId) ?? 0;
      if (!this.disposed && retries < 3 && this.roomId && this.selfClientId) {
        this.retryCounts.set(peerId, retries + 1);
        const existingTimer = this.retryTimers.get(peerId);
        if (existingTimer !== undefined) window.clearTimeout(existingTimer);
        const delayMs = 2500 * Math.pow(2, retries);
        const targetRoom = this.roomId;
        const timerId = window.setTimeout(() => {
          this.retryTimers.delete(peerId);
          if (this.disposed || this.roomId !== targetRoom) return;
          const cur = this.connections.get(peerId);
          if (!cur || cur.status !== "relay") return;
          this.connections.delete(peerId);
          if (this.selfClientId < peerId) {
            void this.startOffer(peerId, false);
          } else {
            const nextState = this.newState(peerId, randomSid(), "waiting");
            this.connections.set(peerId, nextState);
            this.scheduleTimeout(nextState);
            this.sendSignal({ type: "rtc-reprobe", to: peerId, sid: nextState.sid });
          }
        }, delayMs);
        this.retryTimers.set(peerId, timerId);
      }
    } else {
      const existingTimer = this.retryTimers.get(peerId);
      if (existingTimer !== undefined) {
        window.clearTimeout(existingTimer);
        this.retryTimers.delete(peerId);
      }
      this.retryCounts.delete(peerId);
      this.connections.delete(peerId);
    }
    if (wasOpen) this.notifyState(false, peerId, null);
  }

  private teardownAll(notifyPeers: boolean): void {
    for (const timer of this.retryTimers.values()) window.clearTimeout(timer);
    this.retryTimers.clear();
    this.retryCounts.clear();
    for (const peerId of [...this.connections.keys()]) this.teardownPeer(peerId, notifyPeers);
  }

  private createPeerConnection(state: PeerConnectionState): RTCPeerConnection {
    const pc = new RTCPeerConnection({
      iceServers: RTC_ICE_SERVERS,
      iceCandidatePoolSize: 4,
      bundlePolicy: "max-bundle",
    });
    state.pc = pc;
    state.remoteDescSet = false;
    state.pendingRemoteIce = [];
    const sid = state.sid;

    pc.onicecandidate = (ev) => {
      if (this.connections.get(state.remoteId) !== state || state.sid !== sid) return;
      this.sendSignal({
        type: "rtc-ice",
        to: state.remoteId,
        sid,
        candidate: ev.candidate ? ev.candidate.toJSON() : null,
      });
    };
    const onStateChange = () => {
      if (this.connections.get(state.remoteId) !== state || state.sid !== sid) return;
      const status = pc.connectionState || pc.iceConnectionState;
      if (status === "failed" || status === "closed") this.teardownPeer(state.remoteId, false, true);
    };
    pc.onconnectionstatechange = onStateChange;
    pc.oniceconnectionstatechange = onStateChange;
    return pc;
  }

  private attachDataChannel(state: PeerConnectionState, dc: RTCDataChannel): void {
    if (this.connections.get(state.remoteId) !== state) {
      try { dc.close(); } catch {}
      return;
    }
    dc.binaryType = "arraybuffer";
    dc.bufferedAmountLowThreshold = DC_BUFFERED_LOW_WATER;
    state.dc = dc;
    dc.onopen = () => {
      if (this.connections.get(state.remoteId) !== state || state.dc !== dc) return;
      this.clearTimers(state);
      state.status = "open";
      this.notifyState(true, state.remoteId, "wan");
      this.flushOutQueue(state);
      void this.detectRoute(state);
      state.statsTimer = window.setTimeout(() => void this.detectRoute(state), 900);
    };
    dc.onbufferedamountlow = () => {
      if (this.connections.get(state.remoteId) === state && state.dc === dc) this.flushOutQueue(state);
    };
    dc.onmessage = (ev) => {
      if (this.connections.get(state.remoteId) !== state) return;
      state.rxChain = state.rxChain.then(async () => {
        if (this.disposed || this.connections.get(state.remoteId) !== state) return;
        try {
          if (typeof ev.data === "string") {
            const message = JSON.parse(ev.data);
            message.from = state.remoteId;
            await invoke("scandrop_p2p_text", { raw: JSON.stringify(message) });
          }
          else if (ev.data instanceof ArrayBuffer) await invoke("scandrop_p2p_binary", ev.data);
          else if (ev.data instanceof Blob) await invoke("scandrop_p2p_binary", await ev.data.arrayBuffer());
        } catch {}
      });
    };
    dc.onclose = () => {
      if (this.connections.get(state.remoteId) === state) this.teardownPeer(state.remoteId, false, true);
    };
    dc.onerror = () => {
      if (this.connections.get(state.remoteId) === state) this.teardownPeer(state.remoteId, false, true);
    };
  }

  private async detectRoute(state: PeerConnectionState): Promise<void> {
    const pc = state.pc;
    if (!pc || this.connections.get(state.remoteId) !== state || state.status !== "open") return;
    try {
      const stats = await pc.getStats();
      if (this.connections.get(state.remoteId) !== state || state.status !== "open") return;
      let selectedPair: Record<string, unknown> | null = null;
      const locals = new Map<string, Record<string, unknown>>();
      const remotes = new Map<string, Record<string, unknown>>();
      stats.forEach((report) => {
        const row = report as unknown as Record<string, unknown>;
        if (row.type === "local-candidate") locals.set(String(row.id), row);
        else if (row.type === "remote-candidate") remotes.set(String(row.id), row);
        else if (row.type === "candidate-pair" && row.state === "succeeded" && (row.selected || row.nominated)) selectedPair = row;
      });
      if (!selectedPair) return;
      const pair = selectedPair as Record<string, unknown>;
      const local = locals.get(String(pair.localCandidateId));
      const remote = remotes.get(String(pair.remoteCandidateId));
      const localAddr = String(local?.address || local?.ip || "");
      const remoteAddr = String(remote?.address || remote?.ip || "");
      let route = "wan";
      if (isTailscaleIp(localAddr) || isTailscaleIp(remoteAddr)) route = "ts";
      else if ((local?.candidateType === "host" && remote?.candidateType === "host") ||
        (isPrivateOrLocalIp(localAddr) && isPrivateOrLocalIp(remoteAddr))) route = "lan";
      else if (isGlobalIpv6(localAddr) && isGlobalIpv6(remoteAddr)) route = "ipv6";
      this.notifyState(true, state.remoteId, route);
    } catch {}
  }

  private handleRustOutbound(buf: ArrayBuffer): void {
    const bytes = new Uint8Array(buf);
    if (bytes.length < 2) return;
    let targets: PeerConnectionState[];
    let item: string | ArrayBuffer;
    if (bytes[0] === P2P_FRAME_TEXT) {
      const text = this.textDecoder.decode(bytes.subarray(1));
      let to: string | undefined;
      try { to = JSON.parse(text).to; } catch {}
      targets = to
        ? [this.connections.get(to)].filter((state): state is PeerConnectionState => !!state)
        : [...this.connections.values()];
      item = text;
    } else if (bytes[0] === P2P_FRAME_BINARY) {
      targets = [...this.connections.values()];
      item = buf.slice(1);
    } else return;
    for (const state of targets) {
      if (state.status === "open" && state.dc?.readyState === "open") {
        state.outQueue.push(item);
        this.flushOutQueue(state);
      }
    }
  }

  private flushOutQueue(state: PeerConnectionState): void {
    const dc = state.dc;
    if (!dc || dc.readyState !== "open") {
      state.outQueue = [];
      return;
    }
    while (state.outQueue.length && dc.bufferedAmount <= DC_BUFFERED_HIGH_WATER) {
      try {
        const item = state.outQueue.shift()!;
        if (typeof item === "string") dc.send(item);
        else dc.send(item);
      }
      catch { this.teardownPeer(state.remoteId, false, true); return; }
    }
  }

  private async addRemoteIce(pc: RTCPeerConnection, candidate: RTCIceCandidateInit | null): Promise<void> {
    try {
      if (candidate === null) await pc.addIceCandidate(null);
      else await pc.addIceCandidate(new RTCIceCandidate(candidate));
    } catch {}
  }

  private async drainPendingIce(state: PeerConnectionState): Promise<void> {
    if (!state.pc || this.connections.get(state.remoteId) !== state || !state.remoteDescSet) return;
    const pending = state.pendingRemoteIce.splice(0);
    for (const candidate of pending) await this.addRemoteIce(state.pc, candidate);
  }

  private async startOffer(remoteId: string, silent: boolean): Promise<void> {
    const state = this.newState(remoteId, randomSid(), "probing");
    this.connections.set(remoteId, state);
    try {
      const pc = this.createPeerConnection(state);
      const dc = pc.createDataChannel("scandrop", { ordered: true });
      this.attachDataChannel(state, dc);
      this.scheduleTimeout(state);
      const offer = await pc.createOffer();
      if (this.connections.get(remoteId) !== state) return;
      await pc.setLocalDescription(offer);
      this.sendSignal({ type: "rtc-offer", to: remoteId, sid: state.sid, silent, sdp: pc.localDescription });
    } catch {
      if (this.connections.get(remoteId) === state) this.teardownPeer(remoteId, false, true);
    }
  }

  private async handleSignal(msg: RtcSignalMessage): Promise<void> {
    if (this.disposed || !this.started || !msg?.type || !msg.from) return;
    const peerId = msg.from;
    if (!this.latestSnap?.peerIds.includes(peerId)) return;

    if (msg.type === "rtc-offer") {
      if (!msg.sdp || !msg.sid) return;
      this.teardownPeer(peerId, false);
      const state = this.newState(peerId, String(msg.sid), "probing");
      this.connections.set(peerId, state);
      try {
        const pc = this.createPeerConnection(state);
        pc.ondatachannel = (ev) => this.attachDataChannel(state, ev.channel);
        this.scheduleTimeout(state);
        await pc.setRemoteDescription(new RTCSessionDescription(msg.sdp));
        if (this.connections.get(peerId) !== state) return;
        state.remoteDescSet = true;
        await this.drainPendingIce(state);
        const answer = await pc.createAnswer();
        if (this.connections.get(peerId) !== state) return;
        await pc.setLocalDescription(answer);
        this.sendSignal({ type: "rtc-answer", to: peerId, sid: state.sid, sdp: pc.localDescription });
      } catch {
        if (this.connections.get(peerId) === state) this.teardownPeer(peerId, false, true);
      }
      return;
    }

    const state = this.connections.get(peerId);
    if (!state || !msg.sid) return;
    if (msg.type === "rtc-answer") {
      if (!state.pc || !msg.sdp || msg.sid !== state.sid) return;
      try {
        await state.pc.setRemoteDescription(new RTCSessionDescription(msg.sdp));
        if (this.connections.get(peerId) !== state) return;
        state.remoteDescSet = true;
        await this.drainPendingIce(state);
      } catch {
        if (this.connections.get(peerId) === state) this.teardownPeer(peerId, false, true);
      }
      return;
    }
    if (msg.type === "rtc-ice") {
      if (!state.pc || msg.sid !== state.sid) return;
      const candidate = msg.candidate === undefined ? null : msg.candidate;
      if (!state.remoteDescSet) state.pendingRemoteIce.push(candidate);
      else await this.addRemoteIce(state.pc, candidate);
      return;
    }
    if (msg.type === "rtc-bye") {
      if (msg.sid === state.sid) this.teardownPeer(peerId, false, true);
      return;
    }
    if (msg.type === "rtc-reprobe" && state.status !== "open" && this.selfClientId < peerId) {
      this.teardownPeer(peerId, false);
      await this.startOffer(peerId, Boolean(msg.silent));
    }
  }
}
