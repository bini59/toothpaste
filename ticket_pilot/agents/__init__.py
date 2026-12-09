"""Per-tool readers of agent session transcripts (tokens, tool calls, assistant text).

A reader finds the tool's own session file for a launched execution (locate) and reads one time window of it
(read). Callers get a reader with reader(tool); tools without one (opencode, ...) return None, so callers
keep their no-transcript behavior. Add a tool by writing a module with a SessionReader and registering it below.
"""
from __future__ import annotations

from . import agy, claude, codex
from .base import SHELL_TOOLS, SessionReader, Usage, timestamp

__all__ = [
    "SHELL_TOOLS",
    "SessionReader",
    "Usage",
    "agy",
    "claude",
    "codex",
    "reader",
    "timestamp",
]


def reader(tool) -> SessionReader | None:
    return {"agy": agy.READER, "claude": claude.READER, "codex": codex.READER}.get(tool) if isinstance(tool, str) else None
