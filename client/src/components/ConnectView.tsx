// 远程控制与设备列表（全面对齐设置中心规整架构）：
// - ConnectView（远程控制页）：不显示最近连接，左右两张等高大卡片（「允许控制本机」+「控制远程设备」）完整占满当前页，紧凑无多余留白；
// - MyDevices（设备列表页）：采用和设置中心一致的一行一行圆角分组列表（st-card + 细分割线），右侧配清晰操作按钮。
import { useEffect, useId, useRef, useState } from "react";
import { api, toProblem, type PowerAction, type SavedDevice } from "../lib/api";
import { clearLastQuality, fmtCode, forgetDevice, openDirectSession, openHostQrModal, openSession, renameDevice, resetDraft, restoreDevice, sendDevicePower } from "../lib/actions";
import { deviceTitle, matchDevice, relativeTime } from "../lib/devices";
import { getLang, useT } from "../lib/i18n";
import { errorText, problemText, sessionStateText } from "../lib/messages";
import { bestCodec } from "../lib/codec";
import { CODEC_LABEL, PRESETS, matchPreset, presetDesc, presetName, presetSettings, type PresetId } from "../lib/presets";
import { useClipboardSense } from "../lib/clipboardSense";
import { parseAnyInvite } from "../lib/qrInvite";
import type { RemoteSession } from "../lib/session";
import { store, useSession, useStore, type Draft } from "../lib/store";
import { CopyButton, formatCode6 } from "./AppMenu";
import {
  IconArrowRight,
  IconBolt,
  IconClipboard,
  IconClose,
  IconDrop,
  IconEye,
  IconFolder,
  IconGrid,
  IconLock,
  IconMonitor,
  IconMoon,
  IconMore,
  IconPencil,
  IconPower,
  IconQr,
  IconRefresh,
  IconSearch,
  IconShield,
  IconTerminal,
  IconWarn,
} from "./Icons";
import { Popover } from "./Popover";
import { RemoteExplorerModal } from "./RemoteExplorerModal";
import { RemoteTerminalModal } from "./RemoteTerminalModal";
import { targetFromDevice, type RemoteTarget } from "../lib/remoteTools";
import { DeviceArtwork, inferDeviceKind } from "./DeviceArtwork";

/** 根据主机系统名归类，用于设备行头像差异化色彩与分类筛选 */
function osKey(os?: string): "win" | "mac" | "linux" | "android" | "ios" | "other" {
  const s = (os ?? "").toLowerCase();
  if (s.includes("win")) return "win";
  if (s.includes("mac") || s.includes("darwin") || s.includes("osx")) return "mac";
  if (s.includes("linux") || s.includes("ubuntu") || s.includes("debian") || s.includes("arch")) return "linux";
  if (s.includes("android")) return "android";
  if (s.includes("ios") || s.includes("iphone") || s.includes("ipad")) return "ios";
  return "other";
}

const PAIRING_PROBLEMS = new Set(["pairingRequired", "pairingFailed", "pairingUnavailable", "hostKeyChanged"]);

const PRESET_SHORT_ZH: Record<PresetId, string> = {
  saver: "省流",
  balanced: "均衡",
  smooth: "流畅",
  hd: "2K",
  native: "原画",
  ultra: "90Hz",
  extreme: "120Hz",
};

const PRESET_SHORT_EN: Record<PresetId, string> = {
  saver: "Save",
  balanced: "Bal",
  smooth: "60p",
  hd: "2K",
  native: "Raw",
  ultra: "90Hz",
  extreme: "120Hz",
};

const PRESET_ACCENT: Record<PresetId, string> = {
  saver: "#10b981",
  balanced: "#3b82f6",
  smooth: "#4f7cff",
  hd: "#6366f1",
  native: "#8b5cf6",
  ultra: "#c026d3",
  extreme: "#f43f5e",
};

/** 从连续弹簧进度 pos ∈ [0, PRESETS.length - 1] 同步插值出规格读数，保证轨道、滑钮、数值由同一弹簧驱动 */
function formatInterpolatedSpec(pos: number, codecLabel: string): string {
  const maxIdx = PRESETS.length - 1;
  const clamped = Math.min(maxIdx, Math.max(0, pos));
  const lo = Math.floor(clamped);
  const hi = Math.min(maxIdx, lo + 1);
  const frac = clamped - lo;
  const a = PRESETS[lo].settings;
  const b = PRESETS[hi].settings;
  const nearest = PRESETS[Math.round(clamped)].settings;
  const res = nearest.maxShort > 0 ? `${nearest.maxShort}p` : "1:1";
  const fps = Math.round(a.fps + (b.fps - a.fps) * frac);
  const kbps = a.bitrateKbps + (b.bitrateKbps - a.bitrateKbps) * frac;
  const mbpsVal = kbps / 1000;
  const mbps = mbpsVal >= 10 ? `${Math.round(mbpsVal)}` : mbpsVal % 1 === 0 ? `${mbpsVal.toFixed(0)}` : mbpsVal.toFixed(1);
  return `${res} · ${fps}fps · ${mbps} Mbps · ${codecLabel}`;
}

