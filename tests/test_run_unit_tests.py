"""Tests for the parallel LPT unittest runner (scripts/run_unit_tests.py)."""
import importlib.util
import os
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from ticket_pilot import core

SPEC = importlib.util.spec_from_file_location("run_unit_tests", core.ROOT / "scripts" / "run_unit_tests.py")
RUNNER = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(RUNNER)


class RunUnitTestsTest(unittest.TestCase):
    def test_lpt_ordering_places_known_slow_then_larger_unknown_files_first(self):
        with tempfile.TemporaryDirectory() as tmpdir:
            root = Path(tmpdir)
            for name, size in (
                ("test_aaa.py", 100),
                ("test_zzz_big.py", 5000),
                ("test_mmm_small.py", 200),
                ("test_notion_milestone.py", 50),
                ("test_devserver.py", 40),
            ):
                (root / name).write_bytes(b"x" * size)
            ordered = [p.name for p in RUNNER.order_files(RUNNER.discover_test_files(root))]
            self.assertEqual(
                ordered,
                ["test_notion_milestone.py", "test_devserver.py", "test_zzz_big.py", "test_mmm_small.py", "test_aaa.py"],
            )

    def test_worker_count_honors_override_and_cpu_default(self):
        with mock.patch.dict(os.environ, {"TP_TEST_WORKERS": "6"}):
            self.assertEqual(RUNNER.worker_count(), 6)
        with mock.patch.dict(os.environ, {}, clear=True), mock.patch.object(os, "cpu_count", return_value=8):
            self.assertEqual(RUNNER.worker_count(), 8)
        with mock.patch.dict(os.environ, {}, clear=True), mock.patch.object(os, "cpu_count", return_value=1):
            self.assertEqual(RUNNER.worker_count(), 2)
