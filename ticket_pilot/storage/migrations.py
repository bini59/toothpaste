"""Upgrade the schema and import settings from older installations."""

from __future__ import annotations

import json
import re
import sqlite3
from contextlib import contextmanager
from enum import StrEnum

from ..domain import (
    BlockReason,
    ChatRole,
    CheckStatus,
    CleanupAgentVerdict,
    CleanupStatus,
    ConfigCheckStatus,
    GardenerProposalStatus,
    GardenerRunStatus,
    NotificationPriority,
    PRMergeable,
    PRState,
    ReleaseStatus,
    ReviewFindingStatus,
    ReviewVerdict,
    RoutineNotifyMode,
    RoutineRunStatus,
    RoutineScheduleKind,
    RunOrigin,
    RunState,
    Stage,
    StagingDiffVerdict,
    TicketSource,
    TriggerSource,
    WorkspaceStatus,
    infer_block_reason,
    sql_check_in,
)
from .records import event, infer_notification_priority, meta_get, meta_set, now
from .schema import (
    CHAT_BTW_METRICS_TABLES,
    CHAT_FTS_TABLE,
    CHAT_FTS_TRIGGERS,
    GARDENER_TABLES,
    GLOBAL_CHAT_TABLES,
    MODEL_EVAL_TABLES,
    NOTION_KEY_TABLES,
    PROJECT_MEMORY_TABLES,
    PROJECT_TABLES,
    PUSH_SUBSCRIPTION_TABLES,
    REVIEW_FINDINGS_TABLES,
    ROUTINE_TABLES,
    SCHEMA,
    SCHEMA_VERSION,
)

UNSORTED = "unsorted"
TOKEN_COLUMNS = ("input_tokens", "cache_read_tokens", "cache_write_tokens", "output_tokens")


def project_slug(name: object, gid: object = None) -> str:
    s = re.sub(r"[^a-z0-9]+", "-", str(name or "").lower()).strip("-")[:40].strip("-")
    return s or (f"asana-{gid}" if gid else "project")


def norm_projects(projects: list) -> list:
    """Projects in the pre-TP-91 shape (asana_gid only: old exports, the migration) get a source and a unique id.
    Deterministic, so the migration and an import of the same old export give the same ids."""
    if all(isinstance(p, dict) and p.get("id") and p.get("source") for p in projects):
        return projects
    taken = {UNSORTED} | {str(p["id"]) for p in projects if isinstance(p, dict) and p.get("id")}
    out = []
    for p in projects:
        if not isinstance(p, dict):
            out.append(p)  # validate() reports it
            continue
        p = dict(p)
        if p.get("asana_gid") is not None:
            p["asana_gid"] = str(p["asana_gid"])
        p.setdefault("source", "asana" if p.get("asana_gid") else "none")
        if not p.get("id"):
            base = i = project_slug(p.get("name"), p.get("asana_gid"))
            n = 2
            while i in taken:
                i, n = f"{base}-{n}", n + 1
            p["id"] = i
            taken.add(i)
        out.append(p)
    return out


