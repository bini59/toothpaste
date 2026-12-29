"""Unit and integration tests for agent stall detection, deduplication, auto-clear, and alerts."""
from __future__ import annotations

import json
import tempfile
import unittest
from pathlib import Path
from unittest import mock

import _fast_db  # noqa: F401
from ticket_pilot import notifications as N
from ticket_pilot import pr_tracking, runtime, stall, ticket_history
from ticket_pilot.agents import stream as agent_stream
from ticket_pilot.http_api import tickets as tickets_api
from ticket_pilot.storage import config_io, connection, db as storage_db
from ticket_pilot.storage.records import meta_get, meta_set, now


class StallRulesTest(unittest.TestCase):
    def test_disabled_globally_or_individually(self):
        snap = {
            "last_event_at": 1000.0,
            "tools": [
                {"id": "1", "name": "Bash", "status": "running", "summary": "pytest", "started_at": 1000.0},
            ],
        }
        self.assertIsNone(
            stall.evaluate_stall(snap, now_ts=5000.0, cfg={"enabled": False, "idle_min": 1, "tool_min": 1, "repeat_count": 2})
        )
        self.assertIsNone(
            stall.evaluate_stall(snap, now_ts=5000.0, cfg={"enabled": True, "idle_min": 0, "tool_min": 0, "repeat_count": 0})
        )

    def test_idle_rule_and_started_at_fallback(self):
        cfg = {"enabled": True, "idle_min": 10, "tool_min": 0, "repeat_count": 0}
        self.assertIsNone(stall.evaluate_stall({"last_event_at": 1000.0, "tools": []}, now_ts=1599.0, cfg=cfg))
        sig = stall.evaluate_stall({"last_event_at": 1000.0, "tools": []}, now_ts=1600.0, cfg=cfg)
        self.assertIsNotNone(sig)
        assert sig is not None
        self.assertEqual(sig.kind, "idle")
        self.assertIn("10분", sig.reason)

        # Falls back to started_at when no stream events were recorded yet
        sig2 = stall.evaluate_stall({"last_event_at": None, "started_at": 1000.0, "tools": []}, now_ts=1720.0, cfg=cfg)
        self.assertIsNotNone(sig2)
        assert sig2 is not None
        self.assertEqual(sig2.kind, "idle")
        self.assertIn("12분", sig2.reason)

    def test_long_tool_rule_takes_precedence_over_idle(self):
        cfg = {"enabled": True, "idle_min": 5, "tool_min": 8, "repeat_count": 4}
        snap = {
            "last_event_at": 1000.0,
            "tools": [
                {"id": "t1", "name": "Bash", "status": "running", "summary": "npm test", "started_at": 1000.0},
            ],
        }
        # Below tool_min (7 min) but above idle_min (5 min) -> idle
        sig_idle = stall.evaluate_stall(snap, now_ts=1420.0, cfg=cfg)
        self.assertIsNotNone(sig_idle)
        assert sig_idle is not None
        self.assertEqual(sig_idle.kind, "idle")

        # At tool_min (8 min) -> long_tool
        sig_tool = stall.evaluate_stall(snap, now_ts=1480.0, cfg=cfg)
        self.assertIsNotNone(sig_tool)
        assert sig_tool is not None
        self.assertEqual(sig_tool.kind, "long_tool")
        self.assertIn("8분", sig_tool.reason)
        self.assertIn("npm test", sig_tool.detail)

    def test_repeat_cmd_consecutive_rule(self):
        cfg = {"enabled": True, "idle_min": 0, "tool_min": 0, "repeat_count": 4}
        tools = [
            {"id": f"t{i}", "name": "Bash", "status": "completed", "summary": "  git   status  "}
            for i in range(4)
        ]
        # Case/whitespace normalized match
        tools[2]["summary"] = "GIT status"
        sig = stall.evaluate_stall({"last_event_at": 1000.0, "tools": tools}, now_ts=1010.0, cfg=cfg)
        self.assertIsNotNone(sig)
        assert sig is not None
        self.assertEqual(sig.kind, "repeat_cmd")
        self.assertIn("4회", sig.reason)

        # Breaking the consecutive run clears repeat_cmd
        tools.append({"id": "t5", "name": "Read", "status": "completed", "summary": "a.py"})
        self.assertIsNone(stall.evaluate_stall({"last_event_at": 1000.0, "tools": tools}, now_ts=1010.0, cfg=cfg))

    def test_repeat_error_rule_normalizes_volatile_tokens(self):
        cfg = {"enabled": True, "idle_min": 0, "tool_min": 0, "repeat_count": 4}
        tools = [
            {"id": "1", "name": "Bash", "status": "failed", "summary": "pytest", "error": "FAIL at 2026-12-29T01:02:03Z pid=111 foo.py:12:4 AssertionError"},
            {"id": "2", "name": "Edit", "status": "completed", "summary": "foo.py"},
            {"id": "3", "name": "Bash", "status": "failed", "summary": "pytest", "error": "FAIL at 2026-12-29T01:03:04Z pid=222 foo.py:14:9 AssertionError"},
            {"id": "4", "name": "Edit", "status": "completed", "summary": "foo.py"},
            {"id": "5", "name": "Bash", "status": "failed", "summary": "pytest", "error": "FAIL at 2026-12-29T01:04:05Z pid=333 foo.py:18:1 AssertionError"},
            {"id": "6", "name": "Bash", "status": "failed", "summary": "pytest", "error": "FAIL at 2026-12-29T01:05:06Z pid=444 foo.py:20:3 AssertionError"},
        ]
        sig = stall.evaluate_stall({"last_event_at": 1000.0, "tools": tools}, now_ts=1010.0, cfg=cfg)
        self.assertIsNotNone(sig)
        assert sig is not None
        self.assertEqual(sig.kind, "repeat_error")
        self.assertIn("4회", sig.reason)

        # Healthy progress after the failure loop clears repeat_error
        recovered = tools + [{"id": f"ok{i}", "name": "Read", "status": "completed", "summary": f"f{i}.py"} for i in range(4)]
        self.assertIsNone(stall.evaluate_stall({"last_event_at": 1000.0, "tools": recovered}, now_ts=1010.0, cfg=cfg))

    def test_empty_summary_and_error_do_not_false_positive(self):
        cfg = {"enabled": True, "idle_min": 0, "tool_min": 0, "repeat_count": 4}
        empty_cmds = [{"id": str(i), "name": "Bash", "status": "completed", "summary": ""} for i in range(5)]
        self.assertIsNone(stall.evaluate_stall({"last_event_at": 1000.0, "tools": empty_cmds}, now_ts=1010.0, cfg=cfg))
        empty_fails = [{"id": str(i), "name": "Bash", "status": "failed", "summary": "", "error": ""} for i in range(5)]
        self.assertIsNone(stall.evaluate_stall({"last_event_at": 1000.0, "tools": empty_fails}, now_ts=1010.0, cfg=cfg))

    def test_repeat_error_fallback_without_error_text(self):
        cfg = {"enabled": True, "idle_min": 0, "tool_min": 0, "repeat_count": 4}
        tools = [
            {"id": str(i), "name": "Bash", "status": "failed", "summary": "npm run test"}
            for i in range(4)
        ]
        sig = stall.evaluate_stall({"last_event_at": 1000.0, "tools": tools}, now_ts=1010.0, cfg=cfg)
        self.assertIsNotNone(sig)
        assert sig is not None
        self.assertEqual(sig.kind, "repeat_error")

    def test_stream_reader_captures_error_text(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            claude_log = root / "claude.log"
            claude_log.write_text(
                "\n".join([
                    json.dumps({
                        "type": "stream_event",
                        "event": {
                            "type": "content_block_start",
                            "index": 0,
                            "content_block": {"type": "tool_use", "id": "tu1", "name": "Bash", "input": {"command": "pytest"}},
                        },
                    }),
                    json.dumps({
                        "type": "user",
                        "message": {
                            "content": [{"type": "tool_result", "tool_use_id": "tu1", "is_error": True, "content": "exit code 1: boom"}],
                        },
                    }),
                ]) + "\n",
                encoding="utf-8",
            )
            reader = agent_stream.TurnStreamReader(claude_log, "claude", include_timestamps=True)
            reader.poll(eof=False)
            self.assertEqual(reader.tools[0]["status"], "failed")
            self.assertEqual(reader.tools[0]["error"], "exit code 1: boom")

            # Compact snapshot hides error field
            compact_reader = agent_stream.TurnStreamReader(claude_log, "claude", include_timestamps=False)
            compact_reader.poll(eof=False)
            self.assertNotIn("error", compact_reader.snapshot()["tools"][0])

            codex_log = root / "codex.log"
            long_prefix = "running test suite header " * 12
            codex_log.write_text(
                json.dumps({
                    "type": "item.completed",
                    "item": {
                        "id": "c1",
                        "type": "command_execution",
                        "command": "make",
                        "exit_code": 2,
                        "aggregated_output": f"{long_prefix}FAIL: missing target alpha",
                    },
                }) + "\n",
                encoding="utf-8",
            )
            c_reader = agent_stream.TurnStreamReader(codex_log, "codex", include_timestamps=True)
            c_reader.poll(eof=False)
            self.assertEqual(c_reader.tools[0]["status"], "failed")
            self.assertTrue(c_reader.tools[0]["error"].endswith("FAIL: missing target alpha"))

            agy_log = root / "agy.log"
            Path(f"{agy_log}.stream.jsonl").write_text(
                json.dumps({
                    "event": "step_update",
                    "step_update": {
                        "step_type": "tool",
                        "step_index": 1,
                        "tool_call_id": "a1",
                        "tool_name": "run_command",
                        "state": "DONE",
                        "tool_info": {"call": {"CommandLine": "go test"}, "result": {"exit_code": 1, "error": "compile failed"}},
                    },
                }) + "\n",
                encoding="utf-8",
            )
            a_reader = agent_stream.TurnStreamReader(agy_log, "agy", include_timestamps=True)
            a_reader.poll(eof=False)
            self.assertEqual(a_reader.tools[0]["status"], "failed")
            self.assertEqual(a_reader.tools[0]["error"], "compile failed")

            # Event-level ISO timestamp is preserved over file mtime on cold start
            ts_log = root / "claude-ts.log"
            ts_log.write_text(
                json.dumps({
                    "timestamp": "2026-12-29T01:00:00Z",
                    "type": "stream_event",
                    "event": {
                        "type": "content_block_start",
                        "index": 0,
                        "content_block": {"type": "tool_use", "id": "tu_ts", "name": "Bash", "input": {"command": "sleep 600"}},
                    },
                }) + "\n",
                encoding="utf-8",
            )
            ts_reader = agent_stream.TurnStreamReader(ts_log, "claude", include_timestamps=True, use_mtime=True)
            ts_reader.poll(eof=False)
            self.assertEqual(ts_reader.tools[0]["started_at"], 1798506000.0)


class StallIntegrationTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.db_path = Path(tmp.name) / "tp.db"
        for p in (
            mock.patch.object(runtime, "DB_PATH", self.db_path),
            mock.patch.object(connection, "_main_connections", {}),
        ):
            p.start()
            self.addCleanup(p.stop)
        config_io.config_cache_clear()
        self.addCleanup(config_io.config_cache_clear)
        self.con = storage_db.db()
        self.addCleanup(connection.close_db, self.con)

        config_io.write_config(
            self.con,
            {
                "settings": {
                    "agent_max_min": 240,
                    "agent_max_tool_calls": 0,
                    "agent_max_tokens": 0,
                    "stall": {"enabled": True, "idle_min": 10, "tool_min": 8, "repeat_count": 4},
                },
                "project_map": {
                    "repos": {"app": {"path": "/tmp/app", "github": "org/app"}},
                    "projects": [{"id": "proj", "name": "Proj", "source": "github", "repos": [{"repo": "app", "role": "web", "default": True}]}],
                    "hidden_projects": {},
                },
            },
        )
        self.con.execute("INSERT INTO repos(name,path,github) VALUES('app','/tmp/app','org/app')")
        self.con.execute(
            "INSERT INTO project_map(project_id,project_gid,project_name,repo,role,is_default) "
            "VALUES('proj',NULL,'Proj','app','web',1)"
        )
        self.con.execute(
            "INSERT INTO tickets(gid,key,name,url,project_gid,stage,completed,assigned,first_seen,last_seen) "
            "VALUES('t1','APP-1','Fix stall','https://example.com/1',NULL,'in_progress',0,1,?,?)",
            (now(), now()),
        )
        self.con.execute(
            "INSERT INTO runs(id,ticket_gid,repo,worktree_name,worktree_path,branch,terminal,ws_status,state,origin,created_at,updated_at) "
            "VALUES(1,'t1','app','app-1','/tmp/wt/app-1','tp/app-1','123 /tmp/a.log','in-progress','active','dispatch',?,?)",
            (now(), now()),
        )
        self.con.commit()

        self.db_patch = mock.patch.object(storage_db, "db", return_value=self.con)
        self.n_db_patch = mock.patch.object(N, "db", return_value=self.con)
        self.db_patch.start()
        self.n_db_patch.start()
        self.addCleanup(self.db_patch.stop)
        self.addCleanup(self.n_db_patch.stop)
        # Ensure notifications.py sees our temp config
        self.cfg_patch = mock.patch.object(
            pr_tracking,
            "settings",
            return_value={"agent_max_min": 240, "agent_max_tool_calls": 0, "agent_max_tokens": 0, "stall": {"enabled": True, "idle_min": 10, "tool_min": 8, "repeat_count": 4}},
        )
        self.cfg_patch.start()
        self.addCleanup(self.cfg_patch.stop)
        self.layout_patch = mock.patch.object(
            N,
            "project_layout",
            return_value=[{"id": "proj", "name": "Proj", "repos": [{"name": "app"}]}],
        )
        self.layout_patch.start()
        self.addCleanup(self.layout_patch.stop)

    def test_dedup_re_alert_and_auto_clear(self):
        cfg = {"enabled": True, "idle_min": 10, "tool_min": 8, "repeat_count": 4}
        events: list[str] = []

        # First idle detection -> alerts once
        st1, alerted1 = stall.check_and_record(
            self.con,
            run_id=1,
            terminal="123 /tmp/a.log",
            snapshot={"last_event_at": 1000.0, "tools": []},
            now_ts=1700.0,
            cfg=cfg,
            on_new_stall=lambda sig, _: events.append(sig.kind),
        )
        self.assertTrue(alerted1)
        self.assertEqual(events, ["idle"])
        self.assertEqual(set(st1.keys()), {"kind", "reason", "detail", "detected_at", "terminal"})

        # Same (terminal, kind) -> suppressed
        st2, alerted2 = stall.check_and_record(
            self.con,
            run_id=1,
            terminal="123 /tmp/a.log",
            snapshot={"last_event_at": 1000.0, "tools": []},
            now_ts=1900.0,
            cfg=cfg,
            on_new_stall=lambda sig, _: events.append(sig.kind),
        )
        self.assertFalse(alerted2)
        self.assertEqual(st2["detected_at"], st1["detected_at"])
        self.assertEqual(events, ["idle"])

        # Different kind on same terminal -> alerts
        _, alerted3 = stall.check_and_record(
            self.con,
            run_id=1,
            terminal="123 /tmp/a.log",
            snapshot={
                "last_event_at": 1000.0,
                "tools": [{"id": "t1", "name": "Bash", "status": "running", "summary": "sleep", "started_at": 1000.0}],
            },
            now_ts=1900.0,
            cfg=cfg,
            on_new_stall=lambda sig, _: events.append(sig.kind),
        )
        self.assertTrue(alerted3)
        self.assertEqual(events, ["idle", "long_tool"])

        # Same kind on new terminal -> alerts
        _, alerted4 = stall.check_and_record(
            self.con,
            run_id=1,
            terminal="456 /tmp/b.log",
            snapshot={
                "last_event_at": 1000.0,
                "tools": [{"id": "t1", "name": "Bash", "status": "running", "summary": "sleep", "started_at": 1000.0}],
            },
            now_ts=1900.0,
            cfg=cfg,
            on_new_stall=lambda sig, _: events.append(sig.kind),
        )
        self.assertTrue(alerted4)
        self.assertEqual(events, ["idle", "long_tool", "long_tool"])

        # New activity resumes -> stall_state cleared
        st_clear, alerted5 = stall.check_and_record(
            self.con,
            run_id=1,
            terminal="456 /tmp/b.log",
            snapshot={"last_event_at": 1890.0, "tools": []},
            now_ts=1900.0,
            cfg=cfg,
            on_new_stall=lambda sig, _: events.append(sig.kind),
        )
        self.assertIsNone(st_clear)
        self.assertFalse(alerted5)
        self.assertIsNone(meta_get(self.con, "stall_state:1"))

    def test_agent_exits_notifies_suppresses_clears_and_respects_hard_limit(self):
        with (
            mock.patch.object(pr_tracking.R, "is_handle", return_value=True),
            mock.patch.object(pr_tracking.R, "agent_state", return_value=(True, None)),
            mock.patch.object(pr_tracking.R, "started_at", return_value=1000.0),
            mock.patch.object(pr_tracking, "_now_time", return_value=1700.0),
            mock.patch.object(
                pr_tracking.R,
                "run_activity_snapshot",
                return_value={"last_event_at": 1000.0, "started_at": 1000.0, "tools": []},
            ),
            mock.patch.object(N.web_push, "dispatch_notification") as push_mock,
            mock.patch.object(N, "settings", return_value={"notifications": {"push_min_priority": "action"}}),
        ):
            pr_tracking.agent_exits(self.con)
            pr_tracking.agent_exits(self.con)

        saved = meta_get(self.con, "stall_state:1")
        self.assertIsNotNone(saved)
        self.assertEqual(saved["kind"], "idle")

        notifs = self.con.execute("SELECT kind, priority, href FROM notifications WHERE kind='agent_stalled'").fetchall()
        self.assertEqual(len(notifs), 1)
        self.assertEqual(notifs[0]["priority"], "action")
        self.assertEqual(notifs[0]["href"], "#projects/proj/blocked/t1")
        push_mock.assert_called_once()
        self.assertEqual(push_mock.call_args.kwargs["href"], "#projects/proj/blocked/t1")

        evs = self.con.execute("SELECT kind FROM events WHERE kind='agent_stalled'").fetchall()
        self.assertEqual(len(evs), 1)

        # state() attaches stall to active run
        with (
            mock.patch.object(tickets_api, "repo_rules", return_value={}),
            mock.patch.object(tickets_api.R, "staged_pr_urls", return_value={}),
            mock.patch.object(tickets_api.R, "next_release_at") as next_rel,
            mock.patch.object(tickets_api, "settings", return_value={}),
            mock.patch.object(tickets_api.DS, "status", return_value=[]),
            mock.patch.object(tickets_api.agent_fallback, "status", return_value={}),
            mock.patch.object(tickets_api.D, "current_repo_versions", return_value={}),
        ):
            next_rel.return_value.isoformat.return_value = "2026-12-30T01:00:00+00:00"
            api_state = tickets_api._state(self.con)
        self.assertEqual(api_state["runs"][0]["stall"]["kind"], "idle")

        # ticket_history includes agent_stalled event
        hist = ticket_history.detail(self.con, "proj", "t1")
        self.assertIsNotNone(hist)
        assert hist is not None
        self.assertTrue(any(e["kind"] == "agent_stalled" for e in hist["timeline"]))

        # unread() preserves ticket detail href
        unread = N.unread()
        self.assertEqual(unread[0]["href"], "#projects/proj/blocked/t1")

        # New activity clears stall_state
        with (
            mock.patch.object(pr_tracking.R, "is_handle", return_value=True),
            mock.patch.object(pr_tracking.R, "agent_state", return_value=(True, None)),
            mock.patch.object(pr_tracking.R, "started_at", return_value=1000.0),
            mock.patch.object(pr_tracking, "_now_time", return_value=1750.0),
            mock.patch.object(
                pr_tracking.R,
                "run_activity_snapshot",
                return_value={"last_event_at": 1740.0, "started_at": 1000.0, "tools": []},
            ),
        ):
            pr_tracking.agent_exits(self.con)
        self.assertIsNone(meta_get(self.con, "stall_state:1"))

        # Hard limit stops agent and clears stall state without sending stall notification
        meta_set(self.con, "stall_state:1", {"kind": "idle", "reason": "11분 무활동", "detail": "d", "detected_at": now(), "terminal": "123 /tmp/a.log"})
        with (
            mock.patch.object(pr_tracking.R, "is_handle", return_value=True),
            mock.patch.object(pr_tracking.R, "agent_state", return_value=(True, None)),
            mock.patch.object(pr_tracking.R, "started_at", return_value=1000.0),
            mock.patch.object(pr_tracking, "_now_time", return_value=1000.0 + 241 * 60),
            mock.patch.object(pr_tracking.R, "stop") as stop_mock,
            mock.patch.object(pr_tracking.R, "last_message", return_value=""),
            mock.patch.object(pr_tracking.MU, "workspace_signal"),
        ):
            pr_tracking.agent_exits(self.con)
        stop_mock.assert_called_once()
        self.assertIsNone(meta_get(self.con, "stall_state:1"))
        notifs_after = self.con.execute("SELECT COUNT(*) FROM notifications WHERE kind='agent_stalled'").fetchone()[0]
        self.assertEqual(notifs_after, 1)

    def test_state_hides_stall_on_inactive_run(self):
        self.con.execute("UPDATE runs SET state='finished' WHERE id=1")
        meta_set(self.con, "stall_state:1", {"kind": "idle", "reason": "10분 무활동", "detail": "d", "detected_at": now(), "terminal": "123 /tmp/a.log"})
        self.con.commit()
        with (
            mock.patch.object(tickets_api, "repo_rules", return_value={}),
            mock.patch.object(tickets_api.R, "staged_pr_urls", return_value={}),
            mock.patch.object(tickets_api.R, "next_release_at") as next_rel,
            mock.patch.object(tickets_api, "settings", return_value={}),
            mock.patch.object(tickets_api.DS, "status", return_value=[]),
            mock.patch.object(tickets_api.agent_fallback, "status", return_value={}),
            mock.patch.object(tickets_api.D, "current_repo_versions", return_value={}),
        ):
            next_rel.return_value.isoformat.return_value = "2026-12-30T01:00:00+00:00"
            api_state = tickets_api._state(self.con)
        self.assertIsNone(api_state["runs"][0]["stall"])

    def test_state_hides_stall_on_non_in_progress_active_run(self):
        self.con.execute("UPDATE runs SET ws_status='todo' WHERE id=1")
        meta_set(self.con, "stall_state:1", {"kind": "idle", "reason": "10분 무활동", "detail": "d", "detected_at": now(), "terminal": "123 /tmp/a.log"})
        self.con.commit()
        with (
            mock.patch.object(tickets_api, "repo_rules", return_value={}),
            mock.patch.object(tickets_api.R, "staged_pr_urls", return_value={}),
            mock.patch.object(tickets_api.R, "next_release_at") as next_rel,
            mock.patch.object(tickets_api, "settings", return_value={}),
            mock.patch.object(tickets_api.DS, "status", return_value=[]),
            mock.patch.object(tickets_api.agent_fallback, "status", return_value={}),
            mock.patch.object(tickets_api.D, "current_repo_versions", return_value={}),
        ):
            next_rel.return_value.isoformat.return_value = "2026-12-30T01:00:00+00:00"
            api_state = tickets_api._state(self.con)
        self.assertIsNone(api_state["runs"][0]["stall"])


if __name__ == "__main__":
    unittest.main()
