"""TOOTHPASTE-480: single main chat per project, persistent project memory, FTS5 search, and `tp chat search`."""
from __future__ import annotations

import contextlib
import http.client
import io
import json
import os
import sqlite3
import tempfile
import threading
import unittest
from contextlib import closing
from http.server import ThreadingHTTPServer
from pathlib import Path
from unittest import mock
from urllib.parse import urlencode

import _fast_db
from ticket_pilot import chat as CH
from ticket_pilot import cli, config, migrate, runtime, server
from ticket_pilot.storage import config_io, connection, migrations, schema
from ticket_pilot.storage import db as storage_db


class ChatMigrationAndFtsTest(unittest.TestCase):
    def test_migration_idempotency_and_existing_message_fts_backfill(self):
        with closing(sqlite3.connect(":memory:")) as con:
            con.row_factory = sqlite3.Row
            # Simulate a pre-TOOTHPASTE-480 DB: schema without project_memory / FTS5 / is_main.
            pre_schema = schema.SCHEMA.split("CREATE TABLE IF NOT EXISTS project_memory")[0]
            con.executescript(pre_schema)
            con.execute("ALTER TABLE chat_conversations ADD COLUMN project_id TEXT")
            con.execute("ALTER TABLE chat_conversations ADD COLUMN read_id INTEGER")
            con.execute(
                "INSERT INTO chat_conversations(id,project_id,repo,title,created_at,updated_at) "
                "VALUES('c0000000000000001','proj-a','repo-a','Legacy 1','2026-11-01T00:00:00','2026-11-01T00:00:00'),"
                "      ('c0000000000000002','proj-a','repo-a','Legacy 2','2026-11-02T00:00:00','2026-11-02T00:00:00')"
            )
            con.execute(
                "INSERT INTO chat_messages(conversation_id,role,text,ts) VALUES"
                "('c0000000000000001','user','기존 대화에서 결정한 SQLite FTS5 전략','2026-11-01T00:01:00'),"
                "('c0000000000000001','assistant','메모리 4000자 제한으로 합의했어요','2026-11-01T00:02:00'),"
                "('c0000000000000001','compaction','내부 압축 핸드오프 텍스트','2026-11-01T00:03:00'),"
                "('c0000000000000002','assistant',NULL,'2026-11-02T00:01:00')"
            )
            con.commit()

            # First migration creates is_main, unique index, project_memory, FTS5 table + triggers, and backfills.
            storage_db._migrate(con)

            # Existing multi-chat conversations are preserved as is_main = 0 archives.
            convs = {
                r["id"]: r["is_main"]
                for r in con.execute("SELECT id, is_main FROM chat_conversations")
            }
            self.assertEqual(convs, {"c0000000000000001": 0, "c0000000000000002": 0})

            # Backfill indexed user + assistant text, skipped compaction and NULL text.
            fts_rows = con.execute("SELECT rowid, text FROM chat_messages_fts ORDER BY rowid").fetchall()
            self.assertEqual([r["rowid"] for r in fts_rows], [1, 2])
            hits = con.execute(
                "SELECT rowid FROM chat_messages_fts WHERE chat_messages_fts MATCH '\"FTS5\"'"
            ).fetchall()
            self.assertEqual([r["rowid"] for r in hits], [1])
            compaction_hits = con.execute(
                "SELECT rowid FROM chat_messages_fts WHERE chat_messages_fts MATCH '\"핸드오프\"'"
            ).fetchall()
            self.assertEqual(compaction_hits, [])

            # Re-running migration is idempotent (no errors, no duplicate FTS entries).
            storage_db._migrate(con)
            fts_rows_after = con.execute("SELECT rowid FROM chat_messages_fts ORDER BY rowid").fetchall()
            self.assertEqual([r["rowid"] for r in fts_rows_after], [1, 2])

            # Triggers keep FTS5 synchronized across INSERT, UPDATE (NULL -> text & text edit), and DELETE.
            con.execute(
                "UPDATE chat_messages SET text='완료된 두번째 답변입니다' WHERE conversation_id='c0000000000000002'"
            )
            self.assertEqual(
                [r["rowid"] for r in con.execute("SELECT rowid FROM chat_messages_fts WHERE chat_messages_fts MATCH '\"두번째\"'")],
                [4],
            )
            con.execute(
                "UPDATE chat_messages SET text='수정된 최종 답변입니다' WHERE id=4"
            )
            self.assertEqual(
                con.execute("SELECT rowid FROM chat_messages_fts WHERE chat_messages_fts MATCH '\"두번째\"'").fetchall(),
                [],
            )
            self.assertEqual(
                [r["rowid"] for r in con.execute("SELECT rowid FROM chat_messages_fts WHERE chat_messages_fts MATCH '\"최종\"'")],
                [4],
            )
            con.execute("DELETE FROM chat_messages WHERE id=4")
            self.assertEqual(
                con.execute("SELECT rowid FROM chat_messages_fts WHERE chat_messages_fts MATCH '\"최종\"'").fetchall(),
                [],
            )

            # Unique partial index enforces at most one main conversation per project, while allowing multiple archives.
            con.execute(
                "INSERT INTO chat_conversations(id,project_id,repo,title,is_main) VALUES('c0000000000000003','proj-a','repo-a','Main',1)"
            )
            with self.assertRaises(sqlite3.IntegrityError):
                con.execute(
                    "INSERT INTO chat_conversations(id,project_id,repo,title,is_main) VALUES('c0000000000000004','proj-a','repo-a','Dup Main',1)"
                )

            # project_memory enforces 4,000-char cap at DB level too.
            with self.assertRaises(sqlite3.IntegrityError):
                con.execute(
                    "INSERT INTO project_memory(project_id,content,updated_at) VALUES('proj-a', ?, '2026-11-03T00:00:00')",
                    ("x" * (schema.PROJECT_MEMORY_MAX_CHARS + 1),),
                )

    def test_migrate_rewrite_skips_fts5_virtual_and_shadow_tables(self):
        with closing(sqlite3.connect(":memory:")) as con:
            con.row_factory = sqlite3.Row
            con.executescript(schema.SCHEMA)
            storage_db._migrate(con)
            con.execute(
                "INSERT INTO chat_conversations(id,project_id,repo,title,is_main) VALUES('c0000000000000001','p','r','t',1)"
            )
            con.execute(
                "INSERT INTO chat_messages(conversation_id,role,text,ts) VALUES('c0000000000000001','user','path /old/app/foo','2026-11-01T00:00:00')"
            )
            counts = migrate.rewrite(con, lambda s: s.replace("/old/app", "/new/app"), apply=True)
            self.assertEqual(counts.get("chat_messages.text"), 1)
            self.assertFalse(any(k.startswith("chat_messages_fts") for k in counts))
            # FTS trigger updated the index automatically when chat_messages was rewritten.
            hits = con.execute(
                "SELECT rowid FROM chat_messages_fts WHERE chat_messages_fts MATCH '\"/new/app/foo\"'"
            ).fetchall()
            self.assertEqual(len(hits), 1)


