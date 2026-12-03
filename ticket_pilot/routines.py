"""User-defined automations (routines): schedule validation, execution lifecycle, and run logs."""
from __future__ import annotations

import calendar
import json
import os
import re
import uuid
from contextlib import contextmanager
from datetime import date, datetime, timedelta, timezone
from pathlib import Path
from typing import Callable
from zoneinfo import ZoneInfo, ZoneInfoNotFoundError

from . import config, core, notifications, runner
from .core import ROOT, event

DATA = core.DATA

SCHEDULE_KINDS = ("interval", "daily", "weekly", "cron")
NOTIFY_MODES = ("always", "on_error", "on_change", "never")
RUN_STATUSES = ("running", "completed", "failed", "timeout", "stopped")
TRIGGERS = ("schedule", "manual")

DEFAULT_TIMEZONE = "Asia/Seoul"
DEFAULT_TIMEOUT_MIN = 30
MIN_TIMEOUT_MIN = 1
MAX_TIMEOUT_MIN = 120
MAX_INTERVAL_MIN = 525_600
DEFAULT_MAX_CONCURRENT = 3
MAX_OUTPUT_BYTES = 200 * 1024
DEFAULT_LOG_TAIL_BYTES = 65536
MAX_LOG_TAIL_BYTES = 1_048_576
MAX_NAME_LEN = 120
MAX_DESC_LEN = 2000
MAX_PROMPT_LEN = 32000
NO_ALERT_MARKER = "[NO_ALERT]"

_UPDATABLE_FIELDS = frozenset({
    "name", "description", "enabled", "schedule_kind", "schedule_spec", "timezone",
    "prompt", "project_id", "repo", "agent", "timeout_min", "notify_mode", "builder_chat_id",
})


class RoutineError(Exception):
    def __init__(self, message: str, status: int = 400):
        super().__init__(message)
        self.status = status


class RoutineNotFound(RoutineError):
    def __init__(self, message: str = "루틴을 찾을 수 없어요"):
        super().__init__(message, 404)


class RoutineConflict(RoutineError):
    def __init__(self, message: str = "이미 실행 중인 루틴이에요"):
        super().__init__(message, 409)


def _now_dt(clock: datetime | Callable[[], datetime] | None = None) -> datetime:
    dt = clock() if callable(clock) else (clock if clock is not None else datetime.now(timezone.utc))
    if dt.tzinfo is None:
        return dt.replace(tzinfo=timezone.utc)
    return dt.astimezone(timezone.utc)


def _iso(dt: datetime) -> str:
    return dt.astimezone(timezone.utc).isoformat(timespec="seconds")


def _parse_iso(value: str | datetime) -> datetime:
    if isinstance(value, datetime):
        dt = value
    else:
        dt = datetime.fromisoformat(str(value).replace("Z", "+00:00"))
    if dt.tzinfo is None:
        return dt.replace(tzinfo=timezone.utc)
    return dt.astimezone(timezone.utc)


def _is_int(value, lo: int, hi: int) -> bool:
    return isinstance(value, int) and not isinstance(value, bool) and lo <= value <= hi


def _truncate_utf8(text: str, max_bytes: int) -> str:
    raw = text.encode("utf-8", errors="replace")
    if len(raw) <= max_bytes:
        return text
    return raw[:max_bytes].decode("utf-8", errors="ignore")


def validate_timezone(tz_name: str | None) -> str:
    if tz_name is None:
        return DEFAULT_TIMEZONE
    if not isinstance(tz_name, str) or not tz_name.strip():
        raise RoutineError("타임존은 비어 있지 않은 IANA 문자열이어야 해요")
    name = tz_name.strip()
    try:
        ZoneInfo(name)
    except (ZoneInfoNotFoundError, ValueError):
        raise RoutineError(f"알 수 없는 타임존이에요: {name}") from None
    return name


