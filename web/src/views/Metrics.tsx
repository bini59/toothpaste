import { useCallback, useEffect, useMemo, useState, type FormEvent, type ReactNode } from "react";
import { getJson, postJson } from "../api";
import { CommandSelect, type CommandSelectOption } from "../components/CommandSelect";
import { Badge, Button, Card, HelpTip, Input, SegmentedControl, cn, type SegmentedOption } from "../ui";
import { ChatCompactions } from "./ChatCompactions";
import { CiCd } from "./metrics/CiCd";
import { MetricChart } from "./metrics/MetricChart";
import { MetricsDialog, MetricsStatus, MetricsTable } from "./metrics/MetricsTable";
import { Method } from "./metrics/Method";
import { SystemWaitSummary } from "./metrics/SystemWaitSummary";
import { bucketLabel, cacheRead, chartsFor, comparisonRowsFor, counts, day, dayRanges, defaultPeriodRange, display,
  integer, markerDate, markerLabel, overviewCards, overviewChartsFor, overviewSeriesFor, partialSplit, periodDelta,
  periodSummaryText, production, reportBuckets, sample, selectSpreadStat, seriesFor, sliceBuckets, spreadLine,
  spreadSummary, stats, tokenSplit, views, type Chart, type DayRange, type Marker, type OverviewScope, type Period,
  type PeriodDelta, type Report, type Series, type View,
} from "./metrics/weeklyData";

const sections = [
  { key: "overview", label: "개요" },
  { key: "weekly", label: "추이" },
  { key: "comparison", label: "시점 비교" },
  { key: "ci-cd", label: "CI / CD" },
  { key: "chat-compactions", label: "채팅 압축" },
] as const;
type Section = (typeof sections)[number]["key"];
type Comparison = NonNullable<Report["comparison"]>;
type MetricsDialogKind = "mark" | "method" | null;

const viewOptions: readonly SegmentedOption<View>[] = views.map(({ key, label }) => ({ value: key, label }));
const dayRangeOptions: readonly SegmentedOption<DayRange>[] = dayRanges.map((range) => ({ value: range, label: `${range}일` }));
const scopeOptions: readonly SegmentedOption<OverviewScope>[] = [
  { value: "ticket", label: "티켓당" },
  { value: "run", label: "실행 1회당" },
];
const statOptions: readonly SegmentedOption<number>[] = stats.map(([, statLabel], i) => ({ value: i, label: statLabel }));
const mobileCardOptions: readonly SegmentedOption<string>[] = [
  { value: "all", label: "전체" },
  ...overviewCards.map((card) => ({ value: card.id, label: card.shortLabel })),
  { value: "system-wait", label: "시스템 대기" },
];

const overviewCardHelp: Record<string, string> = {
  intervention_free: "첫 프로덕션 확인 전 BLOCKED·답장·override·수동 수정 요청이 없던 티켓 비율입니다.",
  tokens_per_ticket: "작업·수정·충돌 해결·리뷰 세션의 신규 토큰(입력+캐시 쓰기+출력) 합계 평균입니다. 캐시 읽기는 별도 집계합니다.",
  work_minutes: "대기 시간을 뺀 작업·수정·충돌 해결 에이전트 실행 시간입니다(티켓당 합계 / 실행 1회).",
  review_minutes: "PR별 AI 리뷰 실행 시간입니다. 여러 PR을 본 리뷰는 시작~종료 구간으로 배분합니다.",
};

