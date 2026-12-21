"""Dashboard projects, configuration, onboarding and Notion HTTP handlers."""
import json
from contextlib import closing

from .. import agent_fallback, agent_instructions, chat, config, guide, lan, notion, notion_tickets, notifications, onboard, release, staging, themes
from ..config_runtime import project_map, settings
from ..config_schema import AGENTS
from ..storage.connection import close_db
from ..storage.db import db
from ..storage.records import event
from . import Forbidden


def get_config(req):
    return req._send(200, config.api_state())


def get_agent_models(req):
    refresh = req.query().get("refresh", [""])[0] == "1"
    return req._send(200, config.agent_models_state(refresh=refresh))


def get_repo_info(req):
    repo = (req.query().get("repo", [""])[0] or "").strip()
    if not repo:
        return req._send(400, {"error": "repo가 필요해요"})
    info = config.repo_info(repo)
    return req._send(404, {"error": "설정에 없는 레포예요"}) if info is None else req._send(200, info)


def get_config_history(req):
    q = req.query()
    scopes = [s for s in q.get("scope", []) if s]
    raw_limit = q.get("limit", [None])[0]
    limit = 5000
    if raw_limit is not None:
        try:
            limit = max(1, min(5000, int(raw_limit)))
        except ValueError:
            return req._send(400, {"error": "limit은 숫자여야 해요"})
    scope_arg = scopes if len(scopes) > 1 else (scopes[0] if scopes else None)
    return req._send(200, {"rows": config.history(scope=scope_arg, limit=limit)})


def _instruction_file(req, fn, *args):
    try:
        result = fn(*args)
    except agent_instructions.FileError as e:
        return req._send(e.status, {"error": str(e)})
    except OSError:
        return req._send(400, {"error": "지침 파일에 접근할 수 없어요. 경로와 권한을 확인해 주세요"})
    return req._send(200, result)


def get_instruction_file(req):
    query = req.query(keep_blank_values=True)
    repo, name = query.get("repo", [None])[0], query.get("file", [None])[0]
    if name is None:
        return _instruction_file(req, lambda: {"files": agent_instructions.files(repo)})
    return _instruction_file(req, agent_instructions.document, repo, name)


def post_instruction_file(req, body):
    if not isinstance(body, dict):
        return req._send(400, {"error": "지침 파일 요청을 확인해 주세요"})
    repo = body.get("repo")
    if ((repo is not None and not isinstance(repo, str)) or
            not all(isinstance(body.get(k), str) for k in ("file", "content", "revision"))):
        return req._send(400, {"error": "지침 파일 요청을 확인해 주세요"})
    return _instruction_file(req, agent_instructions.save, repo, body["file"], body["content"], body["revision"])


def get_themes(req):
    return req._send(200, themes.api())


def get_guide(req):
    return req._send(200, {"text": guide.text()})


def get_projects(req):
    summary = notifications.unread_summary()
    return req._send(200, {
        "projects": chat.projects(),
        "notifications_unread": summary["total"],
        "notifications_summary": summary,
        "notifications_push_min_priority": notifications.push_min_priority(),
    })


def get_github_repos(req):
    return req._send(200, onboard.github_repos(req.query().get("refresh", [""])[0] == "1"))


def get_asana_projects(req):
    return req._send(200, onboard.asana_projects(req.query().get("refresh", [""])[0] == "1"))


def get_clone(req):
    try:
        job = onboard.clone_status(int(req.query().get("id", ["0"])[0]))
    except ValueError:
        job = None
    return req._send(404, {"error": "not found"}) if job is None else req._send(200, job)


def get_check_log(req):
    q = req.query()
    try:
        body = config.trial_log(int(q.get("run", ["0"])[0]), q.get("name", [None])[0])
    except ValueError:
        body = None
    return req._send(404, {"error": "not found"}) if body is None else req._send(200, {"log": body})


def get_export(req):
    data = json.dumps(config.export(), ensure_ascii=False, indent=2).encode()
    return req._send(200, data, headers=[
        ("Content-Disposition", f'attachment; filename="ticket-pilot-config-{release._today()}.json"')])


def _change_config(req, fn, body, **kwargs):
    """Dry-run member changes first so any change to lan_share or cors_origins, including removal by import, is refused."""
    dry = bool(body.get("dry_run"))
    if not req.admin:
        for c in fn(actor=req.actor, dry_run=True, **kwargs):
            if c["scope"] != "global":
                continue
            top = c["key"].split(".")[0]
            if top == "lan_share":
                raise Forbidden("로컬망 공유 설정은 이 맥(127.0.0.1)에서만 바꿀 수 있어요")
            if top == "cors_origins":
                raise Forbidden("CORS 허용 Origin 설정은 이 컴퓨터(127.0.0.1) 또는 Docker 관리자만 바꿀 수 있어요")
    changes = fn(actor=req.actor, dry_run=dry, **kwargs)
    return req._send(200, {"ok": True, "changes": changes})


