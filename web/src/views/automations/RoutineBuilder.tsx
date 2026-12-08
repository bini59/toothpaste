import { ArrowLeft, Sparkles } from "lucide-react";
import { routineHref } from "../../app/navigation";
import type { Project } from "../../types";
import { Badge, Button, Card, cn } from "../../ui";
import { RoutineBuilderChatPanel } from "./RoutineBuilderChatPanel";
import { RoutineDraftForm } from "./RoutineDraftForm";
import { useRoutineBuilder } from "./useRoutineBuilder";

export function RoutineBuilder({
  mode,
  routineId,
  projects,
}: {
  mode: "create" | "edit";
  routineId?: string;
  projects: Project[] | null;
}) {
  const builder = useRoutineBuilder({ mode, routineId, projects });
  const { routine, routineLoadError, routineQuery } = builder;

  if (mode === "edit" && routineQuery.isLoading && !routine) {
    return <p role="status" className="text-sm text-text-muted">수정할 자동화 정보를 불러오는 중…</p>;
  }

  if (mode === "edit" && (routineLoadError || !routine)) {
    return (
      <Card className="space-y-3 p-5">
        <p role="alert" className="text-sm text-danger-700">
          {routineLoadError || "자동화를 찾지 못했어요."}
        </p>
        <a href="#automations" className="ui-button ui-button-sm ui-button-secondary">
          <ArrowLeft className="h-4 w-4" aria-hidden />
          내 자동화로 돌아가기
        </a>
      </Card>
    );
  }

  const backHref = mode === "edit" && routineId ? routineHref(routineId) : "#automations";
  const backLabel = mode === "edit" ? "루틴 상세로 돌아가기" : "내 자동화 목록";
  const pageTitle = mode === "edit" ? `${routine?.name ?? ""} · AI와 수정하기` : "새 자동화 만들기";

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div>
          <a href={backHref} className="inline-flex items-center gap-1 text-xs font-medium text-text-muted hover:text-primary">
            <ArrowLeft className="h-3.5 w-3.5" aria-hidden />
            {backLabel}
          </a>
          <h2 className="mt-1 text-lg font-bold text-text-main sm:text-xl">{pageTitle}</h2>
          <p className="text-xs text-text-muted">
            {mode === "edit"
              ? "현재 설정이 초안에 로드되어 있어요. AI와 대화하거나 오른쪽 폼에서 바로 수정한 뒤 저장하세요."
              : "AI와 대화하며 스케줄과 프롬프트를 설계하거나, 직접 입력으로 전환해 바로 등록할 수 있어요."}
          </p>
        </div>

        <div className="flex items-center gap-1.5" role="group" aria-label="작성 방식 선택">
          <Button
            size="sm"
            variant={builder.builderMode === "chat" ? "primary" : "secondary"}
            onClick={() => builder.setBuilderMode("chat")}
          >
            <Sparkles className="h-3.5 w-3.5" aria-hidden />
            AI와 대화
          </Button>
          <Button
            size="sm"
            variant={builder.builderMode === "direct" ? "primary" : "secondary"}
            onClick={() => builder.setBuilderMode("direct")}
          >
            직접 입력
          </Button>
        </div>
      </div>

      {builder.builderMode === "chat" && (
        <div className="grid grid-cols-2 gap-2 lg:hidden" role="tablist" aria-label="빌더 패널 전환">
          <Button
            size="sm"
            variant={builder.mobilePane === "chat" ? "primary" : "secondary"}
            onClick={() => builder.selectMobilePane("chat")}
            className="w-full"
          >
            대화
            {builder.isChatBusy && <Badge status="info">작성 중</Badge>}
          </Button>
          <Button
            size="sm"
            variant={builder.mobilePane === "draft" ? "primary" : "secondary"}
            onClick={() => builder.selectMobilePane("draft")}
            className="w-full"
          >
            설정 초안
            {builder.hasUnreadDraftUpdate && <Badge status="info">변경됨</Badge>}
          </Button>
        </div>
      )}

      <div
        className={cn(
          builder.builderMode === "chat"
            ? "grid grid-cols-1 items-start gap-5 lg:grid-cols-12"
            : "mx-auto max-w-4xl",
        )}
      >
        {builder.builderMode === "chat" && (
          <RoutineBuilderChatPanel
            mode={mode}
            mobileHidden={builder.mobilePane === "draft"}
            chatId={builder.chatId}
            messages={builder.messages}
            busyLog={builder.chatData?.busy?.log}
            hasBusyFromServer={Boolean(builder.chatData?.busy)}
            isChatBusy={builder.isChatBusy}
            inputText={builder.inputText}
            sendingText={builder.sendingText}
            stoppingChat={builder.stoppingChat}
            chatError={builder.chatError}
            onInputChange={builder.setInputText}
            onSend={(rawText) => void builder.handleSend(rawText)}
            onStop={() => void builder.handleStopChat()}
            onReset={builder.handleResetChat}
            onApplyDraft={builder.handleApplyBlockDraft}
          />
        )}

        <RoutineDraftForm
          mode={mode}
          backHref={backHref}
          projects={projects}
          repoOptions={builder.repoOptions}
          form={builder.form}
          changedFields={builder.changedFields}
          aiNotice={builder.aiNotice}
          canUndoAi={Boolean(builder.prevFormBeforeAi)}
          schedulePreview={builder.schedulePreview}
          agentOpen={builder.agentOpen}
          routineRunning={Boolean(routine?.running)}
          submitting={builder.submitting}
          validationError={builder.validationError}
          saveError={builder.saveError}
          chatColumns={builder.builderMode === "chat"}
          mobileHidden={builder.builderMode === "chat" && builder.mobilePane === "chat"}
          onToggleAgentOpen={() => builder.setAgentOpen((v) => !v)}
          onDismissAiNotice={() => builder.setAiNotice("")}
          onUndoAi={builder.handleUndoAi}
          onUpdateField={builder.updateField}
          onUpdateScheduleField={builder.updateScheduleField}
          onSelectIntervalPreset={builder.selectIntervalPreset}
          onProjectChange={builder.handleProjectChange}
          onToggleDay={builder.toggleDay}
          onAgentToolChange={builder.handleAgentToolChange}
          onAgentModelChange={builder.handleAgentModelChange}
          onSave={(runNow) => void builder.handleSave(runNow)}
        />
      </div>
    </div>
  );
}
