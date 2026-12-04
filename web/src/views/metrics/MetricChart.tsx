import { useEffect, useRef, useState, type FocusEvent, type KeyboardEvent, type ReactNode } from "react";
import type uPlot from "uplot";
import { useThemeVersion } from "../../theme/theme";
import { Card, cn } from "../../ui";
import {
  clampTooltipLeft, nearestMarker, percentSplits, stackedValues, stepPointIndex, withAlpha,
} from "./chartHelpers";

export type ChartPoint = {
  at: number; tick: string; label: string; values: (number | null)[]; notes?: string[];
  /** Optional summary total shown at the top of the tooltip (e.g. stacked area total). */
  total?: { label: string; value: string };
  /** One line below the legend for what all series share (the sample of stacked parts). */
  footnote?: string;
};
type ChartSeries = { label: string; format: (value: number | null) => string };
type MarkerLine = { id: number; at: number; label: string; date: string; details: string };
type MarkerPin = { marker: MarkerLine; x: number; top: number; bottom: number };
type HoverState = { idx: number; anchorX: number; containerWidth: number; pinned?: boolean };

const colors = ["primary", "secondary", "success-700", "warning-700", "info-600"];
const paletteColor = (i: number) => colors[i % colors.length];
const integerIncrements = Array.from({ length: 12 }, (_, power) => [1, 2, 5].map((n) => n * 10 ** power)).flat();
const tooltipMaxWidth = 224;
const markerTooltipMaxWidth = 240;
let chartAssets: Promise<typeof uPlot> | undefined;

function loadPlot() {
  // All cards wait for the same stylesheet load, including cards opened after a failed request.
  chartAssets ??= Promise.all([import("uplot"), import("uplot/dist/uPlot.min.css")])
    .then(([{ default: Plot }]) => Plot);
  return chartAssets;
}

