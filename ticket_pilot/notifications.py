"""수신함 alerts (TP-105, TOOTHPASTE-285): pipeline things the owner has to look at, next to unread chat replies.
  urgent:
    blocked          an agent stopped with BLOCKED (ws-set, rework cap, exit without ready): owner must answer
    deploy_failed    a release row finished failed
    update_failed    auto update did not complete within AUTO_STUCK_S
    routine_failed   a routine run finished failed/timeout
  action:
    ms_ready         every subtask of a milestone is in: owner presses 마일스톤 작업 완료
    review_approved  tp review save approved an ordinary ticket PR
    gardener_proposal codebase gardener registered approval-pending proposals
    agent_stalled    an active ticket agent appears stalled (idle, long tool, repeated cmd/error)
  info:
    deploy_done      a release row finished done, or a PR merged elsewhere is live (track)
    ms_status_skipped milestone Notion done status write skipped because another assignee has unfinished subtasks
    review_changes   tp review save requested changes (or blocked) on an ordinary ticket PR
    gardener_ticket  codebase gardener created structural-enforcement tickets
    routine_done     a routine run finished completed according to notify_mode
    update_skipped   auto update skipped because the checkout could not update"""
from __future__ import annotations

import json
from urllib.parse import quote

from . import web_push
from .config_runtime import settings
from .domain import in_milestone, is_milestone_gid, parse_milestone_gid, run_block_reason
from .project_layout import project_for_ticket, project_layout
from .storage.db import db
from .storage.records import event, now
from .storage.records import (
    NOTIFICATION_PRIORITY_RANK,
    NOTIFICATION_PRIORITY_SET,
    infer_notification_priority,
    preserve_pending_reply,
    resolve_notification_priority,
)

PRIORITY_SET = NOTIFICATION_PRIORITY_SET
PRIORITY_RANK = NOTIFICATION_PRIORITY_RANK
REVIEW_KINDS = frozenset({"review", "review_approved", "review_changes"})
infer_priority = infer_notification_priority
resolve_priority = resolve_notification_priority


def _resolve_push_href(con, kind: str, href: str, ticket_gid: str | None) -> str:
    try:
        if (kind in REVIEW_KINDS or kind in ("blocked", "agent_stalled")) and ticket_gid:
            t = con.execute("SELECT * FROM tickets WHERE gid=?", (ticket_gid,)).fetchone()
            if t:
                layout = project_layout()
                if kind in REVIEW_KINDS:
                    pr = con.execute("SELECT repo FROM prs WHERE url=?", (href,)).fetchone()
                    return review_href(con, t, pr and pr["repo"], layout) or href or "#inbox"
                project = project_for_ticket(con, t, layout)
                if project:
                    return f"#projects/{quote(project, safe='')}/blocked/{quote(t['gid'], safe='')}"
                return ticket_milestone_href(t) or t["url"] or href or "#board"
    except Exception:  # noqa: BLE001  href resolution must never block notification creation
        pass
    return href or "#inbox"


def add(
    con,
    kind: str,
    title: str,
    body: str,
    href: str,
    ticket_gid: str | None = None,
    *,
    ts=None,
    priority: str | None = None,
    push: bool = True,
) -> int:
    if priority is not None and priority not in PRIORITY_SET:
        raise ValueError(f"invalid notification priority: {priority!r}")
    resolved = resolve_priority(kind, title, priority)
    cur = con.execute(
        "INSERT INTO notifications(ts,kind,priority,ticket_gid,title,body,href) VALUES(?,?,?,?,?,?,?)",
        (ts or now(), kind, resolved, ticket_gid, title, body, href),
    )
    if cur.lastrowid is None:
        raise RuntimeError("failed to insert notification")
    nid = int(cur.lastrowid)
    if push and meets_priority(resolved):
        try:
            web_push.dispatch_notification(
                con,
                notification_id=nid,
                title=title,
                body=body,
                href=_resolve_push_href(con, kind, href, ticket_gid),
                priority=resolved,
            )
        except Exception:  # noqa: BLE001  push failures must never prevent storing the inbox notification
            pass
    return nid


def gardener(
    con,
    repo: str,
    tickets: list[str] | None = None,
    note: str = "",
    *,
    proposal_ids: list[int] | None = None,
    href: str = "#gardener",
    ts=None,
) -> int | None:
    """Create an inbox notification when gardener created tickets or registered proposals (no-op sends nothing)."""
    keys = [t.strip() for t in (tickets or []) if isinstance(t, str) and t.strip()]
    if keys:
        shown = ", ".join(keys[:3]) + (f" 외 {len(keys) - 3}건" if len(keys) > 3 else "")
        title = f"[정원사] {repo}: 티켓 {len(keys)}건 발행 ({shown})"
        return add(con, "gardener_ticket", title, (note or "").strip(), href or "#gardener", ts=ts, priority="info")
    pids = [int(pid) for pid in (proposal_ids or []) if isinstance(pid, int) and not isinstance(pid, bool) and pid > 0]
    if pids:
        title = f"[정원사] {repo}: 승인 대기 제안 {len(pids)}건 등록"
        return add(con, "gardener_proposal", title, (note or "").strip(), href or "#gardener", ts=ts, priority="action")
    return None


