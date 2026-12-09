"""Pure SQLite lookup queries shared across pipeline modules."""
from __future__ import annotations

import sqlite3
from typing import cast


def latest_run(con: sqlite3.Connection, gid: str) -> sqlite3.Row | None:
    return cast(
        sqlite3.Row | None,
        con.execute("SELECT * FROM runs WHERE ticket_gid=? ORDER BY id DESC LIMIT 1", (gid,)).fetchone(),
    )


def run_pr(con: sqlite3.Connection, run_id: int) -> sqlite3.Row | None:
    return cast(
        sqlite3.Row | None,
        con.execute("SELECT * FROM prs WHERE run_id=? ORDER BY number DESC LIMIT 1", (run_id,)).fetchone(),
    )


def repo_paths(con: sqlite3.Connection) -> list[tuple[str, str]]:
    return [(str(r["name"]), str(r["path"])) for r in con.execute("SELECT name, path FROM repos")]


def find_ticket(con: sqlite3.Connection, ref: str) -> sqlite3.Row:
    r = cast(
        sqlite3.Row | None,
        con.execute("SELECT * FROM tickets WHERE gid=? OR lower(key)=lower(?)", (ref, ref)).fetchone(),
    )
    if not r:
        raise SystemExit(f"ticket not found: {ref}")
    return r
