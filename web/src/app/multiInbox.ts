import { useEffect, useSyncExternalStore } from "react";
import { createApiClient } from "../api";
import type { InboxItem, InboxNotification, InboxResponse } from "../types";
import { evaluateServerCapabilities } from "./capabilities";
import {
  type InboxKindChip,
  type InboxPriorityFilter,
  partitionInbox,
  type ResolvedAlert,
  resolveNotificationPriority,
} from "./notifications";
import {
  type ApiClientConfig,
  formatProfileHost,
  type ProfileColor,
  profileDisplayName,
  type ServerProfile,
} from "./profiles";
import { createProfileEventSource } from "./sse";
import type { StreamSource } from "./stream";

type ProfileConnectionStatus = "idle" | "loading" | "online" | "offline" | "unauthorized";

export interface ProfileInboxBadge {
  urgent: number;
  action: number;
  info: number;
  actionable: number;
  chatUnread: number;
  chatThreads: number;
  totalBadgeCount: number;
}

export interface ProfileInboxState {
  profileId: string;
  status: ProfileConnectionStatus;
  data: InboxResponse | null;
  badge: ProfileInboxBadge;
  error: string;
  updatedAt: number | null;
  streamConnected: boolean;
}

type UnifiedInboxAlertInput = InboxNotification & {
  profileId: string;
  profileName: string;
  profileColor: ProfileColor;
  profileHost: string;
  compositeKey: string;
};

export type UnifiedInboxNotification = ResolvedAlert<UnifiedInboxAlertInput>;

export type UnifiedInboxChatItem = InboxItem & {
  profileId: string;
  profileName: string;
  profileColor: ProfileColor;
  profileHost: string;
  compositeKey: string;
};

interface UnifiedProfileStatusSummary {
  profile: ServerProfile;
  status: ProfileConnectionStatus;
  error: string;
  badge: ProfileInboxBadge;
}

export interface MergedMultiInbox {
  summary: { total: number; urgent: number; action: number; info: number; actionable: number };
  chatCount: number;
  chatUnread: number;
  totalAll: number;
  urgentAlerts: UnifiedInboxNotification[];
  actionAlerts: UnifiedInboxNotification[];
  infoAlertsAll: UnifiedInboxNotification[];
  nonUrgentAlerts: UnifiedInboxNotification[];
  kindChips: InboxKindChip[];
  attentionAlerts: UnifiedInboxNotification[];
  chatItems: UnifiedInboxChatItem[];
  allChatItems: UnifiedInboxChatItem[];
  infoAlerts: UnifiedInboxNotification[];
  autoExpandInfo: boolean;
  connectedProfiles: UnifiedProfileStatusSummary[];
  unavailableProfiles: UnifiedProfileStatusSummary[];
  loadingProfiles: UnifiedProfileStatusSummary[];
}

export type UnifiedInboxTarget =
  | { kind: "alert"; profileId: string; alertId: number; href: string }
  | { kind: "chat"; profileId: string; conversationId: string; lastId: number; href: string };

export interface OpenUnifiedInboxItemDeps {
  activeProfileId: string;
  profiles: readonly ServerProfile[];
  selectProfile: (id: string) => void;
  navigateHash: (hash: string) => void;
  openExternal?: (url: string) => void;
  markRead: (target: UnifiedInboxTarget, profile: ServerProfile) => Promise<void>;
}

export interface OpenUnifiedInboxResult {
  switchedProfile: boolean;
  targetProfileId: string;
  destination: string;
  external: boolean;
  readPromise: Promise<void>;
}

const EMPTY_PROFILE_INBOX_BADGE: ProfileInboxBadge = {
  urgent: 0,
  action: 0,
  info: 0,
  actionable: 0,
  chatUnread: 0,
  chatThreads: 0,
  totalBadgeCount: 0,
};

const EMPTY_SNAPSHOT: Readonly<Record<string, ProfileInboxState>> = {};
const INBOX_STREAM_TOPICS = new Set(["chat", "projects"]);

/** Return true when a remote profile points at a loopback address (may run without Bearer auth in host mode).
 * @testonly */
