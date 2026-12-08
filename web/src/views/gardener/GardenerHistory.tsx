import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { ExternalLink, FileText, RefreshCw, X } from "lucide-react";
import { fetchGardenerRunLog, fetchGardenerRuns } from "../../api";
import { gardenerHref } from "../../app/navigation";
import { queryErrorMessage, queryKeys, withTimeout } from "../../app/query";
import { streamPollingInterval, useStreamConnected } from "../../app/stream";
import { Select } from "../../components/Select";
import { Table } from "../../components/Table";
import { ago } from "../../lib";
import type { GardenerProposal, GardenerRun, GardenerRunStatus } from "../../types";
import { Badge, Button, Card, cn } from "../../ui";
import {
  GARDENER_RUN_STATUS_INFO,
  formatDateTime,
  formatDuration,
  formatTrigger,
} from "./format";

const RUN_STATUS_FILTERS: { value: "" | GardenerRunStatus; label: string }[] = [
  { value: "", label: "전체 상태" },
  { value: "running", label: "실행 중" },
  { value: "proposed", label: "제안 생성" },
  { value: "created", label: "티켓 발행" },
  { value: "noop", label: "반복 실수 없음" },
  { value: "skipped", label: "건너뜀" },
  { value: "failed", label: "실패" },
];

