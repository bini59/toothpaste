import type { Status } from "../lib";
import type {
  InboxItem,
  InboxNotification,
  NotificationKind,
  NotificationPriority,
  NotificationSummary,
  Project,
} from "../types";

export const NOTIFICATION_PRIORITIES: readonly NotificationPriority[] = ["urgent", "action", "info"];

const PRIORITY_RANK: Record<NotificationPriority, number> = {
  info: 0,
  action: 1,
  urgent: 2,
};

export const PRIORITY_META: Record<
  NotificationPriority,
  { label: string; badgeStatus: Status; optionLabel: string; description: string }
> = {
  urgent: {
    label: "긴급",
    badgeStatus: "danger",
    optionLabel: "긴급만",
    description: "답변 필요(막힘) · 배포/자동화/업데이트 실패",
  },
  action: {
    label: "조치 필요",
    badgeStatus: "warning",
    optionLabel: "조치 필요 이상 (기본)",
    description: "긴급 + 리뷰 승인 · 마일스톤 완료 대기 · 정원사 제안",
  },
  info: {
    label: "참고",
    badgeStatus: "draft",
    optionLabel: "모든 알림 (참고 포함)",
    description: "배포 완료 · 리뷰 수정 요청 · 자동화 완료 · 정원사 티켓 · 업데이트 건너뜀 포함",
  },
};

const NOTIFICATION_KIND_ORDER: readonly NotificationKind[] = [
  "blocked",
  "deploy_failed",
  "routine_failed",
  "update_failed",
  "ms_ready",
  "review_approved",
  "gardener_proposal",
  "agent_stalled",
  "deploy_done",
  "ms_status_skipped",
  "review_changes",
  "gardener_ticket",
  "routine_done",
  "update_skipped",
  "review",
  "deploy",
  "routine",
  "gardener",
];

const KIND_ORDER_INDEX = new Map<string, number>(
  NOTIFICATION_KIND_ORDER.map((kind, index) => [kind, index]),
);

const NOTIFICATION_KIND_META: Record<
  NotificationKind,
  { label: string; defaultPriority: NotificationPriority }
> = {
  blocked: { label: "답변 필요", defaultPriority: "urgent" },
  deploy_failed: { label: "배포 실패", defaultPriority: "urgent" },
  update_failed: { label: "업데이트 실패", defaultPriority: "urgent" },
  routine_failed: { label: "자동화 실패", defaultPriority: "urgent" },
  ms_ready: { label: "마일스톤", defaultPriority: "action" },
  review_approved: { label: "리뷰 승인", defaultPriority: "action" },
  gardener_proposal: { label: "정원사 제안", defaultPriority: "action" },
  agent_stalled: { label: "에이전트 정체", defaultPriority: "action" },
  deploy_done: { label: "배포 완료", defaultPriority: "info" },
  ms_status_skipped: { label: "마일스톤 상태 보류", defaultPriority: "info" },
  review_changes: { label: "리뷰 수정", defaultPriority: "info" },
  gardener_ticket: { label: "정원사 티켓", defaultPriority: "info" },
  routine_done: { label: "자동화 완료", defaultPriority: "info" },
  update_skipped: { label: "업데이트 건너뜀", defaultPriority: "info" },
  review: { label: "AI 리뷰", defaultPriority: "info" },
  deploy: { label: "배포", defaultPriority: "info" },
  routine: { label: "자동화", defaultPriority: "info" },
  gardener: { label: "정원사", defaultPriority: "info" },
};

const GRANULAR_KIND_PRIORITY = new Map<string, NotificationPriority>(
  (["blocked", "deploy_failed", "update_failed", "routine_failed", "ms_ready", "review_approved", "gardener_proposal", "agent_stalled", "deploy_done", "ms_status_skipped", "review_changes", "gardener_ticket", "routine_done", "update_skipped"] as const)
    .map((kind) => [kind, NOTIFICATION_KIND_META[kind].defaultPriority]),
);

export function notificationKindLabel(kind: string): string {
  const meta = NOTIFICATION_KIND_META[kind as NotificationKind];
  if (meta) return meta.label;
  return kind || "알림";
}

export function normalizeNotificationPriority(
  value: unknown,
  fallback: NotificationPriority = "action",
): NotificationPriority {
  return value === "urgent" || value === "action" || value === "info" ? value : fallback;
}

