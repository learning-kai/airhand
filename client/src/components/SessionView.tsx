import { type ReactNode, type RefObject, useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { closeTab, fmtCode, toggleFullscreen } from "../lib/actions";
import { api, MOUSE_MODES, type MouseMode, type Platform, type PowerAction, type VirtualDisplaySpec } from "../lib/api";
import { type MsgKey, t, useT } from "../lib/i18n";
import { LocalFiles } from "../lib/files";
import { errorText, noticeText, problemText, sessionStateText } from "../lib/messages";
import { CODEC_LABEL } from "../lib/presets";
import { SCROLL_STYLES } from "../lib/scroll-style";
import { SCALE_MODES, ZOOM_LEVELS, type RemoteSession } from "../lib/session";
import { store, useSession, useSessionTitle, useStore } from "../lib/store";
import {
  IconChevron,
  IconClipboard,
  IconExpand,
  IconEye,
  IconFit,
  IconFolder,
  IconGamepad,
  IconKeyboard,
  IconLock,
  IconMonitor,
  IconMoon,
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
import { Popover } from "./Popover";
import { QualityDrawerPrimary, QualityDrawerPro, fmtKbps } from "./QualityPanel";
import { RemoteExplorerModal } from "./RemoteExplorerModal";
import { RemoteTerminalModal } from "./RemoteTerminalModal";
import { targetFromSession } from "../lib/remoteTools";

/** 把会话的 canvas 挂到当前位置（同一时刻只会挂在一个地方） */
export function CanvasHost({ s, interactive }: { s: RemoteSession; interactive: boolean }) {
  const ref = useRef<HTMLDivElement>(null);
  const scrollStyle = useStore((st) => st.scrollStyle);
  useLayoutEffect(() => {
    const el = ref.current!;
    s.attach(el);
    s.setInteractive(interactive);
    if (interactive) s.focus();
    return () => {
      s.setInteractive(false);
      s.detach();
    };
  }, [s, interactive]);
  const native = interactive && s.scaleMode === "native";
  // 自动滚动、边缘滚动时不显示滚动条（见 scroll-style.ts）
  return <div ref={ref} className={`canvas-host ${native ? "native" : ""} ${native && s.zoom === 1 && scrollStyle !== "bar" ? "auto-scroll" : ""}`} />;
}

type Combo = { label: MsgKey; keys: string[] };

const WINDOWS_COMBOS: Combo[] = [
  { label: "combo.winStart", keys: ["MetaLeft"] },
  { label: "combo.altTab", keys: ["AltLeft", "Tab"] },
  { label: "combo.winD", keys: ["MetaLeft", "KeyD"] },
  { label: "combo.winE", keys: ["MetaLeft", "KeyE"] },
  { label: "combo.winR", keys: ["MetaLeft", "KeyR"] },
  { label: "combo.taskManager", keys: ["ControlLeft", "ShiftLeft", "Escape"] },
  { label: "combo.altF4", keys: ["AltLeft", "F4"] },
  { label: "combo.printScreen", keys: ["PrintScreen"] },
];

const LINUX_COMBOS: Combo[] = [
  { label: "combo.super", keys: ["MetaLeft"] },
  { label: "combo.altTab", keys: ["AltLeft", "Tab"] },
  { label: "combo.superD", keys: ["MetaLeft", "KeyD"] },
  { label: "combo.terminal", keys: ["ControlLeft", "AltLeft", "KeyT"] },
  { label: "combo.altF2", keys: ["AltLeft", "F2"] },
  { label: "combo.superL", keys: ["MetaLeft", "KeyL"] },
  { label: "combo.altF4", keys: ["AltLeft", "F4"] },
  { label: "combo.printScreen", keys: ["PrintScreen"] },
];

const MAC_COMBOS: Combo[] = [
  { label: "combo.cmdTab", keys: ["MetaLeft", "Tab"] },
  { label: "combo.spotlight", keys: ["MetaLeft", "Space"] },
  { label: "combo.missionControl", keys: ["ControlLeft", "ArrowUp"] },
  { label: "combo.forceQuit", keys: ["MetaLeft", "AltLeft", "Escape"] },
  { label: "combo.cmdQ", keys: ["MetaLeft", "KeyQ"] },
  { label: "combo.lockMac", keys: ["ControlLeft", "MetaLeft", "KeyQ"] },
  { label: "combo.screenshotMac", keys: ["MetaLeft", "ShiftLeft", "Digit5"] },
];

const combosFor = (platform: Platform | null, os: string) => {
  if (platform === "mac") return MAC_COMBOS;
  if (platform === "linux") return LINUX_COMBOS;
  if (platform === "windows") return WINDOWS_COMBOS;
  return os === "" || /windows/i.test(os) ? WINDOWS_COMBOS : /^macos/i.test(os) ? MAC_COMBOS : LINUX_COMBOS;
};

type Menu = null | "mouse" | "scale" | "keys" | "display" | "clipboard" | "audio" | "privacy" | "power" | "sessions" | "hud" | "safety";

const MOUSE_ICONS: Record<MouseMode, typeof IconMouse> = { auto: IconMouse, desktop: IconPointer, game: IconGamepad };

const HOT_EDGE = 6;
const LEAVE_TOP = 48;
const KEEP_NEAR = 32;

export function useToolbarReveal(active: boolean, toolbar: RefObject<HTMLElement | null>, win: Window = window) {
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
      if (e.clientY <= HOT_EDGE && (e.buttons === 0 || e.type === "pointerdown")) set(true);
      else if (shown.current && !near(e.clientX, e.clientY)) set(false);
    };
    const onLeave = (e: MouseEvent) => {
      if (e.relatedTarget) return;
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

/** 实时 RTT 延迟波形图（基于真实 s.stats.rttMs 滑动采样绘制） */
function LatencySparkline({ rttMs, history }: { rttMs: number | null; history: number[] }) {
  const canvasRef = useRef<HTMLCanvasElement>(null);

  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    const dpr = Math.min(window.devicePixelRatio || 1, 2);
    const w = canvas.clientWidth || 260;
    const h = canvas.clientHeight || 66;
    if (canvas.width !== Math.round(w * dpr) || canvas.height !== Math.round(h * dpr)) {
      canvas.width = Math.round(w * dpr);
      canvas.height = Math.round(h * dpr);
    }
    const ctx = canvas.getContext("2d");
    if (!ctx) return;
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.clearRect(0, 0, w, h);

    // 柔和水平基准线
    ctx.strokeStyle = "rgba(255, 255, 255, 0.06)";
    ctx.lineWidth = 1;
    for (let i = 1; i <= 2; i++) {
      const y = Math.round((h / 3) * i) + 0.5;
      ctx.beginPath();
      ctx.moveTo(0, y);
      ctx.lineTo(w, y);
      ctx.stroke();
    }

    const pts = history.length >= 2 ? history : rttMs != null ? [rttMs, rttMs] : [];
    if (pts.length < 2) return;

    const maxVal = Math.max(20, ...pts) * 1.2;
    const minVal = 0;
    const span = Math.max(1, maxVal - minVal);
    const padTop = 10;
    const padBot = 6;
    const usableH = h - padTop - padBot;

    const coords = pts.map((v, i) => ({
      x: (i / (pts.length - 1)) * w,
      y: padTop + usableH - ((Math.max(minVal, v) - minVal) / span) * usableH,
    }));

    const grad = ctx.createLinearGradient(0, padTop, 0, h);
    grad.addColorStop(0, "rgba(77, 163, 255, 0.28)");
    grad.addColorStop(1, "rgba(77, 163, 255, 0.0)");

    ctx.beginPath();
    ctx.moveTo(coords[0].x, h);
    ctx.lineTo(coords[0].x, coords[0].y);
    for (let i = 1; i < coords.length; i++) {
      const prev = coords[i - 1];
      const cur = coords[i];
      const cx = (prev.x + cur.x) / 2;
      ctx.quadraticCurveTo(prev.x, prev.y, cx, (prev.y + cur.y) / 2);
    }
    const last = coords[coords.length - 1];
    ctx.lineTo(last.x, last.y);
    ctx.lineTo(last.x, h);
    ctx.closePath();
    ctx.fillStyle = grad;
    ctx.fill();

    ctx.beginPath();
    ctx.moveTo(coords[0].x, coords[0].y);
    for (let i = 1; i < coords.length; i++) {
      const prev = coords[i - 1];
      const cur = coords[i];
      const cx = (prev.x + cur.x) / 2;
      ctx.quadraticCurveTo(prev.x, prev.y, cx, (prev.y + cur.y) / 2);
    }
    ctx.lineTo(last.x, last.y);
    ctx.strokeStyle = "#4da3ff";
    ctx.lineWidth = 1.75;
    ctx.lineJoin = "round";
    ctx.lineCap = "round";
    ctx.stroke();

    // 末端实时采样点
    ctx.beginPath();
    ctx.arc(last.x - 1, last.y, 2.5, 0, Math.PI * 2);
    ctx.fillStyle = "#8bc4ff";
    ctx.fill();
  }, [history, rttMs]);

  return <canvas ref={canvasRef} className="hud-spark-canvas" />;
}

export function SessionView({ s }: { s: RemoteSession }) {
  useT();
  useSession(s);
  const immersive = useStore((st) => st.immersive);
  const multi = useStore((st) => st.sessions.length > 1);
  const localCursor = useStore((st) => st.localCursor);
  const scrollStyle = useStore((st) => st.scrollStyle);
  const title = useSessionTitle(s);

  const [menu, setMenu] = useState<Menu>(null);
  const [drawerOpen, setDrawerOpen] = useState(false);
  const [proOpen, setProOpen] = useState(false);
  const [autoHideHud, setAutoHideHud] = useState(false);
  const [toast, setToast] = useState<string | null>(null);
  const [confirmPower, setConfirmPower] = useState<PowerAction | null>(null);
  const [powerBusy, setPowerBusy] = useState(false);
  const [explorerOpen, setExplorerOpen] = useState(false);
  const [terminalOpen, setTerminalOpen] = useState<{ open: boolean; cwd?: string }>({ open: false });
  const [dropping, setDropping] = useState(false);
  const [pairing, setPairing] = useState("");
  const [rttHistory, setRttHistory] = useState<number[]>([]);

  const needsPairing =
    s.state === "closed" &&
    (s.closedReason?.kind === "pairingRequired" ||
      s.closedReason?.kind === "pairingFailed" ||
      s.closedReason?.kind === "pairingUnavailable" ||
      s.closedReason?.kind === "hostKeyChanged");

  const hudRef = useRef<HTMLElement>(null);
  const hudAutoHide = immersive || autoHideHud;
  const revealed = useToolbarReveal(hudAutoHide, hudRef);

  const closeMenu = useCallback(() => {
    setMenu(null);
    s.focus();
  }, [s]);
  const toggleMenu = (m: Menu) => setMenu((cur) => (cur === m ? null : m));

  // 记录实时 RTT 波形历史（最多 48 个点）
  const rttSample = s.stats.rttMs;
  useEffect(() => {
    if (rttSample == null || !Number.isFinite(rttSample)) return;
    setRttHistory((prev) => {
      const next = [...prev, rttSample];
      return next.length > 48 ? next.slice(next.length - 48) : next;
    });
  }, [rttSample, s.stats.fps]);

  useEffect(() => {
    if (!toast) return;
    const id = window.setTimeout(() => setToast(null), 2400);
    return () => clearTimeout(id);
  }, [toast]);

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

  const copyDeviceCode = async () => {
    try {
      await navigator.clipboard.writeText(fmtCode(s.code));
      setToast(fmtCode(s.code));
    } catch {
      setToast(fmtCode(s.code));
    }
  };

  const st = s.stats;
  const live = s.state === "live";
  const isWinHost = s.hostPlatform === "windows" || (!s.hostPlatform && /windows/i.test(s.hostOs));
  const isDesktopHost = s.hostPlatform !== "android" && s.hostPlatform !== "ios";

  const runPower = async (action: PowerAction) => {
    setMenu(null);
    setConfirmPower(null);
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
  const showingAll = s.allDisplays && s.shown.length > 1;
  const rtt = st.rttMs != null ? Math.round(st.rttMs) : null;
  const rttAvg =
    rttHistory.length > 0 ? Math.round(rttHistory.reduce((acc, v) => acc + v, 0) / rttHistory.length) : rtt;
  const rttClass = rtt == null ? "" : rtt < 60 ? "good" : rtt < 150 ? "ok" : "bad";
  const pathLabel =
    st.pathKind === "lan"
      ? t("session.pathLan")
      : st.pathKind === "tailscale"
        ? t("session.pathTailscale")
        : st.pathKind === "p2p" || st.direct
          ? t("session.pathP2p")
          : t("session.relayed");
  const activeHz = st.targetFps ?? s.settings.fps;
  const zoomed = s.scaleMode === "native" && s.zoom !== 1;
  const hudVisible = !hudAutoHide || revealed || menu !== null || drawerOpen;

  return (
    <div className={`session-view hud-layout ${immersive ? "immersive" : ""} ${drawerOpen ? "drawer-open" : ""}`}>
      {hudAutoHide && <div className="hot-edge" />}

      {/* 顶部悬浮暗色毛玻璃 HUD（居中遥测胶囊 + 右上快捷操作胶囊） */}
      <header ref={hudRef} className={`hud-topbar ${hudVisible ? "visible" : "hidden"}`}>
        <div className="hud-topbar-spacer" />

        {/* 居中悬浮遥测胶囊 */}
        <div className="hud-pill">
          {immersive && multi ? (
            <div className="menu-anchor">
              <button
                className={`hud-host-btn ${menu === "sessions" ? "on" : ""}`}
                title={t("session.switchSession")}
                onClick={() => toggleMenu("sessions")}
              >
                <span className={`dot ${s.state}`} />
                <span className="hud-host-name">{title}</span>
                <IconChevron size={13} />
              </button>
              {menu === "sessions" && <SessionSwitcher current={s} onClose={closeMenu} />}
            </div>
          ) : (
            <div className="hud-host">
              <span className={`dot ${s.state}`} />
              <span className="hud-host-name">{title}</span>
            </div>
          )}

          <span className="hud-dot-sep">·</span>

          <div className="menu-anchor">
            <button
              type="button"
              className={`hud-telemetry-btn ${menu === "hud" ? "on" : ""}`}
              disabled={!live}
              title={live ? t("hud.toggle") : undefined}
              onClick={() => {
                if (live) toggleMenu("hud");
              }}
            >
              {live ? (
                <>
                  <span className="hud-path">{pathLabel}</span>
                  <span className={`rtt ${rttClass}`}>{rtt != null ? `${rtt}ms` : "— ms"}</span>
                  <span className="hud-dot-sep">·</span>
                  <span>{Math.round(st.fps)}fps</span>
                  {s.syncActive && s.syncStats.videoDelayMs >= 5 && (
                    <span className="hud-sync-chip" title={t("session.syncTitle")}>
                      {t("session.sync", { ms: Math.round(s.syncStats.videoDelayMs) })}
                    </span>
                  )}
                </>
              ) : (
                <span className="muted">{sessionStateText(s)}</span>
              )}
            </button>
            {menu === "hud" && live && (
              <Dropdown onClose={closeMenu} className="audio-menu hud-telemetry-pop">
                <div className="dd-foot hud-mono">
                  <div className="hud-pop-head">{t("hud.title")}</div>
                  <div>
                    {t("hud.link")}: {pathLabel}
                    {st.nic ? ` · ${st.nic}` : ""}
                    {st.hostNic ? ` → ${st.hostNic}` : ""}
                  </div>
                  <div>
                    {t("hud.bitrate")}: {fmtKbps(st.kbps)} / {fmtKbps(st.targetKbps ?? s.settings.bitrateKbps)}
                    {st.encoderKbps != null ? ` (enc ${fmtKbps(st.encoderKbps)})` : ""}
                  </div>
                  <div>
                    {t("hud.fps")}: {st.fps.toFixed(1)} / {activeHz}
                    {st.hostFps != null ? ` (host ${st.hostFps.toFixed(1)})` : ""}
                  </div>
                  <div>
                    {t("hud.drops")}: cap {st.dropCapture} · net {st.dropNet}
                  </div>
                  {st.width > 0 && (
                    <div>
                      {st.width}×{st.height}
                    </div>
                  )}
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
                      <div className="muted small">{st.tunProxy.directRules.join(" · ")}</div>
                    </>
                  )}
                </div>
              </Dropdown>
            )}
          </div>

          {live && s.encoder && (
            <span className={`hud-badge codec ${s.encoder.hardware ? "hw" : ""}`} title={s.encoder.name}>
              {CODEC_LABEL[s.encoder.codec]}
            </span>
          )}
          {live && <span className="hud-badge hz">{activeHz}Hz</span>}
          {s.viewOnly && (
            <span
              className="hud-badge"
              style={{ background: "rgba(245, 158, 11, 0.18)", color: "#f6cf87", borderColor: "rgba(245, 158, 11, 0.42)", display: "inline-flex", alignItems: "center", gap: 4 }}
            >
              <IconEye size={12} />
              <span>{t("viewOnly.badge")}</span>
            </span>
          )}

          <span className="hud-pill-div" />

          <div className="menu-anchor">
            <button
              className={`hud-pill-icon ${menu === "safety" ? "on" : ""}`}
              title={s.safety ? `${t("session.safety", { code: s.safety })} · ${t("session.safetyHint")}` : fmtCode(s.code)}
              onClick={() => toggleMenu("safety")}
            >
              <IconShield size={15} />
            </button>
            {menu === "safety" && (
              <Dropdown onClose={closeMenu} className="audio-menu">
                <div className="dd-foot">
                  <div className="hud-pop-head">{fmtCode(s.code)}</div>
                  {s.safety && <div className="muted small">{t("session.safety", { code: s.safety })}</div>}
                  {s.safety && <div className="muted small">{t("session.safetyHint")}</div>}
                </div>
              </Dropdown>
            )}
          </div>
        </div>

        {/* 右上悬浮快捷操作胶囊 */}
        <div className="hud-actions">
          {(s.displays.length > 1 || s.extendState != null) && (
            <div className="menu-anchor">
              <button
                className={`hud-icon-btn ${menu === "display" || s.extendState === "on" || s.extendState === "starting" ? "on" : ""}`}
                onClick={() => toggleMenu("display")}
                title={showingAll ? t("session.allDisplays") : t("session.switchDisplay")}
              >
                <IconMonitor size={16} />
                {s.extendState === "failed" && <span className="tb-dot warn" />}
              </button>
              {menu === "display" && (
                <Dropdown onClose={closeMenu} className="display-menu">
                  {s.displays.map((d) => {
                    const popped = s.isPopped(d.index);
                    const canPop = s.canPopOut(d.index);
                    return (
                      <div key={d.index} className="dd-row">
                        <button
                          className={`dd-item ${(showingAll ? s.shown.includes(d.index) : d.index === s.currentDisplay) ? "active" : ""}`}
                          onClick={() => {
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
                      <div className="dd-foot muted small">{t("session.popOutHint")}</div>
                    </>
                  )}
                  {s.extendState != null && <ExtendDisplaySection s={s} />}
                </Dropdown>
              )}
            </div>
          )}

          <div className="menu-anchor">
            <button
              className={`hud-icon-btn ${menu === "keys" ? "on" : ""}`}
              title={t("session.shortcuts")}
              onClick={() => toggleMenu("keys")}
            >
              <IconKeyboard size={16} />
            </button>
            {menu === "keys" && (
              <Dropdown onClose={closeMenu}>
                {s.hostActions.length > 0
                  ? s.hostActions.map((a) => (
                      <button
                        key={a}
                        className="dd-item"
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
            )}
          </div>

          <div className="menu-anchor">
            <button
              className={`hud-icon-btn ${menu === "clipboard" ? "on" : ""}`}
              title={t("session.clipboard")}
              onClick={() => toggleMenu("clipboard")}
            >
              <IconClipboard size={16} />
              {s.clipboardSync && <span className="tb-dot" />}
            </button>
            {menu === "clipboard" && (
              <Dropdown onClose={closeMenu}>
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
                  </>
                )}
              </Dropdown>
            )}
          </div>

          <div className="menu-anchor">
            <button
              className={`hud-icon-btn ${menu === "audio" ? "on" : ""}`}
              title={s.audioEnabled ? t("session.sound") : t("session.soundMuted")}
              onClick={() => toggleMenu("audio")}
            >
              {s.audioEnabled ? <IconVolume size={16} /> : <IconVolumeOff size={16} />}
              {(s.audioEnabled && s.audioError !== null) || (s.micState !== null && s.micState !== "unsupported" && micProblem(s)) ? (
                <span className="tb-dot warn" />
              ) : (
                ((s.audioEnabled && (s.avSync || s.muteHostAudio)) || s.micLive) && <span className="tb-dot" />
              )}
            </button>
            {menu === "audio" && (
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
            )}
          </div>

          {s.privacyState !== null && (
            <div className="menu-anchor">
              <button
                className={`hud-icon-btn ${menu === "privacy" || privacyActive(s) ? "on" : ""}`}
                title={s.privacyState === "on" ? t("session.privacyOn") : t("session.privacy")}
                onClick={() => toggleMenu("privacy")}
              >
                {privacyActive(s) ? <IconShield size={16} /> : <IconShieldOff size={16} />}
                {s.privacyState === "failed" ? (
                  <span className="tb-dot warn" />
                ) : (
                  s.privacyState === "on" && <span className="tb-dot" />
                )}
              </button>
              {menu === "privacy" && (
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
              )}
            </div>
          )}

          {live && isDesktopHost && (
            <button
              className="hud-icon-btn"
              title={t("explorer.title")}
              onClick={() => {
                setMenu(null);
                setExplorerOpen(true);
              }}
            >
              <IconFolder size={16} />
            </button>
          )}

          <button
            className={`hud-icon-btn ${s.viewOnly ? "on" : ""}`}
            title={s.viewOnly ? t("viewOnly.on") : t("viewOnly.toggle")}
            onClick={() => {
              const next = !s.viewOnly;
              s.setViewOnly(next);
              setToast(t(next ? "viewOnly.on" : "viewOnly.off"));
            }}
          >
            <IconEye size={16} />
            {s.viewOnly && <span className="tb-dot" />}
          </button>

          {live && isWinHost && (
            <div className="menu-anchor">
              <button
                className={`hud-icon-btn ${menu === "power" ? "on" : ""}`}
                title={t("power.menu")}
                disabled={powerBusy}
                onClick={() => toggleMenu("power")}
              >
                <IconLock size={15} />
              </button>
              {menu === "power" && (
                <Dropdown onClose={closeMenu}>
                  <div className="dd-title pop-title">{t("power.menu")}</div>
                  <button className="dd-item" onClick={() => triggerPower("lock")}>
                    <span className="dd-main"><IconLock size={15} /><span>{t("power.lock")}</span></span>
                  </button>
                  <button className="dd-item" onClick={() => triggerPower("sleep")}>
                    <span className="dd-main"><IconMoon size={15} /><span>{t("power.sleep")}</span></span>
                  </button>
                  <div className="dd-sep" />
                  <button className="dd-item" onClick={() => triggerPower("restart")}>
                    <span className="dd-main"><IconRefresh size={15} /><span>{t("power.restart")}</span></span>
                  </button>
                  <button className="dd-item" style={{ color: "var(--err, #ef4444)" }} onClick={() => triggerPower("shutdown")}>
                    <span className="dd-main"><IconPower size={15} /><span>{t("power.shutdown")}</span></span>
                  </button>
                </Dropdown>
              )}
            </div>
          )}

          <button
            className={`hud-icon-btn ${immersive ? "on" : ""}`}
            title={immersive ? t("session.exitFullscreen") : t("session.fullscreen")}
            onClick={fullscreen}
          >
            {immersive ? <IconShrink size={16} /> : <IconExpand size={16} />}
          </button>

          <button
            className={`hud-icon-btn ${drawerOpen ? "on" : ""}`}
            title={t("session.quality")}
            onClick={() => {
              setMenu(null);
              setDrawerOpen((v) => !v);
            }}
          >
            <IconSliders size={16} />
          </button>
        </div>
      </header>

      {/* 全出血远控画布 */}
      <div
        className={`stage ${dropping ? "dropping" : ""}`}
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
          if (files && s.offerFiles(files)) setToast(t("session.filesOffered"));
        }}
      >
        <CanvasHost s={s} interactive={s.state === "live" && !s.viewOnly} />
        {dropping && <div className="drop-hint">{t("session.dropFiles")}</div>}

        {/* 右侧边缘拉手：一键唤出 / 收起控制抽屉 */}
        <button
          type="button"
          className={`hud-edge-handle ${drawerOpen ? "open" : ""}`}
          title={t("session.quality")}
          aria-label={t("session.quality")}
          aria-expanded={drawerOpen}
          onClick={() => {
            setMenu(null);
            setDrawerOpen((v) => {
              if (v) s.focus();
              return !v;
            });
          }}
        >
          <span className="hud-edge-bar" />
        </button>

        {/* 右侧暗色毛玻璃全高控制抽屉 */}
        <aside className={`hud-drawer ${drawerOpen ? "open" : ""}`} aria-hidden={!drawerOpen}>
          <div className="hud-drawer-head">
            <div className="hud-drawer-brand">
              <span className="hud-brand-title">AirHand</span>
              <span className={`hud-conn-pill ${s.state}`}>
                <span className={`dot ${s.state}`} />
                <span>{live ? pathLabel : sessionStateText(s)}</span>
              </span>
            </div>
            <button
              className="hud-icon-btn danger"
              title={t("session.disconnect")}
              onClick={() => closeTab(s.id)}
            >
              <IconPower size={16} />
            </button>
          </div>

          <div className="hud-drawer-body">
            {/* 实时延迟波形卡片 */}
            <div className="hud-spark-card">
              <div className="hud-spark-top">
                <span className="hud-spark-title">{t("quality.title")}</span>
                <span className={`hud-spark-avg rtt ${rttClass}`}>
                  {rttAvg != null ? `${rttAvg}ms avg` : "— ms"}
                </span>
              </div>
              <LatencySparkline rttMs={st.rttMs} history={rttHistory} />
              <div className="hud-spark-foot">
                <span>{live ? `${Math.round(st.fps)} fps` : "—"}</span>
                <span>{live ? fmtKbps(st.kbps) : "—"}</span>
                {st.stages ? (
                  <span>
                    enc {st.stages.encodeMs.p50.toFixed(1)} · dec {st.decodeMs.toFixed(1)}ms
                  </span>
                ) : (
                  <span>{st.width > 0 ? `${st.width}×${st.height}` : "—"}</span>
                )}
              </div>
            </div>

            {/* 画质预设分段条 + 对数码率滑块 */}
            <QualityDrawerPrimary s={s} />

            {/* 快速开关组 */}
            <div className="hud-section">
              <label className="hud-toggle-row">
                <span className="hud-toggle-left">
                  {s.audioEnabled ? <IconVolume size={16} /> : <IconVolumeOff size={16} />}
                  <span className="hud-toggle-text">{t("session.playSound")}</span>
                </span>
                <input
                  type="checkbox"
                  className="switch"
                  checked={s.audioEnabled}
                  onChange={(e) => s.setAudioEnabled(e.target.checked)}
                />
              </label>

              {s.privacyState !== null && (
                <label className={`hud-toggle-row ${privacyUsable(s) ? "" : "disabled"}`} title={privacyHint(s)}>
                  <span className="hud-toggle-left">
                    {privacyActive(s) ? <IconShield size={16} /> : <IconShieldOff size={16} />}
                    <span className="hud-toggle-text">{t("privacy.toggle")}</span>
                  </span>
                  <input
                    type="checkbox"
                    className="switch"
                    checked={privacyActive(s)}
                    disabled={!privacyUsable(s)}
                    onChange={(e) => s.setPrivacy(e.target.checked)}
                  />
                </label>
              )}

              {s.canShowAll && (
                <label className="hud-toggle-row">
                  <span className="hud-toggle-left">
                    <IconMonitor size={16} />
                    <span className="hud-toggle-text">{t("session.showAll")}</span>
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
              )}

              <label className="hud-toggle-row">
                <span className="hud-toggle-left">
                  <IconEye size={16} />
                  <span className="hud-toggle-text">{t("viewOnly.toggle")}</span>
                </span>
                <input
                  type="checkbox"
                  className="switch"
                  checked={s.viewOnly}
                  onChange={(e) => {
                    const next = e.target.checked;
                    s.setViewOnly(next);
                    setToast(t(next ? "viewOnly.on" : "viewOnly.off"));
                  }}
                />
              </label>

              <label className="hud-toggle-row">
                <span className="hud-toggle-left">
                  <IconFit size={16} />
                  <span className="hud-toggle-text">{t("session.fullscreen")}</span>
                </span>
                <input
                  type="checkbox"
                  className="switch"
                  checked={autoHideHud}
                  onChange={(e) => setAutoHideHud(e.target.checked)}
                />
              </label>
            </div>

            {/* 设备码与端到端安全指纹卡片 */}
            <div className="hud-security-card">
              <div className="hud-security-head">
                <IconShield size={15} />
                <span>{s.safety ? t("session.safety", { code: s.safety }) : fmtCode(s.code)}</span>
              </div>
              <button type="button" className="hud-code-copy" onClick={() => void copyDeviceCode()}>
                <span className="hud-code-val">{fmtCode(s.code)}</span>
                <IconClipboard size={14} />
              </button>
            </div>

            {/* 可折叠专业设置区 */}
            <div className="hud-pro-wrap">
              <button
                type="button"
                className={`hud-pro-trigger ${proOpen ? "open" : ""}`}
                onClick={() => setProOpen((v) => !v)}
              >
                <span>{t("quality.title")}</span>
                <IconChevron size={15} />
              </button>
              {proOpen && (
                <div className="hud-pro-content">
                  {live && isDesktopHost && (
                    <div className="hud-pro-item">
                      <button
                        type="button"
                        className="ghost-btn"
                        style={{ width: "100%", display: "flex", alignItems: "center", justifyContent: "center", gap: 6 }}
                        onClick={() => {
                          setMenu(null);
                          setDrawerOpen(false);
                          setTerminalOpen({ open: true });
                        }}
                      >
                        <IconTerminal size={15} />
                        <span>{t("terminal.title")}</span>
                      </button>
                    </div>
                  )}
                  <QualityDrawerPro s={s} />

                  {/* 画面缩放 */}
                  <div className="hud-pro-item">
                    <div className="hud-pro-label">{t("scale.title")}</div>
                    <div className="hud-seg compact">
                      {SCALE_MODES.map((m) => (
                        <button
                          key={m}
                          className={s.scaleMode === m && (m === "fit" || s.zoom === 1) ? "active" : ""}
                          onClick={() => s.setScaleMode(m)}
                        >
                          {t(`scale.${m}`)}
                        </button>
                      ))}
                      {ZOOM_LEVELS.map((zoom) => (
                        <button
                          key={zoom}
                          className={s.scaleMode === "native" && s.zoom === zoom ? "active" : ""}
                          onClick={() => s.setScaleMode("native", zoom)}
                        >
                          {zoom * 100}%
                        </button>
                      ))}
                    </div>
                  </div>

                  {/* 滚屏方式 */}
                  <div className="hud-pro-item">
                    <div className="hud-pro-label">{t("scale.scrollStyle")}</div>
                    <div className="hud-seg compact">
                      {SCROLL_STYLES.map((m) => (
                        <button
                          key={m}
                          className={scrollStyle === m ? "active" : ""}
                          disabled={zoomed}
                          title={zoomed ? t("scale.zoomScrollbar") : undefined}
                          onClick={() => store.setScrollStyle(m)}
                        >
                          {t(`scroll.${m}`)}
                        </button>
                      ))}
                    </div>
                  </div>

                  {/* 鼠标模式 */}
                  {s.hostPlatform !== "android" && s.hostPlatform !== "ios" && (
                    <>
                      <div className="hud-pro-item">
                        <div className="hud-pro-label">{t("mouse.title")}</div>
                        <div className="hud-seg compact">
                          {MOUSE_MODES.map((m) => {
                            const MIcon = MOUSE_ICONS[m];
                            return (
                              <button
                                key={m}
                                className={s.mouseMode === m ? "active" : ""}
                                title={t(`mouse.${m}.hint`)}
                                onClick={() => s.setMouseMode(m)}
                              >
                                <MIcon size={13} />
                                <span>{t(`mouse.${m}`)}</span>
                              </button>
                            );
                          })}
                        </div>
                      </div>
                      <label className={`hud-toggle-row compact ${s.mouseMode === "game" ? "disabled" : ""}`}>
                        <span className="hud-toggle-text">{t("mouse.localCursor")}</span>
                        <input
                          type="checkbox"
                          className="switch"
                          checked={localCursor}
                          disabled={s.mouseMode === "game"}
                          onChange={(e) => store.setLocalCursor(e.target.checked)}
                        />
                      </label>
                    </>
                  )}
                </div>
              )}
            </div>
          </div>
        </aside>

        {/* 连接中 / 断开 / 配对覆盖层 */}
        {s.state !== "live" && (
          <div className="stage-overlay">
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
        {explorerOpen && live && (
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
        {terminalOpen.open && live && (
          <RemoteTerminalModal
            target={targetFromSession(s)}
            initialCwd={terminalOpen.cwd}
            onClose={() => {
              setTerminalOpen({ open: false });
              s.focus();
            }}
          />
        )}
        {confirmPower && (
          <div
            className="modal-backdrop"
            data-tauri-drag-region="false"
            onPointerDown={(e) => e.target === e.currentTarget && setConfirmPower(null)}
          >
            <div className="modal" role="alertdialog" aria-modal="true">
              <div className="modal-icon">
                <IconPower size={20} />
              </div>
              <h3>{t("power.confirmTitle", { action: t(`power.${confirmPower}` as const) })}</h3>
              <p>{t("power.confirmBody", { name: title, action: t(`power.${confirmPower}` as const) })}</p>
              <div className="modal-actions">
                <button className="ghost-btn" onClick={() => setConfirmPower(null)}>
                  {t("confirm.cancel")}
                </button>
                <button className="danger-btn" autoFocus onClick={() => void runPower(confirmPower)}>
                  {t("power.confirmOk", { action: t(`power.${confirmPower}` as const) })}
                </button>
              </div>
            </div>
          </div>
        )}
      </div>
    </div>
  );
}

function audioHint(s: RemoteSession): string {
  if (!s.audioEnabled) return t("audio.muted");
  if (s.audioError !== null) return t("notice.audioFailed", { detail: s.audioError });
  const st = s.audio.stats;
  return st ? t("audio.jitter", { ms: Math.round(st.targetMs) }) : t("audio.remote");
}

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

function privacyActive(s: RemoteSession): boolean {
  return s.privacyState === "on" || s.privacyState === "starting";
}

function privacyUsable(s: RemoteSession): boolean {
  return s.privacyState !== "unavailable" && s.privacyState !== "notAllowed";
}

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

const EXTEND_PRESETS: { label: string; spec: VirtualDisplaySpec }[] = [
  { label: "16:10 · 1920×1200", spec: { width: 1920, height: 1200, hz: 60, hidpi: false } },
  { label: "16:10 · 2560×1600", spec: { width: 2560, height: 1600, hz: 60, hidpi: false } },
  { label: "16:9 · 1920×1080", spec: { width: 1920, height: 1080, hz: 60, hidpi: false } },
  { label: "16:9 · 2560×1440", spec: { width: 2560, height: 1440, hz: 60, hidpi: false } },
  { label: "4:3 · 1600×1200", spec: { width: 1600, height: 1200, hz: 60, hidpi: false } },
  { label: "3:2 · 1920×1280", spec: { width: 1920, height: 1280, hz: 60, hidpi: false } },
];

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
  const pick = (spec: VirtualDisplaySpec) => {
    const next = { ...spec, hidpi: s.hostPlatform === "mac" ? s.extendSpec.hidpi : false };
    s.setExtendSpec(next);
    s.focus();
  };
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
            s.setExtend(e.target.checked ? s.extendSpec : null);
            s.focus();
          }}
        />
      </label>
      {usable && (
        <>
          <div className="dd-foot muted small">{t("extend.resolution")}</div>
          {EXTEND_PRESETS.map((p) => {
            const same = s.extendSpec.width === p.spec.width && s.extendSpec.height === p.spec.height;
            return (
              <button key={p.label} className={`dd-item ${same ? "active" : ""}`} onClick={() => pick(p.spec)}>
                <span>{p.label}</span>
              </button>
            );
          })}
          <button
            className="dd-item"
            onClick={() => pick({ ...s.extendSpec, width: s.extendSpec.height, height: s.extendSpec.width })}
          >
            <span>{t("extend.swapOrientation")}</span>
            <span className="muted small">
              {s.extendSpec.height}×{s.extendSpec.width}
            </span>
          </button>
        </>
      )}
    </>
  );
}

function Dropdown({ children, onClose, className = "" }: { children: ReactNode; onClose: () => void; className?: string }) {
  return (
    <Popover className={`dropdown ${className}`} onClose={onClose}>
      {children}
    </Popover>
  );
}
