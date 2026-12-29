"""Core domain enums, literal types, records, and helpers."""
from __future__ import annotations

from collections.abc import Mapping
from dataclasses import dataclass
from enum import StrEnum
import hashlib
import re
import sqlite3
from typing import Any, Literal, NotRequired, TypedDict, TypeVar
import urllib.parse
import uuid

__all__ = [
    "ACTIVE_RELEASE_STATUSES",
    "BLOCKED_STAGES",
    "BlockReason",
    "BlockReasonLiteral",
    "ChatRole",
    "CheckStatus",
    "CleanupAgentVerdict",
    "CleanupStatus",
    "ConfigCheckStatus",
    "DONE_STAGES",
    "DROPPABLE_STAGES",
    "GardenerProposalStatus",
    "GardenerRunStatus",
    "ModelEvalRunStatus",
    "NotificationPriority",
    "PRDict",
    "PRMergeable",
    "PRRecord",
    "PRState",
    "ReleaseDict",
    "ReleaseRecord",
    "ReleaseStatus",
    "ReleaseStatusLiteral",
    "ReviewDict",
    "ReviewFindingStatus",
    "ReviewRecord",
    "ReviewVerdict",
    "ReviewVerdictLiteral",
    "RoutineNotifyMode",
    "RoutineRunStatus",
    "RoutineScheduleKind",
    "RunDict",
    "RunOrigin",
    "RunOriginLiteral",
    "RunRecord",
    "RunState",
    "RunStateLiteral",
    "Stage",
    "StageLiteral",
    "StagingDiffVerdict",
    "TicketDict",
    "TicketRecord",
    "TicketSource",
    "TicketSourceLiteral",
    "TriggerSource",
    "VIOLATION_PREFIX",
    "WorkspaceStatus",
    "in_milestone",
    "infer_block_reason",
    "is_milestone_gid",
    "issue_ref",
    "normalize_notion_key_prefix",
    "notion_ticket_key",
    "parse_milestone_gid",
    "parse_notion_milestone_key",
    "parse_notion_page_id",
    "review_overridden",
    "run_block_reason",
    "slug",
    "sql_check_in",
    "ticket_source",
]


class Stage(StrEnum):
    CONFLICT = "conflict"
    REWORK = "rework"
    QUEUED = "queued"
    NEEDS_REPO = "needs_repo"
    UNMAPPED = "unmapped"
    WAITING_DEP = "waiting_dep"
    MILESTONE_ERROR = "milestone_error"
    NEEDS_STAGING = "needs_staging"
    MS_HOLD = "ms_hold"
    COLLECTING = "collecting"
    DISPATCHED = "dispatched"
    IN_PROGRESS = "in_progress"
    BLOCKED = "blocked"
    AGENT_DONE = "agent_done"
    PR_OPEN = "pr_open"
    REVIEWED = "reviewed"
    APPROVING = "approving"
    MILESTONE = "milestone"
    DEPLOYING = "deploying"
    STAGED = "staged"
    MERGED = "merged"
    DONE = "done"
    CLOSED = "closed"
    SKIPPED = "skipped"
    OPEN = "open"


StageLiteral = Literal[
    "conflict",
    "rework",
    "queued",
    "needs_repo",
    "unmapped",
    "waiting_dep",
    "milestone_error",
    "needs_staging",
    "ms_hold",
    "collecting",
    "dispatched",
    "in_progress",
    "blocked",
    "agent_done",
    "pr_open",
    "reviewed",
    "approving",
    "milestone",
    "deploying",
    "staged",
    "merged",
    "done",
    "closed",
    "skipped",
    "open",
]


class RunState(StrEnum):
    ACTIVE = "active"
    FINISHED = "finished"
    ABANDONED = "abandoned"


RunStateLiteral = Literal["active", "finished", "abandoned"]


class RunOrigin(StrEnum):
    DISPATCH = "dispatch"
    ADOPT = "adopt"
    MILESTONE = "milestone"


RunOriginLiteral = Literal["dispatch", "adopt", "milestone"]


