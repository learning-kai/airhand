// 桌面端跨平台 SSH 多会话管理器（经 Tauri invoke/event 驱动共享纯 Rust `airhand-ssh` 核心）。
// 支持同时维护多条 SSH 连接（Tailscale / 局域网 / 公网 / JumpHost），在切换页面或远控时持续保活后台运行。
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { useSyncExternalStore } from "react";
import { b64ToBytes, bytesToB64 } from "./remoteTools";
import { sshPinKey, type SshPowerAction } from "./sshPower";

export type SshNetworkKind = "tailscale" | "lan" | "public";
export type SshAuthType = "password" | "key" | "none";
export type { SshPowerAction } from "./sshPower";

export interface SshJumpProfile {
  host: string;
  port: number;
  username: string;
  password?: string;
  privateKey?: string;
  passphrase?: string;
}

export interface SshHostProfile {
  id: string;
  name: string;
  host: string;
  port: number;
  username: string;
  authType: SshAuthType;
  password?: string;
  privateKey?: string;
  passphrase?: string;
  jump?: SshJumpProfile | null;
  group?: string | null;
  tags?: string[];
  lastUsed: number;
  updatedAt?: number;
}

export interface SshProbeStats {
  cpuPct: number;
  memUsedMb: number;
  memTotalMb: number;
  load1: number;
  diskPct: number;
  uptime: string;
  hostname: string;
}

export interface DiscoveredSshHost {
  host: string;
  dnsName: string;
  hostname: string;
  os: string;
  port: number;
  network: SshNetworkKind;
  sshOpen: boolean;
  tailscaleSsh: boolean;
  banner: string;
  rttMs?: number | null;
}

export interface SftpEntry {
  name: string;
  path: string;
  isDir: boolean;
  size: number;
  mtime?: number | null;
}

export type SftpReq =
  | { op: "list"; path: string }
  | { op: "read"; path: string; offset: number; len: number }
  | { op: "write"; path: string; offset: number; data: string; truncate: boolean }
  | { op: "mkdir"; path: string }
  | { op: "rename"; from: string; to: string }
  | { op: "delete"; path: string };

export type SftpResp =
  | { kind: "listing"; cwd: string; entries: SftpEntry[] }
  | { kind: "data"; data: string; total: number; eof: boolean }
  | { kind: "ok" }
  | { kind: "err"; message: string };

type SshEvent =
  | { kind: "connected"; sid: number; fingerprint: string; network: SshNetworkKind; host: string; port: number; username: string }
  | { kind: "output"; sid: number; data: string }
  | { kind: "probe"; sid: number; cpuPct: number; memUsedMb: number; memTotalMb: number; load1: number; diskPct: number; uptime: string; hostname: string }
  | { kind: "exited"; sid: number; code?: number | null }
  | { kind: "error"; sid: number; message: string };

export interface SshTabSession {
  id: string;
  sid: number | null;
  profile: SshHostProfile;
  title: string;
  network: SshNetworkKind;
  status: "connecting" | "open" | "exited" | "error";
  error: string | null;
  fingerprint: string;
  probe: SshProbeStats | null;
  cwd: string;
  history: string[];
  unread: boolean;
}

const HOSTS_STORAGE_KEY = "airhand.ssh.hosts.v1";
const MAX_BACKLOG_BYTES = 512 * 1024;

function hostsStorageKey(userId: string | null): string {
  return userId ? `${HOSTS_STORAGE_KEY}:${encodeURIComponent(userId)}` : HOSTS_STORAGE_KEY;
}

function scopedPinKey(profile: SshHostProfile, userId: string | null): string {
  return userId ? `${sshPinKey(profile)}:${encodeURIComponent(userId)}` : sshPinKey(profile);
}

