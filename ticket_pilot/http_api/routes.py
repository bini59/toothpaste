"""Method, path and access policy for every dashboard API endpoint."""
from collections.abc import Callable
from dataclasses import dataclass
from enum import Enum, auto
from functools import partial
from urllib.parse import urlsplit

from . import agent_mcp, chat, connections, gardener, global_chat, model_eval, operations, push, routines, settings, skills, stream, tickets


class Query(Enum):
    EXACT = auto()
    OPTIONAL = auto()
    REQUIRED = auto()


@dataclass(frozen=True)
class Route:
    handler: Callable
    query: Query = Query.EXACT
    public: bool = False
    admin_error: str | None = None
    docker_admin_error: str | None = None
    docker_probe: bool = False


AGENT_LOGIN_403 = "에이전트 로그인은 이 컴퓨터(127.0.0.1)에서만 할 수 있어요 (Docker 모드: TP_ADMINS의 사람만)"
AGENT_INSTRUCTIONS_403 = "지침 파일은 이 컴퓨터(127.0.0.1) 또는 Docker 관리자만 읽고 편집할 수 있어요"
AGENT_MCP_403 = "MCP 설정은 이 컴퓨터(127.0.0.1) 또는 Docker 관리자만 관리할 수 있어요."
LAN_ADMIN_403 = "로컬망 공유 설정과 강제 로그아웃은 이 맥(127.0.0.1)에서만 할 수 있어요"
MODE_ADMIN_403 = "실행 방식은 이 컴퓨터(127.0.0.1)에서만 바꿀 수 있어요 (Docker 모드: TP_ADMINS의 사람만)"
NOTION_ADMIN_403 = "Notion 계정 연결은 이 컴퓨터 또는 Docker 관리자만 할 수 있어요"
SKILLS_ADMIN_403 = "스킬 관리는 이 컴퓨터(127.0.0.1) 또는 Docker 관리자만 할 수 있어요"

