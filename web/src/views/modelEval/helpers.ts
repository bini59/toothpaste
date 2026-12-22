import type {
  BenchmarkCandidateCatalog,
  BenchmarkCandidateSpec,
  BenchmarkCandidateSummary,
  BenchmarkResultRow,
  BenchmarkRun,
  BenchmarkRunStatus,
  LiveModelRow,
  ModelEvalAxis,
  ModelEvalDays,
} from "../../types";

export const MAX_BENCHMARK_CANDIDATES = 20;

export const LIVE_DAYS_OPTIONS: readonly { value: ModelEvalDays; label: string }[] = [
  { value: 14, label: "14일" },
  { value: 30, label: "30일" },
  { value: 90, label: "90일" },
  { value: "all", label: "전체" },
];

export const BENCHMARK_AXES: readonly ModelEvalAxis[] = [
  { key: "accuracy", label: "정확도", weight: 0.45, direction: "higher", metric: "accuracy", method: "rate" },
  { key: "recall", label: "재현율", weight: 0.25, direction: "higher", metric: "recall", method: "rate" },
  { key: "specificity", label: "특이도", weight: 0.2, direction: "higher", metric: "fp_rate", method: "inverse_rate" },
  { key: "format", label: "형식 준수", weight: 0.1, direction: "higher", metric: "format_ok_rate", method: "rate" },
  { key: "efficiency", label: "효율성", weight: 0, direction: "lower", metric: "avg_tokens", method: "min_ratio" },
];

export const BENCHMARK_FORMULA =
  "종합 점수 = 100 × (0.45 × 정확도 + 0.25 × 재현율 + 0.20 × 특이도(1 - FP율) + 0.10 × 형식 준수율). " +
  "5축 레이더의 효율성 축은 선택된 모델 중 최소 평균 토큰·소요시간 대비 상대 비율 평균(0~100)으로 정규화해요.";

export type SeriesStyle = {
  color: string;
  chipActive: string;
  swatch: string;
  dotText: string;
};

const DEFAULT_SERIES_STYLE: SeriesStyle = {
  color: "var(--color-primary-600)",
  chipActive: "border-primary-400 bg-primary-50 text-primary-800",
  swatch: "bg-primary-600",
  dotText: "text-primary-700",
};

/** Theme-token chart palette (no raw hex; references tokens.css variables). */
const SERIES_STYLES: readonly SeriesStyle[] = [
  DEFAULT_SERIES_STYLE,
  {
    color: "var(--color-success-600)",
    chipActive: "border-success-400 bg-success-50 text-success-800",
    swatch: "bg-success-600",
    dotText: "text-success-700",
  },
  {
    color: "var(--color-warning-500)",
    chipActive: "border-warning-400 bg-warning-50 text-warning-800",
    swatch: "bg-warning-500",
    dotText: "text-warning-700",
  },
  {
    color: "var(--color-secondary-600)",
    chipActive: "border-secondary-400 bg-secondary-50 text-secondary-800",
    swatch: "bg-secondary-600",
    dotText: "text-secondary-700",
  },
  {
    color: "var(--color-info-600)",
    chipActive: "border-info-400 bg-info-50 text-info-800",
    swatch: "bg-info-600",
    dotText: "text-info-700",
  },
  {
    color: "var(--color-danger-500)",
    chipActive: "border-danger-400 bg-danger-50 text-danger-800",
    swatch: "bg-danger-500",
    dotText: "text-danger-700",
  },
  {
    color: "var(--color-primary-400)",
    chipActive: "border-primary-300 bg-primary-100 text-primary-900",
    swatch: "bg-primary-400",
    dotText: "text-primary-700",
  },
  {
    color: "var(--color-grey-600)",
    chipActive: "border-grey-400 bg-grey-100 text-grey-900",
    swatch: "bg-grey-600",
    dotText: "text-grey-700",
  },
];

export function seriesStyleAt(index: number): SeriesStyle {
  const safe = Math.abs(Math.floor(index)) % SERIES_STYLES.length;
  return SERIES_STYLES[safe] ?? DEFAULT_SERIES_STYLE;
}

export function isRunActive(status: BenchmarkRunStatus | string | null | undefined): boolean {
  return status === "running";
}

