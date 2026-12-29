"""Configuration validation helpers and agent preview resolution."""
from __future__ import annotations

import copy
import os
import re
from pathlib import Path
from zoneinfo import ZoneInfo, ZoneInfoNotFoundError

from . import antigravity, lan, notion, notion_stages, notion_tickets, skills
from .agent_env import format_agent, normalize_pool_item, pool_candidates, resolve_with_sources
from .gardener import common as gardener
from .storage import config_io
from .storage import migrations
from .config_schema import (
    AGENTS,
    AGENT_EFFORTS,
    AGENT_FALLBACK_COOLDOWN_MAX,
    AGENT_FALLBACK_COOLDOWN_MIN,
    AGENT_FALLBACK_KEYS,
    AGENT_FALLBACK_THRESHOLD_MAX,
    AGENT_FALLBACK_THRESHOLD_MIN,
    AGENT_KEYS,
    AGENT_MAX_TOKENS_MAX,
    AGENT_MAX_TOOL_CALLS_MAX,
    AGENT_MODES,
    AGENT_POOL_ROLES,
    AGENT_ROLE_KEYS,
    AGENT_ROLES,
    CHECK_KEYS,
    DEPLOY_KEYS,
    MERGES,
    MODES,
    NOTIFICATION_PRIORITIES,
    PROJECT_ID,
    REVIEW_MAX_PARALLEL_MAX,
    STALL_KEYS,
    STALL_MIN_MAX,
    STALL_REPEAT_MAX,
    VERSIONS,
    ConfigError,
    _models_cache,
    _models_lock,
    agent_models,
)


def _int(v, lo, hi):
    return isinstance(v, int) and not isinstance(v, bool) and lo <= v <= hi


def _num(v, lo, hi):
    return isinstance(v, (int, float)) and not isinstance(v, bool) and lo <= v <= hi


def _text(v):
    return isinstance(v, str) and v.strip() != ""


def _need(err: list[str], ok, path: str, msg: str) -> None:
    if not ok:
        err.append(f"{path}: {msg}")


def _agent_item_errors(path: str, ag: dict, tool, *, require_tool: bool = False, catalog=None) -> list[str]:
    """Validate {tool, model, effort, ultracode} fields for one agent entry."""
    err = []

    def need(ok, key, msg):
        if not ok:
            err.append(f"{key}: {msg}")

    if require_tool:
        need(ag.get("tool") in AGENTS, f"{path}.tool", f"{', '.join(AGENTS)} 중 하나여야 해요 (필수)")
    else:
        need(ag.get("tool") in (None, *AGENTS), f"{path}.tool", f"{', '.join(AGENTS)} 중 하나여야 해요")
    model = ag.get("model")
    need(model is None or (isinstance(model, str) and re.fullmatch(r"[A-Za-z0-9._:/\[\]-]+", model) is not None),
         f"{path}.model", "모델 이름은 영문, 숫자, . _ : / - [ ] 만 써요")
    levels = ()
    known = None
    if tool in AGENTS:
        known = next((m for m in (catalog or {}).get(tool, []) if m["id"] == model), None)
        pinned = antigravity.pinned_effort(model) if tool == "agy" else None
        levels = (pinned,) if pinned else (known or {}).get("efforts") or AGENT_EFFORTS[tool]
    need(ag.get("effort") is None or ag["effort"] in levels, f"{path}.effort",
         f"{tool}{' ' + model if known and model else ''}: {', '.join(levels)} 중 하나여야 해요")
    ultracode = ag.get("ultracode")
    need(ultracode is None or isinstance(ultracode, bool), f"{path}.ultracode", "true/false여야 해요")
    need(not ultracode or tool == "claude", f"{path}.ultracode", "claude에서만 켤 수 있어요")
    return err


