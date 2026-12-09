"""Routine execution context, run lifecycle transitions, scheduling tick, and log reading."""
from __future__ import annotations

import json
import os
import sys
from datetime import datetime, timezone
from pathlib import Path

from . import notifications, runner
from . import config_runtime
from . import runtime
from .storage.records import event
from .routine_schedule import (
    RoutineConflict,
    RoutineError,
    RoutineNotFound,
    _is_int,
    _iso,
    _now_dt,
    _parse_iso,
    compute_next_run,
)
from .routine_store import (
    DEFAULT_TIMEOUT_MIN,
    _write,
    get_routine,
    get_run,
)

TRIGGERS = ("schedule", "manual")
DEFAULT_MAX_CONCURRENT = 3
MAX_OUTPUT_BYTES = 200 * 1024
DEFAULT_LOG_TAIL_BYTES = 65536
MAX_LOG_TAIL_BYTES = 1_048_576
NO_ALERT_MARKER = "[NO_ALERT]"


def _data_dir() -> Path:
    # Look up DATA dynamically on ticket_pilot.routines so tests patching routines.DATA take effect.
    mod = sys.modules.get("ticket_pilot.routines")
    return getattr(mod, "DATA", runtime.DATA) if mod is not None else runtime.DATA


def _root_dir() -> Path:
    mod = sys.modules.get("ticket_pilot.routines")
    return getattr(mod, "ROOT", runtime.ROOT) if mod is not None else runtime.ROOT


def _truncate_utf8(text: str, max_bytes: int) -> str:
    raw = text.encode("utf-8", errors="replace")
    if len(raw) <= max_bytes:
        return text
    return raw[:max_bytes].decode("utf-8", errors="ignore")


def _repo_path(con, pm: dict, repo_name: str) -> str | None:
    entry = (pm.get("repos") or {}).get(repo_name)
    raw = entry.get("path") if entry else None
    if not raw:
        row = con.execute("SELECT path FROM repos WHERE name=?", (repo_name,)).fetchone()
        raw = row["path"] if row else None
    return os.path.expanduser(raw) if raw else None


def _resolve_execution_context(con, routine: dict) -> tuple[str, list[str], str | None, str]:
    """Resolve (cwd, add_dirs, repo_name, context_markdown) for a routine run."""
    pm = config_runtime.project_map()
    project_id = routine.get("project_id")
    repo_name = routine.get("repo")
    proj = next((p for p in pm.get("projects") or [] if p.get("id") == project_id), None) if project_id else None

    if repo_name:
        path = _repo_path(con, pm, repo_name)
        if not path or not os.path.isdir(path):
            raise RoutineError(f"루틴 레포 '{repo_name}'의 체크아웃 경로를 찾을 수 없어요: {path or '미설정'}")
        add_dirs: list[str] = []
        if proj:
            for rr in proj.get("repos") or []:
                other = rr.get("repo")
                if other and other != repo_name:
                    op = _repo_path(con, pm, other)
                    if op and os.path.isdir(op):
                        add_dirs.append(op)
        lines = [
            f"- Project: {proj.get('name')} (`{project_id}`)" if proj else "- Project: (none)",
            f"- Primary repo checkout (cwd, READ-ONLY): `{repo_name}` -> `{path}`",
        ]
        if add_dirs:
            lines.append("- Additional project repo checkouts (READ-ONLY): " + ", ".join(f"`{d}`" for d in add_dirs))
        return path, add_dirs, repo_name, "\n".join(lines)

    if project_id:
        if proj and proj.get("repos"):
            default_repo = config_runtime.default_repo(proj)
            path = _repo_path(con, pm, default_repo) if default_repo else None
            if not path or not os.path.isdir(path):
                raise RoutineError(
                    f"프로젝트 '{project_id}' 기본 레포 '{default_repo}'의 체크아웃 경로를 찾을 수 없어요: {path or '미설정'}"
                )
            add_dirs = []
            for rr in proj.get("repos") or []:
                other = rr.get("repo")
                if other and other != default_repo:
                    op = _repo_path(con, pm, other)
                    if op and os.path.isdir(op):
                        add_dirs.append(op)
            lines = [
                f"- Project: {proj.get('name')} (`{project_id}`)",
                f"- Primary repo checkout (cwd, READ-ONLY): `{default_repo}` -> `{path}`",
            ]
            if add_dirs:
                lines.append("- Additional project repo checkouts (READ-ONLY): " + ", ".join(f"`{d}`" for d in add_dirs))
            return path, add_dirs, default_repo, "\n".join(lines)

    work_dir = _data_dir() / "routine-work"
    work_dir.mkdir(parents=True, exist_ok=True)
    ctx_lines = [f"- Working directory: `{work_dir}` (neutral workspace, no repo checkout attached)"]
    if project_id:
        ctx_lines.append(f"- Project ID: `{project_id}`")
    return str(work_dir), [], None, "\n".join(ctx_lines)