/** Mirror ticket_pilot/storage/records.py infer_notification_priority for legacy rows or mocks without priority. */
function inferNotificationPriority(
  kind: string | null | undefined,
  title?: string | null,
): NotificationPriority {
  const k = (kind || "").trim();
  const t = title || "";
  const tl = t.toLowerCase();
  if ((k === "review" || k === "review_changes") && (t.includes("막힘") || tl.includes("blocked"))) {
    return "urgent";
  }
  const direct = GRANULAR_KIND_PRIORITY.get(k);
  if (direct) return direct;
  if (k === "deploy") {
    return t.includes("실패") || tl.includes("failed") || tl.includes("error") ? "urgent" : "info";
  }
  if (k === "routine") {
    return t.includes("실패") || t.includes("시간 초과") || tl.includes("failed") || tl.includes("timeout")
      ? "urgent"
      : "info";
  }
  if (k === "review") {
    return t.includes("승인") || tl.includes("approve") ? "action" : "info";
  }
  if (k === "gardener") {
    return t.includes("제안") || t.includes("승인 대기") || tl.includes("proposal") ? "action" : "info";
  }
  return "info";
}

export function resolveNotificationPriority(
  alert: Pick<InboxNotification, "kind" | "title"> & { priority?: string | null },
): NotificationPriority {
  if (alert.priority === "urgent" || alert.priority === "action" || alert.priority === "info") {
    return alert.priority;
  }
  return inferNotificationPriority(alert.kind, alert.title);
}

export function isReviewNotificationKind(kind: string): boolean {
  return kind === "review" || kind === "review_approved" || kind === "review_changes";
}

/** @testonly */
export function meetsNotificationPriority(
  priority: NotificationPriority,
  minPriority: NotificationPriority = "action",
): boolean {
  return PRIORITY_RANK[priority] >= PRIORITY_RANK[minPriority];
}

/**
 * Select new alerts above `seenId` that satisfy `minPriority`, while advancing the watermark
 * across all unseen alerts (including info) so lowering the threshold later never replays old alerts.
 */
export function selectBrowserPushAlerts(
  notifications: readonly InboxNotification[],
  seenId: number,
  minPriority: NotificationPriority,
): { nextSeenId: number | null; toPush: InboxNotification[] } {
  const fresh = notifications.filter((a) => a.id > seenId).sort((a, b) => a.id - b.id);
  const latest = fresh.at(-1);
  if (!latest) return { nextSeenId: null, toPush: [] };
  const nextSeenId = latest.id;
  const toPush = fresh.filter((a) => meetsNotificationPriority(resolveNotificationPriority(a), minPriority));
  return { nextSeenId, toPush };
}

function summarizeNotifications(alerts: readonly InboxNotification[]): NotificationSummary {
  const counts: NotificationSummary = { total: 0, urgent: 0, action: 0, info: 0, actionable: 0 };
  for (const alert of alerts) {
    const p = resolveNotificationPriority(alert);
    counts.total += 1;
    counts[p] += 1;
  }
  counts.actionable = counts.urgent + counts.action;
  return counts;
}

export function summarizeInboxBadge(
  projects: readonly Pick<Project, "unread">[] | null,
  summary: NotificationSummary | null | undefined,
  fallbackUnread = 0,
): {
  count: number;
  chatUnread: number;
  urgent: number;
  action: number;
  info: number;
  actionable: number;
  label: string;
  status: string | undefined;
} {
  const chatUnread = (projects ?? []).reduce((n, p) => n + (p.unread || 0), 0);
  const urgent = summary ? summary.urgent : 0;
  const action = summary ? summary.action : 0;
  const info = summary ? summary.info : 0;
  const actionable = summary ? summary.actionable : fallbackUnread || 0;
  const count = chatUnread + actionable;
  const label = count > 0 ? `수신함 · ${count}` : "수신함";
  const parts: string[] = [];
  if (urgent > 0) parts.push(`긴급 ${urgent}`);
  if (action > 0) parts.push(`조치 ${action}`);
  if (chatUnread > 0) parts.push(`채팅 ${chatUnread}`);
  if (info > 0) parts.push(`참고 ${info}`);
  return {
    count,
    chatUnread,
    urgent,
    action,
    info,
    actionable,
    label,
    status: parts.length ? parts.join(" · ") : undefined,
  };
}

export type InboxPriorityFilter = "all" | "urgent" | "action" | "info" | "chat";
export type ResolvedAlert<TAlert extends InboxNotification = InboxNotification> = TAlert & {
  resolvedPriority: NotificationPriority;
};
export type InboxKindChip = {
  kind: string;
  label: string;
  count: number;
  priority: NotificationPriority;
};

function compareAlertsNewest(a: ResolvedAlert<InboxNotification>, b: ResolvedAlert<InboxNotification>): number {
  const tsDiff = (Date.parse(b.ts) || 0) - (Date.parse(a.ts) || 0);
  return tsDiff !== 0 ? tsDiff : b.id - a.id;
}

