export type Stage =
  | "conflict"
  | "rework"
  | "queued"
  | "needs_repo"
  | "unmapped"
  | "waiting_dep"
  | "milestone_error"
  | "needs_staging"
  | "ms_hold"
  | "collecting"
  | "dispatched"
  | "in_progress"
  | "blocked"
  | "agent_done"
  | "pr_open"
  | "reviewed"
  | "approving"
  | "milestone"
  | "deploying"
  | "staged"
  | "merged"
  | "done"
  | "closed"
  | "skipped"
  | "open";

type RunState = "active" | "finished" | "abandoned";
type RunOrigin = "dispatch" | "adopt" | "milestone";
type WorkspaceStatus = "todo" | "in-progress" | "in-review" | "completed";
type BlockReason = "blocked" | "violation" | "agent_exit" | "agent_timeout" | "rework_cap" | "check_fail";
type PRState = "OPEN" | "MERGED" | "CLOSED";
type PRMergeable = "MERGEABLE" | "CONFLICTING";
export type CheckStatus = "running" | "pass" | "fail" | "flaky" | "timeout" | "error" | "ci_pending";
export type ReviewVerdict = "approve" | "changes" | "blocked";
type StagingDiffVerdict = "ready" | "building" | "broken" | "none" | "error";
export type ReleaseStatus = "requested" | "pending" | "running" | "deploying" | "done" | "aborted" | "failed" | "cancelled" | "empty";
type ConfigCheckStatus = "running" | "pass" | "fail" | "error";

export interface Ticket {
  gid: string;
  key: string;
  name: string;
  url: string;
  project_gid: string | null;
  project_name: string | null;
  section: string | null;
  parent_gid: string | null;
  parent_name: string | null;
  parent_url: string | null;
  milestone_error: string | null;
  milestone_kind_blocked?: boolean;
  staging_config_error?: string | null;
  due_on: string | null;
  tags: string | null;
  has_tag: number;
  deps_json: string | null; // [{gid, name, completed, landed}]; landed = feature base the dep's PR merged into
  open_deps: number;
  completed: number;
  assigned: number;
  stage: Stage;
  repo_override: string | null;
  skip: number;
  approve_requested_at: string | null;
  approve_error: string | null;
  reply: string | null;
  /** The owner's reason for approving although tp checks did not pass; applies to check_override_sha only */
  check_override: string | null;
  check_override_sha: string | null;
  /** The owner's reason for approving although the AI review said blocked/changes; applies to review_override_sha only */
  review_override: string | null;
  review_override_sha: string | null;
  /** the task belongs to an Asana or Notion milestone (milestone.py) */
  in_milestone: number | null;
  /** milestone tickets: when the owner pressed 마일스톤 작업 완료 (cleared when a subtask is in progress again) */
  ms_done_at: string | null;
  /** when the stage became done/closed (cleared on reopen); the board hides ones older than DONE_KEEP_DAYS */
  done_at: string | null;
  asana_modified_at: string | null;
}
interface Run {
  id: number;
  ticket_gid: string;
  repo: string;
  worktree_name: string;
  worktree_path: string | null;
  branch: string | null;
  terminal: string | null;
  ws_status: WorkspaceStatus | null;
  ws_comment: string | null;
  block_reason: BlockReason | null;
  state: RunState | null;
  origin: RunOrigin | null;
  created_at: string;
  updated_at: string;
}
export interface PR {
  ticket_gid: string;
  repo: string;
  url: string;
  number: number;
  title: string | null;
  state: PRState;
  is_draft: number;
  head_sha: string | null;
  /** Verdicts for this head, with and without check-generated reviews. */
  head_verdict: ReviewVerdict | null;
  head_ai_verdict: ReviewVerdict | null;
  latest_review_summary: string | null;
  rework_count: number;
  base: string | null;
  updated_at: string | null;
  merged_at: string | null;
  release_id: number | null;
  /** track.py: when the merge was seen in what production last deployed (outside the #03 train) */
  prod_at: string | null;
  prod_note: string | null;
  /** GitHub mergeability vs its base; null = not computed yet (scan re-reads it every 5 min) */
  mergeable: PRMergeable | null;
  /** open PRs only: tp's own checks of the head commit (checks.py) */
  checks?: PrChecks;
  /** Milestone routing reason shown in place of a direct deploy action on an open PR. */
  direct_deploy_error?: string | null;
  staging_deploy_error?: string | null;
  awaiting_milestone_round?: boolean;
}
export interface CheckRow {
  id: number;
  name: string;
  cmd: string;
  status: CheckStatus;
  exit_code: number | null;
  duration_s: number | null;
  /** data/checks/... log, or the GitHub details URL for CI repos */
  log_path: string | null;
  created_at: string;
  finished_at: string | null;
}
export interface PrChecks {
  /** none = the repo has no checks (not gated) */
  state: "none" | "pending" | "pass" | "fail" | "error";
  rows: CheckRow[];
  /** why the approval is blocked (release.approval_target), or null */
  gate: string | null;
}
export interface Review {
  id: number;
  ticket_gid: string;
  pr_url: string;
  verdict: ReviewVerdict;
  summary: string;
  body: string;
  comment_url: string | null;
  head_sha: string | null;
  created_at: string;
  /** null = AI review, "check" = tp check failure sent back to the agent */
  source: "check" | null;
  /** set when this review was sent back to the agent as a fix round (review.rework_rounds) */
  rework_at: string | null;
}
interface Repo {
  name: string;
  path: string;
  github: string | null;
  description: string | null;
  /** read-only settings the 작업실 factory draws (server.factory_repo, TP-127) */
  agent: { tool: string; model: string | null };
  checks: string[];
  ci: boolean;
  deploy: Pick<Rule, "train" | "modes" | "merge"> | null;
  max_rework: number;
}
interface ProjectMapRow {
  /** tp project id (TP-91) */
  project_id: string;
  /** its Asana project, null when it has none */
  project_gid: string | null;
  project_name: string;
  repo: string | null;
  role: string | null;
  is_default: number;
  confidence: string | null;
  note: string | null;
}
export interface EventRow {
  id: number;
  ts: string;
  kind: string;
  message: string;
  actor?: string | null; // TP-152: GitHub login (LAN) or owner_name (127.0.0.1); null = tp itself
}
/** 로컬망 공유 (TP-152) */
export interface LanMe {
  local: boolean;
  login: string | null;
  actor: string | null;
  /** Docker mode (TP-164): everyone logs in; admin = in TP_ADMINS */
  docker?: boolean;
  admin?: boolean;
  /** TP-166: TP_PUBLIC_URL, the tunnel's https address (Docker mode) */
  public_url?: string | null;
}
/** 설정 → 고급 "외부 공개" (TP-166): the cloudflared container's state */
export type TunnelStatus =
  /** TP-172: false in host mode, the only field then */
  | { docker: false }
  | { docker?: true; public_url: string | null; running: boolean; connections: number };
