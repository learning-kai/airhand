import { useEffect, useLayoutEffect, useRef, useState, type CSSProperties, type PointerEvent, type ReactNode } from "react";
import { invoke } from "@tauri-apps/api/core";
import { closeTab } from "../lib/actions";
import { api } from "../lib/api";
import { useT, type MsgKey } from "../lib/i18n";
import type { RemoteSession } from "../lib/session";
import { store, useSession, useSessionTitle, useStore } from "../lib/store";
import {
  IconArrowRight, IconBolt, IconChevron, IconClipboard, IconClose, IconDisconnect, IconEye, IconFileText, IconFit, IconFolder,
  IconGrid, IconHeadphones, IconInfo, IconKey, IconKeyboard, IconMonitor, IconMouse, IconPencil,
  IconPointer, IconPower, IconRotatePhone, IconShield, IconShrink, IconSliders, IconTerminal,
  IconVolume, IconVolumeOff,
} from "./Icons";
import { Logo } from "./Logo";
import type { PointerMode } from "./VirtualInput";
import "./PhoneSessionControls.css";

const pageTitles = {
  quality: "quality.title",
  scale: "scale.title",
  display: "session.switchDisplay",
  keys: "session.shortcuts",
  clipboard: "session.filesAndClipboard",
  audio: "session.sound",
  privacy: "session.privacy",
  mouse: "session.externalMouse",
  input: "virtual.mode",
  sessions: "session.switchSession",
  hud: "session.connectionInfo",
  disconnect: "session.disconnect",
  main: "session.moreControls",
} satisfies Record<string, MsgKey>;

export type SessionMenu = keyof typeof pageTitles | "quick" | null;

export function PhoneSessionList() {
  const t = useT();
  const sessions = useStore(st => st.sessions);
  if (!sessions.length) return null;
  return <nav className="phone-resume" aria-label={t("session.resume")}>
    {sessions.length > 1 && <button onClick={() => store.setView("grid")}><IconGrid />{t("tabs.grid")}</button>}
    {sessions.map(s => <ResumeButton key={s.id} s={s} />)}
  </nav>;
}

function ResumeButton({ s }: { s: RemoteSession }) {
  const t = useT();
  useSession(s);
  const title = useSessionTitle(s);
  const pathKind = s.stats?.pathKind;
  const pathText =
    pathKind === "tailscale"
      ? t("session.pathTailscale")
      : pathKind === "lan"
        ? t("session.pathLan")
        : pathKind === "p2p"
          ? t("session.pathP2p")
          : "";
  const rttMs = s.stats?.rttMs;
  const sub = [
    pathText,
    typeof rttMs === "number" && rttMs > 0 ? `${Math.round(rttMs)}ms` : "",
  ]
    .filter(Boolean)
    .join(" · ");
  return (
    <div className="phone-resume-card">
      <button type="button" className="phone-resume-main" onClick={() => store.setView(s.id)}>
        <span className={`dot ${s.state}`} />
        <IconMonitor size={15} />
        <span className="phone-resume-text">
          <strong className="ellipsis">{title}</strong>
          <span className="muted small ellipsis">{sub || t("session.resume")}</span>
        </span>
        <IconArrowRight size={15} />
      </button>
      <button
        type="button"
        className="icon-btn subtle phone-resume-close"
        title={t("session.disconnect")}
        aria-label={t("session.disconnect")}
        onClick={(e) => {
          e.stopPropagation();
          closeTab(s.id);
        }}
      >
        <IconClose size={14} />
      </button>
    </div>
  );
}

type Drag = { id: number; x: number; y: number; bounds: DOMRect };
const unit = (n: number) => Math.max(0, Math.min(1, n));

const navigation = ["back", "home", "recents"] as const;

