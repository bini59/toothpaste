"""Formal transition tables and lightweight BFS model checker for ticket-pilot state machines."""
from __future__ import annotations

from collections import deque
from collections.abc import Callable, Iterable, Sequence
from dataclasses import dataclass, replace
from typing import Literal, TypeVar

from .domain import DROPPABLE_STAGES, ReleaseStatus, Stage

__all__ = [
    "DeployCompletionState",
    "InvariantViolation",
    "ModelCheckResult",
    "RELEASE_STATUS_TRANSITIONS",
    "TERMINAL_RELEASE_STATUSES",
    "TICKET_STAGE_TRANSITIONS",
    "TicketLifecycleState",
    "bfs_model_check",
    "check_deploy_completion_model",
    "check_no_unbounded_rework_loop",
    "check_ticket_lifecycle_model",
    "check_transition_table_completeness",
    "deploy_initial_states",
    "deploy_transitions",
    "find_unreachable_states",
    "has_cycle_on_states",
    "is_allowed_release_transition",
    "is_allowed_stage_transition",
    "ticket_initial_states",
    "ticket_transitions",
]

_S = TypeVar("_S")
_E = TypeVar("_E", Stage, ReleaseStatus)

TERMINAL_RELEASE_STATUSES: frozenset[ReleaseStatus] = frozenset({
    ReleaseStatus.DONE,
    ReleaseStatus.ABORTED,
    ReleaseStatus.FAILED,
    ReleaseStatus.CANCELLED,
    ReleaseStatus.EMPTY,
})

# Declarative pipeline transition table for ticket stages (excluding manual out-of-band source close).
TICKET_STAGE_TRANSITIONS: dict[Stage, frozenset[Stage]] = {
    Stage.OPEN: frozenset({
        Stage.UNMAPPED,
        Stage.NEEDS_REPO,
        Stage.WAITING_DEP,
        Stage.MILESTONE_ERROR,
        Stage.NEEDS_STAGING,
        Stage.QUEUED,
        Stage.CLOSED,
        Stage.SKIPPED,
    }),
    Stage.UNMAPPED: frozenset({
        Stage.OPEN,
        Stage.NEEDS_REPO,
        Stage.WAITING_DEP,
        Stage.MILESTONE_ERROR,
        Stage.NEEDS_STAGING,
        Stage.QUEUED,
        Stage.CLOSED,
        Stage.SKIPPED,
    }),
    Stage.NEEDS_REPO: frozenset({
        Stage.OPEN,
        Stage.UNMAPPED,
        Stage.WAITING_DEP,
        Stage.MILESTONE_ERROR,
        Stage.NEEDS_STAGING,
        Stage.QUEUED,
        Stage.CLOSED,
        Stage.SKIPPED,
    }),
    Stage.WAITING_DEP: frozenset({
        Stage.OPEN,
        Stage.UNMAPPED,
        Stage.NEEDS_REPO,
        Stage.MILESTONE_ERROR,
        Stage.NEEDS_STAGING,
        Stage.QUEUED,
        Stage.CLOSED,
        Stage.SKIPPED,
    }),
    Stage.MILESTONE_ERROR: frozenset({
        Stage.OPEN,
        Stage.UNMAPPED,
        Stage.NEEDS_REPO,
        Stage.WAITING_DEP,
        Stage.NEEDS_STAGING,
        Stage.QUEUED,
        Stage.CLOSED,
        Stage.SKIPPED,
    }),
    Stage.NEEDS_STAGING: frozenset({
        Stage.OPEN,
        Stage.UNMAPPED,
        Stage.NEEDS_REPO,
        Stage.WAITING_DEP,
        Stage.MILESTONE_ERROR,
        Stage.QUEUED,
        Stage.CLOSED,
        Stage.SKIPPED,
    }),
    Stage.QUEUED: frozenset({
        Stage.OPEN,
        Stage.UNMAPPED,
        Stage.NEEDS_REPO,
        Stage.WAITING_DEP,
        Stage.MILESTONE_ERROR,
        Stage.NEEDS_STAGING,
        Stage.DISPATCHED,
        Stage.IN_PROGRESS,
        Stage.BLOCKED,
        Stage.CLOSED,
        Stage.SKIPPED,
    }),
    Stage.DISPATCHED: frozenset({
        Stage.IN_PROGRESS,
        Stage.BLOCKED,
        Stage.AGENT_DONE,
        Stage.PR_OPEN,
        Stage.CONFLICT,
        Stage.REWORK,
        Stage.REVIEWED,
        Stage.APPROVING,
        Stage.CLOSED,
        Stage.SKIPPED,
    }),
    Stage.IN_PROGRESS: frozenset({
        Stage.DISPATCHED,
        Stage.BLOCKED,
        Stage.AGENT_DONE,
        Stage.PR_OPEN,
        Stage.CONFLICT,
        Stage.REWORK,
        Stage.REVIEWED,
        Stage.DEPLOYING,
        Stage.CLOSED,
        Stage.SKIPPED,
    }),
    Stage.BLOCKED: frozenset({
        Stage.IN_PROGRESS,
        Stage.AGENT_DONE,
        Stage.PR_OPEN,
        Stage.REVIEWED,
        Stage.CLOSED,
        Stage.SKIPPED,
    }),
    Stage.AGENT_DONE: frozenset({
        Stage.IN_PROGRESS,
        Stage.BLOCKED,
        Stage.PR_OPEN,
        Stage.CONFLICT,
        Stage.REWORK,
        Stage.REVIEWED,
        Stage.DEPLOYING,
        Stage.CLOSED,
        Stage.SKIPPED,
    }),
    Stage.PR_OPEN: frozenset({
        Stage.IN_PROGRESS,
        Stage.BLOCKED,
        Stage.CONFLICT,
        Stage.REWORK,
        Stage.REVIEWED,
        Stage.COLLECTING,
        Stage.MS_HOLD,
        Stage.CLOSED,
        Stage.SKIPPED,
    }),
    Stage.CONFLICT: frozenset({
        Stage.IN_PROGRESS,
        Stage.BLOCKED,
        Stage.PR_OPEN,
        Stage.CLOSED,
        Stage.SKIPPED,
    }),
    Stage.REWORK: frozenset({
        Stage.IN_PROGRESS,
        Stage.BLOCKED,
        Stage.AGENT_DONE,
        Stage.PR_OPEN,
        Stage.CONFLICT,
        Stage.REVIEWED,
        Stage.CLOSED,
        Stage.SKIPPED,
    }),
    Stage.REVIEWED: frozenset({
        Stage.IN_PROGRESS,
        Stage.BLOCKED,
        Stage.CONFLICT,
        Stage.REWORK,
        Stage.APPROVING,
        Stage.DEPLOYING,
        Stage.COLLECTING,
        Stage.MS_HOLD,
        Stage.CLOSED,
        Stage.SKIPPED,
    }),
    Stage.APPROVING: frozenset({
        Stage.IN_PROGRESS,
        Stage.BLOCKED,
        Stage.CONFLICT,
        Stage.REWORK,
        Stage.REVIEWED,
        Stage.MILESTONE,
        Stage.STAGED,
        Stage.MERGED,
        Stage.DEPLOYING,
        Stage.CLOSED,
        Stage.SKIPPED,
    }),
    Stage.MILESTONE: frozenset({
        Stage.DEPLOYING,
        Stage.STAGED,
        Stage.MERGED,
        Stage.DONE,
    }),
    Stage.COLLECTING: frozenset({
        Stage.MS_HOLD,
        Stage.IN_PROGRESS,
        Stage.BLOCKED,
        Stage.PR_OPEN,
        Stage.CONFLICT,
        Stage.REWORK,
        Stage.REVIEWED,
        Stage.APPROVING,
        Stage.CLOSED,
        Stage.SKIPPED,
        Stage.DONE,
    }),
    Stage.MS_HOLD: frozenset({
        Stage.COLLECTING,
        Stage.IN_PROGRESS,
        Stage.BLOCKED,
        Stage.PR_OPEN,
        Stage.CONFLICT,
        Stage.REWORK,
        Stage.REVIEWED,
        Stage.APPROVING,
        Stage.CLOSED,
        Stage.SKIPPED,
        Stage.DONE,
    }),
    Stage.STAGED: frozenset({
        Stage.DEPLOYING,
        Stage.DONE,
        Stage.COLLECTING,
        Stage.MS_HOLD,
    }),
    Stage.MERGED: frozenset({
        Stage.DEPLOYING,
        Stage.DONE,
        Stage.COLLECTING,
        Stage.MS_HOLD,
    }),
    Stage.DEPLOYING: frozenset({
        Stage.DONE,
        Stage.STAGED,
        Stage.MERGED,
        Stage.PR_OPEN,
        Stage.CONFLICT,
        Stage.BLOCKED,
        Stage.REVIEWED,
        Stage.MILESTONE,
        Stage.CLOSED,
    }),
    Stage.DONE: frozenset({
        Stage.COLLECTING,
        Stage.MS_HOLD,
    }),
    Stage.CLOSED: frozenset({
        Stage.OPEN,
        Stage.QUEUED,
        Stage.SKIPPED,
    }),
    Stage.SKIPPED: frozenset({
        Stage.OPEN,
        Stage.QUEUED,
        Stage.UNMAPPED,
        Stage.NEEDS_REPO,
        Stage.WAITING_DEP,
        Stage.MILESTONE_ERROR,
        Stage.NEEDS_STAGING,
        Stage.COLLECTING,
        Stage.MS_HOLD,
        Stage.CLOSED,
    }),
}

