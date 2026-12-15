import assert from "node:assert/strict";
import { createElement } from "react";
import { QueryClientProvider } from "@tanstack/react-query";
import { renderToStaticMarkup } from "react-dom/server";
import { test } from "node:test";
import { createServer } from "vite";

globalThis.matchMedia ??= () => ({ matches: false, addEventListener() {} });

function makeMemoryStorage() {
  const map = new Map();
  return {
    map,
    getItem: (k) => (map.has(k) ? map.get(k) : null),
    setItem: (k, v) => {
      map.set(k, String(v));
    },
    removeItem: (k) => {
      map.delete(k);
    },
  };
}

function makeFakeStreamHub() {
  const created = [];
  const createEventSource = (path, client, opts = {}) => {
    const listeners = new Map();
    const record = {
      path,
      client,
      opts,
      closed: false,
      emit(type, data) {
        if (record.closed) return;
        const list = listeners.get(type) ?? [];
        for (const fn of [...list]) {
          fn(data === undefined ? {} : { data: typeof data === "string" ? data : JSON.stringify(data) });
        }
      },
      source: {
        addEventListener(type, fn) {
          let list = listeners.get(type);
          if (!list) {
            list = [];
            listeners.set(type, list);
          }
          list.push(fn);
        },
        close() {
          record.closed = true;
        },
      },
    };
    created.push(record);
    return record.source;
  };
  return { created, createEventSource };
}

