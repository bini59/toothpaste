"""Project-routed ticket and milestone creation. Sync and dispatch own the local milestone lifecycle."""
from __future__ import annotations

import argparse
import http.client
import json
import os
import re
import sqlite3
import subprocess
import sys
import threading
import urllib.parse

from . import asana_write, milestone_state as milestone, notion, notion_tickets, notion_write, wake
from . import config_runtime
from .domain import parse_notion_milestone_key
from .gardener.common import repo_config
from .integrations import asana
from .integrations import github
from .storage import db as storage_db
from .storage import records
from .ticket_sync import ISSUE_LABEL, field, issue_repos


class CreateError(Exception):
    def __init__(self, code, message, **details):
        super().__init__(message)
        self.result = {"code": code, "message": message, **details}

    def exit(self):
        print(json.dumps({"ok": False, **self.result}, ensure_ascii=False), file=sys.stderr)
        raise SystemExit(5 if self.result["code"] == "upstream_error" else 4)


class CreateParser(argparse.ArgumentParser):
    def error(self, message):
        CreateError("invalid_argument", message).exit()


def _resolve_gid(con, ref, source, *, for_milestone=False, error_code="parent_not_found", label="부모"):
    """Board keys (including ms: tickets) and native IDs both work before the next sync."""
    rows = con.execute("SELECT gid FROM tickets WHERE gid=? OR key=? COLLATE NOCASE", (ref, ref)).fetchall()
    if not rows and source == "notion":
        rows = con.execute("SELECT gid FROM notion_ticket_keys WHERE key=? COLLATE NOCASE", (ref,)).fetchall()
    matches = set()
    for gid, in rows or [(ref,)]:
        if for_milestone and milestone.is_ms(gid) and ":" in gid[3:]:
            gid, _ = milestone.parse(gid)
        if ((source == "asana" and gid.isdigit()) or (source == "github" and gid.startswith("gh:"))
                or (source == "notion" and gid.startswith("notion:"))):
            matches.add(gid)
    if not matches and source == "notion":
        if for_milestone and (ms := parse_notion_milestone_key(ref)):
            matches.add(f"notion:{ms[0]}")
        elif page_id := notion_write.parse_page_id(ref):
            matches.add(f"notion:{page_id}")
    if len(matches) > 1:
        raise CreateError(error_code, f"티켓 키가 여러 개 일치해요. {label} gid를 지정하세요: {ref}")
    return next(iter(matches), ref)


def _asana_result(task, project_gid):
    gid = task["gid"]
    return {"key": field(task, "ID") or f"AS-{gid}", "gid": gid,
            "url": task.get("permalink_url") or f"https://app.asana.com/0/{project_gid}/{gid}"}


