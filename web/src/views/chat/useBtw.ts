import { useCallback, useEffect, useRef, useState } from "react";
import { btwDelete, btwPromote, btwSend, btwStop, btwStreamUrl } from "./api";
import { createChatTurnStream, createInitialLiveTurn, type ChatTurnStream } from "./chatStream";
import type { BtwMode, ChatLiveTurn, ChatMessage, Draft, Upload } from "./types";

interface BtwPromotedState {
  truncated: boolean;
}

export interface BtwController {
  open: boolean;
  threadId: string | null;
  mode: BtwMode | null;
  reason: string;
  messages: ChatMessage[];
  running: boolean;
  sending: Draft | null;
  liveTurn: ChatLiveTurn | null;
  error: string;
  promotingId: number | null;
  promoted: Record<number, BtwPromotedState>;
  openPanel: (initialQuestion?: string) => Promise<boolean>;
  close: () => void;
  send: (text: string, files: Upload[]) => Promise<boolean>;
  stop: () => Promise<void>;
  promote: (messageId: number) => Promise<void>;
  reconnectStream: () => void;
}

/**
 * Independent ephemeral /btw side-panel controller.
 * Keeps its own thread, SSE stream, stop, promote-to-memory, and cleanup lifecycle
 * completely isolated from the main project timeline.
 */
