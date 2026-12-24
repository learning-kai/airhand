// 私有版「账号与云同步」设置页：彻底替代 WebDAV 与配置码导入导出，同一账号仅维护唯一一份云端配置供多端复用。
import { useEffect, useState } from "react";
import {
  api,
  toProblem,
  type LoggedInSession,
  type WebDavConfig,
} from "../lib/api";
import {
  captureAccountDataScope,
  isCurrentAccountDataScope,
  refreshWebDavPeriodicSync,
  runCloudSync,
  scheduleWebDavAutoSync,
  updateAccountState,
} from "../lib/actions";
import { useT } from "../lib/i18n";
import { problemText } from "../lib/messages";
import { useStore } from "../lib/store";
import { AuthGate, PasswordInput, formatAuthError, validatePasswordLocal } from "./AuthGate";
import { CaptchaModal } from "./CaptchaModal";
import { IOS } from "../lib/ios";
import { scanAndApplyIosQr } from "../lib/inviteDispatch";
import { IconCheck, IconCloud, IconMonitor, IconQr, IconRefresh, IconShield, IconWarn } from "./Icons";

const DEFAULT_ACCOUNT_SYNC: WebDavConfig = {
  url: "",
  username: "",
  password: "",
  remoteFile: "airhand-sync.json",
  profileId: "",
  autoSync: true,
  autoSyncIntervalMin: 30,
  backupRetention: 1,
  syncDevices: true,
  syncServer: false,
  syncSettings: true,
  sourceProfile: "__all__",
  lastSyncAt: 0,
  lastSyncStatus: "",
  deletedDevices: {},
};

function maskPhoneDisplay(phone: string): string {
  const s = phone.trim();
  if (/^\+861\d{10}$/.test(s)) return `+86 ${s.slice(3, 6)} ${s.slice(6, 10)} ${s.slice(10)}`;
  return s || "—";
}

function formatSyncTime(ts: number): string {
  if (!ts || ts <= 0) return "—";
  try {
    return new Date(ts).toLocaleString();
  } catch {
    return "—";
  }
}

