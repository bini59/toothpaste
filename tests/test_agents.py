"""Per-tool session readers (ticket_pilot/agents): Antigravity, Claude and Codex fixtures, chat turn tokens, answer recovery."""
import json
import os
import re
import shutil
import sqlite3
import struct
import subprocess
import sys
import tempfile
import time
import unittest
from datetime import datetime
from pathlib import Path
from unittest import mock

from ticket_pilot import agents, chat, chat_usage, metrics_usage, runner
from ticket_pilot.storage import db as storage_db
from ticket_pilot.storage import records
from ticket_pilot.storage import schema
from ticket_pilot.agents import codex

SID = "01a2261a-cd0a-7090-a464-6ac7d72333aa"
OTHER = "01a22acf-8923-7d83-99f5-8adf0a5de93e"
MARK = "0123456789abcdef0123456789abcdef"


def codex_header(sid=SID):
    return ("OpenAI Codex v0.172.0\n--------\nworkdir: /w\nmodel: m\nprovider: openai\napproval: never\n"
            f"sandbox: danger-full-access\nreasoning effort: high\nreasoning summaries: none\nsession id: {sid}\n"
            f"--------\nuser\nprompt that quotes session id: {OTHER}\n")


def at(text):
    return datetime.fromisoformat(text.replace("Z", "+00:00")).timestamp()


def codex_rows():
    def tokens(stamp, inp, cached, out):
        return {"type": "event_msg", "timestamp": stamp, "payload": {"type": "token_count", "info": {
            "total_token_usage": {"input_tokens": inp, "cached_input_tokens": cached, "output_tokens": out}}}}

    def say(stamp, text, phase="final_answer"):
        return {"type": "response_item", "timestamp": stamp, "payload": {
            "type": "message", "role": "assistant", "content": [{"type": "output_text", "text": text}], "phase": phase}}

    return [
        {"type": "session_meta", "timestamp": "2026-11-20T10:00:00Z", "payload": {"id": SID}},
        # first turn, days before the resumed one
        say("2026-11-20T10:00:05Z", "first answer"),
        tokens("2026-11-20T10:00:06Z", 1000, 800, 50),
        # resumed turn: cumulative totals continue
        {"type": "response_item", "timestamp": "2026-11-25T09:00:01Z", "payload": {"type": "reasoning"}},
        {"type": "response_item", "timestamp": "2026-11-25T09:00:02Z", "payload": {
            "type": "function_call", "call_id": "c1", "name": "exec_command", "arguments": '{"cmd": "ls"}'}},
        tokens("2026-11-25T09:00:03Z", 1600, 1300, 70),
        tokens("2026-11-25T09:00:03Z", 1600, 1300, 70),  # repeated snapshot
        {"type": "event_msg", "timestamp": "2026-11-25T09:00:04Z", "payload": {"type": "agent_message", "message": "x"}},
        say("2026-11-25T09:00:04Z", "progress note", "commentary"),
        say("2026-11-25T09:00:05Z", "resumed answer"),
        tokens("2026-11-25T09:00:06Z", 2300, 1900, 100),
        # a later turn, outside the window
        say("2026-11-26T09:00:05Z", "later answer"),
        tokens("2026-11-26T09:00:06Z", 9000, 1900, 900),
    ]


def zstd_frame(data: bytes) -> bytes:
    """A valid zstd frame made of raw (stored) blocks: real decoders read it, no compressor needed."""
    out = bytearray(b"\x28\xb5\x2f\xfd\xa0" + struct.pack("<I", len(data)))  # single segment, 4-byte size
    chunks = [data[i:i + (1 << 17)] for i in range(0, len(data), 1 << 17)] or [b""]
    for n, chunk in enumerate(chunks):
        out += (len(chunk) << 3 | (n == len(chunks) - 1)).to_bytes(3, "little") + chunk
    return bytes(out)


# Stands in for `zstd -dcq [-- <path>]` on machines without it: decodes zstd_frame() output only.
FAKE_ZSTD = """import struct, sys
assert sys.argv[1] == "-dcq" and sys.argv[2:3] in ([], ["--"]), sys.argv
raw = open(sys.argv[3], "rb").read() if sys.argv[2:] else sys.stdin.buffer.read()
if raw[:5] != b"\\x28\\xb5\\x2f\\xfd\\xa0":
    sys.exit("zstd: unknown header")
pos, last = 9, 0
while not last:
    head = int.from_bytes(raw[pos:pos + 3], "little")
    last, size = head & 1, head >> 3
    sys.stdout.buffer.write(raw[pos + 3:pos + 3 + size])
    pos += 3 + size
"""


class AgentReaderTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name).resolve()
        self.cwd = self.root / "project"
        self.cwd.mkdir()
        self.codex_home = self.root / "codex"
        folder = self.codex_home / "sessions" / "2026" / "11" / "20"
        folder.mkdir(parents=True)
        self.rollout = folder / f"rollout-2026-11-20T10-00-00-{SID}.jsonl"
        self.rollout.write_text("".join(json.dumps(row) + "\n" for row in codex_rows()), encoding="utf-8")
        self.start, self.end = at("2026-11-25T09:00:00Z"), at("2026-11-25T09:00:10Z")

    def _codex_log(self, name, *, split_stderr=True, setup=""):
        log = self.root / f"{name}.log"
        header = codex_header()
        if split_stderr:  # chat: stdout is the answer, which may quote another session's id
            log.write_text(f"Reply about session id: {OTHER}\n", encoding="utf-8")
            Path(f"{log}.err").write_text(header, encoding="utf-8")
        else:
            log.write_text((f"--- worktree setup ({MARK})\n{setup}\n--- agent ({MARK})\n" if setup else "") + header,
                           encoding="utf-8")
        Path(f"{log}.json").write_text(json.dumps({
            "agent": "codex", "session": None, "cwd": str(self.cwd), "started": self.start,
            "transcript_home": str(self.codex_home)}), encoding="utf-8")
        exit_file = Path(f"{log}.exit")
        exit_file.write_text("0\n", encoding="utf-8")
        os.utime(exit_file, (self.end, self.end))
        return log

    def test_registry_leaves_other_tools_unread(self):
        self.assertIsNotNone(agents.reader("agy"))
        self.assertIsNotNone(agents.reader("claude"))
        self.assertIsNotNone(agents.reader("codex"))
        for tool in ("opencode", None, 3):
            self.assertIsNone(agents.reader(tool))
        log = self.root / "opencode.log"
        log.write_text("answer")
        Path(f"{log}.json").write_text(json.dumps({"agent": "opencode", "cwd": str(self.cwd), "started": self.start}))
        self.assertEqual(runner.turn_usage(f"1 {log}", self.end), (None,) * 5)
        self.assertEqual(runner.transcript_answer(Path(f"{log}.json").read_text(), end=self.end, log=log), "")

    def test_codex_reader_finds_resumed_session_and_splits_cached_input(self):
        reader = agents.reader("codex")
        meta = {"cwd": str(self.cwd), "started": self.start, "transcript_home": str(self.codex_home)}
        self.assertEqual(reader.locate(meta, SID), self.rollout)
        self.assertIsNone(reader.locate(meta, "../" + SID[3:]))
        calls, tools, texts = [], [], []
        usage = reader.read(self.rollout, self.start, self.end, on_call=lambda t, c: calls.append((t, c)),
                            on_tool=lambda *a: tools.append(a), on_text=lambda t, s: texts.append(s))
        # deltas: (600 in, 500 cached, 20 out) and (700 in, 600 cached, 30 out); context = last request's input
        self.assertEqual(usage, (200, 1100, 0, 50, 700))
        self.assertEqual([c for _, c in calls], [(100, 500, 0, 20), (100, 600, 0, 30)])
        self.assertEqual(calls[0][0], at("2026-11-25T09:00:01Z"))  # attributed at the response
        self.assertEqual(tools, [("c1", "exec_command", {"cmd": "ls"})])
        self.assertEqual(texts, ["resumed answer"])  # the commentary-phase progress note is not an answer
        self.assertIsNone(reader.read(self.root / "missing.jsonl", self.start, self.end))

    def _zst(self, folder=None):
        folder = folder or self.rollout.parent
        folder.mkdir(parents=True, exist_ok=True)
        path = folder / f"{self.rollout.name}.zst"
        path.write_bytes(zstd_frame("".join(json.dumps(row) + "\n" for row in codex_rows()).encode()))
        return path

    def _fake_zstd(self, script=FAKE_ZSTD):
        bindir = self.root / "bin"
        bindir.mkdir(exist_ok=True)
        (bindir / "zstd.py").write_text(script, encoding="utf-8")
        exe = bindir / "zstd"
        exe.write_text(f'#!/bin/sh\nexec "{sys.executable}" "{bindir / "zstd.py"}" "$@"\n', encoding="utf-8")
        exe.chmod(0o755)
        return str(bindir)

    def test_codex_locates_compressed_rollouts_and_prefers_plain(self):
        reader = agents.reader("codex")
        meta = {"cwd": str(self.cwd), "started": self.start, "transcript_home": str(self.codex_home)}
        zst = self._zst()
        self.assertEqual(reader.locate(meta, SID), self.rollout)  # .jsonl first when both exist
        # ... also when the .jsonl.zst sits in a folder searched earlier (the run's day vs. the resumed day)
        day = self.codex_home / "sessions" / datetime.fromtimestamp(self.start).strftime("%Y/%m/%d")
        early = self._zst(day)
        self.assertEqual(reader.locate(meta, SID), self.rollout)
        archived_plain = self.codex_home / "archived_sessions" / self.rollout.name
        archived_plain.parent.mkdir(parents=True)
        self.rollout.rename(archived_plain)
        self.assertEqual(reader.locate(meta, SID), archived_plain)
        archived_plain.unlink()
        self.assertEqual(reader.locate(meta, SID), early)
        early.unlink()
        self.assertEqual(reader.locate(meta, SID), zst)  # resumed: found across the date folders
        self.assertEqual(reader.locate({**meta, "started": at("2026-11-20T10:00:00Z")}, SID), zst)
        zst.unlink()
        archived = self._zst(self.codex_home / "archived_sessions")
        self.assertEqual(reader.locate(meta, SID), archived)
        archived.unlink()
        self.assertIsNone(reader.locate(meta, SID))

    def _read_all(self, path):
        calls, tools, texts = [], [], []
        usage = agents.reader("codex").read(path, self.start, self.end, on_call=lambda t, c: calls.append((t, c)),
                                            on_tool=lambda *a: tools.append(a), on_text=lambda t, s: texts.append(s))
        return usage, calls, tools, texts

    def test_codex_compressed_rollout_reads_like_plain_through_zstd_cli(self):
        zst = self._zst()
        plain = self._read_all(self.rollout)
        self.assertEqual(plain[0], (200, 1100, 0, 50, 700))
        with mock.patch.object(codex, "_zstd", None), mock.patch.dict(os.environ, {"PATH": self._fake_zstd()}):
            self.assertEqual(self._read_all(zst), plain)

    def _broken_zstd(self):
        """An executable zstd that cannot run (its interpreter is missing), like one with broken libraries."""
        bindir = self.root / "broken-bin"
        bindir.mkdir(exist_ok=True)
        exe = bindir / "zstd"
        exe.write_text("#!/nonexistent/interpreter\n", encoding="utf-8")
        exe.chmod(0o755)
        return str(bindir)

    def test_codex_compressed_rollout_without_a_decoder_or_broken(self):
        zst = self._zst()
        self.rollout.unlink()  # only the compressed rollout, as with Codex 0.171+
        empty = self.root / "empty"
        empty.mkdir()
        lib_missing = self._fake_zstd("import sys; sys.exit(127)\n")  # what the loader does without a library
        with mock.patch.object(codex, "_zstd", None):
            # no zstd, or one that cannot run: not the file's fault, the caller retries later
            for path in (str(empty), self._broken_zstd()):
                with mock.patch.dict(os.environ, {"PATH": path}):
                    with self.assertRaises(codex.DecoderUnavailable):
                        self._read_all(zst)
                    # runner's callers (chat turn tokens, recovered answers) just get nothing
                    self.assertEqual(runner.turn_usage(f"1 {self._codex_log('turn-' + Path(path).name)}", self.end),
                                     (None,) * 5)
            # a decoder that cannot run is not "killed": the collector stops trying other compressed rollouts
            with mock.patch.dict(os.environ, {"PATH": lib_missing}), self.assertRaises(codex.DecoderUnavailable) as caught:
                self._read_all(zst)
            self.assertNotIsInstance(caught.exception, codex.DecoderKilled)
            # zstd fails after printing every line (corrupt or truncated file): unreadable, and no callbacks, so
            # callers keep no partial total
            broken = self._fake_zstd(FAKE_ZSTD + "sys.exit('zstd: truncated input')\n")
            with mock.patch.dict(os.environ, {"PATH": broken}):
                self.assertEqual(self._read_all(zst), (None, [], [], []))
            # zstd stopped by a signal (OOM kill, shutdown) after printing every line: says nothing about the file,
            # so the caller reads it again later
            for sig in ("SIGKILL", "SIGTERM", "SIGSEGV"):
                killed = self._fake_zstd(FAKE_ZSTD + f"import os, signal; os.kill(os.getpid(), signal.{sig})\n")
                with mock.patch.dict(os.environ, {"PATH": killed}), self.assertRaises(codex.DecoderKilled):
                    self._read_all(zst)

    def test_codex_metrics_wait_for_a_decoder(self):
        from ticket_pilot import metrics_usage

        con = sqlite3.connect(":memory:")
        self.addCleanup(con.close)
        con.row_factory = sqlite3.Row
        con.executescript(schema.SCHEMA)
        storage_db._migrate(con)
        records.meta_set(con, "metrics_history_discovered", True)
        logs = [self._codex_log(name, split_stderr=False) for name in ("first", "second")]
        split = metrics_usage.measure(logs[0], metrics_usage._meta(logs[0]), self.start, self.end)[1]
        self.assertEqual(sum(split), 1350)
        expected = (1350, *split)  # the total and its split (TOOTHPASTE-123)
        none = (None,) * 5
        self._zst()
        self.rollout.unlink()  # Codex 0.171+ keeps only the compressed rollout
        for log in logs:
            con.execute("INSERT INTO metric_agent_runs(log,kind,started_at) VALUES(?,'work',?)", (str(log), self.start))

        def rows():
            return [(r[0], r[1:]) for r in con.execute(f"""SELECT finished_at,tokens,{metrics_usage.SPLIT}
                                                           FROM metric_agent_runs ORDER BY log""")]

        killed = self._fake_zstd(FAKE_ZSTD + "import os, signal; os.kill(os.getpid(), signal.SIGKILL)\n")
        with mock.patch.object(codex, "_zstd", None):
            for path in (self._broken_zstd(), str(self.root), killed):  # cannot run, not installed, killed
                with mock.patch.dict(os.environ, {"PATH": path}):
                    self.assertEqual(metrics_usage.collect(con, batch=1), 0)
                # the finish time is recorded (active time needs no session); the tokens are left for a later tick
                self.assertEqual(rows(), [(self.end, none), (self.end, none)])
                self.assertEqual(set(records.meta_get(con, metrics_usage.TOKEN_RETRY)), {str(log) for log in logs})
            with mock.patch.dict(os.environ, {"PATH": self._fake_zstd()}):
                self.assertEqual(metrics_usage.collect(con), 2)
            self.assertEqual(rows(), [(self.end, expected), (self.end, expected)])
            self.assertEqual(records.meta_get(con, metrics_usage.TOKEN_RETRY), [])
            # TOOTHPASTE-123 backfill of a run measured before the split: a broken decoder leaves it for a later tick
            # (not marked unreadable), and a working one fills the split
            con.execute(f"UPDATE metric_agent_runs SET ({metrics_usage.SPLIT})=(NULL,NULL,NULL,NULL)")
            with mock.patch.dict(os.environ, {"PATH": self._broken_zstd()}):
                metrics_usage.collect(con)
            self.assertEqual(rows(), [(self.end, (1350, None, None, None, None))] * 2)
            self.assertEqual([r[0] for r in con.execute("SELECT split_unreadable FROM metric_agent_runs")], [None] * 2)
            with mock.patch.dict(os.environ, {"PATH": self._fake_zstd()}):
                metrics_usage.collect(con)
            self.assertEqual(rows(), [(self.end, expected), (self.end, expected)])

    def test_codex_runs_waiting_for_a_decoder_do_not_hold_up_others(self):
        """A failing decoder can use up a tick's budget (budget=0 here). Waiting runs go after readable ones, the
        one tried longest ago first, so every run gets its turn on a later tick."""
        from ticket_pilot import metrics_usage

        con = sqlite3.connect(":memory:")
        self.addCleanup(con.close)
        con.row_factory = sqlite3.Row
        con.executescript(schema.SCHEMA)
        storage_db._migrate(con)
        records.meta_set(con, "metrics_history_discovered", True)
        plain_home = self.root / "plain-codex"
        shutil.copytree(self.codex_home, plain_home)
        self._zst()
        self.rollout.unlink()  # newer runs: only the compressed rollout
        logs = {name: self._codex_log(name, split_stderr=False) for name in ("newest", "newer", "plain")}
        meta = json.loads(Path(f"{logs['plain']}.json").read_text())
        Path(f"{logs['plain']}.json").write_text(json.dumps({**meta, "transcript_home": str(plain_home)}))
        for n, name in enumerate(("plain", "newer", "newest")):
            con.execute("INSERT INTO metric_agent_runs(log,kind,started_at) VALUES(?,'work',?)",
                        (str(logs[name]), self.start - 10 + n))

        def tokens():
            return {Path(r[0]).stem: r[1] for r in con.execute(
                "SELECT log,tokens FROM metric_agent_runs WHERE finished_at IS NOT NULL")}

        tried = []
        measure = metrics_usage.measure

        def spy(log, *a):
            tried.append(log.stem)
            return measure(log, *a)

        lib_missing = self._fake_zstd("import sys; sys.exit(127)\n")
        with mock.patch.object(codex, "_zstd", None), mock.patch.object(metrics_usage, "measure", spy), \
                mock.patch.dict(os.environ, {"PATH": lib_missing}):
            for _ in range(5):
                metrics_usage.collect(con, budget=0)
        self.assertEqual(tried, ["newest", "newer", "plain", "newest", "newer"])
        self.assertEqual(tokens(), {"plain": 1350, "newer": None, "newest": None})  # finished, tokens waiting
        self.assertEqual(set(records.meta_get(con, metrics_usage.DECODER_WAITS)), {str(logs["newest"]), str(logs["newer"])})
        with mock.patch.object(codex, "_zstd", None), mock.patch.dict(os.environ, {"PATH": self._fake_zstd()}):
            self.assertEqual(metrics_usage.collect(con), 2)
        self.assertEqual(tokens(), {"plain": 1350, "newest": 1350, "newer": 1350})
        self.assertEqual(records.meta_get(con, metrics_usage.DECODER_WAITS), {})

    def test_decoder_killed_on_one_rollout_does_not_hold_up_other_compressed_runs(self):
        """zstd killed by a signal on one rollout only (an unmeasured run and a split backfill): the other compressed
        backfill is still decoded on the same tick, and the failing runs are tried again after it (TOOTHPASTE-117)."""
        from ticket_pilot import metrics_usage

        con = sqlite3.connect(":memory:")
        self.addCleanup(con.close)
        con.row_factory = sqlite3.Row
        con.executescript(schema.SCHEMA)
        storage_db._migrate(con)
        records.meta_set(con, "metrics_history_discovered", True)
        records.meta_set(con, metrics_usage.BACKFILL, 1)
        poison_home = self.root / "poison-codex"
        shutil.copytree(self.codex_home, poison_home)
        self._zst()
        self._zst(poison_home / self.rollout.parent.relative_to(self.codex_home))
        self.rollout.unlink()
        (poison_home / self.rollout.relative_to(self.codex_home)).unlink()
        logs = {name: self._codex_log(name, split_stderr=False) for name in ("pending", "old", "good")}
        for name in ("pending", "old"):
            meta = json.loads(Path(f"{logs[name]}.json").read_text())
            Path(f"{logs[name]}.json").write_text(json.dumps({**meta, "transcript_home": str(poison_home)}))
        # the unmeasured run is newest; the poisoned backfill is newer than the good one
        con.execute("INSERT INTO metric_agent_runs(log,kind,started_at) VALUES(?,'work',?)",
                    (str(logs["pending"]), self.start))
        for name, offset in (("old", -1), ("good", -2)):
            con.execute("""INSERT INTO metric_agent_runs(log,kind,started_at,finished_at,tool,tokens)
                           VALUES(?,'work',?,?,'codex',1350)""", (str(logs[name]), self.start + offset, self.end))

        def rows():
            return {Path(r[0]).stem: tuple(r)[1:] for r in con.execute(
                f"SELECT log,finished_at,{metrics_usage.SPLIT} FROM metric_agent_runs")}

        split = (200, 1100, 0, 50)
        killer = self._fake_zstd("import os, signal, sys\n"
                                 "if 'poison' in sys.argv[3]: os.kill(os.getpid(), signal.SIGKILL)\n" + FAKE_ZSTD)
        with mock.patch.object(codex, "_zstd", None), mock.patch.dict(os.environ, {"PATH": killer}):
            for _ in range(3):
                metrics_usage.collect(con)
                self.assertEqual(rows(), {"pending": (self.end, None, None, None, None),
                                          "old": (self.end, None, None, None, None),
                                          "good": (self.end, *split)})
            waits = records.meta_get(con, metrics_usage.DECODER_WAITS)
            self.assertEqual(set(waits), {str(logs["pending"]), str(logs["old"])})
            # the failing runs go last now, the one tried longest ago first
            tried = []
            measure = metrics_usage.measure
            with mock.patch.object(metrics_usage, "measure", lambda log, *a: tried.append(log.stem) or measure(log, *a)):
                con.execute(f"UPDATE metric_agent_runs SET ({metrics_usage.SPLIT})=(NULL,NULL,NULL,NULL) WHERE log=?",
                            (str(logs["good"]),))
                metrics_usage.collect(con)
            self.assertEqual(tried, ["good", "pending", "old"])
        with mock.patch.object(codex, "_zstd", None), mock.patch.dict(os.environ, {"PATH": self._fake_zstd()}):
            metrics_usage.collect(con)
        self.assertEqual(rows(), {name: (self.end, *split) for name in logs})
        self.assertEqual(records.meta_get(con, metrics_usage.DECODER_WAITS), {})

    @unittest.skipUnless(codex._zstd or shutil.which("zstd"), "needs Python 3.14+ or the zstd CLI")
    def test_codex_compressed_rollout_with_the_real_decoder(self):
        self.assertEqual(self._read_all(self._zst()), self._read_all(self.rollout))
        if codex._zstd and shutil.which("zstd"):  # also the CLI fallback on 3.14+
            with mock.patch.object(codex, "_zstd", None):
                self.assertEqual(self._read_all(self._zst()), self._read_all(self.rollout))

    def test_codex_chat_turn_records_tokens(self):
        log = self._codex_log("turn")
        con = sqlite3.connect(":memory:")
        self.addCleanup(con.close)
        con.row_factory = sqlite3.Row
        con.executescript(schema.SCHEMA)
        con.execute("INSERT INTO chat_conversations(id) VALUES('c')")
        con.execute("INSERT INTO chat_messages(conversation_id,role,handle) VALUES('c','assistant',?)", (f"1 {log}",))
        storage_db._migrate(con)
        chat._finalize(con, con.execute("SELECT * FROM chat_messages").fetchone())
        usage = con.execute(f"SELECT {', '.join(chat_usage.FIELDS)}, context_tokens, claude_session_id "
                            "FROM chat_messages").fetchone()
        self.assertEqual(tuple(usage), (200, 1100, 0, 50, 700, None))
        self.assertEqual(con.execute("SELECT session FROM chat_conversations").fetchone()[0], SID)

    def test_codex_answer_recovered_without_last_file(self):
        log = self._codex_log("ticket", split_stderr=False)
        self.assertFalse(Path(f"{log}.last").exists())
        self.assertEqual(runner.last_message(f"1 {log}", final_only=True), "resumed answer")
        metadata = Path(f"{log}.json").read_text()
        self.assertEqual(runner.transcript_answer(metadata, end=self.end, log=log), "resumed answer")
        self.assertEqual(runner.transcript_answer(metadata, end=self.end), "")  # no session id without the log
        linked = self.rollout.with_name("linked.jsonl")
        self.rollout.rename(linked)
        self.rollout.symlink_to(linked)  # a symlinked rollout is not shown in ticket history
        self.assertEqual(runner.transcript_answer(metadata, end=self.end, log=log), "")
        Path(f"{log}.last").write_text("saved final")
        self.assertEqual(runner.last_message(f"1 {log}", final_only=True), "saved final")

    def test_codex_session_id_only_from_cli_header(self):
        def sid(log):
            return runner.log_session(log, json.loads(Path(f"{log}.json").read_text()))

        self.assertEqual(sid(self._codex_log("chat")), ("codex", SID))  # not the id quoted on stdout
        # setup output longer than any fixed read window, quoting an id of its own
        log = self._codex_log("setup", split_stderr=False, setup=f"session id: {OTHER}\n" + "npm ci\n" * 5000)
        self.assertEqual(sid(log), ("codex", SID))
        self.assertEqual(runner.last_message(f"1 {log}", final_only=True), "resumed answer")
        for text in (f"session id: {OTHER}\n",  # no header at all
                     f"--- worktree setup ({MARK})\n{codex_header(OTHER)}",  # setup never reached the agent marker
                     f"OpenAI Codex v1\n--------\nmodel: m\n--------\nuser\nsession id: {OTHER}\n"):
            log.write_text(text)
            self.assertEqual(sid(log), ("codex", None))
            self.assertEqual(runner.last_message(f"1 {log}", final_only=True), "")
        log.write_text(f"warning: deprecated flag\n{codex_header()}")  # stderr lines before the header
        self.assertEqual(sid(log), ("codex", SID))

    def test_codex_setup_markers_carry_the_launch_token(self):
        def sid(log):
            return runner.log_session(log, json.loads(Path(f"{log}.json").read_text()))

        log = self._codex_log("legacy", split_stderr=False)
        # logs from before the token: where setup ends is ambiguous, so neither session nor answer is recovered
        for text in (f"--- worktree setup\nsetup-ok--- agent\n{codex_header()}",
                     f"--- worktree setup\n{codex_header(OTHER)}--- agent\n{codex_header()}",
                     f"--- worktree setup\nStarting --- agent\n{codex_header(OTHER)}--- agent\n{codex_header()}"):
            log.write_text(text)
            self.assertEqual(sid(log), ("codex", None))
            self.assertEqual(runner.last_message(f"1 {log}", final_only=True), "")
        # the wrapper puts both markers on lines of their own with this launch's token, which setup never sees
        mark = MARK
        for setup in ("printf setup-ok", "printf setup-bad; exit 3", 'printf "%s" "$TP_MARK"',
                      f"echo Starting --- agent; echo '--- agent'; echo '--- agent ({'f' * 32})'; "
                      + "echo npm install progress; " * 220 + f"printf '{codex_header(OTHER)}'"):
            out = subprocess.run(["sh", "-c", runner.SETUP_WRAPPER + 'printf "%s" "$HEADER"'], check=True,
                                 capture_output=True, text=True,
                                 env={**os.environ, "TP_SETUP": setup, "TP_MARK": mark,
                                      "HEADER": codex_header()}).stdout
            self.assertTrue(out.startswith(f"--- worktree setup ({mark})\n"), out[:80])
            self.assertIn(f"\n--- agent ({mark})\nOpenAI Codex", out)
            self.assertNotIn(f"{mark}{mark}", out)  # setup could not read the token
            if "exit 3" in setup:
                self.assertIn("setup-bad\n--- worktree setup failed (3)", out)
            log.write_text(out)
            self.assertEqual(sid(log), ("codex", SID))
            self.assertEqual(runner.last_message(f"1 {log}", final_only=True), "resumed answer")
            self.assertEqual(runner.agent_output(out), codex_header())
        # a log with the token but no marker yet (setup still running) has no session
        log.write_text(f"--- worktree setup ({mark})\n--- agent\n{codex_header(OTHER)}")
        self.assertEqual(sid(log), ("codex", None))

    def test_codex_interrupted_commentary_is_not_an_answer(self):
        log = self._codex_log("stopped", split_stderr=False)
        exit_at = at("2026-11-25T09:00:04.5Z")  # stopped after the progress note, before the final answer
        os.utime(Path(f"{log}.exit"), (exit_at, exit_at))
        self.assertEqual(runner.last_message(f"1 {log}", final_only=True), "")
        # rollouts older than the phase field: the latest assistant message, as before
        rows = codex_rows()
        for row in rows:
            row.get("payload", {}).pop("phase", None)
        self.rollout.write_text("".join(json.dumps(row) + "\n" for row in rows), encoding="utf-8")
        self.assertEqual(runner.last_message(f"1 {log}", final_only=True), "progress note")

    def test_claude_reader_matches_previous_transcript_totals(self):
        config = self.root / "claude"
        folder = config / "projects" / re.sub(r"[^A-Za-z0-9]", "-", str(self.cwd))
        folder.mkdir(parents=True)

        def response(second, ident, usage, text=None, **extra):
            content = [{"type": "text", "text": text}] if text else []
            return {"type": "assistant", "timestamp": f"2026-11-25T09:00:{second:02}Z", **extra,
                    "message": {"id": ident, "content": content, "usage": dict(zip(chat_usage.FIELDS, usage))}}

        (folder / "s-1.jsonl").write_text("".join(json.dumps(row) + "\n" for row in [
            response(1, "one", (20, 90, 40, 1)), response(1, "one", (20, 90, 40, 10), "partial"),
            response(2, "two", (30, 170, 5, 15), "done"),
            response(3, "side", (2000, 0, 0, 15), "side", isSidechain=True),
            response(30, "late", (5000, 0, 0, 10), "late"),
        ]))
        reader = agents.reader("claude")
        meta = {"cwd": str(self.cwd), "transcript_home": str(config)}
        path = reader.locate(meta, "s-1")
        self.assertEqual(path, folder / "s-1.jsonl")
        self.assertIsNone(reader.locate(meta, "../s-1"))
        texts = []
        self.assertEqual(reader.read(path, self.start, self.end, on_text=lambda t, s: texts.append(s)),
                         (50, 260, 45, 25, 205))
        self.assertEqual(texts, ["partial", "done"])
        self.assertEqual(reader.read(path, self.start, self.end, subagents=True), (2050, 260, 45, 40, 2000))
        self.assertIsNone(reader.read(path, self.end, self.end + 5))
        with mock.patch.dict(os.environ, CLAUDE_CONFIG_DIR=str(config)):
            self.assertEqual(reader.locate({"cwd": str(self.cwd)}, "s-1"), path)
        tool = {"type": "assistant", "timestamp": "2026-11-25T09:00:40Z",
                "message": {"content": [{"type": "tool_use", "id": "t1", "name": "Bash", "input": {}}]}}
        with path.open("a") as f:
            f.write(json.dumps(tool) + "\n")
        tools = []
        self.assertEqual(reader.read(path, self.end + 25, None, on_tool=lambda *a: tools.append(a[0])), (None,) * 5)
        self.assertEqual(tools, ["t1"])
        # only the subagent files remain: found with subagents, not without
        (folder / "s-1" / "subagents").mkdir(parents=True)
        (folder / "s-1" / "subagents" / "agent-a.jsonl").write_text(json.dumps(response(2, "sub", (1, 0, 0, 1))) + "\n")
        path.unlink()
        self.assertIsNone(reader.locate(meta, "s-1"))
        self.assertEqual(reader.read(reader.locate(meta, "s-1", subagents=True), self.start, self.end, subagents=True),
                         (1, 0, 0, 1, 1))

    def _agy_transcript(self, home: Path, sid: str, rows: list[dict]) -> Path:
        path = home / "brain" / sid / ".system_generated" / "logs" / "transcript.jsonl"
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text("".join(json.dumps(row) + "\n" for row in rows), encoding="utf-8")
        return path

    def test_agy_reader_locate_window_tokens_tools_and_text(self):
        agy_home = self.root / "agy"
        rows = [
            {"step_index": 0, "type": "USER_INPUT", "created_at": "2026-11-25T09:00:00Z", "content": "user prompt"},
            # before window
            {"step_index": 1, "type": "PLANNER_RESPONSE", "created_at": "2026-11-25T08:59:59Z",
             "input_tokens": 900, "cache_read_tokens": 100, "output_tokens": 50, "content": "old answer"},
            # inside window: tool calls + tokens, empty content
            {"step_index": 2, "type": "PLANNER_RESPONSE", "created_at": "2026-11-25T09:00:02Z",
             "input_tokens": 1000, "cache_read_tokens": 200, "output_tokens": 40, "content": "   ",
             "tool_calls": [
                 {"name": "run_command", "args": {"CommandLine": "ls"}},
                 {"name": "read_file", "args": {"Path": "/tmp/a"}},
             ]},
            # inside window: non-empty content + tokens
            {"step_index": 3, "type": "PLANNER_RESPONSE", "created_at": "2026-11-25T09:00:05Z",
             "input_tokens": 500, "cache_read_tokens": 1200, "output_tokens": 60, "content": "final agy answer"},
            # GENERIC content must not trigger on_text
            {"step_index": 4, "type": "GENERIC", "created_at": "2026-11-25T09:00:06Z", "content": "tool output"},
            # after window
            {"step_index": 5, "type": "PLANNER_RESPONSE", "created_at": "2026-11-25T09:00:20Z",
             "input_tokens": 4000, "cache_read_tokens": 0, "output_tokens": 90, "content": "late answer"},
        ]
        transcript = self._agy_transcript(agy_home, SID, rows)
        reader = agents.reader("agy")
        meta = {"cwd": str(self.cwd), "transcript_home": str(agy_home)}
        self.assertEqual(reader.locate(meta, SID), transcript)
        self.assertIsNone(reader.locate(meta, OTHER))
        for bad in ("not-a-uuid", "../" + SID[3:], "", None, 123):
            self.assertIsNone(reader.locate(meta, bad))
        # default home (~/.gemini/antigravity-cli)
        default_home = self.root / "home"
        default_transcript = self._agy_transcript(default_home / ".gemini" / "antigravity-cli", SID, rows)
        with mock.patch.dict(os.environ, {"HOME": str(default_home)}):
            self.assertEqual(reader.locate({}, SID), default_transcript)

        calls, tools, texts = [], [], []
        usage = reader.read(transcript, self.start, self.end,
                            on_call=lambda t, c: calls.append((t, c)),
                            on_tool=lambda *a: tools.append(a),
                            on_text=lambda t, s: texts.append((t, s)))
        # sum: in=1500, cache_read=1400, cache_creation=0, out=100; last context = 500 + 1200 = 1700
        self.assertEqual(usage, (1500, 1400, 0, 100, 1700))
        self.assertEqual(calls, [
            (at("2026-11-25T09:00:02Z"), (1000, 200, 0, 40)),
            (at("2026-11-25T09:00:05Z"), (500, 1200, 0, 60)),
        ])
        self.assertEqual(len(tools), 2)
        self.assertEqual([t[1] for t in tools], ["run_command", "read_file"])
        self.assertEqual([t[2] for t in tools], [{"CommandLine": "ls"}, {"Path": "/tmp/a"}])
        self.assertEqual(len({t[0] for t in tools}), 2)
        self.assertTrue(all(isinstance(t[0], str) for t in tools))
        self.assertEqual(texts, [(at("2026-11-25T09:00:05Z"), "final agy answer")])

        # empty window / missing file
        self.assertIsNone(reader.read(transcript, self.end + 1, self.end + 5))
        self.assertIsNone(reader.read(self.root / "missing.jsonl", self.start, self.end))

        # tool-only PLANNER_RESPONSE (no tokens) still returns readable Usage tuple
        tool_only = self._agy_transcript(agy_home, OTHER, [
            {"step_index": 1, "type": "PLANNER_RESPONSE", "created_at": "2026-11-25T09:00:03Z",
             "tool_calls": [{"name": "read_file", "args": {"Path": "/a"}}]},
        ])
        seen_tools = []
        self.assertEqual(reader.read(tool_only, self.start, self.end, on_tool=lambda *a: seen_tools.append(a)),
                         (None,) * 5)
        self.assertEqual(len(seen_tools), 1)

    def test_agy_reader_subagents_recursive_and_cycle_safe(self):
        agy_home = self.root / "agy-sub"
        sub1 = "11111111-1111-4111-8111-111111111111"
        sub2 = "22222222-2222-4222-8222-222222222222"
        missing = "33333333-3333-4333-8333-333333333333"

        def spawned(stamp, cid):
            return {
                "step_index": 2, "type": "GENERIC", "created_at": stamp,
                "content": (
                    "Created At: 2026-11-25T09:00:02Z\n"
                    "Created the following subagent:\n"
                    f'{{\n  "conversationId": "{cid}",\n  "logAbsoluteUri": "file:///tmp/x"\n}}\n'
                    "The subagent will send you a message."
                ),
            }

        parent = self._agy_transcript(agy_home, SID, [
            {"step_index": 1, "type": "PLANNER_RESPONSE", "created_at": "2026-11-25T09:00:01Z",
             "input_tokens": 100, "cache_read_tokens": 50, "output_tokens": 10,
             "tool_calls": [{"name": "invoke_subagent", "args": {}}]},
            spawned("2026-11-25T09:00:02Z", sub1),
            spawned("2026-11-25T09:00:02Z", missing),  # missing file is ignored
            {"step_index": 3, "type": "PLANNER_RESPONSE", "created_at": "2026-11-25T09:00:08Z",
             "input_tokens": 200, "cache_read_tokens": 150, "output_tokens": 20, "content": "parent done"},
        ])
        self._agy_transcript(agy_home, sub1, [
            # same step_index=1, index=0 as parent: synthetic tool ID must not collide
            {"step_index": 1, "type": "PLANNER_RESPONSE", "created_at": "2026-11-25T09:00:03Z",
             "input_tokens": 300, "cache_read_tokens": 100, "output_tokens": 30,
             "tool_calls": [{"name": "read_file", "args": {"Path": "/x"}}]},
            spawned("2026-11-25T09:00:04Z", sub2),
            spawned("2026-11-25T09:00:04Z", SID),  # cycle back to parent
        ])
        self._agy_transcript(agy_home, sub2, [
            {"step_index": 1, "type": "PLANNER_RESPONSE", "created_at": "2026-11-25T09:00:05Z",
             "input_tokens": 400, "cache_read_tokens": 0, "output_tokens": 40,
             "tool_calls": [{"name": "run_command", "args": {"CommandLine": "pwd"}}]},
            spawned("2026-11-25T09:00:06Z", sub1),  # cycle back to sub1
            spawned("2026-11-25T09:00:06Z", sub2),  # self cycle
        ])

        reader = agents.reader("agy")
        # without subagents
        tools_no_sub = []
        self.assertEqual(reader.read(parent, self.start, self.end, on_tool=lambda *a: tools_no_sub.append(a[0])),
                         (300, 200, 0, 30, 350))
        self.assertEqual(len(tools_no_sub), 1)

        # with subagents: parent (300, 200, 0, 30) + sub1 (300, 100, 0, 30) + sub2 (400, 0, 0, 40)
        tools_with_sub = []
        usage = reader.read(parent, self.start, self.end,
                            on_tool=lambda *a: tools_with_sub.append(a[0]), subagents=True)
        self.assertEqual(usage, (1000, 300, 0, 100, 350))
        self.assertEqual(len(tools_with_sub), 3)
        self.assertEqual(len(set(tools_with_sub)), 3)

        # metrics_usage.measure integrates automatically with subagents=True
        log = self.root / "agy-metrics.log"
        Path(f"{log}.conversation").write_text(SID)
        meta = {"agent": "agy", "cwd": str(self.cwd), "started": self.start, "transcript_home": str(agy_home)}
        tool, tokens, tool_count, _, _, sub_calls, sub_tokens = metrics_usage.measure(log, meta, self.start, self.end)
        self.assertEqual((tool, tokens, tool_count, sub_calls, sub_tokens), ("agy", (1000, 300, 0, 100), 3, 1, 870))

    def test_agy_runner_turn_usage_and_transcript_answer(self):
        agy_home = self.root / "agy-runner"
        self._agy_transcript(agy_home, SID, [
            {"step_index": 1, "type": "PLANNER_RESPONSE", "created_at": "2026-11-25T09:00:02Z",
             "input_tokens": 400, "cache_read_tokens": 100, "output_tokens": 25, "content": "first reply"},
            {"step_index": 2, "type": "PLANNER_RESPONSE", "created_at": "2026-11-25T09:00:06Z",
             "input_tokens": 250, "cache_read_tokens": 500, "output_tokens": 35, "content": "latest agy reply"},
        ])
        log = self.root / "agy-turn.log"
        log.write_text("")
        Path(f"{log}.conversation").write_text(SID)
        meta_text = json.dumps({"agent": "agy", "cwd": str(self.cwd), "started": self.start,
                                "transcript_home": str(agy_home)})
        Path(f"{log}.json").write_text(meta_text)
        exit_file = Path(f"{log}.exit")
        exit_file.write_text("0\n")
        os.utime(exit_file, (self.end, self.end))

        self.assertEqual(runner.turn_usage(f"1 {log}", self.end), (650, 600, 0, 60, 750))
        self.assertEqual(runner.transcript_answer(meta_text, end=self.end, log=log), "latest agy reply")
        self.assertEqual(runner.last_message(f"1 {log}", final_only=True), "latest agy reply")
        # symlinked transcript is refused for answer recovery
        sym_home = self.root / "agy-sym"
        sym_path = sym_home / "brain" / SID / ".system_generated" / "logs" / "transcript.jsonl"
        sym_path.parent.mkdir(parents=True, exist_ok=True)
        sym_path.symlink_to(agy_home / "brain" / SID / ".system_generated" / "logs" / "transcript.jsonl")
        sym_meta = json.dumps({"agent": "agy", "cwd": str(self.cwd), "started": self.start,
                               "transcript_home": str(sym_home)})
        self.assertEqual(runner.transcript_answer(sym_meta, end=self.end, log=log), "")

    def test_claude_reader_splits_parent_and_subagent_calls_and_tools(self):
        config = self.root / "claude-split"
        folder = config / "projects" / re.sub(r"[^A-Za-z0-9]", "-", str(self.cwd))
        folder.mkdir(parents=True)

        def row(sec, ident, counts, *, sidechain=False, tool_id=None, tool_name="Bash"):
            content = [{"type": "text", "text": f"msg-{ident}"}]
            if tool_id:
                content.append({"type": "tool_use", "id": tool_id, "name": tool_name, "input": {"command": "ls"}})
            return {
                "type": "assistant", "isSidechain": sidechain,
                "timestamp": f"2026-11-25T09:00:{sec:02d}Z",
                "message": {
                    "id": ident, "content": content,
                    "usage": {
                        "input_tokens": counts[0], "cache_read_input_tokens": counts[1],
                        "cache_creation_input_tokens": counts[2], "output_tokens": counts[3],
                    },
                },
            }

        parent = folder / "s-split.jsonl"
        parent.write_text("\n".join(json.dumps(r) for r in [
            row(1, "p1", (100, 50, 10, 20), tool_id="tp1"),
            row(2, "side1", (200, 30, 0, 15), sidechain=True, tool_id="tside1"),
            # repeated parent message appearing in sidechain stays attributed to parent
            row(2, "p1", (100, 50, 10, 20), sidechain=True),
        ]) + "\n", encoding="utf-8")
        sub_dir = folder / "s-split" / "subagents" / "nested"
        sub_dir.mkdir(parents=True)
        (sub_dir / "agent-1.jsonl").write_text("\n".join(json.dumps(r) for r in [
            row(3, "sub1", (300, 100, 5, 40), tool_id="tsub1", tool_name="Read"),
        ]) + "\n", encoding="utf-8")

        reader = agents.reader("claude")
        # subagents=False excludes sidechain and subagent files
        all_calls, sub_calls, all_tools, sub_tools = [], [], [], []
        usage_no_sub = reader.read(
            parent, self.start, self.end,
            on_call=lambda t, c: all_calls.append(c),
            on_subagent_call=lambda t, c: sub_calls.append(c),
            on_tool=lambda *a: all_tools.append(a[0]),
            on_subagent_tool=lambda *a: sub_tools.append(a[0]),
            subagents=False,
        )
        self.assertEqual(usage_no_sub, (100, 50, 10, 20, 160))
        self.assertEqual(all_calls, [(100, 50, 10, 20)])
        self.assertEqual(sub_calls, [])
        self.assertEqual(all_tools, ["tp1"])
        self.assertEqual(sub_tools, [])

        # subagents=True reports total in on_call/on_tool and subagents (sidechain + agent-*.jsonl) in on_subagent_*
        all_calls, sub_calls, all_tools, sub_tools = [], [], [], []
        usage = reader.read(
            parent, self.start, self.end,
            on_call=lambda t, c: all_calls.append(c),
            on_subagent_call=lambda t, c: sub_calls.append(c),
            on_tool=lambda *a: all_tools.append(a[0]),
            on_subagent_tool=lambda *a: sub_tools.append(a[0]),
            subagents=True,
        )
        self.assertEqual(usage[:4], (600, 180, 15, 75))
        self.assertEqual(tuple(map(sum, zip(*all_calls))), (600, 180, 15, 75))
        self.assertEqual(tuple(map(sum, zip(*sub_calls))), (500, 130, 5, 55))
        self.assertEqual(all_tools, ["tp1", "tside1", "tsub1"])
        self.assertEqual(sub_tools, ["tside1", "tsub1"])

    def _codex_rollout(self, folder: Path, sid: str, rows: list[dict], *, zst: bool = False) -> Path:
        folder.mkdir(parents=True, exist_ok=True)
        name = f"rollout-2026-11-25T09-00-00-{sid}.jsonl" + (".zst" if zst else "")
        path = folder / name
        raw = "".join(json.dumps(r) + "\n" for r in rows).encode("utf-8")
        if zst:
            path.write_bytes(zstd_frame(raw))
        else:
            path.write_bytes(raw)
        return path

    def test_codex_reader_subagents_spawn_and_parent_thread_id_and_cycles(self):
        home = self.root / "codex-sub"
        day0 = home / "sessions" / "2026" / "11" / "25"
        day1 = home / "sessions" / "2026" / "11" / "26"
        archived = home / "archived_sessions"
        parent_id = SID
        sub1 = "11111111-1111-4111-8111-111111111111"  # found by spawn_agent output + also has parent_thread_id
        sub2 = "22222222-2222-4222-8222-222222222222"  # grandchild spawned by sub1, cycles back to parent & sub1
        sub3 = "33333333-3333-4333-8333-333333333333"  # adjacent day, matched only by parent_thread_id
        sub4 = "44444444-4444-4444-8444-444444444444"  # archived_sessions, matched only by parent_thread_id
        unrelated = "55555555-5555-4555-8555-555555555555"

        def meta(sid, parent=None):
            payload = {"id": sid}
            if parent:
                payload["source"] = {"subagent": {"thread_spawn": {"parent_thread_id": parent}}}
            else:
                payload["source"] = "cli"
            return {"type": "session_meta", "timestamp": "2026-11-25T09:00:00Z", "payload": payload}

        def tok(stamp, inp, cached, out):
            return {"type": "event_msg", "timestamp": stamp, "payload": {"type": "token_count", "info": {
                "total_token_usage": {"input_tokens": inp, "cached_input_tokens": cached, "output_tokens": out}}}}

        def spawn(stamp, call_id, child_id):
            return [
                {"type": "response_item", "timestamp": stamp, "payload": {
                    "type": "function_call", "call_id": call_id, "name": "spawn_agent", "arguments": "{}"}},
                {"type": "response_item", "timestamp": stamp, "payload": {
                    "type": "function_call_output", "call_id": call_id,
                    "output": json.dumps({"agent_id": child_id, "nickname": "w"})}},
            ]

        def tool(stamp, call_id, name="exec_command"):
            return {"type": "response_item", "timestamp": stamp, "payload": {
                "type": "function_call", "call_id": call_id, "name": name, "arguments": '{"cmd": "pwd"}'}}

        parent = self._codex_rollout(day0, parent_id, [
            meta(parent_id),
            *spawn("2026-11-25T09:00:01Z", "sp-1", sub1),
            tok("2026-11-25T09:00:02Z", 500, 300, 20),  # (200, 300, 0, 20)
        ])
        self._codex_rollout(day0, sub1, [
            meta(sub1, parent=parent_id),
            *spawn("2026-11-25T09:00:02Z", "sp-2", sub2),
            tok("2026-11-25T09:00:03Z", 400, 100, 30),  # (300, 100, 0, 30)
        ])
        self._codex_rollout(day0, sub2, [
            meta(sub2, parent=sub1),
            *spawn("2026-11-25T09:00:03Z", "sp-cyc1", parent_id),
            *spawn("2026-11-25T09:00:03Z", "sp-cyc2", sub1),
            *spawn("2026-11-25T09:00:03Z", "sp-cyc3", sub2),
            tool("2026-11-25T09:00:04Z", "t-sub2"),
            tok("2026-11-25T09:00:04Z", 150, 50, 10),  # (100, 50, 0, 10)
        ])
        self._codex_rollout(day1, sub3, [
            meta(sub3, parent=parent_id),
            tool("2026-11-25T09:00:05Z", "t-sub3"),
            tok("2026-11-25T09:00:05Z", 250, 50, 15),  # (200, 50, 0, 15)
        ])
        self._codex_rollout(archived, sub4, [
            meta(sub4, parent=parent_id),
            tok("2026-11-25T09:00:06Z", 120, 20, 5),  # (100, 20, 0, 5)
        ])
        self._codex_rollout(day0, unrelated, [
            meta(unrelated),
            tok("2026-11-25T09:00:07Z", 9999, 0, 999),
        ])

        reader = agents.reader("codex")
        # subagents=False reads only parent
        all_calls, sub_calls, all_tools, sub_tools = [], [], [], []
        usage_no_sub = reader.read(
            parent, self.start, self.end,
            on_call=lambda t, c: all_calls.append(c),
            on_subagent_call=lambda t, c: sub_calls.append(c),
            on_tool=lambda *a: all_tools.append(a[0]),
            on_subagent_tool=lambda *a: sub_tools.append(a[0]),
            subagents=False,
        )
        self.assertEqual(usage_no_sub, (200, 300, 0, 20, 500))
        self.assertEqual(all_calls, [(200, 300, 0, 20)])
        self.assertEqual(sub_calls, [])
        self.assertEqual(all_tools, ["sp-1"])
        self.assertEqual(sub_tools, [])

        # subagents=True sums parent + sub1 + sub2 + sub3 + sub4 without double-counting or cycles
        all_calls, sub_calls, all_tools, sub_tools = [], [], [], []
        usage = reader.read(
            parent, self.start, self.end,
            on_call=lambda t, c: all_calls.append(c),
            on_subagent_call=lambda t, c: sub_calls.append(c),
            on_tool=lambda *a: all_tools.append(a[0]),
            on_subagent_tool=lambda *a: sub_tools.append(a[0]),
            subagents=True,
        )
        # parent: (200, 300, 0, 20)
        # subs: sub1(300, 100, 0, 30) + sub2(100, 50, 0, 10) + sub3(200, 50, 0, 15) + sub4(100, 20, 0, 5)
        #     = (700, 220, 0, 60)
        # total: (900, 520, 0, 80)
        self.assertEqual(usage[:4], (900, 520, 0, 80))
        self.assertEqual(tuple(map(sum, zip(*all_calls))), (900, 520, 0, 80))
        self.assertEqual(tuple(map(sum, zip(*sub_calls))), (700, 220, 0, 60))
        self.assertIn("sp-1", all_tools)
        self.assertNotIn("sp-1", sub_tools)
        self.assertEqual(set(sub_tools), {"sp-2", "sp-cyc1", "sp-cyc2", "sp-cyc3", "t-sub2", "t-sub3"})

        # metrics_usage.measure automatically includes Codex subagents
        log = self.root / "codex-sub.log"
        log.write_text(codex_header(parent_id), encoding="utf-8")
        meta_obj = {"agent": "codex", "cwd": str(self.cwd), "started": self.start, "transcript_home": str(home)}
        tool_name, tokens, tool_count, _, _, sub_calls, sub_tokens = metrics_usage.measure(log, meta_obj, self.start, self.end)
        self.assertEqual((tool_name, tokens, tool_count, sub_calls, sub_tokens),
                         ("codex", (900, 520, 0, 80), 7, 5, 980))

    def test_codex_reader_subagents_zst_and_decoder_unavailable(self):
        home = self.root / "codex-sub-zst"
        day0 = home / "sessions" / "2026" / "11" / "25"
        archived = home / "archived_sessions"
        parent_id = SID
        sub_spawn = "11111111-1111-4111-8111-111111111111"
        sub_meta = "22222222-2222-4222-8222-222222222222"

        def meta(sid, parent=None):
            payload = {"id": sid}
            if parent:
                payload["source"] = {"subagent": {"thread_spawn": {"parent_thread_id": parent}}}
            return {"type": "session_meta", "timestamp": "2026-11-25T09:00:00Z", "payload": payload}

        def tok(stamp, inp, cached, out):
            return {"type": "event_msg", "timestamp": stamp, "payload": {"type": "token_count", "info": {
                "total_token_usage": {"input_tokens": inp, "cached_input_tokens": cached, "output_tokens": out}}}}

        parent = self._codex_rollout(day0, parent_id, [
            meta(parent_id),
            {"type": "response_item", "timestamp": "2026-11-25T09:00:01Z", "payload": {
                "type": "function_call", "call_id": "sp-z", "name": "spawn_agent", "arguments": "{}"}},
            {"type": "response_item", "timestamp": "2026-11-25T09:00:01Z", "payload": {
                "type": "function_call_output", "call_id": "sp-z",
                "output": json.dumps({"agent_id": sub_spawn})}},
            tok("2026-11-25T09:00:02Z", 300, 100, 10),  # (200, 100, 0, 10)
        ])
        self._codex_rollout(day0, sub_spawn, [
            meta(sub_spawn, parent=parent_id),
            tok("2026-11-25T09:00:03Z", 200, 50, 20),  # (150, 50, 0, 20)
        ], zst=True)
        self._codex_rollout(archived, sub_meta, [
            meta(sub_meta, parent=parent_id),
            tok("2026-11-25T09:00:04Z", 150, 50, 5),  # (100, 50, 0, 5)
        ], zst=True)

        reader = agents.reader("codex")
        empty = self.root / "empty-bin"
        empty.mkdir()
        with mock.patch.object(codex, "_zstd", None):
            # working zstd decoder reads both .jsonl.zst children
            all_calls, sub_calls = [], []
            with mock.patch.dict(os.environ, {"PATH": self._fake_zstd()}):
                usage = reader.read(
                    parent, self.start, self.end,
                    on_call=lambda t, c: all_calls.append(c),
                    on_subagent_call=lambda t, c: sub_calls.append(c),
                    subagents=True,
                )
            self.assertEqual(usage[:4], (450, 200, 0, 35))
            self.assertEqual(tuple(map(sum, zip(*all_calls))), (450, 200, 0, 35))
            self.assertEqual(tuple(map(sum, zip(*sub_calls))), (250, 100, 0, 25))

            # missing zstd raises DecoderUnavailable and emits no partial callbacks
            partial_all, partial_sub = [], []
            with mock.patch.dict(os.environ, {"PATH": str(empty)}), self.assertRaises(codex.DecoderUnavailable):
                reader.read(
                    parent, self.start, self.end,
                    on_call=lambda t, c: partial_all.append(c),
                    on_subagent_call=lambda t, c: partial_sub.append(c),
                    subagents=True,
                )
            self.assertEqual((partial_all, partial_sub), ([], []))

            # when all spawn_agent children are plain .jsonl, an unrelated .jsonl.zst does not fail without zstd
            plain_sub = self._codex_rollout(day0, sub_spawn, [
                meta(sub_spawn, parent=parent_id),
                tok("2026-11-25T09:00:03Z", 200, 50, 20),
            ], zst=False)
            self.assertTrue(plain_sub.is_file())
            plain_all, plain_sub_calls = [], []
            with mock.patch.dict(os.environ, {"PATH": str(empty)}):
                usage_plain = reader.read(
                    parent, self.start, self.end,
                    on_call=lambda t, c: plain_all.append(c),
                    on_subagent_call=lambda t, c: plain_sub_calls.append(c),
                    subagents=True,
                )
            self.assertEqual(usage_plain[:4], (350, 150, 0, 30))
            self.assertEqual(tuple(map(sum, zip(*plain_sub_calls))), (150, 50, 0, 20))

    def test_agy_reader_splits_parent_and_subagent_calls_and_tools(self):
        agy_home = self.root / "agy-split"
        sub1 = "11111111-1111-4111-8111-111111111111"
        sub2 = "22222222-2222-4222-8222-222222222222"

        def spawned(stamp, cid):
            return {
                "step_index": 2, "type": "GENERIC", "created_at": stamp,
                "content": f'Created the following subagent:\n{{"conversationId": "{cid}"}}\n',
            }

        parent = self._agy_transcript(agy_home, SID, [
            {"step_index": 1, "type": "PLANNER_RESPONSE", "created_at": "2026-11-25T09:00:01Z",
             "input_tokens": 100, "cache_read_tokens": 50, "output_tokens": 10,
             "tool_calls": [{"name": "invoke_subagent", "args": {}}]},
            spawned("2026-11-25T09:00:02Z", sub1),
            {"step_index": 3, "type": "PLANNER_RESPONSE", "created_at": "2026-11-25T09:00:06Z",
             "input_tokens": 200, "cache_read_tokens": 150, "output_tokens": 20},
        ])
        self._agy_transcript(agy_home, sub1, [
            {"step_index": 1, "type": "PLANNER_RESPONSE", "created_at": "2026-11-25T09:00:03Z",
             "input_tokens": 300, "cache_read_tokens": 100, "output_tokens": 30,
             "tool_calls": [{"name": "read_file", "args": {"Path": "/x"}}]},
            spawned("2026-11-25T09:00:04Z", sub2),
            spawned("2026-11-25T09:00:04Z", SID),  # cycle back to parent
        ])
        self._agy_transcript(agy_home, sub2, [
            {"step_index": 1, "type": "PLANNER_RESPONSE", "created_at": "2026-11-25T09:00:05Z",
             "input_tokens": 400, "cache_read_tokens": 0, "output_tokens": 40,
             "tool_calls": [{"name": "run_command", "args": {"CommandLine": "pwd"}}]},
        ])

        reader = agents.reader("agy")
        all_calls, sub_calls, all_tools, sub_tools = [], [], [], []
        usage = reader.read(
            parent, self.start, self.end,
            on_call=lambda t, c: all_calls.append(c),
            on_subagent_call=lambda t, c: sub_calls.append(c),
            on_tool=lambda *a: all_tools.append(a[1]),
            on_subagent_tool=lambda *a: sub_tools.append(a[1]),
            subagents=True,
        )
        self.assertEqual(usage, (1000, 300, 0, 100, 350))
        self.assertEqual(tuple(map(sum, zip(*all_calls))), (1000, 300, 0, 100))
        self.assertEqual(tuple(map(sum, zip(*sub_calls))), (700, 100, 0, 70))
        self.assertEqual(all_tools, ["invoke_subagent", "read_file", "run_command"])
        self.assertEqual(sub_tools, ["read_file", "run_command"])

        # subagents=False does not emit subagent callbacks
        no_sub_calls, no_sub_tools = [], []
        reader.read(
            parent, self.start, self.end,
            on_subagent_call=lambda t, c: no_sub_calls.append(c),
            on_subagent_tool=lambda *a: no_sub_tools.append(a),
            subagents=False,
        )
        self.assertEqual((no_sub_calls, no_sub_tools), ([], []))

    def test_agent_state_reads_exit_code_across_races_and_corrupt_files(self):
        log = self.root / "race.log"
        handle = f"12345 {log}"

        # TOCTOU race: .exit appears while _alive(pid) is checking and returns False.
        def write_exit_on_alive(_pid):
            Path(f"{log}.exit").write_text("0\n", encoding="utf-8")
            return False

        with mock.patch.object(runner, "_alive", side_effect=write_exit_on_alive):
            self.assertEqual(runner.agent_state(handle), (False, 0))

        # Process killed before wrapper writes .exit -> (False, None).
        Path(f"{log}.exit").unlink()
        with mock.patch.object(runner, "_alive", return_value=False):
            self.assertEqual(runner.agent_state(handle), (False, None))

        # Empty or non-integer .exit -> (False, -1).
        for bad in ("", "   \n", "not-an-int\n"):
            Path(f"{log}.exit").write_text(bad, encoding="utf-8")
            self.assertEqual(runner.agent_state(handle), (False, -1))

    def test_launch_writes_exit_file_atomically(self):
        popen = subprocess.Popen
        spawned: list[subprocess.Popen[str]] = []

        def tracked_popen(*args, **kwargs):
            proc = popen(*args, **kwargs)
            spawned.append(proc)
            return proc

        self.addCleanup(lambda: [p.wait(timeout=5) for p in spawned])

        for expected_code, capture_final in ((0, False), (7, True)):
            with self.subTest(expected_code=expected_code, capture_final=capture_final), mock.patch.object(
                runner, "LOGS", self.root
            ), mock.patch.object(
                runner, "command", return_value=["sh", "-c", f"echo 'reply'; exit {expected_code}"]
            ), mock.patch.object(
                runner, "gh_env", side_effect=lambda env, **_: env
            ), mock.patch(
                "ticket_pilot.accounts.agent_env", return_value={}
            ), mock.patch.object(
                subprocess, "Popen", side_effect=tracked_popen
            ):
                handle = runner.launch(
                    str(self.cwd),
                    "hi",
                    f"exit-{expected_code}",
                    agent={"tool": "claude"},
                    capture_final=capture_final,
                )
            deadline = time.monotonic() + 5.0
            while runner.running(handle) and time.monotonic() < deadline:
                time.sleep(0.02)
            self.assertEqual(runner.agent_state(handle), (False, expected_code))
            log = runner.log_path(handle)
            self.assertIsNotNone(log)
            self.assertTrue(Path(f"{log}.exit").exists())
            self.assertFalse(Path(f"{log}.exit.tmp").exists())


class ModelFallbackReaderTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name).resolve()
        self.start = at("2026-12-20T10:00:00Z")
        self.end = at("2026-12-20T10:30:00Z")

    def test_codex_header_fields_respects_setup_marker_and_block_end(self):
        log = self.root / "with-setup.log"
        log.write_text(
            f"--- worktree setup ({MARK})\n"
            "OpenAI Codex v0.170.0\n--------\nmodel: fake-setup\nreasoning effort: low\n--------\n"
            f"--- agent ({MARK})\n"
            "warning line\n"
            "OpenAI Codex v0.172.0\n--------\n"
            "workdir: /w\n"
            "model: gpt-6.2-sol\n"
            "reasoning effort: none\n"
            f"session id: {SID}\n"
            "--------\n"
            "model: fake-after\nreasoning effort: high\n",
            encoding="utf-8",
        )
        self.assertEqual(
            runner.codex_header_fields(log),
            {"model": "gpt-6.2-sol", "effort": "none", "session": SID},
        )
        self.assertEqual(runner.codex_header_session(log), SID)

        # Split stderr reads .err only and ignores .log body.
        split = self.root / "split.log"
        split.write_text("OpenAI Codex v0.172.0\n--------\nmodel: wrong-body\n--------\n", encoding="utf-8")
        Path(f"{split}.err").write_text(
            f"OpenAI Codex v0.172.0\n--------\nmodel: gpt-6.1\nreasoning effort: HIGH\nsession id: {OTHER}\n--------\n",
            encoding="utf-8",
        )
        self.assertEqual(
            runner.codex_header_fields(split),
            {"model": "gpt-6.1", "effort": "HIGH", "session": OTHER},
        )

        # Untokenized setup marker returns empty dict (ambiguous setup end).
        ambiguous = self.root / "old-setup.log"
        ambiguous.write_text(
            "--- worktree setup\n--- agent\nOpenAI Codex v0.172.0\n--------\nmodel: gpt-x\n--------\n",
            encoding="utf-8",
        )
        self.assertEqual(runner.codex_header_fields(ambiguous), {})

    def test_codex_reader_on_model_prefers_window_turn_context_and_ignores_subagent(self):
        codex_home = self.root / "codex"
        folder = codex_home / "sessions/2026/12/20"
        folder.mkdir(parents=True)
        parent = folder / f"rollout-2026-12-20T09-00-00-{SID}.jsonl"
        child = folder / f"rollout-2026-12-20T10-05-00-{OTHER}.jsonl"
        parent_rows = [
            {"type": "session_meta", "timestamp": "2026-12-20T09:00:00Z", "payload": {"id": SID, "model": "gpt-meta", "effort": "low"}},
            {"type": "turn_context", "timestamp": "2026-12-20T09:30:00Z", "payload": {"model": "gpt-prior", "effort": "medium"}},
            {"type": "turn_context", "timestamp": "2026-12-20T10:01:00Z", "payload": {
                "collaboration_mode": {"settings": {"model": "gpt-6.2-sol", "reasoning_effort": "high"}}}},
            {"type": "response_item", "timestamp": "2026-12-20T10:02:00Z", "payload": {
                "type": "function_call", "call_id": "sp", "name": "spawn_agent", "arguments": "{}"}},
            {"type": "response_item", "timestamp": "2026-12-20T10:03:00Z", "payload": {
                "type": "function_call_output", "call_id": "sp", "output": json.dumps({"agent_id": OTHER})}},
            {"type": "event_msg", "timestamp": "2026-12-20T10:04:00Z", "payload": {
                "type": "token_count", "info": {"total_token_usage": {"input_tokens": 100, "cached_input_tokens": 0, "output_tokens": 10}}}},
        ]
        child_rows = [
            {"type": "session_meta", "timestamp": "2026-12-20T10:05:00Z", "payload": {
                "id": OTHER, "model": "gpt-child", "effort": "xhigh",
                "source": {"subagent": {"thread_spawn": {"parent_thread_id": SID}}}}},
            {"type": "event_msg", "timestamp": "2026-12-20T10:06:00Z", "payload": {
                "type": "token_count", "info": {"total_token_usage": {"input_tokens": 50, "cached_input_tokens": 0, "output_tokens": 5}}}},
        ]
        parent.write_text("".join(json.dumps(r) + "\n" for r in parent_rows), encoding="utf-8")
        child.write_text("".join(json.dumps(r) + "\n" for r in child_rows), encoding="utf-8")

        seen: list[tuple[str | None, str | None]] = []
        agents.codex.READER.read(parent, self.start, self.end, on_model=lambda m, e: seen.append((m, e)), subagents=True)
        self.assertEqual(seen, [("gpt-6.2-sol", "high")])

        # Earlier window falls back to session_meta when no turn_context is present.
        seen.clear()
        agents.codex.READER.read(
            parent, at("2026-12-20T09:00:00Z"), at("2026-12-20T09:10:00Z"),
            on_model=lambda m, e: seen.append((m, e)), subagents=False,
        )
        self.assertEqual(seen, [("gpt-meta", "low")])

        # Prior turn_context wins over session_meta when window has no turn_context of its own.
        seen.clear()
        agents.codex.READER.read(
            parent, at("2026-12-20T09:40:00Z"), at("2026-12-20T09:50:00Z"),
            on_model=lambda m, e: seen.append((m, e)), subagents=False,
        )
        self.assertEqual(seen, [("gpt-prior", "medium")])

        # Window turn_context with effort: "none" overrides session_meta.effort: "high" (normalized to None by caller).
        none_rollout = folder / f"rollout-2026-12-20T11-00-00-{SID}.jsonl"
        none_rollout.write_text("".join(json.dumps(r) + "\n" for r in [
            {"type": "session_meta", "timestamp": "2026-12-20T11:00:00Z", "payload": {"id": SID, "model": "gpt-6.2-sol", "effort": "high"}},
            {"type": "turn_context", "timestamp": "2026-12-20T11:01:00Z", "payload": {"effort": "none"}},
            {"type": "event_msg", "timestamp": "2026-12-20T11:02:00Z", "payload": {
                "type": "token_count", "info": {"total_token_usage": {"input_tokens": 10, "cached_input_tokens": 0, "output_tokens": 5}}}},
        ]), encoding="utf-8")
        seen.clear()
        agents.codex.READER.read(
            none_rollout, at("2026-12-20T11:00:00Z"), at("2026-12-20T11:10:00Z"),
            on_model=lambda m, e: seen.append((m, e)), subagents=False,
        )
        self.assertEqual(seen, [("gpt-6.2-sol", "none")])

    def test_claude_reader_on_model_filters_synthetic_dedups_and_ignores_subagent(self):
        project = self.root / "claude/projects/work"
        sub_dir = project / SID / "subagents"
        sub_dir.mkdir(parents=True)
        parent = project / f"{SID}.jsonl"
        parent_rows = [
            {"type": "assistant", "timestamp": "2026-12-20T10:01:00Z", "message": {
                "id": "m-syn", "model": "<synthetic>", "usage": {"input_tokens": 1, "output_tokens": 1}, "content": []}},
            {"type": "assistant", "timestamp": "2026-12-20T10:02:00Z", "message": {
                "id": "m-1", "model": "claude-opus-5-5", "usage": {"input_tokens": 10, "output_tokens": 5}, "content": []}},
            {"type": "assistant", "timestamp": "2026-12-20T10:02:10Z", "message": {
                "id": "m-2", "model": "claude-opus-5-5", "usage": {"input_tokens": 10, "output_tokens": 5}, "content": []}},
            # Repeated streaming chunks for a single secondary message must not outvote two opus messages.
            *[
                {"type": "assistant", "timestamp": "2026-12-20T10:03:00Z", "message": {
                    "id": "m-haiku", "model": "claude-haiku-4-5", "usage": {"input_tokens": 10, "output_tokens": 5}, "content": []}}
                for _ in range(5)
            ],
            {"type": "assistant", "timestamp": "2026-12-20T10:04:00Z", "isSidechain": True, "message": {
                "id": "m-side", "model": "claude-sonnet-4-5", "usage": {"input_tokens": 10, "output_tokens": 5}, "content": []}},
        ]
        parent.write_text("".join(json.dumps(r) + "\n" for r in parent_rows), encoding="utf-8")
        (sub_dir / "agent-1.jsonl").write_text(json.dumps({
            "type": "assistant", "timestamp": "2026-12-20T10:05:00Z", "isSidechain": True, "message": {
                "id": "m-sub", "model": "claude-sub-model", "usage": {"input_tokens": 10, "output_tokens": 5}, "content": []},
        }) + "\n", encoding="utf-8")

        seen: list[tuple[str | None, str | None]] = []
        agents.claude.READER.read(parent, self.start, self.end, on_model=lambda m, e: seen.append((m, e)), subagents=True)
        self.assertEqual(seen, [("claude-opus-5-5", None)])

    def test_agy_reader_on_model_extracts_model_without_synthesizing_slug_effort(self):
        brain = self.root / "agy/brain"
        parent_log = brain / SID / ".system_generated/logs/transcript.jsonl"
        sub_log = brain / OTHER / ".system_generated/logs/transcript.jsonl"
        parent_log.parent.mkdir(parents=True)
        sub_log.parent.mkdir(parents=True)
        parent_log.write_text("".join(json.dumps(r) + "\n" for r in [
            {"step_index": 1, "type": "PLANNER_RESPONSE", "created_at": "2026-12-20T10:01:00Z",
             "model": "gemini-helium-high", "input_tokens": 10, "output_tokens": 5},
            {"step_index": 2, "type": "GENERIC", "created_at": "2026-12-20T10:02:00Z",
             "content": f'Created the following subagent: {{"conversationId": "{OTHER}"}}'},
        ]), encoding="utf-8")
        sub_log.write_text(json.dumps({
            "step_index": 1, "type": "PLANNER_RESPONSE", "created_at": "2026-12-20T10:03:00Z",
            "model": "gemini-flash-low", "effort": "low", "input_tokens": 10, "output_tokens": 5,
        }) + "\n", encoding="utf-8")

        seen: list[tuple[str | None, str | None]] = []
        agents.agy.READER.read(parent_log, self.start, self.end, on_model=lambda m, e: seen.append((m, e)), subagents=True)
        self.assertEqual(seen, [("gemini-helium-high", None)])

        # Whitespace-only effort falls back to reasoning_effort on parent rows.
        parent_log.write_text(json.dumps({
            "step_index": 1, "type": "PLANNER_RESPONSE", "created_at": "2026-12-20T10:01:00Z",
            "model": "gemini-helium-high", "effort": "   ", "reasoning_effort": "HIGH",
            "input_tokens": 10, "output_tokens": 5,
        }) + "\n", encoding="utf-8")
        seen.clear()
        agents.agy.READER.read(parent_log, self.start, self.end, on_model=lambda m, e: seen.append((m, e)), subagents=False)
        self.assertEqual(seen, [("gemini-helium-high", "HIGH".lower())])


if __name__ == "__main__":
    unittest.main()