_COLUMNS = {
    "notifications": {
        "history_id": "TEXT",
        "priority": f"TEXT {sql_check_in('priority', NotificationPriority)}",
    },
    "notion_status_queue": {"next_attempt_at": "REAL NOT NULL DEFAULT 0"},
    # source: NULL = AI review, 'check' = tp check failure sent back to the agent through the same rework flow
    "reviews": {"rework_at": "TEXT", "source": "TEXT", "manual": "INTEGER", "agent_log": "TEXT"},
    # attempt: checks.py reruns a head once when tp could not run its checks (error)
    "checks": {"attempt": "INTEGER"},
    # cleanup.py: when the ticket worktree was removed after its change was seen in production
    # TOOTHPASTE-601: agent_json = pinned pool agent combo JSON ({tool, model, effort, ultracode}) for this run
    "runs": {
        "removed_at": "TEXT",
        "block_reason": f"TEXT {sql_check_in('block_reason', BlockReason)}",
        "agent_json": "TEXT",
    },
    # reply: the owner's dashboard answer to a BLOCKED agent; tp dispatch relaunches the agent with it, then clears it
    # check_override(_sha): the owner's reason for approving a head whose tp checks did not pass (only that head commit)
    "tickets": {"approve_requested_at": "TEXT", "approve_error": "TEXT", "reply": "TEXT",
                "check_override": "TEXT", "check_override_sha": "TEXT",
                # review_override(_sha): the owner's reason for approving a head the AI review did not approve (TP-99)
                "review_override": "TEXT", "review_override_sha": "TEXT",
                # milestone.py: participation and the head the AI approval auto-merged once
                "in_milestone": "INTEGER", "auto_approved_sha": "TEXT",
                # A Notion milestone page lives outside the task DB. Keep its link or a per-task relation error.
                "parent_url": "TEXT", "milestone_error": "TEXT",
                # milestone tickets: when the owner pressed 마일스톤 작업 완료 (cleared again when a subtask comes in)
                "ms_done_at": "TEXT",
                # pipeline.restage: when the stage became done/closed (NULL again once reopened); the board hides old ones
                "done_at": "TEXT"},
    # mergeable: GitHub MERGEABLE | CONFLICTING | NULL (not computed yet; GitHub answers UNKNOWN lazily)
    "prs": {"base": "TEXT", "merged_at": "TEXT", "merge_sha": "TEXT",
            "release_id": "INTEGER REFERENCES releases(id) ON DELETE SET NULL",
            "mergeable": f"TEXT {sql_check_in('mergeable', PRMergeable)}",
            # track.py: production verification for merged PRs outside the release train
            "prod_at": "TEXT", "prod_note": "TEXT", "track_sha": "TEXT",
            # review.resolve_conflict: head commit the agent was relaunched on to resolve a base-branch conflict
            "conflict_sha": "TEXT", "conflict_at": "TEXT"},
    # chat.py: JSON list of {name, file, size, type} for user and assistant files in data/chat-uploads/<conv>/
    "chat_messages": {"attachments": "TEXT", "input_tokens": "INTEGER", "cache_read_input_tokens": "INTEGER",
                      "cache_creation_input_tokens": "INTEGER", "output_tokens": "INTEGER",
                      "context_tokens": "INTEGER", "before_context_tokens": "INTEGER", "compaction_id": "INTEGER",
                      "claude_session_id": "TEXT"},
    # TP-91: conversations belong to a project (several repos), not a repo
    # TP-103: read_id = the last assistant message the owner saw (unread = finished replies after it)
    # TOOTHPASTE-480: is_main = 1 marks the project's single main conversation (0 = read-only archive)
    # TOOTHPASTE-521: agent_json = optional per-conversation agent override JSON ({tool, model, effort, ultracode})
    "chat_conversations": {"project_id": "TEXT", "read_id": "INTEGER", "is_main": "INTEGER NOT NULL DEFAULT 0",
                           "agent_json": "TEXT"},
    # TOOTHPASTE-628: single main global chat conversation (0 = read-only archive) and attachments
    "global_chat_conversations": {"is_main": "INTEGER NOT NULL DEFAULT 0"},
    "global_chat_messages": {"attachments": "TEXT"},
    # TOOTHPASTE-123: metric token totals split into input / cache read / cache write / output (tokens = the sum).
    # Executions measured before the split are read again by metrics_usage.collect; split_unreadable = 1 once that
    # re-read found no session file or a different total (the row keeps its earlier total only). Review shares keep
    # their four columns (the old code inserts positionally); their split is the new metric_review_token_split table
    # TOOTHPASTE-571: model, effort, ultracode metadata from runner .log.json
    "metric_agent_runs": dict.fromkeys(TOKEN_COLUMNS, "INTEGER") | {
        "split_unreadable": "INTEGER",
        "subagent_calls": "INTEGER",
        "subagent_tokens": "INTEGER",
        "model": "TEXT",
        "effort": "TEXT",
        "ultracode": "INTEGER",
    },
    # deploy.py (배포 page): mode NULL = the weekday train. state_json = resumable step state, lock_until = tick claim
    "releases": {"mode": "TEXT", "ticket_gid": "TEXT", "step": "TEXT", "state_json": "TEXT", "version": "TEXT",
                 "requested_at": "TEXT", "lock_until": "TEXT"},
    # TOOTHPASTE-196: GitHub Actions created_at for CI/CD queue time (created_at -> run_started_at on attempt 1)
    "metric_ci_runs": {"created_at": "REAL"},
    # TOOTHPASTE-309: structured correlation keys and payload on events
    "events": {"tick_id": "TEXT", "run_id": "INTEGER", "data_json": "TEXT"},
}


def _cols(con, table) -> set:
    return {r[1] for r in con.execute(f"PRAGMA table_info({table})")}


@contextmanager
def _write(con):
    # Check migration markers again once other writers are excluded. Roll back DDL and data together.
    with con:
        if not con.in_transaction:
            con.execute("BEGIN IMMEDIATE")
        yield


def _migrate_projects(con, refresh_project_map):
    """TP-91: config_projects / config_project_repos keyed by asana_gid -> by the project's own id (norm_projects).
    project_map is a derived copy: recreated with project_id and refilled from the new tables.
    One write transaction (re-checked under the lock): a failure leaves the old tables, and a concurrent process
    (tick vs dashboard right after a deploy) migrates once."""
    if "id" in _cols(con, "config_projects"):
        return
    con.commit()
    with _write(con):
        if "id" not in _cols(con, "config_projects"):
            _rebuild_projects(con, refresh_project_map)


def _rebuild_projects(con, refresh_project_map):
    old = [dict(r) for r in con.execute("SELECT * FROM config_projects ORDER BY pos")]
    links = [dict(r) for r in con.execute("SELECT * FROM config_project_repos ORDER BY pos")]
    projects = norm_projects([{"asana_gid": p["asana_gid"], "name": p["name"]} for p in old])
    ids = {p["asana_gid"]: p["id"] for p in projects}
    con.execute("DROP TABLE config_project_repos")
    con.execute("DROP TABLE config_projects")
    con.execute("DROP TABLE IF EXISTS project_map")
    for ddl in PROJECT_TABLES.split(";"):  # not executescript: that commits, this must stay one transaction
        if ddl.strip():
            con.execute(ddl)
    for p, o in zip(projects, old):
        con.execute("INSERT INTO config_projects(id,pos,name,source,asana_gid,extra) VALUES(?,?,?,?,?,?)",
                    (p["id"], o["pos"], o["name"], p["source"], o["asana_gid"], o["extra"]))
    for r in links:
        if r["asana_gid"] in ids:
            con.execute("INSERT OR REPLACE INTO config_project_repos(project_id,repo,pos,role,is_default) VALUES(?,?,?,?,?)",
                        (ids[r["asana_gid"]], r["repo"], r["pos"], r["role"], r["is_default"]))
    refresh_project_map(con)
    if old:
        event(con, "config", f"프로젝트 {len(old)}개에 id를 붙였어요 (TP-91): "
              + ", ".join(f"{p['name']} → {p['id']}" for p in projects))


def _missing_columns(con):
    for table, cols in _COLUMNS.items():
        have = _cols(con, table)
        for col, typ in cols.items():
            if col not in have:
                yield table, col, typ


