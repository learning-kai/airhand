import { useEffect, useMemo, useRef, useState } from "react";
import { api, type QrScanResult } from "../lib/api";
import { writeIosClipboard } from "../lib/download";
import { encodeQrMatrix } from "../lib/qr";
import { useT } from "../lib/i18n";
import { store } from "../lib/store";
import { formatAuthError } from "./AuthGate";
import { IconCheck, IconClose, IconCopy, IconMonitor, IconShield, IconWarn } from "./Icons";

export function QrMatrixSvg({ text, size = 184, className }: { text: string; size?: number; className?: string }) {
  const t = useT();
  const qr = useMemo(() => {
    const matrix = encodeQrMatrix(text);
    if (!matrix.length) return null;
    const paths: string[] = [];
    const pad = 4;
    for (const [row, cells] of matrix.entries()) {
      for (let col = 0; col < cells.length; col++) {
        if (!cells[col]) continue;
        const start = col;
        while (cells[col + 1]) col++;
        const width = col - start + 1;
        paths.push(`M${start + pad} ${row + pad}h${width}v1h-${width}z`);
      }
    }
    return { side: matrix.length + pad * 2, path: paths.join("") };
  }, [text]);
  if (!qr) return <span role="status" className="qr-unavailable">{t("qr.tooLong")}</span>;
  const pixels = Math.max(size, qr.side * 3);
  return (
    <svg
      className={className}
      viewBox={`0 0 ${qr.side} ${qr.side}`}
      width={pixels}
      height={pixels}
      shapeRendering="crispEdges"
      style={{ display: "block", maxWidth: "100%", height: "auto", background: "#fff" }}
    >
      <path d={qr.path} fill="#0f172a" />
    </svg>
  );
}

export function QrCopyButton({ uri, link = false }: { uri: string; link?: boolean }) {
  const t = useT();
  const [feedback, setFeedback] = useState<"copied" | "failed" | null>(null);
  const attempt = useRef(0);
  useEffect(() => {
    setFeedback(null);
    return () => { attempt.current++; };
  }, [uri]);
  useEffect(() => {
    if (!feedback) return;
    const timer = window.setTimeout(() => setFeedback(null), 2000);
    return () => window.clearTimeout(timer);
  }, [feedback]);

  const copy = async () => {
    const id = ++attempt.current;
    try {
      await writeIosClipboard(uri);
      if (id === attempt.current) setFeedback("copied");
    } catch {
      if (id === attempt.current) setFeedback("failed");
    }
  };
  const label = link ? t("sd.copyLink") : t("qr.copyUri");
  const success = link ? t("sd.copiedLink") : t("qr.copied");
  return (
    <button type="button" disabled={!uri} className={link ? "btn btn-sm" : "primary-btn compact"} onClick={copy}>
      {feedback === "copied" ? <IconCheck size={14} /> : <IconCopy size={14} />}
      <span aria-live="polite">{feedback === "failed" ? t("qr.copyFailed") : feedback ? success : label}</span>
    </button>
  );
}

export function QrShareModal({
  title,
  subtitle,
  uri,
  warning,
  onClose,
}: {
  title: string;
  subtitle?: string;
  uri: string;
  warning?: string;
  onClose: () => void;
}) {
  const t = useT();

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  return (
    <div
      className="modal-backdrop"
      role="dialog"
      aria-modal="true"
      data-tauri-drag-region="false"
      onPointerDown={(e) => e.target === e.currentTarget && onClose()}
    >
      <div className="modal qr-modal">
        <div className="qr-modal-head">
          <div>
            <h3>{title}</h3>
            {subtitle && <p className="muted small">{subtitle}</p>}
          </div>
          <button type="button" className="icon-btn subtle" onClick={onClose} aria-label={t("confirm.cancel")}>
            <IconClose size={16} />
          </button>
        </div>
        <div className="sp-qr-box">
          <QrMatrixSvg text={uri} size={196} />
        </div>
        <div className="sp-addr mono qr-modal-uri">{uri}</div>
        {warning && <p className="qr-modal-warn small">{warning}</p>}
        <div className="modal-actions">
          <button type="button" className="ghost-btn" onClick={onClose}>
            {t("common.close")}
          </button>
          <QrCopyButton uri={uri} />
        </div>
      </div>
    </div>
  );
}

