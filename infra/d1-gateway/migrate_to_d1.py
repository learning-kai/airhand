#!/usr/bin/env python3
"""One-shot idempotent migration from local SQLite (auth.db + repo/ + airhand.db) to Cloudflare D1 via airhand-d1-gateway.

Usage:
    D1_GATEWAY_URL=https://airhand-db.skyhold.cloud \
    D1_GATEWAY_TOKEN=<token> \
    python3 infra/d1-gateway/migrate_to_d1.py \
        --auth-db /path/to/auth.db \
        --repo-dir /path/to/data/repo \
        --codes-db /path/to/airhand.db \
        [--dry-run]
"""

from __future__ import annotations

import argparse
import base64
import json
import os
import sqlite3
import sys
import urllib.error
import urllib.request
from pathlib import Path
from typing import Any

AUTH_TABLES = [
    "users",
    "sessions",
    "email_otps",
    "qr_logins",
    "allowlist",
    "ip_blacklist",
    "settings",
    "admins",
    "admin_sessions",
    "audit_logs",
    "telemetry_hourly",
    "telemetry_events",
    "relay_nodes",
]


def encode_param(v: Any) -> Any:
    if isinstance(v, (bytes, bytearray, memoryview)):
        return {"$blob": base64.b64encode(bytes(v)).decode("ascii")}
    return v


def post_batch(gateway_url: str, token: str, stmts: list[dict[str, Any]]) -> list[dict[str, Any]]:
    url = gateway_url.rstrip("/") + "/sql"
    data = json.dumps({"statements": stmts}).encode("utf-8")
    req = urllib.request.Request(
        url,
        data=data,
        method="POST",
        headers={
            "Authorization": f"Bearer {token}",
            "Content-Type": "application/json",
            "User-Agent": "airhand-d1-migrator/1.0",
        },
    )
    try:
        with urllib.request.urlopen(req, timeout=30) as resp:
            body = json.loads(resp.read().decode("utf-8"))
    except urllib.error.HTTPError as e:
        detail = e.read().decode("utf-8", errors="replace")
        raise RuntimeError(f"D1 gateway HTTP {e.code}: {detail}") from e
    if not body.get("ok"):
        raise RuntimeError(f"D1 gateway error: {body}")
    return body.get("results") or []


def chunked_push(gateway_url: str, token: str, stmts: list[dict[str, Any]], dry_run: bool, label: str) -> None:
    if not stmts:
        print(f"  [{label}] 0 statements (skipped)")
        return
    if dry_run:
        print(f"  [{label}] DRY-RUN: would execute {len(stmts)} statements")
        return
    chunk_size = 100
    for i in range(0, len(stmts), chunk_size):
        chunk = stmts[i : i + chunk_size]
        post_batch(gateway_url, token, chunk)
    print(f"  [{label}] migrated {len(stmts)} rows")


def migrate_auth_db(auth_db_path: Path, gateway_url: str, token: str, dry_run: bool) -> dict[str, int]:
    conn = sqlite3.connect(str(auth_db_path))
    conn.row_factory = sqlite3.Row
    existing_tables = {
        r[0] for r in conn.execute("SELECT name FROM sqlite_master WHERE type='table'").fetchall()
    }
    counts: dict[str, int] = {}
    for table in AUTH_TABLES:
        if table not in existing_tables:
            continue
        rows = conn.execute(f"SELECT * FROM {table}").fetchall()
        counts[table] = len(rows)
        if not rows:
            print(f"  [auth:{table}] 0 rows")
            continue
        cols = list(rows[0].keys())
        placeholders = ",".join("?" for _ in cols)
        col_list = ",".join(cols)
        sql = f"INSERT OR REPLACE INTO {table} ({col_list}) VALUES ({placeholders})"
        stmts = [{"sql": sql, "params": [encode_param(r[c]) for c in cols]} for r in rows]
        chunked_push(gateway_url, token, stmts, dry_run, f"auth:{table}")
    conn.close()
    return counts


def migrate_repo_dir(repo_dir: Path, gateway_url: str, token: str, dry_run: bool) -> int:
    if not repo_dir.exists():
        print(f"  [repo_files] directory not found: {repo_dir} (skipped)")
        return 0
    stmts: list[dict[str, Any]] = []
    for user_dir in sorted(repo_dir.iterdir()):
        if not user_dir.is_dir():
            continue
        user_id = user_dir.name
        for f in sorted(user_dir.iterdir()):
            if not f.is_file():
                continue
            content = f.read_text(encoding="utf-8")
            updated_at = int(f.stat().st_mtime * 1000)
            stmts.append(
                {
                    "sql": (
                        "INSERT INTO repo_files (user_id, filename, content, updated_at) VALUES (?, ?, ?, ?) "
                        "ON CONFLICT(user_id, filename) DO UPDATE SET content=excluded.content, updated_at=excluded.updated_at"
                    ),
                    "params": [user_id, f.name, content, updated_at],
                }
            )
    chunked_push(gateway_url, token, stmts, dry_run, "repo_files")
    return len(stmts)


