"""Project chat, attachments, SSE streaming and inbox HTTP handlers."""
import json
import mimetypes
import sqlite3
import time
from urllib.parse import quote

from .. import chat as CH
from .. import lan as L
from .. import notifications as N
from .. import runner as R
from ..storage.db import db
from ..storage.records import event
from . import stream

STREAM_POLL_INTERVAL = 0.08
STREAM_DB_INTERVAL = 0.4


def get_conversations(req):
    try:
        return req._send(200, {"conversations": CH.conversations((req.query().get("project") or [""])[0])})
    except SystemExit as e:
        return req._send(404, {"error": str(e)})


def get_main(req):
    project = (req.query().get("project") or [""])[0]
    if not project:
        return req._send(400, {"error": "project 파라미터가 필요해요"})
    try:
        return req._send(200, {"conversation": CH.main_conversation(project)})
    except SystemExit as e:
        return req._send(404, {"error": str(e)})


def get_memory(req):
    project = (req.query().get("project") or [""])[0]
    if not project:
        return req._send(400, {"error": "project 파라미터가 필요해요"})
    try:
        return req._send(200, CH.get_memory(project))
    except SystemExit as e:
        return req._send(404, {"error": str(e)})


def put_memory(req, body):
    if not isinstance(body, dict):
        return req._send(400, {"error": "잘못된 요청이에요"})
    project = body.get("project") if body.get("project") is not None else body.get("project_id")
    if not isinstance(project, str) or not project.strip():
        return req._send(400, {"error": "project 파라미터가 필요해요"})
    content = body.get("content")
    if not isinstance(content, str):
        return req._send(400, {"error": "content 파라미터는 문자열이어야 해요"})
    mem = CH.set_memory(project.strip(), content, updated_by=req.actor)
    return req._send(200, {"ok": True, **mem})


def get_search(req):
    q = req.query()
    project = (q.get("project") or [""])[0]
    if not project:
        return req._send(400, {"error": "project 파라미터가 필요해요"})
    query = (q.get("q") or [""])[0]
    limit_raw = (q.get("limit") or [""])[0]
    limit = CH.SEARCH_DEFAULT_LIMIT
    if limit_raw != "":
        if not limit_raw.isascii() or not limit_raw.isdigit() or int(limit_raw) <= 0:
            return req._send(400, {"error": "limit은 1 이상의 정수여야 해요"})
        limit = int(limit_raw)
    try:
        results = CH.search_messages(query, project=project, limit=limit)
    except SystemExit as e:
        return req._send(404, {"error": str(e)})
    return req._send(200, {"project_id": project, "query": query, "results": results})


def get_messages(req):
    q = req.query(keep_blank_values=True)
    ident = (q.get("id") or [""])[0]
    limit = None
    if "limit" in q:
        limit_raw = (q.get("limit") or [""])[0]
        if not limit_raw.isascii() or not limit_raw.isdigit() or int(limit_raw) <= 0:
            return req._send(400, {"error": "limit은 1 이상의 정수여야 해요"})
        limit = int(limit_raw)
    before = None
    if "before" in q:
        before_raw = (q.get("before") or [""])[0]
        if not before_raw.isascii() or not before_raw.isdigit() or int(before_raw) <= 0:
            return req._send(400, {"error": "before는 1 이상의 정수여야 해요"})
        before = int(before_raw)
        if before > (1 << 63) - 1:
            return req._send(400, {"error": "before 값이 허용 범위를 벗어났어요"})
    try:
        return req._send(200, CH.messages(ident, limit=limit, before=before))
    except SystemExit as e:
        return req._send(404, {"error": str(e)})


