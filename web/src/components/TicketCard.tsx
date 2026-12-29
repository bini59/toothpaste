import { useState } from "react";
import { AlertTriangle, CheckCircle2, Loader2, Pause, Play, XCircle } from "lucide-react";
import { Badge, Button, Card } from "../ui";
import { blockedTicketHref } from "../app/navigation";
import {
  ACTIVE_RUN_STAGES,
  formatAgentLabel,
  formatElapsed,
  formatRelativeSeconds,
  useNowTick,
} from "../app/runActivity";
import { BLOCKED_COLUMN, DROPPABLE, PENDING, VERDICT, formatRepoBadges, inProject, isMs, isOverdue, reposFor, ticketRepos, type BoardMilestoneGroup, type Index } from "../lib";
import type { Project, RunActivitySummary, RunTool, State, Ticket } from "../types";
import { CheckBadges, OverrideForm } from "./CheckBadges";
import { ConfirmButton } from "./ConfirmButton";
import { Select } from "./Select";
import { StageBadge } from "./StageBadge";

export interface BoardActions {
  onAssign: (gid: string, repo: string) => void;
  onSkip: (gid: string, skip: boolean) => void;
  onApprove: (gid: string, cancel: boolean, override?: string, overrideReview?: string) => void;
  onOverride: (gid: string, reason: string) => void;
  onReply: (gid: string, text: string) => void;
  onDrop: (gid: string) => void;
  onPause: (gid: string) => void;
  onResume: (gid: string) => void;
}

/** @testonly */
export function createNoopBoardActions(overrides?: Partial<BoardActions>): BoardActions {
  const noop = () => {};
  return {
    onAssign: noop,
    onSkip: noop,
    onApprove: noop,
    onOverride: noop,
    onReply: noop,
    onDrop: noop,
    onPause: noop,
    onResume: noop,
    ...overrides,
  };
}

interface Props {
  t: Ticket;
  s: State;
  I: Index;
  projects: Project[] | null;
  actions: BoardActions;
  /** shown inside its milestone's detail page: no link back to it */
  inMilestoneView?: boolean;
  /** 프로젝트 board (TP-91): badges with the ticket's repos */
  repoBadge?: boolean;
  /** live activity summary for active dispatched/in_progress runs */
  activity?: RunActivitySummary | null;
}

function ActivityToolRow({ tool }: { tool: RunTool }) {
  return (
    <div className="flex items-center gap-1.5 text-[11px] leading-4 text-text-muted">
      {tool.status === "running" ? (
        <Loader2 className="h-3 w-3 shrink-0 animate-spin text-info-600" aria-hidden />
      ) : tool.status === "completed" ? (
        <CheckCircle2 className="h-3 w-3 shrink-0 text-success-600" aria-hidden />
      ) : (
        <XCircle className="h-3 w-3 shrink-0 text-danger-600" aria-hidden />
      )}
      <span className="shrink-0 font-mono font-medium text-text-main">{tool.name}</span>
      {tool.summary && (
        <span className="min-w-0 flex-1 truncate font-mono" title={tool.summary}>
          {tool.summary}
        </span>
      )}
    </div>
  );
}

function ActiveRunActivity({
  activity,
  startedFallback,
}: {
  activity?: RunActivitySummary | null;
  startedFallback?: string | null;
}) {
  const now = useNowTick(true);
  const agentLabel = formatAgentLabel(activity?.agent, activity?.model);
  const elapsed = formatElapsed(activity?.started_at ?? startedFallback, now);
  const recentTools = (activity?.recent_tools ?? []).slice(-2);
  const currentTool = activity?.current_tool ?? null;
  const toolCount = activity?.tool_count ?? 0;
  const lastActivity = activity?.last_event_at != null ? formatRelativeSeconds(activity.last_event_at, now) : null;

  return (
    <div
      data-testid="run-activity-block"
      className="mt-2 space-y-1 rounded-lg border border-border bg-grey-50 px-2.5 py-2 text-[11px]"
    >
      <div className="flex items-center justify-between gap-2 text-text-muted">
        <span className="truncate font-semibold text-text-main">{agentLabel}</span>
        {elapsed && <span className="shrink-0 tabular-nums">{elapsed}</span>}
      </div>
      {(recentTools.length > 0 || currentTool) && (
        <div className="space-y-0.5 border-t border-border pt-1">
          {recentTools.map((tool) => (
            <ActivityToolRow key={tool.id} tool={tool} />
          ))}
          {currentTool && <ActivityToolRow tool={currentTool} />}
        </div>
      )}
      <div className="text-[11px] text-text-muted">
        {lastActivity ? `최근 활동 ${lastActivity}` : "활동 대기 중"} · {toolCount} tool calls
      </div>
    </div>
  );
}

