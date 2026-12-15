"""Deterministic Simulation Testing (DST) & Record/Replay harness for ticket-pilot (TOOTHPASTE-308)."""
from __future__ import annotations

import hashlib
import json
import os
import random
import shutil
import sqlite3
import subprocess
import tempfile
from collections.abc import Callable, Mapping, Sequence
from contextlib import ExitStack, contextmanager
from dataclasses import asdict, dataclass
from datetime import datetime, timezone
from pathlib import Path
from typing import Any
from unittest import mock

import _fast_db
from ticket_pilot import (
    automation,
    dispatch,
    milestone,
    notion,
    runner,
    staging,
    tick,
)
from ticket_pilot.domain import PRState, ReleaseStatus, ReviewVerdict, Stage, WorkspaceStatus
from ticket_pilot.effects import (
    EffectRecorder,
    EffectReplayer,
    Effects,
    RecordedEffect,
    VirtualClock,
    use_effects,
)
from ticket_pilot.integrations.asana import AsanaError
from ticket_pilot.integrations.github import GitHubNotConnected
from ticket_pilot.storage import config_io, connection
from ticket_pilot.storage import db as storage_db
from ticket_pilot.storage.records import event, meta_get, now

# Wednesday 2026-10-21 08:00 KST = 2026-10-20 23:00 UTC (enters 10:00 KST release window at round 24)
DEFAULT_START_UTC = datetime(2026, 10, 20, 23, 0, 0, tzinfo=timezone.utc)
NOTION_CONN_ID = "11111111-1111-4111-8111-111111111111:22222222-2222-4222-8222-222222222222"
NOTION_DS_ID = "33333333-3333-4333-8333-333333333333"
NOTION_PAGE_ID = "44444444-4444-4444-8444-444444444444"


@dataclass(frozen=True)
class FaultProfile:
    """Probabilities for deterministic fault injection per operation / round."""

    network_fail_rate: float = 0.0
    partial_fail_rate: float = 0.0
    pr_conflict_rate: float = 0.0
    agent_crash_rate: float = 0.0
    agent_timeout_rate: float = 0.0
    rework_rate: float = 0.0
    deploy_fail_rate: float = 0.0

    def to_dict(self) -> dict[str, float]:
        return asdict(self)

    @classmethod
    def from_dict(cls, data: Mapping[str, Any]) -> FaultProfile:
        return cls(**{k: float(data.get(k, 0.0)) for k in cls.__dataclass_fields__})


@dataclass
class SimMetrics:
    """Counters of simulated events and fault injections."""

    network_failures: int = 0
    partial_failures: int = 0
    pr_conflicts: int = 0
    unknown_mergeables: int = 0
    agent_crashes: int = 0
    agent_timeouts: int = 0
    reworks_triggered: int = 0
    deploy_failures: int = 0
    prs_opened: int = 0
    prs_merged: int = 0
    releases_done: int = 0
    worktrees_created: int = 0
    worktrees_removed: int = 0

    def to_dict(self) -> dict[str, int]:
        return asdict(self)


@dataclass(frozen=True)
class RoundRecord:
    """Driver mutations and digest captured for one simulation round."""

    round_idx: int
    clock_iso: str
    driver_actions: list[dict[str, Any]]
    digest: str

    def to_dict(self) -> dict[str, Any]:
        return {
            "round_idx": self.round_idx,
            "clock_iso": self.clock_iso,
            "driver_actions": self.driver_actions,
            "digest": self.digest,
        }

    @classmethod
    def from_dict(cls, data: Mapping[str, Any]) -> RoundRecord:
        return cls(
            round_idx=int(data["round_idx"]),
            clock_iso=str(data["clock_iso"]),
            driver_actions=[dict(a) for a in data.get("driver_actions") or ()],
            digest=str(data["digest"]),
        )


@dataclass(frozen=True)
class SimulationTrace:
    """Portable, JSON-serializable DST trace for deterministic replay."""

    seed: int
    start_iso: str
    step_seconds: int
    faults: FaultProfile
    rounds: list[RoundRecord]
    recorded_effects: list[RecordedEffect]

    def to_dict(self) -> dict[str, Any]:
        return {
            "seed": self.seed,
            "start_iso": self.start_iso,
            "step_seconds": self.step_seconds,
            "faults": self.faults.to_dict(),
            "rounds": [r.to_dict() for r in self.rounds],
            "recorded_effects": [e.to_dict() for e in self.recorded_effects],
        }

    def to_json(self) -> str:
        return json.dumps(self.to_dict(), ensure_ascii=False, indent=2)

    @classmethod
    def from_dict(cls, data: Mapping[str, Any]) -> SimulationTrace:
        return cls(
            seed=int(data["seed"]),
            start_iso=str(data["start_iso"]),
            step_seconds=int(data["step_seconds"]),
            faults=FaultProfile.from_dict(data.get("faults") or {}),
            rounds=[RoundRecord.from_dict(r) for r in data.get("rounds") or ()],
            recorded_effects=EffectRecorder.from_list(data.get("recorded_effects") or ()),
        )

    @classmethod
    def from_json(cls, raw: str) -> SimulationTrace:
        return cls.from_dict(json.loads(raw))


@dataclass(frozen=True)
class SimulationReport:
    """Result of a DST simulation run."""

    seed: int
    rounds_run: int
    final_state_digest: str
    round_digests: list[str]
    failures: list[str]
    metrics: SimMetrics
    trace: SimulationTrace


@dataclass(frozen=True)
class ReplayReport:
    """Result of replaying a SimulationTrace."""

    seed: int
    rounds_run: int
    final_state_digest: str
    round_digests: list[str]
    failures: list[str]
    consumed_effects: int
    remaining_effects: int


def _sha(label: str) -> str:
    return hashlib.sha1(label.encode("utf-8")).hexdigest()


def _normalize_digest_val(val: Any, sim_root_str: str) -> Any:
    if isinstance(val, str):
        return val.replace(sim_root_str, "<SIM_ROOT>")
    return val


def compute_db_digest(con: sqlite3.Connection, sim_root: Path) -> str:
    """Compute a deterministic SHA-256 digest of all relevant DB tables."""
    root_str = str(sim_root)
    tables: dict[str, list[dict[str, Any]]] = {}
    queries = (
        ("tickets", "SELECT * FROM tickets ORDER BY gid"),
        ("runs", "SELECT * FROM runs ORDER BY id"),
        ("prs", "SELECT * FROM prs ORDER BY url"),
        ("reviews", "SELECT * FROM reviews ORDER BY id"),
        ("releases", "SELECT * FROM releases ORDER BY id"),
        ("notion_status_queue", "SELECT * FROM notion_status_queue ORDER BY id"),
        ("events", "SELECT id, ts, kind, ticket_gid, message, actor FROM events ORDER BY id"),
        ("meta", "SELECT k, v FROM meta ORDER BY k"),
    )
    for name, sql in queries:
        rows = []
        for row in con.execute(sql).fetchall():
            item = {k: _normalize_digest_val(row[k], root_str) for k in row.keys()}
            if name == "runs" and isinstance(item.get("raw_json"), str):
                try:
                    item["raw_json"] = json.dumps(json.loads(item["raw_json"]), sort_keys=True, ensure_ascii=False)
                except ValueError:
                    pass
            rows.append(item)
        tables[name] = rows
    payload = json.dumps(tables, sort_keys=True, ensure_ascii=False, separators=(",", ":"))
    return hashlib.sha256(payload.encode("utf-8")).hexdigest()


