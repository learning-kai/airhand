import fs from "node:fs";

const helperImport = "import { mergeSyncDocuments, notifyRepoChanged, repoRevision, waitForRepoChange, withRepoFileLock } from './auth-sync.mjs';";

function replaceOnce(source, before, after, description) {
  const first = source.indexOf(before);
  if (first < 0 || source.indexOf(before, first + before.length) >= 0) {
    throw new Error(`expected one ${description} anchor in the account service`);
  }
  return source.slice(0, first) + after + source.slice(first + before.length);
}

function patchSyncRoutes(source) {
  if (source.includes(helperImport)) return source;

  let patched = replaceOnce(
    source,
    "import { promisify } from 'node:util';",
    `import { promisify } from 'node:util';\n${helperImport}`,
    "import list",
  );

  const oldRepoHandler = `async function handleRepo(req, res, user, fileName) {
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
}`;
  const newRepoHandler = `async function handleRepo(req, res, user, fileName) {
  const fp = safeRepoFile(user.id, fileName || 'airhand-sync.json');
  if (!fp) return json(res, 400, { error: 'bad_filename' });
  if (req.method === 'GET' || req.method === 'HEAD') {
    if (!fs.existsSync(fp)) return json(res, 404, { error: 'not_found' });
    const data = fs.readFileSync(fp);
    const revision = repoRevision(data);
    if (req.headers['if-none-match'] === revision) {
      res.writeHead(304, { ETag: revision, 'Cache-Control': 'no-store' });
      return res.end();
    }
    res.writeHead(200, {
      'Content-Type': 'application/json',
      'Content-Length': data.length,
      ETag: revision,
      'Cache-Control': 'no-store',
    });
    return req.method === 'HEAD' ? res.end() : res.end(data);
  }
  if (req.method === 'PUT') {
    const body = await readBody(req);
    const base = path.basename(fp);
    return withRepoFileLock(user.id, base, async () => {
      let nextBody = body;
      if (base === 'airhand-sync.json') {
        try {
          nextBody = mergeSyncDocuments(fs.existsSync(fp) ? fs.readFileSync(fp) : null, body);
        } catch {
          return json(res, 400, { error: 'invalid_sync_document' });
        }
        if (nextBody.length > MAX_BODY) {
          return json(res, 413, { error: 'sync_document_too_large' });
        }
      }
      const tmp = fp + '.tmp';
      fs.writeFileSync(tmp, nextBody, { mode: 0o640 });
      fs.renameSync(tmp, fp);
      if (base === 'airhand-sync.json') notifyRepoChanged(user.id, base);
      return json(res, 200, { ok: true, bytes: nextBody.length, revision: repoRevision(nextBody) });
    });
  }
  if (req.method === 'DELETE') {
    const base = path.basename(fp);
    return withRepoFileLock(user.id, base, async () => {
      try { fs.unlinkSync(fp); } catch {}
      if (base === 'airhand-sync.json') notifyRepoChanged(user.id, base);
      return json(res, 200, { ok: true });
    });
  }
  return json(res, 405, { error: 'method_not_allowed' });
}`;
  patched = replaceOnce(patched, oldRepoHandler, newRepoHandler, "repo handler");

  const oldDavPut = `  if (req.method === 'PUT') {
    const body = await readBody(req);
    const tmp = fp + '.tmp';
    fs.writeFileSync(tmp, body, { mode: 0o640 });
    fs.renameSync(tmp, fp);
    return text(res, 201, 'Created');
  }`;
  const newDavPut = `  if (req.method === 'PUT') {
    const body = await readBody(req);
    return withRepoFileLock(user.id, base, async () => {
      let nextBody = body;
      if (base === 'airhand-sync.json') {
        try {
          nextBody = mergeSyncDocuments(fs.existsSync(fp) ? fs.readFileSync(fp) : null, body);
        } catch {
          return text(res, 400, 'invalid sync document');
        }
        if (nextBody.length > MAX_BODY) return text(res, 413, 'sync document too large');
      }
      const tmp = fp + '.tmp';
      fs.writeFileSync(tmp, nextBody, { mode: 0o640 });
      fs.renameSync(tmp, fp);
      if (base === 'airhand-sync.json') notifyRepoChanged(user.id, base);
      return text(res, 201, 'Created');
    });
  }`;
  patched = replaceOnce(patched, oldDavPut, newDavPut, "DAV sync PUT merge");

  const oldDavDelete = `  if (req.method === 'DELETE') {
    try { fs.unlinkSync(fp); } catch {}
    return text(res, 204, '');
  }`;
  const newDavDelete = `  if (req.method === 'DELETE') {
    return withRepoFileLock(user.id, base, async () => {
      try { fs.unlinkSync(fp); } catch {}
      if (base === 'airhand-sync.json') notifyRepoChanged(user.id, base);
      return text(res, 204, '');
    });
  }`;
  patched = replaceOnce(patched, oldDavDelete, newDavDelete, "DAV sync DELETE notification");

  const oldDispatch = `      if (p.startsWith('/v1/repo/')) {
        const file = decodeURIComponent(p.slice('/v1/repo/'.length));
        return await handleRepo(req, res, user, file);
      }`;
  const newDispatch = `      if (p === '/v1/repo/changes' && req.method === 'GET') {
        const repoFile = safeRepoFile(user.id, 'airhand-sync.json');
        return waitForRepoChange({
          req,
          res,
          userId: user.id,
          fileName: 'airhand-sync.json',
          currentBytes: () => fs.existsSync(repoFile) ? fs.readFileSync(repoFile) : null,
        });
      }
      if (p.startsWith('/v1/repo/')) {
        const file = decodeURIComponent(p.slice('/v1/repo/'.length));
        return await handleRepo(req, res, user, file);
      }`;
  return replaceOnce(patched, oldDispatch, newDispatch, "repo route");
}