_ROUTINE_OBJECTS = frozenset(re.findall(r"CREATE\s+(?:TABLE|INDEX)\s+IF\s+NOT\s+EXISTS\s+(\w+)", ROUTINE_TABLES, re.I))
_REVIEW_FINDINGS_OBJECTS = frozenset(
    re.findall(r"CREATE\s+(?:TABLE|INDEX)\s+IF\s+NOT\s+EXISTS\s+(\w+)", REVIEW_FINDINGS_TABLES, re.I)
)
_GARDENER_OBJECTS = frozenset(
    re.findall(r"CREATE\s+(?:TABLE|INDEX)\s+IF\s+NOT\s+EXISTS\s+(\w+)", GARDENER_TABLES, re.I)
)
_PUSH_SUBSCRIPTION_OBJECTS = frozenset(
    re.findall(r"CREATE\s+(?:TABLE|INDEX)\s+IF\s+NOT\s+EXISTS\s+(\w+)", PUSH_SUBSCRIPTION_TABLES, re.I)
)
_PROJECT_MEMORY_OBJECTS = frozenset(
    re.findall(r"CREATE\s+(?:TABLE|INDEX)\s+IF\s+NOT\s+EXISTS\s+(\w+)", PROJECT_MEMORY_TABLES, re.I)
)
_CHAT_BTW_METRICS_OBJECTS = frozenset(
    re.findall(r"CREATE\s+(?:TABLE|INDEX)\s+IF\s+NOT\s+EXISTS\s+(\w+)", CHAT_BTW_METRICS_TABLES, re.I)
)
_GLOBAL_CHAT_OBJECTS = frozenset(
    re.findall(r"CREATE\s+(?:TABLE|INDEX)\s+IF\s+NOT\s+EXISTS\s+(\w+)", GLOBAL_CHAT_TABLES, re.I)
)
_MODEL_EVAL_OBJECTS = frozenset(
    re.findall(r"CREATE\s+(?:TABLE|INDEX)\s+IF\s+NOT\s+EXISTS\s+(\w+)", MODEL_EVAL_TABLES, re.I)
)
_NOTION_KEY_OBJECTS = frozenset(
    re.findall(r"CREATE\s+(?:TABLE|INDEX)\s+IF\s+NOT\s+EXISTS\s+(\w+)", NOTION_KEY_TABLES, re.I)
)
_CHAT_FTS_TRIGGER_NAMES = frozenset(name for name, _ in CHAT_FTS_TRIGGERS)
_EVENTS_INDEXES = frozenset({"events_tick_id", "events_run_id"})
_CHAT_MAIN_INDEX = "chat_conversations_project_main"
_GLOBAL_CHAT_MAIN_INDEX = "global_chat_conversations_main"


def _ensure_tables(con, ddl_sql: str, objects: frozenset[str]):
    existing = {r[0] for r in con.execute("SELECT name FROM sqlite_master WHERE type IN ('table', 'index')")}
    if objects <= existing:
        return
    with _write(con):
        existing = {r[0] for r in con.execute("SELECT name FROM sqlite_master WHERE type IN ('table', 'index')")}
        if objects <= existing:
            return
        for ddl in ddl_sql.split(";"):  # not executescript: that commits, this must stay one transaction
            if ddl.strip():
                con.execute(ddl)


def _ensure_routine_tables(con):
    _ensure_tables(con, ROUTINE_TABLES, _ROUTINE_OBJECTS)


def _ensure_review_findings_tables(con):
    _ensure_tables(con, REVIEW_FINDINGS_TABLES, _REVIEW_FINDINGS_OBJECTS)


def _ensure_gardener_tables(con):
    _ensure_tables(con, GARDENER_TABLES, _GARDENER_OBJECTS)


def _ensure_push_subscription_tables(con):
    _ensure_tables(con, PUSH_SUBSCRIPTION_TABLES, _PUSH_SUBSCRIPTION_OBJECTS)


def _ensure_project_memory_tables(con):
    _ensure_tables(con, PROJECT_MEMORY_TABLES, _PROJECT_MEMORY_OBJECTS)


def _ensure_chat_btw_metrics_tables(con):
    _ensure_tables(con, CHAT_BTW_METRICS_TABLES, _CHAT_BTW_METRICS_OBJECTS)


def _ensure_global_chat_tables(con):
    _ensure_tables(con, GLOBAL_CHAT_TABLES, _GLOBAL_CHAT_OBJECTS)


def _ensure_model_eval_tables(con):
    _ensure_tables(con, MODEL_EVAL_TABLES, _MODEL_EVAL_OBJECTS)


def _ensure_notion_key_tables(con):
    _ensure_tables(con, NOTION_KEY_TABLES, _NOTION_KEY_OBJECTS)


def _chat_fts_ready(con) -> bool:
    has_table = (
        con.execute("SELECT 1 FROM sqlite_master WHERE type='table' AND name='chat_messages_fts'").fetchone()
        is not None
    )
    if not has_table:
        return False
    triggers = {r[0] for r in con.execute("SELECT name FROM sqlite_master WHERE type='trigger'")}
    return _CHAT_FTS_TRIGGER_NAMES <= triggers


def _ensure_chat_fts(con):
    """Create chat_messages_fts + sync triggers and backfill existing chat_messages (idempotent)."""
    if _chat_fts_ready(con):
        return
    with _write(con):
        if _chat_fts_ready(con):
            return
        con.execute(CHAT_FTS_TABLE)
        for _, trigger_ddl in CHAT_FTS_TRIGGERS:
            con.execute(trigger_ddl)
        con.execute(
            """INSERT INTO chat_messages_fts(rowid, text)
               SELECT id, text FROM chat_messages
               WHERE text IS NOT NULL AND role IN ('user', 'assistant')
                 AND id NOT IN (SELECT rowid FROM chat_messages_fts)"""
        )


