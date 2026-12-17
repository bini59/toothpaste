import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { Archive, ArrowLeft, MessageSquare, Search, X } from "lucide-react";
import { ago } from "../../lib";
import type { Project } from "../../types";
import { Badge, Button, Input } from "../../ui";
import { getThread } from "./api";
import { Messages } from "./Messages";
import type { ChatConversation, ChatThread } from "./types";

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

export interface ArchiveDrawerProps {
  open: boolean;
  project: Project;
  archives: ChatConversation[];
  selectedId: string | null;
  highlightMessageId?: number | null;
  onSelect: (id: string | null) => void;
  onClose: () => void;
}

export function ArchiveDrawer({
  open,
  project,
  archives,
  selectedId,
  highlightMessageId = null,
  onSelect,
  onClose,
}: ArchiveDrawerProps) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const downOnBackdrop = useRef(false);
  const isOpenRef = useRef(open);
  isOpenRef.current = open;

  const [filter, setFilter] = useState("");
  const [thread, setThread] = useState<ChatThread | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState("");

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
    void getThread(selectedId, ctrl.signal)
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
                <ArrowLeft className="h-3.5 w-3.5" /> 목록
              </Button>
            ) : (
              <Archive className="h-4 w-4 shrink-0 text-text-muted" />
            )}
            <h2 className="truncate text-sm font-bold text-text-main">
              {selectedId ? (thread?.conversation.title ?? "이전 대화") : "이전 대화 아카이브"}
            </h2>
            <Badge status="draft">읽기 전용</Badge>
          </div>
          <button
            type="button"
            aria-label="아카이브 닫기"
            onClick={onClose}
            className="cursor-pointer rounded-lg p-1.5 text-text-muted hover:bg-grey-100 hover:text-text-main"
          >
            <X className="h-4 w-4" />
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
                <Messages
                  project={project}
                  thread={thread}
                  sending={null}
                  attachDisabled
                  attachDisabledReason="이전 대화 아카이브는 읽기 전용이에요"
                  highlightMessageId={highlightMessageId}
                />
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
                <Search className="pointer-events-none absolute left-2.5 top-1/2 h-4 w-4 -translate-y-1/2 text-text-muted" />
                <Input
                  type="search"
                  aria-label="아카이브 필터"
                  placeholder="제목 · 미리보기 필터"
                  className="h-8 pl-8 text-sm"
                  value={filter}
                  onChange={(e) => setFilter(e.target.value)}
                />
              </div>
            </div>
            <nav aria-label="이전 대화 목록" className="min-h-0 flex-1 overflow-y-auto p-2">
              {archives.length === 0 ? (
                <p className="px-3 py-8 text-center text-xs text-text-muted">
                  보관된 이전 대화가 없어요.
                </p>
              ) : shown.length === 0 ? (
                <p className="px-3 py-8 text-center text-xs text-text-muted">
                  필터에 맞는 대화가 없어요.
                </p>
              ) : (
                groups.map((g) => (
                  <section key={g.label} className="mb-2">
                    <h3 className="px-3 pb-1 pt-2 text-[11px] font-medium text-text-muted">{g.label}</h3>
                    {g.items.map((c) => (
                      <button
                        key={c.id}
                        type="button"
                        onClick={() => onSelect(c.id)}
                        className="block w-full rounded-lg px-3 py-2 text-left text-sm text-text-main transition-colors hover:bg-grey-50"
                      >
                        <span className="flex items-center gap-1.5">
                          <MessageSquare className="h-4 w-4 shrink-0 text-text-muted" />
                          <span className="min-w-0 flex-1 truncate font-medium">{c.title}</span>
                          <span className="shrink-0 text-[11px] text-text-muted">{ago(c.updated_at)}</span>
                        </span>
                        {c.preview && (
                          <span className="mt-0.5 block truncate pl-[22px] text-xs text-text-muted">
                            {c.preview}
                          </span>
                        )}
                      </button>
                    ))}
                  </section>
                ))
              )}
            </nav>
          </div>
        )}
      </div>
    </dialog>
  );
}
