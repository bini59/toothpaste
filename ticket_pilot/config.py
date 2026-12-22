"""Settings editing (TP-49): scopes and paths, validation, history, backups, export/import, base-branch check trials.

core.py stores and reads the settings (config_* tables, settings()/repo_rules()/project_map() with code defaults);
this module is the public facade over config_schema, config_validation, config_store, and config_trials.
Every change goes through save(): validate -> write -> settings_history -> backup.

Scopes (CLI paths and POST /api/config):
  global            settings.json top level (deploy without its repos) + hidden_projects
  repo.<name>       path, github, description, setup, worktree_base, dev, depends_on, checks, ci,
                    review, deploy, links (the projects it belongs to)
  project.<id>      a project (TP-91): name, source (asana | github | notion | none), asana_gid or notion filters, repos
                    [{repo, role, default}], confidence / note. Its repos can also be edited through repo.<name>.links
Export / import / backups use the old file shapes: {"settings": <settings.json>, "project_map": <project_map.json>}.
"""
from __future__ import annotations

from pathlib import Path
import shutil  # noqa: F401  re-exported for tests patching config.shutil.which

from . import config_schema, config_store, config_trials, config_validation
from .config_schema import (  # noqa: F401
    AGENT_EFFORTS,
    AGENT_KEYS,
    AGENT_MODES,
    AGENT_POOL_ROLES,
    AGENT_ROLE_KEYS,
    AGENT_ROLES,
    AGENTS,
    CHECK_KEYS,
    CLAUDE_MODEL_ALIASES,
    CLAUDE_MODELS,
    DEFAULT_MAP,
    DEFAULT_SETTINGS,
    DEPLOY_KEYS,
    MERGES,
    MODELS_TTL_S,
    MODES,
    NOTIFICATION_PRIORITIES,
    PROJECT_ID,
    PROJECT_SOURCES,
    READ_ONLY,
    REPO_INFO,
    REPO_KEYS,
    UNSORTED,
    VERSIONS,
    ConfigError,
    _models_cache,
    _models_lock,
    claude_models,
    clear_models_cache,
    codex_models,
)
from .config_store import (  # noqa: F401
    _flat,
    _read_doc,
    _scope_of,
    _set_links,
    _walk,
    apply,
    backup_dir,
    changes,
    current,
    global_view,
    project_view,
    repo_names,
    repo_view,
    scope_value,
    view,
)
from .config_trials import (  # noqa: F401
    _alive,
    base_ref,
    canary_status,
    check_runs,
    dry_run_config_change,
    is_canary_repo,
    plan_canary_rollout,
    plan_check_run,
    promote_canary_rollout,
    rollback_canary_rollout,
    start_canary_rollout,
)
from .config_validation import _int, _num, _text, preview_agents  # noqa: F401
from .runtime import ROOT  # noqa: F401
from .storage.db import db  # noqa: F401
from .storage.records import event, now  # noqa: F401
from .storage.settings_backup import BACKUP_KEEP  # noqa: F401


def agent_models(*, refresh: bool = False) -> dict:
    """Model choices per agent tool for the 설정 page (id, name, efforts, default_effort)."""
    return config_schema.agent_models(refresh=refresh, codex_loader=codex_models, claude_loader=claude_models)


def agent_models_state(*, refresh: bool = False) -> dict:
    """Full agent model catalog for GET /api/config/agent-models (TTL-cached; refresh=True bypasses cache)."""
    return config_schema.agent_models_state(refresh=refresh, models_loader=agent_models)


def _agent_conf_errors(path, ag, inherit, *, models=None) -> list[str]:
    return config_validation._agent_conf_errors(path, ag, inherit, models=models, models_loader=agent_models)


def validate(doc: dict, old: dict | None = None, *, con=None) -> list[str]:
    """Problems with doc (empty = valid). Paths are checked on disk only where they are new or changed."""
    return config_validation.validate(doc, old, con=con, models_loader=agent_models)


