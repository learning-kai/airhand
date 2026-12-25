import assert from "node:assert/strict";
import fs from "node:fs";
import { stripTypeScriptTypes } from "node:module";
import { test } from "node:test";
import vm from "node:vm";

// Exercise the real store, account transitions and sync queue without a native WebView.
function harness(storage = new Map<string, string>(), ios = false) {
  const config = { profileId: "pc", syncSettings: true, syncDevices: true, autoSyncIntervalMin: 0 };
  const ok = { ok: true, message: "sync_ok", syncedAt: 1, profiles: [] };
  const dav: any = { loadConfig: async () => config, sync: async () => ok };
  const timers: (() => void)[] = [];
  const listeners = new Map<string, () => void>();
  const events = {
    addEventListener(name: string, callback: () => void) { listeners.set(name, callback); },
    removeEventListener(name: string) { listeners.delete(name); },
  };
  const context: any = {
    listeners,
    IOS: ios,
    console: { warn() {} },
    document: { ...events, hidden: false },
    window: { ...events, setTimeout: (callback: () => void) => timers.push(callback) },
    clearTimeout() {}, clearInterval,
    localStorage: {
      getItem: (key: string) => storage.get(key) ?? null,
      setItem: (key: string, value: string) => storage.set(key, value),
    },
    DEFAULT_PRESET: "balanced", ENHANCE_LEVELS: ["off", "low"], SCROLL_STYLES: ["auto"],
    THEME_MODES: ["auto", "light", "dark"], THEME_STORAGE_KEY: "airhand.theme",
    UI_SCALE_STORAGE_KEY: "airhand.uiScale",
    applyThemeDom() {}, broadcastThemeToNative() {}, loadThemeMode: () => "auto",
    applyUiScaleDom: (s: string) => s, loadUiScale: () => "comfortable",
    api: { webdav: dav, appInfo: async () => ({ lang: "zh" }) },
    devices: { dedupDevices: (list: unknown[]) => list },
    setLang() {},
  };
  const source = ["store.ts", "sshClient.ts", "actions.ts"].map(file =>
    fs.readFileSync(new URL("../src/lib/" + file, import.meta.url), "utf8")
      .replace(/^import[\s\S]*?from "[^"]+";\r?\n/gm, "")
      .replace(/^export \{ .* \} from .*;\r?\n/gm, "")
  ).join("\n");
  const bindings = ["store", "sshStore", "updateAccountState", "captureAccountDataScope", "runCloudSync",
    "exportFrontendPrefs", "watchAccountSync", "readIosShareState"];
  vm.runInNewContext(stripTypeScriptTypes(source).replace(/\bexport\s+/g, "") +
    "\nObject.assign(globalThis, {" + bindings.join(",") + "});", context);
  const login = (userId: string) =>
    context.updateAccountState({ enabled: true, loggedIn: true, userId }, { hydrate: false });
  const run = (kind: string) => context.runCloudSync(kind, context.captureAccountDataScope());
  const edits = () => Array.from(context.exportFrontendPrefs().changedSettings);
  return { login, run, edits, store: context.store, watch: context.watchAccountSync, config, dav, ok, timers, context };
}

const tick = () => new Promise<void>(resolve => setImmediate(resolve));

test("legacy preferences migrate once, pending edits stay with their owner across switches and restart", () => {
  const storage = new Map([["airhand.theme", "dark"], ["airhand.localCursor", "0"]]);
  const h = harness(storage);
  h.login("A");
  assert.equal(h.store.get().themeMode, "dark");
  assert.equal(h.store.get().localCursor, false);
  h.store.setAutoKeyboard("virtual");
  h.store.setDevices([{ code: "111111" }], true);
  h.login("B");
  assert.equal(h.store.get().devices.length, 0);
  assert.equal(h.store.get().themeMode, "auto");
  assert.equal(h.store.get().autoKeyboard, "system");
  assert.equal(h.store.get().localCursor, true);
  assert.deepEqual(h.edits(), []);
  h.store.setThemeMode("light");
  h.login("A");
  assert.equal(h.store.get().autoKeyboard, "virtual");
  assert.deepEqual(h.edits(), ["shared.autoKeyboard", "desktop.autoKeyboard"]);
  const restarted = harness(storage);
  restarted.login("B");
  assert.equal(restarted.store.get().themeMode, "light");
  assert.deepEqual(restarted.edits(), ["shared.themeMode", "desktop.themeMode"]);
});

