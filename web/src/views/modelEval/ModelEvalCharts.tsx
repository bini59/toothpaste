import { useState } from "react";
import type { ModelEvalAxis } from "../../types";
import { Card, HelpTip, cn } from "../../ui";
import {
  computeGroupedBarLayout,
  computeScatterLayout,
  formatScore,
  formatTokens,
  radarAxisAngles,
  radarGridPolygons,
  radarPoint,
  radarPolygonPoints,
  seriesStyleAt,
} from "./helpers";

export interface ChartModelSeries {
  key: string;
  label: string;
  colorIndex: number;
  radar: Record<string, number | null | undefined>;
  score: number | null;
  avgTokens: number | null;
  n: number;
}

export interface GroupedBarMetricDef {
  key: string;
  label: string;
  getScore: (series: ChartModelSeries) => number | null;
  getRawLabel: (series: ChartModelSeries) => string;
}

export function ModelEvalCharts({
  axes,
  series,
  barMetrics,
  formula,
  bubbleSizing,
  qualityAxisLabel = "종합 점수",
}: {
  axes: readonly ModelEvalAxis[];
  series: readonly ChartModelSeries[];
  barMetrics: readonly GroupedBarMetricDef[];
  formula: string;
  bubbleSizing: boolean;
  qualityAxisLabel?: string;
}) {
  const [hoveredKey, setHoveredKey] = useState<string | null>(null);

  if (series.length === 0) {
    return null;
  }

  return (
    <div className="space-y-3">
      <div className="grid grid-cols-1 gap-3 xl:grid-cols-2">
        <RadarChartCard
          axes={axes}
          series={series}
          hoveredKey={hoveredKey}
          onHover={setHoveredKey}
        />
        <ScatterChartCard
          axes={axes}
          series={series}
          formula={formula}
          bubbleSizing={bubbleSizing}
          qualityAxisLabel={qualityAxisLabel}
          hoveredKey={hoveredKey}
          onHover={setHoveredKey}
        />
      </div>
      <GroupedBarChartCard
        series={series}
        metrics={barMetrics}
        hoveredKey={hoveredKey}
        onHover={setHoveredKey}
      />
    </div>
  );
}

function ChartLegend({
  series,
  hoveredKey,
  onHover,
}: {
  series: readonly ChartModelSeries[];
  hoveredKey: string | null;
  onHover: (key: string | null) => void;
}) {
  return (
    <div className="flex flex-wrap gap-1.5">
      {series.map((s) => {
        const style = seriesStyleAt(s.colorIndex);
        const dimmed = hoveredKey !== null && hoveredKey !== s.key;
        return (
          <button
            key={s.key}
            type="button"
            onMouseEnter={() => onHover(s.key)}
            onMouseLeave={() => onHover(null)}
            onFocus={() => onHover(s.key)}
            onBlur={() => onHover(null)}
            className={cn(
              "inline-flex cursor-pointer items-center gap-1.5 rounded-full border border-border bg-grey-50 px-2 py-0.5 text-[11px] font-medium text-text-main transition-opacity",
              dimmed && "opacity-40",
            )}
          >
            <span className={cn("h-2 w-2 shrink-0 rounded-full", style.swatch)} aria-hidden />
            <span className="max-w-[24rem] truncate" title={s.label}>{s.label}</span>
          </button>
        );
      })}
    </div>
  );
}

