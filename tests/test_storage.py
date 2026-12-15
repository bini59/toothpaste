"""File-backed initialization through the shared core.db() entry point."""

import json
import os
import sqlite3
import tempfile
import threading
import unittest
from concurrent.futures import ThreadPoolExecutor
from contextlib import closing
from pathlib import Path
from unittest import mock

from ticket_pilot import config_runtime
from ticket_pilot import runtime
from ticket_pilot.storage import config_io
from ticket_pilot.storage import db as storage_db
from ticket_pilot.storage import records
from ticket_pilot.storage import schema
from ticket_pilot.storage import connection, migrations


class StorageTest(unittest.TestCase):
    def setUp(self):
        root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.path = root / "db" / "tp.db"
        self.config = root / "config"
        self.config.mkdir()
        self.enterContext(mock.patch.object(runtime, "DB_PATH", self.path))
        self.enterContext(mock.patch.object(runtime, "CONFIG", self.config))
        self.enterContext(mock.patch.object(connection, "_main_connections", {}))
        config_io.config_cache_clear()
        self.addCleanup(config_io.config_cache_clear)

    def open_db(self):
        con = storage_db.db()
        self.addCleanup(connection.close_db, con)
        return con

    def test_new_db_and_connection_ownership(self):
        main = self.open_db()
        self.assertIs(storage_db.db(), main)
        self.assertEqual(main.execute("PRAGMA journal_mode").fetchone()[0], "wal")
        self.assertEqual(main.execute("PRAGMA busy_timeout").fetchone()[0], 30000)
        self.assertEqual(main.execute("PRAGMA foreign_keys").fetchone()[0], 1)
        self.assertEqual(main.execute("PRAGMA user_version").fetchone()[0], schema.SCHEMA_VERSION)
        self.assertIsInstance(main.execute("SELECT 1").fetchone(), sqlite3.Row)
        self.assertFalse(main.in_transaction)
        self.assertEqual(config_runtime.settings()["asana_tag"], "tp")
        self.assertTrue(records.meta_get(main, "roots_pinned"))
        self.assertTrue(records.meta_get(main, "tags_pinned"))
        self.assertTrue(records.meta_get(main, "port_pinned"))
        self.assertIsNone(records.meta_get(main, "config_imported"))
        records.meta_set(main, "example", {"retained": True})
        main.commit()

        def request():
            with closing(storage_db.db()) as first, closing(storage_db.db()) as second:
                self.assertIsNot(first, main)
                self.assertIsNot(first, second)
                self.assertEqual(records.meta_get(second, "example"), {"retained": True})

        with ThreadPoolExecutor(max_workers=1) as pool:
            pool.submit(request).result()
        connection.close_db(main)
        reopened = self.open_db()
        self.assertIsNot(reopened, main)
        self.assertEqual(records.meta_get(reopened, "example"), {"retained": True})

    @unittest.skipUnless(hasattr(os, "fork"), "requires fork")
    def test_fork_opens_fresh_connection(self):
        parent = self.open_db()
        pid = os.fork()
        if pid == 0:
            result = 1
            try:
                child = storage_db.db()
                if child is not parent and records.meta_get(child, "tags_pinned"):
                    connection.close_db(child)
                    result = 0
            finally:
                os._exit(result)
        _, status = os.waitpid(pid, 0)
        self.assertEqual(os.waitstatus_to_exitcode(status), 0)
        self.assertIs(storage_db.db(), parent)
        self.assertTrue(records.meta_get(parent, "tags_pinned"))

    def seed_legacy(self):
        self.path.parent.mkdir()
        with closing(sqlite3.connect(self.path)) as con:
            con.executescript("""
                CREATE TABLE config_projects (asana_gid TEXT PRIMARY KEY, pos INTEGER, name TEXT, extra TEXT);
                CREATE TABLE config_project_repos (asana_gid TEXT, repo TEXT, pos INTEGER, role TEXT,
                                                   is_default INTEGER, PRIMARY KEY (asana_gid, repo));
            """)
            con.executescript(schema.SCHEMA)
            con.executescript("""
                INSERT INTO config_projects VALUES ('11',0,'Web','{}');
                INSERT INTO config_project_repos VALUES ('11','shop',0,'main',1);
                INSERT INTO tickets(gid,stage,asana_modified_at) VALUES ('old','done','2026-10-01');
                INSERT INTO runs(ticket_gid,repo,state) VALUES ('old','shop','finished');
                INSERT INTO chat_conversations(id,repo,title) VALUES ('c','shop','기존 채팅');
                INSERT INTO chat_messages(conversation_id,role,text) VALUES ('c','assistant','reply'), ('c','assistant',NULL);
                INSERT INTO events(ts,kind,message) VALUES ('2026-10-01','old','retained');
            """)
        (self.config / "settings.json").write_text(json.dumps({"max_active_runs": 2, "asana_tag": "custom"}))
        (self.config / "project_map.json").write_text(json.dumps({
            "projects": [{"asana_gid": "11", "name": "Web", "repos": [{"repo": "shop", "role": "main", "default": True}]}],
            "repos": {"shop": {"path": str(self.config)}},
        }))

    def test_two_initializers_migrate_legacy_db_once(self):
        self.seed_legacy()
        start = threading.Barrier(2, timeout=5)

        def request():
            start.wait()
            with closing(storage_db.db()) as con:
                self.assertFalse(con.in_transaction)

        with ThreadPoolExecutor(max_workers=2) as pool:
            futures = [pool.submit(request) for _ in range(2)]
            for future in futures:
                future.result()

        (self.config / "settings.json").write_text('{"max_active_runs":9}')
        con = self.open_db()
        settings = config_runtime.settings()
        self.assertEqual(settings["max_active_runs"], 2)
        self.assertEqual(settings["worktree_root"], "~/ticket-pilot/worktrees")
        self.assertEqual(settings["asana_tag"], "custom")
        self.assertEqual(settings["milestone_tag"], "orca-milestone")
        self.assertEqual(settings["dashboard_port"], 3032)
        self.assertEqual(config_runtime.project_map()["projects"][0]["id"], "web")
        self.assertEqual(tuple(con.execute("SELECT stage,done_at FROM tickets").fetchone()), ("done", "2026-10-01"))
        self.assertEqual(tuple(con.execute("SELECT ticket_gid,repo,state FROM runs").fetchone()), ("old", "shop", "finished"))
        self.assertEqual(tuple(con.execute("SELECT title,project_id,read_id FROM chat_conversations").fetchone()),
                         ("기존 채팅", "web", 1))
        events = [tuple(row) for row in con.execute("SELECT kind,message FROM events ORDER BY id")]
        self.assertEqual([kind for kind, _ in events], ["old", "config", "config", "config", "config", "config"])
        self.assertEqual(events[0], ("old", "retained"))
        for (_, message), marker in zip(events[1:], ("TP-91", "settings.json", "TP-121", "TP-184", "TOOTHPASTE-356")):
            self.assertIn(marker, message)
        self.assertEqual([row[0] for row in con.execute("SELECT k FROM meta ORDER BY k")],
                         ["config_imported", "port_pinned", "roots_pinned", "tags_pinned"])
        self.assertEqual(len(list((self.path.parent / "backups").glob("config-*.json"))), 1)

    def test_failed_backfill_rolls_back_added_columns_and_retries(self):
        self.seed_legacy()
        with mock.patch.object(migrations, "_backfill", side_effect=RuntimeError("interrupted")):
            with self.assertRaisesRegex(RuntimeError, "interrupted"):
                storage_db.db()
        with closing(sqlite3.connect(self.path)) as con:
            self.assertNotIn("done_at", {row[1] for row in con.execute("PRAGMA table_info(tickets)")})
            self.assertEqual(con.execute("SELECT name FROM config_projects WHERE id='web'").fetchone(), ("Web",))
            self.assertEqual(con.execute("SELECT count(*) FROM meta").fetchone(), (0,))
        con = self.open_db()
        self.assertEqual(con.execute("SELECT done_at FROM tickets WHERE gid='old'").fetchone()[0], "2026-10-01")
        self.assertTrue(records.meta_get(con, "config_imported"))

    def test_wal_allows_concurrent_reads_and_single_file_backups(self):
        main = self.open_db()
        records.meta_set(main, "before", {"ok": True})
        main.commit()

        # Simulate a large uncommitted write transaction spilling past cache_size: readers still proceed in WAL.
        main.execute("PRAGMA cache_size=10")
        main.execute("BEGIN IMMEDIATE")
        main.executemany(
            "INSERT INTO events(ts,kind,message) VALUES (?,?,?)",
            [(records.now(), "test", "x" * 2000) for _ in range(200)],
        )
        with closing(sqlite3.connect(self.path, timeout=0.2)) as reader:
            reader.execute("PRAGMA query_only=ON")
            self.assertEqual(json.loads(reader.execute("SELECT v FROM meta WHERE k='before'").fetchone()[0]), {"ok": True})
            self.assertEqual(reader.execute("SELECT count(*) FROM events WHERE kind='test'").fetchone()[0], 0)
        main.commit()

        # Live WAL (main connection still open with uncheckpointed -wal): VACUUM INTO and backup() produce single-file copies.
        vac_path = self.path.parent / "vacuum-backup.db"
        main.execute("VACUUM INTO ?", (str(vac_path),))
        with closing(sqlite3.connect(vac_path)) as vac:
            self.assertEqual(vac.execute("PRAGMA journal_mode").fetchone()[0], "delete")
            self.assertEqual(vac.execute("SELECT count(*) FROM events WHERE kind='test'").fetchone()[0], 200)

        bak_path = self.path.parent / "online-backup.db"
        with closing(sqlite3.connect(f"file:{self.path}?mode=ro", uri=True)) as src, \
                closing(sqlite3.connect(bak_path)) as dst:
            src.backup(dst)
        with closing(sqlite3.connect(bak_path)) as bak:
            self.assertEqual(bak.execute("SELECT count(*) FROM events WHERE kind='test'").fetchone()[0], 200)

    def test_check_and_foreign_key_constraints_enforced(self):
        con = self.open_db()
        with self.assertRaises(sqlite3.IntegrityError):
            con.execute("INSERT INTO tickets(gid, stage) VALUES ('t1', 'invalid_stage')")
        with self.assertRaises(sqlite3.IntegrityError):
            con.execute("INSERT INTO releases(day, repo, status) VALUES ('2026-12-09', 'app', 'unknown_status')")
        with self.assertRaises(sqlite3.IntegrityError):
            con.execute("INSERT INTO runs(ticket_gid, repo, state) VALUES ('missing_ticket', 'app', 'active')")

        con.execute("INSERT INTO tickets(gid, key, stage) VALUES ('t1', 'T-1', 'queued')")
        rid = con.execute(
            "INSERT INTO runs(ticket_gid, repo, ws_status, block_reason, state, origin) "
            "VALUES ('t1', 'app', 'todo', 'blocked', 'active', 'dispatch')"
        ).lastrowid
        con.execute(
            "INSERT INTO prs(url, run_id, ticket_gid, repo, number, state, mergeable) "
            "VALUES ('https://github.com/o/r/pull/1', ?, 't1', 'app', 1, 'OPEN', 'MERGEABLE')",
            (rid,),
        )
        con.execute(
            "INSERT INTO reviews(pr_url, ticket_gid, head_sha, verdict) "
            "VALUES ('https://github.com/o/r/pull/1', 't1', 'sha1', 'approve')"
        )
        con.execute("DELETE FROM tickets WHERE gid='t1'")
        self.assertEqual(con.execute("SELECT count(*) FROM runs").fetchone()[0], 0)
        self.assertEqual(con.execute("SELECT count(*) FROM prs").fetchone()[0], 0)
        self.assertEqual(con.execute("SELECT count(*) FROM reviews").fetchone()[0], 0)

    def test_legacy_db_upgrade_adds_constraints_sanitizes_orphans_and_backfills_block_reason(self):
        self.path.parent.mkdir(parents=True, exist_ok=True)
        with closing(sqlite3.connect(self.path)) as legacy:
            legacy.executescript("""
                CREATE TABLE project_map (
                  project_gid TEXT, project_name TEXT, repo TEXT, role TEXT, is_default INTEGER,
                  confidence TEXT, note TEXT, project_id TEXT, PRIMARY KEY (project_id, repo)
                );
                CREATE TABLE config_projects (
                  id TEXT PRIMARY KEY, pos INTEGER, name TEXT, source TEXT, asana_gid TEXT, extra TEXT
                );
                CREATE TABLE config_project_repos (
                  project_id TEXT, repo TEXT, pos INTEGER, role TEXT, is_default INTEGER, PRIMARY KEY (project_id, repo)
                );
                CREATE TABLE notion_connections (
                  id TEXT PRIMARY KEY, workspace_id TEXT NOT NULL, workspace_name TEXT NOT NULL,
                  user_id TEXT NOT NULL, user_name TEXT NOT NULL
                );
                CREATE TABLE notion_status_queue (
                  id INTEGER PRIMARY KEY AUTOINCREMENT, ticket_gid TEXT UNIQUE NOT NULL, project_id TEXT NOT NULL,
                  data_source_id TEXT NOT NULL, stage TEXT NOT NULL, last_error TEXT, next_attempt_at REAL NOT NULL DEFAULT 0
                );
                CREATE TABLE tickets (
                  gid TEXT PRIMARY KEY, key TEXT, name TEXT, url TEXT, project_gid TEXT, project_name TEXT,
                  section TEXT, parent_gid TEXT, parent_name TEXT, due_on TEXT, notes TEXT, tags TEXT,
                  has_tag INTEGER DEFAULT 0, deps_json TEXT, open_deps INTEGER DEFAULT 0, completed INTEGER DEFAULT 0,
                  assigned INTEGER DEFAULT 1, asana_modified_at TEXT, first_seen TEXT, last_seen TEXT,
                  stage TEXT, repo_override TEXT, skip INTEGER DEFAULT 0
                );
                CREATE TABLE repos (name TEXT PRIMARY KEY, orca_repo_id TEXT, path TEXT, github TEXT, description TEXT);
                CREATE TABLE config_global (ns TEXT, k TEXT, v TEXT, pos INTEGER, PRIMARY KEY (ns, k));
                CREATE TABLE config_repos (
                  name TEXT PRIMARY KEY, map_pos INTEGER, info TEXT, checks TEXT, ci INTEGER, review TEXT,
                  deploy_pos INTEGER, deploy TEXT, updated_at TEXT
                );
                CREATE TABLE config_hidden (asana_gid TEXT PRIMARY KEY, pos INTEGER, name TEXT);
                CREATE TABLE settings_history (
                  id INTEGER PRIMARY KEY AUTOINCREMENT, ts TEXT, actor TEXT, scope TEXT, key TEXT, old TEXT, new TEXT
                );
                CREATE TABLE config_check_runs (
                  id INTEGER PRIMARY KEY AUTOINCREMENT, repo TEXT, ref TEXT, sha TEXT, status TEXT,
                  results TEXT, log_path TEXT, pid INTEGER, error TEXT, started_at TEXT, finished_at TEXT
                );
                CREATE TABLE runs (
                  id INTEGER PRIMARY KEY AUTOINCREMENT, ticket_gid TEXT, repo TEXT, worktree_id TEXT,
                  worktree_name TEXT, worktree_path TEXT, branch TEXT, terminal TEXT, ws_status TEXT,
                  ws_comment TEXT, state TEXT, origin TEXT, created_at TEXT, updated_at TEXT, raw_json TEXT
                );
                CREATE TABLE prs (
                  url TEXT PRIMARY KEY, run_id INTEGER, ticket_gid TEXT, repo TEXT, github TEXT, number INTEGER,
                  title TEXT, state TEXT, is_draft INTEGER, head_sha TEXT, created_at TEXT, updated_at TEXT
                );
                CREATE TABLE reviews (
                  id INTEGER PRIMARY KEY AUTOINCREMENT, pr_url TEXT, ticket_gid TEXT, head_sha TEXT, verdict TEXT,
                  summary TEXT, body TEXT, comment_url TEXT, posted INTEGER DEFAULT 0, created_at TEXT, rework_at TEXT,
                  source TEXT, manual INTEGER, agent_log TEXT
                );
                CREATE TABLE events (id INTEGER PRIMARY KEY AUTOINCREMENT, ts TEXT, kind TEXT, ticket_gid TEXT, message TEXT);
                CREATE TABLE ticket_history_event_details (event_id INTEGER PRIMARY KEY, detail TEXT, block_id INTEGER) WITHOUT ROWID;
                CREATE TABLE metric_markers (id INTEGER PRIMARY KEY AUTOINCREMENT, at REAL NOT NULL, label TEXT NOT NULL, kind TEXT NOT NULL);
                CREATE TABLE metric_agent_runs (
                  log TEXT PRIMARY KEY, handle TEXT, kind TEXT NOT NULL, ticket_gid TEXT,
                  started_at REAL, finished_at REAL, has_ws_set INTEGER, exit_event INTEGER,
                  tool TEXT, tokens INTEGER, tool_calls INTEGER, help_calls INTEGER, dev_calls INTEGER, wait_calls INTEGER,
                  input_tokens INTEGER, cache_read_tokens INTEGER, cache_write_tokens INTEGER, output_tokens INTEGER,
                  split_unreadable INTEGER, subagent_calls INTEGER, subagent_tokens INTEGER
                );
                CREATE TABLE metric_review_starts (log TEXT NOT NULL, at REAL NOT NULL, ticket_gid TEXT NOT NULL, PRIMARY KEY (log, at));
                CREATE TABLE metric_review_tokens (log TEXT NOT NULL, ticket_gid TEXT NOT NULL, started_at REAL NOT NULL, tokens INTEGER, PRIMARY KEY (log, ticket_gid));
                CREATE TABLE metric_ci_runs (
                  repo TEXT NOT NULL, run_id INTEGER NOT NULL, run_attempt INTEGER NOT NULL,
                  workflow TEXT, event TEXT, head_branch TEXT, head_sha TEXT, pr_number INTEGER, pr_base TEXT,
                  created_at REAL, run_started_at REAL, updated_at REAL, conclusion TEXT,
                  PRIMARY KEY (repo, run_id, run_attempt)
                );
                CREATE TABLE metric_review_token_split (
                  log TEXT NOT NULL, ticket_gid TEXT NOT NULL, input_tokens INTEGER NOT NULL,
                  cache_read_tokens INTEGER NOT NULL, cache_write_tokens INTEGER NOT NULL, output_tokens INTEGER NOT NULL,
                  PRIMARY KEY (log, ticket_gid)
                );
                CREATE TABLE notifications (
                  id INTEGER PRIMARY KEY AUTOINCREMENT, ts TEXT, kind TEXT, priority TEXT, ticket_gid TEXT,
                  title TEXT, body TEXT, href TEXT, read_at TEXT
                );
                CREATE TABLE meta (k TEXT PRIMARY KEY, v TEXT);
                CREATE TABLE sessions (id_hash TEXT PRIMARY KEY, login TEXT, org TEXT, created_at TEXT, last_seen TEXT, checked_at TEXT, ip TEXT);
                CREATE TABLE staging_diffs (
                  repo TEXT PRIMARY KEY, github TEXT, prod_branch TEXT, staging_branch TEXT, staging_head TEXT,
                  ahead INTEGER, hotfixes INTEGER, via_ahead INTEGER, pipeline TEXT, verdict TEXT,
                  oldest_at TEXT, items_json TEXT, error TEXT, checked_at TEXT,
                  note_md TEXT, note_level TEXT, note_head TEXT, note_at TEXT
                );
                CREATE TABLE cleanups (
                  path TEXT PRIMARY KEY, ticket_gid TEXT, key TEXT, repo TEXT, branch TEXT, heads TEXT,
                  prs_json TEXT, prod_sha TEXT, prod_note TEXT, status TEXT, reason TEXT,
                  agent_verdict TEXT, agent_note TEXT, agent_sha TEXT, checked_at TEXT, removed_at TEXT
                );
                CREATE TABLE checks (
                  id INTEGER PRIMARY KEY AUTOINCREMENT, pr_url TEXT, ticket_gid TEXT, head_sha TEXT,
                  name TEXT, cmd TEXT, status TEXT, exit_code INTEGER, duration_s REAL, log_path TEXT,
                  created_at TEXT, finished_at TEXT, attempt INTEGER DEFAULT 1, UNIQUE (pr_url, head_sha, name)
                );
                CREATE TABLE releases (
                  id INTEGER PRIMARY KEY AUTOINCREMENT, day TEXT, repo TEXT, github TEXT, status TEXT,
                  reason TEXT, prs_json TEXT, release_pr_url TEXT, merge_sha TEXT, started_at TEXT,
                  merged_at TEXT, finished_at TEXT
                );
                CREATE TABLE chat_conversations (id TEXT PRIMARY KEY, repo TEXT, title TEXT, session TEXT, tool TEXT, created_at TEXT, updated_at TEXT);
                CREATE TABLE chat_messages (id INTEGER PRIMARY KEY AUTOINCREMENT, conversation_id TEXT, role TEXT, text TEXT, ts TEXT, handle TEXT, failed INTEGER DEFAULT 0, finished_at TEXT);
            """)
            legacy.executescript("""
                INSERT INTO config_projects VALUES ('p1', 0, 'App', 'github', NULL, '{}');
                INSERT INTO config_project_repos VALUES ('p1', 'app', 0, 'main', 1), ('orphan_proj', 'app', 1, 'sub', 0);
                INSERT INTO tickets(gid, key, stage) VALUES ('t1', 'APP-1', 'blocked'), ('t_bad', 'APP-2', 'bogus_stage');
                INSERT INTO runs(id, ticket_gid, repo, ws_status, ws_comment, state, origin) VALUES
                  (10, 't1', 'app', 'todo', 'BLOCKED: 규칙 위반: pushed directly', 'active', 'dispatch'),
                  (11, 't1', 'app', 'todo', 'BLOCKED: need input', 'active', 'milestone'),
                  (12, 'ghost_ticket', 'app', 'bogus_ws', 'agent exited (code 1)', 'bogus_state', 'bogus_origin');
                INSERT INTO prs(url, run_id, ticket_gid, repo, number, state) VALUES
                  ('https://github.com/o/a/pull/1', 10, 't1', 'app', 1, 'OPEN'),
                  ('https://github.com/o/a/pull/2', 999, 'ghost_ticket', 'app', 2, 'BOGUS');
                INSERT INTO reviews(id, pr_url, ticket_gid, head_sha, verdict, source, manual, agent_log) VALUES
                  (5, 'https://github.com/o/a/pull/1', 't1', 'sha1', 'approve', 'check', 1, 'check.log'),
                  (6, 'https://github.com/o/a/pull/missing', 'ghost_ticket', 'sha2', 'weird', NULL, 0, NULL);
                INSERT INTO events(id, ts, kind, ticket_gid, message) VALUES (20, '2026-10-01', 'reply', 't1', 'ok');
                INSERT INTO ticket_history_event_details(event_id, detail, block_id) VALUES (20, 'kept', 1), (999, 'orphan', 2);
                INSERT INTO notifications(id, ts, kind, priority, title) VALUES (7, '2026-10-01', 'deploy_done', 'bad_prio', 'ok');
            """)

        con = self.open_db()
        self.assertEqual(con.execute("PRAGMA user_version").fetchone()[0], schema.SCHEMA_VERSION)
        self.assertEqual(con.execute("PRAGMA foreign_keys").fetchone()[0], 1)
        self.assertEqual(con.execute("PRAGMA foreign_key_check").fetchall(), [])

        # Verify block_reason backfill & dirty/orphan sanitization
        self.assertEqual(con.execute("SELECT block_reason FROM runs WHERE id=10").fetchone()[0], "violation")
        self.assertEqual(tuple(con.execute("SELECT block_reason, origin FROM runs WHERE id=11").fetchone()), ("blocked", "milestone"))
        r12 = con.execute("SELECT ticket_gid, ws_status, state, origin FROM runs WHERE id=12").fetchone()
        self.assertEqual(tuple(r12), (None, None, "abandoned", None))
        self.assertIsNone(con.execute("SELECT stage FROM tickets WHERE gid='t_bad'").fetchone()[0])
        self.assertEqual(con.execute("SELECT count(*) FROM config_project_repos").fetchone()[0], 1)
        self.assertEqual(tuple(con.execute("SELECT run_id, ticket_gid, state FROM prs WHERE url LIKE '%/2'").fetchone()), (None, None, "CLOSED"))
        self.assertEqual(tuple(con.execute("SELECT pr_url, ticket_gid, verdict, source, manual, agent_log FROM reviews WHERE id=5").fetchone()),
                         ("https://github.com/o/a/pull/1", "t1", "approve", "check", 1, "check.log"))
        self.assertEqual(tuple(con.execute("SELECT pr_url, ticket_gid, verdict, source, manual, agent_log FROM reviews WHERE id=6").fetchone()),
                         (None, None, "blocked", None, 0, None))
        self.assertEqual(con.execute("SELECT count(*) FROM ticket_history_event_details").fetchone()[0], 1)
        self.assertEqual(con.execute("SELECT priority FROM notifications WHERE id=7").fetchone()[0], "info")

        # Schema parity across every table in _REBUILD_ORDER compared to a fresh DB
        with closing(sqlite3.connect(":memory:")) as fresh:
            fresh.row_factory = sqlite3.Row
            fresh.execute("PRAGMA foreign_keys=ON")
            fresh.executescript(schema.SCHEMA)
            migrations.migrate_schema(fresh, lambda _con: None)
            for table in migrations._REBUILD_ORDER:
                fresh_cols = [(r[1], r[2], r[3], r[4], r[5]) for r in fresh.execute(f"PRAGMA table_info({table})")]
                migrated_cols = [(r[1], r[2], r[3], r[4], r[5]) for r in con.execute(f"PRAGMA table_info({table})")]
                self.assertEqual(migrated_cols, fresh_cols, f"column mismatch on {table}")
                fresh_fks = {(r[3], r[2], r[6].upper()) for r in fresh.execute(f"PRAGMA foreign_key_list({table})")}
                migrated_fks = {(r[3], r[2], r[6].upper()) for r in con.execute(f"PRAGMA foreign_key_list({table})")}
                self.assertEqual(migrated_fks, fresh_fks, f"FK mismatch on {table}")
                fresh_idxs = sorted(r[1] for r in fresh.execute(f"PRAGMA index_list({table})") if not r[1].startswith("sqlite_autoindex_"))
                migrated_idxs = sorted(r[1] for r in con.execute(f"PRAGMA index_list({table})") if not r[1].startswith("sqlite_autoindex_"))
                self.assertEqual(migrated_idxs, fresh_idxs, f"index mismatch on {table}")

        # AUTOINCREMENT sequences preserved past highest legacy id
        new_rid = con.execute("INSERT INTO runs(ticket_gid, repo, state) VALUES ('t1', 'app', 'active')").lastrowid
        self.assertGreater(new_rid, 12)
        new_eid = con.execute("INSERT INTO events(ts, kind, message) VALUES ('2026-10-02', 'test', 'ok')").lastrowid
        self.assertGreater(new_eid, 20)

        # New constraints actively enforced and WITHOUT ROWID preserved
        with self.assertRaises(sqlite3.IntegrityError):
            con.execute("INSERT INTO runs(ticket_gid, state) VALUES ('t1', 'invalid')")
        with self.assertRaises(sqlite3.IntegrityError):
            con.execute("INSERT INTO runs(ticket_gid, state) VALUES ('nonexistent', 'active')")
        ddl = con.execute("SELECT sql FROM sqlite_master WHERE type='table' AND name='ticket_history_event_details'").fetchone()[0]
        self.assertIn("WITHOUT ROWID", ddl.upper())

        # Re-opening is idempotent
        connection.close_db(con)
        reopened = self.open_db()
        self.assertEqual(reopened.execute("PRAGMA user_version").fetchone()[0], schema.SCHEMA_VERSION)

    def test_v1_db_migrates_runs_check_constraint_for_agent_limit(self):
        # Simulate an existing user_version=1 DB whose runs CHECK constraint predates 'agent_limit'.
        self.path.parent.mkdir(parents=True, exist_ok=True)
        with closing(sqlite3.connect(self.path)) as raw:
            old_schema = schema.SCHEMA.replace(", 'agent_limit'", "")
            raw.executescript(old_schema)
            raw.execute("INSERT INTO tickets(gid, key, name) VALUES ('t1', 'TP-1', 'task')")
            raw.execute("INSERT INTO runs(id, ticket_gid, repo, ws_status, state) VALUES (1, 't1', 'app', 'in-progress', 'active')")
            raw.execute("PRAGMA user_version = 1")
            raw.commit()

        con = self.open_db()
        self.assertEqual(con.execute("PRAGMA user_version").fetchone()[0], schema.SCHEMA_VERSION)
        con.execute("UPDATE runs SET ws_status='todo', block_reason='agent_limit' WHERE id=1")
        self.assertEqual(con.execute("SELECT block_reason FROM runs WHERE id=1").fetchone()[0], "agent_limit")

    def test_create_rebuild_table_handles_inline_comments_and_table_constraints(self):
        with closing(sqlite3.connect(":memory:")) as con:
            con.execute("PRAGMA foreign_keys=OFF")
            migrations._create_rebuild_table(con, "reviews", "__rebuild_reviews")
            review_cols = {r[1]: r[2] for r in con.execute("PRAGMA table_info(__rebuild_reviews)")}
            self.assertEqual(review_cols.get("rework_at"), "TEXT")
            self.assertEqual(review_cols.get("source"), "TEXT")
            self.assertEqual(review_cols.get("manual"), "INTEGER")
            self.assertEqual(review_cols.get("agent_log"), "TEXT")

            patched_cols = dict(
                migrations._COLUMNS,
                checks={**migrations._COLUMNS["checks"], "future_col": "TEXT"},
            )
            with mock.patch.object(migrations, "_COLUMNS", patched_cols):
                migrations._create_rebuild_table(con, "checks", "__rebuild_checks")
            check_cols = {r[1]: r[2] for r in con.execute("PRAGMA table_info(__rebuild_checks)")}
            self.assertEqual(check_cols.get("future_col"), "TEXT")
            con.execute(
                "INSERT INTO __rebuild_checks(pr_url, head_sha, name, status, future_col) "
                "VALUES ('https://github.com/o/a/pull/1', 'sha1', 'unit', 'pass', 'ok')"
            )
            with self.assertRaises(sqlite3.IntegrityError):
                con.execute(
                    "INSERT INTO __rebuild_checks(pr_url, head_sha, name, status, future_col) "
                    "VALUES ('https://github.com/o/a/pull/1', 'sha1', 'unit', 'pass', 'dup')"
                )
