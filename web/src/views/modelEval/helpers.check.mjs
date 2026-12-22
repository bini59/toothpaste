import assert from "node:assert/strict";
import test from "node:test";
import {
  BENCHMARK_AXES,
  benchmarkProgressPct,
  buildBenchmarkCatalogOptions,
  buildCandidateKey,
  computeGroupedBarLayout,
  computeScatterLayout,
  findBestMetricKeys,
  formatCandidateLabel,
  formatDuration,
  formatPct,
  formatScore,
  formatTokens,
  isRunActive,
  partitionLiveModelsBySample,
  radarAxisAngles,
  radarGridPolygons,
  radarPoint,
  radarPolygonPoints,
  recomputeBenchmarkSummaries,
  recomputeLiveModels,
  resolveLiveDefaultSelection,
  resolveLiveEffectiveSelection,
  resolveLiveSelectAllTarget,
  resolveLowSampleExpanded,
  sortByMetric,
} from "./helpers.ts";

const workAxes = [
  { key: "quality", label: "1회 통과", weight: 0.3, direction: "higher", metric: "first_pass_rate", method: "rate" },
  { key: "autonomy", label: "자율성", weight: 0.2, direction: "higher", metric: "intervention_rate", method: "inverse_rate" },
  { key: "ci", label: "CI 통과", weight: 0.2, direction: "higher", metric: "ci_pass_rate", method: "rate" },
  { key: "speed", label: "속도", weight: 0.15, direction: "lower", metric: "duration_s_mean", method: "min_ratio" },
  { key: "efficiency", label: "토큰 효율", weight: 0.15, direction: "lower", metric: "new_tokens_mean", method: "min_ratio" },
];

test("formatters handle null, zero, K/M tokens, and duration units", () => {
  assert.equal(formatPct(null), "-");
  assert.equal(formatPct(0.875), "87.5%");
  assert.equal(formatPct(1, 0), "100%");
  assert.equal(formatScore(88.24), "88.2");
  assert.equal(formatScore(undefined), "-");
  assert.equal(formatTokens(null), "-");
  assert.equal(formatTokens(420), "420");
  assert.equal(formatTokens(12500), "12.5K");
  assert.equal(formatTokens(1_500_000), "1.50M");
  assert.equal(formatDuration(null), "-");
  assert.equal(formatDuration(4.25), "4.3초");
  assert.equal(formatDuration(45.6), "46초");
  assert.equal(formatDuration(120), "2분");
  assert.equal(formatDuration(135), "2분 15초");
  assert.equal(formatDuration(3660), "1시간 1분");
});

test("candidate keys and labels match backend canonicalization", () => {
  assert.equal(buildCandidateKey("Claude", "sonnet", "High", true), "claude:sonnet:high:ultracode");
  assert.equal(buildCandidateKey("codex", "", "", true), "codex:default:default");
  assert.equal(formatCandidateLabel({ tool: "claude", model: "opus", effort: "high", ultracode: true }), "claude opus/high ultracode");
  assert.equal(formatCandidateLabel({ tool: "agy", model: null, effort: null, ultracode: null }), "agy (default)");
});

test("run status helpers clamp progress and detect active polling state", () => {
  assert.equal(isRunActive("running"), true);
  assert.equal(isRunActive("done"), false);
  assert.equal(isRunActive("stopped"), false);
  assert.equal(isRunActive("failed"), false);
  assert.equal(benchmarkProgressPct(null), 0);
  assert.equal(benchmarkProgressPct({ completed_tasks: 0, total_tasks: 0 }), 0);
  assert.equal(benchmarkProgressPct({ completed_tasks: 3, total_tasks: 8 }), 37.5);
  assert.equal(benchmarkProgressPct({ completed_tasks: 12, total_tasks: 8 }), 100);
});

