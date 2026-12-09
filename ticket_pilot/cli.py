"""tp: toothpaste (치약) CLI. tp = ToothPaste."""
from __future__ import annotations

import argparse
import getpass
import json
import os
import sys
import traceback
from pathlib import Path

from . import asana_write as AW
from . import cleanup as C
from . import chat as CH
from . import config as G
from . import checks as K
from . import deploy as D
from . import diffs as F
from . import gardener as GA
from . import guide as GD
from . import migrate as M
from . import mode as MO
from . import milestone as MS
from . import metrics as MET
from . import metrics_usage as MU
from . import automation, dispatch, notion, notion_write, precheck, tick, ticket_sync, ticket_write
from . import pipeline as P
from . import release as R
from . import review
from . import review_findings
from . import routines
from . import setup as S
from . import runner
from . import skills as SK
from . import track as T
from . import update as U
from . import wake, worktree_dev
from .runtime import DOCKER_OFF, docker
from .storage.db import db, load_map
from .storage.records import event


def _log_errors(fn):
    def wrap(*a, **k):
        try:
            return fn(*a, **k)
        except SystemExit:
            raise
        except Exception as e:  # noqa: BLE001
            traceback.print_exc()
            try:
                con = db()
                con.rollback()
                event(con, "error", f"{getattr(fn, '__name__', 'cmd')}: {e}")
                con.commit()
            except Exception:  # noqa: BLE001
                pass
            sys.exit(2)
    return wrap


@_log_errors
def cmd_precheck_dispatch(a):
    pending = precheck.dispatch()
    print(f"triage needed: {pending}")
    sys.exit(0 if pending else 1)


@_log_errors
def cmd_precheck_review(a):
    count = precheck.review()
    print(f"review queue: {count}")
    sys.exit(0 if count else 1)


@_log_errors
def cmd_precheck_diff(a):
    sys.exit(0 if precheck.diff() else 1)


@_log_errors
def cmd_precheck_cleanup(a):
    count = precheck.cleanup_worktrees()
    print(f"cleanup queue: {count}")
    sys.exit(0 if count else 1)


@_log_errors
def cmd_precheck_gardener(a):
    count = precheck.gardener()
    print(f"gardener queue: {count}")
    sys.exit(0 if count else 1)


def _not_docker(fn):
    """tp setup / migrate / update install on the host (launchd, systemd, the checkout): off in Docker mode."""
    def wrap(a):
        if docker():
            sys.exit(f"{DOCKER_OFF}. 업데이트는 호스트에서: git pull && (cd docker && docker compose up -d --build)")
        from . import mode
        if mode.current() == "docker":  # switched with tp mode docker: launchd would start a second tick on the 444 DB
            sys.exit("Docker로 전환돼 있어요 (tp mode docker). 업데이트: git pull && (cd docker && docker compose up -d --build); "
                     "호스트로 되돌리기: bin/tp mode host --apply")
        return fn(a)
    return wrap


def cmd_attach(a):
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
    a = runner.settings_of(h)
    how = " ".join(str(x) for x in (a.get("agent"), a.get("model"), a.get("effort"), "ultracode" if a.get("ultracode") else None) if x)
    print(f"{t['key']} {r['repo']}/{r['worktree_name']}: {how or 'agent'} {'running' if alive else f'exited ({code})'}")
    print(f"log: {h.split(' ', 1)[1]}")
    cmd = runner.resume_cmd(h)
    print(f"cd {r['worktree_path']} && {cmd}" if cmd else "no session id in the log yet")
    if alive:
        print("(stop it first: tp drop stops and skips the ticket; or kill the agent's process group "
              f"{h.split(' ', 1)[0]})")


def cmd_list(a):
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


def _milestone_parent_gid(con, ref: str) -> str | None:
    if page_id := notion_write.parse_page_id(ref):
        return f"notion:{page_id}"
    text = (ref or "").strip()
    if not text:
        return None
    if text[:3].upper() == "AS-" and text[3:].isdigit():
        return text[3:]
    if text.isdigit():
        return text
    if text.lower().startswith("gh:"):
        row = con.execute(
            "SELECT parent_gid FROM tickets WHERE lower(parent_gid)=lower(?) AND (gid LIKE 'ms:%' OR in_milestone=1) LIMIT 1",
            (text,),
        ).fetchone()
        return row["parent_gid"] if row else text
    return None


def cmd_show(a):
    con = db()
    ref = a.ticket
    t = con.execute("SELECT * FROM tickets WHERE gid=? OR lower(key)=lower(?)", (ref, ref)).fetchone()
    if not t and (page_id := notion_write.parse_page_id(ref)):
        t = con.execute("SELECT * FROM tickets WHERE gid=?", (f"notion:{page_id}",)).fetchone()
    if t:
        print(json.dumps(MS.ticket_detail(con, t), ensure_ascii=False, indent=1))
        return
    if (parent_gid := _milestone_parent_gid(con, ref)) and (ms := MS.detail(con, parent_gid)):
        print(json.dumps(ms, ensure_ascii=False, indent=1))
        return
    raise SystemExit(f"ticket not found: {ref}")


def _print_changes(ch):
    for c in ch:
        print(f"{c['scope']}  {c['key']}: {json.dumps(c['old'], ensure_ascii=False)} -> {json.dumps(c['new'], ensure_ascii=False)}")
    print(f"({len(ch)}개 바뀜)" if ch else "바뀐 것 없음")


