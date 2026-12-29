"""Tests for background jobs and flock-based resource locking (`tp job`)."""
from __future__ import annotations

import io
import json
import os
from pathlib import Path
import signal
import sqlite3
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from unittest import mock

from ticket_pilot import cleanup, jobs
from ticket_pilot.storage import schema

ROOT = Path(__file__).resolve().parent.parent
TP_BIN = str(ROOT / "bin" / "tp")


def _wait_until(predicate, *, timeout: float = 5.0, interval: float = 0.02) -> bool:
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if predicate():
            return True
        time.sleep(interval)
    return bool(predicate())


class JobsEngineTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name).resolve()
        self.jobs_dir = self.root / "jobs"
        self.work_dir = self.root / "work"
        self.work_dir.mkdir()
        self._started_ids: list[str] = []
        self.addCleanup(self._cleanup_jobs)

    def _cleanup_jobs(self) -> None:
        for job_id in self._started_ids:
            try:
                jobs.stop_job(job_id, base=self.jobs_dir, grace=0.1)
            except jobs.JobError:
                pass

    def _start(self, cmd: list[str], **kwargs) -> dict:
        kwargs.setdefault("base", self.jobs_dir)
        kwargs.setdefault("cwd", self.work_dir)
        meta = jobs.start_job(cmd, **kwargs)
        self._started_ids.append(meta["job_id"])
        return meta

    def test_run_wait_exit_code_and_combined_logs(self):
        ok_job = self._start(
            [
                sys.executable,
                "-c",
                "import sys; print('out-1'); print('err-2', file=sys.stderr); print('out-3')",
            ],
            name="ok-job",
        )
        self.assertEqual(ok_job["name"], "ok-job")
        self.assertEqual(ok_job["cwd"], str(self.work_dir))
        self.assertIn(ok_job["state"], ("running", "completed"))
        self.assertTrue(Path(ok_job["log_path"]).is_file())

        done, timed_out = jobs.wait_job(ok_job["job_id"], timeout=10, base=self.jobs_dir)
        self.assertFalse(timed_out)
        self.assertEqual(done["state"], "completed")
        self.assertEqual(done["exit_code"], 0)
        full_log = jobs.read_log_tail(done["log_path"])
        self.assertIn("out-1", full_log)
        self.assertIn("err-2", full_log)
        self.assertIn("out-3", full_log)
        self.assertEqual(len(jobs.read_log_tail(done["log_path"], tail=2).splitlines()), 2)

        fail_job = self._start(
            [sys.executable, "-c", "import sys; print('boom'); sys.exit(42)"],
            name="fail-job",
        )
        failed, timed_out = jobs.wait_job("fail-job", timeout=10, base=self.jobs_dir)
        self.assertFalse(timed_out)
        self.assertEqual(failed["job_id"], fail_job["job_id"])
        self.assertEqual(failed["state"], "failed")
        self.assertEqual(failed["exit_code"], 42)

        missing_job = self._start(["definitely-nonexistent-tp-job-binary-xyz"], name="missing-bin")
        missing, timed_out = jobs.wait_job(missing_job["job_id"], timeout=10, base=self.jobs_dir)
        self.assertFalse(timed_out)
        self.assertEqual(missing["state"], "failed")
        self.assertEqual(missing["exit_code"], 127)

    def test_lock_serializes_jobs_and_allows_distinct_locks_concurrently(self):
        gate = self.work_dir / "gate"
        timeline = self.work_dir / "timeline.txt"
        started_flag = self.work_dir / "j1.started"
        script = (
            "import pathlib, sys, time\n"
            "tag, tl, gate, flag = sys.argv[1:5]\n"
            "with open(tl, 'a', encoding='utf-8') as f:\n"
            "    f.write(f'{tag}:start\\n')\n"
            "if flag != '-':\n"
            "    pathlib.Path(flag).write_text('1')\n"
            "if gate != '-':\n"
            "    while not pathlib.Path(gate).exists():\n"
            "        time.sleep(0.02)\n"
            "with open(tl, 'a', encoding='utf-8') as f:\n"
            "    f.write(f'{tag}:end\\n')\n"
        )
        j1 = self._start(
            [sys.executable, "-c", script, "j1", str(timeline), str(gate), str(started_flag)],
            name="lock-1",
            lock="e2e/db",
        )
        self.assertEqual(j1["state"], "running")
        self.assertTrue(_wait_until(started_flag.exists, timeout=5.0))

        j2 = self._start(
            [sys.executable, "-c", script, "j2", str(timeline), "-", "-"],
            name="lock-2",
            lock="e2e/db",
        )
        self.assertEqual(j2["state"], "waiting_lock")

        # Distinct lock key should run immediately without waiting for j1.
        other = self._start(
            [sys.executable, "-c", "print('independent')"],
            name="other-lock",
            lock="e2e-db",
        )
        other_done, other_to = jobs.wait_job(other["job_id"], timeout=5, base=self.jobs_dir)
        self.assertFalse(other_to)
        self.assertEqual(other_done["exit_code"], 0)
        # j2 must still be waiting while j1 holds the lock.
        self.assertEqual(jobs.resolve_job(j2["job_id"], base=self.jobs_dir)["state"], "waiting_lock")

        gate.write_text("go")
        d1, to1 = jobs.wait_job(j1["job_id"], timeout=10, base=self.jobs_dir)
        d2, to2 = jobs.wait_job(j2["job_id"], timeout=10, base=self.jobs_dir)
        self.assertFalse(to1)
        self.assertFalse(to2)
        self.assertEqual(d1["exit_code"], 0)
        self.assertEqual(d2["exit_code"], 0)
        self.assertEqual(timeline.read_text(encoding="utf-8").splitlines(), ["j1:start", "j1:end", "j2:start", "j2:end"])
        self.assertNotEqual(jobs.lock_slug("e2e/db"), jobs.lock_slug("e2e-db"))
        self.assertNotIn("/", jobs.lock_slug("../../etc/passwd"))

    def test_lock_auto_handoff_when_holder_is_sigkilled(self):
        ready = self.work_dir / "holder.ready"
        holder = self._start(
            [
                sys.executable,
                "-c",
                f"import pathlib, time; pathlib.Path({str(ready)!r}).write_text('1')\n"
                "while True: time.sleep(0.05)",
            ],
            name="holder",
            lock="crash-handoff",
        )
        self.assertTrue(
            _wait_until(
                lambda: ready.exists()
                and isinstance(jobs.resolve_job(holder["job_id"], base=self.jobs_dir).get("child_pid"), int),
                timeout=5.0,
            )
        )
        holder_live = jobs.resolve_job(holder["job_id"], base=self.jobs_dir)
        child_pid = holder_live["child_pid"]

        waiter = self._start(
            [sys.executable, "-c", "print('acquired-after-crash')"],
            name="waiter",
            lock="crash-handoff",
        )
        self.assertEqual(waiter["state"], "waiting_lock")

        # Hard-killing only the wrapper must NOT break mutual exclusion while the child still runs.
        os.kill(holder["pid"], signal.SIGKILL)
        self.assertTrue(_wait_until(lambda: not _pid_alive(holder["pid"]), timeout=3.0))
        self.assertEqual(jobs.resolve_job(waiter["job_id"], base=self.jobs_dir)["state"], "waiting_lock")
        self.assertEqual(jobs.resolve_job(holder["job_id"], base=self.jobs_dir)["state"], "running")

        # Once the child process is also SIGKILL'd, OS releases flock immediately and waiter proceeds.
        os.killpg(child_pid, signal.SIGKILL)
        self.assertTrue(_wait_until(lambda: not _pid_alive(child_pid), timeout=3.0))

        waiter_done, timed_out = jobs.wait_job(waiter["job_id"], timeout=10, base=self.jobs_dir)
        self.assertFalse(timed_out)
        self.assertEqual(waiter_done["state"], "completed")
        self.assertEqual(waiter_done["exit_code"], 0)
        self.assertIn("acquired-after-crash", jobs.read_log_tail(waiter_done["log_path"]))

        # Reconciling holder reports failed (not stuck running).
        holder_after = jobs.resolve_job(holder["job_id"], base=self.jobs_dir)
        self.assertEqual(holder_after["state"], "failed")
        self.assertNotEqual(holder_after["exit_code"], 0)

    def test_wait_lock_timeout_returns_124(self):
        ready = self.work_dir / "busy.ready"
        holder = self._start(
            [
                sys.executable,
                "-c",
                f"import pathlib, time; pathlib.Path({str(ready)!r}).write_text('1')\n"
                "while True: time.sleep(0.05)",
            ],
            name="lock-holder",
            lock="busy-key",
        )
        self.assertTrue(_wait_until(ready.exists, timeout=5.0))

        waiter = self._start(
            [sys.executable, "-c", "print('should-not-run')"],
            name="lock-timeout",
            lock="busy-key",
            wait_lock=0.15,
        )
        done, timed_out = jobs.wait_job(waiter["job_id"], timeout=10, base=self.jobs_dir)
        self.assertFalse(timed_out)
        self.assertEqual(done["state"], "timeout")
        self.assertEqual(done["exit_code"], 124)
        self.assertIn("timed out waiting for lock", jobs.read_log_tail(done["log_path"]))
        jobs.stop_job(holder["job_id"], base=self.jobs_dir, grace=0.2)

    def test_command_timeout_and_wait_timeout(self):
        # Command execution timeout kills the child and returns 124.
        slow = self._start(
            [sys.executable, "-c", "import time\nwhile True: time.sleep(0.05)"],
            name="cmd-timeout",
            timeout=0.25,
        )
        done, wait_timed_out = jobs.wait_job(slow["job_id"], timeout=10, base=self.jobs_dir)
        self.assertFalse(wait_timed_out)
        self.assertEqual(done["state"], "timeout")
        self.assertEqual(done["exit_code"], 124)

        # wait_job --timeout returns timed_out=True without killing the job.
        sleeper = self._start(
            [sys.executable, "-c", "import time\nwhile True: time.sleep(0.05)"],
            name="wait-timeout-target",
        )
        snap, wait_timed_out = jobs.wait_job(sleeper["job_id"], timeout=0.15, base=self.jobs_dir)
        self.assertTrue(wait_timed_out)
        self.assertEqual(snap["state"], "running")
        stopped = jobs.stop_job(sleeper["job_id"], base=self.jobs_dir, grace=0.2)
        self.assertEqual(stopped["state"], "stopped")

    def test_stop_kills_sigterm_ignoring_process_group_and_waiting_lock_job(self):
        child_pid_file = self.work_dir / "grandchild.pid"
        stubborn_script = (
            "import pathlib, signal, subprocess, sys, time\n"
            "signal.signal(signal.SIGTERM, signal.SIG_IGN)\n"
            "gc = subprocess.Popen([sys.executable, '-c', 'import signal, time; "
            "signal.signal(signal.SIGTERM, signal.SIG_IGN); time.sleep(60)'])\n"
            f"pathlib.Path({str(child_pid_file)!r}).write_text(str(gc.pid))\n"
            "while True: time.sleep(0.05)\n"
        )
        stubborn = self._start([sys.executable, "-c", stubborn_script], name="stubborn")
        self.assertTrue(
            _wait_until(
                lambda: child_pid_file.is_file() and child_pid_file.read_text(encoding="utf-8").strip().isdigit(),
                timeout=5.0,
            )
        )
        gc_pid = int(child_pid_file.read_text(encoding="utf-8").strip())

        stopped = jobs.stop_job(stubborn["job_id"], base=self.jobs_dir, grace=0.2)
        self.assertEqual(stopped["state"], "stopped")
        self.assertTrue(
            _wait_until(
                lambda: not _pid_alive(gc_pid),
                timeout=3.0,
            ),
            f"grandchild {gc_pid} should be terminated with its process group",
        )

        # Stopping a waiting_lock job exits cleanly without acquiring the lock.
        ready = self.work_dir / "stop-wait.ready"
        holder = self._start(
            [
                sys.executable,
                "-c",
                f"import pathlib, time; pathlib.Path({str(ready)!r}).write_text('1')\n"
                "while True: time.sleep(0.05)",
            ],
            lock="stop-wait-lock",
        )
        self.assertTrue(_wait_until(ready.exists, timeout=5.0))
        waiter = self._start(
            [sys.executable, "-c", "print('never')"],
            name="waiting-to-stop",
            lock="stop-wait-lock",
        )
        self.assertEqual(waiter["state"], "waiting_lock")
        stopped_waiter = jobs.stop_job("waiting-to-stop", base=self.jobs_dir, grace=0.2)
        self.assertEqual(stopped_waiter["state"], "stopped")
        jobs.stop_job(holder["job_id"], base=self.jobs_dir, grace=0.2)

    def test_logs_follow_streams_until_completion(self):
        gate = self.work_dir / "log.gate"
        script = (
            "import pathlib, sys, time\n"
            "print('line-1', flush=True)\n"
            f"while not pathlib.Path({str(gate)!r}).exists(): time.sleep(0.02)\n"
            "print('line-2', flush=True)\n"
        )
        job = self._start([sys.executable, "-c", script], name="stream-job")
        buf = io.StringIO()
        done_evt = threading.Event()

        def follower():
            try:
                jobs.stream_logs(job["job_id"], follow=True, base=self.jobs_dir, out=buf)
            finally:
                done_evt.set()

        t = threading.Thread(target=follower, daemon=True)
        t.start()
        self.assertTrue(_wait_until(lambda: "line-1" in buf.getvalue(), timeout=5.0))
        gate.write_text("release")
        self.assertTrue(done_evt.wait(timeout=5.0))
        self.assertEqual(buf.getvalue().splitlines(), ["line-1", "line-2"])

    def test_secret_env_vars_are_stripped_and_caller_path_preserved(self):
        custom_bin = self.work_dir / "custom-bin"
        custom_bin.mkdir()
        custom_env = dict(os.environ)
        for key in jobs.SECRET_ENV:
            custom_env[key] = f"secret-val-{key}"
        custom_env["TP_JOB_TEST_SAFE"] = "visible-value"
        custom_env["PATH"] = f"{custom_bin}{os.pathsep}{os.environ.get('PATH', '')}"

        job = self._start(
            [
                sys.executable,
                "-c",
                "import json, os; print(json.dumps({k: os.environ.get(k) for k in "
                "['TP_JOB_TEST_SAFE', 'PATH', 'ASANA_PAT', 'GITHUB_TOKEN', 'GH_TOKEN', 'TP_DB', "
                "'TP_PORT', 'TP_HOST', 'CLAUDE_CODE_OAUTH_TOKEN', 'ANTHROPIC_API_KEY']}))",
            ],
            env=custom_env,
        )
        done, timed_out = jobs.wait_job(job["job_id"], timeout=10, base=self.jobs_dir)
        self.assertFalse(timed_out)
        self.assertEqual(done["exit_code"], 0)
        seen = json.loads(jobs.read_log_tail(done["log_path"]).strip())
        self.assertEqual(seen["TP_JOB_TEST_SAFE"], "visible-value")
        self.assertEqual(seen["PATH"].split(os.pathsep)[0], str(custom_bin))
        for key in jobs.SECRET_ENV:
            self.assertIsNone(seen[key], f"{key} should be stripped from job env")

    def test_resolve_job_rejects_path_traversal_and_wait_handles_deleted_meta(self):
        outside = self.root / "outside.json"
        outside.write_text(json.dumps({"job_id": "fake", "state": "completed"}), encoding="utf-8")
        with self.assertRaises(jobs.JobError):
            jobs.resolve_job("../../outside", base=self.jobs_dir)
        with self.assertRaises(jobs.JobError):
            jobs.resolve_job(str(outside.with_suffix("")), base=self.jobs_dir)

        gate = self.work_dir / "meta-del.gate"
        job = self._start(
            [
                sys.executable,
                "-c",
                f"import pathlib, time\nwhile not pathlib.Path({str(gate)!r}).exists(): time.sleep(0.02)",
            ],
            name="deleted-meta",
        )
        result_holder: list[tuple[dict, bool]] = []
        done_evt = threading.Event()

        def waiter():
            try:
                result_holder.append(jobs.wait_job(job["job_id"], timeout=5, base=self.jobs_dir))
            finally:
                done_evt.set()

        entered_loop = threading.Event()
        orig_refresh = jobs._refresh_job_or_reconcile

        def spy_refresh(root, current):
            entered_loop.set()
            return orig_refresh(root, current)

        with mock.patch.object(jobs, "_refresh_job_or_reconcile", side_effect=spy_refresh):
            t = threading.Thread(target=waiter, daemon=True)
            t.start()
            self.assertTrue(entered_loop.wait(timeout=5.0))
            meta_file = self.jobs_dir / "meta" / f"{job['job_id']}.json"
            meta_file.unlink()
            gate.write_text("done")
            self.assertTrue(done_evt.wait(timeout=5.0))
        self.assertEqual(len(result_holder), 1)
        finished, timed_out = result_holder[0]
        self.assertFalse(timed_out)
        self.assertIn(finished["state"], jobs.TERMINAL_STATES)

    def test_cleanup_expired_jobs_removes_only_old_finished_and_keeps_locks(self):
        meta_dir = self.jobs_dir / "meta"
        logs_dir = self.jobs_dir / "logs"
        locks_dir = self.jobs_dir / "locks"
        meta_dir.mkdir(parents=True)
        logs_dir.mkdir(parents=True)
        locks_dir.mkdir(parents=True)

        now_ts = time.time()
        old_iso = jobs._ts_to_iso(now_ts - (25 * 3600))
        recent_iso = jobs._ts_to_iso(now_ts - 60)

        (logs_dir / "old-job.log").write_text("old log\n")
        (meta_dir / "old-job.json").write_text(
            json.dumps({
                "job_id": "old-job",
                "state": "completed",
                "exit_code": 0,
                "log_path": str(logs_dir / "old-job.log"),
                "created_at": old_iso,
                "finished_at": old_iso,
            })
        )
        (logs_dir / "recent-job.log").write_text("recent log\n")
        (meta_dir / "recent-job.json").write_text(
            json.dumps({
                "job_id": "recent-job",
                "state": "completed",
                "exit_code": 0,
                "log_path": str(logs_dir / "recent-job.log"),
                "created_at": recent_iso,
                "finished_at": recent_iso,
            })
        )
        lock_file = locks_dir / f"{jobs.lock_slug('keep-me')}.lock"
        lock_file.write_text("lock\n")

        removed = jobs.cleanup_expired_jobs(self.jobs_dir, now_ts=now_ts)
        self.assertEqual(removed, 1)
        self.assertFalse((meta_dir / "old-job.json").exists())
        self.assertFalse((logs_dir / "old-job.log").exists())
        self.assertTrue((meta_dir / "recent-job.json").exists())
        self.assertTrue((logs_dir / "recent-job.log").exists())
        self.assertTrue(lock_file.exists())

    def test_cleanup_keeps_worktree_while_job_is_active_in_it(self):
        con = sqlite3.connect(":memory:")
        self.addCleanup(con.close)
        con.row_factory = sqlite3.Row
        con.executescript(schema.SCHEMA)

        sub_dir = self.work_dir / "sub"
        sub_dir.mkdir()
        ready = sub_dir / "running.flag"
        job = self._start(
            [
                sys.executable,
                "-c",
                f"import pathlib, time; pathlib.Path({str(ready)!r}).write_text('1')\n"
                "while True: time.sleep(0.05)",
            ],
            name="e2e-suite",
            cwd=sub_dir,
        )
        self.assertTrue(_wait_until(ready.exists, timeout=5.0))

        with mock.patch.object(jobs, "JOBS_DIR", self.jobs_dir), mock.patch.dict(os.environ, TP_JOBS_DIR=""):
            reason = cleanup._busy(con, str(self.work_dir), {})
            self.assertIsNotNone(reason)
            self.assertIn("e2e-suite", reason or "")

            jobs.stop_job(job["job_id"], base=self.jobs_dir, grace=0.2)
            self.assertIsNone(cleanup._busy(con, str(self.work_dir), {}))

    def test_ps_fallback_detects_zombies_and_exiting_processes_without_procfs(self):
        # Simulate macOS/BSD environments where /proc is absent.
        with (
            mock.patch("os.kill", return_value=None),
            mock.patch.object(Path, "is_file", return_value=False),
            mock.patch.object(Path, "is_dir", return_value=False),
        ):
            with mock.patch("subprocess.run", return_value=subprocess.CompletedProcess(["ps"], 0, "Zs\n", "")):
                self.assertFalse(_pid_alive(4242))
            with mock.patch("subprocess.run", return_value=subprocess.CompletedProcess(["ps"], 0, "Ss\n", "")):
                self.assertTrue(_pid_alive(4242))
            with mock.patch("subprocess.run", return_value=subprocess.CompletedProcess(["ps"], 1, "", "")):
                self.assertFalse(_pid_alive(4242))

            with mock.patch.object(jobs, "_reap_if_child", return_value=None):
                with mock.patch(
                    "subprocess.run",
                    return_value=subprocess.CompletedProcess(["ps"], 0, "Z   (python3)\n", ""),
                ):
                    self.assertEqual(jobs._wrapper_pid_state(4242, "job-123"), (False, False, None))
                with mock.patch(
                    "subprocess.run",
                    return_value=subprocess.CompletedProcess(["ps"], 0, "SE  (python3)\n", ""),
                ):
                    self.assertEqual(jobs._wrapper_pid_state(4242, "job-123"), (False, False, None))
                with mock.patch("subprocess.run", return_value=subprocess.CompletedProcess(["ps"], 0, "S\n", "")):
                    self.assertEqual(jobs._wrapper_pid_state(4242, "job-123"), (False, False, None))
                with mock.patch(
                    "subprocess.run",
                    return_value=subprocess.CompletedProcess(
                        ["ps"], 0, "Ss  python3 -m ticket_pilot.jobs --job-id job-123\n", ""
                    ),
                ):
                    self.assertEqual(jobs._wrapper_pid_state(4242, "job-123"), (True, False, None))
                with mock.patch(
                    "subprocess.run",
                    return_value=subprocess.CompletedProcess(["ps"], 0, "S   /bin/sleep 60\n", ""),
                ):
                    self.assertEqual(jobs._wrapper_pid_state(4242, "job-123"), (False, True, None))

            ps_table = "0 0 R\n100 100 Zs\n200 200 S\n201 200 S+\n"
            with (
                mock.patch("subprocess.run", return_value=subprocess.CompletedProcess(["ps"], 0, ps_table, "")),
                mock.patch.object(
                    jobs, "_in_session", side_effect=lambda pid, sess: pid in (0, 100, 200, 201) and sess == 100
                ),
            ):
                self.assertEqual(jobs._session_members(100), {200: 200, 201: 200})


class JobsCliTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name).resolve()
        self.jobs_dir = self.root / "jobs"
        self.work_dir = self.root / "work"
        self.work_dir.mkdir()
        self.env = dict(os.environ, TP_JOBS_DIR=str(self.jobs_dir))

    def _tp(self, *args: str) -> subprocess.CompletedProcess[str]:
        return subprocess.run(
            [TP_BIN, *args],
            cwd=str(self.work_dir),
            env=self.env,
            capture_output=True,
            text=True,
            timeout=20,
            check=False,
        )

    def test_cli_run_wait_logs_status_stop_end_to_end(self):
        res = self._tp(
            "job",
            "run",
            "--name",
            "cli-demo",
            "--lock",
            "cli-lock",
            "--cwd",
            str(self.work_dir),
            "--json",
            "--",
            sys.executable,
            "-c",
            "import sys; print('alpha'); print('beta'); print('gamma'); sys.exit(7)",
        )
        self.assertEqual(res.returncode, 0, res.stderr)
        meta = json.loads(res.stdout)
        self.assertEqual(meta["name"], "cli-demo")
        self.assertEqual(meta["lock"], "cli-lock")
        self.assertIn(meta["state"], ("waiting_lock", "running"))
        self.assertEqual(meta["cwd"], str(self.work_dir))

        wait_res = self._tp("job", "wait", "cli-demo", "--tail", "2")
        self.assertEqual(wait_res.returncode, 7)
        self.assertEqual(wait_res.stdout.splitlines(), ["beta", "gamma"])

        logs_res = self._tp("job", "logs", meta["job_id"], "--tail", "1")
        self.assertEqual(logs_res.returncode, 0, logs_res.stderr)
        self.assertEqual(logs_res.stdout.strip(), "gamma")

        status_one = self._tp("job", "status", "cli-demo", "--json")
        self.assertEqual(status_one.returncode, 0, status_one.stderr)
        one_data = json.loads(status_one.stdout)
        self.assertEqual(one_data["job_id"], meta["job_id"])
        self.assertEqual(one_data["state"], "failed")
        self.assertEqual(one_data["exit_code"], 7)

        status_all = self._tp("job", "status", "--all", "--json")
        self.assertEqual(status_all.returncode, 0, status_all.stderr)
        all_items = json.loads(status_all.stdout)
        self.assertEqual(len(all_items), 1)
        self.assertEqual(all_items[0]["job_id"], meta["job_id"])

        status_txt = self._tp("job", "status")
        self.assertEqual(status_txt.returncode, 0, status_txt.stderr)
        self.assertIn("cli-demo", status_txt.stdout)
        self.assertIn("cli-lock", status_txt.stdout)

        # Start a long-running job and stop it via CLI.
        long_res = self._tp(
            "job",
            "run",
            "--name",
            "to-stop",
            "--json",
            "--",
            sys.executable,
            "-c",
            "import time\nwhile True: time.sleep(0.05)",
        )
        self.assertEqual(long_res.returncode, 0, long_res.stderr)
        long_meta = json.loads(long_res.stdout)
        stop_res = self._tp("job", "stop", long_meta["job_id"])
        self.assertEqual(stop_res.returncode, 0, stop_res.stderr)
        self.assertIn("stopped", stop_res.stdout)

    def test_prompts_and_guide_document_tp_job(self):
        work_brief = (ROOT / "prompts" / "work_brief.md").read_text(encoding="utf-8")
        self.assertIn("job run --lock", work_brief)
        self.assertIn("job wait", work_brief)
        guide = (ROOT / "docs" / "guide.md").read_text(encoding="utf-8")
        self.assertIn("tp job run", guide)
        self.assertIn("tp job wait", guide)
        self.assertIn("tp job stop", guide)


def _pid_alive(pid: int) -> bool:
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    except PermissionError:
        return True
    proc_stat = Path("/proc") / str(pid) / "stat"
    if proc_stat.is_file():
        try:
            text = proc_stat.read_text(encoding="utf-8", errors="replace")
        except OSError:
            return False
        rparen = text.rfind(")")
        if rparen != -1 and text[rparen + 1 :].split()[:1] == ["Z"]:
            return False
        return True
    if Path("/proc").is_dir():
        return False
    try:
        proc = subprocess.run(
            ["ps", "-p", str(pid), "-o", "stat="],
            capture_output=True,
            text=True,
            timeout=5,
            check=False,
        )
    except (OSError, subprocess.SubprocessError):
        return True
    stat = proc.stdout.strip()
    if proc.returncode != 0 or not stat or stat.startswith("Z"):
        return False
    return True


if __name__ == "__main__":
    unittest.main()
