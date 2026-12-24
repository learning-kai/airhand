// 私有版受邀用户登录门禁：未登录前拦截所有服务，支持 Android 扫码登录、手机号短信验证码登录/注册（可同步设密码）、密码登录与短信重置密码。
import { useCallback, useEffect, useRef, useState } from "react";
import { api, toProblem, type AccountState } from "../lib/api";
import { useT } from "../lib/i18n";
import { QrMatrixSvg } from "./QrModal";
import { useStore } from "../lib/store";
import { CaptchaModal } from "./CaptchaModal";
import { IconCheck, IconEye, IconEyeOff, IconQr, IconRefresh, IconShield, IconWarn } from "./Icons";
import { Logo } from "./Logo";

type AuthMode = "qr" | "sms" | "password" | "reset";

export function formatAuthError(raw: unknown, t: ReturnType<typeof useT>): string {
  const detail =
    typeof raw === "string"
      ? raw
      : typeof raw === "object" && raw !== null && "detail" in raw && typeof (raw as { detail?: unknown }).detail === "string"
        ? (raw as { detail: string }).detail
        : toProblem(raw).kind === "failed"
          ? ((toProblem(raw) as { detail?: string }).detail ?? "")
          : String(raw ?? "");

  const idx = detail.indexOf("AUTH:");
  const tag = idx >= 0 ? detail.slice(idx + 5).trim() : detail.trim();

  if (tag.startsWith("cooldown:")) {
    const sec = Number(tag.slice("cooldown:".length)) || 60;
    return t("auth.err.cooldown", { sec });
  }
  if (tag.startsWith("password_complexity")) {
    return t("auth.err.passwordRule");
  }
  if (tag.startsWith("storage_error:")) {
    return t("auth.err.storage");
  }
  switch (tag) {
    case "not_allowed":
      return t("auth.err.notAllowed");
    case "user_disabled":
      return t("auth.err.userDisabled");
    case "session_revoked":
      return t("auth.err.sessionRevoked");
    case "unauthorized":
      return t("auth.err.unauthorized");
    case "invalid_phone":
      return t("auth.err.invalidPhone");
    case "invalid_credentials":
      return t("auth.err.invalidCredentials");
    case "invalid_current_password":
      return t("auth.err.invalidCurrentPassword");
    case "otp_expired":
      return t("auth.err.otpExpired");
    case "otp_invalid":
      return t("auth.err.otpInvalid");
    case "too_many_attempts":
      return t("auth.err.tooManyAttempts");
    case "password_length":
      return t("auth.err.passwordRule");
    case "sms_unavailable":
      return t("auth.err.smsUnavailable");
    case "qr_expired":
      return t("auth.err.qrExpired");
    case "qr_already_used":
      return t("auth.err.qrExpired");
    case "captcha_required":
      return t("auth.err.captchaRequired");
    case "captcha_failed":
      return t("auth.err.captchaFailed");
    case "captcha_expired":
      return t("auth.err.captchaExpired");
    case "rate_limited":
      return t("auth.err.rateLimited");
    case "storage_error":
      return t("auth.err.storage");
    case "invalid_response":
      return t("auth.err.invalidResponse");
    case "network_error":
      return t("auth.err.network");
    default:
      if (detail.toLowerCase().includes("network") || detail.toLowerCase().includes("timed out")) {
        return t("auth.err.network");
      }
      return t("auth.err.generic");
  }
}

export function validatePasswordLocal(pw: string): boolean {
  if (pw.length < 8 || pw.length > 20) return false;
  return /[A-Z]/.test(pw) && /[a-z]/.test(pw) && /\d/.test(pw) && /[^A-Za-z0-9]/.test(pw);
}

/** 带显示/隐藏小眼睛切换按钮的密码输入框 */
export function PasswordInput({
  value,
  onChange,
  placeholder,
  autoComplete,
  disabled,
}: {
  value: string;
  onChange: (value: string) => void;
  placeholder?: string;
  autoComplete?: string;
  disabled?: boolean;
}) {
  const [visible, setVisible] = useState(false);
  return (
    <div className="pw-input-wrap">
      <input
        className="sp-input"
        type={visible ? "text" : "password"}
        autoComplete={autoComplete}
        placeholder={placeholder}
        value={value}
        onChange={(e) => onChange(e.target.value)}
        disabled={disabled}
      />
      <button
        type="button"
        className="pw-eye-btn"
        tabIndex={-1}
        aria-label={visible ? "隐藏密码" : "显示密码"}
        aria-pressed={visible}
        disabled={disabled}
        onClick={() => setVisible((v) => !v)}
      >
        {visible ? <IconEyeOff size={15} /> : <IconEye size={15} />}
      </button>
    </div>
  );
}