function compareAttentionAlerts(a: ResolvedAlert<InboxNotification>, b: ResolvedAlert<InboxNotification>): number {
  const rankDiff = PRIORITY_RANK[b.resolvedPriority] - PRIORITY_RANK[a.resolvedPriority];
  return rankDiff !== 0 ? rankDiff : compareAlertsNewest(a, b);
}

export function partitionInbox<
  TItem extends InboxItem = InboxItem,
  TAlert extends InboxNotification = InboxNotification,
>(
  items: readonly TItem[],
  alerts: readonly TAlert[],
  filter: { priority: InboxPriorityFilter; kind: string },
): {
  summary: NotificationSummary;
  chatCount: number;
  totalAll: number;
  urgentAlerts: ResolvedAlert<TAlert>[];
  actionAlerts: ResolvedAlert<TAlert>[];
  infoAlertsAll: ResolvedAlert<TAlert>[];
  nonUrgentAlerts: ResolvedAlert<TAlert>[];
  kindChips: InboxKindChip[];
  attentionAlerts: ResolvedAlert<TAlert>[];
  chatItems: TItem[];
  infoAlerts: ResolvedAlert<TAlert>[];
  autoExpandInfo: boolean;
} {
  const resolved: ResolvedAlert<TAlert>[] = alerts.map((a) => ({
    ...a,
    resolvedPriority: resolveNotificationPriority(a),
  }));
  const summary = summarizeNotifications(resolved);
  const chatCount = items.length;
  const totalAll = chatCount + resolved.length;

  const urgentAlerts = resolved.filter((a) => a.resolvedPriority === "urgent").sort(compareAttentionAlerts);
  const actionAlerts = resolved.filter((a) => a.resolvedPriority === "action").sort(compareAttentionAlerts);
  const infoAlertsAll = resolved.filter((a) => a.resolvedPriority === "info").sort(compareAlertsNewest);
  const nonUrgentAlerts = resolved.filter((a) => a.resolvedPriority !== "urgent").sort(compareAlertsNewest);

  const scopeAlerts =
    filter.priority === "chat"
      ? []
      : filter.priority === "all"
        ? resolved
        : resolved.filter((a) => a.resolvedPriority === filter.priority);

  const kindMap = new Map<string, InboxKindChip>();
  for (const a of scopeAlerts) {
    const existing = kindMap.get(a.kind);
    if (existing) {
      existing.count += 1;
      if (PRIORITY_RANK[a.resolvedPriority] > PRIORITY_RANK[existing.priority]) {
        existing.priority = a.resolvedPriority;
      }
    } else {
      kindMap.set(a.kind, {
        kind: a.kind,
        label: notificationKindLabel(a.kind),
        count: 1,
        priority: a.resolvedPriority,
      });
    }
  }
  const kindChips = [...kindMap.values()].sort((a, b) => {
    const ai = KIND_ORDER_INDEX.get(a.kind);
    const bi = KIND_ORDER_INDEX.get(b.kind);
    if (ai !== undefined && bi !== undefined) return ai - bi;
    if (ai !== undefined) return -1;
    if (bi !== undefined) return 1;
    return a.kind.localeCompare(b.kind);
  });

  const matchesKind = (a: ResolvedAlert<TAlert>) => filter.kind === "all" || a.kind === filter.kind;

  const attentionAlerts =
    filter.priority === "all" || filter.priority === "urgent" || filter.priority === "action"
      ? resolved
          .filter(
            (a) =>
              (a.resolvedPriority === "urgent" || a.resolvedPriority === "action") &&
              (filter.priority === "all" || a.resolvedPriority === filter.priority) &&
              matchesKind(a),
          )
          .sort(compareAttentionAlerts)
      : [];

  const chatItems =
    (filter.priority === "all" || filter.priority === "chat") && filter.kind === "all"
      ? [...items].sort((a, b) => (Date.parse(b.at) || 0) - (Date.parse(a.at) || 0))
      : [];

  const infoAlerts =
    filter.priority === "all" || filter.priority === "info"
      ? infoAlertsAll.filter(matchesKind)
      : [];

  const autoExpandInfo =
    filter.priority === "info" ||
    (filter.kind !== "all" && infoAlerts.length > 0 && attentionAlerts.length === 0);

  return {
    summary,
    chatCount,
    totalAll,
    urgentAlerts,
    actionAlerts,
    infoAlertsAll,
    nonUrgentAlerts,
    kindChips,
    attentionAlerts,
    chatItems,
    infoAlerts,
    autoExpandInfo,
  };
}
