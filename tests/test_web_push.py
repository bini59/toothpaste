"""Web Push (VAPID ES256 + RFC 8291 aes128gcm) and push notification delivery tests."""
from __future__ import annotations

import base64
import http.client
import json
import os
import stat
import subprocess
import tempfile
import threading
import unittest
from http.server import ThreadingHTTPServer
from pathlib import Path
from unittest import mock

import _fast_db
from ticket_pilot import config as G
from ticket_pilot import lan as L, notifications as N, runtime, server as S, usage, web_push
from ticket_pilot.storage import config_io, connection, db as storage_db, records

LAN_IP = "192.168.0.23"


def _make_ua_subscription_keys() -> dict[str, str]:
    script = (
        "import crypto from 'node:crypto';"
        "const e = crypto.createECDH('prime256v1');"
        "e.generateKeys();"
        "console.log(JSON.stringify({"
        "ua_public: e.getPublicKey(null, 'uncompressed').toString('base64url'),"
        "ua_private: e.getPrivateKey().toString('base64url'),"
        "auth: crypto.randomBytes(16).toString('base64url')"
        "}));"
    )
    proc = subprocess.run(
        ["node", "--input-type=module", "-e", script],
        capture_output=True,
        text=True,
        check=True,
    )
    return json.loads(proc.stdout)


class WebPushCryptoAndStorageTest(unittest.TestCase):
    def setUp(self):
        self.addCleanup(mock.patch.stopall)
        env_patch = mock.patch.dict(os.environ, {}, clear=False)
        env_patch.start()
        for k in (
            "TP_MODE",
            "TP_ADMINS",
            "TP_ORG",
            "TP_PUBLIC_URL",
            "TP_CORS_ORIGINS",
            "TP_DOCKER_UPDATE_DIR",
            "TP_VAPID_KEY_FILE",
            "TP_VAPID_SUBJECT",
            "TP_PORT",
        ):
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
        config_io.config_cache_clear()
        self.addCleanup(config_io.config_cache_clear)

    def test_vapid_keypair_generation_persistence_and_permissions(self):
        vapid_path = web_push.vapid_key_path()
        self.assertEqual(vapid_path, self.tmp / "data" / "secrets" / "vapid.json")

        keys1 = web_push.get_vapid_keys()
        self.assertEqual(len(base64.urlsafe_b64decode(keys1["public_key"] + "==")), 65)
        self.assertEqual(len(base64.urlsafe_b64decode(keys1["private_key"] + "==")), 32)
        self.assertEqual(stat.S_IMODE(vapid_path.stat().st_mode), 0o600)
        self.assertEqual(stat.S_IMODE(vapid_path.parent.stat().st_mode), 0o700)

        # Reloading returns the exact same keypair
        keys2 = web_push.get_vapid_keys()
        self.assertEqual(keys1, keys2)

        # Wide permissions are refused
        vapid_path.chmod(0o644)
        with self.assertRaisesRegex(web_push.WebPushError, "권한"):
            web_push.get_vapid_keys()
        vapid_path.chmod(0o600)

    def test_vapid_es256_jwt_signing_and_verification(self):
        keys = web_push.get_vapid_keys()
        signed = web_push.sign_vapid_jwt(
            "https://fcm.googleapis.com/fcm/send/sub-1",
            keys=keys,
            subject="mailto:owner@example.com",
            exp=1900000000,
        )
        self.assertEqual(signed["aud"], "https://fcm.googleapis.com")
        self.assertEqual(signed["exp"], 1900000000)
        self.assertEqual(signed["authorization"], f"vapid t={signed['jwt']}, k={keys['public_key']}")

        verified = web_push.verify_vapid_jwt(signed["jwt"], keys["public_key"])
        self.assertTrue(verified["valid"])
        self.assertEqual(verified["header"], {"typ": "JWT", "alg": "ES256"})
        self.assertEqual(
            verified["claims"],
            {"aud": "https://fcm.googleapis.com", "exp": 1900000000, "sub": "mailto:owner@example.com"},
        )

        # Tampering claims or signature fails verification
        h, _c, s = signed["jwt"].split(".")
        evil_c = base64.urlsafe_b64encode(
            json.dumps({"aud": "https://evil.example", "exp": 1900000000, "sub": "mailto:owner@example.com"}).encode()
        ).decode().rstrip("=")
        self.assertFalse(web_push.verify_vapid_jwt(f"{h}.{evil_c}.{s}", keys["public_key"])["valid"])
        bad_s = ("A" if s[0] != "A" else "B") + s[1:]
        self.assertFalse(web_push.verify_vapid_jwt(f"{h}.{_c}.{bad_s}", keys["public_key"])["valid"])

    def test_rfc8291_aes128gcm_encryption_and_roundtrip_decrypt(self):
        ua = _make_ua_subscription_keys()
        payload_obj = {
            "title": "TOOTHPASTE-359 답변 필요",
            "body": "확인해 주세요",
            "href": "#projects/demo/blocked/t1",
            "serverUrl": "https://tp.example.com",
            "instanceName": "Owner",
            "priority": "urgent",
            "tag": "tp-7",
        }
        payload_json = json.dumps(payload_obj, ensure_ascii=False)
        enc = web_push.encrypt_payload(payload_json, ua["ua_public"], ua["auth"])
        raw = base64.b64decode(enc["body_b64"])

        # RFC 8188 / RFC 8291 aes128gcm header: 16B salt + 4B rs + 1B idlen(65) + 65B AS pubkey (0x04...)
        self.assertGreater(len(raw), 86 + 17)
        self.assertEqual(raw[20], 65)
        self.assertEqual(raw[21], 0x04)
        rs = int.from_bytes(raw[16:20], "big")
        self.assertGreaterEqual(rs, 4096)

        dec = web_push.decrypt_payload(
            enc["body_b64"],
            ua_private_key=ua["ua_private"],
            ua_public_key=ua["ua_public"],
            auth=ua["auth"],
        )
        self.assertEqual(dec["rs"], rs)
        self.assertEqual(json.loads(dec["payload"]), payload_obj)

        # Deterministic check with explicit salt & AS private key
        as_keys = web_push.get_vapid_keys()
        salt = base64.urlsafe_b64encode(b"\x11" * 16).decode().rstrip("=")
        enc_a = web_push.encrypt_payload(
            "hello",
            ua["ua_public"],
            ua["auth"],
            salt=salt,
            as_private_key=as_keys["private_key"],
        )
        enc_b = web_push.encrypt_payload(
            "hello",
            ua["ua_public"],
            ua["auth"],
            salt=salt,
            as_private_key=as_keys["private_key"],
        )
        self.assertEqual(enc_a["body_b64"], enc_b["body_b64"])


