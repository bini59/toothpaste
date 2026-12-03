"""Check that systemd accepts the generated Docker updater service, including an install path with spaces."""
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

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


if __name__ == "__main__":
    unittest.main()
