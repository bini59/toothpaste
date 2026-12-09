import json
import os
import sqlite3
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from ticket_pilot import metrics, metrics_usage
from ticket_pilot.storage import db as storage_db
from ticket_pilot.storage import records
from ticket_pilot.storage import schema

START = metrics_usage.timestamp("2026-11-16T09:00:00Z")


def _write_jsonl(path: Path, rows: list[dict]):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text("".join(json.dumps(r) + "\n" for r in rows), encoding="utf-8")


def _write_claude_run(root: Path, claude_home: Path, name: str, sid: str, *,
                      with_subagent: bool = True, delete_parent: bool = False):
    project_dir = claude_home / "projects" / "work"
    parent_rows = [
        {
            "type": "assistant",
            "timestamp": metrics.iso(START + 5),
            "message": {
                "id": f"m-{sid}-1",
                "usage": {"input_tokens": 200, "cache_read_input_tokens": 100,
                          "cache_creation_input_tokens": 0, "output_tokens": 30},
                "content": (
                    [
                        {"type": "tool_use", "id": f"t-{sid}-1", "name": "Agent", "input": {}},
                        {"type": "tool_use", "id": f"t-{sid}-2", "name": "ns.Task", "input": {}},
                        {"type": "tool_use", "id": f"t-{sid}-3", "name": "Bash", "input": {"command": "ls"}},
                    ] if with_subagent else [
                        {"type": "tool_use", "id": f"t-{sid}-3", "name": "Bash", "input": {"command": "ls"}},
                    ]
                ),
            },
        },
    ]
    parent = project_dir / f"{sid}.jsonl"
    if not delete_parent:
        _write_jsonl(parent, parent_rows)
    if with_subagent:
        _write_jsonl(project_dir / sid / "subagents" / "agent-1.jsonl", [
            {
                "type": "assistant",
                "timestamp": metrics.iso(START + 10),
                "isSidechain": True,
                "message": {
                    "id": f"m-{sid}-sub1",
                    "usage": {"input_tokens": 100, "cache_read_input_tokens": 40,
                              "cache_creation_input_tokens": 10, "output_tokens": 20},
                    "content": [{"type": "text", "text": "done"}],
                },
            },
        ])
    log = root / f"{name}.log"
    log.write_text("", encoding="utf-8")
    Path(f"{log}.exit").write_text("0\n", encoding="utf-8")
    os.utime(f"{log}.exit", (START + 60, START + 60))
    Path(f"{log}.json").write_text(json.dumps({
        "agent": "claude", "cwd": str(root), "session": sid,
        "transcript_home": str(claude_home), "started": START,
    }), encoding="utf-8")
    return log


def _write_codex_run(root: Path, codex_home: Path, name: str, parent_sid: str, child_sid: str | None = None):
    folder = codex_home / "sessions/2026/11/16"
    parent_rows = [
        {"type": "session_meta", "timestamp": metrics.iso(START), "payload": {"id": parent_sid}},
        {
            "type": "response_item", "timestamp": metrics.iso(START + 5),
            "payload": {"type": "function_call", "call_id": "c-sh", "name": "exec_command",
                        "arguments": json.dumps({"cmd": "pwd"})},
        },
    ]
    if child_sid is not None:
        parent_rows.extend([
            {
                "type": "response_item", "timestamp": metrics.iso(START + 6),
                "payload": {"type": "function_call", "call_id": "c-sp", "name": "functions.spawn_agent",
                            "arguments": "{}"},
            },
            {
                "type": "response_item", "timestamp": metrics.iso(START + 7),
                "payload": {"type": "function_call_output", "call_id": "c-sp",
                            "output": json.dumps({"agent_id": child_sid})},
            },
        ])
    parent_rows.append({
        "type": "event_msg", "timestamp": metrics.iso(START + 8),
        "payload": {"type": "token_count", "info": {
            "total_token_usage": {"input_tokens": 400, "cached_input_tokens": 100, "output_tokens": 50},
        }},
    })
    _write_jsonl(folder / f"rollout-2026-11-16T09-00-00-{parent_sid}.jsonl", parent_rows)
    if child_sid is not None:
        _write_jsonl(folder / f"rollout-2026-11-16T09-00-07-{child_sid}.jsonl", [
            {
                "type": "session_meta", "timestamp": metrics.iso(START + 7),
                "payload": {"id": child_sid,
                            "source": {"subagent": {"thread_spawn": {"parent_thread_id": parent_sid}}}},
            },
            {
                "type": "response_item", "timestamp": metrics.iso(START + 10),
                "payload": {"type": "function_call", "call_id": "sub-1", "name": "exec_command",
                            "arguments": json.dumps({"cmd": "ls"})},
            },
            {
                "type": "event_msg", "timestamp": metrics.iso(START + 12),
                "payload": {"type": "token_count", "info": {
                    "total_token_usage": {"input_tokens": 200, "cached_input_tokens": 50, "output_tokens": 25},
                }},
            },
        ])
    log = root / f"{name}.log"
    log.write_text("", encoding="utf-8")
    Path(f"{log}.exit").write_text("0\n", encoding="utf-8")
    os.utime(f"{log}.exit", (START + 60, START + 60))
    Path(f"{log}.json").write_text(json.dumps({
        "agent": "codex", "cwd": str(root), "session": parent_sid,
        "transcript_home": str(codex_home), "started": START,
    }), encoding="utf-8")
    return log


