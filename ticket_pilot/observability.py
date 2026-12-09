"""Structured correlation logging, event querying, and stage/tick latency metrics."""
from __future__ import annotations

from collections import defaultdict
from collections.abc import Generator
from contextlib import contextmanager
from datetime import datetime, timezone
import json
import os
from pathlib import Path
import sqlite3
from typing import Any, TextIO, cast

from .effects import active_clock
from .storage import records

MAX_TICK_LATENCY_HISTORY = 100


def _parse_ts(value: str | None) -> float | None:
    if not value:
        return None
    try:
        dt = datetime.fromisoformat(value.replace("Z", "+00:00"))
    except ValueError:
        return None
    if dt.tzinfo is None:
        dt = dt.replace(tzinfo=timezone.utc)
    return dt.timestamp()


def _percentile(ordered: list[float], q: float) -> float:
    pos = (len(ordered) - 1) * q
    low = int(pos)
    high = min(low + 1, len(ordered) - 1)
    return ordered[low] + (ordered[high] - ordered[low]) * (pos - low)


def _summary_stats(values: list[float], *, unit_suffix: str) -> dict[str, Any]:
    if not values:
        return {
            "count": 0,
            f"mean_{unit_suffix}": None,
            f"p50_{unit_suffix}": None,
            f"p75_{unit_suffix}": None,
            f"p95_{unit_suffix}": None,
            f"max_{unit_suffix}": None,
        }
    ordered = sorted(values)
    n = len(ordered)
    return {
        "count": n,
        f"mean_{unit_suffix}": round(sum(ordered) / n, 3),
        f"p50_{unit_suffix}": round(_percentile(ordered, 0.50), 3),
        f"p75_{unit_suffix}": round(_percentile(ordered, 0.75), 3),
        f"p95_{unit_suffix}": round(_percentile(ordered, 0.95), 3),
        f"max_{unit_suffix}": round(ordered[-1], 3),
    }


def log_structured(
    event_name: str,
    *,
    message: str = "",
    level: str = "info",
    tick_id: str | None = None,
    run_id: int | None = None,
    ticket_gid: str | None = None,
    duration_ms: float | None = None,
    data: dict[str, Any] | None = None,
    stream: TextIO | None = None,
) -> dict[str, Any]:
    """Build and optionally emit a JSON-lines structured observability record."""
    corr = records.current_correlation()
    payload: dict[str, Any] = {
        "ts": records.now(),
        "level": level,
        "event": event_name,
        "tick_id": tick_id if tick_id is not None else corr["tick_id"],
        "run_id": run_id if run_id is not None else corr["run_id"],
        "ticket_gid": ticket_gid if ticket_gid is not None else corr["ticket_gid"],
        "actor": records.current_actor(),
        "message": message,
    }
    if duration_ms is not None:
        payload["duration_ms"] = round(float(duration_ms), 2)
    if data is not None:
        payload["data"] = data
    line = json.dumps(payload, ensure_ascii=False, separators=(",", ":")) + "\n"
    if stream is not None:
        stream.write(line)
        stream.flush()
    else:
        log_path = os.environ.get("TP_STRUCTURED_LOG_PATH")
        if log_path:
            target = Path(log_path)
            target.parent.mkdir(parents=True, exist_ok=True)
            with target.open("a", encoding="utf-8") as fh:
                fh.write(line)
    return payload


@contextmanager
def measure_step(step: str, timings: dict[str, float]) -> Generator[None, None, None]:
    """Measure wall-clock milliseconds for a named tick or pipeline step."""
    t0 = active_clock().monotonic()
    try:
        yield
    finally:
        timings[step] = round((active_clock().monotonic() - t0) * 1000.0, 2)


def record_tick_latency(
    con: sqlite3.Connection,
    tick_id: str,
    steps_ms: dict[str, float],
    *,
    total_ms: float,
    wake_only: bool = False,
) -> None:
    """Persist per-step tick latency metrics into SQLite meta."""
    entry: dict[str, Any] = {
        "ts": records.now(),
        "tick_id": tick_id,
        "wake_only": wake_only,
        "total_ms": round(float(total_ms), 2),
        "steps_ms": {k: round(float(v), 2) for k, v in steps_ms.items()},
    }
    raw_history = records.meta_get(con, "tick_latency_history")  # pyright: ignore[reportUnknownMemberType]
    history = list(cast(list[dict[str, Any]], raw_history)) if isinstance(raw_history, list) else []
    history.append(entry)
    if len(history) > MAX_TICK_LATENCY_HISTORY:
        history = history[-MAX_TICK_LATENCY_HISTORY:]
    records.meta_set(con, "tick_latency_history", history)  # pyright: ignore[reportUnknownMemberType]
    records.meta_set(con, "last_tick_metrics", entry)  # pyright: ignore[reportUnknownMemberType]