def _agent_pool_errors(path: str, mode, pool, *, get_catalog) -> list[str]:
    """Validate optional mode='single'|'pool' and pool[] candidate list on pool-capable role cards."""
    err = []
    if mode not in (None, *AGENT_MODES):
        err.append(f"{path}.mode: {', '.join(AGENT_MODES)} 중 하나여야 해요")
    if pool is None:
        if mode == "pool":
            err.append(f"{path}.pool: pool 모드에서는 1개 이상의 후보가 필요해요")
        return err
    if not isinstance(pool, list):
        err.append(f"{path}.pool: 후보 목록(배열)이어야 해요")
        return err
    if mode == "pool" and not pool:
        err.append(f"{path}.pool: pool 모드에서는 1개 이상의 후보가 필요해요")
        return err

    seen: dict[tuple[str, str | None, str | None, bool], int] = {}
    for idx, item in enumerate(pool):
        item_path = f"{path}.pool[{idx}]"
        if not isinstance(item, dict):
            err.append(f"{item_path}: {{tool, model, effort, ultracode}} 객체여야 해요")
            continue
        extra = set(item) - AGENT_KEYS
        if extra:
            msg = f"알 수 없는 키 {', '.join(sorted(extra))}"
            if "weight" in extra:
                msg += " (균등 랜덤 전용이라 가중치는 지원하지 않아요)"
            err.append(f"{item_path}: {msg}")
        item_tool = item.get("tool")
        catalog = get_catalog() if item_tool in AGENTS else None
        item_err = _agent_item_errors(item_path, item, item_tool, require_tool=True, catalog=catalog)
        err.extend(item_err)
        if not item_err and item_tool in AGENTS:
            norm = normalize_pool_item(item)
            norm_effort = norm["effort"]
            if item_tool == "agy" and norm_effort is None:
                norm_effort = antigravity.pinned_effort(norm["model"])
            key = (item_tool, norm["model"], norm_effort, bool(norm["ultracode"]))
            if key in seen:
                err.append(f"{item_path}: pool[{seen[key]}]와 동일한 (tool, model, effort, ultracode) 조합이 중복돼 있어요")
            else:
                seen[key] = idx
    return err


def _agent_conf_errors(path, ag, inherit, *, models=None, models_loader=None, allow_pool: bool = False) -> list[str]:
    """Validate one repo or role agent card against its effective tool."""
    if ag is None or ag == {}:
        return []
    if not isinstance(ag, dict):
        keys_label = "tool, model, effort, ultracode, mode?, pool?" if allow_pool else "tool, model, effort, ultracode"
        return [f"{path}: {{{keys_label}}} 객체여야 해요"]

    err = []
    allowed = AGENT_ROLE_KEYS if allow_pool else AGENT_KEYS
    extra = set(ag) - allowed
    if not allow_pool:
        for pool_key in ("mode", "pool"):
            if pool_key in extra:
                extra.discard(pool_key)
                err.append(f"{path}.{pool_key}: 전역 {', '.join(AGENT_POOL_ROLES)} 역할에서만 사용할 수 있어요")
    if extra:
        err.append(f"{path}: 알 수 없는 키 {', '.join(sorted(extra))}")

    catalog_loaded = models is not None
    catalog_cache = models

    def get_catalog():
        nonlocal catalog_loaded, catalog_cache
        if not catalog_loaded:
            catalog_cache = (agent_models if models_loader is None else models_loader)()
            catalog_loaded = True
        return catalog_cache

    tool = ag.get("tool") or inherit
    catalog = get_catalog() if tool in AGENTS else None
    err.extend(_agent_item_errors(path, ag, tool, catalog=catalog))
    if allow_pool:
        err.extend(_agent_pool_errors(path, ag.get("mode"), ag.get("pool"), get_catalog=get_catalog))
    return err


