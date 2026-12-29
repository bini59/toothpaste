"""Tests for TOOTHPASTE-681 mid-flight intervention (pause, steer, resume, switch-agent, v4->v5 migration)."""
from __future__ import annotations

import json
import sqlite3
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from ticket_pilot import agent_fallback, pipeline, pr_tracking, review, stall, ticket_history
from ticket_pilot.domain import BlockReason, RunState, Stage, WorkspaceStatus, sql_check_in
from ticket_pilot.http_api import routes
from ticket_pilot.storage import migrations, schema
from ticket_pilot.storage.records import is_run_transitioning, mark_run_transitioning, meta_set, run_transition_key


def _make_db(tmp: Path) -> Path:
    path = tmp / "tp.db"
    con = sqlite3.connect(str(path))
    con.row_factory = sqlite3.Row
    con.executescript(schema.SCHEMA)
    migrations.migrate_schema(con, lambda _c: None)
    con.commit()
    con.close()
    return path


def _seed_ticket(con: sqlite3.Connection, *, gid="g1", key="TP-681", stage=Stage.IN_PROGRESS,
                 block_reason=None, ws_status=WorkspaceStatus.IN_PROGRESS, terminal="12345 /tmp/fake.log",
                 worktree_path="/tmp/wt", branch="tp/tp-681", agent_json=None) -> int:
    con.execute(
        "INSERT OR IGNORE INTO repos(name, path, github, description) VALUES('app', '/tmp/app', 'o/app', '')"
    )
    con.execute(
        "INSERT INTO tickets(gid, key, name, url, project_gid, project_name, has_tag, stage, skip, completed, assigned) "
        "VALUES(?, ?, 'Test Ticket', 'https://example.com/1', 'p1', 'Proj', 1, ?, 0, 0, 1)",
        (gid, key, stage),
    )
    cur = con.execute(
        "INSERT INTO runs(ticket_gid, repo, worktree_name, worktree_path, branch, terminal, ws_status, ws_comment, "
        "block_reason, state, origin, created_at, updated_at, agent_json) "
        "VALUES(?, 'app', 'tp-681', ?, ?, ?, ?, '', ?, ?, 'dispatch', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z', ?)",
        (gid, worktree_path, branch, terminal, ws_status, block_reason, RunState.ACTIVE, agent_json),
    )
    con.commit()
    return int(cur.lastrowid)


