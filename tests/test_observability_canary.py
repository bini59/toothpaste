"""Tests for structured correlation observability, stage/tick latency metrics, and canary config rollouts."""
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
from ticket_pilot import cli, config as G, config_trials, metrics, observability, precheck, runtime, staging, tick
from ticket_pilot.storage import config_io, connection, db as storage_db, records


class ObservabilityAndCanaryTest(unittest.TestCase):
    def setUp(self):
        self.addCleanup(mock.patch.stopall)
        self.tmp = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        self.db_path = _fast_db.seed_empty_db(self.tmp / "tp.db")
        self.repo_a = self.tmp / "repo-a"
        self.repo_b = self.tmp / "repo-b"
        self.repo_a.mkdir()
        self.repo_b.mkdir()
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
                "repos": {
                    "alpha": {
                        "path": str(self.repo_a),
                        "github": "org/alpha",
                        "checks": [{"name": "lint", "cmd": "true"}],
                    },
                    "beta": {
                        "path": str(self.repo_b),
                        "github": "org/beta",
                        "checks": [{"name": "lint", "cmd": "true"}],
                    },
                },
                "projects": [
                    {
                        "id": "demo",
                        "name": "Demo",
                        "source": "github",
                        "repos": [
                            {"repo": "alpha", "role": "api", "default": True},
                            {"repo": "beta", "role": "web"},
                        ],
                    }
                ],
            },
        })
        G.save(self.con, doc, actor="test")

    def test_correlation_context_structured_events_and_log_output(self):
        tid = records.new_tick_id()
        self.assertTrue(tid.startswith("tick-"))
        self.assertEqual(records.current_correlation(), {"tick_id": None, "run_id": None, "ticket_gid": None})

        stream = io.StringIO()
        with records.correlation_context(tick_id=tid, ticket_gid="gh:org/alpha#1"):
            with records.correlation_context(run_id=42):
                records.event(
                    self.con,
                    "dispatch",
                    "dispatched alpha",
                    data={"repo": "alpha", "step": "launch"},
                )
                logged = observability.log_structured(
                    "dispatch.started",
                    message="agent started",
                    duration_ms=12.345,
                    data={"repo": "alpha"},
                    stream=stream,
                )
            # Inner run_id restored, outer tick_id & ticket_gid retained
            self.assertEqual(
                records.current_correlation(),
                {"tick_id": tid, "run_id": None, "ticket_gid": "gh:org/alpha#1"},
            )
        self.assertEqual(records.current_correlation(), {"tick_id": None, "run_id": None, "ticket_gid": None})
        self.con.commit()

        self.assertEqual(logged["tick_id"], tid)
        self.assertEqual(logged["run_id"], 42)
        self.assertEqual(logged["duration_ms"], 12.35)
        parsed_line = json.loads(stream.getvalue().strip())
        self.assertEqual(parsed_line["event"], "dispatch.started")

        # Also verify TP_STRUCTURED_LOG_PATH file emission
        log_file = self.tmp / "logs" / "events.jsonl"
        with mock.patch.dict(os.environ, {"TP_STRUCTURED_LOG_PATH": str(log_file)}):
            observability.log_structured("probe", message="ok", tick_id=tid)
        self.assertTrue(log_file.is_file())
        self.assertEqual(json.loads(log_file.read_text(encoding="utf-8").strip())["tick_id"], tid)

        # query_events filters by correlation keys and decodes data_json
        rows = observability.query_events(self.con, tick_id=tid, run_id=42, ticket_gid="gh:org/alpha#1")
        self.assertEqual(len(rows), 1)
        self.assertEqual(rows[0]["kind"], "dispatch")
        self.assertEqual(rows[0]["data"], {"repo": "alpha", "step": "launch"})

    def test_stage_and_tick_latency_metrics_and_report_integration(self):
        self.con.execute(
            """INSERT INTO tickets(gid, key, name, url, project_gid, has_tag, completed, assigned, stage, repo_override, first_seen)
               VALUES('gh:org/alpha#7', 'ALPHA-7', 'Latency', 'https://github.com/org/alpha/issues/7', NULL, 1, 0, 1, 'queued', 'alpha', '2026-12-09T00:00:00+00:00')"""
        )
        rid = self.con.execute(
            "INSERT INTO runs(ticket_gid, repo, ws_status, state, origin) VALUES('gh:org/alpha#7', 'alpha', 'in-progress', 'active', 'dispatch')"
        ).lastrowid
        self.con.commit()

        with records.correlation_context(tick_id="tick-stage-1"):
            staging.restage(self.con, ticket_gid="gh:org/alpha#7")
        self.con.commit()

        stage_rows = observability.query_events(self.con, ticket_gid="gh:org/alpha#7", kind="stage")
        self.assertEqual(len(stage_rows), 1)
        self.assertEqual(stage_rows[0]["tick_id"], "tick-stage-1")
        self.assertEqual(stage_rows[0]["run_id"], rid)
        self.assertEqual(stage_rows[0]["data"]["from_stage"], "queued")
        self.assertEqual(stage_rows[0]["data"]["to_stage"], "in_progress")
        self.assertEqual(stage_rows[0]["data"]["repo"], "alpha")
        self.assertIsInstance(stage_rows[0]["data"]["duration_s"], float)

        # Run tick and verify step latency metrics recorded in meta + surfaced in metrics.report
        log_file = self.tmp / "tick.jsonl"
        with mock.patch.dict(os.environ, {"TP_STRUCTURED_LOG_PATH": str(log_file)}), \
                mock.patch.object(tick, "start_maintenance"), \
                mock.patch.object(tick.notion_stages, "start_worker"), \
                mock.patch.object(precheck, "run", return_value=(1, "")), \
                contextlib.redirect_stdout(io.StringIO()):
            tick.run_tick()

        last_tick = records.meta_get(self.con, "last_tick_metrics")
        self.assertIsNotNone(last_tick)
        self.assertIn("doctor", last_tick["steps_ms"])
        self.assertIn("automations", last_tick["steps_ms"])
        self.assertTrue(log_file.is_file())
        self.assertIn("tick.completed", log_file.read_text(encoding="utf-8"))

        rep = metrics.report(self.con)
        self.assertIn("stage_latency", rep)
        self.assertIn("queued", rep["stage_latency"]["stages"])
        self.assertIn("total", rep["stage_latency"]["tick_steps"])

    def test_config_dry_run_and_canary_rollout_lifecycle(self):
        # 1) plan_check_run dry-run does not insert config_check_runs
        plan = config_trials.plan_check_run("alpha", base_ref_fn=lambda _r: "origin/main")
        self.assertTrue(plan["dry_run"])
        self.assertEqual(plan["ref"], "origin/main")
        self.assertEqual(plan["checks"][0]["name"], "lint")
        self.assertEqual(self.con.execute("SELECT COUNT(*) FROM config_check_runs").fetchone()[0], 0)

        # 2) dry_run_config_change previews diff + active run risk without writing DB
        self.con.execute(
            "INSERT INTO tickets(gid, key, stage) VALUES('gh:org/alpha#9', 'ALPHA-9', 'in_progress')"
        )
        self.con.execute(
            "INSERT INTO runs(ticket_gid, repo, state, origin) VALUES('gh:org/alpha#9', 'alpha', 'active', 'dispatch')"
        )
        self.con.commit()
        cur_beta = config_trials.repo_view(config_trials.current(self.con), "beta")
        dry = config_trials.dry_run_config_change(
            self.con,
            "repo.alpha",
            {**config_trials.repo_view(config_trials.current(self.con), "alpha"), "review": {"max_rework_rounds": 5}},
        )
        self.assertTrue(dry["valid"])
        self.assertTrue(dry["risk_flags"]["active_runs_affected"])
        self.assertEqual(dry["active_runs_by_repo"], {"alpha": 1})
        self.assertEqual(config_trials.repo_view(config_trials.current(self.con), "alpha")["review"], {})

        # 3) start canary rollout (dry_run first, then real) on alpha only
        patch = {"review": {"max_rework_rounds": 5}}
        dry_start = config_trials.start_canary_rollout(
            self.con, "rev-cap-5", patch=patch, canary_repos=["alpha"], dry_run=True
        )
        self.assertTrue(dry_start["dry_run"])
        self.assertEqual(dry_start["remaining_repos"], ["beta"])
        self.assertFalse(config_trials.is_canary_repo(self.con, "rev-cap-5", "alpha"))

        started = config_trials.start_canary_rollout(
            self.con, "rev-cap-5", patch=patch, canary_repos=["alpha"], actor="tester"
        )
        self.assertEqual(started["status"], "canary")
        self.assertTrue(config_trials.is_canary_repo(self.con, "rev-cap-5", "alpha"))
        self.assertFalse(config_trials.is_canary_repo(self.con, "rev-cap-5", "beta"))
        self.assertEqual(config_trials.repo_view(config_trials.current(self.con), "alpha")["review"], {"max_rework_rounds": 5})
        self.assertEqual(config_trials.repo_view(config_trials.current(self.con), "beta")["review"], cur_beta["review"])

        # 4) failed canary check run blocks promote
        self.con.execute(
            "INSERT INTO config_check_runs(repo, ref, status, started_at, finished_at) VALUES('alpha', 'origin/main', 'fail', '2099-01-01T00:00:00+00:00', '2099-01-01T00:01:00+00:00')"
        )
        self.con.commit()
        status_fail = config_trials.canary_status(self.con, "rev-cap-5")
        self.assertFalse(status_fail["health"]["ready_to_promote"])
        with self.assertRaises(G.ConfigError):
            config_trials.promote_canary_rollout(self.con, "rev-cap-5")

        # 5) passing check run unblocks promote -> beta receives patch
        self.con.execute(
            "INSERT INTO config_check_runs(repo, ref, status, started_at, finished_at) VALUES('alpha', 'origin/main', 'pass', '2099-01-01T00:02:00+00:00', '2099-01-01T00:03:00+00:00')"
        )
        self.con.commit()
        promoted = config_trials.promote_canary_rollout(self.con, "rev-cap-5", actor="tester")
        self.assertEqual(promoted["status"], "promoted")
        self.assertEqual(promoted["target_repos"], ["beta"])
        self.assertEqual(config_trials.repo_view(config_trials.current(self.con), "beta")["review"], {"max_rework_rounds": 5})

        # 6) rollback restores both alpha and beta
        rolled = config_trials.rollback_canary_rollout(self.con, "rev-cap-5", actor="tester")
        self.assertEqual(rolled["status"], "rolled_back")
        self.assertEqual(config_trials.repo_view(config_trials.current(self.con), "alpha")["review"], {})
        self.assertEqual(config_trials.repo_view(config_trials.current(self.con), "beta")["review"], {})

        # Deep-merge preserves sibling nested keys on canary patch
        nested_merged = config_trials._deep_merge_dict(
            {"deploy": {"prod": {"branch": "main", "workflow": "deploy.yml"}, "modes": ["direct"]}},
            {"deploy": {"prod": {"branch": "release"}}},
        )
        self.assertEqual(nested_merged["deploy"]["prod"], {"branch": "release", "workflow": "deploy.yml"})
        self.assertEqual(nested_merged["deploy"]["modes"], ["direct"])

        # 7) CLI `tp config canary` end-to-end smoke
        with contextlib.redirect_stdout(io.StringIO()) as out:
            cli.main([
                "config", "canary", "start",
                "--name", "cli-rollout",
                "--repos", "alpha",
                "--patch", '{"review":{"max_rework_rounds":2}}',
            ])
        self.assertEqual(json.loads(out.getvalue())["status"], "canary")
        with contextlib.redirect_stdout(io.StringIO()) as out2:
            cli.main(["config", "canary", "status", "cli-rollout"])
        self.assertEqual(json.loads(out2.getvalue())["canary_repos"], ["alpha"])
        with contextlib.redirect_stdout(io.StringIO()) as out3:
            cli.main(["config", "canary", "rollback", "cli-rollout"])
        self.assertEqual(json.loads(out3.getvalue())["status"], "rolled_back")


if __name__ == "__main__":
    unittest.main()
