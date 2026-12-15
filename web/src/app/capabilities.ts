import type { ProfileStorageAdapter, ServerCapability, ServerMeta } from "./profiles";

const EXPECTED_API_VERSION = 1;
const APP_VERSION: string = typeof __TP_APP_VERSION__ === "string" ? __TP_APP_VERSION__ : "";
const REQUIRED_CAPABILITIES = ["bearer_auth", "fetch_sse", "file_token"] as const;
const OPTIONAL_CAPABILITIES = ["web_push"] as const;
const COMPAT_BANNER_DISMISSED_STORAGE_KEY = "tp.compat.dismissed.v1";

/** @testonly */
export type CompatibilityStatus = "compatible" | "backend_outdated" | "frontend_outdated" | "meta_unavailable";

interface SemverParts {
  major: number;
  minor: number;
  patch: number;
}

interface CapabilityMetadata {
  key: ServerCapability;
  name: string;
  description: string;
  impact: string;
  affectedAreas: string[];
  requiredForRemote: boolean;
}

/** @testonly */
export interface RestrictedFeature extends CapabilityMetadata {
  required: boolean;
}

const CAPABILITY_CATALOG: Record<string, CapabilityMetadata> = {
  bearer_auth: {
    key: "bearer_auth",
    name: "원격 Bearer 인증",
    description: "원격 서버에 GitHub Device Flow 토큰(Authorization: Bearer)으로 안전하게 로그인합니다.",
    impact: "원격 서버 로그인 및 세션 유지가 제한되어 동일 오리진 쿠키 접속만 가능할 수 있습니다.",
    affectedAreas: ["원격 서버 로그인", "프로필 전환"],
    requiredForRemote: true,
  },
  fetch_sse: {
    key: "fetch_sse",
    name: "실시간 스트림 (fetch-SSE)",
    description: "Bearer 헤더를 포함한 fetch 기반 SSE 스트림으로 보드·수신함·채팅 진행 상태를 즉시 받습니다.",
    impact: "실시간 스트림 대신 주기적 폴링으로 자동 전환되어 화면 갱신과 채팅 응답 표시가 다소 느려질 수 있습니다.",
    affectedAreas: ["보드·수신함 실시간 갱신", "프로젝트 채팅 스트리밍"],
    requiredForRemote: true,
  },
  file_token: {
    key: "file_token",
    name: "원격 첨부 파일 토큰",
    description: "단기 일회성 파일 토큰을 발급받아 인증이 필요한 원격 첨부 파일을 새 탭에서 안전하게 엽니다.",
    impact: "새 탭으로 직접 열기 대신 브라우저 임시 Blob URL을 통해 다운로드·열기로 대체 동작합니다.",
    affectedAreas: ["채팅 첨부 파일", "이미지 뷰어 새 탭 열기"],
    requiredForRemote: true,
  },
  web_push: {
    key: "web_push",
    name: "백그라운드 웹 푸시 알림",
    description: "앱을 닫아 둔 상태에서도 서버가 보내는 웹 푸시 알림을 수신합니다.",
    impact: "백그라운드 푸시 구독이 비활성화되며, 앱이 열려 있을 때의 브라우저 알림만 동작합니다.",
    affectedAreas: ["설정 → 알림", "수신함 푸시 구독"],
    requiredForRemote: false,
  },
};

/** Parse semver or git-describe tag strings such as v0.5.22 or v0.5.22-382-g51bd454.
 * @testonly */
export function parseSemver(raw: string | null | undefined): SemverParts | null {
  if (!raw) return null;
  const trimmed = raw.trim();
  const match = /^v?(\d+)\.(\d+)\.(\d+)(?:[-+].*)?$/i.exec(trimmed);
  if (!match) return null;
  return {
    major: Number(match[1]),
    minor: Number(match[2]),
    patch: Number(match[3]),
  };
}

/** Compare two version strings numerically on major/minor/patch; returns null if either is unparseable.
 * @testonly */
export function compareVersions(a: string | null | undefined, b: string | null | undefined): -1 | 0 | 1 | null {
  const va = parseSemver(a);
  const vb = parseSemver(b);
  if (!va || !vb) return null;
  if (va.major !== vb.major) return va.major < vb.major ? -1 : 1;
  if (va.minor !== vb.minor) return va.minor < vb.minor ? -1 : 1;
  if (va.patch !== vb.patch) return va.patch < vb.patch ? -1 : 1;
  return 0;
}