def get_stream(req):
    q = req.query()
    ident = (q.get("id") or [""])[0]
    turn_raw = (q.get("turn") or [""])[0]
    turn_id = None
    if turn_raw != "":
        if not turn_raw.isascii() or not turn_raw.isdigit() or int(turn_raw) <= 0:
            return req._send(400, {"error": "잘못된 메시지 id예요"})
        turn_id = int(turn_raw)
    try:
        state = CH.turn_state(ident, turn_id)
    except SystemExit as e:
        return req._send(404, {"error": str(e)})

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

    def emit(event_name: str, payload: dict, *, prefix: str = "") -> None:
        nonlocal seq
        seq += 1
        frame = f"{prefix}id: {seq}\nevent: {event_name}\ndata: {json.dumps(payload, ensure_ascii=False)}\n\n".encode()
        stream._write_frame(req, frame)

    try:
        req.send_response(200)
        req.send_header("Content-Type", "text/event-stream; charset=utf-8")
        req.send_header("Cache-Control", "no-cache")
        req.send_header("Connection", "close")
        req.send_header("X-Accel-Buffering", "no")
        req.end_headers()

        reader = (
            R.open_stream(state["handle"])
            if (state["running"] and state["handle"] and state["role"] == "assistant")
            else None
        )
        if reader is not None:
            reader.poll(eof=False)
        snap = reader.snapshot() if reader is not None else {"text": "", "tools": [], "log": ""}

        emit(
            "ready",
            {
                "conversation_id": ident,
                "turn": state["turn"],
                "role": state["role"],
                "agent": state["agent"],
                "running": state["running"],
                "since": state["since"],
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
                },
            )
            return

        active_turn = state["turn"]
        handle = state["handle"]
        role = state["role"]
        if role == "compaction":
            emit("status", {"turn": active_turn, "phase": "compacting", "detail": ""})

        last_activity = time.monotonic()
        last_auth_check = last_activity
        last_db_check = last_activity

        while not close_event.is_set() and not hub._server_is_stopping():
            if reader is not None:
                for ev in reader.poll(eof=False):
                    ev_type = ev["type"]
                    payload = {k: v for k, v in ev.items() if k != "type"}
                    payload["turn"] = active_turn
                    emit(ev_type, payload)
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
                    state = CH.turn_state(ident, active_turn)
                except SystemExit:
                    emit(
                        "done",
                        {
                            "conversation_id": ident,
                            "turn": active_turn,
                            "status": "deleted",
                            "failed": False,
                            "message": None,
                        },
                    )
                    break
                if state["handle"] and not handle:
                    handle = state["handle"]
                if role == "assistant" and reader is None and handle:
                    reader = R.open_stream(handle)
                    if reader is not None:
                        for ev in reader.poll(eof=False):
                            ev_type = ev["type"]
                            payload = {k: v for k, v in ev.items() if k != "type"}
                            payload["turn"] = active_turn
                            emit(ev_type, payload)
                            last_activity = time.monotonic()
                if not state["running"]:
                    if reader is not None:
                        for ev in reader.poll(eof=True):
                            ev_type = ev["type"]
                            payload = {k: v for k, v in ev.items() if k != "type"}
                            payload["turn"] = active_turn
                            emit(ev_type, payload)
                    stream.notify(req.server)
                    emit(
                        "done",
                        {
                            "conversation_id": ident,
                            "turn": active_turn,
                            "status": state["status"],
                            "failed": state["failed"],
                            "message": state["message"],
                        },
                    )
                    break

            if stream._peer_closed(req.connection):
                break

            now = time.monotonic()
            if now - last_activity >= stream.HEARTBEAT_INTERVAL:
                stream._write_frame(req, b": keep-alive\n\n")
                last_activity = now

            close_event.wait(timeout=STREAM_POLL_INTERVAL)
    except (BrokenPipeError, ConnectionResetError, ConnectionAbortedError, TimeoutError, OSError, ValueError):
        pass
    finally:
        hub.release_slot()


def get_compactions(req):
    period = req.query().get("days", ["30"])[0]
    if period not in ("7", "30", "90", "all"):
        return req._send(400, {"error": "기간은 7일, 30일, 90일 또는 전체로 선택해 주세요"})
    return req._send(200, CH.compaction_metrics(None if period == "all" else int(period)))


def _split_query_values(values: list[str]) -> list[str]:
    out = []
    for raw in values:
        for part in raw.split(","):
            part = part.strip()
            if part:
                out.append(part)
    return out


