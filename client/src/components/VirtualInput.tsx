import { useEffect, useLayoutEffect, useRef, useState, type KeyboardEvent, type PointerEvent } from "react";
import { type MsgKey, useT } from "../lib/i18n";
import { IOS } from "../lib/ios";
import type { RemoteSession } from "../lib/session";
import { store, useStore } from "../lib/store";
import { clampFloatingPosition, keyboardRows, keyLabel, keyStroke, modifiers, mouseAxis, toggleModifier,
  VirtualPad, wheelStep, type FloatingPosition, type Modifiers } from "../lib/virtualInput";
import { IconChevron, IconClose, IconKeyboard, IconLock, IconMouse, IconPointer, IconSliders } from "./Icons";
import "./VirtualInput.css";

export type PointerMode = "touch" | "trackpad" | "mouse";
type Props = {
  session: RemoteSession;
  sid: number;
  combos: { label: MsgKey; keys: string[] }[];
};
type Page = keyof typeof keyboardRows | "shortcuts";
const pages: Page[] = ["letters", "symbols", "functions", "numpad", "shortcuts"];

export function TextFocusOptions() {
  const t = useT();
  const saved = useStore(s => s.autoKeyboard);
  // The desktop already forwards physical keys with the panel closed.
  // 桌面端默认（"system"）改为“电脑输入法直输”：不弹出外置输入框，本机输入法上屏的文字直接发给远端。
  const selected = saved === "system" ? (IOS ? "compose" : "ime") : !IOS && saved === "off" ? "direct" : saved;
  const choices = [
    ["direct", "virtual.directInput"],
    ["ime", "virtual.imeDirect"],
    ["compose", "virtual.composeInput"],
    ["virtual", "virtual.keyboard"],
    ["off", "virtual.autoOff"],
  ] as const;
  return <div className="vi-auto">
    <span>{t("virtual.autoKeyboard")}</span>
    <div role="group" aria-label={t("virtual.autoKeyboard")}>
      {choices.map(([mode, label]) => (IOS ? mode !== "off" && mode !== "ime" : true) &&
        <button type="button" key={mode} aria-pressed={selected === mode}
          onClick={() => store.setAutoKeyboard(mode)}>{t(label)}</button>)}
    </div>
  </div>;
}

export function VirtualKeyboard({ session, sid, combos, startWithIme, direct, bare, focusTick, onClose }: Props & {
  startWithIme: boolean;
  direct: boolean;
  /** 只显示隐藏的输入法输入框（电脑输入法直输），不显示键盘面板 */
  bare?: boolean;
  focusTick?: number;
  onClose: () => void;
}) {
  const t = useT();
  const [ime, setIme] = useState(startWithIme);
  const input = useRef<HTMLTextAreaElement>(null);
  if (bare) {
    return <DirectIme session={session} sid={sid} input={input} focusTick={focusTick} onClose={onClose} />;
  }
  return (
    <section className="vi" aria-label={t("virtual.keyboard")}
      onKeyDown={e => {
        if (e.key === "Escape" && !e.nativeEvent.isComposing) { e.preventDefault(); onClose(); }
      }} onContextMenu={e => { if (!(e.target instanceof HTMLTextAreaElement)) e.preventDefault(); }}>
      <div className="vi-inner">
        <div className="vi-header">
          <div className="vi-input-mode">
            <button type="button" aria-pressed={!ime} onClick={() => setIme(false)}>
              <IconKeyboard size={16} />{t("virtual.keyboard")}
            </button>
            <button type="button" aria-pressed={ime} onClick={() => { setIme(true); input.current?.focus(); }}>
              {t("virtual.ime")}
            </button>
          </div>
          <button type="button" className="vi-close" aria-label={t("common.close")} onClick={onClose}>
            <IconClose size={17} />
          </button>
        </div>
        {direct && ime
          ? <DirectIme session={session} sid={sid} input={input} onClose={onClose} />
          : <Keyboard session={session} sid={sid} combos={combos} ime={ime} input={input} />}
      </div>
    </section>
  );
}

