import { createProfileEventSource } from "../../app/sse";
import { reconnectDelayMs, type StreamEvent, type StreamSource } from "../../app/stream";
import type {
  ChatBusy,
  ChatLiveTurn,
  ChatMessage,
  ChatStreamDoneEvent,
  ChatStreamPhase,
  ChatStreamTool,
  ChatThread,
  ChatToolStatus,
} from "./types";

/** @testonly */
export const CHAT_STREAM_TEXT_LIMIT = 200_000;
/** @testonly */
export const CHAT_STREAM_LOG_LIMIT = 4_000;
/** @testonly */
export const CHAT_STREAM_MAX_TOOLS = 100;
const CHAT_STREAM_RETRY_BASE_MS = 1_000;
const CHAT_STREAM_RETRY_MAX_MS = 15_000;
const CHAT_STREAM_FALLBACK_AFTER = 2;

const VALID_TOOL_STATUS = new Set<ChatToolStatus>(["running", "completed", "failed"]);
const VALID_PHASES = new Set<ChatStreamPhase>(["thinking", "working", "compacting", "error"]);
const VALID_DONE_STATUS = new Set<ChatStreamDoneEvent["status"]>(["completed", "failed", "stopped", "deleted", "idle"]);

function trimTail(text: string, limit: number): string {
  return text.length <= limit ? text : text.slice(-limit);
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function normalizeTools(raw: unknown): ChatStreamTool[] {
  if (!Array.isArray(raw)) return [];
  let tools: ChatStreamTool[] = [];
  for (const item of raw) {
    if (!isRecord(item)) continue;
    const id = typeof item.id === "string" ? item.id : "";
    const status = typeof item.status === "string" && VALID_TOOL_STATUS.has(item.status as ChatToolStatus)
      ? (item.status as ChatToolStatus)
      : null;
    if (!id || !status) continue;
    tools = upsertTool(tools, {
      id,
      name: typeof item.name === "string" && item.name ? item.name : "tool",
      status,
      summary: typeof item.summary === "string" ? item.summary : "",
    });
  }
  return tools;
}

/** Seed initial live turn state from a /api/chat/messages busy snapshot. */
export function createInitialLiveTurn(
  busy?: ChatBusy | null,
  role?: "assistant" | "compaction" | null,
): ChatLiveTurn {
  return {
    turn: typeof busy?.turn === "number" ? busy.turn : null,
    role: role ?? null,
    agent: null,
    since: busy?.since ?? null,
    text: typeof busy?.text === "string" ? trimTail(busy.text, CHAT_STREAM_TEXT_LIMIT) : "",
    tools: normalizeTools(busy?.tools),
    log: typeof busy?.log === "string" ? trimTail(busy.log, CHAT_STREAM_LOG_LIMIT) : "",
    status: role === "compaction" ? { phase: "compacting", detail: "" } : null,
    connection: "connecting",
    retryCount: 0,
  };
}

/** Merge or append a tool status entry, matching backend TurnStreamReader._upsert_tool semantics. */
function upsertTool(tools: ChatStreamTool[], incoming: ChatStreamTool): ChatStreamTool[] {
  const idx = tools.findIndex((t) => t.id === incoming.id);
  if (idx >= 0) {
    const existing = tools[idx];
    if (existing) {
      const merged: ChatStreamTool = {
        id: existing.id,
        name: incoming.name || existing.name,
        status: incoming.status,
        summary: incoming.summary || existing.summary,
      };
      if (
        merged.name === existing.name &&
        merged.status === existing.status &&
        merged.summary === existing.summary
      ) {
        return tools;
      }
      const next = tools.slice();
      next[idx] = merged;
      return next;
    }
  }
  const entry: ChatStreamTool = {
    id: incoming.id,
    name: incoming.name || "tool",
    status: incoming.status,
    summary: incoming.summary || "",
  };
  const next = [...tools, entry];
  return next.length > CHAT_STREAM_MAX_TOOLS ? next.slice(-CHAT_STREAM_MAX_TOOLS) : next;
}

/** Reduce an incoming SSE event payload into the current ChatLiveTurn state. */
/** @testonly */
export function applyStreamEvent(state: ChatLiveTurn, eventName: string, payload: unknown): ChatLiveTurn {
  if (!isRecord(payload)) return state;
  if (
    eventName !== "ready" &&
    state.turn !== null &&
    typeof payload.turn === "number" &&
    payload.turn !== state.turn
  ) {
    return state;
  }

  if (eventName === "ready") {
    const role = payload.role === "assistant" || payload.role === "compaction" ? payload.role : state.role;
    const turn = typeof payload.turn === "number" ? payload.turn : state.turn;
    const agent = typeof payload.agent === "string" ? payload.agent : payload.agent === null ? null : state.agent;
    const since = typeof payload.since === "string" ? payload.since : payload.since === null ? null : state.since;
    const text = typeof payload.text === "string" ? trimTail(payload.text, CHAT_STREAM_TEXT_LIMIT) : "";
    const tools = normalizeTools(payload.tools);
    const log = typeof payload.log === "string" ? trimTail(payload.log, CHAT_STREAM_LOG_LIMIT) : "";
    return {
      turn,
      role,
      agent,
      since,
      text,
      tools,
      log,
      status: role === "compaction" ? { phase: "compacting", detail: "" } : null,
      connection: "live",
      retryCount: 0,
    };
  }

  if (eventName === "delta") {
    const chunk = typeof payload.text === "string" ? payload.text : "";
    if (!chunk) return state;
    const clearStatus = state.status?.phase === "thinking" || state.status?.phase === "working";
    return {
      ...state,
      text: trimTail(state.text + chunk, CHAT_STREAM_TEXT_LIMIT),
      status: clearStatus ? null : state.status,
    };
  }

  if (eventName === "tool") {
    const id = typeof payload.id === "string" ? payload.id : "";
    const status = typeof payload.status === "string" && VALID_TOOL_STATUS.has(payload.status as ChatToolStatus)
      ? (payload.status as ChatToolStatus)
      : null;
    if (!id || !status) return state;
    const name = typeof payload.name === "string" ? payload.name : "";
    const summary = typeof payload.summary === "string" ? payload.summary : "";
    const nextTools = upsertTool(state.tools, { id, name, status, summary });
    const clearThinking = state.status?.phase === "thinking" && status === "running";
    if (nextTools === state.tools && !clearThinking) return state;
    return {
      ...state,
      tools: nextTools,
      status: clearThinking ? null : state.status,
    };
  }

  if (eventName === "status") {
    const phase = typeof payload.phase === "string" && VALID_PHASES.has(payload.phase as ChatStreamPhase)
      ? (payload.phase as ChatStreamPhase)
      : null;
    if (!phase) return state;
    const detail = typeof payload.detail === "string" ? payload.detail : "";
    if (state.status?.phase === phase && state.status.detail === detail) return state;
    return {
      ...state,
      status: { phase, detail },
    };
  }

  if (eventName === "log") {
    const chunk = typeof payload.text === "string" ? payload.text : "";
    if (!chunk) return state;
    return {
      ...state,
      log: trimTail(state.log + chunk, CHAT_STREAM_LOG_LIMIT),
    };
  }

  return state;
}

/** Merge a polled thread.busy snapshot when SSE is not actively live. */
/** @testonly */
export function applyBusySnapshot(
  state: ChatLiveTurn,
  busy: ChatBusy | null,
  role?: "assistant" | "compaction" | null,
): ChatLiveTurn {
  if (!busy || state.connection === "live") return state;
  if (state.turn !== null && typeof busy.turn === "number" && busy.turn !== state.turn) {
    return state;
  }

  const nextTurn = typeof busy.turn === "number" ? busy.turn : state.turn;
  const nextRole = role ?? state.role;
  const nextSince = busy.since || state.since;
  const nextText = typeof busy.text === "string" && busy.text.length >= state.text.length
    ? trimTail(busy.text, CHAT_STREAM_TEXT_LIMIT)
    : state.text;
  let nextTools = state.tools;
  if (Array.isArray(busy.tools)) {
    for (const item of normalizeTools(busy.tools)) {
      nextTools = upsertTool(nextTools, item);
    }
  }
  const nextLog = typeof busy.log === "string" && busy.log.length >= state.log.length
    ? trimTail(busy.log, CHAT_STREAM_LOG_LIMIT)
    : state.log;
  const nextStatus = nextRole === "compaction" && !state.status ? { phase: "compacting" as const, detail: "" } : state.status;

  if (
    nextTurn === state.turn &&
    nextRole === state.role &&
    nextSince === state.since &&
    nextText === state.text &&
    nextTools === state.tools &&
    nextLog === state.log &&
    nextStatus === state.status
  ) {
    return state;
  }

  return {
    ...state,
    turn: nextTurn,
    role: nextRole,
    since: nextSince,
    text: nextText,
    tools: nextTools,
    log: nextLog,
    status: nextStatus,
  };
}

function parseDoneEvent(raw: string): ChatStreamDoneEvent | null {
  let parsed: unknown;
  try {
    parsed = JSON.parse(raw);
  } catch {
    return null;
  }
  if (!isRecord(parsed)) return null;
  const conversation_id =
    typeof parsed.conversation_id === "string"
      ? parsed.conversation_id
      : typeof parsed.thread_id === "string"
        ? parsed.thread_id
        : "";
  const status = typeof parsed.status === "string" && VALID_DONE_STATUS.has(parsed.status as ChatStreamDoneEvent["status"])
    ? (parsed.status as ChatStreamDoneEvent["status"])
    : null;
  if (!conversation_id || !status) return null;
  const turn = typeof parsed.turn === "number" ? parsed.turn : typeof parsed.message_id === "number" ? parsed.message_id : null;
  const failed = Boolean(parsed.failed);
  const message = isRecord(parsed.message) && typeof parsed.message.id === "number"
    ? (parsed.message as unknown as ChatMessage)
    : null;
  const messages = Array.isArray(parsed.messages)
    ? (parsed.messages.filter((m) => isRecord(m) && typeof m.id === "number") as unknown as ChatMessage[])
    : undefined;
  const hasDraft = Object.hasOwn(parsed, "draft");
  return {
    conversation_id,
    turn,
    status,
    failed,
    message,
    ...(messages ? { messages } : {}),
    ...(hasDraft ? { draft: parsed.draft } : {}),
  };
}

/** Apply a terminal SSE done event to the cached ChatThread snapshot. */
export function applyDoneToThread(thread: ChatThread | null, done: ChatStreamDoneEvent): ChatThread | null {
  if (!thread || done.conversation_id !== thread.conversation.id) return thread;

  if (done.message) {
    const msg = done.message;
    const idx = thread.messages.findIndex((m) => m.id === msg.id);
    const messages = idx >= 0
      ? thread.messages.map((m, i) => (i === idx ? msg : m))
      : [...thread.messages, msg];
    const conversation = msg.finished_at
      ? { ...thread.conversation, updated_at: msg.finished_at }
      : thread.conversation;
    return {
      ...thread,
      conversation,
      messages,
      busy: null,
    };
  }

  if (
    done.status === "idle" ||
    done.status === "completed" ||
    done.status === "failed" ||
    done.status === "stopped" ||
    done.status === "deleted"
  ) {
    if (thread.busy === null) return thread;
    return {
      ...thread,
      busy: null,
    };
  }

  return thread;
}

interface ChatTurnStreamMeta {
  event: string;
  wasLive: boolean;
}

export interface ChatTurnStreamOptions {
  url: string;
  initial: ChatLiveTurn;
  createEventSource?: (url: string) => StreamSource;
  setTimer?: (fn: () => void, ms: number) => ReturnType<typeof setTimeout>;
  clearTimer?: (id: ReturnType<typeof setTimeout>) => void;
  baseRetryMs?: number;
  maxRetryMs?: number;
  onState: (state: ChatLiveTurn, meta: ChatTurnStreamMeta) => void;
  onDone: (done: ChatStreamDoneEvent) => void;
  onMessages?: (messages: ChatMessage[]) => void;
}

export interface ChatTurnStream {
  getState: () => ChatLiveTurn;
  syncBusy: (busy: ChatBusy | null, role?: "assistant" | "compaction" | null) => void;
  reconnectNow: () => void;
  close: () => void;
}

/** Manage a per-turn SSE subscription with exponential-backoff reconnect and polling fallback. */
export function createChatTurnStream(opts: ChatTurnStreamOptions): ChatTurnStream {
  const {
    url,
    initial,
    createEventSource,
    setTimer = (fn, ms) => setTimeout(fn, ms),
    clearTimer = (id) => clearTimeout(id),
    baseRetryMs = CHAT_STREAM_RETRY_BASE_MS,
    maxRetryMs = CHAT_STREAM_RETRY_MAX_MS,
    onState,
    onDone,
    onMessages,
  } = opts;

  let state = initial;
  let closed = false;
  let finished = false;
  let attempt = 0;
  let source: StreamSource | null = null;
  let retryTimer: ReturnType<typeof setTimeout> | null = null;

  if (!createEventSource && typeof EventSource === "undefined" && typeof fetch === "undefined") {
    state = { ...state, connection: "fallback", retryCount: 0 };
    onState(state, { event: "fallback", wasLive: false });
    return {
      getState: () => state,
      syncBusy: (busy, role) => {
        const next = applyBusySnapshot(state, busy, role);
        if (next !== state) {
          state = next;
          onState(state, { event: "poll", wasLive: false });
        }
      },
      reconnectNow: () => {},
      close: () => {
        closed = true;
      },
    };
  }

  const openSource = createEventSource ?? ((target: string) => createProfileEventSource(target));

  const clearRetry = () => {
    if (retryTimer === null) return;
    clearTimer(retryTimer);
    retryTimer = null;
  };

  const handlePayloadEvent = (eventName: string, event: StreamEvent, es: StreamSource) => {
    if (closed || finished || source !== es) return;
    let parsed: unknown;
    try {
      parsed = JSON.parse(String(event.data ?? "{}"));
    } catch {
      return;
    }
    const wasLive = state.connection === "live";
    if (eventName === "ready") {
      attempt = 0;
      if (onMessages && isRecord(parsed) && Array.isArray(parsed.messages)) {
        const msgs = parsed.messages.filter((m) => isRecord(m) && typeof m.id === "number") as unknown as ChatMessage[];
        onMessages(msgs);
      }
    }
    const next = applyStreamEvent(state, eventName, parsed);
    if (next !== state || eventName === "ready") {
      state = next;
      onState(state, { event: eventName, wasLive });
    }
  };

  const connect = () => {
    if (closed || finished || source !== null) return;
    clearRetry();
    const es = openSource(url);
    source = es;

    for (const evName of ["ready", "delta", "tool", "status", "log"] as const) {
      es.addEventListener(evName, (event) => handlePayloadEvent(evName, event, es));
    }

    es.addEventListener("done", (event) => {
      if (closed || finished || source !== es) return;
      finished = true;
      clearRetry();
      source = null;
      es.close();
      const parsed = parseDoneEvent(String(event.data ?? "{}"));
      if (parsed) onDone(parsed);
    });

    es.addEventListener("error", () => {
      if (closed || finished || source !== es) return;
      const wasLive = state.connection === "live";
      source = null;
      es.close();
      attempt += 1;
      const connection = attempt >= CHAT_STREAM_FALLBACK_AFTER ? "fallback" : "reconnecting";
      state = { ...state, connection, retryCount: attempt };
      onState(state, { event: "error", wasLive });
      const delay = reconnectDelayMs(attempt - 1, baseRetryMs, maxRetryMs);
      clearRetry();
      retryTimer = setTimer(() => {
        retryTimer = null;
        connect();
      }, delay);
    });
  };

  connect();

  return {
    getState: () => state,
    syncBusy: (busy, role) => {
      if (closed || finished) return;
      const next = applyBusySnapshot(state, busy, role);
      if (next !== state) {
        state = next;
        onState(state, { event: "poll", wasLive: false });
      }
    },
    reconnectNow: () => {
      if (closed || finished || source !== null) return;
      clearRetry();
      if (state.connection !== "connecting") {
        state = { ...state, connection: "connecting" };
        onState(state, { event: "connecting", wasLive: false });
      }
      connect();
    },
    close: () => {
      if (closed) return;
      closed = true;
      clearRetry();
      if (source) {
        source.close();
        source = null;
      }
    },
  };
}
