"""Deterministic work that runs before each automation's AI step."""
from __future__ import annotations

import traceback

from . import checks, cleanup, deploy, diffs, milestone, pipeline, release, ticket_sync, track
from .dispatch import dispatch as dispatch_tickets
from .core import db, event


def _record_error(name, error):
    con = db()
    con.rollback()
    event(con, "error", f"{name}: {error}")
    con.commit()


def release_steps():
    for name, step in (("milestones", milestone.tick), ("approvals", release.process_approvals),
                       ("deploys", deploy.deploy_tick), ("release", release.release_tick)):
        try:
            step()
        except Exception as error:
            traceback.print_exc()
            try:
                _record_error(name, error)
            except Exception:
                pass  # Even a failed error write must leave the remaining release steps runnable.


_release_steps = release_steps


def _run_release(release_state: dict | None = None) -> None:
    if release_state and release_state.get("done"):
        return
    release_steps()
    if release_state is not None:
        release_state["done"] = True


def dispatch(*, release_state: dict | None = None) -> int:
    """Sync and dispatch deterministically. Return the number of tickets needing AI triage."""
    ticket_sync.sync()
    _run_release(release_state)
    dispatch_tickets()
    return len(pipeline.triage_list(mark=False))


def review(*, release_state: dict | None = None) -> int:
    """Scan PRs and run checks before counting review candidates."""
    pipeline.scan()
    _run_release(release_state)
    for name, step in (("track", track.track_deploys), ("check", checks.tick)):
        try:
            step()
        except Exception as error:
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


def run(aid: str, *, release_state: dict | None = None) -> tuple[int, str]:
    """Run one automation's deterministic precheck in-process and return (exit_code, message)."""
    if aid == "dispatch":
        pending = dispatch(release_state=release_state)
        return (0 if pending else 1), f"triage needed: {pending}"
    if aid == "review":
        count = review(release_state=release_state)
        return (0 if count else 1), f"review queue: {count}"
    if aid == "diff":
        return (0 if diff() else 1), ""
    if aid == "cleanup":
        count = cleanup_worktrees()
        return (0 if count else 1), f"cleanup queue: {count}"
    raise ValueError(f"unknown precheck target: {aid!r}")
