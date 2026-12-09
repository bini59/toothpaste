"""Formal model checker tests and live runtime transition conformance tests (TOOTHPASTE-307)."""
from __future__ import annotations

import json
import sqlite3
import unittest
from dataclasses import replace
from unittest import mock

from ticket_pilot import deploy as D
from ticket_pilot import milestone_state as M
from ticket_pilot import pipeline as P
from ticket_pilot import release as REL
from ticket_pilot import review as REV
from ticket_pilot import staging as S
from ticket_pilot import state_machine as SM
from ticket_pilot import track as TR
from ticket_pilot.domain import PRMergeable, PRState, ReleaseStatus, RunState, Stage, WorkspaceStatus
from ticket_pilot.storage import db as storage_db
from ticket_pilot.storage import schema


def _mem_db() -> sqlite3.Connection:
    con = sqlite3.connect(":memory:")
    con.row_factory = sqlite3.Row
    con.executescript(schema.SCHEMA)
    storage_db._migrate(con)
    return con


class TransitionTableAndModelCheckTest(unittest.TestCase):
    def test_transition_tables_complete_and_all_states_reachable(self) -> None:
        self.assertEqual(SM.check_transition_table_completeness(), [])

        unreachable_stages = SM.find_unreachable_states(
            SM.TICKET_STAGE_TRANSITIONS,
            (Stage.OPEN, Stage.COLLECTING),
        )
        self.assertEqual(unreachable_stages, frozenset())

        unreachable_releases = SM.find_unreachable_states(
            SM.RELEASE_STATUS_TRANSITIONS,
            (ReleaseStatus.REQUESTED, ReleaseStatus.PENDING, ReleaseStatus.EMPTY),
        )
        self.assertEqual(unreachable_releases, frozenset())

        self.assertTrue(SM.is_allowed_stage_transition(Stage.QUEUED, Stage.QUEUED, allow_self=True))
        self.assertFalse(SM.is_allowed_stage_transition(Stage.QUEUED, Stage.QUEUED, allow_self=False))
        self.assertFalse(SM.is_allowed_stage_transition(Stage.QUEUED, Stage.DONE))
        self.assertFalse(SM.is_allowed_stage_transition(Stage.PR_OPEN, Stage.STAGED))
        self.assertFalse(SM.is_allowed_release_transition(ReleaseStatus.DONE, ReleaseStatus.RUNNING))

    def test_ticket_lifecycle_bfs_invariants_and_full_stage_coverage(self) -> None:
        no_unblock = SM.check_ticket_lifecycle_model(rework_cap=2, owner_unblock_budget=0)
        self.assertEqual(no_unblock.violations, ())
        self.assertEqual(no_unblock.deadlocks, ())
        self.assertGreater(no_unblock.states_explored, 100)

        with_unblock = SM.check_ticket_lifecycle_model(rework_cap=2, owner_unblock_budget=1)
        self.assertEqual(with_unblock.violations, ())
        self.assertEqual(with_unblock.deadlocks, ())
        self.assertGreater(with_unblock.states_explored, no_unblock.states_explored)

        all_stage_labels = {s.value for s in Stage}
        self.assertEqual(all_stage_labels - with_unblock.reachable_labels, set())

    def test_no_unbounded_rework_loop_without_owner_unblock(self) -> None:
        self.assertIsNone(SM.check_no_unbounded_rework_loop(rework_cap=2))
        self.assertIsNone(SM.check_no_unbounded_rework_loop(rework_cap=0))

    def test_deploy_completion_bfs_invariants_and_status_coverage(self) -> None:
        res = SM.check_deploy_completion_model()
        self.assertEqual(res.violations, ())
        self.assertEqual(res.deadlocks, ())
        self.assertGreater(res.states_explored, 50)

        seen_train = {lbl.split(",")[0].split("=")[1] for lbl in res.reachable_labels}
        seen_dash = {lbl.split(",")[1].split("=")[1] for lbl in res.reachable_labels}
        seen_all = (seen_train | seen_dash) - {"none"}
        self.assertEqual(seen_all, {s.value for s in ReleaseStatus})

    def test_negative_self_tests_catch_injected_bugs(self) -> None:
        # 1. Inject an unverified completion shortcut from QUEUED -> DONE.
        def buggy_unverified_step(s: SM.TicketLifecycleState) -> list[tuple[str, SM.TicketLifecycleState]]:
            steps = SM.ticket_transitions(s)
            if s.stage == Stage.QUEUED:
                steps.append(("bug:unverified_complete", replace(s, stage=Stage.DONE, automated_completed=True)))
            return steps

        res_unverified = SM.bfs_model_check(
            SM.ticket_initial_states(rework_cap=1, owner_unblock_budget=0),
            buggy_unverified_step,
            (
                (
                    "no_unverified_completion",
                    lambda s: "unverified" if s.automated_completed and not s.prod_verified else None,
                ),
            ),
        )
        self.assertTrue(any(v.invariant == "no_unverified_completion" for v in res_unverified.violations))
        self.assertTrue(all(len(v.trace) >= 2 for v in res_unverified.violations))

        # 2. Inject a missing busy_release guard allowing train and dash to deploy simultaneously.
        def buggy_double_deploy_step(s: SM.DeployCompletionState) -> list[tuple[str, SM.DeployCompletionState]]:
            steps = SM.deploy_transitions(s)
            if s.repo_train_status == ReleaseStatus.DEPLOYING and s.repo_dash_status is None:
                steps.append((
                    "bug:concurrent_dash_deploy",
                    replace(
                        s,
                        repo_dash_status=ReleaseStatus.DEPLOYING,
                        prod_merge_count=s.prod_merge_count + 1,
                    ),
                ))
            return steps

        res_double = SM.bfs_model_check(
            SM.deploy_initial_states(),
            buggy_double_deploy_step,
            (
                (
                    "no_concurrent_active_repo_deploys",
                    lambda s: (
                        "concurrent deploy"
                        if s.repo_train_status == ReleaseStatus.DEPLOYING
                        and s.repo_dash_status in (ReleaseStatus.RUNNING, ReleaseStatus.DEPLOYING)
                        else None
                    ),
                ),
                (
                    "no_double_prod_merge",
                    lambda s: "double prod merge" if s.prod_merge_count > 1 else None,
                ),
            ),
        )
        inv_names = {v.invariant for v in res_double.violations}
        self.assertIn("no_concurrent_active_repo_deploys", inv_names)
        self.assertIn("no_double_prod_merge", inv_names)

        # 3. Inject an uncapped rework loop (rework_rounds fails to increment).
        def buggy_rework_loop(s: SM.TicketLifecycleState) -> list[tuple[str, SM.TicketLifecycleState]]:
            if s.stage == Stage.REWORK:
                return [("bug:uncapped_rework", replace(s, stage=Stage.IN_PROGRESS, review_verdict="none"))]
            return SM.ticket_transitions(s)

        cycle = SM.has_cycle_on_states(
            SM.ticket_initial_states(rework_cap=2, owner_unblock_budget=0),
            buggy_rework_loop,
            node_filter=lambda s: s.stage == Stage.REWORK,
        )
        self.assertIsNotNone(cycle)

        # 4. Inject an unreachable phantom stage into a copy of the transition table.
        bad_table = {
            **SM.TICKET_STAGE_TRANSITIONS,
            Stage.OPEN: frozenset(SM.TICKET_STAGE_TRANSITIONS[Stage.OPEN] - {Stage.MILESTONE_ERROR}),
            Stage.UNMAPPED: frozenset(SM.TICKET_STAGE_TRANSITIONS[Stage.UNMAPPED] - {Stage.MILESTONE_ERROR}),
            Stage.NEEDS_REPO: frozenset(SM.TICKET_STAGE_TRANSITIONS[Stage.NEEDS_REPO] - {Stage.MILESTONE_ERROR}),
            Stage.WAITING_DEP: frozenset(SM.TICKET_STAGE_TRANSITIONS[Stage.WAITING_DEP] - {Stage.MILESTONE_ERROR}),
            Stage.NEEDS_STAGING: frozenset(SM.TICKET_STAGE_TRANSITIONS[Stage.NEEDS_STAGING] - {Stage.MILESTONE_ERROR}),
            Stage.QUEUED: frozenset(SM.TICKET_STAGE_TRANSITIONS[Stage.QUEUED] - {Stage.MILESTONE_ERROR}),
            Stage.SKIPPED: frozenset(SM.TICKET_STAGE_TRANSITIONS[Stage.SKIPPED] - {Stage.MILESTONE_ERROR}),
        }
        self.assertIn(Stage.MILESTONE_ERROR, SM.find_unreachable_states(bad_table, (Stage.OPEN, Stage.COLLECTING)))