export function GardenerHistory({
  repos,
  repoFilter,
  onRepoFilterChange,
  proposals,
  initialRuns,
  onSelectProposal,
}: {
  repos: string[];
  repoFilter: string;
  onRepoFilterChange: (repo: string) => void;
  proposals: GardenerProposal[];
  initialRuns: GardenerRun[];
  onSelectProposal: (proposalId: number) => void;
}) {
  const streamConnected = useStreamConnected();
  const [statusFilter, setStatusFilter] = useState<"" | GardenerRunStatus>("");
  const [selectedRunId, setSelectedRunId] = useState<number | null>(null);

  const runsQuery = useQuery({
    queryKey: queryKeys.gardenerRuns({
      repo: repoFilter || undefined,
      status: statusFilter || undefined,
      limit: 50,
      offset: 0,
    }),
    queryFn: ({ signal }) => withTimeout(
      (s) => fetchGardenerRuns({ repo: repoFilter || undefined, status: statusFilter || undefined, limit: 50, offset: 0 }, s),
      signal,
    ),
    refetchInterval: (q) => {
      const hasRunning = (q.state.data?.runs ?? []).some((r) => r.status === "running");
      return hasRunning ? 3_000 : streamPollingInterval(streamConnected, 30_000);
    },
  });

  const logQuery = useQuery({
    queryKey: queryKeys.gardenerRunLog(selectedRunId ?? 0),
    enabled: selectedRunId !== null,
    queryFn: ({ signal }) => withTimeout((s) => fetchGardenerRunLog(selectedRunId!, undefined, s), signal),
    refetchInterval: (q) => (
      q.state.data?.run.status === "running" ? 3_000 : streamPollingInterval(streamConnected, 30_000)
    ),
  });

  const fallbackRuns = statusFilter === ""
    ? (repoFilter ? initialRuns.filter((r) => r.repo === repoFilter) : initialRuns)
    : [];
  const runs = runsQuery.data?.runs ?? fallbackRuns;
  const total = runsQuery.data?.total ?? runs.length;
  const proposalById = new Map<number, GardenerProposal>(proposals.map((p) => [p.id, p]));
  const ticketUrlByKey = new Map<string, string>();
  for (const p of proposals) {
    if (p.ticket_key && p.ticket_url) ticketUrlByKey.set(p.ticket_key, p.ticket_url);
  }
  const error = runsQuery.error ? queryErrorMessage(runsQuery.error) : "";

  return (
    <section className="space-y-3">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div>
          <h2 className="text-base font-bold text-text-main sm:text-lg">레포별 실행 기록</h2>
          <p className="text-xs text-text-muted">정기 및 수동 정원사 분석 결과와 실행 로그를 확인해요.</p>
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <Select
            aria-label="실행 기록 레포 필터"
            size="sm"
            value={repoFilter}
            onChange={(e) => onRepoFilterChange(e.target.value)}
            className="min-w-36"
          >
            <option value="">전체 레포</option>
            {repos.map((r) => (
              <option key={r} value={r}>{r}</option>
            ))}
          </Select>
          <Select
            aria-label="실행 결과 필터"
            size="sm"
            value={statusFilter}
            onChange={(e) => setStatusFilter(e.target.value as "" | GardenerRunStatus)}
          >
            {RUN_STATUS_FILTERS.map((opt) => (
              <option key={opt.value || "all"} value={opt.value}>{opt.label}</option>
            ))}
          </Select>
          <span className="text-xs tabular-nums text-text-muted">총 {total}건</span>
          <Button
            size="sm"
            variant="secondary"
            disabled={runsQuery.isFetching}
            onClick={() => void runsQuery.refetch()}
          >
            <RefreshCw className={cn("h-3.5 w-3.5", runsQuery.isFetching && "animate-spin")} aria-hidden />
            새로고침
          </Button>
        </div>
      </div>

      {error && <p role="alert" className="text-sm text-danger-700">{error}</p>}

      {runsQuery.isLoading && !runsQuery.data && runs.length === 0 ? (
        <p role="status" className="text-sm text-text-muted">실행 기록을 불러오는 중…</p>
      ) : runs.length === 0 ? (
        <Card className="p-6 text-center text-sm text-text-muted">
          조건에 맞는 정원사 실행 기록이 없어요.
        </Card>
      ) : (
        <Table head={["실행 시각", "레포", "트리거", "결과", "요약 · 메모", "연결", "로그"]}>
          {runs.map((run) => {
            const st = GARDENER_RUN_STATUS_INFO[run.status] ?? GARDENER_RUN_STATUS_INFO.noop;
            const logSelected = selectedRunId === run.id;
            return (
              <tr key={run.id}>
                <td className="whitespace-nowrap">
                  <div className="font-mono text-xs text-text-main" title={formatDateTime(run.started_at)}>
                    #{run.id} · {ago(run.started_at)}
                  </div>
                  <div className="text-xs tabular-nums text-text-muted">
                    {formatDuration(run.duration_s)}
                  </div>
                </td>
                <td className="whitespace-nowrap">
                  <a href={gardenerHref(run.repo)} className="font-mono text-xs font-semibold text-primary hover:underline">
                    {run.repo}
                  </a>
                </td>
                <td className="whitespace-nowrap">
                  <Badge status="draft">{formatTrigger(run.trigger)}</Badge>
                </td>
                <td className="whitespace-nowrap">
                  <Badge status={st.status}>{st.label}</Badge>
                </td>
                <td className="max-w-md space-y-1 text-xs">
                  <div className="font-medium text-text-main">{run.summary || "-"}</div>
                  {run.note && <div className="text-text-muted">{run.note}</div>}
                  {run.error && <div className="whitespace-pre-wrap break-words text-danger-700">{run.error}</div>}
                </td>
                <td className="text-xs">
                  <div className="flex flex-wrap items-center gap-1.5">
                    {run.tickets.map((tk) => {
                      const url = ticketUrlByKey.get(tk);
                      return url ? (
                        <a key={tk} href={url} target="_blank" rel="noreferrer" className="inline-flex items-center gap-0.5 font-mono font-semibold text-primary underline">
                          {tk}
                          <ExternalLink className="h-3 w-3" aria-hidden />
                        </a>
                      ) : (
                        <span key={tk} className="rounded border border-border bg-grey-50 px-1.5 py-0.5 font-mono text-text-main">
                          {tk}
                        </span>
                      );
                    })}
                    {run.proposal_ids.map((pid) => {
                      const prop = proposalById.get(pid);
                      return (
                        <button
                          key={pid}
                          type="button"
                          onClick={() => onSelectProposal(pid)}
                          className="rounded border border-border bg-grey-50 px-1.5 py-0.5 font-mono text-primary hover:bg-primary-50"
                          title={prop?.title || `제안 #${pid}`}
                        >
                          제안 #{pid}
                        </button>
                      );
                    })}
                    {run.tickets.length === 0 && run.proposal_ids.length === 0 && (
                      <span className="text-text-muted">-</span>
                    )}
                  </div>
                </td>
                <td className="whitespace-nowrap">
                  <Button
                    size="sm"
                    variant={logSelected ? "primary" : "secondary"}
                    onClick={() => setSelectedRunId(logSelected ? null : run.id)}
                  >
                    <FileText className="h-3.5 w-3.5" aria-hidden />
                    {logSelected ? "닫기" : "로그"}
                  </Button>
                </td>
              </tr>
            );
          })}
        </Table>
      )}

      {selectedRunId !== null && (
        <Card className="space-y-3 p-4">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex flex-wrap items-center gap-2">
              <h3 className="text-sm font-bold text-text-main">실행 #{selectedRunId} 로그</h3>
              {logQuery.data?.run && (
                <Badge status={(GARDENER_RUN_STATUS_INFO[logQuery.data.run.status] ?? GARDENER_RUN_STATUS_INFO.noop).status}>
                  {(GARDENER_RUN_STATUS_INFO[logQuery.data.run.status] ?? GARDENER_RUN_STATUS_INFO.noop).label}
                </Badge>
              )}
              {logQuery.data?.log_tail.truncated && <Badge status="warning">마지막 일부 표시</Badge>}
            </div>
            <div className="flex items-center gap-2">
              {logQuery.data?.log_tail.log_path && (
                <span className="max-w-md truncate font-mono text-xs text-text-muted" title={logQuery.data.log_tail.log_path}>
                  {logQuery.data.log_tail.log_path}
                </span>
              )}
              <Button size="sm" variant="secondary" disabled={logQuery.isFetching} onClick={() => void logQuery.refetch()}>
                <RefreshCw className={cn("h-3.5 w-3.5", logQuery.isFetching && "animate-spin")} aria-hidden />
                새로고침
              </Button>
              <Button size="sm" variant="secondary" aria-label="실행 로그 닫기" onClick={() => setSelectedRunId(null)}>
                <X className="h-3.5 w-3.5" aria-hidden />
                닫기
              </Button>
            </div>
          </div>

          {logQuery.isLoading && !logQuery.data ? (
            <p role="status" className="text-xs text-text-muted">실행 로그를 불러오는 중…</p>
          ) : logQuery.error ? (
            <p role="alert" className="text-xs text-danger-700">{queryErrorMessage(logQuery.error)}</p>
          ) : !logQuery.data?.log_tail.stdout && !logQuery.data?.log_tail.stderr ? (
            <p className="text-xs text-text-muted">기록된 실행 로그가 없어요.</p>
          ) : (
            <div className="space-y-3">
              {logQuery.data.log_tail.stdout && (
                <div>
                  <div className="mb-1 text-xs font-semibold text-text-muted">
                    stdout {logQuery.data.log_tail.stdout_truncated && "(일부 잘림)"}
                  </div>
                  <pre className="max-h-80 overflow-auto whitespace-pre-wrap break-all rounded-lg border border-border bg-grey-50 p-3 font-mono text-xs text-text-main">
                    {logQuery.data.log_tail.stdout}
                  </pre>
                </div>
              )}
              {logQuery.data.log_tail.stderr && (
                <div>
                  <div className="mb-1 text-xs font-semibold text-danger-700">
                    stderr {logQuery.data.log_tail.stderr_truncated && "(일부 잘림)"}
                  </div>
                  <pre className="max-h-60 overflow-auto whitespace-pre-wrap break-all rounded-lg border border-danger-200 bg-danger-50 p-3 font-mono text-xs text-danger-800">
                    {logQuery.data.log_tail.stderr}
                  </pre>
                </div>
              )}
            </div>
          )}
        </Card>
      )}
    </section>
  );
}
