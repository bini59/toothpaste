"""Ticket stage computation, dependency resolution, repo choice, and restaging."""
from __future__ import annotations

from collections.abc import Mapping, Sequence
from datetime import datetime, timezone
import json
import sqlite3
from typing import Any, cast

from . import contracts
from . import milestone_state as M
from . import notion_stages, notion_tickets
from .config_runtime import feature_base, repo_rules
from .domain import (
    ACTIVE_RELEASE_STATUSES,
    BLOCKED_STAGES,
    DONE_STAGES,
    BlockReason,
    PRMergeable,
    PRState,
    ReviewVerdict,
    RunState,
    Stage,
    TicketSource,
    WorkspaceStatus,
    is_milestone_gid,
    review_overridden,
    run_block_reason,
    ticket_source,
)
from .storage.config_io import effective_config, read_config
from .storage.db import repos_for_project
from .storage.queries import latest_run, run_pr
from .storage.records import event, now  # pyright: ignore[reportUnknownVariableType]

ACTIVE_DEPLOY = ACTIVE_RELEASE_STATUSES


def active_release_pr_urls(con: sqlite3.Connection) -> set[str]:
    """PRs whose production verification belongs to a running or queued release."""
    rows = con.execute(
        f"SELECT prs_json FROM releases WHERE status IN ({','.join('?' * len(ACTIVE_DEPLOY))})",
        ACTIVE_DEPLOY,
    )
    return {str(pr["url"]) for row in rows for pr in json.loads(row["prs_json"] or "[]") if pr.get("url")}


def active_deploy(con: sqlite3.Connection, gid: str) -> sqlite3.Row | None:
    """A dashboard deploy or the weekday train that includes this ticket and has not finished yet."""
    return cast(
        sqlite3.Row | None,
        con.execute(
            f"""SELECT * FROM releases WHERE status IN ({','.join('?' * len(ACTIVE_DEPLOY))})
                AND (ticket_gid=? OR prs_json LIKE ?) ORDER BY id DESC LIMIT 1""",
            (*ACTIVE_DEPLOY, gid, f'%"ticket_gid": "{gid}"%'),
        ).fetchone(),
    )


def _active_deploy_pr(con: sqlite3.Connection, pr: Mapping[str, Any] | sqlite3.Row) -> bool:
    if pr["url"] in active_release_pr_urls(con):
        return True
    return bool(
        con.execute(
            f"""SELECT 1 FROM releases WHERE status IN ({','.join('?' * len(ACTIVE_DEPLOY))})
                AND ticket_gid=? AND (prs_json IS NULL OR prs_json='' OR prs_json='[]') LIMIT 1""",
            (*ACTIVE_DEPLOY, pr["ticket_gid"]),
        ).fetchone()
    )


def _merged_pr_stage(pr: Mapping[str, Any] | sqlite3.Row) -> Stage:
    rr = repo_rules(str(pr["repo"]))
    # staging == target (32_Ticket_pilot: approval merges into main) means the merge already is the deploy
    if rr and rr["staging"] and pr["base"] == rr["staging"]["branch"] != rr["target"]:
        return Stage.STAGED  # in staging; prod via the weekday train (train repos) or the 배포 page
    # merged but not verified in production yet (track.py checks the deployed sha); merge != deploy
    return Stage.MERGED


def _open_pr_stage(
    con: sqlite3.Connection,
    t: Mapping[str, Any] | sqlite3.Row,
    r: Mapping[str, Any] | sqlite3.Row,
    pr: Mapping[str, Any] | sqlite3.Row,
) -> Stage:
    reason = run_block_reason(cast(Mapping[str, Any], r))
    if reason == BlockReason.VIOLATION:
        return Stage.BLOCKED  # The owner decides (reply or drop) before anything else, even an approved review
    if pr["mergeable"] == PRMergeable.CONFLICTING:
        if pr["conflict_sha"] and pr["conflict_sha"] == pr["head_sha"]:
            # resolve_conflict() already sent this head back to the agent to merge the base branch in
            if reason is not None:
                return Stage.BLOCKED
            if r["ws_status"] == WorkspaceStatus.IN_PROGRESS:
                return Stage.IN_PROGRESS
        elif r["ws_status"] != WorkspaceStatus.IN_PROGRESS and reason is None:
            # 충돌 대기 (대기 column): the next tp dispatch relaunches the agent when a slot is free
            return Stage.CONFLICT
    rv = con.execute(
        "SELECT verdict, rework_at FROM reviews WHERE pr_url=? AND head_sha=? ORDER BY id DESC LIMIT 1",
        (pr["url"], pr["head_sha"]),
    ).fetchone()
    if not rv:
        # a draft PR pushed before the agent stopped with BLOCKED needs the owner's reply, not a review
        if reason is not None:
            return Stage.BLOCKED
        # agent may push before it is done; it signals completion with workspace status in-review
        return Stage.IN_PROGRESS if r["ws_status"] == WorkspaceStatus.IN_PROGRESS else Stage.PR_OPEN
    if t["approve_requested_at"] and (rv["verdict"] == ReviewVerdict.APPROVE or review_overridden(t, pr)):
        return Stage.APPROVING  # The owner approved on the dashboard; the host merges it into staging next tick
    if rv["verdict"] == ReviewVerdict.CHANGES:
        if reason is not None:
            return Stage.BLOCKED  # agent stopped mid-fix, or escalate_rework() handed the loop to the owner
        if rv["rework_at"]:
            if r["ws_status"] in (WorkspaceStatus.IN_REVIEW, WorkspaceStatus.COMPLETED):
                # the agent answered the review without a new commit (it may disagree instead of changing
                # code, rework_brief step 2); review_queue re-reviews the same head
                return Stage.AGENT_DONE
            return Stage.IN_PROGRESS  # review sent back to the agent; waiting for its fixes
        # back to the queue: tp dispatch relaunches the agent with the review, or after
        # review.max_rework_rounds fix rounds asks the owner instead (escalate_rework, 2026-10-27)
        return Stage.REWORK
    return Stage.REVIEWED


