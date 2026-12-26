#!/usr/bin/env python3
"""
AirHand Self-Hosted Email Auth & Single-File Cloud Sync Server
Zero third-party dependencies (Python 3.10+ standard library only).

Features:
- Email + Password login (scrypt salted password hash, constant-time verify)
- Email 6-digit OTP login / auto-register / forgot-password reset
- SMTP (SSL / STARTTLS) or Resend HTTPS API delivery, with console fallback for local dev
- IP + Email rate limiting (60s per-email cooldown, 15 sends/hour per IP, max 5 OTP retries)
- Optional invite-only whitelist (ALLOWED_EMAILS) or open registration (ALLOW_REGISTRATION=true)
- Cross-device QR sign-in (/v1/auth/qr/create, info, scan, confirm, poll)
- Multi-device session listing & remote session kick (/v1/auth/sessions, revoke, logout, /v1/me)
- Per-user single-file WebDAV-compatible cloud sync (/v1/repo/<filename>)
"""

from __future__ import annotations

import base64
import hashlib
import hmac
import http.client
import json
import logging
import os
import re
import secrets
import smtplib
import sqlite3
import ssl
import threading
import time
import urllib.error
import urllib.parse
import urllib.request
from email.message import EmailMessage
from http import HTTPStatus
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from typing import Any

logging.basicConfig(
    level=os.environ.get("LOG_LEVEL", "INFO").upper(),
    format="%(asctime)s [%(levelname)s] %(message)s",
)
log = logging.getLogger("airhand-auth")

# ==============================================================================
# Configuration (via environment variables)
# ==============================================================================
HOST = os.environ.get("AUTH_HOST", "0.0.0.0")
PORT = int(os.environ.get("AUTH_PORT", "8787"))
DATA_DIR = Path(os.environ.get("AUTH_DATA_DIR", "./data")).resolve()
DB_PATH = DATA_DIR / "airhand_auth.db"
REPO_DIR = DATA_DIR / "repo"

SESSION_TTL_DAYS = int(os.environ.get("SESSION_TTL_DAYS", "30"))
OTP_TTL_SECS = int(os.environ.get("OTP_TTL_SECS", "600"))
OTP_COOLDOWN_SECS = int(os.environ.get("OTP_COOLDOWN_SECS", "60"))
OTP_MAX_ATTEMPTS = int(os.environ.get("OTP_MAX_ATTEMPTS", "5"))
OTP_IP_HOURLY_LIMIT = int(os.environ.get("OTP_IP_HOURLY_LIMIT", "15"))
QR_TTL_SECS = int(os.environ.get("QR_TTL_SECS", "180"))
MAX_REPO_BYTES = int(os.environ.get("MAX_REPO_BYTES", str(4 * 1024 * 1024)))
MAX_REPO_FILES = int(os.environ.get("MAX_REPO_FILES", "32"))
MAX_REPO_TOTAL_BYTES = int(os.environ.get("MAX_REPO_TOTAL_BYTES", str(16 * 1024 * 1024)))

_LOOPBACK_IPS = frozenset({"127.0.0.1", "::1", "::ffff:127.0.0.1", "localhost"})
_raw_trusted_proxies = os.environ.get("TRUSTED_PROXIES", "").strip()
if _raw_trusted_proxies.lower() in ("none", "off", "false", "0"):
    TRUSTED_PROXIES: set[str] = set()
elif _raw_trusted_proxies:
    TRUSTED_PROXIES = {p.strip() for p in _raw_trusted_proxies.split(",") if p.strip()}
else:
    # Default-trust local loopback reverse proxies (Nginx / Caddy / 1Panel / Baota)
    # so client_ip() resolves real public IPs instead of 127.0.0.1 out of the box.
    TRUSTED_PROXIES = {"127.0.0.1", "::1", "::ffff:127.0.0.1"}


def _normalize_ip(raw: str) -> str:
    s = (raw or "").strip()
    if not s:
        return ""
    if s.startswith("["):
        end = s.find("]")
        if end > 1:
            s = s[1:end]
    elif s.count(":") == 1 and "." in s:
        # IPv4 with port, e.g. 1.2.3.4:54321
        s = s.split(":", 1)[0]
    if s.lower().startswith("::ffff:") and "." in s:
        s = s[7:]
    return s.strip()

LOGIN_WINDOW_SECS = int(os.environ.get("LOGIN_WINDOW_SECS", "600"))
LOGIN_IP_MAX_FAILS = int(os.environ.get("LOGIN_IP_MAX_FAILS", "15"))
LOGIN_ACCOUNT_MAX_FAILS = int(os.environ.get("LOGIN_ACCOUNT_MAX_FAILS", "5"))

HTTP_SOCKET_TIMEOUT = float(os.environ.get("HTTP_SOCKET_TIMEOUT", "15"))
HTTP_MAX_CONCURRENT = int(os.environ.get("HTTP_MAX_CONCURRENT", "64"))

ALLOW_REGISTRATION = os.environ.get("ALLOW_REGISTRATION", "true").strip().lower() in (
    "1",
    "true",
    "yes",
    "on",
)
ALLOWED_EMAILS = {
    e.strip().lower()
    for e in os.environ.get("ALLOWED_EMAILS", "").split(",")
    if e.strip()
}
ADMIN_TOKEN = os.environ.get("ADMIN_TOKEN", "").strip()
ADMIN_BOOTSTRAP_TOKEN = os.environ.get("ADMIN_BOOTSTRAP_TOKEN", "").strip()
TELEMETRY_TOKEN = os.environ.get("TELEMETRY_TOKEN", "").strip()
TELEMETRY_STALE_MS = 12_000
AIRHAND_SERVER = (os.environ.get("AIRHAND_SERVER") or os.environ.get("RELAY_SERVER") or "").strip()
AIRHAND_SERVER_FP = (os.environ.get("AIRHAND_SERVER_FP") or os.environ.get("RELAY_SERVER_FP") or "").strip()
AIRHAND_SCANDROP_URL = (os.environ.get("AIRHAND_SCANDROP_URL") or os.environ.get("SCANDROP_URL") or "").strip()
CLIENT_AUTH_URLS = [u.strip().rstrip("/") for u in (os.environ.get("CLIENT_AUTH_URLS") or "").split(",") if u.strip()]
CLIENT_SCANDROP_URLS = [u.strip() for u in (os.environ.get("CLIENT_SCANDROP_URLS") or "").split(",") if u.strip()]
D1_GATEWAY_URL = (os.environ.get("D1_GATEWAY_URLS") or os.environ.get("D1_GATEWAY_URL") or "").strip()
D1_GATEWAY_TOKEN = (os.environ.get("D1_GATEWAY_TOKEN") or "").strip()


def _parse_csv_urls(raw: str, fallback: list[str]) -> list[str]:
    vals = [u.strip() for u in (raw or "").split(",") if u.strip()]
    return vals if vals else list(fallback)


def client_server_config(db: Any | None = None) -> dict[str, Any]:
    if db is not None:
        rows = db.execute(
            "SELECT key, value FROM settings WHERE key IN ('client_server_addr','client_server_fp','client_scandrop_url','client_auth_urls','client_scandrop_urls')"
        ).fetchall()
        kv = {r["key"]: str(r["value"] or "").strip() for r in rows}
        srv = kv.get("client_server_addr") or AIRHAND_SERVER
        fp = kv.get("client_server_fp") or AIRHAND_SERVER_FP
        sd = kv.get("client_scandrop_url") or AIRHAND_SCANDROP_URL
        auth_urls = _parse_csv_urls(kv.get("client_auth_urls", ""), CLIENT_AUTH_URLS)
        scandrop_urls = _parse_csv_urls(kv.get("client_scandrop_urls", ""), CLIENT_SCANDROP_URLS)
        if sd and sd not in scandrop_urls:
            scandrop_urls = [sd] + scandrop_urls
        out: dict[str, Any] = {"server": srv, "server_fp": fp, "scandrop_url": sd}
        if auth_urls:
            out["auth_urls"] = auth_urls
        if scandrop_urls:
            out["scandrop_urls"] = scandrop_urls
        return out
    out = {
        "server": AIRHAND_SERVER,
        "server_fp": AIRHAND_SERVER_FP,
        "scandrop_url": AIRHAND_SCANDROP_URL,
    }
    if CLIENT_AUTH_URLS:
        out["auth_urls"] = list(CLIENT_AUTH_URLS)
    if CLIENT_SCANDROP_URLS:
        out["scandrop_urls"] = list(CLIENT_SCANDROP_URLS)
    return out


def get_maintenance_mode(db: sqlite3.Connection) -> bool:
    return get_setting(db, "maintenance_mode", "false").lower() in ("1", "true", "yes", "on")


def is_ip_blocked(db: sqlite3.Connection, ip: str) -> bool:
    if not ip:
        return False
    return db.execute("SELECT 1 FROM ip_blacklist WHERE ip = ?", (ip,)).fetchone() is not None
SERVER_START_MS = int(time.time() * 1000)

# Mail transport: SMTP or Resend API (or console log when unset)
MAIL_FROM = os.environ.get("MAIL_FROM", "AirHand <noreply@localhost>")
RESEND_API_KEY = os.environ.get("RESEND_API_KEY", "").strip()
SMTP_HOST = os.environ.get("SMTP_HOST", "").strip()
SMTP_PORT = int(os.environ.get("SMTP_PORT", "465"))
SMTP_USER = os.environ.get("SMTP_USER", "").strip()
SMTP_PASS = os.environ.get("SMTP_PASS", "").strip()
SMTP_SSL = os.environ.get("SMTP_SSL", "true").strip().lower() in ("1", "true", "yes", "on")

EMAIL_RE = re.compile(r"^[^\s@]+@[^\s@]+\.[^\s@]+$")
SAFE_REPO_FILE_RE = re.compile(r"^[A-Za-z0-9._-]{1,64}$")

_DB_LOCK = threading.RLock()
_IP_SEND_LOG: dict[str, list[float]] = {}
_IP_LOCK = threading.Lock()
_LOGIN_FAIL_LOG: dict[str, list[float]] = {}
_LOGIN_RL_LOCK = threading.Lock()


def _prune_login_bucket(bucket: list[float], now: float) -> list[float]:
    cutoff = now - LOGIN_WINDOW_SECS
    return [t for t in bucket if t > cutoff]


def check_login_rate_limit(scope: str, account: str, ip: str) -> int | None:
    """Return retry_after_sec if either IP or account exceeded failed login quota."""
    now = time.time()
    ip_key = f"ip:{ip}"
    acct_key = f"acct:{scope}:{account}" if account else ""
    with _LOGIN_RL_LOCK:
        if len(_LOGIN_FAIL_LOG) > 4096:
            stale = [k for k, v in _LOGIN_FAIL_LOG.items() if not _prune_login_bucket(v, now)]
            for k in stale:
                _LOGIN_FAIL_LOG.pop(k, None)
        ip_hits = _prune_login_bucket(_LOGIN_FAIL_LOG.get(ip_key, []), now)
        if ip_hits:
            _LOGIN_FAIL_LOG[ip_key] = ip_hits
        else:
            _LOGIN_FAIL_LOG.pop(ip_key, None)
        if len(ip_hits) >= LOGIN_IP_MAX_FAILS:
            return max(1, int(LOGIN_WINDOW_SECS - (now - ip_hits[0])))

        if acct_key:
            acct_hits = _prune_login_bucket(_LOGIN_FAIL_LOG.get(acct_key, []), now)
            if acct_hits:
                _LOGIN_FAIL_LOG[acct_key] = acct_hits
            else:
                _LOGIN_FAIL_LOG.pop(acct_key, None)
            if len(acct_hits) >= LOGIN_ACCOUNT_MAX_FAILS:
                return max(1, int(LOGIN_WINDOW_SECS - (now - acct_hits[0])))
    return None


def record_login_failure(scope: str, account: str, ip: str) -> None:
    now = time.time()
    with _LOGIN_RL_LOCK:
        ip_key = f"ip:{ip}"
        ip_hits = _prune_login_bucket(_LOGIN_FAIL_LOG.get(ip_key, []), now)
        ip_hits.append(now)
        _LOGIN_FAIL_LOG[ip_key] = ip_hits
        if account:
            acct_key = f"acct:{scope}:{account}"
            acct_hits = _prune_login_bucket(_LOGIN_FAIL_LOG.get(acct_key, []), now)
            acct_hits.append(now)
            _LOGIN_FAIL_LOG[acct_key] = acct_hits


def clear_login_failure(scope: str, account: str) -> None:
    if not account:
        return
    with _LOGIN_RL_LOCK:
        _LOGIN_FAIL_LOG.pop(f"acct:{scope}:{account}", None)
_TELEMETRY_STATE: dict = {
    "last_report_ms": 0,
    "snapshot": None,
    "prev_totals": None,
    "prev_report_ms": 0,
    "current_relay_mbps": 0.0,
    "current_direct_mbps": 0.0,
    "prev_sessions": {},
    "session_mbps": {},
    "session_direct_mbps": {},
    "session_sparks": {},
    "active_meta": {},
    "relay_online": False,
}
_TELEMETRY_NODES: dict[int, dict[str, Any]] = {}
_TELEMETRY_EDGE_SESSIONS: dict[int, dict[int, dict[str, Any]]] = {}
_NODE_COMMANDS: list[dict[str, Any]] = []
_NODE_CMD_SEQ = 0
_D1_TELEM_STATE: dict[str, Any] = {
    "last_flush_ms": 0,
    "last_prune_ms": 0,
    "last_meta_ms": 0,
    "pending": [0, 0, 0, 0, 0],
    "peak_bps": 0,
    "max_sessions": 0,
    "nodes_by_id": {},
    "blocked_ips": [],
    "pool": None,
}
AIRHAND_TICKET_PUBKEY_HEX = (os.environ.get("AIRHAND_TICKET_PUBKEY_HEX") or "").strip()


def enqueue_node_command(
    target_relay_id: int,
    target_role: str,
    action: str,
    params: dict[str, Any],
    actor: str,
) -> dict[str, Any]:
    global _NODE_CMD_SEQ
    _NODE_CMD_SEQ += 1
    cmd = {
        "id": _NODE_CMD_SEQ,
        "target_relay_id": int(target_relay_id),
        "target_role": target_role,  # "any" | "coordinator" | "exact"
        "action": action,
        "params": params,
        "actor": actor,
        "created_at": now_ms(),
        "acked_by": {},
        "acked_at": 0,
    }
    _NODE_COMMANDS.append(cmd)
    if len(_NODE_COMMANDS) > 100:
        del _NODE_COMMANDS[:-100]
    return cmd


# ==============================================================================
# Crypto & Validation Helpers
# ==============================================================================
def now_ms() -> int:
    return int(time.time() * 1000)


def normalize_email(raw: str) -> str:
    return raw.strip().lower()


def is_valid_email(email: str) -> bool:
    return 3 <= len(email) <= 254 and bool(EMAIL_RE.match(email))


def mask_email(email: str) -> str:
    s = (email or "").strip()
    if "@" not in s:
        return s
    local, domain = s.split("@", 1)
    if len(local) <= 2:
        return f"{local[:1]}***@{domain}"
    return f"{local[:2]}***{local[-1:]}@{domain}"


def validate_password(pw: str) -> bool:
    if len(pw) < 8 or len(pw) > 64:
        return False
    has_upper = any(c.isupper() for c in pw)
    has_lower = any(c.islower() for c in pw)
    has_digit = any(c.isdigit() for c in pw)
    has_special = any(not c.isalnum() for c in pw)
    return has_upper and has_lower and has_digit and has_special


def hash_password(pw: str) -> str:
    salt = secrets.token_bytes(16)
    dk = hashlib.scrypt(pw.encode("utf-8"), salt=salt, n=16384, r=8, p=1, dklen=32)
    return f"scrypt${base64.b64encode(salt).decode()}${base64.b64encode(dk).decode()}"


def verify_password(pw: str, stored: str) -> bool:
    if not stored or not stored.startswith("scrypt$"):
        return False
    parts = stored.split("$")
    if len(parts) != 3:
        return False
    try:
        salt = base64.b64decode(parts[1])
        expected = base64.b64decode(parts[2])
    except Exception:
        return False
    dk = hashlib.scrypt(pw.encode("utf-8"), salt=salt, n=16384, r=8, p=1, dklen=32)
    return hmac.compare_digest(dk, expected)


def sha256_hex(raw: str) -> str:
    return hashlib.sha256(raw.encode("utf-8")).hexdigest()


def check_ip_rate_limit(ip: str) -> bool:
    now = time.time()
    cutoff = now - 3600.0
    with _IP_LOCK:
        hits = [t for t in _IP_SEND_LOG.get(ip, []) if t >= cutoff]
        if len(hits) >= OTP_IP_HOURLY_LIMIT:
            _IP_SEND_LOG[ip] = hits
            return False
        hits.append(now)
        _IP_SEND_LOG[ip] = hits
        return True


# ==============================================================================
# Mail Delivery (Resend API / SMTP / Console Fallback)
# ==============================================================================
def send_verification_email(to_email: str, code: str, purpose: str) -> None:
    purpose_label = {
        "reset": "重置密码",
        "register": "注册账号",
    }.get(purpose, "登录验证")
    subject = f"[AirHand] {purpose_label}验证码：{code}"
    body = (
        f"你好，\n\n"
        f"你的 AirHand {purpose_label}验证码是：{code}\n"
        f"验证码 {OTP_TTL_SECS // 60} 分钟内有效，请勿泄露给他人。\n\n"
        f"如非本人操作，请忽略本邮件。\n"
    )

    if RESEND_API_KEY:
        payload = json.dumps(
            {
                "from": MAIL_FROM,
                "to": [to_email],
                "subject": subject,
                "text": body,
            }
        ).encode("utf-8")
        req = urllib.request.Request(
            "https://api.resend.com/emails",
            data=payload,
            headers={
                "Authorization": f"Bearer {RESEND_API_KEY}",
                "Content-Type": "application/json",
                "User-Agent": "AirHand-Auth/1.0",
            },
            method="POST",
        )
        with urllib.request.urlopen(req, timeout=10) as resp:
            if resp.status >= 300:
                raise RuntimeError(f"Resend returned HTTP {resp.status}")
        return

    if SMTP_HOST:
        msg = EmailMessage()
        msg["Subject"] = subject
        msg["From"] = MAIL_FROM
        msg["To"] = to_email
        msg.set_content(body)
        ctx = ssl.create_default_context()
        if SMTP_SSL:
            with smtplib.SMTP_SSL(SMTP_HOST, SMTP_PORT, timeout=10, context=ctx) as s:
                if SMTP_USER:
                    s.login(SMTP_USER, SMTP_PASS)
                s.send_message(msg)
        else:
            with smtplib.SMTP(SMTP_HOST, SMTP_PORT, timeout=10) as s:
                s.ehlo()
                s.starttls(context=ctx)
                s.ehlo()
                if SMTP_USER:
                    s.login(SMTP_USER, SMTP_PASS)
                s.send_message(msg)
        return

    # Local dev / test fallback: print OTP to server logs
    log.warning("MAIL NOT CONFIGURED (dev fallback) -> email=%s purpose=%s code=%s", to_email, purpose, code)



# ==============================================================================
# Zero-Dependency Cloudflare D1 HTTP Gateway Adapter (Active-Active Shared DB)
# ==============================================================================
class D1Row:
    """sqlite3.Row-compatible mapping + positional row."""

    __slots__ = ("_cols", "_vals", "_map")

    def __init__(self, row: dict[str, Any]):
        self._cols = list(row.keys())
        self._vals = [_d1_decode_val(row[k]) for k in self._cols]
        self._map = dict(zip(self._cols, self._vals))

    def keys(self) -> list[str]:
        return list(self._cols)

    def __getitem__(self, key: str | int) -> Any:
        if isinstance(key, int):
            return self._vals[key]
        return self._map[key]

    def __iter__(self):
        return iter(self._vals)

    def __len__(self) -> int:
        return len(self._vals)


def _d1_encode_param(v: Any) -> Any:
    if isinstance(v, (bytes, bytearray, memoryview)):
        return {"$blob": base64.b64encode(bytes(v)).decode("ascii")}
    return v


def _d1_decode_val(v: Any) -> Any:
    if isinstance(v, dict) and set(v.keys()) == {"$blob"} and isinstance(v["$blob"], str):
        return base64.b64decode(v["$blob"])
    return v


class D1Cursor:
    def __init__(self, rows: list[D1Row], changes: int = 0, lastrowid: int = 0):
        self._rows = rows
        self._idx = 0
        self.rowcount = changes
        self.lastrowid = lastrowid

    def fetchone(self) -> D1Row | None:
        if self._idx >= len(self._rows):
            return None
        r = self._rows[self._idx]
        self._idx += 1
        return r

    def fetchall(self) -> list[D1Row]:
        rem = self._rows[self._idx :]
        self._idx = len(self._rows)
        return rem


def _split_sql_script(script: str) -> list[str]:
    stmts: list[str] = []
    cur: list[str] = []
    in_sq = False
    for line in script.splitlines():
        s = line.strip()
        if not in_sq and (not s or s.startswith("--")):
            continue
        for ch in line:
            if ch == "'":
                in_sq = not in_sq
            cur.append(ch)
            if ch == ";" and not in_sq:
                stmt = "".join(cur).strip().rstrip(";").strip()
                if stmt:
                    stmts.append(stmt)
                cur = []
        cur.append("\n")
    tail = "".join(cur).strip().rstrip(";").strip()
    if tail:
        stmts.append(tail)
    return stmts


