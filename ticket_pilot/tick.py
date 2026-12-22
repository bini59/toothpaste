"""Process and storage adapters for host ticks and the Docker tick loop."""
from __future__ import annotations

import contextlib
import fcntl
import io
import json
import os
import signal
import subprocess
import sys
import threading
import time
import traceback
from datetime import datetime, timezone

from . import agent_fallback, automation, chat, doctor, gardener, global_chat, metrics_ci, metrics_usage, notion_stages, observability, precheck, review, routine_builder, routines, runner, server, skills, update, wake
from . import runtime
from .docker_update import maintenance as docker_maintenance
from .effects import Effects, active_clock, active_effects, use_effects
from .maintenance import (  # noqa: F401
    MAINTENANCE_POLL_S,
    MAINTENANCE_WAIT_S,
    _maintenance_lock,
    maintenance_running,
    wait_maintenance,
)
from .runtime import DATA, ROOT, docker
from .storage.db import db
from .storage.records import correlation_context, event, meta_get, meta_set, new_tick_id

MAX_DRAIN_PASSES = 3


def _docker_switching() -> bool:
    if not docker():
        return False
    return docker_maintenance()


def _cli_command(*args):
    # launchd's /bin/sh can be denied access to scripts under ~/Desktop (TCC).
    return [sys.executable, "-m", "ticket_pilot.cli", *args]


def _cli_env():
    return {**os.environ, "PYTHONPATH": str(ROOT)}


def _precheck(con, aid, *, release_state=None, wake_context=None):
    con.commit()
    buf = io.StringIO()
    try:
        with contextlib.redirect_stdout(buf):
            if wake_context is not None and getattr(precheck.run, "_supports_wake_context", False) is True:
                code, summary = precheck.run(aid, release_state=release_state, wake_context=wake_context)
            else:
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


def _launch(con, aid, prompt, *, target=None):
    role = runner.AUTOMATION_ROLES[aid]
    primary = runner.resolve(None, role)["tool"]
    if aid == "review":
        sel = agent_fallback.select_agent(con, conf=None, role=role, primary_tool=primary)
        exhausted = sel.exhausted
        earliest_reset = sel.earliest_reset
        reason = sel.reason
        launch_agent = sel.agent
        switched = sel.switched
        switched_to = sel.tool
        switched_from = sel.switched_from or primary
    else:
        fb = agent_fallback.select_provider(con, primary)
        exhausted = fb.exhausted
        earliest_reset = fb.earliest_reset
        reason = fb.reason
        launch_agent = {"tool": fb.provider} if fb.switched and fb.provider else None
        switched = fb.switched
        switched_to = fb.provider
        switched_from = primary
    if exhausted:
        reset_note = f" (가장 빠른 복귀 시각: {earliest_reset})" if earliest_reset else ""
        event(con, "agent_fallback_exhausted",
              f"automation {aid}: 모든 에이전트 제공사가 한도에 도달했어요{reset_note}",
              data={"automation": aid, "earliest_reset": earliest_reset, "reason": reason})
        return None
    prompt_text = (ROOT / "prompts" / prompt).read_text()
    if aid == "review" and target is not None:
        prompt_text = review.render_review_prompt(prompt_text, target)
    launch_kwargs = {"role": role, "wake_targets": (aid,)}
    if launch_agent is not None:
        launch_kwargs["agent"] = launch_agent
    handle = runner.launch(str(ROOT), prompt_text, f"auto-{aid}", **launch_kwargs)
    if switched and switched_to:
        meta_set(con, f"auto_fallback_tried:{handle}", [switched_from, switched_to])
        agent_fallback.record_fallback_event(
            con, switched_from, switched_to, reason or "preflight",
            scope=f"automation:{aid}",
            ticket_gid=target.get("ticket_gid") if isinstance(target, dict) else None,
        )
    if aid == "review":
        ticket_gid = target.get("ticket_gid") if isinstance(target, dict) else None
        metrics_usage.register(con, handle, "review", ticket_gid=ticket_gid)
    return handle


