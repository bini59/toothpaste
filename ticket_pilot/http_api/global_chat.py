"""HTTP handlers for global standalone chat (#chat) sessions and SSE streaming."""
from __future__ import annotations

import json
import sqlite3
import time
from collections.abc import Callable
from contextlib import closing
from typing import Any, cast

from .. import global_chat as GC
from .. import lan as L
from .. import runner as R
from ..storage.db import db
from . import stream

STREAM_POLL_INTERVAL = 0.08
STREAM_DB_INTERVAL = 0.4


def _respond(req: Any, operation: Callable[[], dict[str, Any]]) -> Any:
    try:
        result = operation()
    except GC.GlobalChatError as error:
        return req._send(error.status, {"error": str(error)})
    return req._send(200, result)


def _require_dict(body: object) -> dict[str, Any]:
    if not isinstance(body, dict):
        raise GC.GlobalChatError("요청 본문은 JSON 객체여야 해요")
    return cast(dict[str, Any], body)


def _query_opt(query: dict[str, list[str]], key: str) -> str | None:
    vals = query.get(key)
    if not vals:
        return None
    val = vals[0].strip()
    return val or None


def _query_req_str(query: dict[str, list[str]], key: str, message: str) -> str:
    val = _query_opt(query, key)
    if not val:
        raise GC.GlobalChatError(message)
    return val


def _body_str(body: dict[str, Any], key: str, *, fallback: str | None = None, message: str) -> str:
    val = body.get(key)
    if val is None and fallback is not None:
        val = body.get(fallback)
    if not isinstance(val, str) or not val.strip():
        raise GC.GlobalChatError(message)
    return val.strip()


def _body_opt_str(body: dict[str, Any], key: str) -> str | None:
    val = body.get(key)
    if val is None:
        return None
    if not isinstance(val, str):
        raise GC.GlobalChatError(f"{key}은(는) 문자열 또는 null이어야 해요")
    return val.strip() or None


def _emit_reader_events(
    emit: Callable[..., None],
    events: list[dict[str, Any]],
    active_turn: int | None,
) -> bool:
    emitted = False
    for ev in events:
        ev_type = str(ev["type"])
        payload = {k: v for k, v in ev.items() if k != "type"}
        payload["turn"] = active_turn
        emit(ev_type, payload)
        emitted = True
    return emitted


def get_conversations(req: Any) -> Any:
    def read() -> dict[str, Any]:
        with closing(db()) as con:
            return {"conversations": GC.list_chats(con)}

    return _respond(req, read)


def get_messages(req: Any) -> Any:
    def read() -> dict[str, Any]:
        chat_id = _query_req_str(req.query(), "id", "전역 대화 ID를 입력해 주세요")
        with closing(db()) as con:
            return GC.messages(con, chat_id)

    return _respond(req, read)