RELEASE_STATUS_TRANSITIONS: dict[ReleaseStatus, frozenset[ReleaseStatus]] = {
    ReleaseStatus.REQUESTED: frozenset({
        ReleaseStatus.RUNNING,
        ReleaseStatus.DEPLOYING,
        ReleaseStatus.DONE,
        ReleaseStatus.ABORTED,
        ReleaseStatus.FAILED,
        ReleaseStatus.CANCELLED,
    }),
    ReleaseStatus.PENDING: frozenset({
        ReleaseStatus.DEPLOYING,
        ReleaseStatus.ABORTED,
        ReleaseStatus.FAILED,
        ReleaseStatus.CANCELLED,
    }),
    ReleaseStatus.RUNNING: frozenset({
        ReleaseStatus.DEPLOYING,
        ReleaseStatus.FAILED,
    }),
    ReleaseStatus.DEPLOYING: frozenset({
        ReleaseStatus.DONE,
        ReleaseStatus.FAILED,
    }),
    ReleaseStatus.DONE: frozenset(),
    ReleaseStatus.ABORTED: frozenset(),
    ReleaseStatus.FAILED: frozenset(),
    ReleaseStatus.CANCELLED: frozenset(),
    ReleaseStatus.EMPTY: frozenset(),
}


def check_transition_table_completeness() -> list[str]:
    """Verify that Stage and ReleaseStatus transition tables cover every enum member and reference no unknowns."""
    errors: list[str] = []
    stage_set = set(Stage)
    if set(TICKET_STAGE_TRANSITIONS) != stage_set:
        missing = sorted(s.value for s in stage_set - set(TICKET_STAGE_TRANSITIONS))
        extra = sorted(str(s) for s in set(TICKET_STAGE_TRANSITIONS) - stage_set)
        errors.append(f"TICKET_STAGE_TRANSITIONS key mismatch: missing={missing}, extra={extra}")
    for src, targets in TICKET_STAGE_TRANSITIONS.items():
        unknown = targets - stage_set
        if unknown:
            errors.append(f"TICKET_STAGE_TRANSITIONS[{src.value}] has unknown targets: {sorted(map(str, unknown))}")

    release_set = set(ReleaseStatus)
    if set(RELEASE_STATUS_TRANSITIONS) != release_set:
        missing = sorted(s.value for s in release_set - set(RELEASE_STATUS_TRANSITIONS))
        extra = sorted(str(s) for s in set(RELEASE_STATUS_TRANSITIONS) - release_set)
        errors.append(f"RELEASE_STATUS_TRANSITIONS key mismatch: missing={missing}, extra={extra}")
    for src, targets in RELEASE_STATUS_TRANSITIONS.items():
        unknown = targets - release_set
        if unknown:
            errors.append(f"RELEASE_STATUS_TRANSITIONS[{src.value}] has unknown targets: {sorted(map(str, unknown))}")
        if src in TERMINAL_RELEASE_STATUSES and targets:
            errors.append(f"terminal release status {src.value} must have empty transitions, got {sorted(map(str, targets))}")
    return errors


