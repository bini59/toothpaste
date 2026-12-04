import { stackedShares, stackedTotal } from "./chartHelpers.ts";

type Metric = { value: number | null; n: number };
export type CiStats = { mean: number | null; p50: number | null; p75: number | null; p99: number | null; n: number };
export type CiWorkflow = CiStats & { repo: string; workflow: string; kinds: ("ci" | "cd")[]; queue?: CiStats };
// GitHub Actions times in minutes. status is "ok", or why the values are empty
// ("pending" before the first collection, "not_connected" without GitHub, "no_repos" without a repo with a GitHub
// slug, "api" when every repo failed); failed = repos whose last GitHub call failed while others worked.
export type CiPeriod = { status: string; message: string | null; failed?: string[]; measures: Record<string, CiStats>; workflows: CiWorkflow[] };
type Counts = {
  token_sources: string[]; token_runs: number; linked_runs: number; execution_count: number; work_execution_count: number;
};
export type AgentTool = "codex" | "claude" | "agy";
export type Period = Counts & {
  start: string; end: string; observed_until: string | null;
  values: Record<string, Metric>; tools: Record<AgentTool, Counts>; ci?: CiPeriod;
};
export type Granularity = "week" | "day";
export const granularities = [
  { key: "week", label: "주별" },
  { key: "day", label: "일별" },
] as const;
export type Marker = { id: number; at: string; label: string; kind: "version" | "manual" };
export type Report = {
  granularity?: Granularity; period: Period; buckets?: Period[]; weeks?: Period[]; markers: Marker[];
  pending: number; initialized: boolean;
  comparison: { before: Period; after: Period; complete: boolean } | null;
};
export function reportBuckets(report: Report): Period[] {
  return report.buckets ?? report.weeks ?? [];
}

