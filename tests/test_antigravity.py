import io
import json
import os
import sqlite3
import sys
import tempfile
import time
import unittest
from pathlib import Path
from unittest import mock

import test_lan

from ticket_pilot import accounts, antigravity as AGY, chat, runner
from ticket_pilot import secrets as tp_secrets
from ticket_pilot.http_api import connections
from ticket_pilot.storage import config_io
from ticket_pilot.storage import db as storage_db
from ticket_pilot.storage import records
from ticket_pilot.storage import schema

SID = "055a398f-db14-4c5f-abbb-1bf03f8120a7"
NEON = "gemini-4-neon-high"
KEY = "fixture." + "x" * 28
USAGE = {
    "status": "SUCCESS",
    "command": {"name": "usage", "data": {"groups": [
        {"name": "Gemini Models", "buckets": [
            {"name": "Weekly Limit", "remaining_fraction": 0.74, "reset_time": "2026-11-23T10:00:00Z"},
            {"name": "Five Hour Limit", "remaining_fraction": 0, "remaining_amount": 0},
        ]},
        {"name": "Claude and GPT Models", "buckets": [
            {"name": "Weekly Limit", "remaining_fraction": 1},
            {"name": "Five Hour Limit", "disabled": True, "remaining_fraction": 0},
        ]},
    ]}},
}
FAKE_AGY = """
import json, os, pathlib, sys
args = sys.argv[1:]
login = pathlib.Path.home() / "agy-login"
if args == ["--version"]:
    print("1.5.12")
elif args[-1] == "models":
    if not (login.exists() or os.environ.get("GEMINI_API_KEY")):
        print("Please sign in to view available models", file=sys.stderr)
        sys.exit(1)
    if os.environ.get("GEMINI_API_KEY"):
        assert any("modelProvider" in a for a in args)
    print("gemini-3.8-flash-high\\tGemini 3.8 Flash (High)")
    if os.environ.get("GEMINI_API_KEY") or login.read_text() == "neon":
        print("gemini-4-neon-high\\tGemini 4 Neon (High)")
elif "/model" in args:
    assert sys.stdin.isatty()
    print("https://accounts.google.com/o/oauth2/auth?state=fixture", flush=True)
    if input().strip() == "fixture-code":
        login.write_text("plus")
    else:
        sys.exit(1)
elif "/usage" in args:
    print(json.dumps(USAGE_FIXTURE))
else:
    assert "--input-format" in args and "--output-format" in args
    assert args[args.index("--model") + 1] == "gemini-4-neon-high"
    text = json.loads(sys.stdin.readline())["message"]["content"]
    if text == "check saved key":
        assert os.environ.get("GEMINI_API_KEY") == KEY_FIXTURE
        assert json.loads(args[args.index("--settings") + 1])["modelProvider"] == "gemini"
    if text == "fail":
        print(json.dumps({"event": "result", "result": {"status": "ERROR", "error": "model unavailable"}}))
        sys.exit(0)
    if "--conversation" in args:
        assert args[args.index("--conversation") + 1] == "CONVERSATION_ID"
        assert "chat attach <path>..." in text and text.splitlines()[-1] == "second turn"
        assert pathlib.Path(os.environ["TP_DB"]) == pathlib.Path.cwd() / "chat.db"
    elif "second turn" in text:
        sys.exit(1)
    result = {"status": "SUCCESS", "conversation_id": "CONVERSATION_ID", "response": text.splitlines()[-1]}
    print("non-interactive CLI diagnostic", file=sys.stderr)
    print(json.dumps({"event": "result", "result": result}))
"""
FAKE_SECURITY = """
import json, os, pathlib, sys
store = pathlib.Path(os.environ["TP_SECRETS_FILE"])
if sys.argv[1:] == ["find-generic-password", "-s", "ticket-pilot-antigravity", "-a", "api_key", "-w"] and store.exists():
    key = json.loads(store.read_text()).get("ticket-pilot-antigravity", {}).get("api_key")
    if key:
        print(key)
        sys.exit(0)
sys.exit(1)
"""