def _asana_create(con, project, args, parent, deps, is_milestone, *, allow_gardener=False):
    st = config_runtime.settings()
    pg = project.get("asana_gid")
    if not pg or not st.get("asana_enabled", True):
        raise CreateError("source_unsupported", "프로젝트의 Asana 연결을 확인하세요")
    tags, assignee = list(args.tag or []), args.assignee
    if parent:
        parent = re.sub(r"^AS-", "", parent, flags=re.I)
        if not parent.isdigit():
            raise CreateError("parent_not_found", f"Asana 부모 티켓을 찾을 수 없어요: {parent}")
        try:
            task = asana.asana("GET", f"/tasks/{parent}", {"opt_fields": "tags.name"})["data"]
        except asana.AsanaError as e:
            if e.status == 404:
                raise CreateError("parent_not_found", str(e)) from e
            raise
        if args.milestone and not milestone.has_tag([t["name"] for t in task["tags"]]):
            raise CreateError("parent_not_found", f"Asana 태스크 {parent}에 마일스톤 태그가 없어요")
    dep_gids = []
    for dep in deps:
        dep = re.sub(r"^AS-", "", dep, flags=re.I)
        if not dep.isdigit():
            raise CreateError("dep_not_found", f"Asana 선행 티켓을 찾을 수 없어요: {dep}")
        try:
            asana.asana("GET", f"/tasks/{dep}", {"opt_fields": "gid"})
        except asana.AsanaError as e:
            if e.status == 404:
                raise CreateError("dep_not_found", str(e)) from e
            raise
        if dep not in dep_gids:
            dep_gids.append(dep)
    if is_milestone:
        tags = [st["milestone_tag"]]
    elif args.milestone:
        tags.append(st["asana_tag"])
        assignee = assignee or "me"
    if tags and not st.get("asana_workspace_gid"):
        raise CreateError("invalid_argument", asana.NO_WORKSPACE)
    try:
        task = asana_write.create(pg, args.title, args.body, assignee, tags, parent, log=None, allow_gardener=allow_gardener)
    except asana_write.CreateRecordError as e:
        raise CreateError("upstream_error", str(e), created=_asana_result(e.task, pg)) from e
    result = _asana_result(task, pg)
    key, gid, url = result["key"], result["gid"], result["url"]
    # A custom Asana key cannot be decoded. Keep it resolvable for a second create before sync.
    if key != f"AS-{gid}":
        ts = records.now()
        try:
            with con:
                con.execute("""INSERT INTO tickets(gid,key,name,url,project_gid,assigned,first_seen,last_seen)
                               VALUES(?,?,?,?,?,0,?,?) ON CONFLICT(gid) DO NOTHING""", (gid, key, args.title, url, pg, ts, ts))
        except sqlite3.Error as e:
            raise CreateError("upstream_error", "Asana 태스크는 생성됐어요. 로컬 DB에 티켓 키를 저장할 수 없어요",
                              created=result) from e
    if dep_gids:
        try:
            asana.asana("POST", f"/tasks/{gid}/addDependencies", body={"dependencies": dep_gids})
        except (asana.AsanaError, OSError, http.client.HTTPException, ValueError) as e:
            raise CreateError("upstream_error", f"Asana 태스크는 생성됐어요. 선행 작업을 연결할 수 없어요: {e}",
                              created=result) from e
    return result


def _notion_create(project, args, parent, deps, is_milestone, *, with_subtasks, allow_gardener=False):
    cfg = project.get("notion") or {}
    if not cfg.get("data_source_id") or not cfg.get("connection_id"):
        raise CreateError("source_unsupported", "프로젝트에 Notion 작업 DB를 연결하세요")
    if args.parent and not cfg.get("parent_property"):
        raise CreateError("invalid_argument", "프로젝트 설정에서 상위 항목 관계 열을 먼저 골라 주세요")
    if deps and not cfg.get("blocked_by_property"):
        raise CreateError("invalid_argument", "프로젝트 설정에서 선행 작업 관계 열을 먼저 골라 주세요")
    assignee = args.assignee
    if args.milestone:
        if not assignee and cfg.get("people_property") and cfg.get("assignee", "me") != "all":
            assignee = cfg.get("assignee", "me")
    values = argparse.Namespace(op="create", project=project["id"], title=args.title, body=args.body, assignee=assignee,
                                tag=args.tag, status=None, due=None, parent=parent if args.parent else None,
                                depends_on=deps or None)
    return notion_write.run(values, milestone=parent if args.milestone else None, milestone_parent=is_milestone,
                            with_subtasks=with_subtasks, allow_gardener=allow_gardener)


def _github_issue_ref(ref, *, error_code, label):
    if match := re.fullmatch(r"gh:([\w.-]+/[\w.-]+)#([1-9]\d*)", ref):
        return match.groups()
    prefix, _, number = ref.upper().rpartition("-")
    repos = config_runtime.project_map()["repos"]
    targets = {repos[r]["github"] for r, (p, _) in issue_repos().items()
               if p.upper() == prefix and repos.get(r, {}).get("github")}
    if len(targets) != 1 or not re.fullmatch(r"[1-9]\d*", number):
        raise CreateError(error_code, f"GitHub {label} 이슈를 특정할 수 없어요. 이슈 gid를 지정하세요: {ref}")
    repo, = targets
    return repo, number


