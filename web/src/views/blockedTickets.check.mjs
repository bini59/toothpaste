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
    const { TicketCard } = await vite.ssrLoadModule("/src/components/TicketCard.tsx");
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
    const render = (hash) => {
      const client = createQueryClient();
      clients.push(client);
      return renderToStaticMarkup(createElement(
        QueryClientProvider,
        { client },
        createElement(Projects, { s, I, sub: parseHash(hash).sub, list: [demo, other], starred: [] }),
      ));
    };

    assert.deepEqual(blockedTickets(s, I, demo).map((t) => t.gid), [question.gid, setup.gid]);
    assert.deepEqual(blockedTickets(s, I, other).map((t) => t.gid), [elsewhere.gid]);
    const list = render("#projects/demo/blocked");
    assert.match(list, /채팅<\/a>.*막힘 2<\/a>.*보드<\/a>/s);
    assert(list.includes(`href="${questionHref}"`));
    assert(list.includes(`href="${setupHref}"`));
    assert.match(render(questionHref), /작업 기록을 불러오는 중/);

    const card = (t, inMilestoneView = false, projects = [demo, other]) =>
      renderToStaticMarkup(createElement(TicketCard, { t, s, I, projects, inMilestoneView }));
    const blockedCard = card(question);
    assert(blockedCard.includes(`href="${questionHref}"`));
    assert.match(blockedCard, /막힘 채팅 열기.*그만두기/s);
    assert.match(blockedCard, /PR 배포 설정을 확인하세요/);
    assert.doesNotMatch(blockedCard, /어느 설정을 사용할까요|<textarea/);
    const pending = { ...question, reply: "대기 중인 답장 본문" };
    assert.doesNotMatch(card(pending), /대기 중인 답장 본문|그만두기|<textarea/);
    const setupCard = card(setup, true);
    assert(setupCard.includes(`href="${setupHref}"`));
    assert.doesNotMatch(setupCard, /staging 머지를 설정하세요|<textarea/);
    assert(card(hidden, true).includes(`href="${blockedTicketHref(demo.id, hidden.gid)}"`));
    for (const projects of [[], null]) {
      assert.match(card(question, false, projects), /<details[^>]*><summary[^>]*>막힘 확인.*어느 설정을 사용할까요.*답장하고 재실행.*그만두기/s);
      assert.match(card(pending, false, projects), /막힘 확인.*재실행 대기.*답장 취소/s);
      const milestoneFallback = card(setup, true, projects);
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
