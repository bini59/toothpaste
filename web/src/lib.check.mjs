import assert from "node:assert/strict";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { test } from "node:test";
import { createServer } from "vite";

const VALID_STATUSES = new Set(["draft", "warning", "danger", "success", "info"]);

test("STAGES, StageBadge, VERDICT, and stage groupings are exhaustive", async () => {
  const vite = await createServer({ appType: "custom", server: { middlewareMode: true, ws: false, watch: null } });
  try {
    const {
      BLOCKED_COLUMN,
      BOARD,
      DROPPABLE,
      LIVE_RELEASE,
      MILESTONE_COLS,
      PENDING,
      STAGES,
      VERDICT,
    } = await vite.ssrLoadModule("/src/lib.ts");
    const { StageBadge } = await vite.ssrLoadModule("/src/components/StageBadge.tsx");

    const allStages = Object.keys(STAGES);
    assert.ok(allStages.length > 0, "STAGES must not be empty");
    const stageSet = new Set(allStages);

    for (const stage of allStages) {
      const [label, status] = STAGES[stage];
      assert.ok(typeof label === "string" && label.trim().length > 0, `STAGES[${stage}] label missing`);
      assert.notEqual(label, stage, `STAGES[${stage}] must be localized, not raw key`);
      assert.ok(VALID_STATUSES.has(status), `STAGES[${stage}] invalid status: ${status}`);

      const html = renderToStaticMarkup(createElement(StageBadge, { stage }));
      assert.ok(html.includes(`ui-badge-${status}`), `StageBadge(${stage}) missing status class ui-badge-${status}`);
      assert.ok(html.includes(`>${label}<`), `StageBadge(${stage}) missing rendered label ${label}`);
    }

    const verdictKeys = Object.keys(VERDICT);
    assert.equal(verdictKeys.length, 3, "VERDICT must cover all 3 review verdicts");
    for (const verdict of verdictKeys) {
      const [label, status] = VERDICT[verdict];
      assert.ok(typeof label === "string" && label.trim().length > 0);
      assert.ok(VALID_STATUSES.has(status), `VERDICT[${verdict}] invalid status: ${status}`);
    }

    for (const group of [PENDING, DROPPABLE, BLOCKED_COLUMN.stages]) {
      for (const stage of group) {
        assert.ok(stageSet.has(stage), `Unknown stage ${stage} in lib grouping`);
      }
    }

    const boardStages = new Set();
    for (const col of BOARD) {
      for (const stage of col.stages) {
        assert.ok(stageSet.has(stage), `Unknown stage ${stage} in BOARD`);
        assert.ok(!boardStages.has(stage), `Duplicate stage ${stage} in BOARD`);
        boardStages.add(stage);
      }
    }
    assert.deepEqual(
      new Set([...boardStages, "open", "skipped"]),
      stageSet,
      "BOARD must cover all stages except open and skipped",
    );

    const milestoneStages = new Set();
    for (const col of MILESTONE_COLS) {
      for (const stage of col.stages) {
        assert.ok(stageSet.has(stage), `Unknown stage ${stage} in MILESTONE_COLS`);
        assert.ok(!milestoneStages.has(stage), `Duplicate stage ${stage} in MILESTONE_COLS`);
        milestoneStages.add(stage);
      }
    }
    assert.deepEqual(
      new Set([...milestoneStages, "ms_hold"]),
      stageSet,
      "MILESTONE_COLS must cover all stages except ms_hold",
    );

    assert.ok(LIVE_RELEASE.length > 0);
  } finally {
    await vite.close();
  }
});
