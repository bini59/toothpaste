"""Defaults, schema constants, ConfigError, and agent model catalog/cache."""
from __future__ import annotations

import copy
import json
import shutil
import subprocess
import threading
import time

from . import antigravity
from .agent_env import agent_path
from .storage import config_io
from .storage import migrations
from .storage import records
from .storage.settings_backup import BACKUP_KEEP  # noqa: F401

DEFAULT_SETTINGS = config_io.DEFAULT_SETTINGS
DEFAULT_MAP = config_io.DEFAULT_MAP
PROJECT_SOURCES = config_io.PROJECT_SOURCES
UNSORTED = migrations.UNSORTED
AGENT_MAX_TOOL_CALLS_MAX = 10_000
AGENT_MAX_TOKENS_MAX = 1_000_000_000
REVIEW_MAX_PARALLEL_MAX = 8
AGENT_FALLBACK_KEYS = frozenset({"enabled", "order", "utilization_threshold", "cooldown_minutes"})
AGENT_FALLBACK_THRESHOLD_MIN = 50
AGENT_FALLBACK_THRESHOLD_MAX = 100
AGENT_FALLBACK_COOLDOWN_MIN = 5
AGENT_FALLBACK_COOLDOWN_MAX = 720

MODES = ("staging", "direct", "promote", "all")
MERGES = ("merge", "squash")
VERSIONS = ("npm-patch",)
NOTIFICATION_PRIORITIES = records.NOTIFICATION_PRIORITIES
AGENTS = ("codex", "claude", "agy")
# reasoning effort per agent CLI: claude --effort accepts these; codex models list theirs in `codex debug models`
# (this is the union; a catalog model only takes its own levels, see agent_models)
AGENT_EFFORTS: dict[str, tuple[str, ...]] = {
    "codex": ("low", "medium", "high", "xhigh", "max", "ultra"),
    "claude": ("low", "medium", "high", "xhigh", "max"),
    "agy": ("low", "medium", "high", "xhigh", "max"),
}
AGENT_KEYS = {"tool", "model", "effort", "ultracode"}
AGENT_MODES = config_io.AGENT_MODES
AGENT_POOL_ROLES = config_io.AGENT_POOL_ROLES
AGENT_ROLE_KEYS = AGENT_KEYS | {"mode", "pool"}
AGENT_ROLES = ("work", "review", "check", "chat")  # global.agents cards (runner.resolve role)
# claude has no model list command (and tp must not use its OAuth token): the aliases `claude --model` takes
CLAUDE_MODELS = [{"id": "opus", "name": "Opus (최신)"}, {"id": "sonnet", "name": "Sonnet (최신)"},
                 {"id": "fable", "name": "Fable (최신)"}, {"id": "haiku", "name": "Haiku (최신)"}]
MODELS_TTL_S = 600
_models_lock = threading.Lock()
_models_cache: dict = {"at": 0.0, "codex": []}

# need a dashboard restart: shown read-only on the 설정 page (the CLI can still change them)
READ_ONLY = ("dashboard_port", "asana_keychain_service")
# setup: shell script run in each new ticket worktree before the agent (runner.launch); worktree_base: branch new
# ticket worktrees start from when the repo has no feature base (runner.worktree_base)
# agent: {tool, model, effort, ultracode} for this repo's ticket agents (runner.resolve); empty = global agent / CLI config
# auto_setup: false turns off the automatic worktree prep (.env copy + pnpm/yarn/npm install) for this repo
# dev: {cmd, port} for the 마일스톤 page's dev server (devserver.py); empty = package.json script / framework default
# depends_on: repos whose production may need this repo's staging change first (diffs.diff_queue -> the diff reviewer)
REPO_INFO = ("path", "github", "description", "setup", "worktree_base", "agent", "agent_instructions",
             "auto_setup", "dev", "depends_on", "garden")
REPO_KEYS = ("checks", "ci", "review", "deploy", "links")
DEPLOY_KEYS = {"modes", "merge", "train", "staging", "prod", "via", "version", "pr_into_staging", "preview_label",
               "retarget_since", "_note", "_comment"}
CHECK_KEYS = {"name", "cmd", "dir", "off", "reason"}
PROJECT_ID = r"[a-z0-9][a-z0-9-]{0,39}"


class ConfigError(SystemExit):
    """Invalid settings: nothing was saved. .errors = one line per problem."""

    def __init__(self, errors: list[str]):
        self.errors = errors
        super().__init__("설정이 올바르지 않아요: " + "; ".join(errors))


def clear_models_cache() -> None:
    """Clear the cached codex model catalog."""
    with _models_lock:
        _models_cache.update(at=0.0, codex=[])


def codex_models(*, refresh: bool = False) -> list[dict]:
    """Models the codex CLI lists for this login (`codex debug models`, visibility "list"), best first, each with its
    reasoning levels. Cached for MODELS_TTL_S; [] when codex is missing or fails (the page falls back to typing)."""
    with _models_lock:
        if not refresh and time.time() - _models_cache["at"] < MODELS_TTL_S:
            return copy.deepcopy(_models_cache["codex"])
        out = []
        try:
            p = subprocess.run(["codex", "debug", "models"], capture_output=True, text=True, timeout=30)
            for m in json.loads(p.stdout).get("models", []):
                if m.get("visibility") != "list" or not m.get("slug"):
                    continue
                out.append({"id": m["slug"], "name": m.get("display_name") or m["slug"], "priority": m.get("priority") or 0,
                            "efforts": [e.get("effort") for e in m.get("supported_reasoning_levels") or [] if e.get("effort")],
                            "default_effort": m.get("default_reasoning_level")})
            out.sort(key=lambda m: -m["priority"])
        except (OSError, ValueError, subprocess.TimeoutExpired, AttributeError):
            out = []
        _models_cache.update(at=time.time(), codex=out)
        return copy.deepcopy(out)


def agent_models(*, refresh: bool = False, codex_loader=None) -> dict:
    """Model choices per agent tool for the 설정 page (id, name, efforts, default_effort)."""
    claude = [m | {"efforts": list(AGENT_EFFORTS["claude"]), "default_effort": None} for m in CLAUDE_MODELS]
    loader = codex_models if codex_loader is None else codex_loader
    return {"codex": loader(refresh=refresh), "claude": claude}


def agent_models_state(*, refresh: bool = False, models_loader=None) -> dict:
    """Full agent model catalog for GET /api/config/agent-models (TTL-cached; refresh=True bypasses cache)."""
    exe = shutil.which("agy", path=agent_path())
    agy = antigravity.account(exe, refresh=refresh) if exe else {"models": [], "neon_reason": None}
    loader = agent_models if models_loader is None else models_loader
    models = {**loader(refresh=refresh), "agy": agy["models"]}
    return {"agent_models": models, "agy_neon_reason": agy.get("neon_reason")}