def get_inbox(req):
    q = req.query()
    raw_priorities = _split_query_values(q.get("priority") or [])
    raw_kinds = _split_query_values(q.get("kind") or [])
    priorities = None
    if raw_priorities:
        try:
            priorities = N.check_priorities(raw_priorities)
        except SystemExit as e:
            return req._send(400, {"error": str(e)})
    kinds = frozenset(raw_kinds) if raw_kinds else None
    all_alerts = N.unread()
    summary = N.summarize(all_alerts)
    alerts = [
        a for a in all_alerts
        if (priorities is None or a["priority"] in priorities)
        and (kinds is None or a["kind"] in kinds)
    ]
    return req._send(200, {
        "items": CH.inbox(),
        "notifications": alerts,
        "notifications_summary": summary,
        "notifications_push_min_priority": N.push_min_priority(),
    })


def get_file(req):
    # a chat attachment (chat.file_path: only files inside data/chat-uploads/<conversation>/). Only images,
    # pdf and plain text open inline; anything else (html, svg, ...) downloads so it never runs as this origin
    q = req.query()
    f = CH.file_path((q.get("id") or [""])[0], (q.get("name") or [""])[0])
    if not f:
        return req._send(404, {"error": "not found"})
    ctype = mimetypes.guess_type(f.name)[0] or ""
    inline = ctype in CH.IMAGES or ctype in ("application/pdf", "text/plain")
    req.send_response(200)
    req.send_header("Content-Type", (ctype + "; charset=utf-8" if ctype == "text/plain" else ctype)
                     if inline else "application/octet-stream")
    req.send_header("Content-Disposition",
                     f"{'inline' if inline else 'attachment'}; filename*=UTF-8''{quote(f.name.split('-', 1)[-1])}")
    req.send_header("X-Content-Type-Options", "nosniff")
    if getattr(req, "_file_token_auth", False):
        req.send_header("Cache-Control", "private, no-store")
        req.send_header("Referrer-Policy", "no-referrer")
    else:
        req.send_header("Cache-Control", "private, max-age=86400")
    req.end_headers()
    return req.wfile.write(f.read_bytes())


def post_file_token(req, body):
    if not isinstance(body, dict):
        return req._send(400, {"error": "잘못된 요청이에요"})
    ident = str(body.get("id") or "")
    name = str(body.get("name") or "")
    if not CH.file_path(ident, name):
        return req._send(404, {"error": "not found"})
    issued = L.issue_file_token(ident, name, sid=None if req.local else req._session_token())
    return req._send(200, {**issued, "url": f"/api/chat/file?id={quote(ident, safe='')}&name={quote(name, safe='')}&ft={quote(issued['token'], safe='')}"})


def post_new(req, body):
    agent = body.get("agent") if isinstance(body, dict) else None
    ident = CH.create(body["project"], body.get("repo") or None, agent=agent)
    return req._send(200, {"ok": True, "id": ident})


def post_agent(req, body):
    if not isinstance(body, dict):
        return req._send(400, {"error": "잘못된 요청이에요"})
    ident = body.get("id")
    project = body.get("project") if body.get("project") is not None else body.get("project_id")
    if ident is not None and (not isinstance(ident, str) or not ident.strip()):
        return req._send(400, {"error": "잘못된 대화 id예요"})
    if project is not None and (not isinstance(project, str) or not project.strip()):
        return req._send(400, {"error": "project 파라미터가 올바르지 않아요"})
    ident_clean = ident.strip() if isinstance(ident, str) else None
    project_clean = project.strip() if isinstance(project, str) else None
    if not ident_clean and not project_clean:
        return req._send(400, {"error": "project 또는 id 파라미터가 필요해요"})
    if "agent" in body:
        agent = body.get("agent")
    else:
        allowed_flat = {"id", "project", "project_id", "tool", "model", "effort", "ultracode"}
        extra = sorted(set(body) - allowed_flat)
        if extra:
            return req._send(400, {"error": f"알 수 없는 파라미터예요: {', '.join(extra)}"})
        agent = {k: body[k] for k in ("tool", "model", "effort", "ultracode") if k in body}
        if not agent:
            return req._send(400, {"error": "agent 파라미터가 필요해요"})
    res = CH.set_agent(ident=ident_clean, project=project_clean, agent=agent)
    con = db()
    event(con, "chat", f"chat {res['id']}: agent updated")
    con.commit()
    return req._send(200, res)


