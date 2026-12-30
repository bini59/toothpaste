import { useCallback, useEffect, useLayoutEffect, useRef, useState, type DragEvent } from "react";
import { Archive, CheckCircle2, FolderPlus, Paperclip, RefreshCw, Square, X } from "lucide-react";
import { parseGlobalChatSub, projectHref } from "../app/navigation";
import type { Project } from "../types";
import { Badge, Button, cn } from "../ui";
import { AnnotatedImageViewer } from "./chat/AnnotatedImageViewer";
import { hasDraggedFiles, hasOpenModalDialog, isLeavingDropZone } from "./chat/chatHelpers";
import { createChatScrollTracker } from "./chat/chatScroll";
import { Composer, type ComposerHandle } from "./chat/Composer";
import type { HtmlArtifactViewMode } from "./chat/htmlArtifact";
import { HtmlArtifactViewer } from "./chat/HtmlArtifactViewer";
import type { ViewerImage } from "./chat/imageViewerHelpers";
import { PendingMessage } from "./chat/Messages";
import type { ChatAttachment } from "./chat/types";
import { GlobalChatAgentBar } from "./globalChat/GlobalChatAgentBar";
import { GlobalChatArchiveDrawer } from "./globalChat/GlobalChatArchiveDrawer";
import { GLOBAL_CHAT_EXAMPLES } from "./globalChat/helpers";
import { GlobalChatMessage } from "./globalChat/GlobalChatMessage";
import { useGlobalChat } from "./globalChat/useGlobalChat";
import { Onboard } from "./Onboard";