class ReviewVerdict(StrEnum):
    APPROVE = "approve"
    CHANGES = "changes"
    BLOCKED = "blocked"


ReviewVerdictLiteral = Literal["approve", "changes", "blocked"]


class ReleaseStatus(StrEnum):
    REQUESTED = "requested"
    PENDING = "pending"
    RUNNING = "running"
    DEPLOYING = "deploying"
    DONE = "done"
    ABORTED = "aborted"
    FAILED = "failed"
    CANCELLED = "cancelled"
    EMPTY = "empty"


ReleaseStatusLiteral = Literal[
    "requested",
    "pending",
    "running",
    "deploying",
    "done",
    "aborted",
    "failed",
    "cancelled",
    "empty",
]


class TicketSource(StrEnum):
    ASANA = "asana"
    GITHUB = "github"
    NOTION = "notion"
    NONE = "none"


TicketSourceLiteral = Literal["asana", "github", "notion", "none"]


class BlockReason(StrEnum):
    BLOCKED = "blocked"
    PAUSED = "paused"
    VIOLATION = "violation"
    AGENT_EXIT = "agent_exit"
    AGENT_TIMEOUT = "agent_timeout"
    AGENT_LIMIT = "agent_limit"
    REWORK_CAP = "rework_cap"
    CHECK_FAIL = "check_fail"


BlockReasonLiteral = Literal[
    "blocked",
    "paused",
    "violation",
    "agent_exit",
    "agent_timeout",
    "agent_limit",
    "rework_cap",
    "check_fail",
]


class WorkspaceStatus(StrEnum):
    TODO = "todo"
    IN_PROGRESS = "in-progress"
    IN_REVIEW = "in-review"
    COMPLETED = "completed"


class PRState(StrEnum):
    OPEN = "OPEN"
    MERGED = "MERGED"
    CLOSED = "CLOSED"


class PRMergeable(StrEnum):
    MERGEABLE = "MERGEABLE"
    CONFLICTING = "CONFLICTING"


class CheckStatus(StrEnum):
    RUNNING = "running"
    PASS = "pass"
    FAIL = "fail"
    FLAKY = "flaky"
    TIMEOUT = "timeout"
    ERROR = "error"
    CI_PENDING = "ci_pending"


class NotificationPriority(StrEnum):
    URGENT = "urgent"
    ACTION = "action"
    INFO = "info"


class StagingDiffVerdict(StrEnum):
    READY = "ready"
    BUILDING = "building"
    BROKEN = "broken"
    NONE = "none"
    ERROR = "error"


class CleanupStatus(StrEnum):
    WAITING = "waiting"
    AMBIGUOUS = "ambiguous"
    KEPT = "kept"
    REMOVING = "removing"
    REMOVED = "removed"
    ERROR = "error"


class CleanupAgentVerdict(StrEnum):
    LIVE = "live"
    NOT_LIVE = "not_live"


class ConfigCheckStatus(StrEnum):
    RUNNING = "running"
    PASS = "pass"
    FAIL = "fail"
    ERROR = "error"


class ChatRole(StrEnum):
    USER = "user"
    ASSISTANT = "assistant"
    COMPACTION = "compaction"
    RESET = "reset"


class RoutineScheduleKind(StrEnum):
    INTERVAL = "interval"
    DAILY = "daily"
    WEEKLY = "weekly"
    CRON = "cron"


class RoutineNotifyMode(StrEnum):
    ALWAYS = "always"
    ON_ERROR = "on_error"
    ON_CHANGE = "on_change"
    NEVER = "never"


class RoutineRunStatus(StrEnum):
    RUNNING = "running"
    COMPLETED = "completed"
    FAILED = "failed"
    TIMEOUT = "timeout"
    STOPPED = "stopped"


class TriggerSource(StrEnum):
    SCHEDULE = "schedule"
    MANUAL = "manual"


class ReviewFindingStatus(StrEnum):
    OPEN = "open"
    ENCODED = "encoded"
    WONTFIX = "wontfix"


class GardenerRunStatus(StrEnum):
    RUNNING = "running"
    PROPOSED = "proposed"
    CREATED = "created"
    NOOP = "noop"
    SKIPPED = "skipped"
    FAILED = "failed"


