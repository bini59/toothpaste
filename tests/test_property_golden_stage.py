"""Property-based and golden tests for staging.compute_stage and milestone.stage (TOOTHPASTE-307)."""
from __future__ import annotations

import json
import sqlite3
import unittest
from pathlib import Path
from unittest import mock

from _prop import assert_golden_json, booleans, forall, sampled_from
from ticket_pilot import milestone as M_PUB
from ticket_pilot import milestone_state as M
from ticket_pilot import staging as S
from ticket_pilot.domain import (
    BlockReason,
    PRMergeable,
    PRState,
    ReviewVerdict,
    RunState,
    Stage,
    WorkspaceStatus,
)
from ticket_pilot.storage import db as storage_db
from ticket_pilot.storage import schema

GOLDEN_DIR = Path(__file__).resolve().parent / "golden"

_RULES_BOTH: dict[str, dict[str, object]] = {
    "repo_stg": {
        "staging": {"branch": "staging"},
        "prod": {"branch": "main"},
        "via": None,
        "target": "main",
        "modes": ["staging", "direct", "promote", "all"],
        "train": True,
        "merge": "merge",
    },
    "repo_direct": {
        "staging": None,
        "prod": {"branch": "main"},
        "via": None,
        "target": "main",
        "modes": ["direct"],
        "train": False,
        "merge": "merge",
    },
}


_TEMPLATE_DB: sqlite3.Connection | None = None


def _mem_db() -> sqlite3.Connection:
    global _TEMPLATE_DB
    if _TEMPLATE_DB is None:
        tmpl = sqlite3.connect(":memory:")
        tmpl.executescript(schema.SCHEMA)
        storage_db._migrate(tmpl)
        tmpl.execute("INSERT INTO repos(name, path, github) VALUES ('repo_stg', '/tmp/rs', 'o/rs')")
        tmpl.execute("INSERT INTO repos(name, path, github) VALUES ('repo_direct', '/tmp/rd', 'o/rd')")
        tmpl.commit()
        _TEMPLATE_DB = tmpl
    con = sqlite3.connect(":memory:")
    con.row_factory = sqlite3.Row
    _TEMPLATE_DB.backup(con)
    return con


