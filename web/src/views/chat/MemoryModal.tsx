import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { BookOpen, RotateCcw, X } from "lucide-react";
import { ago } from "../../lib";
import { Button, cn } from "../../ui";
import { getProjectMemory, updateProjectMemory } from "./api";
import { memoryCounterState, PROJECT_MEMORY_MAX_CHARS } from "./chatHelpers";
import type { ProjectMemory } from "./types";

export interface MemoryModalProps {
  open: boolean;
  projectId: string;
  projectName: string;
  refreshTick?: number;
  onClose: () => void;
}

export function MemoryModal({ open, projectId, projectName, refreshTick = 0, onClose }: MemoryModalProps) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const downOnBackdrop = useRef(false);
  const isOpenRef = useRef(open);
  isOpenRef.current = open;

  const [memory, setMemory] = useState<ProjectMemory | null>(null);
  const [draft, setDraft] = useState("");
  const [loading, setLoading] = useState(false);
  const [loadFailed, setLoadFailed] = useState(false);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");
  const [retryCount, setRetryCount] = useState(0);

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
    if (!open) return;
    void refreshTick;
    void retryCount;
    const ctrl = new AbortController();
    setLoading(true);
    setLoadFailed(false);
    setMemory(null);
    setDraft("");
    setError("");
    setNotice("");
    void getProjectMemory(projectId, ctrl.signal)
      .then((res) => {
        if (ctrl.signal.aborted) return;
        setMemory(res);
        setDraft(res.content);
      })
      .catch((e) => {
        if (ctrl.signal.aborted) return;
        setLoadFailed(true);
        setError((e as Error).message);
      })
      .finally(() => {
        if (!ctrl.signal.aborted) setLoading(false);
      });
    return () => ctrl.abort();
  }, [open, projectId, refreshTick, retryCount]);

  const maxLength = memory?.max_length ?? PROJECT_MEMORY_MAX_CHARS;
  const counter = memoryCounterState(draft, maxLength);
  const dirty = memory !== null && draft !== memory.content;

  const handleSave = async () => {
    if (counter.overLimit || saving) return;
    setSaving(true);
    setError("");
    setNotice("");
    try {
      const saved = await updateProjectMemory(projectId, draft);
      setMemory(saved);
      setDraft(saved.content);
      setNotice("프로젝트 메모리를 저장했어요.");
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setSaving(false);
    }
  };

  const handleReset = async () => {
    if (saving || (!draft && !memory?.content)) return;
    if (!confirm("프로젝트 메모리를 모두 비울까요?")) return;
    setSaving(true);
    setError("");
    setNotice("");
    try {
      const saved = await updateProjectMemory(projectId, "");
      setMemory(saved);
      setDraft("");
      setNotice("프로젝트 메모리를 초기화했어요.");
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setSaving(false);
    }
  };

  return (
    <dialog
      ref={dialogRef}
      aria-label="프로젝트 메모리"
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
      className="m-auto w-[calc(100vw-2rem)] max-w-2xl overflow-hidden rounded-xl border border-border bg-surface p-0 text-text-main shadow-xl backdrop:bg-grey-900 backdrop:opacity-60"
    >
      <div className="flex max-h-[calc(100dvh-2rem)] flex-col">
        <header className="flex items-center justify-between gap-2 border-b border-border px-5 py-3.5">
          <div className="flex min-w-0 items-center gap-2">
            <BookOpen className="h-4 w-4 shrink-0 text-primary" />
            <h2 className="truncate text-base font-bold text-text-main">프로젝트 메모리</h2>
            <span className="truncate text-xs text-text-muted">{projectName}</span>
          </div>
          <button
            type="button"
            aria-label="닫기"
            onClick={onClose}
            className="cursor-pointer rounded-lg p-1.5 text-text-muted hover:bg-grey-100 hover:text-text-main"
          >
            <X className="h-4 w-4" />
          </button>
        </header>

        <div className="space-y-3 overflow-y-auto px-5 py-4 text-sm">
          <p className="text-xs text-text-muted">
            프로젝트 채팅에서 새 세션이 시작될 때 자동으로 주입되는 상시 메모리예요. 결정 사항, 아키텍처 맥락, 자주 쓰는 규칙을 정리해 두세요.
          </p>

          {loading ? (
            <div className="rounded-lg border border-border bg-grey-50 p-6 text-center text-xs text-text-muted">
              메모리를 불러오는 중…
            </div>
          ) : loadFailed ? null : (
            <>
              <textarea
                aria-label="프로젝트 메모리 내용"
                rows={12}
                value={draft}
                onChange={(e) => {
                  setDraft(e.target.value);
                  setNotice("");
                }}
                placeholder="아직 저장된 프로젝트 메모리가 없어요. 채팅 압축 시 자동 정리되거나 여기서 직접 편집할 수 있어요."
                className={cn(
                  "w-full resize-y rounded-lg border bg-surface px-3 py-2 font-mono text-xs leading-relaxed text-text-main outline-none transition-colors focus:ring-2",
                  counter.overLimit
                    ? "border-danger-500 focus:border-danger-600 focus:ring-danger-200"
                    : "border-border hover:border-grey-300 focus:border-primary focus:ring-primary-200",
                )}
              />

              <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
                <div className="text-text-muted">
                  {memory?.updated_at ? (
                    <>
                      마지막 수정 {ago(memory.updated_at)}
                      {memory.updated_by ? ` · ${memory.updated_by}` : ""}
                    </>
                  ) : (
                    "저장된 내용 없음"
                  )}
                </div>
                <div className={cn("tabular-nums font-medium", counter.overLimit ? "text-danger-700" : "text-text-muted")}>
                  <span>{counter.ratioLabel}</span>
                  <span className="ml-2">
                    {counter.overLimit
                      ? `(${Math.abs(counter.remaining).toLocaleString()}자 초과)`
                      : `(남은 글자 ${counter.remaining.toLocaleString()}자)`}
                  </span>
                </div>
              </div>
            </>
          )}

          {error && (
            <div role="alert" className="flex flex-wrap items-center justify-between gap-2 text-xs text-danger-700">
              <span>{error}</span>
              {loadFailed && !loading && (
                <Button size="sm" variant="secondary" onClick={() => setRetryCount((n) => n + 1)}>
                  다시 불러오기
                </Button>
              )}
            </div>
          )}
          {notice && (
            <p role="status" className="text-xs text-success-700">
              {notice}
            </p>
          )}
        </div>

        <footer className="flex flex-wrap items-center justify-between gap-2 border-t border-border bg-grey-50 px-5 py-3">
          <Button
            size="sm"
            variant="secondary"
            disabled={loading || loadFailed || saving || (!draft && !memory?.content)}
            onClick={handleReset}
          >
            <RotateCcw className="h-3.5 w-3.5" /> 초기화
          </Button>
          <div className="flex items-center gap-2">
            <Button size="sm" variant="secondary" onClick={onClose}>
              닫기
            </Button>
            <Button
              size="sm"
              loading={saving}
              disabled={loading || loadFailed || saving || counter.overLimit || !dirty}
              onClick={handleSave}
            >
              저장
            </Button>
          </div>
        </footer>
      </div>
    </dialog>
  );
}
