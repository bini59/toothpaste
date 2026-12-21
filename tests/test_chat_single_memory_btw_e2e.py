"""TOOTHPASTE-485: End-to-end integration test for single chat, reset, memory, FTS5 search, /btw, and token metrics."""
from __future__ import annotations

import argparse
import http.client
import io
import json
import os
import tempfile
import threading
import unittest
from contextlib import closing, redirect_stdout
from datetime import datetime, timedelta, timezone
from pathlib import Path
from unittest import mock

import _fast_db
from ticket_pilot import chat as CH
from ticket_pilot import cli_pipeline, config, runtime, server
from ticket_pilot.effects import VirtualClock
from ticket_pilot.storage import config_io, connection
from ticket_pilot.storage import db as storage_db


class _FakeRunner:
    def __init__(self, clock: VirtualClock):
        self.clock = clock
        self.launches: list[dict] = []
        self.turns: dict[str, dict] = {}
        self.counter = 0

    def resolve(self, agent=None):
        tool = (agent or {}).get("tool") or "claude"
        return {"tool": tool, "model": (agent or {}).get("model"), "effort": None, "ultracode": False}

    def describe(self, agent=None):
        tool = self.resolve(agent)["tool"]
        return {"tool": tool, "label": tool}

    def launch(self, cwd, prompt, tag, *, agent=None, resume=None, **kwargs):
        self.counter += 1
        handle = f"run-{self.counter}"
        tool = self.resolve(agent)["tool"]
        self.launches.append(
            {
                "handle": handle,
                "cwd": cwd,
                "prompt": prompt,
                "tag": tag,
                "tool": tool,
                "resume": resume,
                "fork_session": kwargs.get("fork_session", False),
            }
        )
        self.turns[handle] = {
            "alive": True,
            "code": 0,
            "reply": "",
            "tool": tool,
            "session": f"sid-{handle}",
            "end": None,
            "usage": (None, None, None, None, None),
        }
        return handle

    def finish(
        self,
        handle: str,
        reply: str,
        *,
        code: int = 0,
        session: str | None = None,
        usage: tuple[int | None, int | None, int | None, int | None, int | None] = (None, None, None, None, None),
    ):
        t = self.turns[handle]
        t["alive"] = False
        t["code"] = code
        t["reply"] = reply
        if session is not None:
            t["session"] = session
        t["end"] = self.clock.time()
        t["usage"] = usage

    def agent_state(self, handle):
        t = self.turns[handle]
        return t["alive"], t["code"]

    def last_message(self, handle, _limit=200_000):
        return self.turns[handle]["reply"]

    def window(self, handle):
        end = self.turns[handle]["end"]
        return end, end

    def turn_usage(self, handle, _end=None):
        return self.turns[handle]["usage"]

    def session(self, handle):
        t = self.turns[handle]
        return t["tool"], t["session"]

    def settings_of(self, handle):
        t = self.turns.get(handle)
        return {"agent": t["tool"] if t else "claude"}

    def stream_snapshot(self, _handle):
        return {"text": "", "tools": [], "log": ""}

    def log_path(self, _handle):
        return None

    def stop(self, handle):
        if handle in self.turns:
            self.turns[handle]["alive"] = False
            self.turns[handle]["code"] = 143
            self.turns[handle]["end"] = self.clock.time()


