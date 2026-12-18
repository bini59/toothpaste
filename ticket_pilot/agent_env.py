"""Agent binary PATH resolution and settings hierarchy (repo > role card > global)."""
from __future__ import annotations

import os
from collections.abc import Mapping
from pathlib import Path
from typing import Any, cast

from .config_runtime import settings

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


def resolve_with_sources(conf: Mapping[str, Any] | None, role: str, st: Mapping[str, Any]) -> tuple[dict[str, Any], dict[str, str]]:
    """Resolve an explicit settings snapshot and identify the origin of each launch setting."""
    agents_map = st.get("agents")
    card: dict[str, Any] = cast(dict[str, Any], cast(Mapping[str, Any], agents_map).get(role) or {}) if isinstance(agents_map, Mapping) else {}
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
    a = resolve(conf, role)
    extra = "/".join(str(x) for x in (a["model"], a["effort"]) if x)
    return " ".join(str(x) for x in (a["tool"], extra, "ultracode" if a["ultracode"] else "") if x)
