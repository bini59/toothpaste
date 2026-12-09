"""Routine field validation, SQLite CRUD operations, and run record queries."""
from __future__ import annotations

import json
import uuid
from contextlib import contextmanager

from . import config, runner
from . import config_runtime
from .storage.records import event
from .routine_schedule import (
    DEFAULT_TIMEZONE,
    RoutineError,
    RoutineNotFound,
    _is_int,
    _iso,
    _now_dt,
    compute_next_run,
    validate_schedule,
    validate_timezone,
)

NOTIFY_MODES = ("always", "on_error", "on_change", "never")
RUN_STATUSES = ("running", "completed", "failed", "timeout", "stopped")

DEFAULT_TIMEOUT_MIN = 30
MIN_TIMEOUT_MIN = 1
MAX_TIMEOUT_MIN = 120
MAX_NAME_LEN = 120
MAX_DESC_LEN = 2000
MAX_PROMPT_LEN = 32000

_UPDATABLE_FIELDS = frozenset({
    "name", "description", "enabled", "schedule_kind", "schedule_spec", "timezone",
    "prompt", "project_id", "repo", "agent", "timeout_min", "notify_mode", "builder_chat_id",
})


def validate_agent_config(agent: dict | str | None) -> dict | None:
    if agent is None:
        return None
    if isinstance(agent, str):
        if not agent.strip():
            return None
        try:
            agent = json.loads(agent)
        except ValueError as e:
            raise RoutineError(f"agent JSON이 올바르지 않아요: {e}") from None
    if not isinstance(agent, dict):
        raise RoutineError("agent는 {tool, model, effort, ultracode} 객체여야 해요")
    extra = set(agent) - config.AGENT_KEYS
    if extra:
        raise RoutineError(f"agent: 알 수 없는 키 {', '.join(sorted(extra))}")
    normalized = {k: (None if v == "" else v) for k, v in agent.items()}
    cleaned = {k: v for k, v in normalized.items() if v is not None}
    if not cleaned:
        return None
    st = config_runtime.settings()
    inherit = ((st.get("agents") or {}).get("check") or {}).get("tool") or st.get("agent")
    # Pass models={} so validation never invokes `codex debug models` subprocesses.
    errs = config._agent_conf_errors("agent", normalized, inherit, models={})
    if errs:
        raise RoutineError("; ".join(errs))
    out: dict = {}
    for k in ("tool", "model", "effort"):
        if cleaned.get(k):
            out[k] = cleaned[k]
    if "ultracode" in cleaned:
        out["ultracode"] = bool(cleaned["ultracode"])
    return out or None


def _validate_fields(name: str, description: str, prompt: str, schedule_kind: str, schedule_spec,
                     tz_name: str | None, timeout_min, notify_mode: str, enabled, agent,
                     project_id: str | None, repo: str | None, builder_chat_id: str | None) -> dict:
    if not isinstance(name, str) or not name.strip():
        raise RoutineError("루틴 이름을 입력해 주세요")
    clean_name = name.strip()
    if len(clean_name) > MAX_NAME_LEN:
        raise RoutineError(f"루틴 이름은 {MAX_NAME_LEN}자 이하로 입력해 주세요")
    if description is None:
        description = ""
    if not isinstance(description, str) or len(description) > MAX_DESC_LEN:
        raise RoutineError(f"설명은 {MAX_DESC_LEN}자 이하 문자열이어야 해요")
    if not isinstance(prompt, str) or not prompt.strip():
        raise RoutineError("실행 프롬프트를 입력해 주세요")
    clean_prompt = prompt.strip()
    if len(clean_prompt) > MAX_PROMPT_LEN:
        raise RoutineError(f"실행 프롬프트는 {MAX_PROMPT_LEN}자 이하로 입력해 주세요")
    kind, spec = validate_schedule(schedule_kind, schedule_spec)
    tz = validate_timezone(tz_name)
    if not _is_int(timeout_min, MIN_TIMEOUT_MIN, MAX_TIMEOUT_MIN):
        raise RoutineError(f"timeout_min은 {MIN_TIMEOUT_MIN}~{MAX_TIMEOUT_MIN} 사이 정수여야 해요")
    if notify_mode not in NOTIFY_MODES:
        raise RoutineError(f"notify_mode는 {', '.join(NOTIFY_MODES)} 중 하나여야 해요")
    if isinstance(enabled, bool):
        clean_enabled = enabled
    elif isinstance(enabled, int) and enabled in (0, 1):
        clean_enabled = bool(enabled)
    else:
        raise RoutineError("enabled는 true/false여야 해요")
    clean_agent = validate_agent_config(agent)
    for field_name, val in (("project_id", project_id), ("repo", repo), ("builder_chat_id", builder_chat_id)):
        if val is not None and (not isinstance(val, str) or not val.strip()):
            raise RoutineError(f"{field_name}은 비어 있지 않은 문자열 또는 null이어야 해요")
    return {
        "name": clean_name,
        "description": description.strip(),
        "enabled": clean_enabled,
        "schedule_kind": kind,
        "schedule_spec": spec,
        "timezone": tz,
        "prompt": clean_prompt,
        "project_id": project_id.strip() if project_id else None,
        "repo": repo.strip() if repo else None,
        "agent": clean_agent,
        "timeout_min": timeout_min,
        "notify_mode": notify_mode,
        "builder_chat_id": builder_chat_id.strip() if builder_chat_id else None,
    }


