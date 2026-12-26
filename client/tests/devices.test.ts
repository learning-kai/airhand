// "我的设备"的列表操作
import assert from "node:assert/strict";
import { test } from "node:test";
import type { SavedDevice } from "../src/lib/api.ts";
import {
  MAX_DEVICES,
  canConnectOffline,
  dedupDevices,
  deviceOs,
  deviceTitle,
  forgetDevice,
  isSameDevice,
  matchDevice,
  patchDevice,
  relativeTime,
  remoteDevices,
  remember,
  renameDevice,
  restoreDevice,
  withAccountHosts,
} from "../src/lib/devices.ts";

test("remote terminals and device tools select the peer's operating system", () => {
  assert.equal(deviceOs("Darwin 25 arm64"), "mac");
  assert.equal(deviceOs("macOS"), "mac");
  assert.equal(deviceOs("Windows 11"), "win");
  assert.equal(deviceOs("Win32"), "win");
  assert.equal(deviceOs("Android (Linux)"), "android");
  assert.equal(deviceOs("iPadOS (Darwin)"), "ios");
});

const q = { fps: 30, bitrateKbps: 4000, maxShort: 1080, adaptive: true, codec: "h264" as const };
const seen = (code: string, name = `PC-${code}`) => ({ code, name, os: "Windows 11", resume: [1, 2, 3], quality: q });

test("设备、最近连接和局域网发现按本机控制码或公钥过滤，保留同名设备", () => {
  const local = { code: "482913", hostKey: "aabb" };
  const peer = { ...seen("731205", "iPhone"), hostKey: "bbcc" };
  const records = [seen("482913"), { ...seen("10.0.0.1:7000", "iPhone"), hostKey: " AABB " }, peer];
  assert.deepEqual(remoteDevices(records, local), [peer]);
  assert.equal(records.length, 3);
  assert.deepEqual(remoteDevices([{ hostKey: "aabb" }, { hostKey: "bbcc" }], local), [{ hostKey: "bbcc" }]);
  assert.equal(isSameDevice({ code: "482 913" }, local), true);
  assert.equal(isSameDevice({ code: "482-913" }, local), true);
  assert.equal(isSameDevice({ code: "48.29.1.3" }, local), false);
  assert.equal(isSameDevice({ code: " 482913 " }, { code: "482913" }), true);
  assert.deepEqual(remoteDevices([{ code: "" }, { hostKey: "" }], { code: "" }), [{ code: "" }, { hostKey: "" }]);
  assert.deepEqual(remoteDevices(records, undefined), []);
  assert.equal(remoteDevices(records, null), records);
});

test("连上就记下，最近的在前面，再连一次只是更新", () => {
  let list: SavedDevice[] = [];
  list = remember(list, seen("482913"), 1000);
  list = remember(list, seen("731205"), 2000);
  assert.deepEqual(
    list.map((d) => d.code),
    ["731205", "482913"],
  );
  list = remember(list, { ...seen("482913", "DESIGN-WS"), resume: null, quality: null }, 3000);
  assert.equal(list.length, 2);
  assert.equal(list[0].code, "482913");
  assert.equal(list[0].name, "DESIGN-WS");
  assert.equal(list[0].lastUsed, 3000);
  // 这次没有的（凭证、画质）沿用上次的
  assert.deepEqual(list[0].resume, [1, 2, 3]);
  assert.deepEqual(list[0].quality, q);
});

test("鼠标模式按设备记住：连上时记下、换了就更新，这次没说就沿用上次的", () => {
  let list: SavedDevice[] = remember([], seen("482913"), 1);
  assert.equal(list[0].mouse, null, "auto by default");
  list = remember(list, { ...seen("482913"), mouse: "game" }, 2);
  assert.equal(list[0].mouse, "game");
  list = remember(list, seen("482913"), 3);
  assert.equal(list[0].mouse, "game");
  list = patchDevice(list, "482913", { mouse: "desktop" });
  assert.equal(list[0].mouse, "desktop");
  // 没记下的设备不变
  assert.equal(patchDevice(list, "111111", { mouse: "game" }), list);
});

