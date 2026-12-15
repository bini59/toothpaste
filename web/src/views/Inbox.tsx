import { useEffect, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  AlertTriangle,
  Bell,
  Bot,
  CheckCheck,
  ChevronDown,
  ChevronRight,
  CircleHelp,
  type LucideIcon,
  MessageSquare,
  Milestone,
  RefreshCw,
  Rocket,
  Settings,
  Sprout,
  Timer,
} from "lucide-react";
import { Badge, Button, Card, SegmentedControl, cn } from "../ui";
import { getJson, postJson } from "../api";
import { projectHref } from "../app/navigation";
import {
  type InboxPriorityFilter,
  type ResolvedAlert,
  isReviewNotificationKind,
  normalizeNotificationPriority,
  notificationKindLabel,
  partitionInbox,
  PRIORITY_META,
} from "../app/notifications";
import { invalidateNotificationQueries, queryErrorMessage, queryKeys } from "../app/query";
import { streamPollingInterval, useStreamConnected } from "../app/stream";
import { ago } from "../lib";
import type { InboxItem, InboxResponse } from "../types";
import { UnreadBadge } from "./chat/ConversationList";

const KIND_ICON: Record<string, LucideIcon> = {
  blocked: CircleHelp,
  deploy_failed: AlertTriangle,
  update_failed: AlertTriangle,
  routine_failed: AlertTriangle,
  ms_ready: Milestone,
  review_approved: Bot,
  gardener_proposal: Sprout,
  deploy_done: Rocket,
  ms_status_skipped: Milestone,
  review_changes: Bot,
  gardener_ticket: Sprout,
  routine_done: Timer,
  update_skipped: RefreshCw,
  review: Bot,
  deploy: Rocket,
  routine: Timer,
  gardener: Sprout,
};

function kindIcon(kind: string): LucideIcon {
  return KIND_ICON[kind] ?? Bell;
}

