"""External effect Protocol interfaces, ContextVar injection, VirtualClock, and Record/Replay."""
from __future__ import annotations

import json
import subprocess
import time
from collections.abc import Callable, Generator, Mapping, Sequence
from contextlib import contextmanager
from contextvars import ContextVar
from dataclasses import dataclass
from datetime import datetime, timedelta, timezone, tzinfo
from typing import Any, Protocol, cast, runtime_checkable

__all__ = [
    "AgentProcessManager",
    "AsanaClient",
    "Clock",
    "EffectRecorder",
    "EffectReplayer",
    "Effects",
    "GitClient",
    "GitHubClient",
    "NotionClient",
    "RecordedEffect",
    "ReplayMismatchError",
    "SYSTEM_CLOCK",
    "SystemClock",
    "VirtualClock",
    "active_clock",
    "active_effects",
    "use_effects",
]

_PATH_PLACEHOLDER = "<SIM_ROOT>"
_COMPLETED_PROCESS_MARKER = "__completed_process__"


@runtime_checkable
class Clock(Protocol):
    """Wall-clock, monotonic clock, and sleep abstraction."""

    def now_utc(self) -> datetime: ...

    def now(self, tz: tzinfo | None = None) -> datetime: ...

    def now_iso(self) -> str: ...

    def time(self) -> float: ...

    def monotonic(self) -> float: ...

    def sleep(self, seconds: float) -> None: ...


@runtime_checkable
class GitClient(Protocol):
    """Subprocess abstraction for git and local tool invocations."""

    def run(
        self,
        cmd: Sequence[str],
        *,
        cwd: str | None = None,
        timeout: float = 300,
        check: bool = True,
        env: Mapping[str, str] | None = None,
        input: str | None = None,
    ) -> subprocess.CompletedProcess[str]: ...


@runtime_checkable
class GitHubClient(Protocol):
    """GitHub CLI / API abstraction."""

    def token(self) -> str | None: ...

    def run(
        self,
        args: Sequence[str],
        *,
        cwd: str | None = None,
        timeout: float = 180,
        check: bool = True,
        input: str | None = None,
    ) -> subprocess.CompletedProcess[str]: ...

    def api(
        self,
        method: str,
        path: str,
        body: dict[str, Any] | None = None,
        timeout: float = 120,
    ) -> Any: ...

    def json(self, args: Sequence[str], *, cwd: str | None = None) -> Any: ...


@runtime_checkable
class AsanaClient(Protocol):
    """Asana REST API abstraction."""

    def request(
        self,
        method: str,
        path: str,
        params: dict[str, Any] | None = None,
        body: dict[str, Any] | None = None,
    ) -> dict[str, Any]: ...

    def paginate(self, path: str, params: dict[str, Any]) -> list[dict[str, Any]]: ...

    def comments(self, gid: str) -> list[dict[str, Any]]: ...


@runtime_checkable
class NotionClient(Protocol):
    """Notion REST API abstraction."""

    def request(
        self,
        path: str,
        authorization: str,
        body: dict[str, Any] | None = None,
        method: str | None = None,
        capability: str = "콘텐츠 읽기",
    ) -> dict[str, Any]: ...


@runtime_checkable
class AgentProcessManager(Protocol):
    """Worktree and headless agent process lifecycle abstraction."""

    def launch(self, cwd: str, prompt: str, tag: str, **kwargs: Any) -> str: ...

    def agent_state(self, handle: str | None) -> tuple[bool, int | None]: ...

    def started_at(self, handle: str | None) -> float | None: ...

    def window(self, handle: str | None) -> tuple[float | None, float | None]: ...

    def stop(self, handle: str | None, wait_s: float = 5) -> bool: ...

    def last_message(
        self,
        handle: str | None,
        limit: int = 4000,
        *,
        final_only: bool = False,
        end: float | None = None,
    ) -> str: ...

    def worktrees(self, repos: Sequence[tuple[str, str]]) -> list[dict[str, Any]]: ...

    def local_branches(self, repo_path: str) -> list[str]: ...

    def create_worktree(
        self,
        repo: str,
        repo_path: str,
        name: str,
        base: str | None,
        *,
        before_add: Callable[[], Any] | None = None,
    ) -> dict[str, Any]: ...

    def checkout_worktree(
        self,
        repo: str,
        repo_path: str,
        name: str,
        branch: str,
    ) -> dict[str, Any]: ...

    def mark_checkout(self, path: str) -> str: ...

    def owns_checkout(self, path: str, branch: str, checkout_id: str | None) -> bool: ...

    def remove_worktree(self, repo_path: str, path: str, force: bool = False) -> None: ...


