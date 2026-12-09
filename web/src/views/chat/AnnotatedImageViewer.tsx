import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { ArrowUpRight, Check, Hand, Paperclip, Pen, Trash2, Type, Undo2 } from "lucide-react";
import { Button, cn } from "../../ui";
import { ImageViewer, type ImageViewerStageContext } from "./ImageViewer";
import { clampImageIndex, type ViewerImage, type ViewerSize } from "./imageViewerHelpers";
import {
  ANNOTATION_PALETTE,
  ANNOTATION_SIZES,
  clientToNaturalPoint,
  computeAnnotationMetrics,
  exportAnnotatedPng,
  renderAnnotations,
  resolveAnnotationPalette,
  shouldIgnoreImeEnter,
  type Annotation,
  type AnnotationColorId,
  type AnnotationSize,
  type AnnotationTool,
  type ArrowAnnotation,
  type ComposerAttachResult,
  type PenAnnotation,
  type ResolvedAnnotationPalette,
} from "./imageAnnotation";

export interface AnnotatedImageViewerProps {
  open: boolean;
  images: ViewerImage[];
  index: number;
  onIndexChange: (index: number) => void;
  onClose: () => void;
  applyLabel?: string;
  applyDisabled?: boolean;
  applyDisabledReason?: string;
  onApply?: (file: File, index: number) => ComposerAttachResult | Promise<ComposerAttachResult>;
}

interface TextDraft {
  id: number;
  x: number;
  y: number;
  text: string;
}

type PendingAction = { type: "close" } | { type: "switch"; index: number } | null;

const TOOL_ITEMS: readonly { id: AnnotationTool; label: string; icon: typeof Hand }[] = [
  { id: "none", label: "이동", icon: Hand },
  { id: "pen", label: "펜", icon: Pen },
  { id: "arrow", label: "화살표", icon: ArrowUpRight },
  { id: "text", label: "텍스트", icon: Type },
];

interface AnnotationCanvasOverlayProps {
  natural: ViewerSize;
  tool: AnnotationTool;
  annotations: readonly Annotation[];
  liveDraft: PenAnnotation | ArrowAnnotation | null;
  palette: ResolvedAnnotationPalette;
  onPointerDown: (e: React.PointerEvent<HTMLCanvasElement>) => void;
  onPointerMove: (e: React.PointerEvent<HTMLCanvasElement>) => void;
  onPointerUp: (e: React.PointerEvent<HTMLCanvasElement>) => void;
  onPointerCancel: (e: React.PointerEvent<HTMLCanvasElement>) => void;
}

function AnnotationCanvasOverlay({
  natural,
  tool,
  annotations,
  liveDraft,
  palette,
  onPointerDown,
  onPointerMove,
  onPointerUp,
  onPointerCancel,
}: AnnotationCanvasOverlayProps) {
  const canvasRef = useRef<HTMLCanvasElement>(null);

  useLayoutEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas || natural.width <= 0 || natural.height <= 0) return;
    if (canvas.width !== natural.width) canvas.width = natural.width;
    if (canvas.height !== natural.height) canvas.height = natural.height;
    const ctx = canvas.getContext("2d");
    if (!ctx) return;
    ctx.clearRect(0, 0, canvas.width, canvas.height);
    const items = liveDraft ? [...annotations, liveDraft] : annotations;
    renderAnnotations(ctx, items, natural, palette);
  }, [annotations, liveDraft, natural, palette]);

  return (
    <canvas
      ref={canvasRef}
      width={natural.width}
      height={natural.height}
      data-annotation-canvas
      onClick={(e) => {
        if (tool !== "none") e.stopPropagation();
      }}
      onPointerDown={onPointerDown}
      onPointerMove={onPointerMove}
      onPointerUp={onPointerUp}
      onPointerCancel={onPointerCancel}
      className={cn(
        "block h-full w-full",
        tool === "none"
          ? "pointer-events-none"
          : tool === "text"
            ? "pointer-events-auto touch-none cursor-text"
            : "pointer-events-auto touch-none cursor-crosshair",
      )}
    />
  );
}