/** 수신함 (TP-103, TOOTHPASTE-286): 중요도 구역(지금 봐야 함 / 채팅 답장 / 참고 알림) 분리 및 필터링. */
export function Inbox({ onChanged }: { onChanged: () => void }) {
  const queryClient = useQueryClient();
  const streamConnected = useStreamConnected();
  const [actionError, setActionError] = useState("");
  const [busy, setBusy] = useState(false);
  const [priorityFilter, setPriorityFilter] = useState<InboxPriorityFilter>("all");
  const [kindFilter, setKindFilter] = useState<string>("all");
  const [infoExpanded, setInfoExpanded] = useState<boolean | null>(null);
  const [confirmReadAll, setConfirmReadAll] = useState(false);
  // Browser notification permission (TP-134). The app checks for new alerts across all screens.
  const [perm, setPerm] = useState(() => (typeof Notification === "undefined" ? undefined : Notification.permission));

  const query = useQuery<InboxResponse>({
    queryKey: queryKeys.inbox(),
    queryFn: ({ signal }) => getJson<InboxResponse>("/api/chat/inbox", signal),
    refetchInterval: streamPollingInterval(streamConnected, 15_000),
  });

  const items = query.data?.items ?? null;
  const alerts = query.data?.notifications ?? [];
  const pushMinPriority = normalizeNotificationPriority(query.data?.notifications_push_min_priority, "action");
  const error = actionError || (query.error ? queryErrorMessage(query.error) : "");

  const {
    summary,
    chatCount,
    totalAll,
    urgentAlerts,
    infoAlertsAll,
    nonUrgentAlerts,
    kindChips,
    attentionAlerts,
    chatItems,
    infoAlerts,
    autoExpandInfo,
  } = partitionInbox(items ?? [], alerts, { priority: priorityFilter, kind: kindFilter });

  useEffect(() => {
    if (kindFilter !== "all" && !kindChips.some((c) => c.kind === kindFilter)) {
      setKindFilter("all");
    }
  }, [kindFilter, kindChips]);

  useEffect(() => {
    if (confirmReadAll && urgentAlerts.length === 0) {
      setConfirmReadAll(false);
    }
  }, [confirmReadAll, urgentAlerts.length]);

  const refresh = async () => {
    await invalidateNotificationQueries(queryClient);
    onChanged();
  };

  const readInfoOnly = async () => {
    if (!infoAlertsAll.length) return;
    setBusy(true);
    try {
      await postJson("/api/notifications/read-all", {
        upto: Math.max(...infoAlertsAll.map((a) => a.id)),
        priority: "info",
      });
      setActionError("");
      setConfirmReadAll(false);
    } catch (e) {
      setActionError((e as Error).message);
    } finally {
      setBusy(false);
      await refresh();
    }
  };

  const readAll = async ({ includeUrgent }: { includeUrgent: boolean }) => {
    const targetAlerts = includeUrgent ? alerts : nonUrgentAlerts;
    const chatItemsPayload = (items ?? []).map((i) => ({ id: i.id, upto: i.last_id }));
    if (!chatItemsPayload.length && !targetAlerts.length) {
      setConfirmReadAll(false);
      return;
    }
    setBusy(true);
    try {
      const body: Record<string, unknown> = { items: chatItemsPayload };
      if (targetAlerts.length > 0) {
        body.notifications_upto = Math.max(...targetAlerts.map((a) => a.id));
        if (!includeUrgent) {
          // Omit notifications_priority when targetAlerts is empty so backend never runs an unbounded read_all.
          body.notifications_priority = ["action", "info"];
        }
      }
      await postJson("/api/chat/read-all", body);
      setActionError("");
      setConfirmReadAll(false);
    } catch (e) {
      setActionError((e as Error).message);
    } finally {
      setBusy(false);
      await refresh();
    }
  };

  const handleReadAllClick = () => {
    if (!totalAll) return;
    if (urgentAlerts.length > 0) {
      setConfirmReadAll(true);
      return;
    }
    void readAll({ includeUrgent: false });
  };

  // the link navigates on its own (a PR in a new tab, a dashboard page here); the read mark goes along
  const readAlert = (id: number) =>
    postJson("/api/notifications/read", { id })
      .catch(() => {})
      .finally(() => {
        void refresh();
      });

  const showInfoBody = infoExpanded ?? autoExpandInfo;
  const attentionUrgentCount = attentionAlerts.filter((a) => a.resolvedPriority === "urgent").length;
  const attentionActionCount = attentionAlerts.filter((a) => a.resolvedPriority === "action").length;
  const hasVisibleRows = attentionAlerts.length > 0 || chatItems.length > 0 || infoAlerts.length > 0;
  const infoOnlyDefaultView =
    priorityFilter === "all" &&
    kindFilter === "all" &&
    attentionAlerts.length === 0 &&
    chatItems.length === 0 &&
    infoAlerts.length > 0;

  return (
    <div className="mx-auto max-w-3xl">
      <div className="mb-3 flex flex-wrap items-center gap-2">
        <div className="flex min-w-0 flex-1 flex-wrap items-center gap-x-3 gap-y-1">
          <h1 className="whitespace-nowrap text-base font-bold text-text-main sm:text-lg">수신함</h1>
          <a
            href="#settings/notifications"
            className="inline-flex items-center gap-1 rounded-md px-1.5 py-0.5 text-xs text-text-muted transition-colors hover:bg-grey-100 hover:text-text-main"
          >
            <Settings className="h-3.5 w-3.5 shrink-0" />
            <span>브라우저 알림: {PRIORITY_META[pushMinPriority].optionLabel}</span>
          </a>
        </div>
        <div className="flex flex-wrap items-center gap-2">
          {perm === "default" && (
            <Button size="sm" variant="secondary" onClick={() => Notification.requestPermission().then(setPerm)}>
              <Bell className="h-4 w-4" /> 알림 켜기
            </Button>
          )}
          {perm === "denied" && (
            <span className="text-xs text-text-muted">브라우저 알림이 차단됨 (사이트 설정에서 허용)</span>
          )}
          <Button
            size="sm"
            variant="secondary"
            onClick={readInfoOnly}
            disabled={busy || infoAlertsAll.length === 0}
            title="긴급·조치 필요 알림과 채팅 답장은 남기고 참고 알림만 읽음 처리해요"
          >
            <CheckCheck className="h-4 w-4" />
            {infoAlertsAll.length > 0 ? `참고만 모두 읽음 (${infoAlertsAll.length})` : "참고만 모두 읽음"}
          </Button>
          <Button size="sm" variant="secondary" onClick={handleReadAllClick} disabled={busy || totalAll === 0}>
            <CheckCheck className="h-4 w-4" /> 모두 읽음
          </Button>
        </div>
      </div>

      {confirmReadAll && urgentAlerts.length > 0 && (
        <Card className="mb-3 border-warning-200 bg-warning-50 p-3.5" role="region" aria-label="모두 읽음 확인">
          <div className="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
            <p className="text-xs leading-relaxed text-warning-900 sm:text-sm">
              긴급 알림 <strong className="font-semibold">{urgentAlerts.length}건</strong>(답변 필요·실패 등)이 남아 있어요.
              실수로 지워지지 않게 긴급 알림을 남기고 나머지만 읽음 처리할 수 있어요.
            </p>
            <div className="flex shrink-0 flex-wrap items-center gap-2">
              <Button
                size="sm"
                variant="primary"
                disabled={busy || (nonUrgentAlerts.length === 0 && (items?.length ?? 0) === 0)}
                onClick={() => void readAll({ includeUrgent: false })}
              >
                긴급 제외하고 읽음
              </Button>
              <Button
                size="sm"
                variant="secondary"
                disabled={busy}
                onClick={() => void readAll({ includeUrgent: true })}
              >
                긴급 포함 모두 읽음
              </Button>
              <Button size="sm" variant="secondary" disabled={busy} onClick={() => setConfirmReadAll(false)}>
                취소
              </Button>
            </div>
          </div>
        </Card>
      )}

      {error && (
        <p role="alert" className="mb-2 text-sm text-danger-700">
          {error}
        </p>
      )}

      {!items ? (
        !error && <p className="text-sm text-text-muted">불러오는 중…</p>
      ) : totalAll === 0 ? (
        <Card className="px-4 py-8 text-center text-sm text-text-muted">안 읽은 답이나 알림이 없어요</Card>
      ) : (
        <div className="space-y-4">
          <div className="space-y-2">
            <SegmentedControl<InboxPriorityFilter>
              aria-label="중요도 필터"
              size="sm"
              value={priorityFilter}
              onChange={(next) => {
                setPriorityFilter(next);
                setKindFilter("all");
                setInfoExpanded(null);
              }}
              options={[
                { value: "all", label: `전체 ${totalAll}` },
                { value: "urgent", label: `긴급 ${summary.urgent}` },
                { value: "action", label: `조치 필요 ${summary.action}` },
                { value: "chat", label: `채팅 ${chatCount}` },
                { value: "info", label: `참고 ${summary.info}` },
              ]}
            />
            {kindChips.length > 0 && (
              <div role="group" aria-label="세부 종류 필터" className="flex flex-wrap items-center gap-1.5">
                <button
                  type="button"
                  aria-pressed={kindFilter === "all"}
                  onClick={() => {
                    setKindFilter("all");
                    setInfoExpanded(null);
                  }}
                  className={cn(
                    "inline-flex cursor-pointer items-center gap-1 rounded-full border px-2.5 py-1 text-xs font-medium outline-none transition-colors focus-visible:ring-2 focus-visible:ring-primary-200",
                    kindFilter === "all"
                      ? "border-primary-300 bg-primary-50 text-primary-700"
                      : "border-border bg-surface text-text-muted hover:bg-grey-50 hover:text-text-main",
                  )}
                >
                  전체 종류
                </button>
                {kindChips.map((chip) => {
                  const Icon = kindIcon(chip.kind);
                  const active = kindFilter === chip.kind;
                  return (
                    <button
                      key={chip.kind}
                      type="button"
                      aria-pressed={active}
                      onClick={() => {
                        setKindFilter(active ? "all" : chip.kind);
                        setInfoExpanded(null);
                      }}
                      className={cn(
                        "inline-flex cursor-pointer items-center gap-1.5 rounded-full border px-2.5 py-1 text-xs font-medium outline-none transition-colors focus-visible:ring-2 focus-visible:ring-primary-200",
                        active
                          ? "border-primary-300 bg-primary-50 text-primary-700"
                          : "border-border bg-surface text-text-muted hover:bg-grey-50 hover:text-text-main",
                      )}
                    >
                      <Icon className="h-3.5 w-3.5 shrink-0" />
                      <span>{chip.label}</span>
                      <span className="tabular-nums">{chip.count}</span>
                    </button>
                  );
                })}
              </div>
            )}
          </div>

          {!hasVisibleRows ? (
            <Card className="space-y-2 px-4 py-8 text-center text-sm text-text-muted">
              <p>선택한 필터에 맞는 항목이 없어요</p>
              <Button
                size="sm"
                variant="secondary"
                onClick={() => {
                  setPriorityFilter("all");
                  setKindFilter("all");
                  setInfoExpanded(null);
                }}
              >
                필터 초기화
              </Button>
            </Card>
          ) : (
            <>
              {infoOnlyDefaultView && (
                <Card className="px-4 py-4 text-center text-sm text-text-muted">
                  지금 바로 조치할 알림이나 새 채팅 답장이 없어요. 아래 참고 알림을 펼쳐 보거나 &apos;참고만 모두 읽음&apos;으로 정리할 수 있어요.
                </Card>
              )}

              {attentionAlerts.length > 0 && (
                <section aria-label="지금 봐야 함" className="space-y-2">
                  <div className="flex flex-wrap items-center gap-2">
                    <h2 className="text-sm font-bold text-text-main">지금 봐야 함</h2>
                    {attentionUrgentCount > 0 && <Badge status="danger">긴급 {attentionUrgentCount}</Badge>}
                    {attentionActionCount > 0 && <Badge status="warning">조치 필요 {attentionActionCount}</Badge>}
                  </div>
                  <Card className="overflow-hidden">
                    <ul className="divide-y divide-border">
                      {attentionAlerts.map((a) => (
                        <AlertRow key={`n${a.id}`} a={a} onOpen={() => readAlert(a.id)} />
                      ))}
                    </ul>
                  </Card>
                </section>
              )}

              {chatItems.length > 0 && (
                <section aria-label="채팅 답장" className="space-y-2">
                  <div className="flex items-center gap-2">
                    <h2 className="text-sm font-bold text-text-main">채팅 답장</h2>
                    <Badge status="info">{chatItems.length}</Badge>
                  </div>
                  <Card className="overflow-hidden">
                    <ul className="divide-y divide-border">
                      {chatItems.map((item) => (
                        <ChatRow key={`c${item.id}`} item={item} />
                      ))}
                    </ul>
                  </Card>
                </section>
              )}

              {infoAlerts.length > 0 && (
                <section aria-label="참고 알림">
                  <Card className="overflow-hidden">
                    <button
                      type="button"
                      aria-expanded={showInfoBody}
                      onClick={() => setInfoExpanded(!showInfoBody)}
                      className="flex w-full cursor-pointer items-center gap-2 px-4 py-3 text-left outline-none transition-colors hover:bg-grey-50 focus-visible:ring-2 focus-visible:ring-primary-200"
                    >
                      {showInfoBody ? (
                        <ChevronDown className="h-4 w-4 shrink-0 text-text-muted" />
                      ) : (
                        <ChevronRight className="h-4 w-4 shrink-0 text-text-muted" />
                      )}
                      <span className="text-sm font-bold text-text-main">참고 알림</span>
                      <Badge status="draft">참고 {infoAlerts.length}</Badge>
                      {!showInfoBody && (
                        <span className="ml-auto text-xs text-text-muted">기본 접힘 · 눌러서 펼치기</span>
                      )}
                    </button>
                    {showInfoBody && (
                      <ul className="divide-y divide-border border-t border-border">
                        {infoAlerts.map((a) => (
                          <AlertRow key={`n${a.id}`} a={a} onOpen={() => readAlert(a.id)} />
                        ))}
                      </ul>
                    )}
                  </Card>
                </section>
              )}
            </>
          )}
        </div>
      )}
    </div>
  );
}

