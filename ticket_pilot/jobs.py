"""Background job execution, log streaming, and deadlock-free flock resource locking.

State lives purely on disk under `<DATA>/jobs/{meta,logs,locks}/` (no SQLite writes, avoiding DB
lock contention). Each job is supervised by a detached wrapper process (`start_new_session=True`)
that acquires an optional `fcntl.flock(LOCK_EX)` lock before spawning the target command in its own
process group (inside the wrapper's session) while inheriting the lock descriptor. If the job's
processes crash or are `SIGKILL`'d, the OS kernel immediately releases `flock` once every process
using the resource exits, preventing cross-agent deadlocks without breaking mutual exclusion.
"""
from __future__ import annotations

import argparse
import codecs
from collections import deque
from collections.abc import Callable, Mapping, Sequence
from datetime import datetime, timezone
import errno
import fcntl
import hashlib
import json
import os
from pathlib import Path
import re
import signal
import subprocess
import sys
import tempfile
import time
from typing import Any, TextIO, cast
import uuid

from .runtime import DATA, ROOT

JOBS_DIR: Path = DATA / "jobs"
RETENTION_SECONDS: float = 24 * 3600
TERM_GRACE: float = 5.0
DEFAULT_STATUS_RECENT_LIMIT: int = 20
LOCK_TIMEOUT_EXIT_CODE: int = 124

# Match devserver.SECRET_ENV so background jobs cannot inspect dashboard/agent credentials.
SECRET_ENV: frozenset[str] = frozenset({
    "ASANA_PAT",
    "GITHUB_TOKEN",
    "GH_TOKEN",
    "TP_DB",
    "TP_PORT",
    "TP_HOST",
    "CLAUDE_CODE_OAUTH_TOKEN",
    "ANTHROPIC_API_KEY",
})

ACTIVE_STATES: frozenset[str] = frozenset({"waiting_lock", "running"})
TERMINAL_STATES: frozenset[str] = frozenset({"completed", "failed", "timeout", "stopped"})

_SAFE_JOB_ID_RE = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._-]{0,127}$")
_SPAWNED_PROCS: dict[int, subprocess.Popen[bytes]] = {}


class JobError(RuntimeError):
    """Raised on invalid job arguments, missing jobs, or spawn/termination failures."""


class _StopRequested(BaseException):
    """Internal control-flow signal raised by the wrapper's SIGTERM/SIGINT handler."""


def jobs_root(base: Path | None = None) -> Path:
    if base is not None:
        return base
    env_dir = os.environ.get("TP_JOBS_DIR", "").strip()
    if env_dir:
        return Path(env_dir)
    return JOBS_DIR


def _meta_dir(root: Path) -> Path:
    return root / "meta"


def _logs_dir(root: Path) -> Path:
    return root / "logs"


def _locks_dir(root: Path) -> Path:
    return root / "locks"


def _ensure_dirs(root: Path) -> None:
    _meta_dir(root).mkdir(parents=True, exist_ok=True)
    _logs_dir(root).mkdir(parents=True, exist_ok=True)
    _locks_dir(root).mkdir(parents=True, exist_ok=True)


def _now_ts() -> float:
    return time.time()


def _ts_to_iso(ts: float) -> str:
    return datetime.fromtimestamp(ts, tz=timezone.utc).strftime("%Y-%m-%dT%H:%M:%S.%fZ")


def _iso_to_ts(value: str | None) -> float | None:
    if not value:
        return None
    try:
        return datetime.fromisoformat(value.replace("Z", "+00:00")).timestamp()
    except ValueError:
        return None


def lock_slug(key: str) -> str:
    cleaned = key.strip()
    if not cleaned:
        raise JobError("--lock 키는 비어 있을 수 없어요")
    prefix = re.sub(r"[^a-z0-9]+", "-", cleaned.lower()).strip("-")[:32] or "lock"
    digest = hashlib.sha256(cleaned.encode("utf-8")).hexdigest()[:12]
    return f"{prefix}-{digest}"


def sanitize_env(env: Mapping[str, str] | None = None) -> dict[str, str]:
    source = os.environ if env is None else env
    return {k: v for k, v in source.items() if k not in SECRET_ENV}


def _meta_path(root: Path, job_id: str) -> Path:
    return _meta_dir(root) / f"{job_id}.json"


