import { forwardRef, lazy, Suspense, useCallback, useEffect, useMemo, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { FolderGit2, type LucideIcon, type LucideProps, LayoutGrid, RefreshCw, Search, Star } from "lucide-react";
import { Button, Header, Sidebar, cn, type BreadcrumbItem, type SidebarEntry, type SidebarItem, type SidebarMore } from "./ui";
import { OtherSubtasksConflict, fetchGardenerOverview, fetchRoutines, milestoneDone } from "./api";
import {
  buildCompatibilityDismissKey,
  dismissCompatibilityBanner,
  evaluateServerCapabilities,
  isBannerDismissed,
} from "./app/capabilities";
import {
  MONITORING, MONITORING_TABS, PALETTE_TABS, SECTIONS, TABS, moreMenuActiveLabel, parseAutomationSub, parseProjectSub,
  projectHref, projectOfRepo, routineHref, type Tab,
} from "./app/navigation";
import {
  profileScopeKey,
  setActiveProfile,
  useActiveProfile,
  useProfiles,
  type ServerMeta,
  type ServerProfile,
} from "./app/profiles";
import { multiInboxStore, useMultiProfileInbox } from "./app/multiInbox";
import { queryKeys, withTimeout } from "./app/query";
import { clearRemoteObjectUrls } from "./app/remoteFiles";
import { summarizeInboxBadge } from "./app/notifications";
import { useAgentUsage, useDashboardProjects, useDashboardState } from "./app/useDashboardData";
import { streamPollingInterval, useDashboardStream, useStreamConnected, useStreamTopic } from "./app/stream";
import { useCommandPalette, useHashNavigation } from "./app/useNavigation";
import { CommandPalette } from "./components/CommandPalette";
import { CompatibilityBanner } from "./components/CompatibilityBanner";
import { CompatibilityModal } from "./components/CompatibilityModal";
import {
  ProfileSwitcher,
  SidebarCompactFooter,
  type ActiveConnectionStatus,
} from "./components/ProfileSwitcher";
import { UsageCard } from "./components/UsageCard";
import { ago, deployable, indexState, milestones } from "./lib";
import { applyAppUpdate } from "./pwa";
import type { DeployRequest, LanMe } from "./types";
import { Automations } from "./views/Automations";
import { Board, type BoardActions } from "./views/Board";
import { Gardener } from "./views/Gardener";
import { GlobalChat } from "./views/GlobalChat";
import { Help } from "./views/Help";
import { Inbox } from "./views/Inbox";
import { logout } from "./views/Lan";
import { Log } from "./views/Log";
import { Milestones } from "./views/Milestones";
import { Monitoring } from "./views/Monitoring";
import { Office } from "./views/Office";
import { Projects } from "./views/Projects";
import { Release } from "./views/Release";
import { Reviews } from "./views/Reviews";
import { Settings } from "./views/Settings";
import { SystemJobs } from "./views/SystemJobs";
import { SettingsHistory } from "./views/SettingsHistory";
import { Tickets } from "./views/Tickets";
import { Start } from "./views/Start";
import { Update } from "./views/Update";

const Metrics = lazy(() => import("./views/Metrics").then(
  (module) => ({ default: module.Metrics }),
  () => ({ default: MetricsLoadError }),
));
const ModelEval = lazy(() => import("./views/ModelEval").then(
  (module) => ({ default: module.ModelEval }),
  () => ({ default: ModelEvalLoadError }),
));

const saveStars = (key: string, next: string[]) => {
  try {
    localStorage.setItem(key, JSON.stringify(next));
  } catch {
    // Ignore read-only localStorage shims
  }
  return next;
};

function MetricsLoadError() {
  return (
    <div className="space-y-3">
      <p role="alert" className="text-sm text-danger-700">지표 화면을 불러오지 못했어요.</p>
      <Button size="sm" variant="secondary" onClick={() => location.reload()}>페이지 새로고침</Button>
    </div>
  );
}

function ModelEvalLoadError() {
  return (
    <div className="space-y-3">
      <p role="alert" className="text-sm text-danger-700">모델 평가 화면을 불러오지 못했어요.</p>
      <Button size="sm" variant="secondary" onClick={() => location.reload()}>페이지 새로고침</Button>
    </div>
  );
}

/** A sidebar icon with a dot in its top-right corner: that project's agent is writing a reply (or urgent inbox alert). */
const withDot = (Icon: LucideIcon, dotClass = "fill-primary stroke-surface") => forwardRef<SVGSVGElement, LucideProps>((p, ref) => (
  <Icon ref={ref} {...p} aria-hidden><circle key="dot" cx="20" cy="4" r="4" className={dotClass} strokeWidth={2} /></Icon>
));
const RunningStar = withDot(Star);
const RunningFolder = withDot(FolderGit2);
const UrgentInbox = withDot(TABS.inbox.icon, "fill-danger-500 stroke-surface");

function Logo() {
  return <img src="/icon.svg" alt="toothpaste (치약)" title="toothpaste (치약)" className="h-8 w-8 shrink-0" />;
}

export default function App({
  me,
  serverMeta,
  metaLegacy = false,
  onOpenProfileModal,
  onSelectProfile,
  onAuthLost,
}: {
  me: LanMe;
  serverMeta?: ServerMeta | null;
  metaLegacy?: boolean;
  onOpenProfileModal?: (editing?: ServerProfile | null) => void;
  onSelectProfile?: (id: string) => void;
  onAuthLost?: () => void;
}) {
  const activeProfile = useActiveProfile();
  const profiles = useProfiles();
  const profileInboxes = useMultiProfileInbox();
  const capabilities = evaluateServerCapabilities(serverMeta ?? activeProfile.meta, {
    isRemote: Boolean(activeProfile.url),
    metaLegacy: metaLegacy || Boolean(activeProfile.metaLegacy),
  });
  const bannerKey = buildCompatibilityDismissKey(activeProfile.id, capabilities);
  const [dismissedBannerKey, setDismissedBannerKey] = useState<string | null>(null);
  const bannerDismissed =
    bannerKey !== null && (dismissedBannerKey === bannerKey || isBannerDismissed(bannerKey));
  const [compatModalOpen, setCompatModalOpen] = useState(false);
  const [updatingApp, setUpdatingApp] = useState(false);

  const handleDismissBanner = useCallback(() => {
    if (!bannerKey) return;
    dismissCompatibilityBanner(bannerKey);
    setDismissedBannerKey(bannerKey);
  }, [bannerKey]);

  const handleOpenServerUpdate = useCallback(() => {
    setCompatModalOpen(false);
    if (typeof location !== "undefined") {
      location.hash = "#settings/update";
    }
  }, []);

  const handleApplyAppUpdate = useCallback(() => {
    if (updatingApp) return;
    setUpdatingApp(true);
    void applyAppUpdate().finally(() => setUpdatingApp(false));
  }, [updatingApp]);

  const activeServerName = activeProfile.isDefault
    ? (serverMeta?.name?.trim() || activeProfile.meta?.name?.trim() || activeProfile.name)
    : activeProfile.name;

  useDashboardStream(capabilities.supportsFetchSse);
  const streamConnected = useStreamConnected();
  const refreshActiveMultiInbox = useCallback(() => {
    multiInboxStore.scheduleRefresh(activeProfile.id);
  }, [activeProfile.id]);
  useStreamTopic("chat", refreshActiveMultiInbox);
  useStreamTopic("projects", refreshActiveMultiInbox);
  const [collapsed, setCollapsed] = useState(() => localStorage.getItem("tp.collapsed") === "1");
  const [mobileOpen, setMobileOpen] = useState(false);
  const closeMobile = useCallback(() => setMobileOpen(false), []);
  const handleSelectProfile = useCallback(
    (id: string) => {
      closeMobile();
      if (onSelectProfile) {
        onSelectProfile(id);
      } else {
        clearRemoteObjectUrls();
        setActiveProfile(id);
      }
    },
    [closeMobile, onSelectProfile],
  );
  const { projects, projectsError, nAlerts, notificationSummary, loadProjects } = useDashboardProjects();
  const { tab, sub, canGoBack } = useHashNavigation(projects, closeMobile);
  const proj = parseProjectSub(sub);
  const auto = tab === "automations" ? parseAutomationSub(sub) : null;
  const blockedView = tab === "projects" && proj.section === "blocked";
  const { s, error, syncing, load, act, invalidateAll, refresh } = useDashboardState(tab, blockedView);
  const { usage, loadUsage } = useAgentUsage();
  const routinesQuery = useQuery({
    queryKey: queryKeys.routines(),
    queryFn: ({ signal }) => withTimeout((sig) => fetchRoutines(undefined, sig), signal),
    enabled: tab === "automations" && (auto?.section === "detail" || auto?.section === "edit" || auto?.section === "run"),
  });
  const gardenerQuery = useQuery({
    queryKey: queryKeys.gardenerOverview(),
    queryFn: ({ signal }) => withTimeout((sig) => fetchGardenerOverview(undefined, sig), signal),
    refetchInterval: streamPollingInterval(streamConnected, 30_000),
  });
  const { open: palette, setOpen: setPalette, isMac } = useCommandPalette();
  const starredKey = profileScopeKey(activeProfile.id, "tp.projects.starred");
  const [starred, setStarred] = useState<string[]>(() => {
    try { return JSON.parse(localStorage.getItem(starredKey) || "[]"); } catch { return []; }
  });
  useEffect(() => {
    try { setStarred(JSON.parse(localStorage.getItem(starredKey) || "[]")); } catch { setStarred([]); }
  }, [starredKey]);
  useEffect(() => localStorage.setItem("tp.collapsed", collapsed ? "1" : ""), [collapsed]);
  const onStar = (id: string) => setStarred((cur) => saveStars(starredKey, cur.includes(id) ? cur.filter((n) => n !== id) : [...cur, id]));
  useEffect(() => {
    // stars held repo names before TP-91: each becomes the project with that repo
    if (!projects) return;
    setStarred((cur) => {
      const next = [...new Set(cur.map((n) => (projects.some((p) => p.id === n) ? n : projectOfRepo(projects, n)?.id ?? n)))];
      return next.join() === cur.join() ? cur : saveStars(starredKey, next);
    });
  }, [projects, starredKey]);

  const onAssign = (gid: string, repo: string) => act("/api/assign", { ticket: gid, repo });
  const onSkip = (gid: string, skip: boolean) => act("/api/skip", { ticket: gid, skip });
  const onApprove = (gid: string, cancel: boolean, override?: string, overrideReview?: string) =>
    act("/api/approve", { ticket: gid, cancel, override, override_review: overrideReview });
  const onOverride = (gid: string, reason: string) => act("/api/check-override", { ticket: gid, reason });
  const onReply = (gid: string, text: string) => act("/api/reply", { ticket: gid, text });
  const onDrop = (gid: string) => act("/api/drop", { ticket: gid });
  const onPause = (gid: string) => act("/api/tickets/pause", { ticket: gid });
  const onResume = (gid: string) => act("/api/tickets/resume", { ticket: gid });
  const actions: BoardActions = { onAssign, onSkip, onApprove, onOverride, onReply, onDrop, onPause, onResume };
  const onMilestoneDone = async (parent: string, cancel: boolean, force = false): Promise<OtherSubtasksConflict | null> => {
    try {
      await milestoneDone(parent, cancel, force);
      await invalidateAll();
      return null;
    } catch (e) {
      if (e instanceof OtherSubtasksConflict) return e;
      alert((e as Error).message);
      return null;
    }
  };
  const onHold = (hold: boolean) => act("/api/release-hold", { hold });
  const onDeploy = (request: DeployRequest) => act("/api/deploy", request);
  const onCancelDeploy = (id: number) => act("/api/deploy-cancel", { id });

  const I = useMemo(() => (s ? indexState(s) : null), [s]);
  const leaf = (k: Tab) => ({ label: TABS[k].label, icon: TABS[k].icon, href: `#${k}`, active: tab === k, onClick: closeMobile });
  const nReady = s ? deployable(s).length : 0;
  const nGardenerPending = gardenerQuery.data?.pending_proposals_count ?? 0;
  const chatFull =
    tab === "chat" ||
    (!!s && tab === "projects" && (proj.section === "chat" || blockedView) && !!projects?.some((p) => p.id === proj.id));
  const stars = (projects ?? []).filter((p) => starred.includes(p.id));
  // no star yet: the 5 repos chatted in last (ISO timestamps sort as strings; never chatted in: settings order, last)
  const shortcuts = stars.length ? stars
    : [...(projects ?? [])].sort((a, b) => (b.last_at ?? "").localeCompare(a.last_at ?? "")).slice(0, 5);
  const projectItems = [
    ...shortcuts.map((p) => {
      const star = starred.includes(p.id);
      return {
        // the Sidebar has no badge prop: the unread count goes in the label, like 배포 · N (TP-103)
        label: `${p.name}${p.unread ? ` · ${p.unread}` : ""}`, status: p.running ? "답 쓰는 중" : undefined, href: projectHref(p.id), active: tab === "projects" && proj.id === p.id, onClick: closeMobile,
        icon: p.running ? (star ? RunningStar : RunningFolder) : (star ? Star : FolderGit2),
      };
    }),
    // until /api/projects answers: blank rows where the shortcuts will be, so the groups below do not jump (TP-174)
    ...(projects ? [] : Array.from({ length: starred.length || 5 }, (_, i) => ({ label: `loading ${i}`, icon: FolderGit2, href: "", placeholder: true }))),
    { label: "전체 보기", icon: LayoutGrid, href: "#projects", active: tab === "projects" && !shortcuts.some((p) => p.id === proj.id), onClick: closeMobile },
  ];
  const inboxBadge = summarizeInboxBadge(projects, notificationSummary, nAlerts);
  const group = TABS[tab].group;
  const serverUpdateVersion = s?.meta.version.update?.trim() || "";
  const moreActiveLabel = moreMenuActiveLabel(tab);
  const moreItems: SidebarItem[] = [
    leaf("milestones"),
    { ...leaf("gardener"), label: nGardenerPending ? `정원사 · ${nGardenerPending}` : "정원사" },
    leaf("office"),
    {
      ...leaf("monitoring"),
      active: tab === "monitoring" ? true : (group === MONITORING && tab !== "model-eval" ? "location" : false),
    },
    leaf("help"),
    // until the first project exists (afterwards 설정 and the ⌘K palette still open it)
    ...((projects && !projects.length) || tab === "start" ? [leaf("start")] : []),
    // only when tp tick saw a newer release (or while on the page, so it stays after updating)
    ...(serverUpdateVersion || tab === "update"
      ? [{ ...leaf("update"), label: serverUpdateVersion ? `업데이트 ${serverUpdateVersion}` : "업데이트" }] : []),
  ];
  const moreTooltip = [
    "더보기",
    ...(moreActiveLabel ? [moreActiveLabel] : []),
    ...(nGardenerPending > 0 ? [`정원사 제안 ${nGardenerPending}건`] : []),
    ...(serverUpdateVersion ? [`서버 업데이트 ${serverUpdateVersion}`] : []),
  ].join(" · ");
  const moreEntry: SidebarMore = {
    kind: "more",
    label: "더보기",
    activeLabel: moreActiveLabel,
    badge: nGardenerPending > 0 ? String(nGardenerPending) : serverUpdateVersion ? "새 버전" : undefined,
    badgeTone: nGardenerPending > 0 ? "warning" : serverUpdateVersion ? "info" : undefined,
    tooltip: moreTooltip,
    items: moreItems,
  };
  const items: SidebarEntry[] = [
    {
      ...leaf("inbox"),
      label: inboxBadge.label,
      status: inboxBadge.status,
      icon: inboxBadge.urgent > 0 ? UrgentInbox : TABS.inbox.icon,
    },
    leaf("chat"),
    leaf("board"),
    { ...leaf("release"), label: nReady ? `배포 · ${nReady}` : "배포" },
    leaf("automations"),
    leaf("model-eval"),
    moreEntry,
    { label: "프로젝트", items: projectItems },
    leaf("tickets"),
  ];
  const activeInbox = profileInboxes[activeProfile.id];
  const connectionStatus: ActiveConnectionStatus =
    activeInbox?.status === "unauthorized"
      ? {
          state: "disconnected",
          tooltip: activeInbox.error === "인증 만료" ? "인증 만료" : "인증 오류 · 로그인 필요",
        }
      : activeInbox?.status === "offline" || (error && !s)
        ? { state: "disconnected", tooltip: "연결 끊김 · 오프라인" }
        : streamConnected
          ? { state: "connected", tooltip: "실시간 SSE 연결됨" }
          : !s
            ? { state: "reconnecting", tooltip: "재연결 중…" }
            : { state: "reconnecting", tooltip: "재연결 중 · 폴링 대체" };
  const subLabel = tab === "milestones" && s ? (milestones(s).find((m) => m.gid === sub)?.name ?? sub) : sub;
  const hasSub = (tab === "milestones" || tab === "jobs" || tab === "history" || tab === "gardener") && !!sub;
  const autoRoutineId = auto && (auto.section === "detail" || auto.section === "edit" || auto.section === "run") ? auto.routineId : "";
  const autoRoutineName = autoRoutineId
    ? (routinesQuery.data?.routines.find((r) => r.id === autoRoutineId)?.name ?? autoRoutineId)
    : "";
  const autoCrumbs: BreadcrumbItem[] = !auto || auto.section === "list"
    ? [{ label: TABS.automations.label }]
    : auto.section === "new"
      ? [{ label: TABS.automations.label, href: "#automations" }, { label: "새 자동화 만들기" }]
      : auto.section === "runs"
        ? [{ label: TABS.automations.label, href: "#automations" }, { label: "실행 모니터링" }]
        : auto.section === "system"
          ? [
            { label: TABS.automations.label, href: "#automations" },
            auto.jobId
              ? { label: "시스템 자동화", href: "#automations/system" }
              : { label: "시스템 자동화" },
            ...(auto.jobId ? [{ label: auto.jobId }] : []),
          ]
          : auto.section === "edit"
            ? [
              { label: TABS.automations.label, href: "#automations" },
              { label: autoRoutineName, href: routineHref(auto.routineId) },
              { label: "AI와 수정하기" },
            ]
            : auto.section === "detail"
              ? [{ label: TABS.automations.label, href: "#automations" }, { label: autoRoutineName }]
              : [
                { label: TABS.automations.label, href: "#automations" },
                { label: autoRoutineName, href: routineHref(auto.routineId) },
                { label: `실행 #${auto.rawRunId}` },
              ];
  const crumbs: BreadcrumbItem[] = [
    { label: "toothpaste", href: "#board" },
    ...(group ? [{ label: group, href: group === MONITORING ? "#monitoring" : undefined }] : []),
    ...(tab === "projects" && proj.id
      ? [{ label: TABS.projects.label, href: "#projects" },
         { label: projects?.find((p) => p.id === proj.id)?.name ?? proj.id, href: projectHref(proj.id) },
         { label: SECTIONS[proj.section] }]
      : tab === "automations"
        ? autoCrumbs
        : [hasSub ? { label: TABS[tab].label, href: `#${tab}` } : { label: TABS[tab].label }, ...(hasSub ? [{ label: subLabel }] : [])]),
  ];

  return (
    <div className="flex min-h-screen bg-background">
      <Sidebar
        serviceName="toothpaste"
        version={(s?.meta.version.current ?? "").replace(/^v/, "")}
        logo={<Logo />}
        topSlot={
          <ProfileSwitcher
            profiles={profiles}
            activeProfile={activeProfile}
            profileInboxes={profileInboxes}
            activeServerMeta={serverMeta}
            activeMetaLegacy={metaLegacy}
            connectionStatus={connectionStatus}
            collapsed={collapsed}
            onSelect={handleSelectProfile}
            onAdd={() => onOpenProfileModal?.(null)}
            onEdit={(p) => onOpenProfileModal?.(p)}
          />
        }
        items={items}
        collapsed={collapsed}
        onCollapsedChange={setCollapsed}
        mobileOpen={mobileOpen}
        onMobileClose={closeMobile}
        footer={<UsageCard usage={usage} collapsed={collapsed} />}
        bottomBar={
          <SidebarCompactFooter
            profiles={profiles}
            activeProfile={activeProfile}
            profileInboxes={profileInboxes}
            settingsActive={tab === "settings"}
            collapsed={collapsed}
            onSelect={handleSelectProfile}
            onAdd={() => onOpenProfileModal?.(null)}
            onOpenSettings={closeMobile}
          />
        }
      />
      <CommandPalette open={palette} onClose={() => setPalette(false)} tabs={PALETTE_TABS} />
      {/* the office room fits the viewport height: the column is exactly one screen tall and main scrolls (only when the list is open) */}
      <div className={cn("flex min-w-0 flex-1 flex-col lg:transition-[margin] lg:duration-300", tab === "metrics" ? "h-dvh overflow-hidden" : tab === "office" || chatFull ? "h-dvh" : "min-h-screen", collapsed ? "lg:ml-[72px]" : "lg:ml-[260px]")}>
        <Header
          breadcrumbs={crumbs}
          onMenuClick={() => setMobileOpen(true)}
          actions={
            <>
              {/* first, so its width (방금 <-> 12분 전) never moves the buttons to its right; always there, so nothing jumps when state arrives (TP-174) */}
              <span className="hidden min-w-[16rem] whitespace-nowrap text-right text-xs font-medium tabular-nums text-text-muted sm:inline">
                {s && <>티켓 동기화 {ago(s.meta.last_sync)} · GitHub 스캔 {ago(s.meta.last_scan)}</>}
              </span>
              {/* input-looking trigger; below sm only the magnifier shows */}
              <button type="button" onClick={() => setPalette(true)} aria-label={`검색 (${isMac ? "⌘" : "Ctrl "}K)`}
                className="flex h-8 items-center gap-2 rounded-lg border border-border bg-surface px-2 text-sm text-text-muted hover:bg-grey-50 sm:w-56 sm:px-3">
                <Search className="h-4 w-4 shrink-0" />
                <span className="hidden flex-1 text-left sm:inline">검색…</span>
                <kbd className="hidden rounded border border-border px-1.5 font-sans text-[11px] sm:inline">{isMac ? "⌘K" : "Ctrl K"}</kbd>
              </button>
              {me.login && (
                <>
                  <span className="whitespace-nowrap font-mono text-xs font-semibold text-text-main" title="GitHub 로그인">{me.login}</span>
                  <Button size="sm" variant="secondary" onClick={() => void logout(activeProfile, onAuthLost)}>로그아웃</Button>
                </>
              )}
              <Button size="sm" variant="secondary" onClick={refresh} disabled={!s} loading={syncing}>
                <RefreshCw className="h-4 w-4" />
                지금 동기화
              </Button>
            </>
          }
        />
        <main className={cn("min-w-0 flex-1", chatFull ? "flex min-h-0 flex-col" : "p-4 sm:p-6", tab === "office" && "flex min-h-0 flex-col overflow-y-auto",
          tab === "metrics" && "flex min-h-0 flex-col")}>
          <CompatibilityBanner
            report={capabilities}
            serverName={activeServerName}
            dismissed={bannerDismissed}
            updatingApp={updatingApp}
            className={chatFull ? "mx-4 mt-3" : "mb-4"}
            onOpenDetails={() => setCompatModalOpen(true)}
            onOpenServerUpdate={handleOpenServerUpdate}
            onApplyAppUpdate={handleApplyAppUpdate}
            onDismiss={handleDismissBanner}
          />
          <CompatibilityModal
            open={compatModalOpen}
            profile={activeProfile}
            report={capabilities}
            updatingApp={updatingApp}
            onClose={() => setCompatModalOpen(false)}
            onOpenServerUpdate={handleOpenServerUpdate}
            onApplyAppUpdate={handleApplyAppUpdate}
          />
          {tab === "monitoring" ? (
            <Monitoring title={MONITORING} items={MONITORING_TABS} />
          ) : tab === "chat" ? (
            <GlobalChat sub={sub} projects={projects} onProjectsChanged={() => { load(); loadProjects(); }} />
          ) : tab === "automations" ? (
            <Automations sub={sub} projects={projects} />
          ) : tab === "gardener" ? (
            <Gardener sub={sub} projects={projects} />
          ) : tab === "metrics" ? (
            <Suspense fallback={<p role="status" className="text-sm text-text-muted">지표를 불러오는 중…</p>}>
              <Metrics sub={sub} />
            </Suspense>
          ) : tab === "model-eval" ? (
            <Suspense fallback={<p role="status" className="text-sm text-text-muted">모델 평가를 불러오는 중…</p>}>
              <ModelEval />
            </Suspense>
          ) : !s || !I ? (
            error ? <p className="text-sm text-danger-700">데이터를 불러오지 못했어요: {error}</p>
              : <p className="text-sm text-text-muted">불러오는 중…</p>
          ) : tab === "inbox" ? (
            <Inbox onChanged={loadProjects} onSelectProfile={handleSelectProfile} />
          ) : tab === "board" ? (
            <Board s={s} I={I} projects={projects} actions={actions} />
          ) : tab === "milestones" ? (
            <Milestones s={s} I={I} projects={projects} sub={sub} canGoBack={canGoBack} actions={actions} onMilestoneDone={onMilestoneDone} onReload={load} />
          ) : tab === "office" ? (
            <Office s={s} />
          ) : tab === "release" ? (
            <Release s={s} onHold={onHold} onDeploy={onDeploy} onCancelDeploy={onCancelDeploy} />
          ) : tab === "tickets" ? (
            <Tickets s={s} />
          ) : tab === "settings" ? (
            <Settings sub={sub} onChanged={() => { load(); loadProjects(); void loadUsage(); }} />
          ) : tab === "projects" ? (
            <Projects s={s} I={I} sub={sub} onChanged={load} actions={actions} list={projects} error={projectsError}
              onReload={loadProjects} starred={starred} onStar={onStar} />
          ) : tab === "start" ? (
            <Start projects={projects} onChanged={() => { load(); loadProjects(); void loadUsage(); }} />
          ) : tab === "help" ? (
            <Help />
          ) : tab === "update" ? (
            <Update onDone={load} />
          ) : tab === "jobs" ? (
            <SystemJobs sub={sub} />
          ) : tab === "history" ? (
            <SettingsHistory sub={sub} />
          ) : tab === "reviews" ? (
            <>
              {/* above the log: the log ends with the automations table, which loads late and would push this down (TP-174) */}
              <section className="mb-8">
                <h2 className="mb-3 text-base font-bold text-text-main sm:text-lg">리뷰 결과</h2>
                <Reviews s={s} syncing={syncing} />
              </section>
              <Log s={s} jobRole="reviews" syncing={syncing} />
            </>
          ) : tab === "dispatch" || tab === "deploy" || tab === "cleanup" ? (
            <Log s={s} jobRole={tab} syncing={syncing} />
          ) : (
            <Log s={s} syncing={syncing} />
          )}
        </main>
      </div>
    </div>
  );
}