@contextmanager
def _isolated_env(sim_root: Path):
    """Isolate runtime paths, DB connection cache, config cache, and Notion token storage."""
    db_path = sim_root / "tp.db"
    data_dir = sim_root / "data"
    _fast_db.seed_empty_db(db_path)
    stack = ExitStack()
    try:
        stack.enter_context(mock.patch.object(connection, "_main_connections", {}))
        stack.enter_context(mock.patch.object(tick, "DATA", data_dir))
        stack.enter_context(mock.patch.object(tick.runtime, "DB_PATH", db_path))
        stack.enter_context(mock.patch.object(tick.runtime, "DATA", data_dir))
        stack.enter_context(mock.patch.object(tick.runtime, "CONFIG", sim_root / "no-config"))
        stack.enter_context(mock.patch.object(runner, "LOGS", data_dir / "agents"))
        stack.enter_context(mock.patch.object(dispatch, "ROOT", tick.runtime.ROOT))
        stack.enter_context(mock.patch.object(notion, "_stored", return_value=["sim-notion-token", None]))
        stack.enter_context(mock.patch.dict(os.environ, {"TP_MODE": "", "TP_DB": str(db_path)}))
        config_io.config_cache_clear()
        yield db_path
    finally:
        con = connection._main_connections.get(os.getpid())
        if con is not None:
            connection.close_db(con)
        config_io.config_cache_clear()
        stack.close()


def _seed_world_db(con: sqlite3.Connection, sim_root: Path, *, start_iso: str) -> None:
    repo_path = sim_root / "repos" / "app"
    repo_path.mkdir(parents=True, exist_ok=True)
    pinned = json.dumps(start_iso)
    con.execute("UPDATE meta SET v=? WHERE k IN ('roots_pinned', 'tags_pinned', 'port_pinned')", (pinned,))
    con.execute(
        "INSERT INTO repos(name, path, github, description) VALUES (?, ?, ?, ?)",
        ("app", str(repo_path), "owner/app", "Simulated app repo"),
    )
    con.execute(
        "INSERT INTO notion_connections(id, workspace_id, workspace_name, user_id, user_name) VALUES (?, ?, ?, ?, ?)",
        (
            NOTION_CONN_ID,
            "11111111-1111-4111-8111-111111111111",
            "SimWS",
            "22222222-2222-4222-8222-222222222222",
            "SimUser",
        ),
    )
    cfg = {
        "settings": {
            "max_active_runs": 2,
            "worktree_root": str(sim_root / "worktrees"),
            "asana_enabled": True,
            "asana_workspace_gid": "ws-1",
            "asana_tag": "tp",
            "milestone_tag": "tp-milestone",
            "agent_max_min": 30,
            "agent": "codex",
            "review": {"max_rework_rounds": 2},
            "release": {
                "at": "10:00",
                "window_min": 120,
                "weekdays": [0, 1, 2, 3, 4],
                "timezone": "Asia/Seoul",
            },
            "deploy": {
                "deploy_timeout_min": 45,
                "repos": {
                    "app": {
                        "train": True,
                        "modes": ["staging", "direct", "promote", "all"],
                        "staging": {"branch": "staging"},
                        "prod": {"branch": "main", "workflow": "deploy.yml"},
                    }
                },
            },
        },
        "project_map": {
            "repos": {
                "app": {
                    "path": str(repo_path),
                    "github": "owner/app",
                    "description": "Main app repo",
                }
            },
            "projects": [
                {
                    "id": "p-asana",
                    "name": "Core Asana",
                    "source": "asana",
                    "asana_gid": "proj-1",
                    "repos": [{"repo": "app", "is_default": True}],
                },
                {
                    "id": "p-gh",
                    "name": "Core GH",
                    "source": "github",
                    "repos": [{"repo": "app", "is_default": True}],
                },
                {
                    "id": "p-notion",
                    "name": "Core Notion",
                    "source": "notion",
                    "repos": [{"repo": "app", "is_default": True}],
                    "notion": {
                        "connection_id": NOTION_CONN_ID,
                        "data_source_id": NOTION_DS_ID,
                        "assignee": "all",
                        "tag_property": "tags",
                        "tag_option": "tag-tp",
                        "status_property": "status",
                        "stage_statuses": {
                            "dispatched": "st-prog",
                            "in_progress": "st-prog",
                            "blocked": "st-blk",
                            "reviewed": "st-rev",
                            "staged": "st-stg",
                            "done": "st-done",
                        },
                    },
                },
            ],
        },
    }
    config_io.write_config(con, cfg)
    con.commit()


