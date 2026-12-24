import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useRef, useState } from "react";
import { readIosShareState, type IosShareState } from "../lib/actions";
import { useT } from "../lib/i18n";
import { formatDeviceInvite } from "../lib/qrInvite";
import { store, useStore } from "../lib/store";
import { CopyButton, formatCode6 } from "./AppMenu";
import { IconEye, IconMonitor, IconQr, IconRefresh, IconShield } from "./Icons";

const empty: IosShareState = {
  broadcastAvailable: false,
  awaitingBroadcast: false,
  localCode: null,
  localHostKey: null,
  running: false,
  capturing: false,
  server: "",
  serverProblem: null,
  code: null,
  pairingCode: null,
  pairingLocked: false,
  pairedCount: 0,
  viewerCount: 0,
  viewers: [],
  error: null,
};

export function IosScreenShare() {
  const t = useT();
  const app = useStore((s) => s.app);
  const [state, setState] = useState(empty);
  const [starting, setStarting] = useState(false);
  const [cmdBusy, setCmdBusy] = useState<string | null>(null);
  const [revealPairing, setRevealPairing] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const mounted = useRef(false);
  const [readError, setReadError] = useState<string | null>(null);
  const refresh = useCallback(async () => {
    try {
      const next = await readIosShareState();
      if (mounted.current && next) {
        setReadError(null);
        setState(next);
      }
    } catch (e) {
      if (mounted.current) setReadError(String(e));
    }
  }, []);

  useEffect(() => {
    mounted.current = true;
    let active = true;
    let timer: number;
    const poll = async () => {
      if (!document.hidden) await refresh();
      if (active) timer = window.setTimeout(poll, 1000);
    };
    void poll();
    return () => {
      active = false;
      mounted.current = false;
      window.clearTimeout(timer);
    };
  }, [refresh]);

  const start = async () => {
    setStarting(true);
    setError(null);
    try {
      await invoke("ios_share_start");
      await refresh();
    } catch (e) {
      setError(String(e));
    } finally {
      setStarting(false);
    }
  };

  const stop = async () => {
    setError(null);
    try {
      await invoke("ios_share_stop");
    } catch (e) {
      setError(String(e));
    }
    await refresh();
  };

  const runCommand = async (op: string) => {
    if (cmdBusy) return;
    setCmdBusy(op);
    setError(null);
    try {
      await invoke("ios_share_command", { op });
      await refresh();
    } catch (e) {
      setError(String(e));
    } finally {
      setCmdBusy(null);
    }
  };

  const displayCode = state.code || state.localCode;
  const running = state.running || state.capturing;
  const waiting = state.awaitingBroadcast || starting;
  const viewers = state.viewers ?? [];

  const openShareQr = () => {
    if (!displayCode) return;
    try {
      const locked = !!app?.addressesLocked;
      const uri = formatDeviceInvite({
        code: displayCode,
        pairing: state.pairingLocked ? null : state.pairingCode,
        name: app?.hostname || "iPhone",
        server: locked ? null : app?.activeServer || app?.server || null,
        fp: locked ? null : app?.serverFp || null,
      });
      store.openQrModal({
        title: t("qr.hostTitle"),
        subtitle:
          state.pairedCount > 0
            ? t("qr.hostPairedSubtitle", { count: state.pairedCount })
            : t("qr.hostSubtitle"),
        uri,
      });
    } catch (e) {
      setError(String(e));
    }
  };

  return (
    <div className="st-stack">
      <section className="st-card uu-panel ios-share-panel">
        <div className="uu-panel-head">
          <div className="uu-panel-title-wrap">
            <span className="uu-panel-badge">
              <IconMonitor size={18} />
            </span>
            <div>
              <h2 className="uu-panel-title">{t("iosShare.title")}</h2>
              <p className="uu-panel-sub">{app?.hostname || "iOS"}</p>
            </div>
          </div>
          <span className={`nt-status-pill ${running ? "connected" : "idle"}`}>
            <span className={`dot ${running ? "live" : "idle"}`} />
            {t(running ? "iosShare.active" : waiting ? "iosShare.starting" : "iosShare.inactive")}
          </span>
        </div>

        <div className="uu-panel-body">
          <p className="muted small ios-share-copy">
            {t(state.broadcastAvailable ? "iosShare.broadcast" : "iosShare.explanation")}
          </p>
          {running && <p className="muted small ios-share-copy">{t("iosShare.controls")}</p>}

          {state.pendingApprovals?.map((request) => (
            <div className="st-row" role="group" aria-label={t("tray.pendingApprovals")} key={request.id}>
              <div className="st-row-main">
                <span className="st-row-title">{request.name || "iOS"}</span>
                <span className="st-row-hint">{t("tray.pendingApprovals")}</span>
              </div>
              <button className="btn btn-sm" disabled={cmdBusy !== null} onClick={() => void runCommand(`rejectPairing:${request.id}`)}>{t("tray.reject")}</button>
              <button className="btn btn-sm btn-primary" disabled={cmdBusy !== null} onClick={() => void runCommand(`approvePairing:${request.id}`)}>{t("tray.allow")}</button>
            </div>
          ))}

          {displayCode && (
            <div className="uu-code-block">
              <span className="uu-code-label">{t("hostCard.code")}</span>
              <div className="uu-code-main-row">
                <code className="uu-big-code">{formatCode6(displayCode)}</code>
                <div className="uu-code-actions">
                  <button
                    type="button"
                    className="chip-btn accent"
                    onClick={openShareQr}
                    title={t("qr.hostTitle")}
                  >
                    <IconQr size={13} />
                    <span>{t("qr.shareHostBtn")}</span>
                  </button>
                  <CopyButton text={displayCode} />
                </div>
              </div>
            </div>
          )}

          {running && state.pairingCode && (
            <div className="uu-pairing-box">
              <div className="uu-pairing-meta">
                <span className="uu-code-label">
                  {t("hostCard.pairing")}
                  {state.pairedCount > 0 && (
                    <span className="nt-host-paired-count">
                      {" "}· {t("tray.pairedReady", { count: state.pairedCount })}
                    </span>
                  )}
                </span>
                {state.pairingLocked ? (
                  <span className="badge err">{t("tray.pairingLocked")}</span>
                ) : (
                  <code className="uu-sub-code">
                    {state.pairedCount === 0 || revealPairing
                      ? formatCode6(state.pairingCode)
                      : "••• •••"}
                  </code>
                )}
              </div>
              <div className="uu-pairing-actions">
                {!state.pairingLocked && state.pairedCount > 0 && (
                  <button
                    type="button"
                    className="icon-btn"
                    title={t(revealPairing ? "hostCard.hidePairing" : "hostCard.showPairing")}
                    onClick={() => setRevealPairing((v) => !v)}
                  >
                    <IconEye size={14} />
                  </button>
                )}
                {!state.pairingLocked && <CopyButton text={state.pairingCode} compact />}
                <button
                  type="button"
                  className="icon-btn"
                  disabled={cmdBusy !== null}
                  title={t("iosShare.newPairing")}
                  onClick={() => void runCommand("newPairingCode")}
                >
                  <IconRefresh size={13} />
                </button>
              </div>
            </div>
          )}

          {(error || readError || state.error || state.serverProblem) && (
            <p role="alert" className="small" style={{ color: "var(--bad, #ef4444)", margin: 0 }}>
              {error || readError || state.error || state.serverProblem}
            </p>
          )}

          <div className="ios-share-actions">
            {running || state.awaitingBroadcast ? (
              <button type="button" className="btn btn-danger-soft" onClick={() => void stop()}>
                {t(running ? "iosShare.stop" : "confirm.cancel")}
              </button>
            ) : (
              <button
                type="button"
                className="btn btn-primary"
                disabled={starting}
                onClick={() => void start()}
              >
                {starting ? t("iosShare.starting") : t("iosShare.start")}
              </button>
            )}
            {displayCode && (
              <button
                type="button"
                className="btn btn-tonal"
                disabled={cmdBusy !== null}
                onClick={() => void runCommand("newCode")}
              >
                <IconRefresh size={13} />
                <span>{t("iosShare.newCode")}</span>
              </button>
            )}
            {state.pairedCount > 0 && (
              <button
                type="button"
                className="btn"
                disabled={cmdBusy !== null}
                onClick={() => void runCommand("forgetPaired")}
              >
                <IconShield size={13} />
                <span>{t("iosShare.forgetPaired")} ({state.pairedCount})</span>
              </button>
            )}
          </div>
        </div>
      </section>

      {running && viewers.length > 0 && (
        <section className="st-section">
          <div className="sd-records-head">
            <span className="st-section-title">
              {t("iosShare.viewersTitle")} ({viewers.length})
            </span>
            <button
              type="button"
              className="text-btn sd-clear-btn"
              disabled={cmdBusy !== null}
              onClick={() => void runCommand("kickAll")}
            >
              {t("iosShare.kickAll")}
            </button>
          </div>
          <div className="st-card">
            {viewers.map((v) => (
              <div key={v.id} className="st-row">
                <div className="st-row-text">
                  <div className="st-row-title">{v.name || "Device"}</div>
                  <div className="st-row-desc mono">
                    {[v.ip, v.safety].filter(Boolean).join(" · ")}
                  </div>
                </div>
                <span className="dot live" />
              </div>
            ))}
          </div>
        </section>
      )}
    </div>
  );
}
