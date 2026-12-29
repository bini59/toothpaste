"""Shared event log, notification priority helpers, and metadata operations on an open connection."""

from contextlib import contextmanager
import json
import threading
import time
import uuid

from ..effects import active_clock, active_effects

NOTIFICATION_PRIORITIES = ("urgent", "action", "info")
NOTIFICATION_PRIORITY_SET = frozenset(NOTIFICATION_PRIORITIES)
NOTIFICATION_PRIORITY_RANK = {"info": 0, "action": 1, "urgent": 2}
NOTIFICATION_KIND_PRIORITY = {
    "blocked": "urgent",
    "deploy_failed": "urgent",
    "doctor_alert": "urgent",
    "update_failed": "urgent",
    "routine_failed": "urgent",
    "ms_ready": "action",
    "review_approved": "action",
    "gardener_proposal": "action",
    "agent_stalled": "action",
    "deploy_done": "info",
    "ms_status_skipped": "info",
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
    return active_clock().now_iso()


_ACTOR = threading.local()
_CORR = threading.local()
_UNSET = object()


def set_actor(name: str | None):
    """The dashboard sets this per request thread (server.H._gate); event() records it."""
    _ACTOR.name = name


def current_actor() -> str | None:
    return getattr(_ACTOR, "name", None)


def new_tick_id() -> str:
    """Generate a unique correlation ID for a tick invocation."""
    eff = active_effects()
    clk = eff.clock if eff is not None else active_clock()
    stamp = clk.now_utc().strftime("%Y%m%dT%H%M%SZ")
    if eff is not None and eff.deterministic:
        suffix = f"{int(clk.monotonic() * 1000) & 0xFFFFFFFF:08x}"
    else:
        suffix = uuid.uuid4().hex[:8]
    return f"tick-{stamp}-{suffix}"


def current_correlation() -> dict[str, str | int | None]:
    """Return active thread-local correlation keys (tick_id, run_id, ticket_gid)."""
    return {
        "tick_id": getattr(_CORR, "tick_id", None),
        "run_id": getattr(_CORR, "run_id", None),
        "ticket_gid": getattr(_CORR, "ticket_gid", None),
    }


@contextmanager
def correlation_context(*, tick_id: object = _UNSET, run_id: object = _UNSET, ticket_gid: object = _UNSET):
    """Temporarily bind correlation keys on the current thread."""
    prev = current_correlation()
    if tick_id is not _UNSET:
        _CORR.tick_id = tick_id
    if run_id is not _UNSET:
        _CORR.run_id = run_id
    if ticket_gid is not _UNSET:
        _CORR.ticket_gid = ticket_gid
    try:
        yield current_correlation()
    finally:
        _CORR.tick_id = prev["tick_id"]
        _CORR.run_id = prev["run_id"]
        _CORR.ticket_gid = prev["ticket_gid"]


def event(
    con,
    kind: str,
    message: str,
    ticket_gid: str | None = None,
    *,
    detail=None,
    block_id=None,
    tick_id: str | None = None,
    run_id: int | None = None,
    data: dict | None = None,
):
    corr = current_correlation()
    eff_ticket_gid = ticket_gid if ticket_gid is not None else corr["ticket_gid"]
    eff_tick_id = tick_id if tick_id is not None else corr["tick_id"]
    eff_run_id = run_id if run_id is not None else corr["run_id"]
    data_json = json.dumps(data, ensure_ascii=False, separators=(",", ":")) if data is not None else None
    cur = con.execute(
        "INSERT INTO events(ts,kind,ticket_gid,message,actor,tick_id,run_id,data_json) VALUES(?,?,?,?,?,?,?,?)",
        (now(), kind, eff_ticket_gid, message, current_actor(), eff_tick_id, eff_run_id, data_json),
    )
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


RUN_TRANSITION_TTL_SEC = 300.0


def run_transition_key(run_id: int) -> str:
    return f"run_transition:{int(run_id)}"


def mark_run_transitioning(con, run_id: int, *, now_ts: float | None = None) -> None:
    meta_set(con, run_transition_key(run_id), time.time() if now_ts is None else now_ts)


def clear_run_transitioning(con, run_id: int) -> None:
    con.execute("DELETE FROM meta WHERE k=?", (run_transition_key(run_id),))


def is_run_transitioning(con, run_id: int, *, now_ts: float | None = None) -> bool:
    raw = meta_get(con, run_transition_key(run_id))
    if not isinstance(raw, (int, float)) or isinstance(raw, bool):
        return False
    cur = time.time() if now_ts is None else now_ts
    return (cur - float(raw)) < RUN_TRANSITION_TTL_SEC