def _validate_global(st: dict, pm: dict, err: list[str], *, models_loader=None) -> str | None:
    def need(ok, path, msg):
        _need(err, ok, path, msg)

    need(_int(st.get("max_active_runs"), 1, 10), "global.max_active_runs", "1~10 사이 정수여야 해요")
    need(st.get("agent") in AGENTS, "global.agent", f"{', '.join(AGENTS)} 중 하나여야 해요")
    need(isinstance(st.get("agent_instructions"), str), "global.agent_instructions", "문자열이어야 해요")

    ags = st.get("agents")
    if isinstance(ags, dict):
        need(not set(ags) - set(AGENT_ROLES), "global.agents", f"{', '.join(AGENT_ROLES)} 만 써요")
        for role in AGENT_ROLES:
            err.extend(_agent_conf_errors(
                f"global.agents.{role}",
                ags.get(role),
                st.get("agent"),
                models_loader=models_loader,
                allow_pool=role in AGENT_POOL_ROLES,
            ))
    else:
        err.append(f"global.agents: {{{', '.join(AGENT_ROLES)}}} 객체여야 해요")
        ags = {}
    work = ags.get("work")
    work_tool = (work.get("tool") if isinstance(work, dict) else None) or st.get("agent")  # an empty repo tool follows it
    fb = st.get("agent_fallback")
    if isinstance(fb, dict):
        extra = set(fb) - AGENT_FALLBACK_KEYS
        need(not extra, "global.agent_fallback", f"알 수 없는 키 {', '.join(sorted(extra))}")
        need(isinstance(fb.get("enabled"), bool), "global.agent_fallback.enabled", "true 또는 false여야 해요")
        order = fb.get("order")
        if isinstance(order, list) and all(isinstance(x, str) for x in order):
            bad = [x for x in order if x not in AGENTS]
            need(not bad, "global.agent_fallback.order",
                 f"{', '.join(AGENTS)} 중 하나여야 해요: {', '.join(bad)}")
            need(len(set(order)) == len(order), "global.agent_fallback.order", "같은 제공사가 중복돼 있어요")
        else:
            err.append("global.agent_fallback.order: 제공사 이름 목록이어야 해요")
        need(
            _int(fb.get("utilization_threshold"), AGENT_FALLBACK_THRESHOLD_MIN, AGENT_FALLBACK_THRESHOLD_MAX),
            "global.agent_fallback.utilization_threshold",
            f"{AGENT_FALLBACK_THRESHOLD_MIN}~{AGENT_FALLBACK_THRESHOLD_MAX} 사이 정수여야 해요",
        )
        need(
            _int(fb.get("cooldown_minutes"), AGENT_FALLBACK_COOLDOWN_MIN, AGENT_FALLBACK_COOLDOWN_MAX),
            "global.agent_fallback.cooldown_minutes",
            f"{AGENT_FALLBACK_COOLDOWN_MIN}~{AGENT_FALLBACK_COOLDOWN_MAX} 사이 정수여야 해요",
        )
    else:
        err.append("global.agent_fallback: 객체여야 해요")
    need(isinstance(st.get("asana_enabled", True), bool), "global.asana_enabled", "true 또는 false여야 해요")
    need(_text(st.get("asana_tag")), "global.asana_tag", "비어 있으면 안 돼요")
    need(_text(st.get("milestone_tag")), "global.milestone_tag", "비어 있으면 안 돼요")
    need(_int(st.get("dashboard_port"), 1024, 65535), "global.dashboard_port", "1024~65535 사이 정수여야 해요")
    for k in ("asana_workspace_gid", "asana_keychain_service", "git_user"):
        need(isinstance(st.get(k), str), f"global.{k}", "문자열이어야 해요")
    need(_text(st.get("worktree_root")), "global.worktree_root", "비어 있으면 안 돼요")
    need(_text(st.get("clone_root")), "global.clone_root", "비어 있으면 안 돼요")
    need(_text(st.get("owner_name")), "global.owner_name", "비어 있으면 안 돼요")
    iname = st.get("instance_name", "")
    need(isinstance(iname, str) and len(iname.strip()) <= 80, "global.instance_name", "80자 이내 문자열이어야 해요")
    cors = st.get("cors_origins", [])
    if isinstance(cors, list) and all(isinstance(x, str) for x in cors):
        norms = [lan.normalize_origin(x) for x in cors]
        bad = [x for x, n in zip(cors, norms) if n is None]
        need(not bad, "global.cors_origins", f"올바른 http/https Origin 형식이 아니에요: {', '.join(bad)}")
        if not bad:
            need(len(set(norms)) == len(norms), "global.cors_origins", "같은 Origin이 두 번 있어요")
    else:
        err.append("global.cors_origins: Origin 문자열 목록이어야 해요")
    ls = st.get("lan_share")
    need(isinstance(ls, dict) and isinstance(ls.get("enabled"), bool)
         and isinstance(ls.get("org"), str) and (re.fullmatch(r"[A-Za-z0-9](?:[A-Za-z0-9-]{0,38})", ls["org"]) is not None
                                                 or (ls["org"] == "" and not ls["enabled"])),
         "global.lan_share", "{enabled: true|false, org: GitHub 조직 이름 (공유를 켤 때 필요)}이어야 해요")
    need(isinstance(st.get("theme"), str) and re.fullmatch(r"\w[\w.-]*", st["theme"]) is not None,
         "global.theme", "테마 파일 이름(확장자 빼고)이나 auto여야 해요")
    need(isinstance(st.get("agent_asana_write"), bool), "global.agent_asana_write", "true 또는 false여야 해요")
    need(_int(st.get("agent_max_min"), 0, 1440), "global.agent_max_min", "0~1440분 사이 정수여야 해요 (0 = 제한 없음)")
    need(_int(st.get("agent_max_tool_calls"), 0, AGENT_MAX_TOOL_CALLS_MAX), "global.agent_max_tool_calls",
         f"0~{AGENT_MAX_TOOL_CALLS_MAX} 사이 정수여야 해요 (0 = 제한 없음)")
    need(_int(st.get("agent_max_tokens"), 0, AGENT_MAX_TOKENS_MAX), "global.agent_max_tokens",
         f"0~{AGENT_MAX_TOKENS_MAX} 사이 정수여야 해요 (0 = 제한 없음)")
    stl = st.get("stall")
    if isinstance(stl, dict):
        need(not set(stl) - STALL_KEYS, "global.stall",
             "enabled, idle_min, tool_min, repeat_count만 쓸 수 있어요")
        need(isinstance(stl.get("enabled"), bool), "global.stall.enabled", "true 또는 false여야 해요")
        need(_int(stl.get("idle_min"), 0, STALL_MIN_MAX), "global.stall.idle_min",
             f"0~{STALL_MIN_MAX}분 사이 정수여야 해요 (0 = 비활성)")
        need(_int(stl.get("tool_min"), 0, STALL_MIN_MAX), "global.stall.tool_min",
             f"0~{STALL_MIN_MAX}분 사이 정수여야 해요 (0 = 비활성)")
        need(_int(stl.get("repeat_count"), 0, STALL_REPEAT_MAX), "global.stall.repeat_count",
             f"0~{STALL_REPEAT_MAX} 사이 정수여야 해요 (0 = 비활성)")
    else:
        err.append("global.stall: 객체여야 해요")
    need(isinstance(st.get("branch_prefix"), str) and re.fullmatch(r"[A-Za-z0-9._/-]*", st["branch_prefix"]) is not None,
         "global.branch_prefix", "영문, 숫자, . _ / - 만 써요 (비워도 돼요)")
    rv, ck, rel = st.get("review"), st.get("check"), st.get("release")
    if isinstance(rv, dict):
        need(_int(rv.get("max_rework_rounds"), 0, 20), "global.review.max_rework_rounds", "0~20 사이 정수여야 해요 (0 = 제한 없음)")
        need(_int(rv.get("max_parallel"), 1, REVIEW_MAX_PARALLEL_MAX), "global.review.max_parallel",
             f"1~{REVIEW_MAX_PARALLEL_MAX} 사이 정수여야 해요")
    else:
        err.append("global.review: 객체여야 해요")
    if isinstance(ck, dict):
        need(_num(ck.get("timeout_min"), 1, 120), "global.check.timeout_min", "1~120분 사이여야 해요")
        need(_int(ck.get("max_parallel"), 1, 8), "global.check.max_parallel", "1~8 사이 정수여야 해요")
    else:
        err.append("global.check: 객체여야 해요")
    if isinstance(rel, dict):
        wd = rel.get("weekdays")
        need(isinstance(wd, list) and all(_int(d, 0, 6) for d in wd) and len(set(wd)) == len(wd),
             "global.release.weekdays", "0(월)~6(일) 숫자 목록이어야 하고 겹치면 안 돼요")
        need(isinstance(rel.get("at"), str) and re.fullmatch(r"([01]\d|2[0-3]):[0-5]\d", rel["at"]) is not None,
             "global.release.at", "HH:MM 형식이어야 해요")
        need(_int(rel.get("window_min"), 10, 1440), "global.release.window_min", "10~1440분 사이 정수여야 해요")
        try:
            ZoneInfo(str(rel.get("timezone")))
        except (ZoneInfoNotFoundError, ValueError):
            err.append(f"global.release.timezone: 알 수 없는 시간대 '{rel.get('timezone')}'")
        for k in ("staging_branch", "main_branch"):
            need(_text(rel.get(k)), f"global.release.{k}", "브랜치 이름이 비어 있으면 안 돼요")
    else:
        err.append("global.release: 객체여야 해요")
    upd = st.get("update")
    if isinstance(upd, dict):
        need(isinstance(upd.get("auto"), bool), "global.update.auto", "true 또는 false여야 해요")
        need(_int(upd.get("check_min"), 10, 10080), "global.update.check_min", "10~10080분 사이 정수여야 해요")
        need(not set(upd) - {"auto", "check_min"}, "global.update", "auto, check_min만 쓸 수 있어요")
    else:
        err.append("global.update: 객체여야 해요")
    sk = st.get("skills")
    if isinstance(sk, dict):
        need(not set(sk) - {"bundled"}, "global.skills", "bundled만 쓸 수 있어요")
        bundled = sk.get("bundled")
        if isinstance(bundled, list) and all(isinstance(x, str) for x in bundled):
            need(len(set(bundled)) == len(bundled), "global.skills.bundled", "같은 팩이 두 번 있어요")
            avail = skills.available_bundled_packs()
            bad = [x for x in bundled if x not in avail]
            need(not bad, "global.skills.bundled",
                 f"알 수 없는 번들 팩이에요: {', '.join(bad)} (사용 가능: {', '.join(avail) or '없음'})")
        else:
            err.append("global.skills.bundled: 번들 스킬 팩 이름 목록이어야 해요")
    else:
        err.append("global.skills: 객체여야 해요")
    gd = st.get("garden")
    if isinstance(gd, dict):
        need(not set(gd) - {"enabled"}, "global.garden", "enabled만 쓸 수 있어요")
        need(isinstance(gd.get("enabled"), bool), "global.garden.enabled", "true 또는 false여야 해요")
    else:
        err.append("global.garden: 객체여야 해요")
    nt = st.get("notifications")
    if isinstance(nt, dict):
        need(not set(nt) - {"push_min_priority"}, "global.notifications", "push_min_priority만 쓸 수 있어요")
        need(nt.get("push_min_priority") in NOTIFICATION_PRIORITIES, "global.notifications.push_min_priority",
             f"{', '.join(NOTIFICATION_PRIORITIES)} 중 하나여야 해요")
    else:
        err.append("global.notifications: 객체여야 해요")
    ch = st.get("chat")
    if isinstance(ch, dict):
        need(not set(ch) - {"compact_min_tokens", "compact_idle_min"}, "global.chat",
             "compact_min_tokens, compact_idle_min만 쓸 수 있어요")
        need(_int(ch.get("compact_min_tokens"), 1_000, 2_000_000), "global.chat.compact_min_tokens",
             "1,000~2,000,000 사이 정수여야 해요")
        need(_int(ch.get("compact_idle_min"), 1, 1440), "global.chat.compact_idle_min",
             "1~1440분 사이 정수여야 해요")
    else:
        err.append("global.chat: 객체여야 해요")
    need(_int((st.get("deploy") or {}).get("deploy_timeout_min"), 5, 240), "global.deploy.deploy_timeout_min",
         "5~240분 사이 정수여야 해요")
    gi = st.get("github_issues")
    if isinstance(gi, dict):
        for repo, prefix in gi.items():
            need(repo in pm["repos"], f"global.github_issues.{repo}", "레포 목록에 없는 레포예요")
            need(isinstance(prefix, str) and re.fullmatch(r"[A-Z][A-Z0-9]{0,9}", prefix) is not None,
                 f"global.github_issues.{repo}", "티켓 접두어는 대문자로 시작하는 영문/숫자 10자 이내여야 해요 (예: TP)")
    else:
        err.append("global.github_issues: 객체여야 해요")
    hp = pm.get("hidden_projects")
    if isinstance(hp, dict):
        for gid, name in hp.items():
            need(re.fullmatch(r"\d+", str(gid)) is not None, f"global.hidden_projects.{gid}", "Asana 프로젝트 gid는 숫자예요")
            need(isinstance(name, str), f"global.hidden_projects.{gid}", "이름은 문자열이어야 해요")
    else:
        err.append("global.hidden_projects: 객체여야 해요")
    return work_tool


