import { useRef, useState, type FormEvent } from "react";
import { api, toProblem, type ParsedInvite, type ServerEntry } from "../lib/api";
import { useT } from "../lib/i18n";
import { problemText } from "../lib/messages";
import { store, useStore } from "../lib/store";
import { IconServer, IconWarn } from "./Icons";

/**
 * 首次启动且尚未配置中转服务器时的极简引导页：
 * 主路径：粘贴好友发来的 `airhand://server?...` 配置码（显式按钮读剪贴板，绝不静默嗅探）；
 * 次路径：底部折叠的手动填写服务器地址与证书指纹表单。
 */
export function ServerOnboarding() {
  const t = useT();
  const app = useStore((s) => s.app);
  const [inviteText, setInviteText] = useState("");
  const [parsed, setParsed] = useState<ParsedInvite | null>(null);
  const [parseErr, setParseErr] = useState<string | null>(null);
  const [manualOpen, setManualOpen] = useState(false);
  const [manualName, setManualName] = useState("");
  const [manualAddr, setManualAddr] = useState("");
  const [manualFp, setManualFp] = useState("");
  const [saving, setSaving] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  const parseReqRef = useRef(0);

  const inspectInvite = async (raw: string) => {
    const reqId = ++parseReqRef.current;
    setInviteText(raw);
    setErr(null);
    const trimmed = raw.trim();
    if (!trimmed) {
      setParsed(null);
      setParseErr(null);
      return;
    }
    if (!api.parseServerInvite) return;
    try {
      const p = await api.parseServerInvite(trimmed);
      if (reqId !== parseReqRef.current) return;
      setParsed(p);
      setParseErr(null);
    } catch (ex) {
      if (reqId !== parseReqRef.current) return;
      setParsed(null);
      setParseErr(problemText(toProblem(ex)));
    }
  };

  const pasteClipboard = async () => {
    setErr(null);
    try {
      const text = await api.localClipboardText();
      if (!text.trim()) return;
      await inspectInvite(text);
    } catch (ex) {
      setErr(problemText(toProblem(ex)));
    }
  };

  const saveProfile = async (profile: ServerEntry) => {
    if (saving) return;
    setSaving(true);
    setErr(null);
    try {
      const existing = app?.servers ?? [];
      const nextList = [...existing.filter((s) => s.addr !== profile.addr), profile];
      const next = api.saveServers
        ? await api.saveServers(nextList, profile.addr)
        : api.saveServer
          ? await api.saveServer(profile.addr, profile.fp)
          : null;
      if (next) {
        store.setApp(next);
      }
    } catch (ex) {
      setErr(problemText(toProblem(ex)));
    } finally {
      setSaving(false);
    }
  };

  const submitInvite = async (e: FormEvent) => {
    e.preventDefault();
    if (!inviteText.trim() || saving) return;
    let target = parsed;
    if (!target && api.parseServerInvite) {
      try {
        target = await api.parseServerInvite(inviteText.trim());
        setParsed(target);
        setParseErr(null);
      } catch (ex) {
        setParseErr(problemText(toProblem(ex)));
        return;
      }
    }
    if (!target) return;
    await saveProfile({
      name: target.name || target.addr,
      addr: target.addr,
      fp: target.fp,
    });
  };

  const submitManual = async (e: FormEvent) => {
    e.preventDefault();
    if (!manualAddr.trim() || saving) return;
    await saveProfile({
      name: manualName.trim() || manualAddr.trim(),
      addr: manualAddr.trim(),
      fp: manualFp.trim(),
    });
  };

  return (
    <div className="onboarding-shell">
      <div className="onboarding-card">
        <div className="onboarding-head">
          <span className="sp-icon offline">
            <IconServer size={20} />
          </span>
          <div>
            <h1 className="onboarding-title">{t("server.onboardingTitle")}</h1>
            <p className="onboarding-sub">{t("server.onboardingSubtitle")}</p>
          </div>
        </div>

        <div className="onboarding-preview" style={{ marginBottom: 14 }}>
          <div className="sp-actions" style={{ justifyContent: "stretch", marginBottom: 6 }}>
            <button
              type="button"
              className="primary-btn"
              style={{ width: "100%" }}
              disabled={saving}
              onClick={() => store.setSkipRelayOnboarding(true)}
            >
              {t("server.skipDirectOnly")}
            </button>
          </div>
          <div className="muted small">{t("server.lanQuickDesc")}</div>
        </div>

        <div className="onboarding-divider" style={{ marginBottom: 10 }}>
          <span className="muted small">{t("server.relaySectionTitle")}</span>
        </div>

        <form className="sp-form" onSubmit={(e) => void submitInvite(e)}>
          <div className="am-row-line">
            <span className="am-label">{t("server.importInvite")}</span>
            <button type="button" className="chip-btn" disabled={saving} onClick={() => void pasteClipboard()}>
              {t("server.pasteFromClipboard")}
            </button>
          </div>
          <input
            className="sp-input mono"
            type="text"
            value={inviteText}
            onChange={(e) => void inspectInvite(e.target.value)}
            placeholder={t("server.invitePlaceholder")}
            spellCheck={false}
            disabled={saving}
          />
          {parsed && (
            <div className="onboarding-preview">
              <div className="onboarding-preview-name">{parsed.name || parsed.addr}</div>
              <div className="mono onboarding-preview-addr">{parsed.addr}</div>
              {!parsed.fp && <div className="badge warn">{t("server.tofuWarn")}</div>}
            </div>
          )}
          {(parseErr || err) && (
            <div className="error-box left" role="alert">
              <IconWarn size={15} />
              <span>{parseErr || err}</span>
            </div>
          )}
          <div className="sp-actions">
            <button type="submit" className="chip-btn accent" disabled={saving || !inviteText.trim() || !!parseErr}>
              {t(saving ? "server.saving" : "server.save")}
            </button>
          </div>
        </form>

        <div className="onboarding-divider">
          <button type="button" className="link-btn" onClick={() => setManualOpen((v) => !v)}>
            {t("server.onboardingManual")}
          </button>
        </div>

        {manualOpen && (
          <form className="sp-form" onSubmit={(e) => void submitManual(e)}>
            <label className="sp-input-group">
              <span className="am-label">{t("server.name")}</span>
              <input
                className="sp-input"
                type="text"
                value={manualName}
                onChange={(e) => setManualName(e.target.value)}
                placeholder={t("server.namePlaceholder")}
                disabled={saving}
              />
            </label>
            <label className="sp-input-group">
              <span className="am-label">{t("server.address")}</span>
              <input
                className="sp-input mono"
                type="text"
                value={manualAddr}
                onChange={(e) => setManualAddr(e.target.value)}
                placeholder={t("server.addressPlaceholder")}
                spellCheck={false}
                disabled={saving}
              />
            </label>
            <label className="sp-input-group">
              <span className="am-label">{t("server.fingerprint")}</span>
              <input
                className="sp-input mono"
                type="text"
                value={manualFp}
                onChange={(e) => setManualFp(e.target.value)}
                placeholder={t("server.fingerprintPlaceholder")}
                spellCheck={false}
                disabled={saving}
              />
            </label>
            <div className="sp-actions">
              <button type="submit" className="chip-btn accent" disabled={saving || !manualAddr.trim()}>
                {t(saving ? "server.saving" : "server.save")}
              </button>
            </div>
          </form>
        )}
      </div>
    </div>
  );
}
