// 统一二维码配对 / 分享配置码编解码：
// 覆盖 4 类配置：中转服务器（server）、设备配对（device）、WebDAV 同步（webdav）、ScanDrop 服务/房间（scandrop）。

export interface DeviceInvite {
  kind: "device";
  code: string;
  pairing?: string;
  name?: string;
  server?: string;
  fp?: string;
  sdRoom?: string;
  sdKey?: string;
}

export interface AuthQrInvite {
  kind: "authQr";
  qrId: string;
}

export interface WebDavInvite {
  kind: "webdav";
  url: string;
  username?: string;
  password?: string;
  remoteFile?: string;
}

export interface ScanDropServerInvite {
  kind: "scandropServer";
  url: string;
}

export interface ScanDropRoomInvite {
  kind: "scandropRoom";
  url: string;
  roomId: string;
  baseUrl?: string;
  keyB64?: string;
  accountRoom?: boolean;
}

export interface ServerInviteRaw {
  kind: "server";
  addr: string;
  fp?: string;
  name?: string;
}

export type AnyAirhandInvite =
  | ServerInviteRaw
  | DeviceInvite
  | AuthQrInvite
  | WebDavInvite
  | ScanDropServerInvite
  | ScanDropRoomInvite;

function cleanControl(s: string, maxLen = 128): string {
  return [...s.replace(/[\u0000-\u001f\u007f]/g, "").trim()].slice(0, maxLen).join("").trim();
}

export function formatDeviceInvite(opts: {
  code: string;
  pairing?: string | null;
  name?: string | null;
  server?: string | null;
  fp?: string | null;
  sdRoom?: string | null;
  sdKey?: string | null;
}): string {
  const digits = opts.code.replace(/\D/g, "");
  if (!/^[1-9]\d{5}$/.test(digits)) {
    throw new Error("Invalid 6-digit device code");
  }
  const params = new URLSearchParams();
  params.set("code", digits);
  const pairing = opts.pairing?.replace(/\D/g, "") ?? "";
  if (/^\d{6}$/.test(pairing)) params.set("pairing", pairing);
  const name = opts.name ? cleanControl(opts.name, 64) : "";
  if (name) params.set("name", name);
  const server = opts.server?.trim() ?? "";
  if (server) params.set("server", server);
  const fp = opts.fp?.replace(/[:\s]/g, "").toLowerCase() ?? "";
  if (/^[0-9a-f]{64}$/.test(fp)) params.set("fp", fp);
  const sdRoom = opts.sdRoom?.trim().toLowerCase() ?? "";
  const sdKey = opts.sdKey?.trim().replace(/=+$/, "") ?? "";
  if (/^[a-z0-9_-]{4,32}$/.test(sdRoom) && /^[A-Za-z0-9_-]{32,64}$/.test(sdKey)) {
    params.set("sr", sdRoom);
    params.set("sk", sdKey);
  }
  return `airhand://device?${params.toString()}`;
}

export function formatWebDavInvite(opts: {
  url: string;
  username?: string;
  password?: string;
  remoteFile?: string;
}): string {
  const url = opts.url.trim();
  if (!/^https?:\/\/\S+$/i.test(url)) {
    throw new Error("Invalid WebDAV URL");
  }
  const params = new URLSearchParams();
  params.set("url", url);
  if (opts.username?.trim()) params.set("user", opts.username.trim());
  if (opts.password) params.set("pass", opts.password);
  if (opts.remoteFile?.trim()) params.set("file", opts.remoteFile.trim());
  return `airhand://webdav?${params.toString()}`;
}

export function formatScanDropServerInvite(url: string): string {
  const trimmed = url.trim();
  if (!/^https?:\/\/\S+$/i.test(trimmed)) {
    throw new Error("Invalid ScanDrop URL");
  }
  const params = new URLSearchParams();
  params.set("url", trimmed);
  return `airhand://scandrop?${params.toString()}`;
}

