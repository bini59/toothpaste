import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { ExternalLink, Play, RefreshCw, Settings as SettingsIcon, Sparkles, Sprout } from "lucide-react";
import {
  fetchConfig,
  fetchGardenerOverview,
  postConfig,
  triggerGardenerProseAudit,
  triggerGardenerRun,
} from "../api";
import { gardenerHref, parseGardenerSub } from "../app/navigation";
import {
  invalidateConfigQueries,
  invalidateDashboardQueries,
  invalidateGardenerQueries,
  queryErrorMessage,
  queryKeys,
  withTimeout,
} from "../app/query";
import { streamPollingInterval, useStreamConnected } from "../app/stream";
import { ConfirmButton } from "../components/ConfirmButton";
import { Select } from "../components/Select";
import { ago } from "../lib";
import type { GardenMode, GardenerRepoStatus, Project } from "../types";
import { Badge, Button, Card, HelpTip, cn } from "../ui";
import { GardenerFindings } from "./gardener/GardenerFindings";
import { GardenerHistory } from "./gardener/GardenerHistory";
import { GardenerProposals } from "./gardener/GardenerProposals";
import { GardenerRecurrence } from "./gardener/GardenerRecurrence";
import {
  GARDENER_RUN_STATUS_INFO,
  GARDEN_INTERVAL_LABELS,
  GARDEN_MODE_INFO,
  buildRepoGardenPatch,
  formatDateTime,
  repoSettingsHref,
} from "./gardener/format";

type GardenerTab = "overview" | "findings";

type BannerState = {
  tone: "success" | "info";
  message: string;
  ticket?: { key: string; url: string };
} | null;

