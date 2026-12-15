import type {
  AgentAccounts, AgentModelsState, AutomationsResponse, ConfigChange, ConfigState, DevCheck, DevConflict, DevServer,
  GardenerFindingsResponse, GardenerOverviewResponse, GardenerProposal, GardenerProposalStatus, GardenerRun,
  GardenerRunLogResponse, GardenerRunStatus, GardenerRunsResponse, HistoryRow, RepoInfo, ReviewFinding,
  ReviewFindingStatus, Routine, RoutineBuilderChat, RoutineBuilderMessagesResponse, RoutineCreatePayload,
  RoutineDetailResponse, RoutineDraft, RoutineRun, RoutineRunDetailResponse, RoutineRunStatus, RoutineRunsResponse,
  RoutinesResponse, RoutineUpdatePayload, State, SystemJobLog, SystemJobsResponse,
} from "./types";

export async function fetchState(signal?: AbortSignal): Promise<State> {
  const r = await fetch("/api/state", { signal });
  if (r.status === 401 && !signal?.aborted) location.reload(); // 로컬망 공유 session ended (TP-152): back to the login screen
  if (!r.ok) throw new Error(`state ${r.status}`);
  return r.json();
}
export async function fetchAutomations(): Promise<AutomationsResponse> {
  return (await fetch("/api/automations")).json();
}
export async function fetchSystemJobs(): Promise<SystemJobsResponse> {
  const r = await fetch("/api/system-automations");
  if (!r.ok) throw new Error(`system-automations ${r.status}`);
  return r.json();
}
export async function fetchSystemJobLog(id: string, i: number): Promise<SystemJobLog> {
  const r = await fetch(`/api/system-automations/log?id=${encodeURIComponent(id)}&i=${i}`);
  const j = await r.json().catch(() => ({}));
  if (!r.ok) throw new Error(j.error || `log ${r.status}`);
  return j;
}
export async function post(path: string, body: unknown): Promise<void> {
  const r = await fetch(path, { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(body) });
  const j = await r.json().catch(() => ({}));
  if (!r.ok) throw new Error(j.error || "실패");
}

export interface ExternalMilestoneSubtask {
  gid: string;
  key: string;
  title: string;
  url: string | null;
  status: string | null;
  assignees: string[];
}

export class OtherSubtasksConflict extends Error {
  constructor(
    message: string,
    public count: number,
    public subtasks: ExternalMilestoneSubtask[],
  ) {
    super(message);
  }
}

export async function milestoneDone(parent: string, cancel: boolean, force = false): Promise<void> {
  const r = await fetch("/api/milestone-done", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ parent, cancel, ...(force ? { force: true } : {}) }),
  });
  const j = await r.json().catch(() => ({}));
  if (r.status === 409 && j.code === "other_subtasks_in_progress" && Array.isArray(j.other_subtasks)) {
    throw new OtherSubtasksConflict(
      j.error || `다른 담당자 작업 ${j.count ?? j.other_subtasks.length}개 진행 중`,
      typeof j.count === "number" ? j.count : j.other_subtasks.length,
      j.other_subtasks as ExternalMilestoneSubtask[],
    );
  }
  if (!r.ok) throw new Error(j.error || "실패");
}

/** /api/dev/start answered 409: the port is in use (processes listening there, a free port to offer instead) */
export class PortConflict extends Error {
  constructor(message: string, public info: DevConflict) {
    super(message);
  }
}
export async function devCheck(gid: string): Promise<DevCheck> {
  const r = await fetch("/api/dev/check", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ gid }) });
  const j = await r.json().catch(() => ({}));
  if (!r.ok) throw new Error(j.error || "실패");
  return j as DevCheck;
}
export async function devStart(gid: string, port: number, kill: boolean): Promise<DevServer> {
  const r = await fetch("/api/dev/start", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ gid, port, kill }) });
  const j = await r.json().catch(() => ({}));
  if (r.status === 409 && j.conflict) throw new PortConflict(j.error, j.conflict);
  if (!r.ok) throw new Error(j.error || "실패");
  return j.server as DevServer;
}

