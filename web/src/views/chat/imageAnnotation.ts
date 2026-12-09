import type { ViewerPoint, ViewerSize } from "./imageViewerHelpers";

export type AnnotationTool = "none" | "pen" | "arrow" | "text";
export type AnnotationColorId = "red" | "blue" | "yellow" | "green" | "black" | "white";
export type AnnotationSize = "thin" | "medium" | "thick";

export type ComposerAttachResult = { ok: true } | { ok: false; error: string };

export interface PenAnnotation {
  kind: "pen";
  colorId: AnnotationColorId;
  size: AnnotationSize;
  points: ViewerPoint[];
}

export interface ArrowAnnotation {
  kind: "arrow";
  colorId: AnnotationColorId;
  size: AnnotationSize;
  from: ViewerPoint;
  to: ViewerPoint;
}

interface TextAnnotation {
  kind: "text";
  colorId: AnnotationColorId;
  size: AnnotationSize;
  x: number;
  y: number;
  text: string;
}

export type Annotation = PenAnnotation | ArrowAnnotation | TextAnnotation;

export interface AnnotationColorSpec {
  id: AnnotationColorId;
  label: string;
  lightToken: string;
  darkToken: string;
  lightSwatchClass: string;
  darkSwatchClass: string;
}

export const ANNOTATION_PALETTE: readonly AnnotationColorSpec[] = [
  {
    id: "red",
    label: "빨강",
    lightToken: "danger-500",
    darkToken: "danger-500",
    lightSwatchClass: "bg-danger-500",
    darkSwatchClass: "bg-danger-500",
  },
  {
    id: "blue",
    label: "파랑",
    lightToken: "info-500",
    darkToken: "info-500",
    lightSwatchClass: "bg-info-500",
    darkSwatchClass: "bg-info-500",
  },
  {
    id: "yellow",
    label: "노랑",
    lightToken: "warning-400",
    darkToken: "warning-500",
    lightSwatchClass: "bg-warning-400",
    darkSwatchClass: "bg-warning-500",
  },
  {
    id: "green",
    label: "초록",
    lightToken: "success-500",
    darkToken: "success-500",
    lightSwatchClass: "bg-success-500",
    darkSwatchClass: "bg-success-500",
  },
  {
    id: "black",
    label: "검정",
    lightToken: "grey-900",
    darkToken: "background",
    lightSwatchClass: "bg-grey-900",
    darkSwatchClass: "bg-background",
  },
  {
    id: "white",
    label: "흰색",
    lightToken: "surface",
    darkToken: "grey-900",
    lightSwatchClass: "bg-surface",
    darkSwatchClass: "bg-grey-900",
  },
];

export const ANNOTATION_SIZES: readonly { id: AnnotationSize; label: string }[] = [
  { id: "thin", label: "얇게" },
  { id: "medium", label: "보통" },
  { id: "thick", label: "굵게" },
];

/** Same limits as chat.py: per file, per message count, and per message total size. */
export const COMPOSER_MAX_FILE = 20 * 1024 * 1024;
export const COMPOSER_MAX_FILES = 10;
export const COMPOSER_MAX_TOTAL = 45 * 1024 * 1024;

export interface ResolvedAnnotationPalette {
  darkMode: boolean;
  colors: Record<AnnotationColorId, string>;
  fontFamily: string;
}

export interface AnnotationMetrics {
  strokeWidth: number;
  fontSize: number;
  lineHeight: number;
  arrowHeadLength: number;
  minArrowLength: number;
}

export interface ArrowGeometry {
  length: number;
  shaftEnd: ViewerPoint;
  leftWing: ViewerPoint;
  rightWing: ViewerPoint;
}

function isDarkColorScheme(root?: HTMLElement | null): boolean {
  return root?.style.colorScheme === "dark";
}

function emptyColorMap(): Record<AnnotationColorId, string> {
  return {
    red: "",
    blue: "",
    yellow: "",
    green: "",
    black: "",
    white: "",
  };
}

/** Read theme CSS tokens from documentElement at runtime (same pattern as views/factory/pixel.ts). */
export function resolveAnnotationPalette(root?: HTMLElement | null): ResolvedAnnotationPalette {
  const darkMode = isDarkColorScheme(root);
  const colors = emptyColorMap();
  if (!root || typeof getComputedStyle !== "function") {
    return { darkMode, colors, fontFamily: "" };
  }
  const styles = getComputedStyle(root);
  for (const item of ANNOTATION_PALETTE) {
    const token = darkMode ? item.darkToken : item.lightToken;
    colors[item.id] = styles.getPropertyValue(`--color-${token}`).trim();
  }
  const fontFamily = styles.getPropertyValue("--font-sans").trim();
  return { darkMode, colors, fontFamily };
}

