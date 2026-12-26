// 全局状态：标签（会话 / 新建连接 / 多屏总览）、我的设备、服务器状态等。
// "我的设备"保存在 config.toml 里（见 actions.ts 的 saveDevices）；画面增强、本地光标、滚屏方式是这台电脑自己显示的偏好，
// 和对方无关，存在 WebView / 浏览器的 localStorage 里；其余只在控制台打开期间有效。
import { useCallback, useMemo, useSyncExternalStore } from "react";
import type {
  AccountState,
  AppInfo,
  Codec,
  FrontendPrefs,
  Problem,
  QualitySettings,
  RemoteProfileSummary,
  SavedDevice,
  ServerState,
  TraySnapshot,
  UpdateStatus,
} from "./api";
import { fmtCode, remoteDevices, type DeviceIdentity } from "./devices";
import { IOS } from "./ios";
import { ENHANCE_LEVELS, type EnhanceLevel } from "./enhance";
import { SCROLL_STYLES, type ScrollStyle } from "./scroll-style";
import { DEFAULT_PRESET, type PresetId } from "./presets";
import type { RemoteSession } from "./session";
import {
  THEME_MODES,
  THEME_STORAGE_KEY,
  UI_SCALE_STORAGE_KEY,
  applyThemeDom,
  applyUiScaleDom,
  broadcastThemeToNative,
  loadThemeMode,
  loadUiScale,
  type ThemeMode,
  type UiScale,
} from "./theme";

/** "new" = 新建连接标签，"grid" = 多屏总览，其余为会话 id */
export type View = "new" | "grid" | string;

/** 新建连接标签里正在输入的内容（切到别的标签再回来时还在） */
export interface Draft {
  digits: string[];
  mode?: "relay" | "direct" | "ssh";
  directAddr: string;
  directHostKey?: string;
  viewOnly: boolean;
  preset: PresetId;
  /** 配对码（对方要求配对时才显示这一栏，见 ConnectView） */
  pairing: string;
  busy: boolean;
  /** 保存类型而不是文字：切换语言后错误提示也跟着变 */
  error: Problem | null;
}

/** 本次关闭的会话（Ctrl+Shift+T 重新打开最近关闭的一个） */
export interface Recent {
  code: string;
  name: string;
  settings: QualitySettings;
}

/** 等用户确认的操作：关闭控制台 / 切换为被控端都会断开所有会话 */
export type Confirm = null | { kind: "close" | "toHost"; sessions: number };

/** 桌面控制台主页面导航（左侧边栏切换） */
export type NavPage = "remote" | "devices" | "ssh" | "drop" | "share" | "settings";

/** 设置中心当前激活的分类子页签 */
export type SettingsSection = "general" | "host" | "server" | "sync";
export type SettingsTab = SettingsSection | "drop" | "updates";

/** 全局二维码分享弹窗内容（支持在任意页面触发，如托盘菜单、会话页、主页） */
export interface QrModalData {
  title: string;
  subtitle?: string;
  uri: string;
  warning?: string;
}