class SystemClock:
    """Default wall-clock and monotonic clock implementation."""

    def now_utc(self) -> datetime:
        return datetime.now(timezone.utc)

    def now(self, tz: tzinfo | None = None) -> datetime:
        return datetime.now(tz)

    def now_iso(self) -> str:
        return datetime.now(timezone.utc).isoformat(timespec="seconds")

    def time(self) -> float:
        return time.time()

    def monotonic(self) -> float:
        return time.monotonic()

    def sleep(self, seconds: float) -> None:
        time.sleep(seconds)


SYSTEM_CLOCK: Clock = SystemClock()


class VirtualClock:
    """Deterministic virtual clock for simulations and replay."""

    def __init__(self, initial: datetime, *, monotonic_start: float = 0.0) -> None:
        if initial.tzinfo is None:
            initial = initial.replace(tzinfo=timezone.utc)
        self._now: datetime = initial.astimezone(timezone.utc)
        self._monotonic: float = float(monotonic_start)

    def now_utc(self) -> datetime:
        return self._now

    def now(self, tz: tzinfo | None = None) -> datetime:
        if tz is None:
            return self._now.replace(tzinfo=None)
        return self._now.astimezone(tz)

    def now_iso(self) -> str:
        return self._now.isoformat(timespec="seconds")

    def time(self) -> float:
        return self._now.timestamp()

    def monotonic(self) -> float:
        return self._monotonic

    def sleep(self, seconds: float) -> None:
        self.advance(max(0.0, float(seconds)))

    def advance(self, seconds: float) -> datetime:
        delta = float(seconds)
        if delta < 0:
            raise ValueError("VirtualClock.advance requires non-negative seconds")
        self._now = self._now + timedelta(seconds=delta)
        self._monotonic += delta
        return self._now

    def set(self, dt: datetime) -> None:
        if dt.tzinfo is None:
            dt = dt.replace(tzinfo=timezone.utc)
        target = dt.astimezone(timezone.utc)
        diff = (target - self._now).total_seconds()
        if diff > 0:
            self._monotonic += diff
        self._now = target


@dataclass(frozen=True)
class Effects:
    """Bundle of all external effect interfaces."""

    clock: Clock
    git: GitClient
    github: GitHubClient
    asana: AsanaClient
    notion: NotionClient
    agent: AgentProcessManager
    deterministic: bool = False


_ACTIVE_EFFECTS: ContextVar[Effects | None] = ContextVar("tp_active_effects", default=None)


def active_effects() -> Effects | None:
    """Return the currently bound Effects bundle, or None when running uninjected."""
    return _ACTIVE_EFFECTS.get()


def active_clock() -> Clock:
    """Return the active Clock or the default SystemClock."""
    eff = _ACTIVE_EFFECTS.get()
    return eff.clock if eff is not None else SYSTEM_CLOCK


@contextmanager
def use_effects(effects: Effects | None) -> Generator[Effects | None, None, None]:
    """Bind `effects` for the duration of the with-block; None keeps the current context."""
    if effects is None:
        yield _ACTIVE_EFFECTS.get()
        return
    token = _ACTIVE_EFFECTS.set(effects)
    try:
        yield effects
    finally:
        _ACTIVE_EFFECTS.reset(token)


