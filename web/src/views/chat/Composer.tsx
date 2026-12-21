import { useImperativeHandle, useLayoutEffect, useRef, useState, type Ref } from "react";
import { FileText, Paperclip, X } from "lucide-react";
import { Button, cn } from "../../ui";
import { AnnotatedImageViewer } from "./AnnotatedImageViewer";
import { hasDraggedFiles, hasOpenModalDialog, isLeavingDropZone } from "./chatHelpers";
import {
  COMPOSER_MAX_TOTAL,
  validateAddAttachments,
  validateReplaceAttachment,
  type ComposerAttachResult,
} from "./imageAnnotation";
import { viewerImagesFromDrafts } from "./imageViewerHelpers";
import type { Upload } from "./types";

export type { ComposerAttachResult };

export interface ComposerHandle {
  addFiles: (files: FileList | File[]) => ComposerAttachResult;
  replaceFile: (index: number, file: File) => ComposerAttachResult;
  dropFiles: (files: FileList | File[]) => void;
}

const b64 = (f: File) => new Promise<string>((ok, fail) => {
  const r = new FileReader();
  r.onload = () => ok(String(r.result).split(",", 2)[1] ?? "");
  r.onerror = () => fail(r.error);
  r.readAsDataURL(f);
});

type Attachment = { file: File; url: string | null };

function revokePreview({ url }: Attachment) {
  if (url) URL.revokeObjectURL(url);
}

export interface ComposerProps {
  ref?: Ref<ComposerHandle>;
  disabled: boolean;
  busy: boolean;
  onSend: (t: string, files: Upload[]) => Promise<boolean>;
  placeholder: string;
  onBtwClick?: () => void;
  btwActive?: boolean;
  dropHandledByParent?: boolean;
  allowAttachments?: boolean;
}

