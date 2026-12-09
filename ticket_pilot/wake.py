"""Event-driven wake signals and debounced triggers for host and Docker ticks."""
from __future__ import annotations

import fcntl
import inspect
import json
import os
import subprocess
import sys
import tempfile
import threading
from contextlib import contextmanager
from pathlib import Path

from . import runtime
from .effects import active_clock, active_effects
from .storage import records

AUTOMATION_TARGETS = ("dispatch", "review", "diff", "cleanup", "gardener")
TARGETS = ("dispatch", "review", "diff", "cleanup", "gardener", "release")
DEBOUNCE_S = 0.5
MAX_DEBOUNCE_S = 1.5
POLL_S = 0.25
MAX_REASONS = 10
ADAPTIVE_BACKOFF_S = (3, 5, 10, 15)
ADAPTIVE_POLL_META_KEY = "adaptive_poll"

_LOCAL_EVENT = threading.Event()


def _db_path(con=None) -> Path | None:
    if con is not None:
        row = con.execute("PRAGMA database_list").fetchone()
        db_path = row[2] if row else ""
        return Path(db_path) if db_path else None
    return runtime.DB_PATH


def _resolve_base(*, con=None, base=None) -> Path | None:
    if base is not None:
        return Path(base)
    return _db_path(con)


def signal_path(con=None, *, base=None) -> Path | None:
    p = _resolve_base(con=con, base=base)
    return p.with_suffix(".wake.json") if p is not None else None


def _lock_path(p: Path) -> Path:
    return p.with_suffix(".wake.lock")


def watcher_lock_path(con=None, *, base=None) -> Path | None:
    p = _resolve_base(con=con, base=base)
    return p.with_suffix(".wake-watcher.lock") if p is not None else None


def trigger_lock_path(con=None, *, base=None) -> Path | None:
    p = _resolve_base(con=con, base=base)
    return p.with_suffix(".wake-trigger.lock") if p is not None else None


def log_path(con=None, *, base=None) -> Path | None:
    p = _resolve_base(con=con, base=base)
    return p.with_suffix(".wake.log") if p is not None else None


def normalize_targets(targets) -> list[str]:
    items = [targets] if isinstance(targets, str) else list(targets)
    if not items:
        raise ValueError("at least one wake target is required")
    wanted = set()
    for t in items:
        if t not in TARGETS:
            raise ValueError(f"unknown wake target: {t!r}")
        wanted.add(t)
    return [t for t in TARGETS if t in wanted]


def nudge() -> None:
    _LOCAL_EVENT.set()


def _target_ready_at(payload: dict, target: str, *, debounce_s: float = DEBOUNCE_S,
                     max_wait_s: float = MAX_DEBOUNCE_S) -> float:
    due_at = payload.get("due_at") or {}
    if target in due_at:
        return float(due_at[target])
    first_at = float(payload.get("first_at", payload.get("last_at", 0.0)))
    last_at = float(payload.get("last_at", first_at))
    return min(last_at + debounce_s, first_at + max_wait_s)


def ready_targets(payload: dict | None, *, now_ts: float | None = None, debounce_s: float = DEBOUNCE_S,
                  max_wait_s: float = MAX_DEBOUNCE_S, respect_debounce: bool = True) -> list[str]:
    if not payload or not payload.get("targets"):
        return []
    t = active_clock().time() if now_ts is None else now_ts
    due_at = payload.get("due_at") or {}
    out: list[str] = []
    for tgt in payload["targets"]:
        if tgt in due_at:
            if t >= float(due_at[tgt]):
                out.append(tgt)
        elif not respect_debounce or t >= _target_ready_at(payload, tgt, debounce_s=debounce_s, max_wait_s=max_wait_s):
            out.append(tgt)
    return out


