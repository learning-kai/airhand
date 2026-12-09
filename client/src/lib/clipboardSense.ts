// 窗口聚焦时轻量感知剪贴板中的远控码 / 邀请文本 / 直连地址（零点击一键直连，严格抗噪且排除本机所有连接码与局域网 IP）
import { useCallback, useEffect, useState } from "react";
import { api } from "./api";
import { parseQuickTarget, type QuickTarget } from "./quickParse";

export interface ClipboardSuggestion {
  raw: string;
  target: Exclude<QuickTarget, { kind: "invalid" }>;
  label: string;
  hasPairing: boolean;
}

const MAX_CLIP_LEN = 260;
/** 模块级记忆已忽略的剪贴板内容，避免切换页面后重复弹窗 */
let dismissedClipboardRaw = "";

function format6(code: string): string {
  const c = code.replace(/\D/g, "");
  return c.length === 6 ? `${c.slice(0, 3)} ${c.slice(3)}` : code;
}

function extractHost(addr: string): string {
  const s = addr.trim().toLowerCase();
  if (s.startsWith("[")) {
    const end = s.indexOf("]");
    return end > 1 ? s.slice(1, end) : s;
  }
  const idx = s.lastIndexOf(":");
  return idx > 0 && s.indexOf(":") === idx ? s.slice(0, idx) : s;
}

/** 严格过滤：只识别明确的 airhand:// 邀请、干净的 6 位码、控制码+配对码、或显式 IP:端口，并排除本机所有码与本机 IP */
export function parseClipboardSuggestion(
  raw: string,
  excludeCodes: Array<string | null | undefined> = [],
  excludeAddrs: Array<string | null | undefined> = [],
): ClipboardSuggestion | null {
  const text = raw.trim();
  if (!text || text.length > MAX_CLIP_LEN) return null;
  const parsed = parseQuickTarget(text, false);
  if (parsed.kind === "invalid") return null;

  if (parsed.kind === "relay") {
    const excluded = new Set(
      excludeCodes
        .map((c) => (c ?? "").replace(/\D/g, ""))
        .filter((c) => c.length === 6),
    );
    if (excluded.has(parsed.code)) return null;
    const looksInvite =
      /airhand:|控制码|配对码|永久码|code|pair/i.test(text) ||
      Boolean(parsed.pairing) ||
      /^\d{3}[\s-]?\d{3}$/.test(text);
    if (!looksInvite) return null;
    return {
      raw: text,
      target: parsed,
      label: format6(parsed.code),
      hasPairing: Boolean(parsed.pairing),
    };
  }

  if (!text.includes(":") && !/airhand:/i.test(text)) return null;
  const targetHost = extractHost(parsed.addr);
  const selfHosts = new Set(["127.0.0.1", "localhost", "::1"]);
  for (const a of excludeAddrs) {
    if (a) selfHosts.add(extractHost(a));
  }
  if (selfHosts.has(targetHost)) return null;

  return {
    raw: text,
    target: parsed,
    label: parsed.addr,
    hasPairing: Boolean(parsed.pairing),
  };
}

export function useClipboardSense(
  excludeCodes: Array<string | null | undefined>,
  enabled = true,
  excludeAddrs: Array<string | null | undefined> = [],
) {
  const [suggestion, setSuggestion] = useState<ClipboardSuggestion | null>(null);
  const excludeKey = excludeCodes.map((c) => (c ?? "").replace(/\D/g, "")).join("|");
  const addrKey = excludeAddrs.map((a) => (a ? extractHost(a) : "")).filter(Boolean).join("|");

  const probe = useCallback(async () => {
    if (!enabled || api.kind !== "desktop") return;
    try {
      const text = await api.localClipboardText();
      if (!text) return;
      const trimmed = text.trim();
      if (!trimmed || trimmed === dismissedClipboardRaw) return;
      const hit = parseClipboardSuggestion(
        trimmed,
        excludeKey ? excludeKey.split("|") : [],
        addrKey ? addrKey.split("|") : [],
      );
      setSuggestion(hit);
    } catch {
      // ignore clipboard permission errors
    }
  }, [addrKey, enabled, excludeKey]);

  useEffect(() => {
    if (!enabled || api.kind !== "desktop") return;
    void probe();
    const onFocus = () => void probe();
    window.addEventListener("focus", onFocus);
    return () => window.removeEventListener("focus", onFocus);
  }, [enabled, probe]);

  const dismiss = useCallback(() => {
    if (suggestion) dismissedClipboardRaw = suggestion.raw;
    setSuggestion(null);
  }, [suggestion]);

  return { suggestion, dismiss };
}
