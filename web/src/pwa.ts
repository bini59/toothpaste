/** Pure predicate matching the Service Worker's caching boundary: static same-origin shell only, never /api/* or /sw.js.
 * @testonly */
export function shouldSwCacheRequest(method: string, requestUrl: string, swOrigin: string): boolean {
  if (method.toUpperCase() !== "GET") return false;
  let parsed: URL;
  try {
    parsed = new URL(requestUrl, swOrigin);
  } catch {
    return false;
  }
  if (parsed.origin !== swOrigin) return false;
  if (parsed.pathname.startsWith("/api/") || parsed.pathname === "/sw.js") return false;
  return true;
}

/** Register the offline app-shell Service Worker in production browser builds. */
export function registerServiceWorker(): void {
  if (!import.meta.env.PROD) return;
  if (typeof window === "undefined" || typeof navigator === "undefined" || !("serviceWorker" in navigator)) return;
  const register = () => {
    void navigator.serviceWorker.register("/sw.js").catch(() => {});
  };
  if (document.readyState === "complete") register();
  else window.addEventListener("load", register, { once: true });
}
