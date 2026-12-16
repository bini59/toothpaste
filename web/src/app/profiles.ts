import { useSyncExternalStore } from "react";

export type ServerCapability = "bearer_auth" | "fetch_sse" | "file_token" | "web_push" | (string & {});

export interface ServerMeta {
  name: string;
  version: string;
  api_version: number;
  mode: "host" | "docker" | (string & {});
  capabilities: ServerCapability[];
}

export const PROFILE_COLORS = ["primary", "info", "success", "warning", "secondary", "danger"] as const;
export type ProfileColor = (typeof PROFILE_COLORS)[number];

export const PROFILE_COLOR_STYLES: Record<ProfileColor, { label: string; dot: string; dotMuted: string; badge: string; ring: string }> = {
  primary: { label: "인디고", dot: "bg-primary", dotMuted: "bg-primary-200", badge: "bg-primary-100 text-primary-800", ring: "ring-primary-300" },
  info: { label: "스카이", dot: "bg-info-500", dotMuted: "bg-info-200", badge: "bg-info-100 text-info-800", ring: "ring-info-300" },
  success: { label: "에메랄드", dot: "bg-success-500", dotMuted: "bg-success-200", badge: "bg-success-100 text-success-800", ring: "ring-success-300" },
  warning: { label: "앰버", dot: "bg-warning-500", dotMuted: "bg-warning-200", badge: "bg-warning-100 text-warning-800", ring: "ring-warning-300" },
  secondary: { label: "플럼", dot: "bg-secondary", dotMuted: "bg-secondary-200", badge: "bg-secondary-100 text-secondary-800", ring: "ring-secondary-300" },
  danger: { label: "코랄", dot: "bg-danger-500", dotMuted: "bg-danger-200", badge: "bg-danger-100 text-danger-800", ring: "ring-danger-300" },
};

export interface ServerProfile {
  id: string;
  name: string;
  url: string; // "" for the default same-origin profile; normalized origin/base URL for remote profiles
  color: ProfileColor;
  token: string;
  login?: string;
  meta?: ServerMeta;
  metaLegacy?: boolean;
  isDefault?: boolean;
}

export interface ApiClientConfig {
  baseUrl: string;
  token: string;
}

export interface ProfileStorageAdapter {
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
  removeItem?(key: string): void;
}

/** @testonly */
export const DEFAULT_PROFILE_ID = "default";
/** @testonly */
export const PROFILES_STORAGE_KEY = "tp.profiles.v1";
/** @testonly */
export const ACTIVE_PROFILE_STORAGE_KEY = "tp.profiles.active";

const DEFAULT_PROFILE_BASE: ServerProfile = {
  id: DEFAULT_PROFILE_ID,
  name: "현재 서버",
  url: "",
  color: "primary",
  token: "",
  isDefault: true,
};

function isProfileColor(value: unknown): value is ProfileColor {
  return typeof value === "string" && (PROFILE_COLORS as readonly string[]).includes(value);
}

/** Validate and normalize a remote server URL (http/https origin + optional non-trailing-slash path). */
export function normalizeProfileUrl(raw: string): string {
  const trimmed = raw.trim();
  if (!trimmed) {
    throw new Error("서버 주소를 입력하세요.");
  }
  let parsed: URL;
  try {
    parsed = new URL(trimmed);
  } catch {
    throw new Error("올바른 URL 형식이 아니에요 (예: https://tp.example.com 또는 http://127.0.0.1:43032).");
  }
  if (parsed.protocol !== "http:" && parsed.protocol !== "https:") {
    throw new Error("http:// 또는 https:// 주소만 사용할 수 있어요.");
  }
  if (parsed.username || parsed.password) {
    throw new Error("URL에 사용자 이름이나 비밀번호를 넣지 마세요.");
  }
  const path = parsed.pathname.replace(/\/+$/, "");
  return `${parsed.origin}${path === "/" ? "" : path}`;
}

/** Return true only when rawUrl normalizes to the exact same server URL as normalizedTarget. */
export function isSameProfileUrl(rawUrl: string, normalizedTarget: string): boolean {
  if (!normalizedTarget) return false;
  try {
    return normalizeProfileUrl(rawUrl) === normalizedTarget;
  } catch {
    return false;
  }
}

