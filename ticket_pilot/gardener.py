"""Codebase gardener: periodic mistake analysis, precheck gating, run tracking, and manual /no-prose audits."""
from __future__ import annotations

import argparse
import copy
import fcntl
import json
import math
import os
import re
import sqlite3
import subprocess
import threading
from contextlib import contextmanager
from datetime import datetime, timedelta, timezone
from pathlib import Path

from . import core, notifications, review_findings, runner, ticket_write
from .core import db, event, meta_get, meta_set, now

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
_AGENTS_RULE_TABLE_RE = re.compile(r"(규칙|rule).*(강제|enforc|check)", re.IGNORECASE)
_PROPOSAL_LOCK = threading.Lock()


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
def _proposal_lock():
    """Serialize proposal approval/dismissal across threads and separate CLI/HTTP processes."""
    with _PROPOSAL_LOCK:
        core.DATA.mkdir(parents=True, exist_ok=True)
        with (core.DATA / "gardener-proposal.lock").open("w") as lock_fh:
            fcntl.flock(lock_fh, fcntl.LOCK_EX)
            try:
                yield
            finally:
                fcntl.flock(lock_fh, fcntl.LOCK_UN)


@contextmanager
def _write(con: sqlite3.Connection):
    with con:
        if not con.in_transaction:
            con.execute("BEGIN IMMEDIATE")
        yield


def _is_pos_int(val: object) -> bool:
    return not isinstance(val, bool) and isinstance(val, int) and val > 0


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


def _read_tail_file(path: Path, tail_bytes: int) -> tuple[str, bool]:
    try:
        if path.is_symlink() or not path.is_file():
            return "", False
        size = path.stat().st_size
        truncated = size > tail_bytes
        with path.open("rb") as f:
            f.seek(max(0, size - tail_bytes))
            return f.read().decode("utf-8", errors="replace"), truncated
    except OSError:
        return "", False


def _read_stderr_tail(log_path_str: str | None, max_bytes: int = 1500) -> str:
    if not log_path_str:
        return ""
    text, _ = _read_tail_file(Path(f"{log_path_str}.err"), max_bytes)
    return text.strip()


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
        "last_tickets": run_info.get("last_tickets") if isinstance(run_info, dict) else [],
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
        doc = core.effective_config(core.read_config(con))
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


def _checks_history(con: sqlite3.Connection, repo_name: str) -> list[dict]:
    rows = con.execute(
        """SELECT c.name, c.cmd, c.status, c.duration_s, c.created_at
           FROM checks c
           JOIN prs p ON p.url = c.pr_url
           WHERE p.repo = ?
           ORDER BY c.id DESC""",
        (repo_name,),
    ).fetchall()
    grouped: dict[str, dict] = {}
    for row in rows:
        name = row["name"] or ""
        entry = grouped.get(name)
        if entry is None:
            entry = {
                "name": name,
                "cmd": row["cmd"] or "",
                "total_runs": 0,
                "pass_count": 0,
                "fail_count": 0,
                "flaky_count": 0,
                "timeout_count": 0,
                "error_count": 0,
                "total_duration_s": 0.0,
                "duration_samples": 0,
                "last_run_at": row["created_at"],
            }
            grouped[name] = entry
        entry["total_runs"] += 1
        st = row["status"] or ""
        if st == "pass":
            entry["pass_count"] += 1
        elif st == "fail":
            entry["fail_count"] += 1
        elif st == "flaky":
            entry["flaky_count"] += 1
        elif st == "timeout":
            entry["timeout_count"] += 1
        elif st == "error":
            entry["error_count"] += 1
        if isinstance(row["duration_s"], (int, float)):
            entry["total_duration_s"] += float(row["duration_s"])
            entry["duration_samples"] += 1

    out: list[dict] = []
    for entry in grouped.values():
        samples = entry.pop("duration_samples")
        total_dur = round(entry["total_duration_s"], 2)
        avg_dur = round(total_dur / samples, 2) if samples else None
        entry["total_duration_s"] = total_dur
        entry["avg_duration_s"] = avg_dur
        entry["zero_fail_costly_candidate"] = (
            entry["fail_count"] == 0 and entry["timeout_count"] == 0 and entry["total_runs"] >= 5
        )
        out.append(entry)
    out.sort(key=lambda item: (-item["total_duration_s"], item["name"]))
    return out


def _changes_reviews(con: sqlite3.Connection, repo_name: str, *, limit: int = 30) -> list[dict]:
    rows = con.execute(
        """SELECT r.id, r.pr_url, p.number AS pr_number, r.head_sha, r.summary, r.body, r.created_at
           FROM reviews r
           JOIN prs p ON p.url = r.pr_url
           WHERE p.repo = ? AND r.verdict = 'changes' AND r.source IS NULL
           ORDER BY r.id DESC
           LIMIT ?""",
        (repo_name, limit),
    ).fetchall()
    return [
        {
            "review_id": r["id"],
            "pr_url": r["pr_url"],
            "pr_number": r["pr_number"],
            "head_sha": r["head_sha"],
            "summary": r["summary"],
            "body": (r["body"] or "")[:1200],
            "created_at": r["created_at"],
        }
        for r in rows
    ]


def _recent_reverts(repo_path: str | None, *, limit: int = 20) -> list[dict]:
    if not repo_path:
        return []
    expanded = Path(os.path.expanduser(repo_path))
    if not expanded.is_dir():
        return []
    try:
        proc = subprocess.run(
            ["git", "-C", str(expanded), "log", "--grep=^Revert", f"-n{limit}", "--format=%H%x1f%aI%x1f%s"],
            capture_output=True,
            text=True,
            timeout=15,
            check=False,
        )
    except (OSError, subprocess.SubprocessError):
        return []
    if proc.returncode != 0:
        return []
    reverts: list[dict] = []
    for line in proc.stdout.splitlines():
        parts = line.split("\x1f", 2)
        if len(parts) == 3:
            reverts.append({"sha": parts[0], "date": parts[1], "subject": parts[2]})
    return reverts


