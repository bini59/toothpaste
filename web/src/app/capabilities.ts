import type { ServerCapability, ServerMeta } from "./profiles";

const REMOTE_REQUIRED_CAPABILITIES = ["bearer_auth", "fetch_sse", "file_token"] as const;

const CAPABILITY_LABELS: Record<string, string> = {
  bearer_auth: "Bearer 인증",
  fetch_sse: "실시간 스트림(SSE)",
  file_token: "첨부 파일 토큰",
};

export interface CapabilityReport {
  supportsBearerAuth: boolean;
  supportsFetchSse: boolean;
  supportsFileToken: boolean;
  supportsWebPush: boolean;
  legacyServer: boolean;
  missingCapabilities: ServerCapability[];
  warningBanner: string | null;
}

function hasCapability(meta: ServerMeta, cap: ServerCapability): boolean {
  return meta.capabilities.includes(cap);
}

/** Evaluate whether a connected backend supports all remote PWA capabilities. */
export function evaluateServerCapabilities(
  meta: ServerMeta | null | undefined,
  opts: { isRemote: boolean; metaLegacy?: boolean },
): CapabilityReport {
  if (!opts.isRemote) {
    return {
      supportsBearerAuth: true,
      supportsFetchSse: true,
      supportsFileToken: true,
      supportsWebPush: true,
      legacyServer: false,
      missingCapabilities: [],
      warningBanner: null,
    };
  }

  if (opts.metaLegacy || !meta) {
    return {
      supportsBearerAuth: false,
      supportsFetchSse: false,
      supportsFileToken: false,
      supportsWebPush: false,
      legacyServer: true,
      missingCapabilities: [...REMOTE_REQUIRED_CAPABILITIES],
      warningBanner:
        "구버전 서버(/api/meta 미지원)에 연결돼 있어요. 실시간 스트림 대신 폴링으로 동작하며 원격 파일 열기 등 일부 기능이 제한될 수 있어요.",
    };
  }

  const missingCapabilities = REMOTE_REQUIRED_CAPABILITIES.filter((cap) => !hasCapability(meta, cap));
  const unsupportedApiVersion = typeof meta.api_version === "number" && meta.api_version !== 1;
  const legacyServer = missingCapabilities.length > 0 || unsupportedApiVersion;

  let warningBanner: string | null = null;
  if (missingCapabilities.length > 0) {
    const labels = missingCapabilities.map((c) => CAPABILITY_LABELS[c] ?? c).join(", ");
    warningBanner = `이 서버(${meta.version || "구버전"})는 원격 PWA 기능 일부(${labels})를 지원하지 않아 폴링 또는 대체 경로로 동작해요.`;
  } else if (unsupportedApiVersion) {
    warningBanner = `이 서버의 API 버전(v${meta.api_version})이 최신 PWA와 다를 수 있어요. 일부 기능이 제한될 수 있어요.`;
  }

  return {
    supportsBearerAuth: hasCapability(meta, "bearer_auth"),
    supportsFetchSse: hasCapability(meta, "fetch_sse"),
    supportsFileToken: hasCapability(meta, "file_token"),
    supportsWebPush: hasCapability(meta, "web_push"),
    legacyServer,
    missingCapabilities,
    warningBanner,
  };
}
