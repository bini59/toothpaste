"""Pure SQLite lookup queries shared across pipeline modules."""
from __future__ import annotations

import sqlite3
from typing import cast

from ..domain import parse_notion_milestone_key, parse_notion_page_id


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


def find_ticket_row(con: sqlite3.Connection, ref: str) -> sqlite3.Row | None:
    """Look up a ticket by gid, current key, persisted Notion key alias, legacy NT-<uuid>, or NT-<uuid>-<repo>."""
    r = cast(
        sqlite3.Row | None,
        con.execute("SELECT * FROM tickets WHERE gid=? OR lower(key)=lower(?)", (ref, ref)).fetchone(),
    )
    if r is not None:
        return r
    r = cast(
        sqlite3.Row | None,
        con.execute(
            "SELECT t.* FROM notion_ticket_keys k JOIN tickets t ON t.gid=k.gid WHERE lower(k.key)=lower(?)",
            (ref,),
        ).fetchone(),
    )
    if r is not None:
        return r
    if page_id := parse_notion_page_id(ref):
        r = cast(
            sqlite3.Row | None,
            con.execute("SELECT * FROM tickets WHERE gid=?", (f"notion:{page_id}",)).fetchone(),
        )
        if r is not None:
            return r
    if ms := parse_notion_milestone_key(ref):
        return cast(
            sqlite3.Row | None,
            con.execute("SELECT * FROM tickets WHERE gid=?", (f"ms:notion:{ms[0]}:{ms[1]}",)).fetchone(),
        )
    return None


def find_ticket(con: sqlite3.Connection, ref: str) -> sqlite3.Row:
    r = find_ticket_row(con, ref)
    if not r:
        raise SystemExit(f"ticket not found: {ref}")
    return r
