import json
import os
import sqlite3
import tempfile
import unittest
from datetime import datetime
from pathlib import Path
from unittest.mock import patch

from ticket_pilot import chat_usage, core, metrics, metrics_usage, update

MONDAY = "2026-11-16T00:00:00Z"


def local_log(tag, at):
    """Log path runner.run_detached() writes for a run started at `at` (local time in the name)."""
    return f"/logs/{tag}-{datetime.fromtimestamp(at):%Y%m%d-%H%M%S-%f}.log"


class MetricsTests(unittest.TestCase):
    def setUp(self):
        self.con = sqlite3.connect(":memory:")
        self.con.row_factory = sqlite3.Row
        self.con.executescript(core.SCHEMA)
        core._migrate(self.con)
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
                            tool,tokens,tool_calls,help_calls,dev_calls,wait_calls)
                            VALUES('work.log','work','main',?,?,0,?,'claude',130,4,1,2,0),
                                  ('after.log','work','main',?,?,1,NULL,'codex',900,8,0,1,1)""",
                         (mark, mark + 1, exit_event, mark + day, mark + day))
        self.con.execute("INSERT INTO metric_agent_runs(log,kind,tool) VALUES('review.log','review','codex')")
        self.con.execute("INSERT INTO metric_review_tokens VALUES('review.log','main',?,70)", (mark,))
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
            ("tokens_per_ticket", 200, 1),
        ):
            self.assertEqual(values[key], {"value": value, "n": n}, key)
        self.assertEqual(after["token_sources"], ["claude", "codex"])
        # "main" started with Claude, so its ticket and PR metrics are Claude's; each run keeps its own tool.
        for key, value, n in (
            ("intervention_free_claude", 1, 1), ("intervention_free_codex", None, 0),
            ("tokens_per_ticket_claude", 200, 1), ("tokens_per_ticket_codex", None, 0),
            ("first_review_approval_claude", 1, 1), ("first_review_approval_codex", None, 0),
            ("pr_to_merge_main_claude", 14, 1), ("pr_to_merge_main_codex", None, 0),
            ("tools_per_run_claude", 4, 1), ("tools_per_run_codex", 8, 1),
            ("dev_calls_claude", 2, 1), ("wait_calls_codex", 1, 1),
            ("errors_claude", 1, 1), ("errors_codex", 0, 0),
            ("missing_ws_set_claude", 1, 1), ("missing_ws_set_codex", 0, 1),
        ):
            self.assertEqual(values[key], {"value": value, "n": n}, key)
        self.assertEqual(after["tools"]["claude"], {"token_sources": ["claude", "codex"], "token_runs": 2, "linked_runs": 2,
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

    def test_tokens_split_into_execution_and_verification_per_tool(self):
        start = metrics_usage.timestamp(MONDAY)
        day = 86400
        self.pr("c", metrics.iso(start + 3 * day))
        self.pr("x", metrics.iso(start + 3 * day))
        self.pr("none", metrics.iso(start + 3 * day))
        self.pr("tie", metrics.iso(start + 3 * day))
        self.con.executemany("""INSERT INTO metric_agent_runs(log,kind,ticket_gid,started_at,finished_at,tool,tokens)
                               VALUES(?,?,?,?,?,?,?)""", [
            ("c1.log", "work", "c", start, start + 1, "claude", 300),
            ("c2.log", "work", "c", start + day, start + day, "codex", 100),  # rework with the other tool
            ("x1.log", "work", "x", start, start + 1, "codex", 500),
            ("late.log", "work", "x", start + 4 * day, start + 4 * day, "codex", 9999),  # after production
            ("none.log", "work", "none", start, start + 1, "claude", None),
            # Same start: the run registered first decides the tool, not the tool name.
            ("tie-codex.log", "work", "tie", start, start + 1, "codex", 50),
            ("tie-claude.log", "work", "tie", start, start + 1, "claude", 50),
            ("review.log", "review", None, start, start + 2 * day, "codex", 400),
        ])
        self.con.executemany("INSERT INTO metric_review_tokens VALUES('review.log',?,?,?)",
                             [("c", start + 2 * day, 100), ("x", start + 2 * day, 0)])
        values = metrics.report(self.con, at=start + 5 * day)["weeks"][-1]["values"]
        expected = {
            "work_tokens": (1000, 3), "review_tokens": (100, 3), "review_token_share": (0.0909, 3),
            "work_tokens_per_ticket": (333.333, 3), "review_tokens_per_ticket": (33.333, 3),
            "work_tokens_claude": (400, 1), "review_tokens_claude": (100, 1), "review_token_share_claude": (0.2, 1),
            "work_tokens_codex": (600, 2), "work_tokens_per_ticket_codex": (300, 2), "review_tokens_per_ticket_codex": (0, 2),
            "review_token_share_codex": (0, 2),
        }
        for key, (value, n) in expected.items():
            self.assertEqual(values[key], {"value": value, "n": n}, key)
        empty = metrics.report(self.con, at=start + 5 * day)["weeks"][0]["values"]
        self.assertEqual(empty["review_token_share_codex"], {"value": None, "n": 0})
        self.assertEqual(empty["work_tokens"], {"value": None, "n": 0})

    def test_tool_split_uses_first_work_run_for_tickets_and_each_run_for_run_events(self):
        start = metrics_usage.timestamp(MONDAY)
        hour = 3600
        # "unknown" started with an unreadable log and was retried with Codex; "mixed" started with Claude and
        # had its conflict fixed by Codex; "orphan" is a Claude ticket with an exit event no run links to.
        # "untimed" has a first run without start time or tool (its log name has no time either), so its Codex
        # retry may not be the first run. "named" has the same run but the log name dates it first.
        # "near" had its conflict fixed by Claude while a separate Codex run started 39 seconds after the event.
        for gid in ("unknown", "mixed", "orphan", "untimed", "named", "near"):
            self.pr(gid, metrics.iso(start + 10 * hour))
        log = "/logs/{}-20261116-000000-000000.log".format
        self.con.executemany("""INSERT INTO metric_agent_runs(log,kind,ticket_gid,started_at,finished_at,has_ws_set,tool,
                                tokens) VALUES(?,'work',?,?,?,1,?,?)""", [
            (log("unknown"), "unknown", start, start + 1, None, None),
            (log("unknown-rework"), "unknown", start + hour, start + hour + 1, "codex", 500),
            (log("mixed"), "mixed", start, start + 1, "claude", 100),
            (log("mixed-conflict"), "mixed", start + 2 * hour, start + 2 * hour + 1, "codex", 300),
            (log("orphan"), "orphan", start, start + 1, "claude", 50),
            ("/logs/untimed.log", "untimed", None, start + 1, None, None),
            (log("untimed-rework"), "untimed", start + hour, start + hour + 1, "codex", 500),
            (local_log("named", start), "named", None, start + 1, None, None),
            (log("named-rework"), "named", start + hour, start + hour + 1, "codex", 500),
            (log("near"), "near", start, start + 1, "claude", 10),
            (log("near-conflict"), "near", start + 3 * hour, start + 3 * hour + 1, "claude", 10),
            (log("near-rework"), "near", start + 3 * hour + 44, start + 3 * hour + 45, "codex", 10),
        ])
        self.event("mixed", "conflict_rework", metrics.iso(start + 2 * hour + 5))
        self.event("near", "conflict_rework", metrics.iso(start + 3 * hour + 5))
        self.event("orphan", "agent_exit", metrics.iso(start + 3 * hour))
        values = metrics.report(self.con, at=start + 86400)["period"]["values"]
        for key, value, n in (
            ("intervention_free", 1, 6), ("intervention_free_claude", 1, 3), ("intervention_free_codex", None, 0),
            ("tokens_per_ticket_claude", 160, 3), ("tokens_per_ticket_codex", None, 0),
            # Unknown first runs keep "unknown", "untimed" and "named" (500 work tokens each) out of Codex: only 전체.
            ("work_tokens", 1980, 6), ("work_tokens_claude", 480, 3), ("work_tokens_codex", None, 0),
            ("conflict_rework", 2, 2), ("conflict_rework_codex", 1, 1), ("conflict_rework_claude", 1, 1),
            ("missing_ws_set", 1, 12), ("missing_ws_set_claude", 0, 4), ("missing_ws_set_codex", 0, 5),
        ):
            self.assertEqual(values[key], {"value": value, "n": n}, key)

    def test_tool_split_keeps_counted_tickets_when_a_later_rework_lacks_its_start_time(self):
        start = metrics_usage.timestamp(MONDAY)
        day = 86400
        # A Codex ticket deployed on the first day; its rework the next day left no summary start or tool, but
        # the runner put its start in the log name, so it cannot be the ticket's first run.
        self.pr("done", metrics.iso(start + 2 * 3600))
        self.con.executemany("""INSERT INTO metric_agent_runs(log,kind,ticket_gid,started_at,finished_at,tool,tokens)
                               VALUES(?,'work','done',?,?,?,?)""", [
            (local_log("done", start), start, start + 1, "codex", 500),
            (local_log("done-rework", start + day), None, None, None, None),
        ])
        values = metrics.report(self.con, at=start + 3 * day)["period"]["values"]
        self.assertEqual(values["work_tokens_codex"], {"value": 500, "n": 1})
        self.assertEqual(values["intervention_free_codex"], {"value": 1, "n": 1})

    def test_conflict_events_each_take_their_own_conflict_run(self):
        start = metrics_usage.timestamp(MONDAY)
        self.con.executemany("""INSERT INTO metric_agent_runs(log,kind,ticket_gid,started_at,finished_at,tool)
                               VALUES(?,'work','t',?,?,?)""", [
            (local_log("t-conflict", start), start, start + 1, "claude"),
            (local_log("t-conflict", start + 59), start + 59, start + 60, "codex"),
        ])
        self.event("t", "conflict_rework", metrics.iso(start + 1))
        self.event("t", "conflict_rework", metrics.iso(start + 60))
        values = metrics.report(self.con, at=start + 86400)["period"]["values"]
        self.assertEqual(values["conflict_rework_claude"], {"value": 1, "n": 1})
        self.assertEqual(values["conflict_rework_codex"], {"value": 1, "n": 1})

    def test_tool_split_ignores_work_runs_after_the_counted_time(self):
        start = metrics_usage.timestamp(MONDAY)
        day = 86400
        self.con.execute("INSERT INTO metric_markers(at,label,kind) VALUES(?,'m','manual')", (start,))
        # Only an AI review before its production deploy; the first work run comes after (a later rework PR).
        self.pr("late", metrics.iso(start - day))
        self.con.executemany("""INSERT INTO metric_agent_runs(log,kind,ticket_gid,started_at,finished_at,tool,tokens)
                               VALUES(?,?,?,?,?,?,?)""", [
            ("review.log", "review", None, start - 3 * day, start - 2 * day, "claude", 250),
            ("late.log", "work", "late", start + day, start + day + 1, "codex", 700),
        ])
        self.con.execute("INSERT INTO metric_review_tokens VALUES('review.log','late',?,250)", (start - 2 * day,))
        before = metrics.report(self.con, mark_id=1, days=7, at=start + 7 * day)["comparison"]["before"]["values"]
        self.assertEqual(before["review_tokens"], {"value": 250, "n": 1})
        self.assertEqual(before["review_tokens_codex"], {"value": None, "n": 0})
        self.assertEqual(before["intervention_free_codex"], {"value": None, "n": 0})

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
            with patch.object(metrics_usage.runner, "LOGS", logs):
                self.assertEqual(metrics_usage.collect(self.con), 2)
                self.assertEqual(metrics_usage.measure(
                    work, metrics_usage._meta(work), start, start + 60, (start, start + 20), ("one", "two"),
                ), ("claude", 158, 3, [1, 1, 2], {"one": 104, "two": 54}))
                claude.unlink()
                self.assertEqual(metrics_usage.measure(work, metrics_usage._meta(work), start, start + 60)[1:3], (155, 3))
                codex.unlink()
                self.assertEqual(metrics_usage.collect(self.con), 0)
            rows = self.con.execute("""SELECT log,tool,tokens,tool_calls,help_calls,dev_calls,wait_calls
                                       FROM metric_agent_runs ORDER BY kind DESC""").fetchall()
            self.assertEqual([tuple(r) for r in rows], [
                (str(work), "claude", 158, 3, 1, 1, 2), (str(review), "codex", 100, 1, 1, 1, 1),
            ])
            shares = self.con.execute("SELECT ticket_gid,tokens FROM metric_review_tokens ORDER BY ticket_gid").fetchall()
            self.assertEqual([tuple(r) for r in shares], [("one", 40), ("two", 60)])
        self.assertIsNone(metrics_usage.DEV.search("which vite; npx vite build"))

    def test_infer_review_window_if_one_start_is_missing(self):
        start = metrics_usage.timestamp(MONDAY)
        self.con.execute("INSERT INTO metric_review_starts VALUES('review.log',?,'one')", (start + 4,))
        self.con.executemany("INSERT INTO reviews(ticket_gid,created_at,agent_log) VALUES(?,?,'review.log')", [
            ("one", metrics.iso(start + 9)), ("two", metrics.iso(start + 50)),
        ])
        bounds, owners = metrics_usage._review_windows(self.con, "review.log", start, start + 60)
        self.assertEqual(list(zip(bounds, owners)), [(start, "one"), (start + 10, "two")])


if __name__ == "__main__":
    unittest.main()
