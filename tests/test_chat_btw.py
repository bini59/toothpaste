"""TOOTHPASTE-482: /btw ephemeral side-panel fork backend, token guardrail, and memory promotion."""
from __future__ import annotations

import base64
import http.client
import json
import os
import tempfile
import threading
import unittest
from contextlib import closing
from datetime import datetime, timedelta, timezone
from pathlib import Path
from unittest import mock

import _fast_db
from ticket_pilot import chat as CH
from ticket_pilot import config, runner, runtime, server
from ticket_pilot.agents import claude as claude_agent
from ticket_pilot.effects import VirtualClock
from ticket_pilot.storage import config_io, connection
from ticket_pilot.storage import db as storage_db


def _parse_sse(raw: bytes) -> list[tuple[str, dict]]:
    events: list[tuple[str, dict]] = []
    for block in raw.decode("utf-8", errors="replace").split("\n\n"):
        if not block.strip():
            continue
        ev_name = None
        data_lines: list[str] = []
        for line in block.splitlines():
            if line.startswith("event:"):
                ev_name = line.partition(":")[2].strip()
            elif line.startswith("data:"):
                data_lines.append(line.partition(":")[2].strip())
        if ev_name and data_lines:
            events.append((ev_name, json.loads("\n".join(data_lines))))
    return events