// Pan locally with a dedicated target. A drag here never enters the remote input stream.
export function PhoneViewportMap({ s, hidden }: { s: RemoteSession; hidden: boolean }) {
  const t = useT();
  const map = useRef<HTMLButtonElement>(null);
  const focus = useRef({ x: .5, y: .5 });

  function update() {
    const host = s.screen.parentElement;
    const el = map.current;
    if (!host || !el) return;
    const width = s.screen.offsetWidth, height = s.screen.offsetHeight;
    el.hidden = width <= host.clientWidth && height <= host.clientHeight;
    if (el.hidden) return;
    const x = Math.max(0, width - host.clientWidth), y = Math.max(0, height - host.clientHeight);
    host.scrollLeft = focus.current.x * x;
    host.scrollTop = focus.current.y * y;
    el.style.aspectRatio = String(Math.max(.65, Math.min(2, width / height)));
    el.style.setProperty("--view-w", Math.min(1, host.clientWidth / width) * 100 + "%");
    el.style.setProperty("--view-h", Math.min(1, host.clientHeight / height) * 100 + "%");
    el.style.setProperty("--view-x", (focus.current.x * x / width) * 100 + "%");
    el.style.setProperty("--view-y", (focus.current.y * y / height) * 100 + "%");
  }

  useLayoutEffect(() => {
    const host = s.screen.parentElement;
    if (hidden || !host) return;
    const observer = new ResizeObserver(update);
    observer.observe(host);
    observer.observe(s.screen);
    update();
    return () => observer.disconnect();
  }, [s, hidden, s.scaleMode, s.zoom]);

  function pan(e: PointerEvent<HTMLButtonElement>) {
    const host = s.screen.parentElement;
    if (!host || !e.currentTarget.hasPointerCapture(e.pointerId)) return;
    const r = e.currentTarget.getBoundingClientRect();
    const axis = (at: number, size: number, visible: number) =>
      visible >= size ? .5 : unit((at * size - visible / 2) / (size - visible));
    focus.current = {
      x: axis((e.clientX - r.left) / r.width, s.screen.offsetWidth, host.clientWidth),
      y: axis((e.clientY - r.top) / r.height, s.screen.offsetHeight, host.clientHeight),
    };
    update();
  }

  if (hidden) return null;
  return <button className="phone-viewport" ref={map} aria-label={t("scale.pan")}
    onPointerDown={e => {
      if (!e.isPrimary || e.button !== 0) return;
      e.preventDefault();
      e.currentTarget.setPointerCapture(e.pointerId);
      pan(e);
    }} onPointerMove={pan}
    onClick={e => {
      if (e.detail === 0) {
        focus.current = { x: .5, y: .5 };
        update();
      }
    }} />;
}

export function PhoneNavigation({ s, covered }: { s: RemoteSession; covered: boolean }) {
  const t = useT();
  const actions = navigation.filter(a => s.hostActions.includes(a));
  if (!actions.length) return null;
  return <nav className="phone-nav" inert={covered}>
    {actions.map(a => <button key={a} onClick={() => s.sendSystem(a)}>{t(`action.${a}`)}</button>)}
  </nav>;
}

// Reserve enough room for both the 46px orb (10px inset) and the 54px edge handle.
// Keep the user's dock position separate so it returns when the mouse moves away.
function placeHandle(area: HTMLElement, left: boolean, preferred: number, controls: Element[], map: HTMLElement | null) {
  const bounds = area.getBoundingClientRect();
  const height = 54, width = 56, gap = 8;
  const travel = bounds.height - height;
  if (travel <= 0) return;
  const rects = controls.map(control => control.getBoundingClientRect());
  if (map && !map.hidden) {
    // The minimized mouse can be parked in the map's normal bottom-left corner.
    const inset = 12;
    const occupied = rects.some(r => r.left < bounds.left + inset + map.offsetWidth + gap &&
      r.bottom > bounds.bottom - inset - map.offsetHeight - gap);
    map.classList.toggle("on-right", occupied);
    rects.push(map.getBoundingClientRect());
  }
  const blocked = rects.filter(r => left ? r.left < bounds.left + width + gap : r.right > bounds.right - width - gap)
    .map(r => ({ above: r.top - bounds.top - height - gap, below: r.bottom - bounds.top + gap }));
  const desired = preferred * travel;
  const candidates = [desired, ...blocked.flatMap(r => [r.above, r.below])];
  const top = candidates.filter(y => y >= 0 && y <= travel && blocked.every(r => y <= r.above || y >= r.below))
    .sort((a, b) => Math.abs(a - desired) - Math.abs(b - desired))[0];
  if (top === undefined || top === desired) area.style.removeProperty("--free-y");
  else area.style.setProperty("--free-y", String(top / travel));
}

