import { createHash, createHmac, randomBytes } from "node:crypto";
import { isDeepStrictEqual } from "node:util";

// Volatile, independent of the signing keys for login, relay and room tickets.
// Two adjacent slots keep the 60 s verification loops from racing at rollover.
const pairingRoot = randomBytes(32);
const pairingSlotMs = 120_000;

export function accountPairingLease(userId, now = Date.now()) {
  if (typeof userId !== "string" || !userId.trim()) throw new Error("missing account identity");
  const slot = Math.floor(now / pairingSlotMs);
  const key = (index) => createHmac("sha256", pairingRoot)
    .update(JSON.stringify(["yunshu-pairing-v1", userId, index]))
    .digest("hex");
  return {
    account_id: userId,
    current: key(slot),
    previous: key(slot - 1),
    expires_at: now + pairingSlotMs,
  };
}

const repoWatchers = new Map();
const repoFileLocks = new Map();
const MAX_WATCHERS_PER_USER = 12;
const DEFAULT_WATCH_TIMEOUT_MS = 25_000;

function isRecord(value) {
  return value !== null && typeof value === "object" && !Array.isArray(value);
}

function parseDocument(bytes, label) {
  let document;
  try {
    document = JSON.parse(Buffer.from(bytes).toString("utf8"));
  } catch {
    throw new Error(`${label} is not valid JSON`);
  }
  if (!isRecord(document) || !isRecord(document.profiles)) {
    throw new Error(`${label} has an invalid sync document shape`);
  }
  return document;
}

function profileUpdatedAt(profile) {
  const value = Number(profile?.updatedAt);
  return Number.isFinite(value) && value > 0 ? value : 0;
}

function validProfileId(profileId) {
  return (
    // Older Android releases kept Unicode letters and digits from the device name.
    /^[\p{L}\p{Nd}._-]{1,128}$/u.test(profileId) &&
    !["__proto__", "constructor", "prototype"].includes(profileId)
  );
}

export function repoRevision(bytes) {
  return `"${createHash("sha256").update(bytes).digest("hex")}"`;
}

// The server serializes independent field edits in commit order. A profile's
// device timestamp never decides which account preference should win.
const preferenceGroups = ["shared", "desktop", "android"];
function profilePreferences(profile) {
  const shared = { ...profile?.shared };
  const desktop = { ...profile?.desktop };
  const android = { ...profile?.android };
  shared.themeMode ??= desktop.themeMode ?? android.themeMode;
  shared.autoClipboardSync ??= android.enableClipboardSync;
  shared.autoKeyboard ??= desktop.autoKeyboard;
  if (shared.autoKeyboard == null && typeof android.autoShowKeyboard === "boolean") {
    shared.autoKeyboard = !android.autoShowKeyboard ? "off" :
      android.autoUseVirtualKeyboard ? "virtual" : "system";
  }
  return { shared, desktop, android };
}

function mergePreferences(target, profile, oldProfile, changed) {
  const next = profilePreferences(profile);
  const old = profilePreferences(oldProfile);
  for (const group of preferenceGroups) {
    const values = target[group];
    for (const [key, value] of Object.entries(next[group])) {
      if (value == null || !/^[a-zA-Z][a-zA-Z0-9]{0,63}$/.test(key) ||
          key === "constructor" || key === "prototype") continue;
      const modified = changed
        ? changed.has("*") || changed.has(group + "." + key)
        : !isDeepStrictEqual(old[group][key], value);
      if (!Object.hasOwn(values, key) || (modified && !isDeepStrictEqual(values[key], value))) {
        values[key] = value;
      }
    }
  }
}

function storedPreferences(document) {
  if (preferenceGroups.every((group) => isRecord(document.preferences?.[group]))) {
    return Object.fromEntries(preferenceGroups.map(group => [group, { ...document.preferences[group] }]));
  }
  const preferences = { shared: {}, desktop: {}, android: {} };
  const legacy = Object.values(document.profiles).filter(isRecord)
    .sort((a, b) => profileUpdatedAt(a) - profileUpdatedAt(b));
  for (const profile of legacy) mergePreferences(preferences, profile);
  return preferences;
}

