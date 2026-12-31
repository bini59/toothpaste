import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { ArrowLeft, Pencil, Play, Sparkles, Trash2 } from "lucide-react";
import { deleteRoutine, fetchRoutineDetail, runRoutineNow, toggleRoutine, updateRoutine } from "../../api";
import { routineEditHref, routineRunHref } from "../../app/navigation";
import { invalidateRoutineQueries, queryErrorMessage, queryKeys, withTimeout } from "../../app/query";
import { streamPollingInterval, useStreamConnected } from "../../app/stream";
import { ConfirmButton } from "../../components/ConfirmButton";
import { Table } from "../../components/Table";
import type { Project } from "../../types";
import { Badge, Button, Card, cn } from "../../ui";
import { RoutineForm, type RoutineFormSubmitPayload } from "./RoutineForm";
import {
  NOTIFY_MODE_INFO, RUN_STATUS_INFO, TRIGGER_LABELS, formatDateTime, formatDuration,
  formatNextRun, formatSchedule, routineTargetLabel,
} from "./format";

export function RoutineDetail({ routineId, projects }: { routineId: string; projects: Project[] | null }) {
  const queryClient = useQueryClient();
  const streamConnected = useStreamConnected();
  const [editing, setEditing] = useState(false);
  const [busy, setBusy] = useState(false);
  const [actionError, setActionError] = useState("");
  const [saveError, setSaveError] = useState("");

  const query = useQuery({
    queryKey: queryKeys.routineDetail(routineId),
    queryFn: ({ signal }) => withTimeout((s) => fetchRoutineDetail(routineId, 20, s), signal),
    refetchInterval: (q) => (
      q.state.data?.routine.running ? 5_000 : streamPollingInterval(streamConnected, 30_000)
    ),
  });

  const routine = query.data?.routine;
  const runs = query.data?.runs ?? [];
  const loadError = query.error ? queryErrorMessage(query.error) : "";

  const handleToggle = async () => {
    if (!routine) return;
    setBusy(true);
    setActionError("");
    try {
      await toggleRoutine(routine.id, !routine.enabled);
      await invalidateRoutineQueries(queryClient);
    } catch (e) {
      setActionError(queryErrorMessage(e));
    } finally {
      setBusy(false);
    }
  };

  const handleRunNow = async () => {
    if (!routine) return;
    setBusy(true);
    setActionError("");
    try {
      await runRoutineNow(routine.id);
      await invalidateRoutineQueries(queryClient);
    } catch (e) {
      setActionError(queryErrorMessage(e));
    } finally {
      setBusy(false);
    }
  };

  const handleDelete = async () => {
    if (!routine) return;
    setBusy(true);
    setActionError("");
    try {
      await deleteRoutine(routine.id);
      location.hash = "#automations";
      queryClient.removeQueries({ queryKey: queryKeys.routineDetail(routine.id) });
      void invalidateRoutineQueries(queryClient);
    } catch (e) {
      setActionError(queryErrorMessage(e));
      setBusy(false);
    }
  };

  const handleUpdate = async (payload: RoutineFormSubmitPayload) => {
    if (!routine) return;
    setBusy(true);
    setSaveError("");
    try {
      await updateRoutine({ id: routine.id, ...payload });
      await invalidateRoutineQueries(queryClient);
      setEditing(false);
    } catch (e) {
      setSaveError(queryErrorMessage(e));
    } finally {
      setBusy(false);
    }
  };

  if (query.isLoading && !routine) {
    return <p role="status" className="text-sm text-text-muted">루틴 정보를 불러오는 중…</p>;
  }

  if (loadError || !routine) {
    return (
      <Card className="space-y-3 p-5">
        <p role="alert" className="text-sm text-danger-700">
          {loadError || "루틴을 찾지 못했어요."}
        </p>
        <a href="#automations" className="ui-button ui-button-sm ui-button-secondary">
          <ArrowLeft className="h-4 w-4" aria-hidden />
          내 자동화로 돌아가기
        </a>
      </Card>
    );
  }

  const notify = NOTIFY_MODE_INFO[routine.notify_mode] ?? NOTIFY_MODE_INFO.always;
  const agentText = routine.agent
    ? [routine.agent.tool, routine.agent.model, routine.agent.effort].filter(Boolean).join(" / ") || "기본 설정"
    : "전역 설정 따름";

  return (
    <div className="space-y-5">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="space-y-1.5">
          <a href="#automations" className="inline-flex items-center gap-1 text-xs font-medium text-text-muted hover:text-primary">
            <ArrowLeft className="h-3.5 w-3.5" aria-hidden />
            내 자동화 목록
          </a>
          <div className="flex flex-wrap items-center gap-2">
            <h2 className="text-lg font-bold text-text-main sm:text-xl">{routine.name}</h2>
            <Badge status={routine.enabled ? "success" : "draft"}>{routine.enabled ? "활성" : "꺼짐"}</Badge>
            {routine.running && <Badge status="info">실행 중</Badge>}
          </div>
          {routine.description && <p className="text-sm text-text-muted">{routine.description}</p>}
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <button
            type="button"
            role="switch"
            aria-checked={routine.enabled}
            aria-label="루틴 활성화 토글"
            disabled={busy}
            onClick={handleToggle}
            className={cn(
              "relative inline-flex h-6 w-11 shrink-0 cursor-pointer items-center rounded-full border border-transparent transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-primary-200 disabled:cursor-not-allowed disabled:opacity-50",
              routine.enabled ? "bg-primary" : "bg-grey-300",
            )}
          >
            <span
              className={cn(
                "pointer-events-none inline-block h-4 w-4 rounded-full bg-surface shadow-xs transition-transform",
                routine.enabled ? "translate-x-5" : "translate-x-1",
              )}
            />
          </button>
          <Button size="sm" variant="secondary" disabled={busy || routine.running} loading={busy} onClick={handleRunNow}>
            <Play className="h-3.5 w-3.5" aria-hidden />
            지금 실행
          </Button>
          <a href={routineEditHref(routine.id)} className="ui-button ui-button-sm ui-button-primary">
            <Sparkles className="h-3.5 w-3.5" aria-hidden />
            AI와 수정하기
          </a>
          <Button
            size="sm"
            variant={editing ? "primary" : "secondary"}
            disabled={busy}
            onClick={() => { setSaveError(""); setEditing((v) => !v); }}
          >
            <Pencil className="h-3.5 w-3.5" aria-hidden />
            {editing ? "편집 닫기" : "편집"}
          </Button>
          <ConfirmButton
            size="sm"
            variant="secondary"
            disabled={busy}
            message="이 자동화와 실행 이력을 모두 삭제할까요? 실행 중인 작업이 있으면 함께 중지됩니다."
            confirmLabel="삭제"
            onConfirm={handleDelete}
            className="text-danger-700"
          >
            <Trash2 className="h-3.5 w-3.5" aria-hidden />
            삭제
          </ConfirmButton>
        </div>
      </div>

      {actionError && <p role="alert" className="text-sm text-danger-700">{actionError}</p>}

      {editing ? (
        <RoutineForm
          key={routine.id}
          mode="edit"
          initial={routine}
          projects={projects}
          submitting={busy}
          error={saveError}
          submitLabel="변경사항 저장"
          onCancel={() => { setSaveError(""); setEditing(false); }}
          onSubmit={handleUpdate}
        />
      ) : (
        <div className="space-y-4">
          <Card className="p-4 sm:p-5">
            <h3 className="mb-3 text-sm font-bold text-text-main">설정 정보</h3>
            <dl className="grid grid-cols-1 gap-x-6 gap-y-3 text-sm sm:grid-cols-2 lg:grid-cols-3">
              <MetaField label="실행 스케줄" value={formatSchedule(routine.schedule_kind, routine.schedule_spec, routine.timezone)} />
              <MetaField label="타임존" value={routine.timezone} />
              <MetaField label="다음 실행" value={formatNextRun(routine.next_run_at, routine.enabled)} />
              <MetaField label="마지막 실행" value={formatDateTime(routine.last_run_at)} />
              <MetaField label="대상 프로젝트 · 레포" value={routineTargetLabel(routine, projects)} />
              <MetaField
                label="알림 정책"
                value={(
                  <div className="space-y-0.5">
                    <Badge status={notify.status}>{notify.label}</Badge>
                    <p className="text-xs text-text-muted">{notify.description}</p>
                  </div>
                )}
              />
              <MetaField label="실행 제한 시간" value={`${routine.timeout_min}분`} />
              <MetaField label="에이전트" value={agentText} />
              <MetaField label="루틴 ID" value={<span className="font-mono text-xs">{routine.id}</span>} />
            </dl>
          </Card>

          <Card className="p-4 sm:p-5">
            <h3 className="mb-2 text-sm font-bold text-text-main">실행 프롬프트</h3>
            <pre className="max-h-96 overflow-auto whitespace-pre-wrap break-words rounded-lg border border-border bg-grey-50 p-3 font-mono text-xs leading-relaxed text-text-main">
              {routine.prompt}
            </pre>
          </Card>
        </div>
      )}

      <section className="space-y-3">
        <div className="flex items-center justify-between gap-2">
          <h3 className="text-base font-bold text-text-main">최근 실행 이력</h3>
          <a href="#automations/runs" className="text-xs font-medium text-primary hover:underline">
            전체 실행 모니터링 →
          </a>
        </div>
        {runs.length === 0 ? (
          <Card className="flex flex-col items-center gap-3 p-6 text-center">
            <p className="text-sm text-text-muted">실행 이력이 없어요.</p>
            <Button size="sm" variant="secondary" disabled={busy || routine.running} loading={busy} onClick={handleRunNow}>
              <Play className="h-3.5 w-3.5" aria-hidden />
              지금 실행
            </Button>
          </Card>
        ) : (
          <Table head={["실행", "트리거", "상태", "시작 시각", "소요 시간", "요약", "상세"]}>
            {runs.map((run) => {
              const st = RUN_STATUS_INFO[run.status] ?? RUN_STATUS_INFO.stopped;
              const summaryText = run.error || run.summary || "-";
              return (
                <tr key={run.id}>
                  <td className="whitespace-nowrap font-mono text-xs text-text-main">#{run.id}</td>
                  <td className="whitespace-nowrap text-xs text-text-muted">{TRIGGER_LABELS[run.trigger] ?? run.trigger}</td>
                  <td className="whitespace-nowrap"><Badge status={st.status}>{st.label}</Badge></td>
                  <td className="whitespace-nowrap text-xs tabular-nums text-text-muted">{formatDateTime(run.started_at)}</td>
                  <td className="whitespace-nowrap text-xs tabular-nums text-text-muted">
                    {formatDuration(run.duration_s, run.started_at, run.status === "running")}
                  </td>
                  <td className="max-w-md truncate text-xs text-text-main" title={summaryText}>{summaryText}</td>
                  <td className="whitespace-nowrap">
                    <a href={routineRunHref(routine.id, run.id)} className="text-xs font-medium text-primary hover:underline">
                      상세 보기
                    </a>
                  </td>
                </tr>
              );
            })}
          </Table>
        )}
      </section>
    </div>
  );
}

function MetaField({ label, value }: { label: string; value: React.ReactNode }) {
  return (
    <div>
      <dt className="text-xs font-medium text-text-muted">{label}</dt>
      <dd className="mt-1 text-sm font-medium text-text-main">{value}</dd>
    </div>
  );
}