/** 前端即时识别 Tailscale / 局域网 / 公网，与 Rust `airhand_ssh::classify_network` 保持完全一致 */
export function classifyHostNetwork(host: string): SshNetworkKind {
  const h = host.trim().replace(/^\[|\]$/g, "").toLowerCase();
  if (!h) return "public";
  if (h.endsWith(".ts.net") || h.includes(".ts.net.")) return "tailscale";
  if (h === "localhost" || h.endsWith(".local") || h.endsWith(".lan") || h.endsWith(".home.arpa")) {
    return "lan";
  }
  const m = /^(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})$/.exec(h);
  if (m) {
    const a = Number(m[1]);
    const b = Number(m[2]);
    if (a === 100 && b >= 64 && b <= 127) return "tailscale";
    if (a === 10 || a === 127 || (a === 192 && b === 168) || (a === 172 && b >= 16 && b <= 31) || (a === 169 && b === 254)) {
      return "lan";
    }
    return "public";
  }
  if (h.startsWith("fd7a:115c:a1e0:")) return "tailscale";
  if (h === "::1" || h.startsWith("fc") || h.startsWith("fd") || h.startsWith("fe80:")) return "lan";
  return "public";
}

/** 解析快捷连接串：`root@100.88.1.2:2222` / `ubuntu@server.ts.net` / `192.168.1.10` */
export function parseQuickSshTarget(raw: string): { username: string; host: string; port: number } | null {
  const s = raw.trim().replace(/^ssh\s+/i, "").trim();
  if (!s) return null;
  let username = "root";
  let rest = s;
  const at = s.lastIndexOf("@");
  if (at > 0) {
    username = s.slice(0, at).trim() || "root";
    rest = s.slice(at + 1).trim();
  }
  let host = rest;
  let port = 22;
  if (rest.startsWith("[")) {
    const close = rest.indexOf("]");
    if (close > 0) {
      host = rest.slice(1, close);
      const after = rest.slice(close + 1);
      if (after.startsWith(":")) {
        const p = Number.parseInt(after.slice(1), 10);
        if (p > 0 && p <= 65535) port = p;
      }
    }
  } else {
    const colons = rest.split(":").length - 1;
    if (colons === 1) {
      const [h, pStr] = rest.split(":");
      const p = Number.parseInt(pStr, 10);
      if (h && p > 0 && p <= 65535) {
        host = h.trim();
        port = p;
      }
    }
  }
  if (!host) return null;
  return { username, host, port };
}

function loadSavedHosts(userId: string | null): SshHostProfile[] {
  try {
    const raw = globalThis.localStorage?.getItem(hostsStorageKey(userId));
    if (!raw) return [];
    const arr = JSON.parse(raw);
    return Array.isArray(arr) ? arr : [];
  } catch {
    return [];
  }
}

function publicHostProfile(profile: SshHostProfile): SshHostProfile {
  const metadata = { ...profile };
  delete metadata.password;
  delete metadata.privateKey;
  delete metadata.passphrase;
  if (metadata.jump) {
    metadata.jump = {
      host: metadata.jump.host,
      port: metadata.jump.port,
      username: metadata.jump.username,
    };
  }
  return metadata;
}

function persistHosts(hosts: SshHostProfile[], userId: string | null) {
  try {
    globalThis.localStorage?.setItem(hostsStorageKey(userId), JSON.stringify(hosts.map(publicHostProfile)));
  } catch {
    // 忽略隐私模式配额错误
  }
}

interface SshState {
  hosts: SshHostProfile[];
  tabs: SshTabSession[];
  activeTabId: string | null;
  workspaceOpen: boolean;
}

class SshClientStore {
  private state: SshState = {
    hosts: loadSavedHosts(null),
    tabs: [],
    activeTabId: null,
    workspaceOpen: false,
  };
  private listeners = new Set<() => void>();
  private outputSubs = new Map<string, Set<(bytes: Uint8Array) => void>>();
  private backlogs = new Map<string, { chunks: Uint8Array[]; total: number }>();
  private unlisten: Promise<UnlistenFn> | null = null;
  private pendingConnects = 0;
  private earlyEvents = new Map<number, SshEvent[]>();
  private tabSeq = 1;
  private onHostsChangedCb: (() => void) | null = null;
  private backendSynced = false;
  private accountUserId: string | null = null;
  // A new read, edit or account switch invalidates older host snapshots, even A → B → A.
  private hostsRevision = 0;

  setOnHostsChanged(cb: () => void) {
    this.onHostsChangedCb = cb;
  }

  setAccountScope(userId: string | null) {
    if (this.accountUserId === userId) return;
    this.hostsRevision++;
    this.accountUserId = userId;
    this.backendSynced = false;
    this.state.hosts = loadSavedHosts(userId);
    this.closeAllTabs();
    void this.syncFromBackend();
  }