class RuntimeTransitionConformanceTest(unittest.TestCase):
    def setUp(self) -> None:
        self.con = _mem_db()
        self.addCleanup(self.con.close)
        self.con.execute("INSERT INTO repos(name, path, github) VALUES ('r', '/tmp/r', 'o/r')")
        self.rules = {
            "r": {
                "staging": {"branch": "staging"},
                "prod": {"branch": "main", "workflow": "deploy.yml"},
                "via": None,
                "target": "main",
                "modes": ["staging", "direct", "promote", "all"],
                "train": True,
                "merge": "merge",
            }
        }
        for patch in (
            mock.patch.object(S, "repo_rules", side_effect=lambda name: self.rules.get(name)),
            mock.patch.object(M, "repo_rules", side_effect=lambda name: self.rules.get(name)),
            mock.patch.object(D, "repo_rules", side_effect=lambda name: self.rules.get(name)),
            mock.patch.object(D, "db", lambda: self.con),
            mock.patch.object(D, "_today", lambda: "2026-12-09"),
            mock.patch.object(REL, "_today", lambda: "2026-12-09"),
            mock.patch.object(TR, "db", lambda: self.con),
            mock.patch.object(P, "db", lambda: self.con),
            mock.patch.object(P.R, "running", return_value=False),
            mock.patch.object(P.R, "launch", return_value="1 /tmp/tp-test.log"),
            mock.patch.object(P.N, "project_layout", return_value=[]),
            mock.patch.object(REV, "max_rework_rounds", return_value=1),
        ):
            patch.start()
            self.addCleanup(patch.stop)

    def _restage_and_check(self, gid: str, observed: list[tuple[Stage, Stage]]) -> Stage:
        prev_raw = self.con.execute("SELECT stage FROM tickets WHERE gid=?", (gid,)).fetchone()["stage"]
        S.restage(self.con, ticket_gid=gid)
        nxt_raw = self.con.execute("SELECT stage FROM tickets WHERE gid=?", (gid,)).fetchone()["stage"]
        nxt = Stage(nxt_raw)
        if prev_raw is not None:
            prev = Stage(prev_raw)
            self.assertTrue(
                SM.is_allowed_stage_transition(prev, nxt),
                f"Disallowed live runtime stage transition for {gid}: {prev.value} -> {nxt.value}",
            )
            observed.append((prev, nxt))
        return nxt

    def test_standard_ticket_lifecycle_conforms_to_transition_table(self) -> None:
        observed: list[tuple[Stage, Stage]] = []
        self.con.execute(
            "INSERT INTO tickets(gid,key,name,has_tag,assigned,repo_override) VALUES ('T1','T-1','demo',0,1,'r')"
        )
        self.assertEqual(self._restage_and_check("T1", observed), Stage.OPEN)

        # Tagged -> queued -> dispatched -> in_progress -> pr_open -> rework -> in_progress -> blocked -> in_progress -> reviewed -> approving -> staged -> deploying -> done
        self.con.execute("UPDATE tickets SET has_tag=1 WHERE gid='T1'")
        self.assertEqual(self._restage_and_check("T1", observed), Stage.QUEUED)

        rid = self.con.execute(
            "INSERT INTO runs(ticket_gid,repo,worktree_path,ws_status,state) VALUES ('T1','r','/tmp/wt','todo','active')"
        ).lastrowid
        self.assertEqual(self._restage_and_check("T1", observed), Stage.DISPATCHED)

        self.con.execute("UPDATE runs SET ws_status=? WHERE id=?", (WorkspaceStatus.IN_PROGRESS, rid))
        self.assertEqual(self._restage_and_check("T1", observed), Stage.IN_PROGRESS)

        self.con.execute(
            "INSERT INTO prs(url,run_id,ticket_gid,repo,number,state,head_sha,base,mergeable) VALUES ('u1',?,'T1','r',1,'OPEN','s0','staging','MERGEABLE')",
            (rid,),
        )
        self.con.execute("UPDATE runs SET ws_status=? WHERE id=?", (WorkspaceStatus.IN_REVIEW, rid))
        self.assertEqual(self._restage_and_check("T1", observed), Stage.PR_OPEN)

        # Conflict -> resolve -> back to in_progress -> pr_open.
        self.con.execute("UPDATE prs SET mergeable=? WHERE url='u1'", (PRMergeable.CONFLICTING,))
        self.assertEqual(self._restage_and_check("T1", observed), Stage.CONFLICT)
        self.con.execute("UPDATE prs SET conflict_sha='s0', mergeable=? WHERE url='u1'", (PRMergeable.MERGEABLE,))
        self.con.execute("UPDATE runs SET ws_status=? WHERE id=?", (WorkspaceStatus.IN_PROGRESS, rid))
        self.assertEqual(self._restage_and_check("T1", observed), Stage.IN_PROGRESS)
        self.con.execute("UPDATE runs SET ws_status=? WHERE id=?", (WorkspaceStatus.IN_REVIEW, rid))
        self.assertEqual(self._restage_and_check("T1", observed), Stage.PR_OPEN)

        # Review requests changes -> rework -> escalate on second round.
        self.con.execute(
            "INSERT INTO reviews(pr_url,ticket_gid,head_sha,verdict,summary) VALUES ('u1','T1','s0','changes','fix')"
        )
        self.assertEqual(self._restage_and_check("T1", observed), Stage.REWORK)

        self.con.execute("UPDATE reviews SET rework_at='2026-12-09T01:00:00+00:00' WHERE pr_url='u1'")
        self.con.execute("UPDATE runs SET ws_status=? WHERE id=?", (WorkspaceStatus.IN_PROGRESS, rid))
        self.assertEqual(self._restage_and_check("T1", observed), Stage.IN_PROGRESS)

        self.con.execute("UPDATE prs SET head_sha='s1' WHERE url='u1'")
        self.con.execute("UPDATE runs SET ws_status=? WHERE id=?", (WorkspaceStatus.IN_REVIEW, rid))
        self.con.execute(
            "INSERT INTO reviews(pr_url,ticket_gid,head_sha,verdict,summary) VALUES ('u1','T1','s1','changes','still bad')"
        )
        self.assertEqual(self._restage_and_check("T1", observed), Stage.REWORK)

        t_row = self.con.execute("SELECT * FROM tickets WHERE gid='T1'").fetchone()
        self.assertTrue(REV.escalate_rework(self.con, t_row, 1))
        self.assertEqual(self._restage_and_check("T1", observed), Stage.BLOCKED)

        # Owner approves after new head review.
        self.con.execute("UPDATE runs SET ws_comment=NULL, block_reason=NULL, ws_status=? WHERE id=?", (WorkspaceStatus.IN_REVIEW, rid))
        self.con.execute("UPDATE prs SET head_sha='s2' WHERE url='u1'")
        self.con.execute(
            "INSERT INTO reviews(pr_url,ticket_gid,head_sha,verdict,summary) VALUES ('u1','T1','s2','approve','ok')"
        )
        self.assertEqual(self._restage_and_check("T1", observed), Stage.REVIEWED)

        self.con.execute("UPDATE tickets SET approve_requested_at='2026-12-09T02:00:00+00:00' WHERE gid='T1'")
        self.assertEqual(self._restage_and_check("T1", observed), Stage.APPROVING)

        self.con.execute(
            "UPDATE prs SET state=?, merged_at='2026-12-09T02:05:00+00:00', merge_sha='m2' WHERE url='u1'",
            (PRState.MERGED,),
        )
        self.con.execute("UPDATE runs SET state=? WHERE id=?", (RunState.FINISHED, rid))
        self.con.execute("UPDATE tickets SET approve_requested_at=NULL WHERE gid='T1'")
        self.assertEqual(self._restage_and_check("T1", observed), Stage.STAGED)

        prs_json = json.dumps([{"url": "u1", "number": 1, "key": "T-1", "title": "demo", "ticket_gid": "T1"}])
        rel_id = self.con.execute(
            "INSERT INTO releases(day,repo,status,prs_json) VALUES ('2026-12-09','r','pending',?)",
            (prs_json,),
        ).lastrowid
        self.assertEqual(self._restage_and_check("T1", observed), Stage.DEPLOYING)

        self.con.execute("UPDATE prs SET release_id=?, prod_at='2026-12-09T02:10:00+00:00' WHERE url='u1'", (rel_id,))
        self.con.execute("UPDATE releases SET status='done' WHERE id=?", (rel_id,))
        self.assertEqual(self._restage_and_check("T1", observed), Stage.DONE)
        self.assertGreaterEqual(len(observed), 12)

    def test_deploy_and_track_idempotency_guards_in_runtime(self) -> None:
        self.con.execute(
            "INSERT INTO tickets(gid,key,name,has_tag,assigned,repo_override) VALUES ('T2','T-2','demo2',1,1,'r')"
        )
        rid = self.con.execute(
            "INSERT INTO runs(ticket_gid,repo,worktree_path,ws_status,state) VALUES ('T2','r','/tmp/wt2','in-review','finished')"
        ).lastrowid
        self.con.execute(
            "INSERT INTO prs(url,run_id,ticket_gid,repo,github,number,state,head_sha,base,merge_sha) "
            "VALUES ('https://github.com/o/r/pull/2',?,'T2','r','o/r',2,'MERGED','h2','staging','m2')",
            (rid,),
        )
        # 1. Active train release blocks track_deploys and busy_release blocks dashboard deploys.
        prs_json = json.dumps([{"url": "https://github.com/o/r/pull/2", "ticket_gid": "T2"}])
        rel_id = self.con.execute(
            "INSERT INTO releases(day,repo,status,prs_json) VALUES ('2026-12-09','r','deploying',?)",
            (prs_json,),
        ).lastrowid
        dash_req_id = self.con.execute(
            "INSERT INTO releases(day,repo,status,mode,ticket_gid,prs_json) VALUES ('2026-12-09','r','requested','promote','T2',?)",
            (prs_json,),
        ).lastrowid
        self.assertEqual(D.busy_release(self.con, "r", dash_req_id)["id"], rel_id)
        _, err = D.deploy_target(self.con, "promote", "T2")
        self.assertIsNotNone(err)
        self.assertIn("이미 배포 중", err or "")

        with mock.patch.object(TR, "track_config", return_value={"r": {"prod_branch": "main", "workflow": "deploy.yml"}}), \
                mock.patch.object(TR, "deployed_sha", return_value=("prod_sha", "deploy.yml prod_sh")) as dep_mock, \
                mock.patch.object(TR, "_ancestor", return_value=True), \
                mock.patch.object(TR, "complete_asana", return_value=None) as comp_mock:
            shipped = TR.track_deploys(log=lambda *_: None)
        self.assertEqual(shipped, 0)
        dep_mock.assert_not_called()
        comp_mock.assert_not_called()

        # 2. _finish() emits notification at most once even if called twice.
        rel_row = self.con.execute("SELECT * FROM releases WHERE id=?", (rel_id,)).fetchone()
        with mock.patch.object(REL.N, "deploy") as notify_mock:
            REL._finish(self.con, rel_row, ReleaseStatus.DONE, None)
            REL._finish(self.con, rel_row, ReleaseStatus.DONE, None)
        notify_mock.assert_called_once()

        # 3. Once prod_at is set, deploy_target refuses promote and track_deploys does not re-complete.
        self.con.execute("UPDATE releases SET status='done' WHERE id=?", (dash_req_id,))
        self.con.execute("UPDATE prs SET prod_at='2026-12-09T03:00:00+00:00' WHERE url='https://github.com/o/r/pull/2'")
        _, err_after = D.deploy_target(self.con, "promote", "T2")
        self.assertIsNotNone(err_after)
        self.assertIn("프로덕션", err_after or "")

        with mock.patch.object(TR, "track_config", return_value={"r": {"prod_branch": "main", "workflow": "deploy.yml"}}), \
                mock.patch.object(TR, "deployed_sha", return_value=("prod_sha", "deploy.yml prod_sh")) as dep_mock2, \
                mock.patch.object(TR, "_ancestor", return_value=True), \
                mock.patch.object(TR, "complete_asana", return_value=None) as comp_mock2:
            shipped2 = TR.track_deploys(log=lambda *_: None)
        self.assertEqual(shipped2, 0)
        dep_mock2.assert_not_called()
        comp_mock2.assert_not_called()

    def test_milestone_subtask_and_milestone_ticket_lifecycle_conformance(self) -> None:
        observed: list[tuple[Stage, Stage]] = []
        self.con.execute(
            "INSERT INTO tickets(gid,key,name,parent_gid,in_milestone,has_tag,assigned,repo_override) "
            "VALUES ('sub1','SUB-1','sub','P1',1,1,1,'r')"
        )
        self.con.execute(
            "INSERT INTO tickets(gid,key,name,parent_gid,in_milestone,has_tag,assigned,repo_override) "
            "VALUES ('ms:P1:r','P1-r','ms','P1',1,1,1,'r')"
        )
        self.assertEqual(self._restage_and_check("sub1", observed), Stage.QUEUED)
        self.assertEqual(self._restage_and_check("ms:P1:r", observed), Stage.COLLECTING)

        # Subtask goes through dispatched -> pr_open -> reviewed -> approving -> milestone branch.
        s_rid = self.con.execute(
            "INSERT INTO runs(ticket_gid,repo,worktree_path,ws_status,state) VALUES ('sub1','r','/tmp/wt-sub','todo','active')"
        ).lastrowid
        self.assertEqual(self._restage_and_check("sub1", observed), Stage.DISPATCHED)
        self.con.execute("UPDATE runs SET ws_status='in-review' WHERE id=?", (s_rid,))
        self.con.execute(
            "INSERT INTO prs(url,run_id,ticket_gid,repo,number,state,head_sha,base,mergeable) "
            "VALUES ('u-sub',?,'sub1','r',10,'OPEN','hs','milestone/P1','MERGEABLE')",
            (s_rid,),
        )
        self.assertEqual(self._restage_and_check("sub1", observed), Stage.PR_OPEN)
        self.con.execute(
            "INSERT INTO reviews(pr_url,ticket_gid,head_sha,verdict,summary) VALUES ('u-sub','sub1','hs','approve','ok')"
        )
        self.assertEqual(self._restage_and_check("sub1", observed), Stage.REVIEWED)
        self.con.execute("UPDATE tickets SET approve_requested_at='2026-12-09T00:55:00+00:00' WHERE gid='sub1'")
        self.assertEqual(self._restage_and_check("sub1", observed), Stage.APPROVING)
        self.con.execute("UPDATE tickets SET approve_requested_at=NULL WHERE gid='sub1'")
        self.con.execute(
            "UPDATE prs SET state='MERGED', merged_at='2026-12-09T01:00:00+00:00', merge_sha='ms1' WHERE url='u-sub'"
        )
        self.con.execute("UPDATE runs SET state='finished' WHERE id=?", (s_rid,))
        self.assertEqual(self._restage_and_check("sub1", observed), Stage.MILESTONE)
        self.assertEqual(self._restage_and_check("ms:P1:r", observed), Stage.MS_HOLD)

        # Owner marks milestone done -> collecting -> milestone PR opens -> reviewed -> approving -> staged -> done.
        self.con.execute("UPDATE tickets SET ms_done_at='2026-12-09T01:10:00+00:00' WHERE gid='ms:P1:r'")
        self.assertEqual(self._restage_and_check("ms:P1:r", observed), Stage.COLLECTING)

        m_rid = self.con.execute(
            "INSERT INTO runs(ticket_gid,repo,worktree_path,ws_status,state) VALUES ('ms:P1:r','r','/tmp/wt-ms','in-review','active')"
        ).lastrowid
        self.con.execute(
            "INSERT INTO prs(url,run_id,ticket_gid,repo,number,state,head_sha,base,mergeable) "
            "VALUES ('u-ms',?,'ms:P1:r','r',11,'OPEN','hm','staging','MERGEABLE')",
            (m_rid,),
        )
        self.assertEqual(self._restage_and_check("ms:P1:r", observed), Stage.PR_OPEN)
        self.con.execute(
            "INSERT INTO reviews(pr_url,ticket_gid,head_sha,verdict,summary) VALUES ('u-ms','ms:P1:r','hm','approve','ok')"
        )
        self.assertEqual(self._restage_and_check("ms:P1:r", observed), Stage.REVIEWED)
        self.con.execute("UPDATE tickets SET approve_requested_at='2026-12-09T01:20:00+00:00' WHERE gid='ms:P1:r'")
        self.assertEqual(self._restage_and_check("ms:P1:r", observed), Stage.APPROVING)

        self.con.execute(
            "UPDATE prs SET state='MERGED', merged_at='2026-12-09T01:30:00+00:00', merge_sha='mm' WHERE url='u-ms'"
        )
        self.con.execute("UPDATE runs SET state='finished' WHERE id=?", (m_rid,))
        self.con.execute("UPDATE tickets SET approve_requested_at=NULL WHERE gid='ms:P1:r'")
        self.assertEqual(self._restage_and_check("ms:P1:r", observed), Stage.STAGED)
        self.assertEqual(self._restage_and_check("sub1", observed), Stage.STAGED)

        self.con.execute("UPDATE prs SET prod_at='2026-12-09T02:00:00+00:00' WHERE url='u-ms'")
        self.assertEqual(self._restage_and_check("ms:P1:r", observed), Stage.DONE)
        self.assertEqual(self._restage_and_check("sub1", observed), Stage.DONE)


if __name__ == "__main__":
    unittest.main()