def _agents_md_info(repo_path: str | None) -> dict:
    if not repo_path:
        return {"path": None, "exists": False, "has_rule_table": False}
    expanded = Path(os.path.expanduser(repo_path))
    agents_file = expanded / "AGENTS.md"
    if not agents_file.is_file():
        return {"path": str(agents_file), "exists": False, "has_rule_table": False}
    try:
        content = agents_file.read_text(encoding="utf-8", errors="replace")
    except OSError:
        return {"path": str(agents_file), "exists": True, "has_rule_table": False}
    has_table = "|" in content and bool(_AGENTS_RULE_TABLE_RE.search(content))
    return {"path": str(agents_file), "exists": True, "has_rule_table": has_table}


def queue(
    con: sqlite3.Connection | None = None,
    *,
    repo: str | None = None,
    include_ineligible: bool = False,
    now_dt: datetime | None = None,
) -> list[dict]:
    """Build analysis payloads for eligible repositories (or a specified repo)."""
    owned = con is None
    if con is None:
        con = db()
    try:
        doc = core.effective_config(core.read_config(con))
        repos_map = (doc.get("project_map") or {}).get("repos") or {}
        if repo is not None and repo not in repos_map:
            raise GardenerNotFound(f"설정에 없는 레포예요: {repo}")

        st_summary = status(con, now_dt=now_dt)
        items: list[dict] = []
        for entry_status in st_summary["repos"]:
            name = entry_status["repo"]
            if repo is not None and name != repo:
                continue
            if not include_ineligible and not entry_status["eligible"]:
                continue

            repo_entry = repos_map.get(name) or {}
            cfg = entry_status["garden"]
            scope = set(cfg["scope"])
            project = _project_for_repo(doc, name)
            repo_path = os.path.expanduser(repo_entry["path"]) if repo_entry.get("path") else None

            item: dict = {
                "repo": name,
                "github": repo_entry.get("github"),
                "path": repo_path,
                "project_id": project["id"] if project else None,
                "project_source": project.get("source") if project else None,
                "ticket_tag": _ticket_tag_for_project(doc, project),
                "ticket_assignee": _assignee_for_project(project),
                "gardener_tag": GARDENER_TAG,
                "eligible": entry_status["eligible"],
                "reasons": entry_status["reasons"],
                "garden": cfg,
                "since": entry_status["last_run_at"],
                "stats": {
                    "merged_prs_since": entry_status["merged_prs_since"],
                    "new_open_findings": entry_status["new_open_findings"],
                },
                "repo_instructions": repo_entry.get("agent_instructions") or "",
                "agents_md": _agents_md_info(repo_entry.get("path")),
                "findings_groups": [],
                "changes_reviews": [],
                "checks_history": [],
                "reverts": [],
            }
            if "findings" in scope:
                item["findings_groups"] = review_findings.summarize_findings(
                    con,
                    repo=name,
                    status="open",
                    min_occurrences=cfg["min_occurrences"],
                )
                item["changes_reviews"] = _changes_reviews(con, name)
            if "checks" in scope:
                item["checks_history"] = _checks_history(con, name)
            if "reverts" in scope:
                item["reverts"] = _recent_reverts(repo_entry.get("path"))
            items.append(item)
        return items
    finally:
        if owned and threading.current_thread() is not threading.main_thread():
            con.close()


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


def _default_run_summary(repo: str, status_val: str, tickets: list[str], proposal_ids: list[int]) -> str:
    if status_val == "created":
        return f"{repo}: 정원사 티켓 {len(tickets)}건 발행 ({', '.join(tickets)})" if tickets else f"{repo}: 정원사 티켓 발행"
    if status_val == "proposed":
        return f"{repo}: 정원사 제안 {len(proposal_ids)}건 등록"
    if status_val == "noop":
        return f"{repo}: 반복 실수 없음 (no-op)"
    if status_val == "skipped":
        return f"{repo}: 정원사 실행 건너뜀"
    if status_val == "failed":
        return f"{repo}: 정원사 실행 실패"
    return f"{repo}: 정원사 실행 ({status_val})"


def _update_runs_meta(
    con: sqlite3.Connection,
    repo: str,
    *,
    ts_str: str,
    status_val: str,
    tickets: list[str],
    proposal_ids: list[int],
    note: str,
    run_id: int,
) -> None:
    runs_meta = meta_get(con, GARDENER_META_KEY)
    if not isinstance(runs_meta, dict):
        runs_meta = {}
    runs_meta = dict(runs_meta)
    runs_meta[repo] = {
        "last_run_at": ts_str,
        "last_result": status_val,
        "last_tickets": tickets,
        "last_proposal_ids": proposal_ids,
        "last_note": note,
        "last_run_id": run_id,
    }
    meta_set(con, GARDENER_META_KEY, runs_meta)


def _scheduled_run_env(now_utc: datetime) -> tuple[str | None, str | None, str, float]:
    """Read scheduled auto-gardener metadata from env vars, falling back cleanly for manual CLI calls."""
    fallback_ts = now_utc.isoformat(timespec="seconds")
    tp_agent = (os.environ.get("TP_AGENT") or "").strip()
    if tp_agent and tp_agent != "auto-gardener":
        return None, None, fallback_ts, 0.0

    raw_handle = (os.environ.get("TP_GARDENER_HANDLE") or "").strip() or None
    raw_log = (os.environ.get("TP_GARDENER_LOG") or "").strip() or None
    if not raw_log and raw_handle:
        lp = runner.log_path(raw_handle)
        if lp:
            raw_log = str(lp)

    raw_started = (os.environ.get("TP_GARDENER_STARTED_AT") or "").strip()
    started_dt = _parse_ts(raw_started)
    if started_dt is None and raw_started:
        try:
            val = float(raw_started)
            if math.isfinite(val):
                started_dt = datetime.fromtimestamp(val, timezone.utc)
        except (ValueError, OverflowError, OSError):
            started_dt = None

    if started_dt is None and raw_handle:
        ts_val = runner.started_at(raw_handle)
        if isinstance(ts_val, (int, float)) and math.isfinite(ts_val):
            try:
                started_dt = datetime.fromtimestamp(ts_val, timezone.utc)
            except (ValueError, OverflowError, OSError):
                started_dt = None

    if started_dt is None and raw_log:
        try:
            meta = json.loads(Path(f"{raw_log}.json").read_text(encoding="utf-8"))
            ts_val = meta.get("started") if isinstance(meta, dict) else None
            if isinstance(ts_val, (int, float)) and math.isfinite(ts_val):
                started_dt = datetime.fromtimestamp(ts_val, timezone.utc)
        except (OSError, ValueError, TypeError, OverflowError):
            started_dt = None

    if started_dt is None:
        return raw_handle, raw_log, fallback_ts, 0.0

    duration_s = round(max(0.0, (now_utc - started_dt).total_seconds()), 3)
    return raw_handle, raw_log, started_dt.isoformat(timespec="seconds"), duration_s