def is_allowed_stage_transition(src: Stage, dst: Stage, *, allow_self: bool = True) -> bool:
    if allow_self and src == dst:
        return True
    return dst in TICKET_STAGE_TRANSITIONS.get(src, frozenset())


def is_allowed_release_transition(src: ReleaseStatus, dst: ReleaseStatus, *, allow_self: bool = True) -> bool:
    if allow_self and src == dst:
        return True
    return dst in RELEASE_STATUS_TRANSITIONS.get(src, frozenset())


def find_unreachable_states(
    table: dict[_E, frozenset[_E]],
    initial: Iterable[_E],
) -> frozenset[_E]:
    """Return all states in `table` unreachable from `initial` via directed BFS."""
    seen: set[_E] = set(initial)
    queue: deque[_E] = deque(seen)
    while queue:
        cur = queue.popleft()
        for nxt in table.get(cur, frozenset()):
            if nxt not in seen:
                seen.add(nxt)
                queue.append(nxt)
    return frozenset(set(table) - seen)


@dataclass(frozen=True, slots=True)
class InvariantViolation:
    invariant: str
    message: str
    trace: tuple[tuple[str, str], ...]


@dataclass(frozen=True, slots=True)
class ModelCheckResult:
    states_explored: int
    transitions_explored: int
    max_depth: int
    reachable_labels: frozenset[str]
    violations: tuple[InvariantViolation, ...]
    deadlocks: tuple[str, ...]


def _build_trace(
    state: _S,
    parents: dict[_S, tuple[_S | None, str]],
) -> tuple[tuple[str, str], ...]:
    chain: list[tuple[str, str]] = []
    cur: _S | None = state
    while cur is not None:
        prev, action = parents[cur]
        chain.append((action, repr(cur)))
        cur = prev
    chain.reverse()
    return tuple(chain)


def bfs_model_check(
    initial_states: Sequence[_S],
    step_fn: Callable[[_S], Iterable[tuple[str, _S]]],
    invariants: Sequence[tuple[str, Callable[[_S], str | None]]],
    *,
    label_fn: Callable[[_S], str] | None = None,
    is_terminal: Callable[[_S], bool] | None = None,
    check_deadlocks: bool = False,
    max_states: int = 50_000,
) -> ModelCheckResult:
    """Explore all states reachable from `initial_states` using BFS and check state invariants."""
    visited: dict[_S, int] = {}
    parents: dict[_S, tuple[_S | None, str]] = {}
    queue: deque[_S] = deque()
    labels: set[str] = set()
    violations: list[InvariantViolation] = []
    deadlocks: list[str] = []
    transitions_explored = 0
    max_depth = 0

    for init in initial_states:
        if init not in visited:
            visited[init] = 0
            parents[init] = (None, "init")
            queue.append(init)
            if label_fn is not None:
                labels.add(label_fn(init))

    while queue:
        cur = queue.popleft()
        depth = visited[cur]
        if depth > max_depth:
            max_depth = depth

        for inv_name, check_fn in invariants:
            err = check_fn(cur)
            if err is not None:
                violations.append(
                    InvariantViolation(
                        invariant=inv_name,
                        message=err,
                        trace=_build_trace(cur, parents),
                    )
                )

        successors = list(step_fn(cur))
        if check_deadlocks and not successors and (is_terminal is None or not is_terminal(cur)):
            deadlocks.append(repr(cur))

        for action, nxt in successors:
            transitions_explored += 1
            if nxt not in visited:
                if len(visited) >= max_states:
                    raise RuntimeError(f"bfs_model_check exceeded max_states={max_states}")
                visited[nxt] = depth + 1
                parents[nxt] = (cur, action)
                queue.append(nxt)
                if label_fn is not None:
                    labels.add(label_fn(nxt))

    return ModelCheckResult(
        states_explored=len(visited),
        transitions_explored=transitions_explored,
        max_depth=max_depth,
        reachable_labels=frozenset(labels),
        violations=tuple(violations),
        deadlocks=tuple(deadlocks),
    )


