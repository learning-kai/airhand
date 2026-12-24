import { saveDownload } from "../lib/download";
import { IOS } from "../lib/ios";
import { sameSshTarget } from "../lib/sshPower";
// LumeTerm 风格 SSH 终端组件集（全面同步全局深色/浅色主题，无独立侧栏菜单）：
// 1. SshQuickConnectPanel：与「连接码」「直连」并列的第三分段，内置快捷连接 + Tailscale SSH 扫描一键直连；
// 2. SshDevicesSection：原生融入「设备列表」(.st-section / .st-card / .st-row) 的 SSH/Linux 主机管理区；
// 3. GlobalSshDock：挂载于 App 根节点的全局多标签 @xterm/xterm 终端模态窗 + 挂起后台悬浮恢复胶囊。
import type { ITheme } from "@xterm/xterm";
import type { FitAddon, SearchAddon, Terminal } from "../lib/xterm";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useT } from "../lib/i18n";
import { b64ToBytes, bytesToB64, fmtBytes } from "../lib/remoteTools";
import {
  classifyHostNetwork,
  parseQuickSshTarget,
  sshStore,
  useSshStore,
  type DiscoveredSshHost,
  type SftpEntry,
  type SshAuthType,
  type SshHostProfile,
  type SshNetworkKind,
  type SshPowerAction,
  type SshTabSession,
} from "../lib/sshClient";
import { store, useStore } from "../lib/store";
import {
  computeInlineGhost,
  computeTerminalSuggestions,
  extractRemotePathQuery,
  predictCwdAfterCommand,
  type RemoteDirEntry,
  type TermSuggestion,
} from "../lib/terminalCompletion";
import { resolveTheme } from "../lib/theme";
import { IconBolt, IconClose, IconRefresh, IconTerminal } from "./Icons";

function requestLinuxPower(action: SshPowerAction, hostName: string): boolean {
  const verb = action === "restart" ? "重启" : "关机";
  return window.confirm(`确认${verb} Linux 主机“${hostName}”吗？此操作会中断该主机上的服务。`);
}

function showSshPowerError(error: unknown) {
  const message = error instanceof Error ? error.message : String(error);
  store.showToast(`远程操作未确认成功：${message}`, false);
}

export function useIsDarkTheme(): boolean {
  const mode = useStore((s) => s.themeMode);
  const [dark, setDark] = useState(() => resolveTheme(mode) === "dark");
  useEffect(() => {
    const update = () => setDark(resolveTheme(mode) === "dark");
    update();
    if (mode !== "auto" || typeof window === "undefined" || !window.matchMedia) return;
    const mq = window.matchMedia("(prefers-color-scheme: light)");
    mq.addEventListener?.("change", update);
    return () => mq.removeEventListener?.("change", update);
  }, [mode]);
  return dark;
}

const XTERM_DARK: ITheme = {
  background: "#0d1117",
  foreground: "#e6edf3",
  cursor: "#60a5fa",
  cursorAccent: "#0d1117",
  selectionBackground: "rgba(96, 165, 250, 0.35)",
  black: "#484f58",
  red: "#f87171",
  green: "#4ade80",
  yellow: "#facc15",
  blue: "#60a5fa",
  magenta: "#c084fc",
  cyan: "#22d3ee",
  white: "#e5e7eb",
  brightBlack: "#6e7681",
  brightRed: "#fca5a5",
  brightGreen: "#86efac",
  brightYellow: "#fde047",
  brightBlue: "#93c5fd",
  brightMagenta: "#d8b4fe",
  brightCyan: "#67e8f9",
  brightWhite: "#ffffff",
};

const XTERM_LIGHT: ITheme = {
  background: "#ffffff",
  foreground: "#1f2328",
  cursor: "#2563eb",
  cursorAccent: "#ffffff",
  selectionBackground: "rgba(37, 99, 235, 0.22)",
  black: "#24292f",
  red: "#cf222e",
  green: "#116329",
  yellow: "#9a6700",
  blue: "#0969da",
  magenta: "#8250df",
  cyan: "#1b7c83",
  white: "#6e7781",
  brightBlack: "#57606a",
  brightRed: "#a40e26",
  brightGreen: "#1a7f37",
  brightYellow: "#bf8700",
  brightBlue: "#218bff",
  brightMagenta: "#a475f9",
  brightCyan: "#3192aa",
  brightWhite: "#8c959f",
};

export function netBadgeStyle(kind: SshNetworkKind, dark: boolean): { label: string; bg: string; fg: string } {
  if (kind === "tailscale") {
    return dark
      ? { label: "Tailscale", bg: "rgba(139, 92, 246, 0.22)", fg: "#d8b4fe" }
      : { label: "Tailscale", bg: "rgba(124, 58, 237, 0.12)", fg: "#6d28d9" };
  }
  if (kind === "lan") {
    return dark
      ? { label: "局域网", bg: "rgba(34, 197, 94, 0.2)", fg: "#86efac" }
      : { label: "局域网", bg: "rgba(5, 150, 105, 0.12)", fg: "#047857" };
  }
  return dark
    ? { label: "公网", bg: "rgba(59, 130, 246, 0.22)", fg: "#93c5fd" }
    : { label: "公网", bg: "rgba(37, 99, 235, 0.12)", fg: "#1d4ed8" };
}