interface State {
  /** 顺序就是标签的顺序 */
  sessions: RemoteSession[];
  view: View;
  /** 新建连接标签（总在会话标签后面）；没有会话时一定有 */
  draft: Draft | null;
  recent: Recent[];
  /** 我的设备：连接过的电脑，最近连过的在前面 */
  devices: SavedDevice[];
  /** 我的设备能不能保存（桌面版：config.toml）；网页版只在本页面的内存里 */
  devicesSaved: boolean;
  confirm: Confirm;
  server: ServerState;
  /**
   * 最近一次连不上服务器的原因。断开后会自动重试（状态在 disconnected 和 connecting 之间来回），
   * 重试期间也保留它，界面就不会一会儿显示错误、一会儿又消失；连上后清除
   */
  serverProblem: Problem | null;
  app: AppInfo | null;
  /** 私有版账号登录状态（null 表示仍在启动加载中） */
  account: AccountState | null;
  accountSync: { syncedAt: number; profiles: RemoteProfileSummary[]; retrying: boolean } | null;
  /** 托盘同源状态（桌面版由 App 统一订阅，供标题栏、主页本机卡片与设置中心共享） */
  tray: TraySnapshot | null;
  /** undefined while the native identity is loading, null when the device has no identity yet. */
  iosHost: DeviceIdentity | null | undefined;
  /** 左侧主导航当前页面（仅在非远程会话视图时生效） */
  navPage: NavPage;
  /** 设置中心当前打开的子分类（统一在设置页横向切换，消除多处入口重复） */
  settingsSection: SettingsSection;
  /** 兼容快捷键判断的旧字段，常驻为 null */
  settingsTab: SettingsTab | null;
  /** 全局二维码分享弹窗 */
  qrModal: QrModalData | null;
  /** 扫码登录桌面端待确认的 qrId（手机端扫码后弹出确认框） */
  authQrId: string | null;
  /** iOS 收到 ScanDrop 待接收文件提示红点 */
  dropOfferBadge: boolean;
  /** iOS 屏幕共享当前是否处于活跃状态 */
  iosShareActive: boolean;
  /** 全局轻提示（扫码反馈、快捷操作提示等） */
  toast: { ok: boolean; text: string } | null;
  /** 自动更新（桌面版）；网页版、还没读到时为 null */
  update: UpdateStatus | null;
  decoders: Codec[];
  immersive: boolean;
  /** 画面增强（所有会话通用，见 enhance.ts） */
  enhance: EnhanceLevel;
  /**
   * 对方把光标画进了画面里时（拖动、缩放窗口等）也显示本机的光标：跟手，只是和画面里的那个一起有两个。
   * 关掉时只看画面里的。所有会话通用，默认打开（见 session.ts 的 applyCursor）
   */
  localCursor: boolean;
  autoKeyboard: AutoKeyboard;
  /** 原始大小显示、画面比窗口大时画面怎么跟着指针移动（所有会话通用，见 scroll-style.ts） */
  scrollStyle: ScrollStyle;
  /** 界面外观主题：跟随系统（auto）/ 浅色（light）/ 深色（dark） */
  themeMode: ThemeMode;
  /** 桌面端界面字号缩放：紧凑（compact）/ 舒适（comfortable，默认）/ 偏大（large） */
  uiScale: UiScale;
  /** 播放远程声音时是否默认静音被控端本机扬声器（所有会话通用） */
  muteHostAudio: boolean;
  /** 专业模式（默认关闭，开启后显示局域网直连、SSH 终端等高级入口） */
  advancedMode: boolean;
  /** 连接远程设备时是否自动双向同步剪贴板（所有会话通用，默认开启，可在设置与会话工具栏切换） */
  autoClipboardSync: boolean;
  /** 手机端会话画面顶部是否常驻显示实时延迟/帧率/连接路径浮层 */
  showStats: boolean;
  /** 设备列表是否为同账号在线设备静默预载加密预览画面（可选设置） */
  devicePreview: boolean;
  /** 用户跳过中转服务器引导，仅使用局域网 / Tailscale 零中转直连 */
  skipRelayOnboarding: boolean;
}

const MAX_RECENT = 8;
// "system" is the pre-0.9.34 platform default. New explicit choices are
// unambiguous when shared by a phone and a desktop.
// "ime": 电脑上直接用本机输入法打字（隐藏的输入框接收输入法的上屏文字，不显示外置输入框）。
export type AutoKeyboard = "off" | "system" | "virtual" | "direct" | "compose" | "ime";
function isAutoKeyboard(value: unknown): value is AutoKeyboard {
  return value === "off" || value === "system" || value === "virtual" ||
    value === "direct" || value === "compose" || value === "ime";
}
const AUTO_KEYBOARD_KEY = "airhand.autoKeyboard";
const ENHANCE_KEY = "airhand.enhance";
const LOCAL_CURSOR_KEY = "airhand.localCursor";
const SCROLL_STYLE_KEY = "airhand.scrollStyle";
const MUTE_HOST_AUDIO_KEY = "airhand.muteHostAudio";
const ADVANCED_MODE_KEY = "airhand.advancedMode";
const AUTO_CLIPBOARD_SYNC_KEY = "airhand.autoClipboardSync";
const SHOW_STATS_KEY = "airhand.showStats";
const DEVICE_PREVIEW_KEY = "airhand.devicePreview";
const SKIP_RELAY_ONBOARDING_KEY = "airhand.skipRelayOnboarding";
const PREF_KEYS = [AUTO_KEYBOARD_KEY, ENHANCE_KEY, LOCAL_CURSOR_KEY, SCROLL_STYLE_KEY,
  MUTE_HOST_AUDIO_KEY, AUTO_CLIPBOARD_SYNC_KEY, SHOW_STATS_KEY, DEVICE_PREVIEW_KEY, THEME_STORAGE_KEY];