export function benchmarkProgressPct(run: Pick<BenchmarkRun, "completed_tasks" | "total_tasks"> | null | undefined): number {
  if (!run || !Number.isFinite(run.total_tasks) || run.total_tasks <= 0) return 0;
  const pct = (run.completed_tasks / run.total_tasks) * 100;
  return Math.max(0, Math.min(100, Math.round(pct * 10) / 10));
}

export function buildCandidateKey(
  tool: string,
  model = "",
  effort = "",
  ultracode = false,
): string {
  const normTool = tool.trim().toLowerCase();
  const normModel = model.trim() || "default";
  const normEffort = effort.trim().toLowerCase() || "default";
  const parts = [normTool, normModel, normEffort];
  if (ultracode && normTool === "claude") parts.push("ultracode");
  return parts.join(":");
}

export function formatCandidateLabel(spec: {
  tool: string | null;
  model?: string | null;
  effort?: string | null;
  ultracode?: boolean | null;
}): string {
  const tool = spec.tool || "unknown";
  const detail = [spec.model, spec.effort].filter((part): part is string => Boolean(part?.trim())).join("/");
  const parts = [tool, detail || "(default)"];
  if (spec.ultracode) parts.push("ultracode");
  return parts.join(" ");
}

export function formatPct(val: number | null | undefined, digits = 1): string {
  if (val === null || val === undefined || !Number.isFinite(val)) return "-";
  return `${(val * 100).toFixed(digits)}%`;
}

export function formatScore(val: number | null | undefined, digits = 1): string {
  if (val === null || val === undefined || !Number.isFinite(val)) return "-";
  return val.toFixed(digits);
}

export function formatDecimal(val: number | null | undefined, digits = 2): string {
  if (val === null || val === undefined || !Number.isFinite(val)) return "-";
  return val.toFixed(digits);
}

export function formatTokens(val: number | null | undefined): string {
  if (val === null || val === undefined || !Number.isFinite(val)) return "-";
  const abs = Math.abs(val);
  if (abs >= 1_000_000) return `${(val / 1_000_000).toFixed(2)}M`;
  if (abs >= 1_000) return `${(val / 1_000).toFixed(1)}K`;
  return String(Math.round(val));
}

export function formatDuration(seconds: number | null | undefined): string {
  if (seconds === null || seconds === undefined || !Number.isFinite(seconds)) return "-";
  if (seconds < 60) return `${seconds.toFixed(seconds < 10 ? 1 : 0)}초`;
  const mins = Math.floor(seconds / 60);
  const rem = Math.round(seconds - mins * 60);
  if (mins < 60) return rem > 0 ? `${mins}분 ${rem}초` : `${mins}분`;
  const hrs = Math.floor(mins / 60);
  const remMins = mins % 60;
  return remMins > 0 ? `${hrs}시간 ${remMins}분` : `${hrs}시간`;
}

function round1(val: number): number {
  return Math.round(val * 10) / 10;
}

function clamp100(val: number): number {
  return Math.max(0, Math.min(100, val));
}

function metricNumber(row: LiveModelRow, metric: string): number | null {
  const raw = (row as unknown as Record<string, unknown>)[metric];
  return typeof raw === "number" && Number.isFinite(raw) ? raw : null;
}

export type RankedLiveModel = LiveModelRow & { rank: number | null };

function assignRanks<T extends { score: number | null }>(rows: T[]): Array<T & { rank: number | null }> {
  let prevScore: number | null = null;
  let prevRank = 0;
  return rows.map((row, idx) => {
    if (row.score === null || !Number.isFinite(row.score)) {
      return { ...row, rank: null };
    }
    const rank = prevScore !== null && row.score === prevScore ? prevRank : idx + 1;
    prevScore = row.score;
    prevRank = rank;
    return { ...row, rank };
  });
}

export function partitionLiveModelsBySample<T extends { low_sample: boolean }>(
  models: readonly T[],
): { sufficient: T[]; lowSample: T[] } {
  const sufficient: T[] = [];
  const lowSample: T[] = [];
  for (const m of models) {
    if (m.low_sample) lowSample.push(m);
    else sufficient.push(m);
  }
  return { sufficient, lowSample };
}

/**
 * Default live model selection: include only sufficient-sample models (`!m.low_sample`),
 * falling back to all low-sample models when no sufficient-sample model exists.
 */
