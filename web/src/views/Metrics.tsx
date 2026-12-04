import { useCallback, useEffect, useMemo, useRef, useState, type FormEvent, type ReactNode } from "react";
import { getJson, postJson } from "../api";
import { Select } from "../components/Select";
import { Badge, Button, Card, Input, cn } from "../ui";
import { ChatCompactions } from "./ChatCompactions";
import { CiCd } from "./metrics/CiCd";
import { MetricChart } from "./metrics/MetricChart";
import { MetricsDialog, MetricsStatus, MetricsTable } from "./metrics/MetricsTable";
import { Method } from "./metrics/Method";
import { SystemWaitSummary } from "./metrics/SystemWaitSummary";
import { bucketLabel, cacheRead, chartsFor, comparisonRowsFor, counts, day, defaultPeriodRange, display, granularities,
  integer, markerDate, markerLabel, overviewCards, overviewChartsFor, overviewSeriesFor, partialSplit, periodDelta,
  periodSummaryText, production, rangesFor, reportBuckets, sample, selectSpreadStat, seriesFor, sliceBuckets, spreadLine,
  spreadSummary, stats, tokenSplit, views, type Chart, type Granularity, type Marker, type OverviewScope, type Period,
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

export function Metrics({ sub }: { sub: string }) {
  const section = sections.find((item) => item.key === sub)?.key ?? "overview";
  return (
    <div className="flex min-h-0 min-w-0 flex-1 flex-col gap-3">
      <h1 className="shrink-0 text-xl font-bold text-text-main sm:text-2xl">지표</h1>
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
        {section === "chat-compactions" ? <ChatCompactions /> : <PipelineMetrics section={section} />}
      </div>
    </div>
  );
}

function PipelineMetrics({ section }: { section: Exclude<Section, "chat-compactions"> }) {
  const [granularity, setGranularity] = useState<Granularity>("week");
  const [reports, setReports] = useState<Partial<Record<Granularity, Report>>>({});
  const fetchedReloadRef = useRef<Partial<Record<Granularity, number>>>({});
  const report = reports[granularity] ?? null;
  const [reportError, setReportError] = useState("");
  const [reload, setReload] = useState(0);
  const [mobileCard, setMobileCard] = useState("all");
  const [overviewScopes, setOverviewScopes] = useState<Record<string, OverviewScope>>({});
  // The statistic shown in each active-time overview chart (index into `stats`, 0 = 평균).
  const [overviewStats, setOverviewStats] = useState<Record<string, number>>({});
  const [weeklyStat, setWeeklyStat] = useState(0);
  const [chartIndex, setChartIndex] = useState(0);
  const [view, setView] = useState<View>("all");
  const [selectedRanges, setSelectedRanges] = useState<Partial<Record<Granularity, number>>>({});
  const buckets = useMemo(() => (report ? reportBuckets(report) : []), [report]);
  const periodRange = selectedRanges[granularity] ?? (report ? defaultPeriodRange(buckets, granularity) : (granularity === "day" ? 30 : 12));
  const visibleBuckets = useMemo(() => sliceBuckets(buckets, periodRange), [buckets, periodRange]);
  const charts = useMemo(() => chartsFor(view), [view]);
  const chart = charts[Math.min(chartIndex, charts.length - 1)];
  const activeWeeklyChart = useMemo(
    () => (chart.spread && chart.series.length > 1 ? selectSpreadStat(chart, weeklyStat) : chart),
    [chart, weeklyStat],
  );
  const overviewCharts = useMemo(() => overviewChartsFor(view), [view]);
  const [selected, setSelected] = useState<number | null>(null);
  const [days, setDays] = useState("14");
  const [appliedDays, setAppliedDays] = useState(14);
  const [result, setResult] = useState<{ request: string; comparison?: Comparison; error?: string }>();
  const [dialog, setDialog] = useState<"mark" | "method" | null>(null);
  const [label, setLabel] = useState("");
  const [busy, setBusy] = useState(false);
  const [markError, setMarkError] = useState("");
  const query = selected === null ? "" : `?marker=${selected}&days=${appliedDays}`;
  const request = `${query}#${reload}`;
  const activeResult = result?.request === request ? result : undefined;
  const selectedMarker = report?.markers.find((m) => m.id === selected);

  useEffect(() => {
    setReportError("");
    if (fetchedReloadRef.current[granularity] === reload) return;
    let current = true;
    getJson<Report>(`/api/metrics?granularity=${granularity}`).then((data) => {
      if (!current) return;
      fetchedReloadRef.current[granularity] = reload;
      setReports((prev) => ({ ...prev, [granularity]: data }));
      setReportError("");
    }).catch((err: Error) => { if (current) setReportError(err.message); });
    return () => { current = false; };
  }, [granularity, reload]);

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
    const metric = activeWeeklyChart.series[0].metric ?? activeWeeklyChart.series[0].key;
    const nextCharts = chartsFor(next);
    const nextIndex = Math.max(0, nextCharts.findIndex((c) => c.series.some((s) => (s.metric ?? s.key) === metric)));
    const nextChart = nextCharts[nextIndex];
    if (nextChart.spread && nextChart.series.length > 1) {
      const statMatch = nextChart.series.findIndex((s) => (s.metric ?? s.key) === metric);
      if (statMatch >= 0) setWeeklyStat(statMatch);
    }
    setChartIndex(nextIndex);
    setView(next);
  }

  function refresh() {
    setReportError("");
    setReload((value) => value + 1);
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
      setReports((prev) => {
        const next: Partial<Record<Granularity, Report>> = {};
        for (const [k, value] of Object.entries(prev) as [Granularity, Report | undefined][]) {
          if (value) next[k] = { ...value, markers: [marker, ...value.markers] };
        }
        return next;
      });
      setSelected(marker.id);
      setLabel("");
      setDialog(null);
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
      <div className="flex shrink-0 flex-wrap items-center justify-between gap-2">
        <div className="flex flex-wrap items-center gap-2">
          <div role="group" aria-label="에이전트 도구" className="flex flex-wrap gap-1">
            {views.map(({ key, label }) => (
              <Button key={key} size="sm" variant={view === key ? "primary" : "secondary"} aria-pressed={view === key}
                onClick={() => changeView(key)}>{label}</Button>
            ))}
          </div>
          {section !== "comparison" && (
            <>
              <div role="group" aria-label="집계 단위" className="flex flex-wrap gap-1">
                {granularities.map(({ key, label }) => (
                  <Button key={key} size="sm" variant={granularity === key ? "primary" : "secondary"} aria-pressed={granularity === key}
                    onClick={() => setGranularity(key)}>{label}</Button>
                ))}
              </div>
              <div role="group" aria-label="조회 기간" className="flex flex-wrap gap-1">
                {rangesFor(granularity).map((range) => (
                  <Button key={range} size="sm" variant={periodRange === range ? "primary" : "secondary"} aria-pressed={periodRange === range}
                    onClick={() => setSelectedRanges((prev) => ({ ...prev, [granularity]: range }))}>
                    {range}{granularity === "day" ? "일" : "주"}
                  </Button>
                ))}
              </div>
            </>
          )}
        </div>
        <div className="flex flex-wrap gap-1.5">
          <Button size="sm" variant="secondary" onClick={() => setDialog("method")}>계산 방법</Button>
          <Button size="sm" variant="secondary" onClick={refresh}>새로고침</Button>
          <Button size="sm" onClick={() => { setMarkError(""); setDialog("mark"); }}>시점 기록</Button>
        </div>
      </div>
      <div className="flex shrink-0 flex-wrap items-center justify-between gap-2">
        <p className="text-xs font-medium text-text-muted sm:text-sm">
          {section === "comparison"
            ? "시점 전후 비교 · UTC"
            : periodSummaryText(granularity, periodRange, report?.period)}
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
          <div role="group" aria-label="개요 핵심 지표" className="flex shrink-0 flex-wrap gap-1 md:hidden">
            <Button size="sm" variant={mobileCard === "all" ? "primary" : "secondary"} aria-pressed={mobileCard === "all"}
              onClick={() => setMobileCard("all")}>전체</Button>
            {overviewCards.map((card) => (
              <Button key={card.id} size="sm" variant={mobileCard === card.id ? "primary" : "secondary"}
                aria-pressed={mobileCard === card.id} onClick={() => setMobileCard(card.id)}>{card.shortLabel}</Button>
            ))}
            <Button size="sm" variant={mobileCard === "system-wait" ? "primary" : "secondary"}
              aria-pressed={mobileCard === "system-wait"} onClick={() => setMobileCard("system-wait")}>시스템 대기</Button>
          </div>
          <div className="grid min-w-0 gap-3 md:grid-cols-2">
            {overviewCards.map((card) => {
              const scope = overviewScopes[card.id] ?? "ticket";
              const activeSeries = overviewSeriesFor(card, scope);
              const list = seriesFor(activeSeries, view);
              const singleDelta = list.length === 1 ? periodDelta(buckets, list[0], granularity) : null;
              const choices = overviewCharts[production.indexOf(activeSeries)];
              const stat = Math.min(overviewStats[card.id] ?? 0, choices.length - 1);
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
                        {singleDelta && <DeltaBadge delta={singleDelta} />}
                      </div>
                      {card.runSeries && (
                        <div role="group" aria-label={`${card.label} 단위`} className="flex shrink-0 gap-1">
                          <Button size="sm" variant={scope === "ticket" ? "primary" : "secondary"} aria-pressed={scope === "ticket"}
                            onClick={() => setOverviewScopes((prev) => ({ ...prev, [card.id]: "ticket" }))}>티켓당</Button>
                          <Button size="sm" variant={scope === "run" ? "primary" : "secondary"} aria-pressed={scope === "run"}
                            onClick={() => setOverviewScopes((prev) => ({ ...prev, [card.id]: "run" }))}>실행 1회당</Button>
                        </div>
                      )}
                    </div>
                    <div className="mt-1 flex flex-wrap gap-x-6 gap-y-2">
                      {list.map((s) => (
                        <OverviewValue key={s.key} period={report.period} series={s} named={view === "compare"}
                          delta={list.length > 1 ? periodDelta(buckets, s, granularity) : null} />
                      ))}
                    </div>
                  </div>
                  <div className="flex min-w-0 flex-1 flex-col gap-2 border-t border-border pt-3">
                    {choices.length > 1 && (
                      <StatSegment value={stat} label={`${activeSeries.label} 통계`}
                        onChange={(next) => setOverviewStats((prev) => ({ ...prev, [card.id]: next }))} />
                    )}
                    <PeriodChart key={`${granularity}:${view}:${activeChart.title}`} chart={activeChart} buckets={visibleBuckets}
                      granularity={granularity} markers={report.markers} selected={selected} onMarkerSelect={chooseMarker}
                      syncKey="metrics-overview" embedded />
                  </div>
                </Card>
              );
            })}
          </div>
          <SystemWaitSummary
            period={report.period}
            buckets={buckets}
            visibleBuckets={visibleBuckets}
            granularity={granularity}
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
            <Select aria-label="추이 지표" size="sm" className="w-full sm:max-w-64" value={charts.indexOf(chart)}
              onChange={(e) => setChartIndex(Number(e.target.value))}>
              {charts.map((item, i) => <option key={item.title} value={i}>{item.title}</option>)}
            </Select>
            <div className="flex min-w-0 flex-1 gap-2">
              <MarkerSelect markers={report.markers} selected={selected} onChange={chooseMarker} />
              {comparisonAction}
            </div>
            {markerDetails}
          </div>
          {chart.series.some((s) => (s.metric ?? s.key) === "missing_ws_set") && (
            <p className="shrink-0 text-xs text-text-muted">과거 실행은 종료·시간 초과 이벤트가 남은 누락만 확인할 수 있어요.</p>
          )}
          <div className="flex min-h-[260px] min-w-0 flex-1 flex-col">
            <PeriodChart key={`${granularity}:${view}:${activeWeeklyChart.title}`} chart={activeWeeklyChart} buckets={visibleBuckets}
              granularity={granularity} markers={report.markers}
              headerAction={chart.spread && chart.series.length > 1
                ? <StatSegment value={weeklyStat} onChange={setWeeklyStat} label={`${chart.title} 통계`} />
                : undefined}
              selected={selected} onMarkerSelect={chooseMarker} />
          </div>
        </>
      )}
      {report && section === "ci-cd" && <CiCd report={report} buckets={visibleBuckets} view={view} granularity={granularity} />}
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
      {dialog === "method" && <MetricsDialog title="지표 계산 방법" onClose={() => setDialog(null)}><Method /></MetricsDialog>}
      {dialog === "mark" && (
        <MetricsDialog title="시점 기록" onClose={() => setDialog(null)}>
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
  return (
    <Select id={id} aria-label={id ? undefined : "버전 또는 수동 시점"} size={id ? "md" : "sm"}
      className={cn("w-full min-w-0", id && "mt-1")} value={selected ?? ""} disabled={!markers.length}
      onChange={(e) => onChange(e.target.value ? Number(e.target.value) : null)}>
      <option value="">{markers.length ? "비교할 시점 선택" : "기록된 시점 없음"}</option>
      {markers.map((m) => <option key={m.id} value={m.id}>{markerLabel(m)}</option>)}
    </Select>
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
  return (
    <div className="flex shrink-0 flex-wrap gap-1" role="group" aria-label={label}>
      {stats.map(([key, statLabel], i) => (
        <Button key={key} size="sm" variant={value === i ? "primary" : "secondary"} className="h-7 px-2"
          aria-pressed={value === i} onClick={() => onChange(i)}>{statLabel}</Button>
      ))}
    </div>
  );
}

function PeriodChart({ chart, buckets, granularity, markers, headerAction, selected, onMarkerSelect, syncKey, embedded = false }: {
  chart: Chart; buckets: Period[]; granularity: Granularity; markers: Marker[]; headerAction?: ReactNode; selected: number | null;
  onMarkerSelect: (id: number) => void; syncKey?: string; embedded?: boolean;
}) {
  const start = buckets.length ? Date.parse(buckets[0].start) : 0;
  const end = buckets.length ? Date.parse(buckets[buckets.length - 1].end) : 0;
  const unit = chart.series[0].unit;
  const points = useMemo(() => buckets.map((bucket) => ({
    at: (Date.parse(bucket.start) + Date.parse(bucket.observed_until ?? bucket.end)) / 2,
    tick: day(bucket.start),
    label: bucketLabel(bucket, granularity),
    values: chart.series.map((s) => bucket.values[s.key]?.value ?? null),
    notes: chart.series.map((s, i) => {
      if (!chart.stacked) return sample(bucket, s);
      // Each part's share of the stacked total in that bucket; the sample, the same tickets for both parts, goes below once.
      const values = chart.series.map((part) => bucket.values[part.key]?.value ?? 0);
      const total = values.reduce((sum, v) => sum + v, 0);
      return total ? display(values[i] / total, "percent") : "";
    }),
    footnote: chart.stacked ? sample(bucket, chart.series[0])
      : chart.spread && chart.series.length === 1 ? spreadSummary(bucket, chart.spread, chart.series[0].tool, unit)
        : undefined,
  })), [buckets, chart, granularity, unit]);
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
    selectedMarker={selected} onMarkerSelect={onMarkerSelect} periodLabel={granularity === "day" ? "일별 값" : "주간 값"}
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
      <p className="text-2xl font-bold tabular-nums text-text-main">{display(period.values[series.key].value, series.unit)}
        {series.unit === "tokens" && <span className="ml-1 text-xs font-medium text-text-muted">토큰</span>}
      </p>
      {series.spread && <p className="mt-1 text-xs tabular-nums text-text-main">{spreadLine(period, series)}</p>}
      {series.unit === "tokens" && <p className="mt-1 text-xs text-text-muted">
        {cacheRead.label.replace("프로덕션 티켓당 ", "")} {display(
          period.values[series.tool ? `${cacheRead.key}_${series.tool}` : cacheRead.key].value, cacheRead.unit)} (따로 집계)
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
  const partial = comparisonRows.some((row) => row.series.some((series) =>
    periods.some(({ period }) => partialSplit(period, series))));
  return (
    <>
      <div className="grid shrink-0 grid-cols-2 gap-2 text-xs text-text-muted">
        {periods.map(({ label, period }) => (
          <Card key={label} className="min-w-0 px-2 py-1.5 sm:px-3">
            <p className="font-semibold text-text-main">{label}{label === "이후" && !complete && " · 관측 중"}</p>
            <p>{markerDate.format(new Date(period.start))} ~ {markerDate.format(new Date(period.end))}</p>
          </Card>
        ))}
        <p className="col-span-2">표본 10개 미만인 비율·평균·중앙값은 흐리게 표시해요.
          {!complete && " 관측한 만큼 양쪽을 비교해요."}
          {partial && " 값 옆 *는 부분 집계예요(단계별 사용량이 없는 티켓은 빠짐)."}</p>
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
            {row.series.length === 1 ? <PeriodValue period={period} series={row.series[0]} />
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
    <p className={cn("text-xs leading-4 whitespace-nowrap tabular-nums", low ? "text-text-muted" : "font-semibold text-text-main")}
      title={`${series.label} ${sample(period, series)}`}>
      <span className="sr-only">{series.label} </span>{display(value, series.unit, series.unit === "tokens")}
      {partialSplit(period, series) && <PartialMark />}
    </p>
  );
}

/** Visible on every screen size (the sample line under a value is hidden on phones and the comparison cells only
 * carry it in `title`), so a 실행/검증 value over part of the tickets never reads as the whole period. A one-character
 * footnote mark (explained above the table) instead of a word, so it fits next to the value in a 320px cell without
 * cutting the number or running under the 상세 button. */
function PartialMark() {
  return <span className="shrink-0 font-normal text-text-muted" title="부분 집계: 단계별 사용량이 없는 티켓은 빠짐">
    <span aria-hidden="true">*</span><span className="sr-only"> 부분 집계</span>
  </span>;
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
      {expanded ? <p className={cn("tabular-nums [overflow-wrap:anywhere]", tone)}>{text}</p>
        // Phones get the compact token number (as in the per-tool comparison cells), and the mark wraps under a value that
        // fills the cell instead of shrinking it, so neither the number nor the mark is cut.
        : <p className={cn("flex min-w-0 flex-wrap items-baseline tabular-nums", tone)}
          title={series.unit === "tokens" && value !== null ? `${display(value, series.unit)} 토큰` : undefined}>
          {series.unit === "tokens" && value !== null
            ? <><span className="min-w-0 truncate sm:hidden">{display(value, series.unit, true)}</span>
              <span className="hidden min-w-0 truncate sm:inline">{text}</span></>
            : <span className="min-w-0 truncate">{text}</span>}
          {partialSplit(period, series) && <PartialMark />}
        </p>}
      {count && <p className={cn("text-xs text-text-muted", !expanded && "hidden truncate sm:block")}>{count}</p>}
      {expanded && series.unit === "tokens" && counts(period, series).linked_runs > 0 &&
        <p className="text-xs text-text-muted">사용량 기록 {counts(period, series).token_runs}/{counts(period, series).linked_runs}개</p>}
      {expanded && (series.metric ?? series.key) === "tokens_per_ticket" && tokenSplit(period, series.tool) &&
        <p className="text-xs text-text-muted">{tokenSplit(period, series.tool)}</p>}
    </>
  );
}
