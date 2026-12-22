"""Antigravity CLI (agy) sessions: ~/.gemini/antigravity-cli/brain/<session>/.system_generated/logs/transcript.jsonl."""
from __future__ import annotations

import json
from pathlib import Path

from ..antigravity import CONVERSATION
from ..chat_usage import _json, _total
from .base import clean_effort, clean_model, pick_frequent, timestamp

SUBAGENT_MARKER = "Created the following subagent:"
TRANSCRIPT_TAIL = Path(".system_generated") / "logs" / "transcript.jsonl"


def _int(row: dict, key: str) -> int:
    n = row.get(key, 0)
    return n if type(n) is int and n >= 0 else 0


def _subagent_id(content) -> str | None:
    if not isinstance(content, str):
        return None
    pos = content.find(SUBAGENT_MARKER)
    if pos < 0:
        return None
    rest = content[pos + len(SUBAGENT_MARKER):].lstrip()
    if not rest.startswith("{"):
        return None
    try:
        data, _ = json.JSONDecoder().raw_decode(rest)
    except ValueError:
        return None
    sid = data.get("conversationId") if isinstance(data, dict) else None
    return sid if isinstance(sid, str) and CONVERSATION.fullmatch(sid) else None


def _session_id(path: Path) -> str:
    # <brain>/<session>/.system_generated/logs/transcript.jsonl -> <session>
    return path.parents[2].name if len(path.parents) > 2 else path.stem


class AgyReader:
    def locate(self, meta, session, *, subagents=False):
        if not isinstance(session, str) or not CONVERSATION.fullmatch(session):
            return None
        meta = meta if isinstance(meta, dict) else {}
        home = meta.get("transcript_home")
        if isinstance(home, str) and home:
            base = Path(home)
            cwd = meta.get("cwd")
            if not base.is_absolute() and isinstance(cwd, str) and cwd:
                base = Path(cwd) / base
        else:
            base = Path.home() / ".gemini" / "antigravity-cli"
        path = base / "brain" / session / TRANSCRIPT_TAIL
        try:
            return path if path.is_file() else None
        except (OSError, ValueError):
            return None

    def read(self, path, start, end, *, on_call=None, on_tool=None, on_text=None,
             on_subagent_call=None, on_subagent_tool=None, on_model=None, subagents=False):
        """Read PLANNER_RESPONSE calls/tools/text in [start, end], optionally recursing into subagents."""
        brain = path.parents[3] if len(path.parents) > 3 else None
        try:
            brain_root = brain.resolve() if brain is not None else None
        except OSError:
            brain_root = None
        calls = []
        tooled = False
        visited: set[Path] = set()
        model_counts: dict[str, int] = {}
        effort_counts: dict[str, int] = {}

        def visit(source: Path, *, is_subagent: bool) -> None:
            nonlocal tooled
            try:
                resolved = source.resolve()
                if resolved in visited:
                    return
                if on_text and (source.is_symlink() or not source.is_file()
                                or (brain_root is not None and not resolved.is_relative_to(brain_root))):
                    return
                visited.add(resolved)
                with source.open("rb") as f:
                    sid = _session_id(source)
                    for line_no, line in enumerate(f):
                        row = _json(line)
                        at = timestamp(row.get("created_at"))
                        if at is None or at < start or (end is not None and at > end):
                            continue
                        kind = row.get("type")
                        if kind == "PLANNER_RESPONSE":
                            if not is_subagent and on_model is not None:
                                if row_model := clean_model(row.get("model")):
                                    model_counts[row_model] = model_counts.get(row_model, 0) + 1
                                if row_effort := (clean_effort(row.get("effort"))
                                                  or clean_effort(row.get("reasoning_effort"))):
                                    effort_counts[row_effort] = effort_counts.get(row_effort, 0) + 1
                            counts = (_int(row, "input_tokens"), _int(row, "cache_read_tokens"),
                                      0, _int(row, "output_tokens"))
                            if any(counts):
                                calls.append(counts)
                                if on_call:
                                    on_call(at, counts)
                                if is_subagent and on_subagent_call:
                                    on_subagent_call(at, counts)
                            if on_text and isinstance(content := row.get("content"), str) and content.strip():
                                on_text(at, content)
                            tool_calls = row.get("tool_calls")
                            if isinstance(tool_calls, list):
                                step = row.get("step_index") if type(row.get("step_index")) is int else line_no
                                for idx, tool in enumerate(tool_calls):
                                    if isinstance(tool, dict):
                                        tooled = True
                                        tool_id = f"{sid}:{step}:{idx}"
                                        if on_tool:
                                            on_tool(tool_id, tool.get("name"), tool.get("args"))
                                        if is_subagent and on_subagent_tool:
                                            on_subagent_tool(tool_id, tool.get("name"), tool.get("args"))
                        elif subagents and kind == "GENERIC" and brain is not None:
                            if sub_sid := _subagent_id(row.get("content")):
                                visit(brain / sub_sid / TRANSCRIPT_TAIL, is_subagent=True)
            except OSError:
                return

        visit(path, is_subagent=False)
        if on_model is not None:
            chosen_model = pick_frequent(model_counts)
            chosen_effort = pick_frequent(effort_counts)
            if chosen_model is not None or chosen_effort is not None:
                on_model(chosen_model, chosen_effort)
        return _total(calls) if calls or tooled else None


READER = AgyReader()
