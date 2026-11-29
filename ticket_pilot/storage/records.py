"""Shared event log and metadata operations on an open connection."""

import json
import threading
from datetime import datetime, timezone


def now() -> str:
    return datetime.now(timezone.utc).isoformat(timespec="seconds")


_ACTOR = threading.local()


def set_actor(name: str | None):
    """The dashboard sets this per request thread (server.H._gate); event() records it."""
    _ACTOR.name = name


def current_actor() -> str | None:
    return getattr(_ACTOR, "name", None)


def event(con, kind: str, message: str, ticket_gid: str | None = None, *, detail=None, block_id=None):
    cur = con.execute("INSERT INTO events(ts,kind,ticket_gid,message,actor) VALUES(?,?,?,?,?)",
                      (now(), kind, ticket_gid, message, current_actor()))
    if detail is not None or block_id is not None:
        con.execute("INSERT INTO ticket_history_event_details(event_id,detail,block_id) VALUES(?,?,?)",
                    (cur.lastrowid, detail, block_id))


def preserve_pending_reply(con, ticket, block_id):
    """An answer queued before reply events stored the text still has it in tickets.reply."""
    if ticket["reply"]:
        con.execute("""INSERT INTO ticket_history_event_details(event_id,detail,block_id)
                       SELECT id,?,? FROM (SELECT id,message FROM events WHERE ticket_gid=? AND kind='reply'
                                          ORDER BY id DESC LIMIT 1)
                       WHERE message LIKE '%: BLOCKED answered'
                       ON CONFLICT(event_id) DO UPDATE SET detail=excluded.detail,
                         block_id=COALESCE(ticket_history_event_details.block_id, excluded.block_id)
                       WHERE ticket_history_event_details.detail IS NULL""",
                    (ticket["reply"], block_id, ticket["gid"]))


def meta_set(con, k: str, v):
    con.execute("INSERT INTO meta(k,v) VALUES(?,?) ON CONFLICT(k) DO UPDATE SET v=excluded.v", (k, json.dumps(v)))


def meta_get(con, k: str, default=None):
    r = con.execute("SELECT v FROM meta WHERE k=?", (k,)).fetchone()
    return json.loads(r["v"]) if r else default
