"""Tick policy, CLI exit codes, in-process prechecks, lock separation, and persisted automation state."""
import contextlib
import errno
import fcntl
import io
import json
import os
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from datetime import datetime, timedelta, timezone
from pathlib import Path
from unittest import mock

from ticket_pilot import accounts, automation, cli, config as G, gardener, maintenance, metrics_usage, precheck, review, runner, tick, wake
from ticket_pilot import runtime
from ticket_pilot.storage import config_io
from ticket_pilot.storage import db as storage_db
from ticket_pilot.storage import records
from ticket_pilot.storage import connection


AT = datetime(2026, 10, 21, 9, 0, tzinfo=timezone.utc)
IDS = [row[0] for row in automation.AUTOMATIONS]


class ScheduleTest(unittest.TestCase):
    def setUp(self):
        self.runner = mock.Mock(spec=["agent_state", "started_at", "stop"])
        self.runner.agent_state.return_value = (True, None)
        self.runner.started_at.return_value = AT.timestamp()
        self.precheck = mock.Mock(return_value=1)
        self.launch = mock.Mock(return_value="new-handle")
        self.on_timeout = mock.Mock()

    def advance(self, snapshot, history=(), *, only=(), force=False, wake=(),
                review_max_parallel=1, review_targets=None):
        return automation.advance(snapshot, history, only=only, force=force, wake=wake, clock=lambda: AT,
                                  runner=self.runner, precheck=self.precheck, launch=self.launch,
                                  on_timeout=self.on_timeout, review_max_parallel=review_max_parallel,
                                  review_targets=review_targets)

    def test_due_at_interval_minus_thirty_seconds_and_explicit_selection(self):
        last = (AT - timedelta(seconds=270)).isoformat()
        snapshot = {"automations": [{"id": aid, "lastRunAt": last} for aid in IDS]}
        snapshot["automations"][1]["lastRunAt"] = (AT - timedelta(seconds=269)).isoformat()
        self.advance(snapshot)
        self.assertEqual(self.precheck.call_args_list, [mock.call("dispatch"), mock.call("cleanup")])
        self.assertEqual(snapshot["automations"][0]["lastRunAt"], last)
        self.precheck.reset_mock()

        self.advance(snapshot, force=True)
        self.assertEqual(self.precheck.call_args_list, [mock.call(aid) for aid in IDS])
        self.precheck.reset_mock()
        self.advance(snapshot, only=["diff", "review"], force=True)
        self.assertEqual(self.precheck.call_args_list, [mock.call("review"), mock.call("diff")])

    def test_wake_runs_requested_automations_without_waiting_for_interval(self):
        recent = (AT - timedelta(seconds=10)).isoformat()
        snapshot = {"automations": [{"id": aid, "lastRunAt": recent} for aid in IDS]}
        self.advance(snapshot, wake=("review", "dispatch"))
        self.assertEqual(self.precheck.call_args_list, [mock.call("dispatch"), mock.call("review")])

    def test_running_step_blocks_relaunch_and_finished_steps_update_history_even_when_excluded(self):
        snapshot = {"items": [{"automationId": aid, "usageSummary": {"handle": aid, "knownRuns": 1}}
                              for aid in IDS]}
        history = [{"handle": aid, "status": "running"} for aid in IDS]
        self.runner.agent_state.side_effect = [(True, None), (True, None), (False, 0), (False, 7), (False, 0)]
        self.runner.started_at.side_effect = [AT.timestamp() - 3600, None, None, None, None]

        result, history = self.advance(snapshot, history, only=["dispatch", "review"], force=True)

        self.runner.stop.assert_not_called()
        self.precheck.assert_not_called()
        self.launch.assert_not_called()
        self.assertEqual([row["status"] for row in history], ["running", "running", "completed", "failed (7)", "completed"])
        self.assertEqual([row["usageSummary"] for row in result["items"]], [
            {"handle": "dispatch", "knownRuns": 1}, {"handle": "review", "knownRuns": 1},
            {"knownRuns": 1, "lastRunStatus": "completed"}, {"knownRuns": 1, "lastRunStatus": "failed (7)"},
            {"knownRuns": 1, "lastRunStatus": "completed"},
        ])

    def test_timed_out_step_stops_before_the_next_precheck_and_relaunch(self):
        calls = mock.Mock()
        calls.attach_mock(self.runner.stop, "stop")
        calls.attach_mock(self.on_timeout, "on_timeout")
        calls.attach_mock(self.precheck, "precheck")
        calls.attach_mock(self.launch, "launch")
        self.runner.started_at.return_value = AT.timestamp() - 3601
        self.precheck.return_value = 0
        snapshot = {"items": [{"automationId": "review", "usageSummary": {"handle": "old-handle", "knownRuns": 3}}]}
        history = [{"handle": str(i), "status": "completed"} for i in range(45)]
        history.append({"handle": "old-handle", "status": "running"})

        result, history = self.advance(snapshot, history, only=["review"])

        self.assertEqual(calls.mock_calls, [mock.call.stop("old-handle"), mock.call.on_timeout("review"),
                                           mock.call.precheck("review"), mock.call.launch("review", "automation_review.md")])
        self.assertEqual(result["items"][1]["usageSummary"],
                         {"handle": "new-handle", "knownRuns": 4, "lastRunStatus": "running"})
        self.assertEqual(len(history), 40)
        self.assertEqual(history[0]["handle"], "7")
        self.assertEqual([(row["handle"], row["status"]) for row in history[-2:]],
                         [("old-handle", "failed (None)"), ("new-handle", "running")])

    def test_parallel_review_respects_max_parallel_and_deduplicates_pr_head(self):
        pr1 = {"pr_url": "https://github.com/o/r/pull/1", "head_sha": "1" * 40, "ticket": "APP-1"}
        pr2 = {"pr_url": "https://github.com/o/r/pull/2", "head_sha": "2" * 40, "ticket": "APP-2"}
        pr3 = {"pr_url": "https://github.com/o/r/pull/3", "head_sha": "3" * 40, "ticket": "APP-3"}
        queue = [pr1, pr2, pr3]
        self.precheck.return_value = 0
        self.launch.side_effect = ["h1", "h2", "h3"]

        # Slot cap = 2: launches PR1 and PR2 only.
        snap, hist = self.advance({}, only=["review"], force=True, review_max_parallel=2, review_targets=lambda: queue)
        self.assertEqual(self.launch.call_args_list, [
            mock.call("review", "automation_review.md", pr1),
            mock.call("review", "automation_review.md", pr2),
        ])
        rev_sum = snap["items"][1]["usageSummary"]
        self.assertEqual(rev_sum["lastRunStatus"], "running")
        self.assertEqual(rev_sum["knownRuns"], 2)
        self.assertEqual(rev_sum["handles"], [
            {"handle": "h1", "pr_url": pr1["pr_url"], "head_sha": pr1["head_sha"], "ticket": "APP-1"},
            {"handle": "h2", "pr_url": pr2["pr_url"], "head_sha": pr2["head_sha"], "ticket": "APP-2"},
        ])

        # Both alive -> slots == 0, precheck must not run.
        self.precheck.reset_mock()
        self.launch.reset_mock()
        self.runner.agent_state.side_effect = [(True, None), (True, None)]
        self.runner.started_at.side_effect = [AT.timestamp(), AT.timestamp()]
        snap, hist = self.advance(snap, hist, only=["review"], force=True, review_max_parallel=2,
                                  review_targets=lambda: queue)
        self.precheck.assert_not_called()
        self.launch.assert_not_called()

        # PR1 finishes while PR2 is still running -> PR1 reaped, PR2 deduplicated, PR3 launches in freed slot.
        self.runner.agent_state.side_effect = [(False, 0), (True, None)]
        self.runner.started_at.side_effect = [AT.timestamp(), AT.timestamp()]
        snap, hist = self.advance(snap, hist, only=["review"], force=True, review_max_parallel=2,
                                  review_targets=lambda: [pr2, pr3])
        self.precheck.assert_called_once_with("review")
        self.launch.assert_called_once_with("review", "automation_review.md", pr3)
        rev_sum = snap["items"][1]["usageSummary"]
        self.assertEqual(rev_sum["lastRunStatus"], "running")
        self.assertEqual(rev_sum["knownRuns"], 3)
        self.assertEqual([e["handle"] for e in rev_sum["handles"]], ["h2", "h3"])
        self.assertEqual([(r["handle"], r["status"]) for r in hist], [
            ("h1", "completed"), ("h2", "running"), ("h3", "running"),
        ])

        # With a free slot and only in-flight PR2 in queue, no duplicate process is launched.
        self.precheck.reset_mock()
        self.launch.reset_mock()
        self.runner.agent_state.side_effect = [(True, None), (False, 0)]
        self.runner.started_at.side_effect = [AT.timestamp(), AT.timestamp()]
        snap, hist = self.advance(snap, hist, only=["review"], force=True, review_max_parallel=2,
                                  review_targets=lambda: [pr2])
        self.precheck.assert_called_once_with("review")
        self.launch.assert_not_called()
        self.assertEqual([e["handle"] for e in snap["items"][1]["usageSummary"]["handles"]], ["h2"])
        self.assertEqual(snap["items"][1]["usageSummary"]["lastRunStatus"], "running")

    def test_parallel_review_reaps_timed_out_handle_individually_and_uses_freed_slot(self):
        pr1 = {"pr_url": "https://github.com/o/r/pull/1", "head_sha": "1" * 40, "ticket": "APP-1"}
        pr2 = {"pr_url": "https://github.com/o/r/pull/2", "head_sha": "2" * 40, "ticket": "APP-2"}
        pr3 = {"pr_url": "https://github.com/o/r/pull/3", "head_sha": "3" * 40, "ticket": "APP-3"}
        snapshot = {"items": [{"automationId": "review", "usageSummary": {
            "knownRuns": 2,
            "lastRunStatus": "running",
            "handles": [
                {"handle": "h1", "pr_url": pr1["pr_url"], "head_sha": pr1["head_sha"], "ticket": "APP-1"},
                {"handle": "h2", "pr_url": pr2["pr_url"], "head_sha": pr2["head_sha"], "ticket": "APP-2"},
            ],
        }}]}
        history = [
            {"automationId": "review", "handle": "h1", "status": "running"},
            {"automationId": "review", "handle": "h2", "status": "running"},
        ]
        self.runner.agent_state.side_effect = [(True, None), (True, None)]
        self.runner.started_at.side_effect = [AT.timestamp() - 3601, AT.timestamp() - 60]
        self.precheck.return_value = 0
        self.launch.return_value = "h3"

        snap, hist = self.advance(snapshot, history, only=["review"], force=True, review_max_parallel=2,
                                  review_targets=lambda: [pr2, pr3])

        self.runner.stop.assert_called_once_with("h1")
        self.on_timeout.assert_called_once_with("review")
        self.launch.assert_called_once_with("review", "automation_review.md", pr3)
        self.assertEqual([e["handle"] for e in snap["items"][1]["usageSummary"]["handles"]], ["h2", "h3"])
        self.assertEqual([(r["handle"], r["status"]) for r in hist], [
            ("h1", "failed (None)"), ("h2", "running"), ("h3", "running"),
        ])

    def test_parallel_review_keeps_running_status_when_precheck_skips_with_active_handle(self):
        pr1 = {"pr_url": "https://github.com/o/r/pull/1", "head_sha": "1" * 40}
        snapshot = {"items": [{"automationId": "review", "usageSummary": {
            "knownRuns": 1,
            "lastRunStatus": "running",
            "handles": [{"handle": "h1", "pr_url": pr1["pr_url"], "head_sha": pr1["head_sha"]}],
        }}]}
        self.runner.agent_state.return_value = (True, None)
        self.runner.started_at.return_value = AT.timestamp()
        self.precheck.return_value = 1

        snap, _ = self.advance(snapshot, [], only=["review"], force=True, review_max_parallel=2,
                               review_targets=lambda: [])
        self.precheck.assert_called_once_with("review")
        self.assertEqual(snap["items"][1]["usageSummary"]["lastRunStatus"], "running")
        self.assertEqual(len(snap["items"][1]["usageSummary"]["handles"]), 1)


