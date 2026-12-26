import { VirtualKeyboard, VirtualPointer, type PointerMode } from "./VirtualInput";
import { PhoneNavigation, PhoneSessionControls, PhoneViewportMap, type SessionMenu } from "./PhoneSessionControls";
import { IOS } from "../lib/ios";
import { scanAndApplyIosQr } from "../lib/inviteDispatch";
import { type ReactNode, type RefObject, useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { closeTab, fmtCode, nativeMonitorSpec, toggleFullscreen } from "../lib/actions";
import { validMonitorSide } from "../lib/fit";
import { api, MOUSE_MODES, type MouseMode, type Platform, type PowerAction } from "../lib/api";
import { type MsgKey, t, useT } from "../lib/i18n";
import { LocalFiles } from "../lib/files";
import { errorText, noticeText, problemText, sessionStateText } from "../lib/messages";
import { CODEC_LABEL, REFRESH_RATES, withFrameRate } from "../lib/presets";
import { SCROLL_STYLES } from "../lib/scroll-style";
import { SCALE_MODES, ZOOM_LEVELS, type RemoteSession } from "../lib/session";
import { store, useSession, useSessionTitle, useStore, type AutoKeyboard } from "../lib/store";
import {
  IconChevron,
  IconClipboard,
  IconBolt,
  IconCpu,
  IconExpand,
  IconEye,
  IconFit,
  IconFolder,
  IconGamepad,
  IconKeyboard,
  IconKey,
  IconMonitor,
  IconMore,
  IconClose,
  IconMouse,
  IconPointer,
  IconPopIn,
  IconPopOut,
  IconPower,
  IconRefresh,
  IconShield,
  IconShieldOff,
  IconShrink,
  IconSliders,
  IconTerminal,
  IconVolume,
  IconVolumeOff,
  IconWarn,
} from "./Icons";
import { DevicePowerDialog, DeviceUnlockDialog } from "./DeviceControlDialogs";
import { Popover } from "./Popover";
import { QualityPanel, fmtKbps } from "./QualityPanel";
import { RemoteExplorerModal } from "./RemoteExplorerModal";
import { RemoteTerminalModal } from "./RemoteTerminalModal";
import { SessionCommandPalette, type PaletteCommand } from "./SessionCommandPalette";
import { targetFromSession } from "../lib/remoteTools";
import { updatePreviewFromSession } from "../lib/devicePreview";
import { getDeviceThumbnail } from "../lib/thumbnails";

/** 把会话的 canvas 挂到当前位置（同一时刻只会挂在一个地方） */
export function CanvasHost({ s, interactive, phone = false }: { s: RemoteSession; interactive: boolean; phone?: boolean }) {
  const ref = useRef<HTMLDivElement>(null);
  const scrollStyle = useStore((st) => st.scrollStyle);
  useLayoutEffect(() => {
    const el = ref.current!;
    s.attach(el, phone);
    s.setInteractive(interactive);
    if (interactive) s.focus();
    return () => {
      s.setInteractive(false);
      s.detach();
    };
  }, [s, interactive, phone]);
  const native = (interactive || phone) && s.scaleMode === "native";
  if (phone) return <div ref={ref} className={`canvas-host phone-canvas ${s.scaleMode === "fit" ? "safe-fit" : ""} ${native ? "native" : ""}`} />;
  // 自动滚动、边缘滚动时不显示滚动条（见 scroll-style.ts）
  return <div ref={ref} className={`canvas-host ${native ? "native" : ""} ${native && s.zoom === 1 && scrollStyle !== "bar" ? "auto-scroll" : ""}`} />;
}

type Combo = { label: MsgKey; keys: string[] };

const WINDOWS_COMBOS: Combo[] = [
  { label: "combo.ctrlAltDel", keys: ["ControlLeft", "AltLeft", "Delete"] },
  { label: "combo.snip", keys: ["MetaLeft", "ShiftLeft", "KeyS"] },
  { label: "combo.captureWindow", keys: ["AltLeft", "PrintScreen"] },
  { label: "combo.saveScreenshot", keys: ["MetaLeft", "PrintScreen"] },
  { label: "combo.winStart", keys: ["MetaLeft"] },
  { label: "combo.altTab", keys: ["AltLeft", "Tab"] },
  { label: "combo.winD", keys: ["MetaLeft", "KeyD"] },
  { label: "combo.winE", keys: ["MetaLeft", "KeyE"] },
  { label: "combo.winR", keys: ["MetaLeft", "KeyR"] },
  { label: "combo.taskManager", keys: ["ControlLeft", "ShiftLeft", "Escape"] },
  { label: "combo.altF4", keys: ["AltLeft", "F4"] },
  { label: "combo.printScreen", keys: ["PrintScreen"] },
];

// Linux 桌面（GNOME / KDE 等）的常用快捷键
const LINUX_COMBOS: Combo[] = [
  { label: "combo.printScreen", keys: ["PrintScreen"] },
  { label: "combo.super", keys: ["MetaLeft"] },
  { label: "combo.altTab", keys: ["AltLeft", "Tab"] },
  { label: "combo.superD", keys: ["MetaLeft", "KeyD"] },
  { label: "combo.terminal", keys: ["ControlLeft", "AltLeft", "KeyT"] },
  { label: "combo.altF2", keys: ["AltLeft", "F2"] },
  { label: "combo.superL", keys: ["MetaLeft", "KeyL"] },
  { label: "combo.altF4", keys: ["AltLeft", "F4"] },
];

// macOS 的常用快捷键（Command 键在对方那边就是 MetaLeft）
const MAC_COMBOS: Combo[] = [
  { label: "combo.macRegion", keys: ["MetaLeft", "ShiftLeft", "Digit4"] },
  { label: "combo.macFull", keys: ["MetaLeft", "ShiftLeft", "Digit3"] },
  { label: "combo.cmdTab", keys: ["MetaLeft", "Tab"] },
  { label: "combo.spotlight", keys: ["MetaLeft", "Space"] },
  { label: "combo.missionControl", keys: ["ControlLeft", "ArrowUp"] },
  { label: "combo.forceQuit", keys: ["MetaLeft", "AltLeft", "Escape"] },
  { label: "combo.cmdQ", keys: ["MetaLeft", "KeyQ"] },
  { label: "combo.lockMac", keys: ["ControlLeft", "MetaLeft", "KeyQ"] },
  { label: "combo.screenshotMac", keys: ["MetaLeft", "ShiftLeft", "Digit5"] },
];

/** 被控端平台对应的快捷键。hello 之前不知道平台，按系统名称猜（Windows 报告 "Windows 11 ..."，macOS 报告 "macOS 15.3"） */
const combosFor = (platform: Platform | null, os: string) => {
  if (platform === "mac") return MAC_COMBOS;
  if (platform === "linux") return LINUX_COMBOS;
  if (platform === "windows") return WINDOWS_COMBOS;
  return os === "" || /windows/i.test(os) ? WINDOWS_COMBOS : /^macos/i.test(os) ? MAC_COMBOS : LINUX_COMBOS;
};

/** 鼠标模式的图标（工具栏的鼠标按钮显示现在的） */
const MOUSE_ICONS: Record<MouseMode, typeof IconMouse> = { auto: IconMouse, desktop: IconPointer, game: IconGamepad };

/** 顶端热区的高度（和 .hot-edge 一致） */
const HOT_EDGE = 6;
/** 鼠标从这个高度以内移出网页，也算移到了顶端（例如 macOS 的菜单栏常驻、带刘海的屏幕，网页顶端上面还有一条） */
const LEAVE_TOP = 48;
/**
 * 工具栏周围这一圈内不收起：跨过热区和工具栏之间的空隙；macOS 上的网页版全屏时鼠标碰到顶端，
 * 系统菜单栏和浏览器的工具栏会滑下来盖住工具栏，鼠标往下移出它们时还在这一圈里
 * （桌面版全屏时菜单栏不出现，见 src-tauri/src/fullscreen.rs）
 */
const KEEP_NEAR = 32;

/**
 * 全屏时悬浮工具栏的显示 / 收起。不用 CSS :hover：macOS 的系统菜单栏盖住顶端时网页就不算悬停了，
 * 工具栏会马上收起。这里只在鼠标明确离开（在网页里移到了工具栏附近以外）时才收起。
 * `win`：工具栏在哪个窗口里（弹出窗口的工具栏也用它，见 PopoutView）
 */
export function useToolbarReveal(active: boolean, toolbar: RefObject<HTMLElement | null>, win: Window = window) {
  // 全屏中切换到别的连接时会重新挂载，这时鼠标还在工具栏上：先显示
  const [revealed, setRevealed] = useState(active);
  const shown = useRef(active);
  useEffect(() => {
    const set = (v: boolean) => {
      shown.current = v;
      setRevealed(v);
    };
    if (!active) {
      set(false);
      return;
    }
    const near = (x: number, y: number) => {
      const r = toolbar.current?.getBoundingClientRect();
      return !!r && x >= r.left - KEEP_NEAR && x <= r.right + KEEP_NEAR && y <= r.bottom + KEEP_NEAR;
    };
    const onPointer = (e: PointerEvent) => {
      // 按着键拖动时（例如把远程的窗口拖到顶端）不弹出；触摸屏点一下顶端也能弹出
      if (e.clientY <= HOT_EDGE && (e.buttons === 0 || e.type === "pointerdown")) set(true);
      else if (shown.current && !near(e.clientX, e.clientY)) set(false);
    };
    const onLeave = (e: MouseEvent) => {
      if (e.relatedTarget) return; // 还在网页里
      set(e.clientY <= LEAVE_TOP && e.buttons === 0);
    };
    const doc = win.document;
    win.addEventListener("pointermove", onPointer);
    win.addEventListener("pointerdown", onPointer);
    doc.addEventListener("mouseout", onLeave);
    return () => {
      win.removeEventListener("pointermove", onPointer);
      win.removeEventListener("pointerdown", onPointer);
      doc.removeEventListener("mouseout", onLeave);
    };
  }, [active, toolbar, win]);
  return revealed;
}

export function SessionView({ s }: { s: RemoteSession }) {
  // 订阅语言切换（文案直接用导入的 t）
  useT();
  useSession(s);
  const immersive = useStore((st) => st.immersive);
  useEffect(() => {
    if (!s.extendWanted || s.extendState !== "on" || s.extendSizing === "locked") return;
    let timer: number;
    const resize = () => {
      clearTimeout(timer);
      timer = window.setTimeout(() => {
        const { width, height } = nativeMonitorSpec();
        s.adaptExtendedDisplay(width, height);
      }, 350);
    };
    resize();
    window.addEventListener("resize", resize);
    return () => {
      clearTimeout(timer);
      window.removeEventListener("resize", resize);
    };
  }, [s, s.extendWanted, s.extendState, s.extendSizing]);
  const multi = useStore((st) => st.sessions.length > 1);
  const title = useSessionTitle(s);
  const [menu, setMenu] = useState<SessionMenu>(null);
  const [toast, setToast] = useState<string | null>(null);
  const [confirmPower, setConfirmPower] = useState<PowerAction | null>(null);
  const [unlockSid, setUnlockSid] = useState<number | null>(null);
  const [powerOpen, setPowerOpen] = useState(false);
  const [railOpen, setRailOpen] = useState(false);
  const autoKeyboard = useStore(st => st.autoKeyboard);
  type KeyboardMode = Exclude<AutoKeyboard, "off" | "system">;
  const [keyboard, setKeyboard] = useState<{ mode: KeyboardMode; automatic: boolean } | null>(null);
  const [imeFocusTick, setImeFocusTick] = useState(0);
  const keyboardOpen = keyboard !== null;
  const isDesktopHost = s.hostPlatform !== "android" && s.hostPlatform !== "ios";
  const initialMode = IOS && isDesktopHost ? "trackpad" : "touch";
  const [pointerMode, setPointerMode] = useState<PointerMode>(initialMode);
  const previousMode = useRef<Exclude<PointerMode, "mouse">>(initialMode);
  const [mouseCollapsed, setMouseCollapsed] = useState(false);
  const [powerBusy, setPowerBusy] = useState(false);
  const [explorerOpen, setExplorerOpen] = useState(false);
  const [terminalOpen, setTerminalOpen] = useState<{ open: boolean; cwd?: string }>({ open: false });
  const [paletteOpen, setPaletteOpen] = useState(false);
  /** 正在往画面上拖文件 */
  const [dropping, setDropping] = useState(false);
  const [nativeDropPaths, setNativeDropPaths] = useState<string[]>([]);
  const live = s.state === "live";
  useLayoutEffect(() => {
    if (!IOS) return;
    void api.setWindowFullscreen(true).catch(console.warn);
    return () => { void api.setWindowFullscreen(false).catch(console.warn); };
  }, []);
  // 对方要求配对码、或者对方的身份变了（要重新配对）时输入的配对码
  const [pairing, setPairing] = useState("");
  const needsPairing =
    s.state === "closed" &&
    (s.closedReason?.kind === "pairingRequired" ||
      s.closedReason?.kind === "pairingFailed" ||
      s.closedReason?.kind === "pairingUnavailable" ||
      s.closedReason?.kind === "hostKeyChanged");
  const toolbarRef = useRef<HTMLElement>(null);
  const revealed = useToolbarReveal(!IOS && immersive, toolbarRef);
  // 菜单关掉后键盘回到远程画面（例如按 Esc 关掉画质面板后接着打字）
  const closeMenu = useCallback(() => {
    setMenu(null);
    s.focus();
  }, [s]);
  const toggleMenu = (m: SessionMenu) => setMenu((cur) => (cur === m ? null : m));
  const allowInput = live && s.sid !== null && !s.viewOnly && s.hostPlatform !== "ios";
  const chooseMode = (next: PointerMode) => {
    if (pointerMode !== "mouse") previousMode.current = pointerMode;
    setMenu(null);
    setRailOpen(false);
    setKeyboard(null);
    setMouseCollapsed(false);
    setPointerMode(next === "mouse" && pointerMode === "mouse" ? previousMode.current : next);
    s.focus();
  };
  const toggleKeyboard = (ime = false) => {
    setMenu(null);
    setRailOpen(false);
    setKeyboard(current => current ? null : { mode: ime ? "compose" : "virtual", automatic: false });
    if (keyboardOpen) s.focus();
  };
  const toggleViewOnly = () => {
    const next = !s.viewOnly;
    s.setViewOnly(next);
    setToast(t(next ? "viewOnly.on" : "viewOnly.off"));
  };
  const openExplorer = () => { setMenu(null); setExplorerOpen(true); };
  const openTerminal = () => { setMenu(null); setTerminalOpen({ open: true }); };
  const unlock = () => { setMenu(null); setUnlockSid(s.sid); };
  const power = () => { setMenu(null); setPowerOpen(true); };
  useLayoutEffect(() => {
    setKeyboard(null);
    setPointerMode(initialMode);
    previousMode.current = initialMode;
    setMouseCollapsed(false);
    setPowerOpen(false);
    setConfirmPower(null);
    setUnlockSid(null);
    setExplorerOpen(false);
    setTerminalOpen({ open: false });
    setPaletteOpen(false);
    setMenu(null);
    setRailOpen(false);
  }, [s, s.sid, allowInput, initialMode]);

  // 活跃会话切换/卸载时，若开启预览且未锁屏，将当前画面即时写回内存级设备预览缓存
  useEffect(() => {
    return () => {
      if (!store.get().devicePreview || s.state !== "live" || s.hostLocked) return;
      const snap = s.capturePreviewThumbnail();
      if (snap) {
        updatePreviewFromSession({ code: s.code, hostKey: s.hostKey }, snap.dataUrl, snap.width, snap.height);
      }
    };
  }, [s]);

  // 桌面端会话内 Ctrl+K / Cmd+K 呼出快捷命令面板
  useEffect(() => {
    if (IOS) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && !e.altKey && !e.shiftKey && e.key.toLowerCase() === "k") {
        e.preventDefault();
        e.stopPropagation();
        setPaletteOpen((v) => !v);
      }
    };
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  }, []);

  const paletteCommands: PaletteCommand[] = [
    {
      id: "fullscreen",
      label: t(immersive ? "session.exitFullscreen" : "session.fullscreen"),
      keywords: "fullscreen 全屏",
      icon: immersive ? <IconShrink size={15} /> : <IconExpand size={15} />,
      run: () => void toggleFullscreen(),
    },
    {
      id: "view-only",
      label: t("viewOnly.toggle"),
      hint: s.viewOnly ? "ON" : "OFF",
      keywords: "view only 仅观看",
      icon: <IconEye size={15} />,
      run: toggleViewOnly,
    },
    {
      id: "audio",
      label: t(s.audioEnabled ? "session.soundMuted" : "session.sound"),
      keywords: "audio sound mute 声音 静音",
      icon: s.audioEnabled ? <IconVolumeOff size={15} /> : <IconVolume size={15} />,
      run: () => s.setAudioEnabled(!s.audioEnabled),
    },
    ...(live && !s.viewOnly && isDesktopHost
      ? [
          {
            id: "explorer",
            label: t("explorer.title"),
            keywords: "files explorer 文件",
            icon: <IconFolder size={15} />,
            run: openExplorer,
          },
          {
            id: "terminal",
            label: t("terminal.title"),
            keywords: "terminal shell 终端",
            icon: <IconTerminal size={15} />,
            run: openTerminal,
          },
        ]
      : []),
    ...(live && s.supportsPower && !s.viewOnly
      ? [
          {
            id: "power",
            label: t("power.menu"),
            keywords: "power lock sleep restart shutdown 锁屏 睡眠 重启 关机",
            icon: <IconPower size={15} />,
            run: power,
          },
        ]
      : []),
    {
      id: "close",
      label: t("session.close"),
      keywords: "disconnect close 断开 关闭",
      icon: <IconClose size={15} />,
      danger: true,
      run: () => closeTab(s.id),
    },
  ];

  const supportsTextFocus = s.hostPlatform === "windows" || s.hostPlatform === "mac" || s.hostPlatform === "android";
  const dialogOpen = explorerOpen || terminalOpen.open || powerOpen || unlockSid !== null || paletteOpen;
  const inputCovered = dialogOpen || menu !== null;
  useEffect(() => {
    const closeAutomatic = () => setKeyboard(current => current?.automatic ? null : current);
    // 桌面端的旧默认 "system" 现在表示“电脑输入法直输”（隐藏输入框接收本机输入法上屏文字）。
    const autoMode: KeyboardMode | "off" =
      autoKeyboard === "system" ? (IOS ? "compose" : "ime") : autoKeyboard;
    if (!allowInput || !supportsTextFocus || autoMode === "off" || (!IOS && autoMode === "direct")) {
      closeAutomatic();
      return;
    }
    const sid = s.sid;
    return s.addEventListener(event => {
      if (event.type !== "textInputFocus" || s.sid !== sid) return;
      if (!event.active) {
        closeAutomatic();
        return;
      }
      const app = store.get();
      if (s.state !== "live" || s.viewOnly || s.pointerLocked || inputCovered || railOpen ||
          app.settingsTab || app.confirm || app.qrModal || document.hidden || !document.hasFocus()) return;
      setKeyboard(current => current ?? { mode: autoMode, automatic: true });
      // 远端又聚焦到输入框时，把焦点还给隐藏的输入法输入框（用户可能刚点过画面）。
      setImeFocusTick(t => t + 1);
    });
  }, [s, s.sid, allowInput, supportsTextFocus, autoKeyboard, inputCovered, railOpen]);

  useEffect(() => {
    if (api.kind !== "desktop" || !api.onNativeFileDrop) return;
    let active = true;
    let unlisten: (() => void) | undefined;
    void api.onNativeFileDrop((event) => {
      if (s.sid === null || !live || s.viewOnly) {
        setNativeDropPaths([]);
        setDropping(false);
        return;
      }
      if (event.type === "leave") {
        setNativeDropPaths([]);
        setDropping(false);
        return;
      }
      const stage = document.elementFromPoint(event.x, event.y)?.closest(".stage");
      if (!stage) {
        setNativeDropPaths([]);
        setDropping(false);
        return;
      }
      setDropping(true);
      if (event.type === "enter") setNativeDropPaths(event.paths);
      if (event.type === "drop") {
        const paths = event.paths.length > 0 ? event.paths : nativeDropPaths;
        setNativeDropPaths([]);
        setDropping(false);
        void api.offerDropPaths?.(s.sid, paths)
          .then(() => setToast(t("session.filesTransferred")))
          .catch((error) => {
            console.warn("couldn't transfer the dropped files", error);
            setToast(t("session.filesTransferFailed"));
          });
      }
    }).then((stop) => {
      if (active) unlisten = stop;
      else stop();
    });
    return () => {
      active = false;
      unlisten?.();
    };
  }, [s, live, nativeDropPaths]);

  useEffect(() => {
    if (!toast) return;
    const t = window.setTimeout(() => setToast(null), 2400);
    return () => clearTimeout(t);
  }, [toast]);

  // 第一次锁定鼠标时（自动模式里被控端隐藏光标、进入游戏模式）提示怎么放开：
  // 全屏时 Esc 发给了对方，指针也碰不到顶端叫出工具栏
  const pointerLocked = s.pointerLocked;
  const lockHinted = useRef(false);
  useEffect(() => {
    if (!pointerLocked || lockHinted.current) return;
    lockHinted.current = true;
    setToast(t("session.mouseLocked"));
  }, [pointerLocked]);

  const fullscreen = async () => {
    setMenu(null);
    await toggleFullscreen();
    s.focus();
  };

  const typeClipboard = async () => {
    try {
      const text = await api.localClipboardText();
      if (!text) return setToast(t("session.noClipboard"));
      s.sendText(text);
      setToast(t("session.typed", { n: text.length }));
    } catch (e) {
      setToast(errorText(e));
    }
    s.focus();
  };

  const st = s.stats;
  const MouseIcon = MOUSE_ICONS[s.mouseMode];

  const runPower = async (action: PowerAction) => {
    setMenu(null);
    setConfirmPower(null);
    setPowerOpen(false);
    if (powerBusy) return;
    setPowerBusy(true);
    const label = t(`power.${action}` as const);
    try {
      await s.sendPower(action);
      setToast(t("power.sent", { name: title, action: label }));
    } catch (e) {
      setToast(t("power.failed", { action: label, reason: errorText(e) }));
    } finally {
      setPowerBusy(false);
    }
  };

  const triggerPower = (action: PowerAction) => {
    setMenu(null);
    if (action === "lock") {
      void runPower(action);
    } else {
      setConfirmPower(action);
    }
  };
  // 同时看着好几个显示器（多屏）
  const showingAll = s.allDisplays && s.shown.length > 1;
  const rtt = st.rttMs != null ? Math.round(st.rttMs) : null;
  const rttClass = rtt == null ? "" : rtt < 60 ? "good" : rtt < 150 ? "ok" : "bad";
  const pathLabel = st.pathKind === "lan" ? t("session.pathLan")
    : st.pathKind === "tailscale" ? t("session.pathTailscale")
      : st.pathKind === "p2p" || st.direct ? t("session.pathP2p") : t("session.relayed");


  // The same session actions render in a desktop popover or an iOS sheet.
  function renderPanel() {
    switch (menu) {
      case "sessions":
        return <SessionSwitcher current={s} onClose={closeMenu} />;
      case "hud":
        if (!live) return null;
        return (
          <Dropdown onClose={closeMenu} className="audio-menu">
            {IOS && <div className="dd-foot">
              <strong>{title} · {fmtCode(s.code)}</strong>
              {s.safety && <><p>{t("session.safety", { code: s.safety })}</p>
                <span className="muted small">{t("session.safetyHint")}</span></>}
            </div>}
            <div className="dd-foot" style={{ fontFamily: "monospace", fontSize: 12, lineHeight: 1.6 }}>
              <div style={{ fontWeight: 600, marginBottom: 4 }}>{t("hud.title")}</div>
              <div>
                {t("hud.link")}:{" "}
                {pathLabel} · {rtt != null ? `${rtt} ms` : "— ms"}
                {st.nic ? ` · ${st.nic}` : ""}
                {st.hostNic ? ` → ${st.hostNic}` : ""}
              </div>
              {!st.direct && !s.directAddr && (
                <div style={{ marginTop: 6, marginBottom: 4, display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
                  <button
                    type="button"
                    className="btn primary small"
                    style={{ fontFamily: "inherit", padding: "4px 10px", fontSize: 12, borderRadius: 999 }}
                    disabled={
                      s.directRetryBusy ||
                      s.directDiag?.stage === "probing" ||
                      s.directDiag?.stage === "disco" ||
                      s.directDiag?.stage === "birthday"
                    }
                    onClick={() => s.retryDirect(false)}
                  >
                    {s.directRetryBusy ||
                    s.directDiag?.stage === "probing" ||
                    s.directDiag?.stage === "disco" ||
                    s.directDiag?.stage === "birthday"
                      ? t("hud.retryingDirect")
                      : t("hud.retryDirect")}
                  </button>
                  {s.directDiag && (
                    <span className="muted small">
                      #{s.directDiag.round} {s.directDiag.stage}
                      {s.directDiag.oursV6 > 0 || s.directDiag.theirsV6 > 0 ? ` · v6 ${s.directDiag.oursV6}/${s.directDiag.theirsV6}` : ""}
                    </span>
                  )}
                </div>
              )}
              <div>
                {t("hud.bitrate")}: {fmtKbps(st.kbps)} / {fmtKbps(st.targetKbps ?? s.settings.bitrateKbps)}
                {st.encoderKbps != null ? ` (enc ${fmtKbps(st.encoderKbps)})` : ""}
              </div>
              <div>
                {t("hud.fps")}: {st.fps.toFixed(1)} / {st.targetFps ?? s.settings.fps}
                {st.hostFps != null ? ` (host ${st.hostFps.toFixed(1)})` : ""}
              </div>
              <div>
                {t("hud.drops")}: cap {st.dropCapture} · net {st.dropNet}
              </div>
              {st.stages && (
                <>
                  <div className="dd-sep" />
                  <div>
                    cap: {st.stages.captureMs.p50.toFixed(1)} / {st.stages.captureMs.p95.toFixed(1)} ms
                  </div>
                  <div>
                    enc: {st.stages.encodeMs.p50.toFixed(1)} / {st.stages.encodeMs.p95.toFixed(1)} ms
                  </div>
                  <div>
                    snd: {st.stages.sendMs.p50.toFixed(1)} / {st.stages.sendMs.p95.toFixed(1)} ms
                  </div>
                  {st.stages.netMs && (
                    <div>
                      net: {st.stages.netMs.p50.toFixed(1)} / {st.stages.netMs.p95.toFixed(1)} ms
                    </div>
                  )}
                  <div>dec: {st.decodeMs.toFixed(1)} ms</div>
                </>
              )}
              {st.tunProxy && (
                <>
                  <div className="dd-sep" />
                  <div style={{ color: "var(--warn, #e5a00d)", fontWeight: 600 }}>
                    {t("hud.tunWarn", {
                      tun: st.tunProxy.tunNic,
                      nic: st.tunProxy.bypassNic ?? "—",
                    })}
                  </div>
                  <div className="muted small">
                    {st.tunProxy.directRules.join(" · ")}
                  </div>
                </>
              )}
            </div>
          </Dropdown>
        );
      case "display":
        return (
          <Dropdown onClose={closeMenu} className="display-menu">
            {s.displays.map((d) => {
              const popped = s.isPopped(d.index);
              const canPop = !IOS && s.canPopOut(d.index);
              return (
                <div key={d.index} className="dd-row">
                  <button
                    className={`dd-item ${(showingAll ? s.shown.includes(d.index) : d.index === s.currentDisplay) ? "active" : ""}`}
                    onClick={() => {
                      // 点一个显示器：只看它；它在单独的窗口里时切到那个窗口
                      if (popped) {
                        setMenu(null);
                        s.focusPopout(d.index);
                        return;
                      }
                      s.selectDisplay(d.index);
                      closeMenu();
                    }}
                  >
                    <span>
                      {t("session.display", { n: d.index + 1 })}
                      {d.primary ? t("session.primary") : ""}
                      {popped && <span className="muted small block">{t("session.inWindow")}</span>}
                    </span>
                    <span className="muted small">
                      {d.width}×{d.height}
                    </span>
                  </button>
                  {(popped || canPop) && (
                    // 放到单独的窗口里 / 放回来（要在点击里开窗口：浏览器只在用户操作里让开）
                    <button
                      className="dd-icon"
                      title={popped ? t("session.popIn") : t("session.popOut")}
                      onClick={() => {
                        if (popped) {
                          s.dockDisplay(d.index);
                          closeMenu();
                        } else {
                          setMenu(null);
                          if (!s.popOut(d.index)) setToast(t("session.popOutFailed"));
                        }
                      }}
                    >
                      {popped ? <IconPopIn size={16} /> : <IconPopOut size={16} />}
                    </button>
                  )}
                </div>
              );
            })}
            {s.canShowAll && (
              <>
                <div className="dd-sep" />
                <label className="dd-item toggle">
                  <span>
                    {t("session.showAll")}
                    <span className="muted small block">{t("session.showAllHint")}</span>
                    {s.displays.length > s.maxStreams && (
                      <span className="muted small block">{t("session.showAllLimit", { n: s.maxStreams })}</span>
                    )}
                  </span>
                  <input
                    type="checkbox"
                    className="switch"
                    checked={s.allDisplays}
                    onChange={(e) => {
                      s.setAllDisplays(e.target.checked);
                      s.focus();
                    }}
                  />
                </label>
                {!IOS && <div className="dd-foot muted small">{t("session.popOutHint")}</div>}
              </>
            )}
            {s.extendState != null && <ExtendDisplaySection s={s} />}
          </Dropdown>
        );
      case "quality":
        return <QualityPanel s={s} onClose={closeMenu} />;
      case "scale":
        return <ScaleMenu s={s} onClose={closeMenu} />;
      case "keys":
        if (!allowInput) return null;
        return (
          <Dropdown onClose={closeMenu}>
            {supportsTextFocus && <div className="vi-auto">
              <span>{t("virtual.autoKeyboard")}</span>
              <div role="group" aria-label={t("virtual.autoKeyboard")}>
                {(["off", "system", "virtual"] as const).map(mode =>
                  <button type="button" key={mode} aria-pressed={autoKeyboard === mode}
                    onClick={() => store.setAutoKeyboard(mode)}>
                    {t(mode === "off" ? "virtual.autoOff" : mode === "system" ? "virtual.ime" : "virtual.keyboard")}
                  </button>)}
              </div>
            </div>}
            {s.hostActions.length > 0
              ? // 手机：系统操作（返回、主页……），对方列出了哪些就显示哪些
                s.hostActions.map((a) => (
                  <button
                    key={a}
                    className="dd-item"
                    disabled={!live || s.viewOnly}
                    onClick={() => {
                      s.sendSystem(a);
                      closeMenu();
                      s.focus();
                    }}
                  >
                    {t(`action.${a}` as const)}
                  </button>
                ))
              : combosFor(s.hostPlatform, s.hostOs).map((c) => (
                  <button
                    key={c.label}
                    className="dd-item"
                    onClick={() => {
                      s.sendCombo(c.keys);
                      closeMenu();
                      s.focus();
                    }}
                  >
                    {t(c.label)}
                  </button>
                ))}
            {s.hostPlatform === "mac" && (
              <>
                <div className="dd-sep" />
                <label className="dd-item toggle">
                  <span>{t("session.swapCtrlCommand")}</span>
                  <input
                    type="checkbox"
                    className="switch"
                    checked={s.swapCtrlCommand}
                    onChange={(e) => {
                      s.setSwapCtrlCommand(e.target.checked);
                      closeMenu();
                      s.focus();
                    }}
                  />
                </label>
              </>
            )}
          </Dropdown>
        );
      case "clipboard":
        if (s.viewOnly) return null;
        return (
          <Dropdown onClose={closeMenu}>
            {IOS && <label className="dd-item">{t("session.offerFiles")}
              <input hidden type="file" multiple onChange={(e) => {
                const files = LocalFiles.fromFiles(e.currentTarget.files);
                if (files && s.offerFiles(files)) setToast(t("session.filesOffered"));
                e.currentTarget.value = "";
                closeMenu();
              }} />
            </label>}
            <label className="dd-item toggle">
              <span>
                {t("session.clipSync")}
                <span className="muted small block">
                  {t(api.kind === "web" ? "session.clipSyncHintWeb" : "session.clipSyncHint")}
                </span>
                <span className="muted small block">
                  {t(api.kind === "web" ? "session.clipFilesHintWeb" : "session.clipFilesHint")}
                </span>
              </span>
              <input
                type="checkbox"
                className="switch"
                checked={s.clipboardSync}
                onChange={(e) => s.setClipboardSync(e.target.checked)}
              />
            </label>
            <button
              className="dd-item"
              onClick={() => {
                closeMenu();
                void typeClipboard();
              }}
            >
              <span>
                {t("session.clipType")}
                <span className="muted small block">{t("session.clipTypeHint")}</span>
              </span>
            </button>
            {api.scandrop && (
              <>
                <div className="dd-sep" />
                <button
                  className="dd-item"
                  onClick={() => {
                    closeMenu();
                    void api.scandrop?.openWindow().catch((e) => setToast(errorText(e)));
                  }}
                >
                  <span>
                    {t("session.openScanDrop")}
                    <span className="muted small block">{t("session.openScanDropHint")}</span>
                  </span>
                </button>
                {IOS && (
                  <button
                    className="dd-item"
                    onClick={() => {
                      closeMenu();
                      void scanAndApplyIosQr();
                    }}
                  >
                    <span>
                      {t("qr.scanJoinRoom")}
                    </span>
                  </button>
                )}
              </>
            )}
          </Dropdown>
        );
      case "audio":
        return (
          <Dropdown onClose={closeMenu} className="audio-menu">
            <label className="dd-item toggle">
              <span>
                {t("session.playSound")}
                <span className="muted small block">{audioHint(s)}</span>
              </span>
              <input
                type="checkbox"
                className="switch"
                checked={s.audioEnabled}
                onChange={(e) => s.setAudioEnabled(e.target.checked)}
              />
            </label>
            <label className={`dd-item toggle ${s.audioEnabled ? "" : "disabled"}`}>
              <span>
                {t("session.muteHostAudio")}
                <span className="muted small block">{t("session.muteHostAudioHint")}</span>
              </span>
              <input
                type="checkbox"
                className="switch"
                checked={s.muteHostAudio}
                disabled={!s.audioEnabled}
                onChange={(e) => s.setMuteHostAudio(e.target.checked)}
              />
            </label>
            <label className={`dd-item toggle ${s.audioEnabled ? "" : "disabled"}`}>
              <span>
                {t("session.avSync")}
                <span className="muted small block">{t("session.avSyncHint")}</span>
                <span className="muted small block">{syncHint(s)}</span>
              </span>
              <input
                type="checkbox"
                className="switch"
                checked={s.avSync}
                disabled={!s.audioEnabled}
                onChange={(e) => s.setAvSync(e.target.checked)}
              />
            </label>
            {s.micState !== null && s.micState !== "unsupported" && (
              <>
                <div className="dd-sep" />
                <label className="dd-item toggle">
                  <span>
                    {t("mic.send")}
                    <span className="muted small block">{micHint(s)}</span>
                  </span>
                  <input
                    type="checkbox"
                    className="switch"
                    checked={s.micEnabled}
                    onChange={(e) => s.setMicEnabled(e.target.checked)}
                  />
                </label>
              </>
            )}
          </Dropdown>
        );
      case "privacy":
        if (s.privacyState === null) return null;
        return (
          <Dropdown onClose={closeMenu} className="audio-menu">
            <label className={`dd-item toggle ${privacyUsable(s) ? "" : "disabled"}`}>
              <span>
                {t("privacy.toggle")}
                <span className="muted small block">{privacyHint(s)}</span>
              </span>
              <input
                type="checkbox"
                className="switch"
                checked={privacyActive(s)}
                disabled={!privacyUsable(s)}
                onChange={(e) => s.setPrivacy(e.target.checked)}
              />
            </label>
            {privacyUsable(s) && (
              <>
                <div className="dd-sep" />
                <div className="dd-foot muted small">{t("privacy.note")}</div>
              </>
            )}
          </Dropdown>
        );
      case "mouse":
        return <MouseMenu s={s} onClose={closeMenu} />;
      default:
        return null;
    }
  }

  return (
    <div className={`session-view ${IOS ? "phone-session" : immersive ? "immersive" : ""}`}>
      {!IOS && immersive && <div className="hot-edge" />}
      {!IOS && <header ref={toolbarRef} className={`toolbar ${revealed ? "revealed" : ""}`}>
        {/* 像浏览器的地址栏：连的是哪台、现在怎么样 */}
        <div className="addr">
          {immersive && multi ? (
            // 全屏时看不到标签栏：在这里切换到其它连接
            <div className="menu-anchor addr-switch">
              <button
                className={`addr-title switcher ${menu === "sessions" ? "on" : ""}`}
                title={t("session.switchSession")}
                onClick={() => toggleMenu("sessions")}
              >
                <span className={`dot ${s.state}`} />
                <span className="host">{title}</span>
                <IconChevron size={14} />
              </button>
              {menu === "sessions" && renderPanel()}
            </div>
          ) : (
            <div className="addr-title">
              <span className={`dot ${s.state}`} />
              <span className="host">{title}</span>
            </div>
          )}
          <span
            className="addr-code"
            title={s.safety ? `${t("session.safety", { code: s.safety })} · ${t("session.safetyHint")}` : undefined}
          >
            {fmtCode(s.code)}
          </span>

          <div className="menu-anchor link-metrics">
            <button
              type="button"
              className="addr-stats"
              disabled={!live}
              aria-expanded={menu === "hud"}
              title={live ? t("hud.toggle") : undefined}
              onClick={() => toggleMenu("hud")}
            >
              {live ? (
                <>
                  {st.width > 0 && <span className="link-path" data-direct={st.direct} title={t("session.pathTitle")}>
                    {pathLabel}
                  </span>}
                  <span className={`rtt ${rttClass}`}>{rtt != null ? `${rtt} ms` : "— ms"}</span>
                  <span className="stat-fps">{Math.round(st.fps)} fps</span>
                  <span className="stat-rate">{fmtKbps(st.kbps)}</span>
                  {s.syncActive && s.syncStats.videoDelayMs >= 5 && (
                    <span className="muted" title={t("session.syncTitle")}>
                      {t("session.sync", { ms: Math.round(s.syncStats.videoDelayMs) })}
                    </span>
                  )}
                  {st.width > 0 && (
                    <span className="muted stat-res">
                      {st.width}×{st.height}
                    </span>
                  )}
                </>
              ) : (
                <span className="muted">{sessionStateText(s)}</span>
              )}
            </button>
            {menu === "hud" && renderPanel()}
          </div>
          {s.encoder && live && (
            <span className={`tag ${s.encoder.hardware ? "hw" : ""}`} title={s.encoder.name}>
              <IconCpu size={13} />
              <span className="tag-text">
                {CODEC_LABEL[s.encoder.codec]} · {s.encoder.hardware ? t("session.hwEncoding") : t("session.swEncoding")}
              </span>
            </span>
          )}
          {s.viewOnly && (
            <span className="tag" style={{ background: "rgba(245, 158, 11, 0.16)", color: "#f59e0b", borderColor: "rgba(245, 158, 11, 0.35)" }}>
              <IconEye size={13} />
              <span className="tag-text">{t("viewOnly.badge")}</span>
            </span>
          )}
        </div>

        {allowInput && <div className="vi-launch">
          <button type="button" title={t("virtual.keyboard")} aria-label={t("virtual.keyboard")}
            aria-pressed={keyboardOpen} className={"tb-btn" + (keyboardOpen ? " on" : "")}
            onClick={() => toggleKeyboard()}>
            <IconKeyboard size={18} /><span>{t("virtual.keyboard")}</span>
          </button>
          <div className="vi-modes" role="group" aria-label={t("virtual.mode")}>
            {(["trackpad", "touch", "mouse"] as const).map(mode => {
              const label = t(`virtual.${mode}`);
              const selected = pointerMode === mode;
              const title = mode === "mouse" && selected ? t("virtual.exitMouse") : label;
              return <button type="button" key={mode} title={title} aria-label={label}
                aria-pressed={selected} className={"tb-btn" + (selected ? " on" : "")}
                onClick={() => chooseMode(mode)}>
                {label}
              </button>;
            })}
          </div>
        </div>}
        <button className="tb-btn icon tb-rail-toggle" type="button" title={t("session.moreControls")}
          aria-label={t("session.moreControls")} aria-expanded={railOpen}
          onClick={() => { setRailOpen(!railOpen); setMenu(null); }}><IconMore size={18} /></button>
        <div className={`tb-right${railOpen ? " rail-open" : ""}`} onKeyDown={event => {
          if (event.key === "Escape" && railOpen && menu === null) setRailOpen(false);
        }}>
          {(s.displays.length > 1 || s.extendState != null) && (
            <div className="menu-anchor">
              <button
                className={`tb-btn ${s.extendState === "on" || s.extendState === "starting" ? "on" : ""}`}
                onClick={() => toggleMenu("display")}
                title={t("session.switchDisplay")}
              >
                <IconMonitor size={17} />
                <span>
                  {showingAll ? t("session.allDisplays") : t("session.display", { n: s.currentDisplay + 1 })}
                </span>
                {s.extendState === "failed" && <span className="tb-dot warn" />}
                <IconChevron size={14} />
              </button>
              {menu === "display" && renderPanel()}
            </div>
          )}

          <div className="menu-anchor">
            <button className={`tb-btn ${menu === "quality" ? "on" : ""}`} title={t("session.quality")}
              aria-label={t("session.quality")} onClick={() => toggleMenu("quality")}>
              <IconSliders size={17} />
              <span>{t("session.quality")}</span>
            </button>
            {menu === "quality" && renderPanel()}
          </div>

          <div className="menu-anchor">
            <button
              className={`tb-btn icon ${menu === "scale" || s.scaleMode === "native" ? "on" : ""}`}
              title={t("scale.title")}
              onClick={() => toggleMenu("scale")}
            >
              <IconFit size={17} />
            </button>
            {menu === "scale" && renderPanel()}
          </div>
          <span className="tb-sep" />
          <div className="menu-anchor">
            <button className={`tb-btn icon ${menu === "keys" ? "on" : ""}`} title={t("session.shortcuts")} disabled={!allowInput} onClick={() => toggleMenu("keys")}>
              <IconBolt size={17} />
            </button>
            {menu === "keys" && renderPanel()}
          </div>

          <div className="menu-anchor">
            <button
              className={`tb-btn icon ${menu === "clipboard" ? "on" : ""}`}
              title={t("session.clipboard")}
              disabled={!live || s.viewOnly}
              onClick={() => toggleMenu("clipboard")}
            >
              <IconClipboard size={17} />
              {s.clipboardSync && <span className="tb-dot" />}
            </button>
            {menu === "clipboard" && renderPanel()}
          </div>
          <div className="menu-anchor">
            <button
              className={`tb-btn icon ${menu === "audio" ? "on" : ""}`}
              title={s.audioEnabled ? t("session.sound") : t("session.soundMuted")}
              onClick={() => toggleMenu("audio")}
            >
              {s.audioEnabled ? <IconVolume size={17} /> : <IconVolumeOff size={17} />}
              {(s.audioEnabled && s.audioError !== null) || (s.micState !== null && s.micState !== "unsupported" && micProblem(s)) ? (
                <span className="tb-dot warn" />
              ) : (
                ((s.audioEnabled && (s.avSync || s.muteHostAudio)) || s.micLive) && <span className="tb-dot" />
              )}
            </button>
            {menu === "audio" && renderPanel()}
          </div>
          {s.privacyState !== null && (
            // 防窥模式：对方说了它的状态才显示（Windows、macOS 被控端）；开不了的也显示，在菜单里说明为什么
            <div className="menu-anchor">
              <button
                className={`tb-btn icon ${menu === "privacy" || privacyActive(s) ? "on" : ""}`}
                title={s.privacyState === "on" ? t("session.privacyOn") : t("session.privacy")}
                onClick={() => toggleMenu("privacy")}
              >
                {privacyActive(s) ? <IconShield size={17} /> : <IconShieldOff size={17} />}
                {s.privacyState === "failed" ? (
                  <span className="tb-dot warn" />
                ) : (
                  s.privacyState === "on" && <span className="tb-dot" />
                )}
              </button>
              {menu === "privacy" && renderPanel()}
            </div>
          )}
          {s.hostPlatform !== "android" && s.hostPlatform !== "ios" && (
            // 鼠标：自动 / 桌面 / 游戏（见 input.ts），还有画面里有光标时显不显示本机光标。手机是点触屏的，没有这些
            <div className="menu-anchor">
              <button
                className={`tb-btn icon ${menu === "mouse" || s.mouseMode === "game" ? "on" : ""}`}
                title={t("session.mouse", { mode: t(`mouse.${s.mouseMode}`) })}
                onClick={() => toggleMenu("mouse")}
              >
                <MouseIcon size={17} />
              </button>
              {menu === "mouse" && renderPanel()}
            </div>
          )}
          {live && !s.viewOnly && isDesktopHost && (
            <>
              <button
                className="tb-btn icon"
                title={t("explorer.title")}
                onClick={openExplorer}
              >
                <IconFolder size={17} />
              </button>
              <button
                className="tb-btn icon"
                title={t("terminal.title")}
                onClick={openTerminal}
              >
                <IconTerminal size={17} />
              </button>
            </>
          )}
          <button
            className={`tb-btn icon ${s.viewOnly ? "on" : ""}`}
            title={s.viewOnly ? t("viewOnly.on") : t("viewOnly.toggle")}
            onClick={toggleViewOnly}
          >
            <IconEye size={17} />
            {s.viewOnly && <span className="tb-dot" />}
          </button>
          {s.canConfigureUnlock && (
            <button className="tb-btn icon" title={t("unlock.title")} aria-label={t("unlock.title")}
              onClick={unlock}><IconKey size={17} /></button>
          )}
          {live && s.supportsPower && !s.viewOnly && (
            <button className="tb-btn icon" title={t("power.menu")} aria-label={t("power.menu")} disabled={powerBusy}
              onClick={power}><IconPower size={17} /></button>
          )}
          <span className="tb-sep" />
          <button
            className={`tb-btn icon ${immersive ? "on" : ""}`}
            title={immersive ? t("session.exitFullscreen") : t("session.fullscreen")}
            onClick={fullscreen}
          >
            {immersive ? <IconShrink size={17} /> : <IconExpand size={17} />}
          </button>
          <span className="tb-sep" />
          <button className="tb-btn icon danger" title={t("session.disconnect")} aria-label={t("session.disconnect")} onClick={() => closeTab(s.id)}>
            <IconClose size={17} />
          </button>
        </div>
      </header>}

      <div
        className={`stage ${dropping ? "dropping" : ""}`}
        // 网页拖放由 DOM 接收，桌面原生路径由 Tauri 事件转交远端安全文件流。
        onDragOver={(e) => {
          if (api.kind !== "web" || !live || s.viewOnly || !e.dataTransfer.types.includes("Files")) return;
          e.preventDefault();
          e.dataTransfer.dropEffect = "copy";
          if (!dropping) setDropping(true);
        }}
        onDragLeave={(e) => {
          if (e.currentTarget === e.target) setDropping(false);
        }}
        onDrop={(e) => {
          if (api.kind !== "web" || !live || s.viewOnly) return;
          e.preventDefault();
          setDropping(false);
          const files = LocalFiles.fromDataTransfer(e.dataTransfer);
          if (files) {
            api.offerDropFiles(s.sid!, files)
              .then(() => setToast(t("session.filesTransferred")))
              .catch((error) => {
                console.warn("couldn't transfer the dropped files", error);
                setToast(t("session.filesTransferFailed"));
              });
          }
        }}
      >
        <CanvasHost s={s} interactive={IOS ? allowInput : live && !s.viewOnly} phone={IOS} />
        {dropping && <div className="drop-hint">{t("session.dropFiles")}</div>}

        {s.state !== "live" && (
          <div className="stage-overlay">
            {(() => {
              const thumb = getDeviceThumbnail(s.code);
              return thumb ? <img className="stage-overlay-backdrop" src={thumb} alt="" aria-hidden="true" /> : null;
            })()}
            {s.state === "closed" ? (
              <div className="overlay-card">
                <IconWarn size={28} />
                <div className="overlay-title">{s.retries > 0 ? t("session.reconnectFailed") : t("session.lost")}</div>
                <div className="muted">{s.closedReason ? problemText(s.closedReason) : t("session.ended")}</div>
                {needsPairing && (
                  <input
                    className="pairing-input"
                    value={pairing}
                    inputMode="numeric"
                    autoComplete="off"
                    placeholder="000 000"
                    aria-label={t("connect.pairing")}
                    autoFocus
                    onChange={(e) => setPairing(e.target.value.replace(/\D/g, "").slice(0, 6))}
                    onKeyDown={(e) => {
                      if (e.key === "Enter" && pairing.length === 6) s.pairWith(pairing);
                    }}
                  />
                )}
                <div className="overlay-actions">
                  {needsPairing ? (
                    <button className="primary-btn small" disabled={pairing.length !== 6} onClick={() => s.pairWith(pairing)}>
                      <IconRefresh size={16} />
                      {t("session.pairAndReconnect")}
                    </button>
                  ) : (
                    <button className="primary-btn small" onClick={() => s.reconnect()}>
                      <IconRefresh size={16} />
                      {t("session.reconnect")}
                    </button>
                  )}
                  <button className="ghost-btn" onClick={() => closeTab(s.id)}>
                    {t("session.close")}
                  </button>
                </div>
              </div>
            ) : s.state === "waiting" ? (
              <div className="overlay-card">
                <span className="spinner large" />
                <div className="overlay-title">{t("session.waiting")}</div>
                <div className="muted small">{t("session.waitingHint")}</div>
                <div className="overlay-actions">
                  <button className="ghost-btn" onClick={() => closeTab(s.id)}>
                    {t("session.close")}
                  </button>
                </div>
              </div>
            ) : (
              <div className="overlay-card">
                <span className="spinner large" />
                <div className="overlay-title">
                  {s.state === "reconnecting" ? t("session.reconnecting") : t("session.connecting")}
                </div>
                {s.closedReason && <div className="muted small">{problemText(s.closedReason)}</div>}
                {s.retries > 0 && <div className="muted small">{t("session.attempt", { n: s.retries })}</div>}
                {IOS && <button className="ghost-btn" onClick={() => closeTab(s.id)}>{t("confirm.cancel")}</button>}
              </div>
            )}
          </div>
        )}

        {s.notice && (
          <div className="notice" onClick={() => s.dismissNotice()}>
            <IconWarn size={16} />
            <span>{noticeText(s.notice)}</span>
          </div>
        )}
        {live && s.gamePaused && <div className="lock-hint">{t("session.clickToLock")}</div>}
        {s.remoteFiles && (
          <div className="files-bar">
            <span className="files-bar-text">
              {s.download
                ? t("session.downloading", {
                    pct: s.download.total > 0 ? Math.floor((s.download.done * 100) / s.download.total) : 0,
                  })
                : t("session.remoteFiles", {
                    n: s.remoteFiles.items.length,
                    names: s.remoteFiles.items
                      .slice(0, 3)
                      .map((i) => i.path[0])
                      .join("、")
                      .concat(s.remoteFiles.items.length > 3 ? "…" : ""),
                  })}
            </span>
            <button className="primary-btn small" disabled={s.download !== null} onClick={() => void s.downloadRemoteFiles()}>
              {t("session.download")}
            </button>
            <button className="ghost-btn small" disabled={s.download !== null} onClick={() => s.dismissRemoteFiles()}>
              ✕
            </button>
          </div>
        )}
        {toast && <div className="toast">{toast}</div>}
        {explorerOpen && live && !s.viewOnly && (
          <RemoteExplorerModal
            target={targetFromSession(s)}
            onClose={() => {
              setExplorerOpen(false);
              s.focus();
            }}
            onOpenTerminal={(cwd) => {
              setExplorerOpen(false);
              setTerminalOpen({ open: true, cwd });
            }}
          />
        )}
        {terminalOpen.open && live && !s.viewOnly && (
          <RemoteTerminalModal
            target={targetFromSession(s)}
            initialCwd={terminalOpen.cwd}
            onClose={() => {
              setTerminalOpen({ open: false });
              s.focus();
            }}
          />
        )}
        {unlockSid !== null && unlockSid === s.sid && s.canConfigureUnlock && (
          <DeviceUnlockDialog key={unlockSid} device={title} windows={s.hostPlatform === "windows"} load={() => api.unlockVault!.configured(unlockSid)}
            unlockNow={s.hostLocked ? () => s.requestUnlock(unlockSid) : undefined} unlockBusy={s.unlockBusy}
            save={(password, options) => s.configureUnlock(password, options, unlockSid)} close={() => { setUnlockSid(null); s.focus(); }} />
        )}
        {powerOpen && live && s.supportsPower && !s.viewOnly && (
          <DevicePowerDialog device={title} action={confirmPower} choose={triggerPower} send={action => void runPower(action)}
            close={() => { setPowerOpen(false); setConfirmPower(null); s.focus(); }} />
        )}
        {!IOS && (
          <SessionCommandPalette
            open={paletteOpen}
            commands={paletteCommands}
            onClose={() => {
              setPaletteOpen(false);
              s.focus();
            }}
          />
        )}
        {allowInput && pointerMode !== "touch" && s.sid !== null && <VirtualPointer
          key={s.id + "-" + s.sid + "-" + pointerMode}
          session={s} sid={s.sid} mode={pointerMode}
          paused={keyboardOpen || inputCovered}
          collapsed={mouseCollapsed} onCollapse={setMouseCollapsed} />}
        {IOS && live && s.scaleMode !== "fit" && <PhoneViewportMap s={s}
          hidden={keyboardOpen || inputCovered || (pointerMode === "mouse" && !mouseCollapsed)} />}
        {IOS && live && <PhoneSessionControls
          s={s} title={title} path={pathLabel} menu={menu} setMenu={setMenu} closeMenu={closeMenu}
          hidden={keyboardOpen || dialogOpen} showToast={setToast}
          allowInput={allowInput} mode={pointerMode} chooseMode={chooseMode} keyboard={toggleKeyboard}
          toggleViewOnly={toggleViewOnly} openExplorer={openExplorer} openTerminal={openTerminal}
          unlock={unlock} power={power} powerBusy={powerBusy}>
          {renderPanel()}
        </PhoneSessionControls>}
      </div>
      {IOS && allowInput && !keyboardOpen && <PhoneNavigation s={s} covered={inputCovered} />}
      {allowInput && keyboardOpen && s.sid !== null && (() => {
        const bare = keyboard.mode === "ime";
        return <VirtualKeyboard key={s.id + "-" + s.sid + (bare ? "-ime" : "")}
          session={s} sid={s.sid} startWithIme={keyboard.mode !== "virtual"}
          direct={keyboard.mode === "direct" || bare} bare={bare} focusTick={imeFocusTick}
          onClose={() => toggleKeyboard()}
          combos={isDesktopHost ? combosFor(s.hostPlatform, s.hostOs) : []} />;
      })()}
    </div>
  );
}

/** 鼠标菜单：三种模式（点了马上生效，游戏模式马上锁定指针），画面里有光标时显不显示本机光标，怎么放开鼠标 */
function MouseMenu({ s, onClose }: { s: RemoteSession; onClose: () => void }) {
  const localCursor = useStore((st) => st.localCursor);
  const game = s.mouseMode === "game";
  return (
    <Dropdown onClose={onClose} className="mouse-menu">
      <div className="dd-title pop-title">{t("mouse.title")}</div>
      {MOUSE_MODES.map((m) => {
        const Icon = MOUSE_ICONS[m];
        return (
          <button
            key={m}
            className={`dd-item mode ${s.mouseMode === m ? "active" : ""}`}
            onClick={() => {
              // 在点击里换：游戏模式要马上锁定指针，浏览器只在用户操作里让锁定
              s.setMouseMode(m);
              onClose();
            }}
          >
            <Icon size={18} />
            <span>
              {t(`mouse.${m}`)}
              <span className="muted small block">{t(`mouse.${m}.hint`)}</span>
            </span>
          </button>
        );
      })}
      <div className="dd-sep" />
      <label className={`dd-item toggle ${game ? "disabled" : ""}`}>
        <span>
          {t("mouse.localCursor")}
          <span className="muted small block">{t(game ? "mouse.localCursor.game" : "mouse.localCursor.hint")}</span>
        </span>
        <input
          type="checkbox"
          className="switch"
          checked={localCursor}
          disabled={game}
          onChange={(e) => store.setLocalCursor(e.target.checked)}
        />
      </label>
      <div className="dd-sep" />
      <div className="dd-foot muted small">{t("mouse.footer")}</div>
    </Dropdown>
  );
}

/** 显示方式：适应窗口 / 原始大小 / 本地放大，以及原始大小时的滚屏方式（见 scroll-style.ts） */
function ScaleMenu({ s, onClose }: { s: RemoteSession; onClose: () => void }) {
  const scrollStyle = useStore((st) => st.scrollStyle);
  // 放大时只用滚动条（自动滚动、边缘滚动只用在 1:1）：滚屏方式先不能选，原因写在 title 里
  const zoomed = s.scaleMode === "native" && s.zoom !== 1;
  return (
    <Dropdown onClose={onClose} className="scale-menu">
      {s.hostPlatform === "android" && api.frame?.fitAndroidScreen && (
        <button type="button" aria-pressed={s.followAndroidAspect} className={`dd-item ${s.followAndroidAspect ? "active" : ""}`}
          onClick={() => { s.setFollowAndroidAspect(!s.followAndroidAspect); onClose(); }}>
          {t("scale.followAndroid")}
        </button>
      )}
      {(IOS ? ["fit", "fill", "native"] as const : SCALE_MODES).map((m) => (
        <button
          key={m}
          className={`dd-item ${s.scaleMode === m && (m === "fit" || s.zoom === 1) ? "active" : ""}`}
          aria-pressed={s.scaleMode === m && (m === "fit" || s.zoom === 1)}
          onClick={() => {
            s.setScaleMode(m);
            onClose();
          }}
        >
          {t(IOS && m === "fit" ? "scale.fitScreen" : `scale.${m}`)}
        </button>
      ))}
      <div className="dd-sep" />
      {ZOOM_LEVELS.map((zoom) => (
        <button
          key={zoom}
          className={`dd-item ${s.scaleMode === "native" && s.zoom === zoom ? "active" : ""}`}
          aria-pressed={s.scaleMode === "native" && s.zoom === zoom}
          onClick={() => {
            s.setScaleMode("native", zoom);
            onClose();
          }}
        >
          {t("scale.zoomPercent", { percent: zoom * 100 })}
        </button>
      ))}
      {!IOS && <>
        <div className="dd-sep" />
        <div className="dd-title pop-title">{t("scale.scrollStyle")}</div>
        {SCROLL_STYLES.map((m) => (
          <button
            key={m}
            className={`dd-item ${scrollStyle === m ? "active" : ""}`}
            disabled={zoomed}
            title={zoomed ? t("scale.zoomScrollbar") : undefined}
            onClick={() => {
              store.setScrollStyle(m);
              onClose();
            }}
          >
            {t(`scroll.${m}`)}
          </button>
        ))}
      </>}
    </Dropdown>
  );
}

function audioHint(s: RemoteSession): string {
  if (!s.audioEnabled) return t("audio.muted");
  if (s.audioError !== null) return t("notice.audioFailed", { detail: s.audioError });
  const st = s.audio.stats;
  return st ? t("audio.jitter", { ms: Math.round(st.targetMs) }) : t("audio.remote");
}

/** 麦克风打开了、但声音没发过去（本机采集不了，或者对方现在接不了） */
function micProblem(s: RemoteSession): boolean {
  return s.micError !== null || (s.micEnabled && s.micState !== "ready");
}

function micHint(s: RemoteSession): string {
  if (s.micError !== null) return t(`mic.local.${s.micError}` as const);
  const device = s.hostPlatform === "windows" ? "Steam Streaming Microphone" : "Airhand Microphone";
  switch (s.micState) {
    case "noDevice":
      return t("mic.noDevice");
    case "steamMissing":
      return t("mic.steamMissing");
    case "preparing":
      return s.hostPlatform === "windows" ? t("mic.preparingSteam") : t("mic.preparing");
    case "setupFailed":
      return t("mic.setupFailed", { detail: s.micDetail ?? "—" });
    case "busy":
      return t("mic.busy");
    case "failed":
      return t("mic.failed", { device, detail: s.micDetail ?? "—" });
    default: {
      const hint = t(s.micLive ? "mic.live" : "mic.ready", { device });
      return s.hostPlatform === "mac" ? `${hint} ${t("mic.macPermission")}` : hint;
    }
  }
}

/** 防窥模式开着或者正在打开 */
function privacyActive(s: RemoteSession): boolean {
  return s.privacyState === "on" || s.privacyState === "starting";
}

/** 对方能开防窥模式（Windows 装了虚拟显示器驱动、Mac 允许了辅助功能，设置也允许） */
function privacyUsable(s: RemoteSession): boolean {
  return s.privacyState !== "unavailable" && s.privacyState !== "notAllowed";
}

/** 防窥模式现在怎么样。对方是 Mac 时不换虚拟显示器，开不了的原因也不一样 */
function privacyHint(s: RemoteSession): string {
  const mac = s.hostPlatform === "mac";
  switch (s.privacyState) {
    case "unavailable":
      return t(mac ? "privacy.unavailableMac" : "privacy.unavailable");
    case "notAllowed":
      return t("privacy.notAllowed");
    case "starting":
      return t(mac ? "privacy.startingMac" : "privacy.starting");
    case "on":
      return t("privacy.on");
    case "failed":
      return t("privacy.failed", { detail: s.privacyDetail ?? "—" });
    default:
      return t(mac ? "privacy.offMac" : "privacy.off");
  }
}

function syncHint(s: RemoteSession): string {
  if (!s.audioEnabled) return t("sync.needSound");
  const { skewMs, videoDelayMs, extraMs } = s.syncStats;
  if (skewMs === null) return t("sync.waiting");
  const skew = Math.round(skewMs);
  if (!s.avSync) return skew >= 0 ? t("sync.audioLate", { ms: skew }) : t("sync.videoLate", { ms: -skew });
  const before = skew >= 0 ? t("sync.wasAudioLate", { ms: skew }) : t("sync.wasVideoLate", { ms: -skew });
  if (extraMs > 0) return t("sync.audioDelayed", { ms: Math.round(extraMs), before });
  return t("sync.videoDelayed", { ms: Math.round(videoDelayMs), before });
}

/** 全屏时切换到其它连接（标签栏藏起来了），仍然保持全屏 */
function SessionSwitcher({ current, onClose }: { current: RemoteSession; onClose: () => void }) {
  const sessions = useStore((st) => st.sessions);
  return (
    <Dropdown onClose={onClose} className="left session-menu">
      {sessions.map((x) => (
        <SwitcherItem
          key={x.id}
          s={x}
          active={x === current}
          onPick={() => {
            onClose();
            store.setView(x.id);
          }}
        />
      ))}
    </Dropdown>
  );
}

function SwitcherItem({ s, active, onPick }: { s: RemoteSession; active: boolean; onPick: () => void }) {
  useSession(s);
  const title = useSessionTitle(s);
  return (
    <button className={`dd-item ${active ? "active" : ""}`} onClick={onPick}>
      <span className="dd-main">
        <span className={`dot ${s.state}`} />
        <span className="ellipsis">{title}</span>
      </span>
      <span className="muted small">{s.state === "live" ? fmtCode(s.code) : sessionStateText(s)}</span>
    </button>
  );
}

const EXTEND_PRESETS = [
  ["16:9", 1280, 720], ["16:9", 1920, 1080], ["16:9", 2560, 1440], ["16:9", 3840, 2160],
  ["16:10", 1920, 1200], ["16:10", 2560, 1600], ["16:10", 3200, 2000],
  ["3:2", 1920, 1280], ["3:2", 2160, 1440], ["3:2", 2880, 1920],
  ["4:3", 1600, 1200], ["4:3", 2048, 1536], ["4:3", 2560, 1920],
  ["20:9", 1600, 720], ["20:9", 2400, 1080], ["20:9", 2560, 1152],
  ["21:9", 2520, 1080], ["21:9", 3360, 1440],
] as const;

function ExtendSizePicker({ s, active }: { s: RemoteSession; active: boolean }) {
  const spec = s.extendSpec;
  const screen = nativeMonitorSpec();
  const portrait = spec.height > spec.width;
  const [manual, setManual] = useState(s.extendSizing !== "auto");
  const [width, setWidth] = useState(String(spec.width));
  const [height, setHeight] = useState(String(spec.height));
  useEffect(() => {
    setWidth(String(spec.width));
    setHeight(String(spec.height));
  }, [spec.width, spec.height]);
  const valid = validMonitorSide(Number(width)) && validMonitorSide(Number(height));
  const pick = (w: number, h: number, mode: RemoteSession["extendSizing"]) => {
    setManual(mode !== "auto");
    s.extendSizing = mode;
    s.extendOpposite = (w > h) !== (screen.width > screen.height);
    s.setExtendSpec({
      width: w, height: h,
      hz: s.hostPlatform === "mac" ? 60 : spec.hz,
      hidpi: s.hostPlatform === "mac" && spec.hidpi,
    });
  };
  const manualMode = s.extendSizing === "locked" ? "locked" : "rotate";
  const sizes = EXTEND_PRESETS.map(([ratio, x, y]) => ({
    label: portrait ? ratio.split(":").reverse().join(":") : ratio,
    w: portrait ? y : x,
    h: portrait ? x : y,
  }));
  const selected = sizes.findIndex(({ w, h }) => w === spec.width && h === spec.height);
  return (
    <div className="extend-size">
      <div className="dd-row">
        <button type="button" className={`dd-item ${!manual ? "active" : ""}`}
          onClick={() => pick(screen.width, screen.height, "auto")}>
          {t("extend.follow")} · {screen.width}×{screen.height}
        </button>
        <button type="button" className={`dd-item ${manual ? "active" : ""}`} onClick={() => setManual(true)}>
          {t("extend.manual")}
        </button>
      </div>
      {s.hostPlatform !== "mac" && (
        <label className="extend-refresh">
          {t("extend.refresh")}
          <select value={spec.hz} onChange={event => {
            const hz = Number(event.target.value);
            s.setExtendSpec({ ...spec, hz });
            if (s.extendWanted) s.updateSettings(withFrameRate(s.settings, hz));
          }}>
            {REFRESH_RATES.map(hz => <option key={hz} value={hz}>{hz} Hz</option>)}
          </select>
        </label>
      )}
      {manual && <>
        <select aria-label={t("extend.resolution")} value={selected} onChange={(event) => {
          const preset = sizes[Number(event.target.value)];
          if (preset) pick(preset.w, preset.h, manualMode);
        }}>
          <option value={-1} disabled>{t("quality.custom")}</option>
          {sizes.map(({ label, w, h }, i) =>
            <option key={i} value={i}>{label} · {w}×{h}</option>)}
        </select>
        <div className="extend-dimensions">
          <input type="text" aria-label={t("extend.width")} inputMode="numeric" value={width}
            onChange={(event) => setWidth(event.target.value.replace(/\D/g, "").slice(0, 4))} />
          <span>×</span>
          <input type="text" aria-label={t("extend.height")} inputMode="numeric" value={height}
            onChange={(event) => setHeight(event.target.value.replace(/\D/g, "").slice(0, 4))} />
          <button type="button" disabled={!valid} onClick={() => {
            pick(Number(width), Number(height), manualMode);
            if (!active) {
              s.setExtend(s.extendSpec);
              if (s.extendSpec.hz > 60) s.updateSettings(withFrameRate(s.settings, s.extendSpec.hz));
            }
          }}>
            {t(active ? "extend.apply" : "extend.applyStart")}
          </button>
        </div>
        {!valid && <span className="small err">{t("extend.sizeHint")}</span>}
        <label className="dd-item toggle">
          {t("extend.rotateAuto")}
          <input className="switch" type="checkbox" checked={manualMode === "rotate"}
            onChange={e => pick(spec.width, spec.height, e.target.checked ? "rotate" : "locked")} />
        </label>
        <button type="button" className="dd-item" onClick={() => pick(spec.height, spec.width, manualMode)}>
          <span>{t("extend.swapOrientation")}</span>
          <span className="muted small">{spec.height}×{spec.width}</span>
        </button>
      </>}
    </div>
  );
}

function ExtendDisplaySection({ s }: { s: RemoteSession }) {
  const st = s.extendState;
  if (!st) return null;
  const active = st === "on" || st === "starting";
  const usable = st !== "unavailable" && st !== "notAllowed";
  const privacyBlocking = s.privacyState === "on" || s.privacyState === "starting";
  const hint =
    st === "unavailable"
      ? s.hostPlatform === "mac"
        ? t("extend.unavailableMac")
        : s.hostPlatform === "linux"
          ? t("extend.unavailableLinux")
          : t("extend.unavailableWindows")
      : st === "notAllowed"
        ? t("extend.notAllowed")
        : st === "starting"
          ? t("extend.starting")
          : st === "on"
            ? t("extend.on", { display: s.extendDisplay ?? "—", w: s.extendSpec.width, h: s.extendSpec.height })
            : st === "failed"
              ? t("extend.failed", { detail: s.extendDetail ?? "—" })
              : t("extend.off");
  return (
    <>
      <div className="dd-sep" />
      <label className="dd-item toggle">
        <span>
          {t("extend.toggle")}
          <span className={`muted small block ${st === "failed" ? "err" : ""}`}>{hint}</span>
        </span>
        <input
          type="checkbox"
          className="switch"
          disabled={!usable || privacyBlocking}
          checked={active}
          onChange={(e) => {
            const spec = s.extendSizing === "auto" ? nativeMonitorSpec() : s.extendSpec;
            const hz = s.hostPlatform === "mac" ? 60 : s.extendSpec.hz;
            s.setExtend(e.target.checked ? { ...spec, hz, hidpi: s.hostPlatform === "mac" && spec.hidpi } : null);
            if (e.target.checked && hz > 60) s.updateSettings(withFrameRate(s.settings, hz));
            s.focus();
          }}
        />
      </label>
      {usable && !privacyBlocking && (
        <>
          <div className="dd-foot muted small">{t("extend.resolution")}</div>
          <ExtendSizePicker s={s} active={active} />
        </>
      )}
    </>
  );
}

function Dropdown({ children, onClose, className = "" }: { children: ReactNode; onClose: () => void; className?: string }) {
  if (IOS) return <div className={`dropdown ${className}`}>{children}</div>;
  return (
    <Popover className={`dropdown ${className}`} onClose={onClose}>
      {children}
    </Popover>
  );
}