class InterventionTests(unittest.TestCase):
    def _open_con(self, path: Path) -> sqlite3.Connection:
        con = sqlite3.connect(str(path))
        con.row_factory = sqlite3.Row
        return con

    def test_system_events_and_routes(self):
        self.assertTrue({"pause", "steer", "agent_switch"} <= ticket_history.SYSTEM_EVENTS)
        for p in ("/api/tickets/pause", "/api/tickets/steer", "/api/tickets/resume", "/api/tickets/switch-agent"):
            self.assertIsNotNone(routes.match("POST", p), f"missing route {p}")

    def test_pause_stops_agent_sets_paused_and_clears_stall(self):
        with tempfile.TemporaryDirectory() as td:
            db_path = _make_db(Path(td))
            with self._open_con(db_path) as con:
                run_id = _seed_ticket(con)
                meta_set(con, stall.state_key(run_id), {
                    "reason": "idle", "detail": "no output", "detected_at": "2026-01-01T00:10:00Z", "terminal": "12345 /tmp/fake.log"
                })
                con.commit()

            with (
                mock.patch.object(pipeline, "db", side_effect=lambda: self._open_con(db_path)),
                mock.patch.object(pipeline.R, "is_handle", return_value=True),
                mock.patch.object(pipeline.R, "stop", return_value=True) as m_stop,
                mock.patch.object(pipeline.wake, "notify") as m_wake,
            ):
                res = pipeline.pause("g1")

            self.assertTrue(res["ok"])
            self.assertTrue(res["stopped"])
            m_stop.assert_called_once_with("12345 /tmp/fake.log")
            m_wake.assert_called_once()
            with self._open_con(db_path) as con:
                run = con.execute("SELECT ws_status, block_reason, ws_comment FROM runs WHERE id=?", (run_id,)).fetchone()
                ticket = con.execute("SELECT stage FROM tickets WHERE gid='g1'").fetchone()
                ev = con.execute("SELECT kind FROM events WHERE ticket_gid='g1' AND kind='pause'").fetchone()
                self.assertEqual(run["ws_status"], WorkspaceStatus.TODO)
                self.assertEqual(run["block_reason"], BlockReason.PAUSED)
                self.assertEqual(run["ws_comment"], "일시정지됨")
                self.assertEqual(ticket["stage"], Stage.BLOCKED)
                self.assertIsNotNone(ev)
                self.assertEqual(stall.load_all_states(con), {})

    def test_steer_resumes_existing_session_when_available(self):
        with tempfile.TemporaryDirectory() as td:
            db_path = _make_db(Path(td))
            with self._open_con(db_path) as con:
                run_id = _seed_ticket(con)

            with (
                mock.patch.object(pipeline, "db", side_effect=lambda: self._open_con(db_path)),
                mock.patch.object(pipeline.R, "is_handle", return_value=True),
                mock.patch.object(pipeline.R, "running", return_value=True),
                mock.patch.object(pipeline.R, "stop", return_value=True),
                mock.patch.object(pipeline.R, "session", return_value=("claude", "sess-123")),
                mock.patch.object(review, "resolve_run_agent_tool", return_value="claude"),
                mock.patch.object(review, "relaunch", return_value="99999 /tmp/new.log") as m_relaunch,
            ):
                res = pipeline.steer("g1", "테스트를 먼저 고쳐 주세요")

            self.assertEqual(res["mode"], "session_resume")
            self.assertEqual(res["terminal"], "99999 /tmp/new.log")
            self.assertEqual(m_relaunch.call_args.kwargs["resume"], "sess-123")
            with self._open_con(db_path) as con:
                run = con.execute("SELECT terminal, ws_status, block_reason FROM runs WHERE id=?", (run_id,)).fetchone()
                ev = con.execute("SELECT kind FROM events WHERE ticket_gid='g1' ORDER BY id DESC LIMIT 1").fetchone()
                self.assertEqual(run["terminal"], "99999 /tmp/new.log")
                self.assertEqual(run["ws_status"], WorkspaceStatus.IN_PROGRESS)
                self.assertIsNone(run["block_reason"])
                self.assertEqual(ev["kind"], "steer")

    def test_steer_falls_back_to_handoff_brief_when_resume_fails(self):
        with tempfile.TemporaryDirectory() as td:
            db_path = _make_db(Path(td))
            with self._open_con(db_path) as con:
                _seed_ticket(con)

            calls = []

            def fake_relaunch(con, r, brief, tag, **kwargs):
                calls.append((brief, kwargs.get("resume")))
                if kwargs.get("resume"):
                    raise RuntimeError("session expired")
                return "88888 /tmp/fallback.log"

            with (
                mock.patch.object(pipeline, "db", side_effect=lambda: self._open_con(db_path)),
                mock.patch.object(pipeline.R, "is_handle", return_value=True),
                mock.patch.object(pipeline.R, "running", return_value=False),
                mock.patch.object(pipeline.R, "session", return_value=("claude", "sess-old")),
                mock.patch.object(review, "resolve_run_agent_tool", return_value="claude"),
                mock.patch.object(review, "relaunch", side_effect=fake_relaunch),
                mock.patch.object(review, "build_steer_brief", return_value="STEER HANDOFF BRIEF") as m_brief,
            ):
                res = pipeline.steer("g1", "방향을 바꿔 주세요")

            self.assertEqual(res["mode"], "handoff")
            self.assertEqual(res["terminal"], "88888 /tmp/fallback.log")
            m_brief.assert_called_once()
            self.assertEqual(calls[0][1], "sess-old")
            self.assertEqual(calls[1], ("STEER HANDOFF BRIEF", None))

    def test_resume_only_allows_paused_tickets(self):
        with tempfile.TemporaryDirectory() as td:
            db_path = _make_db(Path(td))
            with self._open_con(db_path) as con:
                _seed_ticket(con, gid="p1", key="TP-1", stage=Stage.BLOCKED,
                             ws_status=WorkspaceStatus.TODO, block_reason=BlockReason.PAUSED)
                _seed_ticket(con, gid="b1", key="TP-2", stage=Stage.BLOCKED,
                             ws_status=WorkspaceStatus.TODO, block_reason=BlockReason.BLOCKED)

            with (
                mock.patch.object(pipeline, "db", side_effect=lambda: self._open_con(db_path)),
                mock.patch.object(pipeline.wake, "notify") as m_wake,
            ):
                with self.assertRaises(pipeline.InterventionError) as ctx:
                    pipeline.resume("b1")
                self.assertEqual(ctx.exception.status, 409)

                res = pipeline.resume("p1")
                self.assertTrue(res["ok"])
                m_wake.assert_called_once()

            with self._open_con(db_path) as con:
                row = con.execute("SELECT reply FROM tickets WHERE gid='p1'").fetchone()
                self.assertEqual(row["reply"], pipeline.DEFAULT_RESUME_TEXT)

    def test_switch_agent_persists_manual_flag_and_overrides_repo_default(self):
        with tempfile.TemporaryDirectory() as td:
            db_path = _make_db(Path(td))
            with self._open_con(db_path) as con:
                run_id = _seed_ticket(con, stage=Stage.IN_PROGRESS, agent_json=json.dumps({"tool": "claude"}))

            with (
                mock.patch.object(pipeline, "db", side_effect=lambda: self._open_con(db_path)),
                mock.patch.object(pipeline.R, "is_handle", return_value=True),
                mock.patch.object(pipeline.R, "running", return_value=True),
                mock.patch.object(pipeline.R, "stop", return_value=True),
                mock.patch.object(pipeline.R, "session", return_value=("claude", "s1")),
                mock.patch.object(review, "build_handoff_brief", return_value="HANDOFF BRIEF"),
                mock.patch.object(review, "relaunch", return_value="77777 /tmp/codex.log"),
            ):
                res = pipeline.switch_agent("g1", {"tool": "codex", "model": "gpt-5"}, "인계 메모")

            self.assertTrue(res["ok"])
            self.assertTrue(res["agent"]["manual"])
            self.assertEqual(res["agent"]["tool"], "codex")
            with self._open_con(db_path) as con:
                run = con.execute("SELECT * FROM runs WHERE id=?", (run_id,)).fetchone()
                stored = json.loads(run["agent_json"])
                self.assertTrue(stored["manual"])
                self.assertEqual(stored["tool"], "codex")
                ev = con.execute("SELECT kind FROM events WHERE ticket_gid='g1' ORDER BY id DESC LIMIT 1").fetchone()
                self.assertEqual(ev["kind"], "agent_switch")

                # Verify review.relaunch honors manual=True over repo default agent override.
                fake_sel = agent_fallback.AgentSelection(
                    agent={"tool": "codex", "model": "gpt-5"},
                    tool="codex", from_pool=False, switched=False, switched_from=None,
                    reason=None, exhausted=False, earliest_reset=None,
                )
                with (
                    mock.patch.object(review.R, "repo_extra", return_value={"agent": {"tool": "claude"}}),
                    mock.patch.object(review.agent_fallback, "select_agent", return_value=fake_sel) as m_sel,
                    mock.patch.object(review.R, "running", return_value=False),
                    mock.patch.object(review.R, "launch", return_value="77778 /tmp/codex2.log"),
                ):
                    handle = review.relaunch(con, run, "brief", "tag")
                self.assertEqual(handle, "77778 /tmp/codex2.log")
                self.assertIsNone(m_sel.call_args.kwargs["conf"])
                self.assertEqual(m_sel.call_args.kwargs["pinned"]["tool"], "codex")

    def test_migration_v4_to_v5_allows_paused_block_reason(self):
        with tempfile.TemporaryDirectory() as td:
            path = Path(td) / "v4.db"
            con = sqlite3.connect(str(path))
            con.row_factory = sqlite3.Row
            con.executescript(schema.SCHEMA)
            # Simulate a v4 runs table whose CHECK constraint excludes 'paused'.
            old_values = [b.value for b in BlockReason if b != BlockReason.PAUSED]
            old_check = "CHECK (block_reason IS NULL OR block_reason IN (" + ",".join(f"'{v}'" for v in old_values) + "))"
            new_check = sql_check_in("block_reason", BlockReason)
            runs_sql = con.execute("SELECT sql FROM sqlite_master WHERE type='table' AND name='runs'").fetchone()[0]
            self.assertIn(new_check, runs_sql)
            con.execute("DROP TABLE runs")
            con.execute(runs_sql.replace(new_check, old_check))
            con.execute("PRAGMA user_version = 4")
            con.commit()

            with self.assertRaises(sqlite3.IntegrityError):
                con.execute("INSERT INTO runs(block_reason) VALUES('paused')")

            migrations.migrate_schema(con, lambda _c: None)
            self.assertEqual(con.execute("PRAGMA user_version").fetchone()[0], 5)
            con.execute("INSERT INTO runs(block_reason) VALUES('paused')")
            con.commit()
            con.close()

    def test_steer_and_switch_mark_transitioning_without_early_stop(self):
        with tempfile.TemporaryDirectory() as td:
            db_path = _make_db(Path(td))
            with self._open_con(db_path) as con:
                run_id = _seed_ticket(con)

            seen_transition = []

            def fake_relaunch(con, r, brief, tag, **kwargs):
                seen_transition.append((tag, is_run_transitioning(con, run_id)))
                return "99999 /tmp/new.log"

            with (
                mock.patch.object(pipeline, "db", side_effect=lambda: self._open_con(db_path)),
                mock.patch.object(pipeline.R, "is_handle", return_value=True),
                mock.patch.object(pipeline.R, "running", return_value=True),
                mock.patch.object(pipeline.R, "stop") as m_stop,
                mock.patch.object(pipeline.R, "session", return_value=("claude", "sess-123")),
                mock.patch.object(review, "resolve_run_agent_tool", return_value="claude"),
                mock.patch.object(review, "build_handoff_brief", return_value="HANDOFF BRIEF"),
                mock.patch.object(review, "relaunch", side_effect=fake_relaunch),
            ):
                pipeline.steer("g1", "계속 진행")
                pipeline.switch_agent("g1", {"tool": "codex", "model": "gpt-5"}, "전환")

            m_stop.assert_not_called()
            self.assertEqual(seen_transition, [("tp-681-steer", True), ("tp-681-handoff", True)])
            with self._open_con(db_path) as con:
                self.assertFalse(is_run_transitioning(con, run_id))
                row = con.execute("SELECT v FROM meta WHERE k=?", (run_transition_key(run_id),)).fetchone()
                self.assertIsNone(row)

    def test_agent_exits_skips_transitioning_run_and_respects_ttl(self):
        with tempfile.TemporaryDirectory() as td:
            db_path = _make_db(Path(td))
            with self._open_con(db_path) as con:
                run_id = _seed_ticket(con)
                mark_run_transitioning(con, run_id, now_ts=1_000.0)
                con.commit()

            with (
                self._open_con(db_path) as con,
                mock.patch.object(pr_tracking, "settings", return_value={}),
                mock.patch.object(pr_tracking, "_now_time", return_value=1_050.0),
                mock.patch.object(pr_tracking.R, "is_handle", return_value=True),
                mock.patch.object(pr_tracking.R, "agent_state", return_value=(False, 137)) as m_state,
            ):
                pr_tracking.agent_exits(con, run_ids=[run_id])
                m_state.assert_not_called()
                row = con.execute("SELECT ws_status FROM runs WHERE id=?", (run_id,)).fetchone()
                self.assertEqual(row["ws_status"], WorkspaceStatus.IN_PROGRESS)

            with (
                self._open_con(db_path) as con,
                mock.patch.object(pr_tracking, "settings", return_value={}),
                mock.patch.object(pr_tracking, "_now_time", return_value=2_000.0),
                mock.patch.object(pr_tracking.R, "is_handle", return_value=True),
                mock.patch.object(pr_tracking.R, "agent_state", return_value=(False, 137)) as m_state,
            ):
                pr_tracking.agent_exits(con, run_ids=[run_id])
                m_state.assert_called_once()

    def test_steer_keeps_running_agent_if_relaunch_returns_none_before_stop(self):
        with tempfile.TemporaryDirectory() as td:
            db_path = _make_db(Path(td))
            with self._open_con(db_path) as con:
                run_id = _seed_ticket(con)

            with (
                mock.patch.object(pipeline, "db", side_effect=lambda: self._open_con(db_path)),
                mock.patch.object(pipeline.R, "is_handle", return_value=True),
                mock.patch.object(pipeline.R, "running", return_value=True),
                mock.patch.object(pipeline.R, "session", return_value=("claude", None)),
                mock.patch.object(review, "build_steer_brief", return_value="BRIEF"),
                mock.patch.object(review, "relaunch", return_value=None),
            ):
                with self.assertRaises(pipeline.InterventionError) as ctx:
                    pipeline.steer("g1", "새 지시")
                self.assertEqual(ctx.exception.status, 503)

            with self._open_con(db_path) as con:
                run = con.execute("SELECT ws_status, block_reason FROM runs WHERE id=?", (run_id,)).fetchone()
                self.assertEqual(run["ws_status"], WorkspaceStatus.IN_PROGRESS)
                self.assertIsNone(run["block_reason"])
                self.assertFalse(is_run_transitioning(con, run_id))


if __name__ == "__main__":
    unittest.main()
