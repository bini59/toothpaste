"""Tests for domain enums, typed records, block_reason promotion, and compute_stage."""
from __future__ import annotations

import sqlite3
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from ticket_pilot import checks, pipeline as P, pr_tracking, release, review
from ticket_pilot.storage import db as storage_db
from ticket_pilot.storage import schema
from ticket_pilot.domain import (
    BlockReason,
    PRRecord,
    ReleaseRecord,
    ReleaseStatus,
    ReviewRecord,
    ReviewVerdict,
    RunOrigin,
    RunRecord,
    RunState,
    Stage,
    TicketRecord,
    TicketSource,
    infer_block_reason,
    is_milestone_gid,
    run_block_reason,
    ticket_source,
)


class DomainTypesTest(unittest.TestCase):
    def test_enums_and_stage_order(self):
        self.assertEqual(len(Stage), 25)
        self.assertEqual(list(P.STAGE_ORDER), list(Stage))
        self.assertEqual({s.value for s in RunState}, {"active", "finished", "abandoned"})
        self.assertEqual({o.value for o in RunOrigin}, {"dispatch", "adopt", "milestone"})
        self.assertEqual({v.value for v in ReviewVerdict}, {"approve", "changes", "blocked"})
        self.assertEqual(
            {s.value for s in ReleaseStatus},
            {"requested", "pending", "running", "deploying", "done", "aborted", "failed", "cancelled", "empty"},
        )
        self.assertEqual({s.value for s in TicketSource}, {"asana", "github", "notion", "none"})
        self.assertEqual(
            {b.value for b in BlockReason},
            {"blocked", "paused", "violation", "agent_exit", "agent_timeout", "agent_limit", "rework_cap", "check_fail"},
        )

    def test_ticket_source_and_milestone_helpers(self):
        self.assertEqual(ticket_source(None), TicketSource.NONE)
        self.assertEqual(ticket_source(""), TicketSource.NONE)
        self.assertEqual(ticket_source("123456"), TicketSource.ASANA)
        self.assertEqual(ticket_source("gh:o/r#1"), TicketSource.GITHUB)
        self.assertEqual(ticket_source("notion:proj-1"), TicketSource.NOTION)
        self.assertEqual(ticket_source("ms:notion:p1:app"), TicketSource.NONE)
        self.assertEqual(ticket_source("ms:notion:p1:app", unwrap_milestone=True), TicketSource.NOTION)
        self.assertEqual(ticket_source("ms:gh:o/r#1:app", unwrap_milestone=True), TicketSource.GITHUB)
        self.assertEqual(ticket_source("ms:12345:app", unwrap_milestone=True), TicketSource.ASANA)
        self.assertTrue(is_milestone_gid("ms:123:app"))
        self.assertFalse(is_milestone_gid("notion:123"))
        self.assertFalse(is_milestone_gid(None))

    def test_infer_and_run_block_reason(self):
        self.assertIsNone(infer_block_reason(None))
        self.assertIsNone(infer_block_reason("PR #12 ready"))
        self.assertEqual(infer_block_reason("BLOCKED: need credentials"), BlockReason.BLOCKED)
        self.assertEqual(infer_block_reason("blocked: lowercase"), BlockReason.BLOCKED)
        self.assertEqual(infer_block_reason("BLOCKED: 규칙 위반: merged directly"), BlockReason.VIOLATION)
        self.assertEqual(infer_block_reason("[violation] pushed to main"), BlockReason.VIOLATION)
        self.assertEqual(
            infer_block_reason("BLOCKED: agent exited (code 1) without marking the PR ready; log /tmp/a.log"),
            BlockReason.AGENT_EXIT,
        )
        self.assertEqual(
            infer_block_reason("BLOCKED: agent stopped after 60 min (agent_max_min) without marking the PR ready"),
            BlockReason.AGENT_TIMEOUT,
        )
        self.assertEqual(
            infer_block_reason(
                "BLOCKED: agent stopped after exceeding tool calls 301/300 (agent_max_tool_calls) without marking the PR ready"
            ),
            BlockReason.AGENT_LIMIT,
        )
        self.assertEqual(
            infer_block_reason(
                "BLOCKED: agent stopped after exceeding tokens 40,000,001/40,000,000 (agent_max_tokens) without marking the PR ready"
            ),
            BlockReason.AGENT_LIMIT,
        )
        self.assertEqual(
            infer_block_reason("BLOCKED: AI 리뷰가 3번 고친 뒤에도 수정 요청 (PR #1). 계속 / 방향 변경 / 그만두기?"),
            BlockReason.REWORK_CAP,
        )
        self.assertEqual(
            infer_block_reason("BLOCKED: tp 검사가 계속 실패해요 (PR #1, 새 커밋 없음)."),
            BlockReason.CHECK_FAIL,
        )

        self.assertIsNone(run_block_reason(None))
        self.assertEqual(
            run_block_reason({"block_reason": "violation", "ws_comment": "anything without prefix"}),
            BlockReason.VIOLATION,
        )
        self.assertEqual(
            run_block_reason({"block_reason": None, "ws_comment": "BLOCKED: legacy question"}),
            BlockReason.BLOCKED,
        )

    def test_domain_record_from_row(self):
        con = sqlite3.connect(":memory:")
        con.row_factory = sqlite3.Row
        con.executescript(schema.SCHEMA)
        storage_db._migrate(con)
        con.execute(
            "INSERT INTO tickets(gid, key, name, stage, has_tag, assigned) VALUES('gh:o/r#1', 'GH-1', 'Fix', 'pr_open', 1, 1)"
        )
        rid = con.execute(
            "INSERT INTO runs(ticket_gid, repo, ws_status, ws_comment, block_reason, state, origin) "
            "VALUES('gh:o/r#1', 'app', 'todo', 'need input', 'blocked', 'active', 'dispatch')"
        ).lastrowid
        con.execute(
            "INSERT INTO prs(url, run_id, ticket_gid, repo, number, state, head_sha, mergeable) "
            "VALUES('https://github.com/o/r/pull/1', ?, 'gh:o/r#1', 'app', 1, 'OPEN', ?, 'MERGEABLE')",
            (rid, "a" * 40),
        )
        rvid = con.execute(
            "INSERT INTO reviews(pr_url, ticket_gid, head_sha, verdict, summary) "
            "VALUES('https://github.com/o/r/pull/1', 'gh:o/r#1', ?, 'approve', 'lgtm')",
            ("a" * 40,),
        ).lastrowid
        relid = con.execute(
            "INSERT INTO releases(day, repo, status) VALUES('2026-12-09', 'app', 'deploying')"
        ).lastrowid

        t = TicketRecord.from_row(con.execute("SELECT * FROM tickets WHERE gid='gh:o/r#1'").fetchone())
        r = RunRecord.from_row(con.execute("SELECT * FROM runs WHERE id=?", (rid,)).fetchone())
        pr = PRRecord.from_row(con.execute("SELECT * FROM prs WHERE run_id=?", (rid,)).fetchone())
        rv = ReviewRecord.from_row(con.execute("SELECT * FROM reviews WHERE id=?", (rvid,)).fetchone())
        rel = ReleaseRecord.from_row(con.execute("SELECT * FROM releases WHERE id=?", (relid,)).fetchone())

        self.assertEqual(t.stage, Stage.PR_OPEN)
        self.assertEqual(r.block_reason, BlockReason.BLOCKED)
        self.assertEqual(r.state, RunState.ACTIVE)
        self.assertEqual(r.origin, RunOrigin.DISPATCH)
        self.assertEqual(run_block_reason(r), BlockReason.BLOCKED)
        self.assertEqual(pr.state.value, "OPEN")
        self.assertEqual(rv.verdict, ReviewVerdict.APPROVE)
        self.assertEqual(rel.status, ReleaseStatus.DEPLOYING)


