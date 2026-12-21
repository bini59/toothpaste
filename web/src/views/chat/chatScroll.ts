import type { ChatMessage, ChatThread } from "./types";

export const CHAT_SCROLL_PIN_THRESHOLD_PX = 64;
export const CHAT_LOAD_OLDER_THRESHOLD_PX = 200;
const SCROLL_EPSILON_PX = 1;

export interface ChatScrollMetrics {
  scrollTop: number;
  clientHeight: number;
  scrollHeight: number;
}

/** Return whether a vertical scroll container is within the bottom pin threshold. */
export function isNearBottom({ scrollTop, clientHeight, scrollHeight }: ChatScrollMetrics): boolean {
  if (!Number.isFinite(scrollTop) || !Number.isFinite(clientHeight) || !Number.isFinite(scrollHeight)) {
    return true;
  }
  const maxScrollTop = Math.max(0, scrollHeight - clientHeight);
  if (maxScrollTop <= 0) return true;
  return Math.max(0, maxScrollTop - scrollTop) < CHAT_SCROLL_PIN_THRESHOLD_PX;
}

/** Return whether the scroll container should auto-load older messages. */
export function shouldLoadOlder(
  scrollTop: number,
  hasMore: boolean,
  loadingOlder: boolean,
  loadOlderError: string,
): boolean {
  if (!hasMore || loadingOlder || Boolean(loadOlderError)) return false;
  if (!Number.isFinite(scrollTop)) return false;
  return scrollTop <= CHAT_LOAD_OLDER_THRESHOLD_PX;
}

/** Merge a newly polled latest page into the currently loaded thread without dropping older history. */
export function mergeLatestThread(current: ChatThread | null, incoming: ChatThread): ChatThread {
  if (!current || current.conversation.id !== incoming.conversation.id) {
    return incoming;
  }
  if (current.messages.length === 0 || incoming.messages.length === 0) {
    return incoming;
  }
  const currentFirst = current.messages[0];
  const incomingFirst = incoming.messages[0];
  const keepOlderCursor = currentFirst !== undefined && incomingFirst !== undefined && currentFirst.id < incomingFirst.id;

  // Keep already-loaded older history strictly before the incoming window;
  // treat the incoming latest page as authoritative for ids >= incomingFirst.id
  // so omitted rows (e.g. a failed compaction) are dropped cleanly.
  const olderPrefix = incomingFirst !== undefined
    ? current.messages.filter((m) => m.id < incomingFirst.id)
    : [];
  const messages = [...olderPrefix, ...incoming.messages].sort((a, b) => a.id - b.id);

  return {
    ...incoming,
    messages,
    has_more: keepOlderCursor ? Boolean(current.has_more) : Boolean(incoming.has_more),
    next_before: keepOlderCursor ? (current.next_before ?? null) : (incoming.next_before ?? null),
  };
}

/** Prepend an older cursor page onto the current thread while deduplicating by id and keeping live state. */
export function mergeOlderThreadPage(
  current: ChatThread | null,
  conversationId: string,
  older: ChatThread,
  expectedBefore?: number | null,
): ChatThread | null {
  if (!current || current.conversation.id !== conversationId || older.conversation.id !== conversationId) {
    return current;
  }
  if (expectedBefore != null && current.next_before !== expectedBefore) {
    return current;
  }
  const byId = new Map<number, ChatMessage>();
  for (const m of older.messages) byId.set(m.id, m);
  // Existing entries are newer snapshots; never regress them with an older page fetch.
  for (const m of current.messages) byId.set(m.id, m);
  const messages = [...byId.values()].sort((a, b) => a.id - b.id);
  return {
    ...current,
    messages,
    has_more: Boolean(older.has_more),
    next_before: older.next_before ?? null,
  };
}

export interface ChatScrollTracker {
  isPinned(): boolean;
  onConversationChange(conversationId: string): boolean;
  onMessageCountOrSendingChange(): boolean;
  onOlderPrepended(metrics: ChatScrollMetrics): void;
  onLiveContentChange(): boolean;
  onScroll(metrics: ChatScrollMetrics): void;
  onContentResized(metrics: ChatScrollMetrics): boolean;
  onProgrammaticScrollToBottom(metrics: ChatScrollMetrics): void;
}

/**
 * Pure scroll-pinning state machine for the web chat message list.
 * Keeps the viewport anchored to the latest message across conversation entry/switches
 * and async layout expansions (images, HTML artifacts, long markdown), while preserving
 * the user's reading position when they scroll up.
 */
export function createChatScrollTracker(): ChatScrollTracker {
  let conversationId: string | null = null;
  let pinned = true;
  let lastScrollTop: number | null = null;
  let lastScrollHeight: number | null = null;

  return {
    isPinned() {
      return pinned;
    },

    onConversationChange(nextConversationId: string) {
      if (conversationId === nextConversationId) return false;
      conversationId = nextConversationId;
      pinned = true;
      lastScrollTop = null;
      lastScrollHeight = null;
      return true;
    },

    onMessageCountOrSendingChange() {
      pinned = true;
      return true;
    },

    onOlderPrepended(metrics: ChatScrollMetrics) {
      pinned = isNearBottom(metrics);
      lastScrollTop = metrics.scrollTop;
      lastScrollHeight = metrics.scrollHeight;
    },

    onLiveContentChange() {
      return pinned;
    },

    onScroll(metrics: ChatScrollMetrics) {
      const { scrollTop, clientHeight, scrollHeight } = metrics;
      if (!Number.isFinite(scrollTop) || !Number.isFinite(clientHeight) || !Number.isFinite(scrollHeight)) {
        return;
      }
      const userDidNotScrollUp = lastScrollTop !== null && scrollTop >= lastScrollTop - SCROLL_EPSILON_PX;
      const contentGrew = lastScrollHeight !== null && scrollHeight > lastScrollHeight + SCROLL_EPSILON_PX;
      if (pinned && userDidNotScrollUp && contentGrew) {
        lastScrollTop = scrollTop;
        return;
      }
      pinned = isNearBottom(metrics);
      lastScrollTop = scrollTop;
      lastScrollHeight = scrollHeight;
    },

    onContentResized(metrics: ChatScrollMetrics) {
      const { scrollTop, clientHeight, scrollHeight } = metrics;
      if (!Number.isFinite(scrollTop) || !Number.isFinite(clientHeight) || !Number.isFinite(scrollHeight)) {
        return false;
      }
      if (!pinned) {
        lastScrollTop = scrollTop;
        lastScrollHeight = scrollHeight;
        return false;
      }
      const userScrolledUp =
        lastScrollTop !== null &&
        scrollTop < lastScrollTop - SCROLL_EPSILON_PX &&
        !isNearBottom(metrics);
      if (userScrolledUp) {
        pinned = false;
        lastScrollTop = scrollTop;
        lastScrollHeight = scrollHeight;
        return false;
      }
      const maxScrollTop = Math.max(0, scrollHeight - clientHeight);
      const needsScroll = maxScrollTop - scrollTop > SCROLL_EPSILON_PX;
      lastScrollTop = scrollTop;
      lastScrollHeight = scrollHeight;
      return needsScroll;
    },

    onProgrammaticScrollToBottom(metrics: ChatScrollMetrics) {
      pinned = true;
      lastScrollTop = metrics.scrollTop;
      lastScrollHeight = metrics.scrollHeight;
    },
  };
}