const PENDING_PREFS_KEY = "airhand.pendingPreferences";
let preferenceScope = "";
let onPreferencesChanged: (() => void) | undefined;
let applyingPreferences = false;
let preferenceRevision = 0;
let pendingPreferences = new Set<string>();

function scopedKey(key: string) {
  return preferenceScope && key !== SKIP_RELAY_ONBOARDING_KEY ? preferenceScope + key : key;
}

function readLocal(key: string) {
  try {
    return globalThis.localStorage?.getItem(scopedKey(key));
  } catch {
    return null;
  }
}

function switchPreferences(account: AccountState | null) {
  const user = account?.loggedIn ? account.userId : "";
  preferenceScope = account?.enabled ? `airhand.account.${encodeURIComponent(user)}.` : "";
  if (user) {
    try {
      const storage = globalThis.localStorage;
      const owner = "airhand.legacyPreferencesOwner";
      if (!storage.getItem(owner)) storage.setItem(owner, preferenceScope);
      if (storage.getItem(owner) === preferenceScope) {
        for (const key of PREF_KEYS) {
          const old = storage.getItem(key);
          if (old !== null && readLocal(key) == null) storage.setItem(scopedKey(key), old);
        }
        storage.setItem(owner, "migrated");
      }
    } catch {
      // Storage is optional. Never fall back to another account's values.
    }
  }
  preferenceRevision++;
  const pending = user ? readLocal(PENDING_PREFS_KEY) : null;
  pendingPreferences = new Set(pending === "1" ? ["*"] : pending?.split(",").filter((key) => key && key !== "0"));
  const prefs = loadPreferences();
  applyThemeDom(prefs.themeMode);
  broadcastThemeToNative(prefs.themeMode);
  return prefs;
}

export function notePreferenceChange(...fields: string[]) {
  if (applyingPreferences) return;
  preferenceRevision++;
  if (state.account?.loggedIn) {
    for (const field of fields) pendingPreferences.add(field);
    saveLocal(PENDING_PREFS_KEY, [...pendingPreferences].join(","));
  }
  onPreferencesChanged?.();
}

export function preferenceSnapshot() {
  return { revision: preferenceRevision, pending: pendingPreferences.size > 0 };
}

export function acknowledgePreferences(
  revision: number,
  restored?: { appliedShared?: Record<string, unknown> | null; appliedDesktop?: Record<string, unknown> | null },
) {
  if (revision !== preferenceRevision || !pendingPreferences.size) return;
  if (restored) {
    for (const field of pendingPreferences) {
      const [section, key] = field.split(".");
      const values = section === "shared" ? restored.appliedShared : restored.appliedDesktop;
      if (key && values?.[key] != null) pendingPreferences.delete(field);
    }
  } else {
    pendingPreferences.clear();
  }
  saveLocal(PENDING_PREFS_KEY, [...pendingPreferences].join(",") || "0");
}

function loadAutoKeyboard(): AutoKeyboard {
  try {
    const saved = readLocal(AUTO_KEYBOARD_KEY);
    return saved === "off" || saved === "virtual" ? saved : "system";
  } catch {
    return "system";
  }
}

/** 上次选的画面增强（读不到就是关） */
export function loadEnhance(): EnhanceLevel {
  try {
    const v = readLocal(ENHANCE_KEY);
    return ENHANCE_LEVELS.find((l) => l === v) ?? "off";
  } catch {
    return "off";
  }
}

/** 本地光标的设置（读不到就是打开） */
export function loadLocalCursor(): boolean {
  try {
    return readLocal(LOCAL_CURSOR_KEY) !== "0";
  } catch {
    return true;
  }
}