export function AnnotatedImageViewer({
  open,
  images,
  index,
  onIndexChange,
  onClose,
  applyLabel = "채팅에 첨부",
  applyDisabled = false,
  applyDisabledReason,
  onApply,
}: AnnotatedImageViewerProps) {
  const safeIndex = clampImageIndex(index, images.length);
  const current = open && images.length > 0 ? images[safeIndex] : null;
  const activeKey = current ? `${safeIndex}:${current.url}` : "";

  const [tool, setTool] = useState<AnnotationTool>("none");
  const [colorId, setColorId] = useState<AnnotationColorId>("red");
  const [size, setSize] = useState<AnnotationSize>("medium");
  const [annotations, setAnnotations] = useState<Annotation[]>([]);
  const [liveDraft, setLiveDraft] = useState<PenAnnotation | ArrowAnnotation | null>(null);
  const [textDraft, setTextDraft] = useState<TextDraft | null>(null);
  const [pendingAction, setPendingAction] = useState<PendingAction>(null);
  const [exporting, setExporting] = useState(false);
  const [actionError, setActionError] = useState("");
  const [themeTick, setThemeTick] = useState(0);

  const activePointerIdRef = useRef<number | null>(null);
  const liveDraftRef = useRef<PenAnnotation | ArrowAnnotation | null>(null);
  const composingRef = useRef(false);
  const justEndedCompositionRef = useRef(false);
  const suppressNextCancelRef = useRef(false);
  const nextTextDraftIdRef = useRef(1);

  const hasTextDraft = Boolean(textDraft && textDraft.text.trim().length > 0);
  const hasEdits = annotations.length > 0 || hasTextDraft;

  // Observe root inline style updates from theme switching without importing theme.ts (which touches matchMedia at load).
  useEffect(() => {
    if (!open || typeof document === "undefined" || typeof MutationObserver === "undefined") return;
    setThemeTick((t) => t + 1);
    const observer = new MutationObserver(() => setThemeTick((t) => t + 1));
    observer.observe(document.documentElement, { attributes: true, attributeFilter: ["style"] });
    return () => observer.disconnect();
  }, [open]);

  const palette: ResolvedAnnotationPalette = useMemo(() => {
    void themeTick;
    if (typeof document === "undefined") {
      return resolveAnnotationPalette(null);
    }
    return resolveAnnotationPalette(document.documentElement);
  }, [themeTick]);

  const clearEditingState = useCallback(() => {
    setAnnotations([]);
    setLiveDraft(null);
    liveDraftRef.current = null;
    activePointerIdRef.current = null;
    setTextDraft(null);
    setPendingAction(null);
    setActionError("");
    setExporting(false);
  }, []);

  // Reset per-image annotation state on open/close or image change.
  useEffect(() => {
    void activeKey;
    clearEditingState();
    if (!open) {
      setTool("none");
    }
  }, [open, activeKey, clearEditingState]);

  const commitTextDraft = useCallback((draft: TextDraft | null = textDraft) => {
    if (!draft) return;
    const trimmed = draft.text.trim();
    setTextDraft(null);
    composingRef.current = false;
    justEndedCompositionRef.current = false;
    if (!trimmed) return;
    setAnnotations((prev) => [
      ...prev,
      {
        kind: "text",
        colorId,
        size,
        x: draft.x,
        y: draft.y,
        text: draft.text.replace(/\s+$/, ""),
      },
    ]);
    setPendingAction(null);
    setActionError("");
  }, [colorId, size, textDraft]);

  const selectTool = useCallback((nextTool: AnnotationTool) => {
    if (textDraft) {
      commitTextDraft(textDraft);
    }
    setTool(nextTool);
    setPendingAction(null);
    setActionError("");
  }, [commitTextDraft, textDraft]);

  const undoLast = useCallback(() => {
    setAnnotations((prev) => (prev.length > 0 ? prev.slice(0, -1) : prev));
    setPendingAction(null);
    setActionError("");
  }, []);

  // Global Cmd/Ctrl+Z undo shortcut while viewer is open.
  useEffect(() => {
    if (!open) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.isComposing || e.keyCode === 229 || e.shiftKey || e.altKey) return;
      if (!(e.metaKey || e.ctrlKey) || e.key.toLowerCase() !== "z") return;
      if (e.target instanceof HTMLElement && e.target.closest("input, textarea, select, [contenteditable]")) return;
      e.preventDefault();
      undoLast();
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [open, undoLast]);

  const handleRequestClose = useCallback(() => {
    if (suppressNextCancelRef.current) {
      suppressNextCancelRef.current = false;
      return;
    }
    if (exporting) return;
    if (textDraft && !textDraft.text.trim()) {
      setTextDraft(null);
    }
    if (annotations.length > 0 || (textDraft !== null && textDraft.text.trim().length > 0)) {
      setPendingAction({ type: "close" });
      return;
    }
    clearEditingState();
    onClose();
  }, [annotations.length, clearEditingState, exporting, onClose, textDraft]);

  const handleRequestIndexChange = useCallback((nextIndex: number) => {
    if (exporting || nextIndex === safeIndex) return;
    if (textDraft && !textDraft.text.trim()) {
      setTextDraft(null);
    }
    if (annotations.length > 0 || (textDraft !== null && textDraft.text.trim().length > 0)) {
      setPendingAction({ type: "switch", index: nextIndex });
      return;
    }
    clearEditingState();
    onIndexChange(nextIndex);
  }, [annotations.length, clearEditingState, exporting, onIndexChange, safeIndex, textDraft]);

  const confirmDiscard = useCallback(() => {
    const action = pendingAction;
    clearEditingState();
    if (!action || action.type === "close") {
      onClose();
    } else {
      onIndexChange(action.index);
    }
  }, [clearEditingState, onClose, onIndexChange, pendingAction]);

  const handleApply = useCallback(async (ctx: ImageViewerStageContext) => {
    if (!onApply || applyDisabled || exporting || !ctx.natural) return;
    const imgEl = ctx.getImageElement();
    if (!imgEl) {
      setActionError("이미지 요소를 찾지 못했어요.");
      return;
    }
    const finalAnnotations = [...annotations];
    if (textDraft && textDraft.text.trim()) {
      finalAnnotations.push({
        kind: "text",
        colorId,
        size,
        x: textDraft.x,
        y: textDraft.y,
        text: textDraft.text.replace(/\s+$/, ""),
      });
      setAnnotations(finalAnnotations);
      setTextDraft(null);
    }
    if (finalAnnotations.length === 0) return;

    setExporting(true);
    setActionError("");
    try {
      const file = await exportAnnotatedPng(imgEl, finalAnnotations, ctx.image.name, palette);
      const result = await onApply(file, ctx.index);
      if (result.ok) {
        clearEditingState();
        onClose();
      } else {
        setActionError(result.error);
      }
    } catch (err) {
      setActionError((err as Error).message || "편집 이미지를 만들지 못했어요.");
    } finally {
      setExporting(false);
    }
  }, [annotations, applyDisabled, clearEditingState, colorId, exporting, onApply, onClose, palette, size, textDraft]);

  const handleCanvasPointerDown = (e: React.PointerEvent<HTMLCanvasElement>, natural: ViewerSize) => {
    if (tool === "none" || e.button !== 0 || exporting) return;
    e.stopPropagation();
    setPendingAction(null);
    setActionError("");

    const pt = clientToNaturalPoint(e.clientX, e.clientY, e.currentTarget.getBoundingClientRect(), natural);
    if (tool === "text") {
      e.preventDefault();
      if (textDraft) commitTextDraft(textDraft);
      composingRef.current = false;
      justEndedCompositionRef.current = false;
      const metrics = computeAnnotationMetrics(size, natural);
      const clampedX = Math.max(0, Math.min(pt.x, Math.max(0, natural.width - metrics.fontSize)));
      const clampedY = Math.max(0, Math.min(pt.y, Math.max(0, natural.height - metrics.lineHeight)));
      setTextDraft({ id: nextTextDraftIdRef.current++, x: clampedX, y: clampedY, text: "" });
      return;
    }

    if (activePointerIdRef.current !== null) return;
    activePointerIdRef.current = e.pointerId;
    e.currentTarget.setPointerCapture(e.pointerId);

    const draft: PenAnnotation | ArrowAnnotation = tool === "pen"
      ? { kind: "pen", colorId, size, points: [pt] }
      : { kind: "arrow", colorId, size, from: pt, to: pt };
    liveDraftRef.current = draft;
    setLiveDraft(draft);
  };

  const handleCanvasPointerMove = (e: React.PointerEvent<HTMLCanvasElement>, natural: ViewerSize) => {
    const draft = liveDraftRef.current;
    if (!draft || activePointerIdRef.current !== e.pointerId) return;
    e.stopPropagation();
    const pt = clientToNaturalPoint(e.clientX, e.clientY, e.currentTarget.getBoundingClientRect(), natural);
    if (draft.kind === "pen") {
      const last = draft.points[draft.points.length - 1];
      if (last && Math.hypot(pt.x - last.x, pt.y - last.y) < 1.5) return;
      const next: PenAnnotation = { ...draft, points: [...draft.points, pt] };
      liveDraftRef.current = next;
      setLiveDraft(next);
    } else {
      const next: ArrowAnnotation = { ...draft, to: pt };
      liveDraftRef.current = next;
      setLiveDraft(next);
    }
  };

  const finishStroke = (e: React.PointerEvent<HTMLCanvasElement>, natural: ViewerSize, commit: boolean) => {
    const draft = liveDraftRef.current;
    if (!draft || activePointerIdRef.current !== e.pointerId) return;
    e.stopPropagation();
    activePointerIdRef.current = null;
    liveDraftRef.current = null;
    setLiveDraft(null);
    if (e.currentTarget.hasPointerCapture(e.pointerId)) {
      e.currentTarget.releasePointerCapture(e.pointerId);
    }
    if (!commit) return;

    const pt = clientToNaturalPoint(e.clientX, e.clientY, e.currentTarget.getBoundingClientRect(), natural);
    if (draft.kind === "pen") {
      const last = draft.points[draft.points.length - 1];
      const points = last && (last.x !== pt.x || last.y !== pt.y) ? [...draft.points, pt] : draft.points;
      setAnnotations((prev) => [...prev, { ...draft, points }]);
    } else {
      const metrics = computeAnnotationMetrics(draft.size, natural);
      if (Math.hypot(pt.x - draft.from.x, pt.y - draft.from.y) >= metrics.minArrowLength) {
        setAnnotations((prev) => [...prev, { ...draft, to: pt }]);
      }
    }
  };

  const renderStageOverlay = (ctx: ImageViewerStageContext) => {
    if (!ctx.natural) return null;
    const natural = ctx.natural;
    const textMetrics = computeAnnotationMetrics(size, natural);
    const uiCounterScale = 1 / Math.max(ctx.scale, 0.25);

    return (
      <div className="relative h-full w-full">
        <AnnotationCanvasOverlay
          natural={natural}
          tool={tool}
          annotations={annotations}
          liveDraft={liveDraft}
          palette={palette}
          onPointerDown={(e) => handleCanvasPointerDown(e, natural)}
          onPointerMove={(e) => handleCanvasPointerMove(e, natural)}
          onPointerUp={(e) => finishStroke(e, natural, true)}
          onPointerCancel={(e) => finishStroke(e, natural, false)}
        />
        {textDraft && (
          <div
            key={textDraft.id}
            data-annotation-text-editor
            style={{ left: textDraft.x, top: textDraft.y }}
            onPointerDown={(e) => e.stopPropagation()}
            onClick={(e) => e.stopPropagation()}
            onKeyDown={(e) => {
              if (e.key === "Escape") {
                e.preventDefault();
                e.stopPropagation();
                suppressNextCancelRef.current = true;
                setTimeout(() => { suppressNextCancelRef.current = false; }, 0);
                composingRef.current = false;
                justEndedCompositionRef.current = false;
                setTextDraft(null);
              }
            }}
            className="absolute z-10 flex flex-col items-start gap-1"
          >
            <textarea
              autoFocus
              wrap="off"
              rows={Math.min(5, Math.max(1, textDraft.text.split("\n").length))}
              aria-label="이미지 텍스트 메모"
              placeholder="텍스트 입력…"
              value={textDraft.text}
              onChange={(e) => setTextDraft((cur) => (cur ? { ...cur, text: e.target.value } : null))}
              onCompositionStart={() => {
                composingRef.current = true;
                justEndedCompositionRef.current = false;
              }}
              onCompositionEnd={() => {
                composingRef.current = false;
                justEndedCompositionRef.current = true;
                setTimeout(() => { justEndedCompositionRef.current = false; }, 0);
              }}
              onKeyDown={(e) => {
                if (e.key === "Enter" && !e.shiftKey) {
                  if (
                    shouldIgnoreImeEnter(
                      e.nativeEvent.isComposing,
                      e.keyCode,
                      composingRef.current || justEndedCompositionRef.current,
                    )
                  ) {
                    return;
                  }
                  e.preventDefault();
                  e.stopPropagation();
                  commitTextDraft();
                } else if (e.key !== "Process") {
                  justEndedCompositionRef.current = false;
                }
              }}
              style={{
                fontSize: textMetrics.fontSize,
                lineHeight: 1.25,
                color: palette.colors[colorId] || undefined,
                minWidth: Math.max(120, textMetrics.fontSize * 6),
              }}
              className="resize-none overflow-x-auto whitespace-pre rounded border-2 border-primary bg-surface px-1.5 py-0.5 font-semibold shadow-md outline-none"
            />
            <div
              style={{ transform: `scale(${uiCounterScale})`, transformOrigin: "top left" }}
              className="flex items-center gap-1 rounded-md border border-border bg-surface p-1 shadow-md"
            >
              <Button size="sm" variant="primary" onClick={() => commitTextDraft()}>
                <Check className="h-3.5 w-3.5" />
                확인
              </Button>
              <Button size="sm" variant="secondary" onClick={() => setTextDraft(null)}>
                취소
              </Button>
              <span className="px-1 text-[11px] whitespace-nowrap text-text-muted">Enter 확정 · Shift+Enter 줄바꿈</span>
            </div>
          </div>
        )}
      </div>
    );
  };

  const renderFooter = (ctx: ImageViewerStageContext) => (
    <div className="flex flex-col gap-2">
      {pendingAction && (
        <div
          role="alert"
          data-annotation-discard-banner
          className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-warning-300 bg-warning-50 px-3 py-2 text-xs text-warning-900"
        >
          <span>
            편집 중인 내용이 있어요. {pendingAction.type === "close" ? "저장하지 않고 닫을까요?" : "저장하지 않고 다른 이미지로 이동할까요?"}
          </span>
          <div className="flex items-center gap-1.5">
            <Button size="sm" variant="secondary" onClick={() => setPendingAction(null)}>
              계속 편집
            </Button>
            <Button size="sm" variant="primary" onClick={confirmDiscard}>
              {pendingAction.type === "close" ? "버리고 닫기" : "버리고 이동"}
            </Button>
          </div>
        </div>
      )}

      {actionError && (
        <p role="alert" className="text-xs text-danger-700">
          {actionError}
        </p>
      )}

      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex flex-wrap items-center gap-2">
          <div className="flex items-center gap-1" role="group" aria-label="주석 도구">
            {TOOL_ITEMS.map(({ id, label, icon: Icon }) => {
              const active = tool === id;
              return (
                <Button
                  key={id}
                  size="sm"
                  variant={active ? "primary" : "secondary"}
                  aria-pressed={active}
                  onClick={() => selectTool(id)}
                >
                  <Icon className="h-3.5 w-3.5" />
                  <span>{label}</span>
                </Button>
              );
            })}
          </div>

          <div className="flex items-center gap-1.5 rounded-lg border border-border bg-grey-50 px-2 py-1" role="group" aria-label="색상">
            {ANNOTATION_PALETTE.map((item) => {
              const active = colorId === item.id;
              const swatchClass = palette.darkMode ? item.darkSwatchClass : item.lightSwatchClass;
              return (
                <button
                  key={item.id}
                  type="button"
                  aria-label={item.label}
                  title={item.label}
                  aria-pressed={active}
                  onClick={() => setColorId(item.id)}
                  className={cn(
                    "h-5 w-5 cursor-pointer rounded-full border border-grey-300 transition-transform outline-none focus-visible:ring-2 focus-visible:ring-primary-200",
                    swatchClass,
                    active ? "scale-110 ring-2 ring-primary ring-offset-1 ring-offset-surface" : "hover:scale-105",
                  )}
                />
              );
            })}
          </div>

          <div className="flex items-center gap-1" role="group" aria-label="굵기 및 크기">
            {ANNOTATION_SIZES.map((item) => {
              const active = size === item.id;
              return (
                <Button
                  key={item.id}
                  size="sm"
                  variant={active ? "primary" : "secondary"}
                  aria-pressed={active}
                  onClick={() => setSize(item.id)}
                >
                  {item.label}
                </Button>
              );
            })}
          </div>
        </div>

        <div className="flex flex-wrap items-center gap-1.5">
          <Button
            size="sm"
            variant="secondary"
            aria-label="실행 취소"
            title="실행 취소 (⌘Z / Ctrl+Z)"
            disabled={annotations.length === 0 || exporting}
            onClick={undoLast}
          >
            <Undo2 className="h-3.5 w-3.5" />
            <span>실행 취소</span>
          </Button>
          <Button
            size="sm"
            variant="secondary"
            aria-label="초기화"
            title="전체 지우기"
            disabled={!hasEdits || exporting}
            onClick={clearEditingState}
          >
            <Trash2 className="h-3.5 w-3.5" />
            <span>초기화</span>
          </Button>
          {onApply && (
            <Button
              size="sm"
              variant="primary"
              disabled={!hasEdits || applyDisabled || !ctx.natural || exporting}
              loading={exporting}
              title={applyDisabled && applyDisabledReason ? applyDisabledReason : undefined}
              onClick={() => void handleApply(ctx)}
            >
              {applyLabel === "적용" ? <Check className="h-3.5 w-3.5" /> : <Paperclip className="h-3.5 w-3.5" />}
              <span>{applyLabel}</span>
            </Button>
          )}
        </div>
      </div>

      {onApply && applyDisabled && applyDisabledReason && (
        <p role="status" className="text-xs text-text-muted">
          {applyDisabledReason}
        </p>
      )}
    </div>
  );

  return (
    <ImageViewer
      open={open}
      images={images}
      index={safeIndex}
      onIndexChange={handleRequestIndexChange}
      onClose={handleRequestClose}
      panDisabled={tool !== "none"}
      stageOverlay={renderStageOverlay}
      footerSlot={renderFooter}
    />
  );
}