test("A to B to A discards a late response even when the user ID matches again", async () => {
  const h = harness();
  h.login("A");
  let resolve: (value: unknown) => void;
  h.dav.sync = () => new Promise(done => { resolve = done; });
  const pending = h.run("auto");
  await tick();
  h.login("B");
  h.login("A");
  resolve!({ ...h.ok, appliedDevices: [{ code: "222222" }], appliedShared: { localCursor: false } });
  assert.equal(await pending, false);
  assert.equal(h.store.get().localCursor, true);
  assert.equal(h.store.get().devices.length, 0);
  assert.equal(h.store.get().accountSync, null);
});

test("late SSH host lists and edits cannot overwrite a newer list after switching back", async () => {
  const h = harness();
  const pending: ((hosts: { id: string }[]) => void)[] = [];
  h.context.window.__TAURI_INTERNALS__ = {};
  h.context.invoke = () => new Promise(resolve => pending.push(resolve));
  const ssh = h.context.sshStore;
  h.login("A");
  ssh.saveHost({ id: "old", name: "Old", username: "demo", host: "demo.example" });
  ssh.deleteHost("old");
  h.login("B");
  h.login("A");
  const fresh = ssh.syncFromBackend();
  assert.equal(pending.length, 6);
  pending.pop()!([{ id: "current" }]);
  await fresh;
  for (const resolve of pending.reverse()) {
    resolve([{ id: "stale" }]);
    await tick();
    assert.equal(ssh.get().hosts[0].id, "current");
  }
  h.login("B");
  assert.equal(ssh.get().hosts.length, 0);
  h.login("A");
  assert.equal(ssh.get().hosts[0].id, "current");
});

test("serial auto and manual uploads keep edits made while the first upload is in flight", async () => {
  const h = harness();
  h.login("A");
  h.store.setLocalCursor(false);
  const sent: boolean[] = [];
  let resume: () => void;
  h.dav.sync = async (_: unknown, prefs: any) => {
    sent.push(prefs.shared.localCursor);
    if (sent.length === 1) await new Promise<void>(resolve => { resume = resolve; });
    assert.deepEqual(h.edits(), ["shared.localCursor"]);
    return { ...h.ok, appliedShared: { localCursor: prefs.shared.localCursor } };
  };
  const auto = h.run("auto");
  await tick();
  h.store.setLocalCursor(true);
  const manual = h.run("sync");
  assert.deepEqual(sent, [false]);
  resume!();
  await Promise.all([auto, manual]);
  assert.deepEqual(sent, [false, true]);
  assert.equal(h.store.get().localCursor, true);
  assert.deepEqual(h.edits(), []);
});

test("disabled and partial sync retain pending settings and remote changes never echo", async () => {
  const h = harness();
  h.login("A");
  h.store.setAutoClipboardSync(false);
  h.store.setLocalCursor(false);
  h.config.syncSettings = false;
  await h.run("sync");
  assert.equal(h.edits().length, 2);
  h.config.syncSettings = true;
  h.store.onPreferencesChanged(() => assert.fail("remote settings scheduled another upload"));
  h.dav.restore = async () => ({ ...h.ok, appliedShared: { localCursor: true }, appliedDesktop: { themeMode: "dark" } });
  await h.run("restore");
  assert.equal(h.store.get().themeMode, "dark");
  assert.equal(h.store.get().localCursor, true);
  assert.deepEqual(h.edits(), ["shared.autoClipboardSync"]);
  h.dav.pullRemote = async () => ({ ...h.ok, message: "pull_ok" });
  await h.run("pull");
  assert.deepEqual(h.edits(), ["shared.autoClipboardSync"]);
  await h.run("sync");
  assert.deepEqual(h.edits(), []);
});

