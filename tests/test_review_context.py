"""Unit tests for PR review context prefetching and caching (TOOTHPASTE-385)."""
from __future__ import annotations

import sqlite3
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from ticket_pilot import briefs, checks, review, review_context, runtime
from ticket_pilot.runtime import ROOT as REPO_ROOT
from ticket_pilot.storage import db as storage_db
from ticket_pilot.storage import schema

SHA_1 = "1" * 40
SHA_2 = "2" * 40
PR_URL = "https://github.com/example/demo/pull/385"

SAMPLE_PR_META = {
    "title": "[DEMO-385] Prefetch review context",
    "body": "## Summary\nPre-fetches PR context.\n\n## Testing\nUnit tests.",
    "additions": 42,
    "deletions": 7,
    "files": [
        {"path": "ticket_pilot/review_context.py", "additions": 40, "deletions": 0},
        {"path": "ticket_pilot/review.py", "additions": 2, "deletions": 7},
    ],
    "commits": [
        {"oid": SHA_1, "messageHeadline": "[DEMO-385] Add context bundle"},
    ],
}


def _make_db() -> sqlite3.Connection:
    con = sqlite3.connect(":memory:")
    con.row_factory = sqlite3.Row
    con.executescript(schema.SCHEMA)
    storage_db._migrate(con)
    return con


def _seed_pr(
    con: sqlite3.Connection,
    *,
    pr_url: str = PR_URL,
    github: str = "example/demo",
    number: int = 385,
    head_sha: str = SHA_1,
    worktree_path: str = "/tmp/nonexistent-wt",
    check_override: str | None = None,
    check_override_sha: str | None = None,
) -> int:
    con.execute(
        "INSERT INTO tickets(gid, key, name, url, has_tag, assigned, repo_override, check_override, check_override_sha) "
        "VALUES ('T-385', 'DEMO-385', 'Prefetch review context', 'https://github.com/example/demo/issues/385', "
        "1, 1, 'demo', ?, ?)",
        (check_override, check_override_sha),
    )
    rid = con.execute(
        "INSERT INTO runs(ticket_gid, repo, worktree_path, ws_status, state, branch) "
        "VALUES ('T-385', 'demo', ?, 'in-review', 'active', 'tp/demo-385')",
        (worktree_path,),
    ).lastrowid
    assert rid is not None
    con.execute(
        "INSERT INTO prs(url, run_id, ticket_gid, repo, github, number, title, state, head_sha) "
        "VALUES (?, ?, 'T-385', 'demo', ?, ?, '[DEMO-385] Prefetch', 'OPEN', ?)",
        (pr_url, rid, github, number, head_sha),
    )
    con.commit()
    return rid


