"""Tests for ticket run streaming, activity metadata parsing, and /api/runs/* endpoints."""
from __future__ import annotations

import http.client
import json
import os
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from contextlib import closing
from pathlib import Path
from unittest import mock

import _fast_db  # noqa: F401
from ticket_pilot import config, dispatch, pr_tracking, review, runner, runtime, server
from ticket_pilot.agents import stream as agent_stream
from ticket_pilot.http_api import tickets as tickets_api
from ticket_pilot.storage import config_io, connection, db as storage_db


def _read_sse_frame(resp):
    event = None
    data = None
    event_id = None
    while True:
        line = resp.fp.readline()
        if not line:
            return None, None, event_id
        text = line.decode("utf-8", errors="replace").rstrip("\r\n")
        if text == "":
            if event is not None or data is not None:
                return event or "message", data, event_id
            continue
        if text.startswith("id:"):
            event_id = text[3:].strip()
        elif text.startswith("event:"):
            event = text[6:].strip()
        elif text.startswith("data:"):
            raw = text[5:].strip()
            data = json.loads(raw) if raw else None


class RunActivityMetadataTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name).resolve()
        self.addCleanup(runner._activity_cache.clear)

    def test_total_tool_calls_and_timestamps_with_mtime_fallback(self):
        log = self.root / "claude-many.log"
        lines = []
        for i in range(agent_stream.MAX_TOOLS + 5):
            tid = f"tu_{i}"
            lines.append(json.dumps({
                "type": "stream_event",
                "event": {
                    "type": "content_block_start",
                    "index": 0,
                    "content_block": {"type": "tool_use", "id": tid, "name": "Read", "input": {"file_path": f"/f{i}.py"}},
                },
            }))
            if i < agent_stream.MAX_TOOLS + 4:
                lines.append(json.dumps({
                    "type": "user",
                    "message": {"content": [{"type": "tool_result", "tool_use_id": tid, "is_error": False}]},
                }))
        log.write_text("\n".join(lines) + "\n", encoding="utf-8")
        fixed_mtime = 1_700_000_123.0
        os.utime(log, (fixed_mtime, fixed_mtime))

        reader = agent_stream.TurnStreamReader(log, "claude", include_timestamps=True)
        reader.poll(eof=False)

        self.assertEqual(len(reader.tools), agent_stream.MAX_TOOLS)
        self.assertEqual(reader.total_tool_calls, agent_stream.MAX_TOOLS + 5)
        self.assertEqual(reader.last_event_at, fixed_mtime)
        # Finished tools have both started_at and finished_at; running tool has finished_at=None.
        self.assertEqual(reader.tools[0]["started_at"], fixed_mtime)
        self.assertEqual(reader.tools[0]["finished_at"], fixed_mtime)
        self.assertEqual(reader.tools[-1]["status"], "running")
        self.assertEqual(reader.tools[-1]["started_at"], fixed_mtime)
        self.assertIsNone(reader.tools[-1]["finished_at"])

    def test_chat_snapshot_keeps_compact_tool_shape(self):
        log = self.root / "chat.log"
        log.write_text(json.dumps({
            "type": "stream_event",
            "event": {
                "type": "content_block_start",
                "index": 0,
                "content_block": {"type": "tool_use", "id": "t1", "name": "Bash", "input": {"command": "echo hi"}},
            },
        }) + "\n", encoding="utf-8")
        reader = agent_stream.TurnStreamReader(log, "claude")
        events = reader.poll(eof=False)
        self.assertEqual(set(events[0].keys()), {"type", "id", "name", "status", "summary"})
        self.assertEqual(set(reader.snapshot()["tools"][0].keys()), {"id", "name", "status", "summary"})
        # Internal tool entries still track timestamps.
        self.assertIn("started_at", reader.tools[0])
        self.assertIn("finished_at", reader.tools[0])
        self.assertEqual(reader.total_tool_calls, 1)

    def test_claude_capture_final_with_stream_events_streams_realtime_and_extracts_final(self):
        popen = subprocess.Popen
        stream_script = (
            "import json, sys\n"
            "sys.stdin.read()\n"
            "print(json.dumps({'type':'stream_event','event':{'type':'content_block_start','index':0,"
            "'content_block':{'type':'tool_use','id':'tu1','name':'Read','input':{'file_path':'/a.py'}}}}), flush=True)\n"
            "print(json.dumps({'type':'result','subtype':'success','is_error':False,'result':'final answer from stream'}), flush=True)\n"
        )

        def run_wrapper(*args, **kwargs):
            proc = popen(*args, **kwargs)
            proc.wait(timeout=5)
            return proc

        with mock.patch.object(runner, "LOGS", self.root), mock.patch.object(
            runner, "command", return_value=[sys.executable, "-c", stream_script],
        ), mock.patch.object(runner, "gh_env", side_effect=lambda env, **_: env), mock.patch(
            "ticket_pilot.accounts.agent_env", return_value={},
        ), mock.patch.object(subprocess, "Popen", side_effect=run_wrapper):
            handle = runner.launch(
                str(self.root),
                "question",
                "ticket-stream",
                setup="echo setup-noise",
                agent={"tool": "claude"},
                capture_final=True,
                stream_events=True,
            )

        log = runner.log_path(handle)
        self.assertIsNotNone(log)
        # No .last file redirect when Claude streams JSON.
        self.assertFalse(Path(f"{log}.last").exists())
        self.assertEqual(runner.last_message(handle, final_only=True), "final answer from stream")

    def test_raw_last_message_final_only_does_not_leak_setup_when_no_json(self):
        log = self.root / "crash.log"
        log.write_text("--- worktree setup\ninstalling deps\n--- agent\nplain crash stderr\n", encoding="utf-8")
        Path(f"{log}.json").write_text(json.dumps({"agent": "claude", "stream_events": True}), encoding="utf-8")
        self.assertEqual(runner.last_message(f"1 {log}", final_only=True), "")

    def test_codex_and_agy_stream_events_and_final_extraction(self):
        # Codex: --json stream + .last fallback
        codex_log = self.root / "codex.log"
        codex_log.write_text(
            json.dumps({"type": "item.started", "item": {"id": "c1", "type": "command_execution", "command": "pytest"}}) + "\n"
            + json.dumps({"type": "item.completed", "item": {"id": "c1", "type": "command_execution", "command": "pytest", "exit_code": 0}}) + "\n"
            + json.dumps({"type": "item.completed", "item": {"id": "m1", "type": "agent_message", "text": "Codex done"}}) + "\n",
            encoding="utf-8",
        )
        Path(f"{codex_log}.json").write_text(
            json.dumps({"agent": "codex", "model": "gpt-5", "started": 100.0, "stream_events": True}),
            encoding="utf-8",
        )
        Path(f"{codex_log}.last").write_text("Codex done", encoding="utf-8")
        self.assertEqual(runner.last_message(f"1 {codex_log}", final_only=True), "Codex done")
        codex_summary = runner.run_activity_summary(f"1 {codex_log}")
        self.assertEqual(codex_summary["agent"], "codex")
        self.assertEqual(codex_summary["model"], "gpt-5")
        self.assertEqual(codex_summary["tool_count"], 1)
        self.assertIsNone(codex_summary["current_tool"])
        self.assertEqual(len(codex_summary["recent_tools"]), 1)

        # Authoritative .last wins over streamed text when both exist (codex/agy).
        Path(f"{codex_log}.last").write_text("Codex authoritative final", encoding="utf-8")
        self.assertEqual(runner.last_message(f"1 {codex_log}", final_only=True), "Codex authoritative final")

        # Antigravity (agy): .stream.jsonl + .last
        agy_log = self.root / "agy.log"
        agy_stream = Path(f"{agy_log}.stream.jsonl")
        agy_stream.write_text(
            json.dumps({"event": "step_update", "step_update": {
                "step_index": 1, "step_type": "tool", "tool_call_id": "g1",
                "tool_name": "read_file", "state": "ACTIVE", "tool_info": {"call": {"Path": "/x.py"}},
            }}) + "\n"
            + json.dumps({"event": "result", "result": {"status": "SUCCESS", "response": "Agy done"}}) + "\n",
            encoding="utf-8",
        )
        Path(f"{agy_log}.json").write_text(
            json.dumps({"agent": "agy", "model": "gemini-pro", "started": 200.0, "stream_events": True}),
            encoding="utf-8",
        )
        Path(f"{agy_log}.last").write_text("Agy done", encoding="utf-8")
        self.assertEqual(runner.last_message(f"1 {agy_log}", final_only=True), "Agy done")
        agy_summary = runner.run_activity_summary(f"1 {agy_log}")
        self.assertEqual(agy_summary["agent"], "agy")
        self.assertEqual(agy_summary["tool_count"], 1)
        self.assertEqual(agy_summary["recent_tools"][0]["status"], "completed")

    def test_activity_summary_lru_cache_evicts_after_32_and_parses_incrementally(self):
        runner._activity_cache.clear()
        for i in range(runner.ACTIVITY_CACHE_MAX + 5):
            log = self.root / f"run-{i}.log"
            log.write_text("", encoding="utf-8")
            Path(f"{log}.json").write_text(json.dumps({"agent": "claude", "started": float(i)}), encoding="utf-8")
            runner.run_activity_summary(f"1 {log}")
        self.assertEqual(len(runner._activity_cache), runner.ACTIVITY_CACHE_MAX)
        self.assertNotIn(str(self.root / "run-0.log"), runner._activity_cache)
        self.assertIn(str(self.root / f"run-{runner.ACTIVITY_CACHE_MAX + 4}.log"), runner._activity_cache)

        # Incremental growth updates tool_count without recreating reader.
        target = self.root / f"run-{runner.ACTIVITY_CACHE_MAX + 4}.log"
        target.write_text(
            json.dumps({"type": "stream_event", "event": {
                "type": "content_block_start", "index": 0,
                "content_block": {"type": "tool_use", "id": "t1", "name": "Read", "input": {"file_path": "/a.py"}},
            }}) + "\n",
            encoding="utf-8",
        )
        first_reader = runner._activity_cache[str(target)][1]
        s1 = runner.run_activity_summary(f"1 {target}")
        self.assertEqual(s1["tool_count"], 1)
        self.assertEqual(s1["current_tool"]["id"], "t1")
        self.assertIs(runner._activity_cache[str(target)][1], first_reader)

        with target.open("a", encoding="utf-8") as fh:
            fh.write(
                json.dumps({"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": "t1"}]}}) + "\n"
                + json.dumps({"type": "stream_event", "event": {
                    "type": "content_block_start", "index": 1,
                    "content_block": {"type": "tool_use", "id": "t2", "name": "Bash", "input": {"command": "pytest"}},
                }}) + "\n"
            )
        s2 = runner.run_activity_summary(f"1 {target}")
        self.assertEqual(s2["tool_count"], 2)
        self.assertEqual(s2["current_tool"]["id"], "t2")
        self.assertEqual([t["id"] for t in s2["recent_tools"]], ["t1"])

        # Deleting the log file resets the cached reader instead of keeping stale state.
        target.unlink()
        s3 = runner.run_activity_summary(f"1 {target}")
        self.assertEqual(s3["tool_count"], 0)
        self.assertIsNone(s3["current_tool"])
        self.assertEqual(s3["recent_tools"], [])

    def test_evicted_tool_id_not_double_counted(self):
        log = self.root / "evict.log"
        lines = [
            json.dumps({"type": "stream_event", "event": {
                "type": "content_block_start", "index": 0,
                "content_block": {"type": "tool_use", "id": "tu_0", "name": "Read", "input": {"file_path": "/0.py"}},
            }}),
        ]
        for i in range(1, agent_stream.MAX_TOOLS + 5):
            lines.append(json.dumps({"type": "stream_event", "event": {
                "type": "content_block_start", "index": i,
                "content_block": {"type": "tool_use", "id": f"tu_{i}", "name": "Read", "input": {"file_path": f"/{i}.py"}},
            }}))
        # Re-emit tu_0 after it was evicted from the 100-item ring buffer.
        lines.append(json.dumps({"type": "assistant", "message": {"content": [
            {"type": "tool_use", "id": "tu_0", "name": "Read", "input": {"file_path": "/0.py"}},
        ]}}))
        log.write_text("\n".join(lines) + "\n", encoding="utf-8")
        reader = agent_stream.TurnStreamReader(log, "claude")
        reader.poll(eof=False)
        self.assertEqual(reader.total_tool_calls, agent_stream.MAX_TOOLS + 5)

    def test_ticket_launch_sites_enable_stream_events(self):
        # Verify dispatch, review.relaunch, and pr_tracking retry all pass stream_events=True and split_stderr=True.
        for mod_path in (dispatch.__file__, review.__file__, pr_tracking.__file__):
            text = Path(mod_path).read_text(encoding="utf-8")
            self.assertIn("stream_events=True", text, mod_path)
            self.assertIn("split_stderr=True", text, mod_path)


class RunsHttpApiTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name).resolve()
        self.logs = self.root / "agent-logs"
        self.logs.mkdir()
        self.addCleanup(runner._activity_cache.clear)

        env_patch = {"TP_MODE": "host", "TP_PUBLIC_URL": "", "TP_ORG": "", "TP_ADMINS": ""}
        for p in (
            mock.patch.dict(os.environ, env_patch),
            mock.patch.object(runtime, "DB_PATH", self.root / "tp.db"),
            mock.patch.object(connection, "_main_connections", {}),
            mock.patch.object(server, "ROOT", self.root),
            mock.patch.object(runner, "LOGS", self.logs),
            mock.patch.object(config, "backup_dir", return_value=self.root / "backups"),
            mock.patch.object(tickets_api, "RUN_STREAM_POLL_INTERVAL", 0.02),
            mock.patch.object(tickets_api, "RUN_STREAM_DB_INTERVAL", 0.05),
        ):
            p.start()
            self.addCleanup(p.stop)

        config_io.config_cache_clear()
        self.addCleanup(config_io.config_cache_clear)
        config.update_many([
            {"scope": "global", "value": {"owner_name": "Owner", "asana_enabled": False}},
            {"scope": "repo.demo", "value": {"path": str(self.root), "github": "example/demo"}},
        ], actor="cli")

        self.con = storage_db.db()
        self.addCleanup(connection.close_db, self.con)

        self.srv = server.DashboardHTTPServer(("127.0.0.1", 0), server.H)
        threading.Thread(target=self.srv.serve_forever, args=(0.005,), daemon=True).start()
        self.addCleanup(self.srv.server_close)
        self.addCleanup(self.srv.shutdown)

    def _get_json(self, path: str):
        with closing(http.client.HTTPConnection("127.0.0.1", self.srv.server_port, timeout=5)) as conn:
            conn.request("GET", path)
            resp = conn.getresponse()
            raw = resp.read()
            return resp.status, json.loads(raw)

    def _insert_run(self, ticket_gid: str, handle: str, state: str = "active") -> int:
        self.con.execute(
            """INSERT OR IGNORE INTO tickets(gid,key,name,url,first_seen,last_seen,stage)
               VALUES(?,?,?,?,?,?,?)""",
            (ticket_gid, ticket_gid.upper(), f"Ticket {ticket_gid}", f"https://example.com/{ticket_gid}",
             "2026-12-29T00:00:00Z", "2026-12-29T00:00:00Z", "in_progress"),
        )
        cur = self.con.execute(
            """INSERT INTO runs(ticket_gid,repo,worktree_name,worktree_path,branch,terminal,state,origin,created_at,updated_at)
               VALUES(?,?,?,?,?,?,?,?,?,?)""",
            (ticket_gid, "demo", "demo-1", str(self.root), "tp/demo-1", handle, state, "dispatch",
             "2026-12-29T00:00:00Z", "2026-12-29T00:00:00Z"),
        )
        self.con.commit()
        return int(cur.lastrowid)

    def test_runs_activity_endpoint(self):
        active_log = self.logs / "active.log"
        active_log.write_text(
            json.dumps({"type": "stream_event", "event": {
                "type": "content_block_start", "index": 0,
                "content_block": {"type": "tool_use", "id": "a1", "name": "Read", "input": {"file_path": "/foo.py"}},
            }}) + "\n",
            encoding="utf-8",
        )
        Path(f"{active_log}.json").write_text(
            json.dumps({"agent": "claude", "model": "sonnet", "started": 1234.0, "stream_events": True}),
            encoding="utf-8",
        )
        done_log = self.logs / "done.log"
        done_log.write_text("", encoding="utf-8")
        Path(f"{done_log}.json").write_text(json.dumps({"agent": "codex", "started": 1000.0}), encoding="utf-8")

        active_id = self._insert_run("t-1", f"99999 {active_log}", state="active")
        done_id = self._insert_run("t-2", f"99998 {done_log}", state="finished")

        status, body = self._get_json("/api/runs/activity")
        self.assertEqual(status, 200)
        self.assertIn(str(active_id), body)
        self.assertNotIn(str(done_id), body)
        self.assertEqual(body[str(active_id)]["agent"], "claude")
        self.assertEqual(body[str(active_id)]["model"], "sonnet")
        self.assertEqual(body[str(active_id)]["tool_count"], 1)
        self.assertEqual(body[str(active_id)]["current_tool"]["name"], "Read")

        status, by_ticket = self._get_json("/api/runs/activity?ticket=t-2")
        self.assertEqual(status, 200)
        self.assertEqual(list(by_ticket.keys()), [str(done_id)])
        self.assertEqual(by_ticket[str(done_id)]["agent"], "codex")

        status, _ = self._get_json("/api/runs/activity?ticket=")
        self.assertEqual(status, 400)

    def test_runs_stream_validation_and_finished_run(self):
        self.assertEqual(self._get_json("/api/runs/stream?run_id=abc")[0], 400)
        self.assertEqual(self._get_json("/api/runs/stream?run_id=0")[0], 400)
        self.assertEqual(self._get_json("/api/runs/stream?run_id=99999")[0], 404)

        log = self.logs / "finished.log"
        log.write_text(
            json.dumps({"type": "stream_event", "event": {
                "type": "content_block_start", "index": 0,
                "content_block": {"type": "tool_use", "id": "t1", "name": "Read", "input": {"file_path": "/a.py"}},
            }}) + "\n"
            + json.dumps({"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": "t1"}]}}) + "\n"
            + json.dumps({"type": "result", "subtype": "success", "is_error": False, "result": "All done"}) + "\n",
            encoding="utf-8",
        )
        Path(f"{log}.json").write_text(
            json.dumps({"agent": "claude", "model": "opus", "started": 500.0, "stream_events": True}),
            encoding="utf-8",
        )
        Path(f"{log}.exit").write_text("0", encoding="utf-8")
        run_id = self._insert_run("t-done", f"99999 {log}", state="finished")

        with closing(http.client.HTTPConnection("127.0.0.1", self.srv.server_port, timeout=5)) as conn:
            conn.request("GET", f"/api/runs/stream?run_id={run_id}")
            resp = conn.getresponse()
            self.assertEqual(resp.status, 200)
            self.assertTrue(resp.getheader("Content-Type", "").startswith("text/event-stream"))
            ev1, data1, _ = _read_sse_frame(resp)
            ev2, data2, _ = _read_sse_frame(resp)
            self.assertEqual(ev1, "snapshot")
            self.assertEqual(data1["run_id"], run_id)
            self.assertEqual(data1["agent"], "claude")
            self.assertEqual(data1["model"], "opus")
            self.assertEqual(data1["text"], "All done")
            self.assertEqual(data1["total_tool_calls"], 1)
            self.assertIn("started_at", data1["tools"][0])
            self.assertIn("finished_at", data1["tools"][0])
            self.assertEqual(ev2, "done")
            self.assertFalse(data2["running"])
            self.assertEqual(data2["exit_code"], 0)
            self.assertEqual(_read_sse_frame(resp)[0], None)

    def test_runs_stream_live_events_until_done(self):
        log = self.logs / "live.log"
        log.write_text("", encoding="utf-8")
        Path(f"{log}.json").write_text(
            json.dumps({"agent": "claude", "model": "sonnet", "started": time.time(), "stream_events": True}),
            encoding="utf-8",
        )
        err_log = Path(f"{log}.err")
        gate = self.root / "gate"
        child_script = (
            "import json, pathlib, sys, time\n"
            f"log = pathlib.Path({str(log)!r})\n"
            f"err = pathlib.Path({str(err_log)!r})\n"
            f"gate = pathlib.Path({str(gate)!r})\n"
            "with log.open('a') as fh:\n"
            "    fh.write(json.dumps({'type':'stream_event','event':{'type':'content_block_start','index':0,"
            "'content_block':{'type':'tool_use','id':'t1','name':'Bash','input':{'command':'pytest'}}}}) + '\\n')\n"
            "    fh.flush()\n"
            "with err.open('a') as ef:\n"
            "    ef.write('stderr line\\n')\n"
            "    ef.flush()\n"
            "deadline = time.monotonic() + 5\n"
            "while not gate.exists() and time.monotonic() < deadline:\n"
            "    time.sleep(0.02)\n"
            "with log.open('a') as fh:\n"
            "    fh.write(json.dumps({'type':'user','message':{'content':[{'type':'tool_result','tool_use_id':'t1'}]}}) + '\\n')\n"
            "    fh.write(json.dumps({'type':'stream_event','event':{'type':'content_block_delta','index':1,"
            "'delta':{'type':'text_delta','text':'Live ok'}}}) + '\\n')\n"
            "    fh.flush()\n"
        )
        proc = subprocess.Popen([sys.executable, "-c", child_script])
        self.addCleanup(lambda: proc.poll() is None and proc.kill())
        run_id = self._insert_run("t-live", f"{proc.pid} {log}", state="active")

        frames = []
        with closing(http.client.HTTPConnection("127.0.0.1", self.srv.server_port, timeout=5)) as conn:
            conn.request("GET", f"/api/runs/stream?run_id={run_id}")
            resp = conn.getresponse()
            self.assertEqual(resp.status, 200)
            ev, data, _ = _read_sse_frame(resp)
            self.assertEqual(ev, "snapshot")
            self.assertTrue(data["running"])
            frames.append((ev, data))
            gate_written = False
            for _ in range(40):
                ev, data, _ = _read_sse_frame(resp)
                if ev is None:
                    break
                frames.append((ev, data))
                if not gate_written and any(e == "tool" for e, _ in frames) and any(e == "log" for e, _ in frames):
                    gate.write_text("go", encoding="utf-8")
                    proc.wait(timeout=5)
                    Path(f"{log}.exit").write_text("0", encoding="utf-8")
                    gate_written = True
                if ev == "done":
                    break
        if not gate.exists():
            gate.write_text("go", encoding="utf-8")
        proc.wait(timeout=5)

        types = [e for e, _ in frames]
        self.assertIn("tool", types)
        self.assertIn("log", types)
        self.assertIn("delta", types)
        self.assertEqual(types[-1], "done")
        delta_text = "".join(d["text"] for e, d in frames if e == "delta")
        self.assertEqual(delta_text, "Live ok")
        log_text = "".join(d["text"] for e, d in frames if e == "log")
        self.assertIn("stderr line", log_text)


if __name__ == "__main__":
    unittest.main()
