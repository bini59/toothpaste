"""Tests for metric_agent_runs model/effort/ultracode tracking, backfill, and live model evaluation API."""

from __future__ import annotations

import http.client
import json
import os
import sqlite3
import subprocess
import tempfile
import threading
import unittest
from contextlib import closing
from datetime import datetime, timezone
from http.server import ThreadingHTTPServer
from pathlib import Path
from unittest import mock

import _fast_db
from ticket_pilot import metrics_usage, milestone_attribution, model_eval_live, runner, runtime, server
from ticket_pilot.storage import connection, schema
from ticket_pilot.storage import db as storage_db
from ticket_pilot.storage import records

UTC = timezone.utc
NOW = datetime(2026, 12, 20, 12, 0, 0, tzinfo=UTC).timestamp()


def _iso(ts: float) -> str:
    return datetime.fromtimestamp(ts, UTC).isoformat()


def _write_log(
    root: Path,
    name: str,
    meta: dict[str, object] | str,
    *,
    exit_code: int = 0,
    exit_mtime: float | None = None,
) -> Path:
    log = root / f"{name}.log"
    log.write_text("", encoding="utf-8")
    meta_path = Path(f"{log}.json")
    if isinstance(meta, str):
        meta_path.write_text(meta, encoding="utf-8")
    else:
        meta_path.write_text(json.dumps(meta), encoding="utf-8")
    exit_path = Path(f"{log}.exit")
    exit_path.write_text(f"{exit_code}\n", encoding="utf-8")
    if exit_mtime is not None:
        os.utime(exit_path, (exit_mtime, exit_mtime))
    return log


