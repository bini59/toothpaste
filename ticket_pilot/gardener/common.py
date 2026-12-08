"""Shared constants, exceptions, config normalization, and SQLite/ticket helpers for gardener."""
from __future__ import annotations

import argparse
import copy
import json
import sqlite3
from contextlib import contextmanager
from datetime import datetime, timezone

GARDEN_INTERVALS = ("daily", "weekly", "biweekly", "monthly")
GARDEN_INTERVAL_DAYS = {
    "daily": 1,
    "weekly": 7,
    "biweekly": 14,
    "monthly": 30,
}
GARDEN_SCOPES = ("findings", "checks", "reverts")
GARDEN_MODES = ("propose", "auto_ticket")
RUN_TRIGGERS = ("schedule", "manual")
RUN_STATUSES = ("running", "proposed", "created", "noop", "skipped", "failed")
PROPOSAL_STATUSES = ("pending", "approved", "dismissed")
DEFAULT_LOG_TAIL_BYTES = 64 * 1024
MAX_LOG_TAIL_BYTES = 512 * 1024
MANUAL_RUN_TIMEOUT_MIN = 60

GARDEN_KEYS = frozenset({
    "enabled",
    "mode",
    "interval",
    "max_prs",
    "min_occurrences",
    "min_merged_prs",
    "scope",
    "prose_audit",
})
DEFAULT_REPO_GARDEN: dict = {
    "enabled": False,
    "mode": "propose",
    "interval": "weekly",
    "max_prs": 1,
    "min_occurrences": 2,
    "min_merged_prs": 1,
    "scope": ["findings", "checks", "reverts"],
    "prose_audit": False,
}
GARDENER_TAG = "gardener"
GARDENER_TITLE_PREFIX = "[gardener]"
PROSE_AUDIT_TITLE_PREFIX = "[gardener][no-prose]"
GARDENER_META_KEY = "gardener_runs"

_CLOSED_TICKET_STAGES = frozenset({"done", "closed", "skipped"})


class GardenerError(ValueError):
    """Raised on invalid gardener operations or blocked manual audits."""

    def __init__(self, message: str, status: int = 400):
        super().__init__(message)
        self.status = status


class GardenerNotFound(GardenerError):
    """Raised when a requested gardener repository, run, or proposal does not exist."""

    def __init__(self, message: str):
        super().__init__(message, status=404)


class GardenerConflict(GardenerError):
    """Raised when a gardener action conflicts with current state or boundaries."""

    def __init__(self, message: str):
        super().__init__(message, status=409)


def repo_config(repo_entry: dict | None) -> dict:
    """Return normalized per-repo gardener configuration overlaid onto DEFAULT_REPO_GARDEN."""
    raw = (repo_entry or {}).get("garden")
    cfg = copy.deepcopy(DEFAULT_REPO_GARDEN)
    if not isinstance(raw, dict):
        return cfg
    for key in GARDEN_KEYS:
        if key in raw and raw[key] is not None:
            cfg[key] = copy.deepcopy(raw[key])
    return cfg


def _parse_ts(ts: str | None) -> datetime | None:
    if not ts or not isinstance(ts, str):
        return None
    text = ts.strip()
    if not text:
        return None
    if text.endswith("Z"):
        text = text[:-1] + "+00:00"
    try:
        dt = datetime.fromisoformat(text)
    except ValueError:
        return None
    if dt.tzinfo is None:
        return dt.replace(tzinfo=timezone.utc)
    return dt.astimezone(timezone.utc)


def _utc_now(now_dt: datetime | None = None) -> datetime:
    if now_dt is None:
        return datetime.now(timezone.utc)
    if now_dt.tzinfo is None:
        return now_dt.replace(tzinfo=timezone.utc)
    return now_dt.astimezone(timezone.utc)


def _parse_tags(raw: str | None) -> list[str]:
    if not raw:
        return []
    try:
        parsed = json.loads(raw)
    except (ValueError, TypeError):
        return []
    if not isinstance(parsed, list):
        return []
    return [str(x).strip() for x in parsed if str(x).strip()]


def _is_gardener_ticket(name: str | None, tags_raw: str | None, *, prefix: str = GARDENER_TITLE_PREFIX) -> bool:
    low_name = (name or "").lower()
    if prefix.lower() in low_name:
        return True
    if prefix == GARDENER_TITLE_PREFIX:
        return GARDENER_TAG in {t.lower() for t in _parse_tags(tags_raw)}
    return False


