import assert from "node:assert/strict";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { test } from "node:test";
import { createServer } from "vite";

test("Milestones List filters empty teammate milestones and collapses completed/closed ones", async () => {
  const vite = await createServer({ appType: "custom", server: { middlewareMode: true, ws: false, watch: null } });
  try {
    const { List, Milestones, isMilestoneFinished, isMilestoneVisible } = await vite.ssrLoadModule("/src/views/Milestones.tsx");
    const { createNoopBoardActions } = await vite.ssrLoadModule("/src/components/TicketCard.tsx");
    const { indexState, milestones } = await vite.ssrLoadModule("/src/lib.ts");

    const baseTicket = {
      url: "https://example.com/t",
      project_gid: "notion:app",
      project_name: "App",
      section: null,
      parent_gid: null,
      parent_name: null,
      parent_url: null,
      milestone_error: null,
      due_on: null,
      tags: "[]",
      has_tag: 1,
      deps_json: "[]",
      open_deps: 0,
      completed: 0,
      assigned: 1,
      repo_override: "app",
      skip: 0,
      approve_requested_at: null,
      approve_error: null,
      reply: null,
      check_override: null,
      check_override_sha: null,
      review_override: null,
      review_override_sha: null,
      in_milestone: 0,
      ms_done_at: null,
      done_at: null,
      asana_modified_at: null,
    };

    const s = {
      meta: {
        last_sync: null,
        last_scan: null,
        settings: { asana_tag: "tp", milestone_tag: "tp-milestone" },
        release_hold: false,
        next_release_at: "",
        rules: {},
        modes: {},
        last_diff_scan: null,
        version: { current: "v0", update: null },
      },
      staging_diffs: [],
      tickets: [
        // Teammate/empty Asana-style milestone parent with no subtasks and no ms: tickets -> hidden by isMilestoneVisible
        { ...baseTicket, gid: "as-empty", key: "AS-EMPTY", name: "타인 빈 마일스톤", tags: JSON.stringify(["tp-milestone"]), stage: "open" },
        // Active milestone with subtask + ms: ticket
        { ...baseTicket, gid: "notion:sub-1", key: "NT-SUB1", name: "진행 하위 작업", stage: "in_progress", parent_gid: "notion:ms-active", parent_name: "진행 마일스톤", in_milestone: 1 },
        { ...baseTicket, gid: "ms:notion:ms-active:app", key: "NT-MS1-app", name: "진행 마일스톤 · app 마일스톤", stage: "collecting", parent_gid: "notion:ms-active", parent_name: "진행 마일스톤", in_milestone: 1 },
        // Completed milestone
        { ...baseTicket, gid: "ms:notion:ms-done:app", key: "NT-MS2-app", name: "완료된 항목 A · app 마일스톤", stage: "done", completed: 1, parent_gid: "notion:ms-done", parent_name: "완료된 항목 A", in_milestone: 1 },
        // Closed (deleted/archived) milestone
        { ...baseTicket, gid: "ms:notion:ms-closed:app", key: "NT-MS3-app", name: "닫힌 항목 B · app 마일스톤", stage: "closed", assigned: 0, completed: 0, parent_gid: "notion:ms-closed", parent_name: "닫힌 항목 B", in_milestone: 1 },
      ],
      runs: [],
      prs: [],
      staged_pr_urls: {},
      repos: [{ name: "app", path: "/tmp/app", github: "example/app", description: null, agent: { tool: "codex", model: null }, checks: [], ci: false, deploy: null, max_rework: 3 }],
      project_map: [{ project_id: "app", project_gid: "notion:app", project_name: "App", repo: "app", role: "app", is_default: 1, confidence: null, note: null }],
      releases: [],
      dev_servers: [],
    };

    const msList = milestones(s);
    const byGid = Object.fromEntries(msList.map((m) => [m.gid, m]));
    assert.equal(isMilestoneVisible(byGid["as-empty"]), false);
    assert.equal(isMilestoneVisible(byGid["notion:ms-active"]), true);
    assert.equal(isMilestoneVisible(byGid["notion:ms-done"]), true);
    assert.equal(isMilestoneVisible(byGid["notion:ms-closed"]), true);

    assert.equal(isMilestoneFinished(byGid["notion:ms-active"]), false);
    assert.equal(isMilestoneFinished(byGid["notion:ms-done"]), true);
    assert.equal(isMilestoneFinished(byGid["notion:ms-closed"]), true);
    assert.equal(
      isMilestoneFinished({
        gid: "notion:ms-round2",
        name: "2회차 마일스톤",
        url: null,
        project: "App",
        ms: [s.tickets[3]],
        subtasks: [{ ...baseTicket, gid: "notion:sub-2", key: "NT-SUB2", name: "2회차 하위 작업", stage: "queued" }],
      }),
      false,
    );
    assert.equal(
      isMilestoneFinished({
        gid: "notion:ms-skipped",
        name: "건너뛴 마일스톤",
        url: null,
        project: "App",
        ms: [],
        subtasks: [{ ...baseTicket, gid: "notion:sub-skip", key: "NT-SKIP", name: "건너뛴 하위 작업", stage: "skipped" }],
      }),
      true,
    );

    const I = indexState(s);
    const listHtml = renderToStaticMarkup(createElement(List, { s, I }));
    assert.doesNotMatch(listHtml, /타인 빈 마일스톤/);
    assert.match(listHtml, /진행 마일스톤/);
    assert.match(listHtml, /완료 · 닫힘 마일스톤.*2.*눌러서 펼치기/s);
    assert.match(listHtml, /aria-expanded="false"/);
    assert.doesNotMatch(listHtml, /완료된 항목 A/);
    assert.doesNotMatch(listHtml, /닫힌 항목 B/);

    // Only finished/closed milestones -> empty active message + collapsed finished section
    const doneOnlyState = {
      ...s,
      tickets: s.tickets.filter((t) => t.parent_gid !== "notion:ms-active"),
    };
    const doneOnlyHtml = renderToStaticMarkup(createElement(List, { s: doneOnlyState, I: indexState(doneOnlyState) }));
    assert.match(doneOnlyHtml, /진행 중인 마일스톤이 없어요/);
    assert.match(doneOnlyHtml, /완료 · 닫힘 마일스톤/);

    // Closed milestone detail hides 마일스톤 작업 완료 and dev 서버, and adapts back link to history
    const noop = () => {};
    const detailProps = { actions: createNoopBoardActions(), onMilestoneDone: noop, onReload: noop };
    const closedDetailHtml = renderToStaticMarkup(createElement(Milestones, { s, I, projects: null, sub: "notion:ms-closed", ...detailProps }));
    assert.match(closedDetailHtml, /닫힌 항목 B/);
    assert.match(closedDetailHtml, /← 마일스톤 목록/);
    assert.doesNotMatch(closedDetailHtml, /<button[^>]*>마일스톤 작업 완료<\/button>|dev 서버/);

    // Active milestone detail renders 4-step stepper, compact dev badge, and TicketCard pause action
    const activeDetailHtml = renderToStaticMarkup(createElement(Milestones, { s, I, projects: null, sub: "notion:ms-active", ...detailProps }));
    assert.match(activeDetailHtml, /1·하위작업 완료율/);
    assert.match(activeDetailHtml, /2·작업 완료/);
    assert.match(activeDetailHtml, /3·PR·AI 리뷰/);
    assert.match(activeDetailHtml, /4·staging 승인/);
    assert.match(activeDetailHtml, /aria-current="step"/);
    assert.match(activeDetailHtml, /\.env · 포트 자동 점검/);
    assert.doesNotMatch(activeDetailHtml, /'마일스톤 작업 완료'를 누르면/);
    assert.doesNotMatch(activeDetailHtml, /띄우기 전에 \.env와 포트를 점검해요/);
    assert.match(activeDetailHtml, /진행 하위 작업/);
    assert.match(activeDetailHtml, /일시정지/);

    // Empty state shows source-specific condition chips + create CTA (no long 3-source prose)
    const emptyState = { ...s, tickets: [] };
    const emptyI = indexState(emptyState);
    const ghEmptyHtml = renderToStaticMarkup(createElement(List, { s: emptyState, I: emptyI, project: { id: "gh-proj", name: "GH", source: "github", repos: [] } }));
    assert.match(ghEmptyHtml, /라벨: tp-milestone/);
    assert.match(ghEmptyHtml, /sub-issue 연결/);
    assert.match(ghEmptyHtml, /마일스톤 만들기/);
    assert.doesNotMatch(ghEmptyHtml, /Asana에서는/);
    assert.doesNotMatch(ghEmptyHtml, /Notion에서는/);

    const notionEmptyHtml = renderToStaticMarkup(createElement(List, { s: emptyState, I: emptyI, project: { id: "nt-proj", name: "NT", source: "notion", repos: [] } }));
    assert.match(notionEmptyHtml, /마일스톤 DB/);
    assert.match(notionEmptyHtml, /관계형 행 연결/);
    assert.match(notionEmptyHtml, /마일스톤 만들기/);
    assert.doesNotMatch(notionEmptyHtml, /GitHub에서는/);

    const asanaEmptyHtml = renderToStaticMarkup(createElement(List, { s: emptyState, I: emptyI, project: { id: "as-proj", name: "AS", source: "asana", repos: [] } }));
    assert.match(asanaEmptyHtml, /태그: tp-milestone/);
    assert.match(asanaEmptyHtml, /하위 태스크 연결/);
    assert.match(asanaEmptyHtml, /마일스톤 만들기/);
    assert.doesNotMatch(asanaEmptyHtml, /GitHub에서는/);

    const withBackDetailHtml = renderToStaticMarkup(createElement(Milestones, { s, I, projects: null, sub: "notion:ms-closed", canGoBack: true, ...detailProps }));
    assert.match(withBackDetailHtml, /← 돌아가기/);

    const missingDirectHtml = renderToStaticMarkup(createElement(Milestones, { s, I, projects: null, sub: "notion:missing", canGoBack: false, ...detailProps }));
    assert.match(missingDirectHtml, />목록으로<\/a>/);
    const missingWithBackHtml = renderToStaticMarkup(createElement(Milestones, { s, I, projects: null, sub: "notion:missing", canGoBack: true, ...detailProps }));
    assert.match(missingWithBackHtml, />돌아가기<\/button>/);

    const { milestoneBackLabel, navigateMilestoneBack } = await vite.ssrLoadModule("/src/views/Milestones.tsx");
    assert.equal(milestoneBackLabel(false), "← 마일스톤 목록");
    assert.equal(milestoneBackLabel(true), "← 돌아가기");

    const navEvents = [];
    assert.equal(
      navigateMilestoneBack(false, () => navEvents.push("back"), () => navEvents.push("list")),
      "list",
    );
    assert.equal(
      navigateMilestoneBack(true, () => navEvents.push("back"), () => navEvents.push("list")),
      "back",
    );
    assert.deepEqual(navEvents, ["list", "back"]);

    // Other-assignee unfinished subtasks warning renders count, items, assignees, status, and confirmation actions
    const { OtherSubtasksWarning } = await vite.ssrLoadModule("/src/views/Milestones.tsx");
    const warningHtml = renderToStaticMarkup(
      createElement(OtherSubtasksWarning, {
        count: 2,
        subtasks: [
          {
            gid: "notion:ext-1",
            key: "NT-EXT1",
            title: "타 담당자 API 구현",
            url: "https://notion.so/ext1",
            status: "진행 중",
            assignees: ["서준"],
          },
          {
            gid: "notion:ext-2",
            key: "NT-EXT2",
            title: "미배정 검토",
            url: null,
            status: null,
            assignees: [],
          },
        ],
        onConfirm: noop,
        onCancel: noop,
      }),
    );
    assert.match(warningHtml, /다른 담당자 작업 2개 진행 중/);
    assert.match(warningHtml, /타 담당자 API 구현/);
    assert.match(warningHtml, /https:\/\/notion\.so\/ext1/);
    assert.match(warningHtml, /서준 · 진행 중/);
    assert.match(warningHtml, /미배정 검토/);
    assert.match(warningHtml, /담당자 없음/);
    assert.match(warningHtml, /그래도 작업 완료/);
    assert.match(warningHtml, /취소/);

    // milestoneDone API helper throws OtherSubtasksConflict on 409 and sends force:true on confirmation
    const { OtherSubtasksConflict, milestoneDone } = await vite.ssrLoadModule("/src/api.ts");
    const origFetch = globalThis.fetch;
    const calls = [];
    try {
      globalThis.fetch = async (url, init) => {
        calls.push({ url, body: JSON.parse(init.body) });
        if (!calls.at(-1).body.force) {
          return new Response(
            JSON.stringify({
              error: "다른 담당자 작업 1개 진행 중",
              code: "other_subtasks_in_progress",
              count: 1,
              other_subtasks: [
                { gid: "notion:ext-1", key: "NT-EXT1", title: "타 담당자 작업", url: null, status: "진행 중", assignees: ["서준"] },
              ],
            }),
            { status: 409, headers: { "Content-Type": "application/json" } },
          );
        }
        return new Response(JSON.stringify({ ok: true }), { status: 200, headers: { "Content-Type": "application/json" } });
      };
      await assert.rejects(
        () => milestoneDone("notion:ms-active", false),
        (err) => err instanceof OtherSubtasksConflict && err.count === 1 && err.subtasks[0].title === "타 담당자 작업",
      );
      await milestoneDone("notion:ms-active", false, true);
      assert.deepEqual(calls, [
        { url: "/api/milestone-done", body: { parent: "notion:ms-active", cancel: false } },
        { url: "/api/milestone-done", body: { parent: "notion:ms-active", cancel: false, force: true } },
      ]);
    } finally {
      globalThis.fetch = origFetch;
    }
  } finally {
    await vite.close();
  }
});