class ModelMetaSchemaAndBackfillTest(unittest.TestCase):
    def setUp(self):
        self.con = sqlite3.connect(":memory:")
        self.con.row_factory = sqlite3.Row
        self.con.executescript(schema.SCHEMA)
        storage_db._migrate(self.con)
        self.addCleanup(self.con.close)

    def test_schema_contains_model_meta_columns_and_migrates_legacy_db(self):
        cols = {r[1]: r[2] for r in self.con.execute("PRAGMA table_info(metric_agent_runs)")}
        self.assertEqual(cols["model"], "TEXT")
        self.assertEqual(cols["effort"], "TEXT")
        self.assertEqual(cols["ultracode"], "INTEGER")

        for col in ("model", "effort", "ultracode"):
            self.con.execute(f"ALTER TABLE metric_agent_runs DROP COLUMN {col}")
        self.con.execute(
            "INSERT INTO metric_agent_runs(log,kind,started_at,finished_at,tool,tokens) "
            "VALUES('legacy.log','work',10,20,'codex',500)"
        )
        storage_db._migrate(self.con)
        row = self.con.execute("SELECT * FROM metric_agent_runs WHERE log='legacy.log'").fetchone()
        self.assertEqual((row["tool"], row["tokens"], row["model"], row["effort"], row["ultracode"]), ("codex", 500, None, None, None))

        # Rollback compatibility: legacy INSERT/UPDATE without the new columns still succeeds.
        self.con.execute(
            "INSERT INTO metric_agent_runs(log,kind,started_at,finished_at,tool,tokens) "
            "VALUES('old-writer.log','work',30,40,'claude',600)"
        )
        old_row = self.con.execute("SELECT model, effort, ultracode FROM metric_agent_runs WHERE log='old-writer.log'").fetchone()
        self.assertEqual(tuple(old_row), (None, None, None))

    def test_register_and_backfill_from_log_json(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            with mock.patch.object(metrics_usage, "_now_time", return_value=NOW):
                reg_log = _write_log(
                    root,
                    "registered",
                    {"agent": "claude", "model": "opus", "effort": "high", "ultracode": True, "started": NOW - 600},
                    exit_mtime=NOW - 500,
                )
                bf_ok = _write_log(
                    root,
                    "bf-ok",
                    {"agent": "codex", "model": "gpt-5.4", "effort": "medium", "ultracode": False, "started": NOW - 400},
                    exit_mtime=NOW - 300,
                )
                bf_corrupt = _write_log(root, "bf-corrupt", "{bad json", exit_mtime=NOW - 200)
                bf_missing = root / "bf-missing.log"
                bf_running = _write_log(
                    root,
                    "bf-running",
                    {"agent": "claude", "model": "sonnet", "effort": "low", "ultracode": False, "started": NOW - 100},
                    exit_mtime=NOW - 50,
                )

                metrics_usage.register(self.con, f"123 {reg_log}", "work", "t-reg", track_ws_set=True)
                reg_row = self.con.execute("SELECT model, effort, ultracode, started_at FROM metric_agent_runs WHERE log=?", (str(reg_log),)).fetchone()
                self.assertEqual((reg_row["model"], reg_row["effort"], reg_row["ultracode"], reg_row["started_at"]), ("opus", "high", 1, NOW - 600))

                self.con.executemany(
                    "INSERT INTO metric_agent_runs(log,kind,ticket_gid,started_at,finished_at,tool) VALUES(?,?,?,?,?,?)",
                    [
                        (str(bf_ok), "work", "t1", NOW - 400, NOW - 300, "codex"),
                        (str(bf_corrupt), "work", "t2", NOW - 300, NOW - 200, "claude"),
                        (str(bf_missing), "work", "t3", NOW - 300, NOW - 200, "agy"),
                        (str(bf_running), "work", "t4", NOW - 100, None, "claude"),
                    ],
                )
                records.meta_set(self.con, "metrics_history_discovered", True)
                records.meta_set(self.con, metrics_usage.BACKFILL, NOW)
                records.meta_set(self.con, metrics_usage.AGY_BACKFILL, NOW)
                records.meta_set(self.con, metrics_usage.SUBAGENT_BACKFILL, NOW)

                metrics_usage._backfill_model_meta(self.con)
                rows = {
                    Path(r["log"]).stem: (r["model"], r["effort"], r["ultracode"])
                    for r in self.con.execute("SELECT log, model, effort, ultracode FROM metric_agent_runs")
                }
                self.assertEqual(rows["bf-ok"], ("gpt-5.4", "medium", 0))
                self.assertEqual(rows["bf-corrupt"], (None, None, None))
                self.assertEqual(rows["bf-missing"], (None, None, None))
                self.assertEqual(rows["bf-running"], (None, None, None))
                self.assertIsNotNone(records.meta_get(self.con, metrics_usage.MODEL_META_BACKFILL))

                # Runs only once per DB: a later row added with model IS NULL is not re-scanned.
                late_log = _write_log(
                    root,
                    "late",
                    {"agent": "codex", "model": "gpt-5.5", "effort": "high", "ultracode": False, "started": NOW - 50},
                )
                self.con.execute(
                    "INSERT INTO metric_agent_runs(log,kind,started_at,finished_at,tool) VALUES(?,'work',?,?, 'codex')",
                    (str(late_log), NOW - 50, NOW - 10),
                )
                metrics_usage._backfill_model_meta(self.con)
                late_row = self.con.execute("SELECT model FROM metric_agent_runs WHERE log=?", (str(late_log),)).fetchone()
                self.assertIsNone(late_row["model"])

    def test_collect_fills_model_meta_on_new_and_retry_runs(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            with (
                mock.patch.object(metrics_usage, "_now_time", return_value=NOW),
                mock.patch.object(runner, "running", return_value=False),
                mock.patch.object(
                    metrics_usage,
                    "measure",
                    return_value=("claude", (100, 900, 50, 20), 4, (0, 0, 0), {}, 0, 0),
                ),
            ):
                new_log = _write_log(
                    root,
                    "new-run",
                    {"agent": "claude", "model": "sonnet", "effort": "medium", "ultracode": False, "started": NOW - 120},
                    exit_mtime=NOW - 60,
                )
                retry_log = _write_log(
                    root,
                    "retry-run",
                    {"agent": "claude", "model": "opus", "effort": "high", "ultracode": True, "started": NOW - 240},
                    exit_mtime=NOW - 180,
                )
                self.con.execute(
                    "INSERT INTO metric_agent_runs(log,handle,kind,ticket_gid,started_at) VALUES(?,?,'work','t-new',?)",
                    (str(new_log), f"100 {new_log}", NOW - 120),
                )
                self.con.execute(
                    "INSERT INTO metric_agent_runs(log,kind,ticket_gid,started_at,finished_at,tool) VALUES(?,'work','t-ret',?,?,'claude')",
                    (str(retry_log), NOW - 240, NOW - 180),
                )
                records.meta_set(self.con, "metrics_history_discovered", True)
                records.meta_set(self.con, metrics_usage.BACKFILL, NOW)
                records.meta_set(self.con, metrics_usage.AGY_BACKFILL, NOW)
                records.meta_set(self.con, metrics_usage.SUBAGENT_BACKFILL, NOW)
                records.meta_set(self.con, metrics_usage.MODEL_META_BACKFILL, NOW)
                records.meta_set(self.con, metrics_usage.TOKEN_RETRY, [str(retry_log)])

                self.assertEqual(metrics_usage.collect(self.con), 2)
                rows = {
                    Path(r["log"]).stem: (r["model"], r["effort"], r["ultracode"], r["tokens"])
                    for r in self.con.execute("SELECT log, model, effort, ultracode, tokens FROM metric_agent_runs")
                }
                self.assertEqual(rows["new-run"], ("sonnet", "medium", 0, 1070))
                self.assertEqual(rows["retry-run"], ("opus", "high", 1, 1070))

    def test_collect_and_transcript_backfill_extract_runtime_model_and_preserve_log_json(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            claude_home = root / "claude"
            codex_home = root / "codex"
            agy_home = root / "agy"
            start = NOW - 600
            end = NOW - 300
            codex_sid = "11111111-1111-4111-8111-111111111111"
            codex_roll_sid = "22222222-2222-4222-8222-222222222222"
            claude_sid = "claude-sess-1"
            claude_alias_sid = "claude-sess-2"
            agy_sid = "33333333-3333-4333-8333-333333333333"

            # 1) Codex completed row with model IS NULL and header `reasoning effort: none` -> effort normalized to None.
            cx_hdr = _write_log(
                root,
                "cx-hdr",
                {"agent": "codex", "model": None, "effort": None, "cwd": str(root), "started": start,
                 "transcript_home": str(codex_home), "session": codex_sid},
                exit_mtime=end,
            )
            cx_hdr.write_text(
                f"OpenAI Codex v0.172.0\n--------\nmodel: gpt-6.2-sol\nreasoning effort: none\nsession id: {codex_sid}\n--------\n",
                encoding="utf-8",
            )

            # 2) Codex completed row with NO header -> falls back to rollout turn_context.
            cx_roll = _write_log(
                root,
                "cx-roll",
                {"agent": "codex", "model": None, "effort": None, "cwd": str(root), "started": start,
                 "transcript_home": str(codex_home), "session": codex_roll_sid},
                exit_mtime=end,
            )
            roll_dir = codex_home / "sessions" / datetime.fromtimestamp(start, UTC).strftime("%Y/%m/%d")
            roll_dir.mkdir(parents=True)
            (roll_dir / f"rollout-2026-12-20-{codex_roll_sid}.jsonl").write_text(
                "".join(json.dumps(r) + "\n" for r in [
                    {"type": "session_meta", "timestamp": _iso(start), "payload": {"id": codex_roll_sid}},
                    {"type": "turn_context", "timestamp": _iso(start + 10), "payload": {"model": "gpt-6.0-mini", "effort": "HIGH"}},
                    {"type": "event_msg", "timestamp": _iso(start + 20), "payload": {
                        "type": "token_count", "info": {"total_token_usage": {"input_tokens": 100, "cached_input_tokens": 0, "output_tokens": 20}}}},
                ]),
                encoding="utf-8",
            )

            # 3) Claude completed row without model -> extracts exact runtime ID (claude-opus-5-5).
            cl_fb = _write_log(
                root,
                "cl-fb",
                {"agent": "claude", "model": None, "effort": None, "cwd": str(root), "started": start,
                 "transcript_home": str(claude_home), "session": claude_sid},
                exit_mtime=end,
            )
            cl_dir = claude_home / "projects" / "p"
            cl_dir.mkdir(parents=True)
            (cl_dir / f"{claude_sid}.jsonl").write_text(
                json.dumps({
                    "type": "assistant", "timestamp": _iso(start + 15),
                    "message": {"id": "m1", "model": "claude-opus-5-5",
                                "usage": {"input_tokens": 50, "output_tokens": 10}, "content": []},
                }) + "\n",
                encoding="utf-8",
            )

            # 4) Claude run with explicit alias `opus` + effort `medium` in .log.json upgrades model to runtime ID
            #    while preserving effort from .log.json.
            cl_alias = _write_log(
                root,
                "cl-alias",
                {"agent": "claude", "model": "opus", "effort": "medium", "cwd": str(root), "started": start,
                 "transcript_home": str(claude_home), "session": claude_alias_sid},
                exit_mtime=end,
            )
            (cl_dir / f"{claude_alias_sid}.jsonl").write_text(
                json.dumps({
                    "type": "assistant", "timestamp": _iso(start + 15),
                    "message": {"id": "m2", "model": "claude-opus-5-5",
                                "usage": {"input_tokens": 50, "output_tokens": 10}, "content": []},
                }) + "\n",
                encoding="utf-8",
            )

            # 5) Agy completed row without model -> extracts PLANNER_RESPONSE.model.
            agy_fb = _write_log(
                root,
                "agy-fb",
                {"agent": "agy", "model": None, "effort": None, "cwd": str(root), "started": start,
                 "transcript_home": str(agy_home)},
                exit_mtime=end,
            )
            Path(f"{agy_fb}.conversation").write_text(agy_sid, encoding="utf-8")
            agy_log = agy_home / "brain" / agy_sid / ".system_generated/logs/transcript.jsonl"
            agy_log.parent.mkdir(parents=True)
            agy_log.write_text(
                json.dumps({
                    "step_index": 1, "type": "PLANNER_RESPONSE", "created_at": _iso(start + 15),
                    "model": "gemini-helium-high", "input_tokens": 40, "output_tokens": 10,
                }) + "\n",
                encoding="utf-8",
            )

            # 6) Missing/corrupt log stays NULL without raising.
            missing_log = root / "missing.log"

            # Seed tickets & runs (cx_hdr, cx_roll, cl_fb, agy_fb, missing_log as already-completed model IS NULL;
            # cl_alias as unmeasured new run to verify collect() upgrades Claude alias to runtime ID).
            for gid in ("t-cx-hdr", "t-cx-roll", "t-cl-fb", "t-cl-alias", "t-agy-fb", "t-missing"):
                self.con.execute("INSERT INTO tickets(gid, key, stage) VALUES(?, ?, 'done')", (gid, gid.upper()))
            self.con.executemany(
                """INSERT INTO metric_agent_runs(
                     log, kind, ticket_gid, started_at, finished_at, tool,
                     tokens, input_tokens, cache_read_tokens, cache_write_tokens, output_tokens, subagent_calls)
                   VALUES(?, 'work', ?, ?, ?, ?, 100, 80, 0, 0, 20, 0)""",
                [
                    (str(cx_hdr), "t-cx-hdr", start, end, "codex"),
                    (str(cx_roll), "t-cx-roll", start, end, "codex"),
                    (str(cl_fb), "t-cl-fb", start, end, "claude"),
                    (str(agy_fb), "t-agy-fb", start, end, "agy"),
                    (str(missing_log), "t-missing", start, end, "claude"),
                ],
            )
            self.con.execute(
                "INSERT INTO metric_agent_runs(log, handle, kind, ticket_gid, started_at) VALUES(?, ?, 'work', 't-cl-alias', ?)",
                (str(cl_alias), f"100 {cl_alias}", start),
            )
            records.meta_set(self.con, "metrics_history_discovered", True)
            records.meta_set(self.con, metrics_usage.BACKFILL, NOW)
            records.meta_set(self.con, metrics_usage.AGY_BACKFILL, NOW)
            records.meta_set(self.con, metrics_usage.SUBAGENT_BACKFILL, NOW)
            records.meta_set(self.con, metrics_usage.MODEL_META_BACKFILL, NOW)

            with (
                mock.patch.object(metrics_usage, "_now_time", return_value=NOW),
                mock.patch.object(runner, "running", return_value=False),
            ):
                # Batch cap processes incrementally and leaves remaining rows for the next tick.
                self.assertEqual(metrics_usage.collect(self.con, batch=2), 2)
                self.assertIsNotNone(records.meta_get(self.con, metrics_usage.MODEL_TRANSCRIPT_BACKFILL))
                remaining = records.meta_get(self.con, metrics_usage.MODEL_RETRY) or []
                self.assertGreater(len(remaining), 0)

                # Drain the rest of the queue.
                for _ in range(5):
                    metrics_usage.collect(self.con, batch=10)

            rows = {
                Path(r["log"]).stem: (r["model"], r["effort"])
                for r in self.con.execute("SELECT log, model, effort FROM metric_agent_runs")
            }
            self.assertEqual(rows["cx-hdr"], ("gpt-6.2-sol", None))
            self.assertEqual(rows["cx-roll"], ("gpt-6.0-mini", "high"))
            self.assertEqual(rows["cl-fb"], ("claude-opus-5-5", None))
            self.assertEqual(rows["cl-alias"], ("claude-opus-5-5", "medium"))
            self.assertEqual(rows["agy-fb"], ("gemini-helium-high", None))
            self.assertEqual(rows["missing"], (None, None))
            self.assertEqual(records.meta_get(self.con, metrics_usage.MODEL_RETRY), [])

            # Re-running collect() is idempotent and does not re-queue completed rows.
            self.assertEqual(metrics_usage.collect(self.con), 0)

            # Live scorecard groups runs under their actual runtime version IDs (separating effort levels).
            card = model_eval_live.live_scorecard(self.con, role="work", days=30, at=NOW)
            labels = {m["label"] for m in card["models"]}
            self.assertIn("codex gpt-6.2-sol", labels)
            self.assertIn("codex gpt-6.0-mini/high", labels)
            self.assertIn("claude claude-opus-5-5", labels)
            self.assertIn("claude claude-opus-5-5/medium", labels)
            self.assertNotIn("claude opus/medium", labels)
            self.assertIn("agy gemini-helium-high", labels)
            self.assertNotIn("codex (default)", labels)
            self.assertNotIn("agy (default)", labels)
            # Only missing.log remains `(default)`.
            self.assertIn("claude (default)", labels)

    def test_transcript_backfill_codex_header_short_circuits_rollout_read(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            start = NOW - 600
            end = NOW - 300
            sid = "44444444-4444-4444-8444-444444444444"
            log = _write_log(
                root,
                "cx-fast",
                {"agent": "codex", "model": None, "effort": None, "cwd": str(root), "started": start, "session": sid},
                exit_mtime=end,
            )
            log.write_text(
                f"OpenAI Codex v0.172.0\n--------\nmodel: gpt-6.2-sol\nreasoning effort: medium\nsession id: {sid}\n--------\n",
                encoding="utf-8",
            )
            self.con.execute(
                """INSERT INTO metric_agent_runs(
                     log, kind, ticket_gid, started_at, finished_at, tool,
                     tokens, input_tokens, cache_read_tokens, cache_write_tokens, output_tokens, subagent_calls)
                   VALUES(?, 'work', 't-fast', ?, ?, 'codex', 100, 80, 0, 0, 20, 0)""",
                (str(log), start, end),
            )
            records.meta_set(self.con, "metrics_history_discovered", True)
            records.meta_set(self.con, metrics_usage.BACKFILL, NOW)
            records.meta_set(self.con, metrics_usage.AGY_BACKFILL, NOW)
            records.meta_set(self.con, metrics_usage.SUBAGENT_BACKFILL, NOW)
            records.meta_set(self.con, metrics_usage.MODEL_META_BACKFILL, NOW)

            with (
                mock.patch.object(metrics_usage, "_now_time", return_value=NOW),
                mock.patch.object(metrics_usage, "_measure_model_only", side_effect=AssertionError("should not read rollout")),
            ):
                self.assertEqual(metrics_usage.collect(self.con), 1)
            row = self.con.execute("SELECT model, effort FROM metric_agent_runs WHERE log=?", (str(log),)).fetchone()
            self.assertEqual((row["model"], row["effort"]), ("gpt-6.2-sol", "medium"))

    def test_transcript_backfill_waits_and_retries_on_decoder_unavailable(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            start = NOW - 600
            end = NOW - 300
            sid = "55555555-5555-4555-8555-555555555555"
            log = _write_log(
                root,
                "cx-zst",
                {"agent": "codex", "model": None, "effort": None, "cwd": str(root), "started": start, "session": sid},
                exit_mtime=end,
            )
            self.con.execute(
                """INSERT INTO metric_agent_runs(
                     log, kind, ticket_gid, started_at, finished_at, tool,
                     tokens, input_tokens, cache_read_tokens, cache_write_tokens, output_tokens, subagent_calls)
                   VALUES(?, 'work', 't-zst', ?, ?, 'codex', 100, 80, 0, 0, 20, 0)""",
                (str(log), start, end),
            )
            records.meta_set(self.con, "metrics_history_discovered", True)
            records.meta_set(self.con, metrics_usage.BACKFILL, NOW)
            records.meta_set(self.con, metrics_usage.AGY_BACKFILL, NOW)
            records.meta_set(self.con, metrics_usage.SUBAGENT_BACKFILL, NOW)
            records.meta_set(self.con, metrics_usage.MODEL_META_BACKFILL, NOW)

            with (
                mock.patch.object(metrics_usage, "_now_time", return_value=NOW),
                mock.patch.object(metrics_usage, "_measure_model_only", side_effect=metrics_usage.codex.DecoderUnavailable("no zstd")),
            ):
                self.assertEqual(metrics_usage.collect(self.con), 0)
            self.assertEqual(records.meta_get(self.con, metrics_usage.MODEL_RETRY), [str(log)])
            self.assertIn(str(log), records.meta_get(self.con, metrics_usage.DECODER_WAITS) or {})

            with (
                mock.patch.object(metrics_usage, "_now_time", return_value=NOW + 10),
                mock.patch.object(metrics_usage, "_measure_model_only", return_value=("codex", "gpt-6.2-sol", "high")),
            ):
                self.assertEqual(metrics_usage.collect(self.con), 1)
            row = self.con.execute("SELECT model, effort FROM metric_agent_runs WHERE log=?", (str(log),)).fetchone()
            self.assertEqual((row["model"], row["effort"]), ("gpt-6.2-sol", "high"))
            self.assertEqual(records.meta_get(self.con, metrics_usage.MODEL_RETRY), [])
            self.assertEqual(records.meta_get(self.con, metrics_usage.DECODER_WAITS), {})

    def test_transcript_backfill_edge_cases_header_without_effort_stale_retry_and_inferred_tool(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            start = NOW - 600
            end = NOW - 300
            codex_home = root / "codex"
            sid = "66666666-6666-4666-8666-666666666666"
            stale_sid = "77777777-7777-4777-8777-777777777777"
            roll_dir = codex_home / "sessions" / datetime.fromtimestamp(start, UTC).strftime("%Y/%m/%d")
            roll_dir.mkdir(parents=True)

            # 1) Codex header has model but omits reasoning effort -> reads rollout to fill effort.
            no_eff_log = _write_log(
                root,
                "cx-no-eff",
                {"agent": "codex", "model": None, "effort": None, "cwd": str(root), "started": start,
                 "transcript_home": str(codex_home), "session": sid},
                exit_mtime=end,
            )
            no_eff_log.write_text(f"OpenAI Codex v0.172.0\n--------\nmodel: gpt-6.2-sol\nsession id: {sid}\n--------\n", encoding="utf-8")
            (roll_dir / f"rollout-2026-12-20-{sid}.jsonl").write_text(
                "".join(json.dumps(r) + "\n" for r in [
                    {"type": "session_meta", "timestamp": _iso(start), "payload": {"id": sid}},
                    {"type": "turn_context", "timestamp": _iso(start + 10), "payload": {"effort": "xhigh"}},
                    {"type": "event_msg", "timestamp": _iso(start + 20), "payload": {
                        "type": "token_count", "info": {"total_token_usage": {"input_tokens": 10, "cached_input_tokens": 0, "output_tokens": 5}}}},
                ]),
                encoding="utf-8",
            )

            # 2) Stale TOKEN_RETRY entry with tokens already set and tool NULL + Codex header -> still queued & infers tool='codex'.
            stale_log = _write_log(
                root,
                "cx-stale",
                {"cwd": str(root), "started": start, "session": stale_sid},
                exit_mtime=end,
            )
            stale_log.write_text(
                f"OpenAI Codex v0.172.0\n--------\nmodel: gpt-6.1\nreasoning effort: medium\nsession id: {stale_sid}\n--------\n",
                encoding="utf-8",
            )

            # 3) Corrupt JSONL transcript stays NULL without raising.
            corrupt_log = _write_log(
                root,
                "cl-corrupt",
                {"agent": "claude", "model": None, "effort": None, "cwd": str(root), "started": start,
                 "transcript_home": str(root / "claude"), "session": "bad-sess"},
                exit_mtime=end,
            )
            corrupt_dir = root / "claude/projects/p"
            corrupt_dir.mkdir(parents=True)
            (corrupt_dir / "bad-sess.jsonl").write_text("{not valid json\n\x00\xff", encoding="utf-8")

            self.con.executemany(
                """INSERT INTO metric_agent_runs(
                     log, kind, ticket_gid, started_at, finished_at, tool,
                     tokens, input_tokens, cache_read_tokens, cache_write_tokens, output_tokens, subagent_calls)
                   VALUES(?, 'work', ?, ?, ?, ?, 100, 80, 0, 0, 20, 0)""",
                [
                    (str(no_eff_log), "t-no-eff", start, end, "codex"),
                    (str(stale_log), "t-stale", start, end, None),
                    (str(corrupt_log), "t-corrupt", start, end, "claude"),
                ],
            )
            records.meta_set(self.con, "metrics_history_discovered", True)
            records.meta_set(self.con, metrics_usage.BACKFILL, NOW)
            records.meta_set(self.con, metrics_usage.AGY_BACKFILL, NOW)
            records.meta_set(self.con, metrics_usage.SUBAGENT_BACKFILL, NOW)
            records.meta_set(self.con, metrics_usage.MODEL_META_BACKFILL, NOW)
            records.meta_set(self.con, metrics_usage.TOKEN_RETRY, [str(stale_log)])

            with mock.patch.object(metrics_usage, "_now_time", return_value=NOW):
                self.assertEqual(metrics_usage.collect(self.con), 3)

            rows = {
                Path(r["log"]).stem: (r["tool"], r["model"], r["effort"])
                for r in self.con.execute("SELECT log, tool, model, effort FROM metric_agent_runs")
            }
            self.assertEqual(rows["cx-no-eff"], ("codex", "gpt-6.2-sol", "xhigh"))
            self.assertEqual(rows["cx-stale"], ("codex", "gpt-6.1", "medium"))
            self.assertEqual(rows["cl-corrupt"], ("claude", None, None))
            self.assertEqual(records.meta_get(self.con, metrics_usage.MODEL_RETRY), [])
            self.assertEqual(records.meta_get(self.con, metrics_usage.TOKEN_RETRY), [])

    def test_claude_alias_backfill_upgrades_completed_rows_and_keeps_unreadable(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            claude_home = root / "claude"
            cl_dir = claude_home / "projects" / "p"
            cl_dir.mkdir(parents=True)
            start = NOW - 600
            end = NOW - 300

            def write_claude_run(stem: str, meta_model: str, session_id: str, msg_model: str | None) -> Path:
                log = _write_log(
                    root,
                    stem,
                    {"agent": "claude", "model": meta_model, "effort": "medium", "cwd": str(root),
                     "started": start, "transcript_home": str(claude_home), "session": session_id},
                    exit_mtime=end,
                )
                if msg_model is not None:
                    (cl_dir / f"{session_id}.jsonl").write_text(
                        json.dumps({
                            "type": "assistant", "timestamp": _iso(start + 15),
                            "message": {"id": f"m-{stem}", "model": msg_model,
                                        "usage": {"input_tokens": 50, "output_tokens": 10}, "content": []},
                        }) + "\n",
                        encoding="utf-8",
                    )
                return log

            opus_log = write_claude_run("cl-opus", "opus", "sess-opus", "claude-opus-5-5")
            sonnet_log = write_claude_run("cl-sonnet", "sonnet", "sess-sonnet", "claude-sonnet-5-5")
            gone_log = write_claude_run("cl-gone", "fable", "sess-gone", None)
            synth_log = write_claude_run("cl-synth", "haiku", "sess-synth", "<synthetic>")
            alias_only_log = write_claude_run("cl-alias-only", "opus", "sess-alias-only", "opus")
            pinned_log = write_claude_run("cl-pinned", "claude-opus-4-6", "sess-pinned", "claude-opus-5-5")

            # Seed tickets and completed runs simulating a DB that already ran TOOTHPASTE-596 backfill.
            for gid in ("t-opus", "t-sonnet", "t-gone", "t-synth", "t-alias-only", "t-pinned"):
                self.con.execute("INSERT INTO tickets(gid, key, stage) VALUES(?, ?, 'done')", (gid, gid.upper()))
            self.con.executemany(
                """INSERT INTO metric_agent_runs(
                     log, kind, ticket_gid, started_at, finished_at, tool, model, effort,
                     tokens, input_tokens, cache_read_tokens, cache_write_tokens, output_tokens, subagent_calls)
                   VALUES(?, 'work', ?, ?, ?, 'claude', ?, 'medium', 100, 80, 0, 0, 20, 0)""",
                [
                    (str(opus_log), "t-opus", start, end, "opus"),
                    (str(sonnet_log), "t-sonnet", start, end, "sonnet"),
                    (str(gone_log), "t-gone", start, end, "fable"),
                    (str(synth_log), "t-synth", start, end, "haiku"),
                    (str(alias_only_log), "t-alias-only", start, end, "opus"),
                    (str(pinned_log), "t-pinned", start, end, "claude-opus-4-6"),
                ],
            )
            records.meta_set(self.con, "metrics_history_discovered", True)
            records.meta_set(self.con, metrics_usage.BACKFILL, NOW)
            records.meta_set(self.con, metrics_usage.AGY_BACKFILL, NOW)
            records.meta_set(self.con, metrics_usage.SUBAGENT_BACKFILL, NOW)
            records.meta_set(self.con, metrics_usage.MODEL_META_BACKFILL, NOW)
            records.meta_set(self.con, metrics_usage.MODEL_TRANSCRIPT_BACKFILL, NOW)

            with mock.patch.object(metrics_usage, "_now_time", return_value=NOW):
                self.assertEqual(metrics_usage.collect(self.con, batch=2), 2)
                self.assertIsNotNone(records.meta_get(self.con, metrics_usage.CLAUDE_ALIAS_BACKFILL))
                for _ in range(5):
                    metrics_usage.collect(self.con, batch=10)

            rows = {
                Path(r["log"]).stem: (r["model"], r["effort"])
                for r in self.con.execute("SELECT log, model, effort FROM metric_agent_runs")
            }
            self.assertEqual(rows["cl-opus"], ("claude-opus-5-5", "medium"))
            self.assertEqual(rows["cl-sonnet"], ("claude-sonnet-5-5", "medium"))
            self.assertEqual(rows["cl-gone"], ("fable", "medium"))
            self.assertEqual(rows["cl-synth"], ("haiku", "medium"))
            self.assertEqual(rows["cl-alias-only"], ("opus", "medium"))
            self.assertEqual(rows["cl-pinned"], ("claude-opus-4-6", "medium"))
            self.assertEqual(records.meta_get(self.con, metrics_usage.MODEL_RETRY), [])

            # Re-running collect() is idempotent.
            with mock.patch.object(metrics_usage, "_now_time", return_value=NOW):
                self.assertEqual(metrics_usage.collect(self.con), 0)

            # Live scorecard displays versioned IDs separately from unresolved aliases.
            card = model_eval_live.live_scorecard(self.con, role="work", days=30, at=NOW)
            labels = {m["label"] for m in card["models"]}
            self.assertIn("claude claude-opus-5-5/medium", labels)
            self.assertIn("claude claude-sonnet-5-5/medium", labels)
            self.assertIn("claude claude-opus-4-6/medium", labels)
            self.assertIn("claude fable/medium", labels)
            self.assertIn("claude haiku/medium", labels)
            self.assertIn("claude opus/medium", labels)


class LiveScorecardAggregationTest(unittest.TestCase):
    def setUp(self):
        self.con = sqlite3.connect(":memory:")
        self.con.row_factory = sqlite3.Row
        self.con.executescript(schema.SCHEMA)
        storage_db._migrate(self.con)
        self.addCleanup(self.con.close)

    def _seed_ticket(self, gid: str, key: str | None = None) -> None:
        self.con.execute("INSERT INTO tickets(gid, key, stage) VALUES(?, ?, 'done')", (gid, key or gid.upper()))

    def test_work_scorecard_metrics_window_and_radar(self):
        day1 = NOW - 2 * 86400
        old_day = NOW - 45 * 86400

        # Combo A (claude/opus/high/1): 15 tickets (not low_sample) — clean, fast, low tokens.
        for i in range(15):
            gid = f"a-{i}"
            self._seed_ticket(gid)
            pr_url = f"https://github.com/o/r/pull/{100 + i}"
            self.con.execute(
                """INSERT INTO metric_agent_runs(
                     log, kind, ticket_gid, started_at, finished_at, tool, model, effort, ultracode,
                     tokens, input_tokens, cache_read_tokens, cache_write_tokens, output_tokens)
                   VALUES(?, 'work', ?, ?, ?, 'claude', 'opus', 'high', 1, 10500, 100, 10000, 300, 100)""",
                (f"a-{i}.log", gid, day1 + i * 10, day1 + i * 10 + 100),
            )
            self.con.execute(
                "INSERT INTO prs(url, ticket_gid, repo, number, head_sha, state) VALUES(?, ?, 'app', ?, ?, 'MERGED')",
                (pr_url, gid, 100 + i, f"aaaa{i:03d}"),
            )
            rid = self.con.execute(
                "INSERT INTO reviews(pr_url, ticket_gid, head_sha, verdict, created_at) VALUES(?, ?, ?, 'approve', ?)",
                (pr_url, gid, f"aaaa{i:03d}", _iso(day1 + i * 10 + 120)),
            ).lastrowid
            self.con.execute(
                "INSERT INTO checks(pr_url, ticket_gid, head_sha, name, status) VALUES(?, ?, ?, 'unit', 'pass')",
                (pr_url, gid, f"aaaa{i:03d}"),
            )
            if i == 0:
                self.con.execute(
                    "INSERT INTO review_findings(review_id, repo, pr_url, head_sha, category, summary, created_at) "
                    "VALUES(?, 'app', ?, ?, 'bug', 'minor issue', ?)",
                    (rid, pr_url, f"aaaa{i:03d}", _iso(day1 + 130)),
                )
        # Ignored reply ("answer cleared") must NOT count as intervention.
        self.con.execute(
            "INSERT INTO events(ts, kind, ticket_gid, message) VALUES(?, 'reply', 'a-0', 'answer cleared')",
            (_iso(day1 + 50),),
        )

        # Combo B (codex/gpt-5.4/medium/0): 2 tickets in 30d window (low_sample=True) + 1 old ticket (45d ago).
        for gid, num, sha, ts, rework in (
            ("b-0", 200, "bbbb000", day1, True),
            ("b-1", 201, "bbbb001", day1 + 500, False),
            ("b-old", 202, "bbbb002", old_day, False),
        ):
            self._seed_ticket(gid)
            pr_url = f"https://github.com/o/r/pull/{num}"
            self.con.execute(
                """INSERT INTO metric_agent_runs(
                     log, kind, ticket_gid, started_at, finished_at, tool, model, effort, ultracode,
                     tokens, input_tokens, cache_read_tokens, cache_write_tokens, output_tokens)
                   VALUES(?, 'work', ?, ?, ?, 'codex', 'gpt-5.4', 'medium', 0, 21000, 200, 20000, 600, 200)""",
                (f"{gid}.log", gid, ts, ts + 200),
            )
            self.con.execute(
                "INSERT INTO prs(url, ticket_gid, repo, number, head_sha, state) VALUES(?, ?, 'app', ?, ?, 'OPEN')",
                (pr_url, gid, num, sha),
            )
            if rework:
                rid = self.con.execute(
                    "INSERT INTO reviews(pr_url, ticket_gid, head_sha, verdict, created_at, rework_at) "
                    "VALUES(?, ?, ?, 'changes', ?, ?)",
                    (pr_url, gid, sha, _iso(ts + 250), _iso(ts + 260)),
                ).lastrowid
                self.con.execute(
                    "INSERT INTO review_findings(review_id, repo, pr_url, head_sha, category, summary, created_at) "
                    "VALUES(?, 'app', ?, ?, 'bug', 'fix 1', ?)",
                    (rid, pr_url, sha, _iso(ts + 250)),
                )
                self.con.execute(
                    "INSERT INTO review_findings(review_id, repo, pr_url, head_sha, category, summary, created_at) "
                    "VALUES(?, 'app', ?, ?, 'test', 'fix 2', ?)",
                    (rid, pr_url, sha, _iso(ts + 250)),
                )
                self.con.execute(
                    "INSERT INTO checks(pr_url, ticket_gid, head_sha, name, status) VALUES(?, ?, ?, 'unit', 'fail')",
                    (pr_url, gid, sha),
                )
                self.con.execute(
                    "INSERT INTO events(ts, kind, ticket_gid, message) VALUES(?, 'ws_set_blocked', ?, 'BLOCKED: need help')",
                    (_iso(ts + 220), gid),
                )
                # Second rework row that matches a rework_cap event should be excluded from avg_rework.
                cap_at = ts + 280
                self.con.execute(
                    "INSERT INTO reviews(pr_url, ticket_gid, head_sha, verdict, created_at, rework_at) "
                    "VALUES(?, ?, ?, 'changes', ?, ?)",
                    (pr_url, gid, sha, _iso(ts + 275), _iso(cap_at)),
                )
                self.con.execute(
                    "INSERT INTO events(ts, kind, ticket_gid, message) VALUES(?, 'rework_cap', ?, ?)",
                    (_iso(cap_at), gid, f"PR #{num} rework cap hit"),
                )
            else:
                self.con.execute(
                    "INSERT INTO reviews(pr_url, ticket_gid, head_sha, verdict, created_at) VALUES(?, ?, ?, 'approve', ?)",
                    (pr_url, gid, sha, _iso(ts + 250)),
                )
                # Exercise metric_ci_runs fallback when checks table has no rows for this PR.
                self.con.execute(
                    "INSERT INTO metric_ci_runs(repo, run_id, run_attempt, workflow, pr_number, head_sha, conclusion) "
                    "VALUES('app', ?, 1, 'ci', ?, ?, 'success')",
                    (num, num, sha),
                )

        # Default 30d window
        rep = model_eval_live.live_scorecard(self.con, role="work", days=30, at=NOW)
        self.assertEqual(rep["role"], "work")
        self.assertEqual(rep["days"], 30)
        self.assertEqual(len(rep["axes"]), 5)
        self.assertEqual(len(rep["models"]), 2)
        self.assertIsNotNone(rep["window"]["start"])
        self.assertIn("input+cache_write+output", rep["formula"])

        by_key = {m["key"]: m for m in rep["models"]}
        a = by_key["claude/opus/high/1"]
        b = by_key["codex/gpt-5.4/medium/0"]
        self.assertEqual(rep["models"][0]["key"], a["key"])  # higher score sorts first
        self.assertEqual(a["n"], 15)
        self.assertFalse(a["low_sample"])
        self.assertEqual(a["first_pass_rate"], 1.0)
        self.assertEqual(a["avg_rework"], 0.0)
        self.assertEqual(a["intervention_rate"], 0.0)
        self.assertEqual(a["ci_pass_rate"], 1.0)
        self.assertAlmostEqual(a["findings_per_pr"], round(1 / 15, 3))
        self.assertEqual(a["new_tokens_mean"], 500.0)  # 100 + 300 + 100 (cache_read excluded)
        self.assertEqual(a["duration_s_mean"], 100.0)
        self.assertEqual(a["score"], 100.0)

        self.assertEqual(b["n"], 2)
        self.assertTrue(b["low_sample"])
        self.assertEqual(b["first_pass_rate"], 0.5)
        self.assertEqual(b["avg_rework"], 0.5)  # rework_cap row excluded
        self.assertEqual(b["intervention_rate"], 0.5)
        self.assertEqual(b["ci_pass_rate"], 0.5)
        self.assertEqual(b["findings_per_pr"], 1.0)
        self.assertEqual(b["new_tokens_mean"], 1000.0)
        self.assertEqual(b["duration_s_mean"], 200.0)
        self.assertEqual(b["radar"]["speed"], 50.0)
        self.assertEqual(b["radar"]["efficiency"], 50.0)
        self.assertEqual(b["score"], 50.0)

        # days="all" includes the 45-day-old ticket in combo B.
        all_rep = model_eval_live.live_scorecard(self.con, role="work", days="all", at=NOW)
        self.assertEqual(all_rep["days"], "all")
        self.assertIsNone(all_rep["window"]["start"])
        all_b = {m["key"]: m for m in all_rep["models"]}["codex/gpt-5.4/medium/0"]
        self.assertEqual(all_b["n"], 3)

    def test_review_scorecard_override_miss_tokens_and_duration_shares(self):
        ts = NOW - 86400
        for gid, num, sha in (
            ("r-1", 1, "1111111abcdef"),
            ("r-2", 2, "2222222abcdef"),
            ("r-3", 3, "3333333abcdef"),
        ):
            self._seed_ticket(gid, gid.upper())
            self.con.execute(
                "INSERT INTO prs(url, ticket_gid, repo, number, head_sha, state) VALUES(?, ?, 'app', ?, ?, 'OPEN')",
                (f"https://github.com/o/r/pull/{num}", gid, num, sha),
            )

        # Multi-ticket review log (claude/opus/high/1) covering r-1 (changes -> overridden) and r-2 (approve -> missed via merge fail).
        self.con.execute(
            """INSERT INTO metric_agent_runs(
                 log, kind, started_at, finished_at, tool, model, effort, ultracode,
                 tokens, input_tokens, cache_read_tokens, cache_write_tokens, output_tokens)
               VALUES('rev-multi.log', 'review', ?, ?, 'claude', 'opus', 'high', 1, 2000, 200, 1000, 600, 200)""",
            (ts, ts + 100),
        )
        self.con.executemany(
            "INSERT INTO metric_review_starts(log, at, ticket_gid) VALUES('rev-multi.log', ?, ?)",
            [(ts + 10, "r-1"), (ts + 70, "r-2")],
        )
        self.con.executemany(
            "INSERT INTO metric_review_tokens(log, ticket_gid, started_at, tokens) VALUES('rev-multi.log', ?, ?, ?)",
            [("r-1", ts + 10, 1200), ("r-2", ts + 70, 800)],
        )
        self.con.executemany(
            "INSERT INTO metric_review_token_split(log, ticket_gid, input_tokens, cache_read_tokens, cache_write_tokens, output_tokens) "
            "VALUES('rev-multi.log', ?, ?, ?, ?, ?)",
            [("r-1", 100, 600, 400, 100), ("r-2", 100, 400, 200, 100)],
        )
        rev1 = self.con.execute(
            "INSERT INTO reviews(pr_url, ticket_gid, head_sha, verdict, created_at, agent_log) "
            "VALUES('https://github.com/o/r/pull/1', 'r-1', '1111111abcdef', 'changes', ?, 'rev-multi.log')",
            (_iso(ts + 65),),
        ).lastrowid
        self.con.execute(
            "INSERT INTO review_findings(review_id, repo, pr_url, head_sha, category, summary, created_at) "
            "VALUES(?, 'app', 'https://github.com/o/r/pull/1', '1111111abcdef', 'style', 'nit', ?)",
            (rev1, _iso(ts + 65)),
        )
        self.con.execute(
            "INSERT INTO events(ts, kind, ticket_gid, message) VALUES(?, 'review_override', 'r-1', ?)",
            (_iso(ts + 120), "R-1: PR #1 (1111111) approved despite the AI verdict 'changes': false positive"),
        )
        self.con.execute(
            "INSERT INTO reviews(pr_url, ticket_gid, head_sha, verdict, created_at, agent_log) "
            "VALUES('https://github.com/o/r/pull/2', 'r-2', '2222222abcdef', 'approve', ?, 'rev-multi.log')",
            (_iso(ts + 95),),
        )
        self.con.execute(
            "INSERT INTO events(ts, kind, ticket_gid, message) VALUES(?, 'error', 'r-2', 'R-2: staging merge failed: conflict')",
            (_iso(ts + 150),),
        )

        # Single-ticket review log (codex/gpt-5.4/high/0) covering r-3 (approve, clean, 2 findings).
        self.con.execute(
            """INSERT INTO metric_agent_runs(
                 log, kind, ticket_gid, started_at, finished_at, tool, model, effort, ultracode,
                 tokens, input_tokens, cache_read_tokens, cache_write_tokens, output_tokens)
               VALUES('rev-single.log', 'review', 'r-3', ?, ?, 'codex', 'gpt-5.4', 'high', 0, 1300, 50, 1000, 150, 100)""",
            (ts, ts + 20),
        )
        rev3 = self.con.execute(
            "INSERT INTO reviews(pr_url, ticket_gid, head_sha, verdict, created_at, agent_log) "
            "VALUES('https://github.com/o/r/pull/3', 'r-3', '3333333abcdef', 'approve', ?, 'rev-single.log')",
            (_iso(ts + 20),),
        ).lastrowid
        for idx in range(2):
            self.con.execute(
                "INSERT INTO review_findings(review_id, repo, pr_url, head_sha, category, summary, created_at) "
                "VALUES(?, 'app', 'https://github.com/o/r/pull/3', '3333333abcdef', 'bug', ?, ?)",
                (rev3, f"real bug {idx}", _iso(ts + 20)),
            )

        rep = model_eval_live.live_scorecard(self.con, role="review", days=30, at=NOW)
        self.assertEqual(rep["role"], "review")
        self.assertEqual(len(rep["axes"]), 5)
        by_key = {m["key"]: m for m in rep["models"]}

        claude = by_key["claude/opus/high/1"]
        codex = by_key["codex/gpt-5.4/high/0"]
        self.assertEqual(claude["n"], 2)
        self.assertTrue(claude["low_sample"])
        self.assertEqual(claude["override_rate"], 1.0)
        self.assertEqual(claude["miss_rate"], 1.0)
        self.assertEqual(claude["findings_per_review"], 0.5)
        self.assertEqual(claude["new_tokens_mean"], 500.0)  # mean(600, 400)
        self.assertEqual(claude["duration_s_mean"], 45.0)  # mean(60, 30)

        self.assertEqual(codex["n"], 1)
        self.assertIsNone(codex["override_rate"])
        self.assertEqual(codex["miss_rate"], 0.0)
        self.assertEqual(codex["findings_per_review"], 2.0)
        self.assertEqual(codex["new_tokens_mean"], 300.0)  # 50 + 150 + 100
        self.assertEqual(codex["duration_s_mean"], 20.0)
        self.assertEqual(codex["score"], 100.0)
        self.assertEqual(rep["models"][0]["key"], codex["key"])

    def test_validation_errors(self):
        with self.assertRaises(ValueError):
            model_eval_live.live_scorecard(self.con, role="invalid")
        for bad_days in (0, -5, "bad", 9999):
            with self.assertRaises(ValueError):
                model_eval_live.live_scorecard(self.con, role="work", days=bad_days)

    def test_edge_cases_cancelled_ci_partial_runs_and_bounded_review_events(self):
        ts = NOW - 2 * 86400
        # 1) Cancelled CI run is ignored and does not fail ci_pass_rate or count as miss.
        self._seed_ticket("c-1", "C-1")
        self.con.execute(
            """INSERT INTO metric_agent_runs(
                 log, kind, ticket_gid, started_at, finished_at, tool, model, effort, ultracode,
                 tokens, input_tokens, cache_read_tokens, cache_write_tokens, output_tokens)
               VALUES('c1-a.log', 'work', 'c-1', ?, ?, 'codex', 'gpt-5.4', 'high', 0, 1100, 50, 900, 100, 50)""",
            (ts, ts + 60),
        )
        # Second work run lacks split tokens -> ticket must be excluded from token_samples (no partial sum).
        self.con.execute(
            """INSERT INTO metric_agent_runs(
                 log, kind, ticket_gid, started_at, finished_at, tool, model, effort, ultracode, tokens)
               VALUES('c1-b.log', 'work', 'c-1', ?, ?, 'codex', 'gpt-5.4', 'high', 0, 500)""",
            (ts + 100, ts + 140),
        )
        self.con.execute(
            "INSERT INTO prs(url, ticket_gid, repo, number, head_sha, state) "
            "VALUES('https://github.com/o/r/pull/30', 'c-1', 'app', 30, 'cccc0001', 'OPEN')"
        )
        self.con.executemany(
            "INSERT INTO metric_ci_runs(repo, run_id, run_attempt, workflow, pr_number, head_sha, updated_at, conclusion) "
            "VALUES('app', ?, ?, 'ci', 30, 'cccc0001', ?, ?)",
            [
                (10, 1, ts + 150, "failure"),
                (11, 1, ts + 160, "success"),
                (12, 1, ts + 170, "cancelled"),
            ],
        )
        work_rep = model_eval_live.live_scorecard(self.con, role="work", days=30, at=NOW)
        c1 = work_rep["models"][0]
        self.assertEqual(c1["ci_pass_rate"], 1.0)  # latest non-cancelled run succeeded
        self.assertIsNone(c1["new_tokens_mean"])  # partial split dropped
        self.assertEqual(c1["duration_s_mean"], 100.0)  # 60 + 40

        # 2) Superseded approve review on same PR is not blamed for merge failure after a newer approve review.
        self.con.execute(
            """INSERT INTO metric_agent_runs(
                 log, kind, started_at, finished_at, tool, model, effort, ultracode,
                 tokens, input_tokens, cache_read_tokens, cache_write_tokens, output_tokens)
               VALUES('rev-dup.log', 'review', ?, ?, 'claude', 'sonnet', 'medium', 0, 1000, 100, 600, 200, 100)""",
            (ts, ts + 100),
        )
        self.con.execute(
            "INSERT INTO metric_review_tokens(log, ticket_gid, started_at, tokens) VALUES('rev-dup.log', 'c-1', ?, 1000)",
            (ts,),
        )
        self.con.execute(
            "INSERT INTO metric_review_token_split(log, ticket_gid, input_tokens, cache_read_tokens, cache_write_tokens, output_tokens) "
            "VALUES('rev-dup.log', 'c-1', 100, 600, 200, 100)"
        )
        self.con.execute(
            "INSERT INTO reviews(pr_url, ticket_gid, head_sha, verdict, created_at, agent_log) "
            "VALUES('https://github.com/o/r/pull/30', 'c-1', 'cccc0001', 'approve', ?, 'rev-dup.log')",
            (_iso(ts + 50),),
        )
        self.con.execute(
            "INSERT INTO reviews(pr_url, ticket_gid, head_sha, verdict, created_at, agent_log) "
            "VALUES('https://github.com/o/r/pull/30', 'c-1', 'cccc0002', 'approve', ?, 'rev-dup.log')",
            (_iso(ts + 90),),
        )
        self.con.execute(
            "INSERT INTO events(ts, kind, ticket_gid, message) VALUES(?, 'error', 'c-1', 'C-1: staging merge failed: boom')",
            (_iso(ts + 200),),
        )
        rev_rep = model_eval_live.live_scorecard(self.con, role="review", days=30, at=NOW)
        sonnet = rev_rep["models"][0]
        self.assertEqual(sonnet["n"], 2)
        self.assertEqual(sonnet["miss_rate"], 0.5)  # only the second approve is missed, not the superseded first
        self.assertEqual(sonnet["new_tokens_mean"], 200.0)  # 400 split evenly across 2 reviews (no double count)
        self.assertEqual(sonnet["duration_s_mean"], 50.0)  # 100s split evenly across 2 reviews (no double count)


class ModelEvalLiveHTTPTest(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        _fast_db.seed_empty_db(self.root / "tp.db")
        self.enterContext(mock.patch.dict(os.environ, TP_MODE="host"))
        self.enterContext(mock.patch.object(runtime, "DB_PATH", self.root / "tp.db"))
        self.enterContext(mock.patch.object(connection, "_main_connections", {}))
        self.enterContext(mock.patch.object(server, "ROOT", self.root))
        self.con = storage_db.db()
        self.addCleanup(connection.close_db, self.con)

        self.srv = self.enterContext(ThreadingHTTPServer(("127.0.0.1", 0), server.H))
        self.thread = threading.Thread(target=self.srv.serve_forever, daemon=True)
        self.thread.start()
        self.addCleanup(self.srv.shutdown)

    def _get(self, path: str) -> tuple[int, dict]:
        with closing(http.client.HTTPConnection("127.0.0.1", self.srv.server_address[1], timeout=10)) as conn:
            conn.request("GET", path)
            resp = conn.getresponse()
            return resp.status, json.loads(resp.read().decode("utf-8"))

    def test_get_model_eval_live_endpoint(self):
        now = datetime.now(UTC).timestamp()
        self.con.execute("INSERT INTO tickets(gid, key, stage) VALUES('t-api', 'T-1', 'done')")
        self.con.execute(
            """INSERT INTO metric_agent_runs(
                 log, kind, ticket_gid, started_at, finished_at, tool, model, effort, ultracode,
                 tokens, input_tokens, cache_read_tokens, cache_write_tokens, output_tokens)
               VALUES('api-work.log', 'work', 't-api', ?, ?, 'claude', 'opus', 'high', 1, 1300, 100, 1000, 100, 100)""",
            (now - 120, now - 60),
        )
        self.con.commit()

        code, data = self._get("/api/model-eval/live")
        self.assertEqual(code, 200)
        for key in ("role", "days", "window", "formula", "axes", "models", "unattributed"):
            self.assertIn(key, data)
        self.assertEqual(set(data["unattributed"].keys()), {"shared", "integration", "unknown"})
        self.assertEqual(data["role"], "work")
        self.assertEqual(data["days"], 30)
        self.assertEqual(len(data["models"]), 1)
        self.assertEqual(data["models"][0]["model"], "opus")
        self.assertEqual(data["models"][0]["new_tokens_mean"], 300.0)
        self.assertTrue(data["models"][0]["low_sample"])

        code, rev = self._get("/api/model-eval/live?role=review&days=all")
        self.assertEqual(code, 200)
        self.assertEqual(rev["role"], "review")
        self.assertEqual(rev["days"], "all")
        self.assertIsNone(rev["window"]["start"])
        self.assertEqual(rev["models"], [])

        self.assertEqual(self._get("/api/model-eval/live?role=nope")[0], 400)
        self.assertEqual(self._get("/api/model-eval/live?days=bad")[0], 400)
        self.assertEqual(self._get("/api/model-eval/live?days=0")[0], 400)


class MilestoneAttributionTest(unittest.TestCase):
    def setUp(self):
        self.con = sqlite3.connect(":memory:")
        self.con.row_factory = sqlite3.Row
        self.con.executescript(schema.SCHEMA)
        storage_db._migrate(self.con)
        self.addCleanup(self.con.close)

    def _git(self, repo: Path, *args: str) -> str:
        proc = subprocess.run(
            ["git", "-C", str(repo), *args],
            capture_output=True,
            text=True,
            check=True,
            env={
                **os.environ,
                "GIT_AUTHOR_NAME": "Test",
                "GIT_AUTHOR_EMAIL": "test@example.com",
                "GIT_COMMITTER_NAME": "Test",
                "GIT_COMMITTER_EMAIL": "test@example.com",
            },
        )
        return proc.stdout.strip()

    def _init_repo(self, root: Path, name: str = "app") -> Path:
        repo = root / name
        repo.mkdir(parents=True)
        self._git(repo, "init", "-b", "staging")
        (repo / "base.py").write_text("line1\nline2\nline3\n", encoding="utf-8")
        self._git(repo, "add", ".")
        self._git(repo, "commit", "-m", "initial")
        self.con.execute("INSERT INTO repos(name, path) VALUES(?, ?)", (name, str(repo)))
        return repo

    def _seed_work_ticket(
        self,
        gid: str,
        *,
        tool: str,
        model: str,
        started: float,
        dur: float = 100.0,
        new_tokens: int = 500,
        repo: str = "app",
        pr_num: int = 1,
        base: str = "staging",
        head_sha: str = "aaaa111",
        merge_sha: str | None = None,
        approved: bool = True,
    ) -> str:
        self.con.execute("INSERT OR IGNORE INTO tickets(gid, key, stage) VALUES(?, ?, 'done')", (gid, gid.upper()))
        self.con.execute(
            """INSERT INTO metric_agent_runs(
                 log, kind, ticket_gid, started_at, finished_at, tool, model, effort, ultracode,
                 tokens, input_tokens, cache_read_tokens, cache_write_tokens, output_tokens)
               VALUES(?, 'work', ?, ?, ?, ?, ?, 'medium', 0, ?, ?, 0, 0, 0)""",
            (f"{gid}.log", gid, started, started + dur, tool, model, new_tokens, new_tokens),
        )
        pr_url = f"https://github.com/o/{repo}/pull/{pr_num}"
        self.con.execute(
            """INSERT INTO prs(url, ticket_gid, repo, number, base, head_sha, merge_sha, state, merged_at)
               VALUES(?, ?, ?, ?, ?, ?, ?, 'MERGED', ?)""",
            (pr_url, gid, repo, pr_num, base, head_sha, merge_sha, _iso(started + dur + 10)),
        )
        if approved:
            self.con.execute(
                "INSERT INTO reviews(pr_url, ticket_gid, head_sha, verdict, created_at) VALUES(?, ?, ?, 'approve', ?)",
                (pr_url, gid, head_sha, _iso(started + dur + 5)),
            )
        return pr_url

    def test_model_a_bug_fixed_by_model_b_and_cache_reused(self):
        with tempfile.TemporaryDirectory() as tmp:
            repo = self._init_repo(Path(tmp))
            self._git(repo, "checkout", "-b", "milestone/gh-o-app-10")

            # Child T1 (model A) modifies a.py
            self._git(repo, "checkout", "-b", "tp/t1")
            (repo / "a.py").write_text("def a():\n    return 1\n", encoding="utf-8")
            self._git(repo, "add", "a.py")
            self._git(repo, "commit", "-m", "add a.py")
            t1_head = self._git(repo, "rev-parse", "HEAD")
            self._git(repo, "checkout", "milestone/gh-o-app-10")
            self._git(repo, "merge", "--no-ff", "tp/t1", "-m", "merge t1")
            t1_merge = self._git(repo, "rev-parse", "HEAD")

            # Child T2 (model B) modifies b.py
            self._git(repo, "checkout", "-b", "tp/t2")
            (repo / "b.py").write_text("def b():\n    return 2\n", encoding="utf-8")
            self._git(repo, "add", "b.py")
            self._git(repo, "commit", "-m", "add b.py")
            t2_head = self._git(repo, "rev-parse", "HEAD")
            self._git(repo, "checkout", "milestone/gh-o-app-10")
            self._git(repo, "merge", "--no-ff", "tp/t2", "-m", "merge t2")
            t2_merge = self._git(repo, "rev-parse", "HEAD")
            ms_head = t2_merge

            day = NOW - 86400
            self._seed_work_ticket(
                "gh:o/app#11", tool="claude", model="model-a", started=day, dur=100.0, new_tokens=500,
                pr_num=11, base="milestone/gh-o-app-10", head_sha=t1_head, merge_sha=t1_merge,
            )
            self._seed_work_ticket(
                "gh:o/app#12", tool="codex", model="model-b", started=day + 200, dur=100.0, new_tokens=500,
                pr_num=12, base="milestone/gh-o-app-10", head_sha=t2_head, merge_sha=t2_merge,
            )

            # Milestone ticket with 3 findings all on a.py -> fixed by model B.
            ms_gid = "ms:gh:o/app#10:app"
            ms_pr = "https://github.com/o/app/pull/10"
            self.con.execute("INSERT INTO tickets(gid, key, stage) VALUES(?, 'MS-10', 'done')", (ms_gid,))
            self.con.execute(
                "INSERT INTO prs(url, ticket_gid, repo, number, base, head_sha, state) VALUES(?, ?, 'app', 10, 'staging', ?, 'MERGED')",
                (ms_pr, ms_gid, ms_head),
            )
            rev_id = self.con.execute(
                "INSERT INTO reviews(pr_url, ticket_gid, head_sha, verdict, body, created_at, rework_at) VALUES(?, ?, ?, 'changes', 'fix a.py:2', ?, ?)",
                (ms_pr, ms_gid, ms_head, _iso(day + 500), _iso(day + 505)),
            ).lastrowid
            for idx in range(3):
                self.con.execute(
                    "INSERT INTO review_findings(review_id, repo, pr_url, head_sha, category, path, symbol, summary, created_at) "
                    "VALUES(?, 'app', ?, ?, 'boundary', 'a.py', ?, ?, ?)",
                    (rev_id, ms_pr, ms_head, f"sym{idx}", f"issue {idx}", _iso(day + 500)),
                )
            self.con.execute(
                """INSERT INTO metric_agent_runs(
                     log, kind, ticket_gid, started_at, finished_at, tool, model, effort, ultracode,
                     tokens, input_tokens, cache_read_tokens, cache_write_tokens, output_tokens)
                   VALUES('ms-app-rework-20261219-120825-000001.log', 'work', ?, ?, ?, 'codex', 'model-b', 'medium', 0, 300, 300, 0, 0, 0)""",
                (ms_gid, day + 506, day + 566),
            )

            rep = model_eval_live.live_scorecard(self.con, role="work", days=30, at=NOW)
            by_model = {m["model"]: m for m in rep["models"]}
            a = by_model["model-a"]
            b = by_model["model-b"]

            # Milestone ticket is excluded from n for both models.
            self.assertEqual(a["n"], 1)
            self.assertEqual(b["n"], 1)
            # Only model A fails (once even with 3 findings); model B stays 100%.
            self.assertEqual(a["first_pass_rate"], 0.0)
            self.assertEqual(a["counts"]["reviewed_tickets"], 1)
            self.assertEqual(b["first_pass_rate"], 1.0)
            self.assertEqual(b["counts"]["reviewed_tickets"], 1)
            # Fix cost (300 tokens, 60s) is added to model A, not model B.
            self.assertEqual(a["new_tokens_mean"], 800.0)
            self.assertEqual(a["duration_s_mean"], 160.0)
            self.assertEqual(b["new_tokens_mean"], 500.0)
            self.assertEqual(b["duration_s_mean"], 100.0)

            # Cached in DB: second call must not invoke git (subprocess.run).
            cached_cnt = self.con.execute("SELECT COUNT(*) FROM milestone_review_attributions").fetchone()[0]
            self.assertEqual(cached_cnt, 1)
            with mock.patch.object(milestone_attribution.subprocess, "run", side_effect=AssertionError("git should not run")):
                rep2 = model_eval_live.live_scorecard(self.con, role="work", days=30, at=NOW)
            self.assertEqual(rep2["models"], rep["models"])

    def test_equal_split_multi_ticket_and_shared_file_blame_vs_no_line(self):
        with tempfile.TemporaryDirectory() as tmp:
            repo = self._init_repo(Path(tmp))
            self._git(repo, "checkout", "-b", "milestone/gh-o-app-20")

            # Child T1 (model A) edits line 1 of shared.py and a.py
            self._git(repo, "checkout", "-b", "tp/t1")
            (repo / "shared.py").write_text("x = 1\ny = 2\n", encoding="utf-8")
            (repo / "a.py").write_text("a = 1\n", encoding="utf-8")
            self._git(repo, "add", ".")
            self._git(repo, "commit", "-m", "t1 changes")
            t1_head = self._git(repo, "rev-parse", "HEAD")
            self._git(repo, "checkout", "milestone/gh-o-app-20")
            self._git(repo, "merge", "--no-ff", "tp/t1", "-m", "merge t1")
            t1_merge = self._git(repo, "rev-parse", "HEAD")

            # Child T2 (model B) edits line 2 of shared.py and b.py
            self._git(repo, "checkout", "-b", "tp/t2")
            (repo / "shared.py").write_text("x = 1\ny = 200\n", encoding="utf-8")
            (repo / "b.py").write_text("b = 2\n", encoding="utf-8")
            self._git(repo, "add", ".")
            self._git(repo, "commit", "-m", "t2 changes")
            t2_head = self._git(repo, "rev-parse", "HEAD")
            self._git(repo, "checkout", "milestone/gh-o-app-20")
            self._git(repo, "merge", "--no-ff", "tp/t2", "-m", "merge t2")
            t2_merge = self._git(repo, "rev-parse", "HEAD")

            day = NOW - 86400
            self._seed_work_ticket(
                "gh:o/app#21", tool="claude", model="model-a", started=day, dur=100.0, new_tokens=400,
                pr_num=21, base="milestone/gh-o-app-20", head_sha=t1_head, merge_sha=t1_merge,
            )
            self._seed_work_ticket(
                "gh:o/app#22", tool="codex", model="model-b", started=day + 200, dur=100.0, new_tokens=400,
                pr_num=22, base="milestone/gh-o-app-20", head_sha=t2_head, merge_sha=t2_merge,
            )

            ms_gid = "ms:gh:o/app#20:app"
            ms_pr = "https://github.com/o/app/pull/20"
            self.con.execute("INSERT INTO tickets(gid, key, stage) VALUES(?, 'MS-20', 'done')", (ms_gid,))
            self.con.execute(
                "INSERT INTO prs(url, ticket_gid, repo, number, base, head_sha, state) VALUES(?, ?, 'app', 20, 'staging', ?, 'MERGED')",
                (ms_pr, ms_gid, t2_merge),
            )

            # Review 1: shared.py:2 -> blame points to T2 (model B), plus a.py -> T1 (model A).
            # Cost (200 tokens, 40s) splits 50/50 between T1 and T2.
            rev1 = self.con.execute(
                "INSERT INTO reviews(pr_url, ticket_gid, head_sha, verdict, body, created_at, rework_at) "
                "VALUES(?, ?, ?, 'changes', 'Bug in shared.py:2 and a.py', ?, ?)",
                (ms_pr, ms_gid, t2_merge, _iso(day + 400), _iso(day + 405)),
            ).lastrowid
            self.con.execute(
                "INSERT INTO review_findings(review_id, repo, pr_url, head_sha, category, path, summary, created_at) "
                "VALUES(?, 'app', ?, ?, 'boundary', 'shared.py', 'bad line 2', ?)",
                (rev1, ms_pr, t2_merge, _iso(day + 400)),
            )
            self.con.execute(
                "INSERT INTO review_findings(review_id, repo, pr_url, head_sha, category, path, summary, created_at) "
                "VALUES(?, 'app', ?, ?, 'boundary', 'a.py', 'bad a', ?)",
                (rev1, ms_pr, t2_merge, _iso(day + 400)),
            )
            self.con.execute(
                """INSERT INTO metric_agent_runs(
                     log, kind, ticket_gid, started_at, finished_at, tool, model, effort, ultracode,
                     tokens, input_tokens, cache_read_tokens, cache_write_tokens, output_tokens)
                   VALUES('ms-20-rework-20261219-120646-000001.log', 'work', ?, ?, ?, 'agy', 'model-c', 'medium', 0, 200, 200, 0, 0, 0)""",
                (ms_gid, day + 406, day + 446),
            )

            # Review 2 on same head_sha (simulated separate milestone) without line number on shared.py -> "shared".
            ms2_gid = "ms:gh:o/app#25:app"
            ms2_pr = "https://github.com/o/app/pull/25"
            self.con.execute("INSERT INTO tickets(gid, key, stage) VALUES(?, 'MS-25', 'done')", (ms2_gid,))
            self.con.execute(
                "INSERT INTO prs(url, ticket_gid, repo, number, base, head_sha, state) VALUES(?, ?, 'app', 25, 'staging', ?, 'MERGED')",
                (ms2_pr, ms2_gid, t2_merge),
            )
            # Re-seed child PR links for ms2 branch pointing to same merge commits.
            self.con.execute(
                "INSERT INTO prs(url, ticket_gid, repo, number, base, head_sha, merge_sha, state) "
                "VALUES('https://github.com/o/app/pull/251', 'gh:o/app#21', 'app', 251, 'milestone/gh-o-app-25', ?, ?, 'MERGED')",
                (t1_head, t1_merge),
            )
            self.con.execute(
                "INSERT INTO prs(url, ticket_gid, repo, number, base, head_sha, merge_sha, state) "
                "VALUES('https://github.com/o/app/pull/252', 'gh:o/app#22', 'app', 252, 'milestone/gh-o-app-25', ?, ?, 'MERGED')",
                (t2_head, t2_merge),
            )
            rev2 = self.con.execute(
                "INSERT INTO reviews(pr_url, ticket_gid, head_sha, verdict, body, created_at, rework_at) "
                "VALUES(?, ?, ?, 'changes', 'General issue in shared.py without line number', ?, ?)",
                (ms2_pr, ms2_gid, t2_merge, _iso(day + 600), _iso(day + 605)),
            ).lastrowid
            self.con.execute(
                "INSERT INTO review_findings(review_id, repo, pr_url, head_sha, category, path, summary, created_at) "
                "VALUES(?, 'app', ?, ?, 'boundary', 'shared.py', 'no line', ?)",
                (rev2, ms2_pr, t2_merge, _iso(day + 600)),
            )
            self.con.execute(
                """INSERT INTO metric_agent_runs(
                     log, kind, ticket_gid, started_at, finished_at, tool, model, effort, ultracode,
                     tokens, input_tokens, cache_read_tokens, cache_write_tokens, output_tokens)
                   VALUES('ms-25-rework-20261219-121006-000001.log', 'work', ?, ?, ?, 'agy', 'model-c', 'medium', 0, 150, 150, 0, 0, 0)""",
                (ms2_gid, day + 606, day + 636),
            )

            rep = model_eval_live.live_scorecard(self.con, role="work", days=30, at=NOW)
            by_model = {m["model"]: m for m in rep["models"]}
            self.assertEqual(by_model["model-a"]["first_pass_rate"], 0.0)
            self.assertEqual(by_model["model-b"]["first_pass_rate"], 0.0)
            self.assertEqual(by_model["model-a"]["new_tokens_mean"], 500.0)  # 400 + 200/2
            self.assertEqual(by_model["model-b"]["new_tokens_mean"], 500.0)  # 400 + 200/2
            self.assertEqual(by_model["model-a"]["duration_s_mean"], 120.0)  # 100 + 40/2
            self.assertEqual(by_model["model-b"]["duration_s_mean"], 120.0)  # 100 + 40/2
            self.assertNotIn("model-c", by_model)  # model C only did milestone reworks

            self.assertEqual(rep["unattributed"]["shared"], {"count": 1, "new_tokens": 150.0, "duration_s": 30.0})

    def test_fix_run_creates_new_problem_integration_conflict_and_missing_path_or_repo(self):
        with tempfile.TemporaryDirectory() as tmp:
            repo = self._init_repo(Path(tmp))
            self._git(repo, "checkout", "-b", "milestone/gh-o-app-30")

            # Child T1 (model A) adds a.py
            self._git(repo, "checkout", "-b", "tp/t1")
            (repo / "a.py").write_text("a = 1\n", encoding="utf-8")
            self._git(repo, "add", "a.py")
            self._git(repo, "commit", "-m", "t1")
            t1_head = self._git(repo, "rev-parse", "HEAD")
            self._git(repo, "checkout", "milestone/gh-o-app-30")
            self._git(repo, "merge", "--no-ff", "tp/t1", "-m", "merge t1")
            h1 = self._git(repo, "rev-parse", "HEAD")

            # Model B's milestone fix run edits a.py and creates new_bug.py -> h2
            (repo / "a.py").write_text("a = 2\n", encoding="utf-8")
            (repo / "new_bug.py").write_text("broken = True\n", encoding="utf-8")
            self._git(repo, "add", ".")
            self._git(repo, "commit", "-m", "fix by model B")
            h2 = self._git(repo, "rev-parse", "HEAD")

            day = NOW - 86400
            self._seed_work_ticket(
                "gh:o/app#31", tool="claude", model="model-a", started=day, dur=100.0, new_tokens=400,
                pr_num=31, base="milestone/gh-o-app-30", head_sha=t1_head, merge_sha=h1,
            )
            # Model B also has 1 passing normal ticket so we can verify its rate drops from 1.0 -> 0.5.
            self._seed_work_ticket(
                "gh:o/app#32", tool="codex", model="model-b", started=day + 150, dur=100.0, new_tokens=400,
                pr_num=32, base="staging", head_sha=t1_head, merge_sha=None,
            )

            ms_gid = "ms:gh:o/app#30:app"
            ms_pr = "https://github.com/o/app/pull/30"
            self.con.execute("INSERT INTO tickets(gid, key, stage) VALUES(?, 'MS-30', 'done')", (ms_gid,))
            self.con.execute(
                "INSERT INTO prs(url, ticket_gid, repo, number, base, head_sha, state) VALUES(?, ?, 'app', 30, 'staging', ?, 'MERGED')",
                (ms_pr, ms_gid, h2),
            )
            # Conflict run -> integration bucket
            self.con.execute(
                """INSERT INTO metric_agent_runs(
                     log, kind, ticket_gid, started_at, finished_at, tool, model, effort, ultracode,
                     tokens, input_tokens, cache_read_tokens, cache_write_tokens, output_tokens)
                   VALUES('ms-30-conflict-20261219-120000-000001.log', 'work', ?, ?, ?, 'agy', 'model-c', 'medium', 0, 250, 250, 0, 0, 0)""",
                (ms_gid, day + 300, day + 350),
            )
            # Review 1 on h1 flags a.py -> T1 (model A); fixed by model B (120 tokens, 20s)
            rev1 = self.con.execute(
                "INSERT INTO reviews(pr_url, ticket_gid, head_sha, verdict, body, created_at, rework_at) "
                "VALUES(?, ?, ?, 'changes', 'fix a.py', ?, ?)",
                (ms_pr, ms_gid, h1, _iso(day + 400), _iso(day + 402)),
            ).lastrowid
            self.con.execute(
                "INSERT INTO review_findings(review_id, repo, pr_url, head_sha, category, path, summary, created_at) "
                "VALUES(?, 'app', ?, ?, 'boundary', 'a.py', 'bug in a', ?)",
                (rev1, ms_pr, h1, _iso(day + 400)),
            )
            self.con.execute(
                """INSERT INTO metric_agent_runs(
                     log, kind, ticket_gid, started_at, finished_at, tool, model, effort, ultracode,
                     tokens, input_tokens, cache_read_tokens, cache_write_tokens, output_tokens)
                   VALUES('ms-30-rework-20261219-120643-000001.log', 'work', ?, ?, ?, 'codex', 'model-b', 'medium', 0, 120, 120, 0, 0, 0)""",
                (ms_gid, day + 403, day + 423),
            )
            # Review 2 on h2 flags new_bug.py:1 -> created by model B's fix run; fixed by model C (180 tokens, 30s)
            rev2 = self.con.execute(
                "INSERT INTO reviews(pr_url, ticket_gid, head_sha, verdict, body, created_at, rework_at) "
                "VALUES(?, ?, ?, 'changes', 'new bug at new_bug.py:1', ?, ?)",
                (ms_pr, ms_gid, h2, _iso(day + 500), _iso(day + 502)),
            ).lastrowid
            self.con.execute(
                "INSERT INTO review_findings(review_id, repo, pr_url, head_sha, category, path, summary, created_at) "
                "VALUES(?, 'app', ?, ?, 'boundary', 'new_bug.py', 'new bug', ?)",
                (rev2, ms_pr, h2, _iso(day + 500)),
            )
            self.con.execute(
                """INSERT INTO metric_agent_runs(
                     log, kind, ticket_gid, started_at, finished_at, tool, model, effort, ultracode,
                     tokens, input_tokens, cache_read_tokens, cache_write_tokens, output_tokens)
                   VALUES('ms-30-rework-20261219-120823-000001.log', 'work', ?, ?, ?, 'agy', 'model-c', 'medium', 0, 180, 180, 0, 0, 0)""",
                (ms_gid, day + 503, day + 533),
            )
            # Review 3 with empty path -> unknown bucket (90 tokens, 15s)
            rev3 = self.con.execute(
                "INSERT INTO reviews(pr_url, ticket_gid, head_sha, verdict, body, created_at, rework_at) "
                "VALUES(?, ?, ?, 'changes', 'vague failure without path', ?, ?)",
                (ms_pr, ms_gid, h2, _iso(day + 600), _iso(day + 602)),
            ).lastrowid
            self.con.execute(
                "INSERT INTO review_findings(review_id, repo, pr_url, head_sha, category, path, summary, created_at) "
                "VALUES(?, 'app', ?, ?, 'other', '', 'no path', ?)",
                (rev3, ms_pr, h2, _iso(day + 600)),
            )
            self.con.execute(
                """INSERT INTO metric_agent_runs(
                     log, kind, ticket_gid, started_at, finished_at, tool, model, effort, ultracode,
                     tokens, input_tokens, cache_read_tokens, cache_write_tokens, output_tokens)
                   VALUES('ms-30-rework-20261219-121003-000001.log', 'work', ?, ?, ?, 'agy', 'model-c', 'medium', 0, 90, 90, 0, 0, 0)""",
                (ms_gid, day + 603, day + 618),
            )
            # Another milestone whose repo does not exist on disk -> must not fail, goes to unknown.
            ms_missing = "ms:gh:o/gone#99:gone"
            self.con.execute("INSERT INTO tickets(gid, key, stage) VALUES(?, 'MS-99', 'done')", (ms_missing,))
            self.con.execute(
                "INSERT INTO prs(url, ticket_gid, repo, number, base, head_sha, state) VALUES('https://github.com/o/gone/pull/99', ?, 'gone', 99, 'staging', 'deadbeef', 'MERGED')",
                (ms_missing,),
            )
            rev_gone = self.con.execute(
                "INSERT INTO reviews(pr_url, ticket_gid, head_sha, verdict, body, created_at) "
                "VALUES('https://github.com/o/gone/pull/99', ?, 'deadbeef', 'changes', 'fix x.py', ?)",
                (ms_missing, _iso(day + 700)),
            ).lastrowid
            self.con.execute(
                "INSERT INTO review_findings(review_id, repo, pr_url, head_sha, category, path, summary, created_at) "
                "VALUES(?, 'gone', 'https://github.com/o/gone/pull/99', 'deadbeef', 'boundary', 'x.py', 'missing repo', ?)",
                (rev_gone, _iso(day + 700)),
            )

            rep = model_eval_live.live_scorecard(self.con, role="work", days=30, at=NOW)
            by_model = {m["model"]: m for m in rep["models"]}
            # Model A: 1 ticket failed, +120 tokens, +20s
            self.assertEqual(by_model["model-a"]["first_pass_rate"], 0.0)
            self.assertEqual(by_model["model-a"]["new_tokens_mean"], 520.0)
            self.assertEqual(by_model["model-a"]["duration_s_mean"], 120.0)
            # Model B: 1 normal ticket passed + 1 fix-run failure -> 0.5, +180 tokens, +30s
            self.assertEqual(by_model["model-b"]["n"], 1)
            self.assertEqual(by_model["model-b"]["first_pass_rate"], 0.5)
            self.assertEqual(by_model["model-b"]["counts"]["reviewed_tickets"], 2)
            self.assertEqual(by_model["model-b"]["new_tokens_mean"], 580.0)
            self.assertEqual(by_model["model-b"]["duration_s_mean"], 130.0)
            # Model C never had a normal ticket or caused a failure
            self.assertNotIn("model-c", by_model)

            self.assertEqual(rep["unattributed"]["integration"], {"count": 1, "new_tokens": 250.0, "duration_s": 50.0})
            self.assertEqual(rep["unattributed"]["unknown"], {"count": 2, "new_tokens": 90.0, "duration_s": 15.0})

    def test_unflagged_blocked_is_not_first_pass_failure(self):
        day = NOW - 86400
        # t-ok: blocked (no findings, e.g. CI runner) then approve -> passes first pass!
        pr_ok = self._seed_work_ticket(
            "t-ok", tool="claude", model="opus", started=day, pr_num=1, approved=False,
        )
        self.con.execute(
            "INSERT INTO reviews(pr_url, ticket_gid, head_sha, verdict, body, created_at) VALUES(?, 't-ok', 'aaaa111', 'blocked', 'CI runner unavailable', ?)",
            (pr_ok, _iso(day + 120)),
        )
        self.con.execute(
            "INSERT INTO reviews(pr_url, ticket_gid, head_sha, verdict, body, created_at) VALUES(?, 't-ok', 'aaaa111', 'approve', 'LGTM', ?)",
            (pr_ok, _iso(day + 200)),
        )

        # t-only-blocked: only a blocked review with no findings -> not counted as a failure.
        pr_only = self._seed_work_ticket(
            "t-only-blocked", tool="claude", model="opus", started=day + 300, pr_num=2, approved=False,
        )
        self.con.execute(
            "INSERT INTO reviews(pr_url, ticket_gid, head_sha, verdict, body, created_at) VALUES(?, 't-only-blocked', 'aaaa222', 'blocked', 'runner down', ?)",
            (pr_only, _iso(day + 420)),
        )

        # t-flagged-blocked: blocked review WITH a review finding -> DOES count as a failure.
        pr_flagged = self._seed_work_ticket(
            "t-flagged-blocked", tool="claude", model="opus", started=day + 600, pr_num=3, approved=False,
        )
        rid = self.con.execute(
            "INSERT INTO reviews(pr_url, ticket_gid, head_sha, verdict, body, created_at) VALUES(?, 't-flagged-blocked', 'aaaa333', 'blocked', 'Security issue found', ?)",
            (pr_flagged, _iso(day + 720)),
        ).lastrowid
        self.con.execute(
            "INSERT INTO review_findings(review_id, repo, pr_url, head_sha, category, path, summary, created_at) "
            "VALUES(?, 'app', ?, 'aaaa333', 'security', 'auth.py', 'leaked token', ?)",
            (rid, pr_flagged, _iso(day + 720)),
        )

        rep = model_eval_live.live_scorecard(self.con, role="work", days=30, at=NOW)
        opus = rep["models"][0]
        self.assertEqual(opus["n"], 3)
        self.assertEqual(opus["counts"]["reviewed_tickets"], 2)  # t-ok (pass) + t-flagged-blocked (fail)
        self.assertEqual(opus["first_pass_rate"], 0.5)

    def test_base_branch_merge_between_rounds_attributes_to_integration_not_fix_run(self):
        with tempfile.TemporaryDirectory() as tmp:
            repo = self._init_repo(Path(tmp))
            self._git(repo, "checkout", "-b", "milestone/gh-o-app-40")

            # Child T1 (model A) adds a.py
            self._git(repo, "checkout", "-b", "tp/t1")
            (repo / "a.py").write_text("a = 1\n", encoding="utf-8")
            self._git(repo, "add", "a.py")
            self._git(repo, "commit", "-m", "t1")
            t1_head = self._git(repo, "rev-parse", "HEAD")
            self._git(repo, "checkout", "milestone/gh-o-app-40")
            self._git(repo, "merge", "--no-ff", "tp/t1", "-m", "merge t1")
            h1 = self._git(repo, "rev-parse", "HEAD")

            # Model B fixes a.py -> h_fix
            (repo / "a.py").write_text("a = 2\n", encoding="utf-8")
            self._git(repo, "add", "a.py")
            self._git(repo, "commit", "-m", "fix a.py")

            # Staging gets a new commit touching staging_only.py and is merged into milestone -> h2
            self._git(repo, "checkout", "staging")
            (repo / "staging_only.py").write_text("s = 1\n", encoding="utf-8")
            self._git(repo, "add", "staging_only.py")
            self._git(repo, "commit", "-m", "staging change")
            self._git(repo, "checkout", "milestone/gh-o-app-40")
            self._git(repo, "merge", "--no-ff", "staging", "-m", "merge staging")
            h2 = self._git(repo, "rev-parse", "HEAD")

            day = NOW - 86400
            self._seed_work_ticket(
                "gh:o/app#41", tool="claude", model="model-a", started=day, dur=100.0, new_tokens=400,
                pr_num=41, base="milestone/gh-o-app-40", head_sha=t1_head, merge_sha=h1,
            )
            self._seed_work_ticket(
                "gh:o/app#42", tool="codex", model="model-b", started=day + 150, dur=100.0, new_tokens=400,
                pr_num=42, base="staging", head_sha=t1_head, merge_sha=None,
            )

            ms_gid = "ms:gh:o/app#40:app"
            ms_pr = "https://github.com/o/app/pull/40"
            self.con.execute("INSERT INTO tickets(gid, key, stage) VALUES(?, 'MS-40', 'done')", (ms_gid,))
            self.con.execute(
                "INSERT INTO prs(url, ticket_gid, repo, number, base, head_sha, state) VALUES(?, ?, 'app', 40, 'staging', ?, 'MERGED')",
                (ms_pr, ms_gid, h2),
            )
            # Review 1 on h1 flags a.py -> T1 (model A); fixed by model B
            rev1 = self.con.execute(
                "INSERT INTO reviews(pr_url, ticket_gid, head_sha, verdict, body, created_at, rework_at) "
                "VALUES(?, ?, ?, 'changes', 'fix a.py', ?, ?)",
                (ms_pr, ms_gid, h1, _iso(day + 400), _iso(day + 402)),
            ).lastrowid
            self.con.execute(
                "INSERT INTO review_findings(review_id, repo, pr_url, head_sha, category, path, summary, created_at) "
                "VALUES(?, 'app', ?, ?, 'boundary', 'a.py', 'bug', ?)",
                (rev1, ms_pr, h1, _iso(day + 400)),
            )
            self.con.execute(
                """INSERT INTO metric_agent_runs(
                     log, kind, ticket_gid, started_at, finished_at, tool, model, effort, ultracode,
                     tokens, input_tokens, cache_read_tokens, cache_write_tokens, output_tokens)
                   VALUES('ms-40-rework-20261219-120643-000001.log', 'work', ?, ?, ?, 'codex', 'model-b', 'medium', 0, 100, 100, 0, 0, 0)""",
                (ms_gid, day + 403, day + 423),
            )
            # Review 2 on h2 flags staging_only.py:1 (from base branch merge) -> must be integration, NOT model B!
            rev2 = self.con.execute(
                "INSERT INTO reviews(pr_url, ticket_gid, head_sha, verdict, body, created_at, rework_at) "
                "VALUES(?, ?, ?, 'changes', 'issue in staging_only.py:1', ?, ?)",
                (ms_pr, ms_gid, h2, _iso(day + 500), _iso(day + 502)),
            ).lastrowid
            self.con.execute(
                "INSERT INTO review_findings(review_id, repo, pr_url, head_sha, category, path, summary, created_at) "
                "VALUES(?, 'app', ?, ?, 'boundary', 'staging_only.py', 'staging conflict', ?)",
                (rev2, ms_pr, h2, _iso(day + 500)),
            )
            self.con.execute(
                """INSERT INTO metric_agent_runs(
                     log, kind, ticket_gid, started_at, finished_at, tool, model, effort, ultracode,
                     tokens, input_tokens, cache_read_tokens, cache_write_tokens, output_tokens)
                   VALUES('ms-40-rework-20261219-120823-000001.log', 'work', ?, ?, ?, 'agy', 'model-c', 'medium', 0, 140, 140, 0, 0, 0)""",
                (ms_gid, day + 503, day + 528),
            )

            rep = model_eval_live.live_scorecard(self.con, role="work", days=30, at=NOW)
            by_model = {m["model"]: m for m in rep["models"]}
            self.assertEqual(by_model["model-b"]["first_pass_rate"], 1.0)
            self.assertEqual(by_model["model-b"]["new_tokens_mean"], 400.0)
            self.assertEqual(rep["unattributed"]["integration"], {"count": 1, "new_tokens": 140.0, "duration_s": 25.0})

    def test_blame_blocks_prior_fix_path_fallback_for_base_merge_and_other_child(self):
        # Scenario A (#161): prior review/fix run touched a.py, then a base-branch merge edits a.py:2,
        # and the next review flags a.py:2 -> must attribute to integration, NOT model-b's fix_run.
        with tempfile.TemporaryDirectory() as tmp:
            repo = self._init_repo(Path(tmp))
            self._git(repo, "checkout", "-b", "milestone/gh-o-app-50")

            self._git(repo, "checkout", "-b", "tp/t1")
            (repo / "a.py").write_text("line1 = 1\nline2 = 2\n", encoding="utf-8")
            self._git(repo, "add", "a.py")
            self._git(repo, "commit", "-m", "t1 adds a.py")
            t1_head = self._git(repo, "rev-parse", "HEAD")
            self._git(repo, "checkout", "milestone/gh-o-app-50")
            self._git(repo, "merge", "--no-ff", "tp/t1", "-m", "merge t1")
            h1 = self._git(repo, "rev-parse", "HEAD")

            # Model B fixes line 1 of a.py.
            (repo / "a.py").write_text("line1 = 10\nline2 = 2\n", encoding="utf-8")
            self._git(repo, "add", "a.py")
            self._git(repo, "commit", "-m", "fix a.py line1")

            # Base branch (staging) modifies line 2 of a.py and is merged into milestone -> h2.
            self._git(repo, "checkout", "staging")
            (repo / "a.py").write_text("line1 = 1\nline2 = 999\n", encoding="utf-8")
            self._git(repo, "add", "a.py")
            self._git(repo, "commit", "-m", "staging updates a.py line2")
            self._git(repo, "checkout", "milestone/gh-o-app-50")
            merge_proc = subprocess.run(
                ["git", "-C", str(repo), "merge", "--no-ff", "staging", "-m", "merge staging"],
                capture_output=True,
                text=True,
                env={
                    **os.environ,
                    "GIT_AUTHOR_NAME": "Test",
                    "GIT_AUTHOR_EMAIL": "test@example.com",
                    "GIT_COMMITTER_NAME": "Test",
                    "GIT_COMMITTER_EMAIL": "test@example.com",
                },
            )
            if merge_proc.returncode != 0:
                (repo / "a.py").write_text("line1 = 10\nline2 = 999\n", encoding="utf-8")
                self._git(repo, "add", "a.py")
                self._git(repo, "commit", "--no-edit")
            h2 = self._git(repo, "rev-parse", "HEAD")

            day = NOW - 86400
            self._seed_work_ticket(
                "gh:o/app#51", tool="claude", model="model-a", started=day, dur=100.0, new_tokens=400,
                pr_num=51, base="milestone/gh-o-app-50", head_sha=t1_head, merge_sha=h1,
            )
            self._seed_work_ticket(
                "gh:o/app#52", tool="codex", model="model-b", started=day + 150, dur=100.0, new_tokens=400,
                pr_num=52, base="staging", head_sha=t1_head, merge_sha=None,
            )

            ms_gid = "ms:gh:o/app#50:app"
            ms_pr = "https://github.com/o/app/pull/50"
            self.con.execute("INSERT INTO tickets(gid, key, stage) VALUES(?, 'MS-50', 'done')", (ms_gid,))
            self.con.execute(
                "INSERT INTO prs(url, ticket_gid, repo, number, base, head_sha, state) VALUES(?, ?, 'app', 50, 'staging', ?, 'MERGED')",
                (ms_pr, ms_gid, h2),
            )
            rev1 = self.con.execute(
                "INSERT INTO reviews(pr_url, ticket_gid, head_sha, verdict, body, created_at, rework_at) "
                "VALUES(?, ?, ?, 'changes', 'fix a.py:1', ?, ?)",
                (ms_pr, ms_gid, h1, _iso(day + 400), _iso(day + 402)),
            ).lastrowid
            self.con.execute(
                "INSERT INTO review_findings(review_id, repo, pr_url, head_sha, category, path, summary, created_at) "
                "VALUES(?, 'app', ?, ?, 'boundary', 'a.py', 'line1 bug', ?)",
                (rev1, ms_pr, h1, _iso(day + 400)),
            )
            self.con.execute(
                """INSERT INTO metric_agent_runs(
                     log, kind, ticket_gid, started_at, finished_at, tool, model, effort, ultracode,
                     tokens, input_tokens, cache_read_tokens, cache_write_tokens, output_tokens)
                   VALUES('ms-50-rework-20261219-120643-000001.log', 'work', ?, ?, ?, 'codex', 'model-b', 'medium', 0, 100, 100, 0, 0, 0)""",
                (ms_gid, day + 403, day + 423),
            )
            rev2 = self.con.execute(
                "INSERT INTO reviews(pr_url, ticket_gid, head_sha, verdict, body, created_at, rework_at) "
                "VALUES(?, ?, ?, 'changes', 'issue at a.py:2', ?, ?)",
                (ms_pr, ms_gid, h2, _iso(day + 500), _iso(day + 502)),
            ).lastrowid
            self.con.execute(
                "INSERT INTO review_findings(review_id, repo, pr_url, head_sha, category, path, summary, created_at) "
                "VALUES(?, 'app', ?, ?, 'boundary', 'a.py', 'staging merge broke line2', ?)",
                (rev2, ms_pr, h2, _iso(day + 500)),
            )
            self.con.execute(
                """INSERT INTO metric_agent_runs(
                     log, kind, ticket_gid, started_at, finished_at, tool, model, effort, ultracode,
                     tokens, input_tokens, cache_read_tokens, cache_write_tokens, output_tokens)
                   VALUES('ms-50-rework-20261219-120823-000001.log', 'work', ?, ?, ?, 'agy', 'model-d', 'medium', 0, 160, 160, 0, 0, 0)""",
                (ms_gid, day + 503, day + 533),
            )

            # Scenario B (#162): prior review/fix run touched a.py, then another child ticket (model-c)
            # edits a.py:2, and the next review flags a.py:2 -> must attribute to model-c, NOT model-b.
            self._git(repo, "checkout", "staging")
            self._git(repo, "checkout", "-b", "milestone/gh-o-app-60")

            self._git(repo, "checkout", "-b", "tp/t61")
            (repo / "a.py").write_text("line1 = 1\nline2 = 2\n", encoding="utf-8")
            self._git(repo, "add", "a.py")
            self._git(repo, "commit", "-m", "t61 adds a.py")
            t61_head = self._git(repo, "rev-parse", "HEAD")
            self._git(repo, "checkout", "milestone/gh-o-app-60")
            self._git(repo, "merge", "--no-ff", "tp/t61", "-m", "merge t61")
            m60_h1 = self._git(repo, "rev-parse", "HEAD")

            # Model B fixes line 1 of a.py during milestone rework round 1.
            (repo / "a.py").write_text("line1 = 10\nline2 = 2\n", encoding="utf-8")
            self._git(repo, "add", "a.py")
            self._git(repo, "commit", "-m", "model-b fix a.py line1")

            # Another child ticket T62 (model-c) edits line 2 of a.py -> merged into milestone before review 2.
            self._git(repo, "checkout", "-b", "tp/t62")
            (repo / "a.py").write_text("line1 = 10\nline2 = 42\n", encoding="utf-8")
            self._git(repo, "add", "a.py")
            self._git(repo, "commit", "-m", "t62 updates a.py line2")
            t62_head = self._git(repo, "rev-parse", "HEAD")
            self._git(repo, "checkout", "milestone/gh-o-app-60")
            self._git(repo, "merge", "--no-ff", "tp/t62", "-m", "merge t62")
            m60_h2 = self._git(repo, "rev-parse", "HEAD")

            self._seed_work_ticket(
                "gh:o/app#61", tool="claude", model="model-a", started=day + 600, dur=100.0, new_tokens=400,
                pr_num=61, base="milestone/gh-o-app-60", head_sha=t61_head, merge_sha=m60_h1,
            )
            self._seed_work_ticket(
                "gh:o/app#62", tool="agy", model="model-c", started=day + 700, dur=100.0, new_tokens=400,
                pr_num=62, base="milestone/gh-o-app-60", head_sha=t62_head, merge_sha=m60_h2,
            )

            ms60_gid = "ms:gh:o/app#60:app"
            ms60_pr = "https://github.com/o/app/pull/60"
            self.con.execute("INSERT INTO tickets(gid, key, stage) VALUES(?, 'MS-60', 'done')", (ms60_gid,))
            self.con.execute(
                "INSERT INTO prs(url, ticket_gid, repo, number, base, head_sha, state) VALUES(?, ?, 'app', 60, 'staging', ?, 'MERGED')",
                (ms60_pr, ms60_gid, m60_h2),
            )
            r60_1 = self.con.execute(
                "INSERT INTO reviews(pr_url, ticket_gid, head_sha, verdict, body, created_at, rework_at) "
                "VALUES(?, ?, ?, 'changes', 'fix a.py:1', ?, ?)",
                (ms60_pr, ms60_gid, m60_h1, _iso(day + 800), _iso(day + 802)),
            ).lastrowid
            self.con.execute(
                "INSERT INTO review_findings(review_id, repo, pr_url, head_sha, category, path, summary, created_at) "
                "VALUES(?, 'app', ?, ?, 'boundary', 'a.py', 'line1 bug', ?)",
                (r60_1, ms60_pr, m60_h1, _iso(day + 800)),
            )
            self.con.execute(
                """INSERT INTO metric_agent_runs(
                     log, kind, ticket_gid, started_at, finished_at, tool, model, effort, ultracode,
                     tokens, input_tokens, cache_read_tokens, cache_write_tokens, output_tokens)
                   VALUES('ms-60-rework-20261219-121323-000001.log', 'work', ?, ?, ?, 'codex', 'model-b', 'medium', 0, 100, 100, 0, 0, 0)""",
                (ms60_gid, day + 803, day + 823),
            )
            r60_2 = self.con.execute(
                "INSERT INTO reviews(pr_url, ticket_gid, head_sha, verdict, body, created_at, rework_at) "
                "VALUES(?, ?, ?, 'changes', 'bug at a.py:2', ?, ?)",
                (ms60_pr, ms60_gid, m60_h2, _iso(day + 900), _iso(day + 902)),
            ).lastrowid
            self.con.execute(
                "INSERT INTO review_findings(review_id, repo, pr_url, head_sha, category, path, summary, created_at) "
                "VALUES(?, 'app', ?, ?, 'boundary', 'a.py', 't62 broke line2', ?)",
                (r60_2, ms60_pr, m60_h2, _iso(day + 900)),
            )
            self.con.execute(
                """INSERT INTO metric_agent_runs(
                     log, kind, ticket_gid, started_at, finished_at, tool, model, effort, ultracode,
                     tokens, input_tokens, cache_read_tokens, cache_write_tokens, output_tokens)
                   VALUES('ms-60-rework-20261219-121503-000001.log', 'work', ?, ?, ?, 'agy', 'model-d', 'medium', 0, 180, 180, 0, 0, 0)""",
                (ms60_gid, day + 903, day + 933),
            )

            rep = model_eval_live.live_scorecard(self.con, role="work", days=30, at=NOW)
            by_model = {m["model"]: m for m in rep["models"]}
            # model-b (the prior fix_run model) must NOT be blamed for either Scenario A or Scenario B.
            self.assertEqual(by_model["model-b"]["first_pass_rate"], 1.0)
            self.assertEqual(by_model["model-b"]["new_tokens_mean"], 400.0)
            # Scenario A -> integration bucket gets the 160 tokens / 30s rework.
            self.assertEqual(rep["unattributed"]["integration"], {"count": 1, "new_tokens": 160.0, "duration_s": 30.0})
            # Scenario B -> model-c (child T62) gets blamed for a.py:2 and gets the 180 tokens / 30s rework.
            self.assertEqual(by_model["model-c"]["first_pass_rate"], 0.0)
            self.assertEqual(by_model["model-c"]["new_tokens_mean"], 580.0)
            self.assertEqual(by_model["model-c"]["duration_s_mean"], 130.0)


if __name__ == "__main__":
    unittest.main()
