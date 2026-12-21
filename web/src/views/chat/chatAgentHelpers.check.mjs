import assert from "node:assert/strict";
import test from "node:test";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { createServer } from "vite";
import {
  availableChatEfforts,
  buildChatAgentEffortChange,
  buildChatAgentModelChange,
  buildChatAgentToolChange,
  chatAgentTools,
  hasConversationAgentOverride,
  resolveEffectiveChatAgent,
} from "./chatAgentHelpers.ts";

const CATALOG_CLAUDE = [
  { id: "opus", name: "Opus (최신)", efforts: ["low", "medium", "high", "xhigh", "max"], default_effort: null },
  { id: "sonnet", name: "Sonnet (최신)", efforts: ["low", "medium", "high"], default_effort: null },
];

const CATALOG_AGY = [
  { id: "gemini-3-pro-high", name: "Gemini 3 Pro (High)", efforts: [], default_effort: "high" },
  { id: "gemini-3-flash", name: "Gemini 3 Flash", efforts: ["low", "medium", "high"], default_effort: null },
];

test("resolveEffectiveChatAgent prefers conversation.effective_agent", () => {
  const conv = {
    agent: { tool: "codex", model: "gpt-5" },
    effective_agent: { tool: "codex", model: "gpt-5", effort: "high", ultracode: false },
    tool: "claude",
  };
  assert.deepEqual(resolveEffectiveChatAgent(conv, { agent: "claude", agents: { chat: { tool: "claude", model: "sonnet" } } }), {
    tool: "codex",
    model: "gpt-5",
    effort: "high",
    ultracode: false,
  });
});

test("resolveEffectiveChatAgent falls back to global.agents.chat then global.agent", () => {
  assert.deepEqual(
    resolveEffectiveChatAgent(
      { agent: null, tool: null },
      { agent: "codex", agents: { chat: { tool: "claude", model: "sonnet", effort: "medium", ultracode: true } } },
    ),
    { tool: "claude", model: "sonnet", effort: "medium", ultracode: true },
  );

  assert.deepEqual(
    resolveEffectiveChatAgent({ agent: null, tool: null }, { agent: "codex", agents: {} }),
    { tool: "codex", model: null, effort: null, ultracode: false },
  );
});

test("hasConversationAgentOverride distinguishes null/empty vs active override", () => {
  assert.equal(hasConversationAgentOverride({ agent: null }), false);
  assert.equal(hasConversationAgentOverride({ agent: {} }), false);
  assert.equal(hasConversationAgentOverride({ agent: { tool: null, model: "", effort: null } }), false);
  assert.equal(hasConversationAgentOverride({ agent: { tool: "claude" } }), true);
  assert.equal(hasConversationAgentOverride({ agent: { model: "opus" } }), true);
});

test("buildChatAgentToolChange clears provider-specific model, effort, and ultracode", () => {
  assert.deepEqual(buildChatAgentToolChange("codex"), { tool: "codex" });
});

test("buildChatAgentModelChange preserves compatible effort and ultracode, drops incompatible effort", () => {
  const current = { tool: "claude", model: "opus", effort: "xhigh", ultracode: true };
  // Switching to sonnet drops xhigh (sonnet only supports low/medium/high) but keeps ultracode
  assert.deepEqual(
    buildChatAgentModelChange(current, "sonnet", CATALOG_CLAUDE),
    { tool: "claude", model: "sonnet", ultracode: true },
  );

  // Switching with compatible effort keeps effort
  const currentMed = { tool: "claude", model: "opus", effort: "medium", ultracode: false };
  assert.deepEqual(
    buildChatAgentModelChange(currentMed, "sonnet", CATALOG_CLAUDE),
    { tool: "claude", model: "sonnet", effort: "medium" },
  );

  // Switching to agy model with pinned default_effort clears explicit effort
  const currentAgy = { tool: "agy", model: "gemini-3-flash", effort: "medium", ultracode: false };
  assert.deepEqual(
    buildChatAgentModelChange(currentAgy, "gemini-3-pro-high", CATALOG_AGY),
    { tool: "agy", model: "gemini-3-pro-high" },
  );
});

test("buildChatAgentEffortChange preserves tool, model, and claude ultracode", () => {
  const current = { tool: "claude", model: "opus", effort: "medium", ultracode: true };
  assert.deepEqual(buildChatAgentEffortChange(current, "high"), {
    tool: "claude",
    model: "opus",
    effort: "high",
    ultracode: true,
  });
  assert.deepEqual(buildChatAgentEffortChange(current, ""), {
    tool: "claude",
    model: "opus",
    ultracode: true,
  });
});