def has_cycle_on_states(
    initial_states: Sequence[_S],
    step_fn: Callable[[_S], Iterable[tuple[str, _S]]],
    *,
    node_filter: Callable[[_S], bool] | None = None,
    max_states: int = 50_000,
) -> tuple[str, ...] | None:
    """Return a witness cycle containing at least one state matching `node_filter`, or None."""
    nodes: dict[_S, int] = {}
    adj: dict[int, list[tuple[str, int]]] = {}
    state_by_id: list[_S] = []
    queue: deque[_S] = deque()

    def intern(s: _S) -> int:
        idx = nodes.get(s)
        if idx is None:
            if len(nodes) >= max_states:
                raise RuntimeError(f"has_cycle_on_states exceeded max_states={max_states}")
            idx = len(state_by_id)
            nodes[s] = idx
            state_by_id.append(s)
            adj[idx] = []
            queue.append(s)
        return idx

    for init in initial_states:
        intern(init)

    while queue:
        cur = queue.popleft()
        cur_id = nodes[cur]
        for action, nxt in step_fn(cur):
            nxt_id = intern(nxt)
            adj[cur_id].append((action, nxt_id))

    # Iterative Tarjan SCC to avoid recursion depth limits on deep state spaces.
    index_counter = 0
    indices: dict[int, int] = {}
    lowlink: dict[int, int] = {}
    on_stack: set[int] = set()
    stack: list[int] = []
    sccs: list[list[int]] = []

    for start in range(len(state_by_id)):
        if start in indices:
            continue
        call_stack: list[tuple[int, int]] = [(start, 0)]
        indices[start] = index_counter
        lowlink[start] = index_counter
        index_counter += 1
        stack.append(start)
        on_stack.add(start)

        while call_stack:
            v, edge_i = call_stack[-1]
            edges = adj[v]
            if edge_i < len(edges):
                call_stack[-1] = (v, edge_i + 1)
                _, w = edges[edge_i]
                if w not in indices:
                    indices[w] = index_counter
                    lowlink[w] = index_counter
                    index_counter += 1
                    stack.append(w)
                    on_stack.add(w)
                    call_stack.append((w, 0))
                elif w in on_stack:
                    if indices[w] < lowlink[v]:
                        lowlink[v] = indices[w]
            else:
                call_stack.pop()
                if call_stack:
                    parent = call_stack[-1][0]
                    if lowlink[v] < lowlink[parent]:
                        lowlink[parent] = lowlink[v]
                if lowlink[v] == indices[v]:
                    comp: list[int] = []
                    while True:
                        w = stack.pop()
                        on_stack.remove(w)
                        comp.append(w)
                        if w == v:
                            break
                    sccs.append(comp)

    for comp in sccs:
        has_cycle = len(comp) > 1 or any(nxt == comp[0] for _, nxt in adj[comp[0]])
        if not has_cycle:
            continue
        if node_filter is None or any(node_filter(state_by_id[i]) for i in comp):
            return tuple(repr(state_by_id[i]) for i in comp)
    return None


# ---------------------------------------------------------------- Model A: Ticket lifecycle


@dataclass(frozen=True, slots=True)
class TicketLifecycleState:
    kind: Literal["standard", "subtask", "milestone"]
    stage: Stage
    rework_rounds: int
    rework_cap: int
    owner_unblock_budget: int
    prod_verified: bool
    automated_completed: bool
    active_deploy: bool
    has_open_pr: bool
    pr_merged_to: Literal["none", "milestone", "staging", "prod"]
    review_verdict: Literal["none", "approve", "changes", "blocked"]
    conflict: bool
    subtasks_busy: bool = False
    ms_done: bool = False


def ticket_initial_states(
    *,
    rework_cap: int = 2,
    owner_unblock_budget: int = 1,
) -> tuple[TicketLifecycleState, ...]:
    return (
        TicketLifecycleState(
            kind="standard",
            stage=Stage.OPEN,
            rework_rounds=0,
            rework_cap=rework_cap,
            owner_unblock_budget=owner_unblock_budget,
            prod_verified=False,
            automated_completed=False,
            active_deploy=False,
            has_open_pr=False,
            pr_merged_to="none",
            review_verdict="none",
            conflict=False,
        ),
        TicketLifecycleState(
            kind="subtask",
            stage=Stage.OPEN,
            rework_rounds=0,
            rework_cap=rework_cap,
            owner_unblock_budget=owner_unblock_budget,
            prod_verified=False,
            automated_completed=False,
            active_deploy=False,
            has_open_pr=False,
            pr_merged_to="none",
            review_verdict="none",
            conflict=False,
        ),
        TicketLifecycleState(
            kind="milestone",
            stage=Stage.COLLECTING,
            rework_rounds=0,
            rework_cap=rework_cap,
            owner_unblock_budget=owner_unblock_budget,
            prod_verified=False,
            automated_completed=False,
            active_deploy=False,
            has_open_pr=False,
            pr_merged_to="none",
            review_verdict="none",
            conflict=False,
            subtasks_busy=True,
            ms_done=False,
        ),
    )


