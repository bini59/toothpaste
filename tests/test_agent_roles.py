"""TP-168: per-role agent cards (global agents.{work,review,check}) and the 활성 계정 check.
Run: python3 -m unittest discover tests"""
import base64
import json
import os
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from ticket_pilot import accounts, agent_env, automation, config as G, runner, runtime
from ticket_pilot.storage import config_io
from ticket_pilot.storage.db import db


def st(**kw):
    return {**config_io.DEFAULT_SETTINGS, **kw}


class ResolveTest(unittest.TestCase):
    def resolve(self, s, conf=None, role="work"):
        with mock.patch.object(runner, "settings", lambda: s):
            return runner.resolve(conf, role)

    def test_empty_cards_follow_global_agent(self):
        s = st(agent="claude")
        for role in ("work", "review", "check", "chat"):
            self.assertEqual(self.resolve(s, role=role), {"tool": "claude", "model": None, "effort": None, "ultracode": False})

    def test_repo_over_role_over_global(self):
        s = st(agent="codex", agents={"work": {"tool": "claude", "model": "opus", "effort": "high"},
                                      "review": {"tool": "claude", "model": "sonnet"}})
        self.assertEqual(self.resolve(s)["model"], "opus")  # role card
        a = self.resolve(s, {"tool": "codex", "model": "gpt-5"})  # repo wins as a whole
        self.assertEqual((a["tool"], a["model"], a["effort"]), ("codex", "gpt-5", None))
        a = self.resolve(s, {"effort": "low"})  # repo without a tool: the role card's tool
        self.assertEqual((a["tool"], a["model"], a["effort"]), ("claude", None, "low"))
        self.assertEqual(self.resolve(s, {}, "review")["model"], "sonnet")
        self.assertEqual(self.resolve(s, None, "check")["tool"], "codex")  # no check card: global
        self.assertEqual(self.resolve(s, {"model": None}, "check")["tool"], "codex")  # all-empty repo entry = none

    def test_chat_role_independent_of_work_and_supports_override(self):
        s = st(agent="codex", agents={
            "work": {"tool": "codex", "model": "gpt-5", "effort": "high"},
            "chat": {"tool": "claude", "model": "sonnet", "effort": "medium"},
        })
        self.assertEqual(
            self.resolve(s, None, "chat"),
            {"tool": "claude", "model": "sonnet", "effort": "medium", "ultracode": False},
        )
        # Conversation override without tool inherits global.agents.chat.tool
        self.assertEqual(
            self.resolve(s, {"model": "opus", "effort": "high"}, "chat"),
            {"tool": "claude", "model": "opus", "effort": "high", "ultracode": False},
        )
        # Conversation override with explicit tool wins as a whole
        self.assertEqual(
            self.resolve(s, {"tool": "codex", "model": "gpt-5.4"}, "chat"),
            {"tool": "codex", "model": "gpt-5.4", "effort": None, "ultracode": False},
        )

    def test_each_automation_runs_its_roles_tool(self):
        s = st(agent="codex", agents={"review": {"tool": "claude"}, "check": {"tool": "claude", "model": "haiku"}})
        self.assertEqual({a[0] for a in automation.AUTOMATIONS}, set(runner.AUTOMATION_ROLES))
        with tempfile.TemporaryDirectory() as tmp, mock.patch.object(runner, "settings", lambda: s), \
                mock.patch.object(runner, "LOGS", Path(tmp)), mock.patch.object(runner, "gh_env", lambda e, required: e), \
                mock.patch.object(runner, "asana_rules", lambda: ""), mock.patch.object(accounts, "agent_env", lambda t: {}), \
                mock.patch.object(runner.subprocess, "Popen") as po:
            po.return_value.pid = 1
            got = {}
            for aid, _name, _prompt, _every in automation.AUTOMATIONS:
                h = runner.launch(tmp, "p", f"auto-{aid}", role=runner.AUTOMATION_ROLES[aid])
                meta = json.loads(Path(h.split(" ", 1)[1] + ".json").read_text())
                got[aid] = (meta["agent"], meta["model"])
        self.assertEqual(got, {"dispatch": ("claude", "haiku"), "review": ("claude", None),
                               "diff": ("claude", "haiku"), "cleanup": ("claude", "haiku"),
                               "gardener": ("claude", "haiku")})


