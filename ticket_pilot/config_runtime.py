"""Runtime cached config readers and derived repo/project rule helpers."""
from __future__ import annotations

import json
import os
import sqlite3
import threading
import time
from typing import Any, cast

from . import runtime
from .storage import config_io
from .storage import db as storage_db


def _config_con() -> sqlite3.Connection:
    return storage_db.db()


def config() -> dict[str, Any]:
    """Effective settings ({"settings", "project_map"}), cached for CONFIG_TTL_S."""
    t = time.monotonic()
    db_key = (os.getpid(), str(runtime.DB_PATH))

    def _load() -> dict[str, Any]:
        con = _config_con()
        try:
            return config_io.effective_config(config_io.read_config(con))
        finally:
            if threading.current_thread() is not threading.main_thread():
                con.close()  # db() opens a fresh connection per call outside the main thread

    return config_io.cached_config(db_key, t, _load)


def settings() -> dict[str, Any]:
    return cast(dict[str, Any], json.loads(json.dumps(config()["settings"])))  # callers may mutate their copy


def agent_fallback_config(st: dict[str, Any] | None = None) -> dict[str, Any]:
    """Return the effective global.agent_fallback settings block."""
    src = settings() if st is None else st
    raw = src.get("agent_fallback")
    defaults = cast(dict[str, Any], config_io.DEFAULT_SETTINGS["agent_fallback"])
    if not isinstance(raw, dict):
        return cast(dict[str, Any], json.loads(json.dumps(defaults)))
    raw_d = cast(dict[str, Any], raw)
    order_raw = raw_d.get("order")
    default_order = cast(list[str], defaults["order"])
    order: list[str] = [str(x) for x in cast(list[Any], order_raw)] if isinstance(order_raw, list) else list(default_order)
    return {
        "enabled": bool(raw_d.get("enabled", defaults["enabled"])),
        "order": order,
        "utilization_threshold": int(raw_d.get("utilization_threshold", defaults["utilization_threshold"])),
        "cooldown_minutes": int(raw_d.get("cooldown_minutes", defaults["cooldown_minutes"])),
    }


def repo_rules(name: str | None = None, *, config: dict[str, Any] | None = None) -> Any:
    """Per-repo deploy rules (settings -> deploy.repos, see `tp config get global`), normalized.

    staging: {branch, pipeline} or None   prod: {branch, pipeline|workflow|release, ecs?, smoke?}
    via: branch between staging and prod (e.g. main) or None; target = via or prod.branch (where ticket code lands first)
    """
    out: dict[str, dict[str, Any]] = {}
    st = settings() if config is None else config["settings"]
    for n, r in cast(dict[str, dict[str, Any]], st.get("deploy", {}).get("repos", {})).items():
        r = dict(r)
        r.setdefault("staging", None)
        r.setdefault("via", None)
        r.setdefault("merge", "merge")
        r.setdefault("modes", ["direct"])
        r.setdefault("train", False)
        r["target"] = r["via"] or r["prod"]["branch"]
        out[n] = r
    return out.get(name) if name is not None else out


def train_repos() -> list[str]:
    return [n for n, r in cast(dict[str, dict[str, Any]], repo_rules()).items() if r["train"]]


def feature_base(repo: str | None, *, rules: dict[str, Any] | None = None) -> str | None:
    """Branch ticket worktrees branch from and ticket PRs target, or None for the GitHub default branch.
    Train repos always use their staging branch; other repos opt in with `pr_into_staging: true` (e.g. main + dev)."""
    rr: dict[str, Any] | None = (repo_rules(repo) if rules is None else rules.get(repo)) if repo else None
    if not rr or not rr["staging"] or not (rr["train"] or rr.get("pr_into_staging")):
        return None
    return cast(str, rr["staging"]["branch"])


def project_map() -> dict[str, Any]:
    """{"repos": {name: {path, github, description, checks?, ci?, review?}}, "projects": [...],
    "hidden_projects": {gid: name}}: the old config/project_map.json shape, read from the DB."""
    return cast(dict[str, Any], json.loads(json.dumps(config()["project_map"])))


def default_repo(project: dict[str, Any]) -> str | None:
    links = cast(list[dict[str, Any]], project.get("repos") or [])
    return next((cast(str, r["repo"]) for r in links if r.get("default")), cast(str, links[0]["repo"]) if links else None)