class ReviewContextPrefetchTest(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        self.root = self.tmp / "root"
        self.data_dir = self.root / "data"
        self.data_dir.mkdir(parents=True, exist_ok=True)
        self.enterContext(mock.patch.object(review, "ROOT", self.root))
        self.enterContext(mock.patch.object(runtime, "DATA", self.data_dir))
        self.enterContext(mock.patch.object(review, "project_map", return_value={"repos": {"demo": {}}}))
        self.con = _make_db()
        self.addCleanup(self.con.close)

    def _init_git_worktree(self) -> tuple[Path, str, str]:
        wt = self.tmp / "wt"
        wt.mkdir()
        git = lambda *args: subprocess.run(  # noqa: E731
            ["git", "-C", str(wt), *args],
            check=True,
            capture_output=True,
            text=True,
        ).stdout.strip()
        git("init", "-q")
        git("config", "user.name", "Test User")
        git("config", "user.email", "test@example.com")
        (wt / "app.py").write_text("x = 1\n", encoding="utf-8")
        git("add", "app.py")
        git("commit", "-q", "-m", "base")
        (wt / "app.py").write_text("x = 2\n# round 1 change\n", encoding="utf-8")
        git("add", "app.py")
        git("commit", "-q", "-m", "round 1")
        sha1 = git("rev-parse", "HEAD")
        (wt / "app.py").write_text("x = 3\n# round 2 change\n", encoding="utf-8")
        git("add", "app.py")
        git("commit", "-q", "-m", "round 2")
        sha2 = git("rev-parse", "HEAD")
        return wt, sha1, sha2

    def test_round1_review_queue_builds_bundle_and_caches(self) -> None:
        briefs.write_brief(self.root, "T-385", "# DEMO-385\nOriginal brief instructions.")
        check_log = self.data_dir / "checks" / "pytest.log"
        check_log.parent.mkdir(parents=True, exist_ok=True)
        check_log.write_text("flaky attempt 1 failed\nattempt 2 passed\n", encoding="utf-8")

        _seed_pr(self.con)
        self.con.execute(
            "INSERT INTO checks(pr_url, head_sha, name, status, cmd, log_path) "
            "VALUES (?, ?, 'unit', 'flaky', 'pytest', ?)",
            (PR_URL, SHA_1, str(check_log)),
        )
        self.con.commit()

        diff_out = "diff --git a/a.py b/a.py\n+print('round1')\n"
        repo_cfg = {"repos": {"demo": {"checks": [{"name": "unit", "cmd": "pytest"}]}}}
        with (
            mock.patch.object(checks, "project_map", return_value=repo_cfg),
            mock.patch.object(review_context, "gh_json", return_value=SAMPLE_PR_META) as m_gh_json,
            mock.patch.object(
                review_context.proc,
                "run",
                return_value=subprocess.CompletedProcess(["gh", "pr", "diff"], 0, stdout=diff_out, stderr=""),
            ) as m_run,
        ):
            q1 = review.review_queue(self.con)
            q2 = review.review_queue(self.con)

        self.assertEqual(len(q1), 1)
        item = q1[0]
        # Existing review_queue schema preserved + context_file added
        for key in (
            "pr_url", "github", "number", "title", "head_sha", "ticket", "ticket_title",
            "asana_url", "worktree_path", "repo_path", "repo_instructions", "brief_file",
            "round", "previous_review", "checks", "check_override", "context_file",
        ):
            self.assertIn(key, item)
        self.assertEqual(item["round"], 1)
        ctx_path = Path(item["context_file"])
        self.assertTrue(ctx_path.is_file())
        self.assertEqual(ctx_path.parent, self.data_dir / "reviews" / "context")
        self.assertEqual(ctx_path.name, f"example_demo-385-{SHA_1[:7]}.md")

        # Second call hit cache without extra gh calls
        self.assertEqual(q2[0]["context_file"], item["context_file"])
        self.assertEqual(m_gh_json.call_count, 1)
        self.assertEqual(m_run.call_count, 1)

        text = ctx_path.read_text(encoding="utf-8")
        self.assertIn("[DEMO-385] Prefetch review context", text)
        self.assertIn("`+42` / `-7` across 2 file(s)", text)
        self.assertIn("`ticket_pilot/review_context.py` (`+40` / `-0`)", text)
        self.assertIn("Original brief instructions.", text)
        self.assertIn("**unit**: `flaky`", text)
        self.assertIn("flaky attempt 1 failed", text)
        self.assertIn("## Diff (full PR)", text)
        self.assertIn("+print('round1')", text)

    def test_round2_incremental_diff_uses_git_diff_and_includes_previous_review(self) -> None:
        wt, sha1, sha2 = self._init_git_worktree()
        _seed_pr(self.con, head_sha=sha2, worktree_path=str(wt))
        self.con.execute(
            "INSERT INTO reviews(pr_url, ticket_gid, head_sha, verdict, summary, body) "
            "VALUES (?, 'T-385', ?, 'changes', 'Fix x value', '## Findings\n- Change x to 3')",
            (PR_URL, sha1),
        )
        self.con.commit()

        with mock.patch.object(review_context, "gh_json", return_value=SAMPLE_PR_META):
            q = review.review_queue(self.con)

        self.assertEqual(len(q), 1)
        item = q[0]
        self.assertEqual(item["round"], 2)
        ctx_path = Path(item["context_file"])
        self.assertTrue(ctx_path.is_file())
        self.assertEqual(ctx_path.name, f"example_demo-385-{sha2[:7]}-r2.md")

        text = ctx_path.read_text(encoding="utf-8")
        self.assertIn("## Previous Review", text)
        self.assertIn("Fix x value", text)
        self.assertIn("Change x to 3", text)
        self.assertIn(f"## Diff (incremental {sha1[:7]}..{sha2[:7]})", text)
        self.assertIn("+# round 2 change", text)
        self.assertIn("-# round 1 change", text)

    def test_round2_same_head_notes_no_new_commits(self) -> None:
        _seed_pr(self.con, head_sha=SHA_1)
        self.con.execute(
            "INSERT INTO reviews(pr_url, ticket_gid, head_sha, verdict, summary, body, rework_at) "
            "VALUES (?, 'T-385', ?, 'changes', 'Clarify', 'Please explain', '2026-01-01T00:00:00Z')",
            (PR_URL, SHA_1),
        )
        self.con.commit()

        with (
            mock.patch.object(review_context, "gh_json", return_value=SAMPLE_PR_META),
            mock.patch.object(review_context.proc, "run") as m_run,
        ):
            q = review.review_queue(self.con)

        m_run.assert_not_called()
        ctx_path = Path(q[0]["context_file"])
        text = ctx_path.read_text(encoding="utf-8")
        self.assertIn("## Diff (no-new-commits)", text)
        self.assertIn("Head SHA is unchanged since the previous review", text)

    def test_round2_falls_back_to_gh_pr_diff_when_incremental_git_diff_fails(self) -> None:
        _seed_pr(self.con, head_sha=SHA_2, worktree_path=str(self.tmp / "missing-wt"))
        self.con.execute(
            "INSERT INTO reviews(pr_url, ticket_gid, head_sha, verdict, summary, body) "
            "VALUES (?, 'T-385', ?, 'changes', 'Old', 'Old body')",
            (PR_URL, SHA_1),
        )
        self.con.commit()

        with (
            mock.patch.object(review_context, "gh_json", return_value=SAMPLE_PR_META),
            mock.patch.object(
                review_context.proc,
                "run",
                return_value=subprocess.CompletedProcess(["gh", "pr", "diff"], 0, stdout="+fallback\n", stderr=""),
            ),
        ):
            q = review.review_queue(self.con)

        text = Path(q[0]["context_file"]).read_text(encoding="utf-8")
        self.assertIn("full PR fallback", text)
        self.assertIn("+fallback", text)

    def test_large_diff_is_truncated_with_notice(self) -> None:
        huge_diff = "".join(f"+line {i:04d} {'x' * 40}\n" for i in range(100))
        item = {
            "pr_url": PR_URL,
            "github": "example/demo",
            "number": 385,
            "head_sha": SHA_1,
            "ticket": "DEMO-385",
            "ticket_title": "Huge diff",
            "worktree_path": str(self.tmp / "wt"),
            "brief_file": None,
            "round": 1,
            "previous_review": None,
            "checks": [],
            "check_override": None,
        }
        with (
            mock.patch.object(review_context, "gh_json", return_value=SAMPLE_PR_META),
            mock.patch.object(
                review_context.proc,
                "run",
                return_value=subprocess.CompletedProcess(["gh", "pr", "diff"], 0, stdout=huge_diff, stderr=""),
            ),
        ):
            path_str = review_context.prepare_review_context(item, data_dir=self.data_dir, max_diff_chars=500)

        self.assertIsNotNone(path_str)
        assert path_str is not None
        text = Path(path_str).read_text(encoding="utf-8")
        self.assertIn("DIFF TRUNCATED", text)
        self.assertIn("limit 500 chars", text)
        self.assertIn("+line 0000", text)
        self.assertNotIn("+line 0099", text)

    def test_fallback_returns_none_when_gh_fails(self) -> None:
        _seed_pr(self.con)
        with mock.patch.object(review_context, "gh_json", side_effect=RuntimeError("gh failed")):
            q_meta_fail = review.review_queue(self.con)
        self.assertEqual(len(q_meta_fail), 1)
        self.assertIsNone(q_meta_fail[0]["context_file"])

        with (
            mock.patch.object(review_context, "gh_json", return_value=SAMPLE_PR_META),
            mock.patch.object(review_context.proc, "run", side_effect=RuntimeError("diff failed")),
        ):
            q_diff_fail = review.review_queue(self.con)
        self.assertEqual(len(q_diff_fail), 1)
        self.assertIsNone(q_diff_fail[0]["context_file"])

        with (
            mock.patch.object(review_context, "gh_json", return_value=SAMPLE_PR_META),
            mock.patch.object(
                review_context.proc,
                "run",
                side_effect=UnicodeDecodeError("utf-8", b"\xff", 0, 1, "invalid start byte"),
            ),
        ):
            q_decode_fail = review.review_queue(self.con)
        self.assertEqual(len(q_decode_fail), 1)
        self.assertIsNone(q_decode_fail[0]["context_file"])

    def test_cache_invalidates_when_check_override_changes(self) -> None:
        _seed_pr(self.con)
        with (
            mock.patch.object(review_context, "gh_json", return_value=SAMPLE_PR_META) as m_gh_json,
            mock.patch.object(
                review_context.proc,
                "run",
                return_value=subprocess.CompletedProcess(["gh", "pr", "diff"], 0, stdout="+a\n", stderr=""),
            ),
        ):
            q1 = review.review_queue(self.con)
            self.con.execute(
                "UPDATE tickets SET check_override='unrelated base failure', check_override_sha=? WHERE gid='T-385'",
                (SHA_1,),
            )
            self.con.commit()
            q2 = review.review_queue(self.con)

        self.assertEqual(m_gh_json.call_count, 2)
        text = Path(q2[0]["context_file"]).read_text(encoding="utf-8")
        self.assertIn("unrelated base failure", text)
        self.assertEqual(q1[0]["context_file"], q2[0]["context_file"])

    def test_automation_review_prompt_mentions_context_file_and_fallback(self) -> None:
        prompt = (REPO_ROOT / "prompts" / "automation_review.md").read_text(encoding="utf-8")
        self.assertIn("context_file", prompt)
        self.assertIn("Do NOT re-run `gh pr view` or `gh pr diff`", prompt)
        self.assertIn("worktree_path", prompt)


if __name__ == "__main__":
    unittest.main()
