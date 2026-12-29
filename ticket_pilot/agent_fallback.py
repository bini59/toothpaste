"""Cross-provider agent fallback on rate-limit / quota exhaustion (TOOTHPASTE-491)."""
from __future__ import annotations

import json
import os
import random
import re
import sqlite3
import threading
import time
from collections.abc import Callable, Mapping
from dataclasses import dataclass
from datetime import datetime, timedelta, timezone
from pathlib import Path
from typing import Any, cast

from . import accounts, agent_env
from .config_runtime import agent_fallback_config, settings
from .config_schema import AGENTS
from .effects import active_clock
from .storage.records import event, meta_get, meta_set  # pyright: ignore[reportUnknownVariableType]

COOLDOWN_META_KEY = "agent_fallback_cooldowns"
_HANDLE_RE = re.compile(r"^(\d+) (/.+\.log)$")
_AVAILABILITY_TTL_S = 30.0
_availability_lock = threading.Lock()
_availability_at: float = 0.0
_availability_providers: set[str] = set()

_RATE_LIMIT_PATTERNS: tuple[tuple[str, re.Pattern[str]], ...] = (
    ("rate_limit", re.compile(r"\brate[\s_-]?limit(?:ed|s|ing)?\b", re.IGNORECASE)),
    ("usage_limit", re.compile(r"\busage[\s_-]?limit\b", re.IGNORECASE)),
    ("quota_exceeded", re.compile(r"\bquota[\s_-]?exceeded\b", re.IGNORECASE)),
    ("exceeded_limit", re.compile(r"\bexceeded\b.{0,40}\b(?:quota|rate[\s_-]?limit|usage[\s_-]?limit)\b", re.IGNORECASE)),
    ("hit_your_limit", re.compile(r"\bhit your (?:usage |rate )?limit\b", re.IGNORECASE)),
    ("too_many_requests", re.compile(r"\btoo many requests\b", re.IGNORECASE)),
    ("http_429", re.compile(r"(?:http(?: status)?|status|error|code)[\s:=]+429\b|\b429\s+too many requests\b", re.IGNORECASE)),
    ("resource_exhausted", re.compile(r"\bresource_exhausted\b", re.IGNORECASE)),
    ("limit_reached", re.compile(r"\b(?:usage|rate|quota)[\s_-]?limit[\s_-]?reached\b", re.IGNORECASE)),
    ("out_of_quota", re.compile(r"\bout of (?:usage|credits|quota)\b", re.IGNORECASE)),
)

_ISO_TS_RE = re.compile(r"\b(20\d{2}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d+)?(?:Z|[+-]\d{2}:\d{2}))\b")
_UNIX_RESET_RE = re.compile(r'"(?:resetsAt|resets_at|resetAt|reset_at)"\s*:\s*(\d{10,13})\b')
_REL_RETRY_RE = re.compile(
    r"\b(?:retry|try again|resets?)\s+(?:after|in)\s+(\d+)\s*(seconds?|secs?|s|minutes?|mins?|m|hours?|hrs?|h)\b",
    re.IGNORECASE,
)


@dataclass(frozen=True)
class FallbackDecision:
    provider: str | None
    switched: bool
    reason: str | None
    exhausted: bool
    earliest_reset: str | None


@dataclass(frozen=True)
class AgentSelection:
    agent: dict[str, Any] | None
    tool: str | None
    from_pool: bool
    switched: bool
    switched_from: str | None
    reason: str | None
    exhausted: bool
    earliest_reset: str | None


def parse_pinned_agent(raw: object) -> dict[str, Any] | None:
    """Parse a persisted runs.agent_json string into canonical {tool, model, effort, ultracode}, or None."""
    if not isinstance(raw, str) or not raw.strip():
        return None
    try:
        parsed: Any = json.loads(raw)
    except ValueError:
        return None
    if not isinstance(parsed, Mapping):
        return None
    norm = agent_env.normalize_pool_item(cast(Mapping[str, Any], parsed))
    if norm["tool"] not in AGENTS:
        return None
    return norm


