"""CLI subcommands for the ticket pipeline, checks/reviews, milestones, approvals, and deployments."""
# pyright: reportUnknownMemberType=false, reportUnknownArgumentType=false, reportUnknownVariableType=false, reportUnknownLambdaType=false
# Dispatches argparse subcommands to legacy non-strict handlers.
from __future__ import annotations

import argparse
import json
import os
from argparse import Namespace
from pathlib import Path

from . import asana_write as AW
from . import chat as CH
from . import checks as K
from . import config as G
from . import deploy as D
from . import dispatch, global_chat, notion, runner, ticket_sync
from . import metrics_usage as MU
from . import milestone as MS
from . import pipeline as P
from . import release as R
from . import track as T
from .cli_common import Subparsers, action, log_errors, milestone_parent_gid
from .storage.db import db
from .storage.queries import find_ticket_row


def cmd_attach(a: Namespace) -> None:
    """How to continue a ticket's agent session by hand (runner handle -> codex resume / claude --resume)."""
    con = db()
    t = P.find_ticket(con, a.ticket)
    r = P.latest_run(con, t["gid"])
    if not r:
        raise SystemExit(f"{t['key']} has no run")
    h = r["terminal"]
    if not runner.is_handle(h):
        raise SystemExit(f"{t['key']}: no local runner handle ({h or 'no agent'}); worktree: {r['worktree_path']}")
    alive, code = runner.agent_state(h)
    info = runner.settings_of(h)
    how = " ".join(str(x) for x in (info.get("agent"), info.get("model"), info.get("effort"),
                                    "ultracode" if info.get("ultracode") else None) if x)
    print(f"{t['key']} {r['repo']}/{r['worktree_name']}: {how or 'agent'} {'running' if alive else f'exited ({code})'}")
    print(f"log: {h.split(' ', 1)[1]}")
    cmd = runner.resume_cmd(h)
    print(f"cd {r['worktree_path']} && {cmd}" if cmd else "no session id in the log yet")
    if alive:
        print("(stop it first: tp drop stops and skips the ticket; or kill the agent's process group "
              f"{h.split(' ', 1)[0]})")


def cmd_list(a: Namespace) -> None:
    con = db()
    q = "SELECT key,stage,due_on,project_name,name FROM tickets WHERE completed=0 AND assigned=1"
    if a.stage:
        q += f" AND stage IN ({','.join('?' * len(a.stage))})"
    rows = con.execute(q + " ORDER BY due_on IS NULL, due_on", a.stage or ()).fetchall()
    if a.json:
        print(json.dumps([dict(r) for r in rows], ensure_ascii=False, indent=1))
        return
    for r in rows:
        print(f"{r['key']:<22} {r['stage']:<12} {r['due_on'] or '-':<10} {(r['project_name'] or '-')[:26]:<26} {r['name']}")
    print(f"({len(rows)})")


def cmd_show(a: Namespace) -> None:
    con = db()
    ref = a.ticket
    t = find_ticket_row(con, ref)
    if t:
        print(json.dumps(MS.ticket_detail(con, t), ensure_ascii=False, indent=1))
        return
    if (parent_gid := milestone_parent_gid(con, ref)) and (ms := MS.detail(con, parent_gid)):
        print(json.dumps(ms, ensure_ascii=False, indent=1))
        return
    raise SystemExit(f"ticket not found: {ref}")


@log_errors
def cmd_asana(a: Namespace) -> None:
    """tp asana comment|create|update|tag (asana_write.py); a failure is an error event named cmd_asana."""
    if a.op == "create" and os.environ.get("TP_AGENT"):
        raise SystemExit("에이전트는 `tp asana create`로 티켓을 만들 수 없어요. `tp ticket create` 또는 `tp milestone create`를 사용하세요.")
    a.call(a)


def cmd_milestone_done(a: Namespace) -> None:
    con = db()
    parent = milestone_parent_gid(con, a.parent) or a.parent
    try:
        MS.mark_done(parent, cancel=a.cancel, force=a.force)
    except MS.OtherSubtasksInProgress as e:
        raise SystemExit(
            f"경고: {e}\n그래도 마일스톤 작업 완료를 진행하려면 --force 플래그를 붙여 다시 실행하세요."
        ) from None
    except notion.NotionError as e:
        raise SystemExit(str(e)) from None


