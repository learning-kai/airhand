// 桌面端设备列表右侧常驻检查器（Master-Detail Inspector）：柔和云雾风，集中展示大预览、2×2 快捷工具与 2×2 电源控制
import { fmtCode, nativeMonitorSpec, openSession } from "../lib/actions";
import { api, type PowerAction, type SavedDevice } from "../lib/api";
import { bestCodec } from "../lib/codec";
import { enqueueDevicePreview, useDevicePreview } from "../lib/devicePreview";
import { deviceOs as osKey, deviceTitle, isSixDigitCode, relativeTime } from "../lib/devices";
import { writeIosClipboard } from "../lib/download";
import { getLang, useT } from "../lib/i18n";
import { presetSettings } from "../lib/presets";
import type { RemoteSession } from "../lib/session";
import { classifyHostNetwork, sshStore, type SshHostProfile, type SshTabSession } from "../lib/sshClient";
import { store, useSession, useStore } from "../lib/store";
import { DeviceArtwork, inferDeviceKind } from "./DeviceArtwork";
import {
  IconClipboard,
  IconClose,
  IconEye,
  IconFolder,
  IconKey,
  IconLock,
  IconMonitor,
  IconMoon,
  IconPencil,
  IconPower,
  IconQr,
  IconRefresh,
  IconStar,
  IconTerminal,
} from "./Icons";
import { netBadgeStyle, useIsDarkTheme } from "./SshWorkspace";

export type InspectorSelection =
  | { kind: "device"; device: SavedDevice }
  | { kind: "ssh"; host: SshHostProfile };

