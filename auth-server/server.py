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
# SQLite Storage
# ==============================================================================
def get_db() -> sqlite3.Connection:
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
                """
            )
            _DB.commit()
        return _DB


def is_email_allowed(email: str) -> bool:
    if ALLOWED_EMAILS:
        return email in ALLOWED_EMAILS
    return True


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
    }


def authenticate_bearer(
    db: sqlite3.Connection,
    auth_header: str | None,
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

    def log_message(self, fmt: str, *args: Any) -> None:
        log.info("%s - %s", self.client_ip(), fmt % args)

    def client_ip(self) -> str:
        fwd = self.headers.get("X-Forwarded-For", "").split(",")[0].strip()
        return fwd or (self.client_address[0] if self.client_address else "")

    def send_json(self, status: int, obj: dict[str, Any]) -> None:
        raw = json.dumps(obj, ensure_ascii=False).encode("utf-8")
        self.send_response(status)
        self.send_header("Content-Type", "application/json; charset=utf-8")
        self.send_header("Content-Length", str(len(raw)))
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        self.wfile.write(raw)

    def send_bytes(self, status: int, data: bytes, content_type: str = "application/octet-stream") -> None:
        self.send_response(status)
        self.send_header("Content-Type", content_type)
        self.send_header("Content-Length", str(len(data)))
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
        if path.startswith("/v1/repo/"):
            self.handle_repo_get(path)
            return
        with _DB_LOCK:
            db = init_db()
            if path == "/v1/me":
                user, sess, err = authenticate_bearer(db, self.headers.get("Authorization"))
                if err:
                    self.send_json(err[0], {"ok": False, "error": err[1]})
                    return
                assert user is not None and sess is not None
                self.send_json(
                    200,
                    {
                        "ok": True,
                        "user_id": user["id"],
                        "email": user["email"],
                        "phone": user["email"],
                        "password_set": bool(user["password_hash"]),
                        "expires_at": sess["expires_at"],
                    },
                )
                return
            if path == "/v1/auth/sessions":
                user, sess, err = authenticate_bearer(db, self.headers.get("Authorization"))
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

        with _DB_LOCK:
            db = init_db()
            if path in ("/v1/auth/email/send", "/v1/auth/sms/send"):
                self.handle_email_send(db, body)
                return
            if path in ("/v1/auth/email/verify", "/v1/auth/sms/verify"):
                self.handle_email_verify(db, body)
                return
            if path == "/v1/auth/password/login":
                self.handle_password_login(db, body)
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
                _, _, err = authenticate_bearer(db, self.headers.get("Authorization"))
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
                user, _, err = authenticate_bearer(db, self.headers.get("Authorization"))
            if err:
                self.send_json(err[0], {"ok": False, "error": err[1]})
                return
            assert user is not None
            items = [
                f"<d:response><d:href>{path}</d:href>"
                "<d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop>"
                "<d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>"
            ]
            user_dir = REPO_DIR / user["id"]
            if user_dir.is_dir():
                for fpath in sorted(user_dir.iterdir()):
                    if fpath.is_file() and SAFE_REPO_FILE_RE.match(fpath.name):
                        st = fpath.stat()
                        items.append(
                            f"<d:response><d:href>/v1/repo/{fpath.name}</d:href>"
                            f"<d:propstat><d:prop><d:getcontentlength>{st.st_size}</d:getcontentlength></d:prop>"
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
        if not is_email_allowed(email):
            self.send_json(403, {"ok": False, "error": "not_allowed"})
            return

        existing = db.execute("SELECT * FROM users WHERE email = ?", (email,)).fetchone()
        if existing is not None and existing["disabled"]:
            self.send_json(403, {"ok": False, "error": "user_disabled"})
            return
        if existing is None and not ALLOW_REGISTRATION:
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
        if not is_email_allowed(email):
            self.send_json(403, {"ok": False, "error": "not_allowed"})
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
            if not ALLOW_REGISTRATION:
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

    def handle_password_login(self, db: sqlite3.Connection, body: dict[str, Any]) -> None:
        email = normalize_email(str(body.get("email") or body.get("phone") or ""))
        password = str(body.get("password") or "")
        device_name = str(body.get("device_name") or "Device").strip()
        platform = str(body.get("platform") or "unknown").strip()

        if not is_valid_email(email):
            self.send_json(400, {"ok": False, "error": "invalid_email"})
            return
        user = db.execute("SELECT * FROM users WHERE email = ?", (email,)).fetchone()
        if user is None or not verify_password(password, user["password_hash"]):
            self.send_json(401, {"ok": False, "error": "invalid_credentials"})
            return
        if user["disabled"]:
            self.send_json(403, {"ok": False, "error": "user_disabled"})
            return
        self.send_json(200, create_session(db, user, device_name, platform, self.client_ip()))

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
            if not ALLOW_REGISTRATION or not is_email_allowed(email):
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
        user, _, err = authenticate_bearer(db, self.headers.get("Authorization"))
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
        user, _, err = authenticate_bearer(db, self.headers.get("Authorization"))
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
        user, _, err = authenticate_bearer(db, self.headers.get("Authorization"))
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
            self.send_json(200, sess)
            return
        resp: dict[str, Any] = {"ok": True, "status": status, "expires_in": remaining}
        if row["scanned_by_email"]:
            resp["phone_masked"] = mask_email(row["scanned_by_email"])
            resp["email_masked"] = resp["phone_masked"]
        self.send_json(200, resp)

    # --- Sessions & Logout ---
    def handle_sessions_revoke(self, db: sqlite3.Connection, body: dict[str, Any]) -> None:
        user, sess, err = authenticate_bearer(db, self.headers.get("Authorization"))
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
        _, sess, err = authenticate_bearer(db, self.headers.get("Authorization"))
        if not err and sess is not None:
            db.execute("UPDATE sessions SET revoked = 1 WHERE id = ?", (sess["id"],))
            db.commit()
        self.send_json(200, {"ok": True})

    # --- Per-User Single-File Cloud Sync (/v1/repo/<filename>) ---
    def _repo_path(self, path: str) -> tuple[Path | None, tuple[int, str] | None]:
        with _DB_LOCK:
            db = init_db()
            user, _, err = authenticate_bearer(db, self.headers.get("Authorization"))
        if err:
            return None, err
        assert user is not None
        filename = path[len("/v1/repo/") :].strip("/")
        if not SAFE_REPO_FILE_RE.match(filename):
            return None, (400, "invalid_filename")
        user_dir = REPO_DIR / user["id"]
        user_dir.mkdir(parents=True, exist_ok=True)
        return user_dir / filename, None

    def handle_repo_get(self, path: str) -> None:
        target, err = self._repo_path(path)
        if err:
            self.send_json(err[0], {"ok": False, "error": err[1]})
            return
        assert target is not None
        if not target.is_file():
            self.send_json(404, {"ok": False, "error": "not_found"})
            return
        self.send_bytes(200, target.read_bytes(), "application/json; charset=utf-8")

    def handle_repo_put(self, path: str) -> None:
        target, err = self._repo_path(path)
        if err:
            self.send_json(err[0], {"ok": False, "error": err[1]})
            return
        assert target is not None
        length = int(self.headers.get("Content-Length", "0") or "0")
        if length < 0 or length > MAX_REPO_BYTES:
            self.send_json(413, {"ok": False, "error": "payload_too_large"})
            return
        data = self.rfile.read(length) if length > 0 else b""
        tmp = target.with_suffix(".tmp")
        tmp.write_bytes(data)
        tmp.replace(target)
        self.send_bytes(204, b"")

    def handle_repo_delete(self, path: str) -> None:
        target, err = self._repo_path(path)
        if err:
            self.send_json(err[0], {"ok": False, "error": err[1]})
            return
        assert target is not None
        if target.is_file():
            target.unlink(missing_ok=True)
        self.send_bytes(204, b"")


def main() -> None:
    init_db()
    srv = ThreadingHTTPServer((HOST, PORT), AuthHandler)
    log.info(
        "AirHand Email Auth Server listening on http://%s:%d (data=%s, registration=%s, whitelist=%d)",
        HOST,
        PORT,
        DATA_DIR,
        ALLOW_REGISTRATION,
        len(ALLOWED_EMAILS),
    )
    try:
        srv.serve_forever()
    except KeyboardInterrupt:
        log.info("shutting down")
        srv.server_close()


if __name__ == "__main__":
    main()
