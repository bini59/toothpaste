import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import {
  CHAT_LOAD_OLDER_THRESHOLD_PX,
  CHAT_SCROLL_PIN_THRESHOLD_PX,
  createChatScrollTracker,
  isNearBottom,
  mergeLatestThread,
  mergeOlderThreadPage,
  shouldLoadOlder,
} from "./chatScroll.ts";

test("isNearBottom detects bottom threshold and short non-overflowing threads", () => {
  assert.equal(isNearBottom({ scrollTop: 0, clientHeight: 600, scrollHeight: 400 }), true);
  assert.equal(isNearBottom({ scrollTop: 0, clientHeight: 600, scrollHeight: 600 }), true);
  assert.equal(
    isNearBottom({
      scrollTop: 1400 - (CHAT_SCROLL_PIN_THRESHOLD_PX - 1),
      clientHeight: 600,
      scrollHeight: 2000,
    }),
    true,
  );
  assert.equal(
    isNearBottom({
      scrollTop: 1400 - CHAT_SCROLL_PIN_THRESHOLD_PX,
      clientHeight: 600,
      scrollHeight: 2000,
    }),
    false,
  );
});

test("keeps pinned to bottom across conversation switches and async content growth", () => {
  const tracker = createChatScrollTracker();

  // Initial entry into a long conversation
  assert.equal(tracker.onConversationChange("conv-long"), true);
  assert.equal(tracker.onMessageCountOrSendingChange(), true);
  tracker.onProgrammaticScrollToBottom({ scrollTop: 400, clientHeight: 600, scrollHeight: 1000 });
  assert.equal(tracker.isPinned(), true);

  // Async image / artifact / markdown table expands scrollHeight from 1000 -> 2600
  assert.equal(
    tracker.onContentResized({ scrollTop: 400, clientHeight: 600, scrollHeight: 2600 }),
    true,
  );
  tracker.onProgrammaticScrollToBottom({ scrollTop: 2000, clientHeight: 600, scrollHeight: 2600 });
  assert.equal(tracker.isPinned(), true);

  // Already at exact bottom -> no redundant scroll
  assert.equal(
    tracker.onContentResized({ scrollTop: 2000, clientHeight: 600, scrollHeight: 2600 }),
    false,
  );

  // Switch to a short conversation and back to the long conversation
  assert.equal(tracker.onConversationChange("conv-short"), true);
  tracker.onProgrammaticScrollToBottom({ scrollTop: 0, clientHeight: 600, scrollHeight: 280 });
  assert.equal(tracker.isPinned(), true);

  assert.equal(tracker.onConversationChange("conv-long"), true);
  assert.equal(tracker.isPinned(), true);
  tracker.onProgrammaticScrollToBottom({ scrollTop: 2000, clientHeight: 600, scrollHeight: 2600 });
  assert.equal(tracker.onLiveContentChange(), true);
});

test("preserves reading position when user scrolls up during streaming or async resize", () => {
  const tracker = createChatScrollTracker();

  assert.equal(tracker.onConversationChange("conv-stream"), true);
  tracker.onProgrammaticScrollToBottom({ scrollTop: 2400, clientHeight: 600, scrollHeight: 3000 });
  assert.equal(tracker.isPinned(), true);

  // User scrolls up to read earlier messages
  tracker.onScroll({ scrollTop: 1200, clientHeight: 600, scrollHeight: 3000 });
  assert.equal(tracker.isPinned(), false);

  // Streaming chunks and async image loads must NOT pull the user back down
  assert.equal(tracker.onLiveContentChange(), false);
  assert.equal(
    tracker.onContentResized({ scrollTop: 1200, clientHeight: 600, scrollHeight: 3400 }),
    false,
  );
  assert.equal(tracker.isPinned(), false);

  // User scrolls back down near the bottom -> auto-follow resumes
  tracker.onScroll({ scrollTop: 2780, clientHeight: 600, scrollHeight: 3400 });
  assert.equal(tracker.isPinned(), true);
  assert.equal(tracker.onLiveContentChange(), true);
  assert.equal(
    tracker.onContentResized({ scrollTop: 2780, clientHeight: 600, scrollHeight: 3600 }),
    true,
  );
});