// Relative position keeps the handle reachable after rotation and viewport changes.
function PhoneHandle({ open, hidden, setMenu, closeMenu, children }: {
  open: boolean;
  hidden: boolean;
  setMenu: (menu: SessionMenu) => void;
  closeMenu: () => void;
  children: ReactNode;
}) {
  const t = useT();
  const [position, setPosition] = useState({ left: 1, top: 0.35 });
  const [drag, setDrag] = useState<typeof position | null>(null);
  const [docked, setDocked] = useState(false);
  const [pressed, setPressed] = useState(false);
  const area = useRef<HTMLDivElement>(null);
  const contact = useRef<Drag | null>(null);
  const moved = useRef(false);
  const onLeft = position.left < 0.5;

  useLayoutEffect(() => {
    if (hidden || open || pressed) return;
    const el = area.current!;
    const stage = el.closest(".stage")!;
    let controls: Element[] = [];
    let map: HTMLElement | null = null;
    const update = () => placeHandle(el, onLeft, position.top, controls, map);
    const sizes = new ResizeObserver(update);
    const moves = new MutationObserver(update);
    const refresh = () => {
      childrenChanged.disconnect();
      childrenChanged.observe(stage, { childList: true });
      sizes.disconnect();
      moves.disconnect();
      sizes.observe(el);
      // React reuses the same wrapper when the mouse collapses and expands again.
      const surface = stage.querySelector(".vi-surface, .vi-restore-area");
      if (surface) childrenChanged.observe(surface, { childList: true });
      map = stage.querySelector(".phone-viewport");
      if (map) moves.observe(map, { attributes: true, attributeFilter: ["style", "hidden"] });
      controls = Array.from(stage.querySelectorAll(".vi-hotspot, .vi-floating-mouse, .vi-tools, .vi-mouse-extra, .vi-restore"));
      for (const control of controls) {
        sizes.observe(control);
        if (control.matches(".vi-floating-mouse, .vi-mouse-extra, .vi-restore")) {
          moves.observe(control, { attributes: true, attributeFilter: ["style"] });
        }
      }
      update();
    };
    // Only watch local controls. Video frames and cursor updates need no layout work.
    const childrenChanged = new MutationObserver(refresh);
    refresh();
    return () => {
      childrenChanged.disconnect();
      moves.disconnect();
      sizes.disconnect();
    };
  }, [hidden, open, pressed, onLeft, position.top]);

  useEffect(() => {
    if (hidden || open) setDocked(false);
    if (hidden || pressed) return;
    const timer = window.setTimeout(open ? closeMenu : () => setDocked(true), open ? 4800 : 3500);
    return () => clearTimeout(timer);
  }, [hidden, open, pressed, closeMenu]);

  useLayoutEffect(() => {
    const el = area.current!;
    let width = el.clientWidth, height = el.clientHeight;
    const reset = () => {
      contact.current = null;
      moved.current = true;
      setDrag(null);
      setPressed(false);
      if (open) closeMenu();
    };
    const observer = new ResizeObserver(() => {
      if (el.clientWidth === width && el.clientHeight === height) return;
      width = el.clientWidth;
      height = el.clientHeight;
      reset();
    });
    observer.observe(el);
    window.addEventListener("blur", reset);
    return () => {
      observer.disconnect();
      window.removeEventListener("blur", reset);
    };
  }, [open, closeMenu]);

  function start(e: PointerEvent<HTMLDivElement>) {
    if (e.button !== 0 || !e.isPrimary || contact.current || !area.current) return;
    moved.current = false;
    setPressed(true);
    // Capture on the button until a drag starts, so a tap still clicks its original action.
    const target = (e.target as Element).closest("button") ?? e.currentTarget;
    target.setPointerCapture(e.pointerId);
    contact.current = {
      id: e.pointerId, x: e.clientX, y: e.clientY, bounds: area.current.getBoundingClientRect(),
    };
  }
  function dragPoint(e: PointerEvent<HTMLDivElement>, bounds: DOMRect) {
    return {
      left: unit((e.clientX - bounds.left - 23) / Math.max(1, bounds.width - 46)),
      top: unit((e.clientY - bounds.top - 23) / Math.max(1, bounds.height - 46)),
    };
  }
  function move(e: PointerEvent<HTMLDivElement>) {
    const start = contact.current;
    if (start?.id !== e.pointerId) return;
    if (!moved.current) {
      if (Math.hypot(e.clientX - start.x, e.clientY - start.y) < 5) return;
      moved.current = true;
      e.currentTarget.setPointerCapture(e.pointerId);
      if (open) setMenu(null);
      setDocked(false);
    }
    setDrag(dragPoint(e, start.bounds));
  }
  function finish(e: PointerEvent<HTMLDivElement>) {
    if (contact.current?.id !== e.pointerId) return;
    if (e.type === "lostpointercapture" && moved.current && e.target !== e.currentTarget) return;
    if (moved.current && e.type === "pointerup") {
      const point = dragPoint(e, contact.current.bounds);
      setPosition({ left: Math.round(point.left), top: point.top });
    }
    contact.current = null;
    if (e.type !== "pointerup") moved.current = true;
    setPressed(false);
    setDrag(null);
  }

  const at = drag ?? position;
  return <div hidden={hidden}>
    {open && <div className="phone-dismiss" onClick={closeMenu} />}
    <div ref={area} className="phone-handle-area" data-left={onLeft} data-open={open}
      data-docked={docked && !open && !drag} data-dragging={!!drag}>
      <div className="phone-pill" style={{ "--x": at.left, "--y": at.top } as CSSProperties}
        onPointerDown={start} onPointerMove={move} onPointerUp={finish}
        onPointerCancel={finish} onLostPointerCapture={finish}
        onClickCapture={e => {
          if (moved.current && e.detail !== 0) e.stopPropagation();
        }}>
        <button type="button" className="phone-orb" aria-label={t("session.quickControls")} aria-expanded={open}
          onClick={() => open ? closeMenu() : setMenu("quick")}>
          <Logo size={open ? 34 : 32} />
        </button>
        {open && children}
      </div>
    </div>
  </div>;
}

