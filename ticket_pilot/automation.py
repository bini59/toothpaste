"""Tick scheduling and dashboard state transitions."""
from __future__ import annotations

from datetime import datetime, timedelta

# The dashboard maps these names to roles (web/src/lib.ts ROLES).
# Each entry contains the ID, display name, prompt filename and interval in minutes.
AUTOMATIONS = (
    ("dispatch", "ticket-pilot: Asana dispatch", "automation_dispatch.md", 5),
    ("review", "ticket-pilot: PR review", "automation_review.md", 5),
    ("diff", "ticket-pilot: staging diff", "automation_diff.md", 10),
    ("cleanup", "ticket-pilot: worktree cleanup", "automation_cleanup.md", 5),
    ("gardener", "ticket-pilot: codebase gardener", "automation_gardener.md", 60),
)
AI_STEP_MAX_MIN = 60
RUN_HISTORY = 40


def _due(aid, last, every, at, only, force, wake=()):
    if only:
        return aid in only
    if aid in wake:
        return True
    return force or not last or (at - datetime.fromisoformat(last)).total_seconds() >= every * 60 - 30


def _reap_handle(handle, aid, history, *, clock, runner, on_timeout):
    alive, code = runner.agent_state(handle)
    started = runner.started_at(handle)
    if alive and started and clock().timestamp() - started > AI_STEP_MAX_MIN * 60:
        runner.stop(handle)
        alive, code = False, None
        on_timeout(aid)
    if alive:
        return True, None
    status = "completed" if code == 0 else f"failed ({code})"
    for row in history:
        if row.get("handle") == handle:
            row["status"] = status
    return False, status


def _advance_parallel_review(
    schedule, summary, history, *, name, prompt, every, tick_at, only, force, wake,
    clock, runner, precheck, launch, on_timeout, max_parallel, review_targets, on_failure=None,
):
    aid = "review"
    legacy_alive = False
    finished_statuses = []
    if legacy_handle := summary.get("handle"):
        alive, status = _reap_handle(legacy_handle, aid, history, clock=clock, runner=runner, on_timeout=on_timeout)
        if alive:
            legacy_alive = True
        else:
            retry = on_failure(aid, legacy_handle, summary) if (status != "completed" and on_failure is not None) else None
            if isinstance(retry, str):
                summary["handle"] = retry
                legacy_alive = True
                history.append({
                    "automationId": aid,
                    "name": name,
                    "startedAt": clock().isoformat(timespec="seconds"),
                    "status": "running",
                    "handle": retry,
                })
            else:
                finished_statuses.append(retry["status"] if isinstance(retry, dict) and retry.get("status") else status)
                summary.pop("handle", None)
                summary.pop("fallback_tried", None)

    still_alive = []
    for entry in summary.get("handles") or ():
        if not isinstance(entry, dict) or not entry.get("handle"):
            continue
        alive, status = _reap_handle(entry["handle"], aid, history, clock=clock, runner=runner, on_timeout=on_timeout)
        if alive:
            still_alive.append(dict(entry))
        else:
            entry_copy = dict(entry)
            retry = on_failure(aid, entry["handle"], entry_copy) if (status != "completed" and on_failure is not None) else None
            if isinstance(retry, str):
                entry_copy["handle"] = retry
                still_alive.append(entry_copy)
                row = {
                    "automationId": aid,
                    "name": name,
                    "startedAt": clock().isoformat(timespec="seconds"),
                    "status": "running",
                    "handle": retry,
                }
                if entry_copy.get("pr_url"):
                    row["prUrl"] = entry_copy["pr_url"]
                if entry_copy.get("head_sha"):
                    row["headSha"] = entry_copy["head_sha"]
                history.append(row)
            else:
                finished_statuses.append(retry["status"] if isinstance(retry, dict) and retry.get("status") else status)

    if still_alive:
        summary["handles"] = still_alive
        summary["lastRunStatus"] = "running"
    else:
        summary.pop("handles", None)
        if legacy_alive:
            summary["lastRunStatus"] = "running"
        elif finished_statuses:
            summary["lastRunStatus"] = next(
                (s for s in reversed(finished_statuses) if s != "completed"),
                finished_statuses[-1],
            )

    limit = max(1, int(max_parallel))
    slots = limit - len(still_alive)
    if legacy_alive or slots <= 0:
        return

    if not _due(aid, schedule.get("lastRunAt"), every, tick_at, only, force, wake):
        return
    schedule["lastRunAt"] = clock().isoformat(timespec="seconds")
    schedule["nextRunAt"] = (tick_at + timedelta(minutes=every)).isoformat(timespec="seconds")
    code = precheck(aid)
    if code == 0:
        candidates = list(review_targets() or ())
        in_flight = {
            (e.get("pr_url"), e.get("head_sha"))
            for e in still_alive
            if e.get("pr_url") and e.get("head_sha")
        }
        launched = 0
        rate_limited = False
        for item in candidates:
            if slots <= 0:
                break
            pr_url = item.get("pr_url") if isinstance(item, dict) else None
            head_sha = item.get("head_sha") if isinstance(item, dict) else None
            key = (pr_url, head_sha)
            if pr_url and head_sha and key in in_flight:
                continue
            handle = launch(aid, prompt, item)
            if handle is None:
                rate_limited = True
                break
            entry = {"handle": handle}
            if pr_url:
                entry["pr_url"] = pr_url
            if head_sha:
                entry["head_sha"] = head_sha
            if isinstance(item, dict) and item.get("ticket"):
                entry["ticket"] = item["ticket"]
            still_alive.append(entry)
            if pr_url and head_sha:
                in_flight.add(key)
            slots -= 1
            launched += 1
            summary["knownRuns"] = summary.get("knownRuns", 0) + 1
            row = {
                "automationId": aid,
                "name": name,
                "startedAt": clock().isoformat(timespec="seconds"),
                "status": "running",
                "handle": handle,
            }
            if pr_url:
                row["prUrl"] = pr_url
            if head_sha:
                row["headSha"] = head_sha
            history.append(row)
        if still_alive:
            summary["handles"] = still_alive
            summary["lastRunStatus"] = "running"
        elif not legacy_alive and rate_limited and launched == 0:
            summary["lastRunStatus"] = "rate_limited"
        elif not legacy_alive and launched == 0:
            summary["lastRunStatus"] = "skipped_precheck"
    elif code == 1:
        if not still_alive and not legacy_alive:
            summary["lastRunStatus"] = "skipped_precheck"
    else:
        summary["lastRunStatus"] = f"precheck failed ({code})"


