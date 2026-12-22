import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { RefreshCw } from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import {
  fetchModelEvalLive,
  fetchModelEvalRun,
  fetchModelEvalRuns,
  fetchModelEvalSuites,
  startModelEvalRun,
  stopModelEvalRun,
} from "../api";
import { queryErrorMessage, queryKeys, withTimeout } from "../app/query";
import type {
  BenchmarkRunsResponse,
  ModelEvalDays,
  ModelEvalMode,
  ModelEvalRole,
} from "../types";
import { Button, Card, SegmentedControl, type SegmentedOption } from "../ui";
import { BenchmarkControlPanel, CaseComparisonTable } from "./modelEval/BenchmarkPanel";
import { DetailMetricsTable, type DetailTableColumn } from "./modelEval/DetailMetricsTable";
import {
  BENCHMARK_AXES,
  BENCHMARK_FORMULA,
  LIVE_DAYS_OPTIONS,
  buildBenchmarkCatalogOptions,
  formatCandidateLabel,
  formatDecimal,
  formatDuration,
  formatPct,
  formatScore,
  formatTokens,
  isRunActive,
  partitionLiveModelsBySample,
  recomputeBenchmarkSummaries,
  recomputeLiveModels,
  resolveLiveEffectiveSelection,
  resolveLiveSelectAllTarget,
  resolveLowSampleExpanded,
  type RankedBenchmarkSummary,
  type RankedLiveModel,
} from "./modelEval/helpers";
import { ModelEvalCharts, type ChartModelSeries, type GroupedBarMetricDef } from "./modelEval/ModelEvalCharts";
import { ModelSelector, type ModelChipOption } from "./modelEval/ModelSelector";
import { ScorecardCards, type ScorecardCardItem } from "./modelEval/ScorecardCards";

const MODE_OPTIONS: readonly SegmentedOption<ModelEvalMode>[] = [
  { value: "live", label: "실운영 비교" },
  { value: "benchmark", label: "벤치마크 실행" },
];

const ROLE_OPTIONS: readonly SegmentedOption<ModelEvalRole>[] = [
  { value: "work", label: "작업 (work)" },
  { value: "review", label: "리뷰 (review)" },
];

const DAYS_OPTIONS: readonly SegmentedOption<ModelEvalDays>[] = LIVE_DAYS_OPTIONS.map((d) => ({
  value: d.value,
  label: d.label,
}));

export function ModelEval() {
  const [mode, setMode] = useState<ModelEvalMode>("live");
  const [role, setRole] = useState<ModelEvalRole>("work");
  const [days, setDays] = useState<ModelEvalDays>(30);

  return (
    <div className="mx-auto max-w-7xl space-y-4">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h1 className="text-xl font-bold text-text-main sm:text-2xl">모델 평가</h1>
          <p className="mt-0.5 text-xs text-text-muted">
            실운영 티켓·리뷰 기록 비교와 골든셋 멀티 모델 벤치마크를 한곳에서 확인해요.
          </p>
        </div>
        <SegmentedControl
          aria-label="모델 평가 모드"
          options={MODE_OPTIONS}
          value={mode}
          onChange={setMode}
        />
      </div>

      {mode === "live" ? (
        <LiveEvalSection
          role={role}
          days={days}
          onRoleChange={setRole}
          onDaysChange={setDays}
        />
      ) : (
        <BenchmarkEvalSection />
      )}
    </div>
  );
}