def _parse_cron_field(token: str, lo: int, hi: int, *, is_dow: bool = False) -> tuple[frozenset[int], bool]:
    """Parse one 5-field cron token supporting `*`, `*/n`, `a`, `a-b`, `a-b/n`, and comma lists."""
    if not token:
        raise RoutineError("빈 cron 필드가 있어요")
    is_wildcard = token == "*"
    values: set[int] = set()
    for part in token.split(","):
        if not part:
            raise RoutineError(f"잘못된 cron 목록이에요: {token}")
        if "/" in part:
            pieces = part.split("/")
            if len(pieces) != 2 or not pieces[1].isdigit():
                raise RoutineError(f"잘못된 cron 간격 표현이에요: {part}")
            step = int(pieces[1])
            if step < 1:
                raise RoutineError(f"cron 간격은 1 이상이어야 해요: {part}")
            base = pieces[0]
        else:
            step = 1
            base = part

        if base == "*":
            r_lo, r_hi = lo, (6 if is_dow else hi)
        elif "-" in base:
            bounds = base.split("-")
            if len(bounds) != 2 or not (bounds[0].isdigit() and bounds[1].isdigit()):
                raise RoutineError(f"잘못된 cron 범위예요: {part}")
            r_lo, r_hi = int(bounds[0]), int(bounds[1])
            if r_lo < lo or r_hi > hi or r_lo > r_hi:
                raise RoutineError(f"cron 범위({lo}~{hi})를 벗어났어요: {part}")
        elif base.isdigit():
            val = int(base)
            if val < lo or val > hi:
                raise RoutineError(f"cron 값({lo}~{hi})을 벗어났어요: {part}")
            if step != 1 and "/" in part:
                norm_val = 0 if (is_dow and val == 7) else val
                r_lo, r_hi = norm_val, (6 if is_dow else hi)
            else:
                values.add(0 if (is_dow and val == 7) else val)
                continue
        else:
            raise RoutineError(f"지원하지 않는 cron 표현이에요: {part}")

        for v in range(r_lo, r_hi + 1, step):
            values.add(0 if (is_dow and v == 7) else v)

    if not values:
        raise RoutineError(f"빈 cron 값 집합이에요: {token}")
    return frozenset(values), is_wildcard


def _parse_cron(expr: str) -> tuple[frozenset[int], frozenset[int], frozenset[int], frozenset[int], frozenset[int], bool, bool]:
    if not isinstance(expr, str):
        raise RoutineError("cron.expr는 문자열이어야 해요")
    fields = expr.strip().split()
    if len(fields) != 5:
        raise RoutineError("cron 표현식은 5개 필드(분 시 일 월 요일)여야 해요")
    minutes, _ = _parse_cron_field(fields[0], 0, 59)
    hours, _ = _parse_cron_field(fields[1], 0, 23)
    doms, dom_wild = _parse_cron_field(fields[2], 1, 31)
    months, _ = _parse_cron_field(fields[3], 1, 12)
    dows, dow_wild = _parse_cron_field(fields[4], 0, 7, is_dow=True)
    if not dom_wild and dow_wild:
        # Reject impossible month/day combinations such as Feb 30 or Apr 31.
        valid = any(d <= calendar.monthrange(2024, m)[1] for m in months for d in doms)
        if not valid:
            raise RoutineError(f"존재하지 않는 월/일 조합이에요: {expr.strip()}")
    return minutes, hours, doms, months, dows, dom_wild, dow_wild


def _decode_spec(spec: dict | str) -> dict:
    if isinstance(spec, str):
        try:
            spec = json.loads(spec)
        except ValueError as e:
            raise RoutineError(f"schedule_spec JSON이 올바르지 않아요: {e}") from None
    if not isinstance(spec, dict):
        raise RoutineError("schedule_spec은 JSON 객체여야 해요")
    return spec