/** 1. 嵌入「远程连接」卡片第三分段的 SSH 快捷连接 + Tailscale SSH 一键扫描面板 */
export function SshQuickConnectPanel() {
  const t = useT();
  const dark = useIsDarkTheme();
  const hosts = useSshStore((s) => s.hosts);
  const tabs = useSshStore((s) => s.tabs);

  const [quickTarget, setQuickTarget] = useState("");
  const [quickAuth, setQuickAuth] = useState<SshAuthType>("password");
  const [quickPassword, setQuickPassword] = useState("");
  const [quickKey, setQuickKey] = useState("");
  const [quickErr, setQuickErr] = useState<string | null>(null);
  const [editorHost, setEditorHost] = useState<Partial<SshHostProfile> | null>(null);

  // Tailscale SSH 节点扫描
  const [scanningTs, setScanningTs] = useState(false);
  const [tsPeers, setTsPeers] = useState<DiscoveredSshHost[]>([]);
  const [tsScanned, setTsScanned] = useState(false);
  const [tsErr, setTsErr] = useState<string | null>(null);

  const inferPeerUsername = (peer: DiscoveredSshHost): string => {
    const existing = hosts.find(
      (h) => h.host === peer.host || (peer.dnsName && h.host.toLowerCase() === peer.dnsName.toLowerCase()),
    );
    if (existing?.username) return existing.username;
    const lowerName = (peer.hostname || "").toLowerCase();
    const lowerOs = (peer.os || "").toLowerCase();
    if (lowerName.includes("azure")) return "azureuser";
    if (lowerName.includes("ubuntu")) return "ubuntu";
    if (lowerName.includes("debian")) return "debian";
    if (lowerName.includes("ec2") || lowerName.includes("aws")) return "ec2-user";
    if (lowerOs.includes("macos") || lowerOs.includes("darwin")) return "admin";
    return "root";
  };

  const runTailscaleScan = async () => {
    setScanningTs(true);
    setTsErr(null);
    try {
      const list = await sshStore.discoverTailscale();
      setTsPeers(list);
      setTsScanned(true);
    } catch (e) {
      setTsErr(e instanceof Error ? e.message : String(e));
      setTsPeers([]);
      setTsScanned(true);
    } finally {
      setScanningTs(false);
    }
  };

  const connectQuick = async () => {
    const parsed = parseQuickSshTarget(quickTarget);
    if (!parsed) {
      setQuickErr(t("sshQuick.invalidTarget"));
      return;
    }
    setQuickErr(null);
    const saved = sshStore.saveHost({
      name: `${parsed.username}@${parsed.host}`,
      host: parsed.host,
      port: parsed.port,
      username: parsed.username,
      authType: quickAuth,
      password: quickAuth === "password" ? quickPassword : undefined,
      privateKey: quickAuth === "key" ? quickKey : undefined,
    });
    setQuickTarget("");
    setQuickPassword("");
    await sshStore.openTab(saved);
  };

  const oneClickConnectPeer = (peer: DiscoveredSshHost) => {
    // 若设备列表里已保存该主机，直接用已保存的凭据一键直连！
    const existing = hosts.find(
      (h) => h.host === peer.host || (peer.dnsName && h.host.toLowerCase() === peer.dnsName.toLowerCase()),
    );
    if (existing) {
      void sshStore.openTab(existing);
      return;
    }
    const user = inferPeerUsername(peer);
    if (peer.tailscaleSsh) {
      // Tailscale SSH 已开启：直接按节点名称与推断用户名免密一键连接并保存
      const saved = sshStore.saveHost({
        name: peer.hostname || peer.host,
        host: peer.host,
        port: peer.port,
        username: user,
        authType: "none",
      });
      void sshStore.openTab(saved);
      return;
    }
    // 标准 OpenSSH：打开预填好节点名称与 IP 的连接弹窗
    setEditorHost({
      name: peer.hostname || peer.host,
      host: peer.host,
      port: peer.port,
      username: user,
      authType: "password",
    });
  };

  return (
    <div className="ssh-quick-connect">
      <div className="nt-field">
        <div className="nt-label">
          <span>{t("sshQuick.target")}</span>
          <div className="uu-code-tools">
            {tabs.length > 0 && (
              <button
                type="button"
                className="text-btn uu-inline-link"
                onClick={() => sshStore.openWorkspace()}
              >
                {t("sshQuick.resume", { count: tabs.length })}
              </button>
            )}
            <button
              type="button"
              className="text-btn uu-inline-link"
              onClick={() =>
                setEditorHost({ name: "", host: "", port: 22, username: "root", authType: "password" })
              }
            >
              {t("sshQuick.advanced")}
            </button>
          </div>
        </div>
        <input
          className="uu-direct-input mono"
          value={quickTarget}
          autoComplete="off"
          onChange={(e) => {
            setQuickTarget(e.target.value);
            setQuickErr(null);
          }}
          onKeyDown={(e) => e.key === "Enter" && void connectQuick()}
          aria-label={t("sshQuick.target")}
          placeholder="user@host.example:22"
        />
      </div>

      <div className="nt-field">
        <div className="nt-label">
          <span>{t("sshQuick.auth")}</span>
        </div>
        <div className="segmented">
          {(["password", "none", "key"] as const).map((method) => (
            <button
              key={method}
              type="button"
              className={quickAuth === method ? "active" : ""}
              aria-pressed={quickAuth === method}
              onClick={() => setQuickAuth(method)}
            >
              {t(`sshQuick.auth.${method}`)}
            </button>
          ))}
        </div>
      </div>

      {quickAuth === "password" && (
        <div className="nt-field">
          <input
            type="password"
            className="uu-direct-input"
            value={quickPassword}
            onChange={(e) => setQuickPassword(e.target.value)}
            onKeyDown={(e) => e.key === "Enter" && void connectQuick()}
            aria-label={t("sshQuick.auth.password")}
            placeholder={t("sshQuick.password")}
          />
        </div>
      )}

      {quickAuth === "key" && (
        <textarea
          rows={3}
          className="sp-input mono"
          style={{ width: "100%", padding: "10px 12px", borderRadius: 10, fontSize: 11.5 }}
          value={quickKey}
          onChange={(e) => setQuickKey(e.target.value)}
          aria-label={t("sshQuick.auth.key")}
          placeholder={t("sshQuick.key")}
        />
      )}

      {quickErr && <div style={{ color: "var(--bad)", fontSize: 12 }}>{quickErr}</div>}

      {/* Tailscale 可 SSH 服务器自动发现区（无冗余输入框，直接按节点名展示与一键连接） */}
      <div
        style={{
          borderRadius: 18,
          border: "none",
          background: "var(--well)",
          padding: "12px 14px",
          display: "flex",
          flexDirection: "column",
          gap: 9,
        }}
      >
        <div className="ssh-quick-discovery-head">
          <div style={{ display: "flex", alignItems: "center", gap: 6, minWidth: 0 }}>
            <span style={{ fontSize: 12.5, fontWeight: 600, color: "var(--text)" }}>
              {t("sshQuick.discoverTitle")}
            </span>
            {tsPeers.length > 0 && (
              <span
                style={{
                  fontSize: 11,
                  padding: "0 7px",
                  height: 19,
                  lineHeight: "19px",
                  borderRadius: 999,
                  background: "var(--glass-2)",
                  color: "var(--text-2)",
                  fontWeight: 600,
                }}
              >
                {tsPeers.length}
              </span>
            )}
          </div>
          <button
            type="button"
            className="chip-btn"
            style={{ height: 28, padding: "0 11px", fontSize: 12 }}
            disabled={scanningTs}
            onClick={() => void runTailscaleScan()}
          >
            <IconRefresh size={13} />
            <span>{t(scanningTs ? "sshQuick.scanning" : "sshQuick.scan")}</span>
          </button>
        </div>

        {tsErr && <div style={{ fontSize: 11.5, color: "var(--bad)" }}>{tsErr}</div>}

        {tsScanned && !tsErr && tsPeers.length === 0 && (
          <div style={{ fontSize: 12, color: "var(--text-3)" }}>
            {t("sshQuick.noPeers")}
          </div>
        )}

        {tsPeers.length > 0 && (
          <div className="ssh-quick-peers">
            {tsPeers.map((peer, idx) => {
              const savedHost = hosts.find(
                (h) => h.host === peer.host || (peer.dnsName && h.host.toLowerCase() === peer.dnsName.toLowerCase()),
              );
              const badge = netBadgeStyle("tailscale", dark);
              return (
                <div
                  key={peer.host}
                  style={{
                    display: "flex",
                    alignItems: "center",
                    justifyContent: "space-between",
                    gap: 10,
                    padding: "9px 12px",
                    borderTop: idx > 0 ? "1px solid var(--line)" : "none",
                  }}
                >
                  <div style={{ minWidth: 0, flex: 1 }}>
                    <div style={{ display: "flex", alignItems: "center", gap: 6, minWidth: 0 }}>
                      <span
                        style={{
                          width: 7,
                          height: 7,
                          borderRadius: "50%",
                          background: peer.sshOpen ? "var(--good)" : "var(--text-3)",
                          flexShrink: 0,
                        }}
                      />
                      <strong
                        className="ellipsis"
                        style={{ fontSize: 13, color: "var(--text)", minWidth: 0, flex: "0 1 auto" }}
                      >
                        {savedHost?.name || peer.hostname}
                      </strong>
                      <span
                        style={{
                          fontSize: 10,
                          padding: "1px 6px",
                          borderRadius: 999,
                          background: peer.tailscaleSsh ? badge.bg : "var(--glass-2)",
                          color: peer.tailscaleSsh ? badge.fg : "var(--text-2)",
                          fontWeight: 600,
                          whiteSpace: "nowrap",
                          flexShrink: 0,
                        }}
                      >
                        {peer.tailscaleSsh ? t("sshQuick.auth.none") : peer.sshOpen ? "SSH 22" : t("sshQuick.portClosed")}
                      </span>
                      {peer.rttMs != null && (
                        <span
                          className="mono"
                          style={{ fontSize: 10.5, color: "var(--good)", whiteSpace: "nowrap", flexShrink: 0 }}
                        >
                          {peer.rttMs}ms
                        </span>
                      )}
                    </div>
                    <div className="mono ellipsis" style={{ fontSize: 11, color: "var(--text-3)", marginTop: 2 }}>
                      {savedHost ? `${savedHost.username}@${peer.host}` : peer.host}
                      {peer.os ? ` · ${peer.os}` : ""}
                      {peer.dnsName ? ` · ${peer.dnsName}` : ""}
                    </div>
                  </div>
                  <button
                    type="button"
                    className={`btn btn-sm ${peer.sshOpen ? "btn-primary" : ""}`}
                    style={{ whiteSpace: "nowrap", flexShrink: 0, height: 27, padding: "0 11px", fontSize: 11.5 }}
                    onClick={() => oneClickConnectPeer(peer)}
                  >
                    {t(savedHost ? "sshQuick.direct" : peer.tailscaleSsh ? "sshQuick.passwordless" : "sshQuick.connect")}
                  </button>
                </div>
              );
            })}
          </div>
        )}
      </div>

      <button
        type="button"
        className="primary-btn uu-connect-btn"
        disabled={!quickTarget.trim()}
        onClick={() => void connectQuick()}
      >
        <IconBolt size={17} />
        <span>{t("sshQuick.openTerminal")}</span>
      </button>

      {editorHost && (
        <SshHostEditorModal
          initial={editorHost}
          onClose={() => setEditorHost(null)}
          onSave={(saved, connectNow) => {
            setEditorHost(null);
            if (connectNow) void sshStore.openTab(saved);
          }}
        />
      )}
    </div>
  );
}