def _on_automation_failure(con, aid, handle, context):
    if not agent_fallback.is_enabled():
        return None
    is_rl, rl_code, reset_dt = agent_fallback.detect_rate_limit_handle(handle)
    if not is_rl:
        return None
    role = runner.AUTOMATION_ROLES[aid]
    failed_tool = runner.settings_of(handle).get("agent") or runner.resolve(None, role)["tool"]
    agent_fallback.set_cooldown(con, failed_tool, until=reset_dt, reason=rl_code or "rate_limit")
    tried = list(context.get("fallback_tried") or [])
    for prev in meta_get(con, f"auto_fallback_tried:{handle}") or ():
        if prev not in tried:
            tried.append(prev)
    con.execute("DELETE FROM meta WHERE k=?", (f"auto_fallback_tried:{handle}",))
    if failed_tool not in tried:
        tried.append(failed_tool)
    if aid == "review":
        sel = agent_fallback.select_agent(
            con, conf=None, role=role, primary_tool=failed_tool,
            exclude=set(tried), force_switch=True, reason=rl_code or "rate_limit",
        )
        switched = sel.switched
        next_agent = sel.agent
        next_tool = sel.tool
        earliest_reset = sel.earliest_reset
        reason = sel.reason
        from_pool = sel.from_pool
    else:
        fb = agent_fallback.select_provider(
            con, failed_tool, exclude=set(tried), force_switch=True, reason=rl_code or "rate_limit"
        )
        switched = fb.switched
        next_agent = {"tool": fb.provider} if fb.provider else None
        next_tool = fb.provider
        earliest_reset = fb.earliest_reset
        reason = fb.reason
        from_pool = False
    ticket_gid = None
    if isinstance(context, dict) and context.get("pr_url"):
        pr_row = con.execute("SELECT ticket_gid FROM prs WHERE url=?", (context["pr_url"],)).fetchone()
        ticket_gid = pr_row["ticket_gid"] if pr_row else None
    if switched and next_agent and next_tool:
        saved_prompt = agent_fallback.read_saved_prompt(handle)
        if saved_prompt:
            new_handle = runner.launch(
                str(ROOT), saved_prompt, f"auto-{aid}",
                agent=next_agent, role=role, wake_targets=(aid,),
            )
            tried.append(next_tool)
            context["fallback_tried"] = tried
            if aid == "review":
                metrics_usage.register(con, new_handle, "review", ticket_gid=ticket_gid)
            extra = (
                {
                    "model": next_agent.get("model"),
                    "effort": next_agent.get("effort"),
                    "ultracode": bool(next_agent.get("ultracode")),
                    "from_pool": True,
                }
                if from_pool else None
            )
            agent_fallback.record_fallback_event(
                con, failed_tool, next_tool, rl_code or "rate_limit",
                scope=f"automation:{aid}", ticket_gid=ticket_gid,
                extra=extra,
            )
            return new_handle
    status_txt = f"rate_limited (resets {earliest_reset})" if earliest_reset else "rate_limited"
    event(
        con, "agent_fallback_exhausted",
        f"automation {aid}: 모든 에이전트 제공사가 한도에 도달했어요 ({status_txt})",
        ticket_gid,
        data={"automation": aid, "earliest_reset": earliest_reset, "reason": reason},
    )
    return {"status": status_txt}


def _merge_wake_context(a: dict | None, b: dict | None) -> dict | None:
    if not a and not b:
        return None
    reasons: list[str] = []
    target_reasons: dict[str, list[str]] = {}
    for src in (a or {}, b or {}):
        for r in src.get("reasons") or ():
            reasons = wake._append_reason(reasons, r)
        for tgt, rs in (src.get("target_reasons") or {}).items():
            cur = target_reasons.get(tgt, [])
            for r in rs or ():
                cur = wake._append_reason(cur, r)
            if cur:
                target_reasons[tgt] = cur
    review_full = bool((a or {}).get("review_full") or (b or {}).get("review_full"))
    out: dict = {}
    if reasons:
        out["reasons"] = reasons
    if target_reasons:
        out["target_reasons"] = target_reasons
    if review_full:
        out["review_full"] = True
    else:
        sa = (a or {}).get("scope") or {}
        sb = (b or {}).get("scope") or {}
        scope: dict = {}
        gids = sorted(set(sa.get("ticket_gids") or ()) | set(sb.get("ticket_gids") or ()))
        rids = sorted({int(x) for x in (sa.get("run_ids") or ())} | {int(x) for x in (sb.get("run_ids") or ())})
        keys = sorted(set(sa.get("ticket_keys") or ()) | set(sb.get("ticket_keys") or ()))
        if gids:
            scope["ticket_gids"] = gids
        if rids:
            scope["run_ids"] = rids
        if keys:
            scope["ticket_keys"] = keys
        if scope:
            out["scope"] = scope
    return out or None