export function resolveLiveDefaultSelection(
  models: readonly Pick<LiveModelRow, "key" | "low_sample">[],
): Set<string> {
  const { sufficient, lowSample } = partitionLiveModelsBySample(models);
  const defaults = sufficient.length > 0 ? sufficient : lowSample;
  return new Set(defaults.map((m) => m.key));
}

export function resolveLiveEffectiveSelection(
  models: readonly Pick<LiveModelRow, "key" | "low_sample">[],
  override: ReadonlySet<string> | null,
): Set<string> {
  if (override === null) {
    return resolveLiveDefaultSelection(models);
  }
  const valid = new Set<string>();
  for (const m of models) {
    if (override.has(m.key)) valid.add(m.key);
  }
  return valid;
}

/**
 * Resolve whether the low-sample collapsible section is expanded.
 * `null` (auto) expands it only when all available models are low-sample.
 */
export function resolveLowSampleExpanded(
  models: readonly Pick<LiveModelRow, "low_sample">[],
  expandedOverride: boolean | null,
): boolean {
  if (expandedOverride !== null) return expandedOverride;
  const { sufficient, lowSample } = partitionLiveModelsBySample(models);
  return sufficient.length === 0 && lowSample.length > 0;
}

/**
 * Compute the target selection set for the "전체 선택" / "충분한 표본 선택" button.
 * When the low-sample section is collapsed and sufficient-sample models exist,
 * only sufficient-sample models are selected; when expanded (or all models are low-sample),
 * all models are selected.
 */
export function resolveLiveSelectAllTarget(
  models: readonly Pick<LiveModelRow, "key" | "low_sample">[],
  lowSampleExpanded: boolean,
): { keys: Set<string>; sufficientOnly: boolean } {
  const { sufficient } = partitionLiveModelsBySample(models);
  if (!lowSampleExpanded && sufficient.length > 0) {
    return {
      keys: new Set(sufficient.map((m) => m.key)),
      sufficientOnly: true,
    };
  }
  return {
    keys: new Set(models.map((m) => m.key)),
    sufficientOnly: false,
  };
}

/**
 * Filter live scorecard rows to selected keys and recompute 5-axis normalized radar,
 * weighted composite score, sorting, and ranks over the selected subset.
 */
export function recomputeLiveModels(
  models: readonly LiveModelRow[],
  axes: readonly ModelEvalAxis[],
  selectedKeys: ReadonlySet<string> | null,
): RankedLiveModel[] {
  const filtered = selectedKeys === null
    ? [...models]
    : models.filter((m) => selectedKeys.has(m.key));
  if (!filtered.length) return [];

  const mins = new Map<string, number>();
  const maxs = new Map<string, number>();
  for (const axis of axes) {
    const vals = filtered
      .map((m) => metricNumber(m, axis.metric))
      .filter((v): v is number => v !== null);
    if (vals.length) {
      mins.set(axis.metric, Math.min(...vals));
      maxs.set(axis.metric, Math.max(...vals));
    }
  }

  const scored = filtered.map((model) => {
    const radar: Record<string, number | null> = {};
    let weightedSum = 0;
    let weightTotal = 0;
    for (const axis of axes) {
      const raw = metricNumber(model, axis.metric);
      let axisScore: number | null = null;
      if (raw !== null) {
        if (axis.method === "rate") {
          axisScore = clamp100(raw * 100);
        } else if (axis.method === "inverse_rate") {
          axisScore = clamp100((1 - raw) * 100);
        } else if (axis.method === "min_ratio") {
          const lo = mins.get(axis.metric) ?? 0;
          if (raw <= 0) axisScore = 100;
          else if (lo <= 0) axisScore = 0;
          else axisScore = clamp100((lo / raw) * 100);
        } else if (axis.method === "max_ratio") {
          const hi = maxs.get(axis.metric) ?? 0;
          axisScore = hi <= 0 ? 0 : clamp100((raw / hi) * 100);
        }
      }
      if (axisScore !== null) {
        const rounded = round1(axisScore);
        radar[axis.key] = rounded;
        weightedSum += rounded * axis.weight;
        weightTotal += axis.weight;
      } else {
        radar[axis.key] = null;
      }
    }
    const score = weightTotal > 0 ? round1(weightedSum / weightTotal) : null;
    return { ...model, radar, score };
  });

  scored.sort((a, b) => {
    if (a.score === null && b.score !== null) return 1;
    if (a.score !== null && b.score === null) return -1;
    if (a.score !== null && b.score !== null && b.score !== a.score) return b.score - a.score;
    if (b.n !== a.n) return b.n - a.n;
    return a.key.localeCompare(b.key);
  });

  return assignRanks(scored);
}

