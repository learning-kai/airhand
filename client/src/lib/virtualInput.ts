import type { InputEvent, MouseButton } from "./api.ts";

export const keyboardRows = {
  letters: [
    Array.from("1234567890", n => "Digit" + n),
    Array.from("QWERTYUIOP", c => "Key" + c),
    [...Array.from("ASDFGHJKL", c => "Key" + c), "Enter"],
    ["ShiftLeft", ...Array.from("ZXCVBNM", c => "Key" + c), "Backspace"],
    ["Escape", "Tab", "CapsLock", "Space", "Comma", "Period", "ArrowLeft", "ArrowRight"],
  ],
  symbols: [
    ["Backquote", "Minus", "Equal", "BracketLeft", "BracketRight", "Backslash"],
    ["Semicolon", "Quote", "Comma", "Period", "Slash", "IntlBackslash"],
    ["ShiftRight", "ControlRight", "AltRight", "MetaRight", "ContextMenu"],
    ["Tab", "Space", "Enter", "Backspace"],
  ],
  functions: [
    Array.from({ length: 6 }, (_, i) => "F" + (i + 1)),
    Array.from({ length: 6 }, (_, i) => "F" + (i + 7)),
    ["Escape", "PrintScreen", "ScrollLock", "Pause", "Insert", "Delete"],
    ["Home", "PageUp", "ArrowUp", "PageDown", "End"],
    ["Tab", "ArrowLeft", "ArrowDown", "ArrowRight", "Enter"],
  ],
  numpad: [
    ["NumLock", "NumpadDivide", "NumpadMultiply", "NumpadSubtract"],
    ["Numpad7", "Numpad8", "Numpad9", "NumpadAdd"],
    ["Numpad4", "Numpad5", "Numpad6", "NumpadEqual"],
    ["Numpad1", "Numpad2", "Numpad3", "Backspace"],
    ["Numpad0", "NumpadDecimal", "NumpadComma", "NumpadEnter"],
  ],
};
export const modifiers = ["ControlLeft", "AltLeft", "ShiftLeft", "MetaLeft"];
export type Modifiers = Record<string, "once" | "locked">;

export function toggleModifier(previous: Modifiers, key: string): Modifiers {
  const next = { ...previous };
  if (previous[key] === "locked") delete next[key];
  else next[key] = previous[key] ? "locked" : "once";
  return next;
}

export function keyStroke(previous: Modifiers, key: string) {
  const next: Modifiers = {};
  for (const [code, mode] of Object.entries(previous)) if (mode === "locked") next[code] = mode;
  return { codes: [...Object.keys(previous), key], next };
}

const labels: Record<string, string> = {
  Escape: "Esc", CapsLock: "Caps", Backspace: "⌫", Enter: "↵", Space: "Space",
  ControlLeft: "Ctrl", AltLeft: "Alt", ShiftLeft: "Shift", MetaLeft: "Win",
  ControlRight: "R Ctrl", AltRight: "R Alt", ShiftRight: "R Shift", MetaRight: "R Win",
  ArrowLeft: "←", ArrowRight: "→", ArrowUp: "↑", ArrowDown: "↓", ContextMenu: "Menu",
  PrintScreen: "PrtSc", ScrollLock: "ScrLk", Insert: "Ins", Delete: "Del", PageUp: "PgUp", PageDown: "PgDn",
  NumpadEnter: "↵", NumpadDecimal: ".", NumpadComma: ",", NumpadDivide: "÷",
  NumpadMultiply: "×", NumpadAdd: "+", NumpadSubtract: "−", NumpadEqual: "=",
};
const symbols: Record<string, string> = {
  Backquote: "\x60~", Minus: "-_", Equal: "=+", BracketLeft: "[{", BracketRight: "]}",
  Backslash: "\\|", Semicolon: ";:", Quote: "'\"", Comma: ",<", Period: ".>", Slash: "/?", IntlBackslash: "\\|",
};
export function keyLabel(code: string, shift: boolean, platform: string | null) {
  if (code.startsWith("Meta")) return (code.endsWith("Right") ? "R " : "") +
    (platform === "mac" ? "⌘" : platform === "windows" ? "Win" : "Super");
  if (platform === "mac" && code.startsWith("Alt")) return code === "AltRight" ? "R ⌥" : "⌥";
  if (symbols[code]) return symbols[code][shift ? 1 : 0];
  if (shift && code.startsWith("Digit")) return ")!@#$%^&*("[Number(code.slice(5))];
  return labels[code] ?? code.replace(/^(Key|Digit|Numpad)/, "");
}

type PointerInput = Extract<InputEvent, { type: "mouseMove" | "mouseDelta" | "mouseButton" | "wheel" }>;
type Contact = { x: number; y: number; startX: number; startY: number };

export type FloatingPosition = { left: number; top: number };