// A single placeholder lets the iOS keyboard send Backspace even when there
// is no local draft. Only committed input is forwarded, never IME candidates.
const imeAnchor = "\u200B";
function DirectIme({ session, sid, input, focusTick = 0, onClose }: Pick<Props, "session" | "sid"> & {
  input: React.RefObject<HTMLTextAreaElement | null>;
  focusTick?: number;
  onClose?: () => void;
}) {
  const t = useT();
  const composing = useRef(false);
  const reset = (field: HTMLTextAreaElement) => {
    field.value = imeAnchor;
    field.setSelectionRange(1, 1);
  };
  useLayoutEffect(() => {
    const field = input.current;
    if (field) {
      field.focus({ preventScroll: true });
      reset(field);
    }
  }, [input, focusTick]);
  const commit = (field: HTMLTextAreaElement) => {
    if (composing.current || input.current !== field) return;
    const value = field.value;
    reset(field);
    if (document.hidden || document.activeElement !== field ||
        session.sid !== sid || session.state !== "live" || session.viewOnly) return;
    const text = value.startsWith(imeAnchor) ? value.slice(1) : value;
    if (!value) session.sendCombo(["Backspace"]);
    else if (text === "\n") session.sendCombo(["Enter"]);
    else if (text) session.sendText(text);
  };
  return <textarea ref={input} className="vi-direct-ime" aria-label={t("virtual.directInput")}
    autoCapitalize="none" autoCorrect="off" autoComplete="off" spellCheck={false}
    onKeyDown={event => {
      if (event.key === "Escape" && !event.nativeEvent.isComposing) { event.preventDefault(); onClose?.(); }
    }}
    onCompositionStart={() => { composing.current = true; }}
    onCompositionEnd={event => {
      composing.current = false;
      const field = event.currentTarget;
      // WebKit can dispatch the final input on either side of compositionend.
      queueMicrotask(() => commit(field));
    }}
    onInput={event => {
      if (!(event.nativeEvent as InputEvent).isComposing) commit(event.currentTarget);
    }} />;
}

