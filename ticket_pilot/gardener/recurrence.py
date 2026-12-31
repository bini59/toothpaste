"""Before/after review_findings recurrence metrics for completed gardener tickets (approved proposals and auto_ticket runs)."""
from __future__ import annotations

import re
import sqlite3
from collections import Counter
from datetime import datetime, timedelta

from .. import review_findings
from .common import (
    GardenerError,
    _is_pos_int,
    _json_list,
    _parse_tags,
    _parse_ts,
    _utc_now,
)

DEFAULT_RECURRENCE_WINDOW_DAYS = 30

_ALL_CATEGORIES = review_findings.FINDING_CATEGORIES
_SPECIFIC_CATEGORIES = tuple(c for c in _ALL_CATEGORIES if c != "other")
_HYPHENATED_CATEGORIES = ("type-safety", "dead-code", "test-missing")
_SHORT_TEXT_WORD_CATEGORIES = ("boundary", "naming", "security")
_KOREAN_CATEGORY_LABELS = {
    "타입 안전성": "type-safety",
    "불필요 코드": "dead-code",
    "테스트 누락": "test-missing",
    "경계/검증": "boundary",
    "경계": "boundary",
    "네이밍": "naming",
    "주석": "comment",
    "보안": "security",
    "기타": "other",
}
_LABELED_CATEGORY_RE = re.compile(
    r"(?i)(?<![A-Za-z0-9_-])(?:category|카테고리|유형)[`\"'*]*\s*[:=]\s*[`\"'*\[]*\s*("
    + "|".join(re.escape(c) for c in _ALL_CATEGORIES)
    + r")(?![A-Za-z0-9_-])"
)
_LABELED_KO_CATEGORY_RE = re.compile(
    r"(?i)(?<![A-Za-z0-9_-])(?:category|카테고리|유형)[`\"'*]*\s*[:=]\s*[`\"'*\[]*\s*("
    + "|".join(re.escape(k) for k in sorted(_KOREAN_CATEGORY_LABELS, key=len, reverse=True))
    + r")"
)
_DELIMITED_CAT_PATTERN = "|".join(re.escape(c) for c in _SPECIFIC_CATEGORIES)
_DELIMITED_CATEGORY_RE = re.compile(
    rf"(?i)(?:`({_DELIMITED_CAT_PATTERN})`|\[({_DELIMITED_CAT_PATTERN})\])"
)
_HYPHENATED_CATEGORY_RE = re.compile(
    r"(?i)(?<![A-Za-z0-9_-])(" + "|".join(re.escape(c) for c in _HYPHENATED_CATEGORIES) + r")(?![A-Za-z0-9_-])"
)
_SHORT_TEXT_CATEGORY_RE = re.compile(
    r"(?i)(?<![A-Za-z0-9_-])(" + "|".join(re.escape(c) for c in _SHORT_TEXT_WORD_CATEGORIES) + r")(?![A-Za-z0-9_-])"
)


def _strip_gardener_title_prefix(title: str, repo_name: str) -> str:
    cleaned = re.sub(r"(?i)^\s*\[gardener\]\s*", "", title or "")
    if repo_name:
        cleaned = re.sub(rf"(?i)^\s*\[{re.escape(repo_name)}\]\s*", "", cleaned)
    return cleaned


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


def _ticket_pr_info(
    con: sqlite3.Connection,
    resolved_gid: str | None,
) -> tuple[set[str], list[int], datetime | None, datetime | None]:
    ticket_pr_urls: set[str] = set()
    ticket_pr_numbers: list[int] = []
    max_prod_at: datetime | None = None
    max_merged_at: datetime | None = None
    if not resolved_gid:
        return ticket_pr_urls, ticket_pr_numbers, max_prod_at, max_merged_at
    pr_rows = con.execute("SELECT * FROM prs WHERE ticket_gid = ?", (resolved_gid,)).fetchall()
    for pr in pr_rows:
        keys = set(pr.keys())
        if pr["url"]:
            ticket_pr_urls.add(pr["url"])
        if "number" in keys and _is_pos_int(pr["number"]):
            ticket_pr_numbers.append(int(pr["number"]))
        if "prod_at" in keys:
            pt = _parse_ts(pr["prod_at"])
            if pt is not None and (max_prod_at is None or pt > max_prod_at):
                max_prod_at = pt
        if "merged_at" in keys:
            mt = _parse_ts(pr["merged_at"])
            if mt is not None and (max_merged_at is None or mt > max_merged_at):
                max_merged_at = mt
    return ticket_pr_urls, ticket_pr_numbers, max_prod_at, max_merged_at