/** 滚屏方式的设置（读不到就是自动滚动） */
export function loadScrollStyle(): ScrollStyle {
  try {
    const v = readLocal(SCROLL_STYLE_KEY);
    return SCROLL_STYLES.find((m) => m === v) ?? "auto";
  } catch {
    return "auto";
  }
}

/** 静音被控端本机扬声器的默认开关（读不到就是关闭） */
export function loadMuteHostAudio(): boolean {
  try {
    return readLocal(MUTE_HOST_AUDIO_KEY) !== "0";
  } catch {
    return true;
  }
}

export function loadAdvancedMode(): boolean {
  try {
    return readLocal(ADVANCED_MODE_KEY) === "1";
  } catch {
    return false;
  }
}

/** 自动同步剪贴板的默认开关（读不到就是开启，保持向后兼容同时支持关闭） */
export function loadAutoClipboardSync(): boolean {
  try {
    return readLocal(AUTO_CLIPBOARD_SYNC_KEY) !== "0";
  } catch {
    return true;
  }
}

export function loadShowStats(): boolean {
  try {
    return readLocal(SHOW_STATS_KEY) === "1";
  } catch {
    return false;
  }
}

export function loadDevicePreview(): boolean {
  try {
    return readLocal(DEVICE_PREVIEW_KEY) !== "0";
  } catch {
    return true;
  }
}

export function loadSkipRelayOnboarding(): boolean {
  try {
    return globalThis.localStorage?.getItem(SKIP_RELAY_ONBOARDING_KEY) === "1";
  } catch {
    return false;
  }
}

/** 记下这台电脑的显示偏好 */
function saveLocal(key: string, value: string) {
  try {
    globalThis.localStorage?.setItem(scopedKey(key), value);
  } catch {
    // 存不了（例如浏览器禁用了存储）：只在这次有效
  }
}

function loadPreferences() {
  const saved = readLocal(THEME_STORAGE_KEY);
  return {
    enhance: loadEnhance(),
    localCursor: loadLocalCursor(),
    autoKeyboard: loadAutoKeyboard(),
    scrollStyle: loadScrollStyle(),
    themeMode: preferenceScope ? THEME_MODES.find((mode) => mode === saved) ?? "auto" : loadThemeMode(),
    muteHostAudio: loadMuteHostAudio(),
    advancedMode: loadAdvancedMode(),
    autoClipboardSync: loadAutoClipboardSync(),
    showStats: loadShowStats(),
    devicePreview: loadDevicePreview(),
  };
}

export const emptyDraft = (): Draft => ({
  digits: Array(6).fill(""),
  mode: undefined,
  directAddr: "",
  viewOnly: false,
  preset: DEFAULT_PRESET,
  pairing: "",
  busy: false,
  error: null,
});

let state: State = {
  sessions: [],
  view: "new",
  draft: emptyDraft(),
  recent: [],
  devices: [],
  devicesSaved: false,
  confirm: null,
  server: { state: "connecting" },
  serverProblem: null,
  app: null,
  account: null,
  accountSync: null,
  tray: null,
  iosHost: IOS ? undefined : null,
  navPage: "remote",
  settingsSection: "general",
  settingsTab: null,
  qrModal: null,
  authQrId: null,
  dropOfferBadge: false,
  iosShareActive: false,
  toast: null,
  update: null,
  decoders: ["h264"],
  immersive: false,
  ...loadPreferences(),
  uiScale: applyUiScaleDom(loadUiScale()),
  skipRelayOnboarding: loadSkipRelayOnboarding(),
};

const listeners = new Set<() => void>();

function set(patch: Partial<State>) {
  state = { ...state, ...patch };
  syncVisibility();
  for (const l of listeners) l();
}

/** 窗口隐藏时也降低主画面的帧率。独立弹窗由会话自身处理。 */
export function syncVisibility() {
  const visible = !document.hidden;
  for (const s of state.sessions) {
    s.setVisible(visible && (state.view === "grid" || state.view === s.id));
    s.setForeground(state.view === s.id && (!IOS || visible));
  }
}

/** 多屏总览标签：两台以上才有意义；正在看的时候不消失 */
export const showGrid = (st: State) => st.sessions.length >= 2 || (st.view === "grid" && st.sessions.length > 0);