def post_send(req, body):
    send_kwargs = {"agent": body["agent"]} if isinstance(body, dict) and "agent" in body else {}
    turn = CH.send(body["id"], body.get("text") or "", body.get("files") or None, **send_kwargs)
    con = db()
    event(con, "chat", f"chat {body['id']}: message sent")
    con.commit()
    return req._send(200, {"ok": True, "turn": turn})


def post_rename(req, body):
    CH.rename(body["id"], body.get("title") or "")
    return req._send(200, {"ok": True})


def post_stop(req, body):
    CH.stop(body["id"])
    return req._send(200, {"ok": True})


def post_reset(req, body):
    if not isinstance(body, dict):
        return req._send(400, {"error": "잘못된 요청이에요"})
    ident = body.get("id")
    project = body.get("project") if body.get("project") is not None else body.get("project_id")
    if ident is not None and (not isinstance(ident, str) or not ident.strip()):
        return req._send(400, {"error": "잘못된 대화 id예요"})
    if project is not None and (not isinstance(project, str) or not project.strip()):
        return req._send(400, {"error": "project 파라미터가 올바르지 않아요"})
    ident_clean = ident.strip() if isinstance(ident, str) else None
    project_clean = project.strip() if isinstance(project, str) else None
    if not ident_clean and not project_clean:
        return req._send(400, {"error": "project 또는 id 파라미터가 필요해요"})
    res = CH.reset(project=project_clean, ident=ident_clean)
    con = db()
    event(con, "chat", f"chat {res['id']}: session reset")
    con.commit()
    return req._send(200, res)


def post_read(req, body):
    CH.read(body["id"], body.get("upto"))
    return req._send(200, {"ok": True})


def post_read_all(req, body):
    if not isinstance(body, dict):
        return req._send(400, {"error": "잘못된 요청이에요"})
    upto = body.get("notifications_upto")  # 수신함 alerts listed with them (TP-105)
    pri = body.get("notifications_priority") if body.get("notifications_priority") is not None else body.get("priority")
    if upto is not None:
        N.check_id(upto)  # before the chat marks commit
    if pri is not None:
        N.check_priorities(pri)
    items = body.get("items")
    if items is not None or (upto is None and pri is None):
        CH.read_all(items)
    if upto is not None:
        N.read_all(upto, priority=pri)
    elif pri is not None:
        N.read_all(priority=pri)
    return req._send(200, {"ok": True})


def post_notifications_read(req, body):
    N.read(body.get("id"))
    return req._send(200, {"ok": True})


def post_notifications_read_all(req, body):
    if not isinstance(body, dict):
        return req._send(400, {"error": "잘못된 요청이에요"})
    upto = body.get("upto") if body.get("upto") is not None else body.get("notifications_upto")
    pri = body.get("priority") if body.get("priority") is not None else body.get("priorities")
    marked = N.read_all(upto, priority=pri)
    return req._send(200, {"ok": True, "marked": marked})


def post_delete(req, body):
    CH.delete(body["id"])
    return req._send(200, {"ok": True})


def post_btw_send(req, body):
    if not isinstance(body, dict):
        return req._send(400, {"error": "잘못된 요청이에요"})
    project = body.get("project") if body.get("project") is not None else body.get("project_id")
    thread_id = body.get("thread_id")
    text = body.get("text")
    if project is not None and not isinstance(project, str):
        return req._send(400, {"error": "project 파라미터는 문자열이어야 해요"})
    if thread_id is not None and not isinstance(thread_id, str):
        return req._send(400, {"error": "thread_id 파라미터는 문자열이어야 해요"})
    if text is not None and not isinstance(text, str):
        return req._send(400, {"error": "text 파라미터는 문자열이어야 해요"})
    result = CH.btw_send(
        project.strip() if isinstance(project, str) and project.strip() else None,
        text or "",
        thread_id=thread_id.strip() if isinstance(thread_id, str) and thread_id.strip() else None,
        files=body.get("files") or None,
    )
    return req._send(200, {"ok": True, **result})


