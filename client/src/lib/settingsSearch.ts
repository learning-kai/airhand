// 设置中心全局秒搜索引与「一键场景配置」模型（纯逻辑，支持跨标签页关键词/口语同义词检索）
import type { PresetId } from "./presets";
import type { SettingsSection } from "./store";

export type SettingsActionKind =
  | "jump"
  | "toggle_clipboard"
  | "toggle_autostart"
  | "toggle_lock_on_end"
  | "toggle_prevent_sleep"
  | "toggle_pause_awdl"
  | "toggle_remote_fs"
  | "toggle_remote_term";

export interface SettingsSearchEntry {
  id: string;
  section: SettingsSection;
  titleKey: string;
  descKey: string;
  keywords: string;
  action: SettingsActionKind;
  requires?: ("desktop" | "host" | "server" | "sync" | "mac")[];
}

export const SETTINGS_CATALOG: SettingsSearchEntry[] = [
  {
    id: "permanent_pairing",
    section: "host",
    titleKey: "perm.title",
    descKey: "perm.hint",
    keywords: "永久 固定 密码 免密 长期 无人值守 配对码 permanent fixed password pairing unattended",
    action: "jump",
    requires: ["desktop", "host"],
  },
  {
    id: "default_drop_dir",
    section: "general",
    titleKey: "settings.defaultDropDir",
    descKey: "settings.defaultDropDirHint",
    keywords: "拖拽 拖入 文件 保存 目录 桌面 下载 路径 drop drag folder directory desktop download path",
    action: "jump",
    requires: ["desktop"],
  },
  {
    id: "remembered_prefs",
    section: "general",
    titleKey: "settings.rememberedPrefs",
    descKey: "settings.rememberedPrefsHint",
    keywords: "画质 码率 帧率 记忆 沿用 缩放 声音 重置 默认 remember quality bitrate fps scale audio reset",
    action: "jump",
  },
  {
    id: "quality_preset",
    section: "general",
    titleKey: "settings.defaultQuality",
    descKey: "settings.defaultQualityHint",
    keywords: "画质 帧率 60fps 流畅 清晰度 延迟 卡顿 码率 quality fps smooth balanced hd saver preset",
    action: "jump",
  },
  {
    id: "lock_on_end",
    section: "host",
    titleKey: "tray.lockOnEnd",
    descKey: "settings.hint.lockOnEnd",
    keywords: "锁屏 退出 断开 安全 隐私 公共电脑 lock screen exit disconnect end",
    action: "toggle_lock_on_end",
    requires: ["desktop", "host"],
  },
  {
    id: "clipboard_sync",
    section: "general",
    titleKey: "session.clipSync",
    descKey: "session.clipSyncHint",
    keywords: "剪贴板 复制 粘贴 同步 clipboard copy paste sync",
    action: "toggle_clipboard",
  },
  {
    id: "autostart",
    section: "general",
    titleKey: "tray.autostart",
    descKey: "settings.hint.autostart",
    keywords: "开机 自启 启动 托盘 后台 autostart startup boot launch",
    action: "toggle_autostart",
    requires: ["desktop"],
  },
  {
    id: "prevent_sleep",
    section: "host",
    titleKey: "tray.preventSleep",
    descKey: "settings.hint.preventSleep",
    keywords: "防休眠 休眠 睡眠 息屏 无人值守 挂机 sleep awake unattended idle",
    action: "toggle_prevent_sleep",
    requires: ["desktop", "host"],
  },
  {
    id: "pause_awdl",
    section: "host",
    titleKey: "tray.pauseAwdl",
    descKey: "settings.hint.pauseAwdl",
    keywords: "awdl mac macos wifi 掉帧 卡顿 抖动 隔空投送 airdrop lag stutter",
    action: "toggle_pause_awdl",
    requires: ["desktop", "host", "mac"],
  },
  {
    id: "remote_fs",
    section: "host",
    titleKey: "tray.allowRemoteFs",
    descKey: "tray.allowRemoteFsHint",
    keywords: "远程文件 文件管理 磁盘 权限 上传 下载 explorer files fs",
    action: "toggle_remote_fs",
    requires: ["desktop", "host"],
  },
  {
    id: "remote_term",
    section: "host",
    titleKey: "tray.allowRemoteTerm",
    descKey: "tray.allowRemoteTermHint",
    keywords: "远程终端 命令行 shell cmd powershell terminal ssh",
    action: "toggle_remote_term",
    requires: ["desktop", "host"],
  },
  {
    id: "theme",
    section: "general",
    titleKey: "menu.theme",
    descKey: "settings.hint.theme",
    keywords: "主题 深色 浅色 暗黑 夜间 跟随系统 外观 theme dark light appearance",
    action: "jump",
  },
  {
    id: "language",
    section: "general",
    titleKey: "menu.language",
    descKey: "settings.hint.language",
    keywords: "语言 中文 英文 切换 language zh en english chinese",
    action: "jump",
  },
  {
    id: "host_pairing",
    section: "host",
    titleKey: "tray.pairingCode",
    descKey: "settings.hint.pairing",
    keywords: "配对码 临时密码 已配对 删除 移除 单独 解绑 设备码 控制码 二维码 更换 重置 pairing paired unpair remove password code qr",
    action: "jump",
    requires: ["desktop", "host"],
  },
  {
    id: "server_config",
    section: "server",
    titleKey: "settings.tab.server",
    descKey: "settings.hint.server",
    keywords: "服务器 中转 局域网 直连 地址 端口 配置码 server relay lan direct",
    action: "jump",
    requires: ["server"],
  },
  {
    id: "sync_account",
    section: "sync",
    titleKey: "settings.tab.sync",
    descKey: "settings.hint.sync",
    keywords: "同步 账号 云同步 webdav 备份 导出 导入 sync account backup",
    action: "jump",
    requires: ["desktop", "sync"],
  },
];