def ready(payload: dict | None, *, now_ts: float | None = None, debounce_s: float = DEBOUNCE_S,
          max_wait_s: float = MAX_DEBOUNCE_S) -> bool:
    return bool(ready_targets(payload, now_ts=now_ts, debounce_s=debounce_s, max_wait_s=max_wait_s,
                              respect_debounce=True))


def wait_remaining(payload: dict | None, *, now_ts: float | None = None, debounce_s: float = DEBOUNCE_S,
                   max_wait_s: float = MAX_DEBOUNCE_S) -> float | None:
    if not payload or not payload.get("targets"):
        return None
    t = active_clock().time() if now_ts is None else now_ts
    rem = min(_target_ready_at(payload, tgt, debounce_s=debounce_s, max_wait_s=max_wait_s) - t
              for tgt in payload["targets"])
    return 0.0 if rem <= 0 else rem


def _read_signal(sig: Path) -> dict | None:
    try:
        data = json.loads(sig.read_text(encoding="utf-8"))
    except (OSError, ValueError, TypeError):
        return None
    if not isinstance(data, dict):
        return None
    raw_targets = data.get("targets")
    if not isinstance(raw_targets, list) or not raw_targets:
        return None
    valid = [t for t in TARGETS if t in raw_targets]
    if not valid:
        return None
    data["targets"] = valid
    raw_due = data.get("due_at")
    if isinstance(raw_due, dict):
        due = {t: float(raw_due[t]) for t in valid if isinstance(raw_due.get(t), (int, float))}
        if due:
            data["due_at"] = due
        else:
            data.pop("due_at", None)
    else:
        data.pop("due_at", None)
    if not isinstance(data.get("scope"), dict):
        data.pop("scope", None)
    raw_tr = data.get("target_reasons")
    if isinstance(raw_tr, dict):
        tr = {
            t: [r for r in raw_tr[t] if isinstance(r, str) and r][-MAX_REASONS:]
            for t in valid if isinstance(raw_tr.get(t), list) and raw_tr[t]
        }
        tr = {t: rs for t, rs in tr.items() if rs}
        if tr:
            data["target_reasons"] = tr
        else:
            data.pop("target_reasons", None)
    else:
        data.pop("target_reasons", None)
    if isinstance(data.get("review_full"), bool):
        if not data["review_full"]:
            data.pop("review_full", None)
    else:
        data.pop("review_full", None)
    return data


def _write_atomic(sig: Path, payload: dict) -> None:
    sig.parent.mkdir(parents=True, exist_ok=True)
    fd, tmp = tempfile.mkstemp(dir=sig.parent, prefix=f".{sig.name}.")
    try:
        with os.fdopen(fd, "w", encoding="utf-8") as fh:
            json.dump(payload, fh, ensure_ascii=False)
        os.replace(tmp, sig)
    except BaseException:
        Path(tmp).unlink(missing_ok=True)
        raise


@contextmanager
def _signal_lock(base_path: Path):
    lp = _lock_path(base_path)
    lp.parent.mkdir(parents=True, exist_ok=True)
    with lp.open("a", encoding="utf-8") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        yield


def peek(*, con=None, base=None) -> dict | None:
    sig = signal_path(con=con, base=base)
    if sig is None:
        return None
    return _read_signal(sig)


def _merge_scope(existing: dict, *, normalized: list[str], reason: str,
                 ticket_gids=None, run_ids=None, ticket_keys=None) -> tuple[dict | None, bool]:
    review_full = bool(existing.get("review_full"))
    scope = {k: list(v) for k, v in (existing.get("scope") or {}).items() if isinstance(v, list) and v}
    if "review" not in normalized:
        return (scope or None), review_full
    gids = [str(x) for x in (ticket_gids or ()) if x]
    rids = [int(x) for x in (run_ids or ()) if x is not None]
    keys = [str(x) for x in (ticket_keys or ()) if x]
    if not (gids or rids or keys) and reason.startswith("agent-exit:"):
        suffix = reason.split(":", 1)[1].strip()
        if suffix and not suffix.startswith("auto-"):
            keys = [suffix]
    if gids or rids or keys:
        if not review_full:
            if gids:
                scope["ticket_gids"] = sorted(set(scope.get("ticket_gids") or []) | set(gids))
            if rids:
                scope["run_ids"] = sorted({int(x) for x in (scope.get("run_ids") or [])} | set(rids))
            if keys:
                scope["ticket_keys"] = sorted(set(scope.get("ticket_keys") or []) | set(keys))
    else:
        review_full = True
        scope = {}
    return (scope or None), review_full