export function useBtw(projectId: string, onMemoryUpdated?: () => void): BtwController {
  const [open, setOpen] = useState(false);
  const [threadId, setThreadId] = useState<string | null>(null);
  const [mode, setMode] = useState<BtwMode | null>(null);
  const [reason, setReason] = useState("");
  const [messages, setMessages] = useState<ChatMessage[]>([]);
  const [running, setRunning] = useState(false);
  const [sending, setSending] = useState<Draft | null>(null);
  const [liveTurn, setLiveTurn] = useState<ChatLiveTurn | null>(null);
  const [error, setError] = useState("");
  const [promotingId, setPromotingId] = useState<number | null>(null);
  const [promoted, setPromoted] = useState<Record<number, BtwPromotedState>>({});

  const threadIdRef = useRef<string | null>(null);
  threadIdRef.current = threadId;
  const busyRef = useRef(false);
  const sessionGenRef = useRef(0);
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

  const closeStream = useCallback(() => {
    cancelPendingRaf();
    streamRef.current?.close();
    streamRef.current = null;
  }, [cancelPendingRaf]);

  const startStream = useCallback(
    (tid: string, messageId: number, gen: number) => {
      closeStream();
      const initial = createInitialLiveTurn(
        { since: new Date().toISOString(), log: "", turn: messageId },
        "assistant",
      );
      setLiveTurn(initial);

      const stream = createChatTurnStream({
        url: btwStreamUrl(tid, messageId),
        initial,
        onMessages: (msgs) => {
          if (sessionGenRef.current !== gen) return;
          setMessages(msgs);
        },
        onState: (next, { event }) => {
          if (sessionGenRef.current !== gen) return;
          commitLiveTurn(next, event === "delta" || event === "log");
        },
        onDone: (done) => {
          if (sessionGenRef.current !== gen) return;
          cancelPendingRaf();
          streamRef.current = null;
          busyRef.current = false;
          setLiveTurn(null);
          setRunning(false);
          if (done.messages) {
            setMessages(done.messages);
          } else if (done.message) {
            const msg = done.message;
            setMessages((cur) => {
              const idx = cur.findIndex((m) => m.id === msg.id);
              return idx >= 0 ? cur.map((m, i) => (i === idx ? msg : m)) : [...cur, msg];
            });
          }
        },
      });
      streamRef.current = stream;
    },
    [cancelPendingRaf, closeStream, commitLiveTurn],
  );

  const cleanupThread = useCallback(() => {
    sessionGenRef.current += 1;
    busyRef.current = false;
    closeStream();
    const tid = threadIdRef.current;
    threadIdRef.current = null;
    if (tid) {
      void btwDelete(tid).catch(() => {});
    }
  }, [closeStream]);

  const close = useCallback(() => {
    cleanupThread();
    setOpen(false);
    setThreadId(null);
    setMode(null);
    setReason("");
    setMessages([]);
    setRunning(false);
    setSending(null);
    setLiveTurn(null);
    setError("");
    setPromotingId(null);
    setPromoted({});
  }, [cleanupThread]);

  // Cleanup ephemeral thread when switching project or unmounting.
  useEffect(() => {
    void projectId;
    return () => {
      cleanupThread();
    };
  }, [projectId, cleanupThread]);

  const send = useCallback(
    async (text: string, files: Upload[]): Promise<boolean> => {
      if (busyRef.current) {
        setError("이전 /btw 답변이 끝난 뒤 다시 질문해 주세요.");
        return false;
      }
      const gen = sessionGenRef.current;
      busyRef.current = true;
      setSending({ text, attachments: files.length });
      setError("");
      try {
        const res = await btwSend(projectId, text, threadIdRef.current, files);
        if (sessionGenRef.current !== gen) {
          // Panel was closed while btwSend was in flight; clean up immediately.
          void btwDelete(res.thread_id).catch(() => {});
          return false;
        }
        threadIdRef.current = res.thread_id;
        setThreadId(res.thread_id);
        setMode(res.mode);
        setReason(res.reason);
        setRunning(true);
        // Optimistically populate user + pending assistant bubbles until SSE ready arrives.
        const nowIso = new Date().toISOString();
        setMessages((cur) => {
          if (cur.some((m) => m.id === res.message_id)) return cur;
          const userId = res.message_id > 1 ? res.message_id - 1 : -Date.now();
          const userMsg: ChatMessage = {
            id: userId,
            role: "user",
            text,
            ts: nowIso,
            failed: false,
            finished_at: nowIso,
            agent: null,
            attachments: [],
          };
          const assistantMsg: ChatMessage = {
            id: res.message_id,
            role: "assistant",
            text: null,
            ts: nowIso,
            failed: false,
            finished_at: null,
            agent: null,
            attachments: [],
          };
          return [...cur, userMsg, assistantMsg];
        });
        startStream(res.thread_id, res.message_id, gen);
        return true;
      } catch (e) {
        if (sessionGenRef.current === gen) {
          busyRef.current = false;
          setError((e as Error).message);
        }
        return false;
      } finally {
        if (sessionGenRef.current === gen) {
          setSending(null);
        }
      }
    },
    [projectId, startStream],
  );

  const openPanel = useCallback(
    async (initialQuestion?: string): Promise<boolean> => {
      setOpen(true);
      const q = initialQuestion?.trim() ?? "";
      if (!q) return true;
      return send(q, []);
    },
    [send],
  );

  const stop = useCallback(async () => {
    const tid = threadIdRef.current;
    if (!tid) return;
    const gen = sessionGenRef.current;
    setError("");
    try {
      await btwStop(tid);
    } catch (e) {
      if (sessionGenRef.current === gen) {
        setError((e as Error).message);
      }
    }
  }, []);

  const promote = useCallback(
    async (messageId: number) => {
      const tid = threadIdRef.current;
      if (!tid) return;
      const gen = sessionGenRef.current;
      setPromotingId(messageId);
      setError("");
      try {
        const res = await btwPromote({ threadId: tid, messageId, project: projectId, mode: "append" });
        if (sessionGenRef.current !== gen) return;
        setPromoted((cur) => ({ ...cur, [messageId]: { truncated: res.truncated } }));
        onMemoryUpdated?.();
      } catch (e) {
        if (sessionGenRef.current === gen) {
          setError((e as Error).message);
        }
      } finally {
        if (sessionGenRef.current === gen) {
          setPromotingId((cur) => (cur === messageId ? null : cur));
        }
      }
    },
    [onMemoryUpdated, projectId],
  );

  const reconnectStream = useCallback(() => {
    streamRef.current?.reconnectNow();
  }, []);

  return {
    open,
    threadId,
    mode,
    reason,
    messages,
    running,
    sending,
    liveTurn,
    error,
    promotingId,
    promoted,
    openPanel,
    close,
    send,
    stop,
    promote,
    reconnectStream,
  };
}