def _project_for_repo(doc: dict, repo_name: str) -> dict | None:
    """Choose the primary project linked to `repo_name`, preferring projects with a ticket source."""
    projects = (doc.get("project_map") or {}).get("projects") or []
    candidates: list[tuple[int, int, dict]] = []
    for idx, proj in enumerate(projects):
        links = proj.get("repos") or []
        match = next((r for r in links if r.get("repo") == repo_name), None)
        if not match:
            continue
        has_source = 0 if proj.get("source") in ("asana", "github", "notion") else 1
        is_default = 0 if (match.get("default") or len(links) == 1) else 1
        candidates.append((has_source, is_default, {"idx": idx, **proj}))
    if not candidates:
        return None
    candidates.sort(key=lambda item: (item[0], item[1], item[2]["idx"]))
    chosen = dict(candidates[0][2])
    chosen.pop("idx", None)
    return chosen


def _ticket_tag_for_project(doc: dict, project: dict | None) -> str | None:
    if not project:
        return None
    source = project.get("source")
    if source == "asana":
        return (doc.get("settings") or {}).get("asana_tag") or "tp"
    if source == "github":
        return "tp"
    if source == "notion":
        return ((project.get("notion") or {}).get("tag_option") or "").strip() or None
    return None


def _assignee_for_project(project: dict | None) -> str | None:
    if not project:
        return None
    source = project.get("source")
    if source == "asana":
        return "me"
    if source == "notion":
        cfg = project.get("notion") or {}
        if cfg.get("people_property") and cfg.get("assignee", "me") != "all":
            return "me"
    return None


def _ticket_belongs_to_repo(con: sqlite3.Connection, doc: dict, ticket_row: sqlite3.Row, repo_name: str) -> bool:
    if ticket_row["repo_override"]:
        return ticket_row["repo_override"] == repo_name

    gid = ticket_row["gid"]
    run_repos = {
        r["repo"]
        for r in con.execute(
            "SELECT DISTINCT repo FROM runs WHERE ticket_gid=? AND COALESCE(state, '') != 'abandoned' AND repo IS NOT NULL",
            (gid,),
        ).fetchall()
    }
    pr_repos = {
        r["repo"]
        for r in con.execute(
            "SELECT DISTINCT repo FROM prs WHERE ticket_gid=? AND repo IS NOT NULL",
            (gid,),
        ).fetchall()
    }
    linked = run_repos | pr_repos
    if linked:
        return repo_name in linked

    name = ticket_row["name"] or ""
    low_name = name.lower()
    if f"[{repo_name.lower()}]" in low_name:
        return True

    repos = (doc.get("project_map") or {}).get("repos") or {}
    for other in repos:
        if other != repo_name and f"[{other.lower()}]" in low_name:
            return False

    repo_gh = ((repos.get(repo_name) or {}).get("github") or "").lower()
    if gid.startswith("gh:") and repo_gh:
        gh_part = gid[3:].split("#", 1)[0].lower()
        return gh_part == repo_gh

    pgid = ticket_row["project_gid"]
    if pgid:
        for proj in (doc.get("project_map") or {}).get("projects") or []:
            proj_gid = f"notion:{proj['id']}" if proj.get("source") == "notion" else proj.get("asana_gid")
            if proj_gid != pgid:
                continue
            links = proj.get("repos") or []
            if len(links) == 1 and links[0].get("repo") == repo_name:
                return True
            if any(r.get("repo") == repo_name and r.get("default") for r in links):
                return True
    return False


def _open_gardener_work(
    con: sqlite3.Connection,
    doc: dict,
    repo_name: str,
    *,
    title_prefix: str = GARDENER_TITLE_PREFIX,
) -> tuple[list[dict], list[dict]]:
    open_prs: list[dict] = []
    pr_rows = con.execute(
        """SELECT p.url, p.title, p.number, p.ticket_gid, t.name AS ticket_name, t.tags AS ticket_tags
           FROM prs p LEFT JOIN tickets t ON t.gid = p.ticket_gid
           WHERE p.repo = ? AND UPPER(COALESCE(p.state, '')) = 'OPEN'""",
        (repo_name,),
    ).fetchall()
    for row in pr_rows:
        if title_prefix.lower() in (row["title"] or "").lower() or _is_gardener_ticket(
            row["ticket_name"], row["ticket_tags"], prefix=title_prefix
        ):
            open_prs.append({
                "url": row["url"],
                "number": row["number"],
                "title": row["title"],
                "ticket_gid": row["ticket_gid"],
            })

    open_tickets: list[dict] = []
    ticket_rows = con.execute(
        """SELECT gid, key, name, url, project_gid, repo_override, tags, stage
           FROM tickets
           WHERE completed = 0 AND skip = 0 AND COALESCE(stage, '') NOT IN ('done', 'closed', 'skipped')
           ORDER BY first_seen DESC"""
    ).fetchall()
    for row in ticket_rows:
        if not _is_gardener_ticket(row["name"], row["tags"], prefix=title_prefix):
            continue
        if _ticket_belongs_to_repo(con, doc, row, repo_name):
            open_tickets.append({
                "gid": row["gid"],
                "key": row["key"],
                "name": row["name"],
                "url": row["url"],
                "stage": row["stage"],
            })
    return open_tickets, open_prs


