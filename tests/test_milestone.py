"""Milestones (milestone.py): subtasks of an Asana parent tagged the milestone tag (default tp-milestone) go into milestone/<parent gid>,
and the milestone ticket ms:<parent>:<repo> ships them to staging as one ticket.
Run: python3 -m unittest discover tests"""
import contextlib
import io
import json
import sqlite3
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from ticket_pilot import asana_write, cli, cli_pipeline, deploy, notion_stages, pr_tracking, review
from ticket_pilot import config_runtime
from ticket_pilot.storage import config_io
from ticket_pilot.storage import db as storage_db
from ticket_pilot.storage import migrations
from ticket_pilot.storage import records
from ticket_pilot.storage import schema
from ticket_pilot import milestone as M, milestone_state
from ticket_pilot import notifications as N
from ticket_pilot import pipeline as P
from ticket_pilot import release as R

RULES = {"30_Api": {"train": True, "modes": ["staging"], "staging": {"branch": "staging"},
                               "prod": {"branch": "main"}},
         # Shop: staging-mode repo without a feature base (staging -> main -> production via the 배포 page)
         "14_Shop": {"modes": ["staging", "direct", "promote", "all"], "staging": {"branch": "staging"}, "via": "main",
                     "prod": {"branch": "production"}},
         "32_Ticket_pilot": {"modes": ["staging"], "staging": {"branch": "main"}, "prod": {"branch": "main"}}}
API = "30_Api"
MS = "ms:P1:30_Api"


