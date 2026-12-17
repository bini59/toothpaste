"""TOOTHPASTE-481: session auto/manual reset, single-call compaction memory update, and chat-only memory injection."""
from __future__ import annotations

import http.client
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

import _fast_db
from ticket_pilot import chat as CH
from ticket_pilot import config, dispatch, runtime, server
from ticket_pilot.storage import config_io, connection, schema
from ticket_pilot.storage import db as storage_db


class CompactionSummaryParsingTest(unittest.TestCase):
    def test_extracts_handoff_and_memory_and_truncates_over_4000_chars(self):
        oversized = ("메모리 항목 라인\n" * 600).strip()
        self.assertGreater(len(oversized), CH.MEMORY_MAX_CHARS)
        raw = f"<handoff>\n단기 작업 요약\n</handoff>\n<project_memory>\n{oversized}\n</project_memory>"
        handoff, memory = CH.parse_compaction_summary(raw)
        self.assertEqual(handoff, "단기 작업 요약")
        self.assertIsNotNone(memory)
        assert memory is not None
        self.assertLessEqual(len(memory), CH.MEMORY_MAX_CHARS)
        self.assertTrue(memory.startswith("메모리 항목 라인"))

    def test_plain_text_or_empty_memory_tag_returns_none_memory(self):
        handoff, memory = CH.parse_compaction_summary("legacy plain handoff")
        self.assertEqual(handoff, "legacy plain handoff")
        self.assertIsNone(memory)

        handoff2, memory2 = CH.parse_compaction_summary("<handoff>only handoff</handoff><project_memory>   </project_memory>")
        self.assertEqual(handoff2, "only handoff")
        self.assertIsNone(memory2)


class ChatResetMigrationTest(unittest.TestCase):
    def test_v2_db_migrates_to_v3_allowing_reset_role_and_keeps_fts(self):
        with closing(sqlite3.connect(":memory:")) as con:
            con.row_factory = sqlite3.Row
            # Simulate a v2 DB whose chat_messages CHECK predates 'reset'.
            v2_schema = schema.SCHEMA.replace(
                "CHECK (role IS NULL OR role IN ('user', 'assistant', 'compaction', 'reset'))",
                "CHECK (role IS NULL OR role IN ('user', 'assistant', 'compaction'))",
            )
            con.executescript(v2_schema)
            con.execute("PRAGMA user_version = 2")
            con.execute("INSERT INTO chat_conversations(id, repo, title) VALUES('c1', 'alpha', 'Main')")
            con.execute("INSERT INTO chat_messages(conversation_id, role, text, ts) VALUES('c1', 'user', 'hello fts', '2026-11-01T00:00:00')")
            con.commit()

            storage_db._migrate(con)

            self.assertEqual(con.execute("PRAGMA user_version").fetchone()[0], schema.SCHEMA_VERSION)
            con.execute(
                "INSERT INTO chat_messages(conversation_id, role, text, ts, finished_at) "
                "VALUES('c1', 'reset', '새 세션으로 시작했어요', '2026-11-01T00:01:00', '2026-11-01T00:01:00')"
            )
            con.commit()
            # FTS triggers remain active and index user/assistant only (not reset).
            hits = con.execute("SELECT rowid FROM chat_messages_fts WHERE chat_messages_fts MATCH '\"hello\"'").fetchall()
            self.assertEqual(len(hits), 1)
            reset_hits = con.execute("SELECT rowid FROM chat_messages_fts WHERE chat_messages_fts MATCH '\"세션으로\"'").fetchall()
            self.assertEqual(reset_hits, [])