test("recomputeLiveModels filters, renormalizes relative axes, sorts, and assigns competition ranks", () => {
  const models = [
    {
      key: "a", label: "A", tool: "claude", model: "opus", effort: "high", ultracode: false,
      n: 20, low_sample: false, first_pass_rate: 0.9, intervention_rate: 0.1, ci_pass_rate: 1.0,
      new_tokens_mean: 2000, duration_s_mean: 100, counts: {}, radar: {}, score: 0,
    },
    {
      key: "b", label: "B", tool: "codex", model: "gpt-5", effort: "med", ultracode: false,
      n: 10, low_sample: true, first_pass_rate: 0.8, intervention_rate: 0.2, ci_pass_rate: 0.9,
      new_tokens_mean: 1000, duration_s_mean: 50, counts: {}, radar: {}, score: 0,
    },
    {
      key: "c", label: "C", tool: "agy", model: "neon", effort: "low", ultracode: false,
      n: 5, low_sample: true, first_pass_rate: null, intervention_rate: null, ci_pass_rate: null,
      new_tokens_mean: null, duration_s_mean: null, counts: {}, radar: {}, score: null,
    },
  ];

  const all = recomputeLiveModels(models, workAxes, null);
  assert.equal(all.length, 3);
  assert.equal(all[0].key, "b");
  assert.equal(all[0].radar.speed, 100);
  assert.equal(all[0].radar.efficiency, 100);
  assert.equal(all[1].key, "a");
  assert.equal(all[1].radar.speed, 50);
  assert.equal(all[1].radar.efficiency, 50);
  assert.equal(all[2].key, "c");
  assert.equal(all[2].score, null);
  assert.equal(all[2].rank, null);

  // When B is filtered out, A becomes the fastest/cheapest baseline (100/100) and score rises.
  const onlyA = recomputeLiveModels(models, workAxes, new Set(["a"]));
  assert.equal(onlyA.length, 1);
  assert.equal(onlyA[0].radar.speed, 100);
  assert.equal(onlyA[0].radar.efficiency, 100);
  assert.ok((onlyA[0].score ?? 0) > (all[1].score ?? 0));
  assert.equal(onlyA[0].rank, 1);

  assert.deepEqual(recomputeLiveModels(models, workAxes, new Set()), []);
});

test("recomputeLiveModels assigns tied ranks cleanly", () => {
  const tied = [
    {
      key: "m1", label: "M1", tool: "claude", model: "a", effort: "", ultracode: false,
      n: 15, low_sample: false, first_pass_rate: 0.8, intervention_rate: 0.2, ci_pass_rate: 0.8,
      new_tokens_mean: 1000, duration_s_mean: 60, counts: {}, radar: {}, score: null,
    },
    {
      key: "m2", label: "M2", tool: "codex", model: "b", effort: "", ultracode: false,
      n: 12, low_sample: true, first_pass_rate: 0.8, intervention_rate: 0.2, ci_pass_rate: 0.8,
      new_tokens_mean: 1000, duration_s_mean: 60, counts: {}, radar: {}, score: null,
    },
    {
      key: "m3", label: "M3", tool: "agy", model: "c", effort: "", ultracode: false,
      n: 8, low_sample: true, first_pass_rate: 0.5, intervention_rate: 0.5, ci_pass_rate: 0.5,
      new_tokens_mean: 2000, duration_s_mean: 120, counts: {}, radar: {}, score: null,
    },
  ];
  const ranked = recomputeLiveModels(tied, workAxes, null);
  assert.deepEqual(ranked.map((r) => [r.key, r.rank]), [["m1", 1], ["m2", 1], ["m3", 3]]);
});

