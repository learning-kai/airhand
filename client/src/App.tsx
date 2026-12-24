import { useEffect, useRef, useState } from "react";
import { AuthGate } from "./components/AuthGate";
import { ConfirmDialog, HostApprovalDialog } from "./components/ConfirmDialog";
import { DesktopWorkspace } from "./components/DesktopWorkspace";
import { GridView } from "./components/GridView";
import { Popouts } from "./components/PopoutView";
import { AuthQrConfirmModal, QrShareModal } from "./components/QrModal";
import { ServerOnboarding } from "./components/ServerOnboarding";
import { SessionView } from "./components/SessionView";
import { ScanDropRuntime } from "./components/ScanDropWindow";
import { GlobalSshDock } from "./components/SshWorkspace";
import { TitleBar } from "./components/TitleBar";
import { WebUnsupported, webUnsupported } from "./components/WebUnsupported";
import {
  allowClose,
  applyFullscreen,
  captureAccountDataScope,
  closeTab,
  hydrateAuthorized,
  isCurrentAccountDataScope,
  openHostQrModal,
  readIosShareState,
  reopenLast,
  toggleFullscreen,
  updateAccountState,
  watchAccountSync,
} from "./lib/actions";
import { api } from "./lib/api";
import { supportedDecoders } from "./lib/codec";
import { applyNativeLang, useLang, useT } from "./lib/i18n";
import { isFullscreenShortcut } from "./lib/input";
import { IOS } from "./lib/ios";
import { markPlatform } from "./lib/platform";
import { store, syncVisibility, useStore } from "./lib/store";

markPlatform();

export function App() {
  // 语言切换时整个界面重新渲染
  useLang();
  // 网页版：不是安全页面（HTTPS / localhost）或浏览器太旧，没有视频解码可用
  const unsupported = webUnsupported();
  return unsupported ? <WebUnsupported reason={unsupported} /> : <Console />;
}

/**
 * 标签页的快捷键（桌面版；网页版里浏览器自己要用这些键）。
 * 正在看一台连着的电脑时一律不处理：键盘归对方（远程画面有焦点时按键根本到不了这里）。
 */
function shortcut(e: KeyboardEvent): boolean {
  if (api.kind !== "desktop" || !e.ctrlKey || e.altKey || e.metaKey) return false;
  const st = store.get();
  if (st.confirm || st.settingsTab || st.qrModal || st.sessions.find((s) => s.id === st.view)?.state === "live") {
    return false;
  }
  const key = e.key.toLowerCase();
  if (e.key === "Tab" || e.key === "PageDown" || e.key === "PageUp") {
    store.cycle(e.shiftKey || e.key === "PageUp" ? -1 : 1);
  } else if (key === "t") {
    if (e.shiftKey) reopenLast();
    else store.newTab();
  } else if (key === "w" && !e.shiftKey) {
    closeTab(st.view);
  } else if (/^Digit[1-9]$/.test(e.code) && !e.shiftKey) {
    store.selectTab(Number(e.code.slice(5)));
  } else {
    return false;
  }
  return true;
}