export function clampFloatingPosition(
  position: FloatingPosition,
  containerWidth: number,
  containerHeight: number,
  panelWidth: number,
  panelHeight: number,
  inset = 8,
): FloatingPosition {
  const maxLeft = Math.max(inset, containerWidth - panelWidth - inset);
  const maxTop = Math.max(inset, containerHeight - panelHeight - inset);
  return {
    left: Math.min(maxLeft, Math.max(inset, position.left)),
    top: Math.min(maxTop, Math.max(inset, position.top)),
  };
}

/** Keep the pointer hotspot visible and leave space for the mouse to its right and below. */
export function mouseAxis(origin: number, size: number, normalized: number, viewport: number, trailing: number) {
  const pointer = normalized * size;
  const natural = origin + pointer;
  const hotspot = Math.max(6, Math.min(natural, viewport - trailing - 6));
  return { hotspot, pan: hotspot - natural };
}

export function wheelStep(x: number, y: number) {
  if (Math.max(Math.abs(x), Math.abs(y)) < 7) return { dx: 0, dy: 0 };
  return Math.abs(x) > Math.abs(y)
    ? { dx: Math.sign(x) * 120, dy: 0 }
    : { dx: 0, dy: -Math.sign(y) * 120 };
}

/** Per-panel state. A cancelled gesture never becomes a tap when the remaining finger lifts. */
export class VirtualPad {
  private points = new Map<number, Contact>();
  private started = 0;
  private fingers = 0;
  private moved = false;
  private tapBlocked = false;
  private moveOnly = false;
  private remainderX = 0;
  private remainderY = 0;
  private buttons = new Set<MouseButton>();
  speed = 1.5;
  send: (events: PointerInput[]) => void;

  travel?: (dx: number, dy: number) => void;

  constructor(send: (events: PointerInput[]) => void) {
    this.send = send;
  }

  start(id: number, x: number, y: number, now: number, moveOnly = false) {
    // The mouse grip owns just the first contact. Secondary touches must
    // neither convert it to a scroll nor create a tap on release.
    if (this.points.size && (this.moveOnly || moveOnly)) return;
    if (this.points.size === 0) {
      this.moveOnly = moveOnly;
      this.started = now;
      this.fingers = 0;
      this.moved = false;
      this.tapBlocked = moveOnly || this.buttons.size > 0;
    }
    this.points.set(id, { x, y, startX: x, startY: y });
    this.fingers = Math.max(this.fingers, this.points.size);
    this.remainderX = this.remainderY = 0;
  }

  /** Virtual mouse movement is absolute. The full-screen trackpad uses relative deltas. */
  move(id: number, x: number, y: number) {
    const point = this.points.get(id);
    if (!point || this.fingers > 2 || this.points.size !== this.fingers) return;
    const scroll = this.fingers === 2;
    // Pointer Events report each contact separately. Divide the Android
    // per-frame average across the active fingers so two moving contacts do
    // not double the wheel distance.
    const scale = scroll ? 1.5 / this.fingers : this.speed;
    // Suppress touch jitter until the gesture is distinguishable from a tap.
    // The small travel surface is used for fine adjustments. A short
    // movement there must never become a remote click on release.
    const slop = this.travel && !scroll ? 1.5 : 3;
    if (!this.moved && Math.hypot(x - point.startX, y - point.startY) < slop) return;
    this.moved = true;
    const travelX = x - point.x;
    const travelY = y - point.y;
    point.x = x;
    point.y = y;
    if (!travelX && !travelY) return;
    if (!scroll && this.travel) {
      this.travel(travelX * scale, travelY * scale);
      return;
    }
    this.remainderX += travelX * (scroll ? -scale : scale);
    this.remainderY += travelY * scale;
    const dx = Math.trunc(this.remainderX), dy = Math.trunc(this.remainderY);
    this.remainderX -= dx;
    this.remainderY -= dy;
    if (dx || dy) this.send([{ type: scroll ? "wheel" : "mouseDelta", dx, dy }]);
  }

  active(id: number) { return this.points.has(id); }

  finishAt(id: number, x: number, y: number, now: number) {
    // Touch browsers can coalesce an entire fast swipe into the up event.
    this.move(id, x, y);
    this.end(id, now);
  }

  end(id: number, now: number, tapButton?: MouseButton) {
    if (!this.points.delete(id) || this.points.size || this.moved || this.tapBlocked || now - this.started > 300 || this.buttons.size) return;
    if (this.fingers <= 2) this.click(tapButton ?? (this.fingers === 2 ? "right" : "left"));
  }

  click(button: MouseButton) {
    if (this.buttons.has(button)) return;
    this.send([{ type: "mouseButton", button, down: true }, { type: "mouseButton", button, down: false }]);
  }

  press(button: MouseButton, down: boolean) {
    if (this.buttons.has(button) === down) return;
    if (down && this.points.size) this.tapBlocked = true;
    if (down) this.buttons.add(button);
    else this.buttons.delete(button);
    this.send([{ type: "mouseButton", button, down }]);
  }

  cancel() {
    this.points.clear();
    for (const button of this.buttons) this.press(button, false);
  }
}