class SimWorld:
    """Deterministic in-memory model of Git, GitHub, Asana, Notion, and Agent processes."""

    def __init__(
        self,
        *,
        seed: int,
        clock: VirtualClock,
        sim_root: Path,
        faults: FaultProfile,
    ) -> None:
        self.rng = random.Random(seed)
        self.clock = clock
        self.sim_root = sim_root
        self.repo_path = str(sim_root / "repos" / "app")
        self.faults = faults
        self.metrics = SimMetrics()

        self._commit_seq = 0
        self._pr_seq = 0
        self._pid_seq = 1000
        self._log_seq = 0
        self._checkout_seq = 0

        base_sha = self._next_sha("main-init")
        self.branches: dict[str, list[str]] = {
            "main": [base_sha],
            "staging": [base_sha],
        }
        self.local_branches: set[str] = {"main", "staging"}
        self.worktrees: dict[str, dict[str, Any]] = {}
        self.checkout_ids: dict[str, str] = {}
        self.prs: dict[str, dict[str, Any]] = {}
        self.workflow_runs: list[dict[str, Any]] = []
        self.agents: dict[str, dict[str, Any]] = {}

        # Asana state
        self.asana_tasks: dict[str, dict[str, Any]] = {
            "101": {
                "gid": "101",
                "name": "Asana task A",
                "notes": "Implement feature A",
                "due_on": "2026-10-25",
                "completed": False,
                "permalink_url": "https://app.asana.com/0/proj-1/101",
                "modified_at": "2026-10-21T00:00:00Z",
                "projects": [{"gid": "proj-1", "name": "Core Asana"}],
                "tags": [{"name": "tp"}],
                "memberships": [{"project": {"gid": "proj-1"}, "section": {"name": "Ready"}}],
                "parent": None,
                "custom_fields": [{"name": "ID", "display_value": "AS-101"}],
                "dependencies": [],
                "assignee": {"gid": "user-me"},
            },
            "102": {
                "gid": "102",
                "name": "Asana task B (depends on A)",
                "notes": "Implement feature B after A",
                "due_on": "2026-10-26",
                "completed": False,
                "permalink_url": "https://app.asana.com/0/proj-1/102",
                "modified_at": "2026-10-21T00:00:00Z",
                "projects": [{"gid": "proj-1", "name": "Core Asana"}],
                "tags": [{"name": "tp"}],
                "memberships": [{"project": {"gid": "proj-1"}, "section": {"name": "Ready"}}],
                "parent": None,
                "custom_fields": [{"name": "ID", "display_value": "AS-102"}],
                "dependencies": [{"gid": "101"}],
                "assignee": {"gid": "user-me"},
            },
        }

        # GitHub issues state (milestone parent + 2 subtasks + 1 standalone issue)
        self.gh_issues: dict[int, dict[str, Any]] = {
            200: {
                "number": 200,
                "title": "GH Milestone M1",
                "body": "Parent milestone",
                "url": "https://github.com/owner/app/issues/200",
                "updatedAt": "2026-10-21T00:00:00Z",
                "state": "OPEN",
                "labels": [{"name": "tp-milestone"}],
                "parent": None,
                "blockedBy": [],
            },
            201: {
                "number": 201,
                "title": "GH Subtask 1",
                "body": "First subtask",
                "url": "https://github.com/owner/app/issues/201",
                "updatedAt": "2026-10-21T00:00:00Z",
                "state": "OPEN",
                "labels": [{"name": "tp"}],
                "parent": {
                    "number": 200,
                    "title": "GH Milestone M1",
                    "url": "https://github.com/owner/app/issues/200",
                    "repository": {"nameWithOwner": "owner/app"},
                    "labels": [{"name": "tp-milestone"}],
                },
                "blockedBy": [],
            },
            202: {
                "number": 202,
                "title": "GH Subtask 2",
                "body": "Second subtask",
                "url": "https://github.com/owner/app/issues/202",
                "updatedAt": "2026-10-21T00:00:00Z",
                "state": "OPEN",
                "labels": [{"name": "tp"}],
                "parent": {
                    "number": 200,
                    "title": "GH Milestone M1",
                    "url": "https://github.com/owner/app/issues/200",
                    "repository": {"nameWithOwner": "owner/app"},
                    "labels": [{"name": "tp-milestone"}],
                },
                "blockedBy": [],
            },
            203: {
                "number": 203,
                "title": "GH Standalone Issue",
                "body": "Standalone bug fix",
                "url": "https://github.com/owner/app/issues/203",
                "updatedAt": "2026-10-21T00:00:00Z",
                "state": "OPEN",
                "labels": [{"name": "tp"}],
                "parent": None,
                "blockedBy": [],
            },
        }

        # Notion pages state
        self.notion_pages: dict[str, dict[str, Any]] = {
            NOTION_PAGE_ID: {
                "object": "page",
                "id": NOTION_PAGE_ID,
                "url": f"https://www.notion.so/{NOTION_PAGE_ID.replace('-', '')}",
                "last_edited_time": "2026-10-21T00:00:00Z",
                "created_time": "2026-10-21T00:00:00Z",
                "in_trash": False,
                "archived": False,
                "parent": {"type": "data_source_id", "data_source_id": NOTION_DS_ID},
                "properties": {
                    "Name": {"id": "title", "type": "title", "title": [{"plain_text": "Notion Task 1"}]},
                    "Tags": {"id": "tags", "type": "multi_select", "multi_select": [{"id": "tag-tp", "name": "tp"}]},
                    "Status": {"id": "status", "type": "status", "status": {"id": "st-todo", "name": "Todo"}},
                },
            }
        }
        self.notion_schema: dict[str, Any] = {
            "Name": {"id": "title", "type": "title", "title": {}},
            "Tags": {
                "id": "tags",
                "type": "multi_select",
                "multi_select": {"options": [{"id": "tag-tp", "name": "tp"}]},
            },
            "Status": {
                "id": "status",
                "type": "status",
                "status": {
                    "options": [
                        {"id": "st-todo", "name": "Todo"},
                        {"id": "st-prog", "name": "In Progress"},
                        {"id": "st-blk", "name": "Blocked"},
                        {"id": "st-rev", "name": "Reviewed"},
                        {"id": "st-stg", "name": "Staged"},
                        {"id": "st-done", "name": "Done"},
                    ]
                },
            },
        }

    def _next_sha(self, tag: str) -> str:
        self._commit_seq += 1
        return _sha(f"{tag}:{self._commit_seq}")

    def _maybe_network_fail(self, op: str) -> None:
        if self.faults.network_fail_rate > 0 and self.rng.random() < self.faults.network_fail_rate:
            self.metrics.network_failures += 1
            raise RuntimeError(f"simulated network failure during {op}")

    def build_effects(self) -> Effects:
        return Effects(
            clock=self.clock,
            git=_SimGitClient(self),
            github=_SimGitHubClient(self),
            asana=_SimAsanaClient(self),
            notion=_SimNotionClient(self),
            agent=_SimAgentProcessManager(self),
            deterministic=True,
        )

    def _open_or_update_pr(self, branch: str, base: str, title: str, *, push_new_commit: bool = True) -> dict[str, Any]:
        if branch not in self.branches:
            parent_head = self.branches.get(base, self.branches["staging"])[-1]
            self.branches[branch] = [parent_head]
        if push_new_commit or len(self.branches[branch]) < 2:
            self.branches[branch].append(self._next_sha(f"commit-{branch}"))
        head_sha = self.branches[branch][-1]
        existing = next((p for p in self.prs.values() if p["headRefName"] == branch and p["state"] == "OPEN"), None)
        if existing:
            existing["headRefOid"] = head_sha
            existing["updatedAt"] = self.clock.now_iso()
            existing["commits"] = [{"oid": s} for s in self.branches[branch][1:]]
            # Clear conflict/mergeable after fresh commit unless a new conflict is injected
            if self.faults.pr_conflict_rate > 0 and self.rng.random() < self.faults.pr_conflict_rate:
                existing["mergeable"] = "CONFLICTING"
                self.metrics.pr_conflicts += 1
            elif self.faults.pr_conflict_rate > 0 and self.rng.random() < 0.25:
                existing["mergeable"] = "UNKNOWN"
                existing["_unknown_left"] = 1
                self.metrics.unknown_mergeables += 1
            else:
                existing["mergeable"] = "MERGEABLE"
            return existing

        self._pr_seq += 1
        num = self._pr_seq
        url = f"https://github.com/owner/app/pull/{num}"
        mergeable = "MERGEABLE"
        unknown_left = 0
        if self.faults.pr_conflict_rate > 0 and self.rng.random() < self.faults.pr_conflict_rate:
            mergeable = "CONFLICTING"
            self.metrics.pr_conflicts += 1
        elif self.faults.pr_conflict_rate > 0 and self.rng.random() < 0.3:
            mergeable = "UNKNOWN"
            unknown_left = 1
            self.metrics.unknown_mergeables += 1

        pr = {
            "number": num,
            "url": url,
            "state": "OPEN",
            "isDraft": False,
            "headRefName": branch,
            "baseRefName": base,
            "headRefOid": head_sha,
            "title": title,
            "createdAt": self.clock.now_iso(),
            "updatedAt": self.clock.now_iso(),
            "mergedAt": None,
            "mergeCommit": None,
            "mergeable": mergeable,
            "_unknown_left": unknown_left,
            "commits": [{"oid": s} for s in self.branches[branch][1:]],
        }
        self.prs[url] = pr
        self.metrics.prs_opened += 1
        return pr

    def _merge_pr(self, pr: dict[str, Any], method: str = "merge") -> str:
        base = pr["baseRefName"]
        if pr["state"] != "OPEN":
            raise RuntimeError(f"PR #{pr['number']} is not OPEN")
        if pr["mergeable"] == "CONFLICTING":
            raise RuntimeError(f"PR #{pr['number']} is not mergeable (merge conflict)")
        if self.faults.pr_conflict_rate > 0 and self.rng.random() < (self.faults.pr_conflict_rate * 0.5):
            pr["mergeable"] = "CONFLICTING"
            self.metrics.pr_conflicts += 1
            raise RuntimeError(f"Pull Request is not mergeable (merge conflict on {base})")
        merge_sha = self._next_sha(f"merge-{pr['number']}")
        base_commits = self.branches.setdefault(base, [self.branches["main"][0]])
        for c in pr["commits"]:
            if c["oid"] not in base_commits:
                base_commits.append(c["oid"])
        if merge_sha not in base_commits:
            base_commits.append(merge_sha)
        pr["state"] = "MERGED"
        pr["isDraft"] = False
        pr["mergedAt"] = self.clock.now_iso()
        pr["updatedAt"] = self.clock.now_iso()
        pr["mergeCommit"] = {"oid": merge_sha}
        pr["mergeable"] = None
        self.metrics.prs_merged += 1

        if base == "main":
            self.workflow_runs.append(
                {
                    "workflow": "deploy.yml",
                    "branch": "main",
                    "headSha": merge_sha,
                    "status": "in_progress",
                    "conclusion": None,
                    "databaseId": 5000 + len(self.workflow_runs) + 1,
                    "ticks_left": 1,
                }
            )
        return merge_sha

    def step_driver(self, con: sqlite3.Connection) -> list[dict[str, Any]]:
        """Advance simulated external actors (agents, reviews, CI/deploy, owner) and return recorded DB actions."""
        actions: list[dict[str, Any]] = []

        # 1) Advance running deploy workflows
        for wr in self.workflow_runs:
            if wr["status"] != "completed":
                if wr["ticks_left"] > 0:
                    wr["ticks_left"] -= 1
                else:
                    wr["status"] = "completed"
                    if self.faults.deploy_fail_rate > 0 and self.rng.random() < self.faults.deploy_fail_rate:
                        wr["conclusion"] = "failure"
                        self.metrics.deploy_failures += 1
                    else:
                        wr["conclusion"] = "success"

        # 2) Progress active ticket agents
        active_runs = con.execute(
            """SELECT r.*, t.key, t.stage, t.parent_gid, t.in_milestone
               FROM runs r JOIN tickets t ON t.gid=r.ticket_gid
               WHERE r.state='active' AND r.ws_status='in-progress' AND r.terminal IS NOT NULL
               ORDER BY r.id"""
        ).fetchall()
        for r in active_runs:
            handle = r["terminal"]
            ag = self.agents.get(handle)
            if not ag or not ag["alive"]:
                continue
            if self.faults.agent_timeout_rate > 0 and self.rng.random() < self.faults.agent_timeout_rate:
                # Leave running so pr_tracking.agent_exits times it out once agent_max_min passes
                ag["hung"] = True
                self.metrics.agent_timeouts += 1
                continue
            if ag.get("hung"):
                continue
            if self.faults.agent_crash_rate > 0 and self.rng.random() < self.faults.agent_crash_rate:
                ag["alive"] = False
                ag["exit_code"] = 1 if self.rng.random() < 0.7 else None
                ag["last_message"] = "Simulated agent crash before ws-set"
                self.metrics.agent_crashes += 1
                continue
            if self.rng.random() < 0.75:
                existing_pr = con.execute("SELECT * FROM prs WHERE run_id=? ORDER BY number DESC LIMIT 1", (r["id"],)).fetchone()
                base = (existing_pr["base"] if existing_pr else None) or (
                    milestone.branch(r["parent_gid"]) if r["in_milestone"] and r["parent_gid"] else "staging"
                )
                pr = self._open_or_update_pr(r["branch"], base, f"[{r['key']}] Work", push_new_commit=True)
                ag["alive"] = False
                ag["exit_code"] = 0
                actions.append(
                    {
                        "kind": "ws_set_in_review",
                        "run_id": r["id"],
                        "ticket_gid": r["ticket_gid"],
                        "comment": f"PR #{pr['number']} ready",
                    }
                )

        # 3) Progress auto-review automation agent(s) if running in snapshot
        snap = meta_get(con, "automations") or {}
        for item in snap.get("items", []):
            if item.get("automationId") == "review":
                us = item.get("usageSummary") or {}
                candidates = {
                    (q["pr_url"], q["head_sha"]): q
                    for q in sorted(self._review_candidates(con), key=lambda x: x["pr_url"])
                }
                handle = us.get("handle")
                if handle and (ag := self.agents.get(handle)) and ag["alive"]:
                    for q in candidates.values():
                        verdict = ReviewVerdict.APPROVE
                        if self.faults.rework_rate > 0 and self.rng.random() < self.faults.rework_rate:
                            verdict = ReviewVerdict.CHANGES
                            self.metrics.reworks_triggered += 1
                        actions.append(
                            {
                                "kind": "save_review",
                                "pr_url": q["pr_url"],
                                "ticket_gid": q["ticket_gid"],
                                "head_sha": q["head_sha"],
                                "verdict": verdict,
                                "summary": f"DST review {verdict}",
                            }
                        )
                    ag["alive"] = False
                    ag["exit_code"] = 0
                for entry in us.get("handles") or ():
                    if not isinstance(entry, dict):
                        continue
                    eh = entry.get("handle")
                    if eh and (ag := self.agents.get(eh)) and ag["alive"]:
                        q = candidates.get((entry.get("pr_url"), entry.get("head_sha")))
                        if q is not None:
                            verdict = ReviewVerdict.APPROVE
                            if self.faults.rework_rate > 0 and self.rng.random() < self.faults.rework_rate:
                                verdict = ReviewVerdict.CHANGES
                                self.metrics.reworks_triggered += 1
                            actions.append(
                                {
                                    "kind": "save_review",
                                    "pr_url": q["pr_url"],
                                    "ticket_gid": q["ticket_gid"],
                                    "head_sha": q["head_sha"],
                                    "verdict": verdict,
                                    "summary": f"DST review {verdict}",
                                }
                            )
                        ag["alive"] = False
                        ag["exit_code"] = 0

        # 4) Owner replies to blocked tickets (on next round)
        blocked_rows = con.execute(
            "SELECT gid, key FROM tickets WHERE stage='blocked' AND reply IS NULL ORDER BY gid"
        ).fetchall()
        for t in blocked_rows:
            if self.rng.random() < 0.85:
                actions.append({"kind": "owner_reply", "ticket_gid": t["gid"], "reply": "Continue and resolve"})

        # 5) Owner approves reviewed non-milestone tickets for staging merge
        reviewed_rows = con.execute(
            """SELECT t.gid, t.key FROM tickets t
               WHERE t.stage='reviewed' AND t.in_milestone=0 AND t.approve_requested_at IS NULL
               ORDER BY t.gid"""
        ).fetchall()
        for t in reviewed_rows:
            actions.append({"kind": "request_approval", "ticket_gid": t["gid"]})

        # 6) Owner marks milestone ready once all subtasks are in (ms_hold)
        ms_hold = con.execute(
            """SELECT DISTINCT parent_gid FROM tickets
               WHERE gid LIKE 'ms:%' AND stage='ms_hold' AND completed=0 AND ms_done_at IS NULL
               ORDER BY parent_gid"""
        ).fetchall()
        for row in ms_hold:
            if not milestone.unfinished(con, row["parent_gid"]):
                actions.append({"kind": "milestone_done", "parent_gid": row["parent_gid"]})

        # 7) Retry failed deploys so train/deploy verification can complete on next attempt
        failed_rels = con.execute(
            "SELECT id, merge_sha FROM releases WHERE status='failed' AND merge_sha IS NOT NULL ORDER BY id"
        ).fetchall()
        for rel in failed_rels:
            for wr in self.workflow_runs:
                if wr["headSha"] == rel["merge_sha"] and wr["conclusion"] == "failure":
                    wr["conclusion"] = "success"
                    actions.append({"kind": "reset_failed_release", "release_id": rel["id"]})

        return actions

    def _review_candidates(self, con: sqlite3.Connection) -> list[dict[str, Any]]:
        rows = con.execute(
            """SELECT p.url pr_url, p.ticket_gid, p.head_sha
               FROM prs p JOIN runs r ON r.id=p.run_id JOIN tickets t ON t.gid=p.ticket_gid
               WHERE p.state='OPEN' AND r.ws_status IN ('in-review','completed') AND r.state != 'abandoned'
                 AND COALESCE(t.stage, '') NOT IN ('collecting', 'ms_hold')
                 AND NOT EXISTS (
                     SELECT 1 FROM reviews v WHERE v.pr_url=p.url AND v.head_sha=p.head_sha
                     AND NOT (v.rework_at IS NOT NULL AND v.id=(SELECT max(id) FROM reviews WHERE pr_url=p.url))
                 )
               ORDER BY p.url"""
        ).fetchall()
        return [dict(r) for r in rows]


