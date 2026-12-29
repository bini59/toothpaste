"""Dashboard ticket, review, milestone and deploy HTTP handlers."""
import json
import sqlite3
import threading
import time
from contextlib import closing
from pathlib import Path

from .. import agent_fallback
from .. import checks as K
from .. import deploy as D
from .. import devserver as DS
from .. import lan as L
from .. import milestone as MS
from .. import notion_tickets
from .. import pipeline as P
from .. import release as R
from .. import runner
from .. import stall
from .. import ticket_history
from .. import update as UP
from .. import wake
from ..config_runtime import project_map, repo_rules, settings
from ..runtime import ROOT
from ..storage.db import db
from ..storage.records import is_run_transitioning, meta_get, meta_set
from . import stream

RUN_STREAM_POLL_INTERVAL = 0.08
RUN_STREAM_DB_INTERVAL = 0.4

_sync_lock = threading.Lock()


def state() -> dict:
    con = db()
    try:
        return _state(con)
    finally:
        con.close()


def _state(con) -> dict:
    rows = lambda q, *a: [dict(r) for r in con.execute(q, a)]  # noqa: E731
    rules = repo_rules()
    staged_pr_urls = R.staged_pr_urls(con, list(rules))
    staged_urls = {url for urls in staged_pr_urls.values() for url in urls}
    # The board uses the head's AI verdict, while the deploy screen uses the last verdict from any source.
    # The office uses the newest summary by timestamp and counts every review sent back for rework.
    prs = rows("""WITH ranked AS (
            SELECT r.id, r.pr_url, r.source, r.rework_at, r.head_sha IS p.head_sha AS matches_head,
                   ROW_NUMBER() OVER (PARTITION BY r.pr_url ORDER BY r.created_at DESC, r.id DESC) AS summary_rank
            FROM reviews r JOIN prs p ON p.url = r.pr_url
        ), review_ids AS (
            SELECT pr_url,
                   MAX(CASE WHEN matches_head THEN id END) AS head_id,
                   MAX(CASE WHEN matches_head AND NULLIF(source, '') IS NULL THEN id END) AS ai_id,
                   MAX(CASE WHEN summary_rank = 1 THEN id END) AS summary_id,
                   COUNT(NULLIF(rework_at, '')) AS rework_count
            FROM ranked GROUP BY pr_url
        )
        SELECT p.*, head.verdict AS head_verdict, ai.verdict AS head_ai_verdict,
               latest.summary AS latest_review_summary, COALESCE(v.rework_count, 0) AS rework_count
        FROM prs p LEFT JOIN review_ids v ON v.pr_url = p.url
        LEFT JOIN reviews head ON head.id = v.head_id
        LEFT JOIN reviews ai ON ai.id = v.ai_id
        LEFT JOIN reviews latest ON latest.id = v.summary_id""")
    staged_gids = {p["ticket_gid"] for p in prs if p["url"] in staged_urls}
    tickets = rows(f"""SELECT gid,key,name,url,project_gid,project_name,section,parent_gid,parent_name,parent_url,milestone_error,due_on,tags,has_tag,
                      deps_json,open_deps,completed,assigned,stage,repo_override,skip,first_seen,last_seen,
                      approve_requested_at,approve_error,reply,check_override,check_override_sha,in_milestone,ms_done_at,
                      review_override,review_override_sha,done_at,asana_modified_at
                      FROM tickets WHERE (completed=0 AND assigned=1) OR gid LIKE 'ms:%' OR gid IN (SELECT ticket_gid FROM runs)
                      OR gid IN ({','.join('?' for _ in staged_gids)})""", *staged_gids)
    landed = MS.landed_parents(con)
    for t in tickets:
        t["stage"] = t["stage"] or "open"
        if t["stage"] == "needs_staging" and (repo := P.chosen_repo(con, t)):
            t["staging_config_error"] = MS.staging_config_error(t, repo["repo"])
        elif t["stage"] == "blocked":
            if t["milestone_error"]:
                t["milestone_kind_blocked"] = notion_tickets.uses_milestone_kind(con, t)
            else:
                t["staging_config_error"] = P.resume_staging_error(con, t)
        if (ms := landed.get(t["gid"])) and (t["parent_gid"] != ms["parent_gid"] or not t["in_milestone"]):
            t.update(parent_gid=ms["parent_gid"], parent_name=ms["parent_name"], parent_url=ms["url"], in_milestone=1)
        if t["open_deps"]:  # deps merged into the feature base no longer block (TP-20)
            deps = P.deps_status(con, t)
            t["deps_json"] = json.dumps(deps, ensure_ascii=False)
            t["open_deps"] = sum(1 for d in deps if not d["completed"] and not d["landed"])
    tickets_by_gid = {t["gid"]: t for t in tickets}
    for p in prs:
        # tp checks of the open head (checks.py): state none|pending|pass|fail|error, rows, and the approval gate text
        if p["state"] == "OPEN":
            cs = K.check_state(con, p)
            p["checks"] = {"state": cs["state"], "rows": cs["rows"], "gate": K.gate_error(con, p)}
            if t := tickets_by_gid.get(p["ticket_gid"]):
                errors = D.milestone_deploy_errors(t, p["repo"], p["base"])
                p["staging_deploy_error"] = errors.get("staging")
                p["direct_deploy_error"] = errors.get("direct")
        elif p["url"] in staged_urls and MS.awaiting_next_round(con, p["ticket_gid"]):
            p["awaiting_milestone_round"] = True
    repo_rows = rows("SELECT * FROM repos")
    stall_states = stall.load_all_states(con)
    run_rows = rows("SELECT id,ticket_gid,repo,worktree_name,worktree_path,branch,terminal,ws_status,ws_comment,block_reason,state,origin,created_at,updated_at FROM runs")
    for r in run_rows:
        r["stall"] = (
            stall_states.get(r["id"])
            if r["state"] == "active" and r["ws_status"] in ("in-progress", None)
            else None
        )
    releases = rows("SELECT * FROM releases ORDER BY id DESC LIMIT 100")
    for rel in releases:
        rel["bump"] = D.release_bump(rel)
    return {
        "meta": {"last_sync": meta_get(con, "last_sync"), "last_scan": meta_get(con, "last_scan"),
                 "settings": settings(),
                 "agent_fallback": agent_fallback.status(con),
                 "release_hold": bool(meta_get(con, "release_hold", False)),
                 "next_release_at": R.next_release_at().isoformat(),
                 "rules": rules, "modes": D.MODES, "last_diff_scan": meta_get(con, "last_diff_scan"),
                 "repo_versions": D.current_repo_versions(con, rules, repo_rows),
                 "version": version(con)},
        "staging_diffs": rows("SELECT * FROM staging_diffs ORDER BY repo"),
        "tickets": tickets,
        "runs": run_rows,
        "prs": prs,
        "staged_pr_urls": staged_pr_urls,
        "repos": [{**r, **factory_repo(r["name"])} for r in repo_rows],
        "project_map": rows("SELECT * FROM project_map"),
        "releases": releases,
        "dev_servers": DS.status(con),
    }


