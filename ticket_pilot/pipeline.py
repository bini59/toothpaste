"""Shared ticket stages and pipeline entry points."""
from __future__ import annotations

import os
from collections.abc import Sequence

from . import contracts
from . import metrics_usage as MU  # noqa: F401
from . import notifications as N
from . import pr_tracking, review, stall, wake
from . import runner as R
from .dispatch import chosen_repo, dispatch, resume_staging_error  # noqa: F401
from .domain import (
    DROPPABLE_STAGES,
    RunOrigin,
    RunState,
    Stage,
    slug,  # noqa: F401
)
from .pr_tracking import VIOLATION, latest_run, repo_paths, run_pr  # noqa: F401
from .review import escalate_rework, max_rework_rounds, resolve_conflict, review_overridden, review_queue, rework, unblock  # noqa: F401
from .runner import repo_extra  # noqa: F401
from .staging import (  # noqa: F401
    ACTIVE_DEPLOY,
    _record_configuration_error,
    active_deploy,
    active_release_pr_urls,
    compute_stage,
    configuration_error,
    deps_status,
    record_configuration_errors,
    restage,
    unmet_deps,
)
from .storage.db import db, dispatch_lock, repos_for_project
from .storage.queries import find_ticket
from .storage.records import event, meta_get, meta_set, now, preserve_pending_reply
from .ticket_sync import ISSUE_LABEL, field, issue_ref, issue_repos, sync  # noqa: F401
from .worktrees import insert_run, prepare_worktree  # noqa: F401

STAGE_ORDER: tuple[Stage, ...] = tuple(Stage)


# ---------------------------------------------------------------- helpers


def adopt(ticket_ref: str, worktree_ref: str, repo_name: str | None = None):
    con = db()
    with dispatch_lock(con):
        t = find_ticket(con, ticket_ref)
        ref = os.path.realpath(worktree_ref) if os.path.exists(worktree_ref) else worktree_ref
        wt = next((w for w in R.worktrees(repo_paths(con)) if w["path"] == ref or w["displayName"] == worktree_ref), None)
        if not wt:
            raise SystemExit(f"worktree not found: {worktree_ref}")
        r = con.execute("SELECT * FROM repos WHERE name=?", (repo_name or wt["repo"],)).fetchone()
        if not r:
            raise SystemExit("worktree repo is not in the repo settings (tp config get repo)")
        run_id = insert_run(con, t, dict(r) | {"repo": r["name"]}, wt, None, RunOrigin.ADOPT)
        con.execute("DELETE FROM meta WHERE k=?", (f"dispatch_pending:{wt['path']}",))
        event(con, "adopt", f"{t['key']}: adopted worktree {wt.get('displayName')}", t["gid"],
              run_id=run_id, data={"repo": r["name"], "worktree": wt.get("displayName")})
        restage(con)
        con.commit()
    print(f"adopted {t['key']} -> {r['name']}/{wt.get('displayName')}")


# ---------------------------------------------------------------- scan and review entry points
# Supply the shared stage update so tracking and review can persist atomically without importing pipeline.

def scan(log=print, *, ticket_gids=None, run_ids=None, ticket_keys=None) -> dict:
    if ticket_gids or run_ids or ticket_keys:
        return pr_tracking.scan(
            log=log, restage=restage,
            ticket_gids=ticket_gids, run_ids=run_ids, ticket_keys=ticket_keys,
        )
    return pr_tracking.scan(log=log, restage=restage)


def ws_set(status: str, comment: str, path: str = ".") -> None:
    pr_tracking.ws_set(status, comment, path, restage=restage)


def review_save(pr_url: str, sha: str, verdict: str, file: str, summary: str, post: bool = True, shots: Sequence[str] = (),
                findings_file: str | None = None, *, manual=False):
    return review.review_save(pr_url, sha, verdict, file, summary, post, shots, findings_file, manual=manual,
                              restage=restage)


# ---------------------------------------------------------------- triage (multi-repo projects)

def triage_list(mark=True) -> list[dict]:
    con = db()
    tried = set(meta_get(con, "triage_attempted", []))
    rows = con.execute("SELECT * FROM tickets WHERE stage=?", (Stage.NEEDS_REPO,)).fetchall()
    out = []
    for t in rows:
        if t["gid"] in tried:
            continue
        out.append({"ticket": t["key"], "title": t["name"], "project": t["project_name"], "parent": t["parent_name"],
                    "notes": (t["notes"] or "")[:2000], "url": t["url"],
                    "candidates": [{"repo": r["repo"], "role": r["role"], "description": r["description"]}
                                   for r in repos_for_project(con, t["project_gid"])]})
        tried.add(t["gid"])
    if mark:
        meta_set(con, "triage_attempted", sorted(tried))
        con.commit()
    return out