/** 2. 原生融入「设备列表」页面的 SSH / Linux 主机分组（同步全局深浅色，含 Tailscale 扫描与一键连接） */
export function SshDevicesSection({ searchQuery = "" }: { searchQuery?: string }) {
  const dark = useIsDarkTheme();
  const hosts = useSshStore((s) => s.hosts);
  const tabs = useSshStore((s) => s.tabs);
  const [editorHost, setEditorHost] = useState<Partial<SshHostProfile> | null>(null);
  const [scanningTs, setScanningTs] = useState(false);
  const [tsPeers, setTsPeers] = useState<DiscoveredSshHost[]>([]);
  const [tsErr, setTsErr] = useState<string | null>(null);
  const [groupEditHost, setGroupEditHost] = useState<SshHostProfile | null>(null);
  const [groupEditInput, setGroupEditInput] = useState("");
  const [renamingGroup, setRenamingGroup] = useState<string | null>(null);
  const [renameGroupInput, setRenameGroupInput] = useState("");
  const [collapsedGroups, setCollapsedGroups] = useState<Record<string, boolean>>(() => {
    try {
      const raw = localStorage.getItem("airhand.sshGroups.collapsed.v1");
      return raw ? (JSON.parse(raw) as Record<string, boolean>) : {};
    } catch {
      return {};
    }
  });

  const toggleGroup = (key: string) => {
    setCollapsedGroups((prev) => {
      const next = { ...prev, [key]: !prev[key] };
      try {
        localStorage.setItem("airhand.sshGroups.collapsed.v1", JSON.stringify(next));
      } catch {
        // ignore
      }
      return next;
    });
  };

  const existingGroups = useMemo(
    () => Array.from(new Set(hosts.map((h) => h.group?.trim() || "").filter(Boolean))).sort((a, b) => a.localeCompare(b, "zh-CN")),
    [hosts],
  );

  const filtered = useMemo(() => {
    const q = searchQuery.trim().toLowerCase();
    if (!q) return hosts;
    return hosts.filter(
      (h) =>
        h.name.toLowerCase().includes(q) ||
        h.host.toLowerCase().includes(q) ||
        h.username.toLowerCase().includes(q) ||
        (h.group?.toLowerCase().includes(q) ?? false) ||
        classifyHostNetwork(h.host).includes(q),
    );
  }, [hosts, searchQuery]);

  const scanTailscale = async () => {
    setScanningTs(true);
    setTsErr(null);
    try {
      const list = await sshStore.discoverTailscale();
      setTsPeers(list.filter((p) => p.sshOpen || p.tailscaleSsh));
      if (list.length === 0) setTsErr("未发现其他在线 Tailscale 节点");
    } catch (e) {
      setTsErr(e instanceof Error ? e.message : String(e));
      setTsPeers([]);
    } finally {
      setScanningTs(false);
    }
  };

  return (
    <section className="st-section" style={{ marginTop: 12 }}>
      <div
        className="st-section-title"
        style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: 8, flexWrap: "wrap" }}
      >
        <span style={{ display: "inline-flex", alignItems: "center", gap: 6 }}>
          <span>SSH / Linux</span>
          <span className="group-count-pill">{filtered.length}</span>
        </span>
        <div style={{ display: "flex", alignItems: "center", gap: 6 }}>
          {tabs.length > 0 && (
            <button
              type="button"
              className="chip-btn"
              style={{ height: 27, padding: "0 10px" }}
              onClick={() => sshStore.openWorkspace()}
            >
              <IconTerminal size={12} />
              <span>运行中 ({tabs.length})</span>
            </button>
          )}
          <button
            type="button"
            className="chip-btn"
            style={{ height: 27, padding: "0 10px" }}
            disabled={scanningTs}
            onClick={() => void scanTailscale()}
          >
            <IconRefresh size={12} />
            <span>{scanningTs ? "扫描中..." : "扫描 Tailscale"}</span>
          </button>
          <button
            type="button"
            className="chip-btn accent"
            style={{ height: 27, padding: "0 11px" }}
            onClick={() =>
              setEditorHost({ name: "", host: "", port: 22, username: "root", authType: "password" })
            }
          >
            + 添加主机
          </button>
        </div>
      </div>

      {tsErr && (
        <div className="undo-bar err" role="status" style={{ marginBottom: 8 }}>
          <span>{tsErr}</span>
          <button type="button" className="text-btn" onClick={() => setTsErr(null)}>
            ✕
          </button>
        </div>
      )}

      {tsPeers.length > 0 && (
        <div className="st-card" style={{ marginBottom: 10 }}>
          {tsPeers.map((peer) => {
            const existing = hosts.find((h) => h.host === peer.host);
            const badge = netBadgeStyle("tailscale", dark);
            return (
              <div
                key={`ts-${peer.host}`}
                className="st-row"
                style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: 12 }}
              >
                <div style={{ minWidth: 0, flex: 1 }}>
                  <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
                    <span style={{ width: 8, height: 8, borderRadius: "50%", background: "var(--good)" }} />
                    <strong style={{ color: "var(--text)" }}>{peer.hostname}</strong>
                    <span
                      style={{
                        fontSize: 10.5,
                        padding: "1px 7px",
                        borderRadius: 999,
                        background: badge.bg,
                        color: badge.fg,
                        fontWeight: 600,
                      }}
                    >
                      {peer.tailscaleSsh ? "Tailscale SSH 免密" : "Tailscale · 22 开放"}
                    </span>
                    {peer.rttMs != null && (
                      <span className="mono" style={{ fontSize: 11, color: "var(--good)" }}>
                        {peer.rttMs}ms
                      </span>
                    )}
                  </div>
                  <div className="mono ellipsis" style={{ fontSize: 12, color: "var(--text-3)", marginTop: 2 }}>
                    {peer.host}
                    {peer.dnsName ? ` · ${peer.dnsName}` : ""}
                    {peer.banner ? ` · ${peer.banner}` : ""}
                  </div>
                </div>
                <button
                  type="button"
                  className="btn btn-sm btn-primary"
                  onClick={() => {
                    if (existing) {
                      void sshStore.openTab(existing);
                    } else if (peer.tailscaleSsh) {
                      const saved = sshStore.saveHost({
                        name: peer.hostname || peer.host,
                        host: peer.host,
                        port: peer.port,
                        username: "root",
                        authType: "none",
                      });
                      void sshStore.openTab(saved);
                    } else {
                      setEditorHost({
                        name: peer.hostname || peer.host,
                        host: peer.host,
                        port: peer.port,
                        username: "root",
                        authType: "password",
                      });
                    }
                  }}
                >
                  {existing ? "一键直连" : peer.tailscaleSsh ? "免密直连" : "配置并连接"}
                </button>
              </div>
            );
          })}
        </div>
      )}

      {filtered.length === 0 ? (
        <div className="st-card st-empty-box">
          <p className="nt-empty muted small">
            暂无已保存的 SSH 主机。点击右上角「扫描 Tailscale SSH」或「+ 添加 SSH 主机」即可纳入设备列表统一管理，并随账号自动跨端同步。
          </p>
        </div>
      ) : (
        (() => {
          const grouped = new Map<string, SshHostProfile[]>();
          for (const h of filtered) {
            const g = h.group?.trim() || "";
            const arr = grouped.get(g);
            if (arr) arr.push(h);
            else grouped.set(g, [h]);
          }
          const keys = Array.from(grouped.keys()).sort((a, b) => {
            if (!a) return 1;
            if (!b) return -1;
            return a.localeCompare(b, "zh-CN");
          });
          const hasNamed = keys.some((k) => k !== "");
          return (
            <div style={{ display: "flex", flexDirection: "column", gap: 10 }}>
              {keys.map((gKey) => {
                const items = grouped.get(gKey) ?? [];
                const colKey = gKey || "__default__";
                const collapsed = !!collapsedGroups[colKey];
                const title = gKey || (hasNamed ? "未分组" : "全部 SSH 主机");
                return (
                  <div key={colKey}>
                    <div
                      style={{
                        display: "flex",
                        alignItems: "center",
                        justifyContent: "space-between",
                        gap: 8,
                        marginBottom: 5,
                        padding: "0 2px",
                      }}
                    >
                      <button
                        type="button"
                        className="group-hdr-btn"
                        onClick={() => toggleGroup(colKey)}
                      >
                        <span style={{ fontSize: 10.5, opacity: 0.75 }}>{collapsed ? "▸" : "▾"}</span>
                        <span>{title}</span>
                        <span className="group-count-pill">{items.length}</span>
                      </button>
                      {gKey && (
                        <button
                          type="button"
                          className="text-btn"
                          style={{ fontSize: 11.5, color: "var(--text-3)" }}
                          onClick={() => {
                            setRenamingGroup(gKey);
                            setRenameGroupInput(gKey);
                          }}
                        >
                          编辑分组
                        </button>
                      )}
                    </div>
                    {!collapsed && (
                      <div className="st-card device-row-list">
                        {items.map((h) => {
                          const net = netBadgeStyle(classifyHostNetwork(h.host), dark);
                          const liveTab = tabs.find((tab) => tab.status === "open" && sameSshTarget(tab.profile, h));
                          return (
                            <div
                              key={h.id}
                              className="st-row"
                              style={{
                                display: "flex",
                                alignItems: "center",
                                justifyContent: "space-between",
                                gap: 12,
                                padding: "12px 16px",
                              }}
                            >
                              <div style={{ display: "flex", alignItems: "center", gap: 12, minWidth: 0, flex: 1 }}>
                                <div
                                  style={{
                                    width: 36,
                                    height: 36,
                                    borderRadius: 10,
                                    background: "var(--glass-2)",
                                    border: "1px solid var(--line-2)",
                                    display: "flex",
                                    alignItems: "center",
                                    justifyContent: "center",
                                    color: "var(--accent)",
                                    flexShrink: 0,
                                  }}
                                >
                                  <IconTerminal size={18} />
                                </div>
                                <div style={{ minWidth: 0, flex: 1 }}>
                                  <div style={{ display: "flex", alignItems: "center", gap: 7, flexWrap: "wrap" }}>
                                    {liveTab && (
                                      <span
                                        style={{
                                          width: 7,
                                          height: 7,
                                          borderRadius: "50%",
                                          background: liveTab.status === "open" ? "var(--good)" : "var(--ok)",
                                          flexShrink: 0,
                                        }}
                                      />
                                    )}
                                    <strong className="ellipsis" style={{ fontSize: 13.5, color: "var(--text)" }}>
                                      {h.name}
                                    </strong>
                                    <span
                                      style={{
                                        fontSize: 10.5,
                                        padding: "1px 7px",
                                        borderRadius: 999,
                                        background: net.bg,
                                        color: net.fg,
                                        fontWeight: 600,
                                      }}
                                    >
                                      {net.label}
                                    </span>
                                    {h.authType === "none" && (
                                      <span style={{ fontSize: 10.5, color: "var(--text-3)" }}>免密</span>
                                    )}
                                  </div>
                                  <div className="mono ellipsis" style={{ fontSize: 12, color: "var(--text-3)", marginTop: 2 }}>
                                    {h.username}@{h.host}:{h.port}
                                    {h.jump ? ` ⇢ via ${h.jump.host}` : ""}
                                  </div>
                                </div>
                              </div>

                              <div style={{ display: "flex", alignItems: "center", gap: 6, flexShrink: 0 }}>
                                <button
                                  type="button"
                                  className="btn btn-sm btn-primary"
                                  onClick={() => {
                                    if (liveTab) sshStore.openWorkspace(liveTab.id);
                                    else void sshStore.openTab(h);
                                  }}
                                >
                                  {liveTab ? "切回终端" : "SSH 终端"}
                                </button>
                                {(["restart", "shutdown"] as const).map((action) => (
                                  <button
                                    key={action}
                                    type="button"
                                    className="btn btn-sm"
                                    style={{ color: "var(--bad)" }}
                                    title={action === "restart" ? "重启 Linux 主机" : "关闭 Linux 主机"}
                                    onClick={async () => {
                                      if (!requestLinuxPower(action, h.name || h.host)) return;
                                      try {
                                        let targetTab = liveTab ?? undefined;
                                        if (!targetTab) {
                                          const id = await sshStore.openTab(h);
                                          targetTab = sshStore.get().tabs.find((tab) => tab.id === id);
                                        }
                                        if (!targetTab) {
                                          throw new Error("SSH connection did not open");
                                        }
                                        await sshStore.powerAction(targetTab.id, action);
                                        window.alert(`${action === "restart" ? "重启" : "关机"}命令已被远端接受：${h.name || h.host}`);
                                      } catch (error) {
                                        showSshPowerError(error);
                                      }
                                    }}
                                  >
                                    {action === "restart" ? "重启" : "关机"}
                                  </button>
                                ))}
                                <button
                                  type="button"
                                  className="btn btn-sm"
                                  onClick={() => {
                                    setGroupEditHost(h);
                                    setGroupEditInput(h.group?.trim() || "");
                                  }}
                                >
                                  分组
                                </button>
                                <button type="button" className="btn btn-sm" onClick={() => setEditorHost(h)}>
                                  编辑
                                </button>
                                <button
                                  type="button"
                                  className="btn btn-sm"
                                  style={{ color: "var(--bad)" }}
                                  onClick={() => sshStore.deleteHost(h.id)}
                                >
                                  删除
                                </button>
                              </div>
                            </div>
                          );
                        })}
                      </div>
                    )}
                  </div>
                );
              })}
            </div>
          );
        })()
      )}

      {groupEditHost && (
        <div
          className="modal-backdrop"
          style={{ zIndex: 1260 }}
          onPointerDown={(e) => e.target === e.currentTarget && setGroupEditHost(null)}
        >
          <div
            className="modal"
            style={{
              width: "min(400px, 92vw)",
              background: "var(--surface-modal)",
              color: "var(--text)",
              border: "1px solid var(--line)",
              borderRadius: 24,
              padding: 22,
              display: "flex",
              flexDirection: "column",
              gap: 12,
              textAlign: "left",
            }}
          >
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
              <strong>设置 SSH 分组 · {groupEditHost.name}</strong>
              <button type="button" className="icon-btn" onClick={() => setGroupEditHost(null)}>
                <IconClose size={14} />
              </button>
            </div>
            <input
              className="sp-input"
              autoFocus
              maxLength={40}
              value={groupEditInput}
              onChange={(e) => setGroupEditInput(e.target.value)}
              placeholder="输入分组名（如 生产环境 / Tailscale 节点，留空为未分组）"
              onKeyDown={(e) => {
                if (e.key === "Enter") {
                  sshStore.setHostGroup(groupEditHost.id, groupEditInput.trim() || null);
                  setGroupEditHost(null);
                }
              }}
            />
            {existingGroups.length > 0 && (
              <div style={{ display: "flex", flexWrap: "wrap", gap: 6 }}>
                {existingGroups.map((g) => (
                  <button
                    key={g}
                    type="button"
                    className={`chip-btn ${groupEditInput.trim() === g ? "accent" : ""}`}
                    onClick={() => setGroupEditInput(g)}
                  >
                    {g}
                  </button>
                ))}
              </div>
            )}
            <div style={{ display: "flex", justifyContent: "flex-end", gap: 8, marginTop: 4 }}>
              {groupEditHost.group && (
                <button
                  type="button"
                  className="btn"
                  onClick={() => {
                    sshStore.setHostGroup(groupEditHost.id, null);
                    setGroupEditHost(null);
                  }}
                >
                  移出分组
                </button>
              )}
              <button type="button" className="btn" onClick={() => setGroupEditHost(null)}>
                取消
              </button>
              <button
                type="button"
                className="btn btn-primary"
                onClick={() => {
                  sshStore.setHostGroup(groupEditHost.id, groupEditInput.trim() || null);
                  setGroupEditHost(null);
                }}
              >
                保存
              </button>
            </div>
          </div>
        </div>
      )}

      {renamingGroup && (
        <div
          className="modal-backdrop"
          style={{ zIndex: 1260 }}
          onPointerDown={(e) => e.target === e.currentTarget && setRenamingGroup(null)}
        >
          <div
            className="modal"
            style={{
              width: "min(380px, 92vw)",
              background: "var(--surface-modal)",
              color: "var(--text)",
              border: "1px solid var(--line)",
              borderRadius: 24,
              padding: 22,
              display: "flex",
              flexDirection: "column",
              gap: 12,
              textAlign: "left",
            }}
          >
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
              <strong>编辑分组「{renamingGroup}」</strong>
              <button type="button" className="icon-btn" onClick={() => setRenamingGroup(null)}>
                <IconClose size={14} />
              </button>
            </div>
            <input
              className="sp-input"
              autoFocus
              maxLength={40}
              value={renameGroupInput}
              onChange={(e) => setRenameGroupInput(e.target.value)}
              placeholder="新的分组名称（留空则解散分组）"
              onKeyDown={(e) => {
                if (e.key === "Enter") {
                  sshStore.renameHostGroup(renamingGroup, renameGroupInput);
                  setRenamingGroup(null);
                }
              }}
            />
            <div style={{ display: "flex", justifyContent: "flex-end", gap: 8, marginTop: 4 }}>
              <button
                type="button"
                className="btn"
                onClick={() => {
                  sshStore.renameHostGroup(renamingGroup, "");
                  setRenamingGroup(null);
                }}
              >
                解散分组
              </button>
              <button type="button" className="btn" onClick={() => setRenamingGroup(null)}>
                取消
              </button>
              <button
                type="button"
                className="btn btn-primary"
                onClick={() => {
                  sshStore.renameHostGroup(renamingGroup, renameGroupInput);
                  setRenamingGroup(null);
                }}
              >
                保存
              </button>
            </div>
          </div>
        </div>
      )}

      {editorHost && (
        <SshHostEditorModal
          initial={editorHost}
          onClose={() => setEditorHost(null)}
          onSave={(saved, connectNow) => {
            setEditorHost(null);
            if (connectNow) void sshStore.openTab(saved);
          }}
        />
      )}
    </section>
  );
}