/**
 * 给用户看的服务器状态：连不上之后在重试的，连上之前都算离线（不在「离线」和「连接中」之间来回跳）；
 * 只有第一次连接（还没出过问题）时是连接中
 */
export type ServerStatus = "connected" | "connecting" | "offline";
export const serverStatus = (st: State): ServerStatus =>
  st.server.state === "connected"
    ? "connected"
    : st.server.state === "unconfigured" || st.serverProblem
      ? "offline"
      : "connecting";

/** 标签栏从左到右的顺序 */
export function tabOrder(st: State = state): View[] {
  return [...(showGrid(st) ? ["grid"] : []), ...st.sessions.map((s) => s.id), ...(st.draft ? ["new"] : [])];
}

export const store = {
  get: () => state,
  subscribe: (fn: () => void) => {
    listeners.add(fn);
    return () => listeners.delete(fn);
  },
  setServer: (server: ServerState) => {
    const was = state.server.state;
    const serverProblem =
      server.state === "disconnected" ? server.reason : server.state === "connected" || server.state === "unconfigured" ? null : state.serverProblem;
    set({ server, serverProblem });
    if (server.state === "connected" && was !== "connected") for (const s of state.sessions) s.serverConnected();
  },
  /** 在等的被控端重新上线了（见 RemoteSession.hostOnline） */
  hostOnline: (code: number) => {
    for (const s of state.sessions) s.hostOnline(code);
  },
  setApp: (app: AppInfo) => set({ app }),
  setAccount: (account: AccountState | null) => {
    const changed = state.account?.userId !== account?.userId || state.account?.loggedIn !== account?.loggedIn;
    if (!changed) return set({ account });
    set({
      account, accountSync: null, ...switchPreferences(account),
      recent: [], draft: emptyDraft(), qrModal: null, authQrId: null, dropOfferBadge: false, iosShareActive: false, confirm: null,
    });
  },
  setAccountSync: (accountSync: State["accountSync"]) => set({ accountSync }),
  onPreferencesChanged: (callback: () => void) => { onPreferencesChanged = callback; },
  setTray: (tray: TraySnapshot | null) => set({ tray }),
  setIosHost(iosHost: State["iosHost"]) {
    const previous = state.iosHost;
    if (previous === iosHost) return;
    if (previous && iosHost && previous.code === iosHost.code && previous.hostKey === iosHost.hostKey) return;
    set({ iosHost });
  },
  setNavPage: (navPage: NavPage) =>
    set({
      navPage,
      ...(navPage === "drop" ? { dropOfferBadge: false } : {}),
      draft: state.draft ?? emptyDraft(),
      view: "new",
      immersive: false,
    }),
  setSettingsSection: (settingsSection: SettingsSection) =>
    set({ navPage: "settings", settingsSection, draft: state.draft ?? emptyDraft(), view: "new", immersive: false }),
  openSettings: (tab: SettingsTab = "general") => {
    if (tab === "drop") {
      set({ navPage: "drop", settingsTab: null, draft: state.draft ?? emptyDraft(), view: "new", immersive: false });
      return;
    }
    const settingsSection: SettingsSection = tab === "updates" ? "general" : tab;
    set({
      navPage: "settings",
      settingsSection,
      settingsTab: null,
      draft: state.draft ?? emptyDraft(),
      view: "new",
      immersive: false,
    });
  },
  closeSettings: () => set({ settingsTab: null }),
  openQrModal: (qrModal: QrModalData) => set({ qrModal }),
  closeQrModal: () => set({ qrModal: null }),
  openAuthQr: (authQrId: string) => set({ authQrId }),
  closeAuthQr: () => set({ authQrId: null }),
  setDropOfferBadge: (dropOfferBadge: boolean) => set({ dropOfferBadge }),
  setIosShareActive: (iosShareActive: boolean) => set({ iosShareActive }),
  showToast: (text: string, ok = true) => set({ toast: { ok, text } }),
  clearToast: () => set({ toast: null }),
  setUpdate: (update: UpdateStatus) => set({ update }),
  setDecoders: (decoders: Codec[]) => set({ decoders }),
  setView: (view: View) => {
    if (view === "new" && !state.draft) return store.newTab();
    set({ view, immersive: view === "new" || view === "grid" ? false : state.immersive });
  },
  setImmersive: (immersive: boolean) => set({ immersive }),
  /** 画面增强：记下来，所有会话马上按它重画 */
  setEnhance: (enhance: EnhanceLevel) => {
    if (enhance === state.enhance) return;
    saveLocal(ENHANCE_KEY, enhance);
    set({ enhance });
    notePreferenceChange("desktop.enhance");
    for (const s of state.sessions) s.refreshLayout();
  },
  /** 画面里有光标时显不显示本机的光标：记下来，所有会话马上换指针 */
  setLocalCursor: (localCursor: boolean) => {
    if (localCursor === state.localCursor) return;
    saveLocal(LOCAL_CURSOR_KEY, localCursor ? "1" : "0");
    set({ localCursor });
    notePreferenceChange("shared.localCursor");
    for (const s of state.sessions) s.refreshCursor();
  },
  setAutoKeyboard: (autoKeyboard: AutoKeyboard) => {
    if (autoKeyboard === state.autoKeyboard) return;
    saveLocal(AUTO_KEYBOARD_KEY, autoKeyboard);
    set({ autoKeyboard });
    notePreferenceChange("shared.autoKeyboard", "desktop.autoKeyboard");
  },
  /** 滚屏方式：记下来，下一次移动指针时生效 */
  setScrollStyle: (scrollStyle: ScrollStyle) => {
    if (scrollStyle === state.scrollStyle) return;
    saveLocal(SCROLL_STYLE_KEY, scrollStyle);
    set({ scrollStyle });
    notePreferenceChange("desktop.scrollStyle");
  },
  /** 外观主题：自动 / 浅色 / 深色，立即更新 DOM、localStorage 与原生跨窗口广播（来自外部同步事件时传 broadcast=false 防止回环） */
  setThemeMode: (themeMode: ThemeMode, broadcast = true) => {
    const changed = themeMode !== state.themeMode;
    saveLocal(THEME_STORAGE_KEY, themeMode);
    applyThemeDom(themeMode);
    if (changed) set({ themeMode });
    if (broadcast && changed) notePreferenceChange("shared.themeMode", "desktop.themeMode");
    if (broadcast && changed) broadcastThemeToNative(themeMode);
  },
  /** 桌面端界面字号：紧凑 / 舒适 / 偏大，立即更新 DOM 与 localStorage */
  setUiScale: (uiScale: UiScale) => {
    const changed = uiScale !== state.uiScale;
    try {
      globalThis.localStorage?.setItem(UI_SCALE_STORAGE_KEY, uiScale);
    } catch {
      // ignore
    }
    applyUiScaleDom(uiScale);
    if (changed) set({ uiScale });
  },
  /** 静音被控端本机扬声器（仅控制端播放）：记下来供新会话复用 */
  setMuteHostAudio: (muteHostAudio: boolean) => {
    if (muteHostAudio === state.muteHostAudio) return;
    saveLocal(MUTE_HOST_AUDIO_KEY, muteHostAudio ? "1" : "0");
    set({ muteHostAudio });
    notePreferenceChange("shared.muteHostAudio");
  },
  /** 自动双向同步剪贴板：记下来并立即同步到当前已打开的所有会话 */
  setAutoClipboardSync: (autoClipboardSync: boolean) => {
    if (autoClipboardSync === state.autoClipboardSync) return;
    saveLocal(AUTO_CLIPBOARD_SYNC_KEY, autoClipboardSync ? "1" : "0");
    set({ autoClipboardSync });
    notePreferenceChange("shared.autoClipboardSync");
    for (const s of state.sessions) s.applyAutoClipboardSync(autoClipboardSync);
  },
  /** 手机端会话画面顶部是否常驻显示延迟/帧率/路径状态浮层 */
  setShowStats: (showStats: boolean) => {
    if (showStats === state.showStats) return;
    saveLocal(SHOW_STATS_KEY, showStats ? "1" : "0");
    set({ showStats });
    notePreferenceChange("shared.showStats");
  },
  /** 设备列表是否为在线设备预载低分辨率加密预览画面 */
  setDevicePreview: (devicePreview: boolean) => {
    if (devicePreview === state.devicePreview) return;
    saveLocal(DEVICE_PREVIEW_KEY, devicePreview ? "1" : "0");
    set({ devicePreview });
    notePreferenceChange("shared.devicePreview");
  },
  /** 跳过中转服务器配置引导，直接进入局域网 / Tailscale 直连工作台 */
  setSkipRelayOnboarding: (skipRelayOnboarding: boolean) => {
    saveLocal(SKIP_RELAY_ONBOARDING_KEY, skipRelayOnboarding ? "1" : "0");
    if (skipRelayOnboarding !== state.skipRelayOnboarding) set({ skipRelayOnboarding });
  },

  // ── 标签 ──

  /** 打开新建连接标签（已经有了就切过去） */
  newTab: () => set({ draft: state.draft ?? emptyDraft(), view: "new", immersive: false }),
  patchDraft: (patch: Partial<Draft>) => {
    if (state.draft) set({ draft: { ...state.draft, ...patch } });
  },
  /** 关闭新建连接标签。没有会话时它是唯一的标签，不能关 */
  closeDraft: () => {
    if (!state.draft || state.sessions.length === 0) return;
    // 它在最右边：关掉后显示左边那个
    const view = state.view === "new" ? state.sessions[state.sessions.length - 1].id : state.view;
    set({ draft: null, view });
  },
  /** 连上了：新建连接标签变成这个会话的标签 */
  add: (s: RemoteSession) =>
    set({
      sessions: [...state.sessions, s],
      view: s.id,
      draft: null,
      recent: state.recent.filter((r) => r.code !== s.code),
    }),
  /** 关闭会话标签（断开连接）。和浏览器一样，关掉当前标签后显示右边的，没有就显示左边的 */
  remove: (id: string) => {
    const idx = state.sessions.findIndex((s) => s.id === id);
    if (idx < 0) return;
    const s = state.sessions[idx];
    s.dispose();
    const sessions = state.sessions.filter((x) => x.id !== id);
    const recent = [
      { code: s.code, name: s.hostName, settings: s.settings },
      ...state.recent.filter((r) => r.code !== s.code),
    ].slice(0, MAX_RECENT);
    let { view, draft } = state;
    if (sessions.length === 0) {
      draft = draft ?? emptyDraft();
      view = "new";
    } else if (view === id) {
      view = sessions[idx]?.id ?? (draft ? "new" : sessions[idx - 1].id);
    }
    set({ sessions, view, draft, recent, immersive: view === state.view ? state.immersive : false });
  },
  /** 拖动标签：把会话移到第 `to` 个（只在会话之间排序） */
  move: (id: string, to: number) => {
    const from = state.sessions.findIndex((s) => s.id === id);
    if (from < 0 || from === to || to < 0 || to >= state.sessions.length) return;
    const sessions = [...state.sessions];
    const [s] = sessions.splice(from, 1);
    sessions.splice(to, 0, s);
    set({ sessions });
  },
  /** 切到相邻的标签（循环） */
  cycle: (delta: number) => {
    const tabs = tabOrder();
    const i = tabs.indexOf(state.view);
    store.setView(tabs[(i + delta + tabs.length) % tabs.length]);
  },
  /** Ctrl+1…8 切到第 n 个标签，Ctrl+9 切到最后一个（和浏览器一样） */
  selectTab: (n: number) => {
    const tabs = tabOrder();
    const v = n >= 9 ? tabs[tabs.length - 1] : tabs[n - 1];
    if (v) store.setView(v);
  },
  setDevices: (devices: SavedDevice[], saved = state.devicesSaved) => set({ devices, devicesSaved: saved }),

  setConfirm: (confirm: Confirm) => set({ confirm }),
};