def ticket_transitions(s: TicketLifecycleState) -> list[tuple[str, TicketLifecycleState]]:
    """Symbolic transition relation faithfully abstracting compute_stage, tick, dispatch, review, release, and track."""
    out: list[tuple[str, TicketLifecycleState]] = []
    st = s.stage

    if st in (Stage.DONE, Stage.CLOSED, Stage.SKIPPED):
        return out

    if st == Stage.OPEN:
        for target, action in (
            (Stage.UNMAPPED, "sync:unmapped"),
            (Stage.NEEDS_REPO, "sync:needs_repo"),
            (Stage.WAITING_DEP, "sync:waiting_dep"),
            (Stage.MILESTONE_ERROR, "sync:milestone_error"),
            (Stage.NEEDS_STAGING, "sync:needs_staging"),
            (Stage.QUEUED, "sync:queued"),
            (Stage.CLOSED, "sync:unassigned"),
            (Stage.SKIPPED, "owner:skip"),
        ):
            out.append((action, replace(s, stage=target)))
        return out

    if st in (Stage.UNMAPPED, Stage.NEEDS_REPO, Stage.WAITING_DEP, Stage.MILESTONE_ERROR, Stage.NEEDS_STAGING):
        out.append(("config:resolved", replace(s, stage=Stage.QUEUED)))
        out.append(("owner:skip", replace(s, stage=Stage.SKIPPED)))
        out.append(("sync:unassigned", replace(s, stage=Stage.CLOSED)))
        return out

    if st == Stage.QUEUED:
        out.append(("dispatch:start", replace(s, stage=Stage.DISPATCHED)))
        out.append(("owner:skip", replace(s, stage=Stage.SKIPPED)))
        out.append(("sync:unassigned", replace(s, stage=Stage.CLOSED)))
        return out

    if st == Stage.COLLECTING:
        # Milestone ticket waiting for subtasks to finish into milestone/<parent>.
        out.append(("milestone:subtasks_done", replace(s, stage=Stage.MS_HOLD, subtasks_busy=False)))
        out.append(("milestone:owner_done_early", replace(s, stage=Stage.COLLECTING, ms_done=True)))
        if s.ms_done:
            out.append(("milestone:open_pr", replace(s, stage=Stage.PR_OPEN, subtasks_busy=False, has_open_pr=True)))
        out.append(("owner:skip", replace(s, stage=Stage.SKIPPED)))
        return out

    if st == Stage.MS_HOLD:
        out.append(("milestone:owner_done", replace(s, stage=Stage.PR_OPEN, ms_done=True, has_open_pr=True)))
        out.append(("owner:skip", replace(s, stage=Stage.SKIPPED)))
        return out

    if st == Stage.DISPATCHED:
        out.append(("agent:running", replace(s, stage=Stage.IN_PROGRESS)))
        out.append(("agent:blocked", replace(s, stage=Stage.BLOCKED)))
        out.append(("agent:done_no_pr", replace(s, stage=Stage.AGENT_DONE)))
        out.append(("agent:opened_pr", replace(s, stage=Stage.PR_OPEN, has_open_pr=True)))
    elif st == Stage.IN_PROGRESS:
        out.append(("agent:blocked", replace(s, stage=Stage.BLOCKED)))
        out.append(("agent:done_no_pr", replace(s, stage=Stage.AGENT_DONE)))
        out.append(("agent:opened_pr", replace(s, stage=Stage.PR_OPEN, has_open_pr=True, review_verdict="none", conflict=False)))
    elif st == Stage.AGENT_DONE:
        out.append(("scan:pr_found", replace(s, stage=Stage.PR_OPEN, has_open_pr=True)))
        out.append(("agent:blocked", replace(s, stage=Stage.BLOCKED)))
        if s.has_open_pr:
            out.append(("review:approve", replace(s, stage=Stage.REVIEWED, review_verdict="approve")))
            out.append(("review:changes", replace(s, stage=Stage.REWORK, review_verdict="changes")))
    elif st == Stage.PR_OPEN:
        out.append(("scan:conflict", replace(s, stage=Stage.CONFLICT, conflict=True)))
        out.append(("review:approve", replace(s, stage=Stage.REVIEWED, review_verdict="approve")))
        out.append(("review:blocked", replace(s, stage=Stage.REVIEWED, review_verdict="blocked")))
        out.append(("review:changes", replace(s, stage=Stage.REWORK, review_verdict="changes")))
        out.append(("github:pr_closed", replace(s, stage=Stage.CLOSED, has_open_pr=False)))
    elif st == Stage.CONFLICT:
        out.append(("dispatch:resolve_conflict", replace(s, stage=Stage.IN_PROGRESS, conflict=False)))
    elif st == Stage.REWORK:
        if s.rework_rounds < s.rework_cap:
            out.append(("dispatch:rework", replace(s, stage=Stage.IN_PROGRESS, rework_rounds=s.rework_rounds + 1, review_verdict="none")))
        else:
            out.append(("dispatch:escalate_rework_cap", replace(s, stage=Stage.BLOCKED)))
    elif st == Stage.BLOCKED:
        if s.owner_unblock_budget > 0:
            out.append((
                "owner:reply_unblock",
                replace(
                    s,
                    stage=Stage.IN_PROGRESS,
                    rework_rounds=0,
                    owner_unblock_budget=s.owner_unblock_budget - 1,
                    review_verdict="none",
                ),
            ))
        out.append(("github:pr_closed", replace(s, stage=Stage.CLOSED, has_open_pr=False)))
    elif st == Stage.REVIEWED:
        if s.review_verdict == "approve":
            out.append(("owner:approve_staging", replace(s, stage=Stage.APPROVING)))
            if s.kind != "subtask":
                out.append(("deploy:direct_start", replace(s, stage=Stage.DEPLOYING, active_deploy=True)))
        else:
            # Review verdict was blocked/changes override-eligible or manual rework.
            out.append(("owner:override_approve", replace(s, stage=Stage.APPROVING)))
            out.append(("owner:manual_rework", replace(s, stage=Stage.REWORK, review_verdict="changes")))
    elif st == Stage.APPROVING:
        if s.kind == "subtask":
            out.append(("release:merge_milestone", replace(s, stage=Stage.MILESTONE, has_open_pr=False, pr_merged_to="milestone")))
        else:
            out.append(("release:merge_staging", replace(s, stage=Stage.STAGED, has_open_pr=False, pr_merged_to="staging")))
            out.append(("release:merge_target_only", replace(s, stage=Stage.MERGED, has_open_pr=False, pr_merged_to="prod")))
        out.append(("release:merge_conflict", replace(s, stage=Stage.CONFLICT, conflict=True)))
    elif st == Stage.MILESTONE:
        out.append(("milestone:carried_to_staging", replace(s, stage=Stage.STAGED, pr_merged_to="staging")))
        out.append(("milestone:carried_deploying", replace(s, stage=Stage.DEPLOYING, active_deploy=True)))
    elif st in (Stage.STAGED, Stage.MERGED):
        out.append(("deploy:start", replace(s, stage=Stage.DEPLOYING, active_deploy=True)))
        out.append(("track:prod_verified", replace(s, stage=Stage.DONE, prod_verified=True, automated_completed=True)))
    elif st == Stage.DEPLOYING:
        merged_to: Literal["none", "milestone", "staging", "prod"] = "prod" if s.pr_merged_to == "none" else s.pr_merged_to
        out.append((
            "deploy:verify_done",
            replace(
                s,
                stage=Stage.DONE,
                active_deploy=False,
                has_open_pr=False,
                pr_merged_to=merged_to,
                prod_verified=True,
                automated_completed=True,
            ),
        ))
        if s.pr_merged_to == "staging":
            out.append(("deploy:failed_back_to_staged", replace(s, stage=Stage.STAGED, active_deploy=False)))
        elif s.pr_merged_to == "prod":
            out.append(("deploy:failed_back_to_merged", replace(s, stage=Stage.MERGED, active_deploy=False)))
        elif s.pr_merged_to == "milestone":
            out.append(("deploy:failed_back_to_milestone", replace(s, stage=Stage.MILESTONE, active_deploy=False)))
        else:
            out.append(("deploy:failed_back_to_reviewed", replace(s, stage=Stage.REVIEWED, active_deploy=False)))

    if st in DROPPABLE_STAGES:
        out.append(("owner:drop", replace(s, stage=Stage.SKIPPED, has_open_pr=False)))

    return out