/** Format a version string for UI display with a fallback label when empty. */
export function formatVersionLabel(version: string | null | undefined, fallback = "미확인"): string {
  const trimmed = version?.trim();
  return trimmed ? trimmed : fallback;
}

/** Map a capability key to human-readable Korean metadata. */
function describeCapability(key: ServerCapability): CapabilityMetadata {
  const known = CAPABILITY_CATALOG[key];
  if (known) return known;
  return {
    key,
    name: `신규 기능 (${key})`,
    description: `서버가 '${key}' 기능을 제공하지 않아 최신 앱 기능을 그대로 사용할 수 없습니다.`,
    impact: "해당 기능에 의존하는 최신 동작이 비활성화되거나 기본 동작으로 제한됩니다.",
    affectedAreas: ["최신 API 기능"],
    requiredForRemote: false,
  };
}

/** Map missing capability keys to deduplicated Korean restricted-feature entries (required items first).
 * @testonly */
export function mapMissingCapabilities(
  missingKeys: readonly ServerCapability[],
  requiredKeys: readonly ServerCapability[] = [],
): RestrictedFeature[] {
  const requiredSet = new Set<ServerCapability>(requiredKeys);
  const seen = new Set<ServerCapability>();
  const items: RestrictedFeature[] = [];
  for (const key of missingKeys) {
    if (seen.has(key)) continue;
    seen.add(key);
    const meta = describeCapability(key);
    items.push({
      ...meta,
      required: requiredSet.has(key),
    });
  }
  items.sort((a, b) => Number(b.required) - Number(a.required));
  return items;
}

export interface CapabilityReport {
  status: CompatibilityStatus;
  appVersion: string;
  serverVersion: string | null;
  expectedApiVersion: number;
  serverApiVersion: number | null;
  supportsBearerAuth: boolean;
  supportsFetchSse: boolean;
  supportsFileToken: boolean;
  supportsWebPush: boolean;
  legacyServer: boolean;
  hasWarning: boolean;
  missingRequiredCapabilities: ServerCapability[];
  missingOptionalCapabilities: ServerCapability[];
  missingCapabilities: ServerCapability[];
  restrictedFeatures: RestrictedFeature[];
  warningBanner: string | null;
  shortBadgeLabel: string | null;
  tooltip: string | null;
}

export interface EvaluateCapabilitiesOptions {
  isRemote: boolean;
  metaLegacy?: boolean;
  appVersion?: string;
  expectedApiVersion?: number;
  requiredCapabilities?: readonly ServerCapability[];
  optionalCapabilities?: readonly ServerCapability[];
}

function hasCapability(meta: ServerMeta, cap: ServerCapability): boolean {
  return Array.isArray(meta.capabilities) && meta.capabilities.includes(cap);
}

