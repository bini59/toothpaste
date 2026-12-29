"""Base SQLite tables for new and existing installations."""

from ..domain import (
    BlockReason,
    ChatRole,
    CheckStatus,
    CleanupAgentVerdict,
    CleanupStatus,
    ConfigCheckStatus,
    GardenerProposalStatus,
    GardenerRunStatus,
    ModelEvalRunStatus,
    NotificationPriority,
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
    sql_check_in,
)

SCHEMA_VERSION = 5

# TP-91 project tables (also what _migrate_projects recreates). project_map: derived from config_projects (load_map);
# project_gid links tickets to repos: Asana gid or notion:<tp project id>, otherwise NULL.
PROJECT_TABLES = f"""
CREATE TABLE IF NOT EXISTS project_map (
  project_gid TEXT, project_name TEXT, repo TEXT, role TEXT, is_default INTEGER,
  confidence TEXT, note TEXT, project_id TEXT,
  PRIMARY KEY (project_id, repo)
);
CREATE TABLE IF NOT EXISTS config_projects (
  id TEXT PRIMARY KEY, pos INTEGER, name TEXT,
  source TEXT {sql_check_in("source", TicketSource)},
  asana_gid TEXT, extra TEXT
);
CREATE TABLE IF NOT EXISTS config_project_repos (
  project_id TEXT REFERENCES config_projects(id) ON DELETE CASCADE,
  repo TEXT, pos INTEGER, role TEXT, is_default INTEGER, PRIMARY KEY (project_id, repo)
);
"""

