import { useMemo } from "react";
import { Badge, Button, Card, HelpTip, cn } from "../../ui";
import { MetricChart } from "./MetricChart";
import {
  day, display, markerLabel, periodDelta, sample, seriesFor, spreadLine, waitMetrics, waitOverviewChartFor, waitOverviewPoints,
  waitTotalSeries, type Marker, type Period, type PeriodDelta, type View,
} from "./weeklyData";

function WaitDeltaBadge({ delta }: { delta: PeriodDelta }) {
  return (
    <Badge status={delta.tone} className="shrink-0 tabular-nums" title={delta.title} aria-label={delta.ariaLabel}>
      {delta.text}
    </Badge>
  );
}

export function SystemWaitSummary({
  period, buckets, visibleBuckets, markers, selectedMarker, onMarkerSelect, view, onOpenWeekly, className,
}: {
  period: Period; buckets: Period[]; visibleBuckets: Period[]; markers: Marker[]; selectedMarker: number | null;
  onMarkerSelect: (id: number) => void; view: View; onOpenWeekly: (chartTitle: string) => void; className?: string;
}) {
  const list = useMemo(() => seriesFor(waitTotalSeries, view), [view]);
  const firstListSeries = list[0];
  const singleDelta = list.length === 1 && firstListSeries ? periodDelta(buckets, firstListSeries) : null;
  const chart = useMemo(() => waitOverviewChartFor(view), [view]);
  const points = useMemo(() => waitOverviewPoints(chart, visibleBuckets), [chart, visibleBuckets]);
  const firstVisible = visibleBuckets[0];
  const lastVisible = visibleBuckets[visibleBuckets.length - 1];
  const start = firstVisible ? Date.parse(firstVisible.start) : 0;
  const end = lastVisible ? Date.parse(lastVisible.end) : 0;
  const markerLines = useMemo(() => markers.map((m) => ({
    id: m.id, at: Date.parse(m.at), label: m.label, date: day(m.at), details: markerLabel(m),
  })).filter((m) => m.at >= start && m.at < end), [markers, start, end]);
  const series = useMemo(() => chart.series.map((s) => ({
    label: s.label, format: (value: number | null) => display(value, s.unit),
  })), [chart]);
  const axis = useMemo(() => (value: number) => display(value, "seconds", true), []);
  const firstWaitMetric = waitMetrics[0];

  return (
    <Card className={cn("min-w-0 shrink-0 flex-col gap-3 p-3 sm:p-4", className)}>
      <div className="shrink-0">
        <div className="flex flex-wrap items-start justify-between gap-2">
          <div className="flex min-w-0 flex-wrap items-center gap-1.5">
            <h2 className="text-sm font-bold text-text-main">
              비프롬프트 시스템 대기시간<span className="font-normal text-text-muted"> · 평균</span>
            </h2>
            <HelpTip
              label="비프롬프트 시스템 대기시간 정의"
              content="에이전트 실행을 뺀 5개 파이프라인 전이(큐→착수, 완료→리뷰, 수정→재작업, 승인→머지, 배포→반영)의 티켓별 대기 합계 평균입니다."
            />
            {singleDelta && <WaitDeltaBadge delta={singleDelta} />}
          </div>
          {firstWaitMetric && (
            <Button size="sm" variant="secondary" className="shrink-0" onClick={() => onOpenWeekly(firstWaitMetric.label)}>
              추이
            </Button>
          )}
        </div>
        <div className="mt-1 flex flex-wrap gap-x-6 gap-y-2">
          {list.map((s) => {
            const delta = list.length > 1 ? periodDelta(buckets, s) : null;
            return (
              <div key={s.key} className="mt-1 min-w-0">
                {view === "compare" && (
                  <div className="flex items-center gap-1.5">
                    <p className="text-xs font-semibold text-text-main">{s.label}</p>
                    {delta && <WaitDeltaBadge delta={delta} />}
                  </div>
                )}
                <p className="text-2xl font-bold tabular-nums text-text-main">
                  {display(period.values[s.key]?.value ?? null, s.unit)}
                </p>
                <p className="mt-1 text-xs tabular-nums text-text-main">{spreadLine(period, s)}</p>
                <p className="mt-1 text-xs text-text-muted">{sample(period, s)}</p>
              </div>
            );
          })}
        </div>
      </div>
      <div className="flex min-w-0 flex-1 flex-col gap-2 border-t border-border pt-3">
        {visibleBuckets.length > 0 && (
          <MetricChart
            key={`${view}:${chart.stackedArea ? "stacked" : "compare"}`}
            title={chart.title}
            start={start}
            end={end}
            points={points}
            series={series}
            axis={axis}
            stackedArea={chart.stackedArea}
            markers={markerLines}
            selectedMarker={selectedMarker}
            onMarkerSelect={onMarkerSelect}
            periodLabel="일별 값"
            syncKey="metrics-overview"
            embedded
          />
        )}
      </div>
    </Card>
  );
}
