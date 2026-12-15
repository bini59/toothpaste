const CACHE_VERSION = "__TP_SW_VERSION__";
const CACHE_PREFIX = "tp-shell-";
const CACHE_NAME = CACHE_PREFIX + CACHE_VERSION;
const PRECACHE_URLS = self.__TP_PRECACHE__ || [
  "/",
  "/index.html",
  "/manifest.webmanifest",
  "/icon.svg",
  "/icon-192.png",
  "/icon-512.png",
  "/apple-touch-icon.png",
];

self.addEventListener("install", (event) => {
  event.waitUntil(
    (async () => {
      const cache = await caches.open(CACHE_NAME);
      await Promise.allSettled(
        PRECACHE_URLS.map((url) => cache.add(new Request(url, { cache: "reload" }))),
      );
      await self.skipWaiting();
    })(),
  );
});

self.addEventListener("activate", (event) => {
  event.waitUntil(
    (async () => {
      const keys = await caches.keys();
      await Promise.all(
        keys
          .filter((key) => key.startsWith(CACHE_PREFIX) && key !== CACHE_NAME)
          .map((key) => caches.delete(key)),
      );
      await self.clients.claim();
    })(),
  );
});

self.addEventListener("message", (event) => {
  if (event.data && event.data.type === "SKIP_WAITING") {
    void self.skipWaiting();
  }
});

self.addEventListener("fetch", (event) => {
  if (event.request.method !== "GET") return;
  const url = new URL(event.request.url);
  if (url.origin !== self.location.origin) return;
  if (url.pathname.startsWith("/api/") || url.pathname === "/sw.js") return;

  if (event.request.mode === "navigate") {
    event.respondWith(
      (async () => {
        try {
          const response = await fetch(event.request);
          if (response && response.ok) {
            const cache = await caches.open(CACHE_NAME);
            await cache.put("/index.html", response.clone());
          }
          return response;
        } catch {
          const cached =
            (await caches.match("/index.html")) ||
            (await caches.match("/")) ||
            (await caches.match(event.request));
          return (
            cached ||
            new Response("오프라인 상태예요. 저장된 앱 셸이 아직 준비되지 않았어요.", {
              status: 503,
              headers: { "Content-Type": "text/plain; charset=utf-8" },
            })
          );
        }
      })(),
    );
    return;
  }

  if (url.pathname.startsWith("/assets/")) {
    event.respondWith(
      (async () => {
        const cached = await caches.match(event.request);
        if (cached) return cached;
        const response = await fetch(event.request);
        if (response && response.ok) {
          const cache = await caches.open(CACHE_NAME);
          await cache.put(event.request, response.clone());
        }
        return response;
      })(),
    );
    return;
  }

  event.respondWith(
    (async () => {
      try {
        const response = await fetch(event.request);
        if (response && response.ok) {
          const cache = await caches.open(CACHE_NAME);
          await cache.put(event.request, response.clone());
        }
        return response;
      } catch {
        const cached = await caches.match(event.request);
        if (cached) return cached;
        throw new Error("network error");
      }
    })(),
  );
});

function parsePushPayload(pushData) {
  const fallback = {
    title: "toothpaste 알림",
    body: "",
    href: "#inbox",
    serverUrl: "",
    instanceName: "",
    priority: "action",
    tag: "tp-push",
    id: null,
  };
  if (!pushData) return fallback;
  let parsed = null;
  if (typeof pushData.json === "function") {
    try {
      parsed = pushData.json();
    } catch {
      parsed = null;
    }
  }
  if (!parsed || typeof parsed !== "object") {
    if (typeof pushData.text === "function") {
      try {
        const txt = String(pushData.text() || "").trim();
        if (txt) {
          try {
            const obj = JSON.parse(txt);
            if (obj && typeof obj === "object") parsed = obj;
            else return { ...fallback, body: txt };
          } catch {
            return { ...fallback, body: txt };
          }
        }
      } catch {
        return fallback;
      }
    }
  }
  if (!parsed || typeof parsed !== "object") return fallback;
  return {
    title: typeof parsed.title === "string" && parsed.title.trim() ? parsed.title.trim() : fallback.title,
    body: typeof parsed.body === "string" ? parsed.body : "",
    href: typeof parsed.href === "string" && parsed.href.trim() ? parsed.href.trim() : fallback.href,
    serverUrl: typeof parsed.serverUrl === "string" ? parsed.serverUrl.trim() : "",
    instanceName: typeof parsed.instanceName === "string" ? parsed.instanceName.trim() : "",
    priority: typeof parsed.priority === "string" ? parsed.priority : fallback.priority,
    tag: typeof parsed.tag === "string" && parsed.tag.trim() ? parsed.tag.trim() : fallback.tag,
    id: typeof parsed.id === "number" && Number.isFinite(parsed.id) ? parsed.id : null,
  };
}

