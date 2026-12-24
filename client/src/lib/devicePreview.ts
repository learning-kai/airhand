// 设备列表混合在线判断与加密缩略图预载服务：
// 1. 优先订阅中转服务器推送的 DevicePresence（#372 轻量毫秒级在线/离线状态，即使关闭预览开关也实时生效）；
// 2. 兼容老版本中转服务器与局域网/Tailscale 直连设备：未知状态或在线设备自动发起轻量静默 E2EE 探测（transferOnly=true，
//    Windows 端零唤醒 GDI 快照），对同账号免配对设备也支持无需本地缓存 hostKey 直接拉取预览；
// 3. 活跃会话切换/结束时将已解码的非锁屏画面写回内存级账号隔离预览缓存（绝不落盘明文 localStorage）；
// 4. 并发受限（最多 2 路）、45 秒新鲜度缓存、按账号隔离、离开页面/切后台暂停、登出自动清空。
import { useSyncExternalStore } from "react";
import {
  api,
  toProblem,
  type DevicePresence,
  type DiscoveredHost,
  type FsResp,
  type SavedDevice,
  type SessionEvent,
  type WatchedDevice,
} from "./api";
import { presetSettings } from "./presets";
import type { RemoteSession } from "./session";
import { store } from "./store";

export type PreviewStatus = "idle" | "probing" | "online" | "locked" | "offline";

export interface DevicePreviewEntry {
  status: PreviewStatus;
  /** `data:image/jpeg;base64,...` 加密拉取或实时会话截取的低分辨率缩略图 */
  imageUrl: string | null;
  width: number;
  height: number;
  updatedAt: number;
}

const EMPTY_ENTRY: DevicePreviewEntry = Object.freeze({
  status: "idle",
  imageUrl: null,
  width: 0,
  height: 0,
  updatedAt: 0,
});

const PREVIEW_TTL_MS = 45_000;
const PROBE_CONNECT_TIMEOUT_MS = 7_000;
const SNAPSHOT_TIMEOUT_MS = 4_500;
const MAX_CONCURRENCY = 2;
const MAX_WATCHED = 128;

const ONLINE_PAIRING_PROBLEMS = new Set([
  "pairingRequired",
  "pairingFailed",
  "pairingUnavailable",
  "hostKeyChanged",
]);
const OFFLINE_PROBLEMS = new Set(["hostOffline", "codeNotFound"]);

let cacheScope = "";
let cache = new Map<string, DevicePreviewEntry>();
/** 服务器实时推送的在线状态：code(6位数字) -> true(在线) / false(离线) */
let serverPresence = new Map<number, boolean>();
/** 局域网/Tailscale 扫描发现的在线 hostKey -> 发现时间戳 */
let lanOnlineKeys = new Map<string, number>();
const inFlight = new Set<string>();
const pendingQueue: { key: string; device: SavedDevice; force: boolean }[] = [];
let activeWorkers = 0;
let queueActive = false;
let activeConsumers = 0;
let generation = 0;
let watchGeneration = 0;
let lastWatchSignature = "";
const listeners = new Set<() => void>();
let hostOnlineUnsub: (() => void) | null = null;
let presenceUnsub: (() => void) | null = null;
let serverUnsub: (() => void) | null = null;
let visibilityBound = false;
let knownDevicesByCode = new Map<number, SavedDevice>();

function onVisibilityChange() {
  if (!document.hidden && queueActive) {
    pumpQueue();
  }
}

function emit() {
  for (const fn of listeners) fn();
}

function currentScope(): string {
  const acc = store.get().account;
  return acc?.enabled ? (acc.loggedIn ? `u:${acc.userId}` : "u:out") : "local";
}

function ensureScope() {
  const scope = currentScope();
  if (scope !== cacheScope) {
    cacheScope = scope;
    generation++;
    cache = new Map();
    serverPresence = new Map();
    lanOnlineKeys = new Map();
    inFlight.clear();
    pendingQueue.length = 0;
    lastWatchSignature = "";
    emit();
  }
}

function parseSixDigitCode(code: string): number | null {
  if (!/^\d{6}$/.test(code.trim())) return null;
  const n = Number(code.trim());
  return Number.isFinite(n) && n >= 0 && n <= 999_999 ? n : null;
}

export function previewKeyOf(d: Pick<SavedDevice, "code" | "hostKey">): string {
  const k = d.hostKey?.trim().toLowerCase();
  return k ? `k:${k}` : `c:${d.code.trim()}`;
}

