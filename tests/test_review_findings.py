"""Tests for review_findings schema, markdown extraction/stripping, fallback, PR dedup, and CLI."""
from __future__ import annotations

import contextlib
import io
import json
import os
import sqlite3
import subprocess
import tempfile
import unittest
from contextlib import closing
from pathlib import Path
from unittest import mock

from ticket_pilot import pipeline as P, review, review_findings as RF
from ticket_pilot import runtime
from ticket_pilot.storage import config_io
from ticket_pilot.storage import db as storage_db
from ticket_pilot.storage import schema
from ticket_pilot.storage import connection, migrations

ROOT = Path(__file__).resolve().parent.parent
TP = str(ROOT / "bin" / "tp")
SHA_1 = "a" * 40
SHA_2 = "b" * 40
SHA_3 = "c" * 40


def _seed_pr(con: sqlite3.Connection, *, gid="T-1", key="APP-1", repo="app", pr_url="https://github.com/example/app/pull/1",
             number=1, head_sha=SHA_1):
    con.execute("INSERT OR IGNORE INTO repos(name, path, github) VALUES (?, ?, ?)", (repo, "/tmp/repo", f"example/{repo}"))
    con.execute("INSERT OR IGNORE INTO tickets(gid, key, name, has_tag, assigned, repo_override) VALUES (?, ?, ?, 1, 1, ?)",
                (gid, key, f"Ticket {key}", repo))
    rid = con.execute(
        "INSERT INTO runs(ticket_gid, repo, worktree_path, ws_status, state) VALUES (?, ?, ?, 'in-review', 'active')",
        (gid, repo, f"/tmp/wt-{key}"),
    ).lastrowid
    con.execute(
        "INSERT INTO prs(url, run_id, ticket_gid, repo, github, number, title, state, head_sha) "
        "VALUES (?, ?, ?, ?, ?, ?, ?, 'OPEN', ?)",
        (pr_url, rid, gid, repo, f"example/{repo}", number, f"PR {number}", head_sha),
    )


class ReviewFindingsSchemaMigrationTest(unittest.TestCase):
    def test_fresh_db_and_migration_are_idempotent(self):
        with tempfile.TemporaryDirectory() as tmpdir:
            root = Path(tmpdir).resolve()
            db_path = root / "tp.db"
            cfg_dir = root / "config"
            cfg_dir.mkdir()
            with mock.patch.object(runtime, "DB_PATH", db_path), \
                    mock.patch.object(runtime, "CONFIG", cfg_dir), \
                    mock.patch.object(connection, "_main_connections", {}):
                config_io.config_cache_clear()
                con = storage_db.db()
                try:
                    objects = {
                        r[0]
                        for r in con.execute("SELECT name FROM sqlite_master WHERE type IN ('table', 'index')")
                    }
                    self.assertIn("review_findings", objects)
                    self.assertIn("review_findings_repo_status", objects)
                    self.assertIn("review_findings_review_id", objects)
                    self.assertIn("review_findings_pr_url", objects)
                finally:
                    connection.close_db(con)
                    config_io.config_cache_clear()

            # Simulate an older DB before review_findings existed, then run migrate_schema twice.
            with closing(sqlite3.connect(db_path)) as legacy:
                legacy.row_factory = sqlite3.Row
                legacy.execute("DROP TABLE review_findings")
                legacy.commit()
                pre = {
                    r[0]
                    for r in legacy.execute("SELECT name FROM sqlite_master WHERE type IN ('table', 'index')")
                }
                self.assertNotIn("review_findings", pre)

                migrations.migrate_schema(legacy, lambda _c: None)
                migrations.migrate_schema(legacy, lambda _c: None)
                post = {
                    r[0]
                    for r in legacy.execute("SELECT name FROM sqlite_master WHERE type IN ('table', 'index')")
                }
                self.assertTrue({
                    "review_findings",
                    "review_findings_repo_status",
                    "review_findings_review_id",
                    "review_findings_pr_url",
                } <= post)
                cols = {r[1] for r in legacy.execute("PRAGMA table_info(review_findings)")}
                self.assertEqual(
                    cols,
                    {
                        "id", "review_id", "repo", "pr_url", "head_sha", "category", "path", "symbol",
                        "summary", "rule_candidate", "status", "encoded_by", "created_at",
                    },
                )