def _resolve_completed_dt(
    t: sqlite3.Row | None,
    *,
    max_prod_at: datetime | None,
    max_merged_at: datetime | None,
    fallback_ts: str | None,
) -> datetime | None:
    if t is not None:
        if t["skip"]:
            return None
        is_done = bool(t["completed"] == 1 or (t["stage"] or "") == "done" or max_prod_at is not None)
    else:
        is_done = max_prod_at is not None
    if not is_done:
        return None

    done_ts: datetime | None = None
    if t is not None:
        t_keys = set(t.keys())
        if "done_at" in t_keys:
            done_ts = _parse_ts(t["done_at"])
    return (
        done_ts
        or max_prod_at
        or max_merged_at
        or (_parse_ts(t["asana_modified_at"]) if t is not None else None)
        or (_parse_ts(t["last_seen"]) if t is not None else None)
        or _parse_ts(fallback_ts)
    )


def _repo_encoded_findings(con: sqlite3.Connection, repo_name: str) -> list[tuple[str, str, str, str]]:
    rows = con.execute(
        """SELECT encoded_by, category, path, symbol
           FROM review_findings
           WHERE repo = ? AND status = 'encoded' AND COALESCE(encoded_by, '') != ''""",
        (repo_name,),
    ).fetchall()
    out: list[tuple[str, str, str, str]] = []
    for r in rows:
        enc = (r["encoded_by"] or "").strip()
        if not enc:
            continue
        out.append((
            enc,
            review_findings.normalize_category(r["category"]),
            review_findings.normalize_path(r["path"] or ""),
            (r["symbol"] or "").strip(),
        ))
    return out


def _encoded_by_matches(
    encoded_by: str,
    *,
    token_refs: list[str],
    url_refs: list[str],
    pr_numbers: list[int],
) -> bool:
    enc = encoded_by.strip()
    if not enc:
        return False
    enc_low = enc.lower()
    for ref in url_refs:
        if enc_low == ref.lower():
            return True
        if re.search(rf"(?i)(?<![A-Za-z0-9_/-]){re.escape(ref)}(?![A-Za-z0-9_-])", enc):
            return True
    for ref in token_refs:
        if enc_low == ref.lower():
            return True
        if re.search(rf"(?i)(?<![A-Za-z0-9_-]){re.escape(ref)}(?![A-Za-z0-9_-])", enc):
            return True
    for num in pr_numbers:
        if re.search(rf"(?i)\bPR\s*#{num}(?!\d)", enc):
            return True
    return False


def _extract_category_from_metadata(
    ticket_row: sqlite3.Row | None,
    run_row: sqlite3.Row,
) -> str | None:
    if ticket_row is not None:
        for tag in _parse_tags(ticket_row["tags"]):
            low = tag.lower()
            if low in _ALL_CATEGORIES:
                return low

    repo_name = run_row["repo"] or ""
    ticket_name = _strip_gardener_title_prefix(
        (ticket_row["name"] or "") if ticket_row is not None else "",
        repo_name,
    )
    ticket_notes = (ticket_row["notes"] or "") if ticket_row is not None else ""
    run_note = run_row["note"] or ""
    run_summary = run_row["summary"] or ""
    if repo_name and run_summary.lower().startswith(f"{repo_name.lower()}:"):
        run_summary = run_summary[len(repo_name) + 1:].strip()

    for text in (ticket_notes, ticket_name, run_note, run_summary):
        if not text:
            continue
        m = _LABELED_CATEGORY_RE.search(text)
        if m:
            return review_findings.normalize_category(m.group(1))
        m_ko = _LABELED_KO_CATEGORY_RE.search(text)
        if m_ko:
            return _KOREAN_CATEGORY_LABELS[m_ko.group(1)]

    for text in (ticket_name, ticket_notes, run_note, run_summary):
        if not text:
            continue
        m = _HYPHENATED_CATEGORY_RE.search(text)
        if m:
            return review_findings.normalize_category(m.group(1))

    for text in (ticket_name, ticket_notes, run_note, run_summary):
        if not text:
            continue
        m = _DELIMITED_CATEGORY_RE.search(text)
        if m:
            return review_findings.normalize_category(m.group(1) or m.group(2))

    for text in (ticket_name, run_note, run_summary):
        if not text:
            continue
        m = _SHORT_TEXT_CATEGORY_RE.search(text)
        if m:
            return review_findings.normalize_category(m.group(1))

    return None