class WebPushApiAndNotificationsTest(unittest.TestCase):
    def setUp(self):
        self.addCleanup(mock.patch.stopall)
        env_patch = mock.patch.dict(os.environ, {}, clear=False)
        env_patch.start()
        for k in (
            "TP_MODE",
            "TP_ADMINS",
            "TP_ORG",
            "TP_PUBLIC_URL",
            "TP_CORS_ORIGINS",
            "TP_DOCKER_UPDATE_DIR",
            "TP_VAPID_KEY_FILE",
            "TP_VAPID_SUBJECT",
            "TP_PORT",
        ):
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
        config_io.config_cache_clear()
        self.addCleanup(config_io.config_cache_clear)
        self.addCleanup(web_push.flush)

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

    def call(self, method, path, body=None, *, ip="127.0.0.1", bearer=None, origin=None):
        self.ip[0] = ip
        conn = http.client.HTTPConnection("127.0.0.1", self.srv.server_port, timeout=10)
        self.addCleanup(conn.close)
        headers = {"Content-Type": "application/json"}
        if origin is not None:
            headers["Origin"] = f"http://{self.host}" if origin == "same" else origin
        if bearer is not None:
            headers["Authorization"] = f"Bearer {bearer}"
        payload = json.dumps(body) if body is not None else None
        conn.request(method, path, payload, headers)
        resp = conn.getresponse()
        raw = resp.read()
        try:
            parsed = json.loads(raw.decode("utf-8"))
        except (ValueError, UnicodeDecodeError):
            parsed = raw
        return resp.status, parsed

    def test_push_endpoints_auth_subscribe_status_and_unsubscribe(self):
        ua = _make_ua_subscription_keys()
        endpoint = "https://push.example.com/sub/device-1"

        # LAN unauthenticated request is rejected (401 same-origin, 403 cross-origin without Bearer)
        self.assertEqual(self.call("GET", "/api/push/vapid-key", ip=LAN_IP)[0], 401)
        self.assertEqual(self.call("POST", "/api/push/subscribe", {}, ip=LAN_IP, origin="same")[0], 401)
        self.assertEqual(self.call("POST", "/api/push/subscribe", {}, ip=LAN_IP, origin="http://127.0.0.1:43032")[0], 403)

        sid = L.new_session("alice", "example-org", LAN_IP)

        # GET /api/push/vapid-key via Bearer returns public key & count 0
        code, key_info = self.call(
            "GET",
            "/api/push/vapid-key",
            ip=LAN_IP,
            bearer=sid,
            origin="http://127.0.0.1:43032",
        )
        self.assertEqual(code, 200)
        self.assertEqual(key_info["subscriptions_count"], 0)
        self.assertEqual(len(base64.urlsafe_b64decode(key_info["public_key"] + "==")), 65)

        # Invalid subscription rejected
        bad_code, _ = self.call(
            "POST",
            "/api/push/subscribe",
            {"endpoint": "http://insecure.example/sub", "keys": {"p256dh": ua["ua_public"], "auth": ua["auth"]}},
            ip=LAN_IP,
            bearer=sid,
            origin="http://127.0.0.1:43032",
        )
        self.assertEqual(bad_code, 400)

        # Subscribe succeeds and records login/actor/server_url
        code, sub_res = self.call(
            "POST",
            "/api/push/subscribe",
            {
                "endpoint": endpoint,
                "keys": {"p256dh": ua["ua_public"], "auth": ua["auth"]},
                "server_url": "https://remote.example.com/",
            },
            ip=LAN_IP,
            bearer=sid,
            origin="http://127.0.0.1:43032",
        )
        self.assertEqual(code, 200, sub_res)
        self.assertTrue(sub_res["ok"])
        self.assertEqual(sub_res["server_url"], "https://remote.example.com")

        con = storage_db.db()
        row = con.execute("SELECT * FROM push_subscriptions WHERE endpoint=?", (endpoint,)).fetchone()
        self.assertIsNotNone(row)
        self.assertEqual((row["login"], row["actor"], row["server_url"]), ("alice", "alice", "https://remote.example.com"))

        # GET /api/push/vapid-key?endpoint=... reports subscribed=True
        code, status = self.call(
            "GET",
            f"/api/push/vapid-key?endpoint={endpoint}",
            ip=LAN_IP,
            bearer=sid,
        )
        self.assertEqual(code, 200)
        self.assertTrue(status["subscribed"])
        self.assertEqual(status["subscriptions_count"], 1)

        # Unsubscribe deletes row
        code, unsub = self.call(
            "POST",
            "/api/push/unsubscribe",
            {"endpoint": endpoint},
            ip=LAN_IP,
            bearer=sid,
            origin="http://127.0.0.1:43032",
        )
        self.assertEqual((code, unsub), (200, {"ok": True, "removed": True}))
        self.assertEqual(con.execute("SELECT COUNT(*) FROM push_subscriptions").fetchone()[0], 0)

    def test_notifications_add_priority_filtering_payload_and_410_cleanup(self):
        ua_ok = _make_ua_subscription_keys()
        ua_410 = _make_ua_subscription_keys()
        ua_404 = _make_ua_subscription_keys()

        con = storage_db.db()
        G.update("global", {"instance_name": "Studio Mac", "notifications": {"push_min_priority": "action"}}, actor="cli")

        web_push.save_subscription(
            con,
            {
                "endpoint": "https://push.example.com/ok",
                "p256dh": ua_ok["ua_public"],
                "auth": ua_ok["auth"],
                "server_url": "https://studio.example.com",
            },
            login="alice",
            actor="alice",
        )
        web_push.save_subscription(
            con,
            {
                "endpoint": "https://push.example.com/gone-410",
                "p256dh": ua_410["ua_public"],
                "auth": ua_410["auth"],
                "server_url": "https://studio.example.com",
            },
            login="alice",
            actor="alice",
        )
        web_push.save_subscription(
            con,
            {
                "endpoint": "https://push.example.com/missing-404",
                "p256dh": ua_404["ua_public"],
                "auth": ua_404["auth"],
                "server_url": "https://studio.example.com",
            },
            login="alice",
            actor="alice",
        )
        con.commit()

        delivered: list[dict] = []

        def fake_send_http(endpoint: str, body: bytes, headers: dict[str, str], *, timeout: float = 10.0) -> int:
            delivered.append({"endpoint": endpoint, "body": body, "headers": headers})
            if endpoint.endswith("/gone-410"):
                return 410
            if endpoint.endswith("/missing-404"):
                return 404
            return 201

        mock.patch.object(web_push, "send_http", side_effect=fake_send_http).start()

        # 1. Info notification is filtered out when push_min_priority == "action"
        N.add(con, "deploy_done", "배포 완료", "ok", "#release")
        con.commit()
        web_push.flush()
        self.assertEqual(len(delivered), 0)

        # 2. Historical blocked backfill (push=False) does NOT send pushes even though urgent
        con.execute("INSERT INTO tickets(gid,key,name,stage) VALUES('t-hist','HIST-1','Old','blocked')")
        N.blocked(con, "t-hist", "BLOCKED: old question", None, history_id="run-block:1:0")
        con.commit()
        web_push.flush()
        self.assertEqual(len(delivered), 0)

        # 3. Action notification passes push_min_priority=="action", sends to all 3, and prunes 410 + 404
        nid = N.add(con, "review_approved", "PR #12 승인", "머지 가능", "#board")
        con.commit()
        web_push.flush()

        self.assertEqual(len(delivered), 3)
        ok_call = next(c for c in delivered if c["endpoint"].endswith("/ok"))
        self.assertEqual(ok_call["headers"]["Content-Encoding"], "aes128gcm")
        self.assertEqual(ok_call["headers"]["Urgency"], "normal")
        self.assertTrue(ok_call["headers"]["Authorization"].startswith("vapid t="))

        jwt_token = ok_call["headers"]["Authorization"].split("t=", 1)[1].split(",", 1)[0]
        self.assertTrue(web_push.verify_vapid_jwt(jwt_token, web_push.vapid_public_key())["valid"])

        dec = web_push.decrypt_payload(
            base64.b64encode(ok_call["body"]).decode("ascii"),
            ua_private_key=ua_ok["ua_private"],
            ua_public_key=ua_ok["ua_public"],
            auth=ua_ok["auth"],
        )
        payload = json.loads(dec["payload"])
        self.assertEqual(
            payload,
            {
                "title": "PR #12 승인",
                "body": "머지 가능",
                "href": "#board",
                "serverUrl": "https://studio.example.com",
                "instanceName": "Studio Mac",
                "priority": "action",
                "tag": f"tp-{nid}",
                "id": nid,
            },
        )

        # Expired 410 and 404 subscriptions were automatically deleted; 201 remains
        remaining = [r["endpoint"] for r in con.execute("SELECT endpoint FROM push_subscriptions").fetchall()]
        self.assertEqual(remaining, ["https://push.example.com/ok"])

        # 4. Raising push_min_priority to "urgent" skips "action" and still sends "urgent"
        delivered.clear()
        G.update("global", {"notifications": {"push_min_priority": "urgent"}}, actor="cli")
        N.add(con, "ms_ready", "마일스톤 완료", "ready", "#milestones/m1")
        con.commit()
        web_push.flush()
        self.assertEqual(len(delivered), 0)

        N.add(con, "deploy_failed", "배포 실패", "boom", "#release")
        con.commit()
        web_push.flush()
        self.assertEqual(len(delivered), 1)
        self.assertEqual(delivered[0]["headers"]["Urgency"], "high")

    def test_delete_expired_endpoints_default_db_uses_close_db_on_main_thread(self):
        ua = _make_ua_subscription_keys()
        endpoint = "https://push.example.com/main-thread-expired"
        con = storage_db.db()
        web_push.save_subscription(
            con,
            {
                "endpoint": endpoint,
                "p256dh": ua["ua_public"],
                "auth": ua["auth"],
                "server_url": "https://studio.example.com",
            },
            login="alice",
            actor="alice",
        )
        con.commit()

        # Calling _delete_expired_endpoints(db_path=None) on the main thread must
        # discard the cached _main_connections entry via close_db(con) so later db() calls stay open.
        web_push._delete_expired_endpoints([endpoint], db_path=None)

        reopened = storage_db.db()
        remaining = reopened.execute(
            "SELECT COUNT(*) FROM push_subscriptions WHERE endpoint=?",
            (endpoint,),
        ).fetchone()[0]
        self.assertEqual(remaining, 0)


if __name__ == "__main__":
    unittest.main()
