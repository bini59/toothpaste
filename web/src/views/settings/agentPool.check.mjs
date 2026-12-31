import assert from "node:assert/strict";
import { createElement } from "react";
import { QueryClientProvider } from "@tanstack/react-query";
import { renderToStaticMarkup } from "react-dom/server";
import { test } from "node:test";
import { createServer } from "vite";

const ACCOUNTS = {
  docker: false,
  admin: true,
  tools: {
    claude: { installed: true, version: "1.0", logged_in: true, account: ["c@test"], method: "cli", saved: null },
    codex: { installed: true, version: "1.0", logged_in: true, account: ["x@test"], method: "cli", saved: null },
    agy: {
      installed: true,
      version: "1.0",
      logged_in: false,
      account: [],
      method: null,
      saved: null,
      models: [
        { id: "gemini-helium-high", name: "Gemini Helium (High)", efforts: ["high"], default_effort: "high" },
      ],
    },
  },
};

const AGENT_MODELS = {
  claude: [
    { id: "opus", name: "Opus (최신)", efforts: ["low", "medium", "high", "xhigh"], default_effort: null },
    { id: "sonnet", name: "Sonnet (최신)", efforts: ["low", "medium", "high"], default_effort: null },
  ],
  codex: [
    { id: "gpt-6.2-sol", name: "gpt-6.2-sol", efforts: ["low", "medium", "high"], default_effort: null },
  ],
  agy: [
    { id: "gemini-helium-high", name: "Gemini Helium (High)", efforts: ["high"], default_effort: "high" },
  ],
};

const BASE_CONFIG_STATE = {
  agents: ["claude", "codex", "agy"],
  agent_efforts: {
    claude: ["low", "medium", "high", "xhigh"],
    codex: ["low", "medium", "high"],
    agy: ["low", "medium", "high", "xhigh", "max"],
  },
  config: {
    global: {
      agent: "codex",
      agents: {},
      garden: { enabled: false },
      review: { max_rework_rounds: 3, max_parallel: 2 },
    },
    repo: {
      demo: {
        path: "/tmp/demo",
        github: "example/demo",
        description: null,
        checks: [],
        ci: false,
        review: {},
        deploy: null,
        links: [],
        agent: null,
      },
    },
    project: {},
  },
  check_runs: {},
};

test("agentPool helpers normalize mode/pool, detect duplicates, and pick next items", async () => {
  const vite = await createServer({ appType: "custom", server: { middlewareMode: true, ws: false, watch: null } });
  try {
    const {
      agentOf,
      effectivePoolEffort,
      findPoolDuplicates,
      hasAgentOverride,
      pickNextPoolItem,
    } = await vite.ssrLoadModule("/src/views/settings/AgentFields.tsx");

    // hasAgentOverride ignores mode/pool
    assert.equal(hasAgentOverride(null), false);
    assert.equal(hasAgentOverride({ mode: "pool", pool: [{ tool: "claude" }] }), false);
    assert.equal(hasAgentOverride({ model: "opus" }), true);

    // agentOf with allowPool=false strips mode/pool
    assert.equal(agentOf({ mode: "pool", pool: [] }, false), null);
    assert.deepEqual(agentOf({ tool: "claude", mode: "pool", pool: [{ tool: "codex" }] }, false), { tool: "claude" });

    // agentOf with allowPool=true preserves pool mode and saved pool across single switch
    assert.deepEqual(agentOf({ mode: "pool", pool: [] }, true), { mode: "pool", pool: [] });
    assert.deepEqual(
      agentOf({ mode: "single", pool: [{ tool: "claude", model: "opus" }] }, true),
      { mode: "single", pool: [{ tool: "claude", model: "opus" }] },
    );
    assert.equal(agentOf({ mode: "single", pool: [] }, true), null);

    // effectivePoolEffort resolves agy pinned effort (both from catalog and slug regex fallback)
    assert.equal(effectivePoolEffort({ tool: "agy", model: "gemini-helium-high" }, AGENT_MODELS), "high");
    assert.equal(effectivePoolEffort({ tool: "agy", model: "gemini-helium-medium" }, null), "medium");
    assert.equal(effectivePoolEffort({ tool: "claude", model: "opus" }, AGENT_MODELS), null);
    assert.equal(effectivePoolEffort({ tool: "claude", model: "opus", effort: "low" }, AGENT_MODELS), "low");

    // findPoolDuplicates mirrors backend rules (agy pinned effort, claude ultracode)
    const dups = findPoolDuplicates([
      { tool: "agy", model: "gemini-helium-high" },
      { tool: "agy", model: "gemini-helium-high", effort: "high" },
      { tool: "claude", model: "opus", ultracode: false },
      { tool: "claude", model: "opus", ultracode: true },
      { tool: "codex", model: "gpt-6.2-sol", ultracode: false },
      { tool: "codex", model: "gpt-6.2-sol", ultracode: true },
    ], AGENT_MODELS);
    assert.equal(dups.get(1), 0);
    assert.equal(dups.has(3), false);
    assert.equal(dups.get(5), 4);

    // pickNextPoolItem picks unused logged-in tool, skips logged-out agy, then unused model
    assert.deepEqual(
      pickNextPoolItem([], "codex", ["claude", "codex", "agy"], ACCOUNTS, AGENT_MODELS),
      { tool: "codex" },
    );
    assert.deepEqual(
      pickNextPoolItem([{ tool: "codex" }], "codex", ["claude", "codex", "agy"], ACCOUNTS, AGENT_MODELS),
      { tool: "claude" },
    );
    assert.deepEqual(
      pickNextPoolItem([{ tool: "codex" }, { tool: "claude" }], "codex", ["claude", "codex", "agy"], ACCOUNTS, AGENT_MODELS),
      { tool: "codex", model: "gpt-6.2-sol" },
    );
  } finally {
    await vite.close();
  }
});