export function Metrics({ sub }: { sub: string }) {
  const section = sections.find((item) => item.key === sub)?.key ?? "overview";
  const [reload, setReload] = useState(0);
  const [dialog, setDialog] = useState<MetricsDialogKind>(null);
  const showPipelineActions = section !== "chat-compactions";

  useEffect(() => {
    if (!showPipelineActions) setDialog(null);
  }, [showPipelineActions]);

  return (
    <div className="flex min-h-0 min-w-0 flex-1 flex-col gap-3">
      <div className="flex shrink-0 flex-wrap items-center justify-between gap-2">
        <h1 className="text-xl font-bold text-text-main sm:text-2xl">지표</h1>
        {showPipelineActions && (
          <div className="flex flex-wrap items-center gap-1.5">
            <Button size="sm" variant="secondary" onClick={() => setDialog("method")}>계산 방법</Button>
            <Button size="sm" variant="secondary" onClick={() => setReload((value) => value + 1)}>새로고침</Button>
            <Button size="sm" onClick={() => setDialog("mark")}>시점 기록</Button>
          </div>
        )}
      </div>
      <nav aria-label="지표 탭" className="grid shrink-0 grid-cols-5 border-b border-border sm:flex sm:gap-2">
        {sections.map(({ key, label }) => (
          <a key={key} href={key === "overview" ? "#metrics" : `#metrics/${key}`}
            aria-current={key === section ? "page" : undefined}
            className={cn("whitespace-nowrap border-b-2 px-1 py-2.5 text-center text-sm font-semibold sm:px-4",
              key === section ? "border-primary text-primary" : "border-transparent text-text-muted hover:text-text-main")}>
            {label}
          </a>
        ))}
      </nav>
      <div className="flex min-h-0 min-w-0 flex-1 flex-col gap-3 overflow-y-auto">
        {section === "chat-compactions" ? (
          <ChatCompactions />
        ) : (
          <PipelineMetrics
            section={section}
            reload={reload}
            onRefresh={() => setReload((value) => value + 1)}
            dialog={showPipelineActions ? dialog : null}
            onDialogChange={setDialog}
          />
        )}
      </div>
    </div>
  );
}

