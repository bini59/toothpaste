"""Tests for global standalone chat (#chat): project-draft parser, add_dirs fallback, sessions, HTTP API, and SSE."""
from __future__ import annotations

import base64
import contextlib
import http.client
import io
import json
import os
import sqlite3
import tempfile
import threading
import time
import unittest
from contextlib import closing
from datetime import datetime, timezone
from http.server import ThreadingHTTPServer
from pathlib import Path
from unittest import mock
from urllib.parse import parse_qs, urlsplit

import _fast_db
from ticket_pilot import cli, config, global_chat, lan, runner, runtime, server, tick
from ticket_pilot.storage import config_io, connection, schema
from ticket_pilot.storage import db as storage_db


def _b64(data: bytes) -> str:
    return base64.b64encode(data).decode("ascii")


class GlobalChatTestBase(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.db_path = self.tmp / "data" / "tp.db"
        self.config_dir = self.tmp / "config"
        self.config_dir.mkdir()
        self.data_dir = self.tmp / "data"
        _fast_db.seed_empty_db(self.db_path)
        self.enterContext(mock.patch.dict(os.environ, TP_MODE="host"))
        self.enterContext(mock.patch.object(runtime, "DB_PATH", self.db_path))
        self.enterContext(mock.patch.object(runtime, "CONFIG", self.config_dir))
        self.enterContext(mock.patch.object(runtime, "DATA", self.data_dir))
        self.enterContext(mock.patch.object(global_chat, "DATA", self.data_dir))
        self.enterContext(mock.patch.object(tick, "DATA", self.data_dir))
        self.enterContext(mock.patch.object(config, "backup_dir", return_value=self.tmp / "backups"))
        self.enterContext(mock.patch.object(connection, "_main_connections", {}))
        config_io.config_cache_clear()
        self.addCleanup(config_io.config_cache_clear)

        self.alpha_dir = self.tmp / "repos" / "alpha-api"
        self.alpha_web_dir = self.tmp / "repos" / "alpha-web"
        self.extra_dir = self.tmp / "repos" / "standalone"
        self.alpha_dir.mkdir(parents=True)
        self.alpha_web_dir.mkdir(parents=True)
        self.extra_dir.mkdir(parents=True)

        config.update_many([
            {"scope": "global", "value": {"owner_name": "Owner", "asana_enabled": False}},
            {"scope": "repo.alpha-api", "value": {
                "path": str(self.alpha_dir),
                "github": "example/alpha-api",
                "description": "Alpha backend API",
            }},
            {"scope": "repo.alpha-web", "value": {
                "path": str(self.alpha_web_dir),
                "github": "example/alpha-web",
                "description": "Alpha web client",
            }},
            {"scope": "repo.standalone", "value": {
                "path": str(self.extra_dir),
                "github": "example/standalone",
                "description": "Unlinked utility repo",
            }},
            {"scope": "project.alpha", "value": {
                "name": "Alpha Project",
                "source": "github",
                "repos": [
                    {"repo": "alpha-api", "role": "backend", "default": True},
                    {"repo": "alpha-web", "role": "frontend"},
                ],
            }},
        ], actor="cli")

    def db(self):
        con = storage_db.db()
        self.addCleanup(connection.close_db, con)
        return con


class ProjectDraftParserTest(unittest.TestCase):
    def test_extract_existing_and_create_repo_mixed_draft(self):
        reply = """
초기안:
```project-draft
{"name": "First Draft", "repos": [{"github": "acme/old"}]}
```

수정안:
```project-draft
{
  "name": "  New Platform  ",
  "description": "API + new web frontend",
  "source": "github",
  "repos": [
    {
      "role": "backend",
      "description": "Existing service",
      "github": "acme/platform-api"
    },
    {
      "role": "frontend",
      "default": true,
      "create_repo": {
        "owner": "acme",
        "name": "platform-web",
        "description": "New Next.js app"
      }
    }
  ]
}
```
"""
        draft = global_chat.extract_project_draft(reply)
        self.assertEqual(draft, {
            "id": "new-platform",
            "name": "New Platform",
            "description": "API + new web frontend",
            "source": "github",
            "repos": [
                {
                    "repo": "platform-api",
                    "role": "backend",
                    "default": False,
                    "description": "Existing service",
                    "github": "acme/platform-api",
                },
                {
                    "repo": "platform-web",
                    "role": "frontend",
                    "default": True,
                    "description": "",
                    "create_repo": {
                        "owner": "acme",
                        "name": "platform-web",
                        "description": "New Next.js app",
                        "private": True,
                    },
                },
            ],
        })

    def test_create_repo_allows_explicit_public_and_auto_defaults_first_repo(self):
        draft = global_chat.validate_project_draft({
            "id": "open-tool",
            "name": "Open Tool",
            "repos": [
                {
                    "repo": "cli",
                    "create_repo": {
                        "owner": "example",
                        "name": "open-tool-cli",
                        "private": False,
                    },
                }
            ],
        })
        self.assertEqual(draft["source"], "none")
        self.assertTrue(draft["repos"][0]["default"])
        self.assertFalse(draft["repos"][0]["create_repo"]["private"])

    def test_extract_ignores_unclosed_earlier_project_draft_fence(self):
        reply = (
            "미완성 초안:\n"
            "```project-draft\n"
            "{\"name\": \"Unclosed\"\n\n"
            "완성 초안:\n"
            "```project-draft\n"
            "{\"name\": \"Recovered\", \"source\": \"github\", \"repos\": [{\"github\": \"acme/ok\"}]}\n"
            "```\n"
        )
        draft = global_chat.extract_project_draft(reply)
        self.assertIsNotNone(draft)
        self.assertEqual(draft["id"], "recovered")

    def test_extract_falls_back_when_last_block_is_invalid(self):
        reply = """
Valid:
```project-draft
{"name": "Valid Proj", "source": "github", "repos": [{"github": "acme/valid"}]}
```
Invalid:
```project-draft
{"name": "Bad Proj", "repos": [{"github": "acme/a", "create_repo": {"owner": "acme", "name": "b"}}]}
```
"""
        draft = global_chat.extract_project_draft(reply)
        self.assertIsNotNone(draft)
        self.assertEqual(draft["id"], "valid-proj")

    def test_rejects_invalid_and_ignores_non_project_draft_fences(self):
        self.assertIsNone(global_chat.extract_project_draft(None))
        self.assertIsNone(global_chat.extract_project_draft(""))
        self.assertIsNone(global_chat.extract_project_draft(
            '```json\n{"name": "X", "repos": [{"github": "acme/x"}]}\n```'
        ))
        self.assertIsNone(global_chat.extract_project_draft(
            '```project-draft\n{broken json}\n```'
        ))

        invalid_cases = [
            "not-a-dict",
            {"name": ""},
            {"name": "Bad ID", "id": "unsorted"},
            {"name": "Bad Source", "source": "jira"},
            {"name": "Wrong Asana", "source": "github", "asana_gid": "123"},
            {"name": "Bad Asana GID", "source": "asana", "asana_gid": "abc"},
            {"name": "Extra", "unknown": True},
            {"name": "Both", "repos": [{"github": "a/b", "create_repo": {"owner": "a", "name": "c"}}]},
            {"name": "Neither", "repos": [{"repo": "orphan"}]},
            {"name": "Bad GH", "repos": [{"github": "not-a-slug"}]},
            {"name": "Bad Owner", "repos": [{"create_repo": {"owner": "bad/owner", "name": "repo"}}]},
            {"name": "Trailing Dash", "repos": [{"create_repo": {"owner": "acme-", "name": "repo"}}]},
            {"name": "Double Dash", "repos": [{"create_repo": {"owner": "ac--me", "name": "repo"}}]},
            {"name": "Bad GH Dash", "repos": [{"github": "acme-/repo"}]},
            {"name": "Dot Repo", "repos": [{"create_repo": {"owner": "acme", "name": ".."}}]},
            {"name": "Bad Private", "repos": [{"create_repo": {"owner": "acme", "name": "r", "private": "yes"}}]},
            {"name": "Dup Key", "repos": [{"repo": "same", "github": "a/one"}, {"repo": "same", "github": "a/two"}]},
            {"name": "Dup GH", "repos": [{"repo": "r1", "github": "Acme/Same"}, {"repo": "r2", "create_repo": {"owner": "acme", "name": "same"}}]},
            {"name": "Two Defaults", "repos": [{"default": True, "github": "a/one"}, {"default": True, "github": "a/two"}]},
            {"name": "Long Desc", "repos": [{"create_repo": {"owner": "a", "name": "r", "description": "x" * 351}}]},
        ]
        for case in invalid_cases:
            with self.subTest(case=case):
                with self.assertRaises(global_chat.GlobalChatError):
                    global_chat.validate_project_draft(case)


class AddDirsResolutionTest(GlobalChatTestBase):
    def test_tool_and_resume_capability_fallbacks(self):
        symlink_dup = self.tmp / "repos" / "alpha-api-link"
        symlink_dup.symlink_to(self.alpha_dir)
        missing = self.tmp / "repos" / "missing"
        layout = [
            {
                "id": "alpha",
                "repos": [
                    {"name": "alpha-api", "path": str(self.alpha_dir), "path_ok": True, "default": True},
                    {"name": "alpha-dup", "path": str(symlink_dup), "path_ok": True, "default": False},
                    {"name": "alpha-web", "path": str(self.alpha_web_dir), "path_ok": True, "default": False},
                    {"name": "alpha-missing", "path": str(missing), "path_ok": False, "default": False},
                    {"name": "work-self", "path": str(global_chat._work_dir()), "path_ok": True, "default": False},
                ],
            }
        ]

        plan_claude = global_chat.resolve_add_dirs("claude", resume="s1", layout=layout)
        self.assertEqual(plan_claude.mode, "all")
        self.assertEqual(plan_claude.dirs, (str(self.alpha_dir), str(self.alpha_web_dir)))

        plan_agy = global_chat.resolve_add_dirs("agy", resume="s1", layout=layout)
        self.assertEqual(plan_agy.mode, "all")
        self.assertEqual(plan_agy.dirs, (str(self.alpha_dir), str(self.alpha_web_dir)))

        plan_codex_fresh = global_chat.resolve_add_dirs("codex", resume=None, layout=layout)
        self.assertEqual(plan_codex_fresh.mode, "all")
        self.assertEqual(plan_codex_fresh.dirs, (str(self.alpha_dir), str(self.alpha_web_dir)))

        plan_codex_resume = global_chat.resolve_add_dirs("codex", resume="s1", layout=layout)
        self.assertEqual(plan_codex_resume.mode, "prompt_only")
        self.assertEqual(plan_codex_resume.dirs, ())
        self.assertIn("resume", plan_codex_resume.note)

        plan_unknown = global_chat.resolve_add_dirs("custom-cli", layout=layout)
        self.assertEqual(plan_unknown.mode, "prompt_only")
        self.assertEqual(plan_unknown.dirs, ())

    def test_caps_add_dirs_and_prioritizes_default_repos(self):
        d1 = self.tmp / "repos" / "other-1"
        d2 = self.tmp / "repos" / "def-1"
        d3 = self.tmp / "repos" / "other-2"
        for d in (d1, d2, d3):
            d.mkdir(parents=True)
        layout = [
            {
                "id": "p",
                "repos": [
                    {"name": "o1", "path": str(d1), "path_ok": True, "default": False},
                    {"name": "d1", "path": str(d2), "path_ok": True, "default": True},
                    {"name": "o2", "path": str(d3), "path_ok": True, "default": False},
                ],
            }
        ]
        plan = global_chat.resolve_add_dirs("claude", layout=layout, max_dirs=2)
        self.assertEqual(plan.mode, "capped")
        self.assertEqual(plan.dirs, (str(d2), str(d1)))
        self.assertEqual(plan.omitted, (str(d3),))
        self.assertIn(str(d3), plan.note)


class GlobalChatFlowTest(GlobalChatTestBase):
    def test_send_finalize_resume_tool_switch_and_tick_maintenance(self):
        con = self.db()
        t0 = datetime(2026, 12, 20, 1, 0, tzinfo=timezone.utc)
        t1 = datetime(2026, 12, 20, 1, 1, tzinfo=timezone.utc)

        chat = global_chat.create_chat(con, clock=lambda: t0)
        self.assertEqual(chat["title"], global_chat.DEFAULT_TITLE)
        self.assertIsNone(chat["draft"])

        with mock.patch.object(runner, "resolve", return_value={"tool": "codex"}), \
                mock.patch.object(runner, "launch", return_value="101 /tmp/gc1.log") as launch_mock:
            res = global_chat.send(con, chat["id"], "전체 프로젝트 현황 보고 새 프로젝트 초안 만들어줘", clock=lambda: t0)

        self.assertEqual(res["chat_id"], chat["id"])
        self.assertEqual(res["add_dirs_mode"], "all")
        self.assertEqual(Path(launch_mock.call_args.args[0]), self.data_dir / "global-chat-work")
        kwargs = launch_mock.call_args.kwargs
        self.assertTrue(kwargs["split_stderr"])
        self.assertTrue(kwargs["stream_events"])
        self.assertEqual(kwargs["role"], "chat")
        self.assertIsNone(kwargs["resume"])
        self.assertCountEqual(kwargs["add_dirs"], [str(self.alpha_dir), str(self.alpha_web_dir), str(self.extra_dir)])

        prompt_arg = launch_mock.call_args.args[1]
        for expected in (
            "Alpha Project",
            "alpha",
            "source: github",
            "alpha-api",
            "Alpha backend API",
            "alpha-web",
            "standalone",
            str(self.alpha_dir),
            "{{TP}} list",
            "{{TP}} show",
            "{{TP}} milestone list",
            "{{TP}} ticket create --project <id>",
            "read-only",
            "project-draft",
            "gh repo create",
            "config set",
        ):
            self.assertIn(expected, prompt_arg)

        # Conflict while turn is running.
        with mock.patch.object(runner, "agent_state", return_value=(True, None)), \
                self.assertRaises(global_chat.GlobalChatConflict) as ctx:
            global_chat.send(con, chat["id"], "추가 질문", clock=lambda: t0)
        self.assertEqual(ctx.exception.status, 409)

        draft_reply = """새 프로젝트 초안입니다.
```project-draft
{
  "name": "Beta Service",
  "source": "github",
  "repos": [
    {"role": "app", "create_repo": {"owner": "example", "name": "beta-service", "description": "Beta API"}}
  ]
}
```"""
        with mock.patch.object(tick, "_docker_switching", return_value=False), \
                mock.patch.object(tick.chat, "compact_idle"), \
                mock.patch.object(tick.routine_builder, "finalize_all"), \
                mock.patch.object(tick, "_after_automations"), \
                mock.patch.object(runner, "agent_state", return_value=(False, 0)), \
                mock.patch.object(runner, "last_message", return_value=draft_reply), \
                mock.patch.object(runner, "window", return_value=(t0.timestamp(), t1.timestamp())), \
                mock.patch.object(runner, "session", return_value=("codex", "sess-gc-1")), \
                mock.patch.object(runner, "settings_of", return_value={"agent": "codex"}):
            tick._execute_maintenance()

        loaded = global_chat.messages(con, chat["id"], clock=lambda: t1)
        self.assertFalse(loaded["chat"]["running"])
        self.assertEqual(loaded["draft"]["id"], "beta-service")
        self.assertTrue(loaded["draft"]["repos"][0]["create_repo"]["private"])

        # Resuming on codex skips add_dirs (codex exec resume limitation).
        with mock.patch.object(runner, "resolve", return_value={"tool": "codex"}), \
                mock.patch.object(runner, "launch", return_value="102 /tmp/gc2.log") as launch2:
            res2 = global_chat.send(con, chat["id"], "설명을 조금 다듬어줘", clock=lambda: t1)
        self.assertEqual(res2["add_dirs_mode"], "prompt_only")
        self.assertIsNone(launch2.call_args.kwargs["add_dirs"])
        self.assertEqual(launch2.call_args.kwargs["resume"], "sess-gc-1")
        self.assertEqual(launch2.call_args.args[1], "설명을 조금 다듬어줘")

        # Complete turn 2 without a draft -> preserves previous draft.
        with mock.patch.object(runner, "agent_state", return_value=(False, 0)), \
                mock.patch.object(runner, "last_message", return_value="추가 설명만 반영했습니다."), \
                mock.patch.object(runner, "window", return_value=(t1.timestamp(), t1.timestamp())), \
                mock.patch.object(runner, "session", return_value=("codex", "sess-gc-1")):
            self.assertEqual(global_chat.get_chat(con, chat["id"], clock=lambda: t1)["draft"]["id"], "beta-service")

        # Switching tool from codex to claude starts a new session with prior history & add_dirs.
        with mock.patch.object(runner, "resolve", return_value={"tool": "claude"}), \
                mock.patch.object(runner, "launch", return_value="103 /tmp/gc3.log") as launch3:
            res3 = global_chat.send(con, chat["id"], "다시 확인해줘 {{PROJECTS_CONTEXT}}", clock=lambda: t1)
        self.assertEqual(res3["add_dirs_mode"], "all")
        self.assertIsNone(launch3.call_args.kwargs["resume"])
        self.assertIsNotNone(launch3.call_args.kwargs["add_dirs"])
        self.assertIn("Earlier Conversation History", launch3.call_args.args[1])
        self.assertIn("Current project draft JSON", launch3.call_args.args[1])
        self.assertIn('"id": "beta-service"', launch3.call_args.args[1])
        self.assertIn("다시 확인해줘 {{PROJECTS_CONTEXT}}", launch3.call_args.args[1])
        self.assertEqual(launch3.call_args.args[1].count("Alpha Project"), 1)

    def test_prelaunch_error_marks_turn_failed_instead_of_wedging_chat(self):
        con = self.db()
        t0 = datetime(2026, 12, 20, 1, 30, tzinfo=timezone.utc)
        chat = global_chat.create_chat(con, clock=lambda: t0)
        with mock.patch.object(runner, "resolve", return_value={"tool": "claude"}), \
                mock.patch.object(global_chat, "project_layout", side_effect=RuntimeError("layout boom")), \
                self.assertRaises(global_chat.GlobalChatError) as ctx:
            global_chat.send(con, chat["id"], "hello", clock=lambda: t0)
        self.assertEqual(ctx.exception.status, 500)
        self.assertFalse(global_chat.get_chat(con, chat["id"], finalize=False)["running"])
        msgs = global_chat.messages(con, chat["id"], clock=lambda: t0)["messages"]
        self.assertTrue(msgs[1]["failed"])
        self.assertIn("layout boom", msgs[1]["text"])

    def test_stop_delete_and_mid_launch_race(self):
        con = self.db()
        t0 = datetime(2026, 12, 20, 2, 0, tzinfo=timezone.utc)
        stop_log = self.tmp / "stop.log"
        stop_log.write_text("", encoding="utf-8")

        c1 = global_chat.create_chat(con, clock=lambda: t0)
        with mock.patch.object(runner, "resolve", return_value={"tool": "claude"}), \
                mock.patch.object(runner, "launch", return_value=f"201 {stop_log}"):
            turn = global_chat.send(con, c1["id"], "중단 테스트", clock=lambda: t0)["turn"]

        with mock.patch.object(runner, "stop") as stop_mock, \
                mock.patch.object(runner, "last_message", return_value=""):
            stopped = global_chat.stop(con, c1["id"], clock=lambda: t0)
        stop_mock.assert_called_once_with(f"201 {stop_log}")
        self.assertFalse(stopped["running"])
        st = global_chat.turn_state(con, c1["id"], turn)
        self.assertEqual(st["status"], "stopped")
        self.assertTrue(st["failed"])
        self.assertEqual(st["message"]["text"], "(중단했어요)")

        # Orphaned handle stopped when deleted mid-launch.
        global_chat.delete_chat(con, c1["id"])
        c2 = global_chat.create_chat(con, clock=lambda: t0)

        def delete_during_launch(*_a, **_kw):
            global_chat.delete_chat(con, c2["id"])
            return "202 /tmp/race.log"

        with mock.patch.object(runner, "resolve", return_value={"tool": "claude"}), \
                mock.patch.object(runner, "launch", side_effect=delete_during_launch), \
                mock.patch.object(runner, "stop") as stop_mock2, \
                self.assertRaises(global_chat.GlobalChatNotFound):
            global_chat.send(con, c2["id"], "삭제 경합", clock=lambda: t0)
        stop_mock2.assert_called_once_with("202 /tmp/race.log")


class GlobalChatHTTPTest(GlobalChatTestBase):
    def setUp(self):
        super().setUp()
        self.enterContext(mock.patch.object(server, "ROOT", self.tmp))
        self.srv = self.enterContext(ThreadingHTTPServer(("127.0.0.1", 0), server.H))
        threading.Thread(target=self.srv.serve_forever, args=(0.005,), daemon=True).start()

    def call(self, method: str, path: str, body: object = None) -> tuple[int, dict]:
        raw = None if body is None else json.dumps(body).encode()
        headers = {} if raw is None else {"Content-Type": "application/json"}
        with closing(http.client.HTTPConnection("127.0.0.1", self.srv.server_port, timeout=5)) as conn:
            conn.request(method, path, raw, headers)
            resp = conn.getresponse()
            data = json.loads(resp.read().decode("utf-8"))
            return resp.status, data

    def _read_sse_events(self, path: str) -> list[tuple[str, dict]]:
        events: list[tuple[str, dict]] = []
        with closing(http.client.HTTPConnection("127.0.0.1", self.srv.server_port, timeout=5)) as conn:
            conn.request("GET", path)
            resp = conn.getresponse()
            self.assertEqual(resp.status, 200)
            self.assertIn("text/event-stream", resp.getheader("Content-Type", ""))
            ev_name = None
            data_lines: list[str] = []
            while True:
                raw_line = resp.readline()
                if not raw_line:
                    break
                line = raw_line.decode("utf-8").rstrip("\r\n")
                if not line:
                    if ev_name is not None and data_lines:
                        events.append((ev_name, json.loads("\n".join(data_lines))))
                        if ev_name == "done":
                            break
                    ev_name = None
                    data_lines = []
                elif line.startswith("event:"):
                    ev_name = line.split(":", 1)[1].strip()
                elif line.startswith("data:"):
                    data_lines.append(line.split(":", 1)[1].strip())
        return events

    def test_http_crud_and_sse_stream_endpoints(self):
        code, created = self.call("POST", "/api/global-chat/new", {"title": "전역 대화"})
        self.assertEqual(code, 200)
        cid = created["id"]
        self.assertTrue(created["ok"])

        code, listed = self.call("GET", "/api/global-chat/conversations")
        self.assertEqual(code, 200)
        self.assertEqual([c["id"] for c in listed["conversations"]], [cid])

        code, renamed = self.call("POST", "/api/global-chat/rename", {"id": cid, "title": "새 이름"})
        self.assertEqual(code, 200)
        self.assertEqual(renamed["chat"]["title"], "새 이름")

        # Idle stream returns ready + done.
        idle_events = self._read_sse_events(f"/api/global-chat/stream?id={cid}")
        self.assertEqual([e[0] for e in idle_events], ["ready", "done"])
        self.assertEqual(idle_events[1][1]["status"], "idle")

        # Validation & 404 checks.
        self.assertEqual(self.call("GET", "/api/global-chat/messages?id=missing")[0], 404)
        self.assertEqual(self.call("POST", "/api/global-chat/send", {"id": cid, "text": "   "})[0], 400)

        # Send a message -> live SSE stream emits delta/tool/done with extracted project-draft.
        log_file = self.tmp / "gc-live.log"
        log_file.write_text("", encoding="utf-8")
        (Path(f"{log_file}.json")).write_text(json.dumps({"agent": "claude", "stream_events": True}), encoding="utf-8")
        reply_text = '제안입니다.\n```project-draft\n{"name":"Streamed Proj","source":"github","repos":[{"github":"example/demo"}]}\n```'

        with mock.patch.object(runner, "resolve", return_value={"tool": "claude"}), \
                mock.patch.object(runner, "launch", return_value=f"99999 {log_file}"):
            code, sent = self.call("POST", "/api/global-chat/send", {"id": cid, "text": "새 프로젝트 제안해줘"})
        self.assertEqual(code, 200)
        turn = sent["turn"]

        state_seq = {"running": True}

        def fake_agent_state(_handle):
            return (state_seq["running"], None if state_seq["running"] else 0)

        def fake_running(_handle):
            return state_seq["running"]

        def feed_stream():
            event_lines = [
                json.dumps({"type": "stream_event", "event": {"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": "제안입니다."}}}),
                json.dumps({"type": "assistant", "message": {"content": [{"type": "text", "text": reply_text}]}}),
            ]
            log_file.write_text("\n".join(event_lines) + "\n", encoding="utf-8")
            state_seq["running"] = False

        timer = threading.Timer(0.05, feed_stream)
        timer.start()
        self.addCleanup(timer.cancel)
        with mock.patch.object(runner, "agent_state", side_effect=fake_agent_state), \
                mock.patch.object(runner, "running", side_effect=fake_running), \
                mock.patch.object(runner, "last_message", return_value=reply_text), \
                mock.patch.object(runner, "window", return_value=(1.0, 2.0)), \
                mock.patch.object(runner, "session", return_value=("claude", "sess-stream")), \
                mock.patch.object(runner, "settings_of", return_value={"agent": "claude"}):
            live_events = self._read_sse_events(f"/api/global-chat/stream?id={cid}&turn={turn}")

        self.assertEqual(live_events[0][0], "ready")
        self.assertEqual(live_events[-1][0], "done")
        self.assertEqual(live_events[-1][1]["status"], "completed")
        self.assertEqual(live_events[-1][1]["draft"]["id"], "streamed-proj")
        self.assertTrue(any(name == "delta" for name, _ in live_events))

        code, msgs = self.call("GET", f"/api/global-chat/messages?id={cid}")
        self.assertEqual(code, 200)
        self.assertEqual(msgs["draft"]["id"], "streamed-proj")
        self.assertEqual(len(msgs["messages"]), 2)

        # Delete conversation.
        code, deleted = self.call("POST", "/api/global-chat/delete", {"id": cid})
        self.assertEqual((code, deleted), (200, {"ok": True, "id": cid}))
        self.assertEqual(self.call("GET", f"/api/global-chat/messages?id={cid}")[0], 404)

    def test_main_sse_stream_tracks_global_chat_changes(self):
        with closing(http.client.HTTPConnection("127.0.0.1", self.srv.server_port, timeout=5)) as conn:
            conn.request("GET", "/api/stream")
            resp = conn.getresponse()
            self.assertEqual(resp.status, 200)

            def next_frame():
                ev_name = None
                data = None
                while True:
                    line = resp.readline()
                    if not line:
                        return None, None
                    txt = line.decode("utf-8").rstrip("\r\n")
                    if not txt:
                        if ev_name is not None:
                            return ev_name, data
                        continue
                    if txt.startswith("event:"):
                        ev_name = txt.split(":", 1)[1].strip()
                    elif txt.startswith("data:"):
                        data = json.loads(txt.split(":", 1)[1].strip())

            self.assertEqual(next_frame()[0], "ready")
            code, _ = self.call("POST", "/api/global-chat/new", {"title": "SSE 추적"})
            self.assertEqual(code, 200)
            ev, payload = next_frame()
            self.assertEqual(ev, "update")
            self.assertIn("chat", payload["topics"])
            self.assertNotIn("projects", payload["topics"])

    def test_http_main_reset_attachments_and_file_serving(self):
        # 1) GET /api/global-chat/main auto-creates a single main conversation.
        code, main_res = self.call("GET", "/api/global-chat/main")
        self.assertEqual(code, 200)
        cid = main_res["chat"]["id"]
        self.assertTrue(main_res["chat"]["is_main"])
        self.assertEqual(main_res["conversation"]["id"], cid)

        # Calling /main again returns the exact same conversation.
        code2, main_res2 = self.call("GET", "/api/global-chat/main")
        self.assertEqual(code2, 200)
        self.assertEqual(main_res2["chat"]["id"], cid)

        # Creating another conversation while main exists produces a read-only archive.
        code_arch, arch_res = self.call("POST", "/api/global-chat/new", {"title": "과거 아카이브"})
        self.assertEqual(code_arch, 200)
        arch_id = arch_res["id"]
        self.assertFalse(arch_res["chat"]["is_main"])

        # Archive send/reset blocked with 409.
        self.assertEqual(self.call("POST", "/api/global-chat/send", {"id": arch_id, "text": "차단돼야 함"})[0], 409)
        self.assertEqual(self.call("POST", "/api/global-chat/reset", {"id": arch_id})[0], 409)

        # 2) Send with image + html attachment (file-only, no text).
        png_bytes = b"\x89PNG\r\n\x1a\nfake-png"
        html_bytes = b"<html><body><h1>Report</h1></body></html>"
        with mock.patch.object(runner, "resolve", return_value={"tool": "claude"}), \
                mock.patch.object(runner, "launch", return_value="301 /tmp/gc-att.log") as launch_mock:
            code_send, sent = self.call(
                "POST",
                "/api/global-chat/send",
                {
                    "id": cid,
                    "text": "",
                    "files": [
                        {"name": "shot, 1.png", "data": _b64(png_bytes)},
                        {"name": "report.html", "data": _b64(html_bytes)},
                    ],
                },
            )
        self.assertEqual(code_send, 200, sent)
        self.assertEqual(launch_mock.call_args.kwargs["chat_turn"], (cid, sent["turn"]))
        self.assertEqual(len(launch_mock.call_args.kwargs["images"]), 1)
        self.assertNotIn(",", launch_mock.call_args.kwargs["images"][0])

        # Reset while running returns 409.
        with mock.patch.object(runner, "agent_state", return_value=(True, None)):
            self.assertEqual(self.call("POST", "/api/global-chat/reset", {"id": cid})[0], 409)

        # Finish turn and inspect serialized attachments + GET /api/global-chat/file headers.
        with mock.patch.object(runner, "agent_state", return_value=(False, 0)), \
                mock.patch.object(runner, "last_message", return_value="파일 확인했습니다."), \
                mock.patch.object(runner, "window", return_value=(1.0, 2.0)), \
                mock.patch.object(runner, "session", return_value=("claude", "sess-file-1")), \
                mock.patch.object(runner, "settings_of", return_value={"agent": "claude"}):
            code_msgs, msgs = self.call("GET", f"/api/global-chat/messages?id={cid}")
        self.assertEqual(code_msgs, 200)
        atts = msgs["messages"][0]["attachments"]
        self.assertEqual(len(atts), 2)
        self.assertEqual(atts[0]["name"], "shot, 1.png")
        self.assertEqual(atts[0]["type"], "image/png")
        self.assertTrue(atts[0]["image"])
        self.assertIn("/api/global-chat/file?id=", atts[0]["url"])
        self.assertEqual(atts[1]["name"], "report.html")
        self.assertEqual(atts[1]["type"], "text/html")
        self.assertFalse(atts[1]["image"])

        # PNG serves inline; HTML downloads as application/octet-stream with nosniff.
        with closing(http.client.HTTPConnection("127.0.0.1", self.srv.server_port, timeout=5)) as conn:
            conn.request("GET", atts[0]["url"])
            r_png = conn.getresponse()
            self.assertEqual(r_png.status, 200)
            self.assertEqual(r_png.read(), png_bytes)
            self.assertEqual(r_png.getheader("Content-Type"), "image/png")
            self.assertTrue((r_png.getheader("Content-Disposition") or "").startswith("inline;"))
            self.assertEqual(r_png.getheader("X-Content-Type-Options"), "nosniff")

            conn.request("GET", atts[1]["url"])
            r_html = conn.getresponse()
            self.assertEqual(r_html.status, 200)
            self.assertEqual(r_html.read(), html_bytes)
            self.assertEqual(r_html.getheader("Content-Type"), "application/octet-stream")
            self.assertTrue((r_html.getheader("Content-Disposition") or "").startswith("attachment;"))
            self.assertEqual(r_html.getheader("X-Content-Type-Options"), "nosniff")

            # Traversal blocked with 404.
            conn.request("GET", f"/api/global-chat/file?id={cid}&name=../secret.txt")
            r_bad = conn.getresponse()
            r_bad.read()
            self.assertEqual(r_bad.status, 404)

        # File token endpoint works and returns scoped URL.
        code_ft, ft_res = self.call("POST", "/api/global-chat/file-token", {"id": cid, "name": atts[0]["file"]})
        self.assertEqual(code_ft, 200, ft_res)
        self.assertIn("token", ft_res)
        self.assertIn(f"/api/global-chat/file?id={cid}", ft_res["url"])
        self.assertEqual(
            self.call("POST", "/api/global-chat/file-token", {"id": cid, "name": "../secret"})[0],
            404,
        )

        # 3) Reset on idle main chat clears session and writes role='reset' divider.
        code_rst, rst_res = self.call("POST", "/api/global-chat/reset", {"id": cid, "reason": "새 주제로 전환"})
        self.assertEqual(code_rst, 200, rst_res)
        self.assertTrue(rst_res["ok"])
        self.assertEqual(rst_res["id"], cid)
        self.assertGreater(rst_res["message_id"], 0)
        code_m2, m2 = self.call("GET", f"/api/global-chat/messages?id={cid}")
        self.assertEqual(code_m2, 200)
        self.assertEqual(m2["messages"][-1]["role"], "reset")
        self.assertEqual(m2["messages"][-1]["text"], "새 주제로 전환")
        self.assertEqual(m2["messages"][-1]["attachments"], [])