function LiveEvalSection({
  role,
  days,
  onRoleChange,
  onDaysChange,
}: {
  role: ModelEvalRole;
  days: ModelEvalDays;
  onRoleChange: (role: ModelEvalRole) => void;
  onDaysChange: (days: ModelEvalDays) => void;
}) {
  const liveQuery = useQuery({
    queryKey: queryKeys.modelEvalLive(role, days),
    queryFn: ({ signal }) => withTimeout((sig) => fetchModelEvalLive(role, days, sig), signal),
  });

  const data = liveQuery.data;
  const rawModels = data?.models ?? [];
  const axes = data?.axes ?? [];
  const lowSampleThreshold = data?.low_sample_threshold ?? 15;

  // null means default selection (sufficient-sample models only, or low-sample fallback if none).
  const [selectedOverride, setSelectedOverride] = useState<ReadonlySet<string> | null>(null);
  // null means auto (expanded only when all available models are low-sample).
  const [lowSampleExpandedOverride, setLowSampleExpandedOverride] = useState<boolean | null>(null);

  const handleRoleChange = (nextRole: ModelEvalRole) => {
    if (nextRole === role) return;
    setSelectedOverride(null);
    setLowSampleExpandedOverride(null);
    onRoleChange(nextRole);
  };

  const handleDaysChange = (nextDays: ModelEvalDays) => {
    if (nextDays === days) return;
    setSelectedOverride(null);
    setLowSampleExpandedOverride(null);
    onDaysChange(nextDays);
  };

  const effectiveSelected = useMemo(
    () => resolveLiveEffectiveSelection(rawModels, selectedOverride),
    [rawModels, selectedOverride],
  );

  const lowSampleExpanded = useMemo(
    () => resolveLowSampleExpanded(rawModels, lowSampleExpandedOverride),
    [rawModels, lowSampleExpandedOverride],
  );

  const selectAllTarget = useMemo(
    () => resolveLiveSelectAllTarget(rawModels, lowSampleExpanded),
    [rawModels, lowSampleExpanded],
  );

  const isSelectAllDisabled = useMemo(
    () =>
      rawModels.length === 0 ||
      (effectiveSelected.size === selectAllTarget.keys.size &&
        [...selectAllTarget.keys].every((k) => effectiveSelected.has(k))),
    [rawModels.length, effectiveSelected, selectAllTarget],
  );

  const colorIndexByKey = useMemo(() => {
    const map = new Map<string, number>();
    for (let i = 0; i < rawModels.length; i++) {
      const m = rawModels[i];
      if (m) map.set(m.key, i);
    }
    return map;
  }, [rawModels]);

  const { sufficient: sufficientModels, lowSample: lowSampleModels } = useMemo(
    () => partitionLiveModelsBySample(rawModels),
    [rawModels],
  );

  const sufficientChipOptions: ModelChipOption[] = useMemo(
    () =>
      sufficientModels.map((m) => ({
        key: m.key,
        label: m.label,
        tool: m.tool || "unknown",
        sublabel: `n=${m.n}`,
        badge: m.low_sample ? "표본 부족" : undefined,
      })),
    [sufficientModels],
  );

  const lowSampleChipOptions: ModelChipOption[] = useMemo(
    () =>
      lowSampleModels.map((m) => ({
        key: m.key,
        label: m.label,
        tool: m.tool || "unknown",
        sublabel: `n=${m.n}`,
        badge: m.low_sample ? "표본 부족" : undefined,
      })),
    [lowSampleModels],
  );

  const ranked = useMemo(
    () => recomputeLiveModels(rawModels, axes, effectiveSelected),
    [rawModels, axes, effectiveSelected],
  );

  const toggleKey = (key: string) => {
    const next = new Set(effectiveSelected);
    if (next.has(key)) next.delete(key);
    else next.add(key);
    setSelectedOverride(next);
  };

  const cardItems: ScorecardCardItem[] = useMemo(
    () =>
      ranked.map((m) => ({
        key: m.key,
        label: m.label,
        tool: m.tool || "unknown",
        rank: m.rank,
        score: m.score,
        sampleLabel: `표본 n=${m.n}`,
        lowSample: m.low_sample,
        lowSampleThreshold: data?.low_sample_threshold ?? 15,
        colorIndex: colorIndexByKey.get(m.key) ?? 0,
        metrics: role === "work"
          ? [
              { label: "1회 통과율", value: formatPct(m.first_pass_rate) },
              { label: "개입률", value: formatPct(m.intervention_rate) },
              { label: "CI 통과율", value: formatPct(m.ci_pass_rate) },
              { label: "평균 신규 토큰", value: formatTokens(m.new_tokens_mean) },
            ]
          : [
              { label: "오탐(Override)률", value: formatPct(m.override_rate) },
              { label: "누락률", value: formatPct(m.miss_rate) },
              { label: "리뷰당 지적", value: formatDecimal(m.findings_per_review, 2) },
              { label: "평균 신규 토큰", value: formatTokens(m.new_tokens_mean) },
            ],
      })),
    [ranked, role, data?.low_sample_threshold, colorIndexByKey],
  );

  const chartSeries: ChartModelSeries[] = useMemo(
    () =>
      ranked.map((m) => ({
        key: m.key,
        label: m.label,
        colorIndex: colorIndexByKey.get(m.key) ?? 0,
        radar: m.radar,
        score: m.score,
        avgTokens: m.new_tokens_mean,
        n: m.n,
      })),
    [ranked, colorIndexByKey],
  );

  const rankedByKey = useMemo(() => new Map(ranked.map((m) => [m.key, m])), [ranked]);

  const barMetrics: GroupedBarMetricDef[] = useMemo(
    () =>
      axes.map((axis) => ({
        key: axis.key,
        label: axis.label,
        getScore: (s) => s.radar[axis.key] ?? null,
        getRawLabel: (s) => {
          const row = rankedByKey.get(s.key);
          if (!row) return "-";
          const raw = (row as unknown as Record<string, unknown>)[axis.metric];
          if (typeof raw !== "number") return "-";
          if (axis.metric.endsWith("_rate")) return formatPct(raw);
          if (axis.metric === "new_tokens_mean") return formatTokens(raw);
          if (axis.metric === "duration_s_mean") return formatDuration(raw);
          return formatDecimal(raw, 2);
        },
      })),
    [axes, rankedByKey],
  );

  type LiveTableRow = RankedLiveModel & { colorIndex: number };
  const tableRows: LiveTableRow[] = useMemo(
    () =>
      ranked.map((m) => ({
        ...m,
        colorIndex: colorIndexByKey.get(m.key) ?? 0,
      })),
    [ranked, colorIndexByKey],
  );

  const tableColumns: DetailTableColumn<LiveTableRow>[] = useMemo(() => {
    const scoreCol: DetailTableColumn<LiveTableRow> = {
      id: "score",
      label: "종합 점수",
      direction: "higher",
      getSortValue: (r) => r.score,
      getBestValue: (r) => r.score,
      render: (r) => formatScore(r.score),
    };
    const nCol: DetailTableColumn<LiveTableRow> = {
      id: "n",
      label: "표본 (n)",
      getSortValue: (r) => r.n,
      render: (r) => String(r.n),
    };
    const tokCol: DetailTableColumn<LiveTableRow> = {
      id: "tokens",
      label: "평균 신규 토큰",
      direction: "lower",
      getSortValue: (r) => r.new_tokens_mean,
      getBestValue: (r) => r.new_tokens_mean,
      render: (r) => formatTokens(r.new_tokens_mean),
    };
    const durCol: DetailTableColumn<LiveTableRow> = {
      id: "duration",
      label: "평균 소요시간",
      direction: "lower",
      getSortValue: (r) => r.duration_s_mean,
      getBestValue: (r) => r.duration_s_mean,
      render: (r) => formatDuration(r.duration_s_mean),
    };

    if (role === "work") {
      return [
        scoreCol,
        nCol,
        {
          id: "first_pass_rate",
          label: "1회 통과율",
          direction: "higher",
          getSortValue: (r) => r.first_pass_rate,
          getBestValue: (r) => r.first_pass_rate,
          render: (r) => formatPct(r.first_pass_rate),
        },
        {
          id: "avg_rework",
          label: "평균 재작업",
          direction: "lower",
          getSortValue: (r) => r.avg_rework,
          getBestValue: (r) => r.avg_rework,
          render: (r) => formatDecimal(r.avg_rework, 2),
        },
        {
          id: "intervention_rate",
          label: "개입률",
          direction: "lower",
          getSortValue: (r) => r.intervention_rate,
          getBestValue: (r) => r.intervention_rate,
          render: (r) => formatPct(r.intervention_rate),
        },
        {
          id: "ci_pass_rate",
          label: "CI 통과율",
          direction: "higher",
          getSortValue: (r) => r.ci_pass_rate,
          getBestValue: (r) => r.ci_pass_rate,
          render: (r) => formatPct(r.ci_pass_rate),
        },
        {
          id: "findings_per_pr",
          label: "PR당 지적",
          direction: "lower",
          getSortValue: (r) => r.findings_per_pr,
          getBestValue: (r) => r.findings_per_pr,
          render: (r) => formatDecimal(r.findings_per_pr, 2),
        },
        tokCol,
        durCol,
      ];
    }

    return [
      scoreCol,
      nCol,
      {
        id: "override_rate",
        label: "오탐(Override)률",
        direction: "lower",
        getSortValue: (r) => r.override_rate,
        getBestValue: (r) => r.override_rate,
        render: (r) => formatPct(r.override_rate),
      },
      {
        id: "miss_rate",
        label: "누락률",
        direction: "lower",
        getSortValue: (r) => r.miss_rate,
        getBestValue: (r) => r.miss_rate,
        render: (r) => formatPct(r.miss_rate),
      },
      {
        id: "findings_per_review",
        label: "리뷰당 지적",
        direction: "higher",
        getSortValue: (r) => r.findings_per_review,
        getBestValue: (r) => r.findings_per_review,
        render: (r) => formatDecimal(r.findings_per_review, 2),
      },
      tokCol,
      durCol,
    ];
  }, [role]);

  return (
    <div className="space-y-4">
      {/* Control bar */}
      <Card className="flex flex-wrap items-center justify-between gap-3 p-3">
        <div className="flex flex-wrap items-center gap-3">
          <SegmentedControl
            aria-label="평가 역할"
            options={ROLE_OPTIONS}
            value={role}
            onChange={handleRoleChange}
          />
          <SegmentedControl
            aria-label="조회 기간"
            options={DAYS_OPTIONS}
            value={days}
            onChange={handleDaysChange}
          />
        </div>
        <Button
          size="sm"
          variant="secondary"
          loading={liveQuery.isFetching}
          onClick={() => void liveQuery.refetch()}
        >
          <RefreshCw className="h-3.5 w-3.5" aria-hidden />
          새로고침
        </Button>
      </Card>

      {liveQuery.isPending ? (
        <Card className="p-6 text-sm text-text-muted">실운영 모델 평가 데이터를 불러오는 중…</Card>
      ) : liveQuery.error ? (
        <Card className="p-6">
          <p role="alert" className="text-sm text-danger-700">
            실운영 모델 평가를 불러오지 못했어요: {queryErrorMessage(liveQuery.error)}
          </p>
        </Card>
      ) : rawModels.length === 0 ? (
        <Card className="p-6 text-sm text-text-muted">
          선택한 기간에 완료된 {role === "work" ? "작업" : "리뷰"} 실행 기록이 없어요. 기간을 넓히거나 벤치마크 실행 모드를 사용해 보세요.
        </Card>
      ) : (
        <>
          <ModelSelector
            title="비교할 모델 선택"
            description="(tool, model, effort) 조합을 켜고 끄면 카드·그래프·표의 상대 점수와 순위가 즉시 재계산돼요."
            options={sufficientChipOptions}
            collapsedOptions={lowSampleChipOptions}
            collapsedSectionLabel="표본 적은 모델"
            collapsedSectionHint={`n<${lowSampleThreshold}`}
            collapsedExpanded={lowSampleExpanded}
            onToggleCollapsed={() => setLowSampleExpandedOverride(!lowSampleExpanded)}
            collapsedEmptyNotice={`표본이 충분한 모델(n≥${lowSampleThreshold})이 없어 표본 적은 모델을 기본으로 표시하고 있어요.`}
            selectAllLabel={selectAllTarget.sufficientOnly ? "충분한 표본 선택" : "전체 선택"}
            selectAllDisabled={isSelectAllDisabled}
            selectedKeys={effectiveSelected}
            colorIndexByKey={colorIndexByKey}
            onToggle={toggleKey}
            onSelectAll={() => setSelectedOverride(new Set(selectAllTarget.keys))}
            onClearAll={() => setSelectedOverride(new Set())}
          />

          <ScorecardCards items={cardItems} />

          <ModelEvalCharts
            axes={axes}
            series={chartSeries}
            barMetrics={barMetrics}
            formula={data?.formula ?? ""}
            bubbleSizing
            qualityAxisLabel="종합 점수"
          />

          <DetailMetricsTable
            title="모델별 상세 지표표"
            subtitle="열 헤더를 눌러 정렬할 수 있어요. 표본 수가 부족한 모델은 경고 아이콘으로 표시돼요."
            rows={tableRows}
            columns={tableColumns}
            defaultSortId="score"
          />
        </>
      )}
    </div>
  );
}