export interface LanStatus {
  enabled: boolean;
  org: string;
  /** may change it and force logouts: 127.0.0.1, in Docker mode an admin */
  local: boolean;
  docker?: boolean;
  address: string | null;
  sessions: { id: number; login: string; org: string; created_at: string; last_seen: string; ip: string }[];
}
export interface State {
  meta: {
    last_sync: string | null;
    last_scan: string | null;
    settings: { asana_tag: string; [k: string]: unknown };
    release_hold: boolean;
    next_release_at: string;
    /** per-repo deploy settings, normalized (core.repo_rules) */
    rules: Record<string, Rule>;
    modes: Record<Mode, string>;
    last_diff_scan: string | null;
    /** server.version: git describe of the checkout; update = a newer release tag tp tick saw, else null (TP-140) */
    version: { current: string; update: string | null };
  };
  staging_diffs: StagingDiff[];
  tickets: Ticket[];
  runs: Run[];
  prs: PR[];
  staged_pr_urls: Record<string, string[]>;
  repos: Repo[];
  project_map: ProjectMapRow[];
  releases: Release[];
  dev_servers?: DevServer[];
}
/** a milestone dev server (devserver.py, meta dev_servers) */
export interface DevServer {
  gid: string;
  repo: string;
  path: string;
  port: number;
  pid: number;
  log: string;
  cmd: string;
  started: string;
  alive: boolean;
  listening: boolean;
  /** log tail while it is not (yet) listening */
  tail: string;
}
interface DevProc {
  pid: number | null;
  cmd: string;
  cwd: string | null;
}
export interface DevConflict {
  port: number;
  busy: DevProc[];
  free: number;
}
/** /api/dev/check: worktree, .env check, command and port, who listens on it */
export interface DevCheck {
  running?: DevServer;
  path: string;
  repo: string;
  notes: string[];
  env: { files: string[]; copied: string[]; missing: Record<string, string[]>; warnings: string[] };
  cmd: string;
  how: string;
  port: number;
  /** the dev script hard-codes its port */
  fixed: boolean;
  busy: DevProc[];
  /** another milestone dev server of ours holds the port */
  ours: boolean;
  free?: number;
}
export interface DiffItem {
  kind: "ticket" | "pr" | "commit" | "merge";
  sha: string;
  date: string;
  author: string;
  number?: number;
  key?: string;
  title?: string;
  url?: string;
  stage?: Stage;
  msg?: string;
  /** already in production through a cherry-pick */
  live?: boolean;
}
/** diffs.py: production vs staging per repo ("ticket-pilot: staging diff") */
export interface StagingDiff {
  repo: string;
  github: string;
  prod_branch: string;
  staging_branch: string;
  staging_head: string | null;
  ahead: number | null;
  hotfixes: number | null;
  via_ahead: number | null;
  pipeline: string | null;
  verdict: StagingDiffVerdict;
  oldest_at: string | null;
  items_json: string | null;
  error: string | null;
  checked_at: string | null;
  note_md: string | null;
  note_level: "ok" | "check" | "hold" | null;
  note_head: string | null;
  note_at: string | null;
}
export type Mode = "staging" | "direct" | "promote" | "all" | "preview";
export type DeployRequest =
  | { mode: "staging" | "direct" | "preview"; ticket: string }
  | { mode: "promote"; ticket: string; pr_url: string }
  | { mode: "all"; repo: string };
