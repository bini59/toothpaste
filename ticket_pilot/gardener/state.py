"""Gardener status, precheck eligibility, and dashboard overview."""
from __future__ import annotations

import sqlite3
import threading
from datetime import datetime, timedelta

from ..storage import config_io
from ..storage.db import db
from ..storage.records import meta_get
from .common import (
    GARDEN_INTERVAL_DAYS,
    GARDENER_META_KEY,
    GardenerNotFound,
    _latest_completed_run_at,
    _latest_run,
    _open_gardener_work,
    _parse_ts,
    _pending_proposals,
    _running_run,
    _utc_now,
    repo_config,
)
from .proposals import list_proposals
from .recurrence import DEFAULT_RECURRENCE_WINDOW_DAYS, recurrence_metrics
from .runs import finalize_running, list_runs


def repo_status(
    con: sqlite3.Connection,
    repo_name: str,
    repo_entry: dict | None,
    *,
    global_enabled: bool,
    runs_meta: dict,
    now_dt: datetime,
    doc: dict,
) -> dict:
    """Compute precheck eligibility and diagnostics for one repository."""
    cfg = repo_config(repo_entry)
    run_info = runs_meta.get(repo_name) if isinstance(runs_meta.get(repo_name), dict) else {}
    meta_run_at = run_info.get("last_run_at") if isinstance(run_info, dict) else None
    db_run_at = _latest_completed_run_at(con, repo_name)
    meta_dt = _parse_ts(meta_run_at)
    db_dt = _parse_ts(db_run_at)
    if db_dt is not None and (meta_dt is None or db_dt >= meta_dt):
        last_run_at = db_run_at
        since_dt = db_dt
    else:
        last_run_at = meta_run_at
        since_dt = meta_dt

    merged_prs_since = 0
    for row in con.execute(
        "SELECT state, merged_at, updated_at FROM prs WHERE repo=?",
        (repo_name,),
    ).fetchall():
        is_merged = (row["state"] or "").upper() == "MERGED" or bool(row["merged_at"])
        if not is_merged:
            continue
        ts = _parse_ts(row["merged_at"]) or _parse_ts(row["updated_at"])
        if since_dt is None or (ts is not None and ts > since_dt):
            merged_prs_since += 1

    open_findings_count = 0
    new_open_findings = 0
    for row in con.execute(
        "SELECT created_at FROM review_findings WHERE repo=? AND status='open'",
        (repo_name,),
    ).fetchall():
        open_findings_count += 1
        ts = _parse_ts(row["created_at"])
        if since_dt is None or (ts is not None and ts > since_dt):
            new_open_findings += 1

    open_tickets, open_prs = _open_gardener_work(con, doc, repo_name)
    pending_proposals = _pending_proposals(con, repo_name)
    running_run = _running_run(con, repo_name)
    last_run = _latest_run(con, repo_name)

    reasons: list[str] = []
    if not global_enabled:
        reasons.append("global.garden.enabled is false")
    if not cfg["enabled"]:
        reasons.append(f"repo.{repo_name}.garden.enabled is false")

    interval_days = GARDEN_INTERVAL_DAYS[cfg["interval"]]
    if since_dt is not None and (now_dt - since_dt) < timedelta(days=interval_days):
        reasons.append(f"interval {cfg['interval']} ({interval_days}d) has not elapsed since {last_run_at}")

    if merged_prs_since < cfg["min_merged_prs"] and new_open_findings == 0:
        reasons.append(
            f"merged PRs ({merged_prs_since}) < min_merged_prs ({cfg['min_merged_prs']}) and no new open findings"
        )

    if open_tickets or open_prs:
        reasons.append(
            f"open gardener work exists (tickets={len(open_tickets)}, prs={len(open_prs)})"
        )

    if pending_proposals:
        reasons.append(
            f"pending gardener proposals exist (proposals={len(pending_proposals)})"
        )

    if running_run:
        reasons.append(
            f"gardener run already in progress (run_id={running_run['id']})"
        )

    return {
        "repo": repo_name,
        "eligible": len(reasons) == 0,
        "reasons": reasons,
        "garden": cfg,
        "last_run_at": last_run_at,
        "last_result": (last_run["status"] if last_run else None) or (run_info.get("last_result") if isinstance(run_info, dict) else None),
        "last_tickets": list(run_info.get("last_tickets") or []) if isinstance(run_info, dict) else [],
        "last_run": last_run,
        "running_run": running_run,
        "merged_prs_since": merged_prs_since,
        "open_findings_count": open_findings_count,
        "new_open_findings": new_open_findings,
        "open_gardener_tickets": open_tickets,
        "open_gardener_prs": open_prs,
        "pending_proposals": pending_proposals,
        "pending_proposals_count": len(pending_proposals),
    }


