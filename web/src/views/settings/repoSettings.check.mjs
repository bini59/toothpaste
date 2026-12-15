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