test("Ctrl / Command 互换只记在选中的设备，重连保留，也能关掉", () => {
  let list = remember([], seen("482913"), 1);
  list = remember(list, seen("731205"), 2);
  list = patchDevice(list, "482913", { swapCtrlCommand: true });
  list = remember(list, seen("482913"), 3);
  assert.deepEqual(list.map(d => [d.code, d.swapCtrlCommand]), [["482913", true], ["731205", false]]);
  assert.equal(remember(list, { ...seen("482913"), swapCtrlCommand: false }, 4)[0].swapCtrlCommand, false);
});

test("自己起的名字：重连后保留；改回对方的名字或清空就是不另起名字", () => {
  let list = remember([], seen("482913"), 1);
  list = renameDevice(list, "482913", "  书房  ");
  assert.equal(list[0].alias, "书房");
  assert.equal(deviceTitle(list[0]), "书房");
  list = remember(list, seen("482913", "NEW-NAME"), 2);
  assert.equal(list[0].alias, "书房");
  assert.equal(list[0].name, "NEW-NAME");
  assert.equal(renameDevice(list, "482913", "NEW-NAME")[0].alias, null);
  assert.equal(renameDevice(list, "482913", " ")[0].alias, null);
  // 没有名字时显示控制码
  assert.equal(deviceTitle({ ...list[0], alias: null, name: "" }), "482 913");
});

test("移除后撤销：回到原来的位置", () => {
  let list: SavedDevice[] = [];
  for (const [i, c] of ["111111", "222222", "333333"].entries()) list = remember(list, seen(c), i);
  const removed = list[1];
  list = forgetDevice(list, removed.code);
  assert.deepEqual(
    list.map((d) => d.code),
    ["333333", "111111"],
  );
  list = restoreDevice(list, removed);
  assert.deepEqual(
    list.map((d) => d.code),
    ["333333", "222222", "111111"],
  );
});

test(`最多 ${MAX_DEVICES} 台，最久没用的先去掉`, () => {
  let list: SavedDevice[] = [];
  for (let i = 0; i < MAX_DEVICES + 5; i++) list = remember(list, seen(String(100000 + i)), i);
  assert.equal(list.length, MAX_DEVICES);
  assert.equal(list[0].code, String(100000 + MAX_DEVICES + 4));
  assert.ok(!list.some((d) => d.code === "100000"));
});

test("搜索名字或控制码", () => {
  const d = renameDevice(remember([], seen("482913", "DESIGN-WS"), 1), "482913", "书房")[0];
  assert.ok(matchDevice(d, "书"));
  assert.ok(matchDevice(d, "design"));
  assert.ok(matchDevice(d, "482 9"));
  assert.ok(matchDevice(d, "  "));
  assert.ok(!matchDevice(d, "999"));
  assert.ok(!matchDevice(d, "mac"));
});

test("多久以前", () => {
  const now = Date.UTC(2026, 10, 8, 12);
  assert.equal(relativeTime(now - 5_000, now, "en"), "now");
  assert.equal(relativeTime(now - 5 * 60_000, now, "en"), "5 minutes ago");
  assert.equal(relativeTime(now - 26 * 3600_000, now, "en"), "yesterday");
  assert.equal(relativeTime(now - 3 * 86400_000, now, "zh-CN"), "3天前");
  assert.equal(relativeTime(0, now, "en"), "");
});