function patchUnchangedWrites(source) {
  if (source.includes("if (previousBody?.equals(nextBody))")) {
    if (source.split("if (previousBody?.equals(nextBody))").length !== 3) {
      throw new Error("incomplete account sync write patch");
    }
    return source;
  }
  const oldMerge = "nextBody = mergeSyncDocuments(fs.existsSync(fp) ? fs.readFileSync(fp) : null, body);";
  if (source.split(oldMerge).length !== 3) throw new Error("expected Repo and DAV merge handlers");
  const merge = `const previousBody = fs.existsSync(fp) ? fs.readFileSync(fp) : null;
          nextBody = mergeSyncDocuments(previousBody, body);`;
  const repo = source.replace(oldMerge, `${merge}
          if (previousBody?.equals(nextBody)) {
            return json(res, 200, { ok: true, bytes: nextBody.length, revision: repoRevision(nextBody) });
          }`);
  return repo.replace(oldMerge, `${merge}
          if (previousBody?.equals(nextBody)) return text(res, 201, 'Created');`);
}

export function patchAuthServer(source) {
  const pairingImport = "import { accountPairingLease } from './auth-sync.mjs';";
  const paired = patchUnchangedWrites(patchSyncRoutes(source));
  if (paired.includes(pairingImport)) return paired;
  const withImport = replaceOnce(paired, helperImport, helperImport + "\n" + pairingImport, "pairing import");
  const before = `function handleMe(req, res, user, currentSid) {
  const sessions = formatSessionList(user, currentSid);
  return json(res, 200, {`;
  return replaceOnce(withImport, before, `function handleMe(req, res, user, currentSid) {
  const sessions = formatSessionList(user, currentSid);
  res.setHeader('Cache-Control', 'no-store');
  return json(res, 200, {
    pairing_lease: req.headers['x-yunshu-pairing'] === '1' ? accountPairingLease(user.id) : undefined,`, "authenticated account verification");
}

if (process.argv[1] && import.meta.url === new URL(`file://${process.argv[1].replaceAll("\\", "/")}`).href) {
  const target = process.argv[2];
  if (!target) throw new Error("usage: node apply-auth-sync-patch.mjs <server.mjs>");
  const stat = fs.statSync(target);
  const source = fs.readFileSync(target, "utf8");
  const patched = patchAuthServer(source);
  if (patched === source) {
    console.log("account sync service already has the account sync patch");
  } else {
    const temp = `${target}.codex-tmp`;
    fs.writeFileSync(temp, patched, { mode: stat.mode & 0o777 });
    fs.chmodSync(temp, stat.mode & 0o777);
    fs.renameSync(temp, target);
    console.log("account sync service patch applied");
  }
}