def _write_agy_run(root: Path, agy_home: Path, name: str, parent_sid: str, child_sid: str | None = None):
    tail = Path(".system_generated") / "logs" / "transcript.jsonl"
    parent_rows = [
        {
            "step_index": 1, "type": "PLANNER_RESPONSE", "created_at": metrics.iso(START + 5),
            "input_tokens": 120, "cache_read_tokens": 30, "output_tokens": 15,
            "tool_calls": (
                [{"name": "default_api:invoke_subagent", "args": {}}, {"name": "read_file", "args": {}}]
                if child_sid else [{"name": "read_file", "args": {}}]
            ),
        },
    ]
    if child_sid is not None:
        parent_rows.append({
            "step_index": 2, "type": "GENERIC", "created_at": metrics.iso(START + 6),
            "content": f'Created the following subagent: {{"conversationId": "{child_sid}"}}',
        })
        _write_jsonl(agy_home / "brain" / child_sid / tail, [
            {
                "step_index": 1, "type": "PLANNER_RESPONSE", "created_at": metrics.iso(START + 10),
                "input_tokens": 80, "cache_read_tokens": 20, "output_tokens": 10,
                "tool_calls": [{"name": "run_command", "args": {"CommandLine": "pwd"}}],
            },
        ])
    _write_jsonl(agy_home / "brain" / parent_sid / tail, parent_rows)
    log = root / f"{name}.log"
    log.write_text("", encoding="utf-8")
    Path(f"{log}.conversation").write_text(f"{parent_sid}\n", encoding="utf-8")
    Path(f"{log}.exit").write_text("0\n", encoding="utf-8")
    os.utime(f"{log}.exit", (START + 60, START + 60))
    Path(f"{log}.json").write_text(json.dumps({
        "agent": "agy", "cwd": str(root), "transcript_home": str(agy_home), "started": START,
    }), encoding="utf-8")
    return log


