"""User-facing history for a ticket on a project board."""
from __future__ import annotations

import os
import re
from datetime import datetime, timezone
from hashlib import sha256
from pathlib import Path

from . import milestone, notifications, pipeline, release, runner
from .briefs import find_brief
from .runtime import ROOT
from .storage.migrations import UNSORTED
from .domain import run_block_reason
from .metrics_usage import timestamp

# The general events log also has process errors, command lines and other operational detail.
SYSTEM_EVENTS = {
    "abandoned", "adopt", "agent_exit", "agent_timeout", "approve", "assign", "check_fail", "check_override",
    "conflict", "conflict_rework", "deploy", "dispatch", "merge", "milestone", "release", "retarget", "review_override",
    "rework", "rework_cap", "skip", "stage", "unblock", "violation", "ws_set_blocked",
}
BLOCK_CAUSES = {"agent_exit", "agent_timeout", "check_fail", "rework_cap", "violation", "ws_set_blocked"}
EXIT_CAUSES = {"agent_exit", "agent_timeout"}
# Some records have whole-second timestamps and no shared sequence number.
TIMELINE_ORDER = {"instruction": -4, "run": -3, "execution": -2, "pr": -1}
RETAINED_TEXT_LIMIT = 64_000
EXIT_PATH = re.compile(r"(without marking the PR ready); log [^\n]*", re.IGNORECASE)
EXIT_REASON = re.compile(
    r"(?m)^\(?(agent (?:stopped after \d+ min \(agent_max_min\)|exited \(code (?:-?\d+|None)\))"
    r" without marking the PR ready)(?:; log [^\n]*)?\)?$"
)
PRIVATE_KEY = re.compile(r"-----BEGIN [^-\r\n]*PRIVATE KEY-----.*?(?:-----END [^-\r\n]*PRIVATE KEY-----|\Z)", re.DOTALL)
QUOTED_VALUE = r'''(?:"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'|`(?:\\.|[^`\\])*`)'''
SECRET_VALUE = rf"(?:{QUOTED_VALUE}|[\"'`][\s\S]*\Z|[^\s,;\"'`]+)"
ENV_VARS = re.compile(
    rf"(?m)^[ \t]*(?:(?:export|declare -x)[ \t]+[\w-]+|[A-Z][A-Z0-9_]*)[ \t]*=[ \t]*(?:{SECRET_VALUE})?[^\r\n]*"
    rf"|[\"'][A-Z][A-Z0-9_]+[\"'][ \t]*:[ \t]*(?:{QUOTED_VALUE}|[\"'`][\s\S]*\Z|[^\s,;}}\]]+)"
)
SECRETS = re.compile(
    r"(?i)\b(?:authorization\s*[:=]\s*(?:bearer|basic|token)|bearer)\s+[\w./+=-]+"
    r"|(?P<label>\b[\w-]*(?:token|password|passwd|secret|(?:api|access|account|private)[-_]?key|credential)[\w-]*[\"'`]?[ \t]*[:=][ \t]*)"
    rf"{SECRET_VALUE}"
    r"|\b(?:gh[pousr]_|github_pat_|sk-(?:ant-)?|xox[baprs]-)[\w-]+"
    r"|(?<=://)[^/\s@]+:[^/\s@]+@"
)


def visible_text(text):
    if not text:
        return None
    text = EXIT_PATH.sub(r"\1", text)
    text = ENV_VARS.sub("[redacted]", PRIVATE_KEY.sub("[redacted]", text))
    text = SECRETS.sub(lambda m: (m["label"] or "") + "[redacted]", text)
    return text.strip() or None


def _repo_names(con, project):
    if project == UNSORTED:
        return {r[0] for r in con.execute("SELECT name FROM repos WHERE name NOT IN "
                                         "(SELECT repo FROM project_map WHERE repo IS NOT NULL)")}
    return {r[0] for r in con.execute("SELECT m.repo FROM project_map m JOIN repos r ON r.name=m.repo "
                                     "WHERE m.project_id=?", (project,))}