class GardenerProposalStatus(StrEnum):
    PENDING = "pending"
    APPROVED = "approved"
    DISMISSED = "dismissed"


class ModelEvalRunStatus(StrEnum):
    RUNNING = "running"
    DONE = "done"
    STOPPED = "stopped"
    FAILED = "failed"


VIOLATION_PREFIX = "BLOCKED: 규칙 위반"

ACTIVE_RELEASE_STATUSES: tuple[ReleaseStatus, ...] = (
    ReleaseStatus.REQUESTED,
    ReleaseStatus.RUNNING,
    ReleaseStatus.PENDING,
    ReleaseStatus.DEPLOYING,
)

DONE_STAGES: tuple[Stage, ...] = (Stage.DONE, Stage.CLOSED)
BLOCKED_STAGES: tuple[Stage, ...] = (
    Stage.BLOCKED,
    Stage.MILESTONE_ERROR,
    Stage.NEEDS_STAGING,
)
DROPPABLE_STAGES: tuple[Stage, ...] = (
    Stage.CONFLICT,
    Stage.REWORK,
    Stage.DISPATCHED,
    Stage.IN_PROGRESS,
    Stage.BLOCKED,
    Stage.AGENT_DONE,
    Stage.PR_OPEN,
    Stage.REVIEWED,
    Stage.APPROVING,
)


def _row_get(row: Mapping[str, Any] | sqlite3.Row, key: str, default: Any = None) -> Any:
    try:
        return row[key]
    except (KeyError, IndexError):
        return default


def _opt_str(val: Any) -> str | None:
    return None if val is None else str(val)


def _opt_int(val: Any) -> int | None:
    return None if val is None else int(val)


_E = TypeVar("_E", bound=StrEnum)


def _opt_enum(enum_cls: type[_E], val: Any) -> _E | None:
    if val is None or val == "":
        return None
    if isinstance(val, enum_cls):
        return val
    try:
        return enum_cls(str(val))
    except ValueError:
        return None


@dataclass(frozen=True, slots=True)
class TicketRecord:
    gid: str
    key: str | None = None
    name: str | None = None
    url: str | None = None
    project_gid: str | None = None
    project_name: str | None = None
    section: str | None = None
    parent_gid: str | None = None
    parent_name: str | None = None
    parent_url: str | None = None
    due_on: str | None = None
    notes: str | None = None
    tags: str | None = None
    has_tag: int = 0
    deps_json: str | None = None
    open_deps: int = 0
    completed: int = 0
    assigned: int = 1
    asana_modified_at: str | None = None
    first_seen: str | None = None
    last_seen: str | None = None
    stage: Stage | None = None
    repo_override: str | None = None
    skip: int = 0
    approve_requested_at: str | None = None
    approve_error: str | None = None
    reply: str | None = None
    check_override: str | None = None
    check_override_sha: str | None = None
    review_override: str | None = None
    review_override_sha: str | None = None
    in_milestone: int | None = None
    auto_approved_sha: str | None = None
    milestone_error: str | None = None
    ms_done_at: str | None = None
    done_at: str | None = None

    @classmethod
    def from_row(cls, row: Mapping[str, Any]) -> TicketRecord:
        return cls(
            gid=str(row["gid"]),
            key=_opt_str(_row_get(row, "key")),
            name=_opt_str(_row_get(row, "name")),
            url=_opt_str(_row_get(row, "url")),
            project_gid=_opt_str(_row_get(row, "project_gid")),
            project_name=_opt_str(_row_get(row, "project_name")),
            section=_opt_str(_row_get(row, "section")),
            parent_gid=_opt_str(_row_get(row, "parent_gid")),
            parent_name=_opt_str(_row_get(row, "parent_name")),
            parent_url=_opt_str(_row_get(row, "parent_url")),
            due_on=_opt_str(_row_get(row, "due_on")),
            notes=_opt_str(_row_get(row, "notes")),
            tags=_opt_str(_row_get(row, "tags")),
            has_tag=int(_row_get(row, "has_tag") or 0),
            deps_json=_opt_str(_row_get(row, "deps_json")),
            open_deps=int(_row_get(row, "open_deps") or 0),
            completed=int(_row_get(row, "completed") or 0),
            assigned=int(1 if _row_get(row, "assigned") is None else _row_get(row, "assigned")),
            asana_modified_at=_opt_str(_row_get(row, "asana_modified_at")),
            first_seen=_opt_str(_row_get(row, "first_seen")),
            last_seen=_opt_str(_row_get(row, "last_seen")),
            stage=_opt_enum(Stage, _row_get(row, "stage")),
            repo_override=_opt_str(_row_get(row, "repo_override")),
            skip=int(_row_get(row, "skip") or 0),
            approve_requested_at=_opt_str(_row_get(row, "approve_requested_at")),
            approve_error=_opt_str(_row_get(row, "approve_error")),
            reply=_opt_str(_row_get(row, "reply")),
            check_override=_opt_str(_row_get(row, "check_override")),
            check_override_sha=_opt_str(_row_get(row, "check_override_sha")),
            review_override=_opt_str(_row_get(row, "review_override")),
            review_override_sha=_opt_str(_row_get(row, "review_override_sha")),
            in_milestone=_opt_int(_row_get(row, "in_milestone")),
            auto_approved_sha=_opt_str(_row_get(row, "auto_approved_sha")),
            milestone_error=_opt_str(_row_get(row, "milestone_error")),
            ms_done_at=_opt_str(_row_get(row, "ms_done_at")),
            done_at=_opt_str(_row_get(row, "done_at")),
        )


