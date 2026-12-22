"""Unit tests for runtime model pool selection, run pinning, and agent_fallback integration (TOOTHPASTE-601)."""
from __future__ import annotations

import json
import os
import random
import sqlite3
import tempfile
import unittest
from collections import Counter
from datetime import datetime, timedelta, timezone
from pathlib import Path
from unittest import mock

import _fast_db
from ticket_pilot import (
    agent_fallback,
    dispatch as D,
    metrics_usage,
    pipeline as P,
    pr_tracking,
    review,
    runner,
    runtime,
    tick,
)
from ticket_pilot.storage import config_io, connection, db as storage_db, migrations, records
from ticket_pilot.storage.records import now


class AgentPoolRuntimeTest(unittest.TestCase):
    WORK_POOL = [
        {"tool": "claude", "model": "opus", "effort": "high", "ultracode": True},
        {"tool": "codex", "model": "gpt-6.2-sol", "effort": "high", "ultracode": False},
        {"tool": "agy", "model": "gemini-helium-high", "effort": None, "ultracode": False},
    ]
    REVIEW_POOL = [
        {"tool": "claude", "model": "sonnet", "effort": "medium", "ultracode": False},
        {"tool": "codex", "model": "gpt-6.2-sol", "effort": "medium", "ultracode": False},
    ]

    def setUp(self) -> None:
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        self.db_path = self.root / "tp.db"
        self.logs_dir = self.root / "logs"
        self.logs_dir.mkdir(parents=True, exist_ok=True)
        self.wt_dir = self.root / "wt"
        self.wt_dir.mkdir(parents=True, exist_ok=True)
        _fast_db.seed_empty_db(self.db_path)
        self.enterContext(mock.patch.dict(os.environ, {"TP_DB": str(self.db_path), "TP_ASANA_FIXTURE": "1"}))
        self.enterContext(mock.patch.object(runtime, "DB_PATH", self.db_path))
        self.enterContext(mock.patch.object(connection, "_main_connections", {}))
        self.enterContext(mock.patch.object(runner, "LOGS", self.logs_dir))
        self.addCleanup(config_io.config_cache_clear)
        self.addCleanup(agent_fallback.clear_availability_cache)
        config_io.config_cache_clear()
        agent_fallback.clear_availability_cache()
        self.con = storage_db.db()
        self.addCleanup(connection.close_db, self.con)
        self.con.execute("INSERT INTO repos(name, path, github) VALUES ('app', ?, 'owner/app')", (str(self.root),))
        (self.root / "prompts").symlink_to(runtime.ROOT / "prompts")
        self.enterContext(mock.patch.object(D, "ROOT", self.root))
        self.enterContext(mock.patch.object(review, "ROOT", self.root))
        self.enterContext(mock.patch.object(tick, "ROOT", self.root))
        self.enterContext(mock.patch.object(D, "github_token", return_value="fixture"))
        self.enterContext(mock.patch.object(D, "asana_comments", return_value=[]))
        self.enterContext(mock.patch.object(D, "gh_json", return_value={"comments": []}))
        self.enterContext(mock.patch.object(D, "prepare_worktree", return_value=(None, "")))
        self.existing: list[dict] = []
        self.enterContext(mock.patch.object(runner, "worktrees", side_effect=lambda _: self.existing.copy()))
        self.enterContext(mock.patch.object(runner, "local_branches", return_value=[]))
        self.enterContext(mock.patch.object(runner, "create", side_effect=self._make_worktree))
        self.enterContext(mock.patch.object(runner, "mark_checkout", side_effect=lambda path: self._checkout_at(path)["checkout_id"]))
        self.enterContext(mock.patch.object(runner, "owns_checkout", side_effect=self._owns_checkout))
        self.enterContext(mock.patch.object(runner, "running", return_value=False))
        self._write_settings()

    def _write_settings(
        self,
        *,
        agent: str = "claude",
        max_active_runs: int = 10,
        work_pool: list[dict] | None = None,
        review_pool: list[dict] | None = None,
        repo_agent: dict | None = None,
        fallback_enabled: bool = False,
        fallback_order: list[str] | None = None,
        utilization_threshold: int = 98,
    ) -> None:
        agents: dict = {}
        if work_pool is not None:
            agents["work"] = {"mode": "pool", "pool": work_pool}
        if review_pool is not None:
            agents["review"] = {"mode": "pool", "pool": review_pool}
        repo_entry: dict = {
            "path": str(self.root),
            "github": "owner/app",
        }
        if repo_agent is not None:
            repo_entry["agent"] = repo_agent
        settings = {
            "agent": agent,
            "max_active_runs": max_active_runs,
            "worktree_root": str(self.root / "worktrees"),
            "agents": agents,
            "agent_fallback": {
                "enabled": fallback_enabled,
                "order": fallback_order if fallback_order is not None else ["claude", "codex", "agy"],
                "utilization_threshold": utilization_threshold,
                "cooldown_minutes": 30,
            },
            "deploy": {"repos": {
                "app": {"train": True, "modes": ["staging"], "staging": {"branch": "dev"}, "prod": {"branch": "main"}},
            }},
        }
        config_io.write_config(self.con, {"settings": settings, "project_map": {"repos": {"app": repo_entry}, "projects": []}})
        config_io.config_cache_clear()

    def _checkout_at(self, path: str) -> dict:
        return next((wt for wt in self.existing if wt["path"] == path), {})

    def _owns_checkout(self, path: str, branch: str, checkout_id: str | None) -> bool:
        wt = self._checkout_at(path)
        return bool(checkout_id and wt.get("checkout_id") == checkout_id and wt["branch"] == branch)

    def _make_worktree(self, repo: str, path: str, name: str, base: str | None, *, before_add=None) -> dict:
        if before_add:
            before_add()
        wt_path = self.root / name
        wt_path.mkdir(parents=True, exist_ok=True)
        worktree = {"repo": repo, "path": str(wt_path), "branch": f"tp/{name}", "checkout_id": name}
        self.existing.append(worktree)
        return worktree

    def _ticket(self, key: str) -> None:
        self.con.execute(
            """INSERT INTO tickets(gid,key,name,repo_override,assigned,has_tag,open_deps,deps_json)
               VALUES(?,?,?,'app',1,1,0,'[]')""",
            (key, key, key),
        )
        P.restage(self.con)
        self.con.commit()

    def _fake_handle(
        self,
        name: str,
        *,
        agent: dict,
        exit_code: int | None = None,
        err_text: str = "",
        log_text: str = "",
        prompt: str = "do work",
    ) -> str:
        log = self.logs_dir / f"{name}.log"
        log.write_text(log_text, encoding="utf-8")
        if err_text:
            Path(f"{log}.err").write_text(err_text, encoding="utf-8")
        if exit_code is not None:
            Path(f"{log}.exit").write_text(f"{exit_code}\n", encoding="utf-8")
        meta = {
            "agent": agent["tool"],
            "model": agent.get("model"),
            "effort": agent.get("effort"),
            "ultracode": bool(agent.get("ultracode")) and agent["tool"] == "claude",
            "started": 1700000000.0,
        }
        Path(f"{log}.json").write_text(json.dumps(meta), encoding="utf-8")
        log.with_suffix(".prompt.md").write_text(prompt, encoding="utf-8")
        return f"999999 {log}"

    def test_select_agent_pool_uniform_cooldown_utilization_and_exhaustion(self) -> None:
        self._write_settings(work_pool=self.WORK_POOL, fallback_enabled=True, fallback_order=["claude", "codex", "agy"])
        t0 = datetime(2026, 12, 22, 5, 0, 0, tzinfo=timezone.utc)
        rng = random.Random(42)

        # All healthy: uniform draw covers all 3 pool candidates
        counts = Counter()
        for _ in range(300):
            sel = agent_fallback.select_agent(
                self.con,
                role="work",
                rng=rng,
                now_dt=t0,
                availability_fn=lambda: {"claude", "codex", "agy"},
            )
            self.assertTrue(sel.from_pool)
            self.assertFalse(sel.switched)
            self.assertFalse(sel.exhausted)
            assert sel.agent is not None
            counts[(sel.agent["tool"], sel.agent["model"], sel.agent["effort"], sel.agent["ultracode"])] += 1
        self.assertEqual(len(counts), 3)
        for n in counts.values():
            self.assertGreater(n, 60)

        # claude in cooldown -> only codex and agy drawn
        agent_fallback.set_cooldown(self.con, "claude", until=t0 + timedelta(minutes=20), reason="http_429", now_dt=t0)
        seen_tools = set()
        for _ in range(40):
            sel = agent_fallback.select_agent(
                self.con,
                role="work",
                rng=rng,
                now_dt=t0,
                availability_fn=lambda: {"claude", "codex", "agy"},
            )
            self.assertTrue(sel.from_pool)
            self.assertFalse(sel.exhausted)
            seen_tools.add(sel.tool)
        self.assertEqual(seen_tools, {"codex", "agy"})

        # codex hits utilization threshold -> only agy drawn
        records.meta_set(self.con, "codex_usage", {
            "five_hour": {"utilization": 99.0, "resets_at": (t0 + timedelta(minutes=10)).isoformat()},
        })
        sel_only_agy = agent_fallback.select_agent(
            self.con,
            role="work",
            rng=rng,
            now_dt=t0,
            availability_fn=lambda: {"claude", "codex", "agy"},
        )
        self.assertEqual(sel_only_agy.tool, "agy")
        self.assertTrue(sel_only_agy.from_pool)
        self.assertEqual(sel_only_agy.agent, {"tool": "agy", "model": "gemini-helium-high", "effort": None, "ultracode": False})

        # All pool candidates unavailable (pool has only claude+codex, agy is global fallback) -> global fallback to agy
        self._write_settings(work_pool=self.WORK_POOL[:2], fallback_enabled=True, fallback_order=["claude", "codex", "agy"])
        sel_global = agent_fallback.select_agent(
            self.con,
            role="work",
            rng=rng,
            now_dt=t0,
            availability_fn=lambda: {"claude", "codex", "agy"},
        )
        self.assertFalse(sel_global.from_pool)
        self.assertTrue(sel_global.switched)
        self.assertFalse(sel_global.exhausted)
        self.assertEqual(sel_global.agent, {"tool": "agy"})

        # agy also in cooldown -> exhausted with earliest_reset (codex 10m < claude 20m < agy 30m)
        agent_fallback.set_cooldown(self.con, "agy", until=t0 + timedelta(minutes=30), reason="rate_limit", now_dt=t0)
        sel_exhausted = agent_fallback.select_agent(
            self.con,
            role="work",
            rng=rng,
            now_dt=t0,
            availability_fn=lambda: {"claude", "codex", "agy"},
        )
        self.assertTrue(sel_exhausted.exhausted)
        self.assertIsNone(sel_exhausted.agent)
        self.assertEqual(sel_exhausted.earliest_reset, (t0 + timedelta(minutes=10)).isoformat(timespec="seconds"))

    def test_select_agent_global_fallback_includes_non_pool_resolved_primary(self) -> None:
        non_codex_pool = [self.WORK_POOL[0], self.WORK_POOL[2]]  # claude, agy (codex is outside the pool)
        self._write_settings(
            agent="codex",
            work_pool=non_codex_pool,
            fallback_enabled=True,
            fallback_order=["claude", "codex", "agy"],
        )
        t0 = datetime(2026, 12, 22, 5, 0, 0, tzinfo=timezone.utc)
        rng = random.Random(7)
        agent_fallback.set_cooldown(self.con, "claude", until=t0 + timedelta(minutes=20), reason="http_429", now_dt=t0)
        agent_fallback.set_cooldown(self.con, "agy", until=t0 + timedelta(minutes=30), reason="rate_limit", now_dt=t0)

        # Fresh pool draw: codex is healthy and outside the pool, so global fallback must select codex
        sel = agent_fallback.select_agent(
            self.con,
            role="work",
            rng=rng,
            now_dt=t0,
            availability_fn=lambda: {"claude", "codex", "agy"},
        )
        self.assertFalse(sel.from_pool)
        self.assertTrue(sel.switched)
        self.assertFalse(sel.exhausted)
        self.assertEqual(sel.tool, "codex")
        self.assertEqual(sel.agent, {"tool": "codex"})
        self.assertEqual(sel.switched_from, "claude")
        self.assertEqual(sel.reason, "cooldown:http_429")

        # When codex is explicitly excluded, it must still be skipped
        sel_excluded = agent_fallback.select_agent(
            self.con,
            role="work",
            exclude={"codex"},
            rng=rng,
            now_dt=t0,
            availability_fn=lambda: {"claude", "codex", "agy"},
        )
        self.assertTrue(sel_excluded.exhausted)
        self.assertEqual(sel_excluded.switched_from, "claude")

        # Reactive retry (force_switch=True) with primary_tool="codex": codex actually failed, so skip it
        sel_forced = agent_fallback.select_agent(
            self.con,
            role="work",
            primary_tool="codex",
            force_switch=True,
            reason="rate_limit",
            rng=rng,
            now_dt=t0,
            availability_fn=lambda: {"claude", "codex", "agy"},
        )
        self.assertTrue(sel_forced.exhausted)
        self.assertEqual(sel_forced.switched_from, "codex")

        # If codex is also in cooldown, exhausted reports earliest reset including codex
        agent_fallback.set_cooldown(self.con, "codex", until=t0 + timedelta(minutes=10), reason="usage_limit", now_dt=t0)
        sel_all_down = agent_fallback.select_agent(
            self.con,
            role="work",
            rng=rng,
            now_dt=t0,
            availability_fn=lambda: {"claude", "codex", "agy"},
        )
        self.assertTrue(sel_all_down.exhausted)
        self.assertEqual(sel_all_down.switched_from, "claude")
        self.assertEqual(sel_all_down.earliest_reset, (t0 + timedelta(minutes=10)).isoformat(timespec="seconds"))

    def test_tick_review_and_dispatch_fallback_to_non_pool_default_primary(self) -> None:
        non_codex_pool = [self.WORK_POOL[0], self.WORK_POOL[2]]  # claude, agy
        review_non_codex_pool = [
            {"tool": "claude", "model": "sonnet", "effort": "medium", "ultracode": False},
            {"tool": "agy", "model": "gemini-helium-high", "effort": None, "ultracode": False},
        ]
        self._write_settings(
            agent="codex",
            work_pool=non_codex_pool,
            review_pool=review_non_codex_pool,
            fallback_enabled=True,
            fallback_order=["claude", "codex", "agy"],
        )
        agent_fallback.set_cooldown(self.con, "claude", reason="http_429", cooldown_minutes=20)
        agent_fallback.set_cooldown(self.con, "agy", reason="rate_limit", cooldown_minutes=30)
        self._ticket("NP-1")

        launched: list[dict] = []

        def _fake_launch(cwd, prompt, tag, **kwargs):
            launched.append(kwargs["agent"])
            return self._fake_handle(tag, agent=kwargs["agent"])

        with (
            mock.patch.object(agent_fallback, "available_providers", return_value={"claude", "codex", "agy"}),
            mock.patch.object(runner, "launch", side_effect=_fake_launch),
        ):
            done = P.dispatch(log=lambda *_: None)
            h_rev = tick._launch(
                self.con,
                "review",
                "automation_review.md",
                target={"ticket_gid": "RV-NP", "pr_url": "https://github.com/o/r/pull/9", "pr_number": 9, "head_sha": "xyz"},
            )

        self.assertEqual(done, ["NP-1"])
        self.assertIsNotNone(h_rev)
        self.assertEqual(launched, [{"tool": "codex"}, {"tool": "codex"}])
        fb_rows = self.con.execute("SELECT message, data_json FROM events WHERE kind='agent_fallback' ORDER BY id").fetchall()
        self.assertEqual(len(fb_rows), 2)
        self.assertIn("claude -> codex", fb_rows[0]["message"])
        self.assertEqual(json.loads(fb_rows[0]["data_json"])["scope"], "dispatch")
        self.assertIn("claude -> codex", fb_rows[1]["message"])
        self.assertEqual(json.loads(fb_rows[1]["data_json"])["scope"], "automation:review")
        self.assertEqual(records.meta_get(self.con, f"auto_fallback_tried:{h_rev}"), ["claude", "codex"])

    def test_dispatch_draws_from_pool_pins_run_and_relaunch_keeps_pinned_combo(self) -> None:
        self._write_settings(work_pool=self.WORK_POOL, fallback_enabled=True, fallback_order=["claude", "codex", "agy"])
        for i in range(6):
            self._ticket(f"T-{i}")

        seq = iter([
            self.WORK_POOL[0],
            self.WORK_POOL[1],
            self.WORK_POOL[2],
            self.WORK_POOL[1],
            self.WORK_POOL[0],
            self.WORK_POOL[2],
        ])
        launched_agents: list[dict] = []
        counter = [0]

        def _fake_launch(cwd, prompt, tag, **kwargs):
            ag = kwargs.get("agent")
            assert ag is not None
            launched_agents.append(ag)
            counter[0] += 1
            return self._fake_handle(f"{tag}-{counter[0]}", agent=ag)

        with (
            mock.patch.object(agent_fallback.random, "choice", side_effect=lambda _c: next(seq)),
            mock.patch.object(agent_fallback, "available_providers", return_value={"claude", "codex", "agy"}),
            mock.patch.object(runner, "launch", side_effect=_fake_launch),
        ):
            done = P.dispatch(log=lambda *_: None)

        self.assertEqual(len(done), 6)
        self.assertEqual(launched_agents, self.WORK_POOL + [self.WORK_POOL[1], self.WORK_POOL[0], self.WORK_POOL[2]])

        # Verify runs.agent_json persisted and dispatch event data recorded drawn combo
        rows = self.con.execute("SELECT id, ticket_gid, terminal, agent_json FROM runs ORDER BY id").fetchall()
        self.assertEqual(len(rows), 6)
        self.assertEqual(json.loads(rows[1]["agent_json"]), self.WORK_POOL[1])
        ev = self.con.execute("SELECT data_json FROM events WHERE kind='dispatch' AND ticket_gid='T-1'").fetchone()
        ev_data = json.loads(ev["data_json"])
        self.assertTrue(ev_data["from_pool"])
        self.assertEqual(ev_data["agent"], self.WORK_POOL[1])

        # Verify metric_agent_runs captured model/effort/ultracode for T-0 (opus/high/ultracode=1) and T-1 (codex)
        m0 = self.con.execute("SELECT model, effort, ultracode FROM metric_agent_runs WHERE ticket_gid='T-0'").fetchone()
        self.assertEqual((m0["model"], m0["effort"], m0["ultracode"]), ("opus", "high", 1))
        m1 = self.con.execute("SELECT model, effort, ultracode FROM metric_agent_runs WHERE ticket_gid='T-1'").fetchone()
        self.assertEqual((m1["model"], m1["effort"], m1["ultracode"]), ("gpt-6.2-sol", "high", 0))

        # Relaunch of T-1 (rework / unblock) keeps pinned codex/gpt-6.2-sol/high without re-drawing!
        r1 = self.con.execute("SELECT * FROM runs WHERE ticket_gid='T-1'").fetchone()
        relaunch_agents: list[dict] = []

        def _fake_relaunch(cwd, prompt, tag, **kwargs):
            relaunch_agents.append(kwargs.get("agent"))
            counter[0] += 1
            return self._fake_handle(f"{tag}-{counter[0]}", agent=kwargs["agent"])

        with (
            mock.patch.object(agent_fallback.random, "choice", side_effect=AssertionError("must not re-draw healthy pinned combo")),
            mock.patch.object(agent_fallback, "available_providers", return_value={"claude", "codex", "agy"}),
            mock.patch.object(runner, "launch", side_effect=_fake_relaunch),
        ):
            h_rework = review.relaunch(self.con, r1, "rework brief", "t-1-rework")
            h_unblock = review.relaunch(self.con, r1, "unblock brief", "t-1-unblock")
        self.assertIsNotNone(h_rework)
        self.assertIsNotNone(h_unblock)
        self.assertEqual(relaunch_agents, [self.WORK_POOL[1], self.WORK_POOL[1]])

        # Now put pinned provider (codex) on cooldown -> relaunch re-draws from remaining pool (claude/agy)
        agent_fallback.set_cooldown(self.con, "codex", reason="rate_limit", cooldown_minutes=30)
        with (
            mock.patch.object(agent_fallback.random, "choice", side_effect=lambda cands: cands[0]),
            mock.patch.object(agent_fallback, "available_providers", return_value={"claude", "codex", "agy"}),
            mock.patch.object(runner, "launch", side_effect=_fake_relaunch),
        ):
            h_fb = review.relaunch(self.con, r1, "rework brief 2", "t-1-rework2")
        self.assertIsNotNone(h_fb)
        self.assertEqual(relaunch_agents[-1], self.WORK_POOL[0])
        fb_ev = self.con.execute("SELECT message, data_json FROM events WHERE kind='agent_fallback' ORDER BY id DESC LIMIT 1").fetchone()
        self.assertIn("codex -> claude", fb_ev["message"])
        fb_data = json.loads(fb_ev["data_json"])
        self.assertTrue(fb_data["from_pool"])
        self.assertEqual((fb_data["model"], fb_data["effort"], fb_data["ultracode"]), ("opus", "high", True))

        # Failover skips unavailable providers (not installed/logged in) in the pool
        agent_fallback.clear_cooldown(self.con, "codex")
        self.con.execute("UPDATE runs SET agent_json=? WHERE id=?", (json.dumps(self.WORK_POOL[1]), r1["id"]))
        r1_codex = self.con.execute("SELECT * FROM runs WHERE id=?", (r1["id"],)).fetchone()
        agent_fallback.set_cooldown(self.con, "codex", reason="rate_limit", cooldown_minutes=30)
        with (
            mock.patch.object(agent_fallback, "available_providers", return_value={"codex", "agy"}),
            mock.patch.object(runner, "launch", side_effect=_fake_relaunch),
        ):
            h_avail = review.relaunch(self.con, r1_codex, "rework brief 3", "t-1-rework3")
        self.assertIsNotNone(h_avail)
        self.assertEqual(relaunch_agents[-1], self.WORK_POOL[2])

        # Legacy run with agent_json IS NULL gets pinned when relaunched in pool mode
        agent_fallback.clear_cooldown(self.con, "codex")
        self.con.execute("UPDATE runs SET agent_json=NULL WHERE id=?", (r1["id"],))
        r1_legacy = self.con.execute("SELECT * FROM runs WHERE id=?", (r1["id"],)).fetchone()
        with (
            mock.patch.object(agent_fallback.random, "choice", return_value=self.WORK_POOL[0]),
            mock.patch.object(agent_fallback, "available_providers", return_value={"claude", "codex", "agy"}),
            mock.patch.object(runner, "launch", side_effect=_fake_relaunch),
        ):
            review.relaunch(self.con, r1_legacy, "legacy rework", "t-1-legacy")
        backfilled = self.con.execute("SELECT agent_json FROM runs WHERE id=?", (r1["id"],)).fetchone()["agent_json"]
        self.assertEqual(json.loads(backfilled), self.WORK_POOL[0])

    def test_repo_agent_override_beats_work_pool_and_pinned_combo(self) -> None:
        override = {"tool": "claude", "model": "sonnet", "effort": "low", "ultracode": False}
        self._write_settings(work_pool=self.WORK_POOL, repo_agent=override, fallback_enabled=False)
        self._ticket("OVR-1")

        launched: list[dict] = []

        def _fake_launch(cwd, prompt, tag, **kwargs):
            launched.append(kwargs.get("agent"))
            return self._fake_handle(tag, agent=kwargs["agent"])

        with (
            mock.patch.object(agent_fallback.random, "choice", side_effect=AssertionError("repo override must skip pool")),
            mock.patch.object(runner, "launch", side_effect=_fake_launch),
        ):
            done = P.dispatch(log=lambda *_: None)
        self.assertEqual(done, ["OVR-1"])
        self.assertEqual(launched, [override])
        row = self.con.execute("SELECT * FROM runs WHERE ticket_gid='OVR-1'").fetchone()
        self.assertIsNone(row["agent_json"])

        # Even if a run somehow has a pinned combo, repo override still wins on relaunch
        self.con.execute("UPDATE runs SET agent_json=? WHERE id=?", (json.dumps(self.WORK_POOL[1]), row["id"]))
        row = self.con.execute("SELECT * FROM runs WHERE id=?", (row["id"],)).fetchone()
        with (
            mock.patch.object(agent_fallback.random, "choice", side_effect=AssertionError("repo override must skip pool")),
            mock.patch.object(runner, "launch", side_effect=_fake_launch),
        ):
            review.relaunch(self.con, row, "rework", "ovr-1-rework")
        self.assertEqual(launched[-1], override)

    def test_tick_review_launch_draws_per_run_and_reactive_retry_uses_pool(self) -> None:
        self._write_settings(review_pool=self.REVIEW_POOL, fallback_enabled=True, fallback_order=["claude", "codex", "agy"])
        seq = iter([self.REVIEW_POOL[0], self.REVIEW_POOL[1]])
        launched_kwargs: list[dict] = []
        counter = [0]

        def _fake_launch(cwd, prompt, tag, **kwargs):
            launched_kwargs.append(kwargs)
            counter[0] += 1
            return self._fake_handle(f"{tag}-{counter[0]}", agent=kwargs["agent"])

        with (
            mock.patch.object(agent_fallback.random, "choice", side_effect=lambda _c: next(seq)),
            mock.patch.object(agent_fallback, "available_providers", return_value={"claude", "codex", "agy"}),
            mock.patch.object(runner, "launch", side_effect=_fake_launch),
        ):
            h1 = tick._launch(self.con, "review", "automation_review.md", target={"ticket_gid": "RV-1", "pr_url": "https://github.com/o/r/pull/1", "pr_number": 1, "head_sha": "abc"})
            h2 = tick._launch(self.con, "review", "automation_review.md", target={"ticket_gid": "RV-2", "pr_url": "https://github.com/o/r/pull/2", "pr_number": 2, "head_sha": "def"})

        self.assertEqual(launched_kwargs[0]["agent"], self.REVIEW_POOL[0])
        self.assertEqual(launched_kwargs[1]["agent"], self.REVIEW_POOL[1])
        m1 = self.con.execute("SELECT model, effort, ultracode FROM metric_agent_runs WHERE handle=?", (h1,)).fetchone()
        m2 = self.con.execute("SELECT model, effort, ultracode FROM metric_agent_runs WHERE handle=?", (h2,)).fetchone()
        self.assertEqual((m1["model"], m1["effort"], m1["ultracode"]), ("sonnet", "medium", 0))
        self.assertEqual((m2["model"], m2["effort"], m2["ultracode"]), ("gpt-6.2-sol", "medium", 0))

        # Reactive rate-limit retry on review: claude fails -> switches to codex pool combo -> codex fails -> global agy
        h_rl_claude = self._fake_handle(
            "auto-review-rl1", agent=self.REVIEW_POOL[0], exit_code=1,
            log_text="HTTP 429 Too Many Requests: rate limit exceeded",
            prompt="Review PR #1",
        )
        h_rl_codex = self._fake_handle(
            "auto-review-rl2", agent=self.REVIEW_POOL[1], exit_code=1,
            log_text="Error: usage limit reached",
            prompt="Review PR #1",
        )
        h_agy = self._fake_handle("auto-review-agy", agent={"tool": "agy"}, exit_code=0, prompt="Review PR #1")
        ctx: dict = {}

        with (
            mock.patch.object(agent_fallback, "available_providers", return_value={"claude", "codex", "agy"}),
            mock.patch.object(runner, "launch", side_effect=[h_rl_codex, h_agy]) as retry_mock,
        ):
            r1 = tick._on_automation_failure(self.con, "review", h_rl_claude, ctx)
            self.assertEqual(r1, h_rl_codex)
            self.assertEqual(retry_mock.call_args_list[0].kwargs["agent"], self.REVIEW_POOL[1])
            self.assertEqual(ctx["fallback_tried"], ["claude", "codex"])

            r2 = tick._on_automation_failure(self.con, "review", h_rl_codex, ctx)
            self.assertEqual(r2, h_agy)
            self.assertEqual(retry_mock.call_args_list[1].kwargs["agent"], {"tool": "agy"})
            self.assertEqual(ctx["fallback_tried"], ["claude", "codex", "agy"])

        # All providers in cooldown -> tick._launch returns None and records agent_fallback_exhausted
        agent_fallback.set_cooldown(self.con, "agy", reason="rate_limit", cooldown_minutes=30)
        with (
            mock.patch.object(agent_fallback, "available_providers", return_value={"claude", "codex", "agy"}),
            mock.patch.object(runner, "launch") as exhausted_launch,
        ):
            self.assertIsNone(tick._launch(self.con, "review", "automation_review.md"))
        exhausted_launch.assert_not_called()
        ex_ev = self.con.execute("SELECT message FROM events WHERE kind='agent_fallback_exhausted'").fetchone()
        self.assertIsNotNone(ex_ev)

    def test_pr_tracking_reactive_retry_uses_pool_then_global_fallback(self) -> None:
        self._write_settings(work_pool=self.WORK_POOL[:2], fallback_enabled=True, fallback_order=["claude", "codex", "agy"])
        self._ticket("PR-1")
        h1 = self._fake_handle(
            "pr1-claude", agent=self.WORK_POOL[0], exit_code=1,
            log_text="HTTP 429 Too Many Requests: quota exceeded",
            prompt="Implement feature",
        )
        self.con.execute(
            """INSERT INTO runs(id, ticket_gid, repo, worktree_name, worktree_path, branch, terminal, ws_status, state, origin, created_at, updated_at, agent_json)
               VALUES(1, 'PR-1', 'app', 'pr-1', ?, 'tp/pr-1', ?, 'in-progress', 'active', 'dispatch', ?, ?, ?)""",
            (str(self.wt_dir), h1, now(), now(), json.dumps(self.WORK_POOL[0])),
        )
        self.con.commit()

        h2 = self._fake_handle(
            "pr1-codex", agent=self.WORK_POOL[1], exit_code=1,
            log_text="HTTP 429 Too Many Requests: quota exceeded",
            prompt="Implement feature",
        )
        h3 = self._fake_handle("pr1-agy", agent={"tool": "agy"}, exit_code=0, prompt="Implement feature")
        Path(f"{h3.split(' ', 1)[1]}.exit").unlink()

        with (
            mock.patch.object(agent_fallback, "available_providers", return_value={"claude", "codex", "agy"}),
            mock.patch.object(runner, "launch", side_effect=[h2, h3]) as launch_mock,
        ):
            pr_tracking.agent_exits(self.con)
            self.assertEqual(launch_mock.call_args_list[0].kwargs["agent"], self.WORK_POOL[1])
            m2 = self.con.execute("SELECT model, effort, ultracode FROM metric_agent_runs WHERE handle=?", (h2,)).fetchone()
            self.assertEqual((m2["model"], m2["effort"], m2["ultracode"]), ("gpt-6.2-sol", "high", 0))

            pr_tracking.agent_exits(self.con)
            self.assertEqual(launch_mock.call_args_list[1].kwargs["agent"], {"tool": "agy"})

        # Third rate-limit failure (all providers exhausted) -> marks BLOCKED with AGENT_LIMIT and reset note
        h3_rl = self._fake_handle(
            "pr1-agy-rl", agent={"tool": "agy"}, exit_code=1,
            log_text="HTTP 429 Too Many Requests: quota exceeded",
            prompt="Implement feature",
        )
        self.con.execute("UPDATE runs SET terminal=? WHERE id=1", (h3_rl,))
        self.con.commit()
        with (
            mock.patch.object(agent_fallback, "available_providers", return_value={"claude", "codex", "agy"}),
            mock.patch.object(runner, "launch") as no_launch,
        ):
            pr_tracking.agent_exits(self.con)
        no_launch.assert_not_called()
        row_blocked = self.con.execute("SELECT ws_status, block_reason, ws_comment FROM runs WHERE id=1").fetchone()
        self.assertEqual(row_blocked["ws_status"], "todo")
        self.assertEqual(row_blocked["block_reason"], "agent_limit")
        self.assertIn("가장 빠른 복귀 시각", row_blocked["ws_comment"])

    def test_runner_raw_launch_writes_pool_model_and_effort_to_log_json_and_metrics(self) -> None:
        self._write_settings(work_pool=self.WORK_POOL, fallback_enabled=False)
        fake_proc = mock.MagicMock(pid=12345)
        picked = self.WORK_POOL[1]  # codex gpt-6.2-sol/high
        with (
            mock.patch.object(runner.subprocess, "Popen", return_value=fake_proc),
            mock.patch.object(runner, "gh_env", side_effect=lambda env, required=False: env),
            mock.patch.object(runner.accounts, "agent_env", return_value={}),
        ):
            handle = runner._raw_launch(str(self.wt_dir), "hello", "pool-test", agent=picked, role="work")
        log_path = runner.log_path(handle)
        assert log_path is not None
        meta = json.loads(Path(f"{log_path}.json").read_text(encoding="utf-8"))
        self.assertEqual((meta["agent"], meta["model"], meta["effort"], meta["ultracode"]), ("codex", "gpt-6.2-sol", "high", False))

        metrics_usage.register(self.con, handle, "work", ticket_gid="T-META")
        row = self.con.execute("SELECT model, effort, ultracode FROM metric_agent_runs WHERE handle=?", (handle,)).fetchone()
        self.assertEqual((row["model"], row["effort"], row["ultracode"]), ("gpt-6.2-sol", "high", 0))

    def test_runs_agent_json_migration_on_legacy_table(self) -> None:
        con = sqlite3.connect(":memory:")
        con.row_factory = sqlite3.Row
        con.execute("CREATE TABLE runs(id INTEGER PRIMARY KEY, ticket_gid TEXT, removed_at TEXT, block_reason TEXT)")
        missing = list(migrations._missing_columns(con))
        self.assertTrue(any(t == "runs" and c == "agent_json" for t, c, _ in missing))
        con.close()


if __name__ == "__main__":
    unittest.main()
