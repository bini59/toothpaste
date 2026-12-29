"""Defaults, schema constants, ConfigError, and agent model catalog/cache."""
from __future__ import annotations

import copy
import json
import math
import os
import shutil
import subprocess
import threading
import time
from pathlib import Path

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
STALL_KEYS = frozenset({"enabled", "idle_min", "tool_min", "repeat_count"})
STALL_MIN_MAX = 1440
STALL_REPEAT_MAX = 100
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
# Fallback aliases when Claude Code's local model-catalog cache is absent or unreadable.
CLAUDE_MODELS = [{"id": "opus", "name": "Opus (최신)"}, {"id": "sonnet", "name": "Sonnet (최신)"},
                 {"id": "fable", "name": "Fable (최신)"}, {"id": "haiku", "name": "Haiku (최신)"}]
CLAUDE_MODEL_ALIASES = frozenset(m["id"] for m in CLAUDE_MODELS)
MODELS_TTL_S = 600
_models_lock = threading.Lock()
_models_cache: dict = {"at": 0.0, "codex": [], "claude_at": 0.0, "claude_dir": "", "claude": []}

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
    """Clear the cached codex and claude model catalogs."""
    with _models_lock:
        _models_cache.update(at=0.0, codex=[], claude_at=0.0, claude_dir="", claude=[])


def _fallback_claude_models() -> list[dict]:
    return [m | {"efforts": list(AGENT_EFFORTS["claude"]), "default_effort": None} for m in CLAUDE_MODELS]


def _parse_fetched_at(data: dict) -> float:
    raw = data.get("fetchedAt")
    if isinstance(raw, (int, float)) and not isinstance(raw, bool):
        val = float(raw)
        return val if math.isfinite(val) else -1.0
    if isinstance(raw, str):
        try:
            val = float(raw)
        except ValueError:
            return -1.0
        return val if math.isfinite(val) else -1.0
    return -1.0


def _parse_claude_catalog(config: dict) -> list[dict]:
    raw_models = config.get("models")
    if not isinstance(raw_models, list):
        return []
    main_models: list[dict] = []
    overflow_models: list[dict] = []
    seen_ids: set[str] = set()
    by_id: dict[str, dict] = {}
    first_by_family_main: dict[str, dict] = {}
    first_by_family_any: dict[str, dict] = {}

    parsed: list[tuple[int, int, str, str, dict]] = []
    for idx, item in enumerate(raw_models):
        if not isinstance(item, dict):
            continue
        raw_id = item.get("id")
        if not isinstance(raw_id, str) or not (mid := raw_id.strip()):
            continue
        raw_name = item.get("name")
        name = raw_name.strip() if isinstance(raw_name, str) and raw_name.strip() else mid
        raw_section = item.get("section")
        section = raw_section if isinstance(raw_section, str) else ""
        raw_runtime = item.get("runtime")
        runtime = raw_runtime if isinstance(raw_runtime, dict) else {}
        raw_family = runtime.get("family")
        family = raw_family.strip().lower() if isinstance(raw_family, str) and raw_family.strip() else ""
        raw_efforts = runtime.get("effort_levels")
        efforts = (
            [e for e in raw_efforts if isinstance(e, str) and e]
            if isinstance(raw_efforts, list)
            else []
        )
        if not efforts:
            efforts = list(AGENT_EFFORTS["claude"])
        raw_default = runtime.get("default_effort")
        default_effort = raw_default if isinstance(raw_default, str) and raw_default in efforts else None
        entry = {"id": mid, "name": name, "efforts": efforts, "default_effort": default_effort}
        parsed.append((0 if section == "main" else 1, idx, section, family, entry))

    parsed.sort(key=lambda row: (row[0], row[1]))
    for rank, _, section, family, entry in parsed:
        mid = entry["id"]
        if mid in seen_ids:
            continue
        seen_ids.add(mid)
        by_id[mid] = entry
        if family:
            if section == "main":
                first_by_family_main.setdefault(family, entry)
            first_by_family_any.setdefault(family, entry)
        if rank == 0:
            main_models.append(entry)
        else:
            overflow_models.append(entry)

    if not by_id:
        return []

    raw_alias_targets = config.get("provider_alias_targets")
    alias_targets = raw_alias_targets if isinstance(raw_alias_targets, dict) else {}
    alias_entries: list[dict] = []
    for base in CLAUDE_MODELS:
        alias_id = base["id"]
        if alias_id in seen_ids:
            continue
        target = None
        target_info = alias_targets.get(alias_id)
        if isinstance(target_info, dict):
            default_id = target_info.get("default")
            if isinstance(default_id, str) and default_id in by_id:
                target = by_id[default_id]
        if target is None:
            target = first_by_family_main.get(alias_id) or first_by_family_any.get(alias_id)
        if target is not None:
            target_name = target["name"]
            prefix = base["name"].removesuffix(" (최신)").strip() or alias_id.capitalize()
            suffix = (
                target_name[len(alias_id) + 1:].strip()
                if target_name.lower().startswith(f"{alias_id} ")
                else target_name
            )
            alias_name = f"{prefix} (최신 · {suffix})" if suffix else base["name"]
            alias_entries.append({
                "id": alias_id,
                "name": alias_name,
                "efforts": list(target["efforts"]),
                "default_effort": target["default_effort"],
            })
        else:
            alias_entries.append(base | {"efforts": list(AGENT_EFFORTS["claude"]), "default_effort": None})
        seen_ids.add(alias_id)

    return [*main_models, *alias_entries, *overflow_models]


