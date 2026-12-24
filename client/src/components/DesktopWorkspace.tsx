// Airhand Client Studio — 桌面端主工作台（1:1 复刻 airhand_client_studio.html 左侧 224px 导航栏与主舞台布局）
import { useState, type ReactNode } from "react";
import { api } from "../lib/api";
import { bestCodec } from "../lib/codec";
import { CODEC_LABEL, DEFAULT_PRESET } from "../lib/presets";
import { useT, type MsgKey } from "../lib/i18n";
import {
  SETTINGS_SCENARIOS,
  detectActiveScenario,
  searchSettings,
  type SettingsScenarioSpec,
  type SettingsSearchEntry,
} from "../lib/settingsSearch";
import { store, useStore, type NavPage, type SettingsSection } from "../lib/store";
import {
  DropSettingsTab,
  GeneralSettingsTab,
  HostSettingsTab,
  ServerSettingsTab,
  SyncSettingsTab,
  UpdateSettingsTab,
} from "./AppMenu";
import { ConnectView } from "./ConnectView";
import { IosScreenShare } from "./IosScreenShare";
import { EmbeddedDropPanel } from "./ScanDropWindow";
import { SshDevicesSection, SshQuickConnectPanel } from "./SshWorkspace";
import { StudioWorkbench } from "./StudioWorkbench";
import { IOS } from "../lib/ios";
import { useSshStore } from "../lib/sshClient";
import {
  IconBolt,
  IconCloud,
  IconDrop,
  IconGlobe,
  IconMonitor,
  IconQr,
  IconServer,
  IconSettings,
  IconShield,
  IconTerminal,
} from "./Icons";

interface SideNavItem {
  id: string;
  label: string;
  icon: ReactNode;
  badge?: string | number | null;
  dot?: boolean;
  active: boolean;
  show: boolean;
  onClick: () => void;
}