def validate_schedule(kind: str, spec: dict | str) -> tuple[str, dict]:
    """Validate schedule kind/spec.

    Weekly and cron days of week use 0=Sunday, 1=Monday, ..., 6=Saturday
    (cron also accepts 7 as Sunday and normalizes it to 0).
    """
    if kind not in SCHEDULE_KINDS:
        raise RoutineError(f"schedule_kind는 {', '.join(SCHEDULE_KINDS)} 중 하나여야 해요")
    raw = _decode_spec(spec)
    if kind == "interval":
        if set(raw) != {"every_min"} or not _is_int(raw.get("every_min"), 1, MAX_INTERVAL_MIN):
            raise RoutineError(f"interval 스케줄은 {{every_min: 1~{MAX_INTERVAL_MIN}}} 형식이어야 해요")
        return kind, {"every_min": raw["every_min"]}
    if kind == "daily":
        if set(raw) != {"hour", "minute"} or not _is_int(raw.get("hour"), 0, 23) or not _is_int(raw.get("minute"), 0, 59):
            raise RoutineError("daily 스케줄은 {hour: 0~23, minute: 0~59} 형식이어야 해요")
        return kind, {"hour": raw["hour"], "minute": raw["minute"]}
    if kind == "weekly":
        days = raw.get("days")
        if (set(raw) != {"days", "hour", "minute"} or not isinstance(days, list) or not days
                or not all(_is_int(d, 0, 6) for d in days)
                or not _is_int(raw.get("hour"), 0, 23) or not _is_int(raw.get("minute"), 0, 59)):
            raise RoutineError("weekly 스케줄은 {days: [0~6...], hour: 0~23, minute: 0~59} 형식이어야 해요 (0=일..6=토)")
        return kind, {"days": sorted(set(days)), "hour": raw["hour"], "minute": raw["minute"]}
    if set(raw) != {"expr"}:
        raise RoutineError("cron 스케줄은 {expr: '<5-field>'} 형식이어야 해요")
    _parse_cron(raw["expr"])
    return kind, {"expr": " ".join(raw["expr"].strip().split())}


def _resolve_local(year: int, month: int, day: int, hour: int, minute: int, tz: ZoneInfo) -> list[datetime]:
    """Resolve local wall clock time to sorted UTC datetimes, skipping nonexistent DST gaps."""
    out: list[datetime] = []
    for fold in (0, 1):
        dt = datetime(year, month, day, hour, minute, tzinfo=tz, fold=fold)
        utc_dt = dt.astimezone(timezone.utc)
        rt = utc_dt.astimezone(tz)
        if (rt.year, rt.month, rt.day, rt.hour, rt.minute) == (year, month, day, hour, minute):
            if not out or utc_dt != out[-1]:
                out.append(utc_dt)
    return sorted(out)


def _sunday_dow(d: date) -> int:
    # Python date.weekday(): Mon=0..Sun=6 -> 0=Sun, 1=Mon..6=Sat
    return (d.weekday() + 1) % 7


