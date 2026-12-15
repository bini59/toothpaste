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
    setItem: (k, v) => { map.set(k, String(v)); },
    removeItem: (k) => { map.delete(k); },
  };
}

test("compatibility status evaluation, capability Korean mapping, dismissal, SW update, and SSR UI", async () => {
  const root = new URL("../..", import.meta.url).pathname;
  const vite = await createServer({
    root,
    appType: "custom",
    server: { middlewareMode: true, ws: false, watch: null },
  });
  const clients = [];
  try {
    const capMod = await vite.ssrLoadModule("/src/app/capabilities.ts");
    const profilesMod = await vite.ssrLoadModule("/src/app/profiles.ts");
    const pwaMod = await vite.ssrLoadModule("/src/pwa.ts");
    const queryMod = await vite.ssrLoadModule("/src/app/query.ts");
    const { CompatibilityBanner } = await vite.ssrLoadModule("/src/components/CompatibilityBanner.tsx");
    const { CompatibilityModal } = await vite.ssrLoadModule("/src/components/CompatibilityModal.tsx");
    const { ProfileSwitcher } = await vite.ssrLoadModule("/src/components/ProfileSwitcher.tsx");
    const { ProfileModal } = await vite.ssrLoadModule("/src/components/ProfileModal.tsx");
    const { Login } = await vite.ssrLoadModule("/src/views/Lan.tsx");
    const { GlobalSettings } = await vite.ssrLoadModule("/src/views/settings/GlobalSettings.tsx");

    // 1. Version parsing & comparison (including git-describe strings and non-semver strings)
    assert.deepEqual(capMod.parseSemver("v0.5.22"), { major: 0, minor: 5, patch: 22 });
    assert.deepEqual(capMod.parseSemver("v0.5.22-382-g51bd454"), { major: 0, minor: 5, patch: 22 });
    assert.equal(capMod.parseSemver("51bd454"), null);
    assert.equal(capMod.compareVersions("v0.5.22", "v0.5.23"), -1);
    assert.equal(capMod.compareVersions("v0.6.0", "v0.5.22"), 1);
    assert.equal(capMod.compareVersions("v0.5.22-382-g51bd454", "v0.5.22"), 0);
    assert.equal(capMod.compareVersions("51bd454", "v0.5.22"), null);

    // 2. All 4 compatibility statuses
    const compatibleReport = capMod.evaluateServerCapabilities(
      {
        name: "Prod",
        version: "v0.5.22",
        api_version: 1,
        mode: "docker",
        capabilities: ["bearer_auth", "fetch_sse", "file_token", "web_push"],
      },
      { isRemote: true, appVersion: "v0.5.22" },
    );
    assert.equal(compatibleReport.status, "compatible");
    assert.equal(compatibleReport.hasWarning, false);
    assert.equal(compatibleReport.warningBanner, null);
    assert.equal(compatibleReport.supportsWebPush, true);
    assert.deepEqual(compatibleReport.restrictedFeatures, []);

    const backendOutdatedByCaps = capMod.evaluateServerCapabilities(
      {
        name: "Legacy",
        version: "v0.5.22",
        api_version: 1,
        mode: "host",
        capabilities: ["bearer_auth"],
      },
      { isRemote: true, appVersion: "v0.5.22" },
    );
    assert.equal(backendOutdatedByCaps.status, "backend_outdated");
    assert.equal(backendOutdatedByCaps.legacyServer, true);
    assert.equal(backendOutdatedByCaps.hasWarning, true);
    assert.equal(backendOutdatedByCaps.supportsBearerAuth, true);
    assert.equal(backendOutdatedByCaps.supportsFetchSse, false);
    assert.equal(backendOutdatedByCaps.supportsFileToken, false);
    assert.equal(backendOutdatedByCaps.supportsWebPush, false);
    assert.deepEqual(backendOutdatedByCaps.missingRequiredCapabilities, ["fetch_sse", "file_token"]);
    assert.deepEqual(backendOutdatedByCaps.missingOptionalCapabilities, ["web_push"]);

    const backendOutdatedByVersion = capMod.evaluateServerCapabilities(
      {
        name: "OldNode",
        version: "v0.5.20",
        api_version: 1,
        mode: "docker",
        capabilities: ["bearer_auth", "fetch_sse", "file_token"],
      },
      { isRemote: true, appVersion: "v0.5.22" },
    );
    assert.equal(backendOutdatedByVersion.status, "backend_outdated");
    assert.equal(backendOutdatedByVersion.shortBadgeLabel, "구버전");
    assert.match(backendOutdatedByVersion.warningBanner, /v0\.5\.20/);
    assert.match(backendOutdatedByVersion.warningBanner, /v0\.5\.22/);

    const frontendOutdatedByVersion = capMod.evaluateServerCapabilities(
      {
        name: "NewNode",
        version: "v0.6.0",
        api_version: 1,
        mode: "docker",
        capabilities: ["bearer_auth", "fetch_sse", "file_token", "web_push"],
      },
      { isRemote: true, appVersion: "v0.5.22" },
    );
    assert.equal(frontendOutdatedByVersion.status, "frontend_outdated");
    assert.equal(frontendOutdatedByVersion.legacyServer, false);
    assert.equal(frontendOutdatedByVersion.shortBadgeLabel, "앱 업데이트");
    assert.match(frontendOutdatedByVersion.warningBanner, /v0\.6\.0/);

    const frontendOutdatedByApi = capMod.evaluateServerCapabilities(
      {
        name: "FutureApi",
        version: "v0.5.22",
        api_version: 2,
        mode: "docker",
        capabilities: ["bearer_auth", "fetch_sse", "file_token"],
      },
      { isRemote: false, appVersion: "v0.5.22" },
    );
    assert.equal(frontendOutdatedByApi.status, "frontend_outdated");

    const metaUnavailable = capMod.evaluateServerCapabilities(null, {
      isRemote: true,
      metaLegacy: true,
      appVersion: "v0.5.22",
    });
    assert.equal(metaUnavailable.status, "meta_unavailable");
    assert.equal(metaUnavailable.legacyServer, true);
    assert.equal(metaUnavailable.supportsBearerAuth, false);
    assert.equal(metaUnavailable.supportsFetchSse, false);
    assert.equal(metaUnavailable.supportsFileToken, false);
    assert.equal(metaUnavailable.supportsWebPush, false);
    assert.equal(metaUnavailable.shortBadgeLabel, "/api/meta 없음");

    // metaLegacy=true must still resolve to meta_unavailable even if a stale cached meta is present
    const metaUnavailableWithStaleMeta = capMod.evaluateServerCapabilities(
      {
        name: "Stale",
        version: "v0.5.22",
        api_version: 1,
        mode: "docker",
        capabilities: ["bearer_auth", "fetch_sse", "file_token"],
      },
      {
        isRemote: true,
        metaLegacy: true,
        appVersion: "v0.5.22",
      },
    );
    assert.equal(metaUnavailableWithStaleMeta.status, "meta_unavailable");
    assert.equal(metaUnavailableWithStaleMeta.supportsBearerAuth, false);

    // Same-origin profile before /api/meta resolves should not falsely warn
    const localLoading = capMod.evaluateServerCapabilities(null, {
      isRemote: false,
      appVersion: "v0.5.22",
    });
    assert.equal(localLoading.status, "compatible");
    assert.equal(localLoading.hasWarning, false);

    // 3. Korean capability mapping (known + unknown future keys, deduplicated, required first)
    const mapped = capMod.mapMissingCapabilities(
      ["web_push", "file_token", "fetch_sse", "bearer_auth", "custom_future_cap", "web_push"],
      ["bearer_auth", "fetch_sse", "file_token"],
    );
    assert.deepEqual(
      mapped.map((f) => f.key),
      ["file_token", "fetch_sse", "bearer_auth", "web_push", "custom_future_cap"],
    );
    assert.equal(mapped[0].name, "원격 첨부 파일 토큰");
    assert.equal(mapped[0].required, true);
    assert.equal(mapped[1].name, "실시간 스트림 (fetch-SSE)");
    assert.equal(mapped[2].name, "원격 Bearer 인증");
    assert.equal(mapped[3].name, "백그라운드 웹 푸시 알림");
    assert.equal(mapped[3].required, false);
    assert.match(mapped[4].name, /신규 기능 \(custom_future_cap\)/);

    // 4. Banner dismissal persistence scoped by profile + version
    const storage = makeMemoryStorage();
    capMod.clearDismissedCompatibilityBanners(storage);
    const keyV1 = capMod.buildCompatibilityDismissKey("srv-1", backendOutdatedByVersion);
    assert.ok(keyV1);
    assert.equal(capMod.isBannerDismissed(keyV1, storage), false);
    capMod.dismissCompatibilityBanner(keyV1, storage);
    assert.equal(capMod.isBannerDismissed(keyV1, storage), true);

    const otherProfileKey = capMod.buildCompatibilityDismissKey("srv-2", backendOutdatedByVersion);
    assert.equal(capMod.isBannerDismissed(otherProfileKey, storage), false);

    const upgradedReport = capMod.evaluateServerCapabilities(
      {
        name: "OldNode",
        version: "v0.5.21",
        api_version: 1,
        mode: "docker",
        capabilities: ["bearer_auth", "fetch_sse", "file_token"],
      },
      { isRemote: true, appVersion: "v0.5.22" },
    );
    const upgradedKey = capMod.buildCompatibilityDismissKey("srv-1", upgradedReport);
    assert.notEqual(upgradedKey, keyV1);
    assert.equal(capMod.isBannerDismissed(upgradedKey, storage), false);

    // 5. Service Worker update & reload helper
    const posted = [];
    let updatedCalls = 0;
    let reloaded = 0;
    const listeners = new Map();
    const fakeSw = {
      addEventListener: (type, fn) => {
        if (!listeners.has(type)) listeners.set(type, new Set());
        listeners.get(type).add(fn);
      },
      removeEventListener: (type, fn) => {
        listeners.get(type)?.delete(fn);
      },
      getRegistrations: async () => [
        {
          waiting: {
            postMessage: (msg) => {
              posted.push(msg);
              for (const fn of listeners.get("controllerchange") ?? []) fn();
            },
          },
          update: async () => {
            updatedCalls += 1;
          },
        },
      ],
    };
    await pwaMod.applyAppUpdate({
      serviceWorker: fakeSw,
      reload: () => {
        reloaded += 1;
      },
      waitMs: 50,
    });
    assert.equal(updatedCalls, 1);
    assert.deepEqual(posted, [{ type: "SKIP_WAITING" }]);
    assert.equal(reloaded, 1);

    // No SW support still reloads cleanly
    await pwaMod.applyAppUpdate({
      serviceWorker: null,
      reload: () => {
        reloaded += 1;
      },
    });
    assert.equal(reloaded, 2);

    // 6. SSR rendering of CompatibilityBanner, CompatibilityModal, ProfileSwitcher, GlobalSettings, ProfileModal, Login
    const legacyBannerHtml = renderToStaticMarkup(
      createElement(CompatibilityBanner, {
        report: metaUnavailable,
        serverName: "구버전 호스트",
        dismissed: false,
        onOpenDetails: () => {},
        onOpenServerUpdate: () => {},
        onApplyAppUpdate: () => {},
        onDismiss: () => {},
      }),
    );
    assert.match(legacyBannerHtml, /구버전 서버 \(\/api\/meta 없음\)/);
    assert.match(legacyBannerHtml, /제한되는 기능 보기/);
    assert.match(legacyBannerHtml, /설정 → 업데이트로 이동/);

    const updateAppBannerHtml = renderToStaticMarkup(
      createElement(CompatibilityBanner, {
        report: frontendOutdatedByVersion,
        serverName: "최신 서버",
        dismissed: false,
        onOpenDetails: () => {},
        onOpenServerUpdate: () => {},
        onApplyAppUpdate: () => {},
        onDismiss: () => {},
      }),
    );
    assert.match(updateAppBannerHtml, /앱 새 버전 적용\(새로고침\)/);
    assert.match(updateAppBannerHtml, /v0\.5\.22 → 서버 v0\.6\.0/);

    const hiddenBannerHtml = renderToStaticMarkup(
      createElement(CompatibilityBanner, {
        report: metaUnavailable,
        serverName: "구버전 호스트",
        dismissed: true,
        onOpenDetails: () => {},
        onOpenServerUpdate: () => {},
        onApplyAppUpdate: () => {},
        onDismiss: () => {},
      }),
    );
    assert.equal(hiddenBannerHtml, "");

    const legacyProfile = {
      id: "srv-legacy",
      name: "구버전 서버",
      url: "https://legacy.example.com",
      color: "warning",
      token: "",
      metaLegacy: true,
    };
    const modalHtml = renderToStaticMarkup(
      createElement(CompatibilityModal, {
        open: true,
        profile: legacyProfile,
        report: metaUnavailable,
        onClose: () => {},
        onOpenServerUpdate: () => {},
        onApplyAppUpdate: () => {},
      }),
    );
    assert.match(modalHtml, /서버 호환성 및 제한되는 기능/);
    assert.match(modalHtml, /원격 Bearer 인증/);
    assert.match(modalHtml, /실시간 스트림 \(fetch-SSE\)/);
    assert.match(modalHtml, /원격 첨부 파일 토큰/);
    assert.match(modalHtml, /백그라운드 웹 푸시 알림/);
    assert.match(modalHtml, /설정 → 업데이트로 이동/);

    const switcherHtml = renderToStaticMarkup(
      createElement(ProfileSwitcher, {
        profiles: [
          {
            id: "default",
            name: "현재 서버",
            url: "",
            color: "primary",
            token: "",
            isDefault: true,
            meta: {
              name: "Local",
              version: "v0.5.22",
              api_version: 1,
              mode: "host",
              capabilities: ["bearer_auth", "fetch_sse", "file_token"],
            },
          },
          legacyProfile,
        ],
        activeProfile: legacyProfile,
        activeMetaLegacy: true,
        appVersion: "v0.5.22",
        onSelect: () => {},
        onAdd: () => {},
        onEdit: () => {},
      }),
    );
    assert.doesNotMatch(switcherHtml, /<nav\b/);
    assert.match(switcherHtml, /data-profile-compat-trigger="meta_unavailable"/);
    assert.match(switcherHtml, /\/api\/meta 없음/);

    const newerProfile = {
      id: "srv-newer",
      name: "최신 서버",
      url: "https://newer.example.com",
      color: "info",
      token: "tok",
      meta: {
        name: "Newer",
        version: "v0.6.0",
        api_version: 1,
        mode: "docker",
        capabilities: ["bearer_auth", "fetch_sse", "file_token", "web_push"],
      },
    };
    const newerSwitcherHtml = renderToStaticMarkup(
      createElement(ProfileSwitcher, {
        profiles: [newerProfile],
        activeProfile: newerProfile,
        appVersion: "v0.5.22",
        onSelect: () => {},
        onAdd: () => {},
        onEdit: () => {},
      }),
    );
    assert.match(newerSwitcherHtml, /data-profile-compat-trigger="frontend_outdated"/);
    assert.match(newerSwitcherHtml, /앱 업데이트/);

    const compatibleProfile = {
      id: "srv-ok",
      name: "정상 서버",
      url: "https://ok.example.com",
      color: "success",
      token: "tok",
      meta: {
        name: "Ok",
        version: "v0.5.22",
        api_version: 1,
        mode: "docker",
        capabilities: ["bearer_auth", "fetch_sse", "file_token", "web_push"],
      },
    };
    const okSwitcherHtml = renderToStaticMarkup(
      createElement(ProfileSwitcher, {
        profiles: [compatibleProfile],
        activeProfile: compatibleProfile,
        appVersion: "v0.5.22",
        onSelect: () => {},
        onAdd: () => {},
        onEdit: () => {},
      }),
    );
    assert.doesNotMatch(okSwitcherHtml, /data-profile-compat-trigger/);

    // GlobalSettings notification section disables web_push when server lacks capability
    profilesMod.configureProfileStorageForTest(storage);
    try {
      const savedLegacy = profilesMod.upsertRemoteProfile({
        name: "구버전 서버",
        url: "https://legacy.example.com",
        color: "warning",
        metaLegacy: true,
      });
      profilesMod.setActiveProfile(savedLegacy.id);

      const qc = queryMod.createQueryClient();
      clients.push(qc);
      qc.setQueryData(queryMod.queryKeys.config(), {
        config: {
          global: {
            max_active_runs: 2,
            agent: "codex",
            agents: {},
            agent_instructions: "",
            worktree_root: "/tmp/wt",
            clone_root: "/tmp/clones",
            branch_prefix: "tp/",
            agent_max_min: 60,
            agent_max_tool_calls: 300,
            agent_max_tokens: 40000000,
            agent_asana_write: true,
            asana_tag: "tp",
            owner_name: "demo",
            theme: "auto",
            review: { max_rework_rounds: 3, max_parallel: 2 },
            check: { timeout_min: 10, max_parallel: 2 },
            release: {
              weekdays: [1, 3, 5],
              at: "14:00",
              window_min: 60,
              timezone: "Asia/Seoul",
              staging_branch: "staging",
              main_branch: "main",
            },
            deploy: { deploy_timeout_min: 20 },
            update: { auto: false, check_min: 360 },
            garden: { enabled: false },
            notifications: { push_min_priority: "action" },
            github_issues: {},
            hidden_projects: {},
          },
          repo: {},
          project: {},
        },
        read_only: [],
        modes: ["direct"],
        merges: ["merge"],
        versions: ["patch"],
        agents: ["codex"],
        agent_efforts: { codex: ["low", "medium", "high"] },
        notification_priorities: ["urgent", "action", "info"],
        check_runs: {},
        projects: {},
        imported_at: null,
        backups: { dir: "/tmp/backups", count: 0 },
      });

      const settingsHtml = renderToStaticMarkup(
        createElement(
          QueryClientProvider,
          { client: qc },
          createElement(GlobalSettings, { sub: "notifications", onChanged: () => {} }),
        ),
      );
      assert.match(settingsHtml, /<button[^>]*disabled=""[^>]*data-capability-control="web_push"/);
      assert.match(settingsHtml, /백그라운드 푸시 구독/);
      assert.match(settingsHtml, /web_push/);

      const loginHtml = renderToStaticMarkup(
        createElement(Login, {
          profile: savedLegacy,
          metaLegacy: true,
          onDone: () => {},
        }),
      );
      assert.match(loginHtml, /<button[^>]*disabled=""[^>]*data-capability-control="bearer_auth"/);
      assert.match(loginHtml, /원격 Bearer 인증/);

      const profileModalHtml = renderToStaticMarkup(
        createElement(ProfileModal, {
          open: true,
          editing: savedLegacy,
          onClose: () => {},
        }),
      );
      assert.match(profileModalHtml, /<button[^>]*disabled=""[^>]*data-capability-control="bearer_auth"/);
    } finally {
      profilesMod.configureProfileStorageForTest(null);
    }
  } finally {
    for (const c of clients) c.clear();
    await vite.close();
  }
});
