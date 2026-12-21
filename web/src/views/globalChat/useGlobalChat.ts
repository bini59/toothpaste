import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { evaluateServerCapabilities } from "../../app/capabilities";
import { globalChatHref } from "../../app/navigation";
import { useActiveProfile } from "../../app/profiles";
import { useStreamTopic } from "../../app/stream";
import type { ProjectDraft } from "../../types";
import { createChatTurnStream, createInitialLiveTurn, type ChatTurnStream } from "../chat/chatStream";
import { pollChat } from "../chat/pollChat";
import type { ChatLiveTurn, Draft } from "../chat/types";
import { canonicalDraftKey } from "../onboardDraft";
import {
  createGlobalChat,
  deleteGlobalChat,
  getGlobalConversations,
  getGlobalMessages,
  globalChatStreamUrl,
  renameGlobalChat,
  sendGlobalMessage,
  stopGlobalChat,
} from "./api";
import {
  applyDoneToGlobalThread,
  evaluateDraftAutoOpen,
  resolveDeletedConversationFallback,
  resolveGlobalDraft,
  upsertGlobalConversation,
} from "./helpers";
import type { GlobalChatConversation, GlobalChatMobilePane, GlobalChatThread } from "./types";

const IDLE_DELAY_MS = 10_000;
const BUSY_FALLBACK_DELAY_MS = 2_500;
const LIVE_STREAM_SAFETY_NET_MS = 30_000;

const idleDelay = () => IDLE_DELAY_MS;

function useGlobalResource<T>(
  read: ((signal: AbortSignal) => Promise<T>) | null,
  nextDelay: (value: T | null) => number = idleDelay,
) {
  const [value, setValue] = useState<T | null>(null);
  const [error, setError] = useState("");
  const poll = useRef<ReturnType<typeof pollChat<T>> | null>(null);
  useLayoutEffect(() => {
    if (!read) {
      setValue(null);
      setError("");
      poll.current = null;
      return;
    }
    const current = pollChat(
      read,
      (result) => {
        setValue(result);
        setError("");
      },
      (e) => setError(String(e)),
      nextDelay,
    );
    poll.current = current;
    void current.reload();
    return () => {
      current.dispose();
      poll.current = null;
    };
  }, [read, nextDelay]);
  const reload = useCallback(() => poll.current?.reload(), []);
  const reschedule = useCallback((immediate = false) => poll.current?.reschedule(immediate), []);
  useStreamTopic("chat", reload);
  return { value, setValue, error, reload, reschedule };
}

