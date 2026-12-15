import { useEffect, useRef, useSyncExternalStore } from "react";
import { useQueryClient, type QueryClient } from "@tanstack/react-query";
import { useActiveProfile } from "./profiles";
import { invalidateStreamTopics, STREAM_TOPICS, type StreamTopic } from "./query";
import { createProfileEventSource } from "./sse";

/** @testonly */
export const STREAM_SAFETY_NET_MS = 300_000;
const STREAM_RETRY_BASE_MS = 1_000;
const STREAM_RETRY_MAX_MS = 30_000;

export type StreamEvent = { data?: string };

export interface StreamSource {
  addEventListener(type: string, listener: (event: StreamEvent) => void): void;
  close(): void;
}

interface DashboardStreamOptions {
  queryClient: QueryClient;
  url?: string;
  createEventSource?: (url: string) => StreamSource;
  setTimer?: (fn: () => void, ms: number) => ReturnType<typeof setTimeout>;
  clearTimer?: (id: ReturnType<typeof setTimeout>) => void;
  baseRetryMs?: number;
  maxRetryMs?: number;
  onTopic?: (topic: StreamTopic) => void;
}

interface DashboardStream {
  getConnected: () => boolean;
  subscribe: (listener: () => void) => () => void;
  reconnectNow: () => void;
  close: () => void;
}

function isStreamTopic(value: string): value is StreamTopic {
  return (STREAM_TOPICS as readonly string[]).includes(value);
}

/** Use a low-frequency safety net while SSE is connected, else the full fallback polling interval. */
export function streamPollingInterval(
  connected: boolean,
  fallbackMs: number,
  safetyNetMs = STREAM_SAFETY_NET_MS,
): number {
  return connected ? safetyNetMs : fallbackMs;
}

/** Exponential backoff delay in ms, capped at maxMs. */
export function reconnectDelayMs(
  attempt: number,
  baseMs = STREAM_RETRY_BASE_MS,
  maxMs = STREAM_RETRY_MAX_MS,
): number {
  return Math.min(baseMs * 2 ** Math.max(0, attempt), maxMs);
}

/** Manage a single SSE connection with query invalidation and exponential-backoff reconnect.
 * @testonly */
export function createDashboardStream(opts: DashboardStreamOptions): DashboardStream {
  const {
    queryClient,
    url = "/api/stream",
    createEventSource = (target) => createProfileEventSource(target),
    setTimer = (fn, ms) => setTimeout(fn, ms),
    clearTimer = (id) => clearTimeout(id),
    baseRetryMs = STREAM_RETRY_BASE_MS,
    maxRetryMs = STREAM_RETRY_MAX_MS,
    onTopic,
  } = opts;

  let closed = false;
  let connected = false;
  let everDisconnected = false;
  let attempt = 0;
  let source: StreamSource | null = null;
  let retryTimer: ReturnType<typeof setTimeout> | null = null;
  const listeners = new Set<() => void>();

  const notifyListeners = () => {
    for (const listener of listeners) listener();
  };

  const setConnected = (next: boolean) => {
    if (connected === next) return;
    connected = next;
    notifyListeners();
  };

  const clearRetry = () => {
    if (retryTimer === null) return;
    clearTimer(retryTimer);
    retryTimer = null;
  };

  const markOpen = () => {
    if (closed) return;
    const reconnected = everDisconnected;
    attempt = 0;
    everDisconnected = false;
    setConnected(true);
    if (reconnected) {
      void invalidateStreamTopics(queryClient, STREAM_TOPICS);
      onTopic?.("chat");
      onTopic?.("automations");
    }
  };

  const connect = () => {
    if (closed || source !== null) return;
    clearRetry();
    const es = createEventSource(url);
    source = es;

    es.addEventListener("open", () => {
      if (source === es) markOpen();
    });
    es.addEventListener("ready", () => {
      if (source === es) markOpen();
    });
    es.addEventListener("update", (event) => {
      if (closed || source !== es) return;
      let parsed: unknown;
      try {
        parsed = JSON.parse(String(event.data ?? "{}"));
      } catch {
        return;
      }
      const rawTopics = (parsed as { topics?: unknown })?.topics;
      if (!Array.isArray(rawTopics)) return;
      const valid = rawTopics.filter((t): t is StreamTopic => typeof t === "string" && isStreamTopic(t));
      if (!valid.length) return;
      void invalidateStreamTopics(queryClient, valid);
      if (onTopic) {
        for (const topic of new Set(valid)) onTopic(topic);
      }
    });
    es.addEventListener("error", () => {
      if (closed || source !== es) return;
      source = null;
      es.close();
      everDisconnected = true;
      setConnected(false);
      const delay = reconnectDelayMs(attempt++, baseRetryMs, maxRetryMs);
      clearRetry();
      retryTimer = setTimer(() => {
        retryTimer = null;
        connect();
      }, delay);
    });
  };

  connect();

  return {
    getConnected: () => connected,
    subscribe: (listener) => {
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
      };
    },
    reconnectNow: () => {
      if (!closed && source === null) connect();
    },
    close: () => {
      if (closed) return;
      closed = true;
      clearRetry();
      if (source) {
        source.close();
        source = null;
      }
      setConnected(false);
    },
  };
}

