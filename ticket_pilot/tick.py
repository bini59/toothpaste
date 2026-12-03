"""Process and storage adapters for host ticks and the Docker tick loop."""
from __future__ import annotations

import contextlib
import fcntl
import io
import os
import signal
import subprocess
import sys
import threading
import time
import traceback
from contextlib import contextmanager
from datetime import datetime, timezone

from . import automation, chat, core, metrics_ci, metrics_usage, notion_stages, precheck, runner, update, wake
from .core import DATA, ROOT, db, docker, event, meta_get, meta_set

MAX_DRAIN_PASSES = 3


def _cli_command(*args):
    # launchd's /bin/sh can be denied access to scripts under ~/Desktop (TCC).
    return [sys.executable, "-m", "ticket_pilot.cli", *args]


def _cli_env():
    return {**os.environ, "PYTHONPATH": str(ROOT)}


def _precheck(con, aid, *, release_state=None):
    con.commit()
    buf = io.StringIO()
    try:
        with contextlib.redirect_stdout(buf):
            code, summary = precheck.run(aid, release_state=release_state)
    except Exception as e:  # noqa: BLE001
        traceback.print_exc()
        try:
            con.rollback()
            event(con, "error", f"precheck-{aid}: {e}")
            con.commit()
        except Exception:  # noqa: BLE001
            pass
        print(f"{aid}: precheck exit 2", flush=True)
        return 2
    combined = "\n".join(part for part in (buf.getvalue().strip(), summary) if part).strip()
    print(f"{aid}: precheck exit {code} {combined[-300:]}".rstrip(), flush=True)
    return code


def _launch(con, aid, prompt):
    handle = runner.launch(str(ROOT), (ROOT / "prompts" / prompt).read_text(), f"auto-{aid}",
                           role=runner.AUTOMATION_ROLES[aid], wake_targets=(aid,))
    if aid == "review":
        metrics_usage.register(con, handle, "review")
    return handle


def _run_automations(con, *, only, force, wake_targets=(), wake_only=False):
    want_release = "release" in wake_targets
    wake_aids = tuple(t for t in wake_targets if t != "release")
    release_state = {"done": False}
    if want_release and (wake_only or (not only and "dispatch" not in wake_aids)):
        con.commit()
        try:
            precheck._run_release(release_state)
        except Exception as e:  # noqa: BLE001
            traceback.print_exc()
            try:
                con.rollback()
                event(con, "error", f"release: {e}")
                con.commit()
            except Exception:  # noqa: BLE001
                pass
        if wake_only and not wake_aids:
            return
    snapshot, history = automation.advance(
        meta_get(con, "automations") or {}, meta_get(con, "automation_runs") or [],
        only=wake_aids if wake_only else only, force=force, wake=wake_aids,
        clock=lambda: datetime.now(timezone.utc), runner=runner,
        precheck=lambda aid: _precheck(con, aid, release_state=release_state),
        launch=lambda aid, prompt: _launch(con, aid, prompt),
        on_timeout=lambda aid: event(con, "error", f"automation {aid}: AI step ran over {automation.AI_STEP_MAX_MIN} min, stopped"),
    )
    meta_set(con, "automations", snapshot)
    meta_set(con, "automation_runs", history)
    con.commit()
    if want_release and not release_state["done"]:
        con.commit()
        try:
            precheck._run_release(release_state)
        except Exception as e:  # noqa: BLE001
            traceback.print_exc()
            try:
                con.rollback()
                event(con, "error", f"release: {e}")
                con.commit()
            except Exception:  # noqa: BLE001
                pass


def _merge_targets(*groups) -> tuple[str, ...]:
    merged = set()
    for group in groups:
        for item in group or ():
            merged.add(item)
    return tuple(t for t in wake.TARGETS if t in merged)


def _start_notion_worker(con) -> None:
    try:
        notion_stages.start_worker(con)
    except OSError as e:
        print(f"Notion 상태 반영 작업 시작 실패: {e}", file=sys.stderr, flush=True)


def run_tick(*, only=(), force=False, wake_targets=(), wake_only=False):
    """Run one tick with the shared host and Docker maintenance lock held."""
    requested = tuple(wake.normalize_targets(wake_targets)) if wake_targets else ()
    DATA.mkdir(parents=True, exist_ok=True)
    with (DATA / "tick.lock").open("w") as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            if requested:
                wake.notify(requested, reason="requeue:tick-busy")
            print("tick: another tick is running")
            return
        if docker():
            from .docker_update import maintenance
            if maintenance():
                return

        con = db()
        pending = wake.consume(con=con) if not only else None
        merged = _merge_targets(requested, pending["targets"] if pending else ())
        _run_automations(con, only=only, force=force, wake_targets=merged,
                         wake_only=wake_only and not only and not force)
        _start_notion_worker(con)
        for _ in range(MAX_DRAIN_PASSES if not only else 0):
            more = wake.consume(con=con)
            if not more:
                break
            _run_automations(con, only=(), force=False, wake_targets=tuple(more["targets"]), wake_only=True)
            _start_notion_worker(con)

    if not wake_only:
        try:
            start_maintenance()
        except OSError as e:
            print(f"maintenance start failed: {e}", file=sys.stderr, flush=True)


@contextmanager
def _maintenance_lock(mode: str = "a"):
    DATA.mkdir(parents=True, exist_ok=True)
    with (DATA / "maintenance.lock").open(mode) as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            yield None
        else:
            yield lock


def maintenance_running() -> bool:
    try:
        with _maintenance_lock("r") as lock:
            return lock is None
    except FileNotFoundError:
        return False