/** Merge account sync documents so a stale device cannot erase other device profiles. */
export function mergeSyncDocuments(previousBytes, incomingBytes) {
  const incoming = parseDocument(incomingBytes, "incoming sync document");
  const previous = previousBytes
    ? parseDocument(previousBytes, "stored sync document")
    : { schemaVersion: 0, updatedAt: 0, latestProfileId: "", profiles: {}, backups: [] };
  const profiles = Object.assign(Object.create(null), previous.profiles);
  const preferences = storedPreferences(previous);

  const entries = Object.entries(incoming.profiles);
  for (const [profileId, candidate] of entries) {
    if (!validProfileId(profileId) || !isRecord(candidate)) {
      if (candidate?.changedSettings !== undefined) throw new Error("invalid account profile");
      continue;
    }
    const current = profiles[profileId];
    const { changedSettings, ...profile } = candidate;
    profile.profileId = profileId;
    if (changedSettings !== undefined && changedSettings !== null && !Array.isArray(changedSettings)) {
      throw new Error("invalid changed settings list");
    }
    const edits = Array.isArray(changedSettings) ? new Set(changedSettings) : null;
    if (edits) {
      if (incoming.latestProfileId !== profileId || entries.length !== 1) {
        throw new Error("expected one local account profile");
      }
      mergePreferences(preferences, profile, current, edits);
      // A reconnect or retry may send the same content with a different clock.
      // An explicit edit can still change the account default without changing this profile.
      if (isRecord(current) && isDeepStrictEqual({ ...profile, updatedAt: current.updatedAt }, current)
          && isDeepStrictEqual(preferences, previous.preferences)
          && (Number(incoming.schemaVersion) || 0) <= (Number(previous.schemaVersion) || 0)) {
        return previousBytes;
      }
      // The canonical preferences are authoritative across clients with different clocks.
      profile.updatedAt = Math.max(Date.now(), profileUpdatedAt(current) + 1);
    } else if (isRecord(current) && profileUpdatedAt(profile) < profileUpdatedAt(current)) {
      continue;
    }
    if (!edits) mergePreferences(preferences, profile, current, null);
    profiles[profileId] = profile;
  }

  const latest = Object.entries(profiles).reduce(
    (best, [profileId, profile]) =>
      profileUpdatedAt(profile) > best.updatedAt
        ? { profileId, updatedAt: profileUpdatedAt(profile) }
        : best,
    { profileId: "", updatedAt: 0 },
  );
  const document = {
    ...previous,
    ...incoming,
    schemaVersion: Math.max(Number(previous.schemaVersion) || 0, Number(incoming.schemaVersion) || 0),
    updatedAt: Math.max(Number(previous.updatedAt) || 0, latest.updatedAt),
    latestProfileId: latest.profileId || incoming.latestProfileId || previous.latestProfileId || "",
    profiles,
    preferences,
    backups: Array.isArray(incoming.backups) ? incoming.backups : [],
  };
  return Buffer.from(JSON.stringify(document));
}

function watcherKey(userId, fileName) {
  return `${userId}\u0000${fileName}`;
}

function repoProfileRevisions(bytes) {
  if (bytes === null) return {};
  try {
    const document = parseDocument(bytes, "stored sync document");
    const revisions = Object.fromEntries(
      Object.entries(document.profiles)
        .filter(([profileId, profile]) => validProfileId(profileId) && isRecord(profile))
        .map(([profileId, profile]) => [
          profileId,
          createHash("sha256").update(JSON.stringify({ ...profile, updatedAt: 0 })).digest("hex"),
        ]),
    );
    if (isRecord(document.preferences)) {
      revisions["#preferences"] = createHash("sha256").update(JSON.stringify(document.preferences)).digest("hex");
    }
    return revisions;
  } catch {
    return {};
  }
}