@dataclass(frozen=True, slots=True)
class RunRecord:
    id: int
    ticket_gid: str | None = None
    repo: str | None = None
    worktree_id: str | None = None
    worktree_name: str | None = None
    worktree_path: str | None = None
    branch: str | None = None
    terminal: str | None = None
    ws_status: WorkspaceStatus | None = None
    ws_comment: str | None = None
    block_reason: BlockReason | None = None
    state: RunState | None = None
    origin: RunOrigin | None = None
    created_at: str | None = None
    updated_at: str | None = None
    raw_json: str | None = None
    removed_at: str | None = None

    @classmethod
    def from_row(cls, row: Mapping[str, Any]) -> RunRecord:
        ws_comment = _opt_str(_row_get(row, "ws_comment"))
        reason = _opt_enum(BlockReason, _row_get(row, "block_reason"))
        if reason is None:
            reason = infer_block_reason(ws_comment)
        return cls(
            id=int(row["id"]),
            ticket_gid=_opt_str(_row_get(row, "ticket_gid")),
            repo=_opt_str(_row_get(row, "repo")),
            worktree_id=_opt_str(_row_get(row, "worktree_id")),
            worktree_name=_opt_str(_row_get(row, "worktree_name")),
            worktree_path=_opt_str(_row_get(row, "worktree_path")),
            branch=_opt_str(_row_get(row, "branch")),
            terminal=_opt_str(_row_get(row, "terminal")),
            ws_status=_opt_enum(WorkspaceStatus, _row_get(row, "ws_status")),
            ws_comment=ws_comment,
            block_reason=reason,
            state=_opt_enum(RunState, _row_get(row, "state")),
            origin=_opt_enum(RunOrigin, _row_get(row, "origin")),
            created_at=_opt_str(_row_get(row, "created_at")),
            updated_at=_opt_str(_row_get(row, "updated_at")),
            raw_json=_opt_str(_row_get(row, "raw_json")),
            removed_at=_opt_str(_row_get(row, "removed_at")),
        )