class ChatMainMemorySearchHTTPAndCLITest(unittest.TestCase):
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
            {"scope": "repo.alpha", "value": {"path": str(self.root), "github": "example/alpha"}},
            {"scope": "repo.beta", "value": {"path": str(self.root), "github": "example/beta"}},
            {"scope": "project.proj-a", "value": {"name": "Project A", "source": "github",
                                                  "repos": [{"repo": "alpha", "role": "app", "default": True}]}},
            {"scope": "project.proj-b", "value": {"name": "Project B", "source": "github",
                                                  "repos": [{"repo": "beta", "role": "app", "default": True}]}},
        ], actor="cli")
        self.con = storage_db.db()
        self.addCleanup(connection.close_db, self.con)

        self.srv = self.enterContext(ThreadingHTTPServer(("127.0.0.1", 0), server.H))
        threading.Thread(target=self.srv.serve_forever, args=(0.005,), daemon=True).start()
        self.addCleanup(self.srv.shutdown)

    def call(self, method: str, path: str, body=None, **headers):
        raw_body = None
        if body is not None:
            raw_body = json.dumps(body)
            headers["Content-Type"] = "application/json"
        with closing(http.client.HTTPConnection("127.0.0.1", self.srv.server_port, timeout=5)) as conn:
            conn.request(method, path, raw_body, headers)
            resp = conn.getresponse()
            data = resp.read()
            return resp.status, json.loads(data) if data else None

    def test_main_chat_autocreate_and_archive_preservation(self):
        # Seed existing legacy conversations (is_main=0) before requesting /api/chat/main.
        self.con.execute(
            "INSERT INTO chat_conversations(id,project_id,repo,title,created_at,updated_at,is_main) VALUES"
            "('c1111111111111111','proj-a','alpha','Old Thread 1','2026-11-01T00:00:00','2026-11-01T00:00:00',0),"
            "('c2222222222222222','proj-a','alpha','Old Thread 2','2026-11-02T00:00:00','2026-11-02T00:00:00',0)"
        )
        self.con.commit()

        # First GET /api/chat/main auto-creates a single main conversation.
        code, data = self.call("GET", "/api/chat/main?project=proj-a")
        self.assertEqual(code, 200)
        main_conv = data["conversation"]
        self.assertTrue(main_conv["is_main"])
        self.assertEqual(main_conv["project_id"], "proj-a")
        self.assertEqual(main_conv["repo"], "alpha")

        # Subsequent GET /api/chat/main returns the exact same main conversation.
        code2, data2 = self.call("GET", "/api/chat/main?project=proj-a")
        self.assertEqual(code2, 200)
        self.assertEqual(data2["conversation"]["id"], main_conv["id"])

        # Existing conversations remain intact as is_main=False archives alongside main.
        code3, list_data = self.call("GET", "/api/chat/conversations?project=proj-a")
        self.assertEqual(code3, 200)
        by_id = {c["id"]: c for c in list_data["conversations"]}
        self.assertEqual(set(by_id), {main_conv["id"], "c1111111111111111", "c2222222222222222"})
        self.assertTrue(by_id[main_conv["id"]]["is_main"])
        self.assertFalse(by_id["c1111111111111111"]["is_main"])
        self.assertFalse(by_id["c2222222222222222"]["is_main"])

        # /api/chat/messages also includes is_main boolean.
        code4, msg_data = self.call("GET", f"/api/chat/messages?id={main_conv['id']}")
        self.assertEqual(code4, 200)
        self.assertTrue(msg_data["conversation"]["is_main"])

        # Unknown project returns 404.
        code5, _ = self.call("GET", "/api/chat/main?project=unknown-proj")
        self.assertEqual(code5, 404)

    def test_project_memory_get_put_cap_and_reset(self):
        # Empty default when unset.
        code, data = self.call("GET", "/api/chat/memory?project=proj-a")
        self.assertEqual(code, 200)
        self.assertEqual(data["project_id"], "proj-a")
        self.assertEqual(data["content"], "")
        self.assertIsNone(data["updated_at"])
        self.assertEqual(data["max_length"], 4000)

        # Save valid memory (exact 4,000-char boundary succeeds).
        exact = "가" * 4000
        code, put_data = self.call("PUT", "/api/chat/memory", {"project": "proj-a", "content": exact})
        self.assertEqual(code, 200)
        self.assertTrue(put_data["ok"])
        self.assertEqual(put_data["content"], exact)
        self.assertEqual(put_data["updated_by"], "Owner")
        self.assertIsNotNone(put_data["updated_at"])

        # GET returns saved memory.
        code, get_data = self.call("GET", "/api/chat/memory?project=proj-a")
        self.assertEqual(code, 200)
        self.assertEqual(get_data["content"], exact)
        self.assertEqual(get_data["updated_by"], "Owner")

        # Exceeding 4,000 chars returns 400 and leaves previous content intact.
        code, err = self.call("PUT", "/api/chat/memory", {"project": "proj-a", "content": "가" * 4001})
        self.assertEqual(code, 400)
        self.assertIn("4,000", err["error"])
        _, still_data = self.call("GET", "/api/chat/memory?project=proj-a")
        self.assertEqual(still_data["content"], exact)

        # Missing content field returns 400 and does NOT silently wipe memory.
        code, missing_err = self.call("PUT", "/api/chat/memory", {"project": "proj-a"})
        self.assertEqual(code, 400)
        self.assertIn("content", missing_err["error"])
        _, still_after_missing = self.call("GET", "/api/chat/memory?project=proj-a")
        self.assertEqual(still_after_missing["content"], exact)

        # Empty string resets memory cleanly.
        code, reset_data = self.call("PUT", "/api/chat/memory", {"project": "proj-a", "content": ""})
        self.assertEqual(code, 200)
        self.assertEqual(reset_data["content"], "")

        # Unknown project returns 404 on GET and 400 on PUT.
        self.assertEqual(self.call("GET", "/api/chat/memory?project=no-such")[0], 404)
        self.assertEqual(self.call("PUT", "/api/chat/memory", {"project": "no-such", "content": "hi"})[0], 400)

    def test_chat_search_http_and_cli(self):
        # Create main + archive in proj-a, and a conversation in proj-b.
        _, main_resp = self.call("GET", "/api/chat/main?project=proj-a")
        main_id = main_resp["conversation"]["id"]
        archive_id = "caaaaaaaaaaaaaaaa"
        other_id = "cbbbbbbbbbbbbbbbb"
        self.con.execute(
            "INSERT INTO chat_conversations(id,project_id,repo,title,created_at,updated_at,is_main) VALUES"
            "(?,'proj-a','alpha','Archive Decision','2026-11-01T00:00:00','2026-11-01T00:00:00',0),"
            "(?,'proj-b','beta','Other Project Chat','2026-11-01T00:00:00','2026-11-01T00:00:00',1)",
            (archive_id, other_id),
        )
        self.con.execute(
            "INSERT INTO chat_messages(conversation_id,role,text,ts,finished_at) VALUES"
            "(?,'user','TOOTHPASTE-480 백엔드 아키텍처 결정: FTS5 사용','2026-11-01T10:00:00',NULL),"
            "(?,'assistant','아카이브 대화에서 /api/chat/search 스펙을 확정했습니다','2026-11-02T10:00:00','2026-11-02T10:01:00'),"
            "(?,'user','다른 프로젝트의 TOOTHPASTE-480 언급은 노출되면 안 됨','2026-11-03T10:00:00',NULL)",
            (main_id, archive_id, other_id),
        )
        self.con.commit()

        # HTTP search returns both main and archive hits for proj-a, never proj-b.
        qs = urlencode({"project": "proj-a", "q": "TOOTHPASTE-480", "limit": "10"})
        code, res = self.call("GET", f"/api/chat/search?{qs}")
        self.assertEqual(code, 200)
        self.assertEqual(len(res["results"]), 1)
        hit = res["results"][0]
        self.assertEqual(hit["conversation_id"], main_id)
        self.assertFalse(hit["is_archive"])
        self.assertTrue(hit["is_main"])
        self.assertIn("<mark>TOOTHPASTE-480</mark>", hit["snippet"])
        self.assertEqual(hit["ts"], "2026-11-01T10:00:00")

        # Archive message search with special chars (/api/chat/search).
        qs2 = urlencode({"project": "proj-a", "q": "/api/chat/search"})
        code2, res2 = self.call("GET", f"/api/chat/search?{qs2}")
        self.assertEqual(code2, 200)
        self.assertEqual(len(res2["results"]), 1)
        self.assertEqual(res2["results"][0]["conversation_id"], archive_id)
        self.assertTrue(res2["results"][0]["is_archive"])
        self.assertFalse(res2["results"][0]["is_main"])
        self.assertEqual(res2["results"][0]["ts"], "2026-11-02T10:01:00")

        # Invalid limit returns 400; blank/punctuation/NUL queries never crash.
        self.assertEqual(self.call("GET", "/api/chat/search?project=proj-a&q=test&limit=0")[0], 400)
        code3, empty_res = self.call("GET", "/api/chat/search?project=proj-a&q=???")
        self.assertEqual(code3, 200)
        self.assertEqual(empty_res["results"], [])
        code_nul, nul_res = self.call("GET", "/api/chat/search?" + urlencode({"project": "proj-a", "q": "FTS5\x00사용"}))
        self.assertEqual(code_nul, 200)
        self.assertEqual(len(nul_res["results"]), 1)

        # HTML in message text is escaped while <mark> highlight tags are preserved.
        self.con.execute(
            "INSERT INTO chat_messages(conversation_id,role,text,ts) VALUES(?,'user','<script>alert(1)</script> xss_probe','2026-11-04T00:00:00')",
            (main_id,),
        )
        self.con.commit()
        code_xss, xss_res = self.call("GET", "/api/chat/search?project=proj-a&q=xss_probe")
        self.assertEqual(code_xss, 200)
        self.assertIn("&lt;script&gt;", xss_res["results"][0]["snippet"])
        self.assertIn("<mark>xss_probe</mark>", xss_res["results"][0]["snippet"])

        # CLI `tp chat search` with --project and --json.
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            cli.main(["chat", "search", "TOOTHPASTE-480", "--project", "proj-a", "--limit", "5", "--json"])
        cli_json = json.loads(buf.getvalue())
        self.assertEqual(cli_json["project_id"], "proj-a")
        self.assertEqual(len(cli_json["results"]), 1)
        self.assertEqual(cli_json["results"][0]["conversation_id"], main_id)

        # CLI `tp chat search` infers project from TP_CHAT_ID when --project is omitted.
        buf2 = io.StringIO()
        with mock.patch.dict(os.environ, TP_CHAT_ID=main_id), contextlib.redirect_stdout(buf2):
            cli.main(["chat", "search", "/api/chat/search"])
        out_text = buf2.getvalue()
        self.assertIn("[아카이브]", out_text)
        self.assertIn(archive_id, out_text)
        self.assertIn("[api/chat/search]", out_text)

        # CLI `tp chat search` without --project or TP_CHAT_ID searches across all projects.
        buf3 = io.StringIO()
        with mock.patch.dict(os.environ, {}, clear=False), contextlib.redirect_stdout(buf3):
            os.environ.pop("TP_CHAT_ID", None)
            cli.main(["chat", "search", "TOOTHPASTE-480", "--json"])
        all_json = json.loads(buf3.getvalue())
        self.assertEqual({r["project_id"] for r in all_json["results"]}, {"proj-a", "proj-b"})

    def test_put_memory_enforces_auth_and_csrf_in_docker_mode(self):
        with mock.patch.dict(os.environ, TP_MODE="docker", TP_ORG="example", TP_ADMINS="owner"):
            # Unauthenticated same-origin PUT is rejected with 401.
            code, _ = self.call(
                "PUT",
                "/api/chat/memory",
                {"project": "proj-a", "content": "nope"},
                Host=f"127.0.0.1:{self.srv.server_port}",
                Origin=f"http://127.0.0.1:{self.srv.server_port}",
            )
            self.assertEqual(code, 401)
            # Cross-origin PUT without Bearer is rejected with 403.
            code_csrf, _ = self.call(
                "PUT",
                "/api/chat/memory",
                {"project": "proj-a", "content": "nope"},
                Host=f"127.0.0.1:{self.srv.server_port}",
                Origin="https://evil.example",
            )
            self.assertEqual(code_csrf, 403)


if __name__ == "__main__":
    unittest.main()