export function DeviceInspector({
  selection,
  session,
  sshTab,
  pinned,
  disabled,
  powerBusy,
  onTogglePin,
  onOpenDevice,
  onViewOnly,
  onExplorer,
  onTerminal,
  onGroupDevice,
  onPowerDevice,
  onUnlockDevice,
  onShareDevice,
  onRenameDevice,
  onForgetDevice,
  onEditSsh,
  onGroupSsh,
  onPowerSsh,
  onDeleteSsh,
  onClose,
}: {
  selection: InspectorSelection | null;
  session?: RemoteSession;
  sshTab?: SshTabSession;
  pinned: boolean;
  disabled: boolean;
  powerBusy: boolean;
  onTogglePin: () => void;
  onOpenDevice: (d: SavedDevice) => void;
  onViewOnly: (d: SavedDevice) => void;
  onExplorer: (d: SavedDevice) => void;
  onTerminal: (d: SavedDevice) => void;
  onGroupDevice: (d: SavedDevice) => void;
  onPowerDevice: (d: SavedDevice, action: PowerAction) => void;
  onUnlockDevice: (d: SavedDevice) => void;
  onShareDevice: (d: SavedDevice) => void;
  onRenameDevice: (d: SavedDevice) => void;
  onForgetDevice: (d: SavedDevice) => void;
  onEditSsh: (h: SshHostProfile) => void;
  onGroupSsh: (h: SshHostProfile) => void;
  onPowerSsh: (h: SshHostProfile, action: "restart" | "shutdown") => void;
  onDeleteSsh: (h: SshHostProfile) => void;
  onClose?: () => void;
}) {
  const t = useT();
  const dark = useIsDarkTheme();
  const devicePreview = useStore((s) => s.devicePreview);
  useSession(session);

  if (!selection) {
    return (
      <aside className="desk-device-inspector empty">
        <DeviceArtwork kind="workstation" live={false} className="inspector-empty-art" />
        <p className="muted small">{t("devices.inspectorEmpty")}</p>
      </aside>
    );
  }

  if (selection.kind === "ssh") {
    const h = selection.host;
    const net = netBadgeStyle(classifyHostNetwork(h.host), dark);
    return (
      <aside className="desk-device-inspector">
        <div className="inspector-stage" data-os="linux" onClick={() => (sshTab ? sshStore.openWorkspace(sshTab.id) : void sshStore.openTab(h))}>
          <DeviceArtwork kind="server" live={!!sshTab} className="inspector-artwork" />
          <span className={`device-card-pill ${sshTab ? "live" : "online"}`}>
            <span className="device-card-pill-dot" />
            <span>{sshTab ? t("devices.sshSwitch") : net.label}</span>
          </span>
          <div className="inspector-stage-btns">
            <button
              type="button"
              className={`device-card-pin ${pinned ? "pinned" : ""}`}
              title={t(pinned ? "devices.unpin" : "devices.pin")}
              onClick={(e) => {
                e.stopPropagation();
                onTogglePin();
              }}
            >
              <IconStar size={13} filled={pinned} />
            </button>
            {onClose && (
              <button
                type="button"
                className="device-card-refresh always"
                title={t("common.close")}
                aria-label={t("common.close")}
                onClick={(e) => {
                  e.stopPropagation();
                  onClose();
                }}
              >
                <IconClose size={12} />
              </button>
            )}
          </div>
        </div>

        <div className="inspector-head">
          <div className="inspector-title-row">
            <h3 className="ellipsis">{h.name || h.host}</h3>
            <span className="inspector-badge" style={{ background: net.bg, color: net.fg }}>
              {net.label}
            </span>
          </div>
          <div className="inspector-sub mono ellipsis">
            {h.username}@{h.host}:{h.port}
          </div>
          {h.group && <span className="inspector-group-pill">{h.group}</span>}
        </div>

        <div className="inspector-primary-row">
          <button
            type="button"
            className="btn btn-primary inspector-main-cta"
            onClick={() => (sshTab ? sshStore.openWorkspace(sshTab.id) : void sshStore.openTab(h))}
          >
            <IconTerminal size={15} />
            <span>{sshTab ? t("devices.sshSwitch") : t("devices.sshTerminal")}</span>
          </button>
        </div>

        <div className="inspector-block">
          <div className="inspector-block-title">{t("devices.inspectorTools")}</div>
          <div className="inspector-grid-2">
            <button type="button" className="inspector-tile" onClick={() => onEditSsh(h)}>
              <IconPencil size={14} />
              <span>编辑主机</span>
            </button>
            <button type="button" className="inspector-tile" onClick={() => onGroupSsh(h)}>
              <IconFolder size={14} />
              <span>{h.group || "设置分组"}</span>
            </button>
            <button type="button" className="inspector-tile" disabled={powerBusy} onClick={() => onPowerSsh(h, "restart")}>
              <IconRefresh size={14} />
              <span>{t("power.restart")}</span>
            </button>
            <button type="button" className="inspector-tile danger" disabled={powerBusy} onClick={() => onPowerSsh(h, "shutdown")}>
              <IconPower size={14} />
              <span>{t("power.shutdown")}</span>
            </button>
          </div>
        </div>

        <button type="button" className="text-btn inspector-forget-btn" onClick={() => onDeleteSsh(h)}>
          <IconClose size={13} />
          <span>删除主机</span>
        </button>
      </aside>
    );
  }

  return (
    <DeviceInspectorBody
      d={selection.device}
      session={session}
      pinned={pinned}
      disabled={disabled}
      powerBusy={powerBusy}
      devicePreview={devicePreview}
      onTogglePin={onTogglePin}
      onOpen={() => onOpenDevice(selection.device)}
      onViewOnly={() => onViewOnly(selection.device)}
      onExplorer={() => onExplorer(selection.device)}
      onTerminal={() => onTerminal(selection.device)}
      onGroup={() => onGroupDevice(selection.device)}
      onPower={(a) => onPowerDevice(selection.device, a)}
      onUnlock={() => onUnlockDevice(selection.device)}
      onShare={() => onShareDevice(selection.device)}
      onRename={() => onRenameDevice(selection.device)}
      onForget={() => onForgetDevice(selection.device)}
      onClose={onClose}
    />
  );
}

