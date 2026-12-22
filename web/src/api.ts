import {
  getActiveClientConfig,
  normalizeProfileUrl,
  type ApiClientConfig,
  type ServerMeta,
} from "./app/profiles";
import type {
  AgentAccounts, AgentFallbackStatus, AgentModelsState, AutomationsResponse,
  BenchmarkRun, BenchmarkRunDetailResponse, BenchmarkRunsResponse, BenchmarkSuitesResponse, ConfigChange,
  ConfigState, DevCheck, DevConflict, DevServer, GardenerFindingsResponse, GardenerOverviewResponse,
  GardenerProposal, GardenerProposalStatus, GardenerRun, GardenerRunLogResponse, GardenerRunStatus,
  GardenerRunsResponse, HistoryRow, LanMe, LiveScorecardResponse, ModelEvalDays, ModelEvalRole, RepoInfo,
  ReviewFinding, ReviewFindingStatus, Routine, RoutineBuilderChat, RoutineBuilderMessagesResponse,
  RoutineCreatePayload, RoutineDetailResponse, RoutineDraft, RoutineRun, RoutineRunDetailResponse,
  RoutineRunStatus, RoutineRunsResponse, RoutinesResponse, RoutineUpdatePayload, State, SystemJobLog,
  SystemJobsResponse,
} from "./types";

let remoteUnauthorizedHandler: (() => void) | null = null;

/** Register a callback invoked when a remote profile receives HTTP 401 so Gate returns to login cleanly. */
export function setRemoteUnauthorizedHandler(handler: (() => void) | null): void {
  remoteUnauthorizedHandler = handler;
}

/** Notify the registered remote unauthorized handler (shared by apiFetch and fetch-SSE). */
export function notifyRemoteUnauthorized(): void {
  remoteUnauthorizedHandler?.();
}

