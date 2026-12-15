import { createApiClient, getJson } from "../api";
import {
  DEFAULT_PROFILE_ID,
  getActiveProfile,
  getProfiles,
  isSameProfileUrl,
  normalizeProfileUrl,
  setActiveProfile,
  type ApiClientConfig,
  type ServerProfile,
} from "./profiles";
import { clearRemoteObjectUrls } from "./remoteFiles";

export interface PushSupportInfo {
  supported: boolean;
  reason: string;
  isIos: boolean;
  isStandalone: boolean;
  needsIosHomeScreen: boolean;
  permission: NotificationPermission | "unsupported";
}

interface PushVapidStatus {
  public_key: string;
  subscriptions_count: number;
  subscribed?: boolean;
  server_url?: string | null;
  updated_at?: string;
}

export interface WebPushState {
  support: PushSupportInfo;
  serverStatus: PushVapidStatus | null;
  subscribed: boolean;
  mismatchedServer: boolean;
  endpoint: string;
  error?: string;
}

export interface PushDeepLinkMessage {
  serverUrl?: string;
  instanceName?: string;
  href?: string;
  notificationId?: number | null;
}

/** Decode a URL-safe base64 string into a Uint8Array suitable for PushManager.subscribe.
 * @testonly */
export function urlBase64ToUint8Array(base64Url: string): Uint8Array<ArrayBuffer> {
  const pad = "=".repeat((4 - (base64Url.length % 4)) % 4);
  const b64 = (base64Url + pad).replace(/-/g, "+").replace(/_/g, "/");
  const raw = atob(b64);
  const buf = new ArrayBuffer(raw.length);
  const out = new Uint8Array(buf);
  for (let i = 0; i < raw.length; i += 1) {
    out[i] = raw.charCodeAt(i);
  }
  return out;
}

/** Encode an ArrayBuffer or view into URL-safe base64 without padding.
 * @testonly */
export function arrayBufferToBase64Url(input: ArrayBuffer | ArrayBufferView | null | undefined): string {
  if (!input) return "";
  const bytes =
    input instanceof ArrayBuffer
      ? new Uint8Array(input)
      : new Uint8Array(input.buffer, input.byteOffset, input.byteLength);
  let binary = "";
  for (const byte of bytes) {
    binary += String.fromCharCode(byte);
  }
  return btoa(binary).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/g, "");
}

/** Compare a browser PushSubscription's applicationServerKey buffer against a base64url VAPID public key.
 * @testonly */
export function keysEqual(a: ArrayBuffer | ArrayBufferView | null | undefined, base64UrlB: string): boolean {
  if (!a || !base64UrlB) return false;
  return arrayBufferToBase64Url(a) === base64UrlB.replace(/=+$/g, "");
}

