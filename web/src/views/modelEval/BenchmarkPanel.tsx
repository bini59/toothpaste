import { ChevronDown, ChevronRight, Play, Square } from "lucide-react";
import { Fragment, useState } from "react";
import { Select } from "../../components/Select";
import type {
  BenchmarkCaseEntry,
  BenchmarkCaseResultCell,
  BenchmarkRun,
  BenchmarkRunStatus,
  BenchmarkSuite,
} from "../../types";
import { Badge, Button, Card, cn } from "../../ui";
import type { Status } from "../../lib";
import {
  MAX_BENCHMARK_CANDIDATES,
  benchmarkProgressPct,
  formatCandidateLabel,
  formatDuration,
  formatScore,
  formatTokens,
  isRunActive,
  seriesStyleAt,
} from "./helpers";

const RUN_STATUS_META: Record<BenchmarkRunStatus, [string, Status]> = {
  running: ["실행 중", "info"],
  done: ["완료", "success"],
  stopped: ["중지됨", "warning"],
  failed: ["실패", "danger"],
};

function formatRunOption(run: BenchmarkRun): string {
  const [statusLabel] = RUN_STATUS_META[run.status] ?? [run.status, "draft"];
  const score = run.best_score !== undefined && run.best_score !== null
    ? `최고 ${formatScore(run.best_score)}`
    : "집계 전";
  const suites = run.suites.join(", ");
  const date = run.started_at.slice(0, 16).replace("T", " ");
  return `#${run.id} · ${statusLabel} (${run.completed_tasks}/${run.total_tasks}) · ${score} · ${suites} · ${date}`;
}