def cmd_config(a):
    """tp config get|set|export|import|history (settings live in data/tp.db since TP-49)."""
    try:
        if a.op == "get":
            print(json.dumps(G.get(a.path or ""), ensure_ascii=False, indent=2))
        elif a.op == "set":
            try:
                val = json.loads(a.value)
            except json.JSONDecodeError:
                raise SystemExit(f"값은 JSON이어야 해요 (문자열은 따옴표까지: '\"staging\"'): {a.value}") from None
            _print_changes(G.set_path(a.path, val, actor="cli", dry_run=a.dry_run))
        elif a.op == "export":
            doc = G.export(a.file)
            if not a.file:
                print(json.dumps(doc, ensure_ascii=False, indent=2))
        elif a.op == "import":
            _print_changes(G.import_file(a.file))
        elif a.op == "history":
            for h in reversed(G.history(a.scope, limit=a.limit)):
                print(f"{h['ts']} {h['actor']:<9} {h['scope']:<20} {h['key']}: "
                      f"{json.dumps(h['old'], ensure_ascii=False)} -> {json.dumps(h['new'], ensure_ascii=False)}")
    except G.ConfigError as e:
        print("저장하지 않았어요:", file=sys.stderr)
        for x in e.errors:
            print(f"  - {x}", file=sys.stderr)
        sys.exit(1)


@_log_errors
def cmd_asana(a):
    """tp asana comment|create|update|tag (asana_write.py); a failure is an error event named cmd_asana."""
    if a.op == "create" and os.environ.get("TP_AGENT"):
        raise SystemExit("에이전트는 `tp asana create`로 티켓을 만들 수 없어요. `tp ticket create` 또는 `tp milestone create`를 사용하세요.")
    a.call(a)


def cmd_notion_app(a):
    """Provision the installation's OAuth app without passing the secret in argv."""
    secret = getpass.getpass("Notion 클라이언트 시크릿: ") if sys.stdin.isatty() else sys.stdin.readline()
    try:
        notion.save_app(a.client_id, secret.rstrip("\r\n"))
    except notion.NotionError as e:
        raise SystemExit(str(e)) from None
    print("Notion OAuth 앱을 저장했어요. 전역 설정 → Notion에서 로그인하세요.")


def cmd_dev(a):
    con = db()
    if a.op == "start":
        result = worktree_dev.start(con, a.worktree, a.port)
    elif a.op == "status":
        result = worktree_dev.status(con, a.worktree)
    else:
        worktree_dev.stop(con, a.worktree)
        result = {"status": "stopped"}
    print(json.dumps(result, ensure_ascii=False))


def cmd_routine(a):
    con = db()
    try:
        if a.op == "list":
            rows = routines.list_routines(con)
            if a.json:
                print(json.dumps(rows, ensure_ascii=False, indent=1))
                return
            for r in rows:
                state = "running" if r["running"] else ("enabled" if r["enabled"] else "disabled")
                print(f"{r['id']:<16} {state:<9} {r['schedule_kind']:<9} {(r['next_run_at'] or '-'):<25} "
                      f"{(r['last_status'] or '-'):<10} {r['name']}")
            print(f"({len(rows)})")
        elif a.op == "show":
            print(json.dumps(routines.get_routine(con, a.id), ensure_ascii=False, indent=1))
        elif a.op == "run":
            run = routines.trigger_run(con, a.id, trigger="manual")
            if a.json:
                print(json.dumps(run, ensure_ascii=False, indent=1))
            else:
                print(f"started run #{run['id']} for {run['routine_id']} ({run['handle'] or '-'})")
        elif a.op in ("enable", "disable"):
            updated = routines.set_enabled(con, a.id, a.op == "enable")
            print(f"{updated['id']}: {'enabled' if updated['enabled'] else 'disabled'} "
                  f"(next: {updated['next_run_at'] or '-'})")
        elif a.op == "runs":
            rows = routines.list_runs(con, a.id, limit=a.limit)
            if a.json:
                print(json.dumps(rows, ensure_ascii=False, indent=1))
                return
            for r in rows:
                dur = f"{r['duration_s']:.1f}s" if r["duration_s"] is not None else "-"
                print(f"#{r['id']:<5} {r['routine_id']:<16} {r['trigger']:<9} {r['status']:<10} "
                      f"{dur:<8} {r['started_at']} {r['summary'] or ''}")
            print(f"({len(rows)})")
    except routines.RoutineError as e:
        print(str(e), file=sys.stderr)
        sys.exit(1)


def cmd_review_findings(a):
    con = db()
    try:
        if a.op == "list":
            rows = review_findings.list_findings(
                con,
                repo=a.repo,
                status=a.status,
                category=a.category,
                pr_url=a.pr,
                dedup_pr=a.dedup_pr,
                limit=a.limit,
            )
            if a.json:
                print(json.dumps(rows, ensure_ascii=False, indent=1))
                return
            for r in rows:
                loc = f"{r['path'] or '-'}::{r['symbol'] or '-'}"
                print(f"#{r['id']:<4} {r['status']:<8} {r['category']:<13} {(r['repo'] or '-'):<18} {loc}  {r['summary']}")
            print(f"({len(rows)})")
        elif a.op == "summary":
            rows = review_findings.summarize_findings(
                con,
                repo=a.repo,
                status=a.status,
                min_occurrences=a.min_occurrences,
            )
            if a.json:
                print(json.dumps(rows, ensure_ascii=False, indent=1))
                return
            for r in rows:
                loc = f"{r['path'] or '-'}::{r['symbol'] or '-'}"
                first_summary = r["summaries"][0] if r["summaries"] else ""
                print(f"{r['pr_count']} PRs ({r['finding_count']} rows)  {r['category']:<13} {loc}  {first_summary}")
            print(f"({len(rows)})")
        elif a.op == "update":
            rows = review_findings.update_findings_status(
                con,
                a.ids,
                a.status,
                encoded_by=a.encoded_by,
            )
            if a.json:
                print(json.dumps(rows, ensure_ascii=False, indent=1))
                return
            for r in rows:
                print(f"#{r['id']}: {r['status']} (encoded_by={r['encoded_by'] or '-'})")
    except review_findings.FindingError as e:
        print(str(e), file=sys.stderr)
        sys.exit(1)


