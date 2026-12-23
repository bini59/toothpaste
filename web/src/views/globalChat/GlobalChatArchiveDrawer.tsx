import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { Archive, ArrowLeft, Check, MessageSquare, Pencil, Search, Trash2, X } from "lucide-react";
import { ago } from "../../lib";
import { Badge, Button, Input } from "../../ui";
import { AnnotatedImageViewer } from "../chat/AnnotatedImageViewer";
import type { ViewerImage } from "../chat/imageViewerHelpers";
import { getGlobalMessages } from "./api";
import { GlobalChatMessage } from "./GlobalChatMessage";
import type { GlobalChatConversation, GlobalChatThread } from "./types";

const GROUPS = ["오늘", "어제", "이번 주", "이전"] as const;

function dateGroup(v: string) {
  const day = new Date();
  day.setHours(0, 0, 0, 0);
  const t = new Date(v).getTime();
  if (t >= day.getTime()) return 0;
  const yesterday = new Date(day);
  yesterday.setDate(day.getDate() - 1);
  if (t >= yesterday.getTime()) return 1;
  const monday = new Date(day);
  monday.setDate(day.getDate() - ((day.getDay() + 6) % 7));
  return t >= monday.getTime() ? 2 : 3;
}

function ArchiveListItem({
  conv,
  onSelect,
  onRename,
  onDelete,
}: {
  conv: GlobalChatConversation;
  onSelect: () => void;
  onRename: (title: string) => Promise<string | null>;
  onDelete: () => Promise<string | null>;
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
      const err = await onRename(trimmed);
      if (!err) setEditing(false);
    } finally {
      setSaving(false);
    }
  };

  if (editing) {
    return (
      <div className="flex items-center gap-1 rounded-lg border border-primary-300 bg-primary-50 px-2.5 py-2">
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
          className="cursor-pointer rounded p-1 text-primary-700 hover:bg-primary-100"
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
          className="cursor-pointer rounded p-1 text-text-muted hover:bg-grey-100"
        >
          <X className="h-3.5 w-3.5" aria-hidden />
        </button>
      </div>
    );
  }

  return (
    <div className="group relative rounded-lg transition-colors hover:bg-grey-50">
      <button
        type="button"
        onClick={onSelect}
        className="block w-full cursor-pointer rounded-lg px-3 py-2 pr-16 text-left text-sm text-text-main"
      >
        <span className="flex items-center gap-1.5">
          <MessageSquare className="h-4 w-4 shrink-0 text-text-muted" aria-hidden />
          <span className="min-w-0 flex-1 truncate font-medium">{conv.title || "이전 전역 대화"}</span>
          <span className="shrink-0 text-[11px] text-text-muted tabular-nums">{ago(conv.updated_at)}</span>
        </span>
        {conv.preview && (
          <span className="mt-0.5 block truncate pl-[22px] text-xs text-text-muted">{conv.preview}</span>
        )}
      </button>
      <div className="absolute right-2 top-2 flex items-center gap-0.5 opacity-0 transition-opacity group-hover:opacity-100 focus-within:opacity-100">
        <button
          type="button"
          aria-label={`${conv.title || "대화"} 이름 바꾸기`}
          onClick={() => {
            setDraftTitle(conv.title);
            setEditing(true);
          }}
          className="cursor-pointer rounded p-1 text-text-muted hover:bg-surface hover:text-text-main"
        >
          <Pencil className="h-3.5 w-3.5" aria-hidden />
        </button>
        <button
          type="button"
          aria-label={`${conv.title || "대화"} 삭제`}
          onClick={() => {
            if (window.confirm(`"${conv.title || "이전 전역 대화"}" 대화를 삭제할까요?`)) {
              void onDelete();
            }
          }}
          className="cursor-pointer rounded p-1 text-text-muted hover:bg-surface hover:text-danger-700"
        >
          <Trash2 className="h-3.5 w-3.5" aria-hidden />
        </button>
      </div>
    </div>
  );
}