export function DesktopWorkspace() {
  const t = useT();
  const navPage = useStore((s) => s.navPage);
  const settingsSection = useStore((s) => s.settingsSection);
  const app = useStore((s) => s.app);
  const account = useStore((s) => s.account);
  const tray = useStore((s) => s.tray);
  const sessions = useStore((s) => s.sessions);
  const decoders = useStore((s) => s.decoders);
  const update = useStore((s) => s.update);
  const dropOfferBadge = useStore((s) => s.dropOfferBadge);
  const iosShareActive = useStore((s) => s.iosShareActive);
  const sshHostsCount = useSshStore((s) => s.hosts.length);
  const sshUnread = useSshStore((s) => s.tabs.some((tab) => tab.unread));
  const web = api.kind === "web";

  const hasDrop = !web && !!api.scandrop;
  const hasSsh = !web;
  const accountMode = !!(app?.authRequired || account?.enabled);
  const serverManaged = !!(app?.addressesLocked || (account?.enabled && account.loggedIn));
  const hasServer = !!app && !serverManaged;
  const hasHost = !web && !!tray && (tray.showsHost || tray.serviceMode);
  const hasSync = !web && !!(api.webdav || accountMode || (!app?.addressesLocked && api.shareConfig));
  const hasUpdateBadge = !!(update?.enabled && update.state === "available");

  const activePage: NavPage =
    (navPage === "drop" && !hasDrop) || (navPage === "ssh" && !hasSsh) || (navPage === "share" && !IOS)
      ? "devices"
      : navPage;

  const sideItems: SideNavItem[] = [
    {
      id: "devices",
      label: t("nav.devices"),
      icon: <IconMonitor size={15} />,
      active: activePage === "devices",
      show: true,
      onClick: () => store.setNavPage("devices"),
    },
    {
      id: "remote",
      label: t("nav.remote"),
      icon: <IconBolt size={15} />,
      badge: sessions.length > 0 ? sessions.length : null,
      active: activePage === "remote",
      show: true,
      onClick: () => {
        if (sessions.length > 0) store.setView(sessions[0].id);
        else store.setNavPage("remote");
      },
    },
    {
      id: "ssh",
      label: "SSH 终端",
      icon: <IconTerminal size={15} />,
      badge: sshHostsCount > 0 ? sshHostsCount : null,
      dot: sshUnread,
      active: activePage === "ssh",
      show: hasSsh,
      onClick: () => store.setNavPage("ssh"),
    },
    {
      id: "drop",
      label: t("nav.drop"),
      icon: <IconDrop size={15} />,
      dot: dropOfferBadge,
      active: activePage === "drop",
      show: hasDrop,
      onClick: () => store.setNavPage("drop"),
    },
    {
      id: "share",
      label: t("nav.share"),
      icon: <IconMonitor size={15} />,
      dot: iosShareActive,
      active: activePage === "share",
      show: IOS,
      onClick: () => store.setNavPage("share"),
    },
    {
      id: "servers",
      label: t("nav.servers"),
      icon: <IconServer size={15} />,
      active: activePage === "settings" && settingsSection === "server",
      show: hasServer,
      onClick: () => store.openSettings("server"),
    },
    {
      id: "security",
      label: t("nav.security"),
      icon: <IconShield size={15} />,
      active: activePage === "settings" && settingsSection === "host",
      show: hasHost,
      onClick: () => store.openSettings("host"),
    },
    {
      id: "account",
      label: t(accountMode ? "nav.account" : "nav.sync"),
      icon: <IconGlobe size={15} />,
      active: activePage === "settings" && settingsSection === "sync",
      show: hasSync,
      onClick: () => store.openSettings("sync"),
    },
    {
      id: "general",
      label: t("nav.general"),
      icon: <IconSettings size={15} />,
      dot: hasUpdateBadge,
      active: activePage === "settings" && settingsSection === "general",
      show: true,
      onClick: () => store.openSettings("general"),
    },
  ].filter((x) => x.show);

  const codec = bestCodec(decoders);
  const accountLabel =
    account?.enabled && account.loggedIn
      ? account.phone.replace(/^(\+86)(\d{3})\d{4}(\d{4})$/, "$1 $2****$3")
      : app?.hostname || "Airhand Workstation";

  return (
    <div className="desk-body">
      <aside className="desk-side" aria-label="Workspace navigation">
        <nav className="studio-col" style={{ gap: 2 }} aria-label={t("nav.sectionMain")}>
          {sideItems.map((item) => (
            <button
              key={item.id}
              type="button"
              className={`desk-nav-btn ${item.active ? "active" : ""}`}
              aria-current={item.active ? "page" : undefined}
              onClick={item.onClick}
            >
              <span className="studio-row" style={{ gap: 8, minWidth: 0 }}>
                {item.icon}
                <span className="truncate">{item.label}</span>
              </span>
              {item.badge != null && <span className="studio-pill pill-p2p">{item.badge}</span>}
              {item.dot && <span className="st-nav-dot" />}
            </button>
          ))}
        </nav>

        <div className="studio-card-subtle studio-col" style={{ gap: 3 }}>
          <div className="mono studio-xs fw-600 truncate">{accountLabel}</div>
          <div className="studio-xs studio-t3 truncate">
            {CODEC_LABEL[codec]} · v{app?.version ?? "—"}
          </div>
        </div>
      </aside>

      <div className="ws-stage">
        {activePage === "devices" && <StudioWorkbench />}
        {activePage === "remote" && <RemotePage />}
        {activePage === "ssh" && <SshPage />}
        {activePage === "drop" && <DropPage />}
        {activePage === "share" && <IosScreenShare />}
        {activePage === "settings" && <SettingsPage />}
      </div>
    </div>
  );
}

function SshPage() {
  const [search, setSearch] = useState("");
  return (
    <PageShell
      title="SSH 终端与主机管理"
      subtitle="纯 Rust 原生 SSH / SFTP 与 Tailscale 主机扫描，支持多标签浮动终端坞"
      actions={
        <input
          type="search"
          className="studio-input"
          style={{ width: 220 }}
          value={search}
          onChange={(e) => setSearch(e.target.value)}
          placeholder="搜索 SSH 主机 / 地址 / 分组..."
        />
      }
    >
      <div className="studio-col" style={{ gap: 16 }}>
        <SshQuickConnectPanel />
        <SshDevicesSection searchQuery={search} />
      </div>
    </PageShell>
  );
}