def _backfill_block_reason(con):
    rows = con.execute("SELECT id, ws_comment FROM runs WHERE block_reason IS NULL AND ws_comment IS NOT NULL").fetchall()
    updates = []
    for r in rows:
        reason = infer_block_reason(r["ws_comment"])
        if reason is not None:
            updates.append((reason.value, r["id"]))
    if updates:
        con.executemany("UPDATE runs SET block_reason=? WHERE id=?", updates)


def _parse_schema_ddls() -> tuple[dict[str, str], dict[str, list[str]]]:
    """Extract canonical CREATE TABLE DDLs (by table) and CREATE INDEX DDLs (by table) from SCHEMA."""
    tables: dict[str, str] = {}
    indexes: dict[str, list[str]] = {}
    pos = 0
    n = len(SCHEMA)
    table_re = re.compile(r"CREATE\s+TABLE\s+IF\s+NOT\s+EXISTS\s+(\w+)\s*\(", re.I)
    index_re = re.compile(r"CREATE\s+INDEX\s+IF\s+NOT\s+EXISTS\s+\w+\s+ON\s+(\w+)\s*\(", re.I)

    def _scan_stmt_end(start_paren: int) -> int:
        depth = 0
        i = start_paren
        in_sq = False
        while i < n:
            ch = SCHEMA[i]
            if in_sq:
                if ch == "'":
                    if i + 1 < n and SCHEMA[i + 1] == "'":
                        i += 2
                        continue
                    in_sq = False
            elif ch == "'":
                in_sq = True
            elif ch == "-" and i + 1 < n and SCHEMA[i + 1] == "-":
                nl = SCHEMA.find("\n", i)
                i = n if nl == -1 else nl + 1
                continue
            elif ch == "(":
                depth += 1
            elif ch == ")":
                depth -= 1
                if depth == 0:
                    semi = SCHEMA.find(";", i + 1)
                    return n if semi == -1 else semi + 1
            i += 1
        return n

    while pos < n:
        tm = table_re.search(SCHEMA, pos)
        im = index_re.search(SCHEMA, pos)
        if tm and (not im or tm.start() < im.start()):
            end = _scan_stmt_end(tm.end() - 1)
            tables[tm.group(1)] = SCHEMA[tm.start():end].rstrip(";")
            pos = end
        elif im:
            end = _scan_stmt_end(im.end() - 1)
            indexes.setdefault(im.group(1), []).append(SCHEMA[im.start():end].rstrip(";"))
            pos = end
        else:
            break
    return tables, indexes


_SCHEMA_TABLES, _SCHEMA_INDEXES = _parse_schema_ddls()


def _enum_vals(enum_cls: type[StrEnum]) -> str:
    return ", ".join(f"'{m.value}'" for m in enum_cls)


_EXPECTED_CHECKS: dict[str, tuple[str, ...]] = {
    "config_projects": (sql_check_in("source", TicketSource),),
    "tickets": (sql_check_in("stage", Stage),),
    "notion_status_queue": (sql_check_in("stage", Stage, nullable=False, extra=("milestone_done",)),),
    "config_check_runs": (sql_check_in("status", ConfigCheckStatus),),
    "runs": (
        sql_check_in("ws_status", WorkspaceStatus),
        sql_check_in("block_reason", BlockReason),
        sql_check_in("state", RunState),
        sql_check_in("origin", RunOrigin),
    ),
    "prs": (
        sql_check_in("state", PRState),
        sql_check_in("mergeable", PRMergeable),
    ),
    "reviews": (sql_check_in("verdict", ReviewVerdict),),
    "notifications": (sql_check_in("priority", NotificationPriority),),
    "staging_diffs": (sql_check_in("verdict", StagingDiffVerdict),),
    "cleanups": (
        sql_check_in("status", CleanupStatus),
        sql_check_in("agent_verdict", CleanupAgentVerdict),
    ),
    "checks": (sql_check_in("status", CheckStatus),),
    "releases": (sql_check_in("status", ReleaseStatus),),
    "chat_messages": (sql_check_in("role", ChatRole),),
    "routines": (
        sql_check_in("schedule_kind", RoutineScheduleKind, nullable=False),
        sql_check_in("notify_mode", RoutineNotifyMode, nullable=False),
        sql_check_in("last_status", RoutineRunStatus),
    ),
    "routine_runs": (
        sql_check_in("trigger", TriggerSource, nullable=False),
        sql_check_in("status", RoutineRunStatus, nullable=False),
    ),
    "routine_builder_messages": ("CHECK (role IN ('user', 'assistant'))",),
    "global_chat_messages": ("CHECK (role IN ('user', 'assistant', 'reset'))",),
    "review_findings": (sql_check_in("status", ReviewFindingStatus, nullable=False),),
    "gardener_runs": (
        sql_check_in("trigger", TriggerSource, nullable=False),
        sql_check_in("status", GardenerRunStatus, nullable=False),
    ),
    "gardener_proposals": (sql_check_in("status", GardenerProposalStatus, nullable=False),),
}

_EXPECTED_FKS: dict[str, set[tuple[str, str, str]]] = {
    "config_project_repos": {("project_id", "config_projects", "CASCADE")},
    "runs": {("ticket_gid", "tickets", "CASCADE")},
    "prs": {("run_id", "runs", "SET NULL"), ("ticket_gid", "tickets", "CASCADE"), ("release_id", "releases", "SET NULL")},
    "reviews": {("pr_url", "prs", "CASCADE"), ("ticket_gid", "tickets", "SET NULL")},
    "ticket_history_event_details": {("event_id", "events", "CASCADE")},
    "checks": {("pr_url", "prs", "CASCADE"), ("ticket_gid", "tickets", "SET NULL")},
    "chat_messages": {("conversation_id", "chat_conversations", "CASCADE")},
    "routine_runs": {("routine_id", "routines", "CASCADE")},
    "routine_builder_chats": {("routine_id", "routines", "SET NULL")},
    "routine_builder_messages": {("chat_id", "routine_builder_chats", "CASCADE")},
    "global_chat_messages": {("conversation_id", "global_chat_conversations", "CASCADE")},
    "review_findings": {("review_id", "reviews", "CASCADE")},
    "gardener_proposals": {("run_id", "gardener_runs", "SET NULL")},
}

