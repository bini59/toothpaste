"""The train, dashboard, and production tracking select PRs independently of ticket stage."""
import json
import sqlite3
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from ticket_pilot import asana_write, deploy, release, server, track, wake
from ticket_pilot import config_runtime
from ticket_pilot.storage import config_io
from ticket_pilot.storage import db as storage_db
from ticket_pilot.storage import records
from ticket_pilot.storage import schema


class ReleaseCandidatesTest(unittest.TestCase):
    def setUp(self):
        self.con = sqlite3.connect(":memory:")
        self.con.row_factory = sqlite3.Row
        self.con.executescript(schema.SCHEMA)
        storage_db._migrate(self.con)
        config_io.write_config(self.con, {"settings": {"deploy": {"repos": {
            "api": {"train": True, "modes": ["staging", "promote", "all"],
                    "staging": {"branch": "dev"}, "prod": {"branch": "main"}},
            "store": {"staging": {"branch": "staging"}, "prod": {"branch": "main"}},
            "site": {"prod": {"branch": "main"}},
        }}}})
        self.addCleanup(self.con.close)
        self.addCleanup(config_io.config_cache_clear)
        self.enterContext(mock.patch.object(config_runtime, "_config_con", return_value=self.con))

    def pr(self, number, *, repo="api", base="dev", state="MERGED", stage="staged",
           gid=None, release_id=None, prod_at=None):
        gid = gid or f"T-{number}"
        url = f"https://github.com/o/{repo}/pull/{number}"
        self.con.execute("""INSERT INTO tickets(gid,key,name,stage,assigned,completed) VALUES (?,?,?,?,1,0)
                            ON CONFLICT(gid) DO NOTHING""",
                         (gid, gid, gid, stage))
        self.con.execute("""INSERT INTO prs(url,ticket_gid,repo,github,number,state,base,merged_at,head_sha,merge_sha,release_id,prod_at)
                            VALUES (?,?,?,?,?,?,?,?,?,?,?,?)""",
                         (url, gid, repo, f"o/{repo}", number, state, base, f"2026-11-{number:02d}",
                          f"head{number}", f"merge{number}", release_id, prod_at))
        return url

    def test_same_train_and_deploy_candidates_as_staged_tickets(self):
        milestone = self.pr(2, gid="ms:P1:api")
        regular = self.pr(1)
        manual = self.pr(3, repo="store", base="staging")
        self.pr(4, state="OPEN", stage="reviewed")
        self.pr(5, base="main", stage="merged")
        self.pr(6, base="milestone/P1", stage="milestone")
        self.pr(7, release_id=1, stage="done")
        self.pr(8, prod_at="2026-11-09", stage="done")
        legacy = {}
        for repo in ("api", "store", "site"):
            legacy[repo] = [row[0] for row in self.con.execute(
                """SELECT p.url FROM prs p JOIN tickets t ON t.gid=p.ticket_gid
                   WHERE t.stage='staged' AND p.repo=? ORDER BY p.merged_at""", (repo,))]
            self.assertEqual([p["url"] for p in deploy.staged_prs(self.con, repo)], legacy[repo])
        self.assertEqual(release.staged_pr_urls(self.con), {"api": legacy["api"]})
        self.assertEqual(legacy, {"api": [regular, milestone], "store": [manual], "site": []})

    def test_candidates_use_pr_fields_even_when_ticket_stage_disagrees(self):
        regular = self.pr(1, stage="done")
        milestone = self.pr(2, gid="ms:P1:api", stage="collecting")
        self.pr(3, state="OPEN")
        self.pr(4, base="staging")
        self.pr(5, release_id=10)
        self.pr(6, prod_at="2026-11-07")
        self.pr(7, repo="site", base="main")
        manual = self.pr(8, repo="store", base="staging", stage="merged")
        self.assertEqual(release.staged_pr_urls(self.con), {"api": [regular, milestone]})
        self.assertEqual([p["url"] for p in deploy.staged_prs(self.con, "api")], [regular, milestone])
        self.assertEqual(server._state(self.con)["staged_pr_urls"], {"api": [regular, milestone], "store": [manual]})

    def test_state_includes_every_staging_pr_and_its_ticket(self):
        first = self.pr(1)
        second = self.pr(9, gid="T-1")
        self.pr(10, gid="T-1", state="OPEN")
        self.con.execute("UPDATE tickets SET stage='done', completed=1, assigned=0 WHERE gid='T-1'")
        state = server._state(self.con)
        self.assertEqual(state["staged_pr_urls"], {"api": [first, second]})
        self.assertEqual([t["gid"] for t in state["tickets"]], ["T-1"])

    def test_state_keeps_only_review_fields_needed_by_the_board_deploy_and_office(self):
        url = self.pr(1, state="OPEN", stage="reviewed")
        unreviewed = self.pr(2, state="OPEN")
        self.con.executemany("""INSERT INTO reviews(pr_url,head_sha,verdict,source,created_at,summary,body,rework_at)
                                VALUES (?,?,?,?,?,?,'full review body',?)""", [
            (url, "head1", "blocked", None, "2026-11-20", "Earlier AI", None),
            (url, "head1", "approve", None, "2026-11-20", "Current AI", None),
            (url, "head1", "changes", "check", "2026-11-21", "Check failed", "2026-11-21"),
            (url, "old", "changes", None, "2026-11-22", "Earlier head", "2026-11-22"),
            (url, "old", "blocked", None, "2026-11-22", "Latest by timestamp and ID", None),
            (url, "old", "approve", None, "2026-11-19", "Late import", None),
            (unreviewed, "old", "approve", None, "2026-11-19", "Stale approval", None),
        ])

        state = server._state(self.con)
        self.assertNotIn("reviews", state)
        self.assertNotIn("events", state)
        self.assertNotIn("full review body", json.dumps(state))
        prs = {p["url"]: p for p in state["prs"]}
        pr = prs[url]
        self.assertEqual((pr["head_ai_verdict"], pr["head_verdict"]), ("approve", "changes"))
        self.assertEqual((pr["latest_review_summary"], pr["rework_count"]), ("Latest by timestamp and ID", 2))
        self.assertIsNone(prs[unreviewed]["head_ai_verdict"])
        self.assertIsNone(prs[unreviewed]["head_verdict"])

    def test_promote_records_selected_older_pr_when_latest_run_has_an_open_pr(self):
        first = self.pr(1, stage="reviewed")
        second = self.pr(9, gid="T-1")
        latest = self.pr(10, gid="T-1", state="OPEN")
        for url in (first, second, latest):
            run_id = self.con.execute("INSERT INTO runs(ticket_gid,repo,state) VALUES ('T-1','api','active')").lastrowid
            self.con.execute("UPDATE prs SET run_id=? WHERE url=?", (run_id, url))
        self.assertEqual([p["url"] for p in deploy.staged_prs(self.con, "api")], [first, second])
        with mock.patch.object(deploy, "db", return_value=self.con):
            with self.assertRaisesRegex(SystemExit, "머지된 PR이 아니에요"):
                deploy.request_deploy("promote", ticket="T-1")
            rel_id = deploy.request_deploy("promote", ticket="T-1", pr_url=first)
            with self.assertRaisesRegex(SystemExit, "이미 배포 중"):
                deploy.request_deploy("promote", ticket="T-1", pr_url=second)
        row = self.con.execute("SELECT * FROM releases WHERE id=?", (rel_id,)).fetchone()
        self.assertEqual((row["repo"], row["status"], row["mode"], row["ticket_gid"]), ("api", "requested", "promote", "T-1"))
        [pr] = json.loads(row["prs_json"])
        self.assertEqual((pr["url"], pr["head_sha"], pr["merge_sha"]), (first, "head1", "merge1"))

    def test_promote_rejects_prs_outside_the_tickets_staging_candidates(self):
        staged = self.pr(1)
        other_ticket = self.pr(2)
        open_pr = self.pr(3, gid="T-1", state="OPEN")
        other_base = self.pr(4, gid="T-1", base="main")
        released = self.pr(5, gid="T-1", release_id=1)
        live = self.pr(6, gid="T-1", prod_at="2026-11-08")
        for url, repo, message in (
            (other_ticket, None, "지정한 PR을 찾을 수 없어요"),
            (staged, "store", "지정한 PR이 이 레포에 없어요"),
            (open_pr, None, "머지된 PR이 아니에요"),
            (other_base, None, "머지된 PR이 아니에요"),
            (released, None, "이미 프로덕션에 반영됐어요"),
            (live, None, "이미 프로덕션에 반영됐어요"),
        ):
            with self.subTest(url=url, repo=repo), mock.patch.object(deploy, "db", return_value=self.con):
                with self.assertRaisesRegex(SystemExit, message):
                    deploy.request_deploy("promote", ticket="T-1", repo=repo, pr_url=url)
        self.assertEqual(self.con.execute("SELECT COUNT(*) FROM releases").fetchone()[0], 0)

    def test_train_skips_repo_when_only_milestones_awaiting_another_round_remain(self):
        milestone = self.pr(1, gid="ms:P1:api")
        self.con.execute("UPDATE tickets SET parent_gid='P1' WHERE gid='ms:P1:api'")
        self.con.execute("""INSERT INTO tickets(gid,parent_gid,has_tag,assigned,completed,stage)
                            VALUES ('child','P1',1,1,0,'queued')""")
        run = self.con.execute("INSERT INTO runs(ticket_gid,repo,state) VALUES ('ms:P1:api','api','active')").lastrowid
        self.con.execute("UPDATE prs SET run_id=? WHERE url=?", (run, milestone))
        regular = self.pr(2, repo="store", base="staging")
        self.assertEqual(release.staged_pr_urls(self.con), {"api": [milestone]})
        state = server._state(self.con)
        self.assertTrue(next(p for p in state["prs"] if p["url"] == milestone)["awaiting_milestone_round"])
        target, error = deploy.deploy_target(self.con, "promote", ticket="ms:P1:api", pr_url=milestone)
        self.assertIsNone(target)
        self.assertIn("다음 마일스톤 PR", error)
        with mock.patch.object(release, "db", return_value=self.con), \
                mock.patch.object(release, "train_repos", return_value=["api", "store"]), \
                mock.patch.object(release, "_start", return_value="started"):
            self.assertEqual(release.release_tick(force=True), "started")
        row, = self.con.execute("SELECT repo, prs_json FROM releases").fetchall()
        self.assertEqual((row["repo"], [p["url"] for p in json.loads(row["prs_json"])]), ("store", [regular]))

    def test_track_checks_merged_prs_outside_merged_or_staged_ticket_stages(self):
        waiting = self.pr(1, base="main", stage="collecting")
        self.pr(2, state="OPEN")
        self.pr(3, release_id=10)
        self.pr(4, prod_at="2026-11-07")
        active = self.pr(5)
        self.con.execute("INSERT INTO releases(repo, status, prs_json) VALUES ('api','deploying',?)",
                         (json.dumps([{"url": active}]),))
        self.pr(6, base="milestone/P1")
        with mock.patch.object(track, "db", return_value=self.con), \
                mock.patch.object(track, "track_config", return_value={"api": {"workflow": "deploy.yml"}}), \
                mock.patch.object(track, "deployed_sha", return_value=("live", "job")), \
                mock.patch.object(track, "_ancestor", return_value=True) as ancestor, \
                mock.patch.object(track, "complete_asana") as complete:
            self.assertEqual(track.track_deploys(log=lambda _: None), 1)
        ancestor.assert_called_once_with("o/api", "merge1", "live")
        complete.assert_called_once_with(self.con, "T-1", pr_url=waiting)
        self.assertTrue(self.con.execute("SELECT prod_at FROM prs WHERE url=?", (waiting,)).fetchone()[0])

    def test_verified_older_pr_preserves_newer_ticket_work(self):
        url = self.pr(1)
        self.con.execute("INSERT INTO runs(ticket_gid,repo,state) VALUES ('T-1','api','active')")
        with mock.patch.object(asana_write, "asana") as asana:
            self.assertIsNone(release.complete_asana(self.con, "T-1", pr_url=url))
        asana.assert_not_called()
        self.assertFalse(self.con.execute("SELECT completed FROM tickets WHERE gid='T-1'").fetchone()[0])

    def test_process_approvals_adaptive_wake_on_unknown_mergeable_and_idle_guard(self):
        tmp = Path(self.enterContext(tempfile.TemporaryDirectory()))
        db_path = tmp / "tp.db"
        fcon = sqlite3.connect(db_path)
        fcon.row_factory = sqlite3.Row
        fcon.executescript(schema.SCHEMA)
        storage_db._migrate(fcon)
        config_io.write_config(fcon, {"settings": {"deploy": {"repos": {
            "api": {"train": True, "modes": ["staging"], "staging": {"branch": "dev"}, "prod": {"branch": "main"}},
        }}}})
        self.addCleanup(fcon.close)

        # Idle: 0 pending approvals makes 0 GitHub calls and schedules nothing.
        with mock.patch.object(release, "db", lambda: fcon), \
                mock.patch.object(release, "gh_json") as gh, \
                mock.patch.object(wake, "notify") as notify:
            self.assertEqual(release.process_approvals(log=lambda *_: None), 0)
        gh.assert_not_called()
        notify.assert_not_called()

        fcon.execute("INSERT INTO tickets(gid,key,name,stage,assigned,completed,approve_requested_at) "
                     "VALUES ('T-1','T-1','t','approving',1,0,'2099-01-01T00:00:00+00:00')")
        rid = fcon.execute("INSERT INTO runs(ticket_gid,repo,state) VALUES ('T-1','api','active')").lastrowid
        url = "https://github.com/o/api/pull/1"
        fcon.execute("""INSERT INTO prs(url,run_id,ticket_gid,repo,github,number,state,base,head_sha,mergeable)
                        VALUES (?,?,'T-1','api','o/api',1,'OPEN','dev','head1','MERGEABLE')""", (url, rid))
        fcon.execute("INSERT INTO reviews(pr_url,ticket_gid,head_sha,verdict) VALUES (?,'T-1','head1','approve')", (url,))
        fcon.commit()

        unknown = {"state": "OPEN", "isDraft": False, "headRefOid": "head1", "baseRefName": "dev", "mergeable": "UNKNOWN"}
        mergeable = {**unknown, "mergeable": "MERGEABLE"}
        merged = {"state": "MERGED", "mergedAt": "2026-11-01T00:00:00Z", "mergeCommit": {"oid": "m1"}, "baseRefName": "dev"}
        with mock.patch.object(release, "db", lambda: fcon), \
                mock.patch.object(config_runtime, "_config_con", return_value=fcon), \
                mock.patch.object(release, "gh_json", side_effect=[unknown, unknown, mergeable, merged]), \
                mock.patch.object(release, "_gh"), \
                mock.patch.object(wake, "notify", wraps=wake.notify) as notify:
            config_io.config_cache_clear()
            self.assertEqual(release.process_approvals(log=lambda *_: None), 0)
            self.assertAlmostEqual(notify.call_args.kwargs["delay_s"], 3.0)
            self.assertEqual(release.process_approvals(log=lambda *_: None), 0)
            self.assertAlmostEqual(notify.call_args.kwargs["delay_s"], 5.0)
            wake.consume(base=db_path, include_delayed=True)

            notify.reset_mock()
            self.assertEqual(release.process_approvals(log=lambda *_: None), 1)
            notify.assert_not_called()
            self.assertNotIn("approvals", records.meta_get(fcon, wake.ADAPTIVE_POLL_META_KEY))

    def test_release_tick_schedules_adaptive_wake_while_deploying_and_clears_when_done(self):
        tmp = Path(self.enterContext(tempfile.TemporaryDirectory()))
        db_path = tmp / "tp.db"
        fcon = sqlite3.connect(db_path)
        fcon.row_factory = sqlite3.Row
        fcon.executescript(schema.SCHEMA)
        storage_db._migrate(fcon)
        self.addCleanup(fcon.close)

        rid = fcon.execute("INSERT INTO releases(day,repo,status,merge_sha) VALUES ('2026-10-23','api','deploying','sha1')").lastrowid
        fcon.commit()
        with mock.patch.object(release, "db", lambda: fcon), \
                mock.patch.object(release, "_today", lambda: "2026-10-23"), \
                mock.patch.object(release, "verify_deploy", return_value="waiting for deploy workflow"), \
                mock.patch.object(wake, "notify", wraps=wake.notify) as notify:
            self.assertEqual(release.release_tick(), "waiting for deploy workflow")
            self.assertAlmostEqual(notify.call_args.kwargs["delay_s"], 3.0)
            self.assertEqual(release.release_tick(), "waiting for deploy workflow")
            self.assertAlmostEqual(notify.call_args.kwargs["delay_s"], 5.0)
            wake.consume(base=db_path, include_delayed=True)

            notify.reset_mock()
            fcon.execute("UPDATE releases SET status='done' WHERE id=?", (rid,))
            fcon.commit()
            self.assertEqual(release.release_tick(), "done for today")
            notify.assert_not_called()
            self.assertNotIn("release_train", records.meta_get(fcon, wake.ADAPTIVE_POLL_META_KEY))
