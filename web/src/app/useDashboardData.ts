import { useCallback, useEffect, useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { fetchState, getJson, post, postJson } from "../api";
import type {
  AgentUsage,
  InboxNotification,
  InboxResponse,
  NotificationPriority,
  NotificationSummary,
  Project,
  State,
} from "../types";
import type { Tab } from "./navigation";
import { normalizeNotificationPriority, selectBrowserPushAlerts } from "./notifications";
import { getActiveProfile, profileScopeKey } from "./profiles";
import {
  invalidateDashboardQueries,
  invalidateNotificationQueries,
  queryErrorMessage,
  queryKeys,
  withTimeout,
} from "./query";
import { streamPollingInterval, useStreamConnected } from "./stream";

const EMPTY_USAGE: AgentUsage = {};

export function useDashboardState(tab: Tab, blockedView: boolean) {
  const queryClient = useQueryClient();
  const streamConnected = useStreamConnected();
  const [syncing, setSyncing] = useState(false);
  const query = useQuery<State>({
    queryKey: queryKeys.state(),
    queryFn: ({ signal }) => withTimeout((s) => fetchState(s), signal),
    refetchInterval: streamPollingInterval(streamConnected, tab === "office" || blockedView ? 15_000 : 60_000),
  });

  // Keep previous behavior: switching tabs triggers a background refresh while showing cached state immediately.
  const prevTab = useRef(tab);
  useEffect(() => {
    if (prevTab.current === tab) return;
    prevTab.current = tab;
    void queryClient.invalidateQueries({ queryKey: queryKeys.state() });
  }, [tab, queryClient]);

  const load = useCallback(async () => {
    await queryClient.invalidateQueries({ queryKey: queryKeys.state() });
  }, [queryClient]);

  const invalidateAll = useCallback(
    () => invalidateDashboardQueries(queryClient, { projects: true, inbox: true }),
    [queryClient],
  );

  const act = useCallback(async (path: string, body: unknown) => {
    try { await post(path, body); } catch (e) { alert((e as Error).message); }
    await invalidateAll();
  }, [invalidateAll]);

  const refresh = useCallback(async () => {
    setSyncing(true);
    try {
      await act("/api/refresh", {});
    } finally {
      setSyncing(false);
    }
  }, [act]);

  return {
    s: query.data ?? null,
    error: query.error ? queryErrorMessage(query.error) : "",
    syncing,
    load,
    act,
    invalidateAll,
    refresh,
  };
}

export function useAgentUsage() {
  const queryClient = useQueryClient();
  const query = useQuery<AgentUsage>({
    queryKey: queryKeys.agentUsage(),
    queryFn: ({ signal }) => withTimeout((s) => getJson<AgentUsage>("/api/agents/usage", s), signal).catch((e) => {
      if (signal.aborted) throw e;
      return EMPTY_USAGE;
    }),
    refetchInterval: 60_000,
    refetchOnWindowFocus: true,
  });
  const loadUsage = useCallback(
    () => queryClient.invalidateQueries({ queryKey: queryKeys.agentUsage() }),
    [queryClient],
  );
  return { usage: query.data ?? EMPTY_USAGE, loadUsage };
}

type ProjectSummary = {
  projects: Project[];
  notifications_unread: number;
  notifications_summary?: NotificationSummary;
  notifications_push_min_priority?: NotificationPriority;
};

export function useDashboardProjects() {
  const queryClient = useQueryClient();
  const streamConnected = useStreamConnected();
  const query = useQuery<ProjectSummary>({
    queryKey: queryKeys.projects(),
    queryFn: ({ signal }) => withTimeout((s) => getJson<ProjectSummary>("/api/projects", s), signal),
    refetchInterval: streamPollingInterval(streamConnected, 15_000),
  });
  const loadProjects = useCallback(
    () => queryClient.invalidateQueries({ queryKey: queryKeys.projects() }),
    [queryClient],
  );
  const onNotificationRead = useCallback(() => {
    void invalidateNotificationQueries(queryClient);
  }, [queryClient]);
  useInboxNotifications(query.data ?? null, onNotificationRead);
  return {
    projects: query.data?.projects ?? null,
    nAlerts: query.data?.notifications_summary?.actionable ?? query.data?.notifications_unread ?? 0,
    notificationSummary: query.data?.notifications_summary ?? null,
    pushMinPriority: normalizeNotificationPriority(query.data?.notifications_push_min_priority, "action"),
    projectsError: query.error ? queryErrorMessage(query.error) : "",
    loadProjects,
  };
}

function useInboxNotifications(summary: ProjectSummary | null, onRead: () => void) {
  const baselined = useRef(false);
  const pending = useRef<AbortController | undefined>(undefined);
  useEffect(() => () => {
    pending.current?.abort();
    pending.current = undefined;
  }, []);

  useEffect(() => {
    if (!summary) return;
    if (!summary.notifications_unread) {
      baselined.current = true;
      return;
    }
    // An alert can arrive while another is read, so check on every successful poll with unread alerts.
    if (pending.current) return;
    const baseline = !baselined.current;
    const ctrl = new AbortController();
    pending.current = ctrl;
    void withTimeout((s) => getJson<InboxResponse>("/api/chat/inbox", s), ctrl.signal)
      .then((res) => {
        if (ctrl.signal.aborted) return;
        const minPriority = normalizeNotificationPriority(
          res.notifications_push_min_priority ?? summary.notifications_push_min_priority,
          "action",
        );
        notifyNew(res.notifications, baseline, minPriority, onRead);
        baselined.current = true;
      })
      .catch(() => {
        // Try again on the next project poll.
      })
      .finally(() => {
        if (pending.current === ctrl) pending.current = undefined;
      });
  }, [summary, onRead]);
}

/** An initial load advances the shared watermark without showing the existing alerts (TP-134). */
function notifyNew(
  notifications: InboxNotification[],
  baseline: boolean,
  minPriority: NotificationPriority,
  onRead: () => void,
) {
  const scopeKey = profileScopeKey(getActiveProfile().id, "tp.notified");
  const seen = Number(localStorage.getItem(scopeKey) || 0);
  const { nextSeenId, toPush } = selectBrowserPushAlerts(notifications, seen, minPriority);
  if (nextSeenId !== null) {
    localStorage.setItem(scopeKey, String(nextSeenId));
  }
  if (baseline || typeof Notification === "undefined" || Notification.permission !== "granted" || !toPush.length) return;
  for (const a of toPush) {
    let note: Notification;
    try {
      note = new Notification(a.title, { body: a.body, icon: "/icon.svg", tag: `tp-${a.id}` });
    } catch {
      return; // Android Chrome needs a service worker for notifications.
    }
    note.onclick = () => {
      note.close();
      window.focus();
      if (/^https?:/.test(a.href)) window.open(a.href, "_blank", "noreferrer");
      else location.hash = a.href.replace(/^#/, "");
      postJson("/api/notifications/read", { id: a.id }).catch(() => {}).finally(onRead);
    };
  }
}