def _render_prompt(routine: dict, trigger: str, run_at: str, context_info: str) -> str:
    template = (_root_dir() / "prompts" / "routine_run.md").read_text(encoding="utf-8")
    return (
        template.replace("{{ROUTINE_NAME}}", routine["name"])
        .replace("{{ROUTINE_ID}}", routine["id"])
        .replace("{{ROUTINE_DESCRIPTION}}", routine["description"] or "(없음)")
        .replace("{{TRIGGER}}", trigger)
        .replace("{{RUN_AT}}", run_at)
        .replace("{{NOTIFY_MODE}}", routine["notify_mode"])
        .replace("{{CONTEXT_INFO}}", context_info)
        .replace("{{PROMPT}}", routine["prompt"])
    )


def trigger_run(con, routine_id: str, trigger: str = "manual", *, clock=None) -> dict:
    if trigger not in TRIGGERS:
        raise RoutineError(f"trigger는 {', '.join(TRIGGERS)} 중 하나여야 해요")
    finalize_running(con, routine_id=routine_id, clock=clock)
    now_dt = _now_dt(clock)
    now_iso = _iso(now_dt)

    with _write(con):
        routine = get_routine(con, routine_id)
        if con.execute("SELECT 1 FROM routine_runs WHERE routine_id=? AND status='running' LIMIT 1",
                       (routine_id,)).fetchone():
            raise RoutineConflict(f"루틴 '{routine['name']}'이 이미 실행 중이에요")
        cwd, add_dirs, repo_name, context_info = _resolve_execution_context(con, routine)
        rendered = _render_prompt(routine, trigger, now_iso, context_info)
        cur = con.execute(
            "INSERT INTO routine_runs(routine_id, trigger, status, started_at) VALUES(?,?,?,?)",
            (routine_id, trigger, "running", now_iso),
        )
        run_id = cur.lastrowid
        next_run_at = routine["next_run_at"]
        if trigger == "schedule" and routine["enabled"]:
            next_run_at = compute_next_run(
                routine["schedule_kind"], routine["schedule_spec"], routine["timezone"], after=now_dt,
            )
        con.execute(
            "UPDATE routines SET last_run_at=?, next_run_at=?, last_status='running' WHERE id=?",
            (now_iso, next_run_at, routine_id),
        )

    try:
        handle = runner.launch(
            cwd, rendered, f"routine-{routine_id}",
            agent=routine["agent"], split_stderr=True, add_dirs=add_dirs or None,
            role="check", repo=repo_name,
        )
    except Exception as e:  # noqa: BLE001
        err_msg = str(e)
        fail_summary = next((ln.strip() for ln in err_msg.splitlines() if ln.strip()), err_msg)[:240]
        with _write(con):
            cur = con.execute(
                """UPDATE routine_runs SET status='failed', finished_at=?, duration_s=0.0, error=?, summary=?
                   WHERE id=? AND status='running'""",
                (now_iso, err_msg, fail_summary, run_id),
            )
            if cur.rowcount:
                con.execute(
                    "UPDATE routines SET last_status='failed' WHERE id=?",
                    (routine_id,),
                )
                event(con, "routine", f"routine {routine_id} ({routine['name']}): failed: {fail_summary}")
                event(con, "error", f"routine {routine_id}: start failed: {err_msg}")
                notifications.routine(
                    con,
                    routine,
                    {
                        "id": run_id,
                        "routine_id": routine_id,
                        "status": "failed",
                        "summary": fail_summary,
                        "output": "",
                        "error": err_msg,
                    },
                    has_no_alert=False,
                )
        raise RoutineError(f"루틴 에이전트를 시작하지 못했어요: {err_msg}", 500) from e

    lp = runner.log_path(handle)
    with _write(con):
        con.execute("UPDATE routine_runs SET handle=?, log_path=? WHERE id=?",
                    (handle, str(lp) if lp else None, run_id))
    return get_run(con, run_id)


def _read_stderr_tail(log_path_str: str | None, max_bytes: int = 1500) -> str:
    if not log_path_str:
        return ""
    err_path = Path(f"{log_path_str}.err")
    try:
        if err_path.is_symlink() or not err_path.is_file():
            return ""
        size = err_path.stat().st_size
        with err_path.open("rb") as f:
            f.seek(max(0, size - max_bytes))
            return f.read().decode("utf-8", errors="replace").strip()
    except OSError:
        return ""


