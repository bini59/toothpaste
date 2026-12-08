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
      invalidateGardenerQueries,
      invalidateNotificationQueries,
      invalidateRoutineQueries,
      invalidateStreamTopics,
      queryKeys,
    } = await vite.ssrLoadModule("/src/app/query.ts");
    const {
      STREAM_SAFETY_NET_MS,
      createDashboardStream,
      reconnectDelayMs,
      streamPollingInterval,
    } = await vite.ssrLoadModule("/src/app/stream.ts");

    const seedAll = (qc) => {
      qc.setQueryData(queryKeys.state(), { ok: 1 });
      qc.setQueryData(queryKeys.projects(), { projects: [], notifications_unread: 0 });
      qc.setQueryData(queryKeys.inbox(), { items: [], notifications: [] });
      qc.setQueryData(queryKeys.automationsAll(), { routines: [] });
      qc.setQueryData(queryKeys.routines(), { routines: [], stats: { total: 0, enabled: 0, running: 0, recent_24h_completed: 0, recent_24h_failed: 0 } });
      qc.setQueryData(queryKeys.routineDetail("r_1"), { routine: { id: "r_1" }, runs: [] });
      qc.setQueryData(queryKeys.routineRuns({ routine_id: "r_1", status: "running" }), { runs: [], total: 0 });
      qc.setQueryData(queryKeys.routineRunDetail(42), { run: { id: 42 }, routine: { id: "r_1" }, log_tail: {} });
      qc.setQueryData(queryKeys.gardenerOverview(), { global_enabled: true, repos: [], proposals: [], runs: [] });
      qc.setQueryData(queryKeys.gardenerRuns({ repo: "demo", limit: 50, offset: 0 }), { runs: [], total: 0 });
      qc.setQueryData(queryKeys.gardenerRunLog(1), { run: { id: 1 }, log_tail: {} });
      qc.setQueryData(queryKeys.gardenerFindings({ repo: "demo", status: "open" }), { findings: [], summary: [], counts: {} });
      qc.setQueryData(queryKeys.config(), { config: {} });
      qc.setQueryData(queryKeys.configHistory(), { rows: [] });
      qc.setQueryData(queryKeys.configHistory(["project:demo", "project:123"], 500), { rows: [] });
      qc.setQueryData(queryKeys.repoInfo("demo"), { repo: "demo" });
      qc.setQueryData(queryKeys.repoInfo("other"), { repo: "other" });
      qc.setQueryData(queryKeys.agentAccounts(), { tools: {} });
      qc.setQueryData(queryKeys.agentModels(), { agent_models: {} });
      qc.setQueryData(queryKeys.agentUsage(), {});
      qc.setQueryData(queryKeys.monitoring("/api/events"), { events: [] });
      qc.setQueryData(queryKeys.monitoring("/api/reviews"), { reviews: [] });
      qc.setQueryData(queryKeys.ticketHistory("demo", "t1"), { timeline: [] });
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

    // 5. SSE topic invalidation targets only matching React Query keys.
    const qc5 = createQueryClient();
    seedAll(qc5);
    await invalidateStreamTopics(qc5, ["state"]);
    assert.equal(isInvalid(qc5, queryKeys.state()), true);
    assert.equal(isInvalid(qc5, queryKeys.ticketHistory("demo", "t1")), true);
    assert.equal(isInvalid(qc5, queryKeys.gardenerOverview()), true);
    assert.equal(isInvalid(qc5, queryKeys.gardenerRuns({ repo: "demo", limit: 50, offset: 0 })), false);
    assert.equal(isInvalid(qc5, queryKeys.projects()), false);
    assert.equal(isInvalid(qc5, queryKeys.monitoring("/api/events")), false);

    seedAll(qc5);
    await invalidateStreamTopics(qc5, ["monitoring", "chat"]);
    assert.equal(isInvalid(qc5, queryKeys.monitoring("/api/events")), true);
    assert.equal(isInvalid(qc5, queryKeys.monitoring("/api/reviews")), true);
    assert.equal(isInvalid(qc5, queryKeys.gardenerOverview()), true);
    assert.equal(isInvalid(qc5, queryKeys.gardenerRuns({ repo: "demo", limit: 50, offset: 0 })), true);
    assert.equal(isInvalid(qc5, queryKeys.gardenerRunLog(1)), true);
    assert.equal(isInvalid(qc5, queryKeys.gardenerFindings({ repo: "demo", status: "open" })), true);
    assert.equal(isInvalid(qc5, queryKeys.inbox()), true);
    assert.equal(isInvalid(qc5, queryKeys.projects()), true);
    assert.equal(isInvalid(qc5, queryKeys.state()), false);
    assert.equal(isInvalid(qc5, queryKeys.automationsAll()), false);

    seedAll(qc5);
    await invalidateStreamTopics(qc5, ["automations"]);
    assert.equal(isInvalid(qc5, queryKeys.automationsAll()), true);
    assert.equal(isInvalid(qc5, queryKeys.routines()), true);
    assert.equal(isInvalid(qc5, queryKeys.routineDetail("r_1")), true);
    assert.equal(isInvalid(qc5, queryKeys.routineRuns({ routine_id: "r_1", status: "running" })), true);
    assert.equal(isInvalid(qc5, queryKeys.routineRunDetail(42)), true);
    assert.equal(isInvalid(qc5, queryKeys.state()), false);
    assert.equal(isInvalid(qc5, queryKeys.projects()), false);
    assert.equal(isInvalid(qc5, queryKeys.monitoring("/api/events")), false);

    seedAll(qc5);
    await invalidateRoutineQueries(qc5);
    assert.equal(isInvalid(qc5, queryKeys.routines()), true);
    assert.equal(isInvalid(qc5, queryKeys.routineDetail("r_1")), true);
    assert.equal(isInvalid(qc5, queryKeys.routineRuns({ routine_id: "r_1", status: "running" })), true);
    assert.equal(isInvalid(qc5, queryKeys.routineRunDetail(42)), true);
    assert.equal(isInvalid(qc5, queryKeys.state()), false);

    seedAll(qc5);
    await invalidateGardenerQueries(qc5);
    assert.equal(isInvalid(qc5, queryKeys.gardenerOverview()), true);
    assert.equal(isInvalid(qc5, queryKeys.gardenerRuns({ repo: "demo", limit: 50, offset: 0 })), true);
    assert.equal(isInvalid(qc5, queryKeys.gardenerRunLog(1)), true);
    assert.equal(isInvalid(qc5, queryKeys.gardenerFindings({ repo: "demo", status: "open" })), true);
    assert.equal(isInvalid(qc5, queryKeys.state()), false);

    // 6. SSE stream controller switches polling to safety-net when open and backs off on error.
    assert.equal(streamPollingInterval(true, 15_000), STREAM_SAFETY_NET_MS);
    assert.equal(streamPollingInterval(false, 15_000), 15_000);
    assert.deepEqual([0, 1, 2, 3, 4, 5].map((n) => reconnectDelayMs(n, 1000, 30_000)), [1000, 2000, 4000, 8000, 16_000, 30_000]);

    const qc6 = createQueryClient();
    seedAll(qc6);
    const sources = [];
    const scheduled = [];
    let nextTimerId = 1;
    const topicCalls = [];
    const stream = createDashboardStream({
      queryClient: qc6,
      createEventSource(url) {
        const listeners = new Map();
        const es = {
          url,
          closed: false,
          addEventListener(type, fn) {
            if (!listeners.has(type)) listeners.set(type, []);
            listeners.get(type).push(fn);
          },
          emit(type, payload) {
            for (const fn of listeners.get(type) ?? []) fn(payload);
          },
          close() {
            es.closed = true;
          },
        };
        sources.push(es);
        return es;
      },
      setTimer(fn, ms) {
        const id = nextTimerId++;
        scheduled.push({ id, fn, ms, cleared: false });
        return id;
      },
      clearTimer(id) {
        const entry = scheduled.find((t) => t.id === id);
        if (entry) entry.cleared = true;
      },
      onTopic(topic) {
        topicCalls.push(topic);
      },
    });

    assert.equal(sources.length, 1);
    assert.equal(sources[0].url, "/api/stream");
    assert.equal(stream.getConnected(), false);

    sources[0].emit("ready", { data: '{"topics":["state"],"version":1}' });
    assert.equal(stream.getConnected(), true);
    assert.equal(isInvalid(qc6, queryKeys.state()), false);

    sources[0].emit("update", { data: '{"topics":["state","monitoring","automations"],"version":2}' });
    await Promise.resolve();
    assert.equal(isInvalid(qc6, queryKeys.state()), true);
    assert.equal(isInvalid(qc6, queryKeys.monitoring("/api/events")), true);
    assert.equal(isInvalid(qc6, queryKeys.automationsAll()), true);
    assert.deepEqual(topicCalls, ["state", "monitoring", "automations"]);

    // Error closes current EventSource, restores fallback polling, and backs off exponentially.
    sources[0].emit("error", {});
    assert.equal(sources[0].closed, true);
    assert.equal(stream.getConnected(), false);
    assert.equal(scheduled.length, 1);
    assert.equal(scheduled[0].ms, 1000);

    scheduled[0].fn();
    assert.equal(sources.length, 2);
    sources[1].emit("error", {});
    assert.equal(scheduled.length, 2);
    assert.equal(scheduled[1].ms, 2000);

    // Reconnecting invalidates topics once to catch up missed changes and resets backoff.
    seedAll(qc6);
    scheduled[1].fn();
    assert.equal(sources.length, 3);
    sources[2].emit("open", {});
    await Promise.resolve();
    assert.equal(stream.getConnected(), true);
    assert.equal(isInvalid(qc6, queryKeys.state()), true);
    assert.equal(isInvalid(qc6, queryKeys.projects()), true);
    assert.equal(isInvalid(qc6, queryKeys.monitoring("/api/events")), true);
    assert.equal(isInvalid(qc6, queryKeys.automationsAll()), true);

    sources[2].emit("error", {});
    assert.equal(scheduled[2].ms, 1000);

    stream.close();
    assert.equal(sources[2].closed, true);
    assert.equal(scheduled[2].cleared, true);
    assert.equal(stream.getConnected(), false);
    for (const qc of [qc5, qc6]) qc.clear();
  } finally {
    await vite.close();
  }
});