/** Inspect browser Web Push support, iOS standalone PWA state, and Notification permission. */
export function detectPushSupport(env?: {
  userAgent?: string;
  platform?: string;
  maxTouchPoints?: number;
  standalone?: boolean;
  displayModeStandalone?: boolean;
  isSecureContext?: boolean;
  hasServiceWorker?: boolean;
  hasPushManager?: boolean;
  notificationPermission?: NotificationPermission | "unsupported";
}): PushSupportInfo {
  const ua = env?.userAgent ?? (typeof navigator !== "undefined" ? navigator.userAgent : "");
  const platform = env?.platform ?? (typeof navigator !== "undefined" ? navigator.platform : "");
  const touchPoints = env?.maxTouchPoints ?? (typeof navigator !== "undefined" ? navigator.maxTouchPoints || 0 : 0);
  const isIos = /iPhone|iPad|iPod/i.test(ua) || (platform === "MacIntel" && touchPoints > 1);

  const navStandalone =
    env?.standalone ??
    (typeof navigator !== "undefined" && Boolean((navigator as Navigator & { standalone?: boolean }).standalone));
  const mediaStandalone =
    env?.displayModeStandalone ??
    (typeof window !== "undefined" &&
      typeof window.matchMedia === "function" &&
      window.matchMedia("(display-mode: standalone)").matches);
  const isStandalone = Boolean(navStandalone || mediaStandalone);

  const isSecureContext = env?.isSecureContext ?? (typeof window !== "undefined" ? Boolean(window.isSecureContext) : false);
  const hasServiceWorker =
    env?.hasServiceWorker ?? (typeof navigator !== "undefined" && "serviceWorker" in navigator);
  const hasPushManager = env?.hasPushManager ?? (typeof window !== "undefined" && "PushManager" in window);
  const permission: NotificationPermission | "unsupported" =
    env?.notificationPermission ??
    (typeof Notification !== "undefined" ? Notification.permission : "unsupported");

  if (!isSecureContext) {
    return {
      supported: false,
      reason: "백그라운드 Web Push는 HTTPS(또는 localhost / 127.0.0.1) 환경에서만 사용할 수 있어요.",
      isIos,
      isStandalone,
      needsIosHomeScreen: false,
      permission,
    };
  }
  if (isIos && !isStandalone && !hasPushManager) {
    return {
      supported: false,
      reason:
        "iOS/iPadOS Safari(16.4+)에서는 공유 버튼 → '홈 화면에 추가'로 설치한 PWA에서 열어야 백그라운드 푸시를 켤 수 있어요.",
      isIos,
      isStandalone,
      needsIosHomeScreen: true,
      permission,
    };
  }
  if (!hasServiceWorker || !hasPushManager || permission === "unsupported") {
    return {
      supported: false,
      reason: "이 브라우저에서는 Web Push(Service Worker PushManager)를 지원하지 않아요.",
      isIos,
      isStandalone,
      needsIosHomeScreen: false,
      permission,
    };
  }
  return {
    supported: true,
    reason: "",
    isIos,
    isStandalone,
    needsIosHomeScreen: false,
    permission,
  };
}

/** Match a push payload's serverUrl / instanceName to a stored server profile ID.
 * @testonly */
export function resolveProfileIdForServer(
  serverUrl: string,
  instanceName: string,
  profiles: readonly ServerProfile[],
  currentOrigin: string,
): string | null {
  const cleanUrl = serverUrl.trim();
  if (cleanUrl) {
    let normOrigin = "";
    if (currentOrigin) {
      try {
        normOrigin = normalizeProfileUrl(currentOrigin);
      } catch {
        normOrigin = "";
      }
    }
    if (normOrigin && isSameProfileUrl(cleanUrl, normOrigin)) {
      return DEFAULT_PROFILE_ID;
    }
    const remoteMatch = profiles.find((p) => !p.isDefault && isSameProfileUrl(cleanUrl, p.url));
    if (remoteMatch) {
      return remoteMatch.id;
    }
  }

  const cleanName = instanceName.trim();
  if (cleanName) {
    const nameMatches = profiles.filter((p) => {
      const display = p.isDefault ? p.meta?.name?.trim() || p.name.trim() : p.name.trim();
      return display === cleanName || p.meta?.name?.trim() === cleanName;
    });
    const firstMatch = nameMatches[0];
    if (nameMatches.length === 1 && firstMatch) {
      return firstMatch.id;
    }
  }
  return null;
}

/** Extract deep-link server hints from a query string written by Service Worker openWindow().
 * @testonly */
export function parsePushDeepLinkSearch(search: string): {
  serverUrl: string;
  instanceName: string;
  notificationId: number | null;
} | null {
  const params = new URLSearchParams(search);
  const serverUrl = (params.get("tp_server") || "").trim();
  const instanceName = (params.get("tp_instance") || "").trim();
  const notifRaw = params.get("tp_notif");
  const parsedId = notifRaw !== null && /^\d+$/.test(notifRaw.trim()) ? Number(notifRaw.trim()) : null;
  if (!serverUrl && !instanceName && parsedId === null) {
    return null;
  }
  return { serverUrl, instanceName, notificationId: parsedId };
}

