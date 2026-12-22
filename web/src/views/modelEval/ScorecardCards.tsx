import { AlertTriangle, Award } from "lucide-react";
import { Badge, Card, cn } from "../../ui";
import { formatScore, seriesStyleAt } from "./helpers";

interface ScorecardCardMetric {
  label: string;
  value: string;
}

export interface ScorecardCardItem {
  key: string;
  label: string;
  tool: string;
  rank: number | null;
  score: number | null;
  sampleLabel?: string;
  lowSample?: boolean;
  lowSampleThreshold?: number;
  metrics: ScorecardCardMetric[];
  colorIndex: number;
}

export function ScorecardCards({
  items,
  emptyMessage = "표시할 모델이 없어요. 위 선택기에서 모델을 켜 보세요.",
}: {
  items: readonly ScorecardCardItem[];
  emptyMessage?: string;
}) {
  if (items.length === 0) {
    return (
      <Card className="p-6 text-center text-sm text-text-muted">
        {emptyMessage}
      </Card>
    );
  }

  return (
    <div className="grid grid-cols-1 gap-3 sm:grid-cols-2 xl:grid-cols-3">
      {items.map((item) => {
        const style = seriesStyleAt(item.colorIndex);
        const rankStatus = item.rank === 1 ? "success" : item.rank === 2 ? "info" : "draft";
        return (
          <Card key={item.key} className="flex flex-col gap-3 p-4">
            <div className="flex items-start justify-between gap-2">
              <div className="min-w-0 flex-1">
                <div className="flex flex-wrap items-center gap-1.5">
                  <span className={cn("h-2.5 w-2.5 shrink-0 rounded-full", style.swatch)} aria-hidden />
                  <h3 className="truncate text-sm font-semibold text-text-main" title={item.label}>
                    {item.label}
                  </h3>
                </div>
                <div className="mt-1 flex flex-wrap items-center gap-1.5">
                  {item.sampleLabel && (
                    <span className="tabular-nums text-xs text-text-muted">{item.sampleLabel}</span>
                  )}
                  {item.lowSample && (
                    <Badge status="warning" title={`표본 수가 ${item.lowSampleThreshold ?? 15}건 미만이에요`}>
                      <AlertTriangle className="h-3 w-3" aria-hidden />
                      표본 부족
                    </Badge>
                  )}
                </div>
              </div>
              {item.rank !== null ? (
                <Badge status={rankStatus} className="shrink-0 tabular-nums">
                  {item.rank === 1 && <Award className="h-3 w-3" aria-hidden />}
                  #{item.rank}
                </Badge>
              ) : (
                <Badge status="draft" className="shrink-0">순위 없음</Badge>
              )}
            </div>

            <div className="flex items-baseline gap-1">
              <span className="tabular-nums text-3xl font-bold text-text-main">
                {formatScore(item.score)}
              </span>
              <span className="text-sm font-medium text-text-muted">/ 100</span>
            </div>

            <dl className="grid grid-cols-2 gap-2 border-t border-border pt-3">
              {item.metrics.slice(0, 4).map((m) => (
                <div key={m.label} className="rounded-lg bg-grey-50 px-2.5 py-2">
                  <dt className="truncate text-[11px] font-medium text-text-muted">{m.label}</dt>
                  <dd className="mt-0.5 tabular-nums text-sm font-semibold text-text-main">{m.value}</dd>
                </div>
              ))}
            </dl>
          </Card>
        );
      })}
    </div>
  );
}