function DeviceInspectorBody({
  d,
  session,
  pinned,
  disabled,
  powerBusy,
  devicePreview,
  onTogglePin,
  onOpen,
  onViewOnly,
  onExplorer,
  onTerminal,
  onGroup,
  onPower,
  onUnlock,
  onShare,
  onRename,
  onForget,
  onClose,
}: {
  d: SavedDevice;
  session?: RemoteSession;
  pinned: boolean;
  disabled: boolean;
  powerBusy: boolean;
  devicePreview: boolean;
  onTogglePin: () => void;
  onOpen: () => void;
  onViewOnly: () => void;
  onExplorer: () => void;
  onTerminal: () => void;
  onGroup: () => void;
  onPower: (action: PowerAction) => void;
  onUnlock: () => void;
  onShare: () => void;
  onRename: () => void;
  onForget: () => void;
  onClose?: () => void;
}) {
  const t = useT();
  const preview = useDevicePreview(d);
  const title = deviceTitle(d);
  const platform = osKey(d.os);
  const isDesktop = platform !== "android" && platform !== "ios";
  const supportsPower = session?.state === "live" ? session.supportsPower : ["win", "mac"].includes(platform);
  const off = disabled && !session;
  const effectiveStatus =
    session?.state === "live" ? (session.hostLocked ? "locked" : "online") : preview.status;
  const statusLabel =
    session?.state === "live"
      ? t("devices.open")
      : effectiveStatus === "online"
        ? t("devices.statusOnline")
        : effectiveStatus === "locked"
          ? t("devices.statusLocked")
          : effectiveStatus === "probing"
            ? t("devices.statusProbing")
            : effectiveStatus === "offline"
              ? t("devices.statusOffline")
              : null;
  const isLive = session?.state === "live" || effectiveStatus === "online" || effectiveStatus === "locked";
  const showImage = devicePreview && !!preview.imageUrl;

  return (
    <aside className="desk-device-inspector">
      <div
        className={`inspector-stage ${effectiveStatus}`}
        data-os={platform}
        onClick={() => !off && onOpen()}
      >
        {showImage ? (
          <img className="device-card-img" src={preview.imageUrl!} alt={title} draggable={false} />
        ) : (
          <div className="inspector-art-wrap">
            <DeviceArtwork kind={inferDeviceKind(d.os, title)} live={isLive} className="inspector-artwork" />
            {effectiveStatus === "locked" && <span className="inspector-art-note">{t("devices.statusLocked")}</span>}
          </div>
        )}
        {statusLabel && (
          <span className={`device-card-pill ${session?.state === "live" ? "live" : effectiveStatus}`}>
            <span className="device-card-pill-dot" />
            <span>{statusLabel}</span>
          </span>
        )}
        <div className="inspector-stage-btns">
          <button
            type="button"
            className={`device-card-pin ${pinned ? "pinned" : ""}`}
            title={t(pinned ? "devices.unpin" : "devices.pin")}
            onClick={(e) => {
              e.stopPropagation();
              onTogglePin();
            }}
          >
            <IconStar size={13} filled={pinned} />
          </button>
          {devicePreview && (
            <button
              type="button"
              className={`device-card-refresh always ${effectiveStatus === "probing" ? "spinning" : ""}`}
              title={t("devices.refreshPreviews")}
              onClick={(e) => {
                e.stopPropagation();
                enqueueDevicePreview(d, true);
              }}
            >
              <IconRefresh size={12} />
            </button>
          )}
          {onClose && (
            <button
              type="button"
              className="device-card-refresh always"
              title={t("common.close")}
              aria-label={t("common.close")}
              onClick={(e) => {
                e.stopPropagation();
                onClose();
              }}
            >
              <IconClose size={12} />
            </button>
          )}
        </div>
      </div>

      <div className="inspector-head">
        <div className="inspector-title-row">
          <h3 className="ellipsis">{title}</h3>
          <button type="button" className="icon-btn" title={t("devices.rename")} onClick={onRename}>
            <IconPencil size={13} />
          </button>
        </div>
        <div className="inspector-sub">
          <button
            type="button"
            className="inspector-code-copy mono"
            title={t("devices.copyCode")}
            onClick={() => void writeIosClipboard(d.code).then(() => store.showToast(t("qr.copied")))}
          >
            <span>{fmtCode(d.code)}</span>
            <IconClipboard size={11} />
          </button>
          {d.os && <span>· {d.os}</span>}
          <span>· {relativeTime(d.lastUsed, Date.now(), getLang() === "zh" ? "zh-CN" : "en")}</span>
        </div>
        {d.group && <span className="inspector-group-pill">{d.group}</span>}
      </div>

      <div className="inspector-primary-row">
        <button type="button" className="btn btn-primary inspector-main-cta" disabled={off} onClick={onOpen}>
          <span>{session ? t("devices.open") : t("connect.go")}</span>
        </button>
        <button type="button" className="btn btn-tonal" disabled={off} title={t("viewOnly.enter")} onClick={onViewOnly}>
          <IconEye size={14} />
        </button>
      </div>

      <div className="inspector-block">
        <div className="inspector-block-title">{t("devices.inspectorTools")}</div>
        <div className="inspector-grid-2">
          {isDesktop && (
            <>
              <button
                type="button"
                className="inspector-tile"
                disabled={off}
                onClick={() => {
                  const st = store.get();
                  const settings = d.quality ?? presetSettings(st.draft?.preset ?? "balanced", bestCodec(st.decoders));
                  void openSession(d.code, settings, { extend: nativeMonitorSpec() });
                }}
              >
                <IconMonitor size={14} />
                <span>{t("connect.asMonitor")}</span>
              </button>
              <button type="button" className="inspector-tile" disabled={off} onClick={onExplorer}>
                <IconFolder size={14} />
                <span>{t("explorer.title")}</span>
              </button>
              <button type="button" className="inspector-tile" disabled={off} onClick={onTerminal}>
                <IconTerminal size={14} />
                <span>{t("terminal.title")}</span>
              </button>
            </>
          )}
          <button type="button" className="inspector-tile" onClick={onGroup}>
            <IconFolder size={14} />
            <span>{d.group || "设置分组"}</span>
          </button>
          {isSixDigitCode(d.code) && (
            <button type="button" className="inspector-tile" onClick={onShare}>
              <IconQr size={14} />
              <span>{t("qr.shareDevice")}</span>
            </button>
          )}
          {api.savedDeviceUnlock && ["win", "mac"].includes(platform) && (
            <button type="button" className="inspector-tile" disabled={!d.hostKey} onClick={onUnlock}>
              <IconKey size={14} />
              <span>{t("unlock.title")}</span>
            </button>
          )}
        </div>
      </div>

      {supportsPower && !session?.viewOnly && (
        <div className="inspector-block">
          <div className="inspector-block-title">{t("devices.inspectorPower")}</div>
          <div className="inspector-grid-2">
            <button type="button" className="inspector-tile" disabled={off || powerBusy} onClick={() => onPower("lock")}>
              <IconLock size={14} />
              <span>{t("power.lock")}</span>
            </button>
            <button type="button" className="inspector-tile" disabled={off || powerBusy} onClick={() => onPower("sleep")}>
              <IconMoon size={14} />
              <span>{t("power.sleep")}</span>
            </button>
            <button type="button" className="inspector-tile" disabled={off || powerBusy} onClick={() => onPower("restart")}>
              <IconRefresh size={14} />
              <span>{t("power.restart")}</span>
            </button>
            <button type="button" className="inspector-tile danger" disabled={off || powerBusy} onClick={() => onPower("shutdown")}>
              <IconPower size={14} />
              <span>{t("power.shutdown")}</span>
            </button>
          </div>
        </div>
      )}

      <button type="button" className="text-btn inspector-forget-btn" onClick={onForget}>
        <IconClose size={13} />
        <span>{t("devices.forget")}</span>
      </button>
    </aside>
  );
}