function Console() {
  const t = useT();
  const view = useStore((s) => s.view);
  const sessions = useStore((s) => s.sessions);
  const immersive = useStore((s) => s.immersive);
  const app = useStore((s) => s.app);
  const account = useStore((s) => s.account);
  const skipRelay = useStore((s) => s.skipRelayOnboarding);
  const qrModal = useStore((s) => s.qrModal);
  const authQrId = useStore((s) => s.authQrId);
  const toast = useStore((s) => s.toast);
  const [accountStatusUnavailable, setAccountStatusUnavailable] = useState(false);
  const [accountStatusRetry, setAccountStatusRetry] = useState(0);

  const authChecking = api.kind === "desktop" && !!api.account && account === null && !accountStatusUnavailable;
  const authLocked = api.kind === "desktop" && !!account?.enabled && !account.loggedIn;

  useEffect(() => {
    if (!api.account) {
      void hydrateAuthorized();
      return;
    }

    let active = true;
    const scope = captureAccountDataScope();
    setAccountStatusUnavailable(false);
    void api.account
      .state()
      .then((next) => {
        if (!active || !isCurrentAccountDataScope(scope)) return;
        updateAccountState(next);
        if (!next.enabled) hydrateAuthorized();
      })
      .catch(() => {
        if (!active || !isCurrentAccountDataScope(scope)) return;
        updateAccountState(null, { endSessions: false, hydrate: false });
        setAccountStatusUnavailable(true);
      });

    return () => {
      active = false;
    };
  }, [accountStatusRetry]);

  useEffect(() => {
    const unLang = api.onLangChanged(applyNativeLang);
    const unAuth = api.account?.onChanged((next) => {
      updateAccountState(next);
      setAccountStatusUnavailable(false);
    });
    // 桌面版托盘状态统一订阅（供标题栏、主页本机卡片与设置中心共享，避免各组件重复拉取）
    const unTray = api.tray?.onChanged(store.setTray);
    // 托盘菜单点击"本机配对二维码…"时，在任意页面都能直接弹出二维码弹窗
    const unHostQr = api.onOpenHostQr?.(() => {
      void api.takeOpenHostQr?.();
      const acc = store.get().account;
      if (!acc?.enabled || acc.loggedIn) void openHostQrModal();
    });
    void api.takeOpenHostQr?.().then((pending) => {
      const acc = store.get().account;
      if (pending && (!acc?.enabled || acc.loggedIn)) void openHostQrModal();
    });
    // 自动更新（桌面版）：设置里显示，找到新版本时齿轮上有个小点
    const unUpdate = api.updates?.onChanged(store.setUpdate);
    void api.updates?.status().then(store.setUpdate);
    void supportedDecoders().then(store.setDecoders);
    const unStatus = api.onServerStatus(store.setServer);
    const unOnline = api.onHostOnline(store.hostOnline);
    // 关闭窗口（标题栏的关闭按钮、任务栏、Alt+F4、macOS 的红灯）：有会话时先确认
    const unClose = api.frame?.onCloseRequested(allowClose);
    const onKey = (e: KeyboardEvent) => {
      if (isFullscreenShortcut(e)) {
        e.preventDefault();
        if (!e.repeat) void toggleFullscreen();
        return;
      }
      // 全屏下当焦点不在远程画布（例如菜单/提示层）时，单按 Esc 即可退出全屏
      if (e.key === "Escape" && !e.repeat && store.get().immersive) {
        e.preventDefault();
        void toggleFullscreen();
        return;
      }
      // 屏蔽 WebView 自带的刷新/查找/打印等快捷键，避免误触
      if (e.key === "F5" || ((e.ctrlKey || e.metaKey) && ["r", "p", "f", "g", "j", "u"].includes(e.key.toLowerCase()))) {
        e.preventDefault();
      } else if (shortcut(e)) {
        e.preventDefault();
      }
    };
    window.addEventListener("keydown", onKey);
    const noMenu = (e: MouseEvent) => {
      if (!(e.target instanceof HTMLInputElement || e.target instanceof HTMLTextAreaElement)) {
        e.preventDefault();
      }
    };
    window.addEventListener("contextmenu", noMenu);
    // 防止把文件拖到非投递区时 WebView2 导航离开应用（各投递区自己的 onDragOver/onDrop 会正常先收到事件）
    const preventStrayFileDrop = (e: DragEvent) => {
      if (!e.defaultPrevented && e.dataTransfer?.types?.includes("Files")) {
        e.preventDefault();
      }
    };
    window.addEventListener("dragover", preventStrayFileDrop);
    window.addEventListener("drop", preventStrayFileDrop);
    // 网页版：关闭或刷新标签页会断开所有会话，先让浏览器确认一下
    const confirmLeave = (e: BeforeUnloadEvent) => {
      if (api.kind === "web" && store.get().sessions.length > 0) e.preventDefault();
    };
    window.addEventListener("beforeunload", confirmLeave);
    // 全屏被系统退出（长按 Esc、系统快捷键……）时同步状态
    const exitImmersive = () => {
      if (store.get().immersive) store.setImmersive(false);
    };
    const onFullscreenChange = () => {
      if (!document.fullscreenElement) exitImmersive();
    };
    const onToggleFsEvent = () => {
      void toggleFullscreen();
    };
    const onExitFsEvent = () => {
      if (store.get().immersive) void toggleFullscreen();
    };
    const onVisibilityChange = () => {
      syncVisibility();
      if (!IOS || document.hidden) return;
      const { account, sessions } = store.get();
      if (account?.enabled && !account.loggedIn) return;
      void readIosShareState().catch(() => {});
      if (sessions.length) api.resumeConsole?.();
      for (const session of sessions) session.resumeFromBackground();
    };
    document.addEventListener("fullscreenchange", onFullscreenChange);
    document.addEventListener("visibilitychange", onVisibilityChange);
    window.addEventListener("airhand:toggle-fullscreen", onToggleFsEvent);
    window.addEventListener("airhand:exit-fullscreen", onExitFsEvent);
    const unWinFs = api.onWindowFullscreenExit(exitImmersive);
    let unDropOffer: (() => void) | undefined;
    if (IOS) {
      void import("@tauri-apps/api/event")
        .then(({ listen }) =>
          listen("scandrop-offer-available", () => {
            if (store.get().navPage !== "drop") {
              store.setDropOfferBadge(true);
              store.showToast(t("drop.offerTitle"), true);
            }
          }),
        )
        .then((un) => {
          unDropOffer = un;
        })
        .catch(() => {});
    }
    return () => {
      unDropOffer?.();
      unStatus();
      unOnline();
      unLang();
      unAuth?.();
      unTray?.();
      unHostQr?.();
      unUpdate?.();
      unClose?.();
      unWinFs();
      window.removeEventListener("keydown", onKey);
      window.removeEventListener("contextmenu", noMenu);
      window.removeEventListener("dragover", preventStrayFileDrop);
      window.removeEventListener("drop", preventStrayFileDrop);
      window.removeEventListener("beforeunload", confirmLeave);
      document.removeEventListener("fullscreenchange", onFullscreenChange);
      document.removeEventListener("visibilitychange", onVisibilityChange);
      window.removeEventListener("airhand:toggle-fullscreen", onToggleFsEvent);
      window.removeEventListener("airhand:exit-fullscreen", onExitFsEvent);
    };
  }, []);

  useEffect(() => {
    const dav = api.kind === "desktop" ? api.webdav : undefined;
    if (!dav || !account?.loggedIn || !account.userId) return;

    return watchAccountSync(dav, account.userId);
  }, [account?.loggedIn, account?.userId]);

  // 退出沉浸模式（包括关掉了全屏中的会话、切到了别的页面）时，窗口也退出全屏
  const wasImmersive = useRef(immersive);
  useEffect(() => {
    if (wasImmersive.current && !immersive) void applyFullscreen(false);
    wasImmersive.current = immersive;
  }, [immersive]);

  useEffect(() => {
    if (!toast) return;
    const id = window.setTimeout(() => store.clearToast(), 3200);
    return () => window.clearTimeout(id);
  }, [toast]);

  const active = sessions.find((s) => s.id === view);

  return (
    <div className={`app ${immersive ? "immersive" : ""}`}>
      <ScanDropRuntime key={account?.userId} active={api.kind === "desktop" && !!account?.enabled && !!account.loggedIn} />
      {!immersive && !IOS && <TitleBar />}
      <main className="main">
        {authChecking ? (
          <div className="auth-gate">
            <span className="spinner" />
          </div>
        ) : accountStatusUnavailable ? (
          <div className="auth-gate">
            <section className="auth-card" role="alert">
              <div className="auth-head">
                <h1>{t("auth.statusUnavailableTitle")}</h1>
                <p>{t("auth.statusUnavailableBody")}</p>
              </div>
              <button className="btn btn-primary" onClick={() => setAccountStatusRetry((attempt) => attempt + 1)}>
                {t("update.retry")}
              </button>
            </section>
          </div>
        ) : authLocked ? (
          <AuthGate
            onAuthenticated={(next) => {
              updateAccountState(next);
            }}
          />
        ) : api.kind === "desktop" && app && app.configured === false && !app.addressesLocked && !(account?.enabled && account.loggedIn) && !skipRelay ? (
          <ServerOnboarding />
        ) : view === "grid" && sessions.length > 0 ? (
          <GridView />
        ) : active ? (
          <SessionView key={active.id} s={active} />
        ) : (
          <DesktopWorkspace key={account?.userId} />
        )}
      </main>
      <ConfirmDialog />
      <HostApprovalDialog />
      {qrModal && (
        <QrShareModal
          title={qrModal.title}
          subtitle={qrModal.subtitle}
          uri={qrModal.uri}
          warning={qrModal.warning}
          onClose={() => store.closeQrModal()}
        />
      )}
      {authQrId && <AuthQrConfirmModal qrId={authQrId} onClose={() => store.closeAuthQr()} />}
      {toast && (
        <div
          className={`global-toast ${toast.ok ? "ok" : "err"}`}
          role="status"
          onClick={() => store.clearToast()}
        >
          {toast.text}
        </div>
      )}
      {/* 放在单独窗口里的显示器：界面渲染到那些窗口里（portal） */}
      <Popouts />
      {api.kind !== "web" && <GlobalSshDock />}
    </div>
  );
}