function PipelineMetrics({
  section,
  reload,
  onRefresh,
  dialog,
  onDialogChange,
}: {
  section: Exclude<Section, "chat-compactions">;
  reload: number;
  onRefresh: () => void;
  dialog: MetricsDialogKind;
  onDialogChange: (next: MetricsDialogKind) => void;
}) {
  const [report, setReport] = useState<Report | null>(null);
  const [reportError, setReportError] = useState("");
  const [mobileCard, setMobileCard] = useState("all");
  const [overviewScopes, setOverviewScopes] = useState<Record<string, OverviewScope>>({});
  // The statistic shown in each active-time overview chart (index into `stats`, 0 = 평균).
  const [overviewStats, setOverviewStats] = useState<Record<string, number>>({});
  const [weeklyStat, setWeeklyStat] = useState(0);
  const [chartIndex, setChartIndex] = useState(0);
  const [view, setView] = useState<View>("all");
  const [selectedRange, setSelectedRange] = useState<DayRange | null>(null);
  const buckets = useMemo(() => (report ? reportBuckets(report) : []), [report]);
  const periodRange: DayRange = selectedRange ?? (report ? defaultPeriodRange(buckets) : 30);
  const visibleBuckets = useMemo(() => sliceBuckets(buckets, periodRange), [buckets, periodRange]);
  const charts = useMemo(() => chartsFor(view), [view]);
  const chart = charts[Math.min(chartIndex, charts.length - 1)];
  const chartOptions = useMemo<CommandSelectOption<number>[]>(() => charts.map((item, i) => ({
    value: i,
    label: item.title,
    keywords: item.series.flatMap((s) => [s.label, s.short ?? "", s.metric ?? s.key].filter(Boolean)),
  })), [charts]);
  const activeWeeklyChart = useMemo(
    () => (chart && chart.spread && chart.series.length > 1 ? selectSpreadStat(chart, weeklyStat) : chart),
    [chart, weeklyStat],
  );
  const overviewCharts = useMemo(() => overviewChartsFor(view), [view]);
  const [selected, setSelected] = useState<number | null>(null);
  const [days, setDays] = useState("14");
  const [appliedDays, setAppliedDays] = useState(14);
  const [result, setResult] = useState<{ request: string; comparison?: Comparison; error?: string }>();
  const [label, setLabel] = useState("");
  const [busy, setBusy] = useState(false);
  const [markError, setMarkError] = useState("");
  const query = selected === null ? "" : `?marker=${selected}&days=${appliedDays}`;
  const request = `${query}#${reload}`;
  const activeResult = result?.request === request ? result : undefined;
  const selectedMarker = report?.markers.find((m) => m.id === selected);

  useEffect(() => {
    void reload;
    setReportError("");
    let current = true;
    getJson<Report>("/api/metrics?granularity=day").then((data) => {
      if (!current) return;
      setReport(data);
      setReportError("");
    }).catch((err: Error) => { if (current) setReportError(err.message); });
    return () => { current = false; };
  }, [reload]);

  useEffect(() => {
    if (section !== "comparison" || !query || activeResult) return;
    let current = true;
    getJson<Report>(`/api/metrics${query}`).then((data) => {
      if (current) setResult(data.comparison ? { request, comparison: data.comparison } : { request, error: "비교 결과가 없어요." });
    }).catch((err: Error) => { if (current) setResult({ request, error: err.message }); });
    return () => { current = false; };
  }, [section, query, request, activeResult]);

  function changeView(next: View) {
    // Keep the same metric (and active-time statistic) open in the weekly select when the comparison splits or joins charts.
    const firstSeries = activeWeeklyChart?.series[0];
    if (!firstSeries) {
      setView(next);
      return;
    }
    const metric = firstSeries.metric ?? firstSeries.key;
    const nextCharts = chartsFor(next);
    const nextIndex = Math.max(0, nextCharts.findIndex((c) => c.series.some((s) => (s.metric ?? s.key) === metric)));
    const nextChart = nextCharts[nextIndex];
    if (nextChart && nextChart.spread && nextChart.series.length > 1) {
      const statMatch = nextChart.series.findIndex((s) => (s.metric ?? s.key) === metric);
      if (statMatch >= 0) setWeeklyStat(statMatch);
    }
    setChartIndex(nextIndex);
    setView(next);
  }

  useEffect(() => {
    if (dialog === "mark") setMarkError("");
  }, [dialog]);

  function refresh() {
    setReportError("");
    onRefresh();
  }

  function closeDialog() {
    setMarkError("");
    onDialogChange(null);
  }

  const chooseMarker = useCallback((id: number | null) => {
    setSelected(id);
    const nextDays = Number(days);
    if (Number.isInteger(nextDays) && nextDays >= 1 && nextDays <= 90) setAppliedDays(nextDays);
  }, [days]);

  async function mark(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const from = location.hash;
    setBusy(true);
    setMarkError("");
    try {
      const marker = await postJson<Marker>("/api/metrics/mark", { label });
      setReport((prev) => (prev ? { ...prev, markers: [marker, ...prev.markers] } : prev));
      setSelected(marker.id);
      setLabel("");
      closeDialog();
      if (location.hash === from) location.hash = "#metrics/comparison";
      refresh();
    } catch (err) {
      setMarkError(err instanceof Error ? err.message : "시점을 기록하지 못했어요");
    } finally {
      setBusy(false);
    }
  }

  const openWeeklyChart = useCallback((title: string) => {
    const idx = charts.findIndex((c) => c.title === title || c.title.startsWith(`${title} · `));
    if (idx >= 0) setChartIndex(idx);
    location.hash = "#metrics/weekly";
  }, [charts]);

  const comparisonAction = (
    <Button size="sm" variant="secondary" className="shrink-0 whitespace-nowrap" disabled={selected === null}
      onClick={() => { location.hash = "#metrics/comparison"; }}>비교 열기</Button>
  );
  const markerDetails = selectedMarker && (
    <p aria-live="polite" className="basis-full text-xs text-text-muted [overflow-wrap:anywhere]">
      {markerLabel(selectedMarker)}
    </p>
  );

  return (
    <>
      <div className="flex shrink-0 flex-wrap items-center gap-x-3 gap-y-2">
        <SegmentedControl aria-label="에이전트 도구" value={view} onChange={changeView} options={viewOptions} />
        {section !== "comparison" && (
          <>
            <span aria-hidden="true" className="hidden h-5 w-px shrink-0 bg-border sm:block" />
            <SegmentedControl aria-label="조회 기간" value={periodRange} onChange={setSelectedRange} options={dayRangeOptions} />
          </>
        )}
      </div>
      <div className="flex shrink-0 flex-wrap items-center justify-between gap-2">
        <p className="text-xs font-medium text-text-muted sm:text-sm">
          {section === "comparison"
            ? "시점 전후 비교 · UTC"
            : periodSummaryText(periodRange, report?.period)}
        </p>
        {section === "overview" && report && (
          <div className="flex w-full min-w-0 items-center gap-2 sm:w-auto sm:max-w-md sm:flex-1 sm:justify-end">
            <MarkerSelect markers={report.markers} selected={selected} onChange={chooseMarker} />
            {comparisonAction}
          </div>
        )}
        {section === "overview" && markerDetails}
      </div>
      {reportError && <MetricsStatus error text={`지표를 불러오지 못했어요. ${reportError}`} />}
      {!report && !reportError && <MetricsStatus text="지표를 불러오는 중…" />}
      {report && section === "overview" && (
        <>
          {(!report.initialized || report.pending > 0) && <p className="shrink-0 text-xs text-text-muted">
            {report.initialized ? `실행 중 또는 집계 대기 ${integer.format(report.pending)}개` : "첫 tick에서 이전 실행의 사용량 집계를 시작해요."}
          </p>}
          <SegmentedControl
            aria-label="개요 핵심 지표"
            size="xs"
            className="shrink-0 md:hidden"
            value={mobileCard}
            onChange={setMobileCard}
            options={mobileCardOptions}
          />
          <div className="grid min-w-0 gap-3 md:grid-cols-2">
            {overviewCards.map((card) => {
              const scope = overviewScopes[card.id] ?? "ticket";
              const activeSeries = overviewSeriesFor(card, scope);
              const list = seriesFor(activeSeries, view);
              const firstSeries = list[0];
              const singleDelta = list.length === 1 && firstSeries ? periodDelta(buckets, firstSeries) : null;
              const choices = overviewCharts[production.indexOf(activeSeries)] ?? [];
              const stat = Math.min(overviewStats[card.id] ?? 0, Math.max(0, choices.length - 1));
              const activeChart = choices[stat];
              const hiddenOnMobile = mobileCard !== "all" && mobileCard !== card.id;
              return (
                <Card key={card.id} className={cn("min-w-0 flex-col gap-3 p-3 sm:p-4", hiddenOnMobile ? "hidden md:flex" : "flex")}>
                  <div className="shrink-0">
                    <div className="flex flex-wrap items-start justify-between gap-2">
                      <div className="flex min-w-0 flex-wrap items-center gap-1.5">
                        <h2 className="text-sm font-bold text-text-main">
                          {card.label}
                          {activeSeries.spread && <span className="font-normal text-text-muted"> · 평균</span>}
                        </h2>
                        {overviewCardHelp[card.id] && (
                          <HelpTip label={`${card.label} 정의`} content={overviewCardHelp[card.id] ?? ""} />
                        )}
                        {singleDelta && <DeltaBadge delta={singleDelta} />}
                      </div>
                      {card.runSeries && (
                        <SegmentedControl
                          aria-label={`${card.label} 단위`}
                          size="xs"
                          className="shrink-0"
                          value={scope}
                          onChange={(next) => setOverviewScopes((prev) => ({ ...prev, [card.id]: next }))}
                          options={scopeOptions}
                        />
                      )}
                    </div>
                    <div className="mt-1 flex flex-wrap gap-x-6 gap-y-2">
                      {list.map((s) => (
                        <OverviewValue key={s.key} period={report.period} series={s} named={view === "compare"}
                          delta={list.length > 1 ? periodDelta(buckets, s) : null} />
                      ))}
                    </div>
                  </div>
                  <div className="flex min-w-0 flex-1 flex-col gap-2 border-t border-border pt-3">
                    {choices.length > 1 && (
                      <StatSegment value={stat} label={`${activeSeries.label} 통계`}
                        onChange={(next) => setOverviewStats((prev) => ({ ...prev, [card.id]: next }))} />
                    )}
                    {activeChart && (
                      <PeriodChart key={`${view}:${activeChart.title}`} chart={activeChart} buckets={visibleBuckets}
                        markers={report.markers} selected={selected} onMarkerSelect={chooseMarker}
                        syncKey="metrics-overview" embedded />
                    )}
                  </div>
                </Card>
              );
            })}
          </div>
          <SystemWaitSummary
            period={report.period}
            buckets={buckets}
            visibleBuckets={visibleBuckets}
            markers={report.markers}
            selectedMarker={selected}
            onMarkerSelect={chooseMarker}
            view={view}
            onOpenWeekly={openWeeklyChart}
            className={mobileCard !== "all" && mobileCard !== "system-wait" ? "hidden md:flex" : "flex"}
          />
        </>
      )}
      {report && section === "weekly" && (
        <>
          <div className="flex shrink-0 flex-wrap items-center gap-2">
            <CommandSelect
              aria-label="추이 지표"
              size="sm"
              className="w-full sm:max-w-64"
              value={chart ? charts.indexOf(chart) : 0}
              onChange={setChartIndex}
              options={chartOptions}
              placeholder="추이 지표 선택"
              searchPlaceholder="지표명 검색…"
              emptyText="일치하는 지표가 없어요"
            />
            <div className="flex min-w-0 flex-1 gap-2">
              <MarkerSelect markers={report.markers} selected={selected} onChange={chooseMarker} />
              {comparisonAction}
            </div>
            {markerDetails}
          </div>
          {chart?.series.some((s) => (s.metric ?? s.key) === "missing_ws_set") && (
            <p className="shrink-0 text-xs text-text-muted">과거 실행은 종료·시간 초과 이벤트가 남은 누락만 확인할 수 있어요.</p>
          )}
          <div className="flex min-h-[260px] min-w-0 flex-1 flex-col">
            {activeWeeklyChart && (
              <PeriodChart key={`${view}:${activeWeeklyChart.title}`} chart={activeWeeklyChart} buckets={visibleBuckets}
                markers={report.markers}
                headerAction={chart && chart.spread && chart.series.length > 1
                  ? <StatSegment value={weeklyStat} onChange={setWeeklyStat} label={`${chart.title} 통계`} />
                  : undefined}
                selected={selected} onMarkerSelect={chooseMarker} />
            )}
          </div>
        </>
      )}
      {report && section === "ci-cd" && <CiCd report={report} buckets={visibleBuckets} view={view} />}
      {report && section === "comparison" && (
        <>
          <form className="flex shrink-0 flex-wrap items-end gap-x-2 gap-y-1" onSubmit={(event) => {
            event.preventDefault();
            setAppliedDays(Number(days));
          }}>
            <div className="min-w-0 basis-full sm:flex-1">
              <label htmlFor="metrics-marker" className="block text-xs font-medium text-text-main">시점</label>
              <MarkerSelect markers={report.markers} selected={selected} onChange={chooseMarker} id="metrics-marker" />
            </div>
            <label className="w-24 text-xs font-medium text-text-main">
              전후 각 일수
              <Input className="mt-1 w-full" type="number" required min={1} max={90} value={days} onChange={(e) => setDays(e.target.value)} />
            </label>
            <Button type="submit" variant="secondary" disabled={selected === null}>기간 적용</Button>
          </form>
          {selected === null ? <MetricsStatus text={report.markers.length ? "비교할 시점을 선택하세요."
            : "시점 기록 버튼 또는 tp mark로 비교할 시점을 추가하세요."} />
            : activeResult?.comparison ? <PeriodComparison key={`${request}:${view}`} comparison={activeResult.comparison} view={view} />
            : <MetricsStatus error={!!activeResult?.error}
                text={activeResult?.error ? `비교를 불러오지 못했어요. ${activeResult.error}` : "비교를 불러오는 중…"} />}
        </>
      )}
      {dialog === "method" && <MetricsDialog title="지표 계산 방법" onClose={closeDialog}><Method /></MetricsDialog>}
      {dialog === "mark" && (
        <MetricsDialog title="시점 기록" onClose={closeDialog}>
          <form onSubmit={mark} className="space-y-3">
            <label className="block text-sm font-medium">
              시점 이름
              <Input className="mt-1 w-full" autoFocus required maxLength={120} value={label}
                onChange={(e) => setLabel(e.target.value)} placeholder="예: brief에 screenshot 사용법 추가" />
            </label>
            {markError && <p role="alert" className="text-sm text-danger-700">{markError}</p>}
            <Button type="submit" loading={busy} disabled={!label.trim()}>기록</Button>
          </form>
        </MetricsDialog>
      )}
    </>
  );
}

