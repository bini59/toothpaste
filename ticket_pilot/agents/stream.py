"""Incremental per-agent stream parsers for live project chat turns (stdlib only)."""
from __future__ import annotations

import json
import os
import re
import time
from collections import OrderedDict
from datetime import datetime
from pathlib import Path
from typing import Any

TEXT_LIMIT = 200_000
LOG_LIMIT = 4000
MAX_TOOLS = 100
SEEN_TOOL_IDS_LIMIT = 2000
SUMMARY_LIMIT = 140
ERROR_LIMIT = 200
INPUT_JSON_BUF_LIMIT = 4096

_SUMMARY_KEYS = (
    "command",
    "CommandLine",
    "cmd",
    "file_path",
    "Path",
    "path",
    "TargetFile",
    "pattern",
    "Pattern",
    "query",
    "Query",
    "url",
    "Url",
    "description",
    "Role",
    "toolSummary",
)
_CODEX_EXITED_RE = re.compile(r"^exited\s+(-?\d+)\s+in\b")
_CODEX_MCP_RE = re.compile(r"^mcp:\s+(\S+)")
_CODEX_TOOL_STATUS_DONE = {"completed", "success", "succeeded", "done"}
_CODEX_TOOL_STATUS_FAIL = {"failed", "error", "declined", "canceled", "cancelled"}


def _compact(text: object, limit: int = SUMMARY_LIMIT) -> str:
    if not isinstance(text, str):
        return ""
    single = " ".join(text.split())
    if len(single) <= limit:
        return single
    return single[: max(0, limit - 1)].rstrip() + "…"


def _compact_tail(text: object, limit: int = ERROR_LIMIT) -> str:
    if not isinstance(text, str):
        return ""
    single = " ".join(text.split())
    if len(single) <= limit:
        return single
    return "…" + single[-(limit - 1) :].lstrip()


def _parse_event_ts(ev: dict) -> float | None:
    raw = ev.get("timestamp")
    if isinstance(raw, (int, float)) and not isinstance(raw, bool):
        return float(raw)
    if isinstance(raw, str) and raw.strip():
        try:
            return datetime.fromisoformat(raw.strip().replace("Z", "+00:00")).timestamp()
        except ValueError:
            return None
    return None


def _tool_summary(name: str, args: object) -> str:
    if isinstance(args, str):
        stripped = args.strip()
        if stripped.startswith("{"):
            try:
                parsed = json.loads(stripped)
            except ValueError:
                parsed = None
            if isinstance(parsed, dict):
                args = parsed
            else:
                return _compact(stripped, SUMMARY_LIMIT)
        else:
            return _compact(stripped, SUMMARY_LIMIT)
    if not isinstance(args, dict):
        return ""
    for key in _SUMMARY_KEYS:
        val = args.get(key)
        if isinstance(val, str) and val.strip():
            return _compact(val, SUMMARY_LIMIT)
        if isinstance(val, list) and val and all(isinstance(x, str) for x in val):
            return _compact(" ".join(val), SUMMARY_LIMIT)
    for val in args.values():
        if isinstance(val, str) and val.strip():
            return _compact(val, SUMMARY_LIMIT)
    return ""


def _trim_tail(text: str, limit: int) -> str:
    if len(text) <= limit:
        return text
    return text[-limit:]


class _LineTailer:
    """Incrementally read complete UTF-8 lines from an append-only file."""

    def __init__(self, path: Path) -> None:
        self.path = path
        self._offset = 0
        self._buf = b""

    def read_lines(self, *, eof: bool = False) -> list[str]:
        try:
            size = os.path.getsize(self.path)
        except OSError:
            return []
        if size < self._offset:
            self._offset = 0
            self._buf = b""
        if size > self._offset:
            try:
                with open(self.path, "rb") as fh:
                    fh.seek(self._offset)
                    chunk = fh.read()
                    self._offset += len(chunk)
            except OSError:
                return []
            if chunk:
                self._buf += chunk
        lines: list[str] = []
        while (pos := self._buf.find(b"\n")) >= 0:
            raw = self._buf[:pos]
            self._buf = self._buf[pos + 1 :]
            text = raw.decode("utf-8", errors="replace").rstrip("\r")
            if text:
                lines.append(text)
        if eof and self._buf:
            text = self._buf.decode("utf-8", errors="replace").rstrip("\r")
            self._buf = b""
            if text:
                lines.append(text)
        return lines