export type RankedBenchmarkSummary = BenchmarkCandidateSummary & { rank: number | null };

/**
 * Filter benchmark candidate summaries to selected keys and recompute the relative
 * efficiency radar axis, sorting, and ranks over the selected subset.
 */
export function recomputeBenchmarkSummaries(
  summaries: readonly BenchmarkCandidateSummary[],
  results: readonly BenchmarkResultRow[],
  selectedKeys: ReadonlySet<string> | null,
): RankedBenchmarkSummary[] {
  const filtered = selectedKeys === null
    ? [...summaries]
    : summaries.filter((s) => selectedKeys.has(s.key));
  if (!filtered.length) return [];

  const approveKeys = new Set<string>();
  for (const r of results) {
    if (r.expected_verdict === "approve") approveKeys.add(r.candidate_key);
  }

  const posTokens = filtered
    .map((s) => s.avg_tokens)
    .filter((v): v is number => typeof v === "number" && Number.isFinite(v) && v > 0);
  const posDurs = filtered
    .map((s) => s.avg_duration_s)
    .filter((v): v is number => typeof v === "number" && Number.isFinite(v) && v > 0);
  const minTok = posTokens.length ? Math.min(...posTokens) : null;
  const minDur = posDurs.length ? Math.min(...posDurs) : null;

  const scored = filtered.map((s) => {
    const hasNonError = s.completed_cases > s.error_cases;
    const hasApproveRows = approveKeys.has(s.key) || s.fp_rate !== null;
    const accVal = typeof s.accuracy === "number" ? s.accuracy : null;
    const recVal = typeof s.recall === "number" ? s.recall : accVal;
    const fpVal = typeof s.fp_rate === "number" ? s.fp_rate : null;
    let specVal: number | null;
    if (!hasNonError) specVal = 0;
    else if (fpVal !== null) specVal = 1 - fpVal;
    else if (hasApproveRows) specVal = 0;
    else specVal = accVal;
    const fmtVal = typeof s.format_ok_rate === "number" ? s.format_ok_rate : null;

    const effParts: number[] = [];
    if (minTok !== null && typeof s.avg_tokens === "number" && s.avg_tokens > 0) {
      effParts.push(clamp100((minTok / s.avg_tokens) * 100));
    }
    if (minDur !== null && typeof s.avg_duration_s === "number" && s.avg_duration_s > 0) {
      effParts.push(clamp100((minDur / s.avg_duration_s) * 100));
    }
    const efficiency = effParts.length
      ? round1(effParts.reduce((a, b) => a + b, 0) / effParts.length)
      : hasNonError
        ? 50
        : 0;

    return {
      ...s,
      radar: {
        accuracy: accVal !== null ? round1(clamp100(accVal * 100)) : 0,
        recall: recVal !== null ? round1(clamp100(recVal * 100)) : 0,
        specificity: specVal !== null ? round1(clamp100(specVal * 100)) : 0,
        format: fmtVal !== null ? round1(clamp100(fmtVal * 100)) : 0,
        efficiency,
      },
    };
  });

  scored.sort((a, b) => {
    if (a.score === null && b.score !== null) return 1;
    if (a.score !== null && b.score === null) return -1;
    if (a.score !== null && b.score !== null && b.score !== a.score) return b.score - a.score;
    if (b.completed_cases !== a.completed_cases) return b.completed_cases - a.completed_cases;
    return a.key.localeCompare(b.key);
  });

  return assignRanks(scored);
}

export interface BenchmarkCatalogOption extends BenchmarkCandidateSpec {
  label: string;
  available: boolean;
  inCatalog: boolean;
  inCurrentRun: boolean;
}

/**
 * Flatten catalog models (`codex` / `claude` / `agy`) and merge any extra candidates
 * present in the currently viewed benchmark run so historical runs remain selectable.
 */