function QualitySlider({
  preset,
  codec,
  disabled,
  onChange,
}: {
  preset: PresetId;
  codec: keyof typeof CODEC_LABEL;
  disabled: boolean;
  onChange: (id: PresetId) => void;
}) {
  const t = useT();
  const rootRef = useRef<HTMLDivElement>(null);
  const barRef = useRef<HTMLDivElement>(null);
  const specRef = useRef<HTMLSpanElement>(null);

  const count = PRESETS.length;
  const maxIdx = count - 1;
  const activeIdx = Math.max(0, PRESETS.findIndex((p) => p.id === preset));
  const [dragging, setDragging] = useState(false);
  const [visualIdx, setVisualIdx] = useState(activeIdx);

  // 单一物理弹簧状态：轨道、液态滑钮、顶部数值读数全部由此唯一状态同步驱动（仅在拖动/回弹期间运行 RAF，静止 0 开销）
  const physRef = useRef({
    pos: activeIdx,
    vel: 0,
    target: activeIdx,
    press: 0,
    targetPress: 0,
    stretch: 0,
    tilt: 0,
    dragging: false,
    pointerDown: false,
    downClientX: 0,
    lastX: 0,
    lastTime: 0,
    raf: 0,
    lastFrame: 0,
  });
  const onChangeRef = useRef(onChange);
  onChangeRef.current = onChange;
  const presetRef = useRef(preset);
  presetRef.current = preset;
  const codecLabel = CODEC_LABEL[codec];
  const codecLabelRef = useRef(codecLabel);
  codecLabelRef.current = codecLabel;

  const paint = () => {
    const ph = physRef.current;
    const root = rootRef.current;
    const frac = Math.min(1, Math.max(0, ph.pos / maxIdx));
    const idx = Math.min(maxIdx, Math.max(0, Math.round(ph.pos)));
    const pId = PRESETS[idx]?.id ?? presetRef.current;
    const accent = PRESET_ACCENT[pId];
    if (root) {
      root.style.setProperty("--liq-pos", ph.pos.toFixed(4));
      root.style.setProperty("--liq-frac", frac.toFixed(4));
      root.style.setProperty("--liq-press", ph.press.toFixed(4));
      root.style.setProperty("--liq-stretch", Math.abs(ph.stretch).toFixed(4));
      root.style.setProperty("--liq-tilt", ph.tilt.toFixed(4));
      root.style.setProperty("--q-accent", accent);
    }
    if (specRef.current) {
      specRef.current.textContent = formatInterpolatedSpec(ph.pos, codecLabelRef.current);
    }
    setVisualIdx((prev) => (prev === idx ? prev : idx));
  };

  const stopRaf = () => {
    const ph = physRef.current;
    if (ph.raf) {
      cancelAnimationFrame(ph.raf);
      ph.raf = 0;
    }
  };

  const ensureSpring = () => {
    const ph = physRef.current;
    if (ph.raf) return;
    ph.lastFrame = performance.now();
    const step = (now: number) => {
      const dt = Math.min(0.032, Math.max(0.001, (now - ph.lastFrame) / 1000));
      ph.lastFrame = now;

      if (!ph.dragging) {
        // 统一阻尼弹簧：轨道、滑钮与数值同相回弹至目标档位
        const stiffness = 360;
        const damping = 25;
        const accel = (ph.target - ph.pos) * stiffness - ph.vel * damping;
        ph.vel += accel * dt;
        ph.pos += ph.vel * dt;
        ph.pos = Math.min(maxIdx + 0.14, Math.max(-0.14, ph.pos));
        // 速度耦合液态拉伸形变
        const targetStretch = Math.max(-0.16, Math.min(0.16, ph.vel * 0.016));
        ph.stretch += (targetStretch - ph.stretch) * Math.min(1, dt * 18);
        ph.tilt += (targetStretch * 1.4 - ph.tilt) * Math.min(1, dt * 16);
      } else {
        // 拖动静止瞬间平滑回正拉伸
        ph.stretch *= Math.pow(0.001, dt);
        ph.tilt *= Math.pow(0.001, dt);
      }

      // 按压膨起系数平滑过渡
      ph.press += (ph.targetPress - ph.press) * Math.min(1, dt * 22);
      paint();

      const settled =
        !ph.dragging &&
        Math.abs(ph.target - ph.pos) < 0.0008 &&
        Math.abs(ph.vel) < 0.002 &&
        Math.abs(ph.stretch) < 0.001 &&
        Math.abs(ph.targetPress - ph.press) < 0.002;

      if (settled) {
        ph.pos = ph.target;
        ph.vel = 0;
        ph.stretch = 0;
        ph.tilt = 0;
        ph.press = ph.targetPress;
        paint();
        ph.raf = 0;
      } else {
        ph.raf = requestAnimationFrame(step);
      }
    };
    ph.raf = requestAnimationFrame(step);
  };

  // 外部 preset 变化（点击刻度/键盘/代码重置）→ 由同一弹簧驱动平滑滑向新档位
  useEffect(() => {
    const ph = physRef.current;
    ph.target = activeIdx;
    if (!ph.dragging) {
      if (Math.abs(ph.pos - activeIdx) < 0.0008) {
        ph.pos = activeIdx;
        paint();
      } else {
        ensureSpring();
      }
    }
  }, [activeIdx]);

  // 编解码器文字变化时同步刷新读数
  useEffect(() => {
    paint();
  }, [codecLabel]);

  useEffect(() => () => stopRaf(), []);

  const rawPosFromClientX = (clientX: number) => {
    const el = barRef.current;
    if (!el) return activeIdx;
    const rect = el.getBoundingClientRect();
    if (rect.width <= 0) return activeIdx;
    const slotW = rect.width / count;
    const startX = rect.left + slotW / 2;
    const span = Math.max(1, rect.width - slotW);
    return Math.min(maxIdx, Math.max(0, ((clientX - startX) / span) * maxIdx));
  };

  const handlePointerDown = (e: React.PointerEvent<HTMLDivElement>) => {
    if (disabled || (e.pointerType === "mouse" && e.button !== 0)) return;
    e.preventDefault();
    e.currentTarget.setPointerCapture(e.pointerId);
    const ph = physRef.current;
    const nextPos = rawPosFromClientX(e.clientX);
    const snapped = Math.min(maxIdx, Math.max(0, Math.round(nextPos)));
    const nearThumb = Math.abs(nextPos - ph.pos) < 0.68;
    ph.pointerDown = true;
    ph.downClientX = e.clientX;
    ph.targetPress = 1;
    ph.target = snapped;
    ph.lastX = nextPos;
    ph.lastTime = performance.now();
    if (nearThumb) {
      // 按在滑钮附近：立刻进入零延迟跟手模式
      ph.dragging = true;
      ph.pos = nextPos;
      ph.vel = 0;
    } else {
      // 点选远处档位：交给同一弹簧丝滑飞跃，若接着拖动 >3px 则无缝切入零延迟跟手
      ph.dragging = false;
    }
    setDragging(true);
    paint();
    ensureSpring();
    const nextId = PRESETS[snapped]?.id;
    if (nextId && nextId !== presetRef.current) onChangeRef.current(nextId);
  };

  const handlePointerMove = (e: React.PointerEvent<HTMLDivElement>) => {
    const ph = physRef.current;
    if (!ph.pointerDown || disabled) return;
    if (!ph.dragging) {
      if (Math.abs(e.clientX - ph.downClientX) < 3) return;
      ph.dragging = true;
      ph.lastX = rawPosFromClientX(e.clientX);
      ph.lastTime = performance.now();
    }
    const now = performance.now();
    const nextPos = rawPosFromClientX(e.clientX);
    const dt = Math.max(0.004, (now - ph.lastTime) / 1000);
    const instVel = (nextPos - ph.lastX) / dt;
    ph.lastX = nextPos;
    ph.lastTime = now;
    ph.pos = nextPos; // 零延迟跟手
    ph.vel = Math.max(-22, Math.min(22, instVel));
    const targetStretch = Math.max(-0.18, Math.min(0.18, ph.vel * 0.015));
    ph.stretch = ph.stretch * 0.45 + targetStretch * 0.55;
    ph.tilt = ph.tilt * 0.45 + targetStretch * 1.4 * 0.55;
    const snapped = Math.min(maxIdx, Math.max(0, Math.round(nextPos)));
    ph.target = snapped;
    paint();
    const nextId = PRESETS[snapped]?.id;
    if (nextId && nextId !== presetRef.current) onChangeRef.current(nextId);
  };

  const handlePointerEnd = (e: React.PointerEvent<HTMLDivElement>) => {
    const ph = physRef.current;
    if (!ph.pointerDown) return;
    if (e.currentTarget.hasPointerCapture(e.pointerId)) {
      e.currentTarget.releasePointerCapture(e.pointerId);
    }
    const wasDragging = ph.dragging;
    ph.pointerDown = false;
    ph.dragging = false;
    ph.targetPress = 0;
    const snapped = wasDragging ? Math.min(maxIdx, Math.max(0, Math.round(ph.pos))) : ph.target;
    ph.target = snapped;
    if (wasDragging) {
      // 给一点阻尼保留的动量，松手呈现顺滑液态吸附
      ph.vel = Math.max(-10, Math.min(10, ph.vel * 0.35));
    }
    setDragging(false);
    ensureSpring();
    const nextId = PRESETS[snapped]?.id;
    if (nextId && nextId !== presetRef.current) onChangeRef.current(nextId);
  };

  const handleKeyDown = (e: React.KeyboardEvent<HTMLDivElement>) => {
    if (disabled) return;
    let next = activeIdx;
    if (e.key === "ArrowLeft" || e.key === "ArrowDown") next = Math.max(0, activeIdx - 1);
    else if (e.key === "ArrowRight" || e.key === "ArrowUp") next = Math.min(maxIdx, activeIdx + 1);
    else if (e.key === "Home") next = 0;
    else if (e.key === "End") next = maxIdx;
    else return;
    e.preventDefault();
    const nextId = PRESETS[next]?.id;
    if (nextId && nextId !== preset) onChange(nextId);
  };

  const displayPreset = PRESETS[visualIdx]?.id ?? preset;
  const accent = PRESET_ACCENT[displayPreset];
  const shortMap = getLang() === "zh" ? PRESET_SHORT_ZH : PRESET_SHORT_EN;

  return (
    <div
      className={`nt-field uu-liq-root ${dragging ? "dragging" : ""} ${disabled ? "disabled" : ""}`}
      ref={rootRef}
      style={
        {
          "--liq-pos": String(activeIdx),
          "--liq-frac": String(activeIdx / maxIdx),
          "--liq-press": "0",
          "--liq-stretch": "0",
          "--liq-tilt": "0",
          "--q-accent": accent,
        } as React.CSSProperties
      }
    >
      <div className="nt-label">
        <span className="uu-qslider-title">
          <span>{t("connect.quality")}</span>
          <span className="uu-qslider-tier-badge">{presetName(displayPreset)}</span>
        </span>
        <span className="uu-quality-spec-pill uu-liq-spec-pill" ref={specRef}>
          {formatInterpolatedSpec(activeIdx, codecLabel)}
        </span>
      </div>

      <div
        ref={barRef}
        className="uu-liq-bar"
        role="slider"
        tabIndex={disabled ? -1 : 0}
        aria-label={t("connect.quality")}
        aria-valuemin={0}
        aria-valuemax={maxIdx}
        aria-valuenow={activeIdx}
        aria-valuetext={`${presetName(displayPreset)} (${presetDesc(displayPreset)})`}
        aria-disabled={disabled}
        onPointerDown={handlePointerDown}
        onPointerMove={handlePointerMove}
        onPointerUp={handlePointerEnd}
        onPointerCancel={handlePointerEnd}
        onKeyDown={handleKeyDown}
      >
        {/* 液态光谱填充轨道（与滑钮、顶部数值共享同一 --liq-pos / --liq-frac 弹簧变量） */}
        <div className="uu-liq-fill" aria-hidden="true" />

        {/* 液态玻璃水滴底座（居中在当前槽位，按压膨起 + 拖动速度拉伸） */}
        <div className="uu-liq-droplet" aria-hidden="true" />

        {/* 单行 7 档刻度标签 */}
        <div className="uu-liq-labels">
          {PRESETS.map((p, idx) => (
            <span
              key={p.id}
              className={`uu-liq-label ${idx === visualIdx ? "active" : ""}`}
              title={presetDesc(p.id)}
            >
              {shortMap[p.id]}
            </span>
          ))}
        </div>

        {/* 液态玻璃前表面折射高光环（叠加于标签之上，保证文字清晰同时呈现通透玻璃反射） */}
        <div className="uu-liq-lens-rim" aria-hidden="true" />
      </div>
    </div>
  );
}

/** 规范化局域网 / Tailscale 直连地址（兼容已带端口的 `ip:port`、裸 IP、IPv6 及自愈重复端口） */
export function formatDirectEndpoint(rawAddr: string, defaultPort = 4434): string {
  let s = rawAddr.trim();
  if (!s) return "";
  if (s.startsWith("[") && s.includes("]:")) {
    const closeIdx = s.indexOf("]:");
    const inside = s.slice(1, closeIdx);
    if (inside.split(":").length - 1 === 1) {
      s = inside;
    } else {
      return s;
    }
  }
  while (true) {
    const lastColon = s.lastIndexOf(":");
    if (lastColon <= 0) break;
    const lastPort = Number(s.slice(lastColon + 1));
    if (!Number.isInteger(lastPort) || lastPort < 1 || lastPort > 65535) break;
    const head = s.slice(0, lastColon);
    const prevColon = head.lastIndexOf(":");
    if (prevColon > 0 && !head.startsWith("[") && !head.slice(0, prevColon).includes(":")) {
      const firstPort = Number(head.slice(prevColon + 1));
      if (Number.isInteger(firstPort) && firstPort >= 1 && firstPort <= 65535) {
        s = head;
        continue;
      }
    }
    break;
  }
  if (s.startsWith("[")) {
    return s.includes("]:") ? s : `${s}:${defaultPort}`;
  }
  const colons = s.split(":").length - 1;
  if (colons === 0) return `${s}:${defaultPort}`;
  if (colons === 1) return s;
  return `[${s}]:${defaultPort}`;
}