class ValidateTest(unittest.TestCase):
    def errors(self, agents, repo_agent=None):
        doc = config_io.effective_config({"settings": {"agents": agents},
                                     "project_map": {"repos": {"r": {"path": "/tmp", "agent": repo_agent}} if repo_agent else {}}})
        with mock.patch.object(G, "agent_models", lambda: {"codex": [], "claude": []}):
            return [e for e in G.validate(doc) if "agent" in e]

    def test_valid(self):
        self.assertEqual(self.errors({}), [])
        self.assertEqual(self.errors({"work": {"tool": "claude", "model": "opus", "effort": "high", "ultracode": True},
                                      "check": {"effort": "low"},
                                      "chat": {"tool": "claude", "model": "sonnet", "effort": "medium"}}), [])
        self.assertEqual(self.errors({"work": {"tool": "agy", "model": "gemini-4-neon-high"}}), [])

    def test_invalid(self):
        self.assertTrue(any("global.agents:" in e for e in self.errors([])))
        self.assertTrue(any("global.agents:" in e for e in self.errors({"unknown": {"tool": "codex"}})))
        self.assertTrue(any("global.agents.review.tool" in e for e in self.errors({"review": {"tool": "gemini"}})))
        self.assertTrue(any("global.agents.chat.tool" in e for e in self.errors({"chat": {"tool": "gemini"}})))
        self.assertTrue(any("global.agents.chat.ultracode" in e for e in self.errors({"chat": {"tool": "codex", "ultracode": True}})))
        self.assertTrue(any("global.agents.work.ultracode" in e for e in self.errors({"work": {"tool": "codex", "ultracode": True}})))
        self.assertTrue(any("global.agents.check:" in e for e in self.errors({"check": "claude"})))
        self.assertTrue(any("global.agents.review.effort" in e for e in self.errors(
            {"review": {"tool": "agy", "model": "gemini-4-neon-high", "effort": "low"}})))

    def test_repo_without_tool_checks_against_the_work_card(self):
        # ultracode needs claude: the repo has no tool, the work card says claude, the global agent is codex
        self.assertEqual(self.errors({"work": {"tool": "claude"}}, {"ultracode": True}), [])
        self.assertTrue(self.errors({}, {"ultracode": True}))


