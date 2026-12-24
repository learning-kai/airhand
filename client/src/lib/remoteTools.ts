// 远端文件管理器与远端交互式终端的轻量连接通道封装：
// - 若已有指向同一设备的活跃远控会话（live），直接复用其加密会话（零额外握手）；
// - 否则建立一条 transferOnly = true 的轻量 E2EE 通道（不拉视频/音频、不唤醒屏幕），关闭弹窗时自动释放。
import {
  api,
  type FsReq,
  type FsResp,
  type SavedDevice,
  type SessionEvent,
  type TermCtrl,
  type TermHost,
} from "./api";
import type { MediaView } from "./console";
import { presetSettings } from "./presets";
import type { RemoteSession } from "./session";
import { store } from "./store";

export const FS_CHUNK_SIZE = 192 * 1024;
export const PREVIEW_TEXT_MAX_BYTES = 1024 * 1024; // 1 MB 文本预览上限
export const PREVIEW_MEDIA_MAX_BYTES = 32 * 1024 * 1024; // 32 MB 图片 / PDF / 音视频预览上限

export function bytesToB64(bytes: Uint8Array): string {
  let bin = "";
  const chunk = 0x8000;
  for (let i = 0; i < bytes.length; i += chunk) {
    bin += String.fromCharCode(...bytes.subarray(i, i + chunk));
  }
  return btoa(bin);
}

export function b64ToBytes(b64: string): Uint8Array {
  if (!b64) return new Uint8Array(0);
  const bin = atob(b64);
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
  return out;
}

export type PreviewKind = "image" | "text" | "pdf" | "audio" | "video" | null;

const IMAGE_EXTS = new Set(["png", "jpg", "jpeg", "webp", "gif", "bmp", "svg", "ico", "avif"]);
const PDF_EXTS = new Set(["pdf"]);
const AUDIO_EXTS = new Set(["mp3", "wav", "ogg", "m4a", "flac", "aac", "opus", "weba"]);
const VIDEO_EXTS = new Set(["mp4", "webm", "mov", "m4v", "ogv"]);
const TEXT_EXTS = new Set([
  "txt", "md", "markdown", "json", "jsonc", "jsonl", "xml", "yaml", "yml", "toml", "ini", "cfg", "conf",
  "log", "csv", "tsv", "env", "properties", "gitignore", "dockerfile", "makefile",
  "rs", "ts", "tsx", "js", "jsx", "mjs", "cjs", "py", "kt", "kts", "java", "c", "h", "cpp", "hpp", "cc",
  "cs", "go", "rb", "php", "swift", "sh", "bash", "zsh", "ps1", "bat", "cmd", "sql", "html", "htm", "css",
  "scss", "less", "vue", "svelte", "gradle", "cmake", "lock",
]);

export function extOf(name: string): string {
  const base = name.toLowerCase();
  const dot = base.lastIndexOf(".");
  return dot >= 0 && dot < base.length - 1 ? base.slice(dot + 1) : "";
}

export function detectPreviewKind(name: string): PreviewKind {
  const ext = extOf(name);
  if (IMAGE_EXTS.has(ext)) return "image";
  if (PDF_EXTS.has(ext)) return "pdf";
  if (AUDIO_EXTS.has(ext)) return "audio";
  if (VIDEO_EXTS.has(ext)) return "video";
  if (TEXT_EXTS.has(ext)) return "text";
  const lower = name.toLowerCase();
  if (["readme", "license", "makefile", "dockerfile", "hosts"].includes(lower)) return "text";
  return null;
}

export function mimeForName(name: string): string {
  const ext = extOf(name);
  switch (ext) {
    case "png": return "image/png";
    case "jpg":
    case "jpeg": return "image/jpeg";
    case "webp": return "image/webp";
    case "gif": return "image/gif";
    case "bmp": return "image/bmp";
    case "svg": return "image/svg+xml";
    case "ico": return "image/x-icon";
    case "avif": return "image/avif";
    case "pdf": return "application/pdf";
    case "mp3": return "audio/mpeg";
    case "wav": return "audio/wav";
    case "ogg": return "audio/ogg";
    case "m4a": return "audio/mp4";
    case "flac": return "audio/flac";
    case "aac": return "audio/aac";
    case "mp4":
    case "m4v": return "video/mp4";
    case "webm": return "video/webm";
    case "mov": return "video/quicktime";
    default: return "application/octet-stream";
  }
}

