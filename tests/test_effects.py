"""Unit tests for external effect Protocols, ContextVar injection, VirtualClock, and Record/Replay."""
from __future__ import annotations

import os
import subprocess
import tempfile
import unittest
from datetime import datetime, timedelta, timezone
from pathlib import Path
from unittest import mock

import _fast_db
from ticket_pilot import dispatch, milestone, notion, release, tick
from ticket_pilot import runtime
from ticket_pilot.effects import (
    AgentProcessManager,
    AsanaClient,
    Clock,
    EffectRecorder,
    EffectReplayer,
    Effects,
    GitClient,
    GitHubClient,
    NotionClient,
    ReplayMismatchError,
    SystemClock,
    VirtualClock,
    active_clock,
    active_effects,
    use_effects,
)
from ticket_pilot.effects_default import default_effects, resolve_effects
from ticket_pilot.integrations.asana import AsanaError
from ticket_pilot.integrations.github import GitHubNotConnected
from ticket_pilot.storage import config_io, connection, db as storage_db, records


class EffectsProtocolTest(unittest.TestCase):
    def test_protocol_runtime_checks_and_default_bundle(self):
        sys_clk = SystemClock()
        v_clk = VirtualClock(datetime(2026, 10, 21, 9, 0, tzinfo=timezone.utc))
        self.assertIsInstance(sys_clk, Clock)
        self.assertIsInstance(v_clk, Clock)

        eff = default_effects()
        self.assertIsInstance(eff.clock, Clock)
        self.assertIsInstance(eff.git, GitClient)
        self.assertIsInstance(eff.github, GitHubClient)
        self.assertIsInstance(eff.asana, AsanaClient)
        self.assertIsInstance(eff.notion, NotionClient)
        self.assertIsInstance(eff.agent, AgentProcessManager)
        self.assertFalse(eff.deterministic)
        self.assertIs(resolve_effects(eff), eff)

        with use_effects(eff):
            self.assertIs(resolve_effects(), eff)
        self.assertIsNone(active_effects())
        fallback = resolve_effects()
        self.assertFalse(fallback.deterministic)

    def test_virtual_clock_and_context_nesting(self):
        t0 = datetime(2026, 10, 21, 9, 0, 0, tzinfo=timezone.utc)
        vclk = VirtualClock(t0, monotonic_start=100.0)
        self.assertEqual(vclk.now_utc(), t0)
        self.assertEqual(vclk.now_iso(), "2026-10-21T09:00:00+00:00")
        self.assertEqual(vclk.monotonic(), 100.0)
        self.assertEqual(vclk.time(), t0.timestamp())

        vclk.sleep(12.5)
        self.assertEqual(vclk.monotonic(), 112.5)
        self.assertEqual(vclk.now_utc(), t0 + timedelta(seconds=12.5))

        vclk.advance(47.5)
        self.assertEqual(vclk.now_iso(), "2026-10-21T09:01:00+00:00")

        vclk.set(datetime(2026, 10, 21, 10, 0, 0, tzinfo=timezone.utc))
        self.assertEqual(vclk.now_iso(), "2026-10-21T10:00:00+00:00")
        self.assertEqual(vclk.now().tzinfo, None)

        base = default_effects()
        e1 = Effects(clock=vclk, git=base.git, github=base.github, asana=base.asana, notion=base.notion, agent=base.agent, deterministic=True)
        with use_effects(e1):
            self.assertIs(active_clock(), vclk)
            self.assertEqual(records.now(), "2026-10-21T10:00:00+00:00")
            with use_effects(None):
                self.assertIs(active_effects(), e1)
            with self.assertRaises(RuntimeError):
                with use_effects(Effects(clock=SystemClock(), git=base.git, github=base.github, asana=base.asana, notion=base.notion, agent=base.agent)):
                    self.assertNotIsInstance(active_clock(), VirtualClock)
                    raise RuntimeError("boom")
            self.assertIs(active_clock(), vclk)
        self.assertIsNone(active_effects())


