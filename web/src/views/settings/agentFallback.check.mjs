import assert from "node:assert/strict";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { test } from "node:test";
import { createServer } from "vite";

test("AgentFallbackSection renders defaults, login badges, order controls, and active cooldowns", async () => {
  const vite = await createServer({ appType: "custom", server: { middlewareMode: true, ws: false, watch: null } });
  try {
    const { AgentFallbackSection } = await vite.ssrLoadModule("/src/views/settings/AgentFallbackSection.tsx");

    const accounts = {
      docker: false,
      admin: true,
      tools: {
        claude: { installed: true, version: "1.0", logged_in: true, account: ["a@b.com"], method: "cli", saved: null },
        codex: { installed: true, version: "1.0", logged_in: false, account: [], method: null, saved: null },
        agy: { installed: false, version: null, logged_in: false, account: [], method: null, saved: null },
      },
    };

    // 1. Default disabled state with no active cooldowns
    const emptyHtml = renderToStaticMarkup(
      createElement(AgentFallbackSection, {
        value: undefined,
        status: {
          enabled: false,
          order: ["claude", "codex", "agy"],
          utilization_threshold: 98,
          cooldown_minutes: 30,
          cooldowns: {},
        },
        agents: ["claude", "codex", "agy"],
        accounts,
        onChange: () => {},
        onReload: () => {},
      }),
    );
    assert.ok(emptyHtml.includes("한도 도달 시 다른 제공사로 자동 폴백"));
    assert.ok(emptyHtml.includes("로그인됨"));
    assert.ok(emptyHtml.includes("로그인 안 됨"));
    assert.ok(emptyHtml.includes("설치 안 됨"));
    assert.ok(emptyHtml.includes('value="98"'));
    assert.ok(emptyHtml.includes('value="30"'));
    assert.ok(emptyHtml.includes("현재 쿨다운 중인 제공사가 없어요."));
    assert.ok(!emptyHtml.includes("checked"));

    // 2. Enabled state with active cooldown and clear actions
    const activeHtml = renderToStaticMarkup(
      createElement(AgentFallbackSection, {
        value: {
          enabled: true,
          order: ["codex", "claude", "agy"],
          utilization_threshold: 92,
          cooldown_minutes: 45,
        },
        status: {
          enabled: true,
          order: ["codex", "claude", "agy"],
          utilization_threshold: 92,
          cooldown_minutes: 45,
          cooldowns: {
            claude: {
              provider: "claude",
              until: "2026-12-17T03:00:00+00:00",
              reason: "rate_limit",
              updated_at: "2026-12-17T02:15:00+00:00",
            },
          },
        },
        agents: ["claude", "codex", "agy"],
        accounts,
        onChange: () => {},
        onReload: () => {},
      }),
    );
    assert.ok(activeHtml.includes("checked"));
    assert.ok(activeHtml.includes('value="92"'));
    assert.ok(activeHtml.includes('value="45"'));
    assert.ok(activeHtml.includes("쿨다운 중"));
    assert.ok(activeHtml.includes("rate_limit"));
    assert.ok(activeHtml.includes("전체 해제"));
    assert.ok(activeHtml.indexOf("codex") < activeHtml.indexOf("claude"));

    // 3. Cleared numeric inputs (null) render empty string instead of snapping back to defaults
    const clearedHtml = renderToStaticMarkup(
      createElement(AgentFallbackSection, {
        value: {
          enabled: true,
          order: ["claude", "codex", "agy"],
          utilization_threshold: null,
          cooldown_minutes: null,
        },
        status: undefined,
        agents: ["claude", "codex", "agy"],
        accounts,
        onChange: () => {},
        onReload: () => {},
      }),
    );
    assert.ok(!clearedHtml.includes('value="98"'));
    assert.ok(!clearedHtml.includes('value="30"'));
    assert.equal((clearedHtml.match(/value=""/g) ?? []).length, 2);
  } finally {
    await vite.close();
  }
});