function Keyboard({ session, sid, combos, ime, input }: Props & {
  ime: boolean;
  input: React.RefObject<HTMLTextAreaElement | null>;
}) {
  const t = useT();
  const [page, setPage] = useState<Page>("letters");
  const [mods, setMods] = useState<Modifiers>({});
  const [text, setText] = useState("");
  const shift = !!(mods.ShiftLeft || mods.ShiftRight);
  const active = Object.keys(mods);
  const nativeShot = session.hostActions.includes("screenshot");
  const shot = combos.find(c => c.label === "combo.snip" || c.label === "combo.macRegion" || c.label === "combo.printScreen");
  function screenshot() {
    if (!current()) return;
    setMods({});
    if (nativeShot) session.sendSystem("screenshot");
    else if (shot) session.sendCombo(shot.keys);
  }
  const current = () => session.sid === sid && session.state === "live" && !session.viewOnly;
  useLayoutEffect(() => {
    if (ime) {
      setMods({});
      input.current?.focus({ preventScroll: true });
    }
  }, [ime, input]);
  useEffect(() => {
    const reset = () => setMods({});
    window.addEventListener("blur", reset);
    document.addEventListener("visibilitychange", reset);
    return () => {
      window.removeEventListener("blur", reset);
      document.removeEventListener("visibilitychange", reset);
    };
  }, []);
  const key = (code: string) => {
    const modifier = /^(Control|Meta|Alt|Shift)(Left|Right)$/.test(code);
    const label = keyLabel(code, shift, session.hostPlatform);
    return <button type="button" key={code} data-code={code} title={code}
      className={"vi-key" + (modifier || code.length > 6 && !code.startsWith("Numpad") ? " vi-special" : "")}
      aria-pressed={modifier ? !!mods[code] : undefined} data-state={mods[code]}
      onClick={() => {
        if (!current()) return;
        if (modifier) { setMods(toggleModifier(mods, code)); return; }
        const stroke = keyStroke(mods, code);
        session.sendCombo(stroke.codes);
        setMods(stroke.next);
      }}>
      {label}{mods[code] === "locked" && <IconLock size={11} />}
    </button>;
  };
  if (ime) {
    return <form className="vi-text" onSubmit={e => {
      e.preventDefault();
      if (current() && text) { session.sendText(text); setText(""); }
      input.current?.focus({ preventScroll: true });
    }}>
      <textarea ref={input} placeholder={t("session.typeText")} aria-label={t("session.typeText")}
        autoComplete="off" autoCorrect="off" spellCheck={false} maxLength={4096}
        value={text} onChange={e => setText(e.target.value)} />
      <button type="submit" disabled={!text}>{t("session.sendText")}</button>
    </form>;
  }
  return <>
    <div className="vi-tabs" role="group" aria-label={t("virtual.keyboard")}>
      {pages.map(p => <button type="button" key={p} aria-pressed={page === p} onClick={() => {
        if (p === "shortcuts") setMods({});
        setPage(p);
      }}>{t(("virtual." + p) as MsgKey)}</button>)}
      {(nativeShot || shot) && <button type="button" className="vi-shot"
        title={shot && !nativeShot ? t(shot.label) : t("action.screenshot")}
        onClick={screenshot}>{t("virtual.shot")}</button>}
    </div>
    {page === "shortcuts" ? (
      <div className="vi-combos">
        {session.hostActions.map(a => <button type="button" key={a}
          onClick={() => { if (current()) session.sendSystem(a); }}>{t(("action." + a) as MsgKey)}</button>)}
        {combos.map(c => <button type="button" key={c.label}
          onClick={() => { if (current()) session.sendCombo(c.keys); }}>{t(c.label)}</button>)}
      </div>
    ) : (
      <div className={"vi-keys vi-" + page}>
        <div className="vi-row vi-mods">
          {modifiers.map(key)}
          {active.length > 0 ? <>
            <button type="button" className="vi-commit" onClick={() => {
              if (current()) session.sendCombo(active);
              setMods({});
            }}>{t("virtual.send")}</button>
            <button type="button" onClick={() => setMods({})}>{t("virtual.clear")}</button>
          </> : <small>{t("virtual.modHint")}</small>}
        </div>
        {keyboardRows[page].map((row, i) => <div key={i} className="vi-row">{row.map(key)}</div>)}
      </div>
    )}
  </>;
}

type HeldButton = "left" | "middle" | "right";
type ButtonContact = { button: HeldButton; x: number; y: number; moved: boolean; locked: boolean };

