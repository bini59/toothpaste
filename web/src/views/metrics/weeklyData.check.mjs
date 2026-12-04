import assert from "node:assert/strict";
import {
  bucketLabel, charts, chartsFor, comparisonRowsFor, dayRanges, defaultPeriodRange, defaultWeekRange, display, granularities,
  markerLabel, overviewCards, overviewChartsFor, overviewSeriesFor, partialSplit, periodDelta, periodSummaryText, production,
  rangesFor, reportBuckets, sample, selectSpreadStat, seriesFor, sliceBuckets, sliceWeeks, spreadLine, spreadSummary, tokenSplit,
  views, waitMetrics, waitOverviewChartFor, waitOverviewPoints, waitShareSegments, weekDelta,
} from "./weeklyData.ts";

assert.deepEqual(views.map((v) => [v.key, v.label]), [
  ["all", "전체"], ["codex", "Codex"], ["claude", "Claude"], ["agy", "Antigravity"], ["compare", "비교"],
]);
const keys = (list) => list.map((chart) => chart.series.map((s) => s.key));
assert.deepEqual(keys(chartsFor("all")), keys(charts));
assert.deepEqual(chartsFor("codex")[0].series.map((s) => s.key), ["intervention_free_codex"]);
assert.deepEqual(chartsFor("agy")[0].series.map((s) => s.key), ["intervention_free_agy"]);
const byTitle = (list, title) => list.find((chart) => chart.title === title);
assert.deepEqual(byTitle(chartsFor("claude"), "PR 생성 → 머지 중앙값").series.map((s) => s.key),
  ["pr_to_merge_milestone_claude", "pr_to_merge_staging_claude", "pr_to_merge_main_claude", "pr_to_merge_other_claude"]);
assert.deepEqual(byTitle(chartsFor("agy"), "PR 생성 → 머지 중앙값").series.map((s) => s.key),
  ["pr_to_merge_milestone_agy", "pr_to_merge_staging_agy", "pr_to_merge_main_agy", "pr_to_merge_other_agy"]);

// The comparison gives every chart Codex, Claude, and Antigravity lines, splitting multi-line charts; event metrics
// without per-tool values keep their total alone.
const compare = chartsFor("compare");
assert.equal(compare.length, charts.reduce((n, chart) => n + chart.series.length, 0));
for (const chart of compare) {
  if (["errors", "conflict_rework", "cd_per_release", "cd_queue_per_release"].includes(chart.series[0].key)
      || chart.series[0].key.startsWith("wait_deploy_")) {
    assert.deepEqual(chart.series.map((s) => [s.key, s.label]), [[chart.series[0].key, chart.series[0].label]]);
    assert.match(chart.series[0].label, /\(전체만\)$/);
    assert.match(chart.title, /\(전체만\)$/);
  } else assert.deepEqual(chart.series.map((s) => s.label), ["Codex", "Claude", "Antigravity"]);
}
// CI per ticket follows the ticket's tool; CD per release PR has no tool.
assert.deepEqual(chartsFor("codex").flatMap((c) => c.series.map((s) => s.key)).filter((k) => /^(ci|cd)_/.test(k)),
  ["ci_per_ticket_codex", "ci_queue_per_ticket_codex", "ci_runs_per_ticket_codex", "cd_per_release", "cd_queue_per_release"]);
assert.deepEqual(chartsFor("agy").flatMap((c) => c.series.map((s) => s.key)).filter((k) => /^(ci|cd)_/.test(k)),
  ["ci_per_ticket_agy", "ci_queue_per_ticket_agy", "ci_runs_per_ticket_agy", "cd_per_release", "cd_queue_per_release"]);
assert.deepEqual(chartsFor("codex").at(-1).series.map((s) => s.key), ["errors", "missing_ws_set_codex", "conflict_rework"]);
assert.deepEqual(byTitle(compare, "PR 생성 → 머지 중앙값 · milestone").series.map((s) => s.key),
  ["pr_to_merge_milestone_codex", "pr_to_merge_milestone_claude", "pr_to_merge_milestone_agy"]);
// Active time splits into one chart per statistic; the overview keeps one chart per production metric (평균 for active time).
assert.deepEqual(byTitle(compare, "티켓당 실질 작업 시간 · p99").series.map((s) => s.key),
  ["work_minutes_ticket_p99_codex", "work_minutes_ticket_p99_claude", "work_minutes_ticket_p99_agy"]);