function sendRepoSnapshot(res, revision, profileRevisions) {
  if (res.destroyed || res.writableEnded) return;
  const body = JSON.stringify({ revision, profileRevisions });
  res.writeHead(200, {
    "Content-Type": "application/json; charset=utf-8",
    "Content-Length": Buffer.byteLength(body),
    "Cache-Control": "no-store",
    ETag: revision,
  });
  res.end(body);
}

function sendWatcherLimit(res, revision) {
  if (res.destroyed || res.writableEnded) return;
  const body = JSON.stringify({ error: "too_many_watchers" });
  res.writeHead(429, {
    "Content-Type": "application/json; charset=utf-8",
    "Content-Length": Buffer.byteLength(body),
    "Cache-Control": "no-store",
    ETag: revision,
  });
  res.end(body);
}

/** Serialize read/merge/write cycles for one account file across Repo and WebDAV routes. */
export async function withRepoFileLock(userId, fileName, action) {
  const key = watcherKey(userId, fileName);
  const previous = repoFileLocks.get(key) || Promise.resolve();
  let release;
  const barrier = new Promise((resolve) => {
    release = resolve;
  });
  const current = previous.then(() => barrier);
  repoFileLocks.set(key, current);

  await previous;
  try {
    return await action();
  } finally {
    release();
    if (repoFileLocks.get(key) === current) repoFileLocks.delete(key);
  }
}

export function notifyRepoChanged(userId, fileName) {
  const key = watcherKey(userId, fileName);
  for (const wake of [...(repoWatchers.get(key) || [])]) wake();
}

/** Wait for an authenticated caller's own repository file revision to change. */
export function waitForRepoChange({
  req,
  res,
  userId,
  fileName,
  currentBytes,
  timeoutMs = DEFAULT_WATCH_TIMEOUT_MS,
}) {
  const currentSnapshot = () => {
    const bytes = currentBytes();
    return {
      revision: bytes === null ? '"missing"' : repoRevision(bytes),
      profileRevisions: repoProfileRevisions(bytes),
    };
  };
  const initialSnapshot = currentSnapshot();
  const requestedRevision = req.headers["if-none-match"];
  if (typeof requestedRevision !== "string" || requestedRevision !== initialSnapshot.revision) {
    return sendRepoSnapshot(res, initialSnapshot.revision, initialSnapshot.profileRevisions);
  }

  const key = watcherKey(userId, fileName);
  let watchers = repoWatchers.get(key);
  if (!watchers) {
    watchers = new Set();
    repoWatchers.set(key, watchers);
  }
  let userWatcherCount = 0;
  for (const [watchKey, entries] of repoWatchers) {
    if (watchKey.startsWith(`${userId}\u0000`)) userWatcherCount += entries.size;
  }
  if (userWatcherCount >= MAX_WATCHERS_PER_USER) {
    if (watchers.size === 0) repoWatchers.delete(key);
    return sendWatcherLimit(res, initialSnapshot.revision);
  }

  let settled = false;
  const cleanup = () => {
    if (settled) return;
    settled = true;
    clearTimeout(timer);
    watchers.delete(wake);
    if (watchers.size === 0) repoWatchers.delete(key);
    req.removeListener("aborted", cleanup);
    res.removeListener("close", cleanup);
  };
  const finish = (snapshot = currentSnapshot()) => {
    if (settled) return;
    cleanup();
    sendRepoSnapshot(res, snapshot.revision, snapshot.profileRevisions);
  };
  const wake = () => {
    const snapshot = currentSnapshot();
    if (snapshot.revision !== initialSnapshot.revision) finish(snapshot);
  };
  const timer = setTimeout(finish, timeoutMs);
  timer.unref?.();
  watchers.add(wake);
  req.once("aborted", cleanup);
  res.once("close", cleanup);

  // Close the registration race with a write between the first read and watcher add.
  wake();
}
