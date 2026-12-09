"""Deterministic work that runs before each automation's AI step."""
from __future__ import annotations

import traceback

from . import checks, cleanup, deploy, diffs, gardener as gardener_mod, milestone, pipeline, release, ticket_sync, track
from .dispatch import dispatch as dispatch_tickets
from .storage.db import db
from .storage.records import event


_POLL_RELEASE_REASONS = frozenset({"poll:deploy", "poll:approving", "poll:release"})


def _record_error(name, error):
    con = db()
    con.rollback()
    event(con, "error", f"{name}: {error}")
    con.commit()


def release_steps(*, include_milestones: bool = True):
    steps = (("approvals", release.process_approvals), ("deploys", deploy.deploy_tick),
             ("release", release.release_tick))
    if include_milestones:
        steps = (("milestones", milestone.tick), *steps)
    for name, step in steps:
        try:
            step()
        except Exception as error:  # noqa: BLE001
            traceback.print_exc()
            try:
                _record_error(name, error)
            except Exception:  # noqa: BLE001
                pass  # Even a failed error write must leave the remaining release steps runnable.


_release_steps = release_steps


def _target_reasons(wake_context: dict | None, target: str) -> list[str]:
    if not wake_context:
        return []
    tr = wake_context.get("target_reasons") or {}
    if tr:
        return list(tr.get(target) or ())
    return list(wake_context.get("reasons") or ())


def _run_release(release_state: dict | None = None, *, wake_context: dict | None = None) -> None:
    if release_state and release_state.get("done"):
        return
    reasons = _target_reasons(wake_context, "release")
    if reasons and set(reasons) <= _POLL_RELEASE_REASONS:
        if release_state and release_state.get("poll_done"):
            return
        release_steps(include_milestones=False)
        if release_state is not None:
            release_state["poll_done"] = True
        return
    release_steps()
    if release_state is not None:
        release_state["done"] = True
        release_state["poll_done"] = True


def dispatch(*, release_state: dict | None = None) -> int:
    """Sync and dispatch deterministically. Return the number of tickets needing AI triage."""
    ticket_sync.sync()
    _run_release(release_state)
    dispatch_tickets()
    return len(pipeline.triage_list(mark=False))


def review(*, release_state: dict | None = None, wake_context: dict | None = None) -> int:
    """Scan PRs and run checks before counting review candidates."""
    reasons = _target_reasons(wake_context, "review")
    pure_ci_poll = bool(reasons) and set(reasons) <= {"poll:ci-pending"}
    scope = wake_context.get("scope") if wake_context and not wake_context.get("review_full") else None
    if scope:
        pipeline.scan(
            ticket_gids=scope.get("ticket_gids"),
            run_ids=scope.get("run_ids"),
            ticket_keys=scope.get("ticket_keys"),
        )
    else:
        pipeline.scan()
    if not pure_ci_poll:
        if wake_context is not None:
            _run_release(release_state, wake_context=wake_context)
        else:
            _run_release(release_state)
    steps = []
    if not pure_ci_poll:
        steps.append(("track", track.track_deploys))
    if wake_context is None:
        steps.append(("check", checks.tick))
    else:
        explicit_wake = any(not r.startswith("poll:") for r in reasons)
        scope_kw = {k: scope[k] for k in ("ticket_gids", "run_ids", "ticket_keys") if scope and scope.get(k)}
        steps.append(("check", lambda: checks.tick(force_ci=explicit_wake, **scope_kw)))
    for name, step in steps:
        try:
            step()
        except Exception as error:  # noqa: BLE001
            traceback.print_exc()
            _record_error(name, error)
    return len(pipeline.review_queue())


def diff() -> bool:
    """Return whether a staging head needs an AI note."""
    return diffs.precheck()


def cleanup_worktrees() -> int:
    """Remove eligible worktrees and count the ones that still need AI comparison."""
    cleanup.cleanup_scan()
    return len(cleanup.cleanup_queue())


def gardener() -> int:
    """Count repositories eligible for a codebase gardener analysis run."""
    return gardener_mod.precheck()


def run(aid: str, *, release_state: dict | None = None, wake_context: dict | None = None) -> tuple[int, str]:
    """Run one automation's deterministic precheck in-process and return (exit_code, message)."""
    if aid == "dispatch":
        pending = dispatch(release_state=release_state)
        return (0 if pending else 1), f"triage needed: {pending}"
    if aid == "review":
        count = review(release_state=release_state, wake_context=wake_context) if wake_context is not None else review(release_state=release_state)
        return (0 if count else 1), f"review queue: {count}"
    if aid == "diff":
        return (0 if diff() else 1), ""
    if aid == "cleanup":
        count = cleanup_worktrees()
        return (0 if count else 1), f"cleanup queue: {count}"
    if aid == "gardener":
        count = gardener()
        return (0 if count else 1), f"gardener queue: {count}"
    raise ValueError(f"unknown precheck target: {aid!r}")


run._supports_wake_context = True
