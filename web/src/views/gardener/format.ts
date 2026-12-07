import { projectHref, projectOfRepo } from "../../app/navigation";
import type { Status } from "../../lib";
import type {
  GardenInterval,
  GardenMode,
  GardenerProposalStatus,
  GardenerRunStatus,
  GardenerRunTrigger,
  Project,
  RepoConf,
  RepoGardenConf,
  ReviewFindingStatus,
} from "../../types";

export const GARDEN_MODE_INFO: Record<GardenMode, { label: string; badge: Status; short: string }> = {
  propose: { label: "제안 승인 후 발행", badge: "info", short: "승인 후 발행" },
  auto_ticket: { label: "자동 티켓 발행", badge: "success", short: "자동 발행" },
};

export const GARDEN_INTERVAL_LABELS: Record<GardenInterval, string> = {
  daily: "매일",
  weekly: "매주",
  biweekly: "격주",
  monthly: "매월",
};

export const GARDENER_RUN_STATUS_INFO: Record<GardenerRunStatus, { label: string; status: Status }> = {
  running: { label: "실행 중", status: "info" },
  proposed: { label: "제안 생성", status: "warning" },
  created: { label: "티켓 발행", status: "success" },
  noop: { label: "반복 실수 없음", status: "draft" },
  skipped: { label: "건너뜀", status: "draft" },
  failed: { label: "실패", status: "danger" },
};

export const GARDENER_PROPOSAL_STATUS_INFO: Record<GardenerProposalStatus, { label: string; status: Status }> = {
  pending: { label: "승인 대기", status: "warning" },
  approved: { label: "티켓 발행됨", status: "success" },
  dismissed: { label: "기각됨", status: "draft" },
};

export const FINDING_STATUS_INFO: Record<ReviewFindingStatus, { label: string; status: Status }> = {
  open: { label: "열림", status: "warning" },
  encoded: { label: "강제됨", status: "success" },
  wontfix: { label: "무시", status: "draft" },
};

export const FINDING_CATEGORY_LABELS: Record<string, string> = {
  "type-safety": "타입 안전성",
  "dead-code": "불필요 코드",
  "test-missing": "테스트 누락",
  boundary: "경계/검증",
  naming: "네이밍",
  comment: "주석",
  security: "보안",
  other: "기타",
};

export const DEFAULT_REPO_GARDEN_CONF: RepoGardenConf = {
  enabled: false,
  mode: "propose",
  interval: "weekly",
  max_prs: 1,
  min_occurrences: 2,
  min_merged_prs: 1,
  scope: ["findings", "checks", "reverts"],
  prose_audit: false,
};

export function normalizeRepoGarden(g: Partial<RepoGardenConf> | null | undefined): RepoGardenConf {
  return {
    enabled: g?.enabled ?? DEFAULT_REPO_GARDEN_CONF.enabled,
    mode: g?.mode ?? DEFAULT_REPO_GARDEN_CONF.mode,
    interval: g?.interval ?? DEFAULT_REPO_GARDEN_CONF.interval,
    max_prs: g && g.max_prs !== undefined && g.max_prs !== null ? g.max_prs : DEFAULT_REPO_GARDEN_CONF.max_prs,
    min_occurrences: g && g.min_occurrences !== undefined && g.min_occurrences !== null
      ? g.min_occurrences
      : DEFAULT_REPO_GARDEN_CONF.min_occurrences,
    min_merged_prs: g && g.min_merged_prs !== undefined && g.min_merged_prs !== null
      ? g.min_merged_prs
      : DEFAULT_REPO_GARDEN_CONF.min_merged_prs,
    scope: Array.isArray(g?.scope) && g.scope.length ? [...g.scope] : [...DEFAULT_REPO_GARDEN_CONF.scope],
    prose_audit: g?.prose_audit ?? DEFAULT_REPO_GARDEN_CONF.prose_audit,
  };
}

/**
 * Build a full `repo.<name>` payload for POST /api/config without dropping existing repo fields or overwriting project links.
 */
export function buildRepoGardenPatch(repoConf: RepoConf, patch: Partial<RepoGardenConf>) {
  const { links: _links, depends_on, garden, ...rest } = repoConf;
  return {
    ...rest,
    depends_on: depends_on ?? null,
    garden: {
      ...normalizeRepoGarden(garden),
      ...patch,
    },
  };
}

export function formatTrigger(trigger: GardenerRunTrigger | string): string {
  return trigger === "manual" ? "수동" : "정기";
}

export function formatDuration(seconds: number | null): string {
  if (seconds === null || seconds === undefined || Number.isNaN(seconds)) return "-";
  const total = Math.max(0, Math.round(seconds));
  if (total < 60) return `${total}초`;
  const mins = Math.floor(total / 60);
  const secs = total % 60;
  if (mins < 60) return secs ? `${mins}분 ${secs}초` : `${mins}분`;
  const hrs = Math.floor(mins / 60);
  const remMins = mins % 60;
  return remMins ? `${hrs}시간 ${remMins}분` : `${hrs}시간`;
}

export function formatTarget(path: string, symbol: string): string {
  const cleanPath = path.trim();
  const cleanSymbol = symbol.trim();
  if (cleanPath && cleanSymbol) return `${cleanPath} · ${cleanSymbol}`;
  return cleanPath || cleanSymbol || "-";
}

export function prLabel(prUrl: string): string {
  const match = prUrl.match(/\/pull\/(\d+)/);
  if (match) return `#${match[1]}`;
  return prUrl;
}

export function repoSettingsHref(repo: string, projects: Project[] | null): string {
  const proj = projects ? projectOfRepo(projects, repo) : undefined;
  return proj ? projectHref(proj.id, "settings", repo, "garden") : "#settings/garden";
}

export function formatDateTime(iso: string | null | undefined): string {
  if (!iso) return "-";
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return iso;
  return date.toLocaleString("ko-KR", {
    month: "2-digit",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit",
    hour12: false,
  });
}
