import assert from "node:assert/strict";
import { createElement } from "react";
import { QueryClientProvider } from "@tanstack/react-query";
import { renderToStaticMarkup } from "react-dom/server";
import { test } from "node:test";
import { createServer } from "vite";

const numericInputValues = (html) => {
  const inputs = html.match(/<input\b[^>]*inputMode="numeric"[^>]*>|<input\b[^>]*inputmode="numeric"[^>]*>/gi) ?? [];
  return inputs.map((tag) => tag.match(/\bvalue="([^"]*)"/)?.[1] ?? "");
};

test("RepoSettings Garden numeric inputs preserve null, zero, and explicit edits", async () => {
  const vite = await createServer({ appType: "custom", server: { middlewareMode: true, ws: false, watch: null } });
  const clients = [];
  try {
    const { gardenOf, RepoSettings } = await vite.ssrLoadModule("/src/views/settings/RepoSettings.tsx");
    const { num, text } = await vite.ssrLoadModule("/src/views/settings/values.ts");
    const { createQueryClient } = await vite.ssrLoadModule("/src/app/query.ts");

    // 1. Defaults when garden config is null or undefined
    const expectedDefaults = {
      enabled: false,
      mode: "propose",
      interval: "weekly",
      max_prs: 1,
      min_occurrences: 2,
      min_merged_prs: 1,
      scope: ["findings", "checks", "reverts"],
      prose_audit: false,
    };
    assert.deepEqual(gardenOf(null), expectedDefaults);
    assert.deepEqual(gardenOf(undefined), expectedDefaults);

    // 2. Partial config fills omitted numeric fields with defaults
    assert.deepEqual(gardenOf({ enabled: true }), {
      ...expectedDefaults,
      enabled: true,
    });

    // 3. Explicit null values are preserved so text(...) renders ""
    const cleared = gardenOf({
      enabled: true,
      max_prs: null,
      min_occurrences: null,
      min_merged_prs: null,
    });
    assert.equal(cleared.max_prs, null);
    assert.equal(cleared.min_occurrences, null);
    assert.equal(cleared.min_merged_prs, null);
    assert.equal(text(cleared.max_prs), "");
    assert.equal(text(cleared.min_occurrences), "");
    assert.equal(text(cleared.min_merged_prs), "");

    // 4. Zero, positive numbers, mode, and non-numeric strings are preserved
    assert.deepEqual(
      gardenOf({ mode: "auto_ticket", max_prs: 3, min_occurrences: 5, min_merged_prs: 0 }),
      { ...expectedDefaults, mode: "auto_ticket", max_prs: 3, min_occurrences: 5, min_merged_prs: 0 },
    );
    assert.equal(gardenOf({ max_prs: "abc" }).max_prs, "abc");
    assert.equal(text(gardenOf({ min_merged_prs: 0 }).min_merged_prs), "0");

    // 5. Simulated edit sequence mirroring Garden's setGarden handler
    let draftGarden = null;
    const setGarden = (fn) => {
      const next = gardenOf(draftGarden);
      fn(next);
      draftGarden = next;
    };
    setGarden((next) => { next.max_prs = num(""); });
    assert.equal(draftGarden.max_prs, null);
    assert.equal(text(gardenOf(draftGarden).max_prs), "");

    // Editing another field while max_prs is null must keep max_prs as null
    setGarden((next) => { next.enabled = true; });
    assert.equal(gardenOf(draftGarden).max_prs, null);
    assert.equal(text(gardenOf(draftGarden).max_prs), "");

    // Entering a new number after clearing produces that number directly
    setGarden((next) => { next.max_prs = num("3"); });
    assert.equal(gardenOf(draftGarden).max_prs, 3);
    assert.equal(text(gardenOf(draftGarden).max_prs), "3");

    // 6. SSR render of RepoSettings (shown="garden")
    const renderGarden = (garden) => {
      const client = createQueryClient();
      clients.push(client);
      const c = {
        config: {
          global: { garden: { enabled: true }, review: { max_rework_rounds: 3, max_parallel: 2 } },
          repo: {
            demo: {
              path: "/tmp/demo",
              github: "example/demo",
              description: null,
              worktree_base: null,
              auto_setup: null,
              setup: null,
              dev: null,
              depends_on: null,
              agent: null,
              agent_instructions: null,
              checks: [],
              ci: false,
              review: {},
              garden,
              deploy: null,
              links: [],
            },
          },
        },
        check_runs: {},
      };
      return renderToStaticMarkup(createElement(
        QueryClientProvider,
        { client },
        createElement(
          RepoSettings,
          {
            name: "demo",
            c,
            s: { meta: { modes: {} } },
            shown: "garden",
            isDefault: true,
            instructionFile: {},
            onReload: () => {},
          },
          (_values, content) => content,
        ),
      ));
    };

    assert.deepEqual(numericInputValues(renderGarden(null)), ["1", "2", "1"]);
    assert.deepEqual(
      numericInputValues(renderGarden({
        enabled: true,
        interval: "weekly",
        max_prs: null,
        min_occurrences: null,
        min_merged_prs: null,
        scope: ["findings"],
        prose_audit: false,
      })),
      ["", "", ""],
    );
    const gardenHtml = renderGarden({
      enabled: true,
      mode: "auto_ticket",
      interval: "weekly",
      max_prs: 3,
      min_occurrences: 5,
      min_merged_prs: 0,
      scope: ["findings"],
      prose_audit: false,
    });
    assert.deepEqual(numericInputValues(gardenHtml), ["3", "5", "0"]);
    assert.match(gardenHtml, /value="propose"/);
    assert.match(gardenHtml, /value="auto_ticket" selected=""|value="auto_ticket"/);
    assert.match(gardenHtml, /#gardener\/demo/);
  } finally {
    for (const client of clients) client.clear();
    await vite.close();
  }
});

test("RepoSettings Checks tab renders mode slider, applied badge, switch toggles, and workflow notices", async () => {
  const vite = await createServer({ appType: "custom", server: { middlewareMode: true, ws: false, watch: null } });
  const clients = [];
  try {
    const { deriveCheckMode, RepoSettings } = await vite.ssrLoadModule("/src/views/settings/RepoSettings.tsx");
    const { createQueryClient, queryKeys } = await vite.ssrLoadModule("/src/app/query.ts");

    assert.equal(deriveCheckMode(false, []), "none");
    assert.equal(deriveCheckMode(false, [{ name: "lint", cmd: "true", off: true }]), "none");
    assert.equal(deriveCheckMode(false, [{ name: "lint", cmd: "true" }]), "local");
    assert.equal(deriveCheckMode(true, []), "ci");
    assert.equal(deriveCheckMode(true, [{ name: "lint", cmd: "true", off: true }]), "ci");

    const renderChecks = ({ ci = false, checks = [], workflows = [] }) => {
      const client = createQueryClient();
      clients.push(client);
      client.setQueryData(queryKeys.repoInfo("demo"), {
        repo: "demo",
        path_ok: true,
        review_md: false,
        base_ref: "origin/staging",
        workflows,
      });
      const c = {
        config: {
          global: { garden: { enabled: false }, review: { max_rework_rounds: 3, max_parallel: 2 } },
          repo: {
            demo: {
              path: "/tmp/demo",
              github: "example/demo",
              description: null,
              worktree_base: null,
              auto_setup: null,
              setup: null,
              dev: null,
              depends_on: null,
              agent: null,
              agent_instructions: null,
              checks,
              ci,
              review: {},
              garden: null,
              deploy: null,
              links: [],
            },
          },
        },
        check_runs: {},
      };
      return renderToStaticMarkup(createElement(
        QueryClientProvider,
        { client },
        createElement(
          RepoSettings,
          {
            name: "demo",
            c,
            s: { meta: { modes: {} } },
            shown: "checks",
            isDefault: true,
            instructionFile: {},
            onReload: () => {},
          },
          (_values, content) => content,
        ),
      ));
    };

    const noneHtml = renderChecks({ workflows: ["staging-ci.yml", "test.yml"] });
    assert.match(noneHtml, /role="radiogroup" aria-label="검사 모드"/);
    assert.match(noneHtml, /적용 중: 검사 없음/);
    assert.match(noneHtml, /role="radio" aria-checked="true"[^>]*>.*검사 없음/);
    assert.match(noneHtml, /감지된 워크플로/);
    assert.match(noneHtml, />미연동</);
    assert.match(noneHtml, />staging-ci\.yml</);
    assert.match(noneHtml, />test\.yml</);
    assert.doesNotMatch(noneHtml, /base 브랜치에서 시험 실행/);

    const localHtml = renderChecks({
      checks: [
        { name: "lint", cmd: "npm run lint" },
        { name: "e2e", cmd: "npm run e2e", off: true, reason: "staging 실패 중" },
      ],
    });
    assert.match(localHtml, /적용 중: 로컬 명령 \(1개\)/);
    assert.match(localHtml, /role="radio" aria-checked="true"[^>]*>.*로컬 명령/);
    assert.match(localHtml, /role="switch"[^>]+aria-checked="true"[^>]+aria-label="lint 켜짐 여부"[^>]*>.*켜짐/);
    assert.match(localHtml, /role="switch"[^>]+aria-checked="false"[^>]+aria-label="e2e 켜짐 여부"[^>]*>.*꺼짐/);
    assert.match(localHtml, /aria-label="꺼둔 이유"/);
    assert.match(localHtml, /base 브랜치에서 시험 실행/);
    assert.doesNotMatch(localHtml, /감지된 워크플로/);

    const ciHtml = renderChecks({
      ci: true,
      checks: [{ name: "lint", cmd: "npm run lint", off: true }],
      workflows: ["staging-ci.yml"],
    });
    assert.match(ciHtml, /적용 중: GitHub CI/);
    assert.match(ciHtml, /role="radio" aria-checked="true"[^>]*>.*GitHub CI/);
    assert.match(ciHtml, /감지된 워크플로/);
    assert.match(ciHtml, />CI 읽는 중</);
    assert.match(ciHtml, />staging-ci\.yml</);
    assert.match(ciHtml, /기존 로컬 명령 1개 자동 보존/);
    assert.doesNotMatch(ciHtml, /base 브랜치에서 시험 실행/);
  } finally {
    for (const client of clients) client.clear();
    await vite.close();
  }
});

test("RepoSettings Basics and Accounts render tag chips, env chips, auth source badges, and copy command chips", async () => {
  const vite = await createServer({ appType: "custom", server: { middlewareMode: true, ws: false, watch: null } });
  const clients = [];
  try {
    const { RepoSettings } = await vite.ssrLoadModule("/src/views/settings/RepoSettings.tsx");
    const { Accounts } = await vite.ssrLoadModule("/src/views/settings/Accounts.tsx");
    const { createQueryClient } = await vite.ssrLoadModule("/src/app/query.ts");

    const client = createQueryClient();
    clients.push(client);
    const c = {
      config: {
        global: { garden: { enabled: false }, review: { max_rework_rounds: 3, max_parallel: 2 } },
        repo: {
          demo: {
            path: "/tmp/demo",
            github: "example/demo",
            description: null,
            worktree_base: null,
            auto_setup: null,
            setup: null,
            dev: null,
            depends_on: null,
            agent: null,
            agent_instructions: null,
            checks: [],
            ci: false,
            review: {},
            garden: null,
            deploy: null,
            links: [],
          },
        },
      },
      check_runs: {},
    };
    const basicsHtml = renderToStaticMarkup(createElement(
      QueryClientProvider,
      { client },
      createElement(
        RepoSettings,
        {
          name: "demo",
          c,
          s: { meta: { modes: {} } },
          shown: "basics",
          isDefault: true,
          instructionFile: {},
          onReload: () => {},
        },
        (_values, content) => content,
      ),
    ));
    assert.match(basicsHtml, /\.env\* 복사/);
    assert.match(basicsHtml, /pnpm → yarn → npm/);
    assert.match(basicsHtml, /\$TP_ROOT_PATH/);
    assert.match(basicsHtml, /\$TP_WORKTREE_PATH/);
    // HelpTip from web/src/ui renders aria-expanded="false" and omits tooltip markup until opened
    assert.match(basicsHtml, /aria-label="경로 도움말"[^>]*aria-expanded="false"/);
    assert.doesNotMatch(basicsHtml, /role="tooltip"/);
    // Rows with tip link <label for="..."> to the matching input/textarea id
    const pathLabelMatch = basicsHtml.match(/<label for="([^"]+)"[^>]*>경로<\/label>/);
    assert.ok(pathLabelMatch, "expected <label for=...> for 경로 row with tip");
    assert.ok(basicsHtml.includes(`id="${pathLabelMatch[1]}"`), "expected matching input id for 경로 row");
    const setupLabelMatch = basicsHtml.match(/<label for="([^"]+)"[^>]*>워크트리 준비 스크립트<\/label>/);
    assert.ok(setupLabelMatch, "expected <label for=...> for 워크트리 준비 스크립트 row with tip");
    assert.ok(basicsHtml.includes(`<textarea id="${setupLabelMatch[1]}"`), "expected matching textarea id for 워크트리 준비 스크립트 row");

    const accountsHtml = renderToStaticMarkup(createElement(Accounts, {
      a: {
        docker: false,
        admin: true,
        tools: {
          claude: { installed: true, version: "1.0", logged_in: true, account: ["c@test"], method: "cli", saved: "api_key" },
          codex: { installed: true, version: "1.0", logged_in: true, account: ["x@test"], method: "oauth_token", saved: null },
          agy: { installed: true, version: "1.0", logged_in: true, account: ["a@test"], method: "cli", saved: null },
        },
      },
      error: "",
      onRefresh: () => {},
    }));
    assert.match(accountsHtml, /CLI 로그인 우선/);
    assert.match(accountsHtml, /API 키 미사용/);
    assert.match(accountsHtml, /OAuth/);
    assert.match(accountsHtml, /agy \/logout/);
  } finally {
    for (const client of clients) client.clear();
    await vite.close();
  }
});