class D1Connection:
    """Keep-alive HTTPS adapter to airhand-d1-gateway with dual-URL failover."""

    def __init__(self, urls: list[str], token: str, timeout: float = 12.0):
        self._urls = [u.strip().rstrip("/") for u in urls if u.strip()]
        if not self._urls:
            raise ValueError("D1Connection requires at least one gateway URL")
        self._token = token
        self._timeout = timeout
        self._active_idx = 0
        self._conns: dict[int, http.client.HTTPConnection] = {}

    def _get_conn(self, idx: int) -> tuple[http.client.HTTPConnection, str]:
        parsed = urllib.parse.urlsplit(self._urls[idx])
        base_path = parsed.path.rstrip("/")
        conn = self._conns.get(idx)
        if conn is None:
            if parsed.scheme == "http":
                conn = http.client.HTTPConnection(parsed.hostname, parsed.port or 80, timeout=self._timeout)
            else:
                conn = http.client.HTTPSConnection(parsed.hostname, parsed.port or 443, timeout=self._timeout)
            self._conns[idx] = conn
        return conn, f"{base_path}/sql"

    def _drop_conn(self, idx: int) -> None:
        c = self._conns.pop(idx, None)
        if c is not None:
            try:
                c.close()
            except Exception:
                pass

    def _post_batch(self, statements: list[dict[str, Any]]) -> list[dict[str, Any]]:
        payload = json.dumps({"statements": statements}, separators=(",", ":")).encode("utf-8")
        headers = {
            "Authorization": f"Bearer {self._token}",
            "Content-Type": "application/json",
            "Connection": "keep-alive",
        }
        n = len(self._urls)
        last_err: Exception | None = None
        for attempt in range(max(2, n * 2)):
            idx = (self._active_idx + attempt) % n if n > 1 else 0
            try:
                conn, path = self._get_conn(idx)
                conn.request("POST", path, body=payload, headers=headers)
                resp = conn.getresponse()
                raw = resp.read()
                if resp.status in (502, 503, 504):
                    self._drop_conn(idx)
                    last_err = sqlite3.OperationalError(f"D1 gateway HTTP {resp.status}")
                    continue
                data = json.loads(raw.decode("utf-8")) if raw else {}
                if resp.status == 200 and data.get("ok"):
                    self._active_idx = idx
                    return data.get("results") or []
                err_msg = str(data.get("error") or f"D1 HTTP {resp.status}")
                upper = err_msg.upper()
                if "UNIQUE" in upper or "PRIMARY KEY" in upper or "FOREIGN KEY" in upper or "CONSTRAINT" in upper:
                    raise sqlite3.IntegrityError(err_msg)
                raise sqlite3.OperationalError(err_msg)
            except (sqlite3.IntegrityError, sqlite3.OperationalError) as exc:
                if "D1 gateway HTTP" not in str(exc):
                    raise
                last_err = exc
            except Exception as exc:
                self._drop_conn(idx)
                last_err = exc
        raise sqlite3.OperationalError(f"D1 gateway unreachable: {last_err}")

    def execute(self, sql: str, params: tuple[Any, ...] | list[Any] = ()) -> D1Cursor:
        clean = sql.strip()
        if clean.upper().startswith("PRAGMA "):
            return D1Cursor([])
        res = self._post_batch([{"sql": clean, "params": [_d1_encode_param(x) for x in params]}])
        first = res[0] if res else {}
        rows = [D1Row(r) for r in (first.get("results") or [])]
        meta = first.get("meta") or {}
        return D1Cursor(rows, int(meta.get("changes") or 0), int(meta.get("last_row_id") or 0))

    def executescript(self, script: str) -> None:
        stmts = [s for s in _split_sql_script(script) if not s.upper().startswith("PRAGMA ")]
        if not stmts:
            return
        for i in range(0, len(stmts), 100):
            chunk = [{"sql": s, "params": []} for s in stmts[i : i + 100]]
            self._post_batch(chunk)

    def batch(self, statements: list[tuple[str, tuple[Any, ...] | list[Any]]]) -> list[D1Cursor]:
        if not statements:
            return []
        payload = [{"sql": s.strip(), "params": [_d1_encode_param(x) for x in p]} for s, p in statements]
        results = self._post_batch(payload)
        out: list[D1Cursor] = []
        for item in results:
            rows = [D1Row(r) for r in (item.get("results") or [])]
            meta = item.get("meta") or {}
            out.append(D1Cursor(rows, int(meta.get("changes") or 0), int(meta.get("last_row_id") or 0)))
        return out

    def commit(self) -> None:
        pass

    def close(self) -> None:
        for idx in list(self._conns.keys()):
            self._drop_conn(idx)


def is_d1_db(db: Any) -> bool:
    return isinstance(db, D1Connection)


def db_batch(db: Any, statements: list[tuple[str, tuple[Any, ...] | list[Any]]]) -> list[Any]:
    if not statements:
        return []
    if isinstance(db, D1Connection):
        return db.batch(statements)
    out = []
    for sql, params in statements:
        out.append(db.execute(sql, params))
    db.commit()
    return out


def repo_get(db: Any, uid: str, filename: str) -> tuple[bytes, int] | None:
    row = db.execute(
        "SELECT content, updated_at FROM repo_files WHERE user_id = ? AND filename = ?",
        (uid, filename),
    ).fetchone()
    if row is not None:
        return str(row["content"]).encode("utf-8"), int(row["updated_at"])
    if not is_d1_db(db):
        fp = REPO_DIR / uid / filename
        if fp.is_file():
            st = fp.stat()
            return fp.read_bytes(), int(st.st_mtime * 1000)
    return None


def repo_list(db: Any, uid: str) -> list[tuple[str, int]]:
    rows = db.execute(
        "SELECT filename, LENGTH(CAST(content AS BLOB)) AS sz FROM repo_files WHERE user_id = ? ORDER BY filename ASC",
        (uid,),
    ).fetchall()
    found = {str(r["filename"]): int(r["sz"] or 0) for r in rows}
    if not is_d1_db(db):
        udir = REPO_DIR / uid
        if udir.is_dir():
            for fp in sorted(udir.iterdir()):
                if fp.is_file() and SAFE_REPO_FILE_RE.match(fp.name) and fp.name not in found:
                    found[fp.name] = fp.stat().st_size
    return sorted(found.items())


def repo_all_sync_sizes(db: Any) -> dict[str, int]:
    rows = db.execute(
        "SELECT user_id, LENGTH(CAST(content AS BLOB)) AS sz FROM repo_files WHERE filename = 'airhand-sync.json'"
    ).fetchall()
    out = {str(r["user_id"]): int(r["sz"] or 0) for r in rows}
    if not is_d1_db(db) and REPO_DIR.is_dir():
        for udir in REPO_DIR.iterdir():
            if udir.is_dir() and udir.name not in out:
                sf = udir / "airhand-sync.json"
                if sf.is_file():
                    out[udir.name] = sf.stat().st_size
    return out


def repo_put(db: Any, uid: str, filename: str, data: bytes) -> tuple[bool, str]:
    existing = repo_list(db, uid)
    exists = any(name == filename for name, _ in existing)
    if not exists and len(existing) >= MAX_REPO_FILES:
        return False, "repo_file_limit_exceeded"
    other_total = sum(sz for name, sz in existing if name != filename)
    if other_total + len(data) > MAX_REPO_TOTAL_BYTES:
        return False, "repo_quota_exceeded"
    content = data.decode("utf-8", errors="replace")
    db.execute(
        "INSERT INTO repo_files (user_id, filename, content, updated_at) VALUES (?, ?, ?, ?) "
        "ON CONFLICT(user_id, filename) DO UPDATE SET content = excluded.content, updated_at = excluded.updated_at",
        (uid, filename, content, now_ms()),
    )
    db.commit()
    return True, ""


def repo_delete(db: Any, uid: str, filename: str | None = None) -> None:
    if filename is None:
        db.execute("DELETE FROM repo_files WHERE user_id = ?", (uid,))
    else:
        db.execute("DELETE FROM repo_files WHERE user_id = ? AND filename = ?", (uid, filename))
    db.commit()
    if not is_d1_db(db):
        if filename is None:
            udir = REPO_DIR / uid
            if udir.is_dir():
                for fp in udir.iterdir():
                    try:
                        fp.unlink()
                    except OSError:
                        pass
                try:
                    udir.rmdir()
                except OSError:
                    pass
        else:
            fp = REPO_DIR / uid / filename
            if fp.is_file():
                fp.unlink(missing_ok=True)


# ==============================================================================
# SQLite / D1 Storage
# ==============================================================================
def get_db() -> Any:
    d1_urls = [u.strip() for u in (os.environ.get("D1_GATEWAY_URLS") or os.environ.get("D1_GATEWAY_URL") or D1_GATEWAY_URL).split(",") if u.strip()]
    d1_tok = (os.environ.get("D1_GATEWAY_TOKEN") or D1_GATEWAY_TOKEN).strip()
    if d1_urls and d1_tok:
        log.info("Using Cloudflare D1 gateway (%d endpoint(s)): %s", len(d1_urls), d1_urls[0])
        return D1Connection(d1_urls, d1_tok)
    DATA_DIR.mkdir(parents=True, exist_ok=True)
    REPO_DIR.mkdir(parents=True, exist_ok=True)
    conn = sqlite3.connect(DB_PATH, check_same_thread=False)
    conn.row_factory = sqlite3.Row
    conn.execute("PRAGMA journal_mode=WAL;")
    conn.execute("PRAGMA foreign_keys=ON;")
    return conn


_DB: sqlite3.Connection | None = None


def init_db() -> sqlite3.Connection:
    global _DB
    with _DB_LOCK:
        if _DB is None:
            _DB = get_db()
            _DB.executescript(
                """
                CREATE TABLE IF NOT EXISTS users (
                    id TEXT PRIMARY KEY,
                    email TEXT UNIQUE NOT NULL,
                    password_hash TEXT NOT NULL DEFAULT '',
                    disabled INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS sessions (
                    id TEXT PRIMARY KEY,
                    user_id TEXT NOT NULL,
                    token_hash TEXT UNIQUE NOT NULL,
                    device_name TEXT NOT NULL DEFAULT '',
                    platform TEXT NOT NULL DEFAULT '',
                    ip TEXT NOT NULL DEFAULT '',
                    created_at INTEGER NOT NULL,
                    last_seen_at INTEGER NOT NULL,
                    expires_at INTEGER NOT NULL,
                    revoked INTEGER NOT NULL DEFAULT 0,
                    FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE CASCADE
                );
                CREATE TABLE IF NOT EXISTS email_otps (
                    email TEXT PRIMARY KEY,
                    code_hash TEXT NOT NULL,
                    purpose TEXT NOT NULL,
                    attempts INTEGER NOT NULL DEFAULT 0,
                    sent_at INTEGER NOT NULL,
                    expires_at INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS qr_logins (
                    id TEXT PRIMARY KEY,
                    poll_secret_hash TEXT NOT NULL,
                    device_name TEXT NOT NULL DEFAULT '',
                    platform TEXT NOT NULL DEFAULT '',
                    ip TEXT NOT NULL DEFAULT '',
                    status TEXT NOT NULL DEFAULT 'pending',
                    scanned_by_email TEXT NOT NULL DEFAULT '',
                    user_id TEXT,
                    issued_token TEXT,
                    created_at INTEGER NOT NULL,
                    expires_at INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS allowlist (
                    email TEXT PRIMARY KEY,
                    note TEXT NOT NULL DEFAULT '',
                    created_at INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS ip_blacklist (
                    ip TEXT PRIMARY KEY,
                    reason TEXT NOT NULL DEFAULT '',
                    created_at INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS settings (
                    key TEXT PRIMARY KEY,
                    value TEXT NOT NULL
                );
                CREATE TABLE IF NOT EXISTS admins (
                    id TEXT PRIMARY KEY,
                    email TEXT UNIQUE NOT NULL,
                    name TEXT NOT NULL DEFAULT 'Admin',
                    password_hash TEXT NOT NULL,
                    role TEXT NOT NULL DEFAULT 'super_admin',
                    created_at INTEGER NOT NULL,
                    last_login_at INTEGER NOT NULL DEFAULT 0
                );
                CREATE TABLE IF NOT EXISTS admin_sessions (
                    id TEXT PRIMARY KEY,
                    admin_id TEXT NOT NULL,
                    token_hash TEXT UNIQUE NOT NULL,
                    ip TEXT NOT NULL DEFAULT '',
                    user_agent TEXT NOT NULL DEFAULT '',
                    created_at INTEGER NOT NULL,
                    expires_at INTEGER NOT NULL,
                    revoked INTEGER NOT NULL DEFAULT 0,
                    FOREIGN KEY (admin_id) REFERENCES admins(id) ON DELETE CASCADE
                );
                CREATE TABLE IF NOT EXISTS audit_logs (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    ts INTEGER NOT NULL,
                    actor TEXT NOT NULL,
                    action TEXT NOT NULL,
                    target TEXT NOT NULL DEFAULT '',
                    ip TEXT NOT NULL DEFAULT '',
                    detail TEXT NOT NULL DEFAULT '',
                    level TEXT NOT NULL DEFAULT 'info'
                );
                CREATE INDEX IF NOT EXISTS idx_audit_ts ON audit_logs(ts DESC);
                CREATE TABLE IF NOT EXISTS telemetry_hourly (
                    hour_bucket INTEGER PRIMARY KEY,
                    video_bytes INTEGER NOT NULL DEFAULT 0,
                    file_bytes INTEGER NOT NULL DEFAULT 0,
                    audio_bytes INTEGER NOT NULL DEFAULT 0,
                    ctrl_bytes INTEGER NOT NULL DEFAULT 0,
                    direct_bytes INTEGER NOT NULL DEFAULT 0,
                    peak_relay_bps INTEGER NOT NULL DEFAULT 0,
                    max_sessions INTEGER NOT NULL DEFAULT 0,
                    samples INTEGER NOT NULL DEFAULT 0
                );
                CREATE TABLE IF NOT EXISTS telemetry_events (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    ts INTEGER NOT NULL,
                    level TEXT NOT NULL DEFAULT 'info',
                    event_type TEXT NOT NULL,
                    title TEXT NOT NULL,
                    detail TEXT NOT NULL DEFAULT ''
                );
                CREATE INDEX IF NOT EXISTS idx_telemetry_events_ts ON telemetry_events(ts DESC);
                CREATE TABLE IF NOT EXISTS relay_nodes (
                    id INTEGER PRIMARY KEY,
                    name TEXT NOT NULL DEFAULT '',
                    region TEXT NOT NULL DEFAULT '',
                    addrs_json TEXT NOT NULL DEFAULT '[]',
                    cert_fp TEXT NOT NULL DEFAULT '',
                    bandwidth_cap_mbps INTEGER NOT NULL DEFAULT 1000,
                    mode TEXT NOT NULL DEFAULT 'hybrid',
                    supports_tcp443 INTEGER NOT NULL DEFAULT 1,
                    supports_backbone INTEGER NOT NULL DEFAULT 0,
                    draining INTEGER NOT NULL DEFAULT 0,
                    updated_at INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS repo_files (
                    user_id TEXT NOT NULL,
                    filename TEXT NOT NULL,
                    content TEXT NOT NULL,
                    updated_at INTEGER NOT NULL,
                    PRIMARY KEY (user_id, filename)
                );
                CREATE TABLE IF NOT EXISTS fixed_codes (
                    code INTEGER PRIMARY KEY,
                    secret_hash TEXT NOT NULL,
                    prev_hash TEXT,
                    last_seen INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS retired_codes (
                    code INTEGER PRIMARY KEY,
                    retired_at INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS code_meta (
                    key TEXT PRIMARY KEY,
                    value TEXT NOT NULL
                );
                """
            )
            try:
                _DB.execute(
                    "ALTER TABLE telemetry_hourly ADD COLUMN direct_bytes INTEGER NOT NULL DEFAULT 0"
                )
            except sqlite3.OperationalError:
                pass
            t_now = now_ms()
            for em in ALLOWED_EMAILS:
                _DB.execute(
                    "INSERT OR IGNORE INTO allowlist (email, note, created_at) VALUES (?, 'env', ?)",
                    (em, t_now),
                )
            _DB.commit()
        return _DB


def normalize_relay_addrs(raw: Any) -> list[str]:
    if isinstance(raw, list):
        items = [str(x).strip() for x in raw]
    elif isinstance(raw, str):
        items = [x.strip() for x in raw.replace("\n", ",").split(",")]
    else:
        items = []
    out: list[str] = []
    for item in items:
        if item and item not in out:
            out.append(item[:160])
    return out


def list_relay_pool(
    db: sqlite3.Connection,
    preloaded_rows: list[Any] | None = None,
    preloaded_ticket_pubkey: str | None = None,
) -> dict[str, Any]:
    """Return merged static + live telemetry directory for all Relay Fabric nodes."""
    t_now = now_ms()
    rows = (
        preloaded_rows
        if preloaded_rows is not None
        else db.execute(
            "SELECT id, name, region, addrs_json, cert_fp, bandwidth_cap_mbps, mode, "
            "supports_tcp443, supports_backbone, draining, updated_at "
            "FROM relay_nodes ORDER BY id ASC"
        ).fetchall()
    )

    relays_out: list[dict[str, Any]] = []
    backbone_map: dict[tuple[int, int], dict[str, Any]] = {}
    coordinators: list[dict[str, Any]] = []

    for r in rows:
        rid = int(r["id"])
        try:
            addrs = json.loads(r["addrs_json"]) if r["addrs_json"] else []
            if not isinstance(addrs, list):
                addrs = []
        except Exception:
            addrs = []
        live = _TELEMETRY_NODES.get(rid) or {}
        last_ms = int(live.get("last_report_ms", 0) or 0)
        online = last_ms > 0 and (t_now - last_ms) <= TELEMETRY_STALE_MS
        cap_mbps = max(1, int(r["bandwidth_cap_mbps"] or 1000))
        cur_mbps = float(live.get("relay_mbps", 0.0) or 0.0) if online else 0.0
        reported_load = int(live.get("load_pct_x100", 0) or 0) if online else 0
        computed_load = min(10_000, int(round((cur_mbps / cap_mbps) * 10_000))) if online else 0
        load_pct_x100 = max(reported_load, computed_load)
        mode = str(r["mode"] or "hybrid").strip().lower()
        draining = bool(r["draining"]) or (bool(live.get("draining")) if online else False)

        node_obj = {
            "id": rid,
            "name": str(r["name"] or f"Relay-{rid}"),
            "region": str(r["region"] or "default"),
            "addrs": addrs,
            "cert_fp": str(r["cert_fp"] or "").strip().lower(),
            "bandwidth_cap_mbps": cap_mbps,
            "mode": mode,
            "supports_tcp443": bool(r["supports_tcp443"]),
            "supports_backbone": bool(r["supports_backbone"]),
            "draining": draining,
            "online": online,
            "current_mbps": round(cur_mbps, 2),
            "load_pct_x100": load_pct_x100,
            "cpu_pct_x100": int(live.get("cpu_pct_x100", 0) or 0) if online else 0,
            "active_sessions": int(live.get("active_sessions", 0) or 0) if online else 0,
            "hosts_online": int(live.get("hosts_online", 0) or 0) if online else 0,
            "uptime_sec": int(live.get("uptime_sec", 0) or 0) if online else 0,
            "total_video_bytes": int(live.get("total_video_bytes", 0) or 0) if online else 0,
            "total_file_bytes": int(live.get("total_file_bytes", 0) or 0) if online else 0,
            "total_audio_bytes": int(live.get("total_audio_bytes", 0) or 0) if online else 0,
            "total_ctrl_bytes": int(live.get("total_ctrl_bytes", 0) or 0) if online else 0,
            "file_limit_bytes": live.get("file_limit_bytes") if online else None,
            "blocked_ips_count": int(live.get("blocked_ips_count", 0) or 0) if online else 0,
            "edge_sessions_count": len(live.get("edge_sessions") or []) if online else 0,
            "last_report_ms": last_ms,
            "updated_at": int(r["updated_at"] or 0),
        }
        relays_out.append(node_obj)
        if mode in ("hybrid", "signal") and addrs:
            coordinators.append({
                "id": rid,
                "name": node_obj["name"],
                "region": node_obj["region"],
                "addrs": addrs,
                "cert_fp": node_obj["cert_fp"],
                "online": online,
            })
        if online:
            for edge in live.get("backbone_edges") or []:
                if not isinstance(edge, dict):
                    continue
                fr = int(edge.get("from_relay", rid) or rid)
                to = int(edge.get("to_relay", 0) or 0)
                if fr > 0 and to > 0 and fr != to:
                    backbone_map[(fr, to)] = {
                        "from_relay": fr,
                        "to_relay": to,
                        "rtt_ms_x10": int(edge.get("rtt_ms_x10", 0) or 0),
                        "jitter_ms_x10": int(edge.get("jitter_ms_x10", 0) or 0),
                        "loss_pct_x100": int(edge.get("loss_pct_x100", 0) or 0),
                        "load_pct_x100": int(edge.get("load_pct_x100", 0) or 0),
                    }

    # Backward compatibility: when relay_nodes is empty, synthesize default server from client_server_config
    if not relays_out:
        cfg = client_server_config(db)
        if cfg["server"]:
            relays_out.append({
                "id": 1,
                "name": "Default Relay",
                "region": "default",
                "addrs": [cfg["server"]],
                "cert_fp": cfg["server_fp"].lower(),
                "bandwidth_cap_mbps": 1000,
                "mode": "hybrid",
                "supports_tcp443": True,
                "supports_backbone": False,
                "draining": False,
                "online": bool(_TELEMETRY_STATE.get("relay_online")),
                "current_mbps": float(_TELEMETRY_STATE.get("current_relay_mbps", 0.0) or 0.0),
                "load_pct_x100": 0,
                "cpu_pct_x100": 0,
                "active_sessions": 0,
                "hosts_online": 0,
                "uptime_sec": 0,
                "last_report_ms": int(_TELEMETRY_STATE.get("last_report_ms", 0) or 0),
                "updated_at": 0,
            })
            coordinators.append({
                "id": 1,
                "name": "Default Relay",
                "region": "default",
                "addrs": [cfg["server"]],
                "cert_fp": cfg["server_fp"].lower(),
                "online": bool(_TELEMETRY_STATE.get("relay_online")),
            })

    ticket_pubkey = (
        preloaded_ticket_pubkey.strip()
        if preloaded_ticket_pubkey is not None
        else get_setting(db, "ticket_pubkey_hex", AIRHAND_TICKET_PUBKEY_HEX).strip()
    )
    return {
        "relays": relays_out,
        "backbone": list(backbone_map.values()),
        "coordinators": coordinators,
        "ticket_pubkey_hex": ticket_pubkey,
    }


def get_allow_registration(db: sqlite3.Connection) -> bool:
    row = db.execute("SELECT value FROM settings WHERE key = 'allow_registration'").fetchone()
    if row is not None:
        return row["value"].strip().lower() in ("1", "true", "yes", "on")
    return ALLOW_REGISTRATION


def is_email_in_allowlist(db: sqlite3.Connection, email: str) -> bool:
    row = db.execute("SELECT 1 FROM allowlist WHERE email = ?", (email,)).fetchone()
    return row is not None


def can_register_email(db: sqlite3.Connection, email: str) -> bool:
    if get_allow_registration(db):
        return True
    return is_email_in_allowlist(db, email)


PAIRING_LEASE_SLOT_MS = 120_000


def get_pairing_lease_secret(db: sqlite3.Connection) -> bytes:
    env_secret = os.environ.get("PAIRING_LEASE_SECRET", "").strip()
    if env_secret:
        return hashlib.sha256(env_secret.encode("utf-8")).digest()
    raw = get_setting(db, "pairing_lease_secret", "").strip()
    if len(raw) == 64:
        try:
            return bytes.fromhex(raw)
        except ValueError:
            pass
    raw = secrets.token_hex(32)
    set_setting(db, "pairing_lease_secret", raw)
    return bytes.fromhex(raw)


def build_account_pairing_lease(
    db: sqlite3.Connection, user_id: str, now_ms: int | None = None
) -> dict[str, Any]:
    uid = str(user_id).strip()
    if not uid:
        raise ValueError("missing account identity")
    now = int(time.time() * 1000) if now_ms is None else int(now_ms)
    slot = now // PAIRING_LEASE_SLOT_MS
    root = get_pairing_lease_secret(db)

    def _derive(index: int) -> str:
        payload = json.dumps(["yunshu-pairing-v1", uid, index], separators=(",", ":")).encode("utf-8")
        return hmac.new(root, payload, hashlib.sha256).hexdigest()

    return {
        "account_id": uid,
        "current": _derive(slot),
        "previous": _derive(slot - 1),
        "expires_at": now + PAIRING_LEASE_SLOT_MS,
    }


