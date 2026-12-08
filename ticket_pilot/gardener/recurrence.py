"""Before/after review_findings recurrence metrics for completed approved gardener tickets."""
from __future__ import annotations

import sqlite3
from datetime import datetime, timedelta

from .. import review_findings
from .common import (
    GardenerError,
    _is_pos_int,
    _json_list,
    _parse_ts,
    _utc_now,
)

DEFAULT_RECURRENCE_WINDOW_DAYS = 30


def _validate_window_days(window_days: int) -> int:
    if isinstance(window_days, bool) or not isinstance(window_days, int) or window_days < 1 or window_days > 365:
        raise GardenerError("window_days는 1~365 사이 정수여야 해요")
    return window_days


def _resolve_proposal_category(con: sqlite3.Connection, row: sqlite3.Row) -> str | None:
    raw_category = (row["category"] or "").strip()
    if raw_category:
        return review_findings.normalize_category(raw_category)
    fids = [int(x) for x in _json_list(row["finding_ids_json"]) if _is_pos_int(x)]
    if not fids:
        return None
    ph = ",".join("?" * len(fids))
    cats = {
        review_findings.normalize_category(r["category"])
        for r in con.execute(
            f"SELECT DISTINCT category FROM review_findings WHERE id IN ({ph}) AND COALESCE(category, '') != ''",
            fids,
        ).fetchall()
    }
    if len(cats) == 1:
        return next(iter(cats))
    return None


def _lookup_ticket(con: sqlite3.Connection, ticket_gid: str | None, ticket_key: str | None) -> sqlite3.Row | None:
    if ticket_gid:
        row = con.execute("SELECT * FROM tickets WHERE gid = ?", (ticket_gid,)).fetchone()
        if row:
            return row
    if ticket_key:
        return con.execute("SELECT * FROM tickets WHERE lower(key) = lower(?)", (ticket_key,)).fetchone()
    return None


def _repo_findings(con: sqlite3.Connection, repo_name: str) -> list[tuple[datetime, str, str]]:
    rows = con.execute(
        """SELECT category, pr_url, created_at
           FROM review_findings
           WHERE repo = ? AND status != 'wontfix'""",
        (repo_name,),
    ).fetchall()
    out: list[tuple[datetime, str, str]] = []
    for r in rows:
        ts = _parse_ts(r["created_at"])
        if ts is None:
            continue
        out.append((ts, review_findings.normalize_category(r["category"]), r["pr_url"] or ""))
    return out


def _repo_reviewed_prs(con: sqlite3.Connection, repo_name: str) -> list[tuple[datetime, str]]:
    out: list[tuple[datetime, str]] = []
    review_rows = con.execute(
        """SELECT r.pr_url, r.created_at
           FROM reviews r
           JOIN prs p ON p.url = r.pr_url
           WHERE p.repo = ? AND r.source IS NULL""",
        (repo_name,),
    ).fetchall()
    for r in review_rows:
        ts = _parse_ts(r["created_at"])
        if ts is not None and r["pr_url"]:
            out.append((ts, r["pr_url"]))
    finding_rows = con.execute(
        "SELECT pr_url, created_at FROM review_findings WHERE repo = ?",
        (repo_name,),
    ).fetchall()
    for r in finding_rows:
        ts = _parse_ts(r["created_at"])
        if ts is not None and r["pr_url"]:
            out.append((ts, r["pr_url"]))
    return out


def _compute_status(
    *,
    before_findings: int,
    after_findings: int,
    after_reviewed_prs: int,
    observed_after_days: float,
    rate_delta: float | None,
) -> str:
    if after_findings == 0 and after_reviewed_prs == 0 and observed_after_days < 1.0:
        return "observing"
    if after_findings == 0:
        return "no_recurrence"
    if (before_findings > 0 and after_findings < before_findings) or (rate_delta is not None and rate_delta < 0):
        return "improved"
    if before_findings > 0 and after_findings == before_findings:
        return "unchanged"
    return "recurred"