def is_manual_pinned_agent(raw: object) -> bool:
    """Return True when runs.agent_json was explicitly set by a manual agent switch."""
    if not isinstance(raw, str) or not raw.strip():
        return False
    try:
        parsed: Any = json.loads(raw)
    except ValueError:
        return False
    return isinstance(parsed, Mapping) and bool(cast(Mapping[str, Any], parsed).get("manual"))


def _now_utc(now_dt: datetime | None = None) -> datetime:
    if now_dt is not None:
        return now_dt.astimezone(timezone.utc) if now_dt.tzinfo else now_dt.replace(tzinfo=timezone.utc)
    return active_clock().now_utc()


def _parse_iso(val: object) -> datetime | None:
    if not isinstance(val, str) or not val.strip():
        return None
    raw = val.strip()
    if raw.endswith("Z"):
        raw = raw[:-1] + "+00:00"
    try:
        dt = datetime.fromisoformat(raw)
    except ValueError:
        return None
    return dt.astimezone(timezone.utc) if dt.tzinfo else dt.replace(tzinfo=timezone.utc)


def _fmt_iso(dt: datetime) -> str:
    return dt.astimezone(timezone.utc).isoformat(timespec="seconds")


def is_enabled() -> bool:
    """Return True when global.agent_fallback.enabled is turned on."""
    return bool(agent_fallback_config()["enabled"])


def clear_availability_cache() -> None:
    global _availability_at, _availability_providers
    with _availability_lock:
        _availability_at = 0.0
        _availability_providers = set()


def available_providers(*, refresh: bool = False) -> set[str]:
    """Return providers currently installed and logged in according to accounts.detect."""
    global _availability_at, _availability_providers
    now_mono = time.monotonic()
    with _availability_lock:
        if not refresh and _availability_at > 0.0 and now_mono - _availability_at < _AVAILABILITY_TTL_S:
            return set(_availability_providers)
    detected = cast(dict[str, Any], accounts.detect(versions=False))  # pyright: ignore[reportUnknownMemberType]
    tools = cast(dict[str, Any], detected.get("tools") or {})
    ready: set[str] = set()
    for tool in AGENTS:
        info = tools.get(tool)
        if isinstance(info, dict):
            info_d = cast(dict[str, Any], info)
            if bool(info_d.get("installed")) and bool(info_d.get("logged_in")):
                ready.add(str(tool))
    with _availability_lock:
        _availability_at = time.monotonic()
        _availability_providers = set(ready)
    return ready


def get_cooldowns(
    con: sqlite3.Connection,
    *,
    now_dt: datetime | None = None,
    prune: bool = False,
) -> dict[str, dict[str, str]]:
    """Return active provider cooldowns; expired entries are filtered out (and pruned when requested)."""
    current = _now_utc(now_dt)
    raw: Any = meta_get(con, COOLDOWN_META_KEY)  # pyright: ignore[reportUnknownMemberType]
    if not isinstance(raw, dict):
        return {}
    raw_d = cast(dict[str, Any], raw)
    active: dict[str, dict[str, str]] = {}
    changed = False
    for provider, entry in raw_d.items():
        if provider not in AGENTS or not isinstance(entry, dict):
            changed = True
            continue
        entry_d = cast(dict[str, Any], entry)
        until_dt = _parse_iso(entry_d.get("until"))
        if until_dt is None or until_dt <= current:
            changed = True
            continue
        active[provider] = {
            "provider": provider,
            "until": _fmt_iso(until_dt),
            "reason": str(entry_d.get("reason") or "rate_limit"),
            "updated_at": str(entry_d.get("updated_at") or _fmt_iso(current)),
        }
    if prune and changed:
        meta_set(con, COOLDOWN_META_KEY, active)  # pyright: ignore[reportUnknownMemberType]
    return active


