"""Shared session-reader protocol, timestamp parser, and tool constants."""
from __future__ import annotations

from collections.abc import Callable
from datetime import datetime, timezone
from pathlib import Path
from typing import Any, Protocol

# (input, cache_read, cache_creation, output, context of the last call); all None when no call was counted
Usage = tuple[Any, ...]
SHELL_TOOLS: set[str] = {"bash", "exec_command", "run_command", "shell", "terminal"}


def timestamp(value: object) -> float | None:
    if not isinstance(value, str):
        return None
    try:
        stamp = datetime.fromisoformat(value.replace("Z", "+00:00"))
        return (stamp if stamp.tzinfo else stamp.replace(tzinfo=timezone.utc)).timestamp()
    except (ValueError, OverflowError, OSError):
        return None


class SessionReader(Protocol):
    def locate(self, meta: dict[str, Any], session: str | None, *, subagents: bool = False) -> Path | None:
        """The session file of an execution, from its runner metadata (<log>.json) and session id."""

    def read(
        self,
        path: Path,
        start: float,
        end: float | None,
        *,
        on_call: Callable[[float, tuple[Any, ...]], None] | None = None,
        on_tool: Callable[[object, object, object], None] | None = None,
        on_text: Callable[[float, str], None] | None = None,
        on_subagent_call: Callable[[float, tuple[Any, ...]], None] | None = None,
        on_subagent_tool: Callable[[object, object, object], None] | None = None,
        subagents: bool = False,
    ) -> Usage | None:
        """Read the window [start, end]. on_call gets (time, (input, cache_read, cache_creation, output)) once per
        API request, on_tool (id, name, input) per tool call, on_text (time, text) per assistant message.
        When subagents=True, subagent requests and tool calls are included in on_call/on_tool and also reported to
        on_subagent_call/on_subagent_tool so callers can separate parent and subagent usage.
        Returns the window's Usage, or None when the file has nothing readable."""
