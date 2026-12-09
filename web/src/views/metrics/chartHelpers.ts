// Stacked bars and stacked areas draw the running totals.
export function stackedValues(values: (number | null)[], upTo: number): number | null {
  const part = values.slice(0, upTo + 1);
  return part.every((v) => v === null) ? null : part.reduce<number>((sum, v) => sum + (v ?? 0), 0);
}

/** Sum of non-null series values at one point, or null when every value is null. */
export function stackedTotal(values: (number | null)[]): number | null {
  return stackedValues(values, values.length - 1);
}

/** Share (0..1) of each value in the stacked total, or null when total is null/0 or the value is null. */
export function stackedShares(values: (number | null)[]): (number | null)[] {
  const total = stackedTotal(values);
  if (total === null || total <= 0) return values.map(() => null);
  return values.map((v) => (v === null ? null : v / total));
}

/** Converts a 6-digit CSS token hex value to an rgba() string for translucent canvas gradients. */
export function withAlpha(hex: string, alpha: number): string {
  const match = /^#([0-9a-f]{2})([0-9a-f]{2})([0-9a-f]{2})$/i.exec(hex.trim());
  if (!match) return hex;
  const [, rHex = "00", gHex = "00", bHex = "00"] = match;
  const r = parseInt(rHex, 16);
  const g = parseInt(gHex, 16);
  const b = parseInt(bHex, 16);
  return `rgba(${r}, ${g}, ${b}, ${alpha})`;
}

/** Positions a floating tooltip to the right of the cursor, flipping left near the right edge and clamping inside. */
export function clampTooltipLeft(anchorX: number, containerWidth: number, tooltipWidth: number, gap = 12): number {
  const margin = 8;
  const maxLeft = Math.max(margin, containerWidth - tooltipWidth - margin);
  const rightSide = anchorX + gap;
  if (rightSide + tooltipWidth + margin <= containerWidth) return Math.max(margin, rightSide);
  const leftSide = anchorX - gap - tooltipWidth;
  if (leftSide >= margin) return Math.min(maxLeft, leftSide);
  return Math.max(margin, Math.min(anchorX - tooltipWidth / 2, maxLeft));
}

/** Computes the next data-point index for keyboard navigation on a chart. */
export function stepPointIndex(current: number | null, length: number, key: string): number | null {
  if (length <= 0) return null;
  if (key === "ArrowLeft") return current === null ? length - 1 : Math.max(0, current - 1);
  if (key === "ArrowRight") return current === null ? 0 : Math.min(length - 1, current + 1);
  if (key === "Home") return 0;
  if (key === "End") return length - 1;
  return null;
}

/** Returns the closest marker within maxDistance CSS pixels of pointerX. */
export function nearestMarker<T extends { at: number }>(
  markers: readonly T[],
  pointerX: number,
  toPos: (at: number) => number,
  maxDistance = 8,
): T | undefined {
  let nearest: T | undefined;
  let distance = maxDistance;
  for (const marker of markers) {
    const gap = Math.abs(pointerX - toPos(marker.at));
    if (gap < distance) {
      nearest = marker;
      distance = gap;
    }
  }
  return nearest;
}

/** Clean tick splits for 0..1 percentage charts based on available plot height. */
export function percentSplits(plotHeight: number): number[] {
  return plotHeight >= 140 ? [0, 0.25, 0.5, 0.75, 1] : [0, 0.5, 1];
}

export type LineSegments = {
  /** Ordered indices of finite non-null values (used for continuous single-line area fill). */
  points: number[];
  /** Inclusive [start, end] index ranges of contiguous runs with >= 2 non-null values (solid polylines). */
  solidRuns: [start: number, end: number][];
  /** Pairs [from, to] of consecutive non-null indices separated by one or more null/empty buckets (dashed bridges). */
  gapSpans: [from: number, to: number][];
};

/** Splits a series into contiguous solid runs, dashed gap-spanning bridges, and ordered non-null indices. */
export function lineSegments(
  values: ArrayLike<number | null | undefined>,
  fromIdx = 0,
  toIdx = values.length - 1,
): LineSegments {
  const points: number[] = [];
  const solidRuns: [number, number][] = [];
  const gapSpans: [number, number][] = [];
  if (!values.length) return { points, solidRuns, gapSpans };
  const start = Math.max(0, fromIdx);
  const end = Math.min(values.length - 1, toIdx);
  if (start > end) return { points, solidRuns, gapSpans };

  let runStart = -1;
  let prev = -1;
  for (let i = start; i <= end; i++) {
    const v = values[i];
    if (v === null || v === undefined || !Number.isFinite(v)) {
      if (runStart !== -1) {
        if (prev > runStart) solidRuns.push([runStart, prev]);
        runStart = -1;
      }
      continue;
    }
    points.push(i);
    if (prev !== -1 && i > prev + 1) {
      gapSpans.push([prev, i]);
    }
    if (runStart === -1) runStart = i;
    prev = i;
  }
  if (runStart !== -1 && prev > runStart) {
    solidRuns.push([runStart, prev]);
  }
  return { points, solidRuns, gapSpans };
}