function RadarChartCard({
  axes,
  series,
  hoveredKey,
  onHover,
}: {
  axes: readonly ModelEvalAxis[];
  series: readonly ChartModelSeries[];
  hoveredKey: string | null;
  onHover: (key: string | null) => void;
}) {
  const size = 320;
  const cx = size / 2;
  const cy = size / 2;
  const radius = 104;
  const angles = radarAxisAngles(axes.length);
  const gridPolys = radarGridPolygons(axes.length, [25, 50, 75, 100], cx, cy, radius);
  const hasMissingAxis = series.some((s) =>
    axes.some((a) => {
      const val = s.radar[a.key];
      return val === null || val === undefined || !Number.isFinite(val);
    }),
  );

  return (
    <Card className="flex flex-col gap-3 p-4">
      <div>
        <h3 className="text-sm font-semibold text-text-main">5축 역량 밸런스</h3>
        <p className="mt-0.5 text-xs text-text-muted">
          선택된 모델 간 0~100 정규화 비교 (바깥쪽일수록 우수{hasMissingAxis ? " · 꼭짓점 원 없음 = 결측 축" : ""})
        </p>
      </div>
      <div className="flex items-center justify-center">
        <svg
          viewBox={`0 0 ${size} ${size}`}
          className="h-[270px] w-full max-w-[340px]"
          role="img"
          aria-label="5축 역량 밸런스 레이더 차트"
        >
          {gridPolys.map((pts, i) => (
            <polygon
              key={i}
              points={pts}
              fill="none"
              stroke="var(--color-border)"
              strokeWidth={1}
            />
          ))}
          {[25, 50, 75, 100].map((level) => {
            const p = radarPoint(angles[0] ?? -Math.PI / 2, level, cx, cy, radius);
            return (
              <text
                key={level}
                x={p.x + 4}
                y={p.y + 3}
                fontSize={9}
                fill="var(--color-text-muted)"
              >
                {level}
              </text>
            );
          })}
          {angles.map((angle, i) => {
            const edge = radarPoint(angle, 100, cx, cy, radius);
            const labelPt = radarPoint(angle, 124, cx, cy, radius);
            const axis = axes[i];
            if (!axis) return null;
            const anchor = Math.abs(Math.cos(angle)) < 0.2 ? "middle" : Math.cos(angle) > 0 ? "start" : "end";
            return (
              <g key={axis.key}>
                <line x1={cx} y1={cy} x2={edge.x} y2={edge.y} stroke="var(--color-border)" strokeWidth={1} />
                <text
                  x={labelPt.x}
                  y={labelPt.y + 3}
                  textAnchor={anchor}
                  fontSize={11}
                  fontWeight={600}
                  fill="var(--color-text-main)"
                >
                  {axis.label}
                </text>
              </g>
            );
          })}
          {series.map((s) => {
            const style = seriesStyleAt(s.colorIndex);
            const values = axes.map((a) => s.radar[a.key] ?? 0);
            const pts = radarPolygonPoints(values, cx, cy, radius);
            const isHovered = hoveredKey === s.key;
            const dimmed = hoveredKey !== null && !isHovered;
            return (
              <g
                key={s.key}
                opacity={dimmed ? 0.18 : 1}
                onMouseEnter={() => onHover(s.key)}
                onMouseLeave={() => onHover(null)}
              >
                <polygon
                  points={pts}
                  fill={style.color}
                  fillOpacity={isHovered ? 0.26 : 0.12}
                  stroke={style.color}
                  strokeWidth={isHovered ? 2.5 : 1.75}
                />
                {axes.map((a, ai) => {
                  const val = s.radar[a.key];
                  if (val === null || val === undefined || !Number.isFinite(val)) return null;
                  const angle = angles[ai];
                  if (angle === undefined) return null;
                  const pt = radarPoint(angle, val, cx, cy, radius);
                  return (
                    <circle key={a.key} cx={pt.x} cy={pt.y} r={isHovered ? 4 : 3} fill={style.color}>
                      <title>{`${s.label} · ${a.label}: ${formatScore(val)}`}</title>
                    </circle>
                  );
                })}
              </g>
            );
          })}
        </svg>
      </div>
      <ChartLegend series={series} hoveredKey={hoveredKey} onHover={onHover} />
    </Card>
  );
}

const WEIGHT_BAR_SEGMENTS = [
  "bg-primary-600",
  "bg-success-600",
  "bg-info-600",
  "bg-warning-500",
  "bg-secondary-600",
  "bg-grey-500",
] as const;

const AXIS_TOOLTIP_MAP: Record<string, string> = {
  accuracy: "전체 케이스 중 기대 판정과 일치한 비율",
  recall: "결함/수정 필요 케이스를 놓치지 않고 잡아낸 비율",
  specificity: "정상(승인) 케이스를 오탐 없이 통과시킨 비율 (1 - FP율)",
  format: "출력 스키마·형식 규칙을 준수한 비율",
};