export function isLoopbackProfileUrl(url: string): boolean {
  if (!url) return false;
  try {
    const host = new URL(url).hostname.toLowerCase();
    return host === "127.0.0.1" || host === "localhost" || host === "::1" || host === "[::1]";
  } catch {
    return false;
  }
}

/** Return true if a profile can be polled/subscribed in the background.
 * @testonly */
export function isProfileSubscribable(profile: ServerProfile): boolean {
  if (profile.isDefault || !profile.url) return true;
  if (profile.token.trim().length > 0) return true;
  return isLoopbackProfileUrl(profile.url);
}

/** Compute per-profile urgent/action/info/chat unread counts from an /api/chat/inbox payload. */
export function summarizeProfileInbox(data: InboxResponse | null | undefined): ProfileInboxBadge {
  if (!data) return EMPTY_PROFILE_INBOX_BADGE;
  let urgent = 0;
  let action = 0;
  let info = 0;
  for (const alert of data.notifications ?? []) {
    const p = resolveNotificationPriority(alert);
    if (p === "urgent") urgent += 1;
    else if (p === "action") action += 1;
    else info += 1;
  }
  const items = data.items ?? [];
  const chatUnread = items.reduce((sum, item) => sum + Math.max(0, item.unread || 0), 0);
  const chatThreads = items.length;
  const actionable = urgent + action;
  return {
    urgent,
    action,
    info,
    actionable,
    chatUnread,
    chatThreads,
    totalBadgeCount: actionable + chatUnread,
  };
}

/** Build a concise tooltip/aria summary for a profile's inbox badge. */
export function formatProfileBadgeTooltip(badge: ProfileInboxBadge): string {
  const parts: string[] = [];
  if (badge.urgent > 0) parts.push(`긴급 ${badge.urgent}`);
  if (badge.action > 0) parts.push(`조치 ${badge.action}`);
  if (badge.chatUnread > 0) parts.push(`채팅 ${badge.chatUnread}`);
  if (parts.length === 0 && badge.info > 0) parts.push(`참고 ${badge.info}`);
  return parts.join(" · ");
}

function emptyStateFor(profileId: string, status: ProfileConnectionStatus = "idle", error = ""): ProfileInboxState {
  return {
    profileId,
    status,
    data: null,
    badge: EMPTY_PROFILE_INBOX_BADGE,
    error,
    updatedAt: null,
    streamConnected: false,
  };
}

/** Merge online profiles' inbox data in priority & recency order while isolating offline/401 profiles. */
export function mergeMultiProfileInbox(
  profiles: readonly ServerProfile[],
  states: Readonly<Record<string, ProfileInboxState | undefined>>,
  filter: { priority: InboxPriorityFilter; kind: string },
): MergedMultiInbox {
  const allAlerts: UnifiedInboxAlertInput[] = [];
  const allChats: UnifiedInboxChatItem[] = [];
  const connectedProfiles: UnifiedProfileStatusSummary[] = [];
  const unavailableProfiles: UnifiedProfileStatusSummary[] = [];
  const loadingProfiles: UnifiedProfileStatusSummary[] = [];
  let chatUnread = 0;

  for (const profile of profiles) {
    const state = states[profile.id];
    const status: ProfileConnectionStatus = state?.status ?? (isProfileSubscribable(profile) ? "idle" : "unauthorized");
    const entry: UnifiedProfileStatusSummary = {
      profile,
      status,
      error: state?.error ?? (status === "unauthorized" ? "로그인 필요" : ""),
      badge: state?.badge ?? EMPTY_PROFILE_INBOX_BADGE,
    };

    if (status === "offline" || status === "unauthorized") {
      unavailableProfiles.push(entry);
      continue;
    }
    if (status !== "online" || !state?.data) {
      loadingProfiles.push(entry);
      continue;
    }

    connectedProfiles.push(entry);
    const profileName = profileDisplayName(profile);
    const profileHost = formatProfileHost(profile.url);

    for (const alert of state.data.notifications ?? []) {
      allAlerts.push({
        ...alert,
        profileId: profile.id,
        profileName,
        profileColor: profile.color,
        profileHost,
        compositeKey: `${profile.id}:n:${alert.id}`,
      });
    }
    for (const item of state.data.items ?? []) {
      chatUnread += Math.max(0, item.unread || 0);
      allChats.push({
        ...item,
        profileId: profile.id,
        profileName,
        profileColor: profile.color,
        profileHost,
        compositeKey: `${profile.id}:c:${item.id}`,
      });
    }
  }

  const partitioned = partitionInbox(allChats, allAlerts, filter);
  return {
    ...partitioned,
    allChatItems: allChats,
    chatUnread,
    connectedProfiles,
    unavailableProfiles,
    loadingProfiles,
  };
}

