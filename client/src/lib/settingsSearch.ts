// 设置中心全局搜索与快捷场景预设
import type { PresetId } from "./presets";
import type { SettingsSection } from "./store";

export type QuickActionKind =
  | "toggle_device_preview"
  | "toggle_clipboard"
  | "toggle_autostart"
  | "toggle_lock_on_end"
  | "toggle_prevent_sleep"
  | "jump";

export interface SettingsSearchEntry {
  id: string;
  section: SettingsSection;
  titleKey: string;
  descKey: string;
  keywords: string;
  action: QuickActionKind;
  requires?: Array<"desktop" | "host" | "server" | "sync">;
}

export const SETTINGS_CATALOG: SettingsSearchEntry[] = [
  {
    id: "device_preview",
    section: "general",
    titleKey: "devices.previewSetting",
    descKey: "devices.previewSettingHint",
    keywords: "预览 缩略图 在线 画面 截图 preview thumbnail online",
    action: "toggle_device_preview",
  },
  {
    id: "clipboard_sync",
    section: "general",
    titleKey: "session.clipSync",
    descKey: "session.clipSyncHint",
    keywords: "剪贴板 同步 复制 粘贴 clipboard sync copy paste",
    action: "toggle_clipboard",
  },
  {
    id: "autostart",
    section: "general",
    titleKey: "tray.autostart",
    descKey: "settings.section.startup",
    keywords: "开机 启动 自启 后台 autostart startup boot",
    action: "toggle_autostart",
    requires: ["desktop"],
  },
  {
    id: "lock_on_end",
    section: "host",
    titleKey: "tray.lockOnEnd",
    descKey: "settings.tab.host",
    keywords: "锁屏 断开 隐私 安全 lock screen end security",
    action: "toggle_lock_on_end",
    requires: ["desktop", "host"],
  },
  {
    id: "prevent_sleep",
    section: "host",
    titleKey: "tray.preventSleep",
    descKey: "settings.tab.host",
    keywords: "睡眠 息屏 休眠 保持唤醒 sleep awake battery",
    action: "toggle_prevent_sleep",
    requires: ["desktop", "host"],
  },
  {
    id: "theme",
    section: "general",
    titleKey: "menu.theme",
    descKey: "settings.section.app",
    keywords: "主题 深色 浅色 暗黑 外观 theme dark light",
    action: "jump",
  },
  {
    id: "language",
    section: "general",
    titleKey: "menu.language",
    descKey: "settings.section.app",
    keywords: "语言 中文 英文 language zh en english chinese",
    action: "jump",
  },
  {
    id: "host_pairing",
    section: "host",
    titleKey: "hostCard.pairing",
    descKey: "settings.tab.host",
    keywords: "配对码 控制码 已配对 二维码 解绑 pairing code qr",
    action: "jump",
    requires: ["desktop", "host"],
  },
  {
    id: "server_config",
    section: "server",
    titleKey: "settings.tab.server",
    descKey: "server.title",
    keywords: "服务器 中转 局域网 直连 地址 server relay lan direct",
    action: "jump",
    requires: ["server"],
  },
  {
    id: "sync_account",
    section: "sync",
    titleKey: "settings.tab.sync",
    descKey: "settings.tab.account",
    keywords: "账号 云同步 webdav 备份 导入 导出 sync account ssh",
    action: "jump",
    requires: ["desktop", "sync"],
  },
];

export interface SettingsAvailability {
  isDesktop: boolean;
  hasHost: boolean;
  hasServer: boolean;
  hasSync: boolean;
}

export function searchSettings(
  rawQuery: string,
  avail: SettingsAvailability,
  translate: (key: string) => string,
): SettingsSearchEntry[] {
  const q = rawQuery.trim().toLowerCase();
  if (!q) return [];
  const tokens = q.split(/\s+/).filter(Boolean);

  const eligible = SETTINGS_CATALOG.filter((item) => {
    if (!item.requires) return true;
    for (const req of item.requires) {
      if (req === "desktop" && !avail.isDesktop) return false;
      if (req === "host" && !avail.hasHost) return false;
      if (req === "server" && !avail.hasServer) return false;
      if (req === "sync" && !avail.hasSync) return false;
    }
    return true;
  });

  const scored: { item: SettingsSearchEntry; score: number }[] = [];
  for (const item of eligible) {
    const title = translate(item.titleKey).toLowerCase();
    const desc = translate(item.descKey).toLowerCase();
    const hay = `${title} ${desc} ${item.keywords.toLowerCase()}`;
    if (!tokens.every((tok) => hay.includes(tok))) continue;
    let score = 1;
    if (title.includes(q)) score += 10;
    else if (tokens.some((tok) => title.includes(tok))) score += 5;
    if (item.action !== "jump") score += 2;
    scored.push({ item, score });
  }
  scored.sort((a, b) => b.score - a.score);
  return scored.slice(0, 6).map((x) => x.item);
}

export type SettingsScenarioId = "personal_lan" | "office_secure" | "laptop_battery";

export interface SettingsScenarioSpec {
  id: SettingsScenarioId;
  preset: PresetId;
  autoClipboardSync: boolean;
  lockOnEnd: boolean;
  preventSleep: boolean;
}

export const SETTINGS_SCENARIOS: SettingsScenarioSpec[] = [
  {
    id: "personal_lan",
    preset: "smooth",
    autoClipboardSync: true,
    lockOnEnd: false,
    preventSleep: true,
  },
  {
    id: "office_secure",
    preset: "balanced",
    autoClipboardSync: true,
    lockOnEnd: true,
    preventSleep: false,
  },
  {
    id: "laptop_battery",
    preset: "saver",
    autoClipboardSync: true,
    lockOnEnd: false,
    preventSleep: false,
  },
];

export interface CurrentSettingsSnapshot {
  preset: PresetId;
  autoClipboardSync: boolean;
  lockOnEnd: boolean | null;
  preventSleep: boolean | null;
}

export function detectActiveScenario(cur: CurrentSettingsSnapshot): SettingsScenarioId | null {
  for (const sc of SETTINGS_SCENARIOS) {
    if (cur.preset !== sc.preset) continue;
    if (cur.autoClipboardSync !== sc.autoClipboardSync) continue;
    if (cur.lockOnEnd !== null && cur.lockOnEnd !== sc.lockOnEnd) continue;
    if (cur.preventSleep !== null && cur.preventSleep !== sc.preventSleep) continue;
    return sc.id;
  }
  return null;
}