@dataclass(frozen=True)
class RecordedEffect:
    """Single external effect invocation and its recorded outcome."""

    seq: int
    domain: str
    op: str
    args: dict[str, Any]
    at: str
    ok: bool
    result: Any = None
    error_type: str | None = None
    error_msg: str | None = None
    error_meta: dict[str, Any] | None = None

    def to_dict(self) -> dict[str, Any]:
        return {
            "seq": self.seq,
            "domain": self.domain,
            "op": self.op,
            "args": self.args,
            "at": self.at,
            "ok": self.ok,
            "result": self.result,
            "error_type": self.error_type,
            "error_msg": self.error_msg,
            "error_meta": self.error_meta,
        }

    @classmethod
    def from_dict(cls, data: Mapping[str, Any]) -> RecordedEffect:
        raw_args = data.get("args")
        args_dict: dict[str, Any] = (
            {str(k): v for k, v in cast(Mapping[Any, Any], raw_args).items()}
            if isinstance(raw_args, Mapping)
            else {}
        )
        raw_meta = data.get("error_meta")
        meta_dict: dict[str, Any] | None = (
            {str(k): v for k, v in cast(Mapping[Any, Any], raw_meta).items()}
            if isinstance(raw_meta, Mapping)
            else None
        )
        return cls(
            seq=int(data["seq"]),
            domain=str(data["domain"]),
            op=str(data["op"]),
            args=args_dict,
            at=str(data["at"]),
            ok=bool(data["ok"]),
            result=data.get("result"),
            error_type=str(data["error_type"]) if data.get("error_type") is not None else None,
            error_msg=str(data["error_msg"]) if data.get("error_msg") is not None else None,
            error_meta=meta_dict,
        )


class ReplayMismatchError(RuntimeError):
    """Raised when a replayed run diverges from the recorded external effect trace."""


def _normalize_text(text: str, path_root: str | None) -> str:
    if path_root and path_root in text:
        return text.replace(path_root, _PATH_PLACEHOLDER)
    return text


def _denormalize_text(text: str, path_root: str | None) -> str:
    if path_root and _PATH_PLACEHOLDER in text:
        return text.replace(_PATH_PLACEHOLDER, path_root)
    return text


def _serialize_value(val: Any, path_root: str | None) -> Any:
    if isinstance(val, subprocess.CompletedProcess):
        cp = cast(subprocess.CompletedProcess[Any], val)
        raw_args = cp.args
        args_list: list[Any] = list(cast(Sequence[Any], raw_args)) if isinstance(raw_args, (list, tuple)) else [raw_args]
        return {
            _COMPLETED_PROCESS_MARKER: True,
            "args": [_serialize_value(a, path_root) for a in args_list],
            "returncode": cp.returncode,
            "stdout": _serialize_value(cp.stdout, path_root),
            "stderr": _serialize_value(cp.stderr, path_root),
        }
    if val is None or isinstance(val, (bool, int, float)):
        return val
    if isinstance(val, str):
        return _normalize_text(val, path_root)
    if isinstance(val, (list, tuple)):
        seq_val = cast(Sequence[Any], val)
        return [_serialize_value(item, path_root) for item in seq_val]
    if isinstance(val, Mapping):
        map_val = cast(Mapping[Any, Any], val)
        out: dict[str, Any] = {}
        for k, v in sorted(map_val.items(), key=lambda kv: str(kv[0])):
            out[_normalize_text(str(k), path_root)] = _serialize_value(v, path_root)
        return out
    return _normalize_text(str(val), path_root)


def _deserialize_value(val: Any, path_root: str | None) -> Any:
    if val is None or isinstance(val, (bool, int, float)):
        return val
    if isinstance(val, str):
        return _denormalize_text(val, path_root)
    if isinstance(val, list):
        list_val = cast(list[Any], val)
        return [_deserialize_value(item, path_root) for item in list_val]
    if isinstance(val, dict):
        dict_val = cast(dict[Any, Any], val)
        if dict_val.get(_COMPLETED_PROCESS_MARKER) is True:
            args_raw = _deserialize_value(dict_val.get("args", []), path_root)
            return subprocess.CompletedProcess(
                args=args_raw,
                returncode=int(dict_val["returncode"]),
                stdout=_deserialize_value(dict_val.get("stdout"), path_root),
                stderr=_deserialize_value(dict_val.get("stderr"), path_root),
            )
        return {
            _denormalize_text(str(k), path_root): _deserialize_value(v, path_root)
            for k, v in dict_val.items()
        }
    return val