@dataclass(frozen=True, slots=True)
class PRRecord:
    url: str
    run_id: int | None = None
    ticket_gid: str | None = None
    repo: str | None = None
    github: str | None = None
    number: int | None = None
    title: str | None = None
    state: PRState | None = None
    is_draft: int | None = None
    head_sha: str | None = None
    created_at: str | None = None
    updated_at: str | None = None
    base: str | None = None
    merged_at: str | None = None
    merge_sha: str | None = None
    release_id: int | None = None
    mergeable: PRMergeable | None = None
    prod_at: str | None = None
    prod_note: str | None = None
    track_sha: str | None = None
    conflict_sha: str | None = None
    conflict_at: str | None = None

    @classmethod
    def from_row(cls, row: Mapping[str, Any]) -> PRRecord:
        return cls(
            url=str(row["url"]),
            run_id=_opt_int(_row_get(row, "run_id")),
            ticket_gid=_opt_str(_row_get(row, "ticket_gid")),
            repo=_opt_str(_row_get(row, "repo")),
            github=_opt_str(_row_get(row, "github")),
            number=_opt_int(_row_get(row, "number")),
            title=_opt_str(_row_get(row, "title")),
            state=_opt_enum(PRState, _row_get(row, "state")),
            is_draft=_opt_int(_row_get(row, "is_draft")),
            head_sha=_opt_str(_row_get(row, "head_sha")),
            created_at=_opt_str(_row_get(row, "created_at")),
            updated_at=_opt_str(_row_get(row, "updated_at")),
            base=_opt_str(_row_get(row, "base")),
            merged_at=_opt_str(_row_get(row, "merged_at")),
            merge_sha=_opt_str(_row_get(row, "merge_sha")),
            release_id=_opt_int(_row_get(row, "release_id")),
            mergeable=_opt_enum(PRMergeable, _row_get(row, "mergeable")),
            prod_at=_opt_str(_row_get(row, "prod_at")),
            prod_note=_opt_str(_row_get(row, "prod_note")),
            track_sha=_opt_str(_row_get(row, "track_sha")),
            conflict_sha=_opt_str(_row_get(row, "conflict_sha")),
            conflict_at=_opt_str(_row_get(row, "conflict_at")),
        )


@dataclass(frozen=True, slots=True)
class ReviewRecord:
    id: int
    pr_url: str | None = None
    ticket_gid: str | None = None
    head_sha: str | None = None
    verdict: ReviewVerdict | None = None
    summary: str | None = None
    body: str | None = None
    comment_url: str | None = None
    posted: int = 0
    created_at: str | None = None
    rework_at: str | None = None
    source: str | None = None
    manual: int | None = None
    agent_log: str | None = None

    @classmethod
    def from_row(cls, row: Mapping[str, Any]) -> ReviewRecord:
        return cls(
            id=int(row["id"]),
            pr_url=_opt_str(_row_get(row, "pr_url")),
            ticket_gid=_opt_str(_row_get(row, "ticket_gid")),
            head_sha=_opt_str(_row_get(row, "head_sha")),
            verdict=_opt_enum(ReviewVerdict, _row_get(row, "verdict")),
            summary=_opt_str(_row_get(row, "summary")),
            body=_opt_str(_row_get(row, "body")),
            comment_url=_opt_str(_row_get(row, "comment_url")),
            posted=int(_row_get(row, "posted") or 0),
            created_at=_opt_str(_row_get(row, "created_at")),
            rework_at=_opt_str(_row_get(row, "rework_at")),
            source=_opt_str(_row_get(row, "source")),
            manual=_opt_int(_row_get(row, "manual")),
            agent_log=_opt_str(_row_get(row, "agent_log")),
        )


