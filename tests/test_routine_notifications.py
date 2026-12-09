"""Tests for routine inbox notifications and finalize_running event/notification hooks."""
from __future__ import annotations

import tempfile
import unittest
from datetime import datetime, timezone
from pathlib import Path
from unittest import mock

from ticket_pilot import notifications as N, routines, runner
from ticket_pilot import runtime
from ticket_pilot.storage import config_io
from ticket_pilot.storage import db as storage_db
from ticket_pilot.storage import connection


class RoutineNotificationTest(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.db_path = self.tmp / "data" / "tp.db"
        self.data_dir = self.tmp / "data"
        self.enterContext(mock.patch.object(runtime, "DB_PATH", self.db_path))
        self.enterContext(mock.patch.object(runtime, "DATA", self.data_dir))
        self.enterContext(mock.patch.object(routines, "DATA", self.data_dir))
        self.enterContext(mock.patch.object(connection, "_main_connections", {}))
        config_io.config_cache_clear()
        self.addCleanup(config_io.config_cache_clear)
        self.con = storage_db.db()
        self.addCleanup(connection.close_db, self.con)

    def _insert_routine_and_run(self, *, routine_id="r_demo", name="일일 점검", notify_mode="always",
                                status="completed", summary="첫 줄 요약", output="첫 줄 요약\n상세 내용", error=None):
        ts = "2026-10-21T09:00:00+00:00"
        self.con.execute(
            """INSERT INTO routines
               (id, name, description, enabled, schedule_kind, schedule_spec, timezone,
                prompt, timeout_min, notify_mode, created_at, updated_at)
               VALUES (?,?,?,?,?,?,?,?,?,?,?,?)
               ON CONFLICT(id) DO UPDATE SET
                 name=excluded.name,
                 notify_mode=excluded.notify_mode,
                 updated_at=excluded.updated_at""",
            (routine_id, name, "", 1, "daily", '{"hour":9,"minute":0}', "Asia/Seoul",
             "점검", 30, notify_mode, ts, ts),
        )
        run_id = self.con.execute(
            """INSERT INTO routine_runs(routine_id, trigger, status, started_at, finished_at, summary, output, error)
               VALUES (?,?,?,?,?,?,?,?)""",
            (routine_id, "manual", status, ts, ts, summary, output, error),
        ).lastrowid
        self.con.commit()
        routine = self.con.execute("SELECT * FROM routines WHERE id=?", (routine_id,)).fetchone()
        run = self.con.execute("SELECT * FROM routine_runs WHERE id=?", (run_id,)).fetchone()
        return dict(routine), dict(run)

    def _alerts(self):
        return self.con.execute(
            "SELECT * FROM notifications WHERE kind IN ('routine_done', 'routine_failed') ORDER BY id ASC"
        ).fetchall()

    def test_notify_mode_policies_and_titles(self):
        # always: completed (even with [NO_ALERT]), failed, timeout notify; stopped is skipped
        r_always, run_ok = self._insert_routine_and_run(
            routine_id="r_always", name="아침 점검", notify_mode="always",
            status="completed", summary="변경 없음", output="변경 없음\n[NO_ALERT]",
        )
        nid = N.routine(self.con, r_always, run_ok)
        self.assertIsInstance(nid, int)

        _, run_fail = self._insert_routine_and_run(
            routine_id="r_always", name="아침 점검", notify_mode="always",
            status="failed", summary="실행 실패", error="종료 코드 2\nfatal: bad ref",
        )
        N.routine(self.con, r_always, run_fail)

        _, run_to = self._insert_routine_and_run(
            routine_id="r_always", name="아침 점검", notify_mode="always",
            status="timeout", summary="제한 시간 초과", error="제한 시간(30분)을 초과해 중단했어요",
        )
        N.routine(self.con, r_always, run_to)

        _, run_stop = self._insert_routine_and_run(
            routine_id="r_always", name="아침 점검", notify_mode="always",
            status="stopped", summary="사용자가 중지했어요", output="",
        )
        self.assertIsNone(N.routine(self.con, r_always, run_stop))
        self.assertEqual(
            self.con.execute("SELECT notify_skipped FROM routine_runs WHERE id=?", (run_stop["id"],)).fetchone()[0],
            1,
        )

        # running status is ignored without error
        _, run_running = self._insert_routine_and_run(
            routine_id="r_always", name="아침 점검", notify_mode="always",
            status="running", summary=None, output=None,
        )
        self.assertIsNone(N.routine(self.con, r_always, run_running))

        alerts = self._alerts()
        self.assertEqual([(a["kind"], a["priority"], a["title"]) for a in alerts], [
            ("routine_done", "info", "[자동화] 아침 점검 완료"),
            ("routine_failed", "urgent", "[자동화 실패] 아침 점검"),
            ("routine_failed", "urgent", "[자동화 시간 초과] 아침 점검"),
        ])
        self.assertEqual(alerts[0]["href"], f"#automations/r_always/runs/{run_ok['id']}")
        self.assertEqual(alerts[0]["body"], "변경 없음")
        self.assertIn("종료 코드 2", alerts[1]["body"])
        self.assertIn("실행 실패", alerts[1]["body"])
        self.assertIn("제한 시간(30분)", alerts[2]["body"])

    def test_on_error_on_change_and_never_policies(self):
        # on_error: skips completed, notifies on failed and timeout
        r_err, run_err_ok = self._insert_routine_and_run(
            routine_id="r_err", name="에러 감시", notify_mode="on_error",
            status="completed", summary="정상", output="정상",
        )
        self.assertIsNone(N.routine(self.con, r_err, run_err_ok))
        self.assertEqual(
            self.con.execute("SELECT notify_skipped FROM routine_runs WHERE id=?", (run_err_ok["id"],)).fetchone()[0],
            1,
        )
        _, run_err_fail = self._insert_routine_and_run(
            routine_id="r_err", name="에러 감시", notify_mode="on_error",
            status="failed", summary="크래시", error="종료 코드 1",
        )
        self.assertIsNotNone(N.routine(self.con, r_err, run_err_fail))

        # on_change: skips completed with [NO_ALERT], notifies when marker absent or on error
        r_chg, run_chg_no = self._insert_routine_and_run(
            routine_id="r_chg", name="변경 감시", notify_mode="on_change",
            status="completed", summary="변화 없음", output="변화 없음\n[NO_ALERT]\n",
        )
        self.assertIsNone(N.routine(self.con, r_chg, run_chg_no))
        self.assertEqual(
            self.con.execute("SELECT notify_skipped FROM routine_runs WHERE id=?", (run_chg_no["id"],)).fetchone()[0],
            1,
        )
        _, run_chg_yes = self._insert_routine_and_run(
            routine_id="r_chg", name="변경 감시", notify_mode="on_change",
            status="completed", summary="새 이슈 2건", output="새 이슈 2건\n#12, #13",
        )
        self.assertIsNotNone(N.routine(self.con, r_chg, run_chg_yes))
        _, run_chg_fail = self._insert_routine_and_run(
            routine_id="r_chg", name="변경 감시", notify_mode="on_change",
            status="failed", summary="오류", output="[NO_ALERT]", error="종료 코드 3",
        )
        self.assertIsNotNone(N.routine(self.con, r_chg, run_chg_fail))

        # never: skips completed, failed, and timeout
        r_never, run_nv_ok = self._insert_routine_and_run(
            routine_id="r_never", name="조용한 루틴", notify_mode="never",
            status="completed", summary="완료", output="완료",
        )
        _, run_nv_fail = self._insert_routine_and_run(
            routine_id="r_never", name="조용한 루틴", notify_mode="never",
            status="failed", summary="실패", error="종료 코드 1",
        )
        _, run_nv_to = self._insert_routine_and_run(
            routine_id="r_never", name="조용한 루틴", notify_mode="never",
            status="timeout", summary="시간 초과", error="제한 시간 초과",
        )
        self.assertIsNone(N.routine(self.con, r_never, run_nv_ok))
        self.assertIsNone(N.routine(self.con, r_never, run_nv_fail))
        self.assertIsNone(N.routine(self.con, r_never, run_nv_to))
        for rid in (run_nv_ok["id"], run_nv_fail["id"], run_nv_to["id"]):
            self.assertEqual(
                self.con.execute("SELECT notify_skipped FROM routine_runs WHERE id=?", (rid,)).fetchone()[0],
                1,
            )

        self.assertEqual(len(self._alerts()), 3)

    def test_unread_format_and_href_encoding(self):
        r, run = self._insert_routine_and_run(
            routine_id="r_a/b c", name="특수문자 루틴", notify_mode="always",
            status="completed", summary="요약입니다", output="요약입니다",
        )
        nid = N.routine(self.con, r, run, ts="2026-10-21T09:05:00+00:00")
        self.con.commit()

        with mock.patch.object(N, "db", return_value=self.con):
            self.assertEqual(N.unread_count(), 1)
            items = N.unread()
            self.assertEqual(len(items), 1)
            self.assertEqual(items[0], {
                "id": nid,
                "ts": "2026-10-21T09:05:00+00:00",
                "kind": "routine_done",
                "priority": "info",
                "ticket_gid": None,
                "title": "[자동화] 특수문자 루틴 완료",
                "body": "요약입니다",
                "href": f"#automations/r_a%2Fb%20c/runs/{run['id']}",
                "ticket_key": None,
                "ticket_url": None,
            })
            N.read(nid)
            self.assertEqual(N.unread_count(), 0)
            self.assertEqual(N.unread(), [])

    def test_finalize_running_creates_notifications_and_routine_events(self):
        t0 = datetime(2026, 10, 21, 9, 0, tzinfo=timezone.utc)
        t1 = datetime(2026, 10, 21, 9, 1, tzinfo=timezone.utc)
        r_always = routines.create_routine(
            self.con, name="항상 알림", prompt="점검", schedule_kind="interval",
            schedule_spec={"every_min": 60}, notify_mode="always", clock=t0,
        )
        r_change = routines.create_routine(
            self.con, name="변경 알림", prompt="점검", schedule_kind="interval",
            schedule_spec={"every_min": 60}, notify_mode="on_change", clock=t0,
        )
        r_err = routines.create_routine(
            self.con, name="오류 알림", prompt="점검", schedule_kind="interval",
            schedule_spec={"every_min": 60}, notify_mode="on_error", clock=t0,
        )

        with mock.patch.object(runner, "launch", side_effect=[
            f"101 {self.tmp / 'a.log'}",
            f"102 {self.tmp / 'b.log'}",
            f"103 {self.tmp / 'c.log'}",
        ]):
            run_a = routines.trigger_run(self.con, r_always["id"], trigger="manual", clock=t0)
            run_b = routines.trigger_run(self.con, r_change["id"], trigger="manual", clock=t0)
            run_c = routines.trigger_run(self.con, r_err["id"], trigger="manual", clock=t0)

        # Output > 200KB ending in [NO_ALERT] must still suppress notification for on_change after truncation.
        huge_no_alert = "특이사항 없음.\n" + ("가" * 100_000) + "\n[NO_ALERT]\n"

        def fake_state(handle):
            if handle.startswith("103 "):
                return (False, 2)
            return (False, 0)

        def fake_msg(handle, _limit):
            if handle.startswith("101 "):
                return "PR 3건 열려 있음"
            if handle.startswith("102 "):
                return huge_no_alert
            return ""

        with mock.patch.object(runner, "agent_state", side_effect=fake_state), \
                mock.patch.object(runner, "window", return_value=(t0.timestamp(), t1.timestamp())), \
                mock.patch.object(runner, "last_message", side_effect=fake_msg), \
                mock.patch.object(runner, "turn_usage", return_value=(1, 2, 3, 4, 10)):
            fin = routines.finalize_running(self.con, clock=t1)
            # Second call is a no-op and must not duplicate alerts/events.
            fin_again = routines.finalize_running(self.con, clock=t1)

        self.assertEqual(len(fin), 3)
        self.assertEqual(fin_again, [])

        alerts = self._alerts()
        self.assertEqual(
            [(a["kind"], a["priority"], a["title"], a["href"]) for a in alerts],
            [
                ("routine_done", "info", "[자동화] 항상 알림 완료", f"#automations/{r_always['id']}/runs/{run_a['id']}"),
                ("routine_failed", "urgent", "[자동화 실패] 오류 알림", f"#automations/{r_err['id']}/runs/{run_c['id']}"),
            ],
        )
        self.assertTrue(routines.get_run(self.con, run_b["id"])["notify_skipped"])

        routine_events = self.con.execute(
            "SELECT message FROM events WHERE kind='routine' ORDER BY id ASC"
        ).fetchall()
        msgs = [r["message"] for r in routine_events]
        self.assertTrue(any(f"routine {r_always['id']} (항상 알림): completed" in m for m in msgs))
        self.assertTrue(any(f"routine {r_change['id']} (변경 알림): completed" in m for m in msgs))
        self.assertTrue(any(f"routine {r_err['id']} (오류 알림): failed" in m for m in msgs))

    def test_trigger_run_launch_failure_respects_notify_mode(self):
        t0 = datetime(2026, 10, 21, 9, 0, tzinfo=timezone.utc)
        r_err = routines.create_routine(
            self.con, name="시작 실패 루틴", prompt="점검", schedule_kind="interval",
            schedule_spec={"every_min": 60}, notify_mode="on_error", clock=t0,
        )
        r_never = routines.create_routine(
            self.con, name="무알림 실패 루틴", prompt="점검", schedule_kind="interval",
            schedule_spec={"every_min": 60}, notify_mode="never", clock=t0,
        )
        with mock.patch.object(runner, "launch", side_effect=RuntimeError("cli missing\ndetail line")):
            with self.assertRaises(routines.RoutineError):
                routines.trigger_run(self.con, r_err["id"], trigger="manual", clock=t0)
            with self.assertRaises(routines.RoutineError):
                routines.trigger_run(self.con, r_never["id"], trigger="manual", clock=t0)

        alerts = self._alerts()
        self.assertEqual(len(alerts), 1)
        self.assertEqual((alerts[0]["kind"], alerts[0]["priority"]), ("routine_failed", "urgent"))
        self.assertEqual(alerts[0]["title"], "[자동화 실패] 시작 실패 루틴")
        self.assertEqual(alerts[0]["body"], "cli missing\ndetail line")
        never_run = routines.list_runs(self.con, r_never["id"])[0]
        self.assertTrue(never_run["notify_skipped"])


if __name__ == "__main__":
    unittest.main()
