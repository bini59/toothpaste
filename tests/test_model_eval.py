"""Tests for golden-set multi-model benchmark runner, storage, CLI, and HTTP API (TOOTHPASTE-572)."""
from __future__ import annotations

import contextlib
import http.client
import io
import json
import os
import tempfile
import threading
import unittest
from http.server import ThreadingHTTPServer
from pathlib import Path
from unittest import mock

import _fast_db
from ticket_pilot import cli, config_schema, model_eval as ME, runtime, server as S
from ticket_pilot.storage import config_io, connection, db as storage_db


class ModelEvalGoldenSetTest(unittest.TestCase):
    def test_suites_assigned_and_review_balanced(self):
        suites = {s["id"]: s for s in ME.list_suites()}
        self.assertEqual(set(suites), {"review", "work_brief", "gardener"})
        rev = suites["review"]
        self.assertEqual(rev["verdict_counts"].get("changes"), 4)
        self.assertEqual(rev["verdict_counts"].get("approve"), 4)
        self.assertEqual(rev["case_count"], 8)
        self.assertGreaterEqual(suites["work_brief"]["case_count"], 5)
        self.assertGreaterEqual(suites["gardener"]["case_count"], 4)

    def test_normalize_candidates_and_validation(self):
        cands = ME.normalize_candidates([
            {"tool": "claude", "model": "opus", "effort": "high", "ultracode": True},
            {"tool": "claude", "model": "opus", "effort": "high", "ultracode": True},
            {"tool": "codex", "model": "gpt-5.4", "effort": "medium", "ultracode": True},
        ])
        self.assertEqual(len(cands), 2)
        self.assertEqual(cands[0]["key"], "claude:opus:high:ultracode")
        self.assertTrue(cands[0]["ultracode"])
        self.assertEqual(cands[1]["key"], "codex:gpt-5.4:medium")
        self.assertFalse(cands[1]["ultracode"])

        with self.assertRaises(ME.ModelEvalError):
            ME.normalize_candidates([])
        with self.assertRaises(ME.ModelEvalError):
            ME.normalize_candidates([{"tool": "unknown"}])
        with self.assertRaises(ME.ModelEvalError):
            ME.normalize_candidates([{"tool": "claude", "effort": "ultra"}])
        with self.assertRaises(ME.ModelEvalError):
            ME.normalize_candidates([{"tool": "claude", "model": "--dangerously-skip-permissions"}])
        with self.assertRaises(ME.ModelEvalError):
            ME.normalize_candidates([{"tool": "codex", "model": "bad:model"}])
        with self.assertRaises(ME.ModelEvalError):
            ME.normalize_suites(["nonexistent"])