@dataclass(frozen=True, slots=True)
class ReleaseRecord:
    id: int
    day: str | None = None
    repo: str | None = None
    github: str | None = None
    status: ReleaseStatus | None = None
    reason: str | None = None
    prs_json: str | None = None
    release_pr_url: str | None = None
    merge_sha: str | None = None
    started_at: str | None = None
    merged_at: str | None = None
    finished_at: str | None = None
    mode: str | None = None
    ticket_gid: str | None = None
    step: str | None = None
    state_json: str | None = None
    version: str | None = None
    requested_at: str | None = None
    lock_until: str | None = None

    @classmethod
    def from_row(cls, row: Mapping[str, Any]) -> ReleaseRecord:
        return cls(
            id=int(row["id"]),
            day=_opt_str(_row_get(row, "day")),
            repo=_opt_str(_row_get(row, "repo")),
            github=_opt_str(_row_get(row, "github")),
            status=_opt_enum(ReleaseStatus, _row_get(row, "status")),
            reason=_opt_str(_row_get(row, "reason")),
            prs_json=_opt_str(_row_get(row, "prs_json")),
            release_pr_url=_opt_str(_row_get(row, "release_pr_url")),
            merge_sha=_opt_str(_row_get(row, "merge_sha")),
            started_at=_opt_str(_row_get(row, "started_at")),
            merged_at=_opt_str(_row_get(row, "merged_at")),
            finished_at=_opt_str(_row_get(row, "finished_at")),
            mode=_opt_str(_row_get(row, "mode")),
            ticket_gid=_opt_str(_row_get(row, "ticket_gid")),
            step=_opt_str(_row_get(row, "step")),
            state_json=_opt_str(_row_get(row, "state_json")),
            version=_opt_str(_row_get(row, "version")),
            requested_at=_opt_str(_row_get(row, "requested_at")),
            lock_until=_opt_str(_row_get(row, "lock_until")),
        )


class TicketDict(TypedDict):
    gid: str
    key: NotRequired[str | None]
    name: NotRequired[str | None]
    url: NotRequired[str | None]
    project_gid: NotRequired[str | None]
    project_name: NotRequired[str | None]
    section: NotRequired[str | None]
    parent_gid: NotRequired[str | None]
    parent_name: NotRequired[str | None]
    parent_url: NotRequired[str | None]
    due_on: NotRequired[str | None]
    notes: NotRequired[str | None]
    tags: NotRequired[str | None]
    has_tag: NotRequired[int]
    deps_json: NotRequired[str | None]
    open_deps: NotRequired[int]
    completed: NotRequired[int]
    assigned: NotRequired[int]
    asana_modified_at: NotRequired[str | None]
    first_seen: NotRequired[str | None]
    last_seen: NotRequired[str | None]
    stage: NotRequired[StageLiteral | str | None]
    repo_override: NotRequired[str | None]
    skip: NotRequired[int]
    approve_requested_at: NotRequired[str | None]
    approve_error: NotRequired[str | None]
    reply: NotRequired[str | None]
    check_override: NotRequired[str | None]
    check_override_sha: NotRequired[str | None]
    review_override: NotRequired[str | None]
    review_override_sha: NotRequired[str | None]
    in_milestone: NotRequired[int | None]
    auto_approved_sha: NotRequired[str | None]
    milestone_error: NotRequired[str | None]
    ms_done_at: NotRequired[str | None]
    done_at: NotRequired[str | None]


class RunDict(TypedDict):
    id: int
    ticket_gid: NotRequired[str | None]
    repo: NotRequired[str | None]
    worktree_id: NotRequired[str | None]
    worktree_name: NotRequired[str | None]
    worktree_path: NotRequired[str | None]
    branch: NotRequired[str | None]
    terminal: NotRequired[str | None]
    ws_status: NotRequired[str | None]
    ws_comment: NotRequired[str | None]
    block_reason: NotRequired[BlockReasonLiteral | str | None]
    state: NotRequired[RunStateLiteral | str | None]
    origin: NotRequired[RunOriginLiteral | str | None]
    created_at: NotRequired[str | None]
    updated_at: NotRequired[str | None]
    raw_json: NotRequired[str | None]
    removed_at: NotRequired[str | None]


class PRDict(TypedDict):
    url: str
    run_id: NotRequired[int | None]
    ticket_gid: NotRequired[str | None]
    repo: NotRequired[str | None]
    github: NotRequired[str | None]
    number: NotRequired[int | None]
    title: NotRequired[str | None]
    state: NotRequired[str | None]
    is_draft: NotRequired[int | None]
    head_sha: NotRequired[str | None]
    created_at: NotRequired[str | None]
    updated_at: NotRequired[str | None]
    base: NotRequired[str | None]
    merged_at: NotRequired[str | None]
    merge_sha: NotRequired[str | None]
    release_id: NotRequired[int | None]
    mergeable: NotRequired[str | None]
    prod_at: NotRequired[str | None]
    prod_note: NotRequired[str | None]
    track_sha: NotRequired[str | None]
    conflict_sha: NotRequired[str | None]
    conflict_at: NotRequired[str | None]