def _row_to_routine(row, *, running: bool = False) -> dict:
    d = dict(row)
    d.pop("_running", None)
    d["enabled"] = bool(d["enabled"])
    d["schedule_spec"] = json.loads(d["schedule_spec"])
    raw_agent = d.pop("agent_json", None)
    d["agent"] = json.loads(raw_agent) if raw_agent else None
    d["running"] = bool(running)
    return d


def _row_to_run(row, *, include_output: bool = True) -> dict:
    d = dict(row)
    d["notify_skipped"] = bool(d["notify_skipped"])
    if not include_output:
        d.pop("output", None)
    return d


@contextmanager
def _write(con):
    with con:
        if not con.in_transaction:
            con.execute("BEGIN IMMEDIATE")
        yield


def list_routines(con, *, enabled: bool | None = None, project_id: str | None = None) -> list[dict]:
    where: list[str] = []
    params: list = []
    if enabled is not None:
        where.append("r.enabled = ?")
        params.append(1 if enabled else 0)
    if project_id is not None:
        where.append("r.project_id = ?")
        params.append(project_id)
    clause = f"WHERE {' AND '.join(where)}" if where else ""
    rows = con.execute(
        f"""SELECT r.*,
                   EXISTS(SELECT 1 FROM routine_runs rr WHERE rr.routine_id=r.id AND rr.status='running') AS _running
            FROM routines r {clause} ORDER BY r.created_at ASC, r.id ASC""",
        params,
    ).fetchall()
    return [_row_to_routine(r, running=bool(r["_running"])) for r in rows]


def get_routine(con, routine_id: str) -> dict:
    row = con.execute(
        """SELECT r.*,
                  EXISTS(SELECT 1 FROM routine_runs rr WHERE rr.routine_id=r.id AND rr.status='running') AS _running
           FROM routines r WHERE r.id=?""",
        (routine_id,),
    ).fetchone()
    if not row:
        raise RoutineNotFound(f"루틴을 찾을 수 없어요: {routine_id}")
    return _row_to_routine(row, running=bool(row["_running"]))


def create_routine(con, *, name: str, prompt: str, schedule_kind: str, schedule_spec: dict | str,
                   description: str = "", enabled: bool = True, timezone: str = DEFAULT_TIMEZONE,
                   project_id: str | None = None, repo: str | None = None, agent: dict | str | None = None,
                   timeout_min: int = DEFAULT_TIMEOUT_MIN, notify_mode: str = "always",
                   builder_chat_id: str | None = None, clock=None) -> dict:
    clean = _validate_fields(name, description, prompt, schedule_kind, schedule_spec, timezone,
                             timeout_min, notify_mode, enabled, agent, project_id, repo, builder_chat_id)
    now_dt = _now_dt(clock)
    now_iso = _iso(now_dt)
    next_run_at = (compute_next_run(clean["schedule_kind"], clean["schedule_spec"], clean["timezone"], after=now_dt)
                   if clean["enabled"] else None)
    rid = f"r_{uuid.uuid4().hex[:12]}"
    with _write(con):
        con.execute(
            """INSERT INTO routines(id, name, description, enabled, schedule_kind, schedule_spec, timezone,
                                    prompt, project_id, repo, agent_json, timeout_min, notify_mode,
                                    builder_chat_id, last_run_at, next_run_at, last_status, created_at, updated_at)
               VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)""",
            (rid, clean["name"], clean["description"], int(clean["enabled"]),
             clean["schedule_kind"], json.dumps(clean["schedule_spec"], ensure_ascii=False),
             clean["timezone"], clean["prompt"], clean["project_id"], clean["repo"],
             json.dumps(clean["agent"], ensure_ascii=False) if clean["agent"] else None,
             clean["timeout_min"], clean["notify_mode"], clean["builder_chat_id"],
             None, next_run_at, None, now_iso, now_iso),
        )
        event(con, "routine", f"루틴을 만들었어요: {clean['name']} ({rid})")
    return get_routine(con, rid)