def set_cooldown(
    con: sqlite3.Connection,
    provider: str,
    *,
    until: datetime | str | None = None,
    reason: str = "rate_limit",
    cooldown_minutes: int | None = None,
    now_dt: datetime | None = None,
) -> dict[str, str]:
    """Register or update a provider cooldown until resets_at or now + cooldown_minutes."""
    if provider not in AGENTS:
        raise ValueError(f"unknown provider: {provider}")
    current = _now_utc(now_dt)
    until_dt: datetime | None
    if isinstance(until, datetime):
        until_dt = _now_utc(until)
    elif isinstance(until, str):
        until_dt = _parse_iso(until)
    else:
        until_dt = None
    if until_dt is None or until_dt <= current:
        mins = cooldown_minutes if cooldown_minutes is not None else int(agent_fallback_config()["cooldown_minutes"])
        until_dt = current + timedelta(minutes=max(1, mins))
    active = get_cooldowns(con, now_dt=current, prune=False)
    rec = {
        "provider": provider,
        "until": _fmt_iso(until_dt),
        "reason": reason,
        "updated_at": _fmt_iso(current),
    }
    active[provider] = rec
    meta_set(con, COOLDOWN_META_KEY, active)  # pyright: ignore[reportUnknownMemberType]
    return rec


def clear_cooldown(con: sqlite3.Connection, provider: str | None = None) -> list[str]:
    """Clear one provider's cooldown (or all cooldowns when provider is None). Returns cleared provider names."""
    clear_availability_cache()
    raw: Any = meta_get(con, COOLDOWN_META_KEY)  # pyright: ignore[reportUnknownMemberType]
    if not isinstance(raw, dict):
        return []
    raw_d = dict(cast(dict[str, Any], raw))
    if provider is not None:
        if provider not in raw_d:
            return []
        raw_d.pop(provider, None)
        meta_set(con, COOLDOWN_META_KEY, raw_d)  # pyright: ignore[reportUnknownMemberType]
        return [provider]
    cleared = sorted(str(k) for k in raw_d)
    if cleared:
        meta_set(con, COOLDOWN_META_KEY, {})  # pyright: ignore[reportUnknownMemberType]
    return cleared


def _check_window_dict(
    data: dict[str, Any],
    threshold: int,
    current: datetime,
) -> tuple[bool, str | None, str | None]:
    for win in ("five_hour", "seven_day"):
        w = data.get(win)
        if not isinstance(w, dict):
            continue
        w_d = cast(dict[str, Any], w)
        util = w_d.get("utilization")
        if not isinstance(util, (int, float)) or isinstance(util, bool):
            continue
        reset_dt = _parse_iso(w_d.get("resets_at"))
        if reset_dt is not None and reset_dt <= current:
            continue
        if float(util) >= float(threshold):
            return True, f"utilization_threshold:{win}={float(util):.1f}%", _fmt_iso(reset_dt) if reset_dt else None
    return False, None, None


def usage_exceeded(
    con: sqlite3.Connection,
    provider: str,
    threshold: int,
    *,
    now_dt: datetime | None = None,
) -> tuple[bool, str | None, str | None]:
    """Check cached meta.claude_usage / meta.codex_usage against utilization_threshold."""
    current = _now_utc(now_dt)
    if provider == "claude":
        raw: Any = meta_get(con, "claude_usage")  # pyright: ignore[reportUnknownMemberType]
        if not isinstance(raw, dict):
            return False, None, None
        return _check_window_dict(cast(dict[str, Any], raw), threshold, current)
    if provider == "codex":
        raw = meta_get(con, "codex_usage")  # pyright: ignore[reportUnknownMemberType]
        if not isinstance(raw, dict):
            return False, None, None
        raw_d = cast(dict[str, Any], raw)
        hit, reason, reset_iso = _check_window_dict(raw_d, threshold, current)
        if hit:
            return hit, reason, reset_iso
        buckets = raw_d.get("buckets")
        if not isinstance(buckets, list):
            return False, None, None
        bucket_list = [cast(dict[str, Any], b) for b in cast(list[Any], buckets) if isinstance(b, dict)]
        chosen = next((b for b in bucket_list if b.get("id") == "codex"), bucket_list[0] if bucket_list else None)
        if chosen is None:
            return False, None, None
        windows = chosen.get("windows")
        if not isinstance(windows, list):
            return False, None, None
        for win in cast(list[Any], windows):
            if not isinstance(win, dict):
                continue
            win_d = cast(dict[str, Any], win)
            rem = win_d.get("remainingPercent")
            if not isinstance(rem, (int, float)) or isinstance(rem, bool):
                continue
            reset_ts = win_d.get("resetAt")
            reset_dt: datetime | None = None
            if isinstance(reset_ts, (int, float)) and not isinstance(reset_ts, bool) and reset_ts > 0:
                reset_dt = datetime.fromtimestamp(float(reset_ts), timezone.utc)
                if reset_dt <= current:
                    continue
            util = max(0.0, min(100.0, 100.0 - float(rem)))
            if util >= float(threshold):
                name = str(win_d.get("window") or "")
                label = "five_hour" if name == "primary" else "seven_day" if name == "secondary" else (name or "window")
                return True, f"utilization_threshold:{label}={util:.1f}%", _fmt_iso(reset_dt) if reset_dt else None
    return False, None, None