let sharedStream: DashboardStream | null = null;
let sharedClient: QueryClient | null = null;
let sharedProfileKey: string | null = null;
let sharedUnsub: (() => void) | null = null;
let sharedRefs = 0;
const connectionListeners = new Set<() => void>();
const topicListeners = new Map<StreamTopic, Set<() => void>>();

function notifyConnectionListeners() {
  for (const listener of connectionListeners) listener();
}

function emitTopic(topic: StreamTopic) {
  const listeners = topicListeners.get(topic);
  if (!listeners) return;
  for (const listener of listeners) listener();
}

function subscribeConnection(listener: () => void): () => void {
  connectionListeners.add(listener);
  return () => {
    connectionListeners.delete(listener);
  };
}

function getConnectionSnapshot(): boolean {
  return sharedStream?.getConnected() ?? false;
}

function closeSharedStream() {
  if (!sharedStream) return;
  sharedUnsub?.();
  sharedUnsub = null;
  sharedStream.close();
  sharedStream = null;
  sharedClient = null;
  sharedProfileKey = null;
  sharedRefs = 0;
  notifyConnectionListeners();
}

/** Open and share a single SSE subscription for the dashboard lifecycle, isolated per active profile. */
export function useDashboardStream(enabled = true): void {
  const queryClient = useQueryClient();
  const profile = useActiveProfile();
  const profileKey = `${profile.id}|${profile.url}|${profile.token}`;

  useEffect(() => {
    const canStream = enabled && (typeof EventSource !== "undefined" || typeof fetch === "function");
    if (!canStream) {
      closeSharedStream();
      return;
    }

    if (sharedStream && (sharedClient !== queryClient || sharedProfileKey !== profileKey)) {
      closeSharedStream();
    }

    if (!sharedStream) {
      sharedClient = queryClient;
      sharedProfileKey = profileKey;
      sharedStream = createDashboardStream({
        queryClient,
        onTopic: emitTopic,
      });
      sharedUnsub = sharedStream.subscribe(notifyConnectionListeners);
      notifyConnectionListeners();
    }
    sharedRefs += 1;

    const onVisible = () => {
      if (typeof document !== "undefined" && document.visibilityState === "visible") {
        sharedStream?.reconnectNow();
      }
    };
    if (typeof document !== "undefined") {
      document.addEventListener("visibilitychange", onVisible);
    }

    return () => {
      if (typeof document !== "undefined") {
        document.removeEventListener("visibilitychange", onVisible);
      }
      sharedRefs = Math.max(0, sharedRefs - 1);
      if (sharedRefs === 0 && sharedStream) {
        closeSharedStream();
      }
    };
  }, [enabled, profileKey, queryClient]);
}

/** Subscribe to whether the shared SSE stream is currently open. */
export function useStreamConnected(): boolean {
  return useSyncExternalStore(subscribeConnection, getConnectionSnapshot, () => false);
}

/** Run a callback when a specific SSE topic arrives on the shared stream. */
export function useStreamTopic(topic: StreamTopic, callback: () => void): void {
  const latest = useRef(callback);
  latest.current = callback;

  useEffect(() => {
    let listeners = topicListeners.get(topic);
    if (!listeners) {
      listeners = new Set();
      topicListeners.set(topic, listeners);
    }
    const handler = () => latest.current();
    listeners.add(handler);
    return () => {
      listeners?.delete(handler);
      if (listeners && listeners.size === 0) {
        topicListeners.delete(topic);
      }
    };
  }, [topic]);
}