def _github_issue(ref, *, error_code, label, check_owner=None, for_milestone=False):
    issue_repo, number = _github_issue_ref(ref, error_code=error_code, label=label)
    if check_owner and issue_repo.split("/")[0].lower() != check_owner.split("/")[0].lower():
        raise CreateError("invalid_argument", "GitHub 하위 이슈는 부모와 같은 소유자의 레포에 만들어야 해요")
    try:
        issue = github.gh_api("GET", f"repos/{issue_repo}/issues/{number}")
    except RuntimeError as e:
        if "(HTTP 404)" in str(e):
            raise CreateError(error_code, f"GitHub {label} 이슈를 찾을 수 없어요: {ref}") from e
        raise
    if "pull_request" in issue or (for_milestone and not milestone.has_tag([lb["name"] for lb in issue["labels"]])):
        raise CreateError(error_code, f"요청한 GitHub {label} 이슈를 찾을 수 없어요: {ref}")
    return issue["id"]


def _github_create(con, project, args, parent, deps, is_milestone, actor):
    repo = getattr(args, "repo", None) or config_runtime.default_repo(project)
    gh = config_runtime.project_map()["repos"].get(repo, {}).get("github")
    if not gh:
        raise CreateError("source_unsupported", "프로젝트의 대상 레포에 GitHub 저장소를 설정하세요")
    prefix = issue_repos()[repo][0]
    tags = [config_runtime.settings()["milestone_tag"]] if is_milestone else [ISSUE_LABEL, *(args.tag or [])]
    body = {"title": args.title, "body": args.body or "", "labels": list(dict.fromkeys(tags))}
    if parent:
        body["parent_issue_id"] = _github_issue(parent, error_code="parent_not_found", label="부모",
                                                check_owner=gh, for_milestone=args.milestone)
    dep_ids = list(dict.fromkeys(_github_issue(dep, error_code="dep_not_found", label="선행") for dep in deps))
    if args.assignee:
        body["assignees"] = [github.gh_api("GET", "user")["login"]]
    issue = github.gh_api("POST", f"repos/{gh}/issues", body)
    number = issue["number"]
    result = {"key": f"{prefix}-{number}", "gid": f"gh:{gh}#{number}", "url": issue["html_url"]}
    try:
        with con:
            records.event(con, "ticket_write", f"{actor} · {project['id']} · {result['key']} · create", result["gid"])
    except sqlite3.Error as e:
        raise CreateError("upstream_error", "이슈는 생성됐어요. 로컬 DB에 이벤트를 기록할 수 없어요", created=result) from e
    for dep_id in dep_ids:
        try:
            github.gh_api("POST", f"repos/{gh}/issues/{number}/dependencies/blocked_by", {"issue_id": dep_id})
        except (RuntimeError, OSError, subprocess.SubprocessError, ValueError) as e:
            raise CreateError("upstream_error", f"이슈는 생성됐어요. 선행 작업을 연결할 수 없어요: {e}", created=result) from e
    # GitHub can silently drop labels or assignees when the caller has insufficient repository permissions.
    if (not {t.lower() for t in tags} <= {lb["name"].lower() for lb in issue["labels"]}
            or not set(body.get("assignees", [])) <= {u["login"] for u in issue.get("assignees", [])}):
        raise CreateError("upstream_error", "이슈는 생성됐어요. GitHub에서 라벨과 담당자 권한을 확인하세요", created=result)
    return result


