// 桌面版：控制台是 Tauri 窗口，控制端服务在同一个进程里（client/src-tauri）。
//
// 会话和网页版一样走 WebSocket（console.ts）：连的是本程序只监听 127.0.0.1 的服务，地址由 `console_url` 命令给出，
// 带着随机令牌（见 src-tauri/src/console.rs）。窗口、语言、我的设备这些还是 Tauri 的命令和事件。
// 剪贴板由 Rust 同步这台电脑的。
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { getCurrentWindow, LogicalSize } from "@tauri-apps/api/window";
import { aspectWindowSize } from "../fit";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import type {
  AccountApi,
  AccountState,
  AppInfo,
  Backend,
  CaptchaChallenge,
  CaptchaVerifyResult,
  HostShareInfo,
  NativeFileDropEvent,
  ParsedInvite,
  PopoutFrames,
  QrCreateResult,
  QrPollResult,
  QrScanResult,
  RepoWatchSnapshot,
  SavedDevice,
  ScanDropControlApi,
  ServerEntry,
  SessionListResult,
  ShareConfigApi,
  ShareImportResult,
  SmsSendResult,
  SyncActionResult,
  TrayApi,
  TraySnapshot,
  UpdateStatus,
  UnlockOptions,
  Updates,
  WebDavApi,
  WebDavConfig,
  WebDavTestResult,
  WindowFrame,
} from "../api";
import { IOS } from "../ios";
import { ConsoleLink } from "../console";
import { reportFirstPaint } from "../visibility";
import type { Lang, LanguageChange } from "../i18n";

/** 把异步注册的监听变成同步返回的取消函数 */
function unlistenLater(p: Promise<UnlistenFn>): () => void {
  return () => void p.then((f) => f());
}

function windowFrame(): WindowFrame {
  const w = getCurrentWindow();
  if (!IOS) {
    void reportFirstPaint(w).catch((e) => console.warn("can't report the first paint", e));
  }
  let previous: LogicalSize | null = null;
  // Serialize rotations and tab switches so a late resize cannot overwrite a restore.
  let pending = Promise.resolve();
  const queue = (fn: () => Promise<void>) => (pending = pending.catch(() => {}).then(fn));
  return {
    fitAndroidScreen: (ratio, viewport) => queue(async () => {
      if (!viewport.isConnected || await w.isMaximized() || await w.isFullscreen()) return;
      const rect = viewport.getBoundingClientRect();
      if (!rect.width || !rect.height) return;
      const chromeW = Math.max(0, window.innerWidth - rect.width);
      const chromeH = Math.max(0, window.innerHeight - rect.height);
      const target = aspectWindowSize(ratio, screen.availWidth, screen.availHeight - Math.max(0, window.outerHeight - window.innerHeight), chromeW, chromeH);
      if (!target) return;
      previous ??= new LogicalSize(window.innerWidth, window.innerHeight);
      await w.setMinSize(new LogicalSize(Math.min(320, target.width), Math.min(280, target.height)));
      await w.setSize(new LogicalSize(target.width, target.height));
    }),
    restoreAndroidWindow: () => queue(async () => {
      const size = previous;
      previous = null;
      if (!size) return;
      await w.setMinSize(new LogicalSize(820, 560));
      if (!(await w.isMaximized()) && !(await w.isFullscreen())) await w.setSize(size);
    }),
    minimize: () => w.minimize(),
    toggleMaximize: () => w.toggleMaximize(),
    isMaximized: () => w.isMaximized(),
    startDragging: () => w.startDragging(),
    onResized: (cb) => unlistenLater(w.onResized(() => cb())),
    close: () => w.close(),
    destroy: () => w.destroy(),
    onCloseRequested: (cb) =>
      unlistenLater(
        w.onCloseRequested((e) => {
          if (cb()) return;
          e.preventDefault();
          // 例如在任务栏上关闭最小化的窗口：先把窗口拿出来，用户才看得到询问
          void w.unminimize().then(() => w.setFocus());
        }),
      ),
  };
}

/** 弹出窗口（见 lib/popout.ts、src-tauri/src/popout.rs） */
const popoutFrames: PopoutFrames = {
  setFullscreen: (label, on) => invoke<void>("popout_set_fullscreen", { label, on }),
  isFullscreen: (label) => invoke<boolean>("popout_fullscreen", { label }),
  focus: (label) => invoke<void>("popout_focus", { label }),
  close: (label) => invoke<void>("popout_close", { label }),
};

