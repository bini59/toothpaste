import { QueryClient } from "@tanstack/react-query";

const REQUEST_TIMEOUT_MS = 30_000;
const TIMEOUT_ERROR = new DOMException("요청 시간이 초과됐어요", "TimeoutError");

/** Shared QueryClient factory so the browser app and SSR/unit checks use identical defaults.
 * @testonly */
export function createQueryClient() {
  return new QueryClient({
    defaultOptions: {
      queries: {
        retry: false,
        refetchOnWindowFocus: false,
        staleTime: 0,
        gcTime: 5 * 60_000,
      },
    },
  });
}

export interface ProfileQueryRegistry {
  get: (profileId: string) => QueryClient;
  reset: (profileId: string) => void;
  remove: (profileId: string) => void;
  clearAll: () => void;
}

/** Manage isolated React Query caches per backend profile ID.
 * @testonly */
export function createProfileQueryRegistry(factory: () => QueryClient = createQueryClient): ProfileQueryRegistry {
  const clients = new Map<string, QueryClient>();
  return {
    get(profileId) {
      let client = clients.get(profileId);
      if (!client) {
        client = factory();
        clients.set(profileId, client);
      }
      return client;
    },
    reset(profileId) {
      const client = clients.get(profileId);
      if (!client) return;
      void client.cancelQueries();
      client.clear();
    },
    remove(profileId) {
      const client = clients.get(profileId);
      if (!client) return;
      void client.cancelQueries();
      client.clear();
      clients.delete(profileId);
    },
    clearAll() {
      for (const client of clients.values()) {
        void client.cancelQueries();
        client.clear();
      }
      clients.clear();
    },
  };
}

export const profileQueryRegistry = createProfileQueryRegistry();

/** Central query key factory so caching and invalidation stay consistent across views. */
export const queryKeys = {
  state: () => ["state"] as const,
  projects: () => ["projects"] as const,
  inbox: () => ["inbox"] as const,
  automationsAll: () => ["automations"] as const,
  routines: (params?: { enabled?: boolean; project_id?: string }) =>
    params && (params.enabled !== undefined || params.project_id)
      ? (["automations", "routines", { enabled: params.enabled ?? null, project_id: params.project_id || null }] as const)
      : (["automations", "routines"] as const),
  routineDetail: (id: string, limit?: number) =>
    limit === undefined ? (["automations", "routine", id] as const) : (["automations", "routine", id, limit] as const),
  routineRuns: (params?: { routine_id?: string; status?: string; limit?: number; offset?: number }) =>
    ["automations", "runs", {
      routine_id: params?.routine_id || null,
      status: params?.status || null,
      limit: params?.limit ?? null,
      offset: params?.offset ?? null,
    }] as const,
  routineRunDetail: (id: number) => ["automations", "run", id] as const,
  routineBuilderMessages: (id: string) => ["automations", "builder", id] as const,
  gardenerAll: () => ["gardener"] as const,
  gardenerOverview: (params?: { repo?: string; status?: string; limit?: number }) =>
    params && (params.repo || params.status || params.limit !== undefined)
      ? (["gardener", "overview", { repo: params.repo || null, status: params.status || null, limit: params.limit ?? null }] as const)
      : (["gardener", "overview"] as const),
  gardenerRuns: (params?: { repo?: string; status?: string; limit?: number; offset?: number }) =>
    ["gardener", "runs", {
      repo: params?.repo || null,
      status: params?.status || null,
      limit: params?.limit ?? null,
      offset: params?.offset ?? null,
    }] as const,
  gardenerRunLog: (id: number) => ["gardener", "run-log", id] as const,
  gardenerFindings: (params?: { repo?: string; status?: string; category?: string; limit?: number }) =>
    ["gardener", "findings", {
      repo: params?.repo || null,
      status: params?.status || null,
      category: params?.category || null,
      limit: params?.limit ?? null,
    }] as const,
  monitoringAll: () => ["monitoring"] as const,
  monitoring: (path: string) => ["monitoring", path] as const,
  modelEvalAll: () => ["model-eval"] as const,
  modelEvalLive: (role: string, days: string | number) => ["model-eval", "live", role, String(days)] as const,
  modelEvalSuites: () => ["model-eval", "suites"] as const,
  modelEvalRuns: (limit = 30) => ["model-eval", "runs", limit] as const,
  modelEvalRun: (id: number | null) => ["model-eval", "run", id] as const,
  ticketHistoryAll: () => ["tickets", "history"] as const,
  ticketHistory: (projectId: string, gid: string) => ["tickets", "history", projectId, gid] as const,
  config: () => ["config", "current"] as const,
  configHistoryAll: () => ["config", "history"] as const,
  configHistory: (scopes?: string[], limit?: number) =>
    ["config", "history", scopes?.length ? [...scopes].sort() : "all", limit ?? null] as const,
  repoInfoAll: () => ["config", "repo-info"] as const,
  repoInfo: (repo: string) => ["config", "repo-info", repo] as const,
  agentAccounts: () => ["agents", "accounts"] as const,
  agentModels: () => ["agents", "models"] as const,
  agentUsage: () => ["agents", "usage"] as const,
  lanStatus: () => ["lan", "status"] as const,
  update: () => ["update"] as const,
} as const;