def _check_gardener_auto_ticket_mode(project: dict, target_repo: str | None, title: str) -> None:
    """Enforce per-repo `garden.mode == 'auto_ticket'` when `auto-gardener` calls `tp ticket create`."""
    repos_map = (config_runtime.project_map().get("repos") or {})
    linked = [r.get("repo") for r in (project.get("repos") or []) if r.get("repo")]
    resolved = target_repo
    if not resolved:
        low_title = (title or "").lower()
        for name in linked:
            if f"[{name.lower()}]" in low_title:
                resolved = name
                break
    if not resolved:
        resolved = config_runtime.default_repo(project)

    if resolved:
        mode = repo_config(repos_map.get(resolved))["mode"]
        if mode != "auto_ticket":
            raise CreateError(
                "write_disabled",
                f"레포 '{resolved}'의 정원사 모드가 '{mode}'여서 자동 티켓을 생성할 수 없어요. tp gardener propose를 사용하세요",
            )
    elif linked:
        if not any(repo_config(repos_map.get(name))["mode"] == "auto_ticket" for name in linked):
            raise CreateError(
                "write_disabled",
                "정원사 모드가 'auto_ticket'인 레포가 없어 자동 티켓을 생성할 수 없어요. tp gardener propose를 사용하세요",
            )
    else:
        raise CreateError(
            "write_disabled",
            "프로젝트에 연결된 레포가 없어 자동 티켓을 생성할 수 없어요. tp gardener propose를 사용하세요",
        )


def create(project, args, *, is_milestone=False):
    try:
        allow_gardener = not is_milestone
        actor = asana_write.write_actor(agents_only=False, allow_gardener=allow_gardener)
        with_subtasks = is_milestone and bool(args.subtask)
        if is_milestone or args.milestone is not None:
            supported, reason = milestone.supported(project, for_subtasks=with_subtasks or args.milestone is not None)
            if not supported:
                raise CreateError("milestone_unsupported", reason)
        ref = args.parent if args.parent is not None else args.milestone
        deps_raw = list(args.depends_on or [])
        if (not args.title.strip() or any(not t.strip() for t in args.tag or [])
                or any(not d.strip() for d in deps_raw)
                or (ref is not None and not ref.strip())):
            raise CreateError("invalid_argument", "제목, 태그, 부모와 선행 작업 값은 비워 둘 수 없어요")
        target_repo = getattr(args, "repo", None)
        if target_repo is not None:
            if not target_repo.strip() or not any(r.get("repo") == target_repo for r in project.get("repos") or []):
                raise CreateError("invalid_argument", f"프로젝트 '{project['id']}'에 연결되지 않은 레포예요: {target_repo}")
        if not is_milestone and os.environ.get("TP_AGENT") == "auto-gardener":
            _check_gardener_auto_ticket_mode(project, target_repo, args.title)
        source = project["source"]
        if source not in ("asana", "notion", "github"):
            raise CreateError("source_unsupported", "이 프로젝트에 티켓 출처를 설정하세요")
        con = storage_db.db()
        try:
            parent = _resolve_gid(con, ref, source, for_milestone=bool(args.milestone)) if ref else None
            deps = list(dict.fromkeys(_resolve_gid(con, d.strip(), source, error_code="dep_not_found", label="선행 작업")
                                      for d in deps_raw))
            if source == "asana":
                return _asana_create(con, project, args, parent, deps, is_milestone, allow_gardener=allow_gardener)
            if source == "notion":
                return _notion_create(project, args, parent, deps, is_milestone, with_subtasks=with_subtasks,
                                      allow_gardener=allow_gardener)
            return _github_create(con, project, args, parent, deps, is_milestone, actor)
        finally:
            if threading.current_thread() is not threading.main_thread():
                con.close()
    except notion_write.DepNotFound as e:
        raise CreateError("dep_not_found", str(e)) from e
    except notion.PageNotFound as e:
        raise CreateError("parent_not_found", str(e)) from e
    except notion_write.MilestoneUnsupported as e:
        raise CreateError("milestone_unsupported", str(e)) from e
    except notion_write.CreateRecordError as e:
        raise CreateError("upstream_error", str(e), created=e.created) from e
    except notion_write.InvalidFields as e:
        raise CreateError("invalid_argument", str(e)) from e
    except asana_write.WriteDisabled as e:
        raise CreateError("write_disabled", str(e)) from e
    except SystemExit as e:
        raise CreateError("invalid_argument", str(e)) from e
    except (OSError, RuntimeError, http.client.HTTPException, subprocess.SubprocessError, sqlite3.Error, KeyError, TypeError, ValueError) as e:
        raise CreateError("upstream_error", str(e)) from e


