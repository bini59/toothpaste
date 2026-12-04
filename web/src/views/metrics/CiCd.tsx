import { useMemo, useState } from "react";
import { Select } from "../../components/Select";
import { Button, Card } from "../../ui";
import { MetricChart } from "./MetricChart";
import { MetricsStatus } from "./MetricsTable";
import { bucketLabel, dateRange, day, display, integer, reportBuckets, type AgentTool, type CiPeriod, type CiStats, type Granularity,
  type Period, type Report, type Unit, type View,
} from "./weeklyData";

type CiUnit = Extract<Unit, "minutes" | "queue_minutes" | "rounds">;

const measures: { key: string; label: string; unit: CiUnit; sample: string; tool?: AgentTool }[] = [
  { key: "ci_per_ticket", label: "티켓당 CI 시간", unit: "minutes", sample: "티켓" },
  { key: "ci_per_ticket_codex", label: "티켓당 CI 시간 · Codex", unit: "minutes", sample: "티켓", tool: "codex" },
  { key: "ci_per_ticket_claude", label: "티켓당 CI 시간 · Claude", unit: "minutes", sample: "티켓", tool: "claude" },
  { key: "ci_per_ticket_agy", label: "티켓당 CI 시간 · Antigravity", unit: "minutes", sample: "티켓", tool: "agy" },
  { key: "ci_queue_per_ticket", label: "티켓당 CI 대기열 시간", unit: "queue_minutes", sample: "티켓" },
  { key: "ci_queue_per_ticket_codex", label: "티켓당 CI 대기열 시간 · Codex", unit: "queue_minutes", sample: "티켓", tool: "codex" },
  { key: "ci_queue_per_ticket_claude", label: "티켓당 CI 대기열 시간 · Claude", unit: "queue_minutes", sample: "티켓", tool: "claude" },
  { key: "ci_queue_per_ticket_agy", label: "티켓당 CI 대기열 시간 · Antigravity", unit: "queue_minutes", sample: "티켓", tool: "agy" },
  { key: "ci_runs_per_ticket", label: "티켓당 CI 실행 횟수", unit: "rounds", sample: "티켓" },
  { key: "ci_runs_per_ticket_codex", label: "티켓당 CI 실행 횟수 · Codex", unit: "rounds", sample: "티켓", tool: "codex" },
  { key: "ci_runs_per_ticket_claude", label: "티켓당 CI 실행 횟수 · Claude", unit: "rounds", sample: "티켓", tool: "claude" },
  { key: "ci_runs_per_ticket_agy", label: "티켓당 CI 실행 횟수 · Antigravity", unit: "rounds", sample: "티켓", tool: "agy" },
  { key: "cd_per_release", label: "릴리스 PR당 CD 시간", unit: "minutes", sample: "릴리스 PR" },
  { key: "cd_queue_per_release", label: "릴리스 PR당 CD 대기열 시간", unit: "queue_minutes", sample: "릴리스 PR" },
];
const totalOnly = new Set(["cd_per_release", "cd_queue_per_release"]);

// The tool buttons above the tabs: 전체 shows the totals, Codex / Claude / Antigravity that tool's CI rows, 비교 every row. CD and
// the workflow rows have no tool split and stay as totals.
function measuresFor(view: View) {
  return measures.flatMap((m) => {
    if (totalOnly.has(m.key)) return [view === "all" || view === "compare" ? m : { ...m, label: `${m.label} (전체만)` }];
    if (view === "compare") return [m];
    return (view === "all" ? !m.tool : m.tool === view) ? [m] : [];
  });
}
const stats = [
  { key: "mean", label: "평균" }, { key: "p50", label: "p50" }, { key: "p75", label: "p75" }, { key: "p99", label: "p99" },
] as const;
const kindLabel = { ci: "CI", cd: "CD" };

type Row = { id: string; label: string; unit: CiUnit; sample: string; pick: (ci: CiPeriod | undefined) => CiStats | undefined };

function statusText(ci: CiPeriod | undefined) {
  if (!ci || ci.status === "pending") return "아직 GitHub Actions 실행을 받아 오지 않았어요. tick이 10분마다 가져와요.";
  if (ci.status === "no_repos") return "GitHub 레포가 연결된 레포가 없어 CI / CD 시간을 비워 뒀어요.";
  if (ci.status === "not_connected") return "GitHub를 연결하지 않아 CI / CD 시간을 비워 뒀어요. 설정에서 GitHub를 연결하세요.";
  return `GitHub Actions 실행을 가져오지 못해 CI / CD 시간을 비워 뒀어요.${ci.message ? ` ${ci.message}` : ""}`;
}

