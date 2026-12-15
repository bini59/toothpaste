import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { test } from "node:test";
import vm from "node:vm";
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

function loadServiceWorkerHarness({ clients = [] } = {}) {
  const swPath = new URL("../../public/sw.js", import.meta.url);
  const swSource = readFileSync(swPath, "utf8");
  const listeners = new Map();
  const shownNotifications = [];
  const openedWindows = [];

  const context = {
    URL,
    Request,
    Response,
    Promise,
    console,
    caches: {
      open: async () => ({ add: async () => {}, put: async () => {} }),
      keys: async () => [],
      match: async () => null,
      delete: async () => true,
    },
    self: {
      location: { origin: "https://pwa.example.com" },
      __TP_PRECACHE__: ["/"],
      skipWaiting: async () => {},
      clients: {
        claim: async () => {},
        matchAll: async () => clients,
        openWindow: async (url) => {
          openedWindows.push(url);
          return null;
        },
      },
      registration: {
        showNotification: async (title, options) => {
          shownNotifications.push({ title, options });
        },
      },
      addEventListener: (type, handler) => {
        listeners.set(type, handler);
      },
    },
  };
  vm.runInNewContext(swSource, context, { filename: "sw.js" });
  return { listeners, shownNotifications, openedWindows };
}

test("Service Worker push and notificationclick deep-link handling", async () => {
  const existingMessages = [];
  let focused = false;
  const existingClient = {
    url: "https://pwa.example.com/#board",
    focused: false,
    visibilityState: "visible",
    focus: async () => {
      focused = true;
    },
    postMessage: (msg) => {
      existingMessages.push(msg);
    },
  };
  const { listeners, shownNotifications, openedWindows } = loadServiceWorkerHarness({
    clients: [existingClient],
  });

  // 1. push event renders notification with instanceName prefix & deep-link metadata
  const pushHandler = listeners.get("push");
  assert.equal(typeof pushHandler, "function");
  const pushWait = [];
  pushHandler({
    data: {
      json: () => ({
        title: "TOOTHPASTE-359 답변 필요",
        body: "질문 본문",
        href: "#projects/demo/blocked/t1",
        serverUrl: "https://office.example.com",
        instanceName: "Office Mac",
        priority: "urgent",
        tag: "tp-42",
        id: 42,
      }),
    },
    waitUntil: (p) => pushWait.push(p),
  });
  await Promise.all(pushWait);

  assert.equal(shownNotifications.length, 1);
  assert.equal(shownNotifications[0].title, "[Office Mac] TOOTHPASTE-359 답변 필요");
  assert.equal(shownNotifications[0].options.body, "질문 본문");
  assert.equal(shownNotifications[0].options.tag, "tp-42");
  assert.equal(shownNotifications[0].options.requireInteraction, true);
  assert.deepEqual(JSON.parse(JSON.stringify(shownNotifications[0].options.data)), {
    href: "#projects/demo/blocked/t1",
    serverUrl: "https://office.example.com",
    instanceName: "Office Mac",
    priority: "urgent",
    tag: "tp-42",
    id: 42,
  });

  // 2. notificationclick focuses existing client and sends TP_PUSH_NAVIGATE
  const clickHandler = listeners.get("notificationclick");
  assert.equal(typeof clickHandler, "function");
  let closed = false;
  const clickWait = [];
  clickHandler({
    notification: {
      data: shownNotifications[0].options.data,
      close: () => {
        closed = true;
      },
    },
    waitUntil: (p) => clickWait.push(p),
  });
  await Promise.all(clickWait);

  assert.equal(closed, true);
  assert.equal(focused, true);
  assert.equal(openedWindows.length, 0);
  assert.deepEqual(JSON.parse(JSON.stringify(existingMessages)), [
    {
      type: "TP_PUSH_NAVIGATE",
      serverUrl: "https://office.example.com",
      instanceName: "Office Mac",
      href: "#projects/demo/blocked/t1",
      notificationId: 42,
    },
  ]);

  // 3. notificationclick without open window calls clients.openWindow with tp_server + hash
  const coldHarness = loadServiceWorkerHarness({ clients: [] });
  const coldWait = [];
  coldHarness.listeners.get("notificationclick")({
    notification: {
      data: shownNotifications[0].options.data,
      close: () => {},
    },
    waitUntil: (p) => coldWait.push(p),
  });
  await Promise.all(coldWait);
  assert.equal(coldHarness.openedWindows.length, 1);
  const openedUrl = new URL(coldHarness.openedWindows[0]);
  assert.equal(openedUrl.origin, "https://pwa.example.com");
  assert.equal(openedUrl.searchParams.get("tp_server"), "https://office.example.com");
  assert.equal(openedUrl.searchParams.get("tp_instance"), "Office Mac");
  assert.equal(openedUrl.searchParams.get("tp_notif"), "42");
  assert.equal(openedUrl.hash, "#projects/demo/blocked/t1");
});

