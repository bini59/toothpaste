import assert from "node:assert/strict";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { test } from "node:test";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createServer } from "vite";

function renderUpdate(Update, queryKeys, info) {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false, staleTime: Number.POSITIVE_INFINITY } },
  });
  client.setQueryData(queryKeys.update(), info);
  return renderToStaticMarkup(
    createElement(
      QueryClientProvider,
      { client },
      createElement(Update, { onDone: () => {} }),
    ),
  );
}

test("Update view hides stale docker done message and reload button", async () => {
  const vite = await createServer({
    appType: "custom",
    optimizeDeps: { noDiscovery: true, include: [] },
    server: { middlewareMode: true, ws: false, watch: null },
  });
  try {
    const { Update } = await vite.ssrLoadModule("/src/views/Update.tsx");
    const { queryKeys } = await vite.ssrLoadModule("/src/app/query.ts");

    const withNewRelease = renderUpdate(Update, queryKeys, {
      current: "v0.15.0",
      latest: "v0.16.0",
      checked_at: "2026-12-30T00:00:00Z",
      blocked: null,
      available: true,
      command: null,
      notes: [{ tag: "v0.16.0", items: ["fix bug"] }],
      docker_update: {
        id: "job-prev",
        tag: "v0.15.0",
        state: "done",
        message: "v0.15.0 업데이트를 완료했어요",
      },
    });
    assert.match(withNewRelease, /v0\.15\.0 → v0\.16\.0/);
    assert.match(withNewRelease, /지금 확인/);
    assert.match(withNewRelease, /업데이트</);
    assert.match(withNewRelease, /릴리즈 노트/);
    assert.doesNotMatch(withNewRelease, /v0\.15\.0 업데이트를 완료했어요/);
    assert.doesNotMatch(withNewRelease, /새로고침/);

    const upToDate = renderUpdate(Update, queryKeys, {
      current: "v0.15.0",
      latest: "v0.15.0",
      checked_at: "2026-12-30T00:00:00Z",
      blocked: null,
      available: false,
      command: null,
      notes: [],
      docker_update: {
        id: "job-prev",
        tag: "v0.15.0",
        state: "done",
        message: "v0.15.0 업데이트를 완료했어요",
      },
    });
    assert.match(upToDate, /최신 버전이에요/);
    assert.match(upToDate, /지금 확인/);
    assert.doesNotMatch(upToDate, /v0\.15\.0 업데이트를 완료했어요/);
    assert.doesNotMatch(upToDate, /새로고침/);

    const failed = renderUpdate(Update, queryKeys, {
      current: "v0.15.0",
      latest: "v0.16.0",
      checked_at: "2026-12-30T00:00:00Z",
      blocked: null,
      available: true,
      command: null,
      notes: [],
      docker_update: {
        id: "job-cur",
        tag: "v0.16.0",
        state: "failed",
        message: "이미지를 받지 못했어요",
      },
    });
    assert.match(failed, /이미지를 받지 못했어요/);
    assert.doesNotMatch(failed, /새로고침/);
  } finally {
    await vite.close();
  }
});