def version(con) -> dict:
    """Sidebar version + 업데이트 item: `update` is the latest release tag tp tick saw (every 6 h) when not in HEAD."""
    tag = (meta_get(con, "update_check") or {}).get("latest")
    return {"current": UP.current(ROOT), "update": tag if tag and UP.newer(ROOT, tag) else None}


def factory_repo(name: str) -> dict:
    """The repo settings the 작업실 factory draws (TP-127), read-only: agent tool/model, check names (no commands),
    CI, the deploy rule's train/modes/merge and the rework cap."""
    a = runner.resolve(((project_map().get("repos") or {}).get(name) or {}).get("agent"))
    rc = K.repo_checks(name) or {"ci": False, "checks": []}
    rule = repo_rules(name)
    return {"agent": {"tool": a["tool"], "model": a["model"]}, "checks": [c["name"] for c in rc["checks"]],
            "ci": rc["ci"], "deploy": rule and {k: rule[k] for k in ("train", "modes", "merge")},
            "max_rework": P.max_rework_rounds(name)}


def get_state(req):
    return req._send(200, state())


def _load_run_row(run_id: int) -> dict | None:
    with closing(db()) as con:
        row = con.execute(
            "SELECT id, ticket_gid, repo, worktree_name, terminal, state, created_at, updated_at FROM runs WHERE id=?",
            (run_id,),
        ).fetchone()
    return dict(row) if row else None


