import assert from "node:assert/strict";
import { test } from "node:test";
import { createServer } from "vite";

function streamFromChunks(chunks) {
  return new ReadableStream({
    start(controller) {
      for (const c of chunks) {
        controller.enqueue(typeof c === "string" ? new TextEncoder().encode(c) : c);
      }
      controller.close();
    },
  });
}

test("SSE parser handles chunked UTF-8, CRLF, comments, multiline data, and fetch-SSE profile routing", async () => {
  const root = new URL("../..", import.meta.url).pathname;
  const vite = await createServer({
    root,
    appType: "custom",
    server: { middlewareMode: true, ws: false, watch: null },
  });
  try {
    const {
      createFetchEventSource,
      createProfileEventSource,
      createSseParser,
    } = await vite.ssrLoadModule("/src/app/sse.ts");
    const { createQueryClient, queryKeys } = await vite.ssrLoadModule("/src/app/query.ts");
    const { createDashboardStream } = await vite.ssrLoadModule("/src/app/stream.ts");
    const { createChatTurnStream, createInitialLiveTurn } = await vite.ssrLoadModule("/src/views/chat/chatStream.ts");

    // 1. Parser: split multi-byte Korean UTF-8 across Uint8Array chunks + \r\n / \r + comments + multiline data
    const parsed = [];
    const parser = createSseParser((ev) => parsed.push(ev));
    const enc = new TextEncoder();
    const msgBytes = enc.encode("\uFEFF: heartbeat\r\nevent: delta\r\ndata: 안녕하세요\r\ndata:  세상\r\n\r");
    // Split mid-UTF-8 multibyte character (byte 22 is inside Korean bytes)
    parser.feed(msgBytes.subarray(0, 22));
    parser.feed(msgBytes.subarray(22));
    parser.feed("\n");
    parser.feed("data: default-event\n\n");
    parser.flush();

    assert.deepEqual(parsed, [
      { type: "delta", data: "안녕하세요\n 세상" },
      { type: "message", data: "default-event" },
    ]);

    // 2. createFetchEventSource sends Bearer + credentials: omit and emits events + error on EOF
    const seenEvents = [];
    let fetchReq = null;
    const es = createFetchEventSource("https://remote.example.com/api/stream", {
      headers: { Authorization: "Bearer remote-session-token-1" },
      credentials: "omit",
      fetchImpl: async (url, init) => {
        fetchReq = { url, init };
        return new Response(
          streamFromChunks([
            "event: ready\ndata: {\"ok\":true}\n\n",
            "event: update\ndata: {\"topics\":[\"state\"]}\n\n",
          ]),
          { status: 200, headers: { "Content-Type": "text/event-stream" } },
        );
      },
    });
    await new Promise((resolve) => {
      es.addEventListener("open", () => seenEvents.push("open"));
      es.addEventListener("ready", (ev) => seenEvents.push(`ready:${ev.data}`));
      es.addEventListener("update", (ev) => seenEvents.push(`update:${ev.data}`));
      es.addEventListener("error", () => {
        seenEvents.push("error");
        resolve();
      });
    });
    assert.equal(fetchReq.url, "https://remote.example.com/api/stream");
    assert.equal(fetchReq.init.credentials, "omit");
    assert.equal(new Headers(fetchReq.init.headers).get("Authorization"), "Bearer remote-session-token-1");
    assert.equal(new Headers(fetchReq.init.headers).get("Accept"), "text/event-stream");
    assert.deepEqual(seenEvents, [
      "open",
      "ready:{\"ok\":true}",
      "update:{\"topics\":[\"state\"]}",
      "error",
    ]);

    // 3. 401 triggers onUnauthorized and emits error
    let unauthorizedCount = 0;
    const es401 = createFetchEventSource("https://remote.example.com/api/stream", {
      fetchImpl: async () => new Response("unauthorized", { status: 401 }),
      onUnauthorized: () => {
        unauthorizedCount += 1;
      },
    });
    await new Promise((resolve) => {
      es401.addEventListener("error", resolve);
    });
    assert.equal(unauthorizedCount, 1);

    // 4. createProfileEventSource switches between EventSource (default) and fetch-SSE (remote)
    const nativeCreated = [];
    class FakeEventSource {
      constructor(url) {
        this.url = url;
        nativeCreated.push(this);
      }
      addEventListener() {}
      close() {}
    }
    createProfileEventSource(
      "/api/stream",
      { baseUrl: "", token: "" },
      { EventSourceImpl: FakeEventSource },
    );
    assert.equal(nativeCreated.length, 1);
    assert.equal(nativeCreated[0].url, "/api/stream");

    // Remote profile uses fetch-SSE against baseUrl + Bearer token and drives dashboard + chat streams
    const qc = createQueryClient();
    qc.setQueryData(queryKeys.state(), { ok: 1 });
    let dashboardFetchUrl = "";
    let dashboardAuth = "";
    const dash = createDashboardStream({
      queryClient: qc,
      createEventSource: (path) =>
        createProfileEventSource(
          path,
          { baseUrl: "https://remote.example.com", token: "remote-session-token-2" },
          {
            EventSourceImpl: FakeEventSource,
            fetchImpl: async (url, init) => {
              dashboardFetchUrl = url;
              dashboardAuth = new Headers(init.headers).get("Authorization") ?? "";
              return new Response(
                streamFromChunks([
                  "event: ready\ndata: {}\n\n",
                  "event: update\ndata: {\"topics\":[\"state\"]}\n\n",
                ]),
                { status: 200 },
              );
            },
          },
        ),
      setTimer: () => 1,
      clearTimer: () => {},
    });
    await new Promise((r) => setTimeout(r, 30));
    dash.close();
    assert.equal(dashboardFetchUrl, "https://remote.example.com/api/stream");
    assert.equal(dashboardAuth, "Bearer remote-session-token-2");
    assert.equal(qc.getQueryState(queryKeys.state())?.isInvalidated, true);
    qc.clear();

    let chatFetchUrl = "";
    let chatAuth = "";
    let donePayload = null;
    await new Promise((resolve) => {
      const chatStream = createChatTurnStream({
        url: "/api/chat/stream?id=c1&turn=5",
        initial: createInitialLiveTurn(null, "assistant"),
        createEventSource: (path) =>
          createProfileEventSource(
            path,
            { baseUrl: "https://remote.example.com", token: "remote-session-token-3" },
            {
              EventSourceImpl: FakeEventSource,
              fetchImpl: async (url, init) => {
                chatFetchUrl = url;
                chatAuth = new Headers(init.headers).get("Authorization") ?? "";
                return new Response(
                  streamFromChunks([
                    "event: ready\ndata: {\"conversation_id\":\"c1\",\"turn\":5,\"role\":\"assistant\",\"agent\":\"claude\",\"running\":true,\"since\":\"2026-12-15T00:00:00Z\",\"text\":\"안녕\",\"tools\":[],\"log\":\"\"}\n\n",
                    "event: delta\ndata: {\"turn\":5,\"text\":\"하세요\"}\n\n",
                    "event: done\ndata: {\"conversation_id\":\"c1\",\"turn\":5,\"status\":\"completed\",\"failed\":false,\"message\":null}\n\n",
                  ]),
                  { status: 200 },
                );
              },
            },
          ),
        setTimer: () => 1,
        clearTimer: () => {},
        onState: () => {},
        onDone: (done) => {
          donePayload = done;
          resolve();
        },
      });
      setTimeout(() => {
        chatStream.close();
        resolve();
      }, 1000);
    });
    assert.equal(chatFetchUrl, "https://remote.example.com/api/chat/stream?id=c1&turn=5");
    assert.equal(chatAuth, "Bearer remote-session-token-3");
    assert.equal(donePayload?.status, "completed");
    assert.equal(nativeCreated.length, 1); // remote streams never opened native EventSource
  } finally {
    await vite.close();
  }
});