def _run_release_with_context(release_state, wake_context):
    if wake_context is not None:
        precheck._run_release(release_state, wake_context=wake_context)
    else:
        precheck._run_release(release_state)


def _run_automations(con, *, only, force, wake_targets=(), wake_only=False, wake_context=None):
    want_release = "release" in wake_targets
    wake_aids = tuple(t for t in wake_targets if t != "release")
    release_state = {"done": False}
    if want_release and (wake_only or (not only and "dispatch" not in wake_aids)):
        con.commit()
        try:
            _run_release_with_context(release_state, wake_context if wake_only else None)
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
    step_ctx = wake_context if wake_only else None
    snapshot, history = automation.advance(
        meta_get(con, "automations") or {}, meta_get(con, "automation_runs") or [],
        only=wake_aids if wake_only else only, force=force, wake=wake_aids,
        clock=lambda: eff.clock.now_utc() if (eff := active_effects()) is not None else datetime.now(timezone.utc),
        runner=runner,
        precheck=lambda aid: _precheck(con, aid, release_state=release_state, wake_context=step_ctx),
        launch=lambda aid, prompt, target=None: _launch(con, aid, prompt, target=target),
        on_timeout=lambda aid: event(con, "error", f"automation {aid}: AI step ran over {automation.AI_STEP_MAX_MIN} min, stopped"),
        on_failure=lambda aid, handle, ctx: _on_automation_failure(con, aid, handle, ctx),
        review_max_parallel=review.max_parallel_reviews(),
        review_targets=lambda: review.review_queue(con),
    )
    meta_set(con, "automations", snapshot)
    meta_set(con, "automation_runs", history)
    con.commit()
    if want_release and not release_state["done"]:
        con.commit()
        try:
            _run_release_with_context(release_state, wake_context if wake_only else None)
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
    if (eff := active_effects()) is not None and eff.deterministic:
        try:
            notion_stages.flush(con)
        except Exception as e:  # noqa: BLE001
            con.rollback()
            print(f"Notion 상태 반영 작업 실패: {e}", file=sys.stderr, flush=True)
        return
    try:
        notion_stages.start_worker(con)
    except OSError as e:
        print(f"Notion 상태 반영 작업 시작 실패: {e}", file=sys.stderr, flush=True)


def _run_routines(con) -> None:
    try:
        routines.advance(con)
    except Exception as e:  # noqa: BLE001
        traceback.print_exc()
        try:
            con.rollback()
            event(con, "error", f"routines: {e}")
            con.commit()
        except Exception:  # noqa: BLE001
            pass


def _finalize_gardener(con) -> None:
    try:
        gardener.finalize_running(con)
    except Exception as e:  # noqa: BLE001
        traceback.print_exc()
        try:
            con.rollback()
            event(con, "error", f"gardener: {e}")
            con.commit()
        except Exception:  # noqa: BLE001
            pass


def _run_doctor(con) -> None:
    try:
        report = doctor.periodic_check(con)
        if report is not None:
            con.commit()
    except Exception as e:  # noqa: BLE001
        traceback.print_exc()
        try:
            con.rollback()
            event(con, "error", f"doctor: {e}")
            con.commit()
        except Exception:  # noqa: BLE001
            pass


