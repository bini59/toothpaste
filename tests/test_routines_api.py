"""HTTP API tests for user-defined automations (routines), run monitoring, and builder endpoints."""
from __future__ import annotations

import http.client
import json
import os
import tempfile
import threading
import unittest
from contextlib import closing
from datetime import datetime, timedelta, timezone
from http.server import ThreadingHTTPServer
from pathlib import Path
from unittest import mock

import _fast_db
from ticket_pilot import config, routine_builder, routines, runner, server
from ticket_pilot import runtime
from ticket_pilot.storage import config_io
from ticket_pilot.storage import db as storage_db
from ticket_pilot.storage import connection


class RoutinesHTTPAPITest(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        _fast_db.seed_empty_db(self.root / "tp.db")
        self.enterContext(mock.patch.dict(os.environ, TP_MODE="host"))
        self.enterContext(mock.patch.object(runtime, "DB_PATH", self.root / "tp.db"))
        self.enterContext(mock.patch.object(runtime, "DATA", self.root / "data"))
        self.enterContext(mock.patch.object(routines, "DATA", self.root / "data"))
        self.enterContext(mock.patch.object(routine_builder, "DATA", self.root / "data"))
        self.enterContext(mock.patch.object(connection, "_main_connections", {}))
        self.enterContext(mock.patch.object(server, "ROOT", self.root))
        self.enterContext(mock.patch.object(config, "backup_dir", return_value=self.root / "backups"))
        config_io.config_cache_clear()
        self.addCleanup(config_io.config_cache_clear)

        repo_path = self.root / "repo-demo"
        repo_path.mkdir()
        config.update_many([
            {"scope": "global", "value": {"owner_name": "Owner", "asana_enabled": False}},
            {"scope": "repo.demo", "value": {"path": str(repo_path), "github": "example/demo"}},
            {"scope": "project.alpha", "value": {
                "name": "Alpha",
                "source": "github",
                "repos": [{"repo": "demo", "role": "app", "default": True}],
            }},
        ], actor="cli")

        self.con = storage_db.db()
        self.addCleanup(connection.close_db, self.con)

        self.srv = self.enterContext(ThreadingHTTPServer(("127.0.0.1", 0), server.H))
        threading.Thread(target=self.srv.serve_forever, args=(0.005,), daemon=True).start()
        self.addCleanup(self.srv.shutdown)

    def call(self, method: str, path: str, body=None, **headers):
        payload = None
        if body is not None:
            payload = json.dumps(body)
            headers["Content-Type"] = "application/json"
        with closing(http.client.HTTPConnection("127.0.0.1", self.srv.server_port, timeout=5)) as conn:
            conn.request(method, path, payload, headers)
            resp = conn.getresponse()
            raw = resp.read()
            data = json.loads(raw) if resp.getheader("Content-Type", "").startswith("application/json") else raw
            return resp.status, data

    def test_routines_crud_toggle_and_list_stats(self):
        # Create routine
        code, created = self.call("POST", "/api/routines", {
            "name": "일일 PR 리포트",
            "description": "매일 아침 요약",
            "schedule_kind": "daily",
            "schedule_spec": {"hour": 9, "minute": 0},
            "timezone": "Asia/Seoul",
            "project_id": "alpha",
            "repo": "",
            "notify_mode": "on_change",
            "timeout_min": 20,
            "prompt": "열린 PR 요약",
        })
        self.assertEqual(code, 200)
        self.assertTrue(created["ok"])
        rid = created["routine"]["id"]
        self.assertIsNone(created["routine"]["repo"])

        # Invalid create -> 400
        code, err = self.call("POST", "/api/routines", {
            "name": "잘못된 루틴",
            "schedule_kind": "daily",
            "schedule_spec": {"hour": 25, "minute": 0},
            "prompt": "check",
        })
        self.assertEqual(code, 400)
        self.assertIn("error", err)

        # Insert historical completed & failed runs within 24h and one older run (>24h)
        now_dt = datetime.now(timezone.utc)
        recent_iso = (now_dt - timedelta(hours=2)).isoformat(timespec="seconds")
        old_iso = (now_dt - timedelta(hours=48)).isoformat(timespec="seconds")
        with self.con:
            self.con.execute(
                """INSERT INTO routine_runs(routine_id, trigger, status, started_at, finished_at, duration_s, summary, output)
                   VALUES(?,?,?,?,?,?,?,?)""",
                (rid, "schedule", "completed", recent_iso, recent_iso, 3.2, "최근 성공", "full output"),
            )
            self.con.execute(
                """INSERT INTO routine_runs(routine_id, trigger, status, started_at, finished_at, duration_s, error, summary)
                   VALUES(?,?,?,?,?,?,?,?)""",
                (rid, "manual", "failed", old_iso, old_iso, 1.5, "exit 1", "과거 실패"),
            )

        # GET /api/routines with stats & last_run
        code, listed = self.call("GET", "/api/routines")
        self.assertEqual(code, 200)
        self.assertEqual(len(listed["routines"]), 1)
        self.assertEqual(listed["routines"][0]["last_run"]["status"], "failed")
        self.assertNotIn("output", listed["routines"][0]["last_run"])
        self.assertEqual(listed["stats"], {
            "total": 1,
            "enabled": 1,
            "running": 0,
            "recent_24h_completed": 1,
            "recent_24h_failed": 0,
        })

        # Filter queries
        self.assertEqual(len(self.call("GET", "/api/routines?enabled=true&project_id=alpha")[1]["routines"]), 1)
        self.assertEqual(len(self.call("GET", "/api/routines?enabled=false")[1]["routines"]), 0)
        self.assertEqual(self.call("GET", "/api/routines?enabled=maybe")[0], 400)

        # GET /api/routines/detail
        code, detail = self.call("GET", f"/api/routines/detail?id={rid}")
        self.assertEqual(code, 200)
        self.assertEqual(detail["routine"]["id"], rid)
        self.assertEqual(len(detail["runs"]), 2)
        self.assertEqual(self.call("GET", "/api/routines/detail")[0], 404)  # Query.REQUIRED has no '?'
        self.assertEqual(self.call("GET", "/api/routines/detail?id=")[0], 400)
        self.assertEqual(self.call("GET", "/api/routines/detail?id=r_missing")[0], 404)

        # POST /api/routines/update
        code, updated = self.call("POST", "/api/routines/update", {
            "id": rid,
            "name": "수정된 PR 리포트",
            "timeout_min": 40,
        })
        self.assertEqual(code, 200)
        self.assertEqual(updated["routine"]["name"], "수정된 PR 리포트")
        self.assertEqual(updated["routine"]["timeout_min"], 40)
        self.assertEqual(self.call("POST", "/api/routines/update", {"id": rid, "bogus": 1})[0], 400)
        self.assertEqual(self.call("POST", "/api/routines/update", {"id": "r_missing", "name": "x"})[0], 404)

        # POST /api/routines/toggle
        code, toggled = self.call("POST", "/api/routines/toggle", {"id": rid})
        self.assertEqual(code, 200)
        self.assertFalse(toggled["routine"]["enabled"])
        code, toggled2 = self.call("POST", "/api/routines/toggle", {"id": rid, "enabled": True})
        self.assertEqual(code, 200)
        self.assertTrue(toggled2["routine"]["enabled"])
        self.assertEqual(self.call("POST", "/api/routines/toggle", {"id": rid, "enabled": "yes"})[0], 400)

        # POST /api/routines/delete
        self.assertEqual(self.call("POST", "/api/routines/delete", {"id": "r_missing"})[0], 404)
        code, deleted = self.call("POST", "/api/routines/delete", {"id": rid})
        self.assertEqual(code, 200)
        self.assertTrue(deleted["ok"])
        self.assertEqual(self.call("GET", "/api/routines")[1]["routines"], [])

    def test_runs_monitoring_manual_trigger_and_stop(self):
        r = routines.create_routine(
            self.con,
            name="수동 실행 루틴",
            prompt="확인 실행",
            schedule_kind="interval",
            schedule_spec={"every_min": 30},
        )
        log_file = self.root / "logs" / "routine-test.log"
        log_file.parent.mkdir(parents=True)
        log_file.write_text("stdout line\n", encoding="utf-8")
        Path(f"{log_file}.err").write_text("stderr line\n", encoding="utf-8")

        # Start manual run
        with mock.patch.object(runner, "launch", return_value=f"777 {log_file}"), \
                mock.patch.object(runner, "log_path", return_value=log_file):
            code, run_resp = self.call("POST", "/api/routines/run", {"id": r["id"]})
        self.assertEqual(code, 200)
        run_id = run_resp["run"]["id"]
        self.assertEqual(run_resp["run"]["status"], "running")

        # Duplicate manual run -> 409
        with mock.patch.object(runner, "agent_state", return_value=(True, None)):
            code, conflict = self.call("POST", "/api/routines/run", {"id": r["id"]})
        self.assertEqual(code, 409)
        self.assertIn("error", conflict)

        # GET /api/routines/runs with filters and empty optional query params
        with mock.patch.object(runner, "agent_state", return_value=(True, None)):
            code, runs_resp = self.call("GET", "/api/routines/runs?routine_id=&status=&limit=10")
        self.assertEqual(code, 200)
        self.assertEqual(runs_resp["total"], 1)
        self.assertEqual(runs_resp["runs"][0]["routine_name"], "수동 실행 루틴")
        self.assertNotIn("output", runs_resp["runs"][0])

        with mock.patch.object(runner, "agent_state", return_value=(True, None)):
            self.assertEqual(
                self.call("GET", f"/api/routines/runs?routine_id={r['id']}&status=running")[1]["total"],
                1,
            )
        self.assertEqual(self.call("GET", "/api/routines/runs?status=unknown")[0], 400)
        self.assertEqual(self.call("GET", "/api/routines/runs?routine_id=r_missing")[0], 404)

        # Stop running run
        with mock.patch.object(runner, "stop") as stop_mock, \
                mock.patch.object(runner, "window", return_value=(1000.0, 1012.5)), \
                mock.patch.object(runner, "last_message", return_value="중간 결과 출력"), \
                mock.patch.object(runner, "turn_usage", return_value=(100, 20, 5, 40)):
            code, stopped = self.call("POST", "/api/routines/run-stop", {"id": run_id})
        stop_mock.assert_called_once()
        self.assertEqual(code, 200)
        self.assertEqual(stopped["run"]["status"], "stopped")

        # Stopping again -> 409; bad IDs -> 400/404
        self.assertEqual(self.call("POST", "/api/routines/run-stop", {"id": run_id})[0], 409)
        self.assertEqual(self.call("POST", "/api/routines/run-stop", {"id": "abc"})[0], 400)
        self.assertEqual(self.call("POST", "/api/routines/run-stop", {"id": 999999})[0], 404)

        # GET /api/routines/run-detail
        code, detail = self.call("GET", f"/api/routines/run-detail?id={run_id}")
        self.assertEqual(code, 200)
        self.assertEqual(detail["run"]["output"], "중간 결과 출력")
        self.assertEqual(detail["run"]["duration_s"], 12.5)
        self.assertEqual(detail["run"]["routine_name"], "수동 실행 루틴")
        self.assertEqual(detail["run"]["tokens"], {
            "input": 100,
            "cache_read_input": 20,
            "cache_creation_input": 5,
            "output": 40,
            "total": 165,
        })
        self.assertEqual(detail["log_tail"]["stdout"], "stdout line\n")
        self.assertEqual(detail["log_tail"]["stderr"], "stderr line\n")
        self.assertEqual(self.call("GET", "/api/routines/run-detail?id=abc")[0], 400)
        self.assertEqual(self.call("GET", "/api/routines/run-detail?id=999999")[0], 404)

        # Deleting routine with a running run stops it and removes runs
        with mock.patch.object(runner, "launch", return_value=f"888 {log_file}"), \
                mock.patch.object(runner, "log_path", return_value=log_file):
            self.call("POST", "/api/routines/run", {"id": r["id"]})
        with mock.patch.object(runner, "stop") as del_stop:
            code, _ = self.call("POST", "/api/routines/delete", {"id": r["id"]})
        self.assertEqual(code, 200)
        del_stop.assert_called_once_with(f"888 {log_file}")
        self.assertEqual(self.call("GET", "/api/routines/runs")[1]["total"], 0)

    def test_builder_endpoints_create_send_stop_messages_and_apply(self):
        # Create builder session
        code, created = self.call("POST", "/api/routines/builder/create", {})
        self.assertEqual(code, 200)
        chat_id = created["id"]
        self.assertIsNone(created["draft"])

        # Missing routine_id -> 404
        self.assertEqual(self.call("POST", "/api/routines/builder/create", {"routine_id": "r_missing"})[0], 404)

        # Send message -> 200, blank text -> 400, missing chat -> 404
        self.assertEqual(self.call("POST", "/api/routines/builder/send", {"id": chat_id, "text": "  "})[0], 400)
        self.assertEqual(self.call("POST", "/api/routines/builder/send", {"id": "rb_missing", "text": "hi"})[0], 404)

        with mock.patch.object(runner, "resolve", return_value={"tool": "codex"}), \
                mock.patch.object(runner, "launch", return_value="901 /tmp/b1.log"):
            code, sent = self.call("POST", "/api/routines/builder/send", {
                "id": chat_id,
                "text": "매일 9시에 체크해줘",
            })
        self.assertEqual(code, 200)
        self.assertIn("turn", sent)

        # Concurrent send -> 409
        with mock.patch.object(runner, "agent_state", return_value=(True, None)):
            self.assertEqual(self.call("POST", "/api/routines/builder/send", {"id": chat_id, "text": "다시"})[0], 409)

        # Stop running turn
        with mock.patch.object(runner, "stop") as stop_mock, \
                mock.patch.object(runner, "last_message", return_value=""):
            code, stopped = self.call("POST", "/api/routines/builder/stop", {"id": chat_id})
        stop_mock.assert_called_once()
        self.assertEqual(code, 200)
        self.assertFalse(stopped["chat"]["running"])

        # Apply without draft -> 400
        self.assertEqual(self.call("POST", "/api/routines/builder/apply", {"id": chat_id})[0], 400)

        # Send again and finalize via GET /api/routines/builder/messages
        with mock.patch.object(runner, "resolve", return_value={"tool": "codex"}), \
                mock.patch.object(runner, "launch", return_value="902 /tmp/b2.log"):
            self.assertEqual(self.call("POST", "/api/routines/builder/send", {"id": chat_id, "text": "초안 만들어줘"})[0], 200)

        reply = """```routine-draft
{
  "name": "빌더 생성 루틴",
  "description": "테스트용",
  "schedule_kind": "daily",
  "schedule_spec": {"hour": 9, "minute": 0},
  "timezone": "Asia/Seoul",
  "project_id": "alpha",
  "repo": "demo",
  "notify_mode": "on_change",
  "timeout_min": 30,
  "prompt": "점검 실행"
}
```"""
        with mock.patch.object(runner, "agent_state", return_value=(False, 0)), \
                mock.patch.object(runner, "last_message", return_value=reply), \
                mock.patch.object(runner, "window", return_value=(1000.0, 1005.0)), \
                mock.patch.object(runner, "session", return_value=("codex", "sess-b2")), \
                mock.patch.object(runner, "settings_of", return_value={"agent": "codex"}):
            code, msg_resp = self.call("GET", f"/api/routines/builder/messages?id={chat_id}")
        self.assertEqual(code, 200)
        self.assertEqual(msg_resp["draft"]["name"], "빌더 생성 루틴")
        self.assertIsNone(msg_resp["busy"])
        self.assertEqual(self.call("GET", "/api/routines/builder/messages?id=rb_missing")[0], 404)

        # Apply with overrides + run_now=True
        with mock.patch.object(runner, "launch", return_value="903 /tmp/b_run.log"), \
                mock.patch.object(runner, "log_path", return_value=Path("/tmp/b_run.log")):
            code, applied = self.call("POST", "/api/routines/builder/apply", {
                "id": chat_id,
                "overrides": {"name": "최종 루틴명", "timeout_min": 15},
                "run_now": True,
            })
        self.assertEqual(code, 200)
        self.assertEqual(applied["routine"]["name"], "최종 루틴명")
        self.assertEqual(applied["routine"]["timeout_min"], 15)
        self.assertEqual(applied["routine"]["builder_chat_id"], chat_id)
        self.assertIsNotNone(applied["run"])
        self.assertEqual(applied["run"]["trigger"], "manual")

    def test_auth_and_origin_policy_consistency(self):
        # Cross-origin POST on 127.0.0.1 is rejected with 403
        code, err = self.call("POST", "/api/routines", {}, Origin="http://evil.example")
        self.assertEqual(code, 403)
        self.assertEqual(err, {"error": "forbidden"})

        # Docker mode without session rejects routine endpoints with 401
        with mock.patch.dict(os.environ, TP_MODE="docker", TP_ADMINS="admin-user"):
            self.assertEqual(self.call("GET", "/api/routines")[0], 401)
            self.assertEqual(
                self.call("POST", "/api/routines/builder/create", {},
                          Origin=f"http://127.0.0.1:{self.srv.server_port}",
                          Host=f"127.0.0.1:{self.srv.server_port}")[0],
                401,
            )


if __name__ == "__main__":
    unittest.main()