def milestone_href(parent_gid: str) -> str:
    return f"#milestones/{quote(parent_gid, safe=':')}"


def read_ms_ready(con, parent_gid: str) -> None:
    """A milestone's 작업 완료 alert stops being true (pressed, or a subtask in progress again): no stale one stays unread."""
    con.execute("UPDATE notifications SET read_at=? WHERE kind='ms_ready' AND href=? AND read_at IS NULL",
                (now(), milestone_href(parent_gid)))


def deploy(con, rel, status: str, reason: str | None) -> None:
    """A release row just finished (TP-138); the 배포 page shows it. Previews are the only non-production deploys."""
    where = "프리뷰" if rel["mode"] == "preview" else "프로덕션"
    if status == "done":
        keys = [p.get("key") for p in json.loads(rel["prs_json"] or "[]") if p.get("key")]
        what = ", ".join(keys[:5]) + (f" 외 {len(keys) - 5}개" if len(keys) - 5 > 0 else "") if keys else "티켓 없음"
        add(con, "deploy_done", f"{rel['repo']} {where} 배포 완료: {what}", reason or "", "#release", priority="info")
    else:
        add(con, "deploy_failed", f"{rel['repo']} {where} 배포 실패: {(reason or '')[:80]}", reason or "", "#release",
            priority="urgent")


def routine_href(routine_id: str, run_id: int | None) -> str:
    base = f"#automations/{quote(str(routine_id), safe='')}"
    return f"{base}/runs/{run_id}" if run_id is not None else base


def _has_no_alert_marker(output: str | None) -> bool:
    lines = [ln.strip() for ln in (output or "").splitlines() if ln.strip()]
    return bool(lines and lines[-1] == "[NO_ALERT]")


def _routine_body(run: dict) -> str:
    status = run.get("status")
    summary = (run.get("summary") or "").strip()
    error = (run.get("error") or "").strip()
    if status in ("failed", "timeout"):
        raw = error or summary
        lines = [ln.strip() for ln in raw.splitlines() if ln.strip()][:2]
        summary_first = summary.splitlines()[0].strip() if summary else ""
        if summary_first and error and lines and summary_first not in lines[0]:
            lines = [lines[0], summary_first][:2]
    else:
        raw = summary or error or (run.get("output") or "")
        lines = [ln.strip() for ln in raw.splitlines() if ln.strip() and ln.strip() != "[NO_ALERT]"][:2]
    return "\n".join(ln[:200] for ln in lines)


def routine(con, routine, run, *, has_no_alert: bool | None = None, ts=None) -> int | None:
    """Create an inbox notification for a finished routine run according to routine['notify_mode']."""
    r = dict(routine)
    u = dict(run)
    status = u.get("status")
    run_id = u.get("id")
    if status not in ("completed", "failed", "timeout"):
        if status == "stopped" and run_id is not None:
            con.execute("UPDATE routine_runs SET notify_skipped=1 WHERE id=?", (run_id,))
        return None

    mode = r.get("notify_mode") or "always"
    is_error = status in ("failed", "timeout")
    no_alert = _has_no_alert_marker(u.get("output")) if has_no_alert is None else bool(has_no_alert)
    skip = (
        mode == "never"
        or (mode == "on_error" and not is_error)
        or (mode == "on_change" and not is_error and no_alert)
    )
    if skip:
        if run_id is not None:
            con.execute("UPDATE routine_runs SET notify_skipped=1 WHERE id=?", (run_id,))
        return None

    name = (r.get("name") or r.get("id") or "").strip()
    if status == "completed":
        title = f"[자동화] {name} 완료"
        kind, priority = "routine_done", "info"
    elif status == "timeout":
        title = f"[자동화 시간 초과] {name}"
        kind, priority = "routine_failed", "urgent"
    else:
        title = f"[자동화 실패] {name}"
        kind, priority = "routine_failed", "urgent"
    body = _routine_body(u)
    href = routine_href(r["id"], run_id)
    return add(con, kind, title, body, href, ts=ts, priority=priority)


