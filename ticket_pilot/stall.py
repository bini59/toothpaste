"""Stall detection rules and persisted stall state for active ticket runs."""
from __future__ import annotations

import json
import re
import sqlite3
from collections import Counter
from collections.abc import Callable, Mapping
from dataclasses import dataclass
from typing import Any, Literal, cast

from .storage.records import now

StallKind = Literal["idle", "long_tool", "repeat_cmd", "repeat_error"]

DEFAULT_STALL_CFG: dict[str, Any] = {
    "enabled": True,
    "idle_min": 10,
    "tool_min": 8,
    "repeat_count": 4,
}
STATE_KEY_PREFIX = "stall_state:"
RECENT_FAILED_WINDOW = 20

_HEX_ADDR_RE = re.compile(r"\b0x[0-9a-fA-F]+\b")
_UUID_RE = re.compile(r"\b[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}\b")
_ISO_TS_RE = re.compile(r"\b\d{4}-\d{2}-\d{2}[T ]\d{2}:\d{2}:\d{2}(?:\.\d+)?Z?\b")
_DURATION_RE = re.compile(r"\b\d+(?:\.\d+)?\s*(?:ms|s|sec|secs|m|min|mins)\b", re.IGNORECASE)
_LINE_COL_RE = re.compile(r":\d+(?::\d+)?\b")
_WHITESPACE_RE = re.compile(r"\s+")
_PID_RE = re.compile(r"\bpid\s*[:=]?\s*\d+\b", re.IGNORECASE)


@dataclass(frozen=True)
class StallSignal:
    kind: StallKind
    reason: str
    detail: str


def _as_float(value: object) -> float | None:
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        return None
    return float(value)


def _as_nonneg_int(value: object, default: int) -> int:
    if isinstance(value, bool) or not isinstance(value, int) or value < 0:
        return default
    return value


def _effective_cfg(cfg: Mapping[str, Any] | None) -> tuple[bool, int, int, int]:
    if not cfg:
        return (
            bool(DEFAULT_STALL_CFG["enabled"]),
            int(DEFAULT_STALL_CFG["idle_min"]),
            int(DEFAULT_STALL_CFG["tool_min"]),
            int(DEFAULT_STALL_CFG["repeat_count"]),
        )
    enabled_raw = cfg.get("enabled", DEFAULT_STALL_CFG["enabled"])
    enabled = bool(enabled_raw) if isinstance(enabled_raw, bool) else bool(DEFAULT_STALL_CFG["enabled"])
    idle_min = _as_nonneg_int(cfg.get("idle_min"), int(DEFAULT_STALL_CFG["idle_min"]))
    tool_min = _as_nonneg_int(cfg.get("tool_min"), int(DEFAULT_STALL_CFG["tool_min"]))
    repeat_count = _as_nonneg_int(cfg.get("repeat_count"), int(DEFAULT_STALL_CFG["repeat_count"]))
    return enabled, idle_min, tool_min, repeat_count


def _compact_detail(text: str, limit: int = 120) -> str:
    single = _WHITESPACE_RE.sub(" ", text).strip()
    if len(single) <= limit:
        return single
    return single[: max(0, limit - 1)].rstrip() + "…"


def normalize_summary(summary: object) -> str:
    """Normalize a tool call summary for repeat detection."""
    if not isinstance(summary, str):
        return ""
    return _WHITESPACE_RE.sub(" ", summary).strip().rstrip("…").strip().lower()


def normalize_error(error: object, name: str = "", summary: object = "") -> str:
    """Normalize a failed tool error pattern (falling back to name + summary)."""
    raw = error.strip() if isinstance(error, str) else ""
    if not raw:
        norm_sum = normalize_summary(summary)
        return f"{name.strip().lower()}:{norm_sum}" if norm_sum else name.strip().lower()
    text = _ISO_TS_RE.sub("<ts>", raw)
    text = _UUID_RE.sub("<uuid>", text)
    text = _HEX_ADDR_RE.sub("<hex>", text)
    text = _PID_RE.sub("pid=<n>", text)
    text = _DURATION_RE.sub("<dur>", text)
    text = _LINE_COL_RE.sub(":<n>", text)
    text = _WHITESPACE_RE.sub(" ", text).strip().lower()
    return text[:160]