class ReviewFindingsParsingTest(unittest.TestCase):
    def test_extract_strips_findings_fences_and_preserves_other_and_nested_fences(self):
        md = (
            "## What it does\n"
            "Updates validation.\n\n"
            "Example payload:\n"
            "```json\n"
            "{\"keep\": true}\n"
            "```\n\n"
            "Doc example (must remain intact):\n"
            "````markdown\n"
            "```findings\n"
            "[{\"category\": \"other\", \"path\": \"doc.py\", \"symbol\": \"x\", \"summary\": \"example\"}]\n"
            "```\n"
            "````\n\n"
            "```findings\n"
            "[{\"category\": \"boundary\", \"path\": \"./a/b.py:12\", \"symbol\": \"fn\", \"summary\": \"Missing check\"}]\n"
            "```\n\n"
            "~~~findings\n"
            "[{\"category\": \"dead-code\", \"path\": \"a/c.py\", \"symbol\": \"old\", \"summary\": \"Unused helper\"}]\n"
            "~~~\n\n"
            "```json findings\n"
            "[{\"category\": \"naming\", \"path\": \"a/d.py\", \"symbol\": \"v\", \"summary\": \"Mismatch\"}]\n"
            "```\n"
        )
        cleaned, blocks = RF.extract_findings_blocks(md)
        self.assertEqual(len(blocks), 3)
        self.assertIn("```json\n{\"keep\": true}\n```", cleaned)
        self.assertIn("````markdown\n```findings", cleaned)
        self.assertNotIn("Missing check", cleaned)
        self.assertNotIn("Unused helper", cleaned)
        self.assertNotIn("Mismatch", cleaned)

        parsed, warnings = RF.parse_findings_blocks(blocks)
        self.assertEqual(warnings, [])
        self.assertEqual(len(parsed), 3)
        self.assertEqual(parsed[0]["path"], "a/b.py")

    def test_extract_strips_unclosed_findings_block_at_eof(self):
        md = "## Verdict\nchanges\n\n```findings\n[{\"category\": \"security\", \"summary\": \"truncated\"}"
        cleaned, blocks = RF.extract_findings_blocks(md)
        self.assertEqual(cleaned, "## Verdict\nchanges")
        self.assertEqual(len(blocks), 1)
        items, warnings = RF.parse_findings_blocks(blocks)
        self.assertEqual(items, [])
        self.assertEqual(len(warnings), 1)

    def test_parse_payload_normalization_and_partial_errors(self):
        payload = json.dumps([
            {"category": "unknown-cat", "path": ".\\src\\main.py:10-20", "symbol": " run ",
             "summary": "Fix crash", "rule_candidate": "lint"},
            {"category": "boundary", "path": "old.py", "symbol": "legacy",
             "summary": "Old issue", "severity": "pre-existing"},
            {"category": "comment", "path": "x.py", "symbol": "y",
             "summary": "Pre-existing flag", "pre_existing": True},
            "not-an-object",
            {"category": "boundary", "path": "missing_summary.py"},
        ])
        items, warnings = RF.parse_findings_payload(payload)
        self.assertEqual(items, [{
            "category": "other",
            "path": "src/main.py",
            "symbol": "run",
            "summary": "Fix crash",
            "rule_candidate": "lint",
        }])
        self.assertEqual(len(warnings), 2)

    def test_has_findings_section_items_distinguishes_empty_and_real_findings(self):
        empty_cases = [
            "## What it does\nAdds a helper.\n\n## Verdict\napprove",
            "## Findings\n없음\n\n## Verdict\napprove",
            "## Findings\n없습니다.\n",
            "## Findings\n- 없음.\n",
            "## Findings\n**지적 사항 없음**\n",
            "## Findings\n새로운 지적 사항이 없습니다.\n",
            "## Findings\nNone\n",
            "## Findings\nNo new findings in this PR.\n",
            "## Findings\n- `old.py:12` (pre-existing): legacy bug\n",
            "## Findings\n### Pre-existing\n- `old.py:12`: legacy bug\n",
            "## What it does\n```markdown\n## Findings\n- fake bullet inside code fence\n```\n",
        ]
        for md in empty_cases:
            with self.subTest(md=md):
                self.assertFalse(RF.has_findings_section_items(md))

        non_empty_cases = [
            "## Findings\n- `ticket_pilot/review.py:10` (high): Missing validation\n",
            "## Findings\n1. `ticket_pilot/gardener.py:50` (medium): Wrong fallback\n",
            "## Findings\nNone of the handlers check auth.\n",
            "### Findings\n#### High\n- `a.py:1`: null deref\n",
        ]
        for md in non_empty_cases:
            with self.subTest(md=md):
                self.assertTrue(RF.has_findings_section_items(md))


