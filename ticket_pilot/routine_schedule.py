"""Routine schedule parsing, validation, timezone handling, and next-run calculation."""
from __future__ import annotations

import calendar
import json
from collections.abc import Callable
from datetime import date, datetime, timedelta, timezone
from zoneinfo import ZoneInfo, ZoneInfoNotFoundError

from .effects import active_clock

SCHEDULE_KINDS = ("interval", "daily", "weekly", "cron")
DEFAULT_TIMEZONE = "Asia/Seoul"
MAX_INTERVAL_MIN = 525_600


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
    dt = clock() if callable(clock) else (clock if clock is not None else active_clock().now_utc())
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
