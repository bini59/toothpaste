import assert from "node:assert/strict";
import { test } from "node:test";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { createServer } from "vite";

function makeEventSourceFactory() {
  const sources = [];
  function createEventSource(url) {
    const listeners = new Map();
    const es = {
      url,
      closed: false,
      addEventListener(type, fn) {
        if (!listeners.has(type)) listeners.set(type, []);
        listeners.get(type).push(fn);
      },
      emit(type, payload = {}) {
        for (const fn of listeners.get(type) ?? []) fn(payload);
      },
      close() {
        es.closed = true;
      },
    };
    sources.push(es);
    return es;
  }
  return { sources, createEventSource };
}

function makeTimerHarness() {
  const scheduled = [];
  let nextId = 1;
  return {
    scheduled,
    setTimer(fn, ms) {
      const id = nextId++;
      scheduled.push({ id, fn, ms, cleared: false });
      return id;
    },
    clearTimer(id) {
      const entry = scheduled.find((t) => t.id === id);
      if (entry) entry.cleared = true;
    },
  };
}

test("chatStreamUrl, pure SSE reducers, controller lifecycle, and Messages SSR rendering", async () => {
  const root = new URL("../../..", import.meta.url).pathname;
  const vite = await createServer({
    root,
    appType: "custom",
    server: { middlewareMode: true, ws: false, watch: null },
  });
  try {
    const { chatStreamUrl } = await vite.ssrLoadModule("/src/views/chat/api.ts");
    const {
      CHAT_STREAM_LOG_LIMIT,
      CHAT_STREAM_MAX_TOOLS,
      CHAT_STREAM_TEXT_LIMIT,
      applyBusySnapshot,
      applyDoneToThread,
      applyStreamEvent,
      createChatTurnStream,
      createInitialLiveTurn,
    } = await vite.ssrLoadModule("/src/views/chat/chatStream.ts");
    const { Messages } = await vite.ssrLoadModule("/src/views/chat/Messages.tsx");

    // 1. URL helper encodes conversation id and validates positive integer turn.
    assert.equal(chatStreamUrl("c 1/2"), "/api/chat/stream?id=c%201%2F2");
    assert.equal(chatStreamUrl("c1", 42), "/api/chat/stream?id=c1&turn=42");
    assert.equal(chatStreamUrl("c1", 0), "/api/chat/stream?id=c1");
    assert.equal(chatStreamUrl("c1", null), "/api/chat/stream?id=c1");

    // 2. applyStreamEvent replaces on ready, appends deltas/logs with caps, upserts tools, ignores wrong turn.
    let state = createInitialLiveTurn({
      turn: 10,
      since: "2026-12-08T10:00:00Z",
      text: "stale",
      tools: [{ id: "t0", name: "Bash", status: "running", summary: "ls" }],
      log: "old\n",
    }, "assistant");
    assert.equal(state.connection, "connecting");
    assert.equal(state.text, "stale");

    state = applyStreamEvent(state, "ready", {
      conversation_id: "c1",
      turn: 10,
      role: "assistant",
      agent: "claude",
      running: true,
      since: "2026-12-08T10:00:00Z",
      text: "Hello",
      tools: [{ id: "t1", name: "Read", status: "running", summary: "/app.py" }],
      log: "boot\n",
    });
    assert.equal(state.connection, "live");
    assert.equal(state.agent, "claude");
    assert.equal(state.text, "Hello");
    assert.equal(state.tools.length, 1);

    state = applyStreamEvent(state, "status", { turn: 10, phase: "thinking", detail: "" });
    assert.deepEqual(state.status, { phase: "thinking", detail: "" });

    // Delta clears thinking status and ignores mismatched turn.
    state = applyStreamEvent(state, "delta", { turn: 99, text: "WRONG" });
    assert.equal(state.text, "Hello");
    state = applyStreamEvent(state, "delta", { turn: 10, text: " world" });
    assert.equal(state.text, "Hello world");
    assert.equal(state.status, null);

    // Tool upsert preserves existing name/summary if completion omits them, and enforces MAX_TOOLS cap.
    state = applyStreamEvent(state, "tool", { turn: 10, id: "t1", name: "", status: "completed", summary: "" });
    assert.deepEqual(state.tools, [{ id: "t1", name: "Read", status: "completed", summary: "/app.py" }]);
    for (let i = 0; i < CHAT_STREAM_MAX_TOOLS + 5; i += 1) {
      state = applyStreamEvent(state, "tool", { turn: 10, id: `extra-${i}`, name: "Bash", status: "completed", summary: `${i}` });
    }
    assert.equal(state.tools.length, CHAT_STREAM_MAX_TOOLS);
    assert.equal(state.tools[0].id, "extra-5");

    // Text and log tail caps.
    state = applyStreamEvent(state, "delta", { turn: 10, text: "x".repeat(CHAT_STREAM_TEXT_LIMIT + 20) });
    assert.equal(state.text.length, CHAT_STREAM_TEXT_LIMIT);
    state = applyStreamEvent(state, "log", { turn: 10, text: "y".repeat(CHAT_STREAM_LOG_LIMIT + 15) });
    assert.equal(state.log.length, CHAT_STREAM_LOG_LIMIT);

    // 3. applyBusySnapshot updates while not live, ignores when live, never regresses text.
    const liveCopy = { ...state, connection: "live", text: "Hello world" };
    assert.equal(applyBusySnapshot(liveCopy, { since: "2026-12-08T10:00:00Z", turn: 10, text: "Hello world!", tools: [], log: "" }), liveCopy);

    const fallbackState = { ...createInitialLiveTurn(null, "assistant"), turn: 10, connection: "fallback", text: "Hello world" };
    const synced = applyBusySnapshot(fallbackState, {
      since: "2026-12-08T10:00:00Z",
      turn: 10,
      text: "Hello world!",
      tools: [{ id: "t2", name: "Bash", status: "running", summary: "npm test" }],
      log: "step 1\n",
    });
    assert.equal(synced.text, "Hello world!");
    assert.equal(synced.tools.length, 1);
    assert.equal(synced.log, "step 1\n");
    assert.equal(applyBusySnapshot(synced, { since: "2026-12-08T10:00:00Z", turn: 10, text: "shorter", tools: [], log: "" }).text, "Hello world!");

    // 4. applyDoneToThread replaces running turn and clears busy cleanly.
    const runningThread = {
      conversation: {
        id: "c1",
        repo: "demo",
        project_id: "p1",
        title: "테스트",
        tool: "claude",
        created_at: "2026-12-08T10:00:00Z",
        updated_at: "2026-12-08T10:00:00Z",
      },
      messages: [
        { id: 9, role: "user", text: "안녕", ts: "2026-12-08T10:00:00Z", failed: false, finished_at: null, agent: null, attachments: [] },
        { id: 10, role: "assistant", text: null, ts: "2026-12-08T10:00:01Z", failed: false, finished_at: null, agent: "claude", attachments: [] },
      ],
      busy: { since: "2026-12-08T10:00:01Z", turn: 10, text: "Hello", tools: [], log: "" },
    };
    const finishedMsg = {
      id: 10,
      role: "assistant",
      text: "최종 답변입니다.",
      ts: "2026-12-08T10:00:01Z",
      failed: false,
      finished_at: "2026-12-08T10:00:10Z",
      agent: "claude",
      attachments: [],
    };
    const doneThread = applyDoneToThread(runningThread, {
      conversation_id: "c1",
      turn: 10,
      status: "completed",
      failed: false,
      message: finishedMsg,
    });
    assert.equal(doneThread.busy, null);
    assert.equal(doneThread.messages[1].text, "최종 답변입니다.");
    assert.equal(doneThread.conversation.updated_at, "2026-12-08T10:00:10Z");

    const deletedThread = applyDoneToThread(runningThread, {
      conversation_id: "c1",
      turn: 10,
      status: "deleted",
      failed: false,
      message: null,
    });
    assert.equal(deletedThread.busy, null);

    // 5. createChatTurnStream: reconnect backoff, fallback transition, snapshot reset on ready, done suppresses reconnect.
    const { sources, createEventSource } = makeEventSourceFactory();
    const timers = makeTimerHarness();
    const states = [];
    const doneCalls = [];
    const stream = createChatTurnStream({
      url: "/api/chat/stream?id=c1&turn=10",
      initial: createInitialLiveTurn(null, "assistant"),
      createEventSource,
      setTimer: timers.setTimer,
      clearTimer: timers.clearTimer,
      onState: (next, meta) => states.push({ connection: next.connection, retryCount: next.retryCount, text: next.text, meta }),
      onDone: (done) => doneCalls.push(done),
    });

    assert.equal(sources.length, 1);
    sources[0].emit("ready", {
      data: JSON.stringify({
        conversation_id: "c1",
        turn: 10,
        role: "assistant",
        agent: "claude",
        running: true,
        since: "2026-12-08T10:00:00Z",
        text: "First",
        tools: [],
        log: "",
      }),
    });
    assert.equal(stream.getState().connection, "live");
    sources[0].emit("delta", { data: JSON.stringify({ turn: 10, text: " chunk" }) });
    assert.equal(stream.getState().text, "First chunk");

    // 1st error -> reconnecting (1000ms); 2nd error -> fallback (2000ms)
    sources[0].emit("error");
    assert.equal(sources[0].closed, true);
    assert.equal(stream.getState().connection, "reconnecting");
    assert.equal(stream.getState().retryCount, 1);
    assert.equal(timers.scheduled[0].ms, 1_000);

    timers.scheduled[0].fn();
    assert.equal(sources.length, 2);
    sources[1].emit("error");
    assert.equal(stream.getState().connection, "fallback");
    assert.equal(stream.getState().retryCount, 2);
    assert.equal(timers.scheduled[1].ms, 2_000);

    // Polling fallback merges text while disconnected, then manual reconnectNow() opens source immediately.
    stream.syncBusy({ since: "2026-12-08T10:00:00Z", turn: 10, text: "First chunk polled", tools: [], log: "" }, "assistant");
    assert.equal(stream.getState().text, "First chunk polled");

    stream.reconnectNow();
    assert.equal(timers.scheduled[1].cleared, true);
    assert.equal(sources.length, 3);
    sources[2].emit("ready", {
      data: JSON.stringify({
        conversation_id: "c1",
        turn: 10,
        role: "assistant",
        agent: "claude",
        running: true,
        since: "2026-12-08T10:00:00Z",
        text: "First chunk polled + live",
        tools: [],
        log: "",
      }),
    });
    assert.equal(stream.getState().connection, "live");
    assert.equal(stream.getState().retryCount, 0);
    assert.equal(stream.getState().text, "First chunk polled + live");

    // done closes socket and ignores subsequent error events (no reconnect scheduled), and preserves optional draft payload.
    const draftPayload = { id: "demo", name: "Demo", source: "github", repos: [] };
    sources[2].emit("done", {
      data: JSON.stringify({
        conversation_id: "c1",
        turn: 10,
        status: "completed",
        failed: false,
        message: finishedMsg,
        draft: draftPayload,
      }),
    });
    assert.equal(sources[2].closed, true);
    assert.equal(doneCalls.length, 1);
    assert.deepEqual(doneCalls[0].draft, draftPayload);
    sources[2].emit("error");
    assert.equal(sources.length, 3);
    assert.equal(timers.scheduled.length, 2);
    stream.close();

    // 6. SSR render check for Messages with liveTurn + tools + fallback banner, and busy-only backward compat.
    const project = {
      id: "demo",
      name: "Demo",
      agent: "claude",
      repo: "demo-repo",
      repos: [{ name: "demo-repo", path_ok: true }],
      path_ok: true,
      unsorted: false,
    };
    const liveHtml = renderToStaticMarkup(
      createElement(Messages, {
        project,
        thread: runningThread,
        sending: null,
        onReconnectStream: () => {},
        liveTurn: {
          turn: 10,
          role: "assistant",
          agent: "claude",
          since: "2026-12-08T10:00:01Z",
          text: "**스트리밍** 응답 본문",
          tools: [
            { id: "t1", name: "Read", status: "completed", summary: "web/src/views/chat/useChat.ts" },
            { id: "t2", name: "Bash", status: "running", summary: "npm run check" },
            { id: "t3", name: "Grep", status: "failed", summary: "missing" },
          ],
          log: "stderr line 1",
          status: null,
          connection: "fallback",
          retryCount: 2,
        },
      }),
    );
    assert.match(liveHtml, /실시간 스트림 연결이 끊겨 폴링으로 갱신하며 자동 재연결 중이에요/);
    assert.match(liveHtml, />.*지금 재연결</);
    assert.match(liveHtml, /도구 호출 \(3\)/);
    assert.match(liveHtml, /실행 중/);
    assert.match(liveHtml, /완료/);
    assert.match(liveHtml, /실패/);
    assert.match(liveHtml, /npm run check/);
    assert.match(liveHtml, /<strong>스트리밍<\/strong> 응답 본문/);
    assert.match(liveHtml, /실시간 응답 수신 중/);
    assert.match(liveHtml, /stderr line 1/);

    const fallbackOnlyHtml = renderToStaticMarkup(
      createElement(Messages, {
        project,
        thread: {
          ...runningThread,
          busy: {
            since: "2026-12-08T10:00:01Z",
            turn: 10,
            text: "폴링으로 받은 진행 중 응답",
            tools: [{ id: "t1", name: "Read", status: "running", summary: "README.md" }],
            log: "",
          },
        },
        sending: null,
      }),
    );
    assert.match(fallbackOnlyHtml, /폴링으로 받은 진행 중 응답/);
    assert.match(fallbackOnlyHtml, /README\.md/);
  } finally {
    await vite.close();
  }
});