def record_run(
    con: sqlite3.Connection,
    repo: str,
    *,
    tickets: list[str] | None = None,
    proposal_ids: list[int] | None = None,
    status: str | None = None,
    trigger: str = "schedule",
    run_id: int | None = None,
    summary: str = "",
    url: str | None = None,
    note: str = "",
    error: str | None = None,
    now_dt: datetime | None = None,
) -> dict:
    """Record a gardener run for `repo` in `gardener_runs` (and `meta.gardener_runs` for compatibility)."""
    doc = core.effective_config(core.read_config(con))
    repos_map = (doc.get("project_map") or {}).get("repos") or {}
    if repo not in repos_map:
        raise GardenerNotFound(f"설정에 없는 레포예요: {repo}")
    if trigger not in RUN_TRIGGERS:
        raise GardenerError(f"trigger는 {', '.join(RUN_TRIGGERS)} 중 하나여야 해요")
    if status is not None and status not in ("proposed", "created", "noop", "skipped", "failed"):
        raise GardenerError("status는 proposed, created, noop, skipped, failed 중 하나여야 해요")

    cleaned_tickets: list[str] = []
    seen_tickets: set[str] = set()
    for t in tickets or []:
        if isinstance(t, str) and t.strip():
            tk = t.strip()
            if tk not in seen_tickets:
                seen_tickets.add(tk)
                cleaned_tickets.append(tk)

    cleaned_pids = _normalize_id_list(proposal_ids, label="proposal_id")
    if run_id is not None and not _is_pos_int(run_id):
        raise GardenerError(f"run_id는 1 이상 정수여야 해요: {run_id!r}")

    if run_id is None:
        raw_env_run = (os.environ.get("TP_GARDENER_RUN_ID") or "").strip()
        if raw_env_run.isdigit():
            cand = int(raw_env_run)
            if cand > 0:
                env_row = con.execute(
                    "SELECT id FROM gardener_runs WHERE id=? AND repo=? AND status='running'",
                    (cand, repo),
                ).fetchone()
                if env_row:
                    run_id = cand

    now_utc = _utc_now(now_dt)
    ts_str = now_utc.isoformat(timespec="seconds")
    clean_note = (note or "").strip()
    clean_error = (error or "").strip() or None

    with _write(con):
        existing_run = None
        effective_trigger = trigger
        if run_id is not None:
            existing_run = con.execute("SELECT * FROM gardener_runs WHERE id=?", (run_id,)).fetchone()
            if not existing_run:
                raise GardenerNotFound(f"정원사 실행 기록을 찾을 수 없어요: {run_id}")
            if existing_run["repo"] != repo:
                raise GardenerError(f"실행 #{run_id}의 레포({existing_run['repo']})와 '{repo}'가 달라요")
            if existing_run["status"] != "running":
                raise GardenerConflict(f"이미 종료된 정원사 실행이에요 (#{run_id}, 상태: {existing_run['status']})")
            effective_trigger = existing_run["trigger"]
            linked_rows = con.execute(
                "SELECT id FROM gardener_proposals WHERE run_id=? ORDER BY id ASC",
                (run_id,),
            ).fetchall()
            for lr in linked_rows:
                if lr["id"] not in cleaned_pids:
                    cleaned_pids.append(lr["id"])

        if cleaned_pids:
            ph = ",".join("?" * len(cleaned_pids))
            prop_rows = con.execute(
                f"SELECT id, repo FROM gardener_proposals WHERE id IN ({ph})",
                cleaned_pids,
            ).fetchall()
            found_map = {r["id"]: r["repo"] for r in prop_rows}
            missing = [pid for pid in cleaned_pids if pid not in found_map]
            if missing:
                raise GardenerNotFound(f"정원사 제안을 찾을 수 없어요: {', '.join(str(x) for x in missing)}")
            wrong_repo = [pid for pid, prepo in found_map.items() if prepo != repo]
            if wrong_repo:
                raise GardenerError(f"다른 레포의 제안 ID예요: {', '.join(str(x) for x in wrong_repo)}")
        elif status == "proposed" and run_id is None:
            unlinked = con.execute(
                "SELECT id FROM gardener_proposals WHERE repo=? AND status='pending' AND run_id IS NULL ORDER BY id ASC",
                (repo,),
            ).fetchall()
            cleaned_pids = [r["id"] for r in unlinked]

        if status is not None:
            resolved_status = status
        elif cleaned_tickets:
            resolved_status = "created"
        elif cleaned_pids:
            resolved_status = "proposed"
        else:
            resolved_status = "noop"

        clean_summary = (summary or "").strip() or _default_run_summary(repo, resolved_status, cleaned_tickets, cleaned_pids)
        tickets_json = json.dumps(cleaned_tickets, ensure_ascii=False)
        pids_json = json.dumps(cleaned_pids, ensure_ascii=False)

        if existing_run is not None:
            started_dt = _parse_ts(existing_run["started_at"]) or now_utc
            duration_s = round(max(0.0, (now_utc - started_dt).total_seconds()), 3)
            con.execute(
                """UPDATE gardener_runs
                   SET status=?, summary=?, note=?, tickets_json=?, proposal_ids_json=?,
                       error=?, finished_at=?, duration_s=?
                   WHERE id=?""",
                (
                    resolved_status,
                    clean_summary,
                    clean_note,
                    tickets_json,
                    pids_json,
                    clean_error,
                    ts_str,
                    duration_s,
                    run_id,
                ),
            )
            recorded_run_id = run_id
        else:
            env_handle, env_log_path, started_at_str, duration_s = _scheduled_run_env(now_utc)
            cur = con.execute(
                """INSERT INTO gardener_runs(
                       repo, trigger, status, summary, note, tickets_json, proposal_ids_json,
                       handle, log_path, error, started_at, finished_at, duration_s, created_at
                   ) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?)""",
                (
                    repo,
                    effective_trigger,
                    resolved_status,
                    clean_summary,
                    clean_note,
                    tickets_json,
                    pids_json,
                    env_handle,
                    env_log_path,
                    clean_error,
                    started_at_str,
                    ts_str,
                    duration_s,
                    ts_str,
                ),
            )
            recorded_run_id = cur.lastrowid

        if cleaned_pids:
            ph = ",".join("?" * len(cleaned_pids))
            con.execute(
                f"UPDATE gardener_proposals SET run_id=? WHERE id IN ({ph}) AND run_id IS NULL",
                [recorded_run_id, *cleaned_pids],
            )

        if resolved_status in ("proposed", "created", "noop"):
            _update_runs_meta(
                con,
                repo,
                ts_str=ts_str,
                status_val=resolved_status,
                tickets=cleaned_tickets,
                proposal_ids=cleaned_pids,
                note=clean_note,
                run_id=recorded_run_id,
            )

        msg = clean_summary
        if clean_note and clean_note not in clean_summary:
            msg += f" · {clean_note}"
        event(con, "gardener", msg)

        if resolved_status == "created" and cleaned_tickets:
            notif_id = notifications.gardener(
                con, repo, cleaned_tickets, clean_note, href=url or "#gardener", ts=ts_str
            )
        elif resolved_status == "proposed" and cleaned_pids:
            notif_id = notifications.gardener(
                con,
                repo,
                [],
                clean_note or clean_summary,
                proposal_ids=cleaned_pids,
                href=url or "#gardener",
                ts=ts_str,
            )
        else:
            notif_id = None

    run_row = get_run(con, recorded_run_id)
    return {
        "ok": True,
        "run_id": recorded_run_id,
        "repo": repo,
        "trigger": effective_trigger,
        "result": resolved_status,
        "status": resolved_status,
        "tickets": cleaned_tickets,
        "proposal_ids": cleaned_pids,
        "notified": notif_id is not None,
        "last_run_at": ts_str,
        "run": run_row,
    }