class ModelEvalParsersTest(unittest.TestCase):
    def test_parse_claude_output_json_and_usage(self):
        stdout = json.dumps({
            "type": "result",
            "result": "## Verdict\n`approve`",
            "usage": {
                "input_tokens": 120,
                "cache_read_input_tokens": 400,
                "cache_creation_input_tokens": 80,
                "output_tokens": 50,
            },
        })
        res = ME._parse_claude_output(stdout)
        self.assertEqual(res.output_text, "## Verdict\n`approve`")
        self.assertEqual((res.input_tokens, res.cache_read_tokens, res.cache_write_tokens, res.output_tokens), (120, 400, 80, 50))
        self.assertIsNone(res.error)

    def test_parse_codex_jsonl_and_last_file(self):
        with tempfile.TemporaryDirectory() as tmp:
            last = Path(tmp) / "last.txt"
            last.write_text("## Verdict\n`changes`", encoding="utf-8")
            stdout = "\n".join([
                json.dumps({"type": "item.completed", "item": {"type": "agent_message", "text": "fallback"}}),
                json.dumps({
                    "type": "turn.completed",
                    "usage": {"input_tokens": 300, "cached_input_tokens": 100, "output_tokens": 40},
                }),
            ])
            res = ME._parse_codex_jsonl(stdout, last)
            self.assertEqual(res.output_text, "## Verdict\n`changes`")
            self.assertEqual((res.input_tokens, res.cache_read_tokens, res.cache_write_tokens, res.output_tokens), (200, 100, 0, 40))

    def test_parse_agy_jsonl_success_and_error(self):
        ok_stdout = json.dumps({
            "event": "result",
            "result": {
                "status": "SUCCESS",
                "response": "## Verdict\n`approve`",
                "usage": {"input_tokens": 50, "cache_read_tokens": 10, "output_tokens": 25},
            },
        })
        res = ME._parse_agy_jsonl(ok_stdout)
        self.assertEqual(res.output_text, "## Verdict\n`approve`")
        self.assertEqual(res.input_tokens, 50)
        self.assertEqual(res.output_tokens, 25)
        self.assertIsNone(res.error)

        err_stdout = json.dumps({"event": "result", "result": {"status": "ERROR", "error": "boom"}})
        err_res = ME._parse_agy_jsonl(err_stdout)
        self.assertEqual(err_res.error, "boom")

    def test_subprocess_large_stdin_does_not_deadlock(self):
        import sys

        large_payload = "x" * 100_000
        cmd = [sys.executable, "-c", "import sys, time; time.sleep(0.3); sys.stdout.write(str(len(sys.stdin.read())))"]
        rc, stdout, _stderr, _dur, err = ME._run_subprocess_with_cancel(
            cmd,
            stdin_text=large_payload,
            env=dict(os.environ),
            cwd=tempfile.gettempdir(),
            timeout_s=10,
        )
        self.assertIsNone(err)
        self.assertEqual(rc, 0)
        self.assertEqual(stdout, "100000")

    def test_efficiency_radar_ignores_errored_candidates(self):
        candidates = [
            {"key": "broken:cli:default", "tool": "codex", "model": "cli", "effort": "", "ultracode": False},
            {"key": "healthy:opus:high", "tool": "claude", "model": "opus", "effort": "high", "ultracode": False},
        ]
        results = [
            {
                "candidate_key": "broken:cli:default",
                "passed": False,
                "verdict": None,
                "expected_verdict": "approve",
                "format_ok": False,
                "new_tokens": None,
                "input_tokens": None,
                "cache_read_tokens": None,
                "cache_write_tokens": None,
                "output_tokens": None,
                "duration_s": 0.001,
                "error": "No such file",
            },
            {
                "candidate_key": "healthy:opus:high",
                "passed": True,
                "verdict": "approve",
                "expected_verdict": "approve",
                "format_ok": True,
                "new_tokens": 200,
                "input_tokens": 100,
                "cache_read_tokens": 0,
                "cache_write_tokens": 0,
                "output_tokens": 100,
                "duration_s": 2.0,
                "error": None,
            },
        ]
        by_key = {s["key"]: s for s in ME.aggregate_candidates(candidates, results)}
        self.assertIsNone(by_key["broken:cli:default"]["avg_duration_s"])
        self.assertIsNone(by_key["broken:cli:default"]["fp_rate"])
        self.assertEqual(by_key["broken:cli:default"]["score"], 0.0)
        self.assertEqual(
            by_key["broken:cli:default"]["radar"],
            {"accuracy": 0.0, "recall": 0.0, "specificity": 0.0, "format": 0.0, "efficiency": 0.0},
        )
        self.assertEqual(by_key["healthy:opus:high"]["radar"]["efficiency"], 100.0)

    def test_aggregate_excludes_errored_approve_from_fp_rate_and_handles_all_error(self):
        candidates = [
            {"key": "all-err", "tool": "codex", "model": "gpt-5.4", "effort": "high", "ultracode": False},
            {"key": "partial-err", "tool": "codex", "model": "gpt-5.4", "effort": "medium", "ultracode": False},
            {"key": "approve-all-err", "tool": "claude", "model": "opus", "effort": "high", "ultracode": False},
            {"key": "non-review-ok", "tool": "claude", "model": "sonnet", "effort": "", "ultracode": False},
        ]
        results = [
            # All cases errored -> no fake specificity / efficiency / score
            {
                "candidate_key": "all-err", "passed": False, "verdict": None, "expected_verdict": "approve",
                "format_ok": False, "new_tokens": None, "duration_s": 0.05, "error": "boom",
            },
            {
                "candidate_key": "all-err", "passed": False, "verdict": None, "expected_verdict": "changes",
                "format_ok": False, "new_tokens": None, "duration_s": 0.05, "error": "boom",
            },
            # 1 approve errored + 1 approve false-positive -> fp_rate must be 1/1 = 1.0, not 1/2 = 0.5
            {
                "candidate_key": "partial-err", "passed": False, "verdict": None, "expected_verdict": "approve",
                "format_ok": False, "new_tokens": None, "duration_s": 0.1, "error": "timeout",
            },
            {
                "candidate_key": "partial-err", "passed": False, "verdict": "changes", "expected_verdict": "approve",
                "format_ok": True, "new_tokens": 100, "duration_s": 1.0, "error": None,
            },
            # changes pass, all approve errored -> fp_rate None, specificity 0.0, score = 0.45*0.5+0.25*1+0.20*0+0.10*1 = 57.5
            {
                "candidate_key": "approve-all-err", "passed": True, "verdict": "changes", "expected_verdict": "changes",
                "format_ok": True, "new_tokens": 100, "duration_s": 1.0, "error": None,
            },
            {
                "candidate_key": "approve-all-err", "passed": False, "verdict": None, "expected_verdict": "approve",
                "format_ok": False, "new_tokens": None, "duration_s": 0.1, "error": "boom",
            },
            # non-review suite: no approve rows -> fallback specificity = accuracy = 100%
            {
                "candidate_key": "non-review-ok", "passed": True, "verdict": None, "expected_verdict": None,
                "format_ok": True, "new_tokens": 100, "duration_s": 1.0, "error": None,
            },
        ]
        by_key = {s["key"]: s for s in ME.aggregate_candidates(candidates, results)}

        all_err = by_key["all-err"]
        self.assertIsNone(all_err["fp_rate"])
        self.assertEqual(all_err["score"], 0.0)
        self.assertEqual(
            all_err["radar"],
            {"accuracy": 0.0, "recall": 0.0, "specificity": 0.0, "format": 0.0, "efficiency": 0.0},
        )

        partial = by_key["partial-err"]
        self.assertEqual(partial["fp_rate"], 1.0)
        self.assertEqual(partial["radar"]["specificity"], 0.0)

        app_err = by_key["approve-all-err"]
        self.assertIsNone(app_err["fp_rate"])
        self.assertEqual(app_err["radar"]["specificity"], 0.0)
        self.assertEqual(app_err["score"], 57.5)

        non_rev = by_key["non-review-ok"]
        self.assertIsNone(non_rev["fp_rate"])
        self.assertEqual(non_rev["score"], 100.0)
        self.assertEqual(non_rev["radar"]["specificity"], 100.0)

    def test_invoke_candidate_builds_expected_cli_commands(self):
        captured: list[tuple[list[str], str, str]] = []

        def fake_subproc(cmd, *, stdin_text, env, cwd, timeout_s, stop_check=None):
            captured.append((list(cmd), stdin_text, cwd))
            if cmd[0] == "codex":
                out_idx = cmd.index("-o") + 1
                Path(cmd[out_idx]).write_text("## Verdict\n`approve`", encoding="utf-8")
                return 0, "", "", 0.2, None
            if cmd[0] == "claude":
                return 0, json.dumps({"type": "result", "result": "ok", "usage": {}}), "", 0.2, None
            return 0, json.dumps({"event": "result", "result": {"status": "SUCCESS", "response": "ok"}}), "", 0.2, None

        with (
            mock.patch.object(ME, "_run_subprocess_with_cancel", side_effect=fake_subproc),
            mock.patch.object(ME.antigravity, "credentials", return_value=(None, False)),
        ):
            codex_res = ME.invoke_candidate(
                {"tool": "codex", "model": "gpt-5.4", "effort": "high", "ultracode": False},
                "hello codex",
            )
            claude_res = ME.invoke_candidate(
                {"tool": "claude", "model": "opus", "effort": "medium", "ultracode": True},
                "hello claude",
            )
            agy_res = ME.invoke_candidate(
                {"tool": "agy", "model": "gemini-2.5-pro", "effort": "high", "ultracode": False},
                "hello agy",
            )

        self.assertIsNone(codex_res.error)
        self.assertIsNone(claude_res.error)
        self.assertIsNone(agy_res.error)

        codex_cmd, codex_stdin, _ = captured[0]
        self.assertEqual(codex_cmd[:2], ["codex", "exec"])
        self.assertIn("--skip-git-repo-check", codex_cmd)
        self.assertIn("--json", codex_cmd)
        self.assertIn("--dangerously-bypass-hook-trust", codex_cmd)
        self.assertEqual(codex_cmd[codex_cmd.index("--sandbox") + 1], "read-only")
        self.assertEqual(codex_cmd[codex_cmd.index("-m") + 1], "gpt-5.4")
        self.assertEqual(codex_cmd[codex_cmd.index("-c") + 1], 'model_reasoning_effort="high"')
        self.assertEqual(codex_cmd[-1], "-")
        self.assertEqual(codex_stdin, "hello codex")

        claude_cmd, claude_stdin, _ = captured[1]
        self.assertEqual(claude_cmd[:2], ["claude", "-p"])
        self.assertIn("--no-session-persistence", claude_cmd)
        self.assertEqual(claude_cmd[claude_cmd.index("--model") + 1], "opus")
        self.assertEqual(claude_cmd[claude_cmd.index("--effort") + 1], "medium")
        self.assertEqual(json.loads(claude_cmd[claude_cmd.index("--settings") + 1]), {"ultracode": True})
        self.assertEqual(claude_stdin, "hello claude")

        agy_cmd, agy_stdin, _ = captured[2]
        self.assertEqual(agy_cmd[0], "agy")
        self.assertIn("--disable-slash-commands", agy_cmd)
        self.assertEqual(agy_cmd[agy_cmd.index("--model") + 1], "gemini-2.5-pro")
        self.assertEqual(agy_cmd[agy_cmd.index("--effort") + 1], "high")
        self.assertEqual(json.loads(agy_stdin)["message"]["content"], "hello agy")