def _extract_summary_and_alert(output: str, error: str | None) -> tuple[str, bool]:
    lines = [ln.strip() for ln in output.splitlines() if ln.strip()]
    has_no_alert = bool(lines and lines[-1] == NO_ALERT_MARKER)
    content_lines = lines[:-1] if has_no_alert else lines
    if content_lines:
        return content_lines[0][:240], has_no_alert
    if has_no_alert:
        return NO_ALERT_MARKER, True
    if error:
        err_lines = [ln.strip() for ln in error.splitlines() if ln.strip()]
        if err_lines:
            return err_lines[0][:240], False
    return "", False


def _notify_skipped(notify_mode: str, status: str, has_no_alert: bool) -> int:
    if notify_mode == "never":
        return 1
    if notify_mode == "on_error":
        return 1 if status == "completed" else 0
    if notify_mode == "on_change":
        return 1 if (status == "completed" and has_no_alert) else 0
    return 0


def _unpack_usage(usage) -> tuple[int | None, int | None, int | None, int | None]:
    if not isinstance(usage, (tuple, list)) or len(usage) < 4:
        return (None, None, None, None)
    return tuple(usage[:4])  # type: ignore[return-value]


def finalize_running(con, *, routine_id: str | None = None, clock=None) -> list[dict]:
    now_dt = _now_dt(clock)
    now_iso = _iso(now_dt)
    sql = """SELECT rr.*, r.name AS routine_name, r.timeout_min, r.notify_mode
             FROM routine_runs rr JOIN routines r ON r.id=rr.routine_id
             WHERE rr.status='running'"""
    params: tuple = ()
    if routine_id is not None:
        sql += " AND rr.routine_id=?"
        params = (routine_id,)
    sql += " ORDER BY rr.id ASC"
    rows = con.execute(sql, params).fetchall()
    finalized: list[dict] = []

    for row in rows:
        handle = row["handle"]
        started_dt = _parse_iso(row["started_at"])
        elapsed_s = max(0.0, (now_dt - started_dt).total_seconds())
        timeout_min = row["timeout_min"] or DEFAULT_TIMEOUT_MIN
        timeout_s = timeout_min * 60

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
            finished_at = _iso(finished_dt)
        else:
            finished_dt = now_dt
            finished_at = now_iso
        if isinstance(start_ts, (int, float)) and isinstance(end_ts, (int, float)):
            duration_s = round(max(0.0, end_ts - start_ts), 3)
        else:
            duration_s = round(max(0.0, (finished_dt - started_dt).total_seconds()), 3)

        raw_text = (runner.last_message(handle, MAX_OUTPUT_BYTES * 2) or "").strip() if handle else ""
        output = _truncate_utf8(raw_text, MAX_OUTPUT_BYTES)

        if timed_out:
            status = "timeout"
            error = f"제한 시간({timeout_min}분)을 초과해 중단했어요"
        elif code == 0:
            status = "completed"
            error = None
        else:
            status = "failed"
            err_tail = _read_stderr_tail(row["log_path"] or (str(lp) if (lp := runner.log_path(handle)) else None))
            error = f"종료 코드 {code}" + (f"\n{err_tail}" if err_tail else "")

        summary, has_no_alert = _extract_summary_and_alert(raw_text, error)
        notify_skipped = _notify_skipped(row["notify_mode"] or "always", status, has_no_alert)
        usage_end = end_ts if isinstance(end_ts, (int, float)) else None
        in_tok, cache_read_tok, cache_create_tok, out_tok = _unpack_usage(
            runner.turn_usage(handle, usage_end) if handle else None
        )

        with _write(con):
            cur = con.execute(
                """UPDATE routine_runs
                   SET status=?, finished_at=?, duration_s=?, exit_code=?, summary=?, output=?, error=?,
                       notify_skipped=?, input_tokens=?, cache_read_input_tokens=?,
                       cache_creation_input_tokens=?, output_tokens=?
                   WHERE id=? AND status='running'""",
                (status, finished_at, duration_s, code, summary, output, error, notify_skipped,
                 in_tok, cache_read_tok, cache_create_tok, out_tok, row["id"]),
            )
            if cur.rowcount:
                con.execute(
                    "UPDATE routines SET last_status=? WHERE id=?",
                    (status, row["routine_id"]),
                )
                detail = summary or error or ""
                msg = f"routine {row['routine_id']} ({row['routine_name']}): {status}" + (f": {detail}" if detail else "")
                event(con, "routine", msg)
                if status in ("failed", "timeout"):
                    event(con, "error", msg)
                notifications.routine(
                    con,
                    {"id": row["routine_id"], "name": row["routine_name"], "notify_mode": row["notify_mode"]},
                    {
                        "id": row["id"],
                        "routine_id": row["routine_id"],
                        "status": status,
                        "summary": summary,
                        "output": output,
                        "error": error,
                        "notify_skipped": notify_skipped,
                    },
                    has_no_alert=has_no_alert,
                )
        if cur.rowcount:
            finalized.append(get_run(con, row["id"]))

    return finalized