def create_proposal(
    con: sqlite3.Connection,
    repo: str,
    *,
    title: str,
    body: str,
    category: str = "",
    path: str = "",
    symbol: str = "",
    pr_count: int = 0,
    finding_ids: list[int] | None = None,
    evidence: dict | list | str | None = None,
    run_id: int | None = None,
    now_dt: datetime | None = None,
) -> dict:
    """Register a pending gardener proposal (`mode: propose`) for owner approval."""
    doc = core.effective_config(core.read_config(con))
    repos_map = (doc.get("project_map") or {}).get("repos") or {}
    if repo not in repos_map:
        raise GardenerNotFound(f"설정에 없는 레포예요: {repo}")
    if not isinstance(title, str) or not title.strip():
        raise GardenerError("제안 제목(title)이 필요해요")
    if not isinstance(body, str) or not body.strip():
        raise GardenerError("제안 본문(body)이 필요해요")
    if isinstance(pr_count, bool) or not isinstance(pr_count, int) or pr_count < 0:
        raise GardenerError("pr_count는 0 이상 정수여야 해요")

    clean_title = title.strip()
    clean_body = body.strip()
    clean_category = review_findings.normalize_category(category) if (category or "").strip() else ""
    clean_path = review_findings.normalize_path(path) if (path or "").strip() else ""
    clean_symbol = (symbol or "").strip()
    clean_finding_ids = _normalize_id_list(finding_ids, label="finding_id")

    if evidence is None:
        clean_evidence: dict | list = {}
    elif isinstance(evidence, str):
        try:
            parsed_ev = json.loads(evidence) if evidence.strip() else {}
        except ValueError as exc:
            raise GardenerError(f"evidence_json 형식이 올바르지 않아요: {exc}") from None
        if not isinstance(parsed_ev, (dict, list)):
            raise GardenerError("evidence는 JSON 객체 또는 배열이어야 해요")
        clean_evidence = parsed_ev
    elif isinstance(evidence, (dict, list)):
        clean_evidence = evidence
    else:
        raise GardenerError("evidence는 JSON 객체 또는 배열이어야 해요")

    if run_id is not None and not _is_pos_int(run_id):
        raise GardenerError(f"run_id는 1 이상 정수여야 해요: {run_id!r}")
    if run_id is None:
        raw_env_run = (os.environ.get("TP_GARDENER_RUN_ID") or "").strip()
        if raw_env_run.isdigit():
            cand = int(raw_env_run)
            if cand > 0:
                env_row = con.execute(
                    "SELECT id FROM gardener_runs WHERE id=? AND repo=? AND status='running'",
                    (cand, repo),
                ).fetchone()
                if env_row:
                    run_id = cand

    cfg = repo_config(repos_map[repo])
    ts_str = _utc_now(now_dt).isoformat(timespec="seconds")

    with _write(con):
        if run_id is not None:
            rrow = con.execute("SELECT id, repo, status FROM gardener_runs WHERE id=?", (run_id,)).fetchone()
            if not rrow:
                raise GardenerNotFound(f"정원사 실행 기록을 찾을 수 없어요: {run_id}")
            if rrow["repo"] != repo:
                raise GardenerError(f"실행 #{run_id}의 레포({rrow['repo']})와 '{repo}'가 달라요")
            if rrow["status"] != "running":
                raise GardenerConflict(f"이미 종료된 정원사 실행이에요 (#{run_id}, 상태: {rrow['status']})")

        open_tickets, open_prs = _open_gardener_work(con, doc, repo)
        if open_tickets or open_prs:
            raise GardenerConflict(
                f"{repo}: 이미 열려 있는 정원사 티켓/PR이 있어 새 제안을 등록할 수 없어요"
            )

        pending = _pending_proposals(con, repo)
        if pending:
            same_run_allowed = (
                run_id is not None
                and all(p["run_id"] == run_id for p in pending)
                and len(pending) < cfg["max_prs"]
            )
            if not same_run_allowed:
                raise GardenerConflict(
                    f"{repo}: 이미 승인 대기 중인 정원사 제안이 있어요 (#{pending[0]['id']})"
                )
            for p in pending:
                has_key = bool(clean_category or clean_path or clean_symbol)
                same_key = has_key and (p["category"], p["path"], p["symbol"]) == (
                    clean_category,
                    clean_path,
                    clean_symbol,
                )
                same_title = p["title"].strip().lower() == clean_title.lower()
                if same_key or same_title:
                    raise GardenerConflict(
                        f"{repo}: 같은 내용의 승인 대기 제안이 이미 있어요 (#{p['id']})"
                    )

        cur = con.execute(
            """INSERT INTO gardener_proposals(
                   run_id, repo, title, body, category, path, symbol, pr_count,
                   finding_ids_json, evidence_json, status, created_at
               ) VALUES(?,?,?,?,?,?,?,?,?,?, 'pending', ?)""",
            (
                run_id,
                repo,
                clean_title,
                clean_body,
                clean_category,
                clean_path,
                clean_symbol,
                pr_count,
                json.dumps(clean_finding_ids),
                json.dumps(clean_evidence, ensure_ascii=False),
                ts_str,
            ),
        )
        pid = cur.lastrowid
        if run_id is not None:
            rrow = con.execute("SELECT proposal_ids_json FROM gardener_runs WHERE id=?", (run_id,)).fetchone()
            existing_pids = [int(x) for x in _json_list(rrow["proposal_ids_json"]) if _is_pos_int(x)]
            if pid not in existing_pids:
                existing_pids.append(pid)
                con.execute(
                    "UPDATE gardener_runs SET proposal_ids_json=? WHERE id=?",
                    (json.dumps(existing_pids), run_id),
                )
        event(con, "gardener", f"{repo}: 정원사 제안 #{pid} 등록 ({clean_title})")

    return get_proposal(con, pid)