def _validate_repo_checks(p: str, e: dict, err: list[str]) -> None:
    def need(ok, path, msg):
        _need(err, ok, path, msg)
    checks = e.get("checks") or []
    if not isinstance(checks, list):
        err.append(f"{p}.checks: 목록이어야 해요")
        checks = []
    names = []
    for i, c in enumerate(checks):
        cp = f"{p}.checks[{i}]"
        if not isinstance(c, dict):
            err.append(f"{cp}: {{name, cmd, dir?}} 객체여야 해요")
            continue
        extra = set(c) - CHECK_KEYS
        need(not extra, cp, f"모르는 키 {sorted(extra)} (name, cmd, dir, off, reason)")
        need(_text(c.get("name")), f"{cp}.name", "필수예요")
        need(_text(c.get("cmd")), f"{cp}.cmd", "필수예요")
        if "dir" in c:
            d = c["dir"]
            need(_text(d) and not os.path.isabs(d) and ".." not in Path(d).parts, f"{cp}.dir",
                 "레포 안의 상대 경로여야 해요 (비우려면 빼요)")
        need(isinstance(c.get("off", False), bool), f"{cp}.off", "true/false여야 해요")
        need(isinstance(c.get("reason", ""), str), f"{cp}.reason", "문자열이어야 해요")
        names.append(c.get("name"))
    dup = sorted({n for n in names if names.count(n) > 1 and n})
    need(not dup, f"{p}.checks", f"이름이 겹쳐요: {', '.join(map(str, dup))}")
    need(isinstance(e.get("ci", False), bool), f"{p}.ci", "true/false여야 해요")
    need(not (e.get("ci") and any(isinstance(c, dict) and not c.get("off") for c in checks)), f"{p}.ci",
         "GitHub 검사 읽기(ci)와 로컬 검사 명령(checks)은 같이 쓸 수 없어요. 하나를 끄세요")