/** Send a single alert or chat read mark to the specified profile's backend without firing global 401 redirects. */
export async function markTargetRead(
  target: UnifiedInboxTarget,
  profile: ServerProfile,
  fetchImpl: typeof fetch = fetch,
): Promise<void> {
  const client = createApiClient(
    { baseUrl: profile.url, token: profile.token },
    fetchImpl,
    { notifyUnauthorized: false },
  );
  if (target.kind === "alert") {
    await client.postJson("/api/notifications/read", { id: target.alertId });
  } else {
    await client.postJson("/api/chat/read", { id: target.conversationId, upto: target.lastId });
  }
}

export interface MultiProfileBatchReadResult {
  succeededProfileIds: string[];
  errors: Array<{ profileId: string; profileName: string; message: string }>;
}

/** Mark all info alerts read across each affected server profile in parallel. */
export async function markMultiProfileInfoRead(
  alerts: readonly UnifiedInboxNotification[],
  profiles: readonly ServerProfile[],
  fetchImpl: typeof fetch = fetch,
): Promise<MultiProfileBatchReadResult> {
  const profileMap = new Map(profiles.map((p) => [p.id, p]));
  const maxByProfile = new Map<string, number>();
  for (const a of alerts) {
    const prev = maxByProfile.get(a.profileId);
    if (prev === undefined || a.id > prev) {
      maxByProfile.set(a.profileId, a.id);
    }
  }

  const entries = [...maxByProfile.entries()];
  const results = await Promise.allSettled(
    entries.map(async ([profileId, upto]) => {
      const profile = profileMap.get(profileId);
      if (!profile) throw new Error("서버 프로필을 찾을 수 없어요.");
      const client = createApiClient(
        { baseUrl: profile.url, token: profile.token },
        fetchImpl,
        { notifyUnauthorized: false },
      );
      await client.postJson("/api/notifications/read-all", { upto, priority: "info" });
      return profileId;
    }),
  );

  const succeededProfileIds: string[] = [];
  const errors: MultiProfileBatchReadResult["errors"] = [];
  results.forEach((res, idx) => {
    const entry = entries[idx];
    if (!entry) return;
    const [profileId] = entry;
    if (res.status === "fulfilled") {
      succeededProfileIds.push(res.value);
    } else {
      const profile = profileMap.get(profileId);
      errors.push({
        profileId,
        profileName: profile ? profileDisplayName(profile) : profileId,
        message: res.reason instanceof Error ? res.reason.message : String(res.reason),
      });
    }
  });
  return { succeededProfileIds, errors };
}