class BlockReasonPipelineTest(unittest.TestCase):
    def setUp(self):
        self.con = sqlite3.connect(":memory:")
        self.con.row_factory = sqlite3.Row
        self.con.execute("PRAGMA foreign_keys=ON")
        self.con.executescript(schema.SCHEMA)
        storage_db._migrate(self.con)
        self.con.execute("INSERT INTO repos(name, github) VALUES('app', 'o/app')")
        self.con.execute(
            "INSERT INTO tickets(gid, key, name, has_tag, assigned, repo_override) VALUES('T1', 'T-1', 'Task', 1, 1, 'app')"
        )

    def test_compute_stage_uses_explicit_block_reason_without_prefix(self):
        rid = self.con.execute(
            "INSERT INTO runs(ticket_gid, repo, ws_status, ws_comment, block_reason, state) "
            "VALUES('T1', 'app', 'todo', 'plain comment without blocked prefix', 'blocked', 'active')"
        ).lastrowid
        t = self.con.execute("SELECT * FROM tickets WHERE gid='T1'").fetchone()
        self.assertEqual(P.compute_stage(self.con, t), Stage.BLOCKED)

        # Violation block_reason takes precedence even with an approved PR and no VIOLATION prefix
        self.con.execute(
            "INSERT INTO prs(url, run_id, ticket_gid, repo, number, state, head_sha) "
            "VALUES('https://github.com/o/app/pull/1', ?, 'T1', 'app', 1, 'OPEN', ?)",
            (rid, "b" * 40),
        )
        self.con.execute(
            "INSERT INTO reviews(pr_url, ticket_gid, head_sha, verdict, summary) "
            "VALUES('https://github.com/o/app/pull/1', 'T1', ?, 'changes', 'fix')",
            ("b" * 40,),
        )
        self.con.execute(
            "UPDATE runs SET block_reason='violation', ws_comment='custom non-prefixed violation' WHERE id=?",
            (rid,),
        )
        self.assertEqual(P.compute_stage(self.con, t), Stage.BLOCKED)
        with self.assertRaisesRegex(SystemExit, "규칙 위반"):
            release._validate_override_review(self.con, t)

    def test_ws_set_flag_violation_agent_exits_rework_and_check_fail_set_and_clear_block_reason(self):
        with tempfile.TemporaryDirectory() as tmp:
            wt = Path(tmp).resolve() / "wt"
            wt.mkdir()
            rid = self.con.execute(
                "INSERT INTO runs(ticket_gid, repo, worktree_path, worktree_name, branch, terminal, ws_status, state) "
                "VALUES('T1', 'app', ?, 'wt', 'tp/t1', '1 /tmp/a.log', 'in-progress', 'active')",
                (str(wt),),
            ).lastrowid
            self.con.execute(
                "INSERT INTO prs(url, run_id, ticket_gid, repo, number, state, head_sha) "
                "VALUES('https://github.com/o/app/pull/9', ?, 'T1', 'app', 9, 'OPEN', ?)",
                (rid, "c" * 40),
            )
            self.con.commit()

            with mock.patch.object(pr_tracking, "db", lambda: self.con), \
                    mock.patch.object(pr_tracking, "run", return_value=mock.Mock(stdout=str(wt))), \
                    mock.patch.object(pr_tracking, "refresh_prs"), \
                    mock.patch.object(pr_tracking.MU, "workspace_signal"), \
                    mock.patch.object(pr_tracking.N, "project_layout", return_value=[]), \
                    mock.patch.object(pr_tracking.wake, "notify"):
                pr_tracking.ws_set("todo", "BLOCKED: need clarification", str(wt), restage=P.restage)
                row = self.con.execute("SELECT block_reason FROM runs WHERE id=?", (rid,)).fetchone()
                self.assertEqual(row["block_reason"], BlockReason.BLOCKED)

                pr_tracking.ws_set("in-review", "PR #9 ready", str(wt), restage=P.restage)
                row = self.con.execute("SELECT block_reason FROM runs WHERE id=?", (rid,)).fetchone()
                self.assertIsNone(row["block_reason"])

            with mock.patch.object(pr_tracking.R, "running", return_value=False), \
                    mock.patch.object(pr_tracking.N, "project_layout", return_value=[]):
                self.assertTrue(pr_tracking.flag_violation(self.con, self.con.execute("SELECT * FROM runs WHERE id=?", (rid,)).fetchone(), "pushed directly", "abc1234"))
                self.assertEqual(
                    self.con.execute("SELECT block_reason FROM runs WHERE id=?", (rid,)).fetchone()["block_reason"],
                    BlockReason.VIOLATION,
                )

            self.con.execute("UPDATE runs SET ws_status='in-progress', ws_comment=NULL, block_reason=NULL WHERE id=?", (rid,))
            with mock.patch.object(pr_tracking.R, "is_handle", return_value=True), \
                    mock.patch.object(pr_tracking.R, "agent_state", return_value=(False, 1)), \
                    mock.patch.object(pr_tracking.R, "last_message", return_value="crash"), \
                    mock.patch.object(pr_tracking.N, "project_layout", return_value=[]), \
                    mock.patch.object(pr_tracking.MU, "workspace_signal"):
                pr_tracking.agent_exits(self.con, run_ids=[rid])
                self.assertEqual(
                    self.con.execute("SELECT block_reason FROM runs WHERE id=?", (rid,)).fetchone()["block_reason"],
                    BlockReason.AGENT_EXIT,
                )

            # _escalate_unchanged sets CHECK_FAIL
            self.con.execute("UPDATE runs SET ws_status='in-review', ws_comment=NULL, block_reason=NULL WHERE id=?", (rid,))
            self.con.execute(
                "INSERT INTO reviews(pr_url, ticket_gid, head_sha, verdict, summary, source, rework_at) "
                "VALUES('https://github.com/o/app/pull/9', 'T1', ?, 'changes', 'lint fail', 'check', '2026-12-01')",
                ("c" * 40,),
            )
            p_row = self.con.execute(checks._PR_SQL, ("https://github.com/o/app/pull/9",)).fetchone()
            with mock.patch.object(P.N, "project_layout", return_value=[]), \
                    mock.patch.object(P, "db", lambda: self.con):
                self.assertTrue(checks._escalate_unchanged(self.con, p_row))
                self.assertEqual(
                    self.con.execute("SELECT block_reason FROM runs WHERE id=?", (rid,)).fetchone()["block_reason"],
                    BlockReason.CHECK_FAIL,
                )

            # escalate_rework sets REWORK_CAP, and rework clears block_reason
            self.con.execute("UPDATE runs SET ws_status='in-review', ws_comment=NULL, block_reason=NULL WHERE id=?", (rid,))
            t_row = self.con.execute("SELECT * FROM tickets WHERE gid='T1'").fetchone()
            with mock.patch.object(review.N, "project_layout", return_value=[]):
                self.assertTrue(review.escalate_rework(self.con, t_row, cap=1))
                self.assertEqual(
                    self.con.execute("SELECT block_reason FROM runs WHERE id=?", (rid,)).fetchone()["block_reason"],
                    BlockReason.REWORK_CAP,
                )

            with mock.patch.object(review, "relaunch", return_value="2 /tmp/b.log"), \
                    mock.patch.object(review, "write_brief"):
                self.assertTrue(review.rework(self.con, t_row))
                self.assertIsNone(self.con.execute("SELECT block_reason FROM runs WHERE id=?", (rid,)).fetchone()["block_reason"])
