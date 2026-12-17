import { useCallback, useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { ChevronLeft, ChevronRight, Download, ExternalLink, X, ZoomIn, ZoomOut } from "lucide-react";
import { evaluateServerCapabilities } from "../../app/capabilities";
import { useActiveProfile } from "../../app/profiles";
import { downloadRemoteFile, openRemoteFile, useResolvedFileUrl } from "../../app/remoteFiles";
import { Badge, Button, cn } from "../../ui";
import {
  canPanImage,
  clampImageIndex,
  clampPanOffset,
  clampScale,
  computeFitScale,
  minScaleFor,
  stepImageIndex,
  stepZoom,
  VIEWER_MAX_SCALE,
  wheelZoom,
  zoomAroundPoint,
  type ViewerImage,
  type ViewerPoint,
  type ViewerSize,
  type ViewerZoomMode,
} from "./imageViewerHelpers";

export interface ImageViewerStageContext {
  image: ViewerImage;
  index: number;
  scale: number;
  fitScale: number;
  mode: ViewerZoomMode;
  offset: ViewerPoint;
  natural: ViewerSize | null;
  stage: ViewerSize;
  getImageElement: () => HTMLImageElement | null;
}

export interface ImageViewerProps {
  open: boolean;
  images: ViewerImage[];
  index: number;
  onIndexChange: (index: number) => void;
  onClose: () => void;
  /** Optional extra toolbar controls (e.g. drawing/annotation tools, attach-to-chat action). */
  toolbarSlot?: ReactNode | ((ctx: ImageViewerStageContext) => ReactNode);
  /** Optional overlay rendered inside the transformed image box (aligned 1:1 with natural image coords). */
  stageOverlay?: ReactNode | ((ctx: ImageViewerStageContext) => ReactNode);
  /** Optional bottom bar slot (e.g. annotation memo bar). */
  footerSlot?: ReactNode | ((ctx: ImageViewerStageContext) => ReactNode);
  /** Disable pointer-drag panning (e.g. while a drawing tool is active). */
  panDisabled?: boolean;
}

function renderSlot<T>(slot: ReactNode | ((ctx: T) => ReactNode) | undefined, ctx: T): ReactNode {
  return typeof slot === "function" ? slot(ctx) : slot;
}

export function ImageViewer({
  open,
  images,
  index,
  onIndexChange,
  onClose,
  toolbarSlot,
  stageOverlay,
  footerSlot,
  panDisabled = false,
}: ImageViewerProps) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const stageRef = useRef<HTMLDivElement>(null);
  const imgRef = useRef<HTMLImageElement>(null);
  const downOnBackdrop = useRef(false);
  const downPointRef = useRef<ViewerPoint | null>(null);
  const didDragRef = useRef(false);
  const dragStartRef = useRef<{ pointerId: number; clientX: number; clientY: number; offset: ViewerPoint } | null>(null);

  const safeIndex = clampImageIndex(index, images.length);
  const current = open && images.length > 0 ? images[safeIndex] : null;
  const profile = useActiveProfile();
  const isRemote = Boolean(profile.url);
  const { supportsFileToken } = evaluateServerCapabilities(profile.meta, {
    isRemote,
    metaLegacy: Boolean(profile.metaLegacy) || (isRemote && !profile.meta),
  });
  const { src: resolvedSrc, loading: imageLoading, error: resolvedError } = useResolvedFileUrl(current?.url);
  const isOpen = Boolean(current);
  const isOpenRef = useRef(isOpen);
  isOpenRef.current = isOpen;
  const activeKey = current ? `${safeIndex}:${current.url}` : "";

  const [stage, setStage] = useState<ViewerSize>({ width: 0, height: 0 });
  const [natural, setNatural] = useState<ViewerSize | null>(null);
  const [mode, setMode] = useState<ViewerZoomMode>("fit");
  const [scale, setScale] = useState(1);
  const [offset, setOffset] = useState<ViewerPoint>({ x: 0, y: 0 });
  const [loadError, setLoadError] = useState(false);
  const [dragging, setDragging] = useState(false);

  const fitScale = natural ? computeFitScale(stage, natural) : 1;
  const effectiveScale = mode === "fit" ? fitScale : scale;
  const panEnabled = !panDisabled && canPanImage(stage, natural, effectiveScale);
  const ready = Boolean(natural && stage.width > 0 && stage.height > 0);

  const stateRef = useRef({
    stage,
    natural,
    mode,
    effectiveScale,
    fitScale,
    offset,
  });
  stateRef.current = { stage, natural, mode, effectiveScale, fitScale, offset };

  // Keep native modal open/close synced before measuring the stage.
  useLayoutEffect(() => {
    const dialog = dialogRef.current;
    if (!dialog) return;
    if (isOpen && !dialog.open) {
      dialog.showModal();
    } else if (!isOpen && dialog.open) {
      dialog.close();
    }
  }, [isOpen]);

  // Ensure a mounted open modal closes on unmount.
  useEffect(() => () => {
    if (dialogRef.current?.open) dialogRef.current.close();
  }, []);

  // Reset per-image view state on open or image switch, and handle cached images synchronously.
  useLayoutEffect(() => {
    void open;
    void activeKey;
    setMode("fit");
    setScale(1);
    setOffset({ x: 0, y: 0 });
    setLoadError(false);
    setDragging(false);
    dragStartRef.current = null;

    const stageEl = stageRef.current;
    if (stageEl) {
      const rect = stageEl.getBoundingClientRect();
      if (rect.width > 0 && rect.height > 0) {
        setStage({ width: rect.width, height: rect.height });
      }
    }

    const img = imgRef.current;
    if (img && img.complete && img.naturalWidth > 0) {
      setNatural({ width: img.naturalWidth, height: img.naturalHeight });
    } else {
      setNatural(null);
    }
  }, [open, activeKey]);

  // Observe stage size changes and keep pan offset clamped within bounds.
  useEffect(() => {
    if (!isOpen) return;
    const stageEl = stageRef.current;
    if (!stageEl || typeof ResizeObserver === "undefined") return;

    const updateSize = (width: number, height: number) => {
      if (width <= 0 || height <= 0) return;
      setStage((prev) => (prev.width === width && prev.height === height ? prev : { width, height }));
      const cur = stateRef.current;
      if (cur.natural && cur.mode === "manual") {
        setOffset((prev) => clampPanOffset(prev, { width, height }, cur.natural!, cur.effectiveScale));
      }
    };

    const rect = stageEl.getBoundingClientRect();
    updateSize(rect.width, rect.height);

    const observer = new ResizeObserver((entries) => {
      const box = entries[0]?.contentRect;
      if (box) updateSize(box.width, box.height);
    });
    observer.observe(stageEl);
    return () => observer.disconnect();
  }, [isOpen]);

  // Attach non-passive wheel listener so wheel zooming prevents background scroll.
  useEffect(() => {
    if (!isOpen) return;
    const stageEl = stageRef.current;
    if (!stageEl) return;

    const onWheel = (e: WheelEvent) => {
      const cur = stateRef.current;
      if (!cur.natural || cur.stage.width <= 0 || cur.stage.height <= 0) return;
      e.preventDefault();
      const nextScale = wheelZoom(cur.effectiveScale, e.deltaY, cur.fitScale);
      if (nextScale === cur.effectiveScale) return;

      const rect = stageEl.getBoundingClientRect();
      const pointerFromCenter = {
        x: e.clientX - (rect.left + rect.width / 2),
        y: e.clientY - (rect.top + rect.height / 2),
      };
      const nextOffset = zoomAroundPoint(
        cur.offset,
        cur.effectiveScale,
        nextScale,
        pointerFromCenter,
        cur.stage,
        cur.natural,
      );
      setMode("manual");
      setScale(nextScale);
      setOffset(nextOffset);
      if (dragStartRef.current) {
        dragStartRef.current = {
          ...dragStartRef.current,
          clientX: e.clientX,
          clientY: e.clientY,
          offset: nextOffset,
        };
      }
    };

    stageEl.addEventListener("wheel", onWheel, { passive: false });
    return () => stageEl.removeEventListener("wheel", onWheel);
  }, [isOpen]);

  const resetToFit = useCallback(() => {
    setMode("fit");
    setScale(1);
    setOffset({ x: 0, y: 0 });
  }, []);

  const zoomBy = useCallback((direction: 1 | -1) => {
    const next = stepZoom(effectiveScale, direction, fitScale);
    setMode("manual");
    setScale(next);
    if (natural) {
      setOffset((prev) => zoomAroundPoint(prev, effectiveScale, next, { x: 0, y: 0 }, stage, natural));
    } else {
      setOffset({ x: 0, y: 0 });
    }
  }, [effectiveScale, fitScale, natural, stage]);

  const setOneToOne = useCallback(() => {
    setMode("manual");
    setScale(1);
    setOffset({ x: 0, y: 0 });
  }, []);

  const toggleFitOrOneToOne = useCallback(() => {
    if (mode === "fit") setOneToOne();
    else resetToFit();
  }, [mode, resetToFit, setOneToOne]);

  const goPrev = useCallback(() => {
    if (safeIndex > 0) onIndexChange(stepImageIndex(safeIndex, -1, images.length));
  }, [images.length, onIndexChange, safeIndex]);

  const goNext = useCallback(() => {
    if (safeIndex < images.length - 1) onIndexChange(stepImageIndex(safeIndex, 1, images.length));
  }, [images.length, onIndexChange, safeIndex]);

  const keyHandlersRef = useRef({
    count: images.length,
    goPrev,
    goNext,
    zoomBy,
    resetToFit,
    setOneToOne,
  });
  keyHandlersRef.current = {
    count: images.length,
    goPrev,
    goNext,
    zoomBy,
    resetToFit,
    setOneToOne,
  };

  // Window-level shortcuts while open so hitting a disabled nav/zoom button does not drop keyboard navigation.
  useEffect(() => {
    if (!isOpen) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.isComposing || e.keyCode === 229 || e.metaKey || e.ctrlKey || e.altKey) return;
      if (e.target instanceof HTMLElement && e.target.closest("input, textarea, select, [contenteditable]")) return;
      const h = keyHandlersRef.current;
      if (e.key === "ArrowLeft" && h.count > 1) {
        e.preventDefault();
        h.goPrev();
      } else if (e.key === "ArrowRight" && h.count > 1) {
        e.preventDefault();
        h.goNext();
      } else if (e.key === "+" || e.key === "=") {
        e.preventDefault();
        h.zoomBy(1);
      } else if (e.key === "-") {
        e.preventDefault();
        h.zoomBy(-1);
      } else if (e.key === "0") {
        e.preventDefault();
        h.resetToFit();
      } else if (e.key === "1") {
        e.preventDefault();
        h.setOneToOne();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [isOpen]);

  const handleStagePointerDown = (e: React.PointerEvent<HTMLDivElement>) => {
    if (e.button !== 0 || !panEnabled) return;
    dragStartRef.current = {
      pointerId: e.pointerId,
      clientX: e.clientX,
      clientY: e.clientY,
      offset,
    };
    setDragging(true);
    e.currentTarget.setPointerCapture(e.pointerId);
  };

  const handleStagePointerMove = (e: React.PointerEvent<HTMLDivElement>) => {
    const start = dragStartRef.current;
    if (!start || start.pointerId !== e.pointerId || !natural) return;
    const dx = e.clientX - start.clientX;
    const dy = e.clientY - start.clientY;
    if (Math.hypot(dx, dy) > 3) didDragRef.current = true;
    setOffset(clampPanOffset({ x: start.offset.x + dx, y: start.offset.y + dy }, stage, natural, effectiveScale));
  };

  const endDrag = (e: React.PointerEvent<HTMLDivElement>) => {
    const start = dragStartRef.current;
    if (!start || start.pointerId !== e.pointerId) return;
    dragStartRef.current = null;
    setDragging(false);
    if (e.currentTarget.hasPointerCapture(e.pointerId)) {
      e.currentTarget.releasePointerCapture(e.pointerId);
    }
  };

  const handleImageDoubleClick = (e: React.MouseEvent<HTMLImageElement>) => {
    e.stopPropagation();
    if (panDisabled) return;
    if (!natural || stage.width <= 0 || stage.height <= 0) return;
    if (mode !== "fit") {
      resetToFit();
      return;
    }
    const nextScale = clampScale(fitScale < 0.99 ? 1 : 2, fitScale);
    const rect = stageRef.current?.getBoundingClientRect();
    const pointerFromCenter = rect
      ? { x: e.clientX - (rect.left + rect.width / 2), y: e.clientY - (rect.top + rect.height / 2) }
      : { x: 0, y: 0 };
    const nextOffset = zoomAroundPoint(offset, effectiveScale, nextScale, pointerFromCenter, stage, natural);
    setMode("manual");
    setScale(nextScale);
    setOffset(nextOffset);
  };

  const getImageElement = useCallback(() => imgRef.current, []);

  const stageCtx: ImageViewerStageContext | null = current
    ? {
        image: current,
        index: safeIndex,
        scale: effectiveScale,
        fitScale,
        mode,
        offset,
        natural,
        stage,
        getImageElement,
      }
    : null;

  const extraToolbar = stageCtx ? renderSlot(toolbarSlot, stageCtx) : null;
  const overlay = stageCtx ? renderSlot(stageOverlay, stageCtx) : null;
  const footer = stageCtx ? renderSlot(footerSlot, stageCtx) : null;

  return (
    <dialog
      ref={dialogRef}
      aria-label={current ? `${current.name} 이미지 보기` : "이미지 보기"}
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
        downOnBackdrop.current = e.target === dialogRef.current || e.target === stageRef.current;
        downPointRef.current = { x: e.clientX, y: e.clientY };
        didDragRef.current = false;
      }}
      onClick={(e) => {
        const down = downPointRef.current;
        const moved = down ? Math.hypot(e.clientX - down.x, e.clientY - down.y) > 3 : false;
        if (downOnBackdrop.current && !didDragRef.current && !moved && (e.target === dialogRef.current || e.target === stageRef.current)) {
          onClose();
        }
      }}
      className="m-auto h-[calc(100dvh-2rem)] w-[calc(100vw-2rem)] max-h-none max-w-none overflow-hidden rounded-xl border border-border bg-surface p-0 text-text-main shadow-xl backdrop:bg-grey-900 backdrop:opacity-60"
    >
      {current && (
        <div className="flex h-full w-full flex-col">
          {/* Toolbar kept structurally separate from the stage so annotation/attach tools can mount cleanly. */}
          <header
            data-viewer-toolbar
            className="flex shrink-0 flex-wrap items-center justify-between gap-2 border-b border-border bg-surface px-3 py-2"
          >
            <div className="flex min-w-0 flex-1 items-center gap-2">
              <span className="min-w-0 truncate text-sm font-medium text-text-main" title={current.name}>
                {current.name}
              </span>
              {images.length > 1 && (
                <Badge status="draft" className="shrink-0 tabular-nums">
                  {safeIndex + 1} / {images.length}
                </Badge>
              )}
            </div>

            <div className="flex flex-wrap items-center gap-1.5">
              {extraToolbar && <div className="flex items-center gap-1.5">{extraToolbar}</div>}

              <div className="flex items-center gap-1" role="group" aria-label="확대 및 축소">
                <Button
                  size="sm"
                  variant="secondary"
                  aria-label="축소"
                  title="축소 (-)"
                  disabled={effectiveScale <= minScaleFor(fitScale) + 0.001}
                  onClick={() => zoomBy(-1)}
                >
                  <ZoomOut className="h-4 w-4" />
                </Button>
                <span className="w-12 text-center text-xs tabular-nums text-text-muted" aria-live="polite">
                  {Math.round(effectiveScale * 100)}%
                </span>
                <Button
                  size="sm"
                  variant="secondary"
                  aria-label="확대"
                  title="확대 (+)"
                  disabled={effectiveScale >= VIEWER_MAX_SCALE - 0.001}
                  onClick={() => zoomBy(1)}
                >
                  <ZoomIn className="h-4 w-4" />
                </Button>
                <Button
                  size="sm"
                  variant="secondary"
                  aria-label={mode === "fit" ? "1:1 실제 크기" : "화면 맞춤"}
                  title={mode === "fit" ? "1:1 실제 크기 (1)" : "화면 맞춤 (0)"}
                  onClick={toggleFitOrOneToOne}
                >
                  {mode === "fit" ? "1:1" : "화면 맞춤"}
                </Button>
              </div>

              <div className="flex items-center gap-1">
                <a
                  href={resolvedSrc || current.url}
                  target="_blank"
                  rel="noreferrer"
                  aria-label="원본 새 탭에서 열기"
                  title={isRemote && !supportsFileToken ? "원본 새 탭에서 열기 (임시 Blob URL 대체 · file_token 미지원)" : "원본 새 탭에서 열기"}
                  onClick={isRemote ? (e) => { e.preventDefault(); void openRemoteFile(current.url, supportsFileToken).catch((err) => alert((err as Error).message)); } : undefined}
                  className="ui-button ui-button-sm ui-button-secondary"
                >
                  <ExternalLink className="h-4 w-4" />
                  <span className="hidden sm:inline">원본</span>
                </a>
                <a
                  href={resolvedSrc || current.url}
                  download={current.name}
                  aria-label="다운로드"
                  title="다운로드"
                  onClick={isRemote ? (e) => { e.preventDefault(); void downloadRemoteFile(current.url, current.name).catch((err) => alert((err as Error).message)); } : undefined}
                  className="ui-button ui-button-sm ui-button-secondary"
                >
                  <Download className="h-4 w-4" />
                  <span className="hidden sm:inline">다운로드</span>
                </a>
                <Button
                  size="sm"
                  variant="secondary"
                  aria-label="닫기"
                  title="닫기 (Esc)"
                  onClick={onClose}
                >
                  <X className="h-4 w-4" />
                </Button>
              </div>
            </div>
          </header>

          {/* Image display stage */}
          <div
            ref={stageRef}
            data-viewer-stage
            onPointerDown={handleStagePointerDown}
            onPointerMove={handleStagePointerMove}
            onPointerUp={endDrag}
            onPointerCancel={endDrag}
            className={cn(
              "relative flex min-h-0 flex-1 select-none touch-none items-center justify-center overflow-hidden bg-grey-100",
              dragging ? "cursor-grabbing" : panEnabled ? "cursor-grab" : "cursor-default",
            )}
          >
            {loadError || resolvedError ? (
              <p role="alert" className="rounded-lg border border-border bg-surface px-4 py-3 text-sm text-danger-700">
                이미지를 불러오지 못했어요.
              </p>
            ) : imageLoading || !resolvedSrc ? (
              <p role="status" className="rounded-lg border border-border bg-surface px-4 py-3 text-sm text-text-muted">
                이미지를 불러오는 중…
              </p>
            ) : (
              <div
                className="relative flex shrink-0 items-center justify-center"
                style={
                  ready && natural
                    ? {
                        width: natural.width,
                        height: natural.height,
                        transform: `translate3d(${offset.x}px, ${offset.y}px, 0) scale(${effectiveScale})`,
                        transformOrigin: "center center",
                      }
                    : undefined
                }
              >
                <img
                  key={activeKey}
                  ref={imgRef}
                  src={resolvedSrc}
                  alt={current.name}
                  draggable={false}
                  onDoubleClick={handleImageDoubleClick}
                  onLoad={(e) => {
                    const el = e.currentTarget;
                    if (el.naturalWidth > 0 && el.naturalHeight > 0) {
                      setNatural({ width: el.naturalWidth, height: el.naturalHeight });
                    }
                  }}
                  onError={() => setLoadError(true)}
                  className={cn(
                    "block select-none rounded border border-border bg-surface shadow-sm",
                    ready ? "h-full w-full" : "max-h-full max-w-full object-contain",
                  )}
                />
                {overlay && <div className="absolute inset-0">{overlay}</div>}
              </div>
            )}

            {images.length > 1 && (
              <>
                <Button
                  size="sm"
                  variant="secondary"
                  aria-label="이전 이미지"
                  title="이전 이미지 (←)"
                  disabled={safeIndex === 0}
                  onPointerDown={(e) => e.stopPropagation()}
                  onClick={(e) => { e.stopPropagation(); goPrev(); }}
                  className="absolute left-3 top-1/2 -translate-y-1/2 shadow-md"
                >
                  <ChevronLeft className="h-4 w-4" />
                </Button>
                <Button
                  size="sm"
                  variant="secondary"
                  aria-label="다음 이미지"
                  title="다음 이미지 (→)"
                  disabled={safeIndex >= images.length - 1}
                  onPointerDown={(e) => e.stopPropagation()}
                  onClick={(e) => { e.stopPropagation(); goNext(); }}
                  className="absolute right-3 top-1/2 -translate-y-1/2 shadow-md"
                >
                  <ChevronRight className="h-4 w-4" />
                </Button>
              </>
            )}
          </div>

          {footer && (
            <div data-viewer-footer className="shrink-0 border-t border-border bg-surface px-3 py-2">
              {footer}
            </div>
          )}
        </div>
      )}
    </dialog>
  );
}