/** Mark all unread chats and selected alerts read across each affected server profile in parallel. */
export async function markMultiProfileAllRead(
  items: readonly UnifiedInboxChatItem[],
  alerts: readonly UnifiedInboxNotification[],
  includeUrgent: boolean,
  profiles: readonly ServerProfile[],
  fetchImpl: typeof fetch = fetch,
): Promise<MultiProfileBatchReadResult> {
  const profileMap = new Map(profiles.map((p) => [p.id, p]));
  const grouped = new Map<string, { chats: Array<{ id: string; upto: number }>; maxAlertId: number | null }>();

  const ensureGroup = (profileId: string) => {
    let g = grouped.get(profileId);
    if (!g) {
      g = { chats: [], maxAlertId: null };
      grouped.set(profileId, g);
    }
    return g;
  };

  for (const item of items) {
    ensureGroup(item.profileId).chats.push({ id: item.id, upto: item.last_id });
  }
  for (const alert of alerts) {
    if (!includeUrgent && alert.resolvedPriority === "urgent") continue;
    const g = ensureGroup(alert.profileId);
    if (g.maxAlertId === null || alert.id > g.maxAlertId) {
      g.maxAlertId = alert.id;
    }
  }

  const entries = [...grouped.entries()].filter(([, g]) => g.chats.length > 0 || g.maxAlertId !== null);
  const results = await Promise.allSettled(
    entries.map(async ([profileId, g]) => {
      const profile = profileMap.get(profileId);
      if (!profile) throw new Error("서버 프로필을 찾을 수 없어요.");
      const client = createApiClient(
        { baseUrl: profile.url, token: profile.token },
        fetchImpl,
        { notifyUnauthorized: false },
      );
      const body: Record<string, unknown> = { items: g.chats };
      if (g.maxAlertId !== null) {
        body.notifications_upto = g.maxAlertId;
        if (!includeUrgent) {
          body.notifications_priority = ["action", "info"];
        }
      }
      await client.postJson("/api/chat/read-all", body);
      return profileId;
    }),
  );

  const succeededProfileIds: string[] = [];
  const errors: MultiProfileBatchReadResult["errors"] = [];
  results.forEach((res, idx) => {
    const entry = entries[idx];
    if (!entry) return;
    const [profileId] = entry;
    if (res.status === "fulfilled") {
      succeededProfileIds.push(res.value);
    } else {
      const profile = profileMap.get(profileId);
      errors.push({
        profileId,
        profileName: profile ? profileDisplayName(profile) : profileId,
        message: res.reason instanceof Error ? res.reason.message : String(res.reason),
      });
    }
  });
  return { succeededProfileIds, errors };
}

/** Return true when href is an HTTP(S) URL (case-insensitive). */
export function isExternalHttpUrl(href: string): boolean {
  return /^https?:\/\//i.test(href.trim());
}

/** Allow only safe dashboard hash routes (#...) or http(s) URLs; reject javascript:/data: etc. */
export function sanitizeInboxHref(href: string | null | undefined, fallback = "#board"): string {
  const trimmed = (href ?? "").trim();
  if (!trimmed) return fallback;
  if (trimmed.startsWith("#")) return trimmed;
  if (isExternalHttpUrl(trimmed)) return trimmed;
  return fallback;
}

/** Switch to the target profile (if needed), route to its destination, and mark read on that server. */
export function openUnifiedInboxItem(
  target: UnifiedInboxTarget,
  deps: OpenUnifiedInboxItemDeps,
): OpenUnifiedInboxResult {
  const profile = deps.profiles.find((p) => p.id === target.profileId);
  const safeHref = sanitizeInboxHref(target.href);
  const readPromise = profile ? deps.markRead(target, profile).catch(() => {}) : Promise.resolve();

  if (isExternalHttpUrl(safeHref)) {
    deps.openExternal?.(safeHref);
    return {
      switchedProfile: false,
      targetProfileId: target.profileId,
      destination: safeHref,
      external: true,
      readPromise,
    };
  }

  const destination = safeHref.startsWith("#") ? safeHref : `#${safeHref}`;
  const switchedProfile = Boolean(profile && target.profileId !== deps.activeProfileId);
  if (switchedProfile) {
    deps.selectProfile(target.profileId);
  }
  deps.navigateHash(destination);
  return {
    switchedProfile,
    targetProfileId: target.profileId,
    destination,
    external: false,
    readPromise,
  };
}

interface MultiInboxControllerOptions {
  fetchImpl?: typeof fetch;
  createEventSource?: (
    path: string,
    client: ApiClientConfig,
    options?: { onUnauthorized?: () => void },
  ) => StreamSource;
  setTimer?: (fn: () => void, ms: number) => ReturnType<typeof setTimeout>;
  clearTimer?: (id: ReturnType<typeof setTimeout>) => void;
  now?: () => number;
  pollIntervalMs?: number;
  safetyNetMs?: number;
  offlineRetryMs?: number;
  offlineMaxRetryMs?: number;
  fetchTimeoutMs?: number;
  debounceMs?: number;
}