test("watches retry failed pulls at the previous revision and notice remote deletions and canonical edits", async () => {
  const h = harness();
  h.login("A");
  const seen: (string | null)[] = [];
  const snapshots = [
    { revision: "1", profileRevisions: { pc: "a" } },
    { revision: "2", profileRevisions: { pc: "a", phone: "b" } },
    { revision: "2", profileRevisions: { pc: "a", phone: "b" } },
    { revision: "3", profileRevisions: { pc: "a" } },
    { revision: "4", profileRevisions: { pc: "a", "#preferences": "c" } },
    { revision: '"missing"', profileRevisions: {} },
  ];
  h.dav.watch = async (revision: string | null) => {
    seen.push(revision);
    return snapshots.shift() ?? new Promise(() => {});
  };
  let pulls = 0;
  h.dav.pullRemote = async () => {
    if (++pulls === 1) throw new Error("transient connection failure");
    return { ...h.ok, message: "pull_ok" };
  };
  const stop = h.watch(h.dav, "A");
  await tick();
  assert.deepEqual(seen, [null, "1"]);
  h.timers.shift()!();
  await tick();
  stop();
  assert.deepEqual(seen, [null, "1", "1", "2", "3", "4", '"missing"']);
  assert.equal(pulls, 4);
});

test("iOS shows peers before first share and retries a failed initial identity read", async () => {
  const h = harness(new Map(), true);
  h.login("A");
  h.context.invoke = async () => { throw new Error("busy"); };
  await assert.rejects(h.context.readIosShareState(), /busy/);
  assert.equal(h.store.get().iosHost, undefined);
  h.context.invoke = async () => ({ localCode: null, localHostKey: null, code: null });
  h.timers.shift()!();
  await tick();
  assert.equal(h.store.get().iosHost, null);
  h.context.invoke = async () => ({ localCode: "123456", localHostKey: "abc" });
  await h.context.readIosShareState();
  assert.equal(h.store.get().iosHost.code, "123456");
});

test("iOS keeps only the newest local identity in the active account", async () => {
  const h = harness(new Map(), true);
  h.context.invoke = async () => { throw new Error("temporarily unavailable"); };
  h.login("A");
  await assert.rejects(h.context.readIosShareState(), /temporarily unavailable/);
  assert.equal(h.store.get().iosHost, undefined);

  const pending: ((state: unknown) => void)[] = [];
  h.context.invoke = (command: string) => {
    assert.equal(command, "ios_share_state");
    return new Promise(resolve => pending.push(resolve));
  };
  const previous = h.context.readIosShareState();
  h.login("B");
  assert.equal(h.store.get().iosHost, undefined);
  pending.shift()!({ localCode: "111111" });
  assert.equal(await previous, null);
  assert.equal(h.store.get().iosHost, undefined);
  const slower = h.context.readIosShareState();
  const latest = h.context.readIosShareState();
  pending.pop()!({ code: "222222", localCode: "111111", localHostKey: "abc" });
  await latest;
  pending.shift()!({ localCode: "111111" });
  assert.equal(await slower, null);
  assert.equal(h.store.get().iosHost.code, "222222");
  assert.equal(h.store.get().iosHost.hostKey, "abc");
  h.context.invoke = async () => ({ localCode: null, localHostKey: null });
  await h.context.readIosShareState();
  assert.equal(h.store.get().iosHost.code, "222222");
  h.context.invoke = async () => { throw new Error("temporarily unavailable"); };
  await assert.rejects(h.context.readIosShareState(), /temporarily unavailable/);
  assert.equal(h.store.get().iosHost.code, "222222");
});

test("queued autos collapse without swallowing later edits or crossing a manual sync", async () => {
  const h = harness();
  h.login("A");
  let calls = 0;
  h.dav.sync = async () => { calls++; return h.ok; };
  await Promise.all([h.run("auto"), h.run("auto"), h.run("sync"), h.run("auto"), h.run("auto")]);
  assert.equal(calls, 3);
});

test("a network recovery wakes the same watch and a stopped watch releases its listeners", async () => {
  const h = harness();
  h.login("A");
  let calls = 0;
  h.dav.watch = async () => {
    if (++calls === 1) throw new Error("offline");
    return { revision: "same", profileRevisions: {} };
  };
  const stop = h.watch(h.dav, "A");
  await tick();
  assert.equal(calls, 1);
  h.context.listeners.get("online")();
  await tick();
  assert.equal(calls, 3);
  stop();
  await tick();
  assert.equal(h.context.listeners.size, 0);
  assert.equal(calls, 3);
});
