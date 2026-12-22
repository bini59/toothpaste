import { useState } from "react";
import { Check, HelpCircle, Send, Sparkles } from "lucide-react";
import { Badge, Button, Input, cn } from "../../ui";
import {
  areAllQuestionsAnswered,
  buildRecommendedAnswers,
  formatClarifyAnswers,
  hasAllRecommendations,
  type ClarifyAnswerMap,
  type ClarifyBlock,
  type ClarifyQuestion,
  type ClarifyQuestionAnswer,
} from "./clarify";

const EMPTY_ANSWER: ClarifyQuestionAnswer = { selected: [], custom: "" };

type ClarifyInactiveReason = "completed" | "running" | "unavailable";

export interface ClarifyCardProps {
  block: ClarifyBlock;
  /** Interactive only when this assistant message is the latest in the thread and no turn is running. */
  active: boolean;
  /** Reason shown on the badge when inactive. */
  inactiveReason?: ClarifyInactiveReason;
  onSubmit?: (formattedText: string) => Promise<boolean | undefined> | boolean | undefined;
}

const INACTIVE_LABEL: Record<ClarifyInactiveReason, string> = {
  completed: "확인 완료",
  running: "응답 진행 중",
  unavailable: "응답 불가",
};

export function ClarifyCard({ block, active, inactiveReason = "completed", onSubmit }: ClarifyCardProps) {
  const [answers, setAnswers] = useState<ClarifyAnswerMap>({});
  const [submittingMode, setSubmittingMode] = useState<"submit" | "recommend" | null>(null);
  const submitting = submittingMode !== null;

  const isInteractive = active && Boolean(onSubmit);

  if (!isInteractive) {
    return (
      <details
        data-clarify-card="inactive"
        className="mt-2 rounded-lg border border-border bg-grey-50 p-2.5 text-xs"
      >
        <summary className="flex cursor-pointer flex-wrap items-center justify-between gap-2 select-none">
          <span className="flex min-w-0 items-center gap-1.5">
            <HelpCircle className="h-3.5 w-3.5 shrink-0 text-text-muted" aria-hidden />
            <span className="font-semibold text-text-main">{block.title}</span>
            <span className="text-[11px] text-text-muted">질문 {block.questions.length}개</span>
          </span>
          <Badge status="draft">{INACTIVE_LABEL[inactiveReason]}</Badge>
        </summary>
        <div className="mt-2 space-y-2 border-t border-border pt-2">
          {block.questions.map((q) => (
            <div key={q.id} className="space-y-1">
              <p className="font-medium text-text-main">{q.question}</p>
              <ul className="space-y-0.5 pl-4 text-[11px] text-text-muted">
                {q.options.map((opt) => (
                  <li key={opt.label} className="list-disc">
                    <span className="text-text-main">{opt.label}</span>
                    {opt.recommended && <span className="ml-1 text-info-700">(추천)</span>}
                    {opt.description && <span className="ml-1">— {opt.description}</span>}
                  </li>
                ))}
              </ul>
            </div>
          ))}
        </div>
      </details>
    );
  }

  const allAnswered = areAllQuestionsAnswered(block, answers);
  const showRecommendAll = hasAllRecommendations(block);

  const handleSelectOption = (q: ClarifyQuestion, label: string) => {
    setAnswers((prev) => {
      const cur = prev[q.id] ?? EMPTY_ANSWER;
      if (q.multi) {
        const exists = cur.selected.includes(label);
        const nextSelected = exists
          ? cur.selected.filter((item) => item !== label)
          : [...cur.selected, label];
        return { ...prev, [q.id]: { ...cur, selected: nextSelected } };
      }
      return { ...prev, [q.id]: { selected: [label], custom: "" } };
    });
  };

  const handleCustomChange = (q: ClarifyQuestion, value: string) => {
    setAnswers((prev) => {
      const cur = prev[q.id] ?? EMPTY_ANSWER;
      if (q.multi) {
        return { ...prev, [q.id]: { ...cur, custom: value } };
      }
      return {
        ...prev,
        [q.id]: { selected: value.trim() ? [] : cur.selected, custom: value },
      };
    });
  };

  const submitAnswers = async (targetAnswers: ClarifyAnswerMap, mode: "submit" | "recommend") => {
    if (!onSubmit || submitting) return;
    const text = formatClarifyAnswers(block, targetAnswers);
    if (!text) return;
    setSubmittingMode(mode);
    try {
      await onSubmit(text);
    } finally {
      setSubmittingMode(null);
    }
  };

  return (
    <div
      data-clarify-card="active"
      className="mt-2 rounded-lg border border-primary-200 bg-grey-50 p-3 text-xs"
    >
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex min-w-0 items-center gap-1.5">
          <HelpCircle className="h-4 w-4 shrink-0 text-primary" aria-hidden />
          <span className="text-sm font-semibold text-text-main">{block.title}</span>
        </div>
        <Badge status="info">응답 필요</Badge>
      </div>

      <div className="mt-2.5 space-y-2.5">
        {block.questions.map((q) => {
          const ans = answers[q.id] ?? EMPTY_ANSWER;
          return (
            <div key={q.id} className="rounded-lg border border-border bg-surface p-2.5">
              <div className="flex flex-wrap items-center justify-between gap-1.5">
                <p className="text-xs font-semibold text-text-main">{q.question}</p>
                {q.multi && <span className="text-[11px] text-text-muted">복수 선택</span>}
              </div>

              <div
                role={q.multi ? "group" : "radiogroup"}
                aria-label={q.question}
                className="mt-2 space-y-1.5"
              >
                {q.options.map((opt) => {
                  const isSelected = ans.selected.includes(opt.label);
                  return (
                    <button
                      key={opt.label}
                      type="button"
                      role={q.multi ? "checkbox" : "radio"}
                      aria-checked={isSelected}
                      disabled={submitting}
                      onClick={() => handleSelectOption(q, opt.label)}
                      className={cn(
                        "flex w-full cursor-pointer items-start gap-2 rounded-md border px-2.5 py-2 text-left transition-colors outline-none focus-visible:ring-2 focus-visible:ring-primary-200 disabled:cursor-not-allowed disabled:opacity-50",
                        isSelected
                          ? "border-primary bg-primary-50 text-text-main"
                          : "border-border bg-surface text-text-main hover:border-primary-300 hover:bg-grey-50",
                      )}
                    >
                      <span
                        aria-hidden="true"
                        className={cn(
                          "mt-0.5 flex h-4 w-4 shrink-0 items-center justify-center border",
                          q.multi ? "rounded" : "rounded-full",
                          isSelected
                            ? "border-primary bg-primary text-white"
                            : "border-grey-300 bg-surface",
                        )}
                      >
                        {isSelected && <Check className="h-3 w-3" />}
                      </span>
                      <span className="min-w-0 flex-1">
                        <span className="flex flex-wrap items-center gap-1.5 font-medium text-text-main">
                          <span>{opt.label}</span>
                          {opt.recommended && (
                            <Badge status="info" className="px-1.5 py-0 text-[10px]">
                              추천
                            </Badge>
                          )}
                        </span>
                        {opt.description && (
                          <span className="mt-0.5 block text-[11px] text-text-muted">
                            {opt.description}
                          </span>
                        )}
                      </span>
                    </button>
                  );
                })}
              </div>

              {q.allow_custom && (
                <div className="mt-2">
                  <Input
                    value={ans.custom}
                    disabled={submitting}
                    aria-label={`${q.question} 직접 입력`}
                    placeholder="직접 입력…"
                    onChange={(e) => handleCustomChange(q, e.target.value)}
                    onKeyDown={(e) => {
                      if (e.key === "Enter" && !e.nativeEvent.isComposing && allAnswered) {
                        e.preventDefault();
                        void submitAnswers(answers, "submit");
                      }
                    }}
                    className="h-8 text-xs"
                  />
                </div>
              )}
            </div>
          );
        })}
      </div>

      <div className="mt-3 flex flex-wrap items-center justify-end gap-2">
        {showRecommendAll && (
          <Button
            size="sm"
            variant="secondary"
            loading={submittingMode === "recommend"}
            disabled={submitting}
            onClick={() => void submitAnswers(buildRecommendedAnswers(block), "recommend")}
          >
            <Sparkles className="h-3.5 w-3.5" aria-hidden />
            추천대로 진행
          </Button>
        )}
        <Button
          size="sm"
          variant="primary"
          loading={submittingMode === "submit"}
          disabled={!allAnswered || submitting}
          onClick={() => void submitAnswers(answers, "submit")}
        >
          <Send className="h-3.5 w-3.5" aria-hidden />
          답변 보내기
        </Button>
      </div>
    </div>
  );
}