def query_events(
    con: sqlite3.Connection,
    *,
    tick_id: str | None = None,
    run_id: int | None = None,
    ticket_gid: str | None = None,
    kind: str | None = None,
    limit: int = 100,
) -> list[dict[str, Any]]:
    """Query events filtered by correlation keys and parse structured data_json."""
    clauses: list[str] = []
    params: list[Any] = []
    if tick_id is not None:
        clauses.append("tick_id = ?")
        params.append(tick_id)
    if run_id is not None:
        clauses.append("run_id = ?")
        params.append(int(run_id))
    if ticket_gid is not None:
        clauses.append("ticket_gid = ?")
        params.append(ticket_gid)
    if kind is not None:
        clauses.append("kind = ?")
        params.append(kind)
    where = f"WHERE {' AND '.join(clauses)}" if clauses else ""
    params.append(max(1, int(limit)))
    rows = con.execute(
        f"SELECT id, ts, kind, ticket_gid, message, actor, tick_id, run_id, data_json "
        f"FROM events {where} ORDER BY id DESC LIMIT ?",
        params,
    ).fetchall()
    out: list[dict[str, Any]] = []
    for row in rows:
        item = dict(row)
        raw_data = item.get("data_json")
        if isinstance(raw_data, str) and raw_data:
            try:
                parsed = json.loads(raw_data)
                item["data"] = parsed if isinstance(parsed, dict) else {"value": parsed}
            except ValueError:
                item["data"] = None
        else:
            item["data"] = None
        out.append(item)
    return out


def _parse_stage_transition(message: str | None) -> tuple[str | None, str | None]:
    if not message or " -> " not in message:
        return None, None
    _, _, tail = message.partition(": ")
    src, sep, dst = (tail or message).partition(" -> ")
    if not sep:
        return None, None
    return src.strip() or None, dst.strip() or None


def stage_latency_report(
    con: sqlite3.Connection,
    *,
    since_ts: float | None = None,
    repo: str | None = None,
) -> dict[str, Any]:
    """Summarize per-stage dwell times (seconds) and recent tick step latencies (ms)."""
    rows = con.execute(
        "SELECT id, ts, ticket_gid, message, run_id, data_json FROM events WHERE kind='stage' ORDER BY id ASC"
    ).fetchall()
    prev_ts_by_ticket: dict[str, float] = {}
    durations_by_stage: dict[str, list[float]] = defaultdict(list)

    for row in rows:
        at = _parse_ts(row["ts"])
        gid = str(row["ticket_gid"] or "")
        prev_at = prev_ts_by_ticket.get(gid) if gid else None
        if gid and at is not None:
            prev_ts_by_ticket[gid] = at

        data: dict[str, Any] = {}
        raw_data = row["data_json"]
        if isinstance(raw_data, str) and raw_data:
            try:
                parsed = json.loads(raw_data)
                if isinstance(parsed, dict):
                    data = cast(dict[str, Any], parsed)
            except ValueError:
                pass

        if since_ts is not None and (at is None or at < since_ts):
            continue
        if repo is not None and data.get("repo") != repo:
            continue

        from_stage_raw = data.get("from_stage")
        from_stage = str(from_stage_raw) if isinstance(from_stage_raw, str) and from_stage_raw else None
        if from_stage is None:
            from_stage, _ = _parse_stage_transition(row["message"])
        if not from_stage:
            continue

        dur_raw = data.get("duration_s")
        dur_s: float | None = None
        if isinstance(dur_raw, (int, float)) and not isinstance(dur_raw, bool) and dur_raw >= 0:
            dur_s = float(dur_raw)
        elif at is not None and prev_at is not None and at >= prev_at:
            dur_s = at - prev_at

        if dur_s is not None:
            durations_by_stage[from_stage].append(dur_s)

    stages_summary = {
        stage: _summary_stats(vals, unit_suffix="s")
        for stage, vals in sorted(durations_by_stage.items())
    }

    raw_history = records.meta_get(con, "tick_latency_history")  # pyright: ignore[reportUnknownMemberType]
    history = list(cast(list[dict[str, Any]], raw_history)) if isinstance(raw_history, list) else []
    step_samples: dict[str, list[float]] = defaultdict(list)
    total_samples: list[float] = []
    for entry in history:
        total = entry.get("total_ms")
        if isinstance(total, (int, float)) and not isinstance(total, bool):
            total_samples.append(float(total))
        steps = entry.get("steps_ms")
        if isinstance(steps, dict):
            for step_name, val in cast(dict[str, Any], steps).items():
                if isinstance(val, (int, float)) and not isinstance(val, bool):
                    step_samples[str(step_name)].append(float(val))

    tick_steps = {
        step: _summary_stats(vals, unit_suffix="ms")
        for step, vals in sorted(step_samples.items())
    }
    if total_samples:
        tick_steps["total"] = _summary_stats(total_samples, unit_suffix="ms")

    return {
        "stages": stages_summary,
        "tick_steps": tick_steps,
        "last_tick": records.meta_get(con, "last_tick_metrics"),  # pyright: ignore[reportUnknownMemberType]
    }