export function BenchmarkControlPanel({
  suites,
  selectedSuites,
  onToggleSuite,
  onSelectAllSuites,
  selectedCandidateCount,
  unavailableCandidateCount = 0,
  runs,
  activeRunId,
  activeRun,
  onSelectRun,
  onStart,
  onStop,
  starting,
  stopping,
  actionError,
}: {
  suites: readonly BenchmarkSuite[];
  selectedSuites: ReadonlySet<string>;
  onToggleSuite: (suiteId: string) => void;
  onSelectAllSuites: () => void;
  selectedCandidateCount: number;
  unavailableCandidateCount?: number;
  runs: readonly BenchmarkRun[];
  activeRunId: number | null;
  activeRun: BenchmarkRun | null;
  onSelectRun: (runId: number) => void;
  onStart: () => void;
  onStop: () => void;
  starting: boolean;
  stopping: boolean;
  actionError: string | null;
}) {
  const running = activeRun ? isRunActive(activeRun.status) : false;
  const pct = benchmarkProgressPct(activeRun);
  const selectedCaseCount = suites
    .filter((s) => selectedSuites.has(s.id))
    .reduce((sum, s) => sum + s.case_count, 0);
  const estimatedTasks = selectedCaseCount * selectedCandidateCount;
  const exceedsMaxCandidates = selectedCandidateCount > MAX_BENCHMARK_CANDIDATES;

  const canStart = selectedSuites.size > 0 && selectedCandidateCount > 0 && !exceedsMaxCandidates && !starting;

  return (
    <Card className="space-y-4 p-4">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div>
          <h2 className="text-sm font-semibold text-text-main">골든셋 스위트 및 실행 제어</h2>
          <p className="mt-0.5 text-xs text-text-muted">
            실행할 스위트와 위 후보 모델을 고른 뒤 벤치마크를 시작하세요. (예상 작업: {estimatedTasks}건)
          </p>
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <Button
            size="sm"
            onClick={onStart}
            disabled={!canStart}
            loading={starting}
          >
            <Play className="h-3.5 w-3.5" aria-hidden />
            선택 모델 벤치마크 실행
          </Button>
          <Button
            size="sm"
            variant="secondary"
            disabled={!running || stopping}
            loading={stopping}
            onClick={onStop}
          >
            <Square className="h-3.5 w-3.5" aria-hidden />
            중지
          </Button>
        </div>
      </div>

      {/* Suite multi-select */}
      <div className="space-y-2">
        <div className="flex items-center justify-between gap-2">
          <span className="text-xs font-semibold text-text-muted">골든셋 스위트</span>
          <button
            type="button"
            onClick={onSelectAllSuites}
            className="cursor-pointer text-xs font-medium text-primary hover:underline"
          >
            전체 선택
          </button>
        </div>
        {suites.length === 0 ? (
          <p className="text-xs text-text-muted">등록된 골든셋 스위트가 없어요.</p>
        ) : (
          <div className="grid grid-cols-1 gap-2 sm:grid-cols-2 lg:grid-cols-3">
            {suites.map((suite) => {
              const checked = selectedSuites.has(suite.id);
              const verdictSummary = Object.entries(suite.verdict_counts)
                .map(([k, v]) => `${k} ${v}`)
                .join(" · ");
              return (
                <button
                  key={suite.id}
                  type="button"
                  aria-pressed={checked}
                  onClick={() => onToggleSuite(suite.id)}
                  className={cn(
                    "flex cursor-pointer flex-col gap-1 rounded-lg border p-3 text-left transition-colors outline-none focus-visible:ring-2 focus-visible:ring-primary-200",
                    checked
                      ? "border-primary-400 bg-primary-50"
                      : "border-border bg-surface hover:border-grey-300 hover:bg-grey-50",
                  )}
                >
                  <div className="flex items-center justify-between gap-2">
                    <span className="text-sm font-semibold text-text-main">{suite.label}</span>
                    <Badge status={checked ? "info" : "draft"} className="tabular-nums">
                      {suite.case_count}건
                    </Badge>
                  </div>
                  {suite.description && (
                    <span className="line-clamp-2 text-xs text-text-muted">{suite.description}</span>
                  )}
                  {verdictSummary && (
                    <span className="text-[11px] font-medium text-text-muted">{verdictSummary}</span>
                  )}
                </button>
              );
            })}
          </div>
        )}
      </div>

      {/* Recent runs selector + Progress bar */}
      <div className="flex flex-col gap-3 border-t border-border pt-3">
        <div className="flex flex-col gap-2 sm:flex-row sm:items-center sm:justify-between">
          <label htmlFor="model-eval-run-select" className="shrink-0 text-xs font-semibold text-text-muted">
            최근 실행 이력
          </label>
          <Select
            id="model-eval-run-select"
            size="sm"
            className="w-full sm:max-w-xl"
            value={activeRunId ?? ""}
            disabled={runs.length === 0}
            onChange={(e) => {
              const id = Number(e.target.value);
              if (Number.isFinite(id) && id > 0) onSelectRun(id);
            }}
          >
            {runs.length === 0 ? (
              <option value="">실행 이력이 아직 없어요</option>
            ) : (
              runs.map((r) => (
                <option key={r.id} value={r.id}>
                  {formatRunOption(r)}
                </option>
              ))
            )}
          </Select>
        </div>

        {activeRun && (
          <div className="space-y-1.5 rounded-lg border border-border bg-grey-50 p-3">
            <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
              <div className="flex flex-wrap items-center gap-2">
                <span className="font-semibold text-text-main">실행 #{activeRun.id}</span>
                <Badge status={RUN_STATUS_META[activeRun.status]?.[1] ?? "draft"}>
                  {RUN_STATUS_META[activeRun.status]?.[0] ?? activeRun.status}
                </Badge>
                <span className="text-text-muted">스위트: {activeRun.suites.join(", ")}</span>
              </div>
              <span className="tabular-nums font-medium text-text-main">
                {activeRun.completed_tasks} / {activeRun.total_tasks} ({pct}%)
              </span>
            </div>
            <div
              role="progressbar"
              aria-valuenow={pct}
              aria-valuemin={0}
              aria-valuemax={100}
              aria-label="벤치마크 진행률"
              className="h-2 w-full overflow-hidden rounded-full bg-grey-200"
            >
              <div
                className={cn(
                  "h-full transition-[width] duration-300",
                  activeRun.status === "failed"
                    ? "bg-danger-500"
                    : activeRun.status === "stopped"
                      ? "bg-warning-500"
                      : activeRun.status === "done"
                        ? "bg-success-500"
                        : "bg-primary",
                )}
                style={{ width: `${pct}%` }}
              />
            </div>
            {activeRun.error && (
              <p role="alert" className="text-xs font-medium text-danger-700">
                실행 오류: {activeRun.error}
              </p>
            )}
          </div>
        )}

        {exceedsMaxCandidates && (
          <p role="alert" className="text-xs font-medium text-warning-700">
            후보 모델은 한 번에 최대 {MAX_BENCHMARK_CANDIDATES}개까지 실행할 수 있어요. (현재 {selectedCandidateCount}개 선택)
          </p>
        )}

        {!exceedsMaxCandidates && unavailableCandidateCount > 0 && (
          <p className="text-xs text-warning-700">
            미설치 CLI 후보 {unavailableCandidateCount}개가 포함되어 있어요. 실행 시 해당 케이스가 오류로 기록될 수 있어요.
          </p>
        )}

        {actionError && (
          <p role="alert" className="text-xs font-medium text-danger-700">
            {actionError}
          </p>
        )}
      </div>
    </Card>
  );
}