/** Run a queryFn with a 30s timeout while forwarding React Query's AbortSignal. */
export async function withTimeout<T>(fn: (signal: AbortSignal) => Promise<T>, parentSignal?: AbortSignal, ms = REQUEST_TIMEOUT_MS): Promise<T> {
  const controller = new AbortController();
  const onParentAbort = () => controller.abort(parentSignal?.reason);
  if (parentSignal) {
    if (parentSignal.aborted) controller.abort(parentSignal.reason);
    else parentSignal.addEventListener("abort", onParentAbort, { once: true });
  }
  const timer = setTimeout(() => controller.abort(TIMEOUT_ERROR), ms);
  try {
    return await fn(controller.signal);
  } catch (e) {
    if (controller.signal.aborted && controller.signal.reason === TIMEOUT_ERROR) {
      throw new Error(TIMEOUT_ERROR.message);
    }
    throw e;
  } finally {
    clearTimeout(timer);
    parentSignal?.removeEventListener("abort", onParentAbort);
  }
}

export function queryErrorMessage(error: unknown): string {
  if (!error) return "";
  return error instanceof Error ? error.message : String(error);
}

/** Invalidate config + history queries and optionally related repo/projects/state caches. */
export function invalidateConfigQueries(
  qc: QueryClient,
  opts: { projects?: boolean; state?: boolean; repo?: string; allRepos?: boolean } = {},
) {
  const tasks: Promise<void>[] = [
    qc.invalidateQueries({ queryKey: queryKeys.config() }),
    qc.invalidateQueries({ queryKey: queryKeys.configHistoryAll() }),
  ];
  if (opts.allRepos) tasks.push(qc.invalidateQueries({ queryKey: queryKeys.repoInfoAll() }));
  else if (opts.repo) tasks.push(qc.invalidateQueries({ queryKey: queryKeys.repoInfo(opts.repo) }));
  if (opts.projects) tasks.push(qc.invalidateQueries({ queryKey: queryKeys.projects() }));
  if (opts.state) tasks.push(qc.invalidateQueries({ queryKey: queryKeys.state() }));
  return Promise.all(tasks);
}

/** Invalidate agent account, model catalog, and usage queries together. */
export function invalidateAgentQueries(qc: QueryClient) {
  return Promise.all([
    qc.invalidateQueries({ queryKey: queryKeys.agentAccounts() }),
    qc.invalidateQueries({ queryKey: queryKeys.agentModels() }),
    qc.invalidateQueries({ queryKey: queryKeys.agentUsage() }),
  ]);
}

/** Invalidate dashboard state and optionally projects / inbox queries. */
export function invalidateDashboardQueries(
  qc: QueryClient,
  opts: { projects?: boolean; inbox?: boolean } = {},
) {
  const tasks: Promise<void>[] = [qc.invalidateQueries({ queryKey: queryKeys.state() })];
  if (opts.projects) tasks.push(qc.invalidateQueries({ queryKey: queryKeys.projects() }));
  if (opts.inbox) tasks.push(qc.invalidateQueries({ queryKey: queryKeys.inbox() }));
  return Promise.all(tasks);
}

/** Invalidate project unread counts and inbox notification queries. */
export function invalidateNotificationQueries(qc: QueryClient) {
  return Promise.all([
    qc.invalidateQueries({ queryKey: queryKeys.projects() }),
    qc.invalidateQueries({ queryKey: queryKeys.inbox() }),
  ]);
}

/** Invalidate all user-defined automation (routine) queries. */
export function invalidateRoutineQueries(qc: QueryClient) {
  return qc.invalidateQueries({ queryKey: queryKeys.automationsAll() });
}

/** Invalidate all codebase gardener queries (overview, runs, logs, findings). */
export function invalidateGardenerQueries(qc: QueryClient) {
  return qc.invalidateQueries({ queryKey: queryKeys.gardenerAll() });
}

export const STREAM_TOPICS = ["state", "projects", "monitoring", "chat", "automations"] as const;
export type StreamTopic = (typeof STREAM_TOPICS)[number];

/** Invalidate React Query caches matching pushed SSE topics, deduplicating shared keys. */
export function invalidateStreamTopics(qc: QueryClient, topics: readonly string[]) {
  const keys = new Map<string, readonly unknown[]>();
  const add = (key: readonly unknown[]) => keys.set(JSON.stringify(key), key);
  for (const topic of topics) {
    if (topic === "state") {
      add(queryKeys.state());
      add(queryKeys.ticketHistoryAll());
      add(queryKeys.gardenerOverview());
    } else if (topic === "projects") {
      add(queryKeys.projects());
      add(queryKeys.inbox());
    } else if (topic === "monitoring") {
      add(queryKeys.monitoringAll());
      add(queryKeys.gardenerAll());
    } else if (topic === "chat") {
      add(queryKeys.inbox());
      add(queryKeys.projects());
    } else if (topic === "automations") {
      add(queryKeys.automationsAll());
    }
  }
  return Promise.all([...keys.values()].map((queryKey) => qc.invalidateQueries({ queryKey })));
}
