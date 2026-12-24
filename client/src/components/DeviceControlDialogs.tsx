import { useEffect, useId, useRef, useState, type ReactNode } from "react";
import type { PowerAction, UnlockOptions } from "../lib/api";
import { useT } from "../lib/i18n";
import { IOS } from "../lib/ios";
import { IconClose, IconKey, IconLock, IconMoon, IconPower, IconRefresh } from "./Icons";

const POWER_ICONS = { lock: IconLock, sleep: IconMoon, restart: IconRefresh, shutdown: IconPower };
const POWER_ACTIONS: PowerAction[] = ["lock", "sleep", "restart", "shutdown"];

function DeviceDialog({ title, device, icon, danger, close, children }: {
  title: string; device: string; icon: ReactNode; danger?: boolean; close: () => void; children: ReactNode;
}) {
  const id = useId();
  const t = useT();
  return (
    <div className="modal-backdrop" onPointerDown={e => { if (e.target === e.currentTarget) close(); }}>
      <section className={`modal device-control-dialog${danger ? " destructive" : ""}`} role="dialog"
        aria-modal="true" aria-labelledby={id} onKeyDown={e => { if (e.key === "Escape") { e.stopPropagation(); close(); } }}>
        <header className="device-control-heading">
          <span className="device-control-icon">{icon}</span>
          <div><h3 id={id}>{title}</h3><p title={device}>{device}</p></div>
          <button className="icon-btn" type="button" title={t("confirm.cancel")} aria-label={t("confirm.cancel")} onClick={close}>
            <IconClose size={17} />
          </button>
        </header>
        {children}
      </section>
    </div>
  );
}

export function DeviceUnlockDialog({ device, windows, load, save, unlockNow, unlockBusy, close }: {
  device: string; windows: boolean; load: () => Promise<UnlockOptions | null>;
  save: (password: string | null, options: UnlockOptions | null) => Promise<void>;
  unlockNow?: () => Promise<boolean>; unlockBusy?: boolean; close: () => void;
}) {
  const t = useT();
  const [configured, setConfigured] = useState<boolean | null>(null);
  const [options, setOptions] = useState<UnlockOptions>({ method: windows ? "auto" : "password", autoUnlock: !IOS, submit: true });
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState(false);
  const field = useRef<HTMLInputElement>(null);
  const initialLoad = useRef(load);
  const savedOptions = useRef<UnlockOptions | null>(null);
  useEffect(() => {
    let active = true;
    void initialLoad.current().then(value => {
      if (!active) return;
      setConfigured(value !== null);
      if (value) {
        const initial: UnlockOptions = windows ? value : { ...value, method: "password" };
        savedOptions.current = initial;
        setOptions(initial);
      }
    }, () => { if (active) setError(true); });
    return () => { active = false; };
  }, [windows]);
  async function commit(password: string | null, next: UnlockOptions | null, send = false) {
    if (busy || configured === null || (send && (!unlockNow || unlockBusy))) return;
    setBusy(true);
    setError(false);
    try {
      if (password || next === null || next !== savedOptions.current) {
        await save(password, next);
        if (!field.current) return;
        field.current.value = "";
        savedOptions.current = next;
        setConfigured(next !== null);
      }
      if (send && unlockNow && !(await unlockNow())) {
        setError(true);
        return;
      }
      if (field.current) close();
    } catch {
      setError(true);
    } finally {
      setBusy(false);
    }
  }
  return (
    <DeviceDialog title={t(unlockNow ? "unlock.computer" : "unlock.title")} device={device} icon={<IconKey size={21} />} close={close}>
      <form onSubmit={e => { e.preventDefault(); if (configured || field.current?.value) void commit(field.current?.value || null, options); }}>
        <p className="device-control-help">{t(windows ? "unlock.windowsHelp" : "unlock.help")}</p>
        {configured !== null && <div className="device-control-status" data-enabled={configured && options.autoUnlock}>
          <span />{t(configured && options.autoUnlock ? "unlock.enabled" : "unlock.disabled")}
        </div>}
        <label className="sp-input-group device-control-password">
          <span>{t(windows && options.method !== "password" ? "unlock.pinOrPassword" : "unlock.password")}</span>
          <input ref={field} className="sp-input" type="password" readOnly={busy} autoFocus={!IOS} required={!configured} maxLength={512} autoComplete="new-password" />
        </label>
        {windows && <label className="sp-input-group device-control-password">
          <span>{t("unlock.method")}</span>
          <select className="sp-input" disabled={busy || configured === null} value={options.method} onChange={e => setOptions({ ...options, method: e.target.value as UnlockOptions["method"] })}>
            {(["auto", "pin", "password"] as const).map(method => <option value={method} key={method}>{t(`unlock.method.${method}`)}</option>)}
          </select>
        </label>}
        <label className="device-unlock-toggle">{t("unlock.auto")}<input className="switch" type="checkbox" disabled={busy || configured === null} checked={options.autoUnlock} onChange={e => setOptions({ ...options, autoUnlock: e.target.checked })} /></label>
        <label className="device-unlock-toggle">{t("unlock.submit")}<input className="switch" type="checkbox" disabled={busy || configured === null} checked={options.submit} onChange={e => setOptions({ ...options, submit: e.target.checked })} /></label>
        {error && <p className="device-control-error" role="alert">{t("unlock.unavailable")}</p>}
        <div className="modal-actions">
          {configured && <button type="button" className="ghost-btn" disabled={busy} onClick={() => void commit(null, null)}>{t("unlock.forget")}</button>}
          <button type="submit" className={unlockNow && IOS ? "btn" : "btn btn-primary"} disabled={busy || configured === null}>{t("unlock.save")}</button>
          {unlockNow && (IOS || configured) && <button type="button" className={IOS ? "btn btn-primary" : "btn"}
            disabled={busy || unlockBusy || configured === null} onClick={() => {
              if (!field.current?.reportValidity()) return;
              void commit(field.current.value || null, options, true);
            }}>{t(unlockBusy ? "unlock.sending" : configured ? "unlock.now" : "unlock.saveAndSend")}</button>}
        </div>
      </form>
    </DeviceDialog>
  );
}

export function DevicePowerDialog({ device, action, choose, send, close }: {
  device: string; action: PowerAction | null; choose: (action: PowerAction) => void; send: (action: PowerAction) => void; close: () => void;
}) {
  const t = useT();
  const ActionIcon = action ? POWER_ICONS[action] : IconPower;
  const label = action && t(`power.${action}`);
  return (
    <DeviceDialog title={label ? t("power.confirmTitle", { action: label }) : t("power.menu")} device={device}
      icon={<ActionIcon size={21} />} danger={action === "shutdown" || action === "restart"} close={close}>
      {action && label ? (
        <>
          <p className="device-control-help">{t("power.confirmBody", { name: device, action: label })}</p>
          <div className="modal-actions">
            <button type="button" className="ghost-btn" autoFocus onClick={close}>{t("confirm.cancel")}</button>
            <button type="button" className={action === "sleep" ? "btn btn-primary" : "danger-btn"} onClick={() => send(action)}>
              {t("power.confirmOk", { action: label })}
            </button>
          </div>
        </>
      ) : (
        <div className="device-power-grid">
          {POWER_ACTIONS.map((item, index) => {
            const Icon = POWER_ICONS[item];
            return <button key={item} type="button" autoFocus={index === 0} className="device-power-action" data-danger={item === "shutdown"}
              onClick={() => choose(item)}><Icon size={20} /><span>{t(`power.${item}`)}</span></button>;
          })}
        </div>
      )}
    </DeviceDialog>
  );
}
