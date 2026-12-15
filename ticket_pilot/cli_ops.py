"""CLI subcommands for runtime operations: tick, prechecks, wake, cleanup, diff, mode, setup, update, skills, dev, and server."""
# pyright: reportUnknownMemberType=false, reportUnknownArgumentType=false, reportUnknownVariableType=false, reportUnknownLambdaType=false
# Dispatches argparse subcommands to legacy non-strict handlers.
from __future__ import annotations

import argparse
import json
import sys
from argparse import Namespace
from pathlib import Path

from . import automation, doctor, precheck, review, server, tick, wake, worktree_dev
from . import cleanup as C
from . import diffs as F
from . import migrate as M
from . import mode as MO
from . import setup as S
from . import skills as SK
from . import update as U
from .cli_common import Subparsers, action, log_errors, not_docker
from .storage.db import db


@log_errors
def cmd_precheck_dispatch(a: Namespace) -> None:
    pending = precheck.dispatch()
    print(f"triage needed: {pending}")
    sys.exit(0 if pending else 1)


@log_errors
def cmd_precheck_review(a: Namespace) -> None:
    count = precheck.review()
    print(f"review queue: {count}")
    sys.exit(0 if count else 1)


@log_errors
def cmd_precheck_diff(a: Namespace) -> None:
    sys.exit(0 if precheck.diff() else 1)


@log_errors
def cmd_precheck_cleanup(a: Namespace) -> None:
    count = precheck.cleanup_worktrees()
    print(f"cleanup queue: {count}")
    sys.exit(0 if count else 1)


@log_errors
def cmd_precheck_gardener(a: Namespace) -> None:
    count = precheck.gardener()
    print(f"gardener queue: {count}")
    sys.exit(0 if count else 1)


def cmd_dev(a: Namespace) -> None:
    con = db()
    if a.op == "start":
        result = worktree_dev.start(con, a.worktree, a.port)
    elif a.op == "status":
        result = worktree_dev.status(con, a.worktree)
    else:
        worktree_dev.stop(con, a.worktree)
        result = {"status": "stopped"}
    print(json.dumps(result, ensure_ascii=False))


def cmd_skills(a: Namespace) -> None:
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


def cmd_doctor(a: Namespace) -> None:
    con = db()
    report = doctor.check_all(
        con,
        check_worktrees=not a.no_worktrees,
        check_prs=a.github,
    )
    if a.notify:
        doctor.notify_findings(con, report)
        con.commit()
    if a.json:
        print(json.dumps(report.to_dict(), ensure_ascii=False, indent=2))
    else:
        print(doctor.format_report(report))
    failed = (not report.ok) or (a.strict and bool(report.findings))
    sys.exit(1 if failed else 0)