/** Human-readable host label for profile badges and switchers. */
export function formatProfileHost(url: string): string {
  if (!url) {
    if (typeof location !== "undefined" && location.host) return location.host;
    return "현재 오리진";
  }
  try {
    return new URL(url).host;
  } catch {
    return url;
  }
}

/** Human-readable display name for a server profile (prefers /api/meta name for the default profile). */
export function profileDisplayName(profile: ServerProfile): string {
  if (profile.isDefault) {
    return profile.meta?.name?.trim() || profile.name;
  }
  return profile.name;
}

/** Scope browser localStorage keys per profile while keeping default profile keys unchanged. */
export function profileScopeKey(profileId: string, baseKey: string): string {
  return profileId === DEFAULT_PROFILE_ID ? baseKey : `tp.profile.${profileId}.${baseKey}`;
}

function getStorage(): ProfileStorageAdapter | null {
  if (customStorage) return customStorage;
  if (typeof localStorage === "undefined") return null;
  return localStorage;
}

function readStorage(key: string): string | null {
  try {
    return getStorage()?.getItem(key) ?? null;
  } catch {
    return null;
  }
}

function writeStorage(key: string, value: string): void {
  try {
    const storage = getStorage();
    if (storage && typeof storage.setItem === "function") {
      storage.setItem(key, value);
    }
  } catch {
    // Ignore read-only/minimal test shims or quota limits.
  }
}

function normalizeServerMeta(raw: unknown): ServerMeta | undefined {
  if (!raw || typeof raw !== "object") return undefined;
  const obj = raw as Record<string, unknown>;
  if (typeof obj.name !== "string") return undefined;
  const capabilities = Array.isArray(obj.capabilities)
    ? obj.capabilities.filter((c): c is ServerCapability => typeof c === "string")
    : [];
  return {
    name: obj.name,
    version: typeof obj.version === "string" ? obj.version : "",
    api_version: typeof obj.api_version === "number" ? obj.api_version : 0,
    mode: typeof obj.mode === "string" ? obj.mode : "host",
    capabilities,
  };
}

function sanitizeStoredProfile(raw: unknown): ServerProfile | null {
  if (!raw || typeof raw !== "object") return null;
  const obj = raw as Record<string, unknown>;
  const id = typeof obj.id === "string" ? obj.id.trim() : "";
  if (!id || id === DEFAULT_PROFILE_ID) return null;
  let url = "";
  try {
    url = normalizeProfileUrl(typeof obj.url === "string" ? obj.url : "");
  } catch {
    return null;
  }
  const name = typeof obj.name === "string" && obj.name.trim() ? obj.name.trim() : formatProfileHost(url);
  const parsedMeta = normalizeServerMeta(obj.meta);
  const metaLegacy = !parsedMeta && obj.metaLegacy === true;
  return {
    id,
    name,
    url,
    color: isProfileColor(obj.color) ? obj.color : "info",
    token: typeof obj.token === "string" ? obj.token : "",
    ...(typeof obj.login === "string" && obj.login ? { login: obj.login } : {}),
    ...(parsedMeta ? { meta: parsedMeta } : {}),
    ...(metaLegacy ? { metaLegacy: true } : {}),
  };
}

let customStorage: ProfileStorageAdapter | null = null;
let defaultMeta: ServerMeta | undefined;
let defaultMetaLegacy = false;
let cachedProfiles: ServerProfile[] | null = null;
let cachedActiveId: string | null = null;
const listeners = new Set<() => void>();

function loadRemoteProfiles(): ServerProfile[] {
  const raw = readStorage(PROFILES_STORAGE_KEY);
  if (!raw) return [];
  try {
    const parsed = JSON.parse(raw);
    if (!Array.isArray(parsed)) return [];
    const seen = new Set<string>();
    const out: ServerProfile[] = [];
    for (const entry of parsed) {
      const clean = sanitizeStoredProfile(entry);
      if (clean && !seen.has(clean.id)) {
        seen.add(clean.id);
        out.push(clean);
      }
    }
    return out;
  } catch {
    return [];
  }
}

function buildDefaultProfileEntry(): ServerProfile {
  if (defaultMeta) {
    return { ...DEFAULT_PROFILE_BASE, meta: defaultMeta };
  }
  if (defaultMetaLegacy) {
    return { ...DEFAULT_PROFILE_BASE, metaLegacy: true };
  }
  return DEFAULT_PROFILE_BASE;
}

