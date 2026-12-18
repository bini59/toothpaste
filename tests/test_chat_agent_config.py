"""TOOTHPASTE-521: global.agents.chat separation, per-conversation agent API, session/model transitions, and /btw."""
from __future__ import annotations

import http.client
import json
import os
import sqlite3
import tempfile
import threading
import unittest
from contextlib import closing
from datetime import datetime, timezone
from pathlib import Path
from unittest import mock

import _fast_db
from ticket_pilot import chat as CH
from ticket_pilot import config, runner, runtime, server
from ticket_pilot.effects import VirtualClock
from ticket_pilot.storage import config_io, connection, schema
from ticket_pilot.storage import db as storage_db


class ChatAgentMigrationTest(unittest.TestCase):
    def test_migration_adds_agent_json_and_preserves_existing_conversations(self):
        with closing(sqlite3.connect(":memory:")) as con:
            con.row_factory = sqlite3.Row
            con.executescript(schema.SCHEMA)
            con.execute("ALTER TABLE chat_conversations ADD COLUMN project_id TEXT")
            con.execute("ALTER TABLE chat_conversations ADD COLUMN read_id INTEGER")
            con.execute("ALTER TABLE chat_conversations ADD COLUMN is_main INTEGER NOT NULL DEFAULT 0")
            con.execute(
                "INSERT INTO chat_conversations(id,project_id,repo,title,tool,created_at,updated_at,is_main) "
                "VALUES('c0000000000000001','proj-a','repo-a','Legacy','claude','2026-12-01T00:00:00','2026-12-01T00:00:00',1)"
            )
            con.commit()

            storage_db._migrate(con)
            cols = {r[1] for r in con.execute("PRAGMA table_info(chat_conversations)")}
            self.assertIn("agent_json", cols)
            row = con.execute("SELECT id, agent_json FROM chat_conversations WHERE id='c0000000000000001'").fetchone()
            self.assertIsNone(row["agent_json"])

            # Idempotent re-run
            storage_db._migrate(con)
            row2 = con.execute("SELECT id, agent_json FROM chat_conversations WHERE id='c0000000000000001'").fetchone()
            self.assertIsNone(row2["agent_json"])