/** Evaluate version and capability compatibility between this PWA app and a connected backend. */
export function evaluateServerCapabilities(
  meta: ServerMeta | null | undefined,
  opts: EvaluateCapabilitiesOptions,
): CapabilityReport {
  const appVersion = (opts.appVersion ?? APP_VERSION).trim();
  const expectedApiVersion = opts.expectedApiVersion ?? EXPECTED_API_VERSION;
  const requiredCaps = opts.requiredCapabilities ?? (opts.isRemote ? REQUIRED_CAPABILITIES : []);
  const optionalCaps = opts.optionalCapabilities ?? OPTIONAL_CAPABILITIES;

  if (!meta || opts.metaLegacy) {
    if (!opts.isRemote && !opts.metaLegacy) {
      return {
        status: "compatible",
        appVersion,
        serverVersion: null,
        expectedApiVersion,
        serverApiVersion: null,
        supportsBearerAuth: true,
        supportsFetchSse: true,
        supportsFileToken: true,
        supportsWebPush: false,
        legacyServer: false,
        hasWarning: false,
        missingRequiredCapabilities: [],
        missingOptionalCapabilities: [],
        missingCapabilities: [],
        restrictedFeatures: [],
        warningBanner: null,
        shortBadgeLabel: null,
        tooltip: null,
      };
    }

    const missingRequired = [...requiredCaps];
    const missingOptional = [...optionalCaps];
    const missingAll = [...missingRequired, ...missingOptional];
    const restrictedFeatures = mapMissingCapabilities(missingAll, requiredCaps);
    const appLabel = formatVersionLabel(appVersion);
    const warningBanner = opts.isRemote
      ? "구버전 서버(/api/meta 미지원)에 연결돼 있어요. 실시간 스트림 대신 폴링으로 동작하며 원격 파일 열기 등 일부 기능이 제한될 수 있어요."
      : "구버전 서버(/api/meta 미지원)에 연결돼 있어요. 서버를 업데이트하면 버전 확인과 최신 원격 PWA 기능을 사용할 수 있어요.";

    return {
      status: "meta_unavailable",
      appVersion,
      serverVersion: null,
      expectedApiVersion,
      serverApiVersion: null,
      supportsBearerAuth: !opts.isRemote,
      supportsFetchSse: !opts.isRemote,
      supportsFileToken: !opts.isRemote,
      supportsWebPush: false,
      legacyServer: true,
      hasWarning: true,
      missingRequiredCapabilities: missingRequired,
      missingOptionalCapabilities: missingOptional,
      missingCapabilities: missingAll,
      restrictedFeatures,
      warningBanner,
      shortBadgeLabel: "/api/meta 없음",
      tooltip: `구버전 서버(/api/meta 미지원) · 앱 ${appLabel} · 일부 기능 제한`,
    };
  }

  const supportsBearerAuth = !opts.isRemote || hasCapability(meta, "bearer_auth");
  const supportsFetchSse = !opts.isRemote || hasCapability(meta, "fetch_sse");
  const supportsFileToken = !opts.isRemote || hasCapability(meta, "file_token");
  const supportsWebPush = hasCapability(meta, "web_push");

  const missingRequiredCapabilities = requiredCaps.filter((cap) => !hasCapability(meta, cap));
  const missingOptionalCapabilities = optionalCaps.filter((cap) => !hasCapability(meta, cap));
  const missingCapabilities = [...missingRequiredCapabilities, ...missingOptionalCapabilities];
  const restrictedFeatures = mapMissingCapabilities(missingCapabilities, requiredCaps);

  const serverVersion = meta.version?.trim() ? meta.version.trim() : null;
  const serverApiVersion = typeof meta.api_version === "number" ? meta.api_version : 0;
  const versionCmp = compareVersions(appVersion, serverVersion);

  let status: CompatibilityStatus = "compatible";
  if (serverApiVersion > expectedApiVersion) {
    status = "frontend_outdated";
  } else if (serverApiVersion < expectedApiVersion) {
    status = "backend_outdated";
  } else if (missingRequiredCapabilities.length > 0) {
    status = "backend_outdated";
  } else if (versionCmp !== null && versionCmp < 0) {
    status = "frontend_outdated";
  } else if (versionCmp !== null && versionCmp > 0) {
    status = "backend_outdated";
  }

  const appLabel = formatVersionLabel(appVersion);
  const serverLabel = formatVersionLabel(serverVersion, "구버전");
  let warningBanner: string | null = null;
  let shortBadgeLabel: string | null = null;
  let tooltip: string | null = null;

  if (status === "backend_outdated") {
    shortBadgeLabel = "구버전";
    if (missingRequiredCapabilities.length > 0) {
      const labels = missingRequiredCapabilities.map((c) => describeCapability(c).name).join(", ");
      warningBanner = `이 서버(${serverLabel})는 필수 기능 일부(${labels})를 지원하지 않아 폴링 또는 대체 경로로 동작해요. (앱 ${appLabel} vs 서버 ${serverLabel})`;
      tooltip = `구버전 서버 (${serverLabel} · 앱 ${appLabel}) · 제한 기능: ${labels}`;
    } else if (serverApiVersion < expectedApiVersion) {
      warningBanner = `이 서버의 API 버전(v${serverApiVersion})이 현재 앱(v${expectedApiVersion})보다 낮아요. 일부 기능이 제한될 수 있어요. (앱 ${appLabel} vs 서버 ${serverLabel})`;
      tooltip = `구버전 서버 API v${serverApiVersion} (앱 v${expectedApiVersion}) · 서버 업데이트 권장`;
    } else {
      warningBanner = `연결된 서버(${serverLabel})가 현재 앱(${appLabel})보다 구버전이에요. 서버를 업데이트하면 최신 기능을 안정적으로 쓸 수 있어요.`;
      tooltip = `구버전 서버 (${serverLabel} < 앱 ${appLabel}) · 서버 업데이트 권장`;
    }
  } else if (status === "frontend_outdated") {
    shortBadgeLabel = "앱 업데이트";
    if (serverApiVersion > expectedApiVersion) {
      warningBanner = `연결된 서버 API(v${serverApiVersion})가 현재 PWA 앱(v${expectedApiVersion})보다 최신이에요. 앱 새 버전을 적용해 새로고침하세요. (앱 ${appLabel} → 서버 ${serverLabel})`;
      tooltip = `서버가 더 최신 (API v${serverApiVersion} > 앱 v${expectedApiVersion}) · 앱 업데이트 필요`;
    } else {
      warningBanner = `연결된 서버(${serverLabel})가 현재 PWA 앱(${appLabel})보다 최신이에요. 앱 새 버전을 적용해 새로고침하세요.`;
      tooltip = `서버가 더 최신 (${serverLabel} > 앱 ${appLabel}) · 앱 업데이트 필요`;
    }
  }

  return {
    status,
    appVersion,
    serverVersion,
    expectedApiVersion,
    serverApiVersion,
    supportsBearerAuth,
    supportsFetchSse,
    supportsFileToken,
    supportsWebPush,
    legacyServer: status === "backend_outdated",
    hasWarning: status !== "compatible",
    missingRequiredCapabilities,
    missingOptionalCapabilities,
    missingCapabilities,
    restrictedFeatures,
    warningBanner,
    shortBadgeLabel,
    tooltip,
  };
}