def run(args):
    project = next((p for p in config_runtime.project_map()["projects"] if p["id"] == args.project), None)
    if not project:
        raise CreateError("project_not_found", f"프로젝트를 찾을 수 없어요: {args.project}")
    is_milestone = args.cmd == "milestone"
    result = {"source": project["source"], **create(project, args, is_milestone=is_milestone)}
    try:
        if is_milestone:
            result["subtasks"] = []
            failed, warnings = [], []
            for title in args.subtask or []:
                child = argparse.Namespace(**{**vars(args), "title": title, "body": None, "assignee": None, "milestone": result["gid"]})
                try:
                    created = create(project, child)
                except CreateError as e:
                    detail = {"title": title, **e.result}
                    created = e.result.get("created")
                    if created is None:
                        failed.append(detail)
                        continue
                    warnings.append(detail)
                result["subtasks"].append({"key": created["key"], "url": created["url"]})
            if failed or warnings:
                code = "upstream_error" if warnings or any(e["code"] == "upstream_error" for e in failed) else failed[0]["code"]
                if warnings:
                    result["warnings"] = warnings
                message = f"하위 티켓 {len(failed)}개 생성 실패, 생성 후 오류 {len(warnings)}개"
                raise CreateError(code, message, **result, failed=failed)
    finally:
        wake.notify(("dispatch",), reason=f"ticket-write:{args.cmd}")
    return {"ok": True, **result}


def _asana_list_milestones(project, query):
    st = config_runtime.settings()
    pg = project.get("asana_gid")
    if not pg or not st.get("asana_enabled", True):
        raise CreateError("source_unsupported", "프로젝트의 Asana 연결을 확인하세요")
    tasks = asana.asana_all(f"/projects/{pg}/tasks", {
        "completed_since": "now",
        "opt_fields": "name,completed,permalink_url,tags.name,custom_fields.name,custom_fields.display_value",
    })
    items = []
    needle = (query or "").casefold()
    for task in tasks:
        if task.get("completed") or not milestone.has_tag([t["name"] for t in task.get("tags") or []]):
            continue
        title = task.get("name") or "제목 없음"
        if needle and needle not in title.casefold():
            continue
        items.append({**_asana_result(task, pg), "title": title})
    return items


def _notion_list_milestones(con, project, query):
    cfg = project.get("notion") or {}
    if not (cfg.get("connection_id") and cfg.get("data_source_id") and cfg.get("milestone_data_source_id")):
        raise CreateError("milestone_unsupported", "프로젝트에 Notion 마일스톤 DB와 관계 열을 설정하세요")
    if cfg["milestone_data_source_id"] == cfg["data_source_id"] and not all(
            cfg.get(k) for k in notion_tickets.MILESTONE_KIND_FIELDS):
        raise CreateError("milestone_unsupported", "같은 Notion DB에서 사용할 마일스톤 판별 열과 태그를 설정하세요")
    return notion_write.list_milestones(con, cfg, query=query)


def _github_list_milestones(project, query):
    mapped = config_runtime.project_map()["repos"]
    repos_by_prefix = issue_repos()
    targets = []
    seen_gh = set()
    for entry in project.get("repos") or []:
        repo = entry["repo"]
        gh = mapped.get(repo, {}).get("github")
        if gh and gh not in seen_gh:
            seen_gh.add(gh)
            prefix = repos_by_prefix[repo][0] if repo in repos_by_prefix else repo.upper()
            targets.append((prefix, gh))
    if not targets:
        raise CreateError("source_unsupported", "프로젝트의 기본 레포에 GitHub 저장소를 설정하세요")
    label = urllib.parse.quote(config_runtime.settings().get("milestone_tag") or "tp-milestone", safe="")
    needle = (query or "").casefold()
    items = []
    for prefix, gh in targets:
        page = 1
        while True:
            batch = github.gh_api("GET", f"repos/{gh}/issues?state=open&labels={label}&per_page=100&page={page}")
            if not isinstance(batch, list):
                break
            for issue in batch:
                if "pull_request" in issue:
                    continue
                title = issue.get("title") or "제목 없음"
                if needle and needle not in title.casefold():
                    continue
                number = issue["number"]
                items.append({"key": f"{prefix}-{number}", "gid": f"gh:{gh}#{number}",
                              "title": title, "url": issue["html_url"]})
            if len(batch) < 100:
                break
            page += 1
    return items


