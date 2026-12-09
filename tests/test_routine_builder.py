"""Tests for conversational routine builder: draft parsing/validation, chat turns, apply, and tick maintenance."""
from __future__ import annotations

import tempfile
import unittest
from datetime import datetime, timezone
from pathlib import Path
from unittest import mock

import _fast_db
from ticket_pilot import config, routine_builder, routines, runner, tick
from ticket_pilot import runtime
from ticket_pilot.storage import config_io
from ticket_pilot.storage import db as storage_db
from ticket_pilot.storage import connection


class RoutineBuilderTestBase(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.db_path = self.tmp / "data" / "tp.db"
        self.config_dir = self.tmp / "config"
        self.config_dir.mkdir()
        self.data_dir = self.tmp / "data"
        _fast_db.seed_empty_db(self.db_path)
        self.enterContext(mock.patch.object(runtime, "DB_PATH", self.db_path))
        self.enterContext(mock.patch.object(runtime, "CONFIG", self.config_dir))
        self.enterContext(mock.patch.object(runtime, "DATA", self.data_dir))
        self.enterContext(mock.patch.object(routines, "DATA", self.data_dir))
        self.enterContext(mock.patch.object(routine_builder, "DATA", self.data_dir))
        self.enterContext(mock.patch.object(tick, "DATA", self.data_dir))
        self.enterContext(mock.patch.object(config, "backup_dir", return_value=self.tmp / "backups"))
        self.enterContext(mock.patch.object(connection, "_main_connections", {}))
        config_io.config_cache_clear()
        self.addCleanup(config_io.config_cache_clear)

        self.repo_dir = self.tmp / "repos" / "demo"
        self.repo_dir.mkdir(parents=True)
        config.update_many([
            {"scope": "global", "value": {"owner_name": "Owner", "asana_enabled": False}},
            {"scope": "repo.demo", "value": {
                "path": str(self.repo_dir),
                "github": "example/demo",
                "description": "Demo backend service",
            }},
            {"scope": "project.alpha", "value": {
                "name": "Alpha Project",
                "source": "github",
                "repos": [{"repo": "demo", "role": "app", "default": True}],
            }},
        ], actor="cli")

    def db(self):
        con = storage_db.db()
        self.addCleanup(connection.close_db, con)
        return con


class ExtractDraftTest(unittest.TestCase):
    def test_extract_valid_last_block_and_normalize(self):
        reply = """
First suggestion:
```routine-draft
{
  "name": "초기안",
  "schedule_kind": "interval",
  "schedule_spec": {"every_min": 10},
  "prompt": "Check something"
}
```

Updated draft:
```routine-draft
{
  "name": "  주간 PR 점검  ",
  "description": "매주 월/금 점검",
  "schedule_kind": "weekly",
  "schedule_spec": {"days": [5, 1, 5], "hour": 9, "minute": 0},
  "timezone": "Asia/Seoul",
  "project_id": "",
  "repo": "  ",
  "notify_mode": "on_change",
  "timeout_min": 20,
  "prompt": "열려 있는 PR을 점검하고 문제 없으면 [NO_ALERT]를 출력하세요."
}
```
"""
        draft = routine_builder.extract_draft(reply)
        self.assertEqual(draft, {
            "name": "주간 PR 점검",
            "description": "매주 월/금 점검",
            "schedule_kind": "weekly",
            "schedule_spec": {"days": [1, 5], "hour": 9, "minute": 0},
            "timezone": "Asia/Seoul",
            "project_id": None,
            "repo": None,
            "notify_mode": "on_change",
            "timeout_min": 20,
            "prompt": "열려 있는 PR을 점검하고 문제 없으면 [NO_ALERT]를 출력하세요.",
        })

    def test_extract_falls_back_to_earlier_valid_block_when_last_is_invalid(self):
        reply = """
Valid earlier block:
```routine-draft
{
  "name": "Cron 점검",
  "schedule_kind": "cron",
  "schedule_spec": {"expr": "0   9  * * 1-5"},
  "prompt": "평일 오전 상태 확인"
}
```

Broken second block:
```routine-draft
{"name": "Broken", "schedule_kind": "daily", "schedule_spec": {"hour": 99}}
```
"""
        draft = routine_builder.extract_draft(reply)
        self.assertIsNotNone(draft)
        self.assertEqual(draft["name"], "Cron 점검")
        self.assertEqual(draft["schedule_spec"], {"expr": "0 9 * * 1-5"})

    def test_extract_ignores_non_routine_draft_fences_and_malformed_json(self):
        self.assertIsNone(routine_builder.extract_draft(""))
        self.assertIsNone(routine_builder.extract_draft(None))
        self.assertIsNone(routine_builder.extract_draft(
            '```json\n{"name": "x", "schedule_kind": "daily", "schedule_spec": {"hour": 9, "minute": 0}, "prompt": "hi"}\n```'
        ))
        self.assertIsNone(routine_builder.extract_draft(
            '```routine-draft\n{not valid json}\n```'
        ))
        self.assertIsNone(routine_builder.extract_draft(
            '```routine-draft\n{"name": "x", "schedule_kind": "daily", "schedule_spec": {"hour": 9, "minute": 0}, "notify_mode": "bogus", "prompt": "hi"}\n```'
        ))
        self.assertIsNone(routine_builder.extract_draft(
            '```routine-draft\n{"name": "x", "schedule_kind": "daily", "schedule_spec": {"hour": 9, "minute": 0}, "timezone": "Mars/Olympus", "prompt": "hi"}\n```'
        ))


class BuilderFlowTest(RoutineBuilderTestBase):
    def test_new_builder_chat_flow_and_apply_with_overrides_and_run_now(self):
        con = self.db()
        t0 = datetime(2026, 12, 4, 0, 0, tzinfo=timezone.utc)
        t1 = datetime(2026, 12, 4, 0, 1, tzinfo=timezone.utc)

        chat = routine_builder.create_chat(con, clock=lambda: t0)
        self.assertIsNone(chat["routine_id"])
        self.assertIsNone(chat["draft"])
        self.assertFalse(chat["running"])

        with mock.patch.object(runner, "resolve", return_value={"tool": "codex"}), \
                mock.patch.object(runner, "launch", return_value="101 /tmp/rb1.log") as launch_mock:
            res = routine_builder.send(con, chat["id"], "매일 오전 9시에 Alpha 프로젝트 PR 요약해줘", clock=lambda: t0)

        self.assertEqual(res["chat_id"], chat["id"])
        launch_kwargs = launch_mock.call_args.kwargs
        self.assertEqual(launch_kwargs["split_stderr"], True)
        self.assertEqual(launch_kwargs["role"], "work")
        self.assertIsNone(launch_kwargs["resume"])
        prompt_arg = launch_mock.call_args.args[1]
        self.assertIn("Alpha Project", prompt_arg)
        self.assertIn("demo", prompt_arg)
        self.assertIn("Demo backend service", prompt_arg)
        self.assertIn("매일 오전 9시에 Alpha 프로젝트 PR 요약해줘", prompt_arg)

        # Sending while a turn is running raises 409 conflict.
        with mock.patch.object(runner, "agent_state", return_value=(True, None)), \
                self.assertRaises(routines.RoutineConflict) as ctx:
            routine_builder.send(con, chat["id"], "추가 요청", clock=lambda: t0)
        self.assertEqual(ctx.exception.status, 409)

        draft_reply = """초안을 만들었어요.
```routine-draft
{
  "name": "Alpha PR 요약",
  "description": "매일 오전 PR 요약",
  "schedule_kind": "daily",
  "schedule_spec": {"hour": 9, "minute": 0},
  "timezone": "Asia/Seoul",
  "project_id": "alpha",
  "repo": "demo",
  "notify_mode": "on_change",
  "timeout_min": 25,
  "prompt": "열린 PR 상태를 요약하세요. 변동 없으면 [NO_ALERT]"
}
```"""
        with mock.patch.object(runner, "agent_state", return_value=(False, 0)), \
                mock.patch.object(runner, "last_message", return_value=draft_reply), \
                mock.patch.object(runner, "window", return_value=(t0.timestamp(), t1.timestamp())), \
                mock.patch.object(runner, "session", return_value=("codex", "sess-123")), \
                mock.patch.object(runner, "settings_of", return_value={"agent": "codex"}):
            data = routine_builder.messages(con, chat["id"], clock=lambda: t1)

        self.assertFalse(data["chat"]["running"])
        self.assertIsNone(data["busy"])
        self.assertEqual(len(data["messages"]), 2)
        self.assertEqual(data["draft"]["name"], "Alpha PR 요약")
        self.assertEqual(data["draft"]["project_id"], "alpha")

        # Second turn resumes session; reply without a valid draft preserves prior draft.
        with mock.patch.object(runner, "resolve", return_value={"tool": "codex"}), \
                mock.patch.object(runner, "launch", return_value="102 /tmp/rb2.log") as launch2:
            routine_builder.send(con, chat["id"], "알림 설명만 보충해줘", clock=lambda: t1)
        self.assertEqual(launch2.call_args.kwargs["resume"], "sess-123")
        self.assertEqual(launch2.call_args.args[1], "알림 설명만 보충해줘")

        with mock.patch.object(runner, "agent_state", return_value=(False, 0)), \
                mock.patch.object(runner, "last_message", return_value="오류나 변경 시에만 알림이 전송됩니다."), \
                mock.patch.object(runner, "window", return_value=(t1.timestamp(), t1.timestamp())), \
                mock.patch.object(runner, "session", return_value=("codex", "sess-123")), \
                mock.patch.object(runner, "settings_of", return_value={"agent": "codex"}):
            data2 = routine_builder.messages(con, chat["id"], clock=lambda: t1)
        self.assertEqual(data2["draft"]["name"], "Alpha PR 요약")

        # Apply draft with user form override and run_now=True.
        with mock.patch.object(runner, "launch", return_value="201 /tmp/run1.log") as run_launch, \
                mock.patch.object(runner, "log_path", return_value=Path("/tmp/run1.log")):
            applied = routine_builder.apply_draft(
                con,
                chat["id"],
                overrides={"timeout_min": 45, "name": "Alpha 아침 PR 리포트"},
                run_now=True,
                clock=lambda: t1,
            )

        routine = applied["routine"]
        run = applied["run"]
        self.assertEqual(routine["name"], "Alpha 아침 PR 리포트")
        self.assertEqual(routine["timeout_min"], 45)
        self.assertEqual(routine["builder_chat_id"], chat["id"])
        self.assertTrue(routine["running"])
        self.assertIsNotNone(run)
        self.assertEqual(run["routine_id"], routine["id"])
        self.assertEqual(run["trigger"], "manual")
        self.assertEqual(run_launch.call_args.kwargs["role"], "check")

        updated_chat = routine_builder.get_chat(con, chat["id"], finalize=False)
        self.assertEqual(updated_chat["routine_id"], routine["id"])
        self.assertEqual(updated_chat["draft"]["name"], "Alpha 아침 PR 리포트")

    def test_edit_builder_flow_loads_existing_routine_and_preserves_enabled(self):
        con = self.db()
        t0 = datetime(2026, 12, 4, 0, 0, tzinfo=timezone.utc)
        existing = routines.create_routine(
            con,
            name="기존 야간 점검",
            description="기존 설명",
            prompt="기존 프롬프트",
            schedule_kind="daily",
            schedule_spec={"hour": 23, "minute": 0},
            enabled=False,
            project_id="alpha",
            repo="demo",
            notify_mode="on_error",
            timeout_min=15,
            clock=lambda: t0,
        )

        with self.assertRaises(routines.RoutineNotFound):
            routine_builder.create_chat(con, routine_id="r_missing")

        chat = routine_builder.create_chat(con, routine_id=existing["id"], clock=lambda: t0)
        self.assertEqual(chat["routine_id"], existing["id"])
        self.assertEqual(chat["draft"]["name"], "기존 야간 점검")
        self.assertEqual(chat["draft"]["enabled"], False)

        with mock.patch.object(runner, "resolve", return_value={"tool": "codex"}), \
                mock.patch.object(runner, "launch", return_value="103 /tmp/rb3.log") as launch_mock:
            routine_builder.send(con, chat["id"], "시간을 22시 30분으로 바꿔줘", clock=lambda: t0)
        self.assertIn("Edit existing routine", launch_mock.call_args.args[1])
        self.assertIn("기존 야간 점검", launch_mock.call_args.args[1])

        edited_reply = """```routine-draft
{
  "name": "기존 야간 점검",
  "description": "22시 30분 점검",
  "schedule_kind": "daily",
  "schedule_spec": {"hour": 22, "minute": 30},
  "timezone": "Asia/Seoul",
  "project_id": "alpha",
  "repo": "demo",
  "notify_mode": "on_error",
  "timeout_min": 15,
  "prompt": "기존 프롬프트"
}
```"""
        with mock.patch.object(runner, "agent_state", return_value=(False, 0)), \
                mock.patch.object(runner, "last_message", return_value=edited_reply), \
                mock.patch.object(runner, "window", return_value=(t0.timestamp(), t0.timestamp())), \
                mock.patch.object(runner, "session", return_value=("codex", "sess-edit")):
            applied = routine_builder.apply_draft(con, chat["id"], clock=lambda: t0)

        updated = applied["routine"]
        self.assertEqual(updated["id"], existing["id"])
        self.assertEqual(updated["schedule_spec"], {"hour": 22, "minute": 30})
        self.assertFalse(updated["enabled"])
        self.assertEqual(updated["builder_chat_id"], chat["id"])

    def test_apply_without_draft_raises_400(self):
        con = self.db()
        chat = routine_builder.create_chat(con)
        with self.assertRaises(routines.RoutineError) as ctx:
            routine_builder.apply_draft(con, chat["id"])
        self.assertEqual(ctx.exception.status, 400)

    def test_stop_delete_and_tick_maintenance_finalize(self):
        con = self.db()
        t0 = datetime(2026, 12, 4, 0, 0, tzinfo=timezone.utc)

        # 1. Stop a running turn.
        c1 = routine_builder.create_chat(con, clock=lambda: t0)
        with mock.patch.object(runner, "resolve", return_value={"tool": "codex"}), \
                mock.patch.object(runner, "launch", return_value="301 /tmp/stop.log"):
            routine_builder.send(con, c1["id"], "시작", clock=lambda: t0)
        with mock.patch.object(runner, "stop") as stop_mock, \
                mock.patch.object(runner, "last_message", return_value=""):
            stopped = routine_builder.stop(con, c1["id"], clock=lambda: t0)
        stop_mock.assert_called_once_with("301 /tmp/stop.log")
        self.assertFalse(stopped["running"])
        msgs = routine_builder.messages(con, c1["id"])["messages"]
        self.assertEqual(msgs[1]["text"], "(중단했어요)")
        self.assertTrue(msgs[1]["failed"])

        # 2. Apply draft to create a linked routine, then delete the chat -> routine stays, link cleared.
        c2 = routine_builder.create_chat(con, clock=lambda: t0)
        with mock.patch.object(runner, "resolve", return_value={"tool": "codex"}), \
                mock.patch.object(runner, "launch", return_value="302 /tmp/fin.log"):
            routine_builder.send(con, c2["id"], "매시간 실행해줘", clock=lambda: t0)

        # Simulate tick maintenance finalizing the finished builder turn while browser is closed.
        reply = """```routine-draft
{
  "name": "매시간 체크",
  "schedule_kind": "interval",
  "schedule_spec": {"every_min": 60},
  "prompt": "상태 확인"
}
```"""
        with mock.patch.object(tick, "_docker_switching", return_value=False), \
                mock.patch.object(tick.chat, "compact_idle"), \
                mock.patch.object(tick, "_after_automations"), \
                mock.patch.object(runner, "agent_state", return_value=(False, 0)), \
                mock.patch.object(runner, "last_message", return_value=reply), \
                mock.patch.object(runner, "window", return_value=(t0.timestamp(), t0.timestamp())), \
                mock.patch.object(runner, "session", return_value=("codex", "sess-fin")):
            tick._execute_maintenance()

        c2_after = routine_builder.get_chat(con, c2["id"], finalize=False)
        self.assertFalse(c2_after["running"])
        self.assertEqual(c2_after["draft"]["name"], "매시간 체크")

        routine = routine_builder.apply_draft(con, c2["id"], clock=lambda: t0)["routine"]
        self.assertEqual(routine["builder_chat_id"], c2["id"])

        routine_builder.delete(con, c2["id"])
        with self.assertRaises(routines.RoutineNotFound):
            routine_builder.get_chat(con, c2["id"], finalize=False)
        self.assertIsNone(routines.get_routine(con, routine["id"])["builder_chat_id"])

    def test_send_stops_orphaned_handle_when_stopped_or_deleted_mid_launch(self):
        con = self.db()
        t0 = datetime(2026, 12, 4, 0, 0, tzinfo=timezone.utc)

        c1 = routine_builder.create_chat(con, clock=lambda: t0)

        def stop_during_launch(*_a, **_kw):
            routine_builder.stop(con, c1["id"], clock=lambda: t0)
            return "401 /tmp/race-stop.log"

        with mock.patch.object(runner, "resolve", return_value={"tool": "codex"}), \
                mock.patch.object(runner, "launch", side_effect=stop_during_launch), \
                mock.patch.object(runner, "stop") as stop_mock, \
                self.assertRaises(routines.RoutineConflict):
            routine_builder.send(con, c1["id"], "안녕", clock=lambda: t0)
        stop_mock.assert_called_once_with("401 /tmp/race-stop.log")

        c2 = routine_builder.create_chat(con, clock=lambda: t0)

        def delete_during_launch(*_a, **_kw):
            routine_builder.delete(con, c2["id"])
            return "402 /tmp/race-del.log"

        with mock.patch.object(runner, "resolve", return_value={"tool": "codex"}), \
                mock.patch.object(runner, "launch", side_effect=delete_during_launch), \
                mock.patch.object(runner, "stop") as stop_mock2, \
                self.assertRaises(routines.RoutineNotFound):
            routine_builder.send(con, c2["id"], "안녕", clock=lambda: t0)
        stop_mock2.assert_called_once_with("402 /tmp/race-del.log")

    def test_render_prompt_single_pass_prevents_cross_placeholder_expansion(self):
        con = self.db()
        existing = routines.create_routine(
            con,
            name="Placeholder 테스트",
            prompt="Use literal {{PROJECTS_CONTEXT}} and {{MESSAGE}}",
            schedule_kind="interval",
            schedule_spec={"every_min": 60},
        )
        chat = routine_builder.create_chat(con, routine_id=existing["id"])
        row = dict(con.execute("SELECT * FROM routine_builder_chats WHERE id=?", (chat["id"],)).fetchone())
        rendered = routine_builder._render_prompt(con, row, "유저 메시지 그대로")
        self.assertIn("Use literal {{PROJECTS_CONTEXT}} and {{MESSAGE}}", rendered)
        self.assertEqual(rendered.count("Alpha Project"), 1)

    def test_finalize_row_keeps_chat_updated_at_monotonic(self):
        con = self.db()
        t_earlier = datetime(2026, 12, 4, 0, 0, tzinfo=timezone.utc)
        t_send = datetime(2026, 12, 4, 0, 5, tzinfo=timezone.utc)
        chat = routine_builder.create_chat(con, clock=lambda: t_send)

        with mock.patch.object(runner, "resolve", return_value={"tool": "codex"}), \
                mock.patch.object(runner, "launch", return_value="501 /tmp/mono.log"):
            routine_builder.send(con, chat["id"], "초안 생성", clock=lambda: t_send)

        with mock.patch.object(runner, "agent_state", return_value=(False, 0)), \
                mock.patch.object(runner, "last_message", return_value="응답 완료"), \
                mock.patch.object(runner, "window", return_value=(t_earlier.timestamp(), t_earlier.timestamp())), \
                mock.patch.object(runner, "session", return_value=("codex", "sess-mono")), \
                mock.patch.object(runner, "settings_of", return_value={"agent": "codex"}):
            data = routine_builder.messages(con, chat["id"], clock=lambda: t_send)

        self.assertFalse(data["chat"]["running"])
        self.assertEqual(data["chat"]["updated_at"], routine_builder._iso(t_send))


if __name__ == "__main__":
    unittest.main()