class GlobalChatMigrationAndSingleMainTest(GlobalChatTestBase):
    def test_v3_migration_promotes_latest_global_chat_and_allows_reset_role(self):
        with closing(sqlite3.connect(":memory:")) as con:
            con.row_factory = sqlite3.Row
            # Simulate a pre-TOOTHPASTE-628 (v3) DB without is_main, attachments, or 'reset' role.
            v3_schema = (
                schema.SCHEMA
                .replace("  is_main INTEGER NOT NULL DEFAULT 0\n);", ");")
                .replace("  updated_at TEXT NOT NULL,\n);", "  updated_at TEXT NOT NULL\n);")
                .replace("CHECK (role IN ('user', 'assistant', 'reset'))", "CHECK (role IN ('user', 'assistant'))")
                .replace("  finished_at TEXT,\n  attachments TEXT\n);", "  finished_at TEXT\n);")
            )
            con.executescript(v3_schema)
            con.execute("PRAGMA user_version = 3")
            con.execute(
                "INSERT INTO global_chat_conversations(id, title, created_at, updated_at) VALUES "
                "('gc_old', 'Old', '2026-12-01T00:00:00+00:00', '2026-12-01T00:00:00+00:00'),"
                "('gc_tie1', 'Tie 1', '2026-12-05T00:00:00+00:00', '2026-12-10T00:00:00+00:00'),"
                "('gc_tie2', 'Tie 2', '2026-12-05T00:00:00+00:00', '2026-12-10T00:00:00+00:00')"
            )
            con.execute(
                "INSERT INTO global_chat_messages(conversation_id, role, text, ts) "
                "VALUES('gc_tie2', 'user', 'existing msg', '2026-12-10T00:00:00+00:00')"
            )
            con.commit()

            storage_db._migrate(con)

            self.assertEqual(con.execute("PRAGMA user_version").fetchone()[0], schema.SCHEMA_VERSION)
            rows = {
                r["id"]: r["is_main"]
                for r in con.execute("SELECT id, is_main FROM global_chat_conversations")
            }
            # Highest updated_at, tie-broken by rowid DESC -> gc_tie2 promoted to main, others archives.
            self.assertEqual(rows, {"gc_old": 0, "gc_tie1": 0, "gc_tie2": 1})

            # Existing message preserved and role='reset' + attachments now allowed.
            con.execute(
                "INSERT INTO global_chat_messages(conversation_id, role, text, ts, finished_at, attachments) "
                "VALUES('gc_tie2', 'reset', '새 세션으로 시작했어요', '2026-12-10T00:01:00+00:00', '2026-12-10T00:01:00+00:00', NULL)"
            )
            con.commit()
            self.assertEqual(con.execute("SELECT COUNT(*) FROM global_chat_messages").fetchone()[0], 2)

            # Unique partial index prevents a second is_main=1 row.
            with self.assertRaises(sqlite3.IntegrityError):
                con.execute(
                    "INSERT INTO global_chat_conversations(id, title, created_at, updated_at, is_main) "
                    "VALUES('gc_dup', 'Dup', '2026-12-11T00:00:00+00:00', '2026-12-11T00:00:00+00:00', 1)"
                )

            # Idempotent re-migration.
            storage_db._migrate(con)
            self.assertEqual(
                con.execute("SELECT id FROM global_chat_conversations WHERE is_main=1").fetchone()["id"],
                "gc_tie2",
            )

    def test_empty_db_main_chat_autocreate_and_archive_promotion_and_ordering(self):
        con = self.db()
        t0 = datetime(2026, 12, 20, 1, 0, tzinfo=timezone.utc)
        t1 = datetime(2026, 12, 20, 2, 0, tzinfo=timezone.utc)
        t2 = datetime(2026, 12, 20, 3, 0, tzinfo=timezone.utc)

        # Empty DB auto-creates main chat.
        main = global_chat.main_chat(con, clock=lambda: t0)
        self.assertTrue(main["is_main"])
        self.assertEqual(global_chat.main_chat(con, clock=lambda: t1)["id"], main["id"])

        # Add archives with newer updated_at; list_chats must still put main first.
        arch1 = global_chat.create_chat(con, title="Archive 1", clock=lambda: t1)
        arch2 = global_chat.create_chat(con, title="Archive 2", clock=lambda: t2)
        self.assertFalse(arch1["is_main"])
        self.assertFalse(arch2["is_main"])
        listed = global_chat.list_chats(con, finalize=False, clock=lambda: t2)
        self.assertEqual([c["id"] for c in listed], [main["id"], arch2["id"], arch1["id"]])
        self.assertEqual([c["is_main"] for c in listed], [True, False, False])

        # Deleting main causes next main_chat() to promote the most recent archive (arch2).
        global_chat.delete_chat(con, main["id"])
        promoted = global_chat.main_chat(con, clock=lambda: t2)
        self.assertEqual(promoted["id"], arch2["id"])
        self.assertTrue(promoted["is_main"])

    def test_reset_limits_prior_history_note_and_blocks_archives(self):
        con = self.db()
        t0 = datetime(2026, 12, 20, 1, 0, tzinfo=timezone.utc)
        t1 = datetime(2026, 12, 20, 1, 5, tzinfo=timezone.utc)
        t2 = datetime(2026, 12, 20, 1, 10, tzinfo=timezone.utc)

        main = global_chat.main_chat(con, clock=lambda: t0)
        arch = global_chat.create_chat(con, title="Read-only archive", clock=lambda: t0)

        with self.assertRaises(global_chat.GlobalChatConflict):
            global_chat.send(con, arch["id"], "아카이브 전송 금지", clock=lambda: t0)
        with self.assertRaises(global_chat.GlobalChatConflict):
            global_chat.reset_chat(con, arch["id"], clock=lambda: t0)

        # Turn 1 before reset (including a project draft that reset must clear).
        with mock.patch.object(runner, "resolve", return_value={"tool": "claude"}), \
                mock.patch.object(runner, "launch", return_value="401 /tmp/gc-r1.log"):
            global_chat.send(con, main["id"], "PRE_RESET_SECRET_TOPIC", clock=lambda: t0)
        pre_reply = 'PRE_RESET_REPLY\n```project-draft\n{"name":"Old Draft","source":"github","repos":[{"github":"example/old"}]}\n```'
        with mock.patch.object(runner, "agent_state", return_value=(False, 0)), \
                mock.patch.object(runner, "last_message", return_value=pre_reply), \
                mock.patch.object(runner, "window", return_value=(t0.timestamp(), t0.timestamp())), \
                mock.patch.object(runner, "session", return_value=("claude", "sess-before-reset")):
            chat_before = global_chat.get_chat(con, main["id"], clock=lambda: t0)
        self.assertIsNotNone(chat_before["draft"])

        # Reset clears session & stale draft and adds divider; list_chats preview ignores reset divider.
        rst = global_chat.reset_chat(con, main["id"], clock=lambda: t1)
        self.assertTrue(rst["ok"])
        self.assertIsNone(rst["chat"]["draft"])
        self.assertEqual(
            con.execute("SELECT session, draft_json FROM global_chat_conversations WHERE id=?", (main["id"],)).fetchone()["session"],
            None,
        )
        self.assertIsNone(
            con.execute("SELECT draft_json FROM global_chat_conversations WHERE id=?", (main["id"],)).fetchone()["draft_json"]
        )
        listed = global_chat.list_chats(con, finalize=False, clock=lambda: t1)
        self.assertTrue(listed[0]["preview"].startswith("PRE_RESET_REPLY"))

        # Turn 2 after reset: fresh session (resume=None) and NO pre-reset history in prompt!
        with mock.patch.object(runner, "resolve", return_value={"tool": "claude"}), \
                mock.patch.object(runner, "launch", return_value="402 /tmp/gc-r2.log") as launch2:
            global_chat.send(con, main["id"], "POST_RESET_TOPIC_ONE", clock=lambda: t1)
        self.assertIsNone(launch2.call_args.kwargs["resume"])
        prompt2 = launch2.call_args.args[1]
        self.assertNotIn("PRE_RESET_SECRET_TOPIC", prompt2)
        self.assertNotIn("PRE_RESET_REPLY", prompt2)
        self.assertNotIn("Earlier Conversation History", prompt2)
        self.assertIn("POST_RESET_TOPIC_ONE", prompt2)

        with mock.patch.object(runner, "agent_state", return_value=(False, 0)), \
                mock.patch.object(runner, "last_message", return_value="POST_RESET_REPLY_ONE"), \
                mock.patch.object(runner, "window", return_value=(t1.timestamp(), t1.timestamp())), \
                mock.patch.object(runner, "session", return_value=("claude", "sess-after-reset")):
            global_chat.get_chat(con, main["id"], clock=lambda: t1)

        # Turn 3 with tool switch (claude -> codex): includes post-reset turn 2, still excludes pre-reset turn 1.
        with mock.patch.object(runner, "resolve", return_value={"tool": "codex"}), \
                mock.patch.object(runner, "launch", return_value="403 /tmp/gc-r3.log") as launch3:
            global_chat.send(con, main["id"], "POST_RESET_TOPIC_TWO", clock=lambda: t2)
        prompt3 = launch3.call_args.args[1]
        self.assertNotIn("PRE_RESET_SECRET_TOPIC", prompt3)
        self.assertNotIn("PRE_RESET_REPLY", prompt3)
        self.assertIn("Earlier Conversation History", prompt3)
        self.assertIn("POST_RESET_TOPIC_ONE", prompt3)
        self.assertIn("POST_RESET_REPLY_ONE", prompt3)
        self.assertIn("POST_RESET_TOPIC_TWO", prompt3)