def apply_driver_actions(con: sqlite3.Connection, actions: Sequence[Mapping[str, Any]]) -> None:
    """Apply recorded driver actions to SQLite deterministically (used in both DST and Replay)."""
    if not actions:
        return
    ts = now()
    for act in actions:
        kind = act["kind"]
        if kind == "ws_set_in_review":
            con.execute(
                "UPDATE runs SET ws_status=?, ws_comment=?, block_reason=NULL, updated_at=? WHERE id=?",
                (WorkspaceStatus.IN_REVIEW, act["comment"], ts, act["run_id"]),
            )
            staging.restage(con, ticket_gid=act["ticket_gid"])
        elif kind == "save_review":
            con.execute(
                """INSERT INTO reviews(pr_url, ticket_gid, head_sha, verdict, summary, body, posted, created_at, manual)
                   VALUES (?, ?, ?, ?, ?, ?, 1, ?, 0)""",
                (
                    act["pr_url"],
                    act["ticket_gid"],
                    act["head_sha"],
                    act["verdict"],
                    act["summary"],
                    "Reviewed in DST",
                    ts,
                ),
            )
            event(con, "review", f"PR review: {act['verdict']}", act["ticket_gid"])
            staging.restage(con, ticket_gid=act["ticket_gid"])
        elif kind == "owner_reply":
            con.execute("UPDATE tickets SET reply=? WHERE gid=?", (act["reply"], act["ticket_gid"]))
            staging.restage(con, ticket_gid=act["ticket_gid"])
        elif kind == "request_approval":
            con.execute(
                "UPDATE tickets SET approve_requested_at=?, approve_error=NULL WHERE gid=?",
                (ts, act["ticket_gid"]),
            )
            event(con, "approve", f"{act['ticket_gid']}: staging merge approved", act["ticket_gid"])
            staging.restage(con, ticket_gid=act["ticket_gid"])
        elif kind == "milestone_done":
            con.execute(
                "UPDATE tickets SET ms_done_at=? WHERE gid LIKE 'ms:%' AND parent_gid=? AND completed=0",
                (ts, act["parent_gid"]),
            )
            staging.restage(con)
        elif kind == "reset_failed_release":
            con.execute(
                "UPDATE releases SET status='deploying', reason=NULL, finished_at=NULL WHERE id=?",
                (act["release_id"],),
            )
            staging.restage(con)
    con.commit()