_CORE_SCHEMA = PROJECT_TABLES + f"""
CREATE TABLE IF NOT EXISTS notion_connections (
  id TEXT PRIMARY KEY, workspace_id TEXT NOT NULL, workspace_name TEXT NOT NULL, user_id TEXT NOT NULL, user_name TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS tickets (
  gid TEXT PRIMARY KEY,
  key TEXT,                -- Asana "ID" custom field (CRSC-340) or AS-<gid>
  name TEXT,
  url TEXT,
  project_gid TEXT,
  project_name TEXT,
  section TEXT,
  parent_gid TEXT,
  parent_name TEXT,
  due_on TEXT,
  notes TEXT,
  tags TEXT,
  has_tag INTEGER DEFAULT 0,
  deps_json TEXT,          -- [{{gid,name,completed}}]
  open_deps INTEGER DEFAULT 0,
  completed INTEGER DEFAULT 0,
  assigned INTEGER DEFAULT 1,
  asana_modified_at TEXT,
  first_seen TEXT,
  last_seen TEXT,
  stage TEXT {sql_check_in("stage", Stage)},
  repo_override TEXT,
  skip INTEGER DEFAULT 0
);
CREATE TABLE IF NOT EXISTS notion_status_queue (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  ticket_gid TEXT UNIQUE NOT NULL,
  project_id TEXT NOT NULL,
  data_source_id TEXT NOT NULL,
  stage TEXT NOT NULL {sql_check_in("stage", Stage, nullable=False, extra=("milestone_done",))},
  last_error TEXT, next_attempt_at REAL NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS repos (
  name TEXT PRIMARY KEY, orca_repo_id TEXT, path TEXT, github TEXT, description TEXT  -- orca_repo_id kept for DB compatibility
);
-- settings (TP-49): the source of truth for what config/settings.json + config/project_map.json used to hold.
-- config_global: top-level keys; ns 'settings' (deploy without its repos) or 'project_map' (comments). v = JSON
CREATE TABLE IF NOT EXISTS config_global (ns TEXT, k TEXT, v TEXT, pos INTEGER, PRIMARY KEY (ns, k));
-- one row per repo: map entry (info = path/github/description JSON; NULL = deploy rule only), checks
-- ([{{name, cmd, dir?, off?, reason?}}]; off = kept with a reason but not run), ci, review overrides, deploy rule JSON.
-- map_pos / deploy_pos keep the JSON order (deploy order = release train order)
CREATE TABLE IF NOT EXISTS config_repos (
  name TEXT PRIMARY KEY, map_pos INTEGER, info TEXT, checks TEXT, ci INTEGER, review TEXT,
  deploy_pos INTEGER, deploy TEXT, updated_at TEXT
);
CREATE TABLE IF NOT EXISTS config_hidden (asana_gid TEXT PRIMARY KEY, pos INTEGER, name TEXT);
-- every settings change: actor dashboard | cli | import, scope global | <repo> | project:<id>, key = dotted path
CREATE TABLE IF NOT EXISTS settings_history (
  id INTEGER PRIMARY KEY AUTOINCREMENT, ts TEXT, actor TEXT, scope TEXT, key TEXT, old TEXT, new TEXT
);
-- 설정 page "base 브랜치에서 시험 실행": detached `tp check --repo --ref --record <id>`
CREATE TABLE IF NOT EXISTS config_check_runs (
  id INTEGER PRIMARY KEY AUTOINCREMENT, repo TEXT, ref TEXT, sha TEXT,
  status TEXT {sql_check_in("status", ConfigCheckStatus)},
  results TEXT, log_path TEXT,
  pid INTEGER, error TEXT, started_at TEXT, finished_at TEXT
);
CREATE TABLE IF NOT EXISTS runs (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  ticket_gid TEXT REFERENCES tickets(gid) ON DELETE CASCADE,
  repo TEXT,
  worktree_id TEXT,
  worktree_name TEXT,
  worktree_path TEXT,
  branch TEXT,
  terminal TEXT,
  ws_status TEXT {sql_check_in("ws_status", WorkspaceStatus)},
  ws_comment TEXT,
  block_reason TEXT {sql_check_in("block_reason", BlockReason)},
  state TEXT {sql_check_in("state", RunState)},              -- active | finished | abandoned
  origin TEXT {sql_check_in("origin", RunOrigin)},             -- dispatch | adopt
  created_at TEXT,
  updated_at TEXT,
  raw_json TEXT,
  agent_json TEXT
);
CREATE TABLE IF NOT EXISTS prs (
  url TEXT PRIMARY KEY,
  run_id INTEGER REFERENCES runs(id) ON DELETE SET NULL,
  ticket_gid TEXT REFERENCES tickets(gid) ON DELETE CASCADE,
  repo TEXT,
  github TEXT,
  number INTEGER,
  title TEXT,
  state TEXT {sql_check_in("state", PRState)},
  is_draft INTEGER,
  head_sha TEXT,
  created_at TEXT,
  updated_at TEXT
);
CREATE TABLE IF NOT EXISTS reviews (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  pr_url TEXT REFERENCES prs(url) ON DELETE CASCADE,
  ticket_gid TEXT REFERENCES tickets(gid) ON DELETE SET NULL,
  head_sha TEXT,
  verdict TEXT {sql_check_in("verdict", ReviewVerdict)},            -- approve | changes | blocked
  summary TEXT,
  body TEXT,
  comment_url TEXT,
  posted INTEGER DEFAULT 0,
  created_at TEXT,
  rework_at TEXT           -- when a 'changes' verdict was sent back to the agent (tp dispatch)
);
CREATE TABLE IF NOT EXISTS events (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  ts TEXT, kind TEXT, ticket_gid TEXT, message TEXT,
  tick_id TEXT, run_id INTEGER, data_json TEXT
);
CREATE INDEX IF NOT EXISTS events_ticket_gid ON events(ticket_gid);
-- Details scoped to ticket history. Preserve the events rowid for callers that use last_insert_rowid().
CREATE TABLE IF NOT EXISTS ticket_history_event_details (
  event_id INTEGER PRIMARY KEY REFERENCES events(id) ON DELETE CASCADE, detail TEXT, block_id INTEGER
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS metric_markers (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  at REAL NOT NULL, label TEXT NOT NULL, kind TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS metric_agent_runs (
  log TEXT PRIMARY KEY, handle TEXT, kind TEXT NOT NULL, ticket_gid TEXT,
  started_at REAL, finished_at REAL, has_ws_set INTEGER, exit_event INTEGER,
  tool TEXT, tokens INTEGER, tool_calls INTEGER,
  help_calls INTEGER, dev_calls INTEGER, wait_calls INTEGER,
  -- TOOTHPASTE-123: tokens split (tokens = their sum). Cache-excluded (new work) = input + cache_write + output.
  -- split_unreadable = 1: measured before the split and its re-read found no session file or another total (no commas here: SQLite DROP COLUMN)
  input_tokens INTEGER, cache_read_tokens INTEGER, cache_write_tokens INTEGER, output_tokens INTEGER,
  split_unreadable INTEGER,
  subagent_calls INTEGER, subagent_tokens INTEGER,
  -- TOOTHPASTE-571: model/effort/ultracode metadata from runner .log.json
  model TEXT, effort TEXT, ultracode INTEGER
);
CREATE INDEX IF NOT EXISTS metric_agent_pending ON metric_agent_runs(finished_at,started_at DESC);
CREATE TABLE IF NOT EXISTS metric_review_starts (
  log TEXT NOT NULL, at REAL NOT NULL, ticket_gid TEXT NOT NULL,
  PRIMARY KEY (log, at)
);
CREATE TABLE IF NOT EXISTS metric_review_tokens (
  log TEXT NOT NULL, ticket_gid TEXT NOT NULL, started_at REAL NOT NULL, tokens INTEGER,
  PRIMARY KEY (log, ticket_gid)
);
-- metrics_ci.py (TOOTHPASTE-125): finished GitHub Actions runs, one row per attempt; times are unix seconds.
-- pr_number / pr_base: the run's PR (named by GitHub, else looked up: by branch and time, or by merge commit after a merge)
CREATE TABLE IF NOT EXISTS metric_ci_runs (
  repo TEXT NOT NULL, run_id INTEGER NOT NULL, run_attempt INTEGER NOT NULL,
  workflow TEXT, event TEXT, head_branch TEXT, head_sha TEXT, pr_number INTEGER, pr_base TEXT,
  created_at REAL, run_started_at REAL, updated_at REAL, conclusion TEXT,
  PRIMARY KEY (repo, run_id, run_attempt)
);
-- TOOTHPASTE-123: the split of a metric_review_tokens share (tokens = their sum). A separate table, not more columns:
-- the code from before the split inserts four positional values into metric_review_tokens and still works after a
-- rollback. A row whose sum differs from the share's tokens is stale and not used.
CREATE TABLE IF NOT EXISTS metric_review_token_split (
  log TEXT NOT NULL, ticket_gid TEXT NOT NULL,
  input_tokens INTEGER NOT NULL, cache_read_tokens INTEGER NOT NULL, cache_write_tokens INTEGER NOT NULL,
  output_tokens INTEGER NOT NULL,
  PRIMARY KEY (log, ticket_gid)
);
-- TP-105 수신함 alerts the owner has to look at (events is the log): priority urgent | action | info; read_at NULL = unread
CREATE TABLE IF NOT EXISTS notifications (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  ts TEXT, kind TEXT, priority TEXT {sql_check_in("priority", NotificationPriority)},
  ticket_gid TEXT, title TEXT, body TEXT, href TEXT, read_at TEXT
);
CREATE TABLE IF NOT EXISTS meta (k TEXT PRIMARY KEY, v TEXT);
-- TP-152 로컬망 공유 logins (lan.py): id_hash = sha256 of the cookie (the cookie itself is never stored), org = the
-- org checked at login, checked_at = last org membership check
CREATE TABLE IF NOT EXISTS sessions (
  id_hash TEXT PRIMARY KEY, login TEXT, org TEXT, created_at TEXT, last_seen TEXT, checked_at TEXT, ip TEXT
);
CREATE TABLE IF NOT EXISTS staging_diffs (
  repo TEXT PRIMARY KEY,
  github TEXT,
  prod_branch TEXT,
  staging_branch TEXT,
  staging_head TEXT,
  ahead INTEGER,
  hotfixes INTEGER,          -- non-merge commits in prod that staging lacks (staging -> prod may conflict)
  via_ahead INTEGER,         -- via repos: commits in main that production lacks
  pipeline TEXT,             -- staging pipeline status for staging_head (Succeeded/InProgress/Failed/...) or NULL
  verdict TEXT {sql_check_in("verdict", StagingDiffVerdict)},              -- ready | building | broken | none | error
  oldest_at TEXT,            -- committer date of the oldest commit not in prod
  items_json TEXT,           -- [{{kind: ticket|pr|commit|merge, ...}}]
  error TEXT,
  checked_at TEXT,
  note_md TEXT, note_level TEXT, note_head TEXT, note_at TEXT
);
-- ^ diffs.py: production vs staging per repo (automation "ticket-pilot: staging diff")
CREATE TABLE IF NOT EXISTS cleanups (
  path TEXT PRIMARY KEY,     -- ticket worktree path (runs.worktree_path)
  ticket_gid TEXT, key TEXT, repo TEXT, branch TEXT,
  heads TEXT,                -- sorted head shas of the merged PRs that were checked
  prs_json TEXT,             -- [{{number, url, merge_sha, head_sha, live: merge|cherry|patch|agent|null, signals}}]
  prod_sha TEXT, prod_note TEXT,
  status TEXT {sql_check_in("status", CleanupStatus)},               -- waiting | ambiguous | kept | removing | removed | error
  reason TEXT,
  agent_verdict TEXT {sql_check_in("agent_verdict", CleanupAgentVerdict)},
  agent_note TEXT, agent_sha TEXT,
  checked_at TEXT, removed_at TEXT
);
-- ^ cleanup.py: remove ticket worktrees once production has their change (automation "ticket-pilot: worktree cleanup")
CREATE TABLE IF NOT EXISTS checks (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  pr_url TEXT REFERENCES prs(url) ON DELETE CASCADE,
  ticket_gid TEXT REFERENCES tickets(gid) ON DELETE SET NULL,
  head_sha TEXT,
  name TEXT,               -- project_map.json repos.<name>.checks[].name, or the GitHub check name for "ci" repos
  cmd TEXT,
  status TEXT {sql_check_in("status", CheckStatus)},             -- running | pass | fail | flaky (failed, passed on the rerun) | timeout | error | ci_pending
  exit_code INTEGER,
  duration_s REAL,
  log_path TEXT,           -- data/checks/<repo>-<n>-<sha7>-<name>.log, or the GitHub details URL
  created_at TEXT,
  finished_at TEXT,
  attempt INTEGER DEFAULT 1,   -- 2 = rerun after tp could not run the checks (error)
  UNIQUE (pr_url, head_sha, name)   -- also the lock: one run per PR head
);
-- ^ checks.py: tp's own checks on the PR head (tp check); gate the review queue and the dashboard approval
CREATE TABLE IF NOT EXISTS releases (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  day TEXT,                -- KST date of the release train
  repo TEXT,               -- repos.name ('' for a "nothing to release" marker)
  github TEXT,
  status TEXT {sql_check_in("status", ReleaseStatus)},             -- pending | deploying | done | aborted | failed | empty
  reason TEXT,
  prs_json TEXT,           -- [{{url, number, key, title}}]
  release_pr_url TEXT,     -- the staging -> main PR
  merge_sha TEXT,
  started_at TEXT,
  merged_at TEXT,
  finished_at TEXT
);
-- chat.py (프로젝트 page 채팅): the owner's conversations with a headless agent in a repo's checkout. session = the
-- conversation ID the next turn resumes; tool = the agent it belongs to (a tool change starts over).
-- project_id (TP-91, added by _migrate) = the project it belongs to; repo = the checkout its session runs in
CREATE TABLE IF NOT EXISTS chat_conversations (
  id TEXT PRIMARY KEY, repo TEXT, title TEXT, session TEXT, tool TEXT, created_at TEXT, updated_at TEXT
);
-- one row per message or compaction. A NULL text marks a running process (handle = runner handle).
-- A finished compaction stores the handoff in text, which chat.messages displays as a divider.
CREATE TABLE IF NOT EXISTS chat_messages (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  conversation_id TEXT REFERENCES chat_conversations(id) ON DELETE CASCADE,
  role TEXT {sql_check_in("role", ChatRole)},
  text TEXT, ts TEXT,
  handle TEXT, failed INTEGER DEFAULT 0, finished_at TEXT
);
CREATE INDEX IF NOT EXISTS chat_messages_conv ON chat_messages(conversation_id, id);
"""