function BlockedCardFallback({ t, reason, onReply }: { t: Ticket; reason?: string | null; onReply: BoardActions["onReply"] }) {
  const [reply, setReply] = useState("");
  return (
    <details className="w-full text-xs text-text-muted">
      <summary className="cursor-pointer font-medium text-primary">막힘 확인</summary>
      <p className="mt-1">막힘 채팅을 열 수 없어요.</p>
      {reason && <p className="mt-1 whitespace-pre-wrap">{reason}</p>}
      {t.stage === "blocked" && !t.milestone_kind_blocked && (t.reply ? (
        <div className="mt-2 flex flex-col gap-1.5">
          <span>답장 보냄 · 재실행 대기</span>
          <Button size="sm" variant="secondary" className="w-full" onClick={() => onReply(t.gid, "")}>답장 취소</Button>
        </div>
      ) : (
        <form className="mt-2 flex flex-col gap-1.5" onSubmit={(e) => {
          e.preventDefault();
          if (reply.trim()) { onReply(t.gid, reply); setReply(""); }
        }}>
          <textarea aria-label="에이전트에게 답장" rows={2} value={reply} onChange={(e) => setReply(e.target.value)}
            placeholder="에이전트에게 답장…" className="w-full rounded-md border border-border bg-surface px-2 py-1.5 text-xs text-text-main" />
          <Button type="submit" size="sm" className="w-full" disabled={!reply.trim()}>답장하고 재실행</Button>
        </form>
      ))}
    </details>
  );
}

