import assert from "node:assert/strict";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { test } from "node:test";
import { createServer } from "vite";

test("runActivity helpers, SSE reducer, TicketCard activity block, and TicketDetail live panel", async () => {
  const vite = await createServer({ appType: "custom", server: { middlewareMode: true, ws: false, watch: null } });
  try {
    const {
      applyRunStreamEvent,
      createInitialRunStreamState,
      formatAgentLabel,
      formatElapsed,
      formatRelativeSeconds,
      liveRunStreamKey,
      runStreamUrl,
    } = await vite.ssrLoadModule("/src/app/runActivity.ts");
    const { TicketCard } = await vite.ssrLoadModule("/src/components/TicketCard.tsx");
    const { TicketDetail } = await vite.ssrLoadModule("/src/views/BlockedTickets.tsx");
    const { indexState } = await vite.ssrLoadModule("/src/lib.ts");
    const { blockedTicketHref } = await vite.ssrLoadModule("/src/app/navigation.ts");

    assert.equal(runStreamUrl(42), "/api/runs/stream?run_id=42");
    assert.notEqual(
      liveRunStreamKey(42, "100 /a.log", "paused"),
      liveRunStreamKey(42, "200 /b.log", null),
    );
    assert.notEqual(
      liveRunStreamKey(42, "100 /a.log", "paused"),
      liveRunStreamKey(42, "100 /a.log", null),
    );
    assert.equal(
      liveRunStreamKey(42, "100 /a.log", null),
      liveRunStreamKey(42, "100 /a.log", null),
    );
    assert.equal(formatAgentLabel("claude", "sonnet"), "claude · sonnet");
    assert.equal(formatAgentLabel("codex", null), "codex");
    assert.equal(formatAgentLabel("", null), "에이전트");
    assert.equal(formatElapsed(100, 165_000), "1분 5초");
    assert.equal(formatElapsed(100, 3_760_000), "1시간 1분");
    assert.equal(formatRelativeSeconds(95, 100_000), "5초 전");
    assert.equal(formatRelativeSeconds(null, 100_000), "대기 중");

    let st = createInitialRunStreamState(7);
    st = applyRunStreamEvent(st, "snapshot", {
      run_id: 7,
      running: true,
      agent: "claude",
      model: "opus",
      started_at: 100,
      last_event_at: 120,
      total_tool_calls: 105,
      text: "Hello ",
      tools: [{ id: "t1", name: "Read", status: "completed", summary: "/a.py", started_at: 101, finished_at: 102 }],
      log: "err1\n",
    });
    assert.equal(st.connection, "live");
    assert.equal(st.totalToolCalls, 105);
    assert.equal(st.agent, "claude");
    assert.equal(st.model, "opus");

    // Ignore events for a different run_id.
    const ignored = applyRunStreamEvent(st, "delta", { run_id: 99, text: "wrong" });
    assert.equal(ignored, st);

    st = applyRunStreamEvent(st, "delta", { run_id: 7, text: "world", last_event_at: 121 });
    assert.equal(st.text, "Hello world");
    st = applyRunStreamEvent(st, "tool", {
      run_id: 7,
      id: "t2",
      name: "Bash",
      status: "running",
      summary: "pytest",
      total_tool_calls: 106,
      last_event_at: 122,
    });
    assert.equal(st.tools.length, 2);
    assert.equal(st.totalToolCalls, 106);
    st = applyRunStreamEvent(st, "log", { run_id: 7, text: "err2\n", last_event_at: 123 });
    assert.equal(st.log, "err1\nerr2\n");
    st = applyRunStreamEvent(st, "done", { run_id: 7, state: "finished", exit_code: 0 });
    assert.equal(st.running, false);
    assert.equal(st.exitCode, 0);
    assert.equal(st.connection, "closed");

    // TicketCard shows compact activity block + detail link on in_progress cards.
    const demo = { id: "demo", name: "Demo", repos: [{ name: "shared" }], repo: "shared", path_ok: true };
    const ticket = {
      gid: "gh:example/shared#10",
      key: "SHARED-10",
      name: "실시간 관찰 티켓",
      url: "https://github.com/example/shared/issues/10",
      stage: "in_progress",
      project_gid: "100",
      repo_override: "shared",
    };
    const s = {
      tickets: [ticket],
      project_map: [{ project_gid: "100", project_id: "demo", repo: "shared" }],
      runs: [{ id: 12, ticket_gid: ticket.gid, repo: "shared", state: "active", created_at: "2026-12-29T00:00:00Z" }],
      prs: [],
      repos: [{ name: "shared" }],
      meta: {},
    };
    const I = indexState(s);
    const activity = {
      running: true,
      agent: "claude",
      model: "sonnet",
      started_at: Math.floor(Date.now() / 1000) - 35,
      last_event_at: Math.floor(Date.now() / 1000) - 4,
      tool_count: 14,
      current_tool: { id: "t3", name: "Bash", status: "running", summary: "npm run check" },
      recent_tools: [
        { id: "t1", name: "Read", status: "completed", summary: "/a.ts" },
        { id: "t2", name: "Edit", status: "failed", summary: "/b.ts" },
      ],
    };
    const noop = () => {};
    const html = renderToStaticMarkup(createElement(TicketCard, {
      t: ticket,
      s,
      I,
      projects: [demo],
      activity,
      onAssign: noop,
      onSkip: noop,
      onApprove: noop,
      onOverride: noop,
      onReply: noop,
      onDrop: noop,
    }));
    assert.match(html, /data-testid="run-activity-block"/);
    assert.match(html, /claude · sonnet/);
    assert.match(html, /Read/);
    assert.match(html, /Edit/);
    assert.match(html, /Bash/);
    assert.match(html, /npm run check/);
    assert.match(html, /14 tool calls/);
    assert.match(html, /상세\/개입 열기/);
    assert(html.includes(`href="${blockedTicketHref(demo.id, ticket.gid)}"`));

    // Non-active card does not render run activity block.
    const queuedHtml = renderToStaticMarkup(createElement(TicketCard, {
      t: { ...ticket, stage: "queued" },
      s,
      I,
      projects: [demo],
      activity,
      onAssign: noop,
      onSkip: noop,
      onApprove: noop,
      onOverride: noop,
      onReply: noop,
      onDrop: noop,
    }));
    assert.doesNotMatch(queuedHtml, /data-testid="run-activity-block"/);
    assert.doesNotMatch(queuedHtml, /상세\/개입 열기/);

    // TicketDetail renders LiveRunPanel when activeRunId is set, without spurious "막힘이 해소됐어요".
    const detailHtml = renderToStaticMarkup(createElement(TicketDetail, {
      history: {
        project: demo.id,
        ticket,
        current_block: null,
        timeline: [{ id: "instruction", at: null, category: "message", kind: "instruction", text: "지시 본문", actor: null, data: {} }],
      },
      settingsHref: "#projects/demo/settings",
      onChanged: async () => {},
      activeRunId: 12,
    }));
    assert.match(detailHtml, /aria-label="실시간 에이전트 활동"/);
    assert.match(detailHtml, /data-testid="ticket-intervention-bar"/);
    assert.match(detailHtml, /추가 지시 보내기/);
    assert.match(detailHtml, /일시정지/);
    assert.match(detailHtml, /에이전트 교체/);
    assert.match(detailHtml, /지시 본문/);
    assert.doesNotMatch(detailHtml, /현재 막힘이 해소됐어요/);
  } finally {
    await vite.close();
  }
});