class ModelPoolTest(unittest.TestCase):
    SAMPLE_POOL = [
        {"tool": "claude", "model": "opus", "effort": "medium", "ultracode": False},
        {"tool": "codex", "model": "gpt-6.2-sol", "effort": "high"},
        {"tool": "agy", "model": "gemini-helium-high"},
    ]

    def errors(self, agents, repo_agent=None):
        doc = config_io.effective_config({
            "settings": {"agents": agents},
            "project_map": {"repos": {"r": {"path": "/tmp", "agent": repo_agent}} if repo_agent else {}},
        })
        with mock.patch.object(G, "agent_models", lambda: {"codex": [], "claude": []}):
            return [e for e in G.validate(doc) if "agent" in e]

    def test_work_and_review_pool_validation_accepts_valid_configs(self):
        self.assertEqual(self.errors({
            "work": {"mode": "pool", "pool": self.SAMPLE_POOL},
            "review": {"mode": "pool", "pool": [
                {"tool": "claude", "model": "opus", "ultracode": False},
                {"tool": "claude", "model": "opus", "ultracode": True},
            ]},
        }), [])
        # Single mode with preserved pool (including empty list) is valid
        self.assertEqual(self.errors({
            "work": {"tool": "claude", "model": "opus", "mode": "single", "pool": self.SAMPLE_POOL},
            "review": {"mode": "single", "pool": []},
        }), [])
        # Pool omitted mode behaves like single mode and preserves pool
        self.assertEqual(self.errors({
            "work": {"tool": "codex", "pool": self.SAMPLE_POOL},
        }), [])

    def test_pool_validation_rejects_invalid_configs(self):
        cases = [
            # Non-pool roles reject mode/pool
            ({"check": {"mode": "pool", "pool": self.SAMPLE_POOL}}, None, "global.agents.check.mode"),
            ({"chat": {"mode": "pool", "pool": self.SAMPLE_POOL}}, None, "global.agents.chat.mode"),
            ({"check": {"mode": "single"}}, None, "global.agents.check.mode"),
            ({"chat": {"pool": self.SAMPLE_POOL}}, None, "global.agents.chat.pool"),
            ({}, {"mode": "pool", "pool": self.SAMPLE_POOL}, "repo.r.agent.mode"),
            ({}, {"pool": self.SAMPLE_POOL}, "repo.r.agent.pool"),
            # Invalid mode / empty or missing pool
            ({"work": {"mode": "random", "pool": self.SAMPLE_POOL}}, None, "global.agents.work.mode"),
            ({"work": {"mode": "pool"}}, None, "global.agents.work.pool"),
            ({"work": {"mode": "pool", "pool": None}}, None, "global.agents.work.pool"),
            ({"work": {"mode": "pool", "pool": []}}, None, "global.agents.work.pool"),
            ({"work": {"mode": "pool", "pool": "codex"}}, None, "global.agents.work.pool"),
            # Invalid pool item shapes/fields
            ({"work": {"mode": "pool", "pool": ["claude"]}}, None, "global.agents.work.pool[0]"),
            ({"work": {"mode": "pool", "pool": [{"model": "opus"}]}}, None, "global.agents.work.pool[0].tool"),
            ({"work": {"mode": "pool", "pool": [{"tool": None, "model": "opus"}]}}, None, "global.agents.work.pool[0].tool"),
            ({"work": {"mode": "pool", "pool": [{"tool": "gemini", "model": "x"}]}}, None, "global.agents.work.pool[0].tool"),
            ({"work": {"mode": "pool", "pool": [{"tool": "claude", "model": ""}]}}, None, "global.agents.work.pool[0].model"),
            ({"work": {"mode": "pool", "pool": [{"tool": "claude", "model": "bad name"}]}}, None, "global.agents.work.pool[0].model"),
            ({"work": {"mode": "pool", "pool": [{"tool": "claude", "effort": "ultra"}]}}, None, "global.agents.work.pool[0].effort"),
            ({"work": {"mode": "pool", "pool": [{"tool": "agy", "model": "gemini-helium-high", "effort": "low"}]}},
             None, "global.agents.work.pool[0].effort"),
            ({"work": {"mode": "pool", "pool": [{"tool": "codex", "ultracode": True}]}},
             None, "global.agents.work.pool[0].ultracode"),
            ({"work": {"mode": "pool", "pool": [{"tool": "agy", "ultracode": True}]}},
             None, "global.agents.work.pool[0].ultracode"),
            ({"work": {"mode": "pool", "pool": [{"tool": "claude", "ultracode": 1}]}},
             None, "global.agents.work.pool[0].ultracode"),
            ({"work": {"mode": "pool", "pool": [{"tool": "claude", "model": "opus", "weight": 2}]}},
             None, "weight"),
            ({"work": {"mode": "pool", "pool": [{"tool": "claude", "model": "opus", "unknown": 1}]}},
             None, "unknown"),
            # Duplicates (exact, implicit ultracode=False, implicit effort=None, agy pinned effort)
            ({"work": {"mode": "pool", "pool": [
                {"tool": "claude", "model": "opus", "effort": "medium"},
                {"tool": "claude", "model": "opus", "effort": "medium", "ultracode": False},
            ]}}, None, "중복"),
            ({"review": {"mode": "pool", "pool": [
                {"tool": "codex", "model": "gpt-6.2-sol"},
                {"tool": "codex", "model": "gpt-6.2-sol", "effort": None},
            ]}}, None, "중복"),
            ({"work": {"mode": "pool", "pool": [
                {"tool": "agy", "model": "gemini-helium-high"},
                {"tool": "agy", "model": "gemini-helium-high", "effort": "high"},
            ]}}, None, "중복"),
            # Duplicates are rejected even when mode is single so toggling back to pool stays safe
            ({"work": {"mode": "single", "pool": [
                {"tool": "codex", "model": "gpt-6.2-sol"},
                {"tool": "codex", "model": "gpt-6.2-sol"},
            ]}}, None, "중복"),
        ]
        for agents, repo_agent, needle in cases:
            with self.subTest(agents=agents, repo_agent=repo_agent, needle=needle):
                errs = self.errors(agents, repo_agent=repo_agent)
                self.assertTrue(any(needle in e for e in errs), f"expected {needle!r} in {errs}")

    def test_pool_candidates_and_deterministic_resolve_compat(self):
        s = st(agent="codex", agents={
            "work": {"mode": "pool", "pool": self.SAMPLE_POOL},
            "review": {"tool": "claude", "model": "sonnet", "mode": "single", "pool": self.SAMPLE_POOL},
            "check": {"mode": "pool", "pool": self.SAMPLE_POOL},  # ignored even if injected bypassing validation
        })
        self.assertEqual(agent_env.pool_candidates(None, "work", s), [
            {"tool": "claude", "model": "opus", "effort": "medium", "ultracode": False},
            {"tool": "codex", "model": "gpt-6.2-sol", "effort": "high", "ultracode": False},
            {"tool": "agy", "model": "gemini-helium-high", "effort": None, "ultracode": False},
        ])
        # Empty repo override still uses pool
        self.assertEqual(len(agent_env.pool_candidates({"model": None, "ultracode": False}, "work", s)), 3)
        # Non-empty repo override disables pool
        self.assertEqual(agent_env.pool_candidates({"effort": "low"}, "work", s), [])
        # Single mode and non-pool roles return []
        self.assertEqual(agent_env.pool_candidates(None, "review", s), [])
        self.assertEqual(agent_env.pool_candidates(None, "check", s), [])
        self.assertEqual(agent_env.pool_candidates(None, "chat", s), [])
        # resolve_with_sources remains deterministic using card single fields or global.agent
        vals, srcs = agent_env.resolve_with_sources(None, "work", s)
        self.assertEqual(vals, {"tool": "codex", "model": None, "effort": None, "ultracode": False})
        self.assertEqual(srcs, {"tool": "global", "model": "cli", "effort": "cli", "ultracode": "cli"})
        # describe/format_agent stay compatible
        self.assertEqual(agent_env.format_agent(
            {"tool": "claude", "model": "opus", "effort": "high", "ultracode": True}
        ), "claude opus/high ultracode")
        self.assertEqual(agent_env.format_agent({"tool": "codex", "model": None, "effort": None, "ultracode": False}),
                         "codex")

    def test_single_pool_toggle_preserves_pool_and_export_import_roundtrip(self):
        with tempfile.TemporaryDirectory() as tmp:
            db_path = Path(tmp) / "tp.db"
            with mock.patch.object(runtime, "DB_PATH", db_path), \
                    mock.patch.object(G, "agent_models", lambda: {"codex": [], "claude": []}):
                con = db()
                try:
                    # 1. Save work pool
                    G.set_path("global.agents.work", {"mode": "pool", "pool": self.SAMPLE_POOL}, actor="cli")
                    self.assertEqual(G.get("global.agents.work"), {"mode": "pool", "pool": self.SAMPLE_POOL})

                    # 2. Switch to single while keeping pool
                    G.set_path("global.agents.work.mode", "single", actor="cli")
                    self.assertEqual(G.get("global.agents.work"), {"mode": "single", "pool": self.SAMPLE_POOL})

                    # 3. Export -> reset -> import roundtrip
                    exported = G.export()
                    self.assertEqual(exported["settings"]["agents"]["work"],
                                     {"mode": "single", "pool": self.SAMPLE_POOL})

                    G.set_path("global.agents.work", {"tool": "codex"}, actor="cli")
                    self.assertEqual(G.get("global.agents.work"), {"tool": "codex"})

                    G.import_doc(exported, actor="cli")
                    self.assertEqual(G.get("global.agents.work"), {"mode": "single", "pool": self.SAMPLE_POOL})

                    # 4. Switch back to pool without re-entering candidates
                    G.set_path("global.agents.work.mode", "pool", actor="cli")
                    self.assertEqual(G.get("global.agents.work"), {"mode": "pool", "pool": self.SAMPLE_POOL})
                finally:
                    con.close()
                    config_io.config_cache_clear()