function markNotificationRead(profile: ServerProfile, notificationId: number | null | undefined): void {
  if (typeof notificationId !== "number" || !Number.isFinite(notificationId)) return;
  void createApiClient({ baseUrl: profile.url, token: profile.token })
    .postJson("/api/notifications/read", { id: notificationId })
    .catch(() => {});
}

/** Apply query-string deep-link hints when the PWA cold-starts from a notification click. */
export function consumePushDeepLinkFromLocation(): void {
  if (typeof location === "undefined") return;
  const parsed = parsePushDeepLinkSearch(location.search);
  if (!parsed) return;

  const hasServerHint = Boolean(parsed.serverUrl || parsed.instanceName);
  const matchedId = resolveProfileIdForServer(
    parsed.serverUrl,
    parsed.instanceName,
    getProfiles(),
    location.origin,
  );
  if (matchedId && getActiveProfile().id !== matchedId) {
    clearRemoteObjectUrls();
    setActiveProfile(matchedId);
  }
  if (!hasServerHint || matchedId !== null) {
    markNotificationRead(getActiveProfile(), parsed.notificationId);
  }

  if (typeof history !== "undefined" && typeof history.replaceState === "function") {
    const url = new URL(location.href);
    url.searchParams.delete("tp_server");
    url.searchParams.delete("tp_instance");
    url.searchParams.delete("tp_notif");
    const next = `${url.pathname}${url.search}${url.hash}`;
    history.replaceState(null, "", next || "/");
  }
}

/** Apply an incoming TP_PUSH_NAVIGATE message (or test payload) by switching server profile and hash route. */
export function applyPushDeepLink(
  msg: PushDeepLinkMessage,
  opts?: { currentOrigin?: string; markRead?: boolean },
): boolean {
  const origin = opts?.currentOrigin ?? (typeof location !== "undefined" ? location.origin : "");
  const hasServerHint = Boolean(msg.serverUrl?.trim() || msg.instanceName?.trim());
  const matchedId = resolveProfileIdForServer(
    msg.serverUrl || "",
    msg.instanceName || "",
    getProfiles(),
    origin,
  );
  if (hasServerHint && matchedId === null) {
    return false;
  }
  let switched = false;
  if (matchedId && getActiveProfile().id !== matchedId) {
    clearRemoteObjectUrls();
    setActiveProfile(matchedId);
    switched = true;
  }

  const href = (msg.href || "").trim();
  if (href) {
    if (/^https?:\/\//i.test(href)) {
      if (typeof window !== "undefined" && typeof window.open === "function") {
        window.open(href, "_blank", "noreferrer");
      }
    } else if (typeof location !== "undefined") {
      location.hash = href.startsWith("#") ? href : `#${href}`;
    }
  }

  if (opts?.markRead !== false) {
    markNotificationRead(getActiveProfile(), msg.notificationId);
  }
  return switched;
}

async function ensureServiceWorkerRegistration(): Promise<ServiceWorkerRegistration> {
  let reg = await navigator.serviceWorker.getRegistration("/");
  if (!reg) {
    reg = await navigator.serviceWorker.register("/sw.js");
  }
  return navigator.serviceWorker.ready;
}

async function getCurrentBrowserSubscription(): Promise<PushSubscription | null> {
  if (typeof navigator === "undefined" || !("serviceWorker" in navigator)) return null;
  const reg = await navigator.serviceWorker.getRegistration("/");
  if (!reg?.pushManager) return null;
  return reg.pushManager.getSubscription();
}