export function CiCd({ report, buckets, view, granularity }: { report: Report; buckets: Period[]; view: View; granularity: Granularity }) {
  const ci = report.period.ci;
  const [chosen, setChosen] = useState("ci_per_ticket");
  const rows = useMemo<Row[]>(() => {
    const repos = new Set(ci?.workflows.map((w) => w.repo));
    const workflows = new Map<string, Row>();
    for (const period of [report.period, ...reportBuckets(report)]) {
      for (const w of period.ci?.workflows ?? []) {
        const id = `workflow:${w.repo}/${w.workflow}`;
        const kinds = [...w.kinds].sort().reverse().map((k) => kindLabel[k]).join("·");
        const baseLabel = `${repos.size > 1 ? `${w.repo} · ` : ""}${w.workflow}${kinds ? ` (${kinds})` : ""}`;
        if (!workflows.has(id)) workflows.set(id, {
          id, label: baseLabel,
          unit: "minutes", sample: "실행",
          pick: (p) => p?.workflows.find((x) => x.repo === w.repo && x.workflow === w.workflow),
        });
        const queueId = `workflow-queue:${w.repo}/${w.workflow}`;
        if ((w.queue?.n ?? 0) > 0 && !workflows.has(queueId)) workflows.set(queueId, {
          id: queueId, label: `${baseLabel} · 대기열`,
          unit: "queue_minutes", sample: "실행",
          pick: (p) => p?.workflows.find((x) => x.repo === w.repo && x.workflow === w.workflow)?.queue,
        });
      }
    }
    return [
      ...measuresFor(view).map((m) => ({ id: m.key, label: m.label, unit: m.unit, sample: m.sample,
        pick: (p: CiPeriod | undefined) => p?.measures[m.key] })),
      ...[...workflows.values()].sort((a, b) => a.label.localeCompare(b.label)),
    ];
  }, [report, ci, view]);
  const row = rows.find((r) => r.id === chosen) ?? rows[0];

  if (ci?.status !== "ok") return <MetricsStatus text={statusText(ci)} />;
  const unitWord = granularity === "day" ? "날" : "주";
  return (
    <>
      <p className="shrink-0 text-xs text-text-muted">
        GitHub Actions 실행 시간(시작 → 종료)과 대기열 시간(생성 → 시작, 첫 시도 기준)이에요. 건너뜀·취소된 실행은 빼고, 재실행과 실패는 포함해요.
        CI는 프로덕션에 도달한 {unitWord}의 티켓별 합계, CD는 마지막 실행이 끝난 {unitWord}의 릴리스 PR별 합계예요.
        표는 {dateRange(report.period.start, report.period.end)} 값이에요.
        {view !== "all" && " CD와 워크플로별 시간은 도구로 나누지 않은 전체 값이에요."}
      </p>
      {!!ci.failed?.length && <p role="status" className="shrink-0 text-xs text-warning-700">
        최근 수집에서 GitHub 호출이 실패한 레포는 다시 받아 올 때까지 모든 CI / CD 값(추이와 시점 비교 포함)에서 빠져요: {ci.failed.join(", ")}
      </p>}
      <Card className="shrink-0 overflow-x-auto">
        <table aria-label="CI / CD 시간 통계" className="w-full min-w-[34rem] text-left text-sm tabular-nums">
          <thead className="whitespace-nowrap bg-grey-50 text-xs text-text-muted">
            <tr className="h-9">
              <th scope="col" className="px-2 sm:px-3">지표</th>
              {stats.map((s) => <th key={s.key} scope="col" className="px-2">{s.label}</th>)}
              <th scope="col" className="px-2">표본</th>
            </tr>
          </thead>
          <tbody className="text-text-main">
            {rows.map((r) => {
              const value = r.pick(ci);
              return (
                <tr key={r.id} className="h-10 border-t border-border">
                  <th scope="row" className="px-2 font-medium sm:px-3">{r.label}</th>
                  {stats.map((s) => <td key={s.key} className="whitespace-nowrap px-2">{show(value?.[s.key] ?? null, r.unit)}</td>)}
                  <td className="whitespace-nowrap px-2 text-text-muted">{r.sample} {integer.format(value?.n ?? 0)}개</td>
                </tr>
              );
            })}
          </tbody>
        </table>
      </Card>
      <Select aria-label="CI / CD 추이" size="sm" className="w-full shrink-0 sm:max-w-80" value={row.id}
        onChange={(e) => setChosen(e.target.value)}>
        {rows.map((r) => <option key={r.id} value={r.id}>{r.label}</option>)}
      </Select>
      <div className="flex min-h-[260px] min-w-0 flex-1 flex-col">
        <CiChart key={`${granularity}:${row.id}`} row={row} buckets={buckets} granularity={granularity} />
      </div>
    </>
  );
}

function show(value: number | null, unit: CiUnit) {
  return unit === "rounds" ? display(value, "rounds") + (value === null ? "" : "회") : display(value, unit);
}

function CiChart({ row, buckets, granularity }: { row: Row; buckets: Period[]; granularity: Granularity }) {
  const [statIndex, setStatIndex] = useState(0);
  const stat = stats[statIndex];
  const points = useMemo(() => buckets.map((bucket) => {
    const value = row.pick(bucket.ci);
    return {
      at: (Date.parse(bucket.start) + Date.parse(bucket.observed_until ?? bucket.end)) / 2,
      tick: day(bucket.start),
      label: bucketLabel(bucket, granularity),
      values: [value?.[stat.key] ?? null],
      notes: [`${row.sample} ${integer.format(value?.n ?? 0)}개`],
      footnote: stats.map((s) => `${s.label} ${show(value?.[s.key] ?? null, row.unit)}`).join(" · "),
    };
  }), [buckets, granularity, row, stat]);
  const series = useMemo(() => [{ label: stat.label, format: (v: number | null) => show(v, row.unit) }], [row, stat]);
  const headerAction = (
    <div className="flex shrink-0 flex-wrap gap-1" role="group" aria-label={`${row.label} 통계`}>
      {stats.map((s, i) => (
        <Button key={s.key} size="sm" variant={statIndex === i ? "primary" : "secondary"} className="h-7 px-2"
          aria-pressed={statIndex === i} onClick={() => setStatIndex(i)}>{s.label}</Button>
      ))}
    </div>
  );
  if (!buckets.length) return null;
  return <MetricChart title={`${row.label} · ${stat.label}`} headerAction={headerAction}
    start={Date.parse(buckets[0].start)} end={Date.parse(buckets[buckets.length - 1].end)}
    points={points} series={series} axis={(v) => display(v, row.unit, true)}
    periodLabel={granularity === "day" ? "일별 값" : "주간 값"} />;
}
