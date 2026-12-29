"""SQLite settings serialization, defaults, merging, and config cache state."""
from __future__ import annotations

import json
import sqlite3
import threading
from collections.abc import Callable
from typing import Any, cast

from . import migrations
from .records import now

# Settings live in SQLite (config_* tables, TP-49). Code holds the defaults: a key the DB does not have uses these.
# config/settings.json + config/project_map.json are read once, when a DB has no settings yet (import_legacy_json);
# git keeps only config/*.example.json. Edit with `tp config` or the dashboard 설정 page (ticket_pilot/config.py).
DEFAULT_SETTINGS: dict[str, Any] = {
    "asana_workspace_gid": "",
    "asana_enabled": True,
    "asana_tag": "tp",
    # an Asana parent task with this tag is a milestone: its subtasks merge into a milestone branch (milestone.py)
    "milestone_tag": "tp-milestone",
    "asana_keychain_service": "ticket-pilot-asana",
    "max_active_runs": 3,
    "agent": "codex",
    # per-role agent cards (TP-168): {work|review|check|chat: {tool, model, effort, ultracode}}; empty = "agent" above
    "agents": {},
    # automatic cross-provider fallback on rate limit / quota exhaustion (TOOTHPASTE-491); disabled by default
    "agent_fallback": {
        "enabled": False,
        "order": ["claude", "codex", "agy"],
        "utilization_threshold": 98,
        "cooldown_minutes": 30,
    },
    "agent_instructions": "",  # extra prompt guidance for tp agents, in addition to each CLI's native files
    # local runner (runner.py): new ticket worktrees go to <worktree_root>/<repo>/<ticket>, on <branch_prefix><ticket>
    "worktree_root": "~/tp-work/worktrees",
    "branch_prefix": "tp/",
    "clone_root": "~/tp-work/repos",  # 프로젝트 추가 wizard clones a new repo into <clone_root>/<name> (onboard.py)
    "agent_max_min": 240,  # a ticket agent still running after this is stopped and the ticket blocked (0 = no limit)
    "agent_max_tool_calls": 300,  # stop and block a ticket agent exceeding this many tool calls (0 = no limit)
    "agent_max_tokens": 40_000_000,  # stop and block a ticket agent exceeding this many total tokens (0 = no limit)
    # stall detection alerts (TOOTHPASTE-680): warn without force-stopping (0 disables each rule)
    "stall": {"enabled": True, "idle_min": 10, "tool_min": 8, "repeat_count": 4},
    "agent_asana_write": True,  # chat / ticket agents may write to Asana through `tp asana` (asana_write.py, TP-97)
    "git_user": "",
    "owner_name": "the user",  # who the agent prompts address ({{OWNER}}, runner.launch)
    "instance_name": "",  # optional server display name for remote PWA clients (/api/meta)
    "dashboard_port": 43032,
    "cors_origins": [],  # extra allowed browser Origins for remote PWA / CORS requests
    "theme": "light",  # dashboard theme id (themes.py): a built-in, a ~/tp-work/themes file stem, or auto
    "review": {"max_rework_rounds": 3, "max_parallel": 2},
    "check": {"timeout_min": 10, "max_parallel": 2},
    "release": {"weekdays": [0, 1, 2, 3, 4], "at": "10:00", "window_min": 120, "timezone": "Asia/Seoul",
                "staging_branch": "staging", "main_branch": "main", "retarget_since": ""},
    "deploy": {"deploy_timeout_min": 45, "repos": {}},
    "github_issues": {},
    # auto: tp tick runs tp update when it sees a new release; check_min: minutes between its tag fetches (TP-186)
    "update": {"auto": False, "check_min": 360},
    # bundled skill packs synced to each agent's global skills dir (`tp skills sync`, TOOTHPASTE-256)
    "skills": {"bundled": ["pstack"]},
    # codebase gardener (TOOTHPASTE-258): global switch off by default so Mac/server dual installs do not duplicate runs
    "garden": {"enabled": False},
    # 수신함 브라우저 푸시 알림 최소 중요도 (TOOTHPASTE-285): urgent | action | info (기본 action 이상)
    "notifications": {"push_min_priority": "action"},
    # 프로젝트 채팅 자동 압축/리셋 임계치 (TOOTHPASTE-481): 유휴 시간(분) 및 컨텍스트 토큰 임계치
    "chat": {"compact_min_tokens": 60_000, "compact_idle_min": 50},
    # 로컬망 공유 (TP-152): enabled = launchd/install.sh binds the dashboard to 0.0.0.0; LAN users log in with GitHub
    # and must be active members of org. Only a 127.0.0.1 request changes it (server.H._config)
    "lan_share": {"enabled": False, "org": ""},  # org: asked for when sharing is turned on
}
DEFAULT_MAP: dict[str, Any] = {"repos": {}, "projects": [], "hidden_projects": {}}