export function Gardener({ sub, projects }: { sub: string; projects: Project[] | null }) {
  const queryClient = useQueryClient();
  const streamConnected = useStreamConnected();
  const { repo: selectedRepo } = parseGardenerSub(sub);
  const [activeTab, setActiveTab] = useState<GardenerTab>("overview");
  const [focusProposal, setFocusProposal] = useState<{ id: number; seq: number } | null>(null);
  const [globalBusy, setGlobalBusy] = useState(false);
  const [repoBusyMap, setRepoBusyMap] = useState<Record<string, "toggle" | "mode" | "run" | "audit">>({});
  const [repoErrors, setRepoErrors] = useState<Record<string, { message: string; canForceRun?: boolean }>>({});
  const [actionError, setActionError] = useState("");
  const [banner, setBanner] = useState<BannerState>(null);

  const overviewQuery = useQuery({
    queryKey: queryKeys.gardenerOverview(),
    queryFn: ({ signal }) => withTimeout((s) => fetchGardenerOverview(undefined, s), signal),
    refetchInterval: (q) => {
      const hasRunning = (q.state.data?.repos ?? []).some((r) => Boolean(r.running_run));
      return hasRunning ? 3_000 : streamPollingInterval(streamConnected, 30_000);
    },
  });

  const data = overviewQuery.data;
  const globalEnabled = !!data?.global_enabled;
  const allRepos = data?.repos ?? [];
  const repoNames = allRepos.map((r) => r.repo);
  const unknownRepo = Boolean(selectedRepo && data && !repoNames.includes(selectedRepo));
  const visibleRepos = selectedRepo && !unknownRepo
    ? allRepos.filter((r) => r.repo === selectedRepo)
    : allRepos;
  const allProposals = data?.proposals ?? [];
  const allRuns = data?.runs ?? [];

  const activeRepoCount = allRepos.filter((r) => r.garden.enabled).length;
  const totalOpenFindings = allRepos.reduce((sum, r) => sum + r.open_findings_count, 0);
  const runningCount = allRepos.filter((r) => Boolean(r.running_run)).length;
  const pendingCount = data?.pending_proposals_count ?? 0;

  const setSelectedRepo = (repo: string) => {
    location.hash = gardenerHref(repo || undefined);
  };

  const openFindingsForRepo = (repo: string) => {
    setActiveTab("findings");
    if (repo !== selectedRepo) setSelectedRepo(repo);
  };

  const setRepoBusy = (repo: string, kind: "toggle" | "mode" | "run" | "audit" | null) => {
    setRepoBusyMap((cur) => {
      if (kind === null) {
        const next = { ...cur };
        delete next[repo];
        return next;
      }
      return { ...cur, [repo]: kind };
    });
  };

  const clearRepoError = (repo: string) => {
    setRepoErrors((cur) => {
      if (!(repo in cur)) return cur;
      const next = { ...cur };
      delete next[repo];
      return next;
    });
  };

  const refreshAll = async (includeDashboard = false) => {
    const tasks: Promise<unknown>[] = [
      invalidateGardenerQueries(queryClient),
      invalidateConfigQueries(queryClient, { state: true }),
    ];
    if (includeDashboard) {
      tasks.push(invalidateDashboardQueries(queryClient, { projects: true, inbox: true }));
    }
    await Promise.all(tasks);
  };

  const handleGlobalToggle = async () => {
    if (!data || globalBusy) return;
    setGlobalBusy(true);
    setActionError("");
    setBanner(null);
    const nextEnabled = !globalEnabled;
    try {
      await postConfig("/api/config", {
        scope: "global",
        value: { garden: { enabled: nextEnabled } },
      });
      setBanner({
        tone: "success",
        message: nextEnabled ? "전역 정원사를 켰어요." : "전역 정원사를 껐어요.",
      });
      await refreshAll();
    } catch (e) {
      setActionError(queryErrorMessage(e));
    } finally {
      setGlobalBusy(false);
    }
  };

  const handleRepoConfigPatch = async (
    repo: string,
    kind: "toggle" | "mode",
    patch: { enabled?: boolean; mode?: GardenMode },
    successMessage: string,
  ) => {
    setRepoBusy(repo, kind);
    clearRepoError(repo);
    setActionError("");
    setBanner(null);
    try {
      const cfg = await fetchConfig();
      const repoConf = cfg.config.repo[repo];
      if (!repoConf) throw new Error(`설정에 없는 레포예요: ${repo}`);
      const nextValue = buildRepoGardenPatch(repoConf, patch);
      await postConfig("/api/config", { scope: `repo.${repo}`, value: nextValue });
      setBanner({ tone: "success", message: successMessage });
      await refreshAll();
    } catch (e) {
      setRepoErrors((cur) => ({ ...cur, [repo]: { message: queryErrorMessage(e) } }));
    } finally {
      setRepoBusy(repo, null);
    }
  };

  const handleManualRun = async (repo: string, force = false) => {
    setRepoBusy(repo, "run");
    clearRepoError(repo);
    setActionError("");
    setBanner(null);
    try {
      const res = await triggerGardenerRun(repo, force);
      setBanner({
        tone: "info",
        message: `${repo}: 수동 정원사 분석을 시작했어요 (#${res.run.id}).`,
      });
      await refreshAll(true);
    } catch (e) {
      const message = queryErrorMessage(e);
      const canForceRun = !force && (message.includes("승인 대기") || message.includes("열려 있는 정원사 작업"));
      setRepoErrors((cur) => ({ ...cur, [repo]: { message, canForceRun } }));
    } finally {
      setRepoBusy(repo, null);
    }
  };

  const handleProseAudit = async (repo: string) => {
    setRepoBusy(repo, "audit");
    clearRepoError(repo);
    setActionError("");
    setBanner(null);
    try {
      const res = await triggerGardenerProseAudit(repo);
      setBanner({
        tone: "success",
        message: `${repo}: /no-prose 감사 티켓을 발행했어요.`,
        ticket: { key: res.ticket.key, url: res.ticket.url },
      });
      await refreshAll(true);
    } catch (e) {
      setRepoErrors((cur) => ({ ...cur, [repo]: { message: queryErrorMessage(e) } }));
    } finally {
      setRepoBusy(repo, null);
    }
  };

  const handleSelectProposal = (proposalId: number) => {
    const target = allProposals.find((p) => p.id === proposalId);
    if (target && selectedRepo && !unknownRepo && target.repo !== selectedRepo) {
      setSelectedRepo("");
    }
    setFocusProposal((cur) => ({ id: proposalId, seq: (cur?.seq ?? 0) + 1 }));
  };

  const loadError = overviewQuery.error ? queryErrorMessage(overviewQuery.error) : "";

  return (
    <div className="mx-auto max-w-6xl space-y-5">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="flex flex-wrap items-center gap-2">
          <Sprout className="h-5 w-5 text-primary" aria-hidden />
          <h1 className="text-xl font-bold text-text-main sm:text-2xl">정원사</h1>
          {data && (
            <Badge status={activeRepoCount > 0 ? "info" : "draft"}>
              활성 {activeRepoCount}/{allRepos.length}
            </Badge>
          )}
          <HelpTip
            label="정원사 안내"
            content="레포별 반복 실수 분석, 제안 승인 게이트, 실행 기록, 리뷰 지적 현황을 관리해요."
          />
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <div className="flex flex-wrap items-center gap-2 rounded-lg border border-border bg-surface px-3 py-1.5">
            <span className="text-xs font-semibold text-text-main">전역 정원사</span>
            <button
              type="button"
              role="switch"
              aria-checked={globalEnabled}
              aria-label="전역 정원사 활성화"
              disabled={!data || globalBusy}
              onClick={() => void handleGlobalToggle()}
              className={cn(
                "relative inline-flex h-6 w-11 shrink-0 cursor-pointer items-center rounded-full border border-transparent transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-primary-200 disabled:cursor-not-allowed disabled:opacity-50",
                globalEnabled ? "bg-primary" : "bg-grey-300",
              )}
            >
              <span
                className={cn(
                  "pointer-events-none inline-block h-4 w-4 rounded-full bg-surface shadow-xs transition-transform",
                  globalEnabled ? "translate-x-5" : "translate-x-1",
                )}
              />
            </button>
            {data && !globalEnabled ? (
              <Badge
                status="warning"
                title="전역 정원사(global.garden.enabled)가 꺼져 있어 정기 자동 분석은 돌지 않아요. 수동 분석 실행과 제안 승인/기각은 언제든 사용할 수 있으며, 이중 설치본에서는 한 곳에서만 켜세요."
              >
                정기 꺼짐 · 수동 가능
              </Badge>
            ) : (
              <Badge status={globalEnabled ? "success" : "draft"}>
                {globalEnabled ? "켜짐" : "꺼짐"}
              </Badge>
            )}
          </div>

          <a href="#settings/garden" className="ui-button ui-button-sm ui-button-secondary">
            <SettingsIcon className="h-3.5 w-3.5" aria-hidden />
            전역 설정
          </a>

          <Button
            size="sm"
            variant="secondary"
            disabled={overviewQuery.isFetching}
            onClick={() => void overviewQuery.refetch()}
          >
            <RefreshCw className={cn("h-3.5 w-3.5", overviewQuery.isFetching && "animate-spin")} aria-hidden />
            새로고침
          </Button>
        </div>
      </div>

      {unknownRepo && (
        <div role="status" className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-warning-200 bg-warning-50 px-4 py-2.5 text-xs text-warning-800">
          <span>설정에 없는 레포예요: <strong className="font-mono">{selectedRepo}</strong></span>
          <Button size="sm" variant="secondary" onClick={() => setSelectedRepo("")}>
            전체 레포 보기
          </Button>
        </div>
      )}

      {banner && (
        <div
          role="status"
          className={cn(
            "flex flex-wrap items-center justify-between gap-2 rounded-lg border px-4 py-2.5 text-xs",
            banner.tone === "success"
              ? "border-success-200 bg-success-50 text-success-800"
              : "border-info-200 bg-info-50 text-info-800",
          )}
        >
          <span className="flex flex-wrap items-center gap-1.5">
            <span>{banner.message}</span>
            {banner.ticket && (
              banner.ticket.url ? (
                <a href={banner.ticket.url} target="_blank" rel="noreferrer" className="inline-flex items-center gap-1 font-semibold underline">
                  {banner.ticket.key}
                  <ExternalLink className="h-3 w-3" aria-hidden />
                </a>
              ) : (
                <strong className="font-semibold">{banner.ticket.key}</strong>
              )
            )}
          </span>
          <button type="button" onClick={() => setBanner(null)} className="font-medium underline">닫기</button>
        </div>
      )}

      {(actionError || loadError) && (
        <p role="alert" className="text-sm text-danger-700">{actionError || loadError}</p>
      )}

      <div className="grid grid-cols-2 gap-3 lg:grid-cols-4">
        <SummaryCard
          label="승인 대기 제안"
          value={data ? pendingCount : "-"}
          sub={pendingCount > 0 ? "검토 후 티켓 발행 필요" : "대기 제안 없음"}
          tone={pendingCount > 0 ? "text-warning-700" : "text-text-main"}
          onClick={() => {
            setActiveTab("overview");
            if (typeof document !== "undefined") {
              document.getElementById("gardener-proposals")?.scrollIntoView({ behavior: "smooth", block: "start" });
            }
          }}
        />
        <SummaryCard
          label="활성 레포"
          value={data ? `${activeRepoCount} / ${allRepos.length}` : "-"}
          sub={data ? `즉시 분석 조건 충족 ${data.eligible_count}개` : undefined}
          tone={activeRepoCount > 0 ? "text-primary" : "text-text-main"}
        />
        <SummaryCard
          label="열린 리뷰 지적"
          value={data ? totalOpenFindings : "-"}
          sub="review_findings (open)"
          tone={totalOpenFindings > 0 ? "text-info-700" : "text-text-main"}
          onClick={() => setActiveTab("findings")}
        />
        <SummaryCard
          label="실행 중"
          value={data ? runningCount : "-"}
          sub={data ? `최근 기록 ${allRuns.length}건` : undefined}
          tone={runningCount > 0 ? "text-info-700" : "text-text-main"}
        />
      </div>

      <nav aria-label="정원사 탭" className="flex gap-2 border-b border-border">
        <button
          type="button"
          onClick={() => setActiveTab("overview")}
          aria-current={activeTab === "overview" ? "page" : undefined}
          className={cn(
            "cursor-pointer whitespace-nowrap border-b-2 px-4 py-2.5 text-sm font-semibold",
            activeTab === "overview" ? "border-primary text-primary" : "border-transparent text-text-muted hover:text-text-main",
          )}
        >
          정원사 현황
        </button>
        <button
          type="button"
          onClick={() => setActiveTab("findings")}
          aria-current={activeTab === "findings" ? "page" : undefined}
          className={cn(
            "cursor-pointer whitespace-nowrap border-b-2 px-4 py-2.5 text-sm font-semibold",
            activeTab === "findings" ? "border-primary text-primary" : "border-transparent text-text-muted hover:text-text-main",
          )}
        >
          리뷰 지적 현황{data ? ` (${totalOpenFindings})` : ""}
        </button>
      </nav>

      {overviewQuery.isLoading && !data ? (
        <p role="status" className="text-sm text-text-muted">정원사 상태를 불러오는 중…</p>
      ) : activeTab === "findings" ? (
        <GardenerFindings
          repos={repoNames}
          repoFilter={unknownRepo ? "" : selectedRepo}
          onRepoFilterChange={setSelectedRepo}
          onChanged={() => refreshAll()}
        />
      ) : (
        <div className="space-y-6">
          <section className="space-y-3">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex flex-wrap items-center gap-2">
                <h2 className="text-base font-bold text-text-main sm:text-lg">레포별 상태 · 제어</h2>
                <Badge status="draft">{visibleRepos.length}개</Badge>
              </div>
              {selectedRepo && !unknownRepo && (
                <div className="flex items-center gap-2">
                  <Badge status="info">필터: {selectedRepo}</Badge>
                  <Button size="sm" variant="secondary" onClick={() => setSelectedRepo("")}>
                    전체 레포 보기
                  </Button>
                </div>
              )}
            </div>

            {visibleRepos.length === 0 ? (
              <Card className="p-6 text-center text-sm text-text-muted">
                등록된 레포가 없어요.{" "}
                <a href="#projects" className="font-semibold text-primary underline">프로젝트</a>에서 레포를 먼저 연결해 주세요.
              </Card>
            ) : (
              <div className="space-y-3">
                {visibleRepos.map((repoStatus) => (
                  <RepoControlCard
                    key={repoStatus.repo}
                    item={repoStatus}
                    projects={projects}
                    busyKind={repoBusyMap[repoStatus.repo]}
                    errorState={repoErrors[repoStatus.repo]}
                    onToggle={(nextEnabled) =>
                      void handleRepoConfigPatch(
                        repoStatus.repo,
                        "toggle",
                        { enabled: nextEnabled },
                        `${repoStatus.repo}: 정원사를 ${nextEnabled ? "켰어요" : "껐어요"}.`,
                      )
                    }
                    onModeChange={(nextMode) =>
                      void handleRepoConfigPatch(
                        repoStatus.repo,
                        "mode",
                        { mode: nextMode },
                        `${repoStatus.repo}: 발행 모드를 '${GARDEN_MODE_INFO[nextMode].label}'로 바꿨어요.`,
                      )
                    }
                    onRun={(force) => void handleManualRun(repoStatus.repo, force)}
                    onProseAudit={() => void handleProseAudit(repoStatus.repo)}
                    onOpenFindings={() => openFindingsForRepo(repoStatus.repo)}
                  />
                ))}
              </div>
            )}
          </section>

          <GardenerProposals
            proposals={allProposals}
            repos={repoNames}
            repoFilter={unknownRepo ? "" : selectedRepo}
            onRepoFilterChange={setSelectedRepo}
            onChanged={() => refreshAll(true)}
            focusProposal={focusProposal}
          />

          <GardenerRecurrence
            recurrence={data?.recurrence}
            repoFilter={unknownRepo ? "" : selectedRepo}
          />

          <GardenerHistory
            repos={repoNames}
            repoFilter={unknownRepo ? "" : selectedRepo}
            onRepoFilterChange={setSelectedRepo}
            proposals={allProposals}
            initialRuns={allRuns}
            onSelectProposal={handleSelectProposal}
          />
        </div>
      )}
    </div>
  );
}