/** Convert client pointer coordinates inside a rendered box into clamped natural image coordinates. */
export function clientToNaturalPoint(
  clientX: number,
  clientY: number,
  rect: { left: number; top: number; width: number; height: number },
  natural: ViewerSize,
): ViewerPoint {
  if (rect.width <= 0 || rect.height <= 0 || natural.width <= 0 || natural.height <= 0) {
    return { x: 0, y: 0 };
  }
  const rawX = ((clientX - rect.left) / rect.width) * natural.width;
  const rawY = ((clientY - rect.top) / rect.height) * natural.height;
  return {
    x: Math.min(natural.width, Math.max(0, rawX)),
    y: Math.min(natural.height, Math.max(0, rawY)),
  };
}

export function computeAnnotationMetrics(size: AnnotationSize, natural: ViewerSize): AnnotationMetrics {
  const maxDim = Math.max(natural.width, natural.height, 1);
  const unit = Math.max(0.75, Math.min(4, maxDim / 1000));
  const preset = size === "thin"
    ? { stroke: 3, font: 18, head: 14 }
    : size === "thick"
      ? { stroke: 10, font: 40, head: 32 }
      : { stroke: 6, font: 28, head: 22 };
  const strokeWidth = preset.stroke * unit;
  const fontSize = Math.round(preset.font * unit);
  const lineHeight = Math.round(fontSize * 1.25);
  const arrowHeadLength = preset.head * unit;
  return {
    strokeWidth,
    fontSize,
    lineHeight,
    arrowHeadLength,
    minArrowLength: Math.max(4, strokeWidth),
  };
}

export function computeArrowGeometry(from: ViewerPoint, to: ViewerPoint, headLength: number): ArrowGeometry {
  const dx = to.x - from.x;
  const dy = to.y - from.y;
  const length = Math.hypot(dx, dy);
  if (length === 0) {
    return {
      length: 0,
      shaftEnd: { ...to },
      leftWing: { ...to },
      rightWing: { ...to },
    };
  }
  const angle = Math.atan2(dy, dx);
  const effectiveHead = Math.min(headLength, length * 0.45);
  const headAngle = Math.PI / 6;
  return {
    length,
    shaftEnd: {
      x: to.x - Math.cos(angle) * effectiveHead * 0.75,
      y: to.y - Math.sin(angle) * effectiveHead * 0.75,
    },
    leftWing: {
      x: to.x - Math.cos(angle - headAngle) * effectiveHead,
      y: to.y - Math.sin(angle - headAngle) * effectiveHead,
    },
    rightWing: {
      x: to.x - Math.cos(angle + headAngle) * effectiveHead,
      y: to.y - Math.sin(angle + headAngle) * effectiveHead,
    },
  };
}

export function shouldIgnoreImeEnter(isComposing: boolean, keyCode: number, composingFlag: boolean): boolean {
  return Boolean(isComposing || composingFlag || keyCode === 229);
}

export function annotatedFileName(originalName: string): string {
  const leaf = originalName.split(/[\\/]/).pop()?.trim() ?? "";
  const dot = leaf.lastIndexOf(".");
  let stem = dot > 0 ? leaf.slice(0, dot) : dot === 0 ? "" : leaf;
  if (stem.endsWith("-annotated")) {
    stem = stem.slice(0, -"-annotated".length);
  }
  return `${stem || "image"}-annotated.png`;
}

function drawPen(ctx: CanvasRenderingContext2D, item: PenAnnotation, metrics: AnnotationMetrics, color: string) {
  const pts = item.points;
  const first = pts[0];
  if (!first) return;
  ctx.fillStyle = color;
  ctx.strokeStyle = color;
  ctx.lineWidth = metrics.strokeWidth;
  ctx.lineCap = "round";
  ctx.lineJoin = "round";
  if (pts.length === 1) {
    ctx.beginPath();
    ctx.arc(first.x, first.y, metrics.strokeWidth / 2, 0, Math.PI * 2);
    ctx.fill();
    return;
  }
  ctx.beginPath();
  ctx.moveTo(first.x, first.y);
  if (pts.length === 2) {
    const second = pts[1];
    if (second) ctx.lineTo(second.x, second.y);
    ctx.stroke();
    return;
  }
  for (let i = 1; i < pts.length - 1; i++) {
    const curr = pts[i];
    const next = pts[i + 1];
    if (!curr || !next) continue;
    const midX = (curr.x + next.x) / 2;
    const midY = (curr.y + next.y) / 2;
    ctx.quadraticCurveTo(curr.x, curr.y, midX, midY);
  }
  const last = pts[pts.length - 1];
  if (last) ctx.lineTo(last.x, last.y);
  ctx.stroke();
}

function drawArrow(ctx: CanvasRenderingContext2D, item: ArrowAnnotation, metrics: AnnotationMetrics, color: string) {
  const geom = computeArrowGeometry(item.from, item.to, metrics.arrowHeadLength);
  if (geom.length < metrics.minArrowLength) return;
  ctx.strokeStyle = color;
  ctx.fillStyle = color;
  ctx.lineWidth = metrics.strokeWidth;
  ctx.lineCap = "round";
  ctx.lineJoin = "round";
  ctx.beginPath();
  ctx.moveTo(item.from.x, item.from.y);
  ctx.lineTo(geom.shaftEnd.x, geom.shaftEnd.y);
  ctx.stroke();

  ctx.beginPath();
  ctx.moveTo(item.to.x, item.to.y);
  ctx.lineTo(geom.leftWing.x, geom.leftWing.y);
  ctx.lineTo(geom.rightWing.x, geom.rightWing.y);
  ctx.closePath();
  ctx.fill();
}