function canSilentProbe(device: SavedDevice): boolean {
  if (device.hostKey?.trim()) return true;
  // 同账号免配对设备即使尚未缓存本地 hostKey，也能凭账号租约静默建立加密预览会话
  const acc = store.get().account;
  if (acc?.enabled && acc.loggedIn) return true;
  return false;
}

function findLiveSession(d: SavedDevice): RemoteSession | undefined {
  const key = d.hostKey?.trim().toLowerCase();
  return store
    .get()
    .sessions.find(
      (s) =>
        s.state === "live" &&
        s.sid !== null &&
        (s.code === d.code || s.directAddr === d.code || (!!key && s.hostKey?.trim().toLowerCase() === key)),
    );
}

function setEntry(key: string, patch: Partial<DevicePreviewEntry>) {
  const prev = cache.get(key) ?? EMPTY_ENTRY;
  const next: DevicePreviewEntry = {
    status: patch.status ?? prev.status,
    imageUrl: patch.imageUrl !== undefined ? patch.imageUrl : prev.imageUrl,
    width: patch.width !== undefined ? patch.width : prev.width,
    height: patch.height !== undefined ? patch.height : prev.height,
    updatedAt: patch.updatedAt !== undefined ? patch.updatedAt : prev.updatedAt,
  };
  cache.set(key, next);
  emit();
}

function applyPresenceSnapshot(snap: DevicePresence) {
  ensureScope();
  if (snap.generation !== watchGeneration) return;
  const prevMap = serverPresence;
  const nextMap = new Map<number, boolean>();
  for (const code of snap.online) nextMap.set(code, true);
  for (const code of snap.offline) nextMap.set(code, false);
  serverPresence = nextMap;

  const previewOn = store.get().devicePreview;
  for (const [numCode, isOnline] of nextMap) {
    const dev = knownDevicesByCode.get(numCode);
    if (!dev) continue;
    const key = previewKeyOf(dev);
    const cur = cache.get(key);
    if (!isOnline) {
      if (!findLiveSession(dev)) {
        setEntry(key, { status: "offline", updatedAt: Date.now() });
      }
    } else {
      const wasOffline = prevMap.get(numCode) === false || cur?.status === "offline";
      if (!cur || cur.status === "idle" || cur.status === "offline") {
        setEntry(key, { status: "online" });
      }
      if (previewOn && queueActive && (wasOffline || !cur?.imageUrl || Date.now() - cur.updatedAt >= PREVIEW_TTL_MS)) {
        enqueueDevicePreview(dev, wasOffline);
      }
    }
  }
  emit();
}

function syncServerWatch(devices: SavedDevice[]) {
  const watched: WatchedDevice[] = [];
  for (const d of devices) {
    if (watched.length >= MAX_WATCHED) break;
    const num = parseSixDigitCode(d.code);
    if (num !== null && d.resume && d.resume.length === 16) {
      watched.push({ code: num, resume: d.resume });
    }
  }
  const serverConnected = store.get().server.state === "connected";
  const sig = `${serverConnected ? "1" : "0"}|${watched.map((w) => w.code).join(",")}`;
  if (sig === lastWatchSignature) return;
  lastWatchSignature = sig;
  if (!serverConnected) {
    if (serverPresence.size > 0) {
      serverPresence = new Map();
      emit();
    }
    return;
  }
  watchGeneration = (watchGeneration + 1) >>> 0 || 1;
  void api.watchDevices(watchGeneration, watched).catch(() => {});
}

function requestSnapshotOverSid(
  sid: number,
  subscribeEvent: (cb: (ev: SessionEvent) => void) => () => void,
): Promise<Extract<FsResp, { kind: "snapshot" }> | null> {
  return new Promise((resolve) => {
    const reqId = Math.floor(Math.random() * 0x3fffffff) + 1;
    let settled = false;
    const done = (val: Extract<FsResp, { kind: "snapshot" }> | null) => {
      if (settled) return;
      settled = true;
      window.clearTimeout(timer);
      unsub();
      resolve(val);
    };
    const unsub = subscribeEvent((ev) => {
      if (ev.type === "fs" && ev.reqId === reqId) {
        done(ev.resp.kind === "snapshot" ? ev.resp : null);
      } else if (ev.type === "closed") {
        done(null);
      }
    });
    const timer = window.setTimeout(() => done(null), SNAPSHOT_TIMEOUT_MS);
    void api
      .command({
        cmd: "fs",
        sid,
        reqId,
        req: { op: "snapshot", maxWidth: 480, quality: 70 },
      })
      .catch(() => done(null));
  });
}