def _pct_change(before: int, after: int) -> float | None:
    if before <= 0:
        return None
    return round(((after - before) / before) * 100.0, 1)


def recurrence_metrics(
    con: sqlite3.Connection,
    *,
    repo: str | None = None,
    window_days: int = DEFAULT_RECURRENCE_WINDOW_DAYS,
    now_dt: datetime | None = None,
) -> dict:
    """Compute before/after category review_findings recurrence metrics for completed approved gardener tickets."""
    validated_window = _validate_window_days(window_days)
    current_dt = _utc_now(now_dt)

    clauses = [
        "status = 'approved'",
        "(COALESCE(ticket_gid, '') != '' OR COALESCE(ticket_key, '') != '')",
    ]
    params: list[object] = []
    if repo is not None:
        clauses.append("repo = ?")
        params.append(repo)

    prop_rows = con.execute(
        f"SELECT * FROM gardener_proposals WHERE {' AND '.join(clauses)} ORDER BY id DESC",
        params,
    ).fetchall()

    findings_cache: dict[str, list[tuple[datetime, str, str]]] = {}
    reviewed_cache: dict[str, list[tuple[datetime, str]]] = {}
    tickets: list[dict] = []

    for row in prop_rows:
        category = _resolve_proposal_category(con, row)
        if not category:
            continue

        t = _lookup_ticket(con, row["ticket_gid"], row["ticket_key"])
        resolved_gid = t["gid"] if t else row["ticket_gid"]

        ticket_pr_urls: set[str] = set()
        max_prod_at: datetime | None = None
        max_merged_at: datetime | None = None
        if resolved_gid:
            pr_rows = con.execute("SELECT * FROM prs WHERE ticket_gid = ?", (resolved_gid,)).fetchall()
            for pr in pr_rows:
                keys = set(pr.keys())
                if pr["url"]:
                    ticket_pr_urls.add(pr["url"])
                if "prod_at" in keys:
                    pt = _parse_ts(pr["prod_at"])
                    if pt is not None and (max_prod_at is None or pt > max_prod_at):
                        max_prod_at = pt
                if "merged_at" in keys:
                    mt = _parse_ts(pr["merged_at"])
                    if mt is not None and (max_merged_at is None or mt > max_merged_at):
                        max_merged_at = mt

        if t is not None:
            if t["skip"]:
                continue
            is_done = bool(t["completed"] == 1 or (t["stage"] or "") == "done" or max_prod_at is not None)
        else:
            is_done = max_prod_at is not None
        if not is_done:
            continue

        done_ts: datetime | None = None
        if t is not None:
            t_keys = set(t.keys())
            if "done_at" in t_keys:
                done_ts = _parse_ts(t["done_at"])
        completed_dt = (
            done_ts
            or max_prod_at
            or max_merged_at
            or (_parse_ts(t["asana_modified_at"]) if t is not None else None)
            or (_parse_ts(t["last_seen"]) if t is not None else None)
            or _parse_ts(row["decided_at"])
        )
        if completed_dt is None:
            continue

        repo_name = row["repo"]
        if repo_name not in findings_cache:
            findings_cache[repo_name] = _repo_findings(con, repo_name)
            reviewed_cache[repo_name] = _repo_reviewed_prs(con, repo_name)

        before_start = completed_dt - timedelta(days=validated_window)
        after_end = completed_dt + timedelta(days=validated_window)
        observed_after_days = round(
            max(0.0, min((current_dt - completed_dt).total_seconds() / 86400.0, float(validated_window))),
            1,
        )

        before_findings = 0
        after_findings = 0
        before_pr_set: set[str] = set()
        after_pr_set: set[str] = set()

        for ts, cat, pr_url in findings_cache[repo_name]:
            if cat != category or pr_url in ticket_pr_urls:
                continue
            if before_start <= ts <= completed_dt:
                before_findings += 1
                if pr_url:
                    before_pr_set.add(pr_url)
            elif completed_dt < ts <= after_end:
                after_findings += 1
                if pr_url:
                    after_pr_set.add(pr_url)

        before_rev_set: set[str] = set()
        after_rev_set: set[str] = set()
        for ts, pr_url in reviewed_cache[repo_name]:
            if pr_url in ticket_pr_urls:
                continue
            if before_start <= ts <= completed_dt:
                before_rev_set.add(pr_url)
            elif completed_dt < ts <= after_end:
                after_rev_set.add(pr_url)

        before_prs = len(before_pr_set)
        after_prs = len(after_pr_set)
        before_reviewed_prs = len(before_rev_set)
        after_reviewed_prs = len(after_rev_set)
        before_rate = round(before_prs / before_reviewed_prs, 4) if before_reviewed_prs > 0 else None
        after_rate = round(after_prs / after_reviewed_prs, 4) if after_reviewed_prs > 0 else None
        rate_delta = round(after_rate - before_rate, 4) if (before_rate is not None and after_rate is not None) else None
        change_pct = _pct_change(before_findings, after_findings)
        status = _compute_status(
            before_findings=before_findings,
            after_findings=after_findings,
            after_reviewed_prs=after_reviewed_prs,
            observed_after_days=observed_after_days,
            rate_delta=rate_delta,
        )

        tickets.append({
            "proposal_id": row["id"],
            "repo": repo_name,
            "title": row["title"],
            "category": category,
            "path": row["path"] or "",
            "symbol": row["symbol"] or "",
            "ticket_key": row["ticket_key"],
            "ticket_gid": resolved_gid,
            "ticket_url": row["ticket_url"],
            "decided_at": row["decided_at"],
            "completed_at": completed_dt.isoformat(timespec="seconds"),
            "window_days": validated_window,
            "observed_after_days": observed_after_days,
            "before_findings": before_findings,
            "after_findings": after_findings,
            "before_prs": before_prs,
            "after_prs": after_prs,
            "before_reviewed_prs": before_reviewed_prs,
            "after_reviewed_prs": after_reviewed_prs,
            "before_rate": before_rate,
            "after_rate": after_rate,
            "rate_delta": rate_delta,
            "change_pct": change_pct,
            "status": status,
        })

    tickets.sort(key=lambda t: (t["completed_at"], t["proposal_id"]), reverse=True)

    cat_map: dict[str, dict] = {}
    for item in tickets:
        cat = item["category"]
        bucket = cat_map.get(cat)
        if bucket is None:
            bucket = {
                "category": cat,
                "ticket_count": 0,
                "before_findings": 0,
                "after_findings": 0,
                "before_prs": 0,
                "after_prs": 0,
            }
            cat_map[cat] = bucket
        bucket["ticket_count"] += 1
        bucket["before_findings"] += item["before_findings"]
        bucket["after_findings"] += item["after_findings"]
        bucket["before_prs"] += item["before_prs"]
        bucket["after_prs"] += item["after_prs"]

    categories: list[dict] = []
    for bucket in cat_map.values():
        bucket["change_pct"] = _pct_change(bucket["before_findings"], bucket["after_findings"])
        categories.append(bucket)
    categories.sort(key=lambda c: (-c["before_findings"], -c["after_findings"], c["category"]))

    total_before_findings = sum(t["before_findings"] for t in tickets)
    total_after_findings = sum(t["after_findings"] for t in tickets)
    summary = {
        "completed_tickets": len(tickets),
        "before_findings": total_before_findings,
        "after_findings": total_after_findings,
        "before_prs": sum(t["before_prs"] for t in tickets),
        "after_prs": sum(t["after_prs"] for t in tickets),
        "no_recurrence_count": sum(1 for t in tickets if t["status"] == "no_recurrence"),
        "improved_count": sum(1 for t in tickets if t["status"] in ("no_recurrence", "improved")),
        "recurred_count": sum(1 for t in tickets if t["after_findings"] > 0),
        "change_pct": _pct_change(total_before_findings, total_after_findings),
    }

    return {
        "window_days": validated_window,
        "summary": summary,
        "categories": categories,
        "tickets": tickets,
    }