def cmd_chat_search(a: Namespace) -> None:
    """tp chat search "<query>" [--project <id>] [--limit <n>] [--json]: read-only FTS5 chat archive search."""
    proj = a.project if a.project is not None else CH.current_chat_project()
    highlight = ("<mark>", "</mark>") if a.json else ("[", "]")
    results = CH.search_messages(a.query, project=proj, limit=a.limit, highlight=highlight, escape_html=a.json)
    if a.json:
        print(json.dumps({"project_id": proj, "query": a.query, "results": results}, ensure_ascii=False, indent=1))
        return
    if not results:
        print("검색 결과가 없어요")
        return
    for r in results:
        kind = "아카이브" if r["is_archive"] else "메인"
        ts = r["ts"] or "-"
        title = r["conversation_title"] or ""
        print(f"[{kind}] {ts} ({r['conversation_id']} · {r['role']}) {title}")
        print(f"  {r['snippet']}")


def cmd_chat_attach(a: Namespace) -> None:
    ident = os.environ.get("TP_CHAT_ID", "")
    if ident.startswith("gc_"):
        try:
            count = global_chat.attach(db(), a.paths)
        except global_chat.GlobalChatError as err:
            raise SystemExit(str(err)) from None
    else:
        count = CH.attach(a.paths)
    print(f"답변에 파일 {count}개를 첨부했어요")


