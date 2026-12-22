"""Codex sessions: <CODEX_HOME>/sessions/YYYY/MM/DD/rollout-*-<session>.jsonl (or archived_sessions/).
Codex 0.171+ compresses finished sessions to rollout-*-<session>.jsonl.zst (TOOTHPASTE-117)."""
from __future__ import annotations

import os
import re
import subprocess
from contextlib import contextmanager
from datetime import datetime, timedelta
from pathlib import Path

from ..chat_usage import _json, _object, _total
from .base import SHELL_TOOLS, clean_effort, clean_model, pick_frequent, timestamp

TOOL_ITEMS = {"function_call", "custom_tool_call", "local_shell_call", "web_search_call",
              "image_generation_call", "mcp_tool_call"}
_UUID = re.compile(r"[0-9a-fA-F-]{36}")
_ROLLOUT_SID = re.compile(r"rollout-.*-([0-9a-fA-F-]{36})\.jsonl(?:\.zst)?$")
_AGENT_ID_RE = re.compile(r'"agent_id"\s*:\s*"([0-9a-fA-F-]{36})"')


def _int(usage, key):
    n = usage.get(key, 0)
    return n if type(n) is int and n >= 0 else 0


def _rollout_session_id(path: Path) -> str | None:
    match = _ROLLOUT_SID.fullmatch(path.name)
    return match.group(1) if match else None


def _codex_home(path: Path) -> Path | None:
    if len(path.parents) > 4 and path.parents[3].name == "sessions":
        return path.parents[4]
    if len(path.parents) > 1 and path.parent.name == "archived_sessions":
        return path.parent.parent
    return None


def _extract_agent_id(output) -> str | None:
    if isinstance(output, dict):
        aid = output.get("agent_id")
        return aid if isinstance(aid, str) and _UUID.fullmatch(aid) else None
    if isinstance(output, str):
        parsed = _json(output)
        if isinstance(aid := parsed.get("agent_id"), str) and _UUID.fullmatch(aid):
            return aid
        if match := _AGENT_ID_RE.search(output):
            return match.group(1)
        return None
    if isinstance(output, list):
        for item in output:
            if isinstance(item, dict) and (aid := _extract_agent_id(item.get("text"))):
                return aid
    return None


def _parent_thread_id(payload: dict) -> str | None:
    source = _object(payload.get("source"))
    subagent = _object(source.get("subagent"))
    spawn = _object(subagent.get("thread_spawn"))
    parent_id = spawn.get("parent_thread_id")
    return parent_id if isinstance(parent_id, str) and _UUID.fullmatch(parent_id) else None


def _scan_meta_lines(stream, limit: int = 8) -> tuple[dict | None, bool]:
    read = 0
    for line in stream:
        read += 1
        row = _json(line)
        if row.get("type") == "session_meta":
            return _object(row.get("payload")), False
        if read >= limit:
            return None, True
    return None, False


try:  # Python 3.14+
    from compression import zstd as _zstd  # pyright: ignore[reportMissingImports]
    _ZstdError = _zstd.ZstdError
except ImportError:
    _zstd = None
    _ZstdError = OSError


class DecoderUnavailable(OSError):
    """A .jsonl.zst rollout could not be read because this host cannot run a zstd decoder or the decoder was stopped
    by a signal (not a broken file)."""


class DecoderKilled(DecoderUnavailable):
    """The zstd decoder ran but was stopped by a signal while reading one rollout. The decoder itself works, so other
    rollouts are still worth a try (TOOTHPASTE-117)."""


# Exit codes of a program that never ran: 126 cannot execute, 127 not found (e.g. the loader misses a library).
_NOT_RUN = (126, 127)