def list_milestones(project, query=None):
    try:
        source = project["source"]
        if source not in ("asana", "notion", "github"):
            raise CreateError("source_unsupported", "이 프로젝트에 티켓 출처를 설정하세요")
        if source == "asana":
            return _asana_list_milestones(project, query)
        if source == "notion":
            return _notion_list_milestones(storage_db.db(), project, query)
        return _github_list_milestones(project, query)
    except CreateError:
        raise
    except (OSError, RuntimeError, http.client.HTTPException, subprocess.SubprocessError, sqlite3.Error, KeyError, TypeError, ValueError) as e:
        raise CreateError("upstream_error", str(e)) from e


def run_list(args):
    project = next((p for p in config_runtime.project_map()["projects"] if p["id"] == args.project), None)
    if not project:
        raise CreateError("project_not_found", f"프로젝트를 찾을 수 없어요: {args.project}")
    if args.query is not None and args.query_opt is not None:
        raise CreateError("invalid_argument", "검색어는 위치 인자 또는 --query 중 하나만 지정하세요")
    raw_query = args.query_opt if args.query_opt is not None else args.query
    query = raw_query.strip() if raw_query is not None else None
    if raw_query is not None and not query:
        raise CreateError("invalid_argument", "검색어는 비워 둘 수 없어요")
    items = list_milestones(project, query=query)
    return {"ok": True, "source": project["source"], "project": project["id"], "milestones": items}


def list_command(args):
    try:
        result = run_list(args)
    except CreateError as e:
        e.exit()
    if args.json:
        print(json.dumps(result, ensure_ascii=False))
        return
    for item in result["milestones"]:
        print(f"{item['key']}  {item['gid']}  {item['title']}  {item['url']}")
    print(f"({len(result['milestones'])})")


def command(args):
    try:
        print(json.dumps(run(args), ensure_ascii=False))
    except CreateError as e:
        e.exit()


def register(parsers):
    for name in ("ticket", "milestone"):
        group = parsers.add_parser(name, help="프로젝트 설정에 따라 티켓 또는 마일스톤 생성·조회")
        sub = group.add_subparsers(dest="op", required=True)
        p = sub.add_parser("create")
        p.set_defaults(fn=command, parent=None, milestone=None, tag=None, depends_on=None, repo=None)
        p.add_argument("--project", required=True, help="프로젝트 설정의 ID")
        p.add_argument("--title", required=True)
        p.add_argument("--body")
        p.add_argument("--assignee", choices=["me"])
        if name == "milestone":
            p.add_argument("--subtask", action="append", help="생성할 하위 티켓 제목 (반복 가능)")
            ls = sub.add_parser("list", help="프로젝트의 기존 마일스톤 목록 조회")
            ls.set_defaults(fn=list_command)
            ls.add_argument("--project", required=True, help="프로젝트 설정의 ID")
            ls.add_argument("query", nargs="?", help="제목 검색어 (선택)")
            ls.add_argument("--query", "-q", dest="query_opt", help="제목 검색어 (선택)")
            ls.add_argument("--json", action="store_true", help="JSON 형식으로 출력")
        else:
            p.add_argument("--repo", help="GitHub 출처 프로젝트에서 이슈를 생성할 레포 (기본: 기본 레포)")
            p.add_argument("--tag", action="append")
            p.add_argument("--depends-on", action="append", help="선행 작업 티켓 키 또는 gid (반복 가능)")
            parent = p.add_mutually_exclusive_group()
            parent.add_argument("--parent", help="부모 티켓 키, gid, Notion URL 또는 제목")
            parent.add_argument("--milestone", help="마일스톤 키, gid, Notion URL 또는 제목")