function ChatRow({ item: i }: { item: InboxItem }) {
  return (
    <li>
      <a href={projectHref(i.project_id, "chat", i.id)} className="block px-4 py-3 transition-colors hover:bg-grey-50">
        <span className="flex items-center gap-2 text-sm">
          <MessageSquare className="h-4 w-4 shrink-0 text-primary" />
          <span className="shrink-0 text-xs font-medium text-text-muted">{i.project}</span>
          <span className="line-clamp-2 min-w-0 flex-1 font-bold break-words text-text-main" title={i.title}>
            {i.title}
          </span>
          <UnreadBadge n={i.unread} />
          <span className="shrink-0 text-[11px] text-text-muted">{ago(i.at)}</span>
        </span>
        <span className="mt-1 block truncate pl-6 text-xs text-text-muted">
          {i.failed && <span className="text-danger-700">중단됨 · </span>}
          {i.preview}
        </span>
      </a>
    </li>
  );
}

function AlertRow({ a, onOpen }: { a: ResolvedAlert; onOpen: () => void }) {
  const Icon = kindIcon(a.kind);
  const label = notificationKindLabel(a.kind);
  const priority = a.resolvedPriority;
  const priorityMeta = PRIORITY_META[priority];
  const blocked = a.kind === "blocked";
  // An older alert can outlive the ticket row. Its saved title starts with the ticket key.
  const title = blocked ? a.ticket_key || a.title.match(/^(.+?) 답변 필요:/)?.[1] || "티켓 정보 없음" : a.title;
  const external = /^https?:/.test(a.href);
  const accentCls =
    priority === "urgent"
      ? "border-l-4 border-l-danger-500"
      : priority === "action"
        ? "border-l-4 border-l-warning-400"
        : "";
  const iconCls =
    priority === "urgent" ? "text-danger-600" : priority === "action" ? "text-warning-600" : "text-text-muted";

  return (
    <li className={cn("flex items-start gap-2 pr-4 transition-colors hover:bg-grey-50", accentCls)}>
      <a
        href={a.href}
        onClick={onOpen}
        onAuxClick={onOpen}
        {...(external ? { target: "_blank", rel: "noreferrer" } : {})}
        className="block min-w-0 flex-1 py-3 pl-4"
      >
        <span className="flex flex-wrap items-center gap-x-2 gap-y-1 text-sm">
          <Icon className={cn("h-4 w-4 shrink-0", iconCls)} />
          <Badge status={priorityMeta.badgeStatus}>{priorityMeta.label}</Badge>
          <span className="shrink-0 text-xs font-medium text-text-muted">{label}</span>
          <span className="line-clamp-2 min-w-0 flex-1 font-bold break-words text-text-main" title={title}>
            {title}
          </span>
          <span className="shrink-0 text-[11px] text-text-muted">{ago(a.ts)}</span>
        </span>
        {!blocked && a.body && (
          <span className="mt-1 block truncate pl-6 text-xs text-text-muted" title={a.body}>
            {a.body}
          </span>
        )}
      </a>
      {isReviewNotificationKind(a.kind) && a.pr_url && a.pr_url !== a.href && (
        <a
          href={a.pr_url}
          target="_blank"
          rel="noreferrer"
          className="mt-3 shrink-0 text-[11px] text-text-muted underline hover:text-text-main"
        >
          PR
        </a>
      )}
      {(isReviewNotificationKind(a.kind) || (blocked && a.ticket_url !== a.href)) && a.ticket_url && (
        <a
          href={a.ticket_url}
          target="_blank"
          rel="noreferrer"
          className="mt-3 shrink-0 text-[11px] text-text-muted underline hover:text-text-main"
        >
          티켓
        </a>
      )}
    </li>
  );
}
