import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import {
  CHAT_SCROLL_PIN_THRESHOLD_PX,
  createChatScrollTracker,
  isNearBottom,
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
});
