"""Shared ticket stages and pipeline entry points."""
from __future__ import annotations

import json
import os
from collections.abc import Sequence
from pathlib import Path

from .config_runtime import feature_base, repo_rules
from .storage.config_io import effective_config, read_config
from .storage.db import db, dispatch_lock, repos_for_project
from .storage.records import event, meta_get, meta_set, now
from . import runner as R
from . import metrics_usage as MU
from . import milestone as M
from . import notifications as N
from . import notion, notion_stages, notion_tickets, pr_tracking, review, wake  # noqa: F401
from .briefs import slug  # noqa: F401
from .dispatch import chosen_repo, dispatch, resume_staging_error  # noqa: F401
from .domain import (
    ACTIVE_RELEASE_STATUSES,
    BLOCKED_STAGES,
    DONE_STAGES,
    DROPPABLE_STAGES,
    BlockReason,
    PRMergeable,
    PRState,
    ReviewVerdict,
    RunOrigin,
    RunState,
    Stage,
    TicketSource,
    WorkspaceStatus,
    infer_block_reason,
    is_milestone_gid,
    run_block_reason,
    ticket_source,
)
from .pr_tracking import VIOLATION, latest_run, repo_paths, run_pr  # noqa: F401
from .review import escalate_rework, max_rework_rounds, resolve_conflict, review_overridden, review_queue, rework, unblock  # noqa: F401
from .runner import repo_extra
from .storage.records import preserve_pending_reply
from .ticket_sync import ISSUE_LABEL, field, issue_ref, issue_repos, sync  # noqa: F401

STAGE_ORDER: tuple[Stage, ...] = tuple(Stage)


# ---------------------------------------------------------------- helpers

def find_ticket(con, ref: str):
    r = con.execute("SELECT * FROM tickets WHERE gid=? OR lower(key)=lower(?)", (ref, ref)).fetchone()
    if not r:
        raise SystemExit(f"ticket not found: {ref}")
    return r


ACTIVE_DEPLOY = ACTIVE_RELEASE_STATUSES


def active_release_pr_urls(con) -> set[str]:
    """PRs whose production verification belongs to a running or queued release."""
    rows = con.execute(f"SELECT prs_json FROM releases WHERE status IN ({','.join('?' * len(ACTIVE_DEPLOY))})",
                       ACTIVE_DEPLOY)
    return {pr["url"] for row in rows for pr in json.loads(row["prs_json"] or "[]") if pr.get("url")}


def active_deploy(con, gid: str):
    """A dashboard deploy or the weekday train that includes this ticket and has not finished yet."""
    return con.execute(f"""SELECT * FROM releases WHERE status IN ({','.join('?' * len(ACTIVE_DEPLOY))})
                           AND (ticket_gid=? OR prs_json LIKE ?) ORDER BY id DESC LIMIT 1""",
                       (*ACTIVE_DEPLOY, gid, f'%"ticket_gid": "{gid}"%')).fetchone()


def _active_deploy_pr(con, pr) -> bool:
    if pr["url"] in active_release_pr_urls(con):
        return True
    return bool(con.execute(f"""SELECT 1 FROM releases WHERE status IN ({','.join('?' * len(ACTIVE_DEPLOY))})
                                AND ticket_gid=? AND (prs_json IS NULL OR prs_json='' OR prs_json='[]') LIMIT 1""",
                            (*ACTIVE_DEPLOY, pr["ticket_gid"])).fetchone())


def _merged_pr_stage(pr) -> Stage:
    rr = repo_rules(pr["repo"])
    # staging == target (32_Ticket_pilot: approval merges into main) means the merge already is the deploy
    if rr and rr["staging"] and pr["base"] == rr["staging"]["branch"] != rr["target"]:
        return Stage.STAGED  # in staging; prod via the weekday train (train repos) or the 배포 page
    # merged but not verified in production yet (track.py checks the deployed sha); merge != deploy
    return Stage.MERGED


def _open_pr_stage(con, t, r, pr) -> Stage:
    reason = run_block_reason(r)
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
    rv = con.execute("SELECT verdict, rework_at FROM reviews WHERE pr_url=? AND head_sha=? ORDER BY id DESC LIMIT 1",
                     (pr["url"], pr["head_sha"])).fetchone()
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


def _active_run_stage(con, t, r) -> Stage:
    pr = run_pr(con, r["id"])
    if pr and (pr["release_id"] or pr["prod_at"]):
        return Stage.DONE  # verified in production (deploy.py / release train / track.py)
    if pr and active_deploy(con, t["gid"]):
        return Stage.DEPLOYING
    if (not pr or pr["state"] == PRState.OPEN) and t["milestone_error"] and notion_tickets.uses_milestone_kind(con, t):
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
    if run_block_reason(r) is not None:
        return Stage.BLOCKED
    if r["ws_status"] in (WorkspaceStatus.IN_REVIEW, WorkspaceStatus.COMPLETED):
        return Stage.AGENT_DONE
    if r["ws_status"] == WorkspaceStatus.IN_PROGRESS:
        return Stage.IN_PROGRESS
    return Stage.DISPATCHED


