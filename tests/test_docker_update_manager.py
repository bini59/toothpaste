"""Check that systemd accepts the generated Docker updater service, including an install path with spaces."""
import fcntl
import os
import shutil
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from pathlib import Path
from unittest.mock import patch

import _fast_db
from ticket_pilot import docker_update_manager as updater
from ticket_pilot.docker_update_manager import systemd_unit


class SystemdUnitTest(unittest.TestCase):
    @unittest.skipUnless(sys.platform == "linux" and shutil.which("systemd-analyze"), "requires systemd-analyze")
    def test_generated_unit_passes_systemd_validation(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory) / "tp install 100%"
            root.mkdir()
            service = Path(directory) / "ticket-pilot-docker-updater.service"
            service.write_text(systemd_unit(root, [sys.executable, "-m", "ticket_pilot.docker_update_manager", "run"],
                                            {"PATH": os.environ["PATH"]}))
            runtime = Path(directory) / "runtime"
            runtime.mkdir(mode=0o700)
            result = subprocess.run(["systemd-analyze", "--user", "verify", str(service)], capture_output=True,
                                    text=True, env={**os.environ, "XDG_RUNTIME_DIR": str(runtime)}, timeout=15)
            self.assertEqual(result.returncode, 0, result.stderr)


class WaitPollingTest(unittest.TestCase):
    def test_wait_polls_with_short_interval_and_times_out(self):
        self.assertLessEqual(updater.PROBE_INTERVAL, 0.5)
        manager = updater.Manager()
        sleeps = []
        clock = iter([0.0, 0.5, 1.0, 1.5, 2.0, 2.5])
        with patch.object(updater, "PROBE_SECONDS", 2), \
             patch.object(updater.time, "monotonic", side_effect=lambda: next(clock)), \
             patch.object(updater.time, "sleep", side_effect=sleeps.append), \
             patch.object(manager, "container", return_value="abc123def456"), \
             patch.object(manager, "exec", side_effect=[RuntimeError("starting"), "v0.0.1", "v0.0.2"]):
            manager.wait("v0.0.2")
        self.assertEqual(sleeps, [updater.PROBE_INTERVAL, updater.PROBE_INTERVAL])

        sleeps.clear()
        clock = iter([0.0, 0.5, 1.0])
        with patch.object(updater, "PROBE_SECONDS", 1), \
             patch.object(updater.time, "monotonic", side_effect=lambda: next(clock)), \
             patch.object(updater.time, "sleep", side_effect=sleeps.append), \
             patch.object(manager, "container", return_value="abc123def456"), \
             patch.object(manager, "exec", side_effect=RuntimeError("down")):
            with self.assertRaisesRegex(RuntimeError, "시작되지 않았어요"):
                manager.wait("v0.0.2")
        self.assertEqual(sleeps, [updater.PROBE_INTERVAL])


class PreflightTest(unittest.TestCase):
    def _run_preflight(self, data: Path, wait_s: float, poll_s: float) -> subprocess.CompletedProcess[str]:
        wrapper = (
            "import pathlib, sys\n"
            "from ticket_pilot import runtime, tick\n"
            "data = pathlib.Path(sys.argv[1])\n"
            "runtime.DATA = data\n"
            "runtime.DB_PATH = data / 'tp.db'\n"
            "tick.DATA = data\n"
            "sys.argv = ['preflight', *sys.argv[2:]]\n"
            + updater.PREFLIGHT
        )
        env = {**os.environ, "TP_MODE": "", "PYTHONPATH": os.pathsep.join([str(updater.ROOT), os.environ.get("PYTHONPATH", "")]).strip(os.pathsep)}
        return subprocess.run(
            [sys.executable, "-c", wrapper, str(data), str(wait_s), str(poll_s)],
            capture_output=True, text=True, env=env, timeout=15,
        )

    def test_preflight_waits_for_transient_maintenance_lock(self):
        with tempfile.TemporaryDirectory() as tmp:
            data = Path(tmp)
            _fast_db.seed_empty_db(data / "tp.db")
            lock = (data / "maintenance.lock").open("w")
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
            release = threading.Timer(0.15, lock.close)
            release.start()
            try:
                proc = self._run_preflight(data, 2.0, 0.03)
            finally:
                release.cancel()
                lock.close()
            self.assertEqual(proc.returncode, 0, proc.stderr)

    def test_preflight_times_out_when_maintenance_lock_stays_held(self):
        with tempfile.TemporaryDirectory() as tmp:
            data = Path(tmp)
            _fast_db.seed_empty_db(data / "tp.db")
            with (data / "maintenance.lock").open("w") as lock:
                fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
                proc = self._run_preflight(data, 0.12, 0.03)
            self.assertNotEqual(proc.returncode, 0)
            self.assertIn("실행 중인 작업이 있어요: 백그라운드 유지보수", proc.stderr)

    def test_preflight_rejects_long_running_work_immediately_even_with_maintenance_lock(self):
        with tempfile.TemporaryDirectory() as tmp:
            data = Path(tmp)
            db_path = _fast_db.seed_empty_db(data / "tp.db")
            import sqlite3
            from datetime import datetime, timezone
            with sqlite3.connect(db_path) as con:
                con.execute(
                    "INSERT INTO checks(pr_url,head_sha,name,status,created_at) VALUES('u','s','lint','running',?)",
                    (datetime.now(timezone.utc).isoformat(timespec="seconds"),),
                )
                con.commit()
            with (data / "maintenance.lock").open("w") as lock:
                fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
                started = time.monotonic()
                proc = self._run_preflight(data, 10.0, 0.05)
                elapsed = time.monotonic() - started
            self.assertNotEqual(proc.returncode, 0)
            self.assertLess(elapsed, 2.0)
            self.assertIn("tp check (PR 1개)", proc.stderr)

    def test_preflight_method_uses_exec_timeout_above_wait(self):
        manager = updater.Manager()
        with patch.object(manager, "exec", return_value="") as exec_fn:
            manager.preflight("abc123def456")
        exec_fn.assert_called_once()
        args, kwargs = exec_fn.call_args
        self.assertEqual(args, ("abc123def456", "python3", "-c", updater.PREFLIGHT,
                                str(updater.MAINTENANCE_WAIT_S), str(updater.MAINTENANCE_POLL_S)))
        self.assertGreaterEqual(kwargs["timeout"], updater.MAINTENANCE_WAIT_S + 15)


if __name__ == "__main__":
    unittest.main()