function ScoreWeightBar({
  axes,
  formula,
}: {
  axes: readonly ModelEvalAxis[];
  formula: string;
}) {
  const [hoveredAxis, setHoveredAxis] = useState<string | null>(null);
  const weighted = axes.filter((a) => a.weight > 0);
  const totalWeight = weighted.reduce((sum, a) => sum + a.weight, 0);

  if (weighted.length === 0 || totalWeight <= 0) {
    return formula ? (
      <div className="flex items-center gap-1.5 text-xs text-text-muted">
        <span className="font-semibold text-text-main">종합 점수 가중치</span>
        <HelpTip label="종합 점수 산식" content={formula} />
      </div>
    ) : null;
  }

  const active = weighted.find((a) => a.key === hoveredAxis);

  return (
    <div className="rounded-lg border border-border bg-grey-50 px-3 py-2.5">
      <div className="mb-1.5 flex items-center justify-between gap-2">
        <div className="flex items-center gap-1.5">
          <span className="text-[11px] font-semibold text-text-main">종합 점수 가중치</span>
          {formula && <HelpTip label="종합 점수 상세 산식" content={formula} />}
        </div>
        {active && (
          <span className="truncate text-[11px] text-text-muted">
            {AXIS_TOOLTIP_MAP[active.key] ?? `${active.label} ${Math.round((active.weight / totalWeight) * 100)}%`}
          </span>
        )}
      </div>
      <div
        className="flex h-2.5 w-full overflow-hidden rounded-full bg-grey-200"
        role="img"
        aria-label={weighted.map((a) => `${a.label} ${Math.round((a.weight / totalWeight) * 100)}%`).join(", ")}
      >
        {weighted.map((axis, idx) => {
          const pct = (axis.weight / totalWeight) * 100;
          const color = WEIGHT_BAR_SEGMENTS[idx % WEIGHT_BAR_SEGMENTS.length] ?? "bg-primary-600";
          const desc = AXIS_TOOLTIP_MAP[axis.key] ?? axis.label;
          const dimmed = hoveredAxis !== null && hoveredAxis !== axis.key;
          return (
            <div
              key={axis.key}
              style={{ width: `${pct}%` }}
              title={`${axis.label} ${Math.round(pct)}% — ${desc}`}
              onMouseEnter={() => setHoveredAxis(axis.key)}
              onMouseLeave={() => setHoveredAxis(null)}
              className={cn("h-full cursor-help transition-opacity", color, dimmed && "opacity-40")}
            />
          );
        })}
      </div>
      <div className="mt-2 flex flex-wrap items-center gap-x-3 gap-y-1 text-[11px]">
        {weighted.map((axis, idx) => {
          const pct = Math.round((axis.weight / totalWeight) * 100);
          const color = WEIGHT_BAR_SEGMENTS[idx % WEIGHT_BAR_SEGMENTS.length] ?? "bg-primary-600";
          const desc = AXIS_TOOLTIP_MAP[axis.key] ?? axis.label;
          return (
            <span
              key={axis.key}
              title={`${axis.label} ${pct}% — ${desc}`}
              onMouseEnter={() => setHoveredAxis(axis.key)}
              onMouseLeave={() => setHoveredAxis(null)}
              className={cn(
                "inline-flex cursor-help items-center gap-1 tabular-nums text-text-muted",
                hoveredAxis === axis.key && "font-semibold text-text-main",
              )}
            >
              <span className={cn("h-2 w-2 shrink-0 rounded-full", color)} aria-hidden />
              <span>{axis.label}</span>
              <span className="font-semibold text-text-main">{pct}%</span>
            </span>
          );
        })}
      </div>
    </div>
  );
}

