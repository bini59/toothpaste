"""Check that systemd accepts the generated Docker updater service, including an install path with spaces."""
import fcntl
import os
import shutil
import sqlite3
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from pathlib import Path
from unittest.mock import patch

import _fast_db
from ticket_pilot import core, docker_update_manager as updater, runtime
from ticket_pilot.docker_update_manager import systemd_unit
from ticket_pilot.storage import connection, db as storage_db

# Exact PREFLIGHT and PROBE scripts shipped in v0.5.41 host docker_update_manager.py.
V0_5_41_PREFLIGHT = """
import fcntl, sys, time
from ticket_pilot import core, migrate

wait_s = float(sys.argv[1]) if len(sys.argv) > 1 else 15.0
poll_s = float(sys.argv[2]) if len(sys.argv) > 2 else 0.2

def _check_busy():
    con = core.db()
    try:
        return migrate.busy(con)
    finally:
        core.close_db(con)

with (core.DATA / 'tick.lock').open('a') as lock:
    try:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except BlockingIOError:
        raise SystemExit('자동화가 실행 중이에요. 끝난 뒤 다시 시도하세요')
    with (core.DATA / 'docker-update.lock').open('a') as writes:
        try:
            fcntl.flock(writes, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            raise SystemExit('대시보드 요청을 처리 중이에요. 잠시 뒤 다시 시도하세요')
        busy = _check_busy()
        if busy == ['백그라운드 유지보수'] and wait_s > 0:
            from ticket_pilot import tick
            deadline = time.monotonic() + wait_s
            while busy == ['백그라운드 유지보수']:
                remaining = deadline - time.monotonic()
                if remaining <= 0:
                    if not tick.maintenance_running():
                        busy = _check_busy()
                    break
                if not tick.maintenance_running():
                    busy = _check_busy()
                    if busy != ['백그라운드 유지보수']:
                        break
                time.sleep(min(poll_s, remaining))
        if busy:
            raise SystemExit('실행 중인 작업이 있어요: ' + ', '.join(busy))
"""

V0_5_41_PROBE = """
import json, os, sqlite3, urllib.request
from contextlib import closing
from ticket_pilot import core, update
with urllib.request.urlopen('http://127.0.0.1:3032/api/update/health', timeout=3) as response:
    if not json.load(response)['ready']:
        raise SystemExit('대시보드가 준비되지 않았어요')
db = core.DB_PATH
if not os.access(db, os.R_OK | os.W_OK) or not os.access(db.parent, os.W_OK):
    raise SystemExit('기존 데이터 볼륨에 접근할 수 없어요')
with closing(sqlite3.connect(db.resolve().as_uri() + '?mode=ro', uri=True, timeout=3)) as connection:
    connection.execute("SELECT name FROM sqlite_master LIMIT 1").fetchone()
print(update.current())
"""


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


