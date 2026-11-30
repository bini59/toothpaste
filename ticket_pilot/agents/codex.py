"""Codex sessions: <CODEX_HOME>/sessions/YYYY/MM/DD/rollout-*-<session>.jsonl (or archived_sessions/).
Codex 0.171+ compresses finished sessions to rollout-*-<session>.jsonl.zst (TOOTHPASTE-117)."""
from __future__ import annotations

import os
import re
import subprocess
from contextlib import contextmanager
from datetime import datetime, timedelta
from pathlib import Path

from ..chat_usage import _json, _object, _total
from . import SHELL_TOOLS, timestamp

TOOL_ITEMS = {"function_call", "custom_tool_call", "local_shell_call", "web_search_call",
              "image_generation_call", "mcp_tool_call"}


def _int(usage, key):
    n = usage.get(key, 0)
    return n if type(n) is int and n >= 0 else 0


try:  # Python 3.14+
    from compression import zstd as _zstd
    _ZstdError = _zstd.ZstdError
except ImportError:
    _zstd = None
    _ZstdError = OSError


class DecoderUnavailable(OSError):
    """A .jsonl.zst rollout could not be read because this host cannot run a zstd decoder or the decoder was stopped
    by a signal (not a broken file)."""


class DecoderKilled(DecoderUnavailable):
    """The zstd decoder ran but was stopped by a signal while reading one rollout. The decoder itself works, so other
    rollouts are still worth a try (TOOTHPASTE-117)."""


# Exit codes of a program that never ran: 126 cannot execute, 127 not found (e.g. the loader misses a library).
_NOT_RUN = (126, 127)