export function ConnectView() {
  const t = useT();
  const app = useStore((s) => s.app);
  const tray = useStore((s) => s.tray);
  const draft = useStore((s) => s.draft);
  const server = useStore((s) => s.server);
  const serverProblem = useStore((s) => s.serverProblem);
  const decoders = useStore((s) => s.decoders);
  const devices = useStore((s) => s.devices);
  const inputs = useRef<(HTMLInputElement | null)[]>([]);
  const [importOpen, setImportOpen] = useState(false);
  const [importText, setImportText] = useState("");
  const [importNotice, setImportNotice] = useState<{ ok: boolean; text: string } | null>(null);
  const [connectMode, setConnectMode] = useState<"relay" | "direct">(() =>
    store.get().skipRelayOnboarding ? "direct" : "relay",
  );
  const [directAddr, setDirectAddr] = useState("");
  const [scanningLan, setScanningLan] = useState(false);
  const lanHosts = useStore((s) => s.lanHosts);
  const setLanHosts = store.setLanHosts;
  const [lanScanned, setLanScanned] = useState(false);

  const openHostQr = async () => {
    setImportNotice(null);
    const ok = await openHostQrModal();
    if (!ok) {
      setImportNotice({ ok: false, text: t("hostCard.qrUnavailable") });
    }
  };

  useEffect(() => {
    if (!draft) store.newTab();
  }, [draft]);

  const busy = draft?.busy ?? false;
  const error = draft?.error ?? null;

  useEffect(() => {
    const digits = store.get().draft?.digits ?? [];
    const i = digits.findIndex((d) => !d);
    inputs.current[i < 0 ? 5 : i]?.focus();
  }, []);

  // 桌面端打开连接页时自动静默搜索同局域网设备（参考 Moonlight 零配置直连体验，无需手动切换或配置 Tailscale）
  const autoScannedRef = useRef(false);
  useEffect(() => {
    if (api.kind !== "desktop" || autoScannedRef.current) return;
    autoScannedRef.current = true;
    let cancelled = false;
    setScanningLan(true);
    void (async () => {
      try {
        const hints = (await api.peerDirectHints?.().catch(() => [])) ?? [];
        const hosts = await api.discoverLan(450, hints);
        if (!cancelled) {
          setLanHosts(hosts);
          setLanScanned(true);
        }
      } catch {
        // 静默忽略首次自动发现异常，用户可随时点击重新搜索
      } finally {
        if (!cancelled) setScanningLan(false);
      }
    })();
    return () => {
      cancelled = true;
    };
  }, []);
  useEffect(() => {
    if (!busy && error && !PAIRING_PROBLEMS.has(error.kind)) inputs.current[5]?.focus();
  }, [busy, error]);

  const selfHostCode = tray?.hostCode != null ? String(tray.hostCode).padStart(6, "0") : null;
  const { suggestion: clipHint, dismiss: dismissClipHint } = useClipboardSense([selfHostCode, tray?.pairing, tray?.permanentPairing], Boolean(draft) && !busy, tray?.directAddrs?.length ? tray.directAddrs : (app?.directAddrs ?? []));

  if (!draft) return null;
  const { digits, preset, pairing } = draft;
  const codec = bestCodec(decoders);
  const code = digits.join("");
  const ready = /^\d{6}$/.test(code) && code[0] !== "0";
  const directReady = directAddr.trim().length > 0;
  const online = server.state === "connected";
  const known = ready ? devices.find((d) => d.code === code) : undefined;

  const pairingProblem = error && PAIRING_PROBLEMS.has(error.kind);
  const showPairing = pairingProblem || pairing.length > 0;
  const pairingReady = /^\d{6}$/.test(pairing);

  const setFrom = (start: number, text: string) => {
    const only = text.replace(/\D/g, "");
    if (!only) return;
    const next = [...digits];
    let i = start;
    let used = 0;
    for (const ch of only) {
      if (i > 5) break;
      next[i++] = ch;
      used++;
    }
    const rest = only.slice(used);
    const patch: Partial<Draft> = { digits: next, error: null };
    if (start === 0 && rest.length === 6) patch.pairing = rest;
    store.patchDraft(patch);
    inputs.current[Math.min(i, 5)]?.focus();
  };

  const pasteCode = async () => {
    try {
      const text = await api.localClipboardText();
      if (text.trim()) setFrom(0, text.trim());
    } catch {
      // ignore
    }
  };

  const scanLan = async () => {
    if (scanningLan) return;
    setScanningLan(true);
    setLanScanned(false);
    try {
      const hints = (await api.peerDirectHints?.().catch(() => [])) ?? [];
      const hosts = await api.discoverLan(450, hints);
      setLanHosts(hosts);
      setLanScanned(true);
    } catch (ex) {
      setImportNotice({ ok: false, text: problemText(toProblem(ex)) });
    } finally {
      setScanningLan(false);
    }
  };

  const connectDirectHost = (targetAddr: string, hostKey?: string) => {
    const addr = formatDirectEndpoint(targetAddr);
    if (!addr || busy) return;
    if (directAddr.trim() && directAddr.trim() !== addr) {
      setDirectAddr(addr);
    }
    void openDirectSession(addr, presetSettings(preset, codec), {
      pairing: pairingReady ? pairing : null,
      ...(hostKey ? { hostKey } : {}),
    });
  };

  const connect = () => {
    if (busy) return;
    if (connectMode === "direct") {
      if (!directReady) return;
      connectDirectHost(directAddr);
      return;
    }
    if (!ready || !online) return;
    void openSession(code, presetSettings(preset, codec), { pairing: pairingReady ? pairing : null });
  };

  const pasteImportText = async () => {
    setImportNotice(null);
    try {
      const text = await api.localClipboardText();
      if (text.trim()) setImportText(text.trim());
    } catch (ex) {
      setImportNotice({ ok: false, text: problemText(toProblem(ex)) });
    }
  };

  const applyImport = async () => {
    const trimmed = importText.trim();
    if (!trimmed) return;
    setImportNotice(null);
    try {
      if (/^airhand-cfg:\/\//i.test(trimmed) && api.shareConfig) {
        if (app?.addressesLocked) {
          setImportNotice({ ok: false, text: t("qr.importInvalid") });
          return;
        }
        const res = await api.shareConfig.importText(trimmed);
        store.setApp(res.app);
        setImportText("");
        setImportNotice({
          ok: true,
          text: t(res.scandropUpdated ? "shareCfg.importedDrop" : "qr.importShareCfgOk", {
            servers: res.serversImported,
          }),
        });
        return;
      }

      const parsed = parseAnyInvite(trimmed);
      if (!parsed) {
        setImportNotice({ ok: false, text: t("qr.importInvalid") });
        return;
      }
      if (parsed.kind === "server") {
        if (!api.saveServers || !app || app.addressesLocked) {
          setImportNotice({ ok: false, text: t("qr.importInvalid") });
          return;
        }
        const list = app.servers ?? (app.server ? [{ name: app.server, addr: app.server, fp: app.serverFp ?? "" }] : []);
        const entry = { name: parsed.name || parsed.addr, addr: parsed.addr, fp: parsed.fp ?? "" };
        const lower = entry.addr.toLowerCase();
        const next = [...list.filter((s) => s.addr.toLowerCase() !== lower), entry];
        const updated = await api.saveServers(next, entry.addr);
        store.setApp(updated);
        setImportText("");
        setImportNotice({ ok: true, text: t("qr.importServerOk") });
        return;
      }
      if (parsed.kind === "webdav") {
        if (!api.webdav || app?.addressesLocked || app?.authRequired) {
          setImportNotice({ ok: false, text: t("qr.importInvalid") });
          return;
        }
        const existing = await api.webdav.loadConfig();
        await api.webdav.saveConfig({
          ...existing,
          url: parsed.url,
          username: parsed.username ?? existing.username,
          password: parsed.password ?? existing.password,
          remoteFile: parsed.remoteFile ?? existing.remoteFile,
        });
        setImportText("");
        setImportNotice({ ok: true, text: t("qr.importWebDavOk") });
        return;
      }
      if (parsed.kind === "scandropServer") {
        if (!api.scandrop || app?.addressesLocked) {
          setImportNotice({ ok: false, text: t("qr.importInvalid") });
          return;
        }
        await api.scandrop.saveUrl(parsed.url);
        setImportText("");
        setImportNotice({ ok: true, text: t("qr.importScanDropOk") });
        return;
      }
      if (parsed.kind === "scandropRoom") {
        if (!api.scandrop?.joinRoom) {
          setImportNotice({ ok: false, text: t("qr.importInvalid") });
          return;
        }
        const m = parsed.url.match(/#(?:.*&)?k=([A-Za-z0-9_-]+)/);
        if (!m?.[1]) {
          setImportNotice({ ok: false, text: t("qr.importInvalid") });
          return;
        }
        await api.scandrop.joinRoom(parsed.roomId, m[1]);
        setImportText("");
        setImportNotice({ ok: true, text: t("qr.importScanDropRoomOk", { room: parsed.roomId }) });
        return;
      }
      if (parsed.kind === "device") {
        let switchedServer = false;
        if (
          !app?.addressesLocked &&
          parsed.server &&
          api.saveServers &&
          app &&
          parsed.server.toLowerCase() !== (app.activeServer || app.server).toLowerCase()
        ) {
          const list = app.servers ?? (app.server ? [{ name: app.server, addr: app.server, fp: app.serverFp ?? "" }] : []);
          const entry = { name: parsed.server, addr: parsed.server, fp: parsed.fp ?? "" };
          const lower = entry.addr.toLowerCase();
          const next = [...list.filter((s) => s.addr.toLowerCase() !== lower), entry];
          const updated = await api.saveServers(next, entry.addr);
          store.setApp(updated);
          switchedServer = true;
        }
        if (parsed.sdRoom && parsed.sdKey && api.scandrop?.joinRoom) {
          void api.scandrop.joinRoom(parsed.sdRoom, parsed.sdKey).catch(() => {});
        }
        store.patchDraft({
          digits: parsed.code.split(""),
          pairing: parsed.pairing ?? "",
          error: null,
        });
        setImportText("");
        if (switchedServer) {
          setImportNotice({ ok: true, text: t("qr.importDeviceSwitched") });
        } else {
          setImportOpen(false);
          if (online) {
            void openSession(parsed.code, presetSettings(preset, codec), { pairing: parsed.pairing ?? null });
          }
        }
        return;
      }
      setImportNotice({ ok: false, text: t("qr.importInvalid") });
    } catch (ex) {
      setImportNotice({ ok: false, text: problemText(toProblem(ex)) });
    }
  };

  const showHostPanel = api.kind === "desktop" && !!tray && (tray.showsHost || tray.serviceMode);

  return (
    <div className={`uu-workbench uu-workbench-fill ${showHostPanel ? "two-col" : "single-col"}`}>
      {showHostPanel && <ThisPcPanel onShowQr={() => void openHostQr()} />}

      <section className="st-card uu-panel uu-connect-panel">
        <div className="uu-panel-head">
          <div className="uu-panel-title-wrap">
            <span className="uu-panel-badge accent">
              <IconBolt size={15} />
            </span>
            <div>
              <h2 className="uu-panel-title">{t("connect.title")}</h2>
              <p className="uu-panel-sub">
                {t(connectMode === "direct" ? "connect.directShortHint" : "connect.shortHint")}
              </p>
            </div>
          </div>
          {!app?.addressesLocked && !app?.authRequired && (
            <button
              type="button"
              className={`chip-btn ${importOpen ? "accent" : ""}`}
              onClick={() => {
                setImportOpen((v) => !v);
                setImportNotice(null);
              }}
            >
              <IconQr size={13} />
              <span>{t("qr.importShort")}</span>
            </button>
          )}
        </div>

        <div className="uu-panel-body">
          {clipHint && (
            <div
              className="uu-pairing-box"
              style={{ marginBottom: 10, borderColor: "var(--accent)" }}
              role="status"
            >
              <div className="uu-pairing-meta">
                <span className="uu-code-label">
                  {t("clipSense.detected", { target: clipHint.label })}
                  {clipHint.hasPairing ? t("clipSense.withPairing") : ""}
                </span>
              </div>
              <div className="uu-pairing-actions">
                <button
                  type="button"
                  className="chip-btn accent"
                  disabled={busy}
                  onClick={() => {
                    const target = clipHint.target;
                    dismissClipHint();
                    if (target.kind === "direct") {
                      void openDirectSession(target.addr, presetSettings(preset, codec), { pairing: target.pairing ?? null });
                    } else {
                      void openSession(target.code, presetSettings(preset, codec), { pairing: target.pairing ?? null });
                    }
                  }}
                >
                  {t("clipSense.connectNow")}
                </button>
                <button type="button" className="chip-btn" onClick={dismissClipHint}>
                  {t("clipSense.dismiss")}
                </button>
              </div>
            </div>
          )}
          <div className="segmented" style={{ marginBottom: 10 }}>
            <button
              type="button"
              className={connectMode === "relay" ? "active" : ""}
              disabled={busy}
              onClick={() => setConnectMode("relay")}
            >
              {t("connect.modeRelay")}
            </button>
            <button
              type="button"
              className={connectMode === "direct" ? "active" : ""}
              disabled={busy}
              onClick={() => setConnectMode("direct")}
            >
              {t("connect.modeDirect")}
            </button>
          </div>

          {connectMode === "relay" ? (
            <div className="nt-field">
              <div className="nt-label">
                <span>
                  {t("connect.code")}
                  {known && <span className="nt-known">{t("devices.known", { name: deviceTitle(known) })}</span>}
                </span>
                <div className="uu-code-tools">
                  {code.length === 0 && !busy && (
                    <button type="button" className="text-btn uu-inline-link" onClick={() => void pasteCode()}>
                      <IconClipboard size={12} />
                      <span>{t("qr.paste")}</span>
                    </button>
                  )}
                  {code.length > 0 && !busy && (
                    <button type="button" className="text-btn" onClick={() => (resetDraft(), inputs.current[0]?.focus())}>
                      {t("connect.clear")}
                    </button>
                  )}
                </div>
              </div>
              <div
                className={`code-inputs ${error ? "invalid" : ""}`}
                onPaste={(e) => (e.preventDefault(), setFrom(0, e.clipboardData.getData("text")))}
              >
                {digits.map((d, i) => (
                  <input
                    key={i}
                    ref={(el) => {
                      inputs.current[i] = el;
                    }}
                    className={`code-box ${d ? "filled" : ""} ${i === 3 ? "gap" : ""}`}
                    value={d}
                    inputMode="numeric"
                    autoComplete="off"
                    maxLength={1}
                    disabled={busy}
                    aria-label={`${t("connect.code")} ${i + 1}`}
                    onFocus={(e) => e.target.select()}
                    onChange={(e) => {
                      const v = e.target.value;
                      if (v.length > 1) return setFrom(i, v);
                      if (/^\d$/.test(v)) setFrom(i, v);
                    }}
                    onKeyDown={(e) => {
                      if (e.key === "Backspace") {
                        e.preventDefault();
                        const next = [...digits];
                        if (next[i]) next[i] = "";
                        else if (i > 0) {
                          next[i - 1] = "";
                          inputs.current[i - 1]?.focus();
                        }
                        store.patchDraft({ digits: next, error: null });
                      } else if (e.key === "Delete") {
                        e.preventDefault();
                        const next = [...digits];
                        next[i] = "";
                        store.patchDraft({ digits: next, error: null });
                      } else if (e.key === "ArrowLeft" && i > 0) inputs.current[i - 1]?.focus();
                      else if (e.key === "ArrowRight" && i < 5) inputs.current[i + 1]?.focus();
                      else if (e.key === "Home") inputs.current[0]?.focus();
                      else if (e.key === "End") inputs.current[5]?.focus();
                      else if (e.key === "Enter") connect();
                    }}
                  />
                ))}
              </div>
              {api.kind === "desktop" && lanHosts.length > 0 && (
                <div className="uu-scan-list" style={{ marginTop: 10 }}>
                  <div className="nt-label" style={{ marginBottom: 4 }}>
                    <span className="muted small">{t("connect.lanNearbyTitle")}</span>
                    <button
                      type="button"
                      className="text-btn"
                      disabled={scanningLan || busy}
                      onClick={() => void scanLan()}
                    >
                      {t(scanningLan ? "connect.scanningLan" : "connect.scanLan")}
                    </button>
                  </div>
                  {lanHosts.map((h) => {
                    const primary = h.addrs[0];
                    const target = primary ? formatDirectEndpoint(primary, h.directPort) : "";
                    const hostOnly = (primary || "").replace(/^\[/, "").split("]")[0].split(":")[0];
                    const octets = hostOnly.split(".");
                    const looksTailscale =
                      (octets.length === 4 && Number(octets[0]) === 100 && Number(octets[1]) >= 64 && Number(octets[1]) <= 127) ||
                      (primary || "").toLowerCase().includes("fd7a:115c:a1e0:");
                    const effectiveKind = looksTailscale ? "tailscale" : h.pathKind;
                    const kindLabel =
                      effectiveKind === "tailscale"
                        ? t("session.pathTailscale")
                        : effectiveKind === "lan"
                          ? t("session.pathLan")
                          : t("session.pathP2p");
                    return (
                      <button
                        key={h.hostKey}
                        type="button"
                        className="uu-scan-host"
                        disabled={busy || !target}
                        onClick={() => {
                          if (!target) return;
                          setDirectAddr(target);
                          connectDirectHost(target, h.hostKey);
                        }}
                      >
                        <span className="uu-scan-host-main">
                          <span className="uu-scan-host-name">{h.hostName}</span>
                          <code className="uu-scan-host-addr">{target}</code>
                        </span>
                        <span className={`uu-addr-tag ${effectiveKind}`}>{kindLabel}</span>
                      </button>
                    );
                  })}
                </div>
              )}
            </div>
          ) : (
            <div className="nt-field">
              <div className="nt-label">
                <span>{t("connect.directAddr")}</span>
                <button
                  type="button"
                  className="chip-btn"
                  disabled={scanningLan || busy}
                  onClick={() => void scanLan()}
                >
                  <IconSearch size={12} />
                  <span>{t(scanningLan ? "connect.scanningLan" : "connect.scanLan")}</span>
                </button>
              </div>
              <input
                className={`uu-direct-input ${error ? "invalid" : ""}`}
                value={directAddr}
                autoComplete="off"
                placeholder={t("connect.directPlaceholder")}
                disabled={busy}
                aria-label={t("connect.directAddr")}
                onChange={(e) => {
                  setDirectAddr(e.target.value);
                  if (error) store.patchDraft({ error: null });
                }}
                onKeyDown={(e) => {
                  if (e.key === "Enter") connect();
                }}
              />
              <div className="preset-desc muted small">{t("connect.directHint")}</div>
              {lanHosts.length > 0 && (
                <div className="uu-scan-list">
                  {lanHosts.map((h) => {
                    const primary = h.addrs[0];
                    const target = primary ? formatDirectEndpoint(primary, h.directPort) : "";
                    const hostOnly = (primary || "").replace(/^\[/, "").split("]")[0].split(":")[0];
                    const octets = hostOnly.split(".");
                    const looksTailscale =
                      (octets.length === 4 && Number(octets[0]) === 100 && Number(octets[1]) >= 64 && Number(octets[1]) <= 127) ||
                      (primary || "").toLowerCase().includes("fd7a:115c:a1e0:");
                    const effectiveKind = looksTailscale ? "tailscale" : h.pathKind;
                    const kindLabel =
                      effectiveKind === "tailscale"
                        ? t("session.pathTailscale")
                        : effectiveKind === "lan"
                          ? t("session.pathLan")
                          : t("session.pathP2p");
                    return (
                      <button
                        key={h.hostKey}
                        type="button"
                        className="uu-scan-host"
                        disabled={busy || !target}
                        onClick={() => {
                          if (!target) return;
                          setDirectAddr(target);
                          connectDirectHost(target, h.hostKey);
                        }}
                      >
                        <span className="uu-scan-host-main">
                          <span className="uu-scan-host-name">{h.hostName}</span>
                          <code className="uu-scan-host-addr">{target}</code>
                        </span>
                        <span className={`uu-addr-tag ${effectiveKind}`}>{kindLabel}</span>
                      </button>
                    );
                  })}
                </div>
              )}
              {lanScanned && lanHosts.length === 0 && (
                <div className="onboarding-preview" style={{ marginTop: 8 }}>
                  <div className="am-row-line" style={{ marginBottom: 4 }}>
                    <span className="am-label">{t("connect.lanTipTitle")}</span>
                    <button
                      type="button"
                      className="chip-btn"
                      disabled={scanningLan || busy}
                      onClick={() => void scanLan()}
                    >
                      <IconRefresh size={12} />
                      <span>{t("connect.scanLan")}</span>
                    </button>
                  </div>
                  <div className="muted small">1. {t("connect.lanTip1")}</div>
                  <div className="muted small">2. {t("connect.lanTip2")}</div>
                  <div className="muted small">3. {t("connect.lanTip3")}</div>
                </div>
              )}
            </div>
          )}

          {(showPairing || connectMode === "direct") && (
            <div className="nt-field">
              <div className="nt-label">
                <span>{t("connect.pairing")}</span>
              </div>
              <input
                className={`pairing-input ${pairingProblem && !pairingReady ? "invalid" : ""}`}
                value={pairing}
                inputMode="numeric"
                autoComplete="off"
                maxLength={7}
                placeholder="000 000"
                disabled={busy}
                aria-label={t("connect.pairing")}
                autoFocus={!!pairingProblem}
                onChange={(e) => store.patchDraft({ pairing: e.target.value.replace(/\D/g, "").slice(0, 6) })}
                onKeyDown={(e) => {
                  if (e.key === "Enter") connect();
                }}
              />
              <div className="preset-desc muted small">{t("connect.pairingHint")}</div>
            </div>
          )}

          <QualitySlider
            preset={preset}
            codec={codec}
            disabled={busy}
            onChange={(id) => { clearLastQuality(); store.patchDraft({ preset: id }); }}
          />

          {error && (
            <div className="error-box left" role="alert">
              <IconWarn size={15} />
              <span>{problemText(error)}</span>
            </div>
          )}
          {!online && serverProblem && (
            <div className="error-box soft" role="status">
              <span className={`dot ${server.state === "connecting" ? "connecting" : "closed"}`} />
              <span style={{ flex: 1 }}>
                {problemText(serverProblem)}
                <span className="muted small block">
                  {t(server.state === "connecting" ? "server.retrying" : "server.retryLater")}
                </span>
              </span>
              {api.kind === "desktop" && connectMode !== "direct" && (
                <button
                  type="button"
                  className="chip-btn"
                  onClick={() => {
                    setConnectMode("direct");
                    if (!lanScanned && !scanningLan) void scanLan();
                  }}
                >
                  {t("connect.switchToLan")}
                </button>
              )}
            </div>
          )}

          {!app?.addressesLocked && !app?.authRequired && importOpen && (
            <div className="nt-import-bar">
              <div className="nt-import-row">
                <input
                  className="sp-input mono"
                  value={importText}
                  onChange={(e) => setImportText(e.target.value)}
                  placeholder={app?.addressesLocked ? t("qr.importPlaceholderPrivate") : t("qr.importPlaceholderAll")}
                  spellCheck={false}
                  onKeyDown={(e) => {
                    if (e.key === "Enter") void applyImport();
                  }}
                />
                <button type="button" className="chip-btn" onClick={() => void pasteImportText()}>
                  {t("qr.paste")}
                </button>
                <button
                  type="button"
                  className="chip-btn accent"
                  disabled={!importText.trim()}
                  onClick={() => void applyImport()}
                >
                  {t("qr.importApply")}
                </button>
              </div>
              {importNotice && (
                <div className={`wd-status ${importNotice.ok ? "ok" : "err"}`}>{importNotice.text}</div>
              )}
            </div>
          )}
          {!importOpen && importNotice && (
            <div className={`wd-status ${importNotice.ok ? "ok" : "err"}`}>{importNotice.text}</div>
          )}
        </div>

        <div className="uu-panel-foot">
          <button
            type="button"
            className="primary-btn uu-connect-btn"
            disabled={connectMode === "direct" ? !directReady || busy : !ready || busy || !online}
            onClick={connect}
          >
            {busy ? <span className="spinner" /> : <IconBolt size={17} />}
            <span>
              {busy
                ? t("connect.busy")
                : connectMode === "direct"
                  ? t("connect.directGo")
                  : !online
                    ? t("connect.waitServer")
                    : t("connect.go")}
            </span>
          </button>
        </div>
      </section>
    </div>
  );
}

function classifyDirectAddrTag(addr: string): { kind: "lan" | "tailscale" | "v6"; label: string } {
  const lower = addr.toLowerCase();
  if (lower.includes("fd7a:115c:a1e0:")) return { kind: "tailscale", label: "Tailscale v6" };
  if (addr.startsWith("[")) return { kind: "v6", label: "IPv6" };
  const host = addr.split(":")[0];
  const parts = host.split(".");
  if (parts.length === 4) {
    const a = Number(parts[0]);
    const b = Number(parts[1]);
    if (a === 100 && b >= 64 && b <= 127) return { kind: "tailscale", label: "Tailscale" };
  }
  return { kind: "lan", label: "LAN" };
}

/** 左面板：允许控制本机（设置中心同款卡片行结构，与右侧远程连接卡片等高铺满） */
function ThisPcPanel({ onShowQr }: { onShowQr: () => void }) {
  const t = useT();
  const app = useStore((s) => s.app);
  const account = useStore((s) => s.account);
  const tray = useStore((s) => s.tray);
  const [revealPairing, setRevealPairing] = useState(false);
  const [revealPermanent, setRevealPermanent] = useState(false);
  const [editingPermanent, setEditingPermanent] = useState(false);
  const [permanentDraft, setPermanentDraft] = useState("");
  const lockSwitchId = useId();
  const autoSwitchId = useId();
  const sleepSwitchId = useId();

  if (!tray) return null;

  const hostState =
    tray.serviceMode && !tray.serviceRunning
      ? "offline"
      : tray.hostServer.state === "connected"
        ? "connected"
        : tray.hostServer.state === "connecting"
          ? "connecting"
          : "offline";

  const statusText =
    tray.serviceMode && !tray.serviceRunning
      ? t("hostCard.serviceStopped")
      : tray.serviceMode && tray.serviceElsewhere
        ? t("hostCard.serviceElsewhere")
        : hostState === "connected"
          ? t("hostCard.online")
          : hostState === "connecting"
            ? t("hostCard.connecting")
            : t("hostCard.offline");

  const controlledName = tray.controllerNames?.[0]?.trim() || `${tray.controllerCount}`;

  return (
    <section className="st-card uu-panel uu-host-panel">
      <div className="uu-panel-head">
        <div className="uu-panel-title-wrap">
          <span className="uu-panel-badge">
            <IconMonitor size={15} />
          </span>
          <div>
            <h2 className="uu-panel-title">{t("hostCard.allowTitle")}</h2>
            <p className="uu-panel-sub">{app?.hostname || t("common.thisComputer")}</p>
          </div>
        </div>
        <div className={`nt-status-pill ${hostState}`}>
          <span className={`dot ${hostState === "connected" ? "live" : hostState === "connecting" ? "connecting" : "closed"}`} />
          <span>{statusText}</span>
        </div>
      </div>

      {tray.serviceMode && !tray.serviceRunning ? (
        <div className="uu-panel-body uu-service-stopped">
          <p className="muted small">{t("hostCard.serviceStopped")}</p>
          <button type="button" className="btn btn-primary" onClick={() => void api.tray?.action("start_service")}>
            {t("tray.startService")}
          </button>
        </div>
      ) : (
        <div className="uu-panel-body">
          <div className="uu-code-block">
            <span className="uu-code-label">{t("hostCard.code")}</span>
            <div className="uu-code-main-row">
              <code className="uu-big-code">{tray.hostCode !== null ? formatCode6(tray.hostCode) : "— — —"}</code>
              {tray.hostCode !== null && (
                <div className="uu-code-actions">
                  <button type="button" className="chip-btn accent" onClick={onShowQr} title={t("qr.hostTitle")}>
                    <IconQr size={13} />
                    <span>{t("qr.shareHostBtn")}</span>
                  </button>
                  <CopyButton text={String(tray.hostCode).padStart(6, "0")} />
                </div>
              )}
            </div>
          </div>

          {((tray.directAddrs?.length ?? 0) > 0 || (app?.directAddrs?.length ?? 0) > 0) && (
            <div className="uu-direct-box">
              <span className="uu-code-label">{t("hostCard.directAddrs")}</span>
              <div className="uu-addr-list">
                {(tray.directAddrs && tray.directAddrs.length > 0 ? tray.directAddrs : (app?.directAddrs ?? [])).map((addr) => {
                  const tag = classifyDirectAddrTag(addr);
                  return (
                    <div key={addr} className="uu-addr-pill">
                      <span className={`uu-addr-tag ${tag.kind}`}>{tag.label}</span>
                      <code className="uu-addr-text">{addr}</code>
                      <CopyButton text={addr} compact />
                    </div>
                  );
                })}
              </div>
            </div>
          )}

          {tray.showsHost && (
            <div className="uu-pairing-box">
              <div className="uu-pairing-meta">
                <span className="uu-code-label">
                  {t("hostCard.pairing")}
                  {tray.paired > 0 && <span className="nt-host-paired-count"> · {t("tray.pairedReady", { count: tray.paired })}</span>}
                </span>
                {tray.pairingLocked ? (
                  <span className="badge err">{t("tray.pairingLocked")}</span>
                ) : tray.pairing ? (
                  <code className="uu-sub-code">
                    {tray.paired === 0 || revealPairing ? formatCode6(tray.pairing) : "••• •••"}
                  </code>
                ) : (
                  <span className="muted small">—</span>
                )}
              </div>
              <div className="uu-pairing-actions">
                {tray.pairingLocked ? (
                  <button type="button" className="chip-btn accent" onClick={() => void api.tray?.action("new_pairing")}>
                    {t("tray.newPairing")}
                  </button>
                ) : (
                  tray.pairing && (
                    <>
                      {tray.paired > 0 && (
                        <button
                          type="button"
                          className="icon-btn"
                          title={t(revealPairing ? "hostCard.hidePairing" : "hostCard.showPairing")}
                          onClick={() => setRevealPairing((v) => !v)}
                        >
                          <IconEye size={14} />
                        </button>
                      )}
                      <CopyButton text={tray.pairing} compact />
                      <button
                        type="button"
                        className="icon-btn"
                        title={t("tray.newPairing")}
                        onClick={() => void api.tray?.action("new_pairing")}
                      >
                        <IconRefresh size={13} />
                      </button>
                    </>
                  )
                )}
              </div>
            </div>
          )}

          {tray.showsHost && (
            <div className="uu-pairing-box">
              <div className="uu-pairing-meta">
                <span className="uu-code-label">{t("perm.title")}</span>
                {editingPermanent ? (
                  <form
                    style={{ display: "flex", alignItems: "center", gap: 6, marginTop: 2 }}
                    onSubmit={(e) => {
                      e.preventDefault();
                      const digits = permanentDraft.replace(/\D/g, "");
                      if (digits.length !== 6) return;
                      void api.tray?.setPermanentPairing?.(digits).then(() => {
                        setEditingPermanent(false);
                        setRevealPermanent(true);
                      });
                    }}
                  >
                    <input
                      type="text"
                      inputMode="numeric"
                      maxLength={6}
                      className="input mono"
                      style={{ width: 82, height: 26, fontSize: 13, padding: "2px 6px" }}
                      placeholder={t("perm.placeholder")}
                      value={permanentDraft}
                      onChange={(e) => setPermanentDraft(e.target.value.replace(/\D/g, "").slice(0, 6))}
                      autoFocus
                    />
                    <button type="submit" className="chip-btn accent">{t("perm.save")}</button>
                    <button type="button" className="chip-btn" onClick={() => setEditingPermanent(false)}>
                      {t("confirm.cancel")}
                    </button>
                  </form>
                ) : tray.permanentPairing ? (
                  <code className="uu-sub-code">
                    {revealPermanent ? formatCode6(tray.permanentPairing) : "••• •••"}
                  </code>
                ) : (
                  <span className="muted small">{t("perm.off")}</span>
                )}
              </div>
              {!editingPermanent && (
                <div className="uu-pairing-actions">
                  {tray.permanentPairing ? (
                    <>
                      <button
                        type="button"
                        className="icon-btn"
                        title={t(revealPermanent ? "perm.hide" : "perm.show")}
                        onClick={() => setRevealPermanent((v) => !v)}
                      >
                        <IconEye size={14} />
                      </button>
                      <CopyButton text={tray.permanentPairing} compact />
                      <button
                        type="button"
                        className="chip-btn"
                        onClick={() => {
                          setPermanentDraft(tray.permanentPairing ?? "");
                          setEditingPermanent(true);
                        }}
                      >
                        {t("perm.edit")}
                      </button>
                      <button
                        type="button"
                        className="icon-btn"
                        title={t("perm.random")}
                        onClick={() => void api.tray?.setPermanentPairing?.("random")}
                      >
                        <IconRefresh size={13} />
                      </button>
                      <button
                        type="button"
                        className="chip-btn"
                        onClick={() => void api.tray?.setPermanentPairing?.(null)}
                      >
                        {t("perm.disable")}
                      </button>
                    </>
                  ) : (
                    <>
                      <button
                        type="button"
                        className="chip-btn accent"
                        onClick={() => {
                          setRevealPermanent(true);
                          void api.tray?.setPermanentPairing?.("random");
                        }}
                      >
                        {t("perm.enable")}
                      </button>
                      <button
                        type="button"
                        className="chip-btn"
                        onClick={() => {
                          setPermanentDraft("");
                          setEditingPermanent(true);
                        }}
                      >
                        {t("perm.custom")}
                      </button>
                    </>
                  )}
                </div>
              )}
            </div>
          )}

          {/* 设置中心式内联安全开关行，充分利用卡片中部空间 */}
          <div className="uu-inline-rows">
            {tray.lockOnEnd !== null && (
              <div className="uu-inline-row">
                <label className="st-row-main" htmlFor={lockSwitchId}>
                  <span className="st-row-title">{t("tray.lockOnEnd")}</span>
                </label>
                <input
                  id={lockSwitchId}
                  type="checkbox"
                  className="switch switch-sm"
                  checked={tray.lockOnEnd}
                  onChange={() => void api.tray?.action("lock_on_end")}
                />
              </div>
            )}
            {tray.preventSleep !== null && (
              <div className="uu-inline-row">
                <label className="st-row-main" htmlFor={sleepSwitchId}>
                  <span className="st-row-title">{t("tray.preventSleep")}</span>
                </label>
                <input
                  id={sleepSwitchId}
                  type="checkbox"
                  className="switch switch-sm"
                  checked={tray.preventSleep}
                  onChange={() => void api.tray?.action("prevent_sleep")}
                />
              </div>
            )}
            {tray.autostart !== null && (
              <div className="uu-inline-row">
                <label className="st-row-main" htmlFor={autoSwitchId}>
                  <span className="st-row-title">{t("tray.autostart")}</span>
                </label>
                <input
                  id={autoSwitchId}
                  type="checkbox"
                  className="switch switch-sm"
                  checked={tray.autostart}
                  onChange={() => void api.tray?.action("autostart")}
                />
              </div>
            )}
          </div>

          {tray.controllerCount > 0 && (
            <div className="nt-host-live-bar">
              <span className="dot live" />
              <span className="nt-host-live-text">
                {t("hostCard.controlledBy", {
                  name: tray.controllerCount > 1 ? `${controlledName} +${tray.controllerCount - 1}` : controlledName,
                })}
              </span>
              {api.scandrop && (
                <button
                  type="button"
                  className="chip-btn accent"
                  onClick={() => void api.scandrop?.openWindow().catch(() => {})}
                >
                  <IconDrop size={12} />
                  <span>{t("hostCard.sendFiles")}</span>
                </button>
              )}
            </div>
          )}
        </div>
      )}

      <div className="uu-panel-foot uu-host-foot">
        <span className="muted small">
          {app?.addressesLocked ? statusText : `${t("server.title")} · ${app?.server || "—"}`}
        </span>
        <div className="uu-foot-links">
          {account?.enabled && account?.loggedIn && (
            <button type="button" className="text-btn uu-inline-link" onClick={() => store.openSettings("sync")}>
              <IconMonitor size={13} />
              <span>{t("account.sessions.manageLink")}</span>
            </button>
          )}
          <button type="button" className="text-btn uu-inline-link" onClick={() => store.openSettings("host")}>
            <IconShield size={13} />
            <span>{t("hostCard.manage")}</span>
            <IconArrowRight size={12} />
          </button>
        </div>
      </div>
    </section>
  );
}

type OsFilter = "all" | "win" | "mac" | "linux" | "mobile";
type DevicesViewMode = "grid" | "list";

/** 设备列表页：Airhand Studio 双栏硬件工作台（左侧硬件插画网格/列表 + 右侧 330px 设备详情检视面板） */
export function MyDevices({
  onOpen,
  onViewOnly,
  onShare,
  disabled,
}: {
  onOpen: (d: SavedDevice) => void;
  onViewOnly: (d: SavedDevice) => void;
  onShare: (d: SavedDevice) => void;
  disabled: boolean;
}) {
  const t = useT();
  const rawDevices = useStore((s) => s.devices);
  const tray = useStore((s) => s.tray);
  const selfCode = tray?.hostCode != null ? String(tray.hostCode).padStart(6, "0") : null;
  const devices = selfCode ? rawDevices.filter((d) => d.code !== selfCode) : rawDevices;
  const saved = useStore((s) => s.devicesSaved);
  const sessions = useStore((s) => s.sessions);
  const [query, setQuery] = useState("");
  const [osFilter, setOsFilter] = useState<OsFilter>("all");
  const [viewMode, setViewMode] = useState<DevicesViewMode>("grid");
  const [selectedCode, setSelectedCode] = useState<string | null>(null);
  const [editing, setEditing] = useState<string | null>(null);
  const [removed, setRemoved] = useState<SavedDevice | null>(null);
  const [menuCode, setMenuCode] = useState<string | null>(null);
  const [confirmPower, setConfirmPower] = useState<{ device: SavedDevice; action: PowerAction } | null>(null);
  const [powerNotice, setPowerNotice] = useState<{ ok: boolean; text: string } | null>(null);
  const [powerBusy, setPowerBusy] = useState(false);
  const [explorerTarget, setExplorerTarget] = useState<RemoteTarget | null>(null);
  const [terminalTarget, setTerminalTarget] = useState<{ target: RemoteTarget; cwd?: string } | null>(null);

  useEffect(() => {
    if (!removed) return;
    const timer = window.setTimeout(() => setRemoved(null), 6000);
    return () => clearTimeout(timer);
  }, [removed]);

  useEffect(() => {
    if (!powerNotice) return;
    const timer = window.setTimeout(() => setPowerNotice(null), 4000);
    return () => clearTimeout(timer);
  }, [powerNotice]);

  const executePower = async (device: SavedDevice, action: PowerAction) => {
    setConfirmPower(null);
    setMenuCode(null);
    if (powerBusy) return;
    setPowerBusy(true);
    const name = deviceTitle(device);
    const label = t(`power.${action}` as const);
    setPowerNotice({ ok: true, text: t("power.sending", { name, action: label }) });
    try {
      await sendDevicePower(device, action);
      setPowerNotice({ ok: true, text: t("power.sent", { name, action: label }) });
    } catch (e) {
      setPowerNotice({ ok: false, text: t("power.failed", { action: label, reason: errorText(e) }) });
    } finally {
      setPowerBusy(false);
    }
  };

  const requestPower = (device: SavedDevice, action: PowerAction) => {
    setMenuCode(null);
    if (action === "lock") {
      void executePower(device, action);
    } else {
      setConfirmPower({ device, action });
    }
  };

  if (devices.length === 0 && !removed) {
    return (
      <div className="st-card st-empty-box">
        <div className="nt-empty-icon">
          <IconMonitor size={22} />
        </div>
        <p className="nt-empty muted small">{t(saved ? "devices.empty" : "devices.hintWeb")}</p>
      </div>
    );
  }

  const open = new Map(sessions.map((s) => [s.code, s]));
  const filtered = devices.filter((d) => {
    if (!matchDevice(d, query)) return false;
    if (osFilter === "all") return true;
    const k = osKey(d.os);
    if (osFilter === "mobile") return k === "android" || k === "ios";
    return k === osFilter;
  });

  const selectedDevice = filtered.find((d) => d.code === selectedCode) ?? filtered[0] ?? null;

  return (
    <div className="st-stack">
      <div className="uu-dir-toolbar">
        <div className="ws-subtabs" role="tablist">
          {(
            [
              { id: "all", label: t("devices.filterAll", { count: devices.length }) },
              { id: "win", label: "Windows" },
              { id: "mac", label: "macOS" },
              { id: "linux", label: "Linux" },
              { id: "mobile", label: t("devices.filterMobile") },
            ] as { id: OsFilter; label: string }[]
          ).map((item) => (
            <button
              key={item.id}
              type="button"
              role="tab"
              aria-selected={osFilter === item.id}
              className={`ws-subtab ${osFilter === item.id ? "active" : ""}`}
              onClick={() => setOsFilter(item.id)}
            >
              <span>{item.label}</span>
            </button>
          ))}
        </div>
        <div className="studio-toolbar-right">
          <div className="ws-subtabs studio-view-toggle" role="tablist" aria-label="View mode">
            <button
              type="button"
              role="tab"
              aria-selected={viewMode === "grid"}
              className={`ws-subtab ${viewMode === "grid" ? "active" : ""}`}
              onClick={() => setViewMode("grid")}
              title="硬件卡片"
            >
              <IconGrid size={13} />
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={viewMode === "list"}
              className={`ws-subtab ${viewMode === "list" ? "active" : ""}`}
              onClick={() => setViewMode("list")}
              title="紧凑列表"
            >
              <IconMonitor size={13} />
            </button>
          </div>
          <label className="nt-search uu-dir-search">
            <IconSearch size={14} />
            <input
              value={query}
              placeholder={t("devices.search")}
              onChange={(e) => setQuery(e.target.value)}
              onKeyDown={(e) => e.key === "Escape" && setQuery("")}
            />
          </label>
        </div>
      </div>

      {powerNotice && (
        <div className={`undo-bar ${powerNotice.ok ? "" : "err"}`} role="status">
          <span>{powerNotice.text}</span>
          <button type="button" className="text-btn" onClick={() => setPowerNotice(null)}>
            ✕
          </button>
        </div>
      )}

      {removed && (
        <div className="undo-bar" role="status">
          <span>{t("devices.removed", { name: deviceTitle(removed) })}</span>
          <button
            type="button"
            className="text-btn"
            onClick={() => {
              restoreDevice(removed);
              setRemoved(null);
            }}
          >
            {t("devices.undo")}
          </button>
        </div>
      )}

      {filtered.length === 0 ? (
        <div className="st-card st-empty-box">
          <p className="nt-empty muted small">{t("devices.noMatch")}</p>
        </div>
      ) : (
        <div className="desk-devices-split">
          <div className="desk-devices-main">
            {viewMode === "grid" ? (
              <div className="hw-grid">
                {filtered.map((d) => (
                  <DeviceHardwareCard
                    key={d.code}
                    d={d}
                    session={open.get(d.code)}
                    selected={selectedDevice?.code === d.code}
                    disabled={disabled}
                    onSelect={() => setSelectedCode(d.code)}
                    onOpen={() => onOpen(d)}
                  />
                ))}
              </div>
            ) : (
              <section className="st-section">
                <div className="st-section-title">
                  {t("devices.title")} · {filtered.length}
                </div>
                <div className="st-card device-row-list">
                  {filtered.map((d) => (
                    <DeviceRowItem
                      key={d.code}
                      d={d}
                      session={open.get(d.code)}
                      disabled={disabled}
                      editing={editing === d.code}
                      menuOpen={menuCode === d.code}
                      powerBusy={powerBusy}
                      onToggleMenu={() => setMenuCode((cur) => (cur === d.code ? null : d.code))}
                      onCloseMenu={() => setMenuCode((cur) => (cur === d.code ? null : cur))}
                      onSelect={() => setSelectedCode(d.code)}
                      onOpen={() => onOpen(d)}
                      onViewOnly={() => {
                        setMenuCode(null);
                        onViewOnly(d);
                      }}
                      onExplorer={() => {
                        setMenuCode(null);
                        setExplorerTarget(targetFromDevice(d));
                      }}
                      onTerminal={() => {
                        setMenuCode(null);
                        setTerminalTarget({ target: targetFromDevice(d) });
                      }}
                      onPower={(action) => requestPower(d, action)}
                      onShare={() => onShare(d)}
                      onEdit={(on) => setEditing(on ? d.code : null)}
                      onForget={() => {
                        forgetDevice(d.code);
                        setRemoved(d);
                      }}
                    />
                  ))}
                </div>
              </section>
            )}
          </div>

          {selectedDevice && (
            <DeviceDetailInspector
              d={selectedDevice}
              session={open.get(selectedDevice.code)}
              disabled={disabled}
              editing={editing === selectedDevice.code}
              powerBusy={powerBusy}
              onOpen={() => onOpen(selectedDevice)}
              onViewOnly={() => onViewOnly(selectedDevice)}
              onExplorer={() => setExplorerTarget(targetFromDevice(selectedDevice))}
              onTerminal={() => setTerminalTarget({ target: targetFromDevice(selectedDevice) })}
              onPower={(action) => requestPower(selectedDevice, action)}
              onShare={() => onShare(selectedDevice)}
              onEdit={(on) => setEditing(on ? selectedDevice.code : null)}
              onForget={() => {
                forgetDevice(selectedDevice.code);
                setRemoved(selectedDevice);
              }}
            />
          )}
        </div>
      )}

      {explorerTarget && (
        <RemoteExplorerModal
          target={explorerTarget}
          onClose={() => setExplorerTarget(null)}
          onOpenTerminal={(cwd) => {
            const tgt = explorerTarget;
            setExplorerTarget(null);
            setTerminalTarget({ target: tgt, cwd });
          }}
        />
      )}
      {terminalTarget && (
        <RemoteTerminalModal
          target={terminalTarget.target}
          initialCwd={terminalTarget.cwd}
          onClose={() => setTerminalTarget(null)}
        />
      )}
      {confirmPower && (
        <div
          className="modal-backdrop"
          data-tauri-drag-region="false"
          onPointerDown={(e) => e.target === e.currentTarget && setConfirmPower(null)}
        >
          <div className="modal" role="alertdialog" aria-modal="true">
            <div className="modal-icon">
              <IconPower size={20} />
            </div>
            <h3>{t("power.confirmTitle", { action: t(`power.${confirmPower.action}` as const) })}</h3>
            <p>
              {t("power.confirmBody", {
                name: deviceTitle(confirmPower.device),
                action: t(`power.${confirmPower.action}` as const),
              })}
            </p>
            <div className="modal-actions">
              <button className="ghost-btn" onClick={() => setConfirmPower(null)}>
                {t("confirm.cancel")}
              </button>
              <button
                className="danger-btn"
                autoFocus
                onClick={() => void executePower(confirmPower.device, confirmPower.action)}
              >
                {t("power.confirmOk", { action: t(`power.${confirmPower.action}` as const) })}
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}

function DeviceHardwareCard({
  d,
  session,
  selected,
  disabled,
  onSelect,
  onOpen,
}: {
  d: SavedDevice;
  session: RemoteSession | undefined;
  selected: boolean;
  disabled: boolean;
  onSelect: () => void;
  onOpen: () => void;
}) {
  const t = useT();
  useSession(session);
  const title = deviceTitle(d);
  const off = disabled && !session;
  const kind = inferDeviceKind(d.os, title);
  const live = session?.state === "live";
  const status = session
    ? session.state === "live"
      ? t("devices.open")
      : sessionStateText(session)
    : relativeTime(d.lastUsed, Date.now(), getLang() === "zh" ? "zh-CN" : "en");

  return (
    <div
      role="button"
      tabIndex={0}
      className={`hw-card ${selected ? "selected" : ""} ${live ? "live" : ""}`}
      onClick={onSelect}
      onDoubleClick={() => !off && onOpen()}
      onKeyDown={(e) => {
        if (e.key === "Enter" && !off) onOpen();
      }}
    >
      <div className="hw-plate">
        <DeviceArtwork kind={kind} live={live} className="hw-art" />
        <span className={`hw-led ${live ? "live" : ""}`} />
        {d.os && <span className="hw-os-tag">{d.os}</span>}
      </div>
      <div className="hw-card-body">
        <div className="hw-card-head">
          <div className="hw-card-title ellipsis">{title}</div>
          <span className="hw-card-code mono">{fmtCode(d.code)}</span>
        </div>
        <div className="hw-card-foot">
          <span className="hw-card-sub ellipsis">{status}</span>
          <button
            type="button"
            className="btn btn-sm btn-primary"
            disabled={off}
            onClick={(e) => {
              e.stopPropagation();
              onOpen();
            }}
          >
            <span>{session ? t("devices.open") : t("connect.go")}</span>
          </button>
        </div>
      </div>
    </div>
  );
}

function DeviceDetailInspector({
  d,
  session,
  disabled,
  editing,
  powerBusy,
  onOpen,
  onViewOnly,
  onExplorer,
  onTerminal,
  onPower,
  onShare,
  onEdit,
  onForget,
}: {
  d: SavedDevice;
  session: RemoteSession | undefined;
  disabled: boolean;
  editing: boolean;
  powerBusy: boolean;
  onOpen: () => void;
  onViewOnly: () => void;
  onExplorer: () => void;
  onTerminal: () => void;
  onPower: (action: PowerAction) => void;
  onShare: () => void;
  onEdit: (on: boolean) => void;
  onForget: () => void;
}) {
  const t = useT();
  useSession(session);
  const title = deviceTitle(d);
  const off = disabled && !session;
  const kind = inferDeviceKind(d.os, title);
  const live = session?.state === "live";
  const isWin = osKey(d.os) === "win";
  const isDesktop = osKey(d.os) !== "android" && osKey(d.os) !== "ios";
  const p = d.quality ? matchPreset(d.quality) : null;
  const status = session
    ? session.state === "live"
      ? t("devices.open")
      : sessionStateText(session)
    : relativeTime(d.lastUsed, Date.now(), getLang() === "zh" ? "zh-CN" : "en");

  const finish = (value: string | null) => {
    if (value !== null) renameDevice(d.code, value);
    onEdit(false);
  };

  return (
    <aside className="desk-inspector" aria-label="Device details">
      <div className="hw-plate hw-plate-lg">
        <DeviceArtwork kind={kind} live={live} className="hw-art hw-art-lg" />
        <span className={`hw-led ${live ? "live" : ""}`} />
      </div>

      <div className="insp-header">
        {editing ? (
          <input
            className="device-rename"
            autoFocus
            defaultValue={title}
            maxLength={60}
            onFocus={(e) => e.target.select()}
            onKeyDown={(e) => {
              if (e.key === "Enter") finish(e.currentTarget.value);
              else if (e.key === "Escape") finish(null);
            }}
            onBlur={(e) => finish(e.currentTarget.value)}
          />
        ) : (
          <div className="insp-title-row">
            <h3 className="ellipsis">{title}</h3>
            <button type="button" className="icon-btn" title={t("devices.rename")} onClick={() => onEdit(true)}>
              <IconPencil size={13} />
            </button>
          </div>
        )}
        <div className="insp-code-row">
          <span className="mono">{fmtCode(d.code)}</span>
          {d.os && <span className="insp-pill">{d.os}</span>}
          {live && <span className="insp-pill live">{t("devices.open")}</span>}
        </div>
      </div>

      <div className="insp-specs">
        <div className="insp-spec-row">
          <span>状态</span>
          <span>{status}</span>
        </div>
        <div className="insp-spec-row">
          <span>画质预设</span>
          <span>{d.quality ? (p ? presetName(p) : t("connect.customQuality")) : presetName("balanced")}</span>
        </div>
      </div>

      <div className="insp-actions">
        <button type="button" className="btn btn-primary insp-btn-full" disabled={off} onClick={onOpen}>
          <IconBolt size={14} />
          <span>{session ? t("devices.open") : t("connect.go")}</span>
        </button>

        <div className="insp-action-grid">
          <button type="button" className="btn btn-sm" disabled={off} onClick={onViewOnly}>
            <IconEye size={13} />
            <span>{t("viewOnly.enter")}</span>
          </button>
          <button type="button" className="btn btn-sm" onClick={onShare}>
            <IconQr size={13} />
            <span>{t("qr.shareDevice")}</span>
          </button>
          {isDesktop && (
            <>
              <button type="button" className="btn btn-sm" disabled={off} onClick={onExplorer}>
                <IconFolder size={13} />
                <span>{t("explorer.title")}</span>
              </button>
              <button type="button" className="btn btn-sm" disabled={off} onClick={onTerminal}>
                <IconTerminal size={13} />
                <span>{t("terminal.title")}</span>
              </button>
            </>
          )}
        </div>

        {isWin && (
          <div className="insp-power-box">
            <div className="insp-sub-label">远程电源</div>
            <div className="insp-power-row">
              <button type="button" className="btn btn-sm" disabled={off || powerBusy} onClick={() => onPower("lock")} title={t("power.lock")}>
                <IconLock size={13} />
                <span>{t("power.lock")}</span>
              </button>
              <button type="button" className="btn btn-sm" disabled={off || powerBusy} onClick={() => onPower("sleep")} title={t("power.sleep")}>
                <IconMoon size={13} />
                <span>{t("power.sleep")}</span>
              </button>
              <button type="button" className="btn btn-sm" disabled={off || powerBusy} onClick={() => onPower("restart")} title={t("power.restart")}>
                <IconRefresh size={13} />
                <span>{t("power.restart")}</span>
              </button>
              <button
                type="button"
                className="btn btn-sm insp-btn-danger"
                disabled={off || powerBusy}
                onClick={() => onPower("shutdown")}
                title={t("power.shutdown")}
              >
                <IconPower size={13} />
                <span>{t("power.shutdown")}</span>
              </button>
            </div>
          </div>
        )}

        <button type="button" className="btn btn-sm insp-forget-btn" onClick={onForget}>
          <IconClose size={13} />
          <span>{t("devices.forget")}</span>
        </button>
      </div>
    </aside>
  );
}

function DeviceRowItem({
  d,
  session,
  disabled,
  editing,
  menuOpen,
  powerBusy,
  onToggleMenu,
  onCloseMenu,
  onSelect,
  onOpen,
  onViewOnly,
  onExplorer,
  onTerminal,
  onPower,
  onShare,
  onEdit,
  onForget,
}: {
  d: SavedDevice;
  session: RemoteSession | undefined;
  disabled: boolean;
  editing: boolean;
  menuOpen: boolean;
  powerBusy: boolean;
  onToggleMenu: () => void;
  onCloseMenu: () => void;
  onSelect: () => void;
  onOpen: () => void;
  onViewOnly: () => void;
  onExplorer: () => void;
  onTerminal: () => void;
  onPower: (action: PowerAction) => void;
  onShare: () => void;
  onEdit: (on: boolean) => void;
  onForget: () => void;
}) {
  const t = useT();
  useSession(session);
  const title = deviceTitle(d);
  const off = disabled && !session;
  const isWin = osKey(d.os) === "win";
  const isDesktop = osKey(d.os) !== "android" && osKey(d.os) !== "ios";
  const kind = inferDeviceKind(d.os, title);
  const live = session?.state === "live";
  const status = session
    ? session.state === "live"
      ? t("devices.open")
      : sessionStateText(session)
    : relativeTime(d.lastUsed, Date.now(), getLang() === "zh" ? "zh-CN" : "en");
  const p = d.quality ? matchPreset(d.quality) : null;
  const finish = (value: string | null) => {
    if (value !== null) renameDevice(d.code, value);
    onEdit(false);
  };

  return (
    <div
      role="button"
      tabIndex={0}
      className={`st-row device-row-item ${session ? "open" : ""} ${off ? "disabled" : ""} ${editing ? "editing" : ""}`}
      title={[title !== d.name && d.name, d.os, fmtCode(d.code)].filter(Boolean).join(" · ")}
      onClick={() => {
        onSelect();
      }}
      onDoubleClick={() => !off && !editing && onOpen()}
      onKeyDown={(e) => e.key === "Enter" && !off && !editing && onOpen()}
    >
      <div className="device-row-left">
        <span className="hw-mini-plate">
          <DeviceArtwork kind={kind} live={live} className="hw-art-mini" />
        </span>
        <div className="device-meta">
          {editing ? (
            <input
              className="device-rename"
              autoFocus
              defaultValue={title}
              maxLength={60}
              onClick={(e) => e.stopPropagation()}
              onFocus={(e) => e.target.select()}
              onKeyDown={(e) => {
                e.stopPropagation();
                if (e.key === "Enter") finish(e.currentTarget.value);
                else if (e.key === "Escape") finish(null);
              }}
              onBlur={(e) => finish(e.currentTarget.value)}
            />
          ) : (
            <span className="device-name">{title}</span>
          )}
          <span className="device-sub">
            {session && <span className={`dot ${session.state}`} />}
            <span className="mono">{fmtCode(d.code)}</span>
            {d.os && ` · ${d.os}`}
            {status && ` · ${status}`}
            {!session && d.quality && ` · ${p ? presetName(p) : t("connect.customQuality")}`}
          </span>
        </div>
      </div>

      {!editing && (
        <div className="device-row-right" onClick={(e) => e.stopPropagation()}>
          <div className="menu-anchor">
            <button
              type="button"
              className={`icon-btn ${menuOpen ? "on" : ""}`}
              title={t("devices.more")}
              onClick={onToggleMenu}
            >
              <IconMore size={14} />
            </button>
            {menuOpen && (
              <Popover className="dropdown" onClose={onCloseMenu}>
                <button type="button" className="dd-item" disabled={off} onClick={onViewOnly}>
                  <span className="dd-main">
                    <IconEye size={14} />
                    <span>{t("viewOnly.enter")}</span>
                  </span>
                </button>
                {isDesktop && (
                  <>
                    <button type="button" className="dd-item" disabled={off} onClick={onExplorer}>
                      <span className="dd-main">
                        <IconFolder size={14} />
                        <span>{t("explorer.title")}</span>
                      </span>
                    </button>
                    <button type="button" className="dd-item" disabled={off} onClick={onTerminal}>
                      <span className="dd-main">
                        <IconTerminal size={14} />
                        <span>{t("terminal.title")}</span>
                      </span>
                    </button>
                  </>
                )}
                {isWin && (
                  <>
                    <div className="dd-sep" />
                    <button type="button" className="dd-item" disabled={off || powerBusy} onClick={() => onPower("lock")}>
                      <span className="dd-main">
                        <IconLock size={14} />
                        <span>{t("power.lock")}</span>
                      </span>
                    </button>
                    <button type="button" className="dd-item" disabled={off || powerBusy} onClick={() => onPower("sleep")}>
                      <span className="dd-main">
                        <IconMoon size={14} />
                        <span>{t("power.sleep")}</span>
                      </span>
                    </button>
                    <button type="button" className="dd-item" disabled={off || powerBusy} onClick={() => onPower("restart")}>
                      <span className="dd-main">
                        <IconRefresh size={14} />
                        <span>{t("power.restart")}</span>
                      </span>
                    </button>
                    <button
                      type="button"
                      className="dd-item"
                      style={{ color: "var(--err, #ef4444)" }}
                      disabled={off || powerBusy}
                      onClick={() => onPower("shutdown")}
                    >
                      <span className="dd-main">
                        <IconPower size={14} />
                        <span>{t("power.shutdown")}</span>
                      </span>
                    </button>
                  </>
                )}
              </Popover>
            )}
          </div>
          <button type="button" className="icon-btn" title={t("qr.shareDevice")} onClick={onShare}>
            <IconQr size={14} />
          </button>
          <button type="button" className="icon-btn" title={t("devices.rename")} onClick={() => onEdit(true)}>
            <IconPencil size={14} />
          </button>
          <button type="button" className="icon-btn" title={t("devices.forget")} onClick={onForget}>
            <IconClose size={14} />
          </button>
          <button type="button" className="btn btn-sm btn-primary" disabled={off} onClick={onOpen}>
            <span>{session ? t("devices.open") : t("connect.go")}</span>
          </button>
        </div>
      )}
    </div>
  );
}
