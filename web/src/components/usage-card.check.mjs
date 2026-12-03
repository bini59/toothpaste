import assert from "node:assert/strict";
import { test } from "node:test";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { createServer } from "vite";

process.env.TZ = "Asia/Seoul";

const server = await createServer({
  configFile: false,
  esbuild: { jsx: "automatic" },
  optimizeDeps: { noDiscovery: true, include: [] },
  server: { middlewareMode: true, ws: false, watch: null },
});
const { UsageCard } = await server.ssrLoadModule("/src/components/UsageCard.tsx").finally(() => server.close());

const render = (usage, collapsed = false) => renderToStaticMarkup(createElement(UsageCard, { usage, collapsed }));
const labels = (html) => [...html.matchAll(/<p class="([^"]+)">([^<]+)<\/p>/g)];
const now = new Date("2026-11-27T16:00:00Z"); // 11/28 01:00 in Seoul
const usage = {
  claude: {
    five_hour: { utilization: 50, resets_at: "2026-11-28T09:30:00Z" },
    seven_day: { utilization: 20, resets_at: "2026-11-28T16:05:00Z" },
    error: null,
  },
  codex: {
    buckets: [{ windows: [
      { window: "primary", windowDurationMins: 300, remainingPercent: 75, resetAt: Date.parse("2026-11-28T09:45:00Z") / 1000 },
      { window: "secondary", windowDurationMins: 10080, remainingPercent: 85, resetAt: Date.parse("2026-11-29T09:30:00Z") / 1000 },
    ] }],
    error: null,
  },
};