class ReviewSaveAndDedupTest(unittest.TestCase):
    def setUp(self):
        self.con = sqlite3.connect(":memory:")
        self.con.row_factory = sqlite3.Row
        self.con.executescript(schema.SCHEMA)
        storage_db._migrate(self.con)
        self.tmp = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        self.patches = [
            mock.patch.dict(os.environ, {"TP_AGENT": ""}),
            mock.patch.object(review, "db", return_value=self.con),
            mock.patch.object(P, "db", return_value=self.con),
            mock.patch.object(review.N, "add"),
            mock.patch.object(review.wake, "notify"),
        ]
        for p in self.patches:
            p.start()
            self.addCleanup(p.stop)

    def tearDown(self):
        self.con.close()

    def _run_save(self, pr_url, sha, verdict, md_text, *, post=False, findings_file=None, manual=False):
        md_path = self.tmp / f"review-{sha[:7]}.md"
        md_path.write_text(md_text, encoding="utf-8")
        posted_texts: list[str] = []

        def fake_run(cmd, timeout=120, check=True):
            if cmd[:3] == ["gh", "pr", "comment"]:
                idx = cmd.index("--body-file")
                body_file = Path(cmd[idx + 1])
                posted_texts.append(body_file.read_text(encoding="utf-8"))
                body_file.unlink(missing_ok=True)
                return subprocess.CompletedProcess(cmd, 0, stdout=f"{pr_url}#issuecomment-1\n", stderr="")
            raise AssertionError(f"unexpected command: {cmd}")

        out_buf = io.StringIO()
        err_buf = io.StringIO()
        with mock.patch.object(review, "run", side_effect=fake_run), \
                contextlib.redirect_stdout(out_buf), \
                contextlib.redirect_stderr(err_buf):
            P.review_save(pr_url, sha, verdict, str(md_path), "summary", post=post,
                          findings_file=findings_file, manual=manual)
        return json.loads(out_buf.getvalue()), err_buf.getvalue(), posted_texts

    def test_post_strips_findings_block_and_saves_structured_rows(self):
        pr_url = "https://github.com/example/app/pull/1"
        _seed_pr(self.con, gid="T-1", key="APP-1", repo="app", pr_url=pr_url, number=1, head_sha=SHA_1)
        md = (
            "## What it does\nAdds parser.\n\n"
            "## Findings\n- `ticket_pilot/a.py:12` (high): Missing null check\n\n"
            "```json\n{\"kept\": 1}\n```\n\n"
            "```findings\n"
            + json.dumps([{
                "category": "boundary",
                "path": "./ticket_pilot/a.py:12",
                "symbol": "parse_item",
                "summary": "Missing null check",
                "rule_candidate": "Enforce non-null helper",
            }])
            + "\n```\n"
        )
        res, err, posted = self._run_save(pr_url, SHA_1, "changes", md, post=True)
        self.assertEqual(err, "")
        self.assertTrue(res["saved"])
        self.assertEqual(res["findings_saved"], 1)
        self.assertEqual(len(posted), 1)
        self.assertIn("```json\n{\"kept\": 1}\n```", posted[0])
        self.assertNotIn("```findings", posted[0])
        self.assertNotIn("Enforce non-null helper", posted[0])

        rv = self.con.execute("SELECT body FROM reviews ORDER BY id DESC LIMIT 1").fetchone()
        self.assertNotIn("```findings", rv["body"])
        self.assertIn("```json\n{\"kept\": 1}\n```", rv["body"])

        rows = RF.list_findings(self.con, repo="app")
        self.assertEqual(len(rows), 1)
        self.assertEqual(rows[0]["category"], "boundary")
        self.assertEqual(rows[0]["path"], "ticket_pilot/a.py")
        self.assertEqual(rows[0]["symbol"], "parse_item")
        self.assertEqual(rows[0]["status"], "open")
        self.assertIsNone(rows[0]["encoded_by"])

    def test_malformed_json_fallback_keeps_review_and_strips_comment(self):
        pr_url = "https://github.com/example/app/pull/2"
        _seed_pr(self.con, gid="T-2", key="APP-2", repo="app", pr_url=pr_url, number=2, head_sha=SHA_1)
        md = "## Findings\n- issue\n\n```findings\n[{broken json\n```\n"
        res, err, posted = self._run_save(pr_url, SHA_1, "changes", md, post=True)
        self.assertIn("warning:", err)
        self.assertIn("findings_warning", res)
        self.assertEqual(res["findings_saved"], 0)
        self.assertNotIn("```findings", posted[0])
        self.assertNotIn("broken json", posted[0])
        self.assertEqual(self.con.execute("SELECT count(*) FROM reviews").fetchone()[0], 1)
        self.assertEqual(self.con.execute("SELECT count(*) FROM review_findings").fetchone()[0], 0)

    def test_findings_file_overrides_embedded_block_and_bad_file_falls_back(self):
        pr_url = "https://github.com/example/app/pull/3"
        _seed_pr(self.con, gid="T-3", key="APP-3", repo="app", pr_url=pr_url, number=3, head_sha=SHA_1)
        fpath = self.tmp / "findings.json"
        fpath.write_text(json.dumps([
            {"category": "type-safety", "path": "x.ts", "symbol": "foo", "summary": "Avoid any"},
        ]), encoding="utf-8")
        md = "## Findings\nClean\n\n```findings\n[{\"category\": \"other\", \"path\": \"y.py\", \"summary\": \"ignored\"}]\n```\n"
        res, err, _ = self._run_save(pr_url, SHA_1, "changes", md, post=False, findings_file=str(fpath))
        self.assertEqual(err, "")
        self.assertEqual(res["findings_saved"], 1)
        rows = RF.list_findings(self.con, pr_url=pr_url)
        self.assertEqual([(r["category"], r["path"], r["symbol"]) for r in rows], [("type-safety", "x.ts", "foo")])

        # Bad JSON or unreadable UTF-8 in --findings file still saves review without crashing
        bad_fpath = self.tmp / "bad.json"
        bad_fpath.write_text("{not json", encoding="utf-8")
        res2, err2, _ = self._run_save(pr_url, SHA_2, "approve", "## Verdict\napprove", post=False, findings_file=str(bad_fpath))
        self.assertIn("warning:", err2)
        self.assertEqual(res2["findings_saved"], 0)

        bin_fpath = self.tmp / "bin.json"
        bin_fpath.write_bytes(b"\xff\xfe\x00\x01")
        res3, err3, _ = self._run_save(pr_url, SHA_3, "approve", "## Verdict\napprove", post=False, findings_file=str(bin_fpath))
        self.assertIn("warning:", err3)
        self.assertEqual(res3["findings_saved"], 0)
        self.assertEqual(self.con.execute("SELECT count(*) FROM reviews WHERE pr_url=?", (pr_url,)).fetchone()[0], 3)

    def test_source_check_reviews_do_not_save_findings(self):
        pr_url = "https://github.com/example/app/pull/4"
        _seed_pr(self.con, gid="T-4", key="APP-4", repo="app", pr_url=pr_url, number=4, head_sha=SHA_1)
        rid = self.con.execute(
            "INSERT INTO reviews(pr_url, ticket_gid, head_sha, verdict, summary, body, source, created_at) "
            "VALUES (?, 'T-4', ?, 'changes', 'check failed', 'body', 'check', '2026-12-07T00:00:00+00:00')",
            (pr_url, SHA_1),
        ).lastrowid
        res = RF.save_findings(self.con, rid, [{"category": "test-missing", "path": "a.py", "summary": "missing"}])
        self.assertEqual(res, {"saved": 0, "skipped_duplicate": 0})
        self.assertEqual(self.con.execute("SELECT count(*) FROM review_findings").fetchone()[0], 0)

    def test_multi_round_pr_dedup_and_cross_pr_summary(self):
        pr1 = "https://github.com/example/app/pull/10"
        pr2 = "https://github.com/example/app/pull/11"
        _seed_pr(self.con, gid="T-10", key="APP-10", repo="app", pr_url=pr1, number=10, head_sha=SHA_1)
        _seed_pr(self.con, gid="T-11", key="APP-11", repo="app", pr_url=pr2, number=11, head_sha=SHA_3)

        # Round 1 on PR #10 (with intra-review duplicate of the same finding)
        md_r1 = "```findings\n" + json.dumps([
            {"category": "boundary", "path": "./app/db.py:42", "symbol": "save", "summary": "Missing tx"},
            {"category": "boundary", "path": "app/db.py:99", "symbol": "save", "summary": "Rephrased intra-round"},
            {"category": "dead-code", "path": "app/old.py", "symbol": "unused_fn", "summary": "Unused in PR10 only"},
        ]) + "\n```"
        r1, _, _ = self._run_save(pr1, SHA_1, "changes", md_r1, post=False)
        self.assertEqual(r1["findings_saved"], 2)
        self.assertEqual(r1["findings_skipped_duplicate"], 1)

        # Round 2 on PR #10 re-reports boundary app/db.py::save (at new line with different phrasing) + one new finding
        md_r2 = "```findings\n" + json.dumps([
            {"category": "boundary", "path": "app/db.py:55", "symbol": "save", "summary": "Still missing tx"},
            {"category": "test-missing", "path": "tests/test_db.py", "symbol": "", "summary": "No unit test"},
        ]) + "\n```"
        r2, _, _ = self._run_save(pr1, SHA_2, "changes", md_r2, post=False)
        self.assertEqual(r2["findings_saved"], 1)
        self.assertEqual(r2["findings_skipped_duplicate"], 1)

        # PR #11 reports the same boundary pattern -> counted as 2nd distinct PR
        md_pr2 = "```findings\n" + json.dumps([
            {"category": "boundary", "path": "app/db.py:12", "symbol": "save", "summary": "Missing tx in PR 11"},
        ]) + "\n```"
        r_pr2, _, _ = self._run_save(pr2, SHA_3, "changes", md_pr2, post=False)
        self.assertEqual(r_pr2["findings_saved"], 1)

        # Even if raw duplicate rows exist in DB for PR #10, dedup_pr and summarize_findings deduplicate per PR.
        rid = self.con.execute("SELECT id FROM reviews WHERE pr_url=? LIMIT 1", (pr1,)).fetchone()["id"]
        self.con.execute(
            "INSERT INTO review_findings(review_id, repo, pr_url, head_sha, category, path, symbol, summary, created_at) "
            "VALUES (?, 'app', ?, ?, 'dead-code', 'app/old.py', 'unused_fn', 'Raw duplicate', '2026-12-07T01:00:00+00:00')",
            (rid, pr1, SHA_2),
        )
        deduped = RF.list_findings(self.con, repo="app", dedup_pr=True)
        self.assertEqual(len(deduped), 4)

        summary_ge2 = RF.summarize_findings(self.con, repo="app", status="open", min_occurrences=2)
        self.assertEqual(len(summary_ge2), 1)
        self.assertEqual(summary_ge2[0]["category"], "boundary")
        self.assertEqual(summary_ge2[0]["path"], "app/db.py")
        self.assertEqual(summary_ge2[0]["symbol"], "save")
        self.assertEqual(summary_ge2[0]["pr_count"], 2)
        self.assertEqual(summary_ge2[0]["pr_urls"], [pr1, pr2])

        summary_all = RF.summarize_findings(self.con, repo="app", status="open", min_occurrences=1)
        dead = [g for g in summary_all if g["category"] == "dead-code"]
        self.assertEqual(len(dead), 1)
        self.assertEqual(dead[0]["pr_count"], 1)
        self.assertEqual(dead[0]["finding_count"], 2)

    def test_status_updates_and_validation(self):
        pr_url = "https://github.com/example/app/pull/20"
        _seed_pr(self.con, gid="T-20", key="APP-20", repo="app", pr_url=pr_url, number=20, head_sha=SHA_1)
        md = "```findings\n" + json.dumps([
            {"category": "naming", "path": "a.py", "symbol": "f1", "summary": "S1"},
            {"category": "comment", "path": "b.py", "symbol": "f2", "summary": "S2"},
        ]) + "\n```"
        self._run_save(pr_url, SHA_1, "changes", md, post=False)
        ids = [r["id"] for r in RF.list_findings(self.con)]
        self.assertEqual(len(ids), 2)

        updated = RF.update_findings_status(self.con, [ids[0]], "encoded", encoded_by="PR #258")
        self.assertEqual(updated[0]["status"], "encoded")
        self.assertEqual(updated[0]["encoded_by"], "PR #258")

        wontfix = RF.update_findings_status(self.con, [ids[1]], "wontfix", encoded_by="too noisy")
        self.assertEqual(wontfix[0]["status"], "wontfix")
        self.assertEqual(wontfix[0]["encoded_by"], "too noisy")

        # Reopening clears encoded_by when encoded_by is omitted
        reopened = RF.update_findings_status(self.con, ids, "open")
        self.assertEqual([(r["status"], r["encoded_by"]) for r in reopened], [("open", None), ("open", None)])

        # Missing id raises FindingError and leaves DB untouched
        with self.assertRaises(RF.FindingError):
            RF.update_findings_status(self.con, [ids[0], 999999], "encoded", encoded_by="PR #1")
        self.assertEqual([r["status"] for r in RF.list_findings(self.con)], ["open", "open"])

        with self.assertRaises(RF.FindingError):
            RF.update_findings_status(self.con, [ids[0]], "bogus")

    def test_auto_review_requires_findings_block_or_file_and_allows_empty_array(self):
        pr_url = "https://github.com/example/app/pull/30"
        _seed_pr(self.con, gid="T-30", key="APP-30", repo="app", pr_url=pr_url, number=30, head_sha=SHA_1)

        with mock.patch.dict(os.environ, {"TP_AGENT": "auto-review"}):
            with self.assertRaises(SystemExit) as ex:
                self._run_save(pr_url, SHA_1, "approve", "## Findings\n없음\n", post=True)
            self.assertIn("```findings", str(ex.exception))
            self.assertIn("tp review-save", str(ex.exception))
            self.assertEqual(self.con.execute("SELECT count(*) FROM reviews").fetchone()[0], 0)
            self.assertEqual(self.con.execute("SELECT count(*) FROM review_findings").fetchone()[0], 0)

            res, err, posted = self._run_save(
                pr_url, SHA_1, "approve", "## Findings\n없음\n\n```findings\n[]\n```\n", post=True
            )
            self.assertEqual(err, "")
            self.assertTrue(res["saved"])
            self.assertEqual(res["findings_saved"], 0)
            self.assertNotIn("findings_warning", res)
            self.assertNotIn("```findings", posted[0])

            fpath = self.tmp / "auto-findings.json"
            fpath.write_text("[]", encoding="utf-8")
            res2, err2, _ = self._run_save(
                pr_url, SHA_2, "approve", "## Findings\n없음\n", post=False, findings_file=str(fpath)
            )
            self.assertEqual(err2, "")
            self.assertTrue(res2["saved"])

    def test_non_auto_review_blocks_only_unstructured_findings_items_and_allows_manual_or_legacy(self):
        pr_url = "https://github.com/example/app/pull/31"
        _seed_pr(self.con, gid="T-31", key="APP-31", repo="app", pr_url=pr_url, number=31, head_sha=SHA_1)

        # manual=False with real bullets under ## Findings and no ```findings block is blocked
        with self.assertRaises(SystemExit) as ex:
            self._run_save(
                pr_url,
                SHA_1,
                "changes",
                "## Findings\n- `ticket_pilot/a.py:1` (high): Missing check\n",
                post=True,
                manual=False,
            )
        self.assertIn("```findings", str(ex.exception))
        self.assertEqual(self.con.execute("SELECT count(*) FROM reviews").fetchone()[0], 0)

        # manual=False legacy plain review / empty Findings passes
        r_plain, _, _ = self._run_save(pr_url, SHA_1, "approve", "looks good", post=False, manual=False)
        self.assertTrue(r_plain["saved"])
        r_empty, _, _ = self._run_save(pr_url, SHA_2, "approve", "## Findings\n없음\n", post=False, manual=False)
        self.assertTrue(r_empty["saved"])

        # manual=True without ```findings block passes even when ## Findings has items
        r_manual, _, _ = self._run_save(
            pr_url,
            SHA_3,
            "changes",
            "## Findings\n- `ticket_pilot/a.py:1` (high): Manual note\n",
            post=False,
            manual=True,
        )
        self.assertTrue(r_manual["saved"])

    def test_review_prompt_requires_findings_block_and_empty_array(self):
        prompt = (ROOT / "prompts" / "automation_review.md").read_text(encoding="utf-8")
        self.assertIn("REQUIRED", prompt)
        self.assertIn("```findings\n      []\n", prompt)
        self.assertIn("will fail and refuse to post", prompt)


