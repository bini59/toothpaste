import { notifyRemoteUnauthorized, resolveApiUrl } from "../api";
import { getActiveClientConfig, type ApiClientConfig } from "./profiles";
import type { StreamEvent, StreamSource } from "./stream";

/** @testonly */
export interface ParsedSseEvent {
  type: string;
  data: string;
  id?: string;
}

/** @testonly */
export interface SseParser {
  feed: (chunk: Uint8Array | string) => void;
  flush: () => void;
}

/** Incremental WHATWG Server-Sent Events parser supporting arbitrary UTF-8 chunking and \r\n/\n/\r line endings.
 * @testonly */
export function createSseParser(onEvent: (event: ParsedSseEvent) => void): SseParser {
  const decoder = new TextDecoder("utf-8");
  let buffer = "";
  let firstLine = true;
  let pendingCr = false;

  let eventType = "";
  let dataLines: string[] = [];
  let lastEventId: string | undefined;

  const dispatch = () => {
    if (dataLines.length === 0) {
      eventType = "";
      return;
    }
    const data = dataLines.join("\n");
    const type = eventType || "message";
    eventType = "";
    dataLines = [];
    onEvent({ type, data, ...(lastEventId !== undefined ? { id: lastEventId } : {}) });
  };

  const processLine = (rawLine: string) => {
    let line = rawLine;
    if (firstLine) {
      firstLine = false;
      if (line.startsWith("\uFEFF")) line = line.slice(1);
    }
    if (line === "") {
      dispatch();
      return;
    }
    if (line.startsWith(":")) {
      return;
    }
    const colon = line.indexOf(":");
    let field: string;
    let value: string;
    if (colon === -1) {
      field = line;
      value = "";
    } else {
      field = line.slice(0, colon);
      value = line.slice(colon + 1);
      if (value.startsWith(" ")) value = value.slice(1);
    }
    if (field === "event") {
      eventType = value;
    } else if (field === "data") {
      dataLines.push(value);
    } else if (field === "id") {
      if (!value.includes("\0")) lastEventId = value;
    }
  };

  const processText = (text: string) => {
    let input = text;
    if (pendingCr) {
      pendingCr = false;
      if (input.startsWith("\n")) {
        input = input.slice(1);
      }
    }
    if (input.endsWith("\r")) {
      pendingCr = true;
    }
    const normalized = input.replace(/\r\n/g, "\n").replace(/\r/g, "\n");
    buffer += normalized;
    let idx = buffer.indexOf("\n");
    while (idx !== -1) {
      const line = buffer.slice(0, idx);
      buffer = buffer.slice(idx + 1);
      processLine(line);
      idx = buffer.indexOf("\n");
    }
  };

  return {
    feed(chunk) {
      if (typeof chunk === "string") {
        processText(chunk);
      } else {
        const text = decoder.decode(chunk, { stream: true });
        if (text) processText(text);
      }
    },
    flush() {
      const tail = decoder.decode();
      if (tail) processText(tail);
      if (buffer.length > 0) {
        processLine(buffer);
        buffer = "";
      }
      dispatch();
    },
  };
}

/** @testonly */
export interface FetchEventSourceOptions {
  headers?: HeadersInit;
  credentials?: RequestCredentials;
  fetchImpl?: typeof fetch;
  onUnauthorized?: () => void;
}

/** StreamSource backed by fetch() + ReadableStream so SSE works cross-origin with Authorization: Bearer headers.
 * @testonly */
export function createFetchEventSource(
  url: string,
  options: FetchEventSourceOptions = {},
): StreamSource {
  const {
    headers,
    credentials = "same-origin",
    fetchImpl = fetch,
    onUnauthorized,
  } = options;
  const controller = new AbortController();
  const listeners = new Map<string, Array<(event: StreamEvent) => void>>();
  let closed = false;
  let reader: ReadableStreamDefaultReader<Uint8Array> | null = null;

  const emit = (type: string, event: StreamEvent = {}) => {
    if (closed) return;
    const list = listeners.get(type);
    if (!list) return;
    for (const fn of [...list]) {
      fn(event);
    }
  };

  const emitError = () => {
    if (closed) return;
    emit("error", {});
  };

  const reqHeaders = new Headers(headers ?? {});
  if (!reqHeaders.has("Accept")) reqHeaders.set("Accept", "text/event-stream");
  if (!reqHeaders.has("Cache-Control")) reqHeaders.set("Cache-Control", "no-cache");

  void (async () => {
    try {
      const res = await fetchImpl(url, {
        method: "GET",
        headers: reqHeaders,
        credentials,
        cache: "no-store",
        signal: controller.signal,
      });
      if (closed) return;
      if (res.status === 401) {
        onUnauthorized?.();
        emitError();
        return;
      }
      if (!res.ok || !res.body) {
        emitError();
        return;
      }

      emit("open", {});
      reader = res.body.getReader();
      const parser = createSseParser((ev) => {
        emit(ev.type, { data: ev.data });
      });

      while (!closed) {
        const { done, value } = await reader.read();
        if (done) break;
        if (value && value.byteLength > 0) {
          parser.feed(value);
        }
      }
      if (!closed) {
        parser.flush();
        emitError();
      }
    } catch {
      if (!closed) {
        emitError();
      }
    }
  })();

  return {
    addEventListener(type, listener) {
      let list = listeners.get(type);
      if (!list) {
        list = [];
        listeners.set(type, list);
      }
      list.push(listener);
    },
    close() {
      if (closed) return;
      closed = true;
      controller.abort();
      if (reader) {
        void reader.cancel().catch(() => {});
        reader = null;
      }
    },
  };
}

export interface ProfileEventSourceOptions {
  fetchImpl?: typeof fetch;
  EventSourceImpl?: typeof EventSource;
  onUnauthorized?: () => void;
}

/** Open a native EventSource for same-origin default profiles, or fetch-SSE with Bearer auth for remote profiles. */
export function createProfileEventSource(
  path: string,
  client: ApiClientConfig = getActiveClientConfig(),
  options: ProfileEventSourceOptions = {},
): StreamSource {
  const {
    fetchImpl = typeof fetch === "function" ? fetch : undefined,
    EventSourceImpl = typeof EventSource === "function" ? EventSource : undefined,
    onUnauthorized,
  } = options;

  const isRemote = Boolean(client.baseUrl);
  if (!isRemote && EventSourceImpl) {
    return new EventSourceImpl(path) as unknown as StreamSource;
  }

  const targetUrl = resolveApiUrl(path, client);
  const headers: Record<string, string> = {};
  if (client.token) {
    headers.Authorization = `Bearer ${client.token}`;
  }
  return createFetchEventSource(targetUrl, {
    headers,
    credentials: isRemote ? "omit" : "same-origin",
    fetchImpl,
    onUnauthorized: onUnauthorized ?? (isRemote ? notifyRemoteUnauthorized : undefined),
  });
}