/** 自动更新（见 src-tauri/src/update/）：状态由 Rust 维护，托盘菜单里的操作也会发 update-changed */
const updates: Updates = {
  status: () => invoke<UpdateStatus>("update_status"),
  onChanged: (cb) => unlistenLater(listen<UpdateStatus>("update-changed", (e) => cb(e.payload))),
  check: () => invoke<void>("update_check"),
  install: () => invoke<void>("update_install"),
  openPage: () => invoke<void>("update_open_page"),
  setChannel: (channel) => invoke<void>("update_set_channel", { channel }),
  setAutoCheck: (on) => invoke<void>("update_set_auto_check", { on }),
};

/** 私有版账号登录、白名单校验与跨端扫码登录（见 src-tauri/src/account.rs） */
const accountApi: AccountApi = {
  state: () => invoke<AccountState>("auth_state"),
  verify: () => invoke<AccountState>("auth_verify"),
  onChanged: (cb) => unlistenLater(listen<AccountState>("auth-changed", (e) => cb(e.payload))),
  captchaChallenge: (purpose: string) => invoke<CaptchaChallenge>("auth_captcha_challenge", { purpose }),
  captchaVerify: (challengeId: string, x: number, durationMs: number, trail: [number, number, number][]) =>
    invoke<CaptchaVerifyResult>("auth_captcha_verify", { challengeId, x, durationMs, trail }),
  sendSms: (phone: string, captchaToken: string) => invoke<SmsSendResult>("auth_send_sms", { phone, captchaToken }),
  verifySms: (phone: string, code: string, password: string | null | undefined, captchaToken: string) =>
    invoke<AccountState>("auth_verify_sms", { phone, code, password: password ?? null, captchaToken }),
  loginPassword: (phone: string, password: string, captchaToken: string) =>
    invoke<AccountState>("auth_login_password", { phone, password, captchaToken }),
  resetPassword: (phone: string, code: string, password: string, captchaToken: string) =>
    invoke<AccountState>("auth_reset_password", { phone, code, password, captchaToken }),
  setPassword: (password: string, currentPassword?: string | null) =>
    invoke<AccountState>("auth_set_password", { password, currentPassword: currentPassword ?? null }),
  qrCreate: (deviceName?: string | null) => invoke<QrCreateResult>("auth_qr_create", { deviceName: deviceName ?? null }),
  qrPoll: (qrId: string) => invoke<QrPollResult>("auth_qr_poll", { qrId }),
  qrCancel: (qrId: string) => invoke<void>("auth_qr_cancel", { qrId }),
  qrScan: (qrId: string) => invoke<QrScanResult>("auth_qr_scan", { qrId }),
  qrConfirm: (qrId: string, approve: boolean) => invoke<string>("auth_qr_confirm", { qrId, approve }),
  sessions: () => invoke<SessionListResult>("auth_sessions"),
  revokeSession: (sessionId: string) => invoke<SessionListResult>("auth_revoke_session", { sessionId }),
  revokeOtherSessions: () => invoke<SessionListResult>("auth_revoke_other_sessions"),
  logout: () => invoke<AccountState>("auth_logout"),
  switchSavedAccount: (userId: string) => invoke<AccountState>("auth_switch_saved_account", { userId }),
};

/** WebDAV / 账号单文件云同步（见 src-tauri/src/webdav.rs） */
const webdavApi: WebDavApi = {
  loadConfig: (expectedUserId) => invoke<WebDavConfig>("webdav_load_config", { expectedUserId }),
  saveConfig: (config, expectedUserId) => invoke<WebDavConfig>("webdav_save_config", { config, expectedUserId }),
  test: (config, expectedUserId) => invoke<WebDavTestResult>("webdav_test", { config, expectedUserId }),
  backup: (frontend, expectedUserId) => invoke<SyncActionResult>("webdav_backup", { frontend, expectedUserId }),
  restore: (selection, frontend, expectedUserId) =>
    invoke<SyncActionResult>("webdav_restore", { selection, frontend, expectedUserId }),
  sync: (selection, frontend, expectedUserId) =>
    invoke<SyncActionResult>("webdav_sync", { selection, frontend, expectedUserId }),
  pullRemote: (frontend, expectedUserId) =>
    invoke<SyncActionResult>("webdav_pull_remote", { frontend, expectedUserId }),
  watch: (revision, expectedUserId) =>
    invoke<RepoWatchSnapshot>("webdav_watch", { revision, expectedUserId }),
};