def get_stream(req: Any) -> Any:
    q = req.query()
    ident = _query_opt(q, "id")
    if not ident:
        return req._send(400, {"error": "전역 대화 ID를 입력해 주세요"})
    turn_raw = _query_opt(q, "turn")
    turn_id: int | None = None
    if turn_raw is not None:
        if not turn_raw.isascii() or not turn_raw.isdigit() or int(turn_raw) <= 0:
            return req._send(400, {"error": "잘못된 메시지 id예요"})
        turn_id = int(turn_raw)

    try:
        with closing(db()) as con:
            state = GC.turn_state(con, ident, turn_id)
    except GC.GlobalChatError as error:
        return req._send(error.status, {"error": str(error)})

    hub = stream.hub_for(req.server)
    close_event = hub.acquire_slot()
    if close_event is None:
        if hub.closed:
            return req._send(503, {"error": "서버가 종료 중이에요"})
        return req._send(
            503,
            {"error": "실시간 연결 한도에 도달했어요. 잠시 뒤 다시 시도하세요"},
            headers=[("Retry-After", "5")],
        )

    req.close_connection = True
    try:
        req.connection.settimeout(stream.WRITE_TIMEOUT)
    except OSError:
        pass

    seq = 0

    def emit(event_name: str, payload: dict[str, Any], *, prefix: str = "") -> None:
        nonlocal seq
        seq += 1
        frame = f"{prefix}id: {seq}\nevent: {event_name}\ndata: {json.dumps(payload, ensure_ascii=False)}\n\n".encode()
        stream.write_frame(req, frame)

    try:
        req.send_response(200)
        req.send_header("Content-Type", "text/event-stream; charset=utf-8")
        req.send_header("Cache-Control", "no-cache")
        req.send_header("Connection", "close")
        req.send_header("X-Accel-Buffering", "no")
        req.end_headers()

        handle: str | None = state["handle"]
        reader = R.open_stream(handle) if (state["running"] and handle) else None
        if reader is not None:
            reader.poll(eof=False)
        snap: dict[str, Any] = reader.snapshot() if reader is not None else {"text": "", "tools": [], "log": ""}

        emit(
            "ready",
            {
                "conversation_id": ident,
                "turn": state["turn"],
                "role": state["role"],
                "agent": state["agent"],
                "running": state["running"],
                "since": state["since"],
                "draft": state["draft"],
                **snap,
            },
            prefix=f"retry: {stream.RETRY_MS}\n",
        )

        if not state["running"]:
            emit(
                "done",
                {
                    "conversation_id": ident,
                    "turn": state["turn"],
                    "status": state["status"],
                    "failed": state["failed"],
                    "message": state["message"],
                    "draft": state["draft"],
                },
            )
            return

        active_turn: int | None = state["turn"]
        last_activity = time.monotonic()
        last_auth_check = last_activity
        last_db_check = last_activity

        while not close_event.is_set() and not hub.server_is_stopping():
            if reader is not None and _emit_reader_events(emit, reader.poll(eof=False), active_turn):
                last_activity = time.monotonic()

            now = time.monotonic()
            if not req.local and now - last_auth_check >= stream.HEARTBEAT_INTERVAL:
                try:
                    if L.session_login(req._session_token(), L.org()) is None:
                        break
                except sqlite3.Error:
                    pass
                last_auth_check = now

            if handle is None or not R.running(handle) or now - last_db_check >= STREAM_DB_INTERVAL:
                last_db_check = now
                try:
                    with closing(db()) as con:
                        state = GC.turn_state(con, ident, active_turn)
                except GC.GlobalChatNotFound:
                    emit(
                        "done",
                        {
                            "conversation_id": ident,
                            "turn": active_turn,
                            "status": "deleted",
                            "failed": False,
                            "message": None,
                            "draft": None,
                        },
                    )
                    break
                if state["handle"] and not handle:
                    handle = state["handle"]
                if reader is None and handle:
                    reader = R.open_stream(handle)
                    if reader is not None and _emit_reader_events(emit, reader.poll(eof=False), active_turn):
                        last_activity = time.monotonic()
                if not state["running"]:
                    if reader is not None:
                        _emit_reader_events(emit, reader.poll(eof=True), active_turn)
                    stream.notify(req.server)
                    emit(
                        "done",
                        {
                            "conversation_id": ident,
                            "turn": active_turn,
                            "status": state["status"],
                            "failed": state["failed"],
                            "message": state["message"],
                            "draft": state["draft"],
                        },
                    )
                    break

            if stream.peer_closed(req.connection):
                break

            now = time.monotonic()
            if now - last_activity >= stream.HEARTBEAT_INTERVAL:
                stream.write_frame(req, b": keep-alive\n\n")
                last_activity = now

            close_event.wait(timeout=STREAM_POLL_INTERVAL)
    except (BrokenPipeError, ConnectionResetError, ConnectionAbortedError, TimeoutError, OSError, ValueError):
        pass
    finally:
        hub.release_slot()


def post_new(req: Any, body: object) -> Any:
    def write() -> dict[str, Any]:
        data = _require_dict(body)
        title = _body_opt_str(data, "title")
        with closing(db()) as con:
            chat = GC.create_chat(con, title=title)
            return {"ok": True, "id": chat["id"], "chat": chat, "draft": chat["draft"]}

    return _respond(req, write)


def post_send(req: Any, body: object) -> Any:
    def write() -> dict[str, Any]:
        data = _require_dict(body)
        chat_id = _body_str(data, "id", fallback="chat_id", message="전역 대화 ID를 입력해 주세요")
        text = data.get("text")
        if not isinstance(text, str):
            raise GC.GlobalChatError(f"메시지는 1~{GC.MAX_TEXT}자로 입력해 주세요")
        with closing(db()) as con:
            res = GC.send(con, chat_id, text)
            return {"ok": True, **res}

    return _respond(req, write)


def post_stop(req: Any, body: object) -> Any:
    def write() -> dict[str, Any]:
        data = _require_dict(body)
        chat_id = _body_str(data, "id", fallback="chat_id", message="전역 대화 ID를 입력해 주세요")
        with closing(db()) as con:
            chat = GC.stop(con, chat_id)
            return {"ok": True, "chat": chat}

    return _respond(req, write)


def post_rename(req: Any, body: object) -> Any:
    def write() -> dict[str, Any]:
        data = _require_dict(body)
        chat_id = _body_str(data, "id", fallback="chat_id", message="전역 대화 ID를 입력해 주세요")
        title = data.get("title")
        if not isinstance(title, str):
            raise GC.GlobalChatError("제목을 입력해 주세요")
        with closing(db()) as con:
            chat = GC.rename_chat(con, chat_id, title)
            return {"ok": True, "chat": chat}

    return _respond(req, write)


def post_delete(req: Any, body: object) -> Any:
    def write() -> dict[str, Any]:
        data = _require_dict(body)
        chat_id = _body_str(data, "id", fallback="chat_id", message="전역 대화 ID를 입력해 주세요")
        with closing(db()) as con:
            GC.delete_chat(con, chat_id)
            return {"ok": True, "id": chat_id}

    return _respond(req, write)