class MetricsUsageSubagentTests(unittest.TestCase):
    def setUp(self):
        self.con = sqlite3.connect(":memory:")
        self.con.row_factory = sqlite3.Row
        self.con.executescript(schema.SCHEMA)
        storage_db._migrate(self.con)
        self.addCleanup(self.con.close)

    def test_migration_adds_subagent_columns_with_rollback_compatibility(self):
        for column in ("subagent_calls", "subagent_tokens"):
            self.con.execute(f"ALTER TABLE metric_agent_runs DROP COLUMN {column}")
        self.con.execute("INSERT INTO metric_agent_runs(log,kind,started_at,finished_at,tokens) VALUES('a','work',4,5,100)")
        storage_db._migrate(self.con)
        row = self.con.execute("SELECT * FROM metric_agent_runs WHERE log='a'").fetchone()
        self.assertEqual((row["tokens"], row["subagent_calls"], row["subagent_tokens"]), (100, None, None))
        # Rollback: older code writing without subagent columns still works.
        self.con.execute("""UPDATE metric_agent_runs SET started_at=?,finished_at=?,tool=?,tokens=?,tool_calls=?,
                            help_calls=?,dev_calls=?,wait_calls=?,input_tokens=?,cache_read_tokens=?,
                            cache_write_tokens=?,output_tokens=? WHERE log=?""",
                         (4, 5, "codex", 100, 1, 0, 0, 0, 80, 10, 0, 10, "a"))
        row = self.con.execute("SELECT * FROM metric_agent_runs WHERE log='a'").fetchone()
        self.assertEqual((row["tokens"], row["subagent_calls"], row["subagent_tokens"]), (100, None, None))

    def test_collect_subagent_calls_and_tokens_across_three_vendors(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            claude_log = _write_claude_run(root, root / "claude", "claude-sub", "claude-sid-1", with_subagent=True)
            claude_zero = _write_claude_run(root, root / "claude", "claude-zero", "claude-sid-2", with_subagent=False)
            codex_log = _write_codex_run(
                root, root / "codex", "codex-sub",
                "11111111-1111-4111-8111-111111111111",
                "22222222-2222-4222-8222-222222222222",
            )
            agy_log = _write_agy_run(
                root, root / "agy", "agy-sub",
                "33333333-3333-4333-8333-333333333333",
                "44444444-4444-4444-8444-444444444444",
            )
            missing_log = root / "missing.log"
            missing_log.write_text("", encoding="utf-8")
            Path(f"{missing_log}.exit").write_text("0\n", encoding="utf-8")
            os.utime(f"{missing_log}.exit", (START + 60, START + 60))
            Path(f"{missing_log}.json").write_text(json.dumps({
                "agent": "claude", "cwd": str(root), "session": "no-such-sid",
                "transcript_home": str(root / "claude"), "started": START,
            }), encoding="utf-8")

            for log in (claude_log, claude_zero, codex_log, agy_log, missing_log):
                self.con.execute("INSERT INTO metric_agent_runs(log,kind,started_at) VALUES(?,'work',?)",
                                 (str(log), START))
            records.meta_set(self.con, "metrics_history_discovered", True)
            self.assertEqual(metrics_usage.collect(self.con), 5)

            rows = {
                Path(r["log"]).stem: (r["tool"], r["tokens"], r["tool_calls"], r["subagent_calls"], r["subagent_tokens"])
                for r in self.con.execute("SELECT * FROM metric_agent_runs")
            }
            self.assertEqual(rows, {
                "claude-sub": ("claude", 500, 3, 2, 170),
                "claude-zero": ("claude", 330, 1, 0, 0),
                "codex-sub": ("codex", 675, 3, 1, 225),
                "agy-sub": ("agy", 275, 3, 1, 110),
                "missing": ("claude", None, None, None, None),
            })

    def test_subagent_backfill_runs_once_and_updates_codex_consistently(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            claude_ok = _write_claude_run(root, root / "claude", "claude-ok", "claude-bf-1", with_subagent=True)
            claude_partial = _write_claude_run(root, root / "claude", "claude-partial", "claude-bf-2",
                                               with_subagent=True, delete_parent=True)
            agy_zero = _write_agy_run(root, root / "agy", "agy-zero",
                                      "55555555-5555-4555-8555-555555555555", None)
            codex_work = _write_codex_run(
                root, root / "codex", "codex-work",
                "66666666-6666-4666-8666-666666666666",
                "77777777-7777-4777-8777-777777777777",
            )
            codex_review = _write_codex_run(
                root, root / "codex", "codex-review",
                "88888888-8888-4888-8888-888888888888",
                "99999999-9999-4999-8999-999999999999",
            )
            no_transcript = root / "no-transcript.log"
            no_transcript.write_text("", encoding="utf-8")
            Path(f"{no_transcript}.json").write_text(json.dumps({
                "agent": "claude", "cwd": str(root), "session": "missing-sid",
                "transcript_home": str(root / "claude"), "started": START,
            }), encoding="utf-8")
            no_meta = root / "no-meta.log"
            no_meta.write_text("", encoding="utf-8")
            Path(f"{no_meta}.json").write_text(json.dumps({"agent": "claude", "cwd": str(root)}), encoding="utf-8")

            self.con.executemany("""INSERT INTO metric_agent_runs(
                                      log,kind,ticket_gid,started_at,finished_at,tool,tokens,tool_calls,
                                      help_calls,dev_calls,wait_calls,
                                      input_tokens,cache_read_tokens,cache_write_tokens,output_tokens)
                                    VALUES(?,?,?,?,?,?,?,?,0,0,0,?,?,?,?)""", [
                (str(claude_ok), "work", "t1", START, START + 60, "claude", 500, 3, 300, 140, 10, 50),
                (str(claude_partial), "work", "t2", START, START + 60, "claude", 500, 3, 300, 140, 10, 50),
                (str(agy_zero), "work", "t3", START, START + 60, "agy", 165, 1, 120, 30, 0, 15),
                # Pre-TOOTHPASTE-160 Codex runs: parent rollout tokens only (450 = 300 + 100 + 0 + 50, 2 tools)
                (str(codex_work), "work", "t4", START, START + 60, "codex", 450, 2, 300, 100, 0, 50),
                (str(codex_review), "review", None, START, START + 60, "codex", 450, 2, 300, 100, 0, 50),
                (str(no_transcript), "work", "t5", START, START + 60, "claude", 100, 1, 80, 10, 0, 10),
                (str(no_meta), "work", "t6", START, START + 60, "claude", 100, 1, 80, 10, 0, 10),
            ])
            self.con.execute("INSERT INTO metric_review_starts VALUES(?,?,?)", (str(codex_review), START + 1, "t4"))
            self.con.execute("INSERT INTO metric_review_tokens VALUES(?,?,?,450)", (str(codex_review), "t4", START))
            self.con.execute("INSERT INTO metric_review_token_split VALUES(?,?,300,100,0,50)", (str(codex_review), "t4"))
            records.meta_set(self.con, "metrics_history_discovered", True)
            records.meta_set(self.con, metrics_usage.BACKFILL, 1)
            records.meta_set(self.con, metrics_usage.AGY_BACKFILL, 1)

            self.assertEqual(metrics_usage.collect(self.con), 6)
            self.assertTrue(records.meta_get(self.con, metrics_usage.SUBAGENT_BACKFILL))
            self.assertEqual(records.meta_get(self.con, metrics_usage.SUBAGENT_RETRY), [])

            rows = {
                Path(r["log"]).stem: (
                    r["tokens"], r["tool_calls"],
                    r["input_tokens"], r["cache_read_tokens"], r["cache_write_tokens"], r["output_tokens"],
                    r["subagent_calls"], r["subagent_tokens"],
                )
                for r in self.con.execute("SELECT * FROM metric_agent_runs")
            }
            self.assertEqual(rows, {
                "claude-ok": (500, 3, 300, 140, 10, 50, 2, 170),
                # Partial transcript (parent deleted) must not overwrite earlier totals or write partial subagent stats
                "claude-partial": (500, 3, 300, 140, 10, 50, None, None),
                "agy-zero": (165, 1, 120, 30, 0, 15, 0, 0),
                # Codex parent+child: 450 + 225 = 675, split updated to (450, 150, 0, 75), tool_calls updated to 3
                "codex-work": (675, 3, 450, 150, 0, 75, 1, 225),
                "codex-review": (675, 3, 450, 150, 0, 75, 1, 225),
                "no-transcript": (100, 1, 80, 10, 0, 10, None, None),
                "no-meta": (100, 1, 80, 10, 0, 10, None, None),
            })
            # Review token share and split updated consistently with Codex child rollout
            share = self.con.execute("""
                SELECT r.tokens, s.input_tokens, s.cache_read_tokens, s.cache_write_tokens, s.output_tokens
                FROM metric_review_tokens r
                JOIN metric_review_token_split s USING (log, ticket_gid)
                WHERE r.log=?""", (str(codex_review),)).fetchone()
            self.assertEqual(tuple(share), (675, 450, 150, 0, 75))

            # Once per DB: resetting subagent_calls does not trigger another backfill.
            self.con.execute("UPDATE metric_agent_runs SET subagent_calls=NULL WHERE log=?", (str(claude_ok),))
            with patch.object(metrics_usage, "measure", side_effect=AssertionError):
                self.assertEqual(metrics_usage.collect(self.con), 0)

    def test_subagent_backfill_waits_for_zst_decoder_without_blocking_other_runs(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            codex_home = root / "codex"
            folder = codex_home / "sessions/2026/11/16"
            folder.mkdir(parents=True)
            zst_sid = "aaaaaaaa-1111-4111-8111-111111111111"
            (folder / f"rollout-2026-11-16T09-00-00-{zst_sid}.jsonl.zst").write_bytes(b"not zstd")
            zst_log = root / "zst.log"
            zst_log.write_text("", encoding="utf-8")
            Path(f"{zst_log}.json").write_text(json.dumps({
                "agent": "codex", "cwd": str(root), "session": zst_sid,
                "transcript_home": str(codex_home), "started": START + 100,
            }), encoding="utf-8")
            plain_log = _write_codex_run(
                root, codex_home, "plain",
                "bbbbbbbb-1111-4111-8111-111111111111", None,
            )
            self.con.executemany("""INSERT INTO metric_agent_runs(
                                      log,kind,started_at,finished_at,tool,tokens,tool_calls,
                                      input_tokens,cache_read_tokens,cache_write_tokens,output_tokens)
                                    VALUES(?,'work',?,?,'codex',450,1,300,100,0,50)""", [
                (str(zst_log), START + 100, START + 160),
                (str(plain_log), START, START + 60),
            ])
            records.meta_set(self.con, "metrics_history_discovered", True)
            records.meta_set(self.con, metrics_usage.BACKFILL, 1)
            records.meta_set(self.con, metrics_usage.AGY_BACKFILL, 1)

            with patch.object(metrics_usage.codex, "_zstd", None), patch.dict(os.environ, {"PATH": str(root)}):
                self.assertEqual(metrics_usage.collect(self.con), 1)

            rows = {
                Path(r["log"]).stem: (r["subagent_calls"], r["subagent_tokens"])
                for r in self.con.execute("SELECT log,subagent_calls,subagent_tokens FROM metric_agent_runs")
            }
            self.assertEqual(rows, {"zst": (None, None), "plain": (0, 0)})
            self.assertEqual(records.meta_get(self.con, metrics_usage.SUBAGENT_RETRY), [str(zst_log)])
            self.assertIn(str(zst_log), records.meta_get(self.con, metrics_usage.DECODER_WAITS) or {})


if __name__ == "__main__":
    unittest.main()
