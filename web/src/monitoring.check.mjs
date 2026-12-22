import assert from "node:assert/strict";
import { createElement } from "react";
import { QueryClientProvider } from "@tanstack/react-query";
import { renderToStaticMarkup } from "react-dom/server";
import { prerender } from "react-dom/static";
import { createServer } from "vite";

const routes = ["metrics", "model-eval", "dispatch", "reviews", "deploy", "cleanup", "log", "jobs", "history"];
const compactionRoutes = ["chat-compactions", "metrics/chat-compactions"];
const hrefs = (html) => [...html.matchAll(/href="#([^"]+)"/g)].map(([, href]) => href);

// Render the actual hash routes without starting a dashboard or fetching state.
globalThis.location = { hash: "#monitoring" };
globalThis.localStorage = { getItem: () => null };
globalThis.matchMedia = () => ({ matches: false, addEventListener() {} });

const vite = await createServer({ appType: "custom", server: { middlewareMode: true, ws: false, watch: null } });
const clients = [];
try {
  const {
    parseHash, parseProjectSub, parseAutomationSub, parseGardenerSub, projectHref, gardenerHref, routineEditHref,
    routineHref, routineRunHref, routeReplacement, PALETTE_TABS,
  } = await vite.ssrLoadModule("/src/app/navigation.ts");
  const { createQueryClient, queryKeys } = await vite.ssrLoadModule("/src/app/query.ts");
  const { default: App } = await vite.ssrLoadModule("/src/App.tsx");
  const withClient = (node) => {
    const client = createQueryClient();
    clients.push(client);
    return createElement(QueryClientProvider, { client }, node);
  };
  for (const hash of ["", "#unknown", "#toString", "#__proto__"]) {
    assert.equal(parseHash(hash).tab, "board");
  }
  assert.equal(parseHash("#jobs/%").sub, "%");
  for (const section of ["chat", "board", "milestones", "tickets", "settings"]) {
    const hash = projectHref("테스트 프로젝트", section, section === "settings" ? "repo 1" : "", "deploy");
    const { tab, sub, view } = parseHash(hash);
    assert.equal(tab, "projects");
    assert.equal(view, hash.slice(1).split("/").slice(0, 2).join("/"));
    assert.deepEqual(parseProjectSub(sub), {
      id: "테스트 프로젝트", section, conv: section === "settings" ? "repo 1" : "", part: section === "settings" ? "deploy" : "",
    });
  }
  const gid = "gh:bini59/toothpaste#92";
  const blocked = parseHash(projectHref("demo", "blocked", gid));
  assert.equal(blocked.tab, "projects");
  assert.deepEqual(parseProjectSub(blocked.sub), { id: "demo", section: "blocked", conv: gid, part: "" });
  assert.deepEqual(parseProjectSub(parseHash("#projects/demo/settings/repo/history").sub), {
    id: "demo", section: "settings", conv: "repo", part: "history",
  });
  const projects = [{ id: "demo", unsorted: false, repos: [{ name: "demo-repo" }] }];
  assert.equal(routeReplacement(parseHash("#projects/demo-repo/settings"), projects), "#projects/demo/settings/demo-repo");
  assert.equal(routeReplacement(parseHash("#projects/demo-repo/chat/c1"), projects), "#projects/demo/chat/c1");
  assert.equal(routeReplacement(parseHash(projectHref("demo-repo", "blocked", gid)), projects), blocked.hash);
  assert.equal(routeReplacement(parseHash("#projects/demo/settings"), projects), undefined);
  assert.equal(routeReplacement(parseHash("#settings/history"), null), "#history");
  assert.equal(routeReplacement(parseHash(""), []), "#start");
  const compaction = PALETTE_TABS.find(({ label }) => label === "채팅 압축");
  assert.equal(compaction?.key, "metrics/chat-compactions");
  for (const route of compactionRoutes) {
    const { tab, sub, view } = parseHash(`#${route}`);
    assert.deepEqual({ tab, sub, view }, { tab: "metrics", sub: "chat-compactions", view: compaction.key });
  }

  assert.deepEqual(parseAutomationSub(parseHash("#automations").sub), { section: "list" });
  assert.deepEqual(parseAutomationSub(parseHash("#automations/new").sub), { section: "new" });
  assert.deepEqual(parseAutomationSub(parseHash("#automations/runs").sub), { section: "runs" });
  assert.deepEqual(parseAutomationSub(parseHash("#automations/system").sub), { section: "system", jobId: "" });
  assert.deepEqual(parseAutomationSub(parseHash("#automations/system/launchd%2Ffoo").sub), { section: "system", jobId: "launchd/foo" });
  assert.deepEqual(parseAutomationSub(parseHash(routineHref("r_123")).sub), { section: "detail", routineId: "r_123" });
  assert.deepEqual(parseAutomationSub(parseHash(routineEditHref("r_123")).sub), { section: "edit", routineId: "r_123" });
  assert.deepEqual(parseAutomationSub(parseHash(routineRunHref("r_123", 42)).sub), {
    section: "run", routineId: "r_123", runId: 42, rawRunId: "42",
  });
  assert.deepEqual(parseAutomationSub(parseHash("#automations/r_123/runs/bad").sub), {
    section: "run", routineId: "r_123", runId: null, rawRunId: "bad",
  });
  const paletteRuns = PALETTE_TABS.find(({ key }) => key === "automations/runs");
  const paletteNew = PALETTE_TABS.find(({ key }) => key === "automations/new");
  assert.equal(paletteRuns?.group, "자동화");
  assert.equal(paletteNew?.group, "자동화");
  const paletteGardener = PALETTE_TABS.find(({ key }) => key === "gardener");
  assert.equal(paletteGardener?.label, "정원사");
  assert.equal(paletteGardener?.group, null);
  assert.equal(gardenerHref(), "#gardener");
  assert.equal(gardenerHref("toothpaste"), "#gardener/toothpaste");
  assert.deepEqual(parseGardenerSub(parseHash("#gardener").sub), { repo: "" });
  assert.deepEqual(parseGardenerSub(parseHash("#gardener/toothpaste").sub), { repo: "toothpaste" });

  const render = (hash, collapsed) => {
    location.hash = hash;
    localStorage.getItem = (key) => key === "tp.collapsed" && collapsed ? "1" : null;
    return renderToStaticMarkup(withClient(createElement(App, { me: {} })));
  };
  for (const collapsed of [false, true]) {
    const html = render("#monitoring", collapsed);
    const sidebar = html.match(/<aside\b.*?<\/aside>/s)[0];
    const main = html.match(/<main\b.*?<\/main>/s)[0];
    assert.deepEqual(hrefs(main), routes);
    const [expanded, rail, pinned] = [...sidebar.matchAll(/<nav\b.*?<\/nav>/gs)].map(([nav]) => nav);
    for (const nav of [expanded, rail]) {
      const links = hrefs(nav);
      assert.deepEqual(links.slice(0, 9), ["inbox", "chat", "board", "milestones", "office", "release", "automations", "gardener", "projects"]);
      assert(links.every((href) => !["monitoring", ...routes, ...compactionRoutes].includes(href)));
    }
    assert.deepEqual(hrefs(pinned), ["monitoring", "help"]);
    assert.match(pinned, /<a\b[^>]+href="#monitoring"[^>]+aria-current="page"/);
    assert.match(sidebar, /data-sidebar-compact-footer/);
    assert.match(sidebar, /data-footer-settings/);
    assert.match(sidebar, /data-connection-status=/);
  }
  for (const route of [...routes, ...compactionRoutes]) {
    const html = render(`#${route}`, false);
    assert.match(html, /<a\b[^>]+href="#monitoring"[^>]+aria-current="location"/);
    assert.match(html, /<header\b[\s\S]*?href="#monitoring"[^>]*>모니터링<\/a>/);
  }
  for (const route of ["automations", "automations/new", "automations/runs", "automations/system", "automations/r_123", "automations/r_123/edit", "automations/r_123/runs/42"]) {
    const html = render(`#${route}`, false);
    assert.match(html, /<a\b[^>]+href="#automations"[^>]+aria-current="page"/);
    assert.match(html, /<header\b[\s\S]*?>자동화</);
  }
  const chatHtml = render("#chat", false);
  assert.match(chatHtml, /<a\b[^>]+href="#chat"[^>]+aria-current="page"/);
  assert.match(chatHtml, /<header\b[\s\S]*?>전체 대화</);
  const autoEditHtml = render("#automations/r_123/edit", false);
  assert.match(autoEditHtml, /<header\b[\s\S]*?href="#automations"[^>]*>자동화<\/a>/);
  assert.match(autoEditHtml, /<header\b[\s\S]*?href="#automations\/r_123"[^>]*>r_123<\/a>/);
  assert.match(autoEditHtml, /<header\b[\s\S]*?>AI와 수정하기</);
  const autoRunHtml = render("#automations/r_123/runs/42", false);
  assert.match(autoRunHtml, /<header\b[\s\S]*?href="#automations"[^>]*>자동화<\/a>/);
  assert.match(autoRunHtml, /<header\b[\s\S]*?href="#automations\/r_123"[^>]*>r_123<\/a>/);
  assert.match(autoRunHtml, /<header\b[\s\S]*?>실행 #42</);

  for (const route of ["gardener", "gardener/toothpaste"]) {
    const html = render(`#${route}`, false);
    assert.match(html, /<a\b[^>]+href="#gardener"[^>]+aria-current="page"/);
    assert.match(html, /<header\b[\s\S]*?>정원사</);
  }
  const gardenerRepoHtml = render("#gardener/toothpaste", false);
  assert.match(gardenerRepoHtml, /<header\b[\s\S]*?href="#gardener"[^>]*>정원사<\/a>/);
  assert.match(gardenerRepoHtml, /<header\b[\s\S]*?>toothpaste</);

  {
    location.hash = "#gardener";
    localStorage.getItem = () => null;
    const client = createQueryClient();
    clients.push(client);
    client.setQueryData(queryKeys.gardenerOverview(), {
      global_enabled: true,
      garden: { enabled: true },
      eligible_count: 1,
      pending_proposals_count: 2,
      repos: [],
      proposals: [],
      runs: [],
    });
    const html = renderToStaticMarkup(createElement(QueryClientProvider, { client }, createElement(App, { me: {} })));
    assert.match(html, /정원사 · 2/);
  }
  for (const route of compactionRoutes) {
    location.hash = `#${route}`;
    const { prelude } = await prerender(withClient(createElement(App, { me: {} })));
    const html = await new Response(prelude).text();
    assert.match(html, /<main\b[\s\S]*?<a\b[^>]+href="#metrics\/chat-compactions"[^>]+aria-current="page"/);
  }
  console.log("monitoring navigation check ok");
} finally {
  for (const client of clients) client.clear();
  await vite.close();
}
