import { useEffect, useRef, useState } from "react";
import { CheckCircle2, ExternalLink, XCircle } from "lucide-react";
import Markdown from "react-markdown";
import remarkBreaks from "remark-breaks";
import remarkGfm from "remark-gfm";
import { approveGardenerProposal, dismissGardenerProposal } from "../../api";
import { gardenerHref } from "../../app/navigation";
import { queryErrorMessage } from "../../app/query";
import { ConfirmButton } from "../../components/ConfirmButton";
import { Select } from "../../components/Select";
import { md } from "../../components/markdown";
import { ago } from "../../lib";
import type { GardenerProposal, GardenerProposalStatus } from "../../types";
import { Badge, Button, Card, HelpTip, Input, SegmentedControl } from "../../ui";
import {
  FINDING_CATEGORY_LABELS,
  GARDENER_PROPOSAL_STATUS_INFO,
  formatDateTime,
  formatTarget,
} from "./format";

type ProposalFilterStatus = GardenerProposalStatus | "all";

type FeedbackState =
  | { kind: "approved"; proposalId: number; ticketKey: string; ticketUrl: string }
  | { kind: "dismissed"; proposalId: number; reason: string; wontfixCount: number }
  | null;

const PREVIEW_CHAR_LIMIT = 360;
const PREVIEW_LINE_LIMIT = 7;

function isLongBody(body: string): boolean {
  if (body.length > PREVIEW_CHAR_LIMIT) return true;
  return body.split("\n").length > PREVIEW_LINE_LIMIT;
}

function shortenBody(body: string): string {
  const lines = body.split("\n").slice(0, PREVIEW_LINE_LIMIT);
  const joined = lines.join("\n");
  if (joined.length <= PREVIEW_CHAR_LIMIT) return `${joined}\n…`;
  return `${joined.slice(0, PREVIEW_CHAR_LIMIT).trimEnd()}…`;
}