def _unstarted_ticket_stage(con, t, r, *, repos=None) -> Stage:
    is_notion = ticket_source(t["gid"]) == TicketSource.NOTION
    if r and t["skip"] and is_notion:
        # A dropped run still needs skipped-worktree cleanup after its page leaves the import filter.
        return Stage.SKIPPED
    if not t["assigned"]:
        return Stage.CLOSED
    if not t["has_tag"]:
        return Stage.OPEN
    if not is_notion and M.has_tag(json.loads(t["tags"] or "[]")):
        return Stage.OPEN  # a milestone parent ships through its milestone tickets (ms:<gid>:<repo>), not an agent
    if t["skip"]:
        return Stage.SKIPPED
    if is_notion and t["milestone_error"]:
        return Stage.MILESTONE_ERROR
    if t["open_deps"] and unmet_deps(con, t):
        return Stage.WAITING_DEP
    if t["repo_override"] and not is_notion:
        return Stage.NEEDS_STAGING if M.staging_config_error(t, t["repo_override"]) else Stage.QUEUED
    if repos is None:  # preview can supply the project's unsaved repo selection
        repos = repos_for_project(con, t["project_gid"])
    repo = chosen_repo(con, t, repos)
    if repo:
        return Stage.NEEDS_STAGING if M.staging_config_error(t, repo["repo"]) else Stage.QUEUED
    return Stage.NEEDS_REPO if repos else Stage.UNMAPPED


def compute_stage(con, t, *, repos=None) -> Stage:
    if t["completed"]:
        return Stage.DONE
    r = latest_run(con, t["gid"])
    if is_milestone_gid(t["gid"]):
        # milestone ticket: collecting while its subtasks still go into the milestone branch (milestone.stage)
        live = r if r and r["state"] != RunState.ABANDONED else None
        own = M.stage(con, t, run_pr(con, live["id"]) if live else None)
        if own:
            return Stage(own)
    if r and r["state"] != RunState.ABANDONED:
        return _active_run_stage(con, t, r)
    return _unstarted_ticket_stage(con, t, r, repos=repos)


def deps_status(con, t) -> list[dict]:
    """t's deps, each with landed = the feature base the dep's PR is already merged into (TP-20).
    The dep's repo must be t's repo or another repo of t's project (a project with an API repo and web repos: the API change in
    staging unblocks the web ticket built against it). t's worktree branches from that base, or runs against that staging.
    Asana completion still waits for production (deploy.py / release.py / track.py)."""
    deps = json.loads(t["deps_json"] or "[]")
    if not any(not d["completed"] for d in deps):
        return [{**d, "landed": None} for d in deps]
    repo = chosen_repo(con, t)
    allowed = {r["repo"] for r in repos_for_project(con, t["project_gid"])} | ({repo["repo"]} if repo else set())
    for d in deps:
        d["landed"] = None
        if not d["completed"]:
            r = latest_run(con, d["gid"])
            pr = run_pr(con, r["id"]) if r and r["state"] != RunState.ABANDONED else None
            if (pr and pr["state"] == PRState.MERGED and pr["repo"] in allowed and pr["base"]
                    and pr["base"] in (feature_base(pr["repo"]), M.base_for(t, pr["repo"]))):
                d["landed"] = pr["base"]
    return deps


def unmet_deps(con, t) -> list[dict]:
    return [d for d in deps_status(con, t) if not d["completed"] and not d["landed"]]


def configuration_error(con, t, *, rules=None):
    stage = t["stage"]
    if stage == Stage.NEEDS_STAGING or (stage == Stage.BLOCKED and (M.notion_milestone(t) or M.github_milestone(t))):
        if rules is None:
            rules = repo_rules(config=effective_config(read_config(con)))
    if stage == Stage.NEEDS_STAGING:
        if t["repo_override"] and ticket_source(t["gid"]) != TicketSource.NOTION:
            return M.staging_config_error(t, t["repo_override"], rules=rules)
        if repo := chosen_repo(con, t):
            return M.staging_config_error(t, repo["repo"], rules=rules)
    if stage == Stage.BLOCKED:
        return (t["milestone_error"] or resume_staging_error(con, t, rules=rules)
                or (notion_tickets.retry_error(con, t) if t["project_gid"] else None))
    if stage == Stage.MILESTONE_ERROR:
        return t["milestone_error"]


def _record_configuration_error(con, t, *, rules=None):
    error = configuration_error(con, t, rules=rules)
    previous = con.execute("""SELECT d.detail FROM events e LEFT JOIN ticket_history_event_details d ON d.event_id=e.id
                              WHERE e.ticket_gid=? AND e.kind='configuration' ORDER BY e.id DESC LIMIT 1""",
                           (t["gid"],)).fetchone()
    if error != (previous["detail"] if previous else None):
        change = "configuration error" if error else "configuration error cleared"
        event(con, "configuration", f"{t['key']}: {change}", t["gid"], detail=error)