export interface Rule {
  staging: { branch: string; pipeline?: string } | null;
  prod: { branch: string; pipeline?: string; workflow?: string; release?: boolean; ecs?: unknown; smoke?: string[] };
  via: string | null;
  target: string;
  merge: "merge" | "squash";
  modes: Mode[];
  train: boolean;
  version?: string;
  preview_label?: string;
  _note?: string;
}
export interface Release {
  id: number;
  day: string;
  repo: string;
  github: string | null;
  /** train rows: pending | deploying | done | aborted | failed | empty; dashboard deploys add requested | running | cancelled */
  status: ReleaseStatus;
  /** null = weekday train */
  mode: Mode | null;
  ticket_gid: string | null;
  step: string | null;
  version: string | null;
  requested_at: string | null;
  reason: string | null;
  prs_json: string | null;
  release_pr_url: string | null;
  merge_sha: string | null;
  started_at: string | null;
  merged_at: string | null;
  finished_at: string | null;
}
export interface AutomationsResponse {
  captured_at?: string;
  error?: string;
  automations?: { id: string; name: string; rrule: string; enabled: boolean; nextRunAt?: number | string; lastRunAt?: number | string }[];
  items?: { automationId: string; usageSummary?: { lastRunStatus?: string; knownRuns?: number; estimatedCostUsd?: number } }[];
}
/** 시스템 자동화 page (ticket_pilot/sysjobs.py): launchd / cron / Codex app automations on this Mac */
interface SystemJobFile {
  label: string;
  path: string;
  size: number | null;
  mtime: string | null;
}
export interface SystemJob {
  id: string;
  source: "launchd" | "cron" | "codex";
  name: string;
  file: string;
  command: string;
  schedule: string;
  spec?: string | null;
  status: "running" | "idle" | "failed" | "disabled" | "not_loaded" | "scheduled" | "paused" | "error";
  pid?: number | null;
  last_exit?: number | null;
  /** updaters/helpers installed by apps; hidden unless asked */
  app_item: boolean;
  logs: SystemJobFile[];
  error?: string;
}
export interface SystemJobsResponse {
  jobs: SystemJob[];
  errors: string[];
  collected_at: string;
}
export interface SystemJobLog extends SystemJobFile {
  log: string;
  truncated: boolean;
  error?: string;
}
interface UsageWindow {
  /** percent used, 0-100 */
  utilization: number;
  resets_at: string | null;
}
export interface ClaudeUsage {
  five_hour?: UsageWindow;
  seven_day?: UsageWindow;
  fetched_at?: string;
  checked_at?: string;
  error: string | null;
}
/** codex_usage.normalize: percent left in each limit window, unix seconds reset */
export interface CodexWindow {
  window: "primary" | "secondary";
  windowDurationMins: number | null;
  remainingPercent: number | null;
  resetAt: number | null;
}
interface CodexBucket {
  id: string;
  name: string;
  windows: CodexWindow[];
}
export interface CodexUsage {
  buckets?: CodexBucket[];
  fetched_at?: string;
  checked_at?: string;
  error: string | null;
}
type AntigravityUsage = { groups?: { name: string; limits: {
  name: string; used: number | null; remaining: number | null; reset_at: string | null;
}[] }[]; error?: string };
/** /api/agents/usage omits tools without an installed, authenticated CLI. */
export type AgentUsage = { claude?: ClaudeUsage | null; codex?: CodexUsage | null; agy?: AntigravityUsage };

