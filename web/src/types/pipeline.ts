import type { Mode, Release, Rule } from "./ops";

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
export type RunToolStatus = "running" | "completed" | "failed";
export interface RunTool {
  id: string;
  name: string;
  status: RunToolStatus;
  summary: string;
  started_at?: number | null;
  finished_at?: number | null;
}
export interface RunActivitySummary {
  running: boolean;
  agent: string;
  model?: string | null;
  started_at: number | null;
  last_event_at: number | null;
  tool_count: number;
  current_tool: RunTool | null;
  recent_tools: RunTool[];
}
export type RunsActivityMap = Record<string, RunActivitySummary>;
type RunStallKind = "idle" | "long_tool" | "repeat_cmd" | "repeat_error";
export interface RunStall {
  kind: RunStallKind;
  reason: string;
  detail: string;
  detected_at: string;
  terminal?: string | null;
}
type WorkspaceStatus = "todo" | "in-progress" | "in-review" | "completed";
type BlockReason = "blocked" | "paused" | "violation" | "agent_exit" | "agent_timeout" | "agent_limit" | "rework_cap" | "check_fail";
type PRState = "OPEN" | "MERGED" | "CLOSED";
type PRMergeable = "MERGEABLE" | "CONFLICTING";
export type CheckStatus = "running" | "pass" | "fail" | "flaky" | "timeout" | "error" | "ci_pending";
export type ReviewVerdict = "approve" | "changes" | "blocked";
type StagingDiffVerdict = "ready" | "building" | "broken" | "none" | "error";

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
  stall?: RunStall | null;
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
  ticket_gid?: string | null;
  tick_id?: string | null;
  run_id?: number | null;
  data_json?: string | null;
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
    repo_versions?: Record<string, string>;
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
