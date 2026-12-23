"""Tests for scripts/preflight.sh, unit-and-web OS split, Docker ruff/pyright setup, and brief guidance."""
from __future__ import annotations

import os
import re
import shutil
import stat
import subprocess
import tempfile
import tomllib
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PREFLIGHT_SRC = ROOT / "scripts" / "preflight.sh"


def _make_exec(path: Path, body: str) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(body, encoding="utf-8")
    path.chmod(path.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)


class PreflightScriptTests(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory()
        self.repo = Path(self._tmp.name).resolve() / "repo"
        self.bin_dir = Path(self._tmp.name).resolve() / "stubs"
        self.log_file = Path(self._tmp.name).resolve() / "calls.log"
        self.repo.mkdir()
        self.bin_dir.mkdir()

        (self.repo / "scripts").mkdir(exist_ok=True)
        shutil.copy2(PREFLIGHT_SRC, self.repo / "scripts" / "preflight.sh")
        (self.repo / "scripts" / "preflight.sh").chmod(0o755)
        _make_exec(
            self.repo / "scripts" / "oss-check.sh",
            f"#!/bin/sh\necho oss-check >> '{self.log_file}'\nexit \"${{STUB_OSS_RC:-0}}\"\n",
        )
        for tool in ("ruff", "pyright", "npm", "cargo"):
            _make_exec(
                self.bin_dir / tool,
                (
                    "#!/bin/sh\n"
                    f"echo '{tool}:'\"$PWD\":$* >> '{self.log_file}'\n"
                    f"exit \"${{STUB_{tool.upper()}_RC:-0}}\"\n"
                ),
            )

        self._git("init", "-b", "main")
        self._git("config", "user.email", "ci@example.com")
        self._git("config", "user.name", "CI")
        (self.repo / "README.md").write_text("init\n", encoding="utf-8")
        self._git("add", ".")
        self._git("commit", "-m", "init")

    def tearDown(self) -> None:
        self._tmp.cleanup()

    def _git(self, *args: str) -> subprocess.CompletedProcess[str]:
        return subprocess.run(
            ["git", *args],
            cwd=self.repo,
            check=True,
            capture_output=True,
            text=True,
        )

    def _run_preflight(
        self,
        *args: str,
        include_stubs: bool = True,
        omit_tool: str | None = None,
        extra_env: dict[str, str] | None = None,
    ) -> subprocess.CompletedProcess[str]:
        env = os.environ.copy()
        if include_stubs:
            stub_path = self.bin_dir
            if omit_tool:
                stub_path = Path(self._tmp.name).resolve() / f"stubs-no-{omit_tool}"
                stub_path.mkdir(exist_ok=True)
                for p in self.bin_dir.iterdir():
                    if p.name != omit_tool:
                        shutil.copy2(p, stub_path / p.name)
                # Restrict PATH so a host-installed copy cannot mask the omission test.
                env["PATH"] = f"{stub_path}:/usr/bin:/bin"
            else:
                env["PATH"] = f"{stub_path}:{env.get('PATH', '')}"
        if extra_env:
            env.update(extra_env)
        return subprocess.run(
            [str(self.repo / "scripts" / "preflight.sh"), *args],
            cwd=self.repo,
            capture_output=True,
            text=True,
            env=env,
        )

    def _calls(self) -> list[str]:
        if not self.log_file.exists():
            return []
        return [ln for ln in self.log_file.read_text(encoding="utf-8").splitlines() if ln]

    def test_help_and_unknown_option(self) -> None:
        res_help = self._run_preflight("--help")
        self.assertEqual(res_help.returncode, 0)
        self.assertIn("Usage: scripts/preflight.sh", res_help.stdout)

        res_bad = self._run_preflight("--bogus")
        self.assertEqual(res_bad.returncode, 2)
        self.assertIn("unknown option", res_bad.stderr)

    def test_docs_only_runs_only_oss_check(self) -> None:
        (self.repo / "README.md").write_text("updated\n", encoding="utf-8")
        res = self._run_preflight()
        self.assertEqual(res.returncode, 0, res.stdout + res.stderr)
        self.assertEqual(self._calls(), ["oss-check"])
        self.assertIn("skipped: ruff pyright web-check desktop-clippy", res.stdout)

    def test_python_change_runs_ruff_and_pyright(self) -> None:
        (self.repo / "app.py").write_text("x = 1\n", encoding="utf-8")
        res = self._run_preflight()
        self.assertEqual(res.returncode, 0, res.stdout + res.stderr)
        self.assertEqual(
            self._calls(),
            [
                "oss-check",
                f"ruff:{self.repo}:check .",
                f"pyright:{self.repo}:",
            ],
        )

    def test_bin_and_pyproject_trigger_python_checks(self) -> None:
        (self.repo / "bin").mkdir()
        (self.repo / "bin" / "tp").write_text("#!/usr/bin/env python3\n", encoding="utf-8")
        res = self._run_preflight()
        self.assertEqual(res.returncode, 0, res.stdout + res.stderr)
        self.assertIn(f"ruff:{self.repo}:check .", self._calls())
        self.assertIn(f"pyright:{self.repo}:", self._calls())

        self.log_file.unlink()
        (self.repo / "bin" / "tp").unlink()
        (self.repo / "pyproject.toml").write_text("[project]\nname='x'\n", encoding="utf-8")
        res2 = self._run_preflight()
        self.assertEqual(res2.returncode, 0, res2.stdout + res2.stderr)
        self.assertIn(f"ruff:{self.repo}:check .", self._calls())
        self.assertIn(f"pyright:{self.repo}:", self._calls())

    def test_web_and_desktop_checks_and_missing_node_modules(self) -> None:
        (self.repo / "web").mkdir()
        (self.repo / "web" / "app.ts").write_text("export const x = 1;\n", encoding="utf-8")
        res_missing = self._run_preflight()
        self.assertEqual(res_missing.returncode, 1)
        self.assertIn("web/node_modules not found", res_missing.stderr)

        (self.repo / "web" / "node_modules").mkdir()
        (self.repo / "desktop").mkdir()
        (self.repo / "desktop" / "lib.rs").write_text("pub fn f() {}\n", encoding="utf-8")
        self.log_file.unlink()
        res = self._run_preflight()
        self.assertEqual(res.returncode, 0, res.stdout + res.stderr)
        self.assertEqual(
            self._calls(),
            [
                "oss-check",
                f"npm:{self.repo / 'web'}:run check",
                f"cargo:{self.repo / 'desktop'}:clippy --workspace --all-targets -- -D warnings",
            ],
        )

    def test_committed_branch_change_with_explicit_base(self) -> None:
        self._git("checkout", "-b", "feat/test")
        (self.repo / "mod.py").write_text("print('hi')\n", encoding="utf-8")
        self._git("add", "mod.py")
        self._git("commit", "-m", "add mod")

        res = self._run_preflight("--base=main")
        self.assertEqual(res.returncode, 0, res.stdout + res.stderr)
        self.assertEqual(
            self._calls(),
            [
                "oss-check",
                f"ruff:{self.repo}:check .",
                f"pyright:{self.repo}:",
            ],
        )

        # Renaming a Python file to docs should still trigger Python checks (via --no-renames).
        self._git("checkout", "-b", "feat/rename")
        (self.repo / "docs").mkdir()
        self._git("mv", "mod.py", "docs/mod.txt")
        self._git("commit", "-m", "rename mod")
        self.log_file.unlink()
        res_rename = self._run_preflight("--base", "feat/test")
        self.assertEqual(res_rename.returncode, 0, res_rename.stdout + res_rename.stderr)
        self.assertIn(f"ruff:{self.repo}:check .", self._calls())
        self.assertIn(f"pyright:{self.repo}:", self._calls())

        res_bad = self._run_preflight("--base", "does-not-exist")
        self.assertEqual(res_bad.returncode, 2)
        self.assertIn("invalid --base ref", res_bad.stderr)

    def test_non_ascii_filename_is_classified(self) -> None:
        (self.repo / "web").mkdir()
        (self.repo / "web" / "node_modules").mkdir()
        (self.repo / "web" / "한글.ts").write_text("export const x = 1;\n", encoding="utf-8")
        res = self._run_preflight()
        self.assertEqual(res.returncode, 0, res.stdout + res.stderr)
        self.assertIn(f"npm:{self.repo / 'web'}:run check", self._calls())

    def test_all_flag_and_collects_multiple_failures(self) -> None:
        (self.repo / "web" / "node_modules").mkdir(parents=True)
        (self.repo / "desktop").mkdir(parents=True)
        res = self._run_preflight(
            "--all",
            extra_env={"STUB_OSS_RC": "1", "STUB_RUFF_RC": "1", "STUB_CARGO_RC": "1"},
        )
        self.assertEqual(res.returncode, 1)
        calls = self._calls()
        self.assertEqual(len(calls), 5)
        self.assertIn("passed: pyright web-check", res.stdout)
        self.assertIn("failed: oss-check ruff desktop-clippy", res.stdout)

    def test_missing_ruff_fails_with_actionable_message(self) -> None:
        (self.repo / "app.py").write_text("x = 1\n", encoding="utf-8")
        res = self._run_preflight(omit_tool="ruff")
        self.assertEqual(res.returncode, 1)
        self.assertIn("'ruff' not found on PATH", res.stderr)
        self.assertIn("ruff(missing)", res.stdout)


class CiAndDockerContractTests(unittest.TestCase):
    def test_unit_and_web_action_skips_non_linux_duplicate_checks(self) -> None:
        action = (ROOT / ".github" / "actions" / "unit-and-web" / "action.yml").read_text(encoding="utf-8")
        for marker in (
            "actions/setup-node@v4",
            "name: Cache Python dev tools",
            "name: Install Python dev tools (ruff, pyright)",
            "name: Cache web/node_modules",
            "name: Cache Playwright browsers",
        ):
            idx = action.find(marker)
            self.assertNotEqual(idx, -1, f"missing step: {marker}")
            window = action[idx : idx + 200]
            self.assertIn("if: runner.os == 'Linux'", window, f"{marker} must be gated to Linux")
        self.assertIn('if [ "$RUNNER_OS" != "Linux" ]; then', action)
        self.assertIn("python3 scripts/run_unit_tests.py", action)

    def test_dockerfile_installs_pinned_ruff_and_pyright_outside_home(self) -> None:
        pyproject = tomllib.loads((ROOT / "pyproject.toml").read_text(encoding="utf-8"))
        dev_deps = pyproject["dependency-groups"]["dev"]
        ruff_ver = next(d.split("==", 1)[1] for d in dev_deps if d.startswith("ruff=="))
        pyright_ver = next(d.split("==", 1)[1] for d in dev_deps if d.startswith("pyright=="))
        self.assertTrue(ruff_ver and pyright_ver)

        dockerfile = (ROOT / "docker" / "Dockerfile").read_text(encoding="utf-8")
        self.assertIn("python3-venv", dockerfile)
        self.assertIn("COPY pyproject.toml /tmp/pyproject.toml", dockerfile)
        self.assertIn('pip install --disable-pip-version-check "ruff==${RUFF_VER}"', dockerfile)
        self.assertIn('npm install -g --no-audit --no-fund "pyright@${PYRIGHT_VER}"', dockerfile)
        self.assertIn("ln -sf /opt/py-dev/bin/ruff /usr/local/bin/ruff", dockerfile)
        self.assertIn("chmod -R go-w,a+rX /opt/py-dev", dockerfile)
        self.assertIn("ruff --version", dockerfile)
        self.assertIn("pyright --version", dockerfile)
        self.assertNotIn("/home/node/.cache/pyright-python", dockerfile)

    def test_docker_smoke_tests_verify_ruff_and_pyright_offline(self) -> None:
        for rel in (".github/workflows/staging-ci.yml", ".github/workflows/test.yml"):
            text = (ROOT / rel).read_text(encoding="utf-8")
            self.assertRegex(text, r"docker exec tp ruff --version")
            self.assertRegex(text, r"docker exec tp pyright --version")
            self.assertNotIn("tee /dev/stderr | grep -q", text)
            self.assertIn("docker run --rm --network none ticket-pilot:ci", text)
            self.assertTrue(re.search(r"--network none.*ruff --version.*pyright --version", text))

    def test_briefs_mention_preflight_checks(self) -> None:
        for rel in ("prompts/work_brief.md", "prompts/rework_brief.md"):
            text = (ROOT / rel).read_text(encoding="utf-8")
            self.assertIn("scripts/preflight.sh", text, rel)
            self.assertIn("scripts/oss-check.sh", text, rel)
            self.assertIn("ruff check .", text, rel)
            self.assertIn("pyright", text, rel)
            self.assertIn("npm run check", text, rel)
            self.assertIn("cargo clippy --workspace --all-targets -- -D warnings", text, rel)


if __name__ == "__main__":
    unittest.main()