def get_setting(db: sqlite3.Connection, key: str, default: str = "") -> str:
    row = db.execute("SELECT value FROM settings WHERE key = ?", (key,)).fetchone()
    return row["value"] if row is not None else default


def set_setting(db: sqlite3.Connection, key: str, value: str) -> None:
    db.execute(
        "INSERT INTO settings (key, value) VALUES (?, ?) "
        "ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        (key, value),
    )


def get_mail_config(db: sqlite3.Connection) -> dict[str, Any]:
    return {
        "mail_from": get_setting(db, "mail_from", MAIL_FROM),
        "resend_api_key": get_setting(db, "resend_api_key", RESEND_API_KEY),
        "smtp_host": get_setting(db, "smtp_host", SMTP_HOST),
        "smtp_port": int(get_setting(db, "smtp_port", str(SMTP_PORT)) or SMTP_PORT),
        "smtp_user": get_setting(db, "smtp_user", SMTP_USER),
        "smtp_pass": get_setting(db, "smtp_pass", SMTP_PASS),
        "smtp_ssl": get_setting(db, "smtp_ssl", "true" if SMTP_SSL else "false").lower() in ("1", "true", "yes", "on"),
    }


def mail_provider_name(db: sqlite3.Connection | None = None) -> str:
    cfg = get_mail_config(db) if db is not None else {
        "resend_api_key": RESEND_API_KEY, "smtp_host": SMTP_HOST, "smtp_user": SMTP_USER, "smtp_pass": SMTP_PASS
    }
    if cfg["resend_api_key"]:
        return "resend"
    if cfg["smtp_host"] and cfg["smtp_user"] and cfg["smtp_pass"]:
        return "smtp"
    return "console"


def record_audit(
    db: sqlite3.Connection,
    actor: str,
    action: str,
    target: str = "",
    ip: str = "",
    detail: str = "",
    level: str = "info",
) -> None:
    try:
        db.execute(
            "INSERT INTO audit_logs (ts, actor, action, target, ip, detail, level) VALUES (?, ?, ?, ?, ?, ?, ?)",
            (now_ms(), actor[:120], action[:64], target[:160], ip[:64], detail[:300], level[:16]),
        )
        db.commit()
    except Exception:
        pass


def send_custom_email(db: sqlite3.Connection, to_email: str, subject: str, text_body: str) -> tuple[bool, str]:
    cfg = get_mail_config(db)
    if cfg["resend_api_key"]:
        payload = json.dumps(
            {"from": cfg["mail_from"], "to": [to_email], "subject": subject, "text": text_body}
        ).encode("utf-8")
        req = urllib.request.Request(
            "https://api.resend.com/emails",
            data=payload,
            headers={
                "Authorization": f"Bearer {cfg['resend_api_key']}",
                "Content-Type": "application/json",
                "User-Agent": "AirHand-Auth-Server/1.0",
            },
            method="POST",
        )
        try:
            with urllib.request.urlopen(req, timeout=15) as resp:
                if 200 <= resp.status < 300:
                    return True, "Sent via Resend API"
                return False, f"Resend HTTP {resp.status}"
        except Exception as exc:
            return False, f"Resend error: {exc}"
    if cfg["smtp_host"] and cfg["smtp_user"] and cfg["smtp_pass"]:
        msg = EmailMessage()
        msg["Subject"] = subject
        msg["From"] = cfg["mail_from"]
        msg["To"] = to_email
        msg.set_content(text_body)
        try:
            if cfg["smtp_ssl"]:
                ctx = ssl.create_default_context()
                with smtplib.SMTP_SSL(cfg["smtp_host"], cfg["smtp_port"], timeout=15, context=ctx) as s:
                    s.login(cfg["smtp_user"], cfg["smtp_pass"])
                    s.send_message(msg)
            else:
                with smtplib.SMTP(cfg["smtp_host"], cfg["smtp_port"], timeout=15) as s:
                    s.ehlo()
                    s.starttls(context=ssl.create_default_context())
                    s.login(cfg["smtp_user"], cfg["smtp_pass"])
                    s.send_message(msg)
            return True, "Sent via SMTP"
        except Exception as exc:
            return False, f"SMTP error: {exc}"
    log.warning("[DEV EMAIL] to=%s subject=%s body=%s", to_email, subject, text_body.replace("\n", " "))
    return True, "Logged to server console (no SMTP/Resend configured)"


def create_session(
    db: sqlite3.Connection,
    user_row: sqlite3.Row,
    device_name: str,
    platform: str,
    ip: str,
) -> dict[str, Any]:
    raw_token = "ah_" + secrets.token_urlsafe(36)
    sess_id = "s_" + secrets.token_hex(12)
    t = now_ms()
    exp = t + SESSION_TTL_DAYS * 86_400 * 1000
    db.execute(
        """
        INSERT INTO sessions (id, user_id, token_hash, device_name, platform, ip, created_at, last_seen_at, expires_at, revoked)
        VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, 0)
        """,
        (sess_id, user_row["id"], sha256_hex(raw_token), device_name[:64], platform[:32], ip[:64], t, t, exp),
    )
    db.commit()
    return {
        "ok": True,
        "access_token": raw_token,
        "user_id": user_row["id"],
        "email": user_row["email"],
        "phone": user_row["email"],
        "password_set": bool(user_row["password_hash"]),
        "expires_at": exp,
        "session_id": sess_id,
        "server_config": client_server_config(db),
    }


def authenticate_bearer(
    db: sqlite3.Connection,
    auth_header: str | None,
    client_ip: str | None = None,
) -> tuple[sqlite3.Row | None, sqlite3.Row | None, tuple[int, str] | None]:
    if not auth_header or not auth_header.startswith("Bearer "):
        return None, None, (401, "unauthorized")
    raw = auth_header[7:].strip()
    if not raw:
        return None, None, (401, "unauthorized")
    row = db.execute("SELECT * FROM sessions WHERE token_hash = ?", (sha256_hex(raw),)).fetchone()
    if row is None:
        return None, None, (401, "unauthorized")
    if row["revoked"]:
        return None, None, (401, "session_revoked")
    if row["expires_at"] < now_ms():
        return None, None, (401, "unauthorized")
    user = db.execute("SELECT * FROM users WHERE id = ?", (row["user_id"],)).fetchone()
    if user is None:
        return None, None, (401, "unauthorized")
    if user["disabled"]:
        return None, None, (403, "user_disabled")
    norm_ip = _normalize_ip(client_ip or "")
    if norm_ip and norm_ip not in _LOOPBACK_IPS:
        db.execute("UPDATE sessions SET last_seen_at = ?, ip = ? WHERE id = ?", (now_ms(), norm_ip[:64], row["id"]))
    elif norm_ip and not (row["ip"] or "").strip():
        db.execute("UPDATE sessions SET last_seen_at = ?, ip = ? WHERE id = ?", (now_ms(), norm_ip[:64], row["id"]))
    else:
        db.execute("UPDATE sessions SET last_seen_at = ? WHERE id = ?", (now_ms(), row["id"]))
    db.commit()
    return user, row, None


def format_session_list(db: sqlite3.Connection, user_id: str, current_sess_id: str) -> list[dict[str, Any]]:
    t = now_ms()
    rows = db.execute(
        """
        SELECT id, device_name, platform, ip, created_at, last_seen_at, expires_at
        FROM sessions
        WHERE user_id = ? AND revoked = 0 AND expires_at > ?
        ORDER BY last_seen_at DESC
        """,
        (user_id, t),
    ).fetchall()
    return [
        {
            "id": r["id"],
            "device_name": r["device_name"] or r["platform"] or "Device",
            "platform": r["platform"] or "unknown",
            "ip": r["ip"] or "",
            "created_at": r["created_at"],
            "last_seen_at": r["last_seen_at"],
            "expires_at": r["expires_at"],
            "is_current": r["id"] == current_sess_id,
            "current": r["id"] == current_sess_id,
        }
        for r in rows
    ]


