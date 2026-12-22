"""Agent binary PATH resolution and settings hierarchy (repo > role card > global)."""
from __future__ import annotations

import os
from collections.abc import Mapping
from pathlib import Path
from typing import Any, cast

from .config_runtime import settings
from .storage.config_io import AGENT_POOL_ROLES

# role of each automation's AI step (automation.AUTOMATIONS ids) for the agents.<role> setting (TP-168)
AUTOMATION_ROLES: dict[str, str] = {
    "dispatch": "check",
    "review": "review",
    "diff": "check",
    "cleanup": "check",
    "gardener": "check",
}


def node_bin() -> str | None:
    """bin dir of nvm's default node. nvm loads only in interactive zsh (~/.zshrc), so launchd processes and the
    agents' `zsh -lc` commands would not find node, pnpm or yarn from it."""
    nvm = Path(os.environ.get("NVM_DIR") or Path.home() / ".nvm")
    try:
        want = (nvm / "alias" / "default").read_text().strip().lstrip("v")
    except OSError:
        return None
    vers = sorted(
        (p for p in (nvm / "versions" / "node").glob("v*") if p.name[1:].startswith(want)),
        key=lambda p: [int(x) if x.isdigit() else 0 for x in p.name[1:].split(".")],
    )
    return str(vers[-1] / "bin") if vers else None


def agent_path() -> str:
    nb = node_bin()
    paths = os.environ.get("PATH", "").split(os.pathsep)
    local = str(Path.home() / ".local" / "bin")  # the Antigravity installer uses this on host and Docker
    if local not in paths:
        paths.append(local)
    if nb and nb not in paths:
        paths.insert(0, nb)
    return os.pathsep.join(paths)


def _role_card(role: str, st: Mapping[str, Any]) -> Mapping[str, Any]:
    agents_map = st.get("agents")
    if not isinstance(agents_map, Mapping):
        return {}
    card = cast(Mapping[str, Any], agents_map).get(role)
    return cast(Mapping[str, Any], card) if isinstance(card, Mapping) else {}


def normalize_pool_item(item: Mapping[str, Any]) -> dict[str, Any]:
    """Normalize a pool entry into canonical {tool, model, effort, ultracode}."""
    tool_raw = item.get("tool")
    tool = tool_raw if isinstance(tool_raw, str) and tool_raw else None
    model_raw = item.get("model")
    model = model_raw if isinstance(model_raw, str) and model_raw else None
    effort_raw = item.get("effort")
    effort = effort_raw if isinstance(effort_raw, str) and effort_raw else None
    ultracode = bool(item.get("ultracode")) and tool == "claude"
    return {
        "tool": tool,
        "model": model,
        "effort": effort,
        "ultracode": ultracode,
    }


def pool_candidates(
    conf: Mapping[str, Any] | None,
    role: str,
    st: Mapping[str, Any] | None = None,
) -> list[dict[str, Any]]:
    """Return normalized pool candidates when role is in pool mode with no non-empty override; else []."""
    if role not in AGENT_POOL_ROLES:
        return []
    if conf and any(conf.values()):
        return []
    eff_st = settings() if st is None else st
    card = _role_card(role, eff_st)
    if card.get("mode") != "pool":
        return []
    raw_pool = card.get("pool")
    if not isinstance(raw_pool, list):
        return []
    out: list[dict[str, Any]] = []
    for item in cast(list[Any], raw_pool):
        if isinstance(item, Mapping):
            norm = normalize_pool_item(cast(Mapping[str, Any], item))
            if norm["tool"] is not None:
                out.append(norm)
    return out


def format_agent(a: Mapping[str, Any]) -> str:
    """Format agent settings as a compact label, e.g. 'claude opus/high ultracode' or 'codex'."""
    extra = "/".join(str(x) for x in (a.get("model"), a.get("effort")) if x)
    return " ".join(str(x) for x in (a.get("tool"), extra, "ultracode" if a.get("ultracode") else "") if x)


def resolve_with_sources(conf: Mapping[str, Any] | None, role: str, st: Mapping[str, Any]) -> tuple[dict[str, Any], dict[str, str]]:
    """Resolve an explicit settings snapshot and identify the origin of each launch setting.

    In pool mode, callers that need random selection should consult pool_candidates() first;
    this function stays deterministic by resolving the card's single-model fields or global.agent."""
    card = _role_card(role, st)
    source = "repo" if conf and any(conf.values()) else "role"
    selected: Mapping[str, Any] = card if source == "role" or conf is None else conf
    tool: Any = selected.get("tool")
    if tool:
        tool_source = source
    elif card_tool := card.get("tool"):
        tool, tool_source = card_tool, "role"
    else:
        tool, tool_source = st["agent"], "global"
    model: Any = selected.get("model") or None
    effort: Any = selected.get("effort") or None
    ultracode_val: Any = selected.get("ultracode")
    values: dict[str, Any] = {
        "tool": tool,
        "model": model,
        "effort": effort,
        "ultracode": bool(ultracode_val) and tool == "claude",
    }
    sources = {key: source if values[key] else "cli" for key in ("model", "effort", "ultracode")}
    return values, {"tool": tool_source, **sources}


def resolve(conf: Mapping[str, Any] | None, role: str = "work") -> dict[str, Any]:
    """Agent settings {tool, model, effort, ultracode}: explicit override (repo.<name>.agent for ticket work,
    or conversation agent for project chat) > the role card (global agents.<role>: work | review | check | chat)
    > the global agent tool. The first non-empty one gives model/effort/ultracode as a whole; an empty tool there
    falls back to the role card's tool, then the global agent (the 설정 page offers the models of that tool).
    Empty model/effort = the CLI's own config."""
    return resolve_with_sources(conf, role, settings())[0]


def describe(conf: Mapping[str, Any] | None, role: str = "work") -> str:
    """e.g. "claude opus/high ultracode", "codex" (for events and logs)."""
    return format_agent(resolve(conf, role))
