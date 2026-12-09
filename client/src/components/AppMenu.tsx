// 标签栏右侧入口与居中「设置中心」模态窗：
// * HostConnectedIndicator：本机被远控时的高亮胶囊，点击直达文件快传悬浮窗；
// * QuickDropButton：桌面端一键打开文件快传悬浮窗（不再藏在二级菜单里）；
// * ServerIndicator + ServerPanel：中转服务器状态与快速切换；
// * SettingsButton + SettingsModal：左侧分类导航 + 右侧卡片式面板，彻底替代拥挤的 340px 下拉菜单。
import { useCallback, useEffect, useId, useState, type FormEvent, type ReactNode } from "react";
import {
  api,
  toProblem,
  type BackupEntry,
  type RemoteProfileSummary,
  type ScanDropSettings,
  type SyncSelection,
  type UpdateChannel,
  type UpdateStatus,
  type WebDavConfig,
} from "../lib/api";
import {
  applyWebDavSyncResult,
  clearLastQuality,
  focusActive,
  hasRememberedSessionPrefs,
  loadDefaultDropDir,
  openHostQrModal,
  refreshWebDavPeriodicSync,
  requestToHost,
  resetRememberedSessionPrefs,
  saveDefaultDropDir,
} from "../lib/actions";
import { getLang, setLang, t, useLang, useT, type Lang } from "../lib/i18n";
import { DEFAULT_PRESET, presetName, type PresetId } from "../lib/presets";
import { formatHostShareText } from "../lib/quickParse";
import { problemText, updateProblemText } from "../lib/messages";
import { OS } from "../lib/platform";
import { formatScanDropServerInvite, formatWebDavInvite, parseAnyInvite } from "../lib/qrInvite";
import { exportFrontendPrefs, serverStatus, store, useStore, type SettingsTab } from "../lib/store";
import { THEME_MODES, type ThemeMode } from "../lib/theme";
import { AccountSettingsTab } from "./AccountSettingsTab";
import {
  IconCheck,
  IconChevron,
  IconClose,
  IconCloud,
  IconCloudDownload,
  IconCloudUpload,
  IconCopy,
  IconDrop,
  IconExternal,
  IconEye,
  IconFileText,
  IconKeyboard,
  IconMonitor,
  IconQr,
  IconRefresh,
  IconServer,
  IconSettings,
  IconSparkle,
  IconSwap,
  IconWarn,
} from "./Icons";
import { Logo } from "./Logo";
import { Popover } from "./Popover";
import { QrMatrixSvg } from "./QrModal";

// ───────────────────────── 通用辅助 ─────────────────────────

export function formatCode6(raw: number | string): string {
  const s = String(raw).replace(/\D/g, "").padStart(6, "0");
  return s.length === 6 ? `${s.slice(0, 3)} ${s.slice(3)}` : String(raw);
}

/** 二次确认按钮：危险操作点第一次进入确认态，4 秒内再点执行，防止误触 */
function ConfirmActionButton({
  label,
  confirmLabel,
  danger = false,
  disabled = false,
  onConfirm,
}: {
  label: string;
  confirmLabel?: string;
  danger?: boolean;
  disabled?: boolean;
  onConfirm: () => void;
}) {
  const t = useT();
  const [armed, setArmed] = useState(false);

  useEffect(() => {
    if (!armed) return;
    const timer = window.setTimeout(() => setArmed(false), 4000);
    return () => clearTimeout(timer);
  }, [armed]);

  return (
    <button
      type="button"
      className={`btn btn-sm ${armed ? "btn-danger" : danger ? "btn-danger-soft" : ""}`}
      disabled={disabled}
      onClick={() => {
        if (armed) {
          setArmed(false);
          onConfirm();
        } else {
          setArmed(true);
        }
      }}
    >
      {armed ? (confirmLabel ?? t("settings.confirmClickAgain")) : label}
    </button>
  );
}

/** 复制按钮（复制成功显示 1.5s 绿色对勾） */
export function CopyButton({ text, compact = false }: { text: string; compact?: boolean }) {
  const t = useT();
  const [done, setDone] = useState(false);
  useEffect(() => {
    if (!done) return;
    const timer = window.setTimeout(() => setDone(false), 1500);
    return () => clearTimeout(timer);
  }, [done]);
  return (
    <button
      type="button"
      className={`chip-btn ${done ? "done" : ""}`}
      onClick={(e) => {
        e.stopPropagation();
        void navigator.clipboard?.writeText(text).then(
          () => setDone(true),
          () => {},
        );
      }}
    >
      {done ? <IconCheck size={13} /> : <IconCopy size={13} />}
      {!compact && <span>{t(done ? "menu.copied" : "menu.copy")}</span>}
    </button>
  );
}

/** 长路径只在分隔符后面换行，不把文件名从中间断开 */
function breakablePath(path: string): ReactNode[] {
  return path.split(/(?<=[\\/])/).map((part, i) => (
    <span key={i}>
      {part}
      <wbr />
    </span>
  ));
}

function Keys({ keys, children }: { keys: string[]; children: ReactNode }) {
  return (
    <>
      <span className="keys">
        {keys.map((k) => (
          <kbd key={k}>{k}</kbd>
        ))}
      </span>
      <span>{children}</span>
    </>
  );
}

/** 每个选项都用它自己的语言书写，看不懂当前语言的人也能找到 */
const LANGS: { id: Lang; label: string }[] = [
  { id: "zh", label: "中文" },
  { id: "en", label: "EN" },
];

export function LangSwitch() {
  const lang = useLang();
  const choose = (l: Lang) => {
    setLang(l);
    void api.setLanguage(l);
  };
  return (
    <div className="segmented lang-switch" role="group" aria-label="Language / 语言" title="Language / 语言">
      {LANGS.map((l) => (
        <button key={l.id} className={lang === l.id ? "active" : ""} aria-pressed={lang === l.id} onClick={() => choose(l.id)}>
          {l.label}
        </button>
      ))}
    </div>
  );
}

export function ThemeSwitch() {
  const t = useT();
  const mode = useStore((s) => s.themeMode);
  return (
    <div className="segmented lang-switch" role="group" aria-label={t("menu.theme")}>
      {THEME_MODES.map((m: ThemeMode) => (
        <button
          key={m}
          type="button"
          className={mode === m ? "active" : ""}
          aria-pressed={mode === m}
          onClick={() => store.setThemeMode(m)}
        >
          {t(`theme.${m}` as const)}
        </button>
      ))}
    </div>
  );
}

// ───────────────────────── 标题栏右侧按钮 ─────────────────────────

/** 顶栏已连接远控设备提示：本机被平板/手机远控连接时直接绿点显示，点击直达文件快传悬浮窗 */
export function HostConnectedIndicator() {
  const t = useT();
  const tray = useStore((s) => s.tray);
  if (api.kind === "web" || !tray || !tray.showsHost || tray.controllerCount <= 0) return null;
  const first = tray.controllerNames?.[0]?.trim();
  const name =
    first && tray.controllerCount > 1
      ? `${first} +${tray.controllerCount - 1}`
      : first || `${tray.controllerCount}`;
  return (
    <button
      type="button"
      className="server-ind connected"
      title={t("tray.remoteConnectedTip")}
      onClick={() => void api.scandrop?.openWindow().catch(() => {})}
    >
      <span className="dot" />
      <span>{t("tray.remoteConnectedPill", { name })}</span>
    </button>
  );
}

/** 顶栏一键文件快传入口（仅桌面端） */
export function QuickDropButton() {
  const t = useT();
  const tray = useStore((s) => s.tray);
  if (api.kind === "web" || !api.scandrop) return null;
  const hk = tray?.scandropFloatEnabled && tray?.scandropHotkey ? tray.scandropHotkey : "";
  const title = hk ? t("titlebar.dropTip", { hotkey: hk }) : t("titlebar.dropTipSimple");
  return (
    <button
      type="button"
      className="title-pill"
      title={title}
      onClick={() => void api.scandrop?.openWindow().catch(() => {})}
    >
      <IconDrop size={14} />
      <span>{t("titlebar.drop")}</span>
    </button>
  );
}

/** 设置入口齿轮：在活跃会话标签栏中点击直接跳到左侧导航的「设置中心」页 */
export function SettingsButton() {
  const t = useT();
  const navPage = useStore((s) => s.navPage);
  const view = useStore((s) => s.view);
  const active = view === "new" && navPage === "settings";
  const update = useStore((s) => (s.update?.enabled && s.update.state === "available" ? s.update.release.version : null));
  const title = update ? `${t("menu.title")} · ${t("update.badge", { version: update })}` : t("menu.title");
  return (
    <button
      type="button"
      className={`title-btn ${active ? "on" : ""}`}
      title={title}
      aria-label={title}
      onClick={() => store.setNavPage(active ? "remote" : "settings")}
    >
      <IconSettings size={17} />
      {update && <span className="title-dot" />}
    </button>
  );
}

// ───────────────────────── 设置中心模态窗 ─────────────────────────

