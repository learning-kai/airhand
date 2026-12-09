// 跨组件的操作：连接、我的设备、重新打开关闭的会话、关闭控制台 / 切换为被控端（先确认）、全屏。
import { api, toProblem, type HostShareInfo, type PowerAction, type QualitySettings, type SavedDevice, type SyncActionResult, type WebDavConfig } from "./api";
import * as devices from "./devices";
import { setLang, t } from "./i18n";
import { OS } from "./platform";
import { presetSettings } from "./presets";
import { formatDeviceInvite } from "./qrInvite";
import { RemoteSession } from "./session";
import { applyFrontendPrefs, emptyDraft, exportFrontendPrefs, store } from "./store";

export { fmtCode } from "./devices";

/** 新建连接标签里正在连的会话（关掉这个标签就放弃） */
let pending: RemoteSession | null = null;

/**
 * 怎么连：配对码（对方要求配对时；对方的身份变了、用户确认是重装之后也是重新配对，
 * 配对码认的就是对方，记着的旧公钥不作数，见 airhand_proto::handshake 的"身份"）
 */
export interface OpenOptions {
  pairing?: string | null;
  hostKey?: string | null;
  viewOnly?: boolean;
}

function sameOpenSession(
  s: RemoteSession,
  target: { code?: string; directAddr?: string; hostKey?: string | null },
): boolean {
  if (target.code && (s.code === target.code || s.directAddr === target.code)) return true;
  if (target.directAddr && (s.directAddr === target.directAddr || s.code === target.directAddr)) return true;
  const k = target.hostKey?.trim().toLowerCase();
  if (k && s.hostKey?.trim().toLowerCase() === k) return true;
  return false;
}

/**
 * 连接控制码为 `code` 的电脑，在新建连接标签里显示进度和错误，连上后这个标签变成会话标签。
 * 已经有这台电脑的标签（含局域网/Tailscale 同 hostKey 会话）：切过去（断开了就重新连接）。
 */
const LAST_QUALITY_KEY = "airhand.lastQuality.v1";

function loadLastQuality(): QualitySettings | null {
  try {
    const raw = globalThis.localStorage?.getItem(LAST_QUALITY_KEY);
    if (!raw) return null;
    const q = JSON.parse(raw) as Partial<QualitySettings>;
    if (
      typeof q.fps === "number" &&
      typeof q.bitrateKbps === "number" &&
      typeof q.maxShort === "number" &&
      typeof q.adaptive === "boolean" &&
      (q.codec === "h264" || q.codec === "h265" || q.codec === "av1")
    ) {
      return {
        fps: q.fps,
        bitrateKbps: q.bitrateKbps,
        maxShort: q.maxShort,
        adaptive: q.adaptive,
        codec: q.codec,
      };
    }
  } catch {
    // ignore
  }
  return null;
}

function saveLastQuality(q: QualitySettings) {
  try {
    globalThis.localStorage?.setItem(
      LAST_QUALITY_KEY,
      JSON.stringify({
        fps: q.fps,
        bitrateKbps: q.bitrateKbps,
        maxShort: q.maxShort,
        adaptive: q.adaptive,
        codec: q.codec,
      }),
    );
  } catch {
    // ignore
  }
}

const DEFAULT_DROP_DIR_KEY = "airhand.dropDirDefault.v1";

