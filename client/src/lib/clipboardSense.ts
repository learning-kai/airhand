// 桌面端窗口聚焦时轻量感知剪贴板中的控制码 / 邀请文本 / 直连地址（严格抗噪、排除本机码与本机 IP、仅桌面非 iOS）
import { useCallback, useEffect, useState } from "react";
import { api } from "./api";
import { IOS } from "./ios";
import { parseQuickTarget, type QuickTarget } from "./quickParse";

export interface ClipboardSuggestion {
  raw: string;
  target: Exclude<QuickTarget, { kind: "invalid" }>;
  label: string;
  hasPairing: boolean;
}

const MAX_CLIP_LEN = 260;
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
      /airhand:|控制码|配对码|code|pair/i.test(text) ||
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
  const active = enabled && !IOS && api.kind === "desktop";
  const codesKey = excludeCodes.map((c) => c ?? "").join("|");
  const addrsKey = excludeAddrs.map((a) => a ?? "").join("|");

  const probe = useCallback(async () => {
    if (!active) return;
    try {
      const text = await api.localClipboardText();
      if (!text || text.trim() === dismissedClipboardRaw) {
        setSuggestion(null);
        return;
      }
      setSuggestion(parseClipboardSuggestion(text, excludeCodes, excludeAddrs));
    } catch {
      // ignore clipboard read permission error
    }
  }, [active, codesKey, addrsKey]);

  useEffect(() => {
    if (!active) {
      setSuggestion(null);
      return;
    }
    void probe();
    const onFocus = () => void probe();
    window.addEventListener("focus", onFocus);
    return () => window.removeEventListener("focus", onFocus);
  }, [active, probe]);

  const dismiss = useCallback(() => {
    if (suggestion?.raw) dismissedClipboardRaw = suggestion.raw;
    setSuggestion(null);
  }, [suggestion]);

  return { suggestion, dismiss };
}
