#!/usr/bin/env python3
"""Integrate scoped room tickets with the existing ScanDrop WebSocket service."""
import argparse
import hashlib
import hmac
import os
from pathlib import Path
import shutil
import sqlite3
import subprocess
import tempfile


def integrate(source):
    if "from './scandrop-access.mjs'" in source:
        return source
    old_upgrade = '    wss.emit("connection", ws, request, url, roomId);'
    old_message = '  ws.on("message", (data, isBinary) => {\n    ws._isAlive = true;'
    old_import = 'import { WebSocketServer } from "ws";'
    edits = [
        (old_import, old_import + "\nimport { admitRoom, canForward } from './scandrop-access.mjs';"),
        (old_upgrade, '    admitRoom(ws, roomId, roomTicketKey, () => wss.emit("connection", ws, request, url, roomId));'),
        ('const PUBLIC_DIR =', 'const roomTicketKey = fs.readFileSync(path.join(__dirname, "room-signing.key"));\nconst PUBLIC_DIR ='),
        (old_message, old_message + '\n    if (!canForward(ws, data, isBinary)) { ws.close(1008, "Direct transfer required"); return; }'),
    ]
    for old, new in edits:
        if source.count(old) != 1:
            raise ValueError("Unsupported ScanDrop service integration point")
        source = source.replace(old, new, 1)
    return source


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--service-root", required=True, type=Path)
    parser.add_argument("--broker-db", required=True, type=Path)
    parser.add_argument("--access-module", type=Path, default=Path(__file__).with_name("scandrop-access.mjs"))
    parser.add_argument("--service-uid", type=int, required=True)
    parser.add_argument("--apply", action="store_true")
    parser.add_argument("--backup-dir", type=Path)
    args = parser.parse_args()
    root = args.service_root.resolve()
    entry = root / 'server.mjs'
    with sqlite3.connect(args.broker_db.resolve().as_uri() + '?mode=ro', uri=True) as db:
        row = db.execute("SELECT value FROM meta WHERE key='server_key'").fetchone()
    if not row or not isinstance(row[0], bytes) or len(row[0]) != 32:
        raise ValueError("Broker identity unavailable")
    scoped_key = hmac.new(row[0], b'yunshu scandrop ticket signing v1\0', hashlib.sha256).digest()
    candidate = integrate(entry.read_text(encoding='utf-8'))
    module = args.access_module.read_bytes()
    with tempfile.TemporaryDirectory(prefix='scandrop-check-') as check:
        check = Path(check)
        (check / 'server.mjs').write_text(candidate, encoding='utf-8')
        (check / 'scandrop-access.mjs').write_bytes(module)
        for path in check.glob('*.mjs'):
            subprocess.check_call(['node', '--check', str(path)])
    if not args.apply:
        print('Validated room authorization integration')
        return
    if args.backup_dir is None:
        raise ValueError('--backup-dir is required')
    args.backup_dir.mkdir(mode=0o700, parents=True, exist_ok=False)
    for name in ('server.mjs', 'scandrop-access.mjs', 'room-signing.key'):
        if (root / name).exists():
            shutil.copy2(str(root / name), str(args.backup_dir / name))
    for name, content, mode, uid in (
        ('scandrop-access.mjs', module, 0o644, entry.stat().st_uid),
        ('room-signing.key', scoped_key, 0o400, args.service_uid),
        ('server.mjs', candidate.encode(), entry.stat().st_mode & 0o777, entry.stat().st_uid),
    ):
        with tempfile.NamedTemporaryFile(dir=str(root), delete=False) as f:
            f.write(content)
            os.fchmod(f.fileno(), mode)
            os.fchown(f.fileno(), uid, entry.stat().st_gid)
            temp = Path(f.name)
        temp.replace(root / name)
    print('Installed room authorization integration with rollback copies')


if __name__ == '__main__':
    main()