def _atomic_write_json(path: Path, payload: Mapping[str, Any]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    fd, tmp_name = tempfile.mkstemp(prefix=f".{path.stem}.", suffix=".tmp", dir=str(path.parent))
    tmp_path = Path(tmp_name)
    try:
        with os.fdopen(fd, "w", encoding="utf-8") as fh:
            json.dump(payload, fh, ensure_ascii=False, indent=2)
            fh.write("\n")
            fh.flush()
            os.fsync(fh.fileno())
        os.replace(tmp_path, path)
    finally:
        tmp_path.unlink(missing_ok=True)


def _read_meta_file(path: Path) -> dict[str, Any] | None:
    try:
        raw = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return None
    if not isinstance(raw, dict):
        return None
    return cast(dict[str, Any], raw)


def _reap_if_child(pid: int) -> int | None:
    """Reap a direct child process (e.g. inside unit tests) and return POSIX exit code if exited."""
    tracked = _SPAWNED_PROCS.get(pid)
    if tracked is not None:
        rc = tracked.poll()
        if rc is None:
            return None
        _SPAWNED_PROCS.pop(pid, None)
        return 128 + (-rc) if rc < 0 else rc
    try:
        waited_pid, status = os.waitpid(pid, os.WNOHANG)
    except ChildProcessError:
        return None
    if waited_pid == 0:
        return None
    code = os.waitstatus_to_exitcode(status)
    return 128 + (-code) if code < 0 else code


def _prune_spawned_procs() -> None:
    for pid, proc in list(_SPAWNED_PROCS.items()):
        if proc.poll() is not None:
            _SPAWNED_PROCS.pop(pid, None)


def _in_session(pid: int, session: int) -> bool:
    if pid <= 0 or session <= 0:
        return False
    try:
        return os.getsid(pid) == session
    except (PermissionError, ProcessLookupError, OSError):
        return False


def _session_members(session: int) -> dict[int, int]:
    """Return live non-zombie `{pid: pgid}` for processes belonging to `session`."""
    if session <= 0:
        return {}
    proc_root = Path("/proc")
    if (proc_root / "self" / "stat").is_file():
        members: dict[int, int] = {}
        for entry in proc_root.iterdir():
            if not entry.name.isdigit():
                continue
            try:
                stat_text = (entry / "stat").read_text(encoding="utf-8", errors="replace")
            except (FileNotFoundError, PermissionError, ProcessLookupError, OSError):
                continue
            rparen = stat_text.rfind(")")
            if rparen == -1:
                continue
            fields = stat_text[rparen + 1 :].split()
            if len(fields) < 4 or fields[0] == "Z":
                continue
            try:
                pgid = int(fields[2])
                sid = int(fields[3])
            except ValueError:
                continue
            if sid == session:
                member_pid = int(entry.name)
                if member_pid > 0 and pgid > 0:
                    members[member_pid] = pgid
        return members

    try:
        proc = subprocess.run(
            ["ps", "-A", "-o", "pid=,pgid=,stat="],
            capture_output=True,
            text=True,
            timeout=5,
            check=False,
        )
    except (OSError, subprocess.SubprocessError):
        return {}
    members = {}
    for row in proc.stdout.splitlines():
        parts = row.split()
        if len(parts) < 3 or parts[2].startswith("Z"):
            continue
        if not (parts[0].isdigit() and parts[1].isdigit()):
            continue
        pid = int(parts[0])
        pgid = int(parts[1])
        if pid <= 0 or pgid <= 0:
            continue
        if _in_session(pid, session):
            members[pid] = pgid
    return members


def _wrapper_pid_state(pid: int, job_id: str) -> tuple[bool, bool, int | None]:
    """Return `(is_our_wrapper_alive, pid_belongs_to_other_process, reaped_exit_code)`."""
    reaped = _reap_if_child(pid)
    if reaped is not None:
        return False, False, reaped
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False, False, None
    except PermissionError:
        return False, True, None

    proc_dir = Path("/proc") / str(pid)
    if proc_dir.is_dir():
        try:
            stat_text = (proc_dir / "stat").read_text(encoding="utf-8", errors="replace")
            rparen = stat_text.rfind(")")
            if rparen != -1:
                state_fields = stat_text[rparen + 1 :].split()
                if state_fields and state_fields[0] == "Z":
                    return False, False, None
            cmdline = (proc_dir / "cmdline").read_bytes().replace(b"\x00", b" ").decode("utf-8", errors="replace").strip()
        except (FileNotFoundError, PermissionError, ProcessLookupError, OSError):
            return False, False, None
        if not cmdline:
            return False, False, None
        if job_id in cmdline:
            return True, False, None
        return False, True, None

    try:
        proc = subprocess.run(
            ["ps", "-ww", "-p", str(pid), "-o", "stat=,args="],
            capture_output=True,
            text=True,
            timeout=5,
            check=False,
        )
    except (OSError, subprocess.SubprocessError):
        return True, False, None
    line = proc.stdout.strip()
    if proc.returncode != 0 or not line:
        return False, False, None
    parts = line.split(None, 1)
    stat = parts[0]
    args = parts[1].strip() if len(parts) > 1 else ""
    if stat.startswith("Z"):
        return False, False, None
    if job_id in args:
        return True, False, None
    if not args or "E" in stat:
        return False, False, None
    return False, True, None


def _is_job_alive(meta: Mapping[str, Any]) -> tuple[bool, int | None]:
    """Return `(alive, reaped_exit_code)` checking both the wrapper and any orphaned child session members."""
    pid = meta.get("pid")
    job_id = str(meta.get("job_id") or "")
    if not isinstance(pid, int) or pid <= 0 or not job_id:
        return False, None
    wrapper_alive, pid_recycled, reaped = _wrapper_pid_state(pid, job_id)
    if wrapper_alive:
        return True, None
    if pid_recycled:
        return False, None
    # Wrapper exited or was SIGKILL'd; keep treating the job as alive while non-zombie processes
    # still remain in the job's session (they still hold the inherited flock).
    members = _session_members(pid)
    if members and pid not in members:
        return True, reaped
    return False, reaped


def _reconcile_job(root: Path, meta: dict[str, Any]) -> dict[str, Any]:
    """If an active job's processes exited unexpectedly (e.g. SIGKILL), mark it failed."""
    state = str(meta.get("state") or "")
    if state not in ACTIVE_STATES:
        return meta
    job_id = str(meta.get("job_id") or "")
    alive, reaped_code = _is_job_alive(meta)
    if alive:
        return meta
    # Re-read once in case the wrapper wrote its terminal state right before exiting.
    path = _meta_path(root, job_id)
    latest = _read_meta_file(path)
    if latest is not None and str(latest.get("state") or "") in TERMINAL_STATES:
        return latest
    base_meta = latest if latest is not None else dict(meta)
    # Re-check with latest metadata in case child_pid was recorded right before wrapper died.
    if latest is not None and latest.get("child_pid") != meta.get("child_pid"):
        alive_again, _ = _is_job_alive(latest)
        if alive_again:
            return latest
    updated = dict(base_meta)
    updated["state"] = "failed"
    updated["exit_code"] = reaped_code if reaped_code is not None else 137
    updated["finished_at"] = updated.get("finished_at") or _ts_to_iso(_now_ts())
    updated["error"] = updated.get("error") or "process exited unexpectedly"
    try:
        _atomic_write_json(path, updated)
    except OSError:
        pass
    return updated


def _with_elapsed(meta: Mapping[str, Any], *, now_ts: float | None = None) -> dict[str, Any]:
    out = dict(meta)
    start_ts = _iso_to_ts(cast(str | None, out.get("started_at"))) or _iso_to_ts(
        cast(str | None, out.get("created_at"))
    )
    end_ts = _iso_to_ts(cast(str | None, out.get("finished_at")))
    if start_ts is None:
        out["elapsed_s"] = 0.0
    else:
        ref_end = end_ts if end_ts is not None else (now_ts if now_ts is not None else _now_ts())
        out["elapsed_s"] = round(max(0.0, ref_end - start_ts), 3)
    return out


def cleanup_expired_jobs(
    base: Path | None = None,
    *,
    now_ts: float | None = None,
    max_age_s: float = RETENTION_SECONDS,
) -> int:
    """Delete finished job metadata and logs older than `max_age_s`. Never unlinks lock files."""
    root = jobs_root(base)
    meta_dir = _meta_dir(root)
    logs_dir = _logs_dir(root)
    if not meta_dir.is_dir():
        return 0
    ref_now = _now_ts() if now_ts is None else now_ts
    removed = 0
    live_ids: set[str] = set()
    for path in list(meta_dir.iterdir()):
        if path.name.endswith(".tmp"):
            try:
                if ref_now - path.stat().st_mtime > 3600:
                    path.unlink(missing_ok=True)
            except OSError:
                pass
            continue
        if path.suffix != ".json":
            continue
        meta = _read_meta_file(path)
        if meta is None:
            try:
                if ref_now - path.stat().st_mtime > max_age_s:
                    path.unlink(missing_ok=True)
                    removed += 1
            except OSError:
                pass
            continue
        job_id = str(meta.get("job_id") or path.stem)
        state = str(meta.get("state") or "")
        if state in ACTIVE_STATES:
            meta = _reconcile_job(root, meta)
            state = str(meta.get("state") or "")
        if state not in TERMINAL_STATES:
            live_ids.add(job_id)
            continue
        finished_ts = _iso_to_ts(cast(str | None, meta.get("finished_at"))) or _iso_to_ts(
            cast(str | None, meta.get("created_at"))
        )
        if finished_ts is None:
            try:
                finished_ts = path.stat().st_mtime
            except OSError:
                live_ids.add(job_id)
                continue
        if ref_now - finished_ts > max_age_s:
            path.unlink(missing_ok=True)
            log_path_str = cast(str | None, meta.get("log_path"))
            if log_path_str:
                Path(log_path_str).unlink(missing_ok=True)
            (logs_dir / f"{job_id}.log").unlink(missing_ok=True)
            removed += 1
        else:
            live_ids.add(job_id)
    if logs_dir.is_dir():
        for log_file in list(logs_dir.glob("*.log")):
            if log_file.stem in live_ids:
                continue
            if (_meta_dir(root) / f"{log_file.stem}.json").exists():
                continue
            try:
                if ref_now - log_file.stat().st_mtime > max_age_s:
                    log_file.unlink(missing_ok=True)
            except OSError:
                pass
    return removed


def _load_all_jobs(root: Path, *, reconcile: bool = True) -> list[dict[str, Any]]:
    meta_dir = _meta_dir(root)
    if not meta_dir.is_dir():
        return []
    out: list[dict[str, Any]] = []
    for path in meta_dir.glob("*.json"):
        meta = _read_meta_file(path)
        if meta is None or not meta.get("job_id"):
            continue
        if reconcile:
            meta = _reconcile_job(root, meta)
        out.append(meta)
    return out


def _sort_jobs(jobs: list[dict[str, Any]]) -> list[dict[str, Any]]:
    def key(item: dict[str, Any]) -> tuple[int, float]:
        state = str(item.get("state") or "")
        rank = 0 if state == "running" else (1 if state == "waiting_lock" else 2)
        created = _iso_to_ts(cast(str | None, item.get("created_at"))) or 0.0
        return (rank, -created)

    return sorted(jobs, key=key)


def list_jobs(
    *,
    base: Path | None = None,
    include_all: bool = False,
    recent_limit: int = DEFAULT_STATUS_RECENT_LIMIT,
    cleanup: bool = True,
) -> list[dict[str, Any]]:
    root = jobs_root(base)
    if cleanup:
        cleanup_expired_jobs(root)
    now_ts = _now_ts()
    ordered = _sort_jobs(_load_all_jobs(root, reconcile=True))
    if include_all:
        return [_with_elapsed(j, now_ts=now_ts) for j in ordered]
    active = [j for j in ordered if str(j.get("state") or "") in ACTIVE_STATES]
    finished = [j for j in ordered if str(j.get("state") or "") not in ACTIVE_STATES][:recent_limit]
    return [_with_elapsed(j, now_ts=now_ts) for j in [*active, *finished]]


def resolve_job(target: str, *, base: Path | None = None) -> dict[str, Any]:
    """Find a job by exact `job_id` or by `name` (preferring active, then most recent)."""
    needle = target.strip()
    if not needle:
        raise JobError("job ID 또는 이름을 입력해주세요")
    root = jobs_root(base)
    if _SAFE_JOB_ID_RE.fullmatch(needle) and ".." not in needle:
        direct = _read_meta_file(_meta_path(root, needle))
        if direct is not None and direct.get("job_id") == needle:
            return _with_elapsed(_reconcile_job(root, direct))
    matches = [j for j in _load_all_jobs(root, reconcile=True) if j.get("name") == needle]
    if not matches:
        raise JobError(f"job을 찾을 수 없어요: {needle}")
    ordered = _sort_jobs(matches)
    return _with_elapsed(ordered[0])


def _norm_dir(path: Path | str) -> str:
    resolved = os.path.realpath(str(path))
    return "/" if resolved == "/" else resolved.rstrip("/")


def active_jobs_in(path: Path | str, *, base: Path | None = None) -> list[dict[str, Any]]:
    """Return active (`running` or `waiting_lock`) jobs whose cwd is `path` or a subdirectory of it."""
    target = _norm_dir(path)
    if not target:
        return []
    root = jobs_root(base)
    active: list[dict[str, Any]] = []
    for job in _load_all_jobs(root, reconcile=True):
        if str(job.get("state") or "") not in ACTIVE_STATES:
            continue
        raw_cwd = str(job.get("cwd") or "")
        if not raw_cwd:
            continue
        job_cwd = _norm_dir(raw_cwd)
        if target == "/" or job_cwd == target or job_cwd.startswith(target + "/"):
            active.append(_with_elapsed(job))
    return _sort_jobs(active)


def _new_job_id() -> str:
    stamp = datetime.now(timezone.utc).strftime("%Y%m%d-%H%M%S")
    return f"{stamp}-{uuid.uuid4().hex[:6]}"


def _normalize_cmd(cmd: Sequence[str]) -> list[str]:
    items = list(cmd)
    if items and items[0] == "--":
        items = items[1:]
    if not items:
        raise JobError("실행할 명령을 입력해주세요 (예: tp job run -- <cmd...>)")
    return items


def start_job(
    cmd: Sequence[str],
    *,
    name: str | None = None,
    lock: str | None = None,
    wait_lock: float | None = None,
    timeout: float | None = None,
    cwd: Path | str | None = None,
    base: Path | None = None,
    env: Mapping[str, str] | None = None,
) -> dict[str, Any]:
    """Spawn a detached background job wrapper and return its initial metadata immediately."""
    command = _normalize_cmd(cmd)
    if wait_lock is not None and wait_lock < 0:
        raise JobError("--wait-lock은 0 이상이어야 해요")
    if timeout is not None and timeout <= 0:
        raise JobError("--timeout은 0보다 커야 해요")

    clean_name: str | None = None
    if name is not None:
        clean_name = name.strip()
        if not clean_name:
            raise JobError("--name은 비어 있을 수 없어요")

    clean_lock: str | None = None
    lock_file: str | None = None
    root = jobs_root(base)
    _ensure_dirs(root)
    cleanup_expired_jobs(root)

    if lock is not None:
        clean_lock = lock.strip()
        if not clean_lock:
            raise JobError("--lock 키는 비어 있을 수 없어요")
        lock_file = str(_locks_dir(root) / f"{lock_slug(clean_lock)}.lock")

    work_dir = Path(cwd).resolve() if cwd is not None else Path.cwd().resolve()
    if not work_dir.is_dir():
        raise JobError(f"작업 디렉터리가 존재하지 않아요: {work_dir}")

    job_id = _new_job_id()
    log_path = _logs_dir(root) / f"{job_id}.log"
    log_path.touch()

    child_env = sanitize_env(env)
    spec = {
        "job_id": job_id,
        "name": clean_name,
        "cmd": command,
        "cwd": str(work_dir),
        "lock": clean_lock,
        "lock_file": lock_file,
        "log_path": str(log_path),
        "wait_lock": wait_lock,
        "timeout": timeout,
        "created_at": _ts_to_iso(_now_ts()),
        "env": child_env,
    }

    wrapper_env = dict(child_env)
    root_str = str(ROOT)
    orig_pp = child_env.get("PYTHONPATH")
    if orig_pp is None:
        wrapper_env["PYTHONPATH"] = root_str
    elif root_str not in orig_pp.split(os.pathsep):
        wrapper_env["PYTHONPATH"] = f"{root_str}{os.pathsep}{orig_pp}"

    r_fd, w_fd = os.pipe()
    os.set_inheritable(w_fd, True)
    proc: subprocess.Popen[bytes] | None = None
    try:
        proc = subprocess.Popen(
            [
                sys.executable,
                "-P",
                "-m",
                "ticket_pilot.jobs",
                "--jobs-dir",
                str(root),
                "--job-id",
                job_id,
                "--ready-fd",
                str(w_fd),
            ],
            cwd=str(work_dir),
            stdin=subprocess.PIPE,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.PIPE,
            env=wrapper_env,
            start_new_session=True,
            pass_fds=(w_fd,),
            close_fds=True,
        )
    except OSError as exc:
        os.close(r_fd)
        os.close(w_fd)
        raise JobError(f"백그라운드 작업 시작에 실패했어요: {exc}") from exc

    os.close(w_fd)
    assert proc.stdin is not None
    try:
        proc.stdin.write(json.dumps(spec, ensure_ascii=False).encode("utf-8"))
        proc.stdin.close()
    except OSError:
        pass

    chunks: list[bytes] = []
    try:
        while True:
            chunk = os.read(r_fd, 4096)
            if not chunk:
                break
            chunks.append(chunk)
    finally:
        os.close(r_fd)

    ready_text = b"".join(chunks).decode("utf-8", errors="replace").strip()
    initial_meta: dict[str, Any] | None = None
    if ready_text:
        try:
            parsed: object = json.loads(ready_text)
            if isinstance(parsed, dict):
                parsed_dict = cast(dict[str, Any], parsed)
                if parsed_dict.get("job_id") == job_id:
                    initial_meta = parsed_dict
        except ValueError:
            initial_meta = None

    if initial_meta is None:
        err_text = ""
        if proc.stderr is not None:
            try:
                err_text = proc.stderr.read().decode("utf-8", errors="replace").strip()
            finally:
                proc.stderr.close()
        raise JobError(f"백그라운드 작업 초기화에 실패했어요: {err_text or 'wrapper exited before ready'}")

    if proc.stderr is not None:
        proc.stderr.close()
    _prune_spawned_procs()
    _SPAWNED_PROCS[proc.pid] = proc
    return _with_elapsed(initial_meta)


def read_log_tail(log_path: Path | str, tail: int | None = None) -> str:
    path = Path(log_path)
    if not path.is_file():
        return ""
    if tail is not None:
        if tail <= 0:
            return ""
        with path.open("r", encoding="utf-8", errors="replace") as fh:
            return "".join(deque(fh, maxlen=tail))
    return path.read_text(encoding="utf-8", errors="replace")


def _refresh_job_or_reconcile(root: Path, job: dict[str, Any]) -> dict[str, Any]:
    job_id = str(job["job_id"])
    latest = _read_meta_file(_meta_path(root, job_id))
    if latest is not None:
        return _reconcile_job(root, latest)
    # Meta file disappeared while active; stop spinning once the process is no longer alive.
    alive, reaped_code = _is_job_alive(job)
    if alive:
        return job
    gone = dict(job)
    gone["state"] = "failed"
    gone["exit_code"] = reaped_code if reaped_code is not None else 1
    gone["finished_at"] = gone.get("finished_at") or _ts_to_iso(_now_ts())
    gone["error"] = gone.get("error") or "job metadata missing"
    return gone


def stream_logs(
    target: str,
    *,
    tail: int | None = None,
    follow: bool = False,
    base: Path | None = None,
    out: TextIO | None = None,
) -> dict[str, Any]:
    """Write job logs to `out` (default stdout), optionally tailing and/or following until exit."""
    stream = sys.stdout if out is None else out
    root = jobs_root(base)
    job = resolve_job(target, base=root)
    log_path = Path(str(job["log_path"]))

    if not follow:
        text = read_log_tail(log_path, tail=tail)
        if text:
            stream.write(text)
            stream.flush()
        return job

    pos = 0
    if log_path.is_file():
        with log_path.open("rb") as fh:
            raw_initial = fh.read()
            pos = fh.tell()
        if raw_initial:
            decoded = raw_initial.decode("utf-8", errors="replace")
            if tail is not None:
                initial = "" if tail <= 0 else "".join(decoded.splitlines(keepends=True)[-tail:])
            else:
                initial = decoded
            if initial:
                stream.write(initial)
                stream.flush()

    decoder = codecs.getincrementaldecoder("utf-8")("replace")
    delay = 0.02
    while True:
        wrote = False
        if log_path.is_file():
            try:
                with log_path.open("rb") as fh:
                    fh.seek(pos)
                    data = fh.read()
                    pos = fh.tell()
            except OSError:
                data = b""
            if data:
                stream.write(decoder.decode(data))
                stream.flush()
                wrote = True
                delay = 0.02
        job = _refresh_job_or_reconcile(root, job)
        if str(job.get("state") or "") in TERMINAL_STATES:
            if log_path.is_file():
                try:
                    with log_path.open("rb") as fh:
                        fh.seek(pos)
                        rest = fh.read()
                except OSError:
                    rest = b""
                if rest:
                    stream.write(decoder.decode(rest))
            tail_flush = decoder.decode(b"", final=True)
            if tail_flush:
                stream.write(tail_flush)
            stream.flush()
            return _with_elapsed(job)
        if not wrote:
            time.sleep(delay)
            delay = min(delay * 1.5, 0.1)


def wait_job(
    target: str,
    *,
    timeout: float | None = None,
    base: Path | None = None,
) -> tuple[dict[str, Any], bool]:
    """Wait until `target` finishes. Returns `(job_meta, timed_out)`."""
    if timeout is not None and timeout < 0:
        raise JobError("--timeout은 0 이상이어야 해요")
    root = jobs_root(base)
    job = resolve_job(target, base=root)
    deadline = None if timeout is None else (time.monotonic() + timeout)
    delay = 0.02
    while True:
        job = _refresh_job_or_reconcile(root, job)
        if str(job.get("state") or "") in TERMINAL_STATES:
            return _with_elapsed(job), False
        if deadline is not None:
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                return _with_elapsed(job), True
            time.sleep(min(delay, remaining))
        else:
            time.sleep(delay)
        delay = min(delay * 1.5, 0.1)


def _signal_groups(session: int, groups: set[int], sig: int) -> None:
    for group in sorted(groups):
        if group <= 0:
            continue
        try:
            os.killpg(group, sig)
        except ProcessLookupError:
            pass
        except PermissionError:
            if group in set(_session_members(session).values()):
                raise


def stop_job(
    target: str,
    *,
    base: Path | None = None,
    grace: float | None = None,
) -> dict[str, Any]:
    """Terminate a job's process group(s): SIGTERM -> grace period (default 5s) -> SIGKILL."""
    root = jobs_root(base)
    job = resolve_job(target, base=root)
    job_id = str(job["job_id"])
    if str(job.get("state") or "") in TERMINAL_STATES:
        return job

    pid = job.get("pid")
    if not isinstance(pid, int) or pid <= 0:
        return _with_elapsed(_reconcile_job(root, job))

    alive, _ = _is_job_alive(job)
    if not alive:
        return _with_elapsed(_reconcile_job(root, job))

    grace_s = TERM_GRACE if grace is None else max(0.0, grace)

    for sig, wait_s in ((signal.SIGTERM, grace_s), (signal.SIGKILL, 5.0)):
        members = _session_members(pid)
        groups = set(members.values())
        if not groups:
            break
        _signal_groups(pid, groups, sig)
        deadline = time.monotonic() + wait_s
        delay = 0.02
        while True:
            _reap_if_child(pid)
            live_members = _session_members(pid)
            if not live_members:
                break
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                break
            time.sleep(min(delay, remaining))
            delay = min(delay * 1.5, 0.1)
        _reap_if_child(pid)
        if not _session_members(pid):
            break

    path = _meta_path(root, job_id)
    latest = _read_meta_file(path) or dict(job)
    if str(latest.get("state") or "") not in TERMINAL_STATES:
        updated = dict(latest)
        updated["state"] = "stopped"
        updated["exit_code"] = 137
        updated["finished_at"] = _ts_to_iso(_now_ts())
        _atomic_write_json(path, updated)
        return _with_elapsed(updated)
    return _with_elapsed(latest)


def _pgid_has_members(session: int, pgid: int) -> bool:
    return any(g == pgid for g in _session_members(session).values())


def _terminate_child_group(child: subprocess.Popen[Any], session_pid: int, grace_s: float) -> int:
    """Terminate a child process group (SIGTERM -> grace -> SIGKILL) until every member exits."""
    rc: int | None = child.poll()
    for sig, wait_s in ((signal.SIGTERM, max(0.0, grace_s)), (signal.SIGKILL, 5.0)):
        try:
            os.killpg(child.pid, sig)
        except ProcessLookupError:
            pass
        except PermissionError:
            if child.poll() is None:
                try:
                    child.kill()
                except OSError:
                    pass
        deadline = time.monotonic() + wait_s
        delay = 0.02
        while True:
            if rc is None:
                rc = child.poll()
            if rc is not None and not _pgid_has_members(session_pid, child.pid):
                return 128 + (-rc) if rc < 0 else rc
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                break
            time.sleep(min(delay, remaining))
            delay = min(delay * 1.5, 0.1)
    if rc is None:
        rc = child.poll()
    if rc is None:
        return 137
    return 128 + (-rc) if rc < 0 else rc


def _acquire_lock(
    lock_fd: int,
    wait_lock: float | None,
    *,
    is_stop_requested: Callable[[], bool],
    set_in_flock: Callable[[bool], None],
) -> bool:
    """Acquire an exclusive flock. Returns True if acquired, False on wait-lock timeout."""
    if wait_lock is None:
        set_in_flock(True)
        try:
            if is_stop_requested():
                raise _StopRequested
            fcntl.flock(lock_fd, fcntl.LOCK_EX)
            return True
        finally:
            set_in_flock(False)

    deadline = time.monotonic() + wait_lock
    delay = 0.02
    while True:
        if is_stop_requested():
            raise _StopRequested
        try:
            fcntl.flock(lock_fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
            return True
        except OSError as exc:
            if exc.errno not in (errno.EAGAIN, errno.EACCES, errno.EWOULDBLOCK):
                raise
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            return False
        time.sleep(min(delay, remaining))
        delay = min(delay * 1.5, 0.1)


def _append_log(log_path: Path, message: str) -> None:
    try:
        with log_path.open("a", encoding="utf-8") as fh:
            fh.write(message)
            fh.flush()
    except OSError:
        pass


def _signal_ready(ready_fd: int | None, payload: Mapping[str, Any]) -> None:
    if ready_fd is None:
        return
    try:
        data = (json.dumps(payload, ensure_ascii=False) + "\n").encode("utf-8")
        os.write(ready_fd, data)
    except OSError:
        pass
    finally:
        try:
            os.close(ready_fd)
        except OSError:
            pass


def _run_wrapper(jobs_dir: Path, job_id: str, ready_fd: int | None) -> int:
    raw_spec = sys.stdin.read()
    spec = cast(dict[str, Any], json.loads(raw_spec))

    # Detach stdin so child commands never read from the launcher pipe.
    devnull_fd = os.open(os.devnull, os.O_RDONLY)
    try:
        os.dup2(devnull_fd, 0)
    finally:
        os.close(devnull_fd)

    meta_path = _meta_path(jobs_dir, job_id)
    log_path = Path(str(spec["log_path"]))
    lock_key = cast(str | None, spec.get("lock"))
    lock_file = cast(str | None, spec.get("lock_file"))
    wait_lock = cast(float | None, spec.get("wait_lock"))
    timeout = cast(float | None, spec.get("timeout"))
    cmd = cast(list[str], spec["cmd"])
    cwd = str(spec["cwd"])
    spec_env = spec.get("env")
    child_env = sanitize_env(cast(Mapping[str, str], spec_env)) if isinstance(spec_env, dict) else sanitize_env()

    session_pid = os.getpid()
    now_iso = _ts_to_iso(_now_ts())
    meta: dict[str, Any] = {
        "job_id": job_id,
        "name": spec.get("name"),
        "pid": session_pid,
        "pgid": os.getpgrp(),
        "child_pid": None,
        "cmd": cmd,
        "cwd": cwd,
        "lock": lock_key,
        "lock_file": lock_file,
        "log_path": str(log_path),
        "state": "waiting_lock" if lock_file else "running",
        "exit_code": None,
        "created_at": spec.get("created_at") or now_iso,
        "started_at": now_iso,
        "lock_acquired_at": None,
        "finished_at": None,
        "wait_lock": wait_lock,
        "timeout": timeout,
        "error": None,
    }

    stop_requested = False
    in_flock = False
    child_holder: list[subprocess.Popen[Any] | None] = [None]

    def handle_stop(signum: int, _frame: Any) -> None:
        nonlocal stop_requested
        stop_requested = True
        child = child_holder[0]
        if child is not None and child.poll() is None:
            try:
                os.killpg(child.pid, signal.SIGTERM)
            except OSError:
                pass
        if in_flock:
            raise _StopRequested

    signal.signal(signal.SIGTERM, handle_stop)
    signal.signal(signal.SIGINT, handle_stop)

    def set_in_flock(flag: bool) -> None:
        nonlocal in_flock
        in_flock = flag

    lock_fd: int | None = None
    ready_sent = False

    def send_ready_once() -> None:
        nonlocal ready_sent
        if not ready_sent:
            ready_sent = True
            _signal_ready(ready_fd, meta)
            # Detach wrapper stdio once the launcher has been notified so closing the parent pipe cannot SIGPIPE us.
            try:
                dn = os.open(os.devnull, os.O_WRONLY)
                try:
                    os.dup2(dn, 1)
                    os.dup2(dn, 2)
                finally:
                    os.close(dn)
            except OSError:
                pass

    try:
        _atomic_write_json(meta_path, meta)

        if lock_file:
            Path(lock_file).parent.mkdir(parents=True, exist_ok=True)
            lock_fd = os.open(lock_file, os.O_CREAT | os.O_RDWR, 0o644)
            acquired = False
            try:
                fcntl.flock(lock_fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
                acquired = True
            except OSError as exc:
                if exc.errno not in (errno.EAGAIN, errno.EACCES, errno.EWOULDBLOCK):
                    raise

            if acquired:
                meta["state"] = "running"
                meta["lock_acquired_at"] = _ts_to_iso(_now_ts())
                _atomic_write_json(meta_path, meta)
                send_ready_once()
            else:
                send_ready_once()
                if not _acquire_lock(
                    lock_fd,
                    wait_lock,
                    is_stop_requested=lambda: stop_requested,
                    set_in_flock=set_in_flock,
                ):
                    meta["state"] = "timeout"
                    meta["exit_code"] = LOCK_TIMEOUT_EXIT_CODE
                    meta["finished_at"] = _ts_to_iso(_now_ts())
                    meta["error"] = f"timed out waiting for lock '{lock_key}' after {wait_lock}s"
                    _append_log(log_path, f"[tp job] {meta['error']}\n")
                    _atomic_write_json(meta_path, meta)
                    return LOCK_TIMEOUT_EXIT_CODE
                meta["state"] = "running"
                meta["lock_acquired_at"] = _ts_to_iso(_now_ts())
                _atomic_write_json(meta_path, meta)

            try:
                os.ftruncate(lock_fd, 0)
                os.lseek(lock_fd, 0, os.SEEK_SET)
                os.write(lock_fd, f"{job_id} pid={session_pid}\n".encode())
            except OSError:
                pass
        else:
            send_ready_once()

        if stop_requested:
            raise _StopRequested

        pass_fds: tuple[int, ...] = (lock_fd,) if lock_fd is not None else ()
        try:
            with log_path.open("ab") as log_fh:
                child = subprocess.Popen(
                    cmd,
                    cwd=cwd,
                    stdin=subprocess.DEVNULL,
                    stdout=log_fh,
                    stderr=subprocess.STDOUT,
                    env=child_env,
                    process_group=0,
                    pass_fds=pass_fds,
                    close_fds=True,
                )
        except OSError as exc:
            code = 127 if isinstance(exc, FileNotFoundError) else (126 if isinstance(exc, PermissionError) else 1)
            meta["state"] = "failed"
            meta["exit_code"] = code
            meta["finished_at"] = _ts_to_iso(_now_ts())
            meta["error"] = str(exc)
            _append_log(log_path, f"[tp job] failed to start command: {exc}\n")
            _atomic_write_json(meta_path, meta)
            return code

        child_holder[0] = child
        meta["child_pid"] = child.pid
        _atomic_write_json(meta_path, meta)

        deadline = None if timeout is None else (time.monotonic() + timeout)
        timed_out = False
        while True:
            if stop_requested:
                exit_code = _terminate_child_group(child, session_pid, TERM_GRACE)
                break
            rc = child.poll()
            if rc is not None:
                exit_code = 128 + (-rc) if rc < 0 else rc
                break
            if deadline is not None and time.monotonic() >= deadline:
                timed_out = True
                _append_log(log_path, f"\n[tp job] timed out after {timeout}s; terminating process group\n")
                _terminate_child_group(child, session_pid, TERM_GRACE)
                exit_code = LOCK_TIMEOUT_EXIT_CODE
                break
            sleep_for = 0.05
            if deadline is not None:
                sleep_for = max(0.01, min(sleep_for, deadline - time.monotonic()))
            time.sleep(sleep_for)

        if stop_requested:
            meta["state"] = "stopped"
            meta["exit_code"] = exit_code if exit_code != 0 else 143
        elif timed_out:
            meta["state"] = "timeout"
            meta["exit_code"] = LOCK_TIMEOUT_EXIT_CODE
            meta["error"] = f"command timed out after {timeout}s"
        elif exit_code == 0:
            meta["state"] = "completed"
            meta["exit_code"] = 0
        else:
            meta["state"] = "failed"
            meta["exit_code"] = exit_code
        meta["finished_at"] = _ts_to_iso(_now_ts())
        _atomic_write_json(meta_path, meta)
        return int(meta["exit_code"])

    except _StopRequested:
        child = child_holder[0]
        if child is not None:
            _terminate_child_group(child, session_pid, TERM_GRACE)
        meta["state"] = "stopped"
        meta["exit_code"] = 143
        meta["finished_at"] = _ts_to_iso(_now_ts())
        _atomic_write_json(meta_path, meta)
        send_ready_once()
        return 143
    except Exception as exc:  # noqa: BLE001
        meta["state"] = "failed"
        meta["exit_code"] = 1
        meta["finished_at"] = _ts_to_iso(_now_ts())
        meta["error"] = str(exc)
        _append_log(log_path, f"[tp job] wrapper error: {exc}\n")
        _atomic_write_json(meta_path, meta)
        send_ready_once()
        return 1
    finally:
        if lock_fd is not None:
            try:
                fcntl.flock(lock_fd, fcntl.LOCK_UN)
            except OSError:
                pass
            try:
                os.close(lock_fd)
            except OSError:
                pass


def _wrapper_cli(argv: Sequence[str] | None = None) -> int:
    ap = argparse.ArgumentParser(prog="ticket_pilot.jobs")
    ap.add_argument("--jobs-dir", type=Path, required=True)
    ap.add_argument("--job-id", required=True)
    ap.add_argument("--ready-fd", type=int)
    a = ap.parse_args(argv)
    return _run_wrapper(a.jobs_dir, a.job_id, a.ready_fd)


if __name__ == "__main__":
    sys.exit(_wrapper_cli())
