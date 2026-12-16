import assert from "node:assert/strict";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { test } from "node:test";
import { createServer } from "vite";

function makeMemoryStorage() {
  const map = new Map();
  return {
    map,
    getItem: (k) => (map.has(k) ? map.get(k) : null),
    setItem: (k, v) => { map.set(k, String(v)); },
    removeItem: (k) => { map.delete(k); },
  };
}

test("profiles store, API client routing, Query cache isolation, capabilities, and SW cache boundary", async () => {
  const root = new URL("../..", import.meta.url).pathname;
  const vite = await createServer({
    root,
    appType: "custom",
    server: { middlewareMode: true, ws: false, watch: null },
  });
  try {
    const profilesMod = await vite.ssrLoadModule("/src/app/profiles.ts");
    const capMod = await vite.ssrLoadModule("/src/app/capabilities.ts");
    const queryMod = await vite.ssrLoadModule("/src/app/query.ts");
    const apiMod = await vite.ssrLoadModule("/src/api.ts");
    const remoteFilesMod = await vite.ssrLoadModule("/src/app/remoteFiles.ts");
    const pwaMod = await vite.ssrLoadModule("/src/pwa.ts");
    const artifactMod = await vite.ssrLoadModule("/src/views/chat/htmlArtifact.ts");
    const lanMod = await vite.ssrLoadModule("/src/views/Lan.tsx");
    const multiInboxMod = await vite.ssrLoadModule("/src/app/multiInbox.ts");
    const { ProfileSwitcher, SidebarCompactFooter, formatProfileDotTooltip } = await vite.ssrLoadModule(
      "/src/components/ProfileSwitcher.tsx",
    );
    const { ProfileModal } = await vite.ssrLoadModule("/src/components/ProfileModal.tsx");

    // 1. URL validation & normalization
    assert.equal(profilesMod.normalizeProfileUrl("https://tp.example.com/"), "https://tp.example.com");
    assert.equal(profilesMod.normalizeProfileUrl("http://127.0.0.1:43032/sub/?x=1#y"), "http://127.0.0.1:43032/sub");
    assert.throws(() => profilesMod.normalizeProfileUrl(""));
    assert.throws(() => profilesMod.normalizeProfileUrl("ftp://tp.example.com"));
    assert.throws(() => profilesMod.normalizeProfileUrl("https://user:pass@tp.example.com"));
    assert.equal(profilesMod.isSameProfileUrl("https://tp.example.com/", "https://tp.example.com"), true);
    assert.equal(profilesMod.isSameProfileUrl("https://tp.example.com", "https://tp.example.com"), true);
    assert.equal(profilesMod.isSameProfileUrl("https://other.example.com", "https://tp.example.com"), false);
    assert.equal(profilesMod.isSameProfileUrl("https://tp.example.com/sub", "https://tp.example.com"), false);
    assert.equal(profilesMod.isSameProfileUrl("not-a-url", "https://tp.example.com"), false);
    assert.equal(profilesMod.isSameProfileUrl("https://tp.example.com", ""), false);

    // 2. Profile persistence, switching, auth/meta updates, and deletion fallback
    const storage = makeMemoryStorage();
    profilesMod.configureProfileStorageForTest(storage);
    try {
      assert.equal(profilesMod.getProfiles().length, 1);
      assert.equal(profilesMod.getActiveProfile().id, profilesMod.DEFAULT_PROFILE_ID);
      assert.equal(profilesMod.deleteRemoteProfile(profilesMod.DEFAULT_PROFILE_ID), false);

      const remote = profilesMod.upsertRemoteProfile({
        name: "회사 서버",
        url: "https://office.example.com/",
        color: "info",
        token: "remote-session-token-1",
        login: "alice",
      });
      assert.equal(remote.url, "https://office.example.com");
      assert.equal(profilesMod.getProfiles().length, 2);

      profilesMod.updateProfileMeta(remote.id, {
        name: "Office",
        version: "v0.9.0",
        api_version: 1,
        mode: "docker",
        capabilities: ["bearer_auth", "fetch_sse", "file_token"],
      });
      profilesMod.setActiveProfile(remote.id);
      assert.equal(profilesMod.getActiveProfile().id, remote.id);
      assert.equal(profilesMod.getActiveProfile().metaLegacy, undefined);
      assert.equal(profilesMod.getActiveClientConfig().baseUrl, "https://office.example.com");
      assert.equal(profilesMod.getActiveClientConfig().token, "remote-session-token-1");

      // Legacy /api/meta 404 state persists and clears when meta arrives or URL changes
      profilesMod.updateProfileMeta(remote.id, undefined, { legacy: true });
      assert.equal(profilesMod.getActiveProfile().meta, undefined);
      assert.equal(profilesMod.getActiveProfile().metaLegacy, true);
      const reloadedStorage = storage.getItem(profilesMod.PROFILES_STORAGE_KEY);
      assert.ok(reloadedStorage && reloadedStorage.includes('"metaLegacy":true'));

      profilesMod.updateProfileMeta(remote.id, {
        name: "Office",
        version: "v0.9.0",
        api_version: 1,
        mode: "docker",
        capabilities: ["bearer_auth", "fetch_sse", "file_token"],
      });
      assert.equal(profilesMod.getActiveProfile().metaLegacy, undefined);
      assert.equal(profilesMod.getActiveProfile().meta?.name, "Office");

      // Reload from storage verifies localStorage persistence
      const savedProfiles = storage.getItem(profilesMod.PROFILES_STORAGE_KEY);
      const savedActive = storage.getItem(profilesMod.ACTIVE_PROFILE_STORAGE_KEY);
      assert.ok(savedProfiles && savedProfiles.includes("https://office.example.com"));
      assert.equal(savedActive, remote.id);

      // Auth update, URL-change token reset, & deletion fall back to default
      profilesMod.updateProfileAuth(remote.id, { token: "remote-session-token-2", login: "bob" });
      assert.equal(profilesMod.getActiveProfile().token, "remote-session-token-2");
      assert.equal(profilesMod.getActiveProfile().login, "bob");

      const movedRemote = profilesMod.upsertRemoteProfile({
        id: remote.id,
        name: "새 서버",
        url: "https://other.example.com/",
        color: "success",
      });
      assert.equal(movedRemote.token, "");
      assert.equal(movedRemote.login, undefined);
      assert.equal(movedRemote.meta, undefined);

      const withTokenAgain = profilesMod.upsertRemoteProfile({
        id: remote.id,
        name: "새 서버",
        url: "https://other.example.com",
        color: "success",
        token: "remote-session-token-new",
        login: "carol",
      });
      assert.equal(withTokenAgain.token, "remote-session-token-new");
      assert.equal(withTokenAgain.login, "carol");

      const clearedToken = profilesMod.upsertRemoteProfile({
        id: remote.id,
        name: "새 서버",
        url: "https://other.example.com",
        color: "success",
        token: "",
        login: "",
      });
      assert.equal(clearedToken.token, "");
      assert.equal(clearedToken.login, undefined);

      assert.equal(profilesMod.deleteRemoteProfile(remote.id), true);
      assert.equal(profilesMod.getActiveProfile().id, profilesMod.DEFAULT_PROFILE_ID);

      // 3. API client targeting: default same-origin vs remote Bearer
      const calls = [];
      const mockFetch = async (url, init) => {
        calls.push({ url, init });
        return new Response(JSON.stringify({ ok: true }), { status: 200 });
      };
      const defaultApi = apiMod.createApiClient({ baseUrl: "", token: "" }, mockFetch);
      await defaultApi.getJson("/api/state");
      assert.equal(calls[0].url, "/api/state");
      assert.equal(calls[0].init.credentials, "same-origin");
      assert.equal(new Headers(calls[0].init.headers).get("Authorization"), null);

      const remoteApi = apiMod.createApiClient(
        { baseUrl: "https://remote.example.com", token: "remote-session-token-3" },
        mockFetch,
      );
      await remoteApi.postJson("/api/view", { tab: "board" });
      assert.equal(calls[1].url, "https://remote.example.com/api/view");
      assert.equal(calls[1].init.credentials, "omit");
      assert.equal(new Headers(calls[1].init.headers).get("Authorization"), "Bearer remote-session-token-3");

      // fetchServerMeta handles 200 ok and 404 legacy
      const metaOk = await apiMod.fetchServerMeta(
        "https://remote.example.com/",
        undefined,
        async (url) => {
          assert.equal(url, "https://remote.example.com/api/meta");
          return new Response(JSON.stringify({
            name: "Remote",
            version: "v1.0.0",
            api_version: 1,
            mode: "docker",
            capabilities: ["bearer_auth", "fetch_sse", "file_token"],
          }), { status: 200 });
        },
      );
      assert.equal(metaOk.status, "ok");
      assert.equal(metaOk.meta.name, "Remote");

      const metaLegacy = await apiMod.fetchServerMeta(
        "https://legacy.example.com",
        undefined,
        async () => new Response(JSON.stringify({ error: "not found" }), { status: 404 }),
      );
      assert.equal(metaLegacy.status, "legacy");

      // 4. HtmlArtifact remote client uses remote URL + Bearer + credentials: omit
      await artifactMod.fetchArtifactSource("/api/chat/file?id=c1&name=index.html", {
        client: { baseUrl: "https://remote.example.com", token: "remote-session-token-4" },
        fetchImpl: async (url, init) => {
          assert.equal(url, "https://remote.example.com/api/chat/file?id=c1&name=index.html");
          assert.equal(init.credentials, "omit");
          assert.equal(new Headers(init.headers).get("Authorization"), "Bearer remote-session-token-4");
          return new Response("<p>ok</p>", { status: 200 });
        },
      });

      // 5. React Query cache isolation across profiles
      const registry = queryMod.createProfileQueryRegistry();
      const qcDefault = registry.get("default");
      const qcRemote = registry.get("srv-1");
      qcDefault.setQueryData(queryMod.queryKeys.state(), { server: "local" });
      qcRemote.setQueryData(queryMod.queryKeys.state(), { server: "remote" });
      assert.deepEqual(qcDefault.getQueryData(queryMod.queryKeys.state()), { server: "local" });
      assert.deepEqual(qcRemote.getQueryData(queryMod.queryKeys.state()), { server: "remote" });
      registry.reset("srv-1");
      assert.equal(qcRemote.getQueryData(queryMod.queryKeys.state()), undefined);
      assert.deepEqual(qcDefault.getQueryData(queryMod.queryKeys.state()), { server: "local" });
      registry.remove("srv-1");
      registry.clearAll();

      // 6. Server capability checks
      assert.equal(capMod.evaluateServerCapabilities(null, { isRemote: false }).warningBanner, null);
      const legacyCap = capMod.evaluateServerCapabilities(null, { isRemote: true, metaLegacy: true });
      assert.equal(legacyCap.legacyServer, true);
      assert.equal(legacyCap.supportsFetchSse, false);
      assert.ok(legacyCap.warningBanner);

      const partialCap = capMod.evaluateServerCapabilities({
        name: "Old",
        version: "v0.8.0",
        api_version: 1,
        mode: "host",
        capabilities: ["bearer_auth"],
      }, { isRemote: true });
      assert.equal(partialCap.supportsBearerAuth, true);
      assert.equal(partialCap.supportsFetchSse, false);
      assert.equal(partialCap.supportsFileToken, false);
      assert.match(partialCap.warningBanner, /실시간 스트림/);

      // 7. Service Worker cache rules
      const origin = "http://127.0.0.1:43032";
      assert.equal(pwaMod.shouldSwCacheRequest("GET", `${origin}/`, origin), true);
      assert.equal(pwaMod.shouldSwCacheRequest("GET", `${origin}/index.html`, origin), true);
      assert.equal(pwaMod.shouldSwCacheRequest("GET", `${origin}/assets/index-abc.js`, origin), true);
      assert.equal(pwaMod.shouldSwCacheRequest("GET", `${origin}/manifest.webmanifest`, origin), true);
      assert.equal(pwaMod.shouldSwCacheRequest("GET", `${origin}/api/state`, origin), false);
      assert.equal(pwaMod.shouldSwCacheRequest("GET", `${origin}/api/stream`, origin), false);
      assert.equal(pwaMod.shouldSwCacheRequest("GET", `${origin}/sw.js`, origin), false);
      assert.equal(pwaMod.shouldSwCacheRequest("POST", `${origin}/index.html`, origin), false);
      assert.equal(pwaMod.shouldSwCacheRequest("GET", "https://remote.example.com/api/state", origin), false);

      // 8. SSR smoke check for ProfileSwitcher (must NOT contain <nav>), connection dot, SidebarCompactFooter, and ProfileModal
      const allProfiles = profilesMod.getProfiles();
      const switcherHtml = renderToStaticMarkup(
        createElement(ProfileSwitcher, {
          profiles: allProfiles,
          activeProfile: allProfiles[0],
          connectionStatus: { state: "connected", tooltip: "실시간 SSE 연결됨" },
          onSelect: () => {},
          onAdd: () => {},
          onEdit: () => {},
        }),
      );
      assert.doesNotMatch(switcherHtml, /<nav\b/);
      assert.match(switcherHtml, /data-profile-switcher/);
      assert.match(switcherHtml, /data-connection-status="connected"/);
      assert.match(switcherHtml, /bg-success-500/);
      assert.match(switcherHtml, /title="실시간 SSE 연결됨"/);
      assert.doesNotMatch(switcherHtml, />실시간 SSE 연결됨</);

      const reconnectingHtml = renderToStaticMarkup(
        createElement(ProfileSwitcher, {
          profiles: allProfiles,
          activeProfile: allProfiles[0],
          connectionStatus: { state: "reconnecting", tooltip: "재연결 중 · 폴링 대체" },
          onSelect: () => {},
          onAdd: () => {},
          onEdit: () => {},
        }),
      );
      assert.match(reconnectingHtml, /data-connection-status="reconnecting"/);
      assert.match(reconnectingHtml, /bg-warning-500/);

      const disconnectedHtml = renderToStaticMarkup(
        createElement(ProfileSwitcher, {
          profiles: allProfiles,
          activeProfile: allProfiles[0],
          connectionStatus: { state: "disconnected", tooltip: "연결 끊김 · 오프라인" },
          onSelect: () => {},
          onAdd: () => {},
          onEdit: () => {},
        }),
      );
      assert.match(disconnectedHtml, /data-connection-status="disconnected"/);
      assert.match(disconnectedHtml, /bg-danger-500/);

      const footerHtml = renderToStaticMarkup(
        createElement(SidebarCompactFooter, {
          profiles: allProfiles,
          activeProfile: allProfiles[0],
          profileInboxes: {
            [allProfiles[0].id]: {
              profileId: allProfiles[0].id,
              status: "online",
              data: null,
              badge: { urgent: 0, action: 0, info: 0, actionable: 0, chatUnread: 0, chatThreads: 0, totalBadgeCount: 0 },
              error: "",
              updatedAt: 0,
              streamConnected: true,
            },
            ...(allProfiles[1]
              ? {
                  [allProfiles[1].id]: {
                    profileId: allProfiles[1].id,
                    status: "online",
                    data: null,
                    badge: { urgent: 2, action: 1, info: 0, actionable: 3, chatUnread: 0, chatThreads: 0, totalBadgeCount: 3 },
                    error: "",
                    updatedAt: 0,
                    streamConnected: true,
                  },
                }
              : {}),
          },
          settingsActive: true,
          onSelect: () => {},
          onAdd: () => {},
        }),
      );
      assert.match(footerHtml, /data-sidebar-compact-footer/);
      assert.match(footerHtml, /data-footer-settings/);
      assert.match(footerHtml, /aria-label="설정"/);
      assert.match(footerHtml, /aria-current="page"/);
      assert.match(footerHtml, /data-footer-add-profile/);
      assert.match(footerHtml, new RegExp(`data-profile-dot="${allProfiles[0].id}"`));
      assert.match(footerHtml, /aria-pressed="true"/);
      if (allProfiles[1]) {
        assert.match(footerHtml, /data-profile-dot-alert="urgent"/);
        assert.match(
          formatProfileDotTooltip(allProfiles[1], allProfiles[0].id, {
            profileId: allProfiles[1].id,
            status: "offline",
            data: null,
            badge: { urgent: 0, action: 0, info: 0, actionable: 0, chatUnread: 0, chatThreads: 0, totalBadgeCount: 0 },
            error: "",
            updatedAt: 0,
            streamConnected: false,
          }),
          /오프라인/,
        );
      }

      const modalHtml = renderToStaticMarkup(
        createElement(ProfileModal, {
          open: true,
          editing: null,
          onClose: () => {},
        }),
      );
      assert.match(modalHtml, /새 서버 프로필 추가/);

      // 9. openRemoteFile popup handling: omit noopener/noreferrer on window.open, clear opener, navigate or close on error
      const prevWindow = globalThis.window;
      const prevFetch = globalThis.fetch;
      try {
        const openCalls = [];
        let closeCalls = 0;
        const popup = {
          opener: { marker: true },
          closed: false,
          location: { href: "about:blank" },
          close: () => {
            closeCalls += 1;
            popup.closed = true;
          },
        };
        globalThis.window = {
          open: (url, target, features) => {
            openCalls.push({ url, target, features });
            return popup;
          },
        };
        globalThis.fetch = async (url) => {
          assert.equal(url, "https://remote.example.com/api/chat/file-token");
          return new Response(JSON.stringify({ url: "/api/chat/file?ft=tok1" }), { status: 200 });
        };

        await remoteFilesMod.openRemoteFile(
          "/api/chat/file?id=c1&name=report.pdf",
          true,
          { baseUrl: "https://remote.example.com", token: "tok" },
        );
        assert.equal(openCalls.length, 1);
        assert.equal(openCalls[0].url, "about:blank");
        assert.equal(openCalls[0].target, "_blank");
        assert.equal(openCalls[0].features, undefined);
        assert.equal(popup.opener, null);
        assert.equal(popup.location.href, "https://remote.example.com/api/chat/file?ft=tok1");
        assert.equal(closeCalls, 0);

        // Failure closes the synchronously opened blank popup
        popup.opener = { marker: true };
        popup.closed = false;
        popup.location.href = "about:blank";
        globalThis.fetch = async () => new Response("fail", { status: 500 });
        await assert.rejects(
          remoteFilesMod.openRemoteFile(
            "/api/chat/file?id=c1&name=report.pdf",
            true,
            { baseUrl: "https://remote.example.com", token: "tok" },
          ),
        );
        assert.equal(openCalls.length, 2);
        assert.equal(popup.opener, null);
        assert.equal(closeCalls, 1);
      } finally {
        remoteFilesMod.clearRemoteObjectUrls();
        if (prevWindow === undefined) delete globalThis.window;
        else globalThis.window = prevWindow;
        if (prevFetch === undefined) delete globalThis.fetch;
        else globalThis.fetch = prevFetch;
      }

      // 10. classifyLanMeResponse & probeProfileSession expired remote Bearer cleanup
      assert.deepEqual(
        await apiMod.classifyLanMeResponse(
          new Response(JSON.stringify({ local: false, login: null, actor: null }), { status: 200 }),
        ),
        { kind: "unauthenticated" },
      );
      assert.deepEqual(
        await apiMod.classifyLanMeResponse(
          new Response(JSON.stringify({ error: "로그인이 필요해요" }), { status: 401 }),
        ),
        { kind: "unauthenticated" },
      );
      assert.deepEqual(
        await apiMod.classifyLanMeResponse(
          new Response(JSON.stringify({ local: false, login: "alice", actor: "alice" }), { status: 200 }),
        ),
        { kind: "authenticated", me: { local: false, login: "alice", actor: "alice" } },
      );
      assert.deepEqual(
        await apiMod.classifyLanMeResponse(
          new Response(JSON.stringify({ local: true, login: null, actor: "Owner" }), { status: 200 }),
        ),
        { kind: "authenticated", me: { local: true, login: null, actor: "Owner" } },
      );
      assert.deepEqual(
        await apiMod.classifyLanMeResponse(new Response("<html>captive</html>", { status: 200 })),
        { kind: "unknown", status: 200 },
      );
      assert.deepEqual(
        await apiMod.classifyLanMeResponse(new Response(JSON.stringify({ error: "proxy" }), { status: 200 })),
        { kind: "unknown", status: 200 },
      );
      assert.deepEqual(
        await apiMod.classifyLanMeResponse(new Response(JSON.stringify({ error: "forbidden" }), { status: 403 })),
        { kind: "unknown", status: 403 },
      );

      const metaJson = {
        name: "Remote",
        version: "v1.0.0",
        api_version: 1,
        mode: "docker",
        capabilities: ["bearer_auth", "fetch_sse", "file_token"],
      };
      const sessionTarget = profilesMod.upsertRemoteProfile({
        name: "Remote",
        url: "https://session.example.com",
        color: "info",
        token: "expired-tok",
        login: "alice",
      });
      try {
        // 200 {local: false, login: null} clears expired token, login, query cache, and multiInbox subscribability
        const qc = queryMod.profileQueryRegistry.get(sessionTarget.id);
        qc.setQueryData(queryMod.queryKeys.state(), { stale: true });
        assert.equal(multiInboxMod.isProfileSubscribable(sessionTarget), true);

        const expiredState = await lanMod.probeProfileSession(sessionTarget, {
          fetchImpl: async (url) => {
            if (url === "https://session.example.com/api/meta") {
              return new Response(JSON.stringify(metaJson), { status: 200 });
            }
            if (url === "https://session.example.com/api/lan/me") {
              return new Response(JSON.stringify({ local: false, login: null, actor: null }), { status: 200 });
            }
            throw new Error(`Unexpected URL: ${url}`);
          },
        });
        assert.equal(expiredState?.status, "login");
        assert.equal(expiredState?.me, null);
        const after200Clear = profilesMod.getProfiles().find((p) => p.id === sessionTarget.id);
        assert.equal(after200Clear?.token, "");
        assert.equal(after200Clear?.login, undefined);
        assert.equal(qc.getQueryData(queryMod.queryKeys.state()), undefined);
        assert.equal(multiInboxMod.isProfileSubscribable(after200Clear), false);
        const rawStored = storage.getItem(profilesMod.PROFILES_STORAGE_KEY) ?? "";
        assert.equal(rawStored.includes("expired-tok"), false);

        // 401 also clears token and login
        profilesMod.updateProfileAuth(sessionTarget.id, { token: "stale-401-tok", login: "bob" });
        const target401 = profilesMod.getProfiles().find((p) => p.id === sessionTarget.id);
        const state401 = await lanMod.probeProfileSession(target401, {
          fetchImpl: async (url) => {
            if (url === "https://session.example.com/api/meta") {
              return new Response(JSON.stringify(metaJson), { status: 200 });
            }
            return new Response(JSON.stringify({ error: "로그인이 필요해요" }), { status: 401 });
          },
        });
        assert.equal(state401?.status, "login");
        const after401 = profilesMod.getProfiles().find((p) => p.id === sessionTarget.id);
        assert.equal(after401?.token, "");
        assert.equal(after401?.login, undefined);

        // Captive portal HTML / 503 / network error must NOT wipe valid stored token & login
        profilesMod.updateProfileAuth(sessionTarget.id, { token: "good-tok", login: "alice" });
        const targetKeep = profilesMod.getProfiles().find((p) => p.id === sessionTarget.id);
        const captiveState = await lanMod.probeProfileSession(targetKeep, {
          fetchImpl: async (url) => {
            if (url === "https://session.example.com/api/meta") {
              return new Response(JSON.stringify(metaJson), { status: 200 });
            }
            return new Response("<html>captive</html>", { status: 200 });
          },
        });
        assert.equal(captiveState?.status, "login");
        assert.equal(profilesMod.getProfiles().find((p) => p.id === sessionTarget.id)?.token, "good-tok");
        assert.equal(profilesMod.getProfiles().find((p) => p.id === sessionTarget.id)?.login, "alice");

        const down503State = await lanMod.probeProfileSession(targetKeep, {
          fetchImpl: async (url) => {
            if (url === "https://session.example.com/api/meta") {
              return new Response(JSON.stringify(metaJson), { status: 200 });
            }
            return new Response("unavailable", { status: 503 });
          },
        });
        assert.equal(down503State?.status, "offline");
        assert.equal(profilesMod.getProfiles().find((p) => p.id === sessionTarget.id)?.token, "good-tok");

        const networkErrState = await lanMod.probeProfileSession(targetKeep, {
          fetchImpl: async () => {
            throw new TypeError("Failed to fetch");
          },
        });
        assert.equal(networkErrState?.status, "offline");
        assert.equal(profilesMod.getProfiles().find((p) => p.id === sessionTarget.id)?.token, "good-tok");

        // Valid remote session returns ready, keeps token, and syncs login
        const readyState = await lanMod.probeProfileSession(targetKeep, {
          fetchImpl: async (url) => {
            if (url === "https://session.example.com/api/meta") {
              return new Response(JSON.stringify(metaJson), { status: 200 });
            }
            return new Response(JSON.stringify({ local: false, login: "carol", actor: "carol" }), { status: 200 });
          },
        });
        assert.equal(readyState?.status, "ready");
        assert.equal(readyState?.me?.login, "carol");
        const afterReady = profilesMod.getProfiles().find((p) => p.id === sessionTarget.id);
        assert.equal(afterReady?.token, "good-tok");
        assert.equal(afterReady?.login, "carol");

        // Local host session returns ready without clearing anything
        const localState = await lanMod.probeProfileSession(profilesMod.getProfiles()[0], {
          fetchImpl: async (url) => {
            if (url === "/api/meta") {
              return new Response(JSON.stringify({ ...metaJson, mode: "host" }), { status: 200 });
            }
            return new Response(JSON.stringify({ local: true, login: null, actor: "Owner" }), { status: 200 });
          },
        });
        assert.equal(localState?.status, "ready");
        assert.equal(localState?.me?.local, true);
      } finally {
        queryMod.profileQueryRegistry.clearAll();
        profilesMod.deleteRemoteProfile(sessionTarget.id);
      }
    } finally {
      profilesMod.configureProfileStorageForTest(null);
    }
  } finally {
    await vite.close();
  }
});
