"""Event-driven wake signals and debounced triggers for host and Docker ticks."""
from __future__ import annotations

import fcntl
import json
import os
import subprocess
import sys
import tempfile
import threading
import time
from contextlib import contextmanager
from pathlib import Path

from . import core

AUTOMATION_TARGETS = ("dispatch", "review", "diff", "cleanup")
TARGETS = ("dispatch", "review", "diff", "cleanup", "release")
DEBOUNCE_S = 0.5
MAX_DEBOUNCE_S = 1.5
POLL_S = 0.25
MAX_REASONS = 10

_LOCAL_EVENT = threading.Event()


def _db_path(con=None) -> Path | None:
    if con is not None:
        row = con.execute("PRAGMA database_list").fetchone()
        db_path = row[2] if row else ""
        return Path(db_path) if db_path else None
    return core.DB_PATH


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


def ready(payload: dict | None, *, now_ts: float | None = None, debounce_s: float = DEBOUNCE_S,
          max_wait_s: float = MAX_DEBOUNCE_S) -> bool:
    if not payload or not payload.get("targets"):
        return False
    t = time.time() if now_ts is None else now_ts
    first_at = float(payload.get("first_at", t))
    last_at = float(payload.get("last_at", first_at))
    return (t - last_at) >= debounce_s or (t - first_at) >= max_wait_s


def wait_remaining(payload: dict | None, *, now_ts: float | None = None, debounce_s: float = DEBOUNCE_S,
                   max_wait_s: float = MAX_DEBOUNCE_S) -> float | None:
    if not payload or not payload.get("targets"):
        return None
    t = time.time() if now_ts is None else now_ts
    first_at = float(payload.get("first_at", t))
    last_at = float(payload.get("last_at", first_at))
    rem_last = debounce_s - (t - last_at)
    rem_first = max_wait_s - (t - first_at)
    rem = min(rem_last, rem_first)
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


def request(targets, reason: str = "", *, con=None, base=None, spawn: bool = False,
            now_ts: float | None = None) -> dict | None:
    normalized = normalize_targets(targets)
    p = _resolve_base(con=con, base=base)
    if p is None:
        return None
    sig = signal_path(base=p)
    ts = time.time() if now_ts is None else float(now_ts)
    with _signal_lock(p):
        existing = _read_signal(sig) or {}
        merged_set = set(existing.get("targets") or []) | set(normalized)
        merged_targets = [t for t in TARGETS if t in merged_set]
        reasons = [r for r in (existing.get("reasons") or []) if isinstance(r, str) and r]
        if reason:
            if reason in reasons:
                reasons.remove(reason)
            reasons.append(reason)
            reasons = reasons[-MAX_REASONS:]
        first_at = float(existing["first_at"]) if isinstance(existing.get("first_at"), (int, float)) else ts
        count = int(existing.get("count") or 0) + 1
        payload = {
            "targets": merged_targets,
            "reasons": reasons,
            "first_at": first_at,
            "last_at": ts,
            "count": count,
        }
        _write_atomic(sig, payload)
    nudge()
    if spawn and not core.docker() and not watcher_running(base=p):
        try:
            spawn_drain(base=p)
        except OSError:
            pass
    return payload


def notify(targets, reason: str = "", *, con=None, base=None) -> dict | None:
    try:
        return request(targets, reason=reason, con=con, base=base, spawn=False)
    except (OSError, ValueError):
        return None


def consume(*, con=None, base=None, only_if_ready: bool = False, now_ts: float | None = None,
            debounce_s: float = DEBOUNCE_S, max_wait_s: float = MAX_DEBOUNCE_S) -> dict | None:
    p = _resolve_base(con=con, base=base)
    if p is None:
        return None
    sig = signal_path(base=p)
    with _signal_lock(p):
        payload = _read_signal(sig)
        if not payload:
            return None
        if only_if_ready and not ready(payload, now_ts=now_ts, debounce_s=debounce_s, max_wait_s=max_wait_s):
            return None
        sig.unlink(missing_ok=True)
        return payload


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
    p = _resolve_base(base=base) or core.DB_PATH
    tlock = p.parent / "tick.lock"
    if not tlock.exists():
        return False
    with tlock.open("a", encoding="utf-8") as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            return True
        return False


def spawn_targeted_tick(targets, *, base=None) -> subprocess.Popen:
    normalized = normalize_targets(targets)
    p = _resolve_base(base=base) or core.DB_PATH
    lp = log_path(base=p)
    lp.parent.mkdir(parents=True, exist_ok=True)
    env = {**os.environ, "PYTHONPATH": str(core.ROOT), "TP_DB": str(p.resolve())}
    with lp.open("a", encoding="utf-8") as log:
        return subprocess.Popen(
            [sys.executable, "-m", "ticket_pilot.cli", "tick", "--wake", *normalized],
            cwd=core.ROOT, env=env, stdin=subprocess.DEVNULL, stdout=log, stderr=subprocess.STDOUT,
            start_new_session=True,
        )


def spawn_drain(*, base=None) -> subprocess.Popen | None:
    p = _resolve_base(base=base) or core.DB_PATH
    tlp = trigger_lock_path(base=p)
    tlp.parent.mkdir(parents=True, exist_ok=True)
    lp = log_path(base=p)
    lp.parent.mkdir(parents=True, exist_ok=True)
    with tlp.open("a", encoding="utf-8") as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            return None
        env = {**os.environ, "PYTHONPATH": str(core.ROOT), "TP_DB": str(p.resolve()),
               "TP_WAKE_LOCK_FD": str(lock.fileno())}
        with lp.open("a", encoding="utf-8") as log:
            return subprocess.Popen(
                [sys.executable, "-m", "ticket_pilot.cli", "wake", "--drain"],
                cwd=core.ROOT, env=env, pass_fds=(lock.fileno(),), stdin=subprocess.DEVNULL,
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
                time.sleep(min(rem, poll_s))
                continue
            if tick_busy(base=p):
                if busy_deadline is None:
                    busy_deadline = time.monotonic() + 30.0
                if time.monotonic() < busy_deadline:
                    time.sleep(min(0.1, poll_s or 0.05))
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
                from . import tick
                tick.run_tick(wake_targets=tuple(targets), wake_only=True)
            else:
                run_tick(wake_targets=tuple(targets), wake_only=True)
            for t in targets:
                if t not in ran:
                    ran.append(t)
            break
    return ran


def drain(*, base=None, debounce_s: float = DEBOUNCE_S, max_wait_s: float = MAX_DEBOUNCE_S,
          poll_s: float = 0.05, run_tick=None) -> list[str]:
    p = _resolve_base(base=base) or core.DB_PATH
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
    p = _resolve_base(base=base) or core.DB_PATH
    spawner = spawn or (lambda targets: spawn_targeted_tick(targets, base=p))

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
                                proc = spawner(consumed["targets"])
                            except OSError as exc:
                                request(consumed["targets"], reason=f"requeue:spawn-error:{exc}", base=p, spawn=False)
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