def list_proposals(
    con: sqlite3.Connection,
    *,
    repo: str | None = None,
    status: str | None = None,
    limit: int = 100,
    offset: int = 0,
) -> list[dict]:
    if status is not None and status != "all" and status not in PROPOSAL_STATUSES:
        raise GardenerError(f"status는 {', '.join(PROPOSAL_STATUSES)}, all 중 하나여야 해요")
    if isinstance(limit, bool) or not isinstance(limit, int) or limit < 1 or limit > 500:
        raise GardenerError("limit는 1~500 사이 정수여야 해요")
    if isinstance(offset, bool) or not isinstance(offset, int) or offset < 0:
        raise GardenerError("offset은 0 이상 정수여야 해요")

    clauses: list[str] = []
    params: list[object] = []
    if repo is not None:
        clauses.append("repo=?")
        params.append(repo)
    if status is not None and status != "all":
        clauses.append("status=?")
        params.append(status)
    where = f"WHERE {' AND '.join(clauses)}" if clauses else ""
    rows = con.execute(
        f"SELECT * FROM gardener_proposals {where} ORDER BY id DESC LIMIT ? OFFSET ?",
        (*params, limit, offset),
    ).fetchall()
    return [_row_to_proposal(r) for r in rows]


def get_proposal(con: sqlite3.Connection, proposal_id: int) -> dict:
    if not _is_pos_int(proposal_id):
        raise GardenerError("잘못된 제안 ID예요")
    row = con.execute("SELECT * FROM gardener_proposals WHERE id=?", (proposal_id,)).fetchone()
    if not row:
        raise GardenerNotFound(f"정원사 제안을 찾을 수 없어요: {proposal_id}")
    return _row_to_proposal(row)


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


def approve_proposal(
    con: sqlite3.Connection,
    proposal_id: int,
    *,
    actor: str = "dashboard",
    now_dt: datetime | None = None,
) -> dict:
    """Approve a pending gardener proposal and create its ticket via `ticket_write`."""
    if os.environ.get("TP_AGENT"):
        raise GardenerConflict("정원사 제안 승인은 에이전트나 자동화에서 실행할 수 없어요. 대시보드나 터미널에서 직접 실행하세요")
    if not _is_pos_int(proposal_id):
        raise GardenerError("잘못된 제안 ID예요")

    with _proposal_lock():
        row = con.execute("SELECT * FROM gardener_proposals WHERE id=?", (proposal_id,)).fetchone()
        if not row:
            raise GardenerNotFound(f"정원사 제안을 찾을 수 없어요: {proposal_id}")
        if row["status"] != "pending":
            raise GardenerConflict(f"이미 처리된 제안이에요 (#{proposal_id}, 상태: {row['status']})")

        repo = row["repo"]
        doc = core.effective_config(core.read_config(con))
        title = row["title"]
        if GARDENER_TITLE_PREFIX.lower() not in title.lower():
            title = f"{GARDENER_TITLE_PREFIX}[{repo}] {title}"
        _, ns = _create_ticket_args(doc, repo, title, row["body"])
        created = ticket_write.run(ns)

        ts_str = _utc_now(now_dt).isoformat(timespec="seconds")
        with _write(con):
            cur = con.execute(
                """UPDATE gardener_proposals
                   SET status='approved', ticket_key=?, ticket_gid=?, ticket_url=?, decided_at=?, decided_by=?
                   WHERE id=? AND status='pending'""",
                (created.get("key"), created.get("gid"), created.get("url"), ts_str, actor, proposal_id),
            )
            if cur.rowcount == 0:
                raise GardenerConflict(f"이미 처리된 제안이에요 (#{proposal_id})")
            event(con, "gardener", f"{repo}: 정원사 제안 #{proposal_id} 승인 ({created['key']}) · {actor}")

    return {
        "ok": True,
        "proposal": get_proposal(con, proposal_id),
        "ticket": created,
    }


