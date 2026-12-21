"""TOOTHPASTE-564: cursor pagination for GET /api/chat/messages and CH.messages."""
from __future__ import annotations

import http.client
import json
import os
import tempfile
import threading
import unittest
from contextlib import closing
from http.server import ThreadingHTTPServer
from pathlib import Path
from unittest import mock

import _fast_db
from ticket_pilot import chat as CH
from ticket_pilot import config, runtime, server
from ticket_pilot.storage import config_io, connection
from ticket_pilot.storage import db as storage_db


class ChatMessagesPaginationTest(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        _fast_db.seed_empty_db(self.root / "tp.db")
        self.enterContext(mock.patch.dict(os.environ, TP_MODE="host"))
        self.enterContext(mock.patch.object(runtime, "DB_PATH", self.root / "tp.db"))
        self.enterContext(mock.patch.object(connection, "_main_connections", {}))
        self.enterContext(mock.patch.object(server, "ROOT", self.root))
        self.enterContext(mock.patch.object(CH, "DATA", self.root))
        self.enterContext(mock.patch.object(config, "backup_dir", return_value=self.root / "backups"))
        config_io.config_cache_clear()
        self.addCleanup(config_io.config_cache_clear)
        config.update_many([
            {"scope": "global", "value": {"owner_name": "Owner", "asana_enabled": False}},
            {"scope": "repo.demo-app", "value": {"path": str(self.root), "github": "example/demo-app"}},
            {"scope": "project.demo", "value": {"name": "Demo", "source": "github",
                                                "repos": [{"repo": "demo-app", "role": "app", "default": True}]}},
        ], actor="cli")
        self.con = storage_db.db()
        self.addCleanup(connection.close_db, self.con)

        self.srv = self.enterContext(ThreadingHTTPServer(("127.0.0.1", 0), server.H))
        threading.Thread(target=self.srv.serve_forever, args=(0.005,), daemon=True).start()
        self.addCleanup(self.srv.shutdown)

        self.cid = CH.create("demo")
        self.msg_ids: list[int] = []
        for i in range(1, 13):
            role = "user" if i % 2 == 1 else "assistant"
            cur = self.con.execute(
                "INSERT INTO chat_messages(conversation_id,role,text,ts,failed) VALUES(?,?,?,?,0)",
                (self.cid, role, f"msg-{i}", f"2026-12-20T00:{i:02d}:00+00:00"),
            )
            self.msg_ids.append(int(cur.lastrowid))
            if i == 2:
                self.con.execute(
                    "INSERT INTO chat_messages(conversation_id,role,text,ts,failed) VALUES(?,?,?,?,1)",
                    (self.cid, "compaction", "failed-compact", "2026-12-20T00:02:30+00:00"),
                )
        self.con.commit()

    def call(self, path: str) -> tuple[int, dict]:
        with closing(http.client.HTTPConnection("127.0.0.1", self.srv.server_port, timeout=5)) as conn:
            conn.request("GET", path)
            resp = conn.getresponse()
            raw = resp.read()
            return resp.status, json.loads(raw)

    def test_unbounded_call_stays_backward_compatible(self):
        code, data = self.call(f"/api/chat/messages?id={self.cid}")
        self.assertEqual(code, 200)
        self.assertEqual([m["id"] for m in data["messages"]], self.msg_ids)
        self.assertFalse(data["has_more"])
        self.assertIsNone(data["next_before"])
        self.assertIsNone(data["busy"])

    def test_cursor_pagination_walks_all_messages_excluding_failed_compaction(self):
        collected: list[int] = []
        before: int | None = None
        pages = 0
        while True:
            pages += 1
            path = f"/api/chat/messages?id={self.cid}&limit=5"
            if before is not None:
                path += f"&before={before}"
            code, data = self.call(path)
            self.assertEqual(code, 200)
            ids = [m["id"] for m in data["messages"]]
            self.assertEqual(ids, sorted(ids))
            self.assertLessEqual(len(ids), 5)
            self.assertTrue(all(m["role"] != "compaction" for m in data["messages"]))
            collected = ids + collected
            if not data["has_more"]:
                self.assertIsNone(data["next_before"])
                break
            self.assertEqual(data["next_before"], ids[0])
            before = data["next_before"]

        self.assertEqual(pages, 3)
        self.assertEqual(collected, self.msg_ids)

    def test_before_cursor_edge_cases_and_limit_capping(self):
        code, data = self.call(f"/api/chat/messages?id={self.cid}&limit=10")
        self.assertEqual(code, 200)
        self.assertEqual(len(data["messages"]), 10)
        self.assertTrue(data["has_more"])
        self.assertEqual(data["next_before"], data["messages"][0]["id"])

        # Add a failed compaction row strictly older than everything else.
        self.con.execute(
            "INSERT INTO chat_messages(conversation_id,role,text,ts,failed) VALUES(?,?,?,?,1)",
            (self.cid, "compaction", "oldest-failed", "2026-12-19T00:00:00+00:00"),
        )
        self.con.commit()

        code, older = self.call(f"/api/chat/messages?id={self.cid}&limit=2&before={data['next_before']}")
        self.assertEqual(code, 200)
        self.assertEqual([m["id"] for m in older["messages"]], self.msg_ids[:2])
        self.assertFalse(older["has_more"])
        self.assertIsNone(older["next_before"])

        # Cursor before the oldest message returns empty list.
        code, empty = self.call(f"/api/chat/messages?id={self.cid}&limit=5&before={self.msg_ids[0]}")
        self.assertEqual(code, 200)
        self.assertEqual(empty["messages"], [])
        self.assertFalse(empty["has_more"])
        self.assertIsNone(empty["next_before"])

        # Limit above MESSAGES_MAX_LIMIT (200) is capped cleanly.
        self.con.executemany(
            "INSERT INTO chat_messages(conversation_id,role,text,ts,failed) VALUES(?,?,?,?,0)",
            [(self.cid, "user", f"extra-{i}", "2026-12-20T01:00:00+00:00") for i in range(210)],
        )
        self.con.commit()
        code, capped = self.call(f"/api/chat/messages?id={self.cid}&limit=999")
        self.assertEqual(code, 200)
        self.assertEqual(len(capped["messages"]), CH.MESSAGES_MAX_LIMIT)
        self.assertTrue(capped["has_more"])
        self.assertEqual(capped["next_before"], capped["messages"][0]["id"])

        # `before` without `limit` uses MESSAGES_DEFAULT_LIMIT.
        code, default_paged = self.call(f"/api/chat/messages?id={self.cid}&before={capped['next_before']}")
        self.assertEqual(code, 200)
        self.assertEqual(len(default_paged["messages"]), len(self.msg_ids) + 10)
        self.assertFalse(default_paged["has_more"])

    def test_busy_state_preserved_when_paging_older_messages(self):
        cur = self.con.execute(
            "INSERT INTO chat_messages(conversation_id,role,text,ts,handle,failed) VALUES(?,?,NULL,?,?,0)",
            (self.cid, "assistant", "2026-12-20T02:00:00+00:00", None),
        )
        running_id = int(cur.lastrowid)
        self.con.commit()

        code, older = self.call(f"/api/chat/messages?id={self.cid}&limit=3&before={self.msg_ids[5]}")
        self.assertEqual(code, 200)
        self.assertNotIn(running_id, [m["id"] for m in older["messages"]])
        self.assertIsNotNone(older["busy"])
        self.assertEqual(older["busy"]["turn"], running_id)

        code, latest = self.call(f"/api/chat/messages?id={self.cid}&limit=3")
        self.assertEqual(code, 200)
        self.assertIn(running_id, [m["id"] for m in latest["messages"]])
        self.assertIsNotNone(latest["busy"])
        self.assertEqual(latest["busy"]["turn"], running_id)

    def test_invalid_limit_and_before_rejected_with_400(self):
        bad_queries = [
            "limit=",
            "limit=0",
            "limit=-1",
            "limit=abc",
            "limit=1.5",
            "before=",
            "before=0",
            "before=-5",
            "before=xyz",
            "before=2.3",
            "limit=10&before=bad",
            f"before={1 << 63}",
        ]
        for qs in bad_queries:
            with self.subTest(qs=qs):
                code, _ = self.call(f"/api/chat/messages?id={self.cid}&{qs}")
                self.assertEqual(code, 400)

        with self.assertRaises(ValueError):
            CH.messages(self.cid, limit=0)
        with self.assertRaises(ValueError):
            CH.messages(self.cid, limit=True)  # type: ignore[arg-type]
        with self.assertRaises(ValueError):
            CH.messages(self.cid, before=-1)
