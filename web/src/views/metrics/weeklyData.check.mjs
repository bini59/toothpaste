import assert from "node:assert/strict";
import {
  charts, chartsFor, comparisonRowsFor, overviewCards, overviewChartsFor, overviewSeriesFor, partialSplit, production, sample,
  seriesFor, spreadLine, tokenSplit,
} from "./weeklyData.ts";

const keys = (list) => list.map((chart) => chart.series.map((s) => s.key));
assert.deepEqual(keys(chartsFor("all")), keys(charts));
assert.deepEqual(chartsFor("codex")[0].series.map((s) => s.key), ["intervention_free_codex"]);
const byTitle = (list, title) => list.find((chart) => chart.title === title);
assert.deepEqual(byTitle(chartsFor("claude"), "PR 생성 → 머지 중앙값").series.map((s) => s.key),
  ["pr_to_merge_milestone_claude", "pr_to_merge_staging_claude", "pr_to_merge_main_claude", "pr_to_merge_other_claude"]);

// The comparison gives every chart exactly a Codex and a Claude line, splitting multi-line charts; event metrics
// without per-tool values keep their total alone.
const compare = chartsFor("compare");
assert.equal(compare.length, charts.reduce((n, chart) => n + chart.series.length, 0));
for (const chart of compare) {
  if (["errors", "conflict_rework", "cd_per_release"].includes(chart.series[0].key)) {
    assert.deepEqual(chart.series.map((s) => [s.key, s.label]), [[chart.series[0].key, chart.series[0].label]]);
    assert.match(chart.series[0].label, /\(전체만\)$/);
    assert.match(chart.title, /\(전체만\)$/);
  } else assert.deepEqual(chart.series.map((s) => s.label), ["Codex", "Claude"]);
}
// CI per ticket follows the ticket's tool; CD per release PR has no tool.
assert.deepEqual(chartsFor("codex").flatMap((c) => c.series.map((s) => s.key)).filter((k) => /^(ci|cd)_/.test(k)),
  ["ci_per_ticket_codex", "ci_runs_per_ticket_codex", "cd_per_release"]);
assert.deepEqual(chartsFor("codex").at(-1).series.map((s) => s.key), ["errors", "missing_ws_set_codex", "conflict_rework"]);
assert.deepEqual(byTitle(compare, "PR 생성 → 머지 중앙값 · milestone").series.map((s) => s.key),
  ["pr_to_merge_milestone_codex", "pr_to_merge_milestone_claude"]);
// Active time splits into one chart per statistic; the overview keeps one chart per production metric (평균 for active time).
assert.deepEqual(byTitle(compare, "티켓당 실질 작업 시간 · p99").series.map((s) => s.key),
  ["work_minutes_ticket_p99_codex", "work_minutes_ticket_p99_claude"]);
assert.deepEqual(byTitle(chartsFor("codex"), "리뷰 한 번 시간").series.map((s) => s.key),
  ["review_minutes_run_mean_codex", "review_minutes_run_p50_codex", "review_minutes_run_p75_codex", "review_minutes_run_p99_codex"]);
for (const view of ["all", "codex", "claude", "compare"]) assert.equal(overviewChartsFor(view).length, production.length);
for (const view of ["all", "codex", "claude"]) assert.ok(overviewChartsFor(view).every((choices) => choices.length === 1));
// The overview comparison offers every statistic of an active-time metric as a Codex · Claude chart.
assert.deepEqual(overviewChartsFor("compare").map((choices) => choices.map((chart) => chart.title)), [
  ["무개입 프로덕션 도달률"], ["프로덕션 티켓당 토큰 (캐시 제외)"],
  ...["티켓당 실질 작업 시간", "티켓당 실질 리뷰 시간", "작업 실행 한 번 시간", "리뷰 한 번 시간"]
    .map((title) => ["평균", "p50", "p75", "p99"].map((stat) => `${title} · ${stat}`)),
]);
assert.deepEqual(overviewChartsFor("compare")[5][3].series.map((s) => [s.key, s.label]),
  [["review_minutes_run_p99_codex", "Codex"], ["review_minutes_run_p99_claude", "Claude"]]);
