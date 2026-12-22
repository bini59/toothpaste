import { FolderPlus } from "lucide-react";
import { ago } from "../../lib";
import type { ProjectDraft } from "../../types";
import { Badge, Button, cn } from "../../ui";
import { parseClarifyBlocks } from "../chat/clarify";
import { ClarifyCard } from "../chat/ClarifyCard";
import { AgentBubble, StreamingMessage, UserBubble } from "../chat/Messages";
import type { ChatBusy, ChatLiveTurn } from "../chat/types";
import { canonicalDraftKey } from "../onboardDraft";
import { SOURCE_LABEL } from "../settings/projectFields";
import { parseProjectDraftBlocks, summarizeProjectDraft } from "./helpers";
import { toChatMessage, type GlobalChatMessage as GlobalChatMessageType } from "./types";

function ProjectDraftCard({
  rawJson,
  valid,
  draft,
  isLatest,
  isActiveDraft,
  error,
  onOpenDraft,
}: {
  rawJson: string;
  valid: boolean;
  draft: ProjectDraft | null;
  isLatest: boolean;
  isActiveDraft: boolean;
  error: string | null;
  onOpenDraft: (draft: ProjectDraft) => void;
}) {
  const summary = draft ? summarizeProjectDraft(draft) : null;
  const sourceLabel = draft?.source ? SOURCE_LABEL[draft.source] : null;

  return (
    <div className="mt-2 rounded-lg border border-border bg-grey-50 p-2.5 text-xs">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex flex-wrap items-center gap-1.5">
          {valid ? (
            <Badge status={isActiveDraft ? "success" : isLatest ? "info" : "draft"}>
              {isActiveDraft ? "초안에 반영됨" : isLatest ? "최신 초안" : "이전 초안"}
            </Badge>
          ) : (
            <Badge status="warning">초안 형식 오류</Badge>
          )}
          <span className="font-semibold text-text-main">project-draft</span>
        </div>
        {valid && draft && (
          <Button size="sm" variant="secondary" onClick={() => onOpenDraft(draft)}>
            <FolderPlus className="h-3.5 w-3.5" aria-hidden />
            {isActiveDraft ? "초안 패널 열기" : "이 초안 적용"}
          </Button>
        )}
      </div>

      {valid && draft && summary ? (
        <div className="mt-1.5 space-y-0.5 text-text-main">
          <div className="font-semibold">
            {summary.title}
            {draft.id && <span className="ml-1.5 font-mono text-[11px] font-normal text-text-muted">({draft.id})</span>}
          </div>
          <div className="flex flex-wrap gap-x-2 text-text-muted">
            {sourceLabel && <span>소스: {sourceLabel}</span>}
            <span>레포 {summary.repoCount}개</span>
            {summary.createRepoCount > 0 && (
              <span className="text-primary-700">새 GitHub 레포 {summary.createRepoCount}개 생성 예정</span>
            )}
          </div>
        </div>
      ) : (
        error && <p className="mt-1.5 text-warning-700">{error}</p>
      )}

      <details className="mt-1.5">
        <summary className="cursor-pointer text-[11px] text-text-muted">초안 JSON 보기</summary>
        <pre className="mt-1 max-h-48 overflow-auto whitespace-pre-wrap rounded border border-border bg-surface p-2 font-mono text-[11px] text-text-main">
          {rawJson}
        </pre>
      </details>
    </div>
  );
}

export function GlobalChatMessage({
  message,
  busy,
  liveTurn,
  activeDraftKey,
  onReconnectStream,
  onOpenDraft,
  isLastMessage = false,
  turnRunning = false,
  onSendClarify,
}: {
  message: GlobalChatMessageType;
  busy: ChatBusy | null;
  liveTurn: ChatLiveTurn | null;
  activeDraftKey: string;
  onReconnectStream: () => void;
  onOpenDraft: (draft: ProjectDraft) => void;
  isLastMessage?: boolean;
  turnRunning?: boolean;
  onSendClarify?: (text: string) => Promise<boolean | undefined> | boolean | undefined;
}) {
  if (message.role === "user") {
    return <UserBubble text={message.text ?? ""} />;
  }

  if (message.text === null) {
    return (
      <StreamingMessage
        message={toChatMessage(message)}
        busy={busy}
        liveTurn={liveTurn}
        onReconnectStream={onReconnectStream}
      />
    );
  }

  const { displayMarkdown: afterDraft, draftBlocks } = parseProjectDraftBlocks(message.text);
  const { displayMarkdown: afterClarify, clarifyBlocks } = parseClarifyBlocks(afterDraft);
  const body = afterClarify || (draftBlocks.length === 0 && clarifyBlocks.length === 0 ? message.text : "");
  const canClarify = Boolean(isLastMessage && !turnRunning && !message.failed && onSendClarify);
  const inactiveReason = !isLastMessage ? "completed" : turnRunning ? "running" : "unavailable";

  return (
    <div className={cn("min-w-0")}>
      <AgentBubble text={body} failed={message.failed}>
        {draftBlocks.map((block, idx) => (
          <ProjectDraftCard
            key={`${message.id}-draft-${idx}`}
            rawJson={block.rawJson}
            valid={block.valid}
            draft={block.draft}
            isLatest={block.isLatest}
            isActiveDraft={Boolean(block.valid && block.draft && activeDraftKey && canonicalDraftKey(block.draft) === activeDraftKey)}
            error={block.error}
            onOpenDraft={onOpenDraft}
          />
        ))}
        {clarifyBlocks.map((block, idx) => (
          <ClarifyCard
            key={`${message.id}-clarify-${idx}`}
            block={block}
            active={canClarify}
            inactiveReason={inactiveReason}
            onSubmit={onSendClarify}
          />
        ))}
        <p className="mt-1 text-[11px] text-text-muted">
          {message.agent ?? "agent"} · {ago(message.finished_at ?? message.ts)}
          {message.failed && <span className="text-danger-700"> · 중단됨</span>}
        </p>
      </AgentBubble>
    </div>
  );
}
