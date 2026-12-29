import { type MouseEvent, useCallback, useEffect, useMemo, useState } from "react";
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
import {
  isExternalHttpUrl,
  markMultiProfileAllRead,
  markMultiProfileInfoRead,
  markTargetRead,
  mergeMultiProfileInbox,
  multiInboxStore,
  openUnifiedInboxItem,
  type ProfileInboxState,
  sanitizeInboxHref,
  summarizeProfileInbox,
  type UnifiedInboxChatItem,
  type UnifiedInboxNotification,
  type UnifiedInboxTarget,
  useMultiProfileInbox,
} from "../app/multiInbox";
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
import {
  PROFILE_COLOR_STYLES,
  type ProfileColor,
  profileDisplayName,
  type ServerProfile,
  setActiveProfile,
  useActiveProfile,
  useProfiles,
} from "../app/profiles";
import { invalidateNotificationQueries, profileQueryRegistry, queryErrorMessage, queryKeys } from "../app/query";
import { clearRemoteObjectUrls } from "../app/remoteFiles";
import { streamPollingInterval, useStreamConnected } from "../app/stream";
import { ago } from "../lib";
import type { InboxItem, InboxResponse } from "../types";
import { UnreadBadge } from "./chat/ConversationList";

export type InboxScope = "current" | "all";