class CliTest(unittest.TestCase):
    def setUp(self):
        self.data = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.enterContext(mock.patch.object(runtime, "DB_PATH", self.data / "tp.db"))
        self.enterContext(mock.patch.object(connection, "_main_connections", {}))
        self.enterContext(mock.patch.object(tick, "DATA", self.data))
        self.enterContext(mock.patch.object(runtime, "DATA", self.data))
        self.enterContext(mock.patch.dict(os.environ, {"TP_MODE": ""}))

    def db(self):
        con = storage_db.db()
        self.addCleanup(connection.close_db, con)
        return con

    def precheck_exit(self, aid):
        with contextlib.redirect_stdout(io.StringIO()) as out, contextlib.redirect_stderr(io.StringIO()) as err, \
                self.assertRaises(SystemExit) as exit_status:
            cli.main([f"precheck-{aid}"])
        return exit_status.exception.code, out.getvalue(), err.getvalue()

    def test_precheck_exit_codes_and_stdout(self):
        for aid, name, output in (("dispatch", "dispatch", "triage needed: {}\n"),
                                  ("review", "review", "review queue: {}\n"),
                                  ("diff", "diff", ""),
                                  ("cleanup", "cleanup_worktrees", "cleanup queue: {}\n"),
                                  ("gardener", "gardener", "gardener queue: {}\n")):
            for count in (0, 1):
                with self.subTest(aid=aid, count=count), mock.patch.object(precheck, name, return_value=count):
                    self.assertEqual(self.precheck_exit(aid), (1 - count, output.format(count), ""))

    def test_precheck_error_exit_preserves_traceback_and_event_name(self):
        con = self.db()
        with mock.patch.object(precheck, "dispatch", side_effect=RuntimeError("sync failed")):
            code, out, err = self.precheck_exit("dispatch")
        self.assertEqual((code, out), (2, ""))
        self.assertIn("RuntimeError: sync failed", err)
        self.assertEqual([tuple(row) for row in con.execute("SELECT kind, message FROM events")],
                         [("error", "cmd_precheck_dispatch: sync failed")])

    def test_dispatch_and_review_keep_deterministic_step_order(self):
        con = self.db()
        calls = mock.Mock()
        for module, name in ((precheck.ticket_sync, "sync"), (precheck.pipeline, "scan"),
                             (precheck.milestone, "tick"), (precheck.release, "process_approvals"),
                             (precheck.deploy, "deploy_tick"), (precheck.release, "release_tick"),
                             (precheck, "dispatch_tickets"), (precheck.pipeline, "triage_list"),
                             (precheck.track, "track_deploys"), (precheck.checks, "tick"),
                             (precheck.pipeline, "review_queue")):
            label = f"{module.__name__.split('.')[-1]}_{name}"
            patched = self.enterContext(mock.patch.object(module, name, return_value=[]))
            calls.attach_mock(patched, label)
        calls.milestone_tick.side_effect = RuntimeError("milestone failed")
        calls.track_track_deploys.side_effect = RuntimeError("tracking failed")
        steps = [mock.call.milestone_tick(), mock.call.release_process_approvals(),
                 mock.call.deploy_deploy_tick(), mock.call.release_release_tick()]

        code, _, err = self.precheck_exit("dispatch")
        self.assertEqual(code, 1)
        self.assertIn("RuntimeError: milestone failed", err)
        self.assertEqual(calls.mock_calls, [mock.call.ticket_sync_sync(), *steps, mock.call.precheck_dispatch_tickets(),
                                           mock.call.pipeline_triage_list(mark=False)])
        calls.reset_mock()
        code, _, err = self.precheck_exit("review")
        self.assertEqual(code, 1)
        self.assertIn("RuntimeError: tracking failed", err)
        self.assertEqual(calls.mock_calls, [mock.call.pipeline_scan(), *steps, mock.call.track_track_deploys(),
                                           mock.call.checks_tick(), mock.call.pipeline_review_queue()])
        self.assertEqual([r[0] for r in con.execute("SELECT message FROM events ORDER BY id")],
                         ["milestones: milestone failed", "milestones: milestone failed", "track: tracking failed"])

    def test_tick_runs_in_process_prechecks_records_errors_and_starts_maintenance_after_unlock(self):
        con = self.db()
        clock = self.enterContext(mock.patch.object(tick, "datetime"))
        clock.now.return_value = AT
        launch = self.enterContext(mock.patch.object(tick.runner, "launch", return_value=f"123 {self.data / 'review.log'}"))
        notion_worker = self.enterContext(mock.patch.object(tick.notion_stages, "start_worker"))
        lock_free_on_maintenance = []

        def fake_start_maintenance():
            with (self.data / "tick.lock").open("w") as lk:
                fcntl.flock(lk, fcntl.LOCK_EX | fcntl.LOCK_NB)
                lock_free_on_maintenance.append(True)

        maint = self.enterContext(mock.patch.object(tick, "start_maintenance", side_effect=fake_start_maintenance))
        seen_release_states = []

        def fake_precheck(aid, *, release_state=None):
            self.assertFalse(con.in_transaction)
            seen_release_states.append(release_state)
            if aid == "dispatch":
                print("a" * 310)
                return 1, ""
            if aid == "review":
                return 0, "review queue: 1"
            if aid == "diff":
                raise RuntimeError("diff crashed")
            if aid == "cleanup":
                return 3, "cleanup queue: 0"
            return 1, "gardener queue: 0"

        review_item = {
            "pr_url": "https://github.com/org/app/pull/1",
            "head_sha": "a" * 40,
            "ticket": "APP-1",
            "ticket_gid": "T-1",
            "number": 1,
        }
        with mock.patch.object(precheck, "run", side_effect=fake_precheck) as run_fn, \
                mock.patch.object(tick.review, "review_queue", return_value=[review_item]), \
                mock.patch.object(tick.subprocess, "run") as cold_subproc, \
                contextlib.redirect_stdout(io.StringIO()) as out, contextlib.redirect_stderr(io.StringIO()) as err:
            cli.main(["tick", "--force"])

        cold_subproc.assert_not_called()
        self.assertEqual(run_fn.call_count, 5)
        self.assertTrue(all(rs is seen_release_states[0] for rs in seen_release_states))
        self.assertEqual(out.getvalue().splitlines(), [
            "dispatch: precheck exit 1 " + "a" * 300,
            "review: precheck exit 0 review queue: 1",
            "diff: precheck exit 2",
            "cleanup: precheck exit 3 cleanup queue: 0",
            "gardener: precheck exit 1 gardener queue: 0",
        ])
        self.assertIn("RuntimeError: diff crashed", err.getvalue())
        expected_prompt = review.render_review_prompt((runtime.ROOT / "prompts/automation_review.md").read_text(), review_item)
        launch.assert_called_once_with(str(runtime.ROOT), expected_prompt,
                                       "auto-review", role="review", wake_targets=("review",))
        handle = launch.return_value
        notion_worker.assert_called_once_with(con)
        maint.assert_called_once_with()
        self.assertEqual(lock_free_on_maintenance, [True])
        self.assertEqual(con.execute("SELECT handle, kind, ticket_gid FROM metric_agent_runs").fetchone()[:],
                         (handle, "review", "T-1"))
        self.assertEqual([tuple(r) for r in con.execute("SELECT kind, message FROM events")],
                         [("error", "precheck-diff: diff crashed")])
        snapshot = records.meta_get(con, "automations")
        self.assertEqual(snapshot, {
            "automations": [{"id": aid, "name": name, "rrule": f"{every}분마다", "enabled": True,
                             "lastRunAt": AT.isoformat(), "nextRunAt": (AT + timedelta(minutes=every)).isoformat()}
                            for aid, name, _, every in automation.AUTOMATIONS],
            "items": [{"automationId": aid, "usageSummary": summary} for aid, summary in zip(IDS, [
                {"knownRuns": 0, "lastRunStatus": "skipped_precheck"},
                {"knownRuns": 1, "handles": [{
                    "handle": handle,
                    "pr_url": review_item["pr_url"],
                    "head_sha": review_item["head_sha"],
                    "ticket": "APP-1",
                }], "lastRunStatus": "running"},
                {"knownRuns": 0, "lastRunStatus": "precheck failed (2)"},
                {"knownRuns": 0, "lastRunStatus": "precheck failed (3)"},
                {"knownRuns": 0, "lastRunStatus": "skipped_precheck"},
            ])],
            "captured_at": AT.isoformat(),
        })
        self.assertEqual(records.meta_get(con, "automation_runs"), [
            {"automationId": "review", "name": "ticket-pilot: PR review", "startedAt": AT.isoformat(),
             "status": "running", "handle": handle, "prUrl": review_item["pr_url"], "headSha": review_item["head_sha"]},
        ])

    def test_release_steps_deduplicated_within_single_tick_and_recovers_if_dispatch_fails(self):
        con = self.db()
        rel_calls = []

        def fake_release_steps():
            rel_calls.append("release")

        self.enterContext(mock.patch.object(tick, "start_maintenance"))
        self.enterContext(mock.patch.object(tick.notion_stages, "start_worker"))
        self.enterContext(mock.patch.object(precheck, "release_steps", side_effect=fake_release_steps))
        self.enterContext(mock.patch.object(precheck.ticket_sync, "sync"))
        self.enterContext(mock.patch.object(precheck, "dispatch_tickets"))
        self.enterContext(mock.patch.object(precheck.pipeline, "triage_list", return_value=[]))
        self.enterContext(mock.patch.object(precheck.pipeline, "scan"))
        self.enterContext(mock.patch.object(precheck.track, "track_deploys"))
        self.enterContext(mock.patch.object(precheck.checks, "tick"))
        self.enterContext(mock.patch.object(precheck.pipeline, "review_queue", return_value=[]))
        self.enterContext(mock.patch.object(precheck.diffs, "precheck", return_value=False))
        self.enterContext(mock.patch.object(precheck.cleanup, "cleanup_scan"))
        self.enterContext(mock.patch.object(precheck.cleanup, "cleanup_queue", return_value=[]))
        self.enterContext(mock.patch.object(precheck, "gardener", return_value=0))

        with contextlib.redirect_stdout(io.StringIO()):
            cli.main(["tick", "--force"])
        self.assertEqual(len(rel_calls), 1)

        rel_calls.clear()
        with mock.patch.object(precheck.ticket_sync, "sync", side_effect=RuntimeError("sync down")), \
                contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
            cli.main(["tick", "--force"])
        self.assertEqual(len(rel_calls), 1)
        self.assertEqual(con.execute("SELECT message FROM events").fetchone()[0], "precheck-dispatch: sync down")

    def test_maintenance_lock_does_not_block_tick_and_tick_does_not_block_maintenance(self):
        self.db()
        rel_calls = []
        self.enterContext(mock.patch.object(precheck, "release_steps", side_effect=lambda: rel_calls.append(1)))
        self.enterContext(mock.patch.object(tick.notion_stages, "start_worker"))
        maint_spawn = self.enterContext(mock.patch.object(tick, "start_maintenance"))

        with (self.data / "maintenance.lock").open("w") as mlock:
            fcntl.flock(mlock, fcntl.LOCK_EX | fcntl.LOCK_NB)
            cli.main(["tick", "--wake", "release"])
        self.assertEqual(rel_calls, [1])
        maint_spawn.assert_not_called()

        with mock.patch.object(tick.chat, "compact_idle") as compact, \
                mock.patch.object(tick.update, "record_installed"), \
                mock.patch.object(tick.update, "check_latest", return_value=None) as upd, \
                mock.patch.object(tick.update, "auto_update"), \
                mock.patch.object(tick.metrics_usage, "collect") as mu, \
                mock.patch.object(tick.metrics_ci, "collect") as mci:
            with (self.data / "tick.lock").open("w") as tlock:
                fcntl.flock(tlock, fcntl.LOCK_EX | fcntl.LOCK_NB)
                cli.main(["tick", "--maintenance"])
        compact.assert_called_once()
        upd.assert_called_once()
        mu.assert_called_once()
        mci.assert_called_once()

    def test_duplicate_tick_requeues_wake_and_docker_maintenance_skips_database(self):
        with mock.patch.object(tick, "db") as db, contextlib.redirect_stdout(io.StringIO()) as out:
            with (self.data / "tick.lock").open("w") as lock:
                fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
                cli.main(["tick", "--wake", "review"])
            self.assertEqual(out.getvalue(), "tick: another tick is running\n")
            self.assertEqual(wake.peek(base=self.data / "tp.db")["targets"], ["review"])
            wake.consume(base=self.data / "tp.db")
            status = self.data / "state" / "status.json"
            status.parent.mkdir()
            status.write_text(json.dumps({"state": "switching", "heartbeat": AT.timestamp()}))
            with mock.patch.dict(os.environ, {"TP_MODE": "docker", "TP_DOCKER_UPDATE_DIR": str(self.data)}):
                cli.main(["tick", "--force"])
            self.assertEqual(out.getvalue(), "tick: another tick is running\n")
            db.assert_not_called()

    def test_wait_maintenance_waits_for_release_and_times_out(self):
        self.assertTrue(tick.wait_maintenance(timeout=0.1, poll=0.01))

        lock_path = self.data / "maintenance.lock"
        lock_file = lock_path.open("w")
        fcntl.flock(lock_file, fcntl.LOCK_EX | fcntl.LOCK_NB)
        release = threading.Timer(0.08, lock_file.close)
        release.start()
        try:
            self.assertTrue(tick.wait_maintenance(timeout=2.0, poll=0.02))
        finally:
            release.cancel()
            lock_file.close()

        with lock_path.open("w") as held:
            fcntl.flock(held, fcntl.LOCK_EX | fcntl.LOCK_NB)
            self.assertFalse(tick.wait_maintenance(timeout=0.08, poll=0.02))

        sleeps = []
        clock = iter([0.0, 0.0, 0.5, 0.75])
        with mock.patch.object(maintenance, "maintenance_running", side_effect=[True, True, True, False]), \
                mock.patch.object(maintenance.time, "monotonic", side_effect=lambda: next(clock)), \
                mock.patch.object(maintenance.time, "sleep", side_effect=sleeps.append):
            self.assertTrue(tick.wait_maintenance(timeout=0.75, poll=0.5))
        self.assertEqual(sleeps, [0.5, 0.25])

    def test_maintenance_skips_when_docker_switching(self):
        status = self.data / "state" / "status.json"
        status.parent.mkdir()
        status.write_text(json.dumps({"state": "switching", "heartbeat": time.time()}))
        with mock.patch.dict(os.environ, {"TP_MODE": "docker", "TP_DOCKER_UPDATE_DIR": str(self.data)}), \
                mock.patch.object(tick, "db") as db, \
                mock.patch.object(tick.subprocess, "Popen") as popen:
            self.assertIsNone(tick.start_maintenance())
            popen.assert_not_called()
            self.assertFalse((self.data / "maintenance.lock").exists())

            cli.main(["tick", "--maintenance"])
            db.assert_not_called()
            self.assertFalse((self.data / "maintenance.lock").exists())

            rfd, wfd = os.pipe()
            os.close(wfd)
            with mock.patch.dict(os.environ, {"TP_MAINT_LOCK_FD": str(rfd)}):
                tick.run_maintenance()
            db.assert_not_called()
            with self.assertRaises(OSError) as err:
                os.fstat(rfd)
            self.assertEqual(err.exception.errno, errno.EBADF)

    def test_run_tick_drains_newly_arrived_wakes_within_same_tick(self):
        self.db()
        seen = []
        self.enterContext(mock.patch.object(tick.notion_stages, "start_worker"))

        def fake_precheck(aid, *, release_state=None):
            seen.append(aid)
            if aid == "dispatch":
                wake.request(("review",), reason="mid-tick", base=self.data / "tp.db", spawn=False)
            return 1, ""

        with mock.patch.object(precheck, "run", side_effect=fake_precheck), \
                contextlib.redirect_stdout(io.StringIO()):
            tick.run_tick(wake_targets=("dispatch",), wake_only=True)
        self.assertEqual(seen, ["dispatch", "review"])
        self.assertIsNone(wake.peek(base=self.data / "tp.db"))

    def test_tick_only_preserves_unrelated_pending_wake(self):
        self.db()
        wake.request(("review",), reason="keep-me", base=self.data / "tp.db", spawn=False)
        self.enterContext(mock.patch.object(tick, "start_maintenance"))
        self.enterContext(mock.patch.object(tick.notion_stages, "start_worker"))
        with mock.patch.object(precheck, "run", return_value=(1, "")) as run_fn, \
                contextlib.redirect_stdout(io.StringIO()):
            cli.main(["tick", "--only", "diff"])
        run_fn.assert_called_once()
        self.assertEqual(wake.peek(base=self.data / "tp.db")["targets"], ["review"])

    def test_tick_exception_leaves_previous_snapshot_and_releases_tick_lock(self):
        con = self.db()
        snapshot = {"captured_at": AT.isoformat(), "automations": [], "items": []}
        history = [{"status": "completed"}]
        records.meta_set(con, "automations", snapshot)
        records.meta_set(con, "automation_runs", history)
        con.commit()
        with mock.patch.object(tick.automation, "advance", side_effect=RuntimeError("boom")), \
                mock.patch.object(tick, "start_maintenance") as maint:
            with self.assertRaises(RuntimeError):
                cli.main(["tick", "--only", "diff"])
            maint.assert_not_called()
        self.assertEqual(records.meta_get(con, "automations"), snapshot)
        self.assertEqual(records.meta_get(con, "automation_runs"), history)
        with (self.data / "tick.lock").open("w") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)

    def test_run_tick_leaves_future_delayed_wake_intact(self):
        self.db()
        self.enterContext(mock.patch.object(tick.notion_stages, "start_worker"))
        wake.request(("release",), reason="poll:deploy", base=self.data / "tp.db", spawn=False, delay_s=30.0)
        with mock.patch.object(precheck, "run", return_value=(1, "")) as run_fn, \
                contextlib.redirect_stdout(io.StringIO()):
            tick.run_tick(wake_targets=("dispatch",), wake_only=True)
        run_fn.assert_called_once()
        # Delayed release wake was not consumed early during run_tick or its drain passes.
        pending = wake.peek(base=self.data / "tp.db")
        self.assertIsNotNone(pending)
        self.assertEqual(pending["targets"], ["release"])

    def test_poll_only_wake_fast_paths_skip_unrelated_work(self):
        with mock.patch.object(precheck.milestone, "tick") as ms_tick, \
                mock.patch.object(precheck.release, "process_approvals") as approvals, \
                mock.patch.object(precheck.deploy, "deploy_tick") as dep_tick, \
                mock.patch.object(precheck.release, "release_tick") as rel_tick:
            state = {"done": False}
            ctx = {"reasons": ["poll:deploy", "http:assign"],
                   "target_reasons": {"release": ["poll:deploy"], "dispatch": ["http:assign"]}}
            precheck._run_release(state, wake_context=ctx)
            # A second call in the same tick is deduplicated via poll_done.
            precheck._run_release(state, wake_context=ctx)
            ms_tick.assert_not_called()
            approvals.assert_called_once()
            dep_tick.assert_called_once()
            rel_tick.assert_called_once()
            self.assertFalse(state["done"])
            self.assertTrue(state["poll_done"])

        with mock.patch.object(precheck.pipeline, "scan") as scan, \
                mock.patch.object(precheck, "_run_release") as run_rel, \
                mock.patch.object(precheck.track, "track_deploys") as track_fn, \
                mock.patch.object(precheck.checks, "tick") as chk_tick, \
                mock.patch.object(precheck.pipeline, "review_queue", return_value=[]):
            precheck.review(wake_context={
                "reasons": ["poll:ci-pending", "http:assign"],
                "target_reasons": {"review": ["poll:ci-pending"], "dispatch": ["http:assign"]},
                "scope": {"ticket_gids": ["T-1"], "run_ids": [7]},
            })
        scan.assert_called_once_with(ticket_gids=["T-1"], run_ids=[7], ticket_keys=None)
        run_rel.assert_not_called()
        track_fn.assert_not_called()
        chk_tick.assert_called_once_with(force_ci=False, ticket_gids=["T-1"], run_ids=[7])

        # agent-exit:<KEY> wakes scope checks.tick by ticket_keys as well.
        with mock.patch.object(precheck.pipeline, "scan") as scan, \
                mock.patch.object(precheck, "_run_release"), \
                mock.patch.object(precheck.track, "track_deploys"), \
                mock.patch.object(precheck.checks, "tick") as chk_tick, \
                mock.patch.object(precheck.pipeline, "review_queue", return_value=[]):
            precheck.review(wake_context={
                "reasons": ["agent-exit:APP-1"],
                "target_reasons": {"review": ["agent-exit:APP-1"]},
                "scope": {"ticket_keys": ["APP-1"]},
            })
        chk_tick.assert_called_once_with(force_ci=True, ticket_keys=["APP-1"])

    def test_tick_gardener_launch_connects_schedule_log_and_duration(self):
        con = self.db()
        repo_dir = self.data / "app"
        repo_dir.mkdir()
        doc = config_io.effective_config({
            "settings": {"garden": {"enabled": True}},
            "project_map": {
                "repos": {"app": {"path": str(repo_dir), "github": "org/app", "garden": {"enabled": True}}},
            },
        })
        G.save(con, doc, actor="test")

        db_path = self.data / "tp.db"
        procs: list[subprocess.Popen] = []
        real_popen = subprocess.Popen

        def capture_popen(*args, **kwargs):
            proc = real_popen(*args, **kwargs)
            procs.append(proc)
            return proc

        cmd = [
            sys.executable,
            "-c",
            (
                "import subprocess, sys, time; "
                "time.sleep(0.05); "
                "sys.exit(subprocess.run([sys.executable, '-m', 'ticket_pilot.cli', "
                "'gardener', 'record', '--repo', 'app', '--note', 'tick-sched', '--json']).returncode)"
            ),
        ]
        with mock.patch.object(runner, "LOGS", self.data / "agents"), \
                mock.patch.object(runner, "settings", return_value={"agent": "claude", "owner_name": "Tester"}), \
                mock.patch.object(runner, "asana_rules", return_value=""), \
                mock.patch.object(runner, "gh_env", side_effect=lambda env, **_: env), \
                mock.patch.object(accounts, "agent_env", return_value={}), \
                mock.patch.object(runner, "command", return_value=cmd), \
                mock.patch.object(runner.subprocess, "Popen", side_effect=capture_popen), \
                mock.patch.dict(os.environ, {"TP_DB": str(db_path), "PYTHONPATH": str(runtime.ROOT)}):
            handle = tick._launch(con, "gardener", "automation_gardener.md")
        self.assertEqual(len(procs), 1)
        self.assertEqual(procs[0].wait(timeout=10), 0)
        self.assertEqual(runner.agent_state(handle), (False, 0))

        runs = gardener.list_runs(con, repo="app")
        self.assertEqual(len(runs), 1)
        run = runs[0]
        self.assertEqual(run["trigger"], "schedule")
        self.assertEqual(run["handle"], handle)
        self.assertEqual(run["log_path"], str(runner.log_path(handle)))
        self.assertGreater(run["duration_s"], 0.0)
        log_tail = gardener.read_run_log(con, run["id"])
        self.assertEqual(log_tail["log_path"], str(runner.log_path(handle)))
        self.assertIn("tick-sched", log_tail["stdout"])

    def test_parallel_review_tick_launches_per_pr_and_records_metric_review_tokens(self):
        con = self.db()
        repo_dir = self.data / "app"
        repo_dir.mkdir()
        doc = config_io.effective_config({
            "settings": {"review": {"max_rework_rounds": 3, "max_parallel": 2}},
            "project_map": {"repos": {"app": {"path": str(repo_dir), "github": "org/app"}}},
        })
        G.save(con, doc, actor="test")
        storage_db.load_map(con)

        ts = AT.isoformat(timespec="seconds")
        for idx in (1, 2):
            gid = f"T-{idx}"
            key = f"APP-{idx}"
            pr_url = f"https://github.com/org/app/pull/{idx}"
            sha = str(idx) * 40
            con.execute(
                "INSERT INTO tickets(gid,key,name,url,stage) VALUES(?,?,?,?,?)",
                (gid, key, f"Task {idx}", f"https://example.test/{gid}", "pr_open"),
            )
            cur = con.execute(
                "INSERT INTO runs(ticket_gid,repo,worktree_path,branch,state,ws_status,created_at,updated_at) "
                "VALUES(?,?,?,?,?,?,?,?)",
                (gid, "app", str(repo_dir), f"tp/app-{idx}", "active", "in-review", ts, ts),
            )
            con.execute(
                "INSERT INTO prs(url,ticket_gid,run_id,repo,github,number,title,state,head_sha,base,updated_at) "
                "VALUES(?,?,?,?,?,?,?,?,?,?,?)",
                (pr_url, gid, cur.lastrowid, "app", "org/app", idx, f"PR {idx}", "OPEN", sha, "staging", ts),
            )
        con.commit()

        # review_queue(pr_url=...) filters to a single PR.
        with mock.patch.object(review.RC, "prepare_review_context", return_value=None):
            single = review.review_queue(con, pr_url="https://github.com/org/app/pull/2")
        self.assertEqual([item["pr_url"] for item in single], ["https://github.com/org/app/pull/2"])

        log1 = self.data / "auto-review-1.log"
        log2 = self.data / "auto-review-2.log"
        launched_prompts: list[str] = []
        handles = iter([f"1001 {log1}", f"1002 {log2}"])

        def fake_launch(cwd, prompt, tag, **kwargs):
            launched_prompts.append(prompt)
            h = next(handles)
            p = Path(h.split(" ", 1)[1])
            p.write_text("ok")
            Path(f"{p}.json").write_text(json.dumps({"started": AT.timestamp(), "agent": "codex"}))
            return h

        self.enterContext(mock.patch.object(tick, "start_maintenance"))
        self.enterContext(mock.patch.object(tick.notion_stages, "start_worker"))
        with mock.patch.object(precheck, "run", return_value=(0, "review queue: 2")), \
                mock.patch.object(review.RC, "prepare_review_context", return_value=None), \
                mock.patch.object(tick.runner, "launch", side_effect=fake_launch), \
                contextlib.redirect_stdout(io.StringIO()):
            tick.run_tick(only=("review",), force=True)

        self.assertEqual(len(launched_prompts), 2)
        self.assertIn("--pr https://github.com/org/app/pull/1", launched_prompts[0])
        self.assertNotIn("https://github.com/org/app/pull/2", launched_prompts[0])
        self.assertIn("--pr https://github.com/org/app/pull/2", launched_prompts[1])
        self.assertNotIn("https://github.com/org/app/pull/1", launched_prompts[1])

        # Simulate review 1 calling review-start, review 2 finishing without review-start (falls back to ticket_gid).
        with mock.patch.dict(os.environ, {"TP_AGENT": "auto-review", "TP_REVIEW_LOG": str(log1)}):
            metrics_usage.start_review(con, "https://github.com/org/app/pull/1")
        for p in (log1, log2):
            Path(f"{p}.exit").write_text("0\n")

        def fake_measure(log, meta, start, end, boundaries=(), owners=(), decode_zst=True):
            counts = (100, 200, 50, 25) if log == log1 else (300, 400, 60, 40)
            shares = {owner: counts for owner in owners}
            return "codex", counts, 3, [0, 0, 0], shares, 0, 0

        with mock.patch.object(metrics_usage.runner, "running", return_value=False), \
                mock.patch.object(metrics_usage, "measure", side_effect=fake_measure):
            metrics_usage.collect(con)

        rows = dict(con.execute("SELECT ticket_gid, tokens FROM metric_review_tokens ORDER BY ticket_gid").fetchall())
        self.assertEqual(rows, {"T-1": 375, "T-2": 800})
