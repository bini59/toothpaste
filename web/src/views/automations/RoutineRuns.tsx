import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { RefreshCw } from "lucide-react";
import { fetchRoutineRuns, fetchRoutines } from "../../api";
import { routineHref, routineRunHref } from "../../app/navigation";
import { queryErrorMessage, queryKeys, withTimeout } from "../../app/query";
import { streamPollingInterval, useStreamConnected } from "../../app/stream";
import { Select } from "../../components/Select";
import { Table } from "../../components/Table";
import type { RoutineRunStatus } from "../../types";
import { Badge, Button, Card, cn } from "../../ui";
import { RUN_STATUS_INFO, TRIGGER_LABELS, formatDateTime, formatDuration } from "./format";

const PAGE_LIMIT = 50;

const STATUS_FILTERS: { key: "" | RoutineRunStatus; label: string }[] = [
  { key: "", label: "전체" },
  { key: "running", label: "실행 중" },
  { key: "completed", label: "완료" },
  { key: "failed", label: "실패" },
  { key: "timeout", label: "시간 초과" },
  { key: "stopped", label: "중지" },
];

export function RoutineRuns() {
  const streamConnected = useStreamConnected();
  const [routineId, setRoutineId] = useState("");
  const [status, setStatus] = useState<"" | RoutineRunStatus>("");
  const [offset, setOffset] = useState(0);

  const routinesQuery = useQuery({
    queryKey: queryKeys.routines(),
    queryFn: ({ signal }) => withTimeout((s) => fetchRoutines(undefined, s), signal),
    refetchInterval: streamPollingInterval(streamConnected, 30_000),
  });

  const runsQuery = useQuery({
    queryKey: queryKeys.routineRuns({ routine_id: routineId || undefined, status: status || undefined, limit: PAGE_LIMIT, offset }),
    queryFn: ({ signal }) => withTimeout(
      (s) => fetchRoutineRuns({ routine_id: routineId || undefined, status: status || undefined, limit: PAGE_LIMIT, offset }, s),
      signal,
    ),
    refetchInterval: streamPollingInterval(streamConnected, 15_000),
  });

  const routines = routinesQuery.data?.routines ?? [];
  const runs = runsQuery.data?.runs ?? [];
  const total = runsQuery.data?.total ?? 0;
  const error = runsQuery.error ? queryErrorMessage(runsQuery.error) : "";

  const handleRoutineChange = (next: string) => {
    setRoutineId(next);
    setOffset(0);
  };

  const handleStatusChange = (next: "" | RoutineRunStatus) => {
    setStatus(next);
    setOffset(0);
  };

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center gap-2">
        <Select
          aria-label="루틴 필터"
          size="sm"
          value={routineId}
          onChange={(e) => handleRoutineChange(e.target.value)}
          className="min-w-44"
        >
          <option value="">전체 루틴</option>
          {routines.map((r) => (
            <option key={r.id} value={r.id}>{r.name}</option>
          ))}
        </Select>

        <div className="flex flex-wrap items-center gap-1.5" role="group" aria-label="실행 상태 필터">
          {STATUS_FILTERS.map((f) => (
            <Button
              key={f.key || "all"}
              size="sm"
              variant={status === f.key ? "primary" : "secondary"}
              onClick={() => handleStatusChange(f.key)}
            >
              {f.label}
            </Button>
          ))}
        </div>

        <div className="ml-auto flex items-center gap-2">
          <span className="text-xs tabular-nums text-text-muted">총 {total}건</span>
          <Button size="sm" variant="secondary" onClick={() => void runsQuery.refetch()} disabled={runsQuery.isFetching}>
            <RefreshCw className={cn("h-3.5 w-3.5", runsQuery.isFetching && "animate-spin")} aria-hidden />
            새로고침
          </Button>
        </div>
      </div>

      {error && <p role="alert" className="text-sm text-danger-700">{error}</p>}

      {runsQuery.isLoading && !runsQuery.data ? (
        <p role="status" className="text-sm text-text-muted">실행 이력을 불러오는 중…</p>
      ) : runs.length === 0 ? (
        <Card className="space-y-3 p-8 text-center text-sm text-text-muted">
          <p>조건에 맞는 실행 기록이 없어요.</p>
          {offset > 0 && (
            <Button size="sm" variant="secondary" onClick={() => setOffset(0)}>
              첫 페이지로 이동
            </Button>
          )}
        </Card>
      ) : (
        <>
          <Table head={["루틴명", "트리거", "상태", "시작 시각", "소요 시간", "요약", "상세"]}>
            {runs.map((run) => {
              const st = RUN_STATUS_INFO[run.status] ?? RUN_STATUS_INFO.stopped;
              const summaryText = run.error || run.summary || "-";
              return (
                <tr key={run.id}>
                  <td className="max-w-xs">
                    <a href={routineHref(run.routine_id)} className="font-semibold text-text-main hover:text-primary hover:underline">
                      {run.routine_name || run.routine_id}
                    </a>
                    <div className="font-mono text-xs text-text-muted">#{run.id}</div>
                  </td>
                  <td className="whitespace-nowrap text-xs text-text-muted">{TRIGGER_LABELS[run.trigger] ?? run.trigger}</td>
                  <td className="whitespace-nowrap"><Badge status={st.status}>{st.label}</Badge></td>
                  <td className="whitespace-nowrap text-xs tabular-nums text-text-muted">{formatDateTime(run.started_at)}</td>
                  <td className="whitespace-nowrap text-xs tabular-nums text-text-muted">
                    {formatDuration(run.duration_s, run.started_at, run.status === "running")}
                  </td>
                  <td className="max-w-md truncate text-xs text-text-main" title={summaryText}>{summaryText}</td>
                  <td className="whitespace-nowrap">
                    <a href={routineRunHref(run.routine_id, run.id)} className="text-xs font-medium text-primary hover:underline">
                      상세 보기
                    </a>
                  </td>
                </tr>
              );
            })}
          </Table>

          {total > PAGE_LIMIT && (
            <div className="flex items-center justify-end gap-2">
              <Button
                size="sm"
                variant="secondary"
                disabled={offset <= 0}
                onClick={() => setOffset((v) => Math.max(0, v - PAGE_LIMIT))}
              >
                이전
              </Button>
              <span className="text-xs tabular-nums text-text-muted">
                {offset + 1}–{Math.min(offset + PAGE_LIMIT, total)} / {total}
              </span>
              <Button
                size="sm"
                variant="secondary"
                disabled={offset + PAGE_LIMIT >= total}
                onClick={() => setOffset((v) => v + PAGE_LIMIT)}
              >
                다음
              </Button>
            </div>
          )}
        </>
      )}
    </div>
  );
}