# Projects (TP-91): a project has its own id (slug), a name and 1..N repos; source says where its tickets come from
# (Asana project, GitHub issues, Notion data source or none). Repos no project links show under the
# virtual project UNSORTED (미분류) on the 프로젝트 page.
PROJECT_SOURCES: tuple[str, ...] = ("asana", "github", "notion", "none")
PROJECT_COLS: tuple[str, ...] = ("id", "name", "source", "asana_gid", "repos")
AGENT_POOL_ROLES: tuple[str, ...] = ("work", "review")
AGENT_MODES: tuple[str, ...] = ("single", "pool")

CONFIG_TTL_S: float = 2.0  # long-running processes (dashboard) see a change made elsewhere within this many seconds
_CFG_CACHE: dict[str, Any] = {}
_CFG_LOCK: threading.Lock = threading.Lock()


def config_cache_clear() -> None:
    with _CFG_LOCK:
        _CFG_CACHE.clear()


def cached_config(db_key: tuple[int, str], now_s: float, loader: Callable[[], dict[str, Any]]) -> dict[str, Any]:
    """Return the cached effective config for db_key within CONFIG_TTL_S, or refresh via loader."""
    with _CFG_LOCK:
        if _CFG_CACHE.get("db") == db_key and now_s - _CFG_CACHE.get("at", -1e9) < CONFIG_TTL_S:
            return cast(dict[str, Any], _CFG_CACHE["val"])
        val = loader()
        _CFG_CACHE.update(db=db_key, at=now_s, val=val)
        return val


def _norm_projects(projects: Any) -> list[dict[str, Any]]:
    return cast(list[dict[str, Any]], migrations.norm_projects(projects))  # pyright: ignore[reportUnknownMemberType, reportUnknownVariableType]


def _merge(base: Any, over: Any) -> Any:
    """over (stored) on top of base (code defaults): dicts merge key by key, anything else is replaced."""
    if isinstance(base, dict) and isinstance(over, dict):
        base_d = cast(dict[str, Any], base)
        over_d = cast(dict[str, Any], over)
        out: dict[str, Any] = {k: _merge(base_d[k], v) if k in base_d else v for k, v in over_d.items()}
        out.update({k: json.loads(json.dumps(v)) for k, v in base_d.items() if k not in out})
        return out
    return over


def read_config(con: sqlite3.Connection) -> dict[str, Any] | None:
    """The stored settings as {"settings": <settings.json shape>, "project_map": <project_map.json shape>},
    without defaults; None when the DB has no settings at all."""
    g = con.execute("SELECT ns,k,v FROM config_global ORDER BY ns, pos").fetchall()
    repos = con.execute("SELECT * FROM config_repos").fetchall()
    projs = con.execute("SELECT * FROM config_projects ORDER BY pos").fetchall()
    hidden = con.execute("SELECT * FROM config_hidden ORDER BY pos").fetchall()
    if not (g or repos or projs or hidden):
        return None
    st: dict[str, Any] = {r["k"]: json.loads(r["v"]) for r in g if r["ns"] == "settings"}
    pm_extra: dict[str, Any] = {r["k"]: json.loads(r["v"]) for r in g if r["ns"] == "project_map"}
    dep: dict[str, Any] = dict(st.get("deploy") or {})
    dep["repos"] = {r["name"]: json.loads(r["deploy"])
                    for r in sorted((r for r in repos if r["deploy"]), key=lambda r: r["deploy_pos"] or 0)}
    st["deploy"] = dep
    mrepos: dict[str, Any] = {}
    for r in sorted((r for r in repos if r["info"]), key=lambda r: r["map_pos"] or 0):
        e: dict[str, Any] = json.loads(r["info"])
        if r["checks"] is not None:
            e["checks"] = json.loads(r["checks"])
        if r["ci"] is not None:
            e["ci"] = bool(r["ci"])
        if r["review"]:
            e["review"] = json.loads(r["review"])
        mrepos[r["name"]] = e
    links: dict[str, list[dict[str, Any]]] = {}
    for r in con.execute("SELECT * FROM config_project_repos ORDER BY pos"):
        links.setdefault(r["project_id"], []).append(
            {"repo": r["repo"], "role": r["role"], **({"default": True} if r["is_default"] else {})})
    projects: list[dict[str, Any]] = [
        {"id": p["id"], "name": p["name"], "source": p["source"],
         **({"asana_gid": p["asana_gid"]} if p["asana_gid"] else {}), **json.loads(p["extra"] or "{}"),
         "repos": links.get(p["id"], [])}
        for p in projs
    ]
    pm: dict[str, Any] = {**pm_extra, "repos": mrepos, "projects": projects,
                          "hidden_projects": {h["asana_gid"]: h["name"] for h in hidden}}
    return {"settings": st, "project_map": pm}