export interface SettingsAvailability {
  isDesktop: boolean;
  hasHost: boolean;
  hasServer: boolean;
  hasSync: boolean;
  isMac: boolean;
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
      if (req === "mac" && !avail.isMac) return false;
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
    if (item.action !== "jump") score += 2; // 可直接开关的优先展示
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
  allowRemoteFs?: boolean;
  allowRemoteTerm?: boolean;
}

export const SETTINGS_SCENARIOS: SettingsScenarioSpec[] = [
  {
    id: "personal_lan",
    preset: "smooth",
    autoClipboardSync: true,
    lockOnEnd: false,
    preventSleep: true,
    allowRemoteFs: true,
    allowRemoteTerm: true,
  },
  {
    id: "office_secure",
    preset: "balanced",
    autoClipboardSync: true,
    lockOnEnd: true,
    preventSleep: false,
    allowRemoteFs: false,
    allowRemoteTerm: false,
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
  allowRemoteFs: boolean | null;
  allowRemoteTerm: boolean | null;
}

/** 识别当前配置最匹配哪一个推荐场景（用于在卡片上高亮「当前生效」） */
export function detectActiveScenario(cur: CurrentSettingsSnapshot): SettingsScenarioId | null {
  for (const sc of SETTINGS_SCENARIOS) {
    if (cur.preset !== sc.preset) continue;
    if (cur.autoClipboardSync !== sc.autoClipboardSync) continue;
    if (cur.lockOnEnd !== null && cur.lockOnEnd !== sc.lockOnEnd) continue;
    if (cur.preventSleep !== null && cur.preventSleep !== sc.preventSleep) continue;
    if (sc.allowRemoteFs !== undefined && cur.allowRemoteFs !== null && cur.allowRemoteFs !== sc.allowRemoteFs) continue;
    if (sc.allowRemoteTerm !== undefined && cur.allowRemoteTerm !== null && cur.allowRemoteTerm !== sc.allowRemoteTerm) continue;
    return sc.id;
  }
  return null;
}
