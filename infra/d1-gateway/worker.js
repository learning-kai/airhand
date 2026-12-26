/**
 * AirHand Private D1 SQL Gateway Worker
 *
 * Exposes Cloudflare D1 (`env.DB`) to stateless `auth-server` instances over HTTPS
 * with constant-time Bearer token auth, lossless BLOB base64 marshaling, and atomic batching.
 *
 * Endpoints:
 *   GET  /healthz -> 200 {"ok": true}
 *   POST /sql     -> Authorization: Bearer <GATEWAY_TOKEN>
 *                    Body: {"statements": [{"sql": "...", "params": [...]}]}
 */

const MAX_STATEMENTS = 200;

function timingSafeEqual(a, b) {
  const enc = new TextEncoder();
  const ab = enc.encode(a || "");
  const bb = enc.encode(b || "");
  const maxLen = Math.max(ab.length, bb.length);
  let diff = ab.length ^ bb.length;
  for (let i = 0; i < maxLen; i++) {
    diff |= (ab[i] || 0) ^ (bb[i] || 0);
  }
  return diff === 0;
}

function decodeParam(v) {
  if (v && typeof v === "object" && !Array.isArray(v) && typeof v.$blob === "string") {
    const bin = atob(v.$blob);
    const out = new Uint8Array(bin.length);
    for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
    return out;
  }
  return v === undefined ? null : v;
}

function encodeValue(v) {
  if (v instanceof Uint8Array || v instanceof ArrayBuffer) {
    const bytes = v instanceof Uint8Array ? v : new Uint8Array(v);
    let bin = "";
    for (let i = 0; i < bytes.length; i++) bin += String.fromCharCode(bytes[i]);
    return { $blob: btoa(bin) };
  }
  if (Array.isArray(v) && v.every((x) => typeof x === "number" && x >= 0 && x <= 255)) {
    let bin = "";
    for (let i = 0; i < v.length; i++) bin += String.fromCharCode(v[i]);
    return { $blob: btoa(bin) };
  }
  return v;
}

function encodeRow(row) {
  if (!row || typeof row !== "object") return row;
  const out = {};
  for (const [k, v] of Object.entries(row)) {
    out[k] = encodeValue(v);
  }
  return out;
}

function jsonResp(status, body) {
  return new Response(JSON.stringify(body), {
    status,
    headers: {
      "Content-Type": "application/json; charset=utf-8",
      "Cache-Control": "no-store",
    },
  });
}

export default {
  async fetch(request, env) {
    const url = new URL(request.url);
    if (request.method === "GET" && url.pathname === "/healthz") {
      return jsonResp(200, { ok: true });
    }
    if (request.method !== "POST" || url.pathname !== "/sql") {
      return jsonResp(404, { ok: false, error: "not_found" });
    }

    const expected = (env.GATEWAY_TOKEN || "").trim();
    if (!expected) {
      return jsonResp(503, { ok: false, error: "gateway_token_not_configured" });
    }
    const auth = request.headers.get("Authorization") || "";
    const token = auth.startsWith("Bearer ") ? auth.slice(7).trim() : "";
    if (!token || !timingSafeEqual(token, expected)) {
      return jsonResp(401, { ok: false, error: "unauthorized" });
    }

    let body;
    try {
      body = await request.json();
    } catch {
      return jsonResp(400, { ok: false, error: "invalid_json" });
    }
    const stmts = Array.isArray(body?.statements) ? body.statements : null;
    if (!stmts || stmts.length === 0 || stmts.length > MAX_STATEMENTS) {
      return jsonResp(400, { ok: false, error: "invalid_statements_count" });
    }

    try {
      const prepared = stmts.map((item) => {
        const sql = typeof item?.sql === "string" ? item.sql.trim() : "";
        if (!sql) throw new Error("empty_sql");
        const rawParams = Array.isArray(item.params) ? item.params : [];
        const params = rawParams.map(decodeParam);
        const stmt = env.DB.prepare(sql);
        return params.length > 0 ? stmt.bind(...params) : stmt;
      });
      const results = await env.DB.batch(prepared);
      const formatted = results.map((res) => ({
        results: Array.isArray(res.results) ? res.results.map(encodeRow) : [],
        meta: {
          changes: res.meta?.changes ?? 0,
          last_row_id: res.meta?.last_row_id ?? 0,
          rows_read: res.meta?.rows_read ?? 0,
          rows_written: res.meta?.rows_written ?? 0,
        },
      }));
      return jsonResp(200, { ok: true, results: formatted });
    } catch (err) {
      const msg = err && err.message ? String(err.message) : String(err);
      return jsonResp(400, { ok: false, error: msg });
    }
  },
};