/** 3. 全局多标签 LumeTerm SSH 终端覆盖窗 + 挂起悬浮胶囊（同步全局深浅色，可覆盖在任意远控/页面之上） */
export function GlobalSshDock() {
  const dark = useIsDarkTheme();
  const tabs = useSshStore((s) => s.tabs);
  const activeTabId = useSshStore((s) => s.activeTabId);
  const workspaceOpen = useSshStore((s) => s.workspaceOpen);
  const activeTab = tabs.find((t) => t.id === activeTabId) ?? tabs[0] ?? null;
  const [editorHost, setEditorHost] = useState<Partial<SshHostProfile> | null>(null);
  const [expanded, setExpanded] = useState(false);

  if (tabs.length === 0 && !workspaceOpen) return null;

  // 挂起状态：右下角悬浮快捷恢复胶囊（同步深浅色）
  if (!workspaceOpen && tabs.length > 0) {
    const unread = tabs.some((t) => t.unread);
    const title = activeTab?.title ?? "SSH";
    const dotColor = activeTab?.status === "open" ? "var(--good)" : activeTab?.status === "connecting" ? "var(--ok)" : "var(--bad)";
    return (
      <div
        data-tauri-drag-region="false"
        onClick={() => sshStore.openWorkspace()}
        style={{
          position: "fixed",
          right: "calc(16px + env(safe-area-inset-right, 0px))",
          bottom: IOS
            ? "calc(76px + var(--safe-bottom, env(safe-area-inset-bottom, 0px)))"
            : "calc(20px + env(safe-area-inset-bottom, 0px))",
          zIndex: 1220,
          display: "flex",
          alignItems: "center",
          gap: 8,
          padding: "8px 10px 8px 13px",
          borderRadius: 999,
          background: "var(--pop)",
          backdropFilter: "var(--blur)",
          color: "var(--text)",
          border: `1px solid ${unread ? "var(--accent)" : "var(--line-3)"}`,
          boxShadow: "var(--shadow-soft)",
          cursor: "pointer",
        }}
      >
        <span style={{ width: 8, height: 8, borderRadius: "50%", background: dotColor, flexShrink: 0 }} />
        <IconTerminal size={15} />
        <span style={{ fontSize: 12.5, fontWeight: 600 }}>
          SSH{tabs.length > 1 ? `(${tabs.length})` : ""} · {title}
        </span>
        {unread && (
          <span style={{ width: 6, height: 6, borderRadius: "50%", background: "var(--accent)", flexShrink: 0 }} />
        )}
        <button
          type="button"
          className="icon-btn"
          style={{ width: 22, height: 22, color: "var(--text-3)" }}
          title="关闭全部 SSH"
          onClick={(e) => {
            e.stopPropagation();
            sshStore.closeAllTabs();
          }}
        >
          <IconClose size={13} />
        </button>
      </div>
    );
  }

  return (
    <div
      className="modal-backdrop"
      data-tauri-drag-region="false"
      onPointerDown={(e) => e.target === e.currentTarget && sshStore.minimizeWorkspace()}
      style={{ zIndex: 1220 }}
    >
      <div
        className="modal"
        role="dialog"
        aria-modal="true"
        style={{
          width: IOS || expanded ? "100vw" : "min(1120px, 94vw)",
          height: IOS ? "var(--ios-height, 100dvh)" : expanded ? "94vh" : "min(740px, 88vh)",
          maxWidth: "none",
          padding: 0,
          paddingTop: IOS ? "env(safe-area-inset-top, 0px)" : 0,
          paddingBottom: IOS ? "var(--safe-bottom, 0px)" : 0,
          display: "flex",
          flexDirection: "column",
          overflow: "hidden",
          background: "var(--surface-card)",
          color: "var(--text)",
          border: IOS ? "none" : "1px solid var(--line)",
          borderRadius: IOS ? 0 : expanded ? 14 : 22,
          boxShadow: IOS ? "none" : "var(--shadow)",
        }}
      >
        {/* LumeTerm 顶部多会话标签栏（同步深浅色） */}
        <div
          style={{
            display: "flex",
            alignItems: "center",
            justifyContent: "space-between",
            gap: 8,
            padding: "8px 12px",
            background: "var(--surface-toolbar)",
            borderBottom: "1px solid var(--line-2)",
            flexShrink: 0,
          }}
        >
          <div style={{ display: "flex", alignItems: "center", gap: 5, overflowX: "auto", flex: 1, minWidth: 0 }}>
            {tabs.map((tab) => {
              const isActive = tab.id === activeTab?.id;
              const dotColor =
                tab.status === "open" ? "var(--good)" : tab.status === "connecting" ? "var(--ok)" : "var(--bad)";
              const net = netBadgeStyle(tab.network, dark);
              return (
                <div
                  key={tab.id}
                  onClick={() => sshStore.selectTab(tab.id)}
                  style={{
                    display: "inline-flex",
                    alignItems: "center",
                    gap: 6,
                    padding: "5px 8px 5px 11px",
                    borderRadius: 999,
                    border: "none",
                    background: isActive ? "var(--surface-card)" : "transparent",
                    boxShadow: isActive ? "0 2px 8px rgba(15, 23, 42, 0.08)" : "none",
                    color: isActive ? "var(--text)" : "var(--text-2)",
                    fontSize: 12,
                    cursor: "pointer",
                    whiteSpace: "nowrap",
                    maxWidth: 240,
                  }}
                >
                  <span style={{ width: 7, height: 7, borderRadius: "50%", background: dotColor, flexShrink: 0 }} />
                  <span
                    style={{
                      fontSize: 10,
                      padding: "1px 5px",
                      borderRadius: 4,
                      background: net.bg,
                      color: net.fg,
                      fontWeight: 600,
                    }}
                  >
                    {net.label}
                  </span>
                  <span className="ellipsis" style={{ fontWeight: isActive ? 600 : 400 }}>
                    {tab.title}
                  </span>
                  {tab.unread && !isActive && (
                    <span style={{ width: 6, height: 6, borderRadius: "50%", background: "var(--accent)" }} />
                  )}
                  <button
                    type="button"
                    className="icon-btn"
                    style={{ width: 18, height: 18, color: "var(--text-3)" }}
                    onClick={(e) => {
                      e.stopPropagation();
                      sshStore.closeTab(tab.id);
                    }}
                    title="关闭标签"
                  >
                    <IconClose size={11} />
                  </button>
                </div>
              );
            })}
            <button
              type="button"
              className="btn btn-sm"
              style={{ whiteSpace: "nowrap" }}
              onClick={() =>
                setEditorHost({ name: "", host: "", port: 22, username: "root", authType: "password" })
              }
            >
              + 新建 SSH
            </button>
          </div>

          <div style={{ display: "flex", alignItems: "center", gap: 6, flexShrink: 0 }}>
            <button type="button" className="btn btn-sm" onClick={() => setExpanded((v) => !v)}>
              {expanded ? "还原" : "放大"}
            </button>
            <button
              type="button"
              className="btn btn-sm"
              style={{ color: "var(--accent)" }}
              onClick={() => sshStore.minimizeWorkspace()}
            >
              挂起后台
            </button>
            <button
              type="button"
              className="icon-btn"
              title="关闭当前标签"
              onClick={() => (activeTab ? sshStore.closeTab(activeTab.id) : sshStore.minimizeWorkspace())}
            >
              <IconClose size={15} />
            </button>
          </div>
        </div>

        {activeTab && <SshTabTerminalPane key={activeTab.id} tab={activeTab} dark={dark} />}
      </div>

      {editorHost && (
        <SshHostEditorModal
          initial={editorHost}
          onClose={() => setEditorHost(null)}
          onSave={(saved, connectNow) => {
            setEditorHost(null);
            if (connectNow) void sshStore.openTab(saved);
          }}
        />
      )}
    </div>
  );
}