def advance(
    snapshot,
    history,
    *,
    only,
    force,
    clock,
    runner,
    precheck,
    launch,
    on_timeout,
    wake=(),
    review_max_parallel=1,
    review_targets=None,
    on_failure=None,
):
    """Advance each automation in order and return its dashboard snapshot and run history.

    The caller supplies the UTC clock and the effects. `precheck(aid)` returns an exit code,
    `launch(aid, prompt)` (or `launch("review", prompt, target)` when `review_targets` is given)
    returns a handle, and `on_timeout(aid)` records a stopped AI step.
    """
    previous = {row["id"]: row for row in snapshot.get("automations", [])}
    usage = {row["automationId"]: row.get("usageSummary") for row in snapshot.get("items", [])}
    history = [row.copy() for row in history]
    automations, items = [], []
    tick_at = clock()
    for aid, name, prompt, every in AUTOMATIONS:
        schedule = {**(previous.get(aid) or {"id": aid}), "name": name, "rrule": f"{every}분마다", "enabled": True}
        summary = (usage.get(aid) or {"knownRuns": 0}).copy()
        automations.append(schedule)
        items.append({"automationId": aid, "usageSummary": summary})

        if aid == "review" and review_targets is not None:
            _advance_parallel_review(
                schedule, summary, history, name=name, prompt=prompt, every=every, tick_at=tick_at,
                only=only, force=force, wake=wake, clock=clock, runner=runner, precheck=precheck,
                launch=launch, on_timeout=on_timeout, max_parallel=review_max_parallel,
                review_targets=review_targets, on_failure=on_failure,
            )
            continue

        if handle := summary.get("handle"):
            alive, status = _reap_handle(handle, aid, history, clock=clock, runner=runner, on_timeout=on_timeout)
            if alive:
                continue
            retry = on_failure(aid, handle, summary) if (status != "completed" and on_failure is not None) else None
            if isinstance(retry, str):
                summary["handle"] = retry
                summary["lastRunStatus"] = "running"
                history.append({"automationId": aid, "name": name, "startedAt": clock().isoformat(timespec="seconds"),
                                "status": "running", "handle": retry})
                continue
            summary["lastRunStatus"] = retry["status"] if isinstance(retry, dict) and retry.get("status") else status
            summary.pop("handle")
            summary.pop("fallback_tried", None)

        if not _due(aid, schedule.get("lastRunAt"), every, tick_at, only, force, wake):
            continue
        schedule["lastRunAt"] = clock().isoformat(timespec="seconds")
        schedule["nextRunAt"] = (tick_at + timedelta(minutes=every)).isoformat(timespec="seconds")
        code = precheck(aid)
        if code == 0:
            handle = launch(aid, prompt)
            if handle is None:
                summary["lastRunStatus"] = "rate_limited"
                continue
            summary["handle"] = handle
            summary["lastRunStatus"] = "running"
            summary["knownRuns"] = summary.get("knownRuns", 0) + 1
            history.append({"automationId": aid, "name": name, "startedAt": clock().isoformat(timespec="seconds"),
                            "status": "running", "handle": handle})
        elif code == 1:
            summary["lastRunStatus"] = "skipped_precheck"
        else:
            summary["lastRunStatus"] = f"precheck failed ({code})"

    return {"automations": automations, "items": items, "captured_at": clock().isoformat(timespec="seconds")}, history[-RUN_HISTORY:]
