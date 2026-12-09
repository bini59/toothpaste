import type { AgentConf } from "./config";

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
