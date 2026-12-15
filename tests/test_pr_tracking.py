"""PR scan contracts with isolated worktree, GitHub and agent fixtures."""
import sqlite3
import tempfile
import threading
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest import mock

from ticket_pilot import cli_pipeline, milestone_state, notion_stages, pipeline, pr_tracking, review, track
from ticket_pilot.storage import db as storage_db
from ticket_pilot.storage import schema


class PullRequestTrackingTest(unittest.TestCase):
    def setUp(self):
        tmp = self.enterContext(tempfile.TemporaryDirectory())
        self.path = str(Path(tmp).resolve())
        self.con = sqlite3.connect(":memory:")
        self.addCleanup(self.con.close)
        self.con.row_factory = sqlite3.Row
        self.con.executescript(schema.SCHEMA)
        storage_db._migrate(self.con)
        self.con.execute("INSERT INTO repos(name,path,github) VALUES ('app',?,'example/app')", (self.path,))
        self.con.execute("INSERT INTO tickets(gid,key,name,has_tag,assigned) VALUES ('A','APP-1','task',1,1)")
        self.handle = f"999999 {self.path}/agent.log"
        self.rid = self.con.execute(
            """INSERT INTO runs(ticket_gid,repo,worktree_path,worktree_name,ws_status,state,terminal)
               VALUES ('A','app',?,'app-1','in-progress','active',?)""", (self.path, self.handle)).lastrowid
        self.pr = {"number": 7, "url": "https://github.com/example/app/pull/7", "state": "OPEN", "isDraft": True,
                   "title": "task", "headRefOid": "a" * 40, "createdAt": "2026-10-01", "updatedAt": "2026-10-01",
                   "baseRefName": "main", "mergeable": "CONFLICTING"}
        self.enterContext(mock.patch.object(pr_tracking, "db", return_value=self.con))
        self.enterContext(mock.patch.object(milestone_state, "base_for", return_value=None))
        self.enterContext(mock.patch.object(pr_tracking.N, "project_layout", return_value=[]))
        self.enterContext(mock.patch.object(pr_tracking.R, "worktrees", return_value=[
            {"path": self.path, "branch": "tp/app-1"}]))

    def scan(self):
        self.assertEqual(pipeline.scan(log=lambda *_: None), {"active_runs": 1, "prs": 1})

    def count_events(self, kind):
        return self.con.execute("SELECT count(*) FROM events WHERE kind=?", (kind,)).fetchone()[0]

    def test_scan_uses_new_pr_for_exit_and_deduplicates_repeated_conflicts(self):
        with mock.patch.object(pr_tracking, "gh_json", side_effect=lambda _: [self.pr.copy()]) as gh, \
                mock.patch.object(pr_tracking, "run", return_value=SimpleNamespace(stdout="")) as git, \
                mock.patch.object(pr_tracking.R, "agent_state", return_value=(False, 0)) as agent:
            calls = mock.Mock()
            calls.attach_mock(gh, "gh")
            calls.attach_mock(git, "git")
            calls.attach_mock(agent, "agent")
            self.scan()
            self.assertEqual([c[0] for c in calls.mock_calls], ["gh", "git", "agent"])
            self.assertEqual(gh.call_args.args[0][:8],
                             ["pr", "list", "--repo", "example/app", "--head", "tp/app-1", "--state", "all"])
            r = pr_tracking.latest_run(self.con, "A")
            self.assertEqual((r["ws_status"], r["ws_comment"]), ("in-review", "PR #7 ready (agent exited)"))
            self.assertEqual(self.con.execute("SELECT stage FROM tickets").fetchone()[0], "conflict")

            self.scan()
            self.assertEqual(self.con.execute("SELECT count(*) FROM prs").fetchone()[0], 1)
            self.assertEqual(self.count_events("conflict"), 1)
            self.assertEqual(self.count_events("agent_exit"), 1)
            self.pr["mergeable"] = "UNKNOWN"
            self.scan()
            self.assertEqual(pr_tracking.run_pr(self.con, self.rid)["mergeable"], "CONFLICTING")
            self.pr["headRefOid"] = "b" * 40
            self.scan()
            self.assertIsNone(pr_tracking.run_pr(self.con, self.rid)["mergeable"])

    def test_direct_push_violation_is_recorded_once_across_scans(self):
        self.pr["mergeable"] = "MERGEABLE"
        heads = "deadbeef\trefs/heads/milestone/parent\n"
        commit = "deadbeef" + "a" * 32 + "\x1f[APP-1] direct push\n"
        with mock.patch.object(pr_tracking, "gh_json", return_value=[self.pr]), \
                mock.patch.object(pr_tracking, "run", side_effect=[
                    SimpleNamespace(stdout=out) for out in (heads, "", commit) * 2]), \
                mock.patch.object(pr_tracking.R, "running", return_value=True), \
                mock.patch.object(pr_tracking.R, "stop") as stop:
            self.scan()
            r = pr_tracking.latest_run(self.con, "A")
            self.assertEqual(r["ws_status"], "todo")
            self.assertTrue(r["ws_comment"].startswith(pr_tracking.VIOLATION))
            self.assertIn("milestone/parent", r["ws_comment"])
            self.assertEqual(self.con.execute("SELECT stage FROM tickets").fetchone()[0], "blocked")
            self.scan()
        stop.assert_called_once_with(self.handle)
        self.assertEqual(self.count_events("violation"), 1)

    def test_timeout_stops_the_agent_and_blocks_once(self):
        pr_tracking.MU.register(self.con, self.handle, "work", "A", track_ws_set=True)
        with mock.patch.object(pr_tracking, "settings", return_value={"agent_max_min": 1}), \
                mock.patch.object(pr_tracking.R, "agent_state", return_value=(True, None)), \
                mock.patch.object(pr_tracking.R, "started_at", return_value=1), \
                mock.patch.object(pr_tracking.time, "time", return_value=62), \
                mock.patch.object(pr_tracking.R, "last_message", return_value="still working") as last_message, \
                mock.patch.object(pr_tracking.R, "stop") as stop:
            pr_tracking.agent_exits(self.con)
            pr_tracking.agent_exits(self.con)

        stop.assert_called_once_with(self.handle)
        last_message.assert_called_once_with(self.handle, final_only=True, end=62)
        r = pr_tracking.latest_run(self.con, "A")
        self.assertEqual(r["ws_status"], "todo")
        self.assertIn("BLOCKED: still working", r["ws_comment"])
        self.assertIn("agent stopped after 1 min", r["ws_comment"])
        self.assertEqual(self.count_events("agent_timeout"), 1)
        self.assertEqual(self.con.execute("SELECT exit_event FROM metric_agent_runs").fetchone()[0],
                         self.con.execute("SELECT id FROM events WHERE kind='agent_timeout'").fetchone()[0])

    def test_tool_call_limit_stops_agent_blocks_and_records_notification(self):
        pr_tracking.MU.register(self.con, self.handle, "work", "A", track_ws_set=True)
        with mock.patch.object(pr_tracking, "settings",
                               return_value={"agent_max_min": 240, "agent_max_tool_calls": 300, "agent_max_tokens": 0}), \
                mock.patch.object(pr_tracking.R, "agent_state", return_value=(True, None)), \
                mock.patch.object(pr_tracking.R, "started_at", return_value=1), \
                mock.patch.object(pr_tracking.time, "time", return_value=120), \
                mock.patch.object(pr_tracking.MU, "live_usage", return_value=(301, 12_000_000)) as live_usage, \
                mock.patch.object(pr_tracking.R, "last_message", return_value="partial progress") as last_message, \
                mock.patch.object(pr_tracking.R, "stop") as stop:
            pr_tracking.agent_exits(self.con)
            pr_tracking.agent_exits(self.con)

        live_usage.assert_called_once_with(self.handle, start=1, end=120)
        stop.assert_called_once_with(self.handle)
        last_message.assert_called_once_with(self.handle, final_only=True, end=120)
        r = pr_tracking.latest_run(self.con, "A")
        self.assertEqual(r["ws_status"], "todo")
        self.assertEqual(r["block_reason"], "agent_limit")
        self.assertIn("BLOCKED: partial progress", r["ws_comment"])
        self.assertIn("tool calls 301/300 (agent_max_tool_calls)", r["ws_comment"])
        self.assertEqual(self.count_events("agent_limit"), 1)
        notif = self.con.execute("SELECT kind, body FROM notifications WHERE ticket_gid='A'").fetchone()
        self.assertIsNotNone(notif)
        self.assertEqual(notif["kind"], "blocked")
        self.assertIn("agent_max_tool_calls", notif["body"])
        self.assertEqual(self.con.execute("SELECT exit_event FROM metric_agent_runs").fetchone()[0],
                         self.con.execute("SELECT id FROM events WHERE kind='agent_limit'").fetchone()[0])

    def test_token_limit_stops_agent_and_blocks(self):
        with mock.patch.object(pr_tracking, "settings",
                               return_value={"agent_max_min": 240, "agent_max_tool_calls": 0, "agent_max_tokens": 40_000_000}), \
                mock.patch.object(pr_tracking.R, "agent_state", return_value=(True, None)), \
                mock.patch.object(pr_tracking.R, "started_at", return_value=1), \
                mock.patch.object(pr_tracking.time, "time", return_value=120), \
                mock.patch.object(pr_tracking.MU, "live_usage", return_value=(120, 40_000_001)), \
                mock.patch.object(pr_tracking.R, "last_message", return_value=None), \
                mock.patch.object(pr_tracking.R, "stop") as stop:
            pr_tracking.agent_exits(self.con)

        stop.assert_called_once_with(self.handle)
        r = pr_tracking.latest_run(self.con, "A")
        self.assertEqual(r["ws_status"], "todo")
        self.assertEqual(r["block_reason"], "agent_limit")
        self.assertIn("tokens 40,000,001/40,000,000 (agent_max_tokens)", r["ws_comment"])
        self.assertEqual(self.count_events("agent_limit"), 1)

    def test_guardrail_disabled_or_unreadable_transcript_does_not_stop_agent(self):
        # Both limits 0 -> disabled, live_usage is never called.
        with mock.patch.object(pr_tracking, "settings",
                               return_value={"agent_max_min": 240, "agent_max_tool_calls": 0, "agent_max_tokens": 0}), \
                mock.patch.object(pr_tracking.R, "agent_state", return_value=(True, None)), \
                mock.patch.object(pr_tracking.R, "started_at", return_value=1), \
                mock.patch.object(pr_tracking.time, "time", return_value=120), \
                mock.patch.object(pr_tracking.MU, "live_usage") as live_usage, \
                mock.patch.object(pr_tracking.R, "stop") as stop:
            pr_tracking.agent_exits(self.con)
        live_usage.assert_not_called()
        stop.assert_not_called()

        # Limits enabled, but transcript is missing/unreadable -> live_usage returns (None, None) -> pass without stopping.
        with mock.patch.object(pr_tracking, "settings",
                               return_value={"agent_max_min": 240, "agent_max_tool_calls": 300, "agent_max_tokens": 40_000_000}), \
                mock.patch.object(pr_tracking.R, "agent_state", return_value=(True, None)), \
                mock.patch.object(pr_tracking.R, "started_at", return_value=1), \
                mock.patch.object(pr_tracking.time, "time", return_value=120), \
                mock.patch.object(pr_tracking.R, "stop") as stop:
            pr_tracking.agent_exits(self.con)
        stop.assert_not_called()
        r = pr_tracking.latest_run(self.con, "A")
        self.assertEqual(r["ws_status"], "in-progress")
        self.assertIsNone(r["block_reason"])
        self.assertEqual(self.count_events("agent_limit"), 0)

        # Direct live_usage safety check: OSError from measure() is swallowed and returns (None, None).
        log_file = Path(self.path) / "fake.log"
        log_file.write_text("")
        Path(f"{log_file}.json").write_text('{"agent": "codex", "started": 100}')
        with mock.patch.object(pr_tracking.MU, "measure", side_effect=OSError("boom")):
            self.assertEqual(pr_tracking.MU.live_usage(f"123 {log_file}"), (None, None))

    def test_scan_parallelizes_pr_fetches_and_deduplicates_repo_git_audits(self):
        tmp2 = self.enterContext(tempfile.TemporaryDirectory())
        repo2 = str(Path(tmp2).resolve())
        wt2 = str((Path(self.path) / "wt2").resolve())
        wt3 = str((Path(repo2) / "wt3").resolve())
        Path(wt2).mkdir()
        Path(wt3).mkdir()
        self.con.execute("INSERT INTO repos(name,path,github) VALUES ('web',?,'example/web')", (repo2,))
        self.con.execute("INSERT INTO tickets(gid,key,name,has_tag,assigned) VALUES ('B','APP-2','task2',1,1)")
        self.con.execute("INSERT INTO tickets(gid,key,name,has_tag,assigned) VALUES ('C','WEB-1','task3',1,1)")
        self.con.execute("""INSERT INTO runs(ticket_gid,repo,worktree_path,worktree_name,ws_status,state)
                            VALUES ('B','app',?,'app-2','in-progress','active')""", (wt2,))
        self.con.execute("""INSERT INTO runs(ticket_gid,repo,worktree_path,worktree_name,ws_status,state)
                            VALUES ('C','web',?,'web-1','in-progress','active')""", (wt3,))
        self.con.commit()

        pr_barrier = threading.Barrier(3, timeout=3)
        repo_barrier = threading.Barrier(2, timeout=3)
        git_calls = []

        def fake_gh(args):
            pr_barrier.wait()
            branch = args[args.index("--head") + 1]
            repo = args[args.index("--repo") + 1]
            num = {"tp/app-1": 7, "tp/app-2": 8, "tp/web-1": 9}[branch]
            return [{**self.pr, "number": num, "url": f"https://github.com/{repo}/pull/{num}",
                     "mergeable": "MERGEABLE"}]

        def fake_git(cmd, **_kw):
            git_calls.append(cmd)
            if "ls-remote" in cmd:
                repo_barrier.wait()
                return SimpleNamespace(stdout="deadbeef\trefs/heads/main\n")
            if "log" in cmd:
                return SimpleNamespace(stdout="")
            return SimpleNamespace(stdout="")

        with mock.patch.object(pr_tracking.R, "worktrees", return_value=[
            {"path": self.path, "branch": "tp/app-1"},
            {"path": wt2, "branch": "tp/app-2"},
            {"path": wt3, "branch": "tp/web-1"},
        ]), mock.patch.object(pr_tracking, "gh_json", side_effect=fake_gh), \
                mock.patch.object(pr_tracking, "run", side_effect=fake_git), \
                mock.patch.object(pr_tracking.R, "agent_state", return_value=(True, None)):
            res = pipeline.scan(log=lambda *_: None)

        self.assertEqual(res, {"active_runs": 3, "prs": 3})
        self.assertEqual(self.con.execute("SELECT count(*) FROM prs").fetchone()[0], 3)
        # ls-remote and fetch run once per unique repo checkout (2 repos, not 3 runs).
        ls_calls = [c for c in git_calls if "ls-remote" in c]
        fetch_calls = [c for c in git_calls if "fetch" in c]
        self.assertEqual(len(ls_calls), 2)
        self.assertEqual(len(fetch_calls), 2)

    def test_scan_fast_path_scope_and_idle_guard(self):
        tmp2 = self.enterContext(tempfile.TemporaryDirectory())
        repo2 = str(Path(tmp2).resolve())
        self.con.execute("INSERT INTO repos(name,path,github) VALUES ('web',?,'example/web')", (repo2,))
        self.con.execute("INSERT INTO tickets(gid,key,name,has_tag,assigned) VALUES ('B','WEB-1','task2',1,1)")
        self.con.execute("""INSERT INTO runs(ticket_gid,repo,worktree_path,worktree_name,ws_status,state)
                            VALUES ('B','web',?,'web-1','in-progress','active')""", (repo2,))
        self.con.commit()

        with mock.patch.object(pr_tracking.R, "worktrees", return_value=[
            {"path": repo2, "branch": "tp/web-1"}]) as wts, \
                mock.patch.object(pr_tracking, "gh_json", return_value=[{
                    **self.pr, "number": 11, "url": "https://github.com/example/web/pull/11",
                    "mergeable": "MERGEABLE"}]) as gh, \
                mock.patch.object(pr_tracking, "run", return_value=SimpleNamespace(stdout="")), \
                mock.patch.object(pr_tracking.R, "agent_state", return_value=(True, None)):
            res = pipeline.scan(log=lambda *_: None, ticket_gids=["B"])
        self.assertEqual(res, {"active_runs": 1, "prs": 1})
        wts.assert_called_once_with([("web", repo2)])
        gh.assert_called_once()
        self.assertIn("example/web", gh.call_args.args[0])

        # Finished run with an OPEN PR is still scanned (without calling R.worktrees when branch is known).
        self.con.execute("UPDATE runs SET state='finished'")
        self.con.commit()
        with mock.patch.object(pr_tracking.R, "worktrees") as wts, \
                mock.patch.object(pr_tracking, "gh_json", return_value=[{
                    **self.pr, "number": 11, "url": "https://github.com/example/web/pull/11",
                    "mergeable": "MERGEABLE"}]) as gh, \
                mock.patch.object(pr_tracking, "run") as git:
            self.assertEqual(pipeline.scan(log=lambda *_: None), {"active_runs": 0, "prs": 1})
        wts.assert_not_called()
        gh.assert_called_once()
        git.assert_not_called()

        # Idle guard: when no active runs or finished runs with OPEN PRs exist, scan makes zero calls.
        self.con.execute("UPDATE prs SET state='MERGED'")
        self.con.commit()
        with mock.patch.object(pr_tracking.R, "worktrees") as wts, \
                mock.patch.object(pr_tracking, "gh_json") as gh, \
                mock.patch.object(pr_tracking, "run") as git:
            self.assertEqual(pipeline.scan(log=lambda *_: None), {"active_runs": 0, "prs": 0})
        wts.assert_not_called()
        gh.assert_not_called()
        git.assert_not_called()

    def test_refresh_prs_keeps_run_active_when_open_pr_coexists_with_merged_or_closed_pr(self):
        self.con.execute("UPDATE runs SET branch='tp/app-1' WHERE id=?", (self.rid,))
        self.con.commit()
        r = self.con.execute("SELECT r.*, rp.github FROM runs r JOIN repos rp ON rp.name=r.repo WHERE r.id=?",
                             (self.rid,)).fetchone()
        old_merged = {**self.pr, "number": 5, "url": "https://github.com/example/app/pull/5",
                      "state": "MERGED", "mergedAt": "2026-09-20T00:00:00Z", "mergeCommit": {"oid": "c" * 40},
                      "mergeable": None}
        old_closed = {**self.pr, "number": 6, "url": "https://github.com/example/app/pull/6",
                      "state": "CLOSED", "mergedAt": None, "mergeCommit": None, "mergeable": None}
        open_pr = {**self.pr, "number": 7, "state": "OPEN", "mergeable": "CONFLICTING"}

        with mock.patch.object(pr_tracking, "gh_json", return_value=[old_merged, old_closed, open_pr]):
            self.assertEqual(pr_tracking.refresh_prs(self.con, r, "tp/app-1"), 3)
        self.assertEqual(pr_tracking.latest_run(self.con, "A")["state"], "active")
        self.assertEqual(pr_tracking.run_pr(self.con, self.rid)["state"], "OPEN")

        # An active run with no PR of its own yet is not finished by an earlier run's MERGED PR on the branch.
        self.con.execute("UPDATE runs SET state='finished' WHERE id=?", (self.rid,))
        rid2 = self.con.execute(
            """INSERT INTO runs(ticket_gid,repo,worktree_path,worktree_name,branch,ws_status,state)
               VALUES ('A','app',?,'app-1-r2','tp/app-1','in-progress','active')""",
            (self.path,),
        ).lastrowid
        self.con.commit()
        r2 = self.con.execute("SELECT r.*, rp.github FROM runs r JOIN repos rp ON rp.name=r.repo WHERE r.id=?",
                              (rid2,)).fetchone()
        with mock.patch.object(pr_tracking, "gh_json", return_value=[old_merged]):
            self.assertEqual(pr_tracking.refresh_prs(self.con, r2, "tp/app-1"), 1)
        self.assertEqual(self.con.execute("SELECT state FROM runs WHERE id=?", (rid2,)).fetchone()["state"], "active")

        # Once the run's PR merges and no OPEN PR remains on the branch, the active run finishes and clears mergeable.
        self.con.execute("UPDATE runs SET state='active' WHERE id=?", (self.rid,))
        self.con.execute("DELETE FROM runs WHERE id=?", (rid2,))
        self.con.commit()
        merged_pr = {**open_pr, "state": "MERGED", "mergedAt": "2026-10-02T00:00:00Z",
                     "mergeCommit": {"oid": "d" * 40}, "mergeable": None}
        with mock.patch.object(pr_tracking, "gh_json", return_value=[old_merged, merged_pr]):
            self.assertEqual(pr_tracking.refresh_prs(self.con, r, "tp/app-1"), 2)
        self.assertEqual(pr_tracking.latest_run(self.con, "A")["state"], "finished")
        stored = pr_tracking.run_pr(self.con, self.rid)
        self.assertEqual((stored["state"], stored["merge_sha"], stored["mergeable"]), ("MERGED", "d" * 40, None))

    def test_scan_refreshes_finished_run_open_pr_without_worktree_and_tracks_deploy(self):
        parent = "notion:42562c59-0000-0000-0000-000000000001"
        other_parent = "notion:99999999-0000-0000-0000-000000000099"
        ms_gid = f"ms:{parent}:29_Example_App"
        ms_branch = milestone_state.branch(parent)
        sub_gid = "notion:43262c59-0000-0000-0000-000000000002"
        self.con.execute("UPDATE runs SET state='finished' WHERE id=?", (self.rid,))
        self.con.execute("INSERT INTO repos(name,path,github) VALUES ('29_Example_App',?,'example/example_app')",
                         (self.path,))
        self.con.execute(
            """INSERT INTO tickets(gid,key,name,project_gid,parent_gid,in_milestone,has_tag,assigned,repo_override,ms_done_at)
               VALUES (?,?,?,?,?,0,1,1,'29_Example_App','2026-12-10T00:00:00Z')""",
            (ms_gid, "NT-42562c59…-29_Example_App", "Example App · ms", "notion:proj", parent),
        )
        gone_wt = str((Path(self.path) / "gone-ms-wt").resolve())
        ms_r1 = self.con.execute(
            """INSERT INTO runs(ticket_gid,repo,worktree_path,worktree_name,branch,ws_status,state)
               VALUES (?,'29_Example_App',?,'ms-r1',?,'in-review','finished')""",
            (ms_gid, gone_wt, ms_branch),
        ).lastrowid
        self.con.execute(
            """INSERT INTO prs(url,run_id,ticket_gid,repo,github,number,title,state,base,head_sha,merged_at,prod_at)
               VALUES ('https://github.com/example/example_app/pull/300',?,?,'29_Example_App','example/example_app',
                       300,'round 1','MERGED','staging','1111111111111111111111111111111111111111',
                       '2026-12-01T00:00:00Z','2026-12-01T01:00:00Z')""",
            (ms_r1, ms_gid),
        )
        ms_r2 = self.con.execute(
            """INSERT INTO runs(ticket_gid,repo,worktree_path,worktree_name,branch,ws_status,state)
               VALUES (?,'29_Example_App',?,'ms-r2',?,'in-review','finished')""",
            (ms_gid, gone_wt, ms_branch),
        ).lastrowid
        pr352_url = "https://github.com/example/example_app/pull/352"
        self.con.execute(
            """INSERT INTO prs(url,run_id,ticket_gid,repo,github,number,title,state,base,head_sha)
               VALUES (?,?,?,'29_Example_App','example/example_app',352,'round 2','OPEN','staging',
                       '2222222222222222222222222222222222222222')""",
            (pr352_url, ms_r2, ms_gid),
        )
        # Reparented subtask whose PR already merged into the milestone branch before parent_gid changed.
        self.con.execute(
            """INSERT INTO tickets(gid,key,name,project_gid,parent_gid,in_milestone,has_tag,assigned,repo_override)
               VALUES (?,?,?,?,?,1,1,1,'29_Example_App')""",
            (sub_gid, "NT-43262c59…", "subtask", "notion:proj", other_parent),
        )
        sub_r = self.con.execute(
            """INSERT INTO runs(ticket_gid,repo,worktree_path,worktree_name,branch,ws_status,state)
               VALUES (?,'29_Example_App',?,'sub-1','tp/sub-1','in-review','finished')""",
            (sub_gid, gone_wt),
        ).lastrowid
        self.con.execute(
            """INSERT INTO prs(url,run_id,ticket_gid,repo,github,number,title,state,base,head_sha,merged_at)
               VALUES ('https://github.com/example/example_app/pull/350',?,?,'29_Example_App','example/example_app',
                       350,'subtask','MERGED',?,'3333333333333333333333333333333333333333','2026-12-10T01:00:00Z')""",
            (sub_r, sub_gid, ms_branch),
        )
        # Also cover a finished run whose branch is missing and whose OPEN PR was closed externally (pr view fallback).
        self.con.execute("INSERT INTO tickets(gid,key,name,has_tag,assigned) VALUES ('EXT','APP-9','closed-ext',1,1)")
        ext_r = self.con.execute(
            """INSERT INTO runs(ticket_gid,repo,worktree_path,worktree_name,ws_status,state)
               VALUES ('EXT','app',?,'ext-wt','in-review','finished')""",
            (gone_wt,),
        ).lastrowid
        pr355_url = "https://github.com/example/app/pull/355"
        self.con.execute(
            """INSERT INTO prs(url,run_id,ticket_gid,repo,github,number,title,state,base,head_sha)
               VALUES (?,?,'EXT','app','example/app',355,'closed ext','OPEN','main',
                       '4444444444444444444444444444444444444444')""",
            (pr355_url, ext_r),
        )
        self.con.commit()

        pr352_merged = {
            "number": 352, "url": pr352_url, "state": "MERGED", "isDraft": False,
            "headRefOid": "2222222222222222222222222222222222222222", "title": "round 2",
            "createdAt": "2026-12-10T02:00:00Z", "updatedAt": "2026-12-11T00:00:00Z",
            "baseRefName": "staging", "mergedAt": "2026-12-11T00:00:00Z",
            "mergeCommit": {"oid": "e" * 40}, "mergeable": None,
        }
        pr300_merged = {
            "number": 300, "url": "https://github.com/example/example_app/pull/300", "state": "MERGED", "isDraft": False,
            "headRefOid": "1111111111111111111111111111111111111111", "title": "round 1",
            "createdAt": "2026-12-01T00:00:00Z", "updatedAt": "2026-12-01T01:00:00Z",
            "baseRefName": "staging", "mergedAt": "2026-12-01T00:00:00Z",
            "mergeCommit": {"oid": "f" * 40}, "mergeable": None,
        }
        pr355_closed = {
            "number": 355, "url": pr355_url, "state": "CLOSED", "isDraft": False,
            "headRefOid": "4444444444444444444444444444444444444444", "title": "closed ext",
            "createdAt": "2026-12-10T00:00:00Z", "updatedAt": "2026-12-11T00:00:00Z",
            "baseRefName": "main", "mergedAt": None, "mergeCommit": None, "mergeable": None,
        }

        def fake_gh(args):
            if args[:2] == ["pr", "view"]:
                self.assertEqual(args[2], pr355_url)
                return pr355_closed
            return [pr300_merged, pr352_merged]

        with mock.patch.object(pr_tracking.R, "worktrees", return_value=[]), \
                mock.patch.object(pr_tracking, "gh_json", side_effect=fake_gh), \
                mock.patch.object(pr_tracking, "run", return_value=SimpleNamespace(stdout="")) as git, \
                mock.patch.object(notion_stages, "enqueue"):
            res = pipeline.scan(log=lambda *_: None)

        self.assertEqual(res, {"active_runs": 0, "prs": 3})
        git.assert_not_called()
        self.assertEqual(self.count_events("abandoned"), 0)
        self.assertEqual(self.con.execute("SELECT state FROM runs WHERE id=?", (ms_r2,)).fetchone()["state"], "finished")
        self.assertEqual(self.con.execute("SELECT state FROM runs WHERE id=?", (ext_r,)).fetchone()["state"], "finished")
        stored352 = self.con.execute("SELECT state, merge_sha, merged_at FROM prs WHERE url=?", (pr352_url,)).fetchone()
        self.assertEqual((stored352["state"], stored352["merge_sha"], stored352["merged_at"]),
                         ("MERGED", "e" * 40, "2026-12-11T00:00:00Z"))
        self.assertEqual(self.con.execute("SELECT state FROM prs WHERE url=?", (pr355_url,)).fetchone()["state"], "CLOSED")

        with mock.patch.object(track, "db", return_value=self.con), \
                mock.patch.object(track, "track_config",
                                  return_value={"29_Example_App": {"prod_branch": "main", "release": True}}), \
                mock.patch.object(track, "deployed_sha", return_value=("e" * 40, "release v2")), \
                mock.patch.object(track, "_ancestor", return_value=True), \
                mock.patch.object(notion_stages, "enqueue"):
            shipped = track.track_deploys(log=lambda *_: None)

        self.assertEqual(shipped, 1)
        self.assertIsNotNone(self.con.execute("SELECT prod_at FROM prs WHERE url=?", (pr352_url,)).fetchone()["prod_at"])
        ms_row = self.con.execute("SELECT completed, stage FROM tickets WHERE gid=?", (ms_gid,)).fetchone()
        self.assertEqual((ms_row["completed"], ms_row["stage"]), (1, "done"))
        sub_row = self.con.execute("SELECT completed, stage FROM tickets WHERE gid=?", (sub_gid,)).fetchone()
        self.assertEqual((sub_row["completed"], sub_row["stage"]), (1, "done"))
        sub_pr = self.con.execute("SELECT prod_at FROM prs WHERE ticket_gid=?", (sub_gid,)).fetchone()
        self.assertIsNotNone(sub_pr["prod_at"])

    def test_rework_resolve_conflict_and_unblock_reactivate_finished_run_for_ws_set(self):
        self.con.execute(
            "INSERT INTO prs(url,run_id,ticket_gid,repo,github,number,title,state,base,head_sha,mergeable) "
            "VALUES (?,?,?,?,?,?,?,?,?,?,?)",
            (self.pr["url"], self.rid, "A", "app", "example/app", 7, "task", "OPEN", "main", "a" * 40, "CONFLICTING"),
        )
        self.con.execute("INSERT INTO reviews(pr_url,ticket_gid,head_sha,verdict,summary,body) VALUES (?,?,?,?,?,?)",
                         (self.pr["url"], "A", "a" * 40, "changes", "fix", "please fix"))
        self.con.execute("UPDATE runs SET state='finished', ws_status='in-review' WHERE id=?", (self.rid,))
        self.con.commit()

        def assert_reactivated_and_ws_set(action):
            with mock.patch.object(review, "relaunch", return_value=self.handle):
                self.assertTrue(action())
            r = pr_tracking.latest_run(self.con, "A")
            self.assertEqual((r["state"], r["ws_status"]), ("active", "in-progress"))
            with mock.patch.object(pipeline, "db", return_value=self.con), \
                    mock.patch.object(pr_tracking, "run", return_value=SimpleNamespace(stdout=self.path + "\n")), \
                    mock.patch.object(pr_tracking, "refresh_prs", return_value=1), \
                    mock.patch.object(pr_tracking.wake, "notify"), \
                    mock.patch("builtins.print"):
                pipeline.ws_set("in-review", "PR #7 ready", path=self.path)
            r = pr_tracking.latest_run(self.con, "A")
            self.assertEqual((r["state"], r["ws_status"]), ("active", "in-review"))

        t = self.con.execute("SELECT * FROM tickets WHERE gid='A'").fetchone()
        assert_reactivated_and_ws_set(lambda: review.resolve_conflict(self.con, t, log=lambda *_: None))

        self.con.execute("UPDATE runs SET state='finished' WHERE id=?", (self.rid,))
        self.con.commit()
        assert_reactivated_and_ws_set(lambda: review.rework(self.con, t, log=lambda *_: None))

        self.con.execute(
            "UPDATE runs SET state='finished', ws_status='todo', ws_comment='BLOCKED: need input', block_reason='blocked' WHERE id=?",
            (self.rid,),
        )
        self.con.execute("UPDATE tickets SET stage='blocked', reply='go ahead' WHERE gid='A'")
        self.con.commit()
        t = self.con.execute("SELECT * FROM tickets WHERE gid='A'").fetchone()
        assert_reactivated_and_ws_set(lambda: review.unblock(self.con, t, log=lambda *_: None))

        # agent_exits sees the reactivated run again when ws_status='in-progress'.
        self.con.execute("UPDATE runs SET state='active', ws_status='in-progress' WHERE id=?", (self.rid,))
        self.con.commit()
        with mock.patch.object(pr_tracking.R, "agent_state", return_value=(False, 0)):
            pr_tracking.agent_exits(self.con, run_ids=[self.rid])
        r = pr_tracking.latest_run(self.con, "A")
        self.assertEqual((r["ws_status"], r["ws_comment"]), ("in-review", "PR #7 ready (agent exited)"))

    def test_screenshot_requires_repo_playwright_without_orca_fallback(self):
        tmp_repo = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        tmp_tp_root = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        out = tmp_repo / "shot.png"
        with mock.patch.object(review, "ROOT", tmp_tp_root), self.assertRaises(SystemExit) as ctx:
            review.screenshot("http://127.0.0.1:1", str(out), repo=str(tmp_repo))
        self.assertIn("no Playwright in", str(ctx.exception))
        self.assertNotIn("orca", str(ctx.exception).lower())

    def test_cmd_attach_rejects_non_runner_handle_without_orca_message(self):
        self.con.execute("UPDATE runs SET terminal='legacy-term' WHERE id=?", (self.rid,))
        self.con.commit()
        with mock.patch.object(cli_pipeline, "db", return_value=self.con):
            with self.assertRaises(SystemExit) as ctx:
                cli_pipeline.cmd_attach(SimpleNamespace(ticket="APP-1"))
        self.assertIn("no local runner handle", str(ctx.exception))
        self.assertNotIn("orca", str(ctx.exception).lower())
