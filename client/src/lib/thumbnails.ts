// 本地设备缩略图缓存（纯本机 localStorage，零隐私上传）与网页版断线重连记忆

const THUMB_KEY = "airhand.thumbs.v1";
const WEB_LAST_SESSION_KEY = "airhand.web.lastSession.v1";
const MAX_THUMBS = 24;

interface ThumbEntry {
  dataUrl: string;
  ts: number;
}

type ThumbMap = Record<string, ThumbEntry>;

function readMap(): ThumbMap {
  try {
    const raw = globalThis.localStorage?.getItem(THUMB_KEY);
    if (!raw) return {};
    const parsed = JSON.parse(raw);
    return parsed && typeof parsed === "object" ? (parsed as ThumbMap) : {};
  } catch {
    return {};
  }
}

function writeMap(map: ThumbMap) {
  try {
    const entries = Object.entries(map).sort((a, b) => b[1].ts - a[1].ts).slice(0, MAX_THUMBS);
    globalThis.localStorage?.setItem(THUMB_KEY, JSON.stringify(Object.fromEntries(entries)));
  } catch {
    // ignore quota errors
  }
}

export function getDeviceThumbnail(code: string): string | null {
  if (!code) return null;
  const map = readMap();
  return map[code]?.dataUrl ?? null;
}

export function captureCanvasThumbnail(code: string, sourceCanvas: HTMLCanvasElement | null): string | null {
  if (!code || !sourceCanvas || sourceCanvas.width === 0 || sourceCanvas.height === 0) return null;
  try {
    const maxW = 320;
    const maxH = 180;
    const ratio = Math.min(maxW / sourceCanvas.width, maxH / sourceCanvas.height, 1);
    const w = Math.max(1, Math.round(sourceCanvas.width * ratio));
    const h = Math.max(1, Math.round(sourceCanvas.height * ratio));
    const tmp = document.createElement("canvas");
    tmp.width = w;
    tmp.height = h;
    const ctx = tmp.getContext("2d");
    if (!ctx) return null;
    ctx.drawImage(sourceCanvas, 0, 0, w, h);
    const dataUrl = tmp.toDataURL("image/jpeg", 0.65);
    const map = readMap();
    map[code] = { dataUrl, ts: Date.now() };
    writeMap(map);
    return dataUrl;
  } catch {
    return null;
  }
}

export function saveLastWebSession(code: string) {
  try {
    if (!code) return;
    globalThis.localStorage?.setItem(WEB_LAST_SESSION_KEY, JSON.stringify({ code, ts: Date.now() }));
  } catch {
    // ignore
  }
}

export function loadLastWebSession(): { code: string; ts: number } | null {
  try {
    const raw = globalThis.localStorage?.getItem(WEB_LAST_SESSION_KEY);
    if (!raw) return null;
    const parsed = JSON.parse(raw);
    if (parsed && typeof parsed.code === "string" && parsed.code.length > 0) {
      // Expire after 24h
      if (Date.now() - Number(parsed.ts || 0) < 24 * 60 * 60 * 1000) {
        return { code: parsed.code, ts: Number(parsed.ts || 0) };
      }
    }
    return null;
  } catch {
    return null;
  }
}

export function clearLastWebSession() {
  try {
    globalThis.localStorage?.removeItem(WEB_LAST_SESSION_KEY);
  } catch {
    // ignore
  }
}
