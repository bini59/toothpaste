import { Badge, Button, Card, cn } from "../../ui";
import { display, integer, stats, waitMetrics, weekDelta, type AgentTool, type Period, type Series, type View, type WaitMetric } from "./weeklyData";

const tools: { tool: AgentTool; label: string }[] = [
  { tool: "codex", label: "Codex" },
  { tool: "claude", label: "Claude" },
  { tool: "agy", label: "Antigravity" },
];

type SummaryRow = {
  id: string;
  label: string;
  chartTitle: string;
  metric: string;
  sample: string;
  totalOnly?: boolean;
  emphasis?: boolean;
  toolLabel?: string;
  suffix: string;
};

function rowsFor(view: View): SummaryRow[] {
  return waitMetrics.flatMap((m: WaitMetric) => {
    const emphasis = m.key === "wait_total";
    if (view === "all") {
      return [{ id: m.key, label: m.short, chartTitle: m.label, metric: m.key, sample: m.sample, emphasis, suffix: "" }];
    }
    if (m.totalOnly) {
      return [{
        id: m.key, label: `${m.short} (전체만)`, chartTitle: m.label, metric: m.key,
        sample: m.sample, totalOnly: true, emphasis, suffix: "",
      }];
    }
    if (view === "compare") {
      return tools.map(({ tool, label }) => ({
        id: `${m.key}_${tool}`, label: m.short, chartTitle: m.label, metric: m.key,
        sample: m.sample, emphasis, toolLabel: label, suffix: `_${tool}`,
      }));
    }
    return [{
      id: `${m.key}_${view}`, label: m.short, chartTitle: m.label, metric: m.key,
      sample: m.sample, emphasis, suffix: `_${view}`,
    }];
  });
}

export function SystemWaitSummary({
  period, weeks, view, onOpenWeekly, className,
}: {
  period: Period; weeks: Period[]; view: View; onOpenWeekly: (chartTitle: string) => void; className?: string;
}) {
  const rows = rowsFor(view);
  const totalSeries: Series | null = view === "compare" ? null : {
    key: view === "all" ? "wait_total_mean" : `wait_total_mean_${view}`,
    label: "티켓당 대기 합계", unit: "seconds", sample: "티켓", better: "down",
  };
  const totalDelta = totalSeries ? weekDelta(weeks, totalSeries) : null;

  return (
    <Card className={cn("min-w-0 shrink-0 flex-col gap-3 p-3 sm:p-4", className)}>
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex min-w-0 flex-wrap items-center gap-1.5">
          <h2 className="text-sm font-bold text-text-main">비프롬프트 시스템 대기시간</h2>
          {totalDelta && (
            <Badge status={totalDelta.tone} className="shrink-0 tabular-nums" title={totalDelta.title} aria-label={totalDelta.ariaLabel}>
              {totalDelta.text}
            </Badge>
          )}
        </div>
        <p className="text-xs text-text-muted">에이전트 프롬프트 실행을 제외한 파이프라인 전이 대기시간</p>
      </div>
      <div className="overflow-x-auto">
        <table aria-label="비프롬프트 시스템 대기시간 요약" className="w-full min-w-[34rem] text-left text-sm tabular-nums">
          <thead className="whitespace-nowrap bg-grey-50 text-xs text-text-muted">
            <tr className="h-9">
              <th scope="col" className="px-2 sm:px-3">구간</th>
              {stats.map(([stat, label]) => <th key={stat} scope="col" className="px-2">{label}</th>)}
              <th scope="col" className="px-2">표본</th>
              <th scope="col" className="px-2 text-right">추이</th>
            </tr>
          </thead>
          <tbody className="text-text-main">
            {rows.map((row) => {
              const sampleCount = period.values[`${row.metric}_mean${row.suffix}`]?.n ?? 0;
              return (
                <tr key={row.id} className={cn("h-10 border-t border-border", row.emphasis && "bg-grey-50")}>
                  <th scope="row" className={cn("px-2 sm:px-3", row.emphasis ? "font-semibold" : "font-medium")}>
                    <span>{row.label}</span>
                    {row.toolLabel && <span className="ml-1.5 text-xs font-normal text-text-muted">{row.toolLabel}</span>}
                  </th>
                  {stats.map(([stat]) => (
                    <td key={stat} className={cn("whitespace-nowrap px-2", row.emphasis && "font-semibold")}>
                      {display(period.values[`${row.metric}_${stat}${row.suffix}`]?.value ?? null, "seconds")}
                    </td>
                  ))}
                  <td className="whitespace-nowrap px-2 text-text-muted">{row.sample} {integer.format(sampleCount)}개</td>
                  <td className="whitespace-nowrap px-2 text-right">
                    <Button size="sm" variant="secondary" className="h-7 px-2"
                      onClick={() => onOpenWeekly(row.chartTitle)}>주간 추이</Button>
                  </td>
                </tr>
              );
            })}
          </tbody>
        </table>
      </div>
    </Card>
  );
}
