import assert from "node:assert/strict";
import { createElement } from "react";
import { QueryClientProvider } from "@tanstack/react-query";
import { renderToStaticMarkup } from "react-dom/server";
import { test } from "node:test";
import { createServer } from "vite";

test("project blocked tab follows the board and keeps resolved ticket links", async () => {
  const vite = await createServer({ appType: "custom", server: { middlewareMode: true, ws: false, watch: null } });
  const clients = [];
  try {
    const { Projects } = await vite.ssrLoadModule("/src/views/Projects.tsx");
    const { createQueryClient } = await vite.ssrLoadModule("/src/app/query.ts");
    const { TicketDetail } = await vite.ssrLoadModule("/src/views/BlockedTickets.tsx");
    const { TicketCard, createNoopBoardActions } = await vite.ssrLoadModule("/src/components/TicketCard.tsx");
    const { blockedTicketHref, parseHash } = await vite.ssrLoadModule("/src/app/navigation.ts");
    const { blockedTickets, indexState } = await vite.ssrLoadModule("/src/lib.ts");
    const demo = { id: "demo", name: "Demo", repos: [{ name: "shared" }], repo: "shared", path_ok: true };
    const other = { ...demo, id: "other", name: "Other" };
    const question = { gid: "gh:example/shared#1", key: "SHARED-1", name: "답변이 필요한 작업", stage: "blocked", project_gid: "100", repo_override: "shared" };
    const setup = { gid: "2", key: "SHARED-2", name: "설정이 필요한 작업", stage: "needs_staging", repo_override: "shared", project_gid: "100",
      in_milestone: 1, parent_gid: "parent", staging_config_error: "staging 머지를 설정하세요." };
    const hidden = { ...question, gid: "3", parent_gid: "parent", in_milestone: 1 };
    const elsewhere = { ...question, gid: "4", project_gid: "200", stage: "milestone_error" };
    const s = {
      tickets: [question, setup, hidden, elsewhere],
      project_map: [{ project_gid: "100", project_id: "demo", repo: "shared" }, { project_gid: "200", project_id: "other", repo: "shared" }],
      runs: [{ ticket_gid: question.gid, repo: "shared", ws_comment: "BLOCKED: 어느 설정을 사용할까요?" }],
      prs: [{ ticket_gid: question.gid, repo: "shared", number: 5, state: "OPEN", staging_deploy_error: "PR 배포 설정을 확인하세요." }],
      repos: [{ name: "shared" }], meta: {},
    };
    const I = indexState(s);
    const questionHref = blockedTicketHref(demo.id, question.gid);
    const setupHref = blockedTicketHref(demo.id, setup.gid);
    const actions = createNoopBoardActions();
    const render = (hash) => {
      const client = createQueryClient();
      clients.push(client);
      return renderToStaticMarkup(createElement(
        QueryClientProvider,
        { client },
        createElement(Projects, { s, I, sub: parseHash(hash).sub, list: [demo, other], starred: [], actions }),
      ));
    };

    assert.deepEqual(blockedTickets(s, I, demo).map((t) => t.gid), [question.gid, setup.gid]);
    assert.deepEqual(blockedTickets(s, I, other).map((t) => t.gid), [elsewhere.gid]);
    const list = render("#projects/demo/blocked");
    assert.match(list, /채팅<\/a>.*막힘 2<\/a>.*보드<\/a>/s);
    assert(list.includes(`href="${questionHref}"`));
    assert(list.includes(`href="${setupHref}"`));
    assert.match(render(questionHref), /작업 기록을 불러오는 중/);

    const card = (t, projects = [demo, other]) =>
      renderToStaticMarkup(createElement(TicketCard, { t, s, I, projects, actions }));
    const blockedCard = card(question);
    assert(blockedCard.includes(`href="${questionHref}"`));
    assert.match(blockedCard, /막힘 채팅 열기.*그만두기/s);
    assert.doesNotMatch(blockedCard, /PR 배포 설정을 확인하세요/);
    assert.doesNotMatch(blockedCard, /어느 설정을 사용할까요|<textarea/);
    const pending = { ...question, reply: "대기 중인 답장 본문" };
    assert.doesNotMatch(card(pending), /대기 중인 답장 본문|그만두기|<textarea/);
    const setupCard = card(setup);
    assert(setupCard.includes(`href="${setupHref}"`));
    assert.doesNotMatch(setupCard, /staging 머지를 설정하세요|<textarea/);
    assert(card(hidden).includes(`href="${blockedTicketHref(demo.id, hidden.gid)}"`));
    for (const projects of [[], null]) {
      assert.match(card(question, projects), /<details[^>]*><summary[^>]*>막힘 확인.*어느 설정을 사용할까요.*답장하고 재실행.*그만두기/s);
      assert.match(card(pending, projects), /막힘 확인.*재실행 대기.*답장 취소/s);
      const milestoneFallback = card(setup, projects);
      assert.match(milestoneFallback, /막힘 확인.*staging 머지를 설정하세요/s);
      assert.doesNotMatch(milestoneFallback, /답장하고 재실행|답장 취소/);
    }

    const detail = (history, settingsHref = "#projects/demo/settings") => renderToStaticMarkup(createElement(TicketDetail, { history, settingsHref }));
    const pr = "https://github.com/example/shared/pull/5";
    const timeline = [
      { id: "instruction", category: "message", kind: "instruction", text: "작업 지시 본문", data: {} },
      { id: "pr:5", category: "result", kind: "pr", text: "작업 PR", data: { url: pr, number: 5 } },
      { id: "review:1", category: "result", kind: "review", text: "리뷰 요약", data: { pr_url: pr, comment_url: `${pr}#issuecomment-3`, verdict: "changes" } },
      { id: "block:1", category: "message", kind: "block", text: "**어느 설정을 사용할까요?**", data: {} },
    ];
    const current_block = { record_id: "block:1", can_reply: true, configuration_error: false, reply_pending: false };
    const history = { project: demo.id, ticket: question, current_block, timeline };
    const open = detail(history);
    assert.match(open, /작업 지시 본문.*작업 PR.*리뷰 요약.*<strong>어느 설정을 사용할까요\?<\/strong>.*답장하고 재실행/s);
    assert(open.includes(`${pr}#issuecomment-3`));
    assert.match(open, /data-record-id="block:1" class="border-l-2/);

    current_block.reply_pending = true;
    timeline.push({ id: "event:4", category: "message", kind: "reply", text: "기본 설정을 사용하세요.", data: { block_id: "block:1" } });
    assert.match(detail(history), /기본 설정을 사용하세요.*재실행 대기.*답장 취소/s);
    const config = detail({ project: demo.id, ticket: setup,
      current_block: { record_id: "configuration:staging", can_reply: false, configuration_error: true, reply_pending: false },
      timeline: [{ id: "configuration:staging", category: "system", kind: "configuration", text: setup.staging_config_error, data: {} }],
    }, "#projects/demo/settings/shared/deploy");
    assert(config.includes('href="#projects/demo/settings/shared/deploy"'));
    assert.match(config, /staging 머지를 설정하세요/);
    assert.doesNotMatch(config, /답장하고 재실행|답장 취소/);

    const blockedBySettings = detail({
      ...history,
      current_block: { record_id: "configuration:milestone", can_reply: false, configuration_error: true, reply_pending: true },
      timeline: [...timeline, { id: "configuration:milestone", category: "system", kind: "configuration", text: "마일스톤 연결을 확인하세요.", data: {} }],
    }, "#projects/demo/settings");
    assert.match(blockedBySettings, /마일스톤 연결을 확인하세요.*관련 설정 열기.*재실행 대기.*답장 취소/s);
    assert.doesNotMatch(blockedBySettings, /답장하고 재실행/);

    question.stage = "in_progress";
    setup.stage = "queued";
    const resolved = render(questionHref);
    assert.doesNotMatch(resolved, /막힘 [0-9]+<\/a>/);
    const resolvedDetail = detail({ ...history, current_block: null });
    assert.doesNotMatch(resolvedDetail, /답장 취소|답장하고 재실행/);
    assert.match(resolvedDetail, /현재 막힘이 해소됐어요.*어느 설정을 사용할까요\?.*기본 설정을 사용하세요/s);
  } finally {
    for (const client of clients) client.clear();
    await vite.close();
  }
});

test("ticket card uses minimal layout, uniform height, and full-width actions", async () => {
  const vite = await createServer({ appType: "custom", server: { middlewareMode: true, ws: false, watch: null } });
  try {
    const { TicketCard, createNoopBoardActions } = await vite.ssrLoadModule("/src/components/TicketCard.tsx");
    const { ConfirmButton } = await vite.ssrLoadModule("/src/components/ConfirmButton.tsx");
    const { Milestones } = await vite.ssrLoadModule("/src/views/Milestones.tsx");
    const { indexState } = await vite.ssrLoadModule("/src/lib.ts");

    const demo = { id: "demo", name: "Demo", repos: [{ name: "shared" }], repo: "shared", path_ok: true };
    const noop = () => {};
    const actions = createNoopBoardActions();
    const baseRule = {
      modes: ["staging", "direct", "promote"],
      staging: { branch: "staging" },
      prod: { branch: "main", pipeline: "deploy" },
      train: true,
    };

    const tickets = [
      {
        gid: "t-queued",
        key: "TP-1",
        name: "매우 긴 티켓 제목을 두 줄까지만 표시하고 전체 제목은 툴팁으로 제공합니다",
        url: "https://example.com/TP-1",
        stage: "queued",
        due_on: "2020-01-01",
        project_gid: "100",
        project_name: "Demo Project",
        repo_override: "shared",
        parent_gid: "ms-1",
        parent_name: "마일스톤 A",
        in_milestone: 1,
        deps_json: JSON.stringify([{ name: "선행 티켓", completed: false }]),
      },
      { gid: "t-needs-repo", key: "TP-2", name: "레포 선택", stage: "needs_repo", project_gid: "100" },
      { gid: "t-skipped", key: "TP-3", name: "건너뜀 티켓", stage: "skipped", project_gid: "100" },
      {
        gid: "t-reviewed-ok",
        key: "TP-4",
        name: "리뷰 완료 티켓",
        stage: "reviewed",
        project_gid: "100",
        check_override: "긴급 배포 사유",
        check_override_sha: "abc1234",
        review_override: "리뷰 무시 사유",
        review_override_sha: "abc1234",
      },
      { gid: "t-reviewed-gate", key: "TP-5", name: "게이트 실패 티켓", stage: "reviewed", project_gid: "100", approve_error: "머지 충돌" },
      { gid: "t-reviewed-approvable", key: "TP-5A", name: "승인 가능 티켓", stage: "reviewed", project_gid: "100" },
      { gid: "t-reviewed-changes", key: "TP-6", name: "수정 요청 티켓", stage: "reviewed", project_gid: "100" },
      { gid: "t-pr-fail", key: "TP-7", name: "검사 실패 티켓", stage: "pr_open", project_gid: "100" },
      { gid: "t-approving", key: "TP-8", name: "승인 진행 티켓", stage: "approving", project_gid: "100", approve_requested_at: "2026-12-10T00:00:00Z" },
      { gid: "t-deploying", key: "TP-8A", name: "배포 진행 티켓", stage: "deploying", project_gid: "100" },
      { gid: "t-staged", key: "TP-9", name: "배포 대기 티켓", stage: "staged", project_gid: "100" },
      { gid: "t-milestone", key: "TP-10", name: "마일스톤 합침", stage: "milestone", project_gid: "100" },
      { gid: "t-ms-hold", key: "TP-11", name: "마일스톤 홀드", stage: "ms_hold", project_gid: "100", parent_gid: "ms-1" },
      { gid: "ms:gh:example/shared#99:shared", key: "MS-1", name: "마일스톤 대기 카드", stage: "ms_hold", project_gid: "100", parent_gid: "gh:example/shared#99", parent_name: "마일스톤 99" },
      { gid: "ms:ms-1:shared", key: "MS-2", name: "마일스톤 진행 카드", stage: "collecting", project_gid: "100", parent_gid: "ms-1", parent_name: "마일스톤 A" },
      { gid: "t-merged", key: "TP-12", name: "머지됨", stage: "merged", project_gid: "100" },
      { gid: "t-blocked", key: "TP-13", name: "막힘 카드", stage: "blocked", project_gid: "100", milestone_error: "마일스톤 오류" },
      { gid: "t-blocked-pending", key: "TP-14", name: "막힘 답장 대기", stage: "blocked", project_gid: "100", reply: "답장 완료" },
    ];

    const s = {
      tickets,
      project_map: [{ project_gid: "100", project_id: "demo", repo: "shared" }],
      runs: [
        { ticket_gid: "t-queued", repo: "shared", worktree_name: "tp-1", ws_comment: "작업 메모 내용" },
        { ticket_gid: "t-blocked", repo: "shared", worktree_name: "tp-13", ws_comment: "질문 있음" },
      ],
      prs: [
        {
          ticket_gid: "t-reviewed-ok",
          repo: "shared",
          number: 11,
          url: "https://github.com/example/shared/pull/11",
          state: "OPEN",
          base: "staging",
          head_sha: "abc1234",
          is_draft: 1,
          head_ai_verdict: "approve",
          mergeable: "CONFLICTING",
          checks: { state: "pass", gate: null, rows: [{ id: 1, name: "unit", status: "pass", cmd: "npm test" }] },
        },
        {
          ticket_gid: "t-reviewed-gate",
          repo: "shared",
          number: 12,
          state: "OPEN",
          base: "staging",
          head_sha: "def5678",
          head_ai_verdict: "approve",
          checks: { state: "fail", gate: "lint 실패", rows: [{ id: 2, name: "lint", status: "fail", cmd: "npm run lint" }] },
        },
        {
          ticket_gid: "t-reviewed-approvable",
          repo: "shared",
          number: 120,
          state: "OPEN",
          base: "staging",
          head_sha: "eee1111",
          head_ai_verdict: "approve",
          checks: { state: "pass", gate: null, rows: [] },
        },
        {
          ticket_gid: "t-reviewed-changes",
          repo: "shared",
          number: 13,
          state: "OPEN",
          base: "staging",
          head_sha: "ghi9012",
          head_ai_verdict: "changes",
          checks: { state: "pass", gate: null, rows: [] },
        },
        {
          ticket_gid: "t-pr-fail",
          repo: "shared",
          number: 14,
          state: "OPEN",
          base: "staging",
          head_sha: "jkl3456",
          checks: { state: "fail", gate: "test 실패", rows: [] },
        },
        { ticket_gid: "t-approving", repo: "shared", number: 15, state: "OPEN", base: "staging" },
        { ticket_gid: "t-staged", repo: "shared", number: 16, state: "MERGED", base: "staging", merged_at: "2026-12-10T00:00:00Z" },
        { ticket_gid: "t-milestone", repo: "shared", number: 17, state: "MERGED", base: "milestone/ms-1", merged_at: "2026-12-10T00:00:00Z" },
        { ticket_gid: "t-merged", repo: "shared", number: 18, state: "MERGED", base: "main", merged_at: "2026-12-10T00:00:00Z" },
      ],
      repos: [{ name: "shared" }],
      releases: [{ id: 99, ticket_gid: "t-deploying", mode: "direct", status: "running", step: "배포 실행 중" }],
      meta: { rules: { shared: baseRule }, next_release_at: "2026-12-11T01:00:00Z", modes: {}, settings: {} },
    };
    const I = indexState(s);
    const renderCard = (gid, projects = [demo], extra = {}) =>
      renderToStaticMarkup(
        createElement(TicketCard, {
          t: tickets.find((x) => x.gid === gid),
          s,
          I,
          projects,
          repoBadge: true,
          actions,
          ...extra,
        }),
      );

    // 1. Minimal card content (meta row, 2-line clamped title with tooltip, PR badges) & uniform height
    const queuedHtml = renderCard("t-queued");
    assert.match(queuedHtml, /ui-card flex min-h-44 flex-col/);
    assert.match(queuedHtml, /href="https:\/\/example\.com\/TP-1"[^>]*>TP-1<\/a>/);
    assert.match(queuedHtml, /투입 대기/);
    assert.match(queuedHtml, /2020-01-01/);
    assert.match(queuedHtml, /shared/);
    assert.match(queuedHtml, /<div title="매우 긴 티켓 제목을 두 줄까지만 표시하고 전체 제목은 툴팁으로 제공합니다" class="[^"]*line-clamp-2 min-h-10/);
    assert.match(queuedHtml, /mt-auto flex flex-col gap-1\.5 pt-2\.5/);
    assert.match(queuedHtml, /<button[^>]*class="[^"]*w-full[^"]*"[^>]*>.*건너뛰기/s);

    // Removed items across stages
    const removedPatterns = [
      /메모:/,
      /Demo Project/,
      /tp-1/,
      /마일스톤:/,
      /선행:/,
      /검사 무시:/,
      /AI 판정 무시:/,
      /승인할 수 없어요/,
      /배포 페이지에서 prod/,
      /5분 안에/,
      /배포 예정/,
      /마일스톤 PR과 함께/,
      /하위작업이 모두 들어왔어요/,
      /프로덕션 반영 확인 대기/,
      /충돌해서 승인할 수 없어요/,
      /머지 실패:/,
      /#99/,
      /배포 실행 중/,
      /평일 배포/,
    ];
    for (const gid of ["t-queued", "t-reviewed-ok", "t-reviewed-gate", "t-approving", "t-deploying", "t-staged", "t-milestone", "t-ms-hold", "t-merged"]) {
      const html = renderCard(gid);
      assert.match(html, /ui-card flex min-h-44 flex-col/, `${gid} should keep uniform card height`);
      for (const pat of removedPatterns) {
        assert.doesNotMatch(html, pat, `${gid} should not render ${pat}`);
      }
    }

    // Card without actions still keeps uniform height and omits empty bottom action container
    const stagedHtml = renderCard("t-staged");
    assert.match(stagedHtml, /ui-card flex min-h-44 flex-col/);
    assert.doesNotMatch(stagedHtml, /mt-auto flex flex-col gap-1\.5 pt-2\.5/);

    // PR row badges: PR #N link, state, draft, AI verdict, conflict, CheckBadges
    const prHtml = renderCard("t-reviewed-ok");
    assert.match(prHtml, /PR #11<\/a>/);
    assert.match(prHtml, />open</);
    assert.match(prHtml, />draft</);
    assert.match(prHtml, />괜찮음</);
    assert.match(prHtml, />staging 충돌</);
    assert.match(prHtml, /검사 unit 통과/);

    // Full-width controls across every action variant
    const needsRepoHtml = renderCard("t-needs-repo");
    assert.match(needsRepoHtml, /<select[^>]*class="[^"]*w-full/);
    assert.match(needsRepoHtml, /<button[^>]*class="[^"]*w-full[^"]*"[^>]*>.*건너뛰기/s);

    const skippedHtml = renderCard("t-skipped");
    assert.match(skippedHtml, /<button[^>]*class="[^"]*w-full[^"]*"[^>]*>.*다시 대기열로/s);

    const gateHtml = renderCard("t-reviewed-gate");
    assert.match(gateHtml, /<button[^>]*class="[^"]*w-full[^"]*"[^>]*disabled=""[^>]*>.*staging 머지 승인/s);
    assert.match(gateHtml, /<button[^>]*class="[^"]*w-full[^"]*"[^>]*>.*사유 적고 예외 승인…/s);
    assert.match(gateHtml, /<button[^>]*class="[^"]*w-full[^"]*"[^>]*>.*그만두기/s);

    const approvableHtml = renderCard("t-reviewed-approvable");
    assert.match(approvableHtml, /<button type="button" class="ui-button ui-button-sm ui-button-primary w-full">.*staging 머지 승인/s);
    assert.doesNotMatch(approvableHtml, /disabled=""[^>]*>.*staging 머지 승인/s);
    assert.match(approvableHtml, /<button[^>]*class="[^"]*w-full[^"]*"[^>]*>.*그만두기/s);

    const changesHtml = renderCard("t-reviewed-changes");
    assert.match(changesHtml, /<button[^>]*class="[^"]*w-full[^"]*"[^>]*>.*사유 적고 승인…/s);

    const failHtml = renderCard("t-pr-fail");
    assert.match(failHtml, /<button[^>]*class="[^"]*w-full[^"]*"[^>]*>.*사유 적고 검사 무시…/s);

    const approvingHtml = renderCard("t-approving");
    assert.match(approvingHtml, /<button[^>]*class="[^"]*w-full[^"]*"[^>]*>.*취소/s);

    const blockedHtml = renderCard("t-blocked");
    assert.match(blockedHtml, /<a[^>]*class="ui-button ui-button-sm ui-button-primary w-full"[^>]*>막힘 채팅 열기<\/a>/);
    assert.match(blockedHtml, /<button[^>]*class="[^"]*w-full[^"]*"[^>]*>.*그만두기/s);

    const fallbackHtml = renderCard("t-blocked", []);
    assert.match(fallbackHtml, /<details class="w-full text-xs text-text-muted">/);
    assert.match(fallbackHtml, /<button type="submit"[^>]*class="[^"]*w-full[^"]*"[^>]*>.*답장하고 재실행/s);

    const fallbackPendingHtml = renderCard("t-blocked-pending", []);
    assert.match(fallbackPendingHtml, /<button[^>]*class="[^"]*w-full[^"]*"[^>]*>.*답장 취소/s);

    // Shared ConfirmButton without fullWidth keeps compact button width for other views
    const compactConfirmHtml = renderToStaticMarkup(
      createElement(ConfirmButton, { size: "sm", message: "진행할까요?", onConfirm: noop }, "작업 실행"),
    );
    assert.doesNotMatch(compactConfirmHtml, /\bw-full\b/);

    // Milestone navigation button: full-width primary for ms_hold, secondary otherwise, hidden in milestone view
    const msHoldHtml = renderCard("ms:gh:example/shared#99:shared");
    assert.match(msHoldHtml, /mt-auto flex flex-col gap-1\.5 pt-2\.5/);
    assert.match(msHoldHtml, /<a href="#milestones\/gh%3Aexample%2Fshared%2399" class="ui-button ui-button-sm ui-button-primary w-full">마일스톤 열기<\/a>/);
    const msHoldInViewHtml = renderCard("ms:gh:example/shared#99:shared", [demo], { inMilestoneView: true });
    assert.doesNotMatch(msHoldInViewHtml, /마일스톤 열기|#milestones\//);
    assert.doesNotMatch(msHoldInViewHtml, /mt-auto flex flex-col gap-1\.5 pt-2\.5/);

    const msCollectingHtml = renderCard("ms:ms-1:shared");
    assert.match(msCollectingHtml, /<a href="#milestones\/ms-1" class="ui-button ui-button-sm ui-button-secondary w-full">마일스톤 열기<\/a>/);
    const msCollectingInViewHtml = renderCard("ms:ms-1:shared", [demo], { inMilestoneView: true });
    assert.doesNotMatch(msCollectingInViewHtml, /마일스톤 열기|#milestones\//);
    assert.doesNotMatch(msCollectingInViewHtml, /mt-auto flex flex-col gap-1\.5 pt-2\.5/);

    assert.match(queuedHtml, /<a href="#milestones\/ms-1" class="ui-button ui-button-sm ui-button-secondary w-full">마일스톤 열기<\/a>.*건너뛰기/s);
    const queuedInViewHtml = renderCard("t-queued", [demo], { inMilestoneView: true });
    assert.doesNotMatch(queuedInViewHtml, /마일스톤 열기|#milestones\//);
    assert.match(queuedInViewHtml, /건너뛰기/);

    assert.doesNotMatch(stagedHtml, /마일스톤 열기/);
    assert.doesNotMatch(renderCard("t-ms-hold"), /마일스톤 열기/);

    const milestoneViewHtml = renderToStaticMarkup(
      createElement(Milestones, { s, I, projects: [demo], sub: "ms-1", actions, onMilestoneDone: noop, onReload: noop }),
    );
    assert.match(milestoneViewHtml, /MS-2.*TP-1/s);
    assert.doesNotMatch(milestoneViewHtml, /마일스톤 열기/);
  } finally {
    await vite.close();
  }
});

test("board consolidates multi-repo collecting and ms_hold milestone cards and counts", async () => {
  const vite = await createServer({ appType: "custom", server: { middlewareMode: true, ws: false, watch: null } });
  const prevStorage = globalThis.localStorage;
  try {
    const { Board } = await vite.ssrLoadModule("/src/views/Board.tsx");
    const { createNoopBoardActions } = await vite.ssrLoadModule("/src/components/TicketCard.tsx");
    const { indexState } = await vite.ssrLoadModule("/src/lib.ts");
    const noop = () => {};
    const actions = createNoopBoardActions();
    const project = {
      id: "chatbot",
      name: "Chatbot",
      repos: [{ name: "29_App_Alpha" }, { name: "30_App_Beta" }],
      repo: "29_App_Alpha",
      path_ok: true,
    };
    const baseRule = {
      modes: ["staging", "direct"],
      staging: { branch: "staging" },
      prod: { branch: "main", pipeline: "deploy" },
      train: true,
    };
    const parentGid = "notion:ms-qa";
    const parent = {
      gid: parentGid,
      key: "NT-50",
      name: "chatbot - 2차 - QA",
      url: "https://notion.so/ms-qa",
      project_gid: "proj-chat",
      project_name: "Chatbot",
      parent_gid: null,
      parent_name: null,
      parent_url: null,
      completed: 0,
      assigned: 0,
      stage: "open",
      due_on: null,
    };
    const makeMs = (repo, stage) => ({
      gid: `ms:${parentGid}:${repo}`,
      key: `NT-50-${repo}`,
      name: `chatbot - 2차 - QA · ${repo.split("_").at(-1)} 마일스톤`,
      url: "https://notion.so/ms-qa",
      project_gid: "proj-chat",
      project_name: "Chatbot",
      parent_gid: parentGid,
      parent_name: "chatbot - 2차 - QA",
      parent_url: "https://notion.so/ms-qa",
      repo_override: repo,
      completed: 0,
      assigned: 1,
      stage,
      due_on: null,
    });
    const normal = {
      gid: "notion:normal-1",
      key: "NT-51",
      name: "단일 일반 티켓",
      url: "https://notion.so/normal-1",
      project_gid: "proj-chat",
      project_name: "Chatbot",
      parent_gid: null,
      completed: 0,
      assigned: 1,
      stage: "queued",
      due_on: null,
    };
    const projectMap = [
      { project_gid: "proj-chat", project_id: "chatbot", repo: "29_App_Alpha" },
      { project_gid: "proj-chat", project_id: "chatbot", repo: "30_App_Beta" },
    ];
    const renderBoard = (tickets, extra = {}, prs = []) => {
      const s = {
        tickets,
        project_map: projectMap,
        runs: [],
        prs,
        repos: [{ name: "29_App_Alpha" }, { name: "30_App_Beta" }],
        releases: [],
        meta: {
          rules: { "29_App_Alpha": baseRule, "30_App_Beta": baseRule },
          settings: {},
          modes: {},
        },
      };
      return renderToStaticMarkup(
        createElement(Board, { s, I: indexState(s), projects: [project], actions, ...extra }),
      );
    };

    const countMatches = (html, re) => [...html.matchAll(re)].length;

    // 1. collecting: 2 repo ms: tickets -> 1 consolidated card + deduplicated summary/column counts (global + project board)
    const collectingTickets = [parent, makeMs("29_App_Alpha", "collecting"), makeMs("30_App_Beta", "collecting"), normal];
    for (const extra of [{}, { project }]) {
      const html = renderBoard(collectingTickets, extra);
      assert.equal(countMatches(html, /href="#milestones\/notion%3Ams-qa"/g), 1);
      assert.equal(countMatches(html, /마일스톤 열기/g), 1);
      assert.equal(countMatches(html, />chatbot - 2차 - QA</g), 1);
      assert.match(html, /하위작업 진행 중/);
      assert.match(html, /title="29_App_Alpha"[^>]*>Alpha<\/span>/);
      assert.match(html, /title="30_App_Beta"[^>]*>Beta<\/span>/);
      assert.doesNotMatch(html, /· Alpha 마일스톤|· Beta 마일스톤/);
      assert.match(html, /가져온 미완료 티켓<\/dt><dd[^>]*>2<\/dd>/);
      assert.match(html, /추적 중 2<\/li>/);
      assert.match(html, /<span>대기<\/span><span class="text-xs text-text-muted">1<\/span>/);
      assert.match(html, /<span>작업 중<\/span><span class="text-xs text-text-muted">1<\/span>/);
      assert.match(html, /title="대기 1개 \(50%\)"/);
      assert.match(html, /title="작업 중 1개 \(50%\)"/);
    }

    // Split-by-project view also shows deduplicated counts and consolidated card
    globalThis.localStorage = { getItem: (k) => (k === "tp.board.split" ? "1" : ""), setItem: noop };
    const splitHtml = renderBoard(collectingTickets);
    assert.equal(countMatches(splitHtml, /href="#milestones\/notion%3Ams-qa"/g), 1);
    assert.match(splitHtml, /Chatbot <span class="text-xs font-normal text-text-muted">2<\/span>/);
    globalThis.localStorage = prevStorage;

    // 2. ms_hold: 2 repo ms: tickets -> 1 primary consolidated card in 대기 + deduplicated counts
    const holdTickets = [parent, makeMs("29_App_Alpha", "ms_hold"), makeMs("30_App_Beta", "ms_hold")];
    for (const extra of [{}, { project }]) {
      const html = renderBoard(holdTickets, extra);
      assert.equal(countMatches(html, /href="#milestones\/notion%3Ams-qa"/g), 1);
      assert.match(html, /<a href="#milestones\/notion%3Ams-qa" class="ui-button ui-button-sm ui-button-primary w-full">마일스톤 열기<\/a>/);
      assert.match(html, /작업 완료 대기/);
      assert.match(html, /title="29_App_Alpha"[^>]*>Alpha<\/span>/);
      assert.match(html, /title="30_App_Beta"[^>]*>Beta<\/span>/);
      assert.match(html, /가져온 미완료 티켓<\/dt><dd[^>]*>1<\/dd>/);
      assert.match(html, /추적 중 1<\/li>/);
      assert.match(html, /<span>대기<\/span><span class="text-xs text-text-muted">1<\/span>/);
    }

    // 3. Post-PR stages (reviewed, conflict): per-repo individual cards and actions remain intact
    const postPrTickets = [parent, makeMs("29_App_Alpha", "reviewed"), makeMs("30_App_Beta", "conflict")];
    const postPrs = [
      {
        ticket_gid: "ms:notion:ms-qa:29_App_Alpha",
        repo: "29_App_Alpha",
        number: 201,
        url: "https://github.com/example/alpha/pull/201",
        state: "OPEN",
        base: "staging",
        head_sha: "aaa1111",
        head_ai_verdict: "approve",
        checks: { state: "pass", gate: null, rows: [] },
      },
      {
        ticket_gid: "ms:notion:ms-qa:30_App_Beta",
        repo: "30_App_Beta",
        number: 202,
        url: "https://github.com/example/beta/pull/202",
        state: "OPEN",
        base: "staging",
        head_sha: "bbb2222",
        mergeable: "CONFLICTING",
        checks: { state: "pass", gate: null, rows: [] },
      },
    ];
    for (const extra of [{}, { project }]) {
      const html = renderBoard(postPrTickets, extra, postPrs);
      assert.equal(countMatches(html, /href="#milestones\/notion%3Ams-qa"/g), 2);
      assert.match(html, /chatbot - 2차 - QA · Alpha 마일스톤/);
      assert.match(html, /chatbot - 2차 - QA · Beta 마일스톤/);
      assert.match(html, /PR #201/);
      assert.match(html, /PR #202/);
      assert.match(html, /staging 머지 승인/);
      assert.match(html, /staging 충돌/);
      assert.match(html, /가져온 미완료 티켓<\/dt><dd[^>]*>2<\/dd>/);
      assert.match(html, /추적 중 2<\/li>/);
    }

    // 4. Mixed state: 2 repos in collecting + 1 repo in reviewed -> 1 consolidated collecting card + 1 individual reviewed card
    const mixedTickets = [
      parent,
      makeMs("29_App_Alpha", "collecting"),
      makeMs("30_App_Beta", "collecting"),
      makeMs("31_App_Gamma", "reviewed"),
    ];
    const mixedHtml = renderBoard(mixedTickets, {}, [
      {
        ticket_gid: "ms:notion:ms-qa:31_App_Gamma",
        repo: "31_App_Gamma",
        number: 203,
        url: "https://github.com/example/gamma/pull/203",
        state: "OPEN",
        base: "staging",
        head_sha: "ccc3333",
        head_ai_verdict: "approve",
        checks: { state: "pass", gate: null, rows: [] },
      },
    ]);
    assert.equal(countMatches(mixedHtml, /href="#milestones\/notion%3Ams-qa"/g), 2);
    assert.match(mixedHtml, /<span>작업 중<\/span><span class="text-xs text-text-muted">1<\/span>/);
    assert.match(mixedHtml, /<span>리뷰 완료<\/span><span class="text-xs text-text-muted">1<\/span>/);
    assert.match(mixedHtml, /추적 중 2<\/li>/);
  } finally {
    globalThis.localStorage = prevStorage;
    await vite.close();
  }
});