class ReviewDict(TypedDict):
    id: int
    pr_url: NotRequired[str | None]
    ticket_gid: NotRequired[str | None]
    head_sha: NotRequired[str | None]
    verdict: NotRequired[ReviewVerdictLiteral | str | None]
    summary: NotRequired[str | None]
    body: NotRequired[str | None]
    comment_url: NotRequired[str | None]
    posted: NotRequired[int]
    created_at: NotRequired[str | None]
    rework_at: NotRequired[str | None]
    source: NotRequired[str | None]
    manual: NotRequired[int | None]
    agent_log: NotRequired[str | None]


class ReleaseDict(TypedDict):
    id: int
    day: NotRequired[str | None]
    repo: NotRequired[str | None]
    github: NotRequired[str | None]
    status: NotRequired[ReleaseStatusLiteral | str | None]
    reason: NotRequired[str | None]
    prs_json: NotRequired[str | None]
    release_pr_url: NotRequired[str | None]
    merge_sha: NotRequired[str | None]
    started_at: NotRequired[str | None]
    merged_at: NotRequired[str | None]
    finished_at: NotRequired[str | None]
    mode: NotRequired[str | None]
    ticket_gid: NotRequired[str | None]
    step: NotRequired[str | None]
    state_json: NotRequired[str | None]
    version: NotRequired[str | None]
    requested_at: NotRequired[str | None]
    lock_until: NotRequired[str | None]


def is_milestone_gid(gid: str | None) -> bool:
    return bool(gid) and gid.startswith("ms:")


def parse_milestone_gid(gid: str) -> tuple[str, str]:
    parent, repo = gid.removeprefix("ms:").rsplit(":", 1)
    return parent, repo


def in_milestone(t: Mapping[str, Any] | sqlite3.Row) -> bool:
    return bool(_row_get(t, "parent_gid")) and bool(_row_get(t, "in_milestone"))


def issue_ref(gid: str) -> tuple[str, str] | None:
    """GitHub issue tickets have gid 'gh:<owner/repo>#<number>'."""
    if not gid.startswith("gh:"):
        return None
    gh, num = gid[3:].rsplit("#", 1)
    return gh, num


NOTION_KEY_PREFIX_MAX_LEN = 16
_NOTION_UUID_RE = re.compile(
    r"(?:^|[-/])([0-9a-fA-F]{32}|[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12})$"
)
_NOTION_LEGACY_MS_KEY_RE = re.compile(r"^NT-([0-9a-fA-F]{32})-([a-zA-Z0-9_.-]+)$", re.I)


def notion_ticket_key(page_id: str) -> str:
    return "NT-" + page_id.replace("-", "")


def normalize_notion_key_prefix(project_id: str | None, *, default: str = "NT") -> str:
    cleaned = re.sub(r"[^A-Za-z0-9]+", "", (project_id or "")).upper()[:NOTION_KEY_PREFIX_MAX_LEN]
    return cleaned or default


def parse_notion_page_id(ref: str | None) -> str | None:
    """Extract a canonical Notion page UUID from NT-..., notion:..., bare UUID, or Notion page URL."""
    text = (ref or "").strip()
    if not text:
        return None
    parsed = urllib.parse.urlparse(text)
    host = (parsed.hostname or "").lower()
    if parsed.scheme in ("http", "https", "notion") and (
        host == "notion.so" or host.endswith(".notion.so") or host == "notion.site" or host.endswith(".notion.site")
    ):
        for value in urllib.parse.parse_qs(parsed.query).get("p", ()):
            try:
                return str(uuid.UUID(value))
            except ValueError:
                pass
        segment = parsed.path.rstrip("/").rsplit("/", 1)[-1]
        if match := _NOTION_UUID_RE.search(segment):
            try:
                return str(uuid.UUID(match.group(1)))
            except ValueError:
                pass
        return None
    raw = text[3:] if text[:3].upper() == "NT-" else text.removeprefix("notion:")
    if len(raw) in (32, 36):
        try:
            return str(uuid.UUID(raw))
        except ValueError:
            pass
    return None