def _extract_error_meta(exc: Exception, path_root: str | None) -> dict[str, Any] | None:
    meta: dict[str, Any] = {}
    status = getattr(exc, "status", None)
    if isinstance(status, int):
        meta["status"] = status
    if isinstance(exc, subprocess.TimeoutExpired):
        raw_cmd = exc.cmd
        cmd_list: list[Any] = list(cast(Sequence[Any], raw_cmd)) if isinstance(raw_cmd, (list, tuple)) else [raw_cmd]
        meta["cmd"] = [_serialize_value(c, path_root) for c in cmd_list]
        meta["timeout"] = exc.timeout
    if isinstance(exc, subprocess.CalledProcessError):
        raw_cmd = exc.cmd
        cmd_list_cpe: list[Any] = list(cast(Sequence[Any], raw_cmd)) if isinstance(raw_cmd, (list, tuple)) else [raw_cmd]
        meta["cmd"] = [_serialize_value(c, path_root) for c in cmd_list_cpe]
        meta["returncode"] = exc.returncode
    return meta or None


def _build_default_error(
    error_type: str,
    error_msg: str,
    error_meta: dict[str, Any],
    error_factories: Mapping[str, Callable[[str, dict[str, Any]], Exception]] | None,
) -> Exception:
    if error_factories and error_type in error_factories:
        return error_factories[error_type](error_msg, error_meta)
    if error_type == "TimeoutExpired":
        cmd = error_meta.get("cmd") or ["cmd"]
        raw_tmo = error_meta.get("timeout")
        timeout = float(raw_tmo) if isinstance(raw_tmo, (int, float)) else 1.0
        return subprocess.TimeoutExpired(cmd=cmd, timeout=timeout)
    if error_type == "CalledProcessError":
        cmd = error_meta.get("cmd") or ["cmd"]
        rc = int(error_meta.get("returncode", 1))
        return subprocess.CalledProcessError(rc, cmd, output=error_msg)
    if error_type == "FileNotFoundError":
        return FileNotFoundError(error_msg)
    if error_type == "PermissionError":
        return PermissionError(error_msg)
    if error_type == "TimeoutError":
        return TimeoutError(error_msg)
    if error_type == "OSError":
        return OSError(error_msg)
    if error_type == "JSONDecodeError":
        return json.JSONDecodeError(error_msg, "", 0)
    if error_type == "ValueError":
        return ValueError(error_msg)
    if error_type == "KeyError":
        return KeyError(error_msg)
    if error_type == "TypeError":
        return TypeError(error_msg)
    if error_type == "RuntimeError":
        return RuntimeError(error_msg)
    return RuntimeError(f"{error_type}: {error_msg}")


class _RecordingGitClient:
    def __init__(self, recorder: EffectRecorder, inner: GitClient) -> None:
        self._rec = recorder
        self._inner = inner

    def run(
        self,
        cmd: Sequence[str],
        *,
        cwd: str | None = None,
        timeout: float = 300,
        check: bool = True,
        env: Mapping[str, str] | None = None,
        input: str | None = None,
    ) -> subprocess.CompletedProcess[str]:
        args = {
            "cmd": list(cmd),
            "cwd": cwd,
            "timeout": timeout,
            "check": check,
            "has_env": env is not None,
            "input": input,
        }
        return self._rec.record(
            "git",
            "run",
            args,
            lambda: self._inner.run(cmd, cwd=cwd, timeout=timeout, check=check, env=env, input=input),
        )


class _RecordingGitHubClient:
    def __init__(self, recorder: EffectRecorder, inner: GitHubClient) -> None:
        self._rec = recorder
        self._inner = inner

    def token(self) -> str | None:
        return self._rec.record("github", "token", {}, self._inner.token)

    def run(
        self,
        args: Sequence[str],
        *,
        cwd: str | None = None,
        timeout: float = 180,
        check: bool = True,
        input: str | None = None,
    ) -> subprocess.CompletedProcess[str]:
        rec_args = {"args": list(args), "cwd": cwd, "timeout": timeout, "check": check, "input": input}
        return self._rec.record(
            "github",
            "run",
            rec_args,
            lambda: self._inner.run(args, cwd=cwd, timeout=timeout, check=check, input=input),
        )

    def api(
        self,
        method: str,
        path: str,
        body: dict[str, Any] | None = None,
        timeout: float = 120,
    ) -> Any:
        rec_args = {"method": method, "path": path, "body": body, "timeout": timeout}
        return self._rec.record(
            "github",
            "api",
            rec_args,
            lambda: self._inner.api(method, path, body=body, timeout=timeout),
        )

    def json(self, args: Sequence[str], *, cwd: str | None = None) -> Any:
        rec_args = {"args": list(args), "cwd": cwd}
        return self._rec.record("github", "json", rec_args, lambda: self._inner.json(args, cwd=cwd))