/** Load VAPID key and whether this device is subscribed to the active backend profile. */
export async function loadWebPushState(client?: ApiClientConfig): Promise<WebPushState> {
  const support = detectPushSupport();
  let browserSub: PushSubscription | null = null;
  if (support.supported) {
    try {
      browserSub = await getCurrentBrowserSubscription();
    } catch {
      browserSub = null;
    }
  }

  const endpoint = browserSub?.endpoint || "";
  const query = endpoint ? `?endpoint=${encodeURIComponent(endpoint)}` : "";
  const serverStatus = client
    ? await createApiClient(client).getJson<PushVapidStatus>(`/api/push/vapid-key${query}`)
    : await getJson<PushVapidStatus>(`/api/push/vapid-key${query}`);
  const keyMatches = Boolean(
    browserSub && keysEqual(browserSub.options?.applicationServerKey, serverStatus.public_key),
  );
  return {
    support,
    serverStatus,
    subscribed: Boolean(browserSub && keyMatches && serverStatus.subscribed),
    mismatchedServer: Boolean(browserSub && !keyMatches),
    endpoint,
  };
}

/** Request permission, subscribe via browser PushManager, and register on the active backend server. */
export async function subscribeWebPush(activeProfile: ServerProfile): Promise<WebPushState> {
  const support = detectPushSupport();
  if (!support.supported) {
    throw new Error(support.reason || "이 환경에서는 Web Push를 사용할 수 없어요.");
  }
  const permission =
    Notification.permission === "granted" ? "granted" : await Notification.requestPermission();
  if (permission !== "granted") {
    throw new Error("브라우저 알림 권한이 허용되지 않았어요. 사이트 설정에서 알림을 허용해 주세요.");
  }

  const client: ApiClientConfig = { baseUrl: activeProfile.url, token: activeProfile.token };
  const api = createApiClient(client);
  const reg = await ensureServiceWorkerRegistration();
  const status = await api.getJson<PushVapidStatus>("/api/push/vapid-key");
  const existing = await reg.pushManager.getSubscription();

  if (existing && !keysEqual(existing.options?.applicationServerKey, status.public_key)) {
    await existing.unsubscribe().catch(() => {});
  }

  const sub =
    existing && keysEqual(existing.options?.applicationServerKey, status.public_key)
      ? existing
      : await reg.pushManager.subscribe({
          userVisibleOnly: true,
          applicationServerKey: urlBase64ToUint8Array(status.public_key),
        });

  const subJson = typeof sub.toJSON === "function" ? sub.toJSON() : undefined;
  const p256dh =
    subJson?.keys?.p256dh ||
    arrayBufferToBase64Url(typeof sub.getKey === "function" ? sub.getKey("p256dh") : null);
  const auth =
    subJson?.keys?.auth ||
    arrayBufferToBase64Url(typeof sub.getKey === "function" ? sub.getKey("auth") : null);

  if (!sub.endpoint || !p256dh || !auth) {
    throw new Error("브라우저에서 푸시 구독 키를 읽어오지 못했어요.");
  }

  const serverUrl = activeProfile.url || (typeof location !== "undefined" ? location.origin : "");
  await api.postJson("/api/push/subscribe", {
    endpoint: sub.endpoint,
    keys: { p256dh, auth },
    server_url: serverUrl,
  });

  return loadWebPushState(client);
}

/** Unsubscribe the current device from the active backend server (and PushManager when keys match). */
export async function unsubscribeWebPush(activeProfile: ServerProfile = getActiveProfile()): Promise<WebPushState> {
  const client: ApiClientConfig = { baseUrl: activeProfile.url, token: activeProfile.token };
  const api = createApiClient(client);
  const existing = await getCurrentBrowserSubscription();
  if (existing) {
    let publicKey = "";
    try {
      const status = await api.getJson<PushVapidStatus>("/api/push/vapid-key");
      publicKey = status.public_key;
    } catch {
      publicKey = "";
    }
    await api.postJson("/api/push/unsubscribe", { endpoint: existing.endpoint });
    if (!publicKey || keysEqual(existing.options?.applicationServerKey, publicKey)) {
      await existing.unsubscribe().catch(() => {});
    }
  }
  return loadWebPushState(client);
}