class _SimGitClient:
    def __init__(self, world: SimWorld) -> None:
        self.w = world

    def run(
        self,
        cmd: Sequence[str],
        *,
        cwd: str | None = None,
        timeout: float = 300,
        check: bool = True,
        env: Mapping[str, str] | None = None,
        input: str | None = None,
    ) -> subprocess.CompletedProcess[str]:
        self.w._maybe_network_fail("git.run")
        args = list(cmd)
        if len(args) >= 3 and args[0] == "git" and args[1] == "-C":
            repo_dir = args[2]
            git_args = args[3:]
        else:
            repo_dir = cwd or self.w.repo_path
            git_args = args[1:] if args and args[0] == "git" else args
        sub = git_args[0] if git_args else ""

        if sub == "ls-remote":
            lines = [f"{commits[-1]}\trefs/heads/{br}" for br, commits in sorted(self.w.branches.items())]
            return subprocess.CompletedProcess(args, 0, "\n".join(lines) + ("\n" if lines else ""), "")
        if sub in ("fetch", "pull", "merge", "update-ref"):
            return subprocess.CompletedProcess(args, 0, "", "")
        if sub == "worktree" and len(git_args) >= 2 and git_args[1] == "list":
            blocks = [f"worktree {self.w.repo_path}\nHEAD {self.w.branches['main'][-1]}\nbranch refs/heads/main"]
            for path in sorted(self.w.worktrees):
                wt = self.w.worktrees[path]
                blocks.append(f"worktree {path}\nHEAD {self.w.branches.get(wt['branch'], self.w.branches['main'])[-1]}\nbranch refs/heads/{wt['branch']}")
            return subprocess.CompletedProcess(args, 0, "\n\n".join(blocks) + "\n", "")
        if sub == "show-ref":
            ref = git_args[-1]
            br = ref.removeprefix("refs/heads/")
            rc = 0 if br in self.w.local_branches else 1
            return subprocess.CompletedProcess(args, rc, "", "")
        if sub == "branch" and "-D" in git_args:
            br = git_args[-1]
            self.w.local_branches.discard(br)
            return subprocess.CompletedProcess(args, 0, "", "")
        if sub == "symbolic-ref":
            wt = self.w.worktrees.get(os.path.realpath(repo_dir))
            br = wt["branch"] if wt else "main"
            return subprocess.CompletedProcess(args, 0, f"refs/heads/{br}\n", "")
        if sub == "rev-parse":
            target = git_args[-1]
            if target.startswith("refs/ticket-pilot/"):
                return subprocess.CompletedProcess(args, 0, self.w.branches["staging"][-1] + "\n", "")
            return subprocess.CompletedProcess(args, 0, self.w.branches["main"][-1] + "\n", "")
        if sub == "status":
            return subprocess.CompletedProcess(args, 0, "", "")
        if sub == "rev-list":
            if "--count" in git_args:
                return subprocess.CompletedProcess(args, 0, "0\n", "")
            return subprocess.CompletedProcess(args, 0, "", "")
        if sub == "merge-base":
            if "--is-ancestor" in git_args:
                sha = git_args[2]
                prod = git_args[3]
                prod_commits = self.w.branches.get("main" if prod not in self.w.branches else prod, [])
                rc = 0 if sha in prod_commits else 1
                return subprocess.CompletedProcess(args, rc, "", "")
            return subprocess.CompletedProcess(args, 0, self.w.branches["main"][-1] + "\n", "")
        if sub in ("log", "cherry", "diff", "patch-id"):
            return subprocess.CompletedProcess(args, 0, "", "")
        return subprocess.CompletedProcess(args, 0, "", "")


