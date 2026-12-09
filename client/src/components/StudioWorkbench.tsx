// Airhand Client Studio — 桌面端「设备与工作台」主视图（1:1 对齐原型布局与视觉规范，100% 绑定真实数据与操作）
import { useEffect, useRef, useState } from "react";
import { api, type DiscoveredHost, type PowerAction, type SavedDevice } from "../lib/api";
import {
  fmtCode,
  forgetDevice,
  openDirectSession,
  openHostQrModal,
  openSession,
  renameDevice,
  restoreDevice,
  sendDevicePower,
} from "../lib/actions";
import { bestCodec } from "../lib/codec";
import { deviceTitle, matchDevice, relativeTime } from "../lib/devices";
import { getLang, useT } from "../lib/i18n";
import { errorText, problemText, sessionStateText } from "../lib/messages";
import { DEFAULT_PRESET, matchPreset, presetName, presetSettings } from "../lib/presets";
import { useClipboardSense } from "../lib/clipboardSense";
import { formatHostShareText, parseQuickTarget } from "../lib/quickParse";
import { formatDeviceInvite } from "../lib/qrInvite";
import type { RemoteSession } from "../lib/session";
import { serverStatus, store, useSession, useStore } from "../lib/store";
import { formatCode6 } from "./AppMenu";
import { formatDirectEndpoint } from "./ConnectView";
import { DeviceArtwork, inferDeviceKind } from "./DeviceArtwork";
import {
  IconBolt,
  IconCheck,
  IconClose,
  IconCopy,
  IconDrop,
  IconEye,
  IconFolder,
  IconLock,
  IconMonitor,
  IconMoon,
  IconPencil,
  IconPower,
  IconQr,
  IconRefresh,
  IconTerminal,
  IconWarn,
} from "./Icons";
import { RemoteExplorerModal } from "./RemoteExplorerModal";
import { RemoteTerminalModal } from "./RemoteTerminalModal";
import { targetFromDevice, type RemoteTarget } from "../lib/remoteTools";
import { clearLastWebSession, getDeviceThumbnail, loadLastWebSession } from "../lib/thumbnails";

type OsFilter = "all" | "win" | "mac" | "linux" | "mobile";
type ViewMode = "grid" | "list";
type QuickMode = "control" | "viewOnly" | "direct";

const PAIRING_PROBLEMS = new Set(["pairingRequired", "pairingFailed", "pairingUnavailable", "hostKeyChanged"]);

function osKey(os?: string): "win" | "mac" | "linux" | "android" | "ios" | "other" {
  const s = (os ?? "").toLowerCase();
  if (s.includes("win")) return "win";
  if (s.includes("mac") || s.includes("darwin") || s.includes("osx")) return "mac";
  if (s.includes("linux") || s.includes("ubuntu") || s.includes("debian") || s.includes("arch")) return "linux";
  if (s.includes("android")) return "android";
  if (s.includes("ios") || s.includes("iphone") || s.includes("ipad")) return "ios";
  return "other";
}

