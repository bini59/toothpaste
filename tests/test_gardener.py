"""TOOTHPASTE-258: Codebase gardener automation, config validation, precheck, queue, and /no-prose audits."""
from __future__ import annotations

import contextlib
import http.client
import importlib
import io
import json
import os
import sqlite3
import subprocess
import tempfile
import threading
import unittest
from contextlib import closing
from datetime import datetime, timedelta, timezone
from http.server import ThreadingHTTPServer
from pathlib import Path
from unittest import mock

from ticket_pilot import (
    accounts,
    automation,
    cli,
    config as G,
    gardener,
    review_findings,
    runner,
    server as S,
    tick,
    wake,
)
from ticket_pilot.integrations import github
from ticket_pilot import runtime
from ticket_pilot.storage import config_io
from ticket_pilot.storage import db as storage_db
from ticket_pilot.storage import records
from ticket_pilot.storage import connection, migrations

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

        self.enterContext(mock.patch.object(runtime, "DB_PATH", self.db_path))
        self.enterContext(mock.patch.object(runtime, "DATA", self.tmp / "data"))
        self.enterContext(mock.patch.object(tick, "DATA", self.tmp / "data"))
        self.enterContext(mock.patch.object(connection, "_main_connections", {}))
        self.enterContext(mock.patch.dict(os.environ, {"TP_MODE": "host", "TP_AGENT": ""}))

        self.con = storage_db.db()
        self.addCleanup(connection.close_db, self.con)

        self.doc = config_io.effective_config({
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
        tgid = f"t-{pr_url}"
        self.con.execute("INSERT OR IGNORE INTO tickets(gid, key, name) VALUES(?, ?, ?)", (tgid, tgid, tgid))
        self.con.execute(
            """INSERT OR IGNORE INTO prs(url, run_id, ticket_gid, repo, github, number, title, state, is_draft, head_sha, created_at, updated_at)
               VALUES(?, NULL, ?, ?, ?, 1, 'PR', 'OPEN', 0, ?, ?, ?)""",
            (pr_url, tgid, repo, f"org/{repo}", head_sha, ts, ts),
        )
        cur = self.con.execute(
            """INSERT INTO reviews(pr_url, ticket_gid, head_sha, verdict, summary, body, posted, created_at, source)
               VALUES(?, ?, ?, 'changes', 'summary', 'body', 1, ?, NULL)""",
            (pr_url, tgid, head_sha, ts),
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
        tgid = f"t-{repo}-{number}"
        self.con.execute("INSERT OR IGNORE INTO tickets(gid, key, name) VALUES(?, ?, ?)", (tgid, tgid, tgid))
        self.con.execute(
            """INSERT INTO prs(url, run_id, ticket_gid, repo, github, number, title, state, is_draft, head_sha, created_at, updated_at, merged_at)
               VALUES(?, NULL, ?, ?, ?, ?, ?, 'MERGED', 0, ?, ?, ?, ?)""",
            (url, tgid, repo, f"org/{repo}", number, f"PR #{number}", f"sha{number}", ts, ts, ts),
        )
        self.con.commit()
        return url

    def test_defaults_and_config_storage_and_validation(self):
        self.assertEqual(config_io.DEFAULT_SETTINGS["garden"], {"enabled": False})
        self.assertEqual(gardener.DEFAULT_REPO_GARDEN["mode"], "propose")
        self.assertIn(("gardener", "ticket-pilot: codebase gardener", "automation_gardener.md", 60), automation.AUTOMATIONS)
        self.assertEqual(runner.AUTOMATION_ROLES["gardener"], "check")
        self.assertIn("gardener", wake.AUTOMATION_TARGETS)
        self.assertIn("gardener", wake.TARGETS)

        stored = config_io.read_config(self.con)
        self.assertEqual(stored["settings"]["garden"], {"enabled": True})
        self.assertEqual(stored["project_map"]["repos"]["app"]["garden"]["interval"], "weekly")
        # Stored in config_repos.info JSON (not a separate column)
        info_row = self.con.execute("SELECT info FROM config_repos WHERE name='app'").fetchone()
        self.assertEqual(json.loads(info_row["info"])["garden"]["max_prs"], 1)

        # Global garden validation
        for bad_global in ("yes", {}, {"enabled": "true"}, {"enabled": True, "extra": 1}):
            bad_doc = {**self.doc, "settings": {**self.doc["settings"], "garden": bad_global}}
            self.assertTrue(any("global.garden" in e for e in G.validate(bad_doc)), bad_global)

        # Valid mode overrides
        for valid_mode in ("propose", "auto_ticket"):
            ok_doc = config_io.effective_config(self.doc)
            ok_doc["project_map"]["repos"]["app"]["garden"]["mode"] = valid_mode
            self.assertEqual(G.validate(ok_doc), [])

        # Per-repo garden validation
        bad_gardens = [
            "invalid",
            {"unknown": 1},
            {"enabled": "yes"},
            {"mode": "manual"},
            {"mode": 123},
            {"mode": None},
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
            bad_doc = config_io.effective_config(self.doc)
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
                   VALUES(?, 't-app-1', ?, 'slow-check', 'echo ok', 'pass', 0, 12.0, ?)""",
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
        rows = self.con.execute("SELECT kind, priority, title, body, href FROM notifications").fetchall()
        self.assertEqual(len(rows), 1)
        self.assertEqual((rows[0]["kind"], rows[0]["priority"]), ("gardener_ticket", "info"))
        self.assertIn("APP-101", rows[0]["title"])
        self.assertEqual(rows[0]["href"], "https://github.com/org/app/issues/101")

    def test_auto_gardener_ticket_create_boundary(self):
        with mock.patch.object(github, "gh_api") as gh_api:
            def fake_gh(method, path, body=None):
                if method == "POST" and path == "repos/org/app/issues":
                    return {"number": 55, "html_url": "https://github.com/org/app/issues/55", "labels": [{"name": "tp"}, {"name": "gardener"}], "assignees": []}
                raise AssertionError(f"unexpected gh_api call: {method} {path}")

            gh_api.side_effect = fake_gh
            with mock.patch.dict(os.environ, {"TP_AGENT": "auto-gardener"}):
                # Default mode='propose' blocks direct ticket creation by auto-gardener
                err = io.StringIO()
                with contextlib.redirect_stderr(err), self.assertRaises(SystemExit) as ex:
                    cli.main(["ticket", "create", "--project", "proj-app", "--title", "[gardener][app] add check", "--tag", "gardener", "--body", "brief"])
                self.assertEqual(ex.exception.code, 4)
                self.assertEqual(json.loads(err.getvalue())["code"], "write_disabled")
                gh_api.assert_not_called()

                # Switching repo to mode='auto_ticket' allows auto-gardener ticket creation
                G.set_path("repo.app.garden.mode", "auto_ticket", actor="test")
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
        with mock.patch.object(github, "gh_api") as gh_api:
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
        multi_doc = config_io.effective_config(self.doc)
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
        with mock.patch.object(github, "gh_api") as gh_api:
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
        prompt = (runtime.ROOT / "prompts" / "automation_gardener.md").read_text(encoding="utf-8")
        for needle in (
            "{{TP}} gardener queue --json",
            "{{TP}} gardener propose",
            "{{TP}} ticket create",
            "{{TP}} gardener record",
            "propose",
            "auto_ticket",
            "/correct",
            "repos.<repo>.checks",
            "AGENTS.md",
            "review-findings update",
            "encoded",
            "min_occurrences",
        ):
            self.assertIn(needle, prompt)

    def test_schema_migration_idempotent(self):
        with closing(sqlite3.connect(self.db_path)) as legacy:
            legacy.row_factory = sqlite3.Row
            legacy.execute("DROP TABLE gardener_proposals")
            legacy.execute("DROP TABLE gardener_runs")
            legacy.commit()
            pre = {r[0] for r in legacy.execute("SELECT name FROM sqlite_master WHERE type IN ('table', 'index')")}
            self.assertNotIn("gardener_runs", pre)
            self.assertNotIn("gardener_proposals", pre)

            migrations.migrate_schema(legacy, lambda _c: None)
            migrations.migrate_schema(legacy, lambda _c: None)
            post = {r[0] for r in legacy.execute("SELECT name FROM sqlite_master WHERE type IN ('table', 'index')")}
            self.assertTrue({
                "gardener_runs",
                "gardener_runs_repo",
                "gardener_runs_status",
                "gardener_proposals",
                "gardener_proposals_repo_status",
                "gardener_proposals_status_id",
            } <= post)
            run_cols = {r[1] for r in legacy.execute("PRAGMA table_info(gardener_runs)")}
            self.assertEqual(run_cols, {
                "id", "repo", "trigger", "status", "summary", "note", "tickets_json", "proposal_ids_json",
                "handle", "log_path", "error", "started_at", "finished_at", "duration_s", "created_at",
            })
            prop_cols = {r[1] for r in legacy.execute("PRAGMA table_info(gardener_proposals)")}
            self.assertEqual(prop_cols, {
                "id", "run_id", "repo", "title", "body", "category", "path", "symbol", "pr_count",
                "finding_ids_json", "evidence_json", "status", "ticket_key", "ticket_gid", "ticket_url",
                "decided_at", "decided_by", "dismiss_reason", "created_at",
            })

    def test_pending_proposal_blocks_precheck_and_duplicates(self):
        self._seed_merged_pr("app", 1)
        self.assertEqual(gardener.precheck(self.con, now_dt=NOW), 1)

        prop = gardener.create_proposal(
            self.con,
            "app",
            title="[gardener][app] enforce token expiry helper",
            body="## 근거\n반복 실수",
            category="boundary",
            path="src/auth.py",
            symbol="verify_token",
            pr_count=2,
            finding_ids=[1, 2],
            evidence={"pr_urls": ["https://github.com/org/app/pull/1"]},
            now_dt=NOW,
        )
        self.assertEqual(prop["status"], "pending")
        self.assertEqual(prop["finding_ids"], [1, 2])
        self.assertEqual(prop["evidence"], {"pr_urls": ["https://github.com/org/app/pull/1"]})

        # Pending proposal blocks precheck and duplicate proposals
        self.assertEqual(gardener.precheck(self.con, now_dt=NOW), 0)
        st = gardener.status(self.con, now_dt=NOW)
        self.assertEqual(st["pending_proposals_count"], 1)
        self.assertTrue(any("pending gardener proposals" in r for r in st["repos"][0]["reasons"]))
        with self.assertRaises(gardener.GardenerConflict):
            gardener.create_proposal(
                self.con,
                "app",
                title="[gardener][app] duplicate",
                body="dup",
                now_dt=NOW,
            )

        # Dismissing restores eligibility
        dismissed = gardener.dismiss_proposal(self.con, prop["id"], reason="not needed", actor="owner", now_dt=NOW)
        self.assertEqual(dismissed["proposal"]["status"], "dismissed")
        self.assertEqual(dismissed["proposal"]["dismiss_reason"], "not needed")
        self.assertEqual(gardener.precheck(self.con, now_dt=NOW), 1)

    def test_runs_accumulation_and_propose_notifications(self):
        r1 = gardener.record_run(self.con, "app", tickets=[], note="first noop", now_dt=NOW - timedelta(days=14))
        self.assertEqual(r1["status"], "noop")
        self.assertFalse(r1["notified"])

        prop = gardener.create_proposal(
            self.con,
            "app",
            title="[gardener][app] lint guard",
            body="body",
            now_dt=NOW,
        )
        r2 = gardener.record_run(
            self.con,
            "app",
            proposal_ids=[prop["id"]],
            status="proposed",
            note="제안 1건 등록",
            now_dt=NOW,
        )
        self.assertEqual(r2["status"], "proposed")
        self.assertEqual(r2["proposal_ids"], [prop["id"]])
        self.assertTrue(r2["notified"])

        # Proposal gets back-linked to run_id
        self.assertEqual(gardener.get_proposal(self.con, prop["id"])["run_id"], r2["run_id"])
        # Notification points to #gardener
        notif = self.con.execute("SELECT kind, priority, title, href FROM notifications ORDER BY id DESC LIMIT 1").fetchone()
        self.assertEqual((notif["kind"], notif["priority"]), ("gardener_proposal", "action"))
        self.assertEqual(notif["href"], "#gardener")
        self.assertIn("승인 대기 제안 1건", notif["title"])

        # Runs accumulate newest-first in gardener_runs and preserve meta.gardener_runs
        runs = gardener.list_runs(self.con, repo="app")
        self.assertEqual([r["id"] for r in runs], [r2["run_id"], r1["run_id"]])
        meta = records.meta_get(self.con, gardener.GARDENER_META_KEY)
        self.assertEqual(meta["app"]["last_result"], "proposed")
        self.assertEqual(meta["app"]["last_run_id"], r2["run_id"])

    def test_manual_run_lifecycle_and_finalize(self):
        log1 = self.tmp / "g1.log"
        log1.write_text("stdout line\n", encoding="utf-8")
        log2 = self.tmp / "g2.log"
        Path(f"{log2}.err").write_text("boom on stderr\n", encoding="utf-8")

        with mock.patch.object(runner, "launch", return_value="101 " + str(log1)) as launch_mock, \
                mock.patch.object(runner, "log_path", side_effect=lambda h: Path(h.split(" ", 1)[1])), \
                mock.patch.object(runner, "agent_state", return_value=(True, None)), \
                mock.patch.object(runner, "window", return_value=(NOW.timestamp(), NOW.timestamp() + 4.5)):
            started = gardener.trigger_manual_run(self.con, "app", actor="tester", now_dt=NOW)
            run_id = started["run"]["id"]
            self.assertEqual(started["run"]["status"], "running")
            self.assertEqual(started["run"]["trigger"], "manual")
            launch_mock.assert_called_once()
            self.assertIn(f"--run-id {run_id}", launch_mock.call_args.args[1])

            # Concurrent manual run blocked
            with self.assertRaises(gardener.GardenerConflict):
                gardener.trigger_manual_run(self.con, "app", actor="tester", now_dt=NOW)

            # Agent registers proposal linked to run_id and finishes cleanly -> finalize marks proposed
            prop = gardener.create_proposal(
                self.con,
                "app",
                title="[gardener][app] manual proposal",
                body="detail",
                run_id=run_id,
                now_dt=NOW + timedelta(seconds=2),
            )

        with mock.patch.object(runner, "agent_state", return_value=(False, 0)), \
                mock.patch.object(runner, "window", return_value=(NOW.timestamp(), NOW.timestamp() + 5.0)):
            done = gardener.finalize_running(self.con, now_dt=NOW + timedelta(seconds=5))
            self.assertEqual(len(done), 1)
            self.assertEqual(done[0]["status"], "proposed")
            self.assertEqual(done[0]["proposal_ids"], [prop["id"]])
            self.assertEqual(done[0]["duration_s"], 5.0)
            self.assertEqual(self.con.execute("SELECT COUNT(*) FROM notifications").fetchone()[0], 1)

        # Failed exit code marks run failed with stderr tail
        with mock.patch.object(runner, "launch", return_value="102 " + str(log2)), \
                mock.patch.object(runner, "log_path", side_effect=lambda h: Path(h.split(" ", 1)[1])), \
                mock.patch.object(runner, "agent_state", return_value=(False, 2)), \
                mock.patch.object(runner, "window", return_value=(NOW.timestamp(), NOW.timestamp() + 1.0)):
            started2 = gardener.trigger_manual_run(self.con, "app", actor="tester", force=True, now_dt=NOW)
            done2 = gardener.finalize_running(self.con, repo="app", now_dt=NOW + timedelta(seconds=1))
            self.assertEqual(done2[0]["id"], started2["run"]["id"])
            self.assertEqual(done2[0]["status"], "failed")
            self.assertIn("boom on stderr", done2[0]["error"])

        # Timeout stops agent and marks failed
        with mock.patch.object(runner, "launch", return_value="103 " + str(log2)), \
                mock.patch.object(runner, "log_path", side_effect=lambda h: Path(h.split(" ", 1)[1])), \
                mock.patch.object(runner, "agent_state", return_value=(True, None)), \
                mock.patch.object(runner, "stop") as stop_mock, \
                mock.patch.object(runner, "window", return_value=(NOW.timestamp(), None)):
            started3 = gardener.trigger_manual_run(self.con, "app", actor="tester", force=True, now_dt=NOW)
            done3 = gardener.finalize_running(
                self.con, repo="app", now_dt=NOW + timedelta(minutes=gardener.MANUAL_RUN_TIMEOUT_MIN + 1)
            )
            stop_mock.assert_called_once_with("103 " + str(log2))
            self.assertEqual(done3[0]["id"], started3["run"]["id"])
            self.assertEqual(done3[0]["status"], "failed")

    def test_cli_propose_proposals_runs_and_record(self):
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            cli.main([
                "gardener", "propose",
                "--repo", "app",
                "--title", "[gardener][app] cli proposal",
                "--body", "cli body",
                "--category", "boundary",
                "--path", "./src/auth.py:12",
                "--symbol", "check",
                "--pr-count", "3",
                "--finding-id", "1",
                "--finding-id", "2",
                "--evidence-json", '{"pr": 1}',
                "--json",
            ])
        prop = json.loads(out.getvalue())
        self.assertEqual(prop["repo"], "app")
        self.assertEqual(prop["path"], "src/auth.py")
        self.assertEqual(prop["pr_count"], 3)

        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            cli.main([
                "gardener", "record",
                "--repo", "app",
                "--status", "proposed",
                "--proposal-id", str(prop["id"]),
                "--note", "cli recorded",
                "--json",
            ])
        rec = json.loads(out.getvalue())
        self.assertEqual(rec["status"], "proposed")

        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            cli.main(["gardener", "proposals", "--repo", "app", "--status", "pending", "--json"])
        props = json.loads(out.getvalue())
        self.assertEqual(len(props), 1)
        self.assertEqual(props[0]["id"], prop["id"])

        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            cli.main(["gardener", "runs", "--repo", "app", "--json"])
        runs = json.loads(out.getvalue())
        self.assertEqual(len(runs), 1)
        self.assertEqual(runs[0]["status"], "proposed")
        self.assertEqual(runs[0]["proposal_ids"], [prop["id"]])

        # Passing an already-finished run_id to create_proposal fails with GardenerConflict
        with self.assertRaises(gardener.GardenerConflict):
            gardener.create_proposal(
                self.con,
                "app",
                title="[gardener][app] late proposal",
                body="late",
                run_id=runs[0]["id"],
            )

        # Missing --body-file exits cleanly with code 1
        err = io.StringIO()
        with contextlib.redirect_stderr(err), self.assertRaises(SystemExit) as ex:
            cli.main([
                "gardener", "propose",
                "--repo", "app",
                "--title", "[gardener][app] missing file",
                "--body-file", str(self.tmp / "nonexistent.md"),
            ])
        self.assertEqual(ex.exception.code, 1)
        self.assertIn("본문 파일", err.getvalue())

    def test_scheduled_launch_injects_and_isolates_gardener_env(self):
        logs_dir = self.tmp / "agents"
        procs: list[subprocess.Popen] = []
        real_popen = subprocess.Popen

        def capture_popen(*args, **kwargs):
            proc = real_popen(*args, **kwargs)
            procs.append(proc)
            return proc

        env_cmd = [
            "sh",
            "-c",
            'printf "HANDLE=%s\\nLOG=%s\\nSTARTED=%s\\nRUN_ID=%s\\n" '
            '"$TP_GARDENER_HANDLE" "$TP_GARDENER_LOG" "$TP_GARDENER_STARTED_AT" "$TP_GARDENER_RUN_ID"',
        ]
        with mock.patch.object(runner, "LOGS", logs_dir), \
                mock.patch.object(runner, "settings", return_value={"agent": "claude", "owner_name": "Tester"}), \
                mock.patch.object(runner, "asana_rules", return_value=""), \
                mock.patch.object(runner, "gh_env", side_effect=lambda env, **_: env), \
                mock.patch.object(accounts, "agent_env", return_value={}), \
                mock.patch.object(runner, "command", return_value=env_cmd), \
                mock.patch.object(runner.subprocess, "Popen", side_effect=capture_popen):
            handle = runner.launch(str(self.tmp), "gardener prompt", "auto-gardener", role="check")
            procs[-1].wait(timeout=10)

            log_file = runner.log_path(handle)
            self.assertIsNotNone(log_file)
            lines = dict(
                line.split("=", 1)
                for line in log_file.read_text(encoding="utf-8").splitlines()
                if "=" in line
            )
            self.assertEqual(lines["HANDLE"], handle)
            self.assertEqual(lines["LOG"], str(log_file))
            self.assertTrue(lines["STARTED"])
            meta = json.loads(Path(f"{log_file}.json").read_text(encoding="utf-8"))
            expected_iso = datetime.fromtimestamp(meta["started"], timezone.utc).isoformat(timespec="seconds")
            self.assertEqual(lines["STARTED"], expected_iso)

            # Non-gardener launches must strip any inherited TP_GARDENER_* variables
            with mock.patch.dict(os.environ, {
                "TP_GARDENER_LOG": "/stale/log",
                "TP_GARDENER_HANDLE": "999 /stale/log",
                "TP_GARDENER_STARTED_AT": "2026-01-01T00:00:00+00:00",
                "TP_GARDENER_RUN_ID": "88",
            }):
                other_handle = runner.launch(str(self.tmp), "review prompt", "auto-review", role="review")
                procs[-1].wait(timeout=10)
            other_lines = dict(
                line.split("=", 1)
                for line in runner.log_path(other_handle).read_text(encoding="utf-8").splitlines()
                if "=" in line
            )
            self.assertEqual(other_lines["HANDLE"], "")
            self.assertEqual(other_lines["LOG"], "")
            self.assertEqual(other_lines["STARTED"], "")
            self.assertEqual(other_lines["RUN_ID"], "")

    def test_scheduled_record_run_connects_env_log_duration_and_run_log_api(self):
        log_file = self.tmp / "auto-gardener-1.log"
        log_file.write_text("scheduled stdout\n", encoding="utf-8")
        Path(f"{log_file}.err").write_text("scheduled stderr\n", encoding="utf-8")
        started_at = NOW - timedelta(seconds=42)
        expected_handle = f"4321 {log_file}"

        with mock.patch.dict(os.environ, {
            "TP_AGENT": "auto-gardener",
            "TP_GARDENER_HANDLE": expected_handle,
            "TP_GARDENER_LOG": str(log_file),
            "TP_GARDENER_STARTED_AT": started_at.isoformat(timespec="seconds"),
        }):
            rec = gardener.record_run(self.con, "app", tickets=[], note="scheduled ok", now_dt=NOW)

        run_row = rec["run"]
        self.assertEqual(run_row["trigger"], "schedule")
        self.assertEqual(run_row["handle"], expected_handle)
        self.assertEqual(run_row["log_path"], str(log_file))
        self.assertEqual(run_row["started_at"], started_at.isoformat(timespec="seconds"))
        self.assertEqual(run_row["finished_at"], NOW.isoformat(timespec="seconds"))
        self.assertEqual(run_row["duration_s"], 42.0)

        with mock.patch.object(runtime, "DB_PATH", self.db_path), \
                mock.patch.object(connection, "_main_connections", {}):
            srv = ThreadingHTTPServer(("127.0.0.1", 0), S.H)
            threading.Thread(target=srv.serve_forever, args=(0.005,), daemon=True).start()
            self.addCleanup(srv.server_close)
            self.addCleanup(srv.shutdown)
            with closing(http.client.HTTPConnection("127.0.0.1", srv.server_port, timeout=10)) as conn:
                conn.request("GET", f"/api/gardener/run-log?id={rec['run_id']}")
                resp = conn.getresponse()
                payload = json.loads(resp.read().decode("utf-8"))
                self.assertEqual(resp.status, 200)
                self.assertEqual(payload["log_tail"]["log_path"], str(log_file))
                self.assertEqual(payload["log_tail"]["stdout"], "scheduled stdout\n")
                self.assertEqual(payload["log_tail"]["stderr"], "scheduled stderr\n")

        # Fallback: metadata JSON started timestamp when TP_GARDENER_STARTED_AT is omitted
        log_meta_only = self.tmp / "auto-gardener-2.log"
        log_meta_only.write_text("meta log\n", encoding="utf-8")
        Path(f"{log_meta_only}.json").write_text(
            json.dumps({"started": (NOW - timedelta(seconds=15)).timestamp()}),
            encoding="utf-8",
        )
        with mock.patch.dict(os.environ, {
            "TP_AGENT": "auto-gardener",
            "TP_GARDENER_HANDLE": f"5678 {log_meta_only}",
            "TP_GARDENER_LOG": "",
            "TP_GARDENER_STARTED_AT": "",
        }):
            rec_meta = gardener.record_run(self.con, "app", tickets=[], note="meta fallback", now_dt=NOW)
        self.assertEqual(rec_meta["run"]["log_path"], str(log_meta_only))
        self.assertEqual(rec_meta["run"]["duration_s"], 15.0)

        # Manual CLI call without TP_GARDENER_* keeps fallback (None, None, 0.0)
        with mock.patch.dict(os.environ, {
            "TP_AGENT": "",
            "TP_GARDENER_HANDLE": "",
            "TP_GARDENER_LOG": "",
            "TP_GARDENER_STARTED_AT": "",
        }):
            manual_cli = gardener.record_run(self.con, "app", tickets=[], note="manual cli", now_dt=NOW)
        self.assertIsNone(manual_cli["run"]["handle"])
        self.assertIsNone(manual_cli["run"]["log_path"])
        self.assertEqual(manual_cli["run"]["started_at"], NOW.isoformat(timespec="seconds"))
        self.assertEqual(manual_cli["run"]["duration_s"], 0.0)

        # Unrelated TP_AGENT ignores TP_GARDENER_* env vars
        with mock.patch.dict(os.environ, {
            "TP_AGENT": "auto-review",
            "TP_GARDENER_HANDLE": expected_handle,
            "TP_GARDENER_LOG": str(log_file),
            "TP_GARDENER_STARTED_AT": started_at.isoformat(timespec="seconds"),
        }):
            unrelated = gardener.record_run(self.con, "app", tickets=[], note="wrong agent", now_dt=NOW)
        self.assertIsNone(unrelated["run"]["handle"])
        self.assertIsNone(unrelated["run"]["log_path"])
        self.assertEqual(unrelated["run"]["duration_s"], 0.0)

    def test_package_submodules_and_public_api_compatibility(self):
        for sub in ("common", "state", "signals", "proposals", "recurrence", "runs", "prose_audit"):
            mod = importlib.import_module(f"ticket_pilot.gardener.{sub}")
            self.assertIsNotNone(mod)

        # Importing submodules must not shadow exported functions on ticket_pilot.gardener.
        for fn_name in ("status", "queue", "precheck", "overview", "recurrence_metrics"):
            self.assertTrue(callable(getattr(gardener, fn_name)), f"{fn_name} should remain callable")

        for sym in gardener.__all__:
            self.assertTrue(hasattr(gardener, sym), f"missing exported symbol: {sym}")

    def test_queue_includes_dismissed_proposals_and_prompt_guidance(self):
        self._seed_merged_pr("app", 1)
        p1 = gardener.create_proposal(
            self.con,
            "app",
            title="[gardener][app] old dismissed",
            body="old body",
            category="boundary",
            path="src/old.py",
            symbol="fn_a",
            pr_count=2,
            finding_ids=[11, 12],
            now_dt=NOW - timedelta(days=5),
        )
        gardener.dismiss_proposal(
            self.con,
            p1["id"],
            reason="false positive",
            actor="owner",
            now_dt=NOW - timedelta(days=4),
        )
        p2 = gardener.create_proposal(
            self.con,
            "app",
            title="[gardener][app] recent dismissed",
            body="recent body",
            category="naming",
            path="src/new.py",
            symbol="fn_b",
            pr_count=3,
            finding_ids=[13],
            now_dt=NOW - timedelta(days=2),
        )
        gardener.dismiss_proposal(
            self.con,
            p2["id"],
            reason="already covered by lint",
            actor="owner",
            now_dt=NOW - timedelta(days=1),
        )
        # Other repo dismissed proposals must not leak into app's queue item
        p_api = gardener.create_proposal(
            self.con,
            "api",
            title="[gardener][api] api dismissed",
            body="api body",
            category="security",
            now_dt=NOW - timedelta(days=1),
        )
        gardener.dismiss_proposal(self.con, p_api["id"], reason="not needed", actor="owner", now_dt=NOW)

        # Limit scope to ["checks"] to confirm dismissed_proposals is included regardless of scope
        doc = config_io.effective_config(config_io.read_config(self.con))
        doc["project_map"]["repos"]["app"]["garden"]["scope"] = ["checks"]
        G.save(self.con, doc, actor="test")

        items = gardener.queue(self.con, repo="app", include_ineligible=True, now_dt=NOW)
        self.assertEqual(len(items), 1)
        dismissed = items[0]["dismissed_proposals"]
        self.assertEqual([d["id"] for d in dismissed], [p2["id"], p1["id"]])
        self.assertEqual(dismissed[0]["dismiss_reason"], "already covered by lint")
        self.assertEqual(dismissed[0]["category"], "naming")
        self.assertEqual(dismissed[0]["path"], "src/new.py")
        self.assertEqual(dismissed[0]["symbol"], "fn_b")
        self.assertEqual(dismissed[0]["finding_ids"], [13])
        self.assertEqual(dismissed[1]["dismiss_reason"], "false positive")
        self.assertEqual(dismissed[1]["finding_ids"], [11, 12])

        prompt = (Path(__file__).resolve().parent.parent / "prompts" / "automation_gardener.md").read_text(
            encoding="utf-8"
        )
        self.assertIn("dismissed_proposals", prompt)
        self.assertIn("dismiss_reason", prompt)

    def _insert_finding(
        self,
        repo: str,
        pr_number: int,
        *,
        category: str,
        created_at: datetime,
        status: str = "open",
        path: str = "src/mod.py",
        symbol: str = "fn",
        include_pr: bool = True,
    ) -> int:
        pr_url = f"https://github.com/org/{repo}/pull/{pr_number}"
        ts = created_at.isoformat(timespec="seconds")
        tgid = f"t-{repo}-{pr_number}"
        self.con.execute("INSERT OR IGNORE INTO tickets(gid, key, name) VALUES(?, ?, ?)", (tgid, tgid, tgid))
        if include_pr:
            self.con.execute(
                """INSERT OR IGNORE INTO prs(url, ticket_gid, repo, github, number, title, state, is_draft, created_at, updated_at, merged_at)
                   VALUES(?, ?, ?, ?, ?, ?, 'MERGED', 0, ?, ?, ?)""",
                (pr_url, tgid, repo, f"org/{repo}", pr_number, f"PR {pr_number}", ts, ts, ts),
            )
        cur = self.con.execute(
            """INSERT INTO reviews(pr_url, ticket_gid, head_sha, verdict, summary, body, posted, created_at, source)
               VALUES(?, ?, ?, 'changes', 'sum', 'body', 1, ?, NULL)""",
            (pr_url, tgid, f"sha-{repo}-{pr_number}", ts),
        )
        rv_id = cur.lastrowid
        review_findings.save_findings(
            self.con,
            rv_id,
            [{
                "category": category,
                "path": path,
                "symbol": symbol,
                "summary": f"{category} issue on {pr_number}",
                "rule_candidate": "enforce rule",
            }],
            repo=repo,
            pr_url=pr_url,
            head_sha=f"sha-{repo}-{pr_number}",
            created_at=ts,
        )
        fid = self.con.execute("SELECT id FROM review_findings ORDER BY id DESC LIMIT 1").fetchone()["id"]
        if status != "open":
            review_findings.update_findings_status(self.con, [fid], status, encoded_by="test")
        self.con.commit()
        return fid

    def test_dismiss_proposal_optional_wontfix_and_cli(self):
        fid_open_1 = self._insert_finding("app", 101, category="boundary", created_at=NOW - timedelta(days=3))
        fid_open_2 = self._insert_finding("app", 102, category="boundary", created_at=NOW - timedelta(days=2))
        fid_encoded = self._insert_finding(
            "app", 103, category="boundary", created_at=NOW - timedelta(days=2), status="encoded"
        )
        fid_other_repo = self._insert_finding("api", 104, category="boundary", created_at=NOW - timedelta(days=2))

        prop_keep = gardener.create_proposal(
            self.con,
            "app",
            title="[gardener][app] keep findings open",
            body="body",
            category="boundary",
            finding_ids=[fid_open_1],
            now_dt=NOW,
        )
        res_keep = gardener.dismiss_proposal(
            self.con, prop_keep["id"], reason="not ready", mark_findings_wontfix=False, actor="owner", now_dt=NOW
        )
        self.assertEqual(res_keep["wontfix_finding_ids"], [])
        self.assertEqual(
            self.con.execute("SELECT status FROM review_findings WHERE id=?", (fid_open_1,)).fetchone()["status"],
            "open",
        )

        prop_wf = gardener.create_proposal(
            self.con,
            "app",
            title="[gardener][app] dismiss with wontfix",
            body="body",
            category="boundary",
            finding_ids=[fid_open_1, fid_open_2, fid_encoded, fid_other_repo, 99999],
            now_dt=NOW,
        )
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            cli.main([
                "gardener", "dismiss", str(prop_wf["id"]),
                "--reason", "intentional behavior",
                "--wontfix",
                "--json",
            ])
        cli_res = json.loads(out.getvalue())
        self.assertEqual(cli_res["proposal"]["status"], "dismissed")
        self.assertEqual(cli_res["wontfix_finding_ids"], [fid_open_1, fid_open_2])
        self.assertEqual(
            self.con.execute("SELECT status FROM review_findings WHERE id=?", (fid_open_1,)).fetchone()["status"],
            "wontfix",
        )
        self.assertEqual(
            self.con.execute("SELECT status FROM review_findings WHERE id=?", (fid_open_2,)).fetchone()["status"],
            "wontfix",
        )
        # Encoded and other-repo findings remain unchanged
        self.assertEqual(
            self.con.execute("SELECT status FROM review_findings WHERE id=?", (fid_encoded,)).fetchone()["status"],
            "encoded",
        )
        self.assertEqual(
            self.con.execute("SELECT status FROM review_findings WHERE id=?", (fid_other_repo,)).fetchone()["status"],
            "open",
        )

    def test_recurrence_metrics_before_after_and_cli(self):
        completed_at = NOW - timedelta(days=10)
        # Before window (<= completed_at): 3 boundary findings (including 2 marked encoded by the fix), 1 wontfix (excluded), 1 unrelated review PR
        f_b1 = self._insert_finding("app", 201, category="boundary", created_at=completed_at - timedelta(days=8), status="encoded")
        f_b2 = self._insert_finding("app", 202, category="boundary", created_at=completed_at - timedelta(days=5), status="encoded")
        self._insert_finding("app", 203, category="boundary", created_at=completed_at - timedelta(days=2), status="open")
        self._insert_finding("app", 204, category="boundary", created_at=completed_at - timedelta(days=3), status="wontfix")
        self._insert_finding("app", 205, category="naming", created_at=completed_at - timedelta(days=4), status="open")
        # Out of before window (>30d before completed_at)
        self._insert_finding("app", 200, category="boundary", created_at=completed_at - timedelta(days=40), status="open")

        # After window (> completed_at): 1 boundary finding + 2 naming findings (so 1/3 boundary PRs vs 3/5 before)
        self._insert_finding("app", 210, category="boundary", created_at=completed_at + timedelta(days=3), status="open")
        self._insert_finding("app", 211, category="naming", created_at=completed_at + timedelta(days=4), status="open")
        self._insert_finding("app", 212, category="naming", created_at=completed_at + timedelta(days=5), status="open")

        # Approved proposal 1: boundary (category explicitly set), completed ticket with its own PR (must be excluded from counts)
        prop1 = gardener.create_proposal(
            self.con,
            "app",
            title="[gardener][app] enforce boundary check",
            body="body",
            category="boundary",
            path="src/mod.py",
            symbol="fn",
            pr_count=2,
            finding_ids=[f_b1, f_b2],
            now_dt=completed_at - timedelta(days=2),
        )
        with mock.patch.object(github, "gh_api", return_value={
            "number": 500,
            "html_url": "https://github.com/org/app/issues/500",
            "labels": [{"name": "tp"}, {"name": "gardener"}],
            "assignees": [],
        }):
            gardener.approve_proposal(self.con, prop1["id"], actor="owner", now_dt=completed_at - timedelta(days=2))
        self.con.execute(
            """INSERT INTO tickets(gid, key, name, url, completed, stage, done_at, skip)
               VALUES('gh:org/app#500', 'APP-500', '[gardener][app] enforce boundary check',
                      'https://github.com/org/app/issues/500', 1, 'done', ?, 0)""",
            (completed_at.isoformat(timespec="seconds"),),
        )
        self.con.execute(
            """INSERT INTO prs(url, ticket_gid, repo, github, number, title, state, is_draft, created_at, updated_at, merged_at, prod_at)
               VALUES('https://github.com/org/app/pull/501', 'gh:org/app#500', 'app', 'org/app', 501, 'fix', 'MERGED', 0, ?, ?, ?, ?)""",
            (
                completed_at.isoformat(timespec="seconds"),
                completed_at.isoformat(timespec="seconds"),
                completed_at.isoformat(timespec="seconds"),
                completed_at.isoformat(timespec="seconds"),
            ),
        )
        self._insert_finding(
            "app", 501, category="boundary", created_at=completed_at - timedelta(hours=2), status="open", include_pr=False
        )

        # Approved proposal 2: category inferred from finding_ids (type-safety), completed with 0 after findings -> no_recurrence
        f_ts = self._insert_finding("api", 301, category="type-safety", created_at=completed_at - timedelta(days=6), status="encoded")
        prop2 = gardener.create_proposal(
            self.con,
            "api",
            title="[gardener][api] enforce typing",
            body="body",
            category="",
            finding_ids=[f_ts],
            now_dt=completed_at - timedelta(days=1),
        )
        with mock.patch.object(github, "gh_api", return_value={
            "number": 600,
            "html_url": "https://github.com/org/api/issues/600",
            "labels": [{"name": "tp"}, {"name": "gardener"}],
            "assignees": [],
        }):
            gardener.approve_proposal(self.con, prop2["id"], actor="owner", now_dt=completed_at - timedelta(days=1))
        self.con.execute(
            """INSERT INTO tickets(gid, key, name, url, completed, stage, done_at, skip)
               VALUES('gh:org/api#600', 'API-600', '[gardener][api] enforce typing',
                      'https://github.com/org/api/issues/600', 1, 'done', ?, 0)""",
            (completed_at.isoformat(timespec="seconds"),),
        )

        # Approved proposal 3: still open (must NOT be included) + skipped ticket (must NOT be included)
        prop3 = gardener.create_proposal(
            self.con,
            "api",
            title="[gardener][api] still open",
            body="body",
            category="security",
            now_dt=NOW,
        )
        with mock.patch.object(github, "gh_api", return_value={
            "number": 601,
            "html_url": "https://github.com/org/api/issues/601",
            "labels": [{"name": "tp"}, {"name": "gardener"}],
            "assignees": [],
        }):
            gardener.approve_proposal(self.con, prop3["id"], actor="owner", now_dt=NOW)
        self.con.execute(
            """INSERT INTO tickets(gid, key, name, url, completed, stage, skip)
               VALUES('gh:org/api#601', 'API-601', '[gardener][api] still open',
                      'https://github.com/org/api/issues/601', 0, 'in_progress', 0)"""
        )
        self.con.commit()

        metrics = gardener.recurrence_metrics(self.con, window_days=30, now_dt=NOW)
        self.assertEqual(metrics["window_days"], 30)
        self.assertEqual(metrics["summary"]["completed_tickets"], 2)
        self.assertEqual(metrics["summary"]["before_findings"], 4)
        self.assertEqual(metrics["summary"]["after_findings"], 1)
        self.assertEqual(metrics["summary"]["no_recurrence_count"], 1)
        self.assertEqual(metrics["summary"]["improved_count"], 2)
        self.assertEqual(metrics["summary"]["recurred_count"], 1)
        self.assertEqual(metrics["summary"]["change_pct"], -75.0)

        by_pid = {t["proposal_id"]: t for t in metrics["tickets"]}
        t1 = by_pid[prop1["id"]]
        self.assertEqual(t1["category"], "boundary")
        self.assertEqual(t1["before_findings"], 3)
        self.assertEqual(t1["after_findings"], 1)
        self.assertEqual(t1["before_prs"], 3)
        self.assertEqual(t1["after_prs"], 1)
        self.assertEqual(t1["before_reviewed_prs"], 5)
        self.assertEqual(t1["after_reviewed_prs"], 3)
        self.assertEqual(t1["before_rate"], 0.6)
        self.assertEqual(t1["after_rate"], 0.3333)
        self.assertEqual(t1["status"], "improved")
        self.assertEqual(t1["change_pct"], -66.7)

        t2 = by_pid[prop2["id"]]
        self.assertEqual(t2["category"], "type-safety")
        self.assertEqual(t2["before_findings"], 1)
        self.assertEqual(t2["after_findings"], 0)
        self.assertEqual(t2["status"], "no_recurrence")

        # CLI `gardener recurrence --repo app --json`
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            cli.main(["gardener", "recurrence", "--repo", "app", "--window-days", "30", "--json"])
        cli_metrics = json.loads(out.getvalue())
        self.assertEqual(cli_metrics["summary"]["completed_tickets"], 1)
        self.assertEqual(cli_metrics["tickets"][0]["ticket_key"], "APP-500")

    def test_force_manual_run_allows_propose_and_keeps_same_run_dedup(self):
        # Seed an open gardener ticket and an existing pending proposal from an earlier run
        self.con.execute(
            """INSERT INTO tickets(gid, key, name, url, tags, completed, assigned, stage, repo_override, skip)
               VALUES('gh:org/app#901', 'APP-901', '[gardener][app] open work',
                      'https://github.com/org/app/issues/901', '["tp","gardener"]', 0, 1, 'in_progress', 'app', 0)"""
        )
        self.con.commit()

        # Without force, create_proposal is blocked by open gardener ticket
        with self.assertRaises(gardener.GardenerConflict):
            gardener.create_proposal(
                self.con,
                "app",
                title="[gardener][app] blocked without force",
                body="body",
                now_dt=NOW,
            )

        # Force create an existing pending proposal (simulating a previous pending proposal)
        existing_prop = gardener.create_proposal(
            self.con,
            "app",
            title="[gardener][app] earlier pending proposal",
            body="earlier body",
            category="naming",
            path="src/old.py",
            symbol="old_fn",
            force=True,
            now_dt=NOW - timedelta(hours=1),
        )
        self.assertEqual(existing_prop["status"], "pending")

        # trigger_manual_run(force=False) is blocked; force=True succeeds and passes run_id + force
        with self.assertRaises(gardener.GardenerConflict):
            gardener.trigger_manual_run(self.con, "app", actor="tester", force=False, now_dt=NOW)

        log_path = self.tmp / "force-manual.log"
        with mock.patch.object(runner, "launch", return_value="301 " + str(log_path)) as launch_mock, \
                mock.patch.object(runner, "log_path", return_value=log_path), \
                mock.patch.object(runner, "agent_state", return_value=(True, None)):
            started = gardener.trigger_manual_run(self.con, "app", actor="tester", force=True, now_dt=NOW)
            run_id = started["run"]["id"]
            launch_mock.assert_called_once()
            self.assertEqual(launch_mock.call_args.kwargs["gardener_run_id"], run_id)
            self.assertTrue(launch_mock.call_args.kwargs["gardener_force"])
            self.assertIn(f"--run-id {run_id} --force", launch_mock.call_args.args[1])

        # Without force or TP_GARDENER_FORCE, proposing into the running run still raises 409
        with self.assertRaises(gardener.GardenerConflict):
            gardener.create_proposal(
                self.con,
                "app",
                title="[gardener][app] blocked non-force",
                body="body",
                run_id=run_id,
                force=False,
                now_dt=NOW,
            )

        # With CLI --force (and explicit --run-id), proposing succeeds despite open ticket + earlier pending proposal
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            cli.main([
                "gardener", "propose",
                "--repo", "app",
                "--title", "[gardener][app] forced proposal A",
                "--body", "body A",
                "--category", "boundary",
                "--path", "src/auth.py",
                "--symbol", "verify_token",
                "--run-id", str(run_id),
                "--force",
                "--json",
            ])
        prop_a = json.loads(out.getvalue())
        self.assertEqual(prop_a["run_id"], run_id)
        self.assertEqual(prop_a["status"], "pending")

        # Same-run duplicate key is still rejected even with force=True / TP_GARDENER_FORCE=1
        with mock.patch.dict(os.environ, {"TP_GARDENER_FORCE": "1", "TP_GARDENER_RUN_ID": str(run_id)}):
            with self.assertRaises(gardener.GardenerConflict):
                gardener.create_proposal(
                    self.con,
                    "app",
                    title="[gardener][app] different title same key",
                    body="body dup key",
                    category="boundary",
                    path="src/auth.py",
                    symbol="verify_token",
                    now_dt=NOW,
                )

            # Same-run duplicate title is also rejected even with force=True
            with self.assertRaises(gardener.GardenerConflict):
                gardener.create_proposal(
                    self.con,
                    "app",
                    title="[gardener][app] FORCED PROPOSAL A",
                    body="body dup title",
                    category="security",
                    path="src/other.py",
                    symbol="other_fn",
                    force=True,
                    now_dt=NOW,
                )

            # Distinct proposal in the same forced run succeeds using env fallback (no --run-id, no force=True arg)
            prop_b = gardener.create_proposal(
                self.con,
                "app",
                title="[gardener][app] forced proposal B",
                body="body B",
                category="security",
                path="src/other.py",
                symbol="other_fn",
                now_dt=NOW,
            )
            self.assertEqual(prop_b["run_id"], run_id)

            # TP_GARDENER_FORCE=1 scoped to app's TP_GARDENER_RUN_ID must NOT bypass conflicts on another repo (`api`)
            gardener.create_proposal(
                self.con,
                "api",
                title="[gardener][api] api pending",
                body="api body",
                force=True,
                now_dt=NOW,
            )
            with self.assertRaises(gardener.GardenerConflict):
                gardener.create_proposal(
                    self.con,
                    "api",
                    title="[gardener][api] should stay blocked",
                    body="api body 2",
                    now_dt=NOW,
                )

    def test_manual_run_env_injection_auto_links_run_id_and_finalizes_proposed(self):
        logs_dir = self.tmp / "agents"
        procs: list[subprocess.Popen] = []
        real_popen = subprocess.Popen

        def capture_popen(*args, **kwargs):
            proc = real_popen(*args, **kwargs)
            procs.append(proc)
            return proc

        env_cmd = [
            "sh",
            "-c",
            'printf "RUN_ID=%s\\nFORCE=%s\\n" "$TP_GARDENER_RUN_ID" "$TP_GARDENER_FORCE"',
        ]
        with mock.patch.object(runner, "LOGS", logs_dir), \
                mock.patch.object(runner, "settings", return_value={"agent": "claude", "owner_name": "Tester"}), \
                mock.patch.object(runner, "asana_rules", return_value=""), \
                mock.patch.object(runner, "gh_env", side_effect=lambda env, **_: env), \
                mock.patch.object(accounts, "agent_env", return_value={}), \
                mock.patch.object(runner, "command", return_value=env_cmd), \
                mock.patch.object(runner.subprocess, "Popen", side_effect=capture_popen):
            # 1. Non-force manual run injects TP_GARDENER_RUN_ID and strips stale TP_GARDENER_FORCE
            with mock.patch.dict(os.environ, {"TP_GARDENER_FORCE": "1", "TP_GARDENER_RUN_ID": "999"}):
                started = gardener.trigger_manual_run(self.con, "app", actor="tester", force=False, now_dt=NOW)
            procs[-1].wait(timeout=10)
            run_id = started["run"]["id"]
            log_file = Path(started["run"]["log_path"])
            lines = dict(
                line.split("=", 1)
                for line in log_file.read_text(encoding="utf-8").splitlines()
                if "=" in line
            )
            self.assertEqual(lines["RUN_ID"], str(run_id))
            self.assertEqual(lines["FORCE"], "")

            # Agent calls `tp gardener propose` WITHOUT `--run-id`, relying on TP_GARDENER_RUN_ID env var
            out = io.StringIO()
            with mock.patch.dict(os.environ, {"TP_GARDENER_RUN_ID": str(run_id)}), \
                    contextlib.redirect_stdout(out):
                cli.main([
                    "gardener", "propose",
                    "--repo", "app",
                    "--title", "[gardener][app] env-linked proposal",
                    "--body", "auto linked body",
                    "--category", "boundary",
                    "--json",
                ])
            prop = json.loads(out.getvalue())
            self.assertEqual(prop["run_id"], run_id)

            # finalize_running marks the exited manual run as `proposed` (not `noop`)
            done = gardener.finalize_running(self.con, repo="app", now_dt=NOW + timedelta(seconds=5))
            self.assertEqual(len(done), 1)
            self.assertEqual(done[0]["id"], run_id)
            self.assertEqual(done[0]["status"], "proposed")
            self.assertEqual(done[0]["proposal_ids"], [prop["id"]])

            # 2. Force manual run injects both TP_GARDENER_RUN_ID and TP_GARDENER_FORCE=1
            started_force = gardener.trigger_manual_run(self.con, "app", actor="tester", force=True, now_dt=NOW)
            procs[-1].wait(timeout=10)
            force_run_id = started_force["run"]["id"]
            force_lines = dict(
                line.split("=", 1)
                for line in Path(started_force["run"]["log_path"]).read_text(encoding="utf-8").splitlines()
                if "=" in line
            )
            self.assertEqual(force_lines["RUN_ID"], str(force_run_id))
            self.assertEqual(force_lines["FORCE"], "1")

            # 3. Non-gardener launch strips TP_GARDENER_FORCE as well
            with mock.patch.dict(os.environ, {"TP_GARDENER_FORCE": "1", "TP_GARDENER_RUN_ID": str(force_run_id)}):
                other_handle = runner.launch(str(self.tmp), "review", "auto-review", role="review")
                procs[-1].wait(timeout=10)
            other_lines = dict(
                line.split("=", 1)
                for line in runner.log_path(other_handle).read_text(encoding="utf-8").splitlines()
                if "=" in line
            )
            self.assertEqual(other_lines["RUN_ID"], "")
            self.assertEqual(other_lines["FORCE"], "")

    def test_recurrence_metrics_includes_auto_ticket_and_dedups_approved(self):
        completed_at = NOW - timedelta(days=10)

        # Findings for `app` (boundary) before and after completion
        f_b1 = self._insert_finding(
            "app", 701, category="boundary", path="src/auth.py", symbol="verify",
            created_at=completed_at - timedelta(days=6), status="open",
        )
        f_b2 = self._insert_finding(
            "app", 702, category="boundary", path="src/auth.py", symbol="verify",
            created_at=completed_at - timedelta(days=3), status="open",
        )
        # Unrelated finding encoded by APP-7000 must NOT match APP-700
        f_other = self._insert_finding(
            "app", 703, category="security", path="src/sec.py", symbol="hash_pw",
            created_at=completed_at - timedelta(days=4), status="open",
        )
        review_findings.update_findings_status(
            self.con, [f_b1], "encoded", encoded_by="https://github.com/org/app/pull/750"
        )
        review_findings.update_findings_status(self.con, [f_b2], "encoded", encoded_by="APP-700")
        review_findings.update_findings_status(self.con, [f_other], "encoded", encoded_by="APP-7000")
        self.con.commit()

        # 1. Completed auto_ticket recorded in gardener_runs (status='created'), category resolved via encoded_by
        self.con.execute(
            """INSERT INTO tickets(gid, key, name, url, completed, stage, done_at, skip)
               VALUES('gh:org/app#700', 'APP-700', '[gardener][app] add token guard',
                      'https://github.com/org/app/issues/700', 1, 'done', ?, 0)""",
            (completed_at.isoformat(timespec="seconds"),),
        )
        self.con.execute(
            """INSERT INTO prs(url, ticket_gid, repo, github, number, title, state, is_draft, created_at, updated_at, merged_at, prod_at)
               VALUES('https://github.com/org/app/pull/750', 'gh:org/app#700', 'app', 'org/app', 750, 'fix', 'MERGED', 0, ?, ?, ?, ?)""",
            (
                completed_at.isoformat(timespec="seconds"),
                completed_at.isoformat(timespec="seconds"),
                completed_at.isoformat(timespec="seconds"),
                completed_at.isoformat(timespec="seconds"),
            ),
        )
        gardener.record_run(
            self.con,
            "app",
            tickets=["APP-700"],
            status="created",
            note="자동 티켓 발행",
            now_dt=completed_at - timedelta(days=1),
        )

        # 2. Completed auto_ticket without encoded_by findings: category resolved from Markdown bold label in `tickets.notes`
        self._insert_finding(
            "api", 801, category="type-safety", created_at=completed_at - timedelta(days=5), status="open"
        )
        self._insert_finding(
            "api", 802, category="type-safety", created_at=completed_at + timedelta(days=2), status="open"
        )
        self.con.execute(
            """INSERT INTO tickets(gid, key, name, url, notes, completed, stage, done_at, skip)
               VALUES('gh:org/api#800', 'API-800', '[gardener][api] strict typing check',
                      'https://github.com/org/api/issues/800', '## 근거\n- **카테고리**: `type-safety`\n', 1, 'done', ?, 0)""",
            (completed_at.isoformat(timespec="seconds"),),
        )
        gardener.record_run(
            self.con,
            "api",
            tickets=["API-800"],
            status="created",
            note="타입 체크 티켓",
            now_dt=completed_at - timedelta(days=1),
        )

        # 3. Approved proposal ALSO recorded in gardener_runs(status='created') -> must NOT be duplicated!
        prop = gardener.create_proposal(
            self.con,
            "app",
            title="[gardener][app] dead code check",
            body="body",
            category="dead-code",
            now_dt=completed_at - timedelta(days=2),
        )
        with mock.patch.object(github, "gh_api", return_value={
            "number": 710,
            "html_url": "https://github.com/org/app/issues/710",
            "labels": [{"name": "tp"}, {"name": "gardener"}],
            "assignees": [],
        }):
            gardener.approve_proposal(self.con, prop["id"], actor="owner", now_dt=completed_at - timedelta(days=2))
        self.con.execute(
            """INSERT INTO tickets(gid, key, name, url, completed, stage, done_at, skip)
               VALUES('gh:org/app#710', 'APP-710', '[gardener][app] dead code check',
                      'https://github.com/org/app/issues/710', 1, 'done', ?, 0)""",
            (completed_at.isoformat(timespec="seconds"),),
        )
        gardener.record_run(
            self.con,
            "app",
            tickets=["APP-710"],
            status="created",
            note="duplicate run record for approved proposal",
            now_dt=completed_at - timedelta(days=2),
        )

        # 4. Open auto_ticket and skipped auto_ticket must NOT be included
        self.con.execute(
            """INSERT INTO tickets(gid, key, name, url, notes, completed, stage, skip)
               VALUES('gh:org/app#720', 'APP-720', '[gardener][app] open auto', '', 'category: naming', 0, 'in_progress', 0)"""
        )
        self.con.execute(
            """INSERT INTO tickets(gid, key, name, url, notes, completed, stage, done_at, skip)
               VALUES('gh:org/app#721', 'APP-721', '[gardener][app] skipped auto', '', 'category: naming', 1, 'done', ?, 1)""",
            (completed_at.isoformat(timespec="seconds"),),
        )
        gardener.record_run(
            self.con,
            "app",
            tickets=["APP-720", "APP-721"],
            status="created",
            now_dt=completed_at - timedelta(days=1),
        )
        self.con.commit()

        metrics = gardener.recurrence_metrics(self.con, window_days=30, now_dt=NOW)
        # Exactly 3 tickets: APP-700 (auto_ticket), API-800 (auto_ticket), APP-710 (approved proposal, deduplicated)
        self.assertEqual(metrics["summary"]["completed_tickets"], 3)
        by_key = {t["ticket_key"]: t for t in metrics["tickets"]}
        self.assertEqual(set(by_key), {"APP-700", "API-800", "APP-710"})

        auto_app = by_key["APP-700"]
        self.assertIsNone(auto_app["proposal_id"])
        self.assertEqual(auto_app["category"], "boundary")
        self.assertEqual(auto_app["path"], "src/auth.py")
        self.assertEqual(auto_app["symbol"], "verify")
        self.assertEqual(auto_app["before_findings"], 2)
        self.assertEqual(auto_app["after_findings"], 0)
        self.assertEqual(auto_app["status"], "no_recurrence")

        auto_api = by_key["API-800"]
        self.assertIsNone(auto_api["proposal_id"])
        self.assertEqual(auto_api["category"], "type-safety")
        self.assertEqual(auto_api["before_findings"], 1)
        self.assertEqual(auto_api["after_findings"], 1)
        self.assertEqual(auto_api["status"], "unchanged")

        approved_app = by_key["APP-710"]
        self.assertEqual(approved_app["proposal_id"], prop["id"])
        self.assertEqual(approved_app["category"], "dead-code")

        # Non-JSON CLI output renders auto_ticket cleanly without `#None`
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            cli.main(["gardener", "recurrence", "--window-days", "30"])
        cli_text = out.getvalue()
        self.assertIn("APP-700", cli_text)
        self.assertNotIn("#None", cli_text)


if __name__ == "__main__":
    unittest.main()