def record_configuration_errors(con, *, rules=None):
    """Record configuration details while the inputs and the current stage are still available."""
    for t in con.execute("SELECT * FROM tickets WHERE stage IN (?,?,?)", BLOCKED_STAGES).fetchall():
        _record_configuration_error(con, t, rules=rules)


def restage(con, *, ticket_gid=None):
    if not con.in_transaction:
        con.execute("BEGIN IMMEDIATE")
    tickets = (con.execute("SELECT * FROM tickets").fetchall() if ticket_gid is None
               else con.execute("SELECT * FROM tickets WHERE gid=?", (ticket_gid,)).fetchall())
    for t in tickets:
        s = compute_stage(con, t)
        done = s in DONE_STAGES
        if t["stage"] in BLOCKED_STAGES and s not in BLOCKED_STAGES:
            _record_configuration_error(con, t)
        if s != t["stage"] or done != bool(t["done_at"]):
            # done_at: kept while the ticket stays done/closed, cleared when it is reopened
            con.execute("UPDATE tickets SET stage=?, done_at=? WHERE gid=?",
                        (s, (t["done_at"] or now()) if done else None, t["gid"]))
        if s != t["stage"]:
            if ticket_source(t["gid"]) == TicketSource.NOTION:
                notion_stages.enqueue(con, t, s)
            if t["stage"] is not None and s != Stage.OPEN:
                event(con, "stage", f"{t['key']}: {t['stage']} -> {s}", t["gid"])
        if t["stage"] in BLOCKED_STAGES or s in BLOCKED_STAGES:
            _record_configuration_error(con, dict(t) | {"stage": s})


def prepare_worktree(repo: str, repo_path: str, wt_path: str) -> tuple[str | None, str]:
    """Automatic worktree prep (repo setting auto_setup, default on): copy the main checkout's .env / .env.* files
    now, and return the setup script for the agent wrapper: the dependency install (pnpm > yarn > npm by lockfile),
    then the repo's own setup script. Second value: a short note for the dispatch event."""
    extra = repo_extra(repo)
    steps, note = [], []
    if extra.get("auto_setup", True) is not False:
        envs = R.copy_env(repo_path, wt_path)
        if envs:
            note.append(f".env {len(envs)}개 복사")
        inst = R.install_cmd(wt_path)
        if inst:
            steps.append(inst)
            note.append(inst)
    if extra.get("setup"):
        steps.append(extra["setup"])
        note.append("준비 스크립트")
    return ("\n".join(steps) or None), ", ".join(note)


def _insert_run(con, t, repo, wt: dict, handle, origin, raw=None):
    branch = (wt.get("branch") or "").replace("refs/heads/", "")
    ts = now()
    comment = wt.get("comment")
    reason = infer_block_reason(comment)
    con.execute("""INSERT INTO runs(ticket_gid,repo,worktree_id,worktree_name,worktree_path,branch,terminal,ws_status,
                   ws_comment,block_reason,state,origin,created_at,updated_at,raw_json) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)""",
                (t["gid"], repo["repo"], wt.get("id"), wt.get("displayName") or Path(wt.get("path", "")).name,
                 wt.get("path"), branch, handle, wt.get("workspaceStatus"), comment, reason, RunState.ACTIVE, origin,
                 ts, ts, json.dumps(raw or wt)[:20000]))
    MU.register(con, handle, "work", t["gid"], track_ws_set=True)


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
        _insert_run(con, t, dict(r) | {"repo": r["name"]}, wt, None, RunOrigin.ADOPT)
        con.execute("DELETE FROM meta WHERE k=?", (f"dispatch_pending:{wt['path']}",))
        event(con, "adopt", f"{t['key']}: adopted worktree {wt.get('displayName')}", t["gid"])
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
    # best effort: the run is abandoned either way, a still-running agent just finishes into the void
    if R.is_handle(r["terminal"]):
        R.stop(r["terminal"])
    block_id = N.preserve_block(con, r)
    preserve_pending_reply(con, t, block_id)
    con.execute("UPDATE runs SET state=?, updated_at=? WHERE id=?", (RunState.ABANDONED, now(), r["id"]))
    con.execute("UPDATE tickets SET skip=1, reply=NULL, approve_requested_at=NULL WHERE gid=?", (t["gid"],))
    N.read_blocked(con, t["gid"])
    event(con, "abandoned", f"{t['key']}: the owner dropped the {t['stage']} run ({r['worktree_name']})", t["gid"],
          block_id=block_id)
    restage(con)
    con.commit()
    wake.notify(("dispatch", "cleanup"), reason="pipeline:drop", con=con)