def _append_reason(reasons: list[str], reason: str) -> list[str]:
    out = [r for r in reasons if isinstance(r, str) and r]
    if reason:
        if reason in out:
            out.remove(reason)
        out.append(reason)
    return out[-MAX_REASONS:]


def _union_target_reasons(target_reasons: dict[str, list[str]], targets: list[str], fallback: list[str]) -> list[str]:
    if not target_reasons:
        return list(fallback)
    out: list[str] = []
    for t in targets:
        for r in target_reasons.get(t, ()):
            out = _append_reason(out, r)
    return out


def request(targets, reason: str = "", *, con=None, base=None, spawn: bool = False,
            now_ts: float | None = None, delay_s: float = 0.0,
            ticket_gids=None, run_ids=None, ticket_keys=None) -> dict | None:
    normalized = normalize_targets(targets)
    p = _resolve_base(con=con, base=base)
    if p is None:
        return None
    sig = signal_path(base=p)
    ts = active_clock().time() if now_ts is None else float(now_ts)
    delay = float(delay_s or 0.0)
    with _signal_lock(p):
        existing = _read_signal(sig) or {}
        existing_targets = set(existing.get("targets") or [])
        existing_due = dict(existing.get("due_at") or {})
        has_existing_immediate = bool(existing_targets - set(existing_due.keys()))
        merged_set = existing_targets | set(normalized)
        merged_targets = [t for t in TARGETS if t in merged_set]
        due_at = {t: float(v) for t, v in existing_due.items() if t in merged_set}
        for t in normalized:
            if delay > 0:
                target_due = ts + delay
                if t in existing_targets and t not in existing_due:
                    continue
                due_at[t] = min(float(due_at[t]), target_due) if t in due_at else target_due
            else:
                due_at.pop(t, None)
        reasons = _append_reason(existing.get("reasons") or [], reason)
        existing_tr = existing.get("target_reasons") or {}
        target_reasons: dict[str, list[str]] = {}
        for t in merged_targets:
            cur = list(existing_tr.get(t) or ())
            if t in normalized and reason:
                cur = _append_reason(cur, reason)
            else:
                cur = _append_reason(cur, "")
            if cur:
                target_reasons[t] = cur
        if delay <= 0 and not has_existing_immediate:
            first_at = ts
        elif isinstance(existing.get("first_at"), (int, float)):
            first_at = float(existing["first_at"])
        else:
            first_at = ts
        count = int(existing.get("count") or 0) + 1
        scope, review_full = _merge_scope(
            existing, normalized=normalized, reason=reason,
            ticket_gids=ticket_gids, run_ids=run_ids, ticket_keys=ticket_keys,
        )
        payload: dict = {
            "targets": merged_targets,
            "reasons": reasons,
            "first_at": first_at,
            "last_at": ts,
            "count": count,
        }
        if target_reasons:
            payload["target_reasons"] = target_reasons
        if due_at:
            payload["due_at"] = due_at
        if review_full:
            payload["review_full"] = True
        elif scope:
            payload["scope"] = scope
        _write_atomic(sig, payload)
    nudge()
    eff = active_effects()
    if spawn and not runtime.docker() and not (eff is not None and eff.deterministic) and not watcher_running(base=p):
        try:
            spawn_drain(base=p)
        except OSError:
            pass
    return payload