function drawText(
  ctx: CanvasRenderingContext2D,
  item: TextAnnotation,
  metrics: AnnotationMetrics,
  color: string,
  haloColor: string,
  fontFamily: string,
) {
  if (!item.text.trim()) return;
  const lines = item.text.split("\n");
  ctx.font = `600 ${metrics.fontSize}px ${fontFamily || "sans-serif"}`;
  ctx.textBaseline = "top";
  ctx.textAlign = "left";
  ctx.lineJoin = "round";
  ctx.lineWidth = Math.max(2, Math.round(metrics.fontSize * 0.14));
  ctx.strokeStyle = haloColor;
  ctx.fillStyle = color;
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i];
    if (!line) continue;
    const y = item.y + i * metrics.lineHeight;
    if (haloColor) ctx.strokeText(line, item.x, y);
    ctx.fillText(line, item.x, y);
  }
}

/** Render all annotations onto a canvas context whose coordinate space equals natural image pixels. */
export function renderAnnotations(
  ctx: CanvasRenderingContext2D,
  annotations: readonly Annotation[],
  natural: ViewerSize,
  palette: ResolvedAnnotationPalette,
): void {
  ctx.save();
  try {
    for (const item of annotations) {
      const metrics = computeAnnotationMetrics(item.size, natural);
      const color = palette.colors[item.colorId];
      if (!color) continue;
      if (item.kind === "pen") {
        drawPen(ctx, item, metrics, color);
      } else if (item.kind === "arrow") {
        drawArrow(ctx, item, metrics, color);
      } else {
        const halo = item.colorId === "white" || item.colorId === "yellow"
          ? palette.colors.black
          : palette.colors.white;
        drawText(ctx, item, metrics, color, halo, palette.fontFamily);
      }
    }
  } finally {
    ctx.restore();
  }
}

export async function exportAnnotatedPng(
  img: HTMLImageElement,
  annotations: readonly Annotation[],
  fileName: string,
  palette: ResolvedAnnotationPalette,
): Promise<File> {
  if (!img.complete || img.naturalWidth <= 0 || img.naturalHeight <= 0) {
    throw new Error("이미지가 아직 로드되지 않았어요.");
  }
  const width = img.naturalWidth;
  const height = img.naturalHeight;
  const canvas = document.createElement("canvas");
  canvas.width = width;
  canvas.height = height;
  const ctx = canvas.getContext("2d");
  if (!ctx) {
    throw new Error("캔버스 컨텍스트를 만들지 못했어요.");
  }
  ctx.drawImage(img, 0, 0, width, height);
  renderAnnotations(ctx, annotations, { width, height }, palette);

  const blob = await new Promise<Blob>((resolve, reject) => {
    try {
      canvas.toBlob((out) => {
        if (out) resolve(out);
        else reject(new Error("이미지를 PNG로 저장하지 못했어요."));
      }, "image/png");
    } catch {
      reject(new Error("이미지를 PNG로 저장하지 못했어요."));
    }
  });
  return new File([blob], annotatedFileName(fileName), { type: "image/png" });
}

export function validateAddAttachments(
  currentSizes: readonly number[],
  added: readonly { name: string; size: number }[],
): string | null {
  const big = added.find((f) => f.size > COMPOSER_MAX_FILE);
  if (big) return `${big.name}: 파일이 너무 커요 (파일당 20MB까지)`;
  if (currentSizes.length + added.length > COMPOSER_MAX_FILES) {
    return `첨부는 한 번에 ${COMPOSER_MAX_FILES}개까지예요`;
  }
  const currentTotal = currentSizes.reduce((sum, n) => sum + n, 0);
  const addedTotal = added.reduce((sum, f) => sum + f.size, 0);
  if (currentTotal + addedTotal > COMPOSER_MAX_TOTAL) {
    return "첨부가 너무 커요 (한 메시지에 45MB까지)";
  }
  return null;
}

export function validateReplaceAttachment(
  currentSizes: readonly number[],
  index: number,
  replacement: { name: string; size: number },
): string | null {
  if (index < 0 || index >= currentSizes.length) {
    return "대상 첨부를 찾을 수 없어요";
  }
  if (replacement.size > COMPOSER_MAX_FILE) {
    return `${replacement.name}: 파일이 너무 커요 (파일당 20MB까지)`;
  }
  const totalWithoutIndex = currentSizes.reduce((sum, n, i) => (i === index ? sum : sum + n), 0);
  if (totalWithoutIndex + replacement.size > COMPOSER_MAX_TOTAL) {
    return "첨부가 너무 커요 (한 메시지에 45MB까지)";
  }
  return null;
}