export function buildBenchmarkCatalogOptions(
  catalog: BenchmarkCandidateCatalog | null | undefined,
  runCandidates: readonly BenchmarkCandidateSpec[] = [],
): BenchmarkCatalogOption[] {
  const byKey = new Map<string, BenchmarkCatalogOption>();
  const runKeySet = new Set(runCandidates.map((c) => c.key));

  if (catalog) {
    for (const tool of catalog.tools) {
      const available = Boolean(catalog.available[tool]);
      const models = catalog.models[tool] ?? [];
      const fallbackEfforts = catalog.efforts[tool] ?? [];
      if (models.length === 0) {
        const efforts = fallbackEfforts.length ? fallbackEfforts : [""];
        for (const effort of efforts) {
          const key = buildCandidateKey(tool, "", effort, false);
          if (byKey.has(key)) continue;
          byKey.set(key, {
            key,
            tool,
            model: "",
            effort,
            ultracode: false,
            label: formatCandidateLabel({ tool, model: "", effort }),
            available,
            inCatalog: true,
            inCurrentRun: runKeySet.has(key),
          });
        }
        continue;
      }
      for (const m of models) {
        const efforts = m.efforts?.length ? m.efforts : fallbackEfforts.length ? fallbackEfforts : [""];
        for (const effort of efforts) {
          const key = buildCandidateKey(tool, m.id, effort, false);
          if (byKey.has(key)) continue;
          byKey.set(key, {
            key,
            tool,
            model: m.id,
            effort,
            ultracode: false,
            label: formatCandidateLabel({ tool, model: m.id, effort }),
            available,
            inCatalog: true,
            inCurrentRun: runKeySet.has(key),
          });
        }
      }
    }
  }

  for (const rc of runCandidates) {
    const existing = byKey.get(rc.key);
    if (existing) {
      existing.inCurrentRun = true;
      continue;
    }
    byKey.set(rc.key, {
      ...rc,
      label: formatCandidateLabel(rc),
      available: catalog ? Boolean(catalog.available[rc.tool]) : true,
      inCatalog: false,
      inCurrentRun: true,
    });
  }

  return [...byKey.values()];
}

export type MetricHighlightSpec<T> = {
  id: string;
  direction: "higher" | "lower";
  getValue: (row: T) => number | null | undefined;
};

/**
 * Return the winning row keys for each metric column when at least 2 rows have numeric values.
 */
export function findBestMetricKeys<T extends { key: string }>(
  rows: readonly T[],
  specs: readonly MetricHighlightSpec<T>[],
): Record<string, Set<string>> {
  const out: Record<string, Set<string>> = {};
  for (const spec of specs) {
    const entries: Array<{ key: string; val: number }> = [];
    for (const row of rows) {
      const val = spec.getValue(row);
      if (typeof val === "number" && Number.isFinite(val)) {
        entries.push({ key: row.key, val });
      }
    }
    if (entries.length < 2) {
      out[spec.id] = new Set();
      continue;
    }
    const target = spec.direction === "higher"
      ? Math.max(...entries.map((e) => e.val))
      : Math.min(...entries.map((e) => e.val));
    out[spec.id] = new Set(entries.filter((e) => e.val === target).map((e) => e.key));
  }
  return out;
}

export function sortByMetric<T>(
  rows: readonly T[],
  getValue: (row: T) => number | string | null | undefined,
  direction: "asc" | "desc",
): T[] {
  const copy = [...rows];
  copy.sort((a, b) => {
    const va = getValue(a);
    const vb = getValue(b);
    const aEmpty = va === null || va === undefined || (typeof va === "number" && !Number.isFinite(va));
    const bEmpty = vb === null || vb === undefined || (typeof vb === "number" && !Number.isFinite(vb));
    if (aEmpty && bEmpty) return 0;
    if (aEmpty) return 1;
    if (bEmpty) return -1;
    if (typeof va === "number" && typeof vb === "number") {
      return direction === "asc" ? va - vb : vb - va;
    }
    const cmp = String(va).localeCompare(String(vb));
    return direction === "asc" ? cmp : -cmp;
  });
  return copy;
}

// ---------------------------------------------------------------------------
// Inline SVG Chart Geometry Helpers
// ---------------------------------------------------------------------------

export function radarAxisAngles(count: number): number[] {
  if (count <= 0) return [];
  const start = -Math.PI / 2;
  return Array.from({ length: count }, (_, i) => start + (i * Math.PI * 2) / count);
}