def agent_stalled(
    con,
    ticket_gid: str,
    repo: str | None,
    *,
    reason: str,
    detail: str,
    ts=None,
) -> int | None:
    """Create an action notification when an active ticket agent appears stalled."""
    t = con.execute("SELECT * FROM tickets WHERE gid=?", (ticket_gid,)).fetchone()
    if not t:
        return None
    try:
        layout = project_layout()
        project = project_for_ticket(con, t, layout)
        if project:
            href = f"#projects/{quote(project, safe='')}/blocked/{quote(t['gid'], safe='')}"
        else:
            href = review_href(con, t, repo, layout) or ticket_milestone_href(t) or t["url"] or "#board"
    except Exception:  # noqa: BLE001
        href = "#board"
    title = f"{t['key']} 정체 의심: {reason}"
    body = detail or reason
    return add(con, "agent_stalled", title, body, href, ticket_gid, ts=ts, priority="action")


def blocked_text(comment: str) -> str:
    return comment.partition(":")[2].strip() if comment.upper().startswith("BLOCKED:") else comment.strip()


def blocked(con, ticket_gid: str, question: str, repo: str | None, *, ts=None, history_id=None) -> int | None:
    """An agent waits for the owner's answer: one unread alert per ticket (a newer question replaces the older one)."""
    t = con.execute("SELECT * FROM tickets WHERE gid=?", (ticket_gid,)).fetchone()
    if not t:
        return
    if t["reply"] and not history_id:
        # A new question supersedes its predecessor's queued answer while retaining it in the history.
        previous = latest_block(con, ticket_gid)
        previous_id = previous["id"] if previous else None
        preserve_pending_reply(con, t, previous_id)
        con.execute("UPDATE tickets SET reply=NULL WHERE gid=?", (ticket_gid,))
        event(con, "reply", f"{t['key']}: BLOCKED answer cleared", ticket_gid, block_id=previous_id)
    read_blocked(con, ticket_gid)
    q = blocked_text(question)
    head = q.splitlines()[0][:80] if q else ""
    try:
        href = review_href(con, t, repo, project_layout()) or "#board"
    except Exception:  # noqa: BLE001  (a bad project setting must not keep the BLOCKED status from being saved)
        href = "#board"
    ident = add(con, "blocked", f"{t['key']} 답변 필요: {head}", q, href, ticket_gid, ts=ts, priority="urgent",
                push=not history_id)
    if history_id:
        con.execute("UPDATE notifications SET history_id=? WHERE id=?", (history_id, ident))
    return ident


def latest_block(con, ticket_gid):
    return con.execute("""SELECT id,body FROM notifications WHERE kind='blocked' AND ticket_gid=?
                          ORDER BY id DESC LIMIT 1""", (ticket_gid,)).fetchone()


def matches_block(row, comment):
    return row and comment and (row["body"] == blocked_text(comment) or row["body"] == comment.strip())


def run_block_id(run_id, previous_id):
    return f"run-block:{run_id}:{previous_id or 0}"


def preserve_block(con, r) -> int | None:
    """Preserve an older workspace question that was saved before it had an alert."""
    if not r or run_block_reason(r) is None:
        return None
    latest = latest_block(con, r["ticket_gid"])
    if matches_block(latest, r["ws_comment"]):
        return latest["id"]
    return blocked(con, r["ticket_gid"], r["ws_comment"], r["repo"], ts=r["updated_at"],
                   history_id=run_block_id(r["id"], latest and latest["id"]))


def read_blocked(con, ticket_gid: str) -> None:
    """The owner answered (or dropped the ticket): the question is no longer waiting."""
    con.execute("UPDATE notifications SET read_at=? WHERE kind='blocked' AND ticket_gid=? AND read_at IS NULL",
                (now(), ticket_gid))


def push_min_priority() -> str:
    val = (settings().get("notifications") or {}).get("push_min_priority")
    return val if val in PRIORITY_SET else "action"


def meets_priority(priority: str, min_priority: str | None = None) -> bool:
    target = min_priority if min_priority in PRIORITY_SET else push_min_priority()
    return PRIORITY_RANK.get(priority, 0) >= PRIORITY_RANK[target]


def summarize(rows) -> dict[str, int]:
    counts = {"total": 0, "urgent": 0, "action": 0, "info": 0, "actionable": 0}
    for row in rows:
        p = resolve_priority(row["kind"], row["title"], row["priority"] if "priority" in row.keys() else None)
        counts["total"] += 1
        counts[p] += 1
    counts["actionable"] = counts["urgent"] + counts["action"]
    return counts


def unread_summary(con=None) -> dict[str, int]:
    c = con or db()
    rows = c.execute("SELECT kind, title, priority FROM notifications WHERE read_at IS NULL").fetchall()
    return summarize(rows)


def check_priorities(value) -> frozenset[str]:
    if isinstance(value, str):
        items = [value]
    elif isinstance(value, (list, tuple)) and value and all(isinstance(v, str) for v in value):
        items = list(value)
    else:
        raise SystemExit("잘못된 알림 중요도예요")
    if any(v not in PRIORITY_SET for v in items):
        raise SystemExit("잘못된 알림 중요도예요")
    return frozenset(items)


