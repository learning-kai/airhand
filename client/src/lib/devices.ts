// "我的设备"的列表操作（纯函数）。保存在 config.toml 的 [[device]] 里（见 Rust 端 devices.rs），
// 每次变化都把整个列表交给 api.saveDevices（见 actions.ts）。
import type { MouseMode, QualitySettings, ResumeToken, SavedDevice } from "./api";

/** 最多保存多少台（与 Rust 端 devices::MAX 相同） */
export const MAX_DEVICES = 50;

export function deviceOs(os?: string): "win" | "mac" | "linux" | "android" | "ios" | "other" {
  const s = (os ?? "").toLowerCase();
  if (/iphone|ipad|\bios\b|ipados/.test(s)) return "ios";
  if (s.includes("android")) return "android";
  if (/mac|darwin|os\s?x/.test(s)) return "mac";
  if (/\bwin(?:dows|32|64)?\b/.test(s)) return "win";
  if (/linux|ubuntu|debian|\barch\b|fedora|centos|rocky|alma|opensuse|\bsuse\b|alpine|nixos|mint|manjaro|pop!_os|kali|gentoo/.test(s)) return "linux";
  return "other";
}

/** 控制码显示成 "123 456" */
export const fmtCode = (code: string) => (isSixDigitCode(code) ? `${code.slice(0, 3)} ${code.slice(3)}` : code);

/** 显示的名字：自己起的名字 > 对方的设备名 > 控制码 */
export const deviceTitle = (d: SavedDevice) => d.alias?.trim() || d.name.trim() || fmtCode(d.code);

/** 最近连过的在前面 */
export const sortDevices = (list: SavedDevice[]) => [...list].sort((a, b) => b.lastUsed - a.lastUsed);

/** 是否是 6 位中转控制码 */
export const isSixDigitCode = (code: string) => /^[1-9]\d{5}$/.test(code.trim());

/** Direct connections can be made without a broker. Codes need a previously authenticated key for LAN discovery. */
export function canConnectOffline(device?: SavedDevice): boolean {
  return !!device && (device.code.includes(":") || /^[a-f\d]{64}$/i.test(device.hostKey ?? ""));
}

function validResume(token: ResumeToken | null) {
  return token?.some((byte) => byte !== 0) ? token : null;
}

const normKey = (k?: string | null) => k?.trim().toLowerCase() || "";

/** 判断两条设备记录是否指向同一台物理设备（按控制码/直连地址或端到端公钥 hostKey 匹配） */
export type DeviceIdentity = { code?: string | null; hostKey?: string | null };

function deviceCode(value?: string | null): string {
  const code = value?.trim() || "";
  return /^\d{3}[ -]\d{3}$/.test(code) ? code.slice(0, 3) + code.slice(4) : code;
}

export function isSameDevice(a: DeviceIdentity, b: DeviceIdentity): boolean {
  const codeA = deviceCode(a.code);
  const codeB = deviceCode(b.code);
  if (codeA && codeA === codeB) return true;
  const ka = normKey(a.hostKey);
  const kb = normKey(b.hostKey);
  return ka.length > 0 && ka === kb;
}

export function remoteDevices<T extends DeviceIdentity>(items: T[], local: DeviceIdentity | null | undefined): T[] {
  if (local === undefined) return [];
  return local ? items.filter((item) => !isSameDevice(item, local)) : items;
}

/** 合并指向同一台设备的两条记录（newest 为最新连接，older 为旧记录）：优先保留 6 位中转控制码、别名、重连凭证与最新状态 */
function mergePair(newest: SavedDevice, older: SavedDevice): SavedDevice {
  const keepCode = isSixDigitCode(newest.code)
    ? newest.code
    : isSixDigitCode(older.code)
      ? older.code
      : newest.code;
  const keepResume = isSixDigitCode(keepCode)
    ? (validResume(newest.code === keepCode ? newest.resume : null)
      ?? validResume(older.code === keepCode ? older.resume : null))
    : null;
  return {
    code: keepCode,
    alias: newest.alias?.trim() || older.alias?.trim() || null,
    group: newest.group?.trim() || older.group?.trim() || null,
    name: newest.name.trim() || older.name.trim() || "",
    os: newest.os.trim() || older.os.trim() || "",
    resume: keepResume,
    lastUsed: Math.max(newest.lastUsed, older.lastUsed),
    quality: newest.quality ?? older.quality ?? null,
    mouse: newest.mouse ?? older.mouse ?? null,
    swapCtrlCommand: newest.swapCtrlCommand ?? older.swapCtrlCommand ?? false,
    hostKey: newest.hostKey?.trim() || older.hostKey?.trim() || null,
  };
}

/** 自动对配对中转、局域网与 Tailscale 连到同一设备的记录去重合并（按 hostKey / code） */
export function dedupDevices(list: SavedDevice[]): SavedDevice[] {
  const sorted = sortDevices(list);
  const out: SavedDevice[] = [];
  for (const item of sorted) {
    const idx = out.findIndex((existing) => isSameDevice(existing, item));
    if (idx === -1) {
      out.push(item);
    } else {
      out[idx] = mergePair(out[idx], item);
    }
  }
  return sortDevices(out).slice(0, MAX_DEVICES);
}

/** 合并“同账号在线设备”和“我的设备”：按控制码 / hostKey 去重，已经保存的在线设备不重复出现。 */
export function withAccountHosts(devices: SavedDevice[], hosts: SavedDevice[]): SavedDevice[] {
  const extra: SavedDevice[] = [];
  for (const host of hosts) {
    if (!host.code) continue;
    if (devices.some((d) => isSameDevice(d, host))) continue;
    if (extra.some((h) => isSameDevice(h, host))) continue;
    extra.push(host);
  }
  return [...extra, ...devices];
}

