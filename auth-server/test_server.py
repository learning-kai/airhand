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


if __name__ == "__main__":
    unittest.main()
