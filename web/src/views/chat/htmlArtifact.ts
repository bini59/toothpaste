import type { ChatAttachment } from "./types";

export const HTML_ARTIFACT_MAX_BYTES = 5 * 1024 * 1024;
export const HTML_ARTIFACT_SANDBOX = "allow-scripts";
export const HTML_ARTIFACT_DEFAULT_HEIGHT = 420;
export const HTML_ARTIFACT_MIN_HEIGHT = 200;
export const HTML_ARTIFACT_MAX_HEIGHT = 900;

export type HtmlArtifactKind = "html" | "svg";
export type HtmlArtifactViewMode = "preview" | "code";

export class ArtifactTooLargeError extends Error {
  constructor(message = "아티팩트 크기가 5MB를 초과했어요.") {
    super(message);
    this.name = "ArtifactTooLargeError";
  }
}

export function getHtmlArtifactKind(
  attachment: Pick<ChatAttachment, "name" | "type" | "image">,
): HtmlArtifactKind | null {
  if (attachment.image) return null;
  const lower = attachment.name.trim().toLowerCase();
  if (lower.endsWith(".html") || lower.endsWith(".htm")) return "html";
  if (lower.endsWith(".svg")) return "svg";
  const mime = ((attachment.type || "").split(";")[0] ?? "").trim().toLowerCase();
  if (mime === "text/html" || mime === "application/xhtml+xml") return "html";
  if (mime === "image/svg+xml") return "svg";
  return null;
}

export function isHtmlArtifactAttachment(
  attachment: Pick<ChatAttachment, "name" | "type" | "image">,
): boolean {
  return getHtmlArtifactKind(attachment) !== null;
}

export function isArtifactTooLarge(size: number, maxBytes = HTML_ARTIFACT_MAX_BYTES): boolean {
  return size > maxBytes;
}

export function formatArtifactSize(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0B";
  if (bytes < 1024) return `${Math.round(bytes)}B`;
  if (bytes < 1024 * 1024) return `${Math.max(1, Math.round(bytes / 1024))}KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)}MB`;
}

export function clampArtifactHeight(height: number): number {
  if (!Number.isFinite(height)) return HTML_ARTIFACT_DEFAULT_HEIGHT;
  return Math.min(HTML_ARTIFACT_MAX_HEIGHT, Math.max(HTML_ARTIFACT_MIN_HEIGHT, Math.round(height)));
}

export function buildArtifactSrcDoc(source: string, kind: HtmlArtifactKind): string {
  if (kind === "html") return source;
  return `<!DOCTYPE html><html><head><meta charset="utf-8"><style>html,body{margin:0;padding:12px;box-sizing:border-box;width:100%;height:100%;display:flex;align-items:center;justify-content:center;background:white;overflow:auto;}svg{max-width:100%;max-height:100%;height:auto;}</style></head><body>${source}</body></html>`;
}

export async function fetchArtifactSource(
  url: string,
  options?: {
    maxBytes?: number;
    signal?: AbortSignal;
    fetchImpl?: typeof fetch;
    client?: { baseUrl: string; token: string };
  },
): Promise<string> {
  const maxBytes = options?.maxBytes ?? HTML_ARTIFACT_MAX_BYTES;
  const fetchImpl = options?.fetchImpl ?? fetch;
  const client = options?.client;
  const targetUrl = client?.baseUrl
    ? (/^https?:\/\//i.test(url)
      ? url
      : `${client.baseUrl.replace(/\/+$/, "")}${url.startsWith("/") ? url : `/${url}`}`)
    : url;
  const init: RequestInit = {
    credentials: client?.baseUrl ? "omit" : "same-origin",
    signal: options?.signal,
  };
  if (client?.token) {
    init.headers = { Authorization: `Bearer ${client.token}` };
  }
  const res = await fetchImpl(targetUrl, init);
  if (!res.ok) {
    throw new Error(`아티팩트를 불러오지 못했어요 (HTTP ${res.status})`);
  }
  const lenHeader = res.headers.get("Content-Length");
  if (lenHeader) {
    const contentLength = Number(lenHeader);
    if (Number.isFinite(contentLength) && contentLength > maxBytes) {
      void res.body?.cancel();
      throw new ArtifactTooLargeError();
    }
  }
  const buf = await res.arrayBuffer();
  if (buf.byteLength > maxBytes) {
    throw new ArtifactTooLargeError();
  }
  return new TextDecoder("utf-8").decode(buf);
}
