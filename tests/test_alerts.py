"""수신함 granular kinds, priorities, migration backfill, and push threshold (TP-138, TOOTHPASTE-285)."""
import json
import sqlite3
import unittest
from types import SimpleNamespace
from unittest import mock

from ticket_pilot.storage import db as storage_db
from ticket_pilot.storage import schema
from ticket_pilot import notifications as N
from ticket_pilot import pipeline as P
from ticket_pilot import pr_tracking as PT
from ticket_pilot import release as R
from ticket_pilot import track as T


class AlertTest(unittest.TestCase):
    def setUp(self):
        self.con = sqlite3.connect(":memory:")
        self.con.row_factory = sqlite3.Row
        self.con.executescript(schema.SCHEMA)
        storage_db._migrate(self.con)
        self.con.execute("INSERT INTO tickets(gid,key,name,has_tag,assigned,repo_override) VALUES ('A','TP-1','t',1,1,'r')")
        self.con.execute("INSERT INTO runs(ticket_gid,repo,worktree_path,ws_status,state,terminal) "
                         "VALUES ('A','r','/tmp','in-progress','active','1 /tmp/x.log')")
        for x in (mock.patch.object(P, "db", lambda: self.con), mock.patch.object(PT, "db", lambda: self.con),
                  mock.patch.object(N, "db", lambda: self.con), mock.patch.object(N, "project_layout", return_value=[])):
            x.start()
            self.addCleanup(x.stop)

    def alerts(self, kind):
        return self.con.execute("SELECT * FROM notifications WHERE kind=? AND read_at IS NULL", (kind,)).fetchall()

    def release(self, mode=None):
        rid = self.con.execute("INSERT INTO releases(day,repo,status,mode,prs_json) VALUES ('d','r','deploying',?,?)",
                               (mode, json.dumps([{"key": "TP-1"}, {"key": "TP-2"}]))).lastrowid
        return self.con.execute("SELECT * FROM releases WHERE id=?", (rid,)).fetchone()

    def test_deploy_done_once(self):
        rel = self.release()
        R._finish(self.con, rel, "done", None)
        R._finish(self.con, rel, "failed", "late error")  # a later step failing on a finished release: no second alert
        [a] = self.alerts("deploy_done")
        self.assertEqual((a["title"], a["href"], a["priority"]), ("r 프로덕션 배포 완료: TP-1, TP-2", "#release", "info"))
        self.assertEqual(self.alerts("deploy_failed"), [])

    def test_deploy_failed_and_preview(self):
        R._finish(self.con, self.release(), "failed", "스모크 체크 실패: x 500")
        R._finish(self.con, self.release("preview"), "done", "label")
        R._finish(self.con, self.release(), "aborted", "no diff")  # not a deploy that ran
        [failed] = self.alerts("deploy_failed")
        [preview] = self.alerts("deploy_done")
        self.assertEqual((failed["title"], failed["priority"]), ("r 프로덕션 배포 실패: 스모크 체크 실패: x 500", "urgent"))
        self.assertEqual((preview["title"], preview["priority"]), ("r 프리뷰 배포 완료: TP-1, TP-2", "info"))

    def test_ws_set_blocked_then_reply_reads_it(self):
        with mock.patch.object(PT, "run", return_value=SimpleNamespace(stdout="/tmp\n")), \
             mock.patch.object(PT, "refresh_prs"):
            P.ws_set("todo", "BLOCKED: which table?\nmore detail")
            P.ws_set("todo", "BLOCKED: still which table?")  # a newer question replaces the older alert
        [a] = self.alerts("blocked")
        self.assertEqual((a["title"], a["ticket_gid"], a["href"], a["priority"]),
                         ("TP-1 답변 필요: still which table?", "A", "#board", "urgent"))
        with mock.patch.object(N, "project_layout", side_effect=ValueError("bad settings")), \
             mock.patch.object(PT, "run", return_value=SimpleNamespace(stdout="/tmp\n")), mock.patch.object(PT, "refresh_prs"):
            P.ws_set("todo", "BLOCKED: third")  # the status is saved and the alert still made
        [a] = self.alerts("blocked")
        self.assertEqual(a["title"], "TP-1 답변 필요: third")
        self.con.execute("UPDATE tickets SET stage='blocked'")
        P.request_reply("A", "the users table")
        self.assertEqual(self.alerts("blocked"), [])

    def test_ws_set_in_review_reads_it(self):
        with mock.patch.object(PT, "run", return_value=SimpleNamespace(stdout="/tmp\n")), mock.patch.object(PT, "refresh_prs"):
            P.ws_set("todo", "BLOCKED: q")
            P.ws_set("in-review", "PR #1 ready")
        self.assertEqual(self.alerts("blocked"), [])

    def test_agent_exit_without_ready(self):
        with mock.patch.object(P.R, "is_handle", return_value=True), \
             mock.patch.object(P.R, "agent_state", return_value=(False, 1)), \
             mock.patch.object(P.R, "last_message", return_value="need a key"), \
             mock.patch.object(PT, "settings", return_value={}):
            PT.agent_exits(self.con)
        [a] = self.alerts("blocked")
        self.assertEqual((a["title"], a["priority"]), ("TP-1 답변 필요: need a key", "urgent"))

    def test_granular_kinds_and_track_deploy_done(self):
        expected = {
            "blocked": "urgent",
            "deploy_failed": "urgent",
            "update_failed": "urgent",
            "routine_failed": "urgent",
            "ms_ready": "action",
            "review_approved": "action",
            "gardener_proposal": "action",
            "agent_stalled": "action",
            "deploy_done": "info",
            "ms_status_skipped": "info",
            "review_changes": "info",
            "gardener_ticket": "info",
            "routine_done": "info",
            "update_skipped": "info",
        }
        for kind, pri in expected.items():
            nid = N.add(self.con, kind, f"title-{kind}", "body", "#board")
            row = self.con.execute("SELECT kind, priority FROM notifications WHERE id=?", (nid,)).fetchone()
            self.assertEqual((row["kind"], row["priority"]), (kind, pri))
        with self.assertRaises(ValueError):
            N.add(self.con, "deploy_done", "bad", "body", "#board", priority="critical")
        self.assertEqual(N.infer_priority("review_changes", "TP-1 PR #1 AI 리뷰: 막힘"), "urgent")

        # track.py emits deploy_done (info) when a PR merged elsewhere goes live
        self.con.execute(
            "INSERT INTO prs(url, ticket_gid, repo, github, number, state, base, merge_sha, head_sha) "
            "VALUES ('https://github.com/o/r/pull/9', 'A', 'r', 'o/r', 9, 'MERGED', 'main', 'msha', 'hsha')"
        )
        with mock.patch.object(T, "db", lambda: self.con), \
                mock.patch.object(T, "track_config", return_value={"r": {"prod_branch": "main"}}), \
                mock.patch.object(T, "deployed_sha", return_value=("prodsha", "branch main")), \
                mock.patch.object(T, "_ancestor", return_value=True), \
                mock.patch.object(T, "complete_asana", return_value=None), \
                mock.patch.object(T, "restage"):
            self.assertEqual(T.track_deploys(log=lambda *_: None), 1)
        tracked = [a for a in self.alerts("deploy_done") if a["ticket_gid"] == "A"]
        self.assertEqual(len(tracked), 1)
        self.assertEqual((tracked[0]["priority"], tracked[0]["title"]), ("info", "TP-1 프로덕션 반영"))

    def test_migration_backfill_and_legacy_fallback(self):
        con = sqlite3.connect(":memory:")
        con.row_factory = sqlite3.Row
        con.executescript(schema.SCHEMA)
        storage_db._migrate(con)
        # Simulate an older DB before notifications.priority existed
        con.execute("ALTER TABLE notifications DROP COLUMN priority")
        legacy_rows = [
            ("blocked", "TP-1 답변 필요: q"),
            ("ms_ready", "MS: 마일스톤 작업 완료 처리 필요"),
            ("deploy", "r 프로덕션 배포 실패: err"),
            ("deploy", "r 프로덕션 배포 완료: TP-1"),
            ("review", "TP-1 PR #1 AI 리뷰: 승인"),
            ("review", "TP-1 PR #2 AI 리뷰: 수정 요청"),
            ("review", "TP-1 PR #3 AI 리뷰: 막힘"),
            ("routine", "[자동화] 점검 완료"),
            ("routine", "[자동화 실패] 점검"),
            ("routine", "[자동화 시간 초과] 점검"),
            ("gardener", "[정원사] app: 승인 대기 제안 2건 등록"),
            ("gardener", "[정원사] app: 티켓 1건 발행 (APP-1)"),
        ]
        for k, t in legacy_rows:
            con.execute("INSERT INTO notifications(ts,kind,title,body,href) VALUES('2026-10-21T00:00:00Z',?,?,?,?)",
                        (k, t, "", "#board"))
        storage_db._migrate(con)
        got = [(r["kind"], r["title"], r["priority"])
               for r in con.execute("SELECT kind, title, priority FROM notifications ORDER BY id")]
        self.assertEqual(got, [
            ("blocked", "TP-1 답변 필요: q", "urgent"),
            ("ms_ready", "MS: 마일스톤 작업 완료 처리 필요", "action"),
            ("deploy", "r 프로덕션 배포 실패: err", "urgent"),
            ("deploy", "r 프로덕션 배포 완료: TP-1", "info"),
            ("review", "TP-1 PR #1 AI 리뷰: 승인", "action"),
            ("review", "TP-1 PR #2 AI 리뷰: 수정 요청", "info"),
            ("review", "TP-1 PR #3 AI 리뷰: 막힘", "urgent"),
            ("routine", "[자동화] 점검 완료", "info"),
            ("routine", "[자동화 실패] 점검", "urgent"),
            ("routine", "[자동화 시간 초과] 점검", "urgent"),
            ("gardener", "[정원사] app: 승인 대기 제안 2건 등록", "action"),
            ("gardener", "[정원사] app: 티켓 1건 발행 (APP-1)", "info"),
        ])

    def test_summary_selective_read_all_and_push_threshold(self):
        # Include both new rows and an unbackfilled NULL-priority legacy row
        id_urg = N.add(self.con, "deploy_failed", "배포 실패", "err", "#release")
        id_act = N.add(self.con, "ms_ready", "마일스톤", "done", "#milestones/P1")
        id_inf = N.add(self.con, "deploy_done", "배포 완료", "ok", "#release")
        id_leg_inf = self.con.execute(
            "INSERT INTO notifications(ts,kind,priority,title,body,href) VALUES('2026-10-21T00:00:00Z','routine',NULL,'[자동화] 완료','','')"
        ).lastrowid
        self.assertEqual(N.unread_summary(self.con), {"total": 4, "urgent": 1, "action": 1, "info": 2, "actionable": 2})

        unread_items = N.unread()
        self.assertEqual({a["id"]: a["priority"] for a in unread_items},
                         {id_urg: "urgent", id_act: "action", id_inf: "info", id_leg_inf: "info"})

        # Reading only info up to id_inf leaves the newer legacy info row and urgent/action rows unread
        marked = N.read_all(id_inf, priority="info")
        self.assertEqual(marked, 1)
        self.assertEqual({a["id"] for a in N.unread()}, {id_urg, id_act, id_leg_inf})

        # Reading remaining info without upto clears id_leg_inf while keeping urgent & action
        self.assertEqual(N.read_all(priority="info"), 1)
        self.assertEqual({a["id"] for a in N.unread()}, {id_urg, id_act})
        self.assertEqual(N.unread_summary(self.con), {"total": 2, "urgent": 1, "action": 1, "info": 0, "actionable": 2})

        with mock.patch.object(N, "settings", return_value={"notifications": {"push_min_priority": "action"}}):
            self.assertEqual(N.push_min_priority(), "action")
            self.assertTrue(N.meets_priority("urgent"))
            self.assertTrue(N.meets_priority("action"))
            self.assertFalse(N.meets_priority("info"))
        with mock.patch.object(N, "settings", return_value={"notifications": {"push_min_priority": "urgent"}}):
            self.assertTrue(N.meets_priority("urgent"))
            self.assertFalse(N.meets_priority("action"))
            self.assertFalse(N.meets_priority("info"))
        with mock.patch.object(N, "settings", return_value={"notifications": {"push_min_priority": "info"}}):
            self.assertTrue(N.meets_priority("info"))


if __name__ == "__main__":
    unittest.main()