test("shows each reset in browser local time and keeps the collapsed row tooltips", ({ mock }) => {
  mock.timers.enable({ apis: ["Date"], now });
  const expected = ["18:30 리셋", "11/29 01:05 리셋", "18:45 리셋", "11/29 18:30 리셋"];
  const expanded = labels(render(usage));
  assert.deepEqual(expanded.map(([, , text]) => text), expected);
  assert.ok(expanded.every(([, classes]) => !classes.includes("hidden")));

  const collapsed = render(usage, true);
  const compact = labels(collapsed);
  assert.deepEqual(compact.map(([, , text]) => text), expected);
  assert.ok(compact.every(([, classes]) => classes.endsWith(" lg:hidden")));
  assert.match(collapsed, /title="Claude 5시간 18:30 리셋 · 7일 11\/29 01:05 리셋/);
  assert.match(collapsed, /title="Codex 5시간 18:45 리셋 · 주간 11\/29 18:30 리셋/);
});

test("omits missing and invalid reset labels while keeping valid neighbors", ({ mock }) => {
  mock.timers.enable({ apis: ["Date"], now });
  const invalid = structuredClone(usage);
  invalid.claude.five_hour.resets_at = "invalid";
  invalid.claude.seven_day.resets_at = null;
  invalid.codex.buckets[0].windows[0].resetAt = 9e12; // finite seconds outside JavaScript's date range
  assert.deepEqual(labels(render(invalid)).map(([, , text]) => text), ["11/29 18:30 리셋"]);

  invalid.claude.five_hour.resets_at = true;
  invalid.codex.buckets[0].windows[0].resetAt = "1795973400";
  assert.deepEqual(labels(render(invalid)).map(([, , text]) => text), ["11/29 18:30 리셋"]);
  assert.deepEqual(labels(render({ claude: null, codex: null })), []);
});

test("filters out Claude/GPT groups from Antigravity and renders a single Row layout", ({ mock }) => {
  mock.timers.enable({ apis: ["Date"], now });
  const agyUsage = {
    agy: {
      groups: [
        {
          name: "Gemini Models",
          limits: [
            { name: "Weekly Limit", used: 26, remaining: null, reset_at: "2026-11-28T09:30:00Z" },
            { name: "Five Hour Limit", used: 100, remaining: 0, reset_at: null },
          ],
        },
        {
          name: "Claude and GPT Models",
          limits: [
            { name: "Weekly Limit", used: 77, remaining: 12, reset_at: "2026-11-29T10:00:00Z" },
          ],
        },
        {
          name: "Claude Sonnet",
          limits: [{ name: "Five Hour Limit", used: 55, remaining: null, reset_at: "2026-11-29T11:00:00Z" }],
        },
        {
          name: "GPT-5",
          limits: [{ name: "Five Hour Limit", used: 33, remaining: null, reset_at: "2026-11-29T12:00:00Z" }],
        },
      ],
    },
  };

  const expanded = render(agyUsage, false);
  assert.match(expanded, /class="flex items-center gap-2"/);
  assert.match(expanded, /class="flex min-w-0 flex-1 gap-2"/);
  assert.match(expanded, /<span class="block truncate">Antigravity<\/span>/);
  assert.equal((expanded.match(/role="progressbar"/g) || []).length, 2);
  assert.deepEqual(
    [...expanded.matchAll(/aria-label="([^"]+)"/g)].map(([, label]) => label),
    ["에이전트 사용량", "5시간 사용량", "7일 사용량"],
  );
  assert.match(expanded, /aria-label="5시간 사용량"[^>]*aria-valuenow="100"/);
  assert.match(expanded, /aria-label="7일 사용량"[^>]*aria-valuenow="26"/);
  assert.deepEqual(labels(expanded).map(([, , text]) => text), ["18:30 리셋"]);
  assert.doesNotMatch(expanded, /Claude|GPT|77%|55%|33%|11\/29|주간/);
  assert.match(expanded, /title="Antigravity 5시간 잔여 0 \? 리셋 · 7일 18:30 리셋"/);

  const collapsed = render(agyUsage, true);
  assert.match(collapsed, /lg:flex-col lg:items-stretch lg:gap-0\.5/);
  assert.match(collapsed, /<span class="block truncate lg:sr-only">Antigravity<\/span><span class="hidden lg:inline" aria-hidden="true">agy<\/span>/);
  assert.ok(labels(collapsed).every(([, classes]) => classes.endsWith(" lg:hidden")));
  assert.match(collapsed, /title="Antigravity 5시간 잔여 0 \? 리셋 · 7일 18:30 리셋"/);
});

test("sorts Antigravity buckets so 5시간 precedes 7일 even when input is reversed or has extra buckets", ({ mock }) => {
  mock.timers.enable({ apis: ["Date"], now });
  const reversed = render({
    agy: {
      groups: [
        {
          name: "Gemini Models",
          limits: [
            { name: "Daily Limit", used: 10, remaining: null, reset_at: "2026-11-28T08:00:00Z" },
            { name: "7d Limit", used: 40, remaining: 60, reset_at: "2026-11-29T10:00:00Z" },
            { name: "5h Limit", used: 80, remaining: 20, reset_at: "2026-11-28T09:30:00Z" },
          ],
        },
      ],
    },
  }, false);
  assert.deepEqual(
    [...reversed.matchAll(/aria-label="([^"]+)"/g)].map(([, label]) => label),
    ["에이전트 사용량", "5시간 사용량", "7일 사용량"],
  );
  assert.match(reversed, /aria-label="5시간 사용량"[^>]*aria-valuenow="80"/);
  assert.match(reversed, /aria-label="7일 사용량"[^>]*aria-valuenow="40"/);
  assert.deepEqual(labels(reversed).map(([, , text]) => text), ["18:30 리셋", "11/29 19:00 리셋"]);
  assert.match(reversed, /title="Antigravity 5시간 잔여 20 18:30 리셋 · 7일 잔여 60 11\/29 19:00 리셋"/);
  assert.doesNotMatch(reversed, /1일|10%|17:00/);
});

test("renders Antigravity error states and empty filtered groups using the Row note and tooltip pattern", ({ mock }) => {
  mock.timers.enable({ apis: ["Date"], now });

  const unsupported = render({ agy: { error: "unsupported_auth" } }, false);
  assert.match(unsupported, /title="Antigravity · 현재 인증은 한도 조회 미지원"/);
  assert.match(unsupported, />현재 인증은 한도 조회 미지원<\/span>/);
  assert.equal((unsupported.match(/role="progressbar"/g) || []).length, 1);
  assert.match(unsupported, /aria-valuetext="확인 전"/);

  const timeoutCollapsed = render({ agy: { error: "timeout" } }, true);
  assert.match(timeoutCollapsed, /title="Antigravity · 조회 시간 초과"/);
  assert.match(timeoutCollapsed, /lg:hidden">조회 시간 초과<\/span>/);

  const unknown = render({ agy: { error: "unexpected_code" } }, false);
  assert.match(unknown, /title="Antigravity · 사용량 조회 불가"/);
  assert.match(unknown, />사용량 조회 불가<\/span>/);

  const onlyExcluded = render({
    agy: {
      groups: [
        {
          name: "Claude and GPT Models",
          limits: [{ name: "Weekly Limit", used: 42, remaining: null, reset_at: "2026-11-28T09:30:00Z" }],
        },
      ],
    },
  }, false);
  assert.doesNotMatch(onlyExcluded, /42%|18:30 리셋|Claude|GPT/);
  assert.equal((onlyExcluded.match(/role="progressbar"/g) || []).length, 1);
  assert.match(onlyExcluded, /aria-label="한도 사용량"[^>]*aria-valuetext="확인 전"/);
  assert.match(onlyExcluded, /title="Antigravity · 한도 \? 리셋"/);

  const bounded = render({
    agy: {
      groups: [
        {
          name: "Gemini Models",
          limits: [
            { name: "Daily Limit", used: 10, remaining: undefined, reset_at: "invalid" },
            { name: "15h Window", used: 20, remaining: null, reset_at: "2026-11-28T09:30:00Z" },
            { name: "Monthly Limit", used: 90, remaining: null, reset_at: "2026-11-29T10:00:00Z" },
          ],
        },
      ],
    },
  }, false);
  assert.equal((bounded.match(/role="progressbar"/g) || []).length, 2);
  assert.match(bounded, /aria-label="1일 사용량"[^>]*aria-valuenow="10"/);
  assert.match(bounded, /aria-label="15h Window 사용량"[^>]*aria-valuenow="20"/);
  assert.doesNotMatch(bounded, /90%|11\/29/);
  assert.deepEqual(labels(bounded).map(([, , text]) => text), ["18:30 리셋"]);
});
