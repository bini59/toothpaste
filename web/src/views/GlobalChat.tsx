import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import {
  Check,
  CheckCircle2,
  FolderPlus,
  MessageSquare,
  PanelLeft,
  Pencil,
  Plus,
  Square,
  Trash2,
  X,
} from "lucide-react";
import { parseGlobalChatSub, projectHref } from "../app/navigation";
import { ago } from "../lib";
import type { Project } from "../types";
import { Badge, Button, Input, cn } from "../ui";
import { createChatScrollTracker } from "./chat/chatScroll";
import { Composer } from "./chat/Composer";
import { PendingMessage } from "./chat/Messages";
import { GlobalChatAgentBar } from "./globalChat/GlobalChatAgentBar";
import { GLOBAL_CHAT_EXAMPLES } from "./globalChat/helpers";
import { GlobalChatMessage } from "./globalChat/GlobalChatMessage";
import type { GlobalChatConversation } from "./globalChat/types";
import { useGlobalChat } from "./globalChat/useGlobalChat";
import { Onboard } from "./Onboard";

function ConversationItem({
  conv,
  active,
  onSelect,
  onRename,
  onDelete,
}: {
  conv: GlobalChatConversation;
  active: boolean;
  onSelect: () => void;
  onRename: (title: string) => Promise<boolean>;
  onDelete: () => Promise<boolean>;
}) {
  const [editing, setEditing] = useState(false);
  const [draftTitle, setDraftTitle] = useState(conv.title);
  const [saving, setSaving] = useState(false);

  const commitRename = async () => {
    const trimmed = draftTitle.trim();
    if (!trimmed || trimmed === conv.title) {
      setEditing(false);
      setDraftTitle(conv.title);
      return;
    }
    setSaving(true);
    try {
      const ok = await onRename(trimmed);
      if (ok) setEditing(false);
    } finally {
      setSaving(false);
    }
  };

  if (editing) {
    return (
      <li className="rounded-lg border border-primary-300 bg-primary-50 p-2">
        <div className="flex items-center gap-1">
          <Input
            aria-label="대화 제목"
            value={draftTitle}
            autoFocus
            disabled={saving}
            onChange={(e) => setDraftTitle(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter" && !e.nativeEvent.isComposing) {
                e.preventDefault();
                void commitRename();
              } else if (e.key === "Escape") {
                setEditing(false);
                setDraftTitle(conv.title);
              }
            }}
            className="h-7 flex-1 text-xs"
          />
          <button
            type="button"
            aria-label="제목 저장"
            disabled={saving}
            onClick={() => void commitRename()}
            className="rounded p-1 text-primary-700 hover:bg-primary-100"
          >
            <Check className="h-3.5 w-3.5" aria-hidden />
          </button>
          <button
            type="button"
            aria-label="이름 바꾸기 취소"
            onClick={() => {
              setEditing(false);
              setDraftTitle(conv.title);
            }}
            className="rounded p-1 text-text-muted hover:bg-grey-100"
          >
            <X className="h-3.5 w-3.5" aria-hidden />
          </button>
        </div>
      </li>
    );
  }

  return (
    <li
      className={cn(
        "group relative rounded-lg border transition-colors",
        active ? "border-primary-200 bg-primary-50" : "border-transparent hover:bg-grey-50",
      )}
    >
      <button
        type="button"
        onClick={onSelect}
        className="flex w-full flex-col gap-1 px-2.5 py-2 pr-14 text-left"
      >
        <div className="flex items-center gap-1.5">
          <span className={cn("truncate text-xs font-semibold", active ? "text-primary-700" : "text-text-main")}>
            {conv.title || "새 전역 대화"}
          </span>
          {conv.running && <Badge status="info" className="shrink-0 px-1.5 py-0 text-[10px]">답변 중</Badge>}
          {!conv.running && conv.draft && (
            <Badge status="success" className="shrink-0 px-1.5 py-0 text-[10px]">초안</Badge>
          )}
        </div>
        {conv.preview && (
          <p className="truncate text-[11px] text-text-muted">{conv.preview}</p>
        )}
        <span className="text-[10px] text-text-muted tabular-nums">{ago(conv.updated_at)}</span>
      </button>
      <div
        className={cn(
          "absolute right-1.5 top-1.5 flex items-center gap-0.5 transition-opacity",
          active ? "opacity-100" : "opacity-0 group-hover:opacity-100 focus-within:opacity-100",
        )}
      >
        <button
          type="button"
          aria-label={`${conv.title || "대화"} 이름 바꾸기`}
          onClick={() => {
            setDraftTitle(conv.title);
            setEditing(true);
          }}
          className="rounded p-1 text-text-muted hover:bg-surface hover:text-text-main"
        >
          <Pencil className="h-3.5 w-3.5" aria-hidden />
        </button>
        <button
          type="button"
          aria-label={`${conv.title || "대화"} 삭제`}
          onClick={() => {
            if (window.confirm(`"${conv.title || "새 전역 대화"}" 대화를 삭제할까요?`)) {
              void onDelete();
            }
          }}
          className="rounded p-1 text-text-muted hover:bg-surface hover:text-danger-700"
        >
          <Trash2 className="h-3.5 w-3.5" aria-hidden />
        </button>
      </div>
    </li>
  );
}