def _active_run_stage(
    con: sqlite3.Connection,
    t: Mapping[str, Any] | sqlite3.Row,
    r: Mapping[str, Any] | sqlite3.Row,
) -> Stage:
    pr = run_pr(con, int(r["id"]))
    if pr and (pr["release_id"] or pr["prod_at"]):
        return Stage.DONE  # verified in production (deploy.py / release train / track.py)
    if pr and active_deploy(con, str(t["gid"])):
        return Stage.DEPLOYING
    if (not pr or pr["state"] == PRState.OPEN) and t["milestone_error"] and notion_tickets.uses_milestone_kind(con, t):  # pyright: ignore[reportUnknownMemberType]
        return Stage.BLOCKED
    if pr:
        if pr["state"] == PRState.MERGED:
            if (pr["base"] or "").startswith(M.PREFIX):
                mpr = M.carrying_pr(con, t, pr)
                if not mpr:
                    return Stage.MILESTONE  # in its milestone branch; ships with the milestone PR (milestone.py)
                if mpr["release_id"] or mpr["prod_at"]:
                    return Stage.DONE
                if _active_deploy_pr(con, mpr):
                    return Stage.DEPLOYING
                return _merged_pr_stage(mpr)
            return _merged_pr_stage(pr)
        if pr["state"] == PRState.CLOSED:
            return Stage.CLOSED
        return _open_pr_stage(con, t, r, pr)
    if run_block_reason(cast(Mapping[str, Any], r)) is not None:
        return Stage.BLOCKED
    if r["ws_status"] in (WorkspaceStatus.IN_REVIEW, WorkspaceStatus.COMPLETED):
        return Stage.AGENT_DONE
    if r["ws_status"] == WorkspaceStatus.IN_PROGRESS:
        return Stage.IN_PROGRESS
    return Stage.DISPATCHED


def chosen_repo(
    con: sqlite3.Connection,
    t: Mapping[str, Any] | sqlite3.Row,
    repos: Sequence[dict[str, Any]] | None = None,
) -> dict[str, Any] | None:
    repo_list = list(repos_for_project(con, t["project_gid"]) if repos is None else repos)
    if t["repo_override"]:
        r = con.execute("SELECT * FROM repos WHERE name=?", (t["repo_override"],)).fetchone()
        if r:
            base = next((x for x in repo_list if x["repo"] == r["name"]), cast(dict[str, Any], {}))
            return {
                "repo": r["name"],
                "role": base.get("role"),
                "path": r["path"],
                "github": r["github"],
                "description": r["description"],
            }
        # Older Notion rows can still name a deleted repo until their next sync.
        if ticket_source(str(t["gid"])) != TicketSource.NOTION:
            return None
    return repo_list[0] if len(repo_list) == 1 else None


def resume_staging_error(
    con: sqlite3.Connection,
    t: Mapping[str, Any] | sqlite3.Row,
    *,
    rules: Mapping[str, Mapping[str, Any]] | None = None,
) -> str | None:
    """A retry uses the existing worktree's repo even if the project mapping has changed."""
    if (M.notion_milestone(t) or M.github_milestone(t)) and (r := latest_run(con, str(t["gid"]))):
        return M.staging_config_error(t, str(r["repo"]), rules=rules)
    return None