class AccountsTest(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp())
        self.bin = self.tmp / "bin"
        self.bin.mkdir()
        self.home = self.tmp / "home"
        (self.home / ".codex").mkdir(parents=True)
        self.env = mock.patch.dict(os.environ, {"CODEX_HOME": str(self.home / ".codex")})
        self.env.start()
        for k in ("ANTHROPIC_API_KEY", "OPENAI_API_KEY", "TP_MODE", "CLAUDE_CONFIG_DIR", "CLAUDE_CODE_USE_BEDROCK", "CLAUDE_CODE_USE_VERTEX"):
            os.environ.pop(k, None)

    def tearDown(self):
        self.env.stop()

    def fake(self, tool):
        f = self.bin / tool
        f.write_text(f"#!/bin/sh\necho '{tool} 9.9'\n")
        f.chmod(0o755)

    def detect(self, creds=()):
        with mock.patch.object(accounts, "agent_path", lambda: str(self.bin)), \
                mock.patch.object(accounts.U, "_creds", lambda: list(creds)), \
                mock.patch.object(accounts, "claude_saved", lambda: None), \
                mock.patch.object(accounts.Path, "home", lambda: self.home):
            return accounts.detect()

    def test_cli_missing(self):
        t = self.detect()["tools"]
        self.assertEqual(t["claude"], {"installed": False, "version": None, "logged_in": False, "account": [],
                                       "method": None, "saved": None})
        self.assertFalse(t["codex"]["installed"])

    def test_installed_not_logged_in(self):
        self.fake("claude")
        self.fake("codex")
        t = self.detect()["tools"]
        self.assertEqual((t["claude"]["installed"], t["claude"]["version"], t["claude"]["logged_in"]), (True, "claude 9.9", False))
        self.assertEqual((t["codex"]["logged_in"], t["codex"]["method"]), (False, None))

    def test_logged_in_shows_account_never_token(self):
        self.fake("claude")
        self.fake("codex")
        (self.home / ".claude.json").write_text(json.dumps({"oauthAccount": {"emailAddress": "a@x.test", "organizationName": "Org"}}))
        claims = base64.urlsafe_b64encode(json.dumps({"email": "b@x.test", "https://api.openai.com/auth": {"chatgpt_plan_type": "pro"}}).encode()).decode().rstrip("=")
        (self.home / ".codex" / "auth.json").write_text(json.dumps({"tokens": {"id_token": f"h.{claims}.s", "access_token": "SECRET-A"}}))
        d = self.detect([{"accessToken": "SECRET-C", "subscriptionType": "max"}])
        self.assertEqual(d["tools"]["claude"]["account"], ["a@x.test", "Org", "max 플랜"])
        self.assertEqual(d["tools"]["codex"]["account"], ["b@x.test", "ChatGPT pro"])
        self.assertEqual({tool for tool, t in d["tools"].items() if t["logged_in"] and t["method"] == "cli"},
                         {"claude", "codex"})
        self.assertNotIn("SECRET", json.dumps(d))

    def test_docker_flag(self):
        self.fake("codex")
        with mock.patch.dict(os.environ, {"TP_MODE": "docker"}):
            d = self.detect()
        self.assertTrue(d["docker"])

    def test_current_cli_status_overrides_leftover_credentials(self):
        self.fake("claude")
        self.fake("codex")
        (self.bin / "claude").write_text('#!/bin/sh\nprintf \'{"loggedIn": false}\\n\'\nexit 1\n')
        (self.bin / "codex").write_text('#!/bin/sh\necho "Error checking login status: invalid credential JSON" >&2\nexit 1\n')
        (self.home / ".codex" / "auth.json").write_text('{"tokens":{"access_token":"stale"}}')
        tools = self.detect([{"accessToken": "stale", "expiresAt": 1}])["tools"]
        self.assertFalse(tools["claude"]["logged_in"])
        self.assertFalse(tools["codex"]["logged_in"])


if __name__ == "__main__":
    unittest.main()
