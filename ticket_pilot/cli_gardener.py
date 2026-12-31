"""CLI subcommands for review findings, codebase gardener proposals/runs, and custom routines."""
# pyright: reportUnknownMemberType=false, reportUnknownArgumentType=false, reportUnknownVariableType=false
# Dispatches argparse subcommands to legacy non-strict handlers.
from __future__ import annotations

import json
import sys
from argparse import Namespace
from pathlib import Path

from . import gardener as GA
from . import review_findings, routines, ticket_write
from .cli_common import Subparsers
from .storage.db import db


def cmd_routine(a: Namespace) -> None:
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


def cmd_review_findings(a: Namespace) -> None:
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


def cmd_gardener(a: Namespace) -> None:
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
                force=bool(a.force),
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
                    ref = f"#{t['proposal_id']}" if t["proposal_id"] is not None else "auto"
                    print(
                        f"  {ref} [{t['repo']}] {t['ticket_key'] or t['ticket_gid'] or '-'} "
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


def register(sp: Subparsers) -> None:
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
    x.add_argument("--force", action="store_true", help="열린 정원사 작업·기존 대기 제안이 있어도 제안 등록")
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