class ChatSingleMemoryBtwE2ETest(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        self.repo_dir = self.root / "repo-main"
        self.repo_dir.mkdir()
        self.codex_dir = self.root / "repo-codex"
        self.codex_dir.mkdir()
        self.db_path = self.root / "tp.db"
        _fast_db.seed_empty_db(self.db_path)

        self.start_dt = datetime(2026, 12, 17, 10, 0, 0, tzinfo=timezone.utc)
        self.clock = VirtualClock(self.start_dt)
        self.enterContext(mock.patch("ticket_pilot.effects.active_clock", return_value=self.clock))
        self.enterContext(mock.patch("ticket_pilot.storage.records.active_clock", return_value=self.clock))
        self.enterContext(mock.patch.object(CH, "active_clock", return_value=self.clock))
        self.fake_runner = _FakeRunner(self.clock)

        self.enterContext(mock.patch.dict(os.environ, {"TP_DB": str(self.db_path), "TP_MODE": "host"}, clear=False))
        self.enterContext(mock.patch.object(runtime, "DATA", self.root))
        self.enterContext(mock.patch.object(runtime, "DB_PATH", self.db_path))
        self.enterContext(mock.patch.object(connection, "_main_connections", {}))
        self.enterContext(mock.patch.object(CH, "DATA", self.root))
        self.enterContext(mock.patch.object(CH, "UPLOADS", self.root / "chat-uploads"))
        self.enterContext(mock.patch.object(CH, "_BTW_THREADS", {}))
        self.enterContext(mock.patch.object(CH, "R", self.fake_runner))
        self.enterContext(mock.patch.object(CH, "now", self._now_iso))
        self.enterContext(mock.patch.object(config, "backup_dir", return_value=self.root / "backups"))

        config_io.config_cache_clear()
        self.addCleanup(config_io.config_cache_clear)
        config.update_many(
            [
                {"scope": "global", "value": {"owner_name": "시유후", "asana_enabled": False, "agent": "claude"}},
                {"scope": "repo.alpha-repo", "value": {"path": str(self.repo_dir), "github": "example/alpha"}},
                {
                    "scope": "repo.beta-repo",
                    "value": {"path": str(self.codex_dir), "github": "example/beta", "agent": {"tool": "codex"}},
                },
                {
                    "scope": "project.alpha",
                    "value": {
                        "name": "Alpha",
                        "source": "github",
                        "repos": [{"repo": "alpha-repo", "role": "app", "default": True}],
                    },
                },
                {
                    "scope": "project.beta",
                    "value": {
                        "name": "Beta",
                        "source": "github",
                        "repos": [{"repo": "beta-repo", "role": "app", "default": True}],
                    },
                },
            ],
            actor="cli",
        )
        self.con = storage_db.db()
        self.addCleanup(connection.close_db, self.con)
        self.srv = self.enterContext(server.DashboardHTTPServer(("127.0.0.1", 0), server.H))
        self.port = self.srv.server_port
        self.thread = threading.Thread(target=self.srv.serve_forever, args=(0.005,), daemon=True)
        self.thread.start()
        self.addCleanup(self.srv.shutdown)

    def tearDown(self):
        self.srv.shutdown()
        self.thread.join(timeout=3)
        with CH._BTW_LOCK:
            CH._BTW_THREADS.clear()
        config_io.config_cache_clear()

    def _now_iso(self) -> str:
        return datetime.fromtimestamp(self.clock.time(), timezone.utc).isoformat(timespec="seconds")

    def _req(self, method: str, path: str, body: dict | None = None) -> tuple[int, dict]:
        headers = {"Host": f"127.0.0.1:{self.port}"}
        payload = None
        if body is not None:
            payload = json.dumps(body).encode("utf-8")
            headers["Content-Type"] = "application/json"
            headers["Origin"] = f"http://127.0.0.1:{self.port}"
        elif method in ("POST", "PUT", "DELETE"):
            headers["Origin"] = f"http://127.0.0.1:{self.port}"
        with closing(http.client.HTTPConnection("127.0.0.1", self.port, timeout=10)) as conn:
            conn.request(method, path, body=payload, headers=headers)
            resp = conn.getresponse()
            raw = resp.read()
            return resp.status, json.loads(raw.decode("utf-8")) if raw else {}

    def test_full_single_chat_reset_memory_search_btw_and_compaction_metrics(self):
        # 1. Single main chat timeline + turn 1
        code, main_data = self._req("GET", "/api/chat/main?project=alpha")
        self.assertEqual(code, 200)
        main_id = main_data["conversation"]["id"]
        self.assertTrue(main_data["conversation"]["is_main"])

        code, sent1 = self._req("POST", "/api/chat/send", {"id": main_id, "text": "아키텍처 결정: SQLite FTS5 사용"})
        self.assertEqual(code, 200)
        h1 = self.fake_runner.launches[-1]["handle"]
        self.fake_runner.finish(
            h1,
            "FTS5 인덱스를 chat_messages에 연결했습니다.",
            session="sid-main-1",
            usage=(1200, 4000, 300, 500, 5500),
        )
        code, msgs1 = self._req("GET", f"/api/chat/messages?id={main_id}")
        self.assertEqual(code, 200)
        self.assertEqual(msgs1["conversation"]["session"], "sid-main-1")

        # 2. Manual session reset -> records boundary marker + before_context_tokens
        self.clock.advance(60)
        code, reset_res = self._req("POST", "/api/chat/reset", {"project": "alpha"})
        self.assertEqual(code, 200)
        self.assertTrue(reset_res["ok"])
        code, msgs_after_reset = self._req("GET", f"/api/chat/messages?id={main_id}")
        self.assertEqual(code, 200)
        self.assertIsNone(msgs_after_reset["conversation"]["session"])
        self.assertEqual(msgs_after_reset["messages"][-1]["role"], "reset")

        # 3. Project memory update -> next fresh turn receives <project_memory> + search hint
        code, mem_res = self._req(
            "PUT",
            "/api/chat/memory",
            {"project": "alpha", "content": "- 검색 엔진은 SQLite FTS5 unicode61을 사용한다."},
        )
        self.assertEqual(code, 200)
        self.assertIn("FTS5", mem_res["content"])

        code, _ = self._req("POST", "/api/chat/send", {"id": main_id, "text": "새 주제로 배포 전략 정리해 줘"})
        self.assertEqual(code, 200)
        launch2 = self.fake_runner.launches[-1]
        self.assertIsNone(launch2["resume"])
        self.assertIn("<project_memory>", launch2["prompt"])
        self.assertIn("SQLite FTS5 unicode61", launch2["prompt"])
        self.assertIn("chat search", launch2["prompt"])
        self.fake_runner.finish(
            launch2["handle"],
            "배포 전략을 정리했습니다.",
            session="sid-main-2",
            usage=(800, 2000, 200, 400, 3000),
        )
        self._req("GET", f"/api/chat/messages?id={main_id}")

        # 4. Past archive search via HTTP API and CLI `tp chat search`
        code, search_res = self._req("GET", "/api/chat/search?project=alpha&q=FTS5")
        self.assertEqual(code, 200)
        self.assertGreaterEqual(len(search_res["results"]), 1)
        self.assertEqual(search_res["results"][0]["conversation_id"], main_id)

        cli_out = io.StringIO()
        with redirect_stdout(cli_out):
            cli_pipeline.cmd_chat_search(argparse.Namespace(query="FTS5", project="alpha", limit=10, json=False))
        self.assertIn("FTS5", cli_out.getvalue())

        # 5. /btw parallel multi-turn: warm Claude cache -> fork (2 turns)
        self.clock.advance(30)  # within 4-minute warm window
        code, btw1 = self._req("POST", "/api/chat/btw/send", {"project": "alpha", "text": "방금 배포 전략 요약해 줘"})
        self.assertEqual(code, 200)
        self.assertEqual(btw1["mode"], "fork")
        self.assertEqual(btw1["reason"], "warm_claude_cache")
        btw_tid = btw1["thread_id"]
        h_btw1 = self.fake_runner.launches[-1]["handle"]
        self.assertTrue(self.fake_runner.launches[-1]["fork_session"])
        self.fake_runner.finish(
            h_btw1,
            "배포는 staging 검증 후 main으로 승격합니다.",
            session="sid-btw-fork-1",
            usage=(100, 2800, 50, 150, 2950),
        )
        btw_st1 = CH.btw_state(btw_tid)
        self.assertFalse(btw_st1["running"])

        # Follow-up turn in same forked /btw thread
        code, btw2 = self._req("POST", "/api/chat/btw/send", {"thread_id": btw_tid, "text": "롤백 절차도 한 줄로"})
        self.assertEqual(code, 200)
        self.assertEqual(btw2["mode"], "fork")
        h_btw2 = self.fake_runner.launches[-1]["handle"]
        self.assertEqual(self.fake_runner.launches[-1]["resume"], "sid-btw-fork-1")
        self.fake_runner.finish(
            h_btw2,
            "문제 시 해당 PR을 revert 후 재배포합니다.",
            session="sid-btw-fork-1",
            usage=(80, 3100, 40, 120, 3220),
        )
        CH.btw_state(btw_tid)

        # 6. Promote /btw answer to project memory and close thread
        code, promoted = self._req("POST", "/api/chat/btw/promote", {"thread_id": btw_tid, "mode": "append"})
        self.assertEqual(code, 200)
        self.assertIn("SQLite FTS5 unicode61", promoted["content"])
        self.assertIn("revert 후 재배포", promoted["content"])

        code, deleted = self._req("DELETE", f"/api/chat/btw?thread_id={btw_tid}")
        self.assertEqual(code, 200)
        self.assertTrue(deleted["ok"])

        # 7. Parallel /btw while main chat is busy -> lightweight fallback
        code, _ = self._req("POST", "/api/chat/send", {"id": main_id, "text": "긴 리팩터링 분석 진행해 줘"})
        self.assertEqual(code, 200)
        h_main_busy = self.fake_runner.launches[-1]["handle"]

        code, btw_busy = self._req("POST", "/api/chat/btw/send", {"project": "alpha", "text": "테스트 명령어 뭐였지?"})
        self.assertEqual(code, 200)
        self.assertEqual(btw_busy["mode"], "lightweight")
        self.assertEqual(btw_busy["reason"], "main_busy")
        h_btw_light = self.fake_runner.launches[-1]["handle"]
        self.assertFalse(self.fake_runner.launches[-1]["fork_session"])
        self.fake_runner.finish(
            h_btw_light,
            "python3 scripts/run_unit_tests.py 입니다.",
            session="sid-btw-light-1",
            usage=(400, 0, 100, 80, 500),
        )
        # Deleting right away should still finalize & persist the turn's metrics
        code, _ = self._req("DELETE", f"/api/chat/btw?thread_id={btw_busy['thread_id']}")
        self.assertEqual(code, 200)
        # Main chat is still running untouched
        self.fake_runner.finish(h_main_busy, "리팩터링 분석 완료", session="sid-main-2", usage=(500, 3000, 100, 200, 3600))
        self._req("GET", f"/api/chat/messages?id={main_id}")

        # 8. Auto reset for non-Claude idle session exceeding compact_min_tokens
        code, beta_main = self._req("GET", "/api/chat/main?project=beta")
        self.assertEqual(code, 200)
        beta_id = beta_main["conversation"]["id"]
        self._req("POST", "/api/chat/send", {"id": beta_id, "text": "큰 컨텍스트 작업", "agent": {"tool": "codex"}})
        h_beta = self.fake_runner.launches[-1]["handle"]
        self.fake_runner.finish(
            h_beta,
            "완료",
            session="sid-codex-1",
            usage=(65_000, 0, 0, 500, 65_000),
        )
        self._req("GET", f"/api/chat/messages?id={beta_id}")

        self.clock.advance(60 * 60)  # 60 min idle (> 50 min default)
        CH.compact_idle(storage_db.db())

        # 9. Verify /api/chat/compactions returns accurate reset + /btw fork/fallback token metrics
        code, metrics = self._req("GET", "/api/chat/compactions?days=30")
        self.assertEqual(code, 200)
        resets = metrics["resets"]
        self.assertEqual(resets["total"], 2)
        self.assertEqual(resets["manual"], 1)
        self.assertEqual(resets["auto"], 1)
        # Manual reset had 5500 context tokens, auto reset had 65000 -> avg = 35250
        self.assertEqual(resets["avg_before_context_tokens"], 35250)

        btw = metrics["btw"]
        self.assertEqual(btw["total"], 3)
        self.assertEqual(btw["fork"], 2)
        self.assertEqual(btw["lightweight"], 1)
        self.assertEqual(btw["failed"], 0)
        self.assertEqual(btw["measured"], 3)
        self.assertAlmostEqual(btw["fork_ratio"], 2 / 3, places=4)
        self.assertAlmostEqual(btw["lightweight_ratio"], 1 / 3, places=4)
        # Fork tokens: (100+2800+50+150=3100) + (80+3100+40+120=3340) = 6440
        # Lightweight tokens: (400+0+100+80=580)
        self.assertEqual(btw["fork_tokens"], 6440)
        self.assertEqual(btw["lightweight_tokens"], 580)
        self.assertEqual(btw["total_tokens"], 7020)
        self.assertEqual(btw["cache_read_tokens"], 5900)
        self.assertEqual(btw["fork_cache_read_tokens"], 5900)
        self.assertEqual(btw["lightweight_cache_read_tokens"], 0)
        # Non-cache tokens: fork (100+50+150 + 80+40+120 = 540), lightweight (400+100+80 = 580) -> total 1120
        self.assertEqual(btw["fork_non_cache_tokens"], 540)
        self.assertEqual(btw["lightweight_non_cache_tokens"], 580)
        self.assertEqual(btw["non_cache_tokens"], 1120)

        # 10. Period filtering: advance 10 days -> days=7 sees 0, days=30 sees all
        self.clock.advance(timedelta(days=10).total_seconds())
        code, m7 = self._req("GET", "/api/chat/compactions?days=7")
        self.assertEqual(code, 200)
        self.assertEqual(m7["resets"]["total"], 0)
        self.assertEqual(m7["btw"]["total"], 0)
        self.assertIsNone(m7["btw"]["fork_ratio"])

        code, m_all = self._req("GET", "/api/chat/compactions?days=all")
        self.assertEqual(code, 200)
        self.assertEqual(m_all["resets"]["total"], 2)
        self.assertEqual(m_all["btw"]["total"], 3)

    def test_guide_documents_single_chat_memory_btw_and_metrics(self):
        guide = (Path(__file__).resolve().parent.parent / "docs" / "guide.md").read_text(encoding="utf-8")
        for needle in (
            "## chat · 프로젝트 채팅",
            "새 주제로 전환",
            "프로젝트 상시 메모리",
            "4,000자",
            "/btw",
            "메모리에 반영",
            "tp chat search",
            "세션 리셋",
            "포크 · 폴백",
        ):
            self.assertIn(needle, guide)


if __name__ == "__main__":
    unittest.main()