def run_tick(*, only=(), force=False, wake_targets=(), wake_only=False, wake_context=None,
             effects: Effects | None = None):
    """Run one tick with the shared host and Docker maintenance lock held."""
    with use_effects(effects):
        _run_tick_impl(
            only=only, force=force, wake_targets=wake_targets,
            wake_only=wake_only, wake_context=wake_context,
        )


def _run_tick_impl(*, only=(), force=False, wake_targets=(), wake_only=False, wake_context=None):
    requested = tuple(wake.normalize_targets(wake_targets)) if wake_targets else ()
    raw_env_ctx = os.environ.pop("TP_WAKE_CONTEXT", None)
    if wake_context is None and raw_env_ctx:
        try:
            parsed = json.loads(raw_env_ctx)
            if isinstance(parsed, dict):
                wake_context = parsed
        except ValueError:
            wake_context = None
    DATA.mkdir(parents=True, exist_ok=True)
    with (DATA / "tick.lock").open("w") as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            if requested:
                scope = (wake_context or {}).get("scope") if wake_context and not wake_context.get("review_full") else None
                wake.notify(
                    requested, reason="requeue:tick-busy",
                    ticket_gids=(scope or {}).get("ticket_gids"),
                    run_ids=(scope or {}).get("run_ids"),
                    ticket_keys=(scope or {}).get("ticket_keys"),
                )
            print("tick: another tick is running")
            return
        if _docker_switching():
            return

        con = db()
        tick_id = new_tick_id()
        timings: dict[str, float] = {}
        t0 = active_clock().monotonic()
        with correlation_context(tick_id=tick_id):
            pending = wake.consume(con=con) if not only else None
            merged = _merge_targets(requested, pending["targets"] if pending else ())
            merged_ctx = _merge_wake_context(wake_context, pending)
            effective_wake_only = wake_only and not only and not force
            with observability.measure_step("gardener", timings):
                _finalize_gardener(con)
            with observability.measure_step("automations", timings):
                _run_automations(con, only=only, force=force, wake_targets=merged,
                                 wake_only=effective_wake_only, wake_context=merged_ctx)
            with observability.measure_step("notion", timings):
                _start_notion_worker(con)
            if not effective_wake_only and not only:
                with observability.measure_step("routines", timings):
                    _run_routines(con)
                with observability.measure_step("doctor", timings):
                    _run_doctor(con)
            with observability.measure_step("drain", timings):
                for _ in range(MAX_DRAIN_PASSES if not only else 0):
                    more = wake.consume(con=con)
                    if not more:
                        break
                    _run_automations(con, only=(), force=False, wake_targets=tuple(more["targets"]),
                                     wake_only=True, wake_context=more)
                    _start_notion_worker(con)
            total_ms = round((active_clock().monotonic() - t0) * 1000.0, 2)
            try:
                observability.record_tick_latency(con, tick_id, timings, total_ms=total_ms, wake_only=effective_wake_only)
                con.commit()
                if os.environ.get("TP_STRUCTURED_LOG_PATH"):
                    observability.log_structured(
                        "tick.completed",
                        message=f"tick completed in {total_ms}ms",
                        tick_id=tick_id,
                        duration_ms=total_ms,
                        data={"steps_ms": timings, "wake_only": effective_wake_only},
                    )
            except Exception as e:  # noqa: BLE001
                con.rollback()
                print(f"tick metrics: {e}", file=sys.stderr, flush=True)

    eff = active_effects()
    if not wake_only and not (eff is not None and eff.deterministic):
        try:
            start_maintenance()
        except OSError as e:
            print(f"maintenance start failed: {e}", file=sys.stderr, flush=True)


def _execute_maintenance() -> None:
    if _docker_switching():
        return
    con = db()
    try:
        chat.compact_idle(con)
    except Exception as e:  # noqa: BLE001  keep the regular tick running if chat compaction fails
        con.rollback()
        print(f"chat compaction: {e}", file=sys.stderr, flush=True)
    try:
        routine_builder.finalize_all(con)
    except Exception as e:  # noqa: BLE001  keep maintenance running if builder finalization fails
        con.rollback()
        print(f"routine builder finalize: {e}", file=sys.stderr, flush=True)
    try:
        global_chat.finalize_all(con)
    except Exception as e:  # noqa: BLE001  keep maintenance running if global chat finalization fails
        con.rollback()
        print(f"global chat finalize: {e}", file=sys.stderr, flush=True)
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
    if _docker_switching():
        return
    with _maintenance_lock("a") as lock:
        if lock is None:
            return
        _execute_maintenance()


