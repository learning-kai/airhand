// 桌面端左侧边栏多页工作台（全页面统一采用「设置中心」规整架构）：
// - 所有主页面统一共享 PageShell 头部与容器规范；
// - 远程控制：左右双卡片铺满整页，无底部最近连接，最小化留白；
// - 设备列表：设置中心风格的一行一行分组列表（st-card + st-row）；
// - 文件快传：主界面专注拖拽/选文件/发文字/发剪贴板与一行行记录，扫码配对与快传设置均通过顶部独立入口按需呼出。
import { useState, type ReactNode } from "react";
import { openSession } from "../lib/actions";
import { api, type SavedDevice } from "../lib/api";
import { bestCodec } from "../lib/codec";
import { deviceTitle } from "../lib/devices";
import { useT } from "../lib/i18n";
import { OS } from "../lib/platform";
import { presetSettings } from "../lib/presets";
import { formatDeviceInvite } from "../lib/qrInvite";
import { serverStatus, store, useStore, type NavPage, type SettingsSection } from "../lib/store";
import { resolveTheme } from "../lib/theme";
import {
  DropSettingsTab,
  GeneralSettingsTab,
  HostSettingsTab,
  ServerSettingsTab,
  SyncSettingsTab,
  UpdateSettingsTab,
} from "./AppMenu";
import { ConnectView, MyDevices } from "./ConnectView";
import { EmbeddedDropPanel } from "./ScanDropWindow";
import {
  IconBolt,
  IconCloud,
  IconDrop,
  IconGrid,
  IconQr,
  IconServer,
  IconMoon,
  IconSettings,
  IconShield,
} from "./Icons";
import { Logo } from "./Logo";

interface NavItem {
  id: NavPage;
  label: string;
  icon: ReactNode;
  badge?: string | number | null;
  dot?: boolean;
  show: boolean;
}