def select_provider(
    con: sqlite3.Connection,
    primary: str,
    *,
    exclude: set[str] | None = None,
    force_switch: bool = False,
    reason: str | None = None,
    availability_fn: Callable[[], set[str]] | None = None,
    now_dt: datetime | None = None,
) -> FallbackDecision:
    """Choose the provider to run (primary if healthy, else next available provider in order)."""
    cfg = agent_fallback_config()
    if not cfg["enabled"]:
        return FallbackDecision(provider=primary, switched=False, reason=None, exhausted=False, earliest_reset=None)

    current = _now_utc(now_dt)
    cooldowns = get_cooldowns(con, now_dt=current, prune=True)
    threshold = int(cfg["utilization_threshold"])
    excluded = set(exclude or ())
    reset_candidates: list[datetime] = []

    def _add_reset(iso_val: str | None) -> None:
        dt = _parse_iso(iso_val)
        if dt is not None and dt > current:
            reset_candidates.append(dt)

    switch_reason: str | None = None
    if force_switch or primary in excluded:
        switch_reason = reason or "rate_limit"
        if primary in cooldowns:
            _add_reset(cooldowns[primary]["until"])
    elif primary in cooldowns:
        switch_reason = f"cooldown:{cooldowns[primary]['reason']}"
        _add_reset(cooldowns[primary]["until"])
    else:
        exceeded, u_reason, u_reset = usage_exceeded(con, primary, threshold, now_dt=current)
        if exceeded:
            switch_reason = u_reason or "utilization_threshold"
            _add_reset(u_reset)
        else:
            return FallbackDecision(provider=primary, switched=False, reason=None, exhausted=False, earliest_reset=None)

    avail_fn = available_providers if availability_fn is None else availability_fn
    available = avail_fn()
    order = cast(list[str], cfg["order"])
    for cand in order:
        if cand == primary or cand in excluded:
            if cand in cooldowns:
                _add_reset(cooldowns[cand]["until"])
            continue
        if cand not in available:
            continue
        if cand in cooldowns:
            _add_reset(cooldowns[cand]["until"])
            continue
        c_exceeded, _, c_reset = usage_exceeded(con, cand, threshold, now_dt=current)
        if c_exceeded:
            _add_reset(c_reset)
            continue
        return FallbackDecision(provider=cand, switched=True, reason=switch_reason, exhausted=False, earliest_reset=None)

    for prov in excluded:
        if prov in cooldowns:
            _add_reset(cooldowns[prov]["until"])
    earliest = _fmt_iso(min(reset_candidates)) if reset_candidates else None
    return FallbackDecision(provider=None, switched=False, reason=switch_reason, exhausted=True, earliest_reset=earliest)


