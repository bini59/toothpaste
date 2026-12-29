import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { AlertTriangle, ArrowLeft } from "lucide-react";
import { getJson, post } from "../api";
import { blockedTicketHref, projectHref } from "../app/navigation";
import { invalidateDashboardQueries, queryErrorMessage, queryKeys, withTimeout } from "../app/query";
import { streamPollingInterval, useStreamConnected } from "../app/stream";
import { StageBadge } from "../components/StageBadge";
import type { Project, RunStall, Ticket } from "../types";
import { Badge, Button, cn } from "../ui";
import { LiveRunPanel } from "./blocked/LiveRunPanel";
import { ExternalLink, linkClass, pendingReplyRecord, TicketTimeline, type TicketHistory } from "./blocked/Timeline";

function TicketReply({ project, gid, recordId, pending, onError, onChanged }: {
  project: string; gid: string; recordId: string; pending: boolean;
  onError: (message: string) => void; onChanged: () => Promise<void>;
}) {
  const [text, setText] = useState("");
  const [busy, setBusy] = useState(false);
  const send = async (answer: string) => {
    setBusy(true);
    onError("");
    try {
      await post("/api/reply", { project, ticket: gid, record_id: recordId, text: answer });
      setText("");
    } catch (e) {
      onError((e as Error).message);
    } finally {
      await onChanged();
      setBusy(false);
    }
  };

  return (
    <div className="space-y-2 border-t border-border p-3">
      {pending ? (
        <div className="flex flex-wrap items-center justify-between gap-2">
          <p role="status" className="text-sm font-medium text-text-muted">답장 보냄 · 재실행 대기</p>
          <Button size="sm" variant="secondary" loading={busy} onClick={() => void send("")}>답장 취소</Button>
        </div>
      ) : (
        <form className="flex flex-col items-end gap-2" onSubmit={(e) => { e.preventDefault(); if (!busy && text.trim()) void send(text); }}>
          <textarea aria-label="에이전트에게 답장" placeholder="에이전트에게 답장…" rows={2} value={text} onChange={(e) => setText(e.target.value)}
            className="w-full resize-y rounded-lg border border-border bg-surface px-3 py-2 text-sm text-text-main" />
          <Button type="submit" size="sm" loading={busy} disabled={!text.trim()}>답장하고 재실행</Button>
        </form>
      )}
    </div>
  );
}

/** @testonly */
export function TicketDetail({ history, settingsHref, onChanged, activeRunId, stall }: {
  history: TicketHistory; settingsHref: string; onChanged: () => Promise<void>; activeRunId?: number | null; stall?: RunStall | null;
}) {
  const { project, ticket, current_block: block } = history;
  const [replyError, setReplyError] = useState("");
  const cancelRecord = pendingReplyRecord(history);
  const replyRecord = block?.can_reply && !block.reply_pending ? block.record_id : null;
  const actionRecord = cancelRecord ?? replyRecord;
  return (
    <>
      <div className="space-y-1 border-b border-border p-3">
        <div className="flex flex-wrap items-center gap-2 text-xs">
          {ticket.url ? <ExternalLink url={ticket.url} label={ticket.key} /> : <span>{ticket.key}</span>}
          <StageBadge stage={ticket.stage} />
        </div>
        <h2 className="wrap-anywhere text-sm font-bold text-text-main">{ticket.name}</h2>
      </div>
      {stall && (
        <div
          role="alert"
          data-testid="ticket-detail-stall-banner"
          className="flex flex-wrap items-start gap-2 border-b border-warning-200 bg-warning-50 px-3 py-2 text-xs text-warning-800"
        >
          <Badge status="warning" className="shrink-0 gap-1">
            <AlertTriangle className="h-3 w-3 shrink-0" aria-hidden />
            정체 의심 · {stall.reason}
          </Badge>
          {stall.detail && <span className="min-w-0 flex-1 break-words leading-5">{stall.detail}</span>}
        </div>
      )}
      {activeRunId != null && <LiveRunPanel key={activeRunId} runId={activeRunId} onDone={onChanged} />}
      <TicketTimeline history={history} settingsHref={settingsHref} />
      {replyError && <p role="alert" className="px-3 py-2 text-sm text-danger-700">{replyError}</p>}
      {actionRecord && (
        <TicketReply key={actionRecord} project={project} gid={ticket.gid} recordId={actionRecord}
          pending={cancelRecord !== null} onError={setReplyError} onChanged={onChanged} />
      )}
    </>
  );
}