def _setup_case(con: sqlite3.Connection, spec: dict[str, object]) -> dict[str, object]:
    gid = str(spec["gid"])
    source = str(spec.get("source", "asana"))
    parent_gid = spec.get("parent_gid")
    in_ms = int(bool(spec.get("in_milestone", False)))
    project_gid = str(spec.get("project_gid", "proj-1"))
    repo_mode = str(spec.get("repo_mode", "single_stg"))

    if repo_mode == "single_stg":
        con.execute("INSERT OR IGNORE INTO project_map(project_gid, repo, role) VALUES (?, 'repo_stg', 'app')", (project_gid,))
    elif repo_mode == "single_direct":
        con.execute("INSERT OR IGNORE INTO project_map(project_gid, repo, role) VALUES (?, 'repo_direct', 'app')", (project_gid,))
    elif repo_mode == "multi":
        con.execute("INSERT OR IGNORE INTO project_map(project_gid, repo, role) VALUES (?, 'repo_stg', 'api')", (project_gid,))
        con.execute("INSERT OR IGNORE INTO project_map(project_gid, repo, role) VALUES (?, 'repo_direct', 'web')", (project_gid,))

    if spec.get("has_unmet_dep"):
        con.execute(
            "INSERT OR IGNORE INTO tickets(gid,key,name,has_tag,assigned) VALUES ('dep1','DEP-1','dep',1,1)"
        )
    deps_json = json.dumps([{"gid": "dep1", "completed": False}]) if spec.get("has_unmet_dep") else "[]"
    open_deps = 1 if spec.get("has_unmet_dep") else 0

    tags_json = json.dumps(["tp-milestone"]) if spec.get("has_milestone_tag") else "[]"
    con.execute(
        """INSERT INTO tickets(
               gid, key, name, project_gid, parent_gid, tags, has_tag, deps_json, open_deps,
               completed, assigned, repo_override, skip, approve_requested_at,
               review_override, review_override_sha, in_milestone, milestone_error, ms_done_at
           ) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)""",
        (
            gid,
            str(spec.get("key", gid)),
            "case",
            project_gid,
            parent_gid,
            tags_json,
            int(bool(spec.get("has_tag", True))),
            deps_json,
            open_deps,
            int(bool(spec.get("completed", False))),
            int(bool(spec.get("assigned", True))),
            spec.get("repo_override"),
            int(bool(spec.get("skip", False))),
            "2026-12-09T01:00:00+00:00" if spec.get("approve_requested") else None,
            "ok" if spec.get("review_override") else None,
            str(spec.get("head_sha", "h1")) if spec.get("review_override") else None,
            in_ms,
            spec.get("milestone_error"),
            "2026-12-09T01:00:00+00:00" if spec.get("ms_done") else None,
        ),
    )

    if source == "notion" and spec.get("uses_milestone_kind"):
        con.execute(
            "INSERT OR IGNORE INTO config_projects(id, name, source, notion_json) VALUES (?, 'NotionProj', 'notion', ?)",
            (
                project_gid.removeprefix("notion:"),
                json.dumps({"milestone_kind_property": "Kind", "milestone_kind_value": "Milestone"}),
            ),
        )

    if gid.startswith("ms:") and spec.get("ms_subtask_busy"):
        con.execute(
            "INSERT INTO tickets(gid,key,name,parent_gid,in_milestone,has_tag,assigned) VALUES ('sub-busy','SUB-B','b',?,1,1,1)",
            (parent_gid,),
        )
    if gid.startswith("ms:") and spec.get("ms_merged_since"):
        con.execute(
            "INSERT INTO tickets(gid,key,name,parent_gid,in_milestone,has_tag,assigned) VALUES ('sub-m','SUB-M','m',?,1,1,1)",
            (parent_gid,),
        )
        con.execute(
            "INSERT INTO prs(url,ticket_gid,repo,number,state,base,merged_at) VALUES ('u-sub-m','sub-m','repo_stg',90,'MERGED',?,'2026-12-09T05:00:00+00:00')",
            (M.branch(str(parent_gid)),),
        )

    run_state = spec.get("run_state")
    if run_state is not None:
        rid = con.execute(
            "INSERT INTO runs(ticket_gid,repo,worktree_path,ws_status,ws_comment,block_reason,state) VALUES (?,?,?,?,?,?,?)",
            (
                gid,
                str(spec.get("run_repo", "repo_stg")),
                "/tmp/wt",
                spec.get("ws_status", WorkspaceStatus.TODO),
                spec.get("ws_comment"),
                spec.get("block_reason"),
                run_state,
            ),
        ).lastrowid
        pr_state = spec.get("pr_state")
        if pr_state is not None:
            head_sha = str(spec.get("head_sha", "h1"))
            pr_url = str(spec.get("pr_url", f"https://github.com/o/r/pull/{rid}"))
            pr_repo = str(spec.get("run_repo", "repo_stg"))
            pr_base = str(spec.get("pr_base", "staging"))
            con.execute(
                """INSERT INTO prs(url,run_id,ticket_gid,repo,number,state,head_sha,base,merged_at,release_id,mergeable,prod_at,conflict_sha)
                   VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?)""",
                (
                    pr_url,
                    rid,
                    gid,
                    pr_repo,
                    int(rid or 1),
                    pr_state,
                    head_sha,
                    pr_base,
                    spec.get("pr_merged_at"),
                    spec.get("pr_release_id"),
                    spec.get("mergeable"),
                    spec.get("pr_prod_at"),
                    spec.get("conflict_sha"),
                ),
            )
            verdict = spec.get("review_verdict")
            if verdict is not None:
                con.execute(
                    "INSERT INTO reviews(pr_url,ticket_gid,head_sha,verdict,rework_at) VALUES (?,?,?,?,?)",
                    (
                        pr_url,
                        gid,
                        head_sha,
                        verdict,
                        "2026-12-09T01:30:00+00:00" if spec.get("rework_at") else None,
                    ),
                )
        if spec.get("active_deploy"):
            prs_json = json.dumps([{"url": spec.get("pr_url", f"https://github.com/o/r/pull/{rid}"), "ticket_gid": gid}])
            con.execute(
                "INSERT INTO releases(day,repo,status,mode,ticket_gid,prs_json) VALUES ('2026-12-09','repo_stg','deploying','direct',?,?)",
                (gid, prs_json),
            )

    if spec.get("carrying_pr_state"):
        m_gid = f"ms:{parent_gid}:repo_stg"
        con.execute(
            "INSERT OR IGNORE INTO tickets(gid,key,name,parent_gid,in_milestone,has_tag,assigned,repo_override) VALUES (?,?,?, ?,1,1,1,'repo_stg')",
            (m_gid, "MS-1", "ms", parent_gid),
        )
        m_url = "https://github.com/o/r/pull/999"
        con.execute(
            "INSERT INTO prs(url,ticket_gid,repo,number,state,base,merged_at,release_id,prod_at) VALUES (?,?,?,?,?,?,?,?,?)",
            (
                m_url,
                m_gid,
                "repo_stg",
                999,
                spec["carrying_pr_state"],
                "staging",
                spec.get("carrying_merged_at", "2026-12-09T02:00:00+00:00"),
                spec.get("carrying_release_id"),
                spec.get("carrying_prod_at"),
            ),
        )
        if spec.get("carrying_active_deploy"):
            con.execute(
                "INSERT INTO releases(day,repo,status,mode,ticket_gid,prs_json) VALUES ('2026-12-09','repo_stg','deploying','all',?,?)",
                (m_gid, json.dumps([{"url": m_url, "ticket_gid": m_gid}])),
            )

    t = con.execute("SELECT * FROM tickets WHERE gid=?", (gid,)).fetchone()
    return dict(t)


