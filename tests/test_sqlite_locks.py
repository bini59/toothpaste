"""Regression tests for SQLite write-lock release before external I/O and 502/503 resilience."""
import http.client
import json
import os
import sqlite3
import tempfile
import threading
import time
import unittest
from contextlib import closing
from datetime import datetime, timedelta, timezone
from http.server import ThreadingHTTPServer
from pathlib import Path
from types import SimpleNamespace
from unittest import mock

import _fast_db
from ticket_pilot import asana_write, config as G
from ticket_pilot import deploy, diffs, lan as L, milestone as M, milestone_state, pipeline, pr_tracking, release, server, track, usage
from ticket_pilot import runtime
from ticket_pilot.storage import config_io
from ticket_pilot.storage import db as storage_db
from ticket_pilot.storage import records
from ticket_pilot.http_api import stream, tickets as http_tickets
from ticket_pilot.storage import connection


def _ago(**kw):
    return (datetime.now(timezone.utc) - timedelta(**kw)).isoformat(timespec="seconds")


class SqliteExternalIoLockTest(unittest.TestCase):
    def setUp(self):
        self.addCleanup(mock.patch.stopall)
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.tmp = Path(tmp.name).resolve()
        self.db_path = _fast_db.seed_empty_db(self.tmp / "tp.db")
        mock.patch.dict(os.environ, {"TP_MODE": "host", "TP_ORG": "", "TP_ADMINS": "", "TP_PUBLIC_URL": ""}).start()
        mock.patch.object(runtime, "DB_PATH", self.db_path).start()
        mock.patch.object(connection, "_main_connections", {}).start()
        mock.patch.object(G, "backup_dir", lambda: self.tmp / "backups").start()
        config_io.config_cache_clear()
        self.addCleanup(config_io.config_cache_clear)
        self.con = storage_db.db()
        self.addCleanup(connection.close_db, self.con)

    def assert_db_writable_from_other_connection(self, marker: str):
        self.assertFalse(self.con.in_transaction, f"connection still has uncommitted transaction during {marker}")
        with closing(sqlite3.connect(self.db_path, timeout=0.2)) as other:
            other.execute("BEGIN IMMEDIATE")
            other.execute("INSERT INTO events(ts, kind, message) VALUES (?, 'lock_probe', ?)", (records.now(), marker))
            other.commit()

    def test_deploy_merge_commits_before_verify_deploy(self):
        self.con.execute("INSERT INTO repos(name, github) VALUES ('app', 'o/app')")
        rid = self.con.execute(
            "INSERT INTO releases(day, repo, github, status, mode, prs_json) VALUES ('2026-12-09', 'app', 'o/app', 'running', 'direct', '[]')"
        ).lastrowid
        self.con.commit()
        rel = self.con.execute("SELECT * FROM releases WHERE id=?", (rid,)).fetchone()
        rr = {"prod": {"branch": "main"}, "via": None}
        st = {"phase": "merge", "pr": "https://github.com/o/app/pull/1", "into": "main",
              "method": "merge", "since": "2099-01-01T00:00:00+00:00"}
        merged_info = {"state": "MERGED", "baseRefName": "main", "headRefName": "feat",
                       "isCrossRepository": False, "number": 1, "mergeCommit": {"oid": "abc1234"},
                       "isDraft": False, "mergeable": "MERGEABLE", "statusCheckRollup": []}

        checked = []

        def fake_verify(con, row, log):
            self.assert_db_writable_from_other_connection("verify_deploy")
            checked.append(row["id"])
            return "deploying"

        with mock.patch.object(deploy, "gh_json", return_value=merged_info), \
                mock.patch.object(deploy, "verify_deploy", side_effect=fake_verify):
            res = deploy._merge(self.con, rel, rr, st, lambda *_: None)
        self.assertEqual(res, "deploying")
        self.assertEqual(checked, [rid])

    def test_release_finalize_and_milestone_complete_commit_before_external_calls(self):
        self.con.execute("INSERT INTO repos(name, github) VALUES ('app', 'o/app')")
        self.con.execute("INSERT INTO tickets(gid, key, name, has_tag, assigned) VALUES ('gh:o/app#1', 'GH-1', 'one', 1, 1)")
        self.con.execute("INSERT INTO tickets(gid, key, name, has_tag, assigned) VALUES ('12345', 'AS-2', 'two', 1, 1)")
        self.con.execute("INSERT INTO prs(url, ticket_gid, repo, github, number, state) VALUES ('u1', 'gh:o/app#1', 'app', 'o/app', 1, 'MERGED')")
        self.con.execute("INSERT INTO prs(url, ticket_gid, repo, github, number, state) VALUES ('u2', '12345', 'app', 'o/app', 2, 'MERGED')")
        prs = [{"key": "GH-1", "url": "u1", "ticket_gid": "gh:o/app#1"},
               {"key": "AS-2", "url": "u2", "ticket_gid": "12345"}]
        rid = self.con.execute(
            "INSERT INTO releases(day, repo, github, status, prs_json) VALUES ('2026-12-09', 'app', 'o/app', 'deploying', ?)",
            (json.dumps(prs),),
        ).lastrowid
        self.con.commit()
        rel = self.con.execute("SELECT * FROM releases WHERE id=?", (rid,)).fetchone()

        seen = []

        def fake_gh(args, **_kw):
            self.assert_db_writable_from_other_connection("release.finalize:_gh")
            seen.append(("gh", tuple(args[:3])))
            return SimpleNamespace(stdout="")

        def fake_asana(method, path, **_kw):
            self.assert_db_writable_from_other_connection("release.finalize:asana")
            seen.append(("asana", method, path))
            return {}

        with mock.patch.object(asana_write, "_gh", side_effect=fake_gh), \
                mock.patch.object(asana_write, "asana", side_effect=fake_asana), \
                mock.patch.object(release.N, "deploy"):
            release.finalize(self.con, rel)
        self.assertEqual(seen, [("gh", ("issue", "close", "1")), ("asana", "PUT", "/tasks/12345")])

        # Also check milestone.complete across multiple subtasks.
        self.con.execute(
            "INSERT INTO tickets(gid, key, name, parent_gid, has_tag, assigned, repo_override) VALUES "
            "('P1', 'P1', 'parent', NULL, 1, 1, 'app'),"
            "('ms:P1:app', 'P1-app', 'ms', 'P1', 1, 1, 'app'),"
            "('S1', 'S1', 's1', 'P1', 1, 1, 'app'),"
            "('S2', 'S2', 's2', 'P1', 1, 1, 'app')"
        )
        self.con.execute(
            "INSERT INTO prs(url, ticket_gid, repo, github, number, state, base, merged_at) VALUES "
            "('um', 'ms:P1:app', 'app', 'o/app', 10, 'MERGED', 'staging', '2026-12-09T01:00:00Z'),"
            "('us1', 'S1', 'app', 'o/app', 11, 'MERGED', 'milestone/P1', '2026-12-09T00:10:00Z'),"
            "('us2', 'S2', 'app', 'o/app', 12, 'MERGED', 'milestone/P1', '2026-12-09T00:20:00Z')"
        )
        self.con.commit()
        ms_calls = []

        def fake_ms_asana(method, path, **_kw):
            self.assert_db_writable_from_other_connection(f"milestone.complete:{path}")
            ms_calls.append(path)
            return {}

        with mock.patch.object(asana_write, "asana", side_effect=fake_ms_asana):
            self.assertIsNone(M.complete(self.con, "ms:P1:app"))
        self.assertEqual(ms_calls, ["/tasks/S1", "/tasks/S2", "/tasks/P1"])

    def test_pr_tracking_scan_commits_before_github_and_git_io(self):
        wt = self.tmp / "wt"
        wt2 = self.tmp / "wt2"
        repo_dir = self.tmp / "repo"
        wt.mkdir()
        wt2.mkdir()
        repo_dir.mkdir()
        self.con.execute("INSERT INTO repos(name, path, github) VALUES ('app', ?, 'o/app')", (str(repo_dir),))
        self.con.execute("INSERT INTO tickets(gid, key, name, has_tag, assigned) VALUES ('T1', 'APP-1', 't1', 1, 1)")
        self.con.execute("INSERT INTO tickets(gid, key, name, has_tag, assigned) VALUES ('T2', 'APP-2', 't2', 1, 1)")
        self.con.execute(
            "INSERT INTO runs(ticket_gid, repo, worktree_path, worktree_name, branch, ws_status, state, terminal) "
            "VALUES ('T1', 'app', ?, 'app-1', 'old-br', 'in-progress', 'active', '999999 /tmp/a.log')",
            (str(wt),),
        )
        self.con.execute(
            "INSERT INTO runs(ticket_gid, repo, worktree_path, worktree_name, branch, ws_status, state) "
            "VALUES ('T2', 'app', ?, 'app-2', 'old-br2', 'in-progress', 'active')",
            (str(wt2),),
        )
        self.con.commit()
        config_io.write_config(self.con, {
            "settings": {"deploy": {"repos": {"app": {"modes": ["staging"], "staging": {"branch": "staging"}, "prod": {"branch": "main"}}}},
                         "release": {"retarget_since": "2026-01-01"},
                         "agent_max_min": 1},
            "project_map": {},
        })
        self.con.commit()

        pr1 = {"number": 7, "url": "https://github.com/o/app/pull/7", "state": "OPEN", "isDraft": True,
               "title": "task1", "headRefOid": "a" * 40, "createdAt": "2026-10-01", "updatedAt": "2026-10-01",
               "baseRefName": "staging", "mergeable": "MERGEABLE"}
        pr2 = {"number": 8, "url": "https://github.com/o/app/pull/8", "state": "OPEN", "isDraft": True,
               "title": "task2", "headRefOid": "b" * 40, "createdAt": "2026-10-01", "updatedAt": "2026-10-01",
               "baseRefName": "staging", "mergeable": "MERGEABLE"}
        io_points = []
        pr_barrier = threading.Barrier(2, timeout=3)

        def fake_gh_json(args):
            pr_barrier.wait()
            branch = args[args.index("--head") + 1]
            # Worker threads have no SQLite tx; verify main DB stays writable from another connection.
            with closing(sqlite3.connect(self.db_path, timeout=0.5)) as other:
                other.execute("SELECT 1").fetchone()
            io_points.append(f"gh_json:{branch}")
            return [pr1.copy() if branch == "tp/app-1" else pr2.copy()]

        def fake_run(cmd, **_kw):
            if cmd[:2] == ["gh", "api"]:
                self.assert_db_writable_from_other_connection("scan:_retarget_pr")
                io_points.append("retarget")
            elif cmd[:2] == ["git", "-C"]:
                self.assert_db_writable_from_other_connection(f"scan:git:{cmd[3]}")
                io_points.append(f"git:{cmd[3]}")
                if "ls-remote" in cmd:
                    return SimpleNamespace(stdout="deadbeef\trefs/heads/main\n")
            return SimpleNamespace(stdout="")

        def fake_stop(handle):
            self.assert_db_writable_from_other_connection("scan:agent_exits_stop")
            io_points.append("agent_stop")
            return True

        with mock.patch.object(pr_tracking.R, "worktrees", return_value=[
                    {"path": str(wt), "branch": "tp/app-1"},
                    {"path": str(wt2), "branch": "tp/app-2"},
                ]), \
                mock.patch.object(milestone_state, "base_for", return_value="milestone/P1"), \
                mock.patch.object(milestone_state, "ensure", return_value="milestone/P1"), \
                mock.patch.object(pr_tracking, "gh_json", side_effect=fake_gh_json), \
                mock.patch.object(pr_tracking, "run", side_effect=fake_run), \
                mock.patch.object(pr_tracking.R, "agent_state", return_value=(True, None)), \
                mock.patch.object(pr_tracking.R, "started_at", return_value=1), \
                mock.patch.object(pr_tracking.time, "time", return_value=120), \
                mock.patch.object(pr_tracking.R, "last_message", return_value="stuck"), \
                mock.patch.object(pr_tracking.R, "stop", side_effect=fake_stop):
            res = pipeline.scan(log=lambda *_: None)
        self.assertEqual(res, {"active_runs": 2, "prs": 2})
        self.assertIn("gh_json:tp/app-1", io_points)
        self.assertIn("gh_json:tp/app-2", io_points)
        self.assertIn("retarget", io_points)
        self.assertIn("git:ls-remote", io_points)
        self.assertIn("agent_stop", io_points)

    def test_track_deploys_commits_before_gh_and_complete_asana(self):
        self.con.execute("INSERT INTO repos(name, github) VALUES ('app', 'o/app')")
        self.con.execute("INSERT INTO tickets(gid, key, name, has_tag, assigned) VALUES ('111', 'APP-1', 't', 1, 1)")
        self.con.execute(
            "INSERT INTO prs(url, ticket_gid, repo, github, number, state, head_sha) "
            "VALUES ('https://github.com/o/app/pull/1', '111', 'app', 'o/app', 1, 'MERGED', 'h1')"
        )
        self.con.commit()
        stages_checked = []

        def fake_gh(args):
            self.assert_db_writable_from_other_connection(f"track:{args[0]}")
            stages_checked.append(args[0])
            if args[0] == "pr":
                return {"baseRefName": "main", "mergedAt": "2026-12-09T00:00:00Z", "mergeCommit": {"oid": "m1"}}
            return {"status": "identical"}

        def fake_asana(method, path, **_kw):
            self.assert_db_writable_from_other_connection("track:complete_asana")
            stages_checked.append("asana")
            return {}

        with mock.patch.object(track, "track_config", return_value={"app": {"prod_branch": "main", "release": True}}), \
                mock.patch.object(track, "gh_json", side_effect=fake_gh), \
                mock.patch.object(track, "deployed_sha", side_effect=lambda *_: (
                    self.assert_db_writable_from_other_connection("track:deployed_sha") or ("m1", "release v1")
                )), \
                mock.patch.object(asana_write, "asana", side_effect=fake_asana):
            shipped = track.track_deploys(log=lambda *_: None)
        self.assertEqual(shipped, 1)
        self.assertIn("pr", stages_checked)
        self.assertIn("asana", stages_checked)

    def test_diff_scan_commits_delete_and_each_repo_before_next_scan(self):
        self.con.execute("INSERT INTO repos(name, github) VALUES ('app1', 'o/app1'), ('app2', 'o/app2')")
        self.con.execute("INSERT INTO staging_diffs(repo, github, verdict) VALUES ('dropped', 'o/drop', 'none')")
        config_io.write_config(self.con, {
            "settings": {"deploy": {"repos": {
                "app1": {"modes": ["staging"], "staging": {"branch": "staging"}, "prod": {"branch": "main"}},
                "app2": {"modes": ["staging"], "staging": {"branch": "staging"}, "prod": {"branch": "main"}},
            }}},
            "project_map": {},
        })
        self.con.commit()
        scanned = []

        def fake_scan_repo(con, name, rr, github):
            self.assert_db_writable_from_other_connection(f"diff_scan:{name}")
            scanned.append(name)
            return {"repo": name, "github": github, "prod_branch": "main", "staging_branch": "staging",
                    "ahead": 0, "staging_head": "abc1234", "hotfixes": 0, "via_ahead": None,
                    "pipeline": None, "oldest_at": None, "items_json": "[]", "error": None, "verdict": "none"}

        with mock.patch.object(diffs, "scan_repo", side_effect=fake_scan_repo):
            out = diffs.diff_scan(log=lambda *_: None)
        self.assertEqual(len(out), 2)
        self.assertEqual(scanned, ["app1", "app2"])
        self.assertIsNone(self.con.execute("SELECT 1 FROM staging_diffs WHERE repo='dropped'").fetchone())

    def test_request_approval_commits_or_stays_unstarted_before_comment_io(self):
        self.con.execute("INSERT INTO repos(name, github) VALUES ('app', 'o/app')")
        config_io.write_config(self.con, {
            "settings": {"deploy": {"repos": {"app": {"modes": ["staging"], "staging": {"branch": "staging"}, "prod": {"branch": "main"}}}}},
            "project_map": {},
        })
        self.con.execute("INSERT INTO tickets(gid, key, name, has_tag, assigned, repo_override) VALUES ('A', 'APP-1', 't', 1, 1, 'app')")
        rid = self.con.execute("INSERT INTO runs(ticket_gid, repo, worktree_path, ws_status, state) VALUES ('A', 'app', '/wt', 'in-review', 'active')").lastrowid
        self.con.execute(
            "INSERT INTO prs(url, run_id, ticket_gid, repo, github, number, state, base, head_sha, mergeable) "
            "VALUES ('https://github.com/o/app/pull/5', ?, 'A', 'app', 'o/app', 5, 'OPEN', 'staging', 'abcdef1', 'MERGEABLE')",
            (rid,),
        )
        self.con.execute("INSERT INTO reviews(pr_url, ticket_gid, head_sha, verdict) VALUES ('https://github.com/o/app/pull/5', 'A', 'abcdef1', 'blocked')")
        self.con.commit()

        def fake_gh(args, **_kw):
            self.assert_db_writable_from_other_connection("request_approval:pr_comment")
            return SimpleNamespace(stdout="")

        # Failed comment leaves zero DB mutations.
        with mock.patch.object(release, "_gh", side_effect=RuntimeError("gh down")):
            with self.assertRaises(SystemExit):
                release.request_approval("A", override_review="안전 확인")
        row = self.con.execute("SELECT approve_requested_at, review_override FROM tickets WHERE gid='A'").fetchone()
        self.assertIsNone(row["approve_requested_at"])
        self.assertIsNone(row["review_override"])

        # Mid-comment head change refuses and rolls back cleanly.
        def bump_head_during_comment(args, **_kw):
            with closing(sqlite3.connect(self.db_path, timeout=0.2)) as other:
                other.execute("UPDATE prs SET head_sha='9999999' WHERE ticket_gid='A'")
                other.commit()
            return SimpleNamespace(stdout="")

        with mock.patch.object(release, "_gh", side_effect=bump_head_during_comment):
            with self.assertRaises(SystemExit):
                release.request_approval("A", override_review="안전 확인")
        row = self.con.execute("SELECT approve_requested_at, review_override FROM tickets WHERE gid='A'").fetchone()
        self.assertIsNone(row["approve_requested_at"])
        self.assertIsNone(row["review_override"])

        self.con.execute("UPDATE prs SET head_sha='abcdef1' WHERE ticket_gid='A'")
        self.con.commit()
        with mock.patch.object(release, "_gh", side_effect=fake_gh):
            release.request_approval("A", override_review="안전 확인")
        row = self.con.execute("SELECT approve_requested_at, review_override FROM tickets WHERE gid='A'").fetchone()
        self.assertTrue(row["approve_requested_at"])
        self.assertEqual(row["review_override"], "안전 확인")