export function StudioWorkbench() {
  const t = useT();
  const app = useStore((s) => s.app);
  const tray = useStore((s) => s.tray);
  const server = useStore((s) => s.server);
  const status = useStore(serverStatus);
  const draft = useStore((s) => s.draft);
  const decoders = useStore((s) => s.decoders);
  const sessions = useStore((s) => s.sessions);
  const rawDevices = useStore((s) => s.devices);

  const selfCode = tray?.hostCode != null ? String(tray.hostCode).padStart(6, "0") : null;
  const { suggestion: clipHint, dismiss: dismissClipHint } = useClipboardSense([selfCode, tray?.pairing, tray?.permanentPairing], !draft?.busy, tray?.directAddrs?.length ? tray.directAddrs : (app?.directAddrs ?? []));
  const devices = selfCode ? rawDevices.filter((d) => d.code !== selfCode) : rawDevices;

  // Host Access Card state
  const [revealPairing, setRevealPairing] = useState(false);
  const [revealPermanent, setRevealPermanent] = useState(false);
  const [editingPermanent, setEditingPermanent] = useState(false);
  const [permanentDraft, setPermanentDraft] = useState("");
  const [copiedPermanent, setCopiedPermanent] = useState(false);
  const [copiedId, setCopiedId] = useState(false);
  const [copiedInvite, setCopiedInvite] = useState(false);
  const quickInputRef = useRef<HTMLInputElement>(null);

  // Quick Connect & Filter state
  const [quickInput, setQuickInput] = useState("");
  const [quickMode, setQuickMode] = useState<QuickMode>("control");
  const [pairingInput, setPairingInput] = useState("");
  const [pendingRetry, setPendingRetry] = useState<
    { kind: "direct"; addr: string } | { kind: "relay"; code: string; viewOnly?: boolean; quality?: ReturnType<typeof presetSettings> } | null
  >(null);
  const [quickNotice, setQuickNotice] = useState<{ ok: boolean; text: string } | null>(null);
  const [osFilter, setOsFilter] = useState<OsFilter>("all");
  const [search, setSearch] = useState("");
  const [pinnedCodes, setPinnedCodes] = useState<string[]>(() => {
    try {
      const raw = globalThis.localStorage?.getItem("airhand.pinnedDevices.v1");
      const arr = raw ? JSON.parse(raw) : [];
      return Array.isArray(arr) ? arr.filter((x): x is string => typeof x === "string") : [];
    } catch {
      return [];
    }
  });
  const togglePin = (code: string) => {
    setPinnedCodes((prev) => {
      const next = prev.includes(code) ? prev.filter((c) => c !== code) : [code, ...prev];
      try {
        globalThis.localStorage?.setItem("airhand.pinnedDevices.v1", JSON.stringify(next));
      } catch {
        // ignore
      }
      return next;
    });
  };
  const [viewMode, setViewMode] = useState<ViewMode>("grid");

  // Device Fleet & Inspector state
  const [selectedCode, setSelectedCode] = useState<string | null>(null);
  const [editing, setEditing] = useState<string | null>(null);
  const [removed, setRemoved] = useState<SavedDevice | null>(null);
  const [confirmPower, setConfirmPower] = useState<{ device: SavedDevice; action: PowerAction } | null>(null);
  const [powerNotice, setPowerNotice] = useState<{ ok: boolean; text: string } | null>(null);
  const [powerBusy, setPowerBusy] = useState(false);
  const [explorerTarget, setExplorerTarget] = useState<RemoteTarget | null>(null);
  const [terminalTarget, setTerminalTarget] = useState<{ target: RemoteTarget; cwd?: string } | null>(null);

  // LAN Discovery state (synced with global store.lanHosts so openSession fast-paths LAN too)
  const [scanningLan, setScanningLan] = useState(false);
  const lanHosts = useStore((s) => s.lanHosts);
  const [lanCollapsed, setLanCollapsed] = useState(false);
  const [onlineCodes, setOnlineCodes] = useState<Set<number>>(() => new Set());
  const [lastWebCode, setLastWebCode] = useState<string | null>(() =>
    api.kind === "web" ? (loadLastWebSession()?.code ?? null) : null,
  );

  // 跨网实时在线状态订阅（基于 resume token 防撞库 + 监听 HostOnline 实时推送）
  useEffect(() => {
    if (server.state !== "connected" || !api.checkPresence) return;
    const targets = devices
      .filter((d) => Array.isArray(d.resume) && d.resume.length === 16)
      .map((d) => ({ code: Number(d.code.replace(/\D/g, "")), resume: d.resume! }))
      .filter((t) => Number.isFinite(t.code) && t.code > 0)
      .slice(0, 32);
    if (targets.length === 0) return;
    let alive = true;
    void api
      .checkPresence(targets)
      .then((online) => {
        if (!alive) return;
        setOnlineCodes(new Set(online));
      })
      .catch(() => {});
    const unsub = api.onHostOnline((code) => {
      if (!alive) return;
      setOnlineCodes((prev) => {
        if (prev.has(code)) return prev;
        const next = new Set(prev);
        next.add(code);
        return next;
      });
    });
    return () => {
      alive = false;
      unsub();
    };
  }, [server.state, devices]);

  useEffect(() => {
    if (api.kind !== "desktop" || !api.discoverLan) return;
    let alive = true;
    void api.discoverLan(450)
      .then((found) => {
        if (!alive) return;
        const selfHost = (app?.hostname ?? "").toLowerCase();
        const list = selfHost ? found.filter((h) => h.hostName.toLowerCase() !== selfHost) : found;
        store.setLanHosts(list);
      })
      .catch(() => {});
    return () => {
      alive = false;
    };
  }, [selfCode, app?.hostname]);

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

  useEffect(() => {
    if (!quickNotice) return;
    const timer = window.setTimeout(() => setQuickNotice(null), 4500);
    return () => clearTimeout(timer);
  }, [quickNotice]);

  const online = server.state === "connected";
  const busy = draft?.busy ?? false;
  const preset = draft?.preset ?? DEFAULT_PRESET;
  const codec = bestCodec(decoders);
  const needsPairing = !!draft?.error && PAIRING_PROBLEMS.has(draft.error.kind);

  const findLanEndpointForDevice = (d: SavedDevice): string | null => {
    const keys = [deviceTitle(d).toLowerCase(), (d.name ?? "").toLowerCase()].filter(Boolean);
    const match = lanHosts.find((h) => keys.includes(h.hostName.toLowerCase()));
    return match?.addrs[0] ? formatDirectEndpoint(match.addrs[0]) : null;
  };

  const openDevice = (d: SavedDevice) => {
    const q = d.quality ?? presetSettings(preset, codec);
    setPairingInput("");
    const lanEp = findLanEndpointForDevice(d);
    if (!online && lanEp) {
      setPendingRetry({ kind: "direct", addr: lanEp });
      void openDirectSession(lanEp, q);
      return;
    }
    setPendingRetry({ kind: "relay", code: d.code, viewOnly: false, quality: q });
    void openSession(d.code, q);
  };
  const openDeviceViewOnly = (d: SavedDevice) => {
    const q = d.quality ?? presetSettings(preset, codec);
    setPairingInput("");
    const lanEp = findLanEndpointForDevice(d);
    if (!online && lanEp) {
      setPendingRetry({ kind: "direct", addr: lanEp });
      void openDirectSession(lanEp, q);
      return;
    }
    setPendingRetry({ kind: "relay", code: d.code, viewOnly: true, quality: q });
    void openSession(d.code, q, { viewOnly: true });
  };

  const shareDevice = (d: SavedDevice) => {
    try {
      const locked = !!app?.addressesLocked;
      const uri = formatDeviceInvite({
        code: d.code,
        name: deviceTitle(d),
        server: locked ? null : app?.activeServer || app?.server || null,
        fp: locked ? null : app?.serverFp || null,
      });
      store.openQrModal({
        title: t("qr.deviceTitle", { name: deviceTitle(d) }),
        subtitle: t("qr.deviceSubtitle"),
        uri,
      });
    } catch {
      // ignore invalid code
    }
  };

  const copyHostId = async () => {
    if (tray?.hostCode == null) return;
    const raw = String(tray.hostCode).padStart(6, "0");
    try {
      await navigator.clipboard.writeText(raw);
      setCopiedId(true);
      window.setTimeout(() => setCopiedId(false), 1800);
    } catch {
      // ignore
    }
  };

  const copyHostInvite = async () => {
    const addrs = tray?.directAddrs && tray.directAddrs.length > 0 ? tray.directAddrs : (app?.directAddrs ?? []);
    const text = formatHostShareText({
      hostCode: tray?.hostCode ?? null,
      directAddr: addrs[0] ?? null,
      pairing: tray && !tray.pairingLocked ? tray.pairing : null,
      online,
      lang: getLang(),
    });
    if (!text) return;
    try {
      await navigator.clipboard.writeText(text);
      setCopiedInvite(true);
      setQuickNotice({ ok: true, text: t("wb.inviteCopied") });
      window.setTimeout(() => setCopiedInvite(false), 2000);
    } catch {
      // ignore
    }
  };

  const handleQuickConnect = async () => {
    const raw = quickInput.trim();
    if (!raw) return;
    setQuickNotice(null);

    const parsed = parseQuickTarget(raw, quickMode === "direct");
    if (parsed.kind === "invalid") {
      setQuickNotice({ ok: false, text: t("wb.invalidQuick") });
      return;
    }

    const effectivePairing = parsed.pairing ?? (pairingInput.trim() || undefined);

    if (parsed.kind === "direct") {
      setPendingRetry({ kind: "direct", addr: parsed.addr });
      void openDirectSession(parsed.addr, presetSettings(preset, codec), {
        pairing: effectivePairing,
      });
      return;
    }

    // 6-digit code: if offline, try matching a saved device that is currently reachable on LAN
    if (!online) {
      const saved = devices.find((d) => d.code === parsed.code);
      const lanEp = saved ? findLanEndpointForDevice(saved) : null;
      if (lanEp) {
        setQuickNotice({ ok: true, text: t("wb.lanFastMatch", { name: deviceTitle(saved!) }) });
        setPendingRetry({ kind: "direct", addr: lanEp });
        void openDirectSession(lanEp, presetSettings(preset, codec), { pairing: effectivePairing });
        return;
      }
      setQuickNotice({ ok: false, text: t("wb.offlineNeedLan") });
      return;
    }

    setPendingRetry({ kind: "relay", code: parsed.code, viewOnly: quickMode === "viewOnly" });
    void openSession(parsed.code, presetSettings(preset, codec), {
      viewOnly: quickMode === "viewOnly",
      pairing: effectivePairing,
    });
  };

  const handlePairingRetry = async (overridePairing?: string) => {
    const pairing = (overridePairing ?? pairingInput).trim();
    if (!pairing || busy) return;
    setQuickNotice(null);
    if (pendingRetry?.kind === "direct") {
      void openDirectSession(pendingRetry.addr, presetSettings(preset, codec), { pairing });
      return;
    }
    if (pendingRetry?.kind === "relay") {
      void openSession(pendingRetry.code, pendingRetry.quality ?? presetSettings(preset, codec), {
        viewOnly: pendingRetry.viewOnly,
        pairing,
      });
      return;
    }
    if (quickInput.trim()) {
      await handleQuickConnect();
    }
  };

  const scanLan = async () => {
    if (api.kind !== "desktop" || scanningLan) return;
    setScanningLan(true);
    setLanCollapsed(false);
    try {
      const found = await api.discoverLan(800);
      const selfHost = (app?.hostname ?? "").toLowerCase();
      const list = selfHost ? found.filter((h) => h.hostName.toLowerCase() !== selfHost) : found;
      store.setLanHosts(list);
      if (list.length === 0) {
        setQuickNotice({ ok: true, text: "未在当前局域网发现其他 Airhand 主机" });
      }
    } catch (e) {
      setQuickNotice({ ok: false, text: errorText(e) });
    } finally {
      setScanningLan(false);
    }
  };

  const executePower = async (device: SavedDevice, action: PowerAction) => {
    setConfirmPower(null);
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
    if (action === "lock") void executePower(device, action);
    else setConfirmPower({ device, action });
  };

  const openMap = new Map(sessions.map((s) => [s.code, s]));
  const lanByName = new Map(lanHosts.map((h) => [h.hostName.toLowerCase(), h]));
  const filtered = devices
    .filter((d) => {
      if (!matchDevice(d, search)) return false;
      if (osFilter === "all") return true;
      const k = osKey(d.os);
      if (osFilter === "mobile") return k === "android" || k === "ios";
      return k === osFilter;
    })
    .sort((a, b) => {
      const pa = pinnedCodes.includes(a.code) ? 0 : 1;
      const pb = pinnedCodes.includes(b.code) ? 0 : 1;
      return pa - pb;
    });

  const selectedDevice = filtered.find((d) => d.code === selectedCode) ?? filtered[0] ?? null;

  const hostStatusPill =
    status === "connected"
      ? { cls: "pill-p2p", col: "var(--studio-p2p)", label: t("server.short.connected") }
      : status === "connecting"
        ? { cls: "pill-relay", col: "var(--studio-relay)", label: t("server.short.connecting") }
        : { cls: "pill-alert", col: "var(--studio-alert)", label: t(`server.short.${status}`) };

  const directAddrs = tray?.directAddrs && tray.directAddrs.length > 0 ? tray.directAddrs : (app?.directAddrs ?? []);
  const unattendedOn = tray ? (tray.preventSleep ?? tray.autostart ?? false) : false;

  return (
    <div className="desk-main">
      {clipHint && (
        <div
          className="studio-card-subtle studio-row-b"
          style={{ padding: "8px 12px", borderColor: "var(--accent)", gap: 10 }}
          role="status"
        >
          <span className="studio-sm fw-600">
            {t("clipSense.detected", { target: clipHint.label })}
            {clipHint.hasPairing && (
              <span className="studio-xs studio-t2">{t("clipSense.withPairing")}</span>
            )}
          </span>
          <div className="studio-row" style={{ gap: 6 }}>
            <button
              type="button"
              className="studio-btn studio-btn-primary studio-btn-xs"
              disabled={busy}
              onClick={() => {
                const target = clipHint.target;
                dismissClipHint();
                if (target.kind === "direct") {
                  setPendingRetry({ kind: "direct", addr: target.addr });
                  void openDirectSession(target.addr, presetSettings(preset, codec), { pairing: target.pairing });
                } else {
                  setPendingRetry({ kind: "relay", code: target.code });
                  void openSession(target.code, presetSettings(preset, codec), { pairing: target.pairing });
                }
              }}
            >
              {t("clipSense.connectNow")}
            </button>
            <button type="button" className="studio-btn studio-btn-xs" onClick={dismissClipHint}>
              {t("clipSense.dismiss")}
            </button>
          </div>
        </div>
      )}
      {api.kind === "web" && sessions.length === 0 && lastWebCode && (
        <div className="studio-card studio-row-b" style={{ padding: "10px 14px", borderColor: "var(--accent)" }}>
          <div className="studio-row" style={{ gap: 8 }}>
            <IconRefresh size={14} />
            <span className="studio-sm">{t("web.reconnectLast", { code: fmtCode(lastWebCode) })}</span>
          </div>
          <div className="studio-row" style={{ gap: 6 }}>
            <button
              type="button"
              className="studio-btn studio-btn-primary studio-btn-xs"
              onClick={() => {
                const targetCode = lastWebCode;
                setLastWebCode(null);
                void openSession(targetCode, presetSettings(preset, codec));
              }}
            >
              {t("web.reconnectBtn")}
            </button>
            <button
              type="button"
              className="studio-btn studio-btn-xs"
              onClick={() => {
                clearLastWebSession();
                setLastWebCode(null);
              }}
            >
              <IconClose size={12} />
            </button>
          </div>
        </div>
      )}
      {/* 1. Host Access Card (1:1 with airhand_client_studio.html) */}
      <div className="studio-card studio-row-b" style={{ flexWrap: "wrap", gap: 14 }}>
        <div className="studio-row" style={{ gap: 16, flexWrap: "wrap" }}>
          <div className="studio-col" style={{ gap: 3 }}>
            <span className="studio-cap">本机被控 ID</span>
            <div className="studio-row">
              <span className="mono" style={{ fontSize: 20, fontWeight: 700, letterSpacing: "0.04em" }}>
                {tray?.hostCode != null ? formatCode6(tray.hostCode) : "— — —"}
              </span>
              {tray?.hostCode != null && (
                <button type="button" className="studio-btn studio-btn-xs" onClick={() => void copyHostId()}>
                  {copiedId ? <IconCheck size={12} /> : <IconCopy size={12} />}
                  <span>{copiedId ? "已复制" : "复制"}</span>
                </button>
              )}
              {(tray?.hostCode != null || directAddrs.length > 0) && (
                <button
                  type="button"
                  className="studio-btn studio-btn-primary studio-btn-xs"
                  onClick={() => void copyHostInvite()}
                  title={t("wb.inviteCopied")}
                >
                  {copiedInvite ? <IconCheck size={12} /> : <IconCopy size={12} />}
                  <span>{copiedInvite ? "已复制邀请" : t("wb.copyInvite")}</span>
                </button>
              )}
              <button
                type="button"
                className="studio-btn studio-btn-xs"
                onClick={() => void openHostQrModal()}
                title={t("qr.hostTitle")}
              >
                <IconQr size={12} />
                <span>{t("hostCard.scanPair")}</span>
              </button>
            </div>
          </div>

          {tray?.showsHost && (
            <>
              <div className="studio-vsep" />
              <div className="studio-col" style={{ gap: 3 }}>
                <span className="studio-cap">6 位一次性密码（仅本次有效，用后自动换新）</span>
                <div className="studio-row">
                  <span className="mono fw-600" style={{ fontSize: 14, minWidth: 62 }}>
                    {tray.pairingLocked
                      ? "已锁定"
                      : tray.pairing
                        ? tray.paired === 0 || revealPairing
                          ? formatCode6(tray.pairing)
                          : "••• •••"
                        : "—"}
                  </span>
                  {tray.pairing && !tray.pairingLocked && tray.paired > 0 && (
                    <button
                      type="button"
                      className="studio-btn studio-btn-xs"
                      onClick={() => setRevealPairing((v) => !v)}
                      title={t(revealPairing ? "hostCard.hidePairing" : "hostCard.showPairing")}
                    >
                      <IconEye size={12} />
                    </button>
                  )}
                  <button
                    type="button"
                    className="studio-btn studio-btn-xs"
                    onClick={() => void api.tray?.action("new_pairing")}
                    title={t("tray.newPairing")}
                  >
                    <IconRefresh size={12} />
                  </button>
                </div>
              </div>

              <div className="studio-vsep" />
              <div className="studio-col" style={{ gap: 3 }}>
                <span className="studio-cap">永久连接码（长期免密配对）</span>
                {editingPermanent ? (
                  <form
                    className="studio-row"
                    style={{ gap: 4 }}
                    onSubmit={(e) => {
                      e.preventDefault();
                      const digits = permanentDraft.replace(/\D/g, "");
                      if (digits.length !== 6) {
                        setQuickNotice({ ok: false, text: "永久连接码需为 6 位数字" });
                        return;
                      }
                      void api.tray?.setPermanentPairing?.(digits).then(() => {
                        setEditingPermanent(false);
                        setRevealPermanent(true);
                        setQuickNotice({ ok: true, text: "永久连接码已更新" });
                      });
                    }}
                  >
                    <input
                      type="text"
                      inputMode="numeric"
                      maxLength={6}
                      className="input mono"
                      style={{ width: 76, height: 24, fontSize: 13, padding: "2px 6px" }}
                      placeholder="6位数字"
                      value={permanentDraft}
                      onChange={(e) => setPermanentDraft(e.target.value.replace(/\D/g, "").slice(0, 6))}
                      autoFocus
                    />
                    <button type="submit" className="studio-btn studio-btn-primary studio-btn-xs">
                      保存
                    </button>
                    <button
                      type="button"
                      className="studio-btn studio-btn-xs"
                      onClick={() => setEditingPermanent(false)}
                    >
                      取消
                    </button>
                  </form>
                ) : tray.permanentPairing ? (
                  <div className="studio-row">
                    <span className="mono fw-600" style={{ fontSize: 14, minWidth: 62 }}>
                      {revealPermanent ? formatCode6(tray.permanentPairing) : "••• •••"}
                    </span>
                    <button
                      type="button"
                      className="studio-btn studio-btn-xs"
                      onClick={() => setRevealPermanent((v) => !v)}
                      title={revealPermanent ? "隐藏永久连接码" : "显示永久连接码"}
                    >
                      <IconEye size={12} />
                    </button>
                    <button
                      type="button"
                      className="studio-btn studio-btn-xs"
                      onClick={() => {
                        const code = tray.permanentPairing;
                        if (!code) return;
                        void navigator.clipboard.writeText(code).catch(() => {});
                        setCopiedPermanent(true);
                        window.setTimeout(() => setCopiedPermanent(false), 1600);
                      }}
                      title="复制永久连接码"
                    >
                      {copiedPermanent ? <IconCheck size={12} /> : <IconCopy size={12} />}
                    </button>
                    <button
                      type="button"
                      className="studio-btn studio-btn-xs"
                      onClick={() => {
                        setPermanentDraft(tray.permanentPairing ?? "");
                        setEditingPermanent(true);
                      }}
                      title="自定义 6 位永久连接码"
                    >
                      修改
                    </button>
                    <button
                      type="button"
                      className="studio-btn studio-btn-xs"
                      onClick={() => void api.tray?.setPermanentPairing?.("random")}
                      title="随机换一个永久连接码"
                    >
                      <IconRefresh size={12} />
                    </button>
                    <button
                      type="button"
                      className="studio-btn studio-btn-xs"
                      onClick={() => void api.tray?.setPermanentPairing?.(null)}
                      title="关闭永久连接码（不影响已配对设备）"
                    >
                      关闭
                    </button>
                  </div>
                ) : (
                  <div className="studio-row">
                    <span className="studio-xs studio-t2">未开启</span>
                    <button
                      type="button"
                      className="studio-btn studio-btn-primary studio-btn-xs"
                      onClick={() => {
                        setRevealPermanent(true);
                        void api.tray?.setPermanentPairing?.("random");
                      }}
                    >
                      一键开启
                    </button>
                    <button
                      type="button"
                      className="studio-btn studio-btn-xs"
                      onClick={() => {
                        setPermanentDraft("");
                        setEditingPermanent(true);
                      }}
                    >
                      自定义
                    </button>
                  </div>
                )}
              </div>
            </>
          )}

          {tray && (tray.preventSleep !== null || tray.autostart !== null) && (
            <>
              <div className="studio-vsep" />
              <div className="studio-row" style={{ gap: 8 }}>
                <div className="studio-col" style={{ gap: 2 }}>
                  <span className="studio-cap">无人值守</span>
                  <span className="studio-xs studio-t2">{unattendedOn ? "防休眠已开启" : "默认策略"}</span>
                </div>
                <button
                  type="button"
                  role="switch"
                  aria-checked={unattendedOn}
                  className={`studio-switch ${unattendedOn ? "on" : ""}`}
                  onClick={() =>
                    void api.tray?.action(tray.preventSleep !== null ? "prevent_sleep" : "autostart")
                  }
                  title={tray.preventSleep !== null ? t("tray.preventSleep") : t("tray.autostart")}
                />
              </div>
            </>
          )}
        </div>

        <div className="studio-row" style={{ gap: 10 }}>
          {tray && tray.controllerCount > 0 && (
            <span className="studio-pill pill-p2p">
              <span className="studio-led" style={{ background: "var(--studio-p2p)" }} />
              <span>{t("hostCard.controlledBy", { name: tray.controllerNames?.[0] || `${tray.controllerCount}` })}</span>
            </span>
          )}
          <div style={{ textAlign: "right" }}>
            <div className="studio-row" style={{ justifyContent: "flex-end", gap: 6 }}>
              <span className={`studio-pill ${hostStatusPill.cls}`}>
                <span className="studio-led" style={{ background: hostStatusPill.col }} />
                <span>{hostStatusPill.label}</span>
              </span>
            </div>
            <div className="mono studio-xs studio-t3" style={{ marginTop: 3 }}>
              {directAddrs[0] || app?.hostname || t("common.thisComputer")}
            </div>
          </div>
        </div>
      </div>

      {/* 2. Quick Connect & Filter Bar (1:1 with airhand_client_studio.html) */}
      <div className="studio-card-subtle studio-row-b" style={{ flexWrap: "wrap", gap: 8 }}>
        <div className="studio-row" style={{ flex: 1, minWidth: 260 }}>
          <input
            ref={quickInputRef}
            className="studio-input mono"
            style={{ maxWidth: 290, flex: 1 }}
            value={quickInput}
            onChange={(e) => setQuickInput(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter") void handleQuickConnect();
            }}
            placeholder={quickMode === "direct" ? "输入 IP:端口 (如 192.168.1.8)" : t("wb.quickPlaceholder")}
          />
          <select
            className="studio-input"
            style={{ width: 124 }}
            value={quickMode}
            onChange={(e) => setQuickMode(e.target.value as QuickMode)}
          >
            <option value="control">远程控屏</option>
            <option value="viewOnly">仅观察模式</option>
            <option value="direct">局域网直连</option>
          </select>
          <button
            type="button"
            className="studio-btn studio-btn-primary studio-btn-sm"
            disabled={busy || !quickInput.trim()}
            onClick={() => void handleQuickConnect()}
          >
            <IconBolt size={13} />
            <span>{busy ? "连接中..." : "发起连接"}</span>
          </button>
          {api.kind === "desktop" && (
            <button
              type="button"
              className="studio-btn studio-btn-sm"
              disabled={scanningLan}
              onClick={() => void scanLan()}
              title="扫描局域网 Airhand 主机"
            >
              <IconRefresh size={12} />
              <span>{scanningLan ? "扫描中..." : "局域网发现"}</span>
            </button>
          )}
        </div>

        <div className="studio-row" style={{ flexWrap: "wrap" }}>
          <div className="studio-seg" role="tablist">
            {(
              [
                ["all", "全部"],
                ["win", "Win"],
                ["mac", "macOS"],
                ["linux", "Linux"],
                ["mobile", "移动"],
              ] as [OsFilter, string][]
            ).map(([k, label]) => (
              <button
                key={k}
                type="button"
                role="tab"
                aria-selected={osFilter === k}
                className={`studio-seg-btn ${osFilter === k ? "active" : ""}`}
                onClick={() => setOsFilter(k)}
              >
                {label}
              </button>
            ))}
          </div>
          <input
            className="studio-input"
            style={{ width: 138, height: 28 }}
            placeholder={t("wb.searchPlaceholder")}
            value={search}
            onChange={(e) => setSearch(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Escape") setSearch("");
              else if (e.key === "Enter" && filtered.length > 0 && !busy) {
                e.preventDefault();
                openDevice(filtered[0]);
              }
            }}
          />
          <div className="studio-seg" role="tablist">
            <button
              type="button"
              role="tab"
              aria-selected={viewMode === "grid"}
              className={`studio-seg-btn ${viewMode === "grid" ? "active" : ""}`}
              onClick={() => setViewMode("grid")}
            >
              网格
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={viewMode === "list"}
              className={`studio-seg-btn ${viewMode === "list" ? "active" : ""}`}
              onClick={() => setViewMode("list")}
            >
              列表
            </button>
          </div>
        </div>
      </div>

      {/* Inline Pairing / Error / Notice Banners */}
      {(needsPairing || draft?.error || quickNotice || powerNotice || removed) && (
        <div className="studio-col" style={{ gap: 6 }}>
          {needsPairing && (
            <div className="studio-card studio-row-b" style={{ padding: "10px 14px", borderColor: "var(--studio-relay-bd)" }}>
              <div className="studio-row" style={{ flex: 1 }}>
                <IconWarn size={15} />
                <span className="studio-sm">{draft?.error ? problemText(draft.error) : "需要输入 6 位配对码"}</span>
                <input
                  className="studio-input mono"
                  style={{ width: 150, height: 26 }}
                  placeholder={t("wb.pairingAutoHint")}
                  inputMode="numeric"
                  autoFocus
                  value={pairingInput}
                  onChange={(e) => {
                    const digits = e.target.value.replace(/\D/g, "").slice(0, 6);
                    setPairingInput(digits);
                    if (digits.length === 6 && !busy) {
                      void handlePairingRetry(digits);
                    }
                  }}
                  onKeyDown={(e) => {
                    if (e.key === "Enter") {
                      e.preventDefault();
                      void handlePairingRetry();
                    }
                  }}
                />
              </div>
              <button
                type="button"
                className="studio-btn studio-btn-primary studio-btn-xs"
                disabled={busy || !pairingInput.trim()}
                onClick={() => void handlePairingRetry()}
              >
                重试连接
              </button>
            </div>
          )}
          {!needsPairing && draft?.error && (
            <div className="studio-card studio-row-b" style={{ padding: "9px 14px", borderColor: "var(--studio-alert)" }}>
              <span className="studio-sm" style={{ color: "var(--studio-alert)" }}>
                {problemText(draft.error)}
              </span>
              <button type="button" className="studio-btn studio-btn-xs" onClick={() => store.patchDraft({ error: null })}>
                关闭
              </button>
            </div>
          )}
          {quickNotice && (
            <div className="studio-card studio-row-b" style={{ padding: "9px 14px" }}>
              <span className="studio-sm" style={{ color: quickNotice.ok ? "var(--studio-p2p)" : "var(--studio-alert)" }}>
                {quickNotice.text}
              </span>
              <button type="button" className="studio-btn studio-btn-xs" onClick={() => setQuickNotice(null)}>
                关闭
              </button>
            </div>
          )}
          {powerNotice && (
            <div className="studio-card studio-row-b" style={{ padding: "9px 14px" }}>
              <span className="studio-sm" style={{ color: powerNotice.ok ? "var(--studio-p2p)" : "var(--studio-alert)" }}>
                {powerNotice.text}
              </span>
              <button type="button" className="studio-btn studio-btn-xs" onClick={() => setPowerNotice(null)}>
                关闭
              </button>
            </div>
          )}
          {removed && (
            <div className="studio-card studio-row-b" style={{ padding: "9px 14px" }}>
              <span className="studio-sm">{t("devices.removed", { name: deviceTitle(removed) })}</span>
              <button
                type="button"
                className="studio-btn studio-btn-xs"
                onClick={() => {
                  restoreDevice(removed);
                  setRemoved(null);
                }}
              >
                {t("devices.undo")}
              </button>
            </div>
          )}
        </div>
      )}

      {/* Discovered LAN Hosts Strip (when found) */}
      {lanHosts.length > 0 && !lanCollapsed && (
        <div className="studio-card studio-col" style={{ gap: 8 }}>
          <div className="studio-row-b">
            <span className="studio-cap">局域网发现的直连主机 ({lanHosts.length})</span>
            <button type="button" className="studio-btn studio-btn-xs" onClick={() => setLanCollapsed(true)}>
              收起
            </button>
          </div>
          <div className="studio-row" style={{ flexWrap: "wrap", gap: 8 }}>
            {lanHosts.map((h) => {
              const ep = h.addrs[0] ? formatDirectEndpoint(h.addrs[0]) : "";
              return (
                <div key={`${h.hostName}-${ep}`} className="studio-card-subtle studio-row" style={{ padding: "7px 10px" }}>
                  <span className="studio-pill pill-lan">LAN</span>
                  <span className="studio-sm fw-600">{h.hostName}</span>
                  <span className="mono studio-xs studio-t3">{ep}</span>
                  {ep && (
                    <button
                      type="button"
                      className="studio-btn studio-btn-primary studio-btn-xs"
                      onClick={() => {
                        setQuickInput(ep);
                        setQuickMode("direct");
                        setPairingInput("");
                        setPendingRetry({ kind: "direct", addr: ep });
                        void openDirectSession(ep, presetSettings(preset, codec));
                      }}
                    >
                      直连控屏
                    </button>
                  )}
                </div>
              );
            })}
          </div>
        </div>
      )}

      {/* 3. Device Fleet + Right 330px Split Inspector (1:1 with airhand_client_studio.html) */}
      {devices.length === 0 ? (
        <div className="studio-card studio-col" style={{ alignItems: "center", padding: "30px 20px", textAlign: "center", gap: 12 }}>
          <div className="studio-hw-plate" style={{ width: 200, height: 96 }}>
            <DeviceArtwork kind="workstation" live={true} className="studio-hw-art" />
          </div>
          <div className="fw-600" style={{ fontSize: 15 }}>
            {t("wb.emptyTitle")}
          </div>
          <div className="studio-xs studio-t3" style={{ maxWidth: 440, lineHeight: 1.55 }}>
            {t("wb.emptySubtitle")}
          </div>
          <div className="studio-row" style={{ flexWrap: "wrap", justifyContent: "center", gap: 8, marginTop: 4 }}>
            {api.kind === "desktop" && (
              <button
                type="button"
                className="studio-btn studio-btn-primary studio-btn-sm"
                disabled={scanningLan}
                onClick={() => void scanLan()}
              >
                <IconRefresh size={13} />
                <span>{scanningLan ? "扫描中..." : t("wb.emptyScanLan")}</span>
              </button>
            )}
            <button
              type="button"
              className="studio-btn studio-btn-sm"
              onClick={() => quickInputRef.current?.focus()}
            >
              <IconBolt size={13} />
              <span>{t("wb.emptyFocusInput")}</span>
            </button>
            {(tray?.hostCode != null || directAddrs.length > 0) && (
              <button
                type="button"
                className="studio-btn studio-btn-sm"
                onClick={() => void copyHostInvite()}
              >
                <IconCopy size={13} />
                <span>{t("wb.emptyCopySelf")}</span>
              </button>
            )}
          </div>
        </div>
      ) : filtered.length === 0 ? (
        <div className="studio-card" style={{ padding: "28px 20px", textAlign: "center" }}>
          <span className="studio-sm studio-t3">{t("devices.noMatch")}</span>
        </div>
      ) : (
        <div className="desk-devices-split">
          <div className="desk-devices-main">
            {viewMode === "grid" ? (
              <div className="hw-grid">
                {filtered.map((d) => {
                  const matchedLan = lanByName.get(deviceTitle(d).toLowerCase()) ?? (d.name ? lanByName.get(d.name.toLowerCase()) : undefined);
                  return (
                    <StudioDeviceCard
                      key={d.code}
                      d={d}
                      pinned={pinnedCodes.includes(d.code)}
                      onTogglePin={() => togglePin(d.code)}
                      lanHost={matchedLan}
                      relayOnline={onlineCodes.has(Number(d.code.replace(/\D/g, "")))}
                      session={openMap.get(d.code)}
                      selected={selectedDevice?.code === d.code}
                      disabled={busy || (!online && !matchedLan)}
                      onSelect={() => setSelectedCode(d.code)}
                      onOpen={() => openDevice(d)}
                      onExplorer={() => setExplorerTarget(targetFromDevice(d))}
                    />
                  );
                })}
              </div>
            ) : (
              <div className="studio-card" style={{ padding: 0, overflow: "hidden" }}>
                <table className="spec-table">
                  <thead>
                    <tr>
                      <th>设备</th>
                      <th>系统与控制码</th>
                      <th>状态</th>
                      <th style={{ textAlign: "right" }}>操作</th>
                    </tr>
                  </thead>
                  <tbody>
                    {filtered.map((d) => {
                      const sess = openMap.get(d.code);
                      const live = sess?.state === "live";
                      const title = deviceTitle(d);
                      const matchedLan = lanByName.get(title.toLowerCase()) ?? (d.name ? lanByName.get(d.name.toLowerCase()) : undefined);
                      const off = (busy || (!online && !matchedLan)) && !sess;
                      return (
                        <tr
                          key={d.code}
                          style={{ cursor: "pointer", background: selectedDevice?.code === d.code ? "var(--bg-subtle)" : undefined }}
                          onClick={() => setSelectedCode(d.code)}
                          onDoubleClick={() => !off && openDevice(d)}
                        >
                          <td>
                            <div className="studio-row" style={{ gap: 6 }}>
                              <button
                                type="button"
                                className="studio-btn studio-btn-xs"
                                style={{
                                  padding: "0 4px",
                                  minWidth: 20,
                                  height: 20,
                                  color: pinnedCodes.includes(d.code) ? "var(--accent)" : undefined,
                                }}
                                title={t(pinnedCodes.includes(d.code) ? "wb.unpin" : "wb.pin")}
                                onClick={(e) => {
                                  e.stopPropagation();
                                  togglePin(d.code);
                                }}
                              >
                                {pinnedCodes.includes(d.code) ? "★" : "☆"}
                              </button>
                              <div>
                                <div className="fw-600">{title}</div>
                                <div className="mono studio-xs studio-t3">{fmtCode(d.code)}</div>
                              </div>
                            </div>
                          </td>
                          <td className="studio-xs studio-t2">{d.os || "—"}</td>
                          <td>
                            <span className={`studio-pill ${live ? "pill-p2p" : ""}`}>
                              <span
                                className="studio-led"
                                style={{ background: live ? "var(--studio-p2p)" : "var(--ink-3)" }}
                              />
                              <span>
                                {sess
                                  ? live
                                    ? "控屏中"
                                    : sessionStateText(sess)
                                  : relativeTime(d.lastUsed, Date.now(), getLang() === "zh" ? "zh-CN" : "en")}
                              </span>
                            </span>
                          </td>
                          <td style={{ textAlign: "right" }}>
                            <button
                              type="button"
                              className="studio-btn studio-btn-primary studio-btn-xs"
                              disabled={off}
                              onClick={(e) => {
                                e.stopPropagation();
                                openDevice(d);
                              }}
                            >
                              {sess ? "切换" : "控屏"}
                            </button>
                          </td>
                        </tr>
                      );
                    })}
                  </tbody>
                </table>
              </div>
            )}
          </div>

          {selectedDevice && (
            <StudioInspector
              d={selectedDevice}
              session={openMap.get(selectedDevice.code)}
              disabled={busy || (!online && !findLanEndpointForDevice(selectedDevice))}
              editing={editing === selectedDevice.code}
              powerBusy={powerBusy}
              onOpen={() => openDevice(selectedDevice)}
              onViewOnly={() => openDeviceViewOnly(selectedDevice)}
              onExplorer={() => setExplorerTarget(targetFromDevice(selectedDevice))}
              onTerminal={() => setTerminalTarget({ target: targetFromDevice(selectedDevice) })}
              onPower={(action) => requestPower(selectedDevice, action)}
              onShare={() => shareDevice(selectedDevice)}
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
              <button type="button" className="ghost-btn" onClick={() => setConfirmPower(null)}>
                {t("confirm.cancel")}
              </button>
              <button
                type="button"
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

function StudioDeviceCard({
  d,
  pinned,
  onTogglePin,
  lanHost,
  relayOnline,
  session,
  selected,
  disabled,
  onSelect,
  onOpen,
  onExplorer,
}: {
  d: SavedDevice;
  pinned?: boolean;
  onTogglePin?: () => void;
  lanHost?: DiscoveredHost;
  relayOnline?: boolean;
  session: RemoteSession | undefined;
  selected: boolean;
  disabled: boolean;
  onSelect: () => void;
  onOpen: () => void;
  onExplorer: () => void;
}) {
  const t = useT();
  useSession(session);
  const title = deviceTitle(d);
  const kind = inferDeviceKind(d.os, title);
  const live = session?.state === "live";
  const off = disabled && !session;
  const isDesktop = osKey(d.os) !== "android" && osKey(d.os) !== "ios";
  const ledCol = live ? "var(--studio-p2p)" : "var(--studio-lan)";

  return (
    <div
      role="button"
      tabIndex={0}
      className={`studio-hw-card ${selected ? "selected" : ""}`}
      onClick={onSelect}
      onDoubleClick={() => !off && onOpen()}
      onKeyDown={(e) => {
        if (e.key === "Enter" && !off) onOpen();
      }}
    >
      <div className="studio-hw-plate" style={{ height: 106, overflow: "hidden" }}>
        {onTogglePin && (
          <button
            type="button"
            className="studio-btn studio-btn-xs"
            style={{
              position: "absolute",
              top: 6,
              left: 6,
              zIndex: 2,
              padding: "0 5px",
              minWidth: 22,
              height: 20,
              color: pinned ? "var(--accent)" : undefined,
            }}
            title={t(pinned ? "wb.unpin" : "wb.pin")}
            onClick={(e) => {
              e.stopPropagation();
              onTogglePin();
            }}
          >
            {pinned ? "★" : "☆"}
          </button>
        )}
        {getDeviceThumbnail(d.code) ? (
          <img
            src={getDeviceThumbnail(d.code)!}
            alt={title}
            style={{ width: "100%", height: "100%", objectFit: "cover", opacity: 0.92 }}
          />
        ) : (
          <DeviceArtwork kind={kind} live={true} ledColor={ledCol} className="studio-hw-art" />
        )}
        <span
          className={`studio-pill ${live || lanHost || relayOnline ? "pill-p2p" : ""}`}
          style={{ position: "absolute", top: 6, right: 6, height: 18, fontSize: 9.5 }}
        >
          <span
            className="studio-led"
            style={{
              background:
                live || lanHost || relayOnline
                  ? "var(--studio-p2p)"
                  : "var(--studio-lan)",
            }}
          />
          <span>
            {live
              ? "控屏中"
              : lanHost
                ? t("lan.directBadge")
                : relayOnline
                  ? t("lan.online")
                  : fmtCode(d.code)}
          </span>
        </span>
      </div>

      <div className="studio-col" style={{ gap: 3 }}>
        <div className="studio-row-b">
          <span className="fw-600 studio-sm truncate">{title}</span>
        </div>
        <div className="mono studio-xs studio-t3 truncate">
          {d.os || "Airhand Host"} · {relativeTime(d.lastUsed, Date.now(), getLang() === "zh" ? "zh-CN" : "en")}
        </div>
        <div className="studio-row" style={{ marginTop: 4, gap: 5 }}>
          <button
            type="button"
            className="studio-btn studio-btn-primary studio-btn-xs"
            style={{ flex: 1 }}
            disabled={off}
            onClick={(e) => {
              e.stopPropagation();
              onOpen();
            }}
          >
            {session ? "切换画面" : lanHost ? t("wb.lanConnect") : "立即控屏"}
          </button>
          {isDesktop ? (
            <button
              type="button"
              className="studio-btn studio-btn-xs"
              disabled={off}
              onClick={(e) => {
                e.stopPropagation();
                onExplorer();
              }}
            >
              文件
            </button>
          ) : (
            api.scandrop && (
              <button
                type="button"
                className="studio-btn studio-btn-xs"
                onClick={(e) => {
                  e.stopPropagation();
                  store.setNavPage("drop");
                }}
              >
                快传
              </button>
            )
          )}
        </div>
      </div>
    </div>
  );
}

function StudioInspector({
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
  const kind = inferDeviceKind(d.os, title);
  const live = session?.state === "live";
  const off = disabled && !session;
  const isWin = osKey(d.os) === "win";
  const isDesktop = osKey(d.os) !== "android" && osKey(d.os) !== "ios";
  const p = d.quality ? matchPreset(d.quality) : null;
  const status = session
    ? live
      ? "实时会话中"
      : sessionStateText(session)
    : relativeTime(d.lastUsed, Date.now(), getLang() === "zh" ? "zh-CN" : "en");

  const finish = (value: string | null) => {
    if (value !== null) renameDevice(d.code, value);
    onEdit(false);
  };

  return (
    <aside className="studio-card studio-col studio-inspector" style={{ gap: 11 }} aria-label="设备详情检查器">
      <div className="studio-row-b">
        <span className="studio-cap">设备详情检查器</span>
        <span className={`studio-pill ${live ? "pill-p2p" : "pill-lan"}`}>
          <span className="studio-led" style={{ background: live ? "var(--studio-p2p)" : "var(--studio-lan)" }} />
          <span>{live ? "控屏中" : "已保存"}</span>
        </span>
      </div>

      <div className="studio-hw-plate" style={{ height: 136 }}>
        <DeviceArtwork
          kind={kind}
          live={true}
          ledColor={live ? "var(--studio-p2p)" : "var(--studio-lan)"}
          className="studio-hw-art-lg"
        />
      </div>

      <div className="studio-row-b">
        {editing ? (
          <input
            className="studio-input"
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
          <>
            <div style={{ minWidth: 0 }}>
              <div className="truncate" style={{ fontSize: 14.5, fontWeight: 700 }}>
                {title}
              </div>
              <div className="studio-xs studio-t2 truncate">{d.os || "Airhand Host"}</div>
            </div>
            <button type="button" className="studio-btn studio-btn-xs" onClick={() => onEdit(true)}>
              <IconPencil size={11} />
              <span>重命名</span>
            </button>
          </>
        )}
      </div>

      <div className="studio-card-subtle studio-col" style={{ gap: 5 }}>
        <div className="studio-row-b studio-xs">
          <span className="studio-t3">设备控制码</span>
          <span className="mono fw-600">{fmtCode(d.code)}</span>
        </div>
        <div className="studio-row-b studio-xs">
          <span className="studio-t3">最近状态</span>
          <span className="mono">{status}</span>
        </div>
        <div className="studio-row-b studio-xs">
          <span className="studio-t3">画质策略</span>
          <span className="mono">{d.quality ? (p ? presetName(p) : t("connect.customQuality")) : presetName(DEFAULT_PRESET)}</span>
        </div>
      </div>

      <div className="studio-row">
        <button
          type="button"
          className="studio-btn studio-btn-primary studio-btn-sm"
          style={{ flex: 1 }}
          disabled={off}
          onClick={onOpen}
        >
          <IconMonitor size={13} />
          <span>{session ? "切换控屏" : "进入控屏"}</span>
        </button>
        <button type="button" className="studio-btn studio-btn-sm" disabled={off} onClick={onViewOnly}>
          <IconEye size={13} />
          <span>仅观察</span>
        </button>
      </div>

      <div className="studio-insp-grid">
        {isDesktop && (
          <>
            <button type="button" className="studio-btn studio-btn-xs" disabled={off} onClick={onExplorer}>
              <IconFolder size={12} />
              <span>文件管理</span>
            </button>
            <button type="button" className="studio-btn studio-btn-xs" disabled={off} onClick={onTerminal}>
              <IconTerminal size={12} />
              <span>远程终端</span>
            </button>
          </>
        )}
        <button type="button" className="studio-btn studio-btn-xs" onClick={onShare}>
          <IconQr size={12} />
          <span>分享二维码</span>
        </button>
        {api.scandrop && (
          <button
            type="button"
            className="studio-btn studio-btn-xs"
            onClick={() => {
              if (isDesktop && !off) onExplorer();
              else store.setNavPage("drop");
            }}
          >
            <IconDrop size={12} />
            <span>快传文件</span>
          </button>
        )}
      </div>

      {isWin && (
        <div className="studio-col" style={{ gap: 6, borderTop: "1px solid var(--border)", paddingTop: 9 }}>
          <span className="studio-cap">远程电源控制</span>
          <div className="studio-insp-grid">
            <button type="button" className="studio-btn studio-btn-xs" disabled={off || powerBusy} onClick={() => onPower("lock")}>
              <IconLock size={11} />
              <span>{t("power.lock")}</span>
            </button>
            <button type="button" className="studio-btn studio-btn-xs" disabled={off || powerBusy} onClick={() => onPower("sleep")}>
              <IconMoon size={11} />
              <span>{t("power.sleep")}</span>
            </button>
            <button type="button" className="studio-btn studio-btn-xs" disabled={off || powerBusy} onClick={() => onPower("restart")}>
              <IconRefresh size={11} />
              <span>{t("power.restart")}</span>
            </button>
            <button
              type="button"
              className="studio-btn studio-btn-danger studio-btn-xs"
              disabled={off || powerBusy}
              onClick={() => onPower("shutdown")}
            >
              <IconPower size={11} />
              <span>{t("power.shutdown")}</span>
            </button>
          </div>
        </div>
      )}

      <button
        type="button"
        className="studio-btn studio-btn-ghost studio-btn-xs"
        style={{ width: "100%", color: "var(--ink-3)" }}
        onClick={onForget}
      >
        <IconClose size={11} />
        <span>{t("devices.forget")}</span>
      </button>
    </aside>
  );
}