test("AgentFields renders single/pool toggle, validation alerts, duplicate badges, and preserved pool notice", async () => {
  const vite = await createServer({ appType: "custom", server: { middlewareMode: true, ws: false, watch: null } });
  try {
    const { AgentFields } = await vite.ssrLoadModule("/src/views/settings/AgentFields.tsx");

    const render = (props) =>
      renderToStaticMarkup(
        createElement(AgentFields, {
          c: BASE_CONFIG_STATE,
          inherit: { label: "기본 도구", tool: "codex" },
          accounts: ACCOUNTS,
          agentModels: AGENT_MODELS,
          modelsLoading: false,
          modelsError: "",
          agyNeonReason: null,
          onChange: () => {},
          ...props,
        }),
      );

    // Single-only card (check/chat) has no mode toggle
    const singleOnlyHtml = render({ a: { tool: "claude" }, allowPool: false });
    assert.doesNotMatch(singleOnlyHtml, /실행 방식/);
    assert.doesNotMatch(singleOnlyHtml, /랜덤 풀/);

    // Pool-capable card in single mode with preserved pool
    const preservedHtml = render({
      a: {
        tool: "claude",
        mode: "single",
        pool: [{ tool: "claude", model: "opus" }, { tool: "codex", model: "gpt-6.2-sol" }],
      },
      allowPool: true,
      poolRoleLabel: "작업",
    });
    assert.match(preservedHtml, /aria-pressed="true"[^>]*>단일 모델<\/button>/);
    assert.match(preservedHtml, /저장해 둔 랜덤 풀 후보 2개는 유지돼요/);

    // Pool mode with empty pool shows min-1 validation message
    const emptyPoolHtml = render({
      a: { mode: "pool", pool: [] },
      allowPool: true,
      poolRoleLabel: "리뷰",
    });
    assert.match(emptyPoolHtml, /aria-pressed="true"[^>]*>랜덤 풀<\/button>/);
    assert.match(emptyPoolHtml, /최소 1개 이상의 모델을 추가해야 저장할 수 있어요/);
    assert.match(emptyPoolHtml, /모델 추가/);

    // Pool mode with duplicate agy items (pinned effort) + logged-out badge + claude ultracode
    const dupPoolHtml = render({
      a: {
        mode: "pool",
        pool: [
          { tool: "agy", model: "gemini-helium-high" },
          { tool: "agy", model: "gemini-helium-high", effort: "high" },
          { tool: "claude", model: "opus", effort: "medium", ultracode: true },
        ],
      },
      allowPool: true,
      poolRoleLabel: "작업",
    });
    assert.match(dupPoolHtml, /후보 1/);
    assert.match(dupPoolHtml, /후보 2/);
    assert.match(dupPoolHtml, /후보 3/);
    assert.match(dupPoolHtml, /로그인 안 됨/);
    assert.match(dupPoolHtml, /중복 조합/);
    assert.match(dupPoolHtml, /후보 1과 동일한 \(도구, 모델, 추론 강도, ultracode\) 조합이에요/);
    assert.match(dupPoolHtml, /ultracode/);
  } finally {
    await vite.close();
  }
});