/** 托盘与控制台同源同步（见 src-tauri/src/lib.rs 的 tray_state / tray_action） */
const trayApi: TrayApi = {
  state: () => invoke<TraySnapshot>("tray_state"),
  onChanged: (cb) => unlistenLater(listen<TraySnapshot>("tray-state", (e) => cb(e.payload))),
  action: (action: string) => invoke<void>("tray_action", { action }),
};

/** 严格白名单配置文本导出与导入（见 crates/airhand-link/src/share_cfg.rs） */
const shareConfigApi: ShareConfigApi = {
  exportText: () => invoke<string>("export_share_config"),
  importText: (raw: string) => invoke<ShareImportResult>("import_share_config", { raw }),
};

const scandropApi: ScanDropControlApi = {
  getFloatEnabled: async () => {
    const s = await invoke<{ scandropFloatEnabled?: boolean }>("scandrop_state");
    return s.scandropFloatEnabled !== false;
  },
  setFloatEnabled: (enabled: boolean) => invoke<void>("scandrop_set_float_enabled", { enabled }),
  getSettings: async () => {
    const s = await invoke<{
      scandropUrl?: string;
      scandropUrlLocked?: boolean;
      scandropHotkey?: string;
      scandropFloatEnabled?: boolean;
      dropTempDays?: number;
    }>("scandrop_state");
    return {
      scandropUrl: s.scandropUrl ?? "",
      scandropUrlLocked: s.scandropUrlLocked === true,
      scandropHotkey: s.scandropHotkey ?? "",
      scandropFloatEnabled: s.scandropFloatEnabled !== false,
      dropTempDays: s.dropTempDays ?? 7,
    };
  },
  saveSettings: (settings) =>
    invoke<void>("scandrop_save_settings", {
      scandropUrl: settings.scandropUrl,
      scandropHotkey: settings.scandropHotkey,
      scandropFloatEnabled: settings.scandropFloatEnabled,
      dropTempDays: settings.dropTempDays,
    }),
  openWindow: () => invoke<void>("scandrop_open_window"),
  saveUrl: async (url: string) => {
    const s = await invoke<{ scandropHotkey: string; scandropFloatEnabled?: boolean; dropTempDays: number }>("scandrop_state");
    await invoke<void>("scandrop_save_settings", {
      scandropUrl: url,
      scandropHotkey: s.scandropHotkey,
      scandropFloatEnabled: s.scandropFloatEnabled ?? true,
      dropTempDays: s.dropTempDays,
    });
  },
  joinRoom: async (roomId: string, keyB64: string, accountRoom = false) => {
    await invoke("scandrop_join_room", { roomId, keyB64, accountRoom });
  },
};

class DesktopConsole extends ConsoleLink implements Backend {
  readonly kind = "desktop" as const;
  readonly frame = IOS ? null : windowFrame();
  readonly popouts = IOS ? undefined : popoutFrames;
  readonly updates = IOS ? undefined : updates;
  readonly account = accountApi;
  readonly webdav = webdavApi;
  readonly tray = IOS ? undefined : trayApi;
  readonly shareConfig = IOS ? undefined : shareConfigApi;
  readonly scandrop = IOS ? { ...scandropApi, openWindow: async () => {
    const { store } = await import("../store");
    store.setNavPage("drop");
  }} : scandropApi;

  readonly unlockVault = {
    configured: (sid: number) => this.nativeCall<UnlockOptions | null>("unlockConfigured", { sid }),
    configure: (sid: number, secret: string | null, options: UnlockOptions | null) =>
      this.nativeCall<UnlockOptions | null>("configureUnlock", { sid, secret, options }),
    submit: (sid: number, manual = false) => this.nativeCall<boolean>("unlockSaved", { sid, manual }),
  };
  readonly savedDeviceUnlock = (code: string, hostKey: string, change: boolean, expectedUserId?: string, password?: string | null, options?: UnlockOptions | null) =>
    invoke<UnlockOptions | null>("saved_device_unlock", { code, hostKey, change, expectedUserId, password: password ?? null, options: options ?? null });

  readonly peerDirectHints = () => invoke<string[]>("peer_direct_hints");

  readonly offerDropPaths = (sid: number, paths: string[]) =>
    this.nativeCall<void>("offerDropPaths", { sid, paths });