def _run_is_transitioning(run_id: int) -> bool:
    with closing(db()) as con:
        return is_run_transitioning(con, run_id)


def _run_meta(handle: str | None) -> dict:
    log = runner.log_path(handle)
    if log is None:
        return {}
    try:
        data = json.loads(Path(f"{log}.json").read_text())
        return data if isinstance(data, dict) else {}
    except (OSError, ValueError, TypeError):
        return {}


def get_runs_activity(req):
    q = req.query(keep_blank_values=True)
    with closing(db()) as con:
        if "ticket" in q:
            values = q.get("ticket") or []
            if len(values) != 1 or not values[0]:
                return req._send(400, {"error": "ticket 파라미터가 필요해요"})
            rows = [
                dict(r)
                for r in con.execute(
                    "SELECT id, terminal FROM runs WHERE ticket_gid=? AND removed_at IS NULL ORDER BY id",
                    (values[0],),
                )
            ]
        else:
            rows = [
                dict(r)
                for r in con.execute(
                    "SELECT id, terminal FROM runs WHERE state='active' AND removed_at IS NULL ORDER BY id"
                )
            ]
    return req._send(200, {str(r["id"]): runner.run_activity_summary(r["terminal"]) for r in rows})


def get_run_stream(req):
    q = req.query()
    run_id_raw = (q.get("run_id") or [""])[0]
    if not run_id_raw.isascii() or not run_id_raw.isdigit() or int(run_id_raw) <= 0:
        return req._send(400, {"error": "잘못된 run_id예요"})
    run_id = int(run_id_raw)
    row = _load_run_row(run_id)
    if row is None:
        return req._send(404, {"error": "not found"})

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

    def emit_snapshot(cur_row: dict, cur_handle: str | None, cur_running: bool, *, first: bool = False):
        cur_meta = _run_meta(cur_handle)
        cur_reader = runner.open_stream(cur_handle, include_timestamps=True) if cur_handle else None
        if cur_reader is not None:
            cur_reader.poll(eof=not cur_running)
        snap = (
            cur_reader.activity_snapshot()
            if cur_reader is not None
            else {"text": "", "tools": [], "log": "", "total_tool_calls": 0, "last_event_at": None}
        )
        emit(
            "snapshot",
            {
                "run_id": run_id,
                "ticket_gid": cur_row["ticket_gid"],
                "running": cur_running,
                "agent": cur_meta.get("agent") or "",
                "model": cur_meta.get("model"),
                "started_at": cur_meta.get("started"),
                **snap,
            },
            prefix=f"retry: {stream.RETRY_MS}\n" if first else "",
        )
        return cur_reader

    def emit_reader_events(cur_reader, *, eof: bool) -> bool:
        emitted = False
        for ev in cur_reader.poll(eof=eof):
            ev_type = ev["type"]
            payload = {k: v for k, v in ev.items() if k != "type"}
            payload["run_id"] = run_id
            payload["last_event_at"] = cur_reader.last_event_at
            if ev_type == "tool":
                payload["total_tool_calls"] = cur_reader.total_tool_calls
            emit(ev_type, payload)
            emitted = True
        return emitted

    try:
        req.send_response(200)
        req.send_header("Content-Type", "text/event-stream; charset=utf-8")
        req.send_header("Cache-Control", "no-cache")
        req.send_header("Connection", "close")
        req.send_header("X-Accel-Buffering", "no")
        req.end_headers()

        handle = row["terminal"]
        is_running = bool(row["state"] == "active" and handle and runner.running(handle))
        transitioning = bool(not is_running and row["state"] == "active" and _run_is_transitioning(run_id))
        reader = emit_snapshot(row, handle, is_running, first=True)

        if not is_running and not transitioning:
            _, exit_code = runner.agent_state(handle) if handle else (False, None)
            emit(
                "done",
                {
                    "run_id": run_id,
                    "ticket_gid": row["ticket_gid"],
                    "running": False,
                    "state": row["state"],
                    "exit_code": exit_code,
                },
            )
            return

        last_activity = time.monotonic()
        last_auth_check = last_activity
        last_db_check = last_activity

        while not close_event.is_set() and not hub._server_is_stopping():
            if reader is not None and emit_reader_events(reader, eof=False):
                last_activity = time.monotonic()

            now = time.monotonic()
            if not req.local and now - last_auth_check >= stream.HEARTBEAT_INTERVAL:
                try:
                    if L.session_login(req._session_token(), L.org()) is None:
                        break
                except sqlite3.Error:
                    pass
                last_auth_check = now

            if not handle or not runner.running(handle) or now - last_db_check >= RUN_STREAM_DB_INTERVAL:
                last_db_check = now
                cur_row = _load_run_row(run_id)
                if cur_row is None:
                    emit(
                        "done",
                        {
                            "run_id": run_id,
                            "ticket_gid": row["ticket_gid"],
                            "running": False,
                            "state": "deleted",
                            "exit_code": None,
                        },
                    )
                    break
                row = cur_row
                next_handle = row["terminal"]
                if next_handle != handle:
                    handle = next_handle
                    still_running = bool(row["state"] == "active" and handle and runner.running(handle))
                    reader = emit_snapshot(row, handle, still_running)
                    last_activity = time.monotonic()
                    if not still_running:
                        _, exit_code = runner.agent_state(handle) if handle else (False, None)
                        emit(
                            "done",
                            {
                                "run_id": run_id,
                                "ticket_gid": row["ticket_gid"],
                                "running": False,
                                "state": row["state"],
                                "exit_code": exit_code,
                            },
                        )
                        break
                    continue
                if row["state"] != "active" or not handle or not runner.running(handle):
                    if row["state"] == "active" and _run_is_transitioning(run_id):
                        pass
                    else:
                        if reader is not None:
                            emit_reader_events(reader, eof=True)
                        _, exit_code = runner.agent_state(handle) if handle else (False, None)
                        emit(
                            "done",
                            {
                                "run_id": run_id,
                                "ticket_gid": row["ticket_gid"],
                                "running": False,
                                "state": row["state"],
                                "exit_code": exit_code,
                            },
                        )
                        break

            if stream._peer_closed(req.connection):
                break

            now = time.monotonic()
            if now - last_activity >= stream.HEARTBEAT_INTERVAL:
                stream._write_frame(req, b": keep-alive\n\n")
                last_activity = now

            close_event.wait(timeout=RUN_STREAM_POLL_INTERVAL)
    except (BrokenPipeError, ConnectionResetError, ConnectionAbortedError, TimeoutError, OSError, ValueError):
        pass
    finally:
        hub.release_slot()


