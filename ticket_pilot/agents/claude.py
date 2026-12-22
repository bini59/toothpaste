"""Claude Code sessions: <config dir>/projects/<cwd folder>/<session>.jsonl (+ <session>/subagents/)."""
from __future__ import annotations

import os
import re
from datetime import datetime
from pathlib import Path

from ..chat_usage import _counts, _json, _object, _total
from .base import clean_model, pick_frequent

_SESSION_ID_RE = re.compile(r"[A-Za-z0-9-]+")


def stream_session_id(log: Path, *, exclude: str | None = None) -> str | None:
    """Extract the session_id emitted by `claude -p --output-format stream-json|json`.

    Used when `--fork-session` creates a new session ID instead of reusing the resumed parent ID.
    Never returns `exclude` (the parent session ID).
    """
    try:
        with log.open("rb") as fh:
            for line in fh:
                row = _json(line)
                sid = row.get("session_id")
                if isinstance(sid, str) and _SESSION_ID_RE.fullmatch(sid) and sid != exclude:
                    return sid
    except OSError:
        return None
    return None


class ClaudeReader:
    def locate(self, meta, session, *, subagents=False):
        cwd = meta.get("cwd")
        if not isinstance(session, str) or not re.fullmatch(r"[A-Za-z0-9-]+", session) or not isinstance(cwd, str):
            return None
        cwd_path = Path(cwd).resolve()
        config_dir = meta.get("transcript_home") or os.environ.get("CLAUDE_CONFIG_DIR") or Path.home() / ".claude"
        projects = cwd_path / Path(config_dir) / "projects"
        path = projects / re.sub(r"[^A-Za-z0-9]", "-", str(cwd_path)) / f"{session}.jsonl"
        try:
            if path.is_file():
                return path
            # Claude can shorten the folder name or retain only the subagent files.
            candidates = set(projects.glob(f"*/{session}.jsonl"))
            if subagents:
                candidates.update(p.parent.with_suffix(".jsonl") for p in projects.glob(f"*/{session}/subagents"))
        except OSError:
            return None
        return candidates.pop() if len(candidates) == 1 else None

    def read(self, path, start, end, *, on_call=None, on_tool=None, on_text=None,
             on_subagent_call=None, on_subagent_tool=None, on_model=None, subagents=False):
        """Sum each API message once, optionally including retained subagent transcripts."""
        projects = path.parent.parent
        calls = {}
        tooled = False
        model_counts: dict[str, int] = {}
        model_seen: set[str] = set()
        fallback_model_counts: dict[str, int] = {}
        try:
            paths = [(path, False)]
            if subagents:
                paths.extend((sub, True) for sub in sorted(path.with_suffix("").glob("subagents/**/agent-*.jsonl")))
        except OSError:
            return None
        for source, from_subagent in paths:
            try:
                if on_text and (source.is_symlink() or source.resolve().parent.parent != projects.resolve()
                                or not source.is_file()):
                    continue
                with source.open("rb") as f:
                    for line in f:
                        row = _json(line)
                        if row.get("type") != "assistant" or (row.get("isSidechain") and not subagents):
                            continue
                        try:
                            ts = datetime.fromisoformat(row["timestamp"].replace("Z", "+00:00")).timestamp()
                        except (KeyError, AttributeError, ValueError, OverflowError, OSError):
                            continue
                        if ts < start or (end is not None and ts > end):
                            continue
                        is_sub = from_subagent or bool(row.get("isSidechain"))
                        message = _object(row.get("message"))
                        counts = _counts(_object(message.get("usage")))
                        ident = message.get("id") or row.get("requestId") or row.get("uuid")
                        if not is_sub and on_model is not None:
                            if msg_model := clean_model(message.get("model")):
                                if isinstance(ident, str) and any(counts):
                                    if ident not in model_seen:
                                        model_seen.add(ident)
                                        model_counts[msg_model] = model_counts.get(msg_model, 0) + 1
                                else:
                                    fallback_model_counts[msg_model] = fallback_model_counts.get(msg_model, 0) + 1
                        if isinstance(ident, str) and any(counts):
                            # Streaming blocks and forked history can repeat an API message.
                            first, previous, prev_sub = calls.get(ident, (ts, counts, is_sub))
                            calls[ident] = (min(first, ts), tuple(map(max, zip(previous, counts))), prev_sub and is_sub)
                        content = message.get("content")
                        if on_text and isinstance(content, list):
                            text = "\n".join(block["text"] for block in content if isinstance(block, dict)
                                             and block.get("type") == "text" and isinstance(block.get("text"), str))
                            if text:
                                on_text(ts, text)
                        if (on_tool or (is_sub and on_subagent_tool)) and isinstance(content, list):
                            for block in content:
                                if isinstance(block, dict) and block.get("type") in ("tool_use", "server_tool_use",
                                                                                     "mcp_tool_use"):
                                    tooled = tooled or isinstance(block.get("id"), str)
                                    if on_tool:
                                        on_tool(block.get("id"), block.get("name"), block.get("input"))
                                    if is_sub and on_subagent_tool:
                                        on_subagent_tool(block.get("id"), block.get("name"), block.get("input"))
            except OSError:
                continue
        if on_call or on_subagent_call:
            for ts, counts, is_sub in calls.values():
                if on_call:
                    on_call(ts, counts)
                if is_sub and on_subagent_call:
                    on_subagent_call(ts, counts)
        if on_model is not None:
            chosen_model = pick_frequent(model_counts) or pick_frequent(fallback_model_counts)
            if chosen_model is not None:
                on_model(chosen_model, None)
        # A window with tool calls but no counted request is still readable (metrics count its tools).
        return _total(counts for _, counts, _ in calls.values()) if calls or tooled else None


READER = ClaudeReader()