export type Unit = "percent" | "tokens" | "hours" | "minutes" | "seconds" | "queue_minutes" | "rounds" | "calls" | "count";
// `metric` is the report key without the tool suffix; `key` is the value to read (`<metric>_<tool>` for one tool).
// `totalOnly` metrics come from events not tied to a run, so the report has no per-tool values for them.
// `spread` names an active-time metric reported as `<spread>_mean|p50|p75|p99` (plus `_<tool>` for one tool).
// `short` is the name for the narrow comparison table, keeping the part that tells similar rows apart.
// `better` marks whether a higher ("up") or lower ("down") value is an improvement for week-over-week Δ badges.
export type Series = {
  key: string; metric?: string; tool?: AgentTool; label: string; short?: string; unit: Unit; sample: string; totalOnly?: boolean;
  color?: number; spread?: string; better?: "up" | "down";
};
// stacked: bars whose series add up (실행 + 검증 = 전체 토큰). The comparison view splits them into per-tool lines.
// spread: active-time chart whose 4 series correspond to `stats` (평균, p50, p75, p99) so the UI can switch between them.
// scoped: multi-series chart whose series labels are scopes (실행당/티켓당 등) that belong under the chart title in tables.
export type Chart = { title: string; series: Series[]; stacked?: boolean; stackedArea?: boolean; spread?: string; scoped?: boolean };
export const production: Series[] = [
  { key: "intervention_free", label: "무개입 프로덕션 도달률", unit: "percent", sample: "티켓", better: "up" },
  { key: "tokens_per_ticket", label: "프로덕션 티켓당 토큰 (캐시 제외)", short: "티켓당 토큰 (캐시 제외)", unit: "tokens", sample: "티켓", better: "down" },
  { key: "work_minutes_ticket_mean", label: "티켓당 실질 작업 시간", unit: "minutes", sample: "티켓", spread: "work_minutes_ticket", better: "down" },
  { key: "review_minutes_ticket_mean", label: "티켓당 실질 리뷰 시간", unit: "minutes", sample: "티켓", spread: "review_minutes_ticket", better: "down" },
  { key: "work_minutes_run_mean", label: "작업 실행 한 번 시간", unit: "minutes", sample: "작업 실행", spread: "work_minutes_run", better: "down" },
  { key: "review_minutes_run_mean", label: "리뷰 한 번 시간", unit: "minutes", sample: "리뷰", spread: "review_minutes_run", better: "down" },
];
export type OverviewScope = "ticket" | "run";
export type OverviewCard = {
  id: string; label: string; shortLabel: string; series: Series; runSeries?: Series;
};
/** The 4 unified KPI+chart cards on the overview screen; active-time cards toggle between 티켓당 and 실행 1회당. */
export const overviewCards: OverviewCard[] = [
  { id: "intervention_free", label: "무개입 프로덕션 도달률", shortLabel: "도달률", series: production[0] },
  { id: "tokens_per_ticket", label: "프로덕션 티켓당 토큰 (캐시 제외)", shortLabel: "토큰", series: production[1] },
  { id: "work_minutes", label: "실질 작업 시간", shortLabel: "작업 시간", series: production[2], runSeries: production[4] },
  { id: "review_minutes", label: "실질 리뷰 시간", shortLabel: "리뷰 시간", series: production[3], runSeries: production[5] },
];
export function overviewSeriesFor(card: OverviewCard, scope: OverviewScope): Series {
  return scope === "run" && card.runSeries ? card.runSeries : card.series;
}
export const cacheRead: Series = {
  key: "cache_read_per_ticket", label: "프로덕션 티켓당 캐시 읽기 토큰", short: "티켓당 캐시 읽기", unit: "tokens", sample: "티켓",
};
export const stats = [["mean", "평균"], ["p50", "p50"], ["p75", "p75"], ["p99", "p99"]] as const;
function spreadSeries(key: string, sample: string, unit: Unit = "minutes", totalOnly = false, short?: string): Series[] {
  return stats.map(([stat, label]) => ({
    key: `${key}_${stat}`, label, unit, sample,
    ...(totalOnly ? { totalOnly } : {}),
    ...(short ? { short } : {}),
  }));
}
export type WaitMetric = {
  key: string; label: string; short: string; sample: string; totalOnly?: boolean; better?: "down";
};
export const waitMetrics: WaitMetric[] = [
  { key: "wait_total", label: "비프롬프트 대기시간 합계 (티켓당)", short: "티켓당 대기 합계", sample: "티켓", better: "down" },
  { key: "wait_dispatch", label: "대기: 큐/배정 → 작업 착수", short: "큐 → 착수 대기", sample: "투입", better: "down" },
  { key: "wait_review_start", label: "대기: 작업 완료 → 체크·리뷰 시작", short: "완료 → 리뷰 대기", sample: "전이", better: "down" },
  { key: "wait_rework", label: "대기: 리뷰 → 재작업 착수", short: "리뷰 → 재작업 대기", sample: "재작업", better: "down" },
  { key: "wait_merge", label: "대기: 승인 요청 → staging 머지", short: "승인 → 머지 대기", sample: "머지", better: "down" },
  { key: "wait_deploy", label: "대기: 배포 요청 → 머지·반영", short: "배포 → 반영 대기", sample: "배포", totalOnly: true, better: "down" },
];
export const waitShareSegments: { key: string; label: string }[] = [
  { key: "wait_share_dispatch_mean", label: "큐 → 착수" },
  { key: "wait_share_review_start_mean", label: "완료 → 리뷰" },
  { key: "wait_share_rework_mean", label: "리뷰 → 재작업" },
  { key: "wait_share_merge_mean", label: "승인 → 머지" },
  { key: "wait_share_deploy_mean", label: "배포 → 반영" },
];
export const waitTotalSeries: Series = {
  key: "wait_total_mean",
  label: "티켓당 대기 합계",
  unit: "seconds",
  sample: "티켓",
  spread: "wait_total",
  better: "down",
};
const targets = ["milestone", "staging", "main", "기타"];
function durationSeries(key: string): Series[] {
  return targets.map((label, i) => ({
    key: `${key}_${i === 3 ? "other" : label}`, label, unit: "hours", sample: "PR",
  }));
}
// The cache-excluded ticket tokens split into 실행 (work sessions) and 검증 (AI review), shown after the token charts.
const tokenSplitCharts: Chart[] = [
  { title: "실행/검증 토큰", stacked: true, series: [
    { key: "work_tokens", label: "실행 토큰", unit: "tokens", sample: "티켓", color: 0 },
    { key: "review_tokens", label: "검증 토큰", unit: "tokens", sample: "티켓", color: 1 },
  ] },
  { title: "검증 토큰 비율", series: [{ key: "review_token_share", label: "검증 토큰 비율", unit: "percent", sample: "티켓" }] },
  { title: "티켓당 실행/검증 토큰", stacked: true, series: [
    { key: "work_tokens_per_ticket", label: "티켓당 실행 토큰", unit: "tokens", sample: "티켓", color: 0 },
    { key: "review_tokens_per_ticket", label: "티켓당 검증 토큰", unit: "tokens", sample: "티켓", color: 1 },
  ] },
];
export const charts: Chart[] = [
  ...production.flatMap((metric) => [
    { title: metric.label, series: metric.spread ? spreadSeries(metric.spread, metric.sample) : [metric],
      ...(metric.spread ? { spread: metric.spread } : {}) },
    // A separate chart next to the tokens: cache reads are 20~40x the cache-excluded tokens and would flatten that line.
    ...(metric.key === "tokens_per_ticket" ? [{ title: cacheRead.label, series: [cacheRead] }, ...tokenSplitCharts] : []),
  ]),
  { title: "첫 AI 리뷰 승인율", series: [{ key: "first_review_approval", label: "첫 AI 리뷰 승인율", unit: "percent", sample: "PR" }] },
  { title: "PR당 평균 수정 라운드", series: [{ key: "rework_rounds", label: "PR당 평균 수정 라운드", unit: "rounds", sample: "PR" }] },
  { title: "PR 생성 → 머지 중앙값", series: durationSeries("pr_to_merge") },
  { title: "머지 → 프로덕션 중앙값", series: durationSeries("merge_to_prod") },
  { title: "에이전트 실행당 도구 호출", series: [{ key: "tools_per_run", label: "에이전트 실행당 도구 호출", unit: "calls", sample: "실행" }] },
  { title: "반복 패턴", series: [
    { key: "help_calls", label: "도움말 재조회", unit: "count", sample: "실행" },
    { key: "dev_calls", label: "dev 서버 직접 실행·재시작", unit: "count", sample: "실행" },
    { key: "wait_calls", label: "대기 루프", unit: "count", sample: "실행" },
  ] },
  { title: "하위 에이전트 요청 횟수", scoped: true, series: [
    { key: "subagent_calls_per_run", label: "실행당", short: "하위 요청 횟수", unit: "calls", sample: "실행" },
    { key: "subagent_calls_per_ticket", label: "티켓당", short: "하위 요청 횟수", unit: "calls", sample: "티켓" },
  ] },
  { title: "하위 에이전트 사용 비율", scoped: true, series: [
    { key: "subagent_run_rate", label: "실행", short: "하위 사용 비율", unit: "percent", sample: "실행" },
    { key: "subagent_ticket_rate", label: "티켓", short: "하위 사용 비율", unit: "percent", sample: "티켓" },
  ] },
  { title: "하위 에이전트 토큰 사용률", series: [
    { key: "subagent_token_share", label: "하위 에이전트 토큰 사용률", short: "하위 토큰 사용률", unit: "percent", sample: "실행" },
  ] },
  ...waitMetrics.map((m) => ({
    title: m.label, spread: m.key,
    series: spreadSeries(m.key, m.sample, "seconds", !!m.totalOnly, m.short),
  })),
  { title: "티켓당 CI 시간", series: [{ key: "ci_per_ticket", label: "티켓당 CI 시간", unit: "minutes", sample: "티켓" }] },
  { title: "티켓당 CI 대기열 시간", series: [{ key: "ci_queue_per_ticket", label: "티켓당 CI 대기열 시간", short: "티켓당 CI 대기열", unit: "queue_minutes", sample: "티켓", better: "down" }] },
  { title: "티켓당 CI 실행 횟수", series: [{ key: "ci_runs_per_ticket", label: "티켓당 CI 실행 횟수", unit: "rounds", sample: "티켓" }] },
  { title: "릴리스 PR당 CD 시간", series: [{ key: "cd_per_release", label: "릴리스 PR당 CD 시간", unit: "minutes", sample: "릴리스 PR", totalOnly: true }] },
  { title: "릴리스 PR당 CD 대기열 시간", series: [{ key: "cd_queue_per_release", label: "릴리스 PR당 CD 대기열 시간", short: "릴리스 CD 대기열", unit: "queue_minutes", sample: "릴리스 PR", totalOnly: true, better: "down" }] },
  { title: "안정성", series: [
    { key: "errors", label: "고유 오류", unit: "count", sample: "오류 이벤트", totalOnly: true },
    { key: "missing_ws_set", label: "ws-set 없이 종료 (확인된 건수)", unit: "count", sample: "" },
    { key: "conflict_rework", label: "충돌 수정 실행", unit: "count", sample: "", totalOnly: true },
  ] },
];