def get_history(req):
    query = req.query(keep_blank_values=True)
    project, ticket = query.get("project", []), query.get("ticket", [])
    if len(project) != 1 or len(ticket) != 1 or not project[0] or not ticket[0]:
        return req._send(400, {"error": "project and ticket are required"})
    with closing(db()) as con:
        con.execute("BEGIN")
        data = ticket_history.detail(con, project[0], ticket[0])
    return req._send(200, data) if data else req._send(404, {"error": "not found"})


def get_reviews(req):
    with closing(db()) as con:
        return req._send(200, {"reviews": [dict(r) for r in con.execute("SELECT * FROM reviews ORDER BY id DESC")]})


def get_check_log(req):
    con = db()
    try:
        got = K.read_log(con, int((req.query().get("id") or ["0"])[0]))
    except ValueError:
        got = None
    finally:
        con.close()
    if not got:
        return req._send(404, {"error": "not found"})
    row, body = got
    return req._send(200, {"check": row, "log": body})


def post_assign(req, body):
    P.assign(body["ticket"], body.get("repo") or None)
    wake.notify(("dispatch",), reason="http:assign")
    return req._send(200, {"ok": True})


def post_skip(req, body):
    skip = bool(body.get("skip", True))
    P.set_skip(body["ticket"], skip)
    wake.notify(("cleanup",) if skip else ("dispatch",), reason="http:skip" if skip else "http:unskip")
    return req._send(200, {"ok": True})