def backup(con) -> Path:
    """data/backups/config-<UTC time>.json (export shape); keeps the newest BACKUP_KEEP."""
    return config_store.backup(con, backup_dir_fn=backup_dir, keep=BACKUP_KEEP)


def save(con, new: dict, actor: str, note: str | None = None, *, old=None) -> list[dict]:
    """Validate and store new (a full doc); record each changed key and back up. Returns the changes.
    Running work is not touched: the next tick (and the dashboard within CONFIG_TTL_S) reads the new values."""
    return config_store.save(con, new, actor, note, old=old, validate_fn=validate, backup_fn=backup)


def get(path: str = "") -> object:
    return config_store.get(path, db_fn=db)


def set_path(path: str, value, actor: str = "cli", dry_run: bool = False) -> list[dict]:
    """tp config set global.max_active_runs 4 / repo.<name>.deploy.staging.branch '"staging"'."""
    return config_store.set_path(path, value, actor=actor, dry_run=dry_run, db_fn=db, update_fn=update)


def update(scope: str, value, actor: str, dry_run: bool = False, create: bool = False, dashboard: bool = False) -> list[dict]:
    """Replace one scope (global | repo.<name> | project.<id>) with value; validated, recorded, backed up.
    dry_run: validate and return the changes only (the dashboard's confirm step).
    create: a new repo or project only (프로젝트 추가), an existing one is refused instead of replaced."""
    return config_store.update(
        scope, value, actor, dry_run=dry_run, create=create, dashboard=dashboard, update_many_fn=update_many
    )


def update_many(items: list, actor: str, dry_run: bool = False, dashboard: bool = False) -> list[dict]:
    """update() for several scopes, applied in order and saved (or dry-run) as one change: the 프로젝트 추가 wizard
    creates its new repos and the project that lists them together (TP-93).
    dashboard: the 설정 page (READ_ONLY keys refused); since TP-152 its actor is a person, not the word dashboard."""
    return config_store.update_many(
        items, actor, dry_run=dry_run, dashboard=dashboard, db_fn=db, validate_fn=validate, save_fn=save
    )


def import_doc(doc: dict, actor: str = "import", dry_run: bool = False) -> list[dict]:
    """Replace the settings with an export / backup ({"settings", "project_map"}); a bare settings.json or
    project_map.json replaces only its half."""
    return config_store.import_doc(doc, actor=actor, dry_run=dry_run, db_fn=db, validate_fn=validate, save_fn=save)


def import_file(path: str, actor: str = "import") -> list[dict]:
    return config_store.import_file(path, actor=actor, import_doc_fn=import_doc)


def export(path: str | None = None) -> dict:
    return config_store.export(path, db_fn=db)


def history(scope: str | list[str] | tuple[str, ...] | None = None, limit: int = 300, con=None) -> list[dict]:
    """Newest first; scope = global, a repo name or project:<id> (or a sequence of scopes)."""
    return config_store.history(scope, limit, con, db_fn=db)


def start_check_run(repo: str) -> int:
    """Run the saved checks of repo on its base branch in the background (tp check --repo --ref --record)."""
    return config_trials.start_check_run(repo, db_fn=db, base_ref_fn=base_ref)


def record_check_run(rid: int, repo: str, ref: str):
    """Body of the detached trial: fetch the base branch, run the checks (checks.baseline), store the result."""
    return config_trials.record_check_run(rid, repo, ref, db_fn=db)


def trial_log(rid: int, name: str | None = None) -> str | None:
    """Log of a trial run (one check's log, or the run's own output); only files under data/checks are served."""
    return config_trials.trial_log(rid, name, db_fn=db)


def repo_info(repo: str) -> dict | None:
    """Filesystem and git base_ref metadata for a single configured repo."""
    return config_trials.repo_info(repo, db_fn=db, base_ref_fn=base_ref)


def api_state() -> dict:
    return config_trials.api_state(db_fn=db, backup_dir_fn=backup_dir)
