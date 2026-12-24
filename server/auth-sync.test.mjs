import assert from "node:assert/strict";
import { EventEmitter } from "node:events";
import test from "node:test";
import {
  mergeSyncDocuments,
  notifyRepoChanged,
  repoRevision,
  waitForRepoChange,
  withRepoFileLock,
} from "./auth-sync.mjs";

const encode = (value) => Buffer.from(JSON.stringify(value));
const decode = (value) => JSON.parse(value.toString("utf8"));

test("repeated field uploads preserve the exact revision and explicit restores still apply", () => {
  const upload = (id, updatedAt, shared, changedSettings = ["*"]) => encode({
    latestProfileId: id, updatedAt, profiles: { [id]: { shared, updatedAt, changedSettings } },
  });
  const first = mergeSyncDocuments(null, upload("a", 3, { themeMode: "light", autoClipboardSync: false }));
  const same = upload("a", 11, { autoClipboardSync: false, themeMode: "light" });
  assert.strictEqual(mergeSyncDocuments(first, same), first);
  const second = mergeSyncDocuments(first, upload("b", 20, { themeMode: "dark" }));
  const idle = upload("a", 90, { themeMode: "light", autoClipboardSync: false }, []);
  assert.strictEqual(mergeSyncDocuments(second, idle), second);
  const restored = mergeSyncDocuments(second, same);
  assert.notEqual(repoRevision(second), repoRevision(restored));
  assert.equal(decode(restored).preferences.shared.themeMode, "light");
  assert.strictEqual(mergeSyncDocuments(restored, same), restored);
});

test("a phone edit and a concurrent desktop edit survive stale device-only uploads", () => {
  let bytes = encode({ profiles: {
    "旧手机": { updatedAt: 5, android: { themeMode: "auto", enableClipboardSync: true, autoShowKeyboard: false } },
  } });
  const save = (id, changedSettings, shared) => {
    bytes = mergeSyncDocuments(bytes, encode({
      latestProfileId: id, profiles: { [id]: { profileId: id, updatedAt: 1, changedSettings, shared } },
    }));
  };
  save("pc", ["shared.themeMode"], { themeMode: "dark", autoClipboardSync: true });
  save("旧手机", ["shared.autoClipboardSync"], { themeMode: "auto", autoClipboardSync: false });
  save("pc", [], { themeMode: "light", autoClipboardSync: true });
  const merged = decode(bytes);
  assert.deepEqual(merged.preferences.shared, { themeMode: "dark", autoClipboardSync: false, autoKeyboard: "off" });
  assert.equal(merged.profiles.pc.changedSettings, undefined);
  assert.equal(merged.profiles["旧手机"].profileId, "旧手机");
  save("pc", ["*"], { themeMode: "light", autoClipboardSync: true });
  assert.equal(decode(bytes).preferences.shared.themeMode, "light");
});

test("legacy clients only change settings that differ from their own previous profile", () => {
  const desktop = { profileId: "desk", updatedAt: 3, desktop: { themeMode: "dark" } };
  const phone = { profileId: "phone", updatedAt: 7, android: { themeMode: "light", autoShowKeyboard: true, autoUseVirtualKeyboard: true } };
  const previous = encode({ profiles: { desk: desktop, phone } });
  const merged = decode(mergeSyncDocuments(previous, encode({
    profiles: { desk: { ...desktop, updatedAt: 8, devices: [{ code: "123456" }] } },
    preferences: { shared: { themeMode: "auto" } },
  })));
  assert.equal(merged.preferences.shared.themeMode, "light");
  assert.equal(merged.preferences.shared.autoKeyboard, "virtual");
  assert.equal(merged.profiles.desk.devices.length, 1);
});

test("Repo and WebDAV writes can share a per-account file lock without lost updates", async () => {
  const document = { profiles: {} };
  const write = (profileId) =>
    withRepoFileLock("same-account", "airhand-sync.json", async () => {
      const snapshot = { ...document.profiles };
      await new Promise((resolve) => setTimeout(resolve, 2));
      document.profiles = { ...snapshot, [profileId]: { updatedAt: Date.now() } };
    });

  await Promise.all([write("desktop"), write("phone"), write("tablet")]);
  assert.deepEqual(Object.keys(document.profiles).sort(), ["desktop", "phone", "tablet"]);
});

test("concurrent account sync writes preserve profiles from other devices", () => {
  const stored = encode({
    schemaVersion: 2,
    updatedAt: 30,
    latestProfileId: "phone",
    profiles: {
      phone: { profileId: "phone", updatedAt: 30, deviceName: "Phone" },
    },
    backups: [],
  });
  const staleDesktopWrite = encode({
    schemaVersion: 2,
    updatedAt: 20,
    latestProfileId: "desktop",
    profiles: {
      desktop: { profileId: "desktop", updatedAt: 20, deviceName: "Desktop" },
    },
    backups: [],
  });

  const merged = decode(mergeSyncDocuments(stored, staleDesktopWrite));
  assert.deepEqual(Object.keys(merged.profiles).sort(), ["desktop", "phone"]);
  assert.equal(merged.latestProfileId, "phone");
  assert.equal(merged.updatedAt, 30);
});