def get_btw_stream(req):
    q = req.query()
    thread_id = (q.get("thread_id") or [""])[0]
    if not thread_id:
        return req._send(400, {"error": "thread_id 파라미터가 필요해요"})
    msg_raw = (q.get("message_id") or q.get("turn") or [""])[0]
    message_id = None
    if msg_raw != "":
        if not msg_raw.isascii() or not msg_raw.isdigit() or int(msg_raw) <= 0:
            return req._send(400, {"error": "잘못된 메시지 id예요"})
        message_id = int(msg_raw)
    try:
        state = CH.btw_state(thread_id, message_id)
    except SystemExit as e:
        return req._send(404, {"error": str(e)})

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

    def emit(event_name: str, payload: dict, *, prefix: str = "") -> None:
        nonlocal seq
        seq += 1
        frame = f"{prefix}id: {seq}\nevent: {event_name}\ndata: {json.dumps(payload, ensure_ascii=False)}\n\n".encode()
        stream._write_frame(req, frame)

    try:
        req.send_response(200)
        req.send_header("Content-Type", "text/event-stream; charset=utf-8")
        req.send_header("Cache-Control", "no-cache")
        req.send_header("Connection", "close")
        req.send_header("X-Accel-Buffering", "no")
        req.end_headers()

        reader = R.open_stream(state["handle"]) if (state["running"] and state["handle"]) else None
        if reader is not None:
            reader.poll(eof=False)
        snap = reader.snapshot() if reader is not None else {"text": "", "tools": [], "log": ""}

        emit(
            "ready",
            {
                "thread_id": thread_id,
                "project_id": state["project_id"],
                "mode": state["mode"],
                "message_id": state["message_id"],
                "turn": state["turn"],
                "agent": state["agent"],
                "running": state["running"],
                "since": state["since"],
                "messages": state["messages"],
                **snap,
            },
            prefix=f"retry: {stream.RETRY_MS}\n",
        )

        if not state["running"]:
            emit(
                "done",
                {
                    "thread_id": thread_id,
                    "message_id": state["message_id"],
                    "turn": state["turn"],
                    "status": state["status"],
                    "failed": state["failed"],
                    "message": state["message"],
                    "messages": state["messages"],
                },
            )
            return

        active_msg = state["message_id"]
        handle = state["handle"]
        last_activity = time.monotonic()
        last_auth_check = last_activity
        last_state_check = last_activity

        while not close_event.is_set() and not hub._server_is_stopping():
            if reader is not None:
                for ev in reader.poll(eof=False):
                    ev_type = ev["type"]
                    payload = {k: v for k, v in ev.items() if k != "type"}
                    payload["thread_id"] = thread_id
                    payload["message_id"] = active_msg
                    payload["turn"] = active_msg
                    emit(ev_type, payload)
                    last_activity = time.monotonic()

            now = time.monotonic()
            if not req.local and now - last_auth_check >= stream.HEARTBEAT_INTERVAL:
                try:
                    if L.session_login(req._session_token(), L.org()) is None:
                        break
                except sqlite3.Error:
                    pass
                last_auth_check = now

            if handle is None or not R.running(handle) or now - last_state_check >= STREAM_DB_INTERVAL:
                last_state_check = now
                try:
                    state = CH.btw_state(thread_id, active_msg)
                except SystemExit:
                    emit(
                        "done",
                        {
                            "thread_id": thread_id,
                            "message_id": active_msg,
                            "turn": active_msg,
                            "status": "deleted",
                            "failed": False,
                            "message": None,
                            "messages": [],
                        },
                    )
                    break
                if state["handle"] and not handle:
                    handle = state["handle"]
                if reader is None and handle:
                    reader = R.open_stream(handle)
                    if reader is not None:
                        for ev in reader.poll(eof=False):
                            ev_type = ev["type"]
                            payload = {k: v for k, v in ev.items() if k != "type"}
                            payload["thread_id"] = thread_id
                            payload["message_id"] = active_msg
                            payload["turn"] = active_msg
                            emit(ev_type, payload)
                            last_activity = time.monotonic()
                if not state["running"]:
                    if reader is not None:
                        for ev in reader.poll(eof=True):
                            ev_type = ev["type"]
                            payload = {k: v for k, v in ev.items() if k != "type"}
                            payload["thread_id"] = thread_id
                            payload["message_id"] = active_msg
                            payload["turn"] = active_msg
                            emit(ev_type, payload)
                    emit(
                        "done",
                        {
                            "thread_id": thread_id,
                            "message_id": active_msg,
                            "turn": active_msg,
                            "status": state["status"],
                            "failed": state["failed"],
                            "message": state["message"],
                            "messages": state["messages"],
                        },
                    )
                    break

            if stream._peer_closed(req.connection):
                break

            now = time.monotonic()
            if now - last_activity >= stream.HEARTBEAT_INTERVAL:
                stream._write_frame(req, b": keep-alive\n\n")
                last_activity = now

            close_event.wait(timeout=STREAM_POLL_INTERVAL)
    except (BrokenPipeError, ConnectionResetError, ConnectionAbortedError, TimeoutError, OSError, ValueError):
        pass
    finally:
        hub.release_slot()