# ==============================================================================
# HTTP Handler
# ==============================================================================
class AuthHandler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def setup(self) -> None:
        super().setup()
        if self.connection is not None and HTTP_SOCKET_TIMEOUT > 0:
            self.connection.settimeout(HTTP_SOCKET_TIMEOUT)

    def log_message(self, fmt: str, *args: Any) -> None:
        log.info("%s - %s", self.client_ip(), fmt % args)

    def peer_ip(self) -> str:
        return self.client_address[0] if self.client_address else ""

    def client_ip(self) -> str:
        raw_peer = self.peer_ip()
        peer = _normalize_ip(raw_peer)
        if raw_peer in TRUSTED_PROXIES or peer in TRUSTED_PROXIES:
            # 1) CDN / Edge direct client IP headers
            for hdr in ("CF-Connecting-IP", "True-Client-IP"):
                cand = _normalize_ip(self.headers.get(hdr, ""))
                if cand and cand not in TRUSTED_PROXIES and cand not in _LOOPBACK_IPS:
                    return cand
            # 2) Standard X-Forwarded-For (right-to-left first untrusted non-loopback hop)
            raw_xff = self.headers.get("X-Forwarded-For", "")
            hops = [_normalize_ip(h) for h in raw_xff.split(",") if _normalize_ip(h)]
            for hop in reversed(hops):
                if hop not in TRUSTED_PROXIES and hop not in _LOOPBACK_IPS:
                    return hop
            # 3) Nginx / Caddy / 1Panel X-Real-IP
            real_ip = _normalize_ip(self.headers.get("X-Real-IP", ""))
            if real_ip and real_ip not in TRUSTED_PROXIES and real_ip not in _LOOPBACK_IPS:
                return real_ip
            if hops:
                return hops[0]
            if real_ip:
                return real_ip
        return peer or raw_peer

    def _send_security_headers(self, is_html: bool = False) -> None:
        self.send_header("X-Content-Type-Options", "nosniff")
        self.send_header("X-Frame-Options", "DENY")
        self.send_header("Referrer-Policy", "no-referrer")
        self.send_header("Permissions-Policy", "camera=(), microphone=(), geolocation=()")
        if is_html:
            self.send_header(
                "Content-Security-Policy",
                "default-src 'self'; script-src 'self' 'unsafe-inline'; "
                "style-src 'self' 'unsafe-inline'; img-src 'self' data:; "
                "connect-src 'self'; frame-ancestors 'none'; base-uri 'self'; form-action 'self'",
            )

    def send_json(self, status: int, obj: dict[str, Any]) -> None:
        raw = json.dumps(obj, ensure_ascii=False).encode("utf-8")
        self.send_response(status)
        self.send_header("Content-Type", "application/json; charset=utf-8")
        self.send_header("Content-Length", str(len(raw)))
        self.send_header("Cache-Control", "no-store")
        self._send_security_headers(is_html=False)
        self.end_headers()
        self.wfile.write(raw)

    def send_bytes(self, status: int, data: bytes, content_type: str = "application/octet-stream") -> None:
        self.send_response(status)
        self.send_header("Content-Type", content_type)
        self.send_header("Content-Length", str(len(data)))
        self._send_security_headers(is_html=content_type.lower().startswith("text/html"))
        self.end_headers()
        if data:
            self.wfile.write(data)

    def read_json_body(self) -> dict[str, Any]:
        length = int(self.headers.get("Content-Length", "0") or "0")
        if length <= 0:
            return {}
        if length > 256 * 1024:
            raise ValueError("body too large")
        raw = self.rfile.read(length)
        return json.loads(raw.decode("utf-8"))

    # --- Routing ---
    def do_GET(self) -> None:
        parsed = urllib.parse.urlsplit(self.path)
        path = parsed.path
        qs = urllib.parse.parse_qs(parsed.query)
        if path == "/healthz":
            self.send_json(200, {"ok": True})
            return
        if path == "/":
            self.send_response(302)
            self.send_header("Location", "/admin")
            self.send_header("Content-Length", "0")
            self.end_headers()
            return
        if path in ("/admin", "/admin/"):
            html_path = Path(__file__).with_name("admin.html")
            if html_path.is_file():
                self.send_bytes(200, html_path.read_bytes(), "text/html; charset=utf-8")
            else:
                self.send_bytes(404, b"admin.html not found", "text/plain; charset=utf-8")
            return
        if path.startswith("/v1/repo/"):
            self.handle_repo_get(path)
            return
        with _DB_LOCK:
            db = init_db()
            if path == "/v1/me":
                user, sess, err = authenticate_bearer(db, self.headers.get("Authorization"), self.client_ip())
                if err:
                    self.send_json(err[0], {"ok": False, "error": err[1]})
                    return
                assert user is not None and sess is not None
                pool = list_relay_pool(db)
                self.send_json(
                    200,
                    {
                        "ok": True,
                        "id": user["id"],
                        "user_id": user["id"],
                        "disabled": bool(user["disabled"]),
                        "relay_allowed": True,
                        "email": user["email"],
                        "phone": user["email"],
                        "password_set": bool(user["password_hash"]),
                        "expires_at": sess["expires_at"],
                        "server_config": client_server_config(db),
                        "relay_pool": pool["relays"],
                        "coordinators": pool["coordinators"],
                        "pairing_lease": build_account_pairing_lease(db, user["id"]),
                    },
                )
                return
            if path == "/v1/relays":
                self.handle_relays_directory(db)
                return
            if path == "/v1/internal/codes/snapshot":
                self.handle_internal_codes_snapshot(db)
                return
            if path == "/v1/admin/bootstrap":
                self.handle_admin_bootstrap(db)
                return
            if path == "/v1/admin/overview":
                self.handle_admin_overview(db)
                return
            if path == "/v1/admin/user":
                self.handle_admin_user_detail(db, qs)
                return
            if path == "/v1/admin/sessions":
                self.handle_admin_sessions_list(db)
                return
            if path == "/v1/admin/audit":
                self.handle_admin_audit_list(db, qs)
                return
            if path == "/v1/admin/telemetry":
                self.handle_admin_telemetry(db)
                return
            if path == "/v1/admin/relays":
                self.handle_admin_relays_list(db)
                return
            if path == "/v1/admin/backup":
                self.handle_admin_backup(db)
                return
            if path == "/v1/auth/sessions":
                user, sess, err = authenticate_bearer(db, self.headers.get("Authorization"), self.client_ip())
                if err:
                    self.send_json(err[0], {"ok": False, "error": err[1]})
                    return
                assert user is not None and sess is not None
                self.send_json(
                    200,
                    {
                        "ok": True,
                        "current_session_id": sess["id"],
                        "sessions": format_session_list(db, user["id"], sess["id"]),
                    },
                )
                return
            if path == "/v1/auth/qr/poll":
                self.handle_qr_poll(db, qs)
                return
            if path == "/v1/auth/qr/info":
                self.handle_qr_info(db, qs)
                return
        self.send_json(404, {"ok": False, "error": "not_found"})

    def do_POST(self) -> None:
        parsed = urllib.parse.urlsplit(self.path)
        path = parsed.path
        try:
            body = self.read_json_body()
        except Exception:
            self.send_json(400, {"ok": False, "error": "invalid_json"})
            return

        if path.startswith("/v1/auth/"):
            with _DB_LOCK:
                db = init_db()
                if is_ip_blocked(db, self.client_ip()):
                    self.send_json(403, {"ok": False, "error": "ip_blocked"})
                    return
                if path in (
                    "/v1/auth/password/login",
                    "/v1/auth/email/send",
                    "/v1/auth/sms/send",
                    "/v1/auth/email/verify",
                    "/v1/auth/sms/verify",
                    "/v1/auth/password/reset",
                    "/v1/auth/qr/create",
                ) and get_maintenance_mode(db):
                    self.send_json(503, {"ok": False, "error": "maintenance_mode", "message": "系统正在维护中，暂不接受新登录"})
                    return

        # Handle CPU-heavy scrypt endpoints outside global _DB_LOCK to prevent lock starvation DoS
        if path == "/v1/auth/password/login":
            self.handle_password_login_unlocked(body)
            return
        if path == "/v1/admin/login":
            self.handle_admin_login_unlocked(body)
            return
        if path == "/v1/admin/setup":
            self.handle_admin_setup_unlocked(body)
            return

        with _DB_LOCK:
            db = init_db()
            if path in ("/v1/auth/email/send", "/v1/auth/sms/send"):
                self.handle_email_send(db, body)
                return
            if path in ("/v1/auth/email/verify", "/v1/auth/sms/verify"):
                self.handle_email_verify(db, body)
                return
            if path == "/v1/auth/password/reset":
                self.handle_password_reset(db, body)
                return
            if path == "/v1/auth/password/set":
                self.handle_password_set(db, body)
                return
            if path == "/v1/auth/qr/create":
                self.handle_qr_create(db, body)
                return
            if path == "/v1/auth/qr/scan":
                self.handle_qr_scan(db, body)
                return
            if path == "/v1/auth/qr/confirm":
                self.handle_qr_confirm(db, body)
                return
            if path == "/v1/auth/sessions/revoke":
                self.handle_sessions_revoke(db, body)
                return
            if path == "/v1/auth/logout":
                self.handle_logout(db)
                return
            if path == "/v1/admin/settings":
                self.handle_admin_settings(db, body)
                return
            if path == "/v1/admin/users/toggle":
                self.handle_admin_user_toggle(db, body)
                return
            if path == "/v1/admin/users/kick":
                self.handle_admin_user_kick(db, body)
                return
            if path == "/v1/admin/users/delete":
                self.handle_admin_user_delete(db, body)
                return
            if path == "/v1/admin/allowlist/add":
                self.handle_admin_allowlist_add(db, body)
                return
            if path == "/v1/admin/allowlist/remove":
                self.handle_admin_allowlist_remove(db, body)
                return

            if path == "/v1/admin/logout":
                self.handle_admin_logout(db)
                return
            if path == "/v1/admin/users/create":
                self.handle_admin_user_create(db, body)
                return
            if path == "/v1/admin/users/reset_password":
                self.handle_admin_user_reset_pw(db, body)
                return
            if path == "/v1/admin/users/clear_sync":
                self.handle_admin_user_clear_sync(db, body)
                return
            if path == "/v1/admin/sessions/revoke":
                self.handle_admin_sessions_revoke(db, body)
                return
            if path == "/v1/admin/mail/test":
                self.handle_admin_mail_test(db, body)
                return
            if path == "/v1/admin/account/update":
                self.handle_admin_account_update(db, body)
                return
            if path == "/v1/admin/admins/create":
                self.handle_admin_admins_create(db, body)
                return
            if path == "/v1/admin/admins/delete":
                self.handle_admin_admins_delete(db, body)
                return
            if path == "/v1/admin/ip_blacklist/add":
                self.handle_admin_ip_blacklist_add(db, body)
                return
            if path == "/v1/admin/ip_blacklist/remove":
                self.handle_admin_ip_blacklist_remove(db, body)
                return
            if path == "/v1/admin/users/sync/remove_device":
                self.handle_admin_user_sync_remove_device(db, body)
                return
            if path == "/v1/admin/maintenance/prune":
                self.handle_admin_maintenance_prune(db, body)
                return
            if path == "/v1/admin/relays/upsert":
                self.handle_admin_relays_upsert(db, body)
                return
            if path == "/v1/admin/relays/drain":
                self.handle_admin_relays_drain(db, body)
                return
            if path == "/v1/admin/relays/drain_all":
                self.handle_admin_relays_drain_all(db, body)
                return
            if path == "/v1/admin/relays/delete":
                self.handle_admin_relays_delete(db, body)
                return
            if path == "/v1/admin/noc/session/migrate":
                self.handle_admin_noc_session_migrate(db, body)
                return
            if path == "/v1/admin/noc/session/kill":
                self.handle_admin_noc_session_kill(db, body)
                return
            if path == "/v1/admin/noc/host/kick":
                self.handle_admin_noc_host_kick(db, body)
                return
            if path == "/v1/admin/noc/broadcast_dir":
                self.handle_admin_noc_broadcast_dir(db)
                return
            if path == "/v1/admin/noc/file_limit":
                self.handle_admin_noc_file_limit(db, body)
                return
            if path == "/v1/telemetry/report":
                self.handle_telemetry_report(db, body)
                return
            if path == "/v1/internal/codes/batch":
                self.handle_internal_codes_batch(db, body)
                return
        self.send_json(404, {"ok": False, "error": "not_found"})

    def do_PUT(self) -> None:
        path = urllib.parse.urlsplit(self.path).path
        if path.startswith("/v1/repo/"):
            self.handle_repo_put(path)
            return
        self.send_json(404, {"ok": False, "error": "not_found"})

    def do_DELETE(self) -> None:
        path = urllib.parse.urlsplit(self.path).path
        if path.startswith("/v1/repo/"):
            self.handle_repo_delete(path)
            return
        self.send_json(404, {"ok": False, "error": "not_found"})

    def do_MKCOL(self) -> None:
        path = urllib.parse.urlsplit(self.path).path
        if path.startswith("/v1/repo"):
            with _DB_LOCK:
                db = init_db()
                _, _, err = authenticate_bearer(db, self.headers.get("Authorization"), self.client_ip())
            if err:
                self.send_json(err[0], {"ok": False, "error": err[1]})
                return
            self.send_bytes(201, b"")
            return
        self.send_json(404, {"ok": False, "error": "not_found"})

    def do_PROPFIND(self) -> None:
        path = urllib.parse.urlsplit(self.path).path
        if path.startswith("/v1/repo"):
            with _DB_LOCK:
                db = init_db()
                user, _, err = authenticate_bearer(db, self.headers.get("Authorization"), self.client_ip())
            if err:
                self.send_json(err[0], {"ok": False, "error": err[1]})
                return
            assert user is not None
            items = [
                f"<d:response><d:href>{path}</d:href>"
                "<d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop>"
                "<d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>"
            ]
            with _DB_LOCK:
                entries = repo_list(init_db(), user["id"])
            for fname, fsize in entries:
                if SAFE_REPO_FILE_RE.match(fname):
                    items.append(
                        f"<d:response><d:href>/v1/repo/{fname}</d:href>"
                        f"<d:propstat><d:prop><d:getcontentlength>{fsize}</d:getcontentlength></d:prop>"
                        "<d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>"
                    )
            xml = (
                '<?xml version="1.0" encoding="utf-8"?>'
                '<d:multistatus xmlns:d="DAV:">'
                + "".join(items)
                + "</d:multistatus>"
            ).encode("utf-8")
            self.send_bytes(207, xml, "application/xml; charset=utf-8")
            return
        self.send_json(404, {"ok": False, "error": "not_found"})

    # --- Auth Endpoints ---
    def handle_email_send(self, db: sqlite3.Connection, body: dict[str, Any]) -> None:
        email = normalize_email(str(body.get("email") or body.get("phone") or ""))
        purpose = str(body.get("purpose") or "login").strip().lower()
        if not is_valid_email(email):
            self.send_json(400, {"ok": False, "error": "invalid_email"})
            return
        existing = db.execute("SELECT * FROM users WHERE email = ?", (email,)).fetchone()
        if existing is not None and existing["disabled"]:
            self.send_json(403, {"ok": False, "error": "user_disabled"})
            return
        if existing is None and not can_register_email(db, email):
            self.send_json(403, {"ok": False, "error": "not_allowed"})
            return

        t = now_ms()
        prev = db.execute("SELECT sent_at FROM email_otps WHERE email = ?", (email,)).fetchone()
        if prev is not None:
            elapsed_s = (t - prev["sent_at"]) / 1000.0
            if elapsed_s < OTP_COOLDOWN_SECS:
                retry_after = max(1, int(OTP_COOLDOWN_SECS - elapsed_s + 0.99))
                self.send_json(429, {"ok": False, "error": "cooldown", "retry_after": retry_after})
                return

        if not check_ip_rate_limit(self.client_ip()):
            self.send_json(429, {"ok": False, "error": "rate_limited"})
            return

        code = f"{secrets.randbelow(1_000_000):06d}"
        try:
            send_verification_email(email, code, purpose)
        except Exception as e:
            log.error("failed to send email to %s: %s", email, e)
            self.send_json(503, {"ok": False, "error": "email_unavailable"})
            return

        db.execute(
            """
            INSERT INTO email_otps (email, code_hash, purpose, attempts, sent_at, expires_at)
            VALUES (?, ?, ?, 0, ?, ?)
            ON CONFLICT(email) DO UPDATE SET
                code_hash = excluded.code_hash,
                purpose = excluded.purpose,
                attempts = 0,
                sent_at = excluded.sent_at,
                expires_at = excluded.expires_at
            """,
            (email, sha256_hex(f"{email}:{code}"), purpose, t, t + OTP_TTL_SECS * 1000),
        )
        db.commit()
        self.send_json(
            200,
            {
                "ok": True,
                "email": email,
                "phone": email,
                "expires_in": OTP_TTL_SECS,
                "retry_after": OTP_COOLDOWN_SECS,
            },
        )

    def _consume_otp(self, db: sqlite3.Connection, email: str, code: str) -> tuple[int, str] | None:
        row = db.execute("SELECT * FROM email_otps WHERE email = ?", (email,)).fetchone()
        if row is None or row["expires_at"] < now_ms():
            return (400, "otp_expired")
        if row["attempts"] >= OTP_MAX_ATTEMPTS:
            return (429, "too_many_attempts")
        expected = row["code_hash"]
        got = sha256_hex(f"{email}:{code}")
        if not hmac.compare_digest(expected, got):
            db.execute("UPDATE email_otps SET attempts = attempts + 1 WHERE email = ?", (email,))
            db.commit()
            return (400, "otp_invalid")
        db.execute("DELETE FROM email_otps WHERE email = ?", (email,))
        db.commit()
        return None

    def handle_email_verify(self, db: sqlite3.Connection, body: dict[str, Any]) -> None:
        email = normalize_email(str(body.get("email") or body.get("phone") or ""))
        code = str(body.get("code") or "").strip()
        password = str(body.get("password") or "")
        device_name = str(body.get("device_name") or "Device").strip()
        platform = str(body.get("platform") or "unknown").strip()

        if not is_valid_email(email):
            self.send_json(400, {"ok": False, "error": "invalid_email"})
            return

        if password and not validate_password(password):
            self.send_json(400, {"ok": False, "error": "password_complexity"})
            return

        otp_err = self._consume_otp(db, email, code)
        if otp_err:
            self.send_json(otp_err[0], {"ok": False, "error": otp_err[1]})
            return

        user = db.execute("SELECT * FROM users WHERE email = ?", (email,)).fetchone()
        if user is None:
            if not can_register_email(db, email):
                self.send_json(403, {"ok": False, "error": "not_allowed"})
                return
            uid = "u_" + secrets.token_hex(10)
            pw_hash = hash_password(password) if password else ""
            db.execute(
                "INSERT INTO users (id, email, password_hash, disabled, created_at) VALUES (?, ?, ?, 0, ?)",
                (uid, email, pw_hash, now_ms()),
            )
            db.commit()
            user = db.execute("SELECT * FROM users WHERE id = ?", (uid,)).fetchone()
        else:
            if user["disabled"]:
                self.send_json(403, {"ok": False, "error": "user_disabled"})
                return
            if password:
                db.execute("UPDATE users SET password_hash = ? WHERE id = ?", (hash_password(password), user["id"]))
                db.commit()
                user = db.execute("SELECT * FROM users WHERE id = ?", (user["id"],)).fetchone()

        assert user is not None
        self.send_json(200, create_session(db, user, device_name, platform, self.client_ip()))

    def handle_password_login_unlocked(self, body: dict[str, Any]) -> None:
        email = normalize_email(str(body.get("email") or body.get("phone") or ""))
        password = str(body.get("password") or "")
        device_name = str(body.get("device_name") or "Device").strip()
        platform = str(body.get("platform") or "unknown").strip()
        ip = self.client_ip()

        if not is_valid_email(email):
            self.send_json(400, {"ok": False, "error": "invalid_email"})
            return
        retry_after = check_login_rate_limit("user", email, ip)
        if retry_after is not None:
            self.send_json(429, {"ok": False, "error": "rate_limited", "retry_after_sec": retry_after})
            return

        with _DB_LOCK:
            db = init_db()
            row = db.execute("SELECT * FROM users WHERE email = ?", (email,)).fetchone()
            user_data = dict(row) if row is not None else None

        # Verify scrypt password hash outside _DB_LOCK
        pw_ok = user_data is not None and verify_password(password, user_data["password_hash"])
        if not pw_ok:
            record_login_failure("user", email, ip)
            self.send_json(401, {"ok": False, "error": "invalid_credentials"})
            return
        if user_data["disabled"]:
            self.send_json(403, {"ok": False, "error": "user_disabled"})
            return

        clear_login_failure("user", email)
        with _DB_LOCK:
            db = init_db()
            fresh = db.execute("SELECT * FROM users WHERE id = ?", (user_data["id"],)).fetchone()
            if fresh is None or fresh["disabled"]:
                self.send_json(403, {"ok": False, "error": "user_disabled"})
                return
            self.send_json(200, create_session(db, fresh, device_name, platform, ip))

    def handle_password_reset(self, db: sqlite3.Connection, body: dict[str, Any]) -> None:
        email = normalize_email(str(body.get("email") or body.get("phone") or ""))
        code = str(body.get("code") or "").strip()
        password = str(body.get("password") or "")
        device_name = str(body.get("device_name") or "Device").strip()
        platform = str(body.get("platform") or "unknown").strip()

        if not is_valid_email(email):
            self.send_json(400, {"ok": False, "error": "invalid_email"})
            return
        if not validate_password(password):
            self.send_json(400, {"ok": False, "error": "password_complexity"})
            return

        otp_err = self._consume_otp(db, email, code)
        if otp_err:
            self.send_json(otp_err[0], {"ok": False, "error": otp_err[1]})
            return

        user = db.execute("SELECT * FROM users WHERE email = ?", (email,)).fetchone()
        if user is None:
            if not can_register_email(db, email):
                self.send_json(403, {"ok": False, "error": "not_allowed"})
                return
            uid = "u_" + secrets.token_hex(10)
            db.execute(
                "INSERT INTO users (id, email, password_hash, disabled, created_at) VALUES (?, ?, ?, 0, ?)",
                (uid, email, hash_password(password), now_ms()),
            )
            db.commit()
            user = db.execute("SELECT * FROM users WHERE id = ?", (uid,)).fetchone()
        else:
            if user["disabled"]:
                self.send_json(403, {"ok": False, "error": "user_disabled"})
                return
            db.execute("UPDATE users SET password_hash = ? WHERE id = ?", (hash_password(password), user["id"]))
            # Revoke previous sessions on password reset for safety
            db.execute("UPDATE sessions SET revoked = 1 WHERE user_id = ?", (user["id"],))
            db.commit()
            user = db.execute("SELECT * FROM users WHERE id = ?", (user["id"],)).fetchone()

        assert user is not None
        self.send_json(200, create_session(db, user, device_name, platform, self.client_ip()))

    def handle_password_set(self, db: sqlite3.Connection, body: dict[str, Any]) -> None:
        user, _, err = authenticate_bearer(db, self.headers.get("Authorization"), self.client_ip())
        if err:
            self.send_json(err[0], {"ok": False, "error": err[1]})
            return
        assert user is not None
        new_pw = str(body.get("password") or "")
        cur_pw = str(body.get("current_password") or "")
        if not validate_password(new_pw):
            self.send_json(400, {"ok": False, "error": "password_complexity"})
            return
        if user["password_hash"] and not verify_password(cur_pw, user["password_hash"]):
            self.send_json(401, {"ok": False, "error": "invalid_current_password"})
            return
        db.execute("UPDATE users SET password_hash = ? WHERE id = ?", (hash_password(new_pw), user["id"]))
        db.commit()
        self.send_json(200, {"ok": True, "password_set": True})

    # --- QR Sign-In ---
    def handle_qr_create(self, db: sqlite3.Connection, body: dict[str, Any]) -> None:
        qr_id = "qr_" + secrets.token_hex(12)
        poll_secret = secrets.token_urlsafe(24)
        device_name = str(body.get("device_name") or "Desktop").strip()[:64]
        platform = str(body.get("platform") or "windows").strip()[:32]
        t = now_ms()
        exp = t + QR_TTL_SECS * 1000
        db.execute(
            """
            INSERT INTO qr_logins (id, poll_secret_hash, device_name, platform, ip, status, created_at, expires_at)
            VALUES (?, ?, ?, ?, ?, 'pending', ?, ?)
            """,
            (qr_id, sha256_hex(poll_secret), device_name, platform, self.client_ip(), t, exp),
        )
        db.commit()
        self.send_json(
            200,
            {
                "ok": True,
                "qr_id": qr_id,
                "poll_secret": poll_secret,
                "qr_payload": f"airhand://auth?id={qr_id}",
                "qr_uri": f"airhand://auth?id={qr_id}",
                "expires_in": QR_TTL_SECS,
            },
        )

    def handle_qr_info(self, db: sqlite3.Connection, qs: dict[str, list[str]]) -> None:
        qr_id = (qs.get("id") or [""])[0].strip()
        row = db.execute("SELECT * FROM qr_logins WHERE id = ?", (qr_id,)).fetchone()
        if row is None or row["expires_at"] < now_ms():
            self.send_json(404, {"ok": False, "error": "qr_not_found"})
            return
        self.send_json(
            200,
            {
                "ok": True,
                "device_name": row["device_name"],
                "platform": row["platform"],
                "status": row["status"],
            },
        )

    def handle_qr_scan(self, db: sqlite3.Connection, body: dict[str, Any]) -> None:
        user, _, err = authenticate_bearer(db, self.headers.get("Authorization"), self.client_ip())
        if err:
            self.send_json(err[0], {"ok": False, "error": err[1]})
            return
        assert user is not None
        qr_id = str(body.get("qr_id") or "").strip()
        row = db.execute("SELECT * FROM qr_logins WHERE id = ?", (qr_id,)).fetchone()
        if row is None or row["expires_at"] < now_ms():
            self.send_json(404, {"ok": False, "error": "qr_not_found"})
            return
        if row["status"] == "pending":
            db.execute(
                "UPDATE qr_logins SET status = 'scanned', scanned_by_email = ? WHERE id = ?",
                (user["email"], qr_id),
            )
            db.commit()
        self.send_json(
            200,
            {
                "ok": True,
                "qr_id": qr_id,
                "device_name": row["device_name"],
                "platform": row["platform"],
                "ip": row["ip"],
                "email": user["email"],
                "phone": user["email"],
                "expires_in": max(0, (row["expires_at"] - now_ms()) // 1000),
                "status": "scanned",
            },
        )

    def handle_qr_confirm(self, db: sqlite3.Connection, body: dict[str, Any]) -> None:
        user, _, err = authenticate_bearer(db, self.headers.get("Authorization"), self.client_ip())
        if err:
            self.send_json(err[0], {"ok": False, "error": err[1]})
            return
        assert user is not None
        qr_id = str(body.get("qr_id") or "").strip()
        action = str(body.get("action") or "").strip().lower()
        if action in ("reject", "cancel", "deny"):
            approve = False
        elif action in ("approve", "confirm"):
            approve = True
        else:
            approve = bool(body.get("approve", True))
        row = db.execute("SELECT * FROM qr_logins WHERE id = ?", (qr_id,)).fetchone()
        if row is None or row["expires_at"] < now_ms():
            self.send_json(404, {"ok": False, "error": "qr_not_found"})
            return
        if row["status"] in ("approved", "confirmed", "rejected"):
            self.send_json(409, {"ok": False, "error": "qr_already_used"})
            return
        if not approve:
            db.execute("UPDATE qr_logins SET status = 'rejected' WHERE id = ?", (qr_id,))
            db.commit()
            self.send_json(200, {"ok": True, "status": "rejected"})
            return
        sess = create_session(db, user, row["device_name"] or "Desktop", row["platform"] or "windows", row["ip"])
        db.execute(
            "UPDATE qr_logins SET status = 'approved', user_id = ?, issued_token = ? WHERE id = ?",
            (user["id"], json.dumps(sess), qr_id),
        )
        db.commit()
        self.send_json(200, {"ok": True, "status": "approved"})

    def handle_qr_poll(self, db: sqlite3.Connection, qs: dict[str, list[str]]) -> None:
        qr_id = (qs.get("id") or [""])[0].strip()
        secret = (qs.get("secret") or [""])[0].strip()
        row = db.execute("SELECT * FROM qr_logins WHERE id = ?", (qr_id,)).fetchone()
        if row is None or not hmac.compare_digest(row["poll_secret_hash"], sha256_hex(secret)):
            self.send_json(404, {"ok": False, "error": "qr_not_found"})
            return
        if row["expires_at"] < now_ms():
            self.send_json(200, {"ok": True, "status": "expired"})
            return
        status = row["status"]
        remaining = max(0, (row["expires_at"] - now_ms()) // 1000)
        if status in ("approved", "confirmed") and row["issued_token"]:
            sess = json.loads(row["issued_token"])
            # One-time pickup: clear stored token after delivery
            db.execute("UPDATE qr_logins SET issued_token = NULL WHERE id = ?", (qr_id,))
            db.commit()
            sess["status"] = "approved"
            sess["expires_in"] = remaining
            sess["server_config"] = client_server_config(db)
            self.send_json(200, sess)
            return
        resp: dict[str, Any] = {"ok": True, "status": status, "expires_in": remaining}
        if row["scanned_by_email"]:
            resp["phone_masked"] = mask_email(row["scanned_by_email"])
            resp["email_masked"] = resp["phone_masked"]
        self.send_json(200, resp)

    # --- Sessions & Logout ---
    def handle_sessions_revoke(self, db: sqlite3.Connection, body: dict[str, Any]) -> None:
        user, sess, err = authenticate_bearer(db, self.headers.get("Authorization"), self.client_ip())
        if err:
            self.send_json(err[0], {"ok": False, "error": err[1]})
            return
        assert user is not None and sess is not None
        if body.get("all_others") or body.get("others"):
            db.execute(
                "UPDATE sessions SET revoked = 1 WHERE user_id = ? AND id != ?",
                (user["id"], sess["id"]),
            )
        else:
            target = str(body.get("session_id") or "").strip()
            if target:
                db.execute(
                    "UPDATE sessions SET revoked = 1 WHERE user_id = ? AND id = ?",
                    (user["id"], target),
                )
        db.commit()
        self.send_json(
            200,
            {
                "ok": True,
                "current_session_id": sess["id"],
                "sessions": format_session_list(db, user["id"], sess["id"]),
            },
        )

    def handle_logout(self, db: sqlite3.Connection) -> None:
        _, sess, err = authenticate_bearer(db, self.headers.get("Authorization"), self.client_ip())
        if not err and sess is not None:
            db.execute("UPDATE sessions SET revoked = 1 WHERE id = ?", (sess["id"],))
            db.commit()
        self.send_json(200, {"ok": True})

    # --- Admin Console API ---
    def _auth_admin(self, db: sqlite3.Connection) -> dict[str, Any] | None:
        token = (self.headers.get("X-Admin-Token") or "").strip()
        if not token:
            auth = self.headers.get("Authorization") or ""
            if auth.startswith("Bearer "):
                token = auth[7:].strip()
        if not token:
            self.send_json(401, {"ok": False, "error": "unauthorized"})
            return None
        if ADMIN_TOKEN and hmac.compare_digest(token, ADMIN_TOKEN):
            return {"id": "env_token", "email": "root@env", "name": "System Token", "role": "super_admin", "via_token": True}
        row = db.execute(
            """
            SELECT a.id, a.email, a.name, a.role, s.id AS sess_id, s.expires_at, s.revoked
            FROM admin_sessions s
            JOIN admins a ON a.id = s.admin_id
            WHERE s.token_hash = ?
            """,
            (sha256_hex(token),),
        ).fetchone()
        if row is None or row["revoked"] or row["expires_at"] < now_ms():
            self.send_json(401, {"ok": False, "error": "unauthorized"})
            return None
        return {
            "id": row["id"],
            "email": row["email"],
            "name": row["name"],
            "role": row["role"],
            "sess_id": row["sess_id"],
            "via_token": False,
        }

    def _create_admin_session(self, db: sqlite3.Connection, admin_id: str) -> str:
        raw = "adm_" + secrets.token_urlsafe(36)
        sid = "as_" + secrets.token_hex(12)
        t = now_ms()
        exp = t + 7 * 86_400 * 1000
        ua = (self.headers.get("User-Agent") or "")[:160]
        db.execute(
            "INSERT INTO admin_sessions (id, admin_id, token_hash, ip, user_agent, created_at, expires_at, revoked) "
            "VALUES (?, ?, ?, ?, ?, ?, ?, 0)",
            (sid, admin_id, sha256_hex(raw), self.client_ip()[:64], ua, t, exp),
        )
        db.execute("UPDATE admins SET last_login_at = ? WHERE id = ?", (t, admin_id))
        db.commit()
        return raw

    def handle_admin_bootstrap(self, db: sqlite3.Connection) -> None:
        cnt = db.execute("SELECT COUNT(*) AS c FROM admins").fetchone()["c"]
        self.send_json(
            200,
            {
                "ok": True,
                "initialized": cnt > 0,
                "token_enabled": bool(ADMIN_TOKEN),
                "version": "v0.8.10",
            },
        )

    def _is_bootstrap_authorized(self, body: dict[str, Any]) -> bool:
        if ADMIN_BOOTSTRAP_TOKEN:
            tok = (
                self.headers.get("X-Bootstrap-Token")
                or str(body.get("bootstrap_token") or "")
            ).strip()
            return bool(tok) and hmac.compare_digest(tok, ADMIN_BOOTSTRAP_TOKEN)
        return self.peer_ip() in _LOOPBACK_IPS

    def handle_admin_setup_unlocked(self, body: dict[str, Any]) -> None:
        if not self._is_bootstrap_authorized(body):
            self.send_json(
                403,
                {
                    "ok": False,
                    "error": "setup_forbidden",
                    "message": "Admin setup requires loopback access or valid ADMIN_BOOTSTRAP_TOKEN",
                },
            )
            return
        email = normalize_email(str(body.get("email") or ""))
        name = str(body.get("name") or "管理员").strip()[:48] or "管理员"
        pw = str(body.get("password") or "")
        if not is_valid_email(email):
            self.send_json(400, {"ok": False, "error": "invalid_email"})
            return
        if not validate_password(pw):
            self.send_json(400, {"ok": False, "error": "password_complexity"})
            return

        # Hash password outside _DB_LOCK
        pw_hash = hash_password(pw)
        ip = self.client_ip()
        with _DB_LOCK:
            db = init_db()
            cnt = db.execute("SELECT COUNT(*) AS c FROM admins").fetchone()["c"]
            if cnt > 0:
                self.send_json(409, {"ok": False, "error": "already_initialized"})
                return
            aid = "adm_" + secrets.token_hex(8)
            t = now_ms()
            db.execute(
                "INSERT INTO admins (id, email, name, password_hash, role, created_at, last_login_at) VALUES (?, ?, ?, ?, 'super_admin', ?, ?)",
                (aid, email, name, pw_hash, t, t),
            )
            db.commit()
            tok = self._create_admin_session(db, aid)
            record_audit(db, email, "admin.setup", email, ip, f"初始化超级管理员 {name}", "info")
            self.send_json(200, {"ok": True, "admin_token": tok, "admin": {"id": aid, "email": email, "name": name, "role": "super_admin"}})

    def handle_admin_login_unlocked(self, body: dict[str, Any]) -> None:
        email = normalize_email(str(body.get("email") or ""))
        pw = str(body.get("password") or "")
        ip = self.client_ip()

        retry_after = check_login_rate_limit("admin", email, ip)
        if retry_after is not None:
            self.send_json(429, {"ok": False, "error": "rate_limited", "retry_after_sec": retry_after})
            return

        with _DB_LOCK:
            db = init_db()
            row = db.execute("SELECT * FROM admins WHERE email = ?", (email,)).fetchone()
            admin_data = dict(row) if row is not None else None

        # Verify scrypt password hash outside _DB_LOCK
        pw_ok = admin_data is not None and verify_password(pw, admin_data["password_hash"])
        if not pw_ok:
            record_login_failure("admin", email, ip)
            with _DB_LOCK:
                db = init_db()
                record_audit(db, email or "unknown", "admin.login_failed", email, ip, "管理员密码错误", "warn")
            self.send_json(401, {"ok": False, "error": "invalid_credentials"})
            return

        clear_login_failure("admin", email)
        with _DB_LOCK:
            db = init_db()
            tok = self._create_admin_session(db, admin_data["id"])
            record_audit(db, admin_data["email"], "admin.login", admin_data["email"], ip, "登录管理后台", "info")
            self.send_json(
                200,
                {
                    "ok": True,
                    "admin_token": tok,
                    "admin": {
                        "id": admin_data["id"],
                        "email": admin_data["email"],
                        "name": admin_data["name"],
                        "role": admin_data["role"],
                    },
                },
            )

    def handle_admin_logout(self, db: sqlite3.Connection) -> None:
        adm = self._auth_admin(db)
        if adm is None:
            return
        if adm.get("sess_id"):
            db.execute("UPDATE admin_sessions SET revoked = 1 WHERE id = ?", (adm["sess_id"],))
            db.commit()
        self.send_json(200, {"ok": True})

    def handle_admin_overview(self, db: sqlite3.Connection) -> None:
        adm = self._auth_admin(db)
        if adm is None:
            return
        t = now_ms()
        user_rows = db.execute(
            """
            SELECT u.id, u.email, u.password_hash, u.disabled, u.created_at,
                   COUNT(CASE WHEN s.revoked = 0 AND s.expires_at > ? THEN 1 END) AS active_sessions,
                   MAX(CASE WHEN s.revoked = 0 THEN s.last_seen_at ELSE 0 END) AS last_seen_at
            FROM users u
            LEFT JOIN sessions s ON s.user_id = u.id
            GROUP BY u.id
            ORDER BY u.created_at DESC
            """,
            (t,),
        ).fetchall()
        users = []
        total_active_sessions = 0
        total_sync_bytes = 0
        synced_users = 0
        new_users_7d = 0
        cutoff_7d = t - 7 * 86_400 * 1000
        sync_sizes = repo_all_sync_sizes(db)
        for r in user_rows:
            active_cnt = int(r["active_sessions"] or 0)
            total_active_sessions += active_cnt
            if r["created_at"] >= cutoff_7d:
                new_users_7d += 1
            sync_bytes = sync_sizes.get(r["id"], 0)
            if sync_bytes > 0:
                synced_users += 1
                total_sync_bytes += sync_bytes
            users.append(
                {
                    "id": r["id"],
                    "email": r["email"],
                    "password_set": bool(r["password_hash"]),
                    "disabled": bool(r["disabled"]),
                    "active_sessions": active_cnt,
                    "created_at": r["created_at"],
                    "last_seen_at": r["last_seen_at"] or 0,
                    "sync_bytes": sync_bytes,
                }
            )
        # Platform breakdown across active sessions
        plat_rows = db.execute(
            "SELECT LOWER(platform) AS p, COUNT(*) AS c FROM sessions WHERE revoked = 0 AND expires_at > ? GROUP BY LOWER(platform)",
            (t,),
        ).fetchall()
        platforms = {r["p"] or "other": int(r["c"]) for r in plat_rows}

        # 7-day trend (registrations & sessions created per day)
        day_ms = 86_400 * 1000
        trend = []
        for offset in range(6, -1, -1):
            day_end = t - offset * day_ms
            day_start = day_end - day_ms
            reg_c = db.execute("SELECT COUNT(*) AS c FROM users WHERE created_at >= ? AND created_at < ?", (day_start, day_end)).fetchone()["c"]
            log_c = db.execute("SELECT COUNT(*) AS c FROM sessions WHERE created_at >= ? AND created_at < ?", (day_start, day_end)).fetchone()["c"]
            label = time.strftime("%m-%d", time.localtime(day_end / 1000))
            trend.append({"day": label, "registrations": int(reg_c), "logins": int(log_c)})

        allow_rows = db.execute("SELECT email, note, created_at FROM allowlist ORDER BY created_at DESC").fetchall()
        allowlist = [{"email": r["email"], "note": r["note"], "created_at": r["created_at"]} for r in allow_rows]

        audit_rows = db.execute("SELECT id, ts, actor, action, target, ip, detail, level FROM audit_logs ORDER BY ts DESC LIMIT 30").fetchall()
        recent_audit = [dict(r) for r in audit_rows]

        admin_rows = db.execute("SELECT id, email, name, role, created_at, last_login_at FROM admins ORDER BY created_at ASC").fetchall()
        admins_list = [dict(r) for r in admin_rows]

        mail_cfg = get_mail_config(db)
        db_bytes = DB_PATH.stat().st_size if DB_PATH.is_file() else 0
        events_24h = db.execute("SELECT COUNT(*) AS c FROM audit_logs WHERE ts >= ?", (t - day_ms,)).fetchone()["c"]
        warns_24h = db.execute("SELECT COUNT(*) AS c FROM audit_logs WHERE ts >= ? AND level IN ('warn', 'danger')", (t - day_ms,)).fetchone()["c"]

        self.send_json(
            200,
            {
                "ok": True,
                "admin": adm,
                "stats": {
                    "total_users": len(users),
                    "new_users_7d": new_users_7d,
                    "active_sessions": total_active_sessions,
                    "allowlist_count": len(allowlist),
                    "synced_users": synced_users,
                    "total_sync_bytes": total_sync_bytes,
                    "events_24h": int(events_24h),
                    "warns_24h": int(warns_24h),
                    "allow_registration": get_allow_registration(db),
                    "mail_provider": mail_provider_name(db),
                    "uptime_sec": max(0, (t - SERVER_START_MS) // 1000),
                    "db_bytes": db_bytes,
                },
                "platforms": platforms,
                "trend": trend,
                "users": users,
                "allowlist": allowlist,
                "ip_blacklist": [
                    dict(r)
                    for r in db.execute(
                        "SELECT ip, reason, created_at FROM ip_blacklist ORDER BY created_at DESC LIMIT 500"
                    ).fetchall()
                ],
                "recent_audit": recent_audit,
                "admins": admins_list,
                "settings": {
                    "allow_registration": get_allow_registration(db),
                    "maintenance_mode": get_maintenance_mode(db),
                    "client_server_addr": client_server_config(db)["server"],
                    "client_server_fp": client_server_config(db)["server_fp"],
                    "client_scandrop_url": client_server_config(db)["scandrop_url"],
                    "session_ttl_days": int(get_setting(db, "session_ttl_days", str(SESSION_TTL_DAYS)) or SESSION_TTL_DAYS),
                    "otp_ttl_secs": int(get_setting(db, "otp_ttl_secs", str(OTP_TTL_SECS)) or OTP_TTL_SECS),
                    "otp_cooldown_secs": int(get_setting(db, "otp_cooldown_secs", str(OTP_COOLDOWN_SECS)) or OTP_COOLDOWN_SECS),
                    "mail_from": mail_cfg["mail_from"],
                    "resend_configured": bool(mail_cfg["resend_api_key"]),
                    "smtp_host": mail_cfg["smtp_host"],
                    "smtp_port": mail_cfg["smtp_port"],
                    "smtp_user": mail_cfg["smtp_user"],
                    "smtp_pass_set": bool(mail_cfg["smtp_pass"]),
                    "smtp_ssl": mail_cfg["smtp_ssl"],
                },
            },
        )

    def handle_admin_user_detail(self, db: sqlite3.Connection, qs: dict[str, list[str]]) -> None:
        adm = self._auth_admin(db)
        if adm is None:
            return
        uid = (qs.get("id") or [""])[0].strip()
        u = db.execute("SELECT id, email, password_hash, disabled, created_at FROM users WHERE id = ?", (uid,)).fetchone()
        if u is None:
            self.send_json(404, {"ok": False, "error": "not_found"})
            return
        t = now_ms()
        sess_rows = db.execute(
            "SELECT id, device_name, platform, ip, created_at, last_seen_at, expires_at, revoked FROM sessions WHERE user_id = ? ORDER BY last_seen_at DESC LIMIT 30",
            (uid,),
        ).fetchall()
        sessions = [
            {
                "id": r["id"],
                "device_name": r["device_name"] or r["platform"] or "Device",
                "platform": r["platform"] or "unknown",
                "ip": r["ip"] or "",
                "created_at": r["created_at"],
                "last_seen_at": r["last_seen_at"],
                "expires_at": r["expires_at"],
                "active": (not r["revoked"]) and r["expires_at"] > t,
            }
            for r in sess_rows
        ]
        sync_row = repo_get(db, uid, "airhand-sync.json")
        sync_info: dict[str, Any] = {"exists": False, "bytes": 0, "updated_at": 0, "device_count": 0}
        if sync_row is not None:
            raw_bytes, upd_at = sync_row
            sync_info["exists"] = True
            sync_info["bytes"] = len(raw_bytes)
            sync_info["updated_at"] = upd_at
            try:
                parsed = json.loads(raw_bytes.decode("utf-8"))
                devs = parsed.get("devices") if isinstance(parsed, dict) else None
                if isinstance(devs, list):
                    sync_info["device_count"] = len(devs)
                    sync_info["devices"] = [
                        {
                            "code": str(d.get("code") or ""),
                            "name": str(d.get("name") or d.get("hostname") or d.get("alias") or ""),
                            "os": str(d.get("host_os") or d.get("hostOs") or d.get("os") or ""),
                            "direct_addr": str(d.get("direct_addr") or d.get("directAddr") or ""),
                        }
                        for d in devs
                        if isinstance(d, dict)
                    ]
            except Exception:
                pass
        logs = [
            dict(r)
            for r in db.execute(
                "SELECT id, ts, actor, action, target, ip, detail, level FROM audit_logs WHERE actor = ? OR target = ? ORDER BY ts DESC LIMIT 20",
                (u["email"], u["email"]),
            ).fetchall()
        ]
        self.send_json(
            200,
            {
                "ok": True,
                "user": {
                    "id": u["id"],
                    "email": u["email"],
                    "password_set": bool(u["password_hash"]),
                    "disabled": bool(u["disabled"]),
                    "created_at": u["created_at"],
                },
                "sessions": sessions,
                "sync": sync_info,
                "audit": logs,
            },
        )

    def handle_admin_sessions_list(self, db: sqlite3.Connection) -> None:
        adm = self._auth_admin(db)
        if adm is None:
            return
        t = now_ms()
        rows = db.execute(
            """
            SELECT s.id, s.user_id, u.email, s.device_name, s.platform, s.ip, s.created_at, s.last_seen_at, s.expires_at
            FROM sessions s
            JOIN users u ON u.id = s.user_id
            WHERE s.revoked = 0 AND s.expires_at > ?
            ORDER BY s.last_seen_at DESC
            LIMIT 200
            """,
            (t,),
        ).fetchall()
        self.send_json(200, {"ok": True, "sessions": [dict(r) for r in rows]})

    def handle_admin_audit_list(self, db: sqlite3.Connection, qs: dict[str, list[str]]) -> None:
        adm = self._auth_admin(db)
        if adm is None:
            return
        level = (qs.get("level") or [""])[0].strip().lower()
        q = (qs.get("q") or [""])[0].strip().lower()
        limit = min(500, max(10, int((qs.get("limit") or ["100"])[0] or 100)))
        sql = "SELECT id, ts, actor, action, target, ip, detail, level FROM audit_logs WHERE 1=1"
        params: list[Any] = []
        if level in ("info", "warn", "danger"):
            sql += " AND level = ?"
            params.append(level)
        if q:
            like = f"%{q}%"
            sql += " AND (LOWER(actor) LIKE ? OR LOWER(action) LIKE ? OR LOWER(target) LIKE ? OR LOWER(detail) LIKE ? OR LOWER(ip) LIKE ?)"
            params.extend([like, like, like, like, like])
        sql += " ORDER BY ts DESC LIMIT ?"
        params.append(limit)
        rows = db.execute(sql, params).fetchall()
        self.send_json(200, {"ok": True, "logs": [dict(r) for r in rows]})

    def handle_admin_user_create(self, db: sqlite3.Connection, body: dict[str, Any]) -> None:
        adm = self._auth_admin(db)
        if adm is None:
            return
        email = normalize_email(str(body.get("email") or ""))
        pw = str(body.get("password") or "")
        if not is_valid_email(email):
            self.send_json(400, {"ok": False, "error": "invalid_email"})
            return
        if pw and not validate_password(pw):
            self.send_json(400, {"ok": False, "error": "password_complexity"})
            return
        if db.execute("SELECT 1 FROM users WHERE email = ?", (email,)).fetchone():
            self.send_json(409, {"ok": False, "error": "email_exists"})
            return
        uid = "u_" + secrets.token_hex(10)
        db.execute(
            "INSERT INTO users (id, email, password_hash, disabled, created_at) VALUES (?, ?, ?, 0, ?)",
            (uid, email, hash_password(pw) if pw else "", now_ms()),
        )
        db.commit()
        record_audit(db, adm["email"], "admin.user_create", email, self.client_ip(), "手动创建用户", "info")
        self.send_json(200, {"ok": True, "user_id": uid})

    def handle_admin_user_reset_pw(self, db: sqlite3.Connection, body: dict[str, Any]) -> None:
        adm = self._auth_admin(db)
        if adm is None:
            return
        uid = str(body.get("user_id") or "").strip()
        pw = str(body.get("password") or "")
        if not uid or not validate_password(pw):
            self.send_json(400, {"ok": False, "error": "password_complexity"})
            return
        u = db.execute("SELECT email FROM users WHERE id = ?", (uid,)).fetchone()
        if u is None:
            self.send_json(404, {"ok": False, "error": "not_found"})
            return
        db.execute("UPDATE users SET password_hash = ? WHERE id = ?", (hash_password(pw), uid))
        db.execute("UPDATE sessions SET revoked = 1 WHERE user_id = ?", (uid,))
        db.commit()
        record_audit(db, adm["email"], "admin.user_reset_pw", u["email"], self.client_ip(), "管理员重置密码并踢下线", "warn")
        self.send_json(200, {"ok": True})

    def handle_admin_user_clear_sync(self, db: sqlite3.Connection, body: dict[str, Any]) -> None:
        adm = self._auth_admin(db)
        if adm is None:
            return
        uid = str(body.get("user_id") or "").strip()
        u = db.execute("SELECT email FROM users WHERE id = ?", (uid,)).fetchone()
        if u is None:
            self.send_json(404, {"ok": False, "error": "not_found"})
            return
        repo_delete(db, uid, "airhand-sync.json")
        record_audit(db, adm["email"], "admin.clear_sync", u["email"], self.client_ip(), "清空云同步配置", "warn")
        self.send_json(200, {"ok": True})

    def handle_admin_user_sync_remove_device(self, db: sqlite3.Connection, body: dict[str, Any]) -> None:
        adm = self._auth_admin(db)
        if adm is None:
            return
        uid = str(body.get("user_id") or "").strip()
        code = str(body.get("code") or "").strip()
        sync_row = repo_get(db, uid, "airhand-sync.json") if (uid and code) else None
        if sync_row is None:
            self.send_json(404, {"ok": False, "error": "not_found"})
            return
        try:
            parsed = json.loads(sync_row[0].decode("utf-8"))
            devs = parsed.get("devices") if isinstance(parsed, dict) else None
            if not isinstance(devs, list):
                self.send_json(400, {"ok": False, "error": "invalid_sync_file"})
                return
            before = len(devs)
            parsed["devices"] = [d for d in devs if not (isinstance(d, dict) and str(d.get("code") or "").strip() == code)]
            repo_put(db, uid, "airhand-sync.json", json.dumps(parsed, ensure_ascii=False, indent=2).encode("utf-8"))
            record_audit(db, adm["email"], "admin.sync_remove_device", f"{uid}#{code}", self.client_ip(), f"从云同步移除设备 #{code}", "warn")
            self.send_json(200, {"ok": True, "removed": before - len(parsed["devices"])})
        except Exception as exc:
            self.send_json(500, {"ok": False, "error": str(exc)})

    def handle_admin_ip_blacklist_add(self, db: sqlite3.Connection, body: dict[str, Any]) -> None:
        adm = self._auth_admin(db)
        if adm is None:
            return
        raw = str(body.get("ips") or body.get("ip") or "")
        reason = str(body.get("reason") or "").strip()[:120]
        tokens = [x.strip() for x in re.split(r"[,;\s]+", raw) if x.strip()]
        added: list[str] = []
        t = now_ms()
        for ip in tokens:
            if len(ip) > 64:
                continue
            db.execute(
                "INSERT INTO ip_blacklist (ip, reason, created_at) VALUES (?, ?, ?) ON CONFLICT(ip) DO UPDATE SET reason=excluded.reason",
                (ip, reason, t),
            )
            added.append(ip)
        db.commit()
        if added:
            _D1_TELEM_STATE["last_meta_ms"] = 0
            record_audit(db, adm["email"], "admin.ip_ban", ",".join(added[:5]), self.client_ip(), f"封禁 {len(added)} 个 IP ({reason or '无备注'})", "warn")
        self.send_json(200, {"ok": True, "added": added})

    def handle_admin_ip_blacklist_remove(self, db: sqlite3.Connection, body: dict[str, Any]) -> None:
        adm = self._auth_admin(db)
        if adm is None:
            return
        ip = str(body.get("ip") or "").strip()
        if ip:
            db.execute("DELETE FROM ip_blacklist WHERE ip = ?", (ip,))
            db.commit()
            _D1_TELEM_STATE["last_meta_ms"] = 0
            record_audit(db, adm["email"], "admin.ip_unban", ip, self.client_ip(), "解除 IP 封禁", "info")
        self.send_json(200, {"ok": True})

    def handle_admin_backup(self, db: sqlite3.Connection) -> None:
        adm = self._auth_admin(db)
        if adm is None:
            return
        users = [dict(r) for r in db.execute("SELECT id, email, disabled, created_at FROM users ORDER BY created_at DESC").fetchall()]
        allowlist = [dict(r) for r in db.execute("SELECT email, note, created_at FROM allowlist ORDER BY created_at DESC").fetchall()]
        ip_blacklist = [dict(r) for r in db.execute("SELECT ip, reason, created_at FROM ip_blacklist ORDER BY created_at DESC").fetchall()]
        admins = [dict(r) for r in db.execute("SELECT id, email, name, role, created_at, last_login_at FROM admins ORDER BY created_at ASC").fetchall()]
        secret_keys = {"resend_api_key", "smtp_pass"}
        settings = {
            r["key"]: r["value"]
            for r in db.execute("SELECT key, value FROM settings").fetchall()
            if r["key"] not in secret_keys
        }
        recent_audit = [dict(r) for r in db.execute("SELECT id, ts, actor, action, target, ip, detail, level FROM audit_logs ORDER BY ts DESC LIMIT 500").fetchall()]
        record_audit(db, adm["email"], "admin.backup_export", "system", self.client_ip(), f"导出后台数据备份（{len(users)} 用户）", "info")
        self.send_json(
            200,
            {
                "ok": True,
                "exported_at_ms": now_ms(),
                "users": users,
                "allowlist": allowlist,
                "ip_blacklist": ip_blacklist,
                "admins": admins,
                "settings": settings,
                "recent_audit": recent_audit,
            },
        )

    def handle_admin_maintenance_prune(self, db: sqlite3.Connection, body: dict[str, Any]) -> None:
        adm = self._auth_admin(db)
        if adm is None:
            return
        t = now_ms()
        keep_days = max(1, min(365, int(body.get("audit_keep_days") or 30)))
        cutoff_audit = t - keep_days * 86_400_000
        c1 = db.execute("DELETE FROM sessions WHERE revoked = 1 OR expires_at < ?", (t,)).rowcount
        c2 = db.execute("DELETE FROM email_otps WHERE expires_at < ? OR used = 1", (t,)).rowcount
        c3 = db.execute("DELETE FROM qr_logins WHERE expires_at < ?", (t,)).rowcount
        c4 = db.execute("DELETE FROM audit_logs WHERE ts < ?", (cutoff_audit,)).rowcount
        db.commit()
        try:
            db.execute("VACUUM")
        except Exception:
            pass
        record_audit(db, adm["email"], "admin.maintenance_prune", "db", self.client_ip(), f"清理会话 {c1}、验证码 {c2}、二维码 {c3}、旧日志 {c4}", "info")
        self.send_json(200, {"ok": True, "pruned": {"sessions": c1, "otps": c2, "qr_logins": c3, "audit_logs": c4}})

    def handle_admin_sessions_revoke(self, db: sqlite3.Connection, body: dict[str, Any]) -> None:
        adm = self._auth_admin(db)
        if adm is None:
            return
        if body.get("all"):
            db.execute("UPDATE sessions SET revoked = 1")
            db.commit()
            record_audit(db, adm["email"], "admin.revoke_all_sessions", "*", self.client_ip(), "强制下线全部设备", "danger")
        else:
            sid = str(body.get("session_id") or "").strip()
            if sid:
                db.execute("UPDATE sessions SET revoked = 1 WHERE id = ?", (sid,))
                db.commit()
                record_audit(db, adm["email"], "admin.revoke_session", sid, self.client_ip(), "踢出单个设备会话", "warn")
        self.send_json(200, {"ok": True})

    def handle_admin_settings(self, db: sqlite3.Connection, body: dict[str, Any]) -> None:
        adm = self._auth_admin(db)
        if adm is None:
            return
        if "allow_registration" in body:
            set_setting(db, "allow_registration", "true" if bool(body["allow_registration"]) else "false")
        if "maintenance_mode" in body:
            set_setting(db, "maintenance_mode", "true" if bool(body["maintenance_mode"]) else "false")
        for cfg_key in ("client_server_addr", "client_server_fp", "client_scandrop_url"):
            if cfg_key in body and body[cfg_key] is not None:
                set_setting(db, cfg_key, str(body[cfg_key]).strip())
        for num_key in ("session_ttl_days", "otp_ttl_secs", "otp_cooldown_secs"):
            if num_key in body and body[num_key] is not None:
                set_setting(db, num_key, str(max(1, int(body[num_key]))))
        for str_key in ("mail_from", "smtp_host", "smtp_user"):
            if str_key in body and body[str_key] is not None:
                set_setting(db, str_key, str(body[str_key]).strip())
        if "smtp_port" in body and body["smtp_port"] is not None:
            set_setting(db, "smtp_port", str(int(body["smtp_port"])))
        if "smtp_ssl" in body:
            set_setting(db, "smtp_ssl", "true" if bool(body["smtp_ssl"]) else "false")
        if body.get("resend_api_key"):
            set_setting(db, "resend_api_key", str(body["resend_api_key"]).strip())
        if body.get("clear_resend"):
            set_setting(db, "resend_api_key", "")
        if body.get("smtp_pass"):
            set_setting(db, "smtp_pass", str(body["smtp_pass"]).strip())
        if body.get("clear_smtp_pass"):
            set_setting(db, "smtp_pass", "")
        db.commit()
        record_audit(db, adm["email"], "admin.settings_update", "system", self.client_ip(), "更新系统/发信配置", "info")
        self.send_json(200, {"ok": True, "allow_registration": get_allow_registration(db)})

    def handle_admin_mail_test(self, db: sqlite3.Connection, body: dict[str, Any]) -> None:
        adm = self._auth_admin(db)
        if adm is None:
            return
        to_email = normalize_email(str(body.get("to") or adm["email"]))
        if not is_valid_email(to_email):
            self.send_json(400, {"ok": False, "error": "invalid_email"})
            return
        ok, msg = send_custom_email(
            db,
            to_email,
            "[Airhand] 邮件发信测试成功",
            f"这是一封来自 Airhand 自建认证后台的测试邮件。\n发送时间：{time.strftime('%Y-%m-%d %H:%M:%S')}\n当前通道：{mail_provider_name(db)}",
        )
        record_audit(db, adm["email"], "admin.mail_test", to_email, self.client_ip(), msg, "info" if ok else "warn")
        self.send_json(200 if ok else 502, {"ok": ok, "message": msg, "provider": mail_provider_name(db)})

    def handle_admin_account_update(self, db: sqlite3.Connection, body: dict[str, Any]) -> None:
        adm = self._auth_admin(db)
        if adm is None:
            return
        if adm.get("via_token"):
            self.send_json(400, {"ok": False, "error": "token_mode_readonly"})
            return
        row = db.execute("SELECT * FROM admins WHERE id = ?", (adm["id"],)).fetchone()
        if row is None:
            self.send_json(404, {"ok": False, "error": "not_found"})
            return
        name = str(body.get("name") or row["name"]).strip()[:48] or row["name"]
        email = normalize_email(str(body.get("email") or row["email"]))
        if not is_valid_email(email):
            self.send_json(400, {"ok": False, "error": "invalid_email"})
            return
        new_pw = str(body.get("new_password") or "")
        cur_pw = str(body.get("current_password") or "")
        pw_hash = row["password_hash"]
        if new_pw:
            if not verify_password(cur_pw, row["password_hash"]):
                self.send_json(401, {"ok": False, "error": "invalid_current_password"})
                return
            if not validate_password(new_pw):
                self.send_json(400, {"ok": False, "error": "password_complexity"})
                return
            pw_hash = hash_password(new_pw)
        try:
            db.execute("UPDATE admins SET name = ?, email = ?, password_hash = ? WHERE id = ?", (name, email, pw_hash, row["id"]))
            db.commit()
        except sqlite3.IntegrityError:
            self.send_json(409, {"ok": False, "error": "email_exists"})
            return
        record_audit(db, email, "admin.account_update", email, self.client_ip(), "更新管理员资料/密码", "info")
        self.send_json(200, {"ok": True, "admin": {"id": row["id"], "email": email, "name": name, "role": row["role"]}})

    def handle_admin_admins_create(self, db: sqlite3.Connection, body: dict[str, Any]) -> None:
        adm = self._auth_admin(db)
        if adm is None:
            return
        email = normalize_email(str(body.get("email") or ""))
        name = str(body.get("name") or "协管员").strip()[:48] or "协管员"
        pw = str(body.get("password") or "")
        if not is_valid_email(email):
            self.send_json(400, {"ok": False, "error": "invalid_email"})
            return
        if not validate_password(pw):
            self.send_json(400, {"ok": False, "error": "password_complexity"})
            return
        aid = "adm_" + secrets.token_hex(8)
        try:
            db.execute(
                "INSERT INTO admins (id, email, name, password_hash, role, created_at, last_login_at) VALUES (?, ?, ?, ?, 'admin', ?, 0)",
                (aid, email, name, hash_password(pw), now_ms()),
            )
            db.commit()
        except sqlite3.IntegrityError:
            self.send_json(409, {"ok": False, "error": "email_exists"})
            return
        record_audit(db, adm["email"], "admin.create_admin", email, self.client_ip(), f"新增管理员 {name}", "info")
        self.send_json(200, {"ok": True, "id": aid})

    def handle_admin_admins_delete(self, db: sqlite3.Connection, body: dict[str, Any]) -> None:
        adm = self._auth_admin(db)
        if adm is None:
            return
        target_id = str(body.get("admin_id") or "").strip()
        if not target_id or target_id == adm["id"]:
            self.send_json(400, {"ok": False, "error": "cannot_delete_self"})
            return
        cnt = db.execute("SELECT COUNT(*) AS c FROM admins").fetchone()["c"]
        if cnt <= 1:
            self.send_json(400, {"ok": False, "error": "last_admin"})
            return
        row = db.execute("SELECT email FROM admins WHERE id = ?", (target_id,)).fetchone()
        db.execute("DELETE FROM admin_sessions WHERE admin_id = ?", (target_id,))
        db.execute("DELETE FROM admins WHERE id = ?", (target_id,))
        db.commit()
        record_audit(db, adm["email"], "admin.delete_admin", row["email"] if row else target_id, self.client_ip(), "移除管理员", "danger")
        self.send_json(200, {"ok": True})

    def handle_admin_user_toggle(self, db: sqlite3.Connection, body: dict[str, Any]) -> None:
        adm = self._auth_admin(db)
        if adm is None:
            return
        uid = str(body.get("user_id") or "").strip()
        disabled = 1 if bool(body.get("disabled")) else 0
        if not uid:
            self.send_json(400, {"ok": False, "error": "invalid_request"})
            return
        u = db.execute("SELECT email FROM users WHERE id = ?", (uid,)).fetchone()
        db.execute("UPDATE users SET disabled = ? WHERE id = ?", (disabled, uid))
        if disabled:
            db.execute("UPDATE sessions SET revoked = 1 WHERE user_id = ?", (uid,))
        db.commit()
        record_audit(db, adm["email"], "admin.user_disable" if disabled else "admin.user_enable", u["email"] if u else uid, self.client_ip(), "禁用并踢下线" if disabled else "启用账号", "warn" if disabled else "info")
        self.send_json(200, {"ok": True})

    def handle_admin_user_kick(self, db: sqlite3.Connection, body: dict[str, Any]) -> None:
        adm = self._auth_admin(db)
        if adm is None:
            return
        uid = str(body.get("user_id") or "").strip()
        if not uid:
            self.send_json(400, {"ok": False, "error": "invalid_request"})
            return
        u = db.execute("SELECT email FROM users WHERE id = ?", (uid,)).fetchone()
        db.execute("UPDATE sessions SET revoked = 1 WHERE user_id = ?", (uid,))
        db.commit()
        record_audit(db, adm["email"], "admin.user_kick", u["email"] if u else uid, self.client_ip(), "踢出该账号全部设备", "warn")
        self.send_json(200, {"ok": True})

    def handle_admin_user_delete(self, db: sqlite3.Connection, body: dict[str, Any]) -> None:
        adm = self._auth_admin(db)
        if adm is None:
            return
        uid = str(body.get("user_id") or "").strip()
        if not uid:
            self.send_json(400, {"ok": False, "error": "invalid_request"})
            return
        u = db.execute("SELECT email FROM users WHERE id = ?", (uid,)).fetchone()
        db.execute("DELETE FROM sessions WHERE user_id = ?", (uid,))
        db.execute("DELETE FROM users WHERE id = ?", (uid,))
        db.commit()
        repo_delete(db, uid, None)
        record_audit(db, adm["email"], "admin.user_delete", u["email"] if u else uid, self.client_ip(), "永久删除账号与云同步", "danger")
        self.send_json(200, {"ok": True})

    def handle_admin_allowlist_add(self, db: sqlite3.Connection, body: dict[str, Any]) -> None:
        adm = self._auth_admin(db)
        if adm is None:
            return
        raw = str(body.get("emails") or body.get("email") or "")
        note = str(body.get("note") or "").strip()[:120]
        parts = [normalize_email(x) for x in re.split(r"[\s,;]+", raw) if x.strip()]
        added = []
        invalid = []
        t = now_ms()
        for em in parts:
            if not is_valid_email(em):
                invalid.append(em)
                continue
            db.execute(
                "INSERT INTO allowlist (email, note, created_at) VALUES (?, ?, ?) "
                "ON CONFLICT(email) DO UPDATE SET note = CASE WHEN excluded.note != '' THEN excluded.note ELSE allowlist.note END",
                (em, note, t),
            )
            added.append(em)
        db.commit()
        if added:
            record_audit(db, adm["email"], "admin.allowlist_add", ", ".join(added[:5]), self.client_ip(), f"新增 {len(added)} 个白名单邮箱", "info")
        self.send_json(200, {"ok": True, "added": added, "invalid": invalid})

    def handle_admin_allowlist_remove(self, db: sqlite3.Connection, body: dict[str, Any]) -> None:
        adm = self._auth_admin(db)
        if adm is None:
            return
        em = normalize_email(str(body.get("email") or ""))
        if not em:
            self.send_json(400, {"ok": False, "error": "invalid_email"})
            return
        db.execute("DELETE FROM allowlist WHERE email = ?", (em,))
        db.commit()
        record_audit(db, adm["email"], "admin.allowlist_remove", em, self.client_ip(), "移除白名单邮箱", "info")
        self.send_json(200, {"ok": True})

    # --- Per-User Single-File Cloud Sync (/v1/repo/<filename>) ---
    def _repo_auth(self, path: str) -> tuple[tuple[str, str] | None, tuple[int, str] | None]:
        with _DB_LOCK:
            db = init_db()
            user, _, err = authenticate_bearer(db, self.headers.get("Authorization"), self.client_ip())
        if err:
            return None, err
        assert user is not None
        filename = path[len("/v1/repo/") :].strip("/")
        if not SAFE_REPO_FILE_RE.match(filename):
            return None, (400, "invalid_filename")
        return (user["id"], filename), None

    def handle_repo_get(self, path: str) -> None:
        target, err = self._repo_auth(path)
        if err:
            self.send_json(err[0], {"ok": False, "error": err[1]})
            return
        assert target is not None
        uid, filename = target
        with _DB_LOCK:
            found = repo_get(init_db(), uid, filename)
        if found is None:
            self.send_json(404, {"ok": False, "error": "not_found"})
            return
        self.send_bytes(200, found[0], "application/json; charset=utf-8")

    def handle_repo_put(self, path: str) -> None:
        target, err = self._repo_auth(path)
        if err:
            self.send_json(err[0], {"ok": False, "error": err[1]})
            return
        assert target is not None
        uid, filename = target
        length = int(self.headers.get("Content-Length", "0") or "0")
        if length < 0 or length > MAX_REPO_BYTES:
            self.send_json(413, {"ok": False, "error": "payload_too_large"})
            return
        data = self.rfile.read(length) if length > 0 else b""
        with _DB_LOCK:
            ok, reason = repo_put(init_db(), uid, filename, data)
        if not ok:
            self.send_json(413, {"ok": False, "error": reason})
            return
        self.send_bytes(204, b"")

    def handle_repo_delete(self, path: str) -> None:
        target, err = self._repo_auth(path)
        if err:
            self.send_json(err[0], {"ok": False, "error": err[1]})
            return
        assert target is not None
        uid, filename = target
        with _DB_LOCK:
            repo_delete(init_db(), uid, filename)
        self.send_bytes(204, b"")

    # --- Internal Fixed Control Codes Sync (/v1/internal/codes/{snapshot,batch}) ---
    def handle_internal_codes_snapshot(self, db: Any) -> None:
        if not self._is_telemetry_authorized():
            self.send_json(401, {"ok": False, "error": "unauthorized"})
            return
        row = db.execute("SELECT value FROM code_meta WHERE key = 'server_key'").fetchone()
        if row is None or len(str(row["value"]).strip()) != 64:
            generated = secrets.token_hex(32)
            db.execute("INSERT OR IGNORE INTO code_meta (key, value) VALUES ('server_key', ?)", (generated,))
            db.commit()
            row = db.execute("SELECT value FROM code_meta WHERE key = 'server_key'").fetchone()
        server_key_hex = str(row["value"]).strip() if row is not None else secrets.token_hex(32)
        fixed_rows = db.execute(
            "SELECT code, secret_hash, prev_hash, last_seen FROM fixed_codes ORDER BY code ASC"
        ).fetchall()
        retired_rows = db.execute(
            "SELECT code, retired_at FROM retired_codes ORDER BY code ASC"
        ).fetchall()
        self.send_json(
            200,
            {
                "ok": True,
                "server_key_hex": server_key_hex,
                "fixed_codes": [
                    {
                        "code": int(r["code"]),
                        "secret_hash": str(r["secret_hash"]),
                        "prev_hash": str(r["prev_hash"]) if r["prev_hash"] is not None else None,
                        "last_seen": int(r["last_seen"]),
                    }
                    for r in fixed_rows
                ],
                "retired_codes": [
                    {"code": int(r["code"]), "retired_at": int(r["retired_at"])}
                    for r in retired_rows
                ],
            },
        )

    def handle_internal_codes_batch(self, db: Any, body: dict[str, Any]) -> None:
        if not self._is_telemetry_authorized():
            self.send_json(401, {"ok": False, "error": "unauthorized"})
            return
        items = body.get("items")
        if not isinstance(items, list) or len(items) > 500:
            self.send_json(400, {"ok": False, "error": "invalid_items"})
            return
        stmts: list[tuple[str, tuple[Any, ...]]] = []
        for item in items:
            if not isinstance(item, dict):
                continue
            try:
                code = int(item.get("code"))
            except (TypeError, ValueError):
                continue
            state = str(item.get("state") or "").strip().lower()
            if state == "bound":
                secret_hash = str(item.get("secret_hash") or "").strip()
                prev_hash = item.get("prev_hash")
                prev_val = str(prev_hash).strip() if prev_hash is not None else None
                last_seen = int(item.get("last_seen") or int(time.time()))
                if not secret_hash:
                    continue
                stmts.append(("DELETE FROM retired_codes WHERE code = ?", (code,)))
                if item.get("if_absent"):
                    stmts.append(
                        (
                            "INSERT OR IGNORE INTO fixed_codes (code, secret_hash, prev_hash, last_seen) VALUES (?, ?, ?, ?)",
                            (code, secret_hash, prev_val, last_seen),
                        )
                    )
                else:
                    stmts.append(
                        (
                            "INSERT INTO fixed_codes (code, secret_hash, prev_hash, last_seen) VALUES (?, ?, ?, ?) "
                            "ON CONFLICT(code) DO UPDATE SET secret_hash=excluded.secret_hash, prev_hash=excluded.prev_hash, last_seen=excluded.last_seen",
                            (code, secret_hash, prev_val, last_seen),
                        )
                    )
            elif state == "retired":
                retired_at = int(item.get("retired_at") or int(time.time()))
                stmts.append(("DELETE FROM fixed_codes WHERE code = ?", (code,)))
                stmts.append(
                    (
                        "INSERT INTO retired_codes (code, retired_at) VALUES (?, ?) "
                        "ON CONFLICT(code) DO UPDATE SET retired_at=excluded.retired_at",
                        (code, retired_at),
                    )
                )
            elif state == "deleted":
                stmts.append(("DELETE FROM fixed_codes WHERE code = ?", (code,)))
                stmts.append(("DELETE FROM retired_codes WHERE code = ?", (code,)))
        if stmts:
            db_batch(db, stmts)
        self.send_json(200, {"ok": True, "applied": len(items)})


    def _record_telemetry_event(
        self,
        db: sqlite3.Connection,
        ts: int,
        level: str,
        event_type: str,
        title: str,
        detail: str = "",
    ) -> None:
        sql = "INSERT INTO telemetry_events (ts, level, event_type, title, detail) VALUES (?, ?, ?, ?, ?)"
        params = (ts, level, event_type, title, detail)
        buf = getattr(self, "_d1_event_buf", None)
        if buf is not None:
            buf.append((sql, params))
            return
        db.execute(sql, params)

    def _is_telemetry_authorized(self) -> bool:
        tok = (self.headers.get("X-Telemetry-Token") or "").strip()
        if TELEMETRY_TOKEN:
            return bool(tok) and hmac.compare_digest(tok, TELEMETRY_TOKEN)
        if ADMIN_TOKEN and tok and hmac.compare_digest(tok, ADMIN_TOKEN):
            return True
        # Loopback fallback strictly checks direct socket peer IP, never X-Forwarded-For
        return self.peer_ip() in _LOOPBACK_IPS

    def handle_telemetry_report(self, db: sqlite3.Connection, body: dict) -> None:
        if not self._is_telemetry_authorized():
            self.send_json(401, {"ok": False, "error": "telemetry_unauthorized"})
            return

        t_now = now_ms()
        st = _TELEMETRY_STATE

        def _nonneg_int(val: object) -> int:
            try:
                return max(0, int(val))
            except Exception:
                return 0

        relay_id = max(1, _nonneg_int(body.get("relay_id", 1)))
        self._d1_event_buf = [] if is_d1_db(db) else None
        node_mode = str(body.get("mode") or "hybrid").strip().lower()
        if node_mode not in ("hybrid", "signal", "relay"):
            node_mode = "hybrid"
        is_coord = node_mode in ("hybrid", "signal")

        prev_node = _TELEMETRY_NODES.get(relay_id) or {}
        prev_node_ms = int(prev_node.get("last_report_ms", 0) or 0)
        was_node_online = prev_node_ms > 0 and (t_now - prev_node_ms) <= TELEMETRY_STALE_MS

        relay_addr = str(body.get("relay_addr") or "").strip()
        server_name = body.get("server_name")
        if server_name is not None:
            server_name = str(server_name).strip() or None
        node_region = str(body.get("region") or "").strip()[:64]
        node_cert_fp = str(body.get("cert_fp") or "").strip().lower().replace(":", "")[:128]
        node_pubkey = str(body.get("ticket_pubkey_hex") or "").strip().lower()[:128]
        node_cap_mbps = max(1, _nonneg_int(body.get("bandwidth_cap_mbps", 1000)) or 1000)
        node_load_x100 = min(10_000, _nonneg_int(body.get("load_pct_x100", 0)))
        node_cpu_x100 = min(10_000, _nonneg_int(body.get("cpu_pct_x100", 0)))
        raw_backbone = body.get("backbone_edges") if isinstance(body.get("backbone_edges"), list) else []

        tot_v = _nonneg_int(body.get("total_video_bytes", 0))
        tot_f = _nonneg_int(body.get("total_file_bytes", 0))
        tot_a = _nonneg_int(body.get("total_audio_bytes", 0))
        tot_c = _nonneg_int(body.get("total_ctrl_bytes", 0))
        tot_d = _nonneg_int(body.get("total_direct_bytes", 0))

        prev_tot = prev_node.get("prev_totals")
        dt_sec = max(0.2, (t_now - prev_node_ms) / 1000.0) if prev_node_ms > 0 else 2.0
        if isinstance(prev_tot, dict) and (t_now - prev_node_ms) <= 60_000:
            dv = tot_v - prev_tot["v"] if tot_v >= prev_tot["v"] else tot_v
            df = tot_f - prev_tot["f"] if tot_f >= prev_tot["f"] else tot_f
            da = tot_a - prev_tot["a"] if tot_a >= prev_tot["a"] else tot_a
            dc = tot_c - prev_tot["c"] if tot_c >= prev_tot["c"] else tot_c
            dd = tot_d - prev_tot.get("d", 0) if tot_d >= prev_tot.get("d", 0) else tot_d
        else:
            dv = df = da = dc = dd = 0

        delta_total = dv + df + da + dc
        node_bps = int((delta_total * 8.0) / dt_sec) if delta_total > 0 else 0
        node_mbps = round(node_bps / 1_000_000.0, 2)
        node_direct_mbps = round((dd * 8.0) / (dt_sec * 1_000_000.0), 2) if dd > 0 else 0.0

        raw_hosts = body.get("hosts") if isinstance(body.get("hosts"), list) else []
        raw_sessions = body.get("sessions") if isinstance(body.get("sessions"), list) else []
        raw_edge_sessions = body.get("edge_sessions") if isinstance(body.get("edge_sessions"), list) else []

        # Track per-edge-session throughput so migrated sessions show real edge Mbps & channel bytes
        edge_bucket = _TELEMETRY_EDGE_SESSIONS.setdefault(relay_id, {})
        seen_edge_sids: set[int] = set()
        for es in raw_edge_sessions:
            if not isinstance(es, dict):
                continue
            esid = _nonneg_int(es.get("session_id", 0))
            if esid == 0:
                continue
            seen_edge_sids.add(esid)
            ev = _nonneg_int(es.get("video_bytes", 0))
            ef = _nonneg_int(es.get("file_bytes", 0))
            ea = _nonneg_int(es.get("audio_bytes", 0))
            ec = _nonneg_int(es.get("ctrl_bytes", 0))
            etot = ev + ef + ea + ec
            prev_es = edge_bucket.get(esid)
            if prev_es is not None and (t_now - int(prev_es.get("ts", 0))) <= 60_000:
                edt = max(0.2, (t_now - int(prev_es["ts"])) / 1000.0)
                edelta = etot - int(prev_es.get("total_bytes", 0)) if etot >= int(prev_es.get("total_bytes", 0)) else 0
                embps = round((edelta * 8.0) / (edt * 1_000_000.0), 2)
            else:
                embps = 0.0
            edge_bucket[esid] = {
                "ts": t_now,
                "relay_id": relay_id,
                "relay_epoch": _nonneg_int(es.get("relay_epoch", 0)),
                "peer_relay_id": _nonneg_int(es.get("peer_relay_id", 0)),
                "host_rtt_ms": _nonneg_int(es.get("host_rtt_ms", 0)),
                "ctrl_rtt_ms": _nonneg_int(es.get("ctrl_rtt_ms", 0)),
                "video_bytes": ev,
                "file_bytes": ef,
                "audio_bytes": ea,
                "ctrl_bytes": ec,
                "total_bytes": etot,
                "mbps": embps,
            }
        for old_esid in list(edge_bucket.keys()):
            if old_esid not in seen_edge_sids:
                edge_bucket.pop(old_esid, None)

        # Process command execution acknowledgements sent by this node
        raw_acks = body.get("command_acks") if isinstance(body.get("command_acks"), list) else []
        for ack in raw_acks:
            if not isinstance(ack, dict):
                continue
            cid = _nonneg_int(ack.get("id", 0))
            res_text = str(ack.get("result") or "ok")[:160]
            for cmd in _NODE_COMMANDS:
                if cmd["id"] == cid:
                    cmd["acked_by"][relay_id] = res_text
                    cmd["acked_at"] = t_now
                    break

        # Process coordinator-level sessions & events only when this node is a coordinator
        if is_coord:
            prev_sess_map: dict = st["prev_sessions"]
            new_sess_map: dict = dict(prev_sess_map)
            new_mbps_map: dict = dict(st["session_mbps"])
            new_dmbps_map: dict = dict(st["session_direct_mbps"])
            sparks: dict = st["session_sparks"]
            active_meta: dict = st["active_meta"]
            seen_ids: set[int] = set()

            for sess in raw_sessions:
                if not isinstance(sess, dict):
                    continue
                sid = _nonneg_int(sess.get("session_id", 0))
                if sid == 0:
                    continue
                seen_ids.add(sid)
                sv = _nonneg_int(sess.get("video_bytes", 0))
                sf = _nonneg_int(sess.get("file_bytes", 0))
                sa = _nonneg_int(sess.get("audio_bytes", 0))
                sc = _nonneg_int(sess.get("ctrl_bytes", 0))
                sd = _nonneg_int(sess.get("direct_bytes", 0))
                dpath = str(sess.get("direct_path") or "none").strip().lower()
                drtt = _nonneg_int(sess.get("direct_rtt_ms", 0))
                h_rid = _nonneg_int(sess.get("host_relay_id", relay_id)) or relay_id
                c_rid = _nonneg_int(sess.get("ctrl_relay_id", h_rid)) or h_rid
                stotal = sv + sf + sa + sc
                # Include edge relay throughput when migrated off coordinator
                edge_mbps_extra = 0.0
                for rid_cand in {h_rid, c_rid}:
                    if rid_cand != relay_id:
                        eb = _TELEMETRY_EDGE_SESSIONS.get(rid_cand, {}).get(sid)
                        if eb and (t_now - int(eb.get("ts", 0))) <= TELEMETRY_STALE_MS:
                            edge_mbps_extra = max(edge_mbps_extra, float(eb.get("mbps", 0.0) or 0.0))

                if sid in prev_sess_map:
                    p_ts, p_tot, p_dir = prev_sess_map[sid]
                    sdt = max(0.2, (t_now - p_ts) / 1000.0)
                    sdelta = stotal - p_tot if stotal >= p_tot else 0
                    ddelta = sd - p_dir if sd >= p_dir else 0
                    smbps = round((sdelta * 8.0) / (sdt * 1_000_000.0), 2)
                    dmbps = round((ddelta * 8.0) / (sdt * 1_000_000.0), 2)
                    old_meta = active_meta.get(sid, {})
                    old_path = old_meta.get("direct_path", "none")
                    old_route = (old_meta.get("host_relay_id", relay_id), old_meta.get("ctrl_relay_id", relay_id))
                    pair = f"{sess.get('ctrl_name', 'Controller')} -> {sess.get('host_name', 'Host')} #{sess.get('host_code', '')}"
                    if dpath != old_path:
                        if dpath == "lan":
                            self._record_telemetry_event(db, t_now, "info", "session.lan_direct", f"会话 #{sid} 切换 LAN 局域网直连", f"{pair}，实测直连 RTT {drtt}ms")
                        elif dpath in ("p2p", "tailscale"):
                            lbl = "Tailscale" if dpath == "tailscale" else "P2P UDP"
                            self._record_telemetry_event(db, t_now, "info", "session.p2p_ok", f"会话 #{sid} 打通 {lbl} 直连", f"{pair}，实测直连 RTT {drtt}ms，旁路中心中继")
                        elif old_path in ("p2p", "lan", "tailscale") and dpath == "none":
                            self._record_telemetry_event(db, t_now, "warn", "session.relay_fallback", f"会话 #{sid} 直连中断回退中继", f"{pair}（原路径 {old_path.upper()}）")
                    if (h_rid, c_rid) != old_route:
                        route_lbl = f"节点 #{h_rid}" if h_rid == c_rid else f"两跳骨干 #{h_rid} ⇄ #{c_rid}"
                        self._record_telemetry_event(db, t_now, "info", "session.relay_migrated", f"会话 #{sid} 热迁至 {route_lbl}", f"{pair}（Make-Before-Break epoch={_nonneg_int(sess.get('relay_epoch', 0))}）")
                else:
                    smbps = 0.0
                    dmbps = 0.0
                    self._record_telemetry_event(
                        db,
                        t_now,
                        "info",
                        "session.started",
                        f"建立会话 #{sid}",
                        f"{sess.get('ctrl_name', 'Controller')} ({sess.get('ctrl_ip', '')}) -> "
                        f"{sess.get('host_name', 'Host')} #{sess.get('host_code', '')} ({sess.get('host_ip', '')})",
                    )
                eff_relay_mbps = round(max(smbps, edge_mbps_extra), 2)
                new_sess_map[sid] = (t_now, stotal, sd)
                new_mbps_map[sid] = eff_relay_mbps
                new_dmbps_map[sid] = dmbps
                hist = list(sparks.get(sid, []))
                hist.append(dmbps if dpath in ("p2p", "lan", "tailscale") else eff_relay_mbps)
                sparks[sid] = hist[-16:]
                active_meta[sid] = {
                    "owner_relay_id": relay_id,
                    "host_name": str(sess.get("host_name") or ""),
                    "host_code": _nonneg_int(sess.get("host_code", 0)),
                    "ctrl_name": str(sess.get("ctrl_name") or ""),
                    "duration_sec": _nonneg_int(sess.get("duration_sec", 0)),
                    "total_bytes": stotal,
                    "direct_bytes": sd,
                    "direct_path": dpath,
                    "host_relay_id": h_rid,
                    "ctrl_relay_id": c_rid,
                }

            for old_sid in list(active_meta.keys()):
                if active_meta[old_sid].get("owner_relay_id") == relay_id and old_sid not in seen_ids:
                    meta = active_meta.pop(old_sid)
                    sparks.pop(old_sid, None)
                    new_sess_map.pop(old_sid, None)
                    new_mbps_map.pop(old_sid, None)
                    new_dmbps_map.pop(old_sid, None)
                    mb_val = meta["total_bytes"] / (1024 * 1024)
                    self._record_telemetry_event(
                        db,
                        t_now,
                        "info",
                        "session.ended",
                        f"会话 #{old_sid} 已结束",
                        f"{meta['ctrl_name']} -> {meta['host_name']} #{meta['host_code']}，"
                        f"持续 {meta['duration_sec']}s，中继转发 {mb_val:.2f} MB",
                    )

            st["prev_sessions"] = new_sess_map
            st["session_mbps"] = new_mbps_map
            st["session_direct_mbps"] = new_dmbps_map

        if not was_node_online:
            role_lbl = {"hybrid": "主控+中继", "signal": "协调器", "relay": "无状态边缘节点"}.get(node_mode, node_mode)
            self._record_telemetry_event(
                db,
                t_now,
                "info",
                "relay.online",
                f"节点 #{relay_id} ({server_name or relay_addr or 'Relay'}) 已接入 [{role_lbl}]",
                f"地址 {relay_addr or 'unknown'} · 区域 {node_region or 'default'} · 在线主机 {len(raw_hosts)} 台",
            )

        # Save per-node live bucket (each server keeps its own independent telemetry!)
        _TELEMETRY_NODES[relay_id] = {
            "relay_id": relay_id,
            "last_report_ms": t_now,
            "prev_totals": {"v": tot_v, "f": tot_f, "a": tot_a, "c": tot_c, "d": tot_d},
            "total_video_bytes": tot_v,
            "total_file_bytes": tot_f,
            "total_audio_bytes": tot_a,
            "total_ctrl_bytes": tot_c,
            "total_direct_bytes": tot_d,
            "total_relay_bytes": tot_v + tot_f + tot_a + tot_c,
            "relay_mbps": node_mbps,
            "direct_mbps": node_direct_mbps,
            "load_pct_x100": node_load_x100,
            "cpu_pct_x100": node_cpu_x100,
            "active_sessions": _nonneg_int(body.get("sessions_active", max(len(raw_sessions), len(raw_edge_sessions)))),
            "sessions_starting": _nonneg_int(body.get("sessions_starting", 0)),
            "hosts_online": _nonneg_int(body.get("hosts_online", len(raw_hosts))),
            "fixed_codes": _nonneg_int(body.get("fixed_codes", 0)),
            "retired_codes": _nonneg_int(body.get("retired_codes", 0)),
            "sessions_started_total": _nonneg_int(body.get("sessions_started_total", 0)),
            "sessions_ended_total": _nonneg_int(body.get("sessions_ended_total", 0)),
            "file_limit_bytes": body.get("file_limit_bytes"),
            "blocked_ips_count": _nonneg_int(body.get("blocked_ips_count", 0)),
            "uptime_sec": _nonneg_int(body.get("uptime_sec", 0)),
            "draining": bool(body.get("draining", False)),
            "backbone_edges": raw_backbone,
            "relay_addr": relay_addr,
            "server_name": server_name,
            "ticket_pubkey_hex": node_pubkey,
            "mode": node_mode,
            "hosts": raw_hosts,
            "sessions": raw_sessions,
            "edge_sessions": raw_edge_sessions,
        }

        # Aggregate cluster-wide Mbps & active session count for 24h SQLite buckets
        cluster_bps = 0
        cluster_direct_mbps = 0.0
        cluster_sessions = 0
        for nid, ndata in _TELEMETRY_NODES.items():
            if (t_now - int(ndata.get("last_report_ms", 0))) <= TELEMETRY_STALE_MS:
                cluster_bps += int(float(ndata.get("relay_mbps", 0.0)) * 1_000_000)
                cluster_direct_mbps += float(ndata.get("direct_mbps", 0.0))
                if ndata.get("mode") in ("hybrid", "signal"):
                    cluster_sessions += len(ndata.get("sessions") or [])
        cluster_relay_mbps = round(cluster_bps / 1_000_000.0, 2)

        hour_bucket = (t_now // 1000 // 3600) * 3600
        d1_mode = is_d1_db(db)
        if not d1_mode:
            db.execute(
                """
                INSERT INTO telemetry_hourly (
                    hour_bucket, video_bytes, file_bytes, audio_bytes, ctrl_bytes, direct_bytes,
                    peak_relay_bps, max_sessions, samples
                ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, 1)
                ON CONFLICT(hour_bucket) DO UPDATE SET
                    video_bytes = video_bytes + excluded.video_bytes,
                    file_bytes = file_bytes + excluded.file_bytes,
                    audio_bytes = audio_bytes + excluded.audio_bytes,
                    ctrl_bytes = ctrl_bytes + excluded.ctrl_bytes,
                    direct_bytes = direct_bytes + excluded.direct_bytes,
                    peak_relay_bps = MAX(peak_relay_bps, excluded.peak_relay_bps),
                    max_sessions = MAX(max_sessions, excluded.max_sessions),
                    samples = samples + 1
                """,
                (hour_bucket, dv, df, da, dc, dd, cluster_bps, cluster_sessions),
            )
            db.execute("DELETE FROM telemetry_hourly WHERE hour_bucket < ?", (hour_bucket - 30 * 86400,))
            db.execute(
                "DELETE FROM telemetry_events WHERE id NOT IN "
                "(SELECT id FROM telemetry_events ORDER BY id DESC LIMIT 500)"
            )

        st["last_report_ms"] = t_now
        st["current_relay_mbps"] = cluster_relay_mbps
        st["current_direct_mbps"] = round(cluster_direct_mbps, 2)
        st["relay_online"] = True
        if is_coord or st["snapshot"] is None:
            st["snapshot"] = {
                "relay_addr": relay_addr,
                "server_name": server_name,
                "uptime_sec": _nonneg_int(body.get("uptime_sec", 0)),
                "hosts_online": len(raw_hosts),
                "sessions_active": len(raw_sessions),
                "sessions_starting": _nonneg_int(body.get("sessions_starting", 0)),
                "fixed_codes": _nonneg_int(body.get("fixed_codes", 0)),
                "retired_codes": _nonneg_int(body.get("retired_codes", 0)),
                "total_video_bytes": tot_v,
                "total_file_bytes": tot_f,
                "total_audio_bytes": tot_a,
                "total_ctrl_bytes": tot_c,
                "total_direct_bytes": tot_d,
                "total_relay_bytes": tot_v + tot_f + tot_a + tot_c,
                "sessions_started_total": _nonneg_int(body.get("sessions_started_total", 0)),
                "sessions_ended_total": _nonneg_int(body.get("sessions_ended_total", 0)),
                "hosts": raw_hosts,
                "sessions": raw_sessions,
            }

        if d1_mode:
            ds = _D1_TELEM_STATE
            ds["pending"][0] += dv
            ds["pending"][1] += df
            ds["pending"][2] += da
            ds["pending"][3] += dc
            ds["pending"][4] += dd
            ds["peak_bps"] = max(int(ds["peak_bps"]), cluster_bps)
            ds["max_sessions"] = max(int(ds["max_sessions"]), cluster_sessions)

            stmts: list[tuple[str, tuple[Any, ...]]] = []
            ev_buf = self._d1_event_buf or []
            self._d1_event_buf = None
            if ev_buf:
                stmts.extend(ev_buf)

            if ds["last_flush_ms"] == 0 or (t_now - int(ds["last_flush_ms"])) >= 30_000:
                pv, pf, pa, pc, pd = ds["pending"]
                stmts.append(
                    (
                        """
                        INSERT INTO telemetry_hourly (
                            hour_bucket, video_bytes, file_bytes, audio_bytes, ctrl_bytes, direct_bytes,
                            peak_relay_bps, max_sessions, samples
                        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, 1)
                        ON CONFLICT(hour_bucket) DO UPDATE SET
                            video_bytes = video_bytes + excluded.video_bytes,
                            file_bytes = file_bytes + excluded.file_bytes,
                            audio_bytes = audio_bytes + excluded.audio_bytes,
                            ctrl_bytes = ctrl_bytes + excluded.ctrl_bytes,
                            direct_bytes = direct_bytes + excluded.direct_bytes,
                            peak_relay_bps = MAX(peak_relay_bps, excluded.peak_relay_bps),
                            max_sessions = MAX(max_sessions, excluded.max_sessions),
                            samples = samples + 1
                        """,
                        (hour_bucket, pv, pf, pa, pc, pd, int(ds["peak_bps"]), int(ds["max_sessions"])),
                    )
                )
                ds["pending"] = [0, 0, 0, 0, 0]
                ds["peak_bps"] = 0
                ds["max_sessions"] = 0
                ds["last_flush_ms"] = t_now

            if ds["last_prune_ms"] == 0 or (t_now - int(ds["last_prune_ms"])) >= 600_000:
                stmts.append(("DELETE FROM telemetry_hourly WHERE hour_bucket < ?", (hour_bucket - 30 * 86400,)))
                stmts.append((
                    "DELETE FROM telemetry_events WHERE id NOT IN "
                    "(SELECT id FROM telemetry_events ORDER BY id DESC LIMIT 500)",
                    (),
                ))
                ds["last_prune_ms"] = t_now

            need_meta = (
                ds["last_meta_ms"] == 0
                or (t_now - int(ds["last_meta_ms"])) >= 15_000
                or relay_id not in ds["nodes_by_id"]
                or ds["pool"] is None
            )
            idx_nodes = idx_ips = idx_pubkey = -1
            if need_meta:
                idx_nodes = len(stmts)
                stmts.append((
                    "SELECT id, name, region, addrs_json, cert_fp, bandwidth_cap_mbps, mode, "
                    "supports_tcp443, supports_backbone, draining, updated_at "
                    "FROM relay_nodes ORDER BY id ASC",
                    (),
                ))
                idx_ips = len(stmts)
                stmts.append(("SELECT ip FROM ip_blacklist", ()))
                idx_pubkey = len(stmts)
                stmts.append(("SELECT value FROM settings WHERE key = 'ticket_pubkey_hex'", ()))

            if stmts:
                results = db_batch(db, stmts)
                if need_meta:
                    node_rows = results[idx_nodes].fetchall()
                    ip_rows = results[idx_ips].fetchall()
                    pk_row = results[idx_pubkey].fetchone()
                    pk_val = str(pk_row["value"]).strip() if pk_row is not None else AIRHAND_TICKET_PUBKEY_HEX
                    nodes_by_id = {int(r["id"]): r for r in node_rows}
                    existing_node = nodes_by_id.get(relay_id)
                    if existing_node is None and relay_addr:
                        db.execute(
                            "INSERT OR IGNORE INTO relay_nodes (id, name, region, addrs_json, cert_fp, bandwidth_cap_mbps, "
                            "mode, supports_tcp443, supports_backbone, draining, updated_at) "
                            "VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                            (
                                relay_id,
                                server_name or f"Relay-{relay_id}",
                                node_region or "default",
                                json.dumps([relay_addr]),
                                node_cert_fp,
                                node_cap_mbps,
                                node_mode,
                                1 if body.get("supports_tcp443", True) else 0,
                                1 if (body.get("supports_backbone") or bool(raw_backbone)) else 0,
                                1 if body.get("draining", False) else 0,
                                t_now,
                            ),
                        )
                        node_rows = db.execute(
                            "SELECT id, name, region, addrs_json, cert_fp, bandwidth_cap_mbps, mode, "
                            "supports_tcp443, supports_backbone, draining, updated_at "
                            "FROM relay_nodes ORDER BY id ASC"
                        ).fetchall()
                        nodes_by_id = {int(r["id"]): r for r in node_rows}
                    elif existing_node is not None and not (existing_node["cert_fp"] or "").strip() and node_cert_fp:
                        db.execute(
                            "UPDATE relay_nodes SET cert_fp = ?, updated_at = ? WHERE id = ?",
                            (node_cert_fp, t_now, relay_id),
                        )
                    ds["nodes_by_id"] = nodes_by_id
                    ds["blocked_ips"] = [str(r["ip"]) for r in ip_rows]
                    ds["pool"] = list_relay_pool(db, preloaded_rows=node_rows, preloaded_ticket_pubkey=pk_val)
                    ds["last_meta_ms"] = t_now

            existing_node = ds["nodes_by_id"].get(relay_id)
            node_draining = bool(existing_node["draining"]) if existing_node is not None else bool(body.get("draining", False))
            blocked_ips = list(ds["blocked_ips"])
            pool = ds["pool"]
        else:
            # Auto-register newly joined nodes (and auto-fill missing cert_fp) so Edge Relays appear instantly in Admin UI
            existing_node = db.execute("SELECT id, draining, cert_fp FROM relay_nodes WHERE id = ?", (relay_id,)).fetchone()
            if existing_node is None and relay_addr:
                db.execute(
                    "INSERT INTO relay_nodes (id, name, region, addrs_json, cert_fp, bandwidth_cap_mbps, "
                    "mode, supports_tcp443, supports_backbone, draining, updated_at) "
                    "VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                    (
                        relay_id,
                        server_name or f"Relay-{relay_id}",
                        node_region or "default",
                        json.dumps([relay_addr]),
                        node_cert_fp,
                        node_cap_mbps,
                        node_mode,
                        1 if body.get("supports_tcp443", True) else 0,
                        1 if (body.get("supports_backbone") or bool(raw_backbone)) else 0,
                        1 if body.get("draining", False) else 0,
                        t_now,
                    ),
                )
                node_draining = bool(body.get("draining", False))
            elif existing_node is not None:
                if not (existing_node["cert_fp"] or "").strip() and node_cert_fp:
                    db.execute("UPDATE relay_nodes SET cert_fp = ?, updated_at = ? WHERE id = ?", (node_cert_fp, t_now, relay_id))
                node_draining = bool(existing_node["draining"])
            else:
                node_draining = bool(body.get("draining", False))
            db.commit()

            # Collect active IP blacklist + pending remote NOC commands for this node
            blocked_ips = [str(r["ip"]) for r in db.execute("SELECT ip FROM ip_blacklist").fetchall()]
            pool = list_relay_pool(db)

        cutoff_cmd = t_now - 300_000
        pending_cmds = []
        for cmd in _NODE_COMMANDS:
            if cmd["created_at"] < cutoff_cmd:
                continue
            if relay_id in cmd["acked_by"]:
                continue
            t_role = cmd["target_role"]
            t_rid = cmd["target_relay_id"]
            matches = (
                (t_role == "exact" and t_rid == relay_id)
                or (t_role == "coordinator" and is_coord and (t_rid == 0 or t_rid == relay_id))
                or (t_role == "any" and (t_rid == 0 or t_rid == relay_id))
            )
            if matches:
                pending_cmds.append({
                    "id": cmd["id"],
                    "action": cmd["action"],
                    "params": cmd["params"],
                })

        self.send_json(
            200,
            {
                "ok": True,
                "relay_id": relay_id,
                "draining": node_draining,
                "relays": pool["relays"],
                "backbone": pool["backbone"],
                "blocked_ips": blocked_ips,
                "commands": pending_cmds,
            },
        )

    def handle_relays_directory(self, db: sqlite3.Connection) -> None:
        # Accessible to authenticated users (Bearer token) or trusted telemetry nodes
        if not self._is_telemetry_authorized():
            user, _sess, err = authenticate_bearer(db, self.headers.get("Authorization"), self.client_ip())
            if err or user is None:
                self.send_json(401, {"ok": False, "error": "unauthorized"})
                return
        pool = list_relay_pool(db)
        self.send_json(200, {"ok": True, **pool})

    def handle_admin_relays_list(self, db: sqlite3.Connection) -> None:
        if self._auth_admin(db) is None:
            return
        pool = list_relay_pool(db)
        self.send_json(200, {"ok": True, **pool})

    def handle_admin_relays_upsert(self, db: sqlite3.Connection, body: dict) -> None:
        adm = self._auth_admin(db)
        if adm is None:
            return
        actor = str(adm.get("email") or "admin")
        try:
            rid = int(body.get("id", 0) or 0)
        except Exception:
            rid = 0
        if rid <= 0 or rid > 65535:
            row = db.execute("SELECT COALESCE(MAX(id), 0) AS m FROM relay_nodes").fetchone()
            rid = int(row["m"]) + 1 if row is not None else 1
        name = str(body.get("name") or f"Relay-{rid}").strip()[:64]
        region = str(body.get("region") or "default").strip()[:64]
        addrs = normalize_relay_addrs(body.get("addrs"))
        if not addrs:
            self.send_json(400, {"ok": False, "error": "addrs_required"})
            return
        cert_fp = str(body.get("cert_fp") or "").strip().lower().replace(":", "").replace(" ", "")
        if cert_fp and (len(cert_fp) != 64 or any(c not in "0123456789abcdef" for c in cert_fp)):
            self.send_json(400, {"ok": False, "error": "invalid_cert_fp"})
            return
        try:
            cap_mbps = max(10, min(100_000, int(body.get("bandwidth_cap_mbps", 1000) or 1000)))
        except Exception:
            cap_mbps = 1000
        mode = str(body.get("mode") or "hybrid").strip().lower()
        if mode not in ("hybrid", "signal", "relay"):
            self.send_json(400, {"ok": False, "error": "invalid_mode"})
            return
        supports_tcp443 = 1 if body.get("supports_tcp443", True) else 0
        supports_backbone = 1 if body.get("supports_backbone", False) else 0
        draining = 1 if body.get("draining", False) else 0
        t_now = now_ms()
        db.execute(
            """
            INSERT INTO relay_nodes (
                id, name, region, addrs_json, cert_fp, bandwidth_cap_mbps, mode,
                supports_tcp443, supports_backbone, draining, updated_at
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
            ON CONFLICT(id) DO UPDATE SET
                name = excluded.name,
                region = excluded.region,
                addrs_json = excluded.addrs_json,
                cert_fp = excluded.cert_fp,
                bandwidth_cap_mbps = excluded.bandwidth_cap_mbps,
                mode = excluded.mode,
                supports_tcp443 = excluded.supports_tcp443,
                supports_backbone = excluded.supports_backbone,
                draining = excluded.draining,
                updated_at = excluded.updated_at
            """,
            (
                rid,
                name,
                region,
                json.dumps(addrs),
                cert_fp,
                cap_mbps,
                mode,
                supports_tcp443,
                supports_backbone,
                draining,
                t_now,
            ),
        )
        db.commit()
        _D1_TELEM_STATE["last_meta_ms"] = 0
        record_audit(
            db,
            actor,
            "relay.upsert",
            f"relay:{rid}",
            self.client_ip(),
            f"{name} ({region}, {mode}, {cap_mbps}Mbps, addrs={','.join(addrs)})",
        )
        pool = list_relay_pool(db)
        self.send_json(200, {"ok": True, "id": rid, **pool})

    def handle_admin_relays_drain(self, db: sqlite3.Connection, body: dict) -> None:
        adm = self._auth_admin(db)
        if adm is None:
            return
        actor = str(adm.get("email") or "admin")
        try:
            rid = int(body.get("id", 0) or 0)
        except Exception:
            rid = 0
        row = db.execute("SELECT id, name, region FROM relay_nodes WHERE id = ?", (rid,)).fetchone()
        if row is None:
            self.send_json(404, {"ok": False, "error": "relay_not_found"})
            return
        draining = 1 if bool(body.get("draining", True)) else 0
        t_now = now_ms()
        db.execute("UPDATE relay_nodes SET draining = ?, updated_at = ? WHERE id = ?", (draining, t_now, rid))
        self._record_telemetry_event(
            db,
            t_now,
            "warn" if draining else "info",
            "relay.drain" if draining else "relay.resume",
            f"节点 #{rid} ({row['name']}) {'进入优雅排空维护态' if draining else '恢复正常接流'}",
            f"区域 {row['region']}，操作人 {actor}",
        )
        db.commit()
        _D1_TELEM_STATE["last_meta_ms"] = 0
        record_audit(
            db,
            actor,
            "relay.drain" if draining else "relay.resume",
            f"relay:{rid}",
            self.client_ip(),
            f"draining={bool(draining)}",
            level="warn" if draining else "info",
        )
        pool = list_relay_pool(db)
        self.send_json(200, {"ok": True, "id": rid, "draining": bool(draining), **pool})

    def handle_admin_relays_drain_all(self, db: sqlite3.Connection, body: dict) -> None:
        adm = self._auth_admin(db)
        if adm is None:
            return
        actor = str(adm.get("email") or "admin")
        draining = 1 if bool(body.get("draining", True)) else 0
        t_now = now_ms()
        db.execute("UPDATE relay_nodes SET draining = ?, updated_at = ? WHERE mode = 'relay'", (draining, t_now))
        self._record_telemetry_event(
            db,
            t_now,
            "warn" if draining else "info",
            "relay.drain_all" if draining else "relay.resume_all",
            "全集群边缘节点已一键排空" if draining else "全集群边缘节点已恢复接流",
            f"操作人 {actor}",
        )
        db.commit()
        _D1_TELEM_STATE["last_meta_ms"] = 0
        record_audit(
            db,
            actor,
            "relay.drain_all" if draining else "relay.resume_all",
            "relays:all",
            self.client_ip(),
            f"draining={bool(draining)}",
            level="warn" if draining else "info",
        )
        pool = list_relay_pool(db)
        self.send_json(200, {"ok": True, "draining": bool(draining), **pool})

    def handle_admin_relays_delete(self, db: sqlite3.Connection, body: dict) -> None:
        adm = self._auth_admin(db)
        if adm is None:
            return
        actor = str(adm.get("email") or "admin")
        try:
            rid = int(body.get("id", 0) or 0)
        except Exception:
            rid = 0
        cur = db.execute("DELETE FROM relay_nodes WHERE id = ?", (rid,))
        db.commit()
        _D1_TELEM_STATE["last_meta_ms"] = 0
        _TELEMETRY_NODES.pop(rid, None)
        _TELEMETRY_EDGE_SESSIONS.pop(rid, None)
        if cur.rowcount == 0:
            self.send_json(404, {"ok": False, "error": "relay_not_found"})
            return
        record_audit(db, actor, "relay.delete", f"relay:{rid}", self.client_ip(), "deleted")
        pool = list_relay_pool(db)
        self.send_json(200, {"ok": True, "id": rid, **pool})

    def handle_admin_noc_session_migrate(self, db: sqlite3.Connection, body: dict) -> None:
        adm = self._auth_admin(db)
        if adm is None:
            return
        actor = str(adm.get("email") or "admin")
        try:
            sid = int(body.get("session_id", 0) or 0)
            target_rid = int(body.get("target_relay_id", 0) or 0)
            target_ctrl_rid = int(body.get("target_ctrl_relay_id", 0) or 0)
        except Exception:
            sid = target_rid = target_ctrl_rid = 0
        if sid <= 0 or target_rid <= 0:
            self.send_json(400, {"ok": False, "error": "invalid_session_or_relay"})
            return
        params: dict[str, Any] = {"session_id": sid, "target_relay_id": target_rid}
        if target_ctrl_rid > 0 and target_ctrl_rid != target_rid:
            params["target_ctrl_relay_id"] = target_ctrl_rid
        cmd = enqueue_node_command(0, "coordinator", "force_migrate", params, actor)
        t_now = now_ms()
        route_txt = f"节点 #{target_rid}" if target_ctrl_rid in (0, target_rid) else f"两跳骨干 #{target_rid} ⇄ #{target_ctrl_rid}"
        self._record_telemetry_event(db, t_now, "info", "noc.force_migrate", f"管理员强制调度会话 #{sid} → {route_txt}", f"操作人 {actor} · 指令 #{cmd['id']}")
        db.commit()
        record_audit(db, actor, "noc.session.migrate", f"session:{sid}", self.client_ip(), f"target={route_txt} cmd=#{cmd['id']}")
        self.send_json(200, {"ok": True, "command": cmd})

    def handle_admin_noc_session_kill(self, db: sqlite3.Connection, body: dict) -> None:
        adm = self._auth_admin(db)
        if adm is None:
            return
        actor = str(adm.get("email") or "admin")
        try:
            sid = int(body.get("session_id", 0) or 0)
        except Exception:
            sid = 0
        if sid <= 0:
            self.send_json(400, {"ok": False, "error": "invalid_session_id"})
            return
        cmd = enqueue_node_command(0, "any", "kill_session", {"session_id": sid}, actor)
        t_now = now_ms()
        self._record_telemetry_event(db, t_now, "warn", "noc.kill_session", f"管理员强制断开会话 #{sid}", f"操作人 {actor} · 指令 #{cmd['id']}")
        db.commit()
        record_audit(db, actor, "noc.session.kill", f"session:{sid}", self.client_ip(), f"cmd=#{cmd['id']}", level="warn")
        self.send_json(200, {"ok": True, "command": cmd})

    def handle_admin_noc_host_kick(self, db: sqlite3.Connection, body: dict) -> None:
        adm = self._auth_admin(db)
        if adm is None:
            return
        actor = str(adm.get("email") or "admin")
        try:
            code = int(body.get("code", 0) or 0)
        except Exception:
            code = 0
        if code <= 0:
            self.send_json(400, {"ok": False, "error": "invalid_host_code"})
            return
        ban_ip = bool(body.get("ban_ip", False))
        ip_str = str(body.get("ip") or "").strip()
        if ban_ip and ip_str and len(ip_str) <= 64:
            db.execute(
                "INSERT INTO ip_blacklist (ip, reason, created_at) VALUES (?, ?, ?) "
                "ON CONFLICT(ip) DO UPDATE SET reason = excluded.reason",
                (ip_str, f"NOC kicked host #{code} by {actor}", now_ms()),
            )
            _D1_TELEM_STATE["last_meta_ms"] = 0
        cmd = enqueue_node_command(0, "coordinator", "kick_host", {"code": code}, actor)
        t_now = now_ms()
        extra = f" 并拉黑 IP {ip_str}" if (ban_ip and ip_str) else ""
        self._record_telemetry_event(db, t_now, "warn", "noc.kick_host", f"管理员强制踢下线被控端 #{code}{extra}", f"操作人 {actor} · 指令 #{cmd['id']}")
        db.commit()
        record_audit(db, actor, "noc.host.kick", f"host:{code}", self.client_ip(), f"ban_ip={ban_ip} ip={ip_str} cmd=#{cmd['id']}", level="warn")
        self.send_json(200, {"ok": True, "command": cmd})

    def handle_admin_noc_broadcast_dir(self, db: sqlite3.Connection) -> None:
        adm = self._auth_admin(db)
        if adm is None:
            return
        actor = str(adm.get("email") or "admin")
        cmd = enqueue_node_command(0, "coordinator", "broadcast_directory", {}, actor)
        record_audit(db, actor, "noc.broadcast_dir", "relays:all", self.client_ip(), f"cmd=#{cmd['id']}")
        self.send_json(200, {"ok": True, "command": cmd})

    def handle_admin_noc_file_limit(self, db: sqlite3.Connection, body: dict) -> None:
        adm = self._auth_admin(db)
        if adm is None:
            return
        actor = str(adm.get("email") or "admin")
        try:
            rid = int(body.get("relay_id", 0) or 0)
        except Exception:
            rid = 0
        raw_limit = body.get("max_file_bytes")
        if raw_limit is None or raw_limit == "":
            max_bytes = None
        else:
            try:
                max_bytes = max(0, int(raw_limit))
            except Exception:
                self.send_json(400, {"ok": False, "error": "invalid_max_file_bytes"})
                return
        role = "exact" if rid > 0 else "any"
        cmd = enqueue_node_command(rid, role, "set_file_limit", {"max_file_bytes": max_bytes}, actor)
        t_now = now_ms()
        lbl = "不限" if max_bytes is None else ("禁止中转文件" if max_bytes == 0 else f"{max_bytes} B")
        self._record_telemetry_event(db, t_now, "info", "noc.file_limit", f"动态调整节点 {'#' + str(rid) if rid else '全集群'} 文件中转上限 → {lbl}", f"操作人 {actor}")
        db.commit()
        record_audit(db, actor, "noc.file_limit", f"relay:{rid or 'all'}", self.client_ip(), f"max_file_bytes={max_bytes} cmd=#{cmd['id']}")
        self.send_json(200, {"ok": True, "command": cmd})

    def handle_admin_telemetry(self, db: sqlite3.Connection) -> None:
        if self._auth_admin(db) is None:
            return
        t_now = now_ms()
        st = _TELEMETRY_STATE
        last_ms = int(st["last_report_ms"] or 0)
        ever_connected = last_ms > 0 and (st["snapshot"] is not None or bool(_TELEMETRY_NODES))
        stale_sec = max(0, (t_now - last_ms) // 1000) if last_ms > 0 else None
        connected = bool(ever_connected and (t_now - last_ms) <= TELEMETRY_STALE_MS)

        # Merge online coordinator hosts & sessions across the entire cluster + enrich with Edge Relay live traffic!
        hosts_by_code: dict[int, dict[str, Any]] = {}
        sessions_out: list[dict[str, Any]] = []
        seen_sids: set[int] = set()
        coordinator_pubkey_hex = AIRHAND_TICKET_PUBKEY_HEX

        agg_video = agg_file = agg_audio = agg_ctrl = agg_direct = 0
        agg_relay_mbps = 0.0
        agg_direct_mbps = 0.0
        agg_starting = agg_fixed = agg_retired = agg_started_tot = agg_ended_tot = 0
        primary_snap: dict[str, Any] = st["snapshot"] or {}

        for nid, ndata in sorted(_TELEMETRY_NODES.items()):
            n_online = (t_now - int(ndata.get("last_report_ms", 0) or 0)) <= TELEMETRY_STALE_MS
            if ndata.get("ticket_pubkey_hex") and ndata.get("mode") in ("hybrid", "signal"):
                coordinator_pubkey_hex = str(ndata["ticket_pubkey_hex"])
            agg_video += int(ndata.get("total_video_bytes", 0) or 0)
            agg_file += int(ndata.get("total_file_bytes", 0) or 0)
            agg_audio += int(ndata.get("total_audio_bytes", 0) or 0)
            agg_ctrl += int(ndata.get("total_ctrl_bytes", 0) or 0)
            agg_direct += int(ndata.get("total_direct_bytes", 0) or 0)
            if not n_online:
                continue
            agg_relay_mbps += float(ndata.get("relay_mbps", 0.0) or 0.0)
            agg_direct_mbps += float(ndata.get("direct_mbps", 0.0) or 0.0)
            if ndata.get("mode") in ("hybrid", "signal"):
                primary_snap = ndata
                agg_starting += int(ndata.get("sessions_starting", 0) or 0)
                agg_fixed = max(agg_fixed, int(ndata.get("fixed_codes", 0) or 0))
                agg_retired = max(agg_retired, int(ndata.get("retired_codes", 0) or 0))
                agg_started_tot += int(ndata.get("sessions_started_total", 0) or 0)
                agg_ended_tot += int(ndata.get("sessions_ended_total", 0) or 0)
                for h in ndata.get("hosts") or []:
                    if not isinstance(h, dict):
                        continue
                    code = int(h.get("code", 0) or 0)
                    if code == 0:
                        continue
                    hosts_by_code[code] = {
                        "code": code,
                        "name": str(h.get("name") or f"Host-{code}"),
                        "os": str(h.get("os") or "unknown"),
                        "ip": str(h.get("ip") or ""),
                        "rtt_ms": int(h.get("rtt_ms", 0) or 0),
                        "uptime_sec": int(h.get("uptime_sec", 0) or 0),
                        "active_sessions": int(h.get("active_sessions", 0) or 0),
                        "ready": bool(h.get("ready", True)),
                        "coordinator_id": nid,
                    }
                for sess in ndata.get("sessions") or []:
                    if not isinstance(sess, dict):
                        continue
                    sid = int(sess.get("session_id", 0) or 0)
                    if sid == 0 or sid in seen_sids:
                        continue
                    seen_sids.add(sid)
                    h_rid = int(sess.get("host_relay_id", nid) or nid)
                    c_rid = int(sess.get("ctrl_relay_id", h_rid) or h_rid)
                    route_kind = str(sess.get("route_kind") or ("two_hop" if h_rid != c_rid else "single"))
                    relay_epoch = int(sess.get("relay_epoch", 0) or 0)

                    sv = int(sess.get("video_bytes", 0) or 0)
                    sf = int(sess.get("file_bytes", 0) or 0)
                    sa = int(sess.get("audio_bytes", 0) or 0)
                    sc = int(sess.get("ctrl_bytes", 0) or 0)
                    hrtt = int(sess.get("host_rtt_ms", 0) or 0)
                    crtt = int(sess.get("ctrl_rtt_ms", 0) or 0)
                    mbps = float(st["session_mbps"].get(sid, 0.0))

                    # Merge real traffic carried on migrated Edge Relay node(s)
                    for erid in {h_rid, c_rid}:
                        if erid != nid:
                            eb = _TELEMETRY_EDGE_SESSIONS.get(erid, {}).get(sid)
                            if eb and (t_now - int(eb.get("ts", 0))) <= TELEMETRY_STALE_MS:
                                sv += int(eb.get("video_bytes", 0) or 0)
                                sf += int(eb.get("file_bytes", 0) or 0)
                                sa += int(eb.get("audio_bytes", 0) or 0)
                                sc += int(eb.get("ctrl_bytes", 0) or 0)
                                if int(eb.get("host_rtt_ms", 0) or 0) > 0:
                                    hrtt = int(eb["host_rtt_ms"])
                                if int(eb.get("ctrl_rtt_ms", 0) or 0) > 0:
                                    crtt = int(eb["ctrl_rtt_ms"])
                                mbps = max(mbps, float(eb.get("mbps", 0.0) or 0.0))

                    stotal = sv + sf + sa + sc
                    fstreams = int(sess.get("frame_streams", 0) or 0)
                    filstreams = int(sess.get("file_streams", 0) or 0)
                    dmbps = float(st["session_direct_mbps"].get(sid, 0.0))
                    dpath = str(sess.get("direct_path") or "none").strip().lower()
                    drtt = int(sess.get("direct_rtt_ms", 0) or 0)
                    dloss = round(float(sess.get("direct_loss_pct", 0.0) or 0.0), 2)
                    dbytes = int(sess.get("direct_bytes", 0) or 0)
                    is_relaying_media = (sv + sf + sa) > 0 or fstreams > 0 or filstreams > 0 or mbps >= 0.05 or relay_epoch > 0
                    if dpath == "lan":
                        mode = "lan"
                    elif dpath in ("p2p", "tailscale"):
                        mode = "p2p"
                    elif is_relaying_media:
                        mode = "relay"
                    else:
                        mode = "signaling"
                    sessions_out.append({
                        "session_id": sid,
                        "host_code": int(sess.get("host_code", 0) or 0),
                        "host_name": str(sess.get("host_name") or ""),
                        "host_os": str(sess.get("host_os") or "unknown"),
                        "host_ip": str(sess.get("host_ip") or ""),
                        "ctrl_name": str(sess.get("ctrl_name") or ""),
                        "ctrl_os": str(sess.get("ctrl_os") or "unknown"),
                        "ctrl_ip": str(sess.get("ctrl_ip") or ""),
                        "started": bool(sess.get("started", False)),
                        "mode": mode,
                        "direct_path": dpath,
                        "direct_rtt_ms": drtt,
                        "direct_loss_pct": dloss,
                        "direct_bytes": dbytes,
                        "direct_mbps": dmbps,
                        "duration_sec": int(sess.get("duration_sec", 0) or 0),
                        "host_rtt_ms": hrtt,
                        "ctrl_rtt_ms": crtt,
                        "rtt_ms": drtt if mode in ("p2p", "lan") and drtt > 0 else (hrtt + crtt),
                        "loss_pct": dloss if mode in ("p2p", "lan") else round(float(sess.get("loss_pct", 0.0) or 0.0), 2),
                        "mbps": dmbps if mode in ("p2p", "lan") else round(mbps, 2),
                        "relay_mbps": round(mbps, 2),
                        "video_bytes": sv,
                        "file_bytes": sf,
                        "audio_bytes": sa,
                        "ctrl_bytes": sc,
                        "total_bytes": stotal,
                        "frame_streams": fstreams,
                        "file_streams": filstreams,
                        "host_relay_id": h_rid,
                        "ctrl_relay_id": c_rid,
                        "relay_epoch": relay_epoch,
                        "route_kind": route_kind,
                        "spark": list(st["session_sparks"].get(sid, [dmbps if mode in ("p2p", "lan") else round(mbps, 2)])),
                    })

        hosts_out = list(hosts_by_code.values())

        # Build last 24h hourly buckets from SQLite
        cur_hour = (t_now // 1000 // 3600) * 3600
        start_hour = cur_hour - 23 * 3600
        rows = db.execute(
            "SELECT hour_bucket, video_bytes, file_bytes, audio_bytes, ctrl_bytes, direct_bytes, "
            "peak_relay_bps, max_sessions FROM telemetry_hourly "
            "WHERE hour_bucket >= ? ORDER BY hour_bucket ASC",
            (start_hour,),
        ).fetchall()
        by_hour = {int(r["hour_bucket"]): r for r in rows}
        hourly_24h = []
        ch_v = ch_f = ch_a = ch_c = ch_d = 0
        for i in range(24):
            hb = start_hour + i * 3600
            r = by_hour.get(hb)
            v = int(r["video_bytes"]) if r else 0
            f = int(r["file_bytes"]) if r else 0
            a = int(r["audio_bytes"]) if r else 0
            c = int(r["ctrl_bytes"]) if r else 0
            d = int(r["direct_bytes"]) if r else 0
            pbps = int(r["peak_relay_bps"]) if r else 0
            msess = int(r["max_sessions"]) if r else 0
            ch_v += v
            ch_f += f
            ch_a += a
            ch_c += c
            ch_d += d
            lt = time.localtime(hb)
            hourly_24h.append({
                "hour_bucket": hb,
                "label": f"{lt.tm_hour:02d}:00",
                "video_bytes": v,
                "file_bytes": f,
                "audio_bytes": a,
                "ctrl_bytes": c,
                "direct_bytes": d,
                "total_bytes": v + f + a + c,
                "peak_mbps": round(pbps / 1_000_000.0, 2),
                "max_sessions": msess,
            })

        ev_rows = db.execute(
            "SELECT id, ts, level, event_type, title, detail "
            "FROM telemetry_events ORDER BY id DESC LIMIT 100"
        ).fetchall()
        events_out = [
            {
                "id": r["id"],
                "ts": r["ts"],
                "level": r["level"],
                "event_type": r["event_type"],
                "title": r["title"],
                "detail": r["detail"],
            }
            for r in ev_rows
        ]

        relay_summary = {
            "addr": primary_snap.get("relay_addr") or "",
            "server_name": primary_snap.get("server_name"),
            "uptime_sec": int(primary_snap.get("uptime_sec", 0) or 0) if connected else 0,
            "hosts_online": len(hosts_out),
            "sessions_active": len(sessions_out),
            "sessions_starting": agg_starting if connected else 0,
            "fixed_codes": agg_fixed if connected else 0,
            "retired_codes": agg_retired if connected else 0,
            "sessions_started_total": agg_started_tot if ever_connected else 0,
            "sessions_ended_total": agg_ended_tot if ever_connected else 0,
            "current_relay_mbps": round(agg_relay_mbps, 2) if connected else 0.0,
            "current_direct_mbps": round(agg_direct_mbps, 2) if connected else 0.0,
            "total_video_bytes": agg_video if ever_connected else 0,
            "total_file_bytes": agg_file if ever_connected else 0,
            "total_audio_bytes": agg_audio if ever_connected else 0,
            "total_ctrl_bytes": agg_ctrl if ever_connected else 0,
            "total_direct_bytes": agg_direct if ever_connected else 0,
            "total_relay_bytes": (agg_video + agg_file + agg_audio + agg_ctrl) if ever_connected else 0,
        }

        recent_cmds = [
            {
                "id": c["id"],
                "target_relay_id": c["target_relay_id"],
                "target_role": c["target_role"],
                "action": c["action"],
                "params": c["params"],
                "actor": c["actor"],
                "created_at": c["created_at"],
                "acked_at": c["acked_at"],
                "acked_by": c["acked_by"],
            }
            for c in reversed(_NODE_COMMANDS[-25:])
        ]

        pool = list_relay_pool(db)
        self.send_json(
            200,
            {
                "ok": True,
                "connected": connected,
                "ever_connected": ever_connected,
                "last_report_ms": last_ms,
                "stale_sec": stale_sec,
                "telemetry_token_set": bool(TELEMETRY_TOKEN),
                "coordinator_pubkey_hex": coordinator_pubkey_hex,
                "relay": relay_summary,
                "relays": pool["relays"],
                "backbone": pool["backbone"],
                "coordinators": pool["coordinators"],
                "hosts": hosts_out,
                "sessions": sessions_out,
                "commands": recent_cmds,
                "hourly_24h": hourly_24h,
                "channels_24h": {
                    "video_bytes": ch_v,
                    "file_bytes": ch_f,
                    "audio_bytes": ch_a,
                    "ctrl_bytes": ch_c,
                    "direct_bytes": ch_d,
                    "total_bytes": ch_v + ch_f + ch_a + ch_c,
                },
                "events": events_out,
            },
        )


class HardenedThreadingHTTPServer(ThreadingHTTPServer):
    daemon_threads = True
    allow_reuse_address = True

    def __init__(self, server_address: tuple[str, int], handler_cls: type[BaseHTTPRequestHandler]) -> None:
        self._conn_sem = threading.BoundedSemaphore(max(1, HTTP_MAX_CONCURRENT))
        super().__init__(server_address, handler_cls)

    def process_request(self, request: Any, client_address: Any) -> None:
        if not self._conn_sem.acquire(blocking=False):
            log.warning("connection limit (%d) reached; rejecting %s", HTTP_MAX_CONCURRENT, client_address[0])
            self.shutdown_request(request)
            return
        try:
            super().process_request(request, client_address)
        except Exception:
            self._conn_sem.release()
            raise

    def process_request_thread(self, request: Any, client_address: Any) -> None:
        try:
            super().process_request_thread(request, client_address)
        finally:
            self._conn_sem.release()


def main() -> None:
    init_db()
    if not TELEMETRY_TOKEN:
        log.warning("SECURITY: TELEMETRY_TOKEN is unset; /v1/telemetry/report only accepts direct loopback peers")
    if not ADMIN_BOOTSTRAP_TOKEN:
        log.warning("SECURITY: ADMIN_BOOTSTRAP_TOKEN is unset; /v1/admin/setup is restricted to loopback peers")
    if HOST == "0.0.0.0":
        log.warning("SECURITY: AUTH_HOST=0.0.0.0 exposes plaintext HTTP; bind 127.0.0.1 behind a TLS reverse proxy in production")
    srv = HardenedThreadingHTTPServer((HOST, PORT), AuthHandler)
    log.info(
        "AirHand Email Auth Server listening on http://%s:%d (data=%s, registration=%s, whitelist=%d, trusted_proxies=%d, max_concurrent=%d)",
        HOST,
        PORT,
        DATA_DIR,
        ALLOW_REGISTRATION,
        len(ALLOWED_EMAILS),
        len(TRUSTED_PROXIES),
        HTTP_MAX_CONCURRENT,
    )
    try:
        srv.serve_forever()
    except KeyboardInterrupt:
        log.info("shutting down")
        srv.server_close()


if __name__ == "__main__":
    main()
