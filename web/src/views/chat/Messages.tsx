import { useCallback, useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { Bot, CheckCircle2, FileText, Loader2, RefreshCw, Wrench, XCircle } from "lucide-react";
import Markdown from "react-markdown";
import remarkBreaks from "remark-breaks";
import remarkGfm from "remark-gfm";
import { evaluateServerCapabilities } from "../../app/capabilities";
import { useActiveProfile } from "../../app/profiles";
import { openRemoteFile, useResolvedFileUrl } from "../../app/remoteFiles";
import { md } from "../../components/markdown";
import { ago, type Status } from "../../lib";
import { Badge, Button, cn } from "../../ui";
import type { Project } from "../../types";
import { AnnotatedImageViewer } from "./AnnotatedImageViewer";
import { createChatScrollTracker, shouldLoadOlder } from "./chatScroll";
import { parseClarifyBlocks } from "./clarify";
import { ClarifyCard } from "./ClarifyCard";
import { isHtmlArtifactAttachment, type HtmlArtifactViewMode } from "./htmlArtifact";
import { HtmlArtifactCard } from "./HtmlArtifactCard";
import { HtmlArtifactViewer } from "./HtmlArtifactViewer";
import type { ComposerAttachResult } from "./imageAnnotation";
import { viewerImagesFromAttachments, type ViewerImage } from "./imageViewerHelpers";
import type { ChatAttachment, ChatBusy, ChatLiveTurn, ChatMessage, ChatStreamTool, ChatThread, Draft } from "./types";

/** Messages are Markdown (GFM; a single newline is a line break, as typed). Raw HTML is not rendered: react-markdown
 * shows it as text, and its default urlTransform drops javascript: links. */
export function MessageBody({ text }: { text: string }) {
  return (
    <div data-md className="min-w-0 break-words [&>:first-child]:mt-0 [&>:last-child]:mb-0">
      <Markdown remarkPlugins={[remarkGfm, remarkBreaks]} components={md}>{text}</Markdown>
    </div>
  );
}

type OpenImage = (images: ViewerImage[], index: number) => void;
type OpenArtifact = (attachment: ChatAttachment, state: { source: string | null; mode: HtmlArtifactViewMode }) => void;

function AttachmentImage({ url, name, className }: { url: string; name: string; className: string }) {
  const { src, loading, error } = useResolvedFileUrl(url);
  if (loading) {
    return (
      <div className="flex h-24 w-32 items-center justify-center rounded-md border border-border bg-grey-50 text-xs text-text-muted">
        불러오는 중…
      </div>
    );
  }
  if (error || !src) {
    return (
      <div className="flex h-24 w-32 items-center justify-center rounded-md border border-danger-200 bg-danger-50 px-2 text-center text-xs text-danger-700">
        이미지 불러오기 실패
      </div>
    );
  }
  return <img src={src} alt={name} className={className} />;
}

function Attachments({
  items,
  onOpenImage,
  onOpenArtifact,
}: {
  items: ChatAttachment[];
  onOpenImage?: OpenImage;
  onOpenArtifact?: OpenArtifact;
}) {
  const profile = useActiveProfile();
  const isRemote = Boolean(profile.url);
  const { supportsFileToken } = evaluateServerCapabilities(profile.meta, {
    isRemote,
    metaLegacy: Boolean(profile.metaLegacy) || (isRemote && !profile.meta),
  });
  if (!items.length) return null;
  const { images, indexByAttachment } = viewerImagesFromAttachments(items);
  const nonArtifacts = items
    .map((attachment, index) => ({ attachment, index }))
    .filter(({ attachment }) => !isHtmlArtifactAttachment(attachment));
  const artifacts = items.filter(isHtmlArtifactAttachment);
  return (
    <>
      {nonArtifacts.length > 0 && (
        <div className="mb-1 flex flex-wrap items-start gap-2">
          {nonArtifacts.map(({ attachment: a, index: i }) => a.image ? (
            onOpenImage ? (
              <button
                key={a.url}
                type="button"
                onClick={() => onOpenImage(images, indexByAttachment.get(i) ?? 0)}
                title={a.name}
                aria-label={`${a.name} 크게 보기`}
                className="cursor-zoom-in rounded-md outline-none focus-visible:ring-2 focus-visible:ring-primary-200"
              >
                <AttachmentImage url={a.url} name={a.name} className="block h-24 max-w-48 rounded-md border border-border object-cover transition-opacity hover:opacity-90" />
              </button>
            ) : (
              <a
                key={a.url}
                href={a.url}
                target="_blank"
                rel="noreferrer"
                title={isRemote && !supportsFileToken ? `${a.name} (임시 Blob URL로 열기 · file_token 미지원)` : a.name}
                onClick={isRemote ? (e) => { e.preventDefault(); void openRemoteFile(a.url, supportsFileToken).catch((err) => alert((err as Error).message)); } : undefined}
              >
                <AttachmentImage url={a.url} name={a.name} className="h-24 max-w-48 rounded-md border border-border object-cover" />
              </a>
            )
          ) : (
            <a
              key={a.url}
              href={a.url}
              target="_blank"
              rel="noreferrer"
              title={isRemote && !supportsFileToken ? "임시 Blob URL로 열기 (서버 file_token 미지원)" : undefined}
              onClick={isRemote ? (e) => { e.preventDefault(); void openRemoteFile(a.url, supportsFileToken).catch((err) => alert((err as Error).message)); } : undefined}
              className="flex max-w-full items-center gap-1 rounded-md border border-border bg-surface px-2 py-1 text-xs text-primary hover:underline"
            >
              <FileText className="h-4 w-4 shrink-0" />
              <span className="wrap-anywhere">{a.name}</span>
              <span className="shrink-0 text-text-muted">({Math.ceil(a.size / 1024)}KB)</span>
            </a>
          ))}
        </div>
      )}
      {artifacts.length > 0 && (
        <div className="mb-1 space-y-2">
          {artifacts.map((a) => (
            <HtmlArtifactCard key={a.url} attachment={a} onExpand={onOpenArtifact} />
          ))}
        </div>
      )}
    </>
  );
}

type BubbleProps = {
  text: string;
  attachments?: ChatAttachment[];
  onOpenImage?: OpenImage;
  onOpenArtifact?: OpenArtifact;
  children?: ReactNode;
};

export function UserBubble({ text, attachments = [], onOpenImage, onOpenArtifact, children }: BubbleProps) {
  const hasArtifact = attachments.some(isHtmlArtifactAttachment);
  return (
    <div className="flex justify-end">
      <div className={cn("min-w-0 max-w-[85%] rounded-lg bg-primary-50 px-3 py-2 text-text-main", hasArtifact && "w-full")}>
        <Attachments items={attachments} onOpenImage={onOpenImage} onOpenArtifact={onOpenArtifact} />
        <MessageBody text={text} />
        {children}
      </div>
    </div>
  );
}

export function AgentBubble({ text, attachments = [], onOpenImage, onOpenArtifact, children, failed }: BubbleProps & { failed?: boolean }) {
  const hasArtifact = attachments.some(isHtmlArtifactAttachment);
  return (
    <div className={cn("max-w-[85%] rounded-lg border bg-surface px-3 py-2 text-text-main", failed ? "border-danger-200" : "border-border", hasArtifact && "w-full")}>
      <Attachments items={attachments} onOpenImage={onOpenImage} onOpenArtifact={onOpenArtifact} />
      {text && <MessageBody text={text} />}
      {children}
    </div>
  );
}

/** The pending bubble shows the attachment count until the saved files arrive. */
export function PendingMessage({ draft }: { draft: Draft }) {
  const { text, attachments } = draft;
  return <UserBubble text={attachments ? `${text}${text ? "\n" : ""}(첨부 ${attachments}개)` : text} />;
}

/** Time since the turn started, ticking every second (claude -p prints nothing until it is done). */
function Elapsed({ since }: { since: string }) {
  const [, tick] = useState(0);
  useEffect(() => {
    const iv = setInterval(() => tick((n) => n + 1), 1000);
    return () => clearInterval(iv);
  }, []);
  const s = Math.max(0, Math.floor((Date.now() - new Date(since).getTime()) / 1000));
  return <span className="tabular-nums">{s < 60 ? `${s}초` : `${Math.floor(s / 60)}분 ${s % 60}초`} 경과</span>;
}

const TOOL_META: Record<ChatStreamTool["status"], { badge: Status; label: string }> = {
  running: { badge: "info", label: "실행 중" },
  completed: { badge: "success", label: "완료" },
  failed: { badge: "danger", label: "실패" },
};

function ToolStatusIcon({ status }: { status: ChatStreamTool["status"] }) {
  if (status === "running") return <Loader2 className="h-3.5 w-3.5 shrink-0 animate-spin text-info-600" />;
  if (status === "completed") return <CheckCircle2 className="h-3.5 w-3.5 shrink-0 text-success-600" />;
  return <XCircle className="h-3.5 w-3.5 shrink-0 text-danger-600" />;
}

export function StreamingMessage({
  message: m,
  busy,
  liveTurn,
  onReconnectStream,
  onOpenImage,
  onOpenArtifact,
  note = "다른 화면으로 가도 계속 실행돼요",
}: {
  message: ChatMessage;
  busy: ChatBusy | null;
  liveTurn?: ChatLiveTurn | null;
  onReconnectStream?: () => void;
  onOpenImage?: OpenImage;
  onOpenArtifact?: OpenArtifact;
  note?: string;
}) {
  const live = liveTurn && (liveTurn.turn === null || liveTurn.turn === m.id) ? liveTurn : null;
  const streamText = live ? live.text : (busy?.text ?? "");
  const tools = live ? live.tools : (busy?.tools ?? []);
  const streamLog = live ? live.log : (busy?.log ?? "");
  const status = live?.status ?? null;
  const connection = live?.connection ?? "idle";
  const since = live?.since ?? busy?.since ?? m.ts;
  const agent = live?.agent ?? m.agent;
  const runningTool = tools.find((t) => t.status === "running");

  const runningCount = tools.filter((t) => t.status === "running").length;
  const completedCount = tools.filter((t) => t.status === "completed").length;
  const failedCount = tools.filter((t) => t.status === "failed").length;

  let statusLine: ReactNode;
  if (status?.phase === "error") {
    statusLine = <span className="text-danger-700">{status.detail || "응답 중 오류가 발생했어요"}</span>;
  } else if (runningTool) {
    statusLine = <span>도구 실행 중 ({runningTool.name})…</span>;
  } else if (status?.phase === "thinking") {
    statusLine = <span>{status.detail ? `생각하는 중… ${status.detail}` : "생각하는 중…"}</span>;
  } else {
    statusLine = <span>답을 쓰는 중…</span>;
  }

  const degraded = connection === "reconnecting" || connection === "fallback";
  const hasArtifact = m.attachments.some(isHtmlArtifactAttachment);
  const parsedStream = streamText ? parseClarifyBlocks(streamText) : null;
  const hasVisibleStream = Boolean(
    parsedStream && (parsedStream.displayMarkdown || parsedStream.clarifyBlocks.length > 0),
  );

  return (
    <div className={cn("max-w-[85%] rounded-lg border border-border bg-surface px-3 py-2 text-text-muted", hasArtifact && "w-full")}>
      <Attachments items={m.attachments} onOpenImage={onOpenImage} onOpenArtifact={onOpenArtifact} />
      <p className="flex flex-wrap items-center gap-x-2 gap-y-1">
        <Bot className="h-4 w-4 shrink-0 animate-pulse text-primary" />
        {statusLine}
        <Elapsed since={since} />
        {note && <span>· {note}</span>}
      </p>
      {degraded && (
        <div
          role="status"
          className="mt-2 flex flex-wrap items-center gap-2 rounded-md border border-warning-200 bg-warning-50 px-2.5 py-1.5 text-xs text-warning-800"
        >
          <span>실시간 스트림 연결이 끊겨 폴링으로 갱신하며 자동 재연결 중이에요.</span>
          {onReconnectStream && (
            <Button
              size="sm"
              variant="secondary"
              type="button"
              className="h-6 px-2 text-xs"
              onClick={onReconnectStream}
            >
              <RefreshCw className="h-3 w-3" /> 지금 재연결
            </Button>
          )}
        </div>
      )}
      {tools.length > 0 && (
        <details open className="mt-2 rounded-md border border-border bg-grey-50 px-2.5 py-2">
          <summary className="flex cursor-pointer flex-wrap items-center gap-1.5 text-xs font-medium text-text-main">
            <Wrench className="h-3.5 w-3.5 shrink-0 text-text-muted" />
            <span>도구 호출 ({tools.length})</span>
            {runningCount > 0 && <span className="text-info-700">· 실행 중 {runningCount}</span>}
            {completedCount > 0 && <span className="text-success-700">· 완료 {completedCount}</span>}
            {failedCount > 0 && <span className="text-danger-700">· 실패 {failedCount}</span>}
          </summary>
          <ul className="mt-2 max-h-44 space-y-1.5 overflow-y-auto">
            {tools.map((tool) => {
              const meta = TOOL_META[tool.status];
              return (
                <li
                  key={tool.id}
                  className="flex items-center gap-2 rounded border border-border bg-surface px-2 py-1 text-xs"
                >
                  <ToolStatusIcon status={tool.status} />
                  <Badge status={meta.badge} className="shrink-0 px-1.5 py-0 text-[11px]">{meta.label}</Badge>
                  <span className="shrink-0 font-mono font-medium text-text-main">{tool.name}</span>
                  {tool.summary && (
                    <span className="min-w-0 flex-1 truncate font-mono text-text-muted" title={tool.summary}>
                      {tool.summary}
                    </span>
                  )}
                </li>
              );
            })}
          </ul>
        </details>
      )}
      {hasVisibleStream && parsedStream && (
        <div className="mt-2 border-t border-border pt-2 text-text-main">
          {parsedStream.displayMarkdown && <MessageBody text={parsedStream.displayMarkdown} />}
          {parsedStream.clarifyBlocks.map((block, idx) => (
            <ClarifyCard
              key={`${m.id}-stream-clarify-${idx}`}
              block={block}
              active={false}
              inactiveReason="running"
            />
          ))}
          <p className="mt-1 flex items-center gap-1.5 text-[11px] text-text-muted">
            <span aria-hidden="true" className="inline-block h-2 w-2 animate-pulse rounded-full bg-primary-500" />
            {agent ?? "agent"} · 실시간 응답 수신 중
          </p>
        </div>
      )}
      {streamLog && (
        <details className="mt-2">
          <summary className="cursor-pointer text-xs">실행 로그</summary>
          <pre className="mt-1 max-h-60 overflow-auto whitespace-pre-wrap rounded-md border border-border bg-grey-50 p-2 font-mono text-[11px] text-text-main">{streamLog}</pre>
        </details>
      )}
    </div>
  );
}

function boundaryLabel(m: ChatMessage): string {
  if (m.role === "reset") {
    const raw = (m.text ?? "").trim();
    if (!raw || raw === "새 세션으로 시작했어요" || raw === "새 컨텍스트 시작") {
      return "새 컨텍스트 시작";
    }
    return `새 컨텍스트 시작 · ${raw}`;
  }
  return m.text ?? "대화를 압축하는 중이에요";
}

function Message({
  message: m,
  busy,
  liveTurn,
  onReconnectStream,
  onOpenImage,
  onOpenArtifact,
  highlighted = false,
  isLastMessage = false,
  turnRunning = false,
  onSendClarify,
}: {
  message: ChatMessage;
  busy: ChatBusy | null;
  liveTurn?: ChatLiveTurn | null;
  onReconnectStream?: () => void;
  onOpenImage: OpenImage;
  onOpenArtifact: OpenArtifact;
  highlighted?: boolean;
  isLastMessage?: boolean;
  turnRunning?: boolean;
  onSendClarify?: (text: string) => Promise<boolean | undefined> | boolean | undefined;
}) {
  let content: ReactNode;
  if (m.role === "user") {
    content = (
      <UserBubble text={m.text ?? ""} attachments={m.attachments} onOpenImage={onOpenImage} onOpenArtifact={onOpenArtifact} />
    );
  } else if (m.role === "compaction" || m.role === "reset") {
    content = (
      <div role="status" className="flex items-center gap-3 py-2 text-xs text-text-muted">
        <span aria-hidden="true" className="flex-1 border-t border-border" />
        <span className="shrink-0">{boundaryLabel(m)}</span>
        <span aria-hidden="true" className="flex-1 border-t border-border" />
      </div>
    );
  } else if (m.text === null) {
    content = (
      <StreamingMessage
        message={m}
        busy={busy}
        liveTurn={liveTurn}
        onReconnectStream={onReconnectStream}
        onOpenImage={onOpenImage}
        onOpenArtifact={onOpenArtifact}
      />
    );
  } else {
    const { displayMarkdown, clarifyBlocks } = parseClarifyBlocks(m.text);
    const body = displayMarkdown || (clarifyBlocks.length === 0 ? m.text : "");
    const canClarify = Boolean(isLastMessage && !turnRunning && !m.failed && onSendClarify);
    const inactiveReason = !isLastMessage ? "completed" : turnRunning ? "running" : "unavailable";
    content = (
      <AgentBubble text={body} attachments={m.attachments} onOpenImage={onOpenImage} onOpenArtifact={onOpenArtifact} failed={m.failed}>
        {clarifyBlocks.map((block, idx) => (
          <ClarifyCard
            key={`${m.id}-clarify-${idx}`}
            block={block}
            active={canClarify}
            inactiveReason={inactiveReason}
            onSubmit={onSendClarify}
          />
        ))}
        <p className="mt-1 text-[11px] text-text-muted">{m.agent ?? "agent"} · {ago(m.finished_at ?? m.ts)}{m.failed && <span className="text-danger-700"> · 중단됨</span>}</p>
      </AgentBubble>
    );
  }
  return (
    <div
      data-message-id={m.id}
      className={cn("scroll-mt-4 rounded-lg transition-shadow", highlighted && "ring-2 ring-primary-300")}
    >
      {content}
    </div>
  );
}

export function Empty({ project }: { project: Project }) {
  return (
    <div className="space-y-1 p-2 text-text-muted">
      <p>{project.name}에 대해 물어보세요. 에이전트({project.agent})가 {project.repo ?? "기본 레포"} 체크아웃에서{project.repos.length > 1 ? ` 다른 레포 ${project.repos.length - 1}개와 함께` : ""} 읽고 답해요.</p>
      <p className="text-xs">코드 질문, 원인 조사, 티켓 초안 작성에 쓸 수 있어요. 체크아웃은 읽기만 하고, 빌드나 테스트는 /tmp에 복사해서 해요. Asana는 바꾸지 않고, GitHub 이슈는 요청할 때만 만들어요.</p>
    </div>
  );
}

export function Messages({
  project,
  thread,
  sending,
  liveTurn,
  hasMore = false,
  loadingOlder = false,
  loadOlderError = "",
  onLoadOlder,
  onRetryLoadOlder,
  onReconnectStream,
  onAttachImage,
  attachDisabled = false,
  attachDisabledReason,
  highlightMessageId = null,
  onSendClarify,
  clarifyDisabled = false,
}: {
  project: Project;
  thread: ChatThread;
  sending: Draft | null;
  liveTurn?: ChatLiveTurn | null;
  hasMore?: boolean;
  loadingOlder?: boolean;
  loadOlderError?: string;
  onLoadOlder?: () => void;
  onRetryLoadOlder?: () => void;
  onReconnectStream?: () => void;
  onAttachImage?: (file: File) => ComposerAttachResult;
  attachDisabled?: boolean;
  attachDisabledReason?: string;
  highlightMessageId?: number | null;
  onSendClarify?: (text: string) => Promise<boolean | undefined> | boolean | undefined;
  clarifyDisabled?: boolean;
}) {
  const scroller = useRef<HTMLDivElement>(null);
  const contentRef = useRef<HTMLDivElement>(null);
  const topSentinelRef = useRef<HTMLDivElement>(null);
  const scrollTracker = useRef(createChatScrollTracker());
  const initializedScrollRef = useRef(false);
  const adjustingPrependRef = useRef(false);
  const prevFirstIdRef = useRef<number | null>(null);
  const prevLastIdRef = useRef<number | null>(null);
  const prevSendingRef = useRef<Draft | null>(null);
  const lastLayoutMetricsRef = useRef<{ scrollTop: number; scrollHeight: number }>({ scrollTop: 0, scrollHeight: 0 });
  const [viewer, setViewer] = useState<{ images: ViewerImage[]; index: number } | null>(null);
  const [artifactViewer, setArtifactViewer] = useState<{
    attachment: ChatAttachment;
    initialSource: string | null;
    initialMode: HtmlArtifactViewMode;
  } | null>(null);

  const conversationId = thread.conversation.id;
  const count = thread.messages.length;
  const firstId = thread.messages[0]?.id ?? null;
  const lastId = thread.messages.at(-1)?.id ?? null;
  const lastText = thread.messages.at(-1)?.text;
  const liveText = liveTurn?.text ?? thread.busy?.text ?? "";
  const liveTools = liveTurn?.tools ?? thread.busy?.tools ?? [];
  const liveToolsSig = liveTools.map((t) => `${t.id}:${t.status}:${t.summary}`).join("|");
  const liveStatusSig = liveTurn?.status ? `${liveTurn.status.phase}:${liveTurn.status.detail}` : "";
  const liveLogLen = (liveTurn?.log ?? thread.busy?.log ?? "").length;

  const paginationRef = useRef({ hasMore, loadingOlder, loadOlderError, onLoadOlder });
  paginationRef.current = { hasMore, loadingOlder, loadOlderError, onLoadOlder };

  const captureScrollMetrics = useCallback(() => {
    const el = scroller.current;
    if (!el) return;
    lastLayoutMetricsRef.current = { scrollTop: el.scrollTop, scrollHeight: el.scrollHeight };
  }, []);

  const triggerLoadOlder = useCallback(() => {
    const el = scroller.current;
    const { hasMore: more, loadingOlder: loading, loadOlderError: err, onLoadOlder: load } = paginationRef.current;
    if (!el || !load || !initializedScrollRef.current || adjustingPrependRef.current) return;
    if (!shouldLoadOlder(el.scrollTop, more, loading, err)) return;
    lastLayoutMetricsRef.current = { scrollTop: el.scrollTop, scrollHeight: el.scrollHeight };
    load();
  }, []);

  const scrollToBottom = useCallback(() => {
    const el = scroller.current;
    if (!el) return;
    const targetTop = Math.max(0, el.scrollHeight - el.clientHeight);
    el.scrollTop = targetTop;
    lastLayoutMetricsRef.current = { scrollTop: el.scrollTop, scrollHeight: el.scrollHeight };
    scrollTracker.current.onProgrammaticScrollToBottom({
      scrollTop: el.scrollTop,
      clientHeight: el.clientHeight,
      scrollHeight: el.scrollHeight,
    });
  }, []);

  const highlightRef = useRef(highlightMessageId);
  highlightRef.current = highlightMessageId;

  useLayoutEffect(() => {
    const el = scroller.current;
    const changedConversation = scrollTracker.current.onConversationChange(conversationId);
    const prevFirstId = prevFirstIdRef.current;
    const prevLastId = prevLastIdRef.current;
    const sentNewMessage = sending !== null && prevSendingRef.current === null;
    prevFirstIdRef.current = firstId;
    prevLastIdRef.current = lastId;
    prevSendingRef.current = sending;

    if (changedConversation) {
      initializedScrollRef.current = false;
      if (!highlightRef.current) {
        scrollToBottom();
      } else {
        captureScrollMetrics();
      }
      initializedScrollRef.current = true;
      if (highlightRef.current || typeof requestAnimationFrame !== "function") return;
      const rafId = requestAnimationFrame(() => {
        if (!highlightRef.current && scrollTracker.current.isPinned()) scrollToBottom();
      });
      return () => cancelAnimationFrame(rafId);
    }

    const prepended = firstId !== null && prevFirstId !== null && firstId < prevFirstId;
    if (prepended && el) {
      const { scrollTop: prevTop, scrollHeight: prevHeight } = lastLayoutMetricsRef.current;
      const delta = el.scrollHeight - prevHeight;
      adjustingPrependRef.current = true;
      if (delta > 0) {
        el.scrollTop = prevTop + delta;
      }
      lastLayoutMetricsRef.current = { scrollTop: el.scrollTop, scrollHeight: el.scrollHeight };
      scrollTracker.current.onOlderPrepended({
        scrollTop: el.scrollTop,
        clientHeight: el.clientHeight,
        scrollHeight: el.scrollHeight,
      });
      adjustingPrependRef.current = false;
      return;
    }

    const appended = lastId !== null && prevLastId !== null && lastId > prevLastId;
    if (sentNewMessage || (appended && !highlightRef.current && scrollTracker.current.isPinned())) {
      scrollTracker.current.onMessageCountOrSendingChange();
      scrollToBottom();
      return;
    }

    if (!highlightRef.current && (prevFirstId === null && firstId !== null)) {
      scrollTracker.current.onMessageCountOrSendingChange();
      scrollToBottom();
      initializedScrollRef.current = true;
      return;
    }

    captureScrollMetrics();
  }, [conversationId, firstId, lastId, sending, scrollToBottom, captureScrollMetrics]);

  useEffect(() => {
    void lastText;
    void liveText;
    void liveToolsSig;
    void liveStatusSig;
    void liveLogLen;
    void liveTurn?.connection;
    if (highlightRef.current || !scrollTracker.current.onLiveContentChange()) return;
    scrollToBottom();
  }, [lastText, liveText, liveToolsSig, liveStatusSig, liveLogLen, liveTurn?.connection, scrollToBottom]);

  useEffect(() => {
    if (typeof ResizeObserver === "undefined") return;
    const el = scroller.current;
    const content = contentRef.current;
    if (!el || !content) return;
    const observer = new ResizeObserver(() => {
      if (highlightRef.current || adjustingPrependRef.current) return;
      if (
        scrollTracker.current.onContentResized({
          scrollTop: el.scrollTop,
          clientHeight: el.clientHeight,
          scrollHeight: el.scrollHeight,
        })
      ) {
        scrollToBottom();
      } else {
        lastLayoutMetricsRef.current = { scrollTop: el.scrollTop, scrollHeight: el.scrollHeight };
      }
    });
    observer.observe(content);
    observer.observe(el);
    return () => observer.disconnect();
  }, [scrollToBottom]);

  useLayoutEffect(() => {
    void loadingOlder;
    if (!adjustingPrependRef.current) captureScrollMetrics();
  }, [loadingOlder, captureScrollMetrics]);

  useEffect(() => {
    if (typeof IntersectionObserver === "undefined" || !hasMore || !paginationRef.current.onLoadOlder) return;
    const el = scroller.current;
    const sentinel = topSentinelRef.current;
    if (!el || !sentinel) return;
    const observer = new IntersectionObserver(
      (entries) => {
        if (entries.some((entry) => entry.isIntersecting)) {
          triggerLoadOlder();
        }
      },
      { root: el, rootMargin: "200px 0px 0px 0px", threshold: 0 },
    );
    observer.observe(sentinel);
    return () => observer.disconnect();
  }, [hasMore, triggerLoadOlder]);

  const handleScroll = () => {
    const el = scroller.current;
    if (!el || adjustingPrependRef.current) return;
    lastLayoutMetricsRef.current = { scrollTop: el.scrollTop, scrollHeight: el.scrollHeight };
    scrollTracker.current.onScroll({
      scrollTop: el.scrollTop,
      clientHeight: el.clientHeight,
      scrollHeight: el.scrollHeight,
    });
    triggerLoadOlder();
  };

  const handleMediaLoad = () => {
    const el = scroller.current;
    if (!el || adjustingPrependRef.current) return;
    if (
      scrollTracker.current.onContentResized({
        scrollTop: el.scrollTop,
        clientHeight: el.clientHeight,
        scrollHeight: el.scrollHeight,
      })
    ) {
      scrollToBottom();
    } else {
      lastLayoutMetricsRef.current = { scrollTop: el.scrollTop, scrollHeight: el.scrollHeight };
    }
  };

  useEffect(() => {
    void conversationId;
    void count;
    if (!highlightMessageId) return;
    const container = scroller.current;
    if (!container) return;
    const target = container.querySelector<HTMLElement>(`[data-message-id="${highlightMessageId}"]`);
    if (!target) return;
    target.scrollIntoView({ behavior: "smooth", block: "center" });
  }, [highlightMessageId, conversationId, count]);

  const openImage: OpenImage = (images, index) => setViewer({ images, index });
  const openArtifact: OpenArtifact = (attachment, state) =>
    setArtifactViewer({ attachment, initialSource: state.source, initialMode: state.mode });
  return (
    <div
      ref={scroller}
      onScroll={handleScroll}
      onLoadCapture={handleMediaLoad}
      className="min-h-0 flex-1 overflow-y-auto p-3 text-sm"
    >
      <div ref={contentRef} className="space-y-3">
        {hasMore && <div ref={topSentinelRef} aria-hidden="true" className="h-px w-full" />}
        {loadingOlder && (
          <div role="status" className="flex items-center justify-center gap-1.5 py-1.5 text-xs text-text-muted">
            <Loader2 className="h-3.5 w-3.5 animate-spin" />
            <span>이전 대화 불러오는 중…</span>
          </div>
        )}
        {!loadingOlder && loadOlderError && (
          <div role="alert" className="flex items-center justify-center gap-2 py-1.5 text-xs text-danger-700">
            <span>{loadOlderError}</span>
            {onRetryLoadOlder && (
              <Button size="sm" variant="secondary" type="button" className="h-6 px-2 text-xs" onClick={onRetryLoadOlder}>
                다시 시도
              </Button>
            )}
          </div>
        )}
        {count === 0 && sending === null && <Empty project={project} />}
        {thread.messages.map((message, idx) => (
          <Message
            key={message.id}
            message={message}
            busy={thread.busy}
            liveTurn={liveTurn}
            onReconnectStream={onReconnectStream}
            onOpenImage={openImage}
            onOpenArtifact={openArtifact}
            highlighted={highlightMessageId === message.id}
            isLastMessage={idx === thread.messages.length - 1 && sending === null}
            turnRunning={Boolean(thread.busy || sending !== null)}
            onSendClarify={clarifyDisabled ? undefined : onSendClarify}
          />
        ))}
        {sending !== null && !thread.busy && <PendingMessage draft={sending} />}
      </div>
      <AnnotatedImageViewer
        open={viewer !== null}
        images={viewer?.images ?? []}
        index={viewer?.index ?? 0}
        onIndexChange={(index) => setViewer((cur) => (cur ? { ...cur, index } : null))}
        onClose={() => setViewer(null)}
        applyLabel="채팅에 첨부"
        applyDisabled={attachDisabled}
        applyDisabledReason={attachDisabledReason}
        onApply={onAttachImage ? (file) => onAttachImage(file) : undefined}
      />
      <HtmlArtifactViewer
        open={artifactViewer !== null}
        artifact={artifactViewer?.attachment ?? null}
        initialSource={artifactViewer?.initialSource ?? null}
        initialMode={artifactViewer?.initialMode ?? "preview"}
        onClose={() => setArtifactViewer(null)}
      />
    </div>
  );
}