class _SimGitHubClient:
    def __init__(self, world: SimWorld) -> None:
        self.w = world

    def token(self) -> str | None:
        return "sim-gh-token"

    def _find_pr(self, ref: str) -> dict[str, Any]:
        if ref in self.w.prs:
            pr = self.w.prs[ref]
        else:
            num = int(str(ref).rstrip("/").rsplit("/", 1)[-1])
            pr = next((p for p in self.w.prs.values() if p["number"] == num), None)  # type: ignore[assignment]
            if not pr:
                raise RuntimeError(f"PR not found: {ref}")
        if pr.get("_unknown_left", 0) > 0:
            pr["_unknown_left"] -= 1
            if pr["_unknown_left"] == 0:
                pr["mergeable"] = "MERGEABLE"
        return pr

    def _compare(self, base: str, head: str) -> dict[str, Any]:
        base_set = set(self.w.branches.get(base, []))
        head_list = self.w.branches.get(head, [])
        if head in self.w.branches:
            ahead_shas = [s for s in head_list if s not in base_set]
        else:
            # head may be a commit sha
            ahead_shas = []
            for commits in self.w.branches.values():
                if head in commits:
                    ahead_shas = [s for s in commits[: commits.index(head) + 1] if s not in base_set]
                    break
        if not ahead_shas:
            status = "identical" if head in base_set or head_list == self.w.branches.get(base, []) else "behind"
        else:
            status = "ahead"
        commits = [
            {
                "sha": sha,
                "parents": [{"sha": self.w.branches["main"][0]}],
                "commit": {
                    "message": f"commit {sha[:7]}",
                    "author": {"name": "sim"},
                    "committer": {"date": self.w.clock.now_iso()},
                },
            }
            for sha in ahead_shas
        ]
        return {
            "status": status,
            "ahead_by": len(ahead_shas),
            "merge_base_commit": {"sha": self.w.branches.get(base, self.w.branches["main"])[0]},
            "commits": commits,
        }

    def run(
        self,
        args: Sequence[str],
        *,
        cwd: str | None = None,
        timeout: float = 180,
        check: bool = True,
        input: str | None = None,
    ) -> subprocess.CompletedProcess[str]:
        self.w._maybe_network_fail("github.run")
        alist = list(args)
        if alist[:2] == ["api", "graphql"]:
            lines = []
            for num in sorted(self.w.gh_issues):
                iss = self.w.gh_issues[num]
                if iss["state"] != "OPEN":
                    continue
                node = {
                    "number": iss["number"],
                    "title": iss["title"],
                    "body": iss["body"],
                    "url": iss["url"],
                    "updatedAt": iss["updatedAt"],
                    "labels": {"nodes": iss["labels"]},
                    "parent": (
                        {
                            "number": iss["parent"]["number"],
                            "title": iss["parent"]["title"],
                            "url": iss["parent"]["url"],
                            "repository": iss["parent"]["repository"],
                            "labels": {"nodes": iss["parent"]["labels"]},
                        }
                        if iss["parent"]
                        else None
                    ),
                    "blockedBy": {"nodes": iss["blockedBy"]},
                }
                lines.append(json.dumps(node))
            return subprocess.CompletedProcess(["gh", *alist], 0, "\n".join(lines) + ("\n" if lines else ""), "")

        if alist[:2] == ["issue", "close"]:
            num = int(alist[2])
            if self.w.faults.partial_fail_rate > 0 and self.w.rng.random() < self.w.faults.partial_fail_rate:
                self.w.metrics.partial_failures += 1
                raise RuntimeError(f"partial failure closing gh issue #{num}")
            if num in self.w.gh_issues:
                self.w.gh_issues[num]["state"] = "CLOSED"
            return subprocess.CompletedProcess(["gh", *alist], 0, "", "")

        if alist[:2] == ["pr", "list"]:
            head = alist[alist.index("--head") + 1] if "--head" in alist else None
            base = alist[alist.index("--base") + 1] if "--base" in alist else None
            state = alist[alist.index("--state") + 1] if "--state" in alist else "open"
            matched = []
            for url in sorted(self.w.prs):
                p = self.w.prs[url]
                if head and p["headRefName"] != head:
                    continue
                if base and p["baseRefName"] != base:
                    continue
                if state != "all" and p["state"].lower() != state.lower():
                    continue
                matched.append(p)
            return subprocess.CompletedProcess(["gh", *alist], 0, json.dumps(matched), "")

        if alist[:2] == ["pr", "create"]:
            base = alist[alist.index("--base") + 1]
            head = alist[alist.index("--head") + 1]
            title = alist[alist.index("--title") + 1]
            pr = self.w._open_or_update_pr(head, base, title, push_new_commit=False)
            return subprocess.CompletedProcess(["gh", *alist], 0, pr["url"] + "\n", "")

        if alist[:2] == ["pr", "ready"]:
            pr = self._find_pr(alist[2])
            pr["isDraft"] = False
            return subprocess.CompletedProcess(["gh", *alist], 0, "", "")

        if alist[:2] == ["pr", "merge"]:
            pr = self._find_pr(alist[2])
            self.w._merge_pr(pr)
            return subprocess.CompletedProcess(["gh", *alist], 0, "", "")

        if alist[:2] == ["pr", "comment"]:
            pr = self._find_pr(alist[2])
            return subprocess.CompletedProcess(["gh", *alist], 0, f"{pr['url']}#issuecomment-1\n", "")

        if alist and alist[0] == "api":
            method = "GET"
            if "-X" in alist:
                method = alist[alist.index("-X") + 1]
            elif "--method" in alist:
                method = alist[alist.index("--method") + 1]
            path = next((a for a in alist[1:] if not a.startswith("-") and a not in (method,) and "=" not in a), "")
            if "/git/ref/heads/" in path:
                br = path.split("/git/ref/heads/", 1)[1]
                rc = 0 if br in self.w.branches else 1
                if rc != 0 and check:
                    raise RuntimeError(f"ref not found: {br}")
                return subprocess.CompletedProcess(["gh", *alist], rc, json.dumps({"ref": f"refs/heads/{br}"}) if rc == 0 else "", "")
            if path.endswith("/git/refs") and method == "POST":
                f_vals = {a.split("=", 1)[0]: a.split("=", 1)[1] for i, a in enumerate(alist) if i > 0 and alist[i - 1] == "-f"}
                br = f_vals["ref"].removeprefix("refs/heads/")
                sha = f_vals["sha"]
                self.w.branches[br] = [sha]
                return subprocess.CompletedProcess(["gh", *alist], 0, json.dumps({"ref": f"refs/heads/{br}"}), "")
            if "/commits/" in path:
                ref = path.rsplit("/commits/", 1)[1]
                sha = self.w.branches.get(ref, [self.w.branches["staging"][-1]])[-1]
                if "--jq" in alist and alist[alist.index("--jq") + 1] == ".sha":
                    return subprocess.CompletedProcess(["gh", *alist], 0, sha + "\n", "")
                return subprocess.CompletedProcess(["gh", *alist], 0, json.dumps({"sha": sha}), "")
            if "/compare/" in path:
                spec = path.split("/compare/", 1)[1].split("?", 1)[0]
                base, head = spec.split("...", 1)
                cmp = self._compare(base, head)
                if "--jq" in alist:
                    jq = alist[alist.index("--jq") + 1]
                    if jq == ".ahead_by":
                        return subprocess.CompletedProcess(["gh", *alist], 0, str(cmp["ahead_by"]) + "\n", "")
                    if jq == ".merge_base_commit.sha":
                        return subprocess.CompletedProcess(["gh", *alist], 0, cmp["merge_base_commit"]["sha"] + "\n", "")
                return subprocess.CompletedProcess(["gh", *alist], 0, json.dumps(cmp), "")
            if path.endswith("/merges") and method == "POST":
                f_vals = {a.split("=", 1)[0]: a.split("=", 1)[1] for i, a in enumerate(alist) if i > 0 and alist[i - 1] == "-f"}
                base_br, head_br = f_vals["base"], f_vals["head"]
                base_list = self.w.branches.setdefault(base_br, [self.w.branches["main"][0]])
                for s in self.w.branches.get(head_br, []):
                    if s not in base_list:
                        base_list.append(s)
                sha = self.w._next_sha(f"sync-{base_br}")
                base_list.append(sha)
                return subprocess.CompletedProcess(["gh", *alist], 0, json.dumps({"sha": sha}), "")
            if "/pulls/" in path and method == "PATCH":
                num = int(path.rsplit("/", 1)[1])
                pr = self._find_pr(str(num))
                f_vals = {a.split("=", 1)[0]: a.split("=", 1)[1] for i, a in enumerate(alist) if i > 0 and alist[i - 1] == "-f"}
                if "base" in f_vals:
                    pr["baseRefName"] = f_vals["base"]
                return subprocess.CompletedProcess(["gh", *alist], 0, json.dumps(pr), "")
            if "/pulls/" in path and path.endswith("/commits"):
                num = int(path.split("/pulls/", 1)[1].split("/", 1)[0])
                pr = self._find_pr(str(num))
                return subprocess.CompletedProcess(["gh", *alist], 0, "\n".join(c["oid"] for c in pr["commits"]) + "\n", "")
        return subprocess.CompletedProcess(["gh", *alist], 0, "{}", "")

    def api(
        self,
        method: str,
        path: str,
        body: dict[str, Any] | None = None,
        timeout: float = 120,
    ) -> Any:
        self.w._maybe_network_fail("github.api")
        return {}

    def json(self, args: Sequence[str], *, cwd: str | None = None) -> Any:
        self.w._maybe_network_fail("github.json")
        alist = list(args)
        if alist[:2] == ["issue", "view"]:
            return {"comments": []}
        if alist[:2] == ["repo", "view"]:
            return {"defaultBranchRef": {"name": "main"}}
        if alist[:2] == ["pr", "list"]:
            res = self.run(alist, cwd=cwd, check=True)
            return json.loads(res.stdout or "[]")
        if alist[:2] == ["pr", "view"]:
            pr = self._find_pr(alist[2])
            return dict(pr)
        if alist[:2] == ["run", "list"]:
            commit = alist[alist.index("--commit") + 1] if "--commit" in alist else None
            wf = alist[alist.index("--workflow") + 1] if "--workflow" in alist else None
            out = [
                {k: wr[k] for k in ("status", "conclusion", "headSha", "databaseId")}
                for wr in self.w.workflow_runs
                if (not commit or wr["headSha"] == commit) and (not wf or wr["workflow"] == wf)
            ]
            return out
        if alist and alist[0] == "api":
            path = alist[1]
            if "/pulls?" in path:
                return [{"url": p["url"]} for p in self.w.prs.values() if p["state"] == "OPEN" and p["baseRefName"] == "main" and p["headRefName"] == "staging"]
            if "/commits/" in path:
                ref = path.rsplit("/commits/", 1)[1]
                sha = self.w.branches.get(ref, [self.w.branches["staging"][-1]])[-1]
                return {"sha": sha}
            if "/compare/" in path:
                spec = path.split("/compare/", 1)[1].split("?", 1)[0]
                base, head = spec.split("...", 1)
                res = self._compare(base, head)
                return res
        return {}


