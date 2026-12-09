"""Database entry point, schema/settings migration hooks, dispatch lock, and project map table sync."""
from __future__ import annotations

import fcntl
import os
import sqlite3
from collections.abc import Generator
from contextlib import contextmanager
from pathlib import Path
from typing import Any, cast

from .. import runtime
from . import config_io, connection, migrations, settings_backup


def db() -> sqlite3.Connection:
    """Open the configured DB with ticket-pilot's settings migration hooks."""
    return connection.open_db(runtime.DB_PATH, _migrate, _migrate_settings)


def _migrate(con: sqlite3.Connection) -> None:
    migrations.migrate_schema(con, _refresh_migrated_map)  # pyright: ignore[reportUnknownMemberType]


def _refresh_migrated_map(con: sqlite3.Connection) -> None:
    stored = config_io.read_config(con)
    if stored:
        load_map(con, cast(dict[str, Any], config_io.effective_config(stored)["project_map"]))


def _migrate_settings(con: sqlite3.Connection) -> None:
    migrations.migrate_settings(  # pyright: ignore[reportUnknownMemberType]
        con, runtime.CONFIG, write_config=config_io.write_config,
        backup_config=_backup_legacy_config, clear_cache=config_io.config_cache_clear,
    )


def _backup_legacy_config(con: sqlite3.Connection) -> None:
    settings_backup.write_backup(config_io.effective_config(config_io.read_config(con)),
                                 settings_backup.backup_dir(runtime.DB_PATH))


@contextmanager
def dispatch_lock(con: sqlite3.Connection) -> Generator[None, None, None]:
    """Serialize dispatch and cleanup of failed starts without blocking ticket sync."""
    db_path = con.execute("PRAGMA database_list").fetchone()[2]
    if not db_path:
        yield
        return
    with Path(db_path + ".dispatch.lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        yield


def load_map(con: sqlite3.Connection, m: dict[str, Any] | None = None) -> None:
    """Copy the repo map into the repos / project_map tables (derived copies the queries join on)."""
    if m is None:
        m = cast(dict[str, Any], config_io.effective_config(config_io.read_config(con))["project_map"])
    con.execute("DELETE FROM repos")
    for name, r in cast(dict[str, dict[str, Any]], m["repos"]).items():
        con.execute(
            "INSERT INTO repos(name,path,github,description) VALUES(?,?,?,?)",
            (name, os.path.expanduser(r["path"]), r.get("github"), r.get("description")),
        )
    con.execute("DELETE FROM project_map")
    for p in cast(list[dict[str, Any]], m["projects"]):
        rows = cast(list[dict[str, Any]], p.get("repos") or [{"repo": None, "role": None}])
        for rr in rows:
            con.execute(
                "INSERT OR REPLACE INTO project_map(project_gid,project_name,repo,role,is_default,confidence,note,"
                "project_id) VALUES(?,?,?,?,?,?,?,?)",
                (f"notion:{p['id']}" if p.get("source") == "notion" else p.get("asana_gid"),
                 p["name"], rr.get("repo"), rr.get("role"), 1 if rr.get("default") else 0,
                 p.get("confidence"), p.get("note"), p["id"]),
            )
    # completed tickets are not re-synced; keep their project names in line with the map too
    con.execute("UPDATE tickets SET project_name=(SELECT project_name FROM project_map pm WHERE pm.project_gid=tickets.project_gid LIMIT 1) "
                "WHERE project_gid IN (SELECT project_gid FROM project_map)")


def repos_for_project(con: sqlite3.Connection, project_gid: str | None) -> list[dict[str, Any]]:
    if not project_gid:
        return []
    return [dict(r) for r in con.execute(
        "SELECT pm.*, r.path, r.github, r.description FROM project_map pm "
        "JOIN repos r ON r.name = pm.repo WHERE pm.project_gid=? ORDER BY pm.is_default DESC", (project_gid,))]