class ComputeStagePropertyAndGoldenTest(unittest.TestCase):
    def setUp(self) -> None:
        for p in (
            mock.patch.object(S, "repo_rules", side_effect=lambda name: _RULES_BOTH.get(name)),
            mock.patch.object(M, "repo_rules", side_effect=lambda name: _RULES_BOTH.get(name)),
            mock.patch.object(S, "feature_base", return_value="staging"),
        ):
            p.start()
            self.addCleanup(p.stop)

    @forall(
        booleans(),
        booleans(),
        booleans(),
        booleans(),
        sampled_from((None, RunState.ACTIVE, RunState.FINISHED, RunState.ABANDONED)),
        sampled_from((WorkspaceStatus.TODO, WorkspaceStatus.IN_PROGRESS, WorkspaceStatus.IN_REVIEW, WorkspaceStatus.COMPLETED)),
        sampled_from((None, PRState.OPEN, PRState.MERGED, PRState.CLOSED)),
        sampled_from((None, BlockReason.BLOCKED, BlockReason.VIOLATION, BlockReason.REWORK_CAP)),
        sampled_from((None, ReviewVerdict.APPROVE, ReviewVerdict.CHANGES, ReviewVerdict.BLOCKED)),
        booleans(),
        examples=140,
    )
    def test_compute_stage_totality_determinism_and_precedence_invariants(
        self,
        completed: bool,
        assigned: bool,
        has_tag: bool,
        skip: bool,
        run_state: RunState | None,
        ws_status: WorkspaceStatus,
        pr_state: PRState | None,
        block_reason: BlockReason | None,
        review_verdict: ReviewVerdict | None,
        prod_verified: bool,
    ) -> None:
        con = _mem_db()
        try:
            spec: dict[str, object] = {
                "gid": "T-PROP",
                "completed": completed,
                "assigned": assigned,
                "has_tag": has_tag,
                "skip": skip,
                "run_state": run_state,
                "ws_status": ws_status,
                "pr_state": pr_state,
                "block_reason": block_reason,
                "review_verdict": review_verdict,
                "pr_prod_at": "2026-12-09T03:00:00+00:00" if prod_verified else None,
            }
            t = _setup_case(con, spec)
            s1 = S.compute_stage(con, t)
            s2 = S.compute_stage(con, t)
            self.assertIsInstance(s1, Stage)
            self.assertEqual(s1, s2)

            if completed:
                self.assertEqual(s1, Stage.DONE)
                return

            has_live_run = run_state in (RunState.ACTIVE, RunState.FINISHED)
            if has_live_run and pr_state is not None and prod_verified:
                self.assertEqual(s1, Stage.DONE)
                return

            if not has_live_run:
                # Unstarted tickets can never reach DONE or active-run stages.
                self.assertNotIn(s1, (Stage.DONE, Stage.DEPLOYING, Stage.STAGED, Stage.MERGED, Stage.PR_OPEN, Stage.REVIEWED))
                if not assigned:
                    self.assertEqual(s1, Stage.CLOSED)
                elif not has_tag:
                    self.assertEqual(s1, Stage.OPEN)
                elif skip:
                    self.assertEqual(s1, Stage.SKIPPED)
                return

            if pr_state is None:
                self.assertNotEqual(s1, Stage.DONE)
            elif pr_state == PRState.OPEN:
                self.assertNotEqual(s1, Stage.DONE)
                if block_reason == BlockReason.VIOLATION:
                    self.assertEqual(s1, Stage.BLOCKED)
        finally:
            con.close()

    @forall(
        booleans(),
        booleans(),
        booleans(),
        sampled_from(("none", "unverified", "deploying", "verified")),
        examples=80,
    )
    def test_compute_stage_subtask_carrying_pr_and_active_deploy_invariants(
        self,
        subtask_prod: bool,
        has_active_deploy: bool,
        pr_closed: bool,
        carrying_state: str,
    ) -> None:
        con = _mem_db()
        try:
            spec: dict[str, object] = {
                "gid": "SUB-PROP",
                "parent_gid": "P-PROP",
                "in_milestone": True,
                "run_state": RunState.FINISHED,
                "pr_state": PRState.CLOSED if pr_closed else PRState.MERGED,
                "pr_base": "milestone/P-PROP",
                "pr_merged_at": "2026-12-09T01:00:00+00:00",
                "pr_prod_at": "2026-12-09T01:10:00+00:00" if subtask_prod else None,
                "active_deploy": has_active_deploy,
            }
            if carrying_state != "none":
                spec["carrying_pr_state"] = PRState.MERGED
                spec["carrying_merged_at"] = "2026-12-09T02:00:00+00:00"
                spec["carrying_active_deploy"] = carrying_state == "deploying"
                spec["carrying_prod_at"] = "2026-12-09T02:10:00+00:00" if carrying_state == "verified" else None

            t = _setup_case(con, spec)
            got = S.compute_stage(con, t)
            if subtask_prod:
                self.assertEqual(got, Stage.DONE)
            elif has_active_deploy:
                self.assertEqual(got, Stage.DEPLOYING)
            elif pr_closed:
                self.assertEqual(got, Stage.CLOSED)
            elif carrying_state == "none":
                self.assertEqual(got, Stage.MILESTONE)
            elif carrying_state == "verified":
                self.assertEqual(got, Stage.DONE)
            elif carrying_state == "deploying":
                self.assertEqual(got, Stage.DEPLOYING)
            else:
                self.assertEqual(got, Stage.STAGED)
        finally:
            con.close()

    def test_compute_stage_golden_covers_all_25_stages(self) -> None:
        cases: list[tuple[str, dict[str, object]]] = [
            ("open_untagged", {"gid": "T1", "has_tag": False}),
            ("open_milestone_parent", {"gid": "T2", "has_tag": True, "has_milestone_tag": True}),
            ("unmapped_project", {"gid": "T3", "repo_mode": "none"}),
            ("needs_repo_multi", {"gid": "T4", "repo_mode": "multi"}),
            ("waiting_dep", {"gid": "T5", "has_unmet_dep": True}),
            ("milestone_error_notion", {"gid": "notion:abc", "source": "notion", "milestone_error": "bad rel"}),
            ("needs_staging_notion_ms", {"gid": "notion:ms1", "source": "notion", "parent_gid": "notion:p1", "in_milestone": True, "repo_mode": "single_direct"}),
            ("queued_ready", {"gid": "T6"}),
            ("skipped_flag", {"gid": "T7", "skip": True}),
            ("skipped_dropped_notion", {"gid": "notion:drop1", "source": "notion", "assigned": False, "skip": True, "run_state": RunState.ABANDONED}),
            ("closed_unassigned", {"gid": "T8", "assigned": False}),
            ("closed_pr", {"gid": "T9", "run_state": RunState.FINISHED, "pr_state": PRState.CLOSED}),
            ("dispatched_todo", {"gid": "T10", "run_state": RunState.ACTIVE, "ws_status": WorkspaceStatus.TODO}),
            ("in_progress_working", {"gid": "T11", "run_state": RunState.ACTIVE, "ws_status": WorkspaceStatus.IN_PROGRESS}),
            ("agent_done_no_pr", {"gid": "T12", "run_state": RunState.ACTIVE, "ws_status": WorkspaceStatus.IN_REVIEW}),
            ("agent_done_rework_answered", {"gid": "T13", "run_state": RunState.ACTIVE, "ws_status": WorkspaceStatus.IN_REVIEW, "pr_state": PRState.OPEN, "review_verdict": ReviewVerdict.CHANGES, "rework_at": True}),
            ("blocked_no_pr", {"gid": "T14", "run_state": RunState.ACTIVE, "block_reason": BlockReason.BLOCKED}),
            ("blocked_violation_beats_approve", {"gid": "T15", "run_state": RunState.ACTIVE, "pr_state": PRState.OPEN, "block_reason": BlockReason.VIOLATION, "review_verdict": ReviewVerdict.APPROVE}),
            ("pr_open_waiting_review", {"gid": "T16", "run_state": RunState.ACTIVE, "ws_status": WorkspaceStatus.IN_REVIEW, "pr_state": PRState.OPEN}),
            ("conflict_open_pr", {"gid": "T17", "run_state": RunState.ACTIVE, "ws_status": WorkspaceStatus.IN_REVIEW, "pr_state": PRState.OPEN, "mergeable": PRMergeable.CONFLICTING}),
            ("rework_requested", {"gid": "T18", "run_state": RunState.ACTIVE, "ws_status": WorkspaceStatus.IN_REVIEW, "pr_state": PRState.OPEN, "review_verdict": ReviewVerdict.CHANGES}),
            ("reviewed_approved", {"gid": "T19", "run_state": RunState.ACTIVE, "ws_status": WorkspaceStatus.IN_REVIEW, "pr_state": PRState.OPEN, "review_verdict": ReviewVerdict.APPROVE}),
            ("approving_with_review_override", {"gid": "T20", "run_state": RunState.ACTIVE, "ws_status": WorkspaceStatus.IN_REVIEW, "pr_state": PRState.OPEN, "review_verdict": ReviewVerdict.CHANGES, "review_override": True, "approve_requested": True}),
            ("milestone_subtask_waiting", {"gid": "S21", "parent_gid": "P21", "in_milestone": True, "run_state": RunState.FINISHED, "pr_state": PRState.MERGED, "pr_base": "milestone/P21"}),
            ("collecting_milestone_ticket", {"gid": "ms:P22:repo_stg", "parent_gid": "P22", "in_milestone": True, "ms_subtask_busy": True}),
            ("ms_hold_milestone_ticket", {"gid": "ms:P23:repo_stg", "parent_gid": "P23", "in_milestone": True, "ms_subtask_busy": False, "ms_done": False}),
            ("staged_after_merge", {"gid": "T24", "run_state": RunState.FINISHED, "pr_state": PRState.MERGED, "pr_base": "staging"}),
            ("merged_direct_to_target", {"gid": "T25", "run_state": RunState.FINISHED, "pr_state": PRState.MERGED, "pr_base": "main"}),
            ("deploying_active_release", {"gid": "T26", "run_state": RunState.FINISHED, "pr_state": PRState.MERGED, "pr_base": "staging", "active_deploy": True}),
            ("done_completed_flag", {"gid": "T27", "completed": True}),
            ("done_prod_verified_pr", {"gid": "T28", "run_state": RunState.FINISHED, "pr_state": PRState.MERGED, "pr_base": "main", "pr_prod_at": "2026-12-09T04:00:00+00:00"}),
        ]

        actual: dict[str, str] = {}
        for name, spec in cases:
            con = _mem_db()
            try:
                t = _setup_case(con, spec)
                actual[name] = S.compute_stage(con, t).value
            finally:
                con.close()

        assert_golden_json(self, GOLDEN_DIR / "compute_stage.json", actual)
        self.assertEqual({s.value for s in Stage} - set(actual.values()), set())