async function probeOne(device: SavedDevice, gen: number): Promise<void> {
  const key = previewKeyOf(device);
  const live = findLiveSession(device);
  if (live && live.sid !== null) {
    const liveStatus: PreviewStatus = live.hostLocked ? "locked" : "online";
    if (live.supportsPreview) {
      const snap = await requestSnapshotOverSid(live.sid, (cb) => live.addEventListener(cb));
      if (gen !== generation) return;
      const nextStatus: PreviewStatus = snap?.locked || live.hostLocked ? "locked" : "online";
      if (snap && snap.data) {
        setEntry(key, {
          status: nextStatus,
          imageUrl: `data:image/jpeg;base64,${snap.data}`,
          width: snap.width,
          height: snap.height,
          updatedAt: Date.now(),
        });
      } else {
        setEntry(key, { status: nextStatus, updatedAt: Date.now() });
      }
      return;
    }
    setEntry(key, { status: liveStatus, updatedAt: Date.now() });
    return;
  }

  // 如果服务器在线状态已明确报告离线，无需浪费 7s 发起 E2EE 探测
  const numCode = parseSixDigitCode(device.code);
  if (numCode !== null && serverPresence.get(numCode) === false) {
    setEntry(key, { status: "offline", updatedAt: Date.now() });
    return;
  }

  if (!canSilentProbe(device)) {
    return;
  }

  const prev = cache.get(key);
  if (!prev || prev.status === "idle") {
    setEntry(key, { status: "probing" });
  }

  const canvas = document.createElement("canvas");
  canvas.width = 2;
  canvas.height = 2;
  const view = api.view(canvas, {
    size: () => {},
    cursor: () => {},
    undecodable: () => {},
    recovered: () => {},
    stats: () => {},
  });

  const eventListeners = new Set<(ev: SessionEvent) => void>();
  let helloSupportsPreview: boolean | null = null;
  let helloResolve: ((ok: boolean) => void) | null = null;
  const helloPromise = new Promise<boolean>((resolve) => {
    helloResolve = resolve;
  });

  const onEvent = (ev: SessionEvent) => {
    if (ev.type === "hello") {
      helloSupportsPreview = ev.supportsPreview === true;
      helloResolve?.(true);
    } else if (ev.type === "closed") {
      helloResolve?.(false);
    }
    for (const cb of eventListeners) cb(ev);
  };

  let sid: number | null = null;
  let timedOut = false;
  try {
    const opts = {
      resume: device.resume,
      hostKey: device.hostKey,
      pairing: null,
      settings: presetSettings("balanced", "h264"),
      audio: false,
      transferOnly: true,
    };
    const connectPromise = device.code.includes(":")
      ? api.connectDirect(device.code, opts, view, onEvent, false)
      : api.connect(device.code, opts, view, onEvent, false);
    void connectPromise.then(
      (late) => {
        if (timedOut) {
          void api.command({ cmd: "disconnect", sid: late.sid }).catch(() => {});
        }
      },
      () => {},
    );
    const info = await Promise.race([
      connectPromise,
      new Promise<null>((resolve) =>
        window.setTimeout(() => {
          timedOut = true;
          resolve(null);
        }, PROBE_CONNECT_TIMEOUT_MS),
      ),
    ]);
    if (!info) {
      if (gen === generation) {
        const knownOnline = numCode !== null && serverPresence.get(numCode) === true;
        setEntry(key, { status: knownOnline ? "online" : "offline", updatedAt: Date.now() });
      }
      return;
    }
    sid = info.sid;
    if (gen !== generation || !store.get().devicePreview) {
      return;
    }

    if (helloSupportsPreview === null) {
      await Promise.race([
        helloPromise,
        new Promise<boolean>((resolve) => window.setTimeout(() => resolve(false), 1_800)),
      ]);
    }
    if (gen !== generation) return;

    if (helloSupportsPreview) {
      const snap = await requestSnapshotOverSid(sid, (cb) => {
        eventListeners.add(cb);
        return () => void eventListeners.delete(cb);
      });
      if (gen !== generation) return;
      const nextStatus: PreviewStatus = snap?.locked ? "locked" : "online";
      if (snap && snap.data) {
        setEntry(key, {
          status: nextStatus,
          imageUrl: `data:image/jpeg;base64,${snap.data}`,
          width: snap.width,
          height: snap.height,
          updatedAt: Date.now(),
        });
      } else {
        setEntry(key, { status: nextStatus, updatedAt: Date.now() });
      }
    } else {
      setEntry(key, { status: "online", updatedAt: Date.now() });
    }
  } catch (err) {
    if (gen === generation) {
      const prob = toProblem(err);
      if (ONLINE_PAIRING_PROBLEMS.has(prob.kind)) {
        // 对方在线，仅需交互式配对
        setEntry(key, { status: "online", updatedAt: Date.now() });
      } else if (OFFLINE_PROBLEMS.has(prob.kind)) {
        setEntry(key, { status: "offline", updatedAt: Date.now() });
      } else {
        const knownOnline = numCode !== null && serverPresence.get(numCode) === true;
        setEntry(key, { status: knownOnline ? "online" : "offline", updatedAt: Date.now() });
      }
    }
  } finally {
    if (sid !== null) {
      void api.command({ cmd: "disconnect", sid }).catch(() => {});
    }
    view.dispose();
  }
}