  readonly onNativeFileDrop = async (cb: (event: NativeFileDropEvent) => void) => {
    let active = true;
    const stop = await getCurrentWebview().onDragDropEvent((event) => {
      if (!active) return;
      const position = "position" in event.payload ? event.payload.position : null;
      const scale = devicePixelRatio || 1;
      if (event.payload.type === "leave") {
        cb({ type: "leave" });
        return;
      }
      if (!position) return;
      const x = position.x / scale;
      const y = position.y / scale;
      if (event.payload.type === "drop") {
        cb({ type: "drop", paths: event.payload.paths, x, y });
      } else if (event.payload.type === "enter") {
        cb({ type: "enter", paths: event.payload.paths, x, y });
      } else {
        cb({ type: "over", x, y });
      }
    });
    return () => {
      active = false;
      stop();
    };
  };

  constructor() {
    super(() => invoke<string>("console_url"));
  }

  localClipboardText() {
    if (!IOS) return invoke<string>("clipboard_text");
    return invoke<string>("clipboard_text").catch(() => navigator.clipboard.readText());
  }

  switchToHost() {
    return invoke<void>("switch_to_host");
  }

  loadDevices(expectedUserId?: string) {
    return invoke<SavedDevice[]>("devices_load", { expectedUserId: expectedUserId ?? null });
  }

  saveDevices(devices: SavedDevice[], expectedUserId?: string) {
    return invoke<void>("devices_save", { devices, expectedUserId: expectedUserId ?? null });
  }

  setLanguage(lang: Lang) {
    return invoke<LanguageChange>("set_language", { lang });
  }

  onLangChanged(cb: (change: LanguageChange) => void) {
    return unlistenLater(listen<LanguageChange>("lang-changed", (e) => cb(e.payload)));
  }

  readonly saveServer = (server: string, serverFp: string) =>
    invoke<AppInfo>("save_server", { server, serverFp });

  readonly saveServers = (servers: ServerEntry[], activeServer: string) =>
    invoke<AppInfo>("save_servers", { servers, activeServer });

  readonly parseServerInvite = (input: string) =>
    invoke<ParsedInvite>("parse_server_invite", { input });

  readonly formatServerInvite = (addr: string, fp: string, name?: string | null) =>
    invoke<string>("format_server_invite", { addr, fp, name: name ?? null });

  readonly renderInviteQrSvg = (uri: string) =>
    invoke<string>("render_invite_qr_svg", { uri });

  readonly onOpenServerPanel = IOS ? undefined : (cb: () => void) =>
    unlistenLater(listen("open-server-panel", () => cb()));

  readonly takeOpenServerPanel = IOS ? undefined : () => invoke<boolean>("take_open_server_panel");

  readonly onOpenHostQr = IOS ? undefined : (cb: () => void) =>
    unlistenLater(listen("open-host-qr", () => cb()));

  readonly takeOpenHostQr = IOS ? undefined : () => invoke<boolean>("take_open_host_qr");

  readonly hostShareInfo = IOS ? undefined : () => invoke<HostShareInfo>("host_share_info");

  // 换成物理像素交给 Rust：各系统怎么移、移不了时报错，见 src-tauri/src/pointer.rs
  readonly warpPointer = IOS ? undefined : (x: number, y: number) => {
    const dpr = devicePixelRatio || 1;
    return invoke<void>("warp_pointer", { x: Math.round(x * dpr), y: Math.round(y * dpr) });
  };

  // 不直接用 setFullscreen：无边框窗口全屏时还要停用拖动边缘改大小（见 src-tauri/src/fullscreen.rs）
  private displayChange = Promise.resolve();
  setWindowFullscreen(on: boolean) {
    const apply = () => invoke<void>("set_fullscreen", { on });
    if (!IOS) return apply();
    // Finish the previous session's exit before showing the next session.
    this.displayChange = this.displayChange.then(apply, apply);
    return this.displayChange;
  }

  // 不用 isFullscreen：macOS 上的全屏是自己把窗口铺满屏幕（见 src-tauri/src/fullscreen.rs），它不知道，进全屏时窗口一变大就会被当成退出了
  onWindowFullscreenExit(cb: () => void) {
    if (IOS) return () => {};
    return unlistenLater(
      getCurrentWindow().onResized(async () => {
        if (!(await invoke<boolean>("window_fullscreen"))) cb();
      }),
    );
  }
}

export function tauriBackend(): Backend {
  return new DesktopConsole();
}
