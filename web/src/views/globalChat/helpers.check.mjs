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
    const { GlobalChatArchiveDrawer } = await vite.ssrLoadModule("/src/views/globalChat/GlobalChatArchiveDrawer.tsx");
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

    // Reset boundary stops backward draft extraction so old drafts do not resurrect
    const resetMsg = {
      id: 3,
      conversation_id: "gc_1",
      role: "reset",
      text: "새 주제",
      ts: "2026-12-21T00:01:00Z",
      agent: null,
      failed: false,
      finished_at: "2026-12-21T00:01:00Z",
    };
    assert.equal(
      helpers.resolveGlobalDraft(null, [...updated.messages, resetMsg]),
      null,
    );
    const afterResetDraftText = [
      "```project-draft",
      JSON.stringify({ id: "after-reset", name: "After Reset", source: "none", repos: [] }),
      "```",
    ].join("\n");
    const afterResetMsg = {
      id: 4,
      conversation_id: "gc_1",
      role: "assistant",
      text: afterResetDraftText,
      ts: "2026-12-21T00:02:00Z",
      agent: "claude",
      failed: false,
      finished_at: "2026-12-21T00:02:05Z",
    };
    assert.equal(
      helpers.resolveGlobalDraft(null, [...updated.messages, resetMsg, afterResetMsg])?.id,
      "after-reset",
    );
    // Server draft still wins when explicitly present after reset
    assert.equal(
      helpers.resolveGlobalDraft(draftObj, [...updated.messages, resetMsg])?.id,
      "demo-app",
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

    // 9. Helper factory for conversation fixtures
    const conv = (id, title = id) => ({
      id,
      title,
      tool: "claude",
      draft: null,
      running: false,
      created_at: "2026-12-21T00:00:00Z",
      updated_at: "2026-12-21T00:00:00Z",
    });

    // 10. splitGlobalMainAndArchive separates main conversation from read-only archives
    const mainConv = { ...conv("gc_main", "Main"), is_main: true };
    const arch1 = { ...conv("gc_arch_1", "Arch 1"), is_main: false };
    const arch2 = { ...conv("gc_arch_2", "Arch 2"), is_main: false };
    const split = helpers.splitGlobalMainAndArchive([mainConv, arch1, arch2], "gc_main");
    assert.equal(split.main?.id, "gc_main");
    assert.deepEqual(split.archives.map((c) => c.id), ["gc_arch_1", "gc_arch_2"]);
    assert.deepEqual(helpers.splitGlobalMainAndArchive([arch1, arch2], "gc_arch_1").archives.map((c) => c.id), ["gc_arch_2"]);
    assert.deepEqual(helpers.splitGlobalMainAndArchive(null), { main: null, archives: [] });

    // 12. GlobalChatMessage renders role='reset' divider and attachments
    const resetHtmlDefault = renderToStaticMarkup(
      createElement(GlobalChatMessage, {
        message: {
          id: 10,
          conversation_id: "gc_main",
          role: "reset",
          text: "새 세션으로 시작했어요",
          ts: "2026-12-23T00:00:00Z",
          agent: null,
          failed: false,
          finished_at: "2026-12-23T00:00:00Z",
        },
        busy: null,
        liveTurn: null,
        activeDraftKey: "",
        onReconnectStream: () => {},
        onOpenDraft: () => {},
      }),
    );
    assert.match(resetHtmlDefault, /role="status"/);
    assert.match(resetHtmlDefault, /새 컨텍스트 시작/);

    const resetHtmlReason = renderToStaticMarkup(
      createElement(GlobalChatMessage, {
        message: {
          id: 11,
          conversation_id: "gc_main",
          role: "reset",
          text: "배포 이슈 논의",
          ts: "2026-12-23T00:00:00Z",
          agent: null,
          failed: false,
          finished_at: "2026-12-23T00:00:00Z",
        },
        busy: null,
        liveTurn: null,
        activeDraftKey: "",
        onReconnectStream: () => {},
        onOpenDraft: () => {},
      }),
    );
    assert.match(resetHtmlReason, /새 컨텍스트 시작 · 배포 이슈 논의/);

    const attachHtml = renderToStaticMarkup(
      createElement(
        QueryClientProvider,
        { client: qc },
        createElement(GlobalChatMessage, {
          message: {
            id: 12,
            conversation_id: "gc_main",
            role: "user",
            text: "첨부 확인",
            ts: "2026-12-23T00:00:00Z",
            agent: null,
            failed: false,
            finished_at: null,
            attachments: [
              {
                name: "screen.png",
                size: 2048,
                type: "image/png",
                image: true,
                url: "/api/global-chat/file?id=gc_main&name=1-screen.png",
              },
              {
                name: "notes.txt",
                size: 512,
                type: "text/plain",
                image: false,
                url: "/api/global-chat/file?id=gc_main&name=2-notes.txt",
              },
            ],
          },
          busy: null,
          liveTurn: null,
          activeDraftKey: "",
          onReconnectStream: () => {},
          onOpenDraft: () => {},
          onOpenImage: () => {},
        }),
      ),
    );
    assert.match(attachHtml, /screen\.png 크게 보기/);
    assert.match(attachHtml, /notes\.txt/);
    assert.match(attachHtml, /\/api\/global-chat\/file\?id=gc_main/);

    // 13. applyDoneToGlobalThread preserves existing attachments on completed message
    const withAttThread = {
      ...baseThread,
      messages: [
        baseThread.messages[0],
        {
          ...baseThread.messages[1],
          attachments: [
            {
              name: "reply.png",
              size: 1024,
              type: "image/png",
              image: true,
              url: "/api/global-chat/file?id=gc_1&name=reply.png",
            },
          ],
        },
      ],
    };
    const doneWithAtt = helpers.applyDoneToGlobalThread(withAttThread, {
      conversation_id: "gc_1",
      message: {
        id: 2,
        role: "assistant",
        text: "완료",
        ts: "2026-12-21T00:00:01Z",
        agent: "claude",
        failed: false,
        finished_at: "2026-12-21T00:00:10Z",
      },
    });
    assert.equal(doneWithAtt.messages[1].attachments.length, 1);
    assert.equal(doneWithAtt.messages[1].attachments[0].name, "reply.png");

    // 14. Hook & view guards for single main timeline, archive drawer, full width & attachments
    const hookSrc = readFileSync(new URL("./useGlobalChat.ts", import.meta.url), "utf8");
    assert.match(hookSrc, /getGlobalMain/);
    assert.match(hookSrc, /splitGlobalMainAndArchive/);
    assert.match(hookSrc, /resetGlobalChat/);
    assert.match(hookSrc, /sendGlobalMessage\(mainId,\s*clean,\s*files\)/);
    assert.match(hookSrc, /setArchiveOpen\(true\)/);

    const viewSrc = readFileSync(new URL("../GlobalChat.tsx", import.meta.url), "utf8");
    assert.doesNotMatch(viewSrc, /ConversationSidebar/, "left conversation sidebar must be removed");
    assert.match(viewSrc, /data-chat-drop-zone="true"/, "chat area must support file drag-and-drop");
    assert.match(viewSrc, /allowAttachments/, "composer must enable file attachments");
    assert.match(viewSrc, /새 주제/, "header must include reset button");
    assert.match(viewSrc, /아카이브/, "header must include archive drawer button");
    assert.match(viewSrc, /GlobalChatArchiveDrawer/, "view must mount read-only archive drawer");
    assert.match(
      viewSrc,
      /className="[^"]*lg:hidden[^"]*"\s+role="tablist"/,
      "mobile tablist must stay hidden on desktop",
    );
    assert.match(
      viewSrc,
      /className="hidden lg:inline-flex"[\s\S]*?aria-pressed=\{showDesktopDraftPanel\}[\s\S]*?onClick=\{handleToggleDraftPanel\}[\s\S]*?프로젝트 초안/,
      "desktop header draft toggle button must be hidden on mobile so tablist handles switching and unread badge",
    );

    // 15. GlobalChatArchiveDrawer SSR renders list, empty state, and error alert support
    const drawerEmptyHtml = renderToStaticMarkup(
      createElement(GlobalChatArchiveDrawer, {
        open: false,
        archives: [],
        selectedId: null,
        onSelect: () => {},
        onRename: async () => null,
        onDelete: async () => null,
        onClose: () => {},
      }),
    );
    assert.match(drawerEmptyHtml, /aria-label="이전 대화 아카이브"/);
    assert.match(drawerEmptyHtml, /보관된 이전 대화가 없어요/);

    const drawerListHtml = renderToStaticMarkup(
      createElement(GlobalChatArchiveDrawer, {
        open: false,
        archives: [{ ...arch1, preview: "이전 질문 내용" }],
        selectedId: null,
        onSelect: () => {},
        onRename: async () => null,
        onDelete: async () => null,
        onClose: () => {},
      }),
    );
    assert.match(drawerListHtml, /Arch 1/);
    assert.match(drawerListHtml, /이전 질문 내용/);

    const drawerSrc = readFileSync(new URL("./GlobalChatArchiveDrawer.tsx", import.meta.url), "utf8");
    assert.match(drawerSrc, /role="alert"[\s\S]*?actionError/, "archive drawer must render rename/delete errors inside the modal");
  } finally {
    qc?.clear();
    await vite.close();
  }
});