function ConversationSidebar({
  conversations,
  selectedId,
  listError,
  creating,
  onSelect,
  onCreate,
  onRename,
  onDelete,
  onCloseMobile,
}: {
  conversations: GlobalChatConversation[] | null;
  selectedId: string;
  listError: string;
  creating: boolean;
  onSelect: (id: string) => void;
  onCreate: () => void;
  onRename: (id: string, title: string) => Promise<boolean>;
  onDelete: (id: string) => Promise<boolean>;
  onCloseMobile?: () => void;
}) {
  return (
    <div className="flex h-full min-h-0 flex-col bg-surface">
      <div className="flex items-center justify-between gap-2 border-b border-border px-3 py-2.5">
        <div className="flex items-center gap-1.5">
          <MessageSquare className="h-4 w-4 text-primary" aria-hidden />
          <span className="text-sm font-bold text-text-main">대화 목록</span>
        </div>
        <div className="flex items-center gap-1">
          <Button size="sm" variant="secondary" loading={creating} onClick={onCreate}>
            <Plus className="h-3.5 w-3.5" aria-hidden />
            새 대화
          </Button>
          {onCloseMobile && (
            <button
              type="button"
              aria-label="대화 목록 닫기"
              onClick={onCloseMobile}
              className="rounded p-1 text-text-muted hover:bg-grey-50 hover:text-text-main lg:hidden"
            >
              <X className="h-4 w-4" aria-hidden />
            </button>
          )}
        </div>
      </div>

      <div className="min-h-0 flex-1 overflow-y-auto p-2">
        {listError && <p role="alert" className="px-2 py-1.5 text-xs text-danger-700">{listError}</p>}
        {!conversations ? (
          <p className="px-2 py-3 text-xs text-text-muted">대화 목록을 불러오는 중…</p>
        ) : conversations.length === 0 ? (
          <p className="px-2 py-3 text-xs text-text-muted">아직 대화가 없어요. 메시지를 보내거나 새 대화를 시작하세요.</p>
        ) : (
          <ul className="space-y-1" aria-label="전체 대화 목록">
            {conversations.map((c) => (
              <ConversationItem
                key={c.id}
                conv={c}
                active={c.id === selectedId}
                onSelect={() => {
                  onSelect(c.id);
                  onCloseMobile?.();
                }}
                onRename={(title) => onRename(c.id, title)}
                onDelete={() => onDelete(c.id)}
              />
            ))}
          </ul>
        )}
      </div>
    </div>
  );
}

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
  const [mobileListOpen, setMobileListOpen] = useState(false);
  const [savedProject, setSavedProject] = useState<{ id: string; name: string } | null>(null);
  const [onboardEpoch, setOnboardEpoch] = useState(0);

  useEffect(() => {
    if (!mobileListOpen) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") setMobileListOpen(false);
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [mobileListOpen]);

  const scroller = useRef<HTMLDivElement>(null);
  const contentRef = useRef<HTMLDivElement>(null);
  const scrollTracker = useRef(createChatScrollTracker());

  const messageCount = chat.thread?.messages.length ?? 0;
  const lastText = chat.thread?.messages.at(-1)?.text ?? null;
  const liveText = chat.liveTurn?.text ?? chat.thread?.busy?.text ?? "";
  const liveTools = chat.liveTurn?.tools ?? chat.thread?.busy?.tools ?? [];
  const liveToolsSig = liveTools.map((t) => `${t.id}:${t.status}:${t.summary}`).join("|");
  const liveLogLen = (chat.liveTurn?.log ?? chat.thread?.busy?.log ?? "").length;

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

  useLayoutEffect(() => {
    const changed = scrollTracker.current.onConversationChange(chat.selectedId || "empty");
    scrollTracker.current.onMessageCountOrSendingChange();
    void messageCount;
    void chat.sending;
    scrollToBottom();
    if (!changed || typeof requestAnimationFrame !== "function") return;
    const rafId = requestAnimationFrame(() => {
      if (scrollTracker.current.isPinned()) scrollToBottom();
    });
    return () => cancelAnimationFrame(rafId);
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

  const hasDraft = Boolean(chat.activeDraft);
  const projectCount = projects?.filter((p) => !p.unsorted).length ?? 0;
  const activeTool = chat.thread?.chat.tool ?? null;
  const activeTitle = chat.thread?.chat.title || "전체 대화";
  const showDesktopDraftPanel = hasDraft && chat.draftPanelOpen;
  const showMobileDraftPane = hasDraft && chat.mobilePane === "draft";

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
      {/* Desktop conversation sidebar */}
      <aside className="hidden w-64 shrink-0 border-r border-border lg:flex lg:flex-col">
        <ConversationSidebar
          conversations={chat.conversations}
          selectedId={chat.selectedId}
          listError={chat.listError}
          creating={chat.creating}
          onSelect={chat.selectConversation}
          onCreate={() => void chat.createConversation()}
          onRename={chat.rename}
          onDelete={chat.remove}
        />
      </aside>

      {/* Mobile conversation drawer */}
      {mobileListOpen && (
        <div className="fixed inset-0 z-40 flex lg:hidden">
          <button
            type="button"
            aria-label="대화 목록 배경 닫기"
            onClick={() => setMobileListOpen(false)}
            className="flex-1 bg-black/40 backdrop-blur-sm"
          />
          <aside
            role="dialog"
            aria-modal="true"
            aria-label="대화 목록"
            className="fixed inset-y-0 left-0 z-50 flex w-72 max-w-[85vw] flex-col border-r border-border bg-surface shadow-lg"
          >
            <ConversationSidebar
              conversations={chat.conversations}
              selectedId={chat.selectedId}
              listError={chat.listError}
              creating={chat.creating}
              onSelect={chat.selectConversation}
              onCreate={() => {
                void chat.createConversation();
                setMobileListOpen(false);
              }}
              onRename={chat.rename}
              onDelete={chat.remove}
              onCloseMobile={() => setMobileListOpen(false)}
            />
          </aside>
        </div>
      )}

      {/* Center chat column */}
      <section
        id="global-chat-pane-chat"
        className={cn(
          "min-h-0 min-w-0 flex-1 flex-col bg-background",
          showMobileDraftPane ? "hidden lg:flex" : "flex",
        )}
      >
        <div className="flex flex-wrap items-center gap-2 border-b border-border bg-surface px-3 py-2.5">
          <div className="flex min-w-0 flex-1 items-center gap-2">
            <Button
              size="sm"
              variant="secondary"
              aria-label="대화 목록 열기"
              onClick={() => setMobileListOpen(true)}
              className="lg:hidden"
            >
              <PanelLeft className="h-4 w-4" aria-hidden />
            </Button>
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
              loading={chat.creating}
              onClick={() => void chat.createConversation()}
            >
              <Plus className="h-3.5 w-3.5" aria-hidden />
              새 대화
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
          className="min-h-0 flex-1 overflow-y-auto p-3 text-sm"
        >
          <div ref={contentRef} className="space-y-3">
            {messageCount === 0 && chat.sending === null ? (
              <div className="mx-auto max-w-2xl space-y-4 py-4">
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
                  <div className="grid gap-2 sm:grid-cols-2">
                    {GLOBAL_CHAT_EXAMPLES.map((example) => (
                      <button
                        key={example}
                        type="button"
                        disabled={chat.busy || chat.sending !== null}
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
                  isLastMessage={idx === arr.length - 1 && chat.sending === null}
                  turnRunning={Boolean(chat.busy || chat.sending !== null)}
                  onSendClarify={
                    chat.busy || chat.creating || chat.sending !== null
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
            disabled={chat.busy || chat.creating}
            busy={chat.sending !== null}
            allowAttachments={false}
            onSend={(text) => chat.send(text)}
            placeholder={
              chat.busy
                ? "답을 기다리는 중이에요"
                : "전체 프로젝트 질문 또는 새 프로젝트 설계 (Enter 보내기 · Shift+Enter 줄바꿈 · 파일 첨부 미지원)"
            }
          />
        </div>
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
    </div>
  );
}