function maskAccountPhone(phone: string): string {
  const value = phone.trim();
  if (/^\+?\d{8,}$/.test(value)) return `${value.slice(0, 3)}••••${value.slice(-3)}`;
  return value || "—";
}

export function AuthGate({ onAuthenticated }: { onAuthenticated: (st: AccountState) => void }) {
  const t = useT();
  const account = useStore((s) => s.account);
  const app = useStore((s) => s.app);
  const [mode, setMode] = useState<AuthMode>("qr");

  // 表单字段
  const [phone, setPhone] = useState("");
  const [smsCode, setSmsCode] = useState("");
  const [password, setPassword] = useState("");
  const [confirmPassword, setConfirmPassword] = useState("");
  const [alsoSetPassword, setAlsoSetPassword] = useState(false);

  const [cooldown, setCooldown] = useState(0);
  const [sendingSms, setSendingSms] = useState(false);
  const [submitting, setSubmitting] = useState(false);
  const [switchingUserId, setSwitchingUserId] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(() =>
    account?.notice ? formatAuthError(account.notice, t) : null,
  );
  const [infoMsg, setInfoMsg] = useState<string | null>(null);
  const [captchaReq, setCaptchaReq] = useState<{
    purpose: "sms" | "login" | "reset";
    onToken: (token: string) => Promise<void>;
  } | null>(null);

  // 扫码登录状态
  const [qrPayload, setQrPayload] = useState("");
  const [qrStatus, setQrStatus] = useState<"loading" | "pending" | "scanned" | "rejected" | "expired" | "error">("loading");
  const [qrMaskedPhone, setQrMaskedPhone] = useState<string | null>(null);
  const [qrRemaining, setQrRemaining] = useState(0);
  const qrSessionRef = useRef<{ qrId: string; deadline: number; polling: boolean } | null>(null);
  const qrGeneration = useRef(0);
  const authenticated = useRef(onAuthenticated);
  useEffect(() => { authenticated.current = onAuthenticated; }, [onAuthenticated]);

  useEffect(() => {
    if (account?.notice) {
      setError(formatAuthError(account.notice, t));
    }
  }, [account?.notice, t]);

  useEffect(() => {
    if (cooldown <= 0) return;
    const id = window.setInterval(() => {
      setCooldown((c) => (c <= 1 ? 0 : c - 1));
    }, 1000);
    return () => window.clearInterval(id);
  }, [cooldown]);

  const cancelQr = useCallback(() => {
    qrGeneration.current++;
    const session = qrSessionRef.current;
    qrSessionRef.current = null;
    if (session) void api.account?.qrCancel(session.qrId).catch(() => {});
  }, []);

  const startQr = useCallback(async () => {
    const authApi = api.account;
    if (!authApi) return;
    cancelQr();
    const generation = qrGeneration.current;
    setQrStatus("loading");
    setQrPayload("");
    setQrMaskedPhone(null);
    setError(null);
    try {
      const res = await authApi.qrCreate(app?.hostname || null);
      if (generation !== qrGeneration.current) {
        void authApi.qrCancel(res.qrId).catch(() => {});
        return;
      }
      qrSessionRef.current = { qrId: res.qrId, deadline: Date.now() + res.expiresIn * 1000, polling: false };
      setQrPayload(res.qrPayload);
      setQrRemaining(res.expiresIn);
      setQrStatus("pending");
    } catch (e) {
      if (generation !== qrGeneration.current) return;
      setQrStatus("error");
      setError(formatAuthError(e, t));
    }
  }, [app?.hostname, t, cancelQr]);

  useEffect(() => {
    if (mode !== "qr") return;
    void startQr();
    return cancelQr;
  }, [mode, startQr, cancelQr]);

  const qrActive = qrStatus === "pending" || qrStatus === "scanned";
  useEffect(() => {
    if (mode !== "qr" || !qrActive) return;
    const authApi = api.account;
    if (!authApi) return;
    const countdown = window.setInterval(() => {
      const session = qrSessionRef.current;
      if (!session) return;
      const remaining = Math.max(0, Math.ceil((session.deadline - Date.now()) / 1000));
      setQrRemaining(remaining);
      if (!remaining) {
        cancelQr();
        setQrStatus("expired");
      }
    }, 500);
    const timer = window.setInterval(async () => {
      const sess = qrSessionRef.current;
      if (!sess || sess.polling || Date.now() >= sess.deadline) return;
      sess.polling = true;
      try {
        const res = await authApi.qrPoll(sess.qrId);
        if (qrSessionRef.current !== sess) return;
        if (res.status === "approved" && res.account?.loggedIn) {
          qrSessionRef.current = null;
          authenticated.current(res.account);
        } else if (res.status === "rejected" || res.status === "expired") {
          cancelQr();
          setQrStatus(res.status);
        } else {
          if (typeof res.expiresIn === "number") sess.deadline = Math.min(sess.deadline, Date.now() + res.expiresIn * 1000);
          if (res.status === "scanned") {
            setQrStatus("scanned");
            setQrMaskedPhone(res.phoneMasked ?? null);
          }
        }
      } catch (e) {
        if (qrSessionRef.current !== sess) return;
        const msg = formatAuthError(e, t);
        if (msg !== t("auth.err.network")) {
          cancelQr();
          setQrStatus(msg === t("auth.err.qrExpired") ? "expired" : "error");
          setError(msg);
        }
      } finally {
        sess.polling = false;
      }
    }, 1500);
    return () => {
      window.clearInterval(timer);
      window.clearInterval(countdown);
    };
  }, [mode, qrActive, cancelQr, t]);

  const sendCode = () => {
    const authApi = api.account;
    if (!authApi || sendingSms || cooldown > 0) return;
    const trimmed = phone.trim();
    if (!trimmed) {
      setError(t("auth.err.invalidPhone"));
      return;
    }
    setError(null);
    setInfoMsg(null);
    setCaptchaReq({
      purpose: "sms",
      onToken: async (captchaToken) => {
        setSendingSms(true);
        try {
          await authApi.sendSms(trimmed, captchaToken);
          setCooldown(60);
          setInfoMsg(t("auth.smsSent"));
        } catch (e) {
          const raw = toProblem(e);
          const detail = raw.kind === "failed" ? raw.detail : "";
          const m = detail.match(/AUTH:cooldown:(\d+)/);
          if (m) setCooldown(Number(m[1]) || 60);
          setError(formatAuthError(e, t));
        } finally {
          setSendingSms(false);
        }
      },
    });
  };

  const submitSms = (e: React.FormEvent) => {
    e.preventDefault();
    const authApi = api.account;
    if (!authApi || submitting) return;
    setError(null);
    setInfoMsg(null);
    if (!phone.trim()) return setError(t("auth.err.invalidPhone"));
    if (!/^\d{4,8}$/.test(smsCode.trim())) return setError(t("auth.err.otpInvalid"));
    if (alsoSetPassword) {
      if (!validatePasswordLocal(password)) return setError(t("auth.err.passwordRule"));
      if (password !== confirmPassword) return setError(t("auth.err.passwordMismatch"));
    }
    const p = phone.trim();
    const c = smsCode.trim();
    const pw = alsoSetPassword ? password : null;
    setCaptchaReq({
      purpose: "login",
      onToken: async (captchaToken) => {
        setSubmitting(true);
        try {
          const st = await authApi.verifySms(p, c, pw, captchaToken);
          onAuthenticated(st);
        } catch (err) {
          setError(formatAuthError(err, t));
        } finally {
          setSubmitting(false);
        }
      },
    });
  };

  const submitPassword = (e: React.FormEvent) => {
    e.preventDefault();
    const authApi = api.account;
    if (!authApi || submitting) return;
    setError(null);
    setInfoMsg(null);
    if (!phone.trim()) return setError(t("auth.err.invalidPhone"));
    if (!password) return setError(t("auth.err.invalidCredentials"));
    const p = phone.trim();
    const pw = password;
    setCaptchaReq({
      purpose: "login",
      onToken: async (captchaToken) => {
        setSubmitting(true);
        try {
          const st = await authApi.loginPassword(p, pw, captchaToken);
          onAuthenticated(st);
        } catch (err) {
          setError(formatAuthError(err, t));
        } finally {
          setSubmitting(false);
        }
      },
    });
  };

  const submitReset = (e: React.FormEvent) => {
    e.preventDefault();
    const authApi = api.account;
    if (!authApi || submitting) return;
    setError(null);
    setInfoMsg(null);
    if (!phone.trim()) return setError(t("auth.err.invalidPhone"));
    if (!/^\d{4,8}$/.test(smsCode.trim())) return setError(t("auth.err.otpInvalid"));
    if (!validatePasswordLocal(password)) return setError(t("auth.err.passwordRule"));
    if (password !== confirmPassword) return setError(t("auth.err.passwordMismatch"));
    const p = phone.trim();
    const c = smsCode.trim();
    const pw = password;
    setCaptchaReq({
      purpose: "reset",
      onToken: async (captchaToken) => {
        setSubmitting(true);
        try {
          const st = await authApi.resetPassword(p, c, pw, captchaToken);
          onAuthenticated(st);
        } catch (err) {
          setError(formatAuthError(err, t));
        } finally {
          setSubmitting(false);
        }
      },
    });
  };

  const switchMode = (next: AuthMode) => {
    if (submitting || mode === next) return;
    if (mode === "qr") cancelQr();
    setPassword("");
    setConfirmPassword("");
    setSmsCode("");
    setAlsoSetPassword(false);
    setMode(next);
    setError(null);
    setInfoMsg(null);
  };

  const switchSavedAccount = async (userId: string) => {
    const authApi = api.account;
    if (!authApi || switchingUserId) return;
    setSwitchingUserId(userId);
    setError(null);
    try {
      const next = await authApi.switchSavedAccount(userId);
      authenticated.current(next);
    } catch (err) {
      setError(formatAuthError(err, t));
    } finally {
      setSwitchingUserId(null);
    }
  };

  return (
    <>
      <div
        className="auth-gate"
        data-tauri-drag-region
        onMouseDown={(e) => {
          if (e.button !== 0 || !api.frame) return;
          const target = e.target as HTMLElement | null;
          if (
            target?.closest(
              '.auth-card, .modal-backdrop, .modal, [role="dialog"], [data-tauri-drag-region="false"], button, input, textarea, select, a, label',
            )
          ) {
            return;
          }
          if (e.detail === 2) void api.frame.toggleMaximize();
          else void api.frame.startDragging?.();
        }}
      >
      <div className="auth-card">
        <div className="auth-head">
          <div className="auth-logo">
            <Logo size={36} />
          </div>
          <h1>{t("auth.title")}</h1>
          <p className="muted small">{t("auth.subtitle")}</p>
          <div className="auth-invite-pill">
            <IconShield size={13} />
            <span>{t("auth.inviteOnlyBadge")}</span>
          </div>
        {account?.savedAccounts?.some((saved) => !saved.active) && (
          <div className="auth-saved-accounts">
            <div className="auth-saved-accounts-title">{t("auth.savedAccountsTitle")}</div>
            {account.savedAccounts.filter((saved) => !saved.active).map((saved) => (
              <div className="auth-saved-account-row" key={saved.userId}>
                <span className="account-phone">{maskAccountPhone(saved.phone)}</span>
                <button
                  type="button"
                  className="btn btn-sm"
                  disabled={switchingUserId !== null || submitting}
                  onClick={() => void switchSavedAccount(saved.userId)}
                >
                  {switchingUserId === saved.userId ? t("common.connecting") : t("auth.switchSavedAccount")}
                </button>
              </div>
            ))}
          </div>
        )}
        </div>

        <div
          className="segmented auth-tabs sliding"
          role="tablist"
          style={
            {
              "--seg-count": 3,
              "--seg-idx": mode === "qr" ? 0 : mode === "sms" ? 1 : 2,
            } as React.CSSProperties
          }
        >
          <span className="seg-thumb" aria-hidden="true" />
          <button
            type="button"
            role="tab"
            aria-selected={mode === "qr"}
            className={mode === "qr" ? "active" : ""}
            onClick={() => switchMode("qr")}
          >
            {t("auth.tabQr")}
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={mode === "sms"}
            className={mode === "sms" ? "active" : ""}
            onClick={() => switchMode("sms")}
          >
            {t("auth.tabSms")}
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={mode === "password" || mode === "reset"}
            className={mode === "password" || mode === "reset" ? "active" : ""}
            onClick={() => switchMode("password")}
          >
            {t("auth.tabPassword")}
          </button>
        </div>

        {error && (
          <div className="auth-alert err" role="alert">
            <IconWarn size={15} />
            <span>{error}</span>
          </div>
        )}
        {infoMsg && (
          <div className="auth-alert ok">
            <IconCheck size={15} />
            <span>{infoMsg}</span>
          </div>
        )}

        {mode === "qr" && (
          <div className="auth-qr-panel">
            <div className={`auth-qr-box ${qrStatus === "expired" || qrStatus === "rejected" || qrStatus === "error" ? "stale" : ""}`}>
              {qrStatus === "loading" ? (
                <div className="auth-qr-placeholder">
                  <span className="spinner" />
                  <span className="muted small">{t("auth.qrLoading")}</span>
                </div>
              ) : qrPayload ? (
                <QrMatrixSvg className="auth-qr-svg" text={qrPayload} size={192} />
              ) : (
                <div className="auth-qr-placeholder">
                  <IconQr size={32} className="muted" />
                </div>
              )}

              {(qrStatus === "expired" || qrStatus === "rejected" || qrStatus === "error") && (
                <div className="auth-qr-overlay">
                  <span>
                    {qrStatus === "rejected"
                      ? t("auth.qrRejected")
                      : qrStatus === "expired"
                        ? t("auth.qrExpired")
                        : t("auth.qrError")}
                  </span>
                  <button type="button" className="btn btn-sm btn-primary" onClick={() => void startQr()}>
                    <IconRefresh size={13} />
                    <span>{t("auth.qrRefresh")}</span>
                  </button>
                </div>
              )}
            </div>

            {qrStatus === "scanned" ? (
              <div className="auth-qr-status ok" role="status">
                <IconCheck size={15} />
                <span>
                  {qrMaskedPhone
                    ? t("auth.qrScannedWithPhone", { phone: qrMaskedPhone })
                    : t("auth.qrScanned")}
                </span>
              </div>
            ) : (
              <p className="muted small center">
                {t("auth.qrHint")}
                {qrStatus === "pending" && qrRemaining > 0 ? ` (${qrRemaining}s)` : ""}
              </p>
            )}

            <button
              type="button"
              className="btn btn-sm"
              hidden={!qrActive}
              disabled={!qrActive}
              onClick={() => void startQr()}
            >
              <IconRefresh size={13} />
              <span>{t("auth.qrRefresh")}</span>
            </button>
          </div>
        )}

        {mode === "sms" && (
          <form className="auth-form" onSubmit={submitSms}>
            <label className="auth-field">
              <span>{t("auth.phone")}</span>
              <input
                className="sp-input"
                type="tel"
                inputMode="tel"
                autoComplete="tel"
                placeholder={t("auth.phonePlaceholder")}
                value={phone}
                onChange={(e) => setPhone(e.target.value)}
                disabled={submitting}
              />
            </label>
            <label className="auth-field">
              <span>{t("auth.smsCode")}</span>
              <div className="auth-code-row">
                <input
                  className="sp-input"
                  type="text"
                  inputMode="numeric"
                  maxLength={8}
                  placeholder={t("auth.smsCodePlaceholder")}
                  value={smsCode}
                  onChange={(e) => setSmsCode(e.target.value.replace(/\D/g, ""))}
                  disabled={submitting}
                />
                <button
                  type="button"
                  className="btn btn-sm"
                  disabled={sendingSms || cooldown > 0 || !phone.trim()}
                  onClick={() => void sendCode()}
                >
                  {cooldown > 0 ? t("auth.resendAfter", { sec: cooldown }) : sendingSms ? t("auth.sending") : t("auth.sendCode")}
                </button>
              </div>
            </label>

            <label className="auth-check">
              <input
                type="checkbox"
                checked={alsoSetPassword}
                onChange={(e) => setAlsoSetPassword(e.target.checked)}
                disabled={submitting}
              />
              <span>{t("auth.alsoSetPassword")}</span>
            </label>

            {alsoSetPassword && (
              <>
                <label className="auth-field">
                  <span>{t("auth.newPassword")}</span>
                  <PasswordInput
                    autoComplete="new-password"
                    placeholder={t("auth.passwordRuleHint")}
                    value={password}
                    onChange={setPassword}
                    disabled={submitting}
                  />
                </label>
                <label className="auth-field">
                  <span>{t("auth.confirmPassword")}</span>
                  <PasswordInput
                    autoComplete="new-password"
                    placeholder={t("auth.confirmPasswordPlaceholder")}
                    value={confirmPassword}
                    onChange={setConfirmPassword}
                    disabled={submitting}
                  />
                </label>
              </>
            )}

            <button type="submit" className="btn btn-primary auth-submit" disabled={submitting}>
              {submitting ? t("auth.loggingIn") : t("auth.smsSubmit")}
            </button>
            <p className="muted small center">{t("auth.autoRegisterHint")}</p>
          </form>
        )}

        {mode === "password" && (
          <form className="auth-form" onSubmit={submitPassword}>
            <label className="auth-field">
              <span>{t("auth.phone")}</span>
              <input
                className="sp-input"
                type="tel"
                inputMode="tel"
                autoComplete="tel"
                placeholder={t("auth.phonePlaceholder")}
                value={phone}
                onChange={(e) => setPhone(e.target.value)}
                disabled={submitting}
              />
            </label>
            <label className="auth-field">
              <span>{t("auth.password")}</span>
              <PasswordInput
                autoComplete="current-password"
                placeholder={t("auth.passwordPlaceholder")}
                value={password}
                onChange={setPassword}
                disabled={submitting}
              />
            </label>
            <button type="submit" className="btn btn-primary auth-submit" disabled={submitting}>
              {submitting ? t("auth.loggingIn") : t("auth.loginBtn")}
            </button>
            <div className="auth-foot-links">
              <button type="button" className="text-btn" onClick={() => switchMode("reset")}>
                {t("auth.forgotPassword")}
              </button>
              <button type="button" className="text-btn" onClick={() => switchMode("sms")}>
                {t("auth.goRegisterSms")}
              </button>
            </div>
          </form>
        )}

        {mode === "reset" && (
          <form className="auth-form" onSubmit={submitReset}>
            <div className="auth-subhead">
              <strong>{t("auth.resetTitle")}</strong>
              <button type="button" className="text-btn" onClick={() => switchMode("password")}>
                {t("auth.backToPassword")}
              </button>
            </div>
            <label className="auth-field">
              <span>{t("auth.phone")}</span>
              <input
                className="sp-input"
                type="tel"
                inputMode="tel"
                placeholder={t("auth.phonePlaceholder")}
                value={phone}
                onChange={(e) => setPhone(e.target.value)}
                disabled={submitting}
              />
            </label>
            <label className="auth-field">
              <span>{t("auth.smsCode")}</span>
              <div className="auth-code-row">
                <input
                  className="sp-input"
                  type="text"
                  inputMode="numeric"
                  maxLength={8}
                  placeholder={t("auth.smsCodePlaceholder")}
                  value={smsCode}
                  onChange={(e) => setSmsCode(e.target.value.replace(/\D/g, ""))}
                  disabled={submitting}
                />
                <button
                  type="button"
                  className="btn btn-sm"
                  disabled={sendingSms || cooldown > 0 || !phone.trim()}
                  onClick={() => void sendCode()}
                >
                  {cooldown > 0 ? t("auth.resendAfter", { sec: cooldown }) : sendingSms ? t("auth.sending") : t("auth.sendCode")}
                </button>
              </div>
            </label>
            <label className="auth-field">
              <span>{t("auth.newPassword")}</span>
              <PasswordInput
                autoComplete="new-password"
                placeholder={t("auth.passwordRuleHint")}
                value={password}
                onChange={setPassword}
                disabled={submitting}
              />
            </label>
            <label className="auth-field">
              <span>{t("auth.confirmPassword")}</span>
              <PasswordInput
                autoComplete="new-password"
                placeholder={t("auth.confirmPasswordPlaceholder")}
                value={confirmPassword}
                onChange={setConfirmPassword}
                disabled={submitting}
              />
            </label>
            <button type="submit" className="btn btn-primary auth-submit" disabled={submitting}>
              {submitting ? t("auth.loggingIn") : t("auth.resetSubmit")}
            </button>
          </form>
        )}
      </div>

      </div>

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
    </>
  );
}
