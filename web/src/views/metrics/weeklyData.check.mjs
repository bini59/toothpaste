import assert from "node:assert/strict";
import { charts, chartsFor, comparisonRowsFor, sample } from "./weeklyData.ts";

const keys = (list) => list.map((chart) => chart.series.map((s) => s.key));
assert.deepEqual(keys(chartsFor("all")), keys(charts));
assert.deepEqual(chartsFor("codex")[0].series.map((s) => s.key), ["intervention_free_codex"]);
assert.deepEqual(chartsFor("claude")[4].series.map((s) => s.key),
  ["pr_to_merge_milestone_claude", "pr_to_merge_staging_claude", "pr_to_merge_main_claude", "pr_to_merge_other_claude"]);

// The comparison gives every chart exactly a Codex and a Claude line, splitting multi-line charts.
const compare = chartsFor("compare");
assert.equal(compare.length, charts.reduce((n, chart) => n + chart.series.length, 0));
for (const chart of compare) assert.deepEqual(chart.series.map((s) => s.label), ["Codex", "Claude"]);
assert.equal(compare[4].title, "PR 생성 → 머지 중앙값 · milestone");
assert.deepEqual(compare[4].series.map((s) => s.key), ["pr_to_merge_milestone_codex", "pr_to_merge_milestone_claude"]);

const rows = comparisonRowsFor("compare");
assert.deepEqual(rows.slice(0, 2).map((row) => row.label), ["무개입 프로덕션 도달률 · Codex", "무개입 프로덕션 도달률 · Claude"]);
assert.equal(new Set(rows.map((row) => row.series.key)).size, rows.length);
assert.equal(comparisonRowsFor("all").length * 2, rows.length);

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
console.log("weekly data checks ok");