test("AgentPreviewBody and RepoSettings show pool inheritance and repo override precedence", async () => {
  const vite = await createServer({ appType: "custom", server: { middlewareMode: true, ws: false, watch: null } });
  const clients = [];
  try {
    const { AgentPreviewBody } = await vite.ssrLoadModule("/src/views/settings/AgentPreview.tsx");
    const { RepoSettings } = await vite.ssrLoadModule("/src/views/settings/RepoSettings.tsx");
    const { createQueryClient } = await vite.ssrLoadModule("/src/app/query.ts");

    const pool = [
      { tool: "claude", model: "opus", effort: "medium", ultracode: false },
      { tool: "agy", model: "gemini-helium-high" },
    ];
    const resolvedPool = [
      { tool: "claude", model: "opus", effort: "medium", ultracode: false, effort_source: "pool", label: "claude opus/medium" },
      { tool: "agy", model: "gemini-helium-high", effort: "high", ultracode: false, effort_source: "model", label: "agy gemini-helium-high/high" },
    ];

    // 1. Global preview shows pool badges & hints for work and review
    const globalHtml = renderToStaticMarkup(
      createElement(AgentPreviewBody, {
        draft: { agent: "codex", agents: { work: { mode: "pool", pool }, review: { mode: "pool", pool } } },
        preview: {
          work: {
            mode: "pool",
            pool: resolvedPool,
            values: { tool: "codex", model: null, effort: null, ultracode: false },
            sources: { tool: "global", model: "cli", effort: "cli", ultracode: "cli" },
          },
          review: {
            mode: "pool",
            pool: resolvedPool,
            values: { tool: "codex", model: null, effort: null, ultracode: false },
            sources: { tool: "global", model: "cli", effort: "cli", ultracode: "cli" },
          },
        },
      }),
    );
    assert.match(globalHtml, /랜덤 풀 · 2개/);
    assert.match(globalHtml, /작업마다 균등 랜덤 선택/);
    assert.match(globalHtml, /리뷰마다 균등 랜덤 선택/);
    assert.match(globalHtml, /claude opus\/medium/);
    assert.match(globalHtml, /agy gemini-helium-high\/high/);
    assert.match(globalHtml, /추론 강도: 모델 고정값/);

    // 2. Repo preview inheriting global pool
    const repoInheritHtml = renderToStaticMarkup(
      createElement(AgentPreviewBody, {
        draft: { agent: "codex", agents: { work: { mode: "pool", pool } }, repo_agent: null },
        preview: {
          work: {
            mode: "pool",
            pool: resolvedPool,
            values: { tool: "codex", model: null, effort: null, ultracode: false },
            sources: { tool: "global", model: "cli", effort: "cli", ultracode: "cli" },
          },
        },
      }),
    );
    assert.match(repoInheritHtml, /전역 투입 카드 따름/);
    assert.match(repoInheritHtml, /작업마다 균등 랜덤 선택/);
    assert.match(repoInheritHtml, /claude opus\/medium/);

    // 3. Repo preview with override shows precedence warning
    const repoOverrideHtml = renderToStaticMarkup(
      createElement(AgentPreviewBody, {
        draft: { agent: "codex", agents: { work: { mode: "pool", pool } }, repo_agent: { tool: "codex", effort: "low" } },
        preview: {
          work: {
            values: { tool: "codex", model: null, effort: "low", ultracode: false },
            sources: { tool: "repo", model: "cli", effort: "repo", ultracode: "cli" },
          },
        },
      }),
    );
    assert.match(repoOverrideHtml, /레포 설정 우선 · 전역 투입 랜덤 풀\(2개\)을 덮어써요/);
    assert.match(repoOverrideHtml, /레포 설정/);

    // 3b. Stale single-mode preview while repo_agent was cleared back to null does not flash override warning
    const clearedPendingHtml = renderToStaticMarkup(
      createElement(AgentPreviewBody, {
        draft: { agent: "codex", agents: { work: { mode: "pool", pool } }, repo_agent: null },
        preview: {
          work: {
            values: { tool: "codex", model: null, effort: "low", ultracode: false },
            sources: { tool: "repo", model: "cli", effort: "repo", ultracode: "cli" },
          },
        },
      }),
    );
    assert.doesNotMatch(clearedPendingHtml, /레포 설정 우선/);

    // 4. RepoSettings agent tab banners for inherit vs override
    const renderRepoAgent = (repoAgent) => {
      const client = createQueryClient();
      clients.push(client);
      const c = {
        ...BASE_CONFIG_STATE,
        config: {
          ...BASE_CONFIG_STATE.config,
          global: {
            ...BASE_CONFIG_STATE.config.global,
            agents: { work: { mode: "pool", pool } },
          },
          repo: {
            demo: {
              ...BASE_CONFIG_STATE.config.repo.demo,
              agent: repoAgent,
            },
          },
        },
      };
      return renderToStaticMarkup(
        createElement(
          QueryClientProvider,
          { client },
          createElement(
            RepoSettings,
            {
              name: "demo",
              c,
              s: { meta: { modes: {} } },
              shown: "agent",
              isDefault: true,
              instructionFile: {},
              onReload: () => {},
            },
            (_values, content) => content,
          ),
        ),
      );
    };

    const inheritTabHtml = renderRepoAgent(null);
    assert.match(inheritTabHtml, /전역 풀\(2개\)/);
    assert.match(inheritTabHtml, /레포 단일/);
    assert.match(inheritTabHtml, /대화별 선택/);
    assert.match(inheritTabHtml, /전역 풀\(2개\)<\/span><span[^>]*>적용 중<\/span>/);
    assert.match(inheritTabHtml, /전역 투입 카드 따름 \(랜덤 풀 2개\)/);

    const overrideTabHtml = renderRepoAgent({ model: "sonnet" });
    assert.match(overrideTabHtml, /전역 풀\(2개\)/);
    assert.match(overrideTabHtml, /레포 단일<\/span><span[^>]*>적용 중<\/span>/);
    assert.doesNotMatch(overrideTabHtml, /전역 투입 카드 따름 \(랜덤 풀 2개\)/);
    assert.match(overrideTabHtml, /전역 설정 따름 \(codex\)/);
  } finally {
    for (const client of clients) client.clear();
    await vite.close();
  }
});
