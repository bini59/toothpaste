import { Bot, CheckCircle2, Loader2, RefreshCw, Terminal, Wrench, XCircle } from "lucide-react";
import {
  formatAgentLabel,
  formatElapsed,
  formatRelativeSeconds,
  useNowTick,
  useRunStream,
} from "../../app/runActivity";
import type { Status } from "../../lib";
import type { RunToolStatus } from "../../types";
import { Badge, Button } from "../../ui";
import { MessageBody } from "../chat/Messages";

const TOOL_META: Record<RunToolStatus, { badge: Status; label: string }> = {
  running: { badge: "info", label: "실행 중" },
  completed: { badge: "success", label: "완료" },
  failed: { badge: "danger", label: "실패" },
};

function ToolStatusIcon({ status }: { status: RunToolStatus }) {
  if (status === "running") return <Loader2 className="h-3.5 w-3.5 shrink-0 animate-spin text-info-600" />;
  if (status === "completed") return <CheckCircle2 className="h-3.5 w-3.5 shrink-0 text-success-600" />;
  return <XCircle className="h-3.5 w-3.5 shrink-0 text-danger-600" />;
}

export function LiveRunPanel({ runId, onDone }: { runId: number; onDone?: () => void }) {
  const { state, reconnect } = useRunStream(runId, onDone);
  const now = useNowTick(state.running);
  const runningTool = [...state.tools].reverse().find((t) => t.status === "running");
  const elapsed = formatElapsed(state.startedAt, now);
  const lastActivity = formatRelativeSeconds(state.lastEventAt, now);
  const agentLabel = formatAgentLabel(state.agent, state.model);
  const statusBadge: { status: Status; label: string } = state.running
    ? { status: "info", label: "실행 중" }
    : state.exitCode === 0 || state.state === "finished"
      ? { status: "success", label: "종료됨" }
      : { status: "danger", label: state.exitCode != null ? `종료 (코드 ${state.exitCode})` : "종료됨" };

  return (
    <section
      aria-label="실시간 에이전트 활동"
      className="space-y-2 border-b border-border bg-grey-50 p-3 text-sm"
    >
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex flex-wrap items-center gap-2 text-xs text-text-muted">
          <Bot className={state.running ? "h-4 w-4 shrink-0 animate-pulse text-primary" : "h-4 w-4 shrink-0 text-text-muted"} />
          <Badge status={statusBadge.status}>{statusBadge.label}</Badge>
          <span className="font-semibold text-text-main">{agentLabel}</span>
          {elapsed && <span>· {elapsed}</span>}
          <span>· 최근 활동 {lastActivity}</span>
          <span>· {state.totalToolCalls} tool calls</span>
        </div>
        {state.connection === "reconnecting" && (
          <Button size="sm" variant="secondary" type="button" onClick={reconnect}>
            <RefreshCw className="h-3.5 w-3.5" /> 다시 연결
          </Button>
        )}
      </div>

      {state.connection === "reconnecting" && (
        <p role="status" className="rounded-md border border-warning-200 bg-warning-50 px-2.5 py-1.5 text-xs text-warning-800">
          실시간 스트림 연결이 끊겨 재연결 중이에요.
        </p>
      )}

      {state.running && (
        <p className="text-xs text-text-muted">
          {state.phase === "error"
            ? state.phaseDetail || "실행 중 오류가 발생했어요."
            : runningTool
              ? `도구 실행 중: ${runningTool.name}${runningTool.summary ? ` — ${runningTool.summary}` : ""}`
              : state.phase === "thinking"
                ? state.phaseDetail || "생각하는 중…"
                : "에이전트 응답을 기다리는 중…"}
        </p>
      )}

      {state.tools.length > 0 && (
        <details open className="rounded-md border border-border bg-surface px-2.5 py-2">
          <summary className="flex cursor-pointer flex-wrap items-center gap-1.5 text-xs font-medium text-text-main">
            <Wrench className="h-3.5 w-3.5 shrink-0 text-text-muted" />
            <span>도구 호출 타임라인 ({state.totalToolCalls})</span>
          </summary>
          <ul className="mt-2 max-h-56 space-y-1.5 overflow-y-auto">
            {state.tools.map((tool) => {
              const meta = TOOL_META[tool.status];
              return (
                <li
                  key={tool.id}
                  className="flex items-center gap-2 rounded border border-border bg-grey-50 px-2 py-1 text-xs"
                >
                  <ToolStatusIcon status={tool.status} />
                  <Badge status={meta.badge} className="shrink-0 px-1.5 py-0 text-[11px]">
                    {meta.label}
                  </Badge>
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

      {state.text && (
        <div className="max-h-64 overflow-y-auto rounded-md border border-border bg-surface p-2.5 text-xs text-text-main">
          <MessageBody text={state.text} />
        </div>
      )}

      {state.log && (
        <details className="rounded-md border border-border bg-surface px-2.5 py-2">
          <summary className="flex cursor-pointer items-center gap-1.5 text-xs font-medium text-text-muted">
            <Terminal className="h-3.5 w-3.5 shrink-0" />
            <span>stderr / 로그</span>
          </summary>
          <pre className="mt-2 max-h-48 overflow-auto whitespace-pre-wrap break-all font-mono text-[11px] text-text-muted">
            {state.log}
          </pre>
        </details>
      )}
    </section>
  );
}
