import { Select } from "../../components/Select";
import { Badge, Button, Input, cn } from "../../ui";
import {
  SCHEDULE_PRESET_LABELS,
  type IntervalUnit,
  type ScheduleFormState,
} from "./builderHelpers";
import { WEEKDAY_LABELS } from "./format";

const INTERVAL_QUICK_PRESETS: { label: string; value: string; unit: IntervalUnit }[] = [
  { label: "15분", value: "15", unit: "min" },
  { label: "30분", value: "30", unit: "min" },
  { label: "1시간", value: "1", unit: "hour" },
  { label: "6시간", value: "6", unit: "hour" },
  { label: "24시간", value: "24", unit: "hour" },
];

export function RoutineScheduleSection({
  schedule,
  preview,
  highlighted,
  onUpdateSchedule,
  onSelectIntervalPreset,
  onToggleDay,
}: {
  schedule: ScheduleFormState;
  preview: { ok: true; summary: string } | { ok: false; error: string };
  highlighted: boolean;
  onUpdateSchedule: <K extends keyof ScheduleFormState>(key: K, value: ScheduleFormState[K]) => void;
  onSelectIntervalPreset: (value: string, unit: IntervalUnit) => void;
  onToggleDay: (day: number) => void;
}) {
  return (
    <div className={cn("space-y-3 rounded-lg border p-3 sm:p-4", highlighted ? "border-primary-300 bg-primary-50" : "border-border bg-grey-50")}>
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex items-center gap-2">
          <span className="text-xs font-semibold text-text-main">실행 스케줄</span>
          {highlighted && <Badge status="info">AI 변경</Badge>}
        </div>
        <span className="text-xs text-text-muted">프리셋을 고른 뒤 세부 시간을 조정하세요</span>
      </div>

      <div className="flex flex-wrap gap-1.5" role="group" aria-label="스케줄 프리셋">
        {(["interval", "daily", "weekly", "cron"] as const).map((kind) => (
          <Button
            key={kind}
            size="sm"
            variant={schedule.kind === kind ? "primary" : "secondary"}
            onClick={() => onUpdateSchedule("kind", kind)}
          >
            {SCHEDULE_PRESET_LABELS[kind]}
          </Button>
        ))}
      </div>

      {schedule.kind === "interval" && (
        <div className="space-y-2">
          <div className="flex flex-wrap items-center gap-2">
            <label htmlFor="builder-interval-value" className="text-xs font-medium text-text-muted">간격</label>
            <Input
              id="builder-interval-value"
              type="number"
              min={1}
              max={schedule.intervalUnit === "hour" ? 8760 : 525600}
              value={schedule.intervalValue}
              onChange={(e) => onUpdateSchedule("intervalValue", e.target.value)}
              className="w-24"
            />
            <Select
              aria-label="간격 단위"
              value={schedule.intervalUnit}
              onChange={(e) => onUpdateSchedule("intervalUnit", e.target.value as IntervalUnit)}
              className="w-28"
            >
              <option value="min">분마다</option>
              <option value="hour">시간마다</option>
            </Select>
            <div className="flex flex-wrap gap-1.5">
              {INTERVAL_QUICK_PRESETS.map((p) => {
                const active = schedule.intervalUnit === p.unit && schedule.intervalValue === p.value;
                return (
                  <Button
                    key={p.label}
                    size="sm"
                    variant={active ? "primary" : "secondary"}
                    onClick={() => onSelectIntervalPreset(p.value, p.unit)}
                  >
                    {p.label}
                  </Button>
                );
              })}
            </div>
          </div>
        </div>
      )}

      {schedule.kind === "daily" && (
        <div className="flex flex-wrap items-center gap-3">
          <label htmlFor="builder-time-daily" className="text-xs font-medium text-text-muted">실행 시각</label>
          <Input
            id="builder-time-daily"
            type="time"
            value={schedule.time}
            onChange={(e) => onUpdateSchedule("time", e.target.value)}
            className="w-36"
          />
        </div>
      )}

      {schedule.kind === "weekly" && (
        <div className="space-y-3">
          <div className="flex flex-wrap items-center gap-1.5" role="group" aria-label="요일 선택">
            {WEEKDAY_LABELS.map((label, day) => {
              const selected = schedule.days.includes(day);
              return (
                <Button
                  key={day}
                  size="sm"
                  variant={selected ? "primary" : "secondary"}
                  aria-pressed={selected}
                  onClick={() => onToggleDay(day)}
                >
                  {label}
                </Button>
              );
            })}
            <Button
              size="sm"
              variant="secondary"
              onClick={() => onUpdateSchedule("days", [1, 2, 3, 4, 5])}
            >
              평일
            </Button>
            <Button
              size="sm"
              variant="secondary"
              onClick={() => onUpdateSchedule("days", [0, 6])}
            >
              주말
            </Button>
          </div>
          <div className="flex flex-wrap items-center gap-3">
            <label htmlFor="builder-time-weekly" className="text-xs font-medium text-text-muted">실행 시각</label>
            <Input
              id="builder-time-weekly"
              type="time"
              value={schedule.time}
              onChange={(e) => onUpdateSchedule("time", e.target.value)}
              className="w-36"
            />
          </div>
        </div>
      )}

      {schedule.kind === "cron" && (
        <div className="space-y-1.5">
          <label htmlFor="builder-cron" className="block text-xs font-medium text-text-muted">
            Cron 표현식 (5개 필드: 분 시 일 월 요일, 요일 0=일..6=토)
          </label>
          <Input
            id="builder-cron"
            value={schedule.cronExpr}
            onChange={(e) => onUpdateSchedule("cronExpr", e.target.value)}
            placeholder="0 9 * * 1-5"
            className="font-mono"
          />
        </div>
      )}

      <div className="grid grid-cols-1 gap-3 pt-1 sm:grid-cols-2">
        <div>
          <label htmlFor="builder-timezone" className="mb-1 block text-xs font-medium text-text-muted">
            타임존
          </label>
          <div className="flex items-center gap-2">
            <Input
              id="builder-timezone"
              value={schedule.timezone}
              onChange={(e) => onUpdateSchedule("timezone", e.target.value)}
              placeholder="Asia/Seoul"
            />
            <Button size="sm" variant="secondary" className="shrink-0 whitespace-nowrap" onClick={() => onUpdateSchedule("timezone", "Asia/Seoul")}>서울</Button>
            <Button size="sm" variant="secondary" className="shrink-0 whitespace-nowrap" onClick={() => onUpdateSchedule("timezone", "UTC")}>UTC</Button>
          </div>
        </div>
        <div className="rounded-lg border border-border bg-surface px-3 py-2">
          <div className="text-[11px] font-medium text-text-muted">실행 주기 미리보기</div>
          {preview.ok ? (
            <div className="mt-0.5 text-sm font-semibold text-primary">{preview.summary}</div>
          ) : (
            <div className="mt-0.5 text-xs font-medium text-danger-700">{preview.error}</div>
          )}
        </div>
      </div>
    </div>
  );
}