def register(sp: Subparsers) -> None:
    sp.add_parser("sync").set_defaults(fn=log_errors(lambda a: ticket_sync.sync()))
    d = sp.add_parser("dispatch")
    d.add_argument("--dry-run", action="store_true")
    d.add_argument("--only")
    d.set_defaults(fn=log_errors(lambda a: dispatch.dispatch(dry_run=a.dry_run, only=a.only)))
    sp.add_parser("scan").set_defaults(fn=log_errors(lambda a: P.scan()))
    sp.add_parser("track").set_defaults(fn=log_errors(lambda a: T.track_deploys()))

    ws = sp.add_parser("ws-set", help="agent completion signal from inside its worktree")
    ws.add_argument("--status", required=True, choices=["in-review", "todo"])
    ws.add_argument("--comment", required=True, help='"PR #<n> ready: ..." or "BLOCKED: <question for the owner>"')
    ws.add_argument("--path", default=".")
    ws.set_defaults(fn=action(lambda a: P.ws_set(a.status, a.comment, a.path)))

    at = sp.add_parser("attach", help="print how to resume a ticket's agent session by hand")
    at.add_argument("ticket")
    at.set_defaults(fn=cmd_attach)

    chat = sp.add_parser("chat", help="프로젝트 채팅")
    chat_sp = chat.add_subparsers(dest="op", required=True)
    attach = chat_sp.add_parser("attach", help="현재 답변에 파일 첨부")
    attach.add_argument("paths", nargs="+", type=Path, metavar="PATH")
    attach.set_defaults(fn=action(cmd_chat_attach))
    search = chat_sp.add_parser("search", help="프로젝트 과거 채팅 기록 검색 (읽기 전용)")
    search.add_argument("query", help="검색어")
    search.add_argument("--project", help="프로젝트 id (생략 시 현재 채팅 프로젝트 또는 전체)")
    search.add_argument("--limit", type=int, default=CH.SEARCH_DEFAULT_LIMIT,
                        help=f"최대 결과 개수 (기본 {CH.SEARCH_DEFAULT_LIMIT}, 최대 {CH.SEARCH_MAX_LIMIT})")
    search.add_argument("--json", action="store_true", help="JSON 형식으로 출력")
    search.set_defaults(fn=action(cmd_chat_search))

    t = sp.add_parser("triage-list")
    t.add_argument("--json", action="store_true")
    t.set_defaults(fn=action(lambda a: print(json.dumps(P.triage_list(), ensure_ascii=False, indent=1))))

    s = sp.add_parser("assign")
    s.add_argument("ticket")
    s.add_argument("repo", nargs="?")
    s.set_defaults(fn=action(lambda a: P.assign(a.ticket, a.repo)))

    for name, val in (("skip", True), ("unskip", False)):
        x = sp.add_parser(name)
        x.add_argument("ticket")
        x.set_defaults(fn=action(lambda a, v=val: P.set_skip(a.ticket, v)))

    dr = sp.add_parser("drop", help="stop a ticket's agent, abandon its run and skip the ticket (same as the dashboard 그만두기)")
    dr.add_argument("ticket")
    dr.set_defaults(fn=action(lambda a: P.drop(a.ticket)))

    ad = sp.add_parser("adopt", help="link an existing worktree of a known repo to a ticket")
    ad.add_argument("ticket")
    ad.add_argument("worktree", help="path, display name or id")
    ad.set_defaults(fn=action(lambda a: P.adopt(a.ticket, a.worktree)))

    rq = sp.add_parser("review-queue")
    rq.add_argument("--json", action="store_true")
    rq.add_argument("--pr", help="filter the queue to a single PR URL")
    rq.set_defaults(fn=action(lambda a: print(json.dumps(P.review_queue(pr_url=a.pr), ensure_ascii=False, indent=1))))

    ck = sp.add_parser("check", help="tp's own repo checks on PR heads (settings repo.<name>.checks)")
    ck.add_argument("--pr", help="run one PR's head now, in the foreground (default: start what is due, detached)")
    ck.add_argument("--sha", help="with --pr: only if this is still the head")
    ck.add_argument("--repo", help="with --ref: run the repo's checks on a ref of its host checkout, no DB writes")
    ck.add_argument("--ref", help="e.g. origin/staging")
    ck.add_argument("--force", action="store_true", help="re-read GitHub CI checks immediately without waiting for backoff")
    ck.add_argument("--record", type=int, help=argparse.SUPPRESS)  # 설정 page trial run id (config.start_check_run)
    ck.set_defaults(fn=log_errors(lambda a: G.record_check_run(a.record, a.repo, a.ref) if a.record else
                                  K.baseline(a.repo, a.ref) if a.repo else
                                  K.run_pr(a.pr, a.sha) if a.pr else
                                  (K.tick(force_ci=True) if a.force else K.tick())))

    rst = sp.add_parser("review-start", help="자동 리뷰의 PR별 지표 집계를 시작해요")
    rst.add_argument("--pr", required=True)
    rst.set_defaults(fn=action(lambda a: MU.start_review(db(), a.pr)))

    rs = sp.add_parser("review-save")
    rs.add_argument("--pr", required=True)
    rs.add_argument("--sha", required=True)
    rs.add_argument("--verdict", required=True, choices=["approve", "changes", "blocked"])
    rs.add_argument("--summary", required=True)
    rs.add_argument("--file", required=True)
    rs.add_argument("--shot", action="append", default=[], help="PNG to embed in the PR comment (repeatable)")
    rs.add_argument("--findings", help="JSON file of structured review findings (overrides ```findings block in --file)")
    rs.add_argument("--no-post", action="store_true")
    rs.set_defaults(fn=action(lambda a: P.review_save(a.pr, a.sha, a.verdict, a.file, a.summary, post=not a.no_post,
                                                      shots=a.shot, findings_file=a.findings,
                                                      manual=not os.environ.get("TP_AGENT"))))

    ap_ = sp.add_parser("approve", help="request a staging merge for an AI-approved #03 PR (same as the dashboard button)")
    ap_.add_argument("ticket")
    ap_.add_argument("--cancel", action="store_true")
    ap_.add_argument("--override", metavar="REASON", help="approve although tp checks of the head did not pass")
    ap_.add_argument("--override-review", metavar="REASON",
                      help="approve although the AI review of the head said blocked/changes (that head only)")
    ap_.set_defaults(fn=action(lambda a: R.request_approval(a.ticket, cancel=a.cancel, override=a.override,
                                                            override_review=a.override_review)))

    md = sp.add_parser("milestone-done", help="마일스톤 작업 완료 (same as the 마일스톤 page button): open its milestone PRs")
    md.add_argument("parent", help="Milestone parent gid (Asana gid, notion:<page id>, gh:<owner/repo>#<number>)")
    md.add_argument("--cancel", action="store_true")
    md.add_argument("--force", action="store_true", help="다른 담당자 미완료 하위 작업이 있어도 강제로 마일스톤 작업 완료 처리")
    md.set_defaults(fn=action(cmd_milestone_done))

    co = sp.add_parser("check-override", help="ignore the tp checks of a ticket's open PR head (sends it to the AI review)")
    co.add_argument("ticket")
    co.add_argument("reason")
    co.set_defaults(fn=action(lambda a: R.override_checks(a.ticket, a.reason)))

    sp.add_parser("approvals").set_defaults(fn=log_errors(lambda a: R.process_approvals()))
    sp.add_parser("milestones", help="milestone auto-merges, branch sync, milestone PRs (milestone.py)").set_defaults(
        fn=log_errors(lambda a: print(MS.tick())))

    dp = sp.add_parser("deploy", help="request a deploy (same as the 배포 page): staging | direct | promote | all | preview")
    dp.add_argument("mode", choices=list(D.MODES))
    dp.add_argument("--ticket")
    dp.add_argument("--repo")
    dp.add_argument("--pr", metavar="URL", help="PR to promote (defaults to the latest run's PR)")
    dp.add_argument("--bump", default="patch", choices=list(D.BUMPS),
                    help="version bump for release PR / npm version: patch | minor | major")
    dp.set_defaults(fn=action(lambda a: print(D.request_deploy(a.mode, a.ticket, a.repo, pr_url=a.pr, bump=a.bump) or "approval requested")))

    dc = sp.add_parser("deploy-cancel")
    dc.add_argument("id", type=int)
    dc.set_defaults(fn=action(lambda a: D.cancel_deploy(a.id)))

    sp.add_parser("deploys", help="advance dashboard deploys one step").set_defaults(fn=log_errors(lambda a: D.deploy_tick()))

    rt = sp.add_parser("release-tick", help="advance today's release train one step")
    rt.add_argument("--force", action="store_true", help="start even if it is not a release weekday/time or on hold")
    rt.set_defaults(fn=log_errors(lambda a: print(R.release_tick(force=a.force))))

    sp.add_parser("release-status").set_defaults(fn=action(lambda a: print(json.dumps({
        "next_release_at": R.next_release_at().isoformat(),
        "staged": R.staged_pr_urls(db()),
        "today": [dict(r) for r in db().execute("SELECT * FROM releases WHERE day=? ORDER BY id", (R.today(),))],
    }, ensure_ascii=False, indent=1))))

    aw = sp.add_parser("asana", help="Asana writes for chat / ticket agents (tp holds the token): comment | create | update | tag")
    asp = aw.add_subparsers(dest="op", required=True)
    x = asp.add_parser("comment", help="add a comment to a task")
    x.add_argument("ticket", help="ticket key or Asana task gid")
    x.add_argument("text")
    x.set_defaults(fn=cmd_asana, call=action(lambda a: AW.comment(a.ticket, a.text)))
    x = asp.add_parser("create", help="create a task in a project (CLI only; agents use tp ticket create / tp milestone create)")
    x.add_argument("--project", required=True, help="project id (설정) or Asana project gid")
    x.add_argument("--title", required=True)
    x.add_argument("--notes")
    x.add_argument("--assignee", help="me or a user gid")
    x.add_argument("--tag", action="append", default=[], help="tag name (repeatable; created when missing)")
    x.add_argument("--parent", help="ticket key or Asana task gid: create it as that task's subtask")
    x.set_defaults(fn=cmd_asana, call=action(lambda a: AW.create(a.project, a.title, a.notes, a.assignee, a.tag, a.parent)))
    x = asp.add_parser("update", help="change a task")
    x.add_argument("ticket", help="ticket key or Asana task gid")
    x.add_argument("--completed", choices=["true", "false"])
    x.add_argument("--assignee", help="me, a user gid, or none")
    x.add_argument("--title")
    x.add_argument("--notes")
    x.set_defaults(fn=cmd_asana, call=action(lambda a: AW.update(a.ticket, a.completed, a.assignee, a.title, a.notes)))
    x = asp.add_parser("tag", help="add a tag by name (created in the workspace when missing)")
    x.add_argument("ticket", help="ticket key or Asana task gid")
    x.add_argument("name")
    x.set_defaults(fn=cmd_asana, call=action(lambda a: AW.tag(a.ticket, a.name)))

    ls = sp.add_parser("list")
    ls.add_argument("--stage", nargs="*")
    ls.add_argument("--json", action="store_true")
    ls.set_defaults(fn=cmd_list)

    sh = sp.add_parser("show", help="show a ticket or milestone as JSON")
    sh.add_argument("ticket")
    sh.set_defaults(fn=cmd_show)