function buildSnapshot(): ServerProfile[] {
  return [buildDefaultProfileEntry(), ...loadRemoteProfiles()];
}

function ensureSnapshot(): ServerProfile[] {
  if (!cachedProfiles) {
    cachedProfiles = buildSnapshot();
  }
  if (cachedActiveId === null) {
    const storedActive = readStorage(ACTIVE_PROFILE_STORAGE_KEY);
    cachedActiveId = storedActive && cachedProfiles.some((p) => p.id === storedActive)
      ? storedActive
      : DEFAULT_PROFILE_ID;
  }
  return cachedProfiles;
}

function persistRemoteProfiles(remotes: ServerProfile[]): void {
  const serializable = remotes.map((p) => ({
    id: p.id,
    name: p.name,
    url: p.url,
    color: p.color,
    token: p.token,
    ...(p.login ? { login: p.login } : {}),
    ...(p.meta ? { meta: p.meta } : {}),
    ...(p.metaLegacy && !p.meta ? { metaLegacy: true } : {}),
  }));
  writeStorage(PROFILES_STORAGE_KEY, JSON.stringify(serializable));
}

function commit(remotes: ServerProfile[], nextActiveId?: string): void {
  persistRemoteProfiles(remotes);
  cachedProfiles = [buildDefaultProfileEntry(), ...remotes];
  const candidate = nextActiveId ?? cachedActiveId ?? DEFAULT_PROFILE_ID;
  cachedActiveId = cachedProfiles.some((p) => p.id === candidate) ? candidate : DEFAULT_PROFILE_ID;
  writeStorage(ACTIVE_PROFILE_STORAGE_KEY, cachedActiveId);
  for (const listener of listeners) listener();
}

function generateProfileId(): string {
  if (typeof crypto !== "undefined" && typeof crypto.randomUUID === "function") {
    return `srv-${crypto.randomUUID().slice(0, 8)}`;
  }
  return `srv-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 6)}`;
}

/** Return all profiles with the default same-origin profile first.
 * @testonly */
export function getProfiles(): ServerProfile[] {
  return ensureSnapshot();
}

/** Return the currently selected profile. */
export function getActiveProfile(): ServerProfile {
  const profiles = ensureSnapshot();
  return profiles.find((p) => p.id === cachedActiveId) ?? profiles[0] ?? DEFAULT_PROFILE_BASE;
}

/** Return the API client config for the active profile. */
export function getActiveClientConfig(): ApiClientConfig {
  const active = getActiveProfile();
  return { baseUrl: active.url, token: active.token };
}

/** Switch the active backend profile by ID (unknown IDs fall back to default). */
export function setActiveProfile(id: string): ServerProfile {
  const profiles = ensureSnapshot();
  const target = profiles.find((p) => p.id === id) ?? profiles[0] ?? DEFAULT_PROFILE_BASE;
  if (cachedActiveId !== target.id) {
    cachedActiveId = target.id;
    writeStorage(ACTIVE_PROFILE_STORAGE_KEY, target.id);
    for (const listener of listeners) listener();
  }
  return target;
}

export interface UpsertRemoteProfileInput {
  id?: string;
  name: string;
  url: string;
  color: ProfileColor;
  token?: string;
  login?: string;
  meta?: ServerMeta;
  metaLegacy?: boolean;
}

/** Create or update a remote server profile and persist it to localStorage. */
export function upsertRemoteProfile(input: UpsertRemoteProfileInput): ServerProfile {
  const url = normalizeProfileUrl(input.url);
  const current = ensureSnapshot().filter((p) => !p.isDefault);
  const existing = input.id ? current.find((p) => p.id === input.id) : undefined;
  const id = existing?.id ?? (input.id && input.id !== DEFAULT_PROFILE_ID ? input.id : generateProfileId());
  const urlChanged = Boolean(existing && existing.url !== url);
  const nextToken = input.token !== undefined ? input.token : urlChanged ? "" : existing?.token ?? "";
  const nextLogin = input.login !== undefined ? input.login : urlChanged ? "" : existing?.login ?? "";
  const nextMeta = input.meta !== undefined ? input.meta : urlChanged ? undefined : existing?.meta;
  const nextMetaLegacy =
    input.meta !== undefined
      ? false
      : input.metaLegacy !== undefined
        ? Boolean(input.metaLegacy)
        : urlChanged
          ? false
          : Boolean(existing?.metaLegacy);
  const next: ServerProfile = {
    id,
    name: input.name.trim() || nextMeta?.name || formatProfileHost(url),
    url,
    color: isProfileColor(input.color) ? input.color : "info",
    token: nextToken,
    ...(nextLogin ? { login: nextLogin } : {}),
    ...(nextMeta !== undefined ? { meta: nextMeta } : {}),
    ...(nextMetaLegacy && nextMeta === undefined ? { metaLegacy: true } : {}),
  };
  const remotes = existing
    ? current.map((p) => (p.id === id ? next : p))
    : [...current, next];
  commit(remotes);
  return next;
}