function MarkerSelect({ markers, selected, onChange, id }: {
  markers: Marker[]; selected: number | null; onChange: (value: number | null) => void; id?: string;
}) {
  const options = useMemo<CommandSelectOption<number>[]>(() => markers.map((m) => ({
    value: m.id,
    label: m.label,
    triggerLabel: `${m.label} · ${day(m.at)}`,
    badge: m.kind === "version" ? "버전" : "수동",
    badgeStatus: m.kind === "version" ? "info" : "draft",
    hint: `${markerDate.format(new Date(m.at))} UTC`,
    keywords: [m.at.slice(0, 10), m.at.slice(0, 10).replace(/-/g, "."), m.at.slice(5, 10), day(m.at), m.kind, markerLabel(m)],
  })), [markers]);

  return (
    <CommandSelect
      id={id}
      aria-label={id ? undefined : "버전 또는 수동 시점"}
      size={id ? "md" : "sm"}
      className={cn("w-full min-w-0", id && "mt-1")}
      value={selected}
      onChange={onChange}
      options={options}
      clearable
      clearLabel="시점 선택 해제"
      placeholder={markers.length ? "비교할 시점 선택" : "기록된 시점 없음"}
      searchPlaceholder="날짜·버전·시점 검색…"
      emptyText="일치하는 시점이 없어요"
      disabled={!markers.length}
    />
  );
}