class CrossVersionCompatibilityTest(unittest.TestCase):
    @staticmethod
    def _repo_env(**extra: str) -> dict[str, str]:
        py_path = os.pathsep.join([str(updater.ROOT), os.environ.get("PYTHONPATH", "")]).strip(os.pathsep)
        return {**os.environ, "TP_MODE": "", "PYTHONPATH": py_path, **extra}

    def _run_preflight_against_repo(
        self, script: str, data: Path, wait_s: float = 0.2, poll_s: float = 0.03
    ) -> subprocess.CompletedProcess[str]:
        wrapper = (
            "import pathlib, sys\n"
            "from ticket_pilot import runtime\n"
            "data = pathlib.Path(sys.argv[1])\n"
            "runtime.DATA = data\n"
            "runtime.DB_PATH = data / 'tp.db'\n"
            "sys.argv = ['preflight', *sys.argv[2:]]\n"
            + script
        )
        return subprocess.run(
            [sys.executable, "-c", wrapper, str(data), str(wait_s), str(poll_s)],
            capture_output=True, text=True, env=self._repo_env(), timeout=15,
        )

    def _run_probe_against_repo(
        self, script: str, db_path: Path, release_version: str = "v0.5.43"
    ) -> subprocess.CompletedProcess[str]:
        wrapper = (
            "import io, urllib.request\n"
            "class _Resp(io.BytesIO):\n"
            "    def __enter__(self): return self\n"
            "    def __exit__(self, *a): self.close()\n"
            "def _urlopen(url, timeout=None):\n"
            "    assert url == 'http://127.0.0.1:3032/api/update/health', url\n"
            "    return _Resp(b'{\"ready\": true}')\n"
            "urllib.request.urlopen = _urlopen\n"
            + script
        )
        return subprocess.run(
            [sys.executable, "-c", wrapper],
            capture_output=True, text=True,
            env=self._repo_env(TP_DB=str(db_path), TP_RELEASE_VERSION=release_version),
            timeout=15,
        )

    @staticmethod
    def _make_legacy_v0_5_41_package(pkg_root: Path, data: Path, db_path: Path, calls_log: Path) -> None:
        pkg = pkg_root / "ticket_pilot"
        storage = pkg / "storage"
        storage.mkdir(parents=True)
        (pkg / "__init__.py").write_text("", encoding="utf-8")
        (storage / "__init__.py").write_text("", encoding="utf-8")
        (storage / "connection.py").write_text(
            "def close_db(con):\n    con.close()\n",
            encoding="utf-8",
        )
        (pkg / "core.py").write_text(
            "import pathlib, sqlite3\n"
            f"DATA = pathlib.Path({str(data)!r})\n"
            f"DB_PATH = pathlib.Path({str(db_path)!r})\n"
            f"CALLS_LOG = pathlib.Path({str(calls_log)!r})\n"
            "def db():\n"
            "    CALLS_LOG.write_text((CALLS_LOG.read_text() if CALLS_LOG.exists() else '') + 'db\\n')\n"
            "    return sqlite3.connect(DB_PATH)\n"
            "def close_db(con):\n"
            "    CALLS_LOG.write_text((CALLS_LOG.read_text() if CALLS_LOG.exists() else '') + 'close_db\\n')\n"
            "    con.close()\n",
            encoding="utf-8",
        )
        (pkg / "migrate.py").write_text(
            "def busy(con):\n    return []\n",
            encoding="utf-8",
        )
        (pkg / "tick.py").write_text(
            "def maintenance_running():\n    return False\n",
            encoding="utf-8",
        )
        (pkg / "update.py").write_text(
            "def current():\n    return 'v0.5.41'\n",
            encoding="utf-8",
        )

    def test_core_shim_exports_minimal_v0_5_41_surface(self):
        self.assertEqual(core.__all__, ["DATA", "DB_PATH", "close_db", "db"])
        self.assertEqual(core.DATA, runtime.DATA)
        self.assertEqual(core.DB_PATH, runtime.DB_PATH)
        self.assertIs(core.db, storage_db.db)
        self.assertIs(core.close_db, connection.close_db)

    def test_v0_5_41_preflight_runs_against_current_codebase(self):
        with tempfile.TemporaryDirectory() as tmp:
            data = Path(tmp)
            _fast_db.seed_empty_db(data / "tp.db")
            proc = self._run_preflight_against_repo(V0_5_41_PREFLIGHT, data)
            self.assertEqual(proc.returncode, 0, proc.stderr)
            with (data / "tick.lock").open("w") as lock:
                fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
                blocked = self._run_preflight_against_repo(V0_5_41_PREFLIGHT, data)
            self.assertNotEqual(blocked.returncode, 0)
            self.assertIn("자동화가 실행 중이에요", blocked.stderr)

    def test_v0_5_41_probe_runs_against_current_codebase(self):
        with tempfile.TemporaryDirectory() as tmp:
            db_path = _fast_db.seed_empty_db(Path(tmp) / "tp.db")
            proc = self._run_probe_against_repo(V0_5_41_PROBE, db_path, "v0.5.43")
            self.assertEqual(proc.returncode, 0, proc.stderr)
            self.assertEqual(proc.stdout.strip(), "v0.5.43")

    def test_current_probe_runs_against_current_codebase(self):
        with tempfile.TemporaryDirectory() as tmp:
            db_path = _fast_db.seed_empty_db(Path(tmp) / "tp.db")
            proc = self._run_probe_against_repo(updater.PROBE, db_path, "v0.5.43")
            self.assertEqual(proc.returncode, 0, proc.stderr)
            self.assertEqual(proc.stdout.strip(), "v0.5.43")

    def test_current_preflight_falls_back_to_core_without_runtime(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            pkg_root = root / "legacy_pkg"
            data = root / "data"
            data.mkdir()
            db_path = data / "tp.db"
            sqlite3.connect(db_path).close()
            calls_log = root / "calls.log"
            self._make_legacy_v0_5_41_package(pkg_root, data, db_path, calls_log)

            env = {**os.environ, "TP_MODE": "", "PYTHONPATH": str(pkg_root)}
            proc = subprocess.run(
                [sys.executable, "-c", updater.PREFLIGHT, "0.2", "0.03"],
                cwd=pkg_root, capture_output=True, text=True, env=env, timeout=15,
            )
            self.assertEqual(proc.returncode, 0, proc.stderr)
            self.assertEqual(calls_log.read_text(encoding="utf-8").splitlines(), ["db", "close_db"])
            self.assertTrue((data / "tick.lock").exists())

            with (data / "tick.lock").open("w") as lock:
                fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
                blocked = subprocess.run(
                    [sys.executable, "-c", updater.PREFLIGHT, "0.2", "0.03"],
                    cwd=pkg_root, capture_output=True, text=True, env=env, timeout=15,
                )
            self.assertNotEqual(blocked.returncode, 0)
            self.assertIn("자동화가 실행 중이에요", blocked.stderr)

    def test_current_probe_falls_back_to_core_without_runtime(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            pkg_root = root / "legacy_pkg"
            data = root / "data"
            data.mkdir()
            db_path = data / "tp.db"
            with sqlite3.connect(db_path) as con:
                con.execute("CREATE TABLE t(x INTEGER)")
            calls_log = root / "calls.log"
            self._make_legacy_v0_5_41_package(pkg_root, data, db_path, calls_log)

            wrapper = (
                "import io, urllib.request\n"
                "class _Resp(io.BytesIO):\n"
                "    def __enter__(self): return self\n"
                "    def __exit__(self, *a): self.close()\n"
                "urllib.request.urlopen = lambda url, timeout=None: _Resp(b'{\"ready\": true}')\n"
                + updater.PROBE
            )
            env = {**os.environ, "TP_MODE": "", "PYTHONPATH": str(pkg_root)}
            proc = subprocess.run(
                [sys.executable, "-c", wrapper],
                cwd=pkg_root, capture_output=True, text=True, env=env, timeout=15,
            )
            self.assertEqual(proc.returncode, 0, proc.stderr)
            self.assertEqual(proc.stdout.strip(), "v0.5.41")


if __name__ == "__main__":
    unittest.main()
