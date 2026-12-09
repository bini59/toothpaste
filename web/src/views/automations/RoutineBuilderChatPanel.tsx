import { useEffect, useRef, useState } from "react";
import { Bot, RotateCcw, Send, Sparkles, Square } from "lucide-react";
import Markdown from "react-markdown";
import remarkBreaks from "remark-breaks";
import remarkGfm from "remark-gfm";
import { md } from "../../components/markdown";
import { ago } from "../../lib";
import type { RoutineBuilderMessage, RoutineDraft } from "../../types";
import { Badge, Button, Card, cn } from "../../ui";
import { BUILDER_CREATE_EXAMPLES, BUILDER_EDIT_EXAMPLES, parseBuilderMessageText } from "./builderHelpers";

function ElapsedSeconds({ since }: { since: string }) {
  const [, tick] = useState(0);
  useEffect(() => {
    const iv = setInterval(() => tick((n) => n + 1), 1000);
    return () => clearInterval(iv);
  }, []);
  const s = Math.max(0, Math.floor((Date.now() - new Date(since).getTime()) / 1000));
  return <span className="tabular-nums">{s < 60 ? `${s}초` : `${Math.floor(s / 60)}분 ${s % 60}초`} 경과</span>;
}

function BuilderMessageItem({
  message,
  busyLog,
  onApplyDraft,
}: {
  message: RoutineBuilderMessage;
  busyLog?: string;
  onApplyDraft: (draft: Partial<RoutineDraft>) => void;
}) {
  if (message.role === "user") {
    return (
      <div className="flex justify-end">
        <div className="min-w-0 max-w-[85%] rounded-lg bg-primary-50 px-3 py-2 text-text-main">
          <div data-md className="break-words [&>:first-child]:mt-0 [&>:last-child]:mb-0">
            <Markdown remarkPlugins={[remarkGfm, remarkBreaks]} components={md}>{message.text ?? ""}</Markdown>
          </div>
        </div>
      </div>
    );
  }

  if (message.text === null) {
    return (
      <div className="max-w-[90%] rounded-lg border border-border bg-surface px-3 py-2 text-text-muted">
        <p className="flex items-center gap-2 text-xs font-medium">
          <Bot className="h-4 w-4 animate-pulse text-primary" aria-hidden />
          초안을 작성하는 중… <ElapsedSeconds since={message.ts} />
        </p>
        {busyLog && (
          <details className="mt-2">
            <summary className="cursor-pointer text-xs">실행 로그</summary>
            <pre className="mt-1 max-h-48 overflow-auto whitespace-pre-wrap rounded-md border border-border bg-grey-50 p-2 font-mono text-[11px] text-text-main">
              {busyLog}
            </pre>
          </details>
        )}
      </div>
    );
  }

  const { displayMarkdown, draftBlocks } = parseBuilderMessageText(message.text);

  return (
    <div
      className={cn(
        "max-w-[90%] space-y-2 rounded-lg border bg-surface px-3 py-2 text-text-main",
        message.failed ? "border-danger-200" : "border-border",
      )}
    >
      {displayMarkdown && (
        <div data-md className="min-w-0 break-words [&>:first-child]:mt-0 [&>:last-child]:mb-0">
          <Markdown remarkPlugins={[remarkGfm, remarkBreaks]} components={md}>{displayMarkdown}</Markdown>
        </div>
      )}

      {draftBlocks.map((block, idx) => (
        <div key={idx} className="rounded-lg border border-border bg-grey-50 p-2.5 text-xs">
          <div className="flex flex-wrap items-center justify-between gap-2">
            {block.valid ? (
              <Badge status={block.applied ? "success" : "info"}>
                {block.applied ? "초안에 반영됨" : "이전 초안"}
              </Badge>
            ) : (
              <Badge status="warning">초안 형식 오류</Badge>
            )}
            {block.valid && block.draft && (
              <Button size="sm" variant="secondary" onClick={() => onApplyDraft(block.draft!)}>
                이 초안 다시 적용
              </Button>
            )}
          </div>
          {block.valid && block.draft && (
            <div className="mt-1.5 space-y-0.5 text-text-main">
              <div className="font-semibold">{block.draft.name}</div>
              {block.scheduleSummary && <div className="text-text-muted">주기: {block.scheduleSummary}</div>}
            </div>
          )}
          <details className="mt-1.5">
            <summary className="cursor-pointer text-[11px] text-text-muted">초안 JSON 보기</summary>
            <pre className="mt-1 max-h-48 overflow-auto whitespace-pre-wrap rounded border border-border bg-surface p-2 font-mono text-[11px] text-text-main">
              {block.rawJson}
            </pre>
          </details>
        </div>
      ))}

      <p className="text-[11px] text-text-muted">
        {message.agent ?? "agent"} · {ago(message.finished_at ?? message.ts)}
        {message.failed && <span className="text-danger-700"> · 중단됨</span>}
      </p>
    </div>
  );
}