export function useGlobalChat(routeConvId: string) {
  const profile = useActiveProfile();
  const profileKey = `${profile.id}|${profile.url}|${profile.token}`;
  const supportsFetchSse = evaluateServerCapabilities(profile.meta, {
    isRemote: Boolean(profile.url),
    metaLegacy: Boolean(profile.metaLegacy) || (Boolean(profile.url) && !profile.meta),
  }).supportsFetchSse;

  const listRead = useCallback((signal: AbortSignal) => getGlobalConversations(signal), []);
  const {
    value: conversations,
    setValue: setConversations,
    error: listError,
    reload: reloadList,
  } = useGlobalResource(listRead);
  const conversationsRef = useRef(conversations);
  conversationsRef.current = conversations;

  const [selectedId, setSelectedId] = useState<string>(routeConvId);
  const [creating, setCreating] = useState(false);
  const [actionError, setActionError] = useState("");
  const [sending, setSending] = useState<Draft | null>(null);
  const [liveTurn, setLiveTurn] = useState<ChatLiveTurn | null>(null);
  const [draftOverride, setDraftOverride] = useState<{
    convId: string;
    draft: ProjectDraft;
    baseServerDraftKey: string;
  } | null>(null);
  const [draftPanelOpen, setDraftPanelOpen] = useState(false);
  const [mobilePane, setMobilePane] = useState<GlobalChatMobilePane>("chat");
  const [hasUnreadDraftUpdate, setHasUnreadDraftUpdate] = useState(false);

  // Sync URL sub-route -> selectedId only when routeConvId itself changes externally (e.g. browser back/forward or deep link).
  const prevRouteConvIdRef = useRef(routeConvId);
  const pendingRouteConvIdRef = useRef<string | null>(null);
  const routeConvIdRef = useRef(routeConvId);
  routeConvIdRef.current = routeConvId;

  const commitRouteHash = useCallback((targetId: string, mode: "push" | "replace") => {
    if (typeof location === "undefined") {
      pendingRouteConvIdRef.current = null;
      prevRouteConvIdRef.current = targetId;
      return;
    }
    const nextHash = globalChatHref(targetId || undefined);
    if (routeConvIdRef.current === targetId) {
      pendingRouteConvIdRef.current = null;
      prevRouteConvIdRef.current = targetId;
    } else {
      pendingRouteConvIdRef.current = targetId;
    }
    if (mode === "replace") {
      location.replace(nextHash);
    } else {
      location.hash = nextHash;
    }
  }, []);

  useEffect(() => {
    if (routeConvId === prevRouteConvIdRef.current) return;
    if (pendingRouteConvIdRef.current !== null) {
      // Wait for our own location.hash/replace update to arrive via hashchange.
      if (routeConvId === pendingRouteConvIdRef.current) {
        pendingRouteConvIdRef.current = null;
        prevRouteConvIdRef.current = routeConvId;
      }
      return;
    }
    prevRouteConvIdRef.current = routeConvId;
    if (routeConvId) {
      setSelectedId(routeConvId);
    }
  }, [routeConvId]);

  // Auto-select the latest conversation if none is selected and conversations exist.
  useEffect(() => {
    if (selectedId || !conversations || conversations.length === 0) return;
    const first = conversations[0];
    if (first) {
      setSelectedId(first.id);
    }
  }, [conversations, selectedId]);

  // If the selected conversation was deleted elsewhere, fall back to the newest remaining one.
  useEffect(() => {
    const fallback = resolveDeletedConversationFallback(conversations, selectedId);
    if (fallback === null || fallback === selectedId) return;
    setSelectedId(fallback);
    if (routeConvId === selectedId) {
      commitRouteHash(fallback, "replace");
    }
  }, [commitRouteHash, conversations, routeConvId, selectedId]);

  const sseLiveRef = useRef(false);
  const threadRead = useCallback(
    (signal: AbortSignal) => getGlobalMessages(selectedId, signal),
    [selectedId],
  );
  const threadDelay = useCallback(
    (t: GlobalChatThread | null) =>
      t?.busy ? (sseLiveRef.current ? LIVE_STREAM_SAFETY_NET_MS : BUSY_FALLBACK_DELAY_MS) : IDLE_DELAY_MS,
    [],
  );
  const {
    value: rawThread,
    setValue: setThread,
    error: loadError,
    reload: reloadThread,
    reschedule,
  } = useGlobalResource(selectedId ? threadRead : null, threadDelay);

  // Guard against showing the previous conversation's snapshot while the next one loads.
  const thread = rawThread && rawThread.chat.id === selectedId ? rawThread : null;

  const busy = Boolean(thread?.busy);
  const runningMsg = busy
    ? (thread?.messages.find((m) => m.text === null) ?? thread?.messages.at(-1) ?? null)
    : null;
  const activeTurnId = busy ? (thread?.busy?.turn ?? (runningMsg?.text === null ? runningMsg.id : null)) : null;

  const threadRef = useRef(thread);
  threadRef.current = thread;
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

  const commitLiveTurn = useCallback(
    (next: ChatLiveTurn, coalesce: boolean) => {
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
    },
    [cancelPendingRaf],
  );

  useEffect(() => {
    void profileKey;
    if (!selectedId || !busy || !supportsFetchSse) {
      cancelPendingRaf();
      streamRef.current?.close();
      streamRef.current = null;
      sseLiveRef.current = false;
      setLiveTurn(null);
      reschedule(false);
      return;
    }

    const initial = createInitialLiveTurn(threadRef.current?.busy, "assistant");
    setLiveTurn(initial);

    const stream = createChatTurnStream({
      url: globalChatStreamUrl(selectedId, activeTurnId),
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
        setThread((cur) => applyDoneToGlobalThread(cur, done));
        void reloadThread();
        void reloadList();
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
  }, [
    activeTurnId,
    busy,
    cancelPendingRaf,
    commitLiveTurn,
    profileKey,
    reloadList,
    reloadThread,
    reschedule,
    selectedId,
    setThread,
    supportsFetchSse,
  ]);

  useEffect(() => {
    if (!thread?.busy) return;
    streamRef.current?.syncBusy(thread.busy, "assistant");
  }, [thread?.busy]);

  const reconnectStream = useCallback(() => {
    streamRef.current?.reconnectNow();
  }, []);

  // Derive active project draft for the currently selected conversation.
  // Clear any manual card override as soon as the server sends a newer draft.
  const serverOrExtractedDraft = thread ? resolveGlobalDraft(thread.draft, thread.messages) : null;
  const serverDraftKey = canonicalDraftKey(serverOrExtractedDraft);
  const validOverride =
    draftOverride &&
    draftOverride.convId === selectedId &&
    draftOverride.baseServerDraftKey === serverDraftKey
      ? draftOverride
      : null;
  const activeDraft = validOverride ? validOverride.draft : serverOrExtractedDraft;
  const activeDraftKey = canonicalDraftKey(activeDraft);

  useEffect(() => {
    if (draftOverride && draftOverride.convId === selectedId && draftOverride.baseServerDraftKey !== serverDraftKey) {
      setDraftOverride(null);
    }
  }, [draftOverride, selectedId, serverDraftKey]);

  // Track conversation & draft transitions so we only auto-open on newly produced / updated drafts.
  const seenRef = useRef<{ convId: string | null; draftKey: string }>({ convId: null, draftKey: "" });
  const mobilePaneRef = useRef(mobilePane);
  mobilePaneRef.current = mobilePane;

  useEffect(() => {
    if (!selectedId) {
      seenRef.current = { convId: null, draftKey: "" };
      setDraftPanelOpen(false);
      setHasUnreadDraftUpdate(false);
      setMobilePane("chat");
      return;
    }
    if (!thread) return;

    const prev = seenRef.current;
    const { shouldOpenDesktop, shouldMarkMobileUnread } = evaluateDraftAutoOpen({
      prevConvId: prev.convId,
      nextConvId: selectedId,
      prevDraftKey: prev.draftKey,
      nextDraftKey: activeDraftKey,
    });
    const switchedConv = prev.convId !== selectedId;
    seenRef.current = { convId: selectedId, draftKey: activeDraftKey };

    if (switchedConv) {
      setDraftOverride((cur) => (cur && cur.convId === selectedId ? cur : null));
      setDraftPanelOpen(false);
      setHasUnreadDraftUpdate(false);
      setMobilePane("chat");
    } else if (shouldOpenDesktop || shouldMarkMobileUnread) {
      if (shouldOpenDesktop) setDraftPanelOpen(true);
      if (shouldMarkMobileUnread && mobilePaneRef.current !== "draft") {
        setHasUnreadDraftUpdate(true);
      }
    }
  }, [activeDraftKey, selectedId, thread]);

  const wasBusy = useRef(busy);
  useEffect(() => {
    if (wasBusy.current && !busy) {
      void reloadList();
    }
    wasBusy.current = busy;
  }, [busy, reloadList]);

  const selectConversation = useCallback(
    (id: string) => {
      setActionError("");
      setSelectedId(id);
      commitRouteHash(id, "push");
    },
    [commitRouteHash],
  );

  // Optimistically insert the newly created conversation before selecting it so the deleted-fallback
  // effect does not bounce back to an older item while reloadList() is in flight; reloadList() also
  // aborts any stale GET started prior to creation.
  const applyCreatedConversation = useCallback(
    (created: { id: string; chat: GlobalChatConversation }) => {
      const entry = created.chat.id === created.id ? created.chat : { ...created.chat, id: created.id };
      seenRef.current = { convId: created.id, draftKey: "" };
      setDraftOverride(null);
      setDraftPanelOpen(false);
      setHasUnreadDraftUpdate(false);
      setMobilePane("chat");
      setConversations((cur) => upsertGlobalConversation(cur, entry));
      setSelectedId(created.id);
      commitRouteHash(created.id, "push");
      return reloadList();
    },
    [commitRouteHash, reloadList, setConversations],
  );

  const createConversation = useCallback(async (title?: string): Promise<GlobalChatConversation | null> => {
    setCreating(true);
    setActionError("");
    try {
      const res = await createGlobalChat(title);
      await applyCreatedConversation(res);
      return res.chat;
    } catch (e) {
      setActionError((e as Error).message);
      return null;
    } finally {
      setCreating(false);
    }
  }, [applyCreatedConversation]);

  const send = useCallback(
    async (text: string): Promise<boolean> => {
      const clean = text.trim();
      if (!clean) return false;
      setActionError("");
      setSending({ text: clean, attachments: 0 });
      try {
        let targetId = selectedId;
        if (!targetId) {
          const created = await createGlobalChat();
          targetId = created.id;
          void applyCreatedConversation(created);
        }
        await sendGlobalMessage(targetId, clean);
        await Promise.all([reloadThread(), reloadList()]);
        return true;
      } catch (e) {
        setActionError((e as Error).message);
        return false;
      } finally {
        setSending(null);
      }
    },
    [applyCreatedConversation, reloadList, reloadThread, selectedId],
  );

  const stop = useCallback(async () => {
    if (!selectedId) return;
    setActionError("");
    try {
      await stopGlobalChat(selectedId);
    } catch (e) {
      setActionError((e as Error).message);
    } finally {
      await Promise.all([reloadThread(), reloadList()]);
    }
  }, [reloadList, reloadThread, selectedId]);

  const rename = useCallback(
    async (id: string, title: string): Promise<boolean> => {
      const clean = title.trim();
      if (!clean) return false;
      setActionError("");
      try {
        await renameGlobalChat(id, clean);
        await Promise.all([reloadList(), id === selectedId ? reloadThread() : Promise.resolve()]);
        return true;
      } catch (e) {
        setActionError((e as Error).message);
        return false;
      }
    },
    [reloadList, reloadThread, selectedId],
  );

  const remove = useCallback(
    async (id: string): Promise<boolean> => {
      setActionError("");
      try {
        await deleteGlobalChat(id);
        const remaining = conversationsRef.current
          ? conversationsRef.current.filter((c) => c.id !== id)
          : null;
        setConversations((cur) => (cur ? cur.filter((c) => c.id !== id) : cur));
        if (id === selectedId) {
          const fallback = remaining?.[0]?.id ?? "";
          setSelectedId(fallback);
          setDraftOverride(null);
          setDraftPanelOpen(false);
          setHasUnreadDraftUpdate(false);
          setMobilePane("chat");
          commitRouteHash(fallback, "replace");
        }
        await reloadList();
        return true;
      } catch (e) {
        setActionError((e as Error).message);
        return false;
      }
    },
    [commitRouteHash, reloadList, selectedId, setConversations],
  );

  const openDraftPanel = useCallback(
    (draft?: ProjectDraft) => {
      if (draft && selectedId) {
        setDraftOverride({ convId: selectedId, draft, baseServerDraftKey: serverDraftKey });
      }
      setDraftPanelOpen(true);
      setMobilePane("draft");
      setHasUnreadDraftUpdate(false);
    },
    [selectedId, serverDraftKey],
  );

  const closeDraftPanel = useCallback(() => {
    setDraftPanelOpen(false);
    setMobilePane("chat");
    setHasUnreadDraftUpdate(false);
  }, []);

  const selectMobilePane = useCallback((pane: GlobalChatMobilePane) => {
    setMobilePane(pane);
    if (pane === "draft") {
      setHasUnreadDraftUpdate(false);
      setDraftPanelOpen(true);
    }
  }, []);

  return {
    conversations,
    listError,
    selectedId,
    thread,
    busy,
    liveTurn,
    reconnectStream,
    loadError,
    actionError,
    creating,
    sending,
    activeDraft,
    activeDraftKey,
    draftPanelOpen,
    mobilePane,
    hasUnreadDraftUpdate,
    selectConversation,
    createConversation,
    send,
    stop,
    rename,
    remove,
    openDraftPanel,
    closeDraftPanel,
    selectMobilePane,
  };
}
