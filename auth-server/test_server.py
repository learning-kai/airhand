"""Regression tests for auth-server/server.py do_POST initialization, IP blacklist, and maintenance mode."""

from __future__ import annotations

import http.client
import importlib.util
import json
import os
import tempfile
import threading
import time
import unittest
from pathlib import Path


def _load_server_module(data_dir: str):
    os.environ["AUTH_DATA_DIR"] = data_dir
    os.environ["ALLOW_REGISTRATION"] = "true"
    os.environ["TRUSTED_PROXIES"] = "127.0.0.1"
    spec = importlib.util.spec_from_file_location(
        "airhand_auth_server_under_test",
        str(Path(__file__).with_name("server.py")),
    )
    assert spec is not None and spec.loader is not None
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


class AuthServerPostRegressionTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls._tmpdir = tempfile.TemporaryDirectory(prefix="airhand-auth-test-")
        cls.mod = _load_server_module(cls._tmpdir.name)
        cls.mod.init_db()
        cls.httpd = cls.mod.HardenedThreadingHTTPServer(("127.0.0.1", 0), cls.mod.AuthHandler)
        cls.port = cls.httpd.server_address[1]
        cls._thread = threading.Thread(target=cls.httpd.serve_forever, daemon=True)
        cls._thread.start()

    @classmethod
    def tearDownClass(cls) -> None:
        cls.httpd.shutdown()
        cls.httpd.server_close()
        if getattr(cls.mod, "_DB", None) is not None:
            cls.mod._DB.close()
            cls.mod._DB = None
        cls._tmpdir.cleanup()

    def setUp(self) -> None:
        with self.mod._DB_LOCK:
            db = self.mod.init_db()
            db.execute("DELETE FROM ip_blacklist")
            db.execute("DELETE FROM settings WHERE key = 'maintenance_mode'")
            db.commit()

    def _post(
        self,
        path: str,
        payload: dict,
        *,
        headers: dict[str, str] | None = None,
    ) -> tuple[int, dict]:
        conn = http.client.HTTPConnection("127.0.0.1", self.port, timeout=5)
        req_headers = {"Content-Type": "application/json"}
        if headers:
            req_headers.update(headers)
        conn.request("POST", path, body=json.dumps(payload), headers=req_headers)
        resp = conn.getresponse()
        raw = resp.read().decode("utf-8")
        conn.close()
        return resp.status, json.loads(raw)

    def test_all_auth_post_routes_initialize_db_and_never_crash(self) -> None:
        """Previously do_POST called is_ip_blocked(db, ...) before db = init_db(), crashing non-password routes."""
        routes_and_expected = [
            ("/v1/auth/password/login", {"email": "nobody@example.com", "password": "Password123!"}, {401}),
            ("/v1/auth/email/send", {"email": "user1@example.com"}, {200}),
            ("/v1/auth/email/verify", {"email": "user1@example.com", "code": "000000"}, {400, 401}),
            ("/v1/auth/password/reset", {"email": "user1@example.com", "code": "000000", "password": "Password123!"}, {400, 401}),
            ("/v1/auth/password/set", {"password": "Password123!"}, {401}),
            ("/v1/auth/qr/create", {"device_name": "Desktop", "platform": "macos"}, {200}),
            ("/v1/auth/qr/scan", {"token": "nonexistent"}, {401}),
            ("/v1/auth/qr/confirm", {"token": "nonexistent"}, {401}),
            ("/v1/auth/sessions/revoke", {"session_id": "none"}, {401}),
            ("/v1/auth/logout", {}, {200}),
        ]
        for path, body, expected_statuses in routes_and_expected:
            with self.subTest(path=path):
                status, data = self._post(path, body, headers={"X-Forwarded-For": "198.51.100.10"})
                self.assertIn(status, expected_statuses, f"{path} returned {status}: {data}")

    def test_ip_blacklist_enforced_consistently_on_all_auth_routes(self) -> None:
        blocked_ip = "203.0.113.99"
        with self.mod._DB_LOCK:
            db = self.mod.init_db()
            db.execute(
                "INSERT INTO ip_blacklist (ip, reason, created_at) VALUES (?, ?, ?)",
                (blocked_ip, "test block", int(time.time())),
            )
            db.commit()

        auth_routes = [
            ("/v1/auth/password/login", {"email": "nobody@example.com", "password": "Password123!"}),
            ("/v1/auth/email/send", {"email": "user2@example.com"}),
            ("/v1/auth/email/verify", {"email": "user2@example.com", "code": "123456"}),
            ("/v1/auth/password/reset", {"email": "user2@example.com", "code": "123456", "password": "Password123!"}),
            ("/v1/auth/password/set", {"password": "Password123!"}),
            ("/v1/auth/qr/create", {"device_name": "Desktop", "platform": "windows"}),
            ("/v1/auth/qr/scan", {"token": "abc"}),
            ("/v1/auth/qr/confirm", {"token": "abc"}),
            ("/v1/auth/sessions/revoke", {"session_id": "abc"}),
            ("/v1/auth/logout", {}),
        ]
        for path, body in auth_routes:
            with self.subTest(path=path):
                status, data = self._post(path, body, headers={"X-Forwarded-For": blocked_ip})
                self.assertEqual(status, 403, f"{path} should be 403 when IP blocked, got {status}: {data}")
                self.assertEqual(data.get("error"), "ip_blocked")

    def test_maintenance_mode_blocks_login_routes_but_allows_logout(self) -> None:
        with self.mod._DB_LOCK:
            db = self.mod.init_db()
            db.execute(
                "INSERT OR REPLACE INTO settings (key, value) VALUES ('maintenance_mode', 'true')"
            )
            db.commit()

        blocked_in_maintenance = [
            ("/v1/auth/password/login", {"email": "user@example.com", "password": "Password123!"}),
            ("/v1/auth/email/send", {"email": "user@example.com"}),
            ("/v1/auth/email/verify", {"email": "user@example.com", "code": "123456"}),
            ("/v1/auth/password/reset", {"email": "user@example.com", "code": "123456", "password": "Password123!"}),
            ("/v1/auth/qr/create", {"device_name": "Desktop", "platform": "linux"}),
        ]
        for path, body in blocked_in_maintenance:
            with self.subTest(path=path):
                status, data = self._post(path, body, headers={"X-Forwarded-For": "198.51.100.20"})
                self.assertEqual(status, 503, f"{path} should be 503 in maintenance mode, got {status}: {data}")
                self.assertEqual(data.get("error"), "maintenance_mode")

        # Logout and session revoke remain reachable during maintenance
        status, data = self._post("/v1/auth/logout", {}, headers={"X-Forwarded-For": "198.51.100.20"})
        self.assertEqual(status, 200, f"/v1/auth/logout should not be blocked by maintenance mode: {data}")


class RelayFabricTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls._tmpdir = tempfile.TemporaryDirectory(prefix="airhand-fabric-test-")
        os.environ["ADMIN_TOKEN"] = "test-admin-secret-token"
        os.environ["TELEMETRY_TOKEN"] = "test-telemetry-secret-token"
        cls.mod = _load_server_module(cls._tmpdir.name)
        cls.mod.init_db()
        cls.httpd = cls.mod.HardenedThreadingHTTPServer(("127.0.0.1", 0), cls.mod.AuthHandler)
        cls.port = cls.httpd.server_address[1]
        cls._thread = threading.Thread(target=cls.httpd.serve_forever, daemon=True)
        cls._thread.start()

    @classmethod
    def tearDownClass(cls) -> None:
        cls.httpd.shutdown()
        cls.httpd.server_close()
        if getattr(cls.mod, "_DB", None) is not None:
            cls.mod._DB.close()
            cls.mod._DB = None
        cls._tmpdir.cleanup()
        os.environ.pop("ADMIN_TOKEN", None)
        os.environ.pop("TELEMETRY_TOKEN", None)

    def _req(self, method: str, path: str, payload: dict | None = None, headers: dict[str, str] | None = None) -> tuple[int, dict]:
        conn = http.client.HTTPConnection("127.0.0.1", self.port, timeout=5)
        req_headers = {"Content-Type": "application/json"}
        if headers:
            req_headers.update(headers)
        body = json.dumps(payload) if payload is not None else None
        conn.request(method, path, body=body, headers=req_headers)
        resp = conn.getresponse()
        raw = resp.read().decode("utf-8")
        conn.close()
        return resp.status, json.loads(raw)

    def test_multi_relay_directory_telemetry_and_graceful_drain_propagation(self) -> None:
        admin_hdr = {"Authorization": "Bearer test-admin-secret-token"}
        tel_hdr = {"X-Telemetry-Token": "test-telemetry-secret-token"}
        fp_sh = "10" * 32
        fp_tok = "20" * 32

        # 1. Admin upserts two relay nodes (hybrid coordinator + stateless edge with backbone)
        st, d1 = self._req(
            "POST",
            "/v1/admin/relays/upsert",
            {
                "id": 10,
                "name": "Shanghai-Hybrid",
                "region": "cn-sh",
                "addrs": ["203.0.113.10:4433", "[2001:db8::10]:4433"],
                "cert_fp": fp_sh,
                "bandwidth_cap_mbps": 500,
                "mode": "hybrid",
                "supports_tcp443": True,
                "supports_backbone": True,
            },
            headers=admin_hdr,
        )
        self.assertEqual(st, 200, d1)
        st, d2 = self._req(
            "POST",
            "/v1/admin/relays/upsert",
            {
                "id": 20,
                "name": "Tokyo-Edge",
                "region": "jp-tok",
                "addrs": ["198.51.100.20:4433"],
                "cert_fp": fp_tok,
                "bandwidth_cap_mbps": 1000,
                "mode": "relay",
                "supports_tcp443": True,
                "supports_backbone": True,
            },
            headers=admin_hdr,
        )
        self.assertEqual(st, 200, d2)
        self.assertEqual(len(d2["relays"]), 2)
        self.assertEqual(len(d2["coordinators"]), 1)
        self.assertEqual(d2["coordinators"][0]["id"], 10)

        # 2. Telemetry reports from node 10 carrying backbone edge to node 20
        st, rep = self._req(
            "POST",
            "/v1/telemetry/report",
            {
                "relay_id": 10,
                "relay_addr": "203.0.113.10:4433",
                "mode": "hybrid",
                "load_pct_x100": 2400,
                "cpu_pct_x100": 900,
                "sessions_active": 3,
                "hosts_online": 2,
                "backbone_edges": [
                    {
                        "from_relay": 10,
                        "to_relay": 20,
                        "rtt_ms_x10": 260,
                        "jitter_ms_x10": 12,
                        "loss_pct_x100": 0,
                        "load_pct_x100": 400,
                    }
                ],
                "hosts": [],
                "sessions": [],
            },
            headers=tel_hdr,
        )
        self.assertEqual(st, 200, rep)
        self.assertFalse(rep["draining"])
        self.assertEqual(len(rep["backbone"]), 1)
        self.assertEqual(rep["backbone"][0]["to_relay"], 20)

        # 3. GET /v1/relays exposes live pool + backbone matrix
        st, pool = self._req("GET", "/v1/relays", headers=tel_hdr)
        self.assertEqual(st, 200, pool)
        sh_node = next(r for r in pool["relays"] if r["id"] == 10)
        self.assertTrue(sh_node["online"])
        self.assertEqual(sh_node["load_pct_x100"], 2400)
        self.assertEqual(len(pool["backbone"]), 1)

        # 4. Admin triggers one-click graceful drain on node 10 -> next telemetry report immediately receives draining=True
        st, drained = self._req("POST", "/v1/admin/relays/drain", {"id": 10, "draining": True}, headers=admin_hdr)
        self.assertEqual(st, 200, drained)
        self.assertTrue(drained["draining"])

        st, rep2 = self._req(
            "POST",
            "/v1/telemetry/report",
            {"relay_id": 10, "relay_addr": "203.0.113.10:4433", "hosts": [], "sessions": []},
            headers=tel_hdr,
        )
        self.assertEqual(st, 200, rep2)
        self.assertTrue(rep2["draining"], "draining flag must propagate back to node on telemetry report")

        # 5. Admin telemetry includes relays + backbone + coordinators alongside legacy keys
        st, adm_tel = self._req("GET", "/v1/admin/telemetry", headers=admin_hdr)
        self.assertEqual(st, 200, adm_tel)
        self.assertIn("relays", adm_tel)
        self.assertIn("backbone", adm_tel)
        self.assertIn("coordinators", adm_tel)
        self.assertEqual(len(adm_tel["relays"]), 2)

        # 6. Admin deletes node 20 cleanly
        st, deleted = self._req("POST", "/v1/admin/relays/delete", {"id": 20}, headers=admin_hdr)
        self.assertEqual(st, 200, deleted)
        self.assertEqual(len(deleted["relays"]), 1)

    def test_multinode_telemetry_fusion_and_noc_remote_commands(self) -> None:
        admin_hdr = {"Authorization": "Bearer test-admin-secret-token"}
        tel_hdr = {"X-Telemetry-Token": "test-telemetry-secret-token"}
        fp_coord = "aa" * 32
        fp_edge = "bb" * 32
        coord_pk = "cc" * 32

        # Register coordinator #10 and edge #20 (leave edge cert_fp blank to test auto-fill)
        st, _ = self._req(
            "POST",
            "/v1/admin/relays/upsert",
            {
                "id": 10,
                "name": "SH-Coord",
                "region": "cn-sh",
                "addrs": ["203.0.113.10:4433"],
                "cert_fp": fp_coord,
                "mode": "hybrid",
                "supports_backbone": True,
            },
            headers=admin_hdr,
        )
        self.assertEqual(st, 200)
        st, _ = self._req(
            "POST",
            "/v1/admin/relays/upsert",
            {
                "id": 20,
                "name": "TOK-Edge",
                "region": "jp-tok",
                "addrs": ["198.51.100.20:4433"],
                "cert_fp": "",
                "mode": "relay",
                "supports_backbone": True,
            },
            headers=admin_hdr,
        )
        self.assertEqual(st, 200)

        # Coordinator #10 reports host #7777 and a two-hop session #501 routed #10 <-> #20
        st, _ = self._req(
            "POST",
            "/v1/telemetry/report",
            {
                "relay_id": 10,
                "mode": "hybrid",
                "relay_addr": "203.0.113.10:4433",
                "server_name": "SH-Coord",
                "cert_fp": fp_coord,
                "ticket_pubkey_hex": coord_pk,
                "hosts_online": 1,
                "sessions_active": 1,
                "total_ctrl_bytes": 4096,
                "hosts": [
                    {"code": 7777, "name": "Studio-PC", "os": "windows", "ip": "198.51.100.77", "rtt_ms": 12, "uptime_sec": 600, "active_sessions": 1, "ready": True}
                ],
                "sessions": [
                    {
                        "session_id": 501,
                        "host_code": 7777,
                        "host_name": "Studio-PC",
                        "host_os": "windows",
                        "host_ip": "198.51.100.77",
                        "ctrl_name": "MacBook",
                        "ctrl_os": "macos",
                        "ctrl_ip": "198.51.100.88",
                        "started": True,
                        "duration_sec": 120,
                        "host_rtt_ms": 12,
                        "ctrl_rtt_ms": 18,
                        "ctrl_bytes": 4096,
                        "host_relay_id": 20,
                        "ctrl_relay_id": 10,
                        "relay_epoch": 2,
                        "route_kind": "two_hop",
                    }
                ],
            },
            headers=tel_hdr,
        )
        self.assertEqual(st, 200)

        # Stateless Edge #20 reports empty hosts/sessions but carries 5 MB video on edge_sessions #501
        st, _ = self._req(
            "POST",
            "/v1/telemetry/report",
            {
                "relay_id": 20,
                "mode": "relay",
                "relay_addr": "198.51.100.20:4433",
                "server_name": "TOK-Edge",
                "cert_fp": fp_edge,
                "total_video_bytes": 5_000_000,
                "hosts": [],
                "sessions": [],
                "edge_sessions": [
                    {
                        "session_id": 501,
                        "relay_epoch": 2,
                        "peer_relay_id": 10,
                        "host_rtt_ms": 9,
                        "ctrl_rtt_ms": 21,
                        "video_bytes": 5_000_000,
                        "file_bytes": 0,
                        "audio_bytes": 12_000,
                        "ctrl_bytes": 0,
                    }
                ],
            },
            headers=tel_hdr,
        )
        self.assertEqual(st, 200)

        # Admin telemetry must preserve Coordinator hosts/sessions, merge Edge #20 bytes, auto-fill cert_fp & expose pubkey
        st, adm = self._req("GET", "/v1/admin/telemetry", headers=admin_hdr)
        self.assertEqual(st, 200, adm)
        self.assertEqual(adm["coordinator_pubkey_hex"], coord_pk)
        self.assertEqual(len(adm["hosts"]), 1)
        self.assertEqual(adm["hosts"][0]["code"], 7777)
        self.assertEqual(len(adm["sessions"]), 1)
        s501 = adm["sessions"][0]
        self.assertEqual(s501["mode"], "relay")
        self.assertEqual(s501["route_kind"], "two_hop")
        self.assertEqual(s501["host_relay_id"], 20)
        self.assertEqual(s501["ctrl_relay_id"], 10)
        self.assertEqual(s501["video_bytes"], 5_000_000)
        self.assertEqual(s501["audio_bytes"], 12_000)
        edge_node = next(r for r in adm["relays"] if r["id"] == 20)
        self.assertEqual(edge_node["cert_fp"], fp_edge, "missing cert_fp must auto-fill on first edge report")

        # Exercise all 6 new NOC admin permission endpoints
        st, r_mig = self._req("POST", "/v1/admin/noc/session/migrate", {"session_id": 501, "target_relay_id": 20, "target_ctrl_relay_id": 10}, headers=admin_hdr)
        self.assertEqual(st, 200, r_mig)
        mig_id = r_mig["command"]["id"]

        st, r_fl = self._req("POST", "/v1/admin/noc/file_limit", {"relay_id": 20, "max_file_bytes": 52428800}, headers=admin_hdr)
        self.assertEqual(st, 200, r_fl)
        fl_id = r_fl["command"]["id"]

        st, r_bc = self._req("POST", "/v1/admin/noc/broadcast_dir", {}, headers=admin_hdr)
        self.assertEqual(st, 200, r_bc)
        bc_id = r_bc["command"]["id"]

        st, r_kick = self._req("POST", "/v1/admin/noc/host/kick", {"code": 7777, "ip": "198.51.100.77", "ban_ip": True}, headers=admin_hdr)
        self.assertEqual(st, 200, r_kick)
        kick_id = r_kick["command"]["id"]

        st, r_kill = self._req("POST", "/v1/admin/noc/session/kill", {"session_id": 501}, headers=admin_hdr)
        self.assertEqual(st, 200, r_kill)
        kill_id = r_kill["command"]["id"]

        st, r_da = self._req("POST", "/v1/admin/relays/drain_all", {"draining": True}, headers=admin_hdr)
        self.assertEqual(st, 200, r_da)

        # Edge #20 receives draining=True, blocked_ips containing banned host IP, exact file_limit cmd, and any kill_session cmd (NOT coordinator-only cmds)
        st, rep_e = self._req("POST", "/v1/telemetry/report", {"relay_id": 20, "mode": "relay", "relay_addr": "198.51.100.20:4433"}, headers=tel_hdr)
        self.assertEqual(st, 200, rep_e)
        self.assertTrue(rep_e["draining"])
        self.assertIn("198.51.100.77", rep_e["blocked_ips"])
        edge_cmd_ids = {c["id"] for c in rep_e["commands"]}
        self.assertIn(fl_id, edge_cmd_ids)
        self.assertIn(kill_id, edge_cmd_ids)
        self.assertNotIn(mig_id, edge_cmd_ids)
        self.assertNotIn(kick_id, edge_cmd_ids)

        # Coordinator #10 receives coordinator-targeted cmds + any kill_session, NOT edge-exact fl_id
        st, rep_c = self._req("POST", "/v1/telemetry/report", {"relay_id": 10, "mode": "hybrid", "relay_addr": "203.0.113.10:4433"}, headers=tel_hdr)
        self.assertEqual(st, 200, rep_c)
        coord_cmd_ids = {c["id"] for c in rep_c["commands"]}
        self.assertIn(mig_id, coord_cmd_ids)
        self.assertIn(bc_id, coord_cmd_ids)
        self.assertIn(kick_id, coord_cmd_ids)
        self.assertIn(kill_id, coord_cmd_ids)
        self.assertNotIn(fl_id, coord_cmd_ids)

        # Coordinator #10 acks commands -> next poll must NOT redeliver them, and /v1/admin/telemetry shows acked_by
        st, rep_c2 = self._req(
            "POST",
            "/v1/telemetry/report",
            {
                "relay_id": 10,
                "mode": "hybrid",
                "relay_addr": "203.0.113.10:4433",
                "command_acks": [
                    {"id": mig_id, "result": "migrated->#20"},
                    {"id": bc_id, "result": "broadcasted"},
                    {"id": kick_id, "result": "kicked"},
                    {"id": kill_id, "result": "killed"},
                ],
            },
            headers=tel_hdr,
        )
        self.assertEqual(st, 200, rep_c2)
        self.assertEqual(rep_c2["commands"], [])

        st, adm2 = self._req("GET", "/v1/admin/telemetry", headers=admin_hdr)
        self.assertEqual(st, 200, adm2)
        mig_entry = next(c for c in adm2["commands"] if c["id"] == mig_id)
        self.assertEqual(mig_entry["acked_by"].get("10") or mig_entry["acked_by"].get(10), "migrated->#20")

        # Verify /admin console HTML serves cleanly with multi-server topology & NOC remote controls
        conn = http.client.HTTPConnection("127.0.0.1", self.port, timeout=5)
        conn.request("GET", "/admin")
        resp = conn.getresponse()
        html = resp.read().decode("utf-8")
        conn.close()
        self.assertEqual(resp.status, 200)
        for marker in ("layer-backbone", "layer-relays", "openAddServerModal", "nocForceMigrate", "nocKillSession", "nocKickHost"):
            self.assertIn(marker, html)


    def test_v1_me_returns_rotating_pairing_lease(self) -> None:
        """GET /v1/me must include a valid pairing_lease matching account_pairing.rs constraints."""
        # Create a user and session directly in the test DB
        with self.mod._DB_LOCK:
            db = self.mod.init_db()
            now_m = self.mod.now_ms()
            user_id = "usr_lease_test_1"
            db.execute(
                "INSERT OR REPLACE INTO users (id, email, password_hash, created_at, disabled) VALUES (?, ?, ?, ?, 0)",
                (user_id, "lease@example.com", "", now_m),
            )
            db.commit()
            user_row = db.execute("SELECT * FROM users WHERE id = ?", (user_id,)).fetchone()
            sess = self.mod.create_session(db, user_row, "TestPad", "android", "127.0.0.1")
            token = sess["access_token"]

        conn = http.client.HTTPConnection("127.0.0.1", self.port, timeout=5)
        conn.request("GET", "/v1/me", headers={"Authorization": f"Bearer {token}", "X-Yunshu-Pairing": "1"})
        resp = conn.getresponse()
        body = json.loads(resp.read().decode("utf-8"))
        conn.close()

        self.assertEqual(resp.status, 200, body)
        lease = body.get("pairing_lease")
        self.assertIsInstance(lease, dict, f"missing pairing_lease in /v1/me: {body}")
        self.assertEqual(lease["account_id"], user_id)
        for field in ("current", "previous"):
            val = lease[field]
            self.assertIsInstance(val, str)
            self.assertEqual(len(val), 64)
            bytes.fromhex(val)  # valid hex
        self.assertNotEqual(lease["current"], lease["previous"])
        now_ms = int(time.time() * 1000)
        ttl_ms = lease["expires_at"] - now_ms
        self.assertGreater(ttl_ms, 0)
        self.assertLessEqual(ttl_ms, 150_000)

        # Verify slot rotation: next slot's previous == current slot's current
        with self.mod._DB_LOCK:
            db = self.mod.init_db()
            t0 = 1_700_000_000_000
            l0 = self.mod.build_account_pairing_lease(db, user_id, now_ms=t0)
            l1 = self.mod.build_account_pairing_lease(db, user_id, now_ms=t0 + self.mod.PAIRING_LEASE_SLOT_MS)
            self.assertEqual(l1["previous"], l0["current"])
            self.assertNotEqual(l1["current"], l0["current"])