def select_agent(
    con: sqlite3.Connection,
    *,
    conf: Mapping[str, Any] | None = None,
    role: str = "work",
    pinned: Mapping[str, Any] | None = None,
    primary_tool: str | None = None,
    exclude: set[str] | None = None,
    force_switch: bool = False,
    reason: str | None = None,
    availability_fn: Callable[[], set[str]] | None = None,
    rng: random.Random | None = None,
    now_dt: datetime | None = None,
) -> AgentSelection:
    """Select an execution agent respecting override > pinned/pool > role > global and agent_fallback.

    When role is in pool mode with no explicit override (e.g. repo.<name>.agent):
    - If pinned is supplied and healthy, keep it without re-drawing.
    - Otherwise uniformly pick a healthy candidate (not in cooldown / utilization limit / exclude).
    - Only when every pool candidate provider is unavailable do we fall back to select_provider().
    """
    has_override = bool(conf and any(conf.values()))
    resolved_primary = (
        primary_tool
        if isinstance(primary_tool, str) and primary_tool in AGENTS
        else str(agent_env.resolve_with_sources(conf, role, settings())[0]["tool"])
    )
    pinned_norm: dict[str, Any] | None = None
    if not has_override and pinned is not None:
        cand_pin = agent_env.normalize_pool_item(pinned)
        if cand_pin["tool"] in AGENTS:
            pinned_norm = cand_pin
    candidates = [] if has_override else agent_env.pool_candidates(conf, role)

    if not pinned_norm and not candidates:
        fb = select_provider(
            con,
            resolved_primary,
            exclude=exclude,
            force_switch=force_switch,
            reason=reason,
            availability_fn=availability_fn,
            now_dt=now_dt,
        )
        if fb.exhausted:
            return AgentSelection(
                agent=None, tool=None, from_pool=False, switched=False,
                switched_from=resolved_primary, reason=fb.reason,
                exhausted=True, earliest_reset=fb.earliest_reset,
            )
        if fb.switched and fb.provider:
            return AgentSelection(
                agent={"tool": fb.provider}, tool=fb.provider, from_pool=False,
                switched=True, switched_from=resolved_primary, reason=fb.reason,
                exhausted=False, earliest_reset=None,
            )
        return AgentSelection(
            agent=dict(conf) if conf else None, tool=resolved_primary,
            from_pool=False, switched=False, switched_from=None,
            reason=None, exhausted=False, earliest_reset=None,
        )

    picker = random if rng is None else rng
    cfg = agent_fallback_config()
    if not cfg["enabled"]:
        if pinned_norm is not None:
            return AgentSelection(
                agent=pinned_norm, tool=str(pinned_norm["tool"]), from_pool=True,
                switched=False, switched_from=None, reason=None,
                exhausted=False, earliest_reset=None,
            )
        picked = dict(picker.choice(candidates))
        return AgentSelection(
            agent=picked, tool=str(picked["tool"]), from_pool=True,
            switched=False, switched_from=None, reason=None,
            exhausted=False, earliest_reset=None,
        )

    current = _now_utc(now_dt)
    cooldowns = get_cooldowns(con, now_dt=current, prune=True)
    threshold = int(cfg["utilization_threshold"])
    excluded = set(exclude or ())
    reset_candidates: list[datetime] = []
    avail_cache: set[str] | None = None
    unavail_cache: dict[tuple[str, bool, bool], str | None] = {}

    def _add_reset(iso_val: str | None) -> None:
        dt = _parse_iso(iso_val)
        if dt is not None and dt > current:
            reset_candidates.append(dt)

    def _available() -> set[str]:
        nonlocal avail_cache
        if avail_cache is None:
            avail_fn = available_providers if availability_fn is None else availability_fn
            avail_cache = avail_fn()
        return avail_cache

    def _unavailable(tool: str, *, block_primary: bool = False, check_avail: bool = False) -> str | None:
        cache_key = (tool, block_primary, check_avail)
        if cache_key in unavail_cache:
            return unavail_cache[cache_key]
        res: str | None = None
        if tool in excluded or (force_switch and block_primary):
            if tool in cooldowns:
                _add_reset(cooldowns[tool]["until"])
            res = reason or "rate_limit"
        elif check_avail and tool not in _available():
            res = "unavailable"
        elif tool in cooldowns:
            _add_reset(cooldowns[tool]["until"])
            res = f"cooldown:{cooldowns[tool]['reason']}"
        else:
            exceeded, u_reason, u_reset = usage_exceeded(con, tool, threshold, now_dt=current)
            if exceeded:
                _add_reset(u_reset)
                res = u_reason or "utilization_threshold"
        unavail_cache[cache_key] = res
        return res

    def _global_fallback(switch_from: str, skip_tools: set[str], switch_reason: str) -> AgentSelection:
        fb = select_provider(
            con,
            switch_from,
            exclude=skip_tools,
            force_switch=True,
            reason=switch_reason,
            availability_fn=availability_fn,
            now_dt=current,
        )
        if fb.switched and fb.provider:
            return AgentSelection(
                agent={"tool": fb.provider}, tool=fb.provider, from_pool=False,
                switched=True, switched_from=switch_from, reason=fb.reason or switch_reason,
                exhausted=False, earliest_reset=None,
            )
        _add_reset(fb.earliest_reset)
        earliest = _fmt_iso(min(reset_candidates)) if reset_candidates else None
        return AgentSelection(
            agent=None, tool=None, from_pool=False, switched=False,
            switched_from=switch_from, reason=fb.reason or switch_reason,
            exhausted=True, earliest_reset=earliest,
        )

    pool_tools = {str(c["tool"]) for c in candidates if c.get("tool") in AGENTS}

    if pinned_norm is not None:
        pinned_tool = str(pinned_norm["tool"])
        switch_base = resolved_primary if force_switch else pinned_tool
        p_unavail = _unavailable(pinned_tool, block_primary=(pinned_tool == switch_base))
        if p_unavail is None:
            switched_back = force_switch and pinned_tool != switch_base
            return AgentSelection(
                agent=pinned_norm, tool=pinned_tool, from_pool=True,
                switched=switched_back, switched_from=switch_base if switched_back else None,
                reason=reason if switched_back else None,
                exhausted=False, earliest_reset=None,
            )
        healthy_pool = [
            c for c in candidates
            if str(c["tool"]) != pinned_tool
            and _unavailable(str(c["tool"]), block_primary=(str(c["tool"]) == switch_base), check_avail=True) is None
        ]
        if healthy_pool:
            picked = dict(picker.choice(healthy_pool))
            return AgentSelection(
                agent=picked, tool=str(picked["tool"]), from_pool=True,
                switched=True, switched_from=switch_base, reason=p_unavail,
                exhausted=False, earliest_reset=None,
            )
        return _global_fallback(switch_base, excluded | pool_tools | {pinned_tool}, p_unavail)

    # Fresh pool draw (or reactive retry without a pinned run combo)
    switch_base = resolved_primary
    healthy: list[dict[str, Any]] = []
    first_reason: str | None = None
    for cand in candidates:
        cand_tool = str(cand["tool"])
        unavail = _unavailable(cand_tool, block_primary=(cand_tool == switch_base), check_avail=force_switch)
        if unavail is None:
            healthy.append(cand)
        elif first_reason is None:
            first_reason = unavail

    if healthy:
        picked = dict(picker.choice(healthy))
        if force_switch:
            return AgentSelection(
                agent=picked, tool=str(picked["tool"]), from_pool=True,
                switched=True, switched_from=switch_base, reason=reason or first_reason or "rate_limit",
                exhausted=False, earliest_reset=None,
            )
        return AgentSelection(
            agent=picked, tool=str(picked["tool"]), from_pool=True,
            switched=False, switched_from=None, reason=None,
            exhausted=False, earliest_reset=None,
        )

    fallback_from = (
        switch_base
        if force_switch or switch_base in pool_tools
        else next((str(c["tool"]) for c in candidates if c.get("tool") in AGENTS), switch_base)
    )
    return _global_fallback(fallback_from, excluded | pool_tools, first_reason or reason or "rate_limit")


