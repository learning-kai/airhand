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


if __name__ == "__main__":
    unittest.main()