@contextmanager
def _lines(path):
    """Byte lines of a rollout. A .zst rollout is read with compression.zstd (Python 3.14+), else streamed through
    `zstd -dc`. DecoderUnavailable when zstd is missing, cannot run or is killed by a signal; another OSError when
    zstd exits with an error (the file is broken)."""
    if path.suffix != ".zst":
        with path.open("rb") as f:
            yield f
    elif _zstd is not None:
        with _zstd.open(path, "rb") as f:
            yield f
    else:
        try:
            proc = subprocess.Popen(["zstd", "-dcq", "--", str(path)], stdin=subprocess.DEVNULL,
                                    stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
        except OSError as e:  # not installed, not executable, missing interpreter
            raise DecoderUnavailable(f"zstd: {e}") from e
        try:
            yield proc.stdout
            proc.stdout.close()
            if (code := proc.wait()) in _NOT_RUN or code < 0:
                # A signal (OOM kill, shutdown, a timeout wrapper) says nothing about the file: read it again later.
                raise (DecoderKilled if code < 0 else DecoderUnavailable)(f"zstd exited {code}")
            if code != 0:
                raise OSError(f"zstd exited {code}")
        finally:
            if proc.poll() is None:
                proc.kill()
            proc.wait()
            proc.stdout.close()


class CodexReader:
    def locate(self, meta, session, *, subagents=False):
        cwd = meta.get("cwd")
        if not isinstance(session, str) or not re.fullmatch(r"[0-9a-fA-F-]{36}", session) or not isinstance(cwd, str):
            return None
        home = Path(meta.get("transcript_home") or os.environ.get("CODEX_HOME") or Path.home() / ".codex")
        home = Path(cwd) / home
        patterns = [f"rollout-*-{session}.jsonl{ext}" for ext in ("", ".zst")]
        started = meta.get("started")
        folders = []
        try:
            if type(started) in (int, float):
                start = datetime.fromtimestamp(started)
                folders = [(home / "sessions" / (start + timedelta(days=offset)).strftime("%Y/%m/%d"), "")
                           for offset in (0, -1, 1)]
            # A resumed session appends to the rollout of the day it began. A .jsonl anywhere in the search wins
            # over a .jsonl.zst, so a missing decoder or a broken archive never hides a readable rollout.
            for pattern in patterns:
                for folder, prefix in [*folders, (home / "sessions", "*/*/*/"), (home / "archived_sessions", "")]:
                    if path := next(folder.glob(prefix + pattern), None):
                        return path
            return None
        except (OSError, ValueError, OverflowError):
            return None

    def read(self, path, start, end, *, on_call=None, on_tool=None, on_text=None, subagents=False):
        """Codex's cumulative input includes cached input. Take deltas to ignore repeated snapshots."""
        previous = (0, 0, 0, 0)  # input, cached input, cache write, output
        readable = False
        response_at = None
        calls = []
        if on_text and path.is_symlink():
            return None
        held = None
        if path.suffix == ".zst":
            # A corrupt or truncated .zst only fails once the stream ends. Hold the callbacks until it decoded fully,
            # so callers never record a partial total for a session read() calls unreadable.
            held = []
            on_call, on_tool, on_text = (fn and (lambda *a, fn=fn: held.append((fn, a)))
                                         for fn in (on_call, on_tool, on_text))
        try:
            with _lines(path) as f:
                for line in f:
                    row = _json(line)
                    at = timestamp(row.get("timestamp"))
                    if at is None or (end is not None and at > end):
                        continue
                    payload = _object(row.get("payload"))
                    kind = payload.get("type")
                    if row.get("type") == "session_meta":
                        readable = True
                    elif row.get("type") == "event_msg" and kind == "token_count":
                        usage = _object(_object(payload.get("info")).get("total_token_usage"))
                        counts = tuple(usage.get(k) for k in ("input_tokens", "output_tokens"))
                        if not usage or any(type(n) is not int or n < 0 for n in counts):
                            continue
                        readable = True
                        counts = (counts[0], _int(usage, "cached_input_tokens"),
                                  _int(usage, "cache_write_input_tokens"), counts[1])
                        delta = tuple(max(0, n - old) for n, old in zip(counts, previous))
                        previous = tuple(map(max, zip(counts, previous)))
                        if delta[0] or delta[3]:
                            # The snapshot often follows tool execution. Attribute the request at its response,
                            # before a review-start tool call can advance the ticket boundary.
                            used_at = at if response_at is None else response_at
                            if used_at >= start:
                                cache_read = min(delta[1], delta[0])
                                cache_write = min(delta[2], delta[0] - cache_read)
                                call = (delta[0] - cache_read - cache_write, cache_read, cache_write, delta[3])
                                calls.append(call)
                                if on_call:
                                    on_call(used_at, call)
                            response_at = None
                    elif row.get("type") == "response_item" and isinstance(kind, str):
                        is_tool = kind in TOOL_ITEMS
                        if response_at is None and (is_tool or kind == "reasoning" or payload.get("role") == "assistant"):
                            response_at = at
                        if is_tool and at >= start:
                            readable = True
                            if on_tool:
                                name = payload.get("name")
                                args = payload.get("arguments", payload.get("input"))
                                if (isinstance(args, str) and isinstance(name, str)
                                        and name.lower().rsplit(".", 1)[-1] in SHELL_TOOLS):
                                    args = _json(args)
                                on_tool(payload.get("call_id") or payload.get("id"), name, args)
                        elif (on_text and kind == "message" and payload.get("role") == "assistant" and at >= start
                              # progress notes are phase "commentary"; sessions older than the field have none
                              and payload.get("phase") in (None, "final_answer")
                              and isinstance(content := payload.get("content"), list)):
                            text = "\n".join(block["text"] for block in content if isinstance(block, dict)
                                             and block.get("type") == "output_text" and isinstance(block.get("text"), str))
                            if text:
                                on_text(at, text)
        except DecoderUnavailable:
            raise  # the caller retries later (metrics_usage.collect); runner's callers treat it as any OSError
        except (OSError, EOFError, _ZstdError):
            return None
        for fn, args in held or ():
            fn(*args)
        return _total(calls) if readable else None


READER = CodexReader()