function formatNotificationTitle(title, instanceName) {
  if (!instanceName) return title;
  if (title.includes(`[${instanceName}]`) || title.startsWith(`${instanceName} ·`)) return title;
  return `[${instanceName}] ${title}`;
}

function buildDeepLinkUrl(origin, data) {
  const href = typeof data?.href === "string" ? data.href.trim() : "";
  if (/^https?:\/\//i.test(href)) {
    return href;
  }
  const url = new URL("/", origin);
  if (data?.serverUrl) {
    url.searchParams.set("tp_server", data.serverUrl);
  }
  if (data?.instanceName) {
    url.searchParams.set("tp_instance", data.instanceName);
  }
  if (typeof data?.id === "number" && Number.isFinite(data.id)) {
    url.searchParams.set("tp_notif", String(data.id));
  }
  url.hash = href ? (href.startsWith("#") ? href : `#${href}`) : "#inbox";
  return url.href;
}

self.addEventListener("push", (event) => {
  const payload = parsePushPayload(event.data);
  const displayTitle = formatNotificationTitle(payload.title, payload.instanceName);
  event.waitUntil(
    self.registration.showNotification(displayTitle, {
      body: payload.body,
      icon: "/icon-192.png",
      badge: "/icon-192.png",
      tag: payload.tag,
      requireInteraction: payload.priority === "urgent",
      data: {
        href: payload.href,
        serverUrl: payload.serverUrl,
        instanceName: payload.instanceName,
        priority: payload.priority,
        tag: payload.tag,
        id: payload.id,
      },
    }),
  );
});

self.addEventListener("notificationclick", (event) => {
  event.notification.close();
  const data = event.notification.data && typeof event.notification.data === "object" ? event.notification.data : {};
  const href = typeof data.href === "string" ? data.href.trim() : "";
  event.waitUntil(
    (async () => {
      if (/^https?:\/\//i.test(href)) {
        await self.clients.openWindow(href);
        return;
      }
      const allClients = await self.clients.matchAll({ type: "window", includeUncontrolled: true });
      const sameOriginClients = allClients.filter((client) => {
        try {
          return new URL(client.url).origin === self.location.origin;
        } catch {
          return false;
        }
      });
      const targetClient =
        sameOriginClients.find((c) => c.focused) ||
        sameOriginClients.find((c) => c.visibilityState === "visible") ||
        sameOriginClients[0];

      if (targetClient) {
        try {
          if (typeof targetClient.focus === "function") {
            await targetClient.focus();
          }
        } catch {
          // Ignore focus failures on platforms that restrict focus.
        }
        targetClient.postMessage({
          type: "TP_PUSH_NAVIGATE",
          serverUrl: typeof data.serverUrl === "string" ? data.serverUrl : "",
          instanceName: typeof data.instanceName === "string" ? data.instanceName : "",
          href: href || "#inbox",
          notificationId: typeof data.id === "number" && Number.isFinite(data.id) ? data.id : null,
        });
        return;
      }

      const targetUrl = buildDeepLinkUrl(self.location.origin, data);
      await self.clients.openWindow(targetUrl);
    })(),
  );
});
