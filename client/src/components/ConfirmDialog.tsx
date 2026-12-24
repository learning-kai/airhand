// 关闭控制台 / 切换为被控端之前的确认：这两个操作会断开所有会话。
import { useEffect, useState } from "react";
import { api } from "../lib/api";
import { quit } from "../lib/actions";
import { useT } from "../lib/i18n";
import { store, useStore } from "../lib/store";
import { IconPower } from "./Icons";

export function ConfirmDialog() {
  const t = useT();
  const c = useStore((s) => s.confirm);

  useEffect(() => {
    if (!c) return;
    const esc = (e: KeyboardEvent) => {
      if (e.key === "Escape") store.setConfirm(null);
    };
    window.addEventListener("keydown", esc);
    return () => window.removeEventListener("keydown", esc);
  }, [c]);

  if (!c) return null;
  const cancel = () => store.setConfirm(null);
  return (
    <div
      className="modal-backdrop"
      data-tauri-drag-region="false"
      onPointerDown={(e) => e.target === e.currentTarget && cancel()}
    >
      <div className="modal" role="alertdialog" aria-modal="true" aria-labelledby="confirm-title">
        <div className="modal-icon">
          <IconPower size={20} />
        </div>
        <h3 id="confirm-title">{t(`confirm.${c.kind}.title`)}</h3>
        <p>{t(`confirm.${c.kind}.body`, { n: c.sessions })}</p>
        <div className="modal-actions">
          <button className="ghost-btn" onClick={cancel}>
            {t("confirm.cancel")}
          </button>
          {/* 默认焦点在这里：Enter 确认，Esc 取消 */}
          <button className="danger-btn" autoFocus onClick={() => void quit(c.kind)}>
            {t(`confirm.${c.kind}.ok`)}
          </button>
        </div>
      </div>
    </div>
  );
}

export function HostApprovalDialog() {
  const t = useT();
  const request = useStore((s) => s.tray?.pendingApprovals?.[0]);
  const [busy, setBusy] = useState(false);
  useEffect(() => { setBusy(false); }, [request?.id]);
  if (!request) return null;
  const decide = async (approved: boolean) => {
    setBusy(true);
    try {
      await api.tray?.action(`${approved ? "approve_pairing" : "reject_pairing"}:${request.id}`);
    } catch (error) {
      store.showToast(String(error), false);
      setBusy(false);
    }
  };
  return (
    <div className="modal-backdrop" data-tauri-drag-region="false">
      <div className="modal" role="alertdialog" aria-modal="true" aria-labelledby="host-approval-title">
        <h3 id="host-approval-title">{t("tray.pendingApprovals")}</h3>
        <p>{t("tray.pendingApprovalText", { name: request.name || t("tray.controllers") })}</p>
        <p className="muted small">{t("tray.approvalScope")}</p>
        <div className="modal-actions">
          <button type="button" className="btn" autoFocus disabled={busy} onClick={() => void decide(false)}>{t("tray.reject")}</button>
          <button type="button" className="btn btn-primary" disabled={busy} onClick={() => void decide(true)}>{t("tray.allow")}</button>
        </div>
      </div>
    </div>
  );
}
