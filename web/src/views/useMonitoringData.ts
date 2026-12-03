import { useEffect, useRef } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { getJson } from "../api";
import { queryErrorMessage, queryKeys } from "../app/query";
import { streamPollingInterval, useStreamConnected } from "../app/stream";
import type { Role } from "../lib";

export function useMonitoringData<T>(path: string, syncing: boolean, role?: Role) {
  const queryClient = useQueryClient();
  const streamConnected = useStreamConnected();
  const query = useQuery<T>({
    queryKey: queryKeys.monitoring(path),
    queryFn: ({ signal }) => getJson<T>(path, signal),
    enabled: !syncing,
    refetchInterval: streamPollingInterval(streamConnected, 60_000),
  });

  // Switching between role-filtered Log views keeps cached events visible while refreshing in the background.
  const prevRole = useRef(role);
  useEffect(() => {
    if (prevRole.current === role) return;
    prevRole.current = role;
    if (!syncing) void queryClient.invalidateQueries({ queryKey: queryKeys.monitoring(path) });
  }, [role, path, syncing, queryClient]);

  return {
    data: query.data ?? null,
    error: query.error ? queryErrorMessage(query.error) : "",
  };
}