_REBUILD_ORDER = (
    "config_projects",
    "config_project_repos",
    "tickets",
    "notion_status_queue",
    "config_check_runs",
    "releases",
    "runs",
    "prs",
    "reviews",
    "review_findings",
    "checks",
    "ticket_history_event_details",
    "notifications",
    "staging_diffs",
    "cleanups",
    "chat_messages",
    "routines",
    "routine_runs",
    "routine_builder_chats",
    "routine_builder_messages",
    "global_chat_conversations",
    "global_chat_messages",
    "gardener_runs",
    "gardener_proposals",
)


def _tables_missing_constraints(con) -> list[str]:
    sql_by_name = {
        r[0]: r[1] or ""
        for r in con.execute("SELECT name, sql FROM sqlite_master WHERE type='table'")
    }
    missing: list[str] = []
    for table in _REBUILD_ORDER:
        ddl = sql_by_name.get(table)
        if ddl is None:
            continue
        expected_checks = _EXPECTED_CHECKS.get(table, ())
        if any(chk not in ddl for chk in expected_checks):
            missing.append(table)
            continue
        expected_fks = _EXPECTED_FKS.get(table, set())
        if expected_fks:
            actual_fks = {(r[3], r[2], r[6].upper()) for r in con.execute(f"PRAGMA foreign_key_list({table})")}
            if not expected_fks <= actual_fks:
                missing.append(table)
    return missing