export function GlobalChat({
  sub,
  projects,
  onProjectsChanged,
}: {
  sub: string;
  projects: Project[] | null;
  onProjectsChanged: () => void;
}) {
  const { id: routeConvId } = parseGlobalChatSub(sub);
  const chat = useGlobalChat(routeConvId);
  const [savedProject, setSavedProject] = useState<{ id: string; name: string } | null>(null);
  const [onboardEpoch, setOnboardEpoch] = useState(0);
  const [dragOver, setDragOver] = useState(false);
  const [viewer, setViewer] = useState<{ images: ViewerImage[]; index: number } | null>(null);
  const [artifactViewer, setArtifactViewer] = useState<{
    attachment: ChatAttachment;
    initialSource: string | null;
    initialMode: HtmlArtifactViewMode;
  } | null>(null);

  const composerRef = useRef<ComposerHandle>(null);
  const scroller = useRef<HTMLDivElement>(null);
  const contentRef = useRef<HTMLDivElement>(null);
  const scrollTracker = useRef(createChatScrollTracker());

  const messageCount = chat.thread?.messages.length ?? 0;
  const lastText = chat.thread?.messages.at(-1)?.text ?? null;
  const liveText = chat.liveTurn?.text ?? chat.thread?.busy?.text ?? "";
  const liveTools = chat.liveTurn?.tools ?? chat.thread?.busy?.tools ?? [];
  const liveToolsSig = liveTools.map((t) => `${t.id}:${t.status}:${t.summary}`).join("|");
  const liveLogLen = (chat.liveTurn?.log ?? chat.thread?.busy?.log ?? "").length;

  const composerLocked = !chat.selectedId || chat.busy || chat.sending !== null || chat.resetting;
  useEffect(() => {
    if (composerLocked) setDragOver(false);
  }, [composerLocked]);

  const scrollToBottom = useCallback(() => {
    const el = scroller.current;
    if (!el) return;
    el.scrollTop = Math.max(0, el.scrollHeight - el.clientHeight);
    scrollTracker.current.onProgrammaticScrollToBottom({
      scrollTop: el.scrollTop,
      clientHeight: el.clientHeight,
      scrollHeight: el.scrollHeight,
    });
  }, []);

  const prevMessageCountRef = useRef(0);
  const prevSendingRef = useRef<typeof chat.sending>(null);

  useLayoutEffect(() => {
    const changedConversation = scrollTracker.current.onConversationChange(chat.selectedId || "empty");
    const prevMessageCount = prevMessageCountRef.current;
    const sentNewMessage = chat.sending !== null && prevSendingRef.current === null;
    prevMessageCountRef.current = messageCount;
    prevSendingRef.current = chat.sending;

    if (changedConversation) {
      scrollToBottom();
      if (typeof requestAnimationFrame !== "function") return;
      const rafId = requestAnimationFrame(() => {
        if (scrollTracker.current.isPinned()) scrollToBottom();
      });
      return () => cancelAnimationFrame(rafId);
    }

    const initialMessagesLoaded = prevMessageCount === 0 && messageCount > 0;
    const messagesChanged = messageCount !== prevMessageCount;
    if (sentNewMessage || initialMessagesLoaded || (messagesChanged && scrollTracker.current.isPinned())) {
      scrollTracker.current.onMessageCountOrSendingChange();
      scrollToBottom();
    }
  }, [chat.selectedId, messageCount, chat.sending, scrollToBottom]);

  useEffect(() => {
    void lastText;
    void liveText;
    void liveToolsSig;
    void liveLogLen;
    if (!scrollTracker.current.onLiveContentChange()) return;
    scrollToBottom();
  }, [lastText, liveText, liveToolsSig, liveLogLen, scrollToBottom]);

  useEffect(() => {
    if (typeof ResizeObserver === "undefined") return;
    const el = scroller.current;
    const content = contentRef.current;
    if (!el || !content) return;
    const observer = new ResizeObserver(() => {
      if (
        scrollTracker.current.onContentResized({
          scrollTop: el.scrollTop,
          clientHeight: el.clientHeight,
          scrollHeight: el.scrollHeight,
        })
      ) {
        scrollToBottom();
      }
    });
    observer.observe(content);
    observer.observe(el);
    return () => observer.disconnect();
  }, [scrollToBottom]);

  const { closeDraftPanel, activeDraft } = chat;
  const handleProjectSaved = useCallback(
    (projectId: string) => {
      const displayName = activeDraft?.name?.trim() || projectId;
      setSavedProject({ id: projectId, name: displayName });
      setOnboardEpoch((n) => n + 1);
      closeDraftPanel();
      onProjectsChanged();
    },
    [activeDraft?.name, closeDraftPanel, onProjectsChanged],
  );

  const savedProjectDisplayName = savedProject
    ? (projects?.find((p) => p.id === savedProject.id)?.name || savedProject.name)
    : "";

  // Clear stale saved notice when switching conversations.
  useEffect(() => {
    void chat.selectedId;
    setSavedProject(null);
  }, [chat.selectedId]);

  const handleToggleDraftPanel = () => {
    if (chat.draftPanelOpen) chat.closeDraftPanel();
    else chat.openDraftPanel();
  };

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

  const handleMediaLoad = () => {
    const el = scroller.current;
    if (!el) return;
    if (
      scrollTracker.current.onContentResized({
        scrollTop: el.scrollTop,
        clientHeight: el.clientHeight,
        scrollHeight: el.scrollHeight,
      })
    ) {
      scrollToBottom();
    }
  };

  const hasDraft = Boolean(chat.activeDraft);
  const projectCount = projects?.filter((p) => !p.unsorted).length ?? 0;
  const activeTool = chat.thread?.chat.tool ?? chat.mainChat?.tool ?? null;
  const activeTitle = chat.thread?.chat.title || chat.mainChat?.title || "전체 대화";
  const showDesktopDraftPanel = hasDraft && chat.draftPanelOpen;
  const showMobileDraftPane = hasDraft && chat.mobilePane === "draft";
  const showDropHighlight = dragOver && !composerLocked;
  const attachDisabledReason = chat.busy || chat.sending !== null
    ? "에이전트가 응답하는 중에는 첨부할 수 없어요"
    : !chat.selectedId
      ? "대화를 불러오는 중에는 첨부할 수 없어요"
      : undefined;

  return (
    <div className="relative flex min-h-0 flex-1 flex-col overflow-hidden">
      {/* Mobile pane switcher sits outside both panes so it stays visible in either tab (mirrors RoutineBuilder.tsx) */}
      {hasDraft && (
        <div
          className="grid grid-cols-2 gap-2 border-b border-border bg-surface p-2 lg:hidden"
          role="tablist"
          aria-label="전체 대화 패널 전환"
        >
          <Button
            id="global-chat-tab-chat"
            size="sm"
            role="tab"
            aria-selected={chat.mobilePane === "chat"}
            aria-controls="global-chat-pane-chat"
            variant={chat.mobilePane === "chat" ? "primary" : "secondary"}
            onClick={() => chat.selectMobilePane("chat")}
            className="w-full"
          >
            대화
            {chat.busy && <Badge status="info">작성 중</Badge>}
          </Button>
          <Button
            id="global-chat-tab-draft"
            size="sm"
            role="tab"
            aria-selected={chat.mobilePane === "draft"}
            aria-controls="global-chat-pane-draft"
            variant={chat.mobilePane === "draft" ? "primary" : "secondary"}
            onClick={() => chat.selectMobilePane("draft")}
            className="w-full"
          >
            프로젝트 초안
            {chat.hasUnreadDraftUpdate && <Badge status="info">변경됨</Badge>}
          </Button>
        </div>
      )}

      <div className="relative flex min-h-0 flex-1 overflow-hidden">
        {/* Full-width main chat column */}
        <section
          id="global-chat-pane-chat"
          data-chat-drop-zone="true"
          onDragOver={handleDragOver}
          onDragLeave={handleDragLeave}
          onDrop={handleDrop}
          className={cn(
            "relative min-h-0 min-w-0 flex-1 flex-col bg-background transition-colors",
            showMobileDraftPane ? "hidden lg:flex" : "flex",
            showDropHighlight && "bg-primary-50",
          )}
        >
          <div className="flex flex-wrap items-center gap-2 border-b border-border bg-surface px-3 py-2.5">
            <div className="flex min-w-0 flex-1 items-center gap-2">
              <h1 className="truncate text-sm font-bold text-text-main">{activeTitle}</h1>
              {activeTool && <Badge status="draft">{activeTool}</Badge>}
              {chat.busy && chat.liveTurn && (
                chat.liveTurn.connection === "live" ? (
                  <Badge status="info">
                    <span aria-hidden="true" className="h-1.5 w-1.5 animate-pulse rounded-full bg-info-600" />
                    실시간
                  </Badge>
                ) : chat.liveTurn.connection === "reconnecting" || chat.liveTurn.connection === "fallback" ? (
                  <Badge status="warning">폴링 폴백</Badge>
                ) : chat.liveTurn.connection === "connecting" ? (
                  <Badge status="draft">연결 중</Badge>
                ) : null
              )}
            </div>

            <div className="flex flex-wrap items-center gap-1.5">
              <Button
                size="sm"
                variant="secondary"
                loading={chat.resetting}
                disabled={!chat.selectedId || chat.busy || chat.resetting}
                title="현재 세션 컨텍스트를 비우고 새 주제로 시작해요"
                onClick={() => void chat.reset()}
              >
                <RefreshCw className="h-3.5 w-3.5" aria-hidden />
                새 주제
              </Button>
              <Button
                size="sm"
                variant="secondary"
                onClick={() => chat.openArchive(null)}
              >
                <Archive className="h-3.5 w-3.5" aria-hidden />
                아카이브
                {chat.archives.length > 0 && (
                  <span className="ml-0.5 tabular-nums text-text-muted">({chat.archives.length})</span>
                )}
              </Button>
              {chat.busy && (
                <Button size="sm" variant="secondary" onClick={() => void chat.stop()}>
                  <Square className="h-3.5 w-3.5" aria-hidden />
                  멈추기
                </Button>
              )}
              {hasDraft && (
                <Button
                  size="sm"
                  className="hidden lg:inline-flex"
                  variant={showDesktopDraftPanel ? "primary" : "secondary"}
                  aria-pressed={showDesktopDraftPanel}
                  onClick={handleToggleDraftPanel}
                >
                  <FolderPlus className="h-3.5 w-3.5" aria-hidden />
                  프로젝트 초안
                </Button>
              )}
            </div>
          </div>

          {savedProject && (
            <div
              role="status"
              className="mx-3 mt-3 flex flex-wrap items-center justify-between gap-2 rounded-lg border border-success-200 bg-success-50 px-3 py-2 text-xs text-success-800"
            >
              <div className="flex min-w-0 items-center gap-2 font-medium">
                <CheckCircle2 className="h-4 w-4 shrink-0 text-success-700" aria-hidden />
                <span>
                  <strong>{savedProjectDisplayName}</strong> ({savedProject.id}) 프로젝트를 저장했어요.
                </span>
              </div>
              <div className="flex flex-wrap items-center gap-2">
                <a href={projectHref(savedProject.id, "chat")} className="ui-button ui-button-sm ui-button-secondary">
                  프로젝트 채팅 열기
                </a>
                <a href={projectHref(savedProject.id, "settings")} className="ui-button ui-button-sm ui-button-secondary">
                  프로젝트 설정
                </a>
                <button
                  type="button"
                  aria-label="알림 닫기"
                  onClick={() => setSavedProject(null)}
                  className="rounded p-1 text-success-700 hover:bg-success-100"
                >
                  <X className="h-3.5 w-3.5" aria-hidden />
                </button>
              </div>
            </div>
          )}

          <div
            ref={scroller}
            onScroll={() => {
              const el = scroller.current;
              if (!el) return;
              scrollTracker.current.onScroll({
                scrollTop: el.scrollTop,
                clientHeight: el.clientHeight,
                scrollHeight: el.scrollHeight,
              });
            }}
            onLoadCapture={handleMediaLoad}
            className="min-h-0 flex-1 overflow-y-auto p-3 text-sm"
          >
            <div ref={contentRef} className="w-full space-y-3">
              {messageCount === 0 && chat.sending === null ? (
                <div className="w-full space-y-4 py-4">
                  <div className="space-y-1.5 rounded-lg border border-border bg-surface p-4">
                    <p className="font-semibold text-text-main">
                      전체 프로젝트에 대해 질문하거나, 대화로 새 프로젝트를 만들 수 있어요.
                    </p>
                    <p className="text-xs leading-relaxed text-text-muted">
                      현재 등록된 프로젝트 {projectCount}개와 연결된 레포를 읽기 전용으로 확인합니다.
                      새 프로젝트나 새 GitHub 레포 생성을 요청하면 AI가 <code>project-draft</code> 초안을 제안하고,
                      {` `}오른쪽(모바일은 프로젝트 초안 탭)에 생성 패널이 자동으로 열립니다.
                    </p>
                  </div>

                  <div className="space-y-2">
                    <div className="text-xs font-semibold text-text-muted">예시 질문</div>
                    <div className="grid gap-2 sm:grid-cols-2 lg:grid-cols-4">
                      {GLOBAL_CHAT_EXAMPLES.map((example) => (
                        <button
                          key={example}
                          type="button"
                          disabled={!chat.selectedId || chat.busy || chat.sending !== null}
                          onClick={() => void chat.send(example)}
                          className="cursor-pointer rounded-lg border border-border bg-surface px-3 py-2 text-left text-xs font-medium text-text-main transition-colors hover:border-primary-300 hover:bg-primary-50 disabled:cursor-not-allowed disabled:opacity-50"
                        >
                          {example}
                        </button>
                      ))}
                    </div>
                  </div>
                </div>
              ) : (
                chat.thread?.messages.map((m, idx, arr) => (
                  <GlobalChatMessage
                    key={m.id}
                    message={m}
                    busy={chat.thread?.busy ?? null}
                    liveTurn={chat.liveTurn}
                    activeDraftKey={chat.activeDraftKey}
                    onReconnectStream={chat.reconnectStream}
                    onOpenDraft={chat.openDraftPanel}
                    onOpenImage={(images, index) => setViewer({ images, index })}
                    onOpenArtifact={(attachment, state) =>
                      setArtifactViewer({ attachment, initialSource: state.source, initialMode: state.mode })
                    }
                    isLastMessage={idx === arr.length - 1 && chat.sending === null}
                    turnRunning={Boolean(chat.busy || chat.sending !== null)}
                    onSendClarify={
                      chat.busy || chat.resetting || chat.sending !== null
                        ? undefined
                        : (text) => chat.send(text)
                    }
                  />
                ))
              )}
              {chat.sending !== null && !chat.busy && <PendingMessage draft={chat.sending} />}
            </div>
          </div>

          {(chat.actionError || chat.loadError) && (
            <p role="alert" className="px-3 pb-1 text-xs text-danger-700">
              {chat.actionError || chat.loadError}
            </p>
          )}

          <GlobalChatAgentBar tool={activeTool} />

          <div className="bg-surface">
            <Composer
              ref={composerRef}
              disabled={!chat.selectedId || chat.busy || chat.resetting}
              busy={chat.sending !== null}
              allowAttachments
              dropHandledByParent
              onSend={(text, files) => chat.send(text, files)}
              placeholder={
                chat.busy
                  ? "답을 기다리는 중이에요"
                  : "전체 프로젝트 질문 또는 새 프로젝트 설계 (Enter 보내기 · Shift+Enter 줄바꿈 · 파일/이미지 첨부 가능)"
              }
            />
          </div>

          {showDropHighlight && (
            <div
              aria-hidden="true"
              data-chat-drop-overlay="true"
              className="pointer-events-none absolute inset-2 z-20 flex items-center justify-center rounded-xl border-2 border-dashed border-primary"
            >
              <div className="absolute inset-0 rounded-[10px] bg-primary-50 opacity-75" />
              <div className="relative flex items-center gap-2 rounded-lg border border-primary-200 bg-surface px-4 py-2.5 text-sm font-semibold text-primary-700 shadow-sm">
                <Paperclip className="h-4 w-4" aria-hidden />
                <span>파일이나 이미지를 놓으면 첨부돼요</span>
              </div>
            </div>
          )}
        </section>

        {/* Side / mobile project-draft panel (kept mounted per conversation so closing preserves manual edits; resets after save) */}
        {hasDraft && chat.activeDraft && (
          <aside
            id="global-chat-pane-draft"
            aria-label="프로젝트 초안 패널"
            className={cn(
              "min-h-0 flex-col overflow-y-auto border-l border-border bg-surface p-4",
              showMobileDraftPane
                ? "flex w-full lg:w-[440px] xl:w-[480px] lg:shrink-0"
                : showDesktopDraftPanel
                  ? "hidden lg:flex lg:w-[440px] xl:w-[480px] lg:shrink-0"
                  : "hidden",
            )}
          >
            <Onboard
              key={`${chat.selectedId || "draft"}-${onboardEpoch}`}
              initialDraft={chat.activeDraft}
              layout="panel"
              onCancel={chat.closeDraftPanel}
              onSaved={handleProjectSaved}
            />
          </aside>
        )}
      </div>

      <AnnotatedImageViewer
        open={viewer !== null}
        images={viewer?.images ?? []}
        index={viewer?.index ?? 0}
        onIndexChange={(index) => setViewer((cur) => (cur ? { ...cur, index } : null))}
        onClose={() => setViewer(null)}
        applyLabel="채팅에 첨부"
        applyDisabled={composerLocked}
        applyDisabledReason={attachDisabledReason}
        onApply={(file) => composerRef.current?.addFiles([file]) ?? { ok: false, error: "입력창을 찾을 수 없어요" }}
      />

      <HtmlArtifactViewer
        open={artifactViewer !== null}
        artifact={artifactViewer?.attachment ?? null}
        initialSource={artifactViewer?.initialSource ?? null}
        initialMode={artifactViewer?.initialMode ?? "preview"}
        onClose={() => setArtifactViewer(null)}
      />

      <GlobalChatArchiveDrawer
        open={chat.archiveOpen}
        archives={chat.archives}
        selectedId={chat.archiveConvId}
        onSelect={chat.setArchiveConvId}
        onRename={chat.renameArchive}
        onDelete={chat.removeArchive}
        onClose={chat.closeArchive}
      />
    </div>
  );
}
