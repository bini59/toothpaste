"""Tests for global standalone chat (#chat): project-draft parser, add_dirs fallback, sessions, HTTP API, and SSE."""
from __future__ import annotations

import http.client
import json
import os
import tempfile
import threading
import unittest
from contextlib import closing
from datetime import datetime, timezone
from http.server import ThreadingHTTPServer
from pathlib import Path
from unittest import mock

import _fast_db
from ticket_pilot import config, global_chat, runner, runtime, server, tick
from ticket_pilot.http_api import stream
from ticket_pilot.storage import config_io, connection
from ticket_pilot.storage import db as storage_db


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
                        "owner": "bini59",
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
        reply_text = '제안입니다.\n```project-draft\n{"name":"Streamed Proj","source":"github","repos":[{"github":"bini59/demo"}]}\n```'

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


if __name__ == "__main__":
    unittest.main()