def parse_notion_milestone_key(ref: str | None) -> tuple[str, str] | None:
    """Extract (canonical page UUID, repo) from a legacy NT-<32hex>-<repo> milestone ticket key."""
    text = (ref or "").strip()
    if match := _NOTION_LEGACY_MS_KEY_RE.fullmatch(text):
        return str(uuid.UUID(match.group(1))), match.group(2)
    return None


def slug(s: str) -> str:
    if s.startswith("ms:gh:"):
        _, repo = parse_milestone_gid(s)
        return f"ms-{slug(repo)[:14]}-{hashlib.sha256(s.encode()).hexdigest()[:16]}"
    if match := re.fullmatch(r"NT-[0-9a-f]{32}-([a-zA-Z0-9_.-]+)", s):
        # Notion milestone keys share a 35-character parent prefix. Keep worktree names distinct at the 40-char limit.
        return f"ms-{match[1][:14].lower()}-{hashlib.sha256(s.encode()).hexdigest()[:16]}"
    return re.sub(r"[^a-z0-9]+", "-", s.lower()).strip("-")[:40]


def review_overridden(t: Mapping[str, Any] | sqlite3.Row, pr: Mapping[str, Any] | sqlite3.Row) -> bool:
    """The owner approved this head despite an AI 'blocked'/'changes' verdict, with a reason (TP-99; that commit only)."""
    override = _row_get(t, "review_override")
    return bool(override and _row_get(t, "review_override_sha") == _row_get(pr, "head_sha"))


def ticket_source(gid: str | None, *, unwrap_milestone: bool = False) -> TicketSource:
    if not gid:
        return TicketSource.NONE
    raw = gid[3:] if unwrap_milestone and gid.startswith("ms:") else gid
    if raw.startswith("notion:"):
        return TicketSource.NOTION
    if raw.startswith("gh:"):
        return TicketSource.GITHUB
    if raw.startswith("ms:"):
        return TicketSource.NONE
    return TicketSource.ASANA


def infer_block_reason(ws_comment: str | None) -> BlockReason | None:
    if not ws_comment:
        return None
    text = ws_comment.strip()
    if not text:
        return None
    upper = text.upper()
    if text.startswith(VIOLATION_PREFIX) or upper.startswith("[VIOLATION]"):
        return BlockReason.VIOLATION
    if upper.startswith("BLOCKED"):
        if "agent stopped after " in text and "agent_max_min" in text:
            return BlockReason.AGENT_TIMEOUT
        if "agent stopped after exceeding " in text and ("agent_max_tool_calls" in text or "agent_max_tokens" in text):
            return BlockReason.AGENT_LIMIT
        if "agent exited (code " in text:
            return BlockReason.AGENT_EXIT
        if "계속 / 방향 변경 / 그만두기?" in text:
            return BlockReason.REWORK_CAP
        if "tp 검사가 계속 실패해요" in text:
            return BlockReason.CHECK_FAIL
        return BlockReason.BLOCKED
    return None


def run_block_reason(run: Mapping[str, Any] | RunRecord | None) -> BlockReason | None:
    if run is None:
        return None
    if isinstance(run, RunRecord):
        return run.block_reason
    raw_reason = _row_get(run, "block_reason")
    if raw_reason is not None and raw_reason != "":
        return _opt_enum(BlockReason, raw_reason)
    return infer_block_reason(_opt_str(_row_get(run, "ws_comment")))


def sql_check_in(
    column: str,
    enum_cls: type[StrEnum],
    *,
    nullable: bool = True,
    extra: tuple[str, ...] = (),
) -> str:
    values = [member.value for member in enum_cls] + list(extra)
    quoted = ", ".join(f"'{v}'" for v in values)
    if nullable:
        return f"CHECK ({column} IS NULL OR {column} IN ({quoted}))"
    return f"CHECK ({column} IN ({quoted}))"
