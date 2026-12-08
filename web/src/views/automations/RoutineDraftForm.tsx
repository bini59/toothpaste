import { CheckCircle2, Play, Undo2 } from "lucide-react";
import { Select } from "../../components/Select";
import type { Project } from "../../types";
import { Badge, Button, Card, Input, cn } from "../../ui";
import type { DraftFieldKey, IntervalUnit, RoutineDraftFormState, ScheduleFormState } from "./builderHelpers";
import { NOTIFY_MODE_INFO } from "./format";
import { RoutineAgentSection } from "./RoutineAgentSection";
import { RoutineScheduleSection } from "./RoutineScheduleSection";

function FieldLabel({
  htmlFor,
  label,
  required,
  highlighted,
}: {
  htmlFor: string;
  label: string;
  required?: boolean;
  highlighted?: boolean;
}) {
  return (
    <label htmlFor={htmlFor} className="mb-1.5 flex items-center gap-1.5 text-xs font-semibold text-text-main">
      <span>{label}</span>
      {required && <span className="text-danger-700">*</span>}
      {highlighted && <Badge status="info">AI 변경</Badge>}
    </label>
  );
}

export function RoutineDraftForm({
  mode,
  backHref,
  projects,
  repoOptions,
  form,
  changedFields,
  aiNotice,
  canUndoAi,
  schedulePreview,
  agentOpen,
  routineRunning,
  submitting,
  validationError,
  saveError,
  chatColumns,
  mobileHidden,
  onToggleAgentOpen,
  onDismissAiNotice,
  onUndoAi,
  onUpdateField,
  onUpdateScheduleField,
  onSelectIntervalPreset,
  onProjectChange,
  onToggleDay,
  onAgentToolChange,
  onAgentModelChange,
  onSave,
}: {
  mode: "create" | "edit";
  backHref: string;
  projects: Project[] | null;
  repoOptions: string[];
  form: RoutineDraftFormState;
  changedFields: DraftFieldKey[];
  aiNotice: string;
  canUndoAi: boolean;
  schedulePreview: { ok: true; summary: string } | { ok: false; error: string };
  agentOpen: boolean;
  routineRunning: boolean;
  submitting: "save" | "run" | null;
  validationError: string;
  saveError: string;
  chatColumns: boolean;
  mobileHidden: boolean;
  onToggleAgentOpen: () => void;
  onDismissAiNotice: () => void;
  onUndoAi: () => void;
  onUpdateField: <K extends keyof RoutineDraftFormState>(
    key: K,
    value: RoutineDraftFormState[K],
    diffKey?: DraftFieldKey,
  ) => void;
  onUpdateScheduleField: <K extends keyof ScheduleFormState>(key: K, value: ScheduleFormState[K]) => void;
  onSelectIntervalPreset: (value: string, unit: IntervalUnit) => void;
  onProjectChange: (projectId: string) => void;
  onToggleDay: (day: number) => void;
  onAgentToolChange: (tool: string) => void;
  onAgentModelChange: (model: string, keepEffortCheck: (currentEffort: string) => boolean) => void;
  onSave: (runNow: boolean) => void;
}) {
  const isHighlighted = (key: DraftFieldKey) => changedFields.includes(key);
  const fieldWrap = (key: DraftFieldKey) =>
    isHighlighted(key) ? "rounded-lg border border-primary-300 bg-primary-50 p-2.5 transition-colors" : "";

  const draftPanelStatus = changedFields.length > 0
    ? { label: "AI 반영됨", status: "info" as const }
    : mode === "edit"
      ? { label: "저장된 설정", status: "draft" as const }
      : { label: "직접 작성", status: "draft" as const };

  return (
    <Card
      className={cn(
        "p-4 sm:p-6",
        chatColumns && "lg:col-span-7",
        mobileHidden && "hidden lg:block",
      )}
    >
      <div className="space-y-5">
        <div className="flex flex-wrap items-center justify-between gap-2 border-b border-border pb-3">
          <div className="flex flex-wrap items-center gap-2">
            <h3 className="text-base font-bold text-text-main">루틴 설정 초안</h3>
            <Badge status={draftPanelStatus.status}>{draftPanelStatus.label}</Badge>
          </div>
          <label className="inline-flex cursor-pointer items-center gap-2 text-xs font-medium text-text-main">
            <input
              type="checkbox"
              className="h-4 w-4 accent-primary"
              checked={form.enabled}
              onChange={(e) => onUpdateField("enabled", e.target.checked, "enabled")}
            />
            활성화
          </label>
        </div>

        {aiNotice && (
          <div className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-primary-200 bg-primary-50 px-3 py-2 text-xs text-primary-900">
            <div className="flex items-center gap-2 font-medium">
              <CheckCircle2 className="h-4 w-4 shrink-0 text-primary" aria-hidden />
              <span>{aiNotice}</span>
            </div>
            <div className="flex items-center gap-2">
              {canUndoAi && (
                <Button size="sm" variant="secondary" onClick={onUndoAi}>
                  <Undo2 className="h-3.5 w-3.5" aria-hidden />
                  이전 값으로 되돌리기
                </Button>
              )}
              <Button size="sm" variant="secondary" onClick={onDismissAiNotice}>
                확인
              </Button>
            </div>
          </div>
        )}

        <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
          <div className={fieldWrap("name")}>
            <FieldLabel htmlFor="builder-name" label="이름" required highlighted={isHighlighted("name")} />
            <Input
              id="builder-name"
              value={form.name}
              maxLength={120}
              placeholder="예: 매일 오전 오픈 PR 요약"
              onChange={(e) => onUpdateField("name", e.target.value, "name")}
            />
          </div>
          <div className={fieldWrap("description")}>
            <FieldLabel htmlFor="builder-description" label="설명" highlighted={isHighlighted("description")} />
            <Input
              id="builder-description"
              value={form.description}
              maxLength={2000}
              placeholder="무엇을 점검하고 보고하는 루틴인지 간단히 적어 주세요"
              onChange={(e) => onUpdateField("description", e.target.value, "description")}
            />
          </div>
        </div>

        <RoutineScheduleSection
          schedule={form.schedule}
          preview={schedulePreview}
          highlighted={isHighlighted("schedule")}
          onUpdateSchedule={onUpdateScheduleField}
          onSelectIntervalPreset={onSelectIntervalPreset}
          onToggleDay={onToggleDay}
        />

        <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
          <div className={fieldWrap("project")}>
            <FieldLabel htmlFor="builder-project" label="연결 프로젝트" highlighted={isHighlighted("project")} />
            <Select
              id="builder-project"
              value={form.projectId}
              onChange={(e) => onProjectChange(e.target.value)}
              className="w-full"
            >
              <option value="">전체 / 없음 (공용 작업공간)</option>
              {form.projectId && !(projects ?? []).some((p) => p.id === form.projectId) && (
                <option value={form.projectId}>{form.projectId}</option>
              )}
              {(projects ?? []).map((p) => (
                <option key={p.id} value={p.id}>{p.name}</option>
              ))}
            </Select>
          </div>
          <div className={fieldWrap("repo")}>
            <FieldLabel htmlFor="builder-repo" label="연결 레포" highlighted={isHighlighted("repo")} />
            <Select
              id="builder-repo"
              value={form.repo}
              onChange={(e) => onUpdateField("repo", e.target.value, "repo")}
              className="w-full"
            >
              <option value="">전체 / 없음</option>
              {repoOptions.map((nameOption) => (
                <option key={nameOption} value={nameOption}>{nameOption}</option>
              ))}
            </Select>
          </div>
        </div>

        <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
          <div className={fieldWrap("notifyMode")}>
            <FieldLabel htmlFor="builder-notify" label="알림 정책" highlighted={isHighlighted("notifyMode")} />
            <Select
              id="builder-notify"
              value={form.notifyMode}
              onChange={(e) => onUpdateField("notifyMode", e.target.value as RoutineDraftFormState["notifyMode"], "notifyMode")}
              className="w-full"
            >
              {(Object.keys(NOTIFY_MODE_INFO) as (keyof typeof NOTIFY_MODE_INFO)[]).map((k) => (
                <option key={k} value={k}>{NOTIFY_MODE_INFO[k].label}</option>
              ))}
            </Select>
            <p className="mt-1 text-xs text-text-muted">{NOTIFY_MODE_INFO[form.notifyMode].description}</p>
          </div>
          <div className={fieldWrap("timeoutMin")}>
            <FieldLabel htmlFor="builder-timeout" label="타임아웃 (분, 1~120)" highlighted={isHighlighted("timeoutMin")} />
            <Input
              id="builder-timeout"
              type="number"
              min={1}
              max={120}
              value={form.timeoutMin}
              onChange={(e) => onUpdateField("timeoutMin", e.target.value, "timeoutMin")}
            />
          </div>
        </div>

        <RoutineAgentSection
          open={agentOpen}
          onToggleOpen={onToggleAgentOpen}
          highlighted={isHighlighted("agent")}
          agentTool={form.agentTool}
          agentModel={form.agentModel}
          agentEffort={form.agentEffort}
          agentUltracode={form.agentUltracode}
          onToolChange={onAgentToolChange}
          onModelChange={onAgentModelChange}
          onCustomModelChange={(model) => onUpdateField("agentModel", model, "agent")}
          onEffortChange={(effort) => onUpdateField("agentEffort", effort, "agent")}
          onUltracodeChange={(checked) => onUpdateField("agentUltracode", checked, "agent")}
        />

        <div className={fieldWrap("prompt")}>
          <FieldLabel htmlFor="builder-prompt" label="실행 프롬프트" required highlighted={isHighlighted("prompt")} />
          <textarea
            id="builder-prompt"
            value={form.prompt}
            maxLength={32000}
            onChange={(e) => onUpdateField("prompt", e.target.value, "prompt")}
            placeholder="에이전트가 주기적으로 수행할 점검·요약 지시를 입력하세요. 변경 사항이 없을 때 알림을 건너뛰려면 마지막 줄에 [NO_ALERT]를 출력하도록 지시할 수 있습니다."
            className={cn(
              "ui-field min-h-[11rem] w-full py-2.5 font-mono text-xs leading-relaxed",
              "placeholder:font-sans placeholder:text-text-muted",
            )}
          />
        </div>

        {(validationError || saveError) && (
          <p role="alert" className="text-sm text-danger-700">{validationError || saveError}</p>
        )}

        <div className="flex flex-wrap items-center justify-end gap-2 border-t border-border pt-4">
          <a href={backHref} className="ui-button ui-button-md ui-button-secondary">
            취소
          </a>
          <Button
            variant="secondary"
            disabled={submitting !== null || (mode === "edit" && routineRunning)}
            loading={submitting === "run"}
            onClick={() => onSave(true)}
          >
            <Play className="h-4 w-4" aria-hidden />
            저장 후 바로 실행
          </Button>
          <Button
            variant="primary"
            disabled={submitting !== null}
            loading={submitting === "save"}
            onClick={() => onSave(false)}
          >
            {mode === "edit" ? "수정 반영" : "자동화 저장"}
          </Button>
        </div>
      </div>
    </Card>
  );
}
