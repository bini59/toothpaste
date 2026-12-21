import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { evaluateServerCapabilities } from "../../app/capabilities";
import { useActiveProfile } from "../../app/profiles";
import { useStreamTopic } from "../../app/stream";
import type { AgentConf } from "../../types/config";
import {
  chatStreamUrl,
  DEFAULT_CHAT_PAGE_LIMIT,
  getConversations,
  getMainConversation,
  getThread,
  markRead,
  resetConversation,
  sendMessage,
  setConversationAgent,
  stopConversation,
} from "./api";
import { mergeLatestThread, mergeOlderThreadPage } from "./chatScroll";
import { applyDoneToThread, createChatTurnStream, createInitialLiveTurn, type ChatTurnStream } from "./chatStream";
import { pollChat } from "./pollChat";
import type { ChatLiveTurn, ChatThread, Draft, Upload } from "./types";

const IDLE_DELAY_MS = 10_000;
const BUSY_FALLBACK_DELAY_MS = 2_500;
const LIVE_STREAM_SAFETY_NET_MS = 30_000;
const MAX_HIGHLIGHT_LOAD_PAGES = 20;

const idleDelay = () => IDLE_DELAY_MS;
const replaceValue = <T,>(_prev: T | null, next: T): T => next;

function useChatResource<T>(
  read: (signal: AbortSignal) => Promise<T>,
  nextDelay: (value: T | null) => number = idleDelay,
  merge: (prev: T | null, next: T) => T = replaceValue,
) {
  const [value, setValue] = useState<T | null>(null);
  const [error, setError] = useState("");
  const poll = useRef<ReturnType<typeof pollChat<T>> | null>(null);
  useLayoutEffect(() => {
    const current = pollChat(read, (result) => {
      setValue((prev) => merge(prev, result));
      setError("");
    }, (e) => setError(String(e)), nextDelay);
    poll.current = current;
    void current.reload();
    return () => {
      current.dispose();
      poll.current = null;
    };
  }, [read, nextDelay, merge]);
  const reload = useCallback(() => poll.current?.reload(), []);
  const reschedule = useCallback((immediate = false) => poll.current?.reschedule(immediate), []);
  useStreamTopic("chat", reload);
  return { value, setValue, error, reload, reschedule };
}

export function useChatConversations(projectId: string) {
  const read = useCallback((signal: AbortSignal) => getConversations(projectId, signal), [projectId]);
  return useChatResource(read);
}

export function useMainConversation(projectId: string) {
  const read = useCallback((signal: AbortSignal) => getMainConversation(projectId, signal), [projectId]);
  return useChatResource(read);
}

function useReadReceipt(id: string, thread: ChatThread | null, onChanged: () => void) {
  const [visible, setVisible] = useState(() => document.visibilityState === "visible");
  const marked = useRef(0);
  useEffect(() => {
    const updateVisibility = () => setVisible(document.visibilityState === "visible");
    document.addEventListener("visibilitychange", updateVisibility);
    return () => document.removeEventListener("visibilitychange", updateVisibility);
  }, []);
  useEffect(() => {
    // TP-103: leave finished replies unread while the tab is in the background.
    if (!thread || !visible || document.visibilityState !== "visible") return;
    const seen = thread.messages.reduce((n, m) => m.role === "assistant" && m.text !== null ? Math.max(n, m.id) : n, 0);
    if (seen <= Math.max(thread.conversation.read_id ?? 0, marked.current)) return;
    marked.current = seen;
    void markRead(id, seen).then(onChanged, () => {
      // An older failure must not clear the marker for a newer receipt.
      if (marked.current === seen) marked.current = 0;
    });
  }, [id, onChanged, thread, visible]);
}