ROUTINE_TABLES = f"""
CREATE TABLE IF NOT EXISTS routines (
  id TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  description TEXT NOT NULL DEFAULT '',
  enabled INTEGER NOT NULL DEFAULT 1,
  schedule_kind TEXT NOT NULL {sql_check_in("schedule_kind", RoutineScheduleKind, nullable=False)},
  schedule_spec TEXT NOT NULL,
  timezone TEXT NOT NULL DEFAULT 'Asia/Seoul',
  prompt TEXT NOT NULL,
  project_id TEXT,
  repo TEXT,
  agent_json TEXT,
  timeout_min INTEGER NOT NULL DEFAULT 30,
  notify_mode TEXT NOT NULL DEFAULT 'always' {sql_check_in("notify_mode", RoutineNotifyMode, nullable=False)},
  builder_chat_id TEXT,
  last_run_at TEXT,
  next_run_at TEXT,
  last_status TEXT {sql_check_in("last_status", RoutineRunStatus)},
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS routine_runs (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  routine_id TEXT NOT NULL REFERENCES routines(id) ON DELETE CASCADE,
  trigger TEXT NOT NULL {sql_check_in("trigger", TriggerSource, nullable=False)},
  status TEXT NOT NULL {sql_check_in("status", RoutineRunStatus, nullable=False)},
  handle TEXT,
  log_path TEXT,
  started_at TEXT NOT NULL,
  finished_at TEXT,
  duration_s REAL,
  exit_code INTEGER,
  summary TEXT,
  output TEXT,
  error TEXT,
  notify_skipped INTEGER NOT NULL DEFAULT 0,
  input_tokens INTEGER,
  cache_read_input_tokens INTEGER,
  cache_creation_input_tokens INTEGER,
  output_tokens INTEGER
);
CREATE INDEX IF NOT EXISTS routine_runs_routine ON routine_runs(routine_id, id DESC);
CREATE INDEX IF NOT EXISTS routine_runs_status ON routine_runs(status);
CREATE TABLE IF NOT EXISTS routine_builder_chats (
  id TEXT PRIMARY KEY,
  routine_id TEXT REFERENCES routines(id) ON DELETE SET NULL,
  title TEXT NOT NULL DEFAULT '',
  session TEXT,
  tool TEXT,
  draft_json TEXT,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS routine_builder_messages (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  chat_id TEXT NOT NULL REFERENCES routine_builder_chats(id) ON DELETE CASCADE,
  role TEXT NOT NULL CHECK (role IN ('user', 'assistant')),
  text TEXT,
  ts TEXT NOT NULL,
  handle TEXT,
  failed INTEGER NOT NULL DEFAULT 0,
  finished_at TEXT
);
CREATE INDEX IF NOT EXISTS routine_builder_messages_chat ON routine_builder_messages(chat_id, id);
"""