def unread_count() -> int:
    return db().execute("SELECT COUNT(*) FROM notifications WHERE read_at IS NULL").fetchone()[0]


def ticket_milestone_href(t) -> str | None:
    if is_milestone_gid(t["gid"]):
        return milestone_href(parse_milestone_gid(t["gid"])[0])
    if in_milestone(t):
        return milestone_href(t["parent_gid"])
    return None


def review_href(con, t, repo: str | None, layout: list[dict]) -> str | None:
    """Where a review alert opens (TP-119): the milestone page for milestone work, else the board that shows the ticket,
    in web lib.ts inProject's order: the tp project linked to its Asana project, else the first one (미분류 last) with
    the PR's repo. None = no board shows it (keep the PR)."""
    if href := ticket_milestone_href(t):
        return href
    own = t["project_gid"] and con.execute("SELECT project_id FROM project_map WHERE project_gid=? AND project_id IS NOT NULL",
                                           (t["project_gid"],)).fetchone()
    pid = own["project_id"] if own else next((p["id"] for p in layout if any(r["name"] == repo for r in p["repos"])), None)
    return pid and f"#projects/{quote(pid, safe='')}/board"


def unread() -> list[dict]:
    """Resolve review and blocked destinations at read time, including for alerts saved before those routes existed."""
    con = db()
    out, layout = [], None
    for r in con.execute(
            """SELECT n.id, n.ts, n.kind, n.priority, n.ticket_gid, n.title, n.body, n.href,
                      t.key AS ticket_key, t.url AS ticket_url
               FROM notifications n LEFT JOIN tickets t ON t.gid=n.ticket_gid WHERE n.read_at IS NULL ORDER BY n.id DESC"""):
        a = dict(r)
        a["priority"] = resolve_priority(a["kind"], a["title"], a.get("priority"))
        if a["kind"] in REVIEW_KINDS or a["kind"] in ("blocked", "agent_stalled"):
            t = con.execute("SELECT * FROM tickets WHERE gid=?", (a["ticket_gid"],)).fetchone()
            if t:
                layout = project_layout() if layout is None else layout
            if a["kind"] in REVIEW_KINDS:
                a["pr_url"] = a["href"]
                if t and layout is not None:
                    pr = con.execute("SELECT repo FROM prs WHERE url=?", (a["href"],)).fetchone()
                    a["href"] = review_href(con, t, pr and pr["repo"], layout) or a["href"]
            elif t and layout is not None and (project := project_for_ticket(con, t, layout)):
                a["href"] = f"#projects/{quote(project, safe='')}/blocked/{quote(t['gid'], safe='')}"
            else:
                a["href"] = (t and ticket_milestone_href(t)) or a["ticket_url"] or "#board"
        out.append(a)
    return out


def check_id(v) -> int:
    if isinstance(v, bool) or not isinstance(v, int) or v < 0:
        raise SystemExit("잘못된 알림 id예요")
    return v


def read(ident) -> None:
    con = db()
    con.execute("UPDATE notifications SET read_at=? WHERE id=? AND read_at IS NULL", (now(), check_id(ident)))
    con.commit()


def read_all(upto=None, *, priority: str | list[str] | tuple[str, ...] | None = None) -> int:
    """수신함 모두 읽음: marks unread alerts (optionally up to `upto` and/or matching `priority`) as read."""
    max_id = check_id(upto) if upto is not None else None
    target = check_priorities(priority) if priority is not None else None
    con = db()
    ts = now()
    if target is None:
        if max_id is not None:
            cur = con.execute("UPDATE notifications SET read_at=? WHERE id<=? AND read_at IS NULL", (ts, max_id))
        else:
            cur = con.execute("UPDATE notifications SET read_at=? WHERE read_at IS NULL", (ts,))
        con.commit()
        return cur.rowcount

    sql = "SELECT id, kind, title, priority FROM notifications WHERE read_at IS NULL"
    params: tuple = ()
    if max_id is not None:
        sql += " AND id<=?"
        params = (max_id,)
    rows = con.execute(sql, params).fetchall()
    ids = [r["id"] for r in rows if resolve_priority(r["kind"], r["title"], r["priority"]) in target]
    if not ids:
        return 0
    marked = 0
    for i in range(0, len(ids), 500):
        chunk = ids[i:i + 500]
        marks = ",".join("?" for _ in chunk)
        cur = con.execute(
            f"UPDATE notifications SET read_at=? WHERE read_at IS NULL AND id IN ({marks})",
            (ts, *chunk),
        )
        marked += cur.rowcount
    con.commit()
    return marked
