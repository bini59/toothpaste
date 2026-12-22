"""Worktree preparation (.env copy + setup scripts) and run record insertion."""
from __future__ import annotations

import json
import sqlite3
from collections.abc import Mapping
from pathlib import Path
from typing import Any, cast

from . import contracts
from . import metrics_usage as MU
from . import runner as R
from .domain import RunState, infer_block_reason
from .storage.records import now


def prepare_worktree(repo: str, repo_path: str, wt_path: str) -> tuple[str | None, str]:
    """Automatic worktree prep (repo setting auto_setup, default on): copy the main checkout's .env / .env.* files
    now, and return the setup script for the agent wrapper: the dependency install (pnpm > yarn > npm by lockfile),
    then the repo's own setup script. Second value: a short note for the dispatch event."""
    extra = cast(dict[str, Any], R.repo_extra(repo))  # pyright: ignore[reportUnknownMemberType]
    steps: list[str] = []
    note: list[str] = []
    if extra.get("auto_setup", True) is not False:
        envs = R.copy_env(repo_path, wt_path)  # pyright: ignore[reportUnknownMemberType]
        if envs:
            note.append(f".env {len(envs)}개 복사")
        inst = R.install_cmd(wt_path)  # pyright: ignore[reportUnknownMemberType]
        if inst:
            steps.append(str(inst))
            note.append(str(inst))
    if extra.get("setup"):
        steps.append(str(extra["setup"]))
        note.append("준비 스크립트")
    return ("\n".join(steps) or None), ", ".join(note)


def insert_run(
    con: sqlite3.Connection,
    t: Mapping[str, Any] | sqlite3.Row,
    repo: Mapping[str, Any],
    wt: Mapping[str, Any],
    handle: str | None,
    origin: str,
    raw: Mapping[str, Any] | None = None,
    agent_json: str | None = None,
) -> int:
    ticket_gid = str(t["gid"])
    repo_name = str(repo["repo"])
    origin_str = str(origin)
    contracts.check_insert_run_pre(con, ticket_gid, repo_name, origin_str)
    branch = str(wt.get("branch") or "").replace("refs/heads/", "")
    ts = now()
    comment = wt.get("comment")
    comment_str = str(comment) if comment is not None else None
    reason = infer_block_reason(comment_str)
    cur = con.execute(
        """INSERT INTO runs(ticket_gid,repo,worktree_id,worktree_name,worktree_path,branch,terminal,ws_status,
           ws_comment,block_reason,state,origin,created_at,updated_at,raw_json,agent_json)
           VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)""",
        (
            ticket_gid,
            repo_name,
            wt.get("id"),
            wt.get("displayName") or Path(str(wt.get("path", ""))).name,
            wt.get("path"),
            branch,
            handle,
            wt.get("workspaceStatus"),
            comment_str,
            reason,
            RunState.ACTIVE,
            origin_str,
            ts,
            ts,
            json.dumps(raw or dict(wt))[:20000],
            agent_json,
        ),
    )
    run_id = int(cur.lastrowid or 0)
    contracts.ensure(run_id > 0, "insert_run.post", "inserted run_id must be positive", ticket_gid=ticket_gid)
    MU.register(con, handle, "work", ticket_gid, track_ws_set=True)  # pyright: ignore[reportUnknownMemberType]
    return run_id