/** 手机端（iOS）或桌面端扫描电脑登录二维码后的授权确认弹窗（对齐 Android AuthQrConfirmDialog） */
export function AuthQrConfirmModal({ qrId, onClose }: { qrId: string; onClose: () => void }) {
  const t = useT();
  const [info, setInfo] = useState<QrScanResult | null>(null);
  const [loading, setLoading] = useState(true);
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let active = true;
    setLoading(true);
    setError(null);
    const fn = api.account?.qrScan;
    if (!fn) {
      setLoading(false);
      setError(t("auth.err.generic"));
      return;
    }
    void fn(qrId)
      .then((res) => {
        if (!active) return;
        setInfo(res);
        setLoading(false);
      })
      .catch((ex) => {
        if (!active) return;
        setError(formatAuthError(ex, t));
        setLoading(false);
      });
    return () => {
      active = false;
    };
  }, [qrId, t]);

  const decide = async (approve: boolean) => {
    const fn = api.account?.qrConfirm;
    if (!fn || submitting) return;
    setSubmitting(true);
    setError(null);
    try {
      await fn(qrId, approve);
      store.showToast(t(approve ? "qr.authApproved" : "qr.authRejected"), true);
      onClose();
    } catch (ex) {
      setError(formatAuthError(ex, t));
      setSubmitting(false);
    }
  };

  return (
    <div
      className="modal-backdrop"
      role="dialog"
      aria-modal="true"
      data-tauri-drag-region="false"
      onPointerDown={(e) => e.target === e.currentTarget && !submitting && onClose()}
    >
      <div className="modal qr-modal">
        <div className="qr-modal-head">
          <div style={{ display: "flex", alignItems: "center", gap: 10 }}>
            <span className="uu-panel-badge accent">
              <IconShield size={16} />
            </span>
            <div>
              <h3>{t("qr.authConfirmTitle")}</h3>
              <p className="muted small">{t("qr.authConfirmSub")}</p>
            </div>
          </div>
          <button type="button" className="icon-btn subtle" disabled={submitting} onClick={onClose} aria-label={t("confirm.cancel")}>
            <IconClose size={16} />
          </button>
        </div>

        {loading ? (
          <div style={{ display: "flex", alignItems: "center", justifyContent: "center", gap: 10, padding: "24px 0" }}>
            <span className="spinner" />
            <span className="muted small">{t("qr.authConfirmLoading")}</span>
          </div>
        ) : error ? (
          <div className="error-box left" role="alert" style={{ margin: "12px 0" }}>
            <IconWarn size={15} />
            <span>{error}</span>
          </div>
        ) : info ? (
          <div className="st-card" style={{ padding: "12px 14px", margin: "10px 0" }}>
            <div style={{ display: "flex", alignItems: "center", gap: 10 }}>
              <IconMonitor size={20} />
              <div style={{ minWidth: 0 }}>
                <div style={{ fontWeight: 600 }} className="ellipsis">{info.deviceName}</div>
                <div className="muted small">
                  {info.platform.toUpperCase()} · {info.phone}
                </div>
              </div>
            </div>
          </div>
        ) : null}

        <div className="modal-actions">
          <button
            type="button"
            className="ghost-btn"
            disabled={submitting}
            onClick={() => (info ? void decide(false) : onClose())}
          >
            {info ? t("qr.authRejectBtn") : t("common.close")}
          </button>
          {info && (
            <button
              type="button"
              className="primary-btn compact"
              disabled={submitting}
              onClick={() => void decide(true)}
            >
              <IconCheck size={14} />
              <span>{submitting ? t("qr.authSubmitting") : t("qr.authApproveBtn")}</span>
            </button>
          )}
        </div>
      </div>
    </div>
  );
}