export function radarPoint(
  angleRad: number,
  value0to100: number,
  cx: number,
  cy: number,
  radius: number,
): { x: number; y: number } {
  const ratio = clamp100(value0to100) / 100;
  return {
    x: round1(cx + Math.cos(angleRad) * radius * ratio),
    y: round1(cy + Math.sin(angleRad) * radius * ratio),
  };
}

export function radarPolygonPoints(
  values: ReadonlyArray<number | null | undefined>,
  cx: number,
  cy: number,
  radius: number,
): string {
  const angles = radarAxisAngles(values.length);
  return angles
    .map((angle, i) => {
      const raw = values[i];
      const v = typeof raw === "number" && Number.isFinite(raw) ? raw : 0;
      const pt = radarPoint(angle, v, cx, cy, radius);
      return `${pt.x},${pt.y}`;
    })
    .join(" ");
}

export function radarGridPolygons(
  axisCount: number,
  levels: readonly number[],
  cx: number,
  cy: number,
  radius: number,
): string[] {
  const angles = radarAxisAngles(axisCount);
  return levels.map((level) =>
    angles
      .map((angle) => {
        const pt = radarPoint(angle, level, cx, cy, radius);
        return `${pt.x},${pt.y}`;
      })
      .join(" "),
  );
}

export interface ScatterInputPoint {
  key: string;
  label: string;
  tokens: number | null;
  quality: number | null;
  n: number;
  colorIndex: number;
}

interface ScatterNode {
  key: string;
  label: string;
  x: number;
  y: number;
  r: number;
  tokens: number;
  quality: number;
  n: number;
  colorIndex: number;
}

export interface ScatterLayout {
  plotX: number;
  plotY: number;
  plotW: number;
  plotH: number;
  minTokens: number;
  maxTokens: number;
  ticksX: Array<{ value: number; x: number }>;
  ticksY: Array<{ value: number; y: number }>;
  highEfficiencyZone: { x: number; y: number; width: number; height: number };
  nodes: ScatterNode[];
}

export function computeScatterLayout(
  points: readonly ScatterInputPoint[],
  opts: {
    width: number;
    height: number;
    padLeft?: number;
    padRight?: number;
    padTop?: number;
    padBottom?: number;
    bubbleSizing?: boolean;
  },
): ScatterLayout {
  const padLeft = opts.padLeft ?? 46;
  const padRight = opts.padRight ?? 26;
  const padTop = opts.padTop ?? 24;
  const padBottom = opts.padBottom ?? 38;
  const plotX = padLeft;
  const plotY = padTop;
  const plotW = Math.max(1, opts.width - padLeft - padRight);
  const plotH = Math.max(1, opts.height - padTop - padBottom);

  const valid = points.filter(
    (p): p is ScatterInputPoint & { tokens: number; quality: number } =>
      typeof p.tokens === "number" && Number.isFinite(p.tokens) && p.tokens >= 0 &&
      typeof p.quality === "number" && Number.isFinite(p.quality),
  );

  let minTokens = 0;
  let maxTokens = 1000;
  if (valid.length > 0) {
    const rawMin = Math.min(...valid.map((p) => p.tokens));
    const rawMax = Math.max(...valid.map((p) => p.tokens));
    if (rawMax === rawMin) {
      minTokens = Math.max(0, rawMin * 0.8);
      maxTokens = rawMax > 0 ? rawMax * 1.2 : 1000;
    } else {
      const span = rawMax - rawMin;
      minTokens = Math.max(0, rawMin - span * 0.12);
      maxTokens = rawMax + span * 0.12;
    }
  }
  const tokSpan = Math.max(1, maxTokens - minTokens);

  const maxN = Math.max(1, ...valid.map((p) => Math.max(0, p.n)));
  const minN = Math.max(0, Math.min(...valid.map((p) => Math.max(0, p.n))));

  const nodes: ScatterNode[] = valid.map((p) => {
    const x = plotX + ((p.tokens - minTokens) / tokSpan) * plotW;
    const y = plotY + plotH - (clamp100(p.quality) / 100) * plotH;
    let r = 8;
    if (opts.bubbleSizing) {
      if (maxN === minN) {
        r = 10;
      } else {
        const norm = (Math.sqrt(Math.max(0, p.n)) - Math.sqrt(minN)) /
          Math.max(1e-6, Math.sqrt(maxN) - Math.sqrt(minN));
        r = 6 + norm * 12;
      }
    }
    return {
      key: p.key,
      label: p.label,
      x: round1(x),
      y: round1(y),
      r: round1(r),
      tokens: p.tokens,
      quality: p.quality,
      n: p.n,
      colorIndex: p.colorIndex,
    };
  });

  const ticksX = [0, 0.25, 0.5, 0.75, 1].map((t) => ({
    value: minTokens + tokSpan * t,
    x: round1(plotX + plotW * t),
  }));
  const ticksY = [0, 25, 50, 75, 100].map((v) => ({
    value: v,
    y: round1(plotY + plotH - (v / 100) * plotH),
  }));

  // Top-left quadrant represents high quality at low token cost.
  const highEfficiencyZone = {
    x: plotX,
    y: plotY,
    width: round1(plotW * 0.45),
    height: round1(plotH * 0.45),
  };

  return {
    plotX,
    plotY,
    plotW,
    plotH,
    minTokens,
    maxTokens,
    ticksX,
    ticksY,
    highEfficiencyZone,
    nodes,
  };
}