export function MetricChart({
  title, headerAction, points, series, start, end, axis, percent, integerTicks, bars, stacked, stackedArea, markers,
  selectedMarker, onMarkerSelect, periodLabel = "차트 집계 구간", syncKey, embedded = false,
}: {
  title: string; headerAction?: ReactNode; points: ChartPoint[]; series: ChartSeries[]; start: number; end: number;
  axis: (value: number) => string; percent?: boolean; integerTicks?: boolean; bars?: boolean; stacked?: boolean;
  stackedArea?: boolean; periodLabel?: string; syncKey?: string; embedded?: boolean;
  markers?: MarkerLine[]; selectedMarker?: number | null; onMarkerSelect?: (id: number) => void;
}) {
  const plotArea = useRef<HTMLDivElement>(null);
  const container = useRef<HTMLDivElement>(null);
  const plotRef = useRef<uPlot | undefined>(undefined);
  const pointerInside = useRef(false);
  const pointerDown = useRef(false);
  const theme = useThemeVersion();
  const [hoverState, setHoverState] = useState<HoverState | null>(null);
  const [markerPins, setMarkerPins] = useState<MarkerPin[]>([]);
  const [hoveredMarker, setHoveredMarker] = useState<{ pin: MarkerPin; source: "pin" | "line" } | null>(null);
  const [plotFailed, setPlotFailed] = useState(false);

  const hasData = points.some((p) => p.values.some((v) => v !== null));
  const showPlot = hasData || !!markers?.length;
  const activePoint = hoverState ? points[hoverState.idx] : undefined;
  const latestPoint = points.at(-1);

  useEffect(() => {
    setHoverState(null);
    setHoveredMarker(null);
    const el = container.current;
    if (!el || !showPlot || plotFailed) {
      setMarkerPins([]);
      return;
    }
    const style = getComputedStyle(el);
    const color = (name: string) => style.getPropertyValue(`--color-${name}`).trim();
    const font = `11px ${style.fontFamily}`;
    const order = series.map((_, i) => i);
    if (stacked) order.reverse();
    const isBar = !!(bars || stacked);
    const isLine = !isBar;
    const isSingleLine = isLine && !stackedArea && series.length === 1;
    const isStacked = !!(stacked || stackedArea);
    const data: uPlot.AlignedData = [
      points.map((p) => p.at),
      ...order.map((i) => points.map((p) => isStacked ? stackedValues(p.values, i) : p.values[i])),
    ];
    const ticks = new Map(points.map((p) => [p.at, p.tick]));
    let disposed = false;
    let plot: uPlot | undefined;
    let resize: ResizeObserver | undefined;
    let latestPins: MarkerPin[] = [];

    function updatePins(u: uPlot) {
      if (!markers?.length) {
        latestPins = [];
        setMarkerPins([]);
        return;
      }
      const top = u.over.offsetTop;
      const bottom = top + u.over.clientHeight;
      const plotLeft = u.over.offsetLeft;
      latestPins = markers.map((marker) => ({
        marker,
        x: plotLeft + u.valToPos(marker.at, "x"),
        top,
        bottom,
      }));
      setMarkerPins(latestPins);
    }

    function cleanup() {
      resize?.disconnect();
      plot?.destroy();
      plot = undefined;
      plotRef.current = undefined;
      pointerInside.current = false;
    }
    function failPlot() {
      if (disposed) return;
      cleanup();
      setPlotFailed(true);
    }

    const resizePlot = (Plot: typeof uPlot, entry: ResizeObserverEntry) => {
      const width = Math.floor(entry.contentRect.width);
      const height = Math.floor(entry.contentRect.height);
      if (width < 100 || height < 70) return;
      if (plot) {
        const chart = plot;
        chart.batch(() => chart.setSize({ width, height }));
        return;
      }
      new Plot({
        width, height, padding: [16, 16, 4, 0],
        legend: { show: false },
        cursor: {
          drag: { x: false, y: false },
          x: true,
          y: false,
          points: {
            show: isLine,
            size: 7,
            fill: (_u, seriesIdx) => color(paletteColor(order[seriesIdx - 1])),
            stroke: () => color("surface"),
            width: 2,
          },
          ...(syncKey ? { sync: { key: syncKey, setSeries: false, scales: ["x", null] } } : {}),
        },
        scales: {
          x: { time: false, range: [start, end] },
          y: {
            range: (_u, min, max) => percent ? [0, 1]
              : Plot.rangeNum(Math.min(0, min || 0), Math.max(min < 0 ? 0 : 1, max || 0), 0.1, true),
          },
        },
        axes: [
          {
            stroke: color("text-muted"), font, size: 28,
            grid: { show: false }, ticks: { show: false },
            border: { show: true, stroke: color("border"), width: 1 },
            splits: (u) => {
              const available = Math.max(2, Math.floor((u.width - 65) / 65));
              const step = Math.max(1, Math.ceil((points.length - 1) / (available - 1)));
              return points.filter((_, i) => (points.length - 1 - i) % step === 0).map((p) => p.at);
            },
            values: (_u, values) => values.map((v) => ticks.get(v) ?? ""),
          },
          {
            stroke: color("text-muted"), font, size: 60, space: 40,
            grid: { stroke: color("border"), width: 1, dash: [3, 3] },
            ticks: { show: false },
            ...(percent ? { splits: (u) => percentSplits(u.bbox.height / (devicePixelRatio || 1)) } : {}),
            incrs: integerTicks ? integerIncrements : undefined,
            values: (_u, values) => values.map(axis),
          },
        ],
        ...(stackedArea && series.length > 1 ? {
          bands: series.slice(1).map((_, idx) => ({
            series: [idx + 2, idx + 1] as [number, number],
            fill: withAlpha(color(paletteColor(idx + 1)), 0.28),
          })),
        } : {}),
        series: [{}, ...order.map((i): uPlot.Series => ({
          label: series[i].label,
          stroke: color(paletteColor(i)),
          width: isSingleLine ? 2.25 : stackedArea ? 1.5 : 2,
          spanGaps: false,
          points: isLine
            ? {
              show: true,
              size: isSingleLine ? 5 : stackedArea ? 3.5 : 4,
              fill: color("surface"),
              stroke: color(paletteColor(i)),
              width: isSingleLine ? 2 : 1.5,
            }
            : { show: false },
          ...(isSingleLine ? {
            fill: (u) => {
              const { ctx, bbox } = u;
              if (!bbox.height) return "transparent";
              const grad = ctx.createLinearGradient(0, bbox.top, 0, bbox.top + bbox.height);
              grad.addColorStop(0, withAlpha(color(paletteColor(i)), 0.16));
              grad.addColorStop(1, withAlpha(color(paletteColor(i)), 0));
              return grad;
            },
          } : {}),
          ...(stackedArea && i === 0 ? { fill: withAlpha(color(paletteColor(0)), 0.28) } : {}),
          ...(isBar ? { fill: color(paletteColor(i)), paths: Plot.paths.bars!({ size: [0.68, 36] }) } : {}),
        }))],
        hooks: {
          setSize: [(u) => {
            updatePins(u);
            setHoverState(null);
            setHoveredMarker(null);
          }],
          setCursor: [(u) => {
            if (!pointerInside.current) return;
            const idx = u.cursor.idx;
            if (idx == null || idx < 0 || idx >= points.length) {
              setHoverState((prev) => (prev?.pinned ? prev : null));
              return;
            }
            const anchorX = u.over.offsetLeft + u.valToPos(points[idx].at, "x");
            const containerWidth = el.clientWidth || u.width;
            setHoverState({ idx, anchorX, containerWidth });
          }],
          draw: [(u) => {
            const { ctx, bbox } = u;
            const dpr = devicePixelRatio || 1;
            ctx.save();
            for (const mark of markers ?? []) {
              const x = u.valToPos(mark.at, "x", true);
              const active = mark.id === selectedMarker;
              ctx.lineWidth = (active ? 1.5 : 1) * dpr;
              ctx.setLineDash([3 * dpr, 3 * dpr]);
              ctx.strokeStyle = color(active ? "primary" : "grey-400");
              ctx.beginPath();
              ctx.moveTo(x, bbox.top);
              ctx.lineTo(x, bbox.top + bbox.height);
              ctx.stroke();
            }
            ctx.restore();
          }],
          ready: [(u) => {
            updatePins(u);
            function markerAt(event: MouseEvent) {
              if (!markers?.length) return undefined;
              const x = event.clientX - u.over.getBoundingClientRect().left;
              return nearestMarker(markers, x, (at) => u.valToPos(at, "x"));
            }
            u.over.addEventListener("pointerenter", () => {
              pointerInside.current = true;
            });
            u.over.addEventListener("pointerleave", () => {
              pointerInside.current = false;
              u.over.style.cursor = "";
              setHoverState((prev) => (prev?.pinned ? prev : null));
              setHoveredMarker((prev) => (prev?.source === "line" ? null : prev));
            });
            u.over.addEventListener("pointermove", (event) => {
              pointerInside.current = true;
              if (!markers?.length) return;
              const marker = markerAt(event);
              u.over.style.cursor = marker ? "pointer" : "";
              if (marker) {
                const pin = latestPins.find((p) => p.marker.id === marker.id);
                if (pin) setHoveredMarker({ pin, source: "line" });
              } else {
                setHoveredMarker((prev) => (prev?.source === "line" ? null : prev));
              }
            });
            u.over.addEventListener("click", (event) => {
              const marker = markerAt(event);
              if (marker && onMarkerSelect) {
                onMarkerSelect(marker.id);
                return;
              }
              const idx = u.cursor.idx;
              if (idx != null && idx >= 0 && idx < points.length) {
                const anchorX = u.over.offsetLeft + u.valToPos(points[idx].at, "x");
                const containerWidth = el.clientWidth || u.width;
                setHoverState((prev) => (
                  prev?.pinned && prev.idx === idx ? null : { idx, anchorX, containerWidth, pinned: true }
                ));
              }
            });
          }],
        },
      }, data, (chart, init) => {
        plot = chart;
        plotRef.current = chart;
        el.appendChild(chart.root);
        // Run the first draw inside the try block instead of uPlot's queued microtask.
        chart.batch(() => init());
      });
    };

    void loadPlot().then((Plot) => {
      if (disposed) return;
      resize = new ResizeObserver(([entry]) => {
        try {
          resizePlot(Plot, entry);
        } catch {
          failPlot();
        }
      });
      resize.observe(el);
    }).catch(failPlot);

    return () => {
      disposed = true;
      cleanup();
    };
  }, [
    axis, bars, end, integerTicks, markers, onMarkerSelect, percent, plotFailed, points,
    selectedMarker, series, showPlot, stacked, stackedArea, start, syncKey, theme,
  ]);

  function selectIndexByKeyboard(idx: number) {
    const plot = plotRef.current;
    const el = container.current;
    if (!plot || !el || idx < 0 || idx >= points.length) return;
    const posX = plot.valToPos(points[idx].at, "x");
    plot.setCursor({ left: posX, top: 0 });
    setHoverState({
      idx,
      anchorX: plot.over.offsetLeft + posX,
      containerWidth: el.clientWidth || plot.width,
      pinned: true,
    });
  }

  function handleFocus(event: FocusEvent<HTMLDivElement>) {
    const fromPointer = pointerDown.current;
    pointerDown.current = false;
    if (fromPointer || event.target !== plotArea.current || !hasData || !points.length) return;
    const idx = hoverState?.idx ?? points.length - 1;
    selectIndexByKeyboard(idx);
  }

  function handleBlur(event: FocusEvent<HTMLDivElement>) {
    if (plotArea.current?.contains(event.relatedTarget as Node | null)) return;
    setHoverState(null);
    setHoveredMarker(null);
    plotRef.current?.setCursor({ left: -10, top: -10 });
  }

  function handleKeyDown(event: KeyboardEvent<HTMLDivElement>) {
    if (!hasData || !points.length) return;
    if (event.key === "Escape") {
      setHoverState(null);
      setHoveredMarker(null);
      plotRef.current?.setCursor({ left: -10, top: -10 });
      return;
    }
    const next = stepPointIndex(hoverState?.idx ?? null, points.length, event.key);
    if (next === null) return;
    event.preventDefault();
    setHoveredMarker(null);
    selectIndexByKeyboard(next);
  }

  const plotContainerWidth = container.current?.clientWidth ?? 320;
  const activeMarkerPin = hoveredMarker?.pin;
  const showDataTooltip = !plotFailed && !!activePoint && !activeMarkerPin && !!hoverState;
  const activeTooltipMaxWidth = stackedArea ? 256 : tooltipMaxWidth;

  const content = (
    <>
      {(!embedded || series.length > 1) && (
        <div className="flex shrink-0 flex-wrap items-center justify-between gap-x-3 gap-y-1.5">
          {!embedded && <h3 className="text-sm font-bold text-text-main">{title}</h3>}
          {(series.length > 1 || (!embedded && headerAction)) && (
            <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
              {series.length > 1 && (
                <ul aria-label={`${title} 범례`} className="flex flex-wrap items-center gap-x-3 gap-y-0.5 text-xs text-text-muted">
                  {series.map((s, i) => (
                    <li key={s.label} className="flex items-center gap-1.5">
                      <span aria-hidden="true" className="inline-block size-2 shrink-0 rounded-full"
                        style={{ backgroundColor: `var(--color-${paletteColor(i)})` }} />
                      <span>{s.label}</span>
                    </li>
                  ))}
                </ul>
              )}
              {!embedded && headerAction}
            </div>
          )}
        </div>
      )}

      <div
        ref={plotArea}
        tabIndex={hasData && !plotFailed ? 0 : undefined}
        role={hasData && !plotFailed ? "region" : undefined}
        aria-label={hasData && !plotFailed ? `${title} · ${periodLabel} (좌우 화살표로 시점 이동)` : undefined}
        onPointerDown={() => { pointerDown.current = true; }}
        onPointerUp={() => { pointerDown.current = false; }}
        onFocus={handleFocus}
        onBlur={handleBlur}
        onKeyDown={handleKeyDown}
        className={cn(
          "metric-chart-plot relative flex-1 rounded-lg outline-none focus-visible:ring-2 focus-visible:ring-primary-200",
          stackedArea ? "min-h-[220px]" : "min-h-[200px]",
        )}
      >
        <div ref={container} aria-hidden="true" className="absolute inset-0 overflow-hidden" />

        {!plotFailed && markerPins.map((pin) => {
          const isSelected = selectedMarker === pin.marker.id;
          const isHovered = activeMarkerPin?.marker.id === pin.marker.id;
          return (
            <div key={pin.marker.id}>
              <button
                type="button"
                aria-label={pin.marker.details}
                aria-pressed={onMarkerSelect ? isSelected : undefined}
                onClick={(event) => {
                  event.stopPropagation();
                  onMarkerSelect?.(pin.marker.id);
                }}
                onMouseEnter={() => setHoveredMarker({ pin, source: "pin" })}
                onMouseLeave={() => setHoveredMarker((prev) => (prev?.pin.marker.id === pin.marker.id ? null : prev))}
                onFocus={() => setHoveredMarker({ pin, source: "pin" })}
                onBlur={() => setHoveredMarker((prev) => (prev?.pin.marker.id === pin.marker.id ? null : prev))}
                className={cn(
                  "absolute grid size-5 -translate-x-1/2 -translate-y-1/2 cursor-pointer place-items-center rounded-full outline-none focus-visible:ring-2 focus-visible:ring-primary-200",
                  (isSelected || isHovered) ? "z-20" : "z-10",
                )}
                style={{ left: pin.x, top: pin.top }}
              >
                <span className={cn(
                  "block size-2.5 rounded-full border-2 border-surface transition-transform",
                  isSelected ? "scale-110 bg-primary ring-2 ring-primary-200"
                    : isHovered ? "scale-110 bg-primary" : "bg-grey-500",
                )} />
              </button>
              <span
                aria-hidden="true"
                className={cn(
                  "pointer-events-none absolute size-1.5 -translate-x-1/2 -translate-y-1/2 rounded-full",
                  isSelected || isHovered ? "bg-primary" : "bg-grey-400",
                )}
                style={{ left: pin.x, top: pin.bottom }}
              />
            </div>
          );
        })}

        {!plotFailed && activeMarkerPin && (
          <div
            role="tooltip"
            className="pointer-events-none absolute top-2 z-30 w-max max-w-60 rounded-lg border border-border bg-surface px-2.5 py-1.5 text-xs shadow-md"
            style={{
              left: clampTooltipLeft(activeMarkerPin.x, plotContainerWidth, markerTooltipMaxWidth),
            }}
          >
            <div className="flex items-baseline justify-between gap-2">
              <span className="truncate font-semibold text-text-main">{activeMarkerPin.marker.label}</span>
              <span className="shrink-0 tabular-nums text-text-muted">{activeMarkerPin.marker.date}</span>
            </div>
            <p className="mt-0.5 text-text-muted [overflow-wrap:anywhere]">{activeMarkerPin.marker.details}</p>
            {onMarkerSelect && (
              <p className="mt-1 text-primary">
                {selectedMarker === activeMarkerPin.marker.id ? "선택된 시점" : "클릭하여 시점 선택"}
              </p>
            )}
          </div>
        )}

        {showDataTooltip && (
          <div
            role="tooltip"
            className={cn(
              "pointer-events-none absolute top-2 z-30 w-max rounded-lg border border-border bg-surface px-3 py-2 text-xs shadow-md",
              stackedArea ? "max-w-64" : "max-w-56",
            )}
            style={{
              left: clampTooltipLeft(hoverState.anchorX, hoverState.containerWidth, activeTooltipMaxWidth),
            }}
          >
            <p className="font-semibold text-text-main">{activePoint.label}</p>
            {activePoint.total && (
              <div className="mt-1 flex items-center justify-between gap-3 border-b border-border pb-1">
                <span className="text-text-muted">{activePoint.total.label}</span>
                <strong className="tabular-nums text-text-main">{activePoint.total.value}</strong>
              </div>
            )}
            <ul className="mt-1.5 space-y-1.5">
              {series.map((s, i) => (
                <li key={s.label} className="min-w-0">
                  <div className={cn("flex items-center", series.length > 1 ? "justify-between gap-3" : "gap-1.5")}>
                    <span className="flex min-w-0 items-center gap-1.5 text-text-muted">
                      <span aria-hidden="true" className="inline-block size-2 shrink-0 rounded-full"
                        style={{ backgroundColor: `var(--color-${paletteColor(i)})` }} />
                      {series.length > 1 && <span className="truncate">{s.label}</span>}
                    </span>
                    <span className="flex shrink-0 items-baseline gap-1.5 tabular-nums">
                      <strong className="text-text-main">{s.format(activePoint.values[i])}</strong>
                      {stackedArea && activePoint.notes?.[i] && (
                        <span className="text-text-muted">{activePoint.notes[i]}</span>
                      )}
                    </span>
                  </div>
                  {!stackedArea && activePoint.notes?.[i] && (
                    <p className="mt-0.5 pl-3.5 text-text-muted [overflow-wrap:anywhere]">{activePoint.notes[i]}</p>
                  )}
                </li>
              ))}
            </ul>
            {activePoint.footnote && (
              <p className="mt-1.5 border-t border-border pt-1 text-text-muted [overflow-wrap:anywhere]">{activePoint.footnote}</p>
            )}
          </div>
        )}

        {showPlot && plotFailed ? (
          <p role="status" className="absolute inset-0 grid place-items-center text-sm text-text-muted">차트를 표시할 수 없어요</p>
        ) : !hasData && (
          <p className="pointer-events-none absolute inset-0 grid place-items-center text-sm text-text-muted">기록이 없어요</p>
        )}
      </div>

      {activePoint && (
        <p aria-live="polite" className="sr-only">
          {activePoint.label}: {activePoint.total ? `${activePoint.total.label} ${activePoint.total.value} · ` : ""}
          {series.map((s, i) => (
            `${s.label} ${s.format(activePoint.values[i])}${activePoint.notes?.[i] ? ` (${activePoint.notes[i]})` : ""}`
          )).join(", ")}
          {activePoint.footnote ? ` · ${activePoint.footnote}` : ""}
        </p>
      )}

      {plotFailed && latestPoint && (
        <div className="shrink-0 border-t border-border pt-2 text-xs text-text-muted">
          <p className="font-medium text-text-main">
            {latestPoint.label}{latestPoint.total ? ` · ${latestPoint.total.label} ${latestPoint.total.value}` : ""}
          </p>
          <ul className="mt-1 flex flex-wrap gap-x-4 gap-y-1">
            {series.map((s, i) => (
              <li key={s.label} className="flex items-baseline gap-1.5">
                <span aria-hidden="true" className="inline-block size-2 shrink-0 rounded-full"
                  style={{ backgroundColor: `var(--color-${paletteColor(i)})` }} />
                {series.length > 1 && <span>{s.label}</span>}
                <strong className="tabular-nums text-text-main">{s.format(latestPoint.values[i])}</strong>
                {latestPoint.notes?.[i] && <span>· {latestPoint.notes[i]}</span>}
              </li>
            ))}
          </ul>
          {latestPoint.footnote && <p className="mt-1">{latestPoint.footnote}</p>}
        </div>
      )}
    </>
  );

  if (embedded) return <div className="flex min-w-0 flex-1 flex-col gap-2">{content}</div>;
  return (
    // No min-h-0: a legend that wraps grows the card (the page scrolls) instead of spilling out of it.
    <Card className="flex min-w-0 flex-1 flex-col gap-2 p-3 sm:p-4">{content}</Card>
  );
}