class ClaudeForkSessionTest(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()

    def test_runner_command_passes_fork_session_only_for_claude_resume(self):
        base = {"model": None, "effort": None, "ultracode": False, "session": "sid-main"}

        # Claude + resume + fork_session => --resume sid-main --fork-session
        cmd_fork = runner.command(
            {**base, "tool": "claude", "resume": "sid-main", "fork_session": True},
            self.root / "fork.log",
        )
        self.assertIn("--resume", cmd_fork)
        self.assertIn("sid-main", cmd_fork)
        self.assertIn("--fork-session", cmd_fork)

        # Claude + resume without fork_session => no --fork-session
        cmd_resume = runner.command(
            {**base, "tool": "claude", "resume": "sid-main", "fork_session": False},
            self.root / "resume.log",
        )
        self.assertIn("--resume", cmd_resume)
        self.assertNotIn("--fork-session", cmd_resume)

        # Claude without resume => --session-id, never --fork-session
        cmd_new = runner.command(
            {**base, "tool": "claude", "resume": None, "fork_session": True},
            self.root / "new.log",
        )
        self.assertIn("--session-id", cmd_new)
        self.assertNotIn("--fork-session", cmd_new)

        # Claude compact => never --fork-session
        cmd_compact = runner.command(
            {**base, "tool": "claude", "resume": "sid-main", "fork_session": True, "compact": True},
            self.root / "compact.log",
        )
        self.assertNotIn("--fork-session", cmd_compact)

        # Codex / Agy => never --fork-session
        cmd_codex = runner.command(
            {**base, "tool": "codex", "resume": "sid-main", "fork_session": True},
            self.root / "codex.log",
        )
        self.assertNotIn("--fork-session", cmd_codex)
        cmd_agy = runner.command(
            {**base, "tool": "agy", "resume": "sid-main", "fork_session": True},
            self.root / "agy.log",
        )
        self.assertNotIn("--fork-session", cmd_agy)

    def test_log_session_extracts_forked_id_and_never_returns_parent_id(self):
        log = self.root / "forked.log"
        log.write_text(
            json.dumps({"type": "system", "subtype": "init", "session_id": "sid-parent-001"}) + "\n"
            + json.dumps({"type": "result", "session_id": "sid-forked-999", "result": "ok"}) + "\n",
            encoding="utf-8",
        )
        meta = {
            "agent": "claude",
            "session": None,
            "fork_session": True,
            "parent_session": "sid-parent-001",
            "stream_events": True,
        }
        self.assertEqual(runner.log_session(log, meta), ("claude", "sid-forked-999"))
        self.assertEqual(claude_agent.stream_session_id(log, exclude="sid-parent-001"), "sid-forked-999")

        # If log only echoed parent session ID (or had none), log_session returns None instead of parent ID.
        same_log = self.root / "same.log"
        same_log.write_text(
            json.dumps({"type": "system", "subtype": "init", "session_id": "sid-parent-001"}) + "\n",
            encoding="utf-8",
        )
        self.assertEqual(runner.log_session(same_log, meta), ("claude", None))


class ChatBtwBackendAndHTTPTest(unittest.TestCase):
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

        self.clock = VirtualClock(datetime(2026, 12, 17, 12, 0, 0, tzinfo=timezone.utc))
        self.enterContext(mock.patch("ticket_pilot.effects.active_clock", return_value=self.clock))
        self.enterContext(mock.patch("ticket_pilot.storage.records.active_clock", return_value=self.clock))
        self.enterContext(mock.patch.object(CH, "active_clock", return_value=self.clock))

        config.update_many([
            {"scope": "global", "value": {"owner_name": "Owner", "asana_enabled": False, "agent": "claude"}},
            {"scope": "repo.alpha", "value": {"path": str(self.root), "github": "example/alpha"}},
            {"scope": "repo.codexrepo", "value": {"path": str(self.root), "github": "example/codexrepo",
                                                  "agent": {"tool": "codex"}}},
            {"scope": "repo.agyrepo", "value": {"path": str(self.root), "github": "example/agyrepo",
                                                "agent": {"tool": "agy"}}},
            {"scope": "project.proj-claude", "value": {"name": "Claude Project", "source": "github",
                                                       "repos": [{"repo": "alpha", "role": "app", "default": True}]}},
            {"scope": "project.proj-codex", "value": {"name": "Codex Project", "source": "github",
                                                      "repos": [{"repo": "codexrepo", "role": "app", "default": True}]}},
            {"scope": "project.proj-agy", "value": {"name": "Agy Project", "source": "github",
                                                    "repos": [{"repo": "agyrepo", "role": "app", "default": True}]}},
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

    def call_raw(self, method: str, path: str):
        with closing(http.client.HTTPConnection("127.0.0.1", self.srv.server_port, timeout=5)) as conn:
            conn.request(method, path)
            resp = conn.getresponse()
            return resp.status, resp.getheader("Content-Type"), resp.read()

    def _seed_main_chat(
        self,
        project_id: str,
        repo: str,
        tool: str,
        session: str | None,
        *,
        finished_ago_seconds: int = 60,
        running: bool = False,
        turns: list[tuple[str, str]] | None = None,
    ) -> str:
        conv_id = "c" + project_id.replace("-", "")[:16].ljust(16, "0")
        finished_dt = self.clock.now_utc() - timedelta(seconds=finished_ago_seconds)
        finished_iso = finished_dt.isoformat(timespec="seconds")
        self.con.execute(
            "INSERT INTO chat_conversations(id,project_id,repo,title,session,tool,created_at,updated_at,is_main) "
            "VALUES(?,?,?,?,?,?,?,?,1)",
            (conv_id, project_id, repo, "Main", session, tool, finished_iso, finished_iso),
        )
        for u_text, a_text in (turns or [("메인 질문 1", "메인 답변 1")]):
            self.con.execute(
                "INSERT INTO chat_messages(conversation_id,role,text,ts,failed,finished_at) VALUES(?,?,?,?,0,?)",
                (conv_id, "user", u_text, finished_iso, finished_iso),
            )
            self.con.execute(
                "INSERT INTO chat_messages(conversation_id,role,text,ts,failed,finished_at,claude_session_id) "
                "VALUES(?,?,?,?,0,?,?)",
                (conv_id, "assistant", a_text, finished_iso, finished_iso, session if tool == "claude" else None),
            )
        if running:
            self.con.execute(
                "INSERT INTO chat_messages(conversation_id,role,text,ts,handle) VALUES(?,?,NULL,?,?)",
                (conv_id, "assistant", self.clock.now_iso(), "99999 /tmp/main-running.log"),
            )
        self.con.commit()
        return conv_id

    def test_token_guardrail_warm_claude_forks_session(self):
        self._seed_main_chat(
            "proj-claude", "alpha", "claude", "sid-main-warm",
            finished_ago_seconds=120,  # 2 minutes ago <= 4 minutes
        )
        launched: list[dict] = []

        def fake_launch(cwd, prompt, tag, **kwargs):
            launched.append({"cwd": cwd, "prompt": prompt, "tag": tag, **kwargs})
            return f"12345 {self.root / 'btw-warm.log'}"

        with mock.patch.object(runner, "launch", side_effect=fake_launch):
            code, data = self.call("POST", "/api/chat/btw/send", {"project": "proj-claude", "text": "빠른 질문"})

        self.assertEqual(code, 200)
        self.assertEqual(data["mode"], "fork")
        self.assertEqual(data["reason"], "warm_claude_cache")
        self.assertEqual(len(launched), 1)
        self.assertEqual(launched[0]["resume"], "sid-main-warm")
        self.assertTrue(launched[0]["fork_session"])
        self.assertNotIn("chat_turn", launched[0])
        self.assertIn("빠른 질문", launched[0]["prompt"])

    def test_token_guardrail_cold_claude_uses_lightweight_fallback(self):
        self._seed_main_chat(
            "proj-claude", "alpha", "claude", "sid-main-cold",
            finished_ago_seconds=5 * 60,  # 5 minutes ago > 4 minutes
            turns=[
                ("오래된 질문 0", "오래된 답변 0"),
                ("최근 질문 1", "최근 답변 1"),
                ("최근 질문 2", "최근 답변 2"),
                ("최근 질문 3", "최근 답변 3"),
            ],
        )
        CH.set_memory("proj-claude", "상시 메모리: 배포는 Flux GitOps 사용", updated_by="Owner")
        launched: list[dict] = []

        def fake_launch(cwd, prompt, tag, **kwargs):
            launched.append({"cwd": cwd, "prompt": prompt, "tag": tag, **kwargs})
            return f"12346 {self.root / 'btw-cold.log'}"

        with mock.patch.object(runner, "launch", side_effect=fake_launch):
            code, data = self.call("POST", "/api/chat/btw/send", {"project": "proj-claude", "text": "캐시 만료 질문"})

        self.assertEqual(code, 200)
        self.assertEqual(data["mode"], "lightweight")
        self.assertEqual(data["reason"], "cache_cold")
        self.assertIsNone(launched[0]["resume"])
        self.assertFalse(launched[0]["fork_session"])
        # Includes persistent project memory and recent 3 turns, excluding older 4th turn.
        self.assertIn("상시 메모리: 배포는 Flux GitOps 사용", launched[0]["prompt"])
        self.assertIn("최근 질문 1", launched[0]["prompt"])
        self.assertIn("최근 답변 3", launched[0]["prompt"])
        self.assertNotIn("오래된 질문 0", launched[0]["prompt"])

    def test_token_guardrail_non_claude_codex_and_agy_use_lightweight_fallback(self):
        codex_id = self._seed_main_chat("proj-codex", "codexrepo", "codex", "codex-sid-1", finished_ago_seconds=10)
        agy_id = self._seed_main_chat("proj-agy", "agyrepo", "agy", "agy-sid-1", finished_ago_seconds=10)
        self.assertEqual(self.call("POST", "/api/chat/agent", {"id": codex_id, "agent": {"tool": "codex"}})[0], 200)
        self.assertEqual(self.call("POST", "/api/chat/agent", {"id": agy_id, "agent": {"tool": "agy"}})[0], 200)
        launched: list[dict] = []

        def fake_launch(cwd, prompt, tag, **kwargs):
            launched.append({"cwd": cwd, "prompt": prompt, "tag": tag, **kwargs})
            return f"12347 {self.root / f'{tag}.log'}"

        with mock.patch.object(runner, "launch", side_effect=fake_launch):
            c1, d1 = self.call("POST", "/api/chat/btw/send", {"project": "proj-codex", "text": "코덱스 사이드 질문"})
            c2, d2 = self.call("POST", "/api/chat/btw/send", {"project": "proj-agy", "text": "안티그래비티 사이드 질문"})

        self.assertEqual((c1, d1["mode"], d1["reason"]), (200, "lightweight", "non_claude"))
        self.assertEqual((c2, d2["mode"], d2["reason"]), (200, "lightweight", "non_claude"))
        for entry in launched:
            self.assertIsNone(entry["resume"])
            self.assertFalse(entry["fork_session"])

    def test_parallel_execution_while_main_running_multiturn_stream_stop_and_delete(self):
        main_id = self._seed_main_chat(
            "proj-claude", "alpha", "claude", "sid-main-active",
            finished_ago_seconds=30,
            running=True,
        )
        before_conv = dict(self.con.execute("SELECT * FROM chat_conversations WHERE id=?", (main_id,)).fetchone())
        before_msgs = [dict(r) for r in self.con.execute("SELECT * FROM chat_messages ORDER BY id")]

        # 1. Start /btw while main chat is actively running: must NOT block, uses lightweight mode.
        log1 = self.root / "btw-turn1.log"
        log1.write_text(
            json.dumps({"type": "system", "subtype": "init", "session_id": "sid-btw-own-1"}) + "\n"
            + json.dumps({"type": "result", "session_id": "sid-btw-own-1", "result": "첫 번째 /btw 답변"}) + "\n",
            encoding="utf-8",
        )
        Path(f"{log1}.json").write_text(json.dumps({"agent": "claude", "session": "sid-btw-own-1", "stream_events": True}))
        launched: list[dict] = []

        def fake_launch_1(cwd, prompt, tag, **kwargs):
            launched.append({"prompt": prompt, **kwargs})
            return f"20001 {log1}"

        sample_file = {"name": "note.txt", "data": base64.b64encode(b"hello btw").decode("ascii")}
        with (
            mock.patch.object(runner, "launch", side_effect=fake_launch_1),
            mock.patch.object(runner, "agent_state", return_value=(False, 0)),
            mock.patch.object(runner, "window", return_value=(1.0, self.clock.time())),
        ):
            code, send1 = self.call(
                "POST",
                "/api/chat/btw/send",
                {"project": "proj-claude", "text": "병렬 질문 1", "files": [sample_file]},
            )
            self.assertEqual(code, 200)
            self.assertEqual(send1["mode"], "lightweight")
            self.assertEqual(send1["reason"], "main_busy")
            thread_id = send1["thread_id"]
            self.assertEqual(send1["message_id"], 2)
            self.assertIsNone(launched[0]["resume"])
            self.assertFalse(launched[0]["fork_session"])

            # Stream endpoint finalizes and returns ready + done with reply and messages.
            scode, ctype, raw_sse = self.call_raw("GET", f"/api/chat/btw/stream?thread_id={thread_id}&message_id=2")
            self.assertEqual(scode, 200)
            self.assertIn("text/event-stream", ctype or "")
            events = _parse_sse(raw_sse)
            self.assertEqual([name for name, _ in events], ["ready", "done"])
            self.assertEqual(events[1][1]["status"], "completed")
            self.assertEqual(events[1][1]["message"]["text"], "첫 번째 /btw 답변")

        # 2. Multi-turn follow-up on the SAME thread_id resumes the /btw thread's OWN session, NOT main's.
        log2 = self.root / "btw-turn2.log"
        Path(f"{log2}.json").write_text(json.dumps({"agent": "claude", "session": "sid-btw-own-1", "stream_events": True}))

        def fake_launch_2(cwd, prompt, tag, **kwargs):
            launched.append({"prompt": prompt, **kwargs})
            return f"20002 {log2}"

        with (
            mock.patch.object(runner, "launch", side_effect=fake_launch_2),
            mock.patch.object(runner, "agent_state", return_value=(True, None)),
        ):
            code2, send2 = self.call(
                "POST",
                "/api/chat/btw/send",
                {"project": "proj-claude", "thread_id": thread_id, "text": "후속 질문 2"},
            )
            self.assertEqual(code2, 200)
            self.assertEqual(send2["thread_id"], thread_id)
            self.assertEqual(send2["message_id"], 4)
            self.assertEqual(send2["reason"], "continue")
            self.assertEqual(launched[1]["resume"], "sid-btw-own-1")
            self.assertFalse(launched[1]["fork_session"])

            # 3. Stop the running /btw turn.
            with (
                mock.patch.object(runner, "stop", return_value=True) as stop_mock,
                mock.patch.object(runner, "last_message", return_value=""),
            ):
                stop_code, stop_data = self.call("POST", "/api/chat/btw/stop", {"thread_id": thread_id})
                self.assertEqual(stop_code, 200)
                self.assertTrue(stop_data["ok"])
                stop_mock.assert_called_once_with(f"20002 {log2}")
                self.assertTrue(Path(f"{log2}.stopped").exists())

        state_after_stop = CH.btw_state(thread_id, 4)
        self.assertEqual(state_after_stop["status"], "stopped")
        self.assertEqual(state_after_stop["message"]["text"], "(중단했어요)")

        # 4. DELETE /api/chat/btw?thread_id=... cleans up thread & upload directory.
        upload_dir = CH.UPLOADS / thread_id
        self.assertTrue(upload_dir.is_dir())
        del_code, del_data = self.call("DELETE", f"/api/chat/btw?thread_id={thread_id}")
        self.assertEqual(del_code, 200)
        self.assertTrue(del_data["ok"])
        self.assertFalse(upload_dir.exists())

        missing_code, _ = self.call("GET", f"/api/chat/btw/stream?thread_id={thread_id}")
        self.assertEqual(missing_code, 404)

        # 5. Main chat conversation & messages were NEVER modified.
        after_conv = dict(self.con.execute("SELECT * FROM chat_conversations WHERE id=?", (main_id,)).fetchone())
        after_msgs = [dict(r) for r in self.con.execute("SELECT * FROM chat_messages ORDER BY id")]
        self.assertEqual(before_conv, after_conv)
        self.assertEqual(before_msgs, after_msgs)

    def test_btw_ttl_auto_cleanup(self):
        log = self.root / "btw-ttl.log"
        log.write_text(json.dumps({"type": "result", "session_id": "sid-ttl", "result": "완료"}) + "\n", encoding="utf-8")
        Path(f"{log}.json").write_text(json.dumps({"agent": "claude", "session": "sid-ttl", "stream_events": True}))

        with (
            mock.patch.object(runner, "launch", return_value=f"30001 {log}"),
            mock.patch.object(runner, "agent_state", return_value=(False, 0)),
            mock.patch.object(runner, "window", return_value=(1.0, self.clock.time())),
        ):
            code, send = self.call("POST", "/api/chat/btw/send", {"project": "proj-claude", "text": "TTL 테스트"})
            self.assertEqual(code, 200)
            thread_id = send["thread_id"]
            # Finalize it.
            st = CH.btw_state(thread_id)
            self.assertFalse(st["running"])

        # Advance clock past BTW_TTL (30 minutes).
        self.clock.advance(CH.BTW_TTL.total_seconds() + 1)
        removed = CH.cleanup_expired_btw_threads()
        self.assertEqual(removed, 1)
        missing_code, _ = self.call("GET", f"/api/chat/btw/stream?thread_id={thread_id}")
        self.assertEqual(missing_code, 404)

    def test_btw_promote_respects_4000_char_cap(self):
        log = self.root / "btw-promote.log"
        log.write_text(
            json.dumps({"type": "result", "session_id": "sid-prom", "result": "핵심 결론: 캐시 TTL은 4분으로 설정"}) + "\n",
            encoding="utf-8",
        )
        Path(f"{log}.json").write_text(json.dumps({"agent": "claude", "session": "sid-prom", "stream_events": True}))

        with (
            mock.patch.object(runner, "launch", return_value=f"40001 {log}"),
            mock.patch.object(runner, "agent_state", return_value=(False, 0)),
            mock.patch.object(runner, "window", return_value=(1.0, self.clock.time())),
        ):
            _, send = self.call("POST", "/api/chat/btw/send", {"project": "proj-claude", "text": "캐시 TTL 정리해줘"})
            thread_id = send["thread_id"]
            CH.btw_state(thread_id)

        # 1. Promote latest /btw answer into empty project_memory.
        code1, p1 = self.call("POST", "/api/chat/btw/promote", {"thread_id": thread_id})
        self.assertEqual(code1, 200)
        self.assertFalse(p1["truncated"])
        self.assertEqual(p1["content"], "핵심 결론: 캐시 TTL은 4분으로 설정")

        # 2. Seed memory near 4,000-char cap and promote long text => safely truncated to <= 4,000 chars.
        CH.set_memory("proj-claude", "A" * 3950, updated_by="Owner")
        code2, p2 = self.call(
            "POST",
            "/api/chat/btw/promote",
            {"thread_id": thread_id, "text": "B" * 200},
        )
        self.assertEqual(code2, 200)
        self.assertTrue(p2["truncated"])
        self.assertLessEqual(len(p2["content"]), CH.MEMORY_MAX_CHARS)
        self.assertTrue(p2["content"].startswith("A" * 3950 + "\n\n"))
        self.assertTrue(p2["content"].endswith("…"))
        self.assertEqual(CH.get_memory("proj-claude")["content"], p2["content"])

        # 3. When project_memory is already completely full (4,000 chars), append returns 400 safely.
        CH.set_memory("proj-claude", "C" * CH.MEMORY_MAX_CHARS, updated_by="Owner")
        code3, p3 = self.call("POST", "/api/chat/btw/promote", {"thread_id": thread_id, "text": "추가 불가"})
        self.assertEqual(code3, 400)
        self.assertIn("가득 찼어요", p3["error"])

        # 4. Replace mode with > 4,000 chars truncates cleanly to 4,000 chars.
        code4, p4 = self.call(
            "POST",
            "/api/chat/btw/promote",
            {"thread_id": thread_id, "text": "D" * 4500, "mode": "replace"},
        )
        self.assertEqual(code4, 200)
        self.assertTrue(p4["truncated"])
        self.assertEqual(len(p4["content"]), CH.MEMORY_MAX_CHARS)

    def test_fork_multiturn_continuation_resumes_forked_session_not_main(self):
        self._seed_main_chat(
            "proj-claude", "alpha", "claude", "sid-main-warm",
            finished_ago_seconds=60,
        )
        log1 = self.root / "btw-fork-t1.log"
        log1.write_text(
            json.dumps({"type": "system", "subtype": "init", "session_id": "sid-forked-child-1"}) + "\n"
            + json.dumps({"type": "result", "session_id": "sid-forked-child-1", "result": "포크 1차 답변"}) + "\n",
            encoding="utf-8",
        )
        Path(f"{log1}.json").write_text(
            json.dumps({
                "agent": "claude",
                "session": None,
                "fork_session": True,
                "parent_session": "sid-main-warm",
                "stream_events": True,
            })
        )
        log2 = self.root / "btw-fork-t2.log"
        launched: list[dict] = []

        def fake_launch(cwd, prompt, tag, **kwargs):
            launched.append({"prompt": prompt, **kwargs})
            return f"5000{len(launched)} {log1 if len(launched) == 1 else log2}"

        with (
            mock.patch.object(runner, "launch", side_effect=fake_launch),
            mock.patch.object(runner, "agent_state", return_value=(False, 0)),
            mock.patch.object(runner, "window", return_value=(1.0, self.clock.time())),
        ):
            c1, d1 = self.call("POST", "/api/chat/btw/send", {"project": "proj-claude", "text": "포크 1차 질문"})
            self.assertEqual((c1, d1["mode"]), (200, "fork"))
            self.assertEqual(launched[0]["resume"], "sid-main-warm")
            self.assertTrue(launched[0]["fork_session"])

            # Turn 2 resumes the NEW forked session ID with fork_session=False, never main's session ID.
            c2, d2 = self.call(
                "POST",
                "/api/chat/btw/send",
                {"project": "proj-claude", "thread_id": d1["thread_id"], "text": "포크 2차 질문"},
            )
            self.assertEqual(c2, 200)
            self.assertEqual(d2["reason"], "continue")
            self.assertEqual(launched[1]["resume"], "sid-forked-child-1")
            self.assertFalse(launched[1]["fork_session"])

    def test_delete_btw_enforces_csrf_and_invalid_send_text_returns_400(self):
        # Non-string text returns 400 instead of 500.
        code_bad, err = self.call("POST", "/api/chat/btw/send", {"project": "proj-claude", "text": 123})
        self.assertEqual(code_bad, 400)
        self.assertIn("text", err["error"])

        # Cross-origin cookie-auth DELETE in Docker mode is blocked with 403.
        with mock.patch.dict(os.environ, {"TP_MODE": "docker"}):
            code_csrf, _ = self.call(
                "DELETE",
                "/api/chat/btw?thread_id=btw0000000000000001",
                Origin="https://evil.example.com",
            )
            self.assertEqual(code_csrf, 403)


if __name__ == "__main__":
    unittest.main()