def start_maintenance():
    """Start detached background maintenance outside tick.lock if not already running."""
    if _docker_switching():
        return None
    DATA.mkdir(parents=True, exist_ok=True)
    with _maintenance_lock("a") as lock:
        if lock is None or _docker_switching():
            return None
        env = {**_cli_env(), "TP_DB": str(runtime.DB_PATH.resolve()), "TP_MAINT_LOCK_FD": str(lock.fileno())}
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
            update.auto_update(con, chk, update.start_update)
        con.commit()
    except Exception as e:  # noqa: BLE001
        con.rollback()
        print(f"update check: {e}", file=sys.stderr, flush=True)
    try:
        metrics_usage.collect(con)
    except Exception as e:  # noqa: BLE001  a missing or malformed transcript must not stop regular automation
        con.rollback()
        print(f"metrics: {e}", file=sys.stderr, flush=True)
    try:
        metrics_ci.collect(con)
    except Exception as e:  # noqa: BLE001  GitHub Actions times stay empty on the metrics page; nothing else depends on them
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
    accepts_context = getattr(wake_spawner, "_accepts_context", False)
    def _monotonic() -> float:
        return eff.clock.monotonic() if (eff := active_effects()) is not None else time.monotonic()

    with wake.hold_watcher_lock():
        proc = None
        next_periodic = _monotonic()
        while not stop.is_set():
            wake._LOCAL_EVENT.clear()
            if stop.is_set():
                break
            if proc is not None and proc.poll() is not None:
                proc = None
            now_m = _monotonic()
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
                        proc = wake_spawner(consumed["targets"], consumed) if accepts_context else wake_spawner(consumed["targets"])
                        continue
                    payload = wake.peek()
                    rem = wake.wait_remaining(payload, debounce_s=debounce_s, max_wait_s=max_wait_s) if payload else None
            if stop.is_set():
                break
            wait_s = max(0.0, min(poll_s, next_periodic - _monotonic()))
            if rem is not None:
                wait_s = min(wait_s, max(0.02, rem))
            wake._LOCAL_EVENT.wait(wait_s)
        if proc is not None and proc.poll() is None:
            print("tp run: waiting for the running tick", flush=True)
            proc.wait()


def _sync_bundled_skills_on_startup() -> None:
    try:
        report = skills.sync_bundled()
        print(skills.format_sync_report(report), flush=True)
    except Exception as e:  # noqa: BLE001
        print(f"번들 스킬 동기화 건너뜀: {e}", file=sys.stderr, flush=True)


def run():
    """Docker starts the dashboard and periodic ticks together."""
    srv = server.serve(block=False, watch_wake=False)  # refuses to start in Docker mode when nobody could log in
    _sync_bundled_skills_on_startup()
    stop = threading.Event()

    def handle_sig(*_):
        stop.set()
        wake.nudge()

    def spawn_wake(targets, context=None):
        env = _cli_env()
        if context:
            ctx = {k: context[k] for k in ("reasons", "target_reasons", "scope", "review_full") if k in context}
            if ctx:
                env["TP_WAKE_CONTEXT"] = json.dumps(ctx, ensure_ascii=False)
        return subprocess.Popen(_cli_command("tick", "--wake", *targets), cwd=ROOT, env=env)

    spawn_wake._accepts_context = True

    for sig in (signal.SIGTERM, signal.SIGINT):
        signal.signal(sig, handle_sig)
    run_loop(
        stop,
        lambda: subprocess.Popen(_cli_command("tick"), cwd=ROOT, env=_cli_env()),
        wake_enabled=True,
        spawn_wake=spawn_wake,
    )
    srv.shutdown()
    print("tp run: stopped", flush=True)