class _RecordingAsanaClient:
    def __init__(self, recorder: EffectRecorder, inner: AsanaClient) -> None:
        self._rec = recorder
        self._inner = inner

    def request(
        self,
        method: str,
        path: str,
        params: dict[str, Any] | None = None,
        body: dict[str, Any] | None = None,
    ) -> dict[str, Any]:
        rec_args = {"method": method, "path": path, "params": params, "body": body}
        return self._rec.record(
            "asana",
            "request",
            rec_args,
            lambda: self._inner.request(method, path, params=params, body=body),
        )

    def paginate(self, path: str, params: dict[str, Any]) -> list[dict[str, Any]]:
        rec_args = {"path": path, "params": params}
        return self._rec.record("asana", "paginate", rec_args, lambda: self._inner.paginate(path, params))

    def comments(self, gid: str) -> list[dict[str, Any]]:
        return self._rec.record("asana", "comments", {"gid": gid}, lambda: self._inner.comments(gid))


class _RecordingNotionClient:
    def __init__(self, recorder: EffectRecorder, inner: NotionClient) -> None:
        self._rec = recorder
        self._inner = inner

    def request(
        self,
        path: str,
        authorization: str,
        body: dict[str, Any] | None = None,
        method: str | None = None,
        capability: str = "콘텐츠 읽기",
    ) -> dict[str, Any]:
        rec_args = {"path": path, "body": body, "method": method, "capability": capability}
        return self._rec.record(
            "notion",
            "request",
            rec_args,
            lambda: self._inner.request(path, authorization, body=body, method=method, capability=capability),
        )


class _RecordingAgentProcessManager:
    def __init__(self, recorder: EffectRecorder, inner: AgentProcessManager) -> None:
        self._rec = recorder
        self._inner = inner

    def launch(self, cwd: str, prompt: str, tag: str, **kwargs: Any) -> str:
        safe_kwargs = {k: kwargs[k] for k in sorted(kwargs)}
        rec_args = {"cwd": cwd, "prompt": prompt, "tag": tag, "kwargs": safe_kwargs}
        return self._rec.record("agent", "launch", rec_args, lambda: self._inner.launch(cwd, prompt, tag, **kwargs))

    def agent_state(self, handle: str | None) -> tuple[bool, int | None]:
        res = self._rec.record(
            "agent", "agent_state", {"handle": handle}, lambda: list(self._inner.agent_state(handle))
        )
        return (bool(res[0]), res[1])

    def started_at(self, handle: str | None) -> float | None:
        return self._rec.record("agent", "started_at", {"handle": handle}, lambda: self._inner.started_at(handle))

    def window(self, handle: str | None) -> tuple[float | None, float | None]:
        res = self._rec.record("agent", "window", {"handle": handle}, lambda: list(self._inner.window(handle)))
        return (res[0], res[1])

    def stop(self, handle: str | None, wait_s: float = 5) -> bool:
        return self._rec.record(
            "agent", "stop", {"handle": handle, "wait_s": wait_s}, lambda: self._inner.stop(handle, wait_s=wait_s)
        )

    def last_message(
        self,
        handle: str | None,
        limit: int = 4000,
        *,
        final_only: bool = False,
        end: float | None = None,
    ) -> str:
        rec_args = {"handle": handle, "limit": limit, "final_only": final_only, "end": end}
        return self._rec.record(
            "agent",
            "last_message",
            rec_args,
            lambda: self._inner.last_message(handle, limit=limit, final_only=final_only, end=end),
        )

    def worktrees(self, repos: Sequence[tuple[str, str]]) -> list[dict[str, Any]]:
        rec_args = {"repos": [[name, path] for name, path in repos]}
        return self._rec.record("agent", "worktrees", rec_args, lambda: self._inner.worktrees(repos))

    def local_branches(self, repo_path: str) -> list[str]:
        return self._rec.record(
            "agent", "local_branches", {"repo_path": repo_path}, lambda: self._inner.local_branches(repo_path)
        )

    def create_worktree(
        self,
        repo: str,
        repo_path: str,
        name: str,
        base: str | None,
        *,
        before_add: Callable[[], Any] | None = None,
    ) -> dict[str, Any]:
        rec_args = {
            "repo": repo,
            "repo_path": repo_path,
            "name": name,
            "base": base,
            "has_before_add": before_add is not None,
        }
        return self._rec.record(
            "agent",
            "create_worktree",
            rec_args,
            lambda: self._inner.create_worktree(repo, repo_path, name, base, before_add=before_add),
        )

    def checkout_worktree(
        self,
        repo: str,
        repo_path: str,
        name: str,
        branch: str,
    ) -> dict[str, Any]:
        rec_args = {"repo": repo, "repo_path": repo_path, "name": name, "branch": branch}
        return self._rec.record(
            "agent",
            "checkout_worktree",
            rec_args,
            lambda: self._inner.checkout_worktree(repo, repo_path, name, branch),
        )

    def mark_checkout(self, path: str) -> str:
        return self._rec.record("agent", "mark_checkout", {"path": path}, lambda: self._inner.mark_checkout(path))

    def owns_checkout(self, path: str, branch: str, checkout_id: str | None) -> bool:
        rec_args = {"path": path, "branch": branch, "checkout_id": checkout_id}
        return self._rec.record(
            "agent", "owns_checkout", rec_args, lambda: self._inner.owns_checkout(path, branch, checkout_id)
        )

    def remove_worktree(self, repo_path: str, path: str, force: bool = False) -> None:
        rec_args = {"repo_path": repo_path, "path": path, "force": force}
        self._rec.record(
            "agent",
            "remove_worktree",
            rec_args,
            lambda: self._inner.remove_worktree(repo_path, path, force=force),
        )


