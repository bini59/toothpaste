import { useCallback, useEffect, useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { fetchAgentModels, fetchConfig, fetchConfigHistory, fetchRepoInfo } from "../../api";
import { invalidateConfigQueries, queryErrorMessage, queryKeys } from "../../app/query";
import type { AgentModelsState, ConfigState, HistoryRow, RepoInfo } from "../../types";
import { same } from "./values";

export function useConfig() {
  const queryClient = useQueryClient();
  const query = useQuery<ConfigState>({
    queryKey: queryKeys.config(),
    queryFn: ({ signal }) => fetchConfig(signal),
    // Refresh the snapshot while a trial is running so its result becomes visible.
    refetchInterval: (q) => {
      const data = q.state.data;
      return data && Object.values(data.check_runs).some((r) => r.status === "running") ? 4_000 : false;
    },
  });
  const load = useCallback(() => invalidateConfigQueries(queryClient), [queryClient]);
  return {
    c: query.data ?? null,
    error: query.error ? queryErrorMessage(query.error) : "",
    load,
  };
}

export function ConfigLoading({ error }: { error: string }) {
  return <p className="text-sm text-text-muted">{error ? `설정을 불러오지 못했어요: ${error}` : "불러오는 중…"}</p>;
}

const clone = <T,>(value: T): T => JSON.parse(JSON.stringify(value));

export function useConfigDraft<T extends object>(original: T) {
  const [draft, setDraft] = useState(() => clone(original));
  const previous = useRef(original);
  useEffect(() => {
    // A refresh (including a trial poll or background refetch) should keep any edits in progress.
    const before = previous.current;
    previous.current = original;
    setDraft((current) => same(current, before) ? clone(original) : current);
  }, [original]);
  const edit = (update: (draft: T) => void) => setDraft((current) => {
    const next = clone(current);
    update(next);
    return next;
  });
  const reset = () => setDraft(clone(original));
  return { draft, edit, reset };
}

export function useAgentModels(enabled: boolean) {
  const queryClient = useQueryClient();
  const query = useQuery<AgentModelsState>({
    queryKey: queryKeys.agentModels(),
    queryFn: ({ signal }) => fetchAgentModels(false, signal),
    enabled,
    staleTime: 30_000,
  });

  const reload = useCallback((refresh = true) => {
    if (refresh) {
      void (async () => {
        await queryClient.cancelQueries({ queryKey: queryKeys.agentModels() });
        await queryClient
          .fetchQuery({
            queryKey: queryKeys.agentModels(),
            queryFn: ({ signal }) => fetchAgentModels(true, signal),
            staleTime: 0,
          })
          .catch(() => {});
      })();
    } else {
      void queryClient.invalidateQueries({ queryKey: queryKeys.agentModels() });
    }
  }, [queryClient]);

  const models = query.data?.agent_models ?? null;
  const neonReason = query.data?.agy_neon_reason ?? null;
  const error = query.error ? queryErrorMessage(query.error) : "";
  const pending = query.isFetching || (enabled && models === null && !error);
  return { models, neonReason, loading: pending, error, reload };
}

export function useRepoInfo(repo: string | undefined, enabled: boolean) {
  const queryClient = useQueryClient();
  const query = useQuery<RepoInfo>({
    queryKey: queryKeys.repoInfo(repo ?? ""),
    queryFn: ({ signal }) => fetchRepoInfo(repo!, signal),
    enabled: enabled && !!repo,
    staleTime: 30_000,
  });

  const current = repo && query.data?.repo === repo ? query.data : null;
  const error = query.error ? queryErrorMessage(query.error) : "";
  const pending = (enabled && !!repo && query.isPending) || (query.isFetching && current === null);
  const reload = useCallback(() => {
    if (!repo) return;
    void queryClient.invalidateQueries({ queryKey: queryKeys.repoInfo(repo) });
  }, [queryClient, repo]);

  return { info: current, loading: pending, error, reload };
}

export function useProjectHistory(scopes: string[], enabled: boolean) {
  const query = useQuery<{ rows: HistoryRow[] }>({
    queryKey: queryKeys.configHistory(scopes, 500),
    queryFn: ({ signal }) => fetchConfigHistory(scopes, 500, signal),
    enabled: enabled && scopes.length > 0,
  });

  const rows = query.data?.rows ?? null;
  const error = query.error ? queryErrorMessage(query.error) : "";
  const pending = (enabled && scopes.length > 0 && query.isPending) || (query.isFetching && rows === null);
  return { rows, loading: pending, error };
}
