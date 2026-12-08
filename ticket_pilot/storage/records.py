"""Shared event log, notification priority helpers, and metadata operations on an open connection."""

import json
import threading
from datetime import datetime, timezone

NOTIFICATION_PRIORITIES = ("urgent", "action", "info")
NOTIFICATION_PRIORITY_SET = frozenset(NOTIFICATION_PRIORITIES)
NOTIFICATION_PRIORITY_RANK = {"info": 0, "action": 1, "urgent": 2}
NOTIFICATION_KIND_PRIORITY = {
    "blocked": "urgent",
    "deploy_failed": "urgent",
    "update_failed": "urgent",
    "routine_failed": "urgent",
    "ms_ready": "action",
    "review_approved": "action",
    "gardener_proposal": "action",
    "deploy_done": "info",
    "review_changes": "info",
    "gardener_ticket": "info",
    "routine_done": "info",
    "update_skipped": "info",
}


def infer_notification_priority(kind: str | None, title: str | None = None) -> str:
    """Resolve priority from a granular kind or legacy (kind, title) pair."""
    k = (kind or "").strip()
    t = title or ""
    tl = t.lower()
    if k in ("review", "review_changes") and ("막힘" in t or "blocked" in tl):
        return "urgent"
    if k in NOTIFICATION_KIND_PRIORITY:
        return NOTIFICATION_KIND_PRIORITY[k]
    if k == "deploy":
        return "urgent" if ("실패" in t or "failed" in tl or "error" in tl) else "info"
    if k == "routine":
        return "urgent" if ("실패" in t or "시간 초과" in t or "failed" in tl or "timeout" in tl) else "info"
    if k == "review":
        if "승인" in t or "approve" in tl:
            return "action"
        return "info"
    if k == "gardener":
        if "제안" in t or "승인 대기" in t or "proposal" in tl:
            return "action"
        return "info"
    return "info"


def resolve_notification_priority(kind: str | None, title: str | None = None, priority: str | None = None) -> str:
    """Return an explicit valid priority or fall back to kind/title inference."""
    if priority in NOTIFICATION_PRIORITY_SET:
        return priority
    return infer_notification_priority(kind, title)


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