/** 单个 LumeTerm xterm.js 终端标签页（实时响应全局深浅色切换） */
function SshTabTerminalPane({ tab, dark }: { tab: SshTabSession; dark: boolean }) {
  const t = useT();
  const [engine, setEngine] = useState<typeof import("../lib/xterm") | null>(null);
  const [loadError, setLoadError] = useState(false);
  const hostRef = useRef<HTMLDivElement>(null);
  const termRef = useRef<Terminal | null>(null);
  const fitRef = useRef<FitAddon | null>(null);
  const searchRef = useRef<SearchAddon | null>(null);

  const [fontSize, setFontSize] = useState(13);
  const [searchOpen, setSearchOpen] = useState(false);
  const [searchQuery, setSearchQuery] = useState("");
  const [sftpOpen, setSftpOpen] = useState(false);
  const [pendingPower, setPendingPower] = useState<SshPowerAction | null>(null);
  const [powerBusy, setPowerBusy] = useState(false);
  const [smartBarOpen, setSmartBarOpen] = useState(true);
  const [cmdInput, setCmdInput] = useState("");
  const [historyIdx, setHistoryIdx] = useState(-1);
  const [remoteEntries, setRemoteEntries] = useState<RemoteDirEntry[]>([]);
  const dirCacheRef = useRef<Map<string, RemoteDirEntry[]>>(new Map());
  const inputRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    if (loadError || engine) return;
    let active = true;
    void import("../lib/xterm").then(
      (module) => { if (active) setEngine(module); },
      () => { if (active) setLoadError(true); },
    );
    return () => { active = false; };
  }, [engine, loadError]);

  useEffect(() => {
    const container = hostRef.current;
    if (!container || !engine) return;
    const { Terminal, FitAddon, WebLinksAddon, SearchAddon } = engine;

    const term = new Terminal({
      fontFamily: "var(--mono), ui-monospace, 'Cascadia Mono', Consolas, monospace",
      fontSize,
      lineHeight: 1.32,
      cursorBlink: true,
      scrollback: 5000,
      theme: dark ? XTERM_DARK : XTERM_LIGHT,
      allowProposedApi: true,
    });
    const fit = new FitAddon();
    const links = new WebLinksAddon();
    const search = new SearchAddon();
    term.loadAddon(fit);
    term.loadAddon(links);
    term.loadAddon(search);
    term.open(container);
    fit.fit();
    term.focus();

    termRef.current = term;
    fitRef.current = fit;
    searchRef.current = search;

    const onDataDisp = term.onData((data) => sshStore.sendInput(tab.id, data));
    const onResizeDisp = term.onResize(({ cols, rows }) => sshStore.resizeTab(tab.id, cols, rows));
    const unsubOut = sshStore.subscribeOutput(tab.id, (bytes) => term.write(bytes));

    const ro = new ResizeObserver(() => {
      try {
        fit.fit();
      } catch {
        // 忽略隐藏时尺寸异常
      }
    });
    ro.observe(container);
    sshStore.resizeTab(tab.id, term.cols, term.rows);

    return () => {
      ro.disconnect();
      unsubOut();
      onDataDisp.dispose();
      onResizeDisp.dispose();
      term.dispose();
      termRef.current = null;
      fitRef.current = null;
      searchRef.current = null;
    };
  }, [tab.id, engine]);

  // 动态同步全局深浅色到 xterm.js 画布
  useEffect(() => {
    const term = termRef.current;
    if (!term) return;
    term.options.theme = dark ? XTERM_DARK : XTERM_LIGHT;
  }, [dark]);

  useEffect(() => {
    const term = termRef.current;
    if (!term) return;
    term.options.fontSize = fontSize;
    fitRef.current?.fit();
  }, [fontSize]);

  const pathQuery = useMemo(
    () => extractRemotePathQuery(cmdInput, tab.cwd === "~" ? "." : tab.cwd, false),
    [cmdInput, tab.cwd],
  );

  useEffect(() => {
    if (!pathQuery || tab.status !== "open" || !smartBarOpen) {
      setRemoteEntries([]);
      return;
    }
    const key = pathQuery.dirPath;
    const cached = dirCacheRef.current.get(key);
    if (cached) {
      setRemoteEntries(cached);
      return;
    }
    let cancelled = false;
    const timer = window.setTimeout(async () => {
      const resp = await sshStore.sftpCall(tab.id, { op: "list", path: pathQuery.dirPath });
      if (cancelled) return;
      if (resp.kind === "listing") {
        const list = resp.entries.map((e) => ({ name: e.name, isDir: e.isDir }));
        dirCacheRef.current.set(key, list);
        setRemoteEntries(list);
      } else {
        setRemoteEntries([]);
      }
    }, 150);
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [pathQuery, tab.id, tab.status, smartBarOpen]);

  const suggestions = useMemo(
    () => computeTerminalSuggestions(cmdInput, false, tab.history, pathQuery, remoteEntries, 10),
    [cmdInput, tab.history, pathQuery, remoteEntries],
  );
  const inlineGhost = useMemo(() => computeInlineGhost(cmdInput, suggestions), [cmdInput, suggestions]);

  const applySuggestion = useCallback((s: TermSuggestion) => {
    setCmdInput(s.insertText);
    setHistoryIdx(-1);
    requestAnimationFrame(() => {
      const el = inputRef.current;
      if (!el) return;
      el.focus();
      const pos = s.cursorPos ?? s.insertText.length;
      el.setSelectionRange(pos, pos);
    });
  }, []);

  const submitSmartCmd = () => {
    if (tab.status !== "open") return;
    sshStore.sendInput(tab.id, `${cmdInput}\r`);
    const nextCwd = predictCwdAfterCommand(tab.cwd, cmdInput, false);
    if (nextCwd !== tab.cwd) dirCacheRef.current.clear();
    sshStore.recordHistory(tab.id, cmdInput, nextCwd);
    setCmdInput("");
    setHistoryIdx(-1);
  };

  const probe = tab.probe;
  const memPct = probe && probe.memTotalMb > 0 ? Math.round((probe.memUsedMb / probe.memTotalMb) * 100) : 0;

  return (
    <div style={{ flex: 1, minHeight: 0, display: "flex", flexDirection: "column" }}>
      {/* LumeTerm 实时主机探针 + 工具条 */}
      <div
        style={{
          display: "flex",
          alignItems: "center",
          justifyContent: "space-between",
          gap: 8,
          padding: "6px 12px",
          background: "var(--surface-foot)",
          borderBottom: "1px solid var(--line)",
          fontSize: 11.5,
          flexWrap: "wrap",
        }}
      >
        <div style={{ display: "flex", alignItems: "center", gap: 10, minWidth: 0, flexWrap: "wrap" }}>
          <span className="mono" style={{ color: "var(--accent)", fontWeight: 600 }}>
            {tab.profile.username}@{tab.profile.host}:{tab.profile.port}
          </span>
          {probe ? (
            <div style={{ display: "inline-flex", alignItems: "center", gap: 8, color: "var(--text-2)" }} className="mono">
              <span style={{ color: probe.cpuPct > 80 ? "var(--bad)" : "var(--good)", fontWeight: 600 }}>
                CPU {probe.cpuPct.toFixed(0)}%
              </span>
              <span style={{ color: memPct > 85 ? "var(--bad)" : "var(--accent)" }}>
                RAM {(probe.memUsedMb / 1024).toFixed(1)}/{(probe.memTotalMb / 1024).toFixed(1)}G
              </span>
              <span style={{ color: "var(--ok)" }}>Load {probe.load1.toFixed(2)}</span>
              <span>Disk {probe.diskPct}%</span>
              <span style={{ color: "var(--text-3)" }}>Up {probe.uptime}</span>
            </div>
          ) : (
            <span style={{ color: tab.error ? "var(--bad)" : "var(--text-3)" }}>
              {tab.status === "connecting" ? "正在建立 SSH 连接..." : tab.error || "已连接"}
            </span>
          )}
        </div>

        <div style={{ display: "flex", alignItems: "center", gap: 6 }}>
          {(["restart", "shutdown"] as const).map((action) => (
            <button
              key={action}
              type="button"
              className="btn btn-sm"
              style={{ color: "var(--bad)" }}
              disabled={tab.status !== "open" || tab.sid == null || powerBusy}
              title={action === "restart" ? "重启此 Linux SSH 主机" : "关闭此 Linux SSH 主机"}
              onClick={() => setPendingPower(action)}
            >
              {action === "restart" ? "重启主机" : "关闭主机"}
            </button>
          ))}
          <button
            type="button"
            className={`btn btn-sm ${sftpOpen ? "btn-primary" : ""}`}
            onClick={() => setSftpOpen((v) => !v)}
          >
            SFTP 文件
          </button>
          <button
            type="button"
            className={`btn btn-sm ${smartBarOpen ? "btn-primary" : ""}`}
            onClick={() => setSmartBarOpen((v) => !v)}
          >
            补全栏
          </button>
          <button type="button" className="btn btn-sm" onClick={() => setSearchOpen((v) => !v)}>
            查找
          </button>
          <button type="button" className="btn btn-sm" onClick={() => setFontSize((s) => (s >= 17 ? 11 : s + 1))}>
            {fontSize}px
          </button>
          <button
            type="button"
            className="btn btn-sm"
            onClick={() => {
              termRef.current?.clear();
              sshStore.clearBacklog(tab.id);
              sshStore.sendInput(tab.id, "\x0c");
            }}
          >
            清屏
          </button>
          <button
            type="button"
            className="icon-btn"
            title="重连 SSH"
            onClick={() => void sshStore.reconnectTab(tab.id, termRef.current?.cols ?? 110, termRef.current?.rows ?? 32)}
          >
            <IconRefresh size={14} />
          </button>
        </div>
      </div>

      {searchOpen && (
        <div
          style={{
            display: "flex",
            alignItems: "center",
            gap: 6,
            padding: "5px 12px",
            background: "var(--surface-toolbar)",
            borderBottom: "1px solid var(--line)",
          }}
        >
          <input
            value={searchQuery}
            onChange={(e) => {
              setSearchQuery(e.target.value);
              if (e.target.value) searchRef.current?.findNext(e.target.value);
            }}
            onKeyDown={(e) => {
              if (e.key === "Enter") {
                if (e.shiftKey) searchRef.current?.findPrevious(searchQuery);
                else searchRef.current?.findNext(searchQuery);
              } else if (e.key === "Escape") {
                setSearchOpen(false);
              }
            }}
            placeholder="在终端输出中搜索..."
            className="sp-input"
            style={{ width: 240, height: 28, fontSize: 12, padding: "0 8px" }}
          />
          <button type="button" className="btn btn-sm" onClick={() => searchRef.current?.findPrevious(searchQuery)}>
            上一个
          </button>
          <button type="button" className="btn btn-sm" onClick={() => searchRef.current?.findNext(searchQuery)}>
            下一个
          </button>
          <button type="button" className="icon-btn" onClick={() => setSearchOpen(false)}>
            <IconClose size={13} />
          </button>
        </div>
      )}

      {/* 中间区域：xterm.js 终端（跟随全局深浅色） + 可选 SFTP 侧边抽屉 */}
      <div style={{ flex: 1, minHeight: 0, display: "flex" }}>
        {!engine && (loadError
          ? <button type="button" className="btn" onClick={() => setLoadError(false)}>{t("update.retry")}</button>
          : <span className="spinner" role="status" aria-label={t("terminal.title")} />)}
        <div
          ref={hostRef}
          style={{
            flex: 1,
            minWidth: 0,
            minHeight: 0,
            padding: "8px 10px",
            background: dark ? XTERM_DARK.background : XTERM_LIGHT.background,
          }}
        />
        {sftpOpen && (
          <SftpSideDrawer
            tabId={tab.id}
            onCd={(path) => {
              sshStore.sendInput(tab.id, `cd "${path}"\r`);
              sshStore.recordHistory(tab.id, `cd "${path}"`, path);
              termRef.current?.focus();
            }}
          />
        )}
      </div>

      {/* Fish + Fig 成熟智能补全栏（同步深浅色） */}
      {smartBarOpen && (
        <div style={{ borderTop: "1px solid var(--line-2)", background: "var(--surface-toolbar)" }}>
          {suggestions.length > 0 && (
            <div
              style={{
                display: "flex",
                alignItems: "center",
                gap: 6,
                padding: "5px 10px",
                overflowX: "auto",
                background: "var(--surface-foot)",
                borderBottom: "1px solid var(--line)",
              }}
            >
              {suggestions.map((s) => {
                const badge =
                  s.kind === "dir"
                    ? { label: "DIR", bg: dark ? "#1e3a5f" : "#dbeafe", fg: dark ? "#93c5fd" : "#1d4ed8" }
                    : s.kind === "file"
                      ? { label: "FILE", bg: dark ? "#164e63" : "#cffafe", fg: dark ? "#67e8f9" : "#0e7490" }
                      : s.kind === "history"
                        ? { label: "HIST", bg: dark ? "#451a03" : "#fef3c7", fg: dark ? "#fcd34d" : "#b45309" }
                        : s.kind === "flag"
                          ? { label: "FLAG", bg: dark ? "#064e3b" : "#d1fae5", fg: dark ? "#6ee7b7" : "#047857" }
                          : s.kind === "subcmd"
                            ? { label: "SUB", bg: dark ? "#3b0764" : "#ede9fe", fg: dark ? "#d8b4fe" : "#6d28d9" }
                            : { label: "CMD", bg: "var(--glass-2)", fg: "var(--text-2)" };
                return (
                  <button
                    key={`${s.kind}-${s.insertText}`}
                    type="button"
                    onMouseDown={(e) => {
                      e.preventDefault();
                      applySuggestion(s);
                    }}
                    style={{
                      display: "inline-flex",
                      alignItems: "center",
                      gap: 5,
                      padding: "3px 8px",
                      borderRadius: 7,
                      background: "var(--surface-card)",
                      border: "1px solid var(--line-2)",
                      color: "var(--text)",
                      cursor: "pointer",
                      whiteSpace: "nowrap",
                      fontSize: 11.5,
                    }}
                  >
                    <span
                      style={{
                        fontSize: 9.5,
                        fontWeight: 700,
                        padding: "1px 4px",
                        borderRadius: 4,
                        background: badge.bg,
                        color: badge.fg,
                      }}
                    >
                      {badge.label}
                    </span>
                    <span className="mono">{s.label}</span>
                    {s.hint && s.kind !== "history" && (
                      <span style={{ color: "var(--text-3)", fontSize: 10.5 }}>{s.hint}</span>
                    )}
                  </button>
                );
              })}
            </div>
          )}

          <form
            onSubmit={(e) => {
              e.preventDefault();
              submitSmartCmd();
            }}
            style={{
              display: "flex",
              alignItems: "center",
              gap: 8,
              padding: "7px 10px",
            }}
          >
            <span className="mono" style={{ color: "var(--good)", fontWeight: 700, fontSize: 12 }}>
              $
            </span>
            <div style={{ position: "relative", flex: 1, height: 34 }}>
              {inlineGhost && (
                <div
                  className="mono"
                  aria-hidden="true"
                  style={{
                    position: "absolute",
                    inset: 0,
                    display: "flex",
                    alignItems: "center",
                    padding: "0 10px",
                    fontSize: 12.5,
                    pointerEvents: "none",
                    whiteSpace: "pre",
                    overflow: "hidden",
                  }}
                >
                  <span style={{ visibility: "hidden" }}>{cmdInput}</span>
                  <span style={{ color: "var(--text-3)" }}>{inlineGhost}</span>
                </div>
              )}
              <input
                ref={inputRef}
                value={cmdInput}
                onChange={(e) => {
                  setCmdInput(e.target.value);
                  setHistoryIdx(-1);
                }}
                onKeyDown={(e) => {
                  if ((e.key === "Tab" || (e.key === "ArrowRight" && inputRef.current?.selectionStart === cmdInput.length)) && inlineGhost) {
                    e.preventDefault();
                    setCmdInput(cmdInput + inlineGhost);
                    return;
                  }
                  if (e.key === "Tab") {
                    e.preventDefault();
                    if (cmdInput.trim() && suggestions.length > 0) applySuggestion(suggestions[0]);
                    else sshStore.sendInput(tab.id, "\t");
                  } else if (e.key === "ArrowUp" && tab.history.length > 0) {
                    e.preventDefault();
                    const nextIdx = Math.min(historyIdx + 1, tab.history.length - 1);
                    setHistoryIdx(nextIdx);
                    setCmdInput(tab.history[nextIdx]);
                  } else if (e.key === "ArrowDown" && historyIdx >= 0) {
                    e.preventDefault();
                    const nextIdx = historyIdx - 1;
                    setHistoryIdx(nextIdx);
                    setCmdInput(nextIdx >= 0 ? tab.history[nextIdx] : "");
                  }
                }}
                placeholder="智能补全命令栏（→ / Tab 接受幽灵建议，亦可直接点击上方终端键盘输入）"
                className="mono"
                style={{
                  position: "relative",
                  width: "100%",
                  height: "100%",
                  background: "var(--well)",
                  color: "var(--text)",
                  border: "1px solid var(--line-2)",
                  borderRadius: 7,
                  padding: "0 10px",
                  fontSize: 12.5,
                  outline: "none",
                }}
              />
            </div>
            <button
              type="submit"
              className="btn btn-sm btn-primary"
              style={{ height: 34, padding: "0 14px" }}
              disabled={tab.status !== "open"}
            >
              发送
            </button>
          </form>
        </div>
      )}

      {IOS && tab.status === "open" && (
        <div className="ios-term-keys">
          {[
            { label: "Esc", seq: "\x1b" },
            { label: "Tab", seq: "\t" },
            { label: "Ctrl+C", seq: "\x03" },
            { label: "Ctrl+D", seq: "\x04" },
            { label: "↑", seq: "\x1b[A" },
            { label: "↓", seq: "\x1b[B" },
            { label: "←", seq: "\x1b[D" },
            { label: "→", seq: "\x1b[C" },
            { label: "/", seq: "/" },
            { label: "-", seq: "-" },
            { label: "|", seq: "|" },
            { label: "~", seq: "~" },
            { label: "清屏", seq: "\x0c" },
          ].map((k) => (
            <button
              key={k.label}
              type="button"
              className="ios-term-key"
              onClick={() => sshStore.sendInput(tab.id, k.seq)}
            >
              {k.label}
            </button>
          ))}
        </div>
      )}

      {pendingPower && (
        <div
          className="modal-backdrop"
          style={{ zIndex: 1300 }}
          onPointerDown={(e) => e.target === e.currentTarget && !powerBusy && setPendingPower(null)}
        >
          <div className="modal" style={{ maxWidth: 380 }}>
            <h3>{pendingPower === "restart" ? "确认重启主机" : "确认关闭主机"}</h3>
            <p className="muted small">
              确认{pendingPower === "restart" ? "重启" : "关机"} Linux 主机“{tab.profile.name || tab.profile.host}”吗？此操作会中断该主机上的服务。
            </p>
            <div className="modal-actions">
              <button type="button" className="ghost-btn" disabled={powerBusy} onClick={() => setPendingPower(null)}>
                取消
              </button>
              <button
                type="button"
                className="primary-btn compact"
                style={{ background: "var(--bad)" }}
                disabled={powerBusy}
                onClick={async () => {
                  const action = pendingPower;
                  const hostName = tab.profile.name || tab.profile.host;
                  setPowerBusy(true);
                  try {
                    await sshStore.powerAction(tab.id, action);
                    setPendingPower(null);
                    store.showToast(`${action === "restart" ? "重启" : "关机"}命令已被远端接受：${hostName}`, true);
                  } catch (error) {
                    setPendingPower(null);
                    showSshPowerError(error);
                  } finally {
                    setPowerBusy(false);
                  }
                }}
              >
                {powerBusy ? "正在发送…" : pendingPower === "restart" ? "确认重启" : "确认关机"}
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}

/** 嵌入式 SFTP 侧边文件管理器（同步深浅色） */
function SftpSideDrawer({ tabId, onCd }: { tabId: string; onCd: (path: string) => void }) {
  const [cwd, setCwd] = useState("~");
  const [entries, setEntries] = useState<SftpEntry[]>([]);
  const [loading, setLoading] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  const uploadInputRef = useRef<HTMLInputElement>(null);

  const loadDir = useCallback(
    async (path: string) => {
      setLoading(true);
      setErr(null);
      const resp = await sshStore.sftpCall(tabId, { op: "list", path });
      setLoading(false);
      if (resp.kind === "listing") {
        setCwd(resp.cwd);
        setEntries(resp.entries);
      } else if (resp.kind === "err") {
        setErr(resp.message);
      }
    },
    [tabId],
  );

  useEffect(() => {
    void loadDir("~");
  }, [loadDir]);

  const downloadFile = async (entry: SftpEntry) => {
    const chunks: Uint8Array[] = [];
    let offset = 0;
    while (true) {
      const r = await sshStore.sftpCall(tabId, { op: "read", path: entry.path, offset, len: 192 * 1024 });
      if (r.kind !== "data") {
        setErr(r.kind === "err" ? r.message : "download failed");
        return;
      }
      const b = b64ToBytes(r.data);
      if (b.length > 0) {
        chunks.push(b);
        offset += b.length;
      }
      if (r.eof || b.length === 0) break;
    }
    const blob = new Blob(chunks as BlobPart[]);
    await saveDownload(blob, entry.name).catch((e) => setErr(String(e)));
  };

  const uploadFiles = async (files: FileList | null) => {
    if (!files || files.length === 0) return;
    setLoading(true);
    for (const file of Array.from(files)) {
      const buf = new Uint8Array(await file.arrayBuffer());
      const remotePath = cwd === "/" ? `/${file.name}` : `${cwd.replace(/\/+$/, "")}/${file.name}`;
      let offset = 0;
      if (buf.length === 0) {
        await sshStore.sftpCall(tabId, { op: "write", path: remotePath, offset: 0, data: "", truncate: true });
      } else {
        while (offset < buf.length) {
          const slice = buf.subarray(offset, Math.min(buf.length, offset + 192 * 1024));
          const r = await sshStore.sftpCall(tabId, {
            op: "write",
            path: remotePath,
            offset,
            data: bytesToB64(slice),
            truncate: offset === 0,
          });
          if (r.kind === "err") {
            setErr(r.message);
            break;
          }
          offset += slice.length;
        }
      }
    }
    await loadDir(cwd);
  };

  const parentDir = () => {
    if (cwd === "/" || cwd === "~") return "/";
    const idx = cwd.replace(/\/+$/, "").lastIndexOf("/");
    return idx <= 0 ? "/" : cwd.slice(0, idx);
  };

  return (
    <div
      style={
        IOS
          ? {
              position: "absolute",
              inset: 0,
              zIndex: 30,
              background: "var(--surface-toolbar)",
              display: "flex",
              flexDirection: "column",
              minHeight: 0,
            }
          : {
              width: 300,
              borderLeft: "1px solid var(--line-2)",
              background: "var(--surface-toolbar)",
              display: "flex",
              flexDirection: "column",
              minHeight: 0,
            }
      }
    >
      <div
        style={{
          display: "flex",
          alignItems: "center",
          gap: 6,
          padding: "8px 10px",
          borderBottom: "1px solid var(--line)",
          fontSize: 12,
        }}
      >
        <button type="button" className="btn btn-sm" onClick={() => void loadDir(parentDir())}>
          上级
        </button>
        <span className="mono ellipsis" style={{ flex: 1, color: "var(--accent)" }} title={cwd}>
          {cwd}
        </span>
        <button type="button" className="btn btn-sm" onClick={() => onCd(cwd)} title="终端切换到此目录">
          cd
        </button>
        <button type="button" className="btn btn-sm" onClick={() => uploadInputRef.current?.click()}>
          上传
        </button>
        <input
          ref={uploadInputRef}
          type="file"
          multiple
          style={{ display: "none" }}
          onChange={(e) => {
            void uploadFiles(e.target.files);
            e.target.value = "";
          }}
        />
      </div>

      {err && <div style={{ padding: "6px 10px", color: "var(--bad)", fontSize: 11.5 }}>{err}</div>}
      <div style={{ flex: 1, overflowY: "auto", padding: 6, display: "flex", flexDirection: "column", gap: 3 }}>
        {loading && entries.length === 0 && (
          <div style={{ padding: 12, color: "var(--text-3)", fontSize: 12 }}>加载中...</div>
        )}
        {entries.map((entry) => (
          <div
            key={entry.path}
            style={{
              display: "flex",
              alignItems: "center",
              justifyContent: "space-between",
              gap: 6,
              padding: "6px 10px",
              borderRadius: 10,
              background: "var(--surface-card)",
              border: "none",
              fontSize: 12,
              cursor: entry.isDir ? "pointer" : "default",
            }}
            onClick={() => entry.isDir && void loadDir(entry.path)}
          >
            <span className="mono ellipsis" style={{ flex: 1, color: entry.isDir ? "var(--accent)" : "var(--text)" }}>
              {entry.isDir ? `📁 ${entry.name}` : entry.name}
            </span>
            {!entry.isDir && (
              <>
                <span style={{ color: "var(--text-3)", fontSize: 10.5, flexShrink: 0 }}>{fmtBytes(entry.size)}</span>
                <button
                  type="button"
                  className="btn btn-sm"
                  style={{ height: 22, padding: "0 6px", fontSize: 10.5 }}
                  onClick={(e) => {
                    e.stopPropagation();
                    void downloadFile(entry);
                  }}
                >
                  下载
                </button>
              </>
            )}
          </div>
        ))}
      </div>
    </div>
  );
}

/** 新增/编辑 SSH 主机弹窗（完全使用全局主题变量） */
export function SshHostEditorModal({
  initial,
  onClose,
  onSave,
}: {
  initial: Partial<SshHostProfile>;
  onClose: () => void;
  onSave: (saved: SshHostProfile, connectNow: boolean) => void;
}) {
  const [name, setName] = useState(initial.name ?? "");
  const [group, setGroup] = useState(initial.group ?? "");
  const [host, setHost] = useState(initial.host ?? "");
  const [port, setPort] = useState(String(initial.port ?? 22));
  const [username, setUsername] = useState(initial.username ?? "root");
  const [authType, setAuthType] = useState<SshAuthType>(initial.authType ?? "password");
  const [password, setPassword] = useState(initial.password ?? "");
  const [privateKey, setPrivateKey] = useState(initial.privateKey ?? "");
  const [passphrase, setPassphrase] = useState(initial.passphrase ?? "");
  const [useJump, setUseJump] = useState(!!initial.jump);
  const [jumpHost, setJumpHost] = useState(initial.jump?.host ?? "");
  const [jumpPort, setJumpPort] = useState(String(initial.jump?.port ?? 22));
  const [jumpUser, setJumpUser] = useState(initial.jump?.username ?? "root");
  const [jumpPassword, setJumpPassword] = useState(initial.jump?.password ?? "");
  const [jumpPrivateKey, setJumpPrivateKey] = useState(initial.jump?.privateKey ?? "");
  const [jumpPassphrase, setJumpPassphrase] = useState(initial.jump?.passphrase ?? "");
  const needsCredentialEntry = Boolean(
    initial.id &&
      ((authType === "password" && !password.trim()) ||
        (authType === "key" && !privateKey.trim()) ||
        (useJump && !jumpPassword.trim() && !jumpPrivateKey.trim())),
  );

  const save = (connectNow: boolean) => {
    if (!host.trim()) return;
    const saved = sshStore.saveHost({
      id: initial.id,
      name: name.trim() || `${username.trim() || "root"}@${host.trim()}`,
      group: group.trim() || null,
      host: host.trim(),
      port: Number.parseInt(port, 10) || 22,
      username: username.trim() || "root",
      authType,
      password: authType === "password" ? password : undefined,
      privateKey: authType === "key" ? privateKey : undefined,
      passphrase: authType === "key" ? passphrase : undefined,
      jump:
        useJump && jumpHost.trim()
          ? {
              host: jumpHost.trim(),
              port: Number.parseInt(jumpPort, 10) || 22,
              username: jumpUser.trim() || "root",
              password: jumpPassword || undefined,
              privateKey: jumpPrivateKey || undefined,
              passphrase: jumpPassphrase || undefined,
            }
          : null,
    });
    onSave(saved, connectNow);
  };

  const allHosts = useSshStore((s) => s.hosts);
  const existingGroups = useMemo(
    () =>
      Array.from(new Set(allHosts.map((h) => h.group?.trim() || "").filter(Boolean))).sort((a, b) =>
        a.localeCompare(b, "zh-CN"),
      ),
    [allHosts],
  );

  return (
    <div className="modal-backdrop" style={{ zIndex: 1260 }} onPointerDown={(e) => e.target === e.currentTarget && onClose()}>
      <div
        className="modal"
        style={{
          width: "min(520px, 92vw)",
          background: "var(--surface-modal)",
          color: "var(--text)",
          border: "1px solid var(--line)",
          borderRadius: 24,
          padding: 24,
          display: "flex",
          flexDirection: "column",
          gap: 14,
          textAlign: "left",
        }}
      >
        <div style={{ display: "flex", justifyContent: "space-between", alignItems: "flex-start", gap: 12 }}>
          <div style={{ display: "flex", alignItems: "center", gap: 10 }}>
            <div
              style={{
                width: 36,
                height: 36,
                borderRadius: 12,
                background: "color-mix(in srgb, var(--accent) 13%, transparent)",
                border: "none",
                display: "flex",
                alignItems: "center",
                justifyContent: "center",
                color: "var(--accent)",
                flexShrink: 0,
              }}
            >
              <IconTerminal size={17} />
            </div>
            <div>
              <div style={{ fontSize: 15, fontWeight: 600, color: "var(--text)", lineHeight: 1.25 }}>
                {initial.id ? "编辑 SSH 主机" : "添加 SSH 主机"}
              </div>
              <div style={{ fontSize: 11.5, color: "var(--text-3)", marginTop: 2 }}>
                地址和分组可跨端同步，SSH 登录凭据只保存在此设备
              </div>
            </div>
          </div>
          <button type="button" className="icon-btn" onClick={onClose}>
            <IconClose size={15} />
          </button>
        </div>

        <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 10 }}>
          <label className="sp-input-group">
            <span style={{ color: "var(--text-2)", fontWeight: 500 }}>备注名称</span>
            <input
              value={name}
              onChange={(e) => setName(e.target.value)}
              placeholder="如 生产 Linux / 开发机"
              className="sp-input"
              style={{ height: 36 }}
            />
          </label>
          <label className="sp-input-group">
            <span style={{ color: "var(--text-2)", fontWeight: 500 }}>所属分组（可选）</span>
            <input
              value={group}
              onChange={(e) => setGroup(e.target.value)}
              placeholder="如 生产环境 / 实验室"
              maxLength={40}
              className="sp-input"
              style={{ height: 36 }}
            />
          </label>
        </div>

        {needsCredentialEntry && (
          <div style={{ fontSize: 12, lineHeight: 1.45, color: "var(--accent)" }}>
            此设备尚未保存该主机的登录凭据，请输入密码或私钥后连接。
          </div>
        )}

        {existingGroups.length > 0 && (
          <div style={{ display: "flex", flexWrap: "wrap", gap: 6, marginTop: -6 }}>
            {existingGroups.map((g) => (
              <button
                key={g}
                type="button"
                className={`chip-btn ${group.trim() === g ? "accent" : ""}`}
                onClick={() => setGroup(g)}
              >
                {g}
              </button>
            ))}
          </div>
        )}

        <div style={{ display: "grid", gridTemplateColumns: "1fr 92px", gap: 10 }}>
          <label className="sp-input-group">
            <span style={{ color: "var(--text-2)", fontWeight: 500 }}>主机地址</span>
            <input
              value={host}
              onChange={(e) => setHost(e.target.value)}
              placeholder="100.x.y.z / *.ts.net / 域名"
              className="sp-input mono"
              style={{ height: 36 }}
            />
          </label>
          <label className="sp-input-group">
            <span style={{ color: "var(--text-2)", fontWeight: 500 }}>端口</span>
            <input
              value={port}
              onChange={(e) => setPort(e.target.value)}
              placeholder="22"
              className="sp-input mono"
              style={{ height: 36 }}
            />
          </label>
        </div>

        <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 10 }}>
          <label className="sp-input-group">
            <span style={{ color: "var(--text-2)", fontWeight: 500 }}>登录用户名</span>
            <input
              value={username}
              onChange={(e) => setUsername(e.target.value)}
              placeholder="root / ubuntu / azureuser"
              className="sp-input mono"
              style={{ height: 36 }}
            />
          </label>
          <div className="sp-input-group">
            <span style={{ color: "var(--text-2)", fontWeight: 500 }}>认证方式</span>
            <div className="segmented" style={{ height: 36, alignItems: "center" }}>
              {(
                [
                  { id: "password", label: "密码" },
                  { id: "none", label: "TS 免密" },
                  { id: "key", label: "私钥" },
                ] as { id: SshAuthType; label: string }[]
              ).map((opt) => (
                <button
                  key={opt.id}
                  type="button"
                  className={authType === opt.id ? "active" : ""}
                  style={{ padding: "4px 6px", fontSize: 12 }}
                  onClick={() => setAuthType(opt.id)}
                >
                  {opt.label}
                </button>
              ))}
            </div>
          </div>
        </div>

        {authType === "password" && (
          <label className="sp-input-group">
            <span style={{ color: "var(--text-2)", fontWeight: 500 }}>SSH 密码</span>
            <input
              type="password"
              value={password}
              onChange={(e) => setPassword(e.target.value)}
              placeholder="输入登录密码"
              className="sp-input"
              style={{ height: 36 }}
            />
          </label>
        )}
        {authType === "key" && (
          <div style={{ display: "flex", flexDirection: "column", gap: 10 }}>
            <label className="sp-input-group">
              <span style={{ color: "var(--text-2)", fontWeight: 500 }}>OpenSSH 私钥 (PEM / PPK)</span>
              <textarea
                rows={4}
                value={privateKey}
                onChange={(e) => setPrivateKey(e.target.value)}
                placeholder="-----BEGIN OPENSSH PRIVATE KEY-----"
                className="sp-input mono"
                style={{ fontSize: 11.5 }}
              />
            </label>
            <label className="sp-input-group">
              <span style={{ color: "var(--text-2)", fontWeight: 500 }}>私钥口令（可选）</span>
              <input
                type="password"
                value={passphrase}
                onChange={(e) => setPassphrase(e.target.value)}
                placeholder="无口令可留空"
                className="sp-input"
                style={{ height: 36 }}
              />
            </label>
          </div>
        )}

        <label
          style={{
            display: "flex",
            alignItems: "center",
            justifyContent: "space-between",
            padding: "10px 14px",
            borderRadius: 14,
            background: "var(--well)",
            border: "none",
            fontSize: 12.5,
            color: "var(--text-2)",
            cursor: "pointer",
          }}
        >
          <span>通过跳板机 (JumpHost / ProxyJump) 连接</span>
          <input
            type="checkbox"
            className="switch"
            checked={useJump}
            onChange={(e) => setUseJump(e.target.checked)}
          />
        </label>
        {useJump && (
          <div style={{ display: "flex", flexDirection: "column", gap: 8, padding: 14, borderRadius: 14, background: "var(--well)", border: "none" }}>
            <div style={{ display: "grid", gridTemplateColumns: "1fr 84px", gap: 8 }}>
              <input value={jumpHost} onChange={(e) => setJumpHost(e.target.value)} placeholder="跳板机 Host" className="sp-input mono" style={{ height: 34 }} />
              <input value={jumpPort} onChange={(e) => setJumpPort(e.target.value)} placeholder="22" className="sp-input mono" style={{ height: 34 }} />
            </div>
            <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 8 }}>
              <input value={jumpUser} onChange={(e) => setJumpUser(e.target.value)} placeholder="跳板机用户" className="sp-input mono" style={{ height: 34 }} />
              <input type="password" value={jumpPassword} onChange={(e) => setJumpPassword(e.target.value)} placeholder="跳板机密码" className="sp-input" style={{ height: 34 }} />
            </div>
            <textarea
              rows={3}
              value={jumpPrivateKey}
              onChange={(e) => setJumpPrivateKey(e.target.value)}
              placeholder="跳板机私钥（可选）"
              className="sp-input mono"
              style={{ fontSize: 11.5 }}
            />
            <input
              type="password"
              value={jumpPassphrase}
              onChange={(e) => setJumpPassphrase(e.target.value)}
              placeholder="跳板机私钥口令（可选）"
              className="sp-input"
              style={{ height: 34 }}
            />
          </div>
        )}

        <div
          style={{
            display: "flex",
            justifyContent: "flex-end",
            gap: 8,
            paddingTop: 6,
          }}
        >
          <button type="button" className="btn" onClick={onClose}>
            取消
          </button>
          <button type="button" className="btn btn-tonal" onClick={() => save(false)}>
            仅保存
          </button>
          <button type="button" className="btn btn-primary" disabled={!host.trim()} onClick={() => save(true)}>
            保存并连接
          </button>
        </div>
      </div>
    </div>
  );
}
