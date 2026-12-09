"""CLI subcommands for configuration, documentation guide, metrics markers, and Notion app credentials."""
# pyright: reportUnknownMemberType=false, reportUnknownArgumentType=false, reportUnknownVariableType=false
# Dispatches argparse subcommands to legacy non-strict handlers.
from __future__ import annotations

import getpass
import json
import sys
from argparse import Namespace

from . import config as G
from . import guide as GD
from . import metrics as MET
from . import notion
from . import pipeline as P
from .cli_common import Subparsers, action, print_changes
from .storage.db import db, load_map


def cmd_config(a: Namespace) -> None:
    """tp config get|set|export|import|history (settings live in data/tp.db since TP-49)."""
    try:
        if a.op == "get":
            print(json.dumps(G.get(a.path or ""), ensure_ascii=False, indent=2))
        elif a.op == "set":
            try:
                val = json.loads(a.value)
            except json.JSONDecodeError:
                raise SystemExit(f"값은 JSON이어야 해요 (문자열은 따옴표까지: '\"staging\"'): {a.value}") from None
            print_changes(G.set_path(a.path, val, actor="cli", dry_run=a.dry_run))
        elif a.op == "export":
            doc = G.export(a.file)
            if not a.file:
                print(json.dumps(doc, ensure_ascii=False, indent=2))
        elif a.op == "import":
            print_changes(G.import_file(a.file))
        elif a.op == "history":
            for h in reversed(G.history(a.scope, limit=a.limit)):
                print(f"{h['ts']} {h['actor']:<9} {h['scope']:<20} {h['key']}: "
                      f"{json.dumps(h['old'], ensure_ascii=False)} -> {json.dumps(h['new'], ensure_ascii=False)}")
        elif a.op == "canary":
            con = db()
            if a.canary_op == "plan":
                patch = _parse_json_obj(a.patch, "--patch")
                res = G.plan_canary_rollout(con, a.name, patch=patch, canary_repos=a.repos)
            elif a.canary_op == "start":
                patch = _parse_json_obj(a.patch, "--patch")
                res = G.start_canary_rollout(con, a.name, patch=patch, canary_repos=a.repos, actor="cli", dry_run=a.dry_run)
            elif a.canary_op == "status":
                res = G.canary_status(con, a.name)
            elif a.canary_op == "promote":
                res = G.promote_canary_rollout(
                    con, a.name, target_repos=a.repos or None, actor="cli",
                    dry_run=a.dry_run, require_checks_pass=not a.force,
                )
            else:
                res = G.rollback_canary_rollout(con, a.name, actor="cli", dry_run=a.dry_run)
            print(json.dumps(res, ensure_ascii=False, indent=2))
    except G.ConfigError as e:
        print("저장하지 않았어요:", file=sys.stderr)
        for x in e.errors:
            print(f"  - {x}", file=sys.stderr)
        sys.exit(1)


def _parse_json_obj(raw: str, flag: str) -> dict[str, object]:
    try:
        val = json.loads(raw)
    except json.JSONDecodeError:
        raise SystemExit(f"{flag} 값은 JSON 객체여야 해요: {raw}") from None
    if not isinstance(val, dict):
        raise SystemExit(f"{flag} 값은 JSON 객체여야 해요")
    return val


def cmd_notion_app(a: Namespace) -> None:
    """Provision the installation's OAuth app without passing the secret in argv."""
    secret = getpass.getpass("Notion 클라이언트 시크릿: ") if sys.stdin.isatty() else sys.stdin.readline()
    try:
        notion.save_app(a.client_id, secret.rstrip("\r\n"))
    except notion.NotionError as e:
        raise SystemExit(str(e)) from None
    print("Notion OAuth 앱을 저장했어요. 전역 설정 → Notion에서 로그인하세요.")


def register(sp: Subparsers) -> None:
    gd = sp.add_parser("guide", help="사용 설명서 docs/guide.md: 주제 목록, 또는 한 주제 (milestone, deploy, ...)")
    gd.add_argument("topic", nargs="?")
    gd.set_defaults(fn=action(lambda a: sys.exit(GD.main(a.topic))))

    mk = sp.add_parser("mark", help="지표에 비교 시점을 기록해요")
    mk.add_argument("label")
    mk.set_defaults(fn=action(lambda a: print(json.dumps(MET.create_marker(db(), a.label), ensure_ascii=False))))

    na = sp.add_parser("notion-app", help="서버 비밀 저장소에 Notion OAuth 앱 등록 (시크릿은 숨김 입력 또는 표준 입력)")
    na.add_argument("--client-id", required=True, help="Notion OAuth 클라이언트 ID")
    na.set_defaults(fn=cmd_notion_app)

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
    cn = cs.add_parser("canary", help="repo-scoped canary config rollout (plan | start | status | promote | rollback)")
    cns = cn.add_subparsers(dest="canary_op", required=True)
    p_plan = cns.add_parser("plan", help="preview a repo-scoped canary patch (dry-run)")
    p_plan.add_argument("--name", required=True)
    p_plan.add_argument("--repos", nargs="+", required=True)
    p_plan.add_argument("--patch", required=True)
    p_start = cns.add_parser("start", help="apply a config patch to canary repos only")
    p_start.add_argument("--name", required=True)
    p_start.add_argument("--repos", nargs="+", required=True)
    p_start.add_argument("--patch", required=True)
    p_start.add_argument("--dry-run", action="store_true")
    p_status = cns.add_parser("status", help="show canary rollout status and health gate")
    p_status.add_argument("name", nargs="?")
    p_prom = cns.add_parser("promote", help="promote a canary patch to remaining (or --repos) repos")
    p_prom.add_argument("name")
    p_prom.add_argument("--repos", nargs="*")
    p_prom.add_argument("--dry-run", action="store_true")
    p_prom.add_argument("--force", action="store_true", help="skip canary check health gate")
    p_rb = cns.add_parser("rollback", help="restore previous settings for all repos in a canary rollout")
    p_rb.add_argument("name")
    p_rb.add_argument("--dry-run", action="store_true")
    cf.set_defaults(fn=cmd_config)

    sp.add_parser("map-load").set_defaults(fn=action(lambda a: (lambda c: (load_map(c), P.restage(c), c.commit()))(db())))