export interface MultiInboxController {
  syncProfiles: (profiles: readonly ServerProfile[], activeProfileId: string) => void;
  ingestProfileInbox: (profileId: string, data: InboxResponse) => void;
  refreshProfile: (profileId: string) => Promise<void>;
  scheduleRefresh: (profileId: string) => void;
  refreshAll: () => Promise<void>;
  handleVisible: () => void;
  getSnapshot: () => Readonly<Record<string, ProfileInboxState>>;
  subscribe: (listener: () => void) => () => void;
  dispose: () => void;
}

type FetchToken = { readonly __brand: "FetchToken" };

interface InFlightFetchSlot {
  begin(): { token: FetchToken; controller: AbortController };
  invalidate(): void;
  isCurrent(token: FetchToken): boolean;
  finish(token: FetchToken, controller: AbortController): void;
}

function createInFlightFetchSlot(): InFlightFetchSlot {
  let activeController: AbortController | null = null;
  let activeToken: FetchToken | null = null;

  const invalidate = () => {
    activeToken = null;
    if (activeController) {
      const ctrl = activeController;
      activeController = null;
      ctrl.abort();
    }
  };

  return {
    begin() {
      invalidate();
      const token = { __brand: "FetchToken" } as FetchToken;
      const controller = new AbortController();
      activeToken = token;
      activeController = controller;
      return { token, controller };
    },
    invalidate,
    isCurrent(token) {
      return activeToken === token;
    },
    finish(token, controller) {
      if (activeToken === token && activeController === controller) {
        activeToken = null;
        activeController = null;
      }
    },
  };
}

interface ProfileWorker {
  profile: ServerProfile;
  isActive: boolean;
  supportsFetchSse: boolean;
  signature: string;
  state: ProfileInboxState;
  sse: StreamSource | null;
  pollTimer: ReturnType<typeof setTimeout> | null;
  debounceTimer: ReturnType<typeof setTimeout> | null;
  fetchSlot: InFlightFetchSlot;
  offlineAttempt: number;
  disposed: boolean;
}

/** Create a controller that subscribes to registered profiles' /api/chat/inbox in parallel with isolated failures.
 * @testonly */
