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

test("chat helpers, /btw stream messages, and SSR rendering for timeline/memory/btw", async () => {
  const root = new URL("../../..", import.meta.url).pathname;
  const vite = await createServer({
    root,
    appType: "custom",
    server: { middlewareMode: true, ws: false, watch: null },
  });
  try {
    const { btwStreamUrl } = await vite.ssrLoadModule("/src/views/chat/api.ts");
    const {
      hasDraggedFiles,
      hasOpenModalDialog,
      isLeavingDropZone,
      memoryCounterState,
      parseBtwCommand,
      parseSearchSnippet,
      PROJECT_MEMORY_MAX_CHARS,
      splitMainAndArchive,
    } = await vite.ssrLoadModule("/src/views/chat/chatHelpers.ts");
    const { createChatTurnStream, createInitialLiveTurn } = await vite.ssrLoadModule("/src/views/chat/chatStream.ts");
    const { Messages } = await vite.ssrLoadModule("/src/views/chat/Messages.tsx");
    const { BtwSidePanel } = await vite.ssrLoadModule("/src/views/chat/BtwSidePanel.tsx");

    // 1. btwStreamUrl encoding & validation
    assert.equal(btwStreamUrl("btw 1/2"), "/api/chat/btw/stream?thread_id=btw%201%2F2");
    assert.equal(btwStreamUrl("btw1", 7), "/api/chat/btw/stream?thread_id=btw1&message_id=7");
    assert.equal(btwStreamUrl("btw1", 0), "/api/chat/btw/stream?thread_id=btw1");
    assert.equal(btwStreamUrl("btw1", null), "/api/chat/btw/stream?thread_id=btw1");

    // 2. parseBtwCommand
    assert.deepEqual(parseBtwCommand("/btw"), { isBtw: true, question: "" });
    assert.deepEqual(parseBtwCommand("  /btw   왜 이 테스트가 실패해?  "), {
      isBtw: true,
      question: "왜 이 테스트가 실패해?",
    });
    assert.deepEqual(parseBtwCommand("/BTW\n두 줄\n질문"), {
      isBtw: true,
      question: "두 줄\n질문",
    });
    assert.deepEqual(parseBtwCommand("/btwfoo bar"), { isBtw: false, question: "" });
    assert.deepEqual(parseBtwCommand("안녕 /btw 질문"), { isBtw: false, question: "" });

    // 3. parseSearchSnippet safely decodes HTML entities and splits <mark> without raw HTML injection
    assert.deepEqual(parseSearchSnippet(""), []);
    assert.deepEqual(parseSearchSnippet("plain &amp; &lt;script&gt; text"), [
      { text: "plain & <script> text", highlighted: false },
    ]);
    assert.deepEqual(parseSearchSnippet("이전 <mark>배포</mark> 및 <mark>롤백</mark> 기록"), [
      { text: "이전 ", highlighted: false },
      { text: "배포", highlighted: true },
      { text: " 및 ", highlighted: false },
      { text: "롤백", highlighted: true },
      { text: " 기록", highlighted: false },
    ]);

    // 4. memoryCounterState
    const empty = memoryCounterState("");
    assert.equal(empty.length, 0);
    assert.equal(empty.maxLength, PROJECT_MEMORY_MAX_CHARS);
    assert.equal(empty.remaining, 4_000);
    assert.equal(empty.overLimit, false);
    assert.equal(empty.ratioLabel, "0 / 4,000자");

    const exact = memoryCounterState("a".repeat(4_000));
    assert.equal(exact.remaining, 0);
    assert.equal(exact.overLimit, false);
    assert.equal(exact.ratioLabel, "4,000 / 4,000자");

    const over = memoryCounterState("a".repeat(4_005));
    assert.equal(over.remaining, -5);
    assert.equal(over.overLimit, true);

    // 5. splitMainAndArchive
    const convs = [
      { id: "c-main", is_main: true, title: "메인", updated_at: "2026-12-17T00:00:00Z" },
      { id: "c-old1", is_main: false, title: "이전 1", updated_at: "2026-12-16T00:00:00Z" },
      { id: "c-old2", is_main: false, title: "이전 2", updated_at: "2026-12-15T00:00:00Z" },
    ];
    const split = splitMainAndArchive(convs, "c-main");
    assert.equal(split.main?.id, "c-main");
    assert.deepEqual(
      split.archives.map((c) => c.id),
      ["c-old1", "c-old2"],
    );

    // 6. createChatTurnStream handles /btw ready.messages and done with thread_id + messages
    const factory = makeEventSourceFactory();
    let seenReadyMessages = [];
    let seenDone = null;
    const stream = createChatTurnStream({
      url: btwStreamUrl("btw-1", 2),
      initial: createInitialLiveTurn({ turn: 2, since: "2026-12-17T00:00:00Z", log: "" }, "assistant"),
      createEventSource: factory.createEventSource,
      onMessages: (msgs) => {
        seenReadyMessages = msgs;
      },
      onState: () => {},
      onDone: (done) => {
        seenDone = done;
      },
    });
    const es = factory.sources[0];
    es.emit("ready", {
      data: JSON.stringify({
        thread_id: "btw-1",
        message_id: 2,
        turn: 2,
        agent: "claude",
        running: true,
        since: "2026-12-17T00:00:00Z",
        text: "진행 중",
        tools: [],
        log: "",
        messages: [
          { id: 1, role: "user", text: "질문", ts: "2026-12-17T00:00:00Z", failed: false, finished_at: "2026-12-17T00:00:00Z", agent: null, attachments: [] },
          { id: 2, role: "assistant", text: null, ts: "2026-12-17T00:00:00Z", failed: false, finished_at: null, agent: "claude", attachments: [] },
        ],
      }),
    });
    assert.equal(seenReadyMessages.length, 2);
    es.emit("done", {
      data: JSON.stringify({
        thread_id: "btw-1",
        message_id: 2,
        turn: 2,
        status: "completed",
        failed: false,
        message: { id: 2, role: "assistant", text: "완료 답변", ts: "2026-12-17T00:00:00Z", failed: false, finished_at: "2026-12-17T00:00:05Z", agent: "claude", attachments: [] },
        messages: [
          { id: 1, role: "user", text: "질문", ts: "2026-12-17T00:00:00Z", failed: false, finished_at: "2026-12-17T00:00:00Z", agent: null, attachments: [] },
          { id: 2, role: "assistant", text: "완료 답변", ts: "2026-12-17T00:00:00Z", failed: false, finished_at: "2026-12-17T00:00:05Z", agent: "claude", attachments: [] },
        ],
      }),
    });
    assert.equal(seenDone?.conversation_id, "btw-1");
    assert.equal(seenDone?.status, "completed");
    assert.equal(seenDone?.messages?.length, 2);
    stream.close();

    // 7. Messages SSR renders reset boundary line ("새 컨텍스트 시작") and data-message-id
    const project = {
      id: "p1",
      name: "Demo",
      agent: "claude",
      repo: "demo",
      path_ok: true,
      repos: [{ name: "demo", path_ok: true }],
    };
    const thread = {
      conversation: { id: "c-main", repo: "demo", project_id: "p1", title: "Demo", tool: "claude", created_at: "2026-12-17T00:00:00Z", updated_at: "2026-12-17T00:00:00Z", is_main: true },
      messages: [
        { id: 10, role: "reset", text: "새 세션으로 시작했어요", ts: "2026-12-17T00:00:00Z", failed: false, finished_at: "2026-12-17T00:00:00Z", agent: null, attachments: [] },
      ],
      busy: null,
    };
    const messagesHtml = renderToStaticMarkup(
      createElement(Messages, { project, thread, sending: null, highlightMessageId: 10 }),
    );
    assert.match(messagesHtml, /새 컨텍스트 시작/);
    assert.match(messagesHtml, /data-message-id="10"/);

    // 8. BtwSidePanel SSR renders promote action for completed assistant turn
    const btwHtml = renderToStaticMarkup(
      createElement(BtwSidePanel, {
        project,
        btw: {
          open: true,
          threadId: "btw-1",
          mode: "fork",
          reason: "",
          messages: [
            { id: 1, role: "user", text: "캐시 구조 알려줘", ts: "2026-12-17T00:00:00Z", failed: false, finished_at: "2026-12-17T00:00:00Z", agent: null, attachments: [] },
            { id: 2, role: "assistant", text: "SQLite WAL을 써요", ts: "2026-12-17T00:00:00Z", failed: false, finished_at: "2026-12-17T00:00:03Z", agent: "claude", attachments: [] },
          ],
          running: false,
          sending: null,
          liveTurn: null,
          error: "",
          promotingId: null,
          promoted: {},
          openPanel: async () => true,
          close: () => {},
          send: async () => true,
          stop: async () => {},
          promote: async () => {},
          reconnectStream: () => {},
        },
      }),
    );
    assert.match(btwHtml, /임시 사이드 질문/);
    assert.match(btwHtml, /세션 포크/);
    assert.match(btwHtml, /메모리에 반영/);
    assert.match(btwHtml, /data-btw-drop-zone="true"/);

    // 7. Drag-and-drop helpers for full-thread file attachment drop zones
    assert.equal(hasDraggedFiles(null), false);
    assert.equal(hasDraggedFiles({ types: ["text/plain"], files: [] }), false);
    assert.equal(hasDraggedFiles({ types: ["Files"], files: [] }), true);
    assert.equal(hasDraggedFiles({ types: ["text/uri-list", "Files"] }), true);
    assert.equal(hasDraggedFiles({ types: [], files: [{}] }), true);

    assert.equal(isLeavingDropZone({ contains: () => true }, null), true);
    const prevNode = globalThis.Node;
    class FakeNode {}
    globalThis.Node = FakeNode;
    try {
      const child = new FakeNode();
      const outside = new FakeNode();
      assert.equal(isLeavingDropZone({ contains: (n) => n === child }, child), false);
      assert.equal(isLeavingDropZone({ contains: (n) => n === child }, outside), true);
    } finally {
      globalThis.Node = prevNode;
    }
    assert.equal(hasOpenModalDialog(undefined), false);
    assert.equal(hasOpenModalDialog({ querySelector: () => null }), false);
    assert.equal(hasOpenModalDialog({ querySelector: (sel) => (sel === "dialog[open]" ? {} : null) }), true);
  } finally {
    await vite.close();
  }
});