def notify(targets, reason: str = "", *, con=None, base=None, now_ts: float | None = None,
           delay_s: float = 0.0, ticket_gids=None, run_ids=None, ticket_keys=None) -> dict | None:
    try:
        return request(targets, reason=reason, con=con, base=base, spawn=False, now_ts=now_ts,
                       delay_s=delay_s, ticket_gids=ticket_gids, run_ids=run_ids, ticket_keys=ticket_keys)
    except (OSError, ValueError):
        return None


def adaptive_delay(con, key: str, fingerprint: str | None, *, schedule=ADAPTIVE_BACKOFF_S) -> float | None:
    state = dict(records.meta_get(con, ADAPTIVE_POLL_META_KEY) or {})
    if fingerprint is None:
        if key in state:
            del state[key]
            records.meta_set(con, ADAPTIVE_POLL_META_KEY, state)
        return None
    prev = state.get(key)
    if isinstance(prev, dict) and prev.get("fp") == fingerprint:
        step = min(int(prev.get("step", 0)) + 1, len(schedule) - 1)
    else:
        step = 0
    state[key] = {"fp": fingerprint, "step": step}
    records.meta_set(con, ADAPTIVE_POLL_META_KEY, state)
    return float(schedule[step])


def schedule_adaptive(con, key: str, targets, fingerprint: str | None, *, reason: str,
                      schedule=ADAPTIVE_BACKOFF_S, now_ts: float | None = None,
                      ticket_gids=None, run_ids=None) -> float | None:
    delay = adaptive_delay(con, key, fingerprint, schedule=schedule)
    if delay is not None:
        notify(targets, reason=reason, con=con, now_ts=now_ts, delay_s=delay,
               ticket_gids=ticket_gids, run_ids=run_ids)
    return delay


def consume(*, con=None, base=None, only_if_ready: bool = False, include_delayed: bool = False,
            now_ts: float | None = None, debounce_s: float = DEBOUNCE_S,
            max_wait_s: float = MAX_DEBOUNCE_S) -> dict | None:
    p = _resolve_base(con=con, base=base)
    if p is None:
        return None
    sig = signal_path(base=p)
    with _signal_lock(p):
        payload = _read_signal(sig)
        if not payload:
            return None
        if include_delayed and not only_if_ready:
            sig.unlink(missing_ok=True)
            return payload
        due = ready_targets(payload, now_ts=now_ts, debounce_s=debounce_s, max_wait_s=max_wait_s,
                            respect_debounce=only_if_ready)
        if not due:
            return None
        remaining = [tgt for tgt in payload["targets"] if tgt not in due]
        if not remaining:
            sig.unlink(missing_ok=True)
            return payload
        due_at = payload.get("due_at") or {}
        all_tr = payload.get("target_reasons") or {}
        rem_tr = {t: list(all_tr[t]) for t in remaining if t in all_tr and all_tr[t]}
        due_tr = {t: list(all_tr[t]) for t in due if t in all_tr and all_tr[t]}
        rem_payload = {
            "targets": remaining,
            "reasons": _union_target_reasons(all_tr, remaining, payload.get("reasons") or []),
            "first_at": payload.get("first_at"),
            "last_at": payload.get("last_at"),
            "count": payload.get("count"),
        }
        if rem_tr:
            rem_payload["target_reasons"] = rem_tr
        rem_due = {t: due_at[t] for t in remaining if t in due_at}
        if rem_due:
            rem_payload["due_at"] = rem_due
        if "review" in remaining:
            if payload.get("review_full"):
                rem_payload["review_full"] = True
            elif payload.get("scope"):
                rem_payload["scope"] = payload["scope"]
        _write_atomic(sig, rem_payload)

        consumed = {
            "targets": due,
            "reasons": _union_target_reasons(all_tr, due, payload.get("reasons") or []),
            "first_at": payload.get("first_at"),
            "last_at": payload.get("last_at"),
            "count": payload.get("count"),
        }
        if due_tr:
            consumed["target_reasons"] = due_tr
        due_subset = {t: due_at[t] for t in due if t in due_at}
        if due_subset:
            consumed["due_at"] = due_subset
        if "review" in due:
            if payload.get("review_full"):
                consumed["review_full"] = True
            elif payload.get("scope"):
                consumed["scope"] = payload["scope"]
        return consumed