function pumpQueue() {
  ensureScope();
  if (!queueActive || !store.get().devicePreview || document.hidden) return;
  const gen = generation;
  while (activeWorkers < MAX_CONCURRENCY && pendingQueue.length > 0) {
    const next = pendingQueue.shift()!;
    if (inFlight.has(next.key)) continue;
    const existing = cache.get(next.key);
    if (!next.force && existing && existing.updatedAt > 0 && Date.now() - existing.updatedAt < PREVIEW_TTL_MS) {
      continue;
    }
    inFlight.add(next.key);
    activeWorkers++;
    emit();
    void probeOne(next.device, gen).finally(() => {
      inFlight.delete(next.key);
      activeWorkers = Math.max(0, activeWorkers - 1);
      emit();
      pumpQueue();
    });
  }
}

export function setPreviewQueueActive(active: boolean) {
  queueActive = active;
  if (active) {
    if (!visibilityBound && typeof document !== "undefined") {
      visibilityBound = true;
      document.addEventListener("visibilitychange", onVisibilityChange);
    }
    if (!hostOnlineUnsub) {
      hostOnlineUnsub = api.onHostOnline((numCode) => {
        ensureScope();
        serverPresence.set(numCode, true);
        const dev = knownDevicesByCode.get(numCode);
        if (dev) {
          setEntry(previewKeyOf(dev), { status: "online" });
          if (queueActive && store.get().devicePreview) {
            enqueueDevicePreview(dev, true);
          }
        } else {
          emit();
        }
      });
    }
    if (!presenceUnsub) {
      presenceUnsub = api.onDevicePresence(applyPresenceSnapshot);
    }
    if (!serverUnsub) {
      serverUnsub = api.onServerStatus((st) => {
        if (st.state !== "connected") {
          lastWatchSignature = "";
          if (serverPresence.size > 0) {
            serverPresence = new Map();
            emit();
          }
        } else {
          syncServerWatch(Array.from(knownDevicesByCode.values()));
        }
      });
    }
    pumpQueue();
  } else {
    pendingQueue.length = 0;
    hostOnlineUnsub?.();
    hostOnlineUnsub = null;
    presenceUnsub?.();
    presenceUnsub = null;
    serverUnsub?.();
    serverUnsub = null;
    lastWatchSignature = "";
    if (visibilityBound && typeof document !== "undefined") {
      visibilityBound = false;
      document.removeEventListener("visibilitychange", onVisibilityChange);
    }
  }
}

/** 引用计数激活预览与在线监听队列，防止页面切换过渡期卸载与挂载互相覆盖 */
export function acquirePreviewQueue(): () => void {
  activeConsumers++;
  if (activeConsumers === 1) {
    setPreviewQueueActive(true);
  } else {
    pumpQueue();
  }
  let released = false;
  return () => {
    if (released) return;
    released = true;
    activeConsumers = Math.max(0, activeConsumers - 1);
    if (activeConsumers === 0) {
      setPreviewQueueActive(false);
    }
  };
}

/** 局域网 / Tailscale 扫描发现设备后即时点亮在线状态 */
export function noteLanDiscoveredHosts(hosts: DiscoveredHost[]) {
  ensureScope();
  const now = Date.now();
  let changed = false;
  for (const h of hosts) {
    const k = h.hostKey?.trim().toLowerCase();
    if (!k) continue;
    lanOnlineKeys.set(k, now);
    const cacheKey = `k:${k}`;
    const cur = cache.get(cacheKey);
    if (!cur || cur.status === "idle" || cur.status === "offline") {
      cache.set(cacheKey, { ...(cur ?? EMPTY_ENTRY), status: "online" });
      changed = true;
    }
  }
  if (changed) emit();
}