class _SimAsanaClient:
    def __init__(self, world: SimWorld) -> None:
        self.w = world

    def request(
        self,
        method: str,
        path: str,
        params: dict[str, Any] | None = None,
        body: dict[str, Any] | None = None,
    ) -> dict[str, Any]:
        self.w._maybe_network_fail("asana.request")
        if method == "GET" and path == "/users/me":
            return {"data": {"gid": "user-me"}}
        if method == "GET" and path.startswith("/tasks/"):
            gid = path.split("/")[2]
            t = self.w.asana_tasks.get(gid)
            if not t:
                raise AsanaError(f"task not found: {gid}", status=404)
            return {"data": dict(t)}
        if method == "PUT" and path.startswith("/tasks/"):
            gid = path.split("/")[2]
            if self.w.faults.partial_fail_rate > 0 and self.w.rng.random() < self.w.faults.partial_fail_rate:
                self.w.metrics.partial_failures += 1
                raise AsanaError(f"simulated partial failure updating Asana task {gid}", status=503)
            t = self.w.asana_tasks[gid]
            if body:
                t.update(body)
            return {"data": dict(t)}
        return {"data": {}}

    def paginate(self, path: str, params: dict[str, Any]) -> list[dict[str, Any]]:
        self.w._maybe_network_fail("asana.paginate")
        if path == "/tasks":
            return [dict(self.w.asana_tasks[gid]) for gid in sorted(self.w.asana_tasks) if not self.w.asana_tasks[gid].get("completed")]
        return []

    def comments(self, gid: str) -> list[dict[str, Any]]:
        return []


class _SimNotionClient:
    def __init__(self, world: SimWorld) -> None:
        self.w = world

    def request(
        self,
        path: str,
        authorization: str,
        body: dict[str, Any] | None = None,
        method: str | None = None,
        capability: str = "콘텐츠 읽기",
    ) -> dict[str, Any]:
        self.w._maybe_network_fail("notion.request")
        clean_path = path.split("?", 1)[0]
        if clean_path == f"/data_sources/{NOTION_DS_ID}" and method is None:
            return {"object": "data_source", "id": NOTION_DS_ID, "properties": self.w.notion_schema}
        if clean_path == f"/data_sources/{NOTION_DS_ID}/query":
            results = [dict(self.w.notion_pages[pid]) for pid in sorted(self.w.notion_pages)]
            return {"object": "list", "results": results, "has_more": False, "next_cursor": None}
        if clean_path.startswith("/pages/") and clean_path.endswith("/markdown"):
            pid = clean_path.split("/")[2]
            return {"object": "page_markdown", "markdown": f"Spec for {pid}", "unknown_block_ids": []}
        if clean_path.startswith("/pages/"):
            pid = clean_path.split("/")[2]
            page = self.w.notion_pages.get(pid)
            if not page:
                raise notion.PageNotFound(f"missing page {pid}")
            if method == "PATCH" and body and "properties" in body:
                if self.w.faults.partial_fail_rate > 0 and self.w.rng.random() < self.w.faults.partial_fail_rate:
                    self.w.metrics.partial_failures += 1
                    raise notion.APIError(503, capability)
                for k, v in body["properties"].items():
                    if k == "Status" and "status" in v:
                        page["properties"]["Status"]["status"] = dict(v["status"])
            return dict(page)
        return {}


class _SimAgentProcessManager:
    def __init__(self, world: SimWorld) -> None:
        self.w = world

    def launch(self, cwd: str, prompt: str, tag: str, **kwargs: Any) -> str:
        if not tag.startswith("auto-") and self.w.faults.partial_fail_rate > 0 and self.w.rng.random() < self.w.faults.partial_fail_rate:
            self.w.metrics.partial_failures += 1
            raise RuntimeError(f"simulated partial failure launching agent {tag}")
        self.w._pid_seq += 1
        self.w._log_seq += 1
        log_dir = self.w.sim_root / "data" / "agents"
        log_dir.mkdir(parents=True, exist_ok=True)
        log_path = log_dir / f"{tag}-{self.w._log_seq:04d}.log"
        handle = f"{self.w._pid_seq} {log_path}"
        self.w.agents[handle] = {
            "alive": True,
            "exit_code": None,
            "started": self.w.clock.time(),
            "last_message": "",
            "hung": False,
        }
        return handle

    def agent_state(self, handle: str | None) -> tuple[bool, int | None]:
        ag = self.w.agents.get(handle or "")
        if not ag:
            return False, None
        return bool(ag["alive"]), ag["exit_code"]

    def started_at(self, handle: str | None) -> float | None:
        ag = self.w.agents.get(handle or "")
        return float(ag["started"]) if ag else None

    def window(self, handle: str | None) -> tuple[float | None, float | None]:
        ag = self.w.agents.get(handle or "")
        if not ag:
            return None, None
        end = None if ag["alive"] else ag.get("ended")
        return float(ag["started"]), end

    def stop(self, handle: str | None, wait_s: float = 5) -> bool:
        ag = self.w.agents.get(handle or "")
        if not ag or not ag["alive"]:
            return False
        ag["alive"] = False
        ag["exit_code"] = None
        ag["ended"] = self.w.clock.time()
        return True

    def last_message(
        self,
        handle: str | None,
        limit: int = 4000,
        *,
        final_only: bool = False,
        end: float | None = None,
    ) -> str:
        ag = self.w.agents.get(handle or "")
        if not ag:
            return ""
        return str(ag.get("last_message") or "")[:limit]

    def worktrees(self, repos: Sequence[tuple[str, str]]) -> list[dict[str, Any]]:
        wanted = {name for name, _ in repos}
        return [dict(self.w.worktrees[p]) for p in sorted(self.w.worktrees) if self.w.worktrees[p]["repo"] in wanted]

    def local_branches(self, repo_path: str) -> list[str]:
        return sorted(self.w.local_branches)

    def create_worktree(
        self,
        repo: str,
        repo_path: str,
        name: str,
        base: str | None,
        *,
        before_add: Callable[[], Any] | None = None,
    ) -> dict[str, Any]:
        wt_path = str(self.w.sim_root / "worktrees" / repo / name)
        if os.path.exists(wt_path):
            raise RuntimeError(f"{wt_path} already exists")
        if before_add is not None:
            before_add()
        Path(wt_path).mkdir(parents=True, exist_ok=True)
        branch = f"tp/{name}"
        base_name = base or "main"
        base_commits = list(self.w.branches.get(base_name, self.w.branches["main"]))
        self.w.branches[branch] = base_commits
        self.w.local_branches.add(branch)
        wt = {"branch": branch, "displayName": name, "id": wt_path, "path": wt_path, "repo": repo}
        self.w.worktrees[wt_path] = wt
        self.w.metrics.worktrees_created += 1
        return dict(wt)

    def checkout_worktree(self, repo: str, repo_path: str, name: str, branch: str) -> dict[str, Any]:
        wt_path = str(self.w.sim_root / "worktrees" / repo / name)
        Path(wt_path).mkdir(parents=True, exist_ok=True)
        self.w.local_branches.add(branch)
        wt = {"branch": branch, "displayName": name, "id": wt_path, "path": wt_path, "repo": repo}
        self.w.worktrees[wt_path] = wt
        return dict(wt)

    def mark_checkout(self, path: str) -> str:
        self.w._checkout_seq += 1
        cid = f"chk-{self.w._checkout_seq:04d}"
        self.w.checkout_ids[path] = cid
        return cid

    def owns_checkout(self, path: str, branch: str, checkout_id: str | None) -> bool:
        wt = self.w.worktrees.get(path)
        return bool(wt and checkout_id and wt["branch"] == branch and self.w.checkout_ids.get(path) == checkout_id)

    def remove_worktree(self, repo_path: str, path: str, force: bool = False) -> None:
        self.w.worktrees.pop(path, None)
        self.w.checkout_ids.pop(path, None)
        shutil.rmtree(path, ignore_errors=True)
        self.w.metrics.worktrees_removed += 1


