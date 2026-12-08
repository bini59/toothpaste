"""Structured AI review findings: extraction, PR-level deduplication, queries, and status updates."""
from __future__ import annotations

import json
import re
import sqlite3

from .storage.records import now

FINDING_CATEGORIES = (
    "type-safety",
    "dead-code",
    "test-missing",
    "boundary",
    "naming",
    "comment",
    "security",
    "other",
)
FINDING_STATUSES = ("open", "encoded", "wontfix")

_FENCE_OPEN_RE = re.compile(r"^[ \t]{0,3}(`{3,}|~{3,})[ \t]*(.*)$")
_FENCE_CLOSE_RE = re.compile(r"^[ \t]{0,3}(`+|~+)[ \t]*$")
_FINDINGS_INFO_RE = re.compile(r"^(?:findings(?:\s+json)?|json\s+findings)$", re.IGNORECASE)
_LEADING_DOT_SLASH_RE = re.compile(r"^(?:\./)+")
_TRAILING_LINE_RE = re.compile(r":\d+(?:-\d+)?$")
_HEADING_RE = re.compile(r"^[ \t]{0,3}(#{1,6})[ \t]+(.+?)[ \t]*#*[ \t]*$")
_FINDINGS_HEADING_RE = re.compile(r"^findings\b", re.IGNORECASE)
_HR_RE = re.compile(r"^(?:(?:-[ \t]*){3,}|(?:\*[ \t]*){3,}|(?:_[ \t]*){3,})$")
_TABLE_SEP_RE = re.compile(r"^\|?[\s:-]+\|[\s|:-]*$")
_LIST_PREFIX_RE = re.compile(r"^(?:[-*+]|\d+[.)])\s+")
_PRE_EXISTING_RE = re.compile(r"\bpre-existing\b", re.IGNORECASE)
_NO_FINDINGS_EXACT = frozenset({
    "없음",
    "없습니다",
    "특이사항 없음",
    "특이사항 없습니다",
    "지적 사항 없음",
    "지적 사항 없습니다",
    "지적사항 없음",
    "지적사항 없습니다",
    "새로운 지적 없음",
    "신규 지적 없음",
    "발견된 문제 없음",
    "발견된 지적 없음",
    "이슈 없음",
    "문제 없음",
    "해당 없음",
    "none",
    "n/a",
    "no findings",
    "no new findings",
    "no issues",
    "no issues found",
    "nothing",
})
_NO_FINDINGS_KO_RE = re.compile(
    r"^(?:새로운|신규|추가|발견된)?\s*(?:지적\s*사항|지적|이슈|문제)(?:이|가|은|는)?\s*없(?:음|습니다)\.?$"
)
_NO_FINDINGS_EN_RE = re.compile(
    r"^no\s+(?:new\s+)?(?:findings|issues)(?:\s+(?:found|in\s+(?:this\s+)?(?:pr|diff|round(?:\s+\d+)?)|for\s+this\s+pr))?\.?$",
    re.IGNORECASE,
)


class FindingError(ValueError):
    """Raised on invalid review_findings queries or status updates."""


def _text(value: object) -> str:
    return "" if value is None else str(value).strip()


def normalize_path(path: str) -> str:
    """Normalize a file path for consistent deduplication and grouping."""
    p = _text(path).replace("\\", "/")
    p = _LEADING_DOT_SLASH_RE.sub("", p)
    return _TRAILING_LINE_RE.sub("", p)


def normalize_category(category: object) -> str:
    cat = _text(category).lower()
    return cat if cat in FINDING_CATEGORIES else "other"


def finding_dedup_key(category: str, path: str, symbol: str, summary: str) -> tuple[str, ...]:
    """Build a PR-scoped deduplication key across review rounds."""
    cat = normalize_category(category)
    norm_path = normalize_path(path)
    norm_symbol = _text(symbol)
    if norm_path or norm_symbol:
        return (cat, norm_path, norm_symbol)
    norm_summary = " ".join(_text(summary).lower().split())
    return (cat, "", "", norm_summary)


def _is_closing_fence(line: str, fence_char: str, fence_len: int) -> bool:
    m = _FENCE_CLOSE_RE.match(line)
    if not m:
        return False
    marker = m.group(1)
    return marker[0] == fence_char and len(marker) >= fence_len


