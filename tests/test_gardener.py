"""TOOTHPASTE-258: Codebase gardener automation, config validation, precheck, queue, and /no-prose audits."""
from __future__ import annotations

import contextlib
import http.client
import io
import json
import os
import subprocess
import tempfile
import threading
import unittest
from datetime import datetime, timedelta, timezone
from http.server import ThreadingHTTPServer
from pathlib import Path
from unittest import mock

from ticket_pilot import (
    automation,
    cli,
    config as G,
    core,
    gardener,
    precheck,
    review_findings,
    runner,
    server as S,
    tick,
    wake,
)
from ticket_pilot.storage import connection

NOW = datetime(2026, 12, 7, 12, 0, tzinfo=timezone.utc)


def _git(cwd: Path, *args: str) -> str:
    return subprocess.run(
        ["git", "-C", str(cwd), *args],
        check=True,
        capture_output=True,
        text=True,
        env={
            **os.environ,
            "GIT_AUTHOR_NAME": "Tester",
            "GIT_AUTHOR_EMAIL": "tester@example.test",
            "GIT_COMMITTER_NAME": "Tester",
            "GIT_COMMITTER_EMAIL": "tester@example.test",
        },
    ).stdout


class GardenerTest(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        self.db_path = self.tmp / "tp.db"
        self.repo_dir = self.tmp / "app"
        self.repo_dir.mkdir()
        (self.repo_dir / "AGENTS.md").write_text(
            "# AGENTS.md\n\n| 규칙 | 강제 장치 |\n|---|---|\n| No bare except | ruff |\n",
            encoding="utf-8",
        )
        self.other_dir = self.tmp / "api"
        self.other_dir.mkdir()

        self.enterContext(mock.patch.object(core, "DB_PATH", self.db_path))
        self.enterContext(mock.patch.object(core, "DATA", self.tmp / "data"))
        self.enterContext(mock.patch.object(tick, "DATA", self.tmp / "data"))
        self.enterContext(mock.patch.object(connection, "_main_connections", {}))
        self.enterContext(mock.patch.dict(os.environ, {"TP_MODE": "host", "TP_AGENT": ""}))

        self.con = core.db()
        self.addCleanup(core.close_db, self.con)

        self.doc = core.effective_config({
            "settings": {"garden": {"enabled": True}},
            "project_map": {
                "repos": {
                    "app": {
                        "path": str(self.repo_dir),
                        "github": "org/app",
                        "garden": {
                            "enabled": True,
                            "interval": "weekly",
                            "max_prs": 1,
                            "min_occurrences": 2,
                            "min_merged_prs": 1,
                            "scope": ["findings", "checks", "reverts"],
                            "prose_audit": False,
                        },
                    },
                    "api": {
                        "path": str(self.other_dir),
                        "github": "org/api",
                    },
                },
                "projects": [
                    {
                        "id": "proj-app",
                        "name": "App Project",
                        "source": "github",
                        "repos": [{"repo": "app", "role": "app", "default": True}],
                    },
                    {
                        "id": "proj-api",
                        "name": "API Project",
                        "source": "github",
                        "repos": [{"repo": "api", "role": "be", "default": True}],
                    },
                ],
            },
        })
        G.save(self.con, self.doc, actor="test")

    def _seed_review_finding(
        self,
        *,
        repo: str = "app",
        pr_url: str,
        head_sha: str,
        category: str = "boundary",
        path: str = "src/auth.py",
        symbol: str = "verify_token",
        summary: str = "missing expiry check",
        rule_candidate: str = "enforce expiry validation helper",
        status: str = "open",
        created_at: str | None = None,
    ) -> int:
        ts = created_at or (NOW - timedelta(hours=2)).isoformat()
        cur = self.con.execute(
            """INSERT INTO reviews(pr_url, ticket_gid, head_sha, verdict, summary, body, posted, created_at, source)
               VALUES(?, ?, ?, 'changes', 'summary', 'body', 1, ?, NULL)""",
            (pr_url, f"t-{pr_url}", head_sha, ts),
        )
        review_id = cur.lastrowid
        review_findings.save_findings(
            self.con,
            review_id,
            [{
                "category": category,
                "path": path,
                "symbol": symbol,
                "summary": summary,
                "rule_candidate": rule_candidate,
            }],
            repo=repo,
            pr_url=pr_url,
            head_sha=head_sha,
            created_at=ts,
        )
        fid = self.con.execute("SELECT id FROM review_findings ORDER BY id DESC LIMIT 1").fetchone()["id"]
        if status != "open":
            review_findings.update_findings_status(self.con, [fid], status, encoded_by="manual")
        self.con.commit()
        return fid

    def _seed_merged_pr(self, repo: str = "app", number: int = 1, *, merged_at: datetime | None = None) -> str:
        ts = (merged_at or (NOW - timedelta(hours=3))).isoformat()
        url = f"https://github.com/org/{repo}/pull/{number}"
        self.con.execute(
            """INSERT INTO prs(url, run_id, ticket_gid, repo, github, number, title, state, is_draft, head_sha, created_at, updated_at, merged_at)
               VALUES(?, NULL, ?, ?, ?, ?, ?, 'MERGED', 0, ?, ?, ?, ?)""",
            (url, f"t-{repo}-{number}", repo, f"org/{repo}", number, f"PR #{number}", f"sha{number}", ts, ts, ts),
        )
        self.con.commit()
        return url

    def test_defaults_and_config_storage_and_validation(self):
        self.assertEqual(core.DEFAULT_SETTINGS["garden"], {"enabled": False})
        self.assertIn(("gardener", "ticket-pilot: codebase gardener", "automation_gardener.md", 60), automation.AUTOMATIONS)
        self.assertEqual(runner.AUTOMATION_ROLES["gardener"], "check")
        self.assertIn("gardener", wake.AUTOMATION_TARGETS)
        self.assertIn("gardener", wake.TARGETS)

        stored = core.read_config(self.con)
        self.assertEqual(stored["settings"]["garden"], {"enabled": True})
        self.assertEqual(stored["project_map"]["repos"]["app"]["garden"]["interval"], "weekly")
        # Stored in config_repos.info JSON (not a separate column)
        info_row = self.con.execute("SELECT info FROM config_repos WHERE name='app'").fetchone()
        self.assertEqual(json.loads(info_row["info"])["garden"]["max_prs"], 1)

        # Global garden validation
        for bad_global in ("yes", {}, {"enabled": "true"}, {"enabled": True, "extra": 1}):
            bad_doc = {**self.doc, "settings": {**self.doc["settings"], "garden": bad_global}}
            self.assertTrue(any("global.garden" in e for e in G.validate(bad_doc)), bad_global)

        # Per-repo garden validation
        bad_gardens = [
            "invalid",
            {"unknown": 1},
            {"enabled": "yes"},
            {"interval": "hourly"},
            {"max_prs": 0},
            {"max_prs": None},
            {"max_prs": 11},
            {"min_occurrences": 0},
            {"min_merged_prs": -1},
            {"scope": []},
            {"scope": ["findings", "findings"]},
            {"scope": ["findings", "unknown"]},
            {"prose_audit": 1},
        ]
        for bad in bad_gardens:
            bad_doc = core.effective_config(self.doc)
            bad_doc["project_map"]["repos"]["app"]["garden"] = bad
            errs = G.validate(bad_doc)
            self.assertTrue(any("repo.app.garden" in e for e in errs), f"expected error for {bad}: {errs}")

    def test_precheck_global_and_repo_toggles(self):
        self._seed_merged_pr("app", 1)
        self.assertEqual(gardener.precheck(self.con, now_dt=NOW), 1)

        # Global off -> exit 1
        G.set_path("global.garden.enabled", False, actor="test")
        self.assertEqual(gardener.precheck(self.con, now_dt=NOW), 0)
        with contextlib.redirect_stdout(io.StringIO()) as out, self.assertRaises(SystemExit) as ex:
            cli.main(["precheck-gardener"])
        self.assertEqual(ex.exception.code, 1)
        self.assertEqual(out.getvalue(), "gardener queue: 0\n")

        # Global on, repo off -> exit 1
        G.set_path("global.garden.enabled", True, actor="test")
        G.set_path("repo.app.garden.enabled", False, actor="test")
        self.assertEqual(gardener.precheck(self.con, now_dt=NOW), 0)

        # Re-enable -> exit 0
        G.set_path("repo.app.garden.enabled", True, actor="test")
        with contextlib.redirect_stdout(io.StringIO()) as out, self.assertRaises(SystemExit) as ex:
            cli.main(["precheck-gardener"])
        self.assertEqual(ex.exception.code, 0)
        self.assertEqual(out.getvalue(), "gardener queue: 1\n")

    def test_precheck_interval_activity_and_open_work_gating(self):
        # No merged PRs and no open findings -> skipped
        self.assertEqual(gardener.precheck(self.con, now_dt=NOW), 0)

        # Open finding alone satisfies activity trigger even with min_merged_prs=1
        self._seed_review_finding(
            pr_url="https://github.com/org/app/pull/10",
            head_sha="aaa",
            created_at=(NOW - timedelta(days=4)).isoformat(),
        )
        self.assertEqual(gardener.precheck(self.con, now_dt=NOW), 1)

        # Record a run at NOW - 3 days -> weekly (7d) interval has not elapsed
        gardener.record_run(self.con, "app", tickets=[], note="no-op", now_dt=NOW - timedelta(days=3))
        self.assertEqual(gardener.precheck(self.con, now_dt=NOW), 0)

        # After 7 days, activity before last_run_at (NOW - 4d) does NOT count; new activity after last_run_at counts
        later = NOW + timedelta(days=5)
        self.assertEqual(gardener.precheck(self.con, now_dt=later), 0)
        self._seed_merged_pr("app", 11, merged_at=later - timedelta(hours=1))
        self.assertEqual(gardener.precheck(self.con, now_dt=later), 1)

        # Open gardener ticket for app blocks app, while another enabled repo stays eligible
        G.set_path("repo.api.garden", {"enabled": True, "min_merged_prs": 0}, actor="test")
        self.assertEqual(gardener.precheck(self.con, now_dt=later), 2)

        self.con.execute(
            """INSERT INTO tickets(gid, key, name, url, project_gid, tags, completed, assigned, stage, repo_override, skip)
               VALUES('gh:org/app#99', 'APP-99', '[gardener][app] add lint check', 'https://github.com/org/app/issues/99',
                      NULL, '["tp","gardener"]', 0, 1, 'queued', 'app', 0)"""
        )
        self.con.commit()
        st = gardener.status(self.con, now_dt=later)
        by_repo = {r["repo"]: r for r in st["repos"]}
        self.assertFalse(by_repo["app"]["eligible"])
        self.assertTrue(any("open gardener work" in r for r in by_repo["app"]["reasons"]))
        self.assertTrue(by_repo["api"]["eligible"])

        # Closing ticket restores eligibility, and open gardener PR blocks again
        self.con.execute("UPDATE tickets SET completed=1, stage='done' WHERE gid='gh:org/app#99'")
        self.con.execute(
            """INSERT INTO prs(url, run_id, ticket_gid, repo, github, number, title, state, is_draft, head_sha)
               VALUES('https://github.com/org/app/pull/100', NULL, 'gh:org/app#99', 'app', 'org/app', 100,
                      '[gardener] enforce boundary', 'OPEN', 1, 'fff')"""
        )
        self.con.commit()
        self.assertFalse(gardener.status(self.con, now_dt=later)["repos"][0]["eligible"])

    def test_pr_level_dedup_and_queue_contents(self):
        self._seed_merged_pr("app", 1)
        # Initialize git repo with a revert commit
        _git(self.repo_dir, "init")
        _git(self.repo_dir, "add", "AGENTS.md")
        _git(self.repo_dir, "commit", "-m", "initial commit")
        _git(self.repo_dir, "commit", "--allow-empty", "-m", 'Revert "bad change"')

        # Two findings on the SAME PR (even slightly different lines/summaries) -> pr_count = 1 (< min_occurrences=2)
        pr1 = "https://github.com/org/app/pull/1"
        self._seed_review_finding(pr_url=pr1, head_sha="s1", path="src/auth.py:10", symbol="verify", summary="first")
        self._seed_review_finding(pr_url=pr1, head_sha="s2", path="src/auth.py:20", symbol="verify", summary="second")

        items = gardener.queue(self.con, now_dt=NOW)
        self.assertEqual(len(items), 1)
        self.assertEqual(items[0]["findings_groups"], [])

        # Add a finding on a SECOND distinct PR for the same (category, path, symbol) -> pr_count = 2
        pr2 = self._seed_merged_pr("app", 2)
        self._seed_review_finding(pr_url=pr2, head_sha="s3", path="./src/auth.py", symbol="verify", summary="third")

        # Seed check runs: 5 passes with 0 failures -> zero_fail_costly_candidate=True
        for idx in range(5):
            self.con.execute(
                """INSERT INTO checks(pr_url, ticket_gid, head_sha, name, cmd, status, exit_code, duration_s, created_at)
                   VALUES(?, 't-1', ?, 'slow-check', 'echo ok', 'pass', 0, 12.0, ?)""",
                (pr1, f"chk{idx}", NOW.isoformat()),
            )
        self.con.commit()

        items = gardener.queue(self.con, now_dt=NOW)
        item = items[0]
        self.assertEqual(len(item["findings_groups"]), 1)
        self.assertEqual(item["findings_groups"][0]["pr_count"], 2)
        self.assertEqual(len(item["changes_reviews"]), 3)
        self.assertEqual(len(item["checks_history"]), 1)
        self.assertTrue(item["checks_history"][0]["zero_fail_costly_candidate"])
        self.assertEqual(len(item["reverts"]), 1)
        self.assertIn("Revert", item["reverts"][0]["subject"])
        self.assertTrue(item["agents_md"]["exists"])
        self.assertTrue(item["agents_md"]["has_rule_table"])

    def test_noop_record_sends_no_notification_while_ticket_record_notifies(self):
        noop = gardener.record_run(self.con, "app", tickets=[], note="반복 실수 없음", now_dt=NOW)
        self.assertEqual(noop["result"], "noop")
        self.assertFalse(noop["notified"])
        self.assertEqual(self.con.execute("SELECT COUNT(*) FROM notifications").fetchone()[0], 0)

        created = gardener.record_run(
            self.con,
            "app",
            tickets=["APP-101"],
            url="https://github.com/org/app/issues/101",
            note="경계 검증 추가 티켓 발행",
            now_dt=NOW + timedelta(minutes=1),
        )
        self.assertEqual(created["result"], "created")
        self.assertTrue(created["notified"])
        rows = self.con.execute("SELECT kind, title, body, href FROM notifications").fetchall()
        self.assertEqual(len(rows), 1)
        self.assertEqual(rows[0]["kind"], "gardener")
        self.assertIn("APP-101", rows[0]["title"])
        self.assertEqual(rows[0]["href"], "https://github.com/org/app/issues/101")

    def test_auto_gardener_ticket_create_boundary(self):
        with mock.patch.object(core, "gh_api") as gh_api:
            def fake_gh(method, path, body=None):
                if method == "POST" and path == "repos/org/app/issues":
                    return {"number": 55, "html_url": "https://github.com/org/app/issues/55", "labels": [{"name": "tp"}, {"name": "gardener"}], "assignees": []}
                raise AssertionError(f"unexpected gh_api call: {method} {path}")

            gh_api.side_effect = fake_gh
            with mock.patch.dict(os.environ, {"TP_AGENT": "auto-gardener"}):
                out = io.StringIO()
                with contextlib.redirect_stdout(out):
                    cli.main(["ticket", "create", "--project", "proj-app", "--title", "[gardener][app] add check", "--tag", "gardener", "--body", "brief"])
                parsed = json.loads(out.getvalue())
                self.assertTrue(parsed["ok"])
                self.assertEqual(parsed["key"], "APP-55")

                # auto-gardener cannot create milestones or call tp asana / tp notion directly
                err = io.StringIO()
                with contextlib.redirect_stderr(err), self.assertRaises(SystemExit) as ex:
                    cli.main(["milestone", "create", "--project", "proj-app", "--title", "ms"])
                self.assertEqual(ex.exception.code, 4)
                self.assertEqual(json.loads(err.getvalue())["code"], "write_disabled")

                with self.assertRaises(SystemExit):
                    cli.main(["asana", "comment", "123", "hi"])
                with self.assertRaises(SystemExit):
                    cli.main(["notion", "comment", "NT-1", "hi"])

            # Other automations remain blocked on tp ticket create
            with mock.patch.dict(os.environ, {"TP_AGENT": "auto-review"}):
                err = io.StringIO()
                with contextlib.redirect_stderr(err), self.assertRaises(SystemExit) as ex:
                    cli.main(["ticket", "create", "--project", "proj-app", "--title", "bad"])
                self.assertEqual(ex.exception.code, 4)
                self.assertEqual(json.loads(err.getvalue())["code"], "write_disabled")

    def test_manual_prose_audit_cli_and_http_api(self):
        # Blocked when prose_audit is false
        with self.assertRaises(gardener.GardenerError):
            gardener.trigger_prose_audit(self.con, "app", actor="tester")

        G.set_path("repo.app.garden.prose_audit", True, actor="test")
        with mock.patch.object(core, "gh_api") as gh_api:
            gh_api.return_value = {
                "number": 77,
                "html_url": "https://github.com/org/app/issues/77",
                "labels": [{"name": "tp"}, {"name": "gardener"}],
                "assignees": [],
            }
            srv = ThreadingHTTPServer(("127.0.0.1", 0), S.H)
            threading.Thread(target=srv.serve_forever, args=(0.005,), daemon=True).start()
            self.addCleanup(srv.server_close)
            self.addCleanup(srv.shutdown)

            conn = http.client.HTTPConnection("127.0.0.1", srv.server_port, timeout=10)
            conn.request(
                "POST",
                "/api/gardener/prose-audit",
                body=json.dumps({"repo": "app"}),
                headers={"Content-Type": "application/json"},
            )
            resp = conn.getresponse()
            payload = json.loads(resp.read().decode("utf-8"))
            self.assertEqual(resp.status, 200)
            self.assertTrue(payload["ok"])
            self.assertEqual(payload["ticket"]["key"], "APP-77")

            # Synced open ticket blocks duplicate manual prose-audit
            self.con.execute(
                """INSERT INTO tickets(gid, key, name, url, project_gid, tags, completed, assigned, stage, repo_override, skip)
                   VALUES('gh:org/app#77', 'APP-77', '[gardener][no-prose][app] AGENTS.md 및 문서 산문 감사 (/no-prose)',
                          'https://github.com/org/app/issues/77', NULL, '["tp","gardener"]', 0, 1, 'queued', 'app', 0)"""
            )
            self.con.commit()
            conn.request(
                "POST",
                "/api/gardener/prose-audit",
                body=json.dumps({"repo": "app"}),
                headers={"Content-Type": "application/json"},
            )
            dup = conn.getresponse()
            self.assertEqual(dup.status, 409)

        # Agent process (including auto-gardener) cannot trigger manual prose-audit
        with mock.patch.dict(os.environ, {"TP_AGENT": "auto-gardener"}):
            with self.assertRaises(gardener.GardenerError):
                gardener.trigger_prose_audit(self.con, "app", actor="auto-gardener", force=True)

        # Multi-repo GitHub project targets the requested non-default repo, not the default repo
        multi_doc = core.effective_config(self.doc)
        multi_doc["project_map"]["projects"] = [{
            "id": "proj-multi",
            "name": "Multi Project",
            "source": "github",
            "repos": [
                {"repo": "app", "role": "app", "default": True},
                {"repo": "api", "role": "be"},
            ],
        }]
        multi_doc["project_map"]["repos"]["api"]["garden"] = {"enabled": True, "prose_audit": True}
        G.save(self.con, multi_doc, actor="test")
        with mock.patch.object(core, "gh_api") as gh_api:
            gh_api.return_value = {
                "number": 88,
                "html_url": "https://github.com/org/api/issues/88",
                "labels": [{"name": "tp"}, {"name": "gardener"}],
                "assignees": [],
            }
            res = gardener.trigger_prose_audit(self.con, "api", actor="cli")
            self.assertEqual(res["ticket"]["gid"], "gh:org/api#88")
            gh_api.assert_called_once()
            self.assertEqual(gh_api.call_args.args[1], "repos/org/api/issues")

        # Notion project without people_property / with assignee='all' omits assignee cleanly
        self.assertIsNone(gardener._assignee_for_project({"source": "notion", "notion": {"assignee": "all"}}))
        self.assertEqual(
            gardener._assignee_for_project({"source": "notion", "notion": {"people_property": "Owner", "assignee": "me"}}),
            "me",
        )

    def test_gardener_prompt_has_boundaries_and_correct_checklist(self):
        prompt = (core.ROOT / "prompts" / "automation_gardener.md").read_text(encoding="utf-8")
        for needle in (
            "{{TP}} gardener queue --json",
            "{{TP}} ticket create",
            "{{TP}} gardener record",
            "/correct",
            "repos.<repo>.checks",
            "AGENTS.md",
            "review-findings update",
            "encoded",
            "min_occurrences",
        ):
            self.assertIn(needle, prompt)


if __name__ == "__main__":
    unittest.main()