def _execute_maintenance() -> None:
    if docker():
        from .docker_update import maintenance
        if maintenance():
            return
    con = db()
    try:
        chat.compact_idle(con)
    except Exception as e:  # keep the regular tick running if chat compaction fails
        con.rollback()
        print(f"chat compaction: {e}", file=sys.stderr, flush=True)
    _after_automations(con)


def run_maintenance() -> None:
    """Run non-critical background maintenance outside tick.lock."""
    inherited = os.environ.pop("TP_MAINT_LOCK_FD", None)
    if inherited and inherited.isdigit():
        try:
            _execute_maintenance()
        finally:
            try:
                os.close(int(inherited))
            except OSError:
                pass
        return
    with _maintenance_lock("a") as lock:
        if lock is None:
            return
        _execute_maintenance()


def start_maintenance():
    """Start detached background maintenance outside tick.lock if not already running."""
    DATA.mkdir(parents=True, exist_ok=True)
    with _maintenance_lock("a") as lock:
        if lock is None:
            return None
        env = {**_cli_env(), "TP_DB": str(core.DB_PATH.resolve()), "TP_MAINT_LOCK_FD": str(lock.fileno())}
        with (DATA / "maintenance.log").open("a") as log:
            return subprocess.Popen(
                _cli_command("tick", "--maintenance"),
                cwd=ROOT, env=env, pass_fds=(lock.fileno(),),
                stdin=subprocess.DEVNULL, stdout=log, stderr=subprocess.STDOUT,
                start_new_session=True,
            )


def _after_automations(con):
    _start_notion_worker(con)
    try:
        # every update.check_min: fetch the tags, keep the latest release for the dashboard's 업데이트 item
        update.record_installed(con)
        chk = update.check_latest(con)
        con.commit()
        if not docker():
            from .server import start_update
            update.auto_update(con, chk, start_update)
        con.commit()
    except Exception as e:
        con.rollback()
        print(f"update check: {e}", file=sys.stderr, flush=True)
    try:
        metrics_usage.collect(con)
    except Exception as e:  # a missing or malformed transcript must not stop regular automation
        con.rollback()
        print(f"metrics: {e}", file=sys.stderr, flush=True)
    try:
        metrics_ci.collect(con)
    except Exception as e:  # GitHub Actions times stay empty on the metrics page; nothing else depends on them
        con.rollback()
        print(f"metrics (GitHub Actions): {e}", file=sys.stderr, flush=True)


def run_loop(stop: threading.Event, spawn, every: float = 60.0, *, wake_enabled: bool = False,
             spawn_wake=None, debounce_s: float = wake.DEBOUNCE_S, max_wait_s: float = wake.MAX_DEBOUNCE_S,
             poll_s: float = wake.POLL_S):
    """Start a tick every `every` seconds when the previous tick has finished. Wait for it on shutdown."""
    if not wake_enabled:
        proc = None
        while not stop.is_set():
            if proc is None or proc.poll() is not None:
                proc = spawn()
            else:
                print("tick: the last tick is still running, skipped", flush=True)
            stop.wait(every)
        if proc is not None and proc.poll() is None:
            print("tp run: waiting for the running tick", flush=True)
            proc.wait()
        return

    wake_spawner = spawn_wake or (lambda _targets: spawn())
    with wake.hold_watcher_lock():
        proc = None
        next_periodic = time.monotonic()
        while not stop.is_set():
            wake._LOCAL_EVENT.clear()
            if stop.is_set():
                break
            if proc is not None and proc.poll() is not None:
                proc = None
            now_m = time.monotonic()
            if now_m >= next_periodic:
                next_periodic = now_m + every
                if proc is None:
                    proc = spawn()
                else:
                    print("tick: the last tick is still running, skipped", flush=True)
            rem = None
            if proc is None and (payload := wake.peek()):
                rem = wake.wait_remaining(payload, debounce_s=debounce_s, max_wait_s=max_wait_s)
                if rem == 0.0:
                    consumed = wake.consume(only_if_ready=True, debounce_s=debounce_s, max_wait_s=max_wait_s)
                    if consumed:
                        proc = wake_spawner(consumed["targets"])
                        continue
                    payload = wake.peek()
                    rem = wake.wait_remaining(payload, debounce_s=debounce_s, max_wait_s=max_wait_s) if payload else None
            if stop.is_set():
                break
            wait_s = max(0.0, min(poll_s, next_periodic - time.monotonic()))
            if rem is not None:
                wait_s = min(wait_s, max(0.02, rem))
            wake._LOCAL_EVENT.wait(wait_s)
        if proc is not None and proc.poll() is None:
            print("tp run: waiting for the running tick", flush=True)
            proc.wait()


def run():
    """Docker starts the dashboard and periodic ticks together."""
    from . import server
    srv = server.serve(block=False, watch_wake=False)  # refuses to start in Docker mode when nobody could log in
    stop = threading.Event()

    def handle_sig(*_):
        stop.set()
        wake.nudge()

    for sig in (signal.SIGTERM, signal.SIGINT):
        signal.signal(sig, handle_sig)
    run_loop(
        stop,
        lambda: subprocess.Popen(_cli_command("tick"), cwd=ROOT, env=_cli_env()),
        wake_enabled=True,
        spawn_wake=lambda targets: subprocess.Popen(_cli_command("tick", "--wake", *targets), cwd=ROOT, env=_cli_env()),
    )
    srv.shutdown()
    print("tp run: stopped", flush=True)