REVIEW_FINDINGS_TABLES = f"""
CREATE TABLE IF NOT EXISTS review_findings (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  review_id INTEGER NOT NULL REFERENCES reviews(id) ON DELETE CASCADE,
  repo TEXT NOT NULL DEFAULT '',
  pr_url TEXT NOT NULL,
  head_sha TEXT NOT NULL,
  category TEXT NOT NULL,
  path TEXT NOT NULL DEFAULT '',
  symbol TEXT NOT NULL DEFAULT '',
  summary TEXT NOT NULL,
  rule_candidate TEXT NOT NULL DEFAULT '',
  status TEXT NOT NULL DEFAULT 'open' {sql_check_in("status", ReviewFindingStatus, nullable=False)},
  encoded_by TEXT,
  created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS review_findings_repo_status ON review_findings(repo, status);
CREATE INDEX IF NOT EXISTS review_findings_review_id ON review_findings(review_id);
CREATE INDEX IF NOT EXISTS review_findings_pr_url ON review_findings(pr_url);
"""

GARDENER_TABLES = f"""
CREATE TABLE IF NOT EXISTS gardener_runs (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  repo TEXT NOT NULL,
  trigger TEXT NOT NULL DEFAULT 'schedule' {sql_check_in("trigger", TriggerSource, nullable=False)},
  status TEXT NOT NULL {sql_check_in("status", GardenerRunStatus, nullable=False)},
  summary TEXT NOT NULL DEFAULT '',
  note TEXT NOT NULL DEFAULT '',
  tickets_json TEXT NOT NULL DEFAULT '[]',
  proposal_ids_json TEXT NOT NULL DEFAULT '[]',
  handle TEXT,
  log_path TEXT,
  error TEXT,
  started_at TEXT NOT NULL,
  finished_at TEXT,
  duration_s REAL,
  created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS gardener_runs_repo ON gardener_runs(repo, id DESC);
CREATE INDEX IF NOT EXISTS gardener_runs_status ON gardener_runs(status);
CREATE TABLE IF NOT EXISTS gardener_proposals (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  run_id INTEGER REFERENCES gardener_runs(id) ON DELETE SET NULL,
  repo TEXT NOT NULL,
  title TEXT NOT NULL,
  body TEXT NOT NULL,
  category TEXT NOT NULL DEFAULT '',
  path TEXT NOT NULL DEFAULT '',
  symbol TEXT NOT NULL DEFAULT '',
  pr_count INTEGER NOT NULL DEFAULT 0,
  finding_ids_json TEXT NOT NULL DEFAULT '[]',
  evidence_json TEXT NOT NULL DEFAULT '{{}}',
  status TEXT NOT NULL DEFAULT 'pending' {sql_check_in("status", GardenerProposalStatus, nullable=False)},
  ticket_key TEXT,
  ticket_gid TEXT,
  ticket_url TEXT,
  decided_at TEXT,
  decided_by TEXT,
  dismiss_reason TEXT,
  created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS gardener_proposals_repo_status ON gardener_proposals(repo, status);
CREATE INDEX IF NOT EXISTS gardener_proposals_status_id ON gardener_proposals(status, id DESC);
"""