test("recomputeBenchmarkSummaries recalculates relative efficiency for selected subset", () => {
  const summaries = [
    {
      key: "claude:opus:high", tool: "claude", model: "opus", effort: "high", ultracode: false,
      completed_cases: 4, passed_cases: 4, error_cases: 0, score: 100,
      accuracy: 1, recall: 1, fp_rate: 0, format_ok_rate: 1,
      avg_tokens: 4000, total_tokens: 16000, avg_input_tokens: 0, avg_cache_read_tokens: 0,
      avg_cache_write_tokens: 0, avg_output_tokens: 0, avg_duration_s: 20, radar: {},
    },
    {
      key: "codex:gpt-5:low", tool: "codex", model: "gpt-5", effort: "low", ultracode: false,
      completed_cases: 4, passed_cases: 3, error_cases: 0, score: 77.5,
      accuracy: 0.75, recall: 1, fp_rate: 0.5, format_ok_rate: 1,
      avg_tokens: 2000, total_tokens: 8000, avg_input_tokens: 0, avg_cache_read_tokens: 0,
      avg_cache_write_tokens: 0, avg_output_tokens: 0, avg_duration_s: 10, radar: {},
    },
    {
      key: "agy:neon:default", tool: "agy", model: "neon", effort: "", ultracode: false,
      completed_cases: 2, passed_cases: 0, error_cases: 2, score: 0,
      accuracy: 0, recall: 0, fp_rate: null, format_ok_rate: 0,
      avg_tokens: null, total_tokens: null, avg_input_tokens: null, avg_cache_read_tokens: null,
      avg_cache_write_tokens: null, avg_output_tokens: null, avg_duration_s: null, radar: {},
    },
  ];
  const full = recomputeBenchmarkSummaries(summaries, [], null);
  assert.equal(BENCHMARK_AXES.length, 5);
  assert.equal(full[0].key, "claude:opus:high");
  assert.equal(full[0].radar.efficiency, 50);
  assert.equal(full[1].radar.efficiency, 100);
  assert.equal(full[2].radar.specificity, 0);
  assert.equal(full[2].radar.efficiency, 0);

  const onlyOpus = recomputeBenchmarkSummaries(summaries, [], new Set(["claude:opus:high"]));
  assert.equal(onlyOpus.length, 1);
  assert.equal(onlyOpus[0].radar.efficiency, 100);
});

test("buildBenchmarkCatalogOptions merges catalog and historical run candidates without duplicates", () => {
  const catalog = {
    tools: ["codex", "claude", "agy"],
    available: { codex: true, claude: true, agy: false },
    models: {
      codex: [{ id: "gpt-5", name: "GPT-5", efforts: ["low", "high"], default_effort: "high" }],
      claude: [{ id: "sonnet", name: "Sonnet", efforts: [], default_effort: null }],
      agy: [],
    },
    efforts: { codex: ["low", "high"], claude: ["medium"], agy: [] },
    agy_neon_reason: null,
  };
  const runCandidates = [
    { key: "codex:gpt-5:high", tool: "codex", model: "gpt-5", effort: "high", ultracode: false },
    { key: "claude:legacy:default", tool: "claude", model: "legacy", effort: "", ultracode: false },
  ];
  const options = buildBenchmarkCatalogOptions(catalog, runCandidates);
  assert.equal(options.filter((o) => o.key === "codex:gpt-5:high").length, 1);
  assert.equal(options.find((o) => o.key === "codex:gpt-5:high")?.inCurrentRun, true);
  assert.equal(options.find((o) => o.key === "claude:sonnet:medium")?.available, true);
  assert.equal(options.find((o) => o.key === "agy:default:default")?.available, false);
  const legacy = options.find((o) => o.key === "claude:legacy:default");
  assert.equal(legacy?.inCatalog, false);
  assert.equal(legacy?.inCurrentRun, true);
});

test("findBestMetricKeys highlights ties and ignores single non-null rows", () => {
  const rows = [
    { key: "a", acc: 0.9, tok: 1000, solo: 5 },
    { key: "b", acc: 0.9, tok: 500, solo: null },
    { key: "c", acc: 0.7, tok: null, solo: null },
  ];
  const best = findBestMetricKeys(rows, [
    { id: "acc", direction: "higher", getValue: (r) => r.acc },
    { id: "tok", direction: "lower", getValue: (r) => r.tok },
    { id: "solo", direction: "higher", getValue: (r) => r.solo },
  ]);
  assert.deepEqual([...best.acc].sort(), ["a", "b"]);
  assert.deepEqual([...best.tok], ["b"]);
  assert.equal(best.solo.size, 0);
});

test("sortByMetric always places null values last", () => {
  const rows = [
    { k: "null", v: null },
    { k: "low", v: 10 },
    { k: "high", v: 90 },
  ];
  assert.deepEqual(sortByMetric(rows, (r) => r.v, "desc").map((r) => r.k), ["high", "low", "null"]);
  assert.deepEqual(sortByMetric(rows, (r) => r.v, "asc").map((r) => r.k), ["low", "high", "null"]);
});