export const views = [
  { key: "all", label: "전체" }, { key: "codex", label: "Codex" }, { key: "claude", label: "Claude" },
  { key: "agy", label: "Antigravity" }, { key: "compare", label: "비교" },
] as const;
export type View = (typeof views)[number]["key"];
const agentTools: { tool: AgentTool; label: string }[] = [
  { tool: "codex", label: "Codex" }, { tool: "claude", label: "Claude" }, { tool: "agy", label: "Antigravity" },
];
const toolLabels: Record<string, string> = Object.fromEntries(agentTools.map(({ tool, label }) => [tool, label]));

function scoped(series: Series, tool: AgentTool, label = series.label): Series {
  return { ...series, key: `${series.key}_${tool}`, metric: series.key, tool, label };
}

/** The series to show for one metric: itself, one tool's values, or all agent tools side by side.
 * Metrics without per-tool values keep their total, marked as such, in every view. */
export function seriesFor(series: Series, view: View): Series[] {
  if (view === "all") return [series];
  if (series.totalOnly) return [{ ...series, label: `${series.label} (전체만)` }];
  if (view !== "compare") return [scoped(series, view)];
  return agentTools.map(({ tool, label }) => scoped(series, tool, label));
}

/** Charts for a view. The comparison splits multi-line charts so every chart has one line per agent tool
 * (or the total alone for a metric without per-tool values). */