export function VirtualPointer({ session, sid, mode, paused, collapsed, onCollapse }: Pick<Props, "session" | "sid"> & {
  mode: Exclude<PointerMode, "touch">;
  paused: boolean;
  collapsed: boolean;
  onCollapse: (next: boolean) => void;
}) {
  const t = useT();
  const mouse = mode === "mouse";
  const surface = useRef<HTMLDivElement>(null);
  const device = useRef<HTMLDivElement>(null);
  const options = useRef<HTMLDivElement>(null);
  const cursor = useRef({ x: 0.5, y: 0.5 });
  const pan = useRef({ x: 0, y: 0 });
  const shell = useRef({ left: 0, top: 0 });
  const dockPosition = useRef<FloatingPosition | null>(null);
  const held = useRef(new Map<number, ButtonContact>());
  const [dragLocked, setDragLocked] = useState(false);
  const [optionsOpen, setOptionsOpen] = useState(false);
  const [speed, setSpeed] = useState(1);
  const [pad] = useState(() => new VirtualPad(events => {
    // Synchronize the hotspot on press even when this is the first action after connecting.
    const needsPoint = mouse && events.some(e => e.type === "wheel" || (e.type === "mouseButton" && e.down));
    const point = needsPoint ? position() : null;
    if (needsPoint && !point) return;
    session.sendVirtualPointer(sid, point ? [{ type: "mouseMove", ...point }, ...events] : events);
  }));

  function position(frame = session.screen.getBoundingClientRect()) {
    const stage = surface.current;
    const body = device.current;
    if (!stage || !body) return;
    // Keep unprojected travel so small moves can still cross a display gap.
    const target = session.virtualTarget(cursor.current.x, cursor.current.y, frame);
    if (!target) return;
    const bounds = stage.getBoundingClientRect();
    const width = body.offsetWidth;
    const height = body.offsetHeight;
    const gap = Math.round(width * .23);
    const x = mouseAxis(frame.left - bounds.left - pan.current.x, frame.width, target.hotspot.x, bounds.width, gap + width + 36);
    const y = mouseAxis(frame.top - bounds.top - pan.current.y, frame.height, target.hotspot.y, bounds.height, height);
    if (pan.current.x !== x.pan || pan.current.y !== y.pan) {
      pan.current = { x: x.pan, y: y.pan };
      session.screen.style.translate = `${x.pan}px ${y.pan}px`;
    }
    shell.current = { left: x.hotspot + gap, top: y.hotspot };
    body.style.setProperty("--vi-gap-x", `${gap}px`);
    body.style.transform = `translate3d(${shell.current.left}px, ${shell.current.top}px, 0)`;
    const extra = options.current;
    if (extra) {
      const below = y.hotspot + height + 4;
      const top = below + extra.offsetHeight < bounds.height ? below : y.hotspot - extra.offsetHeight - 4;
      const next = clampFloatingPosition({ left: shell.current.left, top },
        bounds.width, bounds.height, extra.offsetWidth, extra.offsetHeight);
      extra.style.transform = `translate(${next.left}px, ${next.top}px)`;
    }
    return target.point;
  }

  function move(dx: number, dy: number) {
    const frame = session.screen.getBoundingClientRect();
    if (!frame.width || !frame.height || !device.current) return;
    const x = Math.min(1, Math.max(0, cursor.current.x + dx / frame.width));
    const y = Math.min(1, Math.max(0, cursor.current.y + dy / frame.height));
    if (x === cursor.current.x && y === cursor.current.y) return;
    cursor.current = { x, y };
    const point = position(frame);
    if (point) session.sendVirtualPointer(sid, [{ type: "mouseMove", ...point }]);
  }

  function cancel() {
    pad.cancel();
    held.current.clear();
    setDragLocked(false);
  }

  // Opening a sheet pauses gestures. Only changing modes should renegotiate the remote cursor.
  useLayoutEffect(() => {
    if (mouse) return;
    session.setVirtualCursor(sid, true);
    return () => session.setVirtualCursor(sid, false);
  }, [session, sid, mouse]);

  useLayoutEffect(() => {
    if (paused) {
      setOptionsOpen(false);
      return;
    }
    const stage = surface.current;
    if (!stage) return;
    const body = device.current;
    const host = session.screen.parentElement;
    const syncPosition = () => position();
    const observer = new ResizeObserver(syncPosition);
    if (body) {
      pad.speed = speed;
      pad.travel = move;
      position();
      observer.observe(stage);
      observer.observe(session.screen);
      observer.observe(body);
      host?.addEventListener("scroll", syncPosition);
    }
    window.addEventListener("blur", cancel);
    document.addEventListener("visibilitychange", cancel);
    return () => {
      observer.disconnect();
      host?.removeEventListener("scroll", syncPosition);
      window.removeEventListener("blur", cancel);
      document.removeEventListener("visibilitychange", cancel);
      cancel();
      pad.travel = undefined;
      if (body) {
        session.screen.style.translate = "";
        pan.current = { x: 0, y: 0 };
      }
    };
  }, [session, sid, pad, paused, collapsed]);

  useLayoutEffect(() => {
    if (optionsOpen) position();
  }, [optionsOpen]);

  const padHandlers = (moveOnly: boolean) => ({
    onPointerDown: (event: PointerEvent<HTMLElement>) => {
      if (event.button !== 0) return;
      event.preventDefault();
      session.focus();
      event.currentTarget.setPointerCapture(event.pointerId);
      pad.start(event.pointerId, event.clientX, event.clientY, event.timeStamp, moveOnly);
    },
    onPointerMove: (event: PointerEvent<HTMLElement>) => {
      pad.move(event.pointerId, event.clientX, event.clientY);
    },
    onPointerUp: (event: PointerEvent<HTMLElement>) => {
      event.preventDefault();
      pad.finishAt(event.pointerId, event.clientX, event.clientY, event.timeStamp);
    },
    onPointerCancel: cancel,
    onLostPointerCapture: (event: PointerEvent<HTMLElement>) => {
      if (pad.active(event.pointerId)) cancel();
    },
  });

  function buttonMove(event: PointerEvent<HTMLButtonElement>) {
    const contact = held.current.get(event.pointerId);
    if (!contact) return;
    const dx = event.clientX - contact.x;
    const dy = event.clientY - contact.y;
    if (!contact.moved && Math.hypot(dx, dy) < 2) return;
    contact.moved = true;
    contact.x = event.clientX;
    contact.y = event.clientY;
    move(dx * pad.speed, dy * pad.speed);
  }

  function release(event: PointerEvent<HTMLButtonElement>) {
    const contact = held.current.get(event.pointerId);
    if (!contact) return;
    if (event.type === "pointerup") buttonMove(event);
    held.current.delete(event.pointerId);
    if (!contact.locked) pad.press(contact.button, false);
  }

  const buttonZone = (button: HeldButton) => ({
    title: t(`virtual.${button}`),
    "aria-label": t(`virtual.${button}`),
    onPointerDown: (event: PointerEvent<HTMLButtonElement>) => {
      if (event.button !== 0 || [...held.current.values()].some(c => c.button === button)) return;
      event.preventDefault();
      session.focus();
      event.currentTarget.setPointerCapture(event.pointerId);
      const locked = button === "left" && dragLocked;
      held.current.set(event.pointerId, { button, x: event.clientX, y: event.clientY, moved: false, locked });
      if (!locked) pad.press(button, true);
    },
    onPointerMove: buttonMove,
    onPointerUp: release,
    onPointerCancel: release,
    onLostPointerCapture: release,
    onClick: (event: React.MouseEvent<HTMLButtonElement>) => {
      if (event.detail === 0) pad.click(button);
    },
  });

  function nudge(event: KeyboardEvent<HTMLElement>) {
    const d = event.shiftKey ? 16 : 1;
    const arrow = { ArrowLeft: [-d, 0], ArrowRight: [d, 0], ArrowUp: [0, -d], ArrowDown: [0, d] };
    if (!Object.hasOwn(arrow, event.key)) return;
    event.preventDefault();
    const [dx, dy] = arrow[event.key as keyof typeof arrow];
    move(dx, dy);
  }

  if (paused) return null;
  if (mouse && collapsed) {
    return <div className="vi-restore-area"><CollapsedMouse position={dockPosition.current ?? shell.current}
      onMove={next => { dockPosition.current = next; }}
      onExpand={() => onCollapse(false)} /></div>;
  }
  return (
    <div className="vi-surface" ref={surface}
      onContextMenu={event => event.preventDefault()}
      onKeyDown={e => {
        if (e.key === "Escape" && mouse) {
          if (optionsOpen) setOptionsOpen(false);
          else onCollapse(true);
        }
      }}>
      <div className="vi-pad-surface" {...padHandlers(false)} aria-label={t("virtual.trackpad")} />
      {mouse && <>
        <div className="vi-floating-mouse" ref={device} role="group" aria-label={t("virtual.mouse")}>
          <span className="vi-hotspot" aria-hidden="true" />
          <div className="vi-mouse-device">
            <button type="button" className="vi-mouse-button vi-mouse-left" aria-pressed={dragLocked}
              {...buttonZone("left")} />
            <button type="button" className="vi-mouse-button vi-mouse-right" {...buttonZone("right")} />
            <div className="vi-trackpad" role="group" tabIndex={0} aria-label={t("virtual.dragPanel")}
              title={t("virtual.dragPanel")} {...padHandlers(true)} onKeyDown={nudge} />
            <button type="button" className="vi-middle" {...buttonZone("middle")}>＝</button>
            <Wheel pad={pad} />
          </div>
          <div className="vi-tools">
            <button type="button" title={t("virtual.collapse")} aria-label={t("virtual.collapse")}
              onClick={() => { setOptionsOpen(false); onCollapse(true); }}><IconClose size={17} /></button>
            <button type="button" title={t("virtual.options")} aria-label={t("virtual.options")}
              aria-expanded={optionsOpen} onClick={() => setOptionsOpen(open => !open)}><IconSliders size={16} /></button>
            {dragLocked && <button type="button" title={t("virtual.drop")} aria-label={t("virtual.drop")}
              onClick={() => { pad.press("left", false); setDragLocked(false); }}><IconLock size={16} /></button>}
          </div>
        </div>
        {optionsOpen && <div ref={options} className="vi-mouse-extra">
          <div className="vi-mouse-shortcuts">
            <button type="button" aria-pressed={dragLocked}
              onClick={() => {
                pad.press("left", !dragLocked);
                setDragLocked(!dragLocked);
                setOptionsOpen(false);
              }}>
              <IconPointer size={14} />{t(dragLocked ? "virtual.drop" : "virtual.drag")}
            </button>
            <button type="button" onClick={() => pad.click("back")}>{t("virtual.back")}</button>
            <button type="button" onClick={() => pad.click("forward")}>{t("virtual.forward")}</button>
          </div>
          <label>{t("virtual.speed")}
            <input type="range" min={0.5} max={4} step={0.25} value={speed}
              onChange={event => { pad.speed = event.target.valueAsNumber; setSpeed(pad.speed); }} />
            <output>{speed}×</output>
          </label>
          <small>{t("virtual.padHint")}</small>
        </div>}
      </>}
    </div>
  );
}

