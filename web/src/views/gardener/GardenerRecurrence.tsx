import { ExternalLink } from "lucide-react";
import { gardenerHref } from "../../app/navigation";
import { Table } from "../../components/Table";
import { ago } from "../../lib";
import type { GardenerRecurrenceMetrics } from "../../types";
import { Badge, Card, HelpTip, cn } from "../../ui";
import {
  FINDING_CATEGORY_LABELS,
  RECURRENCE_STATUS_INFO,
  formatDateTime,
  formatRecurrenceChange,
  formatRecurrenceRate,
  formatRecurrenceSource,
  formatTarget,
  recurrenceTicketKey,
  summarizeRecurrence,
} from "./format";

export function GardenerRecurrence({
  recurrence,
  repoFilter,
}: {
  recurrence?: GardenerRecurrenceMetrics;
  repoFilter: string;
}) {
  const windowDays = recurrence?.window_days ?? 30;
  const rawTickets = recurrence?.tickets ?? [];
  const filteredTickets = repoFilter ? rawTickets.filter((t) => t.repo === repoFilter) : rawTickets;
  const view = repoFilter
    ? summarizeRecurrence(filteredTickets, windowDays)
    : (recurrence ?? summarizeRecurrence([], windowDays));

  const { summary, categories, tickets } = view;
  const changeTone = summary.change_pct === null
    ? "text-text-main"
    : summary.change_pct < 0
      ? "text-success-700"
      : summary.change_pct > 0
        ? "text-danger-700"
        : "text-text-main";

  return (
    <section id="gardener-recurrence" className="space-y-3">
      <div className="flex flex-wrap items-center gap-2">
        <h2 className="text-base font-bold text-text-main sm:text-lg">재발률 추적</h2>
        <Badge status="draft">전후 {windowDays}일</Badge>
        <HelpTip
          label="재발률 추적 기준"
          content={`완료된 정원사 티켓(제안 승인·자동 발행) 기준으로 완료 전후 ${windowDays}일간 같은 유형(category)의 review_findings 재발 추이를 집계해요.`}
        />
      </div>

      {tickets.length === 0 ? (
        <Card className="p-6 text-center text-sm text-text-muted">
          아직 완료된 정원사 티켓이 없어 전후 재발 비교를 계산할 수 없어요.
        </Card>
      ) : (
        <div className="space-y-3">
          <div className="grid grid-cols-2 gap-3 lg:grid-cols-4">
            <Card className="p-3.5">
              <div className="text-xs font-medium text-text-muted">완료된 정원사 티켓</div>
              <div className="mt-1 text-xl font-bold tabular-nums text-text-main">{summary.completed_tickets}건</div>
              <div className="mt-0.5 text-xs text-text-muted">
                재발 없음 {summary.no_recurrence_count} · 개선 {summary.improved_count}
              </div>
            </Card>
            <Card className="p-3.5">
              <div className="text-xs font-medium text-text-muted">완료 전 지적 ({windowDays}일)</div>
              <div className="mt-1 text-xl font-bold tabular-nums text-text-main">{summary.before_findings}건</div>
              <div className="mt-0.5 text-xs text-text-muted">PR {summary.before_prs}개</div>
            </Card>
            <Card className="p-3.5">
              <div className="text-xs font-medium text-text-muted">완료 후 지적 ({windowDays}일)</div>
              <div className="mt-1 text-xl font-bold tabular-nums text-text-main">{summary.after_findings}건</div>
              <div className="mt-0.5 text-xs text-text-muted">
                PR {summary.after_prs}개 · 재발 티켓 {summary.recurred_count}건
              </div>
            </Card>
            <Card className="p-3.5">
              <div className="text-xs font-medium text-text-muted">지적 변화율</div>
              <div className={cn("mt-1 text-xl font-bold tabular-nums", changeTone)}>
                {formatRecurrenceChange(summary.change_pct)}
              </div>
              <div className="mt-0.5 text-xs text-text-muted">
                {summary.before_findings} → {summary.after_findings}건
              </div>
            </Card>
          </div>

          {categories.length > 0 && (
            <Card className="space-y-2 p-3">
              <div className="text-xs font-semibold text-text-main">카테고리별 재발 요약</div>
              <div className="flex flex-wrap gap-2">
                {categories.map((cat) => {
                  const catLabel = FINDING_CATEGORY_LABELS[cat.category] ?? cat.category;
                  const badgeStatus = cat.after_findings === 0
                    ? "success"
                    : cat.change_pct !== null && cat.change_pct < 0
                      ? "success"
                      : cat.change_pct !== null && cat.change_pct > 0
                        ? "danger"
                        : "warning";
                  return (
                    <span
                      key={cat.category}
                      className="inline-flex items-center gap-1.5 rounded-lg border border-border bg-grey-50 px-2.5 py-1 text-xs text-text-main"
                    >
                      <span className="font-semibold">{catLabel}</span>
                      <span className="tabular-nums text-text-muted">
                        {cat.before_findings} → {cat.after_findings}건
                      </span>
                      <Badge status={badgeStatus}>{formatRecurrenceChange(cat.change_pct)}</Badge>
                    </span>
                  );
                })}
              </div>
            </Card>
          )}

          <Table head={["티켓 / 레포", "유형 · 대상", "완료 시점", "완료 전", "완료 후", "재발 상태"]}>
            {tickets.map((item) => {
              const catLabel = FINDING_CATEGORY_LABELS[item.category] ?? item.category;
              const target = formatTarget(item.path, item.symbol);
              const statusInfo = RECURRENCE_STATUS_INFO[item.status] ?? RECURRENCE_STATUS_INFO.observing;
              const fallbackLabel = item.proposal_id !== null ? `#${item.proposal_id}` : "-";
              const primaryLabel = item.ticket_key || item.ticket_gid || fallbackLabel;
              return (
                <tr key={recurrenceTicketKey(item)}>
                  <td className="space-y-1 text-xs">
                    <div className="flex flex-wrap items-center gap-1.5">
                      {item.ticket_url ? (
                        <a
                          href={item.ticket_url}
                          target="_blank"
                          rel="noreferrer"
                          className="inline-flex items-center gap-1 font-mono font-semibold text-primary hover:underline"
                        >
                          {primaryLabel}
                          <ExternalLink className="h-3 w-3" aria-hidden />
                        </a>
                      ) : (
                        <span className="font-mono font-semibold text-text-main">
                          {primaryLabel}
                        </span>
                      )}
                      <span className="font-mono text-text-muted">
                        {formatRecurrenceSource(item.proposal_id)}
                      </span>
                    </div>
                    <div className="font-medium text-text-main">{item.title}</div>
                    <a href={gardenerHref(item.repo)} className="font-mono text-primary hover:underline">
                      {item.repo}
                    </a>
                  </td>
                  <td className="space-y-1 text-xs">
                    <Badge status="draft">{catLabel}</Badge>
                    {target !== "-" && (
                      <div className="max-w-xs break-all font-mono text-text-muted">{target}</div>
                    )}
                  </td>
                  <td className="whitespace-nowrap text-xs text-text-muted">
                    <div className="font-medium text-text-main" title={formatDateTime(item.completed_at)}>
                      {ago(item.completed_at)}
                    </div>
                    <div>관찰 {item.observed_after_days}일 / {item.window_days}일</div>
                  </td>
                  <td className="whitespace-nowrap text-xs tabular-nums">
                    <div className="font-semibold text-text-main">{item.before_findings}건</div>
                    <div className="text-text-muted">
                      PR {item.before_prs}/{item.before_reviewed_prs} ({formatRecurrenceRate(item.before_rate)})
                    </div>
                  </td>
                  <td className="whitespace-nowrap text-xs tabular-nums">
                    <div className="font-semibold text-text-main">{item.after_findings}건</div>
                    <div className="text-text-muted">
                      PR {item.after_prs}/{item.after_reviewed_prs} ({formatRecurrenceRate(item.after_rate)})
                    </div>
                  </td>
                  <td className="whitespace-nowrap space-y-1 text-xs">
                    <Badge status={statusInfo.status}>{statusInfo.label}</Badge>
                    <div className="tabular-nums text-text-muted">
                      변화 {formatRecurrenceChange(item.change_pct)}
                    </div>
                  </td>
                </tr>
              );
            })}
          </Table>
        </div>
      )}
    </section>
  );
}
