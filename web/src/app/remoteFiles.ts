import { useEffect, useState } from "react";
import { apiFetch, createApiClient, resolveApiUrl } from "../api";
import { getActiveClientConfig, useActiveProfile, type ApiClientConfig } from "./profiles";

const MAX_OBJECT_URLS = 64;
const objectUrlCache = new Map<string, string>();
const inflightLoads = new Map<string, { promise: Promise<string>; controller: AbortController }>();
let cacheGeneration = 0;

function cacheKey(url: string, client: ApiClientConfig): string {
  return `${client.baseUrl}|${client.token}|${url}`;
}

/** Revoke all cached remote attachment Object URLs (call on profile switch or logout). */
export function clearRemoteObjectUrls(): void {
  cacheGeneration += 1;
  for (const entry of inflightLoads.values()) {
    entry.controller.abort();
  }
  inflightLoads.clear();
  for (const blobUrl of objectUrlCache.values()) {
    try {
      URL.revokeObjectURL(blobUrl);
    } catch {
      // Ignore environments without URL.revokeObjectURL
    }
  }
  objectUrlCache.clear();
}

/** Extract { id, name, tokenPath } from a /api/chat/file or /api/global-chat/file URL when present. */
function parseChatFileQuery(url: string): { id: string; name: string; tokenPath: string } | null {
  try {
    const parsed = new URL(url, "http://placeholder.local");
    let tokenPath: string;
    if (parsed.pathname.endsWith("/api/global-chat/file")) {
      tokenPath = "/api/global-chat/file-token";
    } else if (parsed.pathname.endsWith("/api/chat/file")) {
      tokenPath = "/api/chat/file-token";
    } else {
      return null;
    }
    const id = parsed.searchParams.get("id") || "";
    const name = parsed.searchParams.get("name") || "";
    if (!id || !name) return null;
    return { id, name, tokenPath };
  } catch {
    return null;
  }
}

/** Fetch a remote attachment with Bearer auth and convert it to a local blob: Object URL. */
async function fetchRemoteObjectUrl(
  url: string,
  client: ApiClientConfig = getActiveClientConfig(),
  signal?: AbortSignal,
): Promise<string> {
  if (!client.baseUrl || url.startsWith("blob:") || url.startsWith("data:")) {
    return url;
  }
  if (signal?.aborted) {
    throw new DOMException("Aborted", "AbortError");
  }
  const key = cacheKey(url, client);
  const cached = objectUrlCache.get(key);
  if (cached) return cached;

  let entry = inflightLoads.get(key);
  if (!entry) {
    const controller = new AbortController();
    const myGen = cacheGeneration;
    const promise = (async () => {
      const res = await apiFetch(url, { signal: controller.signal }, client);
      if (!res.ok) throw new Error(`파일을 불러오지 못했어요 (HTTP ${res.status})`);
      const blob = await res.blob();
      const objUrl = URL.createObjectURL(blob);
      if (myGen !== cacheGeneration || controller.signal.aborted) {
        URL.revokeObjectURL(objUrl);
        throw new DOMException("Aborted", "AbortError");
      }
      if (objectUrlCache.size >= MAX_OBJECT_URLS) {
        const oldestKey = objectUrlCache.keys().next().value;
        if (oldestKey) {
          const oldestUrl = objectUrlCache.get(oldestKey);
          objectUrlCache.delete(oldestKey);
          if (oldestUrl) URL.revokeObjectURL(oldestUrl);
        }
      }
      objectUrlCache.set(key, objUrl);
      return objUrl;
    })().finally(() => {
      if (inflightLoads.get(key) === entry) {
        inflightLoads.delete(key);
      }
    });
    entry = { promise, controller };
    inflightLoads.set(key, entry);
  }

  if (!signal) return entry.promise;

  return new Promise<string>((resolve, reject) => {
    const onAbort = () => reject(new DOMException("Aborted", "AbortError"));
    signal.addEventListener("abort", onAbort, { once: true });
    entry.promise.then(
      (objUrl) => {
        signal.removeEventListener("abort", onAbort);
        resolve(objUrl);
      },
      (err) => {
        signal.removeEventListener("abort", onAbort);
        reject(err);
      },
    );
  });
}