export function TicketCard({ t, s, I, projects, actions, inMilestoneView, repoBadge, activity }: Props) {
  const { onAssign, onSkip, onApprove, onOverride, onReply, onDrop, onPause, onResume } = actions;
  const blocked = BLOCKED_COLUMN.stages.includes(t.stage);
  const isActiveRun = ACTIVE_RUN_STAGES.includes(t.stage);
  // Match the inbox's first eligible project (settings order, with 미분류 last).
  const blockedProject = blocked ? projects?.find((p) => inProject(s, I, t, p)) : undefined;
  const activeRunProject = isActiveRun ? projects?.find((p) => inProject(s, I, t, p)) : undefined;
  const canDrop = DROPPABLE.includes(t.stage) && (t.stage !== "blocked" || !t.reply || t.milestone_kind_blocked);
  const dropButton = (
    <ConfirmButton
      fullWidth
      size="sm"
      variant="secondary"
      message="이 작업을 그만두고 티켓을 건너뜀으로 옮길까요? 에이전트 터미널을 닫고 리뷰·머지 대상에서 빠져요. 워크트리는 청소기가 곧 지우고(커밋 안 된 변경 포함), 원격 브랜치와 PR은 남아요. 원본 티켓을 닫으려면 직접 처리하세요."
      confirmLabel="그만두기"
      onConfirm={() => onDrop(t.gid)}
    >
      그만두기
    </ConfirmButton>
  );
  const run = (I.runBy[t.gid] || []).at(-1);
  const isPaused = t.stage === "blocked" && run?.block_reason === "paused";
  const showPauseBtn = isActiveRun;
  const showResumeBtn = isPaused && !t.reply;
  const pr = [...(I.prBy[t.gid] || [])].sort((a, b) => b.number - a.number)[0];
  // the AI review of the current head, same as the host check (release.approval_target); tp check failures
  // (source 'check') show as the check badges
  const verdict = pr?.head_ai_verdict;
  const verdictInfo = verdict ? VERDICT[verdict] : undefined;
  const rule = pr ? s.meta.rules?.[pr.repo] : undefined;
  // a milestone subtask merges into its milestone branch (automatically once the AI approves; milestone.py)
  const msBase = pr?.base?.startsWith("milestone/") ? pr.base : null;
  // staging approval: any repo whose deploy rule has a staging branch and the `staging` mode
  const stg = rule?.staging && rule.modes.includes("staging") ? (msBase ?? rule.staging.branch) : null;
  const blockError = t.milestone_error || t.staging_config_error;
  const milestoneError = blockError || pr?.staging_deploy_error;
  const okReview = !milestoneError && t.stage === "reviewed" && pr?.state === "OPEN" && verdict === "approve";
  const approvable = !!stg && okReview;
  const baseOk = pr?.base === stg;
  const conflict = pr?.state === "OPEN" && pr.mergeable === "CONFLICTING";
  // tp check gate of the head (release.approval_target); the owner's override with a reason applies to that head only
  const overridden = !!t.check_override && !!pr && t.check_override_sha === pr.head_sha;
  const gate = overridden ? null : (pr?.checks?.gate ?? null);
  const approvalShown = approvable && baseOk && !conflict;
  // AI said blocked/changes on the head: the owner can approve that head with a reason (TP-99, release.request_approval)
  const canOverrideReview =
    !milestoneError && !!stg && pr?.state === "OPEN" && baseOk && !conflict && !gate &&
    // blocked: escalate_rework handed the fix loop to the owner; a rule violation (pipeline.VIOLATION) is not approvable
    (t.stage === "reviewed" || t.stage === "rework" || (t.stage === "blocked" && !run?.ws_comment?.startsWith("BLOCKED: 규칙 위반"))) &&
    (verdict === "blocked" || verdict === "changes");
  // failed (or uncheckable) head: the owner can send it to the AI review anyway; the approval itself comes after
  const canIgnore =
    !!gate && pr?.state === "OPEN" && !approvalShown && t.stage !== "approving" &&
    (pr.checks?.state === "fail" || pr.checks?.state === "error");
  const mergeMsg = (
    <>
      PR #{pr?.number}을 <b>{stg}</b>에 머지할까요?{" "}
      {msBase
        ? "마일스톤 PR과 함께 staging으로 가요. 승인하지 않아도 AI가 괜찮다고 하면 자동으로 머지돼요."
        : rule?.train
        ? "머지되면 다음 평일 10:00 프로덕션 배포에 포함돼요."
        : stg === rule?.prod.branch
          ? "머지되면 바로 프로덕션에 배포돼요."
          : "프로덕션은 배포 페이지에서 내보내요."}
    </>
  );
  const options =
    t.stage === "needs_repo"
      ? reposFor(s, t.project_gid).map((r) => ({ v: r.repo!, l: `${r.repo} (${r.role})` }))
      : t.stage === "unmapped"
        ? s.repos.map((r) => ({ v: r.name, l: r.name }))
        : null;
  const showFallback = blocked && !blockedProject;
  const milestoneOf = t.parent_gid && (t.in_milestone || isMs(t.gid)) ? t.parent_gid : null;
  const showMilestoneLink = !inMilestoneView && !!milestoneOf;
  const hasActions = Boolean(
    (canOverrideReview && verdictInfo) ||
    (canIgnore && gate) ||
    options ||
    approvalShown ||
    t.stage === "approving" ||
    showFallback ||
    blockedProject ||
    activeRunProject ||
    showPauseBtn ||
    showResumeBtn ||
    showMilestoneLink ||
    canDrop ||
    PENDING.includes(t.stage) ||
    t.stage === "skipped",
  );

  return (
    <Card className="flex min-h-44 flex-col wrap-anywhere p-3.5">
      <div className="flex flex-wrap items-center gap-1.5 text-xs font-medium text-text-muted">
        <a href={t.url} target="_blank" rel="noreferrer" className="break-all text-primary hover:text-primary-700 hover:underline">
          {t.key}
        </a>
        <StageBadge stage={t.stage} />
        {t.due_on && <span className={isOverdue(t.due_on) ? "text-danger-700" : ""}>{t.due_on}</span>}
        {repoBadge && ticketRepos(s, I, t).map((r) => <Badge key={r} status="draft">{r}</Badge>)}
      </div>
      <div title={t.name} className="mt-1.5 line-clamp-2 min-h-10 text-sm font-semibold leading-5 text-text-main">{t.name}</div>
      {pr && (
        <div className="mt-1.5 flex flex-wrap items-center gap-1.5 text-xs">
          <a href={pr.url} target="_blank" rel="noreferrer" className="text-primary hover:text-primary-700 hover:underline">
            PR #{pr.number}
          </a>
          <Badge status={pr.state === "MERGED" ? "success" : pr.state === "OPEN" ? "info" : "draft"}>{pr.state.toLowerCase()}</Badge>
          {!!pr.is_draft && <Badge>draft</Badge>}
          {verdictInfo && <Badge status={verdictInfo[1]}>{verdictInfo[0]}</Badge>}
          {conflict && <Badge status="danger">{pr.base ?? "base"} 충돌</Badge>}
          <CheckBadges checks={pr.checks} />
        </div>
      )}
      {isActiveRun && run?.stall && (
        <div
          data-testid="run-stall-warning"
          className="mt-2 space-y-0.5 rounded-lg border border-warning-200 bg-warning-50 px-2.5 py-2 text-xs text-warning-800"
        >
          <Badge status="warning" className="gap-1">
            <AlertTriangle className="h-3 w-3 shrink-0" aria-hidden />
            정체 의심 · {run.stall.reason}
          </Badge>
          {run.stall.detail && (
            <p className="truncate text-[11px] leading-4 text-warning-800" title={run.stall.detail}>
              {run.stall.detail}
            </p>
          )}
        </div>
      )}
      {isActiveRun && (activity || run) && (
        <ActiveRunActivity activity={activity} startedFallback={run?.created_at} />
      )}
      {hasActions && (
        <div className="mt-auto flex flex-col gap-1.5 pt-2.5">
          {canOverrideReview && verdictInfo && (
            <OverrideForm
              gate={`AI 판정: ${verdictInfo[0]}`}
              label="사유 적고 승인…"
              confirmLabel="예외 승인"
              placeholder="AI 판정과 달리 승인하는 사유…"
              message={
                <>
                  {mergeMsg} 이 커밋({pr?.head_sha?.slice(0, 7)})에만 적용되고, PR 코멘트에도 남겨요.
                </>
              }
              onConfirm={(reason) => onApprove(t.gid, false, undefined, reason)}
            />
          )}
          {canIgnore && gate && (
            <OverrideForm
              gate={gate}
              label="사유 적고 검사 무시…"
              confirmLabel="검사 무시"
              message={
                <>
                  이 커밋({pr?.head_sha?.slice(0, 7)})은 에이전트에게 돌려보내지 않고 AI 리뷰로 넘어가요. 머지는 AI '괜찮음' 판정
                  뒤 승인 버튼으로 해요.
                </>
              }
              onConfirm={(reason) => onOverride(t.gid, reason)}
            />
          )}
          {options && (
            <Select size="sm" className="w-full" defaultValue="" onChange={(e) => e.target.value && onAssign(t.gid, e.target.value)}>
              <option value="">{t.stage === "needs_repo" ? "레포 선택…" : "레포 지정…"}</option>
              {options.map((o) => (
                <option key={o.v} value={o.v}>
                  {o.l}
                </option>
              ))}
            </Select>
          )}
          {approvalShown && !gate && (
            <ConfirmButton
              fullWidth
              size="sm"
              message={mergeMsg}
              confirmLabel="머지 승인"
              onConfirm={() => onApprove(t.gid, false)}
            >
              {stg} 머지 승인
            </ConfirmButton>
          )}
          {approvalShown && gate && (
            <>
              <Button size="sm" className="w-full" disabled>
                {stg} 머지 승인
              </Button>
              <OverrideForm
                gate={gate}
                label="사유 적고 예외 승인…"
                confirmLabel="예외 승인"
                message={mergeMsg}
                onConfirm={(reason) => onApprove(t.gid, false, reason)}
              />
            </>
          )}
          {t.stage === "approving" && (
            <Button size="sm" variant="secondary" className="w-full" onClick={() => onApprove(t.gid, true)}>
              취소
            </Button>
          )}
          {showFallback && <BlockedCardFallback t={t} reason={blockError || run?.ws_comment} onReply={onReply} />}
          {showResumeBtn && (
            <Button size="sm" className="w-full" onClick={() => onResume(t.gid)}>
              <Play className="h-3.5 w-3.5" aria-hidden /> 이어서 실행
            </Button>
          )}
          {showPauseBtn && (
            <Button
              size="sm"
              variant={run?.stall ? "primary" : "secondary"}
              className="w-full"
              onClick={() => onPause(t.gid)}
            >
              <Pause className="h-3.5 w-3.5" aria-hidden /> 일시정지
            </Button>
          )}
          {blockedProject && (
            <a href={blockedTicketHref(blockedProject.id, t.gid)} className="ui-button ui-button-sm ui-button-primary w-full">
              {isPaused ? "상세/개입 열기" : "막힘 채팅 열기"}
            </a>
          )}
          {activeRunProject && (
            <a href={blockedTicketHref(activeRunProject.id, t.gid)} className="ui-button ui-button-sm ui-button-secondary w-full">
              상세/개입 열기
            </a>
          )}
          {showMilestoneLink && milestoneOf && (
            <a
              href={`#milestones/${encodeURIComponent(milestoneOf)}`}
              className={`ui-button ui-button-sm ${t.stage === "ms_hold" ? "ui-button-primary" : "ui-button-secondary"} w-full`}
            >
              마일스톤 열기
            </a>
          )}
          {canDrop && dropButton}
          {PENDING.includes(t.stage) && (
            <Button size="sm" variant="secondary" className="w-full" onClick={() => onSkip(t.gid, true)}>
              건너뛰기
            </Button>
          )}
          {t.stage === "skipped" && (
            <Button size="sm" variant="secondary" className="w-full" onClick={() => onSkip(t.gid, false)}>
              다시 대기열로
            </Button>
          )}
        </div>
      )}
    </Card>
  );
}