function cellBadge(cell: BenchmarkCaseResultCell | undefined): { label: string; status: Status } {
  if (!cell) return { label: "대기", status: "draft" };
  if (cell.error) return { label: "ERROR", status: "danger" };
  return cell.passed ? { label: "PASS", status: "success" } : { label: "FAIL", status: "danger" };
}

export function CaseComparisonTable({
  cases,
  candidates,
}: {
  cases: readonly BenchmarkCaseEntry[];
  candidates: ReadonlyArray<{ key: string; label: string; tool: string; model: string; effort: string; ultracode: boolean; colorIndex: number }>;
}) {
  const [expandedId, setExpandedId] = useState<string | null>(null);

  if (cases.length === 0) {
    return (
      <Card className="p-6 text-center text-sm text-text-muted">
        아직 케이스별 판정 결과가 없어요. 벤치마크가 진행되면 실시간으로 표시돼요.
      </Card>
    );
  }

  if (candidates.length === 0) {
    return null;
  }

  const colSpan = 3 + candidates.length;

  return (
    <Card className="overflow-hidden">
      <div className="flex flex-wrap items-center justify-between gap-2 border-b border-border px-4 py-3">
        <div>
          <h3 className="text-sm font-semibold text-text-main">골든셋 케이스별 판정 비교</h3>
          <p className="mt-0.5 text-xs text-text-muted">
            케이스 행을 클릭하면 모델별 verdict, 출력 요약, 루브릭 채점 사유를 나란히 볼 수 있어요.
          </p>
        </div>
        <Badge status="draft" className="tabular-nums">{cases.length}개 케이스</Badge>
      </div>

      <div className="overflow-x-auto">
        <table className="w-full min-w-[700px] border-collapse text-left">
          <thead>
            <tr>
              <th className="whitespace-nowrap border-b border-border bg-grey-50 px-3 py-2.5 text-xs font-semibold text-text-muted">
                케이스
              </th>
              <th className="whitespace-nowrap border-b border-border bg-grey-50 px-3 py-2.5 text-xs font-semibold text-text-muted">
                스위트
              </th>
              <th className="whitespace-nowrap border-b border-border bg-grey-50 px-3 py-2.5 text-xs font-semibold text-text-muted">
                기대 Verdict
              </th>
              {candidates.map((cand) => {
                const style = seriesStyleAt(cand.colorIndex);
                return (
                  <th
                    key={cand.key}
                    className="whitespace-nowrap border-b border-border bg-grey-50 px-3 py-2.5 text-xs font-semibold text-text-main"
                  >
                    <div className="flex items-center gap-1.5">
                      <span className={cn("h-2 w-2 shrink-0 rounded-full", style.swatch)} aria-hidden />
                      <span className="max-w-[24rem] truncate" title={cand.label}>{cand.label}</span>
                    </div>
                  </th>
                );
              })}
            </tr>
          </thead>
          <tbody>
            {cases.map((entry) => {
              const expanded = expandedId === entry.case_id;
              return (
                <Fragment key={entry.case_id}>
                  <tr
                    className={cn(
                      "cursor-pointer border-b border-border transition-colors hover:bg-grey-50",
                      expanded && "bg-grey-50",
                    )}
                    onClick={() => setExpandedId(expanded ? null : entry.case_id)}
                  >
                    <td className="px-3 py-2.5 text-sm">
                      <button
                        type="button"
                        aria-expanded={expanded}
                        onClick={(e) => {
                          e.stopPropagation();
                          setExpandedId(expanded ? null : entry.case_id);
                        }}
                        className="flex cursor-pointer items-center gap-1.5 text-left font-medium text-text-main outline-none focus-visible:ring-2 focus-visible:ring-primary-200"
                      >
                        {expanded ? (
                          <ChevronDown className="h-4 w-4 shrink-0 text-text-muted" aria-hidden />
                        ) : (
                          <ChevronRight className="h-4 w-4 shrink-0 text-text-muted" aria-hidden />
                        )}
                        <span className="font-mono text-xs">{entry.case_id}</span>
                      </button>
                      {entry.description && (
                        <p className="mt-0.5 pl-5 text-xs text-text-muted line-clamp-1">{entry.description}</p>
                      )}
                    </td>
                    <td className="whitespace-nowrap px-3 py-2.5 text-xs text-text-muted">
                      {entry.suite}
                    </td>
                    <td className="whitespace-nowrap px-3 py-2.5 text-xs">
                      {entry.expected_verdict ? (
                        <Badge status={entry.expected_verdict === "approve" ? "success" : "warning"}>
                          {entry.expected_verdict}
                        </Badge>
                      ) : (
                        <span className="text-text-muted">-</span>
                      )}
                    </td>
                    {candidates.map((cand) => {
                      const cell = entry.results[cand.key];
                      const badge = cellBadge(cell);
                      return (
                        <td key={cand.key} className="whitespace-nowrap px-3 py-2.5 text-xs">
                          <div className="flex items-center gap-1.5">
                            <Badge status={badge.status}>{badge.label}</Badge>
                            {cell?.verdict && (
                              <span className="font-mono text-[11px] text-text-muted">{cell.verdict}</span>
                            )}
                          </div>
                        </td>
                      );
                    })}
                  </tr>

                  {expanded && (
                    <tr className="border-b border-border bg-grey-50">
                      <td colSpan={colSpan} className="p-4">
                        {entry.description && (
                          <p className="mb-3 text-xs text-text-main">
                            <span className="font-semibold">케이스 설명: </span>
                            {entry.description}
                          </p>
                        )}
                        <div className="grid grid-cols-1 gap-3 lg:grid-cols-2 xl:grid-cols-3">
                          {candidates.map((cand) => {
                            const cell = entry.results[cand.key];
                            const badge = cellBadge(cell);
                            const style = seriesStyleAt(cand.colorIndex);
                            return (
                              <div
                                key={cand.key}
                                className="flex flex-col gap-2 rounded-lg border border-border bg-surface p-3"
                              >
                                <div className="flex flex-wrap items-center justify-between gap-2">
                                  <div className="flex min-w-0 items-center gap-1.5">
                                    <span className={cn("h-2 w-2 shrink-0 rounded-full", style.swatch)} aria-hidden />
                                    <span className="truncate text-xs font-semibold text-text-main">
                                      {formatCandidateLabel(cand)}
                                    </span>
                                  </div>
                                  <Badge status={badge.status}>{badge.label}</Badge>
                                </div>

                                {!cell ? (
                                  <p className="text-xs text-text-muted">아직 결과가 기록되지 않았어요.</p>
                                ) : (
                                  <>
                                    <div className="flex flex-wrap gap-x-3 gap-y-1 text-[11px] text-text-muted">
                                      <span>verdict: <strong className="font-mono text-text-main">{cell.verdict ?? "-"}</strong></span>
                                      <span>토큰: <strong className="tabular-nums text-text-main">{formatTokens(cell.new_tokens)}</strong></span>
                                      <span>시간: <strong className="tabular-nums text-text-main">{formatDuration(cell.duration_s)}</strong></span>
                                      <span>지적: <strong className="tabular-nums text-text-main">{cell.findings_count}건</strong></span>
                                    </div>

                                    {cell.error && (
                                      <div className="rounded border border-danger-200 bg-danger-50 px-2.5 py-1.5 text-xs text-danger-800">
                                        <span className="font-semibold">실행 오류: </span>
                                        {cell.error}
                                      </div>
                                    )}

                                    <div className="space-y-1">
                                      <div className="text-[11px] font-semibold text-text-muted">루브릭 채점 사유</div>
                                      {cell.failures.length === 0 ? (
                                        <p className="text-xs text-success-700">모든 루브릭 조건을 통과했어요.</p>
                                      ) : (
                                        <ul className="list-disc space-y-0.5 pl-4 text-xs text-danger-700">
                                          {cell.failures.map((f, idx) => (
                                            <li key={idx}>{f}</li>
                                          ))}
                                        </ul>
                                      )}
                                    </div>

                                    <div className="space-y-1">
                                      <div className="text-[11px] font-semibold text-text-muted">출력 요약</div>
                                      <pre className="max-h-48 overflow-auto whitespace-pre-wrap break-words rounded border border-border bg-grey-50 p-2 font-mono text-[11px] leading-relaxed text-text-main">
                                        {cell.output_text || "(출력 없음)"}
                                      </pre>
                                    </div>
                                  </>
                                )}
                              </div>
                            );
                          })}
                        </div>
                      </td>
                    </tr>
                  )}
                </Fragment>
              );
            })}
          </tbody>
        </table>
      </div>
    </Card>
  );
}