class SqliteAuthAndServer503Test(unittest.TestCase):
    def setUp(self):
        self.addCleanup(mock.patch.stopall)
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.tmp = Path(tmp.name).resolve()
        self.db_path = _fast_db.seed_lan_db(self.tmp / "tp.db")
        mock.patch.dict(os.environ, {"TP_MODE": "host", "TP_ORG": "", "TP_ADMINS": "", "TP_PUBLIC_URL": ""}).start()
        mock.patch.object(runtime, "DB_PATH", self.db_path).start()
        mock.patch.object(connection, "_main_connections", {}).start()
        mock.patch.object(usage, "cached", lambda con, key="claude_usage", fn=None: records.meta_get(con, key)).start()
        mock.patch.object(G, "backup_dir", lambda: self.tmp / "backups").start()
        config_io.config_cache_clear()
        self.addCleanup(config_io.config_cache_clear)
        L._pending.clear()
        L._hits.clear()

        class Handler(server.H):
            def setup(self):
                super().setup()
                self.client_address = ("192.168.0.23", self.client_address[1])

        self.srv = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        threading.Thread(target=self.srv.serve_forever, args=(0.005,), daemon=True).start()
        self.addCleanup(self.srv.server_close)
        self.addCleanup(self.srv.shutdown)
        self.host = f"127.0.0.1:{self.srv.server_port}"

    def call(self, method, path, body=None, cookie=None):
        c = http.client.HTTPConnection("127.0.0.1", self.srv.server_port, timeout=10)
        self.addCleanup(c.close)
        h = {"Content-Type": "application/json", "Origin": f"http://{self.host}"}
        if cookie:
            h["Cookie"] = f"{L.COOKIE}={cookie}"
        c.request(method, path, json.dumps(body) if body is not None else None, h)
        r = c.getresponse()
        return r.status, json.loads(r.read().decode())

    def test_session_login_passes_and_expires_fast_while_write_locked(self):
        sid = L.new_session("alice", "example-org", "192.168.0.23")
        expired_sid = L.new_session("bob", "example-org", "192.168.0.23")
        with closing(storage_db.db()) as con:
            con.execute("UPDATE sessions SET last_seen=? WHERE id_hash=?", (_ago(minutes=5), L._hash(sid)))
            con.execute("UPDATE sessions SET last_seen=? WHERE id_hash=?", (_ago(days=10), L._hash(expired_sid)))
            con.commit()
            connection.close_db(con)

        with closing(sqlite3.connect(self.db_path, timeout=30)) as locker:
            locker.execute("BEGIN IMMEDIATE")
            locker.execute("INSERT INTO events(ts, kind, message) VALUES (?, 'hold', 'lock')", (records.now(),))

            # Run in worker thread like HTTP handler threads so session_login opens its own connection.
            results = {}

            def run_checks():
                t0 = time.monotonic()
                results["valid"] = L.session_login(sid, "example-org")
                results["expired"] = L.session_login(expired_sid, "example-org")
                results["elapsed"] = time.monotonic() - t0

            th = threading.Thread(target=run_checks)
            th.start()
            th.join(timeout=5)
            self.assertFalse(th.is_alive())
            self.assertEqual(results["valid"], "alice")
            self.assertIsNone(results["expired"])
            self.assertLess(results["elapsed"], 3.0)
            locker.rollback()

    def test_server_returns_503_json_instead_of_dropping_socket_on_db_lock(self):
        with mock.patch.object(server.L, "session_login", side_effect=sqlite3.OperationalError("database is locked")):
            code, body = self.call("GET", "/api/state", cookie="abc")
            self.assertEqual(code, 503)
            self.assertIn("error", body)
            code, body = self.call("POST", "/api/view", {"tab": "board"}, cookie="abc")
            self.assertEqual(code, 503)
            self.assertIn("error", body)

        with mock.patch.object(server.L, "session_login", return_value="alice"):
            with mock.patch.object(http_tickets, "state", side_effect=sqlite3.OperationalError("database is locked")):
                code, body = self.call("GET", "/api/state", cookie="abc")
                self.assertEqual(code, 503)
                self.assertIn("error", body)
            with mock.patch.dict(server.routes.ROUTES["POST"], {
                "/api/view": server.routes.Route(mock.Mock(side_effect=sqlite3.OperationalError("database is locked")))
            }):
                code, body = self.call("POST", "/api/view", {"tab": "board"}, cookie="abc")
                self.assertEqual(code, 503)
                self.assertIn("error", body)

            # Non-lock sqlite3.Error maps to 500 JSON (never drops the socket).
            with mock.patch.object(http_tickets, "state", side_effect=sqlite3.DatabaseError("corrupt")):
                code, body = self.call("GET", "/api/state", cookie="abc")
                self.assertEqual(code, 500)
                self.assertEqual(body["error"], "corrupt")

            # If headers were already sent before a sqlite3.Error, server does not emit a second response.
            def partial_then_lock(req):
                req.send_response(200)
                req.send_header("Content-Type", "application/json")
                req.end_headers()
                req.wfile.write(b'{"partial":true}')
                raise sqlite3.OperationalError("database is locked")

            with mock.patch.dict(server.routes.ROUTES["GET"], {
                "/api/state": server.routes.Route(partial_then_lock)
            }):
                code, body = self.call("GET", "/api/state", cookie="abc")
                self.assertEqual((code, body), (200, {"partial": True}))

    def test_sse_stream_survives_transient_db_lock_on_heartbeat(self):
        sid = L.new_session("alice", "example-org", "192.168.0.23")
        checks = 0
        passed_lock = threading.Event()

        def flaky_login(cookie, org):
            nonlocal checks
            checks += 1
            if checks == 2:
                passed_lock.set()
                raise sqlite3.OperationalError("database is locked")
            return "alice"

        with mock.patch.object(stream, "HEARTBEAT_INTERVAL", 0.05), \
                mock.patch.object(server.L, "session_login", side_effect=flaky_login):
            c = http.client.HTTPConnection("127.0.0.1", self.srv.server_port, timeout=5)
            self.addCleanup(c.close)
            c.request("GET", "/api/stream", headers={"Cookie": f"{L.COOKIE}={sid}"})
            resp = c.getresponse()
            self.assertEqual(resp.status, 200)
            self.assertTrue(passed_lock.wait(2))
            # Verify the stream continues sending after the transient lock error.
            chunk = resp.read1(1024)
            self.assertTrue(chunk)


if __name__ == "__main__":
    unittest.main()