def _in_project(con, project, ticket, runs, prs):
    # Match web/src/lib.ts inProject() and ticketRepos(), including source ownership ahead of repo overlap.
    links = con.execute("SELECT project_id,repo FROM project_map WHERE project_gid=?", (ticket["project_gid"],)).fetchall()
    if links:
        return any(row["project_id"] == project for row in links)
    repos = ({ticket["repo_override"]} if ticket["repo_override"] else
             {r["repo"] for r in (*runs, *prs) if r["repo"]})
    if not repos and milestone.is_ms(ticket["gid"]):
        repos = {milestone.parse(ticket["gid"])[1]}
    return bool(repos & _repo_names(con, project))


def _visible_ticket(con, ticket, runs, prs):
    if (not ticket["completed"] and ticket["assigned"]) or runs:
        return True
    staged = release.staged_pr_urls(con, sorted({p["repo"] for p in prs if p["repo"]})) if prs else {}
    return any(p["url"] in staged.get(p["repo"], ()) for p in prs)


def project_for_ticket(con, ticket, layout):
    """First project whose history page can show this ticket, in dashboard order."""
    gid = ticket["gid"]
    runs = con.execute("SELECT repo FROM runs WHERE ticket_gid=?", (gid,)).fetchall()
    prs = con.execute("SELECT repo,url FROM prs WHERE ticket_gid=?", (gid,)).fetchall()
    project = next((p["id"] for p in layout if (p["id"] != UNSORTED or p["repos"])
                    and _in_project(con, p["id"], ticket, runs, prs)), None)
    return project if project and _visible_ticket(con, ticket, runs, prs) else None


def _instructions(t):
    try:
        if path := find_brief(ROOT, t["gid"], t["key"], t["url"]):
            brief = path.read_text(encoding="utf-8")
            if milestone.is_ms(t["gid"]):
                return brief if brief.startswith(f"# {t['key']}: ") else t["notes"]
            context, found, _ = brief.rpartition("\n## Where you are\n")
            if found and "\n## Ticket\n" in context:
                return context.partition("\n## Ticket\n")[2]
    except (OSError, UnicodeError):
        pass
    return t["notes"]


def _legacy_block(row, blocks):
    kind, message = row["kind"], row["message"] or ""
    if kind in ("agent_exit", "agent_timeout") and ": BLOCKED:" not in message:
        return None
    if kind == "check_fail" and not message.endswith("-> asked the owner"):
        return None
    at = timestamp(row["ts"])
    if at is None:
        return None
    for block in blocks:
        saved = timestamp(block["ts"])
        if saved is None or abs(saved - at) > 1:
            continue
        body = block["body"] or ""
        if kind in ("agent_exit", "agent_timeout") and not body.startswith(message.split(": BLOCKED:", 1)[1].strip()):
            continue
        if kind == "rework_cap" and "계속 / 방향 변경 / 그만두기?" not in body:
            continue
        if kind == "check_fail" and not body.startswith("tp 검사가 계속 실패해요"):
            continue
        if kind == "violation" and not body.startswith("규칙 위반"):
            continue
        return block["id"]


def _system_text(row):
    kind, message = row["kind"], row["message"] or ""
    if kind == "agent_exit":
        # Older events can embed a truncated combined stdout/stderr in this field.
        return "완료 신호 없이 에이전트가 종료됐어요." if ": BLOCKED" in message else message
    if kind == "agent_timeout":
        return "제한 시간을 지나 에이전트를 중단했어요."
    if kind == "dispatch":
        return None  # repo/worktree and execution are already available in structured records
    return message


def _sidecar(log, suffix):
    """Read a bounded sidecar file in the runner's log directory."""
    try:
        path = Path(f"{log}{suffix}")
        if path.parent.resolve() != runner.LOGS.resolve() or path.is_symlink() or not path.is_file():
            return None
        with path.open(encoding="utf-8", errors="replace") as f:
            return f.read(RETAINED_TEXT_LIMIT).strip(), os.fstat(f.fileno()).st_mtime
    except (OSError, ValueError, RuntimeError):
        return None