interface GroupedBarItem {
  groupKey: string;
  groupLabel: string;
  bars: Array<{
    seriesKey: string;
    x: number;
    y: number;
    width: number;
    height: number;
    value: number | null;
    colorIndex: number;
  }>;
  centerX: number;
}

export interface GroupedBarLayout {
  plotX: number;
  plotY: number;
  plotW: number;
  plotH: number;
  ticksY: Array<{ value: number; y: number }>;
  groups: GroupedBarItem[];
}

export function computeGroupedBarLayout(
  groups: ReadonlyArray<{
    key: string;
    label: string;
    values: ReadonlyArray<{ seriesKey: string; value: number | null; colorIndex: number }>;
  }>,
  opts: {
    width: number;
    height: number;
    padLeft?: number;
    padRight?: number;
    padTop?: number;
    padBottom?: number;
  },
): GroupedBarLayout {
  const padLeft = opts.padLeft ?? 38;
  const padRight = opts.padRight ?? 14;
  const padTop = opts.padTop ?? 14;
  const padBottom = opts.padBottom ?? 36;
  const plotX = padLeft;
  const plotY = padTop;
  const plotW = Math.max(1, opts.width - padLeft - padRight);
  const plotH = Math.max(1, opts.height - padTop - padBottom);

  const ticksY = [0, 25, 50, 75, 100].map((v) => ({
    value: v,
    y: round1(plotY + plotH - (v / 100) * plotH),
  }));

  if (!groups.length) {
    return { plotX, plotY, plotW, plotH, ticksY, groups: [] };
  }

  const slotW = plotW / groups.length;
  const groupInnerW = slotW * 0.76;
  const groupOffsetX = (slotW - groupInnerW) / 2;

  const laidOut: GroupedBarItem[] = groups.map((g, gi) => {
    const gx = plotX + gi * slotW + groupOffsetX;
    const count = Math.max(1, g.values.length);
    const barGap = count > 4 ? 2 : 3;
    const rawBarW = (groupInnerW - barGap * (count - 1)) / count;
    const barW = Math.max(4, Math.min(28, rawBarW));
    const totalW = barW * count + barGap * (count - 1);
    const startX = gx + (groupInnerW - totalW) / 2;

    const bars = g.values.map((v, bi) => {
      const numericVal = typeof v.value === "number" && Number.isFinite(v.value) ? v.value : null;
      const clamped = numericVal !== null ? clamp100(numericVal) : 0;
      const h = (clamped / 100) * plotH;
      return {
        seriesKey: v.seriesKey,
        x: round1(startX + bi * (barW + barGap)),
        y: round1(plotY + plotH - h),
        width: round1(barW),
        height: round1(h),
        value: numericVal,
        colorIndex: v.colorIndex,
      };
    });

    return {
      groupKey: g.key,
      groupLabel: g.label,
      bars,
      centerX: round1(plotX + gi * slotW + slotW / 2),
    };
  });

  return { plotX, plotY, plotW, plotH, ticksY, groups: laidOut };
}