def update_routine(con, routine_id: str, *, clock=None, **fields) -> dict:
    unknown = set(fields) - _UPDATABLE_FIELDS
    if unknown:
        raise RoutineError(f"수정할 수 없는 필드예요: {', '.join(sorted(unknown))}")
    with _write(con):
        existing = get_routine(con, routine_id)
        merged = {
            "name": fields.get("name", existing["name"]),
            "description": fields.get("description", existing["description"]),
            "enabled": fields.get("enabled", existing["enabled"]),
            "schedule_kind": fields.get("schedule_kind", existing["schedule_kind"]),
            "schedule_spec": fields.get("schedule_spec", existing["schedule_spec"]),
            "timezone": fields.get("timezone", existing["timezone"]),
            "prompt": fields.get("prompt", existing["prompt"]),
            "project_id": fields["project_id"] if "project_id" in fields else existing["project_id"],
            "repo": fields["repo"] if "repo" in fields else existing["repo"],
            "agent": fields["agent"] if "agent" in fields else existing["agent"],
            "timeout_min": fields.get("timeout_min", existing["timeout_min"]),
            "notify_mode": fields.get("notify_mode", existing["notify_mode"]),
            "builder_chat_id": fields["builder_chat_id"] if "builder_chat_id" in fields else existing["builder_chat_id"],
        }
        clean = _validate_fields(
            merged["name"], merged["description"], merged["prompt"], merged["schedule_kind"],
            merged["schedule_spec"], merged["timezone"], merged["timeout_min"], merged["notify_mode"],
            merged["enabled"], merged["agent"], merged["project_id"], merged["repo"], merged["builder_chat_id"],
        )
        now_dt = _now_dt(clock)
        now_iso = _iso(now_dt)
        schedule_changed = (
            clean["schedule_kind"] != existing["schedule_kind"]
            or clean["schedule_spec"] != existing["schedule_spec"]
            or clean["timezone"] != existing["timezone"]
        )
        enabled_changed = clean["enabled"] != existing["enabled"]
        if not clean["enabled"]:
            next_run_at = None
        elif enabled_changed or schedule_changed or existing["next_run_at"] is None:
            next_run_at = compute_next_run(clean["schedule_kind"], clean["schedule_spec"], clean["timezone"], after=now_dt)
        else:
            next_run_at = existing["next_run_at"]

        # updated_at tracks routine configuration changes only, not run lifecycle transitions.
        con.execute(
            """UPDATE routines SET name=?, description=?, enabled=?, schedule_kind=?, schedule_spec=?, timezone=?,
                                   prompt=?, project_id=?, repo=?, agent_json=?, timeout_min=?, notify_mode=?,
                                   builder_chat_id=?, next_run_at=?, updated_at=?
               WHERE id=?""",
            (clean["name"], clean["description"], int(clean["enabled"]),
             clean["schedule_kind"], json.dumps(clean["schedule_spec"], ensure_ascii=False),
             clean["timezone"], clean["prompt"], clean["project_id"], clean["repo"],
             json.dumps(clean["agent"], ensure_ascii=False) if clean["agent"] else None,
             clean["timeout_min"], clean["notify_mode"], clean["builder_chat_id"],
             next_run_at, now_iso, routine_id),
        )
    return get_routine(con, routine_id)


def set_enabled(con, routine_id: str, enabled: bool, *, clock=None) -> dict:
    return update_routine(con, routine_id, enabled=bool(enabled), clock=clock)


def delete_routine(con, routine_id: str) -> None:
    handles: list[str] = []
    with _write(con):
        row = con.execute("SELECT id, name FROM routines WHERE id=?", (routine_id,)).fetchone()
        if not row:
            raise RoutineNotFound(f"루틴을 찾을 수 없어요: {routine_id}")
        handles = [
            r["handle"] for r in con.execute(
                "SELECT handle FROM routine_runs WHERE routine_id=? AND status='running' AND handle IS NOT NULL",
                (routine_id,),
            )
        ]
        con.execute("DELETE FROM routine_runs WHERE routine_id=?", (routine_id,))
        con.execute("UPDATE routine_builder_chats SET routine_id=NULL WHERE routine_id=?", (routine_id,))
        con.execute("DELETE FROM routines WHERE id=?", (routine_id,))
        event(con, "routine", f"루틴을 삭제했어요: {row['name']} ({routine_id})")
    for h in handles:
        runner.stop(h)


def list_runs(con, routine_id: str | None = None, *, limit: int = 50, offset: int = 0,
              include_output: bool = True) -> list[dict]:
    if not _is_int(limit, 1, 500):
        raise RoutineError("limit는 1~500 사이 정수여야 해요")
    if not _is_int(offset, 0, 1_000_000):
        raise RoutineError("offset은 0 이상 정수여야 해요")
    params: list = []
    where = ""
    if routine_id is not None:
        get_routine(con, routine_id)
        where = "WHERE routine_id = ?"
        params.append(routine_id)
    cols = "*" if include_output else (
        "id, routine_id, trigger, status, handle, log_path, started_at, finished_at, duration_s, "
        "exit_code, summary, error, notify_skipped, input_tokens, cache_read_input_tokens, "
        "cache_creation_input_tokens, output_tokens"
    )
    rows = con.execute(
        f"SELECT {cols} FROM routine_runs {where} ORDER BY id DESC LIMIT ? OFFSET ?",
        (*params, limit, offset),
    ).fetchall()
    return [_row_to_run(r, include_output=include_output) for r in rows]


def get_run(con, run_id: int) -> dict:
    if not _is_int(run_id, 1, 2**63 - 1):
        raise RoutineError("잘못된 실행 ID예요")
    row = con.execute("SELECT * FROM routine_runs WHERE id=?", (run_id,)).fetchone()
    if not row:
        raise RoutineNotFound(f"실행 기록을 찾을 수 없어요: {run_id}")
    return _row_to_run(row, include_output=True)