def claude_models(*, refresh: bool = False) -> list[dict]:
    """Models from Claude Code's local model-catalog cache (`*-cc.json`, excluding `.badges.json`).

    Respects `CLAUDE_CONFIG_DIR`, picks the newest valid `fetchedAt` entry, orders `main` models before
    family-matched aliases and `overflow` models, and falls back to `CLAUDE_MODELS` when unavailable.
    """
    config_dir = Path(os.environ.get("CLAUDE_CONFIG_DIR") or Path.home() / ".claude")
    catalog_dir = config_dir / "cache" / "model-catalog"
    cache_key = str(catalog_dir)
    with _models_lock:
        if (
            not refresh
            and _models_cache["claude_dir"] == cache_key
            and time.time() - _models_cache["claude_at"] < MODELS_TTL_S
        ):
            return copy.deepcopy(_models_cache["claude"])
        candidates: list[tuple[float, float, list[dict]]] = []
        try:
            paths = sorted(catalog_dir.glob("*-cc.json"))
        except OSError:
            paths = []
        for path in paths:
            if path.name.endswith(".badges.json") or not path.is_file():
                continue
            try:
                data = json.loads(path.read_text(encoding="utf-8"))
                mtime = path.stat().st_mtime
            except (OSError, ValueError):
                continue
            if not isinstance(data, dict):
                continue
            catalog = data.get("catalog")
            cfg = catalog.get("config") if isinstance(catalog, dict) else None
            if not isinstance(cfg, dict):
                continue
            parsed = _parse_claude_catalog(cfg)
            if parsed:
                candidates.append((_parse_fetched_at(data), mtime, parsed))
        if candidates:
            candidates.sort(key=lambda item: (item[0], item[1]), reverse=True)
            out = candidates[0][2]
        else:
            out = _fallback_claude_models()
        _models_cache.update(claude_at=time.time(), claude_dir=cache_key, claude=out)
        return copy.deepcopy(out)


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


def agent_models(*, refresh: bool = False, codex_loader=None, claude_loader=None) -> dict:
    """Model choices per agent tool for the 설정 page (id, name, efforts, default_effort)."""
    cx_loader = codex_models if codex_loader is None else codex_loader
    cl_loader = claude_models if claude_loader is None else claude_loader
    return {"codex": cx_loader(refresh=refresh), "claude": cl_loader(refresh=refresh)}


def agent_models_state(*, refresh: bool = False, models_loader=None) -> dict:
    """Full agent model catalog for GET /api/config/agent-models (TTL-cached; refresh=True bypasses cache)."""
    exe = shutil.which("agy", path=agent_path())
    agy = antigravity.account(exe, refresh=refresh) if exe else {"models": [], "neon_reason": None}
    loader = agent_models if models_loader is None else models_loader
    models = {**loader(refresh=refresh), "agy": agy["models"]}
    return {"agent_models": models, "agy_neon_reason": agy.get("neon_reason")}
