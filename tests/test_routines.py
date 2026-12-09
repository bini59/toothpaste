"""Tests for user-defined automations (routines): schema, scheduling, runner lifecycle, tick, and CLI."""
from __future__ import annotations

import contextlib
import io
import json
import sqlite3
import tempfile
import unittest
from contextlib import closing
from datetime import datetime, timezone
from pathlib import Path
from unittest import mock

from ticket_pilot import cli, precheck, routine_lifecycle, routine_schedule, routine_store, routines, runner, tick
from ticket_pilot import config_runtime
from ticket_pilot import runtime
from ticket_pilot.storage import config_io
from ticket_pilot.storage import db as storage_db
from ticket_pilot.storage import records
from ticket_pilot.storage import connection, migrations
from ticket_pilot.storage.schema import SCHEMA


class RoutineTestBase(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.db_path = self.tmp / "data" / "tp.db"
        self.config_dir = self.tmp / "config"
        self.config_dir.mkdir()
        self.data_dir = self.tmp / "data"
        self.enterContext(mock.patch.object(runtime, "DB_PATH", self.db_path))
        self.enterContext(mock.patch.object(runtime, "CONFIG", self.config_dir))
        self.enterContext(mock.patch.object(runtime, "DATA", self.data_dir))
        self.enterContext(mock.patch.object(routines, "DATA", self.data_dir))
        self.enterContext(mock.patch.object(tick, "DATA", self.data_dir))
        self.enterContext(mock.patch.object(connection, "_main_connections", {}))
        config_io.config_cache_clear()
        self.addCleanup(config_io.config_cache_clear)

    def db(self):
        con = storage_db.db()
        self.addCleanup(connection.close_db, con)
        return con


class SchemaAndMigrationTest(RoutineTestBase):
    def test_new_db_has_routine_tables_and_indexes(self):
        con = self.db()
        names = {
            r[0] for r in con.execute("SELECT name FROM sqlite_master WHERE type IN ('table', 'index')")
        }
        self.assertTrue({
            "routines",
            "routine_runs",
            "routine_runs_routine",
            "routine_runs_status",
            "routine_builder_chats",
            "routine_builder_messages",
            "routine_builder_messages_chat",
        } <= names)

    def test_existing_db_without_routine_tables_migrates_idempotently(self):
        self.db_path.parent.mkdir(parents=True, exist_ok=True)
        pre_routine_schema = SCHEMA.split("CREATE TABLE IF NOT EXISTS routines")[0]
        with closing(sqlite3.connect(self.db_path)) as raw:
            raw.executescript(pre_routine_schema)
            raw.execute("INSERT INTO events(ts, kind, message) VALUES ('2026-10-01', 'old', 'keep')")
            raw.commit()

        con = self.db()
        names = {
            r[0] for r in con.execute("SELECT name FROM sqlite_master WHERE type IN ('table', 'index')")
        }
        self.assertIn("routines", names)
        self.assertIn("routine_runs", names)
        self.assertIn("routine_builder_chats", names)
        self.assertIn("routine_builder_messages", names)
        # Re-running migration does not fail or create extra events.
        migrations.migrate_schema(con, lambda _c: None)
        self.assertEqual(
            [tuple(r) for r in con.execute("SELECT kind, message FROM events")],
            [("old", "keep")],
        )


class ScheduleValidationAndComputeTest(unittest.TestCase):
    def test_validate_schedules_and_reject_invalid_specs(self):
        self.assertEqual(routines.validate_schedule("interval", {"every_min": 15}), ("interval", {"every_min": 15}))
        self.assertEqual(routines.validate_schedule("daily", {"hour": 9, "minute": 30}), ("daily", {"hour": 9, "minute": 30}))
        self.assertEqual(
            routines.validate_schedule("weekly", {"days": [5, 1, 5], "hour": 9, "minute": 0}),
            ("weekly", {"days": [1, 5], "hour": 9, "minute": 0}),
        )
        self.assertEqual(
            routines.validate_schedule("cron", '{"expr": "0  9  *  *  1-5"}'),
            ("cron", {"expr": "0 9 * * 1-5"}),
        )

        bad_cases = [
            ("unknown", {}),
            ("interval", {"every_min": 0}),
            ("interval", {"every_min": True}),
            ("interval", {"every_min": 10, "extra": 1}),
            ("daily", {"hour": 24, "minute": 0}),
            ("daily", {"hour": 9, "minute": -1}),
            ("weekly", {"days": [], "hour": 9, "minute": 0}),
            ("weekly", {"days": [7], "hour": 9, "minute": 0}),
            ("weekly", {"days": [True], "hour": 9, "minute": 0}),
            ("cron", {"expr": "0 9 * *"}),
            ("cron", {"expr": "60 9 * * *"}),
            ("cron", {"expr": "0 9 31 2 *"}),
            ("cron", {"expr": "0 9 31 4 *"}),
            ("cron", {"expr": "*/0 * * * *"}),
            ("cron", {"expr": "5-1 * * * *"}),
        ]
        for kind, spec in bad_cases:
            with self.subTest(kind=kind, spec=spec):
                with self.assertRaises(routines.RoutineError):
                    routines.validate_schedule(kind, spec)

        with self.assertRaises(routines.RoutineError):
            routines.validate_timezone("Mars/Olympus_Mons")

    def test_validate_agent_config_and_notify_modes(self):
        self.assertIsNone(routines.validate_agent_config(None))
        self.assertIsNone(routines.validate_agent_config({}))
        self.assertIsNone(routines.validate_agent_config({"tool": None, "model": ""}))
        self.assertEqual(
            routines.validate_agent_config({"tool": "claude", "model": "opus", "effort": "high", "ultracode": True}),
            {"tool": "claude", "model": "opus", "effort": "high", "ultracode": True},
        )
        with self.assertRaises(routines.RoutineError):
            routines.validate_agent_config({"tool": "codex", "ultracode": True})
        with self.assertRaises(routines.RoutineError):
            routines.validate_agent_config({"tool": "badtool"})
        with self.assertRaises(routines.RoutineError):
            routines.validate_agent_config({"unknown": None})
        self.assertEqual(
            routines.validate_agent_config({"tool": "claude", "model": "", "effort": ""}),
            {"tool": "claude"},
        )

        self.assertEqual(routines._notify_skipped("always", "completed", True), 0)
        self.assertEqual(routines._notify_skipped("never", "failed", False), 1)
        self.assertEqual(routines._notify_skipped("on_error", "completed", False), 1)
        self.assertEqual(routines._notify_skipped("on_error", "failed", False), 0)
        self.assertEqual(routines._notify_skipped("on_change", "completed", False), 0)
        self.assertEqual(routines._notify_skipped("on_change", "completed", True), 1)
        self.assertEqual(routines._notify_skipped("on_change", "failed", True), 0)

    def test_compute_next_run_kst_and_utc_boundaries(self):
        # 2026-10-21 15:30 UTC == 2026-10-22 00:30 KST (Thursday, dow=4)
        after = datetime(2026, 10, 21, 15, 30, tzinfo=timezone.utc)

        # Interval
        self.assertEqual(
            routines.compute_next_run("interval", {"every_min": 45}, "Asia/Seoul", after=after),
            "2026-10-21T16:15:00+00:00",
        )

        # Daily at 00:00 KST -> next local midnight is 2026-10-23 00:00 KST == 2026-10-22 15:00 UTC
        self.assertEqual(
            routines.compute_next_run("daily", {"hour": 0, "minute": 0}, "Asia/Seoul", after=after),
            "2026-10-22T15:00:00+00:00",
        )
        # Daily at 09:00 KST -> same KST date 09:00 == 2026-10-22 00:00 UTC
        self.assertEqual(
            routines.compute_next_run("daily", {"hour": 9, "minute": 0}, "Asia/Seoul", after=after),
            "2026-10-22T00:00:00+00:00",
        )
        # Exact match must advance strictly past `after`
        exact = datetime(2026, 10, 22, 0, 0, tzinfo=timezone.utc)
        self.assertEqual(
            routines.compute_next_run("daily", {"hour": 9, "minute": 0}, "Asia/Seoul", after=exact),
            "2026-10-23T00:00:00+00:00",
        )

        # Weekly: 2026-10-25 16:00 UTC == 2026-10-26 01:00 KST (Monday, dow=1)
        sun_utc = datetime(2026, 10, 25, 16, 0, tzinfo=timezone.utc)
        # Asking for Sunday (0) 09:00 KST wraps to next week's Sunday (2026-11-01 09:00 KST = 00:00 UTC)
        self.assertEqual(
            routines.compute_next_run("weekly", {"days": [0], "hour": 9, "minute": 0}, "Asia/Seoul", after=sun_utc),
            "2026-11-01T00:00:00+00:00",
        )
        # Asking for Monday (1) 09:00 KST fires same KST Monday (2026-10-26 00:00 UTC)
        self.assertEqual(
            routines.compute_next_run("weekly", {"days": [1], "hour": 9, "minute": 0}, "Asia/Seoul", after=sun_utc),
            "2026-10-26T00:00:00+00:00",
        )

    def test_cron_features_leap_year_and_dst(self):
        # Step, range, list, dow=7 -> Sunday (including 7/2 step)
        after = datetime(2026, 10, 24, 15, 0, tzinfo=timezone.utc)  # 2026-10-25 00:00 KST (Sunday)
        self.assertEqual(
            routines.compute_next_run("cron", {"expr": "15,45 1-3/2 * * 7"}, "Asia/Seoul", after=after),
            "2026-10-24T16:15:00+00:00",  # 01:15 KST Sunday
        )
        self.assertEqual(
            routines.compute_next_run("cron", {"expr": "0 9 * * 7/2"}, "Asia/Seoul", after=after),
            "2026-10-25T00:00:00+00:00",  # 09:00 KST Sunday (dow=0)
        )
        # Leap day
        self.assertEqual(
            routines.compute_next_run("cron", {"expr": "0 0 29 2 *"}, "UTC",
                                      after=datetime(2026, 3, 1, 0, 0, tzinfo=timezone.utc)),
            "2028-02-29T00:00:00+00:00",
        )
        # Spring forward gap in America/New_York: 2026-03-08 02:30 does not exist -> skips to 2026-03-09 02:30 EDT (06:30 UTC)
        self.assertEqual(
            routines.compute_next_run("cron", {"expr": "30 2 * * *"}, "America/New_York",
                                      after=datetime(2026, 3, 8, 6, 0, tzinfo=timezone.utc)),
            "2026-03-09T06:30:00+00:00",
        )


class CrudAndLifecycleTest(RoutineTestBase):
    def _create_sample(self, con, **overrides):
        params = {
            "name": "릴리스 상태 점검",
            "description": "staging/prod 상태를 확인합니다.",
            "schedule_kind": "interval",
            "schedule_spec": {"every_min": 60},
            "prompt": "staging과 main 차이를 요약해 주세요.",
            "clock": datetime(2026, 10, 21, 9, 0, tzinfo=timezone.utc),
        }
        params.update(overrides)
        return routines.create_routine(con, **params)

    def test_crud_and_next_run_preservation(self):
        con = self.db()
        created = self._create_sample(con, notify_mode="on_change", timeout_min=45)
        self.assertTrue(created["id"].startswith("r_"))
        self.assertTrue(created["enabled"])
        self.assertEqual(created["next_run_at"], "2026-10-21T10:00:00+00:00")
        self.assertFalse(created["running"])

        # Editing prompt/name preserves next_run_at
        later = datetime(2026, 10, 21, 9, 30, tzinfo=timezone.utc)
        edited = routines.update_routine(con, created["id"], name="이름 변경", prompt="새 프롬프트", clock=later)
        self.assertEqual(edited["name"], "이름 변경")
        self.assertEqual(edited["next_run_at"], "2026-10-21T10:00:00+00:00")

        # Disabling clears next_run_at; enabling recomputes from clock
        disabled = routines.set_enabled(con, created["id"], False, clock=later)
        self.assertFalse(disabled["enabled"])
        self.assertIsNone(disabled["next_run_at"])

        enabled = routines.set_enabled(con, created["id"], True, clock=later)
        self.assertTrue(enabled["enabled"])
        self.assertEqual(enabled["next_run_at"], "2026-10-21T10:30:00+00:00")

        # Changing schedule recomputes next_run_at; unknown field raises RoutineError
        rescheduled = routines.update_routine(
            con, created["id"], schedule_kind="daily", schedule_spec={"hour": 9, "minute": 0}, clock=later
        )
        self.assertEqual(rescheduled["next_run_at"], "2026-10-22T00:00:00+00:00")
        with self.assertRaises(routines.RoutineError):
            routines.update_routine(con, created["id"], unknown_col="x")

        self.assertEqual(len(routines.list_routines(con, enabled=True)), 1)
        self.assertEqual(len(routines.list_routines(con, enabled=False)), 0)

        # Deleting removes routine, runs, and unlinks builder chats
        con.execute(
            "INSERT INTO routine_builder_chats(id, routine_id, title, created_at, updated_at) VALUES(?,?,?,?,?)",
            ("rb_1", created["id"], "t", "2026-10-21T09:00:00+00:00", "2026-10-21T09:00:00+00:00"),
        )
        con.commit()
        routines.delete_routine(con, created["id"])
        with self.assertRaises(routines.RoutineNotFound):
            routines.get_routine(con, created["id"])
        self.assertIsNone(
            con.execute("SELECT routine_id FROM routine_builder_chats WHERE id='rb_1'").fetchone()["routine_id"]
        )

    def test_trigger_run_contexts_duplicate_guard_and_finalize(self):
        con = self.db()
        repo_main = self.tmp / "repos" / "app"
        repo_lib = self.tmp / "repos" / "lib"
        repo_main.mkdir(parents=True)
        repo_lib.mkdir(parents=True)
        pm = {
            "repos": {
                "app": {"path": str(repo_main)},
                "lib": {"path": str(repo_lib)},
            },
            "projects": [{
                "id": "proj-1",
                "name": "MyProj",
                "source": "none",
                "repos": [
                    {"repo": "app", "role": "web", "default": True},
                    {"repo": "lib", "role": "lib"},
                ],
            }],
        }
        self.enterContext(mock.patch.object(config_runtime, "project_map", return_value=pm))

        # 1. Neutral workspace when neither project nor repo is set
        r_neutral = self._create_sample(con, notify_mode="on_change")
        log_file = self.tmp / "agents" / "routine-1.log"
        log_file.parent.mkdir(parents=True, exist_ok=True)
        log_file.write_text("stdout line 1\n", encoding="utf-8")
        Path(f"{log_file}.err").write_text("stderr warning\n", encoding="utf-8")

        t0 = datetime(2026, 10, 21, 9, 5, tzinfo=timezone.utc)
        with mock.patch.object(runner, "launch", return_value=f"101 {log_file}") as launch_mock:
            run1 = routines.trigger_run(con, r_neutral["id"], trigger="manual", clock=t0)

        launch_mock.assert_called_once()
        args, kwargs = launch_mock.call_args
        self.assertEqual(args[0], str(self.data_dir / "routine-work"))
        self.assertIn("Strictly **read-only**".lower(), args[1].lower())
        self.assertEqual(kwargs["split_stderr"], True)
        self.assertEqual(kwargs["role"], "check")
        self.assertIsNone(kwargs["repo"])
        self.assertIsNone(kwargs["add_dirs"])
        self.assertEqual(run1["status"], "running")

        # Duplicate trigger while running raises 409 Conflict
        with mock.patch.object(runner, "agent_state", return_value=(True, None)):
            with self.assertRaises(routines.RoutineConflict):
                routines.trigger_run(con, r_neutral["id"], trigger="manual", clock=t0)

        # Finalize with [NO_ALERT] -> notify_skipped=1 for on_change, tokens saved, output <= 200KB
        t1 = datetime(2026, 10, 21, 9, 6, 30, tzinfo=timezone.utc)
        huge_body = "첫 줄 요약입니다.\n" + ("가" * 100_000) + "\n[NO_ALERT]\n"
        with mock.patch.object(runner, "agent_state", return_value=(False, 0)), \
                mock.patch.object(runner, "window", return_value=(t0.timestamp(), t1.timestamp())), \
                mock.patch.object(runner, "last_message", return_value=huge_body), \
                mock.patch.object(runner, "turn_usage", return_value=(10, 20, 5, 30, 65)):
            fin = routines.finalize_running(con, clock=t1)

        self.assertEqual(len(fin), 1)
        done = fin[0]
        self.assertEqual(done["status"], "completed")
        self.assertEqual(done["summary"], "첫 줄 요약입니다.")
        self.assertTrue(done["notify_skipped"])
        self.assertEqual(done["duration_s"], 90.0)
        self.assertLessEqual(len(done["output"].encode("utf-8")), routines.MAX_OUTPUT_BYTES)
        self.assertEqual(
            (done["input_tokens"], done["cache_read_input_tokens"],
             done["cache_creation_input_tokens"], done["output_tokens"]),
            (10, 20, 5, 30),
        )
        self.assertEqual(routines.get_routine(con, r_neutral["id"])["last_status"], "completed")

        # 2. Project/repo context passes repo cwd + add_dirs + agent override
        r_proj = self._create_sample(
            con,
            name="프로젝트 점검",
            project_id="proj-1",
            agent={"tool": "claude", "model": "sonnet", "effort": "medium"},
        )
        log_file2 = self.tmp / "agents" / "routine-2.log"
        with mock.patch.object(runner, "launch", return_value=f"102 {log_file2}") as launch_mock:
            routines.trigger_run(con, r_proj["id"], trigger="manual", clock=t1)
        args2, kwargs2 = launch_mock.call_args
        self.assertEqual(args2[0], str(repo_main))
        self.assertEqual(kwargs2["add_dirs"], [str(repo_lib)])
        self.assertEqual(kwargs2["repo"], "app")
        self.assertEqual(kwargs2["agent"], {"tool": "claude", "model": "sonnet", "effort": "medium"})

    def test_timeout_failure_stop_and_read_log(self):
        con = self.db()
        r = self._create_sample(con, timeout_min=10, notify_mode="on_error")
        log_file = self.tmp / "agents" / "r_to.log"
        log_file.parent.mkdir(parents=True, exist_ok=True)
        log_file.write_text("0123456789ABCDEF", encoding="utf-8")
        Path(f"{log_file}.err").write_text("ERR_LINE_1\nERR_LINE_2\n", encoding="utf-8")

        t0 = datetime(2026, 10, 21, 9, 0, tzinfo=timezone.utc)
        with mock.patch.object(runner, "launch", return_value=f"201 {log_file}"):
            run_to = routines.trigger_run(con, r["id"], trigger="manual", clock=t0)

        t_over = datetime(2026, 10, 21, 9, 10, 1, tzinfo=timezone.utc)
        with mock.patch.object(runner, "agent_state", return_value=(True, None)), \
                mock.patch.object(runner, "stop", return_value=True) as stop_mock, \
                mock.patch.object(runner, "window", return_value=(t0.timestamp(), None)), \
                mock.patch.object(runner, "last_message", return_value="partial output"), \
                mock.patch.object(runner, "turn_usage", return_value=(None, None, None, None, None)):
            fin = routines.finalize_running(con, clock=t_over)

        stop_mock.assert_called_once_with(f"201 {log_file}")
        self.assertEqual(fin[0]["status"], "timeout")
        self.assertFalse(fin[0]["notify_skipped"])  # on_error notifies on timeout

        # Read log tail
        logs = routines.read_run_log(con, run_to["id"], tail_bytes=6)
        self.assertEqual(logs["stdout"], "ABCDEF")
        self.assertTrue(logs["stdout_truncated"])
        self.assertEqual(logs["stderr"], "INE_2\n")
        self.assertTrue(logs["stderr_truncated"])

        # Refuse symlinked log file
        sym_log = self.tmp / "agents" / "sym.log"
        sym_log.symlink_to(log_file)
        con.execute("UPDATE routine_runs SET log_path=? WHERE id=?", (str(sym_log), run_to["id"]))
        con.commit()
        sym_logs = routines.read_run_log(con, run_to["id"])
        self.assertEqual(sym_logs["stdout"], "")

        # Failed exit captures stderr tail and triggers on_error notification (notify_skipped=False)
        with mock.patch.object(runner, "launch", return_value=f"202 {log_file}"):
            run_fail = routines.trigger_run(con, r["id"], trigger="manual", clock=t_over)
        with mock.patch.object(runner, "agent_state", return_value=(False, 2)), \
                mock.patch.object(runner, "window", return_value=(t_over.timestamp(), t_over.timestamp() + 5)), \
                mock.patch.object(runner, "last_message", return_value=""), \
                mock.patch.object(runner, "turn_usage", return_value=(1, 0, 0, 1, 2)):
            fin_fail = routines.finalize_running(con, clock=t_over)
        self.assertEqual(fin_fail[0]["id"], run_fail["id"])
        self.assertEqual(fin_fail[0]["status"], "failed")
        self.assertIn("ERR_LINE_2", fin_fail[0]["error"])
        self.assertFalse(fin_fail[0]["notify_skipped"])

        # stop_run stops active run
        with mock.patch.object(runner, "launch", return_value=f"203 {log_file}"):
            run_stop = routines.trigger_run(con, r["id"], trigger="manual", clock=t_over)
        with mock.patch.object(runner, "stop", return_value=True) as stop_mock, \
                mock.patch.object(runner, "window", return_value=(t_over.timestamp(), None)), \
                mock.patch.object(runner, "last_message", return_value=""), \
                mock.patch.object(runner, "turn_usage", return_value=(None, None, None, None, None)):
            stopped = routines.stop_run(con, run_stop["id"], clock=t_over)
        stop_mock.assert_called_once_with(f"203 {log_file}")
        self.assertEqual(stopped["status"], "stopped")
        with self.assertRaises(routines.RoutineConflict):
            routines.stop_run(con, run_stop["id"], clock=t_over)

    def test_advance_respects_concurrency_cap_and_isolates_errors(self):
        con = self.db()
        t0 = datetime(2026, 10, 21, 9, 0, tzinfo=timezone.utc)
        rs = [self._create_sample(con, name=f"R{i}", clock=t0) for i in range(4)]
        # Make one disabled and one broken repo routine (earlier next_run_at so advance visits it first)
        routines.set_enabled(con, rs[3]["id"], False, clock=t0)
        r_bad = self._create_sample(
            con, name="Broken", repo="missing-repo",
            clock=datetime(2026, 10, 21, 8, 50, tzinfo=timezone.utc),
        )

        t_due = datetime(2026, 10, 21, 10, 0, tzinfo=timezone.utc)
        counter = iter(range(1, 10))
        with mock.patch.object(runner, "launch", side_effect=lambda *_a, **_k: f"{next(counter)} {self.tmp / 'x.log'}"):
            res = routines.advance(con, clock=t_due, max_concurrent=2)

        # max_concurrent=2 -> only 2 started (broken routine failed cleanly and didn't consume a slot)
        self.assertEqual(len(res["started"]), 2)
        started_ids = {s["routine_id"] for s in res["started"]}
        self.assertTrue(started_ids <= {rs[0]["id"], rs[1]["id"], rs[2]["id"]})
        self.assertEqual(routines.get_routine(con, r_bad["id"])["last_status"], "failed")
        self.assertEqual(routines.get_routine(con, r_bad["id"])["next_run_at"], "2026-10-21T11:00:00+00:00")
        for rid in started_ids:
            self.assertEqual(routines.get_routine(con, rid)["next_run_at"], "2026-10-21T11:00:00+00:00")
        unstarted = ({rs[0]["id"], rs[1]["id"], rs[2]["id"]} - started_ids).pop()
        self.assertEqual(routines.get_routine(con, unstarted)["next_run_at"], "2026-10-21T10:00:00+00:00")
        self.assertIsNone(routines.get_routine(con, rs[3]["id"])["last_run_at"])

    def test_run_lifecycle_preserves_updated_at_while_config_updates_advance_it(self):
        con = self.db()
        t0 = datetime(2026, 10, 21, 9, 0, tzinfo=timezone.utc)
        t1 = datetime(2026, 10, 21, 9, 5, tzinfo=timezone.utc)
        t2 = datetime(2026, 10, 21, 9, 10, tzinfo=timezone.utc)
        t3 = datetime(2026, 10, 21, 9, 30, tzinfo=timezone.utc)
        t4 = datetime(2026, 10, 21, 9, 35, tzinfo=timezone.utc)
        t5 = datetime(2026, 10, 21, 9, 40, tzinfo=timezone.utc)

        r = self._create_sample(con, timeout_min=10, clock=t0)
        initial_updated_at = r["updated_at"]

        # 1. trigger_run (start) and finalize_running (completed) preserve updated_at
        with mock.patch.object(runner, "launch", return_value=f"301 {self.tmp / 'r1.log'}"):
            routines.trigger_run(con, r["id"], trigger="manual", clock=t1)
        after_start = routines.get_routine(con, r["id"])
        self.assertEqual(after_start["last_status"], "running")
        self.assertEqual(after_start["updated_at"], initial_updated_at)

        with mock.patch.object(runner, "agent_state", return_value=(False, 0)), \
                mock.patch.object(runner, "window", return_value=(t1.timestamp(), t2.timestamp())), \
                mock.patch.object(runner, "last_message", return_value="ok"), \
                mock.patch.object(runner, "turn_usage", return_value=(1, 0, 0, 1, 2)):
            routines.finalize_running(con, routine_id=r["id"], clock=t2)
        after_complete = routines.get_routine(con, r["id"])
        self.assertEqual(after_complete["last_status"], "completed")
        self.assertEqual(after_complete["updated_at"], initial_updated_at)

        # 2. finalize_running (timeout) and finalize_running (failed) preserve updated_at
        with mock.patch.object(runner, "launch", return_value=f"302 {self.tmp / 'r2.log'}"):
            routines.trigger_run(con, r["id"], trigger="manual", clock=t2)
        with mock.patch.object(runner, "agent_state", return_value=(True, None)), \
                mock.patch.object(runner, "stop", return_value=True), \
                mock.patch.object(runner, "window", return_value=(t2.timestamp(), None)), \
                mock.patch.object(runner, "last_message", return_value=""), \
                mock.patch.object(runner, "turn_usage", return_value=(None, None, None, None, None)):
            routines.finalize_running(con, routine_id=r["id"], clock=t3)
        after_timeout = routines.get_routine(con, r["id"])
        self.assertEqual(after_timeout["last_status"], "timeout")
        self.assertEqual(after_timeout["updated_at"], initial_updated_at)

        with mock.patch.object(runner, "launch", return_value=f"303 {self.tmp / 'r3.log'}"):
            routines.trigger_run(con, r["id"], trigger="manual", clock=t3)
        with mock.patch.object(runner, "agent_state", return_value=(False, 1)), \
                mock.patch.object(runner, "window", return_value=(t3.timestamp(), t4.timestamp())), \
                mock.patch.object(runner, "last_message", return_value=""), \
                mock.patch.object(runner, "turn_usage", return_value=(1, 0, 0, 1, 2)):
            routines.finalize_running(con, routine_id=r["id"], clock=t4)
        after_failed = routines.get_routine(con, r["id"])
        self.assertEqual(after_failed["last_status"], "failed")
        self.assertEqual(after_failed["updated_at"], initial_updated_at)

        # 3. stop_run preserves updated_at
        with mock.patch.object(runner, "launch", return_value=f"304 {self.tmp / 'r4.log'}"):
            run_to_stop = routines.trigger_run(con, r["id"], trigger="manual", clock=t4)
        with mock.patch.object(runner, "stop", return_value=True), \
                mock.patch.object(runner, "window", return_value=(t4.timestamp(), None)), \
                mock.patch.object(runner, "last_message", return_value=""), \
                mock.patch.object(runner, "turn_usage", return_value=(None, None, None, None, None)):
            routines.stop_run(con, run_to_stop["id"], clock=t4)
        after_stop = routines.get_routine(con, r["id"])
        self.assertEqual(after_stop["last_status"], "stopped")
        self.assertEqual(after_stop["updated_at"], initial_updated_at)

        # 4. trigger_run launch failure preserves updated_at
        with mock.patch.object(runner, "launch", side_effect=RuntimeError("launch boom")):
            with self.assertRaises(routines.RoutineError):
                routines.trigger_run(con, r["id"], trigger="manual", clock=t4)
        after_launch_err = routines.get_routine(con, r["id"])
        self.assertEqual(after_launch_err["last_status"], "failed")
        self.assertEqual(after_launch_err["updated_at"], initial_updated_at)

        # 5. advance() error fallback preserves updated_at
        r_bad = self._create_sample(con, name="Broken", repo="missing-repo", clock=t0)
        bad_initial_updated = r_bad["updated_at"]
        routines.advance(con, clock=datetime(2026, 10, 21, 10, 0, tzinfo=timezone.utc))
        bad_after = routines.get_routine(con, r_bad["id"])
        self.assertEqual(bad_after["last_status"], "failed")
        self.assertEqual(bad_after["updated_at"], bad_initial_updated)

        # 6. update_routine and set_enabled advance updated_at
        updated = routines.update_routine(con, r["id"], name="이름 수정", clock=t4)
        self.assertEqual(updated["updated_at"], routines._iso(t4))
        toggled = routines.set_enabled(con, r["id"], False, clock=t5)
        self.assertEqual(toggled["updated_at"], routines._iso(t5))


class TickAndCliIntegrationTest(RoutineTestBase):
    def test_tick_runs_routines_only_on_regular_tick_and_isolates_failures(self):
        self.db()
        self.enterContext(mock.patch.object(tick, "start_maintenance"))
        self.enterContext(mock.patch.object(tick.notion_stages, "start_worker"))
        self.enterContext(mock.patch.object(precheck, "run", return_value=(1, "")))

        with mock.patch.object(tick.routines, "advance") as adv, \
                contextlib.redirect_stdout(io.StringIO()):
            cli.main(["tick", "--wake", "review"])
        adv.assert_not_called()

        with mock.patch.object(tick.routines, "advance") as adv, \
                contextlib.redirect_stdout(io.StringIO()):
            cli.main(["tick", "--only", "diff"])
        adv.assert_not_called()

        # Regular tick calls routines.advance; error inside advance does not fail tick
        con = self.db()
        with mock.patch.object(tick.routines, "advance", side_effect=RuntimeError("routine boom")) as adv, \
                contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()) as err:
            cli.main(["tick", "--force"])
        adv.assert_called_once_with(con)
        self.assertIn("routine boom", err.getvalue())
        self.assertEqual(
            [r[0] for r in con.execute("SELECT message FROM events WHERE kind='error'")],
            ["routines: routine boom"],
        )
        self.assertIsNotNone(records.meta_get(con, "automations"))

    def test_cli_routine_subcommands(self):
        con = self.db()
        r = routines.create_routine(
            con,
            name="CLI 테스트",
            prompt="점검하세요",
            schedule_kind="daily",
            schedule_spec={"hour": 9, "minute": 0},
            clock=datetime(2026, 10, 21, 0, 0, tzinfo=timezone.utc),
        )

        def invoke(argv):
            out, err = io.StringIO(), io.StringIO()
            with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
                cli.main(argv)
            return out.getvalue(), err.getvalue()

        out, _ = invoke(["routine", "list", "--json"])
        self.assertEqual(json.loads(out)[0]["id"], r["id"])

        out, _ = invoke(["routine", "show", r["id"]])
        self.assertEqual(json.loads(out)["name"], "CLI 테스트")

        out, _ = invoke(["routine", "disable", r["id"]])
        self.assertIn("disabled", out)
        out, _ = invoke(["routine", "enable", r["id"]])
        self.assertIn("enabled", out)

        with mock.patch.object(runner, "launch", return_value=f"555 {self.tmp / 'cli.log'}"):
            out, _ = invoke(["routine", "run", r["id"], "--json"])
        run_obj = json.loads(out)
        self.assertEqual(run_obj["routine_id"], r["id"])

        out, _ = invoke(["routine", "runs", r["id"], "--json"])
        self.assertEqual(len(json.loads(out)), 1)

        with contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit) as ex:
            cli.main(["routine", "show", "r_missing"])
        self.assertEqual(ex.exception.code, 1)


