import type {
  AgentConf,
  Routine,
  RoutineBuilderChat,
  RoutineDraft,
  RoutineNotifyMode,
  RoutineScheduleKind,
  RoutineScheduleSpec,
} from "../../types";
import { formatSchedule, WEEKDAY_LABELS } from "./format";

export type IntervalUnit = "min" | "hour";

export interface ScheduleFormState {
  kind: RoutineScheduleKind;
  intervalValue: string;
  intervalUnit: IntervalUnit;
  time: string;
  days: number[];
  cronExpr: string;
  timezone: string;
}

export interface RoutineDraftFormState {
  name: string;
  description: string;
  enabled: boolean;
  schedule: ScheduleFormState;
  projectId: string;
  repo: string;
  notifyMode: RoutineNotifyMode;
  timeoutMin: string;
  agentTool: string;
  agentModel: string;
  agentEffort: string;
  agentUltracode: boolean;
  prompt: string;
}

export type DraftFieldKey =
  | "name"
  | "description"
  | "enabled"
  | "schedule"
  | "project"
  | "repo"
  | "notifyMode"
  | "timeoutMin"
  | "agent"
  | "prompt";

export const DRAFT_FIELD_LABELS: Record<DraftFieldKey, string> = {
  name: "이름",
  description: "설명",
  enabled: "활성화",
  schedule: "실행 스케줄",
  project: "연결 프로젝트",
  repo: "연결 레포",
  notifyMode: "알림 정책",
  timeoutMin: "제한 시간",
  agent: "에이전트 설정",
  prompt: "실행 프롬프트",
};

export const SCHEDULE_PRESET_LABELS: Record<RoutineScheduleKind, string> = {
  interval: "N분/시간마다",
  daily: "매일",
  weekly: "매주 요일 선택",
  cron: "Cron 직접 입력",
};

export const AGENT_TOOLS = ["codex", "claude", "agy"] as const;

export const AGENT_EFFORTS_BY_TOOL: Record<string, readonly string[]> = {
  codex: ["low", "medium", "high", "xhigh", "max", "ultra"],
  claude: ["low", "medium", "high", "xhigh", "max"],
  agy: ["low", "medium", "high", "xhigh", "max"],
};

export const BUILDER_CREATE_EXAMPLES = [
  "매일 아침 9시에 열려 있는 PR 상태를 요약해서 알려줘",
  "매시간 배포 상태를 확인하고 오류 있을 때만 알림 보내줘",
  "평일 오후 6시에 오늘 머지된 PR과 남은 작업을 정리해 줘",
  "매주 월요일 오전 10시에 3일 이상 멈춘 티켓이 있으면 알려줘",
] as const;

export const BUILDER_EDIT_EXAMPLES = [
  "실행 주기를 평일 오전 9시로 바꿔줘",
  "오류나 변경 사항이 있을 때만 알림을 보내도록 바꿔줘",
  "프롬프트에 간결한 체크리스트 요약 형식을 추가해 줘",
] as const;

