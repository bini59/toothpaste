"""Gardener proposal registration, listing, approval, and dismissal."""
from __future__ import annotations

import fcntl
import json
import os
import sqlite3
import threading
from contextlib import contextmanager
from datetime import datetime

from .. import review_findings, ticket_write
from .. import runtime
from ..storage import config_io
from ..storage.records import event
from .common import (
    GARDENER_TITLE_PREFIX,
    PROPOSAL_STATUSES,
    GardenerConflict,
    GardenerError,
    GardenerNotFound,
    _create_ticket_args,
    _is_pos_int,
    _json_list,
    _normalize_id_list,
    _open_gardener_work,
    _pending_proposals,
    _row_to_proposal,
    _utc_now,
    _write,
    repo_config,
)

_PROPOSAL_LOCK = threading.Lock()


@contextmanager
def _proposal_lock():
    """Serialize proposal approval/dismissal across threads and separate CLI/HTTP processes."""
    with _PROPOSAL_LOCK:
        runtime.DATA.mkdir(parents=True, exist_ok=True)
        with (runtime.DATA / "gardener-proposal.lock").open("w") as lock_fh:
            fcntl.flock(lock_fh, fcntl.LOCK_EX)
            try:
                yield
            finally:
                fcntl.flock(lock_fh, fcntl.LOCK_UN)


def _env_truthy(name: str) -> bool:
    return (os.environ.get(name) or "").strip().lower() in ("1", "true", "yes")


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
    force: bool = False,
    now_dt: datetime | None = None,
) -> dict:
    """Register a pending gardener proposal (`mode: propose`) for owner approval."""
    doc = config_io.effective_config(config_io.read_config(con))
    repos_map = (doc.get("project_map") or {}).get("repos") or {}
    if repo not in repos_map:
        raise GardenerNotFound(f"설정에 없는 레포예요: {repo}")
    if not isinstance(title, str) or not title.strip():
        raise GardenerError("제안 제목(title)이 필요해요")
    if not isinstance(body, str) or not body.strip():
        raise GardenerError("제안 본문(body)이 필요해요")
    if isinstance(pr_count, bool) or not isinstance(pr_count, int) or pr_count < 0:
        raise GardenerError("pr_count는 0 이상 정수여야 해요")
    if not isinstance(force, bool):
        raise GardenerError("force는 true/false여야 해요")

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
    raw_env_run = (os.environ.get("TP_GARDENER_RUN_ID") or "").strip()
    env_run_matched = False
    if run_id is None:
        if raw_env_run.isdigit():
            cand = int(raw_env_run)
            if cand > 0:
                env_row = con.execute(
                    "SELECT id FROM gardener_runs WHERE id=? AND repo=? AND status='running'",
                    (cand, repo),
                ).fetchone()
                if env_row:
                    run_id = cand
                    env_run_matched = True
    elif raw_env_run.isdigit() and int(raw_env_run) == run_id:
        env_run_matched = True

    env_force_allowed = _env_truthy("TP_GARDENER_FORCE") and (not raw_env_run or env_run_matched)
    effective_force = force or env_force_allowed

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

        if not effective_force:
            open_tickets, open_prs = _open_gardener_work(con, doc, repo)
            if open_tickets or open_prs:
                raise GardenerConflict(
                    f"{repo}: 이미 열려 있는 정원사 티켓/PR이 있어 새 제안을 등록할 수 없어요"
                )

        pending = _pending_proposals(con, repo)
        if pending:
            if effective_force:
                dup_candidates = [p for p in pending if run_id is not None and p["run_id"] == run_id]
            else:
                same_run_allowed = (
                    run_id is not None
                    and all(p["run_id"] == run_id for p in pending)
                    and len(pending) < cfg["max_prs"]
                )
                if not same_run_allowed:
                    raise GardenerConflict(
                        f"{repo}: 이미 승인 대기 중인 정원사 제안이 있어요 (#{pending[0]['id']})"
                    )
                dup_candidates = pending

            for p in dup_candidates:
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
        doc = config_io.effective_config(config_io.read_config(con))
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
    mark_findings_wontfix: bool = False,
    actor: str = "dashboard",
    now_dt: datetime | None = None,
) -> dict:
    """Dismiss a pending gardener proposal with an optional reason and optional wontfix finding transition."""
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
    if not isinstance(mark_findings_wontfix, bool):
        raise GardenerError("mark_findings_wontfix는 true/false여야 해요")

    ts_str = _utc_now(now_dt).isoformat(timespec="seconds")
    wontfix_finding_ids: list[int] = []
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
            if mark_findings_wontfix:
                linked_ids: list[int] = []
                seen_ids: set[int] = set()
                for raw_fid in _json_list(row["finding_ids_json"]):
                    if _is_pos_int(raw_fid) and raw_fid not in seen_ids:
                        seen_ids.add(raw_fid)
                        linked_ids.append(int(raw_fid))
                if linked_ids:
                    ph = ",".join("?" * len(linked_ids))
                    open_rows = con.execute(
                        f"""SELECT id FROM review_findings
                            WHERE id IN ({ph}) AND repo = ? AND status = 'open'
                            ORDER BY id ASC""",
                        (*linked_ids, row["repo"]),
                    ).fetchall()
                    wontfix_finding_ids = [int(r["id"]) for r in open_rows]
                    if wontfix_finding_ids:
                        ph2 = ",".join("?" * len(wontfix_finding_ids))
                        con.execute(
                            f"UPDATE review_findings SET status='wontfix' WHERE id IN ({ph2}) AND status='open'",
                            wontfix_finding_ids,
                        )
            suffix = f" ({clean_reason})" if clean_reason else ""
            wontfix_note = f" · 관련 지적 {len(wontfix_finding_ids)}건 wontfix" if wontfix_finding_ids else ""
            event(con, "gardener", f"{row['repo']}: 정원사 제안 #{proposal_id} 기각{suffix}{wontfix_note} · {actor}")

    return {
        "ok": True,
        "proposal": get_proposal(con, proposal_id),
        "wontfix_finding_ids": wontfix_finding_ids,
    }