def cmd_skills(a):
    try:
        report = SK.sync_bundled(check=a.check)
    except SK.SkillError as e:
        print(str(e), file=sys.stderr)
        sys.exit(1)
    if a.json:
        print(json.dumps(report, ensure_ascii=False, indent=2))
    else:
        print(SK.format_sync_report(report))
    if report["has_errors"]:
        sys.exit(1)


def cmd_gardener(a):
    con = db()
    try:
        if a.op == "status":
            data = GA.status(con)
            if a.json:
                print(json.dumps(data, ensure_ascii=False, indent=1))
                return
            print(f"global.garden.enabled={data['global_enabled']}  eligible={data['eligible_count']}")
            for r in data["repos"]:
                state = "eligible" if r["eligible"] else f"skip ({'; '.join(r['reasons'])})"
                print(f"{r['repo']:<22} {state}")
        elif a.op == "queue":
            items = GA.queue(con, repo=a.repo, include_ineligible=a.all)
            if a.json:
                print(json.dumps(items, ensure_ascii=False, indent=1))
                return
            for item in items:
                print(
                    f"{item['repo']:<22} groups={len(item['findings_groups'])} "
                    f"changes={len(item['changes_reviews'])} checks={len(item['checks_history'])} "
                    f"reverts={len(item['reverts'])}"
                )
            print(f"({len(items)})")
        elif a.op == "record":
            res = GA.record_run(
                con,
                a.repo,
                tickets=a.ticket or [],
                proposal_ids=a.proposal_id or [],
                status=a.status,
                trigger=a.trigger,
                run_id=a.run_id,
                summary=a.summary or "",
                url=a.url,
                note=a.note or "",
            )
            if a.json:
                print(json.dumps(res, ensure_ascii=False, indent=1))
            else:
                print(
                    f"{res['repo']}: {res['result']} (tickets={','.join(res['tickets']) or '-'}, "
                    f"proposals={','.join(str(x) for x in res['proposal_ids']) or '-'}, notified={res['notified']})"
                )
        elif a.op == "propose":
            body_text = a.body
            if a.body_file is not None:
                try:
                    body_text = a.body_file.read_text(encoding="utf-8")
                except OSError as exc:
                    raise GA.GardenerError(f"본문 파일을 읽을 수 없어요: {exc}") from None
            if body_text is None or not body_text.strip():
                raise GA.GardenerError("--body 또는 --body-file이 필요해요")
            res = GA.create_proposal(
                con,
                a.repo,
                title=a.title,
                body=body_text,
                category=a.category or "",
                path=a.path or "",
                symbol=a.symbol or "",
                pr_count=a.pr_count,
                finding_ids=a.finding_id or [],
                evidence=a.evidence_json,
                run_id=a.run_id,
            )
            if a.json:
                print(json.dumps(res, ensure_ascii=False, indent=1))
            else:
                print(f"#{res['id']} [{res['repo']}] {res['status']}: {res['title']}")
        elif a.op == "proposals":
            rows = GA.list_proposals(con, repo=a.repo, status=a.status, limit=a.limit)
            if a.json:
                print(json.dumps(rows, ensure_ascii=False, indent=1))
                return
            for r in rows:
                tkey = r.get("ticket_key") or "-"
                print(f"#{r['id']:<4} {r['repo']:<18} {r['status']:<10} {tkey:<12} {r['title']}")
            print(f"({len(rows)})")
        elif a.op == "runs":
            rows = GA.list_runs(con, repo=a.repo, status=a.status, limit=a.limit)
            if a.json:
                print(json.dumps(rows, ensure_ascii=False, indent=1))
                return
            for r in rows:
                dur = f"{r['duration_s']:.1f}s" if r["duration_s"] is not None else "-"
                print(f"#{r['id']:<4} {r['repo']:<18} {r['trigger']:<9} {r['status']:<9} {dur:<8} {r['started_at']} {r['summary']}")
            print(f"({len(rows)})")
        elif a.op == "approve":
            res = GA.approve_proposal(con, a.id, actor="cli")
            if a.json:
                print(json.dumps(res, ensure_ascii=False, indent=1))
            else:
                t = res["ticket"]
                print(f"#{res['proposal']['id']}: approved -> {t['key']} {t['url']}")
        elif a.op == "dismiss":
            res = GA.dismiss_proposal(
                con,
                a.id,
                reason=a.reason or "",
                mark_findings_wontfix=bool(a.wontfix),
                actor="cli",
            )
            if a.json:
                print(json.dumps(res, ensure_ascii=False, indent=1))
            else:
                wf = res.get("wontfix_finding_ids") or []
                wf_note = f" (wontfix findings: {','.join(str(x) for x in wf)})" if wf else ""
                print(f"#{res['proposal']['id']}: dismissed{wf_note}")
        elif a.op == "recurrence":
            res = GA.recurrence_metrics(con, repo=a.repo, window_days=a.window_days)
            if a.json:
                print(json.dumps(res, ensure_ascii=False, indent=1))
            else:
                s = res["summary"]
                chg = f"{s['change_pct']:+.1f}%" if s["change_pct"] is not None else "-"
                print(
                    f"completed={s['completed_tickets']} window={res['window_days']}d "
                    f"findings={s['before_findings']}->{s['after_findings']} ({chg}) "
                    f"no_recurrence={s['no_recurrence_count']} improved={s['improved_count']} recurred={s['recurred_count']}"
                )
                for t in res["tickets"]:
                    t_chg = f"{t['change_pct']:+.1f}%" if t["change_pct"] is not None else "-"
                    print(
                        f"  #{t['proposal_id']} [{t['repo']}] {t['ticket_key'] or t['ticket_gid'] or '-'} "
                        f"{t['category']}: {t['before_findings']}->{t['after_findings']} ({t['status']}, {t_chg})"
                    )
        elif a.op == "run":
            res = GA.trigger_manual_run(con, a.repo, actor="cli", force=a.force)
            if a.json:
                print(json.dumps(res, ensure_ascii=False, indent=1))
            else:
                run = res["run"]
                print(f"started gardener run #{run['id']} for {run['repo']} ({run['handle'] or '-'})")
        elif a.op == "prose-audit":
            res = GA.trigger_prose_audit(con, a.repo, actor="cli", force=a.force)
            if a.json:
                print(json.dumps(res, ensure_ascii=False, indent=1))
            else:
                t = res["ticket"]
                print(f"{res['repo']}: {t['key']} {t['url']}")
    except GA.GardenerError as e:
        print(str(e), file=sys.stderr)
        sys.exit(1)
    except ticket_write.CreateError as e:
        e.exit()