// ---------------------------------------------------------------- 설정 page (GET /api/config, ticket_pilot/config.py)
export interface CheckCmd {
  name: string;
  cmd: string;
  dir?: string;
  /** switched off with a reason: kept, not run */
  off?: boolean;
  reason?: string;
}
export interface DeployRule {
  modes?: string[];
  merge?: string;
  train?: boolean;
  staging?: { branch: string; pipeline?: string } | null;
  prod: { branch: string; pipeline?: string; workflow?: string; release?: boolean; ecs?: { cluster: string; service: string }; smoke?: string[] };
  via?: string | null;
  version?: string | null;
  pr_into_staging?: boolean;
  preview_label?: string;
  _note?: string;
  [k: string]: unknown;
}
interface RepoLink {
  /** tp project id (TP-91); a link with only asana_gid goes to (or creates) the project of that Asana project */
  project_id?: string;
  asana_gid?: string;
  project?: string | null;
  role: string | null;
  default: boolean;
}
export interface AgentConf {
  tool?: string | null;
  model?: string | null;
  effort?: string | null;
  ultracode?: boolean | null;
}
export type GardenInterval = "daily" | "weekly" | "biweekly" | "monthly";
export type GardenScope = "findings" | "checks" | "reverts";
export type GardenMode = "propose" | "auto_ticket";
interface GardenGlobalConf {
  enabled: boolean;
}
export interface RepoGardenConf {
  enabled: boolean;
  mode: GardenMode;
  interval: GardenInterval;
  max_prs: number | string | null;
  min_occurrences: number | string | null;
  min_merged_prs: number | string | null;
  scope: GardenScope[];
  prose_audit: boolean;
}
export interface RepoConf {
  path: string | null;
  github: string | null;
  description: string | null;
  /** shell script run in each new ticket worktree before the agent starts (deps, .env) */
  setup?: string | null;
  /** branch new ticket worktrees start from when the repo has no feature base */
  worktree_base?: string | null;
  /** false = no automatic worktree prep (.env copy + pnpm/yarn/npm install) */
  auto_setup?: boolean | null;
  /** dev server of the 마일스톤 page: command ({port} = chosen port) and port; empty = auto-detect */
  dev?: { cmd?: string | null; port?: number | null } | null;
  /** repos whose production may need this repo's staging change first (staging diff review) */
  depends_on?: string[] | null;
  /** this repo's ticket agents; empty values = global agent tool / the CLI's own config */
  agent?: AgentConf | null;
  agent_instructions?: string | null;
  checks: CheckCmd[];
  ci: boolean;
  review: { max_rework_rounds?: number | string | null };
  garden?: Partial<RepoGardenConf> | null;
  deploy: DeployRule | null;
  links: RepoLink[];
  [k: string]: unknown;
}
/** /api/github/status: tp's own GitHub token (TP-112); the token itself never leaves the server */
export type GitHubStatus = { connected: boolean; login?: string; scopes?: string[]; error?: string };
/** /api/github/device (TP-143): the code to enter at verification_uri; the device_code stays on the server */
export type GitHubDevice = { user_code: string; verification_uri: string; expires_in: number; interval: number };
export type AsanaStatus = {
  enabled?: boolean;
  connected: boolean; name?: string; email?: string; env?: boolean; error?: string;
  workspaces?: { gid: string; name: string }[]; workspace?: string; // TP-148: workspaces of the PAT, the chosen gid
};
export type GlobalConf = Record<string, unknown> & {
  max_active_runs: number;
  agent: string;
  /** per-role agent cards (TP-168); a missing role follows `agent` */
  agents: Partial<Record<"work" | "review" | "check", AgentConf>>;
  agent_instructions: string;
  worktree_root: string;
  clone_root: string;
  branch_prefix: string;
  agent_max_min: number;
  agent_asana_write: boolean;
  asana_tag: string;
  owner_name: string;
  theme: string;
  review: { max_rework_rounds: number; [k: string]: unknown };
  check: { timeout_min: number; max_parallel: number; [k: string]: unknown };
  release: { weekdays: number[]; at: string; window_min: number; timezone: string; staging_branch: string; main_branch: string; [k: string]: unknown };
  deploy: { deploy_timeout_min: number; [k: string]: unknown };
  update: { auto: boolean; check_min: number };
  garden: GardenGlobalConf;
  notifications?: NotificationsGlobalConf;
  github_issues: Record<string, string>;
  hidden_projects: Record<string, string>;
};
export type ProjectSource = "asana" | "github" | "notion" | "none";
export interface NotionFilters {
  connection_id: string;
  data_source_id: string;
  parent_property?: string;
  blocked_by_property?: string;
  milestone_data_source_id?: string;
  milestone_property?: string;
  milestone_kind_property?: string;
  milestone_kind_option?: string;
  contains_property?: string;
  contains_text?: string;
  project_data_source_id?: string;
  project_page_id?: string;
  project_property?: string;
  assignee?: string;
  people_property?: string;
  date_property?: string;
  tag_property?: string;
  tag_option?: string;
  status_property?: string;
  status_option?: string;
  stage_statuses?: Partial<Record<Stage, string>>;
}
/** project.<id> (TP-91): a project's own name, where its tickets come from, and its repos */
export interface ProjectConf {
  name: string;
  source: ProjectSource;
  asana_gid: string | null;
  notion?: NotionFilters;
  repos: { repo: string; role: string | null; default?: boolean }[];
  [k: string]: unknown;
}
/** /api/agents/accounts returns account labels and the current Antigravity model catalog. */
type AgentLoginMethod = "cli" | "oauth_token" | "api_key";
export type AgentModel = { id: string; name: string; efforts: string[]; default_effort: string | null };
export type AgentAccount = { installed: boolean; version: string | null; logged_in: boolean; account: string[];
  method: AgentLoginMethod | null; saved: AgentLoginMethod | null; models?: AgentModel[]; neon_reason?: string | null };
