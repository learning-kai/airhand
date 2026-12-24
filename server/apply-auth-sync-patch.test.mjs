import assert from "node:assert/strict";
import test from "node:test";
import { patchAuthServer } from "./apply-auth-sync-patch.mjs";
import { accountPairingLease } from "./auth-sync.mjs";

const source = `import { promisify } from 'node:util';

function handleMe(req, res, user, currentSid) {
  const sessions = formatSessionList(user, currentSid);
  return json(res, 200, {
    id: user.id,
  });
}

async function handleRepo(req, res, user, fileName) {
  const fp = safeRepoFile(user.id, fileName || 'airhand-sync.json');
  if (!fp) return json(res, 400, { error: 'bad_filename' });
  if (req.method === 'GET' || req.method === 'HEAD') {
    if (!fs.existsSync(fp)) return json(res, 404, { error: 'not_found' });
    const st = fs.statSync(fp);
    if (req.method === 'HEAD') {
      res.writeHead(200, { 'Content-Type': 'application/json', 'Content-Length': st.size });
      return res.end();
    }
    const data = fs.readFileSync(fp);
    res.writeHead(200, { 'Content-Type': 'application/json', 'Content-Length': data.length });
    return res.end(data);
  }
  if (req.method === 'PUT') {
    const body = await readBody(req);
    if (path.basename(fp) === 'airhand-sync.json') {
      try { JSON.parse(body.toString('utf8')); } catch { return json(res, 400, { error: 'invalid_json' }); }
    }
    const tmp = fp + '.tmp';
    fs.writeFileSync(tmp, body, { mode: 0o640 });
    fs.renameSync(tmp, fp);
    return json(res, 200, { ok: true, bytes: body.length });
  }
  if (req.method === 'DELETE') {
    try { fs.unlinkSync(fp); } catch {}
    return json(res, 200, { ok: true });
  }
  return json(res, 405, { error: 'method_not_allowed' });
}

async function handleDav(req, res, user, restPath) {
  const name = restPath.replace(/^\\/+/, '') || 'airhand-sync.json';
  const base = path.basename(name) || 'airhand-sync.json';
  const fp = safeRepoFile(user.id, base);
  if (!fp) return text(res, 400, 'bad path');
  if (req.method === 'PUT') {
    const body = await readBody(req);
    const tmp = fp + '.tmp';
    fs.writeFileSync(tmp, body, { mode: 0o640 });
    fs.renameSync(tmp, fp);
    return text(res, 201, 'Created');
  }
  if (req.method === 'DELETE') {
    try { fs.unlinkSync(fp); } catch {}
    return text(res, 204, '');
  }
  return text(res, 405, 'Method Not Allowed', { Allow: 'OPTIONS, HEAD, GET, PUT, DELETE' });
}

      if (p.startsWith('/v1/repo/')) {
        const file = decodeURIComponent(p.slice('/v1/repo/'.length));
        return await handleRepo(req, res, user, file);
      }`;

test("patches only once and wires the authenticated change route", () => {
  const patched = patchAuthServer(source);
  assert.match(patched, /auth-sync\.mjs/);
  assert.match(patched, /p === '\/v1\/repo\/changes'/);
  assert.match(patched, /mergeSyncDocuments\(/);
  assert.equal(patched.split("if (previousBody?.equals(nextBody))").length, 3);
  assert.match(patched, /if \(previousBody\?\.equals\(nextBody\)\) return text\(res, 201, 'Created'\)/);
  assert.equal((patched.match(/return withRepoFileLock\(user\.id, base, async/g) || []).length, 4);
  assert.match(patched, /base === 'airhand-sync.json'\) notifyRepoChanged\(user\.id, base\)/);
  assert.match(patched, /invalid sync document/);
  assert.match(patched, /pairing_lease: req.headers\['x-yunshu-pairing'\] === '1' \? accountPairingLease\(user.id\) : undefined/);
  assert.match(patched, /sync document too large/);
  assert.match(patched, /auth-sync\.mjs/);
  assert.equal(patchAuthServer(patched), patched);
});

test("pairing credentials are account scoped, rotate and overlap for one slot", () => {
  const now = 120_000 * 50;
  const alice = accountPairingLease("alice", now);
  assert.equal(alice.account_id, "alice");
  assert.match(alice.current, /^[a-f0-9]{64}$/);
  assert.equal(alice.expires_at, now + 120_000);
  assert.equal(alice.current, accountPairingLease("alice", now + 61_000).current);
  assert.equal(alice.current, accountPairingLease("alice", now + 120_000).previous);
  assert.notEqual(alice.current, accountPairingLease("alice", now + 240_000).previous);
  assert.notEqual(alice.current, accountPairingLease("bob", now).current);
  assert.throws(() => accountPairingLease("", now));
});

test("rejects an unexpected upstream service layout without changing source", () => {
  assert.throws(() => patchAuthServer("import { promisify } from 'node:util';"));
});
