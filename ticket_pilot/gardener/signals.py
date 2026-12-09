"""Gardener analysis queue and repository signal collection."""
from __future__ import annotations

import os
import re
import sqlite3
import subprocess
import threading
from datetime import datetime
from pathlib import Path

from .. import review_findings
from ..storage import config_io
from ..storage.db import db
from .common import (
    GARDENER_TAG,
    GardenerNotFound,
    _assignee_for_project,
    _is_pos_int,
    _json_list,
    _project_for_repo,
    _ticket_tag_for_project,
)
from .state import status

_AGENTS_RULE_TABLE_RE = re.compile(r"(규칙|rule).*(강제|enforc|check)", re.IGNORECASE)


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


def _recent_dismissed_proposals(con: sqlite3.Connection, repo_name: str, *, limit: int = 30) -> list[dict]:
    rows = con.execute(
        """SELECT id, title, category, path, symbol, pr_count, finding_ids_json,
                  dismiss_reason, decided_at, decided_by, created_at
           FROM gardener_proposals
           WHERE repo = ? AND status = 'dismissed'
           ORDER BY COALESCE(decided_at, created_at) DESC, id DESC
           LIMIT ?""",
        (repo_name, limit),
    ).fetchall()
    return [
        {
            "id": r["id"],
            "title": r["title"],
            "category": r["category"] or "",
            "path": r["path"] or "",
            "symbol": r["symbol"] or "",
            "pr_count": r["pr_count"] or 0,
            "finding_ids": [int(x) for x in _json_list(r["finding_ids_json"]) if _is_pos_int(x)],
            "dismiss_reason": r["dismiss_reason"] or "",
            "decided_at": r["decided_at"],
            "decided_by": r["decided_by"],
            "created_at": r["created_at"],
        }
        for r in rows
    ]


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
        doc = config_io.effective_config(config_io.read_config(con))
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
                "dismissed_proposals": _recent_dismissed_proposals(con, name),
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