/** Resolve an attachment URL synchronously for default same-origin profiles, or via Bearer Object URL for remote profiles. */
export function useResolvedFileUrl(url: string | null | undefined): { src: string; loading: boolean; error: boolean } {
  const profile = useActiveProfile();
  const isRemote = Boolean(profile.url) && Boolean(url) && !url?.startsWith("blob:") && !url?.startsWith("data:");
  const key = isRemote && url ? cacheKey(url, { baseUrl: profile.url, token: profile.token }) : "";
  const cached = key ? objectUrlCache.get(key) : undefined;

  const [resolved, setResolved] = useState<{ key: string; src: string; error: boolean } | null>(null);

  useEffect(() => {
    if (!isRemote || !url || !key) return;
    if (objectUrlCache.has(key)) return;
    const ctrl = new AbortController();
    void fetchRemoteObjectUrl(url, { baseUrl: profile.url, token: profile.token }, ctrl.signal)
      .then((src) => {
        if (!ctrl.signal.aborted) setResolved({ key, src, error: false });
      })
      .catch(() => {
        if (!ctrl.signal.aborted) setResolved({ key, src: "", error: true });
      });
    return () => ctrl.abort();
  }, [isRemote, key, profile.token, profile.url, url]);

  if (!url) return { src: "", loading: false, error: false };
  if (!isRemote) return { src: url, loading: false, error: false };
  if (cached) return { src: cached, loading: false, error: false };
  if (resolved && resolved.key === key) {
    return { src: resolved.src, loading: false, error: resolved.error };
  }
  return { src: "", loading: true, error: false };
}

/** Open a remote chat attachment in a new tab using a short-lived file token (or Bearer Object URL fallback). */
export async function openRemoteFile(
  url: string,
  supportsFileToken: boolean,
  client: ApiClientConfig = getActiveClientConfig(),
): Promise<void> {
  if (!client.baseUrl) {
    window.open(url, "_blank", "noopener,noreferrer");
    return;
  }
  // Open synchronously inside the click gesture so iOS/PWA popup blockers do not block the tab.
  // Omit "noopener"/"noreferrer" here because HTML spec makes window.open return null when set;
  // sever opener explicitly right after opening.
  const popup = window.open("about:blank", "_blank");
  if (popup) popup.opener = null;
  try {
    let targetUrl = "";
    const chatFile = parseChatFileQuery(url);
    if (supportsFileToken && chatFile) {
      try {
        const api = createApiClient(client);
        const issued = await api.postJson<{ url: string }>(chatFile.tokenPath, {
          id: chatFile.id,
          name: chatFile.name,
        });
        targetUrl = resolveApiUrl(issued.url, client);
      } catch {
        // Fall through to Bearer Object URL
      }
    }
    if (!targetUrl) {
      targetUrl = await fetchRemoteObjectUrl(url, client);
    }
    if (popup) {
      if (!popup.closed) popup.location.href = targetUrl;
    } else {
      window.open(targetUrl, "_blank", "noopener,noreferrer");
    }
  } catch (e) {
    popup?.close();
    throw e;
  }
}

/** Download a remote chat attachment via Bearer fetch -> Blob without opening a raw unauthenticated URL. */
export async function downloadRemoteFile(
  url: string,
  filename: string,
  client: ApiClientConfig = getActiveClientConfig(),
): Promise<void> {
  const objUrl = await fetchRemoteObjectUrl(url, client);
  const a = document.createElement("a");
  a.href = objUrl;
  a.download = filename;
  document.body.appendChild(a);
  a.click();
  a.remove();
}
