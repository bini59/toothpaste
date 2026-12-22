import json
import os
import sqlite3
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from ticket_pilot import chat_usage, metrics, metrics_usage, update
from ticket_pilot.storage import db as storage_db
from ticket_pilot.storage import records
from ticket_pilot.storage import schema

MONDAY = "2026-11-16T00:00:00Z"


class MetricsTests(unittest.TestCase):
    def setUp(self):
        self.con = sqlite3.connect(":memory:")
        self.con.row_factory = sqlite3.Row
        self.con.executescript(schema.SCHEMA)
        storage_db._migrate(self.con)
        self.addCleanup(self.con.close)

    def pr(self, gid, prod, *, base="main", created=None, merged=None, url=None):
        self.con.execute("""INSERT INTO prs(url,ticket_gid,repo,number,base,created_at,merged_at,prod_at)
                            VALUES(?,?,'repo',1,?,?,?,?)""", (url or gid, gid, base, created, merged, prod))

    def event(self, gid, kind, ts, message=None):
        return self.con.execute("INSERT INTO events(ticket_gid,kind,ts,message) VALUES(?,?,?,?)",
                                (gid, kind, ts, message)).lastrowid

    def test_production_cohort_and_interventions(self):
        before = "2026-11-16T03:30:00Z"
        prod = "2026-11-17T02:00:00+00:00"
        for gid in ("clean", "future", "legacy", "inbox", "timeout", *metrics.INTERVENTIONS):
            self.pr(gid, prod)
        self.pr("clean", "2026-11-19T00:00:00Z", url="second-pr")
        for kind in metrics.INTERVENTIONS:
            self.event(kind, kind, before)
        self.event("clean", "rework", before)
        self.event("clean", "reply", before, "clean: BLOCKED answer cleared")
        self.event("future", "review_override", "2026-11-18T00:00:00+00:00")
        self.con.execute("""INSERT INTO runs(ticket_gid,ws_status,ws_comment,updated_at)
                            VALUES('legacy','todo','Blocked: please check',?),
                                  ('timeout','todo','BLOCKED: agent exited (code 1) without marking the PR ready; log x',?)""",
                         (before, before))
        self.con.executemany("""INSERT INTO notifications(ts,kind,ticket_gid,body,read_at)
                             VALUES(?,'blocked',?,?,?)""",
                             [(before, "inbox", "old BLOCKED report", prod),
                              (before, "timeout", "agent exited without marking the PR ready; log x", prod)])
        data = metrics.report(self.con, at=metrics_usage.timestamp("2026-11-22T00:00:00Z"))
        self.assertEqual(data["weeks"][-1]["start"], metrics.iso(metrics_usage.timestamp(MONDAY)))
        self.assertEqual(data["period"]["values"]["intervention_free"], {"value": 3 / 11, "n": 11})

    def test_weekly_diagnostics_and_marker_windows(self):
        mark = metrics_usage.timestamp(MONDAY)
        day = 86400
        self.con.execute("INSERT INTO metric_markers(at,label,kind) VALUES(?,'baseline','manual')", (mark,))
        self.pr("staging", MONDAY, base="preprod", created="2026-11-15T00:00:00Z", merged="2026-11-15T12:00:00Z")
        self.pr("milestone", "2026-11-16T08:00:00Z", base="milestone/7", created=MONDAY, merged="2026-11-16T04:00:00Z")
        self.pr("main", "2026-11-16T18:00:00Z", created=MONDAY, merged="2026-11-16T14:00:00Z")
        self.pr("main2", "2026-11-16T20:00:00Z", created=MONDAY, merged="2026-11-16T16:00:00Z")
        self.pr("left-edge", metrics.iso(mark - 14 * day))
        self.pr("right-edge", metrics.iso(mark + 14 * day))
        self.pr("outside", metrics.iso(mark - 14 * day - 1))
        self.con.executemany("""INSERT INTO reviews(pr_url,ticket_gid,verdict,source,manual,created_at,rework_at)
                               VALUES(?,?,?,?,?,?,?)""", [
            ("main", "main", "changes", "check", 0, MONDAY, MONDAY),
            ("main", "main", "approve", None, 0, "2026-11-16T02:00:00Z", None),
            ("main2", "main2", "changes", None, 1, MONDAY, None),
            ("main2", "main2", "changes", None, 0, "2026-11-16T01:00:00Z", MONDAY),
            ("main2", "main2", "approve", None, 0, "2026-11-16T05:00:00Z", None),
        ])
        self.event("main2", "rework_cap", MONDAY, "main2: PR #1 still needs changes after 3 rounds")
        self.event("main", "error", MONDAY, "repeat")
        self.event("main2", "error", "2026-11-16T04:00:00Z", "repeat")
        self.event("main2", "error", "2026-11-17T04:00:00Z", "another")
        self.event("main2", "conflict_rework", MONDAY)
        exit_event = self.event("main", "agent_exit", MONDAY)
        self.event("main2", "agent_timeout", MONDAY)
        self.con.execute("""INSERT INTO metric_agent_runs(log,kind,ticket_gid,started_at,finished_at,has_ws_set,exit_event,
                            tool,tokens,tool_calls,help_calls,dev_calls,wait_calls,
                            input_tokens,cache_read_tokens,cache_write_tokens,output_tokens)
                            VALUES('work.log','work','main',?,?,0,?,'claude',3130,4,1,2,0,5,3000,100,25),
                                  ('after.log','work','main',?,?,1,NULL,'codex',900,8,0,1,1,800,0,0,100)""",
                         (mark, mark + 1, exit_event, mark + day, mark + day))
        # Measured before the token split and the session file is gone: only the total, left out of the token metrics
        self.con.execute("""INSERT INTO metric_agent_runs(log,kind,ticket_gid,started_at,tool,tokens)
                            VALUES('legacy.log','work','main',?,'claude',99999)""", (mark,))
        self.con.execute("INSERT INTO metric_agent_runs(log,kind,tool) VALUES('review.log','review','codex')")
        self.con.execute("INSERT INTO metric_review_tokens VALUES('review.log','main',?,570)", (mark,))
        self.con.execute("INSERT INTO metric_review_token_split VALUES('review.log','main',50,500,0,20)")
        rules = {"repo": {"staging": {"branch": "preprod"}}}
        report = metrics.report(self.con, mark_id=1, at=mark + 20 * day, rules=rules)
        before, after = report["comparison"]["before"], report["comparison"]["after"]
        self.assertEqual(before["start"], metrics.iso(mark - 14 * day))
        self.assertEqual(before["end"], after["start"])
        self.assertEqual(after["end"], metrics.iso(mark + 14 * day))
        self.assertEqual(before["values"]["intervention_free"]["n"], 1)
        self.assertEqual(after["values"]["intervention_free"]["n"], 4)
        values = after["values"]
        for key, value, n in (
            ("first_review_approval", 0.5, 2), ("rework_rounds", 0.5, 2),
            ("pr_to_merge_main", 15, 2), ("pr_to_merge_milestone", 4, 1),
            ("merge_to_prod_staging", 12, 1), ("merge_to_prod_main", 4, 2),
            ("tools_per_run", 6, 2), ("help_calls", 1, 2), ("dev_calls", 3, 2), ("wait_calls", 1, 2),
            ("errors", 2, 3), ("missing_ws_set", 2, 2), ("conflict_rework", 1, 1),
            ("tokens_per_ticket", 200, 1), ("cache_read_per_ticket", 3500, 1),
        ):
            self.assertEqual(values[key], {"value": value, "n": n}, key)
        self.assertEqual(after["token_sources"], ["claude", "codex"])
        self.assertEqual((after["token_runs"], after["linked_runs"]), (2, 3))
        # "main" started with Claude, so its ticket and PR metrics are Claude's; each run keeps its own tool.
        for key, value, n in (
            ("intervention_free_claude", 1, 1), ("intervention_free_codex", None, 0),
            ("tokens_per_ticket_claude", 200, 1), ("tokens_per_ticket_codex", None, 0),
            ("cache_read_per_ticket_claude", 3500, 1), ("cache_read_per_ticket_codex", None, 0),
            ("first_review_approval_claude", 1, 1), ("first_review_approval_codex", None, 0),
            ("pr_to_merge_main_claude", 14, 1), ("pr_to_merge_main_codex", None, 0),
            ("tools_per_run_claude", 4, 1), ("tools_per_run_codex", 8, 1),
            ("dev_calls_claude", 2, 1), ("wait_calls_codex", 1, 1),
            ("missing_ws_set_claude", 1, 1), ("missing_ws_set_codex", 0, 1),
        ):
            self.assertEqual(values[key], {"value": value, "n": n}, key)
        self.assertEqual(after["tools"]["claude"], {"token_sources": ["claude", "codex"], "token_runs": 2, "linked_runs": 3,
                                                    "execution_count": 1, "work_execution_count": 1})
        self.assertEqual(after["tools"]["codex"]["execution_count"], 1)
        first_week = next(week for week in report["weeks"] if week["start"] == metrics.iso(mark))
        prev_week = next(week for week in report["weeks"] if week["end"] == metrics.iso(mark))
        self.assertEqual(first_week["values"]["first_review_approval"], {"value": 0.5, "n": 2})
        self.assertEqual(first_week["values"]["errors"], {"value": 2, "n": 3})
        self.assertEqual(prev_week["values"]["pr_to_merge_staging"], {"value": 12, "n": 1})
        partial = metrics.report(self.con, mark_id=1, at=mark + day)["comparison"]
        self.assertFalse(partial["complete"])
        self.assertEqual(partial["before"]["start"], metrics.iso(mark - day))
        self.assertEqual(partial["after"]["end"], metrics.iso(mark + day))
        self.assertIsNone(metrics.report(self.con, mark_id=1, at=mark)["comparison"]["after"]["values"]["errors"]["value"])
        with self.assertRaises(ValueError):
            metrics.report(self.con, days=0)

    def test_tokens_split_into_execution_and_verification(self):
        start = metrics_usage.timestamp(MONDAY)
        day = 86400
        self.pr("c", metrics.iso(start + 3 * day))
        self.pr("x", metrics.iso(start + 3 * day))
        self.pr("none", metrics.iso(start + 3 * day))
        # Token metrics count input + cache write + output (TOOTHPASTE-123): all of `tokens` is input here, so the
        # values stay; cache reads are left out of both stages.
        self.con.executemany("""INSERT INTO metric_agent_runs(log,kind,ticket_gid,started_at,finished_at,tool,tokens,
                               input_tokens,cache_read_tokens,cache_write_tokens,output_tokens)
                               VALUES(?,?,?,?,?,?,?7,?7,0,0,0)""", [
            ("c1.log", "work", "c", start, start + 1, "claude", 300),
            ("c2.log", "work", "c", start + day, start + day, "codex", 100),  # rework with the other tool
            ("x1.log", "work", "x", start, start + 1, "codex", 500),
            ("late.log", "work", "x", start + 4 * day, start + 4 * day, "codex", 9999),  # after production
            ("none.log", "work", "none", start, start + 1, "claude", None),
            ("review.log", "review", None, start, start + 2 * day, "codex", 400),
        ])
        self.con.executemany("INSERT INTO metric_review_tokens VALUES('review.log',?,?,?)",
                             [("c", start + 2 * day, 1100), ("x", start + 2 * day, 0)])
        self.con.executemany("INSERT INTO metric_review_token_split VALUES('review.log',?,?,?,?,?)",
                             [("c", 60, 1000, 10, 30), ("x", 0, 0, 0, 0)])
        values = metrics.report(self.con, at=start + 5 * day)["weeks"][-1]["values"]
        expected = {
            "work_tokens": (900, 2), "review_tokens": (100, 2), "review_token_share": (0.1, 2),
            "work_tokens_per_ticket": (450, 2), "review_tokens_per_ticket": (50, 2), "tokens_per_ticket": (500, 2),
            # Per tool, a ticket counts under the tool of its first work run (c: Claude, even its Codex rework).
            "work_tokens_claude": (400, 1), "review_tokens_claude": (100, 1), "review_token_share_claude": (0.2, 1),
            "work_tokens_codex": (500, 1), "review_tokens_codex": (0, 1), "review_token_share_codex": (0.0, 1),
        }
        for key, (value, n) in expected.items():
            self.assertEqual(values[key], {"value": value, "n": n}, key)
        empty = metrics.report(self.con, at=start + 5 * day)["weeks"][0]["values"]
        self.assertEqual(empty["review_token_share"], {"value": None, "n": 0})
        self.assertEqual(empty["work_tokens"], {"value": None, "n": 0})

    def test_token_split_leaves_out_tickets_with_one_stage_unreadable(self):
        start = metrics_usage.timestamp(MONDAY)
        day = 86400
        for gid in ("ok", "noreview", "nowork"):
            self.pr(gid, metrics.iso(start + 3 * day))
        self.con.executemany("""INSERT INTO metric_agent_runs(log,kind,ticket_gid,started_at,finished_at,tool,tokens,
                               input_tokens,cache_read_tokens,cache_write_tokens,output_tokens)
                               VALUES(?,?,?,?,?,?,?7,?8,?9,0,0)""", [
            ("ok.log", "work", "ok", start, start + 1, "codex", 600, 600, 0),
            ("nr.log", "work", "noreview", start, start + 1, "codex", 600, 600, 0),
            ("nw.log", "work", "nowork", start, start + 1, "claude", 500, None, None),  # measured before the split
            ("review.log", "review", None, start, start + 2 * day, "codex", 900, 900, 0),
        ])
        self.con.executemany("INSERT INTO metric_review_tokens VALUES('review.log',?,?,?)",
                             [("ok", start + 2 * day, 200), ("noreview", start + 2 * day, 3200),
                              ("nowork", start + 2 * day, 300)])
        # noreview's share has no split: its verification tokens are unknown, not 0.
        self.con.executemany("INSERT INTO metric_review_token_split VALUES('review.log',?,?,?,?,?)",
                             [("ok", 200, 0, 0, 0), ("nowork", 300, 0, 0, 0)])
        values = metrics.report(self.con, at=start + 5 * day)["weeks"][-1]["values"]
        expected = {
            "work_tokens": (600, 1), "review_tokens": (200, 1), "review_token_share": (0.25, 1),
            "review_tokens_codex": (200, 1), "review_token_share_codex": (0.25, 1),
            "work_tokens_claude": (None, 0), "review_token_share_claude": (None, 0),
            # The cache-excluded total still averages every ticket with some readable usage.
            "tokens_per_ticket": (round((800 + 600 + 300) / 3, 3), 3),
        }
        for key, (value, n) in expected.items():
            self.assertEqual(values[key], {"value": value, "n": n}, key)

    def test_review_without_a_stored_token_share_leaves_the_split(self):
        """A review known from its start or saved review whose share is not measured yet (e.g. waiting for a decoder)
        is unknown usage, not a measured 0% verification."""
        start = metrics_usage.timestamp(MONDAY)
        day = 86400
        for gid in ("started", "saved"):
            self.pr(gid, metrics.iso(start + 3 * day))
            self.con.execute("""INSERT INTO metric_agent_runs(log,kind,ticket_gid,started_at,finished_at,tool,tokens,
                                input_tokens,cache_read_tokens,cache_write_tokens,output_tokens)
                                VALUES(?,'work',?,?,?,'codex',600,600,0,0,0)""", (f"{gid}.log", gid, start, start + 1))
        self.con.execute("INSERT INTO metric_agent_runs(log,kind,started_at,tool) VALUES('review.log','review',?,'codex')",
                         (start + day,))
        self.con.execute("INSERT INTO metric_review_starts VALUES('review.log',?,'started')", (start + day + 5,))
        self.con.execute("INSERT INTO reviews(pr_url,ticket_gid,created_at,agent_log) VALUES('saved','saved',?,'review.log')",
                         (metrics.iso(start + day + 50),))
        week = metrics.report(self.con, at=start + 5 * day)["weeks"][-1]
        self.assertEqual(week["values"]["review_token_share"], {"value": None, "n": 0})
        self.assertEqual(week["values"]["review_token_share_codex"], {"value": None, "n": 0})
        self.assertEqual((week["token_runs"], week["linked_runs"]), (2, 4))
        self.assertEqual(week["values"]["tokens_per_ticket"], {"value": 600, "n": 2})
        # once the shares are stored, both tickets enter the split
        self.con.executemany("INSERT INTO metric_review_tokens VALUES('review.log',?,?,200)",
                             [("started", start + day), ("saved", start + day + 10)])
        self.con.executemany("INSERT INTO metric_review_token_split VALUES('review.log',?,200,0,0,0)",
                             [("started",), ("saved",)])
        week = metrics.report(self.con, at=start + 5 * day)["weeks"][-1]
        self.assertEqual(week["values"]["review_token_share"], {"value": 0.25, "n": 2})
        self.assertEqual((week["token_runs"], week["linked_runs"]), (4, 4))

    def test_active_time_stays_while_tokens_wait_for_a_decoder(self):
        """A finished Codex run without tokens keeps its time (and sample) while its compressed rollout waits."""
        start = metrics_usage.timestamp(MONDAY)
        sid = "a1234567-1234-abcd-1234-a123456789ab"
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            codex_home = root / "codex"
            folder = codex_home / "sessions/2026/11/16"
            folder.mkdir(parents=True)
            (folder / f"rollout-2026-11-16T00-00-00-{sid}.jsonl.zst").write_bytes(b"not zstd")
            for name in ("old", "new"):
                log = root / f"{name}.log"
                log.write_text("")
                Path(f"{log}.exit").write_text("0\n")
                os.utime(f"{log}.exit", (start + 300, start + 300))
                Path(f"{log}.json").write_text(json.dumps({
                    "agent": "codex", "cwd": str(root), "session": sid, "transcript_home": str(codex_home),
                    "started": start}))
            self.pr("t", metrics.iso(start + 86400))
            # "old": measured before .jsonl.zst was read (5 minutes, no tokens); "new": not measured yet
            self.con.execute("""INSERT INTO metric_agent_runs(log,kind,ticket_gid,started_at,finished_at,tool)
                                VALUES(?,'work','t',?,?,'codex')""", (str(root / "old.log"), start, start + 300))
            self.con.execute("INSERT INTO metric_agent_runs(log,kind,ticket_gid) VALUES(?,'work','t')",
                             (str(root / "new.log"),))
            records.meta_set(self.con, "metrics_history_discovered", True)
            with patch.object(metrics_usage.codex, "_zstd", None), patch.dict(os.environ, {"PATH": str(root)}):
                for _ in range(2):
                    metrics_usage.collect(self.con)
                    data = metrics.report(self.con, at=start + 2 * 86400)
                    values = data["weeks"][-1]["values"]
                    self.assertEqual(values["work_minutes_run_mean"], {"value": 5.0, "n": 2})
                    self.assertEqual(values["work_minutes_run_mean_codex"], {"value": 5.0, "n": 2})
                    self.assertEqual(values["tokens_per_ticket"], {"value": None, "n": 0})
                    self.assertEqual(data["pending"], 2)  # both still wait for their tokens

    def test_tool_split_uses_first_recorded_work_run_and_keeps_events_in_totals(self):
        start = metrics_usage.timestamp(MONDAY)
        hour = 3600
        # "unknown" started with an unreadable log and was retried with Codex: totals only. "nostart" has a first run
        # without a recorded start, so its first recorded run (Codex) decides. "mixed" started with Codex and had its
        # conflict fixed by Claude; "orphan" is a Claude ticket with an exit event no run links to.
        for gid in ("unknown", "nostart", "mixed", "orphan"):
            self.pr(gid, metrics.iso(start + 10 * hour))
        # Token metrics read the split columns (TOOTHPASTE-123): all of `tokens` is input here, so the values stay.
        self.con.executemany("""INSERT INTO metric_agent_runs(log,kind,ticket_gid,started_at,finished_at,has_ws_set,tool,
                                tokens,input_tokens,cache_read_tokens,cache_write_tokens,output_tokens)
                                VALUES(?,'work',?,?,?,?,?,?7,?7,0,0,0)""", [
            ("u1.log", "unknown", start, start + 1, 1, None, None),
            ("u2.log", "unknown", start + hour, start + hour + 1, 1, "codex", 500),
            ("n1.log", "nostart", None, start + 1, 1, "claude", 400),
            ("n2.log", "nostart", start + hour, start + hour + 1, 1, "codex", 400),
            ("m1.log", "mixed", start, start + 1, 1, "codex", 100),
            ("m2-conflict.log", "mixed", start + 2 * hour, start + 2 * hour + 1, 0, "claude", 300),
            ("o1.log", "orphan", start, start + 1, 1, "claude", 50),
        ])
        self.event("mixed", "conflict_rework", metrics.iso(start + 2 * hour + 5))
        self.event("mixed", "error", metrics.iso(start + 2 * hour + 6), "boom")
        self.event("orphan", "agent_exit", metrics.iso(start + 3 * hour))
        values = metrics.report(self.con, at=start + 86400)["period"]["values"]
        for key, value, n in (
            ("intervention_free", 1, 4), ("intervention_free_claude", 1, 1), ("intervention_free_codex", 1, 2),
            ("tokens_per_ticket_claude", 50, 1), ("tokens_per_ticket_codex", 600, 2),
            ("conflict_rework", 1, 1), ("errors", 1, 1),
            # Tracked runs split by their own tool; the exit event no run links to only counts in the totals.
            ("missing_ws_set", 2, 7), ("missing_ws_set_claude", 1, 3), ("missing_ws_set_codex", 0, 3),
        ):
            self.assertEqual(values[key], {"value": value, "n": n}, key)
        for tool in metrics.TOOLS:
            self.assertNotIn(f"conflict_rework_{tool}", values)
            self.assertNotIn(f"errors_{tool}", values)

    def test_missing_ws_set_distinguishes_untracked_history_from_a_measured_zero(self):
        start = metrics_usage.timestamp(MONDAY)
        week = 7 * 86400
        self.con.execute("INSERT INTO metric_markers(at,label,kind) VALUES(?,'tracking','manual')", (start,))
        self.con.executemany("""INSERT INTO metric_agent_runs(log,kind,finished_at,has_ws_set)
                               VALUES(?,?,?,?)""", [
            ("legacy.log", "work", start - 1, None),
            ("tracked.log", "work", start + 1, 1),
            ("review.log", "review", start + 2, None),
        ])
        self.event("ticket", "agent_exit", metrics.iso(start - week - 1))
        report = metrics.report(self.con, mark_id=1, days=7, at=start + week)
        before, after = report["comparison"]["before"], report["comparison"]["after"]
        self.assertEqual(before["values"]["missing_ws_set"], {"value": None, "n": 0})
        self.assertEqual(before["work_execution_count"], 1)
        self.assertEqual(after["values"]["missing_ws_set"], {"value": 0, "n": 1})
        self.assertEqual(after["work_execution_count"], 1)
        legacy_exit_week = next(row for row in report["weeks"] if row["end"] == metrics.iso(start - week))
        self.assertEqual(legacy_exit_week["values"]["missing_ws_set"], {"value": 1, "n": 0})

    def test_version_markers_wait_for_success_and_deduplicate(self):
        with tempfile.TemporaryDirectory() as tmp, patch.object(update, "current", return_value="v1.2.3") as current:
            root = Path(tmp)
            (root / "data").mkdir()
            pending = root / "data/update.pending"
            pending.touch()
            update.record_installed(self.con, root)
            pending.unlink()
            update.record_installed(self.con, root)
            update.record_installed(self.con, root)
            metrics.create_marker(self.con, "  프롬프트 수정  ")
            current.return_value = "v1.2.4-2-gabc"
            update.record_installed(self.con, root)
            current.return_value = "v1.2.4"
            update.record_installed(self.con, root)
        self.assertEqual([tuple(r) for r in self.con.execute("SELECT label,kind FROM metric_markers ORDER BY id")],
                         [("v1.2.3", "version"), ("프롬프트 수정", "manual"), ("v1.2.4", "version")])
        with self.assertRaises(SystemExit):
            metrics.create_marker(self.con, "a\nb")

    def test_transcript_backfill_and_review_shares_are_collected_once(self):
        session = "a1234567-1234-abcd-1234-a123456789ab"
        start = metrics_usage.timestamp("2020-01-06T12:00:00Z")
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            wt = root / "ticket-1"
            logs = root / "agents"
            logs.mkdir()

            def log_record(tag, agent, cwd, directory, *, has_session=True):
                log = logs / f"{tag}-20200106-120000-000000.log"
                log.write_text(f"OpenAI Codex v0.172.0\n--------\nsession id: {session}\n--------\n")
                Path(f"{log}.json").write_text(json.dumps({
                    "agent": agent, "cwd": str(cwd), "started": start,
                    "session": session if has_session else None, "transcript_home": str(directory),
                }))
                exit_file = Path(f"{log}.exit")
                exit_file.touch()
                os.utime(exit_file, (start + 60, start + 60))
                return log

            claude_home = root / "claude"
            work = log_record("ticket-1-rework", "claude", wt, claude_home)
            project = claude_home / "projects" / "shortened-project-path"
            project.mkdir(parents=True)
            claude = project / f"{session}.jsonl"

            def response(at, msg, tool_id, command, *, sidechain=False, counts):
                call = {"type": "tool_use", "id": tool_id, "name": "Bash", "input": {"command": command}}
                return {"type": "assistant", "timestamp": metrics.iso(start + at), "isSidechain": sidechain,
                        "message": {"id": msg, "content": [call],
                                    "usage": dict(zip(chat_usage.FIELDS, counts))}}

            assistant = response(10, "msg", "tool-1", "bin/tp screenshot --help; sleep 3", counts=(10, 40, 30, 5))
            inline = response(15, "inline", "tool-2", "ls", sidechain=True, counts=(7, 3, 2, 4))
            child = response(25, "child", "tool-3", "npm run dev; sleep 1", sidechain=True, counts=(13, 17, 19, 2))
            claude.write_text("\n".join(map(json.dumps, [
                assistant, assistant | {"isSidechain": True}, inline,
                assistant | {"message": assistant["message"] | {"usage": {"output_tokens": 8}}},
                assistant | {"message": {"content": 3}},
            ])))
            subagents = project / session / "subagents"
            subagents.mkdir(parents=True)
            (subagents / "agent-child.jsonl").write_text("\n".join(map(json.dumps, [
                assistant, inline, child,
                child | {"message": child["message"] | {"usage": {"output_tokens": 5}}},
                response(-1, "old", "old", "ls", sidechain=True, counts=(500, 0, 0, 3)),
                response(61, "late", "late", "ls", sidechain=True, counts=(500, 0, 0, 3)),
            ])))

            codex_home = root / "codex"
            review = log_record("auto-review", "codex", root, codex_home, has_session=False)
            folder = codex_home / "sessions/2020/01/06"
            folder.mkdir(parents=True)
            codex = folder / f"rollout-2020-01-06T12-00-00-{session}.jsonl"

            def token(at, input_tokens, output_tokens):
                return {"type": "event_msg", "timestamp": metrics.iso(start + at), "payload": {
                    "type": "token_count", "info": {"total_token_usage": {
                        "input_tokens": input_tokens, "cached_input_tokens": 21, "output_tokens": output_tokens,
                    }},
                }}

            codex.write_text("\n".join(map(json.dumps, [
                token(5, 24, 6), token(6, 24, 6),
                {"type": "response_item", "timestamp": metrics.iso(start + 25), "payload": {"type": {}}},
                {"type": "response_item", "timestamp": metrics.iso(start + 15), "payload": {
                    "type": "custom_tool_call", "call_id": "shell", "name": "exec",
                    "input": 'await tools.exec_command({cmd: "npm run dev; tp guide; until curl; do sleep 1; done"})',
                }},
                token(21, 34, 6), token(22, 80, 20),
            ])))
            self.con.execute("INSERT INTO tickets(gid,key) VALUES('one','TICKET-1')")
            self.con.execute("""INSERT INTO runs(ticket_gid,worktree_name,worktree_path)
                                VALUES('one','ticket-1',?)""", (str(wt),))
            self.con.executemany("INSERT INTO metric_review_starts VALUES(?,?,?)", [
                (str(review), start + 2, "one"), (str(review), start + 20, "two"),
            ])
            split = "input_tokens,cache_read_tokens,cache_write_tokens,output_tokens"
            expected_rows = [
                (str(work), start + 60, "claude", 158, 3, 1, 1, 2, 30, 60, 51, 17),
                (str(review), start + 60, "codex", 100, 1, 1, 1, 1, 59, 21, 0, 20),
            ]
            expected_shares = [("one", 40, 13, 21, 0, 6), ("two", 60, 46, 0, 0, 14)]

            def stored():
                rows = self.con.execute(f"""SELECT log,finished_at,tool,tokens,tool_calls,help_calls,dev_calls,wait_calls,
                                            {split} FROM metric_agent_runs ORDER BY kind DESC""").fetchall()
                shares = self.con.execute(f"""SELECT r.ticket_gid,r.tokens,{split} FROM metric_review_tokens r
                                              LEFT JOIN metric_review_token_split USING (log,ticket_gid)
                                              ORDER BY r.ticket_gid""").fetchall()
                return [tuple(r) for r in rows], [tuple(r) for r in shares]

            def backfill():
                # Rows measured before the split columns existed: totals only
                self.con.execute(f"UPDATE metric_agent_runs SET ({split})=(NULL,NULL,NULL,NULL)")
                self.con.execute("DELETE FROM metric_review_token_split")
                self.con.execute("UPDATE metric_agent_runs SET split_unreadable=NULL")

            with patch.object(metrics_usage.runner, "LOGS", logs):
                self.assertEqual(metrics_usage.collect(self.con), 2)
                self.assertEqual(stored(), (expected_rows, expected_shares))
                backfill()
                self.assertEqual(metrics_usage.collect(self.con), 2)
                self.assertEqual(stored(), (expected_rows, expected_shares))
                # A share whose re-read total differs from the earlier one (another window) keeps it, without a split
                backfill()
                self.con.execute("UPDATE metric_review_tokens SET tokens=41 WHERE ticket_gid='one'")
                self.assertEqual(metrics_usage.collect(self.con), 2)
                self.assertEqual(stored(), (expected_rows, [("one", 41, None, None, None, None), expected_shares[1]]))
                self.con.execute("UPDATE metric_review_tokens SET tokens=40 WHERE ticket_gid='one'")
                self.assertEqual(metrics_usage.measure(
                    work, metrics_usage._meta(work), start, start + 60, (start, start + 20), ("one", "two"),
                ), ("claude", (30, 60, 51, 17), 3, [1, 1, 2], {"one": (17, 43, 32, 12), "two": (13, 17, 19, 5)}, 0, 70))
                claude.unlink()
                self.assertEqual(metrics_usage.measure(work, metrics_usage._meta(work), start, start + 60)[1:3],
                                 ((30, 60, 51, 14), 3))
                codex.unlink()
                Path(f"{review}.json").unlink()
                Path(f"{review}.exit").unlink()
                self.assertEqual(metrics_usage.collect(self.con), 0)
                # The parent transcript gone (only the subagent's left, 155 of 158) and the review's session and
                # runner files gone: the re-read keeps the earlier totals without a split, once
                backfill()
                self.assertEqual(metrics_usage.collect(self.con), 2)
                self.assertEqual(metrics_usage.collect(self.con), 0)
            rows, shares = stored()
            self.assertEqual(rows, [(str(work), start + 60, "claude", 158, 3, 1, 1, 2, None, None, None, None),
                                    (str(review), start + 60, "codex", 100, 1, 1, 1, 1, None, None, None, None)])
            self.assertEqual(shares, [("one", 40, None, None, None, None), ("two", 60, None, None, None, None)])
            self.assertEqual([r[0] for r in self.con.execute("SELECT split_unreadable FROM metric_agent_runs")], [1, 1])
        self.assertIsNone(metrics_usage.DEV.search("which vite; npx vite build"))

    def test_active_time_per_ticket_and_run_split_by_tool(self):
        monday = metrics_usage.timestamp(MONDAY)
        minute = 60
        prod = monday + 1000 * minute
        self.pr("a", metrics.iso(prod))
        self.pr("b", metrics.iso(prod))
        self.pr("late", metrics.iso(monday + 8 * 86400))  # next week: outside the last week's cohort
        self.con.executemany("""INSERT INTO metric_agent_runs(log,kind,ticket_gid,started_at,finished_at,tool)
                                VALUES(?,?,?,?,?,?)""", [
            ("a1", "work", "a", monday, monday + 10 * minute, "codex"),
            ("a2", "work", "a", monday + 100 * minute, monday + 130 * minute, "claude"),
            ("a3", "work", "a", prod + minute, prod + 50 * minute, "codex"),  # started after production
            ("b1", "work", "b", monday + 5 * minute, monday + 25 * minute, "claude"),
            ("pending", "work", "b", monday + 6 * minute, None, "claude"),
            ("undated-end", "work", "b", monday + 7 * minute, monday + 7 * minute, None),
            ("review.log", "review", None, monday + 200 * minute, monday + 212 * minute, "codex"),
        ])
        self.con.executemany("INSERT INTO metric_review_starts VALUES('review.log',?,?)",
                             [(monday + 202 * minute, "a"), (monday + 205 * minute, "b"), (monday + 208 * minute, "a")])
        week = metrics.report(self.con, at=monday + 6 * 86400)["weeks"][-1]["values"]
        # a: 10 + 30 minutes of work; review share 202..205 and 208..212 (the setup before 202 is nobody's)
        self.assertEqual(week["work_minutes_ticket_mean"], {"value": 30.0, "n": 2})
        self.assertEqual(week["work_minutes_ticket_p50"], {"value": 30.0, "n": 2})
        self.assertEqual(week["work_minutes_ticket_p99"], {"value": 39.8, "n": 2})
        self.assertEqual(week["work_minutes_ticket_mean_codex"], {"value": 40.0, "n": 1})
        self.assertEqual(week["work_minutes_ticket_mean_claude"], {"value": 20.0, "n": 1})
        self.assertEqual(week["work_minutes_run_p50"], {"value": 20.0, "n": 3})
        self.assertEqual(week["work_minutes_run_p75"], {"value": 25.0, "n": 3})
        self.assertEqual(week["work_minutes_run_mean_codex"], {"value": 10.0, "n": 1})
        self.assertEqual(week["work_minutes_run_mean_claude"], {"value": 25.0, "n": 2})
        self.assertEqual(week["review_minutes_ticket_mean"], {"value": 5.0, "n": 2})
        self.assertEqual(week["review_minutes_ticket_mean_codex"], {"value": 7.0, "n": 1})
        self.assertEqual(week["review_minutes_ticket_mean_claude"], {"value": 3.0, "n": 1})
        self.assertEqual(week["review_minutes_run_mean"], {"value": 3.333, "n": 3})
        self.assertEqual(week["review_minutes_run_mean_codex"], {"value": 3.333, "n": 3})
        self.assertEqual(week["review_minutes_run_mean_claude"], {"value": None, "n": 0})
        self.assertEqual(metrics._spread([5.0])["p99"], {"value": 5.0, "n": 1})

    def test_review_time_starts_at_the_first_recorded_review(self):
        monday = metrics_usage.timestamp(MONDAY)
        minute = 60
        for gid in ("a", "b"):
            self.pr(gid, metrics.iso(monday + 1000 * minute))
        self.con.execute("""INSERT INTO metric_agent_runs(log,kind,started_at,finished_at,tool)
                            VALUES('review.log','review',?,?,'codex')""", (monday, monday + 20 * minute))
        self.con.executemany("INSERT INTO metric_review_starts VALUES('review.log',?,?)",
                             [(monday + 10 * minute, "a"), (monday + 15 * minute, "b")])
        week = metrics.report(self.con, at=monday + 6 * 86400)["weeks"][-1]["values"]
        self.assertEqual(week["review_minutes_ticket_mean"], {"value": 5.0, "n": 2})
        self.assertEqual(week["review_minutes_ticket_p99"], {"value": 5.0, "n": 2})
        self.assertEqual(week["review_minutes_run_mean"], {"value": 5.0, "n": 2})
        # Tokens still charge the shared setup to the first review.
        self.assertEqual(metrics_usage._review_windows(self.con, "review.log", monday, monday + 20 * minute)[0][0], monday)

    def test_migration_adds_the_token_split_without_touching_measured_runs(self):
        columns = ("input_tokens", "cache_read_tokens", "cache_write_tokens", "output_tokens")
        for column in columns + ("split_unreadable",):
            self.con.execute(f"ALTER TABLE metric_agent_runs DROP COLUMN {column}")
        self.con.execute("INSERT INTO metric_agent_runs(log,kind,started_at,finished_at,tokens) VALUES('a','work',4,5,100)")
        storage_db._migrate(self.con)
        row = self.con.execute("SELECT * FROM metric_agent_runs").fetchone()
        self.assertEqual((row["finished_at"], row["tokens"], row["input_tokens"], row["split_unreadable"]), (5, 100, None, None))
        # Rollback: the code from before the split still writes both tables the way it did
        self.con.execute("INSERT OR REPLACE INTO metric_review_tokens VALUES(?,?,?,?)", ("a", "one", 4, 100))
        self.con.execute("""UPDATE metric_agent_runs SET started_at=?,finished_at=?,tool=?,tokens=?,tool_calls=?,
                            help_calls=?,dev_calls=?,wait_calls=? WHERE log=?""", (4, 5, "codex", 100, 1, 0, 0, 0, "a"))
        # A stale split (a sum other than the share's total) is not used
        self.con.execute("INSERT INTO metric_review_token_split VALUES('a','one',1,1,1,1)")
        self.assertEqual(metrics._records(self.con, {})[6]["one"], [(4, "codex", None, None, "review")])
        self.con.execute("UPDATE metric_review_token_split SET input_tokens=97")
        self.assertEqual(metrics._records(self.con, {})[6]["one"], [(4, "codex", 99, 1, "review")])

    def test_codex_runs_without_tokens_are_read_again_once(self):
        session = "b1234567-1234-abcd-1234-a123456789ab"
        start = metrics_usage.timestamp("2020-01-06T12:00:00Z")
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            codex_home = root / "codex"
            folder = codex_home / "sessions/2020/01/06"
            folder.mkdir(parents=True)
            (folder / f"rollout-2020-01-06T12-00-00-{session}.jsonl").write_text(json.dumps(
                {"type": "event_msg", "timestamp": metrics.iso(start + 5), "payload": {"type": "token_count", "info": {
                    "total_token_usage": {"input_tokens": 30, "cached_input_tokens": 10, "output_tokens": 4}}}}) + "\n")
            rows = {"found": ("codex", True, session, 60, None),
                    "no-rollout": ("codex", True, "c1234567-1234-abcd-1234-a123456789ab", 60, None),
                    "no-start": ("codex", False, session, 60, None),  # metadata gone: keep its finish time
                    "missing": ("codex", True, session, 0, None),  # recorded as a missing execution
                    "has-tokens": ("codex", True, session, 60, 9),
                    "claude": ("claude", True, session, 60, None)}
            for name, (tool, started, sid, finished, tokens) in rows.items():
                log = root / f"{name}.log"
                log.write_text("")
                Path(f"{log}.exit").write_text("0\n")
                os.utime(f"{log}.exit", (start + 60, start + 60))
                Path(f"{log}.json").write_text(json.dumps({
                    "agent": tool, "cwd": str(root), "session": sid, "transcript_home": str(codex_home),
                    **({"started": start} if started else {})}))
                self.con.execute("""INSERT INTO metric_agent_runs(log,kind,started_at,finished_at,tool,tokens,tool_calls,
                                    help_calls) VALUES(?,'work',?,?,?,?,2,1)""",
                                 (str(log), start, finished and start + finished, tool, tokens))
            records.meta_set(self.con, "metrics_history_discovered", True)

            def table():
                return {Path(r[0]).stem: tuple(r)[1:] for r in self.con.execute(
                    "SELECT log,started_at,finished_at,tokens,tool_calls,help_calls FROM metric_agent_runs")}

            before = table()
            metrics_usage._backfill_codex(self.con)
            # finished Codex runs without tokens are listed for a re-read; no row changes (their times stay)
            self.assertEqual(table(), before)
            self.assertEqual(set(records.meta_get(self.con, metrics_usage.TOKEN_RETRY)),
                             {str(root / "found.log"), str(root / "no-rollout.log")})
            metrics_usage.collect(self.con)
            # a re-read that finds no session keeps what was measured before
            self.assertEqual(table(), {**before, "found": (start, start + 60, 34, 0, 0)})
            self.assertEqual(records.meta_get(self.con, metrics_usage.TOKEN_RETRY), [])
            self.assertTrue(records.meta_get(self.con, metrics_usage.BACKFILL))
            self.con.execute("UPDATE metric_agent_runs SET tokens=NULL WHERE log LIKE '%found.log'")
            with patch.object(metrics_usage, "measure", side_effect=AssertionError):
                metrics_usage.collect(self.con)  # once per DB

    def test_agy_run_command_parses_json_encoded_commandline(self):
        session = "a1234567-1234-abcd-1234-a123456789ab"
        start = metrics_usage.timestamp("2020-01-06T12:00:00Z")

        class FakeAgyReader:
            def locate(self, meta, sid, *, subagents=False):
                return Path("/tmp/fake-agy-transcript.jsonl") if sid == session else None

            def read(self, path, s, e, *, on_call=None, on_tool=None, on_text=None,
                     on_subagent_call=None, on_subagent_tool=None, on_model=None, subagents=False):
                if on_call:
                    on_call(s + 5, (100, 40, 10, 25))
                if on_tool:
                    on_tool("t1", "run_command", {"CommandLine": json.dumps("bin/tp guide")})
                    on_tool("t2", "run_command", {"CommandLine": json.dumps("npm run dev")})
                    on_tool("t3", "run_command", {"CommandLine": json.dumps("sleep 5")})
                    on_tool("t4", "run_command", {
                        "CommandLine": json.dumps("echo hi\nbin/tp screenshot --help\nvite\nuntil curl; do sleep 1; done"),
                    })
                    on_tool("t5", "run_command", {"CommandLine": "vite"})
                    on_tool("t6", "run_command", {"CommandLine": '"/usr/bin/env" && sleep 2'})
                    on_tool("t7", "run_command", {"CommandLine": json.dumps("git status")})
                    on_tool("t8", "run_command", {"CommandLine": 123})
                return (100, 40, 10, 25, 175)

        with tempfile.TemporaryDirectory() as tmp:
            log = Path(tmp) / "agy.log"
            log.write_text("")
            Path(f"{log}.conversation").write_text(f"{session}\n")
            meta = {"agent": "agy", "cwd": tmp, "started": start}
            with patch.object(metrics_usage, "reader", lambda tool: FakeAgyReader() if tool == "agy" else None):
                tool, tokens, calls, patterns, _, sub_calls, sub_tokens = metrics_usage.measure(log, meta, start, start + 60)
        self.assertEqual(tool, "agy")
        self.assertEqual(tokens, (100, 40, 10, 25))
        self.assertEqual(calls, 8)
        self.assertEqual((sub_calls, sub_tokens), (0, 0))
        # HELP: t1, t4 (2); DEV: t2, t4, t5 (3); WAIT: t3, t4, t6 (3)
        self.assertEqual(patterns, [2, 3, 3])

    def test_agy_runs_without_tokens_are_backfilled_once(self):
        work_sid = "a1234567-1234-abcd-1234-a123456789ab"
        review_sid = "b1234567-1234-abcd-1234-a123456789ab"
        missing_sid = "c1234567-1234-abcd-1234-a123456789ab"
        start = metrics_usage.timestamp("2020-01-06T12:00:00Z")

        class FakeAgyReader:
            def locate(self, meta, sid, *, subagents=False):
                return Path(f"/tmp/{sid}.jsonl") if sid in (work_sid, review_sid) else None

            def read(self, path, s, e, *, on_call=None, on_tool=None, on_text=None,
                     on_subagent_call=None, on_subagent_tool=None, on_model=None, subagents=False):
                if path.stem == work_sid:
                    if on_call:
                        on_call(s + 5, (20, 10, 5, 4))
                    if on_tool:
                        on_tool("w1", "run_command", {"CommandLine": json.dumps("bin/tp guide; npm run dev; sleep 2")})
                    return (20, 10, 5, 4, 39)
                if path.stem == review_sid:
                    if on_call:
                        on_call(s + 5, (30, 50, 0, 10))
                        on_call(s + 30, (40, 60, 0, 15))
                    if on_tool:
                        on_tool("r1", "run_command", {"CommandLine": json.dumps("git diff")})
                    return (70, 110, 0, 25, 205)
                return None

        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            rows = {
                "found": ("work", "agy", True, work_sid, 60, None),
                "review": ("review", "agy", True, review_sid, 60, None),
                "no-transcript": ("work", "agy", True, missing_sid, 60, None),
                "no-start": ("work", "agy", False, work_sid, 60, None),
                "missing": ("work", "agy", True, work_sid, 0, None),
                "has-tokens": ("work", "agy", True, work_sid, 60, 9),
                "claude": ("work", "claude", True, work_sid, 60, None),
            }
            for name, (kind, tool, started, sid, finished, tokens) in rows.items():
                log = root / f"{name}.log"
                log.write_text("")
                Path(f"{log}.conversation").write_text(f"{sid}\n")
                Path(f"{log}.json").write_text(json.dumps({
                    "agent": tool, "cwd": str(root), "session": sid,
                    **({"started": start} if started else {}),
                }))
                self.con.execute("""INSERT INTO metric_agent_runs(log,kind,started_at,finished_at,tool,tokens,tool_calls,
                                    help_calls) VALUES(?,?,?,?,?,?,2,1)""",
                                 (str(log), kind, start, finished and start + finished, tool, tokens))
            review_log = str(root / "review.log")
            self.con.executemany("INSERT INTO metric_review_starts VALUES(?,?,?)", [
                (review_log, start + 2, "one"), (review_log, start + 20, "two"),
            ])
            records.meta_set(self.con, "metrics_history_discovered", True)
            records.meta_set(self.con, metrics_usage.BACKFILL, 1)

            def table():
                return {Path(r[0]).stem: tuple(r)[1:] for r in self.con.execute("""
                    SELECT log,started_at,finished_at,tokens,tool_calls,help_calls,dev_calls,wait_calls,
                           input_tokens,cache_read_tokens,cache_write_tokens,output_tokens
                    FROM metric_agent_runs""")}

            before = table()
            # Without an agy reader, backfill waits without marking itself done.
            with patch.object(metrics_usage, "reader", lambda tool: None):
                metrics_usage._backfill_agy(self.con)
                self.assertIsNone(records.meta_get(self.con, metrics_usage.AGY_BACKFILL))
                self.assertIsNone(records.meta_get(self.con, metrics_usage.TOKEN_RETRY))

            with patch.object(metrics_usage, "reader", lambda tool: FakeAgyReader() if tool == "agy" else None):
                metrics_usage._backfill_agy(self.con)
                self.assertEqual(table(), before)
                self.assertEqual(set(records.meta_get(self.con, metrics_usage.TOKEN_RETRY)),
                                 {str(root / "found.log"), review_log, str(root / "no-transcript.log")})
                metrics_usage.collect(self.con)
                self.assertEqual(table(), {
                    **before,
                    "found": (start, start + 60, 39, 1, 1, 1, 1, 20, 10, 5, 4),
                    "review": (start, start + 60, 205, 1, 0, 0, 0, 70, 110, 0, 25),
                })
                shares = [tuple(r) for r in self.con.execute("""
                    SELECT r.ticket_gid,r.tokens,s.input_tokens,s.cache_read_tokens,s.cache_write_tokens,s.output_tokens
                    FROM metric_review_tokens r
                    LEFT JOIN metric_review_token_split s USING (log,ticket_gid)
                    ORDER BY r.ticket_gid""")]
                self.assertEqual(shares, [("one", 90, 30, 50, 0, 10), ("two", 115, 40, 60, 0, 15)])
                self.assertEqual(records.meta_get(self.con, metrics_usage.TOKEN_RETRY), [])
                self.assertTrue(records.meta_get(self.con, metrics_usage.AGY_BACKFILL))
                self.con.execute("UPDATE metric_agent_runs SET tokens=NULL WHERE log LIKE '%found.log'")
                with patch.object(metrics_usage, "measure", side_effect=AssertionError):
                    metrics_usage.collect(self.con)  # once per DB

    def test_backfill_reads_plain_codex_sessions_while_the_decoder_is_down(self):
        start = metrics_usage.timestamp("2020-01-06T12:00:00Z")
        usage = {"input_tokens": 1300, "cached_input_tokens": 1100, "output_tokens": 50}
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            codex_home = root / "codex"
            folder = codex_home / "sessions/2020/01/06"
            folder.mkdir(parents=True)
            sessions = {"newer-zst": ("a1234567-1234-abcd-1234-a123456789ab", ".jsonl.zst", 120),
                        "older-plain": ("b1234567-1234-abcd-1234-a123456789ab", ".jsonl", 0)}
            for name, (sid, ext, offset) in sessions.items():
                line = json.dumps({"type": "event_msg", "timestamp": metrics.iso(start + offset + 5), "payload": {
                    "type": "token_count", "info": {"total_token_usage": usage}}}) + "\n"
                # the .zst holds bytes no decoder can read, like a host without a working zstd
                (folder / f"rollout-2020-01-06T12-00-00-{sid}{ext}").write_bytes(
                    b"not zstd" if ext.endswith(".zst") else line.encode())
                log = root / f"{name}.log"
                Path(f"{log}.json").write_text(json.dumps({
                    "agent": "codex", "cwd": str(root), "session": sid, "transcript_home": str(codex_home),
                    "started": start + offset}))
                self.con.execute("""INSERT INTO metric_agent_runs(log,kind,started_at,finished_at,tool,tokens,tool_calls)
                                    VALUES(?,'work',?,?,'codex',1350,0)""", (str(log), start + offset, start + offset + 60))
            records.meta_set(self.con, "metrics_history_discovered", True)
            records.meta_set(self.con, metrics_usage.BACKFILL, 1)

            def table():
                return {Path(r[0]).stem: tuple(r)[1:] for r in self.con.execute(
                    """SELECT log,tokens,input_tokens,cache_read_tokens,cache_write_tokens,output_tokens,split_unreadable
                       FROM metric_agent_runs""")}

            # no zstd on PATH and no compression.zstd: the compressed rollout cannot be decoded
            with patch.object(metrics_usage.codex, "_zstd", None), patch.dict(os.environ, {"PATH": str(root)}):
                for _ in range(2):
                    metrics_usage.collect(self.con)
                    # the compressed run waits for a decoder; the plain one behind it is filled
                    self.assertEqual(table(), {"newer-zst": (1350, None, None, None, None, None),
                                               "older-plain": (1350, 200, 1100, 0, 50, None)})

    def test_plain_backfill_gets_its_turn_when_skipped_compressed_rollouts_use_up_the_budget(self):
        start = metrics_usage.timestamp("2020-01-06T12:00:00Z")
        usage = {"input_tokens": 1300, "cached_input_tokens": 1100, "output_tokens": 50}
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            codex_home = root / "codex"
            folder = codex_home / "sessions/2020/01/06"
            folder.mkdir(parents=True)

            def add(name, n, offset, compressed, finished):
                sid = f"{n:08x}-1234-abcd-1234-a123456789ab"
                line = json.dumps({"type": "event_msg", "timestamp": metrics.iso(start + offset + 5), "payload": {
                    "type": "token_count", "info": {"total_token_usage": usage}}}) + "\n"
                ext = ".jsonl.zst" if compressed else ".jsonl"
                (folder / f"rollout-2020-01-06T12-00-00-{sid}{ext}").write_bytes(
                    b"not zstd" if compressed else line.encode())
                log = root / f"{name}.log"
                Path(f"{log}.json").write_text(json.dumps({
                    "agent": "codex", "cwd": str(root), "session": sid, "transcript_home": str(codex_home),
                    "started": start + offset}))
                Path(f"{log}.exit").write_text("0")
                if finished:
                    self.con.execute("""INSERT INTO metric_agent_runs(log,kind,started_at,finished_at,tool,tokens,
                                        tool_calls) VALUES(?,'work',?,?,'codex',1350,0)""",
                                     (str(log), start + offset, start + offset + 60))
                else:
                    self.con.execute("INSERT INTO metric_agent_runs(log,kind) VALUES(?,'work')", (str(log),))

            for i in range(4):  # newer compressed backfills ahead of the plain one
                add(f"zst-{i}", 0x10 + i, 100 + i, True, True)
            add("older-plain", 0x1, 0, False, True)
            records.meta_set(self.con, "metrics_history_discovered", True)
            records.meta_set(self.con, metrics_usage.BACKFILL, 1)
            clock = [0.0]
            locate = metrics_usage.codex.CodexReader.locate

            def slow_locate(*args, **kwargs):  # every rollout search takes 3 s of the 8 s budget
                clock[0] += 3
                return locate(*args, **kwargs)

            def plain():
                return tuple(self.con.execute("""SELECT input_tokens,cache_read_tokens,cache_write_tokens,output_tokens
                    FROM metric_agent_runs WHERE log LIKE '%older-plain.log'""").fetchone())

            with patch.object(metrics_usage.codex, "_zstd", None), patch.dict(os.environ, {"PATH": str(root)}), \
                    patch.object(metrics_usage.codex.CodexReader, "locate", slow_locate), \
                    patch.object(metrics_usage.time, "monotonic", lambda: clock[0]):
                for tick in range(3):
                    add(f"new-zst-{tick}", 0x100 + tick, 200 + tick, True, False)  # a new compressed run each tick
                    metrics_usage.collect(self.con)
                    if plain() != (None,) * 4:
                        break
            # skipped compressed backfills go to the back, so the plain one is reached on a later tick
            self.assertEqual(plain(), (200, 1100, 0, 50))
            self.assertGreater(tick, 0)  # the budget did run out before it on the first tick

    def test_infer_review_window_if_one_start_is_missing(self):
        start = metrics_usage.timestamp(MONDAY)
        self.con.execute("INSERT INTO metric_review_starts VALUES('review.log',?,'one')", (start + 4,))
        self.con.executemany("INSERT INTO reviews(ticket_gid,created_at,agent_log) VALUES(?,?,'review.log')", [
            ("one", metrics.iso(start + 9)), ("two", metrics.iso(start + 50)),
        ])
        bounds, owners = metrics_usage._review_windows(self.con, "review.log", start, start + 60)
        self.assertEqual(list(zip(bounds, owners)), [(start, "one"), (start + 10, "two")])
        saved = metrics_usage.review_saves(self.con)
        self.assertEqual(metrics_usage._review_windows(self.con, "review.log", start, start + 60, saved), (bounds, owners))

    def test_legacy_review_windows_match_with_preloaded_saves(self):
        start = metrics_usage.timestamp(MONDAY)
        self.con.executemany("INSERT INTO reviews(ticket_gid,created_at) VALUES(?,?)", [
            ("before", metrics.iso(start - 5)), ("one", metrics.iso(start + 9)), ("two", metrics.iso(start + 50)),
            ("after", metrics.iso(start + 61)),
        ])
        expected = ((start, start + 10), ("one", "two"))
        self.assertEqual(metrics_usage._review_windows(self.con, "old.log", start, start + 60), expected)
        saved = metrics_usage.review_saves(self.con)
        self.assertEqual(metrics_usage._review_windows(self.con, "old.log", start, start + 60, saved), expected)

    def test_agy_tool_metrics_and_metadata(self):
        start = metrics_usage.timestamp(MONDAY)
        hour = 3600
        self.pr("agy-t", metrics.iso(start + 10 * hour), created=MONDAY, merged=metrics.iso(start + 4 * hour))
        self.pr("codex-t", metrics.iso(start + 10 * hour), created=MONDAY, merged=metrics.iso(start + 2 * hour))
        self.con.executemany("""INSERT INTO reviews(pr_url,ticket_gid,verdict,source,manual,created_at,rework_at,agent_log)
                               VALUES(?,?,?,?,?,?,?,?)""", [
            ("agy-t", "agy-t", "approve", None, 0, metrics.iso(start + 3 * hour), None, "rev-agy.log"),
            ("codex-t", "codex-t", "changes", None, 0, metrics.iso(start + hour), metrics.iso(start + 2 * hour), None),
        ])
        self.con.executemany("""INSERT INTO metric_agent_runs(log,kind,ticket_gid,started_at,finished_at,has_ws_set,
                                tool,tokens,tool_calls,help_calls,dev_calls,wait_calls,
                                input_tokens,cache_read_tokens,cache_write_tokens,output_tokens)
                                VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)""", [
            ("agy-work.log", "work", "agy-t", start, start + 600, 0, "agy", 2300, 5, 1, 2, 1, 200, 2000, 50, 50),
            ("rev-agy.log", "review", None, start + 2 * hour, start + 2 * hour + 300, None, "agy", 600, 3, 0, 0, 0, 100, 500, 0, 0),
            ("codex-work.log", "work", "codex-t", start, start + 300, 1, "codex", 1500, 4, 0, 0, 0, 400, 1000, 0, 100),
        ])
        self.con.execute("INSERT INTO metric_review_starts VALUES('rev-agy.log',?,'agy-t')", (start + 2 * hour + 60,))
        self.con.execute("INSERT INTO metric_review_tokens VALUES('rev-agy.log','agy-t',?,600)", (start + 2 * hour,))
        self.con.execute("INSERT INTO metric_review_token_split VALUES('rev-agy.log','agy-t',100,500,0,0)")
        period = metrics.report(self.con, at=start + 86400)["period"]
        values = period["values"]
        for key, value, n in (
            ("intervention_free_agy", 1.0, 1),
            ("tokens_per_ticket_agy", 400, 1),
            ("cache_read_per_ticket_agy", 2500, 1),
            ("work_tokens_agy", 300, 1),
            ("review_tokens_agy", 100, 1),
            ("work_tokens_per_ticket_agy", 300, 1),
            ("review_tokens_per_ticket_agy", 100, 1),
            ("review_token_share_agy", 0.25, 1),
            ("first_review_approval_agy", 1.0, 1),
            ("rework_rounds_agy", 0, 1),
            ("pr_to_merge_main_agy", 4.0, 1),
            ("merge_to_prod_main_agy", 6.0, 1),
            ("tools_per_run_agy", 4.0, 2),
            ("help_calls_agy", 1, 2),
            ("dev_calls_agy", 2, 2),
            ("wait_calls_agy", 1, 2),
            ("missing_ws_set_agy", 1, 1),
            ("work_minutes_ticket_mean_agy", 10.0, 1),
            ("work_minutes_run_mean_agy", 10.0, 1),
            ("review_minutes_ticket_mean_agy", 4.0, 1),
            ("review_minutes_run_mean_agy", 4.0, 1),
        ):
            self.assertEqual(values[key], {"value": value, "n": n}, key)
        self.assertEqual(period["token_sources"], ["agy", "codex"])
        self.assertEqual(period["tools"]["agy"], {
            "token_sources": ["agy"], "token_runs": 2, "linked_runs": 2,
            "execution_count": 2, "work_execution_count": 1,
        })
        self.assertNotIn("errors_agy", values)
        self.assertNotIn("conflict_rework_agy", values)

    def test_subagent_weekly_metrics_overall_and_per_tool(self):
        start = metrics_usage.timestamp(MONDAY)
        hour = 3600
        # 4 produced tickets:
        # - codex-1: 2 work runs (2 + 1 = 3 calls; 300/1000 and 100/500 tokens), plus 1 post-prod run (excluded from ticket)
        # - codex-2: 1 work run (0 calls, 0/500 tokens)
        # - claude-1: 1 work run (4 calls, 400/1000 tokens)
        # - agy-1: 1 work run (1 call, 200/800 tokens) + 1 unreadable work run (NULL, excluded from n)
        for gid in ("codex-1", "codex-2", "claude-1", "agy-1"):
            self.pr(gid, metrics.iso(start + 10 * hour))
        self.con.executemany("""INSERT INTO metric_agent_runs(
                                  log,kind,ticket_gid,started_at,finished_at,tool,tokens,tool_calls,
                                  help_calls,dev_calls,wait_calls,subagent_calls,subagent_tokens)
                                VALUES(?,?,?,?,?,?,?,?,0,0,0,?,?)""", [
            ("cx1-a.log", "work", "codex-1", start + hour, start + 2 * hour, "codex", 1000, 10, 2, 300),
            ("cx1-b.log", "work", "codex-1", start + 3 * hour, start + 4 * hour, "codex", 500, 5, 1, 100),
            ("cx1-post.log", "work", "codex-1", start + 12 * hour, start + 13 * hour, "codex", 500, 4, 5, 250),
            ("cx2.log", "work", "codex-2", start + hour, start + 2 * hour, "codex", 500, 6, 0, 0),
            ("cl1.log", "work", "claude-1", start + hour, start + 2 * hour, "claude", 1000, 8, 4, 400),
            ("agy1.log", "work", "agy-1", start + hour, start + 2 * hour, "agy", 800, 7, 1, 200),
            ("agy1-unreadable.log", "work", "agy-1", start + 3 * hour, start + 4 * hour, "agy", 400, None, None, None),
            ("rev-claude.log", "review", None, start + 5 * hour, start + 6 * hour, "claude", 200, 3, 0, 0),
        ])
        report = metrics.report(self.con, at=start + 24 * hour)
        values = report["weeks"][-1]["values"]
        expected = {
            # Overall:
            # runs with subagent_calls not None: 7 runs (2, 1, 5, 0, 4, 1, 0) -> sum=13, mean=1.857, >0: 5/7=0.7143
            # runs with subagent_tokens & tokens not None: 7 runs -> sub=1250 / total=4500 = 0.2778
            # tickets: codex-1(3), codex-2(0), claude-1(4), agy-1(1) -> mean=2.0, n=4, >0: 3/4=0.75
            "subagent_calls_per_run": (round(13 / 7, 3), 7),
            "subagent_run_rate": (round(5 / 7, 4), 7),
            "subagent_calls_per_ticket": (2.0, 4),
            "subagent_ticket_rate": (0.75, 4),
            "subagent_token_share": (round(1250 / 4500, 4), 7),
            # Codex: 4 runs (2, 1, 5, 0) -> mean=2.0, >0: 3/4=0.75; tokens: 650/2500=0.26
            # tickets: codex-1(3), codex-2(0) -> mean=1.5, n=2, >0: 0.5
            "subagent_calls_per_run_codex": (2.0, 4),
            "subagent_run_rate_codex": (0.75, 4),
            "subagent_calls_per_ticket_codex": (1.5, 2),
            "subagent_ticket_rate_codex": (0.5, 2),
            "subagent_token_share_codex": (0.26, 4),
            # Claude: 2 runs (4, 0) -> mean=2.0, >0: 0.5; tokens: 400/1200=0.3333
            # tickets: claude-1(4) -> mean=4.0, n=1, >0: 1.0
            "subagent_calls_per_run_claude": (2.0, 2),
            "subagent_run_rate_claude": (0.5, 2),
            "subagent_calls_per_ticket_claude": (4.0, 1),
            "subagent_ticket_rate_claude": (1.0, 1),
            "subagent_token_share_claude": (round(400 / 1200, 4), 2),
            # agy: 1 readable run (1) -> mean=1.0, >0: 1.0; tokens: 200/800=0.25 (unreadable excluded)
            # tickets: agy-1(1) -> mean=1.0, n=1, >0: 1.0
            "subagent_calls_per_run_agy": (1.0, 1),
            "subagent_run_rate_agy": (1.0, 1),
            "subagent_calls_per_ticket_agy": (1.0, 1),
            "subagent_ticket_rate_agy": (1.0, 1),
            "subagent_token_share_agy": (0.25, 1),
        }
        for key, (value, n) in expected.items():
            self.assertEqual(values[key], {"value": value, "n": n}, key)
        # Empty week returns None and n=0
        empty = report["weeks"][0]["values"]
        for key in ("subagent_calls_per_run", "subagent_run_rate", "subagent_calls_per_ticket",
                    "subagent_ticket_rate", "subagent_token_share"):
            self.assertEqual(empty[key], {"value": None, "n": 0}, key)

    def test_system_wait_metrics_segments_tools_weeks_and_comparison(self):
        mark = metrics_usage.timestamp(MONDAY)
        day = 86400
        self.con.execute("INSERT INTO metric_markers(at,label,kind) VALUES(?,'wake-trigger','manual')", (mark,))

        # Before marker (previous week): slow 5-10 min fixed polling waits for ticket "old-t" (codex)
        # Timeline around mark - 3*day:
        t0 = mark - 3 * day
        self.con.execute("INSERT INTO tickets(gid,key,first_seen,approve_requested_at) VALUES(?,?,?,?)",
                         ("old-t", "TP-10", metrics.iso(t0), None))
        self.con.execute("INSERT INTO runs(ticket_gid,repo,origin,created_at) VALUES('old-t','repo','dispatch',?)",
                         (metrics.iso(t0 + 300),))
        self.con.execute("INSERT INTO metric_agent_runs(log,kind,ticket_gid,started_at,finished_at,tool) VALUES(?,?,?,?,?,?)",
                         ("old.log", "work", "old-t", t0 + 300, t0 + 400, "codex"))
        # Dispatch wait: 300s (first_seen -> dispatch)
        self.event("old-t", "dispatch", metrics.iso(t0 + 300))
        # Work done -> review_start: ws-set + duplicate stage fallback within 60s -> checks at +720 (420s)
        self.event("old-t", "agent_message", metrics.iso(t0 + 400), "ws-set --status in-review")
        self.event("old-t", "stage", metrics.iso(t0 + 405), "TP-10: in_progress -> pr_open")
        self.con.execute("INSERT INTO checks(pr_url,ticket_gid,head_sha,name,status,created_at) VALUES(?,?,?,?,?,?)",
                         ("pr-old", "old-t", "s1", "lint", "fail", metrics.iso(t0 + 720)))
        # Rework wait: review changes at +800 -> rework_at +1100 (300s)
        self.con.execute("""INSERT INTO reviews(pr_url,ticket_gid,verdict,created_at,rework_at)
                            VALUES('pr-old','old-t','changes',?,?)""",
                         (metrics.iso(t0 + 800), metrics.iso(t0 + 1100)))
        self.event("old-t", "rework", metrics.iso(t0 + 1100))
        # Merge wait: failed approve at +1200 ignored; second approve at +1400 -> merge at +2000 (600s)
        self.event("old-t", "approve", metrics.iso(t0 + 1200))
        self.event("old-t", "error", metrics.iso(t0 + 1250), "TP-10: staging merge failed: conflict")
        self.event("old-t", "approve", metrics.iso(t0 + 1400))
        self.event("old-t", "merge", metrics.iso(t0 + 2000))
        # Deploy wait: release requested +2100 -> finished +2700 (600s); prod_at at +2699
        rel_old = self.con.execute("""INSERT INTO releases(day,repo,status,prs_json,requested_at,started_at,merged_at,finished_at)
                                      VALUES('2026-11-13','repo','done',?,?,?,?,?)""",
                                   (json.dumps([{"url": "pr-old", "ticket_gid": "old-t"}]),
                                    metrics.iso(t0 + 2100), metrics.iso(t0 + 2105),
                                    metrics.iso(t0 + 2500), metrics.iso(t0 + 2700))).lastrowid
        self.pr("old-t", metrics.iso(t0 + 2699), url="pr-old", merged=metrics.iso(t0 + 2000))
        self.con.execute("UPDATE prs SET release_id=? WHERE url='pr-old'", (rel_old,))

        # After marker (current week): fast 1-2s wake waits for "new-c" (claude) and "new-a" (agy)
        t1 = mark + day
        self.con.execute("INSERT INTO tickets(gid,key,first_seen,approve_requested_at) VALUES(?,?,?,?)",
                         ("new-c", "TP-11", metrics.iso(t1), metrics.iso(t1 + 50)))
        self.con.execute("INSERT INTO metric_agent_runs(log,kind,ticket_gid,started_at,finished_at,tool) VALUES(?,?,?,?,?,?)",
                         ("newc.log", "work", "new-c", t1 + 2, t1 + 20, "claude"))
        self.event("new-c", "assign", metrics.iso(t1 + 1))
        self.event("new-c", "stage", metrics.iso(t1 + 2), "TP-11: open -> queued")
        # Dispatch uses latest ready (queued at t1+2) -> dispatch at t1+4 (2s)
        self.event("new-c", "dispatch", metrics.iso(t1 + 4))
        # Review start via stage fallback -> metric_review_starts (1s), plus superseded done before rework launch (ignored)
        self.event("new-c", "stage", metrics.iso(t1 + 10), "TP-11: in_progress -> agent_done")
        self.event("new-c", "rework", metrics.iso(t1 + 12))
        self.event("new-c", "agent_exit", metrics.iso(t1 + 20), "TP-11: PR #2 ready (agent exited)")
        self.con.execute("INSERT INTO metric_review_starts VALUES('rev.log',?,'new-c')", (t1 + 21,))
        # Rework with rework_cap should be excluded
        self.con.execute("""INSERT INTO reviews(pr_url,ticket_gid,verdict,created_at,rework_at)
                            VALUES('pr-newc','new-c','changes',?,?)""",
                         (metrics.iso(t1 + 30), metrics.iso(t1 + 40)))
        self.event("new-c", "rework_cap", metrics.iso(t1 + 40), "TP-11: PR #1 still needs changes")
        # Merge uses approve_requested_at fallback (t1+50) -> prs.merged_at fallback (t1+53 -> 3s)
        self.pr("new-c", metrics.iso(t1 + 60), url="pr-newc", merged=metrics.iso(t1 + 53))

        # Second ticket after marker: "new-a" (agy), also test adopt run skipped and preview release excluded
        t2 = mark + 2 * day
        self.con.execute("INSERT INTO tickets(gid,key,first_seen) VALUES('new-a','TP-12',?)", (metrics.iso(t2),))
        self.con.execute("INSERT INTO runs(ticket_gid,repo,origin,created_at) VALUES('new-a','repo','adopt',?)",
                         (metrics.iso(t2 + 100),))
        self.con.execute("INSERT INTO metric_agent_runs(log,kind,ticket_gid,started_at,finished_at,tool) VALUES(?,?,?,?,?,?)",
                         ("newa.log", "work", "new-a", t2 + 1, t2 + 10, "agy"))
        self.event("new-a", "dispatch", metrics.iso(t2 + 1))  # 1s dispatch wait
        self.event("new-a", "agent_message", metrics.iso(t2 + 10), "ws-set --status in-review")
        self.con.execute("INSERT INTO metric_agent_runs(log,kind,started_at,finished_at,tool) VALUES('rev-a.log','review',?,?,'agy')",
                         (t2 + 12, t2 + 20))
        self.con.execute("INSERT INTO metric_review_starts VALUES('rev-a.log',?,'new-a')", (t2 + 12,))  # 2s review start wait
        self.event("new-a", "approve", metrics.iso(t2 + 25))
        self.event("new-a", "merge", metrics.iso(t2 + 27))  # 2s merge wait
        rel_new = self.con.execute("""INSERT INTO releases(day,repo,status,mode,ticket_gid,prs_json,requested_at,finished_at)
                                      VALUES('2026-11-18','repo','done','direct','new-a',?,?,?)""",
                                   (json.dumps([{"url": "pr-newa", "ticket_gid": "new-a"}]),
                                    metrics.iso(t2 + 30), metrics.iso(t2 + 35))).lastrowid  # 5s deploy wait
        # Preview release and empty release marker must be ignored
        self.con.execute("""INSERT INTO releases(day,repo,status,mode,ticket_gid,requested_at,finished_at)
                            VALUES('2026-11-18','repo','done','preview','new-a',?,?),
                                  ('2026-11-18','','empty',NULL,NULL,?,?)""",
                         (metrics.iso(t2 + 31), metrics.iso(t2 + 500), metrics.iso(t2 + 31), metrics.iso(t2 + 400)))
        self.pr("new-a", metrics.iso(t2 + 34), url="pr-newa", merged=metrics.iso(t2 + 27))
        self.con.execute("UPDATE prs SET release_id=? WHERE url='pr-newa'", (rel_new,))

        # Produced ticket with zero wait records should not enter wait_total
        self.pr("no-waits", metrics.iso(t2 + 50), url="pr-nowait")

        report = metrics.report(self.con, mark_id=1, days=7, at=mark + 5 * day)
        before = report["comparison"]["before"]["values"]
        after = report["comparison"]["after"]["values"]

        # Before: old-t had 300 + 320 + 300 + 600 + 600 = 2120s
        for key, val, n in (
            ("wait_dispatch_mean", 300.0, 1),
            ("wait_review_start_mean", 320.0, 1),
            ("wait_rework_mean", 300.0, 1),
            ("wait_merge_mean", 600.0, 1),
            ("wait_deploy_mean", 600.0, 1),
            ("wait_total_mean", 2120.0, 1),
            ("wait_total_p50_codex", 2120.0, 1),
        ):
            self.assertEqual(before[key], {"value": val, "n": n}, key)

        # After: new-c (2 + 1 + 3 = 6s), new-a (1 + 2 + 2 + 5 = 10s), no-waits excluded from wait_total
        for key, val, n in (
            ("wait_dispatch_mean", 1.5, 2),
            ("wait_review_start_mean", 1.5, 2),
            ("wait_rework_mean", None, 0),
            ("wait_merge_mean", 2.5, 2),
            ("wait_deploy_mean", 5.0, 1),
            ("wait_total_mean", 8.0, 2),
            ("wait_total_p50", 8.0, 2),
            ("wait_total_p99", 9.96, 2),
            ("wait_total_mean_claude", 6.0, 1),
            ("wait_total_mean_agy", 10.0, 1),
            ("wait_dispatch_mean_claude", 2.0, 1),
            ("wait_merge_mean_agy", 2.0, 1),
        ):
            self.assertEqual(after[key], {"value": val, "n": n}, key)
        for tool in metrics.TOOLS:
            self.assertNotIn(f"wait_deploy_mean_{tool}", after)

        # Weekly buckets match the comparison windows
        prev_week, curr_week = report["weeks"][-2]["values"], report["weeks"][-1]["values"]
        self.assertEqual(prev_week["wait_total_mean"], {"value": 2120.0, "n": 1})
        self.assertEqual(curr_week["wait_total_mean"], {"value": 8.0, "n": 2})

        # Per-ticket wait shares sum to wait_total_mean across all 5 segments (0s for absent segments, including deploy per tool)
        for seg, val, n in (
            ("dispatch", 300.0, 1), ("review_start", 320.0, 1), ("rework", 300.0, 1),
            ("merge", 600.0, 1), ("deploy", 600.0, 1),
        ):
            self.assertEqual(prev_week[f"wait_share_{seg}_mean"], {"value": val, "n": n}, seg)
            self.assertEqual(prev_week[f"wait_share_{seg}_mean_codex"], {"value": val, "n": n}, seg)
        self.assertAlmostEqual(
            sum(prev_week[f"wait_share_{seg}_mean"]["value"] for seg in metrics.WAIT_SEGMENTS),
            prev_week["wait_total_mean"]["value"],
            places=3,
        )

        # Current week: new-c (2, 1, 0, 3, 0 = 6s), new-a (1, 2, 0, 2, 5 = 10s), no-waits excluded -> n=2
        for seg, val, n in (
            ("dispatch", 1.5, 2), ("review_start", 1.5, 2), ("rework", 0.0, 2),
            ("merge", 2.5, 2), ("deploy", 2.5, 2),
        ):
            self.assertEqual(curr_week[f"wait_share_{seg}_mean"], {"value": val, "n": n}, f"curr {seg}")
        self.assertAlmostEqual(
            sum(curr_week[f"wait_share_{seg}_mean"]["value"] for seg in metrics.WAIT_SEGMENTS),
            curr_week["wait_total_mean"]["value"],
            places=3,
        )
        # Tool-level shares include deploy (via ticket_deploys) and match per-tool wait_total_mean
        for tool, expected_shares in (
            ("claude", {"dispatch": 2.0, "review_start": 1.0, "rework": 0.0, "merge": 3.0, "deploy": 0.0}),
            ("agy", {"dispatch": 1.0, "review_start": 2.0, "rework": 0.0, "merge": 2.0, "deploy": 5.0}),
        ):
            for seg, val in expected_shares.items():
                self.assertEqual(curr_week[f"wait_share_{seg}_mean_{tool}"], {"value": val, "n": 1}, f"{tool}:{seg}")
            self.assertAlmostEqual(
                sum(curr_week[f"wait_share_{seg}_mean_{tool}"]["value"] for seg in metrics.WAIT_SEGMENTS),
                curr_week[f"wait_total_mean_{tool}"]["value"],
                places=3,
            )

        # Overall 12-week period combines old-t, new-c, new-a (n=3) and matches wait_total_mean across all 5 segments
        period_vals = report["period"]["values"]
        self.assertEqual(period_vals["wait_total_mean"], {"value": round((2120 + 6 + 10) / 3, 3), "n": 3})
        for seg, expected_total in (
            ("dispatch", 303.0), ("review_start", 323.0), ("rework", 300.0), ("merge", 605.0), ("deploy", 605.0),
        ):
            self.assertEqual(
                period_vals[f"wait_share_{seg}_mean"],
                {"value": round(expected_total / 3, 3), "n": 3},
                f"period {seg}",
            )
        self.assertAlmostEqual(
            sum(period_vals[f"wait_share_{seg}_mean"]["value"] for seg in metrics.WAIT_SEGMENTS),
            period_vals["wait_total_mean"]["value"],
            places=2,
        )

        # Empty week returns None and n=0 for every wait_share_*_mean
        empty_week = report["weeks"][0]["values"]
        for seg in metrics.WAIT_SEGMENTS:
            self.assertEqual(empty_week[f"wait_share_{seg}_mean"], {"value": None, "n": 0})
            for tool in metrics.TOOLS:
                self.assertEqual(empty_week[f"wait_share_{seg}_mean_{tool}"], {"value": None, "n": 0})

    def test_system_wait_share_means_sum_with_multi_transition_ticket(self):
        start = metrics_usage.timestamp(MONDAY)
        # Ticket with multiple rework/review_start/dispatch cycles and a post-prod release (excluded by rel_start <= prod_at)
        self.con.execute("INSERT INTO tickets(gid,key,first_seen) VALUES('multi','TP-99',?)", (metrics.iso(start),))
        self.con.execute("INSERT INTO metric_agent_runs(log,kind,ticket_gid,started_at,finished_at,tool) VALUES(?,?,?,?,?,?)",
                         ("m.log", "work", "multi", start + 10, start + 50, "codex"))
        self.event("multi", "dispatch", metrics.iso(start + 10))  # dispatch: 10s
        self.event("multi", "assign", metrics.iso(start + 20))
        self.event("multi", "dispatch", metrics.iso(start + 25))  # dispatch: +5s -> 15s total
        self.event("multi", "agent_message", metrics.iso(start + 30), "ws-set --status in-review")
        self.con.execute("INSERT INTO metric_review_starts VALUES('r1.log',?,'multi')", (start + 34,))  # review_start: 4s
        self.con.execute("INSERT INTO reviews(pr_url,ticket_gid,verdict,created_at,rework_at) VALUES('p1','multi','changes',?,?)",
                         (metrics.iso(start + 40), metrics.iso(start + 52)))  # rework: 12s
        self.event("multi", "agent_message", metrics.iso(start + 60), "ws-set --status in-review")
        self.con.execute("INSERT INTO metric_review_starts VALUES('r2.log',?,'multi')", (start + 66,))  # review_start: +6s -> 10s total
        self.event("multi", "approve", metrics.iso(start + 70))
        self.event("multi", "merge", metrics.iso(start + 78))  # merge: 8s
        self.pr("multi", metrics.iso(start + 100), url="p1", merged=metrics.iso(start + 78))
        # Post-prod release should not be included in prod_at cohort wait shares
        self.con.execute("""INSERT INTO releases(day,repo,status,mode,ticket_gid,requested_at,finished_at)
                            VALUES('2026-11-16','repo','done','direct','multi',?,?)""",
                         (metrics.iso(start + 110), metrics.iso(start + 120)))

        vals = metrics.report(self.con, at=start + 3600)["weeks"][-1]["values"]
        self.assertEqual(vals["wait_total_mean"], {"value": 45.0, "n": 1})
        self.assertEqual(vals["wait_share_dispatch_mean"], {"value": 15.0, "n": 1})
        self.assertEqual(vals["wait_share_review_start_mean"], {"value": 10.0, "n": 1})
        self.assertEqual(vals["wait_share_rework_mean"], {"value": 12.0, "n": 1})
        self.assertEqual(vals["wait_share_merge_mean"], {"value": 8.0, "n": 1})
        self.assertEqual(vals["wait_share_deploy_mean"], {"value": 0.0, "n": 1})
        self.assertAlmostEqual(
            sum(vals[f"wait_share_{seg}_mean_codex"]["value"] for seg in metrics.WAIT_SEGMENTS),
            vals["wait_total_mean_codex"]["value"],
            places=3,
        )

    def test_daily_granularity_utc_boundaries_and_validation(self):
        # Record at 2026-11-16 23:59:59Z belongs to 2026-11-16, and 2026-11-17 00:00:00Z belongs to 2026-11-17.
        self.pr("d1", "2026-11-16T23:59:59Z")
        self.pr("d2", "2026-11-17T00:00:00Z")
        self.event("d2", "reply", "2026-11-16T20:00:00Z", "human reply")

        at = metrics_usage.timestamp("2026-11-17T12:34:56Z")
        daily = metrics.report(self.con, granularity="day", at=at)
        self.assertEqual(daily["granularity"], "day")
        self.assertNotIn("weeks", daily)
        self.assertEqual(len(daily["buckets"]), metrics.DAYS)
        self.assertEqual(daily["period"]["start"], "2026-10-19T00:00:00+00:00")
        self.assertEqual(daily["period"]["end"], metrics.iso(at))
        self.assertEqual(daily["period"]["values"]["intervention_free"], {"value": 0.5, "n": 2})

        yesterday = daily["buckets"][-2]
        today = daily["buckets"][-1]
        self.assertEqual((yesterday["start"], yesterday["end"]),
                         ("2026-11-16T00:00:00+00:00", "2026-11-17T00:00:00+00:00"))
        self.assertEqual(yesterday["observed_until"], yesterday["end"])
        self.assertEqual(yesterday["values"]["intervention_free"], {"value": 1.0, "n": 1})

        self.assertEqual((today["start"], today["end"]),
                         ("2026-11-17T00:00:00+00:00", "2026-11-18T00:00:00+00:00"))
        self.assertEqual(today["observed_until"], metrics.iso(at))
        self.assertLess(today["observed_until"], today["end"])
        self.assertEqual(today["values"]["intervention_free"], {"value": 0.0, "n": 1})

        # Exact UTC midnight: today has start == observed_end so observed_until is None; yesterday is complete.
        midnight = metrics_usage.timestamp("2026-11-17T00:00:00Z")
        at_midnight = metrics.report(self.con, granularity="day", at=midnight)
        self.assertIsNone(at_midnight["buckets"][-1]["observed_until"])
        self.assertEqual(at_midnight["buckets"][-2]["observed_until"], at_midnight["buckets"][-2]["end"])
        self.assertEqual(at_midnight["buckets"][-2]["values"]["intervention_free"], {"value": 1.0, "n": 1})

        # Default week granularity keeps both `weeks` and `buckets` with identical 12-week content.
        weekly = metrics.report(self.con, at=at)
        self.assertEqual(weekly["granularity"], "week")
        self.assertEqual(len(weekly["weeks"]), metrics.WEEKS)
        self.assertEqual(weekly["buckets"], weekly["weeks"])

        for bad in ("month", "", None, 123):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                metrics.report(self.con, granularity=bad)


if __name__ == "__main__":
    unittest.main()
