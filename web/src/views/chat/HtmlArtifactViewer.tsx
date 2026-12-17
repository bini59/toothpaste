import { useEffect, useLayoutEffect, useRef, useState, type MouseEvent as ReactMouseEvent } from "react";
import { Download, Loader2, RefreshCw, X } from "lucide-react";
import { useActiveProfile } from "../../app/profiles";
import { downloadRemoteFile } from "../../app/remoteFiles";
import { Badge, Button, SegmentedControl } from "../../ui";
import {
  ArtifactTooLargeError,
  buildArtifactSrcDoc,
  fetchArtifactSource,
  formatArtifactSize,
  getHtmlArtifactKind,
  HTML_ARTIFACT_SANDBOX,
  isArtifactTooLarge,
  type HtmlArtifactViewMode,
} from "./htmlArtifact";
import type { ChatAttachment } from "./types";

export interface HtmlArtifactViewerProps {
  open: boolean;
  artifact: ChatAttachment | null;
  initialSource?: string | null;
  initialMode?: HtmlArtifactViewMode;
  onClose: () => void;
}

type ViewerStatus = "idle" | "loading" | "ready" | "error" | "oversized";

export function HtmlArtifactViewer({
  open,
  artifact,
  initialSource = null,
  initialMode = "preview",
  onClose,
}: HtmlArtifactViewerProps) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const downOnBackdrop = useRef(false);
  const downPointRef = useRef<{ x: number; y: number } | null>(null);

  const isOpen = Boolean(open && artifact);
  const isOpenRef = useRef(isOpen);
  isOpenRef.current = isOpen;
  const profile = useActiveProfile();
  const isRemote = Boolean(profile.url);
  const handleDownloadClick = (e: ReactMouseEvent<HTMLAnchorElement>) => {
    if (!isRemote || !artifact) return;
    e.preventDefault();
    void downloadRemoteFile(artifact.url, artifact.name).catch((err) => alert((err as Error).message));
  };

  const kind = artifact ? (getHtmlArtifactKind(artifact) ?? "html") : "html";
  const oversized = artifact ? isArtifactTooLarge(artifact.size) : false;
  const activeUrl = artifact?.url ?? "";

  const [mode, setMode] = useState<HtmlArtifactViewMode>(initialMode);
  const [reloadKey, setReloadKey] = useState(0);
  const [source, setSource] = useState<string | null>(initialSource);
  const [status, setStatus] = useState<ViewerStatus>(() =>
    oversized ? "oversized" : initialSource !== null ? "ready" : "idle",
  );
  const [error, setError] = useState("");

  useLayoutEffect(() => {
    const dialog = dialogRef.current;
    if (!dialog) return;
    if (isOpen && !dialog.open) {
      dialog.showModal();
    } else if (!isOpen && dialog.open) {
      dialog.close();
    }
  }, [isOpen]);

  useEffect(() => () => {
    if (dialogRef.current?.open) dialogRef.current.close();
  }, []);

  useLayoutEffect(() => {
    void open;
    void activeUrl;
    setMode(initialMode);
    setReloadKey(0);
    setError("");
    if (oversized) {
      setSource(null);
      setStatus("oversized");
    } else if (initialSource !== null) {
      setSource(initialSource);
      setStatus("ready");
    } else {
      setSource(null);
      setStatus("idle");
    }
  }, [open, activeUrl, initialMode, initialSource, oversized]);

  useEffect(() => {
    if (!isOpen || !activeUrl || oversized) return;
    if (reloadKey === 0 && initialSource !== null) return;
    const controller = new AbortController();
    setStatus("loading");
    setError("");
    fetchArtifactSource(activeUrl, {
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
  }, [activeUrl, initialSource, isOpen, oversized, profile.token, profile.url, reloadKey]);

  const isOversized = oversized || status === "oversized";
  const handleRefresh = () => {
    if (isOversized) return;
    setReloadKey((k) => k + 1);
  };

  return (
    <dialog
      ref={dialogRef}
      aria-label={artifact ? `${artifact.name} 아티팩트 보기` : "아티팩트 보기"}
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
        downPointRef.current = { x: e.clientX, y: e.clientY };
      }}
      onClick={(e) => {
        const down = downPointRef.current;
        const moved = down ? Math.hypot(e.clientX - down.x, e.clientY - down.y) > 3 : false;
        if (downOnBackdrop.current && !moved && e.target === dialogRef.current) {
          onClose();
        }
      }}
      className="m-auto h-[calc(100dvh-2rem)] w-[calc(100vw-2rem)] max-h-none max-w-none overflow-hidden rounded-xl border border-border bg-surface p-0 text-text-main shadow-xl backdrop:bg-grey-900 backdrop:opacity-60"
    >
      {isOpen && artifact && (
        <div className="flex h-full w-full flex-col">
          <header
            data-artifact-viewer-toolbar
            className="flex shrink-0 flex-wrap items-center justify-between gap-2 border-b border-border bg-surface px-3 py-2"
          >
            <div className="flex min-w-0 flex-1 items-center gap-2">
              <span className="min-w-0 truncate text-sm font-medium text-text-main" title={artifact.name}>
                {artifact.name}
              </span>
              <Badge status="draft" className="shrink-0">
                {kind.toUpperCase()}
              </Badge>
              <span className="shrink-0 text-xs tabular-nums text-text-muted">
                {formatArtifactSize(artifact.size)}
              </span>
            </div>

            <div className="flex flex-wrap items-center gap-1.5">
              <SegmentedControl
                size="sm"
                aria-label="뷰어 보기 방식"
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
              >
                <RefreshCw className="h-4 w-4" />
              </Button>
              <a
                href={artifact.url}
                download={artifact.name}
                aria-label="다운로드"
                title="다운로드"
                onClick={handleDownloadClick}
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
          </header>

          <div
            data-artifact-viewer-stage
            className="relative flex min-h-0 flex-1 flex-col overflow-hidden bg-grey-100"
          >
            {isOversized ? (
              <div
                data-artifact-oversized
                className="m-auto flex max-w-md flex-col items-center gap-3 rounded-lg border border-border bg-surface px-5 py-4 text-center text-sm text-text-muted"
              >
                <span>파일 크기가 5MB를 초과해 자동 미리보기를 생략했어요. 다운로드해서 확인해 주세요.</span>
                <a
                  href={artifact.url}
                  download={artifact.name}
                  onClick={handleDownloadClick}
                  className="ui-button ui-button-sm ui-button-secondary"
                >
                  <Download className="h-4 w-4" />
                  <span>다운로드</span>
                </a>
              </div>
            ) : status === "loading" || status === "idle" ? (
              <div role="status" className="m-auto flex items-center gap-2 text-sm text-text-muted">
                <Loader2 className="h-4 w-4 animate-spin text-primary" />
                <span>아티팩트를 불러오는 중…</span>
              </div>
            ) : status === "error" ? (
              <div
                role="alert"
                className="m-auto flex max-w-md flex-col items-center gap-3 rounded-lg border border-border bg-surface px-5 py-4 text-center text-sm text-danger-700"
              >
                <span>{error || "아티팩트를 불러오지 못했어요."}</span>
                <div className="flex items-center gap-2">
                  <Button size="sm" variant="secondary" onClick={handleRefresh}>
                    다시 시도
                  </Button>
                  <a
                    href={artifact.url}
                    download={artifact.name}
                    onClick={handleDownloadClick}
                    className="ui-button ui-button-sm ui-button-secondary"
                  >
                    다운로드
                  </a>
                </div>
              </div>
            ) : mode === "preview" ? (
              <iframe
                key={`${artifact.url}:${reloadKey}`}
                title={artifact.name}
                sandbox={HTML_ARTIFACT_SANDBOX}
                referrerPolicy="no-referrer"
                srcDoc={buildArtifactSrcDoc(source ?? "", kind)}
                className="block h-full w-full border-0 bg-surface"
              />
            ) : (
              <pre className="m-0 h-full overflow-auto bg-grey-50 p-4 font-mono text-xs text-text-main">
                <code>{source ?? ""}</code>
              </pre>
            )}
          </div>
        </div>
      )}
    </dialog>
  );
}
