import { useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { applyNativeLang, useT, type LanguageChange } from "../lib/i18n";
import { IOS } from "../lib/ios";
import { openIosUrl, readIosClipboard, shareIosFile, writeIosClipboard } from "../lib/download";
import { applyInvitePayload, scanAndApplyIosQr } from "../lib/inviteDispatch";
import { QrCopyButton, QrMatrixSvg } from "./QrModal";
import { formatScanDropServerInvite, parseAnyInvite } from "../lib/qrInvite";
import { fmtBytes } from "../lib/remoteTools";
import { ScanDropRtcBridge } from "../lib/scandropRtc";
import {
  IconClipboard,
  IconClose,
  IconCopy,
  IconDrop,
  IconExternal,
  IconFileText,
  IconFolder,
  IconQr,
  IconRefresh,
  IconSettings,
  IconTerminal,
} from "./Icons";
import { RemoteExplorerModal } from "./RemoteExplorerModal";
import { RemoteTerminalModal } from "./RemoteTerminalModal";
import { useRemoteDevices } from "../lib/store";
import { deviceOs, deviceTitle } from "../lib/devices";
import { targetFromDevice, type RemoteTarget } from "../lib/remoteTools";

interface ClipboardPreview {
  kind: "none" | "text" | "image" | "files";
  summary: string;
  text?: string | null;
  imageWidth?: number | null;
  imageHeight?: number | null;
}

interface DropRecord {
  id: number;
  kind: "url" | "text" | "image" | "file" | "dangerous";
  title: string;
  preview: string;
  path?: string | null;
  url?: string | null;
  dangerous: boolean;
  outgoing?: boolean;
  timestampMs: number;
}

interface DownloadOffer {
  id: string;
  senderName: string;
  files: { name: string; size: number }[];
  totalSize: number;
}

function DownloadRequest({ offer }: { offer: DownloadOffer }) {
  const t = useT();
  const [error, setError] = useState("");
  const [pending, setPending] = useState(false);
  const decide = async (accept: boolean) => {
    setPending(true);
    setError("");
    try {
      await invoke("scandrop_decide_download", { id: offer.id, accept });
    } catch (err) {
      setError(String(err));
    } finally {
      setPending(false);
    }
  };
  return (
    <article className="sd-offer" aria-busy={pending}>
      <div className="sd-offer-heading">
        <span className="sd-offer-icon"><IconFileText size={20} aria-hidden="true" /></span>
        <div className="sd-offer-summary">
          <strong>{t("drop.offerTitle")}</strong>
          <span className="sd-offer-sender" title={offer.senderName}>{offer.senderName}</span>
        </div>
        <span className="sd-offer-size">{fmtBytes(offer.totalSize)}</span>
      </div>
      <ul className="sd-offer-files">
        {offer.files.map((file, index) => (
          <li key={index} title={file.name}>{file.name}</li>
        ))}
      </ul>
      {error && <div className="wd-status err" role="alert">{error}</div>}
      <div className="sd-offer-actions">
        <button type="button" className="btn btn-sm" disabled={pending} onClick={() => void decide(false)}>{t("drop.declineOffer")}</button>
        <button type="button" className="btn btn-sm btn-primary" disabled={pending} onClick={() => void decide(true)}>{t("drop.downloadOffer")}</button>
      </div>
    </article>
  );
}

function DownloadRequests({ snap }: { snap: ScanDropSnapshot }) {
  if (!snap.incomingTransfers?.length) return null;
  return (
    <div className="sd-offers" aria-live="polite">
      {snap.incomingTransfers.map(offer => <DownloadRequest key={offer.id} offer={offer} />)}
    </div>
  );
}

interface ScanDropSnapshot {
  roomGeneration?: number;
  incomingTransfers?: DownloadOffer[];
  configured: boolean;
  scandropUrl: string;
  scandropUrlLocked?: boolean;
  scandropHotkey: string;
  scandropFloatEnabled: boolean;
  dropTempDays: number;
  roomId: string;
  accountRoom?: boolean;
  selfClientId?: string | null;
  qrUrl: string;
  wsConnected: boolean;
  peerCount: number;
  peerIds: string[];
  peerName?: string | null;
  peerNames: string[];
  remotePeerCount?: number;
  remotePeerName?: string | null;
  p2pConnected: boolean;
  p2pRoute?: string | null;
  statusText: string;
  errorText?: string | null;
  clipPreview: ClipboardPreview;
  autoSendOnJoin: boolean;
  records: DropRecord[];
}

type ViewTab = "transfer" | "pair" | "settings";

const DEFAULT_EMBEDDED_SNAP: ScanDropSnapshot = {
  configured: false,
  scandropUrl: "",
  scandropUrlLocked: false,
  scandropHotkey: "",
  scandropFloatEnabled: true,
  dropTempDays: 7,
  roomId: "",
  accountRoom: false,
  selfClientId: null,
  qrUrl: "",
  wsConnected: false,
  peerCount: 0,
  peerIds: [],
  peerName: null,
  peerNames: [],
  remotePeerCount: 0,
  remotePeerName: null,
  p2pConnected: false,
  p2pRoute: null,
  statusText: "",
  errorText: null,
  clipPreview: {
    kind: "none",
    summary: "—",
    text: null,
    imageWidth: null,
    imageHeight: null,
  },
  autoSendOnJoin: false,
  records: [],
};

type RoomLoad = "loading" | "ready" | "failed";
type DropListener = (snap: ScanDropSnapshot | null, load: RoomLoad) => void;

// Each WebView has a single RTC bridge. Discard its snapshot and pending requests
// when the last subscriber leaves, including on account changes and sign-out.
function createDropSession() {
  const rtc = new ScanDropRtcBridge();
  const listeners = new Set<DropListener>();
  let snapshot: ScanDropSnapshot | null = null;
  let load: RoomLoad = "loading";
  let revision = 0;
  let replacingUrl: string | undefined;
  let disposed = false;
  let timeout: number | undefined;

  function publish() {
    for (const listener of listeners) listener(snapshot, load);
  }

  function receive(next: ScanDropSnapshot) {
    if (disposed) return;
    if ((next.roomGeneration ?? 0) < (snapshot?.roomGeneration ?? 0)) return;
    snapshot = next;
    // A clipboard or peer update from the old room cannot complete a refresh.
    if ((next.qrUrl && next.qrUrl !== replacingUrl) ||
        (!next.configured && !next.scandropUrlLocked && !next.errorText)) {
      revision++;
      replacingUrl = undefined;
      window.clearTimeout(timeout);
      load = "ready";
    } else if (load !== "loading") {
      load = "failed";
    }
    rtc.reconcile(next);
    publish();
  }

  async function request(refresh = false) {
    const id = ++revision;
    replacingUrl = refresh ? snapshot?.qrUrl : undefined;
    load = "loading";
    publish();
    window.clearTimeout(timeout);
    const fail = () => {
      if (disposed || id !== revision) return;
      revision++;
      load = "failed";
      publish();
    };
    timeout = window.setTimeout(fail, 10000);
    try {
      const next = await invoke<ScanDropSnapshot>(refresh ? "scandrop_refresh" : "scandrop_ensure_room")
        .catch(() => {
          if (refresh || disposed || id !== revision) throw new Error();
          return invoke<ScanDropSnapshot>("scandrop_state");
        });
      if (disposed || id !== revision) return;
      receive(next);
      if (load === "loading") fail();
    } catch {
      fail();
    }
  }

  const stopListening = getCurrentWebviewWindow().listen<ScanDropSnapshot>("scandrop://state", (event) => receive(event.payload));
  void rtc.start().catch(() => {});
  void request();

  return {
    request,
    subscribe(listener: DropListener) {
      listeners.add(listener);
      listener(snapshot, load);
      return () => {
        listeners.delete(listener);
        if (listeners.size) return;
        disposed = true;
        window.clearTimeout(timeout);
        void stopListening.then((stop) => stop()).catch(() => {});
        rtc.dispose();
        dropSession = null;
      };
    },
  };
}

let dropSession: ReturnType<typeof createDropSession> | null = null;

function subscribeDrop(listener: DropListener) {
  dropSession ??= createDropSession();
  return dropSession.subscribe(listener);
}

function RoomStatus({ load }: { load: RoomLoad }) {
  const t = useT();
  return (
    <div className="sd-qr-state small muted" role="status">
      {load === "loading" ? t("sd.loading") : (
        <>
          <span>{t("sd.roomFailed")}</span>
          <button type="button" className="btn btn-sm" onClick={() => void dropSession?.request()}>
            <IconRefresh size={13} /> {t("sd.retryRoom")}
          </button>
        </>
      )}
    </div>
  );
}

function PairPanel({ snap, load, onSettings, onTransfer }: {
  snap: ScanDropSnapshot;
  load: RoomLoad;
  onSettings?: () => void;
  onTransfer?: () => void;
}) {
  const t = useT();
  const [showServer, setShowServer] = useState(false);
  const [joinLink, setJoinLink] = useState("");
  const [joinNotice, setJoinNotice] = useState<{ ok: boolean; text: string } | null>(null);
  const submitJoinLink = async () => {
    const raw = joinLink.trim();
    if (!raw) return;
    const res = await applyInvitePayload(raw);
    setJoinNotice(res);
    if (res.ok) setJoinLink("");
  };
  const serverUri = useMemo(() => {
    if (snap.scandropUrlLocked || !snap.scandropUrl) return "";
    try {
      return formatScanDropServerInvite(snap.scandropUrl);
    } catch {
      return "";
    }
  }, [snap.scandropUrl, snap.scandropUrlLocked]);
  const room = !showServer || !serverUri;
  const uri = room ? (load === "loading" ? "" : snap.qrUrl) : serverUri;
  const count = snap.peerCount || snap.remotePeerCount || 0;
  if (!snap.configured && !snap.scandropUrlLocked && load === "ready") {
    return (
      <div className="sd-empty-pair">
        <IconQr size={28} className="muted" />
        <p className="muted small">{t("sd.pairUnconfigured")}</p>
        <div className="am-btn-row">
          {onSettings && <button type="button" className="btn btn-sm btn-primary" onClick={onSettings}>{t("sd.goConfig")}</button>}
          {count > 0 && onTransfer && <button type="button" className="btn btn-sm" onClick={onTransfer}>{t("sd.goTransfer")}</button>}
        </div>
      </div>
    );
  }
  return (
    <div className="sd-pair">
      {count > 0 && onTransfer && (
        <div className="sd-banner ok">
          <span>{t("sd.pairOnline", { count })}{snap.peerNames.length > 0 && ` · ${snap.peerNames.join("、")}`}</span>
          <button type="button" className="chip-btn accent" onClick={onTransfer}>{t("sd.goTransfer")}</button>
        </div>
      )}
      {serverUri && (
        <div
          className="segmented sd-qr-switch sliding"
          style={{ "--seg-count": 2, "--seg-idx": room ? 0 : 1 } as React.CSSProperties}
        >
          <span className="seg-thumb" aria-hidden="true" />
          <button type="button" className={room ? "active" : ""} aria-pressed={room} onClick={() => setShowServer(false)}>
            {t("sd.qrRoom")}
          </button>
          <button type="button" className={room ? "" : "active"} aria-pressed={!room} onClick={() => setShowServer(true)}>
            {t("sd.qrServer")}
          </button>
        </div>
      )}
      {uri ? (
        <>
          <div className="muted small center">
            {room ? t(snap.accountRoom ? "sd.accountRoomHint" : "sd.pairHint") : t("sd.serverQrHint")}
          </div>
          <div className="sd-qr-wrap dp-qr-frame">
            <QrMatrixSvg text={uri} size={196} />
          </div>
          {room && snap.roomId && (
            <div className="sd-room-meta small muted">
              <span>{t("sd.roomId")}</span>
              <code className="am-code">{snap.roomId}</code>
            </div>
          )}
          {room && load === "failed" && <span role="alert" className="small muted">{t("sd.roomFailed")}</span>}
        </>
      ) : <RoomStatus load={load} />}
      <div className="sd-pair-actions">
        {IOS && (
          <button type="button" className="btn btn-sm btn-primary" onClick={() => void scanAndApplyIosQr()}>
            <IconQr size={13} /> {t("qr.scanJoinRoom")}
          </button>
        )}
        <QrCopyButton uri={uri} link />
        {room && snap.qrUrl && !snap.accountRoom && (
          <button type="button" className="btn btn-sm" disabled={load === "loading"} onClick={() => void dropSession?.request(true)}>
            <IconRefresh size={13} /> {t("sd.newRoom")}
          </button>
        )}
      </div>
      <div className="sd-text-row" style={{ width: "100%", marginTop: 8 }}>
        <input
          className="sp-input"
          value={joinLink}
          onChange={(e) => setJoinLink(e.target.value)}
          onKeyDown={(e) => { if (e.key === "Enter") void submitJoinLink(); }}
          placeholder={t("qr.pasteRoomLink")}
        />
        <button type="button" className="btn btn-sm" disabled={!joinLink.trim()} onClick={() => void submitJoinLink()}>
          {t("qr.importApply")}
        </button>
      </div>
      {joinNotice && <div className={`wd-status ${joinNotice.ok ? "ok" : "err"}`}>{joinNotice.text}</div>}
    </div>
  );
}

/** Keep the authenticated account-room bridge alive while the main desktop role is logged in. */
export function ScanDropRuntime({ active }: { active: boolean }) {
  useEffect(() => {
    if (!active) return;
    return subscribeDrop(() => {});
  }, [active]);
  return null;
}

function formatRecordTime(ts: number): string {
  if (!ts || ts <= 0) return "";
  try {
    return new Date(ts).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
  } catch {
    return "";
  }
}

/**
 * 内嵌在主窗口「文件快传」页中的设置中心风格面板：
 * - 复用模块级常驻快照订阅与 P2P 桥接，切换页签零重建、零卡顿；
 * - 优先走 Tauri 原生文件拖拽路径直传（scandrop_send_files），避免大文件整包读入 WebView 内存卡死界面。
 */
export function EmbeddedDropPanel({
  mode = "transfer",
  onSwitchMode,
}: {
  mode?: "transfer" | "pair";
  onSwitchMode?: (m: "transfer" | "pair" | "settings") => void;
} = {}) {
  const t = useT();
  const [snap, setSnap] = useState(DEFAULT_EMBEDDED_SNAP);
  const [load, setLoad] = useState<RoomLoad>("loading");
  const [textDraft, setTextDraft] = useState("");
  const [busyMsg, setBusyMsg] = useState<string | null>(null);
  const [dragActive, setDragActive] = useState(false);
  const [recordFilter, setRecordFilter] = useState<"all" | "in" | "out">("all");
  const [explorerTarget, setExplorerTarget] = useState<RemoteTarget | null>(null);
  const [terminalTarget, setTerminalTarget] = useState<{ target: RemoteTarget; cwd?: string } | null>(null);
  const remoteDevices = useRemoteDevices();
  const desktopPeers = useMemo(
    () =>
      remoteDevices
        .filter((d) => {
          const os = deviceOs(d.os);
          return os !== "android" && os !== "ios";
        })
        .slice(0, 4),
    [remoteDevices],
  );
  const fileInputRef = useRef<HTMLInputElement | null>(null);
  const photoInputRef = useRef<HTMLInputElement | null>(null);
  const toastTimerRef = useRef<number | undefined>(undefined);
  const pairedRef = useRef(false);

  const showToast = (msg: string, ms = 2400) => {
    window.clearTimeout(toastTimerRef.current);
    setBusyMsg(msg);
    toastTimerRef.current = window.setTimeout(() => setBusyMsg(null), ms);
  };

  useEffect(() => {
    const unsubscribe = subscribeDrop((next, state) => {
      setLoad(state);
      if (next) setSnap(next);
    });
    return () => {
      window.clearTimeout(toastTimerRef.current);
      unsubscribe();
    };
  }, []);

  const hasScanDrop = snap.peerCount > 0;
  const hasRemote = (snap.remotePeerCount ?? 0) > 0;
  const paired = hasScanDrop || hasRemote;
  pairedRef.current = paired;

  // 监听 Tauri 原生文件拖放事件（桌面端）：直接把本地文件路径交给 Rust 后台流式发送，避免大文件卡死 WebView2
  useEffect(() => {
    if (IOS || mode !== "transfer") return;
    let alive = true;
    const unlistenDrop = getCurrentWebviewWindow()
      .onDragDropEvent((ev) => {
        if (!alive) return;
        if (ev.payload.type === "over" || ev.payload.type === "enter") {
          setDragActive(true);
        } else if (ev.payload.type === "leave") {
          setDragActive(false);
        } else if (ev.payload.type === "drop") {
          setDragActive(false);
          const paths = ev.payload.paths || [];
          if (paths.length === 0) return;
          if (!pairedRef.current) {
            showToast(t("sd.toastNoPeer"), 3000);
            return;
          }
          showToast(t("sd.toastSending", { count: paths.length }), 4000);
          void invoke("scandrop_send_files", { paths })
            .then(() => showToast(t("sd.toastSentFiles", { count: paths.length })))
            .catch((e) => showToast(t("sd.toastSendFail", { err: String(e) }), 3200));
        }
      })
      .catch(() => () => {});
    return () => {
      alive = false;
      void unlistenDrop.then((fn) => fn());
    };
  }, [mode, t]);

  const sendFilesList = async (files: File[]) => {
    if (files.length === 0) return;
    if (!paired) {
      showToast(t("sd.toastNoPeer"), 3000);
      return;
    }
    showToast(t("sd.toastSending", { count: files.length }), 4000);
    let ok = 0;
    for (const f of files) {
      try {
        const buf = await f.arrayBuffer();
        await invoke("scandrop_send_blob", buf, {
          headers: {
            "x-file-name": encodeURIComponent(f.name),
            "x-file-mime": f.type || "application/octet-stream",
          },
        });
        ok += 1;
      } catch (e) {
        showToast(t("sd.toastSendFail", { err: String(e) }), 3000);
        break;
      }
    }
    if (ok > 0) showToast(t("sd.toastSentFiles", { count: ok }));
    if (fileInputRef.current) fileInputRef.current.value = "";
    if (photoInputRef.current) photoInputRef.current.value = "";
  };

  const sendText = async () => {
    const trimmed = textDraft.trim();
    if (!trimmed) return;
    try {
      await invoke("scandrop_send_text", { text: trimmed });
      setTextDraft("");
      showToast(t("sd.toastSentText"));
    } catch (e) {
      showToast(t("sd.toastSendFail", { err: String(e) }), 2800);
    }
  };

  const sendClipboard = async () => {
    if (IOS) {
      try {
        const text = (await readIosClipboard()).trim();
        if (!text) {
          showToast(t("sd.toastSendFail", { err: "Clipboard is empty" }), 2200);
          return;
        }
        await invoke("scandrop_send_text", { text });
        showToast(t("sd.toastSentClip"));
      } catch (e) {
        showToast(t("sd.toastSendFail", { err: String(e) }), 2800);
      }
      return;
    }
    try {
      await invoke("scandrop_send_clipboard");
      showToast(t("sd.toastSentClip"));
    } catch (e) {
      showToast(t("sd.toastSendFail", { err: String(e) }), 2800);
    }
  };

  const copyRecord = async (rec: DropRecord) => {
    if (IOS) {
      const content = rec.url || rec.preview || rec.title;
      if (!content) return;
      try {
        await writeIosClipboard(content);
        showToast(t("sd.toastCopied"), 1500);
      } catch (e) {
        showToast(String(e), 2400);
      }
      return;
    }
    try {
      await invoke("scandrop_copy_record", { id: rec.id });
      showToast(t("sd.toastCopied"), 1500);
    } catch (e) {
      showToast(String(e), 2400);
    }
  };

  const visibleRecords = snap.records.filter((r) =>
    recordFilter === "all" ? true : recordFilter === "out" ? !!r.outgoing : !r.outgoing,
  );

  if (mode === "pair") {
    return (
      <div className="st-stack dp-pair-page">
        <div className="st-card st-form-card dp-pair-card">
          <PairPanel
            snap={snap}
            load={load}
            onSettings={onSwitchMode && (() => onSwitchMode("settings"))}
            onTransfer={onSwitchMode && (() => onSwitchMode("transfer"))}
          />
        </div>
      </div>
    );
  }

  return (
    <div className="dp-studio-wrap">
      {busyMsg && <div className="sd-toast dp-floating-toast">{busyMsg}</div>}
      <div className="dp-studio-grid">
        {/* 左栏：连接态、发送工作台、剪贴板与远端文件快捷入口 */}
        <div className="dp-studio-left">
          <div className="st-card dp-status-card">
            <div className="dp-status-hero">
              <div className="dp-status-left">
                <div className={`dp-status-orb ${paired ? "live" : snap.wsConnected ? "connecting" : ""}`} aria-hidden="true">
                  <IconDrop size={18} />
                </div>
                <div className="st-row-text">
                  <div className="dp-status-title-row">
                    <span className={`sd-dot ${paired ? "live" : snap.wsConnected ? "connecting" : "idle"}`} />
                    <span className="st-row-title">
                      {hasRemote && !hasScanDrop
                        ? t("sd.remoteBanner", { name: snap.remotePeerName || t("common.thisComputer") })
                        : paired
                          ? t("sd.pairOnline", { count: snap.peerCount || (snap.remotePeerCount ?? 0) })
                          : t("sd.noPeerBanner")}
                    </span>
                  </div>
                  <div className="dp-status-meta">
                    {snap.roomId && (
                      <span className="dp-meta-pill">
                        {t("sd.roomId")} {snap.roomId}
                      </span>
                    )}
                    {snap.p2pConnected && (
                      <span className="dp-meta-pill ok">
                        {snap.p2pRoute || "P2P"}
                      </span>
                    )}
                    {snap.peerNames.map((name, index) => (
                      <span className="dp-meta-pill" key={`${name}-${index}`}>{name}</span>
                    ))}
                  </div>
                </div>
              </div>
              {onSwitchMode && (
                <button
                  type="button"
                  className={`btn btn-sm ${paired ? "" : "btn-primary"}`}
                  onClick={() => onSwitchMode(snap.configured ? "pair" : "settings")}
                >
                  <IconQr size={13} />
                  <span>{snap.configured ? t("sd.tabPair") : t("sd.goConfig")}</span>
                </button>
              )}
            </div>
          </div>

          <div className="st-card dp-compose-card">
            {IOS ? (
              <div className="dp-ios-tile-grid">
                <button
                  type="button"
                  className="dp-ios-tile primary"
                  disabled={!paired}
                  onClick={() => fileInputRef.current?.click()}
                >
                  <span className="dp-ios-tile-icon blue">
                    <IconDrop size={19} />
                  </span>
                  <span className="dp-ios-tile-label">{t("sd.sendFiles")}</span>
                </button>
                <button
                  type="button"
                  className="dp-ios-tile"
                  disabled={!paired}
                  onClick={() => photoInputRef.current?.click()}
                >
                  <span className="dp-ios-tile-icon violet">
                    <IconFileText size={19} />
                  </span>
                  <span className="dp-ios-tile-label">{t("sd.sendPhotos")}</span>
                </button>
                <button
                  type="button"
                  className="dp-ios-tile"
                  disabled={!paired}
                  onClick={() => void sendClipboard()}
                >
                  <span className="dp-ios-tile-icon mint">
                    <IconClipboard size={19} />
                  </span>
                  <span className="dp-ios-tile-label">{t("sd.sendClipNow")}</span>
                </button>
                <input
                  ref={fileInputRef}
                  type="file"
                  multiple
                  style={{ display: "none" }}
                  onChange={(e) => void sendFilesList(Array.from(e.target.files || []))}
                />
                <input
                  ref={photoInputRef}
                  type="file"
                  accept="image/*,video/*"
                  multiple
                  style={{ display: "none" }}
                  onChange={(e) => void sendFilesList(Array.from(e.target.files || []))}
                />
              </div>
            ) : (
              <div
                className={`sd-dropzone dp-dropzone ${dragActive ? "active" : ""} ${paired ? "" : "disabled"}`}
                role="button"
                tabIndex={0}
                onClick={() => fileInputRef.current?.click()}
                onKeyDown={(e) => (e.key === "Enter" || e.key === " ") && fileInputRef.current?.click()}
                onDragOver={(e) => {
                  e.preventDefault();
                  e.dataTransfer.dropEffect = "copy";
                  if (!dragActive) setDragActive(true);
                }}
                onDragLeave={(e) => {
                  if (e.currentTarget === e.target) setDragActive(false);
                }}
                onDrop={(e) => {
                  e.preventDefault();
                  setDragActive(false);
                  const list = Array.from(e.dataTransfer.files || []);
                  void sendFilesList(list);
                }}
              >
                <div className="sd-dropzone-icon dp-drop-icon">
                  <IconDrop size={24} />
                </div>
                <div className="sd-dropzone-title">{t("drop.inlineTitle")}</div>
                <div className="sd-dropzone-sub">{t("sd.dropSub")}</div>
                <div className="dp-drop-btn-row" onClick={(e) => e.stopPropagation()}>
                  <button
                    type="button"
                    className="btn btn-sm btn-primary"
                    disabled={!paired}
                    onClick={() => fileInputRef.current?.click()}
                  >
                    <IconDrop size={13} />
                    <span>{t("sd.chooseFiles")}</span>
                  </button>
                  <button
                    type="button"
                    className="btn btn-sm"
                    disabled={snap.clipPreview.kind === "none" || !paired}
                    onClick={() => void sendClipboard()}
                  >
                    <IconClipboard size={13} />
                    <span>{t("sd.sendClip")}</span>
                  </button>
                </div>
                <input
                  ref={fileInputRef}
                  type="file"
                  multiple
                  style={{ display: "none" }}
                  onChange={(e) => void sendFilesList(Array.from(e.target.files || []))}
                />
              </div>
            )}

            <div className="sd-text-row dp-text-composer">
              <input
                className="sp-input"
                value={textDraft}
                onChange={(e) => setTextDraft(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter" && paired) void sendText();
                }}
                placeholder={t("sd.textPlaceholder")}
                disabled={!paired}
              />
              <button
                type="button"
                className="btn btn-sm btn-primary"
                disabled={!paired || !textDraft.trim()}
                onClick={() => void sendText()}
              >
                {t("sd.send")}
              </button>
            </div>
          </div>

          {!IOS && (
            <div className="st-card dp-clip-card">
              <div className="st-row dp-clip-row">
                <div className="st-row-text">
                  <div className="st-row-title">
                    {t("sd.clipboard")}
                    <span className="dp-clip-summary">{snap.clipPreview.summary || "—"}</span>
                  </div>
                  <div className="st-row-desc">{t("sd.autoSendClip")}</div>
                </div>
                <div className="dp-clip-controls">
                  <input
                    type="checkbox"
                    className="switch switch-sm"
                    checked={snap.autoSendOnJoin}
                    aria-label={t("sd.autoSendClip")}
                    onChange={(e) => void invoke("scandrop_set_auto_send", { on: e.target.checked })}
                  />
                  <button
                    type="button"
                    className="icon-btn"
                    onClick={() => void invoke("scandrop_refresh_clipboard")}
                    title={t("sd.clipRefresh")}
                  >
                    <IconRefresh size={13} />
                  </button>
                </div>
              </div>
            </div>
          )}

          {desktopPeers.length > 0 && (
            <div className="st-card dp-remote-fs-card">
              <div className="dp-remote-fs-head">
                <span className="dp-remote-fs-title">
                  <IconFolder size={14} />
                  <span>{t("explorer.title")}</span>
                </span>
                <span className="muted small">{desktopPeers.length}</span>
              </div>
              <div className="dp-remote-fs-grid">
                {desktopPeers.map((d) => (
                  <div key={d.code} className="dp-remote-fs-item">
                    <button
                      type="button"
                      className="dp-remote-fs-main"
                      onClick={() => setExplorerTarget(targetFromDevice(d))}
                    >
                      <span className="dp-remote-fs-badge">
                        <IconFolder size={14} />
                      </span>
                      <span className="dp-remote-fs-meta">
                        <strong className="ellipsis">{deviceTitle(d)}</strong>
                        <span className="ellipsis muted">{d.os || d.code}</span>
                      </span>
                    </button>
                    <button
                      type="button"
                      className="icon-btn"
                      title={t("terminal.title")}
                      onClick={() => setTerminalTarget({ target: targetFromDevice(d) })}
                    >
                      <IconTerminal size={13} />
                    </button>
                  </div>
                ))}
              </div>
            </div>
          )}
        </div>

        {/* 右栏：接收邀请 + 传输记录时间轴 */}
        <div className="dp-studio-right">
          <DownloadRequests snap={snap} />
          <div className="st-card dp-history-card">
            <div className="dp-history-head">
              <div className="dp-history-title-wrap">
                <strong>{t("sd.recent", { count: visibleRecords.length })}</strong>
              </div>
              <div className="dp-history-tools">
                {snap.records.length > 0 && (
                  <div
                    className="segmented dp-filter-seg sliding"
                    style={
                      {
                        "--seg-count": 3,
                        "--seg-idx": recordFilter === "all" ? 0 : recordFilter === "in" ? 1 : 2,
                      } as React.CSSProperties
                    }
                  >
                    <span className="seg-thumb" aria-hidden="true" />
                    {(["all", "in", "out"] as const).map((f) => (
                      <button
                        key={f}
                        type="button"
                        className={recordFilter === f ? "active" : ""}
                        onClick={() => setRecordFilter(f)}
                      >
                        {t(f === "all" ? "sd.filterAll" : f === "in" ? "sd.filterIn" : "sd.filterOut")}
                      </button>
                    ))}
                  </div>
                )}
                {snap.records.length > 0 && (
                  <button
                    type="button"
                    className="text-btn sd-clear-btn"
                    onClick={() => void invoke("scandrop_clear_records").then(() => showToast(t("sd.toastCleared"), 1600))}
                  >
                    {t("sd.clearRecords")}
                  </button>
                )}
              </div>
            </div>
            <div className="dp-history-body">
              {visibleRecords.length === 0 ? (
                <div className="dp-empty-records">
                  <span className="dp-empty-orb">
                    <IconDrop size={20} />
                  </span>
                  <span className="muted small">{t("sd.emptyRecords")}</span>
                </div>
              ) : (
                visibleRecords.map((rec) => (
                  <div key={rec.id} className={`st-row dp-rec-row ${rec.dangerous ? "danger" : ""}`}>
                    <span className={`dp-rec-kind ${rec.outgoing ? "out" : "in"}`} aria-hidden="true">
                      {rec.kind === "url" ? (
                        <IconExternal size={14} />
                      ) : rec.kind === "text" ? (
                        <IconClipboard size={14} />
                      ) : (
                        <IconFileText size={14} />
                      )}
                    </span>
                    <div className="dp-rec-main">
                      <div className="sd-rec-top">
                        <span className={`sd-rec-tag ${rec.outgoing ? "out" : "in"}`}>
                          {rec.outgoing ? t("sd.tagOut") : t("sd.tagIn")}
                        </span>
                        <span className="sd-rec-title ellipsis">{rec.title}</span>
                        {rec.timestampMs > 0 && (
                          <span className="dp-rec-time">{formatRecordTime(rec.timestampMs)}</span>
                        )}
                      </div>
                      <div className="sd-rec-preview ellipsis">{rec.preview}</div>
                    </div>
                    <div className="sd-rec-actions">
                      {rec.url && (
                        <button
                          type="button"
                          className="chip-btn"
                          onClick={() =>
                            void (IOS ? openIosUrl(rec.url!) : invoke("scandrop_open_url", { url: rec.url }))
                          }
                        >
                          <IconExternal size={11} />
                          <span>{t("sd.openUrl")}</span>
                        </button>
                      )}
                      {rec.path && !rec.dangerous && (
                        <button
                          type="button"
                          className="chip-btn"
                          onClick={() =>
                            void (IOS ? shareIosFile(rec.path!) : invoke("scandrop_open_file", { path: rec.path }))
                          }
                        >
                          <span>{t(IOS ? "sd.shareFile" : "sd.openFile")}</span>
                        </button>
                      )}
                      {rec.path && !IOS && (
                        <button
                          type="button"
                          className="chip-btn"
                          onClick={() => void invoke("scandrop_open_folder", { path: rec.path })}
                        >
                          <span>{t("sd.openFolder")}</span>
                        </button>
                      )}
                      {!rec.dangerous && (!IOS || !rec.path) && (
                        <button type="button" className="chip-btn" onClick={() => void copyRecord(rec)}>
                          <IconCopy size={11} />
                          <span>{t("sd.copy")}</span>
                        </button>
                      )}
                      <button
                        type="button"
                        className="icon-btn"
                        title={t("sd.removeRecord")}
                        onClick={() => void invoke("scandrop_remove_record", { id: rec.id })}
                      >
                        <IconClose size={12} />
                      </button>
                    </div>
                  </div>
                ))
              )}
            </div>
          </div>
        </div>
      </div>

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
    </div>
  );
}

export function ScanDropWindow() {
  const t = useT();
  const [snap, setSnap] = useState<ScanDropSnapshot | null>(null);
  const [tab, setTab] = useState<ViewTab>("transfer");
  const [compactBall, setCompactBall] = useState(false);
  const tabRef = useRef<ViewTab>("transfer");
  tabRef.current = tab;
  const prevPeersRef = useRef(0);
  const toastTimerRef = useRef<number | undefined>(undefined);

  const [load, setLoad] = useState<RoomLoad>("loading");
  const [urlInput, setUrlInput] = useState("");
  const [hotkeyInput, setHotkeyInput] = useState("");
  const [floatEnabledInput, setFloatEnabledInput] = useState(true);
  const [tempDaysInput, setTempDaysInput] = useState("7");

  const [textDraft, setTextDraft] = useState("");
  const [busyMsg, setBusyMsg] = useState<string | null>(null);
  const [dragActive, setDragActive] = useState(false);
  const fileInputRef = useRef<HTMLInputElement | null>(null);
  const ballDraggedRef = useRef(false);

  const showToast = (msg: string, ms = 2400) => {
    window.clearTimeout(toastTimerRef.current);
    setBusyMsg(msg);
    toastTimerRef.current = window.setTimeout(() => setBusyMsg(null), ms);
  };

  useEffect(() => {
    const unlistenLang = listen<LanguageChange>("lang-changed", (ev) => applyNativeLang(ev.payload));
    let initialized = false;
    const unsubscribe = subscribeDrop((next, state) => {
      setLoad(state);
      if (!next) return;
      const prevPeers = prevPeersRef.current;
      const nextPeers = next.peerCount || (next.remotePeerCount ?? 0);
      prevPeersRef.current = nextPeers;
      setSnap(next);
      if (!initialized) {
        initialized = true;
        setUrlInput(next.scandropUrl);
        setHotkeyInput(next.scandropHotkey);
        setFloatEnabledInput(next.scandropFloatEnabled !== false);
        setTempDaysInput(String(next.dropTempDays));
        setTab(nextPeers || (!next.configured && !next.scandropUrlLocked) ? "transfer" : "pair");
      } else if (prevPeers === 0 && nextPeers > 0) {
        setTab("transfer");
      }
    });

    const win = getCurrentWebviewWindow();
    const unlistenDrop = win.onDragDropEvent(async (ev) => {
      if (ev.payload.type === "over" || ev.payload.type === "enter") {
        setDragActive(true);
      } else if (ev.payload.type === "leave") {
        setDragActive(false);
      } else if (ev.payload.type === "drop") {
        setDragActive(false);
        const paths = ev.payload.paths;
        if (paths.length > 0) {
          if (prevPeersRef.current <= 0) {
            showToast(t("sd.toastNoPeer"), 3200);
            return;
          }
          showToast(t("sd.toastSending", { count: paths.length }), 3500);
          try {
            await invoke("scandrop_send_files", { paths });
            setTab("transfer");
            showToast(t("sd.toastSentFiles", { count: paths.length }));
          } catch (e) {
            showToast(t("sd.toastSendFail", { err: String(e) }), 3200);
          }
        }
      }
    });

    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        if (tabRef.current === "settings") {
          setTab(prevPeersRef.current > 0 ? "transfer" : "pair");
        } else {
          void invoke("scandrop_close_window").catch(() =>
            win.destroy().catch(() => win.close().catch(() => {})),
          );
        }
      }
    };
    window.addEventListener("keydown", onKeyDown);

    return () => {
      unsubscribe();
      window.clearTimeout(toastTimerRef.current);
      window.removeEventListener("keydown", onKeyDown);
      void unlistenLang.then((fn) => fn());
      void unlistenDrop.then((fn) => fn());
    };
  }, []);

  if (!snap) {
    return <div className="sd-shell sd-loading"><RoomStatus load={load} /></div>;
  }

  const toggleBallMode = async (nextCompact: boolean) => {
    setCompactBall(nextCompact);
    try {
      await invoke("scandrop_set_compact", { compact: nextCompact });
    } catch {
      // ignore
    }
  };

  const closeWindow = () => {
    const win = getCurrentWebviewWindow();
    void invoke("scandrop_close_window").catch(() =>
      win.destroy().catch(() => win.close().catch(() => {})),
    );
  };

  const saveConfig = async () => {
    const days = Math.max(0, Number.parseInt(tempDaysInput, 10) || 0);
    let cleanUrl = urlInput.trim();
    const parsed = parseAnyInvite(cleanUrl);
    if (parsed?.kind === "scandropServer") {
      cleanUrl = parsed.url;
      setUrlInput(cleanUrl);
    }
    setBusyMsg(null);
    try {
      await invoke("scandrop_save_settings", {
        scandropUrl: cleanUrl,
        scandropHotkey: hotkeyInput.trim(),
        scandropFloatEnabled: floatEnabledInput,
        dropTempDays: days,
      });
      const hasAny = snap.peerCount > 0 || (snap.remotePeerCount ?? 0) > 0;
      setTab(hasAny || (!cleanUrl && !snap.scandropUrlLocked) ? "transfer" : "pair");
      showToast(t("sd.toastSaved"));
    } catch (e) {
      showToast(t("sd.toastSaveFail", { err: String(e) }), 3000);
    }
  };

  const sendClipboard = async () => {
    try {
      await invoke("scandrop_send_clipboard");
      showToast(t("sd.toastSentClip"));
    } catch (e) {
      showToast(t("sd.toastSendFail", { err: String(e) }), 2800);
    }
  };

  const sendText = async () => {
    const trimmed = textDraft.trim();
    if (!trimmed) return;
    try {
      await invoke("scandrop_send_text", { text: trimmed });
      setTextDraft("");
      showToast(t("sd.toastSentText"));
    } catch (e) {
      showToast(t("sd.toastSendFail", { err: String(e) }), 2800);
    }
  };

  const onPickFiles = async (fileList: FileList | null) => {
    if (!fileList || fileList.length === 0) return;
    const files = Array.from(fileList);
    showToast(t("sd.toastSending", { count: files.length }), 4000);
    let ok = 0;
    for (const f of files) {
      try {
        const buf = await f.arrayBuffer();
        // 使用原始二进制 IPC 传输，避免 JSON 数组序列化导致大文件卡顿/内存暴涨
        await invoke("scandrop_send_blob", buf, {
          headers: {
            "x-file-name": encodeURIComponent(f.name),
            "x-file-mime": f.type || "application/octet-stream",
          },
        });
        ok += 1;
      } catch (e) {
        showToast(t("sd.toastSendFail", { err: String(e) }), 3000);
        break;
      }
    }
    if (ok > 0) showToast(t("sd.toastSentFiles", { count: ok }));
    if (fileInputRef.current) fileInputRef.current.value = "";
  };

  const clearRecords = async () => {
    await invoke("scandrop_clear_records");
    showToast(t("sd.toastCleared"), 1600);
  };

  const copyRecord = async (id: number) => {
    try {
      await invoke("scandrop_copy_record", { id });
      showToast(t("sd.toastCopied"), 1500);
    } catch (e) {
      showToast(String(e), 2400);
    }
  };

  const hasScanDrop = snap.peerCount > 0;
  const hasRemote = (snap.remotePeerCount ?? 0) > 0;
  const paired = hasScanDrop || hasRemote;
  const dotKind = paired ? "live" : snap.wsConnected ? "connecting" : "idle";
  const routeLabel = snap.p2pConnected
    ? snap.p2pRoute === "lan"
      ? t("sd.routeLan")
      : snap.p2pRoute === "ts"
        ? t("sd.routeTs")
        : snap.p2pRoute === "ipv6"
          ? t("sd.routeIpv6")
          : t("sd.routeP2p")
    : t("sd.routeRelay");

  const headerStatus =
    hasRemote && !hasScanDrop
      ? snap.remotePeerName
        ? t("sd.statusRemote", { name: snap.remotePeerName })
        : t("sd.statusRemoteCount", { count: snap.remotePeerCount ?? 1 })
      : hasRemote && hasScanDrop
        ? t("sd.statusBoth", { name: snap.peerNames.concat(snap.remotePeerName ? [snap.remotePeerName] : []).join("、") })
        : hasScanDrop
          ? snap.peerNames.length
            ? t("sd.statusPeer", { route: routeLabel, name: snap.peerNames.join("、") })
            : t("sd.statusPeers", { count: snap.peerCount, route: routeLabel })
          : snap.wsConnected
            ? t("sd.statusWaiting")
            : snap.configured
              ? snap.statusText
              : t("sd.statusUnconfigured");

  if (compactBall) {
    const startBallPress = (e: React.PointerEvent<HTMLElement>) => {
      if (e.button !== 0) return;
      ballDraggedRef.current = false;
      const startX = e.clientX;
      const startY = e.clientY;
      const onMove = (ev: PointerEvent) => {
        if (Math.hypot(ev.clientX - startX, ev.clientY - startY) < 4) return;
        ballDraggedRef.current = true;
        cleanup();
        void getCurrentWebviewWindow().startDragging();
      };
      const cleanup = () => {
        window.removeEventListener("pointermove", onMove);
        window.removeEventListener("pointerup", cleanup);
        window.removeEventListener("pointercancel", cleanup);
      };
      window.addEventListener("pointermove", onMove);
      window.addEventListener("pointerup", cleanup);
      window.addEventListener("pointercancel", cleanup);
    };
    return (
      <div
        className={`sd-ball-shell ${dragActive ? "dragging" : ""}`}
        data-tauri-drag-region
        title={headerStatus}
        onPointerDown={startBallPress}
        onDoubleClick={() => void toggleBallMode(false)}
      >
        <button
          type="button"
          className="sd-ball-btn"
          title={headerStatus}
          onClick={() => {
            if (ballDraggedRef.current) {
              ballDraggedRef.current = false;
              return;
            }
            void toggleBallMode(false);
          }}
        >
          <span className={`sd-dot sd-ball-dot ${dotKind}`} />
          <IconDrop size={22} />
        </button>
      </div>
    );
  }

  return (
    <div className={`sd-shell ${dragActive ? "dragging" : ""}`}>
      {/* 顶部拖拽标题栏 */}
      <header className="sd-header">
        <div
          className="sd-drag"
          data-tauri-drag-region
          onMouseDown={(e) => {
            if (e.button === 0 && e.detail === 1) {
              void getCurrentWebviewWindow().startDragging();
            }
          }}
        >
          <span className={`sd-dot ${dotKind}`} data-tauri-drag-region />
          <span className="sd-status-text" data-tauri-drag-region>{headerStatus}</span>
        </div>
        <div className="sd-header-actions">
          <button
            type="button"
            className="icon-btn"
            onClick={() => void toggleBallMode(true)}
            title={t("sd.collapseBall")}
            aria-label={t("sd.collapseBall")}
          >
            <IconDrop size={14} />
          </button>
          <button
            type="button"
            className={`icon-btn ${tab === "settings" ? "on" : ""}`}
            onClick={() => setTab((cur) => (cur === "settings" ? (paired ? "transfer" : "pair") : "settings"))}
            title={t("sd.settings")}
            aria-label={t("sd.settings")}
          >
            <IconSettings size={15} />
          </button>
          <button
            type="button"
            className="icon-btn"
            onClick={closeWindow}
            title={t("sd.close")}
            aria-label={t("sd.close")}
          >
            <IconClose size={15} />
          </button>
        </div>
      </header>

      {/* 分段导航：文件传输 / 扫码配对 */}
      {tab !== "settings" && (
        <div className="sd-tabs">
          <div
            className="segmented sliding"
            role="tablist"
            style={{ "--seg-count": 2, "--seg-idx": tab === "transfer" ? 0 : 1 } as React.CSSProperties}
          >
            <span className="seg-thumb" aria-hidden="true" />
            <button
              type="button"
              role="tab"
              aria-selected={tab === "transfer"}
              className={tab === "transfer" ? "active" : ""}
              onClick={() => setTab("transfer")}
            >
              {t("sd.tabTransfer")}
              {snap.records.length > 0 ? ` (${snap.records.length})` : ""}
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={tab === "pair"}
              className={tab === "pair" ? "active" : ""}
              onClick={() => setTab("pair")}
            >
              {hasScanDrop ? t("sd.tabShare") : t("sd.tabPair")}
            </button>
          </div>
        </div>
      )}

      {/* 主内容区 */}
      <main className="sd-body">
        <DownloadRequests snap={snap} />
        {snap.errorText && (
          <div className="wd-status err" role="alert">
            {snap.errorText}
          </div>
        )}

        {/* 设置页 */}
        {tab === "settings" && (
          <div className="sd-settings">
            {!snap.scandropUrlLocked && (
              <label className="sp-input-group">
                <span className="am-label">{t("drop.urlLabel")}</span>
                <input
                  className="sp-input mono"
                  value={urlInput}
                  onChange={(e) => setUrlInput(e.target.value)}
                  placeholder={t("drop.urlPlaceholder")}
                  spellCheck={false}
                />
              </label>
            )}
            <label className="sp-input-group">
              <span className="am-label">{t("drop.hotkeyLabel")}</span>
              <input
                className="sp-input mono"
                value={hotkeyInput}
                onChange={(e) => setHotkeyInput(e.target.value)}
                placeholder={t("drop.hotkeyPlaceholder")}
                spellCheck={false}
              />
            </label>
            <label className="sp-input-group">
              <span className="am-label">{t("drop.tempDaysLabel")}</span>
              <input
                className="sp-input mono"
                type="number"
                min={0}
                value={tempDaysInput}
                onChange={(e) => setTempDaysInput(e.target.value)}
              />
              <span className="am-hint">{t("drop.tempDaysHint")}</span>
            </label>
            <label className="sd-switch-row">
              <span>{t("drop.floatToggle")}</span>
              <input
                type="checkbox"
                className="switch"
                checked={floatEnabledInput}
                onChange={(e) => setFloatEnabledInput(e.target.checked)}
              />
            </label>
            <button type="button" className="primary-btn small" style={{ width: "100%" }} onClick={() => void saveConfig()}>
              {t("drop.save")}
            </button>
          </div>
        )}

        {/* 配对 / 分享页 */}
        {tab === "pair" && (
          <PairPanel snap={snap} load={load} onSettings={() => setTab("settings")} onTransfer={() => setTab("transfer")} />
        )}

        {/* 文件传输页 */}
        {tab === "transfer" && (
          <div className="sd-transfer">
            {hasRemote && !hasScanDrop && (
              <div className="sd-banner ok">
                <span>{t("sd.remoteBanner", { name: snap.remotePeerName || t("common.thisComputer") })}</span>
              </div>
            )}
            {!paired && (
              <div className="sd-banner info">
                <span>{t("sd.noPeerBanner")}</span>
                <button
                  type="button"
                  className="chip-btn accent"
                  onClick={() => setTab(snap.configured ? "pair" : "settings")}
                >
                  {snap.configured ? t("sd.goPair") : t("sd.goConfig")}
                </button>
              </div>
            )}

            {/* 拖拽 / 选择文件区 */}
            <div
              className={`sd-dropzone ${dragActive ? "active" : ""} ${paired ? "" : "disabled"}`}
              role="button"
              tabIndex={paired ? 0 : -1}
              onClick={() => paired && fileInputRef.current?.click()}
              onKeyDown={(e) => (e.key === "Enter" || e.key === " ") && paired && fileInputRef.current?.click()}
            >
              <div className="sd-dropzone-icon">
                <IconDrop size={20} />
              </div>
              <div className="sd-dropzone-title">{t("sd.dropTitle")}</div>
              <div className="sd-dropzone-sub">{t("sd.dropSub")}</div>
              <input
                ref={fileInputRef}
                type="file"
                multiple
                style={{ display: "none" }}
                onChange={(e) => void onPickFiles(e.target.files)}
              />
            </div>

            {/* 发送文本 */}
            <div className="sd-text-row">
              <input
                className="sp-input"
                value={textDraft}
                onChange={(e) => setTextDraft(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter" && paired) void sendText();
                }}
                placeholder={t("sd.textPlaceholder")}
                disabled={!paired}
              />
              <button
                type="button"
                className="btn btn-sm btn-primary"
                disabled={!paired || !textDraft.trim()}
                onClick={() => void sendText()}
              >
                {t("sd.send")}
              </button>
            </div>

            {/* 剪贴板同步条 */}
            <div className="sd-card sd-clip">
              <div className="sd-clip-top">
                <div className="sd-clip-preview ellipsis" title={snap.clipPreview.summary}>
                  <span className="muted">{t("sd.clipboard")}：</span>
                  <span>{snap.clipPreview.summary}</span>
                </div>
                <button
                  type="button"
                  className="icon-btn"
                  style={{ width: 24, height: 24 }}
                  onClick={() => void invoke("scandrop_refresh_clipboard")}
                  title={t("sd.clipRefresh")}
                  aria-label={t("sd.clipRefresh")}
                >
                  <IconRefresh size={13} />
                </button>
              </div>
              <div className="sd-clip-bottom">
                <label className="wd-check small">
                  <input
                    type="checkbox"
                    checked={snap.autoSendOnJoin}
                    onChange={(e) => void invoke("scandrop_set_auto_send", { on: e.target.checked })}
                  />
                  <span className="muted">{t("sd.autoSendClip")}</span>
                </label>
                <button
                  type="button"
                  className="btn btn-sm btn-primary"
                  disabled={snap.clipPreview.kind === "none" || !paired}
                  onClick={() => void sendClipboard()}
                >
                  {t("sd.sendClip")}
                </button>
              </div>
            </div>

            {busyMsg && <div className="sd-toast">{busyMsg}</div>}

            {/* 传输记录 */}
            {snap.records.length > 0 && (
              <div className="sd-records">
                <div className="sd-records-head">
                  <span className="muted small">{t("sd.recent", { count: snap.records.length })}</span>
                  <button type="button" className="text-btn sd-clear-btn" onClick={() => void clearRecords()}>
                    {t("sd.clearRecords")}
                  </button>
                </div>
                {snap.records.map((rec) => (
                  <div key={rec.id} className={`sd-rec ${rec.dangerous ? "danger" : ""}`}>
                    <div className="sd-rec-top">
                      <span className={`sd-rec-tag ${rec.outgoing ? "out" : "in"}`}>
                        {rec.outgoing ? t("sd.tagOut") : t("sd.tagIn")}
                      </span>
                      <span className="sd-rec-title ellipsis">{rec.title}</span>
                      <button
                        type="button"
                        className="icon-btn"
                        style={{ width: 20, height: 20 }}
                        title={t("sd.removeRecord")}
                        onClick={() => void invoke("scandrop_remove_record", { id: rec.id })}
                      >
                        <IconClose size={11} />
                      </button>
                    </div>
                    <div className="sd-rec-preview">{rec.preview}</div>
                    <div className="sd-rec-actions">
                      {rec.url && (
                        <button
                          type="button"
                          className="chip-btn"
                          onClick={() => void invoke("scandrop_open_url", { url: rec.url })}
                        >
                          <IconExternal size={11} />
                          <span>{t("sd.openUrl")}</span>
                        </button>
                      )}
                      {rec.path && !rec.dangerous && (
                        <button
                          type="button"
                          className="chip-btn"
                          onClick={() => void invoke("scandrop_open_file", { path: rec.path })}
                        >
                          <span>{t("sd.openFile")}</span>
                        </button>
                      )}
                      {rec.path && (
                        <button
                          type="button"
                          className="chip-btn"
                          onClick={() => void invoke("scandrop_open_folder", { path: rec.path })}
                        >
                          <span>{t("sd.openFolder")}</span>
                        </button>
                      )}
                      {!rec.dangerous && (
                        <button type="button" className="chip-btn" onClick={() => void copyRecord(rec.id)}>
                          <IconCopy size={11} />
                          <span>{t("sd.copy")}</span>
                        </button>
                      )}
                    </div>
                  </div>
                ))}
              </div>
            )}
          </div>
        )}
      </main>
    </div>
  );
}