def migrate_codes_db(codes_db_path: Path, gateway_url: str, token: str, dry_run: bool) -> dict[str, int]:
    conn = sqlite3.connect(str(codes_db_path))
    conn.row_factory = sqlite3.Row
    counts: dict[str, int] = {}

    # 1. server_key (BLOB 32 bytes -> 64 hex chars in code_meta)
    row = conn.execute("SELECT value FROM meta WHERE key = 'server_key'").fetchone()
    if row is not None and row["value"] is not None:
        raw_val = row["value"]
        key_hex = bytes(raw_val).hex() if isinstance(raw_val, (bytes, bytearray, memoryview)) else str(raw_val).strip()
        if len(key_hex) != 64:
            raise RuntimeError(f"unexpected server_key length ({len(key_hex)} hex chars)")
        chunked_push(
            gateway_url,
            token,
            [
                {
                    "sql": "INSERT OR REPLACE INTO code_meta (key, value) VALUES ('server_key', ?)",
                    "params": [key_hex],
                }
            ],
            dry_run,
            "code_meta:server_key",
        )
        counts["server_key"] = 1

    # 2. fixed_codes (BLOB secret_hash/prev_hash -> hex strings in D1)
    fixed_rows = conn.execute("SELECT code, secret_hash, prev_hash, last_seen FROM fixed_codes").fetchall()
    counts["fixed_codes"] = len(fixed_rows)
    fixed_stmts = []
    for r in fixed_rows:
        sh = bytes(r["secret_hash"]).hex() if isinstance(r["secret_hash"], (bytes, bytearray, memoryview)) else str(r["secret_hash"])
        ph_raw = r["prev_hash"]
        ph = (
            bytes(ph_raw).hex()
            if isinstance(ph_raw, (bytes, bytearray, memoryview))
            else (str(ph_raw) if ph_raw is not None else None)
        )
        fixed_stmts.append(
            {
                "sql": (
                    "INSERT INTO fixed_codes (code, secret_hash, prev_hash, last_seen) VALUES (?, ?, ?, ?) "
                    "ON CONFLICT(code) DO UPDATE SET secret_hash=excluded.secret_hash, "
                    "prev_hash=excluded.prev_hash, last_seen=excluded.last_seen"
                ),
                "params": [int(r["code"]), sh, ph, int(r["last_seen"])],
            }
        )
    chunked_push(gateway_url, token, fixed_stmts, dry_run, "fixed_codes")

    # 3. retired_codes
    retired_rows = conn.execute("SELECT code, retired_at FROM retired_codes").fetchall()
    counts["retired_codes"] = len(retired_rows)
    retired_stmts = [
        {
            "sql": (
                "INSERT INTO retired_codes (code, retired_at) VALUES (?, ?) "
                "ON CONFLICT(code) DO UPDATE SET retired_at=excluded.retired_at"
            ),
            "params": [int(r["code"]), int(r["retired_at"])],
        }
        for r in retired_rows
    ]
    chunked_push(gateway_url, token, retired_stmts, dry_run, "retired_codes")
    conn.close()
    return counts


def main() -> int:
    ap = argparse.ArgumentParser(description="Migrate AirHand local SQLite data to Cloudflare D1")
    ap.add_argument("--auth-db", type=Path, help="Path to local auth.db")
    ap.add_argument("--repo-dir", type=Path, help="Path to local data/repo directory")
    ap.add_argument("--codes-db", type=Path, help="Path to local airhand.db (control codes)")
    ap.add_argument("--dry-run", action="store_true", help="Inspect local data without writing to D1")
    args = ap.parse_args()

    gateway_url = (os.environ.get("D1_GATEWAY_URL") or "").strip()
    token = (os.environ.get("D1_GATEWAY_TOKEN") or "").strip()
    if not args.dry_run and (not gateway_url or not token):
        print("ERROR: D1_GATEWAY_URL and D1_GATEWAY_TOKEN env vars are required", file=sys.stderr)
        return 2

    print("Starting AirHand -> Cloudflare D1 migration...")
    if args.auth_db:
        migrate_auth_db(args.auth_db, gateway_url, token, args.dry_run)
    if args.repo_dir:
        migrate_repo_dir(args.repo_dir, gateway_url, token, args.dry_run)
    if args.codes_db:
        migrate_codes_db(args.codes_db, gateway_url, token, args.dry_run)
    print("Done.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