export function chartsFor(view: View): Chart[] {
  if (view !== "compare") return charts.map((chart) => ({ ...chart, series: chart.series.flatMap((s) => seriesFor(s, view)) }));
  return charts.flatMap((chart) => chart.series.map((s) => {
    const series = seriesFor(s, view);
    // A total-only metric shows one line, whose legend name the chart hides, so its title carries the scope.
    const name = s.totalOnly ? series[0].label : s.label;
    return { title: chart.series.length > 1 ? `${chart.title} · ${name}` : s.totalOnly ? `${chart.title} (전체만)` : chart.title, series };
  }));
}

/** The overview charts of each production metric: one chart for rate/tokens, and four single-statistic charts
 * (평균, p50, p75, p99, in that order) for every active-time metric in every view so p99 never squishes lower stats. */
export function overviewChartsFor(view: View): Chart[][] {
  const all = chartsFor(view);
  return production.map((base) => {
    const matched = all.filter((chart) => chart.title === base.label || chart.title.startsWith(`${base.label} · `));
    if (view !== "compare" && base.spread && matched.length === 1) {
      return matched[0].series.map((s) => ({ title: `${base.label} · ${s.label}`, series: [s], spread: base.spread }));
    }
    return matched;
  });
}

/** Overview chart for non-prompt system wait time: 5-segment stacked area for one scope, or per-tool total lines in compare view. */
export function waitOverviewChartFor(view: View): Chart {
  if (view === "compare") {
    return { title: "비프롬프트 시스템 대기시간 · 평균", series: seriesFor(waitTotalSeries, view) };
  }
  return {
    title: "비프롬프트 시스템 대기시간 · 평균",
    stackedArea: true,
    series: waitShareSegments.map(({ key, label }) => {
      const base: Series = { key, label, unit: "seconds", sample: "티켓", better: "down" };
      return view === "all" ? base : scoped(base, view);
    }),
  };
}

/** Build MetricChart points for the overview non-prompt system wait chart. */
export function waitOverviewPoints(chart: Chart, buckets: Period[], granularity: Granularity = "week") {
  return buckets.map((bucket) => {
    const values = chart.series.map((s) => bucket.values[s.key]?.value ?? null);
    const base = {
      at: (Date.parse(bucket.start) + Date.parse(bucket.observed_until ?? bucket.end)) / 2,
      tick: day(bucket.start),
      label: bucketLabel(bucket, granularity),
      values,
    };
    if (chart.stackedArea) {
      const totalVal = stackedTotal(values);
      return {
        ...base,
        total: { label: "합계", value: display(totalVal, "seconds") },
        notes: stackedShares(values).map((share) => (share === null ? "" : display(share, "percent"))),
        footnote: sample(bucket, chart.series[0]),
      };
    }
    return {
      ...base,
      notes: chart.series.map((s) => sample(bucket, s)),
    };
  });
}

