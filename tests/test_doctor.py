"""Tests for `tp doctor` runtime invariant checks, periodic tick alerts, and Design-by-Contract guards."""
from __future__ import annotations

import contextlib
import io
import json
import os
import tempfile
import unittest
from pathlib import Path
from unittest import mock

import _fast_db
from ticket_pilot import cli, config as G, contracts, doctor, domain, precheck, runtime, tick, worktrees
from ticket_pilot.storage import config_io, connection, db as storage_db, records


class DoctorAndContractsTest(unittest.TestCase):
    def setUp(self):
        self.addCleanup(mock.patch.stopall)
        self.tmp = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        self.db_path = _fast_db.seed_empty_db(self.tmp / "tp.db")
        self.repo_dir = self.tmp / "repo-app"
        self.repo_dir.mkdir()
        mock.patch.dict(os.environ, {"TP_MODE": ""}).start()
        mock.patch.object(runtime, "DB_PATH", self.db_path).start()
        mock.patch.object(runtime, "DATA", self.tmp).start()
        mock.patch.object(tick, "DATA", self.tmp).start()
        mock.patch.object(connection, "_main_connections", {}).start()
        mock.patch.object(G, "backup_dir", lambda: self.tmp / "backups").start()
        config_io.config_cache_clear()
        self.addCleanup(config_io.config_cache_clear)
        self.con = storage_db.db()
        self.addCleanup(connection.close_db, self.con)

        doc = config_io.effective_config({
            "project_map": {
                "repos": {"app": {"path": str(self.repo_dir), "github": "org/app"}},
                "projects": [{"id": "demo", "name": "Demo", "source": "github", "repos": [{"repo": "app", "role": "main", "default": True}]}],
            },
        })
        G.save(self.con, doc, actor="test")

    def _seed_ticket(
        self,
        gid: str,
        key: str,
        *,
        stage: str = "queued",
        completed: int = 0,
        done_at: str | None = None,
        repo_override: str | None = "app",
    ) -> None:
        self.con.execute(
            """INSERT INTO tickets(gid, key, name, url, project_gid, has_tag, completed, assigned, stage, repo_override, done_at, first_seen)
               VALUES(?, ?, ?, ?, NULL, 1, ?, 1, ?, ?, ?, ?)""",
            (gid, key, key, f"https://github.com/org/app/issues/{key}", completed, stage, repo_override, done_at, records.now()),
        )

    def test_clean_db_passes_and_cli_exits_zero(self):
        self._seed_ticket("gh:org/app#1", "APP-1", stage="queued", completed=0, done_at=None)
        self.con.commit()

        with contextlib.redirect_stdout(io.StringIO()) as out, self.assertRaises(SystemExit) as ex:
            cli.main(["doctor", "--json", "--no-worktrees"])
        self.assertEqual(ex.exception.code, 0)
        payload = json.loads(out.getvalue())
        self.assertTrue(payload["ok"])
        self.assertEqual(payload["findings"], [])
        self.assertEqual(payload["summary"]["errors"], 0)

    def test_detects_done_prod_completed_and_done_at_invariants(self):
        # 1) stage='done' with completed=0 and no prod_at/release_id -> error
        self._seed_ticket("gh:org/app#1", "APP-1", stage="done", completed=0, done_at="2026-12-09T00:00:00+00:00")
        # 2) completed=1 yet stage='merged' with stale done_at -> prod_or_completed_not_done + done_at_mismatch + stage_drift
        self._seed_ticket("gh:org/app#2", "APP-2", stage="merged", completed=1, done_at="2026-12-09T00:00:00+00:00")
        # 3) prod_at set on merged PR yet stage='merged' and completed=0 -> error
        self._seed_ticket("gh:org/app#3", "APP-3", stage="merged", completed=0, done_at=None)
        rid3 = self.con.execute(
            "INSERT INTO runs(ticket_gid, repo, state, origin) VALUES('gh:org/app#3', 'app', 'finished', 'dispatch')"
        ).lastrowid
        self.con.execute(
            "INSERT INTO prs(url, run_id, ticket_gid, repo, number, state, prod_at) VALUES('https://github.com/org/app/pull/3', ?, 'gh:org/app#3', 'app', 3, 'MERGED', '2026-12-09T01:00:00+00:00')",
            (rid3,),
        )
        self.con.commit()

        rep = doctor.check_all(self.con, check_worktrees=False)
        self.assertFalse(rep.ok)
        by_ticket = {(f.code, f.ticket_gid): f for f in rep.findings}
        self.assertIn(("done_without_prod_or_completed", "gh:org/app#1"), by_ticket)
        self.assertIn(("prod_or_completed_not_done", "gh:org/app#2"), by_ticket)
        self.assertIn(("prod_or_completed_not_done", "gh:org/app#3"), by_ticket)
        self.assertIn(("done_at_mismatch", "gh:org/app#2"), by_ticket)
        self.assertIn(("stage_drift", "gh:org/app#2"), by_ticket)

    def test_detects_duplicate_active_runs_worktree_and_pr_mismatches(self):
        wt_ok = (self.tmp / "wt-ok").resolve()
        wt_ok.mkdir()
        wt_abandoned = (self.tmp / "wt-abandoned").resolve()
        wt_abandoned.mkdir()
        wt_orphan = (self.tmp / "wt-orphan").resolve()
        wt_orphan.mkdir()

        self._seed_ticket("gh:org/app#10", "APP-10", stage="in_progress")
        self._seed_ticket("gh:org/app#12", "APP-12", stage="skipped", repo_override="app")
        # Dropped/abandoned run awaiting cleanup should NOT trigger orphan_worktree
        self.con.execute(
            "INSERT INTO runs(ticket_gid, repo, worktree_path, branch, state, origin, removed_at) VALUES('gh:org/app#12', 'app', ?, 'tp/app-12', 'abandoned', 'dispatch', NULL)",
            (str(wt_abandoned),),
        )
        # Two active runs on APP-10: one missing worktree, one with branch mismatch + merged PR while still active
        r1 = self.con.execute(
            "INSERT INTO runs(ticket_gid, repo, worktree_path, branch, state, origin) VALUES('gh:org/app#10', 'app', ?, 'tp/app-10', 'active', 'dispatch')",
            (str(self.tmp / "missing-wt"),),
        ).lastrowid
        r2 = self.con.execute(
            "INSERT INTO runs(ticket_gid, repo, worktree_path, branch, state, origin) VALUES('gh:org/app#10', 'app', ?, 'tp/app-10', 'active', 'dispatch')",
            (str(wt_ok),),
        ).lastrowid
        self.con.execute(
            "INSERT INTO prs(url, run_id, ticket_gid, repo, github, number, state, head_sha) "
            "VALUES('https://github.com/org/app/pull/10', ?, 'gh:org/app#10', 'app', 'org/app', 10, 'MERGED', ?)",
            (r2, "a" * 40),
        )
        # Duplicate running releases
        self.con.execute("INSERT INTO releases(day, repo, status, mode) VALUES('2026-12-09', 'app', 'running', 'direct')")
        self.con.execute("INSERT INTO releases(day, repo, status, mode) VALUES('2026-12-09', 'app', 'deploying', 'direct')")
        self.con.commit()

        listed_wts = [
            {"repo": "app", "path": str(wt_ok), "branch": "tp/other-branch"},
            {"repo": "app", "path": str(wt_abandoned), "branch": "tp/app-12"},
            {"repo": "app", "path": str(wt_orphan), "branch": "tp/orphan"},
        ]
        rep = doctor.check_all(
            self.con,
            check_worktrees=True,
            check_prs=False,
            worktree_lister=lambda _repos: listed_wts,
        )
        codes = {f.code for f in rep.findings}
        self.assertIn("duplicate_active_runs", codes)
        self.assertIn("db_worktree_missing", codes)
        self.assertIn("db_worktree_branch_mismatch", codes)
        orphan_paths = [f.details.get("worktree_path") for f in rep.findings if f.code == "orphan_worktree"]
        self.assertEqual(orphan_paths, [str(wt_orphan)])
        self.assertIn("db_pr_run_state_mismatch", codes)
        self.assertIn("release_active_duplicate", codes)
        self.assertGreaterEqual(r1, 1)

        # Also check GitHub PR mismatch detection
        self.con.execute(
            "INSERT INTO prs(url, run_id, ticket_gid, repo, github, number, state, head_sha) "
            "VALUES('https://github.com/org/app/pull/11', ?, 'gh:org/app#10', 'app', 'org/app', 11, 'OPEN', ?)",
            (r2, "b" * 40),
        )
        self.con.commit()
        rep_gh = doctor.check_all(
            self.con,
            check_worktrees=False,
            check_prs=True,
            pr_fetcher=lambda _gh, num: {"state": "CLOSED", "headRefOid": "b" * 40} if num == 11 else None,
        )
        self.assertTrue(any(f.code == "db_pr_github_mismatch" and f.severity == "error" for f in rep_gh.findings))

    def test_periodic_check_throttling_notifications_recovery_and_tick_integration(self):
        self._seed_ticket("gh:org/app#20", "APP-20", stage="done", completed=0, done_at="2026-12-09T00:00:00+00:00")
        self.con.commit()

        first = doctor.periodic_check(self.con, now_ts=1000.0, check_worktrees=False)
        self.assertIsNotNone(first)
        self.assertFalse(first.ok)
        self.con.commit()

        alerts = self.con.execute("SELECT kind, priority, read_at FROM notifications WHERE kind='doctor_alert'").fetchall()
        self.assertEqual(len(alerts), 1)
        self.assertEqual(alerts[0]["priority"], "urgent")
        self.assertIsNone(alerts[0]["read_at"])

        # Within interval -> throttled (returns None, no duplicate notification)
        throttled = doctor.periodic_check(self.con, now_ts=1100.0, check_worktrees=False)
        self.assertIsNone(throttled)
        self.assertEqual(self.con.execute("SELECT COUNT(*) FROM notifications WHERE kind='doctor_alert'").fetchone()[0], 1)

        # After interval with same error -> fingerprint dedup avoids duplicate alert
        again = doctor.periodic_check(self.con, now_ts=1500.0, check_worktrees=False)
        self.assertIsNotNone(again)
        self.con.commit()
        self.assertEqual(self.con.execute("SELECT COUNT(*) FROM notifications WHERE kind='doctor_alert'").fetchone()[0], 1)

        # Fix invariant -> recovery marks unread alert read & logs doctor_recovered
        self.con.execute("UPDATE tickets SET completed=1 WHERE gid='gh:org/app#20'")
        self.con.commit()
        recovered = doctor.periodic_check(self.con, now_ts=2000.0, check_worktrees=False)
        self.assertIsNotNone(recovered)
        self.assertTrue(recovered.ok)
        self.con.commit()
        self.assertIsNotNone(self.con.execute("SELECT read_at FROM notifications WHERE kind='doctor_alert'").fetchone()["read_at"])
        self.assertEqual(self.con.execute("SELECT COUNT(*) FROM events WHERE kind='doctor_recovered'").fetchone()[0], 1)

        # CLI --strict returns exit 1 on warning-only finding, 0 when clean
        self.con.execute("UPDATE tickets SET stage='open' WHERE gid='gh:org/app#20'")
        self.con.commit()
        with contextlib.redirect_stdout(io.StringIO()), self.assertRaises(SystemExit) as ex_warn:
            cli.main(["doctor", "--no-worktrees", "--strict"])
        self.assertEqual(ex_warn.exception.code, 1)

        # Verify tick.run_tick() invokes doctor periodic check
        with mock.patch.object(tick, "start_maintenance"), \
                mock.patch.object(tick.notion_stages, "start_worker"), \
                mock.patch.object(precheck, "run", return_value=(1, "")), \
                mock.patch.object(tick.doctor, "periodic_check") as pcheck, \
                contextlib.redirect_stdout(io.StringIO()):
            tick.run_tick()
        pcheck.assert_called_once()

    def test_design_by_contract_guards(self):
        self._seed_ticket("gh:org/app#30", "APP-30", stage="queued")
        self.con.commit()
        wt = {"path": str(self.tmp / "wt-30"), "displayName": "app-30", "branch": "tp/app-30", "workspaceStatus": "in-progress"}
        rid = worktrees.insert_run(self.con, {"gid": "gh:org/app#30"}, {"repo": "app"}, wt, None, domain.RunOrigin.DISPATCH)
        self.assertGreater(rid, 0)

        # Duplicate active run violates insert_run precondition
        with self.assertRaises(contracts.ContractViolation):
            worktrees.insert_run(self.con, {"gid": "gh:org/app#30"}, {"repo": "app"}, wt, None, domain.RunOrigin.DISPATCH)

        # ws_set contract forbids block_reason when status != todo
        with self.assertRaises(contracts.ContractViolation):
            contracts.check_ws_set_contract("in-review", "ready", domain.BlockReason.BLOCKED)

        # restage contract catches done_at mismatch
        with self.assertRaises(contracts.ContractViolation):
            contracts.check_stage_post("gh:org/app#30", domain.Stage.DONE, None, completed=1)

        # drop contract requires droppable stage & existing run
        with self.assertRaises(contracts.ContractViolation):
            contracts.check_drop_pre("done", {"id": rid})
        with self.assertRaises(contracts.ContractViolation):
            contracts.check_drop_pre("in_progress", None)

        # release transition contract rejects terminal -> active transition
        contracts.check_release_transition("requested", "running")
        with self.assertRaises(contracts.ContractViolation):
            contracts.check_release_transition("done", "running")

        # prod_at contract rejects OPEN PR
        contracts.check_prod_mark_pre("MERGED")
        with self.assertRaises(contracts.ContractViolation):
            contracts.check_prod_mark_pre("OPEN")


if __name__ == "__main__":
    unittest.main()