export type AgentAccounts = { docker: boolean; admin: boolean; tools: Record<string, AgentAccount> };
/** /api/agents/codex/login (TP-179): codex login --device-auth; code = the one-time code shown to the owner */
export type CodexLogin = { state: "idle" | "pending" | "done" | "failed" | "expired"; url?: string; code?: string; expires_in?: number; error?: string };
export interface HistoryRow {
  id: number;
  ts: string;
  actor: string; // dashboard | cli | import, or who did it on the dashboard (TP-152)
  scope: string;
  key: string;
  old: unknown;
  new: unknown;
}
interface TrialResult {
  name: string;
  cmd: string;
  status: CheckStatus;
  exit_code: number | null;
  duration_s: number;
  log: string;
}
export interface TrialRun {
  id: number;
  repo: string;
  ref: string;
  sha: string | null;
  status: ConfigCheckStatus;
  results: TrialResult[];
  error: string | null;
  started_at: string;
  finished_at: string | null;
}
export interface ConfigChange {
  scope: string;
  key: string;
  old: unknown;
  new: unknown;
}
export interface AgentModelsState {
  agent_models: Record<string, AgentModel[]>;
  agy_neon_reason?: string | null;
}
export interface RepoInfo {
  repo: string;
  path_ok: boolean;
  review_md: boolean;
  base_ref: string | null;
}
export interface ConfigState {
  config: { global: GlobalConf; repo: Record<string, RepoConf>; project: Record<string, ProjectConf> };
  read_only: string[];
  modes: string[];
  merges: string[];
  versions: string[];
  agents: string[];
  agent_efforts: Record<string, string[]>;
  notification_priorities?: NotificationPriority[];
  check_runs: Record<string, TrialRun>;
  /** Asana projects known from the settings and synced tickets: gid -> name */
  projects: Record<string, string>;
  imported_at: string | null;
  backups: { dir: string; count: number };
}


// ---------------------------------------------------------------- 프로젝트 page (chat.py)
interface ProjectRepo {
  name: string;
  role: string | null;
  default: boolean;
  description: string;
  github: string;
  path: string;
  path_ok: boolean;
}
/** a project (TP-91): 1..N repos, default repo first; unsorted = 미분류 (the repos no project links) */
export interface Project {
  id: string;
  name: string;
  source: ProjectSource | null;
  asana_gid: string | null;
  unsorted: boolean;
  repos: ProjectRepo[];
  /** the default repo: the chat runs in its checkout (description/github/path/path_ok/agent are its values) */
  repo: string | null;
  description: string;
  github: string;
  path: string;
  path_ok: boolean;
  agent: string; // e.g. "codex", "claude opus/high"
  conversations: number;
  running: number;
  /** finished replies not seen yet (TP-103) */
  unread: number;
  last_at: string | null;
}