class ModelEvalRunnerAndDBTest(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        self.db_path = self.tmp / "tp.db"
        _fast_db.seed_empty_db(self.db_path)
        self.enterContext(mock.patch.object(runtime, "DB_PATH", self.db_path))
        self.enterContext(mock.patch.object(connection, "_main_connections", {}))
        config_io.config_cache_clear()
        self.addCleanup(config_io.config_cache_clear)
        self.con = storage_db.db()
        self.addCleanup(connection.close_db, self.con)

    def test_multi_model_run_and_metrics_aggregation(self):
        candidates = [
            {"tool": "claude", "model": "opus", "effort": "high"},
            {"tool": "codex", "model": "gpt-5.4", "effort": "low"},
        ]
        run = ME.create_run(self.con, suites=["review"], candidates=candidates, created_by="tester")
        self.assertEqual(run["status"], "running")
        self.assertEqual(run["total_tasks"], 16)

        def fake_runner(cand, case, _rendered, _payload):
            if cand["tool"] == "claude":
                return ME.EvalAdapterResult(
                    output_text=str(case["reference_output"]),
                    input_tokens=100,
                    cache_read_tokens=500,
                    cache_write_tokens=50,
                    output_tokens=50,
                    duration_s=2.0,
                )
            # codex candidate: catches bugs poorly (always outputs changes with broken format on approve)
            exp = (case.get("rubric") or {}).get("verdict")
            if exp == "approve":
                # False positive + missing ```findings block
                return ME.EvalAdapterResult(
                    output_text="## What it does\nx\n\n## Findings\nbad\n\n## Tests\nok\n\n## Verdict\n`changes`",
                    input_tokens=300,
                    cache_read_tokens=0,
                    cache_write_tokens=100,
                    output_tokens=100,
                    duration_s=4.0,
                )
            return ME.EvalAdapterResult(
                output_text=str(case["reference_output"]),
                input_tokens=300,
                cache_read_tokens=0,
                cache_write_tokens=100,
                output_tokens=100,
                duration_s=4.0,
            )

        detail = ME.run_benchmark(self.con, run["id"], runner_fn=fake_runner)
        self.assertEqual(detail["run"]["status"], "done")
        self.assertEqual(detail["run"]["completed_tasks"], 16)

        by_key = {s["key"]: s for s in detail["summary"]}
        good = by_key["claude:opus:high"]
        self.assertEqual(good["accuracy"], 1.0)
        self.assertEqual(good["recall"], 1.0)
        self.assertEqual(good["fp_rate"], 0.0)
        self.assertEqual(good["format_ok_rate"], 1.0)
        self.assertEqual(good["score"], 100.0)
        self.assertEqual(good["avg_tokens"], 200.0)  # 100 + 50 + 50 (cache_read excluded)
        self.assertEqual(good["avg_duration_s"], 2.0)
        self.assertEqual(good["radar"]["accuracy"], 100.0)
        self.assertEqual(good["radar"]["efficiency"], 100.0)

        noisy = by_key["codex:gpt-5.4:low"]
        self.assertEqual(noisy["accuracy"], 0.5)
        self.assertEqual(noisy["recall"], 1.0)
        self.assertEqual(noisy["fp_rate"], 1.0)
        self.assertEqual(noisy["format_ok_rate"], 0.5)
        self.assertLess(noisy["score"], good["score"])
        self.assertEqual(noisy["avg_tokens"], 500.0)  # 300 + 100 + 100
        self.assertEqual(noisy["radar"]["specificity"], 0.0)
        self.assertLess(noisy["radar"]["efficiency"], 100.0)

        table = ME.format_summary_table(detail)
        self.assertIn("claude:opus:high", table)
        self.assertIn("codex:gpt-5.4:low", table)

    def test_stop_run_interrupts_benchmark_cleanly(self):
        run = ME.create_run(
            self.con,
            suites=["review"],
            candidates=[{"tool": "claude", "model": "sonnet"}],
            created_by="tester",
        )
        calls = 0

        def stopping_runner(_cand, case, _rendered, _payload):
            nonlocal calls
            calls += 1
            if calls == 2:
                ME.stop_run(self.con, run["id"])
            return ME.EvalAdapterResult(output_text=str(case["reference_output"]), duration_s=0.1)

        detail = ME.run_benchmark(self.con, run["id"], runner_fn=stopping_runner)
        self.assertEqual(detail["run"]["status"], "stopped")
        self.assertEqual(detail["run"]["completed_tasks"], 1)
        self.assertIsNotNone(detail["run"]["finished_at"])

    def test_finalize_stale_dead_worker_pid(self):
        run = ME.create_run(
            self.con,
            suites=["gardener"],
            candidates=[{"tool": "claude", "model": "haiku"}],
        )
        self.con.execute("UPDATE model_eval_runs SET pid=999999 WHERE id=?", (run["id"],))
        self.con.commit()
        with mock.patch.object(ME, "_pid_alive", return_value=False):
            changed = ME.finalize_stale_runs(self.con)
        self.assertEqual(changed, 1)
        detail = ME.get_run_detail(self.con, run["id"])
        self.assertEqual(detail["run"]["status"], "failed")

    def test_extract_review_cases_from_db(self):
        self.con.execute(
            "INSERT INTO prs(url, repo, title, state) VALUES('https://github.com/o/r/pull/1', 'app', 'Fix migration', 'OPEN')"
        )
        cur = self.con.execute(
            """INSERT INTO reviews(pr_url, head_sha, verdict, summary, body, created_at)
               VALUES('https://github.com/o/r/pull/1', 'abcdef123456', 'changes', 'Drops column', '## What it does\nx\n\n## Verdict\n`changes`', '2026-12-01')"""
        )
        rev_id = int(cur.lastrowid or 0)
        self.con.execute(
            """INSERT INTO review_findings(review_id, repo, pr_url, head_sha, category, path, symbol, summary, rule_candidate, status, created_at)
               VALUES(?, 'app', 'https://github.com/o/r/pull/1', 'abcdef123456', 'boundary', 'a.py', 'fn', 'bad bound', '', 'open', '2026-12-01')""",
            (rev_id,),
        )
        self.con.commit()

        drafts = ME.extract_review_cases_from_db(self.con, repo="app", verdict="changes", limit=10)
        self.assertEqual(len(drafts), 1)
        self.assertEqual(drafts[0]["suite"], "review")
        self.assertEqual(drafts[0]["rubric"]["verdict"], "changes")
        self.assertEqual(drafts[0]["rubric"]["expected_finding_categories"], ["boundary"])
        self.assertEqual(drafts[0]["rubric"]["expected_finding_paths"], ["a.py"])
        self.assertIn("```findings", drafts[0]["reference_output"])

    def test_cli_eval_suites_runs_extract(self):
        fake_catalog = {
            "agent_models": {"codex": [{"id": "gpt-5.4", "name": "GPT-5.4"}], "claude": [{"id": "opus", "name": "Opus"}], "agy": []},
            "agy_neon_reason": None,
        }
        with mock.patch.object(config_schema, "agent_models_state", return_value=fake_catalog):
            buf = io.StringIO()
            with contextlib.redirect_stdout(buf):
                cli.main(["eval", "suites", "--json"])
            data = json.loads(buf.getvalue())
            self.assertEqual(len(data["suites"]), 3)
            self.assertIn("candidates", data)

        buf2 = io.StringIO()
        with contextlib.redirect_stdout(buf2):
            cli.main(["eval", "runs", "--json"])
        self.assertEqual(json.loads(buf2.getvalue())["runs"], [])


class ModelEvalHTTPTest(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        self.db_path = self.tmp / "tp.db"
        _fast_db.seed_empty_db(self.db_path)

        self.enterContext(mock.patch.dict(os.environ, {"TP_MODE": "host", "TP_AGENT": ""}))
        self.enterContext(mock.patch.object(runtime, "DB_PATH", self.db_path))
        self.enterContext(mock.patch.object(runtime, "DATA", self.tmp / "data"))
        self.enterContext(mock.patch.object(connection, "_main_connections", {}))
        config_io.config_cache_clear()
        self.addCleanup(config_io.config_cache_clear)

        self.con = storage_db.db()
        self.addCleanup(connection.close_db, self.con)

        self.httpd = ThreadingHTTPServer(("127.0.0.1", 0), S.H)
        self.port = self.httpd.server_port
        self.thread = threading.Thread(target=self.httpd.serve_forever, daemon=True)
        self.thread.start()
        self.addCleanup(self._stop_server)

    def _stop_server(self):
        self.httpd.shutdown()
        self.httpd.server_close()

    def _req(self, method: str, path: str, body: dict | None = None):
        con = http.client.HTTPConnection("127.0.0.1", self.port, timeout=10)
        try:
            headers = {"Origin": f"http://127.0.0.1:{self.port}"}
            payload = None
            if body is not None:
                payload = json.dumps(body).encode("utf-8")
                headers["Content-Type"] = "application/json"
            con.request(method, path, body=payload, headers=headers)
            resp = con.getresponse()
            raw = resp.read().decode("utf-8")
            return resp.status, json.loads(raw) if raw else None
        finally:
            con.close()

    def test_http_endpoints_lifecycle(self):
        fake_catalog = {
            "agent_models": {
                "codex": [{"id": "gpt-5.4", "name": "GPT-5.4", "efforts": ["low", "high"]}],
                "claude": [{"id": "opus", "name": "Opus", "efforts": ["high"]}],
                "agy": [{"id": "gemini-2.5-pro", "name": "Gemini 2.5 Pro", "efforts": ["high"]}],
            },
            "agy_neon_reason": None,
        }
        with mock.patch.object(config_schema, "agent_models_state", return_value=fake_catalog):
            status, payload = self._req("GET", "/api/model-eval/suites")
        self.assertEqual(status, 200)
        self.assertEqual(len(payload["suites"]), 3)
        self.assertEqual(payload["candidates"]["tools"], ["codex", "claude", "agy"])

        # Bad POST body
        status, _ = self._req("POST", "/api/model-eval/run", {"suites": ["bad"], "candidates": []})
        self.assertEqual(status, 400)

        # Start run (spawn mocked)
        with mock.patch.object(ME, "_spawn_worker", return_value=42424):
            status, started = self._req("POST", "/api/model-eval/run", {
                "suites": ["review"],
                "candidates": [{"tool": "claude", "model": "opus", "effort": "high"}],
            })
        self.assertEqual(status, 200)
        self.assertTrue(started["ok"])
        run_id = started["run"]["id"]
        self.assertEqual(started["run"]["status"], "running")
        self.assertEqual(started["run"]["pid"], 42424)

        # List runs
        with mock.patch.object(ME, "_pid_alive", return_value=True):
            status, runs_payload = self._req("GET", "/api/model-eval/runs")
        self.assertEqual(status, 200)
        self.assertEqual(len(runs_payload["runs"]), 1)
        self.assertEqual(runs_payload["runs"][0]["id"], run_id)

        # Get run detail (while running)
        with mock.patch.object(ME, "_pid_alive", return_value=True):
            status, detail = self._req("GET", f"/api/model-eval/run?id={run_id}")
        self.assertEqual(status, 200)
        self.assertEqual(detail["run"]["id"], run_id)
        self.assertEqual(detail["summary"][0]["key"], "claude:opus:high")

        # Unknown / invalid run id
        with mock.patch.object(ME, "_pid_alive", return_value=True):
            status, _ = self._req("GET", "/api/model-eval/run?id=99999")
        self.assertEqual(status, 404)
        status, _ = self._req("GET", "/api/model-eval/run?id=abc")
        self.assertEqual(status, 400)

        # Stop run
        with mock.patch.object(ME, "_pid_alive", return_value=False):
            status, stopped = self._req("POST", "/api/model-eval/stop", {"id": run_id})
        self.assertEqual(status, 200)
        self.assertEqual(stopped["run"]["status"], "stopped")

        status, _ = self._req("POST", "/api/model-eval/stop", {"id": 99999})
        self.assertEqual(status, 404)


if __name__ == "__main__":
    unittest.main()