/** 活跃未锁屏会话切离/结束时写回内存级加密预览缓存（不落盘、跳过纯黑帧） */
export function updatePreviewFromSession(
  device: Pick<SavedDevice, "code" | "hostKey">,
  imageUrl: string,
  width: number,
  height: number,
) {
  ensureScope();
  if (!store.get().devicePreview || !imageUrl) return;
  const key = previewKeyOf(device);
  setEntry(key, {
    status: "online",
    imageUrl,
    width,
    height,
    updatedAt: Date.now(),
  });
}

export function enqueueDevicePreview(device: SavedDevice, force = false) {
  ensureScope();
  if (!store.get().devicePreview) return;
  if (!canSilentProbe(device) && !findLiveSession(device)) return;
  const num = parseSixDigitCode(device.code);
  if (!force && num !== null && serverPresence.get(num) === false && !findLiveSession(device)) {
    setEntry(previewKeyOf(device), { status: "offline", updatedAt: Date.now() });
    return;
  }
  const key = previewKeyOf(device);
  const existing = cache.get(key);
  if (!force && existing && existing.updatedAt > 0 && Date.now() - existing.updatedAt < PREVIEW_TTL_MS) {
    return;
  }
  if (inFlight.has(key) || pendingQueue.some((item) => item.key === key)) return;
  pendingQueue.push({ key, device, force });
  pumpQueue();
}

export function scheduleDevicePreviews(devices: SavedDevice[], force = false) {
  ensureScope();
  knownDevicesByCode = new Map();
  for (const d of devices) {
    const num = parseSixDigitCode(d.code);
    if (num !== null) {
      knownDevicesByCode.set(num, d);
    }
  }
  // 无论预览开关是否开启，始终同步轻量服务器在线状态订阅
  syncServerWatch(devices);
  if (!store.get().devicePreview) return;
  for (const d of devices) {
    enqueueDevicePreview(d, force);
  }
}

export function clearDevicePreviews() {
  generation++;
  cache = new Map();
  inFlight.clear();
  pendingQueue.length = 0;
  emit();
}

function resolveEntry(device: Pick<SavedDevice, "code" | "hostKey">): DevicePreviewEntry {
  ensureScope();
  const key = previewKeyOf(device);
  const cached = cache.get(key);
  const num = parseSixDigitCode(device.code);
  const srv = num !== null ? serverPresence.get(num) : undefined;
  const hostKeyLower = device.hostKey?.trim().toLowerCase();
  const lanSeenAt = hostKeyLower ? lanOnlineKeys.get(hostKeyLower) : undefined;
  const lanFresh = lanSeenAt !== undefined && Date.now() - lanSeenAt < 120_000;

  if (cached) {
    if (srv === false && cached.status !== "offline") {
      return { ...cached, status: "offline" };
    }
    if ((srv === true || lanFresh) && (cached.status === "idle" || cached.status === "offline")) {
      return { ...cached, status: "online" };
    }
    return cached;
  }
  if (srv === true || lanFresh) {
    return { ...EMPTY_ENTRY, status: "online" };
  }
  if (srv === false) {
    return { ...EMPTY_ENTRY, status: "offline" };
  }
  return EMPTY_ENTRY;
}

// 缓存快照对象引用以保持 useSyncExternalStore 严格引用稳定性
const snapshotMemo = new Map<string, DevicePreviewEntry>();

function stableSnapshot(device: Pick<SavedDevice, "code" | "hostKey">): DevicePreviewEntry {
  const key = `${previewKeyOf(device)}|${device.code}`;
  const next = resolveEntry(device);
  const prev = snapshotMemo.get(key);
  if (
    prev &&
    prev.status === next.status &&
    prev.imageUrl === next.imageUrl &&
    prev.width === next.width &&
    prev.height === next.height &&
    prev.updatedAt === next.updatedAt
  ) {
    return prev;
  }
  snapshotMemo.set(key, next);
  return next;
}

export function useDevicePreview(device: Pick<SavedDevice, "code" | "hostKey">): DevicePreviewEntry {
  return useSyncExternalStore(
    (cb) => {
      listeners.add(cb);
      return () => void listeners.delete(cb);
    },
    () => stableSnapshot(device),
  );
}

export function usePreviewBusy(): boolean {
  return useSyncExternalStore(
    (cb) => {
      listeners.add(cb);
      return () => void listeners.delete(cb);
    },
    () => activeWorkers > 0 || pendingQueue.length > 0,
  );
}
