"""Per-tool session readers (ticket_pilot/agents): Claude and Codex fixtures, chat turn tokens, answer recovery."""
import json
import os
import re
import shutil
import sqlite3
import struct
import subprocess
import sys
import tempfile
import unittest
from datetime import datetime
from pathlib import Path
from unittest import mock

from ticket_pilot import agents, chat, chat_usage, core, runner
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
        self.assertIsNotNone(agents.reader("claude"))
        self.assertIsNotNone(agents.reader("codex"))
        for tool in ("agy", "opencode", None, 3):
            self.assertIsNone(agents.reader(tool))
        log = self.root / "agy.log"
        log.write_text("answer")
        Path(f"{log}.json").write_text(json.dumps({"agent": "agy", "cwd": str(self.cwd), "started": self.start}))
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
        con.executescript(core.SCHEMA)
        core._migrate(con)
        core.meta_set(con, "metrics_history_discovered", True)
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
                self.assertEqual(set(core.meta_get(con, metrics_usage.TOKEN_RETRY)), {str(log) for log in logs})
            with mock.patch.dict(os.environ, {"PATH": self._fake_zstd()}):
                self.assertEqual(metrics_usage.collect(con), 2)
            self.assertEqual(rows(), [(self.end, expected), (self.end, expected)])
            self.assertEqual(core.meta_get(con, metrics_usage.TOKEN_RETRY), [])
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
        con.executescript(core.SCHEMA)
        core._migrate(con)
        core.meta_set(con, "metrics_history_discovered", True)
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
        self.assertEqual(set(core.meta_get(con, metrics_usage.DECODER_WAITS)), {str(logs["newest"]), str(logs["newer"])})
        with mock.patch.object(codex, "_zstd", None), mock.patch.dict(os.environ, {"PATH": self._fake_zstd()}):
            self.assertEqual(metrics_usage.collect(con), 2)
        self.assertEqual(tokens(), {"plain": 1350, "newest": 1350, "newer": 1350})
        self.assertEqual(core.meta_get(con, metrics_usage.DECODER_WAITS), {})

    def test_decoder_killed_on_one_rollout_does_not_hold_up_other_compressed_runs(self):
        """zstd killed by a signal on one rollout only (an unmeasured run and a split backfill): the other compressed
        backfill is still decoded on the same tick, and the failing runs are tried again after it (TOOTHPASTE-117)."""
        from ticket_pilot import metrics_usage

        con = sqlite3.connect(":memory:")
        self.addCleanup(con.close)
        con.row_factory = sqlite3.Row
        con.executescript(core.SCHEMA)
        core._migrate(con)
        core.meta_set(con, "metrics_history_discovered", True)
        core.meta_set(con, metrics_usage.BACKFILL, 1)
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
            waits = core.meta_get(con, metrics_usage.DECODER_WAITS)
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
        self.assertEqual(core.meta_get(con, metrics_usage.DECODER_WAITS), {})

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
        con.executescript(core.SCHEMA)
        con.execute("INSERT INTO chat_conversations(id) VALUES('c')")
        con.execute("INSERT INTO chat_messages(conversation_id,role,handle) VALUES('c','assistant',?)", (f"1 {log}",))
        core._migrate(con)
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


if __name__ == "__main__":
    unittest.main()
