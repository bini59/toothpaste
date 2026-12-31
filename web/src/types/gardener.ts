import type { GardenGlobalConf, RepoGardenConf } from "./config";
import type { Stage } from "./pipeline";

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
  proposal_id: number | null;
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