function CollapsedMouse({ position, onMove, onExpand }: {
  position: FloatingPosition;
  onMove: (position: FloatingPosition) => void;
  onExpand: () => void;
}) {
  const t = useT();
  const contact = useRef<{ id: number; x: number; y: number; left: number; top: number } | null>(null);
  const suppressClick = useRef(false);

  function cancel() {
    if (contact.current) suppressClick.current = true;
    contact.current = null;
  }
  useLayoutEffect(() => {
    window.addEventListener("blur", cancel);
    document.addEventListener("visibilitychange", cancel);
    return () => {
      window.removeEventListener("blur", cancel);
      document.removeEventListener("visibilitychange", cancel);
    };
  }, []);

  function move(event: PointerEvent<HTMLButtonElement>) {
    const start = contact.current;
    const node = event.currentTarget;
    const stage = node.parentElement;
    if (!start || start.id !== event.pointerId || !stage) return;
    const dx = event.clientX - start.x;
    const dy = event.clientY - start.y;
    if (!suppressClick.current && Math.hypot(dx, dy) < 6) return;
    suppressClick.current = true;
    const next = clampFloatingPosition({ left: start.left + dx, top: start.top + dy },
      stage.clientWidth, stage.clientHeight, node.offsetWidth, node.offsetHeight, 6);
    node.style.setProperty("--vi-left", next.left + "px");
    node.style.setProperty("--vi-top", next.top + "px");
    onMove(next);
  }

  return <button className="vi-restore" type="button" title={t("virtual.moveDock")} aria-label={t("virtual.expand")}
    style={{ "--vi-left": `${position.left}px`, "--vi-top": `${position.top}px` } as React.CSSProperties}
    onContextMenu={event => event.preventDefault()}
    onPointerDown={event => {
      event.preventDefault();
      if (event.button !== 0 || !event.isPrimary || contact.current) {
        cancel();
        suppressClick.current = true;
        return;
      }
      const node = event.currentTarget;
      node.setPointerCapture(event.pointerId);
      suppressClick.current = false;
      contact.current = { id: event.pointerId, x: event.clientX, y: event.clientY, left: node.offsetLeft, top: node.offsetTop };
    }}
    onPointerMove={move}
    onPointerUp={event => {
      if (contact.current?.id !== event.pointerId) return;
      move(event);
      contact.current = null;
    }}
    onPointerCancel={cancel}
    onLostPointerCapture={event => {
      if (contact.current?.id === event.pointerId) cancel();
    }}
    onClick={event => {
      if (event.detail === 0 || !suppressClick.current) onExpand();
    }}>
    <IconMouse size={23} />
  </button>;
}

