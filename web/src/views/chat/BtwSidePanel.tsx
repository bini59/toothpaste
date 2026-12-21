import { useCallback, useEffect, useRef, useState, type DragEvent } from "react";
import { BookmarkPlus, Check, Paperclip, Square, X } from "lucide-react";
import { ago } from "../../lib";
import type { Project } from "../../types";
import { Badge, Button, cn } from "../../ui";
import { hasDraggedFiles, hasOpenModalDialog, isLeavingDropZone } from "./chatHelpers";
import { createChatScrollTracker } from "./chatScroll";
import { Composer, type ComposerHandle } from "./Composer";
import { AgentBubble, PendingMessage, StreamingMessage, UserBubble } from "./Messages";
import type { BtwController } from "./useBtw";

export interface BtwSidePanelProps {
  project: Project;
  btw: BtwController;
}

export function BtwSidePanel({ project, btw }: BtwSidePanelProps) {
  const scrollerRef = useRef<HTMLDivElement>(null);
  const scrollTracker = useRef(createChatScrollTracker());
  const composerRef = useRef<ComposerHandle>(null);
  const [dragOver, setDragOver] = useState(false);

  const composerLocked = !btw.open || btw.running || !project.path_ok || btw.sending !== null;
  useEffect(() => {
    if (composerLocked) setDragOver(false);
  }, [composerLocked]);

  useEffect(() => {
    if (!btw.open) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || e.defaultPrevented || e.isComposing) return;
      // Do not close /btw when a native <dialog> modal (e.g. MemoryModal, ArchiveDrawer, ImageViewer) is open.
      if (typeof document !== "undefined" && document.querySelector("dialog[open]")) return;
      e.preventDefault();
      btw.close();
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [btw.open, btw.close]);

  const scrollToBottom = useCallback(() => {
    const el = scrollerRef.current;
    if (!el) return;
    el.scrollTop = Math.max(0, el.scrollHeight - el.clientHeight);
    scrollTracker.current.onProgrammaticScrollToBottom({
      scrollTop: el.scrollTop,
      clientHeight: el.clientHeight,
      scrollHeight: el.scrollHeight,
    });
  }, []);

  const msgCount = btw.messages.length;
  const liveTextLen = btw.liveTurn?.text.length ?? 0;

  useEffect(() => {
    void msgCount;
    void btw.sending;
    scrollTracker.current.onMessageCountOrSendingChange();
    scrollToBottom();
  }, [msgCount, btw.sending, scrollToBottom]);

  useEffect(() => {
    void liveTextLen;
    if (!scrollTracker.current.onLiveContentChange()) return;
    scrollToBottom();
  }, [liveTextLen, scrollToBottom]);

  const handleScroll = () => {
    const el = scrollerRef.current;
    if (!el) return;
    scrollTracker.current.onScroll({
      scrollTop: el.scrollTop,
      clientHeight: el.clientHeight,
      scrollHeight: el.scrollHeight,
    });
  };

  if (!btw.open) return null;

  const showDropHighlight = dragOver && !composerLocked;

  const handleDragOver = (e: DragEvent<HTMLElement>) => {
    if (!hasDraggedFiles(e.dataTransfer)) return;
    e.preventDefault();
    if (composerLocked || hasOpenModalDialog()) {
      e.dataTransfer.dropEffect = "none";
      setDragOver(false);
      return;
    }
    e.dataTransfer.dropEffect = "copy";
    setDragOver(true);
  };

  const handleDragLeave = (e: DragEvent<HTMLElement>) => {
    if (isLeavingDropZone(e.currentTarget, e.relatedTarget)) {
      setDragOver(false);
    }
  };

  const handleDrop = (e: DragEvent<HTMLElement>) => {
    if (!hasDraggedFiles(e.dataTransfer)) return;
    e.preventDefault();
    setDragOver(false);
    if (composerLocked || hasOpenModalDialog()) return;
    if (e.dataTransfer.files.length > 0) {
      composerRef.current?.dropFiles(e.dataTransfer.files);
    }
  };

  return (
    <aside
      aria-label="/btw 임시 사이드 패널"
      data-btw-drop-zone="true"
      onDragOver={handleDragOver}
      onDragLeave={handleDragLeave}
      onDrop={handleDrop}
      className={cn(
        "relative flex min-h-0 w-full shrink-0 flex-col border-l border-border bg-surface transition-colors lg:w-[400px] xl:w-[440px] max-lg:fixed max-lg:inset-y-0 max-lg:right-0 max-lg:z-40 max-lg:max-w-md max-lg:shadow-2xl",
        showDropHighlight && "bg-primary-50",
      )}
    >
      <header className="flex items-center justify-between gap-2 border-b border-border px-3 py-2.5">
        <div className="flex min-w-0 items-center gap-1.5">
          <Badge status="info">/btw</Badge>
          <h3 className="truncate text-sm font-bold text-text-main">임시 사이드 질문</h3>
          {btw.mode && (
            <Badge status="draft" className="shrink-0">
              {btw.mode === "fork" ? "세션 포크" : "경량 모드"}
            </Badge>
          )}
        </div>
        <div className="flex shrink-0 items-center gap-1">
          {btw.running && (
            <Button size="sm" variant="secondary" onClick={() => void btw.stop()}>
              <Square className="h-3.5 w-3.5" /> 멈추기
            </Button>
          )}
          <button
            type="button"
            aria-label="임시 사이드 패널 닫기"
            title="닫기 (Esc · 임시 대화 정리)"
            onClick={btw.close}
            className="cursor-pointer rounded-lg p-1.5 text-text-muted hover:bg-grey-100 hover:text-text-main"
          >
            <X className="h-4 w-4" />
          </button>
        </div>
      </header>

      {btw.mode === "lightweight" && btw.reason && (
        <div className="border-b border-border bg-grey-50 px-3 py-1.5 text-[11px] text-text-muted">
          경량 컨텍스트로 실행 중 ({btw.reason})
        </div>
      )}

      <div ref={scrollerRef} onScroll={handleScroll} className="min-h-0 flex-1 overflow-y-auto p-3 text-sm">
        <div className="space-y-3">
          {btw.messages.length === 0 && btw.sending === null && !btw.running && (
            <div className="space-y-1.5 rounded-lg border border-border bg-grey-50 p-3 text-xs text-text-muted">
              <p className="font-medium text-text-main">메인 대화를 방해하지 않는 임시 질문 공간이에요.</p>
              <p>메인 채팅이 응답 중일 때도 독립적으로 여러 번 질문할 수 있고, 패널을 닫으면(`✕` / `Esc`) 임시 스레드가 자동으로 정리돼요.</p>
              <p>계속 기억해야 할 답변은 각 답변 아래 <strong>메모리에 반영</strong>을 눌러 프로젝트 메모리에 추가하세요.</p>
            </div>
          )}

          {btw.messages.map((m) => {
            if (m.role === "user") {
              return <UserBubble key={m.id} text={m.text ?? ""} attachments={m.attachments} />;
            }
            if (m.text === null) {
              return (
                <StreamingMessage
                  key={m.id}
                  message={m}
                  busy={null}
                  liveTurn={btw.liveTurn}
                  onReconnectStream={btw.reconnectStream}
                  note="메인 대화와 독립 실행 중"
                />
              );
            }
            const promotedState = btw.promoted[m.id];
            const isPromoting = btw.promotingId === m.id;
            return (
              <AgentBubble key={m.id} text={m.text} attachments={m.attachments} failed={m.failed}>
                <div className="mt-1.5 flex flex-wrap items-center justify-between gap-2 border-t border-border pt-1.5">
                  <span className="text-[11px] text-text-muted">
                    {m.agent ?? "agent"} · {ago(m.finished_at ?? m.ts)}
                    {m.failed && <span className="text-danger-700"> · 중단됨</span>}
                  </span>
                  {!m.failed && m.text.trim() && (
                    promotedState ? (
                      <span className="inline-flex items-center gap-1 text-[11px] font-medium text-success-700">
                        <Check className="h-3.5 w-3.5" />
                        메모리에 반영됨{promotedState.truncated ? " (일부 생략)" : ""}
                      </span>
                    ) : (
                      <Button
                        size="sm"
                        variant="secondary"
                        loading={isPromoting}
                        disabled={isPromoting || btw.promotingId !== null}
                        className="h-6 px-2 text-[11px]"
                        onClick={() => void btw.promote(m.id)}
                      >
                        <BookmarkPlus className="h-3 w-3" /> 메모리에 반영
                      </Button>
                    )
                  )}
                </div>
              </AgentBubble>
            );
          })}

          {btw.sending !== null && !btw.running && <PendingMessage draft={btw.sending} />}
        </div>
      </div>

      {btw.error && (
        <p role="alert" className="px-3 pb-1 text-xs text-danger-700">
          {btw.error}
        </p>
      )}

      <Composer
        ref={composerRef}
        disabled={btw.running || !project.path_ok}
        busy={btw.sending !== null}
        onSend={btw.send}
        dropHandledByParent
        placeholder={btw.running ? "임시 답을 기다리는 중이에요" : "임시 질문 입력 (Enter 보내기 · Esc 닫기)"}
      />

      {showDropHighlight && (
        <div
          aria-hidden="true"
          data-btw-drop-overlay="true"
          className="pointer-events-none absolute inset-2 z-20 flex items-center justify-center rounded-xl border-2 border-dashed border-primary"
        >
          <div className="absolute inset-0 rounded-[10px] bg-primary-50 opacity-75" />
          <div className="relative flex items-center gap-2 rounded-lg border border-primary-200 bg-surface px-4 py-2.5 text-sm font-semibold text-primary-700 shadow-sm">
            <Paperclip className="h-4 w-4" />
            <span>파일이나 이미지를 놓으면 첨부돼요</span>
          </div>
        </div>
      )}
    </aside>
  );
}
