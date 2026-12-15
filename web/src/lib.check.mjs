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

test("groupBoardTickets and formatRepoBadges consolidate collecting and ms_hold milestone tickets", async () => {
  const vite = await createServer({ appType: "custom", server: { middlewareMode: true, ws: false, watch: null } });
  try {
    const { formatRepoBadges, groupBoardTickets } = await vite.ssrLoadModule("/src/lib.ts");

    assert.deepEqual(formatRepoBadges(["29_App_Alpha", "30_App_Beta"]), [
      { repo: "29_App_Alpha", label: "Alpha" },
      { repo: "30_App_Beta", label: "Beta" },
    ]);
    assert.deepEqual(formatRepoBadges(["29_Old_Api", "30_New_Api", "31_Web"]), [
      { repo: "29_Old_Api", label: "29_Old_Api" },
      { repo: "30_New_Api", label: "30_New_Api" },
      { repo: "31_Web", label: "Web" },
    ]);

    const parent = {
      gid: "notion:ms-1",
      key: "NT-10",
      name: "chatbot - 2차 - QA",
      url: "https://notion.so/ms-1",
      project_gid: "proj-1",
      project_name: "Chatbot",
      due_on: "2026-12-20",
      stage: "open",
    };
    const msAlpha = {
      gid: "ms:notion:ms-1:29_App_Alpha",
      key: "NT-10-29_App_Alpha",
      name: "chatbot - 2차 - QA · Alpha 마일스톤",
      url: "https://notion.so/ms-1",
      project_gid: "proj-1",
      project_name: "Chatbot",
      parent_gid: "notion:ms-1",
      parent_name: "chatbot - 2차 - QA",
      parent_url: "https://notion.so/ms-1",
      repo_override: "29_App_Alpha",
      due_on: null,
      stage: "collecting",
    };
    const msBeta = {
      ...msAlpha,
      gid: "ms:notion:ms-1:30_App_Beta",
      key: "NT-10-30_App_Beta",
      name: "chatbot - 2차 - QA · Beta 마일스톤",
      repo_override: "30_App_Beta",
      due_on: "2026-12-18",
    };
    const normal = {
      gid: "notion:task-1",
      key: "NT-11",
      name: "일반 티켓",
      url: "https://notion.so/task-1",
      project_gid: "proj-1",
      project_name: "Chatbot",
      parent_gid: null,
      due_on: "2026-12-25",
      stage: "queued",
    };
    const otherMs = {
      gid: "ms:notion:ms-2:29_App_Alpha",
      key: "NT-20-29_App_Alpha",
      name: "다른 마일스톤 · Alpha 마일스톤",
      url: "https://notion.so/ms-2",
      project_gid: "proj-1",
      project_name: "Chatbot",
      parent_gid: "notion:ms-2",
      parent_name: "다른 마일스톤",
      repo_override: "29_App_Alpha",
      due_on: null,
      stage: "ms_hold",
    };
    const otherMsBeta = {
      ...otherMs,
      gid: "ms:notion:ms-2:30_App_Beta",
      key: "NT-20-30_App_Beta",
      name: "다른 마일스톤 · Beta 마일스톤",
      repo_override: "30_App_Beta",
    };
    const postPrStages = ["pr_open", "reviewed", "conflict", "rework", "approving", "staged", "deploying"];
    const postPrTickets = postPrStages.map((stage, i) => ({
      ...msAlpha,
      gid: `ms:notion:ms-3:repo_${i}`,
      key: `NT-30-repo_${i}`,
      parent_gid: "notion:ms-3",
      parent_name: "PR 열린 마일스톤",
      repo_override: `repo_${i}`,
      stage,
    }));

    const s = { tickets: [parent, msBeta, msAlpha, normal, otherMs, otherMsBeta, ...postPrTickets] };
    const grouped = groupBoardTickets(s, [msBeta, msAlpha, normal, otherMs, otherMsBeta, ...postPrTickets]);
    assert.equal(grouped.length, 3 + postPrTickets.length);
    assert.equal(grouped[0].kind, "milestone");
    assert.equal(grouped[0].stage, "collecting");
    assert.equal(grouped[0].group.title, "chatbot - 2차 - QA");
    assert.equal(grouped[0].group.key, "NT-10");
    assert.equal(grouped[0].group.dueOn, "2026-12-18");
    assert.deepEqual(grouped[0].group.repos, ["29_App_Alpha", "30_App_Beta"]);
    assert.equal(grouped[1].kind, "ticket");
    assert.equal(grouped[1].ticket.gid, "notion:task-1");
    assert.equal(grouped[2].kind, "milestone");
    assert.equal(grouped[2].stage, "ms_hold");
    assert.deepEqual(grouped[2].group.repos, ["29_App_Alpha", "30_App_Beta"]);
    for (let i = 0; i < postPrTickets.length; i++) {
      assert.equal(grouped[3 + i].kind, "ticket");
      assert.equal(grouped[3 + i].ticket.gid, postPrTickets[i].gid);
    }
  } finally {
    await vite.close();
  }
});