export function useStore<T>(select: (s: State) => T): T {
  return useSyncExternalStore(store.subscribe, () => select(state));
}

export function useRemoteHosts<T extends DeviceIdentity>(items: T[]): T[] {
  const iosHost = useStore((s) => s.iosHost);
  const code = useStore((s) => s.tray?.hostCode);
  return useMemo(() => {
    const desktopHost = code == null ? null : { code: String(code).padStart(6, "0") };
    return remoteDevices(items, IOS ? iosHost : desktopHost);
  }, [items, iosHost, code]);
}

export function useRemoteDevices(): SavedDevice[] {
  const devices = useStore((s) => s.devices);
  return useRemoteHosts(devices);
}

/** 导出当前前端偏好快照供 WebDAV 备份/同步 */
export function exportFrontendPrefs(): FrontendPrefs {
  return {
    shared: {
      localCursor: state.localCursor,
      muteHostAudio: state.muteHostAudio,
      autoClipboardSync: state.autoClipboardSync,
      showStats: state.showStats,
      devicePreview: state.devicePreview,
      autoKeyboard: state.autoKeyboard,
      themeMode: state.themeMode,
    },
    desktop: {
      autoKeyboard: state.autoKeyboard,
      enhance: state.enhance,
      scrollStyle: state.scrollStyle,
      themeMode: state.themeMode,
    },
    pendingLocalSettings: pendingPreferences.size > 0,
    changedSettings: [...pendingPreferences],
  };
}