class EffectRecorder:
    """Wrap an Effects bundle to capture an ordered, path-normalized JSON trace."""

    def __init__(self, *, clock: Clock | None = None, path_root: str | None = None) -> None:
        self.events: list[RecordedEffect] = []
        self._clock: Clock = clock or SYSTEM_CLOCK
        self.path_root: str | None = path_root

    def wrap(self, effects: Effects) -> Effects:
        self._clock = effects.clock
        return Effects(
            clock=effects.clock,
            git=_RecordingGitClient(self, effects.git),
            github=_RecordingGitHubClient(self, effects.github),
            asana=_RecordingAsanaClient(self, effects.asana),
            notion=_RecordingNotionClient(self, effects.notion),
            agent=_RecordingAgentProcessManager(self, effects.agent),
            deterministic=effects.deterministic,
        )

    def record(self, domain: str, op: str, raw_args: dict[str, Any], call: Callable[[], Any]) -> Any:
        seq = len(self.events)
        norm_args = _serialize_value(raw_args, self.path_root)
        at = self._clock.now_iso()
        try:
            result = call()
        except Exception as exc:
            self.events.append(
                RecordedEffect(
                    seq=seq,
                    domain=domain,
                    op=op,
                    args=norm_args,
                    at=at,
                    ok=False,
                    result=None,
                    error_type=type(exc).__name__,
                    error_msg=_normalize_text(str(exc), self.path_root),
                    error_meta=_extract_error_meta(exc, self.path_root),
                )
            )
            raise
        self.events.append(
            RecordedEffect(
                seq=seq,
                domain=domain,
                op=op,
                args=norm_args,
                at=at,
                ok=True,
                result=_serialize_value(result, self.path_root),
            )
        )
        return result

    def to_list(self) -> list[dict[str, Any]]:
        return [ev.to_dict() for ev in self.events]

    def to_json(self) -> str:
        return json.dumps(self.to_list(), ensure_ascii=False, indent=2)

    @classmethod
    def from_list(cls, items: Sequence[Mapping[str, Any]]) -> list[RecordedEffect]:
        return [RecordedEffect.from_dict(item) for item in items]

    @classmethod
    def from_json(cls, raw: str) -> list[RecordedEffect]:
        data: Any = json.loads(raw)
        if not isinstance(data, list):
            raise ValueError("recorded effects JSON must be a list")
        return cls.from_list(cast(list[Mapping[str, Any]], data))