export function parseAnyInvite(rawInput: string): AnyAirhandInvite | null {
  const raw = rawInput.trim();
  if (!raw) return null;

  if (/^airhand:\/\//i.test(raw)) {
    const withoutHash = raw.split("#")[0];
    const body = withoutHash.slice("airhand://".length);
    const qIdx = body.indexOf("?");
    const target = (qIdx >= 0 ? body.slice(0, qIdx) : body).replace(/\/+$/, "").toLowerCase();
    const params = new URLSearchParams(qIdx >= 0 ? body.slice(qIdx + 1) : "");

    if (target === "server") {
      const addr = params.get("addr")?.trim() ?? "";
      if (!addr) return null;
      const fpRaw = (params.get("fp") ?? "").replace(/[:\s]/g, "").toLowerCase();
      const fp = /^[0-9a-f]{64}$/.test(fpRaw) ? fpRaw : undefined;
      const name = params.get("name") ? cleanControl(params.get("name")!, 64) || undefined : undefined;
      return {
        kind: "server",
        addr,
        fp,
        name,
      };
    }

    if (target === "device") {
      const code = (params.get("code") ?? "").replace(/\D/g, "");
      if (!/^[1-9]\d{5}$/.test(code)) return null;
      const pairingRaw = (params.get("pairing") ?? "").replace(/\D/g, "");
      const pairing = /^\d{6}$/.test(pairingRaw) ? pairingRaw : undefined;
      const name = params.get("name") ? cleanControl(params.get("name")!, 64) || undefined : undefined;
      const server = params.get("server")?.trim() || undefined;
      const fpRaw = (params.get("fp") ?? "").replace(/[:\s]/g, "").toLowerCase();
      const fp = /^[0-9a-f]{64}$/.test(fpRaw) ? fpRaw : undefined;
      const srRaw = (params.get("sr") ?? "").trim().toLowerCase();
      const skRaw = (params.get("sk") ?? "").trim().replace(/=+$/, "");
      const hasDrop = /^[a-z0-9_-]{4,32}$/.test(srRaw) && /^[A-Za-z0-9_-]{32,64}$/.test(skRaw);
      return {
        kind: "device",
        code,
        pairing,
        name,
        server,
        fp,
        ...(hasDrop ? { sdRoom: srRaw, sdKey: skRaw } : {}),
      };
    }

    if (target === "auth") {
      const qrId = (params.get("id") ?? "").trim();
      if (!/^[A-Za-z0-9_-]{16,64}$/.test(qrId)) return null;
      return { kind: "authQr", qrId };
    }

    if (target === "webdav") {
      const url = params.get("url")?.trim() ?? "";
      if (!/^https?:\/\/\S+$/i.test(url)) return null;
      return {
        kind: "webdav",
        url,
        username: params.get("user") ?? undefined,
        password: params.get("pass") ?? undefined,
        remoteFile: params.get("file")?.trim() || undefined,
      };
    }

    if (target === "scandrop") {
      const url = params.get("url")?.trim() ?? "";
      if (!/^https?:\/\/\S+$/i.test(url)) return null;
      return { kind: "scandropServer", url };
    }

    return null;
  }

  // ScanDrop 房间链接：https://host/.../?room=<id>#k=<key>
  if (/^https?:\/\//i.test(raw)) {
    try {
      const u = new URL(raw);
      const roomId = u.searchParams.get("room")?.trim().toLowerCase();
      const hashParams = new URLSearchParams(u.hash.replace(/^#/, ""));
      const keyB64 = hashParams.get("k")?.trim();
      if (roomId && keyB64) {
        const accountRoom = u.searchParams.get("account") === "1";
        const basePath = `${u.origin}${u.pathname}`;
        const baseUrl = basePath.endsWith("/") ? basePath : `${basePath}/`;
        return {
          kind: "scandropRoom",
          url: raw,
          roomId,
          baseUrl,
          keyB64,
          ...(accountRoom ? { accountRoom: true } : {}),
        };
      }
    } catch {
      return null;
    }
  }

  return null;
}