def dismiss_proposal(
    con: sqlite3.Connection,
    proposal_id: int,
    *,
    reason: str = "",
    actor: str = "dashboard",
    now_dt: datetime | None = None,
) -> dict:
    """Dismiss a pending gardener proposal with an optional reason."""
    if os.environ.get("TP_AGENT"):
        raise GardenerConflict("정원사 제안 기각은 에이전트나 자동화에서 실행할 수 없어요. 대시보드나 터미널에서 직접 실행하세요")
    if not _is_pos_int(proposal_id):
        raise GardenerError("잘못된 제안 ID예요")
    if reason is None:
        clean_reason = ""
    elif isinstance(reason, str):
        clean_reason = reason.strip()
    else:
        raise GardenerError("reason은 문자열이어야 해요")

    ts_str = _utc_now(now_dt).isoformat(timespec="seconds")
    with _proposal_lock():
        with _write(con):
            row = con.execute("SELECT * FROM gardener_proposals WHERE id=?", (proposal_id,)).fetchone()
            if not row:
                raise GardenerNotFound(f"정원사 제안을 찾을 수 없어요: {proposal_id}")
            if row["status"] != "pending":
                raise GardenerConflict(f"이미 처리된 제안이에요 (#{proposal_id}, 상태: {row['status']})")
            con.execute(
                """UPDATE gardener_proposals
                   SET status='dismissed', dismiss_reason=?, decided_at=?, decided_by=?
                   WHERE id=? AND status='pending'""",
                (clean_reason, ts_str, actor, proposal_id),
            )
            suffix = f" ({clean_reason})" if clean_reason else ""
            event(con, "gardener", f"{row['repo']}: 정원사 제안 #{proposal_id} 기각{suffix} · {actor}")

    return {
        "ok": True,
        "proposal": get_proposal(con, proposal_id),
    }


def list_runs(
    con: sqlite3.Connection,
    *,
    repo: str | None = None,
    status: str | None = None,
    limit: int = 50,
    offset: int = 0,
    finalize: bool = True,
) -> list[dict]:
    if status is not None and status not in RUN_STATUSES:
        raise GardenerError(f"status는 {', '.join(RUN_STATUSES)} 중 하나여야 해요")
    if isinstance(limit, bool) or not isinstance(limit, int) or limit < 1 or limit > 500:
        raise GardenerError("limit는 1~500 사이 정수여야 해요")
    if isinstance(offset, bool) or not isinstance(offset, int) or offset < 0:
        raise GardenerError("offset은 0 이상 정수여야 해요")
    if finalize:
        finalize_running(con, repo=repo)

    clauses: list[str] = []
    params: list[object] = []
    if repo is not None:
        clauses.append("repo=?")
        params.append(repo)
    if status is not None:
        clauses.append("status=?")
        params.append(status)
    where = f"WHERE {' AND '.join(clauses)}" if clauses else ""
    rows = con.execute(
        f"SELECT * FROM gardener_runs {where} ORDER BY id DESC LIMIT ? OFFSET ?",
        (*params, limit, offset),
    ).fetchall()
    return [_row_to_run(r) for r in rows]


def count_runs(con: sqlite3.Connection, *, repo: str | None = None, status: str | None = None) -> int:
    clauses: list[str] = []
    params: list[object] = []
    if repo is not None:
        clauses.append("repo=?")
        params.append(repo)
    if status is not None:
        clauses.append("status=?")
        params.append(status)
    where = f"WHERE {' AND '.join(clauses)}" if clauses else ""
    return int(con.execute(f"SELECT COUNT(*) FROM gardener_runs {where}", params).fetchone()[0])


def get_run(con: sqlite3.Connection, run_id: int) -> dict:
    if not _is_pos_int(run_id):
        raise GardenerError("잘못된 실행 ID예요")
    row = con.execute("SELECT * FROM gardener_runs WHERE id=?", (run_id,)).fetchone()
    if not row:
        raise GardenerNotFound(f"정원사 실행 기록을 찾을 수 없어요: {run_id}")
    return _row_to_run(row)


def read_run_log(con: sqlite3.Connection, run_id: int, *, tail_bytes: int = DEFAULT_LOG_TAIL_BYTES) -> dict:
    run = get_run(con, run_id)
    if isinstance(tail_bytes, bool) or not isinstance(tail_bytes, int) or tail_bytes < 1 or tail_bytes > MAX_LOG_TAIL_BYTES:
        raise GardenerError(f"tail_bytes는 1~{MAX_LOG_TAIL_BYTES} 사이 정수여야 해요")
    log_path_str = run.get("log_path")
    if not log_path_str:
        return {
            "run_id": run_id,
            "log_path": None,
            "stdout": "",
            "stderr": "",
            "truncated": False,
            "stdout_truncated": False,
            "stderr_truncated": False,
        }
    p = Path(log_path_str)
    stdout, stdout_trunc = _read_tail_file(p, tail_bytes)
    stderr, stderr_trunc = _read_tail_file(Path(f"{log_path_str}.err"), tail_bytes)
    return {
        "run_id": run_id,
        "log_path": log_path_str,
        "stdout": stdout,
        "stderr": stderr,
        "truncated": stdout_trunc or stderr_trunc,
        "stdout_truncated": stdout_trunc,
        "stderr_truncated": stderr_trunc,
    }


def _manual_run_prompt(repo: str, run_id: int) -> str:
    base = (core.ROOT / "prompts" / "automation_gardener.md").read_text(encoding="utf-8")
    header = (
        "## Manual Single-Repo Run Context\n"
        f"- Target repository ONLY: `{repo}` (do not analyze or record other repositories in this run).\n"
        f"- Pre-created `gardener_runs` ID: `{run_id}`.\n"
        f"- Run `{{{{TP}}}} gardener queue --repo {repo} --all --json` to inspect this repository even if the regular interval has not elapsed.\n"
        f"- Pass `--run-id {run_id}` to `{{{{TP}}}} gardener propose` and `{{{{TP}}}} gardener record`.\n\n"
    )
    return header + base