const MAX_INTERVAL_MIN = 525_600;
const MAX_NAME_LEN = 120;
const MAX_DESC_LEN = 2000;
const MAX_PROMPT_LEN = 32_000;
const VALID_NOTIFY_MODES = new Set<RoutineNotifyMode>(["always", "on_error", "on_change", "never"]);
const VALID_SCHEDULE_KINDS = new Set<RoutineScheduleKind>(["interval", "daily", "weekly", "cron"]);
const VALID_AGENT_TOOLS = new Set<string>(AGENT_TOOLS);
const MODEL_NAME_RE = /^[A-Za-z0-9._:/[\]-]+$/;
const CRON_FIELD_RE = /^[\d*,/-]+$/;
const DRAFT_FENCE_RE = /^[ \t]*(`{3,}|~{3,})[ \t]*routine-draft[ \t]*\r?\n([\s\S]*?)^[ \t]*\1[ \t]*\r?$/gim;

const pad2 = (n: number) => String(n).padStart(2, "0");

/** @testonly */
export function defaultScheduleForm(): ScheduleFormState {
  return {
    kind: "daily",
    intervalValue: "1",
    intervalUnit: "hour",
    time: "09:00",
    days: [1, 2, 3, 4, 5],
    cronExpr: "0 9 * * 1-5",
    timezone: "Asia/Seoul",
  };
}

/** @testonly */
export function scheduleFromSpec(
  kind: RoutineScheduleKind,
  spec: RoutineScheduleSpec | Record<string, unknown> | null | undefined,
  timezone = "Asia/Seoul",
): ScheduleFormState {
  const next = defaultScheduleForm();
  next.kind = VALID_SCHEDULE_KINDS.has(kind) ? kind : "daily";
  next.timezone = typeof timezone === "string" && timezone.trim() ? timezone.trim() : "Asia/Seoul";

  if (spec && typeof spec === "object") {
    const rec = spec as Record<string, unknown>;
    if (typeof rec.every_min === "number" && Number.isFinite(rec.every_min) && rec.every_min >= 1) {
      const mins = Math.round(rec.every_min);
      if (mins >= 60 && mins % 60 === 0) {
        next.intervalUnit = "hour";
        next.intervalValue = String(mins / 60);
      } else {
        next.intervalUnit = "min";
        next.intervalValue = String(mins);
      }
    }
    if (typeof rec.hour === "number" && typeof rec.minute === "number") {
      if (rec.hour >= 0 && rec.hour <= 23 && rec.minute >= 0 && rec.minute <= 59) {
        next.time = `${pad2(rec.hour)}:${pad2(rec.minute)}`;
      }
    }
    if (Array.isArray(rec.days)) {
      const cleaned = [...new Set(rec.days.filter((d): d is number => Number.isInteger(d) && d >= 0 && d <= 6))].sort(
        (a, b) => a - b,
      );
      if (cleaned.length > 0) next.days = cleaned;
    }
    if (typeof rec.expr === "string" && rec.expr.trim()) {
      next.cronExpr = rec.expr.trim().replace(/\s+/g, " ");
    }
  }
  return next;
}

function parseTimeValue(value: string): { hour: number; minute: number } | null {
  const m = /^(\d{2}):(\d{2})$/.exec(value.trim());
  if (!m) return null;
  const hour = Number(m[1]);
  const minute = Number(m[2]);
  if (!Number.isInteger(hour) || !Number.isInteger(minute) || hour < 0 || hour > 23 || minute < 0 || minute > 59) {
    return null;
  }
  return { hour, minute };
}

type SerializeScheduleResult =
  | { ok: true; schedule_kind: RoutineScheduleKind; schedule_spec: RoutineScheduleSpec; timezone: string }
  | { ok: false; error: string };

/** @testonly */
export function serializeSchedule(state: ScheduleFormState): SerializeScheduleResult {
  const tz = state.timezone.trim();
  if (!tz) {
    return { ok: false, error: "타임존을 입력해 주세요." };
  }
  if (state.kind === "interval") {
    const raw = Number(state.intervalValue);
    if (!Number.isInteger(raw) || raw < 1) {
      return { ok: false, error: "실행 간격은 1 이상의 정수로 입력해 주세요." };
    }
    const mins = state.intervalUnit === "hour" ? raw * 60 : raw;
    if (mins < 1 || mins > MAX_INTERVAL_MIN) {
      return {
        ok: false,
        error: state.intervalUnit === "hour"
          ? "실행 간격은 최대 8,760시간(365일)까지 설정할 수 있어요."
          : "실행 간격은 1~525,600분 사이로 입력해 주세요.",
      };
    }
    return { ok: true, schedule_kind: "interval", schedule_spec: { every_min: mins }, timezone: tz };
  }
  if (state.kind === "daily") {
    const parsed = parseTimeValue(state.time);
    if (!parsed) {
      return { ok: false, error: "실행 시각을 HH:MM 형식으로 입력해 주세요." };
    }
    return { ok: true, schedule_kind: "daily", schedule_spec: parsed, timezone: tz };
  }
  if (state.kind === "weekly") {
    const parsed = parseTimeValue(state.time);
    if (!parsed) {
      return { ok: false, error: "실행 시각을 HH:MM 형식으로 입력해 주세요." };
    }
    const days = [...new Set(state.days.filter((d) => Number.isInteger(d) && d >= 0 && d <= 6))].sort((a, b) => a - b);
    if (!days.length) {
      return { ok: false, error: "실행할 요일을 최소 1개 선택해 주세요." };
    }
    return {
      ok: true,
      schedule_kind: "weekly",
      schedule_spec: { days, hour: parsed.hour, minute: parsed.minute },
      timezone: tz,
    };
  }
  const expr = state.cronExpr.trim().replace(/\s+/g, " ");
  const fields = expr ? expr.split(" ") : [];
  if (fields.length !== 5 || fields.some((f) => !CRON_FIELD_RE.test(f))) {
    return { ok: false, error: "Cron 표현식은 5개 필드(분 시 일 월 요일)여야 해요." };
  }
  return { ok: true, schedule_kind: "cron", schedule_spec: { expr }, timezone: tz };
}

function parseCronDowField(token: string): number[] | null {
  const days = new Set<number>();
  for (const part of token.split(",")) {
    if (!part) return null;
    if (/^\d+$/.test(part)) {
      const n = Number(part);
      if (n < 0 || n > 7) return null;
      days.add(n === 7 ? 0 : n);
    } else if (/^(\d+)-(\d+)$/.test(part)) {
      const [, aStr, bStr] = /^(\d+)-(\d+)$/.exec(part)!;
      const a = Number(aStr);
      const b = Number(bStr);
      if (a < 0 || b > 7 || a > b) return null;
      for (let d = a; d <= b; d += 1) days.add(d === 7 ? 0 : d);
    } else {
      return null;
    }
  }
  return days.size ? [...days].sort((a, b) => a - b) : null;
}

/** @testonly */
export function describeCronKorean(expr: string): string | null {
  const fields = expr.trim().replace(/\s+/g, " ").split(" ");
  if (fields.length !== 5) return null;
  const [minF = "", hourF = "", domF = "", monF = "", dowF = ""] = fields;

  if (domF === "*" && monF === "*" && dowF === "*") {
    const minStep = /^\*\/(\d+)$/.exec(minF);
    if (minStep && hourF === "*") {
      const step = Number(minStep[1]);
      if (step >= 1 && step <= 59) return `${step}분마다`;
    }
    const hourStep = /^\*\/(\d+)$/.exec(hourF);
    if (minF === "0" && hourStep) {
      const step = Number(hourStep[1]);
      if (step >= 1 && step <= 23) return `${step}시간마다`;
    }
  }

  if (!/^\d+$/.test(minF) || !/^\d+$/.test(hourF) || domF !== "*" || monF !== "*") {
    return null;
  }
  const minute = Number(minF);
  const hour = Number(hourF);
  if (minute < 0 || minute > 59 || hour < 0 || hour > 23) return null;
  const hhmm = `${pad2(hour)}:${pad2(minute)}`;

  if (dowF === "*") return `매일 ${hhmm}`;
  const days = parseCronDowField(dowF);
  if (!days) return null;
  const key = days.join(",");
  if (key === "0,1,2,3,4,5,6") return `매일 ${hhmm}`;
  if (key === "1,2,3,4,5") return `평일 ${hhmm}`;
  if (key === "0,6") return `주말 ${hhmm}`;
  return `매주 ${days.map((d) => WEEKDAY_LABELS[d]).join("·")} ${hhmm}`;
}

export function formatSchedulePreview(
  state: ScheduleFormState,
): { ok: true; summary: string } | { ok: false; error: string } {
  const serialized = serializeSchedule(state);
  if (!serialized.ok) return serialized;
  const base = formatSchedule(serialized.schedule_kind, serialized.schedule_spec, serialized.timezone);
  if (serialized.schedule_kind === "cron") {
    const hint = describeCronKorean((serialized.schedule_spec as { expr: string }).expr);
    if (hint) {
      return { ok: true, summary: `${base} (${hint})` };
    }
  }
  return { ok: true, summary: base };
}

export function emptyRoutineFormState(): RoutineDraftFormState {
  return {
    name: "",
    description: "",
    enabled: true,
    schedule: defaultScheduleForm(),
    projectId: "",
    repo: "",
    notifyMode: "always",
    timeoutMin: "30",
    agentTool: "",
    agentModel: "",
    agentEffort: "",
    agentUltracode: false,
    prompt: "",
  };
}

export function routineToFormState(routine: Routine): RoutineDraftFormState {
  return {
    name: routine.name,
    description: routine.description ?? "",
    enabled: routine.enabled,
    schedule: scheduleFromSpec(routine.schedule_kind, routine.schedule_spec, routine.timezone),
    projectId: routine.project_id ?? "",
    repo: routine.repo ?? "",
    notifyMode: routine.notify_mode ?? "always",
    timeoutMin: String(routine.timeout_min ?? 30),
    agentTool: routine.agent?.tool ?? "",
    agentModel: routine.agent?.model ?? "",
    agentEffort: routine.agent?.effort ?? "",
    agentUltracode: Boolean(routine.agent?.ultracode),
    prompt: routine.prompt,
  };
}

export function routineToDraftSnapshot(routine: Routine): RoutineDraft {
  const draft: RoutineDraft = {
    name: routine.name,
    description: routine.description ?? "",
    schedule_kind: routine.schedule_kind,
    schedule_spec: routine.schedule_spec,
    timezone: routine.timezone || "Asia/Seoul",
    project_id: routine.project_id ?? null,
    repo: routine.repo ?? null,
    notify_mode: routine.notify_mode ?? "always",
    timeout_min: routine.timeout_min ?? 30,
    prompt: routine.prompt,
    enabled: Boolean(routine.enabled),
  };
  if (routine.agent != null) {
    draft.agent = routine.agent;
  }
  return draft;
}

export function draftToFormState(
  draft: Partial<RoutineDraft>,
  base: RoutineDraftFormState = emptyRoutineFormState(),
): RoutineDraftFormState {
  const nextSchedule = draft.schedule_kind && draft.schedule_spec
    ? scheduleFromSpec(draft.schedule_kind, draft.schedule_spec, draft.timezone ?? base.schedule.timezone)
    : draft.timezone
      ? { ...base.schedule, timezone: draft.timezone.trim() || base.schedule.timezone }
      : base.schedule;

  const hasAgent = Object.prototype.hasOwnProperty.call(draft, "agent");
  const agent = draft.agent;

  return {
    name: typeof draft.name === "string" ? draft.name : base.name,
    description: typeof draft.description === "string" ? draft.description : base.description,
    enabled: typeof draft.enabled === "boolean" ? draft.enabled : base.enabled,
    schedule: nextSchedule,
    projectId: Object.prototype.hasOwnProperty.call(draft, "project_id")
      ? (draft.project_id ?? "")
      : base.projectId,
    repo: Object.prototype.hasOwnProperty.call(draft, "repo")
      ? (draft.repo ?? "")
      : base.repo,
    notifyMode: draft.notify_mode && VALID_NOTIFY_MODES.has(draft.notify_mode)
      ? draft.notify_mode
      : base.notifyMode,
    timeoutMin: typeof draft.timeout_min === "number" && Number.isInteger(draft.timeout_min)
      ? String(draft.timeout_min)
      : base.timeoutMin,
    agentTool: hasAgent ? (agent?.tool ?? "") : base.agentTool,
    agentModel: hasAgent ? (agent?.model ?? "") : base.agentModel,
    agentEffort: hasAgent ? (agent?.effort ?? "") : base.agentEffort,
    agentUltracode: hasAgent ? Boolean(agent?.ultracode) : base.agentUltracode,
    prompt: typeof draft.prompt === "string" ? draft.prompt : base.prompt,
  };
}

/** @testonly */
export function serializeAgentOverride(
  state: Pick<RoutineDraftFormState, "agentTool" | "agentModel" | "agentEffort" | "agentUltracode">,
): { ok: true; agent: AgentConf | null } | { ok: false; error: string } {
  const tool = state.agentTool.trim();
  const model = state.agentModel.trim();
  const effort = state.agentEffort.trim();
  const ultracode = Boolean(state.agentUltracode);

  if (model && !MODEL_NAME_RE.test(model)) {
    return { ok: false, error: "에이전트 모델 이름은 영문, 숫자, . _ : / - [ ] 만 사용할 수 있어요." };
  }
  if (ultracode && tool && tool !== "claude") {
    return { ok: false, error: "ultracode는 claude 도구를 선택했을 때만 켤 수 있어요." };
  }

  const out: AgentConf = {};
  if (tool) out.tool = tool;
  if (model) out.model = model;
  if (effort) out.effort = effort;
  if (ultracode) out.ultracode = true;
  return { ok: true, agent: Object.keys(out).length ? out : null };
}

export function buildRoutinePayload(
  state: RoutineDraftFormState,
): { ok: true; payload: RoutineDraft } | { ok: false; error: string } {
  const name = state.name.trim();
  const description = state.description.trim();
  const prompt = state.prompt.trim();

  if (!name) return { ok: false, error: "루틴 이름을 입력해 주세요." };
  if (name.length > MAX_NAME_LEN) return { ok: false, error: `루틴 이름은 ${MAX_NAME_LEN}자 이하로 입력해 주세요.` };
  if (description.length > MAX_DESC_LEN) return { ok: false, error: `설명은 ${MAX_DESC_LEN}자 이하로 입력해 주세요.` };
  if (!prompt) return { ok: false, error: "실행 프롬프트를 입력해 주세요." };
  if (prompt.length > MAX_PROMPT_LEN) return { ok: false, error: `실행 프롬프트는 ${MAX_PROMPT_LEN}자 이하로 입력해 주세요.` };

  const timeoutNum = Number(state.timeoutMin);
  if (!Number.isInteger(timeoutNum) || timeoutNum < 1 || timeoutNum > 120) {
    return { ok: false, error: "제한 시간은 1~120분 사이 정수로 입력해 주세요." };
  }

  const schedule = serializeSchedule(state.schedule);
  if (!schedule.ok) return schedule;

  const agentRes = serializeAgentOverride(state);
  if (!agentRes.ok) return agentRes;

  return {
    ok: true,
    payload: {
      name,
      description,
      enabled: state.enabled,
      schedule_kind: schedule.schedule_kind,
      schedule_spec: schedule.schedule_spec,
      timezone: schedule.timezone,
      project_id: state.projectId.trim() || null,
      repo: state.repo.trim() || null,
      notify_mode: state.notifyMode,
      timeout_min: timeoutNum,
      agent: agentRes.agent,
      prompt,
    },
  };
}

function normalizedScheduleKey(s: ScheduleFormState): string {
  const res = serializeSchedule(s);
  if (res.ok) return JSON.stringify([res.schedule_kind, res.schedule_spec, res.timezone]);
  return JSON.stringify([s.kind, s.intervalValue, s.intervalUnit, s.time, [...s.days].sort((a, b) => a - b), s.cronExpr.trim(), s.timezone.trim()]);
}

function normalizedAgentKey(s: RoutineDraftFormState): string {
  return JSON.stringify([s.agentTool.trim(), s.agentModel.trim(), s.agentEffort.trim(), Boolean(s.agentUltracode)]);
}

export function diffFormStates(prev: RoutineDraftFormState, next: RoutineDraftFormState): DraftFieldKey[] {
  const changed: DraftFieldKey[] = [];
  if (prev.name.trim() !== next.name.trim()) changed.push("name");
  if (prev.description.trim() !== next.description.trim()) changed.push("description");
  if (prev.enabled !== next.enabled) changed.push("enabled");
  if (normalizedScheduleKey(prev.schedule) !== normalizedScheduleKey(next.schedule)) changed.push("schedule");
  if (prev.projectId.trim() !== next.projectId.trim()) changed.push("project");
  if (prev.repo.trim() !== next.repo.trim()) changed.push("repo");
  if (prev.notifyMode !== next.notifyMode) changed.push("notifyMode");
  if (prev.timeoutMin.trim() !== next.timeoutMin.trim()) changed.push("timeoutMin");
  if (normalizedAgentKey(prev) !== normalizedAgentKey(next)) changed.push("agent");
  if (prev.prompt.trim() !== next.prompt.trim()) changed.push("prompt");
  return changed;
}

export function isEditBuilderChatStale(
  chat: Pick<RoutineBuilderChat, "routine_id" | "updated_at"> | null | undefined,
  routine: Pick<Routine, "id" | "updated_at"> | null | undefined,
): boolean {
  if (!chat || !routine) return false;
  if (chat.routine_id !== routine.id) return true;
  const chatTs = Date.parse(chat.updated_at);
  const routineTs = Date.parse(routine.updated_at);
  if (!Number.isNaN(chatTs) && !Number.isNaN(routineTs)) {
    return chatTs < routineTs;
  }
  return chat.updated_at < routine.updated_at;
}

export function applyAiDraftUpdate(
  currentForm: RoutineDraftFormState,
  nextDraft: Partial<RoutineDraft>,
  prevDraft: Partial<RoutineDraft> | null,
): RoutineDraftFormState {
  if (!prevDraft) {
    return draftToFormState(nextDraft, currentForm);
  }
  const prevDraftForm = draftToFormState(prevDraft);
  const nextDraftForm = draftToFormState(nextDraft, prevDraftForm);
  const aiChanged = new Set(diffFormStates(prevDraftForm, nextDraftForm));
  if (aiChanged.size === 0) {
    return currentForm;
  }
  return {
    name: aiChanged.has("name") ? nextDraftForm.name : currentForm.name,
    description: aiChanged.has("description") ? nextDraftForm.description : currentForm.description,
    enabled: aiChanged.has("enabled") ? nextDraftForm.enabled : currentForm.enabled,
    schedule: aiChanged.has("schedule") ? nextDraftForm.schedule : currentForm.schedule,
    projectId: aiChanged.has("project") ? nextDraftForm.projectId : currentForm.projectId,
    repo: aiChanged.has("repo") ? nextDraftForm.repo : currentForm.repo,
    notifyMode: aiChanged.has("notifyMode") ? nextDraftForm.notifyMode : currentForm.notifyMode,
    timeoutMin: aiChanged.has("timeoutMin") ? nextDraftForm.timeoutMin : currentForm.timeoutMin,
    agentTool: aiChanged.has("agent") ? nextDraftForm.agentTool : currentForm.agentTool,
    agentModel: aiChanged.has("agent") ? nextDraftForm.agentModel : currentForm.agentModel,
    agentEffort: aiChanged.has("agent") ? nextDraftForm.agentEffort : currentForm.agentEffort,
    agentUltracode: aiChanged.has("agent") ? nextDraftForm.agentUltracode : currentForm.agentUltracode,
    prompt: aiChanged.has("prompt") ? nextDraftForm.prompt : currentForm.prompt,
  };
}

export interface ParsedDraftBlock {
  rawJson: string;
  valid: boolean;
  applied: boolean;
  draft: Partial<RoutineDraft> | null;
  scheduleSummary: string | null;
}

function isStrictScheduleSpec(kind: RoutineScheduleKind, rawSpec: unknown): rawSpec is RoutineScheduleSpec {
  if (!rawSpec || typeof rawSpec !== "object" || Array.isArray(rawSpec)) return false;
  const spec = rawSpec as Record<string, unknown>;
  const keys = Object.keys(spec);
  if (kind === "interval") {
    return keys.length === 1 && keys[0] === "every_min"
      && typeof spec.every_min === "number" && Number.isInteger(spec.every_min)
      && spec.every_min >= 1 && spec.every_min <= MAX_INTERVAL_MIN;
  }
  if (kind === "daily") {
    return keys.length === 2 && "hour" in spec && "minute" in spec
      && typeof spec.hour === "number" && Number.isInteger(spec.hour) && spec.hour >= 0 && spec.hour <= 23
      && typeof spec.minute === "number" && Number.isInteger(spec.minute) && spec.minute >= 0 && spec.minute <= 59;
  }
  if (kind === "weekly") {
    return keys.length === 3 && "days" in spec && "hour" in spec && "minute" in spec
      && Array.isArray(spec.days) && spec.days.length > 0
      && spec.days.every((d) => typeof d === "number" && Number.isInteger(d) && d >= 0 && d <= 6)
      && typeof spec.hour === "number" && Number.isInteger(spec.hour) && spec.hour >= 0 && spec.hour <= 23
      && typeof spec.minute === "number" && Number.isInteger(spec.minute) && spec.minute >= 0 && spec.minute <= 59;
  }
  if (keys.length !== 1 || keys[0] !== "expr" || typeof spec.expr !== "string") return false;
  const fields = spec.expr.trim().replace(/\s+/g, " ").split(" ");
  return fields.length === 5 && fields.every((f) => CRON_FIELD_RE.test(f));
}

function isValidAgentCandidate(rawAgent: unknown): boolean {
  if (rawAgent === undefined || rawAgent === null) return true;
  if (typeof rawAgent !== "object" || Array.isArray(rawAgent)) return false;
  const ag = rawAgent as Record<string, unknown>;
  const allowed = new Set(["tool", "model", "effort", "ultracode"]);
  if (Object.keys(ag).some((k) => !allowed.has(k))) return false;
  if (ag.tool !== undefined && ag.tool !== null && (typeof ag.tool !== "string" || !VALID_AGENT_TOOLS.has(ag.tool))) {
    return false;
  }
  if (ag.model !== undefined && ag.model !== null && ag.model !== ""
    && (typeof ag.model !== "string" || !MODEL_NAME_RE.test(ag.model))) {
    return false;
  }
  if (ag.effort !== undefined && ag.effort !== null && ag.effort !== "" && typeof ag.effort !== "string") {
    return false;
  }
  if (ag.ultracode !== undefined && ag.ultracode !== null && typeof ag.ultracode !== "boolean") {
    return false;
  }
  return true;
}

function isParsedDraftCandidate(raw: unknown): raw is Partial<RoutineDraft> {
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) return false;
  const rec = raw as Record<string, unknown>;
  if (typeof rec.name !== "string" || !rec.name.trim() || rec.name.trim().length > MAX_NAME_LEN) return false;
  if (rec.description !== undefined && rec.description !== null
    && (typeof rec.description !== "string" || rec.description.length > MAX_DESC_LEN)) {
    return false;
  }
  if (typeof rec.prompt !== "string" || !rec.prompt.trim() || rec.prompt.trim().length > MAX_PROMPT_LEN) return false;
  if (typeof rec.schedule_kind !== "string" || !VALID_SCHEDULE_KINDS.has(rec.schedule_kind as RoutineScheduleKind)) {
    return false;
  }
  if (!isStrictScheduleSpec(rec.schedule_kind as RoutineScheduleKind, rec.schedule_spec)) return false;
  if (rec.timezone !== undefined && rec.timezone !== null && (typeof rec.timezone !== "string" || !rec.timezone.trim())) {
    return false;
  }
  if (rec.notify_mode !== undefined && rec.notify_mode !== null
    && (typeof rec.notify_mode !== "string" || !VALID_NOTIFY_MODES.has(rec.notify_mode as RoutineNotifyMode))) {
    return false;
  }
  if (rec.timeout_min !== undefined && rec.timeout_min !== null
    && (typeof rec.timeout_min !== "number" || !Number.isInteger(rec.timeout_min)
      || rec.timeout_min < 1 || rec.timeout_min > 120)) {
    return false;
  }
  if (rec.enabled !== undefined && rec.enabled !== null && typeof rec.enabled !== "boolean") return false;
  if (rec.project_id !== undefined && rec.project_id !== null && typeof rec.project_id !== "string") return false;
  if (rec.repo !== undefined && rec.repo !== null && typeof rec.repo !== "string") return false;
  if (!isValidAgentCandidate(rec.agent)) return false;
  return true;
}

export function parseBuilderMessageText(text: string): {
  displayMarkdown: string;
  draftBlocks: ParsedDraftBlock[];
} {
  if (!text) return { displayMarkdown: "", draftBlocks: [] };
  const draftBlocks: ParsedDraftBlock[] = [];
  DRAFT_FENCE_RE.lastIndex = 0;

  const stripped = text.replace(DRAFT_FENCE_RE, (_full, _fence, body: string) => {
    const rawJson = body.trim();
    let draft: Partial<RoutineDraft> | null = null;
    let valid = false;
    let scheduleSummary: string | null = null;

    if (rawJson) {
      try {
        const parsed = JSON.parse(rawJson) as unknown;
        if (isParsedDraftCandidate(parsed)) {
          const schedState = scheduleFromSpec(
            parsed.schedule_kind!,
            parsed.schedule_spec!,
            typeof parsed.timezone === "string" ? parsed.timezone : "Asia/Seoul",
          );
          const preview = formatSchedulePreview(schedState);
          if (preview.ok) {
            draft = parsed;
            valid = true;
            scheduleSummary = preview.summary;
          }
        }
      } catch {
        // invalid JSON inside routine-draft block
      }
    }

    draftBlocks.push({ rawJson, valid, applied: false, draft, scheduleSummary });
    return "";
  });

  for (let i = draftBlocks.length - 1; i >= 0; i -= 1) {
    const block = draftBlocks[i];
    if (block?.valid) {
      block.applied = true;
      break;
    }
  }

  const displayMarkdown = stripped.replace(/\n{3,}/g, "\n\n").trim();
  return { displayMarkdown, draftBlocks };
}
