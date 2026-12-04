import { useMemo, useState, type FormEvent } from "react";
import { Select } from "../../components/Select";
import { Button, Card, Input, cn } from "../../ui";
import type {
  Project, Routine, RoutineCreatePayload, RoutineNotifyMode, RoutineScheduleKind, RoutineScheduleSpec,
} from "../../types";
import { NOTIFY_MODE_INFO, SCHEDULE_KIND_LABELS, WEEKDAY_LABELS } from "./format";

export type RoutineFormSubmitPayload = Omit<RoutineCreatePayload, "builder_chat_id">;

interface RoutineFormProps {
  mode: "create" | "edit";
  initial?: Routine;
  projects: Project[] | null;
  submitting: boolean;
  error: string;
  submitLabel: string;
  onCancel?: () => void;
  onSubmit: (payload: RoutineFormSubmitPayload) => Promise<void> | void;
}

const INTERVAL_PRESETS = [
  { label: "15분", min: 15 },
  { label: "30분", min: 30 },
  { label: "1시간", min: 60 },
  { label: "6시간", min: 360 },
  { label: "24시간", min: 1440 },
] as const;

const pad2 = (n: number) => String(n).padStart(2, "0");

function parseInitialSpec(routine?: Routine) {
  const kind = routine?.schedule_kind ?? "daily";
  const spec = routine?.schedule_spec;
  let everyMin = "60";
  let time = "09:00";
  let days: number[] = [1, 2, 3, 4, 5];
  let expr = "0 9 * * 1-5";

  if (spec) {
    if ("every_min" in spec && typeof spec.every_min === "number") {
      everyMin = String(spec.every_min);
    }
    if ("hour" in spec && "minute" in spec && typeof spec.hour === "number" && typeof spec.minute === "number") {
      time = `${pad2(spec.hour)}:${pad2(spec.minute)}`;
    }
    if ("days" in spec && Array.isArray(spec.days) && spec.days.length) {
      days = [...new Set(spec.days)].sort((a, b) => a - b);
    }
    if ("expr" in spec && typeof spec.expr === "string") {
      expr = spec.expr;
    }
  }
  return { kind, everyMin, time, days, expr };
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

export function RoutineForm({
  mode,
  initial,
  projects,
  submitting,
  error,
  submitLabel,
  onCancel,
  onSubmit,
}: RoutineFormProps) {
  const initSpec = useMemo(() => parseInitialSpec(initial), [initial]);
  const [name, setName] = useState(initial?.name ?? "");
  const [description, setDescription] = useState(initial?.description ?? "");
  const [enabled, setEnabled] = useState(initial?.enabled ?? true);
  const [scheduleKind, setScheduleKind] = useState<RoutineScheduleKind>(initSpec.kind);
  const [everyMin, setEveryMin] = useState(initSpec.everyMin);
  const [time, setTime] = useState(initSpec.time);
  const [days, setDays] = useState<number[]>(initSpec.days);
  const [cronExpr, setCronExpr] = useState(initSpec.expr);
  const [timezone, setTimezone] = useState(initial?.timezone ?? "Asia/Seoul");
  const [projectId, setProjectId] = useState(initial?.project_id ?? "");
  const [repo, setRepo] = useState(initial?.repo ?? "");
  const [notifyMode, setNotifyMode] = useState<RoutineNotifyMode>(initial?.notify_mode ?? "always");
  const [timeoutMin, setTimeoutMin] = useState(String(initial?.timeout_min ?? 30));
  const [prompt, setPrompt] = useState(initial?.prompt ?? "");
  const [runNow, setRunNow] = useState(false);
  const [validationError, setValidationError] = useState("");

  const repoOptions = useMemo(() => {
    const list = projects ?? [];
    const scoped = projectId ? list.filter((p) => p.id === projectId) : list;
    const names = new Set<string>();
    for (const p of scoped) {
      for (const r of p.repos) names.add(r.name);
    }
    if (repo && !names.has(repo)) names.add(repo);
    return [...names].sort((a, b) => a.localeCompare(b));
  }, [projects, projectId, repo]);

  const toggleDay = (day: number) => {
    setDays((cur) => {
      if (cur.includes(day)) {
        return cur.length <= 1 ? cur : cur.filter((d) => d !== day);
      }
      return [...cur, day].sort((a, b) => a - b);
    });
  };

  const handleProjectChange = (nextProjectId: string) => {
    setProjectId(nextProjectId);
    if (!nextProjectId || !repo) return;
    const proj = projects?.find((p) => p.id === nextProjectId);
    if (proj && !proj.repos.some((r) => r.name === repo)) {
      setRepo("");
    }
  };

  const handleSubmit = (e: FormEvent) => {
    e.preventDefault();
    const cleanName = name.trim();
    const cleanPrompt = prompt.trim();
    const cleanTz = timezone.trim();
    if (!cleanName) {
      setValidationError("루틴 이름을 입력해 주세요.");
      return;
    }
    if (!cleanPrompt) {
      setValidationError("실행 프롬프트를 입력해 주세요.");
      return;
    }
    if (!cleanTz) {
      setValidationError("타임존을 입력해 주세요.");
      return;
    }
    const timeoutNum = Number(timeoutMin);
    if (!Number.isInteger(timeoutNum) || timeoutNum < 1 || timeoutNum > 120) {
      setValidationError("제한 시간은 1~120분 사이 정수로 입력해 주세요.");
      return;
    }

    let scheduleSpec: RoutineScheduleSpec;
    if (scheduleKind === "interval") {
      const mins = Number(everyMin);
      if (!Number.isInteger(mins) || mins < 1 || mins > 525_600) {
        setValidationError("실행 간격은 1~525,600분 사이 정수로 입력해 주세요.");
        return;
      }
      scheduleSpec = { every_min: mins };
    } else if (scheduleKind === "daily") {
      const parsed = parseTimeValue(time);
      if (!parsed) {
        setValidationError("실행 시각을 HH:MM 형식으로 입력해 주세요.");
        return;
      }
      scheduleSpec = parsed;
    } else if (scheduleKind === "weekly") {
      const parsed = parseTimeValue(time);
      if (!parsed) {
        setValidationError("실행 시각을 HH:MM 형식으로 입력해 주세요.");
        return;
      }
      if (!days.length) {
        setValidationError("실행할 요일을 최소 1개 선택해 주세요.");
        return;
      }
      scheduleSpec = { days, hour: parsed.hour, minute: parsed.minute };
    } else {
      const expr = cronExpr.trim().replace(/\s+/g, " ");
      if (expr.split(" ").length !== 5) {
        setValidationError("Cron 표현식은 5개 필드(분 시 일 월 요일)여야 해요.");
        return;
      }
      scheduleSpec = { expr };
    }

    setValidationError("");
    const payload: RoutineFormSubmitPayload = {
      name: cleanName,
      description: description.trim(),
      enabled,
      schedule_kind: scheduleKind,
      schedule_spec: scheduleSpec,
      timezone: cleanTz,
      project_id: projectId || null,
      repo: repo || null,
      notify_mode: notifyMode,
      timeout_min: timeoutNum,
      prompt: cleanPrompt,
      ...(mode === "create" ? { run_now: runNow } : {}),
    };
    void onSubmit(payload);
  };

  const displayError = validationError || error;

  return (
    <Card className="p-4 sm:p-6">
      <form onSubmit={handleSubmit} className="space-y-5" noValidate>
        <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
          <div>
            <label htmlFor="routine-name" className="mb-1.5 block text-xs font-semibold text-text-main">
              이름 <span className="text-danger-700">*</span>
            </label>
            <Input
              id="routine-name"
              value={name}
              onChange={(e) => setName(e.target.value)}
              maxLength={120}
              placeholder="예: 매일 오전 오픈 PR 요약"
              required
            />
          </div>
          <div>
            <label htmlFor="routine-description" className="mb-1.5 block text-xs font-semibold text-text-main">
              설명
            </label>
            <Input
              id="routine-description"
              value={description}
              onChange={(e) => setDescription(e.target.value)}
              maxLength={2000}
              placeholder="무엇을 점검하고 보고하는 루틴인지 간단히 적어 주세요"
            />
          </div>
        </div>

        <div className="space-y-3 rounded-lg border border-border bg-grey-50 p-3 sm:p-4">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <span className="text-xs font-semibold text-text-main">실행 스케줄</span>
            <label className="inline-flex cursor-pointer items-center gap-2 text-xs font-medium text-text-main">
              <input
                type="checkbox"
                className="h-4 w-4 accent-primary"
                checked={enabled}
                onChange={(e) => setEnabled(e.target.checked)}
              />
              활성화
            </label>
          </div>

          <div className="flex flex-wrap gap-1.5" role="group" aria-label="스케줄 유형">
            {(["interval", "daily", "weekly", "cron"] as const).map((kind) => (
              <Button
                key={kind}
                size="sm"
                variant={scheduleKind === kind ? "primary" : "secondary"}
                onClick={() => setScheduleKind(kind)}
              >
                {SCHEDULE_KIND_LABELS[kind]}
              </Button>
            ))}
          </div>

          {scheduleKind === "interval" && (
            <div className="space-y-2">
              <div className="flex flex-wrap items-center gap-2">
                <label htmlFor="routine-interval" className="text-xs font-medium text-text-muted">실행 간격(분)</label>
                <Input
                  id="routine-interval"
                  type="number"
                  min={1}
                  max={525600}
                  value={everyMin}
                  onChange={(e) => setEveryMin(e.target.value)}
                  className="w-32"
                />
                <div className="flex flex-wrap gap-1.5">
                  {INTERVAL_PRESETS.map((p) => (
                    <Button
                      key={p.min}
                      size="sm"
                      variant={Number(everyMin) === p.min ? "primary" : "secondary"}
                      onClick={() => setEveryMin(String(p.min))}
                    >
                      {p.label}
                    </Button>
                  ))}
                </div>
              </div>
            </div>
          )}

          {scheduleKind === "daily" && (
            <div className="flex flex-wrap items-center gap-3">
              <label htmlFor="routine-time-daily" className="text-xs font-medium text-text-muted">실행 시각</label>
              <Input
                id="routine-time-daily"
                type="time"
                value={time}
                onChange={(e) => setTime(e.target.value)}
                className="w-36"
              />
            </div>
          )}

          {scheduleKind === "weekly" && (
            <div className="space-y-3">
              <div className="flex flex-wrap items-center gap-1.5" role="group" aria-label="요일 선택">
                {WEEKDAY_LABELS.map((label, day) => {
                  const selected = days.includes(day);
                  return (
                    <Button
                      key={day}
                      size="sm"
                      variant={selected ? "primary" : "secondary"}
                      aria-pressed={selected}
                      onClick={() => toggleDay(day)}
                    >
                      {label}
                    </Button>
                  );
                })}
              </div>
              <div className="flex flex-wrap items-center gap-3">
                <label htmlFor="routine-time-weekly" className="text-xs font-medium text-text-muted">실행 시각</label>
                <Input
                  id="routine-time-weekly"
                  type="time"
                  value={time}
                  onChange={(e) => setTime(e.target.value)}
                  className="w-36"
                />
              </div>
            </div>
          )}

          {scheduleKind === "cron" && (
            <div className="space-y-1.5">
              <label htmlFor="routine-cron" className="block text-xs font-medium text-text-muted">
                Cron 표현식 (5개 필드: 분 시 일 월 요일, 요일은 0=일..6=토)
              </label>
              <Input
                id="routine-cron"
                value={cronExpr}
                onChange={(e) => setCronExpr(e.target.value)}
                placeholder="0 9 * * 1-5"
                className="font-mono"
              />
            </div>
          )}

          <div className="grid grid-cols-1 gap-3 pt-1 sm:grid-cols-2">
            <div>
              <label htmlFor="routine-timezone" className="mb-1 block text-xs font-medium text-text-muted">
                타임존
              </label>
              <div className="flex items-center gap-2">
                <Input
                  id="routine-timezone"
                  value={timezone}
                  onChange={(e) => setTimezone(e.target.value)}
                  placeholder="Asia/Seoul"
                />
                <Button size="sm" variant="secondary" className="shrink-0 whitespace-nowrap" onClick={() => setTimezone("Asia/Seoul")}>서울</Button>
                <Button size="sm" variant="secondary" className="shrink-0 whitespace-nowrap" onClick={() => setTimezone("UTC")}>UTC</Button>
              </div>
            </div>
            <div>
              <label htmlFor="routine-timeout" className="mb-1 block text-xs font-medium text-text-muted">
                실행 제한 시간(분, 1~120)
              </label>
              <Input
                id="routine-timeout"
                type="number"
                min={1}
                max={120}
                value={timeoutMin}
                onChange={(e) => setTimeoutMin(e.target.value)}
              />
            </div>
          </div>
        </div>

        <div className="grid grid-cols-1 gap-4 sm:grid-cols-3">
          <div>
            <label htmlFor="routine-project" className="mb-1.5 block text-xs font-semibold text-text-main">
              대상 프로젝트
            </label>
            <Select
              id="routine-project"
              value={projectId}
              onChange={(e) => handleProjectChange(e.target.value)}
              className="w-full"
            >
              <option value="">공용 작업공간 (지정 안 함)</option>
              {projectId && !(projects ?? []).some((p) => p.id === projectId) && (
                <option value={projectId}>{projectId}</option>
              )}
              {(projects ?? []).map((p) => (
                <option key={p.id} value={p.id}>{p.name}</option>
              ))}
            </Select>
          </div>
          <div>
            <label htmlFor="routine-repo" className="mb-1.5 block text-xs font-semibold text-text-main">
              대상 레포
            </label>
            <Select
              id="routine-repo"
              value={repo}
              onChange={(e) => setRepo(e.target.value)}
              className="w-full"
            >
              <option value="">자동 선택 / 지정 안 함</option>
              {repoOptions.map((nameOption) => (
                <option key={nameOption} value={nameOption}>{nameOption}</option>
              ))}
            </Select>
          </div>
          <div>
            <label htmlFor="routine-notify" className="mb-1.5 block text-xs font-semibold text-text-main">
              알림 정책
            </label>
            <Select
              id="routine-notify"
              value={notifyMode}
              onChange={(e) => setNotifyMode(e.target.value as RoutineNotifyMode)}
              className="w-full"
            >
              {(Object.keys(NOTIFY_MODE_INFO) as RoutineNotifyMode[]).map((k) => (
                <option key={k} value={k}>{NOTIFY_MODE_INFO[k].label}</option>
              ))}
            </Select>
            <p className="mt-1 text-xs text-text-muted">{NOTIFY_MODE_INFO[notifyMode].description}</p>
          </div>
        </div>

        <div>
          <label htmlFor="routine-prompt" className="mb-1.5 block text-xs font-semibold text-text-main">
            실행 프롬프트 <span className="text-danger-700">*</span>
          </label>
          <textarea
            id="routine-prompt"
            value={prompt}
            onChange={(e) => setPrompt(e.target.value)}
            maxLength={32000}
            required
            placeholder="에이전트가 주기적으로 수행할 점검·요약 지시를 입력하세요. 변경 사항이 없을 때 알림을 건너뛰려면 마지막 줄에 [NO_ALERT]를 출력하도록 지시할 수 있습니다."
            className={cn(
              "ui-field min-h-[10rem] w-full py-2.5 font-mono text-xs leading-relaxed",
              "placeholder:font-sans placeholder:text-text-muted",
            )}
          />
        </div>

        {mode === "create" && (
          <label className="inline-flex cursor-pointer items-center gap-2 text-sm text-text-main">
            <input
              type="checkbox"
              className="h-4 w-4 accent-primary"
              checked={runNow}
              onChange={(e) => setRunNow(e.target.checked)}
            />
            저장 후 바로 한 번 실행하기
          </label>
        )}

        {displayError && <p role="alert" className="text-sm text-danger-700">{displayError}</p>}

        <div className="flex flex-wrap items-center justify-end gap-2 border-t border-border pt-4">
          {onCancel && (
            <Button variant="secondary" onClick={onCancel} disabled={submitting}>
              취소
            </Button>
          )}
          <Button type="submit" loading={submitting}>
            {submitLabel}
          </Button>
        </div>
      </form>
    </Card>
  );
}