function RepoControlCard({
  item,
  projects,
  busyKind,
  errorState,
  onToggle,
  onModeChange,
  onRun,
  onProseAudit,
  onOpenFindings,
}: {
  item: GardenerRepoStatus;
  projects: Project[] | null;
  busyKind?: "toggle" | "mode" | "run" | "audit";
  errorState?: { message: string; canForceRun?: boolean };
  onToggle: (nextEnabled: boolean) => void;
  onModeChange: (nextMode: GardenMode) => void;
  onRun: (force: boolean) => void;
  onProseAudit: () => void;
  onOpenFindings: () => void;
}) {
  const busy = Boolean(busyKind);
  const running = Boolean(item.running_run);
  const modeInfo = GARDEN_MODE_INFO[item.garden.mode] ?? GARDEN_MODE_INFO.propose;
  const lastRunStatus = item.last_run?.status ?? item.last_result;
  const lastStatusInfo = lastRunStatus ? GARDENER_RUN_STATUS_INFO[lastRunStatus] : null;
  const intervalLabel = GARDEN_INTERVAL_LABELS[item.garden.interval] ?? item.garden.interval;
  const settingsUrl = repoSettingsHref(item.repo, projects);

  return (
    <Card className="p-4">
      <div className="flex flex-col gap-4 lg:flex-row lg:items-start lg:justify-between">
        <div className="min-w-0 flex-1 space-y-2">
          <div className="flex flex-wrap items-center gap-2">
            <a href={gardenerHref(item.repo)} className="font-mono text-base font-bold text-text-main hover:text-primary hover:underline">
              {item.repo}
            </a>
            <Badge status={item.garden.enabled ? "success" : "draft"}>
              {item.garden.enabled ? "켜짐" : "꺼짐"}
            </Badge>
            <Badge status={modeInfo.badge}>{modeInfo.label}</Badge>
            {running && <Badge status="info">실행 중 #{item.running_run?.id}</Badge>}
            {item.pending_proposals_count > 0 && (
              <Badge status="warning">대기 제안 {item.pending_proposals_count}건</Badge>
            )}
          </div>

          <div className="flex flex-wrap items-center gap-x-4 gap-y-1 text-xs text-text-muted">
            <span>주기 <strong className="font-medium text-text-main">{intervalLabel}</strong></span>
            <span>최소 반복 <strong className="font-medium text-text-main">{item.garden.min_occurrences ?? 2} PR</strong></span>
            <span>최소 머지 <strong className="font-medium text-text-main">{item.garden.min_merged_prs ?? 1}건</strong></span>
            <span>회당 최대 <strong className="font-medium text-text-main">{item.garden.max_prs ?? 1}건</strong></span>
            <a href={settingsUrl} className="font-medium text-primary hover:underline">
              상세 설정
            </a>
          </div>

          <div className="flex flex-wrap items-center gap-x-4 gap-y-1 text-xs text-text-muted">
            <button
              type="button"
              onClick={onOpenFindings}
              className="cursor-pointer font-medium text-primary hover:underline"
            >
              열린 리뷰 지적 {item.open_findings_count}건
            </button>
            <span>최근 머지 PR {item.merged_prs_since}건</span>
            <span className="inline-flex items-center gap-1.5">
              <span>마지막 실행:</span>
              {lastStatusInfo ? (
                <>
                  <Badge status={lastStatusInfo.status}>{lastStatusInfo.label}</Badge>
                  <span title={formatDateTime(item.last_run_at)}>{ago(item.last_run_at)}</span>
                </>
              ) : (
                <span>기록 없음</span>
              )}
            </span>
          </div>

          {(item.open_gardener_tickets.length > 0 || item.open_gardener_prs.length > 0) && (
            <div className="flex flex-wrap items-center gap-2 text-xs text-text-muted">
              <span>열린 정원사 작업:</span>
              {item.open_gardener_tickets.map((t) => (
                t.url ? (
                  <a key={t.gid} href={t.url} target="_blank" rel="noreferrer" className="font-mono text-primary underline">
                    {t.key || t.gid}
                  </a>
                ) : (
                  <span key={t.gid} className="font-mono text-text-main">{t.key || t.gid}</span>
                )
              ))}
              {item.open_gardener_prs.map((pr) => (
                <a key={pr.url} href={pr.url} target="_blank" rel="noreferrer" className="font-mono text-primary underline">
                  PR #{pr.number}
                </a>
              ))}
            </div>
          )}
        </div>

        <div className="flex shrink-0 flex-wrap items-center gap-2">
          <div className="flex items-center gap-2">
            <button
              type="button"
              role="switch"
              aria-checked={item.garden.enabled}
              aria-label={`${item.repo} 정원사 활성화`}
              disabled={busy}
              onClick={() => onToggle(!item.garden.enabled)}
              className={cn(
                "relative inline-flex h-6 w-11 shrink-0 cursor-pointer items-center rounded-full border border-transparent transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-primary-200 disabled:cursor-not-allowed disabled:opacity-50",
                item.garden.enabled ? "bg-primary" : "bg-grey-300",
              )}
            >
              <span
                className={cn(
                  "pointer-events-none inline-block h-4 w-4 rounded-full bg-surface shadow-xs transition-transform",
                  item.garden.enabled ? "translate-x-5" : "translate-x-1",
                )}
              />
            </button>
          </div>

          <Select
            aria-label={`${item.repo} 발행 모드`}
            size="sm"
            value={item.garden.mode}
            disabled={busy}
            onChange={(e) => onModeChange(e.target.value as GardenMode)}
          >
            <option value="propose">제안 승인 후 발행</option>
            <option value="auto_ticket">자동 티켓 발행</option>
          </Select>

          <Button
            size="sm"
            variant="primary"
            disabled={busy || running}
            loading={busyKind === "run"}
            onClick={() => onRun(false)}
          >
            <Play className="h-3.5 w-3.5" aria-hidden />
            지금 분석 실행
          </Button>

          <ConfirmButton
            size="sm"
            variant="secondary"
            disabled={busy || !item.garden.prose_audit}
            loading={busyKind === "audit"}
            confirmLabel="감사 티켓 발행"
            title={
              item.garden.prose_audit
                ? "AGENTS.md와 문서의 산문 규칙을 코드·체크로 승격하는 티켓을 발행해요"
                : "상세 설정에서 '수동 /no-prose 감사 허용'을 먼저 켜고 저장하세요"
            }
            message={`${item.repo}에 /no-prose 산문 감사 티켓을 1건 발행할까요?`}
            onConfirm={onProseAudit}
          >
            <Sparkles className="h-3.5 w-3.5" aria-hidden />
            /no-prose 감사
          </ConfirmButton>
        </div>
      </div>

      {errorState && (
        <div role="alert" className="mt-3 flex flex-wrap items-center gap-2 rounded-lg border border-danger-200 bg-danger-50 px-3 py-2 text-xs text-danger-800">
          <span className="flex-1">{errorState.message}</span>
          {errorState.canForceRun && (
            <ConfirmButton
              size="sm"
              variant="secondary"
              disabled={busy || running}
              confirmLabel="강제 실행"
              message={`열려 있는 제안/작업이 있어도 ${item.repo} 정원사 분석을 강제로 실행할까요?`}
              onConfirm={() => onRun(true)}
            >
              강제 실행
            </ConfirmButton>
          )}
        </div>
      )}
    </Card>
  );
}

function SummaryCard({
  label,
  value,
  sub,
  tone = "text-text-main",
  onClick,
}: {
  label: string;
  value: number | string;
  sub?: string;
  tone?: string;
  onClick?: () => void;
}) {
  const inner = (
    <>
      <div className="text-xs font-medium text-text-muted">{label}</div>
      <div className={cn("mt-1 text-2xl font-bold tabular-nums", tone)}>{value}</div>
      {sub && <div className="mt-0.5 text-xs text-text-muted">{sub}</div>}
    </>
  );
  if (onClick) {
    return (
      <Card className="p-4 transition-colors hover:bg-grey-50">
        <button type="button" onClick={onClick} className="w-full cursor-pointer text-left">
          {inner}
        </button>
      </Card>
    );
  }
  return <Card className="p-4">{inner}</Card>;
}
