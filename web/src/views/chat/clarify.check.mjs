import assert from "node:assert/strict";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { test } from "node:test";
import { createServer } from "vite";

const SAMPLE_CLARIFY_JSON = {
  title: "진행 전 확인",
  questions: [
    {
      id: "scope",
      question: "어느 범위까지 작업할까요?",
      multi: false,
      allow_custom: true,
      options: [
        { label: "핵심만 먼저", description: "최소 변경으로 빠르게 배포", recommended: true },
        { label: "전체 리팩터링" },
      ],
    },
    {
      id: "targets",
      question: "적용 대상을 선택해 주세요",
      multi: true,
      allow_custom: false,
      options: [
        { label: "웹 대시보드", recommended: true },
        { label: "데스크톱 앱", recommended: true },
        { label: "CLI" },
      ],
    },
  ],
};

test("clarify parser, validator, formatter, and SSR rendering in project & global chat", async () => {
  const vite = await createServer({
    appType: "custom",
    optimizeDeps: { noDiscovery: true, include: [] },
    server: { middlewareMode: true, ws: false, watch: null },
  });
  try {
    const clarify = await vite.ssrLoadModule("/src/views/chat/clarify.ts");
    const { ClarifyCard } = await vite.ssrLoadModule("/src/views/chat/ClarifyCard.tsx");
    const { Messages } = await vite.ssrLoadModule("/src/views/chat/Messages.tsx");
    const { GlobalChatMessage } = await vite.ssrLoadModule("/src/views/globalChat/GlobalChatMessage.tsx");

    // 1. Valid ```clarify and ~~~clarify extraction + defaults
    const backtickMsg = [
      "작업 전에 몇 가지만 확인할게요.",
      "```clarify",
      JSON.stringify(SAMPLE_CLARIFY_JSON),
      "```",
      "선택해 주시면 바로 진행할게요.",
    ].join("\n");

    const parsed = clarify.parseClarifyBlocks(backtickMsg);
    assert.equal(parsed.clarifyBlocks.length, 1);
    assert.equal(parsed.displayMarkdown, "작업 전에 몇 가지만 확인할게요.\n선택해 주시면 바로 진행할게요.");
    assert.equal(parsed.clarifyBlocks[0].title, "진행 전 확인");
    assert.equal(parsed.clarifyBlocks[0].questions.length, 2);
    assert.equal(parsed.clarifyBlocks[0].questions[0].multi, false);
    assert.equal(parsed.clarifyBlocks[0].questions[0].allow_custom, true);
    assert.equal(parsed.clarifyBlocks[0].questions[1].multi, true);
    assert.equal(parsed.clarifyBlocks[0].questions[1].allow_custom, false);

    const tildeMinimal = [
      "~~~clarify",
      JSON.stringify({
        questions: [
          {
            question: "언어를 선택하세요",
            options: [{ label: "한국어" }, { label: "English" }],
          },
        ],
      }),
      "~~~",
    ].join("\n");
    const parsedTilde = clarify.parseClarifyBlocks(tildeMinimal);
    assert.equal(parsedTilde.clarifyBlocks.length, 1);
    assert.equal(parsedTilde.displayMarkdown, "");
    assert.equal(parsedTilde.clarifyBlocks[0].title, clarify.DEFAULT_CLARIFY_TITLE);
    assert.equal(parsedTilde.clarifyBlocks[0].questions[0].id, "q1");
    assert.equal(parsedTilde.clarifyBlocks[0].questions[0].multi, false);
    assert.equal(parsedTilde.clarifyBlocks[0].questions[0].allow_custom, true);

    // Duplicate question id deduplication cannot collide with an existing suffixed id
    const dupIds = clarify.parseClarifyObject({
      questions: [
        { id: "scope_2", question: "Q1", options: [{ label: "A" }, { label: "B" }] },
        { id: "scope", question: "Q2", options: [{ label: "A" }, { label: "B" }] },
        { id: "scope", question: "Q3", options: [{ label: "A" }, { label: "B" }] },
      ],
    });
    assert.equal(dupIds.ok, true);
    assert.deepEqual(
      dupIds.block.questions.map((q) => q.id),
      ["scope_2", "scope", "scope_3"],
    );

    // 2. Unclosed earlier fence does not swallow later clarify block
    const unclosedClarify = [
      "```clarify",
      '{"title": "미완성"',
      "```clarify",
      JSON.stringify(SAMPLE_CLARIFY_JSON),
      "```",
    ].join("\n");
    const recoveredFromClarify = clarify.parseClarifyBlocks(unclosedClarify);
    assert.equal(recoveredFromClarify.clarifyBlocks.length, 1);
    assert.equal(recoveredFromClarify.clarifyBlocks[0].title, "진행 전 확인");

    const unclosedCodeBeforeClarify = [
      "```ts",
      "const x = 1;",
      "```clarify",
      JSON.stringify(SAMPLE_CLARIFY_JSON),
      "```",
    ].join("\n");
    const recoveredFromCode = clarify.parseClarifyBlocks(unclosedCodeBeforeClarify);
    assert.equal(recoveredFromCode.clarifyBlocks.length, 1);
    assert.match(recoveredFromCode.displayMarkdown, /const x = 1;/);

    // Nested clarify example inside a 4-backtick markdown fence must stay intact as markdown
    const nestedExample = [
      "````markdown",
      "```clarify",
      JSON.stringify(SAMPLE_CLARIFY_JSON),
      "```",
      "````",
    ].join("\n");
    const parsedNested = clarify.parseClarifyBlocks(nestedExample);
    assert.equal(parsedNested.clarifyBlocks.length, 0);
    assert.match(parsedNested.displayMarkdown, /```clarify/);

    // 3. Unclosed clarify block at EOF (streaming) is hidden
    const streamingText = [
      "확인할 사항을 정리하고 있어요.",
      "```clarify",
      '{"title": "진행 전 확인", "questions": [{"question": "작성 중',
    ].join("\n");
    const parsedStreaming = clarify.parseClarifyBlocks(streamingText);
    assert.equal(parsedStreaming.clarifyBlocks.length, 0);
    assert.equal(parsedStreaming.displayMarkdown, "확인할 사항을 정리하고 있어요.");

    // 4. Invalid JSON or schema falls back to normal markdown code block
    const invalidJsonText = [
      "참고:",
      "```clarify",
      "{invalid json",
      "```",
    ].join("\n");
    const parsedInvalidJson = clarify.parseClarifyBlocks(invalidJsonText);
    assert.equal(parsedInvalidJson.clarifyBlocks.length, 0);
    assert.match(parsedInvalidJson.displayMarkdown, /```clarify\n\{invalid json\n```/);

    const invalidSchemaCases = [
      null,
      [],
      { title: 123, questions: [{ question: "Q", options: [{ label: "A" }, { label: "B" }] }] },
      { questions: [] },
      {
        questions: Array.from({ length: 5 }, (_, i) => ({
          question: `Q${i}`,
          options: [{ label: "A" }, { label: "B" }],
        })),
      },
      { questions: [{ question: "   ", options: [{ label: "A" }, { label: "B" }] }] },
      { questions: [{ question: "Q", options: [{ label: "OnlyOne" }] }] },
      {
        questions: [
          {
            question: "Q",
            options: Array.from({ length: 7 }, (_, i) => ({ label: `O${i}` })),
          },
        ],
      },
      { questions: [{ question: "Q", options: [{ label: "A" }, { label: "A" }] }] },
      { questions: [{ question: "Q", multi: "yes", options: [{ label: "A" }, { label: "B" }] }] },
      { questions: [{ question: "Q", allow_custom: 1, options: [{ label: "A" }, { label: "B" }] }] },
      { questions: [{ question: "Q", options: [{ label: "A", recommended: "true" }, { label: "B" }] }] },
      { questions: [{ question: "Q", options: [{ label: "A", description: 42 }, { label: "B" }] }] },
    ];
    for (const bad of invalidSchemaCases) {
      assert.equal(clarify.parseClarifyObject(bad).ok, false);
    }

    const invalidSchemaBlock = [
      "```clarify",
      JSON.stringify({ questions: [{ question: "하나뿐", options: [{ label: "유일" }] }] }),
      "```",
    ].join("\n");
    const fallbackSchema = clarify.parseClarifyBlocks(invalidSchemaBlock);
    assert.equal(fallbackSchema.clarifyBlocks.length, 0);
    assert.match(fallbackSchema.displayMarkdown, /```clarify/);

    // 5. Recommendations, completeness check, and answer formatting
    const block = parsed.clarifyBlocks[0];
    assert.equal(clarify.hasAllRecommendations(block), true);
    assert.equal(clarify.hasAllRecommendations(parsedTilde.clarifyBlocks[0]), false);

    const recAnswers = clarify.buildRecommendedAnswers(block);
    assert.deepEqual(recAnswers, {
      scope: { selected: ["핵심만 먼저"], custom: "" },
      targets: { selected: ["웹 대시보드", "데스크톱 앱"], custom: "" },
    });
    assert.equal(clarify.areAllQuestionsAnswered(block, recAnswers), true);
    assert.equal(
      clarify.formatClarifyAnswers(block, recAnswers),
      "- 어느 범위까지 작업할까요?: 핵심만 먼저\n- 적용 대상을 선택해 주세요: 웹 대시보드, 데스크톱 앱",
    );

    // Custom input overrides single-select and appends in multi-select (respecting allow_custom)
    const customAnswers = {
      scope: { selected: [], custom: "단계별 마이그레이션" },
      targets: { selected: ["CLI", "웹 대시보드"], custom: "무시되어야 함" },
    };
    assert.equal(clarify.areAllQuestionsAnswered(block, customAnswers), true);
    assert.equal(
      clarify.formatClarifyAnswers(block, customAnswers),
      "- 어느 범위까지 작업할까요?: 단계별 마이그레이션\n- 적용 대상을 선택해 주세요: 웹 대시보드, CLI",
    );
    assert.equal(
      clarify.areAllQuestionsAnswered(block, { scope: { selected: ["핵심만 먼저"], custom: "" } }),
      false,
    );

    // 6. SSR rendering of ClarifyCard (active vs inactive, with and without recommend-all)
    const activeCardHtml = renderToStaticMarkup(
      createElement(ClarifyCard, { block, active: true, onSubmit: () => {} }),
    );
    assert.match(activeCardHtml, /data-clarify-card="active"/);
    assert.match(activeCardHtml, /진행 전 확인/);
    assert.match(activeCardHtml, /추천대로 진행/);
    assert.match(activeCardHtml, /답변 보내기/);
    assert.match(activeCardHtml, /직접 입력…/);
    assert.match(activeCardHtml, /복수 선택/);

    const noRecCardHtml = renderToStaticMarkup(
      createElement(ClarifyCard, { block: parsedTilde.clarifyBlocks[0], active: true, onSubmit: () => {} }),
    );
    assert.doesNotMatch(noRecCardHtml, /추천대로 진행/);
    assert.match(noRecCardHtml, /확인이 필요해요/);

    const inactiveCardHtml = renderToStaticMarkup(
      createElement(ClarifyCard, { block, active: false }),
    );
    assert.match(inactiveCardHtml, /data-clarify-card="inactive"/);
    assert.match(inactiveCardHtml, /확인 완료/);
    assert.doesNotMatch(inactiveCardHtml, /답변 보내기/);

    const runningInactiveHtml = renderToStaticMarkup(
      createElement(ClarifyCard, { block, active: false, inactiveReason: "running" }),
    );
    assert.match(runningInactiveHtml, /응답 진행 중/);

    const unavailableInactiveHtml = renderToStaticMarkup(
      createElement(ClarifyCard, { block, active: false, inactiveReason: "unavailable" }),
    );
    assert.match(unavailableInactiveHtml, /응답 불가/);

    // 7. Project chat Messages SSR: older clarify is inactive, latest clarify is active, streaming hides incomplete
    const project = {
      id: "demo",
      name: "Demo",
      repo: "demo",
      repos: [],
      agent: "claude",
      path_ok: true,
    };
    const thread = {
      conversation: { id: "c1", title: "테스트", tool: "claude", read_id: 0 },
      messages: [
        {
          id: 1,
          role: "assistant",
          text: backtickMsg,
          ts: "2026-12-22T00:00:00Z",
          finished_at: "2026-12-22T00:00:01Z",
          agent: "claude",
          failed: false,
          attachments: [],
        },
        {
          id: 2,
          role: "user",
          text: "- 어느 범위까지 작업할까요?: 핵심만 먼저",
          ts: "2026-12-22T00:00:02Z",
          finished_at: null,
          agent: null,
          failed: false,
          attachments: [],
        },
        {
          id: 3,
          role: "assistant",
          text: tildeMinimal,
          ts: "2026-12-22T00:00:03Z",
          finished_at: "2026-12-22T00:00:04Z",
          agent: "claude",
          failed: false,
          attachments: [],
        },
      ],
      busy: null,
    };

    const projectChatHtml = renderToStaticMarkup(
      createElement(Messages, {
        project,
        thread,
        sending: null,
        onSendClarify: () => {},
      }),
    );
    assert.match(projectChatHtml, /data-clarify-card="inactive"/);
    assert.match(projectChatHtml, /data-clarify-card="active"/);
    assert.match(projectChatHtml, /확인 완료/);
    assert.match(projectChatHtml, /답변 보내기/);

    // Streaming hides incomplete clarify block
    const streamingThread = {
      conversation: { id: "c1", title: "테스트", tool: "claude", read_id: 0 },
      messages: [
        {
          id: 4,
          role: "assistant",
          text: null,
          ts: "2026-12-22T00:00:05Z",
          finished_at: null,
          agent: "claude",
          failed: false,
          attachments: [],
        },
      ],
      busy: { since: "2026-12-22T00:00:05Z", turn: 4, text: streamingText, tools: [], log: "" },
    };
    const streamingHtml = renderToStaticMarkup(
      createElement(Messages, { project, thread: streamingThread, sending: null }),
    );
    assert.match(streamingHtml, /확인할 사항을 정리하고 있어요\./);
    assert.doesNotMatch(streamingHtml, /작성 중/);

    // 8. GlobalChatMessage SSR: coexists with project-draft and respects active/inactive
    const combinedGlobalText = [
      "초안과 확인 질문을 함께 드려요.",
      "```project-draft",
      JSON.stringify({ id: "demo-app", name: "Demo App", source: "none", repos: [] }),
      "```",
      "```clarify",
      JSON.stringify(SAMPLE_CLARIFY_JSON),
      "```",
    ].join("\n");

    const globalActiveHtml = renderToStaticMarkup(
      createElement(GlobalChatMessage, {
        message: {
          id: 10,
          conversation_id: "gc_1",
          role: "assistant",
          text: combinedGlobalText,
          ts: "2026-12-22T00:00:00Z",
          agent: "claude",
          failed: false,
          finished_at: "2026-12-22T00:00:01Z",
        },
        busy: null,
        liveTurn: null,
        activeDraftKey: "",
        onReconnectStream: () => {},
        onOpenDraft: () => {},
        isLastMessage: true,
        turnRunning: false,
        onSendClarify: () => {},
      }),
    );
    assert.match(globalActiveHtml, /Demo App/);
    assert.match(globalActiveHtml, /data-clarify-card="active"/);
    assert.match(globalActiveHtml, /추천대로 진행/);
    assert.match(globalActiveHtml, /답변 보내기/);

    const globalInactiveHtml = renderToStaticMarkup(
      createElement(GlobalChatMessage, {
        message: {
          id: 10,
          conversation_id: "gc_1",
          role: "assistant",
          text: combinedGlobalText,
          ts: "2026-12-22T00:00:00Z",
          agent: "claude",
          failed: false,
          finished_at: "2026-12-22T00:00:01Z",
        },
        busy: null,
        liveTurn: null,
        activeDraftKey: "",
        onReconnectStream: () => {},
        onOpenDraft: () => {},
        isLastMessage: false,
        turnRunning: false,
        onSendClarify: () => {},
      }),
    );
    assert.match(globalInactiveHtml, /data-clarify-card="inactive"/);
    assert.doesNotMatch(globalInactiveHtml, /답변 보내기/);
  } finally {
    await vite.close();
  }
});