class RecorderReplayerTest(unittest.TestCase):
    def test_record_json_roundtrip_path_normalization_and_error_replay(self):
        root1 = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        root2 = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        t0 = datetime(2026, 10, 21, 9, 0, 0, tzinfo=timezone.utc)
        clk1 = VirtualClock(t0)

        fake_git = mock.Mock(spec=GitClient)
        fake_git.run.return_value = subprocess.CompletedProcess(
            ["git", "-C", str(root1 / "repos" / "app"), "status"],
            0,
            f"clean at {root1 / 'worktrees'}\n",
            "",
        )
        fake_gh = mock.Mock(spec=GitHubClient)
        fake_gh.token.return_value = "tok"
        fake_gh.run.side_effect = subprocess.TimeoutExpired(["gh", "pr", "list"], 30)
        fake_gh.api.return_value = {"ok": True}
        fake_gh.json.side_effect = GitHubNotConnected()

        fake_asana = mock.Mock(spec=AsanaClient)
        fake_asana.request.side_effect = AsanaError("rate limit", status=429)
        fake_asana.paginate.return_value = [{"gid": "1"}]
        fake_asana.comments.return_value = []

        fake_notion = mock.Mock(spec=NotionClient)
        fake_notion.request.side_effect = notion.APIError(403)

        fake_agent = mock.Mock(spec=AgentProcessManager)
        fake_agent.create_worktree.side_effect = lambda repo, rp, name, base, before_add=None: (
            before_add() if before_add else None,
            {"id": str(root1 / "wt" / name), "path": str(root1 / "wt" / name), "repo": repo, "displayName": name, "branch": f"tp/{name}"},
        )[1]

        eff1 = Effects(clock=clk1, git=fake_git, github=fake_gh, asana=fake_asana, notion=fake_notion, agent=fake_agent, deterministic=True)
        rec = EffectRecorder(clock=clk1, path_root=str(root1))
        wrapped = rec.wrap(eff1)

        with use_effects(wrapped):
            cp = wrapped.git.run(["git", "-C", str(root1 / "repos" / "app"), "status"])
            self.assertEqual(cp.returncode, 0)
            self.assertEqual(wrapped.github.token(), "tok")
            with self.assertRaises(subprocess.TimeoutExpired):
                wrapped.github.run(["pr", "list"])
            self.assertEqual(wrapped.github.api("GET", "repos/o/r"), {"ok": True})
            with self.assertRaises(GitHubNotConnected):
                wrapped.github.json(["pr", "view", "1"])
            with self.assertRaises(AsanaError):
                wrapped.asana.request("GET", "/tasks/1")
            self.assertEqual(wrapped.asana.paginate("/tasks", {}), [{"gid": "1"}])
            self.assertEqual(wrapped.asana.comments("1"), [])
            with self.assertRaises(notion.APIError):
                wrapped.notion.request("/pages/1", "Bearer x")
            guard_hits = []
            wt = wrapped.agent.create_worktree("app", str(root1 / "repos" / "app"), "t1", "staging", before_add=lambda: guard_hits.append("ran"))
            self.assertEqual(guard_hits, ["ran"])
            self.assertEqual(Path(wt["path"]), root1 / "wt" / "t1")

        raw_json = rec.to_json()
        self.assertNotIn(str(root1), raw_json)
        loaded = EffectRecorder.from_json(raw_json)
        self.assertEqual(len(loaded), len(rec.events))

        clk2 = VirtualClock(t0)
        replayer = EffectReplayer(
            loaded,
            clock=clk2,
            path_root=str(root2),
            error_factories={
                "AsanaError": lambda m, meta: AsanaError(m, status=meta.get("status")),
                "APIError": lambda m, meta: notion.APIError(int(meta.get("status", 500))),
                "GitHubNotConnected": lambda _m, _meta: GitHubNotConnected(),
            },
        )
        rep_eff = replayer.build_effects(deterministic=True)
        self.assertEqual(replayer.consumed(), 0)
        self.assertEqual(replayer.remaining(), len(loaded))

        with use_effects(rep_eff):
            cp2 = rep_eff.git.run(["git", "-C", str(root2 / "repos" / "app"), "status"])
            self.assertEqual(cp2.stdout, f"clean at {root2 / 'worktrees'}\n")
            self.assertEqual(rep_eff.github.token(), "tok")
            with self.assertRaises(subprocess.TimeoutExpired):
                rep_eff.github.run(["pr", "list"])
            self.assertEqual(rep_eff.github.api("GET", "repos/o/r"), {"ok": True})
            with self.assertRaises(GitHubNotConnected):
                rep_eff.github.json(["pr", "view", "1"])
            with self.assertRaises(AsanaError) as err_ctx:
                rep_eff.asana.request("GET", "/tasks/1")
            self.assertEqual(err_ctx.exception.status, 429)
            self.assertEqual(rep_eff.asana.paginate("/tasks", {}), [{"gid": "1"}])
            self.assertEqual(rep_eff.asana.comments("1"), [])
            with self.assertRaises(notion.APIError) as n_ctx:
                rep_eff.notion.request("/pages/1", "Bearer x")
            self.assertEqual(n_ctx.exception.status, 403)
            guard_hits_2 = []
            wt2 = rep_eff.agent.create_worktree("app", str(root2 / "repos" / "app"), "t1", "staging", before_add=lambda: guard_hits_2.append("ran"))
            self.assertEqual(guard_hits_2, ["ran"])
            self.assertEqual(Path(wt2["path"]), root2 / "wt" / "t1")

        self.assertEqual(replayer.remaining(), 0)
        self.assertEqual(replayer.consumed(), len(loaded))

        # Exhausted replayer or mismatched call raises ReplayMismatchError
        with self.assertRaises(ReplayMismatchError):
            rep_eff.github.token()

        replayer2 = EffectReplayer(loaded, clock=VirtualClock(t0), path_root=str(root2))
        rep_eff2 = replayer2.build_effects()
        with self.assertRaises(ReplayMismatchError):
            rep_eff2.git.run(["git", "wrong"])

    def test_record_replay_default_git_and_error_subclasses(self):
        from ticket_pilot import proc

        t0 = datetime(2026, 10, 21, 9, 0, 0, tzinfo=timezone.utc)
        clk = VirtualClock(t0)
        base = default_effects()
        rec = EffectRecorder(clock=clk)
        wrapped = rec.wrap(Effects(
            clock=clk,
            git=base.git,
            github=base.github,
            asana=base.asana,
            notion=base.notion,
            agent=base.agent,
            deterministic=True,
        ))
        with use_effects(wrapped):
            cp = proc.run(["git", "--version"])
            self.assertEqual(cp.returncode, 0)
        self.assertEqual([(e.seq, e.domain, e.op) for e in rec.events], [(0, "git", "run")])

        replayer = EffectReplayer(rec.events, clock=VirtualClock(t0))
        rep_eff = replayer.build_effects(deterministic=True)
        with use_effects(rep_eff):
            cp2 = proc.run(["git", "--version"])
            self.assertEqual(cp2.stdout, cp.stdout)
        self.assertEqual(replayer.remaining(), 0)

        # Error subclasses & create_worktree failure replay preserve exception types and consume sequence
        fake_git = mock.Mock(spec=GitClient)
        fake_git.run.side_effect = [
            FileNotFoundError("missing file"),
            subprocess.CalledProcessError(2, ["git", "status"], output="bad"),
        ]
        fake_asana = mock.Mock(spec=AsanaClient)
        fake_asana.request.side_effect = KeyError("missing_key")
        fake_agent = mock.Mock(spec=AgentProcessManager)
        fake_agent.create_worktree.side_effect = RuntimeError("guard aborted")

        rec2 = EffectRecorder(clock=clk)
        w2 = rec2.wrap(Effects(
            clock=clk, git=fake_git, github=base.github, asana=fake_asana, notion=base.notion, agent=fake_agent
        ))
        with self.assertRaises(FileNotFoundError):
            w2.git.run(["git", "a"])
        with self.assertRaises(subprocess.CalledProcessError):
            w2.git.run(["git", "b"])
        with self.assertRaises(KeyError):
            w2.asana.request("GET", "/x")
        with self.assertRaises(RuntimeError):
            w2.agent.create_worktree("app", "/repo", "t1", "staging", before_add=lambda: None)

        rep2 = EffectReplayer(EffectRecorder.from_json(rec2.to_json()), clock=VirtualClock(t0))
        re2 = rep2.build_effects()
        with self.assertRaises(FileNotFoundError):
            re2.git.run(["git", "a"])
        with self.assertRaises(subprocess.CalledProcessError) as cpe:
            re2.git.run(["git", "b"])
        self.assertEqual(cpe.exception.returncode, 2)
        with self.assertRaises(KeyError):
            re2.asana.request("GET", "/x")
        with self.assertRaises(RuntimeError):
            re2.agent.create_worktree("app", "/repo", "t1", "staging", before_add=lambda: None)
        self.assertEqual(rep2.remaining(), 0)