class GlobalChatAttachmentsTest(GlobalChatTestBase):
    def test_upload_prompt_injection_validation_traversal_and_delete_cleanup(self):
        con = self.db()
        t0 = datetime(2026, 12, 20, 3, 0, tzinfo=timezone.utc)
        main = global_chat.main_chat(con, clock=lambda: t0)
        cid = main["id"]

        # Reject invalid names (including >240-byte UTF-8), invalid base64 / non-string data, oversized files, and too many files.
        for bad_name in ("../x.txt", "a/b.txt", ".env", "", "a\x00b", "x" * 121, "가" * 85 + ".txt"):
            with self.subTest(bad_name=bad_name), self.assertRaises(global_chat.GlobalChatError):
                global_chat.send(con, cid, "t", files=[{"name": bad_name, "data": _b64(b"x")}], clock=lambda: t0)
        for bad_data in ("not-base64!", 0, False, [], {}):
            with self.subTest(bad_data=bad_data), self.assertRaises(global_chat.GlobalChatError):
                global_chat.send(con, cid, "t", files=[{"name": "a.txt", "data": bad_data}], clock=lambda: t0)
        with mock.patch.object(global_chat, "MAX_FILE", 3), self.assertRaises(global_chat.GlobalChatError):
            global_chat.send(con, cid, "t", files=[{"name": "big.bin", "data": _b64(b"1234")}], clock=lambda: t0)
        with mock.patch.object(global_chat, "MAX_FILES", 1), self.assertRaises(global_chat.GlobalChatError):
            global_chat.send(
                con,
                cid,
                "t",
                files=[{"name": "1.txt", "data": _b64(b"1")}, {"name": "2.txt", "data": _b64(b"2")}],
                clock=lambda: t0,
            )
        self.assertFalse((self.data_dir / "global-chat-uploads" / cid).exists())

        # Valid file-only upload -> auto-titles by filename, injects paths & images into runner.
        with mock.patch.object(runner, "resolve", return_value={"tool": "codex"}), \
                mock.patch.object(runner, "launch", return_value="501 /tmp/gc-up.log") as launch_mock:
            global_chat.send(
                con,
                cid,
                None,
                files=[
                    {"name": "screen.png", "data": _b64(b"\x89PNG")},
                    {"name": "notes.txt", "data": _b64(b"hello")},
                ],
                clock=lambda: t0,
            )
        upload_dir = (self.data_dir / "global-chat-uploads" / cid).resolve()
        self.assertTrue(upload_dir.is_dir())
        stored_files = sorted(p.name for p in upload_dir.iterdir())
        self.assertEqual(len(stored_files), 2)
        png_stored = next(f for f in stored_files if f.endswith("screen.png"))
        txt_stored = next(f for f in stored_files if f.endswith("notes.txt"))
        prompt_arg = launch_mock.call_args.args[1]
        self.assertIn(f"- {upload_dir / png_stored} (이미지)", prompt_arg)
        self.assertIn(f"- {upload_dir / txt_stored}", prompt_arg)
        self.assertEqual(launch_mock.call_args.kwargs["images"], [str(upload_dir / png_stored)])

        # Title derived from filenames; stored user message has raw empty text + serialized attachments.
        with mock.patch.object(runner, "agent_state", return_value=(True, None)):
            loaded = global_chat.messages(con, cid, clock=lambda: t0)
        self.assertEqual(loaded["chat"]["title"], "screen.png notes.txt")
        user_msg = loaded["messages"][0]
        self.assertEqual(user_msg["text"], "")
        self.assertEqual([a["name"] for a in user_msg["attachments"]], ["screen.png", "notes.txt"])
        self.assertEqual([a["file"] for a in user_msg["attachments"]], [png_stored, txt_stored])
        q = parse_qs(urlsplit(user_msg["attachments"][1]["url"]).query)
        self.assertEqual(global_chat.file_path(q["id"][0], q["name"][0]).read_bytes(), b"hello")

        # Traversal & symlink defenses on file_path.
        secret = self.data_dir / "global-chat-uploads" / "secret.txt"
        secret.write_text("top-secret", encoding="utf-8")
        (upload_dir / "escape.txt").symlink_to(secret)
        for bad_cid, bad_name in (
            (cid, "../secret.txt"),
            (cid, ".."),
            (cid, "escape.txt"),
            (cid, "a\x00b.txt"),
            (cid, "a" * 300),
            ("../global-chat-uploads", "secret.txt"),
            (cid, ""),
        ):
            self.assertIsNone(global_chat.file_path(bad_cid, bad_name))

        # Busy chat refuses upload before touching disk.
        before_files = sorted(p.name for p in upload_dir.iterdir())
        with mock.patch.object(runner, "agent_state", return_value=(True, None)), \
                self.assertRaises(global_chat.GlobalChatConflict):
            global_chat.send(con, cid, "busy", files=[{"name": "extra.txt", "data": _b64(b"z")}], clock=lambda: t0)
        self.assertEqual(sorted(p.name for p in upload_dir.iterdir()), before_files)

        # Delete removes upload directory cleanly.
        with mock.patch.object(runner, "stop"):
            global_chat.delete_chat(con, cid)
        self.assertFalse(upload_dir.exists())

        # Symlinked conversation upload dir is blocked on send and file_path, and never traversed on delete.
        victim = self.tmp / "victim"
        victim.mkdir()
        (victim / "keep.txt").write_text("safe", encoding="utf-8")
        main2 = global_chat.main_chat(con, clock=lambda: t0)
        cid2 = main2["id"]
        (self.data_dir / "global-chat-uploads").mkdir(parents=True, exist_ok=True)
        (self.data_dir / "global-chat-uploads" / cid2).symlink_to(victim, target_is_directory=True)
        self.assertIsNone(global_chat.file_path(cid2, "keep.txt"))
        with self.assertRaises(global_chat.GlobalChatError):
            global_chat.send(con, cid2, "t", files=[{"name": "x.txt", "data": _b64(b"x")}], clock=lambda: t0)
        global_chat.delete_chat(con, cid2)
        self.assertTrue((victim / "keep.txt").is_file())

    def test_cli_tp_chat_attach_for_global_chat_assistant_turn(self):
        con = self.db()
        t0 = datetime(2026, 12, 20, 4, 0, tzinfo=timezone.utc)
        main = global_chat.main_chat(con, clock=lambda: t0)
        cid = main["id"]

        shot = self.tmp / "chart.png"
        shot.write_bytes(b"\x89PNG-out")
        with mock.patch.object(runner, "resolve", return_value={"tool": "claude"}), \
                mock.patch.object(runner, "launch", return_value="601 /tmp/gc-cli-attach.log"):
            res = global_chat.send(con, cid, "차트 만들어줘", clock=lambda: t0)
        turn = res["turn"]

        # `tp chat attach` attaches to the running global chat assistant turn.
        buf = io.StringIO()
        with mock.patch.dict(os.environ, {"TP_CHAT_ID": cid, "TP_CHAT_TURN_ID": str(turn)}), \
                mock.patch.object(runner, "running", return_value=True), \
                contextlib.redirect_stdout(buf):
            cli.main(["chat", "attach", str(shot)])
        self.assertIn("1개", buf.getvalue())

        # Attachment-only reply (empty text, exit 0) finalizes as succeeded (failed=False).
        with mock.patch.object(runner, "agent_state", return_value=(False, 0)), \
                mock.patch.object(runner, "last_message", return_value=""), \
                mock.patch.object(runner, "window", return_value=(t0.timestamp(), t0.timestamp())), \
                mock.patch.object(runner, "session", return_value=("claude", "sess-att")):
            loaded = global_chat.messages(con, cid, clock=lambda: t0)
        reply = loaded["messages"][-1]
        self.assertFalse(reply["failed"])
        self.assertEqual(reply["text"], "")
        self.assertEqual(len(reply["attachments"]), 1)
        self.assertEqual(reply["attachments"][0]["name"], "chart.png")
        self.assertEqual(
            global_chat.file_path(cid, reply["attachments"][0]["file"]).read_bytes(),
            b"\x89PNG-out",
        )

        # Attaching to an already finished turn fails.
        with mock.patch.dict(os.environ, {"TP_CHAT_ID": cid, "TP_CHAT_TURN_ID": str(turn)}), \
                self.assertRaises(global_chat.GlobalChatConflict):
            global_chat.attach(con, [shot])