def _resolve_auto_ticket_meta(
    encoded_findings: list[tuple[str, str, str, str]],
    *,
    ticket_row: sqlite3.Row | None,
    run_row: sqlite3.Row,
    raw_ticket: str,
    ticket_key: str | None,
    ticket_gid: str | None,
    ticket_url: str | None,
    ticket_pr_urls: set[str],
    ticket_pr_numbers: list[int],
) -> tuple[str | None, str, str]:
    token_refs: list[str] = []
    for ref in (ticket_key, ticket_gid, raw_ticket):
        if ref and ref.strip() and ref.strip() not in token_refs:
            token_refs.append(ref.strip())
    url_refs: list[str] = []
    for u in (ticket_url, *sorted(ticket_pr_urls)):
        if u and u.strip() and u.strip() not in url_refs:
            url_refs.append(u.strip())

    matched: list[tuple[str, str, str]] = [
        (cat, path, symbol)
        for enc, cat, path, symbol in encoded_findings
        if _encoded_by_matches(enc, token_refs=token_refs, url_refs=url_refs, pr_numbers=ticket_pr_numbers)
    ]
    if matched:
        counts = Counter(cat for cat, _, _ in matched)
        chosen_cat = min(counts.items(), key=lambda kv: (-kv[1], kv[0] == "other", kv[0]))[0]
        cat_rows = [(path, symbol) for cat, path, symbol in matched if cat == chosen_cat]
        paths = {p for p, _ in cat_rows if p}
        symbols = {s for _, s in cat_rows if s}
        chosen_path = next(iter(paths)) if len(paths) == 1 else ""
        chosen_symbol = next(iter(symbols)) if len(symbols) == 1 else ""
        return chosen_cat, chosen_path, chosen_symbol

    meta_cat = _extract_category_from_metadata(ticket_row, run_row)
    return meta_cat, "", ""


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


def _build_recurrence_entry(
    con: sqlite3.Connection,
    *,
    proposal_id: int | None,
    repo_name: str,
    title: str,
    category: str,
    path: str,
    symbol: str,
    ticket_key: str | None,
    ticket_gid: str | None,
    ticket_url: str | None,
    decided_at: str | None,
    completed_dt: datetime,
    ticket_pr_urls: set[str],
    validated_window: int,
    current_dt: datetime,
    findings_cache: dict[str, list[tuple[datetime, str, str]]],
    reviewed_cache: dict[str, list[tuple[datetime, str]]],
) -> dict:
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

    return {
        "proposal_id": proposal_id,
        "repo": repo_name,
        "title": title,
        "category": category,
        "path": path,
        "symbol": symbol,
        "ticket_key": ticket_key,
        "ticket_gid": ticket_gid,
        "ticket_url": ticket_url,
        "decided_at": decided_at,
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
    }