def write_config(con: sqlite3.Connection, doc: dict[str, Any]) -> None:
    """Replace the stored settings with doc ({"settings", "project_map"}, the export shape). No commit."""
    st: dict[str, Any] = doc.get("settings") or {}
    pm: dict[str, Any] = doc.get("project_map") or {}
    for t in ("config_global", "config_repos", "config_project_repos", "config_projects", "config_hidden"):
        con.execute(f"DELETE FROM {t}")
    for i, (k, v) in enumerate(st.items()):
        if k == "deploy":
            v = {dk: dv for dk, dv in cast(dict[str, Any], v or {}).items() if dk != "repos"}
        con.execute("INSERT INTO config_global(ns,k,v,pos) VALUES('settings',?,?,?)", (k, json.dumps(v, ensure_ascii=False), i))
    for i, (k, v) in enumerate(pm.items()):
        if k not in ("repos", "projects", "hidden_projects"):
            con.execute("INSERT INTO config_global(ns,k,v,pos) VALUES('project_map',?,?,?)",
                        (k, json.dumps(v, ensure_ascii=False), i))
    rows: dict[str, dict[str, Any]] = {}
    for i, (name, e) in enumerate(cast(dict[str, Any], pm.get("repos") or {}).items()):
        e = dict(e)
        checks, ci, review = e.pop("checks", None), e.pop("ci", None), e.pop("review", None)
        rows[name] = {"map_pos": i, "info": json.dumps(e, ensure_ascii=False),
                      "checks": None if checks is None else json.dumps(checks, ensure_ascii=False),
                      "ci": None if ci is None else int(bool(ci)),
                      "review": json.dumps(review, ensure_ascii=False) if review else None}
    dep_cfg = cast(dict[str, Any], st.get("deploy") or {})
    dep_repos = cast(dict[str, Any], dep_cfg.get("repos") or {})
    for i, (name, rule) in enumerate(dep_repos.items()):
        rows.setdefault(name, {})
        rows[name].update(deploy_pos=i, deploy=json.dumps(rule, ensure_ascii=False))
    ts = now()
    for name, r in rows.items():
        con.execute("""INSERT INTO config_repos(name,map_pos,info,checks,ci,review,deploy_pos,deploy,updated_at)
                       VALUES(?,?,?,?,?,?,?,?,?)""",
                    (name, r.get("map_pos"), r.get("info"), r.get("checks"), r.get("ci"), r.get("review"),
                     r.get("deploy_pos"), r.get("deploy"), ts))
    for i, p in enumerate(_norm_projects(pm.get("projects") or [])):
        extra = {k: v for k, v in p.items() if k not in PROJECT_COLS}
        con.execute("INSERT INTO config_projects(id,pos,name,source,asana_gid,extra) VALUES(?,?,?,?,?,?)",
                    (p["id"], i, p.get("name"), p["source"], p.get("asana_gid"), json.dumps(extra, ensure_ascii=False)))
        for j, rr in enumerate(cast(list[dict[str, Any]], p.get("repos") or [])):
            con.execute("INSERT OR REPLACE INTO config_project_repos(project_id,repo,pos,role,is_default) VALUES(?,?,?,?,?)",
                        (p["id"], rr.get("repo"), j, rr.get("role"), 1 if rr.get("default") else 0))
    for i, (gid, name) in enumerate(cast(dict[str, Any], pm.get("hidden_projects") or {}).items()):
        con.execute("INSERT INTO config_hidden(asana_gid,pos,name) VALUES(?,?,?)", (str(gid), i, name))
    config_cache_clear()


def effective_config(stored: dict[str, Any] | None) -> dict[str, Any]:
    """Stored settings merged over the code defaults (what settings()/project_map() return)."""
    stored_d = stored or {}
    pm = cast(dict[str, Any], _merge(DEFAULT_MAP, stored_d.get("project_map") or {}))
    if isinstance(pm.get("projects"), list):
        pm["projects"] = _norm_projects(pm["projects"])
    return {"settings": cast(dict[str, Any], _merge(DEFAULT_SETTINGS, stored_d.get("settings") or {})), "project_map": pm}