def trigger_manual_run(
    con: sqlite3.Connection,
    repo: str,
    *,
    actor: str = "dashboard",
    force: bool = False,
    now_dt: datetime | None = None,
) -> dict:
    """Launch a manual single-repository gardener analysis agent and track it in `gardener_runs`."""
    if os.environ.get("TP_AGENT"):
        raise GardenerConflict("수동 정원사 분석은 에이전트나 자동화에서 실행할 수 없어요. 대시보드나 터미널에서 직접 실행하세요")
    current_dt = _utc_now(now_dt)
    finalize_running(con, repo=repo, now_dt=current_dt)

    doc = core.effective_config(core.read_config(con))
    repos_map = (doc.get("project_map") or {}).get("repos") or {}
    if repo not in repos_map:
        raise GardenerNotFound(f"설정에 없는 레포예요: {repo}")

    ts_str = current_dt.isoformat(timespec="seconds")
    with _write(con):
        running = _running_run(con, repo)
        if running:
            raise GardenerConflict(f"{repo}: 정원사 분석이 이미 실행 중이에요 (#{running['id']})")
        if not force:
            pending = _pending_proposals(con, repo)
            if pending:
                raise GardenerConflict(f"{repo}: 승인 대기 중인 제안이 있어요 (#{pending[0]['id']})")
            open_tickets, open_prs = _open_gardener_work(con, doc, repo)
            if open_tickets or open_prs:
                ref = (
                    open_tickets[0].get("key") or open_tickets[0].get("gid")
                    if open_tickets
                    else f"PR #{open_prs[0]['number']}"
                )
                raise GardenerConflict(f"{repo}: 이미 열려 있는 정원사 작업이 있어요 ({ref})")

        cur = con.execute(
            """INSERT INTO gardener_runs(
                   repo, trigger, status, summary, note, tickets_json, proposal_ids_json,
                   started_at, created_at
               ) VALUES(?,?,?,?,?,?,?,?,?)""",
            (
                repo,
                "manual",
                "running",
                f"{repo}: 수동 정원사 분석 실행 중",
                f"triggered by {actor}",
                "[]",
                "[]",
                ts_str,
                ts_str,
            ),
        )
        run_id = cur.lastrowid

    prompt_text = _manual_run_prompt(repo, run_id)
    try:
        handle = runner.launch(
            str(core.ROOT),
            prompt_text,
            "auto-gardener",
            role=runner.AUTOMATION_ROLES["gardener"],
            split_stderr=True,
            repo=repo,
            wake_targets=("gardener",),
        )
    except Exception as exc:  # noqa: BLE001
        err_msg = str(exc)
        with _write(con):
            con.execute(
                """UPDATE gardener_runs
                   SET status='failed', finished_at=?, duration_s=0.0,
                       summary=?, error=?
                   WHERE id=? AND status='running'""",
                (ts_str, f"{repo}: 수동 정원사 실행 실패", err_msg, run_id),
            )
            event(con, "error", f"gardener {repo} (#{run_id}): start failed: {err_msg}")
        raise GardenerError(f"정원사 에이전트를 시작하지 못했어요: {err_msg}", status=500) from exc

    lp = runner.log_path(handle)
    with _write(con):
        con.execute(
            "UPDATE gardener_runs SET handle=?, log_path=? WHERE id=? AND status='running'",
            (handle, str(lp) if lp else None, run_id),
        )
        event(con, "gardener", f"{repo}: 수동 정원사 분석 시작 (#{run_id}) · {actor}")

    return {
        "ok": True,
        "run": get_run(con, run_id),
    }


def finalize_running(
    con: sqlite3.Connection,
    *,
    repo: str | None = None,
    now_dt: datetime | None = None,
) -> list[dict]:
    """Finalize any finished or timed-out `running` rows in `gardener_runs`."""
    sql = "SELECT * FROM gardener_runs WHERE status='running'"
    params: tuple = ()
    if repo is not None:
        sql += " AND repo=?"
        params = (repo,)
    sql += " ORDER BY id ASC"
    rows = con.execute(sql, params).fetchall()
    if not rows:
        return []

    current_dt = _utc_now(now_dt)
    now_iso = current_dt.isoformat(timespec="seconds")
    finalized: list[dict] = []

    for row in rows:
        handle = row["handle"]
        started_dt = _parse_ts(row["started_at"]) or current_dt
        elapsed_s = max(0.0, (current_dt - started_dt).total_seconds())
        timeout_s = MANUAL_RUN_TIMEOUT_MIN * 60

        timed_out = False
        code: int | None = None
        if not handle:
            if elapsed_s <= timeout_s:
                continue
            timed_out = True
        else:
            alive, code = runner.agent_state(handle)
            if alive:
                if elapsed_s <= timeout_s:
                    continue
                runner.stop(handle)
                timed_out = True
                code = None

        start_ts, end_ts = runner.window(handle) if handle else (None, None)
        if isinstance(end_ts, (int, float)):
            finished_dt = datetime.fromtimestamp(end_ts, timezone.utc)
            finished_at = finished_dt.isoformat(timespec="seconds")
        else:
            finished_dt = current_dt
            finished_at = now_iso
        if isinstance(start_ts, (int, float)) and isinstance(end_ts, (int, float)):
            duration_s = round(max(0.0, end_ts - start_ts), 3)
        else:
            duration_s = round(max(0.0, (finished_dt - started_dt).total_seconds()), 3)

        linked_pids = [
            r["id"]
            for r in con.execute(
                "SELECT id FROM gardener_proposals WHERE run_id=? ORDER BY id ASC",
                (row["id"],),
            ).fetchall()
        ]
        repo_name = row["repo"]

        if timed_out:
            new_status = "failed"
            error_msg = f"제한 시간({MANUAL_RUN_TIMEOUT_MIN}분)을 초과해 중단했어요"
            summary = f"{repo_name}: 정원사 실행 시간 초과"
        elif code != 0:
            new_status = "failed"
            err_tail = _read_stderr_tail(row["log_path"] or (str(lp) if (lp := runner.log_path(handle)) else None))
            code_label = str(code) if code is not None else "없음"
            exit_label = str(code) if code is not None else "unknown"
            error_msg = f"종료 코드 {code_label}" + (f"\n{err_tail}" if err_tail else "")
            summary = f"{repo_name}: 정원사 실행 실패 (exit {exit_label})"
        elif linked_pids:
            new_status = "proposed"
            error_msg = None
            summary = _default_run_summary(repo_name, "proposed", [], linked_pids)
        else:
            new_status = "noop"
            error_msg = None
            summary = _default_run_summary(repo_name, "noop", [], [])

        pids_json = json.dumps(linked_pids)
        with _write(con):
            cur = con.execute(
                """UPDATE gardener_runs
                   SET status=?, summary=?, proposal_ids_json=?, error=?, finished_at=?, duration_s=?
                   WHERE id=? AND status='running'""",
                (new_status, summary, pids_json, error_msg, finished_at, duration_s, row["id"]),
            )
            if cur.rowcount:
                if new_status in ("proposed", "noop"):
                    _update_runs_meta(
                        con,
                        repo_name,
                        ts_str=finished_at,
                        status_val=new_status,
                        tickets=[],
                        proposal_ids=linked_pids,
                        note=row["note"] or "",
                        run_id=row["id"],
                    )
                event(con, "gardener" if new_status != "failed" else "error", summary)
                if new_status == "proposed" and linked_pids:
                    notifications.gardener(
                        con,
                        repo_name,
                        [],
                        summary,
                        proposal_ids=linked_pids,
                        href="#gardener",
                        ts=finished_at,
                    )
        if cur.rowcount:
            finalized.append(get_run(con, row["id"]))

    return finalized