/** Resolve an API path against the active or explicit client config. */
export function resolveApiUrl(path: string, client: ApiClientConfig = getActiveClientConfig()): string {
  if (/^https?:\/\//i.test(path)) return path;
  const cleanPath = path.startsWith("/") ? path : `/${path}`;
  const base = client.baseUrl.replace(/\/+$/, "");
  return base ? `${base}${cleanPath}` : cleanPath;
}

/** Build RequestInit with CORS credentials and Bearer auth appropriate for local vs remote profiles. */
function buildApiFetchInit(
  init: RequestInit = {},
  client: ApiClientConfig = getActiveClientConfig(),
): RequestInit {
  const isRemote = Boolean(client.baseUrl);
  const headers = new Headers(init.headers ?? {});
  if (client.token && !headers.has("Authorization")) {
    headers.set("Authorization", `Bearer ${client.token}`);
  }
  return {
    ...init,
    headers,
    credentials: init.credentials ?? (isRemote ? "omit" : "same-origin"),
  };
}

/** Perform fetch against the active or explicit backend profile. */
export async function apiFetch(
  path: string,
  init: RequestInit = {},
  client: ApiClientConfig = getActiveClientConfig(),
  fetchImpl: typeof fetch = fetch,
  options: { notifyUnauthorized?: boolean } = {},
): Promise<Response> {
  const url = resolveApiUrl(path, client);
  const reqInit = buildApiFetchInit(init, client);
  const res = await fetchImpl(url, reqInit);
  const cleanPath = path.split("?", 1)[0] ?? "";
  if (
    options.notifyUnauthorized !== false &&
    res.status === 401 &&
    client.baseUrl &&
    client.token &&
    !cleanPath.startsWith("/api/lan/")
  ) {
    remoteUnauthorizedHandler?.();
  }
  return res;
}

export interface ApiClient {
  resolveUrl: (path: string) => string;
  fetch: (path: string, init?: RequestInit) => Promise<Response>;
  getJson: <T>(path: string, signal?: AbortSignal) => Promise<T>;
  postJson: <T>(path: string, body: unknown, signal?: AbortSignal) => Promise<T>;
}

/** Create a bound API client for a specific server profile (e.g. probing or logging into a remote URL). */
export function createApiClient(
  client: ApiClientConfig,
  fetchImpl: typeof fetch = fetch,
  options: { notifyUnauthorized?: boolean } = {},
): ApiClient {
  return {
    resolveUrl: (path) => resolveApiUrl(path, client),
    fetch: (path, init) => apiFetch(path, init, client, fetchImpl, options),
    async getJson<T>(path: string, signal?: AbortSignal): Promise<T> {
      const r = await apiFetch(path, { signal }, client, fetchImpl, options);
      const j = await r.json().catch(() => ({}));
      if (!r.ok) throw new Error((j as { error?: string }).error || `${path} ${r.status}`);
      return j as T;
    },
    async postJson<T>(path: string, body: unknown, signal?: AbortSignal): Promise<T> {
      const r = await apiFetch(
        path,
        { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(body), signal },
        client,
        fetchImpl,
        options,
      );
      const j = await r.json().catch(() => ({}));
      if (!r.ok) throw new Error((j as { error?: string }).error || "실패");
      return j as T;
    },
  };
}

export type ServerMetaProbeResult =
  | { status: "ok"; meta: ServerMeta }
  | { status: "legacy" };

/** Probe GET /api/meta on a base URL; returns "legacy" on 404 for pre-TOOTHPASTE-356 servers. */
export async function fetchServerMeta(
  baseUrl: string,
  signal?: AbortSignal,
  fetchImpl: typeof fetch = fetch,
): Promise<ServerMetaProbeResult> {
  const cleanBase = baseUrl ? normalizeProfileUrl(baseUrl) : "";
  const client: ApiClientConfig = { baseUrl: cleanBase, token: "" };
  const r = await apiFetch("/api/meta", { signal }, client, fetchImpl);
  if (r.status === 404) {
    return { status: "legacy" };
  }
  const j = await r.json().catch(() => ({}));
  if (!r.ok) {
    throw new Error((j as { error?: string }).error || `서버 메타를 불러오지 못했어요 (HTTP ${r.status})`);
  }
  return { status: "ok", meta: j as ServerMeta };
}

type LanMeProbeOutcome =
  | { kind: "authenticated"; me: LanMe }
  | { kind: "unauthenticated" }
  | { kind: "unknown"; status: number };

function isLanMePayload(value: unknown): value is LanMe {
  return (
    value !== null &&
    typeof value === "object" &&
    !Array.isArray(value) &&
    ("local" in value || "login" in value)
  );
}

/** Classify a /api/lan/me Response so Gate and ProfileModal agree on expired remote sessions. */
export async function classifyLanMeResponse(res: Response): Promise<LanMeProbeOutcome> {
  if (res.status === 401) {
    return { kind: "unauthenticated" };
  }
  if (res.ok) {
    const raw: unknown = await res.json().catch(() => null);
    if (isLanMePayload(raw)) {
      if (raw.local || raw.login) {
        return { kind: "authenticated", me: raw };
      }
      return { kind: "unauthenticated" };
    }
  }
  return { kind: "unknown", status: res.status };
}

/** Trigger a file download that works both on same-origin cookies and remote Bearer profiles. */
export async function downloadApiFile(path: string, filename: string, client: ApiClientConfig = getActiveClientConfig()): Promise<void> {
  if (!client.baseUrl) {
    location.href = path;
    return;
  }
  const r = await apiFetch(path, {}, client);
  if (!r.ok) {
    const j = await r.json().catch(() => ({}));
    throw new Error((j as { error?: string }).error || `다운로드에 실패했어요 (HTTP ${r.status})`);
  }
  const blob = await r.blob();
  const objectUrl = URL.createObjectURL(blob);
  try {
    const a = document.createElement("a");
    a.href = objectUrl;
    a.download = filename;
    document.body.appendChild(a);
    a.click();
    a.remove();
  } finally {
    setTimeout(() => URL.revokeObjectURL(objectUrl), 1000);
  }
}

export async function fetchState(signal?: AbortSignal): Promise<State> {
  const client = getActiveClientConfig();
  const r = await apiFetch("/api/state", { signal }, client);
  if (r.status === 401 && !signal?.aborted) {
    if (!client.baseUrl) {
      location.reload(); // 로컬망 공유 session ended (TP-152): back to the login screen
    } else {
      remoteUnauthorizedHandler?.();
    }
  }
  if (!r.ok) throw new Error(`state ${r.status}`);
  return r.json();
}
export async function fetchAutomations(): Promise<AutomationsResponse> {
  return getJson<AutomationsResponse>("/api/automations");
}
export async function fetchSystemJobs(): Promise<SystemJobsResponse> {
  const r = await apiFetch("/api/system-automations");
  if (!r.ok) throw new Error(`system-automations ${r.status}`);
  return r.json();
}
export async function fetchSystemJobLog(id: string, i: number): Promise<SystemJobLog> {
  const r = await apiFetch(`/api/system-automations/log?id=${encodeURIComponent(id)}&i=${i}`);
  const j = await r.json().catch(() => ({}));
  if (!r.ok) throw new Error(j.error || `log ${r.status}`);
  return j;
}
export async function post(path: string, body: unknown): Promise<void> {
  const r = await apiFetch(path, { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(body) });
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
  const r = await apiFetch("/api/milestone-done", {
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
  const r = await apiFetch("/api/dev/check", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ gid }) });
  const j = await r.json().catch(() => ({}));
  if (!r.ok) throw new Error(j.error || "실패");
  return j as DevCheck;
}
export async function devStart(gid: string, port: number, kill: boolean): Promise<DevServer> {
  const r = await apiFetch("/api/dev/start", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ gid, port, kill }) });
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
  const r = await apiFetch("/api/config", { signal });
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
  const r = await apiFetch(path, { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(body) });
  const j = await r.json().catch(() => ({}));
  if (!r.ok) throw new ConfigError(j.error || "실패", j.errors || [j.error || "실패"]);
  return j as T;
}