export function fmtBytes(n: number): string {
  if (n < 1024) return `${n} B`;
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)} KB`;
  if (n < 1024 * 1024 * 1024) return `${(n / (1024 * 1024)).toFixed(1)} MB`;
  return `${(n / (1024 * 1024 * 1024)).toFixed(2)} GB`;
}

export function joinRemotePath(dir: string, name: string, sep: string): string {
  if (!dir) return name;
  if (dir.endsWith(sep) || (sep === "\\" && dir.endsWith("/"))) return `${dir}${name}`;
  return `${dir}${sep}${name}`;
}

export interface RemoteTarget {
  code: string;
  name: string;
  os: string;
  resume: number[] | null;
  hostKey: string | null;
  liveSession?: RemoteSession | null;
}

export function targetFromDevice(d: SavedDevice): RemoteTarget {
  const live = store
    .get()
    .sessions.find(
      (s) =>
        s.state === "live" &&
        (s.code === d.code ||
          s.directAddr === d.code ||
          (!!d.hostKey && s.hostKey?.toLowerCase() === d.hostKey.toLowerCase())),
    );
  return {
    code: d.code,
    name: d.alias?.trim() || d.name || d.code,
    os: d.os,
    resume: d.resume,
    hostKey: d.hostKey,
    liveSession: live ?? null,
  };
}

export function targetFromSession(s: RemoteSession): RemoteTarget {
  return {
    code: s.code,
    name: s.hostName || s.code,
    os: s.hostOs,
    resume: s.resumeToken,
    hostKey: s.hostKey,
    liveSession: s.state === "live" ? s : null,
  };
}

export class RemoteToolLink {
  private sid: number | null = null;
  private ownedView: MediaView | null = null;
  private ownedSession = false;
  private unsubLive: (() => void) | null = null;
  private closed = false;
  private nextReq = 1;
  private pendingFs = new Map<
    number,
    { resolve: (r: FsResp) => void; reject: (e: Error) => void; timer: number }
  >();
  private termListeners = new Set<(ev: TermHost) => void>();
  private closeListeners = new Set<(reason: string) => void>();

  async connect(target: RemoteTarget): Promise<void> {
    if (this.closed) throw new Error("link closed");
    if (target.liveSession && target.liveSession.state === "live" && target.liveSession.sid !== null) {
      this.sid = target.liveSession.sid;
      this.ownedSession = false;
      this.unsubLive = target.liveSession.addEventListener((ev) => this.handleEvent(ev));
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
    this.ownedView = view;
    this.ownedSession = true;

    const opts = {
      resume: target.resume,
      hostKey: target.hostKey,
      pairing: null,
      settings: presetSettings("balanced", "h264"),
      audio: false,
      transferOnly: true,
    };
    try {
      const info = target.code.includes(":")
        ? await api.connectDirect(target.code, opts, view, (ev) => this.handleEvent(ev), false)
        : await api.connect(target.code, opts, view, (ev) => this.handleEvent(ev), false);
      if (this.closed) {
        await api.command({ cmd: "disconnect", sid: info.sid }).catch(() => {});
        return;
      }
      this.sid = info.sid;
    } catch (e) {
      this.dispose();
      throw e;
    }
  }

  private handleEvent(ev: SessionEvent) {
    if (ev.type === "fs") {
      const p = this.pendingFs.get(ev.reqId);
      if (p) {
        clearTimeout(p.timer);
        this.pendingFs.delete(ev.reqId);
        p.resolve(ev.resp);
      }
    } else if (ev.type === "term") {
      for (const cb of this.termListeners) cb(ev.event);
    } else if (ev.type === "closed") {
      this.failAllPending(ev.reason.kind);
      for (const cb of this.closeListeners) cb(ev.reason.kind);
    }
  }

  private failAllPending(msg: string) {
    for (const [id, p] of this.pendingFs) {
      clearTimeout(p.timer);
      p.reject(new Error(msg));
      this.pendingFs.delete(id);
    }
  }

  onTerm(cb: (ev: TermHost) => void): () => void {
    this.termListeners.add(cb);
    return () => void this.termListeners.delete(cb);
  }

  onClose(cb: (reason: string) => void): () => void {
    this.closeListeners.add(cb);
    return () => void this.closeListeners.delete(cb);
  }

  async fsCall(req: FsReq, timeoutMs = 25_000): Promise<FsResp> {
    if (this.closed || this.sid === null) throw new Error("not connected");
    const reqId = this.nextReq++;
    return await new Promise<FsResp>((resolve, reject) => {
      const timer = window.setTimeout(() => {
        this.pendingFs.delete(reqId);
        reject(new Error("request timeout"));
      }, timeoutMs);
      this.pendingFs.set(reqId, { resolve, reject, timer });
      api.command({ cmd: "fs", sid: this.sid!, reqId, req }).catch((e) => {
        clearTimeout(timer);
        this.pendingFs.delete(reqId);
        reject(e instanceof Error ? e : new Error(String(e)));
      });
    });
  }

  async readFileAll(
    path: string,
    maxBytes?: number,
    onProgress?: (done: number, total: number) => void,
  ): Promise<{ bytes: Uint8Array; total: number; truncated: boolean }> {
    const chunks: Uint8Array[] = [];
    let offset = 0;
    let total = 0;
    let truncated = false;
    while (true) {
      const want = maxBytes !== undefined ? Math.min(FS_CHUNK_SIZE, maxBytes - offset) : FS_CHUNK_SIZE;
      if (want <= 0) {
        truncated = offset < total;
        break;
      }
      const resp = await this.fsCall({ op: "read", path, offset, len: want });
      if (resp.kind === "err") throw new Error(resp.message);
      if (resp.kind !== "data") throw new Error("unexpected fs response");
      total = resp.total;
      const chunk = b64ToBytes(resp.data);
      if (chunk.length > 0) {
        chunks.push(chunk);
        offset += chunk.length;
      }
      onProgress?.(offset, total);
      if (resp.eof || chunk.length === 0) break;
      if (maxBytes !== undefined && offset >= maxBytes) {
        truncated = offset < total;
        break;
      }
    }
    const merged = new Uint8Array(offset);
    let pos = 0;
    for (const c of chunks) {
      merged.set(c, pos);
      pos += c.length;
    }
    return { bytes: merged, total, truncated };
  }

  async uploadFile(
    remotePath: string,
    bytes: Uint8Array,
    onProgress?: (done: number, total: number) => void,
  ): Promise<void> {
    const total = bytes.length;
    if (total === 0) {
      const r = await this.fsCall({ op: "write", path: remotePath, offset: 0, data: "", truncate: true });
      if (r.kind === "err") throw new Error(r.message);
      onProgress?.(0, 0);
      return;
    }
    let offset = 0;
    while (offset < total) {
      const slice = bytes.subarray(offset, Math.min(total, offset + FS_CHUNK_SIZE));
      const r = await this.fsCall({
        op: "write",
        path: remotePath,
        offset,
        data: bytesToB64(slice),
        truncate: offset === 0,
      });
      if (r.kind === "err") throw new Error(r.message);
      offset += slice.length;
      onProgress?.(offset, total);
    }
  }

  async termSend(ctrl: TermCtrl): Promise<void> {
    if (this.closed || this.sid === null) return;
    await api.command({ cmd: "term", sid: this.sid, ctrl });
  }

  dispose() {
    if (this.closed) return;
    this.closed = true;
    this.failAllPending("closed");
    this.unsubLive?.();
    this.unsubLive = null;
    if (this.ownedSession && this.sid !== null) {
      const sid = this.sid;
      void api.command({ cmd: "disconnect", sid }).catch(() => {});
    }
    this.sid = null;
    this.ownedView?.dispose();
    this.ownedView = null;
    this.termListeners.clear();
    this.closeListeners.clear();
  }
}