  private hasTauri(): boolean {
    return typeof window !== "undefined" && !!(window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
  }

  /** 从本机安全存储加载 SSH 主机，首次迁移旧版浏览器记录 */
  async syncFromBackend(): Promise<void> {
    if (!this.hasTauri()) return;
    const revision = ++this.hostsRevision;
    const expectedUserId = this.accountUserId;
    try {
      const remote = await invoke<SshHostProfile[]>("ssh_list_hosts", { expectedUserId });
      if (revision !== this.hostsRevision) return;
      if (remote.length === 0 && !this.backendSynced && this.state.hosts.length > 0) {
        const migrated = await invoke<SshHostProfile[]>("ssh_import_hosts", {
          expectedUserId,
          hosts: this.state.hosts.map((h) => ({
            ...h,
            password: h.password ?? "",
            privateKey: h.privateKey ?? "",
            passphrase: h.passphrase ?? "",
            group: h.group?.trim() || null,
            lastUsed: h.lastUsed ?? Date.now(),
            updatedAt: h.updatedAt ?? h.lastUsed ?? Date.now(),
          })),
        });
        if (revision !== this.hostsRevision) return;
        this.state.hosts = migrated;
        persistHosts(migrated, expectedUserId);
        this.backendSynced = true;
        this.emit();
        this.onHostsChangedCb?.();
        return;
      }
      this.backendSynced = true;
      this.state.hosts = remote;
      persistHosts(remote, expectedUserId);
      this.emit();
    } catch {
      // ignore
    }
  }

  private emit() {
    this.state = { ...this.state };
    for (const l of this.listeners) l();
  }

  subscribe = (cb: () => void) => {
    this.listeners.add(cb);
    return () => {
      this.listeners.delete(cb);
    };
  };

  get = (): SshState => this.state;

  private ensureEventListener() {
    if (this.unlisten) return;
    if (typeof window === "undefined" || !(window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__) {
      return;
    }
    this.unlisten = listen<SshEvent>("ssh-event", (event) => {
      this.handleEvent(event.payload);
    });
  }

  private handleEvent(ev: SshEvent) {
    const idx = this.state.tabs.findIndex((t) => t.sid === ev.sid);
    if (idx < 0) {
      if (this.pendingConnects && this.earlyEvents.size < 64 && ["connected", "error", "exited"].includes(ev.kind)) {
        const queued = this.earlyEvents.get(ev.sid) ?? [];
        if (queued.length < 4) this.earlyEvents.set(ev.sid, [...queued, ev]);
      }
      return;
    }
    const tab = this.state.tabs[idx];
    if (ev.kind === "output") {
      const bytes = b64ToBytes(ev.data);
      if (bytes.length === 0) return;
      this.appendBacklog(tab.id, bytes);
      const subs = this.outputSubs.get(tab.id);
      if (subs) {
        for (const cb of subs) cb(bytes);
      }
      const nextUnread = !this.state.workspaceOpen || this.state.activeTabId !== tab.id;
      if (tab.status !== "open" || (nextUnread && !tab.unread)) {
        const nextTabs = [...this.state.tabs];
        nextTabs[idx] = { ...tab, status: "open", unread: tab.unread || nextUnread };
        this.state.tabs = nextTabs;
        this.emit();
      }
      return;
    }

    const nextTabs = [...this.state.tabs];
    if (ev.kind === "connected") {
      try {
        const key = scopedPinKey(tab.profile, this.accountUserId);
        const known = globalThis.localStorage?.getItem(key);
        if (known && known !== ev.fingerprint) {
          void invoke("ssh_close", { sid: ev.sid }).catch(() => {});
          nextTabs[idx] = { ...tab, sid: null, status: "error", error: "SSH host key changed" };
          this.state.tabs = nextTabs;
          this.emit();
          return;
        }
        if (!known && ev.fingerprint) globalThis.localStorage?.setItem(key, ev.fingerprint);
      } catch { /* Native pin enforcement still applies when a prior pin can be read. */ }
      nextTabs[idx] = {
        ...tab,
        status: "open",
        error: null,
        fingerprint: ev.fingerprint,
        network: ev.network,
      };
    } else if (ev.kind === "probe") {
      nextTabs[idx] = {
        ...tab,
        probe: {
          cpuPct: ev.cpuPct,
          memUsedMb: ev.memUsedMb,
          memTotalMb: ev.memTotalMb,
          load1: ev.load1,
          diskPct: ev.diskPct,
          uptime: ev.uptime,
          hostname: ev.hostname,
        },
      };
    } else if (ev.kind === "exited") {
      nextTabs[idx] = {
        ...tab,
        status: "exited",
      };
      const notice = new TextEncoder().encode(`\r\n\x1b[90m[SSH session exited${ev.code != null ? ` (code ${ev.code})` : ""}]\x1b[0m\r\n`);
      this.appendBacklog(tab.id, notice);
      this.outputSubs.get(tab.id)?.forEach((cb) => cb(notice));
    } else if (ev.kind === "error") {
      nextTabs[idx] = {
        ...tab,
        status: "error",
        error: ev.message,
      };
      const notice = new TextEncoder().encode(`\r\n\x1b[31m[SSH Error: ${ev.message}]\x1b[0m\r\n`);
      this.appendBacklog(tab.id, notice);
      this.outputSubs.get(tab.id)?.forEach((cb) => cb(notice));
    }
    this.state.tabs = nextTabs;
    this.emit();
  }

  private appendBacklog(tabId: string, bytes: Uint8Array) {
    let b = this.backlogs.get(tabId);
    if (!b) {
      b = { chunks: [], total: 0 };
      this.backlogs.set(tabId, b);
    }
    b.chunks.push(bytes);
    b.total += bytes.length;
    while (b.total > MAX_BACKLOG_BYTES && b.chunks.length > 1) {
      const dropped = b.chunks.shift()!;
      b.total -= dropped.length;
    }
  }

  subscribeOutput(tabId: string, cb: (bytes: Uint8Array) => void): () => void {
    let set = this.outputSubs.get(tabId);
    if (!set) {
      set = new Set();
      this.outputSubs.set(tabId, set);
    }
    set.add(cb);
    const b = this.backlogs.get(tabId);
    if (b && b.chunks.length > 0) {
      for (const chunk of b.chunks) cb(chunk);
    }
    return () => {
      set?.delete(cb);
    };
  }

  private commitHostChange(command: "ssh_save_host" | "ssh_delete_host", change: { host: SshHostProfile } | { id: string }) {
    const revision = ++this.hostsRevision;
    const expectedUserId = this.accountUserId;
    persistHosts(this.state.hosts, expectedUserId);
    this.emit();
    if (!this.hasTauri()) return;
    void invoke<SshHostProfile[]>(command, { ...change, expectedUserId })
      .then((saved) => {
        if (expectedUserId !== this.accountUserId) return;
        if (revision === this.hostsRevision) {
          this.state.hosts = saved;
          persistHosts(saved, expectedUserId);
          this.emit();
        }
        this.onHostsChangedCb?.();
      })
      .catch(() => {});
  }

  saveHost(profile: Omit<SshHostProfile, "id" | "lastUsed"> & { id?: string }): SshHostProfile {
    const id = profile.id || `ssh-${Date.now()}-${Math.random().toString(36).slice(2, 7)}`;
    const now = Date.now();
    const next: SshHostProfile = {
      ...profile,
      id,
      name: profile.name.trim() || `${profile.username}@${profile.host}`,
      host: profile.host.trim(),
      port: profile.port || 22,
      username: profile.username.trim() || "root",
      password: profile.password ?? "",
      privateKey: profile.privateKey ?? "",
      passphrase: profile.passphrase ?? "",
      group: profile.group?.trim() || null,
      lastUsed: now,
      updatedAt: now,
    };
    const filtered = this.state.hosts.filter((h) => h.id !== id);
    this.state.hosts = [next, ...filtered];
    this.commitHostChange("ssh_save_host", { host: next });
    return next;
  }

  setHostGroup(id: string, group: string | null) {
    const cur = this.state.hosts.find((h) => h.id === id);
    if (!cur) return;
    this.saveHost({ ...cur, group: group?.trim() || null });
  }

  renameHostGroup(oldGroup: string, newGroup: string) {
    const src = oldGroup.trim();
    const dst = newGroup.trim() || null;
    if (!src) return;
    const targets = this.state.hosts.filter((h) => (h.group?.trim() || "") === src);
    for (const h of targets) {
      this.saveHost({ ...h, group: dst });
    }
  }

  deleteHost(id: string) {
    this.state.hosts = this.state.hosts.filter((h) => h.id !== id);
    this.commitHostChange("ssh_delete_host", { id });
  }

  selectTab(tabId: string | null) {
    this.state.activeTabId = tabId;
    if (tabId) {
      this.state.workspaceOpen = true;
      this.state.tabs = this.state.tabs.map((t) => (t.id === tabId ? { ...t, unread: false } : t));
    }
    this.emit();
  }

  openWorkspace(tabId?: string) {
    const targetId = tabId ?? this.state.activeTabId ?? this.state.tabs[0]?.id ?? null;
    this.state.activeTabId = targetId;
    this.state.workspaceOpen = true;
    if (targetId) {
      this.state.tabs = this.state.tabs.map((t) => (t.id === targetId ? { ...t, unread: false } : t));
    }
    this.emit();
  }

  minimizeWorkspace() {
    this.state.workspaceOpen = false;
    this.emit();
  }

  async openTab(profile: SshHostProfile, cols = 110, rows = 32): Promise<string> {
    this.ensureEventListener();
    // 更新最近使用时间
    if (this.state.hosts.some((h) => h.id === profile.id)) {
      this.state.hosts = [
        { ...profile, lastUsed: Date.now() },
        ...this.state.hosts.filter((h) => h.id !== profile.id),
      ];
      persistHosts(this.state.hosts, this.accountUserId);
    }
    const tabId = `tab-${this.tabSeq++}`;
    const network = classifyHostNetwork(profile.host);
    const tab: SshTabSession = {
      id: tabId,
      sid: null,
      profile,
      title: profile.name || `${profile.username}@${profile.host}`,
      network,
      status: "connecting",
      error: null,
      fingerprint: "",
      probe: null,
      cwd: "~",
      history: [],
      unread: false,
    };
    this.state.tabs = [...this.state.tabs, tab];
    this.state.activeTabId = tabId;
    this.state.workspaceOpen = true;
    this.emit();

    await this.connectTabInternal(tabId, profile, cols, rows);
    return tabId;
  }

  async reconnectTab(tabId: string, cols = 110, rows = 32): Promise<void> {
    const tab = this.state.tabs.find((t) => t.id === tabId);
    if (!tab) return;
    if (tab.sid != null) {
      void invoke("ssh_close", { sid: tab.sid }).catch(() => {});
    }
    this.backlogs.delete(tabId);
    this.state.tabs = this.state.tabs.map((t) =>
      t.id === tabId ? { ...t, sid: null, status: "connecting", error: null, probe: null } : t,
    );
    this.emit();
    await this.connectTabInternal(tabId, tab.profile, cols, rows);
  }

  private async connectTabInternal(tabId: string, profile: SshHostProfile, cols: number, rows: number) {
    this.pendingConnects++;
    const expectedUserId = this.accountUserId;
    try {
      await this.unlisten;
      const pin = globalThis.localStorage?.getItem(scopedPinKey(profile, expectedUserId));
      const sid = await invoke<number>("ssh_connect", {
        expectedUserId,
        config: {
          expectedFingerprint: pin ?? null,
          host: profile.host,
          port: profile.port || 22,
          username: profile.username,
          password: profile.authType === "password" ? profile.password ?? null : null,
          privateKey: profile.authType === "key" ? profile.privateKey ?? null : null,
          passphrase: profile.authType === "key" ? profile.passphrase ?? null : null,
          cols,
          rows,
          term: "xterm-256color",
          keepaliveSecs: 15,
          jump: profile.jump
            ? {
                host: profile.jump.host,
                port: profile.jump.port || 22,
                username: profile.jump.username,
                password: profile.jump.password ?? null,
                privateKey: profile.jump.privateKey ?? null,
                passphrase: profile.jump.passphrase ?? null,
              }
            : null,
          enableProbe: true,
        },
      });
      if (expectedUserId !== this.accountUserId || !this.state.tabs.some(t => t.id === tabId)) {
        await invoke("ssh_close", { sid });
        return;
      }
      this.state.tabs = this.state.tabs.map((t) => (t.id === tabId ? { ...t, sid } : t));
      for (const ev of this.earlyEvents.get(sid) ?? []) this.handleEvent(ev);
      this.earlyEvents.delete(sid);
      this.emit();
    } catch (e) {
      const msg = e instanceof Error ? e.message : String(e);
      this.state.tabs = this.state.tabs.map((t) =>
        t.id === tabId ? { ...t, status: "error", error: msg } : t,
      );
      this.emit();
    } finally {
      if (--this.pendingConnects === 0) this.earlyEvents.clear();
    }
  }

  closeTab(tabId: string) {
    const tab = this.state.tabs.find((t) => t.id === tabId);
    if (tab?.sid != null) {
      void invoke("ssh_close", { sid: tab.sid }).catch(() => {});
    }
    this.backlogs.delete(tabId);
    this.outputSubs.delete(tabId);
    const remaining = this.state.tabs.filter((t) => t.id !== tabId);
    this.state.tabs = remaining;
    if (this.state.activeTabId === tabId) {
      this.state.activeTabId = remaining.length > 0 ? remaining[remaining.length - 1].id : null;
    }
    if (remaining.length === 0) {
      this.state.workspaceOpen = false;
    }
    this.emit();
  }

  closeAllTabs() {
    for (const tab of this.state.tabs) {
      if (tab.sid != null) {
        void invoke("ssh_close", { sid: tab.sid }).catch(() => {});
      }
      this.backlogs.delete(tab.id);
      this.outputSubs.delete(tab.id);
    }
    this.state.tabs = [];
    this.state.activeTabId = null;
    this.state.workspaceOpen = false;
    this.emit();
  }

  sendInput(tabId: string, text: string) {
    const tab = this.state.tabs.find((t) => t.id === tabId);
    if (!tab || tab.sid == null || !text) return;
    const bytes = new TextEncoder().encode(text);
    void invoke("ssh_input", { sid: tab.sid, data: bytesToB64(bytes), expectedUserId: this.accountUserId }).catch(() => {});
  }

  resizeTab(tabId: string, cols: number, rows: number) {
    const tab = this.state.tabs.find((t) => t.id === tabId);
    if (!tab || tab.sid == null) return;
    void invoke("ssh_resize", { sid: tab.sid, cols, rows, expectedUserId: this.accountUserId }).catch(() => {});
  }

  recordHistory(tabId: string, cmd: string, nextCwd?: string) {
    const trimmed = cmd.trim();
    this.state.tabs = this.state.tabs.map((t) => {
      if (t.id !== tabId) return t;
      const history = trimmed ? [trimmed, ...t.history.filter((x) => x !== trimmed)].slice(0, 150) : t.history;
      return { ...t, history, cwd: nextCwd ?? t.cwd };
    });
    this.emit();
  }

  clearBacklog(tabId: string) {
    this.backlogs.delete(tabId);
  }

  async sftpCall(tabId: string, req: SftpReq): Promise<SftpResp> {
    const tab = this.state.tabs.find((t) => t.id === tabId);
    if (!tab || tab.sid == null) return { kind: "err", message: "SSH session not connected" };
    return await invoke<SftpResp>("ssh_sftp", { sid: tab.sid, req, expectedUserId: this.accountUserId });
  }

  async execQuick(tabId: string, cmd: string): Promise<string> {
    const tab = this.state.tabs.find((t) => t.id === tabId);
    if (!tab || tab.sid == null) return "";
    return await invoke<string>("ssh_exec_quick", { sid: tab.sid, cmd, expectedUserId: this.accountUserId }).catch(() => "");
  }

  async powerAction(tabId: string, action: SshPowerAction): Promise<void> {
    const getTab = () => this.state.tabs.find(t => t.id === tabId);
    const deadline = Date.now() + 30_000;
    let tab = getTab();
    while (tab?.status === "connecting" && Date.now() < deadline) {
      await new Promise(resolve => setTimeout(resolve, 100));
      tab = getTab();
    }
    if (!tab || tab.sid == null || tab.status !== "open") throw new Error(tab?.error || "SSH session is not connected");
    await invoke<void>("ssh_power", { sid: tab.sid, action, expectedUserId: this.accountUserId });
  }

  async discoverTailscale(): Promise<DiscoveredSshHost[]> {
    return await invoke<DiscoveredSshHost[]>("ssh_discover_tailscale", { expectedUserId: this.accountUserId });
  }
}

export const sshStore = new SshClientStore();

export function useSshStore<T>(selector: (s: SshState) => T): T {
  return useSyncExternalStore(sshStore.subscribe, () => selector(sshStore.get()));
}