class TurnStreamReader:
    """Incrementally parse one running chat turn's stdout/JSONL stream and stderr tail."""

    def __init__(
        self,
        log: Path,
        agent: str | None,
        *,
        include_timestamps: bool = False,
        use_mtime: bool = False,
    ) -> None:
        self.log_path = log
        self.agent = agent or ""
        self.stream_path = Path(f"{log}.stream.jsonl") if self.agent == "agy" else log
        self._stream_tailer = _LineTailer(self.stream_path)
        self._err_tailer = _LineTailer(Path(f"{log}.err"))
        self._include_timestamps = include_timestamps
        self._use_mtime = use_mtime
        self._polled = False
        self._event_ts: float | None = None

        self.text = ""
        self.tools: list[dict] = []
        self.log = ""
        self.final_text = ""
        self.total_tool_calls = 0
        self.last_event_at: float | None = None
        self._saw_json = False

        self._tool_index: dict[str, int] = {}
        self._seen_tool_ids: OrderedDict[str, None] = OrderedDict()
        self._agy_step_len: dict[int, int] = {}
        self._agy_thoughts: set[int] = set()

        self._claude_blocks: dict[int, dict] = {}
        self._claude_msg_streamed = False
        self._claude_need_sep = False
        self._claude_thinking_emitted = False

        self._codex_msg_len: dict[str, int] = {}
        self._codex_json_tools = False
        self._codex_anon_seq = 0
        self._codex_anon_active: dict[str, str] = {}
        self._codex_stderr_exec_pending = False
        self._codex_stderr_seq = 0

    def _file_mtime(self) -> float | None:
        mtimes: list[float] = []
        for path in (self.stream_path, Path(f"{self.log_path}.err")):
            try:
                mtimes.append(os.path.getmtime(path))
            except OSError:
                continue
        return max(mtimes) if mtimes else None

    def _tool_payload(self, entry: dict) -> dict:
        if self._include_timestamps:
            return dict(entry)
        return {
            "id": entry["id"],
            "name": entry["name"],
            "status": entry["status"],
            "summary": entry["summary"],
        }

    def snapshot(self) -> dict[str, Any]:
        return {
            "text": self.text,
            "tools": [self._tool_payload(t) for t in self.tools],
            "log": self.log,
        }

    def activity_snapshot(self) -> dict[str, Any]:
        return {
            "text": self.text,
            "tools": [dict(t) for t in self.tools],
            "log": self.log,
            "total_tool_calls": self.total_tool_calls,
            "last_event_at": self.last_event_at,
        }

    def _emit_delta(self, delta: str, events: list[dict]) -> None:
        if not delta:
            return
        self.text = _trim_tail(self.text + delta, TEXT_LIMIT)
        events.append({"type": "delta", "text": delta})

    @staticmethod
    def _error_text(val: object) -> str:
        if isinstance(val, str):
            return _compact_tail(val, ERROR_LIMIT)
        if isinstance(val, dict):
            msg = val.get("message") or val.get("error") or val.get("detail")
            if isinstance(msg, str):
                return _compact_tail(msg, ERROR_LIMIT)
        if isinstance(val, list):
            parts = []
            for item in val:
                if isinstance(item, str) and item.strip():
                    parts.append(item.strip())
                elif isinstance(item, dict) and isinstance(item.get("text"), str) and item["text"].strip():
                    parts.append(item["text"].strip())
            if parts:
                return _compact_tail(" ".join(parts), ERROR_LIMIT)
        return ""

    def _upsert_tool(
        self,
        tid: str,
        name: str,
        status: str,
        summary: str,
        events: list[dict],
        *,
        error: str = "",
    ) -> None:
        ts = self._event_ts if self._event_ts is not None else time.time()
        compact_err = _compact(error, ERROR_LIMIT) if status == "failed" and error else ""
        idx = self._tool_index.get(tid)
        if idx is not None:
            existing = self.tools[idx]
            finished_at = existing.get("finished_at")
            if status in ("completed", "failed") and finished_at is None:
                finished_at = ts
            elif status == "running":
                finished_at = None
            merged = {
                "id": tid,
                "name": name or existing["name"],
                "status": status,
                "summary": summary if summary else existing["summary"],
                "started_at": existing.get("started_at"),
                "finished_at": finished_at,
            }
            if status == "failed":
                err_val = compact_err or str(existing.get("error") or "")
                if err_val:
                    merged["error"] = err_val
            if (
                merged["name"] == existing["name"]
                and merged["status"] == existing["status"]
                and merged["summary"] == existing["summary"]
                and merged.get("error") == existing.get("error")
            ):
                return
            self.tools[idx] = merged
            events.append({"type": "tool", **self._tool_payload(merged)})
            return
        entry: dict[str, Any] = {
            "id": tid,
            "name": name or "tool",
            "status": status,
            "summary": summary,
            "started_at": ts,
            "finished_at": ts if status in ("completed", "failed") else None,
        }
        if compact_err:
            entry["error"] = compact_err
        if len(self.tools) >= MAX_TOOLS:
            dropped = self.tools.pop(0)
            self._tool_index.pop(dropped["id"], None)
            self._tool_index = {t["id"]: i for i, t in enumerate(self.tools)}
        self._tool_index[tid] = len(self.tools)
        self.tools.append(entry)
        if tid in self._seen_tool_ids:
            self._seen_tool_ids.move_to_end(tid)
        else:
            self._seen_tool_ids[tid] = None
            self.total_tool_calls += 1
            while len(self._seen_tool_ids) > SEEN_TOOL_IDS_LIMIT:
                self._seen_tool_ids.popitem(last=False)
        events.append({"type": "tool", **self._tool_payload(entry)})

    def _finish_running_tools(self, status: str, events: list[dict]) -> None:
        for t in list(self.tools):
            if t["status"] == "running":
                self._upsert_tool(t["id"], t["name"], status, t["summary"], events)

    def poll(self, *, eof: bool = False) -> list[dict[str, Any]]:
        is_initial = not self._polled
        self._polled = True
        mtime = self._file_mtime()
        if (is_initial or self._use_mtime) and mtime is not None:
            self._event_ts = mtime
        else:
            self._event_ts = time.time()
        events: list[dict] = []
        for line in self._stream_tailer.read_lines(eof=eof):
            self._handle_stream_line(line, events)
        err_lines = self._err_tailer.read_lines(eof=eof)
        if err_lines:
            chunk = "\n".join(err_lines) + "\n"
            self.log = _trim_tail(self.log + chunk, LOG_LIMIT)
            events.append({"type": "log", "text": chunk})
            if self.agent == "codex" and not self._codex_json_tools:
                for line in err_lines:
                    self._parse_codex_stderr(line, events)
        if events:
            self.last_event_at = self._event_ts
        elif is_initial and self.last_event_at is None and mtime is not None:
            self.last_event_at = mtime
        return events

    def _handle_stream_line(self, line: str, events: list[dict]) -> None:
        try:
            ev = json.loads(line)
        except ValueError:
            return
        if not isinstance(ev, dict):
            return
        self._saw_json = True
        prev_ts = self._event_ts
        if (ev_ts := _parse_event_ts(ev)) is not None:
            self._event_ts = ev_ts
        try:
            if self.agent == "agy":
                self._parse_agy(ev, events)
            elif self.agent == "claude":
                self._parse_claude(ev, events)
            elif self.agent == "codex":
                self._parse_codex_json(ev, events)
        finally:
            self._event_ts = prev_ts

    # ---- Antigravity (agy) ----

    def _parse_agy(self, ev: dict, events: list[dict]) -> None:
        kind = ev.get("event")
        if kind == "step_update":
            su = ev.get("step_update")
            if not isinstance(su, dict):
                return
            step_type = su.get("step_type")
            step_index = su.get("step_index")
            idx = step_index if isinstance(step_index, int) else -1
            if step_type == "agent_response":
                delta = su.get("text_delta")
                if isinstance(delta, str) and delta:
                    self._agy_step_len[idx] = self._agy_step_len.get(idx, 0) + len(delta)
                    self._emit_delta(delta, events)
                    return
                full = su.get("text")
                if not isinstance(full, str):
                    full = su.get("content")
                if isinstance(full, str) and full:
                    prev = self._agy_step_len.get(idx, 0)
                    if len(full) > prev:
                        self._agy_step_len[idx] = len(full)
                        self._emit_delta(full[prev:], events)
            elif step_type == "agent_thought":
                if idx not in self._agy_thoughts:
                    self._agy_thoughts.add(idx)
                    events.append({"type": "status", "phase": "thinking", "detail": ""})
            elif step_type == "tool":
                tid = str(su.get("tool_call_id") or su.get("id") or f"agy-step-{idx}")
                name = su.get("tool_name") or su.get("name") or "tool"
                tool_info = su.get("tool_info") if isinstance(su.get("tool_info"), dict) else {}
                call_args = tool_info.get("call") if "call" in tool_info else su.get("args")
                summary = _tool_summary(str(name), call_args)
                state = str(su.get("state") or "").upper()
                err_text = ""
                if state in ("DONE", "COMPLETED", "SUCCESS"):
                    res = tool_info.get("result") if isinstance(tool_info.get("result"), dict) else {}
                    exit_code = res.get("exit_code")
                    raw_err = res.get("error") or su.get("error")
                    has_err = bool(raw_err)
                    if has_err or (type(exit_code) is int and exit_code != 0):
                        status = "failed"
                        err_text = self._error_text(raw_err) or (f"exit {exit_code}" if type(exit_code) is int else "")
                    else:
                        status = "completed"
                elif state in ("ERROR", "FAILED", "CANCELED", "CANCELLED"):
                    res = tool_info.get("result") if isinstance(tool_info.get("result"), dict) else {}
                    raw_err = res.get("error") or su.get("error")
                    exit_code = res.get("exit_code")
                    status = "failed"
                    err_text = self._error_text(raw_err) or (f"exit {exit_code}" if type(exit_code) is int and exit_code != 0 else "")
                else:
                    status = "running"
                self._upsert_tool(tid, str(name), status, summary, events, error=err_text)
        elif kind == "result":
            res = ev.get("result")
            if not isinstance(res, dict):
                return
            status = res.get("status")
            if status == "SUCCESS":
                self._finish_running_tools("completed", events)
                resp = res.get("response")
                if isinstance(resp, str):
                    self.final_text = resp
                    if not self.text and resp:
                        self._emit_delta(resp, events)
            elif status is not None:
                self._finish_running_tools("failed", events)
                events.append({"type": "status", "phase": "error", "detail": _compact(res.get("error") or "", 200)})

    # ---- Claude Code (claude -p --output-format stream-json --verbose --include-partial-messages) ----

    def _emit_claude_delta(self, delta: str, events: list[dict]) -> None:
        if not delta:
            return
        if self._claude_need_sep:
            if self.text and not self.text.endswith("\n") and not delta.startswith("\n"):
                self._emit_delta("\n\n", events)
            self._claude_need_sep = False
        self._emit_delta(delta, events)

    def _parse_claude(self, ev: dict, events: list[dict]) -> None:
        ev_type = ev.get("type")
        if ev_type == "stream_event":
            inner = ev.get("event")
            if not isinstance(inner, dict):
                return
            itype = inner.get("type")
            if itype == "message_start":
                self._claude_blocks.clear()
                self._claude_msg_streamed = False
                self._claude_need_sep = bool(self.text)
                self._claude_thinking_emitted = False
            elif itype == "content_block_start":
                idx = inner.get("index")
                block = inner.get("content_block")
                if not isinstance(idx, int) or not isinstance(block, dict):
                    return
                btype = block.get("type")
                if btype in ("tool_use", "server_tool_use", "mcp_tool_use"):
                    tid = str(block.get("id") or f"claude-block-{idx}")
                    name = str(block.get("name") or "tool")
                    self._claude_blocks[idx] = {"kind": "tool", "id": tid, "name": name, "buf": ""}
                    summary = _tool_summary(name, block.get("input"))
                    self._upsert_tool(tid, name, "running", summary, events)
                elif btype == "text":
                    self._claude_blocks[idx] = {"kind": "text"}
                    initial = block.get("text")
                    if isinstance(initial, str) and initial:
                        self._claude_msg_streamed = True
                        self._emit_claude_delta(initial, events)
                elif btype == "thinking":
                    self._claude_blocks[idx] = {"kind": "thinking"}
                    if not self._claude_thinking_emitted:
                        self._claude_thinking_emitted = True
                        events.append({"type": "status", "phase": "thinking", "detail": ""})
            elif itype == "content_block_delta":
                idx = inner.get("index")
                delta = inner.get("delta")
                if not isinstance(delta, dict):
                    return
                dtype = delta.get("type")
                if dtype == "text_delta":
                    chunk = delta.get("text")
                    if isinstance(chunk, str) and chunk:
                        self._claude_msg_streamed = True
                        self._emit_claude_delta(chunk, events)
                elif dtype == "input_json_delta" and isinstance(idx, int):
                    info = self._claude_blocks.get(idx)
                    partial = delta.get("partial_json")
                    if info and info.get("kind") == "tool" and isinstance(partial, str):
                        if len(info["buf"]) < INPUT_JSON_BUF_LIMIT:
                            info["buf"] += partial[: INPUT_JSON_BUF_LIMIT - len(info["buf"])]
                elif dtype == "thinking_delta" and not self._claude_thinking_emitted:
                    self._claude_thinking_emitted = True
                    events.append({"type": "status", "phase": "thinking", "detail": ""})
            elif itype == "content_block_stop":
                idx = inner.get("index")
                info = self._claude_blocks.get(idx) if isinstance(idx, int) else None
                if info and info.get("kind") == "tool" and info["buf"]:
                    try:
                        parsed = json.loads(info["buf"])
                    except ValueError:
                        parsed = None
                    if isinstance(parsed, dict):
                        summary = _tool_summary(info["name"], parsed)
                        if summary:
                            cur = next((t for t in self.tools if t["id"] == info["id"]), None)
                            status = cur["status"] if cur else "running"
                            self._upsert_tool(info["id"], info["name"], status, summary, events)
        elif ev_type == "assistant":
            msg = ev.get("message")
            content = msg.get("content") if isinstance(msg, dict) else None
            if not isinstance(content, list):
                return
            for block in content:
                if not isinstance(block, dict):
                    continue
                btype = block.get("type")
                if btype == "text" and not self._claude_msg_streamed:
                    chunk = block.get("text")
                    if isinstance(chunk, str) and chunk:
                        if self.text and not self.text.endswith("\n") and not chunk.startswith("\n"):
                            self._emit_delta("\n\n", events)
                        self._emit_delta(chunk, events)
                elif btype in ("tool_use", "server_tool_use", "mcp_tool_use"):
                    tid = str(block.get("id") or f"claude-tool-{len(self.tools)}")
                    name = str(block.get("name") or "tool")
                    summary = _tool_summary(name, block.get("input"))
                    cur = next((t for t in self.tools if t["id"] == tid), None)
                    status = cur["status"] if cur else "running"
                    self._upsert_tool(tid, name, status, summary, events)
            self._claude_msg_streamed = False
        elif ev_type == "user":
            msg = ev.get("message")
            content = msg.get("content") if isinstance(msg, dict) else None
            if not isinstance(content, list):
                return
            for block in content:
                if isinstance(block, dict) and block.get("type") == "tool_result":
                    tid = block.get("tool_use_id")
                    if isinstance(tid, str) and tid in self._tool_index:
                        existing = self.tools[self._tool_index[tid]]
                        is_err = bool(block.get("is_error"))
                        status = "failed" if is_err else "completed"
                        err_text = self._error_text(block.get("content")) if is_err else ""
                        self._upsert_tool(tid, existing["name"], status, existing["summary"], events, error=err_text)
        elif ev_type == "result":
            is_err = bool(ev.get("is_error"))
            self._finish_running_tools("failed" if is_err else "completed", events)
            res_text = ev.get("result")
            if not is_err and isinstance(res_text, str):
                self.final_text = res_text
                if not self.text and res_text:
                    self._emit_delta(res_text, events)
            if is_err:
                detail = _compact(res_text if isinstance(res_text, str) else ev.get("subtype") or "", 200)
                events.append({"type": "status", "phase": "error", "detail": detail})

    # ---- Codex (codex exec --json + stderr fallback) ----

    def _parse_codex_json(self, ev: dict, events: list[dict]) -> None:
        ev_type = ev.get("type")
        if ev_type == "turn.started":
            events.append({"type": "status", "phase": "working", "detail": ""})
            return
        if ev_type in ("item.agentMessage.delta", "agent_message_delta", "response.output_text.delta"):
            delta = ev.get("delta")
            if isinstance(delta, str) and delta:
                iid = str(ev.get("item_id") or ev.get("id") or "default")
                prev = self._codex_msg_len.get(iid, 0)
                if self.text and prev == 0 and not self.text.endswith("\n") and not delta.startswith("\n"):
                    self._emit_delta("\n\n", events)
                self._codex_msg_len[iid] = prev + len(delta)
                self._emit_delta(delta, events)
            return
        if ev_type in ("item.started", "item.updated", "item.completed"):
            item = ev.get("item")
            if not isinstance(item, dict):
                return
            itype = str(item.get("type") or "item")
            raw_id = item.get("id") or item.get("call_id")
            if raw_id:
                iid = str(raw_id)
            elif ev_type == "item.started" or itype not in self._codex_anon_active:
                self._codex_anon_seq += 1
                iid = f"codex-{itype}-{self._codex_anon_seq}"
                if ev_type != "item.completed":
                    self._codex_anon_active[itype] = iid
            else:
                iid = self._codex_anon_active.pop(itype) if ev_type == "item.completed" else self._codex_anon_active[itype]
            completed = ev_type == "item.completed"
            if itype == "agent_message":
                text = item.get("text")
                if isinstance(text, str):
                    prev = self._codex_msg_len.get(iid, 0)
                    if len(text) > prev:
                        if self.text and prev == 0 and not self.text.endswith("\n") and not text.startswith("\n"):
                            self._emit_delta("\n\n", events)
                        self._codex_msg_len[iid] = len(text)
                        self._emit_delta(text[prev:], events)
                    if completed and text:
                        self.final_text = text
                return
            if itype == "reasoning":
                events.append({"type": "status", "phase": "thinking", "detail": _compact(item.get("text") or "", 120)})
                return
            tool_spec = self._codex_tool_spec(item, completed)
            if tool_spec is not None:
                self._codex_json_tools = True
                name, status, summary = tool_spec
                err_text = ""
                if status == "failed":
                    err_text = self._error_text(item.get("error")) or self._error_text(item.get("aggregated_output"))
                    if not err_text and type(item.get("exit_code")) is int and item.get("exit_code") != 0:
                        err_text = f"exit {item['exit_code']}"
                self._upsert_tool(iid, name, status, summary, events, error=err_text)
            return
        if ev_type == "turn.completed":
            self._finish_running_tools("completed", events)
        elif ev_type in ("turn.failed", "error"):
            self._finish_running_tools("failed", events)
            err_obj = ev.get("error")
            detail = err_obj.get("message") if isinstance(err_obj, dict) else (ev.get("message") or err_obj or "")
            events.append({"type": "status", "phase": "error", "detail": _compact(str(detail), 200)})

    @staticmethod
    def _codex_tool_spec(item: dict, completed: bool) -> tuple[str, str, str] | None:
        itype = item.get("type")
        raw_status = str(item.get("status") or "").lower()
        exit_code = item.get("exit_code")
        if raw_status in _CODEX_TOOL_STATUS_FAIL or (type(exit_code) is int and exit_code != 0) or item.get("error"):
            status = "failed"
        elif completed or raw_status in _CODEX_TOOL_STATUS_DONE:
            status = "completed"
        else:
            status = "running"

        if itype == "command_execution":
            return "command_execution", status, _compact(item.get("command") or "", SUMMARY_LIMIT)
        if itype == "mcp_tool_call":
            server = item.get("server")
            tool = item.get("tool") or item.get("name") or "mcp"
            name = f"{server}.{tool}" if isinstance(server, str) and server else str(tool)
            return name, status, _tool_summary(name, item.get("arguments") or item.get("input"))
        if itype == "file_change":
            changes = item.get("changes")
            names = []
            if isinstance(changes, list):
                for c in changes:
                    if isinstance(c, dict) and isinstance(c.get("path"), str):
                        names.append(Path(c["path"]).name or c["path"])
            summary = ", ".join(names[:3])
            if len(names) > 3:
                summary += f" (+{len(names) - 3})"
            return "file_change", status, _compact(summary, SUMMARY_LIMIT)
        if itype == "web_search":
            return "web_search", status, _compact(item.get("query") or "", SUMMARY_LIMIT)
        if itype in ("function_call", "custom_tool_call", "local_shell_call"):
            name = str(item.get("name") or itype)
            return name, status, _tool_summary(name, item.get("arguments") or item.get("input"))
        return None

    def _parse_codex_stderr(self, line: str, events: list[dict]) -> None:
        stripped = line.strip()
        if not stripped:
            return
        if self._codex_stderr_exec_pending:
            self._codex_stderr_exec_pending = False
            self._codex_stderr_seq += 1
            self._upsert_tool(
                f"codex-err-{self._codex_stderr_seq}",
                "command_execution",
                "running",
                _compact(stripped, SUMMARY_LIMIT),
                events,
            )
            return
        if stripped == "exec":
            self._codex_stderr_exec_pending = True
            return
        if stripped == "thinking":
            events.append({"type": "status", "phase": "thinking", "detail": ""})
            return
        if stripped.startswith("succeeded in "):
            self._finish_last_stderr_tool("completed", events)
            return
        if m := _CODEX_EXITED_RE.match(stripped):
            code = int(m.group(1))
            self._finish_last_stderr_tool(
                "completed" if code == 0 else "failed",
                events,
                error=f"exit {code}" if code != 0 else "",
            )
            return
        if m := _CODEX_MCP_RE.match(stripped):
            self._codex_stderr_seq += 1
            self._upsert_tool(
                f"codex-err-{self._codex_stderr_seq}",
                m.group(1),
                "running",
                "",
                events,
            )

    def _finish_last_stderr_tool(self, status: str, events: list[dict], *, error: str = "") -> None:
        for t in reversed(self.tools):
            if t["id"].startswith("codex-err-") and t["status"] == "running":
                self._upsert_tool(t["id"], t["name"], status, t["summary"], events, error=error)
                return


def extract_final_text(log: Path, agent: str | None, *, plain_fallback: bool = True) -> str:
    """Extract clean assistant response text from a stream-json log, or fall back to plain text."""
    reader = TurnStreamReader(log, agent)
    reader.poll(eof=True)
    if reader._saw_json:
        return (reader.final_text or reader.text).strip()
    if not plain_fallback:
        return ""
    try:
        return log.read_text(errors="replace").strip()
    except OSError:
        return ""