function DeltaBadge({ delta }: { delta: PeriodDelta }) {
  return (
    <Badge status={delta.tone} className="shrink-0 tabular-nums" title={delta.title} aria-label={delta.ariaLabel}>
      {delta.text}
    </Badge>
  );
}

function StatSegment({ value, onChange, label }: { value: number; onChange: (next: number) => void; label: string }) {
  return <SegmentedControl aria-label={label} size="xs" className="shrink-0" value={value} onChange={onChange} options={statOptions} />;
}

function PeriodChart({ chart, buckets, markers, headerAction, selected, onMarkerSelect, syncKey, embedded = false }: {
  chart: Chart; buckets: Period[]; markers: Marker[]; headerAction?: ReactNode; selected: number | null;
  onMarkerSelect: (id: number) => void; syncKey?: string; embedded?: boolean;
}) {
  const firstBucket = buckets[0];
  const lastBucket = buckets[buckets.length - 1];
  const firstSeries = chart.series[0];
  const start = firstBucket ? Date.parse(firstBucket.start) : 0;
  const end = lastBucket ? Date.parse(lastBucket.end) : 0;
  const unit = firstSeries?.unit ?? "count";
  const points = useMemo(() => buckets.map((bucket) => ({
    at: (Date.parse(bucket.start) + Date.parse(bucket.observed_until ?? bucket.end)) / 2,
    tick: day(bucket.start),
    label: bucketLabel(bucket),
    values: chart.series.map((s) => bucket.values[s.key]?.value ?? null),
    notes: chart.series.map((s, i) => {
      if (!chart.stacked) return sample(bucket, s);
      // Each part's share of the stacked total in that bucket; the sample, the same tickets for both parts, goes below once.
      const values = chart.series.map((part) => bucket.values[part.key]?.value ?? 0);
      const total = values.reduce((sum, v) => sum + v, 0);
      return total ? display((values[i] ?? 0) / total, "percent") : "";
    }),
    footnote: chart.stacked && firstSeries ? sample(bucket, firstSeries)
      : chart.spread && chart.series.length === 1 && firstSeries ? spreadSummary(bucket, chart.spread, firstSeries.tool, unit)
        : undefined,
  })), [buckets, chart, firstSeries, unit]);
  const markerLines = useMemo(() => markers.map((m) => ({
    id: m.id, at: Date.parse(m.at), label: m.label, date: day(m.at), details: markerLabel(m),
  })).filter((m) => m.at >= start && m.at < end), [markers, start, end]);
  const series = useMemo(() => chart.series.map((s) => ({
    label: s.label, format: (value: number | null) => display(value, s.unit) + (s.unit === "tokens" && value !== null ? " 토큰" : ""),
  })), [chart]);
  const axis = useMemo(() => (value: number) => display(value, unit, true), [unit]);
  if (!buckets.length) return null;
  return <MetricChart title={chart.title} headerAction={headerAction} start={start} end={end} points={points} series={series}
    axis={axis} percent={unit === "percent"} integerTicks={unit === "count"} stacked={chart.stacked} markers={markerLines}
    selectedMarker={selected} onMarkerSelect={onMarkerSelect} periodLabel="일별 값"
    syncKey={syncKey} embedded={embedded} />;
}