export function DesktopWorkspace() {
  const t = useT();
  const navPage = useStore((s) => s.navPage);
  const app = useStore((s) => s.app);
  const account = useStore((s) => s.account);
  const tray = useStore((s) => s.tray);
  const rawDevices = useStore((s) => s.devices);
  const selfCode = tray?.hostCode != null ? String(tray.hostCode).padStart(6, "0") : null;
  const devices = selfCode ? rawDevices.filter((d) => d.code !== selfCode) : rawDevices;
  const update = useStore((s) => s.update);
  const status = useStore(serverStatus);
  const themeMode = useStore((s) => s.themeMode);
  const resolvedTheme = resolveTheme(themeMode);
  const web = api.kind === "web";

  const hasDrop = !web && !!api.scandrop;
  const hasUpdateBadge = !!(update?.enabled && update.state === "available");

  const rawItems: NavItem[] = [
    {
      id: "remote",
      label: t("nav.remote"),
      icon: <IconBolt size={17} />,
      badge: tray && tray.controllerCount > 0 ? tray.controllerCount : null,
      show: true,
    },
    {
      id: "devices",
      label: t("nav.devices"),
      icon: <IconGrid size={17} />,
      badge: devices.length > 0 ? devices.length : null,
      show: true,
    },
    {
      id: "drop",
      label: t("nav.drop"),
      icon: <IconDrop size={17} />,
      show: hasDrop,
    },
    {
      id: "settings",
      label: t("settings.title"),
      icon: <IconSettings size={17} />,
      dot: hasUpdateBadge,
      show: true,
    },
  ];
  const navItems = rawItems.filter((x) => x.show);
  const activePage: NavPage = navItems.some((x) => x.id === navPage) ? navPage : "remote";

  const versionKey = web ? "menu.versionWeb" : OS === "win" ? "menu.versionBoth" : "menu.version";

  return (
    <div className="ws-shell">
      <aside className="ws-sidebar" aria-label="Workspace navigation">
        <div
          className="ws-brand"
          data-tauri-drag-region
          onMouseDown={(e) => {
            if (e.button !== 0 || !api.frame) return;
            if (e.detail === 2) void api.frame.toggleMaximize();
            else void api.frame.startDragging?.();
          }}
        >
          <Logo size={28} />
          <div className="ws-brand-meta" data-tauri-drag-region>
            <div className="ws-brand-name" data-tauri-drag-region>Airhand</div>
            <div className="ws-brand-ver" data-tauri-drag-region>{t(versionKey, { version: app?.version ?? "—" })}</div>
          </div>
        </div>

        <nav className="ws-nav-group" aria-label={t("nav.sectionMain")}>
          {navItems.map((item) => (
            <button
              key={item.id}
              type="button"
              className={`ws-nav-item ${activePage === item.id ? "active" : ""}`}
              aria-current={activePage === item.id ? "page" : undefined}
              onClick={() => store.setNavPage(item.id)}
            >
              <span className="ws-nav-icon">{item.icon}</span>
              <span className="ws-nav-label">{item.label}</span>
              {item.badge != null && <span className="ws-nav-count">{item.badge}</span>}
              {item.dot && <span className="st-nav-dot" />}
            </button>
          ))}
        </nav>

        <div className="ws-sidebar-foot">
          <button
            type="button"
            className="ws-theme-btn"
            onClick={() => store.setThemeMode(resolvedTheme === "light" ? "dark" : "light")}
            title={resolvedTheme === "light" ? "Carbon Dark" : "Ceramic Daylight"}
          >
            <IconMoon size={13} />
            <span>{resolvedTheme === "light" ? "深色 · Carbon" : "浅色 · Ceramic"}</span>
          </button>
          {account?.enabled && account.loggedIn && (
            <button
              type="button"
              className="ws-status-card connected"
              style={{ marginBottom: 8 }}
              onClick={() => store.openSettings("sync")}
              title={t("settings.tab.account")}
            >
              <IconShield size={14} />
              <div className="ws-status-text">
                <div className="ws-status-line">{t("settings.tab.account")}</div>
                <div className="ws-status-sub mono ellipsis">
                  {account.phone.replace(/^(\+86)(\d{3})\d{4}(\d{4})$/, "$1 $2****$3")}
                </div>
              </div>
            </button>
          )}
          {app?.addressesLocked ? (
            <div className={`ws-status-card ${status}`} style={{ cursor: "default" }} title={t(`server.short.${status}`)}>
              <span className={`dot ${status === "connected" ? "live" : status === "connecting" ? "connecting" : "closed"}`} />
              <div className="ws-status-text">
                <div className="ws-status-line">{t(`server.short.${status}`)}</div>
              </div>
            </div>
          ) : (
            <button
              type="button"
              className={`ws-status-card ${status}`}
              onClick={() => store.openSettings("server")}
              title={app?.server || t("server.title")}
            >
              <span className={`dot ${status === "connected" ? "live" : status === "connecting" ? "connecting" : "closed"}`} />
              <div className="ws-status-text">
                <div className="ws-status-line">{t(`server.short.${status}`)}</div>
                <div className="ws-status-sub mono ellipsis">{app?.server || t("server.unconfigured")}</div>
              </div>
            </button>
          )}
        </div>
      </aside>

      <div className="ws-stage">
        {activePage === "remote" && <RemotePage />}
        {activePage === "devices" && <DevicesPage />}
        {activePage === "drop" && <DropPage />}
        {activePage === "settings" && <SettingsPage />}
      </div>
    </div>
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
  const devicesCount = useStore((s) => s.devices.length);
  return (
    <PageShell
      title={t("nav.remote")}
      subtitle={t("nav.remoteSub")}
      fillViewport
      actions={
        devicesCount > 0 ? (
          <button type="button" className="btn btn-sm" onClick={() => store.setNavPage("devices")}>
            <IconGrid size={14} />
            <span>{t("nav.viewAllDevices", { count: devicesCount })}</span>
          </button>
        ) : undefined
      }
    >
      <ConnectView />
    </PageShell>
  );
}

function DevicesPage() {
  const t = useT();
  const app = useStore((s) => s.app);
  const draft = useStore((s) => s.draft);
  const server = useStore((s) => s.server);
  const decoders = useStore((s) => s.decoders);

  const online = server.state === "connected";
  const busy = draft?.busy ?? false;
  const preset = draft?.preset ?? "balanced";
  const codec = bestCodec(decoders);

  const openDevice = (d: SavedDevice) => void openSession(d.code, d.quality ?? presetSettings(preset, codec));
  const openDeviceViewOnly = (d: SavedDevice) =>
    void openSession(d.code, d.quality ?? presetSettings(preset, codec), { viewOnly: true });

  const shareDevice = (d: SavedDevice) => {
    try {
      const locked = !!app?.addressesLocked;
      const uri = formatDeviceInvite({
        code: d.code,
        name: deviceTitle(d),
        server: locked ? null : app?.activeServer || app?.server || null,
        fp: locked ? null : app?.serverFp || null,
      });
      store.openQrModal({
        title: t("qr.deviceTitle", { name: deviceTitle(d) }),
        subtitle: t("qr.deviceSubtitle"),
        uri,
      });
    } catch {
      // ignore invalid code
    }
  };

  return (
    <PageShell
      title={t("nav.devices")}
      subtitle={t("nav.devicesSub")}
      actions={
        <button type="button" className="btn btn-sm btn-primary" onClick={() => store.setNavPage("remote")}>
          <IconBolt size={14} />
          <span>{t("nav.remote")}</span>
        </button>
      }
    >
      <MyDevices onOpen={openDevice} onViewOnly={openDeviceViewOnly} onShare={shareDevice} disabled={busy || !online} />
    </PageShell>
  );
}

type DropSubView = "transfer" | "pair" | "settings";

function DropPage() {
  const t = useT();
  const [subView, setSubView] = useState<DropSubView>("transfer");

  return (
    <PageShell
      title={t("nav.drop")}
      subtitle={t("nav.dropSub")}
      subnav={
        <div className="ws-subtabs" role="tablist" aria-label={t("nav.drop")}>
          <button
            type="button"
            role="tab"
            aria-selected={subView === "transfer"}
            className={`ws-subtab ${subView === "transfer" ? "active" : ""}`}
            onClick={() => setSubView("transfer")}
          >
            <IconDrop size={14} />
            <span>{t("sd.tabTransfer")}</span>
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={subView === "pair"}
            className={`ws-subtab ${subView === "pair" ? "active" : ""}`}
            onClick={() => setSubView("pair")}
          >
            <IconQr size={14} />
            <span>{t("sd.tabPair")}</span>
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={subView === "settings"}
            className={`ws-subtab ${subView === "settings" ? "active" : ""}`}
            onClick={() => setSubView("settings")}
          >
            <IconSettings size={14} />
            <span>{t("drop.inlineSettings")}</span>
          </button>
        </div>
      }
      actions={
        api.scandrop ? (
          <button
            type="button"
            className="btn btn-sm btn-primary"
            onClick={() => void api.scandrop?.openWindow().catch(() => {})}
          >
            <IconDrop size={14} />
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
  const hasServer = !!app && !app.addressesLocked;
  const hasSync = !web && !!(api.webdav || accountMode || (!app?.addressesLocked && api.shareConfig));
  const hasUpdateBadge = !!(update?.enabled && update.state === "available");

  const rawTabs: SubTabItem[] = [
    { id: "general", label: t("settings.tab.general"), icon: <IconSettings size={14} />, dot: hasUpdateBadge, show: true },
    { id: "host", label: t("settings.tab.host"), icon: <IconShield size={14} />, show: hasHost },
    { id: "server", label: t("settings.tab.server"), icon: <IconServer size={14} />, show: hasServer },
    {
      id: "sync",
      label: accountMode ? t("settings.tab.account") : t("settings.tab.sync"),
      icon: accountMode ? <IconShield size={14} /> : <IconCloud size={14} />,
      show: hasSync,
    },
  ];
  const tabs = rawTabs.filter((x) => x.show);
  const activeSection: SettingsSection = tabs.some((x) => x.id === section) ? section : "general";

  return (
    <PageShell
      title={t("settings.title")}
      subtitle={accountMode ? t("nav.settingsSubPrivate") : t("nav.settingsSub")}
      subnav={
        tabs.length > 1 ? (
          <div className="ws-subtabs" role="tablist" aria-label={t("settings.title")}>
            {tabs.map((tab) => (
              <button
                key={tab.id}
                type="button"
                role="tab"
                aria-selected={activeSection === tab.id}
                className={`ws-subtab ${activeSection === tab.id ? "active" : ""}`}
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
      {activeSection === "general" && (
        <div className="st-stack">
          {update?.enabled && api.updates && (
            <section className="st-section">
              <div className="st-section-title">{t("settings.tab.updates")}</div>
              <UpdateSettingsTab />
            </section>
          )}
          <GeneralSettingsTab onClose={() => store.setNavPage("remote")} />
        </div>
      )}
      {activeSection === "host" && <HostSettingsTab />}
      {activeSection === "server" && <ServerSettingsTab />}
      {activeSection === "sync" && <SyncSettingsTab />}
    </PageShell>
  );
}