def check_round_invariants(
    con: sqlite3.Connection,
    round_idx: int,
    *,
    extra_invariants: Sequence[Callable[[sqlite3.Connection, int], str | None]] = (),
) -> list[str]:
    """Verify structural and state-machine invariants after a tick round."""
    failures: list[str] = []
    valid_stages = {s.value for s in Stage}
    for t in con.execute("SELECT * FROM tickets ORDER BY gid").fetchall():
        st = t["stage"]
        if st not in valid_stages:
            failures.append(f"round {round_idx}: ticket {t['gid']} has invalid stage {st!r}")
        expected = staging.compute_stage(con, t)
        if st != expected:
            failures.append(f"round {round_idx}: ticket {t['gid']} stage={st!r} != compute_stage={expected!r}")

    # Unique active run per worktree path
    wt_counts = con.execute(
        """SELECT worktree_path, COUNT(*) c FROM runs
           WHERE state='active' AND removed_at IS NULL AND worktree_path IS NOT NULL
           GROUP BY worktree_path HAVING c > 1"""
    ).fetchall()
    for row in wt_counts:
        failures.append(f"round {round_idx}: duplicate active run on worktree {row['worktree_path']} ({row['c']})")

    # Concurrency bound (dispatched + in_progress + blocked <= max_active_runs)
    active = con.execute(
        "SELECT COUNT(*) c FROM tickets WHERE stage IN ('dispatched','in_progress','blocked')"
    ).fetchone()["c"]
    max_runs = int((config_io.effective_config(config_io.read_config(con))["settings"]).get("max_active_runs", 2))
    if active > max_runs:
        failures.append(f"round {round_idx}: active tickets {active} exceeded max_active_runs {max_runs}")

    # Valid release statuses and single active train release per day
    valid_rel = {s.value for s in ReleaseStatus}
    for rel in con.execute("SELECT id, status FROM releases ORDER BY id").fetchall():
        if rel["status"] not in valid_rel:
            failures.append(f"round {round_idx}: release #{rel['id']} invalid status {rel['status']!r}")
    dup_deploying = con.execute(
        "SELECT day, COUNT(*) c FROM releases WHERE mode IS NULL AND status='deploying' GROUP BY day HAVING c > 1"
    ).fetchall()
    for row in dup_deploying:
        failures.append(f"round {round_idx}: multiple deploying train rows on {row['day']}")

    # No PR marked live in prod while not MERGED
    bad_prod = con.execute(
        "SELECT url, state, prod_at FROM prs WHERE prod_at IS NOT NULL AND state != ?",
        (PRState.MERGED,),
    ).fetchall()
    for row in bad_prod:
        failures.append(f"round {round_idx}: PR {row['url']} has prod_at={row['prod_at']} with state={row['state']}")

    for check_fn in extra_invariants:
        if msg := check_fn(con, round_idx):
            failures.append(f"round {round_idx}: {msg}")
    return failures


class DstHarness:
    """Orchestrate deterministic multi-round simulation runs with full recording."""

    @staticmethod
    def run(
        *,
        seed: int,
        rounds: int = 30,
        faults: FaultProfile | None = None,
        start_utc: datetime = DEFAULT_START_UTC,
        step_seconds: int = 300,
        extra_invariants: Sequence[Callable[[sqlite3.Connection, int], str | None]] = (),
        stop_on_failure: bool = True,
    ) -> SimulationReport:
        profile = faults or FaultProfile()
        sim_root = Path(tempfile.mkdtemp(prefix="tp-dst-sim-")).resolve()
        try:
            with _isolated_env(sim_root):
                con = storage_db.db()
                clock = VirtualClock(start_utc)
                _seed_world_db(con, sim_root, start_iso=clock.now_iso())
                world = SimWorld(seed=seed, clock=clock, sim_root=sim_root, faults=profile)
                unwrapped_eff = world.build_effects()
                recorder = EffectRecorder(clock=clock, path_root=str(sim_root))
                recorded_eff = recorder.wrap(unwrapped_eff)
                driver_eff = unwrapped_eff

                round_records: list[RoundRecord] = []
                round_digests: list[str] = []
                failures: list[str] = []

                for r_idx in range(rounds):
                    tick.run_tick(effects=recorded_eff)
                    with use_effects(driver_eff):
                        actions = world.step_driver(con)
                        apply_driver_actions(con, actions)
                    digest = compute_db_digest(con, sim_root)
                    round_digests.append(digest)
                    round_records.append(
                        RoundRecord(
                            round_idx=r_idx,
                            clock_iso=clock.now_iso(),
                            driver_actions=actions,
                            digest=digest,
                        )
                    )
                    inv_errs = check_round_invariants(con, r_idx, extra_invariants=extra_invariants)
                    if inv_errs:
                        failures.extend(inv_errs)
                        if stop_on_failure:
                            break
                    clock.advance(step_seconds)

                world.metrics.releases_done = con.execute(
                    "SELECT COUNT(*) FROM releases WHERE status='done'"
                ).fetchone()[0]
                final_digest = round_digests[-1] if round_digests else compute_db_digest(con, sim_root)
                trace = SimulationTrace(
                    seed=seed,
                    start_iso=start_utc.isoformat(),
                    step_seconds=step_seconds,
                    faults=profile,
                    rounds=round_records,
                    recorded_effects=list(recorder.events),
                )
                return SimulationReport(
                    seed=seed,
                    rounds_run=len(round_records),
                    final_state_digest=final_digest,
                    round_digests=round_digests,
                    failures=failures,
                    metrics=world.metrics,
                    trace=trace,
                )
        finally:
            shutil.rmtree(sim_root, ignore_errors=True)


def _replay_error_factories() -> dict[str, Callable[[str, dict[str, Any]], Exception]]:
    return {
        "AsanaError": lambda msg, meta: AsanaError(msg, status=meta.get("status")),
        "NotionError": lambda msg, _meta: notion.NotionError(msg),
        "PageNotFound": lambda msg, _meta: notion.PageNotFound(msg),
        "UncertainWrite": lambda msg, _meta: notion.UncertainWrite(msg),
        "APIError": lambda msg, meta: notion.APIError(int(meta.get("status", 500))),
        "GitHubNotConnected": lambda _msg, _meta: GitHubNotConnected(),
    }


def save_trace(trace: SimulationTrace, path: Path) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(trace.to_json(), encoding="utf-8")


def load_trace(path: Path) -> SimulationTrace:
    return SimulationTrace.from_json(path.read_text(encoding="utf-8"))


def replay_trace(
    trace: SimulationTrace,
    *,
    extra_invariants: Sequence[Callable[[sqlite3.Connection, int], str | None]] = (),
) -> ReplayReport:
    """Replay a recorded SimulationTrace in a fresh isolated DB/temp dir without SimWorld or RNG."""
    sim_root = Path(tempfile.mkdtemp(prefix="tp-dst-replay-")).resolve()
    try:
        with _isolated_env(sim_root):
            con = storage_db.db()
            start_dt = datetime.fromisoformat(trace.start_iso)
            clock = VirtualClock(start_dt)
            _seed_world_db(con, sim_root, start_iso=clock.now_iso())

            def on_replay(ev: RecordedEffect, result: Any) -> None:
                if ev.domain == "agent" and ev.ok:
                    if ev.op in ("create_worktree", "checkout_worktree") and isinstance(result, Mapping):
                        Path(str(result["path"])).mkdir(parents=True, exist_ok=True)
                    elif ev.op == "remove_worktree":
                        raw_path = str(ev.args["path"]).replace("<SIM_ROOT>", str(sim_root))
                        shutil.rmtree(raw_path, ignore_errors=True)

            replayer = EffectReplayer(
                trace.recorded_effects,
                clock=clock,
                path_root=str(sim_root),
                error_factories=_replay_error_factories(),
                on_replay=on_replay,
            )
            replay_eff = replayer.build_effects(deterministic=True)

            round_digests: list[str] = []
            failures: list[str] = []
            for r_rec in trace.rounds:
                tick.run_tick(effects=replay_eff)
                if replayer.last_mismatch is not None:
                    raise replayer.last_mismatch
                with use_effects(replay_eff):
                    apply_driver_actions(con, r_rec.driver_actions)
                digest = compute_db_digest(con, sim_root)
                round_digests.append(digest)
                inv_errs = check_round_invariants(con, r_rec.round_idx, extra_invariants=extra_invariants)
                if inv_errs:
                    failures.extend(inv_errs)
                clock.advance(trace.step_seconds)

            final_digest = round_digests[-1] if round_digests else compute_db_digest(con, sim_root)
            return ReplayReport(
                seed=trace.seed,
                rounds_run=len(trace.rounds),
                final_state_digest=final_digest,
                round_digests=round_digests,
                failures=failures,
                consumed_effects=replayer.consumed(),
                remaining_effects=replayer.remaining(),
            )
    finally:
        shutil.rmtree(sim_root, ignore_errors=True)


# Ensure automation module stays imported cleanly without unused-import lint
_ = automation.AUTOMATIONS