export function AccountSettingsTab() {
  const t = useT();
  const account = useStore((s) => s.account);
  const authApi = api.account;
  const syncApi = api.webdav;

  const [cfg, setCfg] = useState<WebDavConfig>(DEFAULT_ACCOUNT_SYNC);
  const sync = useStore((s) => s.accountSync);
  const profiles = sync?.profiles ?? [];
  const [configReady, setConfigReady] = useState(false);
  const [savingConfig, setSavingConfig] = useState(false);
  const [busySync, setBusySync] = useState<null | "sync" | "backup" | "restore">(null);
  const [syncNotice, setSyncNotice] = useState<{ ok: boolean; text: string } | null>(null);
  const [switchingAccount, setSwitchingAccount] = useState<string | null>(null);
  const [accountSwitchNotice, setAccountSwitchNotice] = useState<string | null>(null);
  const [addingAccount, setAddingAccount] = useState(false);

  // 修改 / 设置密码
  const [pwOpen, setPwOpen] = useState(false);
  const [pwUseSms, setPwUseSms] = useState(false);
  const [curPw, setCurPw] = useState("");
  const [newPw, setNewPw] = useState("");
  const [confirmPw, setConfirmPw] = useState("");
  const [smsCode, setSmsCode] = useState("");
  const [cooldown, setCooldown] = useState(0);
  const [pwBusy, setPwBusy] = useState(false);
  const [pwNotice, setPwNotice] = useState<{ ok: boolean; text: string } | null>(null);
  const [loggingOut, setLoggingOut] = useState(false);
  const [sessions, setSessions] = useState<LoggedInSession[]>([]);
  const [sessionsLoading, setSessionsLoading] = useState(false);
  const [kickingId, setKickingId] = useState<string | null>(null);
  const [sessionsNotice, setSessionsNotice] = useState<{ ok: boolean; text: string } | null>(null);
  const [captchaReq, setCaptchaReq] = useState<{
    purpose: "sms" | "reset";
    onToken: (token: string) => Promise<void>;
  } | null>(null);

  const loadSessions = async () => {
    if (!authApi || !account?.loggedIn) return;
    const scope = captureAccountDataScope();
    setSessionsLoading(true);
    try {
      const res = await authApi.sessions();
      if (!isCurrentAccountDataScope(scope)) return;
      setSessions(res.sessions ?? []);
    } catch (e) {
      setSessionsNotice({ ok: false, text: formatAuthError(e, t) });
    } finally {
      setSessionsLoading(false);
    }
  };

  useEffect(() => {
    if (!authApi || !account?.loggedIn) return;
    void loadSessions();
  }, [authApi, account?.loggedIn, account?.userId]);

  const handleKickSession = async (sessionId: string) => {
    if (!authApi || kickingId) return;
    setKickingId(sessionId);
    setSessionsNotice(null);
    try {
      const res = await authApi.revokeSession(sessionId);
      setSessions(res.sessions ?? []);
      setSessionsNotice({ ok: true, text: t("account.sessions.kicked") });
    } catch (e) {
      setSessionsNotice({ ok: false, text: formatAuthError(e, t) });
    } finally {
      setKickingId(null);
    }
  };

  const handleKickOthers = async () => {
    if (!authApi || kickingId) return;
    const otherCount = sessions.filter((s) => !s.isCurrent).length;
    if (otherCount <= 0) return;
    setKickingId("__all__");
    setSessionsNotice(null);
    try {
      const res = await authApi.revokeOtherSessions();
      setSessions(res.sessions ?? []);
      setSessionsNotice({ ok: true, text: t("account.sessions.kickedOthers", { count: otherCount }) });
    } catch (e) {
      setSessionsNotice({ ok: false, text: formatAuthError(e, t) });
    } finally {
      setKickingId(null);
    }
  };

  const platformBadge = (p: string) => {
    switch (p.toLowerCase()) {
      case "windows":
        return "Windows";
      case "android":
        return "Android";
      case "macos":
        return "macOS";
      case "ios":
        return "iOS";
      case "linux":
        return "Linux";
      default:
        return p || "Device";
    }
  };

  useEffect(() => {
    if (!syncApi || !account?.loggedIn) return;
    const scope = captureAccountDataScope();
    let alive = true;
    void syncApi
      .loadConfig(account.userId)
      .then((c) => {
        if (!alive || !isCurrentAccountDataScope(scope)) return;
        setCfg({
          ...c,
          remoteFile: "airhand-sync.json",
          sourceProfile: "__all__",
          backupRetention: 1,
          syncServer: false,
        });
        setConfigReady(true);
      })
      .catch((error) => {
        if (alive && isCurrentAccountDataScope(scope)) setSyncNotice({ ok: false, text: problemText(toProblem(error)) });
      });
    return () => {
      alive = false;
    };
  }, [syncApi, account?.loggedIn, account?.userId]);

  useEffect(() => {
    if (cooldown <= 0) return;
    const id = window.setInterval(() => setCooldown((c) => (c <= 1 ? 0 : c - 1)), 1000);
    return () => window.clearInterval(id);
  }, [cooldown]);

  const patchSync = (p: Partial<WebDavConfig>) => {
    if (!syncApi || !account?.loggedIn || !configReady || savingConfig) return;
    const scope = captureAccountDataScope();
    const next: WebDavConfig = {
      ...cfg,
      ...p,
      remoteFile: "airhand-sync.json",
      sourceProfile: "__all__",
      backupRetention: 1,
      syncServer: false,
    };
    setCfg(next);
    setSavingConfig(true);
    setSyncNotice(null);
    void syncApi.saveConfig(next, account.userId)
      .then((saved) => {
        if (!isCurrentAccountDataScope(scope)) return;
        setCfg(saved);
        void refreshWebDavPeriodicSync(saved);
        scheduleWebDavAutoSync(0);
      })
      .catch((error) => {
        if (!isCurrentAccountDataScope(scope)) return;
        setCfg(cfg);
        setSyncNotice({ ok: false, text: problemText(toProblem(error)) });
      })
      .finally(() => setSavingConfig(false));
  };

  const syncDisabled = !configReady || savingConfig || busySync !== null || (!cfg.syncDevices && !cfg.syncSettings);
  const runSyncAction = async (kind: "sync" | "backup" | "restore") => {
    if (!syncApi || syncDisabled || !account?.loggedIn) return;
    setBusySync(kind);
    setSyncNotice(null);
    const accountScope = captureAccountDataScope();
    try {
      if (!(await runCloudSync(kind, accountScope))) return;
      if (!isCurrentAccountDataScope(accountScope)) return;
      setSyncNotice({
        ok: true,
        text:
          kind === "backup"
            ? t("account.sync.backupOk")
            : kind === "restore"
              ? t("account.sync.restoreOk")
              : t("account.sync.syncOk"),
      });
    } catch (e) {
      const prob = toProblem(e);
      const detail = prob.kind === "failed" ? prob.detail : "";
      setSyncNotice({
        ok: false,
        text: detail.includes("AUTH:") ? formatAuthError(e, t) : problemText(prob),
      });
    } finally {
      setBusySync(null);
    }
  };

  const sendResetCode = () => {
    if (!authApi || !account?.phone || cooldown > 0) return;
    setPwNotice(null);
    const phone = account.phone;
    setCaptchaReq({
      purpose: "sms",
      onToken: async (captchaToken) => {
        try {
          await authApi.sendSms(phone, captchaToken);
          setCooldown(60);
          setPwNotice({ ok: true, text: t("auth.smsSent") });
        } catch (e) {
          setPwNotice({ ok: false, text: formatAuthError(e, t) });
        }
      },
    });
  };

  const submitPasswordChange = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!authApi || pwBusy) return;
    setPwNotice(null);
    if (!validatePasswordLocal(newPw)) {
      return setPwNotice({ ok: false, text: t("auth.err.passwordRule") });
    }
    if (newPw !== confirmPw) {
      return setPwNotice({ ok: false, text: t("auth.err.passwordMismatch") });
    }
    if (pwUseSms && account?.phone) {
      if (!/^\d{4,8}$/.test(smsCode.trim())) {
        return setPwNotice({ ok: false, text: t("auth.err.otpInvalid") });
      }
      const phone = account.phone;
      const code = smsCode.trim();
      const pw = newPw;
      setCaptchaReq({
        purpose: "reset",
        onToken: async (captchaToken) => {
          setPwBusy(true);
          try {
            const nextState = await authApi.resetPassword(phone, code, pw, captchaToken);
            updateAccountState(nextState);
            setCurPw("");
            setNewPw("");
            setConfirmPw("");
            setSmsCode("");
            setPwOpen(false);
            setPwNotice({ ok: true, text: t("account.passwordUpdated") });
          } catch (err) {
            setPwNotice({ ok: false, text: formatAuthError(err, t) });
          } finally {
            setPwBusy(false);
          }
        },
      });
      return;
    }
    setPwBusy(true);
    try {
      const nextState = await authApi.setPassword(newPw, account?.passwordSet && curPw ? curPw : null);
      updateAccountState(nextState);
      setCurPw("");
      setNewPw("");
      setConfirmPw("");
      setSmsCode("");
      setPwOpen(false);
      setPwNotice({ ok: true, text: t("account.passwordUpdated") });
    } catch (err) {
      setPwNotice({ ok: false, text: formatAuthError(err, t) });
    } finally {
      setPwBusy(false);
    }
  };

  const handleLogout = async () => {
    if (!authApi || loggingOut) return;
    setLoggingOut(true);
    try {
      const st = await authApi.logout();
      updateAccountState(st);
    } finally {
      setLoggingOut(false);
    }
  };

  const handleSwitchAccount = async (userId: string) => {
    if (!authApi || switchingAccount) return;
    setSwitchingAccount(userId);
    setAccountSwitchNotice(null);
    try {
      const next = await authApi.switchSavedAccount(userId);
      updateAccountState(next);
    } catch (error) {
      setAccountSwitchNotice(formatAuthError(error, t));
    } finally {
      setSwitchingAccount(null);
    }
  };

  return (
    <div className="st-col-split">
      <div className="st-col">
        {/* 分组 1：受邀账号与安全卡片 */}
        <section className="st-section">
        <div className="st-section-title">{t("account.sectionTitle")}</div>
        <div className="st-card account-card">
          <div className="account-hero">
            <div className="account-hero-left">
              <div className="account-avatar" aria-hidden="true">
                <IconShield size={20} />
              </div>
              <div className="st-row-text">
                <div className="account-phone-line">
                  <span className="account-phone">{maskPhoneDisplay(account?.phone ?? "")}</span>
                  <span className="account-badge">
                    <IconCheck size={11} />
                    <span>{t("auth.inviteOnlyShort")}</span>
                  </span>
                </div>
                <div className="st-row-desc">
                  {account?.offlineGrace ? t("account.statusOfflineGrace") : t("account.statusVerified")}
                </div>
              </div>
            </div>
            <div className="account-hero-actions">
              <button type="button" className="btn btn-sm" onClick={() => setAddingAccount(true)}>
                {t("account.addAccount")}
              </button>
              <button
                type="button"
                className="btn btn-sm"
                onClick={() => {
                  setPwOpen((v) => !v);
                  setPwNotice(null);
                }}
              >
                {account?.passwordSet ? t("account.changePassword") : t("account.setPassword")}
              </button>
              <button
                type="button"
                className="btn btn-sm btn-danger-soft"
                disabled={loggingOut}
                onClick={() => void handleLogout()}
              >
                {loggingOut ? t("common.connecting") : t("account.logoutBtn")}
              </button>
            </div>
          </div>

          {(account?.savedAccounts?.length ?? 0) > 1 && (
            <div className="account-saved-list">
              <div className="account-saved-heading">{t("account.savedAccountsTitle")}</div>
              {account?.savedAccounts?.map((saved) => (
                <div className="account-saved-row" key={saved.userId}>
                  <span className="account-phone">{maskPhoneDisplay(saved.phone)}</span>
                  {saved.active ? (
                    <span className="account-pill-status ok">{t("account.activeAccount")}</span>
                  ) : (
                    <button
                      type="button"
                      className="btn btn-sm"
                      disabled={switchingAccount !== null}
                      onClick={() => void handleSwitchAccount(saved.userId)}
                    >
                      {switchingAccount === saved.userId ? t("common.connecting") : t("account.switchAccount")}
                    </button>
                  )}
                </div>
              ))}
              {accountSwitchNotice && <div className="inline-error">{accountSwitchNotice}</div>}
            </div>
          )}

          {IOS && account?.loggedIn && (
            <div className="st-row account-meta-row">
              <div className="st-row-text">
                <div className="st-row-title">{t("qr.scanLoginPc")}</div>
                <div className="st-row-desc">{t("qr.scanLoginPcDesc")}</div>
              </div>
              <button
                type="button"
                className="btn btn-sm btn-primary"
                onClick={() => void scanAndApplyIosQr()}
              >
                <IconQr size={14} />
                <span>{t("qr.scanBtn")}</span>
              </button>
            </div>
          )}

          <div className="st-row account-meta-row">
            <div className="st-row-text">
              <div className="st-row-title">{t("account.passwordTitle")}</div>
              <div className="st-row-desc">
                {account?.passwordSet ? t("account.passwordSetDesc") : t("account.passwordUnsetDesc")}
              </div>
            </div>
            <span className={`account-pill-status ${account?.passwordSet ? "ok" : ""}`}>
              {account?.passwordSet ? t("account.changePassword") : t("account.setPassword")}
            </span>
          </div>

          {pwOpen && (
            <form className="st-row st-row-col account-pw-form" onSubmit={submitPasswordChange}>
              {account?.passwordSet && (
                <div
                  className="segmented account-pw-tabs sliding"
                  style={{ "--seg-count": 2, "--seg-idx": pwUseSms ? 1 : 0 } as React.CSSProperties}
                >
                  <span className="seg-thumb" aria-hidden="true" />
                  <button
                    type="button"
                    className={!pwUseSms ? "active" : ""}
                    onClick={() => setPwUseSms(false)}
                  >
                    {t("account.byCurrentPassword")}
                  </button>
                  <button
                    type="button"
                    className={pwUseSms ? "active" : ""}
                    onClick={() => setPwUseSms(true)}
                  >
                    {t("account.bySmsVerify")}
                  </button>
                </div>
              )}

              {account?.passwordSet && !pwUseSms && (
                <PasswordInput
                  autoComplete="current-password"
                  placeholder={t("account.currentPasswordPlaceholder")}
                  value={curPw}
                  onChange={setCurPw}
                  disabled={pwBusy}
                />
              )}

              {pwUseSms && (
                <div className="auth-code-row">
                  <input
                    className="sp-input"
                    type="text"
                    inputMode="numeric"
                    maxLength={8}
                    placeholder={t("auth.smsCodePlaceholder")}
                    value={smsCode}
                    onChange={(e) => setSmsCode(e.target.value.replace(/\D/g, ""))}
                    disabled={pwBusy}
                  />
                  <button
                    type="button"
                    className="btn btn-sm"
                    disabled={cooldown > 0}
                    onClick={() => void sendResetCode()}
                  >
                    {cooldown > 0 ? t("auth.resendAfter", { sec: cooldown }) : t("auth.sendCode")}
                  </button>
                </div>
              )}

              <div className="account-pw-grid">
                <PasswordInput
                  autoComplete="new-password"
                  placeholder={t("auth.passwordRuleHint")}
                  value={newPw}
                  onChange={setNewPw}
                  disabled={pwBusy}
                />
                <PasswordInput
                  autoComplete="new-password"
                  placeholder={t("auth.confirmPasswordPlaceholder")}
                  value={confirmPw}
                  onChange={setConfirmPw}
                  disabled={pwBusy}
                />
              </div>
              <div className="row" style={{ gap: 8 }}>
                <button type="submit" className="btn btn-sm btn-primary" disabled={pwBusy}>
                  {pwBusy ? t("server.saving") : t("account.savePassword")}
                </button>
                <button type="button" className="btn btn-sm" onClick={() => setPwOpen(false)} disabled={pwBusy}>
                  {t("confirm.cancel")}
                </button>
              </div>
            </form>
          )}

          {pwNotice && (
            <div className="st-row">
              <div className={`auth-alert ${pwNotice.ok ? "ok" : "err"}`} style={{ width: "100%" }}>
                {pwNotice.ok ? <IconCheck size={14} /> : <IconWarn size={14} />}
                <span>{pwNotice.text}</span>
              </div>
            </div>
          )}
        </div>
      </section>

      {/* 分组 1.5：已登录设备管理（支持跨端查看并踢其他设备下线） */}
      {authApi && account?.loggedIn && (
        <section className="st-section">
          <div className="st-section-head">
            <div className="st-section-title">
              {t("account.sessions.title")}
              {sessions.length > 0 ? ` · ${sessions.length}` : ""}
            </div>
            <div className="row" style={{ gap: 6 }}>
              {sessions.some((s) => !s.isCurrent) && (
                <button
                  type="button"
                  className="chip-btn danger"
                  disabled={!!kickingId}
                  onClick={() => void handleKickOthers()}
                >
                  {t("account.sessions.kickAllOthers")}
                </button>
              )}
              <button
                type="button"
                className="chip-btn"
                disabled={sessionsLoading}
                onClick={() => void loadSessions()}
              >
                <IconRefresh size={12} />
                <span>{t("account.sessions.refresh")}</span>
              </button>
            </div>
          </div>
          <div className="st-card account-sessions-card">
            <div className="st-row">
              <div className="st-row-desc">{t("account.sessions.desc")}</div>
            </div>
            {sessions.length === 0 ? (
              <div className="st-row">
                <span className="muted small">
                  {sessionsLoading ? t("common.connecting") : t("account.sessions.empty")}
                </span>
              </div>
            ) : (
              sessions.map((s) => (
                <div key={s.id} className="st-row account-session-row">
                  <div className="account-session-left">
                    <span className={`account-session-icon ${s.isCurrent ? "current" : ""}`}>
                      <IconMonitor size={15} />
                    </span>
                    <div className="st-row-text">
                      <div className="account-session-name-line">
                        <span className="st-row-title">{s.deviceName}</span>
                        <span className="account-platform-tag">{platformBadge(s.platform)}</span>
                        {s.isCurrent && (
                          <span className="account-badge">
                            <IconCheck size={10} />
                            <span>{t("account.sessions.current")}</span>
                          </span>
                        )}
                      </div>
                      <div className="st-row-desc">
                        {s.ip ? `${s.ip} · ` : ""}
                        {t("account.sessions.lastActive", { time: formatSyncTime(s.lastSeenAt * 1000) })}
                      </div>
                    </div>
                  </div>
                  {!s.isCurrent && (
                    <button
                      type="button"
                      className="btn btn-sm btn-danger-soft"
                      disabled={kickingId === s.id || kickingId === "__all__"}
                      onClick={() => void handleKickSession(s.id)}
                    >
                      {kickingId === s.id ? t("common.connecting") : t("account.sessions.kick")}
                    </button>
                  )}
                </div>
              ))
            )}
            {sessionsNotice && (
              <div className="st-row">
                <div className={`auth-alert ${sessionsNotice.ok ? "ok" : "err"}`} style={{ width: "100%" }}>
                  {sessionsNotice.ok ? <IconCheck size={14} /> : <IconWarn size={14} />}
                  <span>{sessionsNotice.text}</span>
                </div>
              </div>
            )}
          </div>
        </section>
      )}

      {addingAccount && (
        <div className="account-add-overlay" role="dialog" aria-modal="true" aria-label={t("account.addAccount")}>
          <button
            type="button"
            className="btn btn-sm account-add-close"
            aria-label={t("common.close")}
            onClick={() => setAddingAccount(false)}
          >
            ×
          </button>
          <AuthGate
            onAuthenticated={(next) => {
              updateAccountState(next);
              setAddingAccount(false);
            }}
          />
        </div>
      )}

      {/* 分组 2：账号单份云同步（全设备共享复用） */}
      </div>
      <div className="st-col">
      {syncApi && (
        <section className="st-section">
          <div className="st-section-title">{t("account.sync.title")}</div>
          <div className="st-card account-sync-card">
            <div className="account-sync-hero">
              <div className="account-hero-left">
                <div className="account-cloud-icon" aria-hidden="true">
                  <IconCloud size={19} />
                </div>
                <div className="st-row-text">
                  <div className="st-row-title">{t("account.sync.singleFileTitle")}</div>
                  <div className="st-row-desc">{t("account.sync.singleFileDesc")}</div>
                </div>
              </div>
              <button
                type="button"
                className="btn btn-sm btn-primary"
                disabled={syncDisabled}
                onClick={() => void runSyncAction("sync")}
              >
                <IconRefresh size={13} />
                <span>{busySync === "sync" ? t("account.sync.working") : t("account.sync.syncNow")}</span>
              </button>
            </div>

            <div className="st-row">
              <div className="st-row-text">
                <div className="st-row-title">{t("webdav.scopeDevices")}</div>
                <div className="st-row-desc">{t("account.sync.devicesDesc")}</div>
              </div>
              <input
                type="checkbox"
                className="switch"
                checked={cfg.syncDevices}
                disabled={!configReady || savingConfig || busySync !== null}
                onChange={(e) => patchSync({ syncDevices: e.target.checked })}
              />
            </div>

            <div className="st-row">
              <div className="st-row-text">
                <div className="st-row-title">{t("webdav.scopeSettings")}</div>
                <div className="st-row-desc">{t("account.sync.settingsDesc")}</div>
              </div>
              <input
                type="checkbox"
                className="switch"
                checked={cfg.syncSettings}
                disabled={!configReady || savingConfig || busySync !== null}
                onChange={(e) => patchSync({ syncSettings: e.target.checked })}
              />
            </div>

            <div className="st-row st-row-col account-sync-footer">
              <div className="account-sync-foot-bar">
                <span className="account-sync-time" role="status">
                  {sync?.retrying && (cfg.syncDevices || cfg.syncSettings)
                    ? t("account.sync.retrying")
                    : t("account.sync.lastSync", { time: formatSyncTime(sync?.syncedAt || cfg.lastSyncAt) })}
                </span>
                <div className="account-sync-secondary-btns">
                  <button
                    type="button"
                    className="btn btn-sm"
                    disabled={syncDisabled}
                    onClick={() => void runSyncAction("backup")}
                  >
                    {busySync === "backup" ? t("account.sync.working") : t("account.sync.uploadOverwrite")}
                  </button>
                  <button
                    type="button"
                    className="btn btn-sm"
                    disabled={syncDisabled}
                    onClick={() => void runSyncAction("restore")}
                  >
                    {busySync === "restore" ? t("account.sync.working") : t("account.sync.restoreCloud")}
                  </button>
                </div>
              </div>
              {syncNotice && (
                <div className={`auth-alert ${syncNotice.ok ? "ok" : "err"}`}>
                  {syncNotice.ok ? <IconCheck size={14} /> : <IconWarn size={14} />}
                  <span>{syncNotice.text}</span>
                </div>
              )}
              {profiles.length > 0 && (
                <div className="account-sync-devices">
                  <div className="small muted">{t("account.sync.sharedDevices", { count: profiles.length })}</div>
                  <div className="account-device-chips">
                    {profiles.map((p) => (
                      <span key={p.profileId} className={`account-device-chip ${p.isSelf ? "self" : ""}`}>
                        {p.deviceName}
                        {p.isSelf ? ` (${t("webdav.profileSelf")})` : ""} · {p.platform}
                      </span>
                    ))}
                  </div>
                </div>
              )}
            </div>
          </div>
        </section>
      )}

      {captchaReq && (
        <CaptchaModal
          purpose={captchaReq.purpose}
          onClose={() => setCaptchaReq(null)}
          onVerified={(token) => {
            const action = captchaReq;
            setCaptchaReq(null);
            void action.onToken(token);
          }}
        />
      )}
      </div>
    </div>
  );
}