class MilestoneTest(unittest.TestCase):
    def setUp(self):
        self.con = sqlite3.connect(":memory:")
        self.con.row_factory = sqlite3.Row
        self.con.executescript(schema.SCHEMA)
        storage_db._migrate(self.con)
        self.con.execute("INSERT INTO repos(name, github) VALUES (?, 'o/api'), ('32_Ticket_pilot', 'o/tp')", (API,))
        config_io.write_config(self.con, {"settings": {"deploy": {"repos": RULES}}, "project_map": {}})
        self.p = mock.patch.object(config_runtime, "_config_con", lambda: self.con)
        self.p.start()
        self.n = 0

    def tearDown(self):
        self.p.stop()
        config_io.config_cache_clear()
        self.con.close()

    def ticket(self, gid, parent="P1", in_ms=1, repo=API, tags=("tp",), stage=None):
        self.con.execute("""INSERT INTO tickets(gid,key,name,has_tag,assigned,deps_json,open_deps,repo_override,
                            parent_gid,parent_name,in_milestone,tags,stage,completed)
                            VALUES (?,?,?,?,1,'[]',0,?,?,'#13 PR mail',?,?,?,0)""",
                         (gid, gid, gid, 1 if "tp" in tags else 0, repo, parent, in_ms, json.dumps(list(tags)), stage))

    def pr(self, gid, state, base, head="h1", verdict=None, repo=API, merged_at=None, prod_at=None):
        self.n += 1
        rid = self.con.execute("INSERT INTO runs(ticket_gid,repo,state,ws_status) VALUES (?,?,'active','in-review')",
                               (gid, repo)).lastrowid
        url = f"u{gid}{self.n}"
        self.con.execute("""INSERT INTO prs(url,run_id,ticket_gid,repo,github,number,state,base,head_sha,mergeable,
                            merged_at,prod_at) VALUES (?,?,?,?,'o/api',?,?,?,?,'MERGEABLE',?,?)""",
                         (url, rid, gid, repo, self.n, state, base, head, merged_at, prod_at))
        if verdict:
            self.con.execute("INSERT INTO reviews(pr_url,head_sha,verdict) VALUES (?,?,?)", (url, head, verdict))
        return url

    def row(self, gid):
        return self.con.execute("SELECT * FROM tickets WHERE gid=?", (gid,)).fetchone()

    def stage(self, gid):
        return P.compute_stage(self.con, self.row(gid))

    def restage(self):
        P.restage(self.con)

    # ------------------------------------------------------------ base branch

    def test_subtask_base_is_milestone_branch(self):
        self.ticket("A")
        self.ticket("B", in_ms=0)
        self.assertEqual(M.base_for(self.row("A"), API), "milestone/P1")
        self.assertEqual(M.base_for(self.row("B"), API), "staging")

    def test_github_landed_pr_survives_unlink_and_source_closure(self):
        parent, child = "gh:o/api#12", "gh:o/api#13"
        self.ticket(parent, parent=None, in_ms=0, tags=("tp-milestone",))
        self.ticket(child, parent=parent)
        with mock.patch.object(milestone_state, "_gh"):
            base = M.ensure(self.con, self.row(child), API)
        gid = M.ms_gid(parent, API)
        url = self.pr(child, "MERGED", base, merged_at="2026-11-01")
        self.con.execute("UPDATE tickets SET parent_gid=NULL,in_milestone=0,assigned=0,completed=1 WHERE gid=?", (child,))
        self.assertEqual(M.landed_parents(self.con)[child]["parent_gid"], parent)
        self.assertTrue(M.ready(self.con, parent))
        self.assertEqual([r["gid"] for r in M.subtasks(self.con, parent)], [child])
        with mock.patch.object(asana_write, "_gh") as close:
            self.assertIsNone(M.complete(self.con, gid))
        self.assertEqual([c.args[0][2] for c in close.call_args_list], ["12"])
        self.assertIsNotNone(self.con.execute("SELECT prod_at FROM prs WHERE url=?", (url,)).fetchone()[0])

    def test_verified_github_close_retries_child_before_parent(self):
        parent, child = "gh:o/api#12", "gh:o/api#13"
        self.ticket(parent, parent=None, in_ms=0, tags=("tp-milestone",))
        self.ticket(child, parent=parent)
        with mock.patch.object(milestone_state, "_gh"):
            base = M.ensure(self.con, self.row(child), API)
        url = self.pr(child, "MERGED", base, merged_at="2026-11-01")
        with mock.patch.object(asana_write, "_gh", side_effect=RuntimeError("offline")) as close:
            self.assertIn("offline", M.complete(self.con, M.ms_gid(parent, API)))
            self.assertEqual([c.args[0][2] for c in close.call_args_list], ["13"])
        self.assertEqual(records.meta_get(self.con, "github_milestone_close_retries"), {parent: {child: url}})
        with mock.patch.object(M, "db", return_value=self.con), mock.patch.object(asana_write, "_gh") as close:
            M.tick(log=lambda *_: None)
            M.tick(log=lambda *_: None)
            self.assertEqual([c.args[0][2] for c in close.call_args_list], ["13", "12"])
        self.assertEqual(records.meta_get(self.con, "github_milestone_close_retries"), {})

    def test_github_deploy_rechecks_relation_after_request(self):
        gid = "gh:o/api#13"
        self.ticket(gid, parent=None, in_ms=0)
        url = self.pr(gid, "OPEN", "staging")
        rel = {"repo": API, "mode": "direct", "ticket_gid": gid, "prs_json": json.dumps([{"url": url}])}
        deploy._check_milestone_deploy(self.con, rel)
        self.con.execute("UPDATE tickets SET parent_gid='gh:o/api#12',in_milestone=1 WHERE gid=?", (gid,))
        with self.assertRaisesRegex(RuntimeError, "마일스톤 PR"):
            deploy._check_milestone_deploy(self.con, rel)

    def test_verified_github_parent_closes_if_undispatched_child_drops_out(self):
        parent, child, added = "gh:o/api#12", "gh:o/api#13", "gh:o/shop#1"
        self.ticket(parent, parent=None, in_ms=0, tags=("tp-milestone",))
        self.ticket(child, parent=parent)
        with mock.patch.object(milestone_state, "_gh"):
            base = M.ensure(self.con, self.row(child), API)
        self.pr(child, "MERGED", base, merged_at="2026-11-01")
        self.ticket(added, parent=parent, repo="14_Shop", stage="queued")
        with mock.patch.object(M, "db", return_value=self.con), mock.patch.object(asana_write, "_gh") as close:
            self.assertIsNone(M.complete(self.con, M.ms_gid(parent, API)))
            self.assertFalse(self.row(parent)["completed"])
            self.con.execute("UPDATE tickets SET assigned=0 WHERE gid=?", (added,))
            M.tick(log=lambda *_: None)
            M.tick(log=lambda *_: None)
            self.assertEqual([c.args[0][2] for c in close.call_args_list], ["13", "12"])
        self.assertEqual(records.meta_get(self.con, "github_milestone_close_retries"), {})

    def test_asana_keeps_milestone_base_while_staging_is_disabled(self):
        rules = {API: {**RULES[API], "train": False, "pr_into_staging": True, "modes": ["direct"]}}
        config_io.write_config(self.con, {"settings": {"deploy": {"repos": rules}}, "project_map": {}})
        self.ticket("100", parent="99")
        self.assertEqual(M.base_for(self.row("100"), API), "milestone/99")
        self.assertEqual(self.stage("100"), "needs_staging")

    def test_external_github_milestone_worktree_names_are_unique(self):
        keys = [M.ms_gid(f"gh:example/{'long-name-' * 7}#{n}", repo)
                for n in (12, 13) for repo in ("frontend_api", "backend_api")]
        self.assertEqual(len({P.slug(key) for key in keys}), len(keys))

    def test_no_milestone_without_feature_base(self):
        self.ticket("A", repo="32_Ticket_pilot")
        self.assertIsNone(M.base_for(self.row("A"), "32_Ticket_pilot"))

    def test_staging_mode_repo_takes_milestones(self):
        self.ticket("A", repo="14_Shop")
        self.ticket("B", repo="14_Shop", in_ms=0)
        self.assertEqual(M.base_for(self.row("A"), "14_Shop"), "milestone/P1")
        self.assertIsNone(M.base_for(self.row("B"), "14_Shop"))  # ordinary Shop tickets: unchanged
        self.assertEqual(M.staging_of("14_Shop"), "staging")
        self.con.execute("INSERT INTO repos(name, github) VALUES ('14_Shop', 'o/shop')")
        self.pr("A", "OPEN", "staging", verdict="approve", repo="14_Shop")
        _, err = R.approval_target(self.con, self.row("A"))
        self.assertIn("milestone/P1", err)

    def test_open_staging_pr_retargeted_to_milestone(self):
        self.ticket("A")
        self.con.execute("INSERT INTO runs(ticket_gid,repo,state,branch,created_at) VALUES ('A',?,'active','tp/a','')",
                         (API,))
        r = self.con.execute("SELECT r.*, rp.github FROM runs r JOIN repos rp ON rp.name=r.repo").fetchone()
        listed = [{"number": 7, "url": "u7", "state": "OPEN", "isDraft": False, "headRefOid": "h", "title": "t",
                   "createdAt": "2026-10-01", "updatedAt": "x", "baseRefName": "staging", "mergedAt": None,
                   "mergeCommit": None, "mergeable": "MERGEABLE"}]
        with mock.patch.object(pr_tracking, "gh_json", return_value=listed), mock.patch.object(pr_tracking, "run") as run, \
                mock.patch.object(milestone_state, "ensure") as ensure:
            pr_tracking.refresh_prs(self.con, r, "tp/a")
        ensure.assert_called_once()
        self.assertIn("base=milestone/P1", run.call_args[0][0])
        self.assertEqual(self.con.execute("SELECT base FROM prs WHERE url='u7'").fetchone()["base"], "milestone/P1")

    # ------------------------------------------------------------ stages

    def test_stages(self):
        self.ticket("A")
        self.pr("A", "MERGED", "milestone/P1")
        self.assertEqual(self.stage("A"), "milestone")
        self.ticket(MS, in_ms=0, tags=())
        self.con.execute("UPDATE tickets SET has_tag=1 WHERE gid=?", (MS,))
        self.assertEqual(self.stage(MS), "collecting")
        self.con.execute("UPDATE tickets SET skip=1 WHERE gid=?", (MS,))
        self.assertEqual(self.stage(MS), "skipped")

    def test_milestone_parent_is_never_dispatched(self):
        self.ticket("P1", parent=None, in_ms=0, tags=("tp", "tp-milestone"))
        self.assertEqual(self.stage("P1"), "open")

    def test_milestone_pr_staged_like_any_ticket(self):
        self.ticket(MS, in_ms=0)
        self.pr(MS, "MERGED", "staging")
        self.assertEqual(self.stage(MS), "staged")

    def test_subtask_follows_carrying_milestone_pr_stages(self):
        self.ticket("A")
        self.pr("A", "MERGED", "milestone/P1", merged_at="2026-10-30T01")
        self.ticket(MS, in_ms=0)
        self.assertEqual(self.stage("A"), "milestone")
        ms_url = self.pr(MS, "OPEN", "staging")
        self.assertEqual(self.stage("A"), "milestone")
        self.con.execute("UPDATE prs SET state='MERGED', merged_at='2026-10-30T02' WHERE url=?", (ms_url,))
        self.assertEqual(self.stage("A"), "staged")
        rid = self.con.execute(
            "INSERT INTO releases(day,repo,status,mode,ticket_gid,prs_json) VALUES ('2026-10-30',?,'deploying','promote',?,?)",
            (API, MS, json.dumps([{"url": ms_url, "ticket_gid": MS}])),
        ).lastrowid
        self.assertEqual(self.stage("A"), "deploying")
        self.con.execute("UPDATE releases SET status='cancelled' WHERE id=?", (rid,))
        self.assertEqual(self.stage("A"), "staged")
        self.con.execute("UPDATE prs SET prod_at='2026-10-30T03' WHERE url=?", (ms_url,))
        self.assertEqual(self.stage("A"), "done")

    def test_subtask_follows_its_own_milestone_round(self):
        self.ticket("A")
        self.pr("A", "MERGED", "milestone/P1", merged_at="2026-10-30T01")
        self.ticket("B")
        self.pr("B", "MERGED", "milestone/P1", merged_at="2026-10-30T04")
        self.ticket(MS, in_ms=0)
        r1 = self.pr(MS, "MERGED", "staging", merged_at="2026-10-30T02")
        self.restage()
        self.assertEqual(self.stage("A"), "staged")
        self.assertEqual(self.stage("B"), "milestone")
        self.assertTrue(M.ready(self.con, "P1"))
        self.con.execute(
            "INSERT INTO releases(day,repo,status,prs_json) VALUES ('2026-10-30',?,'deploying',?)",
            (API, json.dumps([{"url": r1, "ticket_gid": MS}])),
        )
        self.assertEqual(self.stage("A"), "deploying")
        self.assertEqual(self.stage("B"), "milestone")
        r2 = self.pr(MS, "MERGED", "staging", merged_at="2026-10-30T05")
        self.assertEqual(self.stage("A"), "deploying")
        self.assertEqual(self.stage("B"), "staged")
        self.con.execute("UPDATE releases SET status='done'")
        self.con.execute("UPDATE prs SET prod_at='2026-10-30T03' WHERE url=?", (r1,))
        self.con.execute(
            "INSERT INTO releases(day,repo,status,prs_json) VALUES ('2026-10-30',?,'deploying',?)",
            (API, json.dumps([{"url": r2, "ticket_gid": MS}])),
        )
        self.assertEqual(self.stage("A"), "done")
        self.assertEqual(self.stage("B"), "deploying")

    def test_subtask_merged_stage_when_milestone_pr_targets_main_directly(self):
        self.ticket("A", repo="32_Ticket_pilot")
        self.pr("A", "MERGED", "milestone/P1", repo="32_Ticket_pilot", merged_at="2026-10-30T01")
        self.ticket("ms:P1:32_Ticket_pilot", in_ms=0, repo="32_Ticket_pilot")
        self.pr("ms:P1:32_Ticket_pilot", "MERGED", "main", repo="32_Ticket_pilot", merged_at="2026-10-30T02")
        self.assertEqual(self.stage("A"), "merged")

    def test_github_subtask_follows_milestone_pr_after_relation_cleared(self):
        parent, child = "gh:o/api#12", "gh:o/api#13"
        self.ticket(parent, parent=None, in_ms=0, tags=("tp-milestone",))
        self.ticket(child, parent=parent)
        with mock.patch.object(milestone_state, "_gh"):
            base = M.ensure(self.con, self.row(child), API)
        self.pr(child, "MERGED", base, merged_at="2026-11-01T01")
        self.con.execute("UPDATE tickets SET parent_gid=NULL, in_milestone=0, assigned=0 WHERE gid=?", (child,))
        self.assertEqual(self.stage(child), "milestone")
        ms_url = self.pr(M.ms_gid(parent, API), "MERGED", "staging", merged_at="2026-11-01T02")
        self.assertEqual(self.stage(child), "staged")
        self.con.execute("UPDATE prs SET prod_at='2026-11-01T03' WHERE url=?", (ms_url,))
        self.assertEqual(self.stage(child), "done")

    # ------------------------------------------------------------ auto-merge

    def test_approval_target_wants_milestone_base(self):
        self.ticket("A")
        self.pr("A", "OPEN", "staging", verdict="approve")
        _, err = R.approval_target(self.con, self.row("A"))
        self.assertIn("milestone/P1", err)
        self.ticket("B")
        self.pr("B", "OPEN", "milestone/P1", verdict="approve")
        pr, err = R.approval_target(self.con, self.row("B"))
        self.assertIsNone(err)

    def test_request_merges_once_per_head(self):
        self.ticket("A")
        self.pr("A", "OPEN", "milestone/P1", verdict="approve")
        self.ticket("B")
        self.pr("B", "OPEN", "milestone/P1", verdict="changes")
        self.restage()
        self.assertEqual(M.request_merges(self.con, log=lambda *_: None), 1)
        self.assertIsNotNone(self.row("A")["approve_requested_at"])
        self.assertIsNone(self.row("B")["approve_requested_at"])
        # the merge failed: same head is not requested again
        self.con.execute("UPDATE tickets SET approve_requested_at=NULL, approve_error='boom' WHERE gid='A'")
        self.restage()
        self.assertEqual(M.request_merges(self.con, log=lambda *_: None), 0)

    def test_blocked_subtask_merges_with_owners_reason(self):
        """TP-99: an AI 'blocked' subtask head is approved with a reason and merges into its milestone branch."""
        self.ticket("A")
        url = self.pr("A", "OPEN", "milestone/P1", verdict="blocked")
        self.restage()
        self.assertEqual(M.request_merges(self.con, log=lambda *_: None), 0)  # no auto-merge for blocked
        self.assertEqual(self.stage("A"), "reviewed")
        with mock.patch.object(R, "db", lambda: self.con), mock.patch.object(R, "_gh") as gh:
            with self.assertRaises(SystemExit):
                R.request_approval("A")  # without a reason it stays refused
            R.request_approval("A", override_review="  실제 LLM으로 검증함  ")
        t = self.row("A")
        self.assertEqual((t["review_override"], t["review_override_sha"]), ("실제 LLM으로 검증함", "h1"))
        self.assertTrue(t["approve_requested_at"])
        self.assertEqual(gh.call_args[0][0][:3], ["pr", "comment", url])
        self.assertIn("실제 LLM으로 검증함", gh.call_args[0][0][4])
        self.assertIn("실제 LLM으로 검증함", self.con.execute(
            "SELECT message FROM events WHERE kind='review_override'").fetchone()["message"])
        self.assertEqual(self.stage("A"), "approving")
        live = {"state": "OPEN", "isDraft": False, "headRefOid": "h1", "baseRefName": "milestone/P1", "mergeable": "MERGEABLE"}
        done = {"state": "MERGED", "mergedAt": "2026-11-09T00:00:00Z", "mergeCommit": {"oid": "m1"},
                "baseRefName": "milestone/P1"}
        with mock.patch.object(R, "db", lambda: self.con), mock.patch.object(R, "_gh"), \
                mock.patch.object(R, "gh_json", side_effect=[live, done]):
            self.assertEqual(R.process_approvals(log=lambda *_: None), 1)
        self.assertEqual(self.stage("A"), "milestone")

    def test_review_override_is_for_that_head_only(self):
        self.ticket("A")
        url = self.pr("A", "OPEN", "milestone/P1", verdict="changes")
        with mock.patch.object(R, "db", lambda: self.con), mock.patch.object(R, "_gh"):
            R.request_approval("A", override_review="리뷰 지적은 이 티켓 범위 밖")
        self.assertIsNone(R.approval_target(self.con, self.row("A"))[1])
        self.assertEqual(self.stage("A"), "approving")
        # a new commit: the override no longer applies, and the AI 'blocked' on it needs a new reason
        self.con.execute("UPDATE prs SET head_sha='h2' WHERE url=?", (url,))
        self.con.execute("INSERT INTO reviews(pr_url,head_sha,verdict) VALUES (?, 'h2', 'blocked')", (url,))
        self.assertEqual(R.approval_target(self.con, self.row("A"))[1], R.NO_AI_OK)
        self.assertEqual(self.stage("A"), "reviewed")
        # an approve verdict cannot be "overridden" (nothing to override)
        self.con.execute("INSERT INTO reviews(pr_url,head_sha,verdict) VALUES (?, 'h2', 'approve')", (url,))
        self.con.execute("UPDATE tickets SET approve_requested_at=NULL WHERE gid='A'")
        with mock.patch.object(R, "db", lambda: self.con), mock.patch.object(R, "_gh") as gh:
            R.request_approval("A", override_review="x")  # plain approval goes through, no override recorded
            gh.assert_not_called()
            R.request_approval("A", cancel=True)
        self.assertIsNone(self.row("A")["review_override"])

    def test_refused_review_override_leaves_no_trace(self):
        """A conflicting head: the approval is refused, so neither the override nor the PR comment happen."""
        self.ticket("A")
        url = self.pr("A", "OPEN", "milestone/P1", verdict="blocked")
        self.con.execute("UPDATE prs SET mergeable='CONFLICTING' WHERE url=?", (url,))
        self.con.commit()  # the refused request is not committed: the rollback below shows what the DB keeps
        with mock.patch.object(R, "db", lambda: self.con), mock.patch.object(R, "_gh") as gh:
            with self.assertRaises(SystemExit):
                R.request_approval("A", override_review="검증함")
            gh.assert_not_called()
        self.con.rollback()
        self.assertIsNone(self.row("A")["review_override"])

    def test_failed_review_override_comment_refuses_the_approval(self):
        """The reason must be on the PR before it can merge: a failed comment leaves no approval or override."""
        self.ticket("A")
        self.pr("A", "OPEN", "milestone/P1", verdict="blocked")
        self.con.commit()
        with mock.patch.object(R, "db", lambda: self.con), \
                mock.patch.object(R, "_gh", side_effect=RuntimeError("HTTP 401")):
            with self.assertRaises(SystemExit) as cm:
                R.request_approval("A", override_review="검증함")
        self.assertIn("HTTP 401", str(cm.exception))
        t = self.row("A")
        self.assertIsNone(t["approve_requested_at"])
        self.assertIsNone(t["review_override"])
        self.assertIsNone(self.con.execute("SELECT 1 FROM events WHERE kind='review_override'").fetchone())
        self.assertEqual(self.stage("A"), "reviewed")
        with mock.patch.object(R, "db", lambda: self.con), mock.patch.object(R, "_gh"):
            R.request_approval("A", override_review="검증함")  # retry once GitHub is back
        self.assertTrue(self.row("A")["approve_requested_at"])

    def test_failed_merge_drops_the_review_override(self):
        """Else request_merges would re-request the overridden head on its own after a failed merge."""
        self.ticket("A")
        self.pr("A", "OPEN", "milestone/P1", verdict="blocked")
        with mock.patch.object(R, "db", lambda: self.con), mock.patch.object(R, "_gh"):
            R.request_approval("A", override_review="검증함")
        with mock.patch.object(R, "db", lambda: self.con), mock.patch.object(R, "gh_json", side_effect=RuntimeError("boom")):
            self.assertEqual(R.process_approvals(log=lambda *_: None), 0)
        t = self.row("A")
        self.assertIsNone(t["review_override"])
        self.assertIn("boom", t["approve_error"])
        self.assertEqual(M.request_merges(self.con, log=lambda *_: None), 0)

    def test_staging_subtask_is_not_auto_merged(self):
        self.ticket("A", in_ms=0)
        self.pr("A", "OPEN", "staging", verdict="approve")
        self.restage()
        self.assertEqual(M.request_merges(self.con, log=lambda *_: None), 0)

    # ------------------------------------------------------------ milestone PR

    def test_ready_needs_every_tagged_subtask(self):
        self.ticket("A")
        self.pr("A", "MERGED", "milestone/P1")
        self.ticket("B")
        self.pr("B", "OPEN", "milestone/P1")
        self.ticket("C", tags=())  # untagged (manual staging check): ignored
        self.restage()
        self.assertFalse(M.ready(self.con, "P1"))
        self.con.execute("UPDATE prs SET state='MERGED' WHERE ticket_gid='B'")
        self.restage()
        self.assertTrue(M.ready(self.con, "P1"))

    def test_ready_needs_something_in_the_branch(self):
        self.ticket("A")
        self.pr("A", "MERGED", "staging")  # merged to staging before the parent got the tag
        self.restage()
        self.assertFalse(M.ready(self.con, "P1"))

    # ------------------------------------------------------------ production

    # ------------------------------------------------------------ subtasks added later (2026-10-30)

    def test_subtask_added_while_milestone_pr_open(self):
        self.ticket("A")
        self.pr("A", "MERGED", "milestone/P1", merged_at="2026-10-30T01")
        self.ticket(MS, in_ms=0)
        self.pr(MS, "OPEN", "staging", verdict="approve")
        self.restage()
        self.assertEqual(self.stage(MS), "ms_hold")  # every subtask is in, but the owner has not pressed 작업 완료
        _, err = R.approval_target(self.con, self.row(MS))
        self.assertIn("작업 완료", err)
        self.assertEqual(P.review_queue(self.con), [])
        with mock.patch.object(M, "db", lambda: self.con):
            M.mark_done("P1")
        self.assertIsNone(R.approval_target(self.con, self.row(MS))[1])
        self.assertEqual(self.stage(MS), "reviewed")
        self.ticket("B", stage="queued")  # new subtask: back to 하위작업 진행 중, no staging approval
        self.restage()
        self.assertEqual(self.stage(MS), "collecting")
        _, err = R.approval_target(self.con, self.row(MS))
        self.assertIn("진행 중", err)
        self.assertEqual(P.review_queue(self.con), [])  # no AI review of a PR that is still growing
        # safety net: the 작업 완료 mark is gone, so B landing does not make it approvable again by itself
        self.assertEqual(M.reset_done(self.con, log=lambda *_: None), 1)
        self.assertIsNone(self.row(MS)["ms_done_at"])
        self.pr("B", "MERGED", "milestone/P1", merged_at="2026-10-30T02")
        self.restage()
        self.assertEqual(self.stage(MS), "ms_hold")

    def test_done_button_refused_while_subtasks_run(self):
        self.ticket("A", stage="in_progress")
        self.ticket(MS, in_ms=0)
        with mock.patch.object(M, "db", lambda: self.con):
            with self.assertRaises(SystemExit):
                M.mark_done("P1")
            self.con.execute("UPDATE tickets SET stage='milestone' WHERE gid='A'")
            M.mark_done("P1")
        self.restage()
        self.assertEqual(self.stage(MS), "collecting")  # tick opens the milestone PR now

    def test_next_round_after_the_milestone_went_live(self):
        self.ticket("A")
        self.pr("A", "MERGED", "milestone/P1", merged_at="2026-10-30T01")
        self.ticket(MS, in_ms=0)
        self.pr(MS, "MERGED", "staging", merged_at="2026-10-30T02", prod_at="2026-10-30T03")
        with mock.patch.object(asana_write, "asana"):
            R.complete_asana(self.con, MS)
        self.restage()
        self.assertEqual(self.stage(MS), "done")
        self.ticket("B")
        self.pr("B", "MERGED", "milestone/P1", merged_at="2026-10-30T04")  # after the round went live
        self.restage()
        self.assertEqual(M.reopen(self.con, log=lambda *_: None), 1)
        self.restage()
        self.assertEqual(self.stage(MS), "ms_hold")  # next round waits for 작업 완료 again
        with mock.patch.object(M, "db", lambda: self.con):
            M.mark_done("P1")
        self.restage()
        self.assertEqual(self.stage(MS), "collecting")
        self.assertTrue(M.ready(self.con, "P1"))  # tick opens the next milestone PR
        self.assertEqual(self.row("B")["completed"], 0)

    def test_next_round_while_the_milestone_is_only_on_staging(self):
        self.ticket("A")
        self.pr("A", "MERGED", "milestone/P1", merged_at="2026-10-30T01")
        self.ticket(MS, in_ms=0)
        staged = self.pr(MS, "MERGED", "staging", merged_at="2026-10-30T02")  # staged, not live
        self.restage()
        self.assertEqual(self.stage(MS), "staged")
        self.ticket("B")
        self.pr("B", "MERGED", "milestone/P1", merged_at="2026-10-30T04")
        self.restage()
        self.assertEqual(self.stage(MS), "ms_hold")
        self.assertEqual(R.staged_pr_urls(self.con), {API: [staged]})
        self.assertTrue(M.awaiting_next_round(self.con, MS))
        prs_json = json.dumps([{"ticket_gid": MS, "url": staged}])
        self.con.execute("INSERT INTO releases(day,repo,github,status,prs_json) VALUES (?,?,?,'pending',?)",
                         ("2026-10-30", API, "o/api", prs_json))
        rel = self.con.execute("SELECT * FROM releases").fetchone()
        with mock.patch.object(R, "gh_json", return_value={"commits": [{"sha": "held-merge"}]}) as gh:
            self.assertEqual(R._start(self.con, rel, log=lambda _: None), "aborted")
        gh.assert_called_once_with(["api", "repos/o/api/compare/main...staging"])
        with mock.patch.object(M, "db", lambda: self.con):
            M.mark_done("P1")
        self.restage()
        self.assertEqual(self.stage(MS), "collecting")
        self.assertTrue(M.ready(self.con, "P1"))  # tick opens the second milestone PR
        self.pr(MS, "MERGED", "staging", merged_at="2026-10-30T05")
        self.restage()
        self.assertEqual(self.stage(MS), "staged")
        self.assertFalse(M.awaiting_next_round(self.con, MS))

    def test_round_completes_only_its_own_subtasks(self):
        self.ticket("A")
        self.pr("A", "MERGED", "milestone/P1", merged_at="2026-10-30T01")
        self.ticket("B")
        self.pr("B", "MERGED", "milestone/P1", merged_at="2026-10-30T05")  # merged after the milestone PR
        self.ticket(MS, in_ms=0)
        shipped = self.pr(MS, "MERGED", "staging", merged_at="2026-10-30T02")
        self.pr(MS, "OPEN", "staging")
        done = []
        with mock.patch.object(asana_write, "asana", side_effect=lambda m, path, body=None: done.append(path)):
            R.complete_asana(self.con, MS, pr_url=shipped)
        self.assertEqual(done, ["/tasks/A"])
        self.assertFalse(self.row(MS)["completed"])

    def test_complete_subtasks_then_parent(self):
        self.ticket("P1", parent=None, in_ms=0, tags=("tp-milestone",))
        self.ticket("A")
        self.pr("A", "MERGED", "milestone/P1")
        self.ticket("B", repo="31_Web", stage="skipped")
        self.ticket(MS, in_ms=0)
        self.ticket("ms:P1:31_Web", in_ms=0, repo="31_Web")
        done = []
        with mock.patch.object(asana_write, "asana", side_effect=lambda m, path, body=None: done.append(path)):
            self.assertIsNone(R.complete_asana(self.con, MS))
            self.assertEqual(done, ["/tasks/A"])  # Web's milestone is not live yet: parent stays open
            self.assertIsNotNone(self.con.execute("SELECT prod_at FROM prs WHERE ticket_gid='A'").fetchone()["prod_at"])
            self.assertIsNone(R.complete_asana(self.con, "ms:P1:31_Web"))
        self.assertEqual(done, ["/tasks/A", "/tasks/P1"])
        self.assertEqual(self.row("P1")["completed"], 1)
        self.assertEqual(self.row("B")["completed"], 0)  # not merged into the milestone: not ours to complete


    # ------------------------------------------------------------ 수신함 alerts (TP-105)

    def _dbs(self):
        for mod in (P, M, N, review):
            p = mock.patch.object(mod, "db", lambda: self.con)
            p.start()
            self.addCleanup(p.stop)

    def alerts(self, kind=None):
        return [a for a in N.unread() if kind in (None, a["kind"])]

    def save_review(self, url, verdict="approve"):
        with tempfile.NamedTemporaryFile("w", suffix=".md") as f, mock.patch("builtins.print"):
            f.write("body")
            f.flush()
            P.review_save(url, "a" * 40, verdict, f.name, "요약", post=False)

    def test_review_alert_only_for_ordinary_tickets(self):
        self._dbs()
        self.ticket("T", parent=None, in_ms=0)
        self.con.execute("UPDATE tickets SET url='https://issue/T' WHERE gid='T'")
        url = self.pr("T", "OPEN", "staging")
        self.ticket("A")  # milestone subtask
        sub = self.pr("A", "OPEN", "milestone/P1")
        self.ticket(MS, in_ms=0)  # milestone PR ticket
        ms = self.pr(MS, "OPEN", "staging")
        self.save_review(url, "changes")
        self.save_review(sub)
        self.save_review(ms)
        [a] = self.alerts()
        self.assertEqual((a["kind"], a["priority"], a["title"], a["body"], a["pr_url"], a["ticket_key"], a["ticket_url"]),
                         ("review_changes", "info", "T PR #1 AI 리뷰: 수정 요청", "요약", url, "T", "https://issue/T"))
        self.assertEqual(N.unread_count(), 1)
        self.save_review(url, "approve")
        latest = self.alerts()[0]
        self.assertEqual((latest["kind"], latest["priority"], latest["pr_url"]), ("review_approved", "action", url))
        self.save_review(url, "blocked")
        blocked_review = self.alerts()[0]
        self.assertEqual((blocked_review["kind"], blocked_review["priority"], blocked_review["pr_url"]),
                         ("review_changes", "urgent", url))

    def test_review_alert_opens_board_or_milestone(self):
        self._dbs()
        config_io.write_config(self.con, {"settings": {"deploy": {"repos": RULES}}, "project_map": {
            "repos": {API: {"github": "o/api"}, "Loose": {"github": "o/loose"}},
            "projects": [{"id": "pul sar", "name": "P", "source": "asana", "asana_gid": "G1", "repos": [{"repo": API}]},
                         {"id": "docs", "name": "D", "source": "asana", "asana_gid": "G2", "repos": []}]}})
        self.con.execute("INSERT INTO project_map(project_gid,project_id) VALUES ('G2','docs')")
        self.ticket("T", parent=None, in_ms=0)
        self.ticket("A")  # milestone subtask
        self.ticket(MS, in_ms=0)  # milestone PR ticket
        urls = {}
        for gid in ("T", "A", MS):
            urls[gid] = self.pr(gid, "OPEN", "staging")
            kind = "review_approved" if gid == "T" else "review"  # both granular and legacy review kinds resolve href
            N.add(self.con, kind, gid, "b", urls[gid], gid)  # what review_save would store (it skips milestone work)
        def href():
            return {a["ticket_gid"]: a["href"] for a in self.alerts()}
        self.assertEqual(href(), {"T": "#projects/pul%20sar/board", "A": "#milestones/P1", MS: "#milestones/P1"})
        self.assertEqual(self.alerts()[-1]["pr_url"], urls["T"])
        self.con.execute("UPDATE tickets SET project_gid='G2' WHERE gid='T'")  # its Asana project's tp project wins
        self.assertEqual(href()["T"], "#projects/docs/board")
        self.con.execute("UPDATE tickets SET project_gid=NULL WHERE gid='T'")
        self.con.execute("UPDATE prs SET repo='Loose' WHERE ticket_gid='T'")  # a repo in no project: 미분류
        self.assertEqual(href()["T"], f"#projects/{migrations.UNSORTED}/board")
        self.con.execute("UPDATE prs SET repo='Unknown' WHERE ticket_gid='T'")  # no board shows it: the PR
        self.assertEqual(href()["T"], urls["T"])

    def test_ms_ready_once_and_again_after_a_subtask_reopens(self):
        self._dbs()
        self.ticket("A", stage="in_progress")
        self.ticket(MS, in_ms=0)
        self.restage()
        self.assertEqual(M.notify_ready(self.con), 0)  # still in progress
        self.pr("A", "MERGED", "milestone/P1", merged_at="2026-11-10T01")
        self.con.execute("UPDATE tickets SET stage=NULL WHERE gid='A'")
        self.restage()
        self.assertEqual([M.notify_ready(self.con) for _ in range(3)], [1, 0, 0])  # repeated ticks: one alert
        [a] = self.alerts("ms_ready")
        self.assertEqual((a["href"], a["ticket_gid"]), ("#milestones/P1", MS))
        self.assertIn("마일스톤 작업 완료 처리 필요", a["title"])
        self.ticket("B", stage="queued")  # a subtask in progress again re-arms it
        self.restage()
        self.assertEqual(M.notify_ready(self.con), 0)
        self.pr("B", "MERGED", "milestone/P1", merged_at="2026-11-10T02")
        self.con.execute("UPDATE tickets SET stage=NULL WHERE gid='B'")
        self.restage()
        self.assertEqual(M.notify_ready(self.con), 1)
        self.assertEqual(len(self.alerts("ms_ready")), 1)  # the first one went read when B reopened it
        M.mark_done("P1")  # pressed from the 마일스톤 page: the alert is done too
        self.assertEqual(self.alerts(), [])

    def test_no_ms_ready_for_a_skipped_milestone(self):
        self._dbs()
        self.ticket("A")
        self.pr("A", "MERGED", "milestone/P1", merged_at="2026-11-10T01")
        self.ticket(MS, in_ms=0)
        self.con.execute("UPDATE tickets SET skip=1 WHERE gid=?", (MS,))
        self.restage()
        self.assertEqual(M.notify_ready(self.con), 0)

    def test_no_ms_ready_after_done_pressed(self):
        self._dbs()
        self.ticket("A")
        self.pr("A", "MERGED", "milestone/P1", merged_at="2026-11-10T01")
        self.ticket(MS, in_ms=0)
        self.restage()
        M.mark_done("P1")
        self.assertEqual(M.notify_ready(self.con), 0)
        self.assertEqual(self.alerts(), [])

    def test_read_and_read_all_upto(self):
        self._dbs()
        for i in range(3):
            N.add(self.con, "review", f"t{i}", "b", "#x")
        ids = [a["id"] for a in self.alerts()]  # newest first
        N.read(ids[0])
        self.assertEqual(N.unread_count(), 2)
        N.add(self.con, "review", "came in after the 수신함 loaded", "b", "#x")
        N.read_all(ids[1])
        self.assertEqual([a["title"] for a in self.alerts()], ["came in after the 수신함 loaded"])
        for bad in (None, "3", -1, True):
            with self.assertRaises(SystemExit):
                N.read(bad)

    def _show(self, ref):
        out = io.StringIO()
        with mock.patch.object(cli_pipeline, "db", lambda: self.con), contextlib.redirect_stdout(out):
            cli.main(["show", ref])
        return json.loads(out.getvalue())

    def test_show_unassigned_asana_and_github_milestone_parents(self):
        # Unassigned Asana parent (no row in tickets for 1001): both AS-1001 and 1001 work.
        ms_1001 = M.ms_gid("1001", API)
        self.ticket("A", parent="1001", in_ms=1, repo=API)
        self.ticket(ms_1001, parent="1001", in_ms=0, repo=API)
        pr_url = self.pr(ms_1001, "OPEN", "staging", verdict="approve")
        self.con.execute("UPDATE reviews SET ticket_gid=? WHERE pr_url=?", (ms_1001, pr_url))
        self.con.execute("UPDATE tickets SET url='https://app.asana.com/0/1/1001' WHERE gid=?", (ms_1001,))

        # Non-milestone parent (in_milestone=0, no ms: row) returns None / ticket not found.
        self.ticket("N1", parent="1002", in_ms=0, repo=API)
        self.assertIsNone(M.detail(self.con, "1002"))
        with self.assertRaisesRegex(SystemExit, "ticket not found"):
            self._show("AS-1002")

        for ref in ("AS-1001", "1001"):
            shown = self._show(ref)
            self.assertEqual(shown["milestone"]["gid"], "1001")
            self.assertEqual(shown["milestone"]["key"], "AS-1001")
            self.assertEqual(shown["milestone"]["name"], "#13 PR mail")
            self.assertEqual(shown["milestone"]["url"], "https://app.asana.com/0/1/1001")
            self.assertEqual(shown["milestone"]["branch"], "milestone/1001")
            self.assertEqual([s["gid"] for s in shown["subtasks"]], ["A"])
            self.assertEqual(len(shown["repos"]), 1)
            self.assertEqual(shown["repos"][0]["repo"], API)
            self.assertEqual(shown["repos"][0]["ticket"]["gid"], ms_1001)
            self.assertEqual([p["url"] for p in shown["repos"][0]["prs"]], [pr_url])
            self.assertEqual([r["verdict"] for r in shown["repos"][0]["reviews"]], ["approve"])

        # Cross-repo GitHub milestone parent (no row in tickets for gh:other/repo#12) with multiple sorted repos.
        self.con.execute("INSERT INTO repos(name, github) VALUES ('14_Shop', 'o/shop')")
        gh_parent = "gh:other/repo#12"
        self.ticket("gh:o/shop#1", parent=gh_parent, in_ms=1, repo="14_Shop")
        self.ticket("gh:o/api#2", parent=gh_parent, in_ms=1, repo=API)
        self.ticket(M.ms_gid(gh_parent, API), parent=gh_parent, in_ms=0, repo=API)
        self.ticket(M.ms_gid(gh_parent, "14_Shop"), parent=gh_parent, in_ms=0, repo="14_Shop")

        shown = self._show("GH:Other/Repo#12")
        self.assertEqual(shown["milestone"]["gid"], gh_parent)
        self.assertEqual(shown["milestone"]["key"], gh_parent)
        self.assertEqual(shown["milestone"]["branch"], M.branch(gh_parent))
        self.assertEqual({s["gid"] for s in shown["subtasks"]}, {"gh:o/shop#1", "gh:o/api#2"})
        self.assertEqual([r["repo"] for r in shown["repos"]], ["14_Shop", API])

    def test_second_round_open_pr_stays_active_with_previous_merged_pr(self):
        self.ticket("A")
        self.pr("A", "MERGED", "milestone/P1", merged_at="2026-10-30T01")
        self.ticket(MS, in_ms=0)
        r1_url = self.pr(MS, "MERGED", "staging", merged_at="2026-10-30T02", prod_at="2026-10-30T03")
        self.con.execute("UPDATE runs SET state='finished' WHERE ticket_gid=?", (MS,))
        self.ticket("B")
        self.pr("B", "MERGED", "milestone/P1", merged_at="2026-10-30T04")
        self.con.execute("UPDATE tickets SET ms_done_at='2026-10-30T04:30' WHERE gid=?", (MS,))
        self.con.commit()

        tmp = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        wt_path = tmp / API / P.slug(MS)
        wt_path.mkdir(parents=True)
        pr_old = {"number": 100, "url": r1_url, "state": "MERGED", "isDraft": False, "headRefOid": "1" * 40,
                  "title": "round 1", "createdAt": "2026-10-30T01", "updatedAt": "2026-10-30T02",
                  "baseRefName": "staging", "mergedAt": "2026-10-30T02", "mergeCommit": {"oid": "2" * 40},
                  "mergeable": None}
        pr_new = {"number": 352, "url": "https://github.com/o/api/pull/352", "state": "OPEN", "isDraft": False,
                  "headRefOid": "3" * 40, "title": "round 2", "createdAt": "2026-10-30T05",
                  "updatedAt": "2026-10-30T05", "baseRefName": "staging", "mergedAt": None,
                  "mergeCommit": None, "mergeable": "MERGEABLE"}
        self.con.execute("UPDATE repos SET path=? WHERE name=?", (str(tmp), API))
        self.con.commit()

        with mock.patch.object(M, "_ahead", return_value=1), \
                mock.patch.object(M.R, "root", return_value=tmp), \
                mock.patch.object(M, "run", return_value=mock.Mock(returncode=0, stdout="")), \
                mock.patch.object(M, "_gh", side_effect=[mock.Mock(stdout="[]"), mock.Mock(stdout="")]), \
                mock.patch.object(pr_tracking, "gh_json", return_value=[pr_new, pr_old]):
            self.assertEqual(M.open_pr(self.con, self.row(MS), log=lambda *_: None), 1)

        latest = M.latest_run(self.con, MS)
        self.assertEqual(latest["state"], "active")
        self.assertEqual(M.run_pr(self.con, latest["id"])["state"], "OPEN")

    def test_reparented_subtasks_complete_with_merged_milestone_across_sources(self):
        cases = [
            ("P1", "P2", "A1", "staging", "staged"),
            ("gh:o/api#10", "gh:o/api#20", "gh:o/api#101", "staging", "staged"),
            ("notion:aaaa0000-0000-0000-0000-000000000001", "notion:bbbb0000-0000-0000-0000-000000000002",
             "notion:cccc0000-0000-0000-0000-000000000003", "staging", "staged"),
        ]
        for p1, p2, child, base_target, expected_staged in cases:
            with self.subTest(child=child):
                self.ticket(p1, parent=None, in_ms=0, tags=("tp-milestone",))
                self.ticket(p2, parent=None, in_ms=0, tags=("tp-milestone",))
                self.ticket(child, parent=p1)
                if child.startswith("notion:"):
                    self.con.execute("UPDATE tickets SET project_gid='notion:p1' WHERE gid IN (?, ?, ?)", (p1, p2, child))
                with mock.patch.object(milestone_state, "_gh"):
                    ms_branch = M.ensure(self.con, self.row(child), API)
                ms1 = M.ms_gid(p1, API)
                if child.startswith("notion:"):
                    self.con.execute("UPDATE tickets SET project_gid='notion:p1' WHERE gid=?", (ms1,))
                self.pr(child, "MERGED", ms_branch, merged_at="2026-11-01T01")
                # Subtask moves to a different milestone after its PR already merged into p1's branch.
                self.con.execute("UPDATE tickets SET parent_gid=?, parent_name='Other' WHERE gid=?", (p2, child))
                ms_pr_url = self.pr(ms1, "MERGED", base_target, merged_at="2026-11-01T02")
                sub_pr = M.run_pr(self.con, M.latest_run(self.con, child)["id"])
                carrying = M.carrying_pr(self.con, self.row(child), sub_pr)
                self.assertIsNotNone(carrying)
                self.assertEqual(carrying["url"], ms_pr_url)
                self.assertEqual(self.stage(child), expected_staged)

                with mock.patch.object(asana_write, "asana"), \
                        mock.patch.object(asana_write, "_gh"), \
                        mock.patch.object(notion_stages, "enqueue"):
                    self.assertIsNone(M.complete(self.con, ms1, pr_url=ms_pr_url))
                self.con.execute("UPDATE prs SET prod_at='2026-11-01T03' WHERE url=?", (ms_pr_url,))
                self.restage()
                self.assertEqual(self.row(child)["completed"], 1)
                self.assertEqual(self.row(child)["stage"], "done")
                self.assertIsNotNone(
                    self.con.execute("SELECT prod_at FROM prs WHERE ticket_gid=?", (child,)).fetchone()["prod_at"]
                )

    def test_closed_milestone_ticket_stage_and_reopen_protection(self):
        parent = "notion:aaaa0000-0000-0000-0000-000000000099"
        ms = M.ms_gid(parent, API)
        self.ticket("A", parent=parent)
        self.ticket(ms, parent=parent, in_ms=1)
        self.con.execute("UPDATE tickets SET assigned=0, completed=0 WHERE gid=?", (ms,))
        self.restage()
        self.assertEqual(self.row(ms)["stage"], "closed")
        self.assertIsNotNone(self.row(ms)["done_at"])
        self.assertFalse(M.awaiting_next_round(self.con, ms))

        # Even with unfinished subtasks and a finished run + CLOSED PR, stage stays closed and reopen does not touch it.
        url = self.pr(ms, "CLOSED", "staging")
        self.con.execute("UPDATE runs SET state='finished' WHERE ticket_gid=?", (ms,))
        self.con.commit()
        self.assertEqual(milestone_state.stage(self.con, self.row(ms), self.con.execute("SELECT * FROM prs WHERE url=?", (url,)).fetchone()), "closed")
        self.assertEqual(self.stage(ms), "closed")
        self.assertEqual(M.reopen(self.con, log=lambda *_: None), 0)
        self.assertEqual(M.notify_ready(self.con), 0)
        self.assertEqual((self.row(ms)["assigned"], self.row(ms)["completed"], self.row(ms)["stage"]), (0, 0, "closed"))

        # With a prior finished run whose PR is already prod_at, stage stays closed.
        self.con.execute("UPDATE prs SET state='MERGED', prod_at='2026-12-01T00:00:00Z' WHERE url=?", (url,))
        self.con.commit()
        self.assertEqual(self.stage(ms), "closed")

        # While an untracked merged PR (no prod_at, no release_id) or OPEN PR exists, PR flow wins over closed.
        self.con.execute("UPDATE prs SET prod_at=NULL WHERE url=?", (url,))
        self.con.commit()
        self.assertEqual(self.stage(ms), "staged")
        self.con.execute("UPDATE prs SET state='OPEN', merged_at=NULL WHERE url=?", (url,))
        self.con.commit()
        self.assertEqual(self.stage(ms), "pr_open")

if __name__ == "__main__":
    unittest.main()
