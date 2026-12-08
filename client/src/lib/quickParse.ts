// 万能快捷连接解析：支持 6 位控制码、控制码+配对码组合、局域网 IP(:端口)+配对码、airhand:// 邀请链接
import { parseAnyInvite } from "./qrInvite";

export type QuickTarget =
  | { kind: "direct"; addr: string; pairing?: string }
  | { kind: "relay"; code: string; pairing?: string }
  | { kind: "invalid" };

const DEFAULT_DIRECT_PORT = 4434;

/** 规范化直连地址：补齐默认端口 4434，支持 IPv4 / [IPv6] / hostname */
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

/** 从一段文本中提取 6 位数字组（自动忽略空格与横杠，如 "123 456" -> "123456"） */
function extractSixDigitGroups(text: string): string[] {
  const groups: string[] = [];
  // 匹配 "123 456" / "123-456" / "123456"，但不吞并更长数字串
  const re = /(?<!\d)(\d{3}[\s-]?\d{3})(?!\d)/g;
  let m: RegExpExecArray | null;
  while ((m = re.exec(text)) !== null) {
    const digits = m[1].replace(/\D/g, "");
    if (digits.length === 6) groups.push(digits);
  }
  return groups;
}

/**
 * 智能解析用户在快捷连接框输入或粘贴的任意内容：
 * - airhand:// 邀请链接
 * - IP / IP:端口（可附带 6 位配对码，如 "192.168.1.8 / 配对码 789 012"）
 * - 6 位控制码（可附带 6 位配对码，如 "控制码 123 456 / 配对码 789 012" 或 "123456 789012"）
 */
export function parseQuickTarget(raw: string, forceDirect = false): QuickTarget {
  const trimmed = raw.trim();
  if (!trimmed) return { kind: "invalid" };

  // 1. airhand:// 邀请链接
  const invite = parseAnyInvite(trimmed);
  if (invite && invite.kind === "device") {
    return { kind: "relay", code: invite.code, pairing: invite.pairing ?? undefined };
  }

  // 2. 尝试匹配 IPv4(:port) 或 [IPv6](:port) 或局域网主机名(.local)
  const ipMatch = trimmed.match(/(\[[0-9a-fA-F:]+\](?::\d{1,5})?|(?:\d{1,3}\.){3}\d{1,3}(?::\d{1,5})?|[a-zA-Z0-9-]+\.local(?::\d{1,5})?)/);
  if (ipMatch) {
    const addr = normalizeDirectAddr(ipMatch[1]);
    if (addr) {
      const rest = trimmed.replace(ipMatch[1], " ");
      const codes = extractSixDigitGroups(rest);
      return { kind: "direct", addr, pairing: codes[0] };
    }
  }

  // 3. 如果用户明确选了直连模式，整串按直连地址处理
  if (forceDirect || trimmed.includes(".") || trimmed.includes(":")) {
    const firstToken = trimmed.split(/[\s/,;]+/)[0] ?? "";
    const addr = normalizeDirectAddr(firstToken);
    if (addr) {
      const rest = trimmed.slice(firstToken.length);
      const codes = extractSixDigitGroups(rest);
      return { kind: "direct", addr, pairing: codes[0] };
    }
  }

  // 4. 提取 6 位数字组：第 1 组为控制码，第 2 组（如有）自动作为配对码
  const groups = extractSixDigitGroups(trimmed);
  if (groups.length >= 2) {
    return { kind: "relay", code: groups[0], pairing: groups[1] };
  }
  if (groups.length === 1) {
    return { kind: "relay", code: groups[0] };
  }

  // 5. 兜底：纯 12 位连续数字拆成 6 位控制码 + 6 位配对码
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

/** 生成可一键复制并被 parseQuickTarget 无损识别的邀请文本 */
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
      return pairingPart ? `局域网直连 ${opts.directAddr} / 配对码 ${pairingPart}` : `局域网直连 ${opts.directAddr}`;
    }
    return pairingPart ? `LAN ${opts.directAddr} / Code ${pairingPart}` : `LAN ${opts.directAddr}`;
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