def _tool_entries(snapshot: Mapping[str, Any]) -> list[Mapping[str, Any]]:
    raw = snapshot.get("tools")
    if not isinstance(raw, list):
        return []
    out: list[Mapping[str, Any]] = []
    for item in cast(list[object], raw):
        if isinstance(item, Mapping):
            out.append(cast(Mapping[str, Any], item))
    return out


def evaluate_stall(
    snapshot: Mapping[str, Any],
    *,
    now_ts: float,
    cfg: Mapping[str, Any] | None = None,
) -> StallSignal | None:
    """Evaluate the 4 stall rules against a run activity snapshot.

    Returns the highest-priority triggered StallSignal, or None if disabled or healthy.
    """
    enabled, idle_min, tool_min, repeat_count = _effective_cfg(cfg)
    if not enabled:
        return None

    tools = _tool_entries(snapshot)

    # 1. long_tool: more specific than idle when a single tool is still running.
    if tool_min > 0:
        threshold_s = tool_min * 60
        longest: tuple[float, Mapping[str, Any]] | None = None
        for tool in tools:
            if tool.get("status") != "running":
                continue
            started_at = _as_float(tool.get("started_at"))
            if started_at is None:
                continue
            elapsed_s = now_ts - started_at
            if elapsed_s >= threshold_s and (longest is None or elapsed_s > longest[0]):
                longest = (elapsed_s, tool)
        if longest is not None:
            elapsed_s, tool = longest
            elapsed_min = max(tool_min, int(elapsed_s // 60))
            name = str(tool.get("name") or "tool")
            summary = str(tool.get("summary") or "").strip()
            detail = f"{name}: {summary}" if summary else name
            return StallSignal(
                kind="long_tool",
                reason=f"단일 도구 {elapsed_min}분 실행 중",
                detail=_compact_detail(detail),
            )

    # 2. idle: no observed activity for at least idle_min minutes.
    if idle_min > 0:
        last_event_at = _as_float(snapshot.get("last_event_at"))
        if last_event_at is None:
            last_event_at = _as_float(snapshot.get("started_at"))
        if last_event_at is not None:
            idle_s = now_ts - last_event_at
            if idle_s >= idle_min * 60:
                idle_elapsed_min = max(idle_min, int(idle_s // 60))
                return StallSignal(
                    kind="idle",
                    reason=f"{idle_elapsed_min}분 무활동",
                    detail=f"최근 {idle_elapsed_min}분 동안 새 에이전트 활동이 없어요",
                )

    # 3. repeat_error: same normalized error pattern repeated within the recent tool window.
    if repeat_count > 0 and tools:
        recent_window = tools[-RECENT_FAILED_WINDOW:]
        recent_cutoff = max(0, len(recent_window) - max(2, repeat_count))
        counts: Counter[str] = Counter()
        sample_detail: dict[str, str] = {}
        last_idx: dict[str, int] = {}
        for idx, tool in enumerate(recent_window):
            if tool.get("status") != "failed":
                continue
            name = str(tool.get("name") or "tool").strip()
            summary = str(tool.get("summary") or "")
            raw_err = str(tool.get("error") or "").strip()
            if not raw_err and not normalize_summary(summary):
                continue
            key = normalize_error(raw_err, name=name, summary=summary)
            if not key:
                continue
            counts[key] += 1
            last_idx[key] = idx
            display = f"{name}: {raw_err}" if raw_err else f"{name}: {summary}"
            sample_detail[key] = _compact_detail(display)
        repeated = [
            (cnt, last_idx[k], k)
            for k, cnt in counts.items()
            if cnt >= repeat_count and last_idx[k] >= recent_cutoff
        ]
        if repeated:
            repeated.sort(reverse=True)
            cnt, _, top_key = repeated[0]
            return StallSignal(
                kind="repeat_error",
                reason=f"동일 오류 {cnt}회 반복",
                detail=sample_detail[top_key],
            )

    # 4. repeat_cmd: same (name, non-empty normalized_summary) repeated consecutively at the tail.
    if repeat_count > 0 and len(tools) >= repeat_count:
        tail = tools[-1]
        tail_name = str(tail.get("name") or "tool").strip()
        tail_summary = normalize_summary(tail.get("summary"))
        if tail_summary:
            tail_norm = (tail_name.lower(), tail_summary)
            streak = 1
            for tool in reversed(tools[:-1]):
                cur_name = str(tool.get("name") or "tool").strip()
                cur_norm = (cur_name.lower(), normalize_summary(tool.get("summary")))
                if cur_norm == tail_norm:
                    streak += 1
                else:
                    break
            if streak >= repeat_count:
                summary = str(tail.get("summary") or "").strip()
                detail = f"{tail_name}: {summary}"
                return StallSignal(
                    kind="repeat_cmd",
                    reason=f"동일 명령 {streak}회 반복",
                    detail=_compact_detail(detail),
                )

    return None


def state_key(run_id: int) -> str:
    return f"{STATE_KEY_PREFIX}{run_id}"


def get_state(con: sqlite3.Connection, run_id: int) -> dict[str, Any] | None:
    row = con.execute("SELECT v FROM meta WHERE k=?", (state_key(run_id),)).fetchone()
    if row is None:
        return None
    try:
        raw: object = json.loads(row["v"])
    except (TypeError, ValueError):
        return None
    return cast(dict[str, Any], raw) if isinstance(raw, dict) else None


def clear_state(con: sqlite3.Connection, run_id: int) -> None:
    con.execute("DELETE FROM meta WHERE k=?", (state_key(run_id),))


def load_all_states(con: sqlite3.Connection) -> dict[int, dict[str, Any]]:
    out: dict[int, dict[str, Any]] = {}
    rows = con.execute(
        "SELECT k, v FROM meta WHERE k LIKE ?",
        (f"{STATE_KEY_PREFIX}%",),
    ).fetchall()
    for row in rows:
        k = str(row["k"])
        rid_str = k.removeprefix(STATE_KEY_PREFIX)
        if not rid_str.isdigit():
            continue
        try:
            val: object = json.loads(row["v"])
        except (TypeError, ValueError):
            continue
        if isinstance(val, dict):
            out[int(rid_str)] = cast(dict[str, Any], val)
    return out


def check_and_record(
    con: sqlite3.Connection,
    *,
    run_id: int,
    terminal: str,
    snapshot: Mapping[str, Any],
    now_ts: float,
    cfg: Mapping[str, Any] | None,
    on_new_stall: Callable[[StallSignal, dict[str, Any]], None] | None = None,
) -> tuple[dict[str, Any] | None, bool]:
    """Evaluate stall for an active run, persist/clear meta state, and fire callback once per (terminal, kind).

    Returns `(state_dict_or_none, newly_alerted)`.
    """
    signal = evaluate_stall(snapshot, now_ts=now_ts, cfg=cfg)
    if signal is None:
        clear_state(con, run_id)
        return None, False
    prev = get_state(con, run_id)
    if prev is not None and prev.get("terminal") == terminal and prev.get("kind") == signal.kind:
        return prev, False
    state: dict[str, Any] = {
        "kind": signal.kind,
        "reason": signal.reason,
        "detail": signal.detail,
        "detected_at": now(),
        "terminal": terminal,
    }
    con.execute(
        "INSERT INTO meta(k,v) VALUES(?,?) ON CONFLICT(k) DO UPDATE SET v=excluded.v",
        (state_key(run_id), json.dumps(state)),
    )
    if on_new_stall is not None:
        on_new_stall(signal, state)
    return state, True