# By default, an API request needs a session (or a host-mode loopback peer).
# Public paths still pass the network and Origin checks. The Docker probe runs before those checks.
ROUTES = {
    "GET": {
        "/api/meta": Route(connections.get_meta, public=True),
        "/api/push/vapid-key": Route(push.get_vapid_key, Query.OPTIONAL),
        "/api/lan/me": Route(connections.get_me, public=True),
        "/api/lan/status": Route(connections.get_lan_status),
        "/api/lan/tunnel": Route(connections.get_tunnel, docker_admin_error="TP_ADMINS의 사람만 볼 수 있어요"),
        "/api/github/status": Route(connections.get_github_status),
        "/api/asana/status": Route(connections.get_asana_status),
        "/api/agents/accounts": Route(connections.get_accounts, Query.OPTIONAL),  # account names are redacted for members
        "/api/agents/mcp": Route(agent_mcp.get_servers, Query.REQUIRED, admin_error=AGENT_MCP_403),
        "/api/agents/usage": Route(connections.get_agent_usage, Query.OPTIONAL),
        "/api/agents/skills": Route(skills.get_skills, Query.OPTIONAL, admin_error=SKILLS_ADMIN_403),
        "/api/agents/codex/login": Route(connections.get_codex_login, admin_error=AGENT_LOGIN_403),
        "/api/config": Route(settings.get_config),
        "/api/config/agent-models": Route(settings.get_agent_models, Query.OPTIONAL),
        "/api/config/repo-info": Route(settings.get_repo_info, Query.REQUIRED),
        "/api/config/history": Route(settings.get_config_history, Query.OPTIONAL),
        "/api/config/agent-instruction-file": Route(settings.get_instruction_file, Query.OPTIONAL,
                                                      admin_error=AGENT_INSTRUCTIONS_403),
        "/api/config/check-log": Route(settings.get_check_log, Query.REQUIRED),
        "/api/config/export": Route(settings.get_export),
        "/api/themes": Route(settings.get_themes),
        "/api/guide": Route(settings.get_guide),
        "/api/projects": Route(settings.get_projects),
        "/api/onboard/github-repos": Route(settings.get_github_repos, Query.OPTIONAL),
        "/api/onboard/asana-projects": Route(settings.get_asana_projects, Query.OPTIONAL),
        "/api/onboard/clone": Route(settings.get_clone, Query.OPTIONAL),
        "/api/chat/conversations": Route(chat.get_conversations, Query.REQUIRED),
        "/api/chat/main": Route(chat.get_main, Query.REQUIRED),
        "/api/chat/memory": Route(chat.get_memory, Query.REQUIRED),
        "/api/chat/search": Route(chat.get_search, Query.REQUIRED),
        "/api/chat/messages": Route(chat.get_messages, Query.REQUIRED),
        "/api/chat/stream": Route(chat.get_stream, Query.REQUIRED),
        "/api/chat/btw/stream": Route(chat.get_btw_stream, Query.REQUIRED),
        "/api/chat/file": Route(chat.get_file, Query.REQUIRED),
        "/api/chat/inbox": Route(chat.get_inbox, Query.OPTIONAL),
        "/api/chat/compactions": Route(chat.get_compactions, Query.OPTIONAL),
        "/api/global-chat/conversations": Route(global_chat.get_conversations, Query.OPTIONAL),
        "/api/global-chat/main": Route(global_chat.get_main, Query.OPTIONAL),
        "/api/global-chat/messages": Route(global_chat.get_messages, Query.REQUIRED),
        "/api/global-chat/stream": Route(global_chat.get_stream, Query.REQUIRED),
        "/api/global-chat/file": Route(global_chat.get_file, Query.REQUIRED),
        "/api/state": Route(tickets.get_state),
        "/api/stream": Route(stream.get_stream),
        "/api/runs/activity": Route(tickets.get_runs_activity, Query.OPTIONAL),
        "/api/runs/stream": Route(tickets.get_run_stream, Query.REQUIRED),
        "/api/tickets/history": Route(tickets.get_history, Query.OPTIONAL),
        "/api/reviews": Route(tickets.get_reviews),
        "/api/check-log": Route(tickets.get_check_log, Query.REQUIRED),
        "/api/events": Route(operations.get_events),
        "/api/metrics": Route(operations.get_metrics, Query.OPTIONAL),
        "/api/model-eval/live": Route(operations.get_model_eval_live, Query.OPTIONAL),
        "/api/mode": Route(operations.get_mode, Query.OPTIONAL,
                           admin_error="실행 방식은 이 컴퓨터(127.0.0.1)나 TP_ADMINS만 볼 수 있어요"),
        "/api/update": Route(operations.get_update, Query.OPTIONAL),
        "/api/update/health": Route(operations.get_health, docker_probe=True),
        "/api/automations": Route(operations.get_automations),
        "/api/automation-runs": Route(operations.get_automation_runs),
        "/api/system-automations": Route(operations.get_system_automations),
        "/api/system-automations/log": Route(operations.get_system_automation_log, Query.REQUIRED),
        "/api/gardener": Route(gardener.get_overview, Query.OPTIONAL),
        "/api/gardener/runs": Route(gardener.get_runs, Query.OPTIONAL),
        "/api/gardener/run-log": Route(gardener.get_run_log, Query.REQUIRED),
        "/api/gardener/findings": Route(gardener.get_findings, Query.OPTIONAL),
        "/api/gardener/recurrence": Route(gardener.get_recurrence, Query.OPTIONAL),
        "/api/model-eval/suites": Route(model_eval.get_suites, Query.OPTIONAL),
        "/api/model-eval/runs": Route(model_eval.get_runs, Query.OPTIONAL),
        "/api/model-eval/run": Route(model_eval.get_run, Query.REQUIRED),
        "/api/routines": Route(routines.get_routines, Query.OPTIONAL),
        "/api/routines/detail": Route(routines.get_routine_detail, Query.REQUIRED),
        "/api/routines/runs": Route(routines.get_routine_runs, Query.OPTIONAL),
        "/api/routines/run-detail": Route(routines.get_routine_run_detail, Query.REQUIRED),
        "/api/routines/builder/messages": Route(routines.get_builder_messages, Query.REQUIRED),
    },
    "POST": {
        "/api/lan/login": Route(connections.post_login, public=True),  # LAN and Docker login only
        "/api/lan/login/poll": Route(connections.post_login_poll, public=True),
        "/api/lan/logout": Route(connections.post_logout),
        "/api/lan/share": Route(connections.post_lan_share, admin_error=LAN_ADMIN_403,
                                docker_admin_error=LAN_ADMIN_403 + " (Docker 모드: TP_ADMINS의 사람만)"),
        "/api/lan/sessions/delete": Route(connections.post_session_delete, admin_error=LAN_ADMIN_403,
                                          docker_admin_error=LAN_ADMIN_403 + " (Docker 모드: TP_ADMINS의 사람만)"),
        "/api/github/device": Route(connections.post_github_device),
        "/api/github/device/poll": Route(connections.post_github_device_poll),
        "/api/github/disconnect": Route(connections.post_github_disconnect),
        "/api/asana/token": Route(connections.post_asana_token),
        "/api/asana/disconnect": Route(connections.post_asana_disconnect),
        "/api/agents/mcp": Route(agent_mcp.post_servers, admin_error=AGENT_MCP_403),
        "/api/agents/skills": Route(skills.post_skills, admin_error=SKILLS_ADMIN_403),
        # Keep the admin check even for tool/action combinations that answer 404 after authorization.
        **{f"/api/agents/{tool}/{act}": Route(partial(connections.post_agent_login, tool=tool, act=act),
                                             admin_error=AGENT_LOGIN_403)
           for tool in ("claude", "codex", "agy")
           for act in ("login", "login/code", "login/cancel", "token", "apikey", "logout")},
        "/api/config": Route(settings.post_config),  # changes touching lan_share also require admin
        "/api/config/agent-preview": Route(settings.post_agent_preview),
        "/api/agent-fallback/clear": Route(settings.post_agent_fallback_clear),
        "/api/config/import": Route(settings.post_import),
        "/api/config/agent-instruction-file": Route(settings.post_instruction_file, admin_error=AGENT_INSTRUCTIONS_403),
        "/api/config/check-run": Route(settings.post_check_run),
        "/api/onboard/check-path": Route(settings.post_check_path),
        "/api/onboard/clone": Route(settings.post_clone),
        "/api/onboard/create-repo": Route(settings.post_create_repo),
        "/api/notion/connect": Route(settings.post_notion_connect, admin_error=NOTION_ADMIN_403),  # also checks Origin
        "/api/notion/finish": Route(settings.post_notion_finish, admin_error=NOTION_ADMIN_403),
        "/api/notion/accounts": Route(settings.post_notion_accounts),
        "/api/notion/preview": Route(settings.post_notion_preview),
        "/api/notion/sources": Route(settings.post_notion_sources),
        "/api/notion/people": Route(settings.post_notion_people),
        "/api/notion/properties": Route(settings.post_notion_properties),
        "/api/notion/rows": Route(settings.post_notion_rows),
        "/api/chat/new": Route(chat.post_new),
        "/api/chat/agent": Route(chat.post_agent),
        "/api/chat/send": Route(chat.post_send),
        "/api/chat/file-token": Route(chat.post_file_token),
        "/api/chat/rename": Route(chat.post_rename),
        "/api/chat/stop": Route(chat.post_stop),
        "/api/chat/reset": Route(chat.post_reset),
        "/api/chat/read": Route(chat.post_read),
        "/api/chat/read-all": Route(chat.post_read_all),
        "/api/chat/delete": Route(chat.post_delete),
        "/api/chat/btw/send": Route(chat.post_btw_send),
        "/api/chat/btw/stop": Route(chat.post_btw_stop),
        "/api/chat/btw/promote": Route(chat.post_btw_promote),
        "/api/global-chat/new": Route(global_chat.post_new),
        "/api/global-chat/send": Route(global_chat.post_send),
        "/api/global-chat/reset": Route(global_chat.post_reset),
        "/api/global-chat/file-token": Route(global_chat.post_file_token),
        "/api/global-chat/stop": Route(global_chat.post_stop),
        "/api/global-chat/rename": Route(global_chat.post_rename),
        "/api/global-chat/delete": Route(global_chat.post_delete),
        "/api/notifications/read": Route(chat.post_notifications_read),
        "/api/notifications/read-all": Route(chat.post_notifications_read_all),
        "/api/push/subscribe": Route(push.post_subscribe),
        "/api/push/unsubscribe": Route(push.post_unsubscribe),
        "/api/assign": Route(tickets.post_assign),
        "/api/skip": Route(tickets.post_skip),
        "/api/reply": Route(tickets.post_reply),
        "/api/drop": Route(tickets.post_drop),
        "/api/tickets/pause": Route(tickets.post_pause),
        "/api/tickets/steer": Route(tickets.post_steer),
        "/api/tickets/resume": Route(tickets.post_resume),
        "/api/tickets/switch-agent": Route(tickets.post_switch_agent),
        "/api/approve": Route(tickets.post_approve),
        "/api/check-override": Route(tickets.post_check_override),
        "/api/milestone-done": Route(tickets.post_milestone_done),
        "/api/deploy": Route(tickets.post_deploy),
        "/api/deploy-cancel": Route(tickets.post_deploy_cancel),
        "/api/release-hold": Route(tickets.post_release_hold),
        "/api/refresh": Route(tickets.post_refresh),
        "/api/mode": Route(operations.post_mode, admin_error=MODE_ADMIN_403),
        "/api/mode/preview": Route(operations.post_mode_preview, admin_error=MODE_ADMIN_403),
        "/api/update": Route(operations.post_update,
                             docker_admin_error="Docker 업데이트는 TP_ADMINS에 등록된 관리자만 실행할 수 있어요"),
        "/api/update/check": Route(operations.post_update_check),
        "/api/dev/check": Route(operations.post_dev_check),
        "/api/dev/start": Route(operations.post_dev_start),
        "/api/dev/stop": Route(operations.post_dev_stop),
        "/api/metrics/mark": Route(operations.post_metric_marker),
        "/api/view": Route(operations.post_view),
        "/api/gardener/run": Route(gardener.post_run),
        "/api/gardener/proposals/approve": Route(gardener.post_proposal_approve),
        "/api/gardener/proposals/dismiss": Route(gardener.post_proposal_dismiss),
        "/api/gardener/findings/update": Route(gardener.post_findings_update),
        "/api/gardener/prose-audit": Route(gardener.post_prose_audit),
        "/api/model-eval/run": Route(model_eval.post_run),
        "/api/model-eval/stop": Route(model_eval.post_stop),
        "/api/routines": Route(routines.post_create),
        "/api/routines/update": Route(routines.post_update),
        "/api/routines/toggle": Route(routines.post_toggle),
        "/api/routines/delete": Route(routines.post_delete),
        "/api/routines/run": Route(routines.post_run),
        "/api/routines/run-stop": Route(routines.post_run_stop),
        "/api/routines/builder/create": Route(routines.post_builder_create),
        "/api/routines/builder/send": Route(routines.post_builder_send),
        "/api/routines/builder/stop": Route(routines.post_builder_stop),
        "/api/routines/builder/apply": Route(routines.post_builder_apply),
    },
    "PUT": {
        "/api/config": Route(settings.post_config),
        "/api/chat/memory": Route(chat.put_memory),
    },
    "DELETE": {
        "/api/chat/btw": Route(chat.delete_btw, Query.OPTIONAL),
    },
}

# Authentication historically examines the path before method or query matching.
PUBLIC_PATHS = frozenset(path for routes in ROUTES.values() for path, route in routes.items() if route.public)
PUBLIC_POST_PATHS = frozenset(path for path, route in ROUTES["POST"].items() if route.public)


def match(method: str, target: str) -> Route | None:
    path, has_query, _ = target.partition("?")
    if method == "GET" and path.startswith("/api/onboard/"):
        path = urlsplit(target).path  # the onboarding handlers matched the parsed URL path
    route = ROUTES.get(method, {}).get(path)
    if route is None or (has_query and route.query is Query.EXACT) or (not has_query and route.query is Query.REQUIRED):
        return None
    return route