@contextmanager
def hold_watcher_lock(*, base=None):
    wp = watcher_lock_path(base=base)
    if wp is None:
        yield None
        return
    wp.parent.mkdir(parents=True, exist_ok=True)
    with wp.open("a", encoding="utf-8") as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            yield None
        else:
            yield lock


def watcher_running(*, base=None) -> bool:
    wp = watcher_lock_path(base=base)
    if wp is None or not wp.exists():
        return False
    with wp.open("a", encoding="utf-8") as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            return True
        return False


def tick_busy(*, base=None) -> bool:
    p = _resolve_base(base=base) or runtime.DB_PATH
    tlock = p.parent / "tick.lock"
    if not tlock.exists():
        return False
    with tlock.open("a", encoding="utf-8") as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            return True
        return False


def spawn_targeted_tick(targets, *, base=None, context: dict | None = None) -> subprocess.Popen:
    normalized = normalize_targets(targets)
    p = _resolve_base(base=base) or runtime.DB_PATH
    lp = log_path(base=p)
    lp.parent.mkdir(parents=True, exist_ok=True)
    env = {**os.environ, "PYTHONPATH": str(runtime.ROOT), "TP_DB": str(p.resolve())}
    if context:
        ctx = {k: context[k] for k in ("reasons", "target_reasons", "scope", "review_full") if k in context}
        if ctx:
            env["TP_WAKE_CONTEXT"] = json.dumps(ctx, ensure_ascii=False)
    with lp.open("a", encoding="utf-8") as log:
        return subprocess.Popen(
            [sys.executable, "-m", "ticket_pilot.cli", "tick", "--wake", *normalized],
            cwd=runtime.ROOT, env=env, stdin=subprocess.DEVNULL, stdout=log, stderr=subprocess.STDOUT,
            start_new_session=True,
        )


def spawn_drain(*, base=None) -> subprocess.Popen | None:
    p = _resolve_base(base=base) or runtime.DB_PATH
    tlp = trigger_lock_path(base=p)
    tlp.parent.mkdir(parents=True, exist_ok=True)
    lp = log_path(base=p)
    lp.parent.mkdir(parents=True, exist_ok=True)
    with tlp.open("a", encoding="utf-8") as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            return None
        env = {**os.environ, "PYTHONPATH": str(runtime.ROOT), "TP_DB": str(p.resolve()),
               "TP_WAKE_LOCK_FD": str(lock.fileno())}
        with lp.open("a", encoding="utf-8") as log:
            return subprocess.Popen(
                [sys.executable, "-m", "ticket_pilot.cli", "wake", "--drain"],
                cwd=runtime.ROOT, env=env, pass_fds=(lock.fileno(),), stdin=subprocess.DEVNULL,
                stdout=log, stderr=subprocess.STDOUT, start_new_session=True,
            )