function PageShell({
  title,
  subtitle,
  actions,
  subnav,
  fillViewport = false,
  children,
}: {
  title: string;
  subtitle?: string;
  actions?: ReactNode;
  subnav?: ReactNode;
  fillViewport?: boolean;
  children: ReactNode;
}) {
  return (
    <div className={`ws-page ${fillViewport ? "ws-page-fill" : ""}`}>
      <div className={`ws-page-inner ${fillViewport ? "ws-page-inner-fill" : ""}`}>
        <header className="ws-page-head">
          <div className="ws-page-head-text">
            <h1>{title}</h1>
            {subtitle && <p className="muted small">{subtitle}</p>}
          </div>
          {actions && <div className="ws-page-actions">{actions}</div>}
        </header>
        {subnav}
        {children}
      </div>
    </div>
  );
}

function RemotePage() {
  const t = useT();
  return (
    <PageShell
      title="远程控屏与直连"
      subtitle={t("nav.remoteSub")}
      fillViewport
      actions={
        <button type="button" className="studio-btn studio-btn-sm" onClick={() => store.setNavPage("devices")}>
          <IconMonitor size={13} />
          <span>返回设备工作台</span>
        </button>
      }
    >
      <ConnectView scanRequest={0} />
    </PageShell>
  );
}

type DropSubView = "transfer" | "pair" | "settings";

function DropPage() {
  const t = useT();
  const [subView, setSubView] = useState<DropSubView>("transfer");

  return (
    <PageShell
      title="快传与剪贴板"
      subtitle={t("nav.dropSub")}
      subnav={
        <div className="studio-seg" role="tablist" aria-label={t("nav.drop")}>
          <button
            type="button"
            role="tab"
            aria-selected={subView === "transfer"}
            className={`studio-seg-btn ${subView === "transfer" ? "active" : ""}`}
            onClick={() => setSubView("transfer")}
          >
            <IconDrop size={13} />
            <span>{t("sd.tabTransfer")}</span>
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={subView === "pair"}
            className={`studio-seg-btn ${subView === "pair" ? "active" : ""}`}
            onClick={() => setSubView("pair")}
          >
            <IconQr size={13} />
            <span>{t("sd.tabPair")}</span>
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={subView === "settings"}
            className={`studio-seg-btn ${subView === "settings" ? "active" : ""}`}
            onClick={() => setSubView("settings")}
          >
            <IconSettings size={13} />
            <span>{t("drop.inlineSettings")}</span>
          </button>
        </div>
      }
      actions={
        api.scandrop ? (
          <button
            type="button"
            className="studio-btn studio-btn-primary studio-btn-sm"
            onClick={() => void api.scandrop?.openWindow().catch(() => {})}
          >
            <IconDrop size={13} />
            <span>{t("nav.openDropFloat")}</span>
          </button>
        ) : undefined
      }
    >
      {subView === "settings" ? (
        <DropSettingsTab compactHeader />
      ) : (
        <EmbeddedDropPanel mode={subView} onSwitchMode={(m) => setSubView(m)} />
      )}
    </PageShell>
  );
}

interface SubTabItem {
  id: SettingsSection;
  label: string;
  icon: ReactNode;
  dot?: boolean;
  show: boolean;
}