PUSH_SUBSCRIPTION_TABLES = """
CREATE TABLE IF NOT EXISTS push_subscriptions (
  endpoint TEXT PRIMARY KEY,
  p256dh TEXT NOT NULL,
  auth TEXT NOT NULL,
  login TEXT,
  actor TEXT,
  server_url TEXT,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS push_subscriptions_updated ON push_subscriptions(updated_at DESC);
"""

PROJECT_MEMORY_MAX_CHARS = 4000

PROJECT_MEMORY_TABLES = f"""
CREATE TABLE IF NOT EXISTS project_memory (
  project_id TEXT PRIMARY KEY,
  content TEXT NOT NULL DEFAULT '' CHECK (length(content) <= {PROJECT_MEMORY_MAX_CHARS}),
  updated_at TEXT NOT NULL,
  updated_by TEXT
);
"""

CHAT_BTW_METRICS_TABLES = """
CREATE TABLE IF NOT EXISTS chat_btw_metrics (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  project_id TEXT,
  thread_id TEXT NOT NULL,
  mode TEXT NOT NULL CHECK (mode IN ('fork', 'lightweight')),
  reason TEXT,
  tool TEXT,
  failed INTEGER NOT NULL DEFAULT 0,
  finished_at TEXT NOT NULL,
  input_tokens INTEGER,
  cache_read_input_tokens INTEGER,
  cache_creation_input_tokens INTEGER,
  output_tokens INTEGER,
  context_tokens INTEGER
);
CREATE INDEX IF NOT EXISTS chat_btw_metrics_finished ON chat_btw_metrics(finished_at DESC);
"""

