export interface ViewerImage {
  url: string;
  name: string;
  size?: number;
}

export interface ViewerSize {
  width: number;
  height: number;
}

export interface ViewerPoint {
  x: number;
  y: number;
}

export type ViewerZoomMode = "fit" | "manual";

export const VIEWER_MIN_SCALE = 0.1;
export const VIEWER_MAX_SCALE = 8;
export const VIEWER_ZOOM_STEP = 1.25;

/** Compute initial fit scale inside the stage without upscaling small images past 1:1. */
export function computeFitScale(stage: ViewerSize, natural: ViewerSize, padding = 24): number {
  if (stage.width <= 0 || stage.height <= 0 || natural.width <= 0 || natural.height <= 0) return 1;
  const availW = stage.width > padding * 2 ? stage.width - padding * 2 : stage.width;
  const availH = stage.height > padding * 2 ? stage.height - padding * 2 : stage.height;
  return Math.max(0.05, Math.min(1, availW / natural.width, availH / natural.height));
}

export function minScaleFor(fitScale: number): number {
  return Math.min(VIEWER_MIN_SCALE, fitScale);
}

export function clampScale(scale: number, fitScale: number): number {
  const min = minScaleFor(fitScale);
  return Math.min(VIEWER_MAX_SCALE, Math.max(min, scale));
}

export function stepZoom(currentScale: number, direction: 1 | -1, fitScale: number): number {
  const next = direction > 0 ? currentScale * VIEWER_ZOOM_STEP : currentScale / VIEWER_ZOOM_STEP;
  return clampScale(next, fitScale);
}

export function wheelZoom(currentScale: number, deltaY: number, fitScale: number): number {
  if (deltaY === 0) return currentScale;
  const clamped = Math.max(-120, Math.min(120, deltaY));
  return clampScale(currentScale * Math.exp(-clamped * 0.0025), fitScale);
}

export function clampPanOffset(
  offset: ViewerPoint,
  stage: ViewerSize,
  natural: ViewerSize,
  scale: number,
): ViewerPoint {
  const maxX = Math.max(0, (natural.width * scale - stage.width) / 2);
  const maxY = Math.max(0, (natural.height * scale - stage.height) / 2);
  return {
    x: Math.min(maxX, Math.max(-maxX, offset.x)) || 0,
    y: Math.min(maxY, Math.max(-maxY, offset.y)) || 0,
  };
}

export function canPanImage(stage: ViewerSize, natural: ViewerSize | null, scale: number): boolean {
  if (!natural || stage.width <= 0 || stage.height <= 0) return false;
  return natural.width * scale > stage.width + 1 || natural.height * scale > stage.height + 1;
}

export function zoomAroundPoint(
  offset: ViewerPoint,
  fromScale: number,
  toScale: number,
  pointerFromCenter: ViewerPoint,
  stage: ViewerSize,
  natural: ViewerSize,
): ViewerPoint {
  if (fromScale <= 0) return { x: 0, y: 0 };
  const ratio = toScale / fromScale;
  const next = {
    x: pointerFromCenter.x - (pointerFromCenter.x - offset.x) * ratio,
    y: pointerFromCenter.y - (pointerFromCenter.y - offset.y) * ratio,
  };
  return clampPanOffset(next, stage, natural, toScale);
}

export function clampImageIndex(index: number, count: number): number {
  if (count <= 0) return 0;
  return Math.min(count - 1, Math.max(0, index));
}

export function stepImageIndex(index: number, delta: -1 | 1, count: number): number {
  return clampImageIndex(index + delta, count);
}

export function viewerImagesFromAttachments(
  attachments: readonly { image: boolean; url: string; name: string; size?: number }[],
): { images: ViewerImage[]; indexByAttachment: Map<number, number> } {
  const images: ViewerImage[] = [];
  const indexByAttachment = new Map<number, number>();
  for (let i = 0; i < attachments.length; i++) {
    const item = attachments[i];
    if (!item.image) continue;
    indexByAttachment.set(i, images.length);
    images.push({ url: item.url, name: item.name, size: item.size });
  }
  return { images, indexByAttachment };
}

export function viewerImagesFromDrafts(
  drafts: readonly { url: string | null; file: { name: string; size: number } }[],
): { images: ViewerImage[]; indexByDraft: Map<number, number>; draftIndices: number[] } {
  const images: ViewerImage[] = [];
  const indexByDraft = new Map<number, number>();
  const draftIndices: number[] = [];
  for (let i = 0; i < drafts.length; i++) {
    const draft = drafts[i];
    if (!draft.url) continue;
    indexByDraft.set(i, images.length);
    draftIndices.push(i);
    images.push({ url: draft.url, name: draft.file.name, size: draft.file.size });
  }
  return { images, indexByDraft, draftIndices };
}