export function RoutineBuilderChatPanel({
  mode,
  mobileHidden,
  chatId,
  messages,
  busyLog,
  hasBusyFromServer,
  isChatBusy,
  inputText,
  sendingText,
  stoppingChat,
  chatError,
  onInputChange,
  onSend,
  onStop,
  onReset,
  onApplyDraft,
}: {
  mode: "create" | "edit";
  mobileHidden: boolean;
  chatId: string | null;
  messages: RoutineBuilderMessage[];
  busyLog?: string;
  hasBusyFromServer: boolean;
  isChatBusy: boolean;
  inputText: string;
  sendingText: string | null;
  stoppingChat: boolean;
  chatError: string;
  onInputChange: (value: string) => void;
  onSend: (rawText?: string) => void;
  onStop: () => void;
  onReset: () => void;
  onApplyDraft: (draft: Partial<RoutineDraft>) => void;
}) {
  const messagesEndRef = useRef<HTMLDivElement>(null);
  const lastMessageText = messages.at(-1)?.text ?? null;

  useEffect(() => {
    void messages.length;
    void lastMessageText;
    void sendingText;
    messagesEndRef.current?.scrollIntoView({ block: "end" });
  }, [messages.length, lastMessageText, sendingText]);

  const examples = mode === "edit" ? BUILDER_EDIT_EXAMPLES : BUILDER_CREATE_EXAMPLES;

  return (
    <Card
      className={cn(
        "flex-col overflow-hidden lg:col-span-5 lg:h-[46rem]",
        mobileHidden ? "hidden lg:flex" : "flex h-[38rem]",
      )}
    >
      <div className="flex items-center justify-between gap-2 border-b border-border bg-grey-50 px-4 py-3">
        <div className="flex items-center gap-2">
          <Sparkles className="h-4 w-4 text-primary" aria-hidden />
          <span className="text-sm font-bold text-text-main">AI 자동화 빌더</span>
          {isChatBusy && <Badge status="info">응답 중</Badge>}
        </div>
        {messages.length > 0 && !isChatBusy && (
          <Button size="sm" variant="secondary" onClick={onReset}>
            <RotateCcw className="h-3.5 w-3.5" aria-hidden />
            새 대화
          </Button>
        )}
      </div>

      <div className="min-h-0 flex-1 space-y-3 overflow-y-auto p-4 text-sm">
        {messages.length === 0 && sendingText === null ? (
          <div className="space-y-4">
            <div className="rounded-lg border border-border bg-grey-50 p-3 text-xs leading-relaxed text-text-muted">
              {mode === "edit"
                ? "이 자동화의 현재 설정이 AI 컨텍스트에 포함되어 있어요. 바꾸고 싶은 주기, 알림 조건, 작업 내용을 자연어로 말해 주세요."
                : "어떤 주기마다 무엇을 점검하거나 요약할지 편하게 설명해 주세요. AI가 오른쪽 설정 초안을 채워 드립니다."}
            </div>

            <div className="space-y-2">
              <div className="text-xs font-semibold text-text-main">예시 프롬프트</div>
              <div className="flex flex-col gap-2">
                {examples.map((example) => (
                  <button
                    key={example}
                    type="button"
                    disabled={isChatBusy}
                    onClick={() => onSend(example)}
                    className="cursor-pointer rounded-lg border border-border bg-surface px-3 py-2 text-left text-xs font-medium text-text-main transition-colors hover:border-primary-300 hover:bg-primary-50 disabled:cursor-not-allowed disabled:opacity-50"
                  >
                    {example}
                  </button>
                ))}
              </div>
            </div>
          </div>
        ) : (
          <>
            {messages.map((m) => (
              <BuilderMessageItem
                key={m.id}
                message={m}
                busyLog={busyLog}
                onApplyDraft={onApplyDraft}
              />
            ))}
            {sendingText !== null && !hasBusyFromServer && (
              <div className="flex justify-end">
                <div className="max-w-[85%] rounded-lg bg-primary-50 px-3 py-2 text-text-main">
                  <div data-md className="break-words [&>:first-child]:mt-0 [&>:last-child]:mb-0">
                    <Markdown remarkPlugins={[remarkGfm, remarkBreaks]} components={md}>{sendingText}</Markdown>
                  </div>
                </div>
              </div>
            )}
          </>
        )}
        <div ref={messagesEndRef} />
      </div>

      <div className="border-t border-border bg-surface p-3">
        {chatError && <p role="alert" className="mb-2 text-xs text-danger-700">{chatError}</p>}
        <div className="flex items-end gap-2">
          <textarea
            aria-label="자동화 빌더 메시지"
            rows={2}
            value={inputText}
            disabled={isChatBusy}
            placeholder={mode === "edit" ? "어떻게 수정할까요? (Enter 전송 · Shift+Enter 줄바꿈)" : "원하는 자동화를 설명하세요 (Enter 전송 · Shift+Enter 줄바꿈)"}
            onChange={(e) => onInputChange(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing && e.keyCode !== 229) {
                e.preventDefault();
                onSend();
              }
            }}
            className="ui-field min-h-10 flex-1 resize-none py-2 text-sm disabled:cursor-not-allowed disabled:opacity-60"
          />
          {isChatBusy ? (
            <Button
              variant="secondary"
              onClick={onStop}
              loading={stoppingChat}
              disabled={!chatId}
              className="shrink-0 text-danger-700"
            >
              <Square className="h-3.5 w-3.5" aria-hidden />
              멈추기
            </Button>
          ) : (
            <Button
              onClick={() => onSend()}
              disabled={!inputText.trim()}
              className="shrink-0"
            >
              <Send className="h-3.5 w-3.5" aria-hidden />
              보내기
            </Button>
          )}
        </div>
      </div>
    </Card>
  );
}