def _pending_reply_record(con, history):
    if history["ticket"]["stage"] != "blocked" or not history["current_block"]["reply_pending"]:
        return None
    # The configuration record can replace the displayed question while its answer is still queued.
    event = con.execute("""SELECT id FROM events WHERE ticket_gid=? AND kind='reply'
                           ORDER BY id DESC LIMIT 1""", (history["ticket"]["gid"],)).fetchone()
    reply_id = f"event:{event['id']}" if event else "pending-reply"
    entry = next((entry for entry in history["timeline"] if entry["id"] == reply_id), None)
    if entry and entry["kind"] == "reply":
        return entry["data"].get("block_id") or reply_id
    return None


def post_reply(req, body):
    # only records the answer; the host prechecks (every 5 min) relaunch the agent with it
    ticket, answer = body["ticket"], body.get("text") or ""
    if "record_id" not in body and "project" not in body:
        P.request_reply(ticket, answer)
        if answer.strip():
            wake.notify(("dispatch",), reason="http:reply")
        return req._send(200, {"ok": True})

    project, record_id = body.get("project"), body.get("record_id")
    if not all(isinstance(value, str) and value for value in (project, record_id)):
        return req._send(400, {"error": "project and record_id are required"})

    # The project detail and its record IDs come from the ticket history API.
    with closing(db()) as con, con:
        con.execute("BEGIN IMMEDIATE")
        history = ticket_history.detail(con, project, ticket)
        block = history and history["current_block"]
        target = None
        if block:
            if not answer.strip():
                target = _pending_reply_record(con, history)
            elif block["can_reply"]:
                target = block["record_id"]
        if target == record_id:
            P.request_reply(ticket, answer, db=lambda: con)
    if target != record_id:
        return req._send(409, {"error": "막힘 상태가 바뀌었어요. 최신 기록을 확인해 주세요."})
    if answer.strip():
        wake.notify(("dispatch",), reason="http:reply")
    return req._send(200, {"ok": True})


def post_drop(req, body):
    P.drop(body["ticket"])
    wake.notify(("dispatch", "cleanup"), reason="http:drop")
    return req._send(200, {"ok": True})


def post_pause(req, body):
    ticket = body.get("ticket")
    if not isinstance(ticket, str) or not ticket.strip():
        return req._send(400, {"error": "ticket이 필요해요"})
    try:
        res = P.pause(ticket)
    except P.InterventionError as e:
        return req._send(e.status, {"error": str(e)})
    return req._send(200, res)


def post_steer(req, body):
    ticket = body.get("ticket")
    text = body.get("text")
    if not isinstance(ticket, str) or not ticket.strip():
        return req._send(400, {"error": "ticket이 필요해요"})
    if not isinstance(text, str) or not text.strip():
        return req._send(400, {"error": "text가 필요해요"})
    try:
        res = P.steer(ticket, text)
    except P.InterventionError as e:
        return req._send(e.status, {"error": str(e)})
    return req._send(200, res)