def _sanitize_legacy_data(con) -> None:
    """Normalize invalid legacy enum strings and clean dangling foreign keys before table rebuild."""
    # Enum values
    con.execute(
        f"UPDATE config_projects SET source = CASE WHEN asana_gid IS NOT NULL AND asana_gid != '' THEN 'asana' ELSE 'none' END "
        f"WHERE source IS NOT NULL AND source NOT IN ({_enum_vals(TicketSource)})"
    )
    con.execute(f"UPDATE tickets SET stage=NULL WHERE stage IS NOT NULL AND stage NOT IN ({_enum_vals(Stage)})")
    con.execute(f"DELETE FROM notion_status_queue WHERE stage != 'milestone_done' AND stage NOT IN ({_enum_vals(Stage)})")
    con.execute(f"UPDATE config_check_runs SET status='error' WHERE status IS NOT NULL AND status NOT IN ({_enum_vals(ConfigCheckStatus)})")
    con.execute(f"UPDATE runs SET ws_status=NULL WHERE ws_status IS NOT NULL AND ws_status NOT IN ({_enum_vals(WorkspaceStatus)})")
    con.execute(f"UPDATE runs SET block_reason=NULL WHERE block_reason IS NOT NULL AND block_reason NOT IN ({_enum_vals(BlockReason)})")
    _backfill_block_reason(con)
    con.execute(f"UPDATE runs SET state='abandoned' WHERE state IS NOT NULL AND state NOT IN ({_enum_vals(RunState)})")
    con.execute(f"UPDATE runs SET origin=NULL WHERE origin IS NOT NULL AND origin NOT IN ({_enum_vals(RunOrigin)})")
    con.execute(f"UPDATE prs SET state='CLOSED' WHERE state IS NOT NULL AND state NOT IN ({_enum_vals(PRState)})")
    con.execute(f"UPDATE prs SET mergeable=NULL WHERE mergeable IS NOT NULL AND mergeable NOT IN ({_enum_vals(PRMergeable)})")
    con.execute(f"UPDATE reviews SET verdict='blocked' WHERE verdict IS NOT NULL AND verdict NOT IN ({_enum_vals(ReviewVerdict)})")
    bad_notifs = con.execute(
        f"SELECT id, kind, title FROM notifications WHERE priority IS NOT NULL AND priority NOT IN ({_enum_vals(NotificationPriority)})"
    ).fetchall()
    if bad_notifs:
        con.executemany(
            "UPDATE notifications SET priority=? WHERE id=?",
            [(infer_notification_priority(r["kind"], r["title"]), r["id"]) for r in bad_notifs],
        )
    con.execute(f"UPDATE staging_diffs SET verdict='error' WHERE verdict IS NOT NULL AND verdict NOT IN ({_enum_vals(StagingDiffVerdict)})")
    con.execute(f"UPDATE cleanups SET status='error' WHERE status IS NOT NULL AND status NOT IN ({_enum_vals(CleanupStatus)})")
    con.execute(f"UPDATE cleanups SET agent_verdict=NULL WHERE agent_verdict IS NOT NULL AND agent_verdict NOT IN ({_enum_vals(CleanupAgentVerdict)})")
    con.execute(f"UPDATE checks SET status='error' WHERE status IS NOT NULL AND status NOT IN ({_enum_vals(CheckStatus)})")
    con.execute(f"UPDATE releases SET status='failed' WHERE status IS NOT NULL AND status NOT IN ({_enum_vals(ReleaseStatus)})")
    con.execute(f"UPDATE chat_messages SET role=NULL WHERE role IS NOT NULL AND role NOT IN ({_enum_vals(ChatRole)})")
    con.execute(f"UPDATE routines SET schedule_kind='interval' WHERE schedule_kind NOT IN ({_enum_vals(RoutineScheduleKind)})")
    con.execute(f"UPDATE routines SET notify_mode='always' WHERE notify_mode NOT IN ({_enum_vals(RoutineNotifyMode)})")
    con.execute(f"UPDATE routines SET last_status=NULL WHERE last_status IS NOT NULL AND last_status NOT IN ({_enum_vals(RoutineRunStatus)})")
    con.execute(f"UPDATE routine_runs SET trigger='schedule' WHERE trigger NOT IN ({_enum_vals(TriggerSource)})")
    con.execute(f"UPDATE routine_runs SET status='failed' WHERE status NOT IN ({_enum_vals(RoutineRunStatus)})")
    con.execute("UPDATE routine_builder_messages SET role='assistant' WHERE role NOT IN ('user', 'assistant')")
    con.execute("UPDATE global_chat_messages SET role='assistant' WHERE role NOT IN ('user', 'assistant', 'reset')")
    con.execute(f"UPDATE review_findings SET status='open' WHERE status NOT IN ({_enum_vals(ReviewFindingStatus)})")
    con.execute(f"UPDATE gardener_runs SET trigger='schedule' WHERE trigger NOT IN ({_enum_vals(TriggerSource)})")
    con.execute(f"UPDATE gardener_runs SET status='failed' WHERE status NOT IN ({_enum_vals(GardenerRunStatus)})")
    con.execute(f"UPDATE gardener_proposals SET status='pending' WHERE status NOT IN ({_enum_vals(GardenerProposalStatus)})")

    # Dangling foreign keys
    con.execute("DELETE FROM config_project_repos WHERE project_id IS NOT NULL AND project_id NOT IN (SELECT id FROM config_projects)")
    con.execute("UPDATE runs SET ticket_gid=NULL WHERE ticket_gid IS NOT NULL AND ticket_gid NOT IN (SELECT gid FROM tickets)")
    con.execute("UPDATE prs SET run_id=NULL WHERE run_id IS NOT NULL AND run_id NOT IN (SELECT id FROM runs)")
    con.execute("UPDATE prs SET ticket_gid=NULL WHERE ticket_gid IS NOT NULL AND ticket_gid NOT IN (SELECT gid FROM tickets)")
    con.execute("UPDATE prs SET release_id=NULL WHERE release_id IS NOT NULL AND release_id NOT IN (SELECT id FROM releases)")
    con.execute("UPDATE reviews SET pr_url=NULL WHERE pr_url IS NOT NULL AND pr_url NOT IN (SELECT url FROM prs)")
    con.execute("UPDATE reviews SET ticket_gid=NULL WHERE ticket_gid IS NOT NULL AND ticket_gid NOT IN (SELECT gid FROM tickets)")
    con.execute("DELETE FROM checks WHERE pr_url IS NOT NULL AND pr_url NOT IN (SELECT url FROM prs)")
    con.execute("UPDATE checks SET ticket_gid=NULL WHERE ticket_gid IS NOT NULL AND ticket_gid NOT IN (SELECT gid FROM tickets)")
    con.execute("DELETE FROM ticket_history_event_details WHERE event_id NOT IN (SELECT id FROM events)")
    con.execute("DELETE FROM chat_messages WHERE conversation_id IS NOT NULL AND conversation_id NOT IN (SELECT id FROM chat_conversations)")
    con.execute("DELETE FROM routine_runs WHERE routine_id NOT IN (SELECT id FROM routines)")
    con.execute("UPDATE routine_builder_chats SET routine_id=NULL WHERE routine_id IS NOT NULL AND routine_id NOT IN (SELECT id FROM routines)")
    con.execute("DELETE FROM routine_builder_messages WHERE chat_id NOT IN (SELECT id FROM routine_builder_chats)")
    con.execute("DELETE FROM global_chat_messages WHERE conversation_id NOT IN (SELECT id FROM global_chat_conversations)")
    con.execute("DELETE FROM review_findings WHERE review_id NOT IN (SELECT id FROM reviews)")
    con.execute("UPDATE gardener_proposals SET run_id=NULL WHERE run_id IS NOT NULL AND run_id NOT IN (SELECT id FROM gardener_runs)")


def _create_rebuild_table(con, table: str, temp_name: str) -> None:
    base_ddl = _SCHEMA_TABLES[table]
    # Replace table name in CREATE TABLE IF NOT EXISTS <table>
    ddl = re.sub(
        rf"CREATE\s+TABLE\s+IF\s+NOT\s+EXISTS\s+{re.escape(table)}\b",
        f"CREATE TABLE {temp_name}",
        base_ddl,
        count=1,
        flags=re.I,
    )
    con.execute(ddl)
    existing = _cols(con, temp_name)
    extra_cols = dict(_COLUMNS.get(table, {}))
    if table == "events":
        extra_cols.setdefault("actor", "TEXT")
    for col, typ in extra_cols.items():
        if col not in existing:
            con.execute(f"ALTER TABLE {temp_name} ADD COLUMN {col} {typ}")


