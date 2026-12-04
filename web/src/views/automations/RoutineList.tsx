import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Play, Plus, Timer } from "lucide-react";
import { fetchRoutines, runRoutineNow, toggleRoutine } from "../../api";
import { routineHref, routineRunHref } from "../../app/navigation";
import { invalidateRoutineQueries, queryErrorMessage, queryKeys, withTimeout } from "../../app/query";
import { streamPollingInterval, useStreamConnected } from "../../app/stream";
import { ago } from "../../lib";
import type { Project, Routine } from "../../types";
import { Badge, Button, Card, cn } from "../../ui";
import {
  NOTIFY_MODE_INFO, RUN_STATUS_INFO, formatNextRun, formatSchedule, routineTargetLabel,
} from "./format";

export function RoutineList({ projects }: { projects: Project[] | null }) {
  const queryClient = useQueryClient();
  const streamConnected = useStreamConnected();
  const [busyMap, setBusyMap] = useState<Record<string, "toggle" | "run">>({});
  const [actionError, setActionError] = useState("");

  const query = useQuery({
    queryKey: queryKeys.routines(),
    queryFn: ({ signal }) => withTimeout((s) => fetchRoutines(undefined, s), signal),
    refetchInterval: streamPollingInterval(streamConnected, 15_000),
  });

  const routines = query.data?.routines ?? [];
  const stats = query.data?.stats;
  const error = actionError || (query.error ? queryErrorMessage(query.error) : "");

  const setRowBusy = (id: string, kind: "toggle" | "run" | null) => {
    setBusyMap((cur) => {
      if (kind === null) {
        const next = { ...cur };
        delete next[id];
        return next;
      }
      return { ...cur, [id]: kind };
    });
  };

  const handleToggle = async (r: Routine) => {
    setRowBusy(r.id, "toggle");
    setActionError("");
    try {
      await toggleRoutine(r.id, !r.enabled);
      await invalidateRoutineQueries(queryClient);
    } catch (e) {
      setActionError(queryErrorMessage(e));
    } finally {
      setRowBusy(r.id, null);
    }
  };

  const handleRunNow = async (r: Routine) => {
    setRowBusy(r.id, "run");
    setActionError("");
    try {
      await runRoutineNow(r.id);
      await invalidateRoutineQueries(queryClient);
    } catch (e) {
      setActionError(queryErrorMessage(e));
    } finally {
      setRowBusy(r.id, null);
    }
  };

  return (
    <div className="space-y-5">
      <div className="grid grid-cols-2 gap-3 lg:grid-cols-4">
        <SummaryCard label="전체 루틴" value={stats?.total ?? "-"} />
        <SummaryCard label="활성" value={stats?.enabled ?? "-"} tone="text-primary" />
        <SummaryCard label="실행 중" value={stats?.running ?? "-"} tone="text-info-700" />
        <SummaryCard
          label="최근 24시간 실패"
          value={stats?.recent_24h_failed ?? "-"}
          sub={stats ? `완료 ${stats.recent_24h_completed}건` : undefined}
          tone={stats && stats.recent_24h_failed > 0 ? "text-danger-700" : "text-text-main"}
        />
      </div>

      {error && <p role="alert" className="text-sm text-danger-700">{error}</p>}

      {query.isLoading && !query.data ? (
        <p role="status" className="text-sm text-text-muted">자동화 목록을 불러오는 중…</p>
      ) : routines.length === 0 ? (
        <Card className="p-8 text-center">
          <div className="mx-auto flex max-w-md flex-col items-center gap-3">
            <div className="flex h-11 w-11 items-center justify-center rounded-full bg-primary-50 text-primary">
              <Timer className="h-5 w-5" aria-hidden />
            </div>
            <h2 className="text-base font-bold text-text-main">등록된 자동화가 아직 없어요</h2>
            <p className="text-sm text-text-muted">
              정해진 주기마다 PR 점검, 이슈 요약, 테스트 확인을 수행하는 사용자 정의 자동화를 만들어 보세요.
            </p>
            <a href="#automations/new" className="ui-button ui-button-md ui-button-primary mt-1">
              <Plus className="h-4 w-4" aria-hidden />
              새 자동화 만들기
            </a>
          </div>
        </Card>
      ) : (
        <div className="space-y-3">
          {routines.map((r) => {
            const notify = NOTIFY_MODE_INFO[r.notify_mode] ?? NOTIFY_MODE_INFO.always;
            const lastStatusKey = r.running ? "running" : r.last_run?.status ?? r.last_status;
            const lastStatus = lastStatusKey ? RUN_STATUS_INFO[lastStatusKey] : null;
            const busyKind = busyMap[r.id];
            const busy = Boolean(busyKind);
            return (
              <Card key={r.id} className="p-4">
                <div className="flex flex-col gap-3 sm:flex-row sm:items-start sm:justify-between">
                  <div className="min-w-0 flex-1 space-y-2">
                    <div className="flex flex-wrap items-center gap-2">
                      <a href={routineHref(r.id)} className="text-base font-bold text-text-main hover:text-primary hover:underline">
                        {r.name}
                      </a>
                      <Badge status={r.enabled ? "success" : "draft"}>{r.enabled ? "활성" : "꺼짐"}</Badge>
                      <Badge status={notify.status}>{notify.label}</Badge>
                      {r.running && <Badge status="info">실행 중</Badge>}
                    </div>
                    {r.description && <p className="text-sm text-text-muted">{r.description}</p>}
                    <div className="flex flex-wrap items-center gap-x-4 gap-y-1 text-xs text-text-muted">
                      <span>주기: <strong className="font-medium text-text-main">{formatSchedule(r.schedule_kind, r.schedule_spec, r.timezone)}</strong></span>
                      <span>대상: <strong className="font-medium text-text-main">{routineTargetLabel(r, projects)}</strong></span>
                      <span>다음 실행: <strong className="font-medium text-text-main">{formatNextRun(r.next_run_at, r.enabled)}</strong></span>
                    </div>
                    <div className="flex flex-wrap items-center gap-2 text-xs text-text-muted">
                      <span>마지막 실행:</span>
                      {lastStatus ? (
                        <>
                          <Badge status={lastStatus.status}>{lastStatus.label}</Badge>
                          <span>{ago(r.last_run?.started_at ?? r.last_run_at)}</span>
                          {r.last_run && (
                            <a href={routineRunHref(r.id, r.last_run.id)} className="text-primary hover:underline">
                              결과 #{r.last_run.id}
                            </a>
                          )}
                        </>
                      ) : (
                        <span>이력 없음</span>
                      )}
                    </div>
                  </div>

                  <div className="flex shrink-0 flex-wrap items-center gap-2">
                    <button
                      type="button"
                      role="switch"
                      aria-checked={r.enabled}
                      aria-label={`${r.name} 활성화 토글`}
                      disabled={busy}
                      onClick={() => handleToggle(r)}
                      className={cn(
                        "relative inline-flex h-6 w-11 shrink-0 cursor-pointer items-center rounded-full border border-transparent transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-primary-200 disabled:cursor-not-allowed disabled:opacity-50",
                        r.enabled ? "bg-primary" : "bg-grey-300",
                      )}
                    >
                      <span
                        className={cn(
                          "pointer-events-none inline-block h-4 w-4 rounded-full bg-surface shadow-xs transition-transform",
                          r.enabled ? "translate-x-5" : "translate-x-1",
                        )}
                      />
                    </button>
                    <Button
                      size="sm"
                      variant="secondary"
                      disabled={busy || r.running}
                      loading={busyKind === "run"}
                      onClick={() => handleRunNow(r)}
                    >
                      <Play className="h-3.5 w-3.5" aria-hidden />
                      지금 실행
                    </Button>
                    <a href={routineHref(r.id)} className="ui-button ui-button-sm ui-button-secondary">
                      상세
                    </a>
                  </div>
                </div>
              </Card>
            );
          })}
        </div>
      )}
    </div>
  );
}

function SummaryCard({
  label,
  value,
  sub,
  tone = "text-text-main",
}: {
  label: string;
  value: number | string;
  sub?: string;
  tone?: string;
}) {
  return (
    <Card className="p-4">
      <div className="text-xs font-medium text-text-muted">{label}</div>
      <div className={cn("mt-1 text-2xl font-bold tabular-nums", tone)}>{value}</div>
      {sub && <div className="mt-0.5 text-xs text-text-muted">{sub}</div>}
    </Card>
  );
}