def _validate_repo_garden(p: str, rg, err: list[str]) -> None:
    if rg is None:
        return
    if not isinstance(rg, dict):
        err.append(f"{p}.garden: 객체여야 해요")
        return
    def need(ok, path, msg):
        _need(err, ok, path, msg)
    extra = set(rg) - gardener.GARDEN_KEYS
    need(not extra, f"{p}.garden", f"알 수 없는 키 {', '.join(sorted(extra))}")
    if "enabled" in rg:
        need(isinstance(rg["enabled"], bool), f"{p}.garden.enabled", "true 또는 false여야 해요")
    if "interval" in rg:
        need(rg["interval"] in gardener.GARDEN_INTERVALS, f"{p}.garden.interval",
             f"{', '.join(gardener.GARDEN_INTERVALS)} 중 하나여야 해요")
    if "max_prs" in rg:
        need(_int(rg["max_prs"], 1, 10), f"{p}.garden.max_prs", "1~10 사이 정수여야 해요")
    if "min_occurrences" in rg:
        need(_int(rg["min_occurrences"], 1, 20), f"{p}.garden.min_occurrences", "1~20 사이 정수여야 해요")
    if "min_merged_prs" in rg:
        need(_int(rg["min_merged_prs"], 0, 100), f"{p}.garden.min_merged_prs", "0~100 사이 정수여야 해요")
    if "scope" in rg:
        sc = rg["scope"]
        bad_sc = [x for x in sc if x not in gardener.GARDEN_SCOPES] if isinstance(sc, list) else ["?"]
        need(isinstance(sc, list) and sc and not bad_sc and len(set(sc)) == len(sc),
             f"{p}.garden.scope",
             f"{', '.join(gardener.GARDEN_SCOPES)} 중에서 하나 이상, 겹치지 않게 골라요")
    if "prose_audit" in rg:
        need(isinstance(rg["prose_audit"], bool), f"{p}.garden.prose_audit", "true 또는 false여야 해요")
    if "mode" in rg:
        need(rg["mode"] in gardener.GARDEN_MODES, f"{p}.garden.mode",
             f"{', '.join(gardener.GARDEN_MODES)} 중 하나여야 해요")