@contextmanager
def _write(con: sqlite3.Connection):
    with con:
        if not con.in_transaction:
            con.execute("BEGIN IMMEDIATE")
        yield


def _is_pos_int(val: object) -> bool:
    return not isinstance(val, bool) and isinstance(val, int) and val > 0


def _normalize_id_list(values: list[int] | None, *, label: str) -> list[int]:
    out: list[int] = []
    seen: set[int] = set()
    for raw in values or []:
        if not _is_pos_int(raw):
            raise GardenerError(f"{label}은 1 이상 정수여야 해요: {raw!r}")
        if raw not in seen:
            seen.add(raw)
            out.append(raw)
    return out


def _json_list(raw: str | None) -> list:
    if not raw:
        return []
    try:
        parsed = json.loads(raw)
    except (ValueError, TypeError):
        return []
    return parsed if isinstance(parsed, list) else []


def _json_evidence(raw: str | None) -> dict | list:
    if not raw:
        return {}
    try:
        parsed = json.loads(raw)
    except (ValueError, TypeError):
        return {}
    return parsed if isinstance(parsed, (dict, list)) else {}


def _row_to_run(row: sqlite3.Row) -> dict:
    d = dict(row)
    d["tickets"] = _json_list(d.pop("tickets_json", None))
    d["proposal_ids"] = [int(x) for x in _json_list(d.pop("proposal_ids_json", None)) if _is_pos_int(x)]
    return d


def _row_to_proposal(row: sqlite3.Row) -> dict:
    d = dict(row)
    d["finding_ids"] = [int(x) for x in _json_list(d.pop("finding_ids_json", None)) if _is_pos_int(x)]
    d["evidence"] = _json_evidence(d.pop("evidence_json", None))
    return d


def _pending_proposals(con: sqlite3.Connection, repo_name: str) -> list[dict]:
    rows = con.execute(
        "SELECT * FROM gardener_proposals WHERE repo=? AND status='pending' ORDER BY id DESC",
        (repo_name,),
    ).fetchall()
    return [_row_to_proposal(r) for r in rows]


def _latest_run(con: sqlite3.Connection, repo_name: str) -> dict | None:
    row = con.execute(
        "SELECT * FROM gardener_runs WHERE repo=? ORDER BY id DESC LIMIT 1",
        (repo_name,),
    ).fetchone()
    return _row_to_run(row) if row else None


def _latest_completed_run_at(con: sqlite3.Connection, repo_name: str) -> str | None:
    row = con.execute(
        """SELECT COALESCE(finished_at, started_at) AS at
           FROM gardener_runs
           WHERE repo=? AND status IN ('proposed', 'created', 'noop')
           ORDER BY id DESC LIMIT 1""",
        (repo_name,),
    ).fetchone()
    return row["at"] if row else None


def _running_run(con: sqlite3.Connection, repo_name: str) -> dict | None:
    row = con.execute(
        "SELECT * FROM gardener_runs WHERE repo=? AND status='running' ORDER BY id DESC LIMIT 1",
        (repo_name,),
    ).fetchone()
    return _row_to_run(row) if row else None


def _create_ticket_args(doc: dict, repo: str, title: str, body: str) -> tuple[dict, argparse.Namespace]:
    project = _project_for_repo(doc, repo)
    if not project:
        raise GardenerError(f"{repo}: 연결된 프로젝트가 없어요")
    if project.get("source") not in ("asana", "github", "notion"):
        raise GardenerError(f"{repo}: 프로젝트 '{project['id']}'에 티켓 출처(Asana/GitHub/Notion)가 설정돼 있지 않아요")

    extra_tag = _ticket_tag_for_project(doc, project)
    if project.get("source") == "notion":
        tags = [extra_tag] if extra_tag else None
    else:
        tags = [GARDENER_TAG]
        if extra_tag and extra_tag not in tags:
            tags.append(extra_tag)

    ns = argparse.Namespace(
        cmd="ticket",
        project=project["id"],
        repo=repo,
        title=title,
        body=body,
        assignee=_assignee_for_project(project),
        tag=tags,
        parent=None,
        milestone=None,
        depends_on=None,
    )
    return project, ns