test("直连历史支持主机名、系统和 IPv6 搜索，旧控制码须有有效公钥才能离线重连", () => {
  const [entry] = remember([], seen("studio.ts.net:4434", "Office"), 1);
  assert.ok(canConnectOffline(entry));
  assert.ok(matchDevice(entry, "STUDIO.TS"));
  assert.ok(matchDevice(entry, "windows"));
  assert.ok(matchDevice({ ...entry, code: "[fd7a:115c:a1e0::4]:4434" }, "fd7a:115c"));
  const coded = { ...entry, code: "482913" };
  assert.ok(!canConnectOffline(coded));
  assert.ok(!canConnectOffline({ ...coded, hostKey: "bad-key" }));
  assert.ok(canConnectOffline({ ...coded, hostKey: "bc".repeat(32) }));
});

test("直连的全零占位凭证不会覆盖设备的有效重连凭证", () => {
  const hostKey = "ab".repeat(32);
  const saved = remember([], { ...seen("632971"), hostKey }, 1);
  const direct = { ...seen("192.168.2.8:4434"), hostKey, resume: Array(16).fill(0) };
  assert.equal(remember([], direct, 2)[0].resume, null);
  assert.deepEqual(remember(saved, direct, 2)[0].resume, [1, 2, 3]);
  assert.deepEqual(remember(saved, { ...direct, code: "632971" }, 2)[0].resume, [1, 2, 3]);
});

test("配对中转、局域网、Tailscale 连接到同一 hostKey 设备自动去重合并并保留 6 位控制码", () => {
  const key = "ab".repeat(32);
  let list: SavedDevice[] = [];
  list = remember(list, { ...seen("632971", "LEOVO"), hostKey: key }, 1000);
  list = renameDevice(list, "632971", "我的台式机");
  // 通过局域网直连同一台主机：不产生重复条目，保留 6 位控制码与别名
  list = remember(list, { ...seen("192.168.3.59:4434", "LEOVO"), resume: null, hostKey: key }, 2000);
  // 通过 Tailscale 直连同一台主机：同样合并为唯一一条
  list = remember(list, { ...seen("100.82.202.18:4434", "LEOVO"), resume: null, hostKey: key }, 3000);
  assert.equal(list.length, 1);
  assert.equal(list[0].code, "632971");
  assert.equal(list[0].alias, "我的台式机");
  assert.deepEqual(list[0].resume, [1, 2, 3]);
  assert.equal(list[0].lastUsed, 3000);

  // 反向顺序：先直连再 6 位码配对，也能自动合并升级
  const merged = dedupDevices([
    { ...seen("192.168.3.59:4434", "LEOVO"), alias: null, lastUsed: 1000, hostKey: key },
    { ...seen("100.82.202.18:4434", "LEOVO"), alias: null, lastUsed: 2000, hostKey: key },
    { ...seen("632971", "LEOVO"), alias: null, lastUsed: 1500, hostKey: key },
  ]);
  assert.equal(merged.length, 1);
  assert.equal(merged[0].code, "632971");
  assert.equal(merged[0].lastUsed, 2000);
});

test("同账号在线设备与已保存设备按控制码 / hostKey 去重后合并", () => {
  const saved = [
    { ...seen("482913", "STUDIO-PC"), hostKey: "aa".repeat(32), lastUsed: 100 },
    { ...seen("10.0.0.8:4434", "STUDIO-PC"), hostKey: "aa".repeat(32), lastUsed: 50 },
  ];
  const online = [
    { ...seen("731205", "OFFICE-PC"), hostKey: "bb".repeat(32), lastUsed: 0 },
    { ...seen("482913", "STUDIO-PC"), hostKey: "aa".repeat(32), lastUsed: 0 },
    { ...seen("731205", "OFFICE-PC"), hostKey: "bb".repeat(32), lastUsed: 0 },
    { ...seen("999999", "NO-KEY"), hostKey: null, lastUsed: 0 },
    { ...seen("", "WAITING"), hostKey: null, lastUsed: 0 },
  ];
  const merged = withAccountHosts(saved, online);
  assert.deepEqual(merged.map((d) => d.code), ["731205", "999999", "482913", "10.0.0.8:4434"]);
});