@contextmanager
def _lines(path):
    """Byte lines of a rollout. A .zst rollout is read with compression.zstd (Python 3.14+), else streamed through
    `zstd -dc`. DecoderUnavailable when zstd is missing, cannot run or is killed by a signal; another OSError when
    zstd exits with an error (the file is broken)."""
    if path.suffix != ".zst":
        with path.open("rb") as f:
            yield f
    elif _zstd is not None:
        with _zstd.open(path, "rb") as f:
            yield f
    else:
        try:
            proc = subprocess.Popen(["zstd", "-dcq", "--", str(path)], stdin=subprocess.DEVNULL,
                                    stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
        except OSError as e:  # not installed, not executable, missing interpreter
            raise DecoderUnavailable(f"zstd: {e}") from e
        try:
            yield proc.stdout
            proc.stdout.close()
            if (code := proc.wait()) in _NOT_RUN or code < 0:
                # A signal (OOM kill, shutdown, a timeout wrapper) says nothing about the file: read it again later.
                raise (DecoderKilled if code < 0 else DecoderUnavailable)(f"zstd exited {code}")
            if code != 0:
                raise OSError(f"zstd exited {code}")
        finally:
            if proc.poll() is None:
                proc.kill()
            proc.wait()
            proc.stdout.close()


def _read_session_meta(path: Path) -> dict | None:
    """Read the session_meta payload of a rollout (.jsonl or .jsonl.zst).
    Raises DecoderUnavailable if a .zst rollout cannot be decoded because zstd is missing, cannot run, or is killed."""
    if path.suffix != ".zst":
        try:
            with path.open("rb") as f:
                return _scan_meta_lines(f)[0]
        except OSError:
            return None
    if _zstd is not None:
        try:
            with _zstd.open(path, "rb") as f:
                return _scan_meta_lines(f)[0]
        except (OSError, EOFError, _ZstdError):
            return None
    try:
        proc = subprocess.Popen(["zstd", "-dcq", "--", str(path)], stdin=subprocess.DEVNULL,
                                stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
    except OSError as e:
        raise DecoderUnavailable(f"zstd: {e}") from e
    try:
        meta, hit_limit = _scan_meta_lines(proc.stdout)
        proc.stdout.close()
        if meta is not None or hit_limit:
            return meta
        if (code := proc.wait()) in _NOT_RUN or code < 0:
            raise (DecoderKilled if code < 0 else DecoderUnavailable)(f"zstd exited {code}")
        return None
    finally:
        if proc.poll() is None:
            proc.kill()
        proc.wait()
        proc.stdout.close()


def _candidate_folders(source: Path, codex_home: Path | None, start: float) -> list[Path]:
    folders: list[Path] = []
    seen: set[Path] = set()

    def add(folder: Path) -> None:
        if folder not in seen:
            seen.add(folder)
            folders.append(folder)

    add(source.parent)
    if codex_home is not None:
        sessions = codex_home / "sessions"
        if len(source.parents) > 4 and source.parents[3].name == "sessions":
            try:
                day = datetime(int(source.parents[2].name), int(source.parents[1].name), int(source.parent.name))
            except ValueError:
                day = None
            if day is not None:
                for offset in (0, -1, 1):
                    add(sessions / (day + timedelta(days=offset)).strftime("%Y/%m/%d"))
        if type(start) in (int, float) and start > 0:
            try:
                day = datetime.fromtimestamp(start)
            except (OSError, ValueError, OverflowError):
                day = None
            if day is not None:
                for offset in (0, -1, 1):
                    add(sessions / (day + timedelta(days=offset)).strftime("%Y/%m/%d"))
        add(codex_home / "archived_sessions")
    return folders


def _locate_child_rollout(source: Path, codex_home: Path | None, start: float, agent_id: str) -> Path | None:
    locations = [(folder, "") for folder in _candidate_folders(source, codex_home, start)]
    if codex_home is not None:
        locations.append((codex_home / "sessions", "*/*/*/"))
    try:
        for ext in ("", ".zst"):
            pattern = f"rollout-*-{agent_id}.jsonl{ext}"
            for folder, prefix in locations:
                if found := next(folder.glob(prefix + pattern), None):
                    return found
    except OSError:
        return None
    return None


def _scan_children_by_parent(source: Path, codex_home: Path | None, start: float, parent_id: str,
                             visited_ids: set[str], visited_paths: set[Path], *,
                             require_zst: bool = False) -> list[Path]:
    folders = _candidate_folders(source, codex_home, start)
    seen_sids: set[str] = set()
    matched: list[Path] = []
    decoder_down = False
    for ext in ("", ".zst"):
        if ext == ".zst" and decoder_down:
            break
        pattern = f"rollout-*.jsonl{ext}"
        for folder in folders:
            if ext == ".zst" and decoder_down:
                break
            try:
                if not folder.is_dir():
                    continue
                candidates = sorted(folder.glob(pattern))
            except OSError:
                continue
            for cand in candidates:
                sid = _rollout_session_id(cand)
                if sid is not None:
                    if sid in visited_ids or sid in seen_sids:
                        continue
                    seen_sids.add(sid)
                try:
                    resolved = cand.resolve()
                except OSError:
                    continue
                if resolved in visited_paths:
                    continue
                try:
                    meta = _read_session_meta(cand)
                except DecoderUnavailable as e:
                    if require_zst:
                        raise
                    if not isinstance(e, DecoderKilled):
                        decoder_down = True
                        break
                    continue
                if meta is not None and _parent_thread_id(meta) == parent_id:
                    matched.append(cand)
    return matched


class CodexReader:
    def locate(self, meta, session, *, subagents=False):
        cwd = meta.get("cwd")
        if not isinstance(session, str) or not _UUID.fullmatch(session) or not isinstance(cwd, str):
            return None
        home = Path(meta.get("transcript_home") or os.environ.get("CODEX_HOME") or Path.home() / ".codex")
        home = Path(cwd) / home
        patterns = [f"rollout-*-{session}.jsonl{ext}" for ext in ("", ".zst")]
        started = meta.get("started")
        folders = []
        try:
            if type(started) in (int, float):
                start = datetime.fromtimestamp(started)
                folders = [(home / "sessions" / (start + timedelta(days=offset)).strftime("%Y/%m/%d"), "")
                           for offset in (0, -1, 1)]
            # A resumed session appends to the rollout of the day it began. A .jsonl anywhere in the search wins
            # over a .jsonl.zst, so a missing decoder or a broken archive never hides a readable rollout.
            for pattern in patterns:
                for folder, prefix in [*folders, (home / "sessions", "*/*/*/"), (home / "archived_sessions", "")]:
                    if path := next(folder.glob(prefix + pattern), None):
                        return path
            return None
        except (OSError, ValueError, OverflowError):
            return None

    def read(self, path, start, end, *, on_call=None, on_tool=None, on_text=None,
             on_subagent_call=None, on_subagent_tool=None, on_model=None, subagents=False):
        """Codex's cumulative input includes cached input. Take deltas to ignore repeated snapshots.
        When subagents=True, recursively discover and sum child rollouts (via spawn_agent output and parent_thread_id)."""
        codex_home = _codex_home(path)
        calls = []
        all_held = []
        visited_paths: set[Path] = set()
        visited_ids: set[str] = set()

        def read_one(source: Path, *, is_subagent: bool) -> bool:
            try:
                resolved = source.resolve()
            except OSError:
                return False
            if resolved in visited_paths:
                return False
            file_sid = _rollout_session_id(source)
            if file_sid is not None and file_sid in visited_ids:
                return False
            if on_text and source.is_symlink():
                return False
            visited_paths.add(resolved)
            if file_sid is not None:
                visited_ids.add(file_sid)

            previous = (0, 0, 0, 0)  # input, cached input, cache write, output
            file_readable = False
            response_at = None
            file_calls = []
            file_held = []
            thread_id = file_sid
            spawn_call_ids: set[str] = set()
            window_spawn_calls: set[str] = set()
            spawned: list[tuple[str, str]] = []
            seen_spawned: set[str] = set()
            meta_model: str | None = None
            meta_effort: str | None = None
            prior_model: str | None = None
            prior_effort: str | None = None
            window_models: dict[str, int] = {}
            window_efforts: dict[str, int] = {}

            def emit(fn, *args):
                if fn is not None:
                    file_held.append((fn, args))

            try:
                with _lines(source) as f:
                    for line in f:
                        row = _json(line)
                        at = timestamp(row.get("timestamp"))
                        if at is None or (end is not None and at > end):
                            continue
                        payload = _object(row.get("payload"))
                        kind = payload.get("type")
                        if row.get("type") == "session_meta":
                            file_readable = True
                            if isinstance(mid := payload.get("id"), str) and _UUID.fullmatch(mid):
                                thread_id = mid
                                visited_ids.add(mid)
                            if not is_subagent and on_model is not None:
                                meta_model = clean_model(payload.get("model")) or meta_model
                                meta_effort = (clean_effort(payload.get("reasoning_effort"))
                                               or clean_effort(payload.get("effort")) or meta_effort)
                        elif row.get("type") == "turn_context" and not is_subagent and on_model is not None:
                            settings = _object(_object(payload.get("collaboration_mode")).get("settings"))
                            tm = clean_model(payload.get("model")) or clean_model(settings.get("model"))
                            te = (clean_effort(payload.get("effort"))
                                  or clean_effort(payload.get("reasoning_effort"))
                                  or clean_effort(settings.get("reasoning_effort"))
                                  or clean_effort(settings.get("effort")))
                            if at >= start:
                                if tm is not None:
                                    window_models[tm] = window_models.get(tm, 0) + 1
                                if te is not None:
                                    window_efforts[te] = window_efforts.get(te, 0) + 1
                            else:
                                if tm is not None:
                                    prior_model = tm
                                if te is not None:
                                    prior_effort = te
                        elif row.get("type") == "event_msg" and kind == "token_count":
                            usage = _object(_object(payload.get("info")).get("total_token_usage"))
                            counts = tuple(usage.get(k) for k in ("input_tokens", "output_tokens"))
                            if not usage or any(type(n) is not int or n < 0 for n in counts):
                                continue
                            file_readable = True
                            counts = (counts[0], _int(usage, "cached_input_tokens"),
                                      _int(usage, "cache_write_input_tokens"), counts[1])
                            delta = tuple(max(0, n - old) for n, old in zip(counts, previous))
                            previous = tuple(map(max, zip(counts, previous)))
                            if delta[0] or delta[3]:
                                # The snapshot often follows tool execution. Attribute the request at its response,
                                # before a review-start tool call can advance the ticket boundary.
                                used_at = at if response_at is None else response_at
                                if used_at >= start:
                                    cache_read = min(delta[1], delta[0])
                                    cache_write = min(delta[2], delta[0] - cache_read)
                                    call = (delta[0] - cache_read - cache_write, cache_read, cache_write, delta[3])
                                    file_calls.append(call)
                                    emit(on_call, used_at, call)
                                    if is_subagent:
                                        emit(on_subagent_call, used_at, call)
                                response_at = None
                        elif row.get("type") == "response_item" and isinstance(kind, str):
                            is_tool = kind in TOOL_ITEMS
                            if response_at is None and (is_tool or kind == "reasoning" or payload.get("role") == "assistant"):
                                response_at = at
                            if is_tool:
                                name = payload.get("name")
                                call_id = payload.get("call_id") or payload.get("id")
                                if (subagents and isinstance(name, str)
                                        and name.lower().rsplit(".", 1)[-1] == "spawn_agent"
                                        and isinstance(call_id, str)):
                                    spawn_call_ids.add(call_id)
                                    if at >= start:
                                        window_spawn_calls.add(call_id)
                                if at >= start:
                                    file_readable = True
                                    if on_tool or (is_subagent and on_subagent_tool):
                                        args = payload.get("arguments", payload.get("input"))
                                        if (isinstance(args, str) and isinstance(name, str)
                                                and name.lower().rsplit(".", 1)[-1] in SHELL_TOOLS):
                                            args = _json(args)
                                        emit(on_tool, call_id, name, args)
                                        if is_subagent:
                                            emit(on_subagent_tool, call_id, name, args)
                            elif subagents and kind in ("function_call_output", "custom_tool_call_output"):
                                call_id = payload.get("call_id") or payload.get("id")
                                if isinstance(call_id, str) and call_id in spawn_call_ids and at >= start:
                                    if (aid := _extract_agent_id(payload.get("output"))) and aid not in seen_spawned:
                                        seen_spawned.add(aid)
                                        spawned.append((call_id, aid))
                            elif (on_text and kind == "message" and payload.get("role") == "assistant" and at >= start
                                  # progress notes are phase "commentary"; sessions older than the field have none
                                  and payload.get("phase") in (None, "final_answer")
                                  and isinstance(content := payload.get("content"), list)):
                                text = "\n".join(block["text"] for block in content if isinstance(block, dict)
                                                 and block.get("type") == "output_text" and isinstance(block.get("text"), str))
                                if text:
                                    emit(on_text, at, text)
            except DecoderUnavailable:
                raise  # the caller retries later (metrics_usage.collect); runner's callers treat it as any OSError
            except (OSError, EOFError, _ZstdError):
                return False

            if not file_readable:
                return False
            if not is_subagent and on_model is not None:
                chosen_model = pick_frequent(window_models) or prior_model or meta_model
                chosen_effort = pick_frequent(window_efforts) or prior_effort or meta_effort
                if chosen_model is not None or chosen_effort is not None:
                    emit(on_model, chosen_model, chosen_effort)
            calls.extend(file_calls)
            all_held.extend(file_held)

            if subagents:
                resolved_spawns: set[str] = set()
                for call_id, aid in spawned:
                    if aid in visited_ids:
                        resolved_spawns.add(call_id)
                    elif child := _locate_child_rollout(source, codex_home, start, aid):
                        resolved_spawns.add(call_id)
                        read_one(child, is_subagent=True)
                if thread_id:
                    for child in _scan_children_by_parent(source, codex_home, start, thread_id,
                                                          visited_ids, visited_paths,
                                                          require_zst=bool(window_spawn_calls - resolved_spawns)):
                        read_one(child, is_subagent=True)
            return True

        if not read_one(path, is_subagent=False):
            return None
        for fn, args in all_held:
            fn(*args)
        return _total(calls)


READER = CodexReader()