/** Pick one statistic (0 = 평균, 1 = p50, 2 = p75, 3 = p99) out of a spread chart so p99 does not compress the y-axis. */
export function selectSpreadStat(chart: Chart, statIndex: number): Chart {
  if (!chart.spread || chart.series.length <= 1) return chart;
  const index = Math.max(0, Math.min(statIndex, chart.series.length - 1));
  const chosen = chart.series[index];
  return { title: `${chart.title} · ${chosen.label}`, series: [chosen], spread: chart.spread };
}

/** The p50 · p75 · p99 line under an active-time mean, for the series' tool. */
export function spreadLine(period: Period, series: Series) {
  if (!series.spread) return null;
  const suffix = series.tool ? `_${series.tool}` : "";
  return stats.slice(1).map(([stat, label]) => `${label} ${display(period.values[`${series.spread}_${stat}${suffix}`]?.value ?? null, series.unit)}`).join(" · ");
}

/** All four spread statistics (평균 · p50 · p75 · p99) for one period, shown in a chart's week footnote. */
export function spreadSummary(period: Period, spread: string, tool?: AgentTool, unit: Unit = "minutes") {
  const suffix = tool ? `_${tool}` : "";
  return stats.map(([stat, label]) => `${label} ${display(period.values[`${spread}_${stat}${suffix}`]?.value ?? null, unit)}`).join(" · ");
}

/** Rows of the marker comparison table, one per metric; in the comparison view a row holds all agent-tool series. */
export function comparisonRowsFor(view: View) {
  return charts.flatMap((chart) => chart.series.map((base) => {
    const line = chart.series.length > 1
      && (base.unit === "hours" || base.unit === "minutes" || base.unit === "seconds" || base.unit === "queue_minutes" || !!chart.scoped);
    return {
      key: base.key, series: seriesFor(base, view),
      label: line ? `${chart.title} · ${base.label}`
        : base.totalOnly && view !== "all" ? `${base.label} (전체만)` : base.label,
      /** Shown on its own line next to the name, so a narrow table never cuts it off. */
      scope: base.totalOnly && view !== "all" ? "전체만" : null,
      /** A duration line (평균, p50, milestone…) goes under the chart title on its own line, so a narrow table shows it. */
      name: line ? chart.title : base.label,
      detail: line ? base.label : null,
      /** The name in the narrow table column (up to two lines). */
      short: base.short ?? (line ? chart.title : base.label),
    };
  }));
}

const number = new Intl.NumberFormat("ko", { maximumFractionDigits: 1 });
const axisNumber = new Intl.NumberFormat("ko", { maximumFractionDigits: 3 });
export const integer = new Intl.NumberFormat("ko", { maximumFractionDigits: 0 });
const compact = new Intl.NumberFormat("ko", { notation: "compact", maximumFractionDigits: 1 });
const shortDate = new Intl.DateTimeFormat("ko", { month: "numeric", day: "numeric", timeZone: "UTC" });
export const markerDate = new Intl.DateTimeFormat("ko", {
  year: "numeric", month: "short", day: "numeric", hour: "2-digit", minute: "2-digit", timeZone: "UTC",
});
export const day = (s: string) => shortDate.format(new Date(s));
export function markerLabel(marker: Marker) {
  return `${marker.kind === "version" ? "버전" : "수동"} · ${marker.label} · ${markerDate.format(new Date(marker.at))} UTC`;
}

export function display(value: number | null, unit: Unit, axis = false) {
  if (value === null) return "—";
  const format = axis ? axisNumber : number;
  if (unit === "percent") return `${format.format(value * 100)}%`;
  if (unit === "hours") return `${format.format(value)}시간`;
  if (unit === "minutes") return `${format.format(value)}분`;
  if (unit === "seconds") {
    if (value < 60) return `${format.format(value)}초`;
    if (value < 3600) return `${format.format(value / 60)}분`;
    return `${format.format(value / 3600)}시간`;
  }
  if (unit === "queue_minutes") {
    if (value === 0) return "0초";
    if (value < 1) return `${format.format(value * 60)}초`;
    if (value < 60) return `${format.format(value)}분`;
    return `${format.format(value / 60)}시간`;
  }
  if (unit === "tokens") return (axis ? compact : integer).format(value);
  return format.format(value);
}