const MAX_DISMISSED_KEYS = 50;

function resolveStorage(storage?: ProfileStorageAdapter | null): ProfileStorageAdapter | null {
  if (storage !== undefined) return storage;
  if (typeof localStorage === "undefined") return null;
  return localStorage;
}

function readDismissedMap(storage: ProfileStorageAdapter | null): Record<string, number> {
  if (!storage) return {};
  try {
    const raw = storage.getItem(COMPAT_BANNER_DISMISSED_STORAGE_KEY);
    if (!raw) return {};
    const parsed = JSON.parse(raw);
    if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) return {};
    const out: Record<string, number> = {};
    for (const [k, v] of Object.entries(parsed)) {
      if (typeof v === "number" && Number.isFinite(v)) out[k] = v;
    }
    return out;
  } catch {
    return {};
  }
}

/** Build a persistence key scoped to profile ID + compatibility status + app/server versions. */
export function buildCompatibilityDismissKey(profileId: string, report: CapabilityReport): string | null {
  if (!report.hasWarning) return null;
  return [
    profileId,
    report.status,
    `app:${report.appVersion || "unknown"}`,
    `srv:${report.serverVersion || "unknown"}`,
    `api:${report.serverApiVersion ?? "none"}`,
    `req:${report.missingRequiredCapabilities.join(",")}`,
  ].join("|");
}

/** Return true if the user previously dismissed this exact profile+version warning banner. */
export function isBannerDismissed(
  key: string | null,
  storage?: ProfileStorageAdapter | null,
): boolean {
  if (!key) return false;
  const map = readDismissedMap(resolveStorage(storage));
  return Object.hasOwn(map, key);
}

/** Persist dismissal of a profile+version warning banner; any version change generates a fresh key. */
export function dismissCompatibilityBanner(
  key: string,
  storage?: ProfileStorageAdapter | null,
): void {
  const target = resolveStorage(storage);
  if (!target || !key) return;
  const map = readDismissedMap(target);
  map[key] = Date.now();
  const entries = Object.entries(map).sort((a, b) => b[1] - a[1]).slice(0, MAX_DISMISSED_KEYS);
  try {
    target.setItem(COMPAT_BANNER_DISMISSED_STORAGE_KEY, JSON.stringify(Object.fromEntries(entries)));
  } catch {
    // Ignore quota or read-only storage errors
  }
}

/** Clear all stored banner dismissals (test helper).
 * @testonly */
export function clearDismissedCompatibilityBanners(storage?: ProfileStorageAdapter | null): void {
  const target = resolveStorage(storage);
  if (!target) return;
  try {
    if (typeof target.removeItem === "function") {
      target.removeItem(COMPAT_BANNER_DISMISSED_STORAGE_KEY);
    } else {
      target.setItem(COMPAT_BANNER_DISMISSED_STORAGE_KEY, "{}");
    }
  } catch {
    // Ignore read-only storage errors
  }
}