class TestAntigravity(unittest.TestCase):
    call = test_lan.LanTest.call

    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.work = Path(tmp.name)
        agy = self.work / "agy"
        agy.write_text(f"#!{sys.executable}\n" + FAKE_AGY.replace("USAGE_FIXTURE", repr(USAGE))
                       .replace("CONVERSATION_ID", SID).replace("KEY_FIXTURE", repr(KEY)))
        agy.chmod(0o755)
        # The detached adapter has its own process. Stub its keychain reads on macOS.
        if sys.platform == "darwin":
            security = self.work / "security"
            security.write_text(f"#!{sys.executable}\n" + FAKE_SECURITY)
            security.chmod(0o755)
        for tool in ("codex", "claude"):
            exe = self.work / tool
            exe.write_text("#!/bin/sh\necho 1.0\n")
            exe.chmod(0o755)
        secrets = self.work / "secrets.json"
        for patch in (
            mock.patch.dict(os.environ, {"HOME": tmp.name, "PATH": f"{tmp.name}:/usr/bin:/bin", "CODEX_HOME": tmp.name,
                                         "TP_SECRETS_FILE": str(secrets)}, clear=True),
            mock.patch.object(tp_secrets, "KEYCHAIN", False),
            mock.patch.object(tp_secrets, "SECRETS_FILE", secrets),
            mock.patch.object(runner, "LOGS", self.work / "logs"),
            mock.patch.object(runner, "asana_rules", lambda: ""),
            mock.patch.object(runner, "gh_env", lambda env, required: env),
            mock.patch.object(accounts.U, "_creds", lambda: []),
            mock.patch.object(AGY, "_model_cache", None),
            mock.patch.object(AGY, "_account_cache", None),
        ):
            patch.start()
            self.addCleanup(patch.stop)
        self.addCleanup(accounts.cancel, "agy")
        connections.clear_agent_usage_cache()
        self.addCleanup(connections.clear_agent_usage_cache)

    def test_accounts_usage_and_logout_via_http(self):
        test_lan.LanTest.setUp(self)
        self.work.joinpath("auth.json").write_text('{"tokens":{"access_token":"fixture"}}')
        # Both Claude and Codex have saved usage. Only the installed and authenticated tool is returned.
        con = storage_db.db()
        for tool in ("claude", "codex"):
            records.meta_set(con, f"{tool}_usage", {"checked_at": records.now(), "cached": True})
        con.commit()
        status, body, _ = self.call("GET", "/api/agents/usage", ip="127.0.0.1")
        self.assertEqual((status, list(body)), (200, ["codex"]))
        base = "/api/agents/agy"
        st, login, _ = self.call("POST", base + "/login", {}, ip="127.0.0.1")
        self.assertEqual((st, login["state"]), (200, "pending"))
        st, _, _ = self.call("POST", base + "/login/code", {"code": "fixture-code"}, ip="127.0.0.1")
        self.assertEqual(st, 200)
        st, body, _ = self.call("GET", "/api/agents/accounts", ip="127.0.0.1")
        agy = body["tools"]["agy"]
        self.assertEqual((st, agy["installed"], agy["logged_in"], agy["method"]), (200, True, True, "cli"))
        self.assertEqual([m["id"] for m in agy["models"]], ["gemini-3.8-flash-high"])
        self.assertIn("Plus", agy["neon_reason"])
        _, body, _ = self.call("GET", "/api/agents/usage", ip="127.0.0.1")
        self.assertEqual(set(body), {"codex", "agy"})
        self.assertEqual([g["name"] for g in body["agy"]["groups"]], ["Gemini Models", "Claude and GPT Models"])
        self.assertEqual(body["agy"]["groups"][0]["limits"][1],
                         {"name": "Five Hour Limit", "remaining": 0, "reset_at": None, "used": 100})
        self.work.joinpath("agy-login").unlink()
        _, body, _ = self.call("GET", "/api/agents/usage", ip="127.0.0.1")
        self.assertEqual(set(body), {"codex", "agy"})
        _, body, _ = self.call("GET", "/api/agents/usage?refresh=1", ip="127.0.0.1")
        self.assertEqual(list(body), ["codex"])
        self.work.joinpath("auth.json").unlink()
        _, body, _ = self.call("GET", "/api/agents/usage?refresh=1", ip="127.0.0.1")
        self.assertEqual(body, {})

    def test_api_key_verification_model_catalog_and_disconnect(self):
        test_lan.LanTest.setUp(self)
        api_reply = {"models": [{"name": "models/gemini-4-neon", "supportedGenerationMethods": ["generateContent"]}]}
        with mock.patch.object(AGY.urllib.request, "urlopen", return_value=io.BytesIO(json.dumps(api_reply).encode())) as request:
            self.assertEqual(self.call("POST", "/api/agents/agy/apikey", {"key": KEY}, ip="127.0.0.1")[0], 200)
        self.assertEqual(request.call_args.args[0].get_header("X-goog-api-key"), KEY)
        _, body, _ = self.call("GET", "/api/agents/accounts", ip="127.0.0.1")
        agy = body["tools"]["agy"]
        self.assertEqual((agy["method"], agy["saved"], agy["neon_reason"]), ("api_key", "api_key", None))
        self.assertEqual([m["id"] for m in agy["models"]], [NEON])
        self.assertNotIn(KEY, json.dumps(body))
        _, body, _ = self.call("GET", "/api/agents/usage", ip="127.0.0.1")
        self.assertEqual(body, {"agy": {"error": "unsupported_auth"}})
        self.assertEqual(self.call("POST", "/api/agents/agy/logout", {}, ip="127.0.0.1")[0], 200)
        self.assertIsNone(tp_secrets.secret_get(AGY.SERVICE, AGY.API_KEY))

    def test_account_cache_shared_between_accounts_and_agent_models(self):
        from ticket_pilot import config as G

        test_lan.LanTest.setUp(self)
        self.work.joinpath("agy-login").write_text("neon")
        calls = 0
        real_run = AGY.subprocess.run

        def counting_run(cmd, *args, **kwargs):
            nonlocal calls
            if cmd and cmd[-1] == "models":
                calls += 1
            return real_run(cmd, *args, **kwargs)

        with mock.patch.object(AGY.subprocess, "run", side_effect=counting_run), \
                mock.patch.object(G, "codex_models", return_value=[]):
            st, acc, _ = self.call("GET", "/api/agents/accounts", ip="127.0.0.1")
            self.assertEqual(st, 200)
            self.assertEqual(calls, 1)
            self.assertEqual(acc["tools"]["agy"]["account"], ["Google 계정"])

            # /api/config/agent-models reuses the cached agy account/models without invoking `agy models` again.
            st, models, _ = self.call("GET", "/api/config/agent-models", ip="127.0.0.1")
            self.assertEqual(st, 200)
            self.assertEqual(calls, 1)
            self.assertIn(NEON, [m["id"] for m in models["agent_models"]["agy"]])

            # Manual refresh bypasses the cache.
            st, _, _ = self.call("GET", "/api/config/agent-models?refresh=1", ip="127.0.0.1")
            self.assertEqual(st, 200)
            self.assertEqual(calls, 2)
            st, _, _ = self.call("GET", "/api/agents/accounts?refresh=1", ip="127.0.0.1")
            self.assertEqual(st, 200)
            self.assertEqual(calls, 3)

    def test_agent_usage_cache_hit_ttl_refresh_and_auth_invalidation(self):
        test_lan.LanTest.setUp(self)
        self.work.joinpath("agy-login").write_text("neon")
        detect_calls: list[bool] = []
        usage_calls = 0
        real_detect = accounts.detect
        real_usage = AGY.usage

        def counting_detect(*, versions: bool = True, refresh: bool = False):
            detect_calls.append(refresh)
            return real_detect(versions=versions, refresh=refresh)

        def counting_usage(exe: str, method: str):
            nonlocal usage_calls
            usage_calls += 1
            return real_usage(exe, method)

        now_t = [1000.0]
        with mock.patch.object(connections.A, "detect", side_effect=counting_detect), \
                mock.patch.object(connections.AGY, "usage", side_effect=counting_usage), \
                mock.patch.object(connections.time, "monotonic", side_effect=lambda: now_t[0]):
            st, body1, _ = self.call("GET", "/api/agents/usage", ip="127.0.0.1")
            self.assertEqual(st, 200)
            self.assertIn("agy", body1)
            self.assertEqual(detect_calls, [False])
            self.assertEqual(usage_calls, 1)

            # Warm cache hit: neither A.detect nor AGY.usage is invoked again.
            st, body2, _ = self.call("GET", "/api/agents/usage", ip="127.0.0.1")
            self.assertEqual(st, 200)
            self.assertEqual(body2, body1)
            self.assertEqual(detect_calls, [False])
            self.assertEqual(usage_calls, 1)

            # Explicit ?refresh=1 forces A.detect(..., refresh=True) and AGY.usage.
            st, body3, _ = self.call("GET", "/api/agents/usage?refresh=1", ip="127.0.0.1")
            self.assertEqual(st, 200)
            self.assertEqual(body3, body1)
            self.assertEqual(detect_calls, [False, True])
            self.assertEqual(usage_calls, 2)

            # Advancing past TTL expires the cache and triggers a fresh lookup (with refresh=False).
            now_t[0] += connections.AGENT_USAGE_TTL_S + 1.0
            st, body4, _ = self.call("GET", "/api/agents/usage", ip="127.0.0.1")
            self.assertEqual(st, 200)
            self.assertEqual(body4, body1)
            self.assertEqual(detect_calls, [False, True, False])
            self.assertEqual(usage_calls, 3)

            # Saving an API key invalidates the usage cache immediately.
            api_reply = {"models": [{"name": "models/gemini-4-neon", "supportedGenerationMethods": ["generateContent"]}]}
            with mock.patch.object(AGY.urllib.request, "urlopen", return_value=io.BytesIO(json.dumps(api_reply).encode())):
                self.assertEqual(self.call("POST", "/api/agents/agy/apikey", {"key": KEY}, ip="127.0.0.1")[0], 200)
            st, body5, _ = self.call("GET", "/api/agents/usage", ip="127.0.0.1")
            self.assertEqual((st, body5), (200, {"agy": {"error": "unsupported_auth"}}))
            self.assertEqual(len(detect_calls), 4)

            # Logging out invalidates the usage cache immediately as well.
            self.work.joinpath("agy-login").unlink()
            self.assertEqual(self.call("POST", "/api/agents/agy/logout", {}, ip="127.0.0.1")[0], 200)
            st, body6, _ = self.call("GET", "/api/agents/usage", ip="127.0.0.1")
            self.assertEqual((st, body6), (200, {}))
            self.assertEqual(len(detect_calls), 5)

    def wait_for(self, handle):
        end = time.monotonic() + 5
        while time.monotonic() < end:
            alive, code = runner.agent_state(handle)
            if not alive:
                return code
            time.sleep(0.01)
        self.fail("agy did not exit")

    def test_saved_key_is_only_in_agy_environment(self):
        tp_secrets.secret_set(AGY.SERVICE, AGY.API_KEY, KEY)
        setup = 'if [ "${GEMINI_API_KEY+x}" = x ]; then echo present; else echo absent; fi > setup-key; exit 17'
        with mock.patch.object(runner, "settings", return_value=config_io.DEFAULT_SETTINGS):
            handle = runner.launch(str(self.work), "check saved key", "fixture", setup=setup,
                                   agent={"tool": "agy", "model": NEON})
            self.assertEqual(self.wait_for(handle), 0)
        self.assertEqual((self.work / "setup-key").read_text().strip(), "absent")
        self.assertEqual(runner.last_message(handle), "check saved key")
        _, log = runner._parts(handle)
        self.assertIn("worktree setup failed (17)", log.read_text())
        for path in (log, Path(f"{log}.json")):
            self.assertNotIn(KEY, path.read_text())

    def test_runner_roles_and_two_chat_turns(self):
        con = sqlite3.connect(":memory:")
        self.addCleanup(con.close)
        con.row_factory = sqlite3.Row
        con.executescript(schema.SCHEMA)
        storage_db._migrate(con)
        agent = {"tool": "agy", "model": NEON}
        config = {**config_io.DEFAULT_SETTINGS, "agents": dict.fromkeys(("work", "review", "chat"), agent)}
        pm = {"repos": {"r": {"path": str(self.work)}}, "projects": [
            {"id": "p", "name": "Project", "source": "none", "repos": [{"repo": "r", "default": True}]}]}
        with mock.patch.object(runner, "settings", return_value=config), mock.patch.object(chat, "db", return_value=con), \
                mock.patch.object(chat, "project_map", return_value=pm), \
                mock.patch.dict(os.environ, {"TP_DB": os.path.relpath(self.work / "chat.db")}):
            for role, response in (("work", "ticket output"), ("review", "review output")):
                handle = runner.launch(str(self.work), response, "fixture", role=role)
                self.assertEqual(self.wait_for(handle), 0)
                self.assertEqual(runner.last_message(handle), response)
                self.assertEqual(runner.resume_cmd(handle), f"agy --conversation {SID}")
            handle = runner.launch(str(self.work), "fail", "fixture", role="review", split_stderr=True)
            self.assertEqual(self.wait_for(handle), 1)
            self.assertEqual(runner.last_message(handle), "")
            self.assertEqual(runner.session(handle), ("agy", None))

            cid = chat.create("p")
            for prompt in ("first turn", "second turn"):
                turn = chat.send(cid, prompt)
                handle = con.execute("SELECT handle FROM chat_messages WHERE id=?", (turn,)).fetchone()[0]
                self.assertEqual(self.wait_for(handle), 0)
                self.assertEqual(chat.messages(cid)["messages"][-1]["text"], prompt)
                self.assertEqual(con.execute("SELECT session FROM chat_conversations WHERE id=?", (cid,)).fetchone()[0], SID)

    def test_run_turn_records_conversation_id_early_on_failure_and_abort(self):
        # 1) Streaming event emits conversation_id, then process aborts non-zero without a result event.
        abort_script = (
            "import json, sys; sys.stdin.readline(); "
            f"print(json.dumps({{'event': 'init', 'conversation_id': 'not-a-uuid'}}), flush=True); "
            f"print(json.dumps({{'event': 'init', 'conversation_id': {SID!r}}}), flush=True); "
            "sys.exit(2)"
        )
        log = self.work / "abort.log"
        with mock.patch.object(sys, "stdin", io.StringIO("hello")), mock.patch.object(sys, "stderr", io.StringIO()):
            code = AGY.run_turn(str(log), [sys.executable, "-c", abort_script])
        self.assertEqual(code, 2)
        self.assertEqual(Path(f"{log}.conversation").read_text(), SID)
        self.assertFalse(Path(f"{log}.last").exists())

        # 2) Result event has status=ERROR with conversation_id inside result.
        error_script = (
            "import json, sys; sys.stdin.readline(); "
            f"print(json.dumps({{'event': 'result', 'result': {{'status': 'ERROR', 'conversation_id': {SID!r}, 'error': 'boom'}}}}), flush=True)"
        )
        log_err = self.work / "error.log"
        with mock.patch.object(sys, "stdin", io.StringIO("hello")), mock.patch.object(sys, "stderr", io.StringIO()):
            code = AGY.run_turn(str(log_err), [sys.executable, "-c", error_script])
        self.assertEqual(code, 1)
        self.assertEqual(Path(f"{log_err}.conversation").read_text(), SID)

        # 3) Mid-turn persistence: conversation file is written before the child process exits.
        conv_file = self.work / "live.log.conversation"
        live_script = (
            "import json, pathlib, sys, time; sys.stdin.readline(); "
            f"print(json.dumps({{'event': 'session', 'conversation_id': {SID!r}}}), flush=True); "
            f"p = pathlib.Path({str(conv_file)!r}); "
            "deadline = time.monotonic() + 3\n"
            "while not p.exists() and time.monotonic() < deadline: time.sleep(0.02)\n"
            "sys.exit(0 if p.exists() else 9)"
        )
        with mock.patch.object(sys, "stdin", io.StringIO("hello")), mock.patch.object(sys, "stderr", io.StringIO()):
            code = AGY.run_turn(str(self.work / "live.log"), [sys.executable, "-c", live_script])
        # Child exited 0 only if it observed <log>.conversation while still running; run_turn returns 1 (no SUCCESS result).
        self.assertEqual(code, 1)
        self.assertEqual(conv_file.read_text(), SID)


if __name__ == "__main__":
    unittest.main()