test("does not unpin when scroll event fires during async height growth without upward scroll", () => {
  const tracker = createChatScrollTracker();
  tracker.onConversationChange("conv-media");
  tracker.onProgrammaticScrollToBottom({ scrollTop: 1000, clientHeight: 600, scrollHeight: 1600 });

  // Height increases while scrollTop stays at 1000 (even across repeated scroll events)
  tracker.onScroll({ scrollTop: 1000, clientHeight: 600, scrollHeight: 2400 });
  tracker.onScroll({ scrollTop: 1000, clientHeight: 600, scrollHeight: 2400 });
  assert.equal(tracker.isPinned(), true);
  assert.equal(
    tracker.onContentResized({ scrollTop: 1000, clientHeight: 600, scrollHeight: 2400 }),
    true,
  );
});

test("Messages.tsx wires useLayoutEffect, ResizeObserver, and media onLoadCapture", () => {
  const src = readFileSync(new URL("./Messages.tsx", import.meta.url), "utf8");
  assert.match(src, /createChatScrollTracker/);
  assert.match(src, /useLayoutEffect\(/);
  assert.match(src, /new ResizeObserver\(/);
  assert.match(src, /onLoadCapture=\{handleMediaLoad\}/);
  assert.match(src, /new IntersectionObserver\(/);
  assert.match(src, /shouldLoadOlder/);
  assert.match(src, /이전 대화 불러오는 중…/);
});

function makeMsg(id, text = `msg-${id}`, role = "user") {
  return {
    id,
    role,
    text,
    ts: `2026-12-20T00:${String(id % 60).padStart(2, "0")}:00Z`,
    failed: false,
    finished_at: null,
    agent: null,
    attachments: [],
  };
}

function makeThread(id, messages, extra = {}) {
  return {
    conversation: {
      id,
      repo: "demo",
      project_id: "proj",
      title: "Main",
      tool: "claude",
      created_at: "2026-12-20T00:00:00Z",
      updated_at: "2026-12-20T00:00:00Z",
    },
    messages,
    busy: null,
    has_more: false,
    next_before: null,
    ...extra,
  };
}

test("shouldLoadOlder respects threshold, loading flag, hasMore, and error guard", () => {
  assert.equal(shouldLoadOlder(CHAT_LOAD_OLDER_THRESHOLD_PX, true, false, ""), true);
  assert.equal(shouldLoadOlder(0, true, false, ""), true);
  assert.equal(shouldLoadOlder(CHAT_LOAD_OLDER_THRESHOLD_PX + 1, true, false, ""), false);
  assert.equal(shouldLoadOlder(0, false, false, ""), false);
  assert.equal(shouldLoadOlder(0, true, true, ""), false);
  assert.equal(shouldLoadOlder(0, true, false, "network error"), false);
});

test("mergeLatestThread keeps older loaded history and cursor while updating latest messages", () => {
  const current = makeThread("c1", [makeMsg(1), makeMsg(2), makeMsg(3, "stale")], {
    has_more: true,
    next_before: 1,
  });
  const incoming = makeThread("c1", [makeMsg(3, "updated"), makeMsg(4)], {
    has_more: true,
    next_before: 3,
  });
  const merged = mergeLatestThread(current, incoming);
  assert.deepEqual(
    merged.messages.map((m) => [m.id, m.text]),
    [
      [1, "msg-1"],
      [2, "msg-2"],
      [3, "updated"],
      [4, "msg-4"],
    ],
  );
  assert.equal(merged.has_more, true);
  assert.equal(merged.next_before, 1);

  // Switching conversations replaces completely
  const other = makeThread("c2", [makeMsg(99)], { has_more: false, next_before: null });
  const switched = mergeLatestThread(current, other);
  assert.equal(switched.conversation.id, "c2");
  assert.deepEqual(switched.messages.map((m) => m.id), [99]);

  // Rows omitted inside the incoming window (e.g. failed compaction) are dropped
  const withZombie = makeThread("c1", [makeMsg(1), makeMsg(2), makeMsg(3, "compact", "compaction"), makeMsg(4)], {
    has_more: true,
    next_before: 1,
  });
  const withoutZombie = makeThread("c1", [makeMsg(2), makeMsg(4), makeMsg(5)], {
    has_more: true,
    next_before: 2,
  });
  assert.deepEqual(
    mergeLatestThread(withZombie, withoutZombie).messages.map((m) => m.id),
    [1, 2, 4, 5],
  );
});

test("mergeOlderThreadPage prepends older messages, deduplicates by id, and protects newer state", () => {
  const busy = { since: "2026-12-20T01:00:00Z", log: "running", turn: 10 };
  const current = makeThread("c1", [makeMsg(5, "newer-5"), makeMsg(6, "msg-6")], {
    busy,
    has_more: true,
    next_before: 5,
  });
  const older = makeThread("c1", [makeMsg(3), makeMsg(4), makeMsg(5, "older-5")], {
    busy: null,
    has_more: false,
    next_before: null,
  });
  const merged = mergeOlderThreadPage(current, "c1", older, 5);
  assert.ok(merged);
  assert.deepEqual(
    merged.messages.map((m) => [m.id, m.text]),
    [
      [3, "msg-3"],
      [4, "msg-4"],
      [5, "newer-5"],
      [6, "msg-6"],
    ],
  );
  assert.equal(merged.busy, busy);
  assert.equal(merged.has_more, false);
  assert.equal(merged.next_before, null);

  // Stale cursor response is ignored
  assert.equal(mergeOlderThreadPage(current, "c1", older, 999), current);
});

test("onOlderPrepended unpins bottom auto-scroll and records new metrics", () => {
  const tracker = createChatScrollTracker();
  tracker.onConversationChange("c1");
  tracker.onProgrammaticScrollToBottom({ scrollTop: 1400, clientHeight: 600, scrollHeight: 2000 });
  tracker.onScroll({ scrollTop: 100, clientHeight: 600, scrollHeight: 2000 });
  assert.equal(tracker.isPinned(), false);

  tracker.onOlderPrepended({ scrollTop: 900, clientHeight: 600, scrollHeight: 2800 });
  assert.equal(tracker.isPinned(), false);
  assert.equal(tracker.onLiveContentChange(), false);
});

test("GlobalChat.tsx guards auto-scroll with isPinned on message updates and wires scroll tracker", () => {
  const src = readFileSync(new URL("../GlobalChat.tsx", import.meta.url), "utf8");
  assert.match(src, /createChatScrollTracker/);
  assert.match(src, /useLayoutEffect\(/);
  assert.match(src, /new ResizeObserver\(/);
  assert.match(src, /onLoadCapture=\{handleMediaLoad\}/);
  assert.match(
    src,
    /if \(sentNewMessage \|\| initialMessagesLoaded \|\| \(messagesChanged && scrollTracker\.current\.isPinned\(\)\)\)/,
  );
  assert.match(src, /const sentNewMessage = chat\.sending !== null && prevSendingRef\.current === null;/);
});

test("GlobalChat scroll logic keeps position when scrolled up on poll/new message and scrolls on send/switch", () => {
  const tracker = createChatScrollTracker();
  let prevMessageCount = 0;
  let prevSending = null;
  let scrollCalls = 0;

  const runEffect = (selectedId, messageCount, sending) => {
    const changedConversation = tracker.onConversationChange(selectedId || "empty");
    const savedPrevMessageCount = prevMessageCount;
    const sentNewMessage = sending !== null && prevSending === null;
    prevMessageCount = messageCount;
    prevSending = sending;
    if (changedConversation) {
      scrollCalls += 1;
      tracker.onProgrammaticScrollToBottom({ scrollTop: 1400, clientHeight: 600, scrollHeight: 2000 });
      return;
    }
    const initialMessagesLoaded = savedPrevMessageCount === 0 && messageCount > 0;
    const messagesChanged = messageCount !== savedPrevMessageCount;
    if (sentNewMessage || initialMessagesLoaded || (messagesChanged && tracker.isPinned())) {
      tracker.onMessageCountOrSendingChange();
      scrollCalls += 1;
      tracker.onProgrammaticScrollToBottom({ scrollTop: 1400, clientHeight: 600, scrollHeight: 2000 });
    }
  };

  // Initial enter & load
  runEffect("main", 5, null);
  assert.equal(scrollCalls, 1);

  // User scrolls up to read history
  tracker.onScroll({ scrollTop: 200, clientHeight: 600, scrollHeight: 2000 });
  assert.equal(tracker.isPinned(), false);

  // Idle poll with same message count -> no scroll
  runEffect("main", 5, null);
  assert.equal(scrollCalls, 1);

  // New message arrives while scrolled up -> no scroll
  runEffect("main", 6, null);
  assert.equal(scrollCalls, 1);

  // Send completes (sending -> null) while scrolled up -> no scroll
  prevSending = { text: "hi" };
  runEffect("main", 6, null);
  assert.equal(scrollCalls, 1);

  // User sends a new message (null -> draft) -> scrolls to bottom and re-pins
  runEffect("main", 6, { text: "new" });
  assert.equal(scrollCalls, 2);
  assert.equal(tracker.isPinned(), true);

  // Switch conversation -> scrolls to bottom
  runEffect("archive-1", 3, null);
  assert.equal(scrollCalls, 3);
  assert.equal(tracker.isPinned(), true);
});