def recurrence_metrics(
    con: sqlite3.Connection,
    *,
    repo: str | None = None,
    window_days: int = DEFAULT_RECURRENCE_WINDOW_DAYS,
    now_dt: datetime | None = None,
) -> dict:
    """Compute before/after category review_findings recurrence metrics for completed gardener tickets."""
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
    encoded_cache: dict[str, list[tuple[str, str, str, str]]] = {}
    seen_gids: set[str] = set()
    seen_keys: set[str] = set()
    tickets: list[dict] = []

    for row in prop_rows:
        t = _lookup_ticket(con, row["ticket_gid"], row["ticket_key"])
        resolved_gid = t["gid"] if t else row["ticket_gid"]
        if row["ticket_gid"]:
            seen_gids.add(row["ticket_gid"].strip())
        if resolved_gid:
            seen_gids.add(resolved_gid.strip())
        if row["ticket_key"]:
            seen_keys.add(row["ticket_key"].strip().lower())
        if t is not None and t["key"]:
            seen_keys.add(t["key"].strip().lower())

        category = _resolve_proposal_category(con, row)
        if not category:
            continue

        ticket_pr_urls, _, max_prod_at, max_merged_at = _ticket_pr_info(con, resolved_gid)
        completed_dt = _resolve_completed_dt(
            t,
            max_prod_at=max_prod_at,
            max_merged_at=max_merged_at,
            fallback_ts=row["decided_at"],
        )
        if completed_dt is None:
            continue

        tickets.append(
            _build_recurrence_entry(
                con,
                proposal_id=row["id"],
                repo_name=row["repo"],
                title=row["title"],
                category=category,
                path=row["path"] or "",
                symbol=row["symbol"] or "",
                ticket_key=row["ticket_key"],
                ticket_gid=resolved_gid,
                ticket_url=row["ticket_url"],
                decided_at=row["decided_at"],
                completed_dt=completed_dt,
                ticket_pr_urls=ticket_pr_urls,
                validated_window=validated_window,
                current_dt=current_dt,
                findings_cache=findings_cache,
                reviewed_cache=reviewed_cache,
            )
        )

    run_clauses = ["status = 'created'"]
    run_params: list[object] = []
    if repo is not None:
        run_clauses.append("repo = ?")
        run_params.append(repo)

    run_rows = con.execute(
        f"SELECT * FROM gardener_runs WHERE {' AND '.join(run_clauses)} ORDER BY id DESC",
        run_params,
    ).fetchall()

    for run_row in run_rows:
        repo_name = run_row["repo"]
        raw_tickets = [
            item.strip()
            for item in _json_list(run_row["tickets_json"])
            if isinstance(item, str) and item.strip()
        ]
        for raw_ticket in raw_tickets:
            if raw_ticket in seen_gids or raw_ticket.lower() in seen_keys:
                continue

            t = _lookup_ticket(con, raw_ticket, raw_ticket)
            if t is not None:
                resolved_gid: str | None = t["gid"]
                resolved_key: str | None = t["key"] or (None if raw_ticket == t["gid"] else raw_ticket)
                resolved_url: str | None = t["url"]
            else:
                resolved_gid = raw_ticket if ":" in raw_ticket else None
                resolved_key = None if resolved_gid == raw_ticket else raw_ticket
                resolved_url = None

            if (resolved_gid and resolved_gid in seen_gids) or (
                resolved_key and resolved_key.strip().lower() in seen_keys
            ):
                continue

            ticket_pr_urls, ticket_pr_numbers, max_prod_at, max_merged_at = _ticket_pr_info(con, resolved_gid)
            completed_dt = _resolve_completed_dt(
                t,
                max_prod_at=max_prod_at,
                max_merged_at=max_merged_at,
                fallback_ts=run_row["finished_at"] or run_row["started_at"] or run_row["created_at"],
            )
            if completed_dt is None:
                continue

            if repo_name not in encoded_cache:
                encoded_cache[repo_name] = _repo_encoded_findings(con, repo_name)

            category, path, symbol = _resolve_auto_ticket_meta(
                encoded_cache[repo_name],
                ticket_row=t,
                run_row=run_row,
                raw_ticket=raw_ticket,
                ticket_key=resolved_key,
                ticket_gid=resolved_gid,
                ticket_url=resolved_url,
                ticket_pr_urls=ticket_pr_urls,
                ticket_pr_numbers=ticket_pr_numbers,
            )
            if not category:
                continue

            if resolved_gid:
                seen_gids.add(resolved_gid)
            if resolved_key:
                seen_keys.add(resolved_key.strip().lower())
            seen_keys.add(raw_ticket.lower())

            title = (t["name"] if t is not None and t["name"] else "") or run_row["summary"] or resolved_key or raw_ticket
            tickets.append(
                _build_recurrence_entry(
                    con,
                    proposal_id=None,
                    repo_name=repo_name,
                    title=title,
                    category=category,
                    path=path,
                    symbol=symbol,
                    ticket_key=resolved_key,
                    ticket_gid=resolved_gid,
                    ticket_url=resolved_url,
                    decided_at=None,
                    completed_dt=completed_dt,
                    ticket_pr_urls=ticket_pr_urls,
                    validated_window=validated_window,
                    current_dt=current_dt,
                    findings_cache=findings_cache,
                    reviewed_cache=reviewed_cache,
                )
            )

    tickets.sort(
        key=lambda item: (
            item["completed_at"],
            item["proposal_id"] if item["proposal_id"] is not None else -1,
            item["ticket_key"] or item["ticket_gid"] or "",
        ),
        reverse=True,
    )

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
