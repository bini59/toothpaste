"""Design-by-Contract runtime assertions for core ticket-pilot state mutations."""
from __future__ import annotations

from collections.abc import Mapping
import re
import sqlite3
from typing import Any

from .domain import (
    DONE_STAGES,
    DROPPABLE_STAGES,
    BlockReason,
    PRState,
    ReleaseStatus,
    ReviewVerdict,
    RunOrigin,
    Stage,
    WorkspaceStatus,
)
from .state_machine import is_allowed_release_transition

_SHA40_RE = re.compile(r"^[0-9a-f]{40}$")
_STAGE_VALUES = frozenset(s.value for s in Stage)
_ORIGIN_VALUES = frozenset(o.value for o in RunOrigin)
_WS_VALUES = frozenset(w.value for w in WorkspaceStatus)
_VERDICT_VALUES = frozenset(v.value for v in ReviewVerdict)
_RELEASE_VALUES = frozenset(r.value for r in ReleaseStatus)
_DROPPABLE_VALUES = frozenset(s.value for s in DROPPABLE_STAGES)
_DONE_VALUES = frozenset(s.value for s in DONE_STAGES)


class ContractViolation(AssertionError):
    """Raised when a Design-by-Contract precondition or postcondition fails."""

    def __init__(self, contract: str, message: str, **context: Any) -> None:
        self.contract = contract
        self.message = message
        self.context = context
        ctx = f" {context}" if context else ""
        super().__init__(f"[{contract}] {message}{ctx}")


def require(condition: bool, contract: str, message: str, **context: Any) -> None:
    """Assert a precondition before mutating persistent state."""
    if not condition:
        raise ContractViolation(contract, message, **context)


def ensure(condition: bool, contract: str, message: str, **context: Any) -> None:
    """Assert a postcondition after mutating persistent state."""
    if not condition:
        raise ContractViolation(contract, message, **context)


def check_insert_run_pre(con: sqlite3.Connection, ticket_gid: str, repo: str, origin: str) -> None:
    """Verify run creation preconditions: valid fields, valid origin, and no active run already exists."""
    require(bool(ticket_gid), "insert_run.pre", "ticket_gid must be non-empty")
    require(bool(repo), "insert_run.pre", "repo must be non-empty", ticket_gid=ticket_gid)
    require(origin in _ORIGIN_VALUES, "insert_run.pre", "invalid run origin", origin=origin, ticket_gid=ticket_gid)
    active = con.execute(
        "SELECT id FROM runs WHERE ticket_gid=? AND state='active' LIMIT 1",
        (ticket_gid,),
    ).fetchone()
    require(
        active is None,
        "insert_run.pre",
        "ticket already has an active run",
        ticket_gid=ticket_gid,
        existing_run_id=int(active["id"]) if active is not None else None,
    )


def check_stage_post(ticket_gid: str, stage: str | Stage, done_at: str | None, *, completed: int) -> None:
    """Verify stage update postconditions: valid Stage, done_at parity, and completed -> done."""
    stage_val = stage.value if isinstance(stage, Stage) else str(stage)
    ensure(stage_val in _STAGE_VALUES, "restage.post", "invalid stage", ticket_gid=ticket_gid, stage=stage_val)
    is_done = stage_val in _DONE_VALUES
    ensure(
        is_done == bool(done_at),
        "restage.post",
        "done_at presence must match DONE_STAGES",
        ticket_gid=ticket_gid,
        stage=stage_val,
        done_at=done_at,
    )
    if completed:
        ensure(
            stage_val == Stage.DONE.value,
            "restage.post",
            "completed ticket must be in stage 'done'",
            ticket_gid=ticket_gid,
            stage=stage_val,
        )


def check_ws_set_contract(status: str, comment: str, block_reason: BlockReason | str | None) -> None:
    """Verify ws_set preconditions on status and block_reason consistency."""
    require(status in _WS_VALUES, "ws_set.pre", "invalid workspace status", status=status)
    require(bool(comment.strip()) or status != WorkspaceStatus.TODO.value, "ws_set.pre", "todo status requires non-empty comment", status=status)
    if status != WorkspaceStatus.TODO.value:
        require(
            block_reason is None,
            "ws_set.pre",
            "block_reason must be None unless status is 'todo'",
            status=status,
            block_reason=str(block_reason),
        )


def check_review_save_pre(pr_url: str, sha: str, verdict: str) -> None:
    """Verify review_save preconditions before persisting a review row."""
    require(bool(pr_url), "review_save.pre", "pr_url must be non-empty")
    require(verdict in _VERDICT_VALUES, "review_save.pre", "invalid review verdict", verdict=verdict)
    require(_SHA40_RE.fullmatch(sha or "") is not None, "review_save.pre", "sha must be 40-char hex", sha=sha)


def check_drop_pre(ticket_stage: str | None, run_row: Mapping[str, Any] | None) -> None:
    """Verify drop preconditions: droppable stage and an existing run row."""
    require(
        ticket_stage in _DROPPABLE_VALUES,
        "drop.pre",
        "ticket stage is not droppable",
        stage=ticket_stage,
    )
    require(run_row is not None, "drop.pre", "latest run must exist to drop ticket", stage=ticket_stage)


def check_release_transition(old_status: str | None, new_status: str) -> None:
    """Verify release status transition conforms to RELEASE_STATUS_TRANSITIONS."""
    require(new_status in _RELEASE_VALUES, "release.transition", "invalid new release status", new_status=new_status)
    if old_status is None:
        return
    require(old_status in _RELEASE_VALUES, "release.transition", "invalid old release status", old_status=old_status)
    allowed = is_allowed_release_transition(ReleaseStatus(old_status), ReleaseStatus(new_status))
    require(
        allowed,
        "release.transition",
        f"disallowed release transition {old_status} -> {new_status}",
        old_status=old_status,
        new_status=new_status,
    )


def check_prod_mark_pre(pr_state: str | None) -> None:
    """Verify prod_at can only be recorded on a MERGED PR."""
    require(
        pr_state == PRState.MERGED.value,
        "prod_mark.pre",
        "prod_at can only be marked on a MERGED PR",
        pr_state=pr_state,
    )