class _ReplayingGitClient:
    def __init__(self, replayer: EffectReplayer) -> None:
        self._rep = replayer

    def run(
        self,
        cmd: Sequence[str],
        *,
        cwd: str | None = None,
        timeout: float = 300,
        check: bool = True,
        env: Mapping[str, str] | None = None,
        input: str | None = None,
    ) -> subprocess.CompletedProcess[str]:
        args = {
            "cmd": list(cmd),
            "cwd": cwd,
            "timeout": timeout,
            "check": check,
            "has_env": env is not None,
            "input": input,
        }
        return self._rep.consume("git", "run", args)


class _ReplayingGitHubClient:
    def __init__(self, replayer: EffectReplayer) -> None:
        self._rep = replayer

    def token(self) -> str | None:
        return self._rep.consume("github", "token", {})

    def run(
        self,
        args: Sequence[str],
        *,
        cwd: str | None = None,
        timeout: float = 180,
        check: bool = True,
        input: str | None = None,
    ) -> subprocess.CompletedProcess[str]:
        rec_args = {"args": list(args), "cwd": cwd, "timeout": timeout, "check": check, "input": input}
        return self._rep.consume("github", "run", rec_args)

    def api(
        self,
        method: str,
        path: str,
        body: dict[str, Any] | None = None,
        timeout: float = 120,
    ) -> Any:
        rec_args = {"method": method, "path": path, "body": body, "timeout": timeout}
        return self._rep.consume("github", "api", rec_args)

    def json(self, args: Sequence[str], *, cwd: str | None = None) -> Any:
        rec_args = {"args": list(args), "cwd": cwd}
        return self._rep.consume("github", "json", rec_args)


class _ReplayingAsanaClient:
    def __init__(self, replayer: EffectReplayer) -> None:
        self._rep = replayer

    def request(
        self,
        method: str,
        path: str,
        params: dict[str, Any] | None = None,
        body: dict[str, Any] | None = None,
    ) -> dict[str, Any]:
        rec_args = {"method": method, "path": path, "params": params, "body": body}
        return self._rep.consume("asana", "request", rec_args)

    def paginate(self, path: str, params: dict[str, Any]) -> list[dict[str, Any]]:
        rec_args = {"path": path, "params": params}
        return self._rep.consume("asana", "paginate", rec_args)

    def comments(self, gid: str) -> list[dict[str, Any]]:
        return self._rep.consume("asana", "comments", {"gid": gid})


class _ReplayingNotionClient:
    def __init__(self, replayer: EffectReplayer) -> None:
        self._rep = replayer

    def request(
        self,
        path: str,
        authorization: str,
        body: dict[str, Any] | None = None,
        method: str | None = None,
        capability: str = "콘텐츠 읽기",
    ) -> dict[str, Any]:
        rec_args = {"path": path, "body": body, "method": method, "capability": capability}
        return self._rep.consume("notion", "request", rec_args)