class MilestoneStagePropertyAndGoldenTest(unittest.TestCase):
    def test_reexport_identity(self) -> None:
        self.assertIs(M_PUB.stage, M.stage)

    @forall(
        sampled_from(("asana", "notion", "github")),
        sampled_from(("none", "OPEN", "MERGED", "CLOSED")),
        booleans(),
        booleans(),
        booleans(),
        booleans(),
        examples=140,
    )
    def test_milestone_stage_contracts(
        self,
        source: str,
        pr_state: str,
        busy: bool,
        merged_since: bool,
        ms_done: bool,
        skip: bool,
    ) -> None:
        con = _mem_db()
        try:
            if source == "notion":
                parent = "notion:p1"
            elif source == "github":
                parent = "gh:o/rs#1"
            else:
                parent = "1001"
            ms_gid = M.ms_gid(parent, "repo_stg")
            t_dict = {
                "gid": ms_gid,
                "parent_gid": parent,
                "skip": int(skip),
                "ms_done_at": "2026-12-09T01:00:00+00:00" if ms_done else None,
            }
            con.execute(
                "INSERT INTO tickets(gid,key,name,parent_gid,in_milestone,has_tag,assigned,repo_override,skip,ms_done_at) "
                "VALUES (?,?,?,?,1,1,1,'repo_stg',?,?)",
                (ms_gid, "MS", "ms", parent, int(skip), t_dict["ms_done_at"]),
            )
            if busy:
                sub_gid = f"{source}:sub-busy" if source != "github" else "gh:o/rs#2"
                con.execute(
                    "INSERT INTO tickets(gid,key,name,parent_gid,in_milestone,has_tag,assigned) VALUES (?,?,?, ?,1,1,1)",
                    (sub_gid, "SB", "busy", parent),
                )
            if merged_since:
                sub_m_gid = f"{source}:sub-m" if source != "github" else "gh:o/rs#3"
                con.execute(
                    "INSERT INTO tickets(gid,key,name,parent_gid,in_milestone,has_tag,assigned,stage) VALUES (?,?,?, ?,1,1,1,'milestone')",
                    (sub_m_gid, "SM", "merged", parent),
                )
                con.execute(
                    "INSERT INTO prs(url,ticket_gid,repo,number,state,base,merged_at) VALUES (?,?,?,?,?,?,?)",
                    ("u-sub-m", sub_m_gid, "repo_stg", 50, "MERGED", M.branch(parent), "2026-12-09T04:00:00+00:00"),
                )
            pr_row = None
            if pr_state != "none":
                con.execute(
                    "INSERT INTO prs(url,ticket_gid,repo,number,state,base,merged_at) VALUES (?,?,?,?,?,?,?)",
                    (
                        "u-ms",
                        ms_gid,
                        "repo_stg",
                        51,
                        pr_state,
                        "staging",
                        "2026-12-09T02:00:00+00:00" if pr_state == "MERGED" else None,
                    ),
                )
                pr_row = con.execute("SELECT * FROM prs WHERE url='u-ms'").fetchone()

            got1 = M_PUB.stage(con, t_dict, pr_row)
            got2 = M_PUB.stage(con, t_dict, pr_row)
            self.assertEqual(got1, got2)
            self.assertIn(got1, (None, "skipped", "collecting", "ms_hold"))

            if pr_state == "none":
                if skip:
                    self.assertEqual(got1, "skipped")
                elif busy or ms_done:
                    self.assertEqual(got1, "collecting")
                else:
                    self.assertEqual(got1, "ms_hold")
            elif pr_state == "OPEN":
                if busy:
                    self.assertEqual(got1, "collecting")
                elif ms_done:
                    self.assertIsNone(got1)
                else:
                    self.assertEqual(got1, "ms_hold")
            elif pr_state == "MERGED":
                if busy or merged_since:
                    self.assertEqual(got1, "collecting" if (busy or ms_done) else "ms_hold")
                else:
                    self.assertIsNone(got1)
            elif pr_state == "CLOSED":
                self.assertIsNone(got1)

            if pr_row is not None:
                want_awaiting = pr_state != "MERGED" or (got1 is not None)
                self.assertEqual(M.awaiting_next_round(con, ms_gid), want_awaiting)
        finally:
            con.close()

    def test_milestone_stage_golden(self) -> None:
        matrix = [
            ("no_pr_skip", "asana", "none", False, False, False, True),
            ("no_pr_busy", "asana", "none", True, False, False, False),
            ("no_pr_ms_done", "notion", "none", False, False, True, False),
            ("no_pr_hold", "github", "none", False, False, False, False),
            ("open_pr_busy", "asana", "OPEN", True, False, True, False),
            ("open_pr_ready_with_done", "notion", "OPEN", False, False, True, False),
            ("open_pr_hold_without_done", "github", "OPEN", False, False, False, False),
            ("merged_pr_idle", "asana", "MERGED", False, False, True, False),
            ("merged_pr_new_busy_subtask", "notion", "MERGED", True, False, False, False),
            ("merged_pr_merged_since_no_done", "github", "MERGED", False, True, False, False),
            ("merged_pr_merged_since_with_done", "github", "MERGED", False, True, True, False),
            ("closed_pr_falls_through", "asana", "CLOSED", True, False, False, False),
        ]
        actual: dict[str, str | None] = {}
        for label, source, pr_state, busy, merged_since, ms_done, skip in matrix:
            con = _mem_db()
            try:
                parent = "notion:p1" if source == "notion" else ("gh:o/rs#1" if source == "github" else "1001")
                ms_gid = M.ms_gid(parent, "repo_stg")
                t_dict = {
                    "gid": ms_gid,
                    "parent_gid": parent,
                    "skip": int(skip),
                    "ms_done_at": "2026-12-09T01:00:00+00:00" if ms_done else None,
                }
                if busy:
                    sub_gid = f"{source}:sub-b" if source != "github" else "gh:o/rs#2"
                    con.execute(
                        "INSERT INTO tickets(gid,key,name,parent_gid,in_milestone,has_tag,assigned) VALUES (?,?,?, ?,1,1,1)",
                        (sub_gid, "SB", "b", parent),
                    )
                if merged_since:
                    sub_m_gid = f"{source}:sub-m" if source != "github" else "gh:o/rs#3"
                    con.execute(
                        "INSERT INTO tickets(gid,key,name,parent_gid,in_milestone,has_tag,assigned,stage) VALUES (?,?,?, ?,1,1,1,'milestone')",
                        (sub_m_gid, "SM", "m", parent),
                    )
                    con.execute(
                        "INSERT INTO prs(url,ticket_gid,repo,number,state,base,merged_at) VALUES (?,?,?,?,?,?,?)",
                        ("u-sm", sub_m_gid, "repo_stg", 60, "MERGED", M.branch(parent), "2026-12-09T04:00:00+00:00"),
                    )
                pr_row = None
                if pr_state != "none":
                    con.execute(
                        "INSERT INTO prs(url,ticket_gid,repo,number,state,base,merged_at) VALUES (?,?,?,?,?,?,?)",
                        ("u-m", ms_gid, "repo_stg", 61, pr_state, "staging", "2026-12-09T02:00:00+00:00" if pr_state == "MERGED" else None),
                    )
                    pr_row = con.execute("SELECT * FROM prs WHERE url='u-m'").fetchone()
                actual[label] = M_PUB.stage(con, t_dict, pr_row)
            finally:
                con.close()

        assert_golden_json(self, GOLDEN_DIR / "milestone_stage.json", actual)


if __name__ == "__main__":
    unittest.main()
