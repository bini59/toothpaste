import assert from "node:assert/strict";
import { charts, chartsFor, comparisonRowsFor, lowSample, sample, seriesFor, tokenSplit } from "./weeklyData.ts";

const keys = (list) => list.map((chart) => chart.series.map((s) => s.key));
assert.deepEqual(keys(chartsFor("all")), keys(charts));
assert.deepEqual(chartsFor("codex")[0].series.map((s) => s.key), ["intervention_free_codex"]);
assert.deepEqual(chartsFor("claude").find((c) => c.title === "PR 생성 → 머지 중앙값").series.map((s) => s.key),
  ["pr_to_merge_milestone_claude", "pr_to_merge_staging_claude", "pr_to_merge_main_claude", "pr_to_merge_other_claude"]);

// The comparison gives every chart exactly a Codex and a Claude line, splitting multi-line charts.
const compare = chartsFor("compare");
assert.equal(compare.length, charts.reduce((n, chart) => n + chart.series.length, 0));
for (const chart of compare) assert.deepEqual(chart.series.map((s) => s.label), ["Codex", "Claude"]);
const milestone = compare.find((c) => c.title === "PR 생성 → 머지 중앙값 · milestone");
assert.deepEqual(milestone.series.map((s) => s.key), ["pr_to_merge_milestone_codex", "pr_to_merge_milestone_claude"]);

// One table row per metric; the comparison row carries both tools so a narrow screen shows them together.
const rows = comparisonRowsFor("compare");
assert.equal(rows[0].label, "무개입 프로덕션 도달률");
assert.deepEqual(rows[0].series.map((s) => [s.key, s.label]),
  [["intervention_free_codex", "Codex"], ["intervention_free_claude", "Claude"]]);
assert.equal(new Set(rows.map((row) => row.key)).size, rows.length);
assert.equal(comparisonRowsFor("all").length, rows.length);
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
assert.equal(sample(period, codex.find((c) => c.series[0].key === "tools_per_run_codex").series[0]), "실행 2/2개");

// The execution/verification split follows the chosen tool; one tool's view keeps the stacked bars.
const split = { ...period, values: { work_tokens: { value: 70, n: 2 }, review_tokens: { value: 30, n: 2 },
  work_tokens_codex: { value: 50, n: 1 }, review_tokens_codex: { value: 50, n: 1 },
  work_tokens_claude: { value: null, n: 0 }, review_tokens_claude: { value: null, n: 0 } } };
const tokens = { key: "tokens_per_ticket", label: "티켓당 토큰", unit: "tokens", sample: "티켓" };
assert.deepEqual(seriesFor(tokens, "compare").map((s) => tokenSplit(split, s)), ["실행 50% · 검증 50%", ""]);
assert.equal(tokenSplit(split, tokens), "실행 70% · 검증 30%");
assert.equal(tokenSplit(split, seriesFor(tokens, "codex")[0]), "실행 50% · 검증 50%");
const stacked = chartsFor("claude").find((c) => c.title === "실행/검증 토큰");
assert.ok(stacked.stacked);
assert.deepEqual(stacked.series.map((s) => s.key), ["work_tokens_claude", "review_tokens_claude"]);
assert.ok(!chartsFor("compare").some((c) => c.stacked));
assert.ok(!lowSample(stacked.series[0], 1));
assert.ok(lowSample(seriesFor(tokens, "claude")[0], 1));
console.log("weekly data checks ok");
