"""Tests for scripts/oss-check.sh secret, PEM key, home path, and external pattern scanning."""
from __future__ import annotations

import os
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OSS_CHECK_SRC = ROOT / "scripts" / "oss-check.sh"
EXPORT_PUBLIC_SRC = ROOT / "scripts" / "export-public.sh"


class OssCheckScriptTests(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory()
        self.base = Path(self._tmp.name).resolve()
        self.repo = self.base / "repo"
        self.repo.mkdir()
        (self.repo / "scripts").mkdir()
        dest = self.repo / "scripts" / "oss-check.sh"
        shutil.copy2(OSS_CHECK_SRC, dest)
        dest.chmod(0o755)

        self._git("init", "-b", "main")
        self._git("config", "user.email", "ci@example.com")
        self._git("config", "user.name", "CI")
        (self.repo / "README.md").write_text("clean repo\n", encoding="utf-8")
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

    def _run(
        self,
        *,
        cwd: Path | None = None,
        extra_pattern_file: str | None = None,
    ) -> subprocess.CompletedProcess[str]:
        env = os.environ.copy()
        env.pop("OSS_CHECK_EXTRA_PATTERN_FILE", None)
        if extra_pattern_file is not None:
            env["OSS_CHECK_EXTRA_PATTERN_FILE"] = extra_pattern_file
        return subprocess.run(
            [str(self.repo / "scripts" / "oss-check.sh")],
            cwd=cwd or self.repo,
            capture_output=True,
            text=True,
            env=env,
        )

    def test_clean_repo_passes(self) -> None:
        res = self._run()
        self.assertEqual(res.returncode, 0, res.stdout + res.stderr)
        self.assertIn("oss-check: ok", res.stdout)

    def test_uncommitted_repo_like_export_public(self) -> None:
        fresh = self.base / "fresh"
        fresh.mkdir()
        (fresh / "scripts").mkdir()
        dest = fresh / "scripts" / "oss-check.sh"
        shutil.copy2(OSS_CHECK_SRC, dest)
        dest.chmod(0o755)
        (fresh / "app.txt").write_text("hello world\n", encoding="utf-8")
        subprocess.run(["git", "init", "-q"], cwd=fresh, check=True)

        env = os.environ.copy()
        env.pop("OSS_CHECK_EXTRA_PATTERN_FILE", None)
        ok = subprocess.run([str(dest)], cwd=fresh, capture_output=True, text=True, env=env)
        self.assertEqual(ok.returncode, 0, ok.stdout + ok.stderr)

        (fresh / "leak.txt").write_text("path=" + "/Us" + "ers/alice/src\n", encoding="utf-8")
        bad = subprocess.run([str(dest)], cwd=fresh, capture_output=True, text=True, env=env)
        self.assertEqual(bad.returncode, 1, bad.stdout + bad.stderr)
        self.assertIn("leak.txt:1:", bad.stdout)

    def test_detects_token_shapes(self) -> None:
        cases = [
            ("gh_classic", "ghp_" + "A1b2C3d4E5f6G7h8I9j0K1l2"),
            ("gh_oauth", "gho_" + "Z9y8X7w6V5u4T3s2R1q0P9o8"),
            ("gh_fine_grained", "github_" + "pat_" + "11ABCDEFG_" + "0123456789abcdef0123456789"),
            ("openai_key", "sk-" + "proj-" + "AbCdEfGhIjKlMnOpQrStUvWxYz"),
            ("anthropic_key", "sk-" + "ant-api03-" + "AbCdEfGhIjKlMnOpQrStUv"),
            ("slack_bot", "xox" + "b-" + "1234567890-abcdefghij"),
            ("slack_enterprise", "xox" + "e-" + "1-abcdefghij12345"),
            ("asana_v1", "1/" + "120000123456:" + "0123456789abcdef0123456789abcdef"),
            ("asana_v2", "2/" + "120000123456/120000654321:" + "ABCDEF0123456789abcdef0123456789"),
            ("notion_ntn", "ntn_" + "1234567890abcdefghij123456"),
            ("notion_legacy", "secret_" + "1234567890abcdefghij123456"),
        ]
        target = self.repo / "sample.txt"
        for label, token in cases:
            with self.subTest(label=label):
                target.write_text(f'TOKEN="{token}"\n', encoding="utf-8")
                res = self._run()
                self.assertEqual(res.returncode, 1, f"{label} should be flagged: {res.stdout}\n{res.stderr}")
                self.assertIn("sample.txt:1:", res.stdout)
                target.unlink()

    def test_ignores_identifier_and_short_non_tokens(self) -> None:
        (self.repo / "safe.py").write_text(
            "\n".join(
                [
                    "client_" + "secret_" + "0123456789abcdefghij123456 = None",
                    "prefix_" + "ntn_" + "0123456789abcdefghij123456 = None",
                    'SHORT_GHO = "' + "gho_" + 'abc123"',
                    'CERT = "' + "-----BEGIN " + 'CERTIFICATE-----"',
                ]
            )
            + "\n",
            encoding="utf-8",
        )
        res = self._run()
        self.assertEqual(res.returncode, 0, res.stdout + res.stderr)

    def test_detects_pem_private_keys(self) -> None:
        headers = [
            "-----BEGIN " + "PRIVATE KEY-----",
            "-----BEGIN " + "RSA PRIVATE KEY-----",
            "-----BEGIN " + "EC PRIVATE KEY-----",
            "-----BEGIN " + "OPENSSH PRIVATE KEY-----",
            "-----BEGIN " + "ENCRYPTED PRIVATE KEY-----",
            "-----BEGIN " + "ML-DSA-65 PRIVATE KEY-----",
            "-----BEGIN " + "PGP PRIVATE KEY BLOCK-----",
        ]
        target = self.repo / "key.pem"
        for header in headers:
            with self.subTest(header=header):
                target.write_text(f"{header}\nMIIFakeBody\n", encoding="utf-8")
                res = self._run()
                self.assertEqual(res.returncode, 1, res.stdout + res.stderr)
                self.assertIn("key.pem:1:", res.stdout)
                target.unlink()

    def test_detects_macos_home_path_and_respects_gitignore(self) -> None:
        (self.repo / ".gitignore").write_text("ignored.txt\n", encoding="utf-8")
        (self.repo / "ignored.txt").write_text("/Us" + "ers/alice/ignored\n", encoding="utf-8")
        ok = self._run()
        self.assertEqual(ok.returncode, 0, ok.stdout + ok.stderr)

        (self.repo / "tracked.txt").write_text("/Us" + "ers/alice/work\n", encoding="utf-8")
        bad = self._run()
        self.assertEqual(bad.returncode, 1, bad.stdout + bad.stderr)
        self.assertIn("tracked.txt:1:", bad.stdout)

    def test_allowlist_permits_only_expected_fixture_lines(self) -> None:
        mode_env = self.repo / "ticket_pilot" / "mode_env.py"
        mode_env.parent.mkdir(parents=True, exist_ok=True)
        mode_env.write_text(
            'HOST_VALUE_RE = r"localhost|127\\.0\\.0\\.1|' + "/Us" + 'ers/|/opt/homebrew|/Applications/"\n',
            encoding="utf-8",
        )
        handoff_test = self.repo / "tests" / "test_handoff_snapshot.py"
        handoff_test.parent.mkdir(parents=True, exist_ok=True)
        handoff_test.write_text(
            '            "' + "-----BEGIN " + 'RSA PRIVATE KEY-----\\n"\n',
            encoding="utf-8",
        )
        ok = self._run()
        self.assertEqual(ok.returncode, 0, ok.stdout + ok.stderr)

        mode_env.write_text(
            mode_env.read_text(encoding="utf-8") + 'OTHER = "' + "/Us" + 'ers/bob"\n',
            encoding="utf-8",
        )
        bad = self._run()
        self.assertEqual(bad.returncode, 1, bad.stdout + bad.stderr)
        self.assertIn("ticket_pilot/mode_env.py:2:", bad.stdout)

    def test_extra_pattern_file_supports_comments_blank_lines_crlf_and_case_insensitive_match(self) -> None:
        patterns = self.base / "extra.patterns"
        patterns.write_bytes(
            b"# company-specific blocklist\r\n"
            b"\r\n"
            b"   # indented comment\r\n"
            b"acme-internal-codename\r\n"
            b"(^|[^a-z])secretproject([^a-z]|$)\r\n"
        )
        ok = self._run(extra_pattern_file=str(patterns))
        self.assertEqual(ok.returncode, 0, ok.stdout + ok.stderr)

        (self.repo / "notes.md").write_text("Deploy Acme-Internal-Codename today\n", encoding="utf-8")
        bad = self._run(extra_pattern_file=str(patterns))
        self.assertEqual(bad.returncode, 1, bad.stdout + bad.stderr)
        self.assertIn("notes.md:1:", bad.stdout)

        # Second regex pattern uses word boundaries: partial word passes, standalone word fails.
        (self.repo / "notes.md").write_text("mysecretprojectname is unrelated\n", encoding="utf-8")
        boundary_ok = self._run(extra_pattern_file=str(patterns))
        self.assertEqual(boundary_ok.returncode, 0, boundary_ok.stdout + boundary_ok.stderr)

        (self.repo / "notes.md").write_text("shipped SecretProject release\n", encoding="utf-8")
        boundary_bad = self._run(extra_pattern_file=str(patterns))
        self.assertEqual(boundary_bad.returncode, 1, boundary_bad.stdout + boundary_bad.stderr)
        self.assertIn("notes.md:1:", boundary_bad.stdout)

    def test_extra_pattern_file_empty_or_comments_only_passes(self) -> None:
        empty = self.base / "empty.patterns"
        empty.write_text("", encoding="utf-8")
        res_empty = self._run(extra_pattern_file=str(empty))
        self.assertEqual(res_empty.returncode, 0, res_empty.stdout + res_empty.stderr)

        patterns = self.base / "comments-only.patterns"
        patterns.write_text("# comment only\n\n   \n", encoding="utf-8")
        res = self._run(extra_pattern_file=str(patterns))
        self.assertEqual(res.returncode, 0, res.stdout + res.stderr)

    def test_export_public_forwards_relative_extra_pattern_file(self) -> None:
        export_script = self.repo / "scripts" / "export-public.sh"
        shutil.copy2(EXPORT_PUBLIC_SRC, export_script)
        export_script.chmod(0o755)
        (self.repo / "notes.md").write_text("internal-codename-xyz\n", encoding="utf-8")
        self._git("add", ".")
        self._git("commit", "-m", "add export script and notes")

        caller_dir = self.base / "caller-export"
        caller_dir.mkdir()
        (caller_dir / "clean.patterns").write_text("unmatched-keyword\n", encoding="utf-8")
        (caller_dir / "block.patterns").write_text("INTERNAL-CODENAME-XYZ\n", encoding="utf-8")

        env = os.environ.copy()
        env["OSS_CHECK_EXTRA_PATTERN_FILE"] = "clean.patterns"
        dst_ok = self.base / "export-ok"
        res_ok = subprocess.run(
            [str(export_script), str(dst_ok)],
            cwd=caller_dir,
            capture_output=True,
            text=True,
            env=env,
        )
        self.assertEqual(res_ok.returncode, 0, res_ok.stdout + res_ok.stderr)
        self.assertFalse((dst_ok / ".git").exists())

        env["OSS_CHECK_EXTRA_PATTERN_FILE"] = "block.patterns"
        dst_bad = self.base / "export-bad"
        res_bad = subprocess.run(
            [str(export_script), str(dst_bad)],
            cwd=caller_dir,
            capture_output=True,
            text=True,
            env=env,
        )
        self.assertEqual(res_bad.returncode, 1, res_bad.stdout + res_bad.stderr)
        self.assertIn("notes.md:1:", res_bad.stdout)
        self.assertFalse((dst_bad / ".git").exists())

    def test_extra_pattern_file_relative_path_from_other_cwd(self) -> None:
        caller_dir = self.base / "caller"
        caller_dir.mkdir()
        (caller_dir / "private.patterns").write_text("forbidden-word\n", encoding="utf-8")
        (self.repo / "doc.txt").write_text("contains FORBIDDEN-WORD\n", encoding="utf-8")

        res = self._run(cwd=caller_dir, extra_pattern_file="private.patterns")
        self.assertEqual(res.returncode, 1, res.stdout + res.stderr)
        self.assertIn("doc.txt:1:", res.stdout)

    def test_extra_pattern_file_missing_or_directory_fails_closed(self) -> None:
        missing = self._run(extra_pattern_file=str(self.base / "does-not-exist.patterns"))
        self.assertNotEqual(missing.returncode, 0)
        self.assertIn("OSS_CHECK_EXTRA_PATTERN_FILE", missing.stderr)

        as_dir = self._run(extra_pattern_file=str(self.base))
        self.assertNotEqual(as_dir.returncode, 0)
        self.assertIn("OSS_CHECK_EXTRA_PATTERN_FILE", as_dir.stderr)

    def test_extra_pattern_file_invalid_regex_fails_closed(self) -> None:
        patterns = self.base / "broken.patterns"
        patterns.write_text("[unclosed-class\n", encoding="utf-8")
        res = self._run(extra_pattern_file=str(patterns))
        self.assertNotEqual(res.returncode, 0)
        self.assertNotIn("oss-check: ok", res.stdout)

    def test_public_script_has_no_hardcoded_personal_or_private_repo_rules(self) -> None:
        script_text = OSS_CHECK_SRC.read_text(encoding="utf-8")
        self.assertNotIn("NAMES=", script_text)
        self.assertNotIn("WORDS=", script_text)
        self.assertNotIn("deploy\\.yml", script_text)
        self.assertIn("OSS_CHECK_EXTRA_PATTERN_FILE", script_text)


if __name__ == "__main__":
    unittest.main()