test("Web Push helpers, deep-link profile switching, iOS guidance, and WebPushRow SSR", async () => {
  const root = new URL("../..", import.meta.url).pathname;
  const vite = await createServer({
    root,
    appType: "custom",
    server: { middlewareMode: true, ws: false, watch: null },
  });
  try {
    const profilesMod = await vite.ssrLoadModule("/src/app/profiles.ts");
    const pushMod = await vite.ssrLoadModule("/src/app/push.ts");
    const capMod = await vite.ssrLoadModule("/src/app/capabilities.ts");
    const { WebPushRow } = await vite.ssrLoadModule("/src/views/settings/WebPushRow.tsx");

    // Key conversion round-trip & equality
    const sample = new Uint8Array([0x04, ...Array.from({ length: 64 }, (_, i) => (i + 1) & 0xff)]);
    const b64 = pushMod.arrayBufferToBase64Url(sample);
    const back = pushMod.urlBase64ToUint8Array(b64);
    assert.deepEqual([...back], [...sample]);
    assert.equal(pushMod.keysEqual(sample.buffer, b64), true);

    // Capability parsing keeps web_push optional without legacy banner
    const capWithPush = capMod.evaluateServerCapabilities(
      {
        name: "Server",
        version: "v1.0.0",
        api_version: 1,
        mode: "docker",
        capabilities: ["bearer_auth", "fetch_sse", "file_token", "web_push"],
      },
      { isRemote: true, appVersion: "v1.0.0" },
    );
    assert.equal(capWithPush.supportsWebPush, true);
    assert.equal(capWithPush.warningBanner, null);

    // iOS Safari (non-standalone) guidance vs standalone 16.4+
    const iosBrowser = pushMod.detectPushSupport({
      userAgent: "Mozilla/5.0 (iPhone; CPU iPhone OS 17_0 like Mac OS X)",
      platform: "iPhone",
      maxTouchPoints: 5,
      standalone: false,
      displayModeStandalone: false,
      isSecureContext: true,
      hasServiceWorker: true,
      hasPushManager: false,
      notificationPermission: "unsupported",
    });
    assert.equal(iosBrowser.supported, false);
    assert.equal(iosBrowser.needsIosHomeScreen, true);
    assert.match(iosBrowser.reason, /홈 화면에 추가/);

    const iosStandalone = pushMod.detectPushSupport({
      userAgent: "Mozilla/5.0 (iPhone; CPU iPhone OS 17_0 like Mac OS X)",
      platform: "iPhone",
      maxTouchPoints: 5,
      standalone: true,
      displayModeStandalone: true,
      isSecureContext: true,
      hasServiceWorker: true,
      hasPushManager: true,
      notificationPermission: "default",
    });
    assert.equal(iosStandalone.supported, true);
    assert.equal(iosStandalone.needsIosHomeScreen, false);

    // Deep-link query parsing & profile resolution
    const parsedSearch = pushMod.parsePushDeepLinkSearch("?tp_server=https%3A%2F%2Foffice.example.com&tp_instance=Office&tp_notif=9");
    assert.deepEqual(parsedSearch, {
      serverUrl: "https://office.example.com",
      instanceName: "Office",
      notificationId: 9,
    });

    const storage = makeMemoryStorage();
    profilesMod.configureProfileStorageForTest(storage);
    const prevLocation = globalThis.location;
    try {
      const office = profilesMod.upsertRemoteProfile({
        name: "Office Mac",
        url: "https://office.example.com/",
        color: "info",
        token: "tok-office",
        meta: {
          name: "Office Mac",
          version: "v1.0.0",
          api_version: 1,
          mode: "docker",
          capabilities: ["bearer_auth", "fetch_sse", "file_token", "web_push"],
        },
      });
      const home = profilesMod.upsertRemoteProfile({
        name: "Home Mini",
        url: "https://home.example.com",
        color: "success",
        token: "tok-home",
      });

      assert.equal(
        pushMod.resolveProfileIdForServer("https://pwa.example.com", "", profilesMod.getProfiles(), "https://pwa.example.com"),
        profilesMod.DEFAULT_PROFILE_ID,
      );
      assert.equal(
        pushMod.resolveProfileIdForServer("https://office.example.com/", "", profilesMod.getProfiles(), "https://pwa.example.com"),
        office.id,
      );
      assert.equal(
        pushMod.resolveProfileIdForServer("", "Home Mini", profilesMod.getProfiles(), "https://pwa.example.com"),
        home.id,
      );

      globalThis.location = { origin: "https://pwa.example.com", hash: "#board" };
      const switched = pushMod.applyPushDeepLink(
        { serverUrl: "https://office.example.com", href: "#projects/p1/blocked/t2" },
        { currentOrigin: "https://pwa.example.com", markRead: false },
      );
      assert.equal(switched, true);
      assert.equal(profilesMod.getActiveProfile().id, office.id);
      assert.equal(globalThis.location.hash, "#projects/p1/blocked/t2");

      // Unmatched serverUrl must not switch profiles or navigate hash on the wrong profile
      const ignored = pushMod.applyPushDeepLink(
        { serverUrl: "https://deleted.example.com", href: "#inbox", notificationId: 99 },
        { currentOrigin: "https://pwa.example.com", markRead: false },
      );
      assert.equal(ignored, false);
      assert.equal(profilesMod.getActiveProfile().id, office.id);
      assert.equal(globalThis.location.hash, "#projects/p1/blocked/t2");

      // WebPushRow SSR smoke check displays active profile & iOS 16.4+ guidance when supported
      const html = renderToStaticMarkup(createElement(WebPushRow));
      assert.match(html, /백그라운드 푸시 \(Web Push\)/);
      assert.match(html, /Office Mac/);
      assert.match(html, /홈 화면에 추가/);
      assert.doesNotMatch(html, /data-capability-control="web_push"/);

      // WebPushRow disables push control when server has metaLegacy or lacks web_push capability
      const legacyServer = profilesMod.upsertRemoteProfile({
        name: "Legacy Box",
        url: "https://legacy.example.com",
        color: "warning",
        metaLegacy: true,
      });
      profilesMod.setActiveProfile(legacyServer.id);
      const legacyHtml = renderToStaticMarkup(createElement(WebPushRow));
      assert.match(legacyHtml, /<button[^>]*disabled=""[^>]*data-capability-control="web_push"/);
      assert.match(legacyHtml, /백그라운드 푸시 구독/);
      assert.match(legacyHtml, /미지원/);
      assert.match(legacyHtml, /web_push/);

      const noPushServer = profilesMod.upsertRemoteProfile({
        name: "NoPush Box",
        url: "https://nopush.example.com",
        color: "secondary",
        token: "tok-nopush",
        meta: {
          name: "NoPush Box",
          version: "v0.5.20",
          api_version: 1,
          mode: "host",
          capabilities: ["bearer_auth", "fetch_sse", "file_token"],
        },
      });
      profilesMod.setActiveProfile(noPushServer.id);
      const noPushHtml = renderToStaticMarkup(createElement(WebPushRow));
      assert.match(noPushHtml, /<button[^>]*disabled=""[^>]*data-capability-control="web_push"/);
      assert.match(noPushHtml, /v0\.5\.20/);
      assert.match(noPushHtml, /web_push/);
    } finally {
      if (prevLocation === undefined) delete globalThis.location;
      else globalThis.location = prevLocation;
      profilesMod.configureProfileStorageForTest(null);
    }
  } finally {
    await vite.close();
  }
});
