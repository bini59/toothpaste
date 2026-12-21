"""Unit tests for cross-provider agent fallback (TOOTHPASTE-491)."""
from __future__ import annotations

import json
import os
import tempfile
import unittest
from datetime import datetime, timedelta, timezone
from pathlib import Path
from unittest import mock

from ticket_pilot import agent_fallback, automation, chat, config, config_runtime, pr_tracking, runner, tick
from ticket_pilot.http_api import routes, settings as api_settings, tickets as api_tickets
from ticket_pilot.storage import config_io, connection, db as storage_db
from ticket_pilot.storage.records import meta_set, now


class _FakeReq:
    def __init__(self, actor: str = "tester", admin: bool = True):
        self.actor = actor
        self.admin = admin
        self.status: int | None = None
        self.payload: dict | None = None

    def _send(self, status: int, payload: dict, headers=None):
        self.status = status
        self.payload = payload
        return status, payload


class AgentFallbackTest(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory()
        self.tmp_dir = Path(self._tmp.name).resolve()
        self.db_path = self.tmp_dir / "tp.db"
        self.logs_dir = self.tmp_dir / "logs"
        self.logs_dir.mkdir(parents=True, exist_ok=True)
        self._env_patch = mock.patch.dict(os.environ, {"TP_DB": str(self.db_path), "TP_ASANA_FIXTURE": "1"})
        self._env_patch.start()
        self._db_patch = mock.patch("ticket_pilot.runtime.DB_PATH", self.db_path)
        self._db_patch.start()
        config_io.config_cache_clear()
        agent_fallback.clear_availability_cache()
        self.con = storage_db.db()

    def tearDown(self) -> None:
        try:
            connection.close_db(self.con)
        finally:
            self._db_patch.stop()
            self._env_patch.stop()
            config_io.config_cache_clear()
            agent_fallback.clear_availability_cache()
            self._tmp.cleanup()

    def _enable_fallback(
        self,
        *,
        enabled: bool = True,
        order: list[str] | None = None,
        utilization_threshold: int = 98,
        cooldown_minutes: int = 30,
    ) -> None:
        config.set_path(
            "global.agent_fallback",
            {
                "enabled": enabled,
                "order": order if order is not None else ["claude", "codex", "agy"],
                "utilization_threshold": utilization_threshold,
                "cooldown_minutes": cooldown_minutes,
            },
            actor="test",
        )

    def _fake_handle(self, name: str, *, agent: str, exit_code: int, err_text: str = "", log_text: str = "", prompt: str = "do work") -> str:
        log = self.logs_dir / f"{name}.log"
        log.write_text(log_text, encoding="utf-8")
        Path(f"{log}.err").write_text(err_text, encoding="utf-8")
        Path(f"{log}.exit").write_text(f"{exit_code}\n", encoding="utf-8")
        Path(f"{log}.json").write_text(json.dumps({"agent": agent, "started": 1700000000.0}), encoding="utf-8")
        log.with_suffix(".prompt.md").write_text(prompt, encoding="utf-8")
        return f"999999 {log}"

    def test_defaults_disabled_and_config_validation(self) -> None:
        cfg = config_runtime.agent_fallback_config()
        self.assertFalse(cfg["enabled"])
        self.assertEqual(cfg["order"], ["claude", "codex", "agy"])
        self.assertEqual(cfg["utilization_threshold"], 98)
        self.assertEqual(cfg["cooldown_minutes"], 30)

        doc = config.current(self.con)
        # Duplicate provider rejected
        bad_dup = json.loads(json.dumps(doc))
        bad_dup["settings"]["agent_fallback"]["order"] = ["claude", "claude"]
        self.assertTrue(any("중복" in e for e in config.validate(bad_dup, doc)))

        # Unknown provider rejected
        bad_prov = json.loads(json.dumps(doc))
        bad_prov["settings"]["agent_fallback"]["order"] = ["claude", "unknown"]
        self.assertTrue(any("agent_fallback.order" in e for e in config.validate(bad_prov, doc)))

        # Out-of-range threshold rejected
        for bad_val in (49, 101, True):
            bad_th = json.loads(json.dumps(doc))
            bad_th["settings"]["agent_fallback"]["utilization_threshold"] = bad_val
            self.assertTrue(any("utilization_threshold" in e for e in config.validate(bad_th, doc)))

        # Out-of-range cooldown_minutes rejected
        for bad_val in (4, 721, False):
            bad_cd = json.loads(json.dumps(doc))
            bad_cd["settings"]["agent_fallback"]["cooldown_minutes"] = bad_val
            self.assertTrue(any("cooldown_minutes" in e for e in config.validate(bad_cd, doc)))

        # Valid update succeeds via config.set_path
        self._enable_fallback(enabled=True, order=["codex", "claude"], utilization_threshold=90, cooldown_minutes=45)
        updated = config_runtime.agent_fallback_config()
        self.assertTrue(updated["enabled"])
        self.assertEqual(updated["order"], ["codex", "claude"])
        self.assertEqual(updated["utilization_threshold"], 90)
        self.assertEqual(updated["cooldown_minutes"], 45)

    def test_disabled_behavior_unchanged(self) -> None:
        t0 = datetime(2026, 12, 17, 1, 0, 0, tzinfo=timezone.utc)
        agent_fallback.set_cooldown(self.con, "claude", reason="rate_limit", cooldown_minutes=30, now_dt=t0)
        meta_set(self.con, "claude_usage", {"five_hour": {"utilization": 100.0, "resets_at": "2026-12-17T06:00:00+00:00"}})
        self.con.commit()

        called = False

        def _avail() -> set[str]:
            nonlocal called
            called = True
            return {"claude", "codex"}

        dec = agent_fallback.select_provider(self.con, "claude", availability_fn=_avail, now_dt=t0)
        self.assertEqual(dec.provider, "claude")
        self.assertFalse(dec.switched)
        self.assertFalse(dec.exhausted)
        self.assertFalse(called)

    def test_cooldown_lifecycle_and_auto_recovery(self) -> None:
        self._enable_fallback(enabled=True, cooldown_minutes=30)
        t0 = datetime(2026, 12, 17, 1, 0, 0, tzinfo=timezone.utc)
        rec = agent_fallback.set_cooldown(self.con, "claude", reason="http_429", now_dt=t0)
        self.assertEqual(rec["until"], "2026-12-17T01:30:00+00:00")

        # Active before expiry
        dec = agent_fallback.select_provider(
            self.con, "claude", availability_fn=lambda: {"claude", "codex"}, now_dt=t0 + timedelta(minutes=10)
        )
        self.assertTrue(dec.switched)
        self.assertEqual(dec.provider, "codex")

        # Auto-recovers after until passes
        dec_after = agent_fallback.select_provider(
            self.con, "claude", availability_fn=lambda: {"claude", "codex"}, now_dt=t0 + timedelta(minutes=31)
        )
        self.assertFalse(dec_after.switched)
        self.assertEqual(dec_after.provider, "claude")
        self.assertEqual(agent_fallback.get_cooldowns(self.con, now_dt=t0 + timedelta(minutes=31)), {})

    def test_preflight_usage_threshold_claude_and_codex(self) -> None:
        self._enable_fallback(enabled=True, order=["claude", "codex", "agy"], utilization_threshold=95)
        t0 = datetime(2026, 12, 17, 1, 0, 0, tzinfo=timezone.utc)

        # Claude five_hour >= 95 -> switches to codex
        meta_set(
            self.con,
            "claude_usage",
            {"five_hour": {"utilization": 96.0, "resets_at": "2026-12-17T04:00:00+00:00"}},
        )
        dec = agent_fallback.select_provider(
            self.con, "claude", availability_fn=lambda: {"claude", "codex", "agy"}, now_dt=t0
        )
        self.assertTrue(dec.switched)
        self.assertEqual(dec.provider, "codex")
        self.assertIn("five_hour=96.0%", dec.reason or "")

        # Codex buckets remainingPercent=2 (98% used) -> skips codex and picks agy
        reset_ts = int((t0 + timedelta(hours=2)).timestamp())
        meta_set(
            self.con,
            "codex_usage",
            {"buckets": [{"id": "codex", "windows": [{"window": "primary", "remainingPercent": 2.0, "resetAt": reset_ts}]}]},
        )
        dec2 = agent_fallback.select_provider(
            self.con, "claude", availability_fn=lambda: {"claude", "codex", "agy"}, now_dt=t0
        )
        self.assertTrue(dec2.switched)
        self.assertEqual(dec2.provider, "agy")

        # All providers exhausted -> returns exhausted=True with earliest resets_at (codex at +2h < claude at +3h)
        agent_fallback.set_cooldown(self.con, "agy", until=t0 + timedelta(hours=4), reason="rate_limit", now_dt=t0)
        dec3 = agent_fallback.select_provider(
            self.con, "claude", availability_fn=lambda: {"claude", "codex", "agy"}, now_dt=t0
        )
        self.assertTrue(dec3.exhausted)
        self.assertIsNone(dec3.provider)
        self.assertEqual(dec3.earliest_reset, (t0 + timedelta(hours=2)).isoformat(timespec="seconds"))

    def test_rate_limit_detection_and_reset_parsing(self) -> None:
        t0 = datetime(2026, 12, 17, 1, 0, 0, tzinfo=timezone.utc)
        hit, code, reset = agent_fallback.detect_rate_limit_text(
            "Error: You've hit your usage limit. Resets at 2026-12-17T05:30:00Z", now_dt=t0
        )
        self.assertTrue(hit)
        self.assertIsNotNone(code)
        self.assertEqual(reset, datetime(2026, 12, 17, 5, 30, 0, tzinfo=timezone.utc))

        hit2, _, reset2 = agent_fallback.detect_rate_limit_text(
            "HTTP 429 Too Many Requests: try again in 20 minutes", now_dt=t0
        )
        self.assertTrue(hit2)
        self.assertEqual(reset2, t0 + timedelta(minutes=20))

        hit3, _, _ = agent_fallback.detect_rate_limit_text("SyntaxError: invalid syntax on line 42", now_dt=t0)
        self.assertFalse(hit3)

    def test_ticket_reactive_fallback_and_exhaustion(self) -> None:
        self._enable_fallback(enabled=True, order=["claude", "codex"], cooldown_minutes=30)
        wt_dir = self.tmp_dir / "wt"
        wt_dir.mkdir()
        h1 = self._fake_handle(
            "t1-claude", agent="claude", exit_code=1,
            log_text="Error: rate limit exceeded. Try again after 25 minutes.",
            prompt="Implement feature X",
        )
        self.con.execute("INSERT INTO repos(name, path) VALUES('demo', ?)", (str(wt_dir),))
        self.con.execute("INSERT INTO tickets(gid, key, name, stage) VALUES('t1', 'DEMO-1', 'Test', 'in_progress')")
        self.con.execute(
            """INSERT INTO runs(id, ticket_gid, repo, worktree_name, worktree_path, branch, terminal, ws_status, state, origin, created_at, updated_at)
               VALUES(1, 't1', 'demo', 'demo-1', ?, 'tp/demo-1', ?, 'in-progress', 'active', 'dispatch', ?, ?)""",
            (str(wt_dir), h1, now(), now()),
        )
        self.con.commit()

        h2 = self._fake_handle(
            "t1-codex", agent="codex", exit_code=1,
            log_text="HTTP 429 Too Many Requests: quota exceeded",
            prompt="Implement feature X",
        )
        with (
            mock.patch.object(agent_fallback, "available_providers", return_value={"claude", "codex"}),
            mock.patch.object(runner, "launch", return_value=h2) as launch_mock,
        ):
            pr_tracking.agent_exits(self.con)
            self.con.commit()

        launch_mock.assert_called_once()
        self.assertEqual(launch_mock.call_args.kwargs["agent"], {"tool": "codex"})
        run_row = self.con.execute("SELECT terminal, ws_status FROM runs WHERE id=1").fetchone()
        self.assertEqual(run_row["terminal"], h2)
        self.assertEqual(run_row["ws_status"], "in-progress")
        self.assertIn("claude", agent_fallback.get_cooldowns(self.con))
        fb_ev = self.con.execute("SELECT message FROM events WHERE kind='agent_fallback'").fetchone()
        self.assertIsNotNone(fb_ev)
        self.assertIn("claude -> codex", fb_ev["message"])

        # Second failure (codex also hits rate limit): all providers exhausted -> stops retrying and marks BLOCKED
        with (
            mock.patch.object(agent_fallback, "available_providers", return_value={"claude", "codex"}),
            mock.patch.object(runner, "launch") as launch_mock2,
        ):
            pr_tracking.agent_exits(self.con)
            self.con.commit()

        launch_mock2.assert_not_called()
        run_row2 = self.con.execute("SELECT ws_status, ws_comment FROM runs WHERE id=1").fetchone()
        self.assertEqual(run_row2["ws_status"], "todo")
        self.assertIn("가장 빠른 복귀 시각", run_row2["ws_comment"])

    def test_automation_reactive_fallback(self) -> None:
        self._enable_fallback(enabled=True, order=["claude", "codex"], cooldown_minutes=30)
        h1 = self._fake_handle(
            "auto-diff-1", agent="claude", exit_code=1,
            log_text="Error: you have hit your usage limit",
            prompt="Check staging diff",
        )
        h2 = self._fake_handle("auto-diff-2", agent="codex", exit_code=0, log_text="ok", prompt="Check staging diff")
        # Mark h2 as running during first reap
        Path(f"{h2.split(' ', 1)[1]}.exit").unlink()

        snapshot = {
            "automations": [{"id": "diff", "lastRunAt": "2026-12-17T00:00:00+00:00"}],
            "items": [{"automationId": "diff", "usageSummary": {"knownRuns": 1, "handle": h1, "lastRunStatus": "running"}}],
        }
        clock_now = datetime(2026, 12, 17, 1, 0, 0, tzinfo=timezone.utc)

        with (
            mock.patch.object(agent_fallback, "available_providers", return_value={"claude", "codex"}),
            mock.patch.object(runner, "launch", return_value=h2) as launch_mock,
            mock.patch.object(runner, "agent_state", side_effect=[(False, 1)]),
            mock.patch.object(runner, "started_at", return_value=clock_now.timestamp()),
        ):
            new_snap, _hist = automation.advance(
                snapshot, [], only=("diff",), force=False,
                clock=lambda: clock_now, runner=runner,
                precheck=lambda _aid: 1, launch=lambda _aid, _p: h2,
                on_timeout=lambda _aid: None,
                on_failure=lambda aid, handle, ctx: tick._on_automation_failure(self.con, aid, handle, ctx),
            )
            self.con.commit()

        launch_mock.assert_called_once()
        self.assertEqual(launch_mock.call_args.kwargs["agent"], {"tool": "codex"})
        diff_item = next(i for i in new_snap["items"] if i["automationId"] == "diff")
        self.assertEqual(diff_item["usageSummary"]["handle"], h2)
        self.assertEqual(diff_item["usageSummary"]["lastRunStatus"], "running")
        self.assertEqual(diff_item["usageSummary"]["fallback_tried"], ["claude", "codex"])

        # Parallel review pre-flight exhausted preserves lastRunStatus='rate_limited'
        rev_snap, _ = automation.advance(
            {"automations": [], "items": []}, [], only=("review",), force=True,
            clock=lambda: clock_now, runner=runner,
            precheck=lambda _aid: 0,
            launch=lambda _aid, _p, _item=None: None,
            on_timeout=lambda _aid: None,
            review_max_parallel=2,
            review_targets=lambda: [{"pr_url": "https://github.com/o/r/pull/1", "head_sha": "abc"}],
        )
        rev_item = next(i for i in rev_snap["items"] if i["automationId"] == "review")
        self.assertEqual(rev_item["usageSummary"]["lastRunStatus"], "rate_limited")

    def test_chat_provider_switch_resets_session_and_injects_handoff(self) -> None:
        self._enable_fallback(enabled=True, order=["claude", "codex"], cooldown_minutes=30)
        repo_dir = self.tmp_dir / "repo"
        repo_dir.mkdir()
        config.update_many(
            [
                {"scope": "repo.demo", "value": {"path": str(repo_dir), "agent": {"tool": "claude"}}},
                {"scope": "project.demo", "value": {"name": "Demo", "source": "none", "repos": [{"repo": "demo", "role": "app", "default": True}]}},
            ],
            actor="test",
        )
        ident = chat.create("demo", "demo", agent={"tool": "claude"})
        self.con.execute(
            "UPDATE chat_conversations SET tool='claude', session='sess-abc' WHERE id=?",
            (ident,),
        )
        self.con.execute(
            "INSERT INTO chat_messages(conversation_id, role, text, ts, failed) VALUES(?, 'user', 'We chose SQLite for storage', ?, 0)",
            (ident, now()),
        )
        self.con.execute(
            "INSERT INTO chat_messages(conversation_id, role, text, ts, failed) VALUES(?, 'assistant', 'Understood, using SQLite.', ?, 0)",
            (ident, now()),
        )
        # Put claude in cooldown so pre-flight switches to codex
        agent_fallback.set_cooldown(self.con, "claude", reason="rate_limit", cooldown_minutes=30)
        self.con.commit()

        launched_prompts: list[str] = []

        def _fake_launch(cwd, prompt_text, tag, **kwargs):
            launched_prompts.append(prompt_text)
            self.assertIsNone(kwargs.get("resume"))
            self.assertEqual(kwargs.get("agent"), {"tool": "codex"})
            return self._fake_handle("chat-codex", agent="codex", exit_code=0, log_text="Sure, continuing with SQLite.")

        with (
            mock.patch.object(agent_fallback, "available_providers", return_value={"claude", "codex"}),
            mock.patch.object(runner, "launch", side_effect=_fake_launch),
        ):
            turn_id = chat.send(ident, "Now add the migration")

        self.assertIsInstance(turn_id, int)
        self.assertEqual(len(launched_prompts), 1)
        self.assertIn("Earlier conversation handoff", launched_prompts[0])
        self.assertIn("We chose SQLite for storage", launched_prompts[0])
        self.assertIn("Understood, using SQLite.", launched_prompts[0])
        self.assertIn("Now add the migration", launched_prompts[0])
        conv = self.con.execute("SELECT tool, session FROM chat_conversations WHERE id=?", (ident,)).fetchone()
        self.assertEqual(conv["tool"], "codex")
        self.assertIsNone(conv["session"])
        fb_ev = self.con.execute("SELECT message FROM events WHERE kind='agent_fallback'").fetchone()
        self.assertIsNotNone(fb_ev)
        self.assertIn("claude -> codex", fb_ev["message"])

    def test_chat_reactive_fallback_on_rate_limit_failure(self) -> None:
        self._enable_fallback(enabled=True, order=["claude", "codex"], cooldown_minutes=30)
        repo_dir = self.tmp_dir / "repo2"
        repo_dir.mkdir()
        config.update_many(
            [
                {"scope": "repo.demo2", "value": {"path": str(repo_dir), "agent": {"tool": "claude"}}},
                {"scope": "project.demo2", "value": {"name": "Demo2", "source": "none", "repos": [{"repo": "demo2", "role": "app", "default": True}]}},
            ],
            actor="test",
        )
        ident = chat.create("demo2", "demo2")
        self.con.execute("UPDATE chat_conversations SET tool='claude', session='sess-1' WHERE id=?", (ident,))
        self.con.execute(
            "INSERT INTO chat_messages(conversation_id, role, text, ts, failed) VALUES(?, 'user', 'Earlier context', ?, 0)",
            (ident, now()),
        )
        self.con.execute(
            "INSERT INTO chat_messages(conversation_id, role, text, ts, failed) VALUES(?, 'assistant', 'Got it', ?, 0)",
            (ident, now()),
        )
        self.con.execute(
            "INSERT INTO chat_messages(conversation_id, role, text, ts, failed) VALUES(?, 'user', 'Next step please', ?, 0)",
            (ident, now()),
        )
        h_fail = self._fake_handle(
            "chat-fail", agent="claude", exit_code=1,
            err_text="Error 429: rate limit exceeded",
            prompt="Next step please",
        )
        self.con.execute(
            "INSERT INTO chat_messages(conversation_id, role, ts, handle) VALUES(?, 'assistant', ?, ?)",
            (ident, now(), h_fail),
        )
        turn_id = self.con.execute("SELECT last_insert_rowid()").fetchone()[0]
        self.con.commit()

        h_retry = self._fake_handle("chat-retry", agent="codex", exit_code=0, log_text="Done by codex")
        Path(f"{h_retry.split(' ', 1)[1]}.exit").unlink()  # still running after relaunch

        captured_prompts: list[str] = []

        def _fake_launch(cwd, prompt_text, tag, **kwargs):
            captured_prompts.append(prompt_text)
            self.assertEqual(kwargs.get("agent"), {"tool": "codex"})
            self.assertIsNone(kwargs.get("resume"))
            return h_retry

        row = self.con.execute("SELECT * FROM chat_messages WHERE id=?", (turn_id,)).fetchone()
        with (
            mock.patch.object(agent_fallback, "available_providers", return_value={"claude", "codex"}),
            mock.patch.object(runner, "launch", side_effect=_fake_launch),
        ):
            chat._finalize(self.con, row)
            self.con.commit()

        self.assertEqual(len(captured_prompts), 1)
        self.assertIn("Earlier context", captured_prompts[0])
        self.assertIn("Next step please", captured_prompts[0])
        updated_msg = self.con.execute("SELECT handle, text FROM chat_messages WHERE id=?", (turn_id,)).fetchone()
        self.assertEqual(updated_msg["handle"], h_retry)
        self.assertIsNone(updated_msg["text"])
        conv = self.con.execute("SELECT tool, session FROM chat_conversations WHERE id=?", (ident,)).fetchone()
        self.assertEqual(conv["tool"], "codex")
        self.assertIsNone(conv["session"])
        self.assertIn("claude", agent_fallback.get_cooldowns(self.con))

    def test_status_api_and_clear_endpoint(self) -> None:
        self.assertIsNotNone(routes.match("POST", "/api/agent-fallback/clear"))
        agent_fallback.set_cooldown(self.con, "claude", reason="http_429", cooldown_minutes=30)
        agent_fallback.set_cooldown(self.con, "codex", reason="usage_limit", cooldown_minutes=30)
        self.con.commit()

        st = api_tickets._state(self.con)
        self.assertIn("agent_fallback", st["meta"])
        self.assertIn("claude", st["meta"]["agent_fallback"]["cooldowns"])
        self.assertIn("codex", st["meta"]["agent_fallback"]["cooldowns"])

        cfg_state = config.api_state()
        self.assertIn("agent_fallback", cfg_state)
        self.assertIn("claude", cfg_state["agent_fallback"]["cooldowns"])

        # Clear invalid provider -> 400
        req_bad = _FakeReq()
        api_settings.post_agent_fallback_clear(req_bad, {"provider": "bad"})
        self.assertEqual(req_bad.status, 400)

        # Clear single provider
        req_one = _FakeReq()
        api_settings.post_agent_fallback_clear(req_one, {"provider": "claude"})
        self.assertEqual(req_one.status, 200)
        self.assertEqual(req_one.payload["cleared"], ["claude"])
        self.assertNotIn("claude", req_one.payload["agent_fallback"]["cooldowns"])
        self.assertIn("codex", req_one.payload["agent_fallback"]["cooldowns"])

        # Clear all remaining
        req_all = _FakeReq()
        api_settings.post_agent_fallback_clear(req_all, {})
        self.assertEqual(req_all.status, 200)
        self.assertEqual(req_all.payload["cleared"], ["codex"])
        self.assertEqual(req_all.payload["agent_fallback"]["cooldowns"], {})


if __name__ == "__main__":
    unittest.main()
