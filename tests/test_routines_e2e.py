"""Offline end-to-end integration tests for user-defined automations (routines):
conversational builder -> schedule execution (tick / advance) -> inbox notifications -> HTTP APIs.
"""
from __future__ import annotations

import contextlib
import http.client
import io
import json
import os
import tempfile
import threading
import unittest
from contextlib import closing
from datetime import datetime, timedelta, timezone
from http.server import ThreadingHTTPServer
from pathlib import Path
from unittest import mock

import _fast_db
from ticket_pilot import config, precheck, routine_builder, routines, runner, server, tick
from ticket_pilot import runtime
from ticket_pilot.storage import config_io
from ticket_pilot.storage import db as storage_db
from ticket_pilot.storage import connection


class FakeRunner:
    """Offline runner double tracking launched processes, log files, outputs, and token usage."""

    def __init__(self, log_dir: Path, tool: str = "codex"):
        self.log_dir = log_dir
        self.log_dir.mkdir(parents=True, exist_ok=True)
        self.tool = tool
        self._seq = 0
        self._now = datetime.now(timezone.utc).timestamp()
        self.launches: list[dict] = []
        self.stopped: list[str] = []
        self._runs: dict[str, dict] = {}
        self._launch_plan: list[dict] = []

    def queue_launch(
        self,
        *,
        alive: bool = False,
        exit_code: int | None = 0,
        output: str = "",
        stdout: str = "",
        stderr: str = "",
        window: tuple[float | None, float | None] | None = None,
        usage: tuple[int | None, int | None, int | None, int | None] = (100, 20, 10, 50),
        session_id: str | None = None,
    ) -> None:
        self._launch_plan.append({
            "alive": alive,
            "exit_code": exit_code,
            "output": output,
            "stdout": stdout,
            "stderr": stderr,
            "window": window if window is not None else (self._now - 20.0, self._now - 15.0),
            "usage": usage,
            "session_id": session_id,
        })

    def complete(
        self,
        handle: str,
        *,
        exit_code: int = 0,
        output: str = "",
        stdout: str | None = None,
        stderr: str | None = None,
        window: tuple[float | None, float | None] | None = None,
        usage: tuple[int | None, int | None, int | None, int | None] | None = None,
        session_id: str | None = None,
    ) -> None:
        rec = self._runs[handle]
        rec["alive"] = False
        rec["exit_code"] = exit_code
        rec["output"] = output
        if window is not None:
            rec["window"] = window
        if usage is not None:
            rec["usage"] = usage
        if session_id is not None:
            rec["session_id"] = session_id
        log_file = Path(rec["log_path"])
        if stdout is not None:
            log_file.write_text(stdout, encoding="utf-8")
        if stderr is not None:
            Path(f"{log_file}.err").write_text(stderr, encoding="utf-8")

    def resolve(self, conf: dict | None, role: str = "work") -> dict:
        tool = (conf or {}).get("tool") or self.tool
        return {
            "tool": tool,
            "model": (conf or {}).get("model"),
            "effort": (conf or {}).get("effort"),
            "ultracode": bool((conf or {}).get("ultracode")) and tool == "claude",
        }

    def launch(self, cwd: str, prompt: str, tag: str, **kwargs) -> str:
        self._seq += 1
        pid = 9000 + self._seq
        log_file = self.log_dir / f"{self._seq}-{tag}.log"
        plan = self._launch_plan.pop(0) if self._launch_plan else {}
        stdout = plan.get("stdout", f"[{tag}] stdout\n")
        stderr = plan.get("stderr", "")
        log_file.write_text(stdout, encoding="utf-8")
        if kwargs.get("split_stderr"):
            Path(f"{log_file}.err").write_text(stderr, encoding="utf-8")

        handle = f"{pid} {log_file}"
        self._runs[handle] = {
            "handle": handle,
            "cwd": cwd,
            "prompt": prompt,
            "tag": tag,
            "kwargs": kwargs,
            "log_path": str(log_file),
            "alive": plan.get("alive", False),
            "exit_code": plan.get("exit_code", 0),
            "output": plan.get("output", ""),
            "window": plan.get("window", (self._now - 20.0, self._now - 15.0)),
            "usage": plan.get("usage", (100, 20, 10, 50)),
            "session_id": plan.get("session_id", f"sess-{self._seq}"),
            "tool": ((kwargs.get("agent") or {}).get("tool") or self.tool),
        }
        self.launches.append(self._runs[handle])
        return handle

    def log_path(self, handle: str | None) -> Path | None:
        if not handle or handle not in self._runs:
            return None
        return Path(self._runs[handle]["log_path"])

    def agent_state(self, handle: str | None) -> tuple[bool, int | None]:
        rec = self._runs.get(handle or "")
        if not rec:
            return False, None
        return rec["alive"], (None if rec["alive"] else rec["exit_code"])

    def last_message(self, handle: str | None, limit: int = 4000, **_kwargs) -> str:
        rec = self._runs.get(handle or "")
        if not rec:
            return ""
        return (rec["output"] or "")[:limit]

    def window(self, handle: str | None) -> tuple[float | None, float | None]:
        rec = self._runs.get(handle or "")
        return rec["window"] if rec else (None, None)

    def session(self, handle: str | None) -> tuple[str | None, str | None]:
        rec = self._runs.get(handle or "")
        if not rec:
            return None, None
        return rec["tool"], rec["session_id"]

    def settings_of(self, handle: str | None) -> dict:
        rec = self._runs.get(handle or "")
        return {"agent": rec["tool"] if rec else self.tool}

    def turn_usage(self, handle: str | None, _end: float | None = None) -> tuple:
        rec = self._runs.get(handle or "")
        return rec["usage"] if rec else (None, None, None, None)

    def stop(self, handle: str | None, _wait_s: float = 5) -> bool:
        if handle:
            self.stopped.append(handle)
            if handle in self._runs:
                self._runs[handle]["alive"] = False
                if self._runs[handle]["exit_code"] is None:
                    self._runs[handle]["exit_code"] = -15
        return True


