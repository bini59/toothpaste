import { useEffect, useRef, useState, type MouseEvent as ReactMouseEvent, type PointerEvent as ReactPointerEvent } from "react";
import { ChevronDown, ChevronUp, Download, FileCode2, Loader2, Maximize2, RefreshCw } from "lucide-react";
import { useActiveProfile } from "../../app/profiles";
import { downloadRemoteFile } from "../../app/remoteFiles";
import { Badge, Button, cn, SegmentedControl } from "../../ui";
import {
  ArtifactTooLargeError,
  buildArtifactSrcDoc,
  clampArtifactHeight,
  fetchArtifactSource,
  formatArtifactSize,
  getHtmlArtifactKind,
  HTML_ARTIFACT_DEFAULT_HEIGHT,
  HTML_ARTIFACT_SANDBOX,
  isArtifactTooLarge,
  type HtmlArtifactViewMode,
} from "./htmlArtifact";
import type { ChatAttachment } from "./types";

export interface HtmlArtifactCardProps {
  attachment: ChatAttachment;
  onExpand?: (attachment: ChatAttachment, state: { source: string | null; mode: HtmlArtifactViewMode }) => void;
}

type LoadStatus = "idle" | "loading" | "ready" | "error" | "oversized";

export function HtmlArtifactCard({ attachment, onExpand }: HtmlArtifactCardProps) {
  const profile = useActiveProfile();
  const isRemote = Boolean(profile.url);
  const handleDownloadClick = (e: ReactMouseEvent<HTMLAnchorElement>) => {
    if (!isRemote) return;
    e.preventDefault();
    void downloadRemoteFile(attachment.url, attachment.name).catch((err) => alert((err as Error).message));
  };
  const kind = getHtmlArtifactKind(attachment) ?? "html";
  const oversized = isArtifactTooLarge(attachment.size);

  const rootRef = useRef<HTMLDivElement>(null);
  const resizeDragRef = useRef<{ pointerId: number; startY: number; startHeight: number } | null>(null);

  const [mode, setMode] = useState<HtmlArtifactViewMode>("preview");
  const [collapsed, setCollapsed] = useState(false);
  const [height, setHeight] = useState(HTML_ARTIFACT_DEFAULT_HEIGHT);
  const [resizing, setResizing] = useState(false);
  const [inView, setInView] = useState(() => typeof IntersectionObserver === "undefined");
  const [reloadKey, setReloadKey] = useState(0);
  const [status, setStatus] = useState<LoadStatus>(() => (oversized ? "oversized" : "idle"));
  const [source, setSource] = useState<string | null>(null);
  const [error, setError] = useState("");

  useEffect(() => {
    void attachment.url;
    setStatus(oversized ? "oversized" : "idle");
    setSource(null);
    setError("");
  }, [attachment.url, oversized]);

  useEffect(() => {
    if (oversized || inView) return;
    const el = rootRef.current;
    if (!el || typeof IntersectionObserver === "undefined") {
      setInView(true);
      return;
    }
    const observer = new IntersectionObserver(
      (entries) => {
        if (entries.some((entry) => entry.isIntersecting)) {
          setInView(true);
          observer.disconnect();
        }
      },
      { rootMargin: "200px 0px" },
    );
    observer.observe(el);
    return () => observer.disconnect();
  }, [inView, oversized]);

  useEffect(() => {
    void reloadKey;
    if (!inView || oversized) return;
    const controller = new AbortController();
    setStatus("loading");
    setError("");
    fetchArtifactSource(attachment.url, {
      signal: controller.signal,
      client: { baseUrl: profile.url, token: profile.token },
    })
      .then((text) => {
        if (controller.signal.aborted) return;
        setSource(text);
        setStatus("ready");
      })
      .catch((err: unknown) => {
        if (controller.signal.aborted) return;
        if (err instanceof ArtifactTooLargeError) {
          setStatus("oversized");
          return;
        }
        setError(err instanceof Error ? err.message : "아티팩트를 불러오지 못했어요.");
        setStatus("error");
      });
    return () => controller.abort();
  }, [attachment.url, inView, oversized, profile.token, profile.url, reloadKey]);

  const handleRefresh = () => {
    if (oversized) return;
    setInView(true);
    setReloadKey((k) => k + 1);
  };

  const handleResizePointerDown = (e: ReactPointerEvent<HTMLDivElement>) => {
    if (e.button !== 0) return;
    e.preventDefault();
    resizeDragRef.current = { pointerId: e.pointerId, startY: e.clientY, startHeight: height };
    setResizing(true);
    e.currentTarget.setPointerCapture(e.pointerId);
  };

  const handleResizePointerMove = (e: ReactPointerEvent<HTMLDivElement>) => {
    const drag = resizeDragRef.current;
    if (!drag || drag.pointerId !== e.pointerId) return;
    setHeight(clampArtifactHeight(drag.startHeight + (e.clientY - drag.startY)));
  };

  const handleResizePointerEnd = (e: ReactPointerEvent<HTMLDivElement>) => {
    const drag = resizeDragRef.current;
    if (!drag || drag.pointerId !== e.pointerId) return;
    resizeDragRef.current = null;
    setResizing(false);
    if (e.currentTarget.hasPointerCapture(e.pointerId)) {
      e.currentTarget.releasePointerCapture(e.pointerId);
    }
  };

  const isOversized = oversized || status === "oversized";

  return (
    <div
      ref={rootRef}
      data-html-artifact-card
      className="w-full overflow-hidden rounded-lg border border-border bg-surface text-text-main"
    >
      <div
        data-html-artifact-header
        className="flex flex-wrap items-center justify-between gap-2 border-b border-border bg-grey-50 px-2.5 py-1.5"
      >
        <div className="flex min-w-0 flex-1 items-center gap-1.5">
          <FileCode2 className="h-4 w-4 shrink-0 text-primary" />
          <span className="min-w-0 truncate text-xs font-medium text-text-main" title={attachment.name}>
            {attachment.name}
          </span>
          <Badge status="draft" className="shrink-0 px-1.5 py-0 text-[11px]">
            {kind.toUpperCase()}
          </Badge>
          <span className="shrink-0 text-[11px] tabular-nums text-text-muted">
            {formatArtifactSize(attachment.size)}
          </span>
        </div>

        <div className="flex flex-wrap items-center gap-1">
          <SegmentedControl
            size="xs"
            aria-label="아티팩트 보기 방식"
            value={mode}
            onChange={setMode}
            options={[
              { value: "preview", label: "미리보기", disabled: isOversized },
              { value: "code", label: "코드 보기", disabled: isOversized },
            ]}
          />
          <Button
            size="sm"
            variant="secondary"
            aria-label="새로고침"
            title="새로고침"
            disabled={isOversized}
            onClick={handleRefresh}
            className="h-7 px-2"
          >
            <RefreshCw className="h-3.5 w-3.5" />
          </Button>
          <a
            href={attachment.url}
            download={attachment.name}
            aria-label="다운로드"
            title="다운로드"
            onClick={handleDownloadClick}
            className="ui-button ui-button-sm ui-button-secondary h-7 px-2"
          >
            <Download className="h-3.5 w-3.5" />
          </a>
          {onExpand && (
            <Button
              size="sm"
              variant="secondary"
              aria-label="크게 보기"
              title="크게 보기"
              onClick={() => onExpand(attachment, { source, mode })}
              className="h-7 px-2"
            >
              <Maximize2 className="h-3.5 w-3.5" />
            </Button>
          )}
          <Button
            size="sm"
            variant="secondary"
            aria-label={collapsed ? "펼치기" : "접기"}
            aria-expanded={!collapsed}
            title={collapsed ? "펼치기" : "접기"}
            onClick={() => setCollapsed((c) => !c)}
            className="h-7 px-2"
          >
            {collapsed ? <ChevronDown className="h-3.5 w-3.5" /> : <ChevronUp className="h-3.5 w-3.5" />}
          </Button>
        </div>
      </div>

      {!collapsed && (
        <div>
          {isOversized ? (
            <div
              data-artifact-oversized
              className="flex flex-wrap items-center justify-between gap-2 bg-grey-50 px-3 py-4 text-xs text-text-muted"
            >
              <span>파일 크기가 5MB를 초과해 자동 미리보기를 생략했어요. 다운로드해서 확인해 주세요.</span>
              <a
                href={attachment.url}
                download={attachment.name}
                onClick={handleDownloadClick}
                className="ui-button ui-button-sm ui-button-secondary"
              >
                <Download className="h-3.5 w-3.5" />
                <span>다운로드</span>
              </a>
            </div>
          ) : !inView && status === "idle" ? (
            <div
              style={{ height }}
              className="flex flex-col items-center justify-center gap-2 bg-grey-50 px-3 text-xs text-text-muted"
            >
              <span>화면에 보이면 미리보기를 불러와요…</span>
              <Button size="sm" variant="secondary" onClick={() => setInView(true)}>
                지금 불러오기
              </Button>
            </div>
          ) : status === "loading" || status === "idle" ? (
            <div
              role="status"
              style={{ height }}
              className="flex items-center justify-center gap-2 bg-grey-50 px-3 text-xs text-text-muted"
            >
              <Loader2 className="h-4 w-4 animate-spin text-primary" />
              <span>아티팩트를 불러오는 중…</span>
            </div>
          ) : status === "error" ? (
            <div
              role="alert"
              className="flex flex-wrap items-center justify-between gap-2 bg-danger-50 px-3 py-4 text-xs text-danger-700"
            >
              <span>{error || "아티팩트를 불러오지 못했어요."}</span>
              <div className="flex items-center gap-1.5">
                <Button size="sm" variant="secondary" onClick={handleRefresh}>
                  다시 시도
                </Button>
                <a
                  href={attachment.url}
                  download={attachment.name}
                  onClick={handleDownloadClick}
                  className="ui-button ui-button-sm ui-button-secondary"
                >
                  다운로드
                </a>
              </div>
            </div>
          ) : mode === "preview" ? (
            <>
              <div style={{ height }} className="w-full overflow-hidden bg-surface">
                <iframe
                  key={`${attachment.url}:${reloadKey}`}
                  title={attachment.name}
                  sandbox={HTML_ARTIFACT_SANDBOX}
                  referrerPolicy="no-referrer"
                  srcDoc={buildArtifactSrcDoc(source ?? "", kind)}
                  className={cn("block h-full w-full border-0 bg-surface", resizing && "pointer-events-none")}
                />
              </div>
              <div
                role="separator"
                aria-orientation="horizontal"
                aria-label="미리보기 높이 조절"
                title="드래그해 높이 조절 · 더블클릭으로 기본 높이"
                onPointerDown={handleResizePointerDown}
                onPointerMove={handleResizePointerMove}
                onPointerUp={handleResizePointerEnd}
                onPointerCancel={handleResizePointerEnd}
                onDoubleClick={() => setHeight(HTML_ARTIFACT_DEFAULT_HEIGHT)}
                className="flex h-2.5 cursor-ns-resize touch-none select-none items-center justify-center border-t border-border bg-grey-50 hover:bg-grey-100"
              >
                <span aria-hidden="true" className="h-0.5 w-8 rounded-full bg-grey-300" />
              </div>
            </>
          ) : (
            <pre
              style={{ height }}
              className="m-0 overflow-auto bg-grey-50 p-3 font-mono text-xs text-text-main"
            >
              <code>{source ?? ""}</code>
            </pre>
          )}
        </div>
      )}
    </div>
  );
}