def _validate_repos(pm: dict, oldrepos: dict, work_tool: str | None, err: list[str], *, models_loader=None) -> None:
    def need(ok, path, msg):
        _need(err, ok, path, msg)
    for name, e in pm["repos"].items():
        p = f"repo.{name}"
        need(re.fullmatch(r"[A-Za-z0-9_.-]+", name) is not None, p, "레포 이름은 영문, 숫자, _ . - 만 써요")
        if not isinstance(e, dict):
            err.append(f"{p}: 객체여야 해요")
            continue
        need(_text(e.get("path")), f"{p}.path", "경로가 비어 있으면 안 돼요")
        if _text(e.get("path")):
            changed = (oldrepos.get(name) or {}).get("path") != e["path"]
            if changed and not Path(os.path.expanduser(e["path"])).is_dir():
                err.append(f"{p}.path: 폴더가 없어요 ({e['path']})")
        for k in ("setup", "worktree_base", "agent_instructions"):
            need(e.get(k) is None or isinstance(e[k], str), f"{p}.{k}", "문자열이어야 해요")
        need(e.get("auto_setup") in (None, True, False), f"{p}.auto_setup", "true/false여야 해요")
        dv = e.get("dev")
        if dv is not None and not isinstance(dv, dict):
            err.append(f"{p}.dev: {{cmd, port}} 객체여야 해요")
        elif dv:
            need(not set(dv) - {"cmd", "port"}, f"{p}.dev", f"알 수 없는 키 {', '.join(sorted(set(dv) - {'cmd', 'port'}))}")
            need(dv.get("cmd") is None or isinstance(dv["cmd"], str), f"{p}.dev.cmd", "문자열이어야 해요")
            need(dv.get("port") is None or (isinstance(dv["port"], int) and not isinstance(dv["port"], bool)
                                            and 1024 <= dv["port"] <= 65535), f"{p}.dev.port", "1024-65535 사이 숫자여야 해요")
        err.extend(_agent_conf_errors(f"{p}.agent", e.get("agent"), work_tool, models_loader=models_loader))
        need(e.get("github") is None or (isinstance(e["github"], str) and re.fullmatch(r"[\w.-]+/[\w.-]+", e["github"])),
             f"{p}.github", "owner/name 형식이어야 해요")
        need(e.get("description") is None or isinstance(e["description"], str), f"{p}.description", "문자열이어야 해요")
        dep = e.get("depends_on")
        if dep is not None and not (isinstance(dep, list) and all(isinstance(x, str) for x in dep)):
            err.append(f"{p}.depends_on: 레포 이름 목록이어야 해요")
        elif dep:
            known = pm["repos"]  # repos with a path and github (diff_queue reads github from there)
            for x in dep:
                need(x != name and x in known, f"{p}.depends_on", f"{x}: 자기 자신이 아닌, 레포 목록에 있는 레포여야 해요")
            need(len(set(dep)) == len(dep), f"{p}.depends_on", "같은 레포가 두 번 있어요")
        _validate_repo_checks(p, e, err)
        r = e.get("review")
        if r is not None:
            if not isinstance(r, dict) or set(r) - {"max_rework_rounds"}:
                err.append(f"{p}.review: {{max_rework_rounds}}만 쓸 수 있어요")
            elif r.get("max_rework_rounds") is not None:
                need(_int(r["max_rework_rounds"], 0, 20), f"{p}.review.max_rework_rounds", "0~20 사이 정수여야 해요 (비우면 전역 값)")
        _validate_repo_garden(p, e.get("garden"), err)