def overview(
    con: sqlite3.Connection,
    *,
    repo: str | None = None,
    proposal_status: str | None = None,
    runs_limit: int = 30,
    now_dt: datetime | None = None,
) -> dict:
    """Return full gardener dashboard overview: global config, per-repo status, proposals, and runs."""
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
    return {
        "global_enabled": st["global_enabled"],
        "garden": {"enabled": st["global_enabled"]},
        "eligible_count": sum(1 for r in repos if r["eligible"]),
        "pending_proposals_count": pending_count,
        "repos": repos,
        "proposals": proposals,
        "runs": runs,
    }


def _prose_audit_body(repo: str, project_id: str) -> str:
    return (
        f"수동 `/no-prose` 산문 감사 요청 대상 레포: `{repo}` (프로젝트 `{project_id}`)\n\n"
        "## 목적\n"
        "이 저장소의 `AGENTS.md`, `CLAUDE.md`, 문서 및 코드 주석에 있는 산문 규칙을 점검하고,\n"
        "코드·타입·린트·테스트로 강제 가능한 항목을 구조적 장치로 승격한 뒤 중복 산문을 정리합니다.\n\n"
        "## 실행 절차 (`/correct` + `/no-comments`)\n"
        "1. **강제 단계 승격**: 구조(아키텍처) → 타입 → 린트/정적 검사 → 테스트 → 문서 순으로 가장 높은 강제 단계를 선택해 구현합니다.\n"
        "   - 더 높은 단계로 강제할 수 없는 규칙만 문서에 남기고, 그 이유를 PR 본문에 적습니다.\n"
        "2. **과거 실수 증명**: 새로 추가한 체크가 실제 과거 실수 커밋/diff(또는 재현 케이스)에서 실패함을 증명하고 로그를 PR 본문에 첨부합니다.\n"
        "3. **`repos.<name>.checks` 등록 제안**: 새 로컬 검사 명령이 있으면 이름·명령·`dir`을 PR 본문에 명시합니다(머지 후 사람 승인).\n"
        "4. **산문·주석 정리**:\n"
        "   - 이미 코드/타입/린트/테스트가 막아 주는 중복 설명 문장을 `AGENTS.md` 및 문서에서 제거합니다.\n"
        "   - `no-comments` 기준으로 '무엇'을 반복하는 자명한 주석을 제거하고 '왜'만 남깁니다.\n"
        "   - `AGENTS.md`의 규칙↔강제 장치 표를 최신 상태로 갱신합니다(예외는 사유·만료일·승인자 표기).\n"
        "5. **검증**: 기존 테스트/빌드 및 새로 추가한 검사를 모두 실행해 통과를 확인합니다.\n"
    )


def trigger_prose_audit(
    con: sqlite3.Connection,
    repo: str,
    *,
    actor: str = "cli",
    force: bool = False,
) -> dict:
    """Manually issue a one-off `/no-prose` audit ticket for `repo`."""
    if os.environ.get("TP_AGENT"):
        raise GardenerConflict("수동 /no-prose 감사는 에이전트나 자동화에서 실행할 수 없어요. 대시보드나 터미널에서 직접 실행하세요")
    doc = core.effective_config(core.read_config(con))
    repos_map = (doc.get("project_map") or {}).get("repos") or {}
    if repo not in repos_map:
        raise GardenerNotFound(f"설정에 없는 레포예요: {repo}")

    cfg = repo_config(repos_map[repo])
    if not cfg["prose_audit"] and not force:
        raise GardenerConflict(
            f"{repo}: prose_audit 설정이 꺼져 있어요. repo.{repo}.garden.prose_audit를 켜거나 --force로 실행하세요"
        )

    open_prose, open_prose_prs = _open_gardener_work(con, doc, repo, title_prefix=PROSE_AUDIT_TITLE_PREFIX)
    if (open_prose or open_prose_prs) and not force:
        existing_ref = (
            open_prose[0].get("key") or open_prose[0].get("gid")
            if open_prose
            else f"PR #{open_prose_prs[0]['number']}"
        )
        raise GardenerConflict(f"{repo}: 이미 열려 있는 /no-prose 감사 작업이 있어요 ({existing_ref})")

    project, ns = _create_ticket_args(
        doc,
        repo,
        f"{PROSE_AUDIT_TITLE_PREFIX}[{repo}] AGENTS.md 및 문서 산문 감사 (/no-prose)",
        _prose_audit_body(repo, "{project_id}"),
    )
    ns.body = _prose_audit_body(repo, project["id"])
    created = ticket_write.run(ns)
    with _write(con):
        event(con, "gardener", f"{repo}: /no-prose 감사 티켓 발행 ({created['key']}) · {actor}")
    return {
        "ok": True,
        "repo": repo,
        "project_id": project["id"],
        "ticket": created,
    }