def post_btw_stop(req, body):
    if not isinstance(body, dict):
        return req._send(400, {"error": "잘못된 요청이에요"})
    thread_id = body.get("thread_id")
    if not isinstance(thread_id, str) or not thread_id.strip():
        return req._send(400, {"error": "thread_id 파라미터가 필요해요"})
    try:
        return req._send(200, CH.btw_stop(thread_id.strip()))
    except SystemExit as e:
        return req._send(404, {"error": str(e)})


def delete_btw(req, body=None):
    thread_id = (req.query().get("thread_id") or [""])[0]
    if not thread_id and isinstance(body, dict) and isinstance(body.get("thread_id"), str):
        thread_id = body["thread_id"]
    if not thread_id.strip():
        return req._send(400, {"error": "thread_id 파라미터가 필요해요"})
    try:
        return req._send(200, CH.btw_delete(thread_id.strip()))
    except SystemExit as e:
        return req._send(404, {"error": str(e)})


def post_btw_promote(req, body):
    if not isinstance(body, dict):
        return req._send(400, {"error": "잘못된 요청이에요"})
    thread_id = body.get("thread_id")
    project = body.get("project") if body.get("project") is not None else body.get("project_id")
    text = body.get("text")
    message_id = body.get("message_id")
    mode = body.get("mode") or "append"
    if thread_id is not None and not isinstance(thread_id, str):
        return req._send(400, {"error": "thread_id 파라미터는 문자열이어야 해요"})
    if project is not None and not isinstance(project, str):
        return req._send(400, {"error": "project 파라미터는 문자열이어야 해요"})
    if text is not None and not isinstance(text, str):
        return req._send(400, {"error": "text 파라미터는 문자열이어야 해요"})
    if message_id is not None and (isinstance(message_id, bool) or not isinstance(message_id, int) or message_id <= 0):
        return req._send(400, {"error": "잘못된 메시지 id예요"})
    if not isinstance(mode, str):
        return req._send(400, {"error": "mode는 문자열이어야 해요"})
    mem = CH.btw_promote(
        thread_id=thread_id.strip() if isinstance(thread_id, str) and thread_id.strip() else None,
        message_id=message_id,
        project=project.strip() if isinstance(project, str) and project.strip() else None,
        text=text,
        mode=mode,
        updated_by=req.actor,
    )
    return req._send(200, {"ok": True, **mem})
