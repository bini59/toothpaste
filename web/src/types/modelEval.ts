import type { AgentModel } from "./config";

export type ModelEvalMode = "live" | "benchmark";
export type ModelEvalRole = "work" | "review";
export type ModelEvalDays = 14 | 30 | 90 | "all";
export type BenchmarkRunStatus = "running" | "done" | "stopped" | "failed";

export interface ModelEvalAxis {
  key: string;
  label: string;
  weight: number;
  direction: "higher" | "lower";
  metric: string;
  method: "rate" | "inverse_rate" | "min_ratio" | "max_ratio";
}

export interface LiveModelRow {
  key: string;
  label: string;
  tool: string | null;
  model: string | null;
  effort: string | null;
  ultracode: boolean | null;
  n: number;
  low_sample: boolean;
  first_pass_rate?: number | null;
  avg_rework?: number | null;
  intervention_rate?: number | null;
  ci_pass_rate?: number | null;
  findings_per_pr?: number | null;
  override_rate?: number | null;
  miss_rate?: number | null;
  findings_per_review?: number | null;
  new_tokens_mean: number | null;
  duration_s_mean: number | null;
  counts: Record<string, number>;
  radar: Record<string, number | null>;
  score: number | null;
}

interface LiveUnattributedBucket {
  count: number;
  new_tokens: number;
  duration_s: number;
}

interface LiveUnattributedSummary {
  shared: LiveUnattributedBucket;
  integration: LiveUnattributedBucket;
  unknown: LiveUnattributedBucket;
}

export interface LiveScorecardResponse {
  role: ModelEvalRole;
  days: number | "all";
  window: { start: string | null; end: string };
  low_sample_threshold: number;
  formula: string;
  axes: ModelEvalAxis[];
  models: LiveModelRow[];
  unattributed?: LiveUnattributedSummary;
}

interface BenchmarkSuiteCaseSummary {
  id: string;
  prompt: string;
  description: string;
  expected_verdict: string | null;
}

export interface BenchmarkSuite {
  id: string;
  label: string;
  description: string;
  case_count: number;
  verdict_counts: Record<string, number>;
  cases: BenchmarkSuiteCaseSummary[];
}

export interface BenchmarkCandidateCatalog {
  tools: string[];
  available: Record<string, boolean>;
  models: Record<string, AgentModel[]>;
  efforts: Record<string, string[]>;
  agy_neon_reason: string | null;
}

export interface BenchmarkSuitesResponse {
  suites: BenchmarkSuite[];
  total_cases: number;
  candidates: BenchmarkCandidateCatalog;
}

export interface BenchmarkCandidateSpec {
  key: string;
  tool: string;
  model: string;
  effort: string;
  ultracode: boolean;
}

interface BenchmarkRunCandidateSummary {
  key: string;
  tool: string;
  model: string;
  effort: string;
  ultracode: boolean;
  score: number | null;
  accuracy: number | null;
  completed_cases: number;
}

export interface BenchmarkRun {
  id: number;
  status: BenchmarkRunStatus;
  suites: string[];
  candidates: BenchmarkCandidateSpec[];
  total_tasks: number;
  completed_tasks: number;
  started_at: string;
  finished_at: string | null;
  error: string | null;
  pid: number | null;
  created_by: string | null;
  best_score?: number | null;
  candidate_summaries?: BenchmarkRunCandidateSummary[];
}

export interface BenchmarkRunsResponse {
  runs: BenchmarkRun[];
}

export interface BenchmarkCandidateSummary {
  key: string;
  tool: string;
  model: string;
  effort: string;
  ultracode: boolean;
  completed_cases: number;
  passed_cases: number;
  error_cases: number;
  score: number | null;
  accuracy: number | null;
  recall: number | null;
  fp_rate: number | null;
  format_ok_rate: number | null;
  avg_tokens: number | null;
  total_tokens: number | null;
  avg_input_tokens: number | null;
  avg_cache_read_tokens: number | null;
  avg_cache_write_tokens: number | null;
  avg_output_tokens: number | null;
  avg_duration_s: number | null;
  radar: Record<string, number>;
}

export interface BenchmarkCaseResultCell {
  passed: boolean;
  verdict: string | null;
  failures: string[];
  findings_count: number;
  output_text: string;
  format_ok: boolean;
  new_tokens: number | null;
  input_tokens: number | null;
  cache_read_tokens: number | null;
  cache_write_tokens: number | null;
  output_tokens: number | null;
  duration_s: number | null;
  error: string | null;
  created_at: string;
}

export interface BenchmarkCaseEntry {
  case_id: string;
  suite: string;
  description: string;
  expected_verdict: string | null;
  results: Record<string, BenchmarkCaseResultCell>;
}

export interface BenchmarkResultRow extends BenchmarkCaseResultCell {
  id: number;
  run_id: number;
  candidate_key: string;
  tool: string;
  model: string;
  effort: string;
  ultracode: boolean;
  case_id: string;
  suite: string;
  expected_verdict: string | null;
}

export interface BenchmarkRunDetailResponse {
  run: BenchmarkRun;
  summary: BenchmarkCandidateSummary[];
  cases: BenchmarkCaseEntry[];
  results: BenchmarkResultRow[];
}
