import type { CheckStatus, Stage } from "./pipeline";
import type { NotificationPriority, NotificationsGlobalConf, ProjectSource } from "./projects";

type ConfigCheckStatus = "running" | "pass" | "fail" | "error";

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
  prod: {
    branch: string;
    pipeline?: string;
    workflow?: string;
    release?: boolean;
    ecs?: { cluster: string; service: string };
    smoke?: string[];
  };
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
export type AgentMode = "single" | "pool";
export interface AgentPoolItem {
  tool: string;
  model?: string | null;
  effort?: string | null;
  ultracode?: boolean | null;
}
export interface AgentConf {
  tool?: string | null;
  model?: string | null;
  effort?: string | null;
  ultracode?: boolean | null;
  mode?: AgentMode | null;
  pool?: AgentPoolItem[] | null;
}
interface AgentPreviewPoolItem {
  tool: string;
  model: string | null;
  effort: string | null;
  ultracode: boolean;
  effort_source: "pool" | "model" | "cli";
  label: string;
}
export type AgentPreviewField = "tool" | "model" | "effort" | "ultracode";
export type AgentPreviewSource = "repo" | "role" | "global" | "cli" | "model";
interface AgentPreviewResolution {
  values: Record<AgentPreviewField, string | boolean | null>;
  sources: Record<AgentPreviewField, AgentPreviewSource>;
  mode?: "pool";
  pool?: AgentPreviewPoolItem[];
}
export type AgentPreviewResponse = Partial<Record<"work" | "review" | "check" | "chat", AgentPreviewResolution>>;
export interface AgentFallbackConf {
  enabled: boolean;
  order: string[];
  utilization_threshold: number | string | null;
  cooldown_minutes: number | string | null;
}
export interface AgentFallbackCooldown {
  provider: string;
  until: string;
  reason: string;
  updated_at: string;
}
export interface AgentFallbackStatus {
  enabled: boolean;
  order: string[];
  utilization_threshold: number;
  cooldown_minutes: number;
  cooldowns: Record<string, AgentFallbackCooldown>;
}
export type GardenInterval = "daily" | "weekly" | "biweekly" | "monthly";
export type GardenScope = "findings" | "checks" | "reverts";
export type GardenMode = "propose" | "auto_ticket";
export interface GardenGlobalConf {
  enabled: boolean;
}
interface StallConf {
  enabled: boolean;
  idle_min: number | string | null;
  tool_min: number | string | null;
  repeat_count: number | string | null;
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
  connected: boolean;
  name?: string;
  email?: string;
  env?: boolean;
  error?: string;
  workspaces?: { gid: string; name: string }[];
  workspace?: string; // TP-148: workspaces of the PAT, the chosen gid
};
export type GlobalConf = Record<string, unknown> & {
  max_active_runs: number;
  agent: string;
  /** per-role agent cards (TP-168); a missing role follows `agent` */
  agents: Partial<Record<"work" | "review" | "check" | "chat", AgentConf>>;
  agent_fallback?: AgentFallbackConf;
  agent_instructions: string;
  worktree_root: string;
  clone_root: string;
  branch_prefix: string;
  agent_max_min: number;
  agent_max_tool_calls: number;
  agent_max_tokens: number;
  stall?: StallConf;
  agent_asana_write: boolean;
  asana_tag: string;
  owner_name: string;
  theme: string;
  review: { max_rework_rounds: number; max_parallel: number; [k: string]: unknown };
  check: { timeout_min: number; max_parallel: number; [k: string]: unknown };
  release: {
    weekdays: number[];
    at: string;
    window_min: number;
    timezone: string;
    staging_branch: string;
    main_branch: string;
    [k: string]: unknown;
  };
  deploy: { deploy_timeout_min: number; [k: string]: unknown };
  update: { auto: boolean; check_min: number };
  garden: GardenGlobalConf;
  notifications?: NotificationsGlobalConf;
  github_issues: Record<string, string>;
  hidden_projects: Record<string, string>;
};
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
export type AgentAccount = {
  installed: boolean;
  version: string | null;
  logged_in: boolean;
  account: string[];
  method: AgentLoginMethod | null;
  saved: AgentLoginMethod | null;
  models?: AgentModel[];
  neon_reason?: string | null;
};
export type AgentAccounts = { docker: boolean; admin: boolean; tools: Record<string, AgentAccount> };
/** /api/agents/codex/login (TP-179): codex login --device-auth; code = the one-time code shown to the owner */
export type CodexLogin = {
  state: "idle" | "pending" | "done" | "failed" | "expired";
  url?: string;
  code?: string;
  expires_in?: number;
  error?: string;
};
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
  workflows: string[];
}
export interface ConfigState {
  config: { global: GlobalConf; repo: Record<string, RepoConf>; project: Record<string, ProjectConf> };
  read_only: string[];
  modes: string[];
  merges: string[];
  versions: string[];
  agents: string[];
  agent_fallback?: AgentFallbackStatus;
  agent_efforts: Record<string, string[]>;
  notification_priorities?: NotificationPriority[];
  check_runs: Record<string, TrialRun>;
  /** Asana projects known from the settings and synced tickets: gid -> name */
  projects: Record<string, string>;
  imported_at: string | null;
  backups: { dir: string; count: number };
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
/** POST /api/onboard/create-repo request payload */
export interface CreateRepoRequest {
  name: string;
  owner?: string | null;
  description?: string | null;
  private?: boolean;
  init_readme?: boolean;
}
/** POST /api/onboard/create-repo response payload */
export interface CreateRepoResult {
  github: string;
  path: string;
  clone: CloneJob;
}
/** New GitHub repo intent inside a project-draft block */
export interface ProjectDraftCreateRepo {
  owner?: string | null;
  name: string;
  description?: string | null;
  private?: boolean;
  init_readme?: boolean;
  role?: string | null;
  default?: boolean;
}
/** Existing repo entry or nested create_repo entry inside a project-draft block */
export interface ProjectDraftRepo {
  repo?: string;
  name?: string;
  github?: string;
  description?: string | null;
  path?: string;
  role?: string | null;
  default?: boolean;
  create_repo?: ProjectDraftCreateRepo | null;
}
/** Project creation draft injected from the global chat (#chat) `project-draft` block */
export interface ProjectDraft {
  name?: string;
  id?: string;
  description?: string | null;
  source?: ProjectSource | null;
  asana_gid?: string | null;
  notion?: Partial<NotionFilters> | null;
  repos?: ProjectDraftRepo[];
  create_repo?: ProjectDraftCreateRepo | null;
}