def _validate_deploy_repos(st: dict, err: list[str]) -> None:
    def need(ok, path, msg):
        _need(err, ok, path, msg)
    for name, d in st["deploy"]["repos"].items():
        p = f"repo.{name}.deploy"
        if not isinstance(d, dict):
            err.append(f"{p}: 객체여야 해요")
            continue
        extra = set(d) - DEPLOY_KEYS
        need(not extra, p, f"모르는 키 {sorted(extra)}")
        modes = d.get("modes", ["direct"])
        bad = [m for m in modes if m not in MODES] if isinstance(modes, list) else ["?"]
        need(isinstance(modes, list) and modes and not bad and len(set(modes)) == len(modes), f"{p}.modes",
             f"{', '.join(MODES)} 중에서 하나 이상, 겹치지 않게 골라요" + (f" (허용 안 됨: {', '.join(map(str, bad))})" if bad else ""))
        need(d.get("merge", "merge") in MERGES, f"{p}.merge", f"{' 또는 '.join(MERGES)}여야 해요")
        for k in ("train", "pr_into_staging"):
            need(isinstance(d.get(k, False), bool), f"{p}.{k}", "true/false여야 해요")
        sg = d.get("staging")
        if sg is not None:
            if isinstance(sg, dict):
                need(_text(sg.get("branch")), f"{p}.staging.branch", "브랜치 이름이 비어 있으면 안 돼요")
                need("pipeline" not in sg or _text(sg["pipeline"]), f"{p}.staging.pipeline", "비어 있으면 안 돼요 (없으면 빼요)")
                need(set(sg) <= {"branch", "pipeline"}, f"{p}.staging", "branch, pipeline만 쓸 수 있어요")
            else:
                err.append(f"{p}.staging: 객체여야 해요")
        need(sg or not (d.get("train") or d.get("pr_into_staging") or set(modes if isinstance(modes, list) else []) & {"staging", "promote", "all"}),
             f"{p}.staging", "staging/promote/all 모드나 train, pr_into_staging을 쓰려면 staging 브랜치가 필요해요")
        pr = d.get("prod")
        if isinstance(pr, dict):
            need(_text(pr.get("branch")), f"{p}.prod.branch", "브랜치 이름이 비어 있으면 안 돼요")
            for k in ("pipeline", "workflow"):
                need(k not in pr or _text(pr[k]), f"{p}.prod.{k}", "비어 있으면 안 돼요 (없으면 빼요)")
            need(pr.get("release", True) is True, f"{p}.prod.release", "true만 써요 (없으면 빼요)")
            need(len({"pipeline", "workflow", "release"} & set(pr)) <= 1, f"{p}.prod", "pipeline, workflow, release 중 하나만 써요")
            if "ecs" in pr:
                ecs = pr["ecs"]
                need(isinstance(ecs, dict) and _text(ecs.get("cluster")) and _text(ecs.get("service")), f"{p}.prod.ecs",
                     "cluster와 service가 필요해요")
            sm = pr.get("smoke", [])
            need(isinstance(sm, list) and all(isinstance(u, str) and re.match(r"https?://", u) for u in sm),
                 f"{p}.prod.smoke", "http(s) 주소 목록이어야 해요")
        else:
            err.append(f"{p}.prod: prod 브랜치가 필요해요")
        need(d.get("via") is None or _text(d["via"]), f"{p}.via", "브랜치 이름이 비어 있으면 안 돼요 (없으면 빼요)")
        need(d.get("version") is None or d["version"] in VERSIONS, f"{p}.version", f"{', '.join(VERSIONS)} 또는 없음")
        need("preview_label" not in d or _text(d["preview_label"]), f"{p}.preview_label", "비어 있으면 안 돼요 (없으면 빼요)")