const KIND_ICON: Record<string, LucideIcon> = {
  blocked: CircleHelp,
  deploy_failed: AlertTriangle,
  update_failed: AlertTriangle,
  routine_failed: AlertTriangle,
  ms_ready: Milestone,
  review_approved: Bot,
  gardener_proposal: Sprout,
  agent_stalled: AlertTriangle,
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

function isPrimaryUnmodifiedClick(e: MouseEvent<HTMLAnchorElement>): boolean {
  return !e.metaKey && !e.ctrlKey && !e.shiftKey && !e.altKey && e.button === 0;
}

/** 수신함 (TP-103, TOOTHPASTE-286, TOOTHPASTE-358): 현재 서버 / 전체 서버 통합 보기, 중요도 구역 분리 및 원클릭 프로필 점프. */
export function Inbox({
  onChanged,
  onSelectProfile,
  initialScope = "current",
  profileInboxesOverride,
}: {
  onChanged: () => void;
  onSelectProfile?: (id: string) => void;
  initialScope?: InboxScope;
  profileInboxesOverride?: Readonly<Record<string, ProfileInboxState>>;
}) {
  const queryClient = useQueryClient();
  const streamConnected = useStreamConnected();
  const profiles = useProfiles();
  const activeProfile = useActiveProfile();
  const storeInboxes = useMultiProfileInbox();
  const profileInboxes = profileInboxesOverride ?? storeInboxes;

  const [scope, setScope] = useState<InboxScope>(initialScope);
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

  useEffect(() => {
    if (query.data && !profileInboxesOverride) {
      multiInboxStore.ingestProfileInbox(activeProfile.id, query.data);
    }
  }, [activeProfile.id, profileInboxesOverride, query.data]);

  const selectProfile = useCallback(
    (id: string) => {
      if (onSelectProfile) {
        onSelectProfile(id);
      } else {
        clearRemoteObjectUrls();
        setActiveProfile(id);
      }
    },
    [onSelectProfile],
  );

  const items = query.data?.items ?? null;
  const alerts = query.data?.notifications ?? [];
  const pushMinPriority = normalizeNotificationPriority(query.data?.notifications_push_min_priority, "action");

  const effectiveInboxes = useMemo(() => {
    if (scope !== "all") return profileInboxes;
    const next: Record<string, ProfileInboxState> = { ...profileInboxes };
    const activeEntry = next[activeProfile.id];
    const canFallbackToQuery =
      !activeEntry || activeEntry.status === "idle" || activeEntry.status === "loading";
    if (query.data && canFallbackToQuery) {
      next[activeProfile.id] = {
        profileId: activeProfile.id,
        status: "online",
        data: query.data,
        badge: summarizeProfileInbox(query.data),
        error: "",
        updatedAt: query.dataUpdatedAt || null,
        streamConnected,
      };
    }
    return next;
  }, [activeProfile.id, profileInboxes, query.data, query.dataUpdatedAt, scope, streamConnected]);

  const currentPartition = useMemo(
    () => partitionInbox(items ?? [], alerts, { priority: priorityFilter, kind: kindFilter }),
    [alerts, items, kindFilter, priorityFilter],
  );

  const mergedPartition = useMemo(
    () =>
      scope === "all"
        ? mergeMultiProfileInbox(profiles, effectiveInboxes, { priority: priorityFilter, kind: kindFilter })
        : null,
    [effectiveInboxes, kindFilter, priorityFilter, profiles, scope],
  );

  const activePartition = mergedPartition ?? currentPartition;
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
  } = activePartition;

  const error = actionError || (scope === "current" && query.error ? queryErrorMessage(query.error) : "");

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

  const refresh = useCallback(async () => {
    await invalidateNotificationQueries(queryClient);
    if (scope === "all") {
      await multiInboxStore.refreshAll();
    } else {
      void multiInboxStore.refreshProfile(activeProfile.id);
    }
    onChanged();
  }, [activeProfile.id, onChanged, queryClient, scope]);

  const syncTargetAfterRead = useCallback(
    async (profileId: string) => {
      if (!profiles.some((p) => p.id === profileId)) return;
      const qc = profileQueryRegistry.get(profileId);
      await invalidateNotificationQueries(qc);
      if (profileId === activeProfile.id) {
        await invalidateNotificationQueries(queryClient);
        onChanged();
      }
      if (!profileInboxesOverride) {
        await multiInboxStore.refreshProfile(profileId);
      }
    },
    [activeProfile.id, onChanged, profileInboxesOverride, profiles, queryClient],
  );

  const markAndSyncProfile = useCallback(
    async (target: UnifiedInboxTarget, profile: ServerProfile) => {
      try {
        await markTargetRead(target, profile);
      } catch {
        // Ignore transient read-mark error during navigation
      } finally {
        await syncTargetAfterRead(profile.id);
      }
    },
    [syncTargetAfterRead],
  );

  const readInfoOnly = async () => {
    if (!infoAlertsAll.length) return;
    setBusy(true);
    try {
      if (scope === "all") {
        const result = await markMultiProfileInfoRead(infoAlertsAll as UnifiedInboxNotification[], profiles);
        for (const id of result.succeededProfileIds) {
          await syncTargetAfterRead(id);
        }
        setActionError(
          result.errors.length > 0
            ? result.errors.map((e) => `${e.profileName}: ${e.message}`).join(" · ")
            : "",
        );
      } else {
        await postJson("/api/notifications/read-all", {
          upto: Math.max(...infoAlertsAll.map((a) => a.id)),
          priority: "info",
        });
        setActionError("");
        await refresh();
      }
      setConfirmReadAll(false);
    } catch (e) {
      setActionError((e as Error).message);
      if (scope === "current") await refresh();
    } finally {
      setBusy(false);
    }
  };

  const readAll = async ({ includeUrgent }: { includeUrgent: boolean }) => {
    if (scope === "all" && mergedPartition) {
      const targetAlerts = includeUrgent ? [...urgentAlerts, ...nonUrgentAlerts] : nonUrgentAlerts;
      if (!mergedPartition.allChatItems.length && !targetAlerts.length) {
        setConfirmReadAll(false);
        return;
      }
      setBusy(true);
      try {
        const result = await markMultiProfileAllRead(
          mergedPartition.allChatItems,
          targetAlerts as UnifiedInboxNotification[],
          includeUrgent,
          profiles,
        );
        for (const id of result.succeededProfileIds) {
          await syncTargetAfterRead(id);
        }
        setActionError(
          result.errors.length > 0
            ? result.errors.map((e) => `${e.profileName}: ${e.message}`).join(" · ")
            : "",
        );
        setConfirmReadAll(false);
      } finally {
        setBusy(false);
      }
      return;
    }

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
  const readCurrentAlert = (id: number) =>
    postJson("/api/notifications/read", { id })
      .catch(() => {})
      .finally(() => {
        void refresh();
      });

  const handleOpenUnifiedAlert = (a: UnifiedInboxNotification, e?: MouseEvent<HTMLAnchorElement>) => {
    const safeHref = sanitizeInboxHref(a.href);
    const external = isExternalHttpUrl(safeHref);
    const target: UnifiedInboxTarget = { kind: "alert", profileId: a.profileId, alertId: a.id, href: safeHref };
    const profile = profiles.find((p) => p.id === a.profileId);
    if (external) {
      if (profile) void markAndSyncProfile(target, profile);
      return;
    }
    if (!e || !isPrimaryUnmodifiedClick(e)) {
      if (profile) void markAndSyncProfile(target, profile);
      return;
    }
    e.preventDefault();
    openUnifiedInboxItem(target, {
      activeProfileId: activeProfile.id,
      profiles,
      selectProfile,
      navigateHash: (hash) => {
        location.hash = hash;
      },
      markRead: markAndSyncProfile,
    });
  };

  const handleOpenUnifiedChat = (item: UnifiedInboxChatItem, e?: MouseEvent<HTMLAnchorElement>) => {
    const href = projectHref(item.project_id, "chat", item.id);
    const target: UnifiedInboxTarget = {
      kind: "chat",
      profileId: item.profileId,
      conversationId: item.id,
      lastId: item.last_id,
      href,
    };
    const profile = profiles.find((p) => p.id === item.profileId);
    if (!e || !isPrimaryUnmodifiedClick(e)) {
      if (profile) void markAndSyncProfile(target, profile);
      return;
    }
    e.preventDefault();
    openUnifiedInboxItem(target, {
      activeProfileId: activeProfile.id,
      profiles,
      selectProfile,
      navigateHash: (hash) => {
        location.hash = hash;
      },
      markRead: markAndSyncProfile,
    });
  };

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

  const isLoading =
    scope === "current"
      ? !items
      : mergedPartition !== null &&
        mergedPartition.connectedProfiles.length === 0 &&
        mergedPartition.loadingProfiles.length > 0;

  const allServersUnavailable =
    scope === "all" &&
    mergedPartition !== null &&
    mergedPartition.connectedProfiles.length === 0 &&
    mergedPartition.loadingProfiles.length === 0 &&
    mergedPartition.unavailableProfiles.length > 0;

  const hasAllReadTargets =
    scope === "all"
      ? (mergedPartition?.allChatItems.length ?? 0) > 0 || nonUrgentAlerts.length > 0
      : (items?.length ?? 0) > 0 || nonUrgentAlerts.length > 0;

  return (
    <div className="mx-auto max-w-3xl">
      <div className="mb-3 flex flex-wrap items-center gap-2">
        <div className="flex min-w-0 flex-1 flex-wrap items-center gap-x-3 gap-y-1">
          <h1 className="whitespace-nowrap text-base font-bold text-text-main sm:text-lg">수신함</h1>
          <SegmentedControl<InboxScope>
            aria-label="수신함 서버 범위"
            size="xs"
            value={scope}
            onChange={(next) => {
              setScope(next);
              setPriorityFilter("all");
              setKindFilter("all");
              setInfoExpanded(null);
              setConfirmReadAll(false);
              setActionError("");
              if (next === "all" && !profileInboxesOverride) {
                void multiInboxStore.refreshAll();
              }
            }}
            options={[
              { value: "current", label: "현재 서버" },
              { value: "all", label: profiles.length > 1 ? `전체 서버 (${profiles.length})` : "전체 서버" },
            ]}
          />
          {scope === "current" ? (
            <a
              href="#settings/notifications"
              className="inline-flex items-center gap-1 rounded-md px-1.5 py-0.5 text-xs text-text-muted transition-colors hover:bg-grey-100 hover:text-text-main"
            >
              <Settings className="h-3.5 w-3.5 shrink-0" />
              <span>브라우저 알림: {PRIORITY_META[pushMinPriority].optionLabel}</span>
            </a>
          ) : mergedPartition && (
            <span className="inline-flex items-center gap-2 text-xs text-text-muted">
              <span>연결됨 {mergedPartition.connectedProfiles.length}/{profiles.length}</span>
              <button
                type="button"
                onClick={() => void multiInboxStore.refreshAll()}
                className="inline-flex cursor-pointer items-center gap-1 rounded-md px-1.5 py-0.5 text-xs text-text-muted transition-colors hover:bg-grey-100 hover:text-text-main"
              >
                <RefreshCw className="h-3 w-3" />
                <span>새로고침</span>
              </button>
            </span>
          )}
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

      {scope === "all" && mergedPartition && mergedPartition.unavailableProfiles.length > 0 && (
        <Card className="mb-3 border-border bg-grey-50 p-3" role="region" aria-label="연결되지 않은 서버">
          <div className="flex flex-wrap items-center gap-2">
            <span className="text-xs font-semibold text-text-main">일부 서버는 제외됐어요:</span>
            {mergedPartition.unavailableProfiles.map((entry) => {
              const style = PROFILE_COLOR_STYLES[entry.profile.color] ?? PROFILE_COLOR_STYLES.primary;
              const name = profileDisplayName(entry.profile);
              return (
                <span
                  key={entry.profile.id}
                  className="inline-flex items-center gap-1.5 rounded-lg border border-border bg-surface px-2 py-1 text-xs"
                >
                  <span aria-hidden="true" className={cn("h-2 w-2 shrink-0 rounded-full", style.dot)} />
                  <span className="font-medium text-text-main">{name}</span>
                  <Badge status={entry.status === "unauthorized" ? "warning" : "draft"}>
                    {entry.status === "unauthorized"
                      ? (entry.error === "인증 만료" ? "인증 만료" : "로그인 필요")
                      : "오프라인"}
                  </Badge>
                  {entry.status === "unauthorized" ? (
                    <button
                      type="button"
                      onClick={() => selectProfile(entry.profile.id)}
                      className="cursor-pointer font-semibold text-primary hover:underline"
                    >
                      로그인
                    </button>
                  ) : (
                    <button
                      type="button"
                      onClick={() => void multiInboxStore.refreshProfile(entry.profile.id)}
                      className="cursor-pointer font-semibold text-primary hover:underline"
                    >
                      재시도
                    </button>
                  )}
                </span>
              );
            })}
          </div>
        </Card>
      )}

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
                disabled={busy || !hasAllReadTargets}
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

      {isLoading ? (
        !error && <p className="text-sm text-text-muted">불러오는 중…</p>
      ) : allServersUnavailable ? (
        <Card className="px-4 py-8 text-center text-sm text-text-muted">
          연결된 서버가 없어요. 위에서 로그인하거나 재시도해 주세요.
        </Card>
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
                      {scope === "all"
                        ? (attentionAlerts as UnifiedInboxNotification[]).map((a) => (
                            <AlertRow
                              key={a.compositeKey}
                              a={a}
                              serverBadge={{ name: a.profileName, color: a.profileColor, host: a.profileHost }}
                              onOpen={(e) => handleOpenUnifiedAlert(a, e)}
                            />
                          ))
                        : attentionAlerts.map((a) => (
                            <AlertRow key={`n${a.id}`} a={a} onOpen={() => void readCurrentAlert(a.id)} />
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
                      {scope === "all"
                        ? (chatItems as UnifiedInboxChatItem[]).map((item) => (
                            <ChatRow
                              key={item.compositeKey}
                              item={item}
                              serverBadge={{ name: item.profileName, color: item.profileColor, host: item.profileHost }}
                              onOpen={(e) => handleOpenUnifiedChat(item, e)}
                            />
                          ))
                        : chatItems.map((item) => <ChatRow key={`c${item.id}`} item={item} />)}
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
                        {scope === "all"
                          ? (infoAlerts as UnifiedInboxNotification[]).map((a) => (
                              <AlertRow
                                key={a.compositeKey}
                                a={a}
                                serverBadge={{ name: a.profileName, color: a.profileColor, host: a.profileHost }}
                                onOpen={(e) => handleOpenUnifiedAlert(a, e)}
                              />
                            ))
                          : infoAlerts.map((a) => (
                              <AlertRow key={`n${a.id}`} a={a} onOpen={() => void readCurrentAlert(a.id)} />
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

interface ServerBadgeInfo {
  name: string;
  color: ProfileColor;
  host: string;
}

function ServerProfileBadge({ name, color, host }: ServerBadgeInfo) {
  const style = PROFILE_COLOR_STYLES[color] ?? PROFILE_COLOR_STYLES.primary;
  return (
    <span
      data-server-badge
      title={`${name} (${host})`}
      className={cn(
        "inline-flex shrink-0 items-center gap-1 rounded-full px-2 py-0.5 text-[11px] font-semibold",
        style.badge,
      )}
    >
      <span aria-hidden="true" className={cn("h-1.5 w-1.5 shrink-0 rounded-full", style.dot)} />
      <span className="max-w-28 truncate">{name}</span>
    </span>
  );
}

function ChatRow({
  item: i,
  serverBadge,
  onOpen,
}: {
  item: InboxItem;
  serverBadge?: ServerBadgeInfo;
  onOpen?: (e?: MouseEvent<HTMLAnchorElement>) => void;
}) {
  return (
    <li>
      <a
        href={projectHref(i.project_id, "chat", i.id)}
        onClick={onOpen ? (e) => onOpen(e) : undefined}
        onAuxClick={onOpen ? (e) => { if (e.button === 1) onOpen(e); } : undefined}
        className="block px-4 py-3 transition-colors hover:bg-grey-50"
      >
        <span className="flex flex-wrap items-center gap-2 text-sm">
          <MessageSquare className="h-4 w-4 shrink-0 text-primary" />
          {serverBadge && <ServerProfileBadge {...serverBadge} />}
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

function AlertRow({
  a,
  serverBadge,
  onOpen,
}: {
  a: ResolvedAlert;
  serverBadge?: ServerBadgeInfo;
  onOpen: (e?: MouseEvent<HTMLAnchorElement>) => void;
}) {
  const Icon = kindIcon(a.kind);
  const label = notificationKindLabel(a.kind);
  const priority = a.resolvedPriority;
  const priorityMeta = PRIORITY_META[priority];
  const blocked = a.kind === "blocked";
  // An older alert can outlive the ticket row. Its saved title starts with the ticket key.
  const title = blocked ? a.ticket_key || a.title.match(/^(.+?) 답변 필요:/)?.[1] || "티켓 정보 없음" : a.title;
  const safeHref = sanitizeInboxHref(a.href);
  const external = isExternalHttpUrl(safeHref);
  const safePrUrl = sanitizeInboxHref(a.pr_url, "");
  const safeTicketUrl = sanitizeInboxHref(a.ticket_url, "");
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
        href={safeHref}
        onClick={(e) => onOpen(e)}
        onAuxClick={(e) => { if (e.button === 1) onOpen(e); }}
        {...(external ? { target: "_blank", rel: "noreferrer" } : {})}
        className="block min-w-0 flex-1 py-3 pl-4"
      >
        <span className="flex flex-wrap items-center gap-x-2 gap-y-1 text-sm">
          <Icon className={cn("h-4 w-4 shrink-0", iconCls)} />
          {serverBadge && <ServerProfileBadge {...serverBadge} />}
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
      {isReviewNotificationKind(a.kind) && safePrUrl && safePrUrl !== safeHref && (
        <a
          href={safePrUrl}
          target="_blank"
          rel="noreferrer"
          className="mt-3 shrink-0 text-[11px] text-text-muted underline hover:text-text-main"
        >
          PR
        </a>
      )}
      {(isReviewNotificationKind(a.kind) || (blocked && safeTicketUrl !== safeHref)) && safeTicketUrl && (
        <a
          href={safeTicketUrl}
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