def parse_reset_time(text: str, *, now_dt: datetime | None = None) -> datetime | None:
    """Extract a future resets_at timestamp from rate-limit error text when present."""
    current = _now_utc(now_dt)
    for m in _ISO_TS_RE.finditer(text):
        dt = _parse_iso(m.group(1))
        if dt is not None and dt > current:
            return dt
    for m in _UNIX_RESET_RE.finditer(text):
        raw_num = int(m.group(1))
        if raw_num > 10_000_000_000:
            raw_num = raw_num // 1000
        try:
            dt = datetime.fromtimestamp(raw_num, timezone.utc)
        except (OverflowError, OSError, ValueError):
            continue
        if dt > current:
            return dt
    if m := _REL_RETRY_RE.search(text):
        amount = int(m.group(1))
        unit = m.group(2).lower()
        if amount > 0:
            if unit.startswith("s"):
                return current + timedelta(seconds=amount)
            if unit.startswith("m"):
                return current + timedelta(minutes=amount)
            if unit.startswith("h"):
                return current + timedelta(hours=amount)
    return None


def detect_rate_limit_text(
    text: str,
    *,
    now_dt: datetime | None = None,
) -> tuple[bool, str | None, datetime | None]:
    """Detect rate-limit / quota-exhaustion patterns in error text and parse optional resets_at."""
    if not text:
        return False, None, None
    for code, pat in _RATE_LIMIT_PATTERNS:
        if pat.search(text):
            return True, code, parse_reset_time(text, now_dt=now_dt)
    return False, None, None