assert.deepEqual(byTitle(chartsFor("codex"), "리뷰 한 번 시간").series.map((s) => s.key),
  ["review_minutes_run_mean_codex", "review_minutes_run_p50_codex", "review_minutes_run_p75_codex", "review_minutes_run_p99_codex"]);
for (const view of ["all", "codex", "claude", "agy", "compare"]) assert.equal(overviewChartsFor(view).length, production.length);
// Every view offers every statistic (평균/p50/p75/p99) of an active-time metric as its own chart so p99 never squishes lower stats.
const expectedOverviewTitles = [
  ["무개입 프로덕션 도달률"], ["프로덕션 티켓당 토큰 (캐시 제외)"],
  ...["티켓당 실질 작업 시간", "티켓당 실질 리뷰 시간", "작업 실행 한 번 시간", "리뷰 한 번 시간"]
    .map((title) => ["평균", "p50", "p75", "p99"].map((stat) => `${title} · ${stat}`)),
];
for (const view of ["all", "codex", "claude", "agy", "compare"]) {
  assert.deepEqual(overviewChartsFor(view).map((choices) => choices.map((chart) => chart.title)), expectedOverviewTitles);
}
for (const view of ["all", "codex", "claude", "agy"]) {
  assert.ok(overviewChartsFor(view).every((choices) => choices.every((chart) => chart.series.length === 1)));
}
assert.deepEqual(overviewChartsFor("codex")[2][1].series.map((s) => [s.key, s.label]),
  [["work_minutes_ticket_p50_codex", "p50"]]);
assert.deepEqual(overviewChartsFor("compare")[5][3].series.map((s) => [s.key, s.label]),
  [["review_minutes_run_p99_codex", "Codex"], ["review_minutes_run_p99_claude", "Claude"], ["review_minutes_run_p99_agy", "Antigravity"]]);