class _ReplayingAgentProcessManager:
    def __init__(self, replayer: EffectReplayer) -> None:
        self._rep = replayer

    def launch(self, cwd: str, prompt: str, tag: str, **kwargs: Any) -> str:
        safe_kwargs = {k: kwargs[k] for k in sorted(kwargs)}
        rec_args = {"cwd": cwd, "prompt": prompt, "tag": tag, "kwargs": safe_kwargs}
        return self._rep.consume("agent", "launch", rec_args)

    def agent_state(self, handle: str | None) -> tuple[bool, int | None]:
        res = self._rep.consume("agent", "agent_state", {"handle": handle})
        return (bool(res[0]), res[1])

    def started_at(self, handle: str | None) -> float | None:
        return self._rep.consume("agent", "started_at", {"handle": handle})

    def window(self, handle: str | None) -> tuple[float | None, float | None]:
        res = self._rep.consume("agent", "window", {"handle": handle})
        return (res[0], res[1])

    def stop(self, handle: str | None, wait_s: float = 5) -> bool:
        return self._rep.consume("agent", "stop", {"handle": handle, "wait_s": wait_s})

    def last_message(
        self,
        handle: str | None,
        limit: int = 4000,
        *,
        final_only: bool = False,
        end: float | None = None,
    ) -> str:
        rec_args = {"handle": handle, "limit": limit, "final_only": final_only, "end": end}
        return self._rep.consume("agent", "last_message", rec_args)

    def worktrees(self, repos: Sequence[tuple[str, str]]) -> list[dict[str, Any]]:
        rec_args = {"repos": [[name, path] for name, path in repos]}
        return self._rep.consume("agent", "worktrees", rec_args)

    def local_branches(self, repo_path: str) -> list[str]:
        return self._rep.consume("agent", "local_branches", {"repo_path": repo_path})

    def create_worktree(
        self,
        repo: str,
        repo_path: str,
        name: str,
        base: str | None,
        *,
        before_add: Callable[[], Any] | None = None,
    ) -> dict[str, Any]:
        rec_args = {
            "repo": repo,
            "repo_path": repo_path,
            "name": name,
            "base": base,
            "has_before_add": before_add is not None,
        }
        result = cast(dict[str, Any], self._rep.consume("agent", "create_worktree", rec_args))
        if before_add is not None:
            before_add()
        return result

    def checkout_worktree(
        self,
        repo: str,
        repo_path: str,
        name: str,
        branch: str,
    ) -> dict[str, Any]:
        rec_args = {"repo": repo, "repo_path": repo_path, "name": name, "branch": branch}
        return self._rep.consume("agent", "checkout_worktree", rec_args)

    def mark_checkout(self, path: str) -> str:
        return self._rep.consume("agent", "mark_checkout", {"path": path})

    def owns_checkout(self, path: str, branch: str, checkout_id: str | None) -> bool:
        rec_args = {"path": path, "branch": branch, "checkout_id": checkout_id}
        return self._rep.consume("agent", "owns_checkout", rec_args)

    def remove_worktree(self, repo_path: str, path: str, force: bool = False) -> None:
        rec_args = {"repo_path": repo_path, "path": path, "force": force}
        self._rep.consume("agent", "remove_worktree", rec_args)


class EffectReplayer:
    """Replay a recorded external effect trace in strict sequential order."""

    def __init__(
        self,
        events: Sequence[RecordedEffect],
        *,
        clock: Clock,
        path_root: str | None = None,
        error_factories: Mapping[str, Callable[[str, dict[str, Any]], Exception]] | None = None,
        on_replay: Callable[[RecordedEffect, Any], None] | None = None,
    ) -> None:
        self._events: list[RecordedEffect] = list(events)
        self._idx: int = 0
        self._clock: Clock = clock
        self.path_root: str | None = path_root
        self._error_factories = error_factories
        self._on_replay = on_replay
        self.last_mismatch: ReplayMismatchError | None = None

    def consumed(self) -> int:
        return self._idx

    def remaining(self) -> int:
        return len(self._events) - self._idx

    def build_effects(self, *, deterministic: bool = True) -> Effects:
        return Effects(
            clock=self._clock,
            git=_ReplayingGitClient(self),
            github=_ReplayingGitHubClient(self),
            asana=_ReplayingAsanaClient(self),
            notion=_ReplayingNotionClient(self),
            agent=_ReplayingAgentProcessManager(self),
            deterministic=deterministic,
        )

    def consume(self, domain: str, op: str, raw_args: dict[str, Any]) -> Any:
        norm_args = _serialize_value(raw_args, self.path_root)
        if self._idx >= len(self._events):
            err = ReplayMismatchError(
                f"replay trace exhausted at seq {self._idx}: unexpected {domain}.{op}({norm_args})"
            )
            self.last_mismatch = err
            raise err
        ev = self._events[self._idx]
        if ev.domain != domain or ev.op != op or ev.args != norm_args:
            err = ReplayMismatchError(
                f"replay mismatch at seq {self._idx}: expected {ev.domain}.{ev.op}({ev.args}), "
                f"got {domain}.{op}({norm_args})"
            )
            self.last_mismatch = err
            raise err
        self._idx += 1
        if not ev.ok:
            msg = _denormalize_text(ev.error_msg or "", self.path_root)
            meta = _deserialize_value(ev.error_meta or {}, self.path_root)
            if self._on_replay is not None:
                self._on_replay(ev, None)
            raise _build_default_error(ev.error_type or "RuntimeError", msg, meta, self._error_factories)
        result = _deserialize_value(ev.result, self.path_root)
        if self._on_replay is not None:
            self._on_replay(ev, result)
        return result