def _rebuild_table(con, table: str) -> None:
    temp_name = f"__rebuild_{table}"
    con.execute(f"DROP TABLE IF EXISTS {temp_name}")
    _create_rebuild_table(con, table, temp_name)
    old_cols = [r[1] for r in con.execute(f"PRAGMA table_info({table})")]
    new_cols = {r[1] for r in con.execute(f"PRAGMA table_info({temp_name})")}
    common = [c for c in old_cols if c in new_cols]
    col_list = ", ".join(common)
    con.execute(f"INSERT INTO {temp_name} ({col_list}) SELECT {col_list} FROM {table}")

    has_seq = con.execute("SELECT 1 FROM sqlite_master WHERE type='table' AND name='sqlite_sequence'").fetchone()
    old_seq = None
    if has_seq:
        row = con.execute("SELECT seq FROM sqlite_sequence WHERE name=?", (table,)).fetchone()
        if row is not None:
            old_seq = row[0]

    con.execute(f"DROP TABLE {table}")
    con.execute(f"ALTER TABLE {temp_name} RENAME TO {table}")

    if old_seq is not None:
        cur_seq = con.execute("SELECT seq FROM sqlite_sequence WHERE name=?", (table,)).fetchone()
        if cur_seq is None:
            con.execute("INSERT INTO sqlite_sequence(name, seq) VALUES(?, ?)", (table, old_seq))
        elif cur_seq[0] < old_seq:
            con.execute("UPDATE sqlite_sequence SET seq=? WHERE name=?", (old_seq, table))

    for idx_ddl in _SCHEMA_INDEXES.get(table, ()):
        con.execute(idx_ddl)


def _migrate_constraints(con) -> None:
    if con.execute("PRAGMA user_version").fetchone()[0] >= SCHEMA_VERSION:
        return
    if con.in_transaction:
        con.commit()
    prev_fk = con.execute("PRAGMA foreign_keys").fetchone()[0]
    if prev_fk:
        con.execute("PRAGMA foreign_keys=OFF")
    try:
        with _write(con):
            if con.execute("PRAGMA user_version").fetchone()[0] >= SCHEMA_VERSION:
                return
            _backfill_block_reason(con)
            to_rebuild = _tables_missing_constraints(con)
            if to_rebuild:
                _sanitize_legacy_data(con)
                for table in to_rebuild:
                    _rebuild_table(con, table)
            fk_errors = con.execute("PRAGMA foreign_key_check").fetchall()
            if fk_errors:
                raise sqlite3.IntegrityError(f"foreign key check failed after migration: {fk_errors[:5]}")
            con.execute(f"PRAGMA user_version = {SCHEMA_VERSION}")
    finally:
        if prev_fk:
            con.execute("PRAGMA foreign_keys=ON")


def migrate_schema(con, refresh_project_map):
    """Use the presence of columns as markers. TP-152 precedes TP-91's event, and TP-91 precedes chat backfills."""
    # TP-152 records the dashboard actor. System events leave it NULL.
    if "actor" not in _cols(con, "events"):
        with _write(con):
            if "actor" not in _cols(con, "events"):
                con.execute("ALTER TABLE events ADD COLUMN actor TEXT")
    _migrate_projects(con, refresh_project_map)
    _ensure_routine_tables(con)
    _ensure_review_findings_tables(con)
    _ensure_gardener_tables(con)
    _ensure_push_subscription_tables(con)
    _ensure_project_memory_tables(con)
    _ensure_chat_btw_metrics_tables(con)
    _ensure_global_chat_tables(con)
    _ensure_notion_key_tables(con)
    _ensure_model_eval_tables(con)
    if next(_missing_columns(con), None) is not None:
        with _write(con):
            added = set()
            for table, col, typ in _missing_columns(con):
                con.execute(f"ALTER TABLE {table} ADD COLUMN {col} {typ}")
                added.add((table, col))
            _backfill(con, added)
    existing_indexes = {r[0] for r in con.execute("SELECT name FROM sqlite_master WHERE type='index'")}
    if not (_EVENTS_INDEXES | {_CHAT_MAIN_INDEX}) <= existing_indexes:
        with _write(con):
            con.execute("CREATE INDEX IF NOT EXISTS events_tick_id ON events(tick_id)")
            con.execute("CREATE INDEX IF NOT EXISTS events_run_id ON events(run_id)")
            con.execute(
                "CREATE UNIQUE INDEX IF NOT EXISTS chat_conversations_project_main "
                "ON chat_conversations(project_id) WHERE is_main = 1"
            )
    _migrate_constraints(con)
    if _GLOBAL_CHAT_MAIN_INDEX not in {r[0] for r in con.execute("SELECT name FROM sqlite_master WHERE type='index'")}:
        with _write(con):
            _promote_global_chat_main(con)
            con.execute(
                "CREATE UNIQUE INDEX IF NOT EXISTS global_chat_conversations_main "
                "ON global_chat_conversations(is_main) WHERE is_main = 1"
            )
    _ensure_chat_fts(con)


def _promote_global_chat_main(con) -> None:
    """Promote the most recently updated global chat conversation to is_main=1 when none is marked main."""
    if con.execute("SELECT 1 FROM global_chat_conversations WHERE is_main = 1 LIMIT 1").fetchone():
        return
    latest = con.execute(
        "SELECT id FROM global_chat_conversations ORDER BY updated_at DESC, rowid DESC LIMIT 1"
    ).fetchone()
    if latest is not None:
        con.execute("UPDATE global_chat_conversations SET is_main = 1 WHERE id = ?", (latest[0],))