function TicketHistoryView({ projectId, gid, settingsHref, onChanged, activeRunId, stall }: {
  projectId: string; gid: string; settingsHref: string; onChanged: () => Promise<void>; activeRunId?: number | null; stall?: RunStall | null;
}) {
  const queryClient = useQueryClient();
  const streamConnected = useStreamConnected();
  const query = useQuery<TicketHistory>({
    queryKey: queryKeys.ticketHistory(projectId, gid),
    queryFn: ({ signal }) => {
      const params = new URLSearchParams({ project: projectId, ticket: gid });
      return withTimeout((s) => getJson<TicketHistory>(`/api/tickets/history?${params}`, s), signal);
    },
    refetchInterval: streamPollingInterval(streamConnected, 15_000),
    refetchOnWindowFocus: true,
  });
  const error = query.error ? queryErrorMessage(query.error) : "";
  const notFound = error === "not found";
  const history = notFound ? null : (query.data ?? null);
  const reload = () => queryClient.invalidateQueries({ queryKey: queryKeys.ticketHistory(projectId, gid) });
  const afterReply = async () => {
    await Promise.all([
      reload(),
      invalidateDashboardQueries(queryClient, { projects: true, inbox: true }),
      onChanged(),
    ]);
  };

  return (
    <>
      {error && <div className="flex flex-wrap items-center gap-2 px-3 py-2 text-sm">
        <p role="alert" className="text-danger-700">{notFound ? "이 프로젝트에서 티켓을 찾을 수 없어요." : `작업 기록을 불러오지 못했어요. ${error}`}</p>
        <Button size="sm" variant="secondary" onClick={() => void reload()}>다시 시도</Button>
        {notFound && <a href={projectHref(projectId, "board")} className={linkClass}>프로젝트 보드 열기</a>}
      </div>}
      {history ? <TicketDetail history={history} settingsHref={settingsHref} onChanged={afterReply} activeRunId={activeRunId} stall={stall} />
        : !error && <p role="status" className="p-3 text-sm text-text-muted">작업 기록을 불러오는 중…</p>}
    </>
  );
}

export function BlockedTickets({ project, tickets, gid, settingsHref, onChanged, activeRunId, activeRunStall }: {
  project: Project; tickets: Ticket[]; gid: string; settingsHref: string; onChanged: () => Promise<void>; activeRunId?: number | null; activeRunStall?: RunStall | null;
}) {
  const backHref = tickets.length > 0 ? projectHref(project.id, "blocked") : projectHref(project.id, "board");
  const backLabel = tickets.length > 0 ? "막힘 목록" : "보드";
  const hideSidebar = Boolean(gid && tickets.length === 0 && activeRunId != null);
  return (
    <div className="flex min-h-0 flex-1 flex-col lg:flex-row">
      {!hideSidebar && (
        <nav aria-label="막힌 티켓 목록"
          className={cn("min-w-0 flex-col gap-1 overflow-y-auto border-border p-2 lg:w-[280px] lg:shrink-0 lg:border-r", gid ? "hidden lg:flex" : "flex")}>
          {tickets.length ? tickets.map((t) => (
            <a key={t.gid} href={blockedTicketHref(project.id, t.gid)} aria-current={t.gid === gid ? "page" : undefined}
              className={cn("block rounded-lg px-3 py-2 text-sm transition-colors", t.gid === gid ? "bg-primary-50 text-primary-700" : "text-text-main hover:bg-grey-50")}>
              <span className="flex flex-wrap items-center gap-2 text-xs text-text-muted">{t.key}<StageBadge stage={t.stage} /></span>
              <span className="mt-1 block wrap-anywhere font-medium">{t.name}</span>
            </a>
          )) : <p className="px-3 py-6 text-center text-sm text-text-muted">막힌 티켓이 없어요.</p>}
        </nav>
      )}
      {gid ? (
        <section className="flex min-h-0 min-w-0 flex-1 flex-col">
          <a href={backHref} className={cn("flex items-center gap-1 border-b border-border px-3 py-2 text-xs lg:hidden", linkClass)}>
            <ArrowLeft aria-hidden className="h-3.5 w-3.5" /> {backLabel}
          </a>
          <TicketHistoryView key={gid} projectId={project.id} gid={gid} settingsHref={settingsHref} onChanged={onChanged} activeRunId={activeRunId} stall={activeRunStall} />
        </section>
      ) : tickets.length > 0 && <p className="hidden flex-1 p-4 text-sm text-text-muted lg:block">티켓을 선택해 막힌 내용을 확인하세요.</p>}
    </div>
  );
}