def _unstarted_ticket_stage(
    con: sqlite3.Connection,
    t: Mapping[str, Any] | sqlite3.Row,
    r: Mapping[str, Any] | sqlite3.Row | None,
    *,
    repos: Sequence[dict[str, Any]] | None = None,
) -> Stage:
    gid = str(t["gid"])
    is_notion = ticket_source(gid) == TicketSource.NOTION
    if r and t["skip"] and is_notion:
        # A dropped run still needs skipped-worktree cleanup after its page leaves the import filter.
        return Stage.SKIPPED
    if not t["assigned"]:
        return Stage.CLOSED
    if not t["has_tag"]:
        return Stage.OPEN
    if not is_notion and M.has_tag(cast(list[str], json.loads(t["tags"] or "[]"))):
        return Stage.OPEN  # a milestone parent ships through its milestone tickets (ms:<gid>:<repo>), not an agent
    if t["skip"]:
        return Stage.SKIPPED
    if is_notion and t["milestone_error"]:
        return Stage.MILESTONE_ERROR
    if t["open_deps"] and unmet_deps(con, t):
        return Stage.WAITING_DEP
    if t["repo_override"] and not is_notion:
        return Stage.NEEDS_STAGING if M.staging_config_error(t, str(t["repo_override"])) else Stage.QUEUED
    resolved_repos = repos_for_project(con, t["project_gid"]) if repos is None else repos
    repo = chosen_repo(con, t, resolved_repos)
    if repo:
        return Stage.NEEDS_STAGING if M.staging_config_error(t, str(repo["repo"])) else Stage.QUEUED
    return Stage.NEEDS_REPO if resolved_repos else Stage.UNMAPPED


def compute_stage(
    con: sqlite3.Connection,
    t: Mapping[str, Any] | sqlite3.Row,
    *,
    repos: Sequence[dict[str, Any]] | None = None,
) -> Stage:
    if t["completed"]:
        return Stage.DONE
    gid = str(t["gid"])
    r = latest_run(con, gid)
    if is_milestone_gid(gid):
        # milestone ticket: collecting while its subtasks still go into the milestone branch (milestone_state.stage)
        live = r if r and r["state"] != RunState.ABANDONED else None
        own = M.stage(con, t, run_pr(con, int(live["id"])) if live else None)
        if own:
            return Stage(own)
    if r and r["state"] != RunState.ABANDONED:
        return _active_run_stage(con, t, r)
    return _unstarted_ticket_stage(con, t, r, repos=repos)


def deps_status(con: sqlite3.Connection, t: Mapping[str, Any] | sqlite3.Row) -> list[dict[str, Any]]:
    """t's deps, each with landed = the feature base the dep's PR is already merged into (TP-20).
    The dep's repo must be t's repo or another repo of t's project (a project with an API repo and web repos: the API change in
    staging unblocks the web ticket built against it). t's worktree branches from that base, or runs against that staging.
    Asana completion still waits for production (deploy.py / release.py / track.py)."""
    deps = cast(list[dict[str, Any]], json.loads(t["deps_json"] or "[]"))
    if not any(not d["completed"] for d in deps):
        return [{**d, "landed": None} for d in deps]
    repo = chosen_repo(con, t)
    allowed: set[str] = {str(r["repo"]) for r in repos_for_project(con, t["project_gid"])} | (
        {str(repo["repo"])} if repo else set()
    )
    for d in deps:
        d["landed"] = None
        if not d["completed"]:
            r = latest_run(con, str(d["gid"]))
            pr = run_pr(con, int(r["id"])) if r and r["state"] != RunState.ABANDONED else None
            if (
                pr
                and pr["state"] == PRState.MERGED
                and pr["repo"] in allowed
                and pr["base"]
                and pr["base"] in (feature_base(str(pr["repo"])), M.base_for(t, str(pr["repo"])))
            ):
                d["landed"] = pr["base"]
    return deps


def unmet_deps(con: sqlite3.Connection, t: Mapping[str, Any] | sqlite3.Row) -> list[dict[str, Any]]:
    return [d for d in deps_status(con, t) if not d["completed"] and not d["landed"]]


def configuration_error(
    con: sqlite3.Connection,
    t: Mapping[str, Any] | sqlite3.Row,
    *,
    rules: Mapping[str, Mapping[str, Any]] | None = None,
) -> str | None:
    stage = t["stage"]
    if stage == Stage.NEEDS_STAGING or (stage == Stage.BLOCKED and (M.notion_milestone(t) or M.github_milestone(t))):
        if rules is None:
            rules = repo_rules(config=effective_config(read_config(con)))
    if stage == Stage.NEEDS_STAGING:
        if t["repo_override"] and ticket_source(str(t["gid"])) != TicketSource.NOTION:
            return M.staging_config_error(t, str(t["repo_override"]), rules=rules)
        if repo := chosen_repo(con, t):
            return M.staging_config_error(t, str(repo["repo"]), rules=rules)
    if stage == Stage.BLOCKED:
        return (
            cast(str | None, t["milestone_error"])
            or resume_staging_error(con, t, rules=rules)
            or (cast(str | None, notion_tickets.retry_error(con, t)) if t["project_gid"] else None)  # pyright: ignore[reportUnknownMemberType]
        )
    if stage == Stage.MILESTONE_ERROR:
        return cast(str | None, t["milestone_error"])
    return None