def status(con: sqlite3.Connection | None = None, *, now_dt: datetime | None = None) -> dict:
    """Return global/per-repo gardener status for all configured repositories."""
    owned = con is None
    if con is None:
        con = db()
    try:
        current_dt = _utc_now(now_dt)
        finalize_running(con, now_dt=current_dt)
        doc = config_io.effective_config(config_io.read_config(con))
        st = doc["settings"]
        global_enabled = bool((st.get("garden") or {}).get("enabled", False))
        runs_meta = meta_get(con, GARDENER_META_KEY)
        if not isinstance(runs_meta, dict):
            runs_meta = {}
        repos_map = (doc.get("project_map") or {}).get("repos") or {}
        repos = [
            repo_status(
                con,
                name,
                entry,
                global_enabled=global_enabled,
                runs_meta=runs_meta,
                now_dt=current_dt,
                doc=doc,
            )
            for name, entry in repos_map.items()
        ]
        return {
            "global_enabled": global_enabled,
            "eligible_count": sum(1 for r in repos if r["eligible"]),
            "pending_proposals_count": sum(r["pending_proposals_count"] for r in repos),
            "repos": repos,
        }
    finally:
        if owned and threading.current_thread() is not threading.main_thread():
            con.close()


def eligible_repos(con: sqlite3.Connection | None = None, *, now_dt: datetime | None = None) -> list[dict]:
    return [r for r in status(con, now_dt=now_dt)["repos"] if r["eligible"]]


def precheck(con: sqlite3.Connection | None = None, *, now_dt: datetime | None = None) -> int:
    """Deterministic gardener precheck: count eligible repositories (0 -> skip AI step)."""
    return len(eligible_repos(con, now_dt=now_dt))


def overview(
    con: sqlite3.Connection,
    *,
    repo: str | None = None,
    proposal_status: str | None = None,
    runs_limit: int = 30,
    window_days: int = DEFAULT_RECURRENCE_WINDOW_DAYS,
    now_dt: datetime | None = None,
) -> dict:
    """Return full gardener dashboard overview: global config, per-repo status, proposals, runs, and recurrence."""
    st = status(con, now_dt=now_dt)
    repos = st["repos"]
    if repo is not None:
        if not any(r["repo"] == repo for r in repos):
            raise GardenerNotFound(f"설정에 없는 레포예요: {repo}")
        repos = [r for r in repos if r["repo"] == repo]
        pending_count = sum(r["pending_proposals_count"] for r in repos)
    else:
        pending_count = st["pending_proposals_count"]

    proposals = list_proposals(con, repo=repo, status=proposal_status, limit=100)
    runs = list_runs(con, repo=repo, limit=runs_limit, finalize=False)
    recurrence = recurrence_metrics(con, repo=repo, window_days=window_days, now_dt=now_dt)
    return {
        "global_enabled": st["global_enabled"],
        "garden": {"enabled": st["global_enabled"]},
        "eligible_count": sum(1 for r in repos if r["eligible"]),
        "pending_proposals_count": pending_count,
        "repos": repos,
        "proposals": proposals,
        "runs": runs,
        "recurrence": recurrence,
    }