function ScatterChartCard({
  axes,
  series,
  formula,
  bubbleSizing,
  qualityAxisLabel,
  hoveredKey,
  onHover,
}: {
  axes: readonly ModelEvalAxis[];
  series: readonly ChartModelSeries[];
  formula: string;
  bubbleSizing: boolean;
  qualityAxisLabel: string;
  hoveredKey: string | null;
  onHover: (key: string | null) => void;
}) {
  const width = 420;
  const height = 260;
  const layout = computeScatterLayout(
    series.map((s) => ({
      key: s.key,
      label: s.label,
      tokens: s.avgTokens,
      quality: s.score,
      n: s.n,
      colorIndex: s.colorIndex,
    })),
    { width, height, bubbleSizing },
  );

  return (
    <Card className="flex flex-col gap-3 p-4">
      <div className="flex flex-wrap items-start justify-between gap-2">
        <div>
          <h3 className="text-sm font-semibold text-text-main">품질 vs 토큰 비용</h3>
          <p className="mt-0.5 text-xs text-text-muted">
            {bubbleSizing ? "좌상단 = 고효율 · 원 크기 = 표본 수(n)" : "좌상단 = 적은 토큰으로 높은 품질"}
          </p>
        </div>
      </div>

      {layout.nodes.length === 0 ? (
        <div className="flex h-[240px] items-center justify-center rounded-lg border border-dashed border-border text-xs text-text-muted">
          토큰 비용과 점수가 모두 있는 모델이 없어요.
        </div>
      ) : (
        <svg
          viewBox={`0 0 ${width} ${height}`}
          className="h-[250px] w-full"
          role="img"
          aria-label="품질 대 토큰 비용 산점도"
        >
          {/* High-efficiency quadrant highlight (top-left) */}
          <rect
            x={layout.highEfficiencyZone.x}
            y={layout.highEfficiencyZone.y}
            width={layout.highEfficiencyZone.width}
            height={layout.highEfficiencyZone.height}
            fill="var(--color-success-50)"
            stroke="var(--color-success-200)"
            strokeDasharray="4 3"
          />
          <text
            x={layout.highEfficiencyZone.x + 8}
            y={layout.highEfficiencyZone.y + 15}
            fontSize={10}
            fontWeight={600}
            fill="var(--color-success-700)"
          >
            고효율 영역
          </text>

          {/* Grid lines */}
          {layout.ticksY.map((t) => (
            <g key={t.value}>
              <line
                x1={layout.plotX}
                y1={t.y}
                x2={layout.plotX + layout.plotW}
                y2={t.y}
                stroke="var(--color-border)"
                strokeWidth={1}
              />
              <text
                x={layout.plotX - 7}
                y={t.y + 3}
                textAnchor="end"
                fontSize={10}
                fill="var(--color-text-muted)"
              >
                {t.value}
              </text>
            </g>
          ))}
          {layout.ticksX.map((t, i) => (
            <g key={i}>
              <line
                x1={t.x}
                y1={layout.plotY}
                x2={t.x}
                y2={layout.plotY + layout.plotH}
                stroke="var(--color-border)"
                strokeWidth={1}
              />
              <text
                x={t.x}
                y={layout.plotY + layout.plotH + 15}
                textAnchor="middle"
                fontSize={10}
                fill="var(--color-text-muted)"
              >
                {formatTokens(t.value)}
              </text>
            </g>
          ))}

          {/* Axis labels */}
          <text
            x={layout.plotX + layout.plotW / 2}
            y={height - 6}
            textAnchor="middle"
            fontSize={10}
            fontWeight={600}
            fill="var(--color-text-muted)"
          >
            평균 신규 토큰 (캐시 읽기 제외)
          </text>
          <text
            x={12}
            y={layout.plotY + layout.plotH / 2}
            textAnchor="middle"
            fontSize={10}
            fontWeight={600}
            fill="var(--color-text-muted)"
            transform={`rotate(-90 12 ${layout.plotY + layout.plotH / 2})`}
          >
            {qualityAxisLabel}
          </text>

          {/* Points */}
          {layout.nodes.map((node) => {
            const style = seriesStyleAt(node.colorIndex);
            const isHovered = hoveredKey === node.key;
            const dimmed = hoveredKey !== null && !isHovered;
            const alignRight = node.x > layout.plotX + layout.plotW * 0.72;
            return (
              <g
                key={node.key}
                opacity={dimmed ? 0.25 : 1}
                onMouseEnter={() => onHover(node.key)}
                onMouseLeave={() => onHover(null)}
              >
                <circle
                  cx={node.x}
                  cy={node.y}
                  r={isHovered ? node.r + 2 : node.r}
                  fill={style.color}
                  fillOpacity={0.78}
                  stroke="var(--color-surface)"
                  strokeWidth={2}
                >
                  <title>{`${node.label} · 점수 ${formatScore(node.quality)} · 토큰 ${formatTokens(node.tokens)}${bubbleSizing ? ` · n=${node.n}` : ""}`}</title>
                </circle>
                <text
                  x={alignRight ? node.x - node.r - 4 : node.x + node.r + 4}
                  y={node.y + 3}
                  textAnchor={alignRight ? "end" : "start"}
                  fontSize={10}
                  fontWeight={isHovered ? 700 : 500}
                  fill="var(--color-text-main)"
                >
                  {node.label.length > 18 ? `${node.label.slice(0, 17)}…` : node.label}
                </text>
              </g>
            );
          })}
        </svg>
      )}

      <ScoreWeightBar axes={axes} formula={formula} />
    </Card>
  );
}