export function SettingsModal() {
  const t = useT();
  const tab = useStore((s) => s.settingsTab);
  const app = useStore((s) => s.app);
  const account = useStore((s) => s.account);
  const tray = useStore((s) => s.tray);
  const update = useStore((s) => s.update);
  const web = api.kind === "web";

  const close = useCallback(() => {
    store.closeSettings();
    focusActive();
  }, []);

  useEffect(() => {
    if (!tab) return;
    const onKey = (e: KeyboardEvent) => {
      // 若全局二维码弹窗盖在最上面，让二维码弹窗先响应 Esc
      if (e.key === "Escape" && !store.get().qrModal && !store.get().confirm) {
        e.stopPropagation();
        close();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [tab, close]);

  if (!tab) return null;

  const serverManaged = !!(app?.addressesLocked || (account?.enabled && account.loggedIn));
  const hasHostTab = !web && !!tray;
  const hasServerTab = !!app && !serverManaged;
  const hasDropTab = !web && !!api.scandrop;
  const hasSyncTab = !web && !!(api.webdav || (!app?.addressesLocked && api.shareConfig));
  const hasUpdateTab = !web && !!update?.enabled && !!api.updates;
  const hasUpdateBadge = !!(update?.enabled && update.state === "available");

  const allNavItems: { id: SettingsTab; label: string; icon: ReactNode; show: boolean; badge?: boolean }[] = [
    { id: "general", label: t("settings.tab.general"), icon: <IconSettings size={16} />, show: true },
    { id: "host", label: t("settings.tab.host"), icon: <IconMonitor size={16} />, show: hasHostTab },
    { id: "server", label: t("settings.tab.server"), icon: <IconServer size={16} />, show: hasServerTab },
    { id: "drop", label: t("settings.tab.drop"), icon: <IconDrop size={16} />, show: hasDropTab },
    { id: "sync", label: t("settings.tab.sync"), icon: <IconCloud size={16} />, show: hasSyncTab },
    {
      id: "updates",
      label: t("settings.tab.updates"),
      icon: <IconSparkle size={16} />,
      show: hasUpdateTab,
      badge: hasUpdateBadge,
    },
  ];
  const navItems = allNavItems.filter((item) => item.show);

  const activeTab: SettingsTab = navItems.some((n) => n.id === tab) ? tab : "general";

  const versionKey = web ? "menu.versionWeb" : OS === "win" ? "menu.versionBoth" : "menu.version";

  return (
    <div
      className="modal-backdrop settings-backdrop"
      data-tauri-drag-region="false"
      onPointerDown={(e) => e.target === e.currentTarget && close()}
    >
      <div className="settings-modal" role="dialog" aria-modal="true" aria-label={t("settings.title")}>
        <aside className="st-sidebar">
          <div className="st-brand">
            <Logo size={32} />
            <div className="st-brand-text">
              <div className="am-name">Airhand</div>
              <div className="muted small">{t(versionKey, { version: app?.version ?? "—" })}</div>
            </div>
          </div>

          <nav className="st-nav" role="tablist" aria-orientation="vertical">
            {navItems.map((item) => (
              <button
                key={item.id}
                type="button"
                role="tab"
                aria-selected={activeTab === item.id}
                className={`st-nav-item ${activeTab === item.id ? "active" : ""}`}
                onClick={() => store.openSettings(item.id)}
              >
                <span className="st-nav-icon">{item.icon}</span>
                <span className="st-nav-label">{item.label}</span>
                {item.badge && <span className="st-nav-dot" />}
              </button>
            ))}
          </nav>
        </aside>

        <div className="st-content">
          <div className="st-content-head">
            <h2>{navItems.find((n) => n.id === activeTab)?.label ?? t("settings.title")}</h2>
            <button type="button" className="icon-btn" title={t("common.close")} aria-label={t("common.close")} onClick={close}>
              <IconClose size={16} />
            </button>
          </div>

          <div className="st-content-body">
            {activeTab === "general" && <GeneralSettingsTab onClose={close} />}
            {activeTab === "host" && <HostSettingsTab />}
            {activeTab === "server" && <ServerSettingsTab />}
            {activeTab === "drop" && <DropSettingsTab />}
            {activeTab === "sync" && <SyncSettingsTab />}
            {activeTab === "updates" && <UpdateSettingsTab />}
          </div>
        </div>
      </div>
    </div>
  );
}

// ── Tab 1: 通用与快捷键 ──

export function GeneralSettingsTab({ onClose }: { onClose: () => void }) {
  const t = useT();
  const app = useStore((s) => s.app);
  const tray = useStore((s) => s.tray);
  const autoClipboardSync = useStore((s) => s.autoClipboardSync);
  const defaultPreset = useStore((s) => s.draft?.preset ?? DEFAULT_PRESET);
  const web = api.kind === "web";
  const autoStartId = useId();
  const floatId = useId();
  const clipSyncId = useId();
  const [showMore, setShowMore] = useState(false);
  const [resetDone, setResetDone] = useState(false);
  const [defaultDropDir, setDefaultDropDir] = useState(() => loadDefaultDropDir());
  const [hasSavedPrefs, setHasSavedPrefs] = useState(() => hasRememberedSessionPrefs());
  const [prefsResetToast, setPrefsResetToast] = useState(false);

  const QUALITY_CHOICES: PresetId[] = ["smooth", "balanced", "hd", "saver"];
  const restoreRecommendedDefaults = () => {
    store.setThemeMode("auto");
    store.setAutoClipboardSync(true);
    clearLastQuality();
    resetRememberedSessionPrefs();
    setHasSavedPrefs(false);
    store.patchDraft({ preset: DEFAULT_PRESET });
    if (tray && api.tray && tray.lockOnEnd === true) {
      void api.tray.action("lock_on_end");
    }
    setResetDone(true);
    window.setTimeout(() => setResetDone(false), 2600);
  };

  return (
    <div className="st-stack">
      {/* 卡片 1：远控与文件（日常最高频的 3 项） */}
      <section className="st-section">
        <div className="st-section-title">{t("settings.section.remoteFiles")}</div>
        <div className="st-card">
          <div className="st-row">
            <div className="st-row-main">
              <span className="st-row-title">{t("settings.defaultQuality")}</span>
              <span className="st-row-hint">
                {prefsResetToast
                  ? t("settings.rememberedPrefsResetDone")
                  : hasSavedPrefs
                    ? `${t("settings.rememberedPrefsActive")} · ${t("settings.defaultQualityHint")}`
                    : t("settings.defaultQualityHint")}
              </span>
            </div>
            <div className="am-code-wrap" style={{ gap: 6 }}>
              <div className="segmented lang-switch" role="group" aria-label={t("settings.defaultQuality")}>
                {QUALITY_CHOICES.map((pid) => (
                  <button
                    key={pid}
                    type="button"
                    className={defaultPreset === pid ? "active" : ""}
                    aria-pressed={defaultPreset === pid}
                    onClick={() => {
                      clearLastQuality();
                      setHasSavedPrefs(hasRememberedSessionPrefs());
                      store.patchDraft({ preset: pid });
                    }}
                  >
                    {presetName(pid)}
                  </button>
                ))}
              </div>
              {hasSavedPrefs && (
                <button
                  type="button"
                  className="btn btn-sm"
                  title={t("settings.rememberedPrefsHint")}
                  onClick={() => {
                    resetRememberedSessionPrefs();
                    setHasSavedPrefs(false);
                    setPrefsResetToast(true);
                    window.setTimeout(() => setPrefsResetToast(false), 2400);
                  }}
                >
                  {t("settings.rememberedPrefsReset")}
                </button>
              )}
            </div>
          </div>

          {!web && (
            <div className="st-row st-row-col">
              <div className="st-row-main">
                <span className="st-row-title">{t("settings.defaultDropDir")}</span>
                <span className="st-row-hint">{t("settings.defaultDropDirHint")}</span>
              </div>
              <div className="am-code-wrap" style={{ width: "100%", marginTop: 6 }}>
                <input
                  type="text"
                  className="input"
                  style={{ flex: 1, fontSize: 12, padding: "6px 8px" }}
                  value={defaultDropDir}
                  placeholder={t("settings.defaultDropDirPlaceholder")}
                  onChange={(e) => {
                    setDefaultDropDir(e.target.value);
                    saveDefaultDropDir(e.target.value);
                  }}
                />
                {defaultDropDir.trim() && (
                  <button
                    type="button"
                    className="btn btn-sm"
                    onClick={() => {
                      setDefaultDropDir("");
                      saveDefaultDropDir("");
                    }}
                  >
                    {t("settings.defaultDropDirReset")}
                  </button>
                )}
              </div>
            </div>
          )}

          <div className="st-row">
            <label className="st-row-main" htmlFor={clipSyncId}>
              <span className="st-row-title">{t("session.clipSync")}</span>
              <span className="st-row-hint">{t(web ? "session.clipSyncHintWeb" : "session.clipSyncHint")}</span>
            </label>
            <input
              id={clipSyncId}
              type="checkbox"
              className="switch"
              checked={autoClipboardSync}
              onChange={(e) => store.setAutoClipboardSync(e.target.checked)}
            />
          </div>
        </div>
      </section>

      {/* 卡片 2：外观与启动 */}
      <section className="st-section">
        <div className="st-section-title">{t("settings.section.appearance")}</div>
        <div className="st-card">
          <div className="st-row">
            <span className="st-row-label">{t("menu.theme")}</span>
            <ThemeSwitch />
          </div>
          <div className="st-row">
            <span className="st-row-label">{t("menu.language")}</span>
            <LangSwitch />
          </div>
          {!web && tray && tray.autostart !== null && (
            <div className="st-row">
              <label className="st-row-main" htmlFor={autoStartId}>
                <span className="st-row-title">{t("tray.autostart")}</span>
                <span className="st-row-hint">{t("settings.hint.autostart")}</span>
              </label>
              <input
                id={autoStartId}
                type="checkbox"
                className="switch"
                checked={tray.autostart}
                onChange={() => void api.tray?.action("autostart")}
              />
            </div>
          )}
        </div>
      </section>

      {/* 折叠区：更多与系统（低频项全部收起，界面零噪音） */}
      <section className="st-section">
        <div className="studio-row-b" style={{ marginBottom: 6 }}>
          <span className="st-section-title" style={{ margin: 0 }}>{t("settings.section.moreSystem")}</span>
          <button
            type="button"
            className="btn btn-sm"
            onClick={() => setShowMore((v) => !v)}
            aria-expanded={showMore}
          >
            <span>{t(showMore ? "settings.moreHide" : "settings.moreShow")}</span>
          </button>
        </div>
        {showMore && (
          <div className="st-card">
            <div className="st-row">
              <span className="st-row-label">
                <IconMonitor size={15} />
                <span>{t("menu.name")}</span>
              </span>
              <span className="am-value" title={web ? t("menu.nameHintWeb") : (app?.hostname ?? undefined)}>
                {app?.hostname || t("common.thisComputer")}
              </span>
            </div>
            {!web && api.scandrop && (
              <div className="st-row">
                <label className="st-row-main" htmlFor={floatId}>
                  <span className="st-row-title">{t("drop.floatToggle")}</span>
                  <span className="st-row-hint">
                    {tray?.scandropHotkey ? `${tray.scandropHotkey} · ` : ""}
                    {t("drop.floatToggleHint")}
                  </span>
                </label>
                <input
                  id={floatId}
                  type="checkbox"
                  className="switch"
                  checked={tray?.scandropFloatEnabled !== false}
                  onChange={(e) => void api.scandrop?.setFloatEnabled(e.target.checked)}
                />
              </div>
            )}
            {!web && app?.configPath && (
              <div className="st-row st-row-col">
                <div className="am-row-line">
                  <span className="st-row-label">
                    <IconFileText size={15} />
                    <span>{t("menu.config")}</span>
                  </span>
                  <CopyButton text={app.configPath} />
                </div>
                <div className="am-path" title={t("menu.configHint")}>
                  {breakablePath(app.configPath)}
                </div>
              </div>
            )}
            {!web && (
              <div className="st-row st-row-col">
                <div className="st-row-label">
                  <IconKeyboard size={15} />
                  <span>{t("menu.shortcuts")}</span>
                  <span className="muted small">· {t("menu.shortcutsHint")}</span>
                </div>
                <div className="am-keys st-keys">
                  <Keys keys={["Ctrl", "T"]}>{t("shortcut.newTab")}</Keys>
                  <Keys keys={["Ctrl", "W"]}>{t("shortcut.closeTab")}</Keys>
                  <Keys keys={["Ctrl", "Tab"]}>{t("shortcut.nextTab")}</Keys>
                  <Keys keys={["Ctrl", "1~9"]}>{t("shortcut.nthTab")}</Keys>
                  <Keys keys={["Ctrl", "Shift", "T"]}>{t("shortcut.reopen")}</Keys>
                </div>
              </div>
            )}
            <div className="st-row">
              <div className="st-row-main">
                <span className="st-row-title">{t("settings.resetDefaults")}</span>
                <span className="st-row-hint">
                  {resetDone ? t("settings.resetDefaultsDone") : t("settings.resetDefaultsHint")}
                </span>
              </div>
              <button type="button" className="btn btn-sm" onClick={restoreRecommendedDefaults}>
                {resetDone ? <IconCheck size={13} /> : <IconRefresh size={13} />}
                <span>{t("settings.resetDefaults")}</span>
              </button>
            </div>
            {!web && (
              <div className="st-row">
                <div className="st-row-main">
                  <span className="st-row-title">{t(OS === "win" ? "menu.closeToTray" : "menu.toHost")}</span>
                  <span className="st-row-hint">{t(OS === "win" ? "menu.closeToTrayHint" : "menu.toHostHint")}</span>
                </div>
                <button
                  type="button"
                  className="btn btn-sm"
                  onClick={() => {
                    onClose();
                    requestToHost();
                  }}
                >
                  <IconSwap size={14} />
                  <span>{t(OS === "win" ? "menu.closeToTray" : "menu.toHost")}</span>
                </button>
              </div>
            )}
            {!web && api.tray && (
              <div className="st-row">
                <div className="st-row-main">
                  <span className="st-row-title">{t("tray.quit")}</span>
                  <span className="st-row-hint">{t("tray.quitConfirm")}</span>
                </div>
                <ConfirmActionButton
                  label={t("tray.quit")}
                  confirmLabel={t("tray.quitConfirm")}
                  danger
                  onConfirm={() => {
                    onClose();
                    void api.tray?.action("quit");
                  }}
                />
              </div>
            )}
          </div>
        )}
      </section>
    </div>
  );
}

// ── Tab 2: 本机被控端 ──

export function HostSettingsTab({ defaultExpandAdvanced = false }: { defaultExpandAdvanced?: boolean } = {}) {
  const t = useT();
  const app = useStore((s) => s.app);
  const tray = useStore((s) => s.tray);
  const server = useStore((s) => s.server);
  const lockId = useId();
  const sleepId = useId();
  const awdlId = useId();
  const [qrErr, setQrErr] = useState<string | null>(null);
  const [showDanger, setShowDanger] = useState(defaultExpandAdvanced);
  const [copiedPermInvite, setCopiedPermInvite] = useState(false);
  useEffect(() => {
    if (defaultExpandAdvanced) setShowDanger(true);
  }, [defaultExpandAdvanced]);
  const [revealPerm, setRevealPerm] = useState(false);
  const [editingPerm, setEditingPerm] = useState(false);
  const [permDraft, setPermDraft] = useState("");
  const [permErr, setPermErr] = useState<string | null>(null);

  if (!tray) return null;

  const runTray = (action: string) => void api.tray?.action(action);

  const onShowQr = async () => {
    setQrErr(null);
    const ok = await openHostQrModal();
    if (!ok) setQrErr(t("hostCard.qrUnavailable"));
  };

  return (
    <div className="st-stack">
      {tray.serviceMode && !tray.serviceRunning && (
        <div className="error-box left" role="alert">
          <IconWarn size={16} />
          <div className="st-alert-body">
            <span>{t("hostCard.serviceStopped")}</span>
            <button type="button" className="btn btn-sm btn-primary" onClick={() => runTray("start_service")}>
              {t("tray.startService")}
            </button>
          </div>
        </div>
      )}

      {tray.serviceMode && tray.serviceRunning && tray.serviceElsewhere && (
        <div className="error-box soft" role="status">
          <IconWarn size={16} />
          <span>{t("hostCard.serviceElsewhere")}</span>
        </div>
      )}

      <section className="st-section">
        <div className="st-section-title">{t("settings.section.hostIdentity")}</div>
        <div className="st-card">
          <div className="st-row">
            <div className="st-row-main">
              <span className="st-row-title">{t("tray.hostCode")}</span>
              <span className="st-row-hint">
                {tray.hostServer.state === "connected"
                  ? t("hostCard.online")
                  : tray.hostServer.state === "connecting"
                    ? t("hostCard.connecting")
                    : t("hostCard.offline")}
              </span>
            </div>
            {tray.hostCode !== null ? (
              <div className="am-code-wrap">
                <code className="am-code am-code-lg">{formatCode6(tray.hostCode)}</code>
                <CopyButton text={String(tray.hostCode).padStart(6, "0")} />
                {(() => {
                  const addrs = tray.directAddrs?.length ? tray.directAddrs : (app?.directAddrs ?? []);
                  const inviteText = formatHostShareText({
                    hostCode: tray.hostCode,
                    directAddr: addrs[0] ?? null,
                    pairing: !tray.pairingLocked ? tray.pairing : null,
                    online: server.state === "connected",
                    lang: getLang(),
                  });
                  return inviteText ? <CopyButton text={inviteText} /> : null;
                })()}
                <button type="button" className="btn btn-sm btn-primary" onClick={() => void onShowQr()}>
                  <IconQr size={13} />
                  <span>{t("qr.shareHostBtn")}</span>
                </button>
              </div>
            ) : (
              <span className="muted small">—</span>
            )}
          </div>

          {qrErr && (
            <div className="st-inline-err small" role="alert">
              {qrErr}
            </div>
          )}

          {tray.showsHost && (
            <div className="st-row">
              <div className="st-row-main">
                <span className="st-row-title">{t("tray.pairingCode")}</span>
                {tray.paired > 0 && <span className="st-row-hint">{t("tray.pairedReady", { count: tray.paired })}</span>}
              </div>
              {tray.pairingLocked ? (
                <div className="am-code-wrap">
                  <span className="badge err">{t("tray.pairingLocked")}</span>
                  <button type="button" className="btn btn-sm btn-primary" onClick={() => runTray("new_pairing")}>
                    {t("tray.newPairing")}
                  </button>
                </div>
              ) : tray.pairing ? (
                <div className="am-code-wrap">
                  <code className="am-code">{formatCode6(tray.pairing)}</code>
                  <CopyButton text={tray.pairing} />
                </div>
              ) : (
                <span className="muted small">—</span>
              )}
            </div>
          )}

          {tray.showsHost && (
            <div className="st-row">
              <div className="st-row-main">
                <span className="st-row-title">{t("perm.title")}</span>
                <span className="st-row-hint">{permErr ?? t("perm.hint")}</span>
              </div>
              {editingPerm ? (
                <form
                  className="am-code-wrap"
                  onSubmit={(e) => {
                    e.preventDefault();
                    const digits = permDraft.replace(/\D/g, "");
                    if (digits.length !== 6) {
                      setPermErr(t("perm.invalid"));
                      return;
                    }
                    setPermErr(null);
                    void api.tray?.setPermanentPairing?.(digits).then(() => {
                      setEditingPerm(false);
                      setRevealPerm(true);
                    });
                  }}
                >
                  <input
                    type="text"
                    inputMode="numeric"
                    maxLength={6}
                    className="input mono"
                    style={{ width: 84, fontSize: 13, padding: "4px 8px" }}
                    placeholder={t("perm.placeholder")}
                    value={permDraft}
                    onChange={(e) => {
                      setPermErr(null);
                      setPermDraft(e.target.value.replace(/\D/g, "").slice(0, 6));
                    }}
                    autoFocus
                  />
                  <button type="submit" className="btn btn-sm btn-primary">
                    {t("perm.save")}
                  </button>
                  <button
                    type="button"
                    className="btn btn-sm"
                    onClick={() => {
                      setEditingPerm(false);
                      setPermErr(null);
                    }}
                  >
                    {t("confirm.cancel")}
                  </button>
                </form>
              ) : tray.permanentPairing ? (
                <div className="am-code-wrap">
                  <code className="am-code">
                    {revealPerm ? formatCode6(tray.permanentPairing) : "••• •••"}
                  </code>
                  <button
                    type="button"
                    className="btn btn-sm"
                    title={t(revealPerm ? "perm.hide" : "perm.show")}
                    onClick={() => setRevealPerm((v) => !v)}
                  >
                    <IconEye size={13} />
                  </button>
                  <CopyButton text={tray.permanentPairing} />
                  {tray.hostCode !== null && (() => {
                    const addrs = tray.directAddrs?.length ? tray.directAddrs : (app?.directAddrs ?? []);
                    const permInvite = formatHostShareText({
                      hostCode: tray.hostCode,
                      directAddr: addrs[0] ?? null,
                      pairing: tray.permanentPairing,
                      online: server.state === "connected",
                      lang: getLang(),
                    });
                    return permInvite ? (
                      <button
                        type="button"
                        className="btn btn-sm"
                        title={t("perm.copyInvite")}
                        onClick={() => {
                          void navigator.clipboard.writeText(permInvite).then(() => {
                            setCopiedPermInvite(true);
                            window.setTimeout(() => setCopiedPermInvite(false), 1800);
                          }).catch(() => {});
                        }}
                      >
                        {copiedPermInvite ? <IconCheck size={13} /> : <IconCopy size={13} />}
                        <span>{copiedPermInvite ? t("menu.copied") : t("perm.copyInvite")}</span>
                      </button>
                    ) : null;
                  })()}
                  <button
                    type="button"
                    className="btn btn-sm"
                    onClick={() => {
                      setPermDraft(tray.permanentPairing ?? "");
                      setPermErr(null);
                      setEditingPerm(true);
                    }}
                  >
                    {t("perm.edit")}
                  </button>
                  <button
                    type="button"
                    className="btn btn-sm"
                    title={t("perm.random")}
                    onClick={() => void api.tray?.setPermanentPairing?.("random")}
                  >
                    <IconRefresh size={13} />
                  </button>
                  <button
                    type="button"
                    className="btn btn-sm"
                    onClick={() => void api.tray?.setPermanentPairing?.(null)}
                  >
                    {t("perm.disable")}
                  </button>
                </div>
              ) : (
                <div className="am-code-wrap">
                  <span className="muted small">{t("perm.off")}</span>
                  <button
                    type="button"
                    className="btn btn-sm btn-primary"
                    onClick={() => {
                      setRevealPerm(true);
                      void api.tray?.setPermanentPairing?.("random");
                    }}
                  >
                    {t("perm.enable")}
                  </button>
                  <button
                    type="button"
                    className="btn btn-sm"
                    onClick={() => {
                      setPermDraft("");
                      setPermErr(null);
                      setEditingPerm(true);
                    }}
                  >
                    {t("perm.custom")}
                  </button>
                </div>
              )}
            </div>
          )}

          {tray.controllerCount > 0 && (
            <div className="st-row">
              <div className="st-row-main">
                <span className="st-row-title">{t("tray.controllers")}</span>
                <span className="st-row-hint">
                  {t("tray.controllersCount", { count: tray.controllerCount })}
                  {tray.controllerNames?.length ? ` · ${tray.controllerNames.join(", ")}` : ""}
                </span>
              </div>
              <ConfirmActionButton
                label={t("tray.kickAll", { count: tray.controllerCount })}
                danger
                onConfirm={() => runTray("kick_all")}
              />
            </div>
          )}
        </div>
      </section>

      {/* 卡片 2：常用安全开关（只放高频 3 项，一目了然） */}
      <section className="st-section">
        <div className="st-section-title">{t("settings.section.hostBehavior")}</div>
        <div className="st-card">
          {tray.lockOnEnd !== null && (
            <div className="st-row">
              <label className="st-row-main" htmlFor={lockId}>
                <span className="st-row-title">{t("tray.lockOnEnd")}</span>
                <span className="st-row-hint">{t("settings.hint.lockOnEnd")}</span>
              </label>
              <input
                id={lockId}
                type="checkbox"
                className="switch"
                checked={tray.lockOnEnd}
                onChange={() => runTray("lock_on_end")}
              />
            </div>
          )}
          {tray.preventSleep !== null && (
            <div className="st-row">
              <label className="st-row-main" htmlFor={sleepId}>
                <span className="st-row-title">{t("tray.preventSleep")}</span>
                <span className="st-row-hint">{t("settings.hint.preventSleep")}</span>
              </label>
              <input
                id={sleepId}
                type="checkbox"
                className="switch"
                checked={tray.preventSleep}
                onChange={() => runTray("prevent_sleep")}
              />
            </div>
          )}
          {tray.allowRemoteFs != null && (
            <div className="st-row">
              <label className="st-row-main" htmlFor={`${lockId}-fs`}>
                <span className="st-row-title">{t("tray.allowRemoteFs")}</span>
                <span className="st-row-desc">{t("tray.allowRemoteFsHint")}</span>
              </label>
              <input
                id={`${lockId}-fs`}
                type="checkbox"
                className="switch"
                checked={tray.allowRemoteFs}
                onChange={() => runTray("allow_remote_fs")}
              />
            </div>
          )}
        </div>
      </section>

      {/* 折叠区：高级权限、已配对设备管理与危险重置 */}
      <section className="st-section">
        <div className="studio-row-b" style={{ marginBottom: 6 }}>
          <span className="st-section-title" style={{ margin: 0 }}>
            {t("settings.section.hostMore", { count: tray.pairedDevices?.length ?? tray.paired })}
          </span>
          <button
            type="button"
            className="btn btn-sm"
            onClick={() => setShowDanger((v) => !v)}
            aria-expanded={showDanger}
          >
            <span>{t(showDanger ? "settings.moreHide" : "settings.moreShow")}</span>
          </button>
        </div>
        {showDanger && (
          <div className="st-card">
            {tray.allowRemoteTerm != null && (
              <div className="st-row">
                <label className="st-row-main" htmlFor={`${lockId}-term`}>
                  <span className="st-row-title">{t("tray.allowRemoteTerm")}</span>
                  <span className="st-row-desc">{t("tray.allowRemoteTermHint")}</span>
                </label>
                <input
                  id={`${lockId}-term`}
                  type="checkbox"
                  className="switch"
                  checked={tray.allowRemoteTerm}
                  onChange={() => runTray("allow_remote_term")}
                />
              </div>
            )}
            {tray.pauseAwdl !== null && (
              <div className="st-row">
                <label className="st-row-main" htmlFor={awdlId}>
                  <span className="st-row-title">{t("tray.pauseAwdl")}</span>
                  <span className="st-row-hint">{t("settings.hint.pauseAwdl")}</span>
                </label>
                <input
                  id={awdlId}
                  type="checkbox"
                  className="switch"
                  checked={tray.pauseAwdl}
                  onChange={() => runTray("pause_awdl")}
                />
              </div>
            )}
            {OS === "win" && (
              <div className="st-row">
                <div className="st-row-main">
                  <span className="st-row-title">{t("settings.windowsSignIn")}</span>
                  <span className="st-row-hint">{t("settings.windowsSignInHint")}</span>
                </div>
                <button type="button" className="btn btn-sm" onClick={() => runTray("windows_sign_in")}>
                  <IconExternal size={13} />
                  <span>{t("settings.open")}</span>
                </button>
              </div>
            )}
            {tray.showsHost && (tray.pairedDevices?.length ?? 0) > 0 && (
              <>
                <div className="st-row">
                  <span className="st-row-hint">{t("settings.pairedDevicesHint")}</span>
                </div>
                {(tray.pairedDevices ?? []).map((dev) => {
                  const displayName = dev.name.trim() || t("tray.pairedUnnamed");
                  const shortKey = dev.key.slice(0, 8);
                  const pairedAt = dev.since > 0 ? new Date(dev.since).toLocaleString() : "";
                  return (
                    <div key={dev.key} className="st-row">
                      <div className="st-row-main">
                        <span className="st-row-title">
                          {displayName}
                          {dev.source === "account" && (
                            <span className="badge" style={{ marginLeft: 6 }}>
                              {t("tray.pairedSourceAccount")}
                            </span>
                          )}
                        </span>
                        <span className="st-row-hint mono">
                          {t("tray.pairedKeyPrefix", { key: shortKey })}
                          {pairedAt ? ` · ${pairedAt}` : ""}
                        </span>
                      </div>
                      <ConfirmActionButton
                        label={t("tray.forgetOne")}
                        danger
                        onConfirm={() => {
                          void api.tray?.forgetPairedOne?.(dev.key)?.catch(() => {});
                        }}
                      />
                    </div>
                  );
                })}
              </>
            )}
            {tray.showsHost && (
              <div className="st-row st-btn-strip">
                <ConfirmActionButton label={t("tray.newPairing")} onConfirm={() => runTray("new_pairing")} />
                {tray.paired > 0 && (
                  <ConfirmActionButton
                    label={t("tray.forgetPaired", { count: tray.paired })}
                    danger
                    onConfirm={() => runTray("forget_paired")}
                  />
                )}
                {tray.hostCode !== null && (
                  <ConfirmActionButton label={t("tray.newCode")} danger onConfirm={() => runTray("new_code")} />
                )}
              </div>
            )}
          </div>
        )}
      </section>
    </div>
  );
}

// ── Tab 3: 中转服务器（复用 ServerManager） ──

export function ServerSettingsTab() {
  return (
    <div className="st-stack">
      <ServerManager compact={false} />
    </div>
  );
}

// ── Tab 4: 文件快传（ScanDrop） ──

export function DropSettingsTab({ compactHeader = false }: { compactHeader?: boolean } = {}) {
  const t = useT();
  const sd = api.scandrop;
  const [form, setForm] = useState<ScanDropSettings>({
    scandropUrl: "",
    scandropHotkey: "",
    scandropFloatEnabled: true,
    dropTempDays: 7,
  });
  const [loaded, setLoaded] = useState(false);
  const [saving, setSaving] = useState(false);
  const [notice, setNotice] = useState<{ ok: boolean; text: string } | null>(null);
  const urlId = useId();
  const hotkeyId = useId();
  const daysId = useId();
  const floatId = useId();

  useEffect(() => {
    if (!sd) return;
    let alive = true;
    void sd.getSettings().then((s) => {
      if (!alive) return;
      setForm(s);
      setLoaded(true);
    });
    return () => {
      alive = false;
    };
  }, [sd]);

  if (!sd) return null;

  const onSave = async (e: FormEvent) => {
    e.preventDefault();
    if (saving) return;
    let cleanUrl = form.scandropUrl.trim();
    const parsed = parseAnyInvite(cleanUrl);
    if (parsed?.kind === "scandropServer") {
      cleanUrl = parsed.url;
      setForm((prev) => ({ ...prev, scandropUrl: cleanUrl }));
    }
    setSaving(true);
    setNotice(null);
    try {
      await sd.saveSettings({
        scandropUrl: cleanUrl,
        scandropHotkey: form.scandropHotkey.trim(),
        scandropFloatEnabled: form.scandropFloatEnabled,
        dropTempDays: Math.max(0, Math.round(Number(form.dropTempDays) || 0)),
      });
      setNotice({ ok: true, text: t("drop.saved") });
    } catch (ex) {
      setNotice({ ok: false, text: problemText(toProblem(ex)) });
    } finally {
      setSaving(false);
    }
  };

  const app = useStore((s) => s.app);
  const account = useStore((s) => s.account);
  const urlLocked = !!(app?.addressesLocked || form.scandropUrlLocked || (account?.enabled && account.loggedIn));

  const onShareServerQr = () => {
    try {
      const uri = formatScanDropServerInvite(form.scandropUrl);
      store.openQrModal({
        title: t("drop.shareServerTitle"),
        subtitle: t("drop.shareServerSubtitle"),
        uri,
      });
    } catch {
      setNotice({ ok: false, text: t("qr.importInvalid") });
    }
  };

  return (
    <div className="st-stack">
      {!compactHeader && (
        <div className="st-card st-hero-strip">
          <div className="st-row-main">
            <span className="st-row-title">{t("tray.scandrop")}</span>
            <span className="st-row-hint">{t("drop.subtitle")}</span>
          </div>
          <div className="am-btn-row" style={{ marginTop: 0 }}>
            {!urlLocked && form.scandropUrl.trim() && (
              <button type="button" className="btn btn-sm" onClick={onShareServerQr}>
                <IconQr size={13} />
                <span>{t("drop.shareServerQr")}</span>
              </button>
            )}
            <button
              type="button"
              className="btn btn-sm btn-primary"
              onClick={() => void sd.openWindow().catch(() => {})}
            >
              <IconDrop size={13} />
              <span>{t("drop.openNow")}</span>
            </button>
          </div>
        </div>
      )}

      <form className="st-card st-form-card" onSubmit={(e) => void onSave(e)}>
        {!urlLocked && (
          <label className="sp-input-group" htmlFor={urlId}>
            <span className="am-label">{t("drop.urlLabel")}</span>
            <input
              id={urlId}
              className="sp-input mono"
              type="text"
              value={form.scandropUrl}
              disabled={!loaded || saving}
              placeholder={t("drop.urlPlaceholder")}
              spellCheck={false}
              onChange={(e) => setForm((p) => ({ ...p, scandropUrl: e.target.value }))}
            />
            <span className="am-hint">{t("drop.urlHint")}</span>
          </label>
        )}

        <div className="wd-grid-2">
          <label className="sp-input-group" htmlFor={hotkeyId}>
            <span className="am-label">{t("drop.hotkeyLabel")}</span>
            <input
              id={hotkeyId}
              className="sp-input mono"
              type="text"
              value={form.scandropHotkey}
              disabled={!loaded || saving}
              placeholder={t("drop.hotkeyPlaceholder")}
              spellCheck={false}
              onChange={(e) => setForm((p) => ({ ...p, scandropHotkey: e.target.value }))}
            />
          </label>
          <label className="sp-input-group" htmlFor={daysId}>
            <span className="am-label">{t("drop.tempDaysLabel")}</span>
            <input
              id={daysId}
              className="sp-input mono"
              type="number"
              min={0}
              max={365}
              value={form.dropTempDays}
              disabled={!loaded || saving}
              onChange={(e) => setForm((p) => ({ ...p, dropTempDays: Math.max(0, Number(e.target.value) || 0) }))}
            />
            <span className="am-hint">{t("drop.tempDaysHint")}</span>
          </label>
        </div>

        <div className="st-row st-row-plain">
          <label className="st-row-main" htmlFor={floatId}>
            <span className="st-row-title">{t("drop.floatToggle")}</span>
            <span className="st-row-hint">{t("drop.floatToggleHint")}</span>
          </label>
          <input
            id={floatId}
            type="checkbox"
            className="switch"
            checked={form.scandropFloatEnabled}
            disabled={!loaded || saving}
            onChange={(e) => setForm((p) => ({ ...p, scandropFloatEnabled: e.target.checked }))}
          />
        </div>

        {notice && (
          <div className={`wd-status ${notice.ok ? "ok" : "err"}`} role={notice.ok ? "status" : "alert"}>
            {notice.text}
          </div>
        )}

        <div className="sp-actions">
          {compactHeader && !urlLocked && form.scandropUrl.trim() && (
            <button type="button" className="btn btn-sm" onClick={onShareServerQr}>
              <IconQr size={13} />
              <span>{t("drop.shareServerQr")}</span>
            </button>
          )}
          <button type="submit" className="btn btn-sm btn-primary" disabled={!loaded || saving}>
            {t("drop.save")}
          </button>
        </div>
      </form>
    </div>
  );
}

// ── Tab 5: 云同步与配置分享 ──

export function SyncSettingsTab() {
  const t = useT();
  const app = useStore((s) => s.app);
  const account = useStore((s) => s.account);
  const locked = !!app?.addressesLocked;
  if (app?.authRequired || account?.enabled) {
    return <AccountSettingsTab />;
  }
  return (
    <div className="st-stack">
      {api.webdav && (
        <section className="st-section">
          <div className="st-section-title">{t("webdav.title")}</div>
          <div className="st-card st-form-card">
            <WebDavPanel />
          </div>
        </section>
      )}
      {api.shareConfig && !locked && (
        <section className="st-section">
          <div className="st-section-title">{t("shareCfg.title")}</div>
          <div className="st-card st-form-card">
            <ShareConfigPanel />
          </div>
        </section>
      )}
    </div>
  );
}

function ShareConfigPanel() {
  const t = useT();
  const sc = api.shareConfig;
  const [raw, setRaw] = useState("");
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState<{ ok: boolean; text: string } | null>(null);
  if (!sc) return null;

  const onExport = async () => {
    setBusy(true);
    setNotice(null);
    try {
      const text = await sc.exportText();
      await navigator.clipboard.writeText(text);
      setNotice({ ok: true, text: t("shareCfg.exported") });
    } catch (e) {
      setNotice({ ok: false, text: problemText(toProblem(e)) });
    } finally {
      setBusy(false);
    }
  };

  const onImport = async () => {
    if (!raw.trim()) {
      setNotice({ ok: false, text: t("shareCfg.needText") });
      return;
    }
    setBusy(true);
    setNotice(null);
    try {
      const res = await sc.importText(raw);
      store.setApp(res.app);
      setRaw("");
      setNotice({
        ok: true,
        text: t(res.scandropUpdated ? "shareCfg.importedDrop" : "shareCfg.imported", {
          servers: res.serversImported,
        }),
      });
    } catch (e) {
      setNotice({ ok: false, text: problemText(toProblem(e)) });
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="st-stack-tight">
      <div className="muted small">{t("shareCfg.safeNote")}</div>
      <div className="am-btn-row" style={{ marginTop: 0 }}>
        <button type="button" className="btn btn-sm" disabled={busy} onClick={() => void onExport()}>
          <IconCopy size={13} />
          <span>{t("shareCfg.export")}</span>
        </button>
      </div>
      <textarea
        className="am-textarea"
        rows={3}
        value={raw}
        onChange={(e) => setRaw(e.target.value)}
        placeholder={t("shareCfg.placeholder")}
      />
      <div className="sp-actions">
        <button type="button" className="btn btn-sm btn-primary" disabled={busy || !raw.trim()} onClick={() => void onImport()}>
          <span>{t("shareCfg.import")}</span>
        </button>
      </div>
      {notice && (
        <div className={`wd-status ${notice.ok ? "ok" : "err"}`} role={notice.ok ? "status" : "alert"}>
          {notice.text}
        </div>
      )}
    </div>
  );
}

// ───────────────────────── WebDAV 云同步 ─────────────────────────

const EMPTY_WEBDAV: WebDavConfig = {
  url: "",
  username: "",
  password: "",
  remoteFile: "airhand-sync.json",
  profileId: "",
  autoSync: false,
  autoSyncIntervalMin: 30,
  backupRetention: 5,
  syncDevices: true,
  syncServer: true,
  syncSettings: true,
  sourceProfile: "__all__",
  lastSyncAt: 0,
  lastSyncStatus: "",
  deletedDevices: {},
};

const SYNC_INTERVAL_OPTIONS = [0, 5, 15, 30, 60, 360, 1440] as const;

function intervalLabel(min: number): string {
  switch (min) {
    case 0:
      return t("webdav.interval.changeOnly");
    case 5:
      return t("webdav.interval.5m");
    case 15:
      return t("webdav.interval.15m");
    case 30:
      return t("webdav.interval.30m");
    case 60:
      return t("webdav.interval.1h");
    case 360:
      return t("webdav.interval.6h");
    case 1440:
      return t("webdav.interval.24h");
    default:
      return t("webdav.interval.customMin", { min });
  }
}

function formatSyncTime(ms: number): string {
  if (!ms) return "";
  try {
    return new Date(ms).toLocaleString(undefined, {
      month: "2-digit",
      day: "2-digit",
      hour: "2-digit",
      minute: "2-digit",
    });
  } catch {
    return "";
  }
}

function WebDavPanel() {
  const t = useT();
  const app = useStore((s) => s.app);
  const locked = !!app?.addressesLocked;
  const dav = api.webdav;
  const [cfg, setCfg] = useState<WebDavConfig>(EMPTY_WEBDAV);
  const [loaded, setLoaded] = useState(false);
  const [profiles, setProfiles] = useState<RemoteProfileSummary[]>([]);
  const [backups, setBackups] = useState<BackupEntry[]>([]);
  const [selectedBackup, setSelectedBackup] = useState("");
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState<{ ok: boolean; text: string } | null>(null);
  const [qrMode, setQrMode] = useState<"none" | "share" | "import">("none");
  const [qrUri, setQrUri] = useState("");
  const [qrImportText, setQrImportText] = useState("");
  const [qrCopied, setQrCopied] = useState(false);
  const autoId = useId();
  const srcId = useId();
  const snapId = useId();
  const intervalId = useId();
  const retentionId = useId();

  useEffect(() => {
    if (!dav) return;
    let alive = true;
    void dav.loadConfig().then((c) => {
      if (!alive) return;
      setCfg(c);
      setLoaded(true);
      if (c.url.trim()) {
        void dav.test(c).then(
          (res) => {
            if (!alive) return;
            setProfiles(res.profiles);
            setBackups(res.backups);
          },
          () => {},
        );
      }
    });
    return () => {
      alive = false;
    };
  }, [dav]);

  if (!dav) return null;

  const normalizeCfg = (c: WebDavConfig): WebDavConfig => ({
    ...c,
    url: c.url.trim(),
    username: c.username.trim(),
    remoteFile: c.remoteFile.trim() || "airhand-sync.json",
    sourceProfile: c.sourceProfile || "__all__",
    backupRetention: Math.max(1, Math.min(50, Math.round(Number(c.backupRetention) || 5))),
    autoSyncIntervalMin: Math.max(0, Math.round(Number(c.autoSyncIntervalMin) || 0)),
  });

  // 不在 setState updater 内触发异步副作用（避免 React StrictMode 重复保存）
  const patch = (p: Partial<WebDavConfig>, saveNow = false) => {
    const next = { ...cfg, ...p };
    setCfg(next);
    if (saveNow) {
      void dav
        .saveConfig(normalizeCfg(next))
        .then((saved) => void refreshWebDavPeriodicSync(saved))
        .catch(() => {});
    }
  };

  const persistCurrent = async (): Promise<WebDavConfig> => {
    const saved = await dav.saveConfig(normalizeCfg(cfg));
    setCfg(saved);
    void refreshWebDavPeriodicSync(saved);
    return saved;
  };

  const currentSelection = (c: WebDavConfig, includeBackupFile = false): SyncSelection => ({
    sourceProfile: c.sourceProfile || "__all__",
    syncDevices: c.syncDevices,
    syncServer: locked ? false : c.syncServer,
    syncSettings: c.syncSettings,
    backupFile: includeBackupFile && selectedBackup ? selectedBackup : null,
  });

  const runAction = async (kind: "save" | "test" | "backup" | "restore" | "sync") => {
    if (busy) return;
    if (kind !== "save" && !cfg.url.trim()) {
      setNotice({ ok: false, text: t("webdav.needUrl") });
      return;
    }
    const effectiveSyncServer = locked ? false : cfg.syncServer;
    if ((kind === "restore" || kind === "sync") && !cfg.syncDevices && !effectiveSyncServer && !cfg.syncSettings) {
      setNotice({ ok: false, text: t("webdav.needScope") });
      return;
    }
    setBusy(true);
    setNotice(null);
    try {
      const saved = await persistCurrent();
      if (kind === "save") {
        setNotice({ ok: true, text: t("webdav.saved") });
      } else if (kind === "test") {
        const res = await dav.test(saved);
        setProfiles(res.profiles);
        setBackups(res.backups);
        if (selectedBackup && !res.backups.some((b) => b.fileName === selectedBackup)) {
          setSelectedBackup("");
        }
        setNotice({
          ok: true,
          text:
            res.profiles.length > 0
              ? t("webdav.testOk", { count: res.profiles.length, backups: res.backups.length + 1 })
              : t("webdav.testEmpty"),
        });
      } else if (kind === "backup") {
        const res = await dav.backup(exportFrontendPrefs());
        setProfiles(res.profiles);
        setBackups(res.backups);
        setCfg((prev) => ({ ...prev, lastSyncAt: res.syncedAt, lastSyncStatus: "ok" }));
        setNotice({
          ok: true,
          text: t("webdav.backupOk", { count: res.profiles.length, backups: res.backups.length + 1 }),
        });
      } else if (kind === "restore") {
        const res = await dav.restore(currentSelection(saved, true), exportFrontendPrefs());
        await applyWebDavSyncResult(res);
        setProfiles(res.profiles);
        setBackups(res.backups);
        setCfg((prev) => ({ ...prev, lastSyncAt: res.syncedAt, lastSyncStatus: "ok" }));
        setNotice({ ok: true, text: t("webdav.restoreOk") });
      } else {
        const res = await dav.sync(currentSelection(saved, false), exportFrontendPrefs());
        await applyWebDavSyncResult(res);
        setProfiles(res.profiles);
        setBackups(res.backups);
        setCfg((prev) => ({ ...prev, lastSyncAt: res.syncedAt, lastSyncStatus: "ok" }));
        setNotice({ ok: true, text: t("webdav.syncOk", { count: res.profiles.length }) });
      }
    } catch (ex) {
      setNotice({ ok: false, text: problemText(toProblem(ex)) });
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="st-stack-tight">
      <div className="wd-grid-2">
        <label className="sp-input-group">
          <span className="am-label">{t("webdav.url")}</span>
          <input
            className="sp-input mono"
            type="text"
            value={cfg.url}
            disabled={!loaded || busy}
            placeholder={t("webdav.urlPlaceholder")}
            spellCheck={false}
            onChange={(e) => patch({ url: e.target.value })}
          />
        </label>
        <label className="sp-input-group">
          <span className="am-label">{t("webdav.remoteFile")}</span>
          <input
            className="sp-input mono"
            type="text"
            value={cfg.remoteFile}
            disabled={!loaded || busy}
            spellCheck={false}
            onChange={(e) => patch({ remoteFile: e.target.value })}
          />
        </label>
      </div>
      <div className="wd-grid-2">
        <label className="sp-input-group">
          <span className="am-label">{t("webdav.username")}</span>
          <input
            className="sp-input"
            type="text"
            value={cfg.username}
            disabled={!loaded || busy}
            spellCheck={false}
            onChange={(e) => patch({ username: e.target.value })}
          />
        </label>
        <label className="sp-input-group">
          <span className="am-label">{t("webdav.password")}</span>
          <input
            className="sp-input"
            type="password"
            value={cfg.password}
            disabled={!loaded || busy}
            onChange={(e) => patch({ password: e.target.value })}
          />
        </label>
      </div>

      <div className="wd-switch-row" title={t("webdav.autoSyncHint")}>
        <label className="wd-switch-label" htmlFor={autoId}>
          <span>{t("webdav.autoSync")}</span>
          <span className="am-hint">{t("webdav.autoSyncHint")}</span>
        </label>
        <input
          id={autoId}
          type="checkbox"
          className="switch"
          checked={cfg.autoSync}
          disabled={!loaded || busy}
          onChange={(e) => patch({ autoSync: e.target.checked }, true)}
        />
      </div>

      <div className="wd-grid-2">
        <label className="sp-input-group" htmlFor={intervalId}>
          <span className="am-label">{t("webdav.autoSyncInterval")}</span>
          <select
            id={intervalId}
            className="sp-input wd-select"
            value={cfg.autoSyncIntervalMin}
            disabled={!loaded || busy || !cfg.autoSync}
            onChange={(e) => patch({ autoSyncIntervalMin: Number(e.target.value) }, true)}
          >
            {SYNC_INTERVAL_OPTIONS.map((m) => (
              <option key={m} value={m}>
                {intervalLabel(m)}
              </option>
            ))}
          </select>
        </label>
        <label className="sp-input-group" htmlFor={retentionId} title={t("webdav.backupRetentionHint")}>
          <span className="am-label">{t("webdav.backupRetention")}</span>
          <input
            id={retentionId}
            className="sp-input mono"
            type="number"
            min={1}
            max={50}
            value={cfg.backupRetention}
            disabled={!loaded || busy}
            onChange={(e) => {
              const v = Math.max(1, Math.min(50, Number(e.target.value) || 1));
              patch({ backupRetention: v });
            }}
            onBlur={() => patch({ backupRetention: Math.max(1, Math.min(50, cfg.backupRetention || 1)) }, true)}
          />
        </label>
      </div>

      <div className="wd-grid-2">
        <label className="sp-input-group" htmlFor={srcId}>
          <span className="am-label">{t("webdav.sourceProfile")}</span>
          <select
            id={srcId}
            className="sp-input wd-select"
            value={cfg.sourceProfile || "__all__"}
            disabled={!loaded || busy}
            onChange={(e) => patch({ sourceProfile: e.target.value }, true)}
          >
            <option value="__all__">{t("webdav.sourceAll")}</option>
            {profiles.map((p) => (
              <option key={p.profileId} value={p.profileId}>
                {t("webdav.profileItem", {
                  name: p.isSelf ? `${p.deviceName} · ${t("webdav.profileSelf")}` : p.deviceName,
                  platform: p.platform || "unknown",
                  count: p.deviceCount,
                })}
              </option>
            ))}
          </select>
        </label>

        {backups.length > 0 && (
          <label className="sp-input-group" htmlFor={snapId}>
            <span className="am-label">{t("webdav.restoreVersion")}</span>
            <select
              id={snapId}
              className="sp-input wd-select"
              value={selectedBackup}
              disabled={!loaded || busy}
              onChange={(e) => setSelectedBackup(e.target.value)}
            >
              <option value="">{t("webdav.versionLatest")}</option>
              {backups.map((b) => (
                <option key={b.fileName} value={b.fileName}>
                  {t("webdav.versionItem", {
                    time: formatSyncTime(b.createdAt) || b.fileName,
                    name: b.deviceName || b.platform || "—",
                    count: b.profileCount,
                  })}
                </option>
              ))}
            </select>
          </label>
        )}
      </div>

      <div className="wd-scope-row">
        <span className="am-label">{t("webdav.scope")}</span>
        <div className="wd-scope-checks">
          <label className="wd-check">
            <input
              type="checkbox"
              checked={cfg.syncDevices}
              disabled={!loaded || busy}
              onChange={(e) => patch({ syncDevices: e.target.checked }, true)}
            />
            <span>{t("webdav.scopeDevices")}</span>
          </label>
          {!locked && (
            <label className="wd-check">
              <input
                type="checkbox"
                checked={cfg.syncServer}
                disabled={!loaded || busy}
                onChange={(e) => patch({ syncServer: e.target.checked }, true)}
              />
              <span>{t("webdav.scopeServer")}</span>
            </label>
          )}
          <label className="wd-check">
            <input
              type="checkbox"
              checked={cfg.syncSettings}
              disabled={!loaded || busy}
              onChange={(e) => patch({ syncSettings: e.target.checked }, true)}
            />
            <span>{t("webdav.scopeSettings")}</span>
          </label>
        </div>
      </div>

      <div className="am-btn-row">
        <button type="button" className="btn btn-sm" disabled={!loaded || busy} onClick={() => void runAction("save")}>
          <span>{t("webdav.save")}</span>
        </button>
        <button type="button" className="btn btn-sm" disabled={!loaded || busy} onClick={() => void runAction("test")}>
          <IconRefresh size={13} className={busy ? "spin" : undefined} />
          <span>{t("webdav.test")}</span>
        </button>
        <button type="button" className="btn btn-sm" disabled={!loaded || busy} onClick={() => void runAction("backup")}>
          <IconCloudUpload size={13} />
          <span>{t("webdav.backup")}</span>
        </button>
        <button type="button" className="btn btn-sm" disabled={!loaded || busy} onClick={() => void runAction("restore")}>
          <IconCloudDownload size={13} />
          <span>{t("webdav.restore")}</span>
        </button>
        <button type="button" className="btn btn-sm btn-primary" disabled={!loaded || busy} onClick={() => void runAction("sync")}>
          <IconCloud size={13} />
          <span>{busy ? t("webdav.busy") : t("webdav.sync")}</span>
        </button>
      </div>

      <div className="am-btn-row">
        <button
          type="button"
          className={`btn btn-sm ${qrMode === "share" ? "btn-primary" : ""}`}
          disabled={!loaded || busy}
          onClick={() => {
            if (qrMode === "share") {
              setQrMode("none");
              return;
            }
            if (!cfg.url.trim()) {
              setNotice({ ok: false, text: t("qr.webdavNeedUrl") });
              return;
            }
            try {
              const uri = formatWebDavInvite({
                url: cfg.url,
                username: cfg.username,
                password: cfg.password,
                remoteFile: cfg.remoteFile,
              });
              setQrUri(uri);
              setQrCopied(false);
              setQrMode("share");
              setNotice(null);
            } catch {
              setNotice({ ok: false, text: t("qr.webdavNeedUrl") });
            }
          }}
        >
          <IconQr size={13} />
          <span>{t("qr.webdavShare")}</span>
        </button>
        <button
          type="button"
          className={`btn btn-sm ${qrMode === "import" ? "btn-primary" : ""}`}
          disabled={!loaded || busy}
          onClick={() => {
            setQrMode((m) => (m === "import" ? "none" : "import"));
            setNotice(null);
          }}
        >
          <span>{t("qr.webdavImport")}</span>
        </button>
      </div>

      {qrMode === "share" && qrUri && (
        <div className="wd-qr-box">
          <div className="sp-qr-box">
            <QrMatrixSvg text={qrUri} size={160} />
          </div>
          <div className="sp-addr mono qr-modal-uri">{qrUri}</div>
          <div className="qr-modal-warn small">{t("qr.webdavWarning")}</div>
          <button
            type="button"
            className="btn btn-sm btn-primary"
            onClick={() => {
              void navigator.clipboard.writeText(qrUri).then(() => setQrCopied(true));
            }}
          >
            {qrCopied ? <IconCheck size={13} /> : <IconCopy size={13} />}
            <span>{t(qrCopied ? "qr.copied" : "qr.copyUri")}</span>
          </button>
        </div>
      )}

      {qrMode === "import" && (
        <div className="nt-import-row">
          <input
            className="sp-input mono"
            type="text"
            value={qrImportText}
            placeholder="airhand://webdav?url=..."
            spellCheck={false}
            onChange={(e) => setQrImportText(e.target.value)}
          />
          <button
            type="button"
            className="btn btn-sm btn-primary"
            disabled={!qrImportText.trim()}
            onClick={() => {
              const parsed = parseAnyInvite(qrImportText);
              if (!parsed || parsed.kind !== "webdav") {
                setNotice({ ok: false, text: t("qr.importInvalid") });
                return;
              }
              patch(
                {
                  url: parsed.url,
                  username: parsed.username ?? cfg.username,
                  password: parsed.password ?? cfg.password,
                  remoteFile: parsed.remoteFile ?? cfg.remoteFile,
                },
                true,
              );
              setQrImportText("");
              setQrMode("none");
              setNotice({ ok: true, text: t("qr.importWebDavOk") });
            }}
          >
            {t("qr.importApply")}
          </button>
        </div>
      )}

      {notice && (
        <div className={`wd-status ${notice.ok ? "ok" : "err"}`} role={notice.ok ? "status" : "alert"}>
          {notice.text}
        </div>
      )}
      {cfg.lastSyncAt > 0 && (
        <div className="am-hint">{t("webdav.lastSync", { time: formatSyncTime(cfg.lastSyncAt) })}</div>
      )}
      <div className="am-hint">{t("webdav.securityHint")}</div>
    </div>
  );
}

// ── Tab 6: 软件更新 ──

const CHANNELS: UpdateChannel[] = ["stable", "prerelease"];

export function UpdateSettingsTab() {
  const t = useT();
  const u = useStore((s) => s.update);
  const updates = api.updates;
  const autoId = useId();
  if (!u?.enabled || !updates) return null;
  const release = "release" in u ? u.release : null;
  const pct = u.state === "downloading" && u.total > 0 ? Math.min(100, Math.floor((u.received * 100) / u.total)) : 0;
  const showRestartHint = u.canInstall && (u.state === "available" || (u.state === "failed" && release));

  return (
    <div className="st-stack">
      <div className="st-card">
        <div className="st-row st-row-col">
          <div className="am-row-line">
            <span className="st-row-label">
              <IconSparkle size={15} />
              <span>
                {t("update.title")} · v{u.current}
              </span>
            </span>
            <UpdateButton u={u} />
          </div>
          <div className={`am-update ${u.state}`} role={u.state === "failed" ? "alert" : undefined}>
            <span>{updateStateText(u)}</span>
            {release?.prerelease && <span className="badge warn">{t("update.prereleaseBadge")}</span>}
            {release && (
              <button type="button" className="am-link" onClick={() => void updates.openPage()}>
                {t("update.notes")}
              </button>
            )}
          </div>
          {u.state === "downloading" && (
            <div className="am-progress" role="progressbar" aria-valuenow={pct} aria-valuemin={0} aria-valuemax={100}>
              <div style={{ width: `${pct}%` }} />
            </div>
          )}
          {showRestartHint && <div className="am-hint">{t("update.restartHint")}</div>}
          {!u.canInstall && release && <div className="am-hint">{t("update.manualHint")}</div>}
        </div>

        <div className="st-row st-row-col">
          <div className="am-row-line">
            <span className="st-row-title">{t("update.channel")}</span>
            <div className="segmented lang-switch" role="group" aria-label={t("update.channel")}>
              {CHANNELS.map((c) => (
                <button
                  key={c}
                  type="button"
                  className={u.channel === c ? "active" : ""}
                  aria-pressed={u.channel === c}
                  onClick={() => void updates.setChannel(c)}
                >
                  {t(`update.channel.${c}` as const)}
                </button>
              ))}
            </div>
          </div>
          <div className="am-hint">{t(`update.channelHint.${u.channel}` as const)}</div>
        </div>

        <div className="st-row" title={t("update.autoHint")}>
          <label className="st-row-main" htmlFor={autoId}>
            <span className="st-row-title">{t("update.auto")}</span>
            <span className="st-row-hint">{t("update.autoHint")}</span>
          </label>
          <input
            id={autoId}
            type="checkbox"
            className="switch"
            checked={u.autoCheck}
            onChange={(e) => void updates.setAutoCheck(e.target.checked)}
          />
        </div>
      </div>
    </div>
  );
}

function updateStateText(u: UpdateStatus): string {
  switch (u.state) {
    case "idle":
      return t("update.idle");
    case "checking":
      return t("update.checking");
    case "upToDate":
      return t("update.upToDate");
    case "available":
      return t("update.available", { version: u.release.version });
    case "downloading": {
      const pct = u.total > 0 ? Math.min(100, Math.floor((u.received * 100) / u.total)) : 0;
      return t("update.downloading", { version: u.release.version, pct });
    }
    case "installing":
      return t("update.installing", { version: u.release.version });
    case "failed": {
      const reason = updateProblemText(u.problem);
      return u.release
        ? t("update.failedInstall", { version: u.release.version, reason })
        : t("update.failedCheck", { reason });
    }
  }
}

function UpdateButton({ u }: { u: UpdateStatus }) {
  const t = useT();
  const updates = api.updates;
  if (!updates || u.state === "downloading" || u.state === "installing") return null;
  const release = "release" in u ? u.release : null;
  const manual = !u.canInstall || (u.state === "failed" && u.problem.kind === "noPermission");
  if (release) {
    const label = manual ? t("update.download") : t(u.state === "failed" ? "update.retry" : "update.install");
    return (
      <button type="button" className="btn btn-sm btn-primary" onClick={() => void updates.install()}>
        {label}
      </button>
    );
  }
  return (
    <button type="button" className="btn btn-sm" disabled={u.state === "checking"} onClick={() => void updates.check()}>
      <IconRefresh size={13} className={u.state === "checking" ? "spin" : undefined} />
      <span>{t("update.check")}</span>
    </button>
  );
}

// ───────────────────────── 服务器状态与管理 ─────────────────────────

/** 标签栏右侧的服务器状态：点击弹出快速切换面板 */
export function ServerIndicator() {
  const t = useT();
  const status = useStore(serverStatus);
  const server = useStore((s) => s.server);
  const app = useStore((s) => s.app);
  const [open, setOpen] = useState(false);

  const close = useCallback(() => {
    setOpen(false);
    focusActive();
  }, []);
  const toggle = useCallback(() => setOpen((o) => !o), []);

  const label = t(`server.${server.state}`);
  if (app?.addressesLocked) {
    return (
      <div
        className={`server-ind ${status} ${server.state === "connecting" ? "trying" : ""}`}
        title={`${t("server.title")} · ${label}`}
        style={{ cursor: "default" }}
      >
        <span className="dot" />
        <span className="server-ind-text">{t(`server.short.${status}`)}</span>
      </div>
    );
  }
  return (
    <div className="menu-anchor">
      <button
        type="button"
        className={`server-ind ${status} ${server.state === "connecting" ? "trying" : ""} ${open ? "on" : ""}`}
        title={`${t("server.title")} · ${label}${app && server.state === "connected" ? ` · ${app.server}` : ""}`}
        aria-expanded={open}
        onClick={toggle}
      >
        <span className="dot" />
        <span className="server-ind-text">{t(`server.short.${status}`)}</span>
        <IconChevron size={12} className="server-ind-chev" />
      </button>
      {open && (
        <Popover className="server-panel" onClose={close}>
          <ServerManager compact onOpenFull={() => (close(), store.openSettings("server"))} />
        </Popover>
      )}
    </div>
  );
}

function ServerManager({ compact, onOpenFull }: { compact: boolean; onOpenFull?: () => void }) {
  const t = useT();
  const status = useStore(serverStatus);
  const server = useStore((s) => s.server);
  const problem = useStore((s) => s.serverProblem);
  const app = useStore((s) => s.app);
  const canEdit = !!(api.saveServers || api.saveServer);
  const [mode, setMode] = useState<"view" | "edit" | "import" | "share">("view");
  const [editingAddr, setEditingAddr] = useState<string | null>(null);
  const [name, setName] = useState("");
  const [addr, setAddr] = useState(app?.server ?? "");
  const [fp, setFp] = useState(app?.serverFp ?? "");
  const [inviteText, setInviteText] = useState("");
  const [shareUri, setShareUri] = useState("");
  const [shareSvg, setShareSvg] = useState("");
  const [copied, setCopied] = useState(false);
  const [saving, setSaving] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  const nameId = useId();
  const addrId = useId();
  const fpId = useId();

  const profiles = app?.servers ?? (app?.server ? [{ name: app.server, addr: app.server, fp: app.serverFp ?? "" }] : []);

  useEffect(() => {
    if (mode === "view" && app) {
      setAddr(app.server);
      setFp(app.serverFp ?? "");
    }
  }, [app, mode]);

  const persistServers = async (nextList: { name: string; addr: string; fp: string }[], nextActive: string) => {
    if (saving) return;
    setSaving(true);
    setErr(null);
    try {
      const next = api.saveServers
        ? await api.saveServers(nextList, nextActive)
        : api.saveServer
          ? await api.saveServer(nextActive, nextList.find((p) => p.addr === nextActive)?.fp ?? "")
          : null;
      if (next) store.setApp(next);
      setEditingAddr(null);
      setMode("view");
    } catch (ex) {
      setErr(problemText(toProblem(ex)));
    } finally {
      setSaving(false);
    }
  };

  const startManualEdit = (target?: { name: string; addr: string; fp: string }) => {
    setEditingAddr(target?.addr ?? null);
    setName(target?.name ?? "");
    setAddr(target?.addr ?? "");
    setFp(target?.fp ?? "");
    setErr(null);
    setMode("edit");
  };

  const openShare = async (target: { name: string; addr: string; fp: string }) => {
    if (!api.formatServerInvite) return;
    setErr(null);
    setCopied(false);
    try {
      const uri = await api.formatServerInvite(target.addr, target.fp, target.name === target.addr ? null : target.name);
      setShareUri(uri);
      const svg = api.renderInviteQrSvg ? await api.renderInviteQrSvg(uri) : "";
      setShareSvg(svg);
      setMode("share");
    } catch (ex) {
      setErr(problemText(toProblem(ex)));
    }
  };

  const submitManual = async (e: FormEvent) => {
    e.preventDefault();
    const cleanAddr = addr.trim();
    if (!cleanAddr) return;
    const item = { name: name.trim() || cleanAddr, addr: cleanAddr, fp: fp.trim() };
    const lowerNew = cleanAddr.toLowerCase();
    const lowerOld = editingAddr?.toLowerCase() ?? null;
    // 修改已有节点时原地更新（哪怕修改了地址也不会留下重复旧节点）
    let replaced = false;
    const nextList: { name: string; addr: string; fp: string }[] = [];
    for (const p of profiles) {
      const pl = p.addr.toLowerCase();
      if (lowerOld && pl === lowerOld) {
        if (!replaced) {
          nextList.push(item);
          replaced = true;
        }
        continue;
      }
      if (pl === lowerNew) {
        if (!replaced) {
          nextList.push(item);
          replaced = true;
        }
        continue;
      }
      nextList.push(p);
    }
    if (!replaced) nextList.push(item);
    await persistServers(nextList, item.addr);
  };

  const submitImport = async (e: FormEvent) => {
    e.preventDefault();
    if (!inviteText.trim() || !api.parseServerInvite) return;
    setErr(null);
    try {
      const parsed = await api.parseServerInvite(inviteText.trim());
      const item = { name: parsed.name || parsed.addr, addr: parsed.addr, fp: parsed.fp };
      const lower = item.addr.toLowerCase();
      const nextList = [...profiles.filter((p) => p.addr.toLowerCase() !== lower), item];
      setInviteText("");
      await persistServers(nextList, item.addr);
    } catch (ex) {
      setErr(problemText(toProblem(ex)));
    }
  };

  const pasteInvite = async () => {
    try {
      const text = await api.localClipboardText();
      if (text.trim()) setInviteText(text.trim());
    } catch (ex) {
      setErr(problemText(toProblem(ex)));
    }
  };

  const copyShareUri = async () => {
    if (!shareUri) return;
    try {
      await navigator.clipboard.writeText(shareUri);
      setCopied(true);
    } catch {
      setCopied(false);
    }
  };

  return (
    <div className={compact ? "sp-wrap" : "st-card st-form-card"}>
      <div className="sp-head">
        <span className={`sp-icon ${status}`}>
          <IconServer size={18} />
        </span>
        <div className="sp-head-text">
          <div className="pop-title">{t("server.title")}</div>
          <div className={`sp-state ${status}`}>
            <span className="dot" />
            {t(`server.${server.state}`)}
          </div>
        </div>
        {compact && onOpenFull && (
          <button type="button" className="chip-btn" style={{ marginLeft: "auto" }} onClick={onOpenFull}>
            {t("server.manageAll")}
          </button>
        )}
      </div>

      {problem && status !== "connected" && mode === "view" && (
        <div className="error-box left" role="alert">
          <IconWarn size={15} />
          <span>
            {problemText(problem)}
            <span className="block sp-retry">{t(server.state === "connecting" ? "server.retrying" : "server.retryLater")}</span>
          </span>
        </div>
      )}

      {mode === "import" && (
        <form className="sp-form" onSubmit={(e) => void submitImport(e)}>
          <div className="am-row-line">
            <span className="am-label">{t("server.importInvite")}</span>
            <button type="button" className="chip-btn" disabled={saving} onClick={() => void pasteInvite()}>
              {t("server.pasteFromClipboard")}
            </button>
          </div>
          <input
            className="sp-input mono"
            type="text"
            value={inviteText}
            onChange={(e) => setInviteText(e.target.value)}
            placeholder={t("server.invitePlaceholder")}
            spellCheck={false}
            autoFocus
            disabled={saving}
          />
          {err && (
            <div className="error-box left" role="alert">
              <IconWarn size={15} />
              <span>{err}</span>
            </div>
          )}
          <div className="sp-actions">
            <button type="button" className="btn btn-sm" disabled={saving} onClick={() => startManualEdit()}>
              {t("server.edit")}
            </button>
            <button type="button" className="btn btn-sm" disabled={saving} onClick={() => setMode("view")}>
              {t("confirm.cancel")}
            </button>
            <button type="submit" className="btn btn-sm btn-primary" disabled={saving || !inviteText.trim()}>
              {t(saving ? "server.saving" : "server.save")}
            </button>
          </div>
        </form>
      )}

      {mode === "edit" && (
        <form className="sp-form" onSubmit={(e) => void submitManual(e)}>
          <label className="sp-input-group" htmlFor={nameId}>
            <span className="am-label">{t("server.name")}</span>
            <input
              id={nameId}
              className="sp-input"
              type="text"
              value={name}
              onChange={(e) => setName(e.target.value)}
              placeholder={t("server.namePlaceholder")}
              disabled={saving}
            />
          </label>
          <label className="sp-input-group" htmlFor={addrId}>
            <span className="am-label">{t("server.address")}</span>
            <input
              id={addrId}
              className="sp-input mono"
              type="text"
              value={addr}
              onChange={(e) => setAddr(e.target.value)}
              placeholder={t("server.addressPlaceholder")}
              spellCheck={false}
              autoFocus
              disabled={saving}
            />
          </label>
          <label className="sp-input-group" htmlFor={fpId}>
            <span className="am-label">{t("server.fingerprint")}</span>
            <input
              id={fpId}
              className="sp-input mono"
              type="text"
              value={fp}
              onChange={(e) => setFp(e.target.value)}
              placeholder={t("server.fingerprintPlaceholder")}
              spellCheck={false}
              disabled={saving}
            />
          </label>
          {err && (
            <div className="error-box left" role="alert">
              <IconWarn size={15} />
              <span>{err}</span>
            </div>
          )}
          <div className="sp-actions">
            <button
              type="button"
              className="btn btn-sm"
              disabled={saving}
              onClick={() => {
                setEditingAddr(null);
                setMode("view");
              }}
            >
              {t("confirm.cancel")}
            </button>
            <button type="submit" className="btn btn-sm btn-primary" disabled={saving || !addr.trim()}>
              {t(saving ? "server.saving" : "server.save")}
            </button>
          </div>
        </form>
      )}

      {mode === "share" && (
        <div className="sp-form">
          {shareSvg && <div className="sp-qr-box" dangerouslySetInnerHTML={{ __html: shareSvg }} />}
          <div className="sp-addr mono">{shareUri}</div>
          <p className="sp-hint">{t("server.shareHint")}</p>
          <div className="sp-actions">
            <button type="button" className="btn btn-sm" onClick={() => setMode("view")}>
              {t("confirm.cancel")}
            </button>
            <button type="button" className="btn btn-sm btn-primary" onClick={() => void copyShareUri()}>
              {t(copied ? "server.copiedInvite" : "server.copyInvite")}
            </button>
          </div>
        </div>
      )}

      {mode === "view" && app && (
        <div className="sp-field">
          <div className="am-row-line">
            <span className="am-label">{t("server.profiles")}</span>
            <div className="sp-field-tools">
              {!app.pinned && app.configured !== false && (
                <span className="badge warn" title={t("server.unpinnedHint")}>
                  {t("server.unpinned")}
                </span>
              )}
              {canEdit && (
                <button
                  type="button"
                  className="btn btn-sm btn-primary"
                  onClick={() => {
                    setErr(null);
                    setMode("import");
                  }}
                >
                  {t("server.add")}
                </button>
              )}
            </div>
          </div>

          <div className="sp-profile-list">
            {profiles.map((p) => {
              const isActive = p.addr === (app.activeServer || app.server);
              return (
                <div key={p.addr} className={`sp-profile-item ${isActive ? "active" : ""}`}>
                  <button
                    type="button"
                    className="sp-profile-main"
                    disabled={saving || isActive}
                    onClick={() => void persistServers(profiles, p.addr)}
                  >
                    <span className="sp-profile-name">
                      {p.name || p.addr}
                      {isActive && <span className="badge good sp-active-badge">{t("server.active")}</span>}
                    </span>
                    <span className="sp-profile-addr mono">{p.addr}</span>
                  </button>
                  <div className="sp-profile-actions">
                    {api.formatServerInvite && (
                      <button type="button" className="chip-btn" onClick={() => void openShare(p)}>
                        {t("server.share")}
                      </button>
                    )}
                    {canEdit && (
                      <button type="button" className="chip-btn" onClick={() => startManualEdit(p)}>
                        {t("server.edit")}
                      </button>
                    )}
                    {canEdit && profiles.length > 1 && (
                      <button
                        type="button"
                        className="chip-btn"
                        disabled={saving}
                        onClick={() => {
                          const rest = profiles.filter((x) => x.addr !== p.addr);
                          const nextActive = isActive ? (rest[0]?.addr ?? "") : (app.activeServer || app.server);
                          void persistServers(rest, nextActive);
                        }}
                      >
                        {t("server.delete")}
                      </button>
                    )}
                  </div>
                </div>
              );
            })}
          </div>
          {err && (
            <div className="error-box left" role="alert">
              <IconWarn size={15} />
              <span>{err}</span>
            </div>
          )}
        </div>
      )}

      {mode === "view" && <p className="sp-hint">{t("server.hint")}</p>}
    </div>
  );
}