def assign(ticket_ref: str, repo: str | None):
    con = db()
    with con:
        if not con.in_transaction:
            con.execute("BEGIN IMMEDIATE")
        t = find_ticket(con, ticket_ref)
        if repo and not con.execute("SELECT 1 FROM repos WHERE name=?", (repo,)).fetchone():
            raise SystemExit(f"unknown repo {repo}")
        if t["stage"] == Stage.NEEDS_STAGING:
            _record_configuration_error(con, t)
        con.execute("UPDATE tickets SET repo_override=? WHERE gid=?", (repo, t["gid"]))
        event(con, "assign", f"{t['key']} -> {repo}", t["gid"])
        restage(con)
    wake.notify(("dispatch",), reason="pipeline:assign", con=con)


def set_skip(ticket_ref: str, skip: bool):
    con = db()
    t = find_ticket(con, ticket_ref)
    con.execute("UPDATE tickets SET skip=? WHERE gid=?", (1 if skip else 0, t["gid"]))
    event(con, "skip", f"{t['key']}: {'skipped' if skip else 'unskipped'}", t["gid"])
    restage(con)
    con.commit()
    wake.notify(("cleanup",) if skip else ("dispatch",), reason="pipeline:skip" if skip else "pipeline:unskip", con=con)


def request_reply(ticket_ref: str, text: str, *, db=lambda: db()):
    """Allow the project detail handler to validate and write on the same connection."""
    con = db()
    with con:
        if not con.in_transaction:
            con.execute("BEGIN IMMEDIATE")
        t = find_ticket(con, ticket_ref)
        if t["stage"] != Stage.BLOCKED:
            raise SystemExit(f"{t['key']} is not blocked")
        answer = text.strip() or None
        if answer == t["reply"]:
            return
        block_id = N.preserve_block(con, latest_run(con, t["gid"]))
        preserve_pending_reply(con, t, block_id)
        con.execute("UPDATE tickets SET reply=? WHERE gid=?", (answer, t["gid"]))
        if answer:
            N.read_blocked(con, t["gid"])
        event(con, "reply", f"{t['key']}: BLOCKED {'answered' if answer else 'answer cleared'}", t["gid"],
              detail=answer, block_id=block_id)


# stages with a live, unmerged run that the owner can throw away from the dashboard
DROPPABLE = DROPPABLE_STAGES


def drop(ticket_ref: str):
    """Give up on a ticket mid-flight: stop its agent, abandon its run (frees the slot, leaves the review queue)
    and skip it. The worktree, branch and any open PR stay; Asana is untouched."""
    con = db()
    t = find_ticket(con, ticket_ref)
    if t["stage"] not in DROPPABLE:
        raise SystemExit(f"{t['key']} cannot be dropped at stage {t['stage']}")
    r = latest_run(con, t["gid"])
    contracts.check_drop_pre(t["stage"], r)
    # best effort: the run is abandoned either way, a still-running agent just finishes into the void
    if R.is_handle(r["terminal"]):
        R.stop(r["terminal"])
    block_id = N.preserve_block(con, r)
    preserve_pending_reply(con, t, block_id)
    con.execute("UPDATE runs SET state=?, updated_at=? WHERE id=?", (RunState.ABANDONED, now(), r["id"]))
    stall.clear_state(con, r["id"])
    updated_run = con.execute("SELECT state FROM runs WHERE id=?", (r["id"],)).fetchone()
    contracts.ensure(
        bool(updated_run and updated_run["state"] == RunState.ABANDONED),
        "drop.post",
        "dropped run must be marked abandoned",
        run_id=r["id"],
    )
    con.execute("UPDATE tickets SET skip=1, reply=NULL, approve_requested_at=NULL WHERE gid=?", (t["gid"],))
    N.read_blocked(con, t["gid"])
    event(con, "abandoned", f"{t['key']}: the owner dropped the {t['stage']} run ({r['worktree_name']})", t["gid"],
          block_id=block_id, run_id=r["id"], data={"reason": "owner_drop", "repo": r["repo"], "stage": t["stage"]})
    restage(con)
    con.commit()
    wake.notify(("dispatch", "cleanup"), reason="pipeline:drop", con=con)