class ChatResetAutoCompactionAndMemoryInjectionTest(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        _fast_db.seed_empty_db(self.root / "tp.db")
        self.enterContext(mock.patch.dict(os.environ, TP_MODE="host"))
        self.enterContext(mock.patch.object(runtime, "DB_PATH", self.root / "tp.db"))
        self.enterContext(mock.patch.object(connection, "_main_connections", {}))
        self.enterContext(mock.patch.object(server, "ROOT", self.root))
        self.enterContext(mock.patch.object(CH, "DATA", self.root))
        self.enterContext(mock.patch.object(CH, "UPLOADS", self.root / "chat-uploads"))
        self.enterContext(mock.patch.object(config, "backup_dir", return_value=self.root / "backups"))
        config_io.config_cache_clear()
        self.addCleanup(config_io.config_cache_clear)
        config.update_many([
            {"scope": "global", "value": {"owner_name": "Owner", "asana_enabled": False, "agent": "claude"}},
            {"scope": "repo.alpha", "value": {"path": str(self.root), "github": "example/alpha"}},
            {"scope": "project.proj-a", "value": {"name": "Project A", "source": "github",
                                                  "repos": [{"repo": "alpha", "role": "app", "default": True}]}},
        ], actor="cli")
        self.con = storage_db.db()
        self.addCleanup(connection.close_db, self.con)

        self.launch = self.enterContext(mock.patch.object(CH.R, "launch", return_value="1 /tmp/chat-turn.log"))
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

    def _finish_turn(self, conv_id: str, sid: str, reply: str = "ok", context_tokens: int = 10_000, tool: str = "claude"):
        with mock.patch.object(CH.R, "agent_state", return_value=(False, 0)), \
             mock.patch.object(CH.R, "last_message", return_value=reply), \
             mock.patch.object(CH.R, "session", return_value=(tool, sid)), \
             mock.patch.object(CH.R, "turn_usage", return_value=(context_tokens, 0, 0, 50, context_tokens)):
            return CH.messages(conv_id)

    def test_manual_reset_by_project_and_id_injects_memory_once_on_next_new_session(self):
        CH.set_memory("proj-a", "아키텍처 결정: SQLite FTS5와 단일 메인 채팅 사용", updated_by="Owner")
        main = CH.main_conversation("proj-a")
        cid = main["id"]

        # First turn of a fresh main session injects project_memory and tp chat search hint once.
        CH.send(cid, "첫 질문")
        self.assertIsNone(self.launch.call_args.kwargs["resume"])
        first_prompt = self.launch.call_args.args[1]
        self.assertIn("아키텍처 결정: SQLite FTS5와 단일 메인 채팅 사용", first_prompt)
        self.assertIn('chat search "<query>"', first_prompt)
        self._finish_turn(cid, "sid-1")

        # Second turn resumes sid-1 and MUST NOT re-inject project_memory or search hint.
        CH.send(cid, "두번째 질문")
        self.assertEqual(self.launch.call_args.kwargs["resume"], "sid-1")
        second_prompt = self.launch.call_args.args[1]
        self.assertNotIn("아키텍처 결정: SQLite FTS5와 단일 메인 채팅 사용", second_prompt)
        self.assertNotIn('chat search "<query>"', second_prompt)
        self._finish_turn(cid, "sid-1")

        # Manual POST /api/chat/reset by project clears session and records role='reset' marker.
        code, res = self.call("POST", "/api/chat/reset", {"project": "proj-a"})
        self.assertEqual(code, 200)
        self.assertTrue(res["ok"])
        self.assertEqual(res["id"], cid)
        thread = CH.messages(cid)
        self.assertIsNone(thread["conversation"]["session"])
        self.assertEqual(thread["messages"][-1]["role"], "reset")
        self.assertEqual(thread["messages"][-1]["text"], CH.RESET_DEFAULT_TEXT)

        # Next turn starts a brand new session and injects project_memory once again.
        CH.send(cid, "리셋 후 첫 질문")
        self.assertIsNone(self.launch.call_args.kwargs["resume"])
        after_reset_prompt = self.launch.call_args.args[1]
        self.assertIn("아키텍처 결정: SQLite FTS5와 단일 메인 채팅 사용", after_reset_prompt)
        self.assertIn('chat search "<query>"', after_reset_prompt)
        self._finish_turn(cid, "sid-2")

        # Resuming sid-2 does NOT re-inject project_memory.
        CH.send(cid, "리셋 후 두번째 질문")
        self.assertEqual(self.launch.call_args.kwargs["resume"], "sid-2")
        self.assertNotIn("아키텍처 결정: SQLite FTS5와 단일 메인 채팅 사용", self.launch.call_args.args[1])
        self._finish_turn(cid, "sid-2")

        # Reset by conversation id also works; missing both project and id returns 400.
        code_id, res_id = self.call("POST", "/api/chat/reset", {"id": cid})
        self.assertEqual(code_id, 200)
        self.assertEqual(res_id["id"], cid)
        self.assertEqual(self.call("POST", "/api/chat/reset", {})[0], 400)

    def test_idle_token_threshold_compaction_updates_memory_in_single_call_and_injects_once(self):
        with mock.patch.object(CH, "now", return_value="2026-11-18T11:00:00+00:00"):
            CH.set_memory("proj-a", "기존 메모리: v1 규칙", updated_by="Owner")
        main = CH.main_conversation("proj-a")
        cid = main["id"]

        # Seed a Claude main session at 60,000 tokens (default threshold).
        self.con.execute(
            "UPDATE chat_conversations SET session='sid-old', tool='claude', updated_at='2026-11-18T12:00:00+00:00' WHERE id=?",
            (cid,),
        )
        self.con.execute("INSERT INTO chat_messages(conversation_id,role,text,ts) VALUES(?,'user','질문','2026-11-18T11:59:00+00:00')", (cid,))
        self.con.execute(
            "INSERT INTO chat_messages(conversation_id,role,text,ts,finished_at,context_tokens,claude_session_id) "
            "VALUES(?,'assistant','답변','2026-11-18T12:00:00+00:00','2026-11-18T12:00:00+00:00',60000,'sid-old')",
            (cid,),
        )
        self.con.commit()

        # At 50 minutes idle with 60,000 tokens, compact_idle launches ONE /compact call containing existing memory.
        with mock.patch.object(CH, "now", return_value="2026-11-18T12:50:00+00:00"):
            CH.compact_idle(self.con)
        self.launch.assert_called_once()
        compact_prompt = self.launch.call_args.args[1]
        self.assertTrue(compact_prompt.startswith("/compact "))
        self.assertIn("기존 메모리: v1 규칙", compact_prompt)

        # Finalize compaction with structured <handoff> + <project_memory> response (over 4,000 chars gets safely truncated).
        updated_mem_body = "새 메모리: v2 규칙 확정\n" + ("세부 정책 메모\n" * 600)
        raw_compaction = f"<handoff>\n단기 핸드오프: PR #481 진행 중\n</handoff>\n<project_memory>\n{updated_mem_body}\n</project_memory>"
        with mock.patch.object(CH.R, "agent_state", return_value=(False, 0)), \
             mock.patch.object(CH.R, "compacted_summary", return_value=raw_compaction), \
             mock.patch.object(CH.R, "compacted_usage", return_value=(100, 200, 50, 40, 350)):
            thread = CH.messages(cid)

        # No additional LLM call was made; session cleared; project_memory updated and capped at 4,000 chars.
        self.launch.assert_called_once()
        self.assertIsNone(thread["conversation"]["session"])
        mem = CH.get_memory("proj-a")
        self.assertEqual(mem["updated_by"], "compaction")
        self.assertTrue(mem["content"].startswith("새 메모리: v2 규칙 확정"))
        self.assertLessEqual(len(mem["content"]), CH.MEMORY_MAX_CHARS)

        # Next turn starts fresh with BOTH updated project_memory and short-term handoff, once.
        CH.send(cid, "이어서 진행하자")
        self.assertIsNone(self.launch.call_args.kwargs["resume"])
        next_prompt = self.launch.call_args.args[1]
        self.assertIn("새 메모리: v2 규칙 확정", next_prompt)
        self.assertIn("단기 핸드오프: PR #481 진행 중", next_prompt)
        self.assertIn('chat search "<query>"', next_prompt)
        self._finish_turn(cid, "sid-new")

        # Following resumed turn does NOT re-inject memory or handoff.
        CH.send(cid, "추가 질문")
        self.assertEqual(self.launch.call_args.kwargs["resume"], "sid-new")
        resumed_prompt = self.launch.call_args.args[1]
        self.assertNotIn("새 메모리: v2 규칙 확정", resumed_prompt)
        self.assertNotIn("단기 핸드오프: PR #481 진행 중", resumed_prompt)

    def test_compaction_failure_or_unstructured_response_preserves_existing_memory(self):
        CH.set_memory("proj-a", "보존되어야 하는 기존 메모리", updated_by="Owner")
        main = CH.main_conversation("proj-a")
        cid = main["id"]
        self.con.execute(
            "UPDATE chat_conversations SET session='sid-fail', tool='claude', updated_at='2026-11-18T12:00:00+00:00' WHERE id=?",
            (cid,),
        )
        self.con.execute(
            "INSERT INTO chat_messages(conversation_id,role,text,ts,finished_at,context_tokens,claude_session_id) "
            "VALUES(?,'assistant','답변','2026-11-18T12:00:00+00:00','2026-11-18T12:00:00+00:00',70000,'sid-fail')",
            (cid,),
        )
        self.con.commit()

        with mock.patch.object(CH, "now", return_value="2026-11-18T12:50:00+00:00"):
            CH.compact_idle(self.con)

        # Compaction exits non-zero -> existing memory and session remain intact.
        with mock.patch.object(CH.R, "agent_state", return_value=(False, 1)), \
             mock.patch.object(CH.R, "compacted_summary", return_value="<project_memory>broken</project_memory>"):
            CH.messages(cid)
        self.assertEqual(CH.get_memory("proj-a")["content"], "보존되어야 하는 기존 메모리")
        self.assertEqual(
            self.con.execute("SELECT session FROM chat_conversations WHERE id=?", (cid,)).fetchone()[0],
            "sid-fail",
        )

    def test_manual_memory_edit_during_inflight_compaction_is_not_clobbered(self):
        with mock.patch.object(CH, "now", return_value="2026-11-18T11:00:00+00:00"):
            CH.set_memory("proj-a", "초기 메모리", updated_by="Owner")
        main = CH.main_conversation("proj-a")
        cid = main["id"]
        self.con.execute(
            "UPDATE chat_conversations SET session='sid-race', tool='claude', updated_at='2026-11-18T12:00:00+00:00' WHERE id=?",
            (cid,),
        )
        self.con.execute(
            "INSERT INTO chat_messages(conversation_id,role,text,ts,finished_at,context_tokens,claude_session_id) "
            "VALUES(?,'assistant','답변','2026-11-18T12:00:00+00:00','2026-11-18T12:00:00+00:00',70000,'sid-race')",
            (cid,),
        )
        self.con.commit()

        with mock.patch.object(CH, "now", return_value="2026-11-18T12:50:00+00:00"):
            CH.compact_idle(self.con)
        # User edits project_memory while compaction is still running.
        with mock.patch.object(CH, "now", return_value="2026-11-18T12:51:00+00:00"):
            CH.set_memory("proj-a", "사용자가 방금 수동 수정한 최신 메모리", updated_by="Owner")

        raw = "<handoff>handoff ok</handoff><project_memory>stale compaction rewrite</project_memory>"
        with mock.patch.object(CH, "now", return_value="2026-11-18T12:52:00+00:00"), \
             mock.patch.object(CH.R, "agent_state", return_value=(False, 0)), \
             mock.patch.object(CH.R, "compacted_summary", return_value=raw), \
             mock.patch.object(CH.R, "compacted_usage", return_value=(10, 0, 0, 5, 10)):
            CH.messages(cid)
        self.assertEqual(CH.get_memory("proj-a")["content"], "사용자가 방금 수동 수정한 최신 메모리")

    def test_configurable_token_threshold_and_non_claude_auto_reset(self):
        # Lower threshold to 30,000 tokens via global.chat.compact_min_tokens.
        config.set_path("global.chat.compact_min_tokens", 30_000, actor="cli")
        CH.set_memory("proj-a", "코덱스 프로젝트 상시 메모리", updated_by="Owner")
        main = CH.main_conversation("proj-a")
        cid = main["id"]

        self.con.execute(
            "UPDATE chat_conversations SET session='codex-sid-1', tool='codex', updated_at='2026-11-18T12:00:00+00:00' WHERE id=?",
            (cid,),
        )
        self.con.execute(
            "INSERT INTO chat_messages(conversation_id,role,text,ts,finished_at,context_tokens) "
            "VALUES(?,'assistant','답변','2026-11-18T12:00:00+00:00','2026-11-18T12:00:00+00:00',35000)",
            (cid,),
        )
        self.con.commit()

        with mock.patch.object(CH, "now", return_value="2026-11-18T12:50:00+00:00"):
            CH.compact_idle(self.con)

        # Non-Claude idle session over threshold is auto-reset with a role='reset' marker without launching /compact.
        self.launch.assert_not_called()
        thread = CH.messages(cid)
        self.assertIsNone(thread["conversation"]["session"])
        self.assertEqual(thread["messages"][-1]["role"], "reset")

        # Next turn starts fresh and injects project_memory once.
        CH.send(cid, "새 코덱스 턴")
        self.assertIsNone(self.launch.call_args.kwargs["resume"])
        self.assertIn("코덱스 프로젝트 상시 메모리", self.launch.call_args.args[1])

    def test_ticket_agent_brief_does_not_inject_project_memory(self):
        secret_mem = "CHAT_ONLY_MEMORY_SENTINEL_481"
        CH.set_memory("proj-a", secret_mem, updated_by="Owner")
        ticket = {
            "gid": "gh:example/alpha#99",
            "key": "ALPHA-99",
            "name": "Fix bug",
            "url": "https://github.com/example/alpha/issues/99",
            "project_gid": None,
            "project_name": "Project A",
            "section": "",
            "parent_gid": None,
            "parent_name": None,
            "due_on": None,
            "notes": "Ticket body only",
            "deps_json": "[]",
            "in_milestone": 0,
        }
        repo = {"repo": "alpha", "role": "app", "note": "", "project_id": "proj-a"}
        with mock.patch.object(dispatch, "gh_json", return_value={"comments": []}):
            work_prompt = dispatch.build_brief(self.con, ticket, repo)
        self.assertNotIn(secret_mem, work_prompt)
        self.assertNotIn("<project_memory>", work_prompt)


if __name__ == "__main__":
    unittest.main()