def _block_text(body, cause=None, final=None):
    if cause and cause["block_id"] is not None:
        return body
    # Older automatic questions copied the end of the combined process log into both the alert and workspace.
    reason = EXIT_REASON.search(body or "")
    if reason or (cause and cause["kind"] in EXIT_CAUSES):
        summary = reason[1] if reason else _system_text(cause)
        return "\n".join(filter(None, (final, summary)))
    return body


def _iso(epoch):
    try:
        return datetime.fromtimestamp(epoch, timezone.utc).isoformat() if epoch else None
    except (ValueError, OverflowError, OSError):
        return None


def _execution_rows(con, gid, runs):
    rows = {r["log"]: dict(r) for r in con.execute(
        "SELECT log,started_at,finished_at,tool,has_ws_set,exit_event FROM metric_agent_runs WHERE kind='work' AND ticket_gid=?",
        (gid,))}
    for run in runs:
        if log := runner.log_path(run["terminal"]):
            row = rows.setdefault(str(log), {})
            row.update(run_id=run["id"], fallback_at=run["created_at"])
    return rows


def detail(con, project, gid):
    t = con.execute("SELECT * FROM tickets WHERE gid=?", (gid,)).fetchone()
    if not t:
        return None
    runs = con.execute("""SELECT id,repo,worktree_name,worktree_path,terminal,ws_comment,ws_status,block_reason,state,origin,created_at,updated_at
                          FROM runs WHERE ticket_gid=? ORDER BY id""", (gid,)).fetchall()
    prs = con.execute("""SELECT url,repo,run_id,number,title,state,is_draft,base,head_sha,created_at,merged_at,updated_at
                         FROM prs WHERE ticket_gid=?""", (gid,)).fetchall()
    if not _in_project(con, project, t, runs, prs) or not _visible_ticket(con, t, runs, prs):
        return None

    entries = []

    def add(ident, at, category, kind, text=None, *, order=0, actor=None, **data):
        record = {"id": ident, "at": at, "category": category, "kind": kind, "text": visible_text(text),
                  "actor": visible_text(actor),
                  "data": {key: visible_text(value) if isinstance(value, str) else value for key, value in data.items()}}
        entries.append(((timestamp(at) or 0, TIMELINE_ORDER.get(kind, 0), order, ident), record))
        return ident

    if text := _instructions(t):
        add("instruction", t["first_seen"], "message", "instruction", text)
    for p in prs:
        add("pr:" + sha256(p["url"].encode()).hexdigest()[:24], p["created_at"], "result", "pr", p["title"], url=p["url"],
            repo=p["repo"], run_id=p["run_id"], number=p["number"], status=p["state"], base=p["base"],
            is_draft=bool(p["is_draft"]), head_sha=p["head_sha"], updated_at=p["updated_at"], merged_at=p["merged_at"])
    for row in con.execute("""SELECT id,pr_url,head_sha,name,status,exit_code,duration_s,created_at,finished_at,attempt
                              FROM checks WHERE ticket_gid=?""", (gid,)):
        add(f"check:{row['id']}", row["finished_at"] or row["created_at"], "result", "check", row["name"],
            **{k: row[k] for k in ("pr_url", "head_sha", "status", "exit_code", "duration_s", "attempt")})
    for row in con.execute("""SELECT id,pr_url,head_sha,verdict,summary,body,comment_url,source,created_at,rework_at
                              FROM reviews WHERE ticket_gid=?""", (gid,)):
        add(f"review:{row['id']}", row["created_at"], "result", "review", row["summary"],
            pr_url=row["pr_url"], head_sha=row["head_sha"], verdict=row["verdict"], source=row["source"],
            comment_url=row["comment_url"], rework_at=row["rework_at"], body=None if row["source"] == "check" else row["body"])

    blocks = {r["id"]: r for r in con.execute("""SELECT id,ts,body,history_id FROM notifications
                                               WHERE kind='blocked' AND ticket_gid=? ORDER BY id""", (gid,))}
    anchors = {ident: b["history_id"] or f"block:{ident}" for ident, b in blocks.items()}
    events = con.execute("""SELECT e.id,e.ts,e.kind,e.message,e.actor,d.detail,d.block_id FROM events e
                            LEFT JOIN ticket_history_event_details d ON d.event_id=e.id
                            WHERE e.ticket_gid=? ORDER BY e.id""", (gid,)).fetchall()
    causes = {}
    latest_reply = next((e["id"] for e in reversed(events) if e["kind"] == "reply"), None)
    last_run = runs[-1] if runs else None
    preview = last_run["ws_comment"] if last_run else None
    legacy_answer = t["reply"] or (preview.removeprefix("answered: ") if preview and preview.startswith("answered: ") else None)
    saved_configuration, configuration_id = None, None
    for row in events:
        kind, ident, at = row["kind"], row["id"], row["ts"]
        aid = row["block_id"]
        if kind in BLOCK_CAUSES:
            aid = aid or _legacy_block(row, (b for i, b in blocks.items() if i not in causes))
            if aid in anchors:
                causes[aid] = row
                continue
        if kind == "agent_message":
            add(f"event:{ident}", at, "message", kind, row["detail"], order=ident,
                status=(row["message"] or "").removeprefix("ws-set --status ") or None)
        elif kind == "configuration":
            saved_configuration = row["detail"]
            configuration_id = (add(f"event:{ident}", at, "system", kind, saved_configuration, order=ident)
                                if saved_configuration else None)
        elif kind == "reply":
            canceled = (row["message"] or "").endswith("answer cleared")
            answer = row["detail"] or (legacy_answer if ident == latest_reply and not canceled else None)
            add(f"event:{ident}", at, "system" if canceled else "message", "reply_cancelled" if canceled else "reply",
                answer, order=ident, actor=row["actor"], block_id=anchors.get(aid))
        elif kind in SYSTEM_EVENTS:
            add(f"event:{ident}", at, "system", kind, _system_text(row), order=ident, actor=row["actor"], block_id=anchors.get(aid))

    executions = _execution_rows(con, gid, runs)
    exit_times = {e["id"]: timestamp(e["ts"]) for e in events if e["kind"] in EXIT_CAUSES}
    for log, row in executions.items():
        if (marker := _sidecar(log, ".exit")) and re.fullmatch(r"-?\d{1,3}", marker[0]):
            row.update(exit_code=int(marker[0]), exit_at=marker[1])

    def execution_message(log, cause=None):
        if (final := _sidecar(log, ".last")) and final[0]:
            return final[0]
        row = executions[log]
        # Exit events use whole seconds. Use them only when the execution has no precise end time.
        end = min((at for at in (row.get("finished_at"), row.get("exit_at")) if at and at > 0), default=None)
        end = end or exit_times.get(row.get("exit_event")) or (exit_times.get(cause["id"]) if cause else None)
        if end and (metadata := _sidecar(log, ".json")):
            return runner.transcript_answer(metadata[0], end=end, log=log)[:RETAINED_TEXT_LIMIT]

    exit_logs = {row["exit_event"]: log for log, row in executions.items() if row.get("exit_event") is not None}
    latest_block = next(reversed(blocks.values()), None)
    block_logs = set()
    for ident, row in blocks.items():
        cause = causes.get(ident)
        log = exit_logs.get(cause["id"]) if cause else None
        legacy = cause is None or cause["block_id"] is None
        if (legacy and not log and row is latest_block and last_run and notifications.matches_block(row, preview)
                and EXIT_REASON.search(row["body"] or "") and (path := runner.log_path(last_run["terminal"]))):
            log = str(path)
        if log:
            block_logs.add(log)
        final = execution_message(log, cause) if log and legacy else None
        body = _block_text(row["body"], cause, final)
        add(anchors[ident], row["ts"], "message", "block", body, order=cause["id"] if cause else 0,
            cause=cause["kind"] if cause else None)

    current_id = None
    reported_blocks = {notifications.blocked_text(b["body"]) for b in blocks.values() if b["body"]}
    reported_memos = {e["detail"]: f"event:{e['id']}" for e in events if e["kind"] == "agent_message"}
    for r in runs:
        add(f"run:{r['id']}", r["created_at"], "result", "run", order=r["id"], repo=r["repo"], worktree=r["worktree_name"],
            status=r["state"], origin=r["origin"], workspace_status=r["ws_status"])
        if not (memo := r["ws_comment"]):
            continue
        memo_id = None
        if run_block_reason(r) is not None:
            question = notifications.blocked_text(memo)
            if latest_block is not None and notifications.matches_block(latest_block, memo):
                memo_id = anchors[latest_block["id"]]
            elif question not in reported_blocks or r is last_run:
                ident = notifications.run_block_id(r["id"], latest_block and latest_block["id"])
                path = runner.log_path(r["terminal"]) if EXIT_REASON.search(question) else None
                log = str(path) if path else None
                if log:
                    block_logs.add(log)
                memo_id = add(ident, r["updated_at"], "message", "block",
                              _block_text(question, final=execution_message(log) if log else None), cause=None)
        elif not memo.startswith("answered: "):
            memo_id = reported_memos.get(memo) or add(f"run-memo:{r['id']}", r["updated_at"], "message", "workspace_memo", memo)
        if r is last_run:
            current_id = memo_id
    if not current_id and latest_block:
        current_id = anchors[latest_block["id"]]
    if t["reply"] and latest_reply is None:
        add("pending-reply", None, "message", "reply", t["reply"], block_id=current_id)

    reported_text = [(timestamp(e["ts"]), visible_text(e["detail"])) for e in events if e["kind"] == "agent_message"]
    reported_text.extend((timestamp(blocks[ident]["ts"]), visible_text(blocks[ident]["body"]))
                         for ident, cause in causes.items() if cause["kind"] == "ws_set_blocked")
    for log, row in executions.items():
        started = _iso(row.get("started_at")) or row.get("fallback_at")
        finished = _iso(row.get("finished_at"))
        execution_id = "execution:" + sha256(Path(log).name.encode()).hexdigest()[:24]
        add(execution_id, started, "result", "execution", finished_at=finished, exit_code=row.get("exit_code"), tool=row.get("tool"),
            workspace_signal=None if row.get("has_ws_set") is None else bool(row["has_ws_set"]), run_id=row.get("run_id"))
        if log in block_logs:
            continue  # the exit's message is part of the saved question
        if text := execution_message(log):
            start, end = row.get("started_at"), row.get("finished_at")
            answer = visible_text(notifications.blocked_text(text))
            if row.get("has_ws_set") and (
                (last_run and row.get("run_id") == last_run["id"] and preview
                 and answer == visible_text(notifications.blocked_text(preview)))
                or (start and end and any(at is not None and int(start) <= at <= end and answer == saved
                                         for at, saved in reported_text))
            ):
                continue
            add(execution_id + ":message", finished or started, "message", "agent_message", text, execution_id=execution_id)

    error = pipeline.configuration_error(con, t)
    if error:
        current_id = configuration_id if error == saved_configuration else add(
            "configuration:" + sha256(error.encode()).hexdigest()[:24], t["last_seen"], "system", "configuration", error)
    current_block = None
    if t["stage"] in pipeline.BLOCKED_STAGES:
        current_block = {"record_id": current_id, "reply_pending": bool(t["reply"]), "configuration_error": bool(error),
                         "can_reply": bool(t["stage"] == "blocked" and not error and last_run and last_run["worktree_path"])}
    return {"project": project, "ticket": {k: (t[k] or "open") if k == "stage" else visible_text(t[k]) if k in ("url", "name") else t[k]
                                          for k in ("gid", "key", "name", "url", "stage")},
            "current_block": current_block, "timeline": [record for _, record in sorted(entries, key=lambda item: item[0])]}