def check_ticket_lifecycle_model(
    *,
    rework_cap: int = 2,
    owner_unblock_budget: int = 1,
) -> ModelCheckResult:
    """Exhaustively BFS-check ticket lifecycle invariants and transition table conformance."""
    inits = ticket_initial_states(rework_cap=rework_cap, owner_unblock_budget=owner_unblock_budget)

    def checked_step(s: TicketLifecycleState) -> list[tuple[str, TicketLifecycleState]]:
        steps = ticket_transitions(s)
        for action, nxt in steps:
            if not is_allowed_stage_transition(s.stage, nxt.stage):
                raise AssertionError(
                    f"model step {action} violated TICKET_STAGE_TRANSITIONS: {s.stage.value} -> {nxt.stage.value}"
                )
        return steps

    invariants: tuple[tuple[str, Callable[[TicketLifecycleState], str | None]], ...] = (
        (
            "no_unverified_completion",
            lambda s: (
                "automated_completed=True while prod_verified=False"
                if s.automated_completed and not s.prod_verified
                else None
            ),
        ),
        (
            "done_requires_prod_verified",
            lambda s: (
                "Stage.DONE reached without prod_verified=True"
                if s.stage == Stage.DONE and not s.prod_verified
                else None
            ),
        ),
        (
            "rework_cap_bounded",
            lambda s: (
                f"rework_rounds={s.rework_rounds} exceeded rework_cap={s.rework_cap}"
                if s.rework_rounds > s.rework_cap
                else None
            ),
        ),
    )

    return bfs_model_check(
        inits,
        checked_step,
        invariants,
        label_fn=lambda s: s.stage.value,
        is_terminal=lambda s: s.stage in (Stage.DONE, Stage.CLOSED, Stage.SKIPPED),
        check_deadlocks=True,
    )


def check_no_unbounded_rework_loop(*, rework_cap: int = 2) -> tuple[str, ...] | None:
    """Prove that without owner unblock replies, no cycle in the ticket state space passes through Stage.REWORK."""
    inits = ticket_initial_states(rework_cap=rework_cap, owner_unblock_budget=0)
    return has_cycle_on_states(
        inits,
        ticket_transitions,
        node_filter=lambda s: s.stage == Stage.REWORK,
    )


# ---------------------------------------------------------------- Model B: Deploy, release train, and completion idempotency


@dataclass(frozen=True, slots=True)
class DeployCompletionState:
    repo_train_status: ReleaseStatus | None
    train_day_current: bool
    repo_dash_status: ReleaseStatus | None
    pr_state: Literal["OPEN", "MERGED_STAGING", "MERGED_PROD"]
    pr_release_owner: Literal["none", "train", "dash"]
    pr_prod_at: bool
    prod_verified: bool
    ticket_completed: bool
    prod_merge_count: int
    asana_complete_calls: int
    train_notify_count: int
    dash_notify_count: int
    asana_transient_error_budget: int


def deploy_initial_states() -> tuple[DeployCompletionState, ...]:
    return (
        # Scenario 1: PR merged to staging; both train (pending or not yet created) and dashboard deploy may race.
        DeployCompletionState(
            repo_train_status=None,
            train_day_current=True,
            repo_dash_status=None,
            pr_state="MERGED_STAGING",
            pr_release_owner="none",
            pr_prod_at=False,
            prod_verified=False,
            ticket_completed=False,
            prod_merge_count=0,
            asana_complete_calls=0,
            train_notify_count=0,
            dash_notify_count=0,
            asana_transient_error_budget=1,
        ),
        # Scenario 2: PR open & approved; dashboard direct deploy or external merge + track_deploys.
        DeployCompletionState(
            repo_train_status=None,
            train_day_current=True,
            repo_dash_status=None,
            pr_state="OPEN",
            pr_release_owner="none",
            pr_prod_at=False,
            prod_verified=False,
            ticket_completed=False,
            prod_merge_count=0,
            asana_complete_calls=0,
            train_notify_count=0,
            dash_notify_count=0,
            asana_transient_error_budget=1,
        ),
        # Scenario 3: Stale past-day pending train row must not block dashboard deploys and can expire cleanly.
        DeployCompletionState(
            repo_train_status=ReleaseStatus.PENDING,
            train_day_current=False,
            repo_dash_status=None,
            pr_state="MERGED_STAGING",
            pr_release_owner="train",
            pr_prod_at=False,
            prod_verified=False,
            ticket_completed=False,
            prod_merge_count=0,
            asana_complete_calls=0,
            train_notify_count=0,
            dash_notify_count=0,
            asana_transient_error_budget=0,
        ),
    )


def _train_is_active(s: DeployCompletionState) -> bool:
    return s.repo_train_status in (ReleaseStatus.PENDING, ReleaseStatus.DEPLOYING)


def _dash_is_active(s: DeployCompletionState) -> bool:
    return s.repo_dash_status in (ReleaseStatus.REQUESTED, ReleaseStatus.RUNNING, ReleaseStatus.DEPLOYING)


def _train_blocks_dash(s: DeployCompletionState) -> bool:
    if s.repo_train_status == ReleaseStatus.DEPLOYING:
        return True
    return s.repo_train_status == ReleaseStatus.PENDING and s.train_day_current


def _dash_blocks_train(s: DeployCompletionState) -> bool:
    return s.repo_dash_status in (ReleaseStatus.RUNNING, ReleaseStatus.DEPLOYING)


