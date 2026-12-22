import { useEffect, useRef, useState, type DragEvent } from "react";
import { Archive, BookOpen, Paperclip, RefreshCw, Square } from "lucide-react";
import type { Project } from "../../types";
import { Badge, Button, cn } from "../../ui";
import { ChatAgentSelector } from "./ChatAgentSelector";
import { hasDraggedFiles, hasOpenModalDialog, isLeavingDropZone, parseBtwCommand } from "./chatHelpers";
import { ChatSearchBar } from "./ChatSearchBar";
import { Composer, type ComposerHandle } from "./Composer";
import { Messages } from "./Messages";
import type { ChatSearchResult, Upload } from "./types";
import { useChatThread } from "./useChat";

export interface ChatThreadProps {
  project: Project;
  id: string;
  archiveCount: number;
  highlightMessageId?: number | null;
  btwOpen: boolean;
  onChanged: () => void;
  onOpenMemory: () => void;
  onOpenArchive: () => void;
  onOpenBtw: (initialQuestion?: string) => Promise<boolean>;
  onToggleBtw: () => void;
  onSelectSearchResult: (result: ChatSearchResult) => void;
}

export function ChatThread({
  project,
  id,
  archiveCount,
  highlightMessageId = null,
  btwOpen,
  onChanged,
  onOpenMemory,
  onOpenArchive,
  onOpenBtw,
  onToggleBtw,
  onSelectSearchResult,
}: ChatThreadProps) {
  const {
    thread, busy, compacting, liveTurn, reconnectStream, loadError, error, sending, savingAgent,
    hasMore, loadingOlder, loadOlderError, loadOlder, retryLoadOlder,
    send, setAgent, stop, reset,
  } = useChatThread(id, project.id, onChanged, highlightMessageId);
  const [resetting, setResetting] = useState(false);
  const [dragOver, setDragOver] = useState(false);
  const composerRef = useRef<ComposerHandle>(null);

  const composerLocked = !thread || busy || !project.path_ok || sending !== null || savingAgent;
  useEffect(() => {
    if (composerLocked) setDragOver(false);
  }, [composerLocked]);

  const handleReset = async () => {
    if (busy || resetting) return;
    setResetting(true);
    try {
      await reset();
    } finally {
      setResetting(false);
    }
  };

  const handleSend = async (text: string, files: Upload[]) => {
    const parsed = parseBtwCommand(text);
    if (parsed.isBtw && files.length === 0) {
      return onOpenBtw(parsed.question);
    }
    return send(text, files);
  };

  if (!thread) return <div className="p-4 text-sm text-text-muted">{loadError || "불러오는 중…"}</div>;
  const c = thread.conversation;
  const showDropHighlight = dragOver && !composerLocked;
  const attachDisabledReason = compacting
    ? "대화를 압축하는 중에는 첨부할 수 없어요"
    : busy || sending !== null
      ? "에이전트가 응답하는 중에는 첨부할 수 없어요"
      : !project.path_ok
        ? "레포 경로를 확인할 수 없어 첨부할 수 없어요"
        : undefined;

  const handleDragOver = (e: DragEvent<HTMLDivElement>) => {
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

  const handleDragLeave = (e: DragEvent<HTMLDivElement>) => {
    if (isLeavingDropZone(e.currentTarget, e.relatedTarget)) {
      setDragOver(false);
    }
  };

  const handleDrop = (e: DragEvent<HTMLDivElement>) => {
    if (!hasDraggedFiles(e.dataTransfer)) return;
    e.preventDefault();
    setDragOver(false);
    if (composerLocked || hasOpenModalDialog()) return;
    if (e.dataTransfer.files.length > 0) {
      composerRef.current?.dropFiles(e.dataTransfer.files);
    }
  };

  return (
    <div
      data-chat-drop-zone="true"
      className={cn(
        "relative flex min-h-0 min-w-0 flex-1 flex-col transition-colors",
        showDropHighlight && "bg-primary-50",
      )}
      onDragOver={handleDragOver}
      onDragLeave={handleDragLeave}
      onDrop={handleDrop}
    >
      <div className="flex flex-wrap items-center gap-2 border-b border-border px-3 py-2.5">
        <div className="flex min-w-0 flex-1 items-center gap-2">
          <h2 className="truncate text-sm font-bold text-text-main">{c.title || project.name}</h2>
          {(c.effective_agent?.tool || c.tool) && (
            <Badge status="draft">{c.effective_agent?.tool || c.tool}</Badge>
          )}
          {busy && !compacting && liveTurn && (
            liveTurn.connection === "live" ? (
              <Badge status="info">
                <span aria-hidden="true" className="h-1.5 w-1.5 animate-pulse rounded-full bg-info-600" />
                실시간
              </Badge>
            ) : liveTurn.connection === "reconnecting" || liveTurn.connection === "fallback" ? (
              <Badge status="warning">폴링 폴백</Badge>
            ) : liveTurn.connection === "connecting" ? (
              <Badge status="draft">연결 중</Badge>
            ) : null
          )}
        </div>

        <div className="flex flex-wrap items-center gap-1.5">
          <ChatSearchBar projectId={project.id} onSelectResult={onSelectSearchResult} />
          <Button
            size="sm"
            variant="secondary"
            loading={resetting}
            disabled={busy || resetting}
            title="현재 세션 컨텍스트를 비우고 새 주제로 전환해요"
            onClick={() => void handleReset()}
          >
            <RefreshCw className="h-3.5 w-3.5" /> 새 주제로 전환
          </Button>
          <Button size="sm" variant="secondary" onClick={onOpenMemory}>
            <BookOpen className="h-3.5 w-3.5" /> 메모리
          </Button>
          <Button
            size="sm"
            variant="secondary"
            aria-pressed={btwOpen}
            className={cn("font-mono", btwOpen && "border-primary bg-primary-50 text-primary-700")}
            title="/btw 임시 사이드 패널 (메인 응답 중에도 질문 가능)"
            onClick={onToggleBtw}
          >
            /btw
          </Button>
          <Button size="sm" variant="secondary" onClick={onOpenArchive}>
            <Archive className="h-3.5 w-3.5" /> 이전 대화 아카이브
            {archiveCount > 0 && <span className="ml-0.5 tabular-nums text-text-muted">({archiveCount})</span>}
          </Button>
          {busy && !compacting && (
            <Button size="sm" variant="secondary" onClick={() => void stop()}>
              <Square className="h-3.5 w-3.5" /> 멈추기
            </Button>
          )}
        </div>
      </div>

      <Messages
        project={project}
        thread={thread}
        sending={sending}
        liveTurn={liveTurn}
        hasMore={hasMore}
        loadingOlder={loadingOlder}
        loadOlderError={loadOlderError}
        onLoadOlder={loadOlder}
        onRetryLoadOlder={retryLoadOlder}
        onReconnectStream={reconnectStream}
        onAttachImage={(file) => composerRef.current?.addFiles([file]) ?? { ok: false, error: "입력창을 찾을 수 없어요" }}
        attachDisabled={composerLocked}
        attachDisabledReason={attachDisabledReason}
        highlightMessageId={highlightMessageId}
        onSendClarify={(text) => send(text, [])}
        clarifyDisabled={composerLocked}
      />

      {(error || loadError) && (
        <p role="alert" className="px-3 text-sm text-danger-700">
          {error || loadError}
        </p>
      )}

      <ChatAgentSelector
        conversation={c}
        busy={busy}
        compacting={compacting}
        sending={sending !== null}
        saving={savingAgent}
        pathOk={project.path_ok}
        onChange={setAgent}
      />

      <Composer
        ref={composerRef}
        disabled={busy || !project.path_ok || savingAgent}
        busy={sending !== null}
        onSend={handleSend}
        onBtwClick={onToggleBtw}
        btwActive={btwOpen}
        dropHandledByParent
        placeholder={
          compacting
            ? "대화를 압축하는 중이에요"
            : busy
              ? "답을 기다리는 중이에요 (/btw 버튼으로 임시 질문 가능)"
              : "메시지 (Enter 보내기 · Shift+Enter 줄바꿈 · /btw 임시 질문)"
        }
      />

      {showDropHighlight && (
        <div
          aria-hidden="true"
          data-chat-drop-overlay="true"
          className="pointer-events-none absolute inset-2 z-20 flex items-center justify-center rounded-xl border-2 border-dashed border-primary"
        >
          <div className="absolute inset-0 rounded-[10px] bg-primary-50 opacity-75" />
          <div className="relative flex items-center gap-2 rounded-lg border border-primary-200 bg-surface px-4 py-2.5 text-sm font-semibold text-primary-700 shadow-sm">
            <Paperclip className="h-4 w-4" />
            <span>파일이나 이미지를 놓으면 첨부돼요</span>
          </div>
        </div>
      )}
    </div>
  );
}