function tokenScope({ token_sources: sources }: Counts) {
  if (!sources.length) return "";
  const names = sources.map((s) => toolLabels[s] ?? s);
  return names.length === 1 ? `${names[0]}만` : names.join(" · ");
}

/** Sample counts of the period for the series' tool (the whole period without one). */
export function counts(period: Period, series: Series): Counts {
  return series.tool ? period.tools[series.tool] : period;
}

/** 실행/검증 metrics: only tickets whose every linked run has readable usage count, so n can be below the cohort. */
const splitMetrics = new Set(["work_tokens", "review_tokens", "work_tokens_per_ticket", "review_tokens_per_ticket",
  "review_token_share"]);
const cohort = (period: Period, tool?: AgentTool) => period.values[tool ? `intervention_free_${tool}` : "intervention_free"]?.n ?? 0;

/** A 실행/검증 value counted over part of the cohort (tickets without one stage's usage drop out), so it is not the
 * period's total and needs a visible mark wherever the value is shown. */
export function partialSplit(period: Period, series: Series) {
  const value = period.values[series.key];
  return splitMetrics.has(series.metric ?? series.key) && value?.value != null && value.n < cohort(period, series.tool);
}

export function sample(period: Period, series: Series) {
  const n = period.values[series.key]?.n ?? 0;
  const metric = series.metric ?? series.key;
  const scope = counts(period, series);
  if (series.unit === "tokens" || splitMetrics.has(metric)) {
    const tickets = cohort(period, series.tool);
    // A split sum or ratio over part of the tickets is not the week's total (단계별 기록이 없는 티켓은 빠짐).
    const partial = partialSplit(period, series) ? " · 부분 집계" : "";
    return `티켓 ${n}/${tickets}개${partial}${tokenScope(scope) ? ` · ${tokenScope(scope)}` : ""}`;
  }
  if (metric === "missing_ws_set" && period.observed_until) {
    return `ws-set 직접 추적 ${integer.format(n)}/${integer.format(scope.work_execution_count)}개`;
  }
  if (series.sample === "실행") return `실행 ${integer.format(n)}/${integer.format(scope.execution_count)}개`;
  if (!series.sample && period.observed_until) {
    const observed = (Date.parse(period.observed_until) - Date.parse(period.start)) / 86_400_000;
    return `관측 ${observed < 0.1 ? "0.1일 미만" : `${number.format(observed)}일`}`;
  }
  return series.sample ? `${series.sample} ${integer.format(n)}개` : "";
}

/** "실행 70% · 검증 30%" for one period (one tool's tickets with `tool`), or "" without readable tokens. */
export function tokenSplit(period: Period, tool?: AgentTool) {
  const suffix = tool ? `_${tool}` : "";
  const work = period.values[`work_tokens${suffix}`], review = period.values[`review_tokens${suffix}`];
  const total = (work?.value ?? 0) + (review?.value ?? 0);
  if (!total) return "";
  const tickets = cohort(period, tool);
  const partial = work.n < tickets ? ` · 티켓 ${work.n}/${tickets}개 기준` : "";
  return `실행 ${display(work.value! / total, "percent")} · 검증 ${display(review.value! / total, "percent")}${partial}`;
}

export const dateRange = (start: string, end: string) => `${start.slice(0, 10)} ~ ${end.slice(0, 10)} UTC`;
export const isPartial = (period: Period) => period.observed_until !== null && period.observed_until < period.end;

export function bucketLabel(bucket: Period, granularity: Granularity = "week"): string {
  const base = granularity === "day" ? `${bucket.start.slice(0, 10)} UTC` : dateRange(bucket.start, bucket.end);
  return `${base}${isPartial(bucket) ? " · 관측 중" : ""}`;
}