def extract_findings_blocks(markdown: str) -> tuple[str, list[str]]:
    """Strip top-level ```findings fenced blocks from review markdown and return (clean_markdown, raw_blocks).

    Respects outer fenced code blocks (e.g. a 4-backtick block documenting an example ```findings block) and
    leaves normal ```json blocks untouched. Unclosed top-level findings blocks reaching EOF are also stripped.
    """
    clean_lines: list[str] = []
    blocks: list[str] = []
    outer_fence: tuple[str, int] | None = None
    findings_fence: tuple[str, int] | None = None
    current_block: list[str] = []

    for line in (markdown or "").splitlines():
        if findings_fence is not None:
            if _is_closing_fence(line, findings_fence[0], findings_fence[1]):
                blocks.append("\n".join(current_block))
                findings_fence = None
                current_block = []
            else:
                current_block.append(line)
            continue

        if outer_fence is not None:
            clean_lines.append(line)
            if _is_closing_fence(line, outer_fence[0], outer_fence[1]):
                outer_fence = None
            continue

        m = _FENCE_OPEN_RE.match(line)
        if m:
            marker, raw_info = m.group(1), m.group(2).strip()
            fence_char = marker[0]
            if not (fence_char == "`" and "`" in raw_info):
                if _FINDINGS_INFO_RE.match(raw_info):
                    findings_fence = (fence_char, len(marker))
                    current_block = []
                    continue
                outer_fence = (fence_char, len(marker))
        clean_lines.append(line)

    if findings_fence is not None:
        blocks.append("\n".join(current_block))

    cleaned = re.sub(r"\n{3,}", "\n\n", "\n".join(clean_lines)).strip()
    return cleaned, blocks


def parse_findings_payload(raw_json: str) -> tuple[list[dict[str, str]], list[str]]:
    """Parse structured findings JSON into normalized finding dicts with non-fatal warnings."""
    if not (raw_json or "").strip():
        return [], []
    try:
        payload = json.loads(raw_json)
    except json.JSONDecodeError as e:
        return [], [f"invalid findings JSON: {e}"]

    if isinstance(payload, dict) and isinstance(payload.get("findings"), list):
        items = payload["findings"]
    elif isinstance(payload, list):
        items = payload
    else:
        return [], ["findings JSON must be a list of objects"]

    parsed: list[dict[str, str]] = []
    warnings: list[str] = []
    for idx, item in enumerate(items):
        if not isinstance(item, dict):
            warnings.append(f"findings[{idx}] must be an object")
            continue
        pre_existing = item.get("pre_existing")
        is_pre_existing = (
            _text(item.get("severity")).lower() == "pre-existing"
            or pre_existing is True
            or (isinstance(pre_existing, str) and pre_existing.strip().lower() == "true")
        )
        if is_pre_existing:
            continue
        summary = _text(item.get("summary"))
        if not summary:
            warnings.append(f"findings[{idx}] missing summary")
            continue
        parsed.append({
            "category": normalize_category(item.get("category")),
            "path": normalize_path(_text(item.get("path"))),
            "symbol": _text(item.get("symbol")),
            "summary": summary,
            "rule_candidate": _text(item.get("rule_candidate")),
        })
    return parsed, warnings


def parse_findings_blocks(blocks: list[str]) -> tuple[list[dict[str, str]], list[str]]:
    """Parse multiple extracted findings blocks and combine items and warnings."""
    all_findings: list[dict[str, str]] = []
    all_warnings: list[str] = []
    for block in blocks:
        items, warnings = parse_findings_payload(block)
        all_findings.extend(items)
        all_warnings.extend(warnings)
    return all_findings, all_warnings


def has_findings_section_items(markdown: str) -> bool:
    """Return True if markdown has substantive non-pre-existing items under a Findings heading."""
    fence: tuple[str, int] | None = None
    section_level: int | None = None
    in_pre_existing_sub = False

    for line in (markdown or "").splitlines():
        if fence is not None:
            if _is_closing_fence(line, fence[0], fence[1]):
                fence = None
            continue

        fence_match = _FENCE_OPEN_RE.match(line)
        if fence_match:
            marker, raw_info = fence_match.group(1), fence_match.group(2).strip()
            if not (marker[0] == "`" and "`" in raw_info):
                fence = (marker[0], len(marker))
                continue

        heading_match = _HEADING_RE.match(line)
        if heading_match:
            level = len(heading_match.group(1))
            title = heading_match.group(2).strip()
            if section_level is None:
                if _FINDINGS_HEADING_RE.match(title):
                    section_level = level
                    in_pre_existing_sub = False
            elif level <= section_level:
                section_level = level if _FINDINGS_HEADING_RE.match(title) else None
                in_pre_existing_sub = False
            else:
                in_pre_existing_sub = bool(_PRE_EXISTING_RE.search(title))
            continue

        if section_level is None or in_pre_existing_sub:
            continue

        stripped = line.strip()
        if not stripped or _HR_RE.match(stripped) or _TABLE_SEP_RE.match(stripped):
            continue

        text = _LIST_PREFIX_RE.sub("", stripped).strip()
        if not text or _PRE_EXISTING_RE.search(text):
            continue

        norm = text.strip("*_() \t").rstrip(".!").strip("*_() \t")
        low = " ".join(norm.lower().split())
        if not low:
            continue
        if low in _NO_FINDINGS_EXACT or _NO_FINDINGS_KO_RE.match(low) or _NO_FINDINGS_EN_RE.match(low):
            continue
        return True

    return False


