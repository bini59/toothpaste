"""Codebase gardener: periodic mistake analysis, precheck gating, run tracking, and manual /no-prose audits."""
from __future__ import annotations

import argparse
import copy
import json
import os
import re
import sqlite3
import subprocess
import threading
from datetime import datetime, timedelta, timezone
from pathlib import Path

from . import core, notifications, review_findings, ticket_write
from .core import db, event, meta_get, meta_set, now

GARDEN_INTERVALS = ("daily", "weekly", "biweekly", "monthly")
GARDEN_INTERVAL_DAYS = {
    "daily": 1,
    "weekly": 7,
    "biweekly": 14,
    "monthly": 30,
}
GARDEN_SCOPES = ("findings", "checks", "reverts")
GARDEN_KEYS = frozenset({
    "enabled",
    "interval",
    "max_prs",
    "min_occurrences",
    "min_merged_prs",
    "scope",
    "prose_audit",
})
DEFAULT_REPO_GARDEN: dict = {
    "enabled": False,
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


class GardenerError(ValueError):
    """Raised on invalid gardener operations or blocked manual audits."""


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
    last_run_at = run_info.get("last_run_at") if isinstance(run_info, dict) else None
    since_dt = _parse_ts(last_run_at)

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

    new_open_findings = 0
    for row in con.execute(
        "SELECT created_at FROM review_findings WHERE repo=? AND status='open'",
        (repo_name,),
    ).fetchall():
        ts = _parse_ts(row["created_at"])
        if since_dt is None or (ts is not None and ts > since_dt):
            new_open_findings += 1

    open_tickets, open_prs = _open_gardener_work(con, doc, repo_name)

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

    return {
        "repo": repo_name,
        "eligible": len(reasons) == 0,
        "reasons": reasons,
        "garden": cfg,
        "last_run_at": last_run_at,
        "last_result": run_info.get("last_result") if isinstance(run_info, dict) else None,
        "last_tickets": run_info.get("last_tickets") if isinstance(run_info, dict) else [],
        "merged_prs_since": merged_prs_since,
        "new_open_findings": new_open_findings,
        "open_gardener_tickets": open_tickets,
        "open_gardener_prs": open_prs,
    }


def status(con: sqlite3.Connection | None = None, *, now_dt: datetime | None = None) -> dict:
    """Return global/per-repo gardener status for all configured repositories."""
    owned = con is None
    if con is None:
        con = db()
    try:
        doc = core.effective_config(core.read_config(con))
        st = doc["settings"]
        global_enabled = bool((st.get("garden") or {}).get("enabled", False))
        runs_meta = meta_get(con, GARDENER_META_KEY)
        if not isinstance(runs_meta, dict):
            runs_meta = {}
        current_dt = _utc_now(now_dt)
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
            raise GardenerError(f"설정에 없는 레포예요: {repo}")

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


def record_run(
    con: sqlite3.Connection,
    repo: str,
    *,
    tickets: list[str] | None = None,
    url: str | None = None,
    note: str = "",
    now_dt: datetime | None = None,
) -> dict:
    """Record a gardener run for `repo`. Sends an inbox notification ONLY when tickets were created."""
    doc = core.effective_config(core.read_config(con))
    repos_map = (doc.get("project_map") or {}).get("repos") or {}
    if repo not in repos_map:
        raise GardenerError(f"설정에 없는 레포예요: {repo}")

    cleaned = [t.strip() for t in (tickets or []) if isinstance(t, str) and t.strip()]
    ts_str = _utc_now(now_dt).isoformat(timespec="seconds")
    result = "created" if cleaned else "noop"
    clean_note = (note or "").strip()

    runs_meta = meta_get(con, GARDENER_META_KEY)
    if not isinstance(runs_meta, dict):
        runs_meta = {}
    runs_meta = dict(runs_meta)
    runs_meta[repo] = {
        "last_run_at": ts_str,
        "last_result": result,
        "last_tickets": cleaned,
        "last_note": clean_note,
    }
    meta_set(con, GARDENER_META_KEY, runs_meta)

    if cleaned:
        msg = f"{repo}: 정원사 티켓 {len(cleaned)}건 발행 ({', '.join(cleaned)})"
    else:
        msg = f"{repo}: 반복 실수 없음 (no-op)"
    if clean_note:
        msg += f" · {clean_note}"
    event(con, "gardener", msg)
    notif_id = notifications.gardener(con, repo, cleaned, clean_note, href=url or "#gardener", ts=ts_str)
    con.commit()
    return {
        "ok": True,
        "repo": repo,
        "result": result,
        "tickets": cleaned,
        "notified": notif_id is not None,
        "last_run_at": ts_str,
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
        raise GardenerError("수동 /no-prose 감사는 에이전트나 자동화에서 실행할 수 없어요. 대시보드나 터미널에서 직접 실행하세요")
    doc = core.effective_config(core.read_config(con))
    repos_map = (doc.get("project_map") or {}).get("repos") or {}
    if repo not in repos_map:
        raise GardenerError(f"설정에 없는 레포예요: {repo}")

    cfg = repo_config(repos_map[repo])
    if not cfg["prose_audit"] and not force:
        raise GardenerError(
            f"{repo}: prose_audit 설정이 꺼져 있어요. repo.{repo}.garden.prose_audit를 켜거나 --force로 실행하세요"
        )

    open_prose, open_prose_prs = _open_gardener_work(con, doc, repo, title_prefix=PROSE_AUDIT_TITLE_PREFIX)
    if (open_prose or open_prose_prs) and not force:
        existing_ref = (
            open_prose[0].get("key") or open_prose[0].get("gid")
            if open_prose
            else f"PR #{open_prose_prs[0]['number']}"
        )
        raise GardenerError(f"{repo}: 이미 열려 있는 /no-prose 감사 작업이 있어요 ({existing_ref})")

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
        title=f"{PROSE_AUDIT_TITLE_PREFIX}[{repo}] AGENTS.md 및 문서 산문 감사 (/no-prose)",
        body=_prose_audit_body(repo, project["id"]),
        assignee=_assignee_for_project(project),
        tag=tags,
        parent=None,
        milestone=None,
        depends_on=None,
    )
    created = ticket_write.run(ns)
    event(con, "gardener", f"{repo}: /no-prose 감사 티켓 발행 ({created['key']}) · {actor}")
    con.commit()
    return {
        "ok": True,
        "repo": repo,
        "project_id": project["id"],
        "ticket": created,
    }
