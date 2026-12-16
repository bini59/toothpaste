export const CHAT_SCROLL_PIN_THRESHOLD_PX = 64;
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

export interface ChatScrollTracker {
  isPinned(): boolean;
  onConversationChange(conversationId: string): boolean;
  onMessageCountOrSendingChange(): boolean;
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