def deploy_transitions(s: DeployCompletionState) -> list[tuple[str, DeployCompletionState]]:
    """Interleaved transitions of release train (release.py), dashboard deploy (deploy.py), and track (track.py)."""
    out: list[tuple[str, DeployCompletionState]] = []

    # 1. Weekday train lifecycle (release.py)
    if s.repo_train_status is None:
        if s.pr_state == "MERGED_STAGING" and not s.pr_prod_at and s.pr_release_owner == "none" and not _dash_is_active(s):
            out.append((
                "train:enqueue_pending",
                replace(s, repo_train_status=ReleaseStatus.PENDING, train_day_current=True, pr_release_owner="train"),
            ))
        elif s.pr_state == "OPEN":
            out.append((
                "train:empty_today",
                replace(s, repo_train_status=ReleaseStatus.EMPTY, train_day_current=True),
            ))
    elif s.repo_train_status == ReleaseStatus.PENDING:
        if not s.train_day_current:
            out.append((
                "train:expire_stale",
                replace(
                    s,
                    repo_train_status=ReleaseStatus.CANCELLED,
                    pr_release_owner="none" if not s.pr_prod_at else s.pr_release_owner,
                ),
            ))
        else:
            out.append((
                "train:cancel_pending",
                replace(
                    s,
                    repo_train_status=ReleaseStatus.CANCELLED,
                    pr_release_owner="none" if not s.pr_prod_at else s.pr_release_owner,
                ),
            ))
            if not _dash_blocks_train(s) and s.pr_state == "MERGED_STAGING":
                out.append((
                    "train:start_merge_to_prod",
                    replace(
                        s,
                        repo_train_status=ReleaseStatus.DEPLOYING,
                        pr_state="MERGED_PROD",
                        prod_merge_count=s.prod_merge_count + 1,
                    ),
                ))
                out.append((
                    "train:abort_preflight",
                    replace(s, repo_train_status=ReleaseStatus.ABORTED, pr_release_owner="none"),
                ))
    elif s.repo_train_status == ReleaseStatus.DEPLOYING:
        # _finish(done) sends deploy notification once; finalize may face transient Asana error and retry.
        if s.asana_transient_error_budget > 0:
            out.append((
                "train:verify_done_asana_err",
                replace(
                    s,
                    repo_train_status=ReleaseStatus.DONE,
                    pr_prod_at=True,
                    prod_verified=True,
                    train_notify_count=s.train_notify_count + 1,
                    asana_transient_error_budget=s.asana_transient_error_budget - 1,
                ),
            ))
        out.append((
            "train:verify_done_ok",
            replace(
                s,
                repo_train_status=ReleaseStatus.DONE,
                pr_prod_at=True,
                prod_verified=True,
                ticket_completed=True,
                asana_complete_calls=s.asana_complete_calls + (0 if s.ticket_completed else 1),
                train_notify_count=s.train_notify_count + 1,
            ),
        ))
        out.append((
            "train:verify_failed",
            replace(
                s,
                repo_train_status=ReleaseStatus.FAILED,
                train_notify_count=s.train_notify_count + 1,
                pr_release_owner="none" if not s.pr_prod_at else s.pr_release_owner,
            ),
        ))

    # 2. Dashboard deploy lifecycle (deploy.py)
    # deploy_target() rejects only live dashboard rows for the same ticket or already-verified PRs;
    # a queued dashboard row while a train row is PENDING is guarded later by busy_release().
    if s.repo_dash_status is None:
        can_target = not s.pr_prod_at and s.repo_train_status != ReleaseStatus.DEPLOYING
        if can_target and s.pr_state in ("OPEN", "MERGED_STAGING"):
            out.append((
                "dash:request",
                replace(
                    s,
                    repo_dash_status=ReleaseStatus.REQUESTED,
                    pr_release_owner="dash" if s.pr_release_owner == "none" else s.pr_release_owner,
                ),
            ))
    elif s.repo_dash_status == ReleaseStatus.REQUESTED:
        out.append((
            "dash:cancel",
            replace(
                s,
                repo_dash_status=ReleaseStatus.CANCELLED,
                pr_release_owner="none" if not s.pr_prod_at else s.pr_release_owner,
            ),
        ))
        if not _train_blocks_dash(s):
            if s.pr_state in ("OPEN", "MERGED_STAGING"):
                out.append(("dash:prepare_running", replace(s, repo_dash_status=ReleaseStatus.RUNNING)))
                out.append(("dash:abort_empty", replace(s, repo_dash_status=ReleaseStatus.ABORTED, pr_release_owner="none")))
            elif s.pr_state == "MERGED_PROD":
                out.append(("dash:already_in_prod_verify", replace(s, repo_dash_status=ReleaseStatus.DEPLOYING)))
    elif s.repo_dash_status == ReleaseStatus.RUNNING:
        out.append((
            "dash:merge_to_prod",
            replace(
                s,
                repo_dash_status=ReleaseStatus.DEPLOYING,
                pr_state="MERGED_PROD",
                prod_merge_count=s.prod_merge_count + (1 if s.pr_state != "MERGED_PROD" else 0),
            ),
        ))
        out.append((
            "dash:merge_failed",
            replace(
                s,
                repo_dash_status=ReleaseStatus.FAILED,
                dash_notify_count=s.dash_notify_count + 1,
                pr_release_owner="none" if not s.pr_prod_at else s.pr_release_owner,
            ),
        ))
    elif s.repo_dash_status == ReleaseStatus.DEPLOYING:
        if s.asana_transient_error_budget > 0:
            out.append((
                "dash:verify_done_asana_err",
                replace(
                    s,
                    repo_dash_status=ReleaseStatus.DONE,
                    pr_prod_at=True,
                    prod_verified=True,
                    dash_notify_count=s.dash_notify_count + 1,
                    asana_transient_error_budget=s.asana_transient_error_budget - 1,
                ),
            ))
        out.append((
            "dash:verify_done_ok",
            replace(
                s,
                repo_dash_status=ReleaseStatus.DONE,
                pr_prod_at=True,
                prod_verified=True,
                ticket_completed=True,
                asana_complete_calls=s.asana_complete_calls + (0 if s.ticket_completed else 1),
                dash_notify_count=s.dash_notify_count + 1,
            ),
        ))
        out.append((
            "dash:verify_failed",
            replace(
                s,
                repo_dash_status=ReleaseStatus.FAILED,
                dash_notify_count=s.dash_notify_count + 1,
                pr_release_owner="none" if not s.pr_prod_at else s.pr_release_owner,
            ),
        ))

    # 3. External merge to prod + track.py verification (track_deploys)
    if s.pr_state == "OPEN" and not _dash_is_active(s):
        out.append(("external:pr_merged_to_prod", replace(s, pr_state="MERGED_PROD", prod_merge_count=s.prod_merge_count + 1)))

    # track_deploys skips PRs owned by active releases and updates atomically with WHERE prod_at IS NULL AND release_id IS NULL.
    if (
        s.pr_state == "MERGED_PROD"
        and not s.pr_prod_at
        and s.pr_release_owner == "none"
        and not _train_is_active(s)
        and not _dash_is_active(s)
    ):
        if s.asana_transient_error_budget > 0:
            out.append((
                "track:prod_verified_asana_err",
                replace(
                    s,
                    pr_prod_at=True,
                    prod_verified=True,
                    asana_transient_error_budget=s.asana_transient_error_budget - 1,
                ),
            ))
        out.append((
            "track:prod_verified_ok",
            replace(
                s,
                pr_prod_at=True,
                prod_verified=True,
                ticket_completed=True,
                asana_complete_calls=s.asana_complete_calls + (0 if s.ticket_completed else 1),
            ),
        ))

    # 4. Idempotent retry of failed Asana completion after prod_verified=True (e.g. _close_github_family / manual retry)
    if s.prod_verified and s.pr_prod_at and not s.ticket_completed:
        out.append((
            "asana:retry_complete_ok",
            replace(
                s,
                ticket_completed=True,
                asana_complete_calls=s.asana_complete_calls + 1,
            ),
        ))

    # 5. Idempotent repeated _finish() call check: status already DONE/FAILED must not emit another notification.
    if s.repo_train_status in (ReleaseStatus.DONE, ReleaseStatus.FAILED):
        out.append(("train:idempotent_refinish", s))
    if s.repo_dash_status in (ReleaseStatus.DONE, ReleaseStatus.FAILED):
        out.append(("dash:idempotent_refinish", s))

    return out