function BenchmarkEvalSection() {
  const qc = useQueryClient();
  const [selectedSuites, setSelectedSuites] = useState<Set<string>>(new Set());
  const [suitesInitialized, setSuitesInitialized] = useState(false);
  const [selectedKeys, setSelectedKeys] = useState<Set<string>>(new Set());
  const [candidatesInitialized, setCandidatesInitialized] = useState(false);
  const [selectedRunId, setSelectedRunId] = useState<number | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);

  const suitesQuery = useQuery({
    queryKey: queryKeys.modelEvalSuites(),
    queryFn: ({ signal }) => withTimeout((sig) => fetchModelEvalSuites(false, sig), signal),
  });

  const runsQuery = useQuery({
    queryKey: queryKeys.modelEvalRuns(30),
    queryFn: ({ signal }) => withTimeout((sig) => fetchModelEvalRuns(30, sig), signal),
    refetchInterval: (query) => {
      const hasActive = query.state.data?.runs.some((r) => isRunActive(r.status));
      return hasActive ? 2500 : false;
    },
  });

  const suites = suitesQuery.data?.suites ?? [];
  const catalog = suitesQuery.data?.candidates;
  const runs = runsQuery.data?.runs ?? [];

  const activeRunId = useMemo(() => {
    if (selectedRunId !== null && runs.some((r) => r.id === selectedRunId)) {
      return selectedRunId;
    }
    return runs[0]?.id ?? null;
  }, [selectedRunId, runs]);

  const activeRunMeta = useMemo(
    () => runs.find((r) => r.id === activeRunId) ?? null,
    [runs, activeRunId],
  );

  const runDetailQuery = useQuery({
    queryKey: queryKeys.modelEvalRun(activeRunId),
    queryFn: ({ signal }) => {
      if (activeRunId === null) throw new Error("실행 ID가 없어요");
      return withTimeout((sig) => fetchModelEvalRun(activeRunId, sig), signal);
    },
    enabled: activeRunId !== null,
    refetchInterval: (query) => {
      const status = query.state.data?.run.status ?? activeRunMeta?.status;
      return isRunActive(status) ? 2000 : false;
    },
  });

  const detail = runDetailQuery.data;
  const activeRun = detail?.run ?? activeRunMeta;

  // Initialize suite selection with all available suites once loaded.
  useEffect(() => {
    if (!suitesInitialized && suites.length > 0) {
      setSelectedSuites(new Set(suites.map((s) => s.id)));
      setSuitesInitialized(true);
    }
  }, [suites, suitesInitialized]);

  const catalogOptions = useMemo(
    () => buildBenchmarkCatalogOptions(catalog, activeRun?.candidates ?? []),
    [catalog, activeRun?.candidates],
  );

  // Initialize candidate selection with the latest run's candidates (or first available catalog candidate).
  useEffect(() => {
    if (candidatesInitialized || catalogOptions.length === 0) return;
    if (activeRun && activeRun.candidates.length > 0) {
      setSelectedKeys(new Set(activeRun.candidates.map((c) => c.key)));
      setCandidatesInitialized(true);
      return;
    }
    if (runsQuery.isFetched) {
      const firstAvail = catalogOptions.filter((o) => o.available).slice(0, 2);
      setSelectedKeys(new Set((firstAvail.length ? firstAvail : catalogOptions.slice(0, 2)).map((o) => o.key)));
      setCandidatesInitialized(true);
    }
  }, [candidatesInitialized, catalogOptions, activeRun, runsQuery.isFetched]);

  const refreshCatalogMutation = useMutation({
    mutationFn: () => fetchModelEvalSuites(true),
    onMutate: () => setActionError(null),
    onSuccess: (next) => {
      qc.setQueryData(queryKeys.modelEvalSuites(), next);
    },
    onError: (err) => setActionError(queryErrorMessage(err)),
  });

  const selectedCatalogOptions = useMemo(
    () => catalogOptions.filter((o) => selectedKeys.has(o.key)),
    [catalogOptions, selectedKeys],
  );
  const effectiveSelectedKeys = useMemo(
    () => new Set(selectedCatalogOptions.map((o) => o.key)),
    [selectedCatalogOptions],
  );
  const unavailableSelectedCount = useMemo(
    () => selectedCatalogOptions.filter((o) => !o.available).length,
    [selectedCatalogOptions],
  );

  const startMutation = useMutation({
    mutationFn: () => {
      const candidates = selectedCatalogOptions.map((o) => ({
        tool: o.tool,
        model: o.model,
        effort: o.effort,
        ultracode: o.ultracode,
      }));
      return startModelEvalRun([...selectedSuites], candidates);
    },
    onMutate: () => setActionError(null),
    onSuccess: (res) => {
      // Prepend the new run immediately so activeRunId does not flash the prior run before refetch resolves.
      qc.setQueryData<BenchmarkRunsResponse>(queryKeys.modelEvalRuns(30), (prev) => {
        const rest = prev?.runs.filter((r) => r.id !== res.run.id) ?? [];
        return { runs: [res.run, ...rest] };
      });
      setSelectedRunId(res.run.id);
      void qc.invalidateQueries({ queryKey: queryKeys.modelEvalRuns(30) });
      void qc.invalidateQueries({ queryKey: queryKeys.modelEvalRun(res.run.id) });
    },
    onError: (err) => setActionError(queryErrorMessage(err)),
  });

  const stopMutation = useMutation({
    mutationFn: (runId: number) => stopModelEvalRun(runId),
    onMutate: () => setActionError(null),
    onSuccess: (res) => {
      void qc.invalidateQueries({ queryKey: queryKeys.modelEvalRuns(30) });
      void qc.invalidateQueries({ queryKey: queryKeys.modelEvalRun(res.run.id) });
    },
    onError: (err) => setActionError(queryErrorMessage(err)),
  });

  const colorIndexByKey = useMemo(() => {
    const map = new Map<string, number>();
    for (let i = 0; i < catalogOptions.length; i++) {
      const o = catalogOptions[i];
      if (o) map.set(o.key, i);
    }
    return map;
  }, [catalogOptions]);

  const chipOptions: ModelChipOption[] = useMemo(
    () =>
      catalogOptions.map((o) => ({
        key: o.key,
        label: o.label,
        tool: o.tool,
        badge: !o.available ? "미설치" : o.inCurrentRun ? "결과 있음" : undefined,
        unavailable: !o.available,
        mutedNote: !o.available ? `${o.tool} CLI가 설치되어 있지 않아요.` : undefined,
      })),
    [catalogOptions],
  );

  const toggleKey = (key: string) => {
    setSelectedKeys((prev) => {
      const next = new Set(prev);
      if (next.has(key)) next.delete(key);
      else next.add(key);
      return next;
    });
  };

  const handleSelectRun = (runId: number) => {
    setSelectedRunId(runId);
    const target = runs.find((r) => r.id === runId);
    if (target && target.candidates.length > 0) {
      setSelectedKeys(new Set(target.candidates.map((c) => c.key)));
    }
  };

  const toggleSuite = (suiteId: string) => {
    setSelectedSuites((prev) => {
      const next = new Set(prev);
      if (next.has(suiteId)) next.delete(suiteId);
      else next.add(suiteId);
      return next;
    });
  };

  const ranked = useMemo(
    () => recomputeBenchmarkSummaries(detail?.summary ?? [], detail?.results ?? [], selectedKeys),
    [detail?.summary, detail?.results, selectedKeys],
  );

  const cardItems: ScorecardCardItem[] = useMemo(
    () =>
      ranked.map((s) => ({
        key: s.key,
        label: formatCandidateLabel(s),
        tool: s.tool,
        rank: s.rank,
        score: s.score,
        sampleLabel: `케이스 ${s.passed_cases}/${s.completed_cases}${s.error_cases > 0 ? ` · 오류 ${s.error_cases}` : ""}`,
        colorIndex: colorIndexByKey.get(s.key) ?? 0,
        metrics: [
          { label: "정확도", value: formatPct(s.accuracy) },
          { label: "재현율 (Recall)", value: formatPct(s.recall) },
          { label: "오탐률 (FP)", value: formatPct(s.fp_rate) },
          { label: "평균 신규 토큰", value: formatTokens(s.avg_tokens) },
        ],
      })),
    [ranked, colorIndexByKey],
  );

  const chartSeries: ChartModelSeries[] = useMemo(
    () =>
      ranked.map((s) => ({
        key: s.key,
        label: formatCandidateLabel(s),
        colorIndex: colorIndexByKey.get(s.key) ?? 0,
        radar: s.radar,
        score: s.score,
        avgTokens: s.avg_tokens,
        n: s.completed_cases,
      })),
    [ranked, colorIndexByKey],
  );

  const rankedByKey = useMemo(() => new Map(ranked.map((s) => [s.key, s])), [ranked]);

  const barMetrics: GroupedBarMetricDef[] = useMemo(
    () =>
      BENCHMARK_AXES.map((axis) => ({
        key: axis.key,
        label: axis.label,
        getScore: (s) => s.radar[axis.key] ?? null,
        getRawLabel: (s) => {
          const row = rankedByKey.get(s.key);
          if (!row) return "-";
          if (axis.key === "accuracy") return formatPct(row.accuracy);
          if (axis.key === "recall") return formatPct(row.recall);
          if (axis.key === "specificity") return row.fp_rate !== null ? formatPct(1 - row.fp_rate) : "-";
          if (axis.key === "format") return formatPct(row.format_ok_rate);
          if (axis.key === "efficiency") return `${formatTokens(row.avg_tokens)} / ${formatDuration(row.avg_duration_s)}`;
          return "-";
        },
      })),
    [rankedByKey],
  );

  type BenchTableRow = RankedBenchmarkSummary & { label: string; colorIndex: number };
  const tableRows: BenchTableRow[] = useMemo(
    () =>
      ranked.map((s) => ({
        ...s,
        label: formatCandidateLabel(s),
        colorIndex: colorIndexByKey.get(s.key) ?? 0,
      })),
    [ranked, colorIndexByKey],
  );

  const tableColumns: DetailTableColumn<BenchTableRow>[] = useMemo(
    () => [
      {
        id: "score",
        label: "종합 점수",
        direction: "higher",
        getSortValue: (r) => r.score,
        getBestValue: (r) => r.score,
        render: (r) => formatScore(r.score),
      },
      {
        id: "completed",
        label: "통과 / 완료",
        getSortValue: (r) => r.completed_cases,
        render: (r) => `${r.passed_cases} / ${r.completed_cases}${r.error_cases > 0 ? ` (오류 ${r.error_cases})` : ""}`,
      },
      {
        id: "accuracy",
        label: "정확도",
        direction: "higher",
        getSortValue: (r) => r.accuracy,
        getBestValue: (r) => r.accuracy,
        render: (r) => formatPct(r.accuracy),
      },
      {
        id: "recall",
        label: "재현율",
        direction: "higher",
        getSortValue: (r) => r.recall,
        getBestValue: (r) => r.recall,
        render: (r) => formatPct(r.recall),
      },
      {
        id: "fp_rate",
        label: "오탐률 (FP)",
        direction: "lower",
        getSortValue: (r) => r.fp_rate,
        getBestValue: (r) => r.fp_rate,
        render: (r) => formatPct(r.fp_rate),
      },
      {
        id: "format_ok_rate",
        label: "형식 준수율",
        direction: "higher",
        getSortValue: (r) => r.format_ok_rate,
        getBestValue: (r) => r.format_ok_rate,
        render: (r) => formatPct(r.format_ok_rate),
      },
      {
        id: "avg_tokens",
        label: "평균 신규 토큰",
        direction: "lower",
        getSortValue: (r) => r.avg_tokens,
        getBestValue: (r) => r.avg_tokens,
        render: (r) => formatTokens(r.avg_tokens),
      },
      {
        id: "avg_duration_s",
        label: "평균 소요시간",
        direction: "lower",
        getSortValue: (r) => r.avg_duration_s,
        getBestValue: (r) => r.avg_duration_s,
        render: (r) => formatDuration(r.avg_duration_s),
      },
    ],
    [],
  );

  const selectedRunCandidates = useMemo(() => {
    if (!detail) return [];
    return detail.run.candidates
      .filter((c) => selectedKeys.has(c.key))
      .map((c) => ({
        ...c,
        label: formatCandidateLabel(c),
        colorIndex: colorIndexByKey.get(c.key) ?? 0,
      }));
  }, [detail, selectedKeys, colorIndexByKey]);

  if (suitesQuery.isPending) {
    return <Card className="p-6 text-sm text-text-muted">골든셋 스위트와 모델 카탈로그를 불러오는 중…</Card>;
  }

  if (suitesQuery.error) {
    return (
      <Card className="p-6">
        <p role="alert" className="text-sm text-danger-700">
          벤치마크 정보를 불러오지 못했어요: {queryErrorMessage(suitesQuery.error)}
        </p>
      </Card>
    );
  }

  const runHasHiddenCandidates = Boolean(
    detail && detail.run.candidates.length > 0 && ranked.length === 0,
  );

  return (
    <div className="space-y-4">
      <ModelSelector
        title="후보 모델 선택 (실행 · 비교)"
        description={
          catalog?.agy_neon_reason
            ? `실운영 기록이 없는 카탈로그 모델(codex/claude/agy)도 벤치마크 후보로 선택할 수 있어요. (Antigravity 참고: ${catalog.agy_neon_reason})`
            : "실운영 기록이 없는 카탈로그 모델(codex/claude/agy)도 벤치마크 후보로 선택할 수 있어요."
        }
        options={chipOptions}
        selectedKeys={effectiveSelectedKeys}
        colorIndexByKey={colorIndexByKey}
        onToggle={toggleKey}
        onSelectAll={() => setSelectedKeys(new Set(catalogOptions.map((o) => o.key)))}
        onClearAll={() => setSelectedKeys(new Set())}
        groupByTool
        extraAction={
          <Button
            size="sm"
            variant="secondary"
            loading={refreshCatalogMutation.isPending}
            onClick={() => refreshCatalogMutation.mutate()}
          >
            <RefreshCw className="h-3.5 w-3.5" aria-hidden />
            카탈로그 새로고침
          </Button>
        }
      />

      <BenchmarkControlPanel
        suites={suites}
        selectedSuites={selectedSuites}
        onToggleSuite={toggleSuite}
        onSelectAllSuites={() => setSelectedSuites(new Set(suites.map((s) => s.id)))}
        selectedCandidateCount={selectedCatalogOptions.length}
        unavailableCandidateCount={unavailableSelectedCount}
        runs={runs}
        activeRunId={activeRunId}
        activeRun={activeRun}
        onSelectRun={handleSelectRun}
        onStart={() => startMutation.mutate()}
        onStop={() => {
          if (activeRunId !== null) stopMutation.mutate(activeRunId);
        }}
        starting={startMutation.isPending}
        stopping={stopMutation.isPending}
        actionError={actionError}
      />

      {activeRunId === null ? (
        <Card className="p-6 text-center text-sm text-text-muted">
          아직 실행된 벤치마크가 없어요. 스위트와 후보 모델을 고르고 <strong>선택 모델 벤치마크 실행</strong>을 눌러 보세요.
        </Card>
      ) : runDetailQuery.isPending ? (
        <Card className="p-6 text-sm text-text-muted">벤치마크 실행 #{activeRunId} 결과를 불러오는 중…</Card>
      ) : runDetailQuery.error ? (
        <Card className="p-6">
          <p role="alert" className="text-sm text-danger-700">
            실행 #{activeRunId} 상세를 불러오지 못했어요: {queryErrorMessage(runDetailQuery.error)}
          </p>
        </Card>
      ) : runHasHiddenCandidates ? (
        <Card className="flex flex-wrap items-center justify-between gap-3 p-4">
          <p className="text-sm text-text-muted">
            현재 선택한 후보 중 실행 #{activeRunId}에 포함된 모델이 없어요.
          </p>
          <Button
            size="sm"
            variant="secondary"
            onClick={() => {
              if (!detail) return;
              setSelectedKeys(new Set(detail.run.candidates.map((c) => c.key)));
            }}
          >
            이 실행의 후보 모두 선택
          </Button>
        </Card>
      ) : detail ? (
        <>
          <ScorecardCards items={cardItems} />

          <ModelEvalCharts
            axes={BENCHMARK_AXES}
            series={chartSeries}
            barMetrics={barMetrics}
            formula={BENCHMARK_FORMULA}
            bubbleSizing={false}
            qualityAxisLabel="종합 점수"
          />

          <DetailMetricsTable
            title="후보 모델별 벤치마크 상세 지표"
            subtitle="열 헤더를 눌러 정렬할 수 있어요. 정확도·재현율·오탐률·효율을 비교해 보세요."
            rows={tableRows}
            columns={tableColumns}
            defaultSortId="score"
          />

          <CaseComparisonTable
            cases={detail.cases}
            candidates={selectedRunCandidates}
          />
        </>
      ) : null}
    </div>
  );
}
