"""A dead pending train row (past day, or today's train stopped) must not block dashboard deploys of the same repo;
waiting train rows can be cancelled. Run: python3 -m unittest discover tests"""
import sqlite3
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from ticket_pilot import deploy as D, release as R, wake
from ticket_pilot.storage import db as storage_db
from ticket_pilot.storage import records
from ticket_pilot.storage import schema


class BusyReleaseTest(unittest.TestCase):
    def setUp(self):
        self.con = sqlite3.connect(":memory:")
        self.con.row_factory = sqlite3.Row
        self.con.executescript(schema.SCHEMA)
        storage_db._migrate(self.con)
        self.p = [mock.patch.object(D, "db", lambda: self.con), mock.patch.object(D, "_today", lambda: "2026-10-23"),
                  mock.patch.object(R, "_today", lambda: "2026-10-23"), mock.patch.object(D, "restage")]
        for x in self.p:
            x.start()

    def tearDown(self):
        for x in self.p:
            x.stop()

    def rel(self, day, repo, status, mode=None):
        return self.con.execute("INSERT INTO releases(day,repo,status,mode) VALUES (?,?,?,?)",
                                (day, repo, status, mode)).lastrowid

    def status(self, rid):
        return self.con.execute("SELECT status FROM releases WHERE id=?", (rid,)).fetchone()["status"]

    def test_past_day_pending_does_not_block_and_expires(self):
        old = self.rel("2026-10-22", "Site", "pending")
        dep = self.rel("2026-10-23", "Site", "requested", "direct")
        self.assertIsNone(D.busy_release(self.con, "Site", dep))
        self.assertEqual(R.expire_stale_train(self.con), 1)
        self.assertEqual(self.status(old), "cancelled")

    def test_stopped_day_pending_does_not_block(self):
        self.rel("2026-10-23", "Api", "aborted")
        self.rel("2026-10-23", "Site", "pending")
        dep = self.rel("2026-10-23", "Site", "requested", "direct")
        self.assertIsNone(D.busy_release(self.con, "Site", dep))

    def test_live_today_pending_blocks(self):
        train = self.rel("2026-10-23", "Site", "pending")
        dep = self.rel("2026-10-23", "Site", "requested", "direct")
        self.assertEqual(D.busy_release(self.con, "Site", dep)["id"], train)

    def test_cancel_pending_train_row(self):
        train = self.rel("2026-10-23", "Site", "pending")
        D.cancel_deploy(train)
        self.assertEqual(self.status(train), "cancelled")
        running = self.rel("2026-10-23", "Site", "deploying")
        with self.assertRaises(SystemExit):
            D.cancel_deploy(running)

    def test_merge_yields_without_sleeping_and_rereads_after_cli_merge(self):
        self.assertEqual(D.POLL_S, 0)
        rel_id = self.rel("2026-10-23", "Site", "running", "direct")
        rel = self.con.execute("SELECT * FROM releases WHERE id=?", (rel_id,)).fetchone()
        rr = {"prod": {"branch": "main"}, "via": None}
        st = {"phase": "merge", "pr": "https://github.com/o/r/pull/1", "into": "main",
              "method": "merge", "since": "2099-01-01T00:00:00+00:00"}

        pending_info = {"state": "OPEN", "isDraft": False, "mergeable": "UNKNOWN",
                        "statusCheckRollup": [], "baseRefName": "main", "number": 1,
                        "headRefName": "feat", "isCrossRepository": False}
        with mock.patch.object(D, "gh_json", return_value=pending_info), \
                mock.patch.object(D.time, "sleep") as sleep:
            self.assertEqual(D._merge(self.con, rel, rr, st, lambda *_: None), "waiting for checks")
        sleep.assert_not_called()

        # When CLI pr merge runs, _merge re-reads state == MERGED in the same step without sleeping.
        mergeable_info = {**pending_info, "mergeable": "MERGEABLE"}
        merged_info = {**mergeable_info, "state": "MERGED", "mergeCommit": {"oid": "abc1234"}}
        with mock.patch.object(D, "gh_json", side_effect=[mergeable_info, merged_info]), \
                mock.patch.object(D, "merge_deployment_pr", return_value=None), \
                mock.patch.object(D, "_gh") as gh, \
                mock.patch.object(D, "verify_deploy", return_value="done") as verify, \
                mock.patch.object(D.time, "sleep") as sleep:
            self.assertEqual(D._merge(self.con, rel, rr, st, lambda *_: None), "done")
        gh.assert_called_once_with(["pr", "merge", st["pr"], "--merge"])
        verify.assert_called_once()
        sleep.assert_not_called()

    def test_deploy_tick_schedules_adaptive_wake_and_clears_when_idle(self):
        tmp = Path(self.enterContext(tempfile.TemporaryDirectory()))
        db_path = tmp / "tp.db"
        fcon = sqlite3.connect(db_path)
        fcon.row_factory = sqlite3.Row
        fcon.executescript(schema.SCHEMA)
        storage_db._migrate(fcon)
        self.addCleanup(fcon.close)

        rid = fcon.execute("INSERT INTO releases(day,repo,status,mode,step) VALUES ('2026-10-23','Site','deploying','direct','확인 중')").lastrowid
        fcon.commit()
        with mock.patch.object(D, "db", lambda: fcon), \
                mock.patch.object(D, "_claim", return_value=True), \
                mock.patch.object(D, "_step", return_value="waiting"), \
                mock.patch.object(wake, "notify", wraps=wake.notify) as notify:
            D.deploy_tick(log=lambda *_: None)
            self.assertAlmostEqual(notify.call_args.kwargs["delay_s"], 3.0)
            D.deploy_tick(log=lambda *_: None)
            self.assertAlmostEqual(notify.call_args.kwargs["delay_s"], 5.0)
            D.deploy_tick(log=lambda *_: None)
            self.assertAlmostEqual(notify.call_args.kwargs["delay_s"], 10.0)
            D.deploy_tick(log=lambda *_: None)
            self.assertAlmostEqual(notify.call_args.kwargs["delay_s"], 15.0)

            # Step change resets backoff to 3s.
            fcon.execute("UPDATE releases SET step='ECS 대기' WHERE id=?", (rid,))
            fcon.commit()
            D.deploy_tick(log=lambda *_: None)
            self.assertAlmostEqual(notify.call_args.kwargs["delay_s"], 3.0)
            wake.consume(base=db_path, include_delayed=True)

            # Once done, adaptive state is cleared and no wake is scheduled.
            notify.reset_mock()
            fcon.execute("UPDATE releases SET status='done' WHERE id=?", (rid,))
            fcon.commit()
            D.deploy_tick(log=lambda *_: None)
            notify.assert_not_called()
            self.assertNotIn("deploy", records.meta_get(fcon, wake.ADAPTIVE_POLL_META_KEY))


if __name__ == "__main__":
    unittest.main()