export function MilestoneCard({ group }: { group: BoardMilestoneGroup }) {
  const repoBadges = formatRepoBadges(group.repos);
  return (
    <Card className="flex min-h-44 flex-col wrap-anywhere p-3.5">
      <div className="flex flex-wrap items-center gap-1.5 text-xs font-medium text-text-muted">
        {group.url ? (
          <a href={group.url} target="_blank" rel="noreferrer" className="break-all text-primary hover:text-primary-700 hover:underline">
            {group.key}
          </a>
        ) : (
          <span>{group.key}</span>
        )}
        <StageBadge stage={group.stage} />
        {group.dueOn && <span className={isOverdue(group.dueOn) ? "text-danger-700" : ""}>{group.dueOn}</span>}
      </div>
      <div title={group.title} className="mt-1.5 line-clamp-2 min-h-10 text-sm font-semibold leading-5 text-text-main">
        {group.title}
      </div>
      {repoBadges.length > 0 && (
        <div className="mt-1.5 flex flex-wrap items-center gap-1.5">
          {repoBadges.map(({ repo, label }) => (
            <Badge key={repo} status="draft" title={repo}>
              {label}
            </Badge>
          ))}
        </div>
      )}
      <div className="mt-auto flex flex-col gap-1.5 pt-2.5">
        <a
          href={`#milestones/${encodeURIComponent(group.parentGid)}`}
          className={`ui-button ui-button-sm ${group.stage === "ms_hold" ? "ui-button-primary" : "ui-button-secondary"} w-full`}
        >
          마일스톤 열기
        </a>
      </div>
    </Card>
  );
}