function sameServerMeta(a: ServerMeta | undefined, b: ServerMeta | undefined): boolean {
  if (!a && !b) return true;
  if (!a || !b) return false;
  return (
    a.name === b.name &&
    a.version === b.version &&
    a.api_version === b.api_version &&
    a.mode === b.mode &&
    a.capabilities.join(",") === b.capabilities.join(",")
  );
}

/** Cache or clear fetched /api/meta (or mark /api/meta 404 legacy) on either the default or a remote profile. */
export function updateProfileMeta(
  id: string,
  meta: ServerMeta | undefined,
  opts?: { legacy?: boolean },
): void {
  const nextLegacy = !meta && Boolean(opts?.legacy);
  if (id === DEFAULT_PROFILE_ID) {
    if (sameServerMeta(defaultMeta, meta) && defaultMetaLegacy === nextLegacy) {
      return;
    }
    defaultMeta = meta;
    defaultMetaLegacy = nextLegacy;
    const remotes = ensureSnapshot().filter((p) => !p.isDefault);
    cachedProfiles = [buildDefaultProfileEntry(), ...remotes];
    for (const listener of listeners) listener();
    return;
  }
  const remotes = ensureSnapshot().filter((p) => !p.isDefault);
  let changed = false;
  const next = remotes.map((p) => {
    if (p.id !== id) return p;
    if (sameServerMeta(p.meta, meta) && Boolean(p.metaLegacy) === nextLegacy) {
      return p;
    }
    changed = true;
    const copy = { ...p };
    if (meta) {
      copy.meta = meta;
      delete copy.metaLegacy;
    } else {
      delete copy.meta;
      if (nextLegacy) copy.metaLegacy = true;
      else delete copy.metaLegacy;
    }
    return copy;
  });
  if (changed) commit(next);
}

/** Update stored Bearer token and login username for a remote profile. */
export function updateProfileAuth(id: string, auth: { token: string; login?: string }): void {
  if (id === DEFAULT_PROFILE_ID) return;
  const remotes = ensureSnapshot().filter((p) => !p.isDefault);
  let changed = false;
  const next = remotes.map((p) => {
    if (p.id !== id) return p;
    const nextLogin = auth.login || undefined;
    if (p.token === auth.token && p.login === nextLogin) return p;
    changed = true;
    const updated: ServerProfile = {
      ...p,
      token: auth.token,
    };
    if (nextLogin) updated.login = nextLogin;
    else delete updated.login;
    return updated;
  });
  if (changed) commit(next);
}

/** Delete a remote profile (default profile cannot be deleted). Falls back to default if active was deleted. */
export function deleteRemoteProfile(id: string): boolean {
  if (id === DEFAULT_PROFILE_ID) return false;
  const remotes = ensureSnapshot().filter((p) => !p.isDefault);
  const next = remotes.filter((p) => p.id !== id);
  if (next.length === remotes.length) return false;
  const nextActive = cachedActiveId === id ? DEFAULT_PROFILE_ID : cachedActiveId ?? DEFAULT_PROFILE_ID;
  commit(next, nextActive);
  return true;
}

function subscribeProfiles(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

export function useProfiles(): ServerProfile[] {
  return useSyncExternalStore(subscribeProfiles, getProfiles, getProfiles);
}

export function useActiveProfile(): ServerProfile {
  return useSyncExternalStore(subscribeProfiles, getActiveProfile, getActiveProfile);
}

/** Replace storage backend in tests and reset in-memory cache.
 * @testonly */
export function configureProfileStorageForTest(storage: ProfileStorageAdapter | null): void {
  customStorage = storage;
  defaultMeta = undefined;
  defaultMetaLegacy = false;
  cachedProfiles = null;
  cachedActiveId = null;
  for (const listener of listeners) listener();
}