def compute_next_run(kind: str, spec: dict | str, tz_name: str = DEFAULT_TIMEZONE,
                     after: datetime | str | None = None) -> str:
    """Compute the next UTC ISO-8601 run timestamp strictly after `after`."""
    kind, clean_spec = validate_schedule(kind, spec)
    tz = ZoneInfo(validate_timezone(tz_name))
    after_dt = _parse_iso(after) if after is not None else datetime.now(timezone.utc)

    if kind == "interval":
        nxt = (after_dt + timedelta(minutes=clean_spec["every_min"])).replace(microsecond=0)
        return _iso(nxt)

    local_after = after_dt.astimezone(tz)
    base_date = local_after.date()

    if kind == "daily":
        hour, minute = clean_spec["hour"], clean_spec["minute"]
        for offset in range(0, 3):
            d = base_date + timedelta(days=offset)
            for cand in _resolve_local(d.year, d.month, d.day, hour, minute, tz):
                if cand > after_dt:
                    return _iso(cand)
        raise RoutineError("다음 실행 시각을 계산할 수 없어요")

    if kind == "weekly":
        days = set(clean_spec["days"])
        hour, minute = clean_spec["hour"], clean_spec["minute"]
        for offset in range(0, 9):
            d = base_date + timedelta(days=offset)
            if _sunday_dow(d) not in days:
                continue
            for cand in _resolve_local(d.year, d.month, d.day, hour, minute, tz):
                if cand > after_dt:
                    return _iso(cand)
        raise RoutineError("다음 실행 시각을 계산할 수 없어요")

    minutes, hours, doms, months, dows, dom_wild, dow_wild = _parse_cron(clean_spec["expr"])
    sorted_months = sorted(months)
    sorted_hours = sorted(hours)
    sorted_minutes = sorted(minutes)

    def day_matches(d: date) -> bool:
        if dom_wild and dow_wild:
            return True
        if dom_wild:
            return _sunday_dow(d) in dows
        if dow_wild:
            return d.day in doms
        return (d.day in doms) or (_sunday_dow(d) in dows)

    start_year = local_after.year
    for year in range(start_year, start_year + 9):
        for month in sorted_months:
            if year == start_year and month < local_after.month:
                continue
            last_day = calendar.monthrange(year, month)[1]
            start_day = local_after.day if (year == start_year and month == local_after.month) else 1
            for day in range(start_day, last_day + 1):
                d = date(year, month, day)
                if not day_matches(d):
                    continue
                for hour in sorted_hours:
                    for minute in sorted_minutes:
                        for cand in _resolve_local(year, month, day, hour, minute, tz):
                            if cand > after_dt:
                                return _iso(cand)
    raise RoutineError("cron 표현식에서 다음 실행 시각을 찾지 못했어요 (8년 이내 없음)")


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
    st = core.settings()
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


def _repo_path(con, pm: dict, repo_name: str) -> str | None:
    entry = (pm.get("repos") or {}).get(repo_name)
    raw = entry.get("path") if entry else None
    if not raw:
        row = con.execute("SELECT path FROM repos WHERE name=?", (repo_name,)).fetchone()
        raw = row["path"] if row else None
    return os.path.expanduser(raw) if raw else None


def _resolve_execution_context(con, routine: dict) -> tuple[str, list[str], str | None, str]:
    """Resolve (cwd, add_dirs, repo_name, context_markdown) for a routine run."""
    pm = core.project_map()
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
            default_repo = core.default_repo(proj)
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

    work_dir = DATA / "routine-work"
    work_dir.mkdir(parents=True, exist_ok=True)
    ctx_lines = [f"- Working directory: `{work_dir}` (neutral workspace, no repo checkout attached)"]
    if project_id:
        ctx_lines.append(f"- Project ID: `{project_id}`")
    return str(work_dir), [], None, "\n".join(ctx_lines)


def _render_prompt(routine: dict, trigger: str, run_at: str, context_info: str) -> str:
    template = (ROOT / "prompts" / "routine_run.md").read_text(encoding="utf-8")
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
            "UPDATE routines SET last_run_at=?, next_run_at=?, last_status='running', updated_at=? WHERE id=?",
            (now_iso, next_run_at, now_iso, routine_id),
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
                    "UPDATE routines SET last_status='failed', updated_at=? WHERE id=?",
                    (now_iso, routine_id),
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
                    "UPDATE routines SET last_status=?, updated_at=? WHERE id=?",
                    (status, now_iso, row["routine_id"]),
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
            now_iso = _iso(now_dt)
            try:
                nxt = compute_next_run(row["schedule_kind"], json.loads(row["schedule_spec"]),
                                       row["timezone"], after=now_dt)
            except Exception:  # noqa: BLE001
                nxt = None
            with _write(con):
                con.execute("UPDATE routines SET next_run_at=?, last_status='failed', updated_at=? WHERE id=?",
                            (nxt, now_iso, row["id"]))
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
        con.execute("UPDATE routines SET last_status='stopped', updated_at=? WHERE id=?",
                    (now_iso, row["routine_id"]))
    return get_run(con, run_id)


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