class D1GatewayAndFailoverTests(unittest.TestCase):
    """End-to-end tests for D1Connection dual-URL failover, DB-backed repo_files, internal codes sync, and /v1/me URL lists."""

    @classmethod
    def setUpClass(cls) -> None:
        import base64
        import sqlite3
        from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

        cls._mem_db = sqlite3.connect(":memory:", check_same_thread=False)
        cls._mem_db.row_factory = sqlite3.Row
        cls._mem_lock = threading.Lock()
        cls._d1_token = "test-d1-gateway-secret-token"
        cls._fail_hits = 0
        cls._ok_hits = 0

        class FailingGatewayHandler(BaseHTTPRequestHandler):
            def log_message(self, fmt, *args):
                return

            def do_POST(self):
                cls._fail_hits += 1
                self.send_response(503)
                self.send_header("Content-Type", "application/json")
                self.end_headers()
                self.wfile.write(b'{"ok": false, "error": "simulated_edge_outage"}')

        class MockD1GatewayHandler(BaseHTTPRequestHandler):
            def log_message(self, fmt, *args):
                return

            def _send(self, code: int, obj: dict) -> None:
                raw = json.dumps(obj).encode("utf-8")
                self.send_response(code)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(raw)))
                self.end_headers()
                self.wfile.write(raw)

            def do_GET(self):
                if self.path == "/healthz":
                    self._send(200, {"ok": True})
                    return
                self._send(404, {"ok": False, "error": "not_found"})

            def do_POST(self):
                cls._ok_hits += 1
                auth = self.headers.get("Authorization", "")
                if auth != f"Bearer {cls._d1_token}":
                    self._send(401, {"ok": False, "error": "unauthorized"})
                    return
                length = int(self.headers.get("Content-Length") or "0")
                body = json.loads(self.rfile.read(length).decode("utf-8"))
                stmts = body.get("statements") or []
                results = []
                with cls._mem_lock:
                    try:
                        for st in stmts:
                            sql = st["sql"]
                            raw_params = st.get("params") or []
                            params = []
                            for v in raw_params:
                                if isinstance(v, dict) and "$blob" in v:
                                    params.append(base64.b64decode(v["$blob"]))
                                else:
                                    params.append(v)
                            cur = cls._mem_db.execute(sql, params)
                            rows = []
                            if cur.description:
                                cols = [d[0] for d in cur.description]
                                for r in cur.fetchall():
                                    row_obj = {}
                                    for idx, col in enumerate(cols):
                                        val = r[idx]
                                        if isinstance(val, (bytes, bytearray)):
                                            row_obj[col] = {"$blob": base64.b64encode(bytes(val)).decode("ascii")}
                                        else:
                                            row_obj[col] = val
                                    rows.append(row_obj)
                            results.append({
                                "results": rows,
                                "meta": {
                                    "changes": cur.rowcount if cur.rowcount is not None else 0,
                                    "last_row_id": cur.lastrowid,
                                },
                            })
                        cls._mem_db.commit()
                    except Exception as exc:
                        cls._mem_db.rollback()
                        self._send(400, {"ok": False, "error": str(exc)})
                        return
                self._send(200, {"ok": True, "results": results})

        cls._fail_srv = ThreadingHTTPServer(("127.0.0.1", 0), FailingGatewayHandler)
        cls._fail_port = cls._fail_srv.server_address[1]
        cls._fail_thread = threading.Thread(target=cls._fail_srv.serve_forever, daemon=True)
        cls._fail_thread.start()

        cls._ok_srv = ThreadingHTTPServer(("127.0.0.1", 0), MockD1GatewayHandler)
        cls._ok_port = cls._ok_srv.server_address[1]
        cls._ok_thread = threading.Thread(target=cls._ok_srv.serve_forever, daemon=True)
        cls._ok_thread.start()

        cls._tmpdir = tempfile.TemporaryDirectory(prefix="airhand-d1-test-")
        os.environ["D1_GATEWAY_URLS"] = f"http://127.0.0.1:{cls._fail_port},http://127.0.0.1:{cls._ok_port}"
        os.environ["D1_GATEWAY_TOKEN"] = cls._d1_token
        os.environ["TELEMETRY_TOKEN"] = "test-d1-telemetry-token"
        os.environ["CLIENT_AUTH_URLS"] = "https://auth-a.example.com/airhand-auth,https://auth-b.example.com/airhand-auth"
        os.environ["CLIENT_SCANDROP_URLS"] = "https://drop-a.example.com,https://drop-b.example.com"

        spec = importlib.util.spec_from_file_location(
            "airhand_auth_server_d1_test",
            str(Path(__file__).with_name("server.py")),
        )
        assert spec is not None and spec.loader is not None
        os.environ["AUTH_DATA_DIR"] = cls._tmpdir.name
        cls.mod = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(cls.mod)
        cls.mod.init_db()
        cls.httpd = cls.mod.HardenedThreadingHTTPServer(("127.0.0.1", 0), cls.mod.AuthHandler)
        cls.port = cls.httpd.server_address[1]
        cls._thread = threading.Thread(target=cls.httpd.serve_forever, daemon=True)
        cls._thread.start()

    @classmethod
    def tearDownClass(cls) -> None:
        cls.httpd.shutdown()
        cls.httpd.server_close()
        cls._fail_srv.shutdown()
        cls._fail_srv.server_close()
        cls._ok_srv.shutdown()
        cls._ok_srv.server_close()
        cls._mem_db.close()
        cls._tmpdir.cleanup()
        for k in ("D1_GATEWAY_URLS", "D1_GATEWAY_TOKEN", "TELEMETRY_TOKEN", "CLIENT_AUTH_URLS", "CLIENT_SCANDROP_URLS"):
            os.environ.pop(k, None)

    def _req(self, method: str, path: str, body: bytes | str | dict | None = None, headers: dict[str, str] | None = None) -> tuple[int, bytes]:
        conn = http.client.HTTPConnection("127.0.0.1", self.port, timeout=5)
        req_headers = {}
        payload: bytes | None = None
        if isinstance(body, dict):
            req_headers["Content-Type"] = "application/json"
            payload = json.dumps(body).encode("utf-8")
        elif isinstance(body, str):
            payload = body.encode("utf-8")
        elif isinstance(body, bytes):
            payload = body
        if headers:
            req_headers.update(headers)
        conn.request(method, path, body=payload, headers=req_headers)
        resp = conn.getresponse()
        raw = resp.read()
        conn.close()
        return resp.status, raw

    def test_d1_dual_url_failover_and_repo_files_crud_and_me_urls(self) -> None:
        self.assertGreater(self._fail_hits, 0, "primary failing gateway should have been attempted")
        self.assertGreater(self._ok_hits, 0, "secondary healthy gateway should have served queries")

        with self.mod._DB_LOCK:
            db = self.mod.init_db()
            now_m = self.mod.now_ms()
            uid = "usr_d1_sync_1"
            db.execute(
                "INSERT OR REPLACE INTO users (id, email, password_hash, created_at, disabled) VALUES (?, ?, ?, ?, 0)",
                (uid, "d1user@example.com", "", now_m),
            )
            db.commit()
            user_row = db.execute("SELECT * FROM users WHERE id = ?", (uid,)).fetchone()
            sess = self.mod.create_session(db, user_row, "MacBook", "macos", "127.0.0.1")
            token = sess["access_token"]

        auth_hdr = {"Authorization": f"Bearer {token}"}

        # 1. /v1/me exposes auth_urls and scandrop_urls for dynamic failover
        st, raw = self._req("GET", "/v1/me", headers=auth_hdr)
        self.assertEqual(st, 200, raw)
        me = json.loads(raw.decode("utf-8"))
        self.assertEqual(
            me.get("server_config", {}).get("auth_urls"),
            ["https://auth-a.example.com/airhand-auth", "https://auth-b.example.com/airhand-auth"],
        )
        self.assertEqual(
            me.get("server_config", {}).get("scandrop_urls"),
            ["https://drop-a.example.com", "https://drop-b.example.com"],
        )

        # 2. DB-backed /v1/repo/airhand-sync.json PUT -> GET -> PROPFIND -> DELETE (zero local disk write)
        sync_payload = json.dumps({"version": 2, "devices": [{"code": 123456, "name": "Studio"}]}).encode("utf-8")
        st, _ = self._req("PUT", "/v1/repo/airhand-sync.json", body=sync_payload, headers=auth_hdr)
        self.assertIn(st, (200, 201, 204))

        st, got = self._req("GET", "/v1/repo/airhand-sync.json", headers=auth_hdr)
        self.assertEqual(st, 200)
        self.assertEqual(got, sync_payload)
        self.assertFalse((Path(self._tmpdir.name) / "repo" / uid / "airhand-sync.json").exists())

        st, prop = self._req("PROPFIND", "/v1/repo/", headers=auth_hdr)
        self.assertEqual(st, 207)
        self.assertIn(b"airhand-sync.json", prop)

        st, _ = self._req("DELETE", "/v1/repo/airhand-sync.json", headers=auth_hdr)
        self.assertIn(st, (200, 204))
        st, _ = self._req("GET", "/v1/repo/airhand-sync.json", headers=auth_hdr)
        self.assertEqual(st, 404)

    def test_internal_codes_snapshot_and_batch_if_absent(self) -> None:
        tel_hdr = {"X-Telemetry-Token": "test-d1-telemetry-token"}

        # Unauthorized rejected
        st, _ = self._req("GET", "/v1/internal/codes/snapshot")
        self.assertEqual(st, 401)

        # Initial snapshot generates stable 64-hex server_key_hex
        st, raw1 = self._req("GET", "/v1/internal/codes/snapshot", headers=tel_hdr)
        self.assertEqual(st, 200, raw1)
        snap1 = json.loads(raw1.decode("utf-8"))
        self.assertEqual(len(snap1["server_key_hex"]), 64)

        st, raw2 = self._req("GET", "/v1/internal/codes/snapshot", headers=tel_hdr)
        snap2 = json.loads(raw2.decode("utf-8"))
        self.assertEqual(snap1["server_key_hex"], snap2["server_key_hex"])

        # Batch insert with if_absent=True: first node wins, second node cannot overwrite
        h1 = "11" * 32
        h2 = "22" * 32
        st, _ = self._req(
            "POST",
            "/v1/internal/codes/batch",
            body={
                "items": [
                    {"code": 654321, "state": "bound", "secret_hash": h1, "prev_hash": None, "last_seen": 1000, "if_absent": True}
                ]
            },
            headers=tel_hdr,
        )
        self.assertEqual(st, 200)

        st, _ = self._req(
            "POST",
            "/v1/internal/codes/batch",
            body={
                "items": [
                    {"code": 654321, "state": "bound", "secret_hash": h2, "prev_hash": None, "last_seen": 2000, "if_absent": True}
                ]
            },
            headers=tel_hdr,
        )
        self.assertEqual(st, 200)

        st, raw3 = self._req("GET", "/v1/internal/codes/snapshot", headers=tel_hdr)
        snap3 = json.loads(raw3.decode("utf-8"))
        entry = next(b for b in snap3["fixed_codes"] if b["code"] == 654321)
        self.assertEqual(entry["secret_hash"], h1, "if_absent=True must not overwrite existing binding")

        # Explicit update (if_absent omitted/False) updates secret_hash + prev_hash, and retire moves to retired_codes
        st, _ = self._req(
            "POST",
            "/v1/internal/codes/batch",
            body={
                "items": [
                    {"code": 654321, "state": "bound", "secret_hash": h2, "prev_hash": h1, "last_seen": 3000},
                    {"code": 999888, "state": "retired", "retired_at": 4000},
                ]
            },
            headers=tel_hdr,
        )
        self.assertEqual(st, 200)

        st, raw4 = self._req("GET", "/v1/internal/codes/snapshot", headers=tel_hdr)
        snap4 = json.loads(raw4.decode("utf-8"))
        entry2 = next(b for b in snap4["fixed_codes"] if b["code"] == 654321)
        self.assertEqual(entry2["secret_hash"], h2)
        self.assertEqual(entry2["prev_hash"], h1)
        retired = next(r for r in snap4["retired_codes"] if r["code"] == 999888)
        self.assertEqual(retired["retired_at"], 4000)


if __name__ == "__main__":
    unittest.main()
