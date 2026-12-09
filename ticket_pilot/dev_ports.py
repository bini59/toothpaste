"""Worktree dev-server process/port registry helpers."""
from __future__ import annotations

import os
import sqlite3
from collections.abc import Mapping
from pathlib import Path
from typing import Any, cast

from .proc import run
from .runner import _alive  # pyright: ignore[reportPrivateUsage]
from .storage.records import meta_get  # pyright: ignore[reportUnknownVariableType]

KEY = "worktree_dev_servers"


def in_session(pid: int, session: int | None) -> bool:
    try:
        return session is not None and os.getsid(pid) == session
    except (PermissionError, ProcessLookupError):
        return False


def managed_pid(rec: Mapping[str, Any] | None) -> int | None:
    """A stale PID may now belong to someone else. Our session leader carries its unique log path as sh's $0."""
    if not rec:
        return None
    pid = int(rec["pid"])
    log = str(rec["log"])
    if _alive(pid) and in_session(pid, pid):
        args = run(["ps", "-ww", "-p", str(pid), "-o", "args="], check=False).stdout.rstrip("\n")
        if args.endswith(" " + log):
            return pid
    # A child can outlive the leader or run in a new process group. Check its session and the unique log.
    if not Path(log).is_file():
        return None
    if Path("/proc/self/fd").is_dir():
        for proc in Path("/proc").glob("[0-9]*"):
            if in_session(int(proc.name), pid):
                try:
                    if any(os.path.realpath(fd) == log for fd in (proc / "fd").iterdir()):
                        return pid
                except (FileNotFoundError, PermissionError, ProcessLookupError):
                    continue
    else:
        holders = run(["lsof", "-t", "--", log], check=False, timeout=10).stdout.splitlines()
        if any(p.isdigit() and in_session(int(p), pid) for p in holders):
            return pid
    return None


def record(con: sqlite3.Connection, path: Path | str) -> dict[str, Any] | None:
    data = cast(dict[str, dict[str, Any]], meta_get(con, KEY) or {})
    return data.get(str(Path(path).resolve()))


def reserved_ports(con: sqlite3.Connection) -> dict[int, str]:
    data = cast(dict[str, dict[str, Any]], meta_get(con, KEY) or {})
    return {int(r["port"]): path for path, r in data.items() if managed_pid(r)}
