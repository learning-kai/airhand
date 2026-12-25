import { IOS } from "./ios";
// 主题与字号系统：支持跟随系统（auto）、浅色（light）、深色（dark）以及三档桌面字号（compact / comfortable / large）。
export const THEME_MODES = ["auto", "light", "dark"] as const;
export type ThemeMode = (typeof THEME_MODES)[number];
export type ResolvedTheme = "light" | "dark";

export const UI_SCALES = ["compact", "comfortable", "large"] as const;
export type UiScale = (typeof UI_SCALES)[number];

export const THEME_STORAGE_KEY = "airhand.theme";
export const UI_SCALE_STORAGE_KEY = "airhand.uiScale";

declare global {
  interface Window {
    __AIRHAND_THEME__?: string;
  }
}

export function loadUiScale(): UiScale {
  try {
    const raw = globalThis.localStorage?.getItem(UI_SCALE_STORAGE_KEY);
    const saved = UI_SCALES.find((m) => m === raw);
    if (saved) return saved;
  } catch {
    // ignore
  }
  return "comfortable";
}

export function applyUiScaleDom(scale: UiScale): UiScale {
  if (typeof document !== "undefined") {
    document.documentElement.dataset.uiScale = scale;
  }
  return scale;
}

export function loadThemeMode(): ThemeMode {
  try {
    const raw = globalThis.localStorage?.getItem(THEME_STORAGE_KEY);
    const saved = THEME_MODES.find((m) => m === raw);
    if (saved) return saved;
  } catch {
    // ignore
  }
  const injected = typeof window !== "undefined" ? window.__AIRHAND_THEME__ : undefined;
  return THEME_MODES.find((m) => m === injected) ?? "auto";
}

export function resolveTheme(mode: ThemeMode): ResolvedTheme {
  if (mode === "light" || mode === "dark") return mode;
  try {
    if (globalThis.matchMedia?.("(prefers-color-scheme: light)").matches) return "light";
  } catch {
    // ignore
  }
  return "dark";
}

export function applyThemeDom(mode: ThemeMode): ResolvedTheme {
  const resolved = resolveTheme(mode);
  if (typeof document !== "undefined") {
    document.documentElement.dataset.theme = resolved;
    document.documentElement.dataset.themeMode = mode;
  }
  return resolved;
}

/** 同步主题设置到 Rust / iOS 原生层（用于主窗口、独立快传浮窗及 iOS 原生弹窗深浅色一致） */
export function broadcastThemeToNative(mode: ThemeMode): void {
  if (typeof window === "undefined" || !("__TAURI_INTERNALS__" in window)) return;
  if (IOS) {
    void import("@tauri-apps/api/core")
      .then(({ invoke }) => invoke("ios_set_theme", { mode }))
      .catch(() => {});
    return;
  }
  void import("@tauri-apps/api/core")
    .then(({ invoke }) => invoke("set_theme_mode", { mode }))
    .catch(() => {});
}

/** 初始化主题并监听系统深浅色切换及跨窗口（ScanDrop 浮窗）storage / Tauri 事件变更 */
export function initThemeSync(
  getMode: () => ThemeMode,
  onExternalMode?: (mode: ThemeMode) => void,
  loadStoredMode: () => ThemeMode = loadThemeMode,
  receiveOnly = false,
): () => void {
  const initial = getMode();
  applyThemeDom(initial);
  const injected = typeof window !== "undefined" ? window.__AIRHAND_THEME__ : undefined;
  if (!receiveOnly && initial !== injected) {
    if (typeof window !== "undefined") window.__AIRHAND_THEME__ = initial;
    broadcastThemeToNative(initial);
  }

  const mq = typeof globalThis.matchMedia === "function" ? globalThis.matchMedia("(prefers-color-scheme: light)") : null;
  const onMediaChange = () => {
    const cur = getMode();
    if (cur === "auto") applyThemeDom("auto");
  };
  mq?.addEventListener?.("change", onMediaChange);

  const onStorage = (ev: StorageEvent) => {
    if (!receiveOnly && ev.key === THEME_STORAGE_KEY) {
      const next = loadStoredMode();
      if (next === getMode()) return;
      applyThemeDom(next);
      onExternalMode?.(next);
    }
  };
  if (typeof window !== "undefined") {
    window.addEventListener("storage", onStorage);
  }

  let unlistenTauri: (() => void) | null = null;
  let disposed = false;
  if (receiveOnly && typeof window !== "undefined" && "__TAURI_INTERNALS__" in window) {
    void import("@tauri-apps/api/event")
      .then(({ listen }) =>
        listen<string>("theme-changed", (ev) => {
          if (disposed) return;
          const next = THEME_MODES.find((m) => m === ev.payload);
          if (!next) return;
          if (next === getMode() && document.documentElement.dataset.themeMode === next) return;
          window.__AIRHAND_THEME__ = next;
          applyThemeDom(next);
          onExternalMode?.(next);
        }),
      )
      .then((un) => {
        if (disposed) un();
        else unlistenTauri = un;
      })
      .catch(() => {});
  }

  return () => {
    disposed = true;
    mq?.removeEventListener?.("change", onMediaChange);
    if (typeof window !== "undefined") {
      window.removeEventListener("storage", onStorage);
    }
    unlistenTauri?.();
  };
}