export type NotificationPriority = "urgent" | "action" | "info";
export type NotificationKind =
  | "blocked"
  | "deploy_failed"
  | "update_failed"
  | "routine_failed"
  | "ms_ready"
  | "review_approved"
  | "gardener_proposal"
  | "deploy_done"
  | "review_changes"
  | "gardener_ticket"
  | "routine_done"
  | "update_skipped"
  | "review"
  | "deploy"
  | "routine"
  | "gardener";

export interface NotificationSummary {
  total: number;
  urgent: number;
  action: number;
  info: number;
  actionable: number;
}

interface NotificationsGlobalConf {
  push_min_priority: NotificationPriority;
}

/** 수신함 (/api/chat/inbox): a conversation with unread replies; preview/at/failed are of its newest reply */
export interface InboxItem {
  id: string;
  title: string;
  project_id: string;
  project: string;
  unread: number;
  last_id: number;
  preview: string;
  failed: boolean;
  at: string;
}
/** 수신함 alert (TP-105, TOOTHPASTE-285, notifications table) */
export interface InboxNotification {
  id: number;
  ts: string;
  kind: NotificationKind | (string & {});
  priority?: NotificationPriority;
  ticket_gid: string | null;
  title: string;
  body: string;
  /** a dashboard hash (including #projects/<id>/blocked/<ticket gid>) or a URL */
  href: string;
  /** review alerts: the PR */
  pr_url?: string;
  ticket_key: string | null;
  ticket_url: string | null;
}

export interface InboxResponse {
  items: InboxItem[];
  notifications: InboxNotification[];
  notifications_summary?: NotificationSummary;
  notifications_push_min_priority?: NotificationPriority;
}

/** 프로젝트 추가 wizard (/api/onboard/*) */
export interface GithubRepo {
  full_name: string;
  description: string | null;
  default_branch: string;
}
export interface PathCheck {
  exists: boolean;
  is_git: boolean;
  origin: string | null;
  matches: boolean;
}
export interface CloneJob {
  id: number;
  github: string;
  path: string;
  status: "running" | "done" | "error" | "exists";
  error: string | null;
}

/** GET /api/update (server.update_info); log = update.log lines after ?since= */
export interface UpdateInfo {
  current: string;
  latest: string | null;
  checked_at: string | null;
  blocked: string | null;
  available: boolean;
  /** Docker installs without the host manager display the setup command. */
  command: string | null;
  docker_update?: {
    id?: string;
    tag?: string;
    state?: "idle" | "queued" | "pulling" | "switching" | "failed" | "done";
    message?: string;
  };
  notes: { tag: string; items: string[] }[];
  log?: string[];
}

/** GET /api/mode (server.mode_info, TP-165); log = mode.log lines after ?since= */
export interface ModeInfo {
  current: "docker" | "macos" | "linux";
  /** the last `tp mode` run (~/tp-work/mode-state.json) */
  state: { to: "docker" | "host"; done: string[]; started: string; finished?: string; port?: number; admins?: string } | null;
  /** Docker mode: the host command that switches back instead of the button */
  command: string | null;
  /** the Docker environment check; null in Docker mode */
  checks: { id: string; title: string; ok: boolean; detail: string; fix: string }[] | null;
  log?: string[];
}

// ---------------------------------------------------------------- 사용자 정의 자동화(루틴) (/api/routines*)
export type RoutineScheduleKind = "interval" | "daily" | "weekly" | "cron";
export type RoutineScheduleSpec =
  | { every_min: number }
  | { hour: number; minute: number }
  | { days: number[]; hour: number; minute: number }
  | { expr: string };
export type RoutineNotifyMode = "always" | "on_error" | "on_change" | "never";
export type RoutineRunStatus = "running" | "completed" | "failed" | "timeout" | "stopped";
export type RoutineRunTrigger = "schedule" | "manual";

interface RoutineRunTokens {
  input: number | null;
  cache_read_input: number | null;
  cache_creation_input: number | null;
  output: number | null;
  total: number | null;
}