function SettingsPage() {
  const t = useT();
  const section = useStore((s) => s.settingsSection);
  const app = useStore((s) => s.app);
  const account = useStore((s) => s.account);
  const tray = useStore((s) => s.tray);
  const update = useStore((s) => s.update);
  const web = api.kind === "web";
  const accountMode = !!(app?.authRequired || account?.enabled);

  const hasHost = !web && !!tray && (tray.showsHost || tray.serviceMode);
  const serverManaged = !!(app?.addressesLocked || (account?.enabled && account.loggedIn));
  const hasServer = !!app && !serverManaged;
  const hasSync = !web && !!(api.webdav || accountMode || (!app?.addressesLocked && api.shareConfig));
  const hasUpdateBadge = !!(update?.enabled && update.state === "available");

  const rawTabs: SubTabItem[] = [
    { id: "general", label: t("settings.tab.general"), icon: <IconSettings size={13} />, dot: hasUpdateBadge, show: true },
    { id: "host", label: t("settings.tab.host"), icon: <IconShield size={13} />, show: hasHost },
    { id: "server", label: t("settings.tab.server"), icon: <IconServer size={13} />, show: hasServer },
    {
      id: "sync",
      label: accountMode ? t("settings.tab.account") : t("settings.tab.sync"),
      icon: accountMode ? <IconShield size={13} /> : <IconCloud size={13} />,
      show: hasSync,
    },
  ];
  const tabs = rawTabs.filter((x) => x.show);
  const activeSection: SettingsSection = tabs.some((x) => x.id === section) ? section : "general";

  const [query, setQuery] = useState("");
  const [scenarioNotice, setScenarioNotice] = useState<string | null>(null);
  const draftPreset = useStore((s) => s.draft?.preset ?? DEFAULT_PRESET);
  const autoClipboardSync = useStore((s) => s.autoClipboardSync);
  const devicePreview = useStore((s) => s.devicePreview);

  const activeScenario = detectActiveScenario({
    preset: draftPreset,
    autoClipboardSync,
    lockOnEnd: tray?.lockOnEnd ?? null,
    preventSleep: tray?.preventSleep ?? null,
  });

  const applyScenario = (sc: SettingsScenarioSpec) => {
    store.patchDraft({ preset: sc.preset });
    store.setAutoClipboardSync(sc.autoClipboardSync);
    if (tray && api.tray) {
      if (tray.lockOnEnd !== null && tray.lockOnEnd !== sc.lockOnEnd) void api.tray.action("lock_on_end");
      if (tray.preventSleep !== null && tray.preventSleep !== sc.preventSleep) void api.tray.action("prevent_sleep");
    }
    const name = t(`settings.scenario.${sc.id}` as MsgKey);
    setScenarioNotice(t("settings.scenarioApplied", { name }));
    window.setTimeout(() => setScenarioNotice(null), 3200);
  };

  const searchHits = searchSettings(
    query,
    {
      isDesktop: !web,
      hasHost,
      hasServer,
      hasSync,
    },
    (k) => t(k as MsgKey),
  );

  const toggleStateFor = (entry: SettingsSearchEntry): { checked: boolean; toggle: () => void } | null => {
    switch (entry.action) {
      case "toggle_device_preview":
        return { checked: devicePreview, toggle: () => store.setDevicePreview(!devicePreview) };
      case "toggle_clipboard":
        return { checked: autoClipboardSync, toggle: () => store.setAutoClipboardSync(!autoClipboardSync) };
      case "toggle_autostart":
        return tray && tray.autostart !== null
          ? { checked: tray.autostart, toggle: () => void api.tray?.action("autostart") }
          : null;
      case "toggle_lock_on_end":
        return tray && tray.lockOnEnd !== null
          ? { checked: tray.lockOnEnd, toggle: () => void api.tray?.action("lock_on_end") }
          : null;
      case "toggle_prevent_sleep":
        return tray && tray.preventSleep !== null
          ? { checked: tray.preventSleep, toggle: () => void api.tray?.action("prevent_sleep") }
          : null;
      default:
        return null;
    }
  };

  return (
    <PageShell
      title={t("settings.title")}
      subtitle={accountMode ? t("nav.settingsSubPrivate") : t("nav.settingsSub")}
      subnav={
        tabs.length > 1 ? (
          <div className="studio-seg" role="tablist" aria-label={t("settings.title")}>
            {tabs.map((tab) => (
              <button
                key={tab.id}
                type="button"
                role="tab"
                aria-selected={activeSection === tab.id}
                className={`studio-seg-btn ${activeSection === tab.id ? "active" : ""}`}
                onClick={() => store.setSettingsSection(tab.id)}
              >
                {tab.icon}
                <span>{tab.label}</span>
                {tab.dot && <span className="st-nav-dot" />}
              </button>
            ))}
          </div>
        ) : undefined
      }
    >
      {/* 全局设置秒搜栏 + 一键场景推荐卡片 */}
      <div className="st-stack" style={{ marginBottom: 14, gap: 10 }}>
        <div className="studio-row" style={{ gap: 8 }}>
          <input
            type="search"
            className="studio-input"
            style={{ flex: 1 }}
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            onKeyDown={(e) => e.key === "Escape" && setQuery("")}
            placeholder={t("settings.searchPlaceholder")}
            aria-label={t("settings.searchPlaceholder")}
          />
          {query && (
            <button type="button" className="studio-btn studio-btn-xs" onClick={() => setQuery("")}>
              {t("confirm.cancel")}
            </button>
          )}
        </div>

        {query.trim() ? (
          <div className="st-card">
            {searchHits.length === 0 ? (
              <div className="st-row">
                <span className="muted small">{t("settings.searchEmpty")}</span>
              </div>
            ) : (
              searchHits.map((entry) => {
                const sw = toggleStateFor(entry);
                return (
                  <div key={entry.id} className="st-row">
                    <div className="st-row-main">
                      <span className="st-row-title">{t(entry.titleKey as MsgKey)}</span>
                      <span className="st-row-hint">{t(entry.descKey as MsgKey)}</span>
                    </div>
                    <div className="studio-row" style={{ gap: 8 }}>
                      {sw && (
                        <input
                          type="checkbox"
                          className="switch"
                          checked={sw.checked}
                          onChange={sw.toggle}
                          aria-label={t(entry.titleKey as MsgKey)}
                        />
                      )}
                      <button
                        type="button"
                        className="studio-btn studio-btn-xs"
                        onClick={() => {
                          store.setSettingsSection(entry.section);
                          setQuery("");
                        }}
                      >
                        {t("settings.searchJump")}
                      </button>
                    </div>
                  </div>
                );
              })
            )}
          </div>
        ) : activeSection === "general" ? (
          <div className="studio-row" style={{ flexWrap: "wrap", gap: 6, alignItems: "center" }}>
            <span className="studio-xs studio-t3" style={{ marginRight: 2 }}>
              {t("settings.scenarioTitle")}：
            </span>
            {SETTINGS_SCENARIOS.map((sc) => {
              const isActive = activeScenario === sc.id;
              return (
                <button
                  key={sc.id}
                  type="button"
                  className={`studio-btn studio-btn-xs ${isActive ? "studio-btn-primary" : ""}`}
                  title={t(`settings.scenario.${sc.id}.desc` as MsgKey)}
                  onClick={() => applyScenario(sc)}
                >
                  {t(`settings.scenario.${sc.id}` as MsgKey)}
                </button>
              );
            })}
            {scenarioNotice && (
              <span className="studio-xs" style={{ color: "var(--studio-p2p)", marginLeft: 4 }}>
                {scenarioNotice}
              </span>
            )}
          </div>
        ) : null}
      </div>

      {activeSection === "general" && (
        <div className="st-stack">
          {hasUpdateBadge && update?.enabled && api.updates && (
            <section className="st-section">
              <div className="st-section-title">{t("settings.tab.updates")}</div>
              <UpdateSettingsTab />
            </section>
          )}
          <GeneralSettingsTab onClose={() => store.setNavPage("devices")} />
          {!hasUpdateBadge && update?.enabled && api.updates && (
            <section className="st-section">
              <div className="st-section-title">{t("settings.tab.updates")}</div>
              <UpdateSettingsTab />
            </section>
          )}
        </div>
      )}
      {activeSection === "host" && <HostSettingsTab />}
      {activeSection === "server" && <ServerSettingsTab />}
      {activeSection === "sync" && <SyncSettingsTab />}
    </PageShell>
  );
}
