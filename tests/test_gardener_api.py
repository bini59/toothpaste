"""TOOTHPASTE-265: HTTP API tests for gardener overview, runs, logs, proposals, and findings."""
from __future__ import annotations

import http.client
import json
import os
import tempfile
import threading
import unittest
from concurrent.futures import ThreadPoolExecutor
from contextlib import closing
from datetime import datetime, timedelta, timezone
from http.server import ThreadingHTTPServer
from pathlib import Path
from unittest import mock

import _fast_db
from ticket_pilot import config as G, gardener, review_findings, runner, server as S
from ticket_pilot.integrations import github
from ticket_pilot import runtime
from ticket_pilot.storage import config_io
from ticket_pilot.storage import db as storage_db
from ticket_pilot.storage import connection

NOW = datetime(2026, 12, 7, 12, 0, tzinfo=timezone.utc)


class GardenerHTTPTest(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        self.db_path = self.tmp / "tp.db"
        _fast_db.seed_empty_db(self.db_path)

        self.app_dir = self.tmp / "app"
        self.app_dir.mkdir()
        self.api_dir = self.tmp / "api"
        self.api_dir.mkdir()

        self.enterContext(mock.patch.dict(os.environ, {"TP_MODE": "host", "TP_AGENT": ""}))
        self.enterContext(mock.patch.object(runtime, "DB_PATH", self.db_path))
        self.enterContext(mock.patch.object(runtime, "DATA", self.tmp / "data"))
        self.enterContext(mock.patch.object(connection, "_main_connections", {}))
        self.enterContext(mock.patch.object(G, "backup_dir", return_value=self.tmp / "backups"))
        config_io.config_cache_clear()
        self.addCleanup(config_io.config_cache_clear)

        self.con = storage_db.db()
        self.addCleanup(connection.close_db, self.con)

        doc = config_io.effective_config({
            "settings": {"owner_name": "Owner", "asana_enabled": False, "garden": {"enabled": True}},
            "project_map": {
                "repos": {
                    "app": {
                        "path": str(self.app_dir),
                        "github": "org/app",
                        "garden": {"enabled": True, "mode": "propose", "prose_audit": True},
                    },
                    "api": {
                        "path": str(self.api_dir),
                        "github": "org/api",
                        "garden": {"enabled": False, "mode": "propose"},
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
        G.save(self.con, doc, actor="test")

        self.srv = self.enterContext(ThreadingHTTPServer(("127.0.0.1", 0), S.H))
        threading.Thread(target=self.srv.serve_forever, args=(0.005,), daemon=True).start()
        self.addCleanup(self.srv.shutdown)

    def call(self, method: str, path: str, body: dict | None = None):
        raw_body = None
        headers = {}
        if body is not None:
            raw_body = json.dumps(body)
            headers["Content-Type"] = "application/json"
        with closing(http.client.HTTPConnection("127.0.0.1", self.srv.server_port, timeout=10)) as conn:
            conn.request(method, path, raw_body, headers)
            resp = conn.getresponse()
            data = json.loads(resp.read().decode("utf-8"))
            return resp.status, data

    def _seed_finding(self, repo: str = "app", pr_number: int = 1, category: str = "boundary", status: str = "open") -> int:
        ts = (NOW - timedelta(hours=1)).isoformat()
        pr_url = f"https://github.com/org/{repo}/pull/{pr_number}"
        tgid = f"t-{repo}-{pr_number}"
        self.con.execute("INSERT OR IGNORE INTO tickets(gid, key, name) VALUES(?, ?, ?)", (tgid, tgid, tgid))
        self.con.execute(
            """INSERT OR IGNORE INTO prs(url, run_id, ticket_gid, repo, github, number, title, state, is_draft, head_sha, created_at, updated_at)
               VALUES(?, NULL, ?, ?, ?, ?, ?, 'MERGED', 0, ?, ?, ?)""",
            (pr_url, tgid, repo, f"org/{repo}", pr_number, f"PR #{pr_number}", f"sha{pr_number}", ts, ts),
        )
        cur = self.con.execute(
            """INSERT INTO reviews(pr_url, ticket_gid, head_sha, verdict, summary, body, posted, created_at, source)
               VALUES(?, ?, ?, 'changes', 'sum', 'body', 1, ?, NULL)""",
            (pr_url, tgid, f"sha{pr_number}", ts),
        )
        review_id = cur.lastrowid
        review_findings.save_findings(
            self.con,
            review_id,
            [{
                "category": category,
                "path": f"src/{repo}.py",
                "symbol": "check",
                "summary": f"finding {pr_number}",
                "rule_candidate": "enforce check",
            }],
            repo=repo,
            pr_url=pr_url,
            head_sha=f"sha{pr_number}",
            created_at=ts,
        )
        fid = self.con.execute("SELECT id FROM review_findings ORDER BY id DESC LIMIT 1").fetchone()["id"]
        if status != "open":
            review_findings.update_findings_status(self.con, [fid], status, encoded_by="seed")
        self.con.commit()
        return fid

    def test_get_gardener_overview_and_runs_and_logs(self):
        self._seed_finding("app", 1)
        self._seed_finding("app", 2)
        self._seed_finding("api", 3, status="encoded")

        prop = gardener.create_proposal(
            self.con,
            "app",
            title="[gardener][app] add check",
            body="proposal body",
            category="boundary",
            path="src/app.py",
            symbol="check",
            pr_count=2,
            now_dt=NOW,
        )
        rec = gardener.record_run(
            self.con,
            "app",
            proposal_ids=[prop["id"]],
            status="proposed",
            note="1건 제안",
            now_dt=NOW,
        )
        gardener.record_run(self.con, "api", tickets=[], note="api noop", now_dt=NOW)

        # Attach real log files to app run for log tail verification
        log_file = self.tmp / "run1.log"
        log_file.write_text("line1\nline2\n", encoding="utf-8")
        Path(f"{log_file}.err").write_text("warn1\n", encoding="utf-8")
        self.con.execute("UPDATE gardener_runs SET log_path=? WHERE id=?", (str(log_file), rec["run_id"]))
        self.con.commit()

        code, overview = self.call("GET", "/api/gardener")
        self.assertEqual(code, 200)
        self.assertTrue(overview["global_enabled"])
        self.assertEqual(overview["pending_proposals_count"], 1)
        self.assertEqual(len(overview["proposals"]), 1)
        self.assertEqual(len(overview["runs"]), 2)
        by_repo = {r["repo"]: r for r in overview["repos"]}
        self.assertEqual(by_repo["app"]["open_findings_count"], 2)
        self.assertEqual(by_repo["app"]["pending_proposals_count"], 1)
        self.assertEqual(by_repo["app"]["last_run"]["id"], rec["run_id"])

        # Filtered overview (eligible_count reflects the filtered repo)
        code, app_only = self.call("GET", "/api/gardener?repo=app&limit=1")
        self.assertEqual(code, 200)
        self.assertEqual(len(app_only["repos"]), 1)
        self.assertEqual(len(app_only["runs"]), 1)
        self.assertEqual(app_only["runs"][0]["repo"], "app")
        self.assertEqual(app_only["eligible_count"], 0)

        code, api_only = self.call("GET", "/api/gardener?repo=api")
        self.assertEqual(code, 200)
        self.assertEqual(api_only["eligible_count"], 0)

        # Runs list & log tail
        code, runs_res = self.call("GET", "/api/gardener/runs?repo=app&limit=5")
        self.assertEqual(code, 200)
        self.assertEqual(runs_res["total"], 1)
        self.assertEqual(runs_res["runs"][0]["id"], rec["run_id"])

        code, log_res = self.call("GET", f"/api/gardener/runs?id={rec['run_id']}")
        self.assertEqual(code, 200)
        self.assertEqual(log_res["log_tail"]["stdout"], "line1\nline2\n")
        self.assertEqual(log_res["log_tail"]["stderr"], "warn1\n")

        code, log_res2 = self.call("GET", f"/api/gardener/run-log?id={rec['run_id']}")
        self.assertEqual(code, 200)
        self.assertEqual(log_res2["log_tail"]["stdout"], "line1\nline2\n")

        code, missing = self.call("GET", "/api/gardener/runs?id=9999")
        self.assertEqual(code, 404)

    def test_findings_list_and_status_transitions(self):
        fid1 = self._seed_finding("app", 10, category="boundary")
        fid2 = self._seed_finding("app", 11, category="type-safety")
        self._seed_finding("api", 12, category="dead-code", status="wontfix")

        code, data = self.call("GET", "/api/gardener/findings?repo=app")
        self.assertEqual(code, 200)
        self.assertEqual(len(data["findings"]), 2)
        self.assertEqual(data["counts"], {"open": 2, "encoded": 0, "wontfix": 0, "total": 2})

        # open -> encoded
        code, upd = self.call("POST", "/api/gardener/findings/update", {
            "ids": [fid1],
            "status": "encoded",
            "encoded_by": "https://github.com/org/app/pull/99",
        })
        self.assertEqual(code, 200)
        self.assertEqual(upd["findings"][0]["status"], "encoded")
        self.assertEqual(upd["findings"][0]["encoded_by"], "https://github.com/org/app/pull/99")

        # encoded -> wontfix
        code, upd2 = self.call("POST", "/api/gardener/findings/update", {
            "ids": [fid2],
            "status": "wontfix",
        })
        self.assertEqual(code, 200)
        self.assertEqual(upd2["findings"][0]["status"], "wontfix")

        # Filter by status=encoded
        code, enc = self.call("GET", "/api/gardener/findings?repo=app&status=encoded")
        self.assertEqual(code, 200)
        self.assertEqual([f["id"] for f in enc["findings"]], [fid1])
        self.assertEqual(enc["counts"], {"open": 0, "encoded": 1, "wontfix": 1, "total": 2})

        # wontfix -> open clears encoded_by
        code, reopened = self.call("POST", "/api/gardener/findings/update", {
            "ids": [fid1],
            "status": "open",
        })
        self.assertEqual(code, 200)
        self.assertEqual(reopened["findings"][0]["status"], "open")
        self.assertIsNone(reopened["findings"][0]["encoded_by"])

        # Invalid status / oversized id -> 400; missing id -> 404
        self.assertEqual(self.call("POST", "/api/gardener/findings/update", {"ids": [fid1], "status": "bad"})[0], 400)
        self.assertEqual(self.call("POST", "/api/gardener/findings/update", {"ids": [2**80], "status": "encoded"})[0], 400)
        self.assertEqual(self.call("POST", "/api/gardener/findings/update", {"ids": [9999], "status": "encoded"})[0], 404)

    def test_proposal_approve_dismiss_and_duplicate_prevention(self):
        prop1 = gardener.create_proposal(
            self.con,
            "app",
            title="[gardener][app] enforce validation",
            body="body 1",
            now_dt=NOW,
        )
        prop2 = gardener.create_proposal(
            self.con,
            "api",
            title="[gardener][api] enforce typing",
            body="body 2",
            now_dt=NOW,
        )

        # Dismiss prop2 without mark_findings_wontfix
        code, dis = self.call("POST", "/api/gardener/proposals/dismiss", {
            "id": prop2["id"],
            "reason": "duplicate rule",
        })
        self.assertEqual(code, 200)
        self.assertEqual(dis["proposal"]["status"], "dismissed")
        self.assertEqual(dis["proposal"]["dismiss_reason"], "duplicate rule")
        self.assertEqual(dis["wontfix_finding_ids"], [])

        # Dismiss another api proposal with mark_findings_wontfix
        fid_open = self._seed_finding("api", 30, category="type-safety", status="open")
        fid_enc = self._seed_finding("api", 31, category="type-safety", status="encoded")
        prop_wf = gardener.create_proposal(
            self.con,
            "api",
            title="[gardener][api] enforce typing with findings",
            body="body wf",
            category="type-safety",
            finding_ids=[fid_open, fid_enc],
            now_dt=NOW,
        )
        # Invalid non-bool mark_findings_wontfix -> 400
        self.assertEqual(
            self.call("POST", "/api/gardener/proposals/dismiss", {"id": prop_wf["id"], "mark_findings_wontfix": "yes"})[0],
            400,
        )
        code_wf, dis_wf = self.call("POST", "/api/gardener/proposals/dismiss", {
            "id": prop_wf["id"],
            "reason": "wontfix rule",
            "mark_findings_wontfix": True,
        })
        self.assertEqual(code_wf, 200)
        self.assertEqual(dis_wf["wontfix_finding_ids"], [fid_open])
        self.assertEqual(
            self.con.execute("SELECT status FROM review_findings WHERE id=?", (fid_open,)).fetchone()["status"],
            "wontfix",
        )
        self.assertEqual(
            self.con.execute("SELECT status FROM review_findings WHERE id=?", (fid_enc,)).fetchone()["status"],
            "encoded",
        )
        # Second dismiss or approve after dismiss -> 409
        self.assertEqual(self.call("POST", "/api/gardener/proposals/dismiss", {"id": prop2["id"]})[0], 409)
        self.assertEqual(self.call("POST", "/api/gardener/proposals/approve", {"id": prop2["id"]})[0], 409)

        # Concurrent double approval on prop1 -> exactly one 200 and one 409, gh_api called once
        call_lock = threading.Lock()
        gh_calls = []

        def fake_gh(method, path, body=None):
            with call_lock:
                gh_calls.append((method, path))
            if method == "POST" and path == "repos/org/app/issues":
                return {
                    "number": 42,
                    "html_url": "https://github.com/org/app/issues/42",
                    "labels": [{"name": "tp"}, {"name": "gardener"}],
                    "assignees": [],
                }
            raise AssertionError(f"unexpected gh_api: {method} {path}")

        with mock.patch.object(github, "gh_api", side_effect=fake_gh):
            with ThreadPoolExecutor(max_workers=2) as pool:
                futs = [
                    pool.submit(self.call, "POST", "/api/gardener/proposals/approve", {"id": prop1["id"]})
                    for _ in range(2)
                ]
                results = [f.result() for f in futs]

        statuses = sorted(r[0] for r in results)
        self.assertEqual(statuses, [200, 409])
        self.assertEqual(len(gh_calls), 1)
        ok_payload = next(r[1] for r in results if r[0] == 200)
        self.assertEqual(ok_payload["ticket"]["key"], "APP-42")
        self.assertEqual(ok_payload["proposal"]["status"], "approved")
        self.assertEqual(ok_payload["proposal"]["ticket_key"], "APP-42")
        self.assertEqual(ok_payload["proposal"]["ticket_gid"], "gh:org/app#42")
        self.assertEqual(ok_payload["proposal"]["ticket_url"], "https://github.com/org/app/issues/42")

        # Subsequent approval -> 409 without touching gh_api
        code, again = self.call("POST", "/api/gardener/proposals/approve", {"id": prop1["id"]})
        self.assertEqual(code, 409)
        self.assertEqual(len(gh_calls), 1)

    def test_manual_run_and_prose_audit_endpoints(self):
        # Unknown repo -> 404
        self.assertEqual(self.call("POST", "/api/gardener/run", {"repo": "missing"})[0], 404)

        log_path = self.tmp / "manual.log"
        with mock.patch.object(runner, "launch", return_value="202 " + str(log_path)) as launch_mock, \
                mock.patch.object(runner, "log_path", return_value=log_path), \
                mock.patch.object(runner, "agent_state", return_value=(True, None)):
            code, res = self.call("POST", "/api/gardener/run", {"repo": "app"})
            self.assertEqual(code, 200)
            self.assertTrue(res["ok"])
            self.assertEqual(res["run"]["status"], "running")
            self.assertEqual(res["run"]["trigger"], "manual")
            launch_mock.assert_called_once()

            # Duplicate run while running -> 409
            code2, dup = self.call("POST", "/api/gardener/run", {"repo": "app"})
            self.assertEqual(code2, 409)

        # Existing prose-audit endpoint remains operational
        with mock.patch.object(github, "gh_api") as gh_api:
            gh_api.return_value = {
                "number": 80,
                "html_url": "https://github.com/org/app/issues/80",
                "labels": [{"name": "tp"}, {"name": "gardener"}],
                "assignees": [],
            }
            code, pa = self.call("POST", "/api/gardener/prose-audit", {"repo": "app"})
            self.assertEqual(code, 200)
            self.assertEqual(pa["ticket"]["key"], "APP-80")

    def test_recurrence_endpoint_and_overview_payload(self):
        done_at = NOW - timedelta(days=5)
        self._seed_finding("app", 201, category="boundary")
        self.con.execute(
            "UPDATE review_findings SET created_at=? WHERE repo='app'",
            ((done_at - timedelta(days=2)).isoformat(timespec="seconds"),),
        )
        prop = gardener.create_proposal(
            self.con,
            "app",
            title="[gardener][app] guard boundary",
            body="body",
            category="boundary",
            now_dt=done_at - timedelta(days=1),
        )
        with mock.patch.object(github, "gh_api", return_value={
            "number": 91,
            "html_url": "https://github.com/org/app/issues/91",
            "labels": [{"name": "tp"}, {"name": "gardener"}],
            "assignees": [],
        }):
            gardener.approve_proposal(self.con, prop["id"], actor="owner", now_dt=done_at - timedelta(days=1))
        self.con.execute(
            """INSERT INTO tickets(gid, key, name, url, completed, stage, done_at, skip)
               VALUES('gh:org/app#91', 'APP-91', '[gardener][app] guard boundary',
                      'https://github.com/org/app/issues/91', 1, 'done', ?, 0)""",
            (done_at.isoformat(timespec="seconds"),),
        )
        self.con.commit()

        code, ov = self.call("GET", "/api/gardener")
        self.assertEqual(code, 200)
        self.assertIn("recurrence", ov)
        self.assertEqual(ov["recurrence"]["summary"]["completed_tickets"], 1)

        code, rec = self.call("GET", "/api/gardener/recurrence?repo=app&window_days=14")
        self.assertEqual(code, 200)
        self.assertEqual(rec["window_days"], 14)
        self.assertEqual(rec["summary"]["completed_tickets"], 1)
        self.assertEqual(rec["tickets"][0]["ticket_key"], "APP-91")
        self.assertEqual(rec["tickets"][0]["before_findings"], 1)
        self.assertEqual(rec["tickets"][0]["after_findings"], 0)

        self.assertEqual(self.call("GET", "/api/gardener/recurrence?repo=missing")[0], 404)
        self.assertEqual(self.call("GET", "/api/gardener/recurrence?window_days=0")[0], 400)

    def test_force_run_endpoint_and_auto_ticket_recurrence_api(self):
        # Seed an open gardener ticket + existing pending proposal
        self.con.execute(
            """INSERT INTO tickets(gid, key, name, url, tags, completed, assigned, stage, repo_override, skip)
               VALUES('gh:org/app#300', 'APP-300', '[gardener][app] open blocker',
                      'https://github.com/org/app/issues/300', '["tp","gardener"]', 0, 1, 'in_progress', 'app', 0)"""
        )
        self.con.commit()
        gardener.create_proposal(
            self.con,
            "app",
            title="[gardener][app] existing pending",
            body="pending body",
            force=True,
            now_dt=NOW,
        )

        # POST /api/gardener/run with force=False -> 409
        code_no_force, _ = self.call("POST", "/api/gardener/run", {"repo": "app", "force": False})
        self.assertEqual(code_no_force, 409)

        # POST /api/gardener/run with force=True -> 200 and passes run_id + force to runner.launch
        log_path = self.tmp / "force-api.log"
        with mock.patch.object(runner, "launch", return_value="404 " + str(log_path)) as launch_mock, \
                mock.patch.object(runner, "log_path", return_value=log_path), \
                mock.patch.object(runner, "agent_state", return_value=(True, None)):
            code_force, res_force = self.call("POST", "/api/gardener/run", {"repo": "app", "force": True})
            self.assertEqual(code_force, 200)
            run_id = res_force["run"]["id"]
            self.assertEqual(launch_mock.call_args.kwargs["gardener_run_id"], run_id)
            self.assertTrue(launch_mock.call_args.kwargs["gardener_force"])

        # Proposal registered using injected env vars links to run_id and bypasses open work/pending conflict
        with mock.patch.dict(os.environ, {"TP_GARDENER_RUN_ID": str(run_id), "TP_GARDENER_FORCE": "1"}):
            prop = gardener.create_proposal(
                self.con,
                "app",
                title="[gardener][app] forced from api run",
                body="forced body",
                category="boundary",
                now_dt=NOW,
            )
            self.assertEqual(prop["run_id"], run_id)

        # Completed auto_ticket appears in GET /api/gardener/recurrence with proposal_id=None
        done_at = NOW - timedelta(days=3)
        fid = self._seed_finding("api", 310, category="security")
        self.con.execute(
            "UPDATE review_findings SET created_at=? WHERE id=?",
            ((done_at - timedelta(days=1)).isoformat(timespec="seconds"), fid),
        )
        review_findings.update_findings_status(self.con, [fid], "encoded", encoded_by="API-310")
        self.con.execute(
            """INSERT INTO tickets(gid, key, name, url, completed, stage, done_at, skip)
               VALUES('gh:org/api#310', 'API-310', '[gardener][api] guard auth header',
                      'https://github.com/org/api/issues/310', 1, 'done', ?, 0)""",
            (done_at.isoformat(timespec="seconds"),),
        )
        gardener.record_run(
            self.con,
            "api",
            tickets=["API-310"],
            status="created",
            note="auto ticket",
            now_dt=done_at - timedelta(hours=6),
        )
        self.con.commit()

        code_rec, rec = self.call("GET", "/api/gardener/recurrence?repo=api&window_days=30")
        self.assertEqual(code_rec, 200)
        self.assertEqual(rec["summary"]["completed_tickets"], 1)
        self.assertIsNone(rec["tickets"][0]["proposal_id"])
        self.assertEqual(rec["tickets"][0]["ticket_key"], "API-310")
        self.assertEqual(rec["tickets"][0]["category"], "security")
        self.assertEqual(rec["tickets"][0]["before_findings"], 1)
        self.assertEqual(rec["tickets"][0]["after_findings"], 0)


if __name__ == "__main__":
    unittest.main()