export interface RoutineRun {
  id: number;
  routine_id: string;
  routine_name?: string;
  trigger: RoutineRunTrigger;
  status: RoutineRunStatus;
  handle: string | null;
  log_path: string | null;
  started_at: string;
  finished_at: string | null;
  duration_s: number | null;
  exit_code: number | null;
  summary: string | null;
  output?: string | null;
  error: string | null;
  notify_skipped: boolean;
  input_tokens: number | null;
  cache_read_input_tokens: number | null;
  cache_creation_input_tokens: number | null;
  output_tokens: number | null;
  tokens?: RoutineRunTokens;
}

interface RoutineRunLogTail {
  run_id: number;
  log_path: string | null;
  stdout: string;
  stderr: string;
  truncated: boolean;
  stdout_truncated: boolean;
  stderr_truncated: boolean;
}

export interface Routine {
  id: string;
  name: string;
  description: string;
  enabled: boolean;
  schedule_kind: RoutineScheduleKind;
  schedule_spec: RoutineScheduleSpec;
  timezone: string;
  prompt: string;
  project_id: string | null;
  repo: string | null;
  agent: AgentConf | null;
  timeout_min: number;
  notify_mode: RoutineNotifyMode;
  builder_chat_id: string | null;
  last_run_at: string | null;
  next_run_at: string | null;
  last_status: RoutineRunStatus | null;
  created_at: string;
  updated_at: string;
  running: boolean;
  last_run?: RoutineRun | null;
}

interface RoutineStats {
  total: number;
  enabled: number;
  running: number;
  recent_24h_completed: number;
  recent_24h_failed: number;
}

export interface RoutinesResponse {
  routines: Routine[];
  stats: RoutineStats;
}

export interface RoutineDetailResponse {
  routine: Routine;
  runs: RoutineRun[];
}

export interface RoutineRunsResponse {
  runs: RoutineRun[];
  total: number;
}

export interface RoutineRunDetailResponse {
  run: RoutineRun;
  routine: Routine;
  log_tail: RoutineRunLogTail;
}

export interface RoutineDraft {
  name: string;
  description: string;
  schedule_kind: RoutineScheduleKind;
  schedule_spec: RoutineScheduleSpec;
  timezone: string;
  project_id: string | null;
  repo: string | null;
  notify_mode: RoutineNotifyMode;
  timeout_min: number;
  prompt: string;
  enabled?: boolean;
  agent?: AgentConf | null;
}

export interface RoutineBuilderChat {
  id: string;
  routine_id: string | null;
  title: string;
  tool: string | null;
  draft: RoutineDraft | null;
  running: boolean;
  created_at: string;
  updated_at: string;
}

export interface RoutineBuilderMessage {
  id: number;
  chat_id: string;
  role: "user" | "assistant";
  text: string | null;
  ts: string;
  failed: boolean;
  finished_at: string | null;
  agent: string | null;
}

export interface RoutineBuilderMessagesResponse {
  chat: RoutineBuilderChat;
  messages: RoutineBuilderMessage[];
  draft: RoutineDraft | null;
  busy: { since: string; log: string } | null;
}

export interface RoutineCreatePayload {
  name: string;
  prompt: string;
  schedule_kind: RoutineScheduleKind;
  schedule_spec: RoutineScheduleSpec;
  description?: string;
  enabled?: boolean;
  timezone?: string;
  project_id?: string | null;
  repo?: string | null;
  agent?: AgentConf | null;
  timeout_min?: number;
  notify_mode?: RoutineNotifyMode;
  builder_chat_id?: string | null;
  run_now?: boolean;
}

export type RoutineUpdatePayload = { id: string } & Partial<Omit<RoutineCreatePayload, "run_now">>;

// ---------------------------------------------------------------- 코드베이스 정원사 (/api/gardener*)
export type GardenerRunTrigger = "schedule" | "manual";
export type GardenerRunStatus = "running" | "proposed" | "created" | "noop" | "skipped" | "failed";
export type GardenerProposalStatus = "pending" | "approved" | "dismissed";
export type ReviewFindingStatus = "open" | "encoded" | "wontfix";
type ReviewFindingCategory =
  | "type-safety"
  | "dead-code"
  | "test-missing"
  | "boundary"
  | "naming"
  | "comment"
  | "security"
  | "other";

export interface GardenerRun {
  id: number;
  repo: string;
  trigger: GardenerRunTrigger;
  status: GardenerRunStatus;
  summary: string;
  note: string;
  tickets: string[];
  proposal_ids: number[];
  handle: string | null;
  log_path: string | null;
  error: string | null;
  started_at: string;
  finished_at: string | null;
  duration_s: number | null;
  created_at: string;
}