export class ConfigError extends Error {
  constructor(message: string, public errors: string[]) {
    super(message);
  }
}
export async function fetchConfig(signal?: AbortSignal): Promise<ConfigState> {
  const r = await fetch("/api/config", { signal });
  if (!r.ok) throw new Error(`config ${r.status}`);
  return r.json();
}
export async function fetchAgentAccounts(refresh = false, signal?: AbortSignal): Promise<AgentAccounts> {
  return getJson<AgentAccounts>(`/api/agents/accounts${refresh ? "?refresh=1" : ""}`, signal);
}
export async function fetchAgentModels(refresh = false, signal?: AbortSignal): Promise<AgentModelsState> {
  return getJson<AgentModelsState>(`/api/config/agent-models${refresh ? "?refresh=1" : ""}`, signal);
}
export async function fetchRepoInfo(repo: string, signal?: AbortSignal): Promise<RepoInfo> {
  return getJson<RepoInfo>(`/api/config/repo-info?repo=${encodeURIComponent(repo)}`, signal);
}
export async function fetchConfigHistory(scopes: string[], limit = 500, signal?: AbortSignal): Promise<{ rows: HistoryRow[] }> {
  const params = new URLSearchParams();
  for (const s of scopes) params.append("scope", s);
  params.set("limit", String(limit));
  return getJson<{ rows: HistoryRow[] }>(`/api/config/history?${params.toString()}`, signal);
}
/** POST to the settings API; invalid values throw ConfigError with one line per problem. */
export async function postConfig<T = { changes: ConfigChange[] }>(path: string, body: unknown): Promise<T> {
  const r = await fetch(path, { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(body) });
  const j = await r.json().catch(() => ({}));
  if (!r.ok) throw new ConfigError(j.error || "실패", j.errors || [j.error || "실패"]);
  return j as T;
}


/** GET a JSON endpoint; the server's {error} becomes the thrown message */
export async function getJson<T>(path: string, signal?: AbortSignal): Promise<T> {
  const r = await fetch(path, { signal });
  const j = await r.json().catch(() => ({}));
  if (!r.ok) throw new Error(j.error || `${path} ${r.status}`);
  return j as T;
}
/** POST that returns the response body (post() only reports failure) */
export async function postJson<T>(path: string, body: unknown): Promise<T> {
  const r = await fetch(path, { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(body) });
  const j = await r.json().catch(() => ({}));
  if (!r.ok) throw new Error(j.error || "실패");
  return j as T;
}

// ---------------------------------------------------------------- 사용자 정의 자동화(루틴) (/api/routines*)
export function fetchRoutines(params?: { enabled?: boolean; project_id?: string }, signal?: AbortSignal): Promise<RoutinesResponse> {
  const q = new URLSearchParams();
  if (params?.enabled !== undefined) q.set("enabled", String(params.enabled));
  if (params?.project_id) q.set("project_id", params.project_id);
  const qs = q.toString();
  return getJson<RoutinesResponse>(`/api/routines${qs ? `?${qs}` : ""}`, signal);
}

export function fetchRoutineDetail(id: string, limit = 20, signal?: AbortSignal): Promise<RoutineDetailResponse> {
  const q = new URLSearchParams({ id, limit: String(limit) });
  return getJson<RoutineDetailResponse>(`/api/routines/detail?${q.toString()}`, signal);
}

export function fetchRoutineRuns(
  params?: { routine_id?: string; status?: RoutineRunStatus | ""; limit?: number; offset?: number },
  signal?: AbortSignal,
): Promise<RoutineRunsResponse> {
  const q = new URLSearchParams();
  if (params?.routine_id) q.set("routine_id", params.routine_id);
  if (params?.status) q.set("status", params.status);
  if (params?.limit !== undefined) q.set("limit", String(params.limit));
  if (params?.offset !== undefined) q.set("offset", String(params.offset));
  const qs = q.toString();
  return getJson<RoutineRunsResponse>(`/api/routines/runs${qs ? `?${qs}` : ""}`, signal);
}

export function fetchRoutineRunDetail(id: number, tailBytes?: number, signal?: AbortSignal): Promise<RoutineRunDetailResponse> {
  const q = new URLSearchParams({ id: String(id) });
  if (tailBytes !== undefined) q.set("tail_bytes", String(tailBytes));
  return getJson<RoutineRunDetailResponse>(`/api/routines/run-detail?${q.toString()}`, signal);
}

export function createRoutine(body: RoutineCreatePayload): Promise<{ ok: true; routine: Routine; run?: RoutineRun }> {
  return postJson("/api/routines", body);
}

export function updateRoutine(body: RoutineUpdatePayload): Promise<{ ok: true; routine: Routine }> {
  return postJson("/api/routines/update", body);
}

export function toggleRoutine(id: string, enabled?: boolean): Promise<{ ok: true; routine: Routine }> {
  return postJson("/api/routines/toggle", enabled === undefined ? { id } : { id, enabled });
}

export function deleteRoutine(id: string): Promise<{ ok: true; id: string }> {
  return postJson("/api/routines/delete", { id });
}

export function runRoutineNow(id: string): Promise<{ ok: true; run: RoutineRun; routine: Routine }> {
  return postJson("/api/routines/run", { id });
}

export function stopRoutineRun(id: number): Promise<{ ok: true; run: RoutineRun }> {
  return postJson("/api/routines/run-stop", { id });
}

export function createRoutineBuilder(routineId?: string | null): Promise<{ ok: true; id: string; chat: RoutineBuilderChat; draft: RoutineDraft | null }> {
  return postJson("/api/routines/builder/create", routineId ? { routine_id: routineId } : {});
}