test("radar SVG geometry places axis 0 at top center and scales by value", () => {
  const angles = radarAxisAngles(5);
  assert.equal(angles.length, 5);
  assert.ok(Math.abs(angles[0] + Math.PI / 2) < 1e-9);
  assert.deepEqual(radarPoint(angles[0], 100, 150, 150, 100), { x: 150, y: 50 });
  assert.deepEqual(radarPoint(angles[0], 0, 150, 150, 100), { x: 150, y: 150 });
  const poly = radarPolygonPoints([100, 50, null, 0, 100], 150, 150, 100);
  assert.equal(poly.split(" ").length, 5);
  const grid = radarGridPolygons(5, [25, 50, 75, 100], 150, 150, 100);
  assert.equal(grid.length, 4);
});

test("computeScatterLayout maps low-cost/high-quality to top-left and scales bubbles by sqrt(n)", () => {
  const layout = computeScatterLayout(
    [
      { key: "cheap-good", label: "A", tokens: 1000, quality: 90, n: 40, colorIndex: 0 },
      { key: "pricey-bad", label: "B", tokens: 5000, quality: 40, n: 5, colorIndex: 1 },
      { key: "missing", label: "C", tokens: null, quality: 80, n: 10, colorIndex: 2 },
    ],
    { width: 400, height: 260, bubbleSizing: true },
  );
  assert.equal(layout.nodes.length, 2);
  const [a, b] = layout.nodes;
  assert.ok(a.x < b.x);
  assert.ok(a.y < b.y);
  assert.ok(a.r > b.r);
  assert.equal(layout.highEfficiencyZone.x, layout.plotX);
  assert.equal(layout.highEfficiencyZone.y, layout.plotY);

  // Without bubble sizing (benchmark mode), all radii match.
  const fixed = computeScatterLayout(
    [
      { key: "a", label: "A", tokens: 1000, quality: 90, n: 40, colorIndex: 0 },
      { key: "b", label: "B", tokens: 1000, quality: 90, n: 1, colorIndex: 1 },
    ],
    { width: 400, height: 260, bubbleSizing: false },
  );
  assert.equal(fixed.nodes[0].r, fixed.nodes[1].r);
});

test("computeGroupedBarLayout lays out non-overlapping bars within plot bounds", () => {
  const layout = computeGroupedBarLayout(
    [
      {
        key: "g1",
        label: "정확도",
        values: [
          { seriesKey: "m1", value: 100, colorIndex: 0 },
          { seriesKey: "m2", value: 50, colorIndex: 1 },
          { seriesKey: "m3", value: null, colorIndex: 2 },
        ],
      },
      {
        key: "g2",
        label: "재현율",
        values: [
          { seriesKey: "m1", value: 80, colorIndex: 0 },
          { seriesKey: "m2", value: 40, colorIndex: 1 },
          { seriesKey: "m3", value: 0, colorIndex: 2 },
        ],
      },
    ],
    { width: 420, height: 240 },
  );
  assert.equal(layout.groups.length, 2);
  const [b0, b1, b2] = layout.groups[0].bars;
  assert.ok(b0.x + b0.width <= b1.x);
  assert.equal(b0.y, layout.plotY);
  assert.ok(Math.abs(b1.height - layout.plotH * 0.5) < 0.2);
  assert.equal(b2.height, 0);
  assert.equal(b2.value, null);
});

test("live low-sample default selection excludes low_sample models when sufficient models exist", () => {
  const mixed = [
    { key: "s1", low_sample: false },
    { key: "s2", low_sample: false },
    { key: "l1", low_sample: true },
    { key: "l2", low_sample: true },
  ];
  const partitioned = partitionLiveModelsBySample(mixed);
  assert.deepEqual(partitioned.sufficient.map((m) => m.key), ["s1", "s2"]);
  assert.deepEqual(partitioned.lowSample.map((m) => m.key), ["l1", "l2"]);

  assert.deepEqual([...resolveLiveDefaultSelection(mixed)], ["s1", "s2"]);
  assert.deepEqual([...resolveLiveEffectiveSelection(mixed, null)], ["s1", "s2"]);
  assert.equal(resolveLowSampleExpanded(mixed, null), false);
  assert.equal(resolveLowSampleExpanded(mixed, true), true);
  assert.equal(resolveLowSampleExpanded(mixed, false), false);

  // Explicit override can add/remove individual low-sample models and drops stale keys.
  assert.deepEqual(
    [...resolveLiveEffectiveSelection(mixed, new Set(["s1", "l2", "stale"]))],
    ["s1", "l2"],
  );
  assert.deepEqual([...resolveLiveEffectiveSelection(mixed, new Set())], []);

  // Resetting override (e.g. role/days switch) restores sufficient-only default.
  assert.deepEqual([...resolveLiveEffectiveSelection(mixed, null)], ["s1", "s2"]);
});

