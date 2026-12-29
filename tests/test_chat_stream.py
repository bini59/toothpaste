"""Incremental per-agent stream parsing and /api/chat/stream SSE tests."""
from __future__ import annotations

import http.client
import io
import json
import os
import sys
import tempfile
import threading
import time
import unittest
from contextlib import closing
from pathlib import Path
from unittest import mock

import _fast_db
from ticket_pilot import antigravity as AGY
from ticket_pilot import chat, config, lan as L, runner, server
from ticket_pilot import runtime
from ticket_pilot.storage import config_io
from ticket_pilot.storage import db as storage_db
from ticket_pilot.agents import stream as agent_stream
from ticket_pilot.http_api import chat as chat_api, stream as sse_stream
from ticket_pilot.storage import connection

AGY_SID = "055a398f-db14-4c5f-abbb-1bf03f8120a7"
CODEX_SID = "01a2261a-cd0a-7090-a464-6ac7d72333aa"


def _read_sse_frame(resp):
    event = None
    data = None
    event_id = None
    comments = []
    while True:
        line = resp.fp.readline()
        if not line:
            return None, None, event_id, comments
        text = line.decode("utf-8", errors="replace").rstrip("\r\n")
        if text == "":
            if event is not None or data is not None or comments:
                return event or "message", data, event_id, comments
            continue
        if text.startswith(":"):
            comments.append(text)
        elif text.startswith("id:"):
            event_id = text[3:].strip()
        elif text.startswith("event:"):
            event = text[6:].strip()
        elif text.startswith("data:"):
            raw = text[5:].strip()
            data = json.loads(raw) if raw else None


class AgentStreamParserTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name).resolve()

    def test_agy_incremental_events_and_partial_utf8_chunks(self):
        log = self.root / "agy.log"
        stream_file = Path(f"{log}.stream.jsonl")
        reader = agent_stream.TurnStreamReader(log, "agy")

        self.assertEqual(reader.poll(), [])

        # Write a partial line ending mid-UTF-8 multibyte character ("안") + mid-JSON.
        line1 = json.dumps({
            "event": "step_update",
            "step_update": {"step_index": 1, "step_type": "agent_thought", "state": "ACTIVE"},
        }) + "\n"
        line2 = json.dumps({
            "event": "step_update",
            "step_update": {
                "step_index": 2,
                "step_type": "tool",
                "tool_call_id": "t-1",
                "tool_name": "run_command",
                "state": "ACTIVE",
                "tool_info": {"call": {"command": "pytest -q"}},
            },
        }) + "\n"
        line3_bytes = (json.dumps({
            "event": "step_update",
            "step_update": {"step_index": 3, "step_type": "agent_response", "text_delta": "안녕"},
        }, ensure_ascii=False) + "\n").encode("utf-8")
        split_at = line3_bytes.index("안".encode()) + 1
        stream_file.write_bytes(line1.encode("utf-8") + line2.encode("utf-8") + line3_bytes[:split_at])

        events = reader.poll()
        self.assertEqual(events, [
            {"type": "status", "phase": "thinking", "detail": ""},
            {"type": "tool", "id": "t-1", "name": "run_command", "status": "running", "summary": "pytest -q"},
        ])

        # Finish the partial UTF-8 line, complete same step with cumulative text (no duplicate!),
        # complete tool with exit_code=1, add cumulative text on step 4, then result.
        tail = line3_bytes[split_at:] + (
            json.dumps({
                "event": "step_update",
                "step_update": {
                    "step_index": 3,
                    "step_type": "agent_response",
                    "state": "DONE",
                    "text": "안녕",
                },
            }, ensure_ascii=False) + "\n"
            + json.dumps({
                "event": "step_update",
                "step_update": {
                    "step_index": 2,
                    "step_type": "tool",
                    "tool_call_id": "t-1",
                    "tool_name": "run_command",
                    "state": "DONE",
                    "tool_info": {"call": {"command": "pytest -q"}, "result": {"exit_code": 1}},
                },
            }) + "\n"
            + json.dumps({
                "event": "step_update",
                "step_update": {"step_index": 4, "step_type": "agent_response", "text": "하세요"},
            }, ensure_ascii=False) + "\n"
            + json.dumps({
                "event": "step_update",
                "step_update": {"step_index": 4, "step_type": "agent_response", "text": "하세요!"},
            }, ensure_ascii=False) + "\n"
            + json.dumps({
                "event": "result",
                "result": {"status": "SUCCESS", "response": "안녕하세요!"},
            }, ensure_ascii=False) + "\n"
        ).encode("utf-8")
        with stream_file.open("ab") as fh:
            fh.write(tail)

        events2 = reader.poll(eof=True)
        self.assertEqual(events2, [
            {"type": "delta", "text": "안녕"},
            {"type": "tool", "id": "t-1", "name": "run_command", "status": "failed", "summary": "pytest -q"},
            {"type": "delta", "text": "하세요"},
            {"type": "delta", "text": "!"},
        ])
        self.assertEqual(reader.snapshot(), {
            "text": "안녕하세요!",
            "tools": [{"id": "t-1", "name": "run_command", "status": "failed", "summary": "pytest -q"}],
            "log": "",
        })

        # If nothing streamed via step_update, result.response fills text.
        quiet_log = self.root / "agy-quiet.log"
        Path(f"{quiet_log}.stream.jsonl").write_text(
            json.dumps({"event": "result", "result": {"status": "SUCCESS", "response": "only result"}}) + "\n",
            encoding="utf-8",
        )
        quiet_reader = agent_stream.TurnStreamReader(quiet_log, "agy")
        self.assertEqual(quiet_reader.poll(eof=True), [{"type": "delta", "text": "only result"}])

        # Error result emits error status.
        err_log = self.root / "agy-err.log"
        Path(f"{err_log}.stream.jsonl").write_text(
            json.dumps({"event": "result", "result": {"status": "ERROR", "error": "quota exceeded"}}) + "\n",
            encoding="utf-8",
        )
        err_reader = agent_stream.TurnStreamReader(err_log, "agy")
        self.assertEqual(err_reader.poll(eof=True), [{"type": "status", "phase": "error", "detail": "quota exceeded"}])

    def test_antigravity_run_turn_writes_stream_jsonl_mid_turn(self):
        stream_path = self.root / "live.log.stream.jsonl"
        script = (
            "import json, pathlib, sys, time\n"
            "sys.stdin.readline()\n"
            "print(json.dumps({'event': 'init', 'conversation_id': " + repr(AGY_SID) + "}), flush=True)\n"
            "print(json.dumps({'event': 'step_update', 'step_update': {'step_index': 1, 'step_type': 'agent_response', 'text_delta': 'hi '}}), flush=True)\n"
            "p = pathlib.Path(" + repr(str(stream_path)) + ")\n"
            "deadline = time.monotonic() + 3\n"
            "while time.monotonic() < deadline:\n"
            "    if p.exists() and 'text_delta' in p.read_text(): break\n"
            "    time.sleep(0.02)\n"
            "assert p.exists() and 'text_delta' in p.read_text()\n"
            "print(json.dumps({'event': 'result', 'result': {'status': 'SUCCESS', 'conversation_id': " + repr(AGY_SID) + ", 'response': 'hi there'}}), flush=True)\n"
        )
        with mock.patch.object(sys, "stdin", io.StringIO("hello")), mock.patch.object(sys, "stdout", io.StringIO()):
            code = AGY.run_turn(str(self.root / "live.log"), [sys.executable, "-c", script], stream_events=True)
        self.assertEqual(code, 0)
        lines = [json.loads(ln) for ln in stream_path.read_text(encoding="utf-8").splitlines() if ln.strip()]
        self.assertEqual([ln["event"] for ln in lines], ["init", "step_update", "result"])

        # Without stream_events, .stream.jsonl is not created.
        no_stream_log = self.root / "no-stream.log"
        plain_script = (
            "import json, sys; sys.stdin.readline(); "
            "print(json.dumps({'event': 'result', 'result': {'status': 'SUCCESS', 'conversation_id': "
            + repr(AGY_SID) + ", 'response': 'ok'}}), flush=True)"
        )
        with mock.patch.object(sys, "stdin", io.StringIO("hello")), mock.patch.object(sys, "stdout", io.StringIO()):
            code = AGY.run_turn(str(no_stream_log), [sys.executable, "-c", plain_script], stream_events=False)
        self.assertEqual(code, 0)
        self.assertFalse(Path(f"{no_stream_log}.stream.jsonl").exists())

    def test_claude_incremental_stream_json_tools_and_last_message(self):
        base = {"model": None, "effort": None, "ultracode": False, "session": "s1"}
        self.assertNotIn("--output-format", runner.command({**base, "tool": "claude"}, self.root / "a.log"))
        self.assertNotIn("--include-partial-messages",
                         runner.command({**base, "tool": "claude", "compact": True, "stream_events": True}, self.root / "b.log"))
        cmd = runner.command({**base, "tool": "claude", "stream_events": True}, self.root / "c.log")
        self.assertEqual(cmd[-4:], ["--output-format", "stream-json", "--verbose", "--include-partial-messages"])

        log = self.root / "claude.log"
        reader = agent_stream.TurnStreamReader(log, "claude")
        rows = [
            {"type": "stream_event", "event": {"type": "message_start"}},
            {"type": "stream_event", "event": {"type": "content_block_start", "index": 0, "content_block": {"type": "thinking"}}},
            {"type": "stream_event", "event": {"type": "content_block_start", "index": 1, "content_block": {"type": "text", "text": ""}}},
            {"type": "stream_event", "event": {"type": "content_block_delta", "index": 1, "delta": {"type": "text_delta", "text": "Checking"}}},
            {"type": "stream_event", "event": {"type": "content_block_delta", "index": 1, "delta": {"type": "text_delta", "text": " files"}}},
            {"type": "stream_event", "event": {"type": "content_block_start", "index": 2,
                                               "content_block": {"type": "tool_use", "id": "tu_1", "name": "Read", "input": {}}}},
            {"type": "stream_event", "event": {"type": "content_block_delta", "index": 2,
                                               "delta": {"type": "input_json_delta", "partial_json": '{"file_path": "/repo/app.py"}'}}},
            {"type": "stream_event", "event": {"type": "content_block_stop", "index": 2}},
            # Assistant summary after streamed blocks must NOT duplicate text.
            {"type": "assistant", "message": {"content": [
                {"type": "text", "text": "Checking files"},
                {"type": "tool_use", "id": "tu_1", "name": "Read", "input": {"file_path": "/repo/app.py"}},
            ]}},
            {"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": "tu_1", "is_error": False}]}},
            # Second message adds paragraph separator cleanly and uses assistant fallback when no stream_event deltas came.
            {"type": "stream_event", "event": {"type": "message_start"}},
            {"type": "assistant", "message": {"content": [{"type": "text", "text": "All good."}]}},
            {"type": "result", "subtype": "success", "is_error": False, "result": "Checking files\n\nAll good."},
        ]
        log.write_text("".join(json.dumps(r) + "\n" for r in rows), encoding="utf-8")
        events = reader.poll(eof=True)
        self.assertEqual([e for e in events if e["type"] == "delta"], [
            {"type": "delta", "text": "Checking"},
            {"type": "delta", "text": " files"},
            {"type": "delta", "text": "\n\n"},
            {"type": "delta", "text": "All good."},
        ])
        self.assertEqual([e for e in events if e["type"] == "tool"], [
            {"type": "tool", "id": "tu_1", "name": "Read", "status": "running", "summary": ""},
            {"type": "tool", "id": "tu_1", "name": "Read", "status": "running", "summary": "/repo/app.py"},
            {"type": "tool", "id": "tu_1", "name": "Read", "status": "completed", "summary": "/repo/app.py"},
        ])
        Path(f"{log}.json").write_text(json.dumps({"agent": "claude", "stream_events": True}), encoding="utf-8")
        self.assertEqual(runner.last_message(f"1 {log}"), "Checking files\n\nAll good.")

        # Stopped mid-turn before result: last_message returns clean accumulated text, not raw JSONL.
        mid_log = self.root / "claude-mid.log"
        Path(f"{mid_log}.json").write_text(json.dumps({"agent": "claude", "stream_events": True}), encoding="utf-8")
        mid_log.write_text(json.dumps({"type": "stream_event", "event": {"type": "content_block_delta", "index": 0,
                                       "delta": {"type": "text_delta", "text": "partial answer"}}}) + "\n", encoding="utf-8")
        self.assertEqual(runner.last_message(f"1 {mid_log}"), "partial answer")

        # Tool error marks tool failed.
        err_log = self.root / "claude-err.log"
        err_log.write_text("\n".join(json.dumps(r) for r in [
            {"type": "assistant", "message": {"content": [{"type": "tool_use", "id": "t2", "name": "Bash", "input": {"command": "false"}}]}},
            {"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": "t2", "is_error": True}]}},
            {"type": "result", "subtype": "error_during_execution", "is_error": True, "result": "boom"},
        ]) + "\n", encoding="utf-8")
        err_reader = agent_stream.TurnStreamReader(err_log, "claude")
        err_events = err_reader.poll(eof=True)
        self.assertEqual(err_reader.snapshot()["tools"], [{"id": "t2", "name": "Bash", "status": "failed", "summary": "false"}])
        self.assertIsNotNone(err_reader.tools[0]["started_at"])
        self.assertIsNotNone(err_reader.tools[0]["finished_at"])
        self.assertEqual(err_events[-1], {"type": "status", "phase": "error", "detail": "boom"})

    def test_codex_jsonl_stderr_fallback_and_session(self):
        base = {"model": None, "effort": None, "ultracode": False}
        self.assertNotIn("--json", runner.command({**base, "tool": "codex"}, self.root / "a.log"))
        self.assertIn("--json", runner.command({**base, "tool": "codex", "stream_events": True}, self.root / "b.log"))
        self.assertIn("--json", runner.command({**base, "tool": "codex", "resume": CODEX_SID, "stream_events": True},
                                               self.root / "c.log"))

        log = self.root / "codex.log"
        Path(f"{log}.json").write_text(json.dumps({"agent": "codex", "session": None, "stream_events": True}), encoding="utf-8")
        rows = [
            {"type": "thread.started", "thread_id": CODEX_SID},
            {"type": "turn.started"},
            {"type": "item.completed", "item": {"id": "r1", "type": "reasoning", "text": "Inspecting repo"}},
            {"type": "item.started", "item": {"id": "c1", "type": "command_execution", "command": "git status", "status": "in_progress"}},
            {"type": "item.completed", "item": {"id": "c1", "type": "command_execution", "command": "git status", "status": "completed", "exit_code": 0}},
            {"type": "item.started", "item": {"id": "m1", "type": "mcp_tool_call", "server": "github", "tool": "get_issue", "arguments": {"url": "https://example.test/1"}}},
            {"type": "item.completed", "item": {"id": "m1", "type": "mcp_tool_call", "server": "github", "tool": "get_issue", "status": "completed"}},
            {"type": "item.completed", "item": {"id": "f1", "type": "file_change", "status": "completed",
                                                "changes": [{"path": "a/foo.py"}, {"path": "b/bar.py"}]}},
            {"type": "item.completed", "item": {"id": "w1", "type": "web_search", "query": "python sse"}},
            {"type": "item.started", "item": {"type": "command_execution", "command": "pwd", "status": "in_progress"}},
            {"type": "item.completed", "item": {"type": "command_execution", "command": "pwd", "status": "completed", "exit_code": 0}},
            {"type": "item.agentMessage.delta", "item_id": "msg1", "delta": "Clean "},
            {"type": "item.completed", "item": {"id": "msg1", "type": "agent_message", "text": "Clean answer"}},
            {"type": "item.agentMessage.delta", "item_id": "msg2", "delta": "Next."},
            {"type": "item.completed", "item": {"id": "msg2", "type": "agent_message", "text": "Next."}},
            {"type": "turn.completed"},
        ]
        log.write_text("".join(json.dumps(r) + "\n" for r in rows), encoding="utf-8")
        # Even if stderr also printed exec lines, JSONL tool events take precedence.
        Path(f"{log}.err").write_text("OpenAI Codex v0.172.0\nexec\nls\nsucceeded in 0.1s\n", encoding="utf-8")

        self.assertEqual(runner.session(f"1 {log}"), ("codex", CODEX_SID))
        # Without stream_events=True, thread.started in log is ignored (header-only invariant).
        plain_meta = {"agent": "codex", "session": None, "stream_events": False}
        self.assertEqual(runner.log_session(log, plain_meta), ("codex", None))

        reader = agent_stream.TurnStreamReader(log, "codex")
        events = reader.poll(eof=True)
        self.assertEqual([e for e in events if e["type"] == "delta"], [
            {"type": "delta", "text": "Clean "},
            {"type": "delta", "text": "answer"},
            {"type": "delta", "text": "\n\n"},
            {"type": "delta", "text": "Next."},
        ])
        self.assertEqual([(t["id"], t["name"], t["status"], t["summary"]) for t in reader.tools], [
            ("c1", "command_execution", "completed", "git status"),
            ("m1", "github.get_issue", "completed", "https://example.test/1"),
            ("f1", "file_change", "completed", "foo.py, bar.py"),
            ("w1", "web_search", "completed", "python sse"),
            ("codex-command_execution-1", "command_execution", "completed", "pwd"),
        ])
        self.assertEqual(runner.last_message(f"1 {log}"), "Next.")
        Path(f"{log}.last").write_text("from last file", encoding="utf-8")
        self.assertEqual(runner.last_message(f"1 {log}"), "from last file")

        # Stderr-only fallback parsing when no JSONL tool events exist.
        err_only = self.root / "codex-stderr.log"
        Path(f"{err_only}.err").write_text(
            "thinking\nexec\npytest tests/test_chat_stream.py\nexited 1 in 0.2s\nmcp: context7\n",
            encoding="utf-8",
        )
        err_reader = agent_stream.TurnStreamReader(err_only, "codex")
        err_events = err_reader.poll(eof=True)
        self.assertIn({"type": "status", "phase": "thinking", "detail": ""}, err_events)
        self.assertEqual(err_reader.snapshot()["tools"], [
            {"id": "codex-err-1", "name": "command_execution", "status": "failed", "summary": "pytest tests/test_chat_stream.py"},
            {"id": "codex-err-2", "name": "context7", "status": "running", "summary": ""},
        ])
        self.assertIsNotNone(err_reader.tools[0]["finished_at"])
        self.assertIsNone(err_reader.tools[1]["finished_at"])


