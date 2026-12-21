import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { test } from "node:test";
import { QueryClientProvider } from "@tanstack/react-query";
import { createServer } from "vite";

test("globalChat helpers, project-draft parsing, navigation #chat, and SSR rendering", async () => {
  const vite = await createServer({
    appType: "custom",
    optimizeDeps: { noDiscovery: true, include: [] },
    server: { middlewareMode: true, ws: false, watch: null },
  });
  let qc;
  try {
    const nav = await vite.ssrLoadModule("/src/app/navigation.ts");
    const helpers = await vite.ssrLoadModule("/src/views/globalChat/helpers.ts");
    const { GlobalChatMessage } = await vite.ssrLoadModule("/src/views/globalChat/GlobalChatMessage.tsx");
    const { GlobalChatAgentBar } = await vite.ssrLoadModule("/src/views/globalChat/GlobalChatAgentBar.tsx");
    const { createQueryClient } = await vite.ssrLoadModule("/src/app/query.ts");

    // 1. Navigation & command palette include #chat
    assert.ok(Object.hasOwn(nav.TABS, "chat"));
    assert.equal(nav.TABS.chat.label, "전체 대화");
    assert.ok(nav.PALETTE_TABS.some((t) => t.key === "chat" && t.label === "전체 대화"));
    assert.deepEqual(nav.parseHash("#chat"), { hash: "#chat", tab: "chat", sub: "", view: "chat" });
    assert.deepEqual(nav.parseHash("#chat/gc_123"), { hash: "#chat/gc_123", tab: "chat", sub: "gc_123", view: "chat/gc_123" });
    assert.equal(nav.globalChatHref(), "#chat");
    assert.equal(nav.globalChatHref("gc_abc"), "#chat/gc_abc");
    assert.deepEqual(nav.parseGlobalChatSub(" gc_abc "), { id: "gc_abc" });

    // 2. Valid project-draft parsing (existing github + new create_repo)
    const assistantText = [
      "프로젝트 구성을 제안합니다.",
      "```project-draft",
      JSON.stringify({
        id: "demo-app",
        name: "Demo App",
        source: "github",
        repos: [
          { repo: "demo-api", role: "be", github: "acme/demo-api", default: true },
          {
            repo: "demo-web",
            role: "fe",
            create_repo: { owner: "acme", name: "demo-web", description: "Frontend", private: true },
          },
        ],
      }),
      "```",
      "오른쪽 패널에서 확인 후 저장하세요.",
    ].join("\n");

    const parsed = helpers.parseProjectDraftBlocks(assistantText);
    assert.equal(parsed.draftBlocks.length, 1);
    assert.equal(parsed.draftBlocks[0].valid, true);
    assert.equal(parsed.draftBlocks[0].isLatest, true);
    assert.equal(parsed.draftBlocks[0].draft.id, "demo-app");
    assert.equal(parsed.draftBlocks[0].draft.repos.length, 2);
    assert.equal(parsed.displayMarkdown, "프로젝트 구성을 제안합니다.\n오른쪽 패널에서 확인 후 저장하세요.");
    assert.deepEqual(helpers.summarizeProjectDraft(parsed.draftBlocks[0].draft), {
      title: "Demo App",
      repoCount: 2,
      createRepoCount: 1,
    });

    // 3. Multiple blocks: marks only the last valid one as isLatest, skips invalid ones
    const multiText = [
      "```project-draft",
      JSON.stringify({ name: "First Draft", source: "none", repos: [] }),
      "```",
      "```project-draft",
      "{not valid json",
      "```",
      "```project-draft",
      JSON.stringify({ name: "Second Draft", source: "github", repos: [{ github: "acme/repo" }] }),
      "```",
    ].join("\n");
    const multi = helpers.parseProjectDraftBlocks(multiText);
    assert.equal(multi.draftBlocks.length, 3);
    assert.equal(multi.draftBlocks[0].valid, true);
    assert.equal(multi.draftBlocks[0].isLatest, false);
    assert.equal(multi.draftBlocks[1].valid, false);
    assert.equal(multi.draftBlocks[2].valid, true);
    assert.equal(multi.draftBlocks[2].isLatest, true);
    assert.equal(multi.draftBlocks[2].draft.repos[0].default, true);
    assert.equal(helpers.extractLatestProjectDraft(multiText).name, "Second Draft");

    // 4. Unclosed earlier project-draft fence does not swallow later valid block
    const unclosed = [
      "```project-draft",
      '{"name": "Half"',
      "```project-draft",
      JSON.stringify({ name: "Recovered", source: "none", repos: [] }),
      "```",
    ].join("\n");
    assert.equal(helpers.extractLatestProjectDraft(unclosed)?.name, "Recovered");

    // 5. Rejects invalid draft objects & matches backend slug/strict field validation
    const derived = helpers.parseProjectDraftObject({ name: "My Cool App!", source: "none", repos: [] });
    assert.equal(derived.ok, true);
    assert.equal(derived.draft.id, "my-cool-app");
    const derivedFallback = helpers.parseProjectDraftObject({ name: "한글 프로젝트", source: "none", repos: [] });
    assert.equal(derivedFallback.ok, true);
    assert.equal(derivedFallback.draft.id, "project");
    assert.equal(helpers.parseProjectDraftObject({ source: "none" }).ok, false);
    assert.equal(helpers.parseProjectDraftObject({ name: "x".repeat(121), source: "none" }).ok, false);
    assert.equal(helpers.parseProjectDraftObject({ name: "Bad", id: 123, source: "none" }).ok, false);
    assert.equal(helpers.parseProjectDraftObject({ name: "Bad", source: "none", description: 42 }).ok, false);
    assert.equal(
      helpers.parseProjectDraftObject({
        name: "Bad",
        source: "github",
        repos: [{ github: "a/b", default: "false" }],
      }).ok,
      false,
    );
    assert.equal(
      helpers.parseProjectDraftObject({
        name: "Bad",
        source: "github",
        repos: [{ github: "a/b", create_repo: "invalid" }],
      }).ok,
      false,
    );
    assert.equal(
      helpers.parseProjectDraftObject({
        name: "Bad",
        source: "github",
        asana_gid: "123",
      }).ok,
      false,
    );
    assert.equal(
      helpers.parseProjectDraftObject({
        name: "Bad",
        source: "github",
        repos: [{ github: "a/b", create_repo: { owner: "a", name: "b" } }],
      }).ok,
      false,
    );
    assert.equal(
      helpers.parseProjectDraftObject({
        name: "Bad",
        source: "github",
        repos: [{ github: "a/b" }, { github: "a/b" }],
      }).ok,
      false,
    );
    assert.equal(
      helpers.parseProjectDraftObject({
        name: "Bad",
        source: "github",
        repos: [{ github: "a/b", default: true }, { github: "a/c", default: true }],
      }).ok,
      false,
    );

    // 6. Auto-open / mobile unread policy
    assert.deepEqual(
      helpers.evaluateDraftAutoOpen({ prevConvId: null, nextConvId: "gc_1", prevDraftKey: "", nextDraftKey: '{"name":"A"}' }),
      { shouldOpenDesktop: false, shouldMarkMobileUnread: false },
    );
    assert.deepEqual(
      helpers.evaluateDraftAutoOpen({ prevConvId: "gc_1", nextConvId: "gc_2", prevDraftKey: "", nextDraftKey: '{"name":"B"}' }),
      { shouldOpenDesktop: false, shouldMarkMobileUnread: false },
    );
    assert.deepEqual(
      helpers.evaluateDraftAutoOpen({ prevConvId: "gc_1", nextConvId: "gc_1", prevDraftKey: "", nextDraftKey: '{"name":"A"}' }),
      { shouldOpenDesktop: true, shouldMarkMobileUnread: true },
    );
    assert.deepEqual(
      helpers.evaluateDraftAutoOpen({ prevConvId: "gc_1", nextConvId: "gc_1", prevDraftKey: '{"name":"A"}', nextDraftKey: '{"name":"A"}' }),
      { shouldOpenDesktop: false, shouldMarkMobileUnread: false },
    );
    assert.deepEqual(
      helpers.evaluateDraftAutoOpen({ prevConvId: "gc_1", nextConvId: "gc_1", prevDraftKey: '{"name":"A"}', nextDraftKey: '{"name":"B"}' }),
      { shouldOpenDesktop: true, shouldMarkMobileUnread: true },
    );

    // 7. resolveGlobalDraft & applyDoneToGlobalThread
    const baseThread = {
      chat: {
        id: "gc_1",
        title: "테스트",
        tool: "claude",
        draft: null,
        running: true,
        created_at: "2026-12-21T00:00:00Z",
        updated_at: "2026-12-21T00:00:00Z",
      },
      messages: [
        { id: 1, conversation_id: "gc_1", role: "user", text: "만들어줘", ts: "2026-12-21T00:00:00Z", agent: null, failed: false, finished_at: null },
        { id: 2, conversation_id: "gc_1", role: "assistant", text: null, ts: "2026-12-21T00:00:01Z", agent: "claude", failed: false, finished_at: null },
      ],
      draft: null,
      busy: { since: "2026-12-21T00:00:01Z", turn: 2, log: "" },
    };
    const draftObj = { id: "demo-app", name: "Demo App", source: "github", repos: [] };
    const updated = helpers.applyDoneToGlobalThread(baseThread, {
      conversation_id: "gc_1",
      message: {
        id: 2,
        role: "assistant",
        text: assistantText,
        ts: "2026-12-21T00:00:01Z",
        agent: "claude",
        failed: false,
        finished_at: "2026-12-21T00:00:10Z",
      },
      draft: draftObj,
    });
    assert.equal(updated.busy, null);
    assert.equal(updated.chat.running, false);
    assert.deepEqual(updated.draft, draftObj);
    assert.deepEqual(helpers.resolveGlobalDraft(null, updated.messages).id, "demo-app");

    // Failed assistant message should not extract a draft when serverDraft is absent
    assert.equal(
      helpers.resolveGlobalDraft(null, [{ ...updated.messages[1], failed: true }]),
      null,
    );

    // 8. SSR rendering of GlobalChatMessage draft card & GlobalChatAgentBar
    qc = createQueryClient();
    const { canonicalDraftKey } = await vite.ssrLoadModule("/src/views/onboardDraft.ts");
    const msgHtml = renderToStaticMarkup(
      createElement(GlobalChatMessage, {
        message: updated.messages[1],
        busy: null,
        liveTurn: null,
        activeDraftKey: canonicalDraftKey(parsed.draftBlocks[0].draft),
        onReconnectStream: () => {},
        onOpenDraft: () => {},
      }),
    );
    assert.match(msgHtml, /초안에 반영됨/);
    assert.match(msgHtml, /Demo App/);
    assert.match(msgHtml, /새 GitHub 레포 1개 생성 예정/);
    assert.match(msgHtml, /초안 패널 열기/);
    assert.match(msgHtml, /초안 JSON 보기/);

    const agentHtml = renderToStaticMarkup(
      createElement(
        QueryClientProvider,
        { client: qc },
        createElement(GlobalChatAgentBar, { tool: "claude" }),
      ),
    );
    assert.match(agentHtml, /대화 모델/);
    assert.match(agentHtml, /claude/);
    assert.match(agentHtml, /#settings\/agents/);
    assert.match(agentHtml, /설정에서 변경/);

    // 9. Optimistic conversation insert & deleted-conversation fallback (prevents create bounce-back)
    const conv = (id, title = id) => ({
      id,
      title,
      tool: "claude",
      draft: null,
      running: false,
      created_at: "2026-12-21T00:00:00Z",
      updated_at: "2026-12-21T00:00:00Z",
    });
    const existing = [conv("gc_1", "First"), conv("gc_2", "Second")];
    const created = conv("gc_3", "New");
    // Before optimistic insert, fallback would bounce gc_3 back to gc_1
    assert.equal(helpers.resolveDeletedConversationFallback(existing, "gc_3"), "gc_1");
    // After optimistic insert, gc_3 stays selected while reloadList() is still in flight
    const afterInsert = helpers.upsertGlobalConversation(existing, created);
    assert.deepEqual(afterInsert.map((c) => c.id), ["gc_3", "gc_1", "gc_2"]);
    assert.deepEqual(existing.map((c) => c.id), ["gc_1", "gc_2"]);
    assert.equal(helpers.resolveDeletedConversationFallback(afterInsert, "gc_3"), null);
    // Deduplicates and promotes when id already exists, and handles null initial list
    assert.deepEqual(
      helpers.upsertGlobalConversation(existing, conv("gc_2", "Second Updated")).map((c) => [c.id, c.title]),
      [["gc_2", "Second Updated"], ["gc_1", "First"]],
    );
    const fromNull = helpers.upsertGlobalConversation(null, created);
    assert.deepEqual(fromNull.map((c) => c.id), ["gc_3"]);
    assert.equal(helpers.resolveDeletedConversationFallback(fromNull, "gc_3"), null);
    // Still falls back when a conversation is genuinely deleted elsewhere, or is still loading
    assert.equal(helpers.resolveDeletedConversationFallback(null, "gc_1"), null);
    assert.equal(helpers.resolveDeletedConversationFallback(existing, ""), null);
    assert.equal(helpers.resolveDeletedConversationFallback([conv("gc_2")], "gc_1"), "gc_2");
    assert.equal(helpers.resolveDeletedConversationFallback([], "gc_1"), "");

    // 10. pollChat reload() aborts an earlier stale GET so it cannot overwrite the optimistic create
    const { pollChat } = await vite.ssrLoadModule("/src/views/chat/pollChat.ts");
    const calls = [];
    const applied = [];
    let listState = existing;
    const poller = pollChat(
      (signal) =>
        new Promise((resolve, reject) => {
          const entry = { signal, resolve };
          calls.push(entry);
          signal.addEventListener("abort", () => reject(new Error("aborted")));
        }),
      (next) => {
        listState = next;
        applied.push(next.map((c) => c.id));
      },
      () => {},
      () => 60_000,
    );
    const staleReq = poller.reload();
    listState = helpers.upsertGlobalConversation(listState, created);
    const freshReq = poller.reload();
    assert.equal(calls.length, 2);
    assert.equal(calls[0].signal.aborted, true);
    assert.equal(calls[1].signal.aborted, false);
    calls[0].resolve(existing);
    calls[1].resolve([created, ...existing]);
    await Promise.all([staleReq, freshReq]);
    poller.dispose();
    assert.deepEqual(applied, [["gc_3", "gc_1", "gc_2"]]);
    assert.equal(helpers.resolveDeletedConversationFallback(listState, "gc_3"), null);

    // 11. Hook & view guards for both review findings
    const hookSrc = readFileSync(new URL("./useGlobalChat.ts", import.meta.url), "utf8");
    assert.match(hookSrc, /setValue:\s*setConversations/);
    assert.match(hookSrc, /upsertGlobalConversation/);
    assert.match(hookSrc, /resolveDeletedConversationFallback/);
    assert.match(hookSrc, /pendingRouteConvIdRef/);
    assert.match(hookSrc, /const createConversation[\s\S]*?applyCreatedConversation\(res\)/);
    assert.match(hookSrc, /const send[\s\S]*?applyCreatedConversation\(created\)/);

    const viewSrc = readFileSync(new URL("../GlobalChat.tsx", import.meta.url), "utf8");
    assert.match(
      viewSrc,
      /role="tablist"[\s\S]*?lg:hidden/,
      "mobile tablist must stay hidden on desktop",
    );
    assert.match(
      viewSrc,
      /className="hidden lg:inline-flex"[\s\S]*?aria-pressed=\{showDesktopDraftPanel\}[\s\S]*?onClick=\{handleToggleDraftPanel\}[\s\S]*?프로젝트 초안/,
      "desktop header draft toggle button must be hidden on mobile so tablist handles switching and unread badge",
    );
  } finally {
    qc?.clear();
    await vite.close();
  }
});