def check_deploy_completion_model() -> ModelCheckResult:
    """Exhaustively BFS-check release/deploy mutual exclusion, double-deploy prevention, and completion idempotency."""
    inits = deploy_initial_states()

    def checked_step(s: DeployCompletionState) -> list[tuple[str, DeployCompletionState]]:
        steps = deploy_transitions(s)
        for action, nxt in steps:
            if s.repo_train_status is not None and nxt.repo_train_status is not None:
                if not is_allowed_release_transition(s.repo_train_status, nxt.repo_train_status):
                    raise AssertionError(
                        f"{action}: invalid train transition {s.repo_train_status} -> {nxt.repo_train_status}"
                    )
            if s.repo_dash_status is not None and nxt.repo_dash_status is not None:
                if not is_allowed_release_transition(s.repo_dash_status, nxt.repo_dash_status):
                    raise AssertionError(
                        f"{action}: invalid dash transition {s.repo_dash_status} -> {nxt.repo_dash_status}"
                    )
        return steps

    invariants: tuple[tuple[str, Callable[[DeployCompletionState], str | None]], ...] = (
        (
            "no_concurrent_active_repo_deploys",
            lambda s: (
                "train DEPLOYING concurrently with dash RUNNING/DEPLOYING"
                if s.repo_train_status == ReleaseStatus.DEPLOYING
                and s.repo_dash_status in (ReleaseStatus.RUNNING, ReleaseStatus.DEPLOYING)
                else None
            ),
        ),
        (
            "no_double_prod_merge",
            lambda s: (
                f"prod_merge_count={s.prod_merge_count} > 1"
                if s.prod_merge_count > 1
                else None
            ),
        ),
        (
            "prod_merge_count_consistent",
            lambda s: (
                f"inconsistent prod_merge_count={s.prod_merge_count} for pr_state={s.pr_state}"
                if (s.pr_state == "MERGED_PROD" and s.prod_merge_count != 1)
                or (s.pr_state != "MERGED_PROD" and s.prod_merge_count != 0)
                else None
            ),
        ),
        (
            "no_unverified_completion",
            lambda s: (
                "ticket_completed=True without prod_verified and pr_prod_at"
                if s.ticket_completed and not (s.prod_verified and s.pr_prod_at)
                else None
            ),
        ),
        (
            "idempotent_asana_completion",
            lambda s: (
                f"asana_complete_calls={s.asana_complete_calls} > 1"
                if s.asana_complete_calls > 1
                else None
            ),
        ),
        (
            "idempotent_notifications",
            lambda s: (
                f"duplicate deploy notification train={s.train_notify_count} dash={s.dash_notify_count}"
                if s.train_notify_count > 1 or s.dash_notify_count > 1
                else None
            ),
        ),
    )

    def label_fn(s: DeployCompletionState) -> str:
        t = s.repo_train_status.value if s.repo_train_status is not None else "none"
        d = s.repo_dash_status.value if s.repo_dash_status is not None else "none"
        return f"train={t},dash={d}"

    return bfs_model_check(
        inits,
        checked_step,
        invariants,
        label_fn=label_fn,
        is_terminal=lambda s: s.ticket_completed or s.repo_train_status == ReleaseStatus.EMPTY,
        check_deadlocks=False,
    )