export function GardenerProposals({
  proposals,
  repos,
  repoFilter,
  onRepoFilterChange,
  onChanged,
  focusProposal,
}: {
  proposals: GardenerProposal[];
  repos: string[];
  repoFilter: string;
  onRepoFilterChange: (repo: string) => void;
  onChanged: () => Promise<unknown>;
  focusProposal?: { id: number; seq: number } | null;
}) {
  const [statusFilter, setStatusFilter] = useState<ProposalFilterStatus>("pending");
  const [expandedMap, setExpandedMap] = useState<Record<number, boolean>>({});
  const [dismissOpenId, setDismissOpenId] = useState<number | null>(null);
  const [dismissReason, setDismissReason] = useState("");
  const [dismissWontfix, setDismissWontfix] = useState(false);
  const [busyMap, setBusyMap] = useState<Record<number, "approve" | "dismiss">>({});
  const [cardErrors, setCardErrors] = useState<Record<number, string>>({});
  const [feedback, setFeedback] = useState<FeedbackState>(null);
  const lastSeqRef = useRef<number>(0);

  useEffect(() => {
    if (!focusProposal || lastSeqRef.current === focusProposal.seq) return;
    lastSeqRef.current = focusProposal.seq;
    const target = proposals.find((p) => p.id === focusProposal.id);
    if (target && statusFilter !== "all" && statusFilter !== target.status) {
      setStatusFilter(target.status);
    }
    if (typeof document === "undefined") return;
    const raf = requestAnimationFrame(() => {
      const el = document.getElementById(`gardener-proposal-${focusProposal.id}`)
        ?? document.getElementById("gardener-proposals");
      el?.scrollIntoView({ behavior: "smooth", block: "nearest" });
    });
    return () => cancelAnimationFrame(raf);
  }, [focusProposal, proposals, statusFilter]);

  const repoMatched = repoFilter ? proposals.filter((p) => p.repo === repoFilter) : proposals;
  const counts = {
    pending: repoMatched.filter((p) => p.status === "pending").length,
    approved: repoMatched.filter((p) => p.status === "approved").length,
    dismissed: repoMatched.filter((p) => p.status === "dismissed").length,
    all: repoMatched.length,
  };

  const visible = statusFilter === "all"
    ? repoMatched
    : repoMatched.filter((p) => p.status === statusFilter);

  const setBusy = (id: number, kind: "approve" | "dismiss" | null) => {
    setBusyMap((cur) => {
      if (kind === null) {
        const next = { ...cur };
        delete next[id];
        return next;
      }
      return { ...cur, [id]: kind };
    });
  };

  const clearCardError = (id: number) => {
    setCardErrors((cur) => {
      if (!(id in cur)) return cur;
      const next = { ...cur };
      delete next[id];
      return next;
    });
  };

  const handleApprove = async (proposal: GardenerProposal) => {
    setBusy(proposal.id, "approve");
    clearCardError(proposal.id);
    setFeedback(null);
    try {
      const res = await approveGardenerProposal(proposal.id);
      setFeedback({
        kind: "approved",
        proposalId: proposal.id,
        ticketKey: res.ticket.key,
        ticketUrl: res.ticket.url,
      });
      await onChanged();
    } catch (e) {
      setCardErrors((cur) => ({ ...cur, [proposal.id]: queryErrorMessage(e) }));
    } finally {
      setBusy(proposal.id, null);
    }
  };

  const handleDismiss = async (proposal: GardenerProposal) => {
    setBusy(proposal.id, "dismiss");
    clearCardError(proposal.id);
    setFeedback(null);
    try {
      const trimmed = dismissReason.trim();
      const markFindingsWontfix = proposal.finding_ids.length > 0 && dismissWontfix;
      const res = await dismissGardenerProposal(proposal.id, trimmed, { markFindingsWontfix });
      setDismissOpenId(null);
      setDismissReason("");
      setDismissWontfix(false);
      setFeedback({
        kind: "dismissed",
        proposalId: proposal.id,
        reason: trimmed,
        wontfixCount: res.wontfix_finding_ids?.length ?? 0,
      });
      await onChanged();
    } catch (e) {
      setCardErrors((cur) => ({ ...cur, [proposal.id]: queryErrorMessage(e) }));
    } finally {
      setBusy(proposal.id, null);
    }
  };

  return (
    <section id="gardener-proposals" className="space-y-3">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex flex-wrap items-center gap-2">
          <h2 className="text-base font-bold text-text-main sm:text-lg">승인 대기 제안</h2>
          <Badge status={counts.pending > 0 ? "warning" : "draft"}>{counts.pending}건</Badge>
          <HelpTip
            label="승인 대기 제안 안내"
            content="propose 모드에서 정원사가 등록한 구조적 강제 장치 제안이에요. 승인하면 티켓이 발행됩니다."
          />
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <Select
            aria-label="제안 레포 필터"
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
          <SegmentedControl<ProposalFilterStatus>
            aria-label="제안 상태 필터"
            size="sm"
            value={statusFilter}
            onChange={setStatusFilter}
            options={[
              { value: "pending", label: `승인 대기 ${counts.pending}` },
              { value: "approved", label: `발행됨 ${counts.approved}` },
              { value: "dismissed", label: `기각됨 ${counts.dismissed}` },
              { value: "all", label: `전체 ${counts.all}` },
            ]}
          />
        </div>
      </div>

      {feedback?.kind === "approved" && (
        <div role="status" className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-success-200 bg-success-50 px-3 py-2 text-xs text-success-800">
          <span className="flex items-center gap-1.5">
            <CheckCircle2 className="h-4 w-4 shrink-0" aria-hidden />
            제안 #{feedback.proposalId}을 승인해 티켓을 발행했어요:{" "}
            {feedback.ticketUrl ? (
              <a href={feedback.ticketUrl} target="_blank" rel="noreferrer" className="inline-flex items-center gap-1 font-semibold underline">
                {feedback.ticketKey}
                <ExternalLink className="h-3 w-3" aria-hidden />
              </a>
            ) : (
              <strong className="font-semibold">{feedback.ticketKey}</strong>
            )}
          </span>
          <button type="button" onClick={() => setFeedback(null)} className="text-xs font-medium underline">
            닫기
          </button>
        </div>
      )}

      {feedback?.kind === "dismissed" && (
        <div role="status" className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-border bg-grey-50 px-3 py-2 text-xs text-text-main">
          <span className="flex items-center gap-1.5">
            <XCircle className="h-4 w-4 shrink-0 text-text-muted" aria-hidden />
            제안 #{feedback.proposalId}을 기각했어요.
            {feedback.reason ? ` (${feedback.reason})` : ""}
            {feedback.wontfixCount > 0 ? ` · 연결된 리뷰 지적 ${feedback.wontfixCount}건 무시(wontfix) 처리` : ""}
          </span>
          <button type="button" onClick={() => setFeedback(null)} className="text-xs font-medium text-primary underline">
            닫기
          </button>
        </div>
      )}

      {visible.length === 0 ? (
        <Card className="p-6 text-center text-sm text-text-muted">
          {statusFilter === "pending"
            ? "승인 대기 중인 정원사 제안이 없어요."
            : "조건에 맞는 정원사 제안이 없어요."}
        </Card>
      ) : (
        <div className="space-y-3">
          {visible.map((p) => {
            const st = GARDENER_PROPOSAL_STATUS_INFO[p.status] ?? GARDENER_PROPOSAL_STATUS_INFO.pending;
            const categoryLabel = p.category ? (FINDING_CATEGORY_LABELS[p.category] ?? p.category) : "";
            const target = formatTarget(p.path, p.symbol);
            const long = isLongBody(p.body);
            const expanded = !!expandedMap[p.id];
            const previewBody = long && !expanded ? shortenBody(p.body) : p.body;
            const busyKind = busyMap[p.id];
            const busy = Boolean(busyKind);
            const err = cardErrors[p.id];
            const focused = focusProposal?.id === p.id;

            return (
              <Card
                key={p.id}
                id={`gardener-proposal-${p.id}`}
                className={focused ? "border-primary-400 p-4" : "p-4"}
              >
                <div className="flex flex-col gap-3 sm:flex-row sm:items-start sm:justify-between">
                  <div className="min-w-0 flex-1 space-y-2">
                    <div className="flex flex-wrap items-center gap-2 text-xs">
                      <span className="font-mono font-semibold text-text-muted">#{p.id}</span>
                      <a href={gardenerHref(p.repo)} className="font-mono font-semibold text-primary hover:underline">
                        {p.repo}
                      </a>
                      <Badge status={st.status}>{st.label}</Badge>
                      {p.category && <Badge status="draft">{categoryLabel}</Badge>}
                      {p.pr_count > 0 && <Badge status="info">근거 PR {p.pr_count}건</Badge>}
                      {p.finding_ids.length > 0 && <Badge status="draft">지적 {p.finding_ids.length}건</Badge>}
                      <span className="text-text-muted" title={formatDateTime(p.created_at)}>
                        {ago(p.created_at)}
                      </span>
                    </div>

                    <h3 className="text-sm font-bold text-text-main sm:text-base">{p.title}</h3>

                    {target !== "-" && (
                      <div className="font-mono text-xs text-text-muted">대상: {target}</div>
                    )}

                    <div data-md className="rounded-lg border border-border bg-grey-50 px-3 py-2 text-xs text-text-main [&>:first-child]:mt-0 [&>:last-child]:mb-0">
                      <Markdown remarkPlugins={[remarkGfm, remarkBreaks]} components={md}>
                        {previewBody}
                      </Markdown>
                      {long && (
                        <button
                          type="button"
                          onClick={() => setExpandedMap((cur) => ({ ...cur, [p.id]: !cur[p.id] }))}
                          className="mt-1 text-xs font-semibold text-primary hover:underline"
                        >
                          {expanded ? "본문 접기" : "본문 전체 보기"}
                        </button>
                      )}
                    </div>

                    {p.status === "approved" && (p.ticket_key || p.ticket_url) && (
                      <div className="flex flex-wrap items-center gap-2 text-xs text-success-700">
                        <span>발행된 티켓:</span>
                        {p.ticket_url ? (
                          <a href={p.ticket_url} target="_blank" rel="noreferrer" className="inline-flex items-center gap-1 font-semibold underline">
                            {p.ticket_key || p.ticket_url}
                            <ExternalLink className="h-3 w-3" aria-hidden />
                          </a>
                        ) : (
                          <span className="font-semibold">{p.ticket_key}</span>
                        )}
                        {p.decided_at && (
                          <span className="text-text-muted">
                            · {p.decided_by || "dashboard"} · {ago(p.decided_at)}
                          </span>
                        )}
                      </div>
                    )}

                    {p.status === "dismissed" && (
                      <div className="flex flex-wrap items-center gap-2 text-xs text-text-muted">
                        <span>기각됨{p.dismiss_reason ? `: ${p.dismiss_reason}` : ""}</span>
                        {p.decided_at && <span>· {p.decided_by || "dashboard"} · {ago(p.decided_at)}</span>}
                      </div>
                    )}
                  </div>

                  {p.status === "pending" && (
                    <div className="flex shrink-0 flex-col items-stretch gap-2 sm:w-52 sm:items-end">
                      <div className="flex flex-wrap items-center gap-2">
                        <ConfirmButton
                          size="sm"
                          variant="primary"
                          disabled={busy}
                          loading={busyKind === "approve"}
                          confirmLabel="티켓 발행"
                          message={`제안 #${p.id}을 승인하고 ${p.repo} 프로젝트에 티켓을 발행할까요?`}
                          onConfirm={() => void handleApprove(p)}
                        >
                          티켓 발행
                        </ConfirmButton>
                        <Button
                          size="sm"
                          variant="secondary"
                          disabled={busy}
                          onClick={() => {
                            if (dismissOpenId === p.id) {
                              setDismissOpenId(null);
                              setDismissReason("");
                              setDismissWontfix(false);
                            } else {
                              setDismissOpenId(p.id);
                              setDismissReason("");
                              setDismissWontfix(false);
                            }
                          }}
                        >
                          기각
                        </Button>
                      </div>

                      {dismissOpenId === p.id && (
                        <div className="w-full space-y-2 rounded-lg border border-border bg-grey-50 p-2.5">
                          <Input
                            aria-label={`제안 #${p.id} 기각 사유`}
                            value={dismissReason}
                            onChange={(e) => setDismissReason(e.target.value)}
                            placeholder="기각 사유 (선택)"
                            className="h-8 text-xs"
                          />
                          {p.finding_ids.length > 0 && (
                            <label className="flex cursor-pointer items-start gap-2 text-xs text-text-main">
                              <input
                                type="checkbox"
                                checked={dismissWontfix}
                                onChange={(e) => setDismissWontfix(e.target.checked)}
                                className="mt-0.5 h-3.5 w-3.5 rounded border-border accent-primary"
                              />
                              <span>연결된 리뷰 지적 {p.finding_ids.length}건도 함께 무시(wontfix) 처리</span>
                            </label>
                          )}
                          <div className="flex items-center gap-2">
                            <Button
                              size="sm"
                              variant="primary"
                              loading={busyKind === "dismiss"}
                              disabled={busy}
                              onClick={() => void handleDismiss(p)}
                            >
                              기각 확인
                            </Button>
                            <Button
                              size="sm"
                              variant="secondary"
                              disabled={busy}
                              onClick={() => {
                                setDismissOpenId(null);
                                setDismissReason("");
                                setDismissWontfix(false);
                              }}
                            >
                              취소
                            </Button>
                          </div>
                        </div>
                      )}
                    </div>
                  )}
                </div>

                {err && <p role="alert" className="mt-2 text-xs text-danger-700">{err}</p>}
              </Card>
            );
          })}
        </div>
      )}
    </section>
  );
}