export function periodSummaryText(granularity: Granularity, range: number, period?: Period | null): string {
  if (granularity === "day") {
    if (period) {
      return range === 30
        ? `최근 30일 (일 단위) · ${dateRange(period.start, period.end)}`
        : `최근 ${range}일 차트 · 요약 30일 · ${dateRange(period.start, period.end)}`;
    }
    return range === 30 ? "최근 30일 · UTC 일 단위" : `최근 ${range}일 차트 · 요약 30일 · UTC 일 단위`;
  }
  if (period) {
    return range === 12
      ? `최근 12주 (월요일 시작) · ${dateRange(period.start, period.end)}`
      : `최근 ${range}주 차트 · 요약 12주 · ${dateRange(period.start, period.end)}`;
  }
  return range === 12 ? "최근 12주 · UTC 월요일 시작" : `최근 ${range}주 차트 · 요약 12주 · UTC 월요일 시작`;
}

export const weekRanges = [4, 8, 12] as const;
export type WeekRange = (typeof weekRanges)[number];
export const dayRanges = [7, 14, 30] as const;
export type DayRange = (typeof dayRanges)[number];
export type PeriodRange = WeekRange | DayRange;

export function rangesFor(granularity: Granularity): readonly number[] {
  return granularity === "day" ? dayRanges : weekRanges;
}

/** True when a bucket has at least one recorded sample or execution (ignoring zero-sample event metrics like errors). */
export function hasBucketData(bucket: Period): boolean {
  return bucket.execution_count > 0 || Object.values(bucket.values).some((m) => m.n > 0);
}
export const hasWeekData = hasBucketData;

/** Pick the smallest range window that covers every bucket with data, so short histories are not pushed to the right. */
export function defaultPeriodRange(buckets: Period[], granularity: Granularity = "week"): PeriodRange {
  const ranges = rangesFor(granularity);
  const first = buckets.findIndex(hasBucketData);
  if (first === -1) return ranges[0] as PeriodRange;
  const span = buckets.length - first;
  return (ranges.find((range) => span <= range) ?? ranges[ranges.length - 1]) as PeriodRange;
}

export function defaultWeekRange(weeks: Period[]): WeekRange {
  return defaultPeriodRange(weeks, "week") as WeekRange;
}

export function sliceBuckets(buckets: Period[], range: number): Period[] {
  return buckets.slice(-range);
}
export const sliceWeeks = sliceBuckets;

export type DeltaTone = "success" | "danger" | "draft";
export type PeriodDelta = { text: string; tone: DeltaTone; title: string; ariaLabel: string };
export type WeekDelta = PeriodDelta;

/** Period-over-period change between the last two completed buckets (skipping an in-progress current bucket). */
export function periodDelta(buckets: Period[], series: Series, granularity: Granularity = "week"): PeriodDelta | null {
  const completed = buckets.filter((b) => !isPartial(b) && b.observed_until !== null);
  if (completed.length < 2) return null;
  const prev = completed[completed.length - 2];
  const curr = completed[completed.length - 1];
  const prevVal = prev.values[series.key]?.value ?? null;
  const currVal = curr.values[series.key]?.value ?? null;
  if (prevVal === null || currVal === null) return null;

  let rounded: number;
  let suffix: string;
  if (series.unit === "percent") {
    rounded = Math.round((currVal - prevVal) * 1000) / 10;
    suffix = "%p";
  } else {
    if (prevVal === 0) {
      if (currVal !== 0) return null;
      rounded = 0;
    } else {
      rounded = Math.round(((currVal - prevVal) / prevVal) * 1000) / 10;
    }
    suffix = "%";
  }
  const direction = rounded > 0 ? 1 : rounded < 0 ? -1 : 0;
  const text = direction === 0 ? `0${suffix}` : `${direction > 0 ? "+" : "-"}${number.format(Math.abs(rounded))}${suffix}`;
  let tone: DeltaTone = "draft";
  if (direction !== 0 && series.better) {
    const improved = (series.better === "up" && direction > 0) || (series.better === "down" && direction < 0);
    tone = improved ? "success" : "danger";
  }
  const basis = granularity === "day" ? "직전 완료 일 대비" : "직전 완료 주 대비";
  const title = granularity === "day"
    ? `${basis} (${day(prev.start)} → ${day(curr.start)})`
    : `${basis} (${day(prev.start)} 주 → ${day(curr.start)} 주)`;
  return { text, tone, title, ariaLabel: `${basis} ${text}` };
}

export function weekDelta(weeks: Period[], series: Series): WeekDelta | null {
  return periodDelta(weeks, series, "week");
}