class ModuleFacadeCompatibilityTest(RoutineTestBase):
    def test_split_modules_match_routines_facade_and_respect_data_patch(self):
        self.assertIs(routines.validate_schedule, routine_schedule.validate_schedule)
        self.assertIs(routines.compute_next_run, routine_schedule.compute_next_run)
        self.assertIs(routines.validate_timezone, routine_schedule.validate_timezone)
        self.assertIs(routines.RoutineError, routine_schedule.RoutineError)
        self.assertIs(routines.RoutineNotFound, routine_schedule.RoutineNotFound)
        self.assertIs(routines.RoutineConflict, routine_schedule.RoutineConflict)

        self.assertIs(routines.validate_agent_config, routine_store.validate_agent_config)
        self.assertIs(routines.list_routines, routine_store.list_routines)
        self.assertIs(routines.get_routine, routine_store.get_routine)
        self.assertIs(routines.create_routine, routine_store.create_routine)
        self.assertIs(routines.update_routine, routine_store.update_routine)
        self.assertIs(routines.set_enabled, routine_store.set_enabled)
        self.assertIs(routines.delete_routine, routine_store.delete_routine)
        self.assertIs(routines.list_runs, routine_store.list_runs)
        self.assertIs(routines.get_run, routine_store.get_run)

        self.assertIs(routines.trigger_run, routine_lifecycle.trigger_run)
        self.assertIs(routines.finalize_running, routine_lifecycle.finalize_running)
        self.assertIs(routines.advance, routine_lifecycle.advance)
        self.assertIs(routines.stop_run, routine_lifecycle.stop_run)
        self.assertIs(routines.read_run_log, routine_lifecycle.read_run_log)

        con = self.db()
        custom_data = self.tmp / "patched-data"
        with mock.patch.object(routines, "DATA", custom_data):
            cwd, add_dirs, repo_name, _ = routine_lifecycle._resolve_execution_context(
                con, {"project_id": None, "repo": None}
            )
        self.assertEqual(cwd, str(custom_data / "routine-work"))
        self.assertEqual(add_dirs, [])
        self.assertIsNone(repo_name)


if __name__ == "__main__":
    unittest.main()