def main(argv=None):
    argv = sys.argv[1:] if argv is None else argv
    parser = ticket_write.CreateParser if argv and argv[0] in ("ticket", "milestone") else argparse.ArgumentParser
    ap = parser(prog="tp", description="toothpaste (치약), tp = ToothPaste. 사용법: tp guide [주제]")
    sp = ap.add_subparsers(dest="cmd", required=True)
    gd = sp.add_parser("guide", help="사용 설명서 docs/guide.md: 주제 목록, 또는 한 주제 (milestone, deploy, ...)")
    gd.add_argument("topic", nargs="?")
    gd.set_defaults(fn=lambda a: sys.exit(GD.main(a.topic)))
    mk = sp.add_parser("mark", help="지표에 비교 시점을 기록해요")
    mk.add_argument("label")
    mk.set_defaults(fn=lambda a: print(json.dumps(MET.create_marker(db(), a.label), ensure_ascii=False)))
    na = sp.add_parser("notion-app", help="서버 비밀 저장소에 Notion OAuth 앱 등록 (시크릿은 숨김 입력 또는 표준 입력)")
    na.add_argument("--client-id", required=True, help="Notion OAuth 클라이언트 ID")
    na.set_defaults(fn=cmd_notion_app)
    notion_write.register(sp)
    ticket_write.register(sp)
    sp.add_parser("sync").set_defaults(fn=_log_errors(lambda a: ticket_sync.sync()))
    d = sp.add_parser("dispatch")
    d.add_argument("--dry-run", action="store_true")
    d.add_argument("--only")
    d.set_defaults(fn=_log_errors(lambda a: dispatch.dispatch(dry_run=a.dry_run, only=a.only)))
    sp.add_parser("scan").set_defaults(fn=_log_errors(lambda a: P.scan()))
    sp.add_parser("track").set_defaults(fn=_log_errors(lambda a: T.track_deploys()))
    sp.add_parser("precheck-dispatch").set_defaults(fn=cmd_precheck_dispatch)
    sp.add_parser("precheck-review").set_defaults(fn=cmd_precheck_review)
    sp.add_parser("precheck-diff").set_defaults(fn=cmd_precheck_diff)
    sp.add_parser("precheck-cleanup").set_defaults(fn=cmd_precheck_cleanup)
    sp.add_parser("precheck-gardener").set_defaults(fn=cmd_precheck_gardener)
    tk = sp.add_parser("tick", help="run the automations that are due (launchd, every minute)")
    tk.add_argument("--only", nargs="+", choices=[x[0] for x in automation.AUTOMATIONS], help="run just these, due or not")
    tk.add_argument("--wake", nargs="+", choices=list(wake.TARGETS), help="run woken targets now")
    tk.add_argument("--force", action="store_true", help="run every automation now")
    tk.add_argument("--maintenance", action="store_true", help=argparse.SUPPRESS)
    tk.set_defaults(fn=lambda a: tick.run_maintenance() if a.maintenance else tick.run_tick(
        only=a.only or (), force=a.force, wake_targets=a.wake or (),
        wake_only=bool(a.wake) and not a.only and not a.force))
    wk = sp.add_parser("wake", help="signal an immediate automation wake (dispatch, review, diff, cleanup, release)")
    wk.add_argument("targets", nargs="*", choices=list(wake.TARGETS))
    wk.add_argument("--reason", default="cli")
    wk.add_argument("--no-spawn", action="store_true", help="record the signal without spawning a host trigger")
    wk.add_argument("--drain", action="store_true", help=argparse.SUPPRESS)
    wk.set_defaults(fn=lambda a: wake.drain() if a.drain else (
        ap.error("at least one wake target is required") if not a.targets else
        print(json.dumps(wake.request(a.targets, reason=a.reason, spawn=not a.no_spawn), ensure_ascii=False))))
    ws = sp.add_parser("ws-set", help="agent completion signal from inside its worktree")
    ws.add_argument("--status", required=True, choices=["in-review", "todo"])
    ws.add_argument("--comment", required=True, help='"PR #<n> ready: ..." or "BLOCKED: <question for the owner>"')
    ws.add_argument("--path", default=".")
    ws.set_defaults(fn=lambda a: P.ws_set(a.status, a.comment, a.path))
    at = sp.add_parser("attach", help="print how to resume a ticket's agent session by hand")
    at.add_argument("ticket")
    at.set_defaults(fn=cmd_attach)
    chat = sp.add_parser("chat", help="프로젝트 채팅")
    attach = chat.add_subparsers(dest="op", required=True).add_parser("attach", help="현재 답변에 파일 첨부")
    attach.add_argument("paths", nargs="+", type=Path, metavar="PATH")
    attach.set_defaults(fn=lambda a: print(f"답변에 파일 {CH.attach(a.paths)}개를 첨부했어요"))
    cl = sp.add_parser("cleanup", help="remove ticket worktrees whose change is live in production")
    cl.add_argument("--dry-run", action="store_true", help="check only, remove nothing")
    cl.set_defaults(fn=_log_errors(lambda a: C.cleanup_scan(dry_run=a.dry_run)))
    cq = sp.add_parser("cleanup-queue")
    cq.add_argument("--json", action="store_true")
    cq.set_defaults(fn=lambda a: print(json.dumps(C.cleanup_queue(), ensure_ascii=False, indent=1)))
    cv = sp.add_parser("cleanup-verdict", help="agent verdict: is this worktree's PR in production (for that deployed sha)?")
    cv.add_argument("--path", required=True)
    cv.add_argument("--prod-sha", required=True)
    cv.add_argument("--verdict", required=True, choices=["live", "not_live"])
    cv.add_argument("--note", required=True)
    cv.set_defaults(fn=lambda a: C.save_verdict(a.path, a.prod_sha, a.verdict, a.note))
    sp.add_parser("diff-scan", help="compare production vs staging per repo (read-only)").set_defaults(fn=_log_errors(lambda a: F.diff_scan()))
    dq = sp.add_parser("diff-queue")
    dq.add_argument("--json", action="store_true")
    dq.set_defaults(fn=lambda a: print(json.dumps(F.diff_queue(), ensure_ascii=False, indent=1)))
    dn = sp.add_parser("diff-note", help="save the AI summary for a repo's staging head")
    dn.add_argument("--repo", required=True)
    dn.add_argument("--head", required=True)
    dn.add_argument("--level", required=True, choices=["ok", "check", "hold"])
    dn.add_argument("--file", required=True)
    dn.set_defaults(fn=lambda a: F.save_note(a.repo, a.head, a.level, a.file))
    cf = sp.add_parser("config", help="settings in data/tp.db: get | set | export | import | history")
    cs = cf.add_subparsers(dest="op", required=True)
    x = cs.add_parser("get", help="print a path (global.max_active_runs, repo.<name>.deploy, ...) or everything")
    x.add_argument("path", nargs="?")
    x = cs.add_parser("set", help="set a path to a JSON value; validated, recorded in the history, backed up")
    x.add_argument("path")
    x.add_argument("value", help="""JSON, e.g. 4, true, '"staging"', '[{"name":"lint","cmd":"pnpm lint"}]', null""")
    x.add_argument("--dry-run", action="store_true", help="validate and show the changes only")
    x = cs.add_parser("export", help="settings as {settings, project_map} JSON (stdout or file)")
    x.add_argument("file", nargs="?")
    x = cs.add_parser("import", help="replace the settings with an export or a data/backups file")
    x.add_argument("file")
    x = cs.add_parser("history", help="change history, optionally of one scope (global, a repo name, project:<id>)")
    x.add_argument("scope", nargs="?")
    x.add_argument("--limit", type=int, default=100)
    cf.set_defaults(fn=cmd_config)
    mg = sp.add_parser("migrate", help="move this install (checkout, data, worktrees) under one folder; preview without --apply")
    mg.add_argument("--to", required=True, help="e.g. ~/tp-work: <to>/app, <to>/worktrees, <to>/repos")
    mg.add_argument("--apply", action="store_true", help="really move (default: only print the plan)")
    mg.set_defaults(fn=_not_docker(lambda a: M.migrate(a.to, a.apply)))
    md = sp.add_parser("mode", help="Docker environment check, switch host <-> Docker (TP-165), or agents: the host agent settings into the container (TOOTHPASTE-141); preview without --apply")
    md.add_argument("what", nargs="?", default="check", choices=("check", "docker", "host", "agents"))
    md.add_argument("--apply", action="store_true", help="really switch (default: only print the plan)")
    md.add_argument("--admins", help="host -> Docker: TP_ADMINS, GitHub logins (default: the connected GitHub account)")
    md.set_defaults(fn=lambda a: MO.main(a.what, a.apply, a.admins))
    sp.add_parser("map-load").set_defaults(fn=lambda a: (lambda c: (load_map(c), P.restage(c), c.commit()))(db()))

    t = sp.add_parser("triage-list")
    t.add_argument("--json", action="store_true")
    t.set_defaults(fn=lambda a: print(json.dumps(P.triage_list(), ensure_ascii=False, indent=1)))
    s = sp.add_parser("assign")
    s.add_argument("ticket")
    s.add_argument("repo", nargs="?")
    s.set_defaults(fn=lambda a: P.assign(a.ticket, a.repo))
    for name, val in (("skip", True), ("unskip", False)):
        x = sp.add_parser(name)
        x.add_argument("ticket")
        x.set_defaults(fn=lambda a, v=val: P.set_skip(a.ticket, v))
    dr = sp.add_parser("drop", help="stop a ticket's agent, abandon its run and skip the ticket (same as the dashboard 그만두기)")
    dr.add_argument("ticket")
    dr.set_defaults(fn=lambda a: P.drop(a.ticket))
    ad = sp.add_parser("adopt", help="link an existing worktree of a known repo to a ticket")
    ad.add_argument("ticket")
    ad.add_argument("worktree", help="path, display name or id")
    ad.set_defaults(fn=lambda a: P.adopt(a.ticket, a.worktree))

    rq = sp.add_parser("review-queue")
    rq.add_argument("--json", action="store_true")
    rq.set_defaults(fn=lambda a: print(json.dumps(P.review_queue(), ensure_ascii=False, indent=1)))
    ck = sp.add_parser("check", help="tp's own repo checks on PR heads (settings repo.<name>.checks)")
    ck.add_argument("--pr", help="run one PR's head now, in the foreground (default: start what is due, detached)")
    ck.add_argument("--sha", help="with --pr: only if this is still the head")
    ck.add_argument("--repo", help="with --ref: run the repo's checks on a ref of its host checkout, no DB writes")
    ck.add_argument("--ref", help="e.g. origin/staging")
    ck.add_argument("--force", action="store_true", help="re-read GitHub CI checks immediately without waiting for backoff")
    ck.add_argument("--record", type=int, help=argparse.SUPPRESS)  # 설정 page trial run id (config.start_check_run)
    ck.set_defaults(fn=_log_errors(lambda a: G.record_check_run(a.record, a.repo, a.ref) if a.record else
                                   K.baseline(a.repo, a.ref) if a.repo else
                                   K.run_pr(a.pr, a.sha) if a.pr else
                                   (K.tick(force_ci=True) if a.force else K.tick())))
    rst = sp.add_parser("review-start", help="자동 리뷰의 PR별 지표 집계를 시작해요")
    rst.add_argument("--pr", required=True)
    rst.set_defaults(fn=lambda a: MU.start_review(db(), a.pr))
    rs = sp.add_parser("review-save")
    rs.add_argument("--pr", required=True)
    rs.add_argument("--sha", required=True)
    rs.add_argument("--verdict", required=True, choices=["approve", "changes", "blocked"])
    rs.add_argument("--summary", required=True)
    rs.add_argument("--file", required=True)
    rs.add_argument("--shot", action="append", default=[], help="PNG to embed in the PR comment (repeatable)")
    rs.add_argument("--findings", help="JSON file of structured review findings (overrides ```findings block in --file)")
    rs.add_argument("--no-post", action="store_true")
    rs.set_defaults(fn=lambda a: P.review_save(a.pr, a.sha, a.verdict, a.file, a.summary, post=not a.no_post,
                                               shots=a.shot, findings_file=a.findings,
                                               manual=not os.environ.get("TP_AGENT")))
    rf = sp.add_parser("review-findings", help="AI 리뷰 구조화 지적(review_findings) 조회 및 상태 갱신")
    rf.set_defaults(fn=cmd_review_findings)
    rf_ops = rf.add_subparsers(dest="op", required=True)
    x = rf_ops.add_parser("list", help="저장된 review_findings 목록 조회")
    x.add_argument("--repo")
    x.add_argument("--status", choices=list(review_findings.FINDING_STATUSES))
    x.add_argument("--category", choices=list(review_findings.FINDING_CATEGORIES))
    x.add_argument("--pr", help="PR URL 필터")
    x.add_argument("--dedup-pr", action="store_true", help="PR 단위 중복 제거 후 조회")
    x.add_argument("--limit", type=int)
    x.add_argument("--json", action="store_true")
    x = rf_ops.add_parser("summary", help="PR 단위 반복 실수 패턴 집계")
    x.add_argument("--repo")
    x.add_argument("--status", default="open", choices=[*review_findings.FINDING_STATUSES, "all"])
    x.add_argument("--min-occurrences", type=int, default=1)
    x.add_argument("--json", action="store_true")
    x = rf_ops.add_parser("update", help="review_findings 상태 변경 (open | encoded | wontfix)")
    x.add_argument("ids", nargs="+", type=int)
    x.add_argument("--status", required=True, choices=list(review_findings.FINDING_STATUSES))
    x.add_argument("--encoded-by", help="규칙화 PR URL / 커밋 / 체크 이름 등 근거 기록")
    x.add_argument("--json", action="store_true")
    ga = sp.add_parser("gardener", help="코드베이스 정원사(Gardener) 상태·분석 큐 조회, 실행 기록, 수동 /no-prose 감사")
    ga.set_defaults(fn=cmd_gardener)
    ga_ops = ga.add_subparsers(dest="op", required=True)
    x = ga_ops.add_parser("status", help="레포별 정원사 실행 가능 여부 조회")
    x.add_argument("--json", action="store_true")
    x = ga_ops.add_parser("queue", help="정원사 분석 대상 레포와 반복 실수 집계 조회")
    x.add_argument("--repo")
    x.add_argument("--all", action="store_true", help="조건 미충족 레포도 포함해 조회")
    x.add_argument("--json", action="store_true")
    x = ga_ops.add_parser("record", help="정원사 분석 실행 결과 기록 (발행 티켓·제안 없으면 무알림)")
    x.add_argument("--repo", required=True)
    x.add_argument("--ticket", action="append", help="발행된 티켓 키 (반복 가능; 생략 시 no-op)")
    x.add_argument("--proposal-id", action="append", type=int, help="등록된 제안 ID (반복 가능)")
    x.add_argument("--status", choices=["proposed", "created", "noop", "skipped", "failed"], help="실행 상태 명시")
    x.add_argument("--trigger", choices=list(GA.RUN_TRIGGERS), default="schedule", help="실행 트리거")
    x.add_argument("--run-id", type=int, help="실행 중인 gardener_runs ID")
    x.add_argument("--summary", default="", help="한 줄 요약")
    x.add_argument("--url", help="알림 이동 링크")
    x.add_argument("--note", default="", help="요약 메모")
    x.add_argument("--json", action="store_true")
    x = ga_ops.add_parser("propose", help="정원사 승인 대기 제안 등록 (mode: propose)")
    x.add_argument("--repo", required=True)
    x.add_argument("--title", required=True)
    x.add_argument("--body")
    x.add_argument("--body-file", type=Path)
    x.add_argument("--category", default="")
    x.add_argument("--path", default="")
    x.add_argument("--symbol", default="")
    x.add_argument("--pr-count", type=int, default=0)
    x.add_argument("--finding-id", action="append", type=int)
    x.add_argument("--evidence-json")
    x.add_argument("--run-id", type=int)
    x.add_argument("--json", action="store_true")
    x = ga_ops.add_parser("proposals", help="정원사 제안 목록 조회")
    x.add_argument("--repo")
    x.add_argument("--status", choices=[*GA.PROPOSAL_STATUSES, "all"])
    x.add_argument("--limit", type=int, default=50)
    x.add_argument("--json", action="store_true")
    x = ga_ops.add_parser("runs", help="정원사 실행 이력 조회")
    x.add_argument("--repo")
    x.add_argument("--status", choices=list(GA.RUN_STATUSES))
    x.add_argument("--limit", type=int, default=30)
    x.add_argument("--json", action="store_true")
    x = ga_ops.add_parser("approve", help="승인 대기 중인 정원사 제안 승인 및 티켓 발행")
    x.add_argument("id", type=int)
    x.add_argument("--json", action="store_true")
    x = ga_ops.add_parser("dismiss", help="승인 대기 중인 정원사 제안 기각")
    x.add_argument("id", type=int)
    x.add_argument("--reason", default="")
    x.add_argument("--wontfix", action="store_true", help="연결된 open review_findings도 wontfix로 함께 전환")
    x.add_argument("--json", action="store_true")
    x = ga_ops.add_parser("recurrence", help="완료된 정원사 티켓 기준 카테고리별 재발률 집계")
    x.add_argument("--repo")
    x.add_argument("--window-days", type=int, default=GA.DEFAULT_RECURRENCE_WINDOW_DAYS)
    x.add_argument("--json", action="store_true")
    x = ga_ops.add_parser("run", help="특정 레포 정원사 수동 실행")
    x.add_argument("--repo", required=True)
    x.add_argument("--force", action="store_true", help="열린 작업·대기 제안이 있어도 실행")
    x.add_argument("--json", action="store_true")
    x = ga_ops.add_parser("prose-audit", help="수동 /no-prose 산문 감사 티켓 발행")
    x.add_argument("--repo", required=True)
    x.add_argument("--force", action="store_true", help="prose_audit=false이거나 열린 티켓이 있어도 발행")
    x.add_argument("--json", action="store_true")
    dev = sp.add_parser("dev", help="start, inspect or stop a ticket worktree's dev server")
    dev.set_defaults(fn=cmd_dev)
    ops = dev.add_subparsers(dest="op", required=True)
    for op in ("start", "status", "stop"):
        sub = ops.add_parser(op)
        sub.add_argument("--worktree", type=Path, required=True, help="ticket worktree path")
        if op == "start":
            sub.add_argument("--port", type=int, help="preferred port (default: detect from the repo)")
    sc = sp.add_parser("screenshot", help="capture a URL into a PNG (using the repo's Playwright)")
    sc.add_argument("--url", required=True)
    sc.add_argument("--out", required=True)
    sc.add_argument("--wait-ms", type=int, default=3000)
    sc.add_argument("--device", help='Playwright device, e.g. "iPhone 12" (default: desktop)')
    sc.add_argument("--repo", default=".", help="worktree whose Playwright installation is used")
    sc.add_argument("--js", help="JS to run before capture, e.g. scroll")
    sc.set_defaults(fn=lambda a: review.screenshot(a.url, a.out, a.wait_ms, a.device, a.js, a.repo))

    ap_ = sp.add_parser("approve", help="request a staging merge for an AI-approved #03 PR (same as the dashboard button)")
    ap_.add_argument("ticket")
    ap_.add_argument("--cancel", action="store_true")
    ap_.add_argument("--override", metavar="REASON", help="approve although tp checks of the head did not pass")
    ap_.add_argument("--override-review", metavar="REASON",
                     help="approve although the AI review of the head said blocked/changes (that head only)")
    ap_.set_defaults(fn=lambda a: R.request_approval(a.ticket, cancel=a.cancel, override=a.override,
                                                      override_review=a.override_review))
    md = sp.add_parser("milestone-done", help="마일스톤 작업 완료 (same as the 마일스톤 page button): open its milestone PRs")
    md.add_argument("parent", help="Milestone parent gid (Asana gid, notion:<page id>, gh:<owner/repo>#<number>)")
    md.add_argument("--cancel", action="store_true")
    md.set_defaults(fn=lambda a: MS.mark_done(a.parent, cancel=a.cancel))
    co = sp.add_parser("check-override", help="ignore the tp checks of a ticket's open PR head (sends it to the AI review)")
    co.add_argument("ticket")
    co.add_argument("reason")
    co.set_defaults(fn=lambda a: R.override_checks(a.ticket, a.reason))
    sp.add_parser("approvals").set_defaults(fn=_log_errors(lambda a: R.process_approvals()))
    sp.add_parser("milestones", help="milestone auto-merges, branch sync, milestone PRs (milestone.py)").set_defaults(
        fn=_log_errors(lambda a: print(MS.tick())))
    dp = sp.add_parser("deploy", help="request a deploy (same as the 배포 page): staging | direct | promote | all | preview")
    dp.add_argument("mode", choices=list(D.MODES))
    dp.add_argument("--ticket")
    dp.add_argument("--repo")
    dp.add_argument("--pr", metavar="URL", help="PR to promote (defaults to the latest run's PR)")
    dp.set_defaults(fn=lambda a: print(D.request_deploy(a.mode, a.ticket, a.repo, pr_url=a.pr) or "approval requested"))
    dc = sp.add_parser("deploy-cancel")
    dc.add_argument("id", type=int)
    dc.set_defaults(fn=lambda a: D.cancel_deploy(a.id))
    sp.add_parser("deploys", help="advance dashboard deploys one step").set_defaults(fn=_log_errors(lambda a: D.deploy_tick()))
    rt = sp.add_parser("release-tick", help="advance today's release train one step")
    rt.add_argument("--force", action="store_true", help="start even if it is not a release weekday/time or on hold")
    rt.set_defaults(fn=_log_errors(lambda a: print(R.release_tick(force=a.force))))
    sp.add_parser("release-status").set_defaults(fn=lambda a: print(json.dumps({
        "next_release_at": R.next_release_at().isoformat(),
        "staged": R.staged_pr_urls(db()),
        "today": [dict(r) for r in db().execute("SELECT * FROM releases WHERE day=? ORDER BY id", (R._today(),))],
    }, ensure_ascii=False, indent=1)))

    aw = sp.add_parser("asana", help="Asana writes for chat / ticket agents (tp holds the token): comment | create | update | tag")
    asp = aw.add_subparsers(dest="op", required=True)
    x = asp.add_parser("comment", help="add a comment to a task")
    x.add_argument("ticket", help="ticket key or Asana task gid")
    x.add_argument("text")
    x.set_defaults(fn=cmd_asana, call=lambda a: AW.comment(a.ticket, a.text))
    x = asp.add_parser("create", help="create a task in a project (CLI only; agents use tp ticket create / tp milestone create)")
    x.add_argument("--project", required=True, help="project id (설정) or Asana project gid")
    x.add_argument("--title", required=True)
    x.add_argument("--notes")
    x.add_argument("--assignee", help="me or a user gid")
    x.add_argument("--tag", action="append", default=[], help="tag name (repeatable; created when missing)")
    x.add_argument("--parent", help="ticket key or Asana task gid: create it as that task's subtask")
    x.set_defaults(fn=cmd_asana, call=lambda a: AW.create(a.project, a.title, a.notes, a.assignee, a.tag, a.parent))
    x = asp.add_parser("update", help="change a task")
    x.add_argument("ticket", help="ticket key or Asana task gid")
    x.add_argument("--completed", choices=["true", "false"])
    x.add_argument("--assignee", help="me, a user gid, or none")
    x.add_argument("--title")
    x.add_argument("--notes")
    x.set_defaults(fn=cmd_asana, call=lambda a: AW.update(a.ticket, a.completed, a.assignee, a.title, a.notes))
    x = asp.add_parser("tag", help="add a tag by name (created in the workspace when missing)")
    x.add_argument("ticket", help="ticket key or Asana task gid")
    x.add_argument("name")
    x.set_defaults(fn=cmd_asana, call=lambda a: AW.tag(a.ticket, a.name))

    ls = sp.add_parser("list")
    ls.add_argument("--stage", nargs="*")
    ls.add_argument("--json", action="store_true")
    ls.set_defaults(fn=cmd_list)
    sh = sp.add_parser("show", help="show a ticket or milestone as JSON")
    sh.add_argument("ticket")
    sh.set_defaults(fn=cmd_show)
    up = sp.add_parser("update", help="move this checkout to the latest release tag, rebuild what changed, restart (update.py)")
    up.add_argument("--to", help="tag or sha (default: the latest v* release tag)")
    up.add_argument("--build", action="store_true", help="build web/ with npm instead of downloading the release's web-dist.tar.gz")
    up.set_defaults(fn=_not_docker(lambda a: sys.exit(U.main(a.to, a.build))))
    sp.add_parser("setup", help="install on this Mac (prechecks, web/dist, port, launchd) and open 시작하기; safe to rerun").set_defaults(
        fn=_not_docker(lambda a: sys.exit(S.setup())))
    rl = sp.add_parser("release-tag", help=argparse.SUPPRESS)  # release.yml (and deploy.yml): tag + GitHub Release
    rl.add_argument("--sha", required=True)
    rl.add_argument("--repo", required=True)
    rl.add_argument("--version", help="vX.Y.Z instead of the PR label bump (workflow_dispatch)")
    rl.add_argument("--print-version", action="store_true", help=argparse.SUPPRESS)
    rl.set_defaults(fn=lambda a: print(U.release_plan(a.sha, a.repo, a.version)[0]) if a.print_version
                    else U.release(a.sha, a.repo, version=a.version))
    sv = sp.add_parser("serve")
    sv.add_argument("--port", type=int)
    sv.set_defaults(fn=lambda a: __import__("ticket_pilot.server", fromlist=["serve"]).serve(a.port))
    rt_cmd = sp.add_parser("routine", help="사용자 정의 자동화(루틴) 조회·실행·활성화 관리")
    rt_cmd.set_defaults(fn=cmd_routine)
    rt_ops = rt_cmd.add_subparsers(dest="op", required=True)
    x = rt_ops.add_parser("list", help="등록된 루틴 목록 조회")
    x.add_argument("--json", action="store_true")
    x = rt_ops.add_parser("show", help="루틴 상세 조회 (JSON)")
    x.add_argument("id")
    x = rt_ops.add_parser("run", help="루틴 즉시 수동 실행")
    x.add_argument("id")
    x.add_argument("--json", action="store_true")
    x = rt_ops.add_parser("enable", help="루틴 활성화")
    x.add_argument("id")
    x = rt_ops.add_parser("disable", help="루틴 비활성화")
    x.add_argument("id")
    x = rt_ops.add_parser("runs", help="루틴 실행 이력 조회")
    x.add_argument("id", nargs="?")
    x.add_argument("--limit", type=int, default=20)
    x.add_argument("--json", action="store_true")
    sk = sp.add_parser("skills", help="번들 스킬을 에이전트 전역 스킬 경로에 동기화해요")
    sk.set_defaults(fn=cmd_skills)
    sk_ops = sk.add_subparsers(dest="op", required=True)
    x = sk_ops.add_parser("sync", help="번들 스킬 동기화 (사용자 수정 스킬은 보존)")
    x.add_argument("--check", action="store_true", help="실제 변경 없이 적용 예정 상태와 diff만 출력")
    x.add_argument("--json", action="store_true", help="JSON 형식으로 출력")
    sp.add_parser("run", help="dashboard + a tick every minute in one process (the Docker image's command)").set_defaults(
        fn=lambda a: tick.run())

    a = ap.parse_args(argv)
    a.fn(a)


if __name__ == "__main__":
    main()
