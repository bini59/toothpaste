export type ReleaseStatus =
  | "requested"
  | "pending"
  | "running"
  | "deploying"
  | "done"
  | "aborted"
  | "failed"
  | "cancelled"
  | "empty";

export type Mode = "staging" | "direct" | "promote" | "all" | "preview";
export type VersionBump = "patch" | "minor" | "major";
export type DeployRequest =
  | { mode: "staging" | "preview"; ticket: string }
  | { mode: "direct"; ticket: string; bump?: VersionBump }
  | { mode: "promote"; ticket: string; pr_url: string; bump?: VersionBump }
  | { mode: "all"; repo: string; bump?: VersionBump };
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
  bump?: VersionBump | null;
  state_json?: string | null;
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
  automations?: {
    id: string;
    name: string;
    rrule: string;
    enabled: boolean;
    nextRunAt?: number | string;
    lastRunAt?: number | string;
  }[];
  items?: {
    automationId: string;
    usageSummary?: { lastRunStatus?: string; knownRuns?: number; estimatedCostUsd?: number };
  }[];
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
type AntigravityUsage = {
  groups?: {
    name: string;
    limits: {
      name: string;
      used: number | null;
      remaining: number | null;
      reset_at: string | null;
    }[];
  }[];
  error?: string;
};
/** /api/agents/usage omits tools without an installed, authenticated CLI. */
export type AgentUsage = { claude?: ClaudeUsage | null; codex?: CodexUsage | null; agy?: AntigravityUsage };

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
  state: {
    to: "docker" | "host";
    done: string[];
    started: string;
    finished?: string;
    port?: number;
    admins?: string;
  } | null;
  /** Docker mode: the host command that switches back instead of the button */
  command: string | null;
  /** the Docker environment check; null in Docker mode */
  checks: { id: string; title: string; ok: boolean; detail: string; fix: string }[] | null;
  log?: string[];
}
