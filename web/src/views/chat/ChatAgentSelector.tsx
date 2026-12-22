import { useEffect, useState } from "react";
import { RotateCcw } from "lucide-react";
import { Select } from "../../components/Select";
import type { AgentConf } from "../../types/config";
import { Badge, Button, Input } from "../../ui";
import { useAgentModels, useConfig } from "../settings/useConfig";
import {
  availableChatEfforts,
  buildChatAgentEffortChange,
  buildChatAgentModelChange,
  buildChatAgentToolChange,
  chatAgentTools,
  hasConversationAgentOverride,
  resolveEffectiveChatAgent,
} from "./chatAgentHelpers";
import type { ChatConversation } from "./types";

export interface ChatAgentSelectorProps {
  conversation: ChatConversation;
  busy: boolean;
  compacting: boolean;
  sending: boolean;
  saving: boolean;
  pathOk: boolean;
  onChange: (agent: AgentConf | null) => Promise<boolean>;
}

export function ChatAgentSelector({
  conversation,
  busy,
  compacting,
  sending,
  saving,
  pathOk,
  onChange,
}: ChatAgentSelectorProps) {
  const { c: config } = useConfig();
  const { models: agentModels, loading: modelsLoading, error: modelsError } = useAgentModels(true);

  const effective = resolveEffectiveChatAgent(conversation, config?.config.global);
  const isCustomOverride = hasConversationAgentOverride(conversation);
  const tools = chatAgentTools(config?.agents);
  const models = agentModels?.[effective.tool] ?? [];
  const waitingModels = modelsLoading && models.length === 0;
  const listedModel = effective.model ? models.find((m) => m.id === effective.model) : undefined;
  const { efforts, pinnedEffort } = availableChatEfforts(
    effective.tool,
    effective.model,
    models,
    config?.agent_efforts,
  );

  const [typingCustom, setTypingCustom] = useState(false);
  const [customDraft, setCustomDraft] = useState(effective.model ?? "");

  useEffect(() => {
    void effective.tool;
    void conversation.id;
    setTypingCustom(false);
    setCustomDraft(effective.model ?? "");
  }, [effective.tool, effective.model, conversation.id]);

  const isCustomModel =
    effective.tool !== "agy" &&
    (typingCustom || (!waitingModels && Boolean(effective.model) && !listedModel));

  const locked = busy || compacting || sending || saving || !pathOk;
  const disabledReason = compacting
    ? "대화를 압축하는 중에는 모델을 바꿀 수 없어요"
    : busy || sending
      ? "응답 생성 중에는 모델을 바꿀 수 없어요"
      : !pathOk
        ? "레포 경로를 확인할 수 없어 모델을 바꿀 수 없어요"
        : undefined;

  const handleToolChange = (nextTool: string) => {
    if (!nextTool || nextTool === effective.tool || locked) return;
    setTypingCustom(false);
    void onChange(buildChatAgentToolChange(nextTool));
  };

  const handleModelSelect = (val: string) => {
    if (locked) return;
    if (val === "__typed") {
      setTypingCustom(true);
      setCustomDraft(effective.model ?? "");
      return;
    }
    setTypingCustom(false);
    void onChange(buildChatAgentModelChange(effective, val, models, config?.agent_efforts));
  };

  const handleApplyCustomModel = async () => {
    if (locked) return;
    const trimmed = customDraft.trim();
    if (trimmed === (effective.model ?? "")) {
      setTypingCustom(false);
      return;
    }
    const ok = await onChange(buildChatAgentModelChange(effective, trimmed, models, config?.agent_efforts));
    if (ok) setTypingCustom(false);
  };

  const handleEffortChange = (nextEffort: string) => {
    if (locked) return;
    void onChange(buildChatAgentEffortChange(effective, nextEffort));
  };

  const handleResetDefault = () => {
    if (locked || !isCustomOverride) return;
    setTypingCustom(false);
    void onChange(null);
  };

  return (
    <div
      className="flex flex-wrap items-center gap-1.5 border-t border-border bg-grey-50 px-3 py-1.5 text-xs"
      title={disabledReason}
    >
      <span className="font-medium text-text-muted">대화 모델</span>

      <Select
        size="sm"
        aria-label="대화 도구"
        disabled={locked}
        value={effective.tool}
        onChange={(e) => handleToolChange(e.target.value)}
        className="w-28"
      >
        {tools.map((t) => (
          <option key={t} value={t}>
            {t}
          </option>
        ))}
        {!tools.includes(effective.tool) && (
          <option value={effective.tool}>{effective.tool}</option>
        )}
      </Select>

      <Select
        size="sm"
        aria-label="대화 모델"
        disabled={locked}
        value={isCustomModel ? "__typed" : effective.model ?? ""}
        onChange={(e) => handleModelSelect(e.target.value)}
        title={modelsError ? "모델 목록을 불러오지 못했어요 · 직접 입력할 수 있어요" : undefined}
        className="min-w-36 max-w-72"
      >
        <option value="">{waitingModels ? "목록 불러오는 중…" : "CLI 기본 모델"}</option>
        {models.map((m) => (
          <option key={m.id} value={m.id}>
            {m.name === m.id ? m.id : `${m.name} (${m.id})`}
          </option>
        ))}
        {waitingModels && effective.model && !listedModel && (
          <option value={effective.model}>{effective.model}</option>
        )}
        {effective.tool === "agy" ? (
          !waitingModels && effective.model && !listedModel && (
            <option value={effective.model} disabled>
              {effective.model} (현재 목록에 없음)
            </option>
          )
        ) : (
          <option value="__typed">직접 입력…</option>
        )}
      </Select>

      {isCustomModel && (
        <div className="flex items-center gap-1">
          <Input
            aria-label="대화 모델 직접 입력"
            disabled={locked}
            value={customDraft}
            placeholder={effective.tool === "claude" ? "claude-opus-4-6" : "모델 ID"}
            onChange={(e) => setCustomDraft(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter" && !e.nativeEvent.isComposing) {
                e.preventDefault();
                void handleApplyCustomModel();
              } else if (e.key === "Escape") {
                setTypingCustom(false);
                setCustomDraft(effective.model ?? "");
              }
            }}
            className="h-8 w-40 px-2 text-xs"
          />
          <Button
            size="sm"
            variant="secondary"
            disabled={locked || customDraft.trim() === (effective.model ?? "")}
            onClick={() => void handleApplyCustomModel()}
          >
            적용
          </Button>
        </div>
      )}

      {pinnedEffort ? (
        <Badge status="draft" title="이 모델은 추론 강도가 고정돼 있어요">
          추론: {pinnedEffort}
        </Badge>
      ) : efforts.length > 0 ? (
        <Select
          size="sm"
          aria-label="대화 추론 강도"
          disabled={locked}
          value={effective.effort ?? ""}
          onChange={(e) => handleEffortChange(e.target.value)}
          className="w-28"
        >
          <option value="">추론: 기본</option>
          {efforts.map((eff) => (
            <option key={eff} value={eff}>
              {eff}
            </option>
          ))}
          {effective.effort && !efforts.includes(effective.effort) && (
            <option value={effective.effort}>{effective.effort}</option>
          )}
        </Select>
      ) : null}

      {isCustomOverride ? (
        <>
          <Badge status="info">이 대화 설정</Badge>
          <Button
            size="sm"
            variant="secondary"
            disabled={locked}
            title="전역 대화 기본 에이전트(설정 → 에이전트 → 대화)로 되돌려요"
            onClick={handleResetDefault}
          >
            <RotateCcw className="h-3.5 w-3.5" /> 기본값으로
          </Button>
        </>
      ) : (
        <Badge status="draft" title="설정 → 에이전트 → 대화 기본값을 따르고 있어요">
          기본값
        </Badge>
      )}

      {saving ? (
        <span role="status" className="text-text-muted">
          저장 중…
        </span>
      ) : (busy || compacting || sending) ? (
        <span role="status" className="text-text-muted">
          {disabledReason}
        </span>
      ) : null}
    </div>
  );
}