def register(sp: Subparsers, ap: argparse.ArgumentParser | None = None) -> None:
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
    tk.set_defaults(fn=action(lambda a: tick.run_maintenance() if a.maintenance else tick.run_tick(
        only=a.only or (), force=a.force, wake_targets=a.wake or (),
        wake_only=bool(a.wake) and not a.only and not a.force)))

    def _wake_missing() -> None:
        if ap is not None:
            ap.error("at least one wake target is required")
        raise SystemExit("at least one wake target is required")

    wk = sp.add_parser("wake", help="signal an immediate automation wake (dispatch, review, diff, cleanup, release)")
    wk.add_argument("targets", nargs="*", choices=list(wake.TARGETS))
    wk.add_argument("--reason", default="cli")
    wk.add_argument("--no-spawn", action="store_true", help="record the signal without spawning a host trigger")
    wk.add_argument("--drain", action="store_true", help=argparse.SUPPRESS)
    wk.set_defaults(fn=action(lambda a: wake.drain(run_tick=tick.run_tick) if a.drain else (
        _wake_missing() if not a.targets else
        print(json.dumps(wake.request(a.targets, reason=a.reason, spawn=not a.no_spawn), ensure_ascii=False)))))

    cl = sp.add_parser("cleanup", help="remove ticket worktrees whose change is live in production")
    cl.add_argument("--dry-run", action="store_true", help="check only, remove nothing")
    cl.set_defaults(fn=log_errors(lambda a: C.cleanup_scan(dry_run=a.dry_run)))

    cq = sp.add_parser("cleanup-queue")
    cq.add_argument("--json", action="store_true")
    cq.set_defaults(fn=action(lambda a: print(json.dumps(C.cleanup_queue(), ensure_ascii=False, indent=1))))

    cv = sp.add_parser("cleanup-verdict", help="agent verdict: is this worktree's PR in production (for that deployed sha)?")
    cv.add_argument("--path", required=True)
    cv.add_argument("--prod-sha", required=True)
    cv.add_argument("--verdict", required=True, choices=["live", "not_live"])
    cv.add_argument("--note", required=True)
    cv.set_defaults(fn=action(lambda a: C.save_verdict(a.path, a.prod_sha, a.verdict, a.note)))

    sp.add_parser("diff-scan", help="compare production vs staging per repo (read-only)").set_defaults(fn=log_errors(lambda a: F.diff_scan()))
    dq = sp.add_parser("diff-queue")
    dq.add_argument("--json", action="store_true")
    dq.set_defaults(fn=action(lambda a: print(json.dumps(F.diff_queue(), ensure_ascii=False, indent=1))))

    dn = sp.add_parser("diff-note", help="save the AI summary for a repo's staging head")
    dn.add_argument("--repo", required=True)
    dn.add_argument("--head", required=True)
    dn.add_argument("--level", required=True, choices=["ok", "check", "hold"])
    dn.add_argument("--file", required=True)
    dn.set_defaults(fn=action(lambda a: F.save_note(a.repo, a.head, a.level, a.file)))

    mg = sp.add_parser("migrate", help="move this install (checkout, data, worktrees) under one folder; preview without --apply")
    mg.add_argument("--to", required=True, help="e.g. ~/tp-work: <to>/app, <to>/worktrees, <to>/repos")
    mg.add_argument("--apply", action="store_true", help="really move (default: only print the plan)")
    mg.set_defaults(fn=not_docker(lambda a: M.migrate(a.to, a.apply)))

    md = sp.add_parser("mode", help="Docker environment check, switch host <-> Docker (TP-165), or agents: the host agent settings into the container (TOOTHPASTE-141); preview without --apply")
    md.add_argument("what", nargs="?", default="check", choices=("check", "docker", "host", "agents"))
    md.add_argument("--apply", action="store_true", help="really switch (default: only print the plan)")
    md.add_argument("--admins", help="host -> Docker: TP_ADMINS, GitHub logins (default: the connected GitHub account)")
    md.set_defaults(fn=action(lambda a: MO.main(a.what, a.apply, a.admins)))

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
    sc.add_argument("--repo", default=".", help="worktree to search for Playwright (root, subdirs, then ticket-pilot fallback)")
    sc.add_argument("--js", help="JS to run before capture, e.g. scroll")
    sc.set_defaults(fn=action(lambda a: review.screenshot(a.url, a.out, a.wait_ms, a.device, a.js, a.repo)))

    up = sp.add_parser("update", help="move this checkout to the latest release tag, rebuild what changed, restart (update.py)")
    up.add_argument("--to", help="tag or sha (default: the latest v* release tag)")
    up.add_argument("--build", action="store_true", help="build web/ with npm instead of downloading the release's web-dist.tar.gz")
    up.set_defaults(fn=not_docker(lambda a: sys.exit(U.main(a.to, a.build))))

    sp.add_parser("setup", help="install on this Mac (prechecks, web/dist, port, launchd) and open 시작하기; safe to rerun").set_defaults(
        fn=not_docker(lambda a: sys.exit(S.setup())))

    rl = sp.add_parser("release-tag", help=argparse.SUPPRESS)  # release.yml (and deploy.yml): tag + GitHub Release
    rl.add_argument("--sha", required=True)
    rl.add_argument("--repo", required=True)
    rl.add_argument("--version", help="vX.Y.Z instead of the PR label bump (workflow_dispatch)")
    rl.add_argument("--print-version", action="store_true", help=argparse.SUPPRESS)
    rl.set_defaults(fn=action(lambda a: print(U.release_plan(a.sha, a.repo, a.version)[0]) if a.print_version
                    else U.release(a.sha, a.repo, version=a.version)))

    sv = sp.add_parser("serve")
    sv.add_argument("--port", type=int)
    sv.set_defaults(fn=action(lambda a: server.serve(a.port)))

    sk = sp.add_parser("skills", help="번들 스킬을 에이전트 전역 스킬 경로에 동기화해요")
    sk.set_defaults(fn=cmd_skills)
    sk_ops = sk.add_subparsers(dest="op", required=True)
    x = sk_ops.add_parser("sync", help="번들 스킬 동기화 (사용자 수정 스킬은 보존)")
    x.add_argument("--check", action="store_true", help="실제 변경 없이 적용 예정 상태와 diff만 출력")
    x.add_argument("--json", action="store_true", help="JSON 형식으로 출력")

    sp.add_parser("run", help="dashboard + a tick every minute in one process (the Docker image's command)").set_defaults(
        fn=action(lambda a: tick.run()))

    dr = sp.add_parser("doctor", help="런타임 DB·워크트리·PR 불변식을 점검해요")
    dr.add_argument("--json", action="store_true", help="JSON 형식으로 출력")
    dr.add_argument("--no-worktrees", action="store_true", help="git worktree 교차 검사를 건너뛰어요")
    dr.add_argument("--github", action="store_true", help="열린 PR 상태를 GitHub API와 대조해요")
    dr.add_argument("--notify", action="store_true", help="오류가 있으면 events와 수신함 알림을 기록해요")
    dr.add_argument("--strict", action="store_true", help="warning이 있어도 종료 코드 1을 반환해요")
    dr.set_defaults(fn=action(cmd_doctor))
