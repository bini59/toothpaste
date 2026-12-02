import assert from "node:assert/strict";
import { test } from "node:test";
import { createServer } from "vite";

test("query key factory and invalidation helpers keep caches consistent", async () => {
  const vite = await createServer({ appType: "custom", server: { middlewareMode: true, ws: false, watch: null } });
  try {
    const {
      createQueryClient,
      invalidateAgentQueries,
      invalidateConfigQueries,
      invalidateDashboardQueries,
      invalidateNotificationQueries,
      queryKeys,
    } = await vite.ssrLoadModule("/src/app/query.ts");

    const seedAll = (qc) => {
      qc.setQueryData(queryKeys.state(), { ok: 1 });
      qc.setQueryData(queryKeys.projects(), { projects: [], notifications_unread: 0 });
      qc.setQueryData(queryKeys.inbox(), { items: [], notifications: [] });
      qc.setQueryData(queryKeys.config(), { config: {} });
      qc.setQueryData(queryKeys.configHistory(), { rows: [] });
      qc.setQueryData(queryKeys.configHistory(["project:demo", "project:123"], 500), { rows: [] });
      qc.setQueryData(queryKeys.repoInfo("demo"), { repo: "demo" });
      qc.setQueryData(queryKeys.repoInfo("other"), { repo: "other" });
      qc.setQueryData(queryKeys.agentAccounts(), { tools: {} });
      qc.setQueryData(queryKeys.agentModels(), { agent_models: {} });
      qc.setQueryData(queryKeys.agentUsage(), {});
    };
    const isInvalid = (qc, key) => qc.getQueryState(key)?.isInvalidated === true;

    // Config history keys sort scopes deterministically so identical scope sets share one cache entry.
    assert.deepEqual(
      queryKeys.configHistory(["project:b", "project:a"], 500),
      queryKeys.configHistory(["project:a", "project:b"], 500),
    );

    // 1. Config invalidation marks config + all history scopes + targeted repo + optional projects/state.
    const qc1 = createQueryClient();
    seedAll(qc1);
    await invalidateConfigQueries(qc1, { repo: "demo", projects: true, state: true });
    assert.equal(isInvalid(qc1, queryKeys.config()), true);
    assert.equal(isInvalid(qc1, queryKeys.configHistory()), true);
    assert.equal(isInvalid(qc1, queryKeys.configHistory(["project:demo", "project:123"], 500)), true);
    assert.equal(isInvalid(qc1, queryKeys.repoInfo("demo")), true);
    assert.equal(isInvalid(qc1, queryKeys.repoInfo("other")), false);
    assert.equal(isInvalid(qc1, queryKeys.projects()), true);
    assert.equal(isInvalid(qc1, queryKeys.state()), true);
    assert.equal(isInvalid(qc1, queryKeys.agentAccounts()), false);

    // 2. Agent invalidation marks accounts, models, and usage together.
    const qc2 = createQueryClient();
    seedAll(qc2);
    await invalidateAgentQueries(qc2);
    assert.equal(isInvalid(qc2, queryKeys.agentAccounts()), true);
    assert.equal(isInvalid(qc2, queryKeys.agentModels()), true);
    assert.equal(isInvalid(qc2, queryKeys.agentUsage()), true);
    assert.equal(isInvalid(qc2, queryKeys.config()), false);

    // 3. Dashboard action invalidation marks state + projects + inbox.
    const qc3 = createQueryClient();
    seedAll(qc3);
    await invalidateDashboardQueries(qc3, { projects: true, inbox: true });
    assert.equal(isInvalid(qc3, queryKeys.state()), true);
    assert.equal(isInvalid(qc3, queryKeys.projects()), true);
    assert.equal(isInvalid(qc3, queryKeys.inbox()), true);
    assert.equal(isInvalid(qc3, queryKeys.config()), false);

    // 4. Notification read invalidation marks projects + inbox.
    const qc4 = createQueryClient();
    seedAll(qc4);
    await invalidateNotificationQueries(qc4);
    assert.equal(isInvalid(qc4, queryKeys.projects()), true);
    assert.equal(isInvalid(qc4, queryKeys.inbox()), true);
    assert.equal(isInvalid(qc4, queryKeys.state()), false);

    for (const qc of [qc1, qc2, qc3, qc4]) qc.clear();
  } finally {
    await vite.close();
  }
});
