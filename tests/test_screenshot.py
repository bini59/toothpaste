"""Unit tests for `tp screenshot` Playwright discovery and prompt consistency (TOOTHPASTE-387)."""
from __future__ import annotations

import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from ticket_pilot import review

REPO_ROOT = Path(__file__).resolve().parent.parent


def _mk_playwright(base: Path) -> Path:
    mods = base / "node_modules"
    (mods / "playwright").mkdir(parents=True, exist_ok=True)
    return mods


class ScreenshotDiscoveryTests(unittest.TestCase):
    def setUp(self):
        self.repo = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        self.tp_root = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()

    def _run_screenshot(self, repo: Path | None = None) -> dict[str, str]:
        out = self.repo / "shots" / "page.png"
        captured_env: dict[str, str] = {}

        def fake_run(_cmd, *, env, **_kwargs):
            captured_env.update(env)
            return subprocess.CompletedProcess(args=[], returncode=0, stdout="", stderr="")

        with (
            mock.patch.object(review, "ROOT", self.tp_root),
            mock.patch.object(review.subprocess, "run", side_effect=fake_run) as run_mock,
            mock.patch("builtins.print"),
        ):
            review.screenshot("http://127.0.0.1:5173", str(out), repo=str(repo or self.repo))
        run_mock.assert_called_once()
        return captured_env

    def test_root_node_modules_takes_precedence(self):
        root_mods = _mk_playwright(self.repo)
        _mk_playwright(self.repo / "web")
        _mk_playwright(self.tp_root / "web")

        env = self._run_screenshot()
        self.assertEqual(env["NODE_PATH"], str(root_mods))

    def test_web_subdir_takes_precedence_over_other_subdirs_and_fallback(self):
        web_mods = _mk_playwright(self.repo / "web")
        _mk_playwright(self.repo / "frontend")
        _mk_playwright(self.repo / "app")
        _mk_playwright(self.repo / "client")
        _mk_playwright(self.tp_root / "web")

        env = self._run_screenshot()
        self.assertEqual(env["NODE_PATH"], str(web_mods))

    def test_frontend_and_app_subdir_order(self):
        frontend_mods = _mk_playwright(self.repo / "frontend")
        _mk_playwright(self.repo / "app")
        _mk_playwright(self.repo / "aaa_custom")

        env = self._run_screenshot()
        self.assertEqual(env["NODE_PATH"], str(frontend_mods))

    def test_depth_one_and_depth_two_subdir_discovery(self):
        depth2_mods = _mk_playwright(self.repo / "packages" / "dashboard")
        _mk_playwright(self.tp_root / "web")

        env = self._run_screenshot()
        self.assertEqual(env["NODE_PATH"], str(depth2_mods))

        depth1_mods = _mk_playwright(self.repo / "client")
        env = self._run_screenshot()
        self.assertEqual(env["NODE_PATH"], str(depth1_mods))

    def test_skips_hidden_and_build_dirs_and_falls_back_to_tp_root(self):
        _mk_playwright(self.repo / ".hidden")
        _mk_playwright(self.repo / "dist")
        fallback_web = _mk_playwright(self.tp_root / "web")

        env = self._run_screenshot()
        self.assertEqual(env["NODE_PATH"], str(fallback_web))

        fallback_root = _mk_playwright(self.tp_root)
        env = self._run_screenshot()
        self.assertEqual(env["NODE_PATH"], str(fallback_root))

    def test_nonexistent_repo_still_uses_tp_root_fallback(self):
        missing_repo = self.repo / "does-not-exist"
        fallback_web = _mk_playwright(self.tp_root / "web")

        env = self._run_screenshot(repo=missing_repo)
        self.assertEqual(env["NODE_PATH"], str(fallback_web))

    def test_missing_playwright_error_lists_searched_paths(self):
        out = self.repo / "shot.png"
        with mock.patch.object(review, "ROOT", self.tp_root), self.assertRaises(SystemExit) as ctx:
            review.screenshot("http://127.0.0.1:5173", str(out), repo=str(self.repo))

        msg = str(ctx.exception)
        self.assertIn("no Playwright in", msg)
        for expected in (
            str(self.repo / "node_modules"),
            str(self.repo / "web" / "node_modules"),
            str(self.repo / "frontend" / "node_modules"),
            str(self.repo / "app" / "node_modules"),
            str(self.repo / "*" / "node_modules"),
            str(self.repo / "*" / "*" / "node_modules"),
            str(self.tp_root / "node_modules"),
            str(self.tp_root / "web" / "node_modules"),
        ):
            self.assertIn(expected, msg)

    def test_missing_playwright_error_deduplicates_when_repo_is_tp_root(self):
        out = self.tp_root / "shot.png"
        with mock.patch.object(review, "ROOT", self.tp_root), self.assertRaises(SystemExit) as ctx:
            review.screenshot("http://127.0.0.1:5173", str(out), repo=str(self.tp_root))

        msg = str(ctx.exception)
        self.assertEqual(msg.count(str(self.tp_root / "node_modules")), 1)
        self.assertEqual(msg.count(str(self.tp_root / "web" / "node_modules")), 1)


class ScreenshotPromptConsistencyTests(unittest.TestCase):
    PROMPTS = (
        "prompts/work_brief.md",
        "prompts/rework_brief.md",
        "prompts/automation_review.md",
    )
    REQUIRED_FLAGS = ("--url", "--out", "--repo", "--device", "--wait-ms", "--js")

    def test_prompts_document_all_screenshot_flags_and_auto_discovery(self):
        for rel in self.PROMPTS:
            text = (REPO_ROOT / rel).read_text(encoding="utf-8")
            for flag in self.REQUIRED_FLAGS:
                self.assertIn(flag, text, f"{rel} missing {flag}")
            self.assertIn("--help", text, f"{rel} should tell agents not to run --help")
            self.assertIn("auto-discovers Playwright", text, f"{rel} missing Playwright auto-discovery note")
            self.assertIn("fallback", text, f"{rel} missing fallback note")


if __name__ == "__main__":
    unittest.main()
