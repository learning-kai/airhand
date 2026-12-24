// 快捷连接智能解析：支持 6 位控制码、控制码+配对码、局域网/Tailscale IP(:端口)、airhand:// 邀请链接
import { parseAnyInvite } from "./qrInvite";

export type QuickTarget =
  | { kind: "direct"; addr: string; pairing?: string }
  | { kind: "relay"; code: string; pairing?: string }
  | { kind: "invalid" };

const DEFAULT_DIRECT_PORT = 4434;

export function normalizeDirectAddr(raw: string): string | null {
  const s = raw.trim();
  if (!s) return null;
  if (s.startsWith("[")) {
    const close = s.indexOf("]");
    if (close < 0) return null;
    const after = s.slice(close + 1);
    if (after === "") return `${s}:${DEFAULT_DIRECT_PORT}`;
    if (/^:\d{1,5}$/.test(after)) return s;
    return null;
  }
  const colonIdx = s.lastIndexOf(":");
  if (colonIdx > 0 && s.indexOf(":") === colonIdx) {
    const host = s.slice(0, colonIdx).trim();
    const port = Number(s.slice(colonIdx + 1));
    if (!host || !Number.isInteger(port) || port < 1 || port > 65535) return null;
    return `${host}:${port}`;
  }
  if (/^[a-zA-Z0-9.-]+$/.test(s) && s.includes(".")) {
    return `${s}:${DEFAULT_DIRECT_PORT}`;
  }
  return null;
}

function extractSixDigitGroups(text: string): string[] {
  const groups: string[] = [];
  const re = /(?<!\d)(\d{3}[\s-]?\d{3})(?!\d)/g;
  let m: RegExpExecArray | null;
  while ((m = re.exec(text)) !== null) {
    const digits = m[1].replace(/\D/g, "");
    if (digits.length === 6) groups.push(digits);
  }
  return groups;
}

export function parseQuickTarget(raw: string, forceDirect = false): QuickTarget {
  const trimmed = raw.trim();
  if (!trimmed) return { kind: "invalid" };

  const invite = parseAnyInvite(trimmed);
  if (invite && invite.kind === "device") {
    return { kind: "relay", code: invite.code, pairing: invite.pairing ?? undefined };
  }

  const ipMatch = trimmed.match(
    /(\[[0-9a-fA-F:]+\](?::\d{1,5})?|(?:\d{1,3}\.){3}\d{1,3}(?::\d{1,5})?|[a-zA-Z0-9-]+\.(?:local|ts\.net)(?::\d{1,5})?)/,
  );
  if (ipMatch) {
    const addr = normalizeDirectAddr(ipMatch[1]);
    if (addr) {
      const rest = trimmed.replace(ipMatch[1], " ");
      const codes = extractSixDigitGroups(rest);
      return { kind: "direct", addr, pairing: codes[0] };
    }
  }

  if (forceDirect || trimmed.includes(".") || trimmed.includes(":")) {
    const firstToken = trimmed.split(/[\s/,;]+/)[0] ?? "";
    const addr = normalizeDirectAddr(firstToken);
    if (addr) {
      const rest = trimmed.slice(firstToken.length);
      const codes = extractSixDigitGroups(rest);
      return { kind: "direct", addr, pairing: codes[0] };
    }
  }

  const groups = extractSixDigitGroups(trimmed);
  if (groups.length >= 2) {
    return { kind: "relay", code: groups[0], pairing: groups[1] };
  }
  if (groups.length === 1) {
    return { kind: "relay", code: groups[0] };
  }

  const allDigits = trimmed.replace(/\D/g, "");
  if (allDigits.length === 12) {
    return { kind: "relay", code: allDigits.slice(0, 6), pairing: allDigits.slice(6, 12) };
  }
  if (allDigits.length === 6) {
    return { kind: "relay", code: allDigits };
  }

  return { kind: "invalid" };
}

function fmt6(raw: number | string): string {
  const s = String(raw).replace(/\D/g, "").padStart(6, "0");
  return s.length === 6 ? `${s.slice(0, 3)} ${s.slice(3)}` : String(raw);
}

/** 生成可一键复制并被 parseQuickTarget 无损识别的本机邀请文本 */
export function formatHostShareText(opts: {
  hostCode?: number | null;
  directAddr?: string | null;
  pairing?: string | null;
  online: boolean;
  lang: "zh" | "en";
}): string | null {
  const pairingPart = opts.pairing ? fmt6(opts.pairing) : null;
  if (opts.online && opts.hostCode != null) {
    const idPart = fmt6(opts.hostCode);
    if (opts.lang === "zh") {
      return pairingPart ? `控制码 ${idPart} / 配对码 ${pairingPart}` : `控制码 ${idPart}`;
    }
    return pairingPart ? `ID ${idPart} / Code ${pairingPart}` : `ID ${idPart}`;
  }
  if (opts.directAddr) {
    if (opts.lang === "zh") {
      return pairingPart ? `直连地址 ${opts.directAddr} / 配对码 ${pairingPart}` : `直连地址 ${opts.directAddr}`;
    }
    return pairingPart ? `Direct ${opts.directAddr} / Code ${pairingPart}` : `Direct ${opts.directAddr}`;
  }
  if (opts.hostCode != null) {
    const idPart = fmt6(opts.hostCode);
    if (opts.lang === "zh") {
      return pairingPart ? `控制码 ${idPart} / 配对码 ${pairingPart}` : `控制码 ${idPart}`;
    }
    return pairingPart ? `ID ${idPart} / Code ${pairingPart}` : `ID ${idPart}`;
  }
  return null;
}