export function fetchRoutineBuilderMessages(id: string, signal?: AbortSignal): Promise<RoutineBuilderMessagesResponse> {
  return getJson<RoutineBuilderMessagesResponse>(`/api/routines/builder/messages?id=${encodeURIComponent(id)}`, signal);
}

export function sendRoutineBuilderMessage(id: string, text: string): Promise<{ ok: true; turn: number; chat_id: string }> {
  return postJson("/api/routines/builder/send", { id, text });
}

export function stopRoutineBuilder(id: string): Promise<{ ok: true; chat: RoutineBuilderChat }> {
  return postJson("/api/routines/builder/stop", { id });
}

export function applyRoutineBuilder(
  id: string,
  overrides?: Partial<RoutineDraft>,
  runNow = false,
): Promise<{ ok: true; routine: Routine; run: RoutineRun | null }> {
  return postJson("/api/routines/builder/apply", { id, ...(overrides ? { overrides } : {}), run_now: runNow });
}

// ---------------------------------------------------------------- 코드베이스 정원사 (/api/gardener*)
export function fetchGardenerOverview(
  params?: { repo?: string; status?: GardenerProposalStatus | "all"; limit?: number },
  signal?: AbortSignal,
): Promise<GardenerOverviewResponse> {
  const q = new URLSearchParams();
  if (params?.repo) q.set("repo", params.repo);
  if (params?.status) q.set("status", params.status);
  if (params?.limit !== undefined) q.set("limit", String(params.limit));
  const qs = q.toString();
  return getJson<GardenerOverviewResponse>(`/api/gardener${qs ? `?${qs}` : ""}`, signal);
}

export function fetchGardenerRuns(
  params?: { repo?: string; status?: GardenerRunStatus | ""; limit?: number; offset?: number },
  signal?: AbortSignal,
): Promise<GardenerRunsResponse> {
  const q = new URLSearchParams();
  if (params?.repo) q.set("repo", params.repo);
  if (params?.status) q.set("status", params.status);
  if (params?.limit !== undefined) q.set("limit", String(params.limit));
  if (params?.offset !== undefined) q.set("offset", String(params.offset));
  const qs = q.toString();
  return getJson<GardenerRunsResponse>(`/api/gardener/runs${qs ? `?${qs}` : ""}`, signal);
}

export function fetchGardenerRunLog(id: number, tailBytes?: number, signal?: AbortSignal): Promise<GardenerRunLogResponse> {
  const q = new URLSearchParams({ id: String(id) });
  if (tailBytes !== undefined) q.set("tail_bytes", String(tailBytes));
  return getJson<GardenerRunLogResponse>(`/api/gardener/run-log?${q.toString()}`, signal);
}

export function fetchGardenerFindings(
  params?: { repo?: string; status?: ReviewFindingStatus | "all"; category?: string; limit?: number },
  signal?: AbortSignal,
): Promise<GardenerFindingsResponse> {
  const q = new URLSearchParams();
  if (params?.repo) q.set("repo", params.repo);
  if (params?.status) q.set("status", params.status);
  if (params?.category) q.set("category", params.category);
  if (params?.limit !== undefined) q.set("limit", String(params.limit));
  const qs = q.toString();
  return getJson<GardenerFindingsResponse>(`/api/gardener/findings${qs ? `?${qs}` : ""}`, signal);
}

export function triggerGardenerRun(repo: string, force = false): Promise<{ ok: true; run: GardenerRun }> {
  return postJson("/api/gardener/run", { repo, force });
}

export function approveGardenerProposal(
  id: number,
): Promise<{ ok: true; proposal: GardenerProposal; ticket: { key: string; gid: string; url: string; source: string } }> {
  return postJson("/api/gardener/proposals/approve", { id });
}

export function dismissGardenerProposal(
  id: number,
  reason?: string,
  options?: { markFindingsWontfix?: boolean },
): Promise<{ ok: true; proposal: GardenerProposal; wontfix_finding_ids: number[] }> {
  return postJson("/api/gardener/proposals/dismiss", {
    id,
    reason: reason ?? "",
    ...(options?.markFindingsWontfix ? { mark_findings_wontfix: true } : {}),
  });
}

export function updateGardenerFindings(
  ids: number[],
  status: ReviewFindingStatus,
  encodedBy?: string | null,
): Promise<{ ok: true; findings: ReviewFinding[] }> {
  return postJson("/api/gardener/findings/update", {
    ids,
    status,
    ...(encodedBy !== undefined ? { encoded_by: encodedBy } : {}),
  });
}

export function triggerGardenerProseAudit(
  repo: string,
  force = false,
): Promise<{ ok: true; repo: string; project_id: string; ticket: { key: string; gid: string; url: string; source: string } }> {
  return postJson("/api/gardener/prose-audit", { repo, ...(force ? { force: true } : {}) });
}