/** 剥离首尾空白与 Windows 资源管理器“复制为路径”自带的双引号/单引号 */
export function normalizeDropDirPath(raw: string): string {
  return raw.trim().replace(/^["']+|["']+$/g, "").trim();
}

export function loadDefaultDropDir(): string {
  try {
    return normalizeDropDirPath(globalThis.localStorage?.getItem(DEFAULT_DROP_DIR_KEY) ?? "");
  } catch {
    return "";
  }
}

export function saveDefaultDropDir(raw: string): string {
  const clean = normalizeDropDirPath(raw);
  try {
    if (clean) globalThis.localStorage?.setItem(DEFAULT_DROP_DIR_KEY, clean);
    else globalThis.localStorage?.removeItem(DEFAULT_DROP_DIR_KEY);
  } catch {
    // ignore
  }
  return clean;
}

/** 用户在连接页显式切换画质预设时清除上次记忆的全局画质，确保 Last-Write-Wins */
export function clearLastQuality() {
  try {
    globalThis.localStorage?.removeItem(LAST_QUALITY_KEY);
  } catch {
    // ignore
  }
}

export function hasRememberedSessionPrefs(): boolean {
  try {
    return !!(
      globalThis.localStorage?.getItem(LAST_QUALITY_KEY) ||
      globalThis.localStorage?.getItem("airhand.scaleMode.v1") ||
      globalThis.localStorage?.getItem("airhand.audioEnabled.v1")
    );
  } catch {
    return false;
  }
}

export function resetRememberedSessionPrefs() {
  try {
    globalThis.localStorage?.removeItem(LAST_QUALITY_KEY);
    globalThis.localStorage?.removeItem("airhand.scaleMode.v1");
    globalThis.localStorage?.removeItem("airhand.audioEnabled.v1");
  } catch {
    // ignore
  }
}

function resolveInitialQuality(saved: SavedDevice | undefined, fallback: QualitySettings): QualitySettings {
  return saved?.quality ?? loadLastQuality() ?? fallback;
}

export async function openSession(code: string, settings: QualitySettings, opts: OpenOptions = {}): Promise<void> {
  const st = store.get();
  const saved = st.devices.find((d) => d.code === code || (opts.hostKey && devices.isSameDevice(d, { code, hostKey: opts.hostKey })));
  const effectiveSettings = resolveInitialQuality(saved, settings);
  const targetKey = opts.hostKey ?? saved?.hostKey ?? null;
  const dup = st.sessions.find((s) => sameOpenSession(s, { code, hostKey: targetKey }));
  if (dup) {
    if (opts.viewOnly !== undefined) dup.setViewOnly(opts.viewOnly);
    if (st.view === "new") store.closeDraft();
    store.setView(dup.id);
    if (dup.state === "closed") {
      if (opts.pairing) dup.pairWith(opts.pairing);
      else dup.reconnect();
    }
    return;
  }
  if (!st.draft) store.newTab();
  if (store.get().draft?.busy) return;
  store.patchDraft({ digits: code.split(""), busy: true, error: null });
  // 局域网优先透明直连（参考 Moonlight）：若目标设备已在同局域网被自动发现，先直接尝试 1 跳局域网直连，
  // 不绕中转服务器；若防火墙阻断或已离开局域网，静默无缝回退到中转 / P2P，用户零感知。
  if (api.kind === "desktop" && targetKey) {
    const normKey = targetKey.trim().toLowerCase();
    const lanHit = store
      .get()
      .lanHosts.find((h) => h.pathKind === "lan" && h.hostKey.trim().toLowerCase() === normKey && h.addrs.length > 0);
    if (lanHit) {
      const rawAddr = lanHit.addrs[0].trim();
      const lanEndpoint = rawAddr.includes(":") && !rawAddr.startsWith("[") && rawAddr.split(":").length === 2
        ? rawAddr
        : rawAddr.startsWith("[")
          ? (rawAddr.includes("]:") ? rawAddr : `${rawAddr}:${lanHit.directPort || 4434}`)
          : rawAddr.includes(":")
            ? `[${rawAddr}]:${lanHit.directPort || 4434}`
            : `${rawAddr}:${lanHit.directPort || 4434}`;
      const lanSession = new RemoteSession(lanEndpoint, effectiveSettings, saved, opts.pairing, lanEndpoint, !!opts.viewOnly);
      pending = lanSession;
      try {
        await lanSession.open();
        if (pending !== lanSession) {
          lanSession.dispose();
          return;
        }
        store.add(lanSession);
        if (lanSession.sid !== null) rememberSession(lanSession);
        lanSession.onConnected = rememberSession;
        lanSession.onSettingsChange = rememberQuality;
        lanSession.onInputSettingsChange = rememberInputSettings;
        if (pending === lanSession) pending = null;
        return;
      } catch {
        lanSession.dispose();
        if (pending !== lanSession) return;
        pending = null;
        // 局域网直连失败：静默回退到常规中转 / P2P 连接
      }
    }
  }

  // 我的设备里有：带着上次的重连凭证连（对方不在线时等它上线，而不是报错），连上之前就显示它的名字；
  // 只认记着的对方公钥（带着配对码时认配对码，连上之后记下对方现在的公钥）
  const s = new RemoteSession(code, effectiveSettings, saved, opts.pairing, undefined, !!opts.viewOnly);
  pending = s;
  try {
    await s.open();
    if (pending !== s) {
      // 等待期间关掉了新建连接标签
      s.dispose();
      return;
    }
    store.add(s);
    // 连上了就记进我的设备（在等对方上线的，等连上时再记）；之后每次重连、改画质也更新
    if (s.sid !== null) rememberSession(s);
    s.onConnected = rememberSession;
    s.onSettingsChange = rememberQuality;
    s.onInputSettingsChange = rememberInputSettings;
  } catch (e) {
    s.dispose();
    if (pending === s) store.patchDraft({ busy: false, error: toProblem(e) });
  } finally {
    if (pending === s) pending = null;
  }
}

/** 通过局域网 IP / Tailscale / MagicDNS 直接发起零中转远程会话（与已连同 hostKey 设备自动去重） */
export async function openDirectSession(
  addr: string,
  settings: QualitySettings,
  opts: OpenOptions = {},
): Promise<void> {
  const cleanAddr = addr.trim();
  if (!cleanAddr) return;
  const st = store.get();
  const saved = st.devices.find((d) => devices.isSameDevice(d, { code: cleanAddr, hostKey: opts.hostKey }));
  const effectiveSettings = resolveInitialQuality(saved, settings);
  const targetKey = opts.hostKey ?? saved?.hostKey ?? null;
  const dup = st.sessions.find((s) => sameOpenSession(s, { code: cleanAddr, directAddr: cleanAddr, hostKey: targetKey }));
  if (dup) {
    if (opts.viewOnly !== undefined) dup.setViewOnly(opts.viewOnly);
    if (st.view === "new") store.closeDraft();
    store.setView(dup.id);
    if (dup.state === "closed") {
      if (opts.pairing) dup.pairWith(opts.pairing);
      else dup.reconnect();
    }
    return;
  }
  if (!st.draft) store.newTab();
  if (store.get().draft?.busy) return;
  store.patchDraft({ busy: true, error: null });
  const s = new RemoteSession(cleanAddr, effectiveSettings, saved, opts.pairing, cleanAddr, !!opts.viewOnly);
  pending = s;
  try {
    await s.open();
    if (pending !== s) {
      s.dispose();
      return;
    }
    store.add(s);
    if (s.sid !== null) rememberSession(s);
    s.onConnected = rememberSession;
    s.onSettingsChange = rememberQuality;
    s.onInputSettingsChange = rememberInputSettings;
  } catch (e) {
    s.dispose();
    if (pending === s) store.patchDraft({ busy: false, error: toProblem(e) });
  } finally {
    if (pending === s) pending = null;
  }
}

/** 关闭新建连接标签（正在连接就放弃） */
export function closeDraft() {
  const st = store.get();
  if (!st.draft || st.sessions.length === 0) return;
  pending = null;
  store.closeDraft();
}

/** 关闭标签：会话标签 = 断开连接，新建连接标签 = 放弃输入 */
export function closeTab(view: string) {
  if (view === "new") closeDraft();
  else if (view !== "grid") store.remove(view);
}

/** 重新打开最近关闭的会话（Ctrl+Shift+T） */
export function reopenLast() {
  const r = store.get().recent[0];
  if (!r) return;
  store.newTab();
  void openSession(r.code, r.settings);
}

/**
 * 从设备列表直接向远端 Windows 设备下发电源命令（锁屏 / 睡眠 / 重启 / 关机）：
 * - 若当前已有活跃远控会话，直接复用发送；
 * - 否则建立一条轻量 transferOnly 加密控制会话（不请求视频/音频、不唤醒屏幕），下发后短暂等待并断开。
 */
export async function sendDevicePower(d: SavedDevice, action: PowerAction): Promise<void> {
  const dup = store
    .get()
    .sessions.find((s) => s.state === "live" && sameOpenSession(s, { code: d.code, hostKey: d.hostKey }));
  if (dup) {
    await dup.sendPower(action);
    return;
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
  let sid: number | null = null;
  try {
    const opts = {
      resume: d.resume,
      hostKey: d.hostKey,
      pairing: null,
      settings: presetSettings("balanced", "h264"),
      audio: false,
      transferOnly: true,
    };
    const isDirect = d.code.includes(":");
    const info = isDirect
      ? await api.connectDirect(d.code, opts, view, () => {}, false)
      : await api.connect(d.code, opts, view, () => {}, false);
    sid = info.sid;
    await api.command({ cmd: "power", sid, action });
    await new Promise((r) => setTimeout(r, 380));
  } finally {
    if (sid !== null) {
      await api.command({ cmd: "disconnect", sid }).catch(() => {});
    }
    view.dispose();
  }
}

// ── 我的设备 ──

/** 读出保存的设备（打开控制台时） */
export async function loadDevices() {
  const list = await api.loadDevices().catch((e) => {
    console.warn("can't load the saved devices", e);
    return null;
  });
  // 读的时候控制台里可能已经记下了新连上的（很少见）：按 code / hostKey 自动去重合并
  const now = store.get().devices;
  const merged = list ? devices.dedupDevices([...now, ...list]) : devices.dedupDevices(now);
  store.setDevices(merged.slice(0, devices.MAX_DEVICES), list !== null);
  if (list && (now.length > 0 || merged.length !== list.length)) saveDevices();
}

/** 保存：一次只存一份，存的时候取最新的列表（连续几次变化只存最后一次，也不会旧的盖掉新的） */
let saving: Promise<void> = Promise.resolve();
let dirty = false;
/** 还没存完的次数 */
let unsaved = 0;

function saveDevices() {
  if (!store.get().devicesSaved) return;
  dirty = true;
  unsaved++;
  saving = saving.then(async () => {
    try {
      if (!dirty) return;
      dirty = false;
      await api.saveDevices(store.get().devices).catch((e) => console.warn("can't save the devices", e));
      scheduleWebDavAutoSync();
    } finally {
      unsaved--;
    }
  });
}

// ── WebDAV 自动同步与结果应用 ──

let suppressAutoSync = false;
let autoSyncTimer: number | undefined;
let periodicSyncTimer: number | undefined;
let autoSyncInFlight = false;

/** 把 WebDAV 恢复/同步返回的设备、服务器与前端偏好立即反映到界面与状态里 */
export async function applyWebDavSyncResult(res: SyncActionResult): Promise<void> {
  suppressAutoSync = true;
  try {
    if (res.appliedDevices) {
      store.setDevices(devices.dedupDevices(res.appliedDevices), store.get().devicesSaved);
    }
    if (res.appliedShared || res.appliedDesktop) {
      applyFrontendPrefs(res.appliedShared, res.appliedDesktop);
    }
    if (res.appliedServer || res.appliedDesktop) {
      const info = await api.appInfo().catch(() => null);
      if (info) {
        store.setApp(info);
        setLang(info.lang);
      }
    }
  } finally {
    suppressAutoSync = false;
  }
}

/** 按当前配置刷新周期定时同步定时器（分钟数 <= 0 或关闭自动同步时停用） */
export async function refreshWebDavPeriodicSync(cfg?: WebDavConfig): Promise<void> {
  clearInterval(periodicSyncTimer);
  periodicSyncTimer = undefined;
  const dav = api.webdav;
  if (!dav) return;
  try {
    const st = store.get();
    const accountMode = !!(st.app?.authRequired || st.account?.enabled);
    if (accountMode && !st.account?.loggedIn) return;
    const c = cfg ?? (await dav.loadConfig());
    if (!c.autoSync || (!accountMode && !c.url.trim()) || c.autoSyncIntervalMin <= 0) return;
    const effMin = accountMode ? Math.min(c.autoSyncIntervalMin, 2) : c.autoSyncIntervalMin;
    const ms = Math.max(60_000, effMin * 60_000);
    periodicSyncTimer = window.setInterval(() => {
      void runWebDavAutoSync();
    }, ms);
  } catch {
    // 读配置失败时不启动定时器
  }
}

/** 延迟触发一次云同步 */
export function scheduleWebDavAutoSync(delayMs = 2500) {
  if (!api.webdav || suppressAutoSync) return;
  clearTimeout(autoSyncTimer);
  autoSyncTimer = window.setTimeout(() => {
    autoSyncTimer = undefined;
    void runWebDavAutoSync();
  }, delayMs);
}

/** 启动时或定时/变更防抖后执行一次静默云同步 */
export async function runWebDavAutoSync(initPeriodic = false): Promise<void> {
  const dav = api.webdav;
  if (!dav || suppressAutoSync || autoSyncInFlight) return;
  const st = store.get();
  const accountMode = !!(st.app?.authRequired || st.account?.enabled);
  if (accountMode && !st.account?.loggedIn) return;
  autoSyncInFlight = true;
  try {
    const cfg = await dav.loadConfig();
    if (initPeriodic) void refreshWebDavPeriodicSync(cfg);
    if (!cfg.autoSync || (!accountMode && !cfg.url.trim())) return;
    const locked = !!store.get().app?.addressesLocked || accountMode;
    const res = await dav.sync(
      {
        sourceProfile: accountMode ? "__all__" : cfg.sourceProfile || "__all__",
        syncDevices: cfg.syncDevices,
        syncServer: locked ? false : cfg.syncServer,
        syncSettings: cfg.syncSettings,
      },
      exportFrontendPrefs(),
    );
    await applyWebDavSyncResult(res);
  } catch (e) {
    console.warn("Cloud auto-sync failed", e);
  } finally {
    autoSyncInFlight = false;
  }
}

function setDevices(list: SavedDevice[]) {
  if (list === store.get().devices) return;
  store.setDevices(list);
  saveDevices();
}

/** 连上了：记下这台电脑（名字、系统、重连凭证、画质、鼠标模式、时间） */
export function rememberSession(s: RemoteSession) {
  const seen = {
    code: s.code,
    name: s.hostName,
    os: s.hostOs,
    resume: s.resumeToken,
    quality: s.settings,
    hostKey: s.hostKey,
    mouse: s.mouseMode,
    swapCtrlCommand: s.swapCtrlCommand,
  };
  setDevices(devices.remember(store.get().devices, seen, Date.now()));
}

/** 画质改了：下次用同样的画质连（只更新已经记下的） */
function rememberQuality(s: RemoteSession) {
  saveLastQuality(s.settings);
  setDevices(devices.patchDevice(store.get().devices, s.code, { quality: s.settings }, s.hostKey));
}

/** 输入偏好按设备记住（只更新已经记下的） */
function rememberInputSettings(s: RemoteSession) {
  setDevices(devices.patchDevice(store.get().devices, s.code, { mouse: s.mouseMode, swapCtrlCommand: s.swapCtrlCommand }, s.hostKey));
}

export const renameDevice = (code: string, name: string) =>
  setDevices(devices.renameDevice(store.get().devices, code, name));
export const forgetDevice = (code: string) => setDevices(devices.forgetDevice(store.get().devices, code));
export const restoreDevice = (d: SavedDevice) => setDevices(devices.restoreDevice(store.get().devices, d));

/** 等正在保存的存完（关闭控制台之前） */
const devicesSaved = () => Promise.race([saving, new Promise((r) => setTimeout(r, 1500))]);

/** 弹出本机一码双联配对二维码（自动附带 ScanDrop 房间与密钥，手机端扫一次同时配对远控并连入文件快传） */
export async function openHostQrModal(): Promise<boolean> {
  if (!api.hostShareInfo) return false;
  try {
    const info: HostShareInfo = await api.hostShareInfo();
    if (!info.code) return false;
    const locked = !!store.get().app?.addressesLocked;
    const hasDrop = !!(info.sdRoom && info.sdKey);
    const uri = formatDeviceInvite({
      code: info.code,
      pairing: info.pairingLocked ? null : info.pairing,
      name: info.hostname,
      server: locked ? null : info.server,
      fp: locked ? null : info.serverFp,
      sdRoom: info.sdRoom ?? null,
      sdKey: info.sdKey ?? null,
    });
    store.openQrModal({
      title: t("qr.hostTitle"),
      subtitle: hasDrop
        ? info.pairedCount > 0
          ? t("qr.hostUnifiedPairedSubtitle", { count: info.pairedCount })
          : t("qr.hostUnifiedSubtitle")
        : info.pairedCount > 0
          ? t("qr.hostPairedSubtitle", { count: info.pairedCount })
          : t("qr.hostSubtitle"),
      uri,
    });
    return true;
  } catch {
    return false;
  }
}

/** 键盘回到当前会话的远程画面（关掉主菜单之后等） */
export function focusActive() {
  const st = store.get();
  st.sessions.find((s) => s.id === st.view)?.focus();
}

/** 新建连接标签：清空输入 */
export function resetDraft() {
  store.patchDraft(emptyDraft());
}

// ── 关闭控制台 / 切换为被控端 ──

/** 还连着（或者在等、在重连）的会话数：为 0 时关闭控制台不会丢掉什么，不用问 */
const activeSessions = () => store.get().sessions.filter((s) => s.state !== "closed").length;

/**
 * 窗口要关闭了（标题栏的关闭按钮、任务栏、Alt+F4、macOS 的红灯，见 App 里的 onCloseRequested）：
 * 关闭控制台 = 断开所有会话、回到被控端模式，有会话时先问一下。返回 true 表示直接关
 */
export function allowClose(): boolean {
  const n = activeSessions();
  if (n > 0) {
    store.setConfirm({ kind: "close", sessions: n });
    return false;
  }
  // 我的设备还没存完：存完再关
  if (unsaved > 0) {
    void devicesSaved().then(() => api.frame?.destroy());
    return false;
  }
  return true;
}

/** 切换为被控端（关闭控制台）。有会话时先问一下 */
export function requestToHost() {
  const n = activeSessions();
  if (n === 0) return void quit("toHost");
  store.setConfirm({ kind: "toHost", sessions: n });
}

/** 用户确认之后 */
export async function quit(kind: "close" | "toHost") {
  store.setConfirm(null);
  await devicesSaved();
  if (kind === "toHost" || !api.frame) await api.switchToHost();
  else await api.frame.destroy();
}

// ── 全屏 ──

// Keyboard Lock API：全屏时捕获 Win、Alt+Tab 等系统快捷键并发送给远端
type KeyboardLock = { lock?: (codes?: string[]) => Promise<void>; unlock?: () => void };
const keyboardApi = () => (navigator as Navigator & { keyboard?: KeyboardLock }).keyboard;

// macOS 桌面版只用窗口全屏：WKWebView 不支持键盘锁定，网页全屏没有用处，
// 而且 WebKit 会把网页挪进它自己的全屏窗口，再加上窗口全屏就成了两个全屏空间
const WEB_FULLSCREEN = !(api.frame && OS === "mac");

/** 进入 / 退出全屏（网页全屏 + 键盘锁定 + 窗口全屏）。可以重复调用 */
export async function applyFullscreen(on: boolean) {
  if (!on && document.pointerLockElement) {
    document.exitPointerLock?.();
  }
  if (WEB_FULLSCREEN && on) {
    // 先进入网页全屏（Keyboard Lock 的前提），再让窗口全屏
    if (!document.fullscreenElement) await document.documentElement.requestFullscreen?.().catch(() => {});
    await keyboardApi()?.lock?.().catch(() => {});
  } else if (WEB_FULLSCREEN) {
    keyboardApi()?.unlock?.();
    if (document.fullscreenElement) await document.exitFullscreen().catch(() => {});
  }
  await api.setWindowFullscreen(on).catch(() => {});
}

export async function toggleFullscreen() {
  const next = !store.get().immersive;
  store.setImmersive(next);
  await applyFullscreen(next);
}