def _record_configuration_error(
    con: sqlite3.Connection,
    t: Mapping[str, Any] | sqlite3.Row,
    *,
    rules: Mapping[str, Mapping[str, Any]] | None = None,
) -> None:
    error = configuration_error(con, t, rules=rules)
    previous = con.execute(
        """SELECT d.detail FROM events e LEFT JOIN ticket_history_event_details d ON d.event_id=e.id
           WHERE e.ticket_gid=? AND e.kind='configuration' ORDER BY e.id DESC LIMIT 1""",
        (t["gid"],),
    ).fetchone()
    if error != (previous["detail"] if previous else None):
        change = "configuration error" if error else "configuration error cleared"
        event(con, "configuration", f"{t['key']}: {change}", t["gid"], detail=error)


def record_configuration_errors(
    con: sqlite3.Connection,
    *,
    rules: Mapping[str, Mapping[str, Any]] | None = None,
) -> None:
    """Record configuration details while the inputs and the current stage are still available."""
    for t in con.execute("SELECT * FROM tickets WHERE stage IN (?,?,?)", BLOCKED_STAGES).fetchall():
        _record_configuration_error(con, t, rules=rules)


def _parse_iso_epoch(val: str | None) -> float | None:
    if not val:
        return None
    try:
        dt = datetime.fromisoformat(val.replace("Z", "+00:00"))
    except ValueError:
        return None
    if dt.tzinfo is None:
        dt = dt.replace(tzinfo=timezone.utc)
    return dt.timestamp()


def _stage_duration_s(con: sqlite3.Connection, t: Mapping[str, Any] | sqlite3.Row, now_ts_str: str) -> float | None:
    now_epoch = _parse_iso_epoch(now_ts_str)
    if now_epoch is None:
        return None
    prev = con.execute(
        "SELECT ts FROM events WHERE ticket_gid=? AND kind='stage' ORDER BY id DESC LIMIT 1",
        (t["gid"],),
    ).fetchone()
    prev_epoch = _parse_iso_epoch(prev["ts"] if prev else t["first_seen"])
    if prev_epoch is None or now_epoch < prev_epoch:
        return None
    return round(now_epoch - prev_epoch, 3)


def restage(con: sqlite3.Connection, *, ticket_gid: str | None = None) -> None:
    if not con.in_transaction:
        con.execute("BEGIN IMMEDIATE")
    tickets = (
        con.execute("SELECT * FROM tickets").fetchall()
        if ticket_gid is None
        else con.execute("SELECT * FROM tickets WHERE gid=?", (ticket_gid,)).fetchall()
    )
    for t in tickets:
        s = compute_stage(con, t)
        done = s in DONE_STAGES
        done_at = (t["done_at"] or now()) if done else None
        contracts.check_stage_post(str(t["gid"]), s, done_at, completed=int(t["completed"] or 0))
        if t["stage"] in BLOCKED_STAGES and s not in BLOCKED_STAGES:
            _record_configuration_error(con, t)
        if s != t["stage"] or done != bool(t["done_at"]):
            # done_at: kept while the ticket stays done/closed, cleared when it is reopened
            con.execute(
                "UPDATE tickets SET stage=?, done_at=? WHERE gid=?",
                (s, done_at, t["gid"]),
            )
        if s != t["stage"]:
            if ticket_source(str(t["gid"])) == TicketSource.NOTION:
                notion_stages.enqueue(con, t, s)  # pyright: ignore[reportUnknownMemberType]
            if t["stage"] is not None and s != Stage.OPEN:
                ts_now = now()
                dur_s = _stage_duration_s(con, t, ts_now)
                r = latest_run(con, str(t["gid"]))
                event(
                    con,
                    "stage",
                    f"{t['key']}: {t['stage']} -> {s}",
                    t["gid"],
                    run_id=int(r["id"]) if r else None,
                    data={
                        "from_stage": str(t["stage"]),
                        "to_stage": str(s),
                        "duration_s": dur_s,
                        "repo": str(r["repo"]) if r and r["repo"] else None,
                    },
                )
        if t["stage"] in BLOCKED_STAGES or s in BLOCKED_STAGES:
            _record_configuration_error(con, dict(t) | {"stage": s})