export function loadScopedThemeMode(): ThemeMode {
  const saved = readLocal(THEME_STORAGE_KEY);
  return preferenceScope ? THEME_MODES.find((mode) => mode === saved) ?? "auto" : loadThemeMode();
}

/** 将 WebDAV 恢复/同步得到的偏好应用到本机 */
export function applyFrontendPrefs(
  shared?: Record<string, unknown> | null,
  desktop?: Record<string, unknown> | null,
) {
  applyingPreferences = true;
  try {
    applyPreferences(shared, desktop);
  } finally {
    applyingPreferences = false;
  }
}

function applyPreferences(
  shared?: Record<string, unknown> | null,
  desktop?: Record<string, unknown> | null,
) {
  if (shared) {
    if (typeof shared.localCursor === "boolean") store.setLocalCursor(shared.localCursor);
    if (typeof shared.muteHostAudio === "boolean") store.setMuteHostAudio(shared.muteHostAudio);
    if (typeof shared.autoClipboardSync === "boolean") store.setAutoClipboardSync(shared.autoClipboardSync);
    if (typeof shared.showStats === "boolean") store.setShowStats(shared.showStats);
    if (typeof shared.devicePreview === "boolean") store.setDevicePreview(shared.devicePreview);
    if (shared.autoKeyboard === "off" || shared.autoKeyboard === "system" || shared.autoKeyboard === "virtual") {
      store.setAutoKeyboard(shared.autoKeyboard);
    }
    if (typeof shared.themeMode === "string" && THEME_MODES.includes(shared.themeMode as ThemeMode)) {
      store.setThemeMode(shared.themeMode as ThemeMode);
    }
  }
  if (desktop) {
    const keyboard = desktop.autoKeyboard;
    if (keyboard === "off" || keyboard === "system" || keyboard === "virtual") store.setAutoKeyboard(keyboard);
    if (typeof desktop.enhance === "string" && ENHANCE_LEVELS.includes(desktop.enhance as EnhanceLevel)) {
      store.setEnhance(desktop.enhance as EnhanceLevel);
    }
    if (typeof desktop.scrollStyle === "string" && SCROLL_STYLES.includes(desktop.scrollStyle as ScrollStyle)) {
      store.setScrollStyle(desktop.scrollStyle as ScrollStyle);
    }
    if (typeof desktop.themeMode === "string" && THEME_MODES.includes(desktop.themeMode as ThemeMode)) {
      store.setThemeMode(desktop.themeMode as ThemeMode);
    }
  }
}

/** 会话显示的名字：在我的设备里起过名字就用它，否则用对方的设备名，都没有就是控制码 */
export function useSessionTitle(s: RemoteSession): string {
  const alias = useStore((st) => st.devices.find((d) => d.code === s.code)?.alias ?? null);
  return alias || s.hostName || fmtCode(s.code);
}

/** 订阅单个会话的变化 */
export function useSession(s: RemoteSession | undefined): number {
  const sub = useCallback(
    (fn: () => void) => {
      if (!s) return () => {};
      const off = s.subscribe(fn);
      return () => void off();
    },
  setAdvancedMode(v: boolean) {
    try { writeLocal(ADVANCED_MODE_KEY, v ? "1" : "0"); } catch {}
    patch({ advancedMode: v });
  },
    [s],
  );
  const get = useCallback(() => (s ? s.getVersion() : 0), [s]);
  return useSyncExternalStore(sub, get);
}
