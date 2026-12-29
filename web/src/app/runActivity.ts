import { useEffect, useRef, useState } from "react";
import { getJson } from "../api";
import type { RunTool, RunToolStatus, RunsActivityMap, Stage } from "../types";
import { createProfileEventSource } from "./sse";
import { reconnectDelayMs } from "./stream";

export const ACTIVE_RUN_STAGES: readonly Stage[] = ["dispatched", "in_progress"];
const RUN_ACTIVITY_POLL_MS = 3_000;
const RUN_STREAM_TEXT_LIMIT = 200_000;
const RUN_STREAM_LOG_LIMIT = 4_000;
const RUN_STREAM_MAX_TOOLS = 100;

const RUN_STREAM_RETRY_BASE_MS = 1_000;
const RUN_STREAM_RETRY_MAX_MS = 15_000;
const VALID_TOOL_STATUS = new Set<RunToolStatus>(["running", "completed", "failed"]);

type RunStreamConnection = "connecting" | "live" | "reconnecting" | "closed";

export interface RunStreamState {
  runId: number;
  running: boolean;
  state: string | null;
  exitCode: number | null;
  agent: string;
  model: string | null;
  startedAt: number | null;
  lastEventAt: number | null;
  totalToolCalls: number;
  text: string;
  tools: RunTool[];
  log: string;
  phase: string | null;
  phaseDetail: string;
  connection: RunStreamConnection;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function trimTail(text: string, limit: number): string {
  return text.length <= limit ? text : text.slice(-limit);
}

function toNumberOrNull(value: unknown): number | null {
  return typeof value === "number" && Number.isFinite(value) ? value : null;
}

function upsertRunTool(tools: RunTool[], incoming: RunTool): { tools: RunTool[]; added: boolean } {
  const idx = tools.findIndex((t) => t.id === incoming.id);
  if (idx >= 0) {
    const existing = tools[idx];
    if (existing) {
      const merged: RunTool = {
        id: existing.id,
        name: incoming.name || existing.name,
        status: incoming.status,
        summary: incoming.summary || existing.summary,
        started_at: incoming.started_at ?? existing.started_at ?? null,
        finished_at: incoming.finished_at ?? existing.finished_at ?? null,
      };
      const next = tools.slice();
      next[idx] = merged;
      return { tools: next, added: false };
    }
  }
  const next = [...tools, incoming];
  return {
    tools: next.length > RUN_STREAM_MAX_TOOLS ? next.slice(-RUN_STREAM_MAX_TOOLS) : next,
    added: true,
  };
}

function normalizeRunTools(raw: unknown): RunTool[] {
  if (!Array.isArray(raw)) return [];
  let tools: RunTool[] = [];
  for (const item of raw) {
    if (!isRecord(item)) continue;
    const id = typeof item.id === "string" ? item.id : "";
    const status =
      typeof item.status === "string" && VALID_TOOL_STATUS.has(item.status as RunToolStatus)
        ? (item.status as RunToolStatus)
        : null;
    if (!id || !status) continue;
    tools = upsertRunTool(tools, {
      id,
      name: typeof item.name === "string" && item.name ? item.name : "tool",
      status,
      summary: typeof item.summary === "string" ? item.summary : "",
      started_at: toNumberOrNull(item.started_at),
      finished_at: toNumberOrNull(item.finished_at),
    }).tools;
  }
  return tools;
}

/** @testonly */
export function runStreamUrl(runId: number): string {
  return `/api/runs/stream?run_id=${encodeURIComponent(String(runId))}`;
}

export function liveRunStreamKey(
  runId: number,
  terminal?: string | null,
  blockReason?: string | null,
): string {
  return `${runId}:${terminal ?? ""}:${blockReason === "paused" ? "paused" : "live"}`;
}

export function formatAgentLabel(agent?: string | null, model?: string | null): string {
  const parts = [agent?.trim(), model?.trim()].filter((x): x is string => Boolean(x));
  return parts.length ? parts.join(" · ") : "에이전트";
}

export function formatElapsed(startedAt?: number | string | null, nowMs = Date.now()): string {
  if (startedAt == null) return "";
  const startMs = typeof startedAt === "number" ? startedAt * 1000 : new Date(startedAt).getTime();
  if (!Number.isFinite(startMs)) return "";
  const totalSec = Math.max(0, Math.floor((nowMs - startMs) / 1000));
  const h = Math.floor(totalSec / 3600);
  const m = Math.floor((totalSec % 3600) / 60);
  const s = totalSec % 60;
  if (h > 0) return `${h}시간 ${m}분`;
  if (m > 0) return `${m}분 ${s}초`;
  return `${s}초`;
}

export function formatRelativeSeconds(tsSec?: number | null, nowMs = Date.now()): string {
  if (tsSec == null || !Number.isFinite(tsSec)) return "대기 중";
  const diffSec = Math.max(0, Math.floor(nowMs / 1000 - tsSec));
  if (diffSec < 60) return `${diffSec}초 전`;
  const diffMin = Math.floor(diffSec / 60);
  if (diffMin < 60) return `${diffMin}분 전`;
  return `${Math.floor(diffMin / 60)}시간 전`;
}

/** @testonly */
export function createInitialRunStreamState(runId: number): RunStreamState {
  return {
    runId,
    running: true,
    state: null,
    exitCode: null,
    agent: "",
    model: null,
    startedAt: null,
    lastEventAt: null,
    totalToolCalls: 0,
    text: "",
    tools: [],
    log: "",
    phase: null,
    phaseDetail: "",
    connection: "connecting",
  };
}

/** Pure reducer for /api/runs/stream SSE events.
 * @testonly */
export function applyRunStreamEvent(
  prev: RunStreamState,
  eventName: string,
  payload: unknown,
): RunStreamState {
  if (!isRecord(payload)) return prev;
  if (typeof payload.run_id === "number" && payload.run_id !== prev.runId) return prev;

  if (eventName === "snapshot") {
    const tools = normalizeRunTools(payload.tools);
    const totalToolCalls =
      typeof payload.total_tool_calls === "number" && Number.isFinite(payload.total_tool_calls)
        ? Math.max(0, Math.floor(payload.total_tool_calls))
        : tools.length;
    return {
      runId: prev.runId,
      running: typeof payload.running === "boolean" ? payload.running : prev.running,
      state: prev.state,
      exitCode: prev.exitCode,
      agent: typeof payload.agent === "string" ? payload.agent : prev.agent,
      model: typeof payload.model === "string" ? payload.model : payload.model === null ? null : prev.model,
      startedAt: toNumberOrNull(payload.started_at) ?? prev.startedAt,
      lastEventAt: toNumberOrNull(payload.last_event_at),
      totalToolCalls,
      text: typeof payload.text === "string" ? trimTail(payload.text, RUN_STREAM_TEXT_LIMIT) : "",
      tools,
      log: typeof payload.log === "string" ? trimTail(payload.log, RUN_STREAM_LOG_LIMIT) : "",
      phase: null,
      phaseDetail: "",
      connection: "live",
    };
  }

  const lastEventAt = toNumberOrNull(payload.last_event_at) ?? prev.lastEventAt;

  if (eventName === "delta") {
    const chunk = typeof payload.text === "string" ? payload.text : "";
    if (!chunk) return prev;
    return {
      ...prev,
      text: trimTail(prev.text + chunk, RUN_STREAM_TEXT_LIMIT),
      lastEventAt,
      phase: prev.phase === "thinking" || prev.phase === "working" ? null : prev.phase,
    };
  }

  if (eventName === "tool") {
    const id = typeof payload.id === "string" ? payload.id : "";
    const status =
      typeof payload.status === "string" && VALID_TOOL_STATUS.has(payload.status as RunToolStatus)
        ? (payload.status as RunToolStatus)
        : null;
    if (!id || !status) return prev;
    const { tools, added } = upsertRunTool(prev.tools, {
      id,
      name: typeof payload.name === "string" && payload.name ? payload.name : "tool",
      status,
      summary: typeof payload.summary === "string" ? payload.summary : "",
      started_at: toNumberOrNull(payload.started_at),
      finished_at: toNumberOrNull(payload.finished_at),
    });
    const serverTotal = toNumberOrNull(payload.total_tool_calls);
    const totalToolCalls =
      serverTotal !== null ? Math.max(prev.totalToolCalls, Math.floor(serverTotal)) : prev.totalToolCalls + (added ? 1 : 0);
    return { ...prev, tools, totalToolCalls, lastEventAt };
  }

  if (eventName === "log") {
    const chunk = typeof payload.text === "string" ? payload.text : "";
    if (!chunk) return prev;
    return {
      ...prev,
      log: trimTail(prev.log + chunk, RUN_STREAM_LOG_LIMIT),
      lastEventAt,
    };
  }

  if (eventName === "status") {
    const phase = typeof payload.phase === "string" ? payload.phase : null;
    const phaseDetail = typeof payload.detail === "string" ? payload.detail : "";
    return { ...prev, phase, phaseDetail, lastEventAt };
  }

  if (eventName === "done") {
    return {
      ...prev,
      running: false,
      state: typeof payload.state === "string" ? payload.state : prev.state,
      exitCode: typeof payload.exit_code === "number" ? payload.exit_code : null,
      connection: "closed",
    };
  }

  return prev;
}

/** Poll /api/runs/activity every 3s only while enabled (active dispatched/in_progress runs exist). */
export function useRunsActivity(enabled: boolean): RunsActivityMap | null {
  const [data, setData] = useState<RunsActivityMap | null>(null);

  useEffect(() => {
    if (!enabled) {
      setData(null);
      return;
    }
    let cancelled = false;
    let controller: AbortController | null = null;

    const load = () => {
      if (typeof document !== "undefined" && document.hidden) return;
      controller?.abort();
      const ctrl = new AbortController();
      controller = ctrl;
      getJson<RunsActivityMap>("/api/runs/activity", ctrl.signal)
        .then((next) => {
          if (!cancelled) setData(next);
        })
        .catch(() => {
          // Keep the last snapshot until the next poll succeeds.
        });
    };

    load();
    const id = setInterval(load, RUN_ACTIVITY_POLL_MS);
    return () => {
      cancelled = true;
      clearInterval(id);
      controller?.abort();
    };
  }, [enabled]);

  return enabled ? data : null;
}

/** Subscribe to /api/runs/stream?run_id=<id> with exponential-backoff reconnect while running. */
export function useRunStream(runId: number, onDone?: () => void) {
  const [state, setState] = useState<RunStreamState>(() => createInitialRunStreamState(runId));
  const onDoneRef = useRef(onDone);
  const reconnectRef = useRef<() => void>(() => {});
  onDoneRef.current = onDone;

  useEffect(() => {
    setState(createInitialRunStreamState(runId));
  }, [runId]);

  useEffect(() => {
    let closed = false;
    let finished = false;
    let lastRunning = true;
    let attempt = 0;
    let timer: ReturnType<typeof setTimeout> | null = null;
    let source: ReturnType<typeof createProfileEventSource> | null = null;

    const clearTimer = () => {
      if (timer !== null) {
        clearTimeout(timer);
        timer = null;
      }
    };

    const connect = () => {
      if (closed || finished) return;
      clearTimer();
      const es = createProfileEventSource(runStreamUrl(runId));
      source = es;

      const handleEvent = (eventName: string) => (ev: { data?: string }) => {
        if (closed || source !== es) return;
        let parsed: unknown;
        try {
          parsed = JSON.parse(String(ev.data ?? "{}"));
        } catch {
          return;
        }
        if (eventName === "snapshot") {
          attempt = 0;
          if (isRecord(parsed) && typeof parsed.running === "boolean") {
            lastRunning = parsed.running;
          }
        }
        setState((prev) => applyRunStreamEvent(prev, eventName, parsed));
        if (eventName === "done") {
          finished = true;
          lastRunning = false;
          source = null;
          es.close();
          void Promise.resolve(onDoneRef.current?.()).catch(() => {});
        }
      };

      for (const name of ["snapshot", "delta", "tool", "log", "status", "done"] as const) {
        es.addEventListener(name, handleEvent(name));
      }

      es.addEventListener("error", () => {
        if (closed || finished || source !== es) return;
        source = null;
        es.close();
        if (!lastRunning) {
          finished = true;
          setState((prev) => ({ ...prev, connection: "closed" }));
          return;
        }
        setState((prev) => (prev.running ? { ...prev, connection: "reconnecting" } : prev));
        const delay = reconnectDelayMs(attempt++, RUN_STREAM_RETRY_BASE_MS, RUN_STREAM_RETRY_MAX_MS);
        timer = setTimeout(connect, delay);
      });
    };

    reconnectRef.current = () => {
      if (closed || finished) return;
      if (source) {
        source.close();
        source = null;
      }
      attempt = 0;
      connect();
    };

    connect();

    return () => {
      closed = true;
      clearTimer();
      reconnectRef.current = () => {};
      if (source) {
        source.close();
        source = null;
      }
    };
  }, [runId]);

  const reconnect = () => reconnectRef.current();
  return { state, reconnect };
}

/** Client-only 1-second tick for elapsed / relative activity timestamps. */
export function useNowTick(active: boolean): number | undefined {
  const [now, setNow] = useState<number | undefined>(undefined);
  useEffect(() => {
    if (!active) return;
    setNow(Date.now());
    const id = setInterval(() => setNow(Date.now()), 1_000);
    return () => clearInterval(id);
  }, [active]);
  return now;
}
