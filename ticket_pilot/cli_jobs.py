"""CLI subcommand (`tp job`) for background jobs and flock-based shared resource locking."""
from __future__ import annotations

import argparse
from collections.abc import Mapping, Sequence
import json
from pathlib import Path
import sys
from typing import Any, cast

from . import jobs as J
from .cli_common import Subparsers


def _format_elapsed(seconds: float) -> str:
    if seconds < 10:
        return f"{seconds:.1f}s"
    whole = int(seconds)
    if whole < 60:
        return f"{whole}s"
    mins, secs = divmod(whole, 60)
    if mins < 60:
        return f"{mins}m{secs:02d}s"
    hours, mins = divmod(mins, 60)
    return f"{hours}h{mins:02d}m"


def _format_job_detail(job: Mapping[str, Any]) -> str:
    exit_val = job.get("exit_code")
    lines = [
        f"job_id:   {job.get('job_id')}",
        f"name:     {job.get('name') or '-'}",
        f"pid:      {job.get('pid')}",
        f"lock:     {job.get('lock') or '-'}",
        f"state:    {job.get('state')}",
        f"elapsed:  {_format_elapsed(float(job.get('elapsed_s') or 0.0))}",
        f"exit:     {'-' if exit_val is None else exit_val}",
        f"cwd:      {job.get('cwd') or '-'}",
        f"log_path: {job.get('log_path') or '-'}",
    ]
    if job.get("error"):
        lines.append(f"error:    {job['error']}")
    return "\n".join(lines)


def _format_job_table(items: Sequence[Mapping[str, Any]]) -> str:
    if not items:
        return "(실행 중이거나 최근 종료된 job이 없어요)"
    header = f"{'ID':<22} {'NAME':<16} {'STATE':<12} {'LOCK':<14} {'ELAPSED':>8} {'EXIT':>5}  CWD"
    rows = [header]
    for job in items:
        jid = str(job.get("job_id") or "-")
        name = str(job.get("name") or "-")[:16]
        state = str(job.get("state") or "-")[:12]
        lock = str(job.get("lock") or "-")[:14]
        elapsed = _format_elapsed(float(job.get("elapsed_s") or 0.0))
        exit_val = job.get("exit_code")
        exit_str = "-" if exit_val is None else str(exit_val)
        cwd = str(job.get("cwd") or "-")
        rows.append(f"{jid:<22} {name:<16} {state:<12} {lock:<14} {elapsed:>8} {exit_str:>5}  {cwd}")
    return "\n".join(rows)


def cmd_job(a: argparse.Namespace) -> None:
    op = str(a.op)
    try:
        if op == "run":
            cmd = cast(list[str], a.cmd)
            meta = J.start_job(
                cmd,
                name=cast(str | None, a.name),
                lock=cast(str | None, a.lock),
                wait_lock=cast(float | None, a.wait_lock),
                timeout=cast(float | None, a.timeout),
                cwd=cast(Path | None, a.cwd),
            )
            if a.json:
                print(json.dumps(meta, ensure_ascii=False, indent=2))
            else:
                print(_format_job_detail(meta))
            return

        if op == "wait":
            tail_n = cast(int | None, a.tail)
            if tail_n is not None and tail_n < 0:
                raise J.JobError("--tail은 0 이상이어야 해요")
            job, timed_out = J.wait_job(
                str(a.target),
                timeout=cast(float | None, a.timeout),
            )
            if tail_n is not None:
                text = J.read_log_tail(str(job["log_path"]), tail=tail_n)
                if text:
                    sys.stdout.write(text)
                    sys.stdout.flush()
            if timed_out:
                print(
                    f"대기 시간 초과 ({a.timeout}s): {job['job_id']} (state={job['state']})",
                    file=sys.stderr,
                )
                sys.exit(J.LOCK_TIMEOUT_EXIT_CODE)
            exit_code = job.get("exit_code")
            sys.exit(int(exit_code) if isinstance(exit_code, int) else 1)

        if op == "logs":
            tail_n = cast(int | None, a.tail)
            if tail_n is not None and tail_n < 0:
                raise J.JobError("--tail은 0 이상이어야 해요")
            try:
                J.stream_logs(
                    str(a.target),
                    tail=tail_n,
                    follow=bool(a.follow),
                )
            except KeyboardInterrupt:
                sys.exit(130)
            return

        if op == "status":
            target = cast(str | None, a.target)
            if target:
                job = J.resolve_job(target)
                if a.json:
                    print(json.dumps(job, ensure_ascii=False, indent=2))
                else:
                    print(_format_job_detail(job))
                return
            items = J.list_jobs(include_all=bool(a.all))
            if a.json:
                print(json.dumps(items, ensure_ascii=False, indent=2))
            else:
                print(_format_job_table(items))
            return

        if op == "stop":
            job = J.stop_job(str(a.target))
            if a.json:
                print(json.dumps(job, ensure_ascii=False, indent=2))
            else:
                print(f"{job['job_id']} ({job.get('name') or '-'}): {job['state']} (exit={job.get('exit_code')})")
            return
    except J.JobError as exc:
        print(str(exc), file=sys.stderr)
        sys.exit(1)


def register(sp: Subparsers) -> None:
    jp = sp.add_parser(
        "job",
        help="run, monitor, and serialize background jobs with flock locks (run, wait, logs, status, stop)",
    )
    jsp = jp.add_subparsers(dest="op", required=True)

    jr = jsp.add_parser("run", help="start a detached background job (optionally serialized by --lock)")
    jr.add_argument("--name", help="human-friendly job name")
    jr.add_argument("--lock", help="shared resource lock key (serialized via flock)")
    jr.add_argument("--wait-lock", type=float, help="max seconds to wait for --lock (exit 124 on timeout)")
    jr.add_argument("--timeout", type=float, help="max seconds for the command to run after acquiring lock")
    jr.add_argument("--cwd", type=Path, help="working directory for the job (default: current directory)")
    jr.add_argument("--json", action="store_true", help="output job metadata as JSON")
    jr.add_argument("cmd", nargs=argparse.REMAINDER, help="command to run (prefix with --)")
    jr.set_defaults(fn=cmd_job)

    jw = jsp.add_parser("wait", help="wait for a job to finish and return its exit code")
    jw.add_argument("target", metavar="id|name", help="job ID or name")
    jw.add_argument("--timeout", type=float, help="max seconds to wait before returning 124")
    jw.add_argument("--tail", type=int, help="print the last N log lines after completion")
    jw.set_defaults(fn=cmd_job)

    jl = jsp.add_parser("logs", help="show or follow combined stdout/stderr logs for a job")
    jl.add_argument("target", metavar="id|name", help="job ID or name")
    jl.add_argument("--tail", type=int, help="show only the last N lines")
    jl.add_argument("--follow", "-f", action="store_true", help="follow log output until the job finishes")
    jl.set_defaults(fn=cmd_job)

    js = jsp.add_parser("status", help="list active and recently finished jobs, or inspect one job")
    js.add_argument("target", metavar="id|name", nargs="?", help="optional job ID or name")
    js.add_argument("--all", action="store_true", help="show all non-expired jobs (not just recent)")
    js.add_argument("--json", action="store_true", help="output as JSON")
    js.set_defaults(fn=cmd_job)

    jst = jsp.add_parser("stop", help="stop a running or lock-waiting job (SIGTERM -> 5s -> SIGKILL)")
    jst.add_argument("target", metavar="id|name", help="job ID or name")
    jst.add_argument("--json", action="store_true", help="output stopped job metadata as JSON")
    jst.set_defaults(fn=cmd_job)
