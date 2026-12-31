"""Gardener run recording, log reading, manual execution, and finalization."""
from __future__ import annotations

import json
import math
import os
import sqlite3
from datetime import datetime, timezone
from pathlib import Path

from .. import notifications, runner
from .. import runtime
from ..storage import config_io
from ..storage.records import event, meta_get, meta_set
from .common import (
    DEFAULT_LOG_TAIL_BYTES,
    GARDENER_META_KEY,
    MANUAL_RUN_TIMEOUT_MIN,
    MAX_LOG_TAIL_BYTES,
    RUN_STATUSES,
    RUN_TRIGGERS,
    GardenerConflict,
    GardenerError,
    GardenerNotFound,
    _is_pos_int,
    _normalize_id_list,
    _open_gardener_work,
    _parse_ts,
    _pending_proposals,
    _row_to_run,
    _running_run,
    _utc_now,
    _write,
)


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
    doc = config_io.effective_config(config_io.read_config(con))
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


def _manual_run_prompt(repo: str, run_id: int, *, force: bool = False) -> str:
    base = (runtime.ROOT / "prompts" / "automation_gardener.md").read_text(encoding="utf-8")
    propose_flags = f"--run-id {run_id} --force" if force else f"--run-id {run_id}"
    force_line = (
        "- Force run (`force=true`): open gardener tickets/PRs or existing pending proposals do NOT block new proposals; pass `--force` to `{{TP}} gardener propose`.\n"
        if force
        else ""
    )
    header = (
        "## Manual Single-Repo Run Context\n"
        f"- Target repository ONLY: `{repo}` (do not analyze or record other repositories in this run).\n"
        f"- Pre-created `gardener_runs` ID: `{run_id}`.\n"
        f"- Run `{{{{TP}}}} gardener queue --repo {repo} --all --json` to inspect this repository even if the regular interval has not elapsed.\n"
        f"{force_line}"
        f"- Pass `{propose_flags}` to `{{{{TP}}}} gardener propose` and `--run-id {run_id}` to `{{{{TP}}}} gardener record`.\n\n"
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

    doc = config_io.effective_config(config_io.read_config(con))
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

    prompt_text = _manual_run_prompt(repo, run_id, force=bool(force))
    try:
        handle = runner.launch(
            str(runtime.ROOT),
            prompt_text,
            "auto-gardener",
            role=runner.AUTOMATION_ROLES["gardener"],
            split_stderr=True,
            repo=repo,
            wake_targets=("gardener",),
            gardener_run_id=run_id,
            gardener_force=bool(force),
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