def save_findings(
    con: sqlite3.Connection,
    review_id: int,
    findings: list[dict[str, str]],
    *,
    repo: str | None = None,
    pr_url: str | None = None,
    head_sha: str | None = None,
    created_at: str | None = None,
) -> dict[str, int]:
    """Persist AI review findings (`reviews.source IS NULL`) with PR-level deduplication."""
    rv = con.execute(
        "SELECT id, pr_url, head_sha, source, created_at FROM reviews WHERE id=?",
        (review_id,),
    ).fetchone()
    if not rv or rv["source"] is not None:
        return {"saved": 0, "skipped_duplicate": 0}

    resolved_pr_url = pr_url if pr_url is not None else (rv["pr_url"] or "")
    resolved_head_sha = head_sha if head_sha is not None else (rv["head_sha"] or "")
    resolved_created_at = created_at if created_at is not None else (rv["created_at"] or now())
    if repo is None:
        pr_row = con.execute("SELECT repo FROM prs WHERE url=?", (resolved_pr_url,)).fetchone()
        resolved_repo = (pr_row["repo"] or "") if pr_row else ""
    else:
        resolved_repo = repo

    existing = con.execute(
        "SELECT category, path, symbol, summary FROM review_findings WHERE pr_url=?",
        (resolved_pr_url,),
    ).fetchall()
    seen = {
        finding_dedup_key(r["category"], r["path"], r["symbol"], r["summary"])
        for r in existing
    }

    saved = 0
    skipped = 0
    for item in findings:
        summary = _text(item.get("summary"))
        if not summary:
            continue
        category = normalize_category(item.get("category"))
        path = normalize_path(_text(item.get("path")))
        symbol = _text(item.get("symbol"))
        rule_candidate = _text(item.get("rule_candidate"))
        key = finding_dedup_key(category, path, symbol, summary)
        if key in seen:
            skipped += 1
            continue
        seen.add(key)
        con.execute(
            """INSERT INTO review_findings(
                   review_id, repo, pr_url, head_sha, category, path, symbol, summary, rule_candidate,
                   status, encoded_by, created_at
               ) VALUES(?,?,?,?,?,?,?,?,?,'open',NULL,?)""",
            (
                review_id,
                resolved_repo,
                resolved_pr_url,
                resolved_head_sha,
                category,
                path,
                symbol,
                summary,
                rule_candidate,
                resolved_created_at,
            ),
        )
        saved += 1

    return {"saved": saved, "skipped_duplicate": skipped}


def list_findings(
    con: sqlite3.Connection,
    *,
    repo: str | None = None,
    status: str | None = None,
    category: str | None = None,
    pr_url: str | None = None,
    dedup_pr: bool = False,
    limit: int | None = None,
) -> list[dict]:
    """Query review_findings with optional filters and PR-level deduplication."""
    if status is not None and status not in FINDING_STATUSES:
        raise FindingError(f"invalid status: {status!r} (expected one of {', '.join(FINDING_STATUSES)})")
    if category is not None and category not in FINDING_CATEGORIES:
        raise FindingError(f"invalid category: {category!r} (expected one of {', '.join(FINDING_CATEGORIES)})")
    if limit is not None and limit < 1:
        raise FindingError(f"limit must be >= 1, got {limit}")

    clauses: list[str] = []
    params: list[object] = []
    if repo is not None:
        clauses.append("repo=?")
        params.append(repo)
    if status is not None:
        clauses.append("status=?")
        params.append(status)
    if category is not None:
        clauses.append("category=?")
        params.append(category)
    if pr_url is not None:
        clauses.append("pr_url=?")
        params.append(pr_url)

    where = (" WHERE " + " AND ".join(clauses)) if clauses else ""
    sql = f"SELECT * FROM review_findings{where} ORDER BY id ASC"
    if limit is not None and not dedup_pr:
        sql += " LIMIT ?"
        params.append(limit)

    rows = [dict(r) for r in con.execute(sql, params).fetchall()]
    if not dedup_pr:
        return rows

    deduped: list[dict] = []
    seen: set[tuple[str, tuple[str, ...]]] = set()
    for row in rows:
        key = (row["pr_url"], finding_dedup_key(row["category"], row["path"], row["symbol"], row["summary"]))
        if key in seen:
            continue
        seen.add(key)
        deduped.append(row)
        if limit is not None and len(deduped) >= limit:
            break
    return deduped