test("a stale write cannot replace a newer version of the same device profile", () => {
  const stored = encode({
    schemaVersion: 2,
    updatedAt: 50,
    latestProfileId: "desktop",
    profiles: {
      desktop: { profileId: "desktop", updatedAt: 50, deviceName: "New name" },
    },
    backups: [],
  });
  const stale = encode({
    schemaVersion: 2,
    updatedAt: 40,
    latestProfileId: "desktop",
    profiles: {
      desktop: { profileId: "desktop", updatedAt: 40, deviceName: "Old name" },
    },
    backups: [],
  });

  const merged = decode(mergeSyncDocuments(stored, stale));
  assert.equal(merged.profiles.desktop.deviceName, "New name");
});

test("revision is stable for identical bytes and changes when the document changes", () => {
  const first = Buffer.from('{"a":1}');
  const second = Buffer.from('{"a":2}');
  assert.equal(repoRevision(first), repoRevision(Buffer.from(first)));
  assert.notEqual(repoRevision(first), repoRevision(second));
});

test("invalid account sync payloads are rejected", () => {
  assert.throws(() => mergeSyncDocuments(null, Buffer.from("not json")));
  assert.throws(() => mergeSyncDocuments(null, encode({ profiles: [] })));
});

test("invalid profile keys cannot alter the merged document prototype", () => {
  const hostile = Buffer.from(
    '{"profiles":{"__proto__":{"admin":true},"constructor":{"admin":true},"safe-device":{"profileId":"safe-device","updatedAt":4}}}',
  );
  const merged = mergeSyncDocuments(null, hostile);
  const decoded = decode(merged);
  assert.deepEqual(Object.keys(decoded.profiles), ["safe-device"]);
  assert.equal(Object.hasOwn(decoded.profiles, "__proto__"), false);
});

test("account change notifications wake only that account's long poll", async () => {
  let bytes = encode({ schemaVersion: 2, profiles: {} });
  const revision = repoRevision(bytes);
  const req = new EventEmitter();
  req.headers = { "if-none-match": revision };
  const res = new EventEmitter();
  res.destroyed = false;
  res.writableEnded = false;
  let resolveResponse;
  const response = new Promise((resolve) => {
    resolveResponse = resolve;
    res.writeHead = (status, headers) => {
      res.statusCode = status;
      res.headers = headers;
    };
    res.end = (body) => {
      res.writableEnded = true;
      resolve({ status: res.statusCode, headers: res.headers, body });
    };
  });
  waitForRepoChange({
    req,
    res,
    userId: "account-a",
    fileName: "airhand-sync.json",
    currentBytes: () => bytes,
    timeoutMs: 1_000,
  });

  bytes = encode({ schemaVersion: 2, profiles: { phone: { updatedAt: 10 } } });
  notifyRepoChanged("account-b", "airhand-sync.json");
  await new Promise((resolve) => setTimeout(resolve, 5));
  notifyRepoChanged("account-a", "airhand-sync.json");
  const result = await response;

  assert.equal(result.status, 200);
  const snapshot = JSON.parse(result.body);
  assert.equal(snapshot.revision, repoRevision(bytes));
  assert.match(snapshot.profileRevisions.phone, /^[a-f0-9]{64}$/);
});

test("unchanged long polls return the current profile revisions", async () => {
  const bytes = encode({ schemaVersion: 2, profiles: {} });
  const req = new EventEmitter();
  req.headers = { "if-none-match": repoRevision(bytes) };
  const res = new EventEmitter();
  res.destroyed = false;
  res.writableEnded = false;
  let resolveResponse;
  const response = new Promise((resolve) => {
    resolveResponse = resolve;
    res.writeHead = (status, headers) => {
      res.statusCode = status;
      res.headers = headers;
    };
    res.end = (body) => {
      res.writableEnded = true;
      resolve({ status: res.statusCode, headers: res.headers, body });
    };
  });
  const keepAlive = setInterval(() => {}, 1_000);
  waitForRepoChange({
    req,
    res,
    userId: "account-timeout",
    fileName: "airhand-sync.json",
    currentBytes: () => bytes,
    timeoutMs: 5,
  });
  let result;
  try {
    result = await response;
  } finally {
    clearInterval(keepAlive);
  }
  assert.equal(result.status, 200);
  assert.deepEqual(JSON.parse(result.body).profileRevisions, {});
});

test("long polls enforce the per-account watcher limit and return a valid response", () => {
  const bytes = encode({ schemaVersion: 2, profiles: {} });
  const revision = repoRevision(bytes);
  const pending = [];
  const makeResponse = () => {
    const req = new EventEmitter();
    req.headers = { "if-none-match": revision };
    const res = new EventEmitter();
    res.destroyed = false;
    res.writableEnded = false;
    res.writeHead = (status, headers) => {
      res.statusCode = status;
      res.headers = headers;
    };
    res.end = (body) => {
      res.writableEnded = true;
      res.body = body;
    };
    return { req, res };
  };

  for (let index = 0; index < 12; index += 1) {
    const entry = makeResponse();
    pending.push(entry);
    waitForRepoChange({
      ...entry,
      userId: "account-limit",
      fileName: "airhand-sync.json",
      currentBytes: () => bytes,
      timeoutMs: 10_000,
    });
    assert.equal(entry.res.writableEnded, false);
  }

  const limited = makeResponse();
  waitForRepoChange({
    ...limited,
    userId: "account-limit",
    fileName: "airhand-sync.json",
    currentBytes: () => bytes,
    timeoutMs: 10_000,
  });

  assert.equal(limited.res.statusCode, 429);
  assert.equal(limited.res.headers.ETag, revision);
  assert.deepEqual(JSON.parse(limited.res.body), { error: "too_many_watchers" });
  for (const entry of pending) entry.req.emit("aborted");
});
