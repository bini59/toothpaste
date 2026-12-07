import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { ExternalLink, RefreshCw } from "lucide-react";
import { fetchGardenerFindings, updateGardenerFindings } from "../../api";
import { gardenerHref } from "../../app/navigation";
import { queryErrorMessage, queryKeys, withTimeout } from "../../app/query";
import { streamPollingInterval, useStreamConnected } from "../../app/stream";
import { Select } from "../../components/Select";
import { Table } from "../../components/Table";
import { ago } from "../../lib";
import type { ReviewFinding, ReviewFindingStatus } from "../../types";
import { Badge, Button, Card, SegmentedControl, cn } from "../../ui";
import {
  FINDING_CATEGORY_LABELS,
  FINDING_STATUS_INFO,
  formatDateTime,
  formatTarget,
  prLabel,
} from "./format";

type FindingFilterStatus = ReviewFindingStatus | "all";

export function GardenerFindings({
  repos,
  repoFilter,
  onRepoFilterChange,
  onChanged,
}: {
  repos: string[];
  repoFilter: string;
  onRepoFilterChange: (repo: string) => void;
  onChanged: () => Promise<unknown>;
}) {
  const streamConnected = useStreamConnected();
  const [statusFilter, setStatusFilter] = useState<FindingFilterStatus>("open");
  const [categoryFilter, setCategoryFilter] = useState("");
  const [busyId, setBusyId] = useState<number | null>(null);
  const [actionError, setActionError] = useState("");
  const [feedback, setFeedback] = useState("");

  const query = useQuery({
    queryKey: queryKeys.gardenerFindings({
      repo: repoFilter || undefined,
      status: statusFilter,
      category: categoryFilter || undefined,
      limit: 200,
    }),
    queryFn: ({ signal }) => withTimeout(
      (s) => fetchGardenerFindings({
        repo: repoFilter || undefined,
        status: statusFilter,
        category: categoryFilter || undefined,
        limit: 200,
      }, s),
      signal,
    ),
    refetchInterval: streamPollingInterval(streamConnected, 30_000),
  });

  const data = query.data;
  const findings = data?.findings ?? [];
  const summary = data?.summary ?? [];
  const counts = data?.counts ?? { open: 0, encoded: 0, wontfix: 0, total: 0 };
  const error = actionError || (query.error ? queryErrorMessage(query.error) : "");
  const recurring = statusFilter === "open" ? summary.filter((item) => item.pr_count >= 2) : [];

  const handleStatusChange = async (finding: ReviewFinding, nextStatus: ReviewFindingStatus) => {
    setBusyId(finding.id);
    setActionError("");
    setFeedback("");
    try {
      await updateGardenerFindings([finding.id], nextStatus);
      setFeedback(
        nextStatus === "wontfix"
          ? `리뷰 지적 #${finding.id}을 무시(wontfix) 처리했어요.`
          : `리뷰 지적 #${finding.id}을 다시 open 상태로 바꿨어요.`,
      );
      await onChanged();
    } catch (e) {
      setActionError(queryErrorMessage(e));
    } finally {
      setBusyId(null);
    }
  };

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex flex-wrap items-center gap-2">
          <Select
            aria-label="리뷰 지적 레포 필터"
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

          <SegmentedControl<FindingFilterStatus>
            aria-label="리뷰 지적 상태 필터"
            size="sm"
            value={statusFilter}
            onChange={setStatusFilter}
            options={[
              { value: "open", label: `열림 ${counts.open}` },
              { value: "encoded", label: `강제됨 ${counts.encoded}` },
              { value: "wontfix", label: `무시 ${counts.wontfix}` },
              { value: "all", label: `전체 ${counts.total}` },
            ]}
          />

          <Select
            aria-label="리뷰 지적 유형 필터"
            size="sm"
            value={categoryFilter}
            onChange={(e) => setCategoryFilter(e.target.value)}
          >
            <option value="">전체 유형</option>
            {Object.entries(FINDING_CATEGORY_LABELS).map(([key, label]) => (
              <option key={key} value={key}>{label} ({key})</option>
            ))}
          </Select>
        </div>

        <Button size="sm" variant="secondary" disabled={query.isFetching} onClick={() => void query.refetch()}>
          <RefreshCw className={cn("h-3.5 w-3.5", query.isFetching && "animate-spin")} aria-hidden />
          새로고침
        </Button>
      </div>

      {feedback && (
        <div role="status" className="flex items-center justify-between gap-2 rounded-lg border border-success-200 bg-success-50 px-3 py-2 text-xs text-success-800">
          <span>{feedback}</span>
          <button type="button" onClick={() => setFeedback("")} className="font-medium underline">닫기</button>
        </div>
      )}

      {error && <p role="alert" className="text-sm text-danger-700">{error}</p>}

      {recurring.length > 0 && (
        <Card className="space-y-2 p-3">
          <div className="text-xs font-semibold text-text-main">반복 지적 후보 (서로 다른 PR 2건 이상)</div>
          <div className="flex flex-wrap gap-2">
            {recurring.slice(0, 8).map((item, idx) => (
              <span
                key={`${item.category}-${item.path}-${item.symbol}-${idx}`}
                className="inline-flex items-center gap-1.5 rounded-lg border border-warning-200 bg-warning-50 px-2.5 py-1 text-xs text-warning-800"
              >
                <span className="font-semibold">{FINDING_CATEGORY_LABELS[item.category] ?? item.category}</span>
                <span className="font-mono">{formatTarget(item.path, item.symbol)}</span>
                <Badge status="warning">PR {item.pr_count}건</Badge>
              </span>
            ))}
          </div>
        </Card>
      )}

      {query.isLoading && !data ? (
        <p role="status" className="text-sm text-text-muted">리뷰 지적 목록을 불러오는 중…</p>
      ) : findings.length === 0 ? (
        <Card className="p-6 text-center text-sm text-text-muted">
          조건에 맞는 리뷰 지적이 없어요.
        </Card>
      ) : (
        <Table head={["ID / 레포", "유형", "대상", "요약 · 규칙 후보", "PR", "상태", "작업"]}>
          {findings.map((f) => {
            const st = FINDING_STATUS_INFO[f.status] ?? FINDING_STATUS_INFO.open;
            const catLabel = FINDING_CATEGORY_LABELS[f.category] ?? f.category;
            const busy = busyId === f.id;
            return (
              <tr key={f.id}>
                <td className="whitespace-nowrap">
                  <div className="font-mono text-xs text-text-muted">#{f.id}</div>
                  <a href={gardenerHref(f.repo)} className="font-mono text-xs font-semibold text-primary hover:underline">
                    {f.repo || "-"}
                  </a>
                  <div className="text-[11px] text-text-muted" title={formatDateTime(f.created_at)}>
                    {ago(f.created_at)}
                  </div>
                </td>
                <td className="whitespace-nowrap">
                  <Badge status="draft">{catLabel}</Badge>
                </td>
                <td className="max-w-xs font-mono text-xs text-text-main break-all">
                  {formatTarget(f.path, f.symbol)}
                </td>
                <td className="max-w-md space-y-1 text-xs">
                  <div className="text-text-main">{f.summary}</div>
                  {f.rule_candidate && (
                    <div className="text-text-muted">규칙 후보: {f.rule_candidate}</div>
                  )}
                </td>
                <td className="whitespace-nowrap text-xs">
                  <a href={f.pr_url} target="_blank" rel="noreferrer" className="inline-flex items-center gap-1 font-mono text-primary hover:underline">
                    {prLabel(f.pr_url)}
                    <ExternalLink className="h-3 w-3" aria-hidden />
                  </a>
                </td>
                <td className="whitespace-nowrap space-y-1">
                  <Badge status={st.status}>{st.label}</Badge>
                  {f.encoded_by && (
                    <div className="max-w-36 truncate font-mono text-[11px] text-text-muted" title={f.encoded_by}>
                      {f.encoded_by}
                    </div>
                  )}
                </td>
                <td className="whitespace-nowrap">
                  {f.status === "open" ? (
                    <Button
                      size="sm"
                      variant="secondary"
                      loading={busy}
                      disabled={busyId !== null}
                      onClick={() => void handleStatusChange(f, "wontfix")}
                    >
                      무시 (wontfix)
                    </Button>
                  ) : (
                    <Button
                      size="sm"
                      variant="secondary"
                      loading={busy}
                      disabled={busyId !== null}
                      onClick={() => void handleStatusChange(f, "open")}
                    >
                      다시 open
                    </Button>
                  )}
                </td>
              </tr>
            );
          })}
        </Table>
      )}
    </div>
  );
}