def _handle_log_path(handle: str | None) -> Path | None:
    m = _HANDLE_RE.match(handle or "")
    return Path(m.group(2)) if m else None


def _read_tail(path: Path, max_bytes: int = 16384) -> str:
    try:
        size = os.path.getsize(path)
        with path.open("rb") as fh:
            fh.seek(max(0, size - max_bytes))
            return fh.read().decode("utf-8", errors="replace")
    except OSError:
        return ""


def detect_rate_limit_handle(
    handle: str | None,
    *,
    now_dt: datetime | None = None,
) -> tuple[bool, str | None, datetime | None]:
    """Inspect a finished runner handle's stderr/log/final files for rate-limit errors."""
    log = _handle_log_path(handle)
    if log is None:
        return False, None, None
    chunks = [
        _read_tail(Path(f"{log}.err")),
        _read_tail(log),
        _read_tail(Path(f"{log}.last")),
    ]
    combined = "\n".join(c for c in chunks if c)
    return detect_rate_limit_text(combined, now_dt=now_dt)


def read_saved_prompt(handle: str | None) -> str | None:
    """Read the saved <log>.prompt.md written by runner.launch for reactive retry."""
    log = _handle_log_path(handle)
    if log is None:
        return None
    try:
        return log.with_suffix(".prompt.md").read_text(encoding="utf-8")
    except OSError:
        return None


def record_fallback_event(
    con: sqlite3.Connection,
    from_provider: str,
    to_provider: str,
    reason: str,
    *,
    scope: str,
    ticket_gid: str | None = None,
    run_id: int | None = None,
    extra: dict[str, Any] | None = None,
) -> None:
    """Record an agent_fallback event in the events table."""
    payload: dict[str, Any] = {
        "from": from_provider,
        "to": to_provider,
        "reason": reason,
        "scope": scope,
    }
    if extra:
        payload.update(extra)
    event(  # pyright: ignore[reportUnknownMemberType]
        con,
        "agent_fallback",
        f"{from_provider} -> {to_provider} ({reason})",
        ticket_gid,
        run_id=run_id,
        data=payload,
    )


def status(con: sqlite3.Connection, *, now_dt: datetime | None = None) -> dict[str, Any]:
    """Current fallback configuration and active provider cooldowns for /api/state and /api/config."""
    cfg = agent_fallback_config()
    return {
        "enabled": bool(cfg["enabled"]),
        "order": list(cast(list[str], cfg["order"])),
        "utilization_threshold": int(cfg["utilization_threshold"]),
        "cooldown_minutes": int(cfg["cooldown_minutes"]),
        "cooldowns": get_cooldowns(con, now_dt=now_dt, prune=False),
    }
