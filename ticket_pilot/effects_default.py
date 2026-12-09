"""Default production Effects bundle wiring live system/network implementations."""
from __future__ import annotations

from .effects import Effects, SystemClock, active_effects
from .integrations.asana import DefaultAsanaClient
from .integrations.github import DefaultGitHubClient
from .notion import DefaultNotionClient
from .proc import DefaultGitClient
from .runner import DefaultAgentProcessManager

__all__ = ["default_effects", "resolve_effects"]


def default_effects() -> Effects:
    """Construct the default Effects bundle backed by live OS, Git, GitHub, Asana, Notion, and runner."""
    return Effects(
        clock=SystemClock(),
        git=DefaultGitClient(),
        github=DefaultGitHubClient(),
        asana=DefaultAsanaClient(),
        notion=DefaultNotionClient(),
        agent=DefaultAgentProcessManager(),
        deterministic=False,
    )


def resolve_effects(effects: Effects | None = None) -> Effects:
    """Return `effects`, the active context's Effects, or a newly constructed default_effects()."""
    if effects is not None:
        return effects
    active = active_effects()
    if active is not None:
        return active
    return default_effects()
