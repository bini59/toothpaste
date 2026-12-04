import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { ArrowLeft, ChevronDown, ChevronRight, RefreshCw, Square } from "lucide-react";
import Markdown from "react-markdown";
import remarkGfm from "remark-gfm";
import { fetchRoutineRunDetail, stopRoutineRun } from "../../api";
import { routineHref } from "../../app/navigation";
import { invalidateRoutineQueries, queryErrorMessage, queryKeys, withTimeout } from "../../app/query";
import { streamPollingInterval, useStreamConnected } from "../../app/stream";
import { md } from "../../components/markdown";
import { Badge, Button, Card, cn } from "../../ui";
import {
  NOTIFY_MODE_INFO, RUN_STATUS_INFO, TRIGGER_LABELS, formatDateTime, formatDuration, formatTokens,
} from "./format";

export function RoutineRunDetail({
  routineId,
  runId,
  rawRunId,
}: {
  routineId: string;
  runId: number | null;
  rawRunId: string;
}) {
  const queryClient = useQueryClient();
  const streamConnected = useStreamConnected();
  const [logOpen, setLogOpen] = useState(false);
  const [stopping, setStopping] = useState(false);
  const [actionError, setActionError] = useState("");

  const query = useQuery({
    queryKey: queryKeys.routineRunDetail(runId ?? 0),
    enabled: runId !== null,
    queryFn: ({ signal }) => withTimeout((s) => fetchRoutineRunDetail(runId!, undefined, s), signal),
    refetchInterval: (q) => (
      q.state.data?.run.status === "running" ? 3_000 : streamPollingInterval(streamConnected, 30_000)
    ),
  });

  if (runId === null) {
    return (
      <Card className="space-y-3 p-5">
        <p role="alert" className="text-sm text-danger-700">잘못된 실행 ID예요: {rawRunId}</p>
        <div className="flex flex-wrap gap-2">
          <a href="#automations/runs" className="ui-button ui-button-sm ui-button-secondary">실행 모니터링</a>
          <a href={routineHref(routineId)} className="ui-button ui-button-sm ui-button-secondary">루틴 상세</a>
        </div>
      </Card>
    );
  }

  const data = query.data;
  const loadError = query.error ? queryErrorMessage(query.error) : "";

  if (query.isLoading && !data) {
    return <p role="status" className="text-sm text-text-muted">실행 결과를 불러오는 중…</p>;
  }

  if (loadError || !data) {
    return (
      <Card className="space-y-3 p-5">
        <p role="alert" className="text-sm text-danger-700">{loadError || "실행 기록을 찾지 못했어요."}</p>
        <div className="flex flex-wrap gap-2">
          <a href={routineHref(routineId)} className="ui-button ui-button-sm ui-button-secondary">루틴 상세</a>
          <a href="#automations/runs" className="ui-button ui-button-sm ui-button-secondary">실행 모니터링</a>
        </div>
      </Card>
    );
  }

  const { run, routine, log_tail: logTail } = data;
  const st = RUN_STATUS_INFO[run.status] ?? RUN_STATUS_INFO.stopped;
  const running = run.status === "running";
  const notifyInfo = NOTIFY_MODE_INFO[routine.notify_mode] ?? NOTIFY_MODE_INFO.always;
  const notifyStatusText = running
    ? `대기 중 (${notifyInfo.label})`
    : run.notify_skipped
      ? `생략됨 (${notifyInfo.label})`
      : `발송됨 (${notifyInfo.label})`;

  const totalTokens = run.tokens?.total ?? null;
  const tokenBreakdown = [
    run.tokens?.input != null ? `입력 ${formatTokens(run.tokens.input)}` : null,
    run.tokens?.cache_read_input != null ? `캐시 읽기 ${formatTokens(run.tokens.cache_read_input)}` : null,
    run.tokens?.cache_creation_input != null ? `캐시 생성 ${formatTokens(run.tokens.cache_creation_input)}` : null,
    run.tokens?.output != null ? `출력 ${formatTokens(run.tokens.output)}` : null,
  ].filter(Boolean).join(" · ");

  const handleStop = async () => {
    setStopping(true);
    setActionError("");
    try {
      await stopRoutineRun(run.id);
      await invalidateRoutineQueries(queryClient);
    } catch (e) {
      setActionError(queryErrorMessage(e));
    } finally {
      setStopping(false);
    }
  };

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="space-y-1">
          <div className="flex flex-wrap items-center gap-3 text-xs text-text-muted">
            <a href={routineHref(routine.id)} className="inline-flex items-center gap-1 font-medium hover:text-primary">
              <ArrowLeft className="h-3.5 w-3.5" aria-hidden />
              {routine.name}
            </a>
            <span>·</span>
            <a href="#automations/runs" className="hover:text-primary">실행 모니터링</a>
          </div>
          <div className="flex flex-wrap items-center gap-2">
            <h2 className="text-lg font-bold text-text-main sm:text-xl">실행 #{run.id}</h2>
            <Badge status={st.status}>{st.label}</Badge>
            <Badge>{TRIGGER_LABELS[run.trigger] ?? run.trigger}</Badge>
          </div>
          {run.summary && <p className="text-sm text-text-muted">{run.summary}</p>}
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <Button size="sm" variant="secondary" onClick={() => void query.refetch()} disabled={query.isFetching}>
            <RefreshCw className={cn("h-3.5 w-3.5", query.isFetching && "animate-spin")} aria-hidden />
            새로고침
          </Button>
          {running && (
            <Button size="sm" variant="secondary" loading={stopping} onClick={handleStop} className="text-danger-700">
              <Square className="h-3.5 w-3.5" aria-hidden />
              중지
            </Button>
          )}
        </div>
      </div>

      {actionError && <p role="alert" className="text-sm text-danger-700">{actionError}</p>}

      <Card className="p-4 sm:p-5">
        <dl className="grid grid-cols-1 gap-x-6 gap-y-3 text-sm sm:grid-cols-2 lg:grid-cols-3">
          <MetaItem label="시작 시각" value={formatDateTime(run.started_at)} />
          <MetaItem label="종료 시각" value={running ? "진행 중" : formatDateTime(run.finished_at)} />
          <MetaItem label="소요 시간" value={formatDuration(run.duration_s, run.started_at, running)} />
          <MetaItem label="종료 코드" value={run.exit_code == null ? "-" : String(run.exit_code)} />
          <MetaItem
            label="토큰 사용량"
            value={totalTokens == null ? "-" : (
              <div>
                <div className="tabular-nums">{formatTokens(totalTokens)}</div>
                {tokenBreakdown && <div className="text-xs font-normal text-text-muted">{tokenBreakdown}</div>}
              </div>
            )}
          />
          <MetaItem label="알림" value={notifyStatusText} />
        </dl>
      </Card>

      {run.error && (
        <Card className="border-danger-200 bg-danger-50 p-4 text-sm text-danger-800">
          <div className="mb-1 text-xs font-bold">오류</div>
          <pre className="whitespace-pre-wrap break-words font-mono text-xs">{run.error}</pre>
        </Card>
      )}

      <Card className="p-4 sm:p-5">
        <div className="mb-3 flex items-center justify-between gap-2">
          <h3 className="text-sm font-bold text-text-main">에이전트 출력</h3>
          {running && <span className="text-xs text-text-muted">3초마다 자동 갱신 중…</span>}
        </div>
        {run.output ? (
          <div data-md className="break-words text-sm text-text-main [&>:first-child]:mt-0">
            <Markdown remarkPlugins={[remarkGfm]} components={md}>{run.output}</Markdown>
          </div>
        ) : (
          <p className="text-sm text-text-muted">
            {running ? "에이전트가 작업 중이에요. 완료되면 최종 출력이 여기에 표시됩니다." : "저장된 출력이 없어요."}
          </p>
        )}
      </Card>

      <Card className="overflow-hidden">
        <button
          type="button"
          aria-expanded={logOpen}
          onClick={() => setLogOpen((v) => !v)}
          className="flex w-full cursor-pointer items-center justify-between gap-2 bg-grey-50 px-4 py-3 text-left text-sm font-semibold text-text-main transition-colors hover:bg-grey-100"
        >
          <span className="flex items-center gap-2">
            {logOpen ? <ChevronDown className="h-4 w-4 text-text-muted" aria-hidden /> : <ChevronRight className="h-4 w-4 text-text-muted" aria-hidden />}
            원본 실행 로그
            {logTail.truncated && <Badge status="warning">마지막 64KB 표시</Badge>}
          </span>
          {logTail.log_path && (
            <span className="truncate font-mono text-xs font-normal text-text-muted">{logTail.log_path}</span>
          )}
        </button>

        {logOpen && (
          <div className="space-y-4 border-t border-border p-4">
            {!logTail.stdout && !logTail.stderr ? (
              <p className="text-sm text-text-muted">기록된 원본 로그가 없어요.</p>
            ) : (
              <>
                {logTail.stdout && (
                  <div>
                    <div className="mb-1 text-xs font-semibold text-text-muted">
                      stdout {logTail.stdout_truncated && "(일부 잘림)"}
                    </div>
                    <pre className="max-h-96 overflow-auto whitespace-pre-wrap break-all rounded-lg border border-border bg-grey-50 p-3 font-mono text-xs text-text-main">
                      {logTail.stdout}
                    </pre>
                  </div>
                )}
                {logTail.stderr && (
                  <div>
                    <div className="mb-1 text-xs font-semibold text-text-muted">
                      stderr {logTail.stderr_truncated && "(일부 잘림)"}
                    </div>
                    <pre className="max-h-96 overflow-auto whitespace-pre-wrap break-all rounded-lg border border-border bg-grey-50 p-3 font-mono text-xs text-text-main">
                      {logTail.stderr}
                    </pre>
                  </div>
                )}
              </>
            )}
          </div>
        )}
      </Card>
    </div>
  );
}

function MetaItem({ label, value }: { label: string; value: React.ReactNode }) {
  return (
    <div>
      <dt className="text-xs font-medium text-text-muted">{label}</dt>
      <dd className="mt-1 text-sm font-medium text-text-main">{value}</dd>
    </div>
  );
}