function OverviewValue({ period, series, named, delta }: { period: Period; series: Series; named: boolean; delta?: PeriodDelta | null }) {
  const scope = counts(period, series);
  return (
    <div className="mt-1 min-w-0">
      {named && (
        <div className="flex items-center gap-1.5">
          <p className="text-xs font-semibold text-text-main">{series.label}</p>
          {delta && <DeltaBadge delta={delta} />}
        </div>
      )}
      <p className="text-2xl font-bold tabular-nums text-text-main">{display(period.values[series.key]?.value ?? null, series.unit)}
        {series.unit === "tokens" && <span className="ml-1 text-xs font-medium text-text-muted">토큰</span>}
      </p>
      {series.spread && <p className="mt-1 text-xs tabular-nums text-text-main">{spreadLine(period, series)}</p>}
      {series.unit === "tokens" && <p className="mt-1 text-xs text-text-muted">
        {cacheRead.label.replace("프로덕션 티켓당 ", "")} {display(
          period.values[series.tool ? `${cacheRead.key}_${series.tool}` : cacheRead.key]?.value ?? null, cacheRead.unit)} (따로 집계)
      </p>}
      <p className="mt-1 text-xs text-text-muted">{sample(period, series)}
        {series.unit === "tokens" && scope.linked_runs > 0 && ` · 사용량 기록 ${scope.token_runs}/${scope.linked_runs}개`}
      </p>
      {(series.metric ?? series.key) === "tokens_per_ticket" && tokenSplit(period, series.tool) &&
        <p className="mt-1 text-xs text-text-muted">{tokenSplit(period, series.tool)}</p>}
    </div>
  );
}