test("multi-profile inbox subscription, offline/401 isolation, merging, one-click jump, and SSR", async () => {
  const root = new URL("../..", import.meta.url).pathname;
  const vite = await createServer({
    root,
    appType: "custom",
    server: { middlewareMode: true, ws: false, watch: null },
  });
  const clients = [];
  try {
    const profilesMod = await vite.ssrLoadModule("/src/app/profiles.ts");
    const apiMod = await vite.ssrLoadModule("/src/api.ts");
    const multiMod = await vite.ssrLoadModule("/src/app/multiInbox.ts");
    const queryMod = await vite.ssrLoadModule("/src/app/query.ts");
    const { ProfileSwitcher } = await vite.ssrLoadModule("/src/components/ProfileSwitcher.tsx");
    const { Inbox } = await vite.ssrLoadModule("/src/views/Inbox.tsx");

    const storage = makeMemoryStorage();
    profilesMod.configureProfileStorageForTest(storage);
    try {
      const pDefault = profilesMod.getActiveProfile();
      const pOffice = profilesMod.upsertRemoteProfile({
        id: "srv-office",
        name: "회사 서버",
        url: "https://office.example.com",
        color: "info",
        token: "office-token-1",
        login: "alice",
        meta: {
          name: "회사 서버",
          version: "v1.0.0",
          api_version: 1,
          mode: "docker",
          capabilities: ["bearer_auth", "fetch_sse", "file_token"],
        },
      });
      const pLocalDown = profilesMod.upsertRemoteProfile({
        id: "srv-local",
        name: "로컬 맥미니",
        url: "http://127.0.0.1:43032",
        color: "warning",
        token: "",
      });
      const pExpired = profilesMod.upsertRemoteProfile({
        id: "srv-expired",
        name: "만료 서버",
        url: "https://expired.example.com",
        color: "danger",
        token: "expired-token",
      });
      const pNoToken = profilesMod.upsertRemoteProfile({
        id: "srv-notoken",
        name: "미인증 원격",
        url: "https://noauth.example.com",
        color: "secondary",
        token: "",
      });

      const allProfiles = profilesMod.getProfiles();
      assert.equal(allProfiles.length, 5);
      assert.equal(multiMod.isProfileSubscribable(pDefault), true);
      assert.equal(multiMod.isProfileSubscribable(pOffice), true);
      assert.equal(multiMod.isProfileSubscribable(pLocalDown), true);
      assert.equal(multiMod.isProfileSubscribable(pNoToken), false);

      // 1. summarizeProfileInbox counts urgent/action/info/chatUnread accurately
      const summary = multiMod.summarizeProfileInbox({
        items: [
          { id: "c1", title: "채팅 1", project_id: "p1", project: "P1", unread: 2, last_id: 10, preview: "hi", failed: false, at: "2026-12-10T10:00:00Z" },
          { id: "c2", title: "채팅 2", project_id: "p2", project: "P2", unread: 3, last_id: 20, preview: "ok", failed: false, at: "2026-12-10T11:00:00Z" },
        ],
        notifications: [
          { id: 1, ts: "2026-12-10T09:00:00Z", kind: "blocked", priority: "urgent", ticket_gid: "t1", title: "TP-1 답변 필요: 확인", body: "", href: "#projects/p1/blocked/t1", ticket_key: "TP-1", ticket_url: null },
          { id: 2, ts: "2026-12-10T09:30:00Z", kind: "review_approved", priority: "action", ticket_gid: "t2", title: "TP-2 PR #1 AI 리뷰: 승인", body: "", href: "#board", ticket_key: "TP-2", ticket_url: null },
          { id: 3, ts: "2026-12-10T09:45:00Z", kind: "deploy_done", priority: "info", ticket_gid: null, title: "배포 완료", body: "", href: "#release", ticket_key: null, ticket_url: null },
        ],
      });
      assert.deepEqual(summary, {
        urgent: 1,
        action: 1,
        info: 1,
        actionable: 2,
        chatUnread: 5,
        chatThreads: 2,
        totalBadgeCount: 7,
      });

      // 2. Parallel background controller + offline/401 isolation (never triggers global 401 redirect)
      let globalUnauthorizedCalls = 0;
      apiMod.setRemoteUnauthorizedHandler(() => {
        globalUnauthorizedCalls += 1;
      });
      const fetchedUrls = [];
      let officeVersion = 1;
      const fakeFetch = async (url, init) => {
        fetchedUrls.push({ url, auth: new Headers(init?.headers).get("Authorization") });
        if (url === "/api/chat/inbox") {
          return new Response(
            JSON.stringify({
              items: [
                {
                  id: "def-chat",
                  title: "기본 서버 대화",
                  project_id: "core",
                  project: "Core",
                  unread: 1,
                  last_id: 50,
                  preview: "기본 서버 새 답장",
                  failed: false,
                  at: "2026-12-10T10:00:00Z",
                },
              ],
              notifications: [
                {
                  id: 101,
                  ts: "2026-12-10T10:05:00Z",
                  kind: "review_approved",
                  priority: "action",
                  ticket_gid: "g1",
                  title: "CORE-10 리뷰 승인",
                  body: "LGTM",
                  href: "#board",
                  ticket_key: "CORE-10",
                  ticket_url: null,
                },
                {
                  id: 102,
                  ts: "2026-12-10T08:00:00Z",
                  kind: "deploy_done",
                  priority: "info",
                  ticket_gid: null,
                  title: "Core 배포 완료",
                  body: "",
                  href: "#release",
                  ticket_key: null,
                  ticket_url: null,
                },
              ],
            }),
            { status: 200 },
          );
        }
        if (url === "https://office.example.com/api/chat/inbox") {
          const auth = new Headers(init?.headers).get("Authorization");
          assert.equal(auth, "Bearer office-token-1");
          return new Response(
            JSON.stringify({
              items: [
                {
                  id: "off-chat",
                  title: "회사 서버 대화",
                  project_id: "ops",
                  project: "Ops",
                  unread: officeVersion === 1 ? 2 : 4,
                  last_id: 88,
                  preview: officeVersion === 1 ? "회사 서버 답장" : "업데이트된 답장",
                  failed: false,
                  at: "2026-12-10T11:30:00Z",
                },
              ],
              notifications: [
                {
                  id: 201,
                  ts: "2026-12-10T09:50:00Z",
                  kind: "blocked",
                  priority: "urgent",
                  ticket_gid: "ops-9",
                  title: "OPS-9 답변 필요: 승인 기준",
                  body: "확인 필요",
                  href: "#projects/ops/blocked/ops-9",
                  ticket_key: "OPS-9",
                  ticket_url: "https://github.com/example/ops/issues/9",
                },
                {
                  id: 202,
                  ts: "2026-12-10T11:00:00Z",
                  kind: "routine_done",
                  priority: "info",
                  ticket_gid: null,
                  title: "야간 점검 완료",
                  body: "",
                  href: "#automations/nightly/runs/7",
                  ticket_key: null,
                  ticket_url: null,
                },
              ],
            }),
            { status: 200 },
          );
        }
        if (url === "http://127.0.0.1:43032/api/chat/inbox") {
          throw new TypeError("Failed to fetch");
        }
        if (url === "https://expired.example.com/api/chat/inbox") {
          return new Response(JSON.stringify({ error: "unauthorized" }), { status: 401 });
        }
        throw new Error(`Unexpected fetch URL: ${url}`);
      };

      const streamHub = makeFakeStreamHub();
      const ctrl = multiMod.createMultiInboxController({
        fetchImpl: fakeFetch,
        createEventSource: streamHub.createEventSource,
        pollIntervalMs: 60_000,
        safetyNetMs: 300_000,
        offlineRetryMs: 60_000,
        debounceMs: 5,
      });

      try {
        ctrl.syncProfiles(allProfiles, pDefault.id);
        await new Promise((r) => setTimeout(r, 25));

        const snap1 = ctrl.getSnapshot();
        assert.equal(globalUnauthorizedCalls, 0);
        // Tokenless non-loopback remote profile never issued a request
        assert.equal(fetchedUrls.some((c) => c.url.includes("noauth.example.com")), false);

        assert.equal(snap1[pDefault.id].status, "online");
        assert.equal(snap1[pDefault.id].badge.action, 1);
        assert.equal(snap1[pDefault.id].badge.chatUnread, 1);
        assert.equal(snap1[pDefault.id].badge.totalBadgeCount, 2);

        assert.equal(snap1[pOffice.id].status, "online");
        assert.equal(snap1[pOffice.id].badge.urgent, 1);
        assert.equal(snap1[pOffice.id].badge.chatUnread, 2);
        assert.equal(snap1[pOffice.id].badge.totalBadgeCount, 3);

        assert.equal(snap1[pLocalDown.id].status, "offline");
        assert.equal(snap1[pLocalDown.id].data, null);

        assert.equal(snap1[pExpired.id].status, "unauthorized");
        assert.equal(snap1[pExpired.id].error, "인증 만료");

        assert.equal(snap1[pNoToken.id].status, "unauthorized");
        assert.equal(snap1[pNoToken.id].error, "로그인 필요");

        // Only non-active online profile with fetch_sse opens background SSE
        assert.equal(streamHub.created.length, 1);
        assert.equal(streamHub.created[0].client.baseUrl, "https://office.example.com");

        // SSE update triggers background refresh
        officeVersion = 2;
        streamHub.created[0].emit("open");
        assert.equal(ctrl.getSnapshot()[pOffice.id].streamConnected, true);
        streamHub.created[0].emit("update", { topics: ["chat"] });
        await new Promise((r) => setTimeout(r, 30));
        assert.equal(ctrl.getSnapshot()[pOffice.id].badge.chatUnread, 4);

        // Background SSE 401 isolates only that profile and never calls global unauthorized handler
        streamHub.created[0].opts.onUnauthorized();
        assert.equal(ctrl.getSnapshot()[pOffice.id].status, "unauthorized");
        assert.equal(ctrl.getSnapshot()[pDefault.id].status, "online");
        assert.equal(globalUnauthorizedCalls, 0);

        // Reset office back to online via refreshProfile for merge & jump tests
        officeVersion = 1;
        await ctrl.refreshProfile(pOffice.id);
        const snapReady = ctrl.getSnapshot();
        assert.equal(snapReady[pOffice.id].status, "online");

        // 3. mergeMultiProfileInbox merges online profiles in priority/time order & isolates offline/401
        const merged = multiMod.mergeMultiProfileInbox(allProfiles, snapReady, { priority: "all", kind: "all" });
        assert.deepEqual(
          merged.connectedProfiles.map((e) => e.profile.id),
          [pDefault.id, pOffice.id],
        );
        assert.deepEqual(
          merged.unavailableProfiles.map((e) => [e.profile.id, e.status]),
          [
            [pLocalDown.id, "offline"],
            [pExpired.id, "unauthorized"],
            [pNoToken.id, "unauthorized"],
          ],
        );
        // Urgent OPS-9 (09:50) from Office sorts ahead of newer Action CORE-10 (10:05) from Default
        assert.deepEqual(
          merged.attentionAlerts.map((a) => [a.profileId, a.id, a.resolvedPriority]),
          [
            [pOffice.id, 201, "urgent"],
            [pDefault.id, 101, "action"],
          ],
        );
        // Chats sort newest first across servers (Office 11:30 before Default 10:00)
        assert.deepEqual(
          merged.chatItems.map((c) => [c.profileId, c.id]),
          [
            [pOffice.id, "off-chat"],
            [pDefault.id, "def-chat"],
          ],
        );
        // Info alerts sort newest first across servers (Office 11:00 before Default 08:00)
        assert.deepEqual(
          merged.infoAlerts.map((a) => [a.profileId, a.id]),
          [
            [pOffice.id, 202],
            [pDefault.id, 102],
          ],
        );
        assert.equal(merged.summary.urgent, 1);
        assert.equal(merged.summary.action, 1);
        assert.equal(merged.summary.info, 2);
        assert.equal(merged.chatCount, 2);

        // 4. One-click profile jump: switches profile before routing and marks read on target server
        const events = [];
        const readRequests = [];
        const jumpFetch = async (url, init) => {
          readRequests.push({
            url,
            auth: new Headers(init?.headers).get("Authorization"),
            body: JSON.parse(String(init?.body ?? "{}")),
          });
          return new Response(JSON.stringify({ ok: true }), { status: 200 });
        };

        const alertJump = multiMod.openUnifiedInboxItem(
          {
            kind: "alert",
            profileId: pOffice.id,
            alertId: 201,
            href: "#projects/ops/blocked/ops-9",
          },
          {
            activeProfileId: pDefault.id,
            profiles: allProfiles,
            selectProfile: (id) => events.push(["select", id]),
            navigateHash: (hash) => events.push(["hash", hash]),
            markRead: (target, profile) => multiMod.markTargetRead(target, profile, jumpFetch),
          },
        );
        await alertJump.readPromise;
        assert.equal(alertJump.switchedProfile, true);
        assert.deepEqual(events, [
          ["select", pOffice.id],
          ["hash", "#projects/ops/blocked/ops-9"],
        ]);
        assert.deepEqual(readRequests[0], {
          url: "https://office.example.com/api/notifications/read",
          auth: "Bearer office-token-1",
          body: { id: 201 },
        });

        // Chat jump from remote profile
        events.length = 0;
        const chatJump = multiMod.openUnifiedInboxItem(
          {
            kind: "chat",
            profileId: pOffice.id,
            conversationId: "off-chat",
            lastId: 88,
            href: "#projects/ops/chat/off-chat",
          },
          {
            activeProfileId: pDefault.id,
            profiles: allProfiles,
            selectProfile: (id) => events.push(["select", id]),
            navigateHash: (hash) => events.push(["hash", hash]),
            markRead: (target, profile) => multiMod.markTargetRead(target, profile, jumpFetch),
          },
        );
        await chatJump.readPromise;
        assert.deepEqual(events, [
          ["select", pOffice.id],
          ["hash", "#projects/ops/chat/off-chat"],
        ]);
        assert.deepEqual(readRequests[1], {
          url: "https://office.example.com/api/chat/read",
          auth: "Bearer office-token-1",
          body: { id: "off-chat", upto: 88 },
        });

        // Item on already-active profile navigates without calling selectProfile
        events.length = 0;
        const sameJump = multiMod.openUnifiedInboxItem(
          {
            kind: "alert",
            profileId: pDefault.id,
            alertId: 101,
            href: "#board",
          },
          {
            activeProfileId: pDefault.id,
            profiles: allProfiles,
            selectProfile: (id) => events.push(["select", id]),
            navigateHash: (hash) => events.push(["hash", hash]),
            markRead: (target, profile) => multiMod.markTargetRead(target, profile, jumpFetch),
          },
        );
        await sameJump.readPromise;
        assert.equal(sameJump.switchedProfile, false);
        assert.deepEqual(events, [["hash", "#board"]]);
        assert.deepEqual(readRequests[2], {
          url: "/api/notifications/read",
          auth: null,
          body: { id: 101 },
        });

        // External link does not switch profile and still marks read on target server
        events.length = 0;
        const extJump = multiMod.openUnifiedInboxItem(
          {
            kind: "alert",
            profileId: pOffice.id,
            alertId: 201,
            href: "https://github.com/example/ops/pull/5",
          },
          {
            activeProfileId: pDefault.id,
            profiles: allProfiles,
            selectProfile: (id) => events.push(["select", id]),
            navigateHash: (hash) => events.push(["hash", hash]),
            openExternal: (url) => events.push(["ext", url]),
            markRead: (target, profile) => multiMod.markTargetRead(target, profile, jumpFetch),
          },
        );
        await extJump.readPromise;
        assert.equal(extJump.external, true);
        assert.equal(extJump.switchedProfile, false);
        assert.deepEqual(events, [["ext", "https://github.com/example/ops/pull/5"]]);

        // 5. Batch read-all across servers isolates partial failures
        const batchCalls = [];
        const batchRes = await multiMod.markMultiProfileAllRead(
          merged.allChatItems,
          merged.nonUrgentAlerts,
          false,
          allProfiles,
          async (url, init) => {
            batchCalls.push({ url, body: JSON.parse(String(init?.body ?? "{}")) });
            if (url.startsWith("https://office.example.com")) {
              return new Response(JSON.stringify({ error: "boom" }), { status: 500 });
            }
            return new Response(JSON.stringify({ ok: true }), { status: 200 });
          },
        );
        assert.deepEqual(batchRes.succeededProfileIds, [pDefault.id]);
        assert.equal(batchRes.errors.length, 1);
        assert.equal(batchRes.errors[0].profileId, pOffice.id);
        assert.equal(batchCalls.length, 2);

        // 6. SSR checks: ProfileSwitcher dropdown badges + Unified Inbox ("전체 서버")
        const switcherHtml = renderToStaticMarkup(
          createElement(ProfileSwitcher, {
            profiles: allProfiles,
            activeProfile: pDefault,
            profileInboxes: snapReady,
            defaultOpen: true,
            onSelect: () => {},
            onAdd: () => {},
            onEdit: () => {},
          }),
        );
        assert.doesNotMatch(switcherHtml, /<nav\b/);
        assert.match(switcherHtml, /data-profile-other-unread[^>]*>\+3</);
        assert.match(switcherHtml, /data-profile-urgent-dot="srv-office"/);
        assert.match(switcherHtml, /data-profile-badge-count="srv-office"[^>]*>3</);
        assert.match(switcherHtml, /data-profile-badge-count="default"[^>]*>2</);
        assert.match(switcherHtml, /오프라인/);
        assert.match(switcherHtml, /인증 만료/);
        assert.match(switcherHtml, /로그인 필요/);

        const qc = queryMod.createQueryClient();
        clients.push(qc);
        const unifiedHtml = renderToStaticMarkup(
          createElement(
            QueryClientProvider,
            { client: qc },
            createElement(Inbox, {
              onChanged: () => {},
              initialScope: "all",
              profileInboxesOverride: snapReady,
            }),
          ),
        );
        assert.match(unifiedHtml, /현재 서버/);
        assert.match(unifiedHtml, /전체 서버 \(5\)/);
        assert.match(unifiedHtml, /연결됨 2\/5/);
        assert.match(unifiedHtml, /일부 서버는 제외됐어요:/);
        assert.match(unifiedHtml, /data-server-badge/);
        assert.match(unifiedHtml, /회사 서버/);
        assert.match(unifiedHtml, /OPS-9/);
        assert.match(unifiedHtml, /답변 필요/);
        assert.match(unifiedHtml, /CORE-10 리뷰 승인/);
        assert.match(unifiedHtml, /회사 서버 대화/);
        assert.match(unifiedHtml, /기본 서버 대화/);
        // Urgent OPS-9 from Office precedes Action CORE-10 from Default
        assert.ok(unifiedHtml.indexOf("OPS-9") < unifiedHtml.indexOf("CORE-10 리뷰 승인"));

        // 7. Regression checks: href sanitization, uppercase HTTPS external jump, loading vs unavailable SSR, ingestProfileInbox race
        assert.equal(multiMod.sanitizeInboxHref("javascript:alert(1)"), "#board");
        assert.equal(multiMod.sanitizeInboxHref("data:text/html,<script>1</script>", ""), "");
        assert.equal(multiMod.sanitizeInboxHref("HTTPS://example.com/pr/1"), "HTTPS://example.com/pr/1");
        assert.equal(multiMod.sanitizeInboxHref("#automations/r1"), "#automations/r1");

        const upperEvents = [];
        const upperRes = multiMod.openUnifiedInboxItem(
          { kind: "alert", profileId: pOffice.id, alertId: 201, href: "HTTPS://github.com/example/ops/pull/9" },
          {
            activeProfileId: pDefault.id,
            profiles: allProfiles,
            selectProfile: (id) => upperEvents.push(["select", id]),
            navigateHash: (h) => upperEvents.push(["hash", h]),
            openExternal: (u) => upperEvents.push(["ext", u]),
            markRead: async () => {},
          },
        );
        await upperRes.readPromise;
        assert.equal(upperRes.external, true);
        assert.equal(upperRes.switchedProfile, false);
        assert.deepEqual(upperEvents, [["ext", "HTTPS://github.com/example/ops/pull/9"]]);

        const partialLoadingHtml = renderToStaticMarkup(
          createElement(
            QueryClientProvider,
            { client: qc },
            createElement(Inbox, {
              onChanged: () => {},
              initialScope: "all",
              profileInboxesOverride: {
                [pDefault.id]: {
                  profileId: pDefault.id,
                  status: "loading",
                  data: null,
                  badge: { urgent: 0, action: 0, info: 0, actionable: 0, chatUnread: 0, chatThreads: 0, totalBadgeCount: 0 },
                  error: "",
                  updatedAt: null,
                  streamConnected: false,
                },
                [pNoToken.id]: {
                  profileId: pNoToken.id,
                  status: "unauthorized",
                  data: null,
                  badge: { urgent: 0, action: 0, info: 0, actionable: 0, chatUnread: 0, chatThreads: 0, totalBadgeCount: 0 },
                  error: "로그인 필요",
                  updatedAt: null,
                  streamConnected: false,
                },
              },
            }),
          ),
        );
        assert.match(partialLoadingHtml, /불러오는 중…/);
        assert.doesNotMatch(partialLoadingHtml, /연결된 서버가 없어요/);

        // ingestProfileInbox supersedes an older in-flight poll
        let resolveSlowPoll;
        const slowCtrl = multiMod.createMultiInboxController({
          fetchImpl: () =>
            new Promise((resolve) => {
              resolveSlowPoll = () =>
                resolve(new Response(JSON.stringify({ items: [], notifications: [{ id: 999, ts: "2026-12-10T00:00:00Z", kind: "deploy_done", title: "stale", body: "", href: "#board", ticket_gid: null, ticket_key: null, ticket_url: null }] }), { status: 200 }));
            }),
        });
        try {
          slowCtrl.syncProfiles([pDefault], pDefault.id);
          slowCtrl.ingestProfileInbox(pDefault.id, {
            items: [],
            notifications: [
              { id: 1, ts: "2026-12-10T12:00:00Z", kind: "blocked", priority: "urgent", title: "fresh", body: "", href: "#board", ticket_gid: null, ticket_key: "TP-1", ticket_url: null },
            ],
          });
          resolveSlowPoll?.();
          await new Promise((r) => setTimeout(r, 15));
          assert.equal(slowCtrl.getSnapshot()[pDefault.id].data.notifications[0].id, 1);
        } finally {
          slowCtrl.dispose();
        }

        // SSE onUnauthorized racing with an in-flight poll must stay unauthorized and schedule no retry timers
        const raceStreamHub = makeFakeStreamHub();
        let officeFetchCount = 0;
        let raceTimersScheduled = 0;
        const raceCtrl = multiMod.createMultiInboxController({
          fetchImpl: (url, init) => {
            if (url === "/api/chat/inbox") {
              return Promise.resolve(new Response(JSON.stringify({ items: [], notifications: [] }), { status: 200 }));
            }
            if (url === "https://office.example.com/api/chat/inbox") {
              officeFetchCount += 1;
              if (officeFetchCount === 1) {
                return Promise.resolve(new Response(JSON.stringify({ items: [], notifications: [] }), { status: 200 }));
              }
              return new Promise((_, reject) => {
                init?.signal?.addEventListener("abort", () => reject(new DOMException("aborted", "AbortError")), {
                  once: true,
                });
              });
            }
            return Promise.reject(new Error(`Unexpected URL: ${url}`));
          },
          createEventSource: raceStreamHub.createEventSource,
          setTimer: (fn, ms) => {
            raceTimersScheduled += 1;
            return setTimeout(fn, ms);
          },
          clearTimer: (id) => clearTimeout(id),
          pollIntervalMs: 60_000,
          offlineRetryMs: 60_000,
        });
        try {
          raceCtrl.syncProfiles([pDefault, pOffice], pDefault.id);
          await new Promise((r) => setTimeout(r, 15));
          assert.equal(raceCtrl.getSnapshot()[pOffice.id].status, "online");
          assert.equal(raceStreamHub.created.length, 1);

          void raceCtrl.refreshProfile(pOffice.id);
          raceTimersScheduled = 0;
          raceStreamHub.created[0].opts.onUnauthorized();
          await new Promise((r) => setTimeout(r, 15));

          assert.equal(raceCtrl.getSnapshot()[pOffice.id].status, "unauthorized");
          assert.equal(raceCtrl.getSnapshot()[pOffice.id].error, "인증 만료");
          assert.equal(raceTimersScheduled, 0);
        } finally {
          raceCtrl.dispose();
        }

        // syncProfiles token removal (markUnauthorized) racing with an in-flight poll
        let tokenRaceTimersScheduled = 0;
        const tokenRaceCtrl = multiMod.createMultiInboxController({
          fetchImpl: (_url, init) =>
            new Promise((_, reject) => {
              init?.signal?.addEventListener("abort", () => reject(new DOMException("aborted", "AbortError")), {
                once: true,
              });
            }),
          setTimer: (fn, ms) => {
            tokenRaceTimersScheduled += 1;
            return setTimeout(fn, ms);
          },
          clearTimer: (id) => clearTimeout(id),
          pollIntervalMs: 60_000,
          offlineRetryMs: 60_000,
        });
        try {
          tokenRaceCtrl.syncProfiles([pDefault, pOffice], pDefault.id);
          tokenRaceTimersScheduled = 0;
          tokenRaceCtrl.syncProfiles([pDefault, { ...pOffice, token: "" }], pDefault.id);
          await new Promise((r) => setTimeout(r, 15));

          assert.equal(tokenRaceCtrl.getSnapshot()[pOffice.id].status, "unauthorized");
          assert.equal(tokenRaceCtrl.getSnapshot()[pOffice.id].error, "로그인 필요");
          assert.equal(tokenRaceTimersScheduled, 0);
        } finally {
          tokenRaceCtrl.dispose();
        }

        // scheduleRefresh coalesces synchronous back-to-back topic triggers into a single request without aborting
        let coalesceFetchCount = 0;
        let coalesceAbortedCount = 0;
        const coalesceCtrl = multiMod.createMultiInboxController({
          fetchImpl: (_url, init) => {
            coalesceFetchCount += 1;
            init?.signal?.addEventListener("abort", () => {
              coalesceAbortedCount += 1;
            });
            return Promise.resolve(new Response(JSON.stringify({ items: [], notifications: [] }), { status: 200 }));
          },
          debounceMs: 10,
          pollIntervalMs: 60_000,
        });
        try {
          coalesceCtrl.syncProfiles([pDefault], pDefault.id);
          await new Promise((r) => setTimeout(r, 20));
          coalesceFetchCount = 0;
          coalesceAbortedCount = 0;

          coalesceCtrl.scheduleRefresh(pDefault.id);
          coalesceCtrl.scheduleRefresh(pDefault.id);
          await new Promise((r) => setTimeout(r, 30));

          assert.equal(coalesceFetchCount, 1);
          assert.equal(coalesceAbortedCount, 0);
        } finally {
          coalesceCtrl.dispose();
        }
      } finally {
        apiMod.setRemoteUnauthorizedHandler(null);
        ctrl.dispose();
      }
    } finally {
      profilesMod.configureProfileStorageForTest(null);
    }
  } finally {
    for (const c of clients) c.clear();
    await vite.close();
  }
});