class ExplicitInjectionEntrypointsTest(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        _fast_db.seed_empty_db(self.root / "tp.db")
        self.enterContext(mock.patch.object(connection, "_main_connections", {}))
        self.enterContext(mock.patch.object(runtime, "DB_PATH", self.root / "tp.db"))
        self.enterContext(mock.patch.object(runtime, "DATA", self.root / "data"))
        self.enterContext(mock.patch.object(tick, "DATA", self.root / "data"))
        self.enterContext(mock.patch.dict(os.environ, {"TP_MODE": ""}))
        self.addCleanup(config_io.config_cache_clear)
        self.con = storage_db.db()
        self.addCleanup(connection.close_db, self.con)
        config_io.write_config(
            self.con,
            {
                "settings": {
                    "asana_enabled": False,
                    "release": {"at": "10:00", "window_min": 120, "weekdays": [0, 1, 2, 3, 4], "timezone": "Asia/Seoul"},
                },
                "project_map": {"repos": {}, "projects": []},
            },
        )
        self.con.commit()

    def test_explicit_effects_kwarg_on_entrypoints(self):
        vclk = VirtualClock(datetime(2026, 10, 21, 0, 0, tzinfo=timezone.utc))
        fake_git = mock.Mock(spec=GitClient)
        fake_gh = mock.Mock(spec=GitHubClient)
        fake_gh.token.return_value = "tok"
        fake_gh.json.return_value = []
        fake_asana = mock.Mock(spec=AsanaClient)
        fake_notion = mock.Mock(spec=NotionClient)
        fake_agent = mock.Mock(spec=AgentProcessManager)
        fake_agent.worktrees.return_value = []
        eff = Effects(
            clock=vclk,
            git=fake_git,
            github=fake_gh,
            asana=fake_asana,
            notion=fake_notion,
            agent=fake_agent,
            deterministic=True,
        )

        self.assertEqual(dispatch.dispatch(dry_run=True, log=lambda *_: None, effects=eff), [])
        self.assertEqual(release.process_approvals(log=lambda *_: None, effects=eff), 0)
        self.assertEqual(release.release_tick(log=lambda *_: None, effects=eff), "not due")
        ms_res = milestone.tick(log=lambda *_: None, effects=eff)
        self.assertEqual(ms_res["opened"], 0)
        tick.run_tick(only=("dispatch",), effects=eff)
        snap = records.meta_get(self.con, "automations")
        self.assertEqual(snap["captured_at"], "2026-10-21T00:00:00+00:00")
        self.assertIsNone(active_effects())