class ChatStreamHTTPTest(unittest.TestCase):
    def setUp(self):
        self.addCleanup(mock.patch.stopall)
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name).resolve()
        _fast_db.seed_empty_db(self.root / "tp.db")
        self.bin_dir = self.root / "bin"
        self.bin_dir.mkdir()
        self.ip = ["127.0.0.1"]

        env_patch = {
            "TP_MODE": "host",
            "TP_PUBLIC_URL": "",
            "TP_ORG": "",
            "TP_ADMINS": "",
            "PATH": f"{self.bin_dir}:/usr/bin:/bin",
        }
        for p in (
            mock.patch.dict(os.environ, env_patch),
            mock.patch.object(runtime, "DB_PATH", self.root / "tp.db"),
            mock.patch.object(connection, "_main_connections", {}),
            mock.patch.object(server, "ROOT", self.root),
            mock.patch.object(chat, "DATA", self.root),
            mock.patch.object(chat, "UPLOADS", self.root / "chat-uploads"),
            mock.patch.object(runner, "LOGS", self.root / "agent-logs"),
            mock.patch.object(runner, "agent_path", lambda: f"{self.bin_dir}:/usr/bin:/bin"),
            mock.patch.object(runner, "asana_rules", lambda: ""),
            mock.patch.object(runner, "gh_env", lambda env, required=False: env),
            mock.patch.object(config, "backup_dir", return_value=self.root / "backups"),
            mock.patch.object(chat_api, "STREAM_POLL_INTERVAL", 0.02),
            mock.patch.object(chat_api, "STREAM_DB_INTERVAL", 0.05),
        ):
            p.start()
            self.addCleanup(p.stop)

        config_io.config_cache_clear()
        self.addCleanup(config_io.config_cache_clear)
        config.update_many([
            {"scope": "global", "value": {"owner_name": "Owner", "asana_enabled": False,
                                         "lan_share": {"enabled": True, "org": "example-org"}}},
            {"scope": "repo.dashboard", "value": {"path": str(self.root), "github": "example/dashboard"}},
            {"scope": "project.demo", "value": {"name": "Demo", "source": "github",
                                                "repos": [{"repo": "dashboard", "role": "app", "default": True}]}},
        ], actor="cli")
        self.con = storage_db.db()
        self.addCleanup(connection.close_db, self.con)

        ip = self.ip

        class Handler(server.H):
            def setup(self):
                super().setup()
                self.client_address = (ip[0], self.client_address[1])

        self.srv = server.DashboardHTTPServer(("127.0.0.1", 0), Handler)
        threading.Thread(target=self.srv.serve_forever, args=(0.005,), daemon=True).start()
        self.addCleanup(self.srv.server_close)
        self.addCleanup(self.srv.shutdown)

    def call(self, method, path, body=None, ip="127.0.0.1", **headers):
        self.ip[0] = ip
        if body is not None:
            body = json.dumps(body)
            headers["Content-Type"] = "application/json"
        with closing(http.client.HTTPConnection("127.0.0.1", self.srv.server_port, timeout=5)) as conn:
            conn.request(method, path, body, headers)
            resp = conn.getresponse()
            raw = resp.read()
            data = json.loads(raw) if resp.getheader("Content-Type", "").startswith("application/json") else raw
            return resp.status, data, dict(resp.getheaders())

    def _open_chat_stream(self, path, *, ip="127.0.0.1", cookie=None, port=None):
        self.ip[0] = ip
        conn = http.client.HTTPConnection("127.0.0.1", port or self.srv.server_port, timeout=5)
        self.addCleanup(conn.close)
        headers = {"Cookie": f"{L.COOKIE}={cookie}"} if cookie else {}
        conn.request("GET", path, None, headers)
        resp = conn.getresponse()
        self.addCleanup(resp.close)
        return conn, resp

    def _install_fake_cli(self, tool: str, script_body: str) -> None:
        exe = self.bin_dir / tool
        exe.write_text(f"#!{sys.executable}\n{script_body}", encoding="utf-8")
        exe.chmod(0o755)

    def _collect_until_done(self, resp, limit=40):
        frames = []
        for _ in range(limit):
            ev, data, eid, comments = _read_sse_frame(resp)
            if ev is None:
                break
            frames.append((ev, data, eid, comments))
            if ev == "done":
                # Confirm stream terminates cleanly at EOF after done.
                self.assertEqual(_read_sse_frame(resp)[0], None)
                break
        return frames

    def test_sse_end_to_end_claude_codex_agy(self):
        gate_wait = (
            "deadline = time.monotonic() + 5\n"
            "while not pathlib.Path('__GATE__').exists() and time.monotonic() < deadline:\n"
            "    time.sleep(0.02)\n"
        )
        claude_body = f"""import json, pathlib, sys, time
sys.stdin.read()
print(json.dumps({{"type": "stream_event", "event": {{"type": "message_start"}}}}), flush=True)
print(json.dumps({{"type": "stream_event", "event": {{"type": "content_block_start", "index": 0, "content_block": {{"type": "tool_use", "id": "t1", "name": "Read", "input": {{"file_path": "/a.py"}}}}}}}}), flush=True)
{gate_wait}print(json.dumps({{"type": "user", "message": {{"content": [{{"type": "tool_result", "tool_use_id": "t1", "is_error": False}}]}}}}), flush=True)
print(json.dumps({{"type": "stream_event", "event": {{"type": "content_block_delta", "index": 1, "delta": {{"type": "text_delta", "text": "Hello "}}}}}}), flush=True)
time.sleep(0.03)
print(json.dumps({{"type": "stream_event", "event": {{"type": "content_block_delta", "index": 1, "delta": {{"type": "text_delta", "text": "Claude"}}}}}}), flush=True)
print(json.dumps({{"type": "result", "subtype": "success", "is_error": False, "result": "Hello Claude"}}), flush=True)
"""
        codex_body = f"""import json, pathlib, sys, time
args = sys.argv[1:]
out_file = args[args.index("-o") + 1]
sys.stdin.read()
print(json.dumps({{"type": "thread.started", "thread_id": {CODEX_SID!r}}}), flush=True)
print(json.dumps({{"type": "item.started", "item": {{"id": "c1", "type": "command_execution", "command": "ls", "status": "in_progress"}}}}), flush=True)
{gate_wait}print(json.dumps({{"type": "item.completed", "item": {{"id": "c1", "type": "command_execution", "command": "ls", "status": "completed", "exit_code": 0}}}}), flush=True)
print(json.dumps({{"type": "item.agentMessage.delta", "item_id": "m1", "delta": "Hello "}}), flush=True)
time.sleep(0.03)
print(json.dumps({{"type": "item.completed", "item": {{"id": "m1", "type": "agent_message", "text": "Hello Codex"}}}}), flush=True)
print(json.dumps({{"type": "turn.completed"}}), flush=True)
open(out_file, "w").write("Hello Codex")
"""
        agy_body = f"""import json, pathlib, sys, time
json.loads(sys.stdin.readline())
print(json.dumps({{"event": "init", "conversation_id": {AGY_SID!r}}}), flush=True)
print(json.dumps({{"event": "step_update", "step_update": {{"step_index": 1, "step_type": "tool", "tool_call_id": "g1", "tool_name": "read_file", "state": "ACTIVE", "tool_info": {{"call": {{"Path": "/b.py"}}}}}}}}), flush=True)
{gate_wait}print(json.dumps({{"event": "step_update", "step_update": {{"step_index": 1, "step_type": "tool", "tool_call_id": "g1", "tool_name": "read_file", "state": "DONE", "tool_info": {{"call": {{"Path": "/b.py"}}}}}}}}), flush=True)
print(json.dumps({{"event": "step_update", "step_update": {{"step_index": 2, "step_type": "agent_response", "text_delta": "Hello "}}}}), flush=True)
time.sleep(0.03)
print(json.dumps({{"event": "step_update", "step_update": {{"step_index": 2, "step_type": "agent_response", "text_delta": "Agy"}}}}), flush=True)
print(json.dumps({{"event": "result", "result": {{"status": "SUCCESS", "conversation_id": {AGY_SID!r}, "response": "Hello Agy"}}}}), flush=True)
"""
        for tool, body, expected_text in (
            ("claude", claude_body, "Hello Claude"),
            ("codex", codex_body, "Hello Codex"),
            ("agy", agy_body, "Hello Agy"),
        ):
            with self.subTest(tool=tool):
                gate = self.root / f"sse-release-{tool}.gate"
                self._install_fake_cli(tool, body.replace("'__GATE__'", repr(str(gate))))
                config.update("global", {"agent": tool}, actor="cli")
                cid = self.call("POST", "/api/chat/new", {"project": "demo"})[1]["id"]
                code, sent, _ = self.call("POST", "/api/chat/send", {"id": cid, "text": "hi"})
                self.assertEqual(code, 200)
                turn = sent["turn"]

                _, resp = self._open_chat_stream(f"/api/chat/stream?id={cid}&turn={turn}")
                self.assertEqual(resp.status, 200)
                self.assertTrue(resp.getheader("Content-Type", "").startswith("text/event-stream"))
                self.assertEqual(resp.getheader("Cache-Control"), "no-cache")
                gate.write_text("go")

                frames = self._collect_until_done(resp)
                events = [f[0] for f in frames]
                self.assertEqual(events[0], "ready")
                self.assertEqual(events[-1], "done")

                # Reconstruct text from ready snapshot + deltas.
                ready_data = frames[0][1]
                text_parts = [ready_data["text"]] + [d["text"] for ev, d, _, _ in frames if ev == "delta"]
                self.assertEqual("".join(text_parts), expected_text)

                # Tool transitions recorded.
                tool_events = [d for ev, d, _, _ in frames if ev == "tool"]
                self.assertTrue(any(t["status"] == "running" for t in tool_events)
                                or any(t["status"] == "running" for t in ready_data["tools"]))
                self.assertTrue(any(t["status"] == "completed" for t in tool_events)
                                or any(t["status"] == "completed" for t in ready_data["tools"]))

                done_data = frames[-1][1]
                self.assertEqual(done_data["status"], "completed")
                self.assertFalse(done_data["failed"])
                self.assertEqual(done_data["message"]["text"], expected_text)

                snap = self.call("GET", f"/api/chat/messages?id={cid}")[1]
                self.assertIsNone(snap["busy"])
                self.assertEqual(snap["messages"][-1]["text"], expected_text)

    def test_late_join_snapshot_and_messages_backward_compat(self):
        gate = self.root / "release.gate"
        ready_mark = self.root / "initial.mark"
        script = f"""import json, pathlib, sys, time
sys.stdin.read()
print(json.dumps({{"type": "stream_event", "event": {{"type": "message_start"}}}}), flush=True)
print(json.dumps({{"type": "stream_event", "event": {{"type": "content_block_start", "index": 0, "content_block": {{"type": "tool_use", "id": "t1", "name": "Bash", "input": {{"command": "echo ok"}}}}}}}}), flush=True)
print(json.dumps({{"type": "stream_event", "event": {{"type": "content_block_delta", "index": 1, "delta": {{"type": "text_delta", "text": "First "}}}}}}), flush=True)
print("stderr progress line", file=sys.stderr, flush=True)
pathlib.Path({str(ready_mark)!r}).write_text("1")
deadline = time.monotonic() + 5
while not pathlib.Path({str(gate)!r}).exists() and time.monotonic() < deadline:
    time.sleep(0.02)
print(json.dumps({{"type": "user", "message": {{"content": [{{"type": "tool_result", "tool_use_id": "t1", "is_error": False}}]}}}}), flush=True)
print(json.dumps({{"type": "stream_event", "event": {{"type": "content_block_delta", "index": 1, "delta": {{"type": "text_delta", "text": "Second"}}}}}}), flush=True)
print(json.dumps({{"type": "result", "subtype": "success", "is_error": False, "result": "First Second"}}), flush=True)
"""
        self._install_fake_cli("claude", script)
        config.update("global", {"agent": "claude"}, actor="cli")
        cid = self.call("POST", "/api/chat/new", {"project": "demo"})[1]["id"]
        turn = self.call("POST", "/api/chat/send", {"id": cid, "text": "go"})[1]["turn"]

        deadline = time.monotonic() + 3.0
        while not ready_mark.exists() and time.monotonic() < deadline:
            time.sleep(0.02)
        self.assertTrue(ready_mark.exists())

        # Poll until /api/chat/messages reflects the flushed partial output.
        snap = None
        deadline = time.monotonic() + 2.0
        while time.monotonic() < deadline:
            snap = self.call("GET", f"/api/chat/messages?id={cid}")[1]
            if snap["busy"] and snap["busy"].get("text") == "First ":
                break
            time.sleep(0.02)
        self.assertIsNotNone(snap["busy"])
        self.assertEqual(snap["busy"]["turn"], turn)
        self.assertEqual(snap["busy"]["text"], "First ")
        self.assertEqual(snap["busy"]["tools"], [{"id": "t1", "name": "Bash", "status": "running", "summary": "echo ok"}])
        self.assertIn("stderr progress line", snap["busy"]["log"])
        self.assertIn("since", snap["busy"])

        # Connect SSE mid-turn: ready carries snapshot, and deltas only carry new text.
        _, resp = self._open_chat_stream(f"/api/chat/stream?id={cid}")
        ev, ready, _, _ = _read_sse_frame(resp)
        self.assertEqual(ev, "ready")
        self.assertEqual(ready["turn"], turn)
        self.assertTrue(ready["running"])
        self.assertEqual(ready["text"], "First ")
        self.assertEqual(ready["tools"], [{"id": "t1", "name": "Bash", "status": "running", "summary": "echo ok"}])

        gate.write_text("go")
        rest = self._collect_until_done(resp)
        deltas = [d["text"] for name, d, _, _ in rest if name == "delta"]
        self.assertEqual(deltas, ["Second"])
        self.assertEqual(rest[-1][0], "done")
        self.assertEqual(rest[-1][1]["status"], "completed")

    def test_stream_stop_delete_failure_idle_and_validation(self):
        # 1) Stop mid-turn
        mark = self.root / "stop.mark"
        hold_script = f"""import json, pathlib, sys, time
sys.stdin.read()
print(json.dumps({{"type": "stream_event", "event": {{"type": "content_block_delta", "index": 0, "delta": {{"type": "text_delta", "text": "Partial"}}}}}}), flush=True)
pathlib.Path({str(mark)!r}).write_text("1")
deadline = time.monotonic() + 5
while time.monotonic() < deadline:
    time.sleep(0.05)
"""
        self._install_fake_cli("claude", hold_script)
        config.update("global", {"agent": "claude"}, actor="cli")
        cid = self.call("POST", "/api/chat/new", {"project": "demo"})[1]["id"]
        turn = self.call("POST", "/api/chat/send", {"id": cid, "text": "hold"})[1]["turn"]
        deadline = time.monotonic() + 3.0
        while not mark.exists() and time.monotonic() < deadline:
            time.sleep(0.02)

        _, resp = self._open_chat_stream(f"/api/chat/stream?id={cid}&turn={turn}")
        self.assertEqual(_read_sse_frame(resp)[0], "ready")
        self.assertEqual(self.call("POST", "/api/chat/stop", {"id": cid})[:2], (200, {"ok": True}))
        frames = self._collect_until_done(resp)
        self.assertEqual(frames[-1][0], "done")
        self.assertEqual(frames[-1][1]["status"], "stopped")
        self.assertTrue(frames[-1][1]["failed"])
        self.assertEqual(frames[-1][1]["message"]["text"], "Partial")

        # Reconnecting to idle conversation vs specific finished turn.
        _, idle_resp = self._open_chat_stream(f"/api/chat/stream?id={cid}")
        idle_frames = self._collect_until_done(idle_resp)
        self.assertEqual([f[0] for f in idle_frames], ["ready", "done"])
        self.assertFalse(idle_frames[0][1]["running"])
        self.assertEqual(idle_frames[1][1]["status"], "idle")

        _, turn_resp = self._open_chat_stream(f"/api/chat/stream?id={cid}&turn={turn}")
        turn_frames = self._collect_until_done(turn_resp)
        self.assertEqual(turn_frames[1][1]["status"], "stopped")

        # 2) Delete mid-turn
        mark.unlink()
        cid_del = self.call("POST", "/api/chat/new", {"project": "demo"})[1]["id"]
        self.call("POST", "/api/chat/send", {"id": cid_del, "text": "delete me"})
        deadline = time.monotonic() + 3.0
        while not mark.exists() and time.monotonic() < deadline:
            time.sleep(0.02)
        _, del_resp = self._open_chat_stream(f"/api/chat/stream?id={cid_del}")
        self.assertEqual(_read_sse_frame(del_resp)[0], "ready")
        self.assertEqual(self.call("POST", "/api/chat/delete", {"id": cid_del})[:2], (200, {"ok": True}))
        del_frames = self._collect_until_done(del_resp)
        self.assertEqual(del_frames[-1][0], "done")
        self.assertEqual(del_frames[-1][1]["status"], "deleted")
        self.assertIsNone(del_frames[-1][1]["message"])

        # 3) Non-zero failure
        fail_script = """import sys
sys.stdin.read()
print("bad exit", file=sys.stderr, flush=True)
sys.exit(2)
"""
        self._install_fake_cli("claude", fail_script)
        cid_fail = self.call("POST", "/api/chat/new", {"project": "demo"})[1]["id"]
        fail_turn = self.call("POST", "/api/chat/send", {"id": cid_fail, "text": "fail"})[1]["turn"]
        _, fail_resp = self._open_chat_stream(f"/api/chat/stream?id={cid_fail}&turn={fail_turn}")
        fail_frames = self._collect_until_done(fail_resp)
        self.assertEqual(fail_frames[-1][0], "done")
        self.assertEqual(fail_frames[-1][1]["status"], "failed")
        self.assertTrue(fail_frames[-1][1]["failed"])

        # 4) Validation / error codes
        self.assertEqual(self.call("GET", "/api/chat/stream")[0], 404)
        self.assertEqual(self.call("GET", "/api/chat/stream?id=missing")[0], 404)
        self.assertEqual(self.call("GET", f"/api/chat/stream?id={cid}&turn=abc")[0], 400)
        self.assertEqual(self.call("GET", f"/api/chat/stream?id={cid}&turn=%C2%B2")[0], 400)
        self.assertEqual(self.call("GET", f"/api/chat/stream?id={cid}&turn=0")[0], 400)
        self.assertEqual(self.call("GET", f"/api/chat/stream?id={cid}&turn=999999")[0], 404)
        user_msg_id = self.call("GET", f"/api/chat/messages?id={cid}")[1]["messages"][0]["id"]
        self.assertEqual(self.call("GET", f"/api/chat/stream?id={cid}&turn={user_msg_id}")[0], 404)

    def test_auth_lan_docker_revocation_connection_cap_and_shutdown(self):
        mark = self.root / "auth.mark"
        hold_script = f"""import pathlib, sys, time
sys.stdin.read()
pathlib.Path({str(mark)!r}).write_text("1")
deadline = time.monotonic() + 5
while time.monotonic() < deadline:
    time.sleep(0.05)
"""
        self._install_fake_cli("claude", hold_script)
        config.update("global", {"agent": "claude"}, actor="cli")
        cid = self.call("POST", "/api/chat/new", {"project": "demo"})[1]["id"]
        self.call("POST", "/api/chat/send", {"id": cid, "text": "auth test"})
        deadline = time.monotonic() + 3.0
        while not mark.exists() and time.monotonic() < deadline:
            time.sleep(0.02)
        self.addCleanup(lambda: self.call("POST", "/api/chat/stop", {"id": cid}))

        sid = L.new_session("alice", "example-org", "192.168.0.23")
        url = f"/api/chat/stream?id={cid}"

        # Public IP -> 403
        _, r_pub = self._open_chat_stream(url, ip="8.8.8.8", cookie=sid)
        r_pub.read()
        self.assertEqual(r_pub.status, 403)

        # LAN without cookie -> 401
        _, r_anon = self._open_chat_stream(url, ip="192.168.0.23")
        r_anon.read()
        self.assertEqual(r_anon.status, 401)

        # Valid LAN cookie -> 200 ready
        c_lan, r_lan = self._open_chat_stream(url, ip="192.168.0.23", cookie=sid)
        self.assertEqual(r_lan.status, 200)
        self.assertEqual(_read_sse_frame(r_lan)[0], "ready")
        c_lan.close()

        # Session revocation during active stream closes it promptly
        with mock.patch.object(sse_stream, "HEARTBEAT_INTERVAL", 0.1):
            c_rev, r_rev = self._open_chat_stream(url, ip="192.168.0.23", cookie=sid)
            self.assertEqual(_read_sse_frame(r_rev)[0], "ready")
            self.con.execute("DELETE FROM sessions WHERE id_hash=?", (L._hash(sid),))
            self.con.commit()
            saw_eof = False
            for _ in range(10):
                ev, _, _, _ = _read_sse_frame(r_rev)
                if ev is None:
                    saw_eof = True
                    break
            self.assertTrue(saw_eof)
            c_rev.close()

        # LAN disabled -> 403
        config.update("global", {"lan_share": {"enabled": False, "org": "example-org"}}, actor="cli")
        sid2 = L.new_session("alice", "example-org", "192.168.0.23")
        _, r_off = self._open_chat_stream(url, ip="192.168.0.23", cookie=sid2)
        r_off.read()
        self.assertEqual(r_off.status, 403)

        # Docker mode requires session even from 127.0.0.1
        with mock.patch.dict(os.environ, {"TP_MODE": "docker", "TP_ADMINS": "admin1", "TP_ORG": ""}):
            _, r_doc_anon = self._open_chat_stream(url, ip="127.0.0.1")
            r_doc_anon.read()
            self.assertEqual(r_doc_anon.status, 401)

            admin_sid = L.new_session("admin1", "", "127.0.0.1")
            c_doc, r_doc = self._open_chat_stream(url, ip="127.0.0.1", cookie=admin_sid)
            self.assertEqual(r_doc.status, 200)
            self.assertEqual(_read_sse_frame(r_doc)[0], "ready")
            c_doc.close()

        # Shared MAX_CONNECTIONS, heartbeat, and clean shutdown on a dedicated server
        self.enterContext(mock.patch.object(sse_stream, "MAX_CONNECTIONS", 2))
        self.enterContext(mock.patch.object(sse_stream, "HEARTBEAT_INTERVAL", 0.12))
        ip = self.ip

        class LocalHandler(server.H):
            def setup(self):
                super().setup()
                self.client_address = (ip[0], self.client_address[1])

        srv2 = self.enterContext(server.DashboardHTTPServer(("127.0.0.1", 0), LocalHandler))
        threading.Thread(target=srv2.serve_forever, args=(0.05,), daemon=True).start()

        c1, r1 = self._open_chat_stream("/api/stream", port=srv2.server_port)
        self.assertEqual(r1.status, 200)
        self.assertEqual(_read_sse_frame(r1)[0], "ready")

        c2, r2 = self._open_chat_stream(url, port=srv2.server_port)
        self.assertEqual(r2.status, 200)
        self.assertEqual(_read_sse_frame(r2)[0], "ready")

        # 3rd connection exceeds shared MAX_CONNECTIONS -> 503 with Retry-After
        with closing(http.client.HTTPConnection("127.0.0.1", srv2.server_port, timeout=5)) as c3:
            c3.request("GET", url)
            r3 = c3.getresponse()
            raw3 = r3.read()
            self.assertEqual(r3.status, 503)
            self.assertEqual(r3.getheader("Retry-After"), "5")
            self.assertIn("error", json.loads(raw3))

        # Idle chat stream emits keep-alive comment frames
        ev, data, _, comments = _read_sse_frame(r2)
        self.assertEqual((ev, data, comments), ("message", None, [": keep-alive"]))

        # Shutdown closes active chat SSE stream cleanly without hanging
        t0 = time.monotonic()
        srv2.shutdown()
        self.assertLess(time.monotonic() - t0, 2.0)
        eof = False
        for _ in range(5):
            if _read_sse_frame(r2)[0] is None:
                eof = True
                break
        self.assertTrue(eof)
        c1.close()
        c2.close()


if __name__ == "__main__":
    unittest.main()