type Props = {
  s: RemoteSession;
  title: string;
  path: string;
  menu: SessionMenu;
  hidden: boolean;
  setMenu: (menu: SessionMenu) => void;
  closeMenu: () => void;
  showToast: (text: string) => void;
  allowInput: boolean;
  mode: PointerMode;
  chooseMode: (mode: PointerMode) => void;
  keyboard: (ime: boolean) => void;
  toggleViewOnly: () => void;
  openExplorer: () => void;
  openTerminal: () => void;
  unlock: () => void;
  power: () => void;
  powerBusy: boolean;
  children: ReactNode;
};

export function PhoneSessionControls({
  s, title, path, menu, hidden, setMenu, closeMenu, showToast, allowInput, mode, chooseMode, keyboard,
  toggleViewOnly, openExplorer, openTerminal, unlock, power, powerBusy, children,
}: Props) {
  const t = useT();
  const multi = useStore(st => st.sessions.length > 1);
  const showStats = useStore(st => st.showStats);
  const sheet = useRef<HTMLElement>(null);
  const rotation = useRef<number | undefined>(undefined);
  const swipe = useRef<{ id: number; y: number } | null>(null);
  const mouseOn = mode === "mouse";
  const mouseLabel = t(mouseOn ? "virtual.exitMouse" : "virtual.mouse");
  const desktop = s.hostPlatform !== "android" && s.hostPlatform !== "ios";
  const audioLabel = t(s.audioEnabled ? "session.mute" : "session.unmute");
  const audioIcon = s.audioEnabled ? <IconVolume /> : <IconVolumeOff />;
  const toggleAudio = () => s.setAudioEnabled(!s.audioEnabled);

  useEffect(() => () => window.clearTimeout(rotation.current), []);

  function rotate() {
    closeMenu();
    const orientation = window.matchMedia("(orientation: portrait)");
    const before = orientation.matches;
    window.clearTimeout(rotation.current);
    if (api.kind === "desktop") void invoke("ios_rotate_session").catch(console.warn);
    rotation.current = window.setTimeout(() => {
      if (orientation.matches === before) showToast(t("session.rotateHint"));
    }, 1200);
  }

  function finishSwipe(e: PointerEvent<HTMLDivElement>) {
    const start = swipe.current;
    if (start?.id !== e.pointerId) return;
    swipe.current = null;
    sheet.current?.style.removeProperty("translate");
    if (e.type === "pointerup" && e.clientY - start.y > 50) closeMenu();
  }

  useLayoutEffect(() => {
    if (!menu) return;
    sheet.current?.focus({ preventScroll: true });
    const escape = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || e.isComposing) return;
      e.preventDefault();
      if (menu === "quick" || menu === "main") closeMenu();
      else setMenu("main");
    };
    window.addEventListener("keydown", escape);
    return () => window.removeEventListener("keydown", escape);
  }, [menu, closeMenu, setMenu]);

  async function unlockComputer() {
    const sid = s.sid;
    if (sid === null || s.unlockBusy) return;
    try {
      if (await s.requestUnlock(sid)) return;
    } catch {
      showToast(t("unlock.unavailable"));
    }
    if (sid === s.sid && s.canConfigureUnlock && s.hostLocked) unlock();
  }

  const stats = s.stats;
  const connection = [
    path, stats.rttMs != null && Math.round(stats.rttMs) + " ms",
    Math.round(stats.fps) + " fps", stats.width > 0 && `${stats.width}×${stats.height}`,
    s.encoder?.codec.toUpperCase(),
  ].filter(Boolean).join(" · ");

  const isNegotiatingDirect = !stats.direct &&
    (s.directDiag?.stage === "probing" || s.directDiag?.stage === "disco" || s.directDiag?.stage === "birthday");
  const hudSummary = [
    path,
    isNegotiatingDirect ? t("hud.retryingDirect") : null,
    stats.rttMs != null ? `${Math.round(stats.rttMs)}ms` : null,
    stats.fps > 0 ? `${Math.round(stats.fps)}fps` : null,
    stats.kbps > 0 ? `${(stats.kbps / 1000).toFixed(1)}M` : null,
  ].filter(Boolean).join(" · ");

  return <>
    {showStats && !hidden && !menu && hudSummary && <div className="phone-stats-hud" aria-hidden="true">
      <span className={`dot ${s.state}`} />
      <span>{hudSummary}</span>
    </div>}
    {!hidden && !menu && s.canConfigureUnlock && s.hostLocked && !s.notice && <div className="phone-unlock">
      <button type="button" disabled={s.unlockBusy} onClick={unlockComputer}>
        <IconKey size={17} />{t(s.unlockBusy ? "unlock.sending" : "unlock.computer")}
      </button>
      <button type="button" aria-label={t("unlock.title")} onClick={unlock}><IconSliders size={17} /></button>
    </div>}
    {s.viewOnly && !hidden && !menu && <span className="phone-view-only">
      <IconEye size={15} />{t("viewOnly.enter")}
    </span>}
    <PhoneHandle open={menu === "quick"} hidden={hidden || (menu !== null && menu !== "quick")}
      setMenu={setMenu} closeMenu={closeMenu}>
      {allowInput && <>
        <button aria-label={t("virtual.keyboard")} onClick={() => keyboard(false)}><IconKeyboard /></button>
        <button aria-label={mouseLabel} aria-pressed={mouseOn} onClick={() => chooseMode("mouse")}><IconMouse /></button>
      </>}
      <button aria-label={audioLabel} aria-pressed={s.audioEnabled} onClick={toggleAudio}>{audioIcon}</button>
      {allowInput && <button aria-label={t("session.filesAndClipboard")} onClick={() => setMenu("clipboard")}>
        <IconFileText />
      </button>}
      <button aria-label={t("session.moreControls")} onClick={() => setMenu("main")}><IconSliders /></button>
    </PhoneHandle>
    {menu && menu !== "quick" && <div className="phone-scrim" onClick={e => {
      if (e.target === e.currentTarget) closeMenu();
    }}>
      <section className="phone-sheet" role="dialog" aria-modal="true" aria-label={t(pageTitles[menu])}
        ref={sheet} tabIndex={-1} data-page={menu}>
        <div className="phone-grip" aria-hidden="true" onPointerDown={e => {
          if (!e.isPrimary || e.button !== 0) return;
          e.currentTarget.setPointerCapture(e.pointerId);
          swipe.current = { id: e.pointerId, y: e.clientY };
        }} onPointerMove={e => {
          const start = swipe.current;
          if (start?.id === e.pointerId && sheet.current) {
            sheet.current.style.translate = `0 ${Math.max(0, e.clientY - start.y)}px`;
          }
        }} onPointerUp={finishSwipe} onPointerCancel={finishSwipe} onLostPointerCapture={finishSwipe} />
        <header>
          {menu === "main" ? <button className="phone-peer" onClick={() => setMenu("hud")}
            aria-label={t("session.connectionInfo")}>
            <span className="phone-peer-icon"><IconMonitor size={22} /></span>
            <span>
              <strong className="ellipsis">{title}</strong>
              <small>{connection}</small>
            </span>
            <IconInfo size={17} />
          </button> : <>
            <button className="phone-back" aria-label={t("action.back")} onClick={() => setMenu("main")}>
              <IconChevron size={21} />
            </button>
            <strong>{t(pageTitles[menu])}</strong>
          </>}
          <button aria-label={t("common.close")} onClick={closeMenu}><IconClose size={21} /></button>
        </header>
        <div className="phone-page" key={menu}>
          {menu === "main" ? <>
            <div className="phone-actions phone-primary">
              {allowInput && <>
                <button onClick={() => keyboard(false)}><IconKeyboard />{t("virtual.keyboard")}</button>
                <button aria-pressed={mouseOn} onClick={() => chooseMode("mouse")}><IconMouse />{mouseLabel}</button>
                <button onClick={() => keyboard(true)}><IconPencil />{t("virtual.ime")}</button>
              </>}
              <button aria-pressed={s.audioEnabled} onClick={toggleAudio}>{audioIcon}{audioLabel}</button>
              <button onClick={rotate}><IconRotatePhone />{t("session.rotate")}</button>
              <button className="phone-danger" onClick={() => setMenu("disconnect")}><IconDisconnect />{t("session.disconnect")}</button>
            </div>
            <div className="phone-actions">
              <button onClick={() => setMenu("quality")}><IconSliders />{t("session.quality")}</button>
              {allowInput && <button onClick={() => setMenu("clipboard")}><IconClipboard />{t("session.filesAndClipboard")}</button>}
              {allowInput && <button onClick={() => setMenu("input")}><IconPointer />{t("virtual.mode")}</button>}
              <button onClick={() => setMenu("scale")}><IconFit />{t("scale.title")}</button>
              <button onClick={() => setMenu("audio")}><IconHeadphones />{t("session.sound")}</button>
              {allowInput && <button onClick={() => setMenu("keys")}><IconBolt />{t("virtual.shortcuts")}</button>}
              <button onClick={store.newTab}><IconShrink />{t("session.suspend")}</button>
              {allowInput && desktop && <>
                <button onClick={openExplorer}><IconFolder />{t("explorer.title")}</button>
                <button onClick={openTerminal}><IconTerminal />{t("terminal.title")}</button>
              </>}
              {(s.displays.length > 1 || s.extendState !== null) &&
                <button onClick={() => setMenu("display")}><IconMonitor />{t("session.switchDisplay")}</button>}
              {s.hostPlatform !== "ios" && <button aria-pressed={s.viewOnly} onClick={toggleViewOnly}>
                <IconEye />{t("viewOnly.enter")}
              </button>}
              {s.privacyState !== null && <button onClick={() => setMenu("privacy")}><IconShield />{t("session.privacy")}</button>}
              {allowInput && s.canConfigureUnlock &&
                <button onClick={unlock}><IconKey />{t("unlock.title")}</button>}
              {allowInput && s.supportsPower && <button disabled={powerBusy} onClick={power}><IconPower />{t("power.menu")}</button>}
              <button aria-pressed={showStats} onClick={() => store.setShowStats(!showStats)}>
                <IconInfo />{t("session.showStats")}
              </button>
              {multi && <button onClick={() => setMenu("sessions")}><IconGrid />{t("session.switchSession")}</button>}
            </div>
          </> : menu === "input" && allowInput ? <>
            <div className="phone-modes" role="group" aria-label={t("virtual.mode")}>
              <button aria-pressed={mode === "trackpad"} onClick={() => chooseMode("trackpad")}>{t("virtual.trackpad")}</button>
              <button aria-pressed={mode === "touch"} onClick={() => chooseMode("touch")}>{t("virtual.touch")}</button>
              <button aria-pressed={mouseOn} onClick={() => chooseMode("mouse")}>{mouseLabel}</button>
            </div>
            {desktop && <button className="dd-item" onClick={() => setMenu("mouse")}>
              <IconMouse />{t("session.externalMouse")}<IconArrowRight />
            </button>}
          </> : menu === "disconnect" ? <p>{t("session.disconnectPrompt", { name: title })}</p> : children}
        </div>
        {menu === "disconnect" && <footer>
          <button onClick={closeMenu}>{t("confirm.cancel")}</button>
          <button className="phone-danger" onClick={() => closeTab(s.id)}>{t("session.disconnect")}</button>
        </footer>}
      </section>
    </div>}
  </>;
}