// The 4 unified overview cards cover all 6 production metrics via the ticket/run toggle on active-time cards.
assert.deepEqual(overviewCards.map((c) => c.id), ["intervention_free", "tokens_per_ticket", "work_minutes", "review_minutes"]);
const covered = new Set(overviewCards.flatMap((c) => [overviewSeriesFor(c, "ticket").key, overviewSeriesFor(c, "run").key]));
assert.deepEqual([...covered].sort(), production.map((s) => s.key).sort());
assert.equal(overviewSeriesFor(overviewCards[0], "run").key, "intervention_free");
assert.equal(overviewSeriesFor(overviewCards[2], "ticket").key, "work_minutes_ticket_mean");
assert.equal(overviewSeriesFor(overviewCards[2], "run").key, "work_minutes_run_mean");
assert.equal(overviewSeriesFor(overviewCards[3], "ticket").key, "review_minutes_ticket_mean");
assert.equal(overviewSeriesFor(overviewCards[3], "run").key, "review_minutes_run_mean");
for (const view of ["all", "codex", "claude", "compare"]) {
  const choicesByProd = overviewChartsFor(view);
  for (const card of overviewCards) {
    for (const scope of ["ticket", "run"]) {
      const idx = production.indexOf(overviewSeriesFor(card, scope));
      assert.ok(idx >= 0 && choicesByProd[idx].length >= 1);
    }
  }
}
const runRow = comparisonRowsFor("compare").find((row) => row.key === "work_minutes_run_p75");
assert.deepEqual([runRow.label, runRow.name, runRow.detail], ["작업 실행 한 번 시간 · p75", "작업 실행 한 번 시간", "p75"]);
assert.equal(comparisonRowsFor("all").find((row) => row.key === "first_review_approval").detail, null);
const milestoneChart = compare.find((c) => c.series[0].key === "pr_to_merge_milestone_codex");
assert.equal(milestoneChart.title, "PR 생성 → 머지 중앙값 · milestone");
assert.deepEqual(milestoneChart.series.map((s) => s.key), ["pr_to_merge_milestone_codex", "pr_to_merge_milestone_claude"]);

// One table row per metric; the comparison row carries both tools so a narrow screen shows them together.
const rows = comparisonRowsFor("compare");
assert.equal(rows[0].label, "무개입 프로덕션 도달률");
assert.deepEqual(rows[0].series.map((s) => [s.key, s.label]),
  [["intervention_free_codex", "Codex"], ["intervention_free_claude", "Claude"]]);
assert.equal(new Set(rows.map((row) => row.key)).size, rows.length);
assert.equal(comparisonRowsFor("all").length, rows.length);
const conflictRow = rows.find((row) => row.key === "conflict_rework");
assert.deepEqual([conflictRow.name, conflictRow.scope, conflictRow.label], ["충돌 수정 실행", "전체만", "충돌 수정 실행 (전체만)"]);
assert.equal(comparisonRowsFor("all").find((row) => row.key === "conflict_rework").scope, null);
assert.equal(comparisonRowsFor("codex").find((row) => row.key === "errors").scope, "전체만");
assert.deepEqual(comparisonRowsFor("claude")[0].series.map((s) => s.key), ["intervention_free_claude"]);