GLOBAL_CHAT_TABLES = """
CREATE TABLE IF NOT EXISTS global_chat_conversations (
  id TEXT PRIMARY KEY,
  title TEXT NOT NULL DEFAULT '',
  session TEXT,
  tool TEXT,
  draft_json TEXT,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL,
  is_main INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS global_chat_messages (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  conversation_id TEXT NOT NULL REFERENCES global_chat_conversations(id) ON DELETE CASCADE,
  role TEXT NOT NULL CHECK (role IN ('user', 'assistant', 'reset')),
  text TEXT,
  ts TEXT NOT NULL,
  handle TEXT,
  failed INTEGER NOT NULL DEFAULT 0,
  finished_at TEXT,
  attachments TEXT
);
CREATE INDEX IF NOT EXISTS global_chat_messages_conv ON global_chat_messages(conversation_id, id);
"""

CHAT_FTS_TABLE = """
CREATE VIRTUAL TABLE IF NOT EXISTS chat_messages_fts USING fts5(
  text,
  tokenize='unicode61'
)
"""

CHAT_FTS_TRIGGERS = (
    (
        "chat_messages_fts_ai",
        """
CREATE TRIGGER IF NOT EXISTS chat_messages_fts_ai AFTER INSERT ON chat_messages
WHEN NEW.text IS NOT NULL AND NEW.role IN ('user', 'assistant')
BEGIN
  INSERT INTO chat_messages_fts(rowid, text) VALUES (NEW.id, NEW.text);
END
""",
    ),
    (
        "chat_messages_fts_ad",
        """
CREATE TRIGGER IF NOT EXISTS chat_messages_fts_ad AFTER DELETE ON chat_messages
BEGIN
  DELETE FROM chat_messages_fts WHERE rowid = OLD.id;
END
""",
    ),
    (
        "chat_messages_fts_au",
        """
CREATE TRIGGER IF NOT EXISTS chat_messages_fts_au AFTER UPDATE OF text, role ON chat_messages
BEGIN
  DELETE FROM chat_messages_fts WHERE rowid = OLD.id;
  INSERT INTO chat_messages_fts(rowid, text)
    SELECT NEW.id, NEW.text WHERE NEW.text IS NOT NULL AND NEW.role IN ('user', 'assistant');
END
""",
    ),
)