function PeriodComparison({ comparison: { before, after, complete }, view }: { comparison: Comparison; view: View }) {
  const comparisonRows = useMemo(() => comparisonRowsFor(view), [view]);
  const [detail, setDetail] = useState<(typeof comparisonRows)[number] | null>(null);
  const periods = [{ label: "이전", period: before }, { label: "이후", period: after }];
  return (
    <>
      <div className="grid shrink-0 grid-cols-2 gap-2 text-xs text-text-muted">
        {periods.map(({ label, period }) => (
          <Card key={label} className="min-w-0 px-2 py-1.5 sm:px-3">
            <div className="flex flex-wrap items-center gap-1.5">
              <p className="font-semibold text-text-main">{label}</p>
              {label === "이후" && !complete && (
                <Badge status="info" title="관측한 만큼 양쪽을 비교해요">관측 중</Badge>
              )}
            </div>
            <p>{markerDate.format(new Date(period.start))} ~ {markerDate.format(new Date(period.end))}</p>
          </Card>
        ))}
      </div>
      <MetricsTable label="시점 비교 지표" rows={comparisonRows} rowKey={({ key }) => key} rowHeight={view === "compare" ? 60 : undefined} columns={[
        { label: "지표", className: "w-2/5 px-2 sm:px-3" },
        { label: "이전", className: "px-1 sm:px-2" },
        { label: "이후", className: "px-1 sm:px-2" },
        { label: "상세", className: "w-16 px-1 sm:w-20 sm:px-2" },
      ]} renderRow={(row) => (
        <>
          <th scope="row" className="px-2 font-medium sm:px-3">
            {row.series.length === 1 && !row.scope && !row.detail ? <span className="line-clamp-2" title={row.label}>{row.short}</span>
              : <span className="flex min-w-0 items-center gap-1" title={row.label}>
                <span className="min-w-0 flex-1">
                  <span className="line-clamp-2 text-xs leading-4 sm:text-sm sm:leading-5">{row.short}</span>
                  {row.detail && <span className="block truncate text-xs leading-4 font-semibold">{row.detail}</span>}
                </span>
                {row.scope && <span className="shrink-0 text-xs leading-4 font-normal text-text-muted">{row.scope}</span>}
                {row.series.length > 1 && <span className="shrink-0 text-xs leading-4 font-normal text-text-muted">
                  {row.series.map((series) => <span key={series.key} className="block">{series.label}</span>)}
                </span>}
              </span>}
          </th>
          {periods.map(({ label, period }) => <td key={label} className="px-1 sm:px-2">
            {row.series.length === 1 && row.series[0] ? <PeriodValue period={period} series={row.series[0]} />
              : row.series.map((series) => <ToolValue key={series.key} period={period} series={series} />)}
          </td>)}
          <td className="px-1 sm:px-2">
            <Button size="sm" variant="secondary" aria-label={`${row.label} 자세히`} onClick={() => setDetail(row)}>상세</Button>
          </td>
        </>
      )} />
      {detail && <MetricsDialog title={detail.label} onClose={() => setDetail(null)}>
        {detail.series.map((series) => <section key={series.key} className="mb-3 last:mb-0">
          {detail.series.length > 1 && <h3 className="mb-1 text-sm font-bold">{series.label}</h3>}
          <dl className="grid grid-cols-2 gap-3 text-sm">
            {periods.map(({ label, period }) => <div key={label} className="min-w-0">
              <dt className="mb-1 font-semibold">{label}{label === "이후" && !complete && " · 관측 중"}</dt>
              <dd><PeriodValue period={period} series={series} expanded /></dd>
            </div>)}
          </dl>
        </section>)}
      </MetricsDialog>}
    </>
  );
}