def summarize_findings(
    con: sqlite3.Connection,
    *,
    repo: str | None = None,
    status: str | None = "open",
    min_occurrences: int = 1,
) -> list[dict]:
    """Aggregate findings by (category, path, symbol) counting distinct PRs."""
    if status not in (None, "all") and status not in FINDING_STATUSES:
        raise FindingError(f"invalid status: {status!r} (expected one of {', '.join(FINDING_STATUSES)}, all)")
    if min_occurrences < 1:
        raise FindingError(f"min_occurrences must be >= 1, got {min_occurrences}")

    effective_status = None if status == "all" else status
    rows = list_findings(con, repo=repo, status=effective_status)

    groups: dict[tuple[str, str, str], dict] = {}
    for row in rows:
        cat = normalize_category(row["category"])
        path = normalize_path(row["path"])
        symbol = _text(row["symbol"])
        gkey = (cat, path, symbol)
        entry = groups.get(gkey)
        if entry is None:
            entry = {
                "category": cat,
                "path": path,
                "symbol": symbol,
                "pr_urls": [],
                "_pr_set": set(),
                "finding_ids": [],
                "finding_count": 0,
                "summaries": [],
                "_summary_set": set(),
                "rule_candidates": [],
                "_rule_set": set(),
                "first_seen": row["created_at"],
                "last_seen": row["created_at"],
            }
            groups[gkey] = entry
        entry["finding_ids"].append(row["id"])
        entry["finding_count"] += 1
        if row["pr_url"] not in entry["_pr_set"]:
            entry["_pr_set"].add(row["pr_url"])
            entry["pr_urls"].append(row["pr_url"])
        summary = _text(row["summary"])
        if summary and summary not in entry["_summary_set"]:
            entry["_summary_set"].add(summary)
            entry["summaries"].append(summary)
        rule = _text(row["rule_candidate"])
        if rule and rule not in entry["_rule_set"]:
            entry["_rule_set"].add(rule)
            entry["rule_candidates"].append(rule)
        if row["created_at"] < entry["first_seen"]:
            entry["first_seen"] = row["created_at"]
        if row["created_at"] > entry["last_seen"]:
            entry["last_seen"] = row["created_at"]

    out: list[dict] = []
    for entry in groups.values():
        pr_count = len(entry["pr_urls"])
        if pr_count < min_occurrences:
            continue
        entry.pop("_pr_set")
        entry.pop("_summary_set")
        entry.pop("_rule_set")
        entry["pr_count"] = pr_count
        out.append(entry)

    out.sort(key=lambda g: g["last_seen"], reverse=True)
    out.sort(key=lambda g: g["pr_count"], reverse=True)
    return out


def update_findings_status(
    con: sqlite3.Connection,
    finding_ids: list[int],
    status: str,
    *,
    encoded_by: str | None = None,
) -> list[dict]:
    """Update status (and optionally encoded_by) for one or more review_findings rows."""
    if status not in FINDING_STATUSES:
        raise FindingError(f"invalid status: {status!r} (expected one of {', '.join(FINDING_STATUSES)})")
    if not finding_ids:
        raise FindingError("at least one finding id is required")

    ids: list[int] = []
    seen_ids: set[int] = set()
    for raw_id in finding_ids:
        try:
            fid = int(raw_id)
        except (TypeError, ValueError):
            raise FindingError(f"invalid finding id: {raw_id!r}") from None
        if fid not in seen_ids:
            seen_ids.add(fid)
            ids.append(fid)

    placeholders = ",".join("?" * len(ids))
    existing = {
        r["id"]
        for r in con.execute(f"SELECT id FROM review_findings WHERE id IN ({placeholders})", ids).fetchall()
    }
    missing = [fid for fid in ids if fid not in existing]
    if missing:
        raise FindingError(f"finding id not found: {', '.join(str(x) for x in missing)}")

    with con:
        if encoded_by is not None:
            resolved_encoded_by = encoded_by.strip() or None
            con.execute(
                f"UPDATE review_findings SET status=?, encoded_by=? WHERE id IN ({placeholders})",
                [status, resolved_encoded_by, *ids],
            )
        elif status == "open":
            con.execute(
                f"UPDATE review_findings SET status=?, encoded_by=NULL WHERE id IN ({placeholders})",
                [status, *ids],
            )
        else:
            con.execute(
                f"UPDATE review_findings SET status=? WHERE id IN ({placeholders})",
                [status, *ids],
            )

    return [
        dict(r)
        for r in con.execute(
            f"SELECT * FROM review_findings WHERE id IN ({placeholders}) ORDER BY id ASC",
            ids,
        ).fetchall()
    ]
