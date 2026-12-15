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

interface SwWorkerLike {
  postMessage(message: unknown): void;
}

interface SwRegistrationLike {
  waiting?: SwWorkerLike | null;
  installing?: SwWorkerLike | null;
  update?: () => Promise<unknown>;
}

interface SwContainerLike {
  getRegistrations(): Promise<readonly SwRegistrationLike[]>;
  addEventListener(type: string, listener: () => void): void;
  removeEventListener(type: string, listener: () => void): void;
}

export interface ApplyAppUpdateDeps {
  serviceWorker?: SwContainerLike | null;
  reload?: () => void;
  waitMs?: number;
}

const DEFAULT_SW_WAIT_MS = 1500;

/** Ask active Service Worker registrations to update/skipWaiting, then reload the page. */
export async function applyAppUpdate(deps?: ApplyAppUpdateDeps): Promise<void> {
  const reload = deps?.reload ?? (() => location.reload());
  const sw =
    deps?.serviceWorker !== undefined
      ? deps.serviceWorker
      : typeof navigator !== "undefined" && "serviceWorker" in navigator
        ? navigator.serviceWorker
        : null;
  const waitMs = deps?.waitMs ?? DEFAULT_SW_WAIT_MS;

  if (!sw) {
    reload();
    return;
  }

  let controllerChanged = false;
  let resolveControllerChange: (() => void) | null = null;
  const onControllerChange = () => {
    controllerChanged = true;
    resolveControllerChange?.();
  };
  sw.addEventListener("controllerchange", onControllerChange);

  let timer: ReturnType<typeof setTimeout> | undefined;
  try {
    let regs: readonly SwRegistrationLike[] = [];
    try {
      regs = await sw.getRegistrations();
    } catch {
      regs = [];
    }

    let hasPendingWorker = false;
    const notified = new Set<SwWorkerLike>();
    const notifyWaiting = (worker: SwWorkerLike | null | undefined) => {
      if (!worker || notified.has(worker)) return;
      notified.add(worker);
      hasPendingWorker = true;
      worker.postMessage({ type: "SKIP_WAITING" });
    };

    for (const reg of regs) {
      notifyWaiting(reg.waiting);
      if (typeof reg.update === "function") {
        try {
          await reg.update();
        } catch {
          // Ignore network failures during update check; still reload below.
        }
      }
      notifyWaiting(reg.waiting);
      if (reg.installing) {
        hasPendingWorker = true;
      }
    }

    if (hasPendingWorker && !controllerChanged && waitMs > 0) {
      await new Promise<void>((resolve) => {
        resolveControllerChange = resolve;
        timer = setTimeout(resolve, waitMs);
      });
    }
  } finally {
    if (timer !== undefined) clearTimeout(timer);
    resolveControllerChange = null;
    sw.removeEventListener("controllerchange", onControllerChange);
  }

  reload();
}