class ChatAgentConfigAndAPITest(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        _fast_db.seed_empty_db(self.root / "tp.db")
        self.enterContext(mock.patch.dict(os.environ, TP_MODE="host"))
        self.enterContext(mock.patch.object(runtime, "DB_PATH", self.root / "tp.db"))
        self.enterContext(mock.patch.object(connection, "_main_connections", {}))
        self.enterContext(mock.patch.object(server, "ROOT", self.root))
        self.enterContext(mock.patch.object(CH, "DATA", self.root))
        self.enterContext(mock.patch.object(CH, "UPLOADS", self.root / "chat-uploads"))
        self.enterContext(mock.patch.object(CH, "_BTW_THREADS", {}))
        self.enterContext(mock.patch.object(config, "backup_dir", return_value=self.root / "backups"))
        config_io.config_cache_clear()
        self.addCleanup(config_io.config_cache_clear)

        self.clock = VirtualClock(datetime(2026, 12, 18, 2, 0, 0, tzinfo=timezone.utc))
        self.enterContext(mock.patch("ticket_pilot.effects.active_clock", return_value=self.clock))
        self.enterContext(mock.patch("ticket_pilot.storage.records.active_clock", return_value=self.clock))
        self.enterContext(mock.patch.object(CH, "active_clock", return_value=self.clock))

        # Repo has ticket work agent = codex/gpt-5; global default = codex; global.agents.chat = claude/sonnet/medium.
        config.update_many([
            {
                "scope": "global",
                "value": {
                    "owner_name": "Owner",
                    "asana_enabled": False,
                    "agent": "codex",
                    "agents": {
                        "work": {"tool": "codex", "model": "gpt-5", "effort": "high"},
                        "chat": {"tool": "claude", "model": "sonnet", "effort": "medium"},
                    },
                },
            },
            {
                "scope": "repo.alpha",
                "value": {
                    "path": str(self.root),
                    "github": "example/alpha",
                    "agent": {"tool": "codex", "model": "gpt-5", "effort": "high"},
                },
            },
            {
                "scope": "project.proj-a",
                "value": {
                    "name": "Alpha Project",
                    "source": "github",
                    "repos": [{"repo": "alpha", "role": "app", "default": True}],
                },
            },
        ], actor="cli")

        self.con = storage_db.db()
        self.addCleanup(connection.close_db, self.con)

        self.srv = self.enterContext(server.DashboardHTTPServer(("127.0.0.1", 0), server.H))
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

    def test_global_agents_chat_read_write_via_http_and_cli_config(self):
        code, cfg = self.call("GET", "/api/config")
        self.assertEqual(code, 200)
        self.assertEqual(
            cfg["config"]["global"]["agents"]["chat"],
            {"tool": "claude", "model": "sonnet", "effort": "medium"},
        )

        # PUT /api/config updates global.agents.chat independently of global.agents.work
        updated_global = {
            **cfg["config"]["global"],
            "agents": {
                **cfg["config"]["global"]["agents"],
                "chat": {"tool": "claude", "model": "opus", "effort": "high", "ultracode": True},
            },
        }
        code, res = self.call("PUT", "/api/config", {"scope": "global", "value": updated_global})
        self.assertEqual(code, 200)
        self.assertTrue(res["ok"])
        self.assertEqual(
            config.get("global.agents.chat"),
            {"tool": "claude", "model": "opus", "effort": "high", "ultracode": True},
        )
        self.assertEqual(
            config.get("global.agents.work"),
            {"tool": "codex", "model": "gpt-5", "effort": "high"},
        )

        # tp config set path works for global.agents.chat
        config.set_path("global.agents.chat", {"tool": "codex", "model": "gpt-5.4", "effort": "low"}, actor="cli")
        self.assertEqual(
            config.get("global.agents.chat"),
            {"tool": "codex", "model": "gpt-5.4", "effort": "low"},
        )

        # Invalid global.agents.chat (ultracode on codex) is rejected
        with self.assertRaises(config.ConfigError):
            config.set_path("global.agents.chat", {"tool": "codex", "ultracode": True}, actor="cli")

    def test_conversation_defaults_explicit_override_and_serialization(self):
        # Main conversation inherits global.agents.chat dynamically (agent=None, effective_agent=chat card)
        code, main_data = self.call("GET", "/api/chat/main?project=proj-a")
        self.assertEqual(code, 200)
        main_conv = main_data["conversation"]
        self.assertIsNone(main_conv["agent"])
        self.assertEqual(
            main_conv["effective_agent"],
            {"tool": "claude", "model": "sonnet", "effort": "medium", "ultracode": False},
        )
        self.assertNotIn("agent_json", main_conv)

        # POST /api/chat/new without agent inherits global.agents.chat
        code, new_default = self.call("POST", "/api/chat/new", {"project": "proj-a"})
        self.assertEqual(code, 200)
        cid_default = new_default["id"]

        # POST /api/chat/new with explicit agent stores override
        code, new_custom = self.call(
            "POST",
            "/api/chat/new",
            {"project": "proj-a", "agent": {"tool": "claude", "model": "opus", "effort": "high"}},
        )
        self.assertEqual(code, 200)
        cid_custom = new_custom["id"]

        # Invalid agent on /api/chat/new returns 400
        code, err = self.call(
            "POST",
            "/api/chat/new",
            {"project": "proj-a", "agent": {"tool": "codex", "ultracode": True}},
        )
        self.assertEqual(code, 400)
        self.assertIn("ultracode", err["error"])

        # /api/chat/conversations and /api/chat/messages return agent & effective_agent
        code, convs_data = self.call("GET", "/api/chat/conversations?project=proj-a")
        self.assertEqual(code, 200)
        by_id = {c["id"]: c for c in convs_data["conversations"]}
        self.assertIsNone(by_id[cid_default]["agent"])
        self.assertEqual(by_id[cid_default]["effective_agent"]["model"], "sonnet")
        self.assertEqual(
            by_id[cid_custom]["agent"],
            {"tool": "claude", "model": "opus", "effort": "high"},
        )
        self.assertEqual(
            by_id[cid_custom]["effective_agent"],
            {"tool": "claude", "model": "opus", "effort": "high", "ultracode": False},
        )

        code, msgs_data = self.call("GET", f"/api/chat/messages?id={cid_custom}")
        self.assertEqual(code, 200)
        self.assertEqual(msgs_data["conversation"]["agent"], {"tool": "claude", "model": "opus", "effort": "high"})
        self.assertEqual(msgs_data["conversation"]["effective_agent"]["model"], "opus")
        self.assertNotIn("agent_json", msgs_data["conversation"])

        # /api/projects reports chat agent (not repo ticket work agent)
        code, proj_data = self.call("GET", "/api/projects")
        self.assertEqual(code, 200)
        proj_a = next(p for p in proj_data["projects"] if p["id"] == "proj-a")
        self.assertEqual(proj_a["agent"], "claude sonnet/medium")

    def test_send_uses_chat_agent_keeps_session_on_model_change_and_hands_off_on_tool_switch(self):
        code, main_data = self.call("GET", "/api/chat/main?project=proj-a")
        self.assertEqual(code, 200)
        cid = main_data["conversation"]["id"]

        launched: list[dict] = []

        def fake_launch(cwd, prompt, tag, **kwargs):
            resolved = runner.resolve(kwargs.get("agent"), kwargs.get("role", "work"))
            launched.append({"prompt": prompt, "resolved": resolved, **kwargs})
            idx = len(launched)
            log = self.root / f"turn-{idx}.log"
            log.write_text("", encoding="utf-8")
            Path(f"{log}.json").write_text(json.dumps({"agent": resolved["tool"], "model": resolved["model"]}))
            return f"{30000 + idx} {log}"

        # Turn 1: no override -> uses global.agents.chat (claude/sonnet/medium), NOT repo.alpha.agent (codex/gpt-5)
        with mock.patch.object(runner, "launch", side_effect=fake_launch):
            code, res1 = self.call("POST", "/api/chat/send", {"id": cid, "text": "첫 번째 질문"})
        self.assertEqual(code, 200)
        self.assertEqual(launched[0]["role"], "chat")
        self.assertIsNone(launched[0]["agent"])
        self.assertEqual(
            launched[0]["resolved"],
            {"tool": "claude", "model": "sonnet", "effort": "medium", "ultracode": False},
        )
        self.assertIsNone(launched[0]["resume"])

        # Finalize Turn 1 with a Claude session ID
        self.con.execute(
            "UPDATE chat_messages SET text='첫 번째 답변', failed=0, finished_at='2026-12-18T02:01:00+00:00' WHERE id=?",
            (res1["turn"],),
        )
        self.con.execute("UPDATE chat_conversations SET session='claude-sid-1', tool='claude' WHERE id=?", (cid,))
        self.con.commit()

        # Change model/effort within the same tool (claude sonnet -> claude opus/high) via POST /api/chat/agent
        code, upd = self.call(
            "POST",
            "/api/chat/agent",
            {"id": cid, "agent": {"tool": "claude", "model": "opus", "effort": "high"}},
        )
        self.assertEqual(code, 200)
        self.assertEqual(upd["conversation"]["agent"], {"tool": "claude", "model": "opus", "effort": "high"})
        self.assertEqual(upd["conversation"]["effective_agent"]["model"], "opus")

        # Turn 2: same tool -> resumes existing Claude session while applying new model/effort
        with mock.patch.object(runner, "launch", side_effect=fake_launch):
            code, res2 = self.call("POST", "/api/chat/send", {"id": cid, "text": "오퍼스로 이어서 답변해 줘"})
        self.assertEqual(code, 200)
        self.assertEqual(launched[1]["role"], "chat")
        self.assertEqual(launched[1]["resume"], "claude-sid-1")
        self.assertEqual(
            launched[1]["resolved"],
            {"tool": "claude", "model": "opus", "effort": "high", "ultracode": False},
        )

        self.con.execute(
            "UPDATE chat_messages SET text='오퍼스 답변', failed=0, finished_at='2026-12-18T02:02:00+00:00' WHERE id=?",
            (res2["turn"],),
        )
        self.con.commit()

        # Turn 3: switch provider (claude -> codex) inline via POST /api/chat/send agent param
        with mock.patch.object(runner, "launch", side_effect=fake_launch):
            code, res3 = self.call(
                "POST",
                "/api/chat/send",
                {
                    "id": cid,
                    "text": "코덱스로 전환해서 검토해 줘",
                    "agent": {"tool": "codex", "model": "gpt-5.4", "effort": "low"},
                },
            )
        self.assertEqual(code, 200)
        self.assertEqual(launched[2]["role"], "chat")
        self.assertIsNone(launched[2]["resume"])
        self.assertEqual(
            launched[2]["resolved"],
            {"tool": "codex", "model": "gpt-5.4", "effort": "low", "ultracode": False},
        )
        # Handoff context from prior claude turns is injected
        self.assertIn("switched agent provider claude -> codex", launched[2]["prompt"])
        self.assertIn("첫 번째 질문", launched[2]["prompt"])
        self.assertIn("오퍼스 답변", launched[2]["prompt"])

        # Conversation tool & override are persisted
        code, msgs = self.call("GET", f"/api/chat/messages?id={cid}")
        self.assertEqual(code, 200)
        self.assertEqual(msgs["conversation"]["tool"], "codex")
        self.assertEqual(msgs["conversation"]["agent"], {"tool": "codex", "model": "gpt-5.4", "effort": "low"})

        # Clearing override via POST /api/chat/agent (agent: null) reverts to global.agents.chat
        self.con.execute(
            "UPDATE chat_messages SET text='코덱스 답변', failed=0, finished_at='2026-12-18T02:03:00+00:00' WHERE id=?",
            (res3["turn"],),
        )
        self.con.commit()
        code, cleared = self.call("POST", "/api/chat/agent", {"id": cid, "agent": None})
        self.assertEqual(code, 200)
        self.assertIsNone(cleared["conversation"]["agent"])
        self.assertEqual(
            cleared["conversation"]["effective_agent"],
            {"tool": "claude", "model": "sonnet", "effort": "medium", "ultracode": False},
        )

        # Form-cleared {"ultracode": False} normalizes to None instead of storing a dead override
        code, cleared_false = self.call(
            "POST", "/api/chat/agent", {"id": cid, "agent": {"tool": "", "model": "", "effort": "", "ultracode": False}}
        )
        self.assertEqual(code, 200)
        self.assertIsNone(cleared_false["conversation"]["agent"])

        # Missing agent or typo keys return 400 instead of silently wiping override
        self.assertEqual(self.call("POST", "/api/chat/agent", {"id": cid})[0], 400)
        self.assertEqual(self.call("POST", "/api/chat/agent", {"id": cid, "tools": "claude"})[0], 400)

    def test_btw_follows_conversation_and_chat_default_agent(self):
        code, main_data = self.call("GET", "/api/chat/main?project=proj-a")
        self.assertEqual(code, 200)
        cid = main_data["conversation"]["id"]

        # Seed a warm Claude main session
        self.con.execute(
            "UPDATE chat_conversations SET session='claude-main-sid', tool='claude', updated_at='2026-12-18T01:59:30+00:00' WHERE id=?",
            (cid,),
        )
        self.con.execute(
            "INSERT INTO chat_messages(conversation_id,role,text,ts,failed,finished_at,claude_session_id) "
            "VALUES(?,'assistant','메인 답변','2026-12-18T01:59:20+00:00',0,'2026-12-18T01:59:30+00:00','claude-main-sid')",
            (cid,),
        )
        self.con.commit()

        launched: list[dict] = []

        def fake_launch(cwd, prompt, tag, **kwargs):
            resolved = runner.resolve(kwargs.get("agent"), kwargs.get("role", "work"))
            launched.append({"resolved": resolved, **kwargs})
            return f"40001 {self.root / f'{tag}.log'}"

        # 1. With no override, /btw uses global.agents.chat (claude/sonnet/medium), not repo's codex/gpt-5
        with mock.patch.object(runner, "launch", side_effect=fake_launch):
            code, res1 = self.call("POST", "/api/chat/btw/send", {"project": "proj-a", "text": "기본 채팅 모델 확인"})
        self.assertEqual(code, 200)
        self.assertEqual(res1["mode"], "fork")
        self.assertEqual(launched[0]["role"], "chat")
        self.assertEqual(
            launched[0]["resolved"],
            {"tool": "claude", "model": "sonnet", "effort": "medium", "ultracode": False},
        )

        # 2. After overriding main conversation agent to claude/opus/high, /btw follows that override
        self.assertEqual(
            self.call("POST", "/api/chat/agent", {"id": cid, "agent": {"tool": "claude", "model": "opus", "effort": "high"}})[0],
            200,
        )
        with mock.patch.object(runner, "launch", side_effect=fake_launch):
            code, res2 = self.call("POST", "/api/chat/btw/send", {"project": "proj-a", "text": "오퍼스 오버라이드 확인"})
        self.assertEqual(code, 200)
        self.assertEqual(res2["mode"], "fork")
        self.assertEqual(launched[1]["role"], "chat")
        self.assertEqual(
            launched[1]["resolved"],
            {"tool": "claude", "model": "opus", "effort": "high", "ultracode": False},
        )


if __name__ == "__main__":
    unittest.main()