def _validate_projects(pm: dict, old: dict | None, con, err: list[str]) -> None:
    def need(ok, path, msg):
        _need(err, ok, path, msg)
    seen, gids = set(), set()
    notion_configs = {}
    old_notion = {p["id"]: p["notion"] for p in (old or {}).get("project_map", {}).get("projects", [])
                  if p.get("notion")}
    for i, pj in enumerate(pm["projects"]):
        if not isinstance(pj, dict):
            err.append(f"project[{i}]: 객체여야 해요")
            continue
        pid, gid = str(pj.get("id") or ""), pj.get("asana_gid")
        p = f"project.{pid or i}"
        need(re.fullmatch(PROJECT_ID, pid) is not None and pid != migrations.UNSORTED, p,
             f"id는 영문 소문자, 숫자, - 로 40자 이내예요 ('{migrations.UNSORTED}'는 미분류용이라 못 써요)")
        need(pid not in seen, p, "같은 id의 프로젝트가 두 번 있어요")
        seen.add(pid)
        need(pj.get("source") in config_io.PROJECT_SOURCES, f"{p}.source", f"{', '.join(config_io.PROJECT_SOURCES)} 중 하나여야 해요")
        if pj.get("source") == "asana":
            need(re.fullmatch(r"\d+", str(gid or "")) is not None, f"{p}.asana_gid", "Asana 연결 프로젝트는 Asana 프로젝트 gid(숫자)가 필요해요")
            need(str(gid) not in gids, f"{p}.asana_gid", "같은 Asana 프로젝트가 두 프로젝트에 연결돼 있어요")
            gids.add(str(gid))
        else:
            need(not gid, f"{p}.asana_gid", "Asana 연결(source asana)일 때만 써요")
        if pj.get("source") == "notion":
            try:
                notion_tickets.validate(pj.get("notion"), con=con, previous=old_notion.get(pid))
            except notion.NotionError as e:
                err.append(f"{p}.notion: {e}")
            else:
                notion_configs[pid] = pj["notion"]
        else:
            need("notion" not in pj, f"{p}.notion", "Notion 연결 프로젝트에서만 써요")
        need(_text(pj.get("name")), f"{p}.name", "이름이 비어 있으면 안 돼요")
        rows = pj.get("repos") or []
        name = pj.get("name") or pid
        for rr in rows:
            need(rr.get("repo") in pm["repos"], f"repo.{rr.get('repo')}.links", f"{name}: 레포 목록에 없는 레포예요")
            need(_text(rr.get("role")), f"repo.{rr.get('repo')}.links", f"{name}: role이 비어 있으면 안 돼요")
        need(sum(1 for rr in rows if rr.get("default")) <= 1, f"{p}.repos", "기본 레포는 하나만 정할 수 있어요")
        rn = [rr.get("repo") for rr in rows]
        need(len(rn) == len(set(rn)), f"{p}.repos", "같은 레포가 두 번 연결돼 있어요")
    err.extend(notion_stages.mapping_errors(notion_configs, old_notion, con=con))


def validate(doc: dict, old: dict | None = None, *, con=None, models_loader=None) -> list[str]:
    """Problems with doc (empty = valid). Paths are checked on disk only where they are new or changed."""
    err: list[str] = []
    st, pm = doc["settings"], doc["project_map"]
    oldrepos = (old or {}).get("project_map", {}).get("repos", {})
    work_tool = _validate_global(st, pm, err, models_loader=models_loader)
    _validate_repos(pm, oldrepos, work_tool, err, models_loader=models_loader)
    _validate_deploy_repos(st, err)
    _validate_projects(pm, old, con, err)
    return err


def preview_agents(body) -> dict:
    """Resolve just the agent settings in a dashboard draft, without saving it or invoking a CLI."""
    if not isinstance(body, dict) or body.get("agent") not in AGENTS:
        raise ConfigError(["기본 도구를 확인하세요"])
    cards, repo = body.get("agents"), body.get("repo_agent")
    if not isinstance(cards, dict) or not cards.keys() <= set(AGENT_ROLES):
        raise ConfigError(["전역 역할 카드를 확인하세요"])

    st = {"agent": body["agent"], "agents": cards}
    # GET /api/config/agent-models loads the catalog for the editor. Use that cache so typing never launches a CLI.
    with _models_lock:
        models = {"codex": copy.deepcopy(_models_cache["codex"])}
    errors = []
    for role, card in cards.items():
        errors.extend(_agent_conf_errors(
            f"global.agents.{role}",
            card,
            st["agent"],
            models=models,
            allow_pool=role in AGENT_POOL_ROLES,
        ))
    if errors:
        raise ConfigError(errors)
    work_tool = resolve_with_sources(None, "work", st)[0]["tool"]
    errors = _agent_conf_errors("repo.agent", repo, work_tool, models=models)
    if errors:
        raise ConfigError(errors)

    roles = ("work",) if "repo_agent" in body else AGENT_ROLES
    result = {}
    for role in roles:
        values, sources = resolve_with_sources(repo, role, st)
        if values["tool"] == "agy" and not values["effort"]:
            if pinned := antigravity.pinned_effort(values["model"]):
                values["effort"], sources["effort"] = pinned, "model"
        entry: dict = {"values": values, "sources": sources}
        candidates = pool_candidates(repo, role, st)
        if candidates:
            pool_out = []
            for item in candidates:
                effort = item["effort"]
                effort_source = "pool" if effort else "cli"
                if item["tool"] == "agy" and not effort:
                    if pinned := antigravity.pinned_effort(item["model"]):
                        effort, effort_source = pinned, "model"
                resolved_item = {
                    **item,
                    "effort": effort,
                    "effort_source": effort_source,
                }
                resolved_item["label"] = format_agent(resolved_item)
                pool_out.append(resolved_item)
            entry["mode"] = "pool"
            entry["pool"] = pool_out
        result[role] = entry
    return result