def advance(con, *, clock=None, max_concurrent: int = DEFAULT_MAX_CONCURRENT) -> dict:
    """Finalize completed/timed-out runs and launch due enabled routines up to `max_concurrent`."""
    now_dt = _now_dt(clock)
    fixed_clock = lambda: now_dt  # noqa: E731
    finalized = finalize_running(con, clock=fixed_clock)

    active = con.execute("SELECT COUNT(*) FROM routine_runs WHERE status='running'").fetchone()[0]
    slots = max(0, max_concurrent - active)
    started: list[dict] = []
    if slots <= 0:
        return {"finalized": finalized, "started": started}

    candidates = con.execute(
        """SELECT r.* FROM routines r
           WHERE r.enabled=1 AND r.next_run_at IS NOT NULL
             AND NOT EXISTS (SELECT 1 FROM routine_runs rr WHERE rr.routine_id=r.id AND rr.status='running')
           ORDER BY r.next_run_at ASC, r.id ASC""",
    ).fetchall()

    for row in candidates:
        if slots <= 0:
            break
        if _parse_iso(row["next_run_at"]) > now_dt:
            continue
        try:
            run = trigger_run(con, row["id"], trigger="schedule", clock=fixed_clock)
            started.append(run)
            slots -= 1
        except RoutineConflict:
            continue
        except Exception as e:  # noqa: BLE001
            try:
                con.rollback()
            except Exception:  # noqa: BLE001
                pass
            try:
                nxt = compute_next_run(row["schedule_kind"], json.loads(row["schedule_spec"]),
                                       row["timezone"], after=now_dt)
            except Exception:  # noqa: BLE001
                nxt = None
            with _write(con):
                con.execute("UPDATE routines SET next_run_at=?, last_status='failed' WHERE id=?",
                            (nxt, row["id"]))
                event(con, "error", f"routine {row['id']} ({row['name']}): {e}")

    return {"finalized": finalized, "started": started}


def stop_run(con, run_id: int, *, clock=None) -> dict:
    row = con.execute(
        """SELECT rr.*, r.notify_mode FROM routine_runs rr
           JOIN routines r ON r.id=rr.routine_id WHERE rr.id=?""",
        (run_id,),
    ).fetchone()
    if not row:
        raise RoutineNotFound(f"실행 기록을 찾을 수 없어요: {run_id}")
    if row["status"] != "running":
        raise RoutineConflict("실행 중인 작업만 중지할 수 있어요")

    handle = row["handle"]
    if handle:
        runner.stop(handle)
    now_dt = _now_dt(clock)
    now_iso = _iso(now_dt)
    started_dt = _parse_iso(row["started_at"])
    start_ts, end_ts = runner.window(handle) if handle else (None, None)
    if isinstance(start_ts, (int, float)) and isinstance(end_ts, (int, float)):
        duration_s = round(max(0.0, end_ts - start_ts), 3)
    else:
        duration_s = round(max(0.0, (now_dt - started_dt).total_seconds()), 3)

    raw_output = runner.last_message(handle, MAX_OUTPUT_BYTES) if handle else ""
    output = _truncate_utf8((raw_output or "").strip(), MAX_OUTPUT_BYTES)
    summary, _ = _extract_summary_and_alert(output, None)
    if not summary:
        summary = "(사용자가 중지했어요)"
    usage_end = end_ts if isinstance(end_ts, (int, float)) else None
    in_tok, cache_read_tok, cache_create_tok, out_tok = _unpack_usage(
        runner.turn_usage(handle, usage_end) if handle else None
    )

    with _write(con):
        cur = con.execute(
            """UPDATE routine_runs
               SET status='stopped', finished_at=?, duration_s=?, summary=?, output=?,
                   notify_skipped=1, input_tokens=?, cache_read_input_tokens=?,
                   cache_creation_input_tokens=?, output_tokens=?
               WHERE id=? AND status='running'""",
            (now_iso, duration_s, summary, output, in_tok, cache_read_tok, cache_create_tok, out_tok, run_id),
        )
        if not cur.rowcount:
            raise RoutineConflict("실행이 이미 종료되었어요")
        con.execute("UPDATE routines SET last_status='stopped' WHERE id=?",
                    (row["routine_id"],))
    return get_run(con, run_id)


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


def read_run_log(con, run_id: int, *, tail_bytes: int = DEFAULT_LOG_TAIL_BYTES) -> dict:
    run = get_run(con, run_id)
    if not _is_int(tail_bytes, 1, MAX_LOG_TAIL_BYTES):
        raise RoutineError(f"tail_bytes는 1~{MAX_LOG_TAIL_BYTES} 사이 정수여야 해요")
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
