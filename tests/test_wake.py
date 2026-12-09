"""Event-driven wake signals, debouncing, host/Docker triggers, and pipeline transition hooks."""
import contextlib
import fcntl
import io
import json
import os
import sqlite3
import subprocess
import tempfile
import threading
import time
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest import mock

from ticket_pilot import checks, cli, pipeline, pr_tracking, runner, tick, wake
from ticket_pilot.integrations import github
from ticket_pilot import runtime
from ticket_pilot.storage import config_io
from ticket_pilot.storage import db as storage_db
from ticket_pilot.storage import records
from ticket_pilot.http_api import tickets as http_tickets
from ticket_pilot.storage import connection


class WakeSignalTest(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.db_path = self.tmp / "tp.db"
        self.enterContext(mock.patch.object(runtime, "DB_PATH", self.db_path))
        self.enterContext(mock.patch.object(connection, "_main_connections", {}))
        self.enterContext(mock.patch.dict(os.environ, {"TP_MODE": "host"}))

    def test_normalize_and_coalesce_with_debounce_window(self):
        self.assertEqual(wake.normalize_targets(["release", "dispatch", "review", "dispatch"]), ["dispatch", "review", "release"])
        with self.assertRaises(ValueError):
            wake.normalize_targets([])
        with self.assertRaises(ValueError):
            wake.normalize_targets(["unknown"])

        p1 = wake.request(("review",), reason="r1", base=self.db_path, spawn=False, now_ts=100.0)
        p2 = wake.request(("dispatch", "review"), reason="r2", base=self.db_path, spawn=False, now_ts=100.3)
        self.assertEqual(p2["targets"], ["dispatch", "review"])
        self.assertEqual(p2["reasons"], ["r1", "r2"])
        self.assertEqual(p2["first_at"], 100.0)
        self.assertEqual(p2["last_at"], 100.3)
        self.assertEqual(p2["count"], 2)
        self.assertEqual(p1["count"], 1)

        # Not ready yet before debounce_s=0.5 after last_at and before max_wait_s=1.5 after first_at.
        self.assertFalse(wake.ready(p2, now_ts=100.7))
        self.assertIsNone(wake.consume(base=self.db_path, only_if_ready=True, now_ts=100.7))
        self.assertIsNotNone(wake.peek(base=self.db_path))

        # Ready once debounce_s passes after last_at.
        self.assertTrue(wake.ready(p2, now_ts=100.8))

        # Continuous updates are still capped by max_wait_s from first_at.
        p3 = wake.request(("cleanup",), reason="r3", base=self.db_path, spawn=False, now_ts=101.4)
        self.assertFalse(wake.ready(p3, now_ts=101.45))
        self.assertTrue(wake.ready(p3, now_ts=101.5))
        consumed = wake.consume(base=self.db_path, only_if_ready=True, now_ts=101.5)
        self.assertEqual(consumed["targets"], ["dispatch", "review", "cleanup"])
        self.assertIsNone(wake.peek(base=self.db_path))

    def test_memory_db_is_noop_and_notify_is_best_effort(self):
        mem = sqlite3.connect(":memory:")
        self.addCleanup(mem.close)
        self.assertIsNone(wake.request(("review",), reason="mem", con=mem, spawn=True))
        self.assertIsNone(wake.notify(("review",), reason="mem", con=mem))
        self.assertIsNone(wake.consume(con=mem))
        self.assertIsNone(wake.notify(("invalid-target",), base=self.db_path))
        self.assertFalse(wake.signal_path(base=self.db_path).exists())

    def test_concurrent_requests_preserve_all_targets(self):
        errors = []
        targets = [(t,) for t in wake.TARGETS]

        def worker(i):
            try:
                wake.request(targets[i % len(targets)], reason=f"t{i}", base=self.db_path, spawn=False)
            except BaseException as exc:  # noqa: BLE001
                errors.append(exc)

        threads = [threading.Thread(target=worker, args=(i,)) for i in range(25)]
        for t in threads:
            t.start()
        for t in threads:
            t.join()
        self.assertEqual(errors, [])
        got = wake.consume(base=self.db_path)
        self.assertEqual(got["targets"], list(wake.TARGETS))
        self.assertEqual(got["count"], 25)

    def test_delayed_wakes_partial_consume_and_immediate_override(self):
        # Delayed release wake is not consumed early, while immediate dispatch wake is consumed on its own.
        wake.request(("release",), reason="poll:deploy", base=self.db_path, spawn=False, now_ts=100.0, delay_s=5.0)
        self.assertIsNone(wake.consume(base=self.db_path, only_if_ready=False, now_ts=102.0))
        self.assertAlmostEqual(wake.wait_remaining(wake.peek(base=self.db_path), now_ts=102.0), 3.0)

        wake.request(("dispatch",), reason="http:assign", base=self.db_path, spawn=False, now_ts=102.0)
        self.assertIsNone(wake.consume(base=self.db_path, only_if_ready=True, now_ts=102.1))
        consumed = wake.consume(base=self.db_path, only_if_ready=True, now_ts=102.6)
        self.assertEqual(consumed["targets"], ["dispatch"])
        self.assertEqual(consumed["reasons"], ["http:assign"])
        rem = wake.peek(base=self.db_path)
        self.assertEqual(rem["targets"], ["release"])
        self.assertEqual(rem["reasons"], ["poll:deploy"])
        self.assertEqual(rem["target_reasons"], {"release": ["poll:deploy"]})
        self.assertEqual(rem["due_at"], {"release": 105.0})

        # An immediate request for the same target clears its pending due_at delay.
        wake.request(("release",), reason="http:approve", base=self.db_path, spawn=False, now_ts=103.0)
        self.assertNotIn("due_at", wake.peek(base=self.db_path))
        self.assertEqual(wake.consume(base=self.db_path, only_if_ready=True, now_ts=103.6)["targets"], ["release"])

    def test_adaptive_delay_and_schedule_adaptive_backoff_and_reset(self):
        con = storage_db.db()
        self.addCleanup(connection.close_db, con)
        delays = [wake.schedule_adaptive(con, "deploy", ("release",), "fp1", reason="poll:deploy", now_ts=200.0 + i)
                  for i in range(5)]
        self.assertEqual(delays, [3.0, 5.0, 10.0, 15.0, 15.0])
        self.assertEqual(wake.peek(base=self.db_path)["due_at"]["release"], 203.0)  # earliest due_at kept

        # State fingerprint change resets backoff to 3s.
        self.assertEqual(wake.adaptive_delay(con, "deploy", "fp2"), 3.0)
        # Clearing fingerprint removes adaptive state.
        self.assertIsNone(wake.schedule_adaptive(con, "deploy", ("release",), None, reason="poll:deploy"))
        self.assertEqual(records.meta_get(con, wake.ADAPTIVE_POLL_META_KEY), {})
        wake.consume(base=self.db_path, include_delayed=True)

    def test_review_scope_coalescing_and_widening(self):
        # Scoped review wakes union their targets and ignore unrelated dispatch wakes.
        p1 = wake.request(("review",), reason="ws-set:in-review", base=self.db_path, spawn=False,
                          ticket_gids=["T1"], run_ids=[10])
        self.assertEqual(p1["scope"], {"run_ids": [10], "ticket_gids": ["T1"]})
        p2 = wake.request(("dispatch",), reason="http:assign", base=self.db_path, spawn=False)
        self.assertEqual(p2["scope"], {"run_ids": [10], "ticket_gids": ["T1"]})
        p3 = wake.request(("review",), reason="agent-exit:APP-2", base=self.db_path, spawn=False)
        self.assertEqual(p3["scope"], {"run_ids": [10], "ticket_gids": ["T1"], "ticket_keys": ["APP-2"]})

        # An unscoped review wake widens to a full scan and clears narrow scope.
        p4 = wake.request(("review",), reason="manual", base=self.db_path, spawn=False)
        self.assertTrue(p4["review_full"])
        self.assertNotIn("scope", p4)
        wake.consume(base=self.db_path, include_delayed=True)


class WakeHostAndDockerTest(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.db_path = self.tmp / "tp.db"
        self.enterContext(mock.patch.object(runtime, "DB_PATH", self.db_path))
        self.enterContext(mock.patch.object(connection, "_main_connections", {}))
        self.enterContext(mock.patch.dict(os.environ, {"TP_MODE": "host"}))

    def test_host_watcher_triggers_fast_and_waits_for_running_tick(self):
        stop = threading.Event()
        spawned = []
        gate = threading.Event()

        class FakeProc:
            def __init__(self, release_on_gate=False):
                self.release_on_gate = release_on_gate

            def poll(self):
                if self.release_on_gate and not gate.is_set():
                    return None
                return 0

        def fake_spawn(targets):
            spawned.append((time.monotonic(), list(targets)))
            return FakeProc(release_on_gate=(len(spawned) == 1))

        t0 = time.monotonic()
        watcher = wake.start_watcher(stop, spawn=fake_spawn, base=self.db_path,
                                     debounce_s=0.05, max_wait_s=0.2, poll_s=0.02)
        try:
            # Wait briefly so watcher acquires watcher.lock.
            for _ in range(50):
                if wake.watcher_running(base=self.db_path):
                    break
                time.sleep(0.01)
            self.assertTrue(wake.watcher_running(base=self.db_path))

            # Duplicate watcher exits right away while lock is held.
            dup_stop = threading.Event()
            dup = wake.start_watcher(dup_stop, spawn=fake_spawn, base=self.db_path, poll_s=0.02)
            dup.join(timeout=1.0)
            self.assertFalse(dup.is_alive())

            wake.request(("review",), reason="test1", base=self.db_path, spawn=False)
            for _ in range(100):
                if spawned:
                    break
                time.sleep(0.02)
            self.assertEqual(len(spawned), 1)
            self.assertEqual(spawned[0][1], ["review"])
            self.assertLess(spawned[0][0] - t0, 1.5)

            # While first tick is running, second wake waits instead of spawning concurrently.
            wake.request(("dispatch",), reason="test2", base=self.db_path, spawn=False)
            time.sleep(0.12)
            self.assertEqual(len(spawned), 1)

            # Once first tick finishes, second wake triggers promptly.
            gate.set()
            for _ in range(100):
                if len(spawned) == 2:
                    break
                time.sleep(0.02)
            self.assertEqual(len(spawned), 2)
            self.assertEqual(spawned[1][1], ["dispatch"])
        finally:
            stop.set()
            wake.nudge()
            watcher.join(timeout=2.0)
        self.assertFalse(wake.watcher_running(base=self.db_path))

    def test_cli_wake_spawns_detached_drain_only_on_host_without_watcher(self):
        with mock.patch.object(wake, "spawn_drain") as sd, contextlib.redirect_stdout(io.StringIO()) as out:
            cli.main(["wake", "review", "--reason", "cli-test"])
        sd.assert_called_once_with(base=self.db_path)
        data = json.loads(out.getvalue())
        self.assertEqual(data["targets"], ["review"])
        wake.consume(base=self.db_path)

        # When resident watcher holds watcher_lock, tp wake skips detached spawn.
        with wake.hold_watcher_lock(base=self.db_path):
            with mock.patch.object(wake, "spawn_drain") as sd, contextlib.redirect_stdout(io.StringIO()):
                cli.main(["wake", "dispatch"])
            sd.assert_not_called()
        wake.consume(base=self.db_path)

        # In Docker mode, tp wake never spawns detached drain.
        with mock.patch.dict(os.environ, {"TP_MODE": "docker"}), mock.patch.object(wake, "spawn_drain") as sd, \
                contextlib.redirect_stdout(io.StringIO()):
            cli.main(["wake", "dispatch"])
        sd.assert_not_called()
        wake.consume(base=self.db_path)

    def test_spawn_drain_respects_trigger_lock_and_drain_runs_targeted_tick(self):
        with wake.trigger_lock_path(base=self.db_path).open("a") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
            self.assertIsNone(wake.spawn_drain(base=self.db_path))

        wake.request(("release", "dispatch"), reason="host-cli", base=self.db_path, spawn=False)
        calls = []

        def fake_run_tick(**kw):
            calls.append(kw)
            if len(calls) == 1:
                wake.request(("review",), reason="follow-up", base=self.db_path, spawn=False, now_ts=time.time() - 10)

        ran = wake.drain(base=self.db_path, debounce_s=0.02, max_wait_s=0.05, poll_s=0.01, run_tick=fake_run_tick)
        self.assertEqual(ran, ["dispatch", "release", "review"])
        self.assertEqual(calls, [
            {"wake_targets": ("dispatch", "release"), "wake_only": True},
            {"wake_targets": ("review",), "wake_only": True},
        ])

    def test_host_watcher_waits_while_tick_lock_held(self):
        stop = threading.Event()
        spawned = []

        class DoneProc:
            def poll(self):
                return 0

        tlock = (self.tmp / "tick.lock").open("w")
        self.addCleanup(tlock.close)
        fcntl.flock(tlock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        watcher = wake.start_watcher(stop, spawn=lambda targets: (spawned.append(list(targets)), DoneProc())[1],
                                     base=self.db_path, debounce_s=0.02, max_wait_s=0.05, poll_s=0.02)
        try:
            wake.request(("review",), reason="blocked-by-tick", base=self.db_path, spawn=False)
            time.sleep(0.15)
            self.assertEqual(spawned, [])
            self.assertEqual(wake.peek(base=self.db_path)["targets"], ["review"])

            fcntl.flock(tlock, fcntl.LOCK_UN)
            for _ in range(100):
                if spawned:
                    break
                time.sleep(0.02)
            self.assertEqual(spawned, [["review"]])
        finally:
            stop.set()
            wake.nudge()
            watcher.join(timeout=2.0)

    def test_docker_run_loop_wakes_immediately_without_waiting_periodic_interval(self):
        stop = threading.Event()
        periodic_calls = []
        wake_calls = []

        class DoneProc:
            def poll(self):
                return 0

            def wait(self):
                return 0

        def spawn():
            periodic_calls.append(time.monotonic())
            return DoneProc()

        def spawn_wake(targets):
            wake_calls.append((time.monotonic(), list(targets)))
            if len(wake_calls) >= 1:
                stop.set()
            return DoneProc()

        t = threading.Thread(target=lambda: tick.run_loop(
            stop, spawn, every=60.0, wake_enabled=True, spawn_wake=spawn_wake,
            debounce_s=0.03, max_wait_s=0.1, poll_s=0.02,
        ), daemon=True)
        t.start()
        try:
            for _ in range(50):
                if periodic_calls:
                    break
                time.sleep(0.01)
            self.assertEqual(len(periodic_calls), 1)
            t0 = time.monotonic()
            wake.request(("review",), reason="docker-wake", base=self.db_path, spawn=False)
            t.join(timeout=2.0)
            self.assertFalse(t.is_alive())
            self.assertEqual(len(wake_calls), 1)
            self.assertEqual(wake_calls[0][1], ["review"])
            self.assertLess(wake_calls[0][0] - t0, 1.5)
        finally:
            stop.set()
            wake.nudge()


class PipelineWakeWiringTest(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.db_path = self.tmp / "tp.db"
        self.enterContext(mock.patch.object(runtime, "DB_PATH", self.db_path))
        self.enterContext(mock.patch.object(connection, "_main_connections", {}))
        self.enterContext(mock.patch.dict(os.environ, {"TP_MODE": "host"}))
        self.con = storage_db.db()
        self.addCleanup(self.con.close)

    def _consume_targets(self):
        payload = wake.consume(base=self.db_path)
        return payload["targets"] if payload else None

    def test_http_ticket_mutations_wake_expected_targets(self):
        req = mock.Mock()
        req._send.side_effect = lambda code, body: (code, body)
        with mock.patch.object(http_tickets.P, "assign"), mock.patch.object(http_tickets.P, "set_skip"), \
                mock.patch.object(http_tickets.P, "request_reply"), mock.patch.object(http_tickets.P, "drop"), \
                mock.patch.object(http_tickets.MS, "mark_done"), mock.patch.object(http_tickets.R, "request_approval"), \
                mock.patch.object(http_tickets.R, "override_checks"), mock.patch.object(http_tickets.D, "request_deploy"):
            http_tickets.post_assign(req, {"ticket": "T-1", "repo": "app"})
            self.assertEqual(self._consume_targets(), ["dispatch"])

            http_tickets.post_skip(req, {"ticket": "T-1", "skip": True})
            self.assertEqual(self._consume_targets(), ["cleanup"])
            http_tickets.post_skip(req, {"ticket": "T-1", "skip": False})
            self.assertEqual(self._consume_targets(), ["dispatch"])

            http_tickets.post_reply(req, {"ticket": "T-1", "text": "   "})
            self.assertIsNone(self._consume_targets())
            http_tickets.post_reply(req, {"ticket": "T-1", "text": "go ahead"})
            self.assertEqual(self._consume_targets(), ["dispatch"])

            http_tickets.post_drop(req, {"ticket": "T-1"})
            self.assertEqual(self._consume_targets(), ["dispatch", "cleanup"])

            http_tickets.post_milestone_done(req, {"parent": "P-1", "cancel": True})
            self.assertIsNone(self._consume_targets())
            http_tickets.post_milestone_done(req, {"parent": "P-1", "cancel": False})
            self.assertEqual(self._consume_targets(), ["review", "release"])

            http_tickets.post_approve(req, {"ticket": "T-1", "cancel": True})
            self.assertIsNone(self._consume_targets())
            http_tickets.post_approve(req, {"ticket": "T-1", "cancel": False})
            self.assertEqual(self._consume_targets(), ["release"])

            http_tickets.post_check_override(req, {"ticket": "T-1", "reason": "flaky"})
            self.assertEqual(self._consume_targets(), ["review"])

            http_tickets.post_deploy(req, {"mode": "direct", "ticket": "T-1"})
            self.assertEqual(self._consume_targets(), ["release"])

            http_tickets.post_release_hold(req, {"hold": True})
            self.assertIsNone(self._consume_targets())
            http_tickets.post_release_hold(req, {"hold": False})
            self.assertEqual(self._consume_targets(), ["release"])

    def test_ticket_write_wakes_dispatch_without_polluting_stdout(self):
        doc = {
            "settings": {"asana_enabled": False},
            "project_map": {
                "repos": {"app": {"github": "example/app", "path": str(self.tmp)}},
                "projects": [{"id": "proj", "name": "Demo", "source": "github", "repos": [{"repo": "app", "default": True}]}],
            },
        }
        with self.con:
            config_io.write_config(self.con, doc)
        self.addCleanup(config_io.config_cache_clear)
        out, err = io.StringIO(), io.StringIO()
        with mock.patch.object(github, "gh_api", return_value={"number": 42, "html_url": "https://github.com/example/app/issues/42",
                                                             "labels": [{"name": "tp"}], "assignees": []}), \
                mock.patch("sys.stdout", out), mock.patch("sys.stderr", err):
            cli.main(["ticket", "create", "--project", "proj", "--title", "Fast wake"])
        self.assertEqual(err.getvalue(), "")
        self.assertEqual(len(out.getvalue().splitlines()), 1)
        self.assertTrue(json.loads(out.getvalue())["ok"])
        self.assertEqual(self._consume_targets(), ["dispatch"])

    def test_ws_set_wakes_review_and_conflict_also_wakes_dispatch(self):
        wt = self.tmp / "wt"
        wt.mkdir()
        self.con.execute("INSERT INTO repos(name,path,github) VALUES('app',?,'example/app')", (str(self.tmp),))
        self.con.execute("INSERT INTO tickets(gid,key,name,has_tag,assigned) VALUES('T1','APP-1','task',1,1)")
        rid = self.con.execute("""INSERT INTO runs(ticket_gid,repo,worktree_path,worktree_name,branch,ws_status,state)
                                  VALUES('T1','app',?,'app-1','tp/app-1','in-progress','active')""", (str(wt),)).lastrowid
        self.con.commit()
        with mock.patch.object(pr_tracking, "run", return_value=SimpleNamespace(stdout=f"{wt}\n")), \
                mock.patch.object(pr_tracking, "refresh_prs", return_value=0), \
                contextlib.redirect_stdout(io.StringIO()):
            pipeline.ws_set("in-review", "PR #1 ready", str(wt))
        self.assertEqual(self._consume_targets(), ["review"])

        self.con.execute("""INSERT INTO prs(url,run_id,ticket_gid,repo,github,number,title,state,is_draft,head_sha,mergeable)
                            VALUES('https://github.com/example/app/pull/1',?,'T1','app','example/app',1,'t','OPEN',0,'a','CONFLICTING')""",
                         (rid,))
        self.con.commit()
        with mock.patch.object(pr_tracking, "run", return_value=SimpleNamespace(stdout=f"{wt}\n")), \
                mock.patch.object(pr_tracking, "refresh_prs", return_value=0), \
                contextlib.redirect_stdout(io.StringIO()):
            pipeline.ws_set("in-review", "PR #1 ready", str(wt))
        self.assertEqual(self._consume_targets(), ["dispatch", "review"])

    def test_checks_run_pr_and_review_save_wake_appropriate_targets(self):
        self.con.execute("INSERT INTO repos(name,path,github) VALUES('app',?,'example/app')", (str(self.tmp),))
        self.con.execute("INSERT INTO tickets(gid,key,name,has_tag,assigned,repo_override) VALUES('T1','APP-1','t',1,1,'app')")
        rid = self.con.execute("INSERT INTO runs(ticket_gid,repo,worktree_path,ws_status,state) VALUES('T1','app',?,'in-review','active')",
                               (str(self.tmp),)).lastrowid
        sha = "a" * 40
        pr_url = "https://github.com/example/app/pull/1"
        self.con.execute("INSERT INTO prs(url,run_id,ticket_gid,repo,github,number,state,head_sha,base) VALUES(?,?,?,?,?,1,'OPEN',?,'staging')",
                         (pr_url, rid, "T1", "app", "example/app", sha))
        self.con.commit()

        cfg = {"ci": False, "checks": [{"name": "test", "cmd": "true"}]}
        with mock.patch.object(checks, "pr_checks", return_value=cfg), \
                mock.patch.object(checks, "LOG_DIR", self.tmp / "checks"), \
                mock.patch.object(checks, "run_checks"), \
                mock.patch.object(checks, "settle", side_effect=["fail", "pass"]), \
                contextlib.redirect_stdout(io.StringIO()):
            checks.run_pr(pr_url, sha)
            self.assertEqual(self._consume_targets(), ["dispatch"])
            self.con.execute("DELETE FROM checks")
            self.con.commit()
            checks.run_pr(pr_url, sha)
            self.assertEqual(self._consume_targets(), ["review"])

        body = self.tmp / "review.md"
        body.write_text("looks good")
        for verdict, want in (("approve", ["release"]), ("changes", ["dispatch"]), ("blocked", ["review"])):
            with contextlib.redirect_stdout(io.StringIO()):
                pipeline.review_save(pr_url, sha, verdict, str(body), "summary", post=False)
            self.assertEqual(self._consume_targets(), want)

    def test_checks_tick_ci_failure_wakes_dispatch_once(self):
        self.con.execute("INSERT INTO repos(name,path,github) VALUES('ciapp',?,'example/ciapp')", (str(self.tmp),))
        self.con.execute("INSERT INTO tickets(gid,key,name,has_tag,assigned,repo_override) VALUES('T2','CI-1','t',1,1,'ciapp')")
        rid = self.con.execute("INSERT INTO runs(ticket_gid,repo,worktree_path,ws_status,state) VALUES('T2','ciapp',?,'in-review','active')",
                               (str(self.tmp),)).lastrowid
        sha = "b" * 40
        pr_url = "https://github.com/example/ciapp/pull/2"
        self.con.execute("INSERT INTO prs(url,run_id,ticket_gid,repo,github,number,state,head_sha,base) VALUES(?,?,?,?,?,2,'OPEN',?,'staging')",
                         (pr_url, rid, "T2", "ciapp", "example/ciapp", sha))
        self.con.commit()

        ci_cfg = {"ci": True, "checks": []}
        gh_out = SimpleNamespace(stdout=json.dumps([{"name": "ci", "bucket": "fail", "workflow": "test", "link": "https://ci"}]), stderr="")
        with mock.patch.object(checks, "pr_checks", return_value=ci_cfg), \
                mock.patch.object(checks, "run", return_value=gh_out), \
                contextlib.redirect_stdout(io.StringIO()):
            checks.tick(log=lambda *_: None)
            self.assertEqual(self._consume_targets(), ["dispatch"])
            # Second tick with same already-settled failure does not re-wake dispatch.
            checks.tick(log=lambda *_: None)
            self.assertIsNone(self._consume_targets())

    def test_runner_exit_wrapper_writes_wake_signal_without_polluting_logs(self):
        popen = subprocess.Popen

        def run_wrapper(*args, **kwargs):
            proc = popen(*args, **kwargs)
            proc.wait(timeout=10)
            return proc

        with mock.patch.object(runner, "LOGS", self.tmp / "agents"), \
                mock.patch.object(runner, "command", return_value=["sh", "-c", "echo 'agent answer'; exit 0"]), \
                mock.patch.object(runner, "gh_env", side_effect=lambda env, **_: env), \
                mock.patch("ticket_pilot.accounts.agent_env", return_value={}), \
                mock.patch.object(subprocess, "Popen", side_effect=run_wrapper), \
                wake.hold_watcher_lock(base=self.db_path):
            handle = runner.launch(str(self.tmp), "prompt", "ticket-wake", setup="echo setup",
                                   agent={"tool": "claude"}, capture_final=True, wake_targets=("review",))

        self.assertEqual(runner.agent_state(handle), (False, 0))
        self.assertEqual(runner.last_message(handle, final_only=True), "agent answer")
        log_text = runner.log_path(handle).read_text()
        self.assertNotIn("TP_WAKE", log_text)
        payload = wake.consume(base=self.db_path)
        self.assertIsNotNone(payload)
        self.assertEqual(payload["targets"], ["review"])
        self.assertEqual(payload["reasons"], ["agent-exit:ticket-wake"])