function GroupedBarChartCard({
  series,
  metrics,
  hoveredKey,
  onHover,
}: {
  series: readonly ChartModelSeries[];
  metrics: readonly GroupedBarMetricDef[];
  hoveredKey: string | null;
  onHover: (key: string | null) => void;
}) {
  const width = 760;
  const height = 250;
  const seriesByKey = new Map(series.map((s) => [s.key, s]));
  const layout = computeGroupedBarLayout(
    metrics.map((m) => ({
      key: m.key,
      label: m.label,
      values: series.map((s) => ({
        seriesKey: s.key,
        value: m.getScore(s),
        colorIndex: s.colorIndex,
      })),
    })),
    { width, height },
  );

  return (
    <Card className="flex flex-col gap-3 p-4">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div>
          <h3 className="text-sm font-semibold text-text-main">세부 지표 그룹 비교</h3>
          <p className="mt-0.5 text-xs text-text-muted">항목별 0~100 정규화 점수를 모델별로 나란히 비교해요 (마우스를 올리면 원시값 표시)</p>
        </div>
        <ChartLegend series={series} hoveredKey={hoveredKey} onHover={onHover} />
      </div>

      <div className="overflow-x-auto">
        <svg
          viewBox={`0 0 ${width} ${height}`}
          className="h-[240px] w-full min-w-[560px]"
          role="img"
          aria-label="세부 지표 그룹 막대그래프"
        >
          {layout.ticksY.map((t) => (
            <g key={t.value}>
              <line
                x1={layout.plotX}
                y1={t.y}
                x2={layout.plotX + layout.plotW}
                y2={t.y}
                stroke="var(--color-border)"
                strokeWidth={1}
              />
              <text
                x={layout.plotX - 7}
                y={t.y + 3}
                textAnchor="end"
                fontSize={10}
                fill="var(--color-text-muted)"
              >
                {t.value}
              </text>
            </g>
          ))}
          {layout.groups.map((g) => {
            const metricDef = metrics.find((m) => m.key === g.groupKey);
            if (!metricDef) return null;
            return (
              <g key={g.groupKey}>
                {g.bars.map((bar) => {
                  const style = seriesStyleAt(bar.colorIndex);
                  const s = seriesByKey.get(bar.seriesKey);
                  if (!s) return null;
                  const isHovered = hoveredKey === bar.seriesKey;
                  const dimmed = hoveredKey !== null && !isHovered;
                  return (
                    <g
                      key={bar.seriesKey}
                      opacity={dimmed ? 0.22 : 1}
                      onMouseEnter={() => onHover(bar.seriesKey)}
                      onMouseLeave={() => onHover(null)}
                    >
                      <rect
                        x={bar.x}
                        y={bar.y}
                        width={bar.width}
                        height={bar.height}
                        rx={3}
                        fill={style.color}
                      >
                        <title>{`${s.label} · ${metricDef.label}: ${metricDef.getRawLabel(s)} (점수 ${formatScore(bar.value)})`}</title>
                      </rect>
                    </g>
                  );
                })}
                <text
                  x={g.centerX}
                  y={layout.plotY + layout.plotH + 18}
                  textAnchor="middle"
                  fontSize={11}
                  fontWeight={600}
                  fill="var(--color-text-main)"
                >
                  {g.groupLabel}
                </text>
              </g>
            );
          })}
        </svg>
      </div>
    </Card>
  );
}
