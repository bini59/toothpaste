"""Remote PWA support (TOOTHPASTE-356): Bearer auth, CORS/OPTIONS preflight, /api/meta, file tokens, and 43032 default port."""
from __future__ import annotations

import http.client
import json
import os
import socket
import tempfile
import threading
import time
import unittest
from http.server import ThreadingHTTPServer
from pathlib import Path
from unittest import mock

import _fast_db
from ticket_pilot import chat as CH
from ticket_pilot import config as G
from ticket_pilot import lan as L, runtime, server as S, setup as SU, usage
from ticket_pilot.http_api import stream
from ticket_pilot.integrations import github_oauth
from ticket_pilot.storage import config_io, connection, db as storage_db, records

ROOT = Path(__file__).resolve().parent.parent
LAN_IP = "192.168.0.23"


class RemotePwaTest(unittest.TestCase):
    def setUp(self):
        self.addCleanup(mock.patch.stopall)
        env_patch = mock.patch.dict(os.environ, {}, clear=False)
        env_patch.start()
        for k in ("TP_MODE", "TP_ADMINS", "TP_ORG", "TP_PUBLIC_URL", "TP_CORS_ORIGINS", "TP_DOCKER_UPDATE_DIR"):
            os.environ.pop(k, None)
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.tmp = Path(tmp.name).resolve()
        _fast_db.seed_lan_db(self.tmp / "tp.db")
        mock.patch.object(runtime, "DB_PATH", self.tmp / "tp.db").start()
        mock.patch.object(runtime, "DATA", self.tmp / "data").start()
        mock.patch.object(connection, "_main_connections", {}).start()
        mock.patch.object(usage, "cached", lambda con, key="claude_usage", fn=None: records.meta_get(con, key)).start()
        mock.patch.object(G, "backup_dir", lambda: self.tmp / "backups").start()
        mock.patch.object(CH, "UPLOADS", self.tmp / "chat-uploads").start()
        config_io.config_cache_clear()
        self.addCleanup(config_io.config_cache_clear)
        L._pending.clear()
        L._hits.clear()
        L._file_tokens.clear()
        self.ip = ["127.0.0.1"]
        ip = self.ip

        class Handler(S.H):
            def setup(self):
                super().setup()
                self.client_address = (ip[0], self.client_address[1])

        self.srv = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        threading.Thread(target=self.srv.serve_forever, args=(0.005,), daemon=True).start()
        self.addCleanup(self.srv.server_close)
        self.addCleanup(self.srv.shutdown)
        self.host = f"127.0.0.1:{self.srv.server_port}"

    def call(self, method, path, body=None, *, ip=LAN_IP, cookie=None, bearer=None, origin=None, headers=None):
        self.ip[0] = ip
        conn = http.client.HTTPConnection("127.0.0.1", self.srv.server_port, timeout=10)
        self.addCleanup(conn.close)
        req_headers = {"Content-Type": "application/json"}
        if origin is not None:
            req_headers["Origin"] = f"http://{self.host}" if origin == "same" else origin
        if cookie is not None:
            req_headers["Cookie"] = f"{L.COOKIE}={cookie}"
        if bearer is not None:
            req_headers["Authorization"] = f"Bearer {bearer}"
        if headers:
            req_headers.update(headers)
        payload = json.dumps(body) if body is not None else None
        conn.request(method, path, payload, req_headers)
        resp = conn.getresponse()
        raw = resp.read()
        try:
            parsed = json.loads(raw.decode("utf-8"))
        except (ValueError, UnicodeDecodeError):
            parsed = raw
        return resp.status, parsed, resp.headers

    def session(self, login="alice", org="example-org"):
        return L.new_session(login, org, LAN_IP)

    def test_bearer_login_api_call_logout_and_no_cookie_fallback(self):
        def form(url, _data):
            if url.endswith("/device/code"):
                return {"device_code": "dev-secret", "user_code": "ABCD-1234", "interval": 5, "expires_in": 900}
            return {"access_token": "gho_user"}

        def api(path, _tok):
            if path == "/user":
                return {"login": "alice"}
            return {"state": "active", "role": "member"}

        mock.patch.object(github_oauth, "_github_form", side_effect=form).start()
        mock.patch.object(L, "_api", side_effect=api).start()

        # Without return_token, response matches legacy shape (no token field)
        code, start, _ = self.call("POST", "/api/lan/login", {}, origin="http://127.0.0.1:43032")
        self.assertEqual(code, 200, start)
        code, poll1, hdrs1 = self.call("POST", "/api/lan/login/poll", {"id": start["id"]}, origin="http://127.0.0.1:43032")
        self.assertEqual((code, poll1), (200, {"login": "alice"}))
        self.assertNotIn("token", poll1)
        self.assertIn(f"{L.COOKIE}=", hdrs1.get("Set-Cookie") or "")

        # With return_token: true (and token: true) from allowed CORS origin, response returns token AND keeps Set-Cookie
        with mock.patch.dict(os.environ, {"TP_CORS_ORIGINS": "https://pwa.example.com"}):
            for flag_key in ("return_token", "token"):
                L._hits.clear()
                code, s2, _ = self.call("POST", "/api/lan/login", {}, origin="https://pwa.example.com")
                self.assertEqual(code, 200, s2)
                code, poll2, hdrs2 = self.call(
                    "POST",
                    "/api/lan/login/poll",
                    {"id": s2["id"], flag_key: True},
                    origin="https://pwa.example.com",
                )
                self.assertEqual(code, 200, poll2)
                self.assertEqual(poll2["login"], "alice")
                tok = poll2.get("token")
                self.assertTrue(isinstance(tok, str) and len(tok) > 10)
                self.assertIn(f"{L.COOKIE}={tok}", hdrs2.get("Set-Cookie") or "")

        # Bearer API calls work in LAN mode and record actor
        sid = self.session()
        code, state_out, _ = self.call("GET", "/api/state", bearer=sid, origin="http://127.0.0.1:43032")
        self.assertEqual(code, 200)
        self.assertIn("tickets", state_out)
        code, me, _ = self.call("GET", "/api/lan/me", bearer=sid)
        self.assertEqual((code, me["login"], me["actor"]), (200, "alice", "alice"))
        code, _, _ = self.call("POST", "/api/view", {"tab": "pwa"}, bearer=sid, origin="http://127.0.0.1:43032")
        self.assertEqual(code, 200)
        con = storage_db.db()
        row = con.execute("SELECT actor, message FROM events WHERE kind='view' ORDER BY id DESC LIMIT 1").fetchone()
        self.assertEqual(tuple(row), ("alice", "pwa"))

        # Malformed or invalid Bearer header NEVER falls back to a valid Cookie
        for bad_auth in ("Bearer", "Bearer   ", "Bearer forged", "Bearer a b"):
            code, _, _ = self.call(
                "GET",
                "/api/state",
                cookie=sid,
                headers={"Authorization": bad_auth},
            )
            self.assertEqual(code, 401, bad_auth)

        # Logout via Bearer ends the session
        code, out, hdrs = self.call("POST", "/api/lan/logout", {}, bearer=sid, origin="http://127.0.0.1:43032")
        self.assertEqual((code, out), (200, {"ok": True}))
        self.assertIn("Max-Age=0", hdrs.get("Set-Cookie") or "")
        self.assertEqual(self.call("GET", "/api/state", bearer=sid)[0], 401)
        code, me_after, _ = self.call("GET", "/api/lan/me", bearer=sid)
        self.assertEqual((code, me_after["local"], me_after["login"], me_after["actor"]), (200, False, None, None))

    def test_bearer_works_in_docker_mode_including_sse_stream_and_revoke(self):
        with mock.patch.dict(os.environ, {"TP_MODE": "docker", "TP_ADMINS": "admin1", "TP_ORG": ""}):
            sid = L.new_session("admin1", "", "127.0.0.1")
            code, me, _ = self.call("GET", "/api/lan/me", ip="127.0.0.1", bearer=sid)
            self.assertEqual((code, me["login"], me["admin"], me["docker"]), (200, "admin1", True, True))
            code, _, _ = self.call("POST", "/api/view", {"tab": "doc"}, ip="127.0.0.1", bearer=sid, origin="http://localhost:5173")
            self.assertEqual(code, 200)

            with mock.patch.object(stream, "HEARTBEAT_INTERVAL", 0.12), mock.patch.object(stream, "POLL_INTERVAL", 0.03):
                self.ip[0] = "127.0.0.1"
                conn = http.client.HTTPConnection("127.0.0.1", self.srv.server_port, timeout=5)
                self.addCleanup(conn.close)
                conn.request("GET", "/api/stream", None, {"Authorization": f"Bearer {sid}", "Origin": "http://127.0.0.1:43032"})
                resp = conn.getresponse()
                self.addCleanup(resp.close)
                self.assertEqual(resp.status, 200)
                self.assertEqual(resp.getheader("Access-Control-Allow-Origin"), "http://127.0.0.1:43032")
                self.assertIsNone(resp.getheader("Access-Control-Allow-Credentials"))
                while resp.fp.readline().strip():
                    pass
                con = storage_db.db()
                con.execute("DELETE FROM sessions WHERE id_hash=?", (L._hash(sid),))
                con.commit()
                for i in range(4):
                    records.event(con, "tick", f"ping-{i}")
                    con.commit()
                    time.sleep(0.05)
                saw_eof = False
                for _ in range(15):
                    if not resp.fp.readline():
                        saw_eof = True
                        break
                self.assertTrue(saw_eof)

    def test_cors_preflight_allowed_disallowed_and_cookie_csrf_preserved(self):
        sid = self.session()

        # Default allowed loopback origins (http://127.0.0.1:* and http://localhost:*)
        for origin in ("http://127.0.0.1:43032", "http://localhost:5173"):
            code, _, hdrs = self.call("OPTIONS", "/api/state", origin=origin)
            self.assertEqual(code, 204, origin)
            self.assertEqual(hdrs.get("Access-Control-Allow-Origin"), origin)
            self.assertEqual(hdrs.get("Access-Control-Allow-Headers"), "Authorization, Content-Type")
            self.assertEqual(hdrs.get("Access-Control-Allow-Methods"), "GET, POST, PUT, DELETE, OPTIONS")
            self.assertEqual(hdrs.get("Access-Control-Allow-Private-Network"), "true")
            self.assertEqual(hdrs.get("Vary"), "Origin")
            self.assertIsNone(hdrs.get("Access-Control-Allow-Credentials"))

        # TP_CORS_ORIGINS allows configured origins; disallowed origin rejected
        with mock.patch.dict(os.environ, {"TP_CORS_ORIGINS": "https://pwa.example.com, https://app.example.com:8443/"}):
            code, _, hdrs = self.call("OPTIONS", "/api/state", origin="https://pwa.example.com")
            self.assertEqual(code, 204)
            self.assertEqual(hdrs.get("Access-Control-Allow-Origin"), "https://pwa.example.com")

            # Bearer POST from allowed TP_CORS_ORIGINS passes with CORS headers
            code, _, hdrs = self.call("POST", "/api/view", {"tab": "x"}, bearer=sid, origin="https://pwa.example.com")
            self.assertEqual(code, 200)
            self.assertEqual(hdrs.get("Access-Control-Allow-Origin"), "https://pwa.example.com")
            self.assertIsNone(hdrs.get("Access-Control-Allow-Credentials"))

            # Cookie POST from CORS-allowed origin STILL fails strict Origin == Host CSRF check!
            self.assertEqual(self.call("POST", "/api/view", {"tab": "x"}, cookie=sid, origin="https://pwa.example.com")[0], 403)
            self.assertEqual(self.call("POST", "/api/view", {"tab": "x"}, cookie=sid, origin="http://127.0.0.1:43032")[0], 403)

            # Same-origin Cookie POST still passes
            self.assertEqual(self.call("POST", "/api/view", {"tab": "x"}, cookie=sid, origin="same")[0], 200)

        # global.cors_origins setting also allows Origin, and non-admin cannot change it
        self.assertEqual(
            self.call("POST", "/api/config", {"scope": "global", "value": {"cors_origins": ["https://cfg.example.com"]}}, bearer=sid, origin="http://127.0.0.1:43032")[0],
            403,
        )
        G.update("global", {"cors_origins": ["https://cfg.example.com"]}, actor="cli")
        code, _, hdrs = self.call("OPTIONS", "/api/state", origin="https://cfg.example.com")
        self.assertEqual(code, 204)
        self.assertEqual(hdrs.get("Access-Control-Allow-Origin"), "https://cfg.example.com")

        # Disallowed origins fail OPTIONS & POST without ACAO, and GET omits ACAO
        for bad in ("https://evil.example", "http://127.0.0.1:43032/path", "null", "*"):
            code, _, hdrs = self.call("OPTIONS", "/api/state", origin=bad)
            self.assertEqual(code, 403, bad)
            self.assertIsNone(hdrs.get("Access-Control-Allow-Origin"))
        code, _, hdrs = self.call("POST", "/api/view", {"tab": "x"}, bearer=sid, origin="https://evil.example")
        self.assertEqual(code, 403)
        self.assertIsNone(hdrs.get("Access-Control-Allow-Origin"))
        code, _, hdrs = self.call("GET", "/api/state", bearer=sid, origin="https://evil.example")
        self.assertEqual(code, 200)
        self.assertIsNone(hdrs.get("Access-Control-Allow-Origin"))

        # Public IP is refused on OPTIONS too
        code, _, hdrs = self.call("OPTIONS", "/api/state", ip="8.8.8.8", origin="http://127.0.0.1:43032")
        self.assertEqual(code, 403)
        self.assertIsNone(hdrs.get("Access-Control-Allow-Origin"))

    def test_public_post_login_allows_native_without_origin_and_blocks_disallowed_origin(self):
        def form(url, _data):
            if url.endswith("/device/code"):
                return {"device_code": "dev-secret", "user_code": "ABCD-1234", "interval": 5, "expires_in": 900}
            return {"access_token": "gho_user"}

        def api(path, _tok):
            if path == "/user":
                return {"login": "alice"}
            return {"state": "active", "role": "member"}

        mock.patch.object(github_oauth, "_github_form", side_effect=form).start()
        mock.patch.object(L, "_api", side_effect=api).start()

        # Native client without Origin header is allowed for PUBLIC_POST_PATHS
        code, start, _ = self.call("POST", "/api/lan/login", {}, origin=None)
        self.assertEqual(code, 200, start)
        code, poll, _ = self.call("POST", "/api/lan/login/poll", {"id": start["id"], "return_token": True}, origin=None)
        self.assertEqual(code, 200, poll)
        self.assertEqual(poll["login"], "alice")
        self.assertTrue(isinstance(poll.get("token"), str) and len(poll["token"]) > 10)

        # Browser requests with disallowed (or explicitly empty) Origin are still blocked with 403
        for bad_origin in ("https://evil.example", "null", ""):
            self.assertEqual(self.call("POST", "/api/lan/login", {}, origin=bad_origin)[0], 403, bad_origin)
            self.assertEqual(
                self.call("POST", "/api/lan/login/poll", {"id": start["id"]}, origin=bad_origin)[0],
                403,
                bad_origin,
            )

        # Docker mode with TP_PUBLIC_URL: native (no Origin) and matching public Origin pass, evil Origin blocked
        pub = "https://toothpaste.example.dev"
        with mock.patch.dict(os.environ, {"TP_MODE": "docker", "TP_ADMINS": "alice", "TP_ORG": "", "TP_PUBLIC_URL": pub}):
            L._hits.clear()
            code, doc_start, _ = self.call("POST", "/api/lan/login", {}, origin=None)
            self.assertEqual(code, 200, doc_start)
            code, doc_start_pub, _ = self.call("POST", "/api/lan/login", {}, origin=pub)
            self.assertEqual(code, 200, doc_start_pub)
            self.assertEqual(self.call("POST", "/api/lan/login", {}, origin="https://evil.example")[0], 403)
            self.assertEqual(
                self.call("POST", "/api/lan/login/poll", {"id": doc_start["id"]}, origin="https://evil.example")[0],
                403,
            )

    def test_get_meta_response_and_name_fallbacks(self):
        # Owner_name was seeded as "Owner" in _fast_db.seed_lan_db
        code, meta, hdrs = self.call("GET", "/api/meta", origin="http://127.0.0.1:43032")
        self.assertEqual(code, 200)
        self.assertEqual(hdrs.get("Access-Control-Allow-Origin"), "http://127.0.0.1:43032")
        self.assertEqual(meta["name"], "Owner")
        self.assertEqual(meta["api_version"], 1)
        self.assertEqual(meta["mode"], "host")
        self.assertEqual(meta["capabilities"], ["bearer_auth", "fetch_sse", "file_token", "web_push"])
        self.assertIsInstance(meta["version"], str)

        # Fallback to hostname when owner_name is default "the user" and instance_name is empty
        G.update("global", {"owner_name": "the user", "instance_name": ""}, actor="cli")
        with mock.patch.object(socket, "gethostname", return_value="mac-mini.local"):
            code, meta2, _ = self.call("GET", "/api/meta")
        self.assertEqual((code, meta2["name"]), (200, "mac-mini.local"))

        # instance_name overrides owner_name and hostname
        G.update("global", {"instance_name": "Office Mini"}, actor="cli")
        code, meta3, _ = self.call("GET", "/api/meta")
        self.assertEqual((code, meta3["name"]), (200, "Office Mini"))

        # Docker mode reports mode="docker" and is accessible without login
        with mock.patch.dict(os.environ, {"TP_MODE": "docker", "TP_ADMINS": "admin1", "TP_ORG": ""}):
            code, meta_doc, _ = self.call("GET", "/api/meta", ip="127.0.0.1")
        self.assertEqual((code, meta_doc["mode"]), (200, "docker"))

        # Public IP and disabled lan_share are refused
        self.assertEqual(self.call("GET", "/api/meta", ip="8.8.8.8")[0], 403)
        G.update("global", {"lan_share": {"enabled": False, "org": "example-org"}}, actor="cli")
        self.assertEqual(self.call("GET", "/api/meta")[0], 403)

    def test_remote_attachment_bearer_and_file_token(self):
        con = storage_db.db()
        con.execute(
            "INSERT INTO config_projects(id,pos,name,source,asana_gid,extra) VALUES('demo',0,'Demo','none',NULL,'{}')"
        )
        con.commit()
        cid = CH.create("demo")
        conv_dir = (CH.UPLOADS / cid).resolve()
        conv_dir.mkdir(parents=True, exist_ok=True)
        stored_name = "abc123-shot.png"
        png_bytes = b"\x89PNG\r\n\x1a\nfake-png-data"
        (conv_dir / stored_name).write_bytes(png_bytes)

        sid = self.session()

        # 1) Direct Bearer fetch with CORS
        code, body, hdrs = self.call(
            "GET",
            f"/api/chat/file?id={cid}&name={stored_name}",
            bearer=sid,
            origin="http://127.0.0.1:43032",
        )
        self.assertEqual(code, 200)
        self.assertEqual(body, png_bytes)
        self.assertEqual(hdrs.get("Access-Control-Allow-Origin"), "http://127.0.0.1:43032")
        self.assertEqual(hdrs.get("Access-Control-Expose-Headers"), "Content-Disposition")
        self.assertEqual(hdrs.get("X-Content-Type-Options"), "nosniff")

        # 2) Short-lived file token flow for <img>/<a> tags
        self.assertEqual(
            self.call("POST", "/api/chat/file-token", {"id": cid, "name": "../secret"}, bearer=sid, origin="http://127.0.0.1:43032")[0],
            404,
        )
        code, tok_res, _ = self.call(
            "POST",
            "/api/chat/file-token",
            {"id": cid, "name": stored_name},
            bearer=sid,
            origin="http://127.0.0.1:43032",
        )
        self.assertEqual(code, 200, tok_res)
        ft = tok_res["token"]
        self.assertEqual(tok_res["expires_in"], L.FILE_TOKEN_TTL)
        self.assertIn(f"ft={ft}", tok_res["url"])

        # Fetch without Cookie or Authorization using ?ft=...
        code, body, hdrs = self.call("GET", tok_res["url"])
        self.assertEqual(code, 200)
        self.assertEqual(body, png_bytes)
        self.assertEqual(hdrs.get("Cache-Control"), "private, no-store")
        self.assertEqual(hdrs.get("Referrer-Policy"), "no-referrer")
        self.assertEqual(hdrs.get("X-Content-Type-Options"), "nosniff")
        self.assertEqual(hdrs.get("X-Frame-Options"), "DENY")
        self.assertEqual(hdrs.get_all("X-Content-Type-Options"), ["nosniff"])
        self.assertEqual(hdrs.get_all("Referrer-Policy"), ["no-referrer"])

        # Token is scoped to exact file & endpoint
        self.assertEqual(self.call("GET", f"/api/chat/file?id={cid}&name=other.png&ft={ft}")[0], 401)
        self.assertEqual(self.call("GET", f"/api/state?ft={ft}")[0], 401)

        # Expired token is rejected
        L._file_tokens[ft]["exp"] = time.time() - 1
        self.assertEqual(self.call("GET", tok_res["url"])[0], 401)

        # Session logout invalidates issued file tokens too
        _, tok_res2, _ = self.call(
            "POST",
            "/api/chat/file-token",
            {"id": cid, "name": stored_name},
            bearer=sid,
            origin="http://127.0.0.1:43032",
        )
        self.call("POST", "/api/lan/logout", {}, bearer=sid, origin="http://127.0.0.1:43032")
        self.assertEqual(self.call("GET", tok_res2["url"])[0], 401)

    def test_dynamic_manifest_webmanifest(self):
        code, manifest, hdrs = self.call("GET", "/manifest.webmanifest")
        self.assertEqual(code, 200)
        self.assertEqual(hdrs.get("Content-Type"), "application/manifest+json; charset=utf-8")
        self.assertEqual(manifest["display"], "standalone")
        self.assertEqual(manifest["name"], "toothpaste · Owner")
        self.assertEqual(manifest["short_name"], "Owner")
        self.assertTrue(any(icon["sizes"] == "192x192" for icon in manifest["icons"]))
        self.assertTrue(any(icon["sizes"] == "512x512" for icon in manifest["icons"]))

        G.update("global", {"instance_name": "Work Mac Studio"}, actor="cli")
        code2, manifest2, _ = self.call("GET", "/manifest.webmanifest")
        self.assertEqual(code2, 200)
        self.assertEqual(manifest2["name"], "toothpaste · Work Mac Studio")
        self.assertEqual(manifest2["short_name"], "Work Mac Studio")

        with mock.patch.dict(os.environ, {"TP_MODE": "docker", "TP_ADMINS": "admin1", "TP_ORG": ""}):
            code_doc, manifest_doc, _ = self.call("GET", "/manifest.webmanifest", ip="127.0.0.1")
        self.assertEqual(code_doc, 200)
        self.assertEqual(manifest_doc["display"], "standalone")

    def test_host_port_43032_and_docker_port_3032_kept(self):
        self.assertEqual(config_io.DEFAULT_SETTINGS["dashboard_port"], 43032)
        self.assertEqual(SU.PORT_FROM, 43032)
        self.assertEqual(SU.LEGACY_PORT, 3032)
        dockerfile = (ROOT / "docker" / "Dockerfile").read_text(encoding="utf-8")
        self.assertIn("TP_PORT=3032", dockerfile)
        self.assertIn("EXPOSE 3032", dockerfile)
        compose = (ROOT / "docker" / "compose.yaml").read_text(encoding="utf-8")
        self.assertIn('TP_PORT: "3032"', compose)
        self.assertIn('127.0.0.1:${TP_PORT:-3032}:3032', compose)
        mgr = (ROOT / "ticket_pilot" / "docker_update_manager.py").read_text(encoding="utf-8")
        self.assertIn("http://127.0.0.1:3032/api/update/health", mgr)


if __name__ == "__main__":
    unittest.main()