def _drain_ready(p: Path, *, debounce_s: float, max_wait_s: float, poll_s: float, run_tick) -> list[str]:
    ran: list[str] = []
    busy_deadline = None
    for _ in range(5):
        while True:
            payload = peek(base=p)
            if not payload:
                return ran
            rem = wait_remaining(payload, debounce_s=debounce_s, max_wait_s=max_wait_s)
            if rem is not None and rem > 0:
                due_at = payload.get("due_at") or {}
                if all(t in due_at for t in payload["targets"]) and rem > max(max_wait_s, debounce_s):
                    return ran
                active_clock().sleep(min(rem, poll_s))
                continue
            if tick_busy(base=p):
                if busy_deadline is None:
                    busy_deadline = active_clock().monotonic() + 30.0
                if active_clock().monotonic() < busy_deadline:
                    active_clock().sleep(min(0.1, poll_s or 0.05))
                    continue
                return ran
            busy_deadline = None
            consumed = consume(base=p, only_if_ready=True, debounce_s=debounce_s, max_wait_s=max_wait_s)
            if not consumed:
                if peek(base=p):
                    continue
                return ran
            targets = list(consumed["targets"])
            if run_tick is None:
                raise ValueError("run_tick callback is required for wake.drain")
            if "wake_context" in inspect.signature(run_tick).parameters:
                run_tick(wake_targets=tuple(targets), wake_only=True, wake_context=consumed)
            else:
                run_tick(wake_targets=tuple(targets), wake_only=True)
            for t in targets:
                if t not in ran:
                    ran.append(t)
            break
    return ran


def drain(*, base=None, debounce_s: float = DEBOUNCE_S, max_wait_s: float = MAX_DEBOUNCE_S,
          poll_s: float = 0.05, run_tick=None) -> list[str]:
    p = _resolve_base(base=base) or runtime.DB_PATH
    inherited = os.environ.pop("TP_WAKE_LOCK_FD", None)
    if inherited and inherited.isdigit():
        try:
            return _drain_ready(p, debounce_s=debounce_s, max_wait_s=max_wait_s, poll_s=poll_s, run_tick=run_tick)
        finally:
            try:
                os.close(int(inherited))
            except OSError:
                pass
    tlp = trigger_lock_path(base=p)
    tlp.parent.mkdir(parents=True, exist_ok=True)
    with tlp.open("a", encoding="utf-8") as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            return []
        return _drain_ready(p, debounce_s=debounce_s, max_wait_s=max_wait_s, poll_s=poll_s, run_tick=run_tick)


def start_watcher(stop: threading.Event, *, spawn=None, base=None, debounce_s: float = DEBOUNCE_S,
                  max_wait_s: float = MAX_DEBOUNCE_S, poll_s: float = POLL_S) -> threading.Thread:
    p = _resolve_base(base=base) or runtime.DB_PATH

    def loop():
        with hold_watcher_lock(base=p) as lock:
            if lock is None:
                return
            proc = None
            while not stop.is_set():
                _LOCAL_EVENT.clear()
                if stop.is_set():
                    break
                if proc is not None and proc.poll() is not None:
                    proc = None
                wait_s = poll_s
                if proc is None and not tick_busy(base=p) and (payload := peek(base=p)):
                    rem = wait_remaining(payload, debounce_s=debounce_s, max_wait_s=max_wait_s)
                    if rem == 0.0:
                        consumed = consume(base=p, only_if_ready=True, debounce_s=debounce_s, max_wait_s=max_wait_s)
                        if consumed:
                            try:
                                if spawn is None:
                                    proc = spawn_targeted_tick(consumed["targets"], base=p, context=consumed)
                                else:
                                    proc = spawn(consumed["targets"])
                            except OSError as exc:
                                scope = consumed.get("scope") if not consumed.get("review_full") else None
                                request(
                                    consumed["targets"], reason=f"requeue:spawn-error:{exc}", base=p, spawn=False,
                                    ticket_gids=(scope or {}).get("ticket_gids"),
                                    run_ids=(scope or {}).get("run_ids"),
                                    ticket_keys=(scope or {}).get("ticket_keys"),
                                )
                            continue
                        payload = peek(base=p)
                        rem = wait_remaining(payload, debounce_s=debounce_s, max_wait_s=max_wait_s) if payload else None
                    if rem is not None:
                        wait_s = min(max(0.02, rem), poll_s)
                if stop.is_set():
                    break
                _LOCAL_EVENT.wait(wait_s)

    thread = threading.Thread(target=loop, name="tp-wake-watcher", daemon=True)
    thread.start()
    return thread