test("availableChatEfforts respects pinned default_effort on agy and catalog efforts", () => {
  assert.deepEqual(availableChatEfforts("agy", "gemini-3-pro-high", CATALOG_AGY), {
    efforts: [],
    pinnedEffort: "high",
  });
  assert.deepEqual(availableChatEfforts("claude", "sonnet", CATALOG_CLAUDE), {
    efforts: ["low", "medium", "high"],
    pinnedEffort: null,
  });
  assert.deepEqual(chatAgentTools(null), ["claude", "codex", "agy"]);
  assert.deepEqual(chatAgentTools(["claude", "codex"]), ["claude", "codex"]);
});

test("ChatAgentSelector renders default, custom override, and busy/compacting disabled states", async () => {
  const vite = await createServer({ appType: "custom", server: { middlewareMode: true, ws: false, watch: null } });
  try {
    const { ChatAgentSelector } = await vite.ssrLoadModule("/src/views/chat/ChatAgentSelector.tsx");
    const { queryKeys } = await vite.ssrLoadModule("/src/app/query.ts");

    const makeClient = () => {
      const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } });
      qc.setQueryData(queryKeys.config(), {
        config: {
          global: { agent: "claude", agents: { chat: { tool: "claude", model: "sonnet", effort: "medium" } } },
          repo: {},
          project: {},
        },
        agents: ["claude", "codex", "agy"],
        agent_efforts: {
          claude: ["low", "medium", "high", "xhigh", "max"],
          codex: ["low", "medium", "high", "xhigh"],
          agy: ["low", "medium", "high"],
        },
        check_runs: {},
      });
      qc.setQueryData(queryKeys.agentModels(), {
        agent_models: { claude: CATALOG_CLAUDE, agy: CATALOG_AGY },
      });
      return qc;
    };

    const render = (props) =>
      renderToStaticMarkup(
        createElement(
          QueryClientProvider,
          { client: makeClient() },
          createElement(ChatAgentSelector, {
            busy: false,
            compacting: false,
            sending: false,
            saving: false,
            pathOk: true,
            onChange: async () => true,
            ...props,
          }),
        ),
      );

    // 1. Default (following global.agents.chat)
    const defaultHtml = render({
      conversation: {
        id: "c1",
        repo: "toothpaste",
        project_id: "demo",
        title: "Demo",
        tool: null,
        created_at: "",
        updated_at: "",
        agent: null,
        effective_agent: { tool: "claude", model: "sonnet", effort: "medium", ultracode: false },
      },
    });
    assert.ok(defaultHtml.includes("대화 모델"));
    assert.ok(defaultHtml.includes("기본값"));
    assert.ok(!defaultHtml.includes("기본값으로"));
    assert.ok(defaultHtml.includes("Sonnet (최신) (sonnet)"));
    assert.ok(!defaultHtml.includes("응답 생성 중에는 모델을 바꿀 수 없어요"));

    // 2. Per-conversation override
    const customHtml = render({
      conversation: {
        id: "c1",
        repo: "toothpaste",
        project_id: "demo",
        title: "Demo",
        tool: "claude",
        created_at: "",
        updated_at: "",
        agent: { tool: "claude", model: "opus", effort: "high" },
        effective_agent: { tool: "claude", model: "opus", effort: "high", ultracode: false },
      },
    });
    assert.ok(customHtml.includes("이 대화 설정"));
    assert.ok(customHtml.includes("기본값으로"));
    assert.ok(customHtml.includes("Opus (최신) (opus)"));

    // 3. Busy state disables controls and shows guidance
    const busyHtml = render({
      busy: true,
      conversation: {
        id: "c1",
        repo: "toothpaste",
        project_id: "demo",
        title: "Demo",
        tool: "claude",
        created_at: "",
        updated_at: "",
        agent: null,
        effective_agent: { tool: "claude", model: "sonnet", effort: "medium", ultracode: false },
      },
    });
    assert.ok(busyHtml.includes("disabled"));
    assert.ok(busyHtml.includes("응답 생성 중에는 모델을 바꿀 수 없어요"));

    // 4. Compacting state shows compaction guidance
    const compactHtml = render({
      busy: true,
      compacting: true,
      conversation: {
        id: "c1",
        repo: "toothpaste",
        project_id: "demo",
        title: "Demo",
        tool: "claude",
        created_at: "",
        updated_at: "",
        agent: null,
        effective_agent: { tool: "claude", model: "sonnet", effort: "medium", ultracode: false },
      },
    });
    assert.ok(compactHtml.includes("disabled"));
    assert.ok(compactHtml.includes("대화를 압축하는 중에는 모델을 바꿀 수 없어요"));
  } finally {
    await vite.close();
  }
});
