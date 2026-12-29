"""Shared ticket stages and pipeline entry points."""
from __future__ import annotations

import json
import os
from collections.abc import Sequence

from . import agent_env, agent_fallback, contracts
from . import metrics_usage as MU  # noqa: F401
from . import notifications as N
from . import pr_tracking, review, stall, wake
from . import runner as R
from .config_schema import AGENTS
from .dispatch import chosen_repo, dispatch, resume_staging_error  # noqa: F401
from .domain import (
    DROPPABLE_STAGES,
    BlockReason,
    RunOrigin,
    RunState,
    Stage,
    WorkspaceStatus,
    run_block_reason,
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
from .storage.records import (
    clear_run_transitioning,
    event,
    mark_run_transitioning,
    meta_get,
    meta_set,
    now,
    preserve_pending_reply,
)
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


# ---------------------------------------------------------------- mid-flight intervention (TOOTHPASTE-681)

ACTIVE_INTERVENTION_STAGES = (Stage.DISPATCHED, Stage.IN_PROGRESS)
INTERVENTION_STAGES = (Stage.DISPATCHED, Stage.IN_PROGRESS, Stage.BLOCKED)
DEFAULT_RESUME_TEXT = "이전 작업을 계속 이어서 진행해 주세요."


class InterventionError(ValueError):
    """Expected validation or state conflict error during pause/steer/resume/switch-agent."""

    def __init__(self, message: str, *, status: int = 409):
        super().__init__(message)
        self.status = status


def _active_run_for_intervention(con, ticket_ref: str, allowed_stages: tuple[Stage, ...]):
    t = find_ticket(con, ticket_ref)
    if t["stage"] not in allowed_stages:
        raise InterventionError(f"{t['key']} 티켓은 현재 단계({t['stage']})에서 이 작업을 할 수 없어요", status=409)
    r = latest_run(con, t["gid"])
    if not r or r["state"] != RunState.ACTIVE or not r["worktree_path"]:
        raise InterventionError(f"{t['key']} 티켓에 활성 실행이 없어요", status=409)
    return t, r


def pause(ticket_ref: str) -> dict:
    """Stop an active ticket agent without discarding its worktree/branch/uncommitted changes."""
    con = db()
    try:
        t, r = _active_run_for_intervention(con, ticket_ref, ACTIVE_INTERVENTION_STAGES)
        stopped = R.stop(r["terminal"]) if R.is_handle(r["terminal"]) else False
        # runs.ws_status CHECK only allows todo|in-progress|in-review|completed;
        # block_reason='paused' transitions the ticket to Stage.BLOCKED and frees the slot.
        con.execute(
            "UPDATE runs SET ws_status=?, block_reason=?, ws_comment=?, updated_at=? WHERE id=?",
            (WorkspaceStatus.TODO, BlockReason.PAUSED, "일시정지됨", now(), r["id"]),
        )
        stall.clear_state(con, r["id"])
        event(
            con,
            "pause",
            f"{t['key']}: 일시정지됨 ({r['worktree_name']})",
            t["gid"],
            run_id=r["id"],
            data={"repo": r["repo"], "worktree": r["worktree_name"], "stopped": stopped},
        )
        restage(con, ticket_gid=t["gid"])
        con.commit()
        wake.notify(("dispatch",), reason="pipeline:pause", con=con)
        return {"ok": True, "run_id": r["id"], "stopped": stopped}
    finally:
        con.close()


def _mark_paused_after_failed_relaunch(con, t, r, reason_note: str) -> None:
    con.execute(
        "UPDATE runs SET ws_status=?, block_reason=?, ws_comment=?, updated_at=? WHERE id=?",
        (WorkspaceStatus.TODO, BlockReason.PAUSED, reason_note[:120], now(), r["id"]),
    )
    stall.clear_state(con, r["id"])
    clear_run_transitioning(con, r["id"])
    restage(con, ticket_gid=t["gid"])
    con.commit()


def steer(ticket_ref: str, text: str) -> dict:
    """Send a mid-flight instruction: resume existing session when possible, else relaunch with handoff snapshot."""
    instruction = (text or "").strip()
    if not instruction:
        raise InterventionError("추가 지시 내용을 입력해 주세요", status=400)
    con = db()
    try:
        t, r = _active_run_for_intervention(con, ticket_ref, INTERVENTION_STAGES)
        if t["stage"] == Stage.BLOCKED:
            request_reply(t["gid"], instruction, db=lambda: con)
            event(
                con,
                "steer",
                f"{t['key']}: 대기 중인 티켓에 추가 지시 전달",
                t["gid"],
                detail=instruction,
                run_id=r["id"],
                data={"repo": r["repo"], "mode": "queued"},
            )
            con.commit()
            wake.notify(("dispatch",), reason="pipeline:steer", con=con)
            return {"ok": True, "run_id": r["id"], "mode": "queued"}

        was_live = bool(R.is_handle(r["terminal"]) and R.running(r["terminal"]))
        resume_sid = None
        if r["terminal"]:
            sess_tool, sess_id = R.session(r["terminal"])
            if sess_id and (not sess_tool or sess_tool == review.resolve_run_agent_tool(r)):
                resume_sid = sess_id

        mode = "handoff"
        handle = None
        mark_run_transitioning(con, r["id"])
        con.commit()
        try:
            if resume_sid:
                try:
                    handle = review.relaunch(
                        con, r, instruction, f"{slug(t['key'])}-steer", ticket=t, resume=resume_sid,
                    )
                    if handle is not None:
                        mode = "session_resume"
                except Exception as e:  # noqa: BLE001
                    event(
                        con,
                        "error",
                        f"{t['key']}: steer session resume failed, falling back to handoff: {e}",
                        t["gid"],
                        run_id=r["id"],
                    )
                    handle = None

            if handle is None:
                brief = review.build_steer_brief(t, r, instruction, con=con)
                try:
                    handle = review.relaunch(con, r, brief, f"{slug(t['key'])}-steer", ticket=t)
                except Exception as e:  # noqa: BLE001
                    stopped_live = was_live and not R.running(r["terminal"])
                    event(con, "error", f"{t['key']}: steer launch failed: {e}", t["gid"], run_id=r["id"])
                    if stopped_live:
                        _mark_paused_after_failed_relaunch(con, t, r, "일시정지됨 (추가 지시 재실행 실패)")
                    else:
                        clear_run_transitioning(con, r["id"])
                        con.commit()
                    raise InterventionError(f"추가 지시 재실행에 실패했어요: {e}", status=500) from e
                if handle is None:
                    stopped_live = was_live and not R.running(r["terminal"])
                    if stopped_live:
                        _mark_paused_after_failed_relaunch(con, t, r, "일시정지됨 (에이전트 한도 도달)")
                    else:
                        clear_run_transitioning(con, r["id"])
                        con.commit()
                    raise InterventionError("사용 가능한 에이전트가 없어요 (한도 도달)", status=503)

            comment = f"steer: {instruction}"[:120]
            con.execute(
                "UPDATE runs SET state=?, ws_status=?, ws_comment=?, block_reason=NULL, terminal=?, updated_at=? WHERE id=?",
                (RunState.ACTIVE, WorkspaceStatus.IN_PROGRESS, comment, handle, now(), r["id"]),
            )
            stall.clear_state(con, r["id"])
            clear_run_transitioning(con, r["id"])
            event(
                con,
                "steer",
                f"{t['key']}: 추가 지시로 재실행 ({r['worktree_name']})",
                t["gid"],
                detail=instruction,
                run_id=r["id"],
                data={"repo": r["repo"], "mode": mode, "resumed_session": mode == "session_resume"},
            )
            restage(con, ticket_gid=t["gid"])
            con.commit()
            return {"ok": True, "run_id": r["id"], "mode": mode, "terminal": handle}
        finally:
            clear_run_transitioning(con, r["id"])
            con.commit()
    finally:
        con.close()


def resume(ticket_ref: str, text: str | None = None) -> dict:
    """Queue a paused ticket for dispatch resume (reusing its session when available)."""
    con = db()
    try:
        t, r = _active_run_for_intervention(con, ticket_ref, (Stage.BLOCKED,))
        if run_block_reason(r) != BlockReason.PAUSED:
            raise InterventionError(f"{t['key']} 티켓은 일시정지 상태가 아니에요", status=409)
        instruction = (text or "").strip() or DEFAULT_RESUME_TEXT
        request_reply(t["gid"], instruction, db=lambda: con)
        con.commit()
        wake.notify(("dispatch",), reason="pipeline:resume", con=con)
        return {"ok": True, "run_id": r["id"]}
    finally:
        con.close()


def switch_agent(ticket_ref: str, agent: dict, note: str = "") -> dict:
    """Switch a ticket's run to another agent (persisted with manual=True) and relaunch with a handoff snapshot."""
    if not isinstance(agent, dict):
        raise InterventionError("agent 설정이 올바르지 않아요", status=400)
    raw_tool = str(agent.get("tool") or "").strip()
    if raw_tool not in AGENTS:
        raise InterventionError(f"지원하지 않는 에이전트예요: {raw_tool or '(empty)'}", status=400)
    norm_agent = agent_env.normalize_pool_item(agent)
    manual_agent = {**norm_agent, "manual": True}
    clean_note = (note or "").strip()

    con = db()
    try:
        t, r = _active_run_for_intervention(con, ticket_ref, INTERVENTION_STAGES)
        prev_pinned = agent_fallback.parse_pinned_agent(r["agent_json"] if "agent_json" in r.keys() else None)
        prev_tool = (
            prev_pinned["tool"]
            if prev_pinned
            else ((R.session(r["terminal"])[0] if r["terminal"] else None) or review.resolve_run_agent_tool(r))
        )
        manual_json = json.dumps(manual_agent, ensure_ascii=False)
        candidate_run = dict(r) | {"agent_json": manual_json}

        was_live = bool(R.is_handle(r["terminal"]) and R.running(r["terminal"]))
        brief = review.build_handoff_brief(
            t, candidate_run, clean_note, con=con, from_agent=prev_tool, to_agent=manual_agent["tool"],
        )
        mark_run_transitioning(con, r["id"])
        con.commit()
        try:
            try:
                handle = review.relaunch(con, candidate_run, brief, f"{slug(t['key'])}-handoff", ticket=t)
            except Exception as e:  # noqa: BLE001
                stopped_live = was_live and not R.running(r["terminal"])
                event(con, "error", f"{t['key']}: agent switch launch failed: {e}", t["gid"], run_id=r["id"])
                if stopped_live:
                    _mark_paused_after_failed_relaunch(con, t, r, "일시정지됨 (에이전트 교체 실패)")
                else:
                    clear_run_transitioning(con, r["id"])
                    con.commit()
                raise InterventionError(f"에이전트 교체 실행에 실패했어요: {e}", status=500) from e
            if handle is None:
                stopped_live = was_live and not R.running(r["terminal"])
                if stopped_live:
                    _mark_paused_after_failed_relaunch(con, t, r, "일시정지됨 (선택한 에이전트 한도 도달)")
                else:
                    clear_run_transitioning(con, r["id"])
                    con.commit()
                raise InterventionError("선택한 에이전트를 실행할 수 없어요 (한도 도달)", status=503)

            comment = f"switched agent: {manual_agent['tool']}"[:120]
            block_id = N.preserve_block(con, r) if t["stage"] == Stage.BLOCKED else None
            if t["stage"] == Stage.BLOCKED:
                preserve_pending_reply(con, t, block_id)
                N.read_blocked(con, t["gid"])
                con.execute("UPDATE tickets SET reply=NULL WHERE gid=?", (t["gid"],))
            con.execute(
                "UPDATE runs SET state=?, ws_status=?, ws_comment=?, block_reason=NULL, terminal=?, agent_json=?, updated_at=? WHERE id=?",
                (RunState.ACTIVE, WorkspaceStatus.IN_PROGRESS, comment, handle, manual_json, now(), r["id"]),
            )
            stall.clear_state(con, r["id"])
            clear_run_transitioning(con, r["id"])
            event(
                con,
                "agent_switch",
                f"{t['key']}: 에이전트 교체 ({prev_tool or '?'} -> {manual_agent['tool']})",
                t["gid"],
                detail=clean_note or None,
                block_id=block_id,
                run_id=r["id"],
                data={
                    "repo": r["repo"],
                    "from": prev_tool,
                    "to": manual_agent["tool"],
                    "agent": manual_agent,
                },
            )
            restage(con, ticket_gid=t["gid"])
            con.commit()
            return {"ok": True, "run_id": r["id"], "agent": manual_agent, "terminal": handle}
        finally:
            clear_run_transitioning(con, r["id"])
            con.commit()
    finally:
        con.close()