def post_config(req, body):
    if "updates" in body:  # several scopes as one change (프로젝트 추가)
        return _change_config(req, config.update_many, body, items=body["updates"], dashboard=True)
    return _change_config(req, config.update, body, scope=body["scope"], value=body.get("value"),
                          create=bool(body.get("create")), dashboard=True)


def post_agent_preview(req, body):
    return req._send(200, config.preview_agents(body))


def post_agent_fallback_clear(req, body):
    if body is not None and not isinstance(body, dict):
        return req._send(400, {"error": "요청 본문이 올바르지 않아요"})
    provider = (body or {}).get("provider")
    if provider is not None and (not isinstance(provider, str) or provider not in AGENTS):
        return req._send(400, {"error": f"provider는 {', '.join(AGENTS)} 중 하나여야 해요"})
    con = db()
    try:
        cleared = agent_fallback.clear_cooldown(con, provider=provider)
        if cleared:
            event(con, "agent_fallback_clear", f"쿨다운 해제: {', '.join(cleared)}",
                  data={"cleared": cleared, "actor": req.actor})
            con.commit()
        state = agent_fallback.status(con)
    finally:
        close_db(con)
    return req._send(200, {"ok": True, "cleared": cleared, "agent_fallback": state})


def post_import(req, body):
    return _change_config(req, config.import_doc, body, doc=config._read_doc(json.dumps(body.get("doc"))))


def post_check_run(req, body):
    return req._send(200, {"ok": True, "id": config.start_check_run(body["repo"])})


def post_check_path(req, body):
    return req._send(200, onboard.check_path(body.get("path"), body.get("github")))


def post_clone(req, body):
    return req._send(200, onboard.start_clone(body.get("github"), body.get("name")))


def post_create_repo(req, body):
    if not isinstance(body, dict):
        return req._send(400, {"error": "요청 본문이 올바르지 않아요"})
    unknown = sorted(set(body) - onboard.CREATE_REPO_OPTIONS)
    if unknown:
        return req._send(400, {"error": f"허용되지 않은 옵션이에요: {', '.join(unknown)}"})
    try:
        result = onboard.create_repo(
            body.get("name"),
            owner=body.get("owner"),
            description=body.get("description"),
            private=body["private"] if "private" in body else True,
            init_readme=body["init_readme"] if "init_readme" in body else False,
        )
    except onboard.OnboardError as e:
        return req._send(e.status, {"error": str(e)})
    return req._send(200, result)


def post_notion_connect(req, _body):
    origin = req.headers.get("Origin")
    if not lan.origin_ok(origin, req.headers.get("Host")):
        raise Forbidden("대시보드에서 연결을 시작하세요")
    url, state, proof = notion.start(req.actor, origin + notion.CALLBACK)
    attrs = "HttpOnly; SameSite=Strict; Path=/api/notion/finish" + ("; Secure" if origin.startswith("https:") else "")
    return req._send(200, {"url": url}, headers=[
        ("Set-Cookie", f"tp_notion_{state}={proof}; Max-Age={notion.TTL}; {attrs}")])


def post_notion_finish(req, body):
    with closing(db()) as con:
        state = body.get("state")
        result = notion.finish(con, req.actor, state, req._cookie(f"tp_notion_{state}"), body.get("code"))
    return req._send(200, result)


def post_notion_accounts(req, _body):
    with closing(db()) as con:
        result = {**notion.accounts(con), "admin": req.admin}
    return req._send(200, result)


def post_notion_preview(req, body):
    with closing(db()) as con:
        repos = body.get("repos")
        if not isinstance(repos, list) or not all(isinstance(r, str) for r in repos):
            raise notion.NotionError("프로젝트 레포 목록을 확인하세요")
        draft = {"id": body.get("project_id"), "name": "", "notion": body.get("notion"), "repos": repos}
        result = notion_tickets.preview(
            con,
            project_map()["projects"],
            draft,
            settings()["asana_tag"],
            compute_stage_fn=staging.compute_stage,
        )
    return req._send(200, result)


def post_notion_sources(req, body):
    with closing(db()) as con:
        result = notion.Client(con, body.get("connection_id")).sources()
    return req._send(200, result)


def post_notion_people(req, body):
    with closing(db()) as con:
        result = notion.Client(con, body.get("connection_id")).people()
    return req._send(200, result)


def post_notion_properties(req, body):
    with closing(db()) as con:
        result = notion.Client(con, body.get("connection_id")).properties(body.get("data_source_id"))
    return req._send(200, result)


def post_notion_rows(req, body):
    with closing(db()) as con:
        result = notion.Client(con, body.get("connection_id")).rows(body.get("data_source_id"))
    return req._send(200, result)
