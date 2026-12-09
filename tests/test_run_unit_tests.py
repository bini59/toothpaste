"""Tests for the parallel LPT unittest runner (scripts/run_unit_tests.py)."""
import importlib.util
import os
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from ticket_pilot import runtime

SPEC = importlib.util.spec_from_file_location("run_unit_tests", runtime.ROOT / "scripts" / "run_unit_tests.py")
assert SPEC is not None and SPEC.loader is not None
RUNNER = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(RUNNER)


def _git(repo: Path, *args: str) -> str:
    proc = subprocess.run(
        ["git", *args],
        cwd=repo,
        capture_output=True,
        text=True,
        check=True,
    )
    return proc.stdout.strip()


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

    def test_select_changed_tests_always_includes_invariants(self):
        all_tests = RUNNER.discover_test_files()
        for changed in ([], ["README.md"]):
            names = [p.name for p in RUNNER.select_changed_tests(changed, all_tests)]
            self.assertEqual(names, ["test_repo_invariants.py"])

    def test_select_changed_tests_maps_modules_subpackages_and_assets(self):
        all_tests = RUNNER.discover_test_files()

        guide_names = {p.name for p in RUNNER.select_changed_tests(["ticket_pilot/guide.py"], all_tests)}
        self.assertEqual(guide_names, {"test_repo_invariants.py", "test_guide.py"})

        gardener_names = {p.name for p in RUNNER.select_changed_tests(["ticket_pilot/gardener/signals.py"], all_tests)}
        self.assertIn("test_gardener.py", gardener_names)
        self.assertIn("test_gardener_api.py", gardener_names)
        self.assertNotIn("test_docker.py", gardener_names)

        http_names = {p.name for p in RUNNER.select_changed_tests(["ticket_pilot/http_api/routes.py"], all_tests)}
        self.assertIn("test_http_api.py", http_names)

        self.assertEqual(
            {p.name for p in RUNNER.select_changed_tests(["scripts/run_unit_tests.py"], all_tests)},
            {"test_repo_invariants.py", "test_run_unit_tests.py"},
        )
        self.assertEqual(
            {p.name for p in RUNNER.select_changed_tests(["docs/guide.md"], all_tests)},
            {"test_repo_invariants.py", "test_guide.py"},
        )
        self.assertEqual(
            {p.name for p in RUNNER.select_changed_tests(["prompts/automation_gardener.md"], all_tests)},
            {"test_repo_invariants.py", "test_gardener.py"},
        )
        self.assertEqual(
            {p.name for p in RUNNER.select_changed_tests(["docker/Dockerfile"], all_tests)},
            {"test_repo_invariants.py", "test_docker.py", "test_mode.py", "test_cleanup_docker.py"},
        )
        self.assertEqual(
            {p.name for p in RUNNER.select_changed_tests(["tests/test_guide.py"], all_tests)},
            {"test_repo_invariants.py", "test_guide.py"},
        )

    def test_changed_files_auto_detect_and_explicit_base(self):
        with tempfile.TemporaryDirectory() as tmpdir:
            repo = Path(tmpdir).resolve()
            _git(repo, "init", "-b", "staging")
            _git(repo, "config", "user.email", "test@example.com")
            _git(repo, "config", "user.name", "Test")
            (repo / "base.txt").write_text("v1\n", encoding="utf-8")
            _git(repo, "add", "base.txt")
            _git(repo, "commit", "-m", "base")

            _git(repo, "checkout", "-b", "tp/feat")
            (repo / "committed.py").write_text("x = 1\n", encoding="utf-8")
            _git(repo, "add", "committed.py")
            _git(repo, "commit", "-m", "feat")

            (repo / "base.txt").write_text("v2\n", encoding="utf-8")
            (repo / "untracked.py").write_text("y = 2\n", encoding="utf-8")

            detected = RUNNER.changed_files(repo)
            self.assertEqual(detected, ["base.txt", "committed.py", "untracked.py"])

            explicit = RUNNER.changed_files(repo, base="staging")
            self.assertEqual(explicit, ["base.txt", "committed.py", "untracked.py"])

            with self.assertRaises(ValueError):
                RUNNER.changed_files(repo, base="refs/heads/does-not-exist")