export function useChatThread(
  id: string,
  projectId: string,
  onChanged: () => void,
  highlightMessageId: number | null = null,
) {
  const profile = useActiveProfile();
  const profileKey = `${profile.id}|${profile.url}|${profile.token}`;
  const supportsFetchSse = evaluateServerCapabilities(profile.meta, {
    isRemote: Boolean(profile.url),
    metaLegacy: Boolean(profile.metaLegacy) || (Boolean(profile.url) && !profile.meta),
  }).supportsFetchSse;
  const sseLiveRef = useRef(false);
  const read = useCallback(
    (signal: AbortSignal) => getThread(id, signal, { limit: DEFAULT_CHAT_PAGE_LIMIT }),
    [id],
  );
  const threadDelay = useCallback(
    (t: ChatThread | null) => (t?.busy ? (sseLiveRef.current ? LIVE_STREAM_SAFETY_NET_MS : BUSY_FALLBACK_DELAY_MS) : IDLE_DELAY_MS),
    [],
  );
  const { value: thread, setValue: setThread, error: loadError, reload, reschedule } = useChatResource(
    read,
    threadDelay,
    mergeLatestThread,
  );
  const [error, setError] = useState("");
  const [sending, setSending] = useState<Draft | null>(null);
  const [savingAgent, setSavingAgent] = useState(false);
  const [liveTurn, setLiveTurn] = useState<ChatLiveTurn | null>(null);
  const [loadingOlder, setLoadingOlder] = useState(false);
  const [loadOlderError, setLoadOlderError] = useState("");
  const loadingOlderRef = useRef(false);
  const loadOlderErrorRef = useRef("");
  loadOlderErrorRef.current = loadOlderError;
  const olderAbortRef = useRef<AbortController | null>(null);
  const highlightLoadsRef = useRef<{ targetId: number | null; count: number }>({ targetId: null, count: 0 });

  const busy = !!thread?.busy;
  const runningMsg = busy ? (thread?.messages.find((m) => m.text === null) ?? thread?.messages.at(-1) ?? null) : null;
  const activeTurnId = busy ? (thread?.busy?.turn ?? (runningMsg?.text === null ? runningMsg.id : null)) : null;
  const activeRole = runningMsg?.role === "assistant" || runningMsg?.role === "compaction" ? runningMsg.role : null;
  const compacting = busy && activeRole === "compaction";

  const threadRef = useRef(thread);
  threadRef.current = thread;
  const activeRoleRef = useRef(activeRole);
  activeRoleRef.current = activeRole;

  const streamRef = useRef<ChatTurnStream | null>(null);
  const pendingLiveRef = useRef<ChatLiveTurn | null>(null);
  const pendingRafRef = useRef<number | null>(null);

  const cancelPendingRaf = useCallback(() => {
    if (pendingRafRef.current !== null && typeof cancelAnimationFrame === "function") {
      cancelAnimationFrame(pendingRafRef.current);
      pendingRafRef.current = null;
    }
    pendingLiveRef.current = null;
  }, []);

  const commitLiveTurn = useCallback((next: ChatLiveTurn, coalesce: boolean) => {
    if (!coalesce || typeof requestAnimationFrame !== "function") {
      cancelPendingRaf();
      setLiveTurn(next);
      return;
    }
    pendingLiveRef.current = next;
    if (pendingRafRef.current === null) {
      pendingRafRef.current = requestAnimationFrame(() => {
        pendingRafRef.current = null;
        const pending = pendingLiveRef.current;
        pendingLiveRef.current = null;
        if (pending) setLiveTurn(pending);
      });
    }
  }, [cancelPendingRaf]);

  useEffect(() => {
    void profileKey;
    if (!busy || !supportsFetchSse) {
      cancelPendingRaf();
      streamRef.current?.close();
      streamRef.current = null;
      sseLiveRef.current = false;
      setLiveTurn(null);
      reschedule(false);
      return;
    }

    const initial = createInitialLiveTurn(threadRef.current?.busy, activeRoleRef.current);
    setLiveTurn(initial);

    const stream = createChatTurnStream({
      url: chatStreamUrl(id, activeTurnId),
      initial,
      onState: (next, { event, wasLive }) => {
        commitLiveTurn(next, event === "delta" || event === "log");
        sseLiveRef.current = next.connection === "live";
        if (!wasLive && next.connection === "live") {
          reschedule(false);
        } else if (wasLive && next.connection !== "live") {
          reschedule(true);
        } else if (event === "error" && !wasLive) {
          reschedule(false);
        }
      },
      onDone: (done) => {
        cancelPendingRaf();
        sseLiveRef.current = false;
        streamRef.current = null;
        setLiveTurn(null);
        setThread((cur) => applyDoneToThread(cur, done));
        void reload();
      },
    });
    streamRef.current = stream;

    const onVisible = () => {
      if (typeof document !== "undefined" && document.visibilityState === "visible") {
        stream.reconnectNow();
      }
    };
    const onOnline = () => stream.reconnectNow();

    if (typeof document !== "undefined") {
      document.addEventListener("visibilitychange", onVisible);
    }
    if (typeof window !== "undefined") {
      window.addEventListener("online", onOnline);
    }

    return () => {
      if (typeof document !== "undefined") {
        document.removeEventListener("visibilitychange", onVisible);
      }
      if (typeof window !== "undefined") {
        window.removeEventListener("online", onOnline);
      }
      cancelPendingRaf();
      stream.close();
      if (streamRef.current === stream) {
        streamRef.current = null;
      }
      sseLiveRef.current = false;
    };
  }, [activeTurnId, busy, cancelPendingRaf, commitLiveTurn, id, profileKey, reload, reschedule, setThread, supportsFetchSse]);

  useEffect(() => {
    if (!thread?.busy) return;
    streamRef.current?.syncBusy(thread.busy, activeRole);
  }, [activeRole, thread?.busy]);

  const reconnectStream = useCallback(() => {
    streamRef.current?.reconnectNow();
  }, []);

  useEffect(() => {
    // Abort any in-flight older page request when switching conversations or unmounting.
    void id;
    loadingOlderRef.current = false;
    setLoadingOlder(false);
    setLoadOlderError("");
    highlightLoadsRef.current = { targetId: null, count: 0 };
    return () => {
      olderAbortRef.current?.abort();
      olderAbortRef.current = null;
      loadingOlderRef.current = false;
    };
  }, [id]);

  const loadOlder = useCallback(async (opts?: { force?: boolean }) => {
    const cur = threadRef.current;
    if (!cur || cur.conversation.id !== id) return false;
    if (!cur.has_more || typeof cur.next_before !== "number") return false;
    if (loadingOlderRef.current) return false;
    if (!opts?.force && loadOlderErrorRef.current) return false;

    const beforeCursor = cur.next_before;
    loadingOlderRef.current = true;
    setLoadingOlder(true);
    setLoadOlderError("");
    const ctrl = new AbortController();
    olderAbortRef.current = ctrl;
    try {
      const older = await getThread(id, ctrl.signal, {
        limit: DEFAULT_CHAT_PAGE_LIMIT,
        before: beforeCursor,
      });
      if (ctrl.signal.aborted) return false;
      setThread((latest) => mergeOlderThreadPage(latest, id, older, beforeCursor));
      return true;
    } catch (e) {
      if (!ctrl.signal.aborted) {
        setLoadOlderError((e as Error).message || "이전 대화를 불러오지 못했어요");
      }
      return false;
    } finally {
      if (olderAbortRef.current === ctrl) {
        olderAbortRef.current = null;
        loadingOlderRef.current = false;
        setLoadingOlder(false);
      }
    }
  }, [id, setThread]);

  const retryLoadOlder = useCallback(() => {
    void loadOlder({ force: true });
  }, [loadOlder]);

  // Auto-page backward when a search result points to a message older than the loaded window.
  useEffect(() => {
    if (!highlightMessageId || !thread || thread.conversation.id !== id) return;
    if (highlightLoadsRef.current.targetId !== highlightMessageId) {
      highlightLoadsRef.current = { targetId: highlightMessageId, count: 0 };
    }
    if (thread.messages.some((m) => m.id === highlightMessageId)) return;
    if (!thread.has_more || typeof thread.next_before !== "number") return;
    if (highlightMessageId >= thread.next_before) return;
    if (loadingOlder || loadOlderError) return;
    if (highlightLoadsRef.current.count >= MAX_HIGHLIGHT_LOAD_PAGES) return;
    highlightLoadsRef.current.count += 1;
    void loadOlder();
  }, [highlightMessageId, id, loadOlder, loadOlderError, loadingOlder, thread]);

  const wasBusy = useRef(busy);
  useEffect(() => {
    if (wasBusy.current && !busy) onChanged();
    wasBusy.current = busy;
  }, [busy, onChanged]);
  useReadReceipt(id, thread, onChanged);

  async function act(action: () => Promise<unknown>) {
    try {
      await action();
      setError("");
      return true;
    } catch (e) {
      setError((e as Error).message);
      return false;
    } finally {
      await reload();
      onChanged();
    }
  }

  async function send(text: string, files: Upload[]) {
    setSending({ text, attachments: files.length });
    try {
      return await act(() => sendMessage(id, text, files));
    } finally {
      setSending(null);
    }
  }

  async function setAgent(agent: AgentConf | null) {
    setSavingAgent(true);
    try {
      const res = await setConversationAgent(id, projectId, agent);
      setThread((cur) =>
        cur && cur.conversation.id === res.conversation.id
          ? { ...cur, conversation: { ...cur.conversation, ...res.conversation } }
          : cur,
      );
      setError("");
      onChanged();
      return true;
    } catch (e) {
      setError((e as Error).message);
      return false;
    } finally {
      setSavingAgent(false);
      void reload();
    }
  }

  return {
    thread, busy, compacting, liveTurn, reconnectStream, loadError, error, sending, savingAgent,
    hasMore: Boolean(thread?.has_more),
    loadingOlder,
    loadOlderError,
    loadOlder,
    retryLoadOlder,
    send, setAgent,
    stop: () => act(() => stopConversation(id)),
    reset: () => act(() => resetConversation(projectId, id)),
  };
}
