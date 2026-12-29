import { useEffect, useRef } from "react";
import { VERDICT } from "../../lib";
import type { ReviewVerdict, Ticket } from "../../types";
import { Badge, cn } from "../../ui";
import { AgentBubble, MessageBody, UserBubble } from "../chat/Messages";

type Entry = {
  id: string;
  at: string | null;
  category: "message" | "result" | "system";
  kind: string;
  text: string | null;
  actor: string | null;
  data: {
    url?: string | null;
    pr_url?: string | null;
    comment_url?: string | null;
    block_id?: string | null;
    body?: string | null;
    number?: number | null;
    status?: string | null;
    verdict?: ReviewVerdict | null;
    repo?: string | null;
    worktree?: string | null;
    tool?: string | null;
    finished_at?: string | null;
    exit_code?: number | null;
  };
};

export type TicketHistory = {
  project: string;
  ticket: Pick<Ticket, "gid" | "key" | "name" | "url" | "stage">;
  current_block: { record_id: string | null; reply_pending: boolean; configuration_error: boolean; can_reply: boolean } | null;
  timeline: Entry[];
};

export function pendingReplyRecord({ ticket, current_block, timeline }: TicketHistory): string | null {
  if (ticket.stage !== "blocked" || !current_block?.reply_pending) return null;
  let latest: Entry | undefined;
  let latestId = 0n;
  for (const entry of timeline) {
    if (entry.id === "pending-reply") return entry.data.block_id ?? entry.id;
    if (entry.kind !== "reply" && entry.kind !== "reply_cancelled") continue;
    // Use event insertion order even if the system clock jumped between replies.
    const id = BigInt(entry.id.slice("event:".length));
    if (id > latestId) {
      latest = entry;
      latestId = id;
    }
  }
  return latest?.kind === "reply" ? latest.data.block_id ?? latest.id : null;
}

const labels: Record<string, string> = {
  instruction: "작업 지시", agent_message: "에이전트", workspace_memo: "에이전트 메모", block: "막힘",
  reply: "오너 답장", run: "워크트리", execution: "에이전트 실행", pr: "PR", check: "검사", review: "리뷰",
  configuration: "설정 오류", reply_cancelled: "답장 취소", pause: "일시정지", steer: "추가 지시", agent_switch: "에이전트 교체",
  unblock: "에이전트 재실행", agent_exit: "에이전트 종료",
  agent_timeout: "실행 시간 초과", agent_limit: "툴콜·토큰 상한 초과", agent_stalled: "에이전트 정체 의심", rework_cap: "리뷰 수정 상한", stage: "단계 변경",
};
const timeFormat = new Intl.DateTimeFormat("ko-KR", { dateStyle: "short", timeStyle: "short" });

export const linkClass = "font-medium text-primary hover:text-primary-700 hover:underline";

export function ExternalLink({ url, label }: { url?: string | null; label: string }) {
  return url && /^https?:\/\//i.test(url)
    ? <a href={url} target="_blank" rel="noreferrer" className={linkClass}>{label}</a> : null;
}

function displayTime(at: string) {
  const date = new Date(at);
  return Number.isNaN(date.getTime()) ? at : timeFormat.format(date);
}

function TimelineEntry({ entry, settingsHref }: { entry: Entry; settingsHref?: string }) {
  const { kind, category, actor, at, text, data } = entry;
  const label = labels[kind] ?? "시스템";
  const meta = (
    <p className="flex flex-wrap items-baseline gap-x-2 text-xs text-text-muted">
      <span className="font-semibold">{label}</span>
      {actor && <span>{actor}</span>}
      {at && <time dateTime={at}>{displayTime(at)}</time>}
    </p>
  );
  if (category === "message") {
    const Bubble = kind === "reply" ? UserBubble : AgentBubble;
    return <Bubble text={text || (kind === "reply" ? "저장된 답장 본문이 없어요." : "")}>{meta}</Bubble>;
  }

  const verdict = kind === "review" && data.verdict ? VERDICT[data.verdict] : undefined;
  const worktree = kind === "run" ? [data.repo, data.worktree].filter(Boolean).join(" / ") : null;
  return (
    <div className="space-y-1 rounded-lg border border-border bg-surface px-3 py-2 text-text-main">
      {meta}
      {text && <MessageBody text={text} />}
      {(category === "result" || settingsHref) && (
        <div className="flex flex-wrap items-center gap-x-2 gap-y-1 text-xs text-text-muted">
          {worktree && <span className="wrap-anywhere">{worktree}</span>}
          {data.tool && <span>{data.tool}</span>}
          {data.finished_at && <span>종료 {displayTime(data.finished_at)}</span>}
          {data.exit_code != null && <span>종료 코드 {data.exit_code}</span>}
          {data.status && <Badge status="draft">{data.status}</Badge>}
          {verdict && <Badge status={verdict[1]}>{verdict[0]}</Badge>}
          <ExternalLink url={data.url || data.pr_url} label={data.number == null ? "관련 PR" : `PR #${data.number}`} />
          <ExternalLink url={data.comment_url} label="리뷰 코멘트" />
          {settingsHref && <a href={settingsHref} className={linkClass}>관련 설정 열기</a>}
        </div>
      )}
      {data.body && data.body !== text && (
        <details><summary className="cursor-pointer text-xs font-medium text-text-muted">전체 리뷰</summary><MessageBody text={data.body} /></details>
      )}
    </div>
  );
}

export function TicketTimeline({ history, settingsHref }: { history: TicketHistory; settingsHref: string }) {
  const current = history.current_block?.record_id;
  const target = current ?? history.timeline.findLast((entry) => entry.kind === "block" || entry.kind === "configuration")?.id;
  const anchor = useRef<HTMLLIElement>(null);
  useEffect(() => {
    if (target) anchor.current?.scrollIntoView({ block: "center" });
  }, [target]);

  const hasBlockHistory = history.timeline.some((entry) => entry.kind === "block" || entry.kind === "configuration");
  return (
    <div className="min-h-0 flex-1 overflow-y-auto p-3 text-sm">
      {!history.current_block && hasBlockHistory && <p className="mb-3 text-text-muted">현재 막힘이 해소됐어요.</p>}
      {history.timeline.length ? (
        <ol aria-label="티켓 작업 기록" className="space-y-3">
          {history.timeline.map((entry) => (
            <li key={entry.id} ref={entry.id === target ? anchor : undefined} data-record-id={entry.id}
              className={cn(entry.id === current && "border-l-2 border-danger-500 pl-2")}>
              <TimelineEntry entry={entry} settingsHref={entry.kind === "configuration" ? settingsHref : undefined} />
            </li>
          ))}
        </ol>
      ) : <p className="text-text-muted">저장된 작업 기록이 없어요.</p>}
    </div>
  );
}