/** 连上了：记下（或更新）这台电脑。按 code 或 hostKey 自动去重合并（配对中转 / 局域网 / Tailscale 指向同一台设备不重复生成） */
export function remember(
  list: SavedDevice[],
  seen: {
    code: string;
    name: string;
    os: string;
    resume: ResumeToken | null;
    quality: QualitySettings | null;
    hostKey?: string | null;
    mouse?: MouseMode | null;
    swapCtrlCommand?: boolean;
  },
  now: number,
): SavedDevice[] {
  const matches = list.filter((d) => isSameDevice(d, seen));
  const old = matches.length > 0 ? matches.reduce((acc, cur) => mergePair(acc, cur)) : undefined;
  const keepCode = isSixDigitCode(seen.code)
    ? seen.code
    : old && isSixDigitCode(old.code)
      ? old.code
      : seen.code;
  const d: SavedDevice = {
    code: keepCode,
    alias: old?.alias ?? null,
    group: old?.group ?? null,
    name: seen.name.trim() || old?.name || "",
    os: seen.os.trim() || old?.os || "",
    resume: isSixDigitCode(keepCode)
      ? (validResume(seen.code === keepCode ? seen.resume : null)
        ?? validResume(old?.code === keepCode ? old.resume : null))
      : null,
    lastUsed: now,
    quality: seen.quality ?? old?.quality ?? null,
    mouse: seen.mouse ?? old?.mouse ?? null,
    swapCtrlCommand: seen.swapCtrlCommand ?? old?.swapCtrlCommand ?? false,
    // 对方的公钥：连上时确认过的（第一次连上、或者用户信任了新的身份）代替旧的
    hostKey: seen.hostKey ?? old?.hostKey ?? null,
  };
  return dedupDevices([d, ...list.filter((x) => !isSameDevice(x, seen) && x.code !== keepCode)]);
}

/** 更新设备名或会话偏好（列表里没有就什么也不变；支持按 hostKey 匹配已去重合并的设备） */
export function patchDevice(
  list: SavedDevice[],
  code: string,
  patch: Partial<Pick<SavedDevice, "alias" | "group" | "quality" | "mouse" | "swapCtrlCommand">>,
  hostKey?: string | null,
) {
  const probe = { code, hostKey };
  if (!list.some((d) => isSameDevice(d, probe))) return list;
  return list.map((d) => (isSameDevice(d, probe) ? { ...d, ...patch } : d));
}

/** 重命名：和对方的设备名一样、或者清空，就是不另起名字；同步递增 lastUsed 以便云端合并生效 */
export function renameDevice(list: SavedDevice[], code: string, name: string) {
  const d = list.find((x) => x.code === code);
  if (!d) return list;
  const n = name.trim();
  const alias = n && n !== d.name ? n : null;
  const now = Date.now();
  return list.map((x) =>
    x.code === code ? { ...x, alias, lastUsed: Math.max(x.lastUsed, now) } : x,
  );
}

export function setDeviceGroup(list: SavedDevice[], code: string, group: string | null) {
  const clean = group?.trim() || null;
  const now = Date.now();
  return list.map((x) =>
    x.code === code ? { ...x, group: clean, lastUsed: Math.max(x.lastUsed, now) } : x,
  );
}

export function renameDeviceGroup(list: SavedDevice[], oldGroup: string, newGroup: string) {
  const src = oldGroup.trim();
  const dst = newGroup.trim() || null;
  if (!src) return list;
  const now = Date.now();
  return list.map((d) =>
    (d.group?.trim() || "") === src
      ? { ...d, group: dst, lastUsed: Math.max(d.lastUsed, now) }
      : d,
  );
}

export const forgetDevice = (list: SavedDevice[], code: string) => list.filter((d) => d.code !== code);

/** 撤销移除：放回原来的位置（按最后连接时间） */
export const restoreDevice = (list: SavedDevice[], d: SavedDevice) =>
  sortDevices([d, ...list.filter((x) => x.code !== d.code)]).slice(0, MAX_DEVICES);

/** 搜索：名字（不分大小写）或控制码（可以带空格） */
export function matchDevice(d: SavedDevice, query: string): boolean {
  const q = query.trim().toLowerCase();
  if (!q) return true;
  const digits = q.replace(/\s/g, "");
  return (
    deviceTitle(d).toLowerCase().includes(q) ||
    d.name.toLowerCase().includes(q) ||
    d.os.toLowerCase().includes(q) ||
    d.code.toLowerCase().includes(q) ||
    (d.group?.toLowerCase().includes(q) ?? false) ||
    (/^\d+$/.test(digits) && d.code.includes(digits))
  );
}

/** "刚刚" / "5 分钟前" / "3 天前" / 很久以前的写日期 */
export function relativeTime(ms: number, now: number, locale: string): string {
  if (!ms) return "";
  const s = Math.max(0, (now - ms) / 1000);
  const rtf = new Intl.RelativeTimeFormat(locale, { numeric: "auto" });
  if (s < 60) return rtf.format(0, "second");
  if (s < 3600) return rtf.format(-Math.floor(s / 60), "minute");
  if (s < 86400) return rtf.format(-Math.floor(s / 3600), "hour");
  if (s < 86400 * 30) return rtf.format(-Math.floor(s / 86400), "day");
  return new Date(ms).toLocaleDateString(locale);
}
