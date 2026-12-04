import type { Status } from "../../lib";
import type {
  Project, Routine, RoutineNotifyMode, RoutineRunStatus, RoutineRunTrigger,
  RoutineScheduleKind, RoutineScheduleSpec,
} from "../../types";

export const SCHEDULE_KIND_LABELS: Record<RoutineScheduleKind, string> = {
  interval: "주기 반복",
  daily: "매일",
  weekly: "요일 지정",
  cron: "Cron",
};

export const WEEKDAY_LABELS = ["일", "월", "화", "수", "목", "금", "토"] as const;

export const NOTIFY_MODE_INFO: Record<RoutineNotifyMode, { label: string; description: string; status: Status }> = {
  always: { label: "항상 알림", description: "실행이 끝날 때마다 수신함·브라우저 알림을 보냅니다.", status: "info" },
  on_change: { label: "변경 시 알림", description: "정상 실행 중 이상·변경이 보고된 경우에만 알립니다 ([NO_ALERT] 제외).", status: "success" },
  on_error: { label: "오류 시 알림", description: "실패하거나 시간 초과될 때만 알립니다.", status: "warning" },
  never: { label: "알림 없음", description: "수신함 알림을 보내지 않고 실행 이력에만 남깁니다.", status: "draft" },
};

export const RUN_STATUS_INFO: Record<RoutineRunStatus, { label: string; status: Status }> = {
  running: { label: "실행 중", status: "info" },
  completed: { label: "완료", status: "success" },
  failed: { label: "실패", status: "danger" },
  timeout: { label: "시간 초과", status: "warning" },
  stopped: { label: "중지", status: "draft" },
};

export const TRIGGER_LABELS: Record<RoutineRunTrigger, string> = {
  schedule: "정기 실행",
  manual: "수동 실행",
};

const pad2 = (n: number) => String(n).padStart(2, "0");

export function formatSchedule(kind: RoutineScheduleKind, spec: RoutineScheduleSpec, timezone?: string): string {
  const tzSuffix = timezone && timezone !== "Asia/Seoul" ? ` (${timezone})` : "";
  if (kind === "interval") {
    const mins = (spec as { every_min?: number }).every_min ?? 0;
    if (mins > 0 && mins % 1440 === 0) return `${mins / 1440}일마다${tzSuffix}`;
    if (mins > 0 && mins % 60 === 0) return `${mins / 60}시간마다${tzSuffix}`;
    return `${mins}분마다${tzSuffix}`;
  }
  if (kind === "daily") {
    const { hour = 0, minute = 0 } = spec as { hour?: number; minute?: number };
    return `매일 ${pad2(hour)}:${pad2(minute)}${tzSuffix}`;
  }
  if (kind === "weekly") {
    const { days = [], hour = 0, minute = 0 } = spec as { days?: number[]; hour?: number; minute?: number };
    const sorted = [...new Set(days)].filter((d) => d >= 0 && d <= 6).sort((a, b) => a - b);
    const key = sorted.join(",");
    let dayText = sorted.map((d) => WEEKDAY_LABELS[d]).join("·");
    if (key === "1,2,3,4,5") dayText = "평일";
    else if (key === "0,6") dayText = "주말";
    else if (key === "0,1,2,3,4,5,6") dayText = "매일";
    else dayText = `매주 ${dayText}`;
    return `${dayText} ${pad2(hour)}:${pad2(minute)}${tzSuffix}`;
  }
  const expr = (spec as { expr?: string }).expr ?? "";
  return `Cron · ${expr}${tzSuffix}`;
}

export function formatDuration(seconds: number | null | undefined, startedAt?: string | null, running?: boolean): string {
  let totalSec = seconds;
  if (totalSec == null && running && startedAt) {
    const startedMs = Date.parse(startedAt);
    if (!Number.isNaN(startedMs)) {
      totalSec = Math.max(0, (Date.now() - startedMs) / 1000);
    }
  }
  if (totalSec == null || Number.isNaN(totalSec)) return "-";
  const rounded = Math.max(0, Math.round(totalSec));
  if (rounded < 60) return `${rounded}초`;
  const mins = Math.floor(rounded / 60);
  const secs = rounded % 60;
  if (mins < 60) return secs ? `${mins}분 ${secs}초` : `${mins}분`;
  const hours = Math.floor(mins / 60);
  const remMins = mins % 60;
  return remMins ? `${hours}시간 ${remMins}분` : `${hours}시간`;
}

export function formatDateTime(iso: string | null | undefined): string {
  if (!iso) return "-";
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso;
  return d.toLocaleString("ko-KR", {
    month: "2-digit",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
    hour12: false,
  });
}

export function formatNextRun(iso: string | null | undefined, enabled: boolean): string {
  if (!enabled) return "비활성화됨";
  if (!iso) return "-";
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso;
  const diffMin = Math.round((d.getTime() - Date.now()) / 60_000);
  const abs = formatDateTime(iso);
  if (diffMin <= 0) return `${abs} (곧 실행)`;
  if (diffMin < 60) return `${abs} (${diffMin}분 뒤)`;
  const diffHour = Math.round(diffMin / 60);
  if (diffHour < 24) return `${abs} (${diffHour}시간 뒤)`;
  return abs;
}

export function formatTokens(n: number | null | undefined): string {
  if (n == null || Number.isNaN(n)) return "-";
  return n.toLocaleString("ko-KR");
}

export function routineTargetLabel(routine: Pick<Routine, "project_id" | "repo">, projects: Project[] | null): string {
  const projName = routine.project_id
    ? (projects?.find((p) => p.id === routine.project_id)?.name ?? routine.project_id)
    : null;
  if (projName && routine.repo) return `${projName} · ${routine.repo}`;
  if (projName) return projName;
  if (routine.repo) return routine.repo;
  return "공용 작업공간";
}