// Sample notes read the tool's own counts.
const counts = { token_sources: [], token_runs: 0, linked_runs: 0, execution_count: 9, work_execution_count: 9 };
const period = {
  start: "2026-11-16T00:00:00Z", end: "2026-11-23T00:00:00Z", observed_until: "2026-11-23T00:00:00Z", ...counts,
  values: { tokens_per_ticket_codex: { value: 10, n: 1 }, intervention_free_codex: { value: 1, n: 3 },
    tools_per_run_codex: { value: 4, n: 2 } },
  tools: { codex: { ...counts, token_sources: ["codex"], execution_count: 2 }, claude: counts },
};
const codex = chartsFor("codex");
assert.equal(sample(period, codex[1].series[0]), "티켓 1/3개 · Codex만");
// Cache reads have their own chart, split by tool like the cache-excluded tokens, with the same ticket note.
assert.deepEqual(codex[2].series.map((s) => s.key), ["cache_read_per_ticket_codex"]);
period.values.cache_read_per_ticket_codex = { value: 300, n: 1 };
assert.equal(sample(period, codex[2].series[0]), "티켓 1/3개 · Codex만");
assert.equal(comparisonRowsFor("compare").find((row) => row.key === "cache_read_per_ticket").short, "티켓당 캐시 읽기");
assert.equal(sample(period, codex.find((c) => c.series[0].key === "tools_per_run_codex").series[0]), "실행 2/2개");
// Stacked 실행/검증 bars keep both parts for one tool; the comparison splits them into Codex/Claude lines, never stacked.
const stacked = chartsFor("claude").find((c) => c.title === "실행/검증 토큰");
assert.equal(stacked.stacked, true);
assert.deepEqual(stacked.series.map((s) => s.key), ["work_tokens_claude", "review_tokens_claude"]);
const work = compare.find((c) => c.title === "실행/검증 토큰 · 실행 토큰");
assert.equal(work.stacked, undefined);
assert.deepEqual(work.series.map((s) => s.key), ["work_tokens_codex", "work_tokens_claude"]);
const split = { ...period, values: { work_tokens: { value: 3, n: 1 }, review_tokens: { value: 1, n: 1 },
  work_tokens_codex: { value: 1, n: 1 }, review_tokens_codex: { value: 1, n: 1 } } };
assert.equal(tokenSplit(split), "실행 75% · 검증 25%");
assert.equal(tokenSplit(split, "codex"), "실행 50% · 검증 50%");
assert.equal(tokenSplit(split, "claude"), "");
// A ticket without one stage's usage drops out of the split: the sums and ratio say they cover part of the cohort.
const partial = { ...period, values: { ...period.values, intervention_free: { value: 1, n: 2 }, work_tokens: { value: 600, n: 1 }, review_tokens: { value: 200, n: 1 },
  review_token_share: { value: 0.25, n: 1 } } };
const totalSplit = chartsFor("all").find((c) => c.title === "실행/검증 토큰").series[1];
assert.match(sample(partial, totalSplit), /^티켓 1\/2개 · 부분 집계/);
const share = chartsFor("all").find((c) => c.title === "검증 토큰 비율").series[0];
assert.match(sample(partial, share), /^티켓 1\/2개 · 부분 집계/);
assert.match(tokenSplit(partial), /^실행 75% · 검증 25% · 티켓 1\/2개 기준$/);
// The comparison table marks partial 실행/검증 values next to the number (the sample line is hidden on phones).
assert.equal(partialSplit(partial, totalSplit), true);
assert.equal(partialSplit(partial, share), true);
assert.equal(partialSplit(split, chartsFor("all").find((c) => c.title === "검증 토큰 비율").series[0]), false);
const perTicket = chartsFor("all").find((c) => c.title === "티켓당 토큰");
if (perTicket) assert.equal(partialSplit(partial, perTicket.series[0]), false);
const spreadValues = { work_minutes_ticket_p50_claude: { value: 12, n: 2 }, work_minutes_ticket_p75_claude: { value: 30, n: 2 },
  work_minutes_ticket_p99_claude: { value: null, n: 0 } };
const claudeWork = seriesFor(production[2], "claude")[0];
assert.equal(spreadLine({ ...period, values: spreadValues }, claudeWork), "p50 12분 · p75 30분 · p99 —");
console.log("weekly data checks ok");
