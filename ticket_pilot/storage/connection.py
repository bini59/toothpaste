"""SQLite connection ownership and initialization order."""

import os
import re
import sqlite3
import threading
import time
from collections.abc import Callable
from pathlib import Path

from .schema import SCHEMA

# Only the main thread reuses a connection. Each request thread owns and closes each connection it opens.
# Key by PID so a forked child opens its own connection without using or explicitly closing the inherited
# handle. Fork callers must leave inherited handles alone and use open_db() again (or exec a new process).
_main_connections: dict[int, sqlite3.Connection] = {}
_SCHEMA_OBJECTS = frozenset(re.findall(r"CREATE\s+(?:TABLE|INDEX)\s+IF\s+NOT\s+EXISTS\s+(\w+)", SCHEMA, re.I))


def open_db(path: Path, migrate_schema: Callable[[sqlite3.Connection], None],
            migrate_settings: Callable[[sqlite3.Connection], None]) -> sqlite3.Connection:
    pid = os.getpid()
    main = threading.current_thread() is threading.main_thread()
    if main and pid in _main_connections:
        return _main_connections[pid]

    path.parent.mkdir(parents=True, exist_ok=True)
    con = sqlite3.connect(path, timeout=30)
    try:
        con.row_factory = sqlite3.Row
        # Writers must be on the same kernel (TP-8). WAL lets dashboard reads and SSE polling run
        # concurrently with background writers; VACUUM INTO and sqlite3.Connection.backup() still
        # produce single-file snapshots.
        con.execute("PRAGMA busy_timeout=30000")
        for attempt in range(20):
            if (con.execute("PRAGMA journal_mode").fetchone() or ("",))[0].lower() == "wal":
                break
            try:
                con.execute("PRAGMA journal_mode=WAL")
                break
            except sqlite3.OperationalError:
                if attempt == 19:
                    raise
                # Concurrent open_db() on a legacy DELETE DB hits SQLITE_BUSY on SHARED->EXCLUSIVE upgrade.
                time.sleep(0.05)
        existing = {row[0] for row in con.execute("SELECT name FROM sqlite_master WHERE type IN ('table', 'index')")}
        if not _SCHEMA_OBJECTS <= existing:
            con.executescript("BEGIN IMMEDIATE;\n" + SCHEMA + "\nCOMMIT;")
        migrate_schema(con)
        con.execute("PRAGMA foreign_keys=ON")
        migrate_settings(con)
    except BaseException:
        con.close()
        raise

    if main:
        _main_connections[pid] = con
    return con


def close_db(con: sqlite3.Connection) -> None:
    """Close a connection and discard it if it is the process's cached connection."""
    con.close()
    pid = os.getpid()
    if _main_connections.get(pid) is con:
        del _main_connections[pid]