class GlobalChatRemoteFileTokenAuthTest(GlobalChatTestBase):
    def setUp(self):
        super().setUp()
        lan._file_tokens.clear()
        self.addCleanup(lan._file_tokens.clear)
        self.enterContext(mock.patch.dict(os.environ, TP_MODE="docker", TP_ORG="example-org", TP_ADMINS="owner"))
        self.enterContext(mock.patch.object(server, "ROOT", self.tmp))
        self.srv = self.enterContext(ThreadingHTTPServer(("127.0.0.1", 0), server.H))
        threading.Thread(target=self.srv.serve_forever, args=(0.005,), daemon=True).start()
        self.addCleanup(self.srv.shutdown)

    def _raw_call(
        self,
        method: str,
        path: str,
        body: object = None,
        *,
        bearer: str | None = None,
        origin: str | None = None,
    ) -> tuple[int, bytes, dict[str, str]]:
        headers: dict[str, str] = {"Host": f"127.0.0.1:{self.srv.server_port}"}
        if bearer:
            headers["Authorization"] = f"Bearer {bearer}"
        if origin:
            headers["Origin"] = origin
        raw = None
        if body is not None:
            raw = json.dumps(body).encode("utf-8")
            headers["Content-Type"] = "application/json"
        with closing(http.client.HTTPConnection("127.0.0.1", self.srv.server_port, timeout=5)) as conn:
            conn.request(method, path, raw, headers)
            resp = conn.getresponse()
            return resp.status, resp.read(), dict(resp.getheaders())

    def test_global_chat_file_token_auth_headers_expiry_and_scope_isolation(self):
        con = self.db()
        main = global_chat.main_chat(con)
        cid = main["id"]
        upload_dir = (self.data_dir / "global-chat-uploads" / cid).resolve()
        upload_dir.mkdir(parents=True, exist_ok=True)
        stored = "abcd1234-shot.png"
        png_bytes = b"\x89PNG\r\n\x1a\nglobal-png"
        (upload_dir / stored).write_bytes(png_bytes)

        sid = lan.new_session("owner", "example-org", "127.0.0.1")
        origin = f"http://127.0.0.1:{self.srv.server_port}"

        # Unauthenticated file request is 401.
        self.assertEqual(self._raw_call("GET", f"/api/global-chat/file?id={cid}&name={stored}")[0], 401)

        # Direct Bearer fetch succeeds with CORS + nosniff.
        code, body, hdrs = self._raw_call(
            "GET",
            f"/api/global-chat/file?id={cid}&name={stored}",
            bearer=sid,
            origin=origin,
        )
        self.assertEqual(code, 200)
        self.assertEqual(body, png_bytes)
        self.assertEqual(hdrs.get("X-Content-Type-Options"), "nosniff")
        self.assertEqual(hdrs.get("Cache-Control"), "private, max-age=86400")

        # Issue short-lived file token via POST /api/global-chat/file-token.
        code_ft, raw_ft, _ = self._raw_call(
            "POST",
            "/api/global-chat/file-token",
            {"id": cid, "name": stored},
            bearer=sid,
            origin=origin,
        )
        self.assertEqual(code_ft, 200)
        ft_doc = json.loads(raw_ft.decode("utf-8"))
        ft = ft_doc["token"]

        # Token works on GET /api/global-chat/file without Bearer/Cookie and sets strict no-store headers.
        code_get, body_get, hdrs_get = self._raw_call("GET", ft_doc["url"])
        self.assertEqual(code_get, 200)
        self.assertEqual(body_get, png_bytes)
        self.assertEqual(hdrs_get.get("Cache-Control"), "private, no-store")
        self.assertEqual(hdrs_get.get("Referrer-Policy"), "no-referrer")
        self.assertEqual(hdrs_get.get("X-Content-Type-Options"), "nosniff")

        # Token cannot be replayed on /api/chat/file or for another file name.
        self.assertEqual(self._raw_call("GET", f"/api/chat/file?id={cid}&name={stored}&ft={ft}")[0], 401)
        self.assertEqual(self._raw_call("GET", f"/api/global-chat/file?id={cid}&name=other.png&ft={ft}")[0], 401)

        # Project chat file token cannot be replayed on /api/global-chat/file.
        proj_ft = lan.issue_file_token(cid, stored, sid=sid, scope="chat")["token"]
        self.assertEqual(self._raw_call("GET", f"/api/global-chat/file?id={cid}&name={stored}&ft={proj_ft}")[0], 401)

        # Expired token is rejected.
        lan._file_tokens[ft]["exp"] = time.time() - 1
        self.assertEqual(self._raw_call("GET", ft_doc["url"])[0], 401)

        # Logout invalidates issued tokens.
        _, raw_ft2, _ = self._raw_call(
            "POST",
            "/api/global-chat/file-token",
            {"id": cid, "name": stored},
            bearer=sid,
            origin=origin,
        )
        ft_doc2 = json.loads(raw_ft2.decode("utf-8"))
        self._raw_call("POST", "/api/lan/logout", {}, bearer=sid, origin=origin)
        self.assertEqual(self._raw_call("GET", ft_doc2["url"])[0], 401)


if __name__ == "__main__":
    unittest.main()