export interface GardenerProposal {
  id: number;
  run_id: number | null;
  repo: string;
  title: string;
  body: string;
  category: string;
  path: string;
  symbol: string;
  pr_count: number;
  finding_ids: number[];
  evidence: Record<string, unknown> | unknown[];
  status: GardenerProposalStatus;
  ticket_key: string | null;
  ticket_gid: string | null;
  ticket_url: string | null;
  decided_at: string | null;
  decided_by: string | null;
  dismiss_reason: string | null;
  created_at: string;
}

interface GardenerOpenTicket {
  gid: string;
  key: string;
  name: string;
  url: string | null;
  stage: Stage;
}

interface GardenerOpenPr {
  url: string;
  number: number;
  title: string | null;
  ticket_gid: string | null;
}

export interface GardenerRepoStatus {
  repo: string;
  eligible: boolean;
  reasons: string[];
  garden: RepoGardenConf;
  last_run_at: string | null;
  last_result: GardenerRunStatus | null;
  last_tickets: string[];
  last_run: GardenerRun | null;
  running_run: GardenerRun | null;
  merged_prs_since: number;
  open_findings_count: number;
  new_open_findings: number;
  open_gardener_tickets: GardenerOpenTicket[];
  open_gardener_prs: GardenerOpenPr[];
  pending_proposals: GardenerProposal[];
  pending_proposals_count: number;
}

export type GardenerRecurrenceStatus =
  | "observing"
  | "no_recurrence"
  | "improved"
  | "unchanged"
  | "recurred";

export interface GardenerRecurrenceTicket {
  proposal_id: number;
  repo: string;
  title: string;
  category: string;
  path: string;
  symbol: string;
  ticket_key: string | null;
  ticket_gid: string | null;
  ticket_url: string | null;
  decided_at: string | null;
  completed_at: string;
  window_days: number;
  observed_after_days: number;
  before_findings: number;
  after_findings: number;
  before_prs: number;
  after_prs: number;
  before_reviewed_prs: number;
  after_reviewed_prs: number;
  before_rate: number | null;
  after_rate: number | null;
  rate_delta: number | null;
  change_pct: number | null;
  status: GardenerRecurrenceStatus;
}

export interface GardenerRecurrenceCategory {
  category: string;
  ticket_count: number;
  before_findings: number;
  after_findings: number;
  before_prs: number;
  after_prs: number;
  change_pct: number | null;
}

interface GardenerRecurrenceSummary {
  completed_tickets: number;
  before_findings: number;
  after_findings: number;
  before_prs: number;
  after_prs: number;
  no_recurrence_count: number;
  improved_count: number;
  recurred_count: number;
  change_pct: number | null;
}

export interface GardenerRecurrenceMetrics {
  window_days: number;
  summary: GardenerRecurrenceSummary;
  categories: GardenerRecurrenceCategory[];
  tickets: GardenerRecurrenceTicket[];
}

export interface GardenerOverviewResponse {
  global_enabled: boolean;
  garden: GardenGlobalConf;
  eligible_count: number;
  pending_proposals_count: number;
  repos: GardenerRepoStatus[];
  proposals: GardenerProposal[];
  runs: GardenerRun[];
  recurrence?: GardenerRecurrenceMetrics;
}

export interface GardenerRunsResponse {
  runs: GardenerRun[];
  total: number;
}

interface GardenerRunLogTail {
  run_id: number;
  log_path: string | null;
  stdout: string;
  stderr: string;
  truncated: boolean;
  stdout_truncated: boolean;
  stderr_truncated: boolean;
}

export interface GardenerRunLogResponse {
  run: GardenerRun;
  log_tail: GardenerRunLogTail;
}

export interface ReviewFinding {
  id: number;
  review_id: number;
  repo: string;
  pr_url: string;
  head_sha: string;
  category: ReviewFindingCategory;
  path: string;
  symbol: string;
  summary: string;
  rule_candidate: string;
  status: ReviewFindingStatus;
  encoded_by: string | null;
  created_at: string;
}

interface ReviewFindingSummary {
  category: string;
  path: string;
  symbol: string;
  pr_urls: string[];
  pr_count: number;
  finding_ids: number[];
  finding_count: number;
  summaries: string[];
  rule_candidates: string[];
  first_seen: string;
  last_seen: string;
}

export interface GardenerFindingsResponse {
  findings: ReviewFinding[];
  summary: ReviewFindingSummary[];
  counts: { open: number; encoded: number; wontfix: number; total: number };
}