function Wheel({ pad }: { pad: VirtualPad }) {
  const t = useT();
  const active = useRef<{ id: number; x: number; y: number; time: number; up: boolean; moved: boolean } | null>(null);
  const [stick, setStick] = useState<{ x: number; y: number } | null>(null);
  const repeating = useRef<{ dx: number; dy: number; timer: number } | null>(null);
  const send = (dx: number, dy: number) => pad.send([{ type: "wheel", dx, dy }]);

  function stop() {
    if (repeating.current) window.clearInterval(repeating.current.timer);
    repeating.current = null;
  }
  function cancel() {
    active.current = null;
    stop();
    setStick(null);
  }
  useLayoutEffect(() => {
    window.addEventListener("blur", cancel);
    document.addEventListener("visibilitychange", cancel);
    return () => {
      window.removeEventListener("blur", cancel);
      document.removeEventListener("visibilitychange", cancel);
      stop();
    };
  }, []);

  return <>
    <button type="button" className="vi-wheel" aria-label={t("virtual.wheel")} title={t("virtual.wheel")}
      onPointerDown={event => {
        if (event.button !== 0 || active.current) return;
        event.preventDefault();
        event.currentTarget.setPointerCapture(event.pointerId);
        const box = event.currentTarget.getBoundingClientRect();
        active.current = { id: event.pointerId, x: event.clientX, y: event.clientY, time: event.timeStamp,
          up: event.clientY < box.top + box.height / 2, moved: false };
        setStick({ x: 0, y: 0 });
      }}
      onPointerMove={event => {
        const start = active.current;
        if (!start || start.id !== event.pointerId) return;
        const x = event.clientX - start.x;
        const y = event.clientY - start.y;
        const { dx, dy } = wheelStep(x, y);
        setStick({ x: dx ? x : 0, y: dy ? y : 0 });
        if (dx === repeating.current?.dx && dy === repeating.current.dy) return;
        stop();
        if (!dx && !dy) return;
        start.moved = true;
        send(dx, dy);
        repeating.current = { dx, dy, timer: window.setInterval(() => send(dx, dy), 110) };
      }}
      onPointerUp={event => {
        const start = active.current;
        if (!start || start.id !== event.pointerId) return;
        if (!start.moved) {
          const { dx, dy } = wheelStep(event.clientX - start.x, event.clientY - start.y);
          if (dx || dy) send(dx, dy);
          else if (event.timeStamp - start.time <= 300) send(0, start.up ? 120 : -120);
        }
        cancel();
      }}
      onLostPointerCapture={cancel}
      onPointerCancel={cancel}
      onKeyDown={event => {
        if (!event.key.startsWith("Arrow")) return;
        event.preventDefault();
        send(event.key === "ArrowLeft" ? -120 : event.key === "ArrowRight" ? 120 : 0,
          event.key === "ArrowDown" ? -120 : event.key === "ArrowUp" ? 120 : 0);
      }}
      onClick={event => { if (event.detail === 0) send(0, -120); }}>
      <IconChevron /><IconChevron />
    </button>
    {stick && <div className="vi-cross" aria-hidden="true">
      <div className="vi-cross-track" />
      <IconChevron /><IconChevron /><IconChevron /><IconChevron />
      <i style={{ transform: `translate(clamp(-85%, ${stick.x}px, 85%), clamp(-85%, ${stick.y}px, 85%))` }} />
    </div>}
  </>;
}