/** GET a JSON endpoint; the server's {error} becomes the thrown message */
export async function getJson<T>(path: string, signal?: AbortSignal): Promise<T> {
  const r = await apiFetch(path, { signal });
  const j = await r.json().catch(() => ({}));
  if (!r.ok) throw new Error(j.error || `${path} ${r.status}`);
  return j as T;
}
/** POST that returns the response body (post() only reports failure) */
export async function postJson<T>(path: string, body: unknown): Promise<T> {
  const r = await apiFetch(path, { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(body) });
  const j = await r.json().catch(() => ({}));
  if (!r.ok) throw new Error(j.error || "실패");
  return j as T;
}
/** PUT that returns the response body */
export async function putJson<T>(path: string, body: unknown): Promise<T> {
  const r = await apiFetch(path, { method: "PUT", headers: { "Content-Type": "application/json" }, body: JSON.stringify(body) });
  const j = await r.json().catch(() => ({}));
  if (!r.ok) throw new Error(j.error || "실패");
  return j as T;
}
/** DELETE that returns the response body */
export async function deleteJson<T>(path: string): Promise<T> {
  const r = await apiFetch(path, { method: "DELETE" });
  const j = await r.json().catch(() => ({}));
  if (!r.ok) throw new Error(j.error || "실패");
  return j as T;
}

export async function clearAgentFallbackCooldown(
  provider?: string,
): Promise<{ ok: true; cleared: string[]; agent_fallback: AgentFallbackStatus }> {
  return postJson("/api/agent-fallback/clear", provider ? { provider } : {});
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

export function fetchModelEvalLive(
  role: ModelEvalRole,
  days: ModelEvalDays,
  signal?: AbortSignal,
): Promise<LiveScorecardResponse> {
  const qs = new URLSearchParams({ role, days: String(days) });
  return getJson(`/api/model-eval/live?${qs}`, signal);
}

export function fetchModelEvalSuites(
  refresh = false,
  signal?: AbortSignal,
): Promise<BenchmarkSuitesResponse> {
  const path = refresh ? "/api/model-eval/suites?refresh=1" : "/api/model-eval/suites";
  return getJson(path, signal);
}

export function fetchModelEvalRuns(
  limit = 30,
  signal?: AbortSignal,
): Promise<BenchmarkRunsResponse> {
  return getJson(`/api/model-eval/runs?limit=${limit}`, signal);
}

export function fetchModelEvalRun(
  id: number,
  signal?: AbortSignal,
): Promise<BenchmarkRunDetailResponse> {
  return getJson(`/api/model-eval/run?id=${id}`, signal);
}

export function startModelEvalRun(
  suites: string[],
  candidates: Array<{ tool: string; model?: string; effort?: string; ultracode?: boolean }>,
): Promise<{ ok: true; run: BenchmarkRun }> {
  return postJson("/api/model-eval/run", { suites, candidates });
}

export function stopModelEvalRun(id: number): Promise<{ ok: true; run: BenchmarkRun }> {
  return postJson("/api/model-eval/stop", { id });
}