class RoutinesEndToEndTest(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        self.db_path = self.root / "data" / "tp.db"
        self.data_dir = self.root / "data"
        _fast_db.seed_empty_db(self.db_path)

        self.enterContext(mock.patch.dict(os.environ, TP_MODE="host"))
        self.enterContext(mock.patch.object(runtime, "DB_PATH", self.db_path))
        self.enterContext(mock.patch.object(runtime, "DATA", self.data_dir))
        self.enterContext(mock.patch.object(routines, "DATA", self.data_dir))
        self.enterContext(mock.patch.object(routine_builder, "DATA", self.data_dir))
        self.enterContext(mock.patch.object(tick, "DATA", self.data_dir))
        self.enterContext(mock.patch.object(connection, "_main_connections", {}))
        self.enterContext(mock.patch.object(server, "ROOT", self.root))
        self.enterContext(mock.patch.object(config, "backup_dir", return_value=self.root / "backups"))
        config_io.config_cache_clear()
        self.addCleanup(config_io.config_cache_clear)

        self.repo_dir = self.root / "repos" / "demo"
        self.repo_dir.mkdir(parents=True)
        config.update_many([
            {"scope": "global", "value": {"owner_name": "Owner", "asana_enabled": False}},
            {"scope": "repo.demo", "value": {
                "path": str(self.repo_dir),
                "github": "example/demo",
                "description": "Demo service",
            }},
            {"scope": "project.alpha", "value": {
                "name": "Alpha",
                "source": "github",
                "repos": [{"repo": "demo", "role": "app", "default": True}],
            }},
        ], actor="cli")

        self.con = storage_db.db()
        self.addCleanup(connection.close_db, self.con)

        self.fake_runner = FakeRunner(self.data_dir / "logs")
        for attr in (
            "resolve", "launch", "log_path", "agent_state", "last_message",
            "window", "session", "settings_of", "turn_usage", "stop",
        ):
            self.enterContext(mock.patch.object(runner, attr, getattr(self.fake_runner, attr)))

        self.srv = self.enterContext(ThreadingHTTPServer(("127.0.0.1", 0), server.H))
        threading.Thread(target=self.srv.serve_forever, args=(0.005,), daemon=True).start()
        self.addCleanup(self.srv.shutdown)

    def call(self, method: str, path: str, body=None, **headers):
        payload = None
        if body is not None:
            payload = json.dumps(body)
            headers["Content-Type"] = "application/json"
        with closing(http.client.HTTPConnection("127.0.0.1", self.srv.server_port, timeout=10)) as conn:
            conn.request(method, path, payload, headers)
            resp = conn.getresponse()
            raw = resp.read()
            data = json.loads(raw) if resp.getheader("Content-Type", "").startswith("application/json") else raw
            return resp.status, data

    def test_builder_to_scheduled_tick_to_inbox_and_http_apis(self):
        # 1. Create conversational builder session, send a request, extract routine-draft, and apply it.
        code, created_chat = self.call("POST", "/api/routines/builder/create", {})
        self.assertEqual(code, 200)
        chat_id = created_chat["id"]
        self.assertIsNone(created_chat["draft"])

        builder_reply = """요청하신 PR 점검 루틴 초안입니다.
```routine-draft
{
  "name": "PR 상태 점검",
  "description": "열린 PR과 CI 상태를 요약합니다.",
  "schedule_kind": "daily",
  "schedule_spec": {"hour": 9, "minute": 0},
  "timezone": "Asia/Seoul",
  "project_id": "alpha",
  "repo": "demo",
  "notify_mode": "on_change",
  "timeout_min": 15,
  "prompt": "example/demo의 열린 PR을 점검하고 특이사항이 없으면 마지막 줄에 [NO_ALERT]를 남기세요."
}
```"""
        now_ts = datetime.now(timezone.utc).timestamp()
        self.fake_runner.queue_launch(
            alive=False,
            exit_code=0,
            output=builder_reply,
            window=(now_ts - 60.0, now_ts - 56.0),
            session_id="builder-sess-1",
        )
        code, sent = self.call("POST", "/api/routines/builder/send", {
            "id": chat_id,
            "text": "매일 아침 Alpha 프로젝트의 demo 레포 PR을 점검하는 자동화를 만들어줘.",
        })
        self.assertEqual(code, 200)
        self.assertIn("turn", sent)
        self.assertIn("Alpha", self.fake_runner.launches[0]["prompt"])
        self.assertIn("demo", self.fake_runner.launches[0]["prompt"])

        code, msg_resp = self.call("GET", f"/api/routines/builder/messages?id={chat_id}")
        self.assertEqual(code, 200)
        self.assertIsNone(msg_resp["busy"])
        self.assertFalse(msg_resp["chat"]["running"])
        self.assertEqual(msg_resp["draft"]["name"], "PR 상태 점검")
        self.assertEqual(msg_resp["draft"]["notify_mode"], "on_change")
        self.assertEqual(msg_resp["draft"]["project_id"], "alpha")
        self.assertEqual(msg_resp["draft"]["repo"], "demo")
        self.assertEqual(len(msg_resp["messages"]), 2)
        self.assertEqual(msg_resp["messages"][1]["text"], builder_reply)

        code, applied = self.call("POST", "/api/routines/builder/apply", {
            "id": chat_id,
            "overrides": {"schedule_kind": "interval", "schedule_spec": {"every_min": 60}},
            "run_now": False,
        })
        self.assertEqual(code, 200)
        self.assertIsNone(applied["run"])
        routine = applied["routine"]
        rid = routine["id"]
        self.assertEqual(routine["builder_chat_id"], chat_id)
        self.assertEqual(routine["schedule_kind"], "interval")
        self.assertEqual(routine["schedule_spec"], {"every_min": 60})
        self.assertIsNotNone(routine["next_run_at"])

        # 2. Mark routine due and run regular tick -> schedule run launches -> finalize records output/summary/tokens.
        past_due = (datetime.now(timezone.utc) - timedelta(minutes=5)).isoformat(timespec="seconds")
        with self.con:
            self.con.execute("UPDATE routines SET next_run_at=? WHERE id=?", (past_due, rid))

        self.fake_runner.queue_launch(
            alive=True,
            exit_code=None,
            stdout="collecting PRs...\n",
            stderr="warning: retry once\n",
        )
        with mock.patch.object(precheck, "run", return_value=(1, "")), \
                mock.patch.object(tick.notion_stages, "start_worker"), \
                mock.patch.object(tick, "start_maintenance"), \
                contextlib.redirect_stdout(io.StringIO()):
            tick.run_tick()

        self.assertEqual(len(self.fake_runner.launches), 2)
        run1_launch = self.fake_runner.launches[1]
        self.assertEqual(Path(run1_launch["cwd"]), self.repo_dir)
        self.assertIn("read-only", run1_launch["prompt"])
        self.assertIn("[NO_ALERT]", run1_launch["prompt"])

        # While still running, verify HTTP API shows active running state.
        code, running_list = self.call("GET", "/api/routines")
        self.assertEqual(code, 200)
        self.assertEqual(running_list["stats"]["running"], 1)
        self.assertTrue(running_list["routines"][0]["running"])

        code, running_runs = self.call("GET", f"/api/routines/runs?routine_id={rid}&status=running")
        self.assertEqual(code, 200)
        self.assertEqual(running_runs["total"], 1)
        run1_id = running_runs["runs"][0]["id"]
        self.assertEqual(running_runs["runs"][0]["trigger"], "schedule")

        # Complete the first scheduled run with Markdown output (no [NO_ALERT]) and tokens.
        run1_output = "## 일일 PR 점검 결과\n\n- 열린 PR 2건\n- CI 실패: `#42`"
        self.fake_runner.complete(
            run1_launch["handle"],
            exit_code=0,
            output=run1_output,
            stdout="collecting PRs...\ndone\n",
            stderr="warning: retry once\n",
            window=(now_ts - 40.0, now_ts - 25.5),
            usage=(1200, 300, 50, 450),
        )
        adv = routines.advance(self.con)
        self.assertEqual(len(adv["finalized"]), 1)
        self.assertEqual(adv["started"], [])

        run1 = adv["finalized"][0]
        self.assertEqual(run1["id"], run1_id)
        self.assertEqual(run1["status"], "completed")
        self.assertEqual(run1["output"], run1_output)
        self.assertEqual(run1["summary"], "## 일일 PR 점검 결과")
        self.assertEqual(run1["duration_s"], 14.5)
        self.assertEqual(run1["input_tokens"], 1200)
        self.assertEqual(run1["cache_read_input_tokens"], 300)
        self.assertEqual(run1["cache_creation_input_tokens"], 50)
        self.assertEqual(run1["output_tokens"], 450)
        self.assertFalse(run1["notify_skipped"])

        # 3. Verify inbox notification is created and exposed via /api/chat/inbox, then mark read.
        notif_rows = self.con.execute(
            "SELECT * FROM notifications WHERE kind IN ('routine_done', 'routine_failed') ORDER BY id ASC"
        ).fetchall()
        self.assertEqual(len(notif_rows), 1)
        self.assertEqual((notif_rows[0]["kind"], notif_rows[0]["priority"]), ("routine_done", "info"))
        self.assertEqual(notif_rows[0]["title"], "[자동화] PR 상태 점검 완료")
        self.assertEqual(notif_rows[0]["body"], "## 일일 PR 점검 결과")
        self.assertEqual(notif_rows[0]["href"], f"#automations/{rid}/runs/{run1_id}")

        code, inbox = self.call("GET", "/api/chat/inbox")
        self.assertEqual(code, 200)
        self.assertEqual(len(inbox["notifications"]), 1)
        inbox_notif = inbox["notifications"][0]
        self.assertEqual((inbox_notif["kind"], inbox_notif["priority"]), ("routine_done", "info"))
        self.assertEqual(inbox_notif["href"], f"#automations/{rid}/runs/{run1_id}")

        code, read_resp = self.call("POST", "/api/notifications/read", {"id": inbox_notif["id"]})
        self.assertEqual(code, 200)
        self.assertTrue(read_resp["ok"])
        self.assertEqual(self.call("GET", "/api/chat/inbox")[1]["notifications"], [])

        # Second scheduled run ends with [NO_ALERT] under notify_mode=on_change -> notification skipped.
        with self.con:
            self.con.execute("UPDATE routines SET next_run_at=? WHERE id=?", (past_due, rid))
        self.fake_runner.queue_launch(
            alive=False,
            exit_code=0,
            output="특이사항 없음\n[NO_ALERT]\n",
            stdout="all clear\n",
            stderr="",
            window=(now_ts - 10.0, now_ts - 7.0),
            usage=(500, 100, 0, 80),
        )
        started_2 = routines.advance(self.con)
        self.assertEqual(len(started_2["started"]), 1)
        run2_id = started_2["started"][0]["id"]

        finalized_2 = routines.advance(self.con)
        self.assertEqual(len(finalized_2["finalized"]), 1)
        run2 = finalized_2["finalized"][0]
        self.assertEqual(run2["id"], run2_id)
        self.assertEqual(run2["status"], "completed")
        self.assertEqual(run2["summary"], "특이사항 없음")
        self.assertTrue(run2["notify_skipped"])
        self.assertEqual(
            self.con.execute("SELECT COUNT(*) FROM notifications WHERE kind IN ('routine_done', 'routine_failed')").fetchone()[0],
            1,
        )
        self.assertEqual(self.call("GET", "/api/chat/inbox")[1]["notifications"], [])

        # 4. Verify HTTP API responses across /api/routines, /api/routines/runs, and /api/routines/run-detail.
        code, routines_resp = self.call("GET", "/api/routines")
        self.assertEqual(code, 200)
        self.assertEqual(len(routines_resp["routines"]), 1)
        r_item = routines_resp["routines"][0]
        self.assertEqual(r_item["id"], rid)
        self.assertFalse(r_item["running"])
        self.assertEqual(r_item["last_run"]["id"], run2_id)
        self.assertTrue(r_item["last_run"]["notify_skipped"])
        self.assertNotIn("output", r_item["last_run"])
        self.assertEqual(routines_resp["stats"], {
            "total": 1,
            "enabled": 1,
            "running": 0,
            "recent_24h_completed": 2,
            "recent_24h_failed": 0,
        })

        code, runs_resp = self.call("GET", f"/api/routines/runs?routine_id={rid}")
        self.assertEqual(code, 200)
        self.assertEqual(runs_resp["total"], 2)
        self.assertEqual([r["id"] for r in runs_resp["runs"]], [run2_id, run1_id])
        self.assertEqual(runs_resp["runs"][0]["routine_name"], "PR 상태 점검")
        self.assertNotIn("output", runs_resp["runs"][0])

        code, detail1 = self.call("GET", f"/api/routines/run-detail?id={run1_id}")
        self.assertEqual(code, 200)
        self.assertEqual(detail1["routine"]["id"], rid)
        self.assertEqual(detail1["run"]["id"], run1_id)
        self.assertEqual(detail1["run"]["routine_name"], "PR 상태 점검")
        self.assertEqual(detail1["run"]["output"], run1_output)
        self.assertEqual(detail1["run"]["summary"], "## 일일 PR 점검 결과")
        self.assertFalse(detail1["run"]["notify_skipped"])
        self.assertEqual(detail1["run"]["tokens"], {
            "input": 1200,
            "cache_read_input": 300,
            "cache_creation_input": 50,
            "output": 450,
            "total": 2000,
        })
        self.assertEqual(detail1["log_tail"]["stdout"], "collecting PRs...\ndone\n")
        self.assertEqual(detail1["log_tail"]["stderr"], "warning: retry once\n")

        code, detail2 = self.call("GET", f"/api/routines/run-detail?id={run2_id}")
        self.assertEqual(code, 200)
        self.assertTrue(detail2["run"]["notify_skipped"])
        self.assertEqual(detail2["run"]["tokens"]["total"], 680)

    def test_builder_edit_flow_and_remaining_notify_policies_in_inbox(self):
        # Create routine with notify_mode="on_error"
        code, created = self.call("POST", "/api/routines", {
            "name": "테스트 감시",
            "schedule_kind": "weekly",
            "schedule_spec": {"days": [1, 3, 5], "hour": 10, "minute": 30},
            "notify_mode": "on_error",
            "prompt": "테스트 상태를 점검하세요.",
        })
        self.assertEqual(code, 200)
        rid = created["routine"]["id"]

        # Success under on_error -> notification skipped
        self.fake_runner.queue_launch(alive=False, exit_code=0, output="모두 통과")
        code, run_ok_resp = self.call("POST", "/api/routines/run", {"id": rid})
        self.assertEqual(code, 200)
        run_ok_id = run_ok_resp["run"]["id"]
        code, detail_ok = self.call("GET", f"/api/routines/run-detail?id={run_ok_id}")
        self.assertEqual(code, 200)
        self.assertEqual(detail_ok["run"]["status"], "completed")
        self.assertTrue(detail_ok["run"]["notify_skipped"])
        code, inbox_ok = self.call("GET", "/api/chat/inbox")
        self.assertEqual(code, 200)
        self.assertEqual(inbox_ok["notifications"], [])

        # Failure under on_error -> inbox notification emitted
        self.fake_runner.queue_launch(
            alive=False,
            exit_code=2,
            output="",
            stderr="AssertionError: broken check\n",
        )
        code, run_fail_resp = self.call("POST", "/api/routines/run", {"id": rid})
        self.assertEqual(code, 200)
        run_fail_id = run_fail_resp["run"]["id"]
        code, detail_fail = self.call("GET", f"/api/routines/run-detail?id={run_fail_id}")
        self.assertEqual(code, 200)
        self.assertEqual(detail_fail["run"]["status"], "failed")
        self.assertFalse(detail_fail["run"]["notify_skipped"])
        code, inbox_fail_resp = self.call("GET", "/api/chat/inbox")
        self.assertEqual(code, 200)
        inbox_fail = inbox_fail_resp["notifications"]
        self.assertEqual(len(inbox_fail), 1)
        self.assertEqual((inbox_fail[0]["kind"], inbox_fail[0]["priority"]), ("routine_failed", "urgent"))
        self.assertEqual(inbox_fail[0]["title"], "[자동화 실패] 테스트 감시")
        self.assertIn("종료 코드 2", inbox_fail[0]["body"])
        self.assertEqual(inbox_fail[0]["href"], f"#automations/{rid}/runs/{run_fail_id}")
        code, read_fail = self.call("POST", "/api/notifications/read", {"id": inbox_fail[0]["id"]})
        self.assertEqual(code, 200)
        self.assertTrue(read_fail["ok"])

        # Edit via conversational builder: existing config loaded as initial draft, modified to notify_mode="always" + run_now=True
        code, edit_chat = self.call("POST", "/api/routines/builder/create", {"routine_id": rid})
        self.assertEqual(code, 200)
        edit_chat_id = edit_chat["id"]
        self.assertEqual(edit_chat["draft"]["notify_mode"], "on_error")

        updated_reply = """항상 알림을 받도록 수정했습니다.
```routine-draft
{
  "name": "테스트 감시 (항상 알림)",
  "description": "성공/실패 모두 알립니다.",
  "schedule_kind": "weekly",
  "schedule_spec": {"days": [1, 3, 5], "hour": 10, "minute": 30},
  "timezone": "Asia/Seoul",
  "project_id": null,
  "repo": null,
  "notify_mode": "always",
  "timeout_min": 30,
  "prompt": "테스트 상태를 점검하세요."
}
```"""
        self.fake_runner.queue_launch(alive=False, exit_code=0, output=updated_reply)
        code, edit_send = self.call("POST", "/api/routines/builder/send", {"id": edit_chat_id, "text": "항상 알림으로 바꿔줘"})
        self.assertEqual(code, 200)
        self.assertIn("turn", edit_send)
        code, edit_msgs = self.call("GET", f"/api/routines/builder/messages?id={edit_chat_id}")
        self.assertEqual(code, 200)
        self.assertEqual(edit_msgs["draft"]["notify_mode"], "always")

        # Apply with run_now=True; even if output ends with [NO_ALERT], notify_mode="always" sends notification
        self.fake_runner.queue_launch(alive=False, exit_code=0, output="정상 완료\n[NO_ALERT]")
        code, applied = self.call("POST", "/api/routines/builder/apply", {
            "id": edit_chat_id,
            "run_now": True,
        })
        self.assertEqual(code, 200)
        self.assertEqual(applied["routine"]["name"], "테스트 감시 (항상 알림)")
        run_always_id = applied["run"]["id"]

        code, detail_always = self.call("GET", f"/api/routines/run-detail?id={run_always_id}")
        self.assertEqual(code, 200)
        self.assertEqual(detail_always["run"]["status"], "completed")
        self.assertFalse(detail_always["run"]["notify_skipped"])
        code, inbox_always_resp = self.call("GET", "/api/chat/inbox")
        self.assertEqual(code, 200)
        inbox_always = inbox_always_resp["notifications"]
        self.assertEqual(len(inbox_always), 1)
        self.assertEqual(inbox_always[0]["title"], "[자동화] 테스트 감시 (항상 알림) 완료")
        self.assertEqual(inbox_always[0]["href"], f"#automations/{rid}/runs/{run_always_id}")
        code, read_always = self.call("POST", "/api/notifications/read", {"id": inbox_always[0]["id"]})
        self.assertEqual(code, 200)
        self.assertTrue(read_always["ok"])

        # notify_mode="never": even failure emits no inbox notification
        self.assertEqual(self.call("POST", "/api/routines/update", {"id": rid, "notify_mode": "never"})[0], 200)
        self.fake_runner.queue_launch(alive=False, exit_code=1, output="실패 출력", stderr="boom")
        code, run_never_resp = self.call("POST", "/api/routines/run", {"id": rid})
        self.assertEqual(code, 200)
        run_never_id = run_never_resp["run"]["id"]
        code, detail_never = self.call("GET", f"/api/routines/run-detail?id={run_never_id}")
        self.assertEqual(code, 200)
        self.assertEqual(detail_never["run"]["status"], "failed")
        self.assertTrue(detail_never["run"]["notify_skipped"])
        code, inbox_never = self.call("GET", "/api/chat/inbox")
        self.assertEqual(code, 200)
        self.assertEqual(inbox_never["notifications"], [])

    def test_routine_runs_preserve_updated_at_for_active_edit_builder_chat(self):
        t_init = datetime.now(timezone.utc) - timedelta(minutes=10)
        t_chat = datetime.now(timezone.utc) - timedelta(minutes=5)
        routine = routines.create_routine(
            self.con,
            name="활성 빌더 보호 테스트",
            schedule_kind="interval",
            schedule_spec={"every_min": 60},
            prompt="점검하세요.",
            clock=t_init,
        )
        rid = routine["id"]
        initial_updated_at = routine["updated_at"]

        edit_chat = routine_builder.create_chat(self.con, routine_id=rid, clock=t_chat)
        edit_chat_id = edit_chat["id"]

        self.fake_runner.queue_launch(
            alive=False,
            exit_code=0,
            output="초안을 준비했어요.",
            window=(t_chat.timestamp() - 10.0, t_chat.timestamp()),
            session_id="edit-sess-1",
        )
        routine_builder.send(self.con, edit_chat_id, "프롬프트를 다듬어줘", clock=t_chat)
        msg_resp = routine_builder.messages(self.con, edit_chat_id, clock=t_chat)
        chat_updated_at = msg_resp["chat"]["updated_at"]
        self.assertGreaterEqual(chat_updated_at, initial_updated_at)

        # Trigger a run, finalize completion, then start and stop another run: routine.updated_at stays unchanged.
        self.fake_runner.queue_launch(alive=True, exit_code=None)
        code, run1_resp = self.call("POST", "/api/routines/run", {"id": rid})
        self.assertEqual(code, 200)
        self.assertEqual(run1_resp["routine"]["last_status"], "running")
        self.assertEqual(run1_resp["routine"]["updated_at"], initial_updated_at)

        self.fake_runner.complete(run1_resp["run"]["handle"], exit_code=0, output="정상 완료")
        code, detail_after_run1 = self.call("GET", f"/api/routines/detail?id={rid}")
        self.assertEqual(code, 200)
        self.assertEqual(detail_after_run1["routine"]["last_status"], "completed")
        self.assertEqual(detail_after_run1["routine"]["updated_at"], initial_updated_at)

        self.fake_runner.queue_launch(alive=True, exit_code=None)
        code, run2_resp = self.call("POST", "/api/routines/run", {"id": rid})
        self.assertEqual(code, 200)
        code, stop_resp = self.call("POST", "/api/routines/run-stop", {"id": run2_resp["run"]["id"]})
        self.assertEqual(code, 200)
        self.assertEqual(stop_resp["run"]["status"], "stopped")

        code, detail_after_stop = self.call("GET", f"/api/routines/detail?id={rid}")
        self.assertEqual(code, 200)
        self.assertEqual(detail_after_stop["routine"]["last_status"], "stopped")
        self.assertEqual(detail_after_stop["routine"]["updated_at"], initial_updated_at)

        code, active_msgs = self.call("GET", f"/api/routines/builder/messages?id={edit_chat_id}")
        self.assertEqual(code, 200)
        self.assertGreaterEqual(active_msgs["chat"]["updated_at"], detail_after_stop["routine"]["updated_at"])

        # External configuration update advances routine.updated_at past chat.updated_at.
        code, updated_resp = self.call("POST", "/api/routines/update", {"id": rid, "name": "외부에서 수정됨"})
        self.assertEqual(code, 200)
        self.assertGreater(updated_resp["routine"]["updated_at"], active_msgs["chat"]["updated_at"])


if __name__ == "__main__":
    unittest.main()