def _backfill(con, added):
    if ("global_chat_conversations", "is_main") in added:
        _promote_global_chat_main(con)
    if ("chat_conversations", "project_id") in added:
        # a repo's conversations go to the first project (settings order) that has the repo, else 미분류
        con.execute(f"""UPDATE chat_conversations SET project_id=COALESCE(
                          (SELECT l.project_id FROM config_project_repos l JOIN config_projects p ON p.id=l.project_id
                           WHERE l.repo=chat_conversations.repo ORDER BY p.pos LIMIT 1), '{UNSORTED}')""")
    if ("chat_conversations", "read_id") in added:
        # existing conversations start read up to their last finished message (a turn running now still counts once done)
        con.execute("""UPDATE chat_conversations SET read_id=COALESCE((SELECT MAX(id) FROM chat_messages
                         WHERE conversation_id=chat_conversations.id AND text IS NOT NULL), 0)""")
    if ("tickets", "done_at") in added:  # prs.prod_at / merged_at may have just been added too
        # finished tickets: their PR's production / merge time, else the Asana change, else the migration time
        con.execute("""UPDATE tickets SET done_at=COALESCE(
                         (SELECT MAX(COALESCE(prod_at, merged_at)) FROM prs WHERE ticket_gid=tickets.gid),
                         asana_modified_at, ?) WHERE stage IN ('done','closed')""", (now(),))
    if ("notifications", "priority") in added:
        rows = con.execute("SELECT id, kind, title FROM notifications WHERE priority IS NULL").fetchall()
        if rows:
            con.executemany(
                "UPDATE notifications SET priority=? WHERE id=?",
                [(infer_notification_priority(r["kind"], r["title"]), r["id"]) for r in rows],
            )
    if ("runs", "block_reason") in added:
        _backfill_block_reason(con)


# TP-121 moved the two defaults above under ~/tp-work. An install from before that keeps these (pin_legacy_roots).
LEGACY_ROOTS = {"worktree_root": "~/ticket-pilot/worktrees", "clone_root": "~/Desktop/07_Project"}
# TP-184 changed the default tags from orca / orca-milestone; an install from before keeps them (pin_legacy_tags)
LEGACY_TAGS = {"asana_tag": "orca", "milestone_tag": "orca-milestone"}
# TOOTHPASTE-356 changed the host default dashboard port from 3032 to 43032; existing installs keep 3032 (pin_legacy_port).
LEGACY_PORT = {"dashboard_port": 3032}


def migrate_settings(con, config_dir, *, write_config, backup_config, clear_cache):
    """TP-49 settings must be available before TP-121, TP-184, and TOOTHPASTE-356 pin missing defaults."""
    import_legacy_json(con, config_dir, write_config, backup_config)
    pin_legacy_roots(con, clear_cache)
    pin_legacy_tags(con, clear_cache)
    pin_legacy_port(con, clear_cache)


def _should_import_settings(con) -> bool:
    return not (meta_get(con, "config_imported") or con.execute("SELECT 1 FROM config_global LIMIT 1").fetchone())


def import_legacy_json(con, config_dir, write_config, backup_config) -> bool:
    """First run after TP-49: copy config/settings.json + config/project_map.json into a DB that has no settings.
    Runs at most once per DB (meta config_imported); JSON files are never read after that."""
    if not _should_import_settings(con):
        return False
    files = {k: config_dir / f"{k}.json" for k in ("settings", "project_map")}
    if not any(f.is_file() for f in files.values()):
        return False  # nothing to import yet: code defaults apply, and a file that shows up later is still imported
    with _write(con):
        if not _should_import_settings(con):
            return False
        doc = {k: json.loads(f.read_text()) if f.is_file() else {} for k, f in files.items()}
        write_config(con, doc)
        meta_set(con, "config_imported", now())
        event(con, "config", "설정을 config/settings.json + config/project_map.json에서 DB로 가져왔어요 (한 번만)")
    try:
        backup_config(con)
    except Exception:  # noqa: BLE001  a backup failure must not stop the first start
        pass
    return True


def pin_legacy_roots(con, clear_cache) -> bool:
    """TP-121: a DB that was in use before the defaults moved to ~/tp-work (it has stored settings or runs) but never
    stored worktree_root / clone_root gets the old defaults written, so its worktrees and clones stay where they are.
    Stored values are never touched. Once per DB (meta roots_pinned); a new DB only gets the mark.
    Moving the files is a later `tp migrate`."""
    return _pin_old_defaults(con, "roots_pinned", LEGACY_ROOTS,
                             "기본 작업 위치가 ~/tp-work로 바뀌어서 지금 쓰던 값을 설정에 적어 뒀어요 (TP-121)", clear_cache)


def pin_legacy_tags(con, clear_cache) -> bool:
    """TP-184: the same for the Asana tags, so an install that used the orca / orca-milestone defaults keeps them."""
    return _pin_old_defaults(con, "tags_pinned", LEGACY_TAGS,
                             "기본 Asana 태그가 tp로 바뀌어서 지금 쓰던 태그를 설정에 적어 뒀어요 (TP-184)", clear_cache)


def pin_legacy_port(con, clear_cache) -> bool:
    """TOOTHPASTE-356: keep 3032 for existing DBs that never stored dashboard_port explicitly."""
    return _pin_old_defaults(con, "port_pinned", LEGACY_PORT,
                             "기본 대시보드 포트가 43032로 바뀌어서 지금 쓰던 포트를 설정에 적어 뒀어요 (TOOTHPASTE-356)", clear_cache)


def _pin_old_defaults(con, mark: str, old: dict, note: str, clear_cache) -> bool:
    if meta_get(con, mark):
        return False
    pinned = []
    with _write(con):
        if meta_get(con, mark):
            return False
        used = (con.execute("SELECT 1 FROM config_global WHERE ns='settings' LIMIT 1").fetchone()
                or con.execute("SELECT 1 FROM runs LIMIT 1").fetchone())
        if used:
            pos = con.execute("SELECT COALESCE(MAX(pos),-1) FROM config_global WHERE ns='settings'").fetchone()[0]
            for k, v in old.items():
                pos += 1
                cur = con.execute("INSERT OR IGNORE INTO config_global(ns,k,v,pos) VALUES('settings',?,?,?)",
                                  (k, json.dumps(v), pos))
                if cur.rowcount:
                    pinned.append(f"{k}={v}")
        if pinned:
            event(con, "config", f"{note}: " + ", ".join(pinned))
        meta_set(con, mark, now())
    if pinned:
        clear_cache()
    return bool(pinned)