export function createMultiInboxController(options: MultiInboxControllerOptions = {}): MultiInboxController {
  const {
    fetchImpl = typeof fetch === "function" ? fetch : undefined,
    createEventSource = (path, client, opts) => createProfileEventSource(path, client, opts),
    setTimer = (fn, ms) => setTimeout(fn, ms),
    clearTimer = (id) => clearTimeout(id),
    now = () => Date.now(),
    pollIntervalMs = 30_000,
    safetyNetMs = 300_000,
    offlineRetryMs = 30_000,
    offlineMaxRetryMs = 120_000,
    fetchTimeoutMs = 10_000,
    debounceMs = 250,
  } = options;

  const workers = new Map<string, ProfileWorker>();
  const listeners = new Set<() => void>();
  let snapshot: Readonly<Record<string, ProfileInboxState>> = EMPTY_SNAPSHOT;

  const rebuildSnapshotAndNotify = () => {
    const next: Record<string, ProfileInboxState> = {};
    for (const [id, worker] of workers.entries()) {
      next[id] = worker.state;
    }
    snapshot = Object.keys(next).length > 0 ? next : EMPTY_SNAPSHOT;
    for (const listener of [...listeners]) {
      listener();
    }
  };

  const setWorkerState = (worker: ProfileWorker, nextState: ProfileInboxState) => {
    const prev = worker.state;
    if (
      prev.status === nextState.status &&
      prev.data === nextState.data &&
      prev.error === nextState.error &&
      prev.updatedAt === nextState.updatedAt &&
      prev.streamConnected === nextState.streamConnected &&
      prev.badge.urgent === nextState.badge.urgent &&
      prev.badge.action === nextState.badge.action &&
      prev.badge.info === nextState.badge.info &&
      prev.badge.chatUnread === nextState.badge.chatUnread &&
      prev.badge.chatThreads === nextState.badge.chatThreads
    ) {
      return;
    }
    worker.state = nextState;
    rebuildSnapshotAndNotify();
  };

  const clearPollTimer = (worker: ProfileWorker) => {
    if (worker.pollTimer !== null) {
      clearTimer(worker.pollTimer);
      worker.pollTimer = null;
    }
  };

  const clearDebounceTimer = (worker: ProfileWorker) => {
    if (worker.debounceTimer !== null) {
      clearTimer(worker.debounceTimer);
      worker.debounceTimer = null;
    }
  };

  const invalidateInFlight = (worker: ProfileWorker) => {
    worker.fetchSlot.invalidate();
  };

  const beginFetch = (worker: ProfileWorker) => worker.fetchSlot.begin();

  const closeSse = (worker: ProfileWorker) => {
    if (worker.sse) {
      const sse = worker.sse;
      worker.sse = null;
      sse.close();
    }
  };

  const disposeWorker = (worker: ProfileWorker) => {
    worker.disposed = true;
    clearPollTimer(worker);
    clearDebounceTimer(worker);
    invalidateInFlight(worker);
    closeSse(worker);
  };

  const schedulePoll = (worker: ProfileWorker, delayMs: number) => {
    if (worker.disposed) return;
    clearPollTimer(worker);
    worker.pollTimer = setTimer(() => {
      worker.pollTimer = null;
      if (!worker.disposed) {
        void fetchWorker(worker);
      }
    }, delayMs);
  };

  const markUnauthorized = (worker: ProfileWorker, message?: string) => {
    if (worker.disposed) return;
    clearPollTimer(worker);
    clearDebounceTimer(worker);
    invalidateInFlight(worker);
    closeSse(worker);
    worker.offlineAttempt = 0;
    const defaultMsg = worker.profile.token.trim() ? "인증 만료" : "로그인 필요";
    setWorkerState(worker, emptyStateFor(worker.profile.id, "unauthorized", message ?? defaultMsg));
  };

  const scheduleDebouncedFetch = (worker: ProfileWorker) => {
    if (worker.disposed || worker.debounceTimer !== null) return;
    worker.debounceTimer = setTimer(() => {
      worker.debounceTimer = null;
      if (!worker.disposed) {
        void fetchWorker(worker);
      }
    }, debounceMs);
  };

  const ensureSse = (worker: ProfileWorker) => {
    if (worker.disposed || worker.isActive || !worker.supportsFetchSse) {
      closeSse(worker);
      if (worker.state.streamConnected) {
        setWorkerState(worker, { ...worker.state, streamConnected: false });
      }
      return;
    }
    if (worker.sse) return;
    if (typeof EventSource === "undefined" && !fetchImpl) return;

    const clientCfg: ApiClientConfig = { baseUrl: worker.profile.url, token: worker.profile.token };
    let es: StreamSource | null = null;
    es = createEventSource("/api/stream", clientCfg, {
      onUnauthorized: () => {
        if (worker.disposed || (es !== null && worker.sse !== es)) return;
        markUnauthorized(worker, "인증 만료");
      },
    });
    worker.sse = es;

    const onOpen = () => {
      if (worker.disposed || worker.sse !== es) return;
      if (!worker.state.streamConnected) {
        setWorkerState(worker, { ...worker.state, streamConnected: true });
      }
      if (worker.state.status === "online") {
        schedulePoll(worker, safetyNetMs);
      }
    };

    es.addEventListener("open", onOpen);
    es.addEventListener("ready", onOpen);
    es.addEventListener("update", (event) => {
      if (worker.disposed || worker.sse !== es) return;
      let topics: unknown;
      try {
        topics = (JSON.parse(String(event.data ?? "{}")) as { topics?: unknown }).topics;
      } catch {
        return;
      }
      if (!Array.isArray(topics)) return;
      if (topics.some((t) => typeof t === "string" && INBOX_STREAM_TOPICS.has(t))) {
        scheduleDebouncedFetch(worker);
      }
    });
    es.addEventListener("error", () => {
      if (worker.disposed || worker.sse !== es) return;
      closeSse(worker);
      if (worker.state.streamConnected) {
        setWorkerState(worker, { ...worker.state, streamConnected: false });
      }
      if (worker.state.status === "online") {
        schedulePoll(worker, pollIntervalMs);
      }
    });
  };

  const fetchWorker = async (worker: ProfileWorker): Promise<void> => {
    if (worker.disposed) return;
    if (!isProfileSubscribable(worker.profile)) {
      markUnauthorized(worker, "로그인 필요");
      return;
    }
    if (!fetchImpl) return;

    clearPollTimer(worker);
    clearDebounceTimer(worker);
    const { token, controller: ctrl } = beginFetch(worker);
    const timeoutId = setTimer(() => ctrl.abort(new DOMException("요청 시간 초과", "TimeoutError")), fetchTimeoutMs);

    if (worker.state.status === "idle") {
      setWorkerState(worker, { ...worker.state, status: "loading", error: "" });
    }

    try {
      const client = createApiClient(
        { baseUrl: worker.profile.url, token: worker.profile.token },
        fetchImpl,
        { notifyUnauthorized: false },
      );
      const res = await client.fetch("/api/chat/inbox", { signal: ctrl.signal });
      if (worker.disposed || !worker.fetchSlot.isCurrent(token)) return;

      if (res.status === 401) {
        markUnauthorized(worker, worker.profile.token.trim() ? "인증 만료" : "로그인 필요");
        return;
      }
      if (!res.ok) {
        const errBody = (await res.json().catch(() => ({}))) as { error?: string };
        throw new Error(errBody.error || `HTTP ${res.status}`);
      }

      const data = (await res.json()) as InboxResponse;
      if (worker.disposed || !worker.fetchSlot.isCurrent(token)) return;

      worker.offlineAttempt = 0;
      const badge = summarizeProfileInbox(data);
      setWorkerState(worker, {
        profileId: worker.profile.id,
        status: "online",
        data,
        badge,
        error: "",
        updatedAt: now(),
        streamConnected: Boolean(worker.sse && worker.state.streamConnected),
      });

      if (!worker.isActive && worker.supportsFetchSse) {
        ensureSse(worker);
      } else {
        closeSse(worker);
      }
      const nextDelay = worker.sse && worker.state.streamConnected ? safetyNetMs : pollIntervalMs;
      schedulePoll(worker, nextDelay);
    } catch (e) {
      if (worker.disposed || !worker.fetchSlot.isCurrent(token)) return;
      closeSse(worker);
      const msg = e instanceof Error && e.message ? e.message : "연결 실패";
      setWorkerState(worker, emptyStateFor(worker.profile.id, "offline", msg));
      const delay = Math.min(offlineRetryMs * 2 ** worker.offlineAttempt, offlineMaxRetryMs);
      worker.offlineAttempt += 1;
      schedulePoll(worker, delay);
    } finally {
      clearTimer(timeoutId);
      worker.fetchSlot.finish(token, ctrl);
    }
  };

  const computeProfileFeatures = (profile: ServerProfile, activeProfileId: string) => {
    const isActive = profile.id === activeProfileId;
    const caps = evaluateServerCapabilities(profile.meta, { isRemote: Boolean(profile.url) });
    const signature = `${profile.url}|${profile.token}|${Boolean(profile.isDefault)}|${caps.supportsFetchSse}`;
    return { isActive, supportsFetchSse: caps.supportsFetchSse, signature };
  };

  return {
    syncProfiles(profiles, activeProfileId) {
      const seen = new Set<string>();
      let removedAny = false;

      for (const [id, worker] of workers.entries()) {
        if (!profiles.some((p) => p.id === id)) {
          disposeWorker(worker);
          workers.delete(id);
          removedAny = true;
        }
      }

      for (const profile of profiles) {
        seen.add(profile.id);
        const { isActive, supportsFetchSse, signature } = computeProfileFeatures(profile, activeProfileId);
        const existing = workers.get(profile.id);

        if (!existing) {
          const worker: ProfileWorker = {
            profile,
            isActive,
            supportsFetchSse,
            signature,
            state: emptyStateFor(profile.id, isProfileSubscribable(profile) ? "loading" : "unauthorized", isProfileSubscribable(profile) ? "" : "로그인 필요"),
            sse: null,
            pollTimer: null,
            debounceTimer: null,
            fetchSlot: createInFlightFetchSlot(),
            offlineAttempt: 0,
            disposed: false,
          };
          workers.set(profile.id, worker);
          rebuildSnapshotAndNotify();
          if (isProfileSubscribable(profile)) {
            void fetchWorker(worker);
          }
          continue;
        }

        existing.profile = profile;
        existing.supportsFetchSse = supportsFetchSse;
        const activeChanged = existing.isActive !== isActive;
        existing.isActive = isActive;

        if (existing.signature !== signature) {
          existing.signature = signature;
          existing.offlineAttempt = 0;
          closeSse(existing);
          clearDebounceTimer(existing);
          if (isProfileSubscribable(profile)) {
            void fetchWorker(existing);
          } else {
            markUnauthorized(existing, "로그인 필요");
          }
        } else if (activeChanged && existing.state.status === "online") {
          if (isActive) {
            closeSse(existing);
            if (existing.state.streamConnected) {
              setWorkerState(existing, { ...existing.state, streamConnected: false });
            }
            schedulePoll(existing, pollIntervalMs);
          } else if (supportsFetchSse) {
            ensureSse(existing);
          }
        }
      }

      if (removedAny && seen.size === workers.size) {
        rebuildSnapshotAndNotify();
      }
    },

    ingestProfileInbox(profileId, data) {
      const worker = workers.get(profileId);
      if (!worker || worker.disposed) return;
      clearDebounceTimer(worker);
      invalidateInFlight(worker);
      worker.offlineAttempt = 0;
      const badge = summarizeProfileInbox(data);
      setWorkerState(worker, {
        profileId,
        status: "online",
        data,
        badge,
        error: "",
        updatedAt: now(),
        streamConnected: Boolean(worker.sse && worker.state.streamConnected),
      });
      const nextDelay = worker.sse && worker.state.streamConnected ? safetyNetMs : pollIntervalMs;
      schedulePoll(worker, nextDelay);
    },

    async refreshProfile(profileId) {
      const worker = workers.get(profileId);
      if (!worker || worker.disposed) return;
      worker.offlineAttempt = 0;
      await fetchWorker(worker);
    },

    scheduleRefresh(profileId) {
      const worker = workers.get(profileId);
      if (!worker || worker.disposed) return;
      if (!isProfileSubscribable(worker.profile)) return;
      scheduleDebouncedFetch(worker);
    },

    async refreshAll() {
      const tasks: Promise<void>[] = [];
      for (const worker of workers.values()) {
        if (worker.disposed) continue;
        if (isProfileSubscribable(worker.profile) && worker.state.status !== "unauthorized") {
          worker.offlineAttempt = 0;
          tasks.push(fetchWorker(worker));
        }
      }
      await Promise.all(tasks);
    },

    handleVisible() {
      for (const worker of workers.values()) {
        if (worker.disposed) continue;
        if (worker.state.status === "offline" || (worker.state.status === "online" && !worker.state.streamConnected)) {
          void fetchWorker(worker);
        }
      }
    },

    getSnapshot() {
      return snapshot;
    },

    subscribe(listener) {
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
      };
    },

    dispose() {
      for (const worker of workers.values()) {
        disposeWorker(worker);
      }
      workers.clear();
      snapshot = EMPTY_SNAPSHOT;
      listeners.clear();
    },
  };
}

export const multiInboxStore = createMultiInboxController();

/** Subscribe in the background to all valid registered profiles while keeping the store synced with profile edits. */
export function useMultiProfileInboxSync(profiles: readonly ServerProfile[], activeProfileId: string): void {
  useEffect(() => {
    multiInboxStore.syncProfiles(profiles, activeProfileId);
  }, [profiles, activeProfileId]);

  useEffect(() => {
    if (typeof document === "undefined") return;
    const onVisible = () => {
      if (document.visibilityState === "visible") {
        multiInboxStore.handleVisible();
      }
    };
    document.addEventListener("visibilitychange", onVisible);
    return () => document.removeEventListener("visibilitychange", onVisible);
  }, []);
}

/** React hook reading the latest background inbox state map for all profiles. */
export function useMultiProfileInbox(): Readonly<Record<string, ProfileInboxState>> {
  return useSyncExternalStore(multiInboxStore.subscribe, multiInboxStore.getSnapshot, () => EMPTY_SNAPSHOT);
}