def post_resume(req, body):
    ticket = body.get("ticket")
    if not isinstance(ticket, str) or not ticket.strip():
        return req._send(400, {"error": "ticket이 필요해요"})
    text = body.get("text")
    if text is not None and not isinstance(text, str):
        return req._send(400, {"error": "text는 문자열이어야 해요"})
    try:
        res = P.resume(ticket, text)
    except P.InterventionError as e:
        return req._send(e.status, {"error": str(e)})
    return req._send(200, res)


def post_switch_agent(req, body):
    ticket = body.get("ticket")
    agent = body.get("agent")
    note = body.get("note") or ""
    if not isinstance(ticket, str) or not ticket.strip():
        return req._send(400, {"error": "ticket이 필요해요"})
    if not isinstance(agent, dict):
        return req._send(400, {"error": "agent 객체가 필요해요"})
    if not isinstance(note, str):
        return req._send(400, {"error": "note는 문자열이어야 해요"})
    try:
        res = P.switch_agent(ticket, agent, note)
    except P.InterventionError as e:
        return req._send(e.status, {"error": str(e)})
    return req._send(200, res)


def post_milestone_done(req, body):
    # only records it; the host tick opens the milestone PRs (milestone.py)
    cancel = bool(body.get("cancel"))
    force = bool(body.get("force"))
    try:
        MS.mark_done(body["parent"], cancel=cancel, force=force)
    except MS.OtherSubtasksInProgress as e:
        return req._send(409, {
            "error": str(e),
            "code": "other_subtasks_in_progress",
            "count": e.count,
            "other_subtasks": e.items,
        })
    if not cancel:
        wake.notify(("release", "review"), reason="http:milestone-done")
    return req._send(200, {"ok": True})


def post_approve(req, body):
    # only records the request; the host prechecks (every 5 min) do the actual staging merge
    # override: the owner's reason to merge although tp checks did not pass (stored + logged as check_override)
    # override_review: their reason to merge although the AI review said blocked/changes (TP-99, that head only)
    cancel = bool(body.get("cancel"))
    R.request_approval(body["ticket"], cancel=cancel, override=body.get("override") or None,
                       override_review=body.get("override_review") or None)
    if not cancel:
        wake.notify(("release",), reason="http:approve")
    return req._send(200, {"ok": True})


def post_check_override(req, body):
    # The owner ignores the tp checks of the open head with a reason: it goes to the AI review, not back to the agent
    R.override_checks(body["ticket"], body.get("reason") or "")
    wake.notify(("review",), reason="http:check-override",
                ticket_gids=[body["ticket"]], ticket_keys=[body["ticket"]])
    return req._send(200, {"ok": True})


def post_deploy(req, body):
    # only records the request; the host prechecks (every 5 min) run it
    D.request_deploy(body["mode"], body.get("ticket") or None, body.get("repo") or None,
                     pr_url=body.get("pr_url"), bump=body.get("bump"))
    wake.notify(("release",), reason="http:deploy")
    return req._send(200, {"ok": True})


def post_deploy_cancel(req, body):
    D.cancel_deploy(int(body["id"]))
    return req._send(200, {"ok": True})


def post_release_hold(req, body):
    hold = bool(body.get("hold"))
    con = db()
    meta_set(con, "release_hold", hold)
    con.commit()
    if not hold:
        wake.notify(("release",), reason="http:release-unhold", con=con)
    return req._send(200, {"ok": True})


def post_refresh(req, _body):
    if not _sync_lock.acquire(blocking=False):
        return req._send(409, {"error": "already running"})
    try:
        P.sync(log=lambda *_: None)
        P.scan(log=lambda *_: None)
    finally:
        _sync_lock.release()
    return req._send(200, {"ok": True})