/** One tool's value in a comparison table cell, on the line of its tool name in the row header (the values keep
 * the whole cell width, so both tools stay readable side by side on a phone). */
function ToolValue({ period, series }: { period: Period; series: Series }) {
  const { value, n } = period.values[series.key] ?? { value: null, n: 0 };
  const low = series.unit !== "count" && n < 10;
  return (
    <p className={cn("flex items-center gap-1 text-xs leading-4 whitespace-nowrap tabular-nums", low ? "text-text-muted" : "font-semibold text-text-main")}
      title={`${series.label} ${sample(period, series)}`}>
      <span className="sr-only">{series.label} </span>{display(value, series.unit, series.unit === "tokens")}
      {low && <LowSampleBadge n={n} />}
      {partialSplit(period, series) && <PartialBadge />}
    </p>
  );
}

function LowSampleBadge({ n }: { n: number }) {
  return (
    <Badge
      status="draft"
      className="shrink-0 px-1 py-0 text-[10px] leading-4 font-medium tabular-nums"
      title={`표본 부족 (n=${n}, 10개 미만)`}
    >
      n&lt;10
    </Badge>
  );
}

function PartialBadge() {
  return (
    <Badge
      status="warning"
      className="shrink-0 px-1 py-0 text-[10px] leading-4 font-medium"
      title="부분 집계: 단계별 사용량이 없는 티켓은 빠짐"
    >
      부분
    </Badge>
  );
}

function PeriodValue({ period, series, expanded }: { period: Period; series: Series; expanded?: boolean }) {
  const { value, n } = period.values[series.key] ?? { value: null, n: 0 };
  const count = sample(period, series);
  // Sums (work_tokens, review_tokens) are not estimates, so a small sample does not dim them.
  const low = series.unit !== "count" && !(series.metric ?? series.key).endsWith("_tokens") && n < 10;
  const text = <>{display(value, series.unit)}{series.unit === "tokens" && value !== null && " 토큰"}</>;
  const tone = low ? "text-text-muted" : "font-semibold text-text-main";
  return (
    <>
      {expanded ? (
        <div className="flex flex-wrap items-center gap-1">
          <p className={cn("tabular-nums [overflow-wrap:anywhere]", tone)}>{text}</p>
          {low && <LowSampleBadge n={n} />}
          {partialSplit(period, series) && <PartialBadge />}
        </div>
      ) : (
        <div className={cn("flex min-w-0 flex-wrap items-center gap-1 tabular-nums", tone)}
          title={series.unit === "tokens" && value !== null ? `${display(value, series.unit)} 토큰` : undefined}>
          {series.unit === "tokens" && value !== null
            ? <><span className="min-w-0 truncate sm:hidden">{display(value, series.unit, true)}</span>
              <span className="hidden min-w-0 truncate sm:inline">{text}</span></>
            : <span className="min-w-0 truncate">{text}</span>}
          {low && <LowSampleBadge n={n} />}
          {partialSplit(period, series) && <PartialBadge />}
        </div>
      )}
      {count && <p className={cn("text-xs text-text-muted", !expanded && "hidden truncate sm:block")}>{count}</p>}
      {expanded && series.unit === "tokens" && counts(period, series).linked_runs > 0 &&
        <p className="text-xs text-text-muted">사용량 기록 {counts(period, series).token_runs}/{counts(period, series).linked_runs}개</p>}
      {expanded && (series.metric ?? series.key) === "tokens_per_ticket" && tokenSplit(period, series.tool) &&
        <p className="text-xs text-text-muted">{tokenSplit(period, series.tool)}</p>}
    </>
  );
}