// Weekly spread charts select one statistic at a time without inflating the weekly dropdown.
const weeklyWork = chartsFor("codex").find((c) => c.title === "티켓당 실질 작업 시간");
assert.equal(weeklyWork.spread, "work_minutes_ticket");
assert.deepEqual(selectSpreadStat(weeklyWork, 1).series.map((s) => s.key), ["work_minutes_ticket_p50_codex"]);
assert.equal(selectSpreadStat(weeklyWork, 3).title, "티켓당 실질 작업 시간 · p99");
// The 4 unified overview cards cover all 6 production metrics via the ticket/run toggle on active-time cards.
assert.deepEqual(overviewCards.map((c) => c.id), ["intervention_free", "tokens_per_ticket", "work_minutes", "review_minutes"]);
const covered = new Set(overviewCards.flatMap((c) => [overviewSeriesFor(c, "ticket").key, overviewSeriesFor(c, "run").key]));
assert.deepEqual([...covered].sort(), production.map((s) => s.key).sort());
assert.equal(overviewSeriesFor(overviewCards[0], "run").key, "intervention_free");
assert.equal(overviewSeriesFor(overviewCards[2], "ticket").key, "work_minutes_ticket_mean");
assert.equal(overviewSeriesFor(overviewCards[2], "run").key, "work_minutes_run_mean");
assert.equal(overviewSeriesFor(overviewCards[3], "ticket").key, "review_minutes_ticket_mean");
assert.equal(overviewSeriesFor(overviewCards[3], "run").key, "review_minutes_run_mean");
for (const view of ["all", "codex", "claude", "agy", "compare"]) {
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
assert.deepEqual(milestoneChart.series.map((s) => s.key),
  ["pr_to_merge_milestone_codex", "pr_to_merge_milestone_claude", "pr_to_merge_milestone_agy"]);

// One table row per metric; the comparison row carries all tools so a narrow screen shows them together.
const rows = comparisonRowsFor("compare");
assert.equal(rows[0].label, "무개입 프로덕션 도달률");
assert.deepEqual(rows[0].series.map((s) => [s.key, s.label]),
  [["intervention_free_codex", "Codex"], ["intervention_free_claude", "Claude"], ["intervention_free_agy", "Antigravity"]]);
assert.equal(new Set(rows.map((row) => row.key)).size, rows.length);
assert.equal(comparisonRowsFor("all").length, rows.length);
const conflictRow = rows.find((row) => row.key === "conflict_rework");
assert.deepEqual([conflictRow.name, conflictRow.scope, conflictRow.label], ["충돌 수정 실행", "전체만", "충돌 수정 실행 (전체만)"]);
assert.equal(comparisonRowsFor("all").find((row) => row.key === "conflict_rework").scope, null);
assert.equal(comparisonRowsFor("codex").find((row) => row.key === "errors").scope, "전체만");
assert.deepEqual(comparisonRowsFor("claude")[0].series.map((s) => s.key), ["intervention_free_claude"]);
assert.deepEqual(comparisonRowsFor("agy")[0].series.map((s) => s.key), ["intervention_free_agy"]);

// Sample notes read the tool's own counts.
const counts = { token_sources: [], token_runs: 0, linked_runs: 0, execution_count: 9, work_execution_count: 9 };
const period = {
  start: "2026-11-16T00:00:00Z", end: "2026-11-23T00:00:00Z", observed_until: "2026-11-23T00:00:00Z", ...counts,
  token_sources: ["agy", "claude", "codex"],
  values: { tokens_per_ticket: { value: 20, n: 2 }, intervention_free: { value: 1, n: 4 },
    tokens_per_ticket_codex: { value: 10, n: 1 }, intervention_free_codex: { value: 1, n: 3 },
    tokens_per_ticket_agy: { value: 30, n: 1 }, intervention_free_agy: { value: 1, n: 1 },
    tools_per_run_codex: { value: 4, n: 2 }, tools_per_run_agy: { value: 5, n: 1 } },
  tools: {
    codex: { ...counts, token_sources: ["codex"], execution_count: 2 },
    claude: counts,
    agy: { ...counts, token_sources: ["agy"], execution_count: 1 },
  },
};
const codex = chartsFor("codex");
const agy = chartsFor("agy");
assert.equal(sample(period, codex[1].series[0]), "티켓 1/3개 · Codex만");
assert.equal(sample(period, agy[1].series[0]), "티켓 1/1개 · Antigravity만");
assert.equal(sample(period, chartsFor("all")[1].series[0]), "티켓 2/4개 · Antigravity · Claude · Codex");
// Cache reads have their own chart, split by tool like the cache-excluded tokens, with the same ticket note.
assert.deepEqual(codex[2].series.map((s) => s.key), ["cache_read_per_ticket_codex"]);
period.values.cache_read_per_ticket_codex = { value: 300, n: 1 };
assert.equal(sample(period, codex[2].series[0]), "티켓 1/3개 · Codex만");
assert.equal(comparisonRowsFor("compare").find((row) => row.key === "cache_read_per_ticket").short, "티켓당 캐시 읽기");
assert.equal(sample(period, codex.find((c) => c.series[0].key === "tools_per_run_codex").series[0]), "실행 2/2개");
assert.equal(sample(period, agy.find((c) => c.series[0].key === "tools_per_run_agy").series[0]), "실행 1/1개");
// Stacked 실행/검증 bars keep both parts for one tool; the comparison splits them into per-tool lines, never stacked.
const stacked = chartsFor("claude").find((c) => c.title === "실행/검증 토큰");
assert.equal(stacked.stacked, true);
assert.deepEqual(stacked.series.map((s) => s.key), ["work_tokens_claude", "review_tokens_claude"]);
const work = compare.find((c) => c.title === "실행/검증 토큰 · 실행 토큰");
assert.equal(work.stacked, undefined);
assert.deepEqual(work.series.map((s) => s.key), ["work_tokens_codex", "work_tokens_claude", "work_tokens_agy"]);
const split = { ...period, values: { work_tokens: { value: 3, n: 1 }, review_tokens: { value: 1, n: 1 },
  work_tokens_codex: { value: 1, n: 1 }, review_tokens_codex: { value: 1, n: 1 },
  work_tokens_agy: { value: 3, n: 1 }, review_tokens_agy: { value: 1, n: 1 },
  intervention_free_agy: { value: 1, n: 1 } } };
assert.equal(tokenSplit(split), "실행 75% · 검증 25%");
assert.equal(tokenSplit(split, "codex"), "실행 50% · 검증 50%");
assert.equal(tokenSplit(split, "claude"), "");
assert.equal(tokenSplit(split, "agy"), "실행 75% · 검증 25%");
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
const spreadValues = { work_minutes_ticket_mean_claude: { value: 18, n: 2 }, work_minutes_ticket_p50_claude: { value: 12, n: 2 },
  work_minutes_ticket_p75_claude: { value: 30, n: 2 }, work_minutes_ticket_p99_claude: { value: null, n: 0 } };
const claudeWork = seriesFor(production[2], "claude")[0];
assert.equal(spreadLine({ ...period, values: spreadValues }, claudeWork), "p50 12분 · p75 30분 · p99 —");
assert.equal(spreadSummary({ ...period, values: spreadValues }, "work_minutes_ticket", "claude"),
  "평균 18분 · p50 12분 · p75 30분 · p99 —");

// Period range auto-fit ignores zero-sample event metrics (errors/conflict_rework have value 0, n 0) and picks 4/8/12 weeks.
function makeWeek(index, { values = {}, execution_count = 0, partial = false } = {}) {
  const start = new Date(Date.UTC(2026, 8, 14 + index * 7)).toISOString();
  const end = new Date(Date.UTC(2026, 8, 21 + index * 7)).toISOString();
  const observed_until = partial ? new Date(Date.UTC(2026, 8, 16 + index * 7)).toISOString() : end;
  return {
    start, end, observed_until, ...counts, execution_count,
    values: { errors: { value: 0, n: 0 }, conflict_rework: { value: 0, n: 0 }, ...values },
    tools: { codex: counts, claude: counts, agy: counts },
  };
}
const empty12 = Array.from({ length: 12 }, (_, i) => makeWeek(i, { partial: i === 11 }));
assert.equal(defaultWeekRange(empty12), 4);
const recent3 = empty12.map((w, i) => (i >= 9 ? makeWeek(i, { values: { intervention_free: { value: 0.8, n: 2 } }, partial: i === 11 }) : w));
assert.equal(defaultWeekRange(recent3), 4);
const recent6 = empty12.map((w, i) => (i >= 6 ? makeWeek(i, { execution_count: 1, partial: i === 11 }) : w));
assert.equal(defaultWeekRange(recent6), 8);
const recent10 = empty12.map((w, i) => (i >= 2 ? makeWeek(i, { values: { intervention_free: { value: 0.9, n: 1 } }, partial: i === 11 }) : w));
assert.equal(defaultWeekRange(recent10), 12);
assert.equal(sliceWeeks(empty12, 4).length, 4);
assert.equal(sliceWeeks(empty12, 4)[0].start, empty12[8].start);
assert.equal(sliceWeeks(empty12, 8).length, 8);
assert.equal(sliceWeeks(empty12.slice(0, 2), 4).length, 2);

// Week-over-week Δ compares the last two completed weeks (skipping the in-progress current week) and applies semantic tones.
const deltaWeeks = [
  makeWeek(9, { values: {
    intervention_free: { value: 0.8, n: 5 },
    intervention_free_codex: { value: 0.9, n: 3 },
    tokens_per_ticket: { value: 1000, n: 5 },
    work_minutes_ticket_mean: { value: 20, n: 5 },
    review_minutes_ticket_mean: { value: 10, n: 5 },
  } }),
  makeWeek(10, { values: {
    intervention_free: { value: 0.823, n: 5 },
    intervention_free_codex: { value: 0.8, n: 3 },
    tokens_per_ticket: { value: 880, n: 5 },
    work_minutes_ticket_mean: { value: 25, n: 5 },
    review_minutes_ticket_mean: { value: 10, n: 5 },
  } }),
  // In-progress current week should be ignored by weekDelta.
  makeWeek(11, { partial: true, values: {
    intervention_free: { value: 0.1, n: 1 },
    tokens_per_ticket: { value: 9999, n: 1 },
  } }),
];
const rateUp = weekDelta(deltaWeeks, production[0]);
assert.equal(rateUp.text, "+2.3%p");
assert.equal(rateUp.tone, "success");
const rateDownCodex = weekDelta(deltaWeeks, seriesFor(production[0], "codex")[0]);
assert.equal(rateDownCodex.text, "-10%p");
assert.equal(rateDownCodex.tone, "danger");
const tokensDown = weekDelta(deltaWeeks, production[1]);
assert.equal(tokensDown.text, "-12%");
assert.equal(tokensDown.tone, "success");
const workUp = weekDelta(deltaWeeks, production[2]);
assert.equal(workUp.text, "+25%");
assert.equal(workUp.tone, "danger");
const reviewFlat = weekDelta(deltaWeeks, production[3]);
assert.equal(reviewFlat.text, "0%");
assert.equal(reviewFlat.tone, "draft");
// Missing value or zero baseline for relative % returns null.
assert.equal(weekDelta(deltaWeeks, production[4]), null);
const zeroBase = [
  makeWeek(9, { values: { tokens_per_ticket: { value: 0, n: 1 } } }),
  makeWeek(10, { values: { tokens_per_ticket: { value: 100, n: 1 } } }),
];
assert.equal(weekDelta(zeroBase, production[1]), null);
assert.equal(weekDelta(deltaWeeks.slice(1), production[0]), null);

// Subagent frequency & token share charts and comparison rows across all/tool/compare views.
assert.deepEqual(byTitle(chartsFor("all"), "하위 에이전트 요청 횟수").series.map((s) => s.key),
  ["subagent_calls_per_run", "subagent_calls_per_ticket"]);
assert.deepEqual(byTitle(chartsFor("all"), "하위 에이전트 사용 비율").series.map((s) => s.key),
  ["subagent_run_rate", "subagent_ticket_rate"]);
assert.deepEqual(byTitle(chartsFor("all"), "하위 에이전트 토큰 사용률").series.map((s) => s.key),
  ["subagent_token_share"]);
for (const tool of ["codex", "claude", "agy"]) {
  assert.deepEqual(byTitle(chartsFor(tool), "하위 에이전트 요청 횟수").series.map((s) => s.key),
    [`subagent_calls_per_run_${tool}`, `subagent_calls_per_ticket_${tool}`]);
  assert.deepEqual(byTitle(chartsFor(tool), "하위 에이전트 사용 비율").series.map((s) => s.key),
    [`subagent_run_rate_${tool}`, `subagent_ticket_rate_${tool}`]);
  assert.deepEqual(byTitle(chartsFor(tool), "하위 에이전트 토큰 사용률").series.map((s) => s.key),
    [`subagent_token_share_${tool}`]);
}
for (const [title, prefix] of [
  ["하위 에이전트 요청 횟수 · 실행당", "subagent_calls_per_run"],
  ["하위 에이전트 요청 횟수 · 티켓당", "subagent_calls_per_ticket"],
  ["하위 에이전트 사용 비율 · 실행", "subagent_run_rate"],
  ["하위 에이전트 사용 비율 · 티켓", "subagent_ticket_rate"],
  ["하위 에이전트 토큰 사용률", "subagent_token_share"],
]) {
  const c = byTitle(compare, title);
  assert.ok(c, `missing compare chart ${title}`);
  assert.deepEqual(c.series.map((s) => [s.key, s.label]), [
    [`${prefix}_codex`, "Codex"], [`${prefix}_claude`, "Claude"], [`${prefix}_agy`, "Antigravity"],
  ]);
}
const subRunRow = rows.find((row) => row.key === "subagent_calls_per_run");
assert.deepEqual([subRunRow.label, subRunRow.name, subRunRow.detail, subRunRow.short],
  ["하위 에이전트 요청 횟수 · 실행당", "하위 에이전트 요청 횟수", "실행당", "하위 요청 횟수"]);
const subTicketRateRow = rows.find((row) => row.key === "subagent_ticket_rate");
assert.deepEqual([subTicketRateRow.label, subTicketRateRow.name, subTicketRateRow.detail, subTicketRateRow.short],
  ["하위 에이전트 사용 비율 · 티켓", "하위 에이전트 사용 비율", "티켓", "하위 사용 비율"]);
const subTokenRow = rows.find((row) => row.key === "subagent_token_share");
assert.deepEqual([subTokenRow.label, subTokenRow.name, subTokenRow.detail, subTokenRow.short],
  ["하위 에이전트 토큰 사용률", "하위 에이전트 토큰 사용률", null, "하위 토큰 사용률"]);
const subPeriod = {
  ...period,
  values: {
    ...period.values,
    subagent_calls_per_run_codex: { value: 1.5, n: 2 },
    subagent_calls_per_ticket_codex: { value: 3, n: 1 },
    subagent_run_rate_agy: { value: 0.5, n: 1 },
    subagent_ticket_rate_agy: { value: 1, n: 1 },
    subagent_token_share_claude: { value: 0.25, n: 4 },
  },
};
assert.equal(sample(subPeriod, byTitle(codex, "하위 에이전트 요청 횟수").series[0]), "실행 2/2개");
assert.equal(sample(subPeriod, byTitle(codex, "하위 에이전트 요청 횟수").series[1]), "티켓 1개");
assert.equal(sample(subPeriod, byTitle(agy, "하위 에이전트 사용 비율").series[0]), "실행 1/1개");
assert.equal(sample(subPeriod, byTitle(agy, "하위 에이전트 사용 비율").series[1]), "티켓 1개");
assert.equal(sample(subPeriod, byTitle(chartsFor("claude"), "하위 에이전트 토큰 사용률").series[0]), "실행 4/9개");

// Display formatting for wait seconds and CI/CD queue minutes, plus wait charts and comparison rows.
assert.equal(display(1.4, "seconds"), "1.4초");
assert.equal(display(120, "seconds"), "2분");
assert.equal(display(7200, "seconds"), "2시간");
assert.equal(display(0, "queue_minutes"), "0초");
assert.equal(display(0.25, "queue_minutes"), "15초");
assert.equal(display(2.5, "queue_minutes"), "2.5분");
assert.equal(display(90, "queue_minutes"), "1.5시간");
assert.equal(waitMetrics.length, 6);
for (const m of waitMetrics) {
  const c = byTitle(chartsFor("all"), m.label);
  assert.ok(c, `missing wait chart ${m.label}`);
  assert.equal(c.spread, m.key);
  assert.deepEqual(c.series.map((s) => s.unit), ["seconds", "seconds", "seconds", "seconds"]);
  const row = rows.find((r) => r.key === `${m.key}_mean`);
  assert.ok(row, `missing comparison row for ${m.key}`);
  assert.equal(row.short, m.short);
  assert.equal(row.scope, m.totalOnly ? "전체만" : null);
}
const waitSpreadPeriod = {
  ...period,
  values: {
    wait_total_mean_claude: { value: 12, n: 2 }, wait_total_p50_claude: { value: 10, n: 2 },
    wait_total_p75_claude: { value: 120, n: 2 }, wait_total_p99_claude: { value: null, n: 0 },
  },
};
assert.equal(spreadSummary(waitSpreadPeriod, "wait_total", "claude", "seconds"), "평균 12초 · p50 10초 · p75 2분 · p99 —");
assert.equal(rows.find((r) => r.key === "ci_queue_per_ticket").short, "티켓당 CI 대기열");
assert.equal(rows.find((r) => r.key === "cd_queue_per_release").scope, "전체만");
assert.equal(charts.length, 31);

// Overview non-prompt system wait Stacked Area (all / per-tool) and compare line chart.
const allWaitChart = waitOverviewChartFor("all");
assert.equal(allWaitChart.stackedArea, true);
assert.deepEqual(allWaitChart.series.map((s) => s.key), waitShareSegments.map((seg) => seg.key));
const codexWaitChart = waitOverviewChartFor("codex");
assert.equal(codexWaitChart.stackedArea, true);
assert.deepEqual(codexWaitChart.series.map((s) => s.key), waitShareSegments.map((seg) => `${seg.key}_codex`));
const compareWaitChart = waitOverviewChartFor("compare");
assert.equal(compareWaitChart.stackedArea, undefined);
assert.deepEqual(compareWaitChart.series.map((s) => [s.key, s.label]), [
  ["wait_total_mean_codex", "Codex"],
  ["wait_total_mean_claude", "Claude"],
  ["wait_total_mean_agy", "Antigravity"],
]);

const waitWeeks = [
  makeWeek(9, { values: {
    wait_share_dispatch_mean: { value: 30, n: 4 },
    wait_share_review_start_mean: { value: 60, n: 4 },
    wait_share_rework_mean: { value: 0, n: 4 },
    wait_share_merge_mean: { value: 90, n: 4 },
    wait_share_deploy_mean: { value: 120, n: 4 },
    wait_share_dispatch_mean_codex: { value: 10, n: 2 },
    wait_share_review_start_mean_codex: { value: 20, n: 2 },
    wait_share_rework_mean_codex: { value: 0, n: 2 },
    wait_share_merge_mean_codex: { value: 10, n: 2 },
    wait_share_deploy_mean_codex: { value: 10, n: 2 },
    wait_total_mean_codex: { value: 50, n: 2 },
    wait_total_mean_claude: { value: 100, n: 1 },
    wait_total_mean_agy: { value: null, n: 0 },
  } }),
  makeWeek(10, { values: {
    wait_share_dispatch_mean: { value: 0, n: 1 },
    wait_share_review_start_mean: { value: 0, n: 1 },
    wait_share_rework_mean: { value: 0, n: 1 },
    wait_share_merge_mean: { value: 0, n: 1 },
    wait_share_deploy_mean: { value: 0, n: 1 },
  } }),
  makeWeek(11, { partial: true, values: {} }),
];
const allWaitPoints = waitOverviewPoints(allWaitChart, waitWeeks);
assert.deepEqual(allWaitPoints[0].values, [30, 60, 0, 90, 120]);
assert.deepEqual(allWaitPoints[0].total, { label: "합계", value: "5분" });
assert.deepEqual(allWaitPoints[0].notes, ["10%", "20%", "0%", "30%", "40%"]);
assert.equal(allWaitPoints[0].footnote, "티켓 4개");
assert.deepEqual(allWaitPoints[1].total, { label: "합계", value: "0초" });
assert.deepEqual(allWaitPoints[1].notes, ["", "", "", "", ""]);
assert.equal(allWaitPoints[1].footnote, "티켓 1개");
assert.deepEqual(allWaitPoints[2].values, [null, null, null, null, null]);
assert.deepEqual(allWaitPoints[2].total, { label: "합계", value: "—" });
assert.deepEqual(allWaitPoints[2].notes, ["", "", "", "", ""]);
assert.match(allWaitPoints[2].label, /관측 중$/);

const codexWaitPoints = waitOverviewPoints(codexWaitChart, waitWeeks.slice(0, 1));
assert.deepEqual(codexWaitPoints[0].values, [10, 20, 0, 10, 10]);
assert.deepEqual(codexWaitPoints[0].total, { label: "합계", value: "50초" });
assert.deepEqual(codexWaitPoints[0].notes, ["20%", "40%", "0%", "20%", "20%"]);
assert.equal(codexWaitPoints[0].footnote, "티켓 2개");

const compareWaitPoints = waitOverviewPoints(compareWaitChart, waitWeeks.slice(0, 1));
assert.deepEqual(compareWaitPoints[0].values, [50, 100, null]);
assert.deepEqual(compareWaitPoints[0].notes, ["티켓 2개", "티켓 1개", "티켓 0개"]);
assert.equal(compareWaitPoints[0].total, undefined);

assert.equal(
  markerLabel({ id: 1, at: "2026-11-16T01:02:00Z", label: "wake-trigger", kind: "manual" }),
  "수동 · wake-trigger · 2026년 11월 16일 오전 01:02 UTC",
);

// Daily granularity helpers: ranges, bucket selection, labels, delta badges, and system-wait points.
assert.deepEqual(granularities.map((g) => [g.key, g.label]), [["week", "주별"], ["day", "일별"]]);
assert.deepEqual(dayRanges, [7, 14, 30]);
assert.deepEqual(rangesFor("week"), [4, 8, 12]);
assert.deepEqual(rangesFor("day"), [7, 14, 30]);

function makeDay(index, { values = {}, execution_count = 0, partial = false, unobserved = false } = {}) {
  const start = new Date(Date.UTC(2026, 10, 1 + index)).toISOString();
  const end = new Date(Date.UTC(2026, 10, 2 + index)).toISOString();
  const observed_until = unobserved ? null : partial ? new Date(Date.UTC(2026, 10, 1 + index, 12)).toISOString() : end;
  return {
    start, end, observed_until, ...counts, execution_count,
    values: { errors: { value: 0, n: 0 }, conflict_rework: { value: 0, n: 0 }, ...values },
    tools: { codex: counts, claude: counts, agy: counts },
  };
}

const empty30 = Array.from({ length: 30 }, (_, i) => makeDay(i, { partial: i === 29 }));
assert.equal(defaultPeriodRange(empty30, "day"), 7);
assert.equal(defaultPeriodRange(empty30.map((d, i) => (i >= 25 ? makeDay(i, { execution_count: 1 }) : d)), "day"), 7);
assert.equal(defaultPeriodRange(empty30.map((d, i) => (i >= 18 ? makeDay(i, { values: { intervention_free: { value: 1, n: 1 } } }) : d)), "day"), 14);
assert.equal(defaultPeriodRange(empty30.map((d, i) => (i >= 5 ? makeDay(i, { execution_count: 1 }) : d)), "day"), 30);
assert.equal(sliceBuckets(empty30, 14).length, 14);
assert.equal(reportBuckets({ period, buckets: empty30 }).length, 30);
assert.equal(reportBuckets({ period, weeks: empty12 }).length, 12);

assert.equal(bucketLabel(empty12[0], "week"), "2026-09-14 ~ 2026-09-21 UTC");
assert.equal(bucketLabel(empty12[11], "week"), "2026-11-30 ~ 2026-12-07 UTC · 관측 중");
assert.equal(bucketLabel(empty30[0], "day"), "2026-11-01 UTC");
assert.equal(bucketLabel(empty30[29], "day"), "2026-11-30 UTC · 관측 중");

const summaryPeriod = { ...period, start: "2026-11-01T00:00:00Z", end: "2026-11-30T12:00:00Z" };
assert.equal(periodSummaryText("week", 12, summaryPeriod), "최근 12주 (월요일 시작) · 2026-11-01 ~ 2026-11-30 UTC");
assert.equal(periodSummaryText("week", 4, summaryPeriod), "최근 4주 차트 · 요약 12주 · 2026-11-01 ~ 2026-11-30 UTC");
assert.equal(periodSummaryText("day", 30, summaryPeriod), "최근 30일 (일 단위) · 2026-11-01 ~ 2026-11-30 UTC");
assert.equal(periodSummaryText("day", 14, summaryPeriod), "최근 14일 차트 · 요약 30일 · 2026-11-01 ~ 2026-11-30 UTC");
assert.equal(periodSummaryText("day", 7, null), "최근 7일 차트 · 요약 30일 · UTC 일 단위");

const deltaDays = [
  makeDay(26, { values: { intervention_free: { value: 0.5, n: 2 }, tokens_per_ticket: { value: 200, n: 2 } } }),
  makeDay(27, { values: { intervention_free: { value: 0.75, n: 2 }, tokens_per_ticket: { value: 150, n: 2 } } }),
  makeDay(28, { partial: true, values: { intervention_free: { value: 0.1, n: 1 }, tokens_per_ticket: { value: 900, n: 1 } } }),
  makeDay(29, { unobserved: true, values: { intervention_free: { value: 0.1, n: 1 } } }),
];
const dayRate = periodDelta(deltaDays, production[0], "day");
assert.equal(dayRate.text, "+25%p");
assert.equal(dayRate.tone, "success");
assert.equal(dayRate.title, "직전 완료 일 대비 (11. 27. → 11. 28.)");
assert.equal(dayRate.ariaLabel, "직전 완료 일 대비 +25%p");
const dayTokens = periodDelta(deltaDays, production[1], "day");
assert.equal(dayTokens.text, "-25%");
assert.equal(dayTokens.tone, "success");

const waitDailyPoints = waitOverviewPoints(allWaitChart, [
  makeDay(28, { values: { wait_share_dispatch_mean: { value: 10, n: 1 }, wait_share_review_start_mean: { value: 20, n: 1 },
    wait_share_rework_mean: { value: 0, n: 1 }, wait_share_merge_mean: { value: 0, n: 1 }, wait_share_deploy_mean: { value: 0, n: 1 } } }),
  makeDay(29, { partial: true }),
], "day");
assert.equal(waitDailyPoints[0].label, "2026-11-29 UTC");
assert.equal(waitDailyPoints[1].label, "2026-11-30 UTC · 관측 중");
console.log("weekly data checks ok");