test("live low-sample fallback selects all models and auto-expands when no sufficient model exists", () => {
  const onlyLow = [
    { key: "l1", low_sample: true },
    { key: "l2", low_sample: true },
  ];
  assert.deepEqual([...resolveLiveDefaultSelection(onlyLow)], ["l1", "l2"]);
  assert.deepEqual([...resolveLiveEffectiveSelection(onlyLow, null)], ["l1", "l2"]);
  assert.equal(resolveLowSampleExpanded(onlyLow, null), true);
  assert.equal(resolveLowSampleExpanded(onlyLow, false), false);

  // Select-all target covers all models even if user manually collapsed the fallback set.
  const target = resolveLiveSelectAllTarget(onlyLow, false);
  assert.equal(target.sufficientOnly, false);
  assert.deepEqual([...target.keys], ["l1", "l2"]);

  // Empty model list stays empty and collapsed.
  assert.deepEqual([...resolveLiveDefaultSelection([])], []);
  assert.equal(resolveLowSampleExpanded([], null), false);
});

test("resolveLiveSelectAllTarget follows collapsed vs expanded scope for mixed sets", () => {
  const mixed = [
    { key: "s1", low_sample: false },
    { key: "l1", low_sample: true },
    { key: "l2", low_sample: true },
  ];

  const collapsedTarget = resolveLiveSelectAllTarget(mixed, false);
  assert.equal(collapsedTarget.sufficientOnly, true);
  assert.deepEqual([...collapsedTarget.keys], ["s1"]);

  const expandedTarget = resolveLiveSelectAllTarget(mixed, true);
  assert.equal(expandedTarget.sufficientOnly, false);
  assert.deepEqual([...expandedTarget.keys], ["s1", "l1", "l2"]);
});

test("live default selection recomputeLiveModels ranks only sufficient models until low-sample is added", () => {
  const models = [
    {
      key: "low_top", label: "Low Top", tool: "agy", model: "fast", effort: "", ultracode: false,
      n: 2, low_sample: true, first_pass_rate: 1.0, intervention_rate: 0.0, ci_pass_rate: 1.0,
      new_tokens_mean: 500, duration_s_mean: 20, counts: {}, radar: {}, score: 0,
    },
    {
      key: "suf_a", label: "Suf A", tool: "claude", model: "opus", effort: "high", ultracode: false,
      n: 25, low_sample: false, first_pass_rate: 0.9, intervention_rate: 0.1, ci_pass_rate: 0.9,
      new_tokens_mean: 2000, duration_s_mean: 100, counts: {}, radar: {}, score: 0,
    },
    {
      key: "suf_b", label: "Suf B", tool: "codex", model: "gpt-5", effort: "medium", ultracode: false,
      n: 18, low_sample: false, first_pass_rate: 0.7, intervention_rate: 0.3, ci_pass_rate: 0.8,
      new_tokens_mean: 1500, duration_s_mean: 80, counts: {}, radar: {}, score: 0,
    },
  ];
  const initialSelected = resolveLiveEffectiveSelection(models, null);
  const initialRanked = recomputeLiveModels(models, workAxes, initialSelected);
  assert.deepEqual(initialRanked.map((m) => [m.key, m.rank]), [["suf_a", 1], ["suf_b", 2]]);

  const withLow = new Set(initialSelected);
  withLow.add("low_top");
  const expandedRanked = recomputeLiveModels(models, workAxes, withLow);
  assert.equal(expandedRanked[0].key, "low_top");
  assert.equal(expandedRanked[0].rank, 1);
  assert.equal(expandedRanked.length, 3);
});