export interface GlobalChatArchiveDrawerProps {
  open: boolean;
  archives: GlobalChatConversation[];
  selectedId: string | null;
  onSelect: (id: string | null) => void;
  onRename: (id: string, title: string) => Promise<string | null>;
  onDelete: (id: string) => Promise<string | null>;
  onClose: () => void;
}

export function GlobalChatArchiveDrawer({
  open,
  archives,
  selectedId,
  onSelect,
  onRename,
  onDelete,
  onClose,
}: GlobalChatArchiveDrawerProps) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const downOnBackdrop = useRef(false);
  const isOpenRef = useRef(open);
  isOpenRef.current = open;

  const [filter, setFilter] = useState("");
  const [thread, setThread] = useState<GlobalChatThread | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState("");
  const [actionError, setActionError] = useState("");
  const [viewer, setViewer] = useState<{ images: ViewerImage[]; index: number } | null>(null);

  useEffect(() => {
    if (!open) setActionError("");
  }, [open]);

  const handleRename = async (id: string, title: string): Promise<string | null> => {
    setActionError("");
    const err = await onRename(id, title);
    if (err) setActionError(err);
    return err;
  };

  const handleDelete = async (id: string): Promise<string | null> => {
    setActionError("");
    const err = await onDelete(id);
    if (err) setActionError(err);
    return err;
  };

  useLayoutEffect(() => {
    const dialog = dialogRef.current;
    if (!dialog) return;
    if (open && !dialog.open) dialog.showModal();
    else if (!open && dialog.open) dialog.close();
  }, [open]);

  useEffect(
    () => () => {
      if (dialogRef.current?.open) dialogRef.current.close();
    },
    [],
  );

  useEffect(() => {
    if (!open || !selectedId) {
      setThread(null);
      setError("");
      setLoading(false);
      return;
    }
    const ctrl = new AbortController();
    setLoading(true);
    setError("");
    void getGlobalMessages(selectedId, ctrl.signal)
      .then((res) => {
        if (!ctrl.signal.aborted) setThread(res);
      })
      .catch((e) => {
        if (!ctrl.signal.aborted) {
          setError((e as Error).message);
          setThread(null);
        }
      })
      .finally(() => {
        if (!ctrl.signal.aborted) setLoading(false);
      });
    return () => ctrl.abort();
  }, [open, selectedId]);

  const q = filter.trim().toLowerCase();
  const shown = archives.filter((c) => !q || `${c.title}\n${c.preview ?? ""}`.toLowerCase().includes(q));
  const groups = GROUPS.map((label, i) => ({
    label,
    items: shown.filter((c) => dateGroup(c.updated_at) === i),
  })).filter((g) => g.items.length > 0);

  return (
    <dialog
      ref={dialogRef}
      aria-label="이전 대화 아카이브"
      onCancel={(e) => {
        if (e.target !== e.currentTarget) return;
        e.preventDefault();
        e.stopPropagation();
        onClose();
      }}
      onClose={(e) => {
        if (e.target !== e.currentTarget) return;
        e.stopPropagation();
        if (!isOpenRef.current || e.currentTarget.open) return;
        onClose();
        queueMicrotask(() => {
          if (isOpenRef.current && dialogRef.current && !dialogRef.current.open) {
            dialogRef.current.showModal();
          }
        });
      }}
      onPointerDown={(e) => {
        downOnBackdrop.current = e.target === dialogRef.current;
      }}
      onClick={(e) => {
        if (downOnBackdrop.current && e.target === dialogRef.current) onClose();
      }}
      className="ml-auto mr-0 my-0 h-dvh max-h-dvh w-full max-w-2xl overflow-hidden border-l border-border bg-surface p-0 text-text-main shadow-2xl backdrop:bg-grey-900 backdrop:opacity-60"
    >
      <div className="flex h-full flex-col">
        <header className="flex items-center justify-between gap-2 border-b border-border px-4 py-3">
          <div className="flex min-w-0 items-center gap-2">
            {selectedId ? (
              <Button size="sm" variant="secondary" onClick={() => onSelect(null)}>
                <ArrowLeft className="h-3.5 w-3.5" aria-hidden /> 목록
              </Button>
            ) : (
              <Archive className="h-4 w-4 shrink-0 text-text-muted" aria-hidden />
            )}
            <h2 className="truncate text-sm font-bold text-text-main">
              {selectedId ? (thread?.chat.title ?? "이전 대화") : "이전 대화 아카이브"}
            </h2>
            <Badge status="draft">읽기 전용</Badge>
          </div>
          <button
            type="button"
            aria-label="아카이브 닫기"
            onClick={onClose}
            className="cursor-pointer rounded-lg p-1.5 text-text-muted hover:bg-grey-100 hover:text-text-main"
          >
            <X className="h-4 w-4" aria-hidden />
          </button>
        </header>

        {selectedId ? (
          <div className="flex min-h-0 flex-1 flex-col">
            {loading ? (
              <div className="p-6 text-center text-xs text-text-muted">불러오는 중…</div>
            ) : error ? (
              <div className="p-6 text-center text-xs text-danger-700">{error}</div>
            ) : thread ? (
              <>
                <div className="min-h-0 flex-1 space-y-3 overflow-y-auto p-3 text-sm">
                  {thread.messages.length === 0 ? (
                    <p className="py-8 text-center text-xs text-text-muted">메시지가 없어요.</p>
                  ) : (
                    thread.messages.map((m) => (
                      <GlobalChatMessage
                        key={m.id}
                        message={m}
                        busy={null}
                        liveTurn={null}
                        activeDraftKey=""
                        onReconnectStream={() => {}}
                        onOpenDraft={() => {}}
                        onOpenImage={(images, index) => setViewer({ images, index })}
                      />
                    ))
                  )}
                </div>
                <div className="border-t border-border bg-grey-50 px-4 py-2.5 text-xs text-text-muted">
                  이전 다중 대화방 아카이브예요. 새 메시지는 메인 타임라인에서 보내세요.
                </div>
              </>
            ) : null}
          </div>
        ) : (
          <div className="flex min-h-0 flex-1 flex-col">
            <div className="border-b border-border p-3">
              <div className="relative">
                <Search className="pointer-events-none absolute left-2.5 top-1/2 h-4 w-4 -translate-y-1/2 text-text-muted" aria-hidden />
                <Input
                  type="search"
                  aria-label="아카이브 필터"
                  placeholder="제목 · 미리보기 필터"
                  className="h-8 pl-8 text-sm"
                  value={filter}
                  onChange={(e) => setFilter(e.target.value)}
                />
              </div>
              {actionError && (
                <p role="alert" className="mt-2 text-xs text-danger-700">
                  {actionError}
                </p>
              )}
            </div>
            <nav aria-label="이전 대화 목록" className="min-h-0 flex-1 overflow-y-auto p-2">
              {archives.length === 0 ? (
                <p className="px-3 py-8 text-center text-xs text-text-muted">보관된 이전 대화가 없어요.</p>
              ) : shown.length === 0 ? (
                <p className="px-3 py-8 text-center text-xs text-text-muted">필터에 맞는 대화가 없어요.</p>
              ) : (
                groups.map((g) => (
                  <section key={g.label} className="mb-2">
                    <h3 className="px-3 pb-1 pt-2 text-[11px] font-medium text-text-muted">{g.label}</h3>
                    {g.items.map((c) => (
                      <ArchiveListItem
                        key={c.id}
                        conv={c}
                        onSelect={() => onSelect(c.id)}
                        onRename={(title) => handleRename(c.id, title)}
                        onDelete={() => handleDelete(c.id)}
                      />
                    ))}
                  </section>
                ))
              )}
            </nav>
          </div>
        )}
      </div>
      <AnnotatedImageViewer
        open={viewer !== null}
        images={viewer?.images ?? []}
        index={viewer?.index ?? 0}
        onIndexChange={(index) => setViewer((cur) => (cur ? { ...cur, index } : null))}
        onClose={() => setViewer(null)}
        applyDisabled
        applyDisabledReason="이전 대화 아카이브는 읽기 전용이에요"
      />
    </dialog>
  );
}
