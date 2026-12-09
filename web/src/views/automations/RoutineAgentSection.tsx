import { useEffect, useState } from "react";
import { ChevronDown, ChevronRight } from "lucide-react";
import { Select } from "../../components/Select";
import { Badge, Input, cn } from "../../ui";
import { useAgentModels } from "../settings/useConfig";
import { AGENT_EFFORTS_BY_TOOL, AGENT_TOOLS } from "./builderHelpers";

export function RoutineAgentSection({
  open,
  onToggleOpen,
  highlighted,
  agentTool,
  agentModel,
  agentEffort,
  agentUltracode,
  onToolChange,
  onModelChange,
  onCustomModelChange,
  onEffortChange,
  onUltracodeChange,
}: {
  open: boolean;
  onToggleOpen: () => void;
  highlighted: boolean;
  agentTool: string;
  agentModel: string;
  agentEffort: string;
  agentUltracode: boolean;
  onToolChange: (tool: string) => void;
  onModelChange: (model: string, keepEffortCheck: (currentEffort: string) => boolean) => void;
  onCustomModelChange: (model: string) => void;
  onEffortChange: (effort: string) => void;
  onUltracodeChange: (checked: boolean) => void;
}) {
  const [customModelTyping, setCustomModelTyping] = useState(false);
  const { models: agentModels, loading: modelsLoading, error: modelsError } = useAgentModels(open);

  useEffect(() => {
    void agentTool;
    setCustomModelTyping(false);
  }, [agentTool]);

  const toolKey = agentTool || "codex";
  const listedModels = agentModels?.[toolKey] ?? [];
  const selectedModelMeta = listedModels.find((m) => m.id === agentModel);
  const effortOptions = selectedModelMeta?.efforts?.length
    ? selectedModelMeta.efforts
    : (AGENT_EFFORTS_BY_TOOL[toolKey] ?? AGENT_EFFORTS_BY_TOOL.codex ?? []);
  const showCustomModelInput = Boolean(
    agentTool !== "agy" && (customModelTyping || (!modelsLoading && Boolean(agentModel) && !selectedModelMeta)),
  );

  return (
    <div className={cn("overflow-hidden rounded-lg border", highlighted ? "border-primary-300 bg-primary-50" : "border-border")}>
      <button
        type="button"
        aria-expanded={open}
        onClick={onToggleOpen}
        className="flex w-full cursor-pointer items-center justify-between gap-2 bg-grey-50 px-3.5 py-2.5 text-left text-xs font-semibold text-text-main hover:bg-grey-100"
      >
        <span className="flex items-center gap-2">
          {open ? <ChevronDown className="h-4 w-4 text-text-muted" aria-hidden /> : <ChevronRight className="h-4 w-4 text-text-muted" aria-hidden />}
          에이전트 설정 오버라이드 (선택)
          {highlighted && <Badge status="info">AI 변경</Badge>}
        </span>
        <span className="font-normal text-text-muted">
          {agentTool || agentModel || agentEffort
            ? [agentTool || "기본 도구", agentModel, agentEffort].filter(Boolean).join(" / ")
            : "전역 설정 따름"}
        </span>
      </button>

      {open && (
        <div className="space-y-3 border-t border-border bg-surface p-3.5">
          <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
            <div>
              <label htmlFor="builder-agent-tool" className="mb-1 block text-xs font-medium text-text-muted">도구</label>
              <Select
                id="builder-agent-tool"
                value={agentTool}
                onChange={(e) => {
                  setCustomModelTyping(false);
                  onToolChange(e.target.value);
                }}
                className="w-full"
              >
                <option value="">전역 설정 따름</option>
                {AGENT_TOOLS.map((t) => (
                  <option key={t} value={t}>{t}</option>
                ))}
              </Select>
            </div>
            <div>
              <label htmlFor="builder-agent-model" className="mb-1 block text-xs font-medium text-text-muted">모델</label>
              <Select
                id="builder-agent-model"
                value={showCustomModelInput ? "__typed" : agentModel}
                onChange={(e) => {
                  const val = e.target.value;
                  if (val === "__typed") {
                    setCustomModelTyping(true);
                    return;
                  }
                  setCustomModelTyping(false);
                  const m = listedModels.find((item) => item.id === val);
                  const okEfforts = m?.efforts?.length ? m.efforts : (AGENT_EFFORTS_BY_TOOL[toolKey] ?? []);
                  onModelChange(
                    val,
                    (currentEffort) => Boolean(currentEffort && okEfforts.includes(currentEffort) && !(toolKey === "agy" && m?.default_effort)),
                  );
                }}
                className="w-full"
              >
                <option value="">{modelsLoading ? "목록 불러오는 중…" : "CLI 기본 모델"}</option>
                {listedModels.map((m) => (
                  <option key={m.id} value={m.id}>{m.name === m.id ? m.id : `${m.name} (${m.id})`}</option>
                ))}
                {agentTool === "agy" && agentModel && !selectedModelMeta && (
                  <option value={agentModel} disabled={!modelsLoading}>
                    {modelsLoading ? agentModel : `${agentModel} (현재 목록에 없음)`}
                  </option>
                )}
                {agentTool !== "agy" && <option value="__typed">직접 입력…</option>}
              </Select>
              {showCustomModelInput && (
                <Input
                  aria-label="모델 이름 직접 입력"
                  value={agentModel}
                  placeholder={agentTool === "claude" ? "claude-opus-4-6" : "모델 ID"}
                  onChange={(e) => onCustomModelChange(e.target.value)}
                  className="mt-2"
                />
              )}
              {modelsError && agentTool && <p className="mt-1 text-[11px] text-text-muted">모델 목록 조회 실패 · 직접 입력을 사용하세요.</p>}
            </div>
            <div>
              <label htmlFor="builder-agent-effort" className="mb-1 block text-xs font-medium text-text-muted">추론 강도</label>
              <Select
                id="builder-agent-effort"
                value={agentEffort}
                disabled={Boolean(toolKey === "agy" && selectedModelMeta?.default_effort)}
                onChange={(e) => onEffortChange(e.target.value)}
                className="w-full"
              >
                <option value="">CLI 설정 따름</option>
                {effortOptions.map((eff) => (
                  <option key={eff} value={eff}>{eff}</option>
                ))}
              </Select>
            </div>
          </div>
          {(agentTool === "claude" || agentUltracode) && (
            <label className="inline-flex cursor-pointer items-center gap-2 text-xs text-text-main">
              <input
                type="checkbox"
                className="h-4 w-4 accent-primary"
                checked={agentUltracode}
                onChange={(e) => onUltracodeChange(e.target.checked)}
              />
              ultracode 사용 {agentTool === "claude" ? "(Claude 전용)" : "(전역 도구가 claude일 때 적용)"}
            </label>
          )}
        </div>
      )}
    </div>
  );
}