export function Composer({
  ref,
  disabled,
  busy,
  onSend,
  placeholder,
  onBtwClick,
  btwActive = false,
  dropHandledByParent = false,
  allowAttachments = true,
}: ComposerProps) {
  const [text, setText] = useState("");
  const [files, setFiles] = useState<Attachment[]>([]);
  const [error, setError] = useState("");
  const [drag, setDrag] = useState(false);
  const [reading, setReading] = useState(false); // base64 read + send: one at a time, files frozen meanwhile
  const [previewIndex, setPreviewIndex] = useState<number | null>(null);
  const locked = disabled || busy || reading;
  const picker = useRef<HTMLInputElement>(null);
  const mountedFiles = useRef<Attachment[] | null>(null);
  useLayoutEffect(() => {
    mountedFiles.current = [];
    return () => {
      mountedFiles.current?.forEach(revokePreview);
      mountedFiles.current = null;
    };
  }, []);
  const updateFiles = (next: Attachment[]) => {
    mountedFiles.current = next;
    setFiles(next);
  };
  const addFiles = (list: FileList | File[]): ComposerAttachResult => {
    const picked = Array.from(list);
    if (!picked.length) return { ok: true };
    if (!allowAttachments) {
      return { ok: false, error: "지금은 파일 첨부를 지원하지 않아요" };
    }
    const current = mountedFiles.current;
    if (!current || locked) {
      return { ok: false, error: "지금은 파일을 첨부할 수 없어요" };
    }
    const validationError = validateAddAttachments(current.map((f) => f.file.size), picked);
    if (validationError) {
      return { ok: false, error: validationError };
    }
    setError("");
    // pasted screenshots are all "image.png"; the server keeps them apart
    const added = picked.map((file) => ({ file, url: file.type.startsWith("image/") ? URL.createObjectURL(file) : null }));
    updateFiles([...current, ...added]);
    return { ok: true };
  };
  const replaceFile = (index: number, file: File): ComposerAttachResult => {
    const current = mountedFiles.current;
    if (!current || locked) {
      return { ok: false, error: "지금은 첨부를 바꿀 수 없어요" };
    }
    const validationError = validateReplaceAttachment(current.map((f) => f.file.size), index, file);
    if (validationError) {
      return { ok: false, error: validationError };
    }
    const replacement: Attachment = {
      file,
      url: file.type.startsWith("image/") ? URL.createObjectURL(file) : null,
    };
    const prev = current[index];
    if (prev) revokePreview(prev);
    const next = current.map((item, i) => (i === index ? replacement : item));
    setError("");
    updateFiles(next);
    return { ok: true };
  };
  const add = (list: FileList | File[]) => {
    const res = addFiles(list);
    if (!res.ok && !locked) {
      setError(res.error);
    }
  };
  useImperativeHandle(ref, () => ({ addFiles, replaceFile, dropFiles: add }));
  const remove = (i: number) => {
    const current = mountedFiles.current;
    if (locked || !current?.[i]) return;
    revokePreview(current[i]);
    const next = current.filter((_, j) => j !== i);
    updateFiles(next);
    if (next.every((item) => !item.url)) setPreviewIndex(null);
  };
  const send = async () => {
    const batch = mountedFiles.current;
    if (!batch || (!text.trim() && !batch.length) || locked) return;
    if (batch.reduce((n, f) => n + f.file.size, 0) > COMPOSER_MAX_TOTAL) return setError("첨부가 너무 커요 (한 메시지에 45MB까지)");
    setReading(true);
    setText("");
    let sent = false;
    try {
      let uploads: Upload[];
      try {
        uploads = await Promise.all(batch.map(async ({ file }) => ({ name: file.name || "file", data: await b64(file) })));
      } catch (e) {
        if (mountedFiles.current === batch) setError(`파일을 읽지 못했어요: ${(e as Error).message}`);
        return;
      }
      // The user may have switched conversations while the FileReaders were running.
      if (mountedFiles.current !== batch) return;
      sent = await onSend(text, uploads);
    } finally {
      if (mountedFiles.current === batch) {
        setReading(false);
        if (sent) {
          batch.forEach(revokePreview);
          updateFiles([]);
          setPreviewIndex(null);
          setError("");
        } else if (text) {
          setText((cur) => cur ? `${text}\n${cur}` : text);
        }
      }
    }
  };
  const { images: previewImages, indexByDraft, draftIndices } = viewerImagesFromDrafts(files);
  const viewerOpen = previewIndex !== null && previewImages.length > 0;
  return (
    <div
      className={cn("border-t border-border p-3", !dropHandledByParent && drag && !locked && "bg-primary-50")}
      onDragOver={
        dropHandledByParent || !allowAttachments
          ? undefined
          : (e) => {
              if (!hasDraggedFiles(e.dataTransfer)) return;
              e.preventDefault();
              if (locked || hasOpenModalDialog()) {
                e.dataTransfer.dropEffect = "none";
                setDrag(false);
                return;
              }
              e.dataTransfer.dropEffect = "copy";
              setDrag(true);
            }
      }
      onDragLeave={
        dropHandledByParent || !allowAttachments
          ? undefined
          : (e) => {
              if (isLeavingDropZone(e.currentTarget, e.relatedTarget)) setDrag(false);
            }
      }
      onDrop={
        dropHandledByParent || !allowAttachments
          ? undefined
          : (e) => {
              if (!hasDraggedFiles(e.dataTransfer)) return;
              e.preventDefault();
              setDrag(false);
              if (!locked && !hasOpenModalDialog() && e.dataTransfer.files.length > 0) add(e.dataTransfer.files);
            }
      }
    >
      {error && <p role="alert" className="mb-2 text-sm text-danger-700">{error}</p>}
      {files.length > 0 && (
        <ul aria-label="첨부할 파일" className="mb-2 flex flex-wrap gap-2">
          {files.map((f, i) => (
            <li key={`${f.file.name}-${i}`} className="relative flex items-center gap-1 rounded-md border border-border bg-surface p-1 pr-7 text-xs text-text-main">
              {f.url ? (
                <button
                  type="button"
                  onClick={() => setPreviewIndex(indexByDraft.get(i) ?? 0)}
                  title={`${f.file.name} 미리보기`}
                  aria-label={`${f.file.name} 미리보기`}
                  className="shrink-0 cursor-zoom-in rounded outline-none focus-visible:ring-2 focus-visible:ring-primary-200"
                >
                  <img src={f.url} alt={f.file.name} className="block h-14 w-14 rounded object-cover transition-opacity hover:opacity-90" />
                </button>
              ) : <FileText className="h-4 w-4 text-text-muted" />}
              <span className="max-w-40 truncate">{f.file.name}</span>
              <button type="button" aria-label={`${f.file.name} 빼기`} disabled={locked} onClick={() => remove(i)}
                className="absolute right-1 top-1 rounded p-0.5 text-text-muted hover:bg-grey-50 hover:text-text-main">
                <X className="h-3.5 w-3.5" />
              </button>
            </li>
          ))}
        </ul>
      )}
      <div className="flex items-end gap-2">
        {allowAttachments && (
          <>
            <input ref={picker} type="file" multiple hidden onChange={(e) => { if (e.target.files) add(e.target.files); e.target.value = ""; }} />
            <Button variant="secondary" aria-label="파일 첨부" title="파일 첨부 (붙여넣기 · 끌어놓기도 돼요)" disabled={locked} onClick={() => picker.current?.click()}>
              <Paperclip className="h-4 w-4" />
            </Button>
          </>
        )}
        {onBtwClick && (
          <Button
            variant="secondary"
            aria-pressed={btwActive}
            title="/btw 임시 사이드 패널 열기"
            onClick={onBtwClick}
            className={cn("font-mono text-xs", btwActive && "border-primary text-primary-700 bg-primary-50")}
          >
            /btw
          </Button>
        )}
        <textarea
          aria-label="메시지"
          rows={Math.min(8, Math.max(2, text.split("\n").length))}
          value={text}
          placeholder={placeholder}
          disabled={disabled}
          onChange={(e) => setText(e.target.value)}
          onPaste={(e) => {
            if (!allowAttachments) return;
            // a screenshot comes as a file with no text; Office/iWork copies carry a PNG next to the text, keep the text
            if (e.clipboardData.files.length && !e.clipboardData.getData("text/plain")) {
              e.preventDefault();
              add(e.clipboardData.files);
            }
          }}
          onKeyDown={(e) => {
            // Enter sends, Shift+Enter is a new line; not while the IME is composing Hangul
            if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
              e.preventDefault();
              void send();
            }
          }}
          className="min-h-10 flex-1 resize-none rounded-lg border border-border bg-surface px-3 py-2 text-sm text-text-main outline-none transition-colors hover:border-grey-300 focus:border-primary focus:ring-2 focus:ring-primary-200 disabled:cursor-not-allowed disabled:opacity-60"
        />
        <Button onClick={send} disabled={locked || (!text.trim() && !files.length)} loading={busy || reading}>보내기</Button>
      </div>
      <AnnotatedImageViewer
        open={viewerOpen}
        images={previewImages}
        index={previewIndex ?? 0}
        onIndexChange={setPreviewIndex}
        onClose={() => setPreviewIndex(null)}
        applyLabel="적용"
        applyDisabled={locked}
        applyDisabledReason={
          busy || reading
            ? "전송 중에는 편집을 적용할 수 없어요"
            : disabled
              ? "지금은 첨부를 바꿀 수 없어요"
              : undefined
        }
        onApply={(file, viewerIdx) => {
          const draftIdx = draftIndices[viewerIdx];
          return draftIdx === undefined
            ? { ok: false, error: "대상 첨부를 찾을 수 없어요" }
            : replaceFile(draftIdx, file);
        }}
      />
    </div>
  );
}