class ReviewFindingsCliTest(unittest.TestCase):
    def test_cli_end_to_end_review_save_and_review_findings(self):
        with tempfile.TemporaryDirectory() as tmpdir:
            root = Path(tmpdir).resolve()
            db_path = root / "tp.db"
            env = {**os.environ, "TP_DB": str(db_path)}

            # Initialize schema via CLI and seed two PRs
            p_init = subprocess.run([TP, "review-findings", "list", "--json"], env=env, capture_output=True, text=True, timeout=30)
            self.assertEqual(p_init.returncode, 0, p_init.stderr)
            self.assertEqual(json.loads(p_init.stdout), [])

            with closing(sqlite3.connect(db_path)) as con:
                con.row_factory = sqlite3.Row
                _seed_pr(con, gid="T-1", key="APP-1", repo="app", pr_url="https://github.com/example/app/pull/1", number=1)
                _seed_pr(con, gid="T-2", key="APP-2", repo="app", pr_url="https://github.com/example/app/pull/2", number=2)
                con.commit()

            review1 = root / "r1.md"
            review1.write_text(
                "## Findings\n- Missing guard\n\n```findings\n"
                + json.dumps([
                    {"category": "boundary", "path": "a.py:5", "symbol": "run", "summary": "Check input"},
                    {"category": "security", "path": "b.py", "symbol": "auth", "summary": "Validate token"},
                ])
                + "\n```\n",
                encoding="utf-8",
            )
            review2 = root / "r2.md"
            review2.write_text(
                "## Findings\n- Same guard\n\n```findings\n"
                + json.dumps([
                    {"category": "boundary", "path": "a.py:9", "symbol": "run", "summary": "Check input again"},
                ])
                + "\n```\n",
                encoding="utf-8",
            )

            s1 = subprocess.run(
                [TP, "review-save", "--pr", "https://github.com/example/app/pull/1", "--sha", SHA_1,
                 "--verdict", "changes", "--summary", "r1", "--file", str(review1), "--no-post"],
                env=env, capture_output=True, text=True, timeout=30,
            )
            self.assertEqual(s1.returncode, 0, s1.stderr)
            self.assertEqual(json.loads(s1.stdout)["findings_saved"], 2)

            s2 = subprocess.run(
                [TP, "review-save", "--pr", "https://github.com/example/app/pull/2", "--sha", SHA_2,
                 "--verdict", "changes", "--summary", "r2", "--file", str(review2), "--no-post"],
                env=env, capture_output=True, text=True, timeout=30,
            )
            self.assertEqual(s2.returncode, 0, s2.stderr)
            self.assertEqual(json.loads(s2.stdout)["findings_saved"], 1)

            listed = subprocess.run(
                [TP, "review-findings", "list", "--repo", "app", "--status", "open", "--json"],
                env=env, capture_output=True, text=True, timeout=30,
            )
            self.assertEqual(listed.returncode, 0, listed.stderr)
            items = json.loads(listed.stdout)
            self.assertEqual(len(items), 3)

            summ = subprocess.run(
                [TP, "review-findings", "summary", "--repo", "app", "--min-occurrences", "2", "--json"],
                env=env, capture_output=True, text=True, timeout=30,
            )
            self.assertEqual(summ.returncode, 0, summ.stderr)
            groups = json.loads(summ.stdout)
            self.assertEqual(len(groups), 1)
            self.assertEqual(groups[0]["category"], "boundary")
            self.assertEqual(groups[0]["pr_count"], 2)

            boundary_ids = [str(i) for i in groups[0]["finding_ids"]]
            upd = subprocess.run(
                [TP, "review-findings", "update", *boundary_ids, "--status", "encoded", "--encoded-by", "PR #100", "--json"],
                env=env, capture_output=True, text=True, timeout=30,
            )
            self.assertEqual(upd.returncode, 0, upd.stderr)
            upd_rows = json.loads(upd.stdout)
            self.assertEqual(len(upd_rows), 2)
            self.assertTrue(all(r["status"] == "encoded" and r["encoded_by"] == "PR #100" for r in upd_rows))

            open_after = subprocess.run(
                [TP, "review-findings", "list", "--status", "open", "--json"],
                env=env, capture_output=True, text=True, timeout=30,
            )
            self.assertEqual(len(json.loads(open_after.stdout)), 1)


if __name__ == "__main__":
    unittest.main()