NOTION_KEY_TABLES = """
CREATE TABLE IF NOT EXISTS notion_key_counters (
  prefix TEXT PRIMARY KEY,
  next_num INTEGER NOT NULL CHECK (next_num >= 1)
);
CREATE TABLE IF NOT EXISTS notion_ticket_keys (
  gid TEXT PRIMARY KEY,
  project_id TEXT NOT NULL,
  key TEXT NOT NULL UNIQUE COLLATE NOCASE,
  created_at TEXT NOT NULL
);
"""

MODEL_EVAL_TABLES = f"""
CREATE TABLE IF NOT EXISTS model_eval_runs (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  status TEXT NOT NULL {sql_check_in("status", ModelEvalRunStatus, nullable=False)},
  suites_json TEXT NOT NULL DEFAULT '[]',
  candidates_json TEXT NOT NULL DEFAULT '[]',
  total_tasks INTEGER NOT NULL DEFAULT 0,
  completed_tasks INTEGER NOT NULL DEFAULT 0,
  started_at TEXT NOT NULL,
  finished_at TEXT,
  error TEXT,
  pid INTEGER,
  created_by TEXT
);
CREATE INDEX IF NOT EXISTS model_eval_runs_status ON model_eval_runs(status);
CREATE TABLE IF NOT EXISTS model_eval_results (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  run_id INTEGER NOT NULL REFERENCES model_eval_runs(id) ON DELETE CASCADE,
  candidate_key TEXT NOT NULL,
  tool TEXT NOT NULL,
  model TEXT NOT NULL DEFAULT '',
  effort TEXT NOT NULL DEFAULT '',
  ultracode INTEGER NOT NULL DEFAULT 0,
  case_id TEXT NOT NULL,
  suite TEXT NOT NULL,
  passed INTEGER NOT NULL DEFAULT 0,
  verdict TEXT,
  expected_verdict TEXT,
  failures_json TEXT NOT NULL DEFAULT '[]',
  findings_count INTEGER NOT NULL DEFAULT 0,
  output_text TEXT NOT NULL DEFAULT '',
  input_tokens INTEGER,
  cache_read_tokens INTEGER,
  cache_write_tokens INTEGER,
  output_tokens INTEGER,
  duration_s REAL,
  error TEXT,
  created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS model_eval_results_run ON model_eval_results(run_id, id);
CREATE TABLE IF NOT EXISTS milestone_review_attributions (
  review_id INTEGER PRIMARY KEY REFERENCES reviews(id) ON DELETE CASCADE,
  ms_ticket_gid TEXT NOT NULL,
  head_sha TEXT NOT NULL DEFAULT '',
  attributions_json TEXT NOT NULL DEFAULT '[]',
  algo_version INTEGER NOT NULL DEFAULT 1,
  computed_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS milestone_review_attributions_ms ON milestone_review_attributions(ms_ticket_gid);
"""

SCHEMA = (
    _CORE_SCHEMA
    + NOTION_KEY_TABLES
    + ROUTINE_TABLES
    + REVIEW_FINDINGS_TABLES
    + GARDENER_TABLES
    + PUSH_SUBSCRIPTION_TABLES
    + PROJECT_MEMORY_TABLES
    + CHAT_BTW_METRICS_TABLES
    + GLOBAL_CHAT_TABLES
    + MODEL_EVAL_TABLES
)
