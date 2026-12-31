import { useState } from "react";
import { Check, ChevronDown, ChevronRight, Plus } from "lucide-react";
import type { ExternalMilestoneSubtask, OtherSubtasksConflict } from "../api";
import { globalChatHref, projectHref } from "../app/navigation";
import { ACTIVE_RUN_STAGES, useRunsActivity } from "../app/runActivity";
import { Badge, Button, Card, cn } from "../ui";
import { ConfirmButton } from "../components/ConfirmButton";
import { DevServerPanel } from "../components/DevServer";
import { StageBadge } from "../components/StageBadge";
import { TicketCard, type BoardActions } from "../components/TicketCard";
import { MILESTONE_COLS, ago, busySubtasks, byDue, inProject, milestoneRepo, milestones, type Index, type Milestone } from "../lib";
import type { Project, Stage, State } from "../types";

interface Props {
  s: State;
  I: Index;
  projects: Project[] | null;
  sub: string;
  canGoBack?: boolean;
  actions: BoardActions;
  onMilestoneDone: (parent: string, cancel: boolean, force?: boolean) => Promise<OtherSubtasksConflict | null> | undefined;
  onReload: () => void;
}

const colOf = (stage: Stage) => MILESTONE_COLS.findIndex((c) => c.stages.includes(stage));
const counts = (m: Milestone) => MILESTONE_COLS.map((_, i) => m.subtasks.filter((t) => colOf(t.stage) === i).length);
const isMsTerminal = (stage: Stage) => stage === "done" || stage === "closed";
const isSubtaskTerminal = (stage: Stage) => stage === "done" || stage === "closed" || stage === "skipped";
/** @testonly */
export const isMilestoneVisible = (m: Milestone) => m.subtasks.length > 0 || m.ms.length > 0;
/** @testonly */
export const isMilestoneFinished = (m: Milestone) =>
  (m.ms.length > 0 || m.subtasks.length > 0)
  && m.ms.every((t) => isMsTerminal(t.stage))
  && m.subtasks.every((t) => isSubtaskTerminal(t.stage));

function Progress({ m }: { m: Milestone }) {
  const n = counts(m);
  const total = m.subtasks.length;
  const done = n[MILESTONE_COLS.length - 1] ?? 0;
  return (
    <div>
      <div className="h-2 overflow-hidden rounded-full bg-grey-200">
        <div className="h-full rounded-full bg-success-500" style={{ width: total ? `${(done / total) * 100}%` : "0%" }} />
      </div>
      <div className="mt-2 flex flex-wrap gap-x-3 gap-y-1 text-xs text-text-muted">
        {MILESTONE_COLS.map((c, i) => (
          <span key={c.title} className={i === 2 && n[i] ? "font-semibold text-danger-700" : ""}>
            {c.title} <b className="font-semibold text-text-main">{n[i]}</b>
          </span>
        ))}
      </div>
    </div>
  );
}

function RepoBadges({ m }: { m: Milestone }) {
  if (!m.ms.length) return <span className="text-xs text-text-muted">아직 투입된 하위작업이 없어요</span>;
  return (
    <div className="flex flex-wrap items-center gap-1.5 text-xs font-medium text-text-muted">
      {m.ms.map((t) => (
        <span key={t.gid} className="flex items-center gap-1">
          {milestoneRepo(t.gid).split("_").at(-1)} <StageBadge stage={t.stage} />
        </span>
      ))}
    </div>
  );
}

function MilestoneCard({ m }: { m: Milestone }) {
  return (
    <a href={`#milestones/${encodeURIComponent(m.gid)}`} className="block rounded-xl focus:outline-none focus-visible:ring-2 focus-visible:ring-primary">
      <Card className="h-full p-4 transition-colors hover:border-primary">
        <div className="text-xs font-medium text-text-muted">{m.project || "-"}</div>
        <div className="my-1.5 text-base font-bold leading-snug text-text-main">{m.name}</div>
        <div className="mb-3">
          <RepoBadges m={m} />
        </div>
        <Progress m={m} />
      </Card>
    </a>
  );
}

type StepState = "done" | "current" | "pending";
interface MilestoneStep {
  label: string;
  meta: string;
  state: StepState;
}
const MS_STAGED_OR_DONE: Stage[] = ["deploying", "staged", "merged", "done"];
const MS_APPROVAL_STAGES: Stage[] = ["reviewed", "approving"];
const MS_PR_REVIEW_STAGES: Stage[] = ["agent_done", "pr_open", "rework", "conflict"];

function buildMilestoneSteps(m: Milestone, I: Index): MilestoneStep[] {
  const total = m.subtasks.length;
  const done = m.subtasks.filter((t) => colOf(t.stage) === MILESTONE_COLS.length - 1).length;
  const pct = total ? Math.round((done / total) * 100) : 0;
  const busy = busySubtasks(m, I).length;
  const open = m.ms.filter((t) => t.stage !== "closed" && t.stage !== "skipped");
  const msActive = open.length ? open : m.ms;
  const isAllFinished = m.ms.length > 0 && m.ms.every((t) => ["staged", "merged", "done", "closed", "skipped"].includes(t.stage));
  const hasDeploying = msActive.some((t) => t.stage === "deploying");
  const hasApproval = msActive.some((t) => MS_APPROVAL_STAGES.includes(t.stage));
  const hasPrReview = msActive.some(
    (t) => MS_PR_REVIEW_STAGES.includes(t.stage) || MS_APPROVAL_STAGES.includes(t.stage) || MS_STAGED_OR_DONE.includes(t.stage),
  );
  const doneMarked = msActive.some((t) => Boolean(t.ms_done_at)) || hasPrReview || isAllFinished;

  const step4: StepState = isAllFinished ? "done" : hasApproval || hasDeploying ? "current" : "pending";
  const step3: StepState = step4 !== "pending" ? "done" : doneMarked ? "current" : "pending";
  const step2: StepState = doneMarked ? "done" : total > 0 && busy === 0 && done > 0 ? "current" : "pending";
  const step1: StepState = doneMarked || (total > 0 && busy === 0 && done > 0) ? "done" : "current";

  return [
    { label: "1·하위작업 완료율", meta: total ? `${done}/${total} · ${pct}%` : "0/0", state: step1 },
    { label: "2·작업 완료", meta: doneMarked ? "완료됨" : busy > 0 ? `진행 중 ${busy}` : total > 0 ? "완료 대기" : "-", state: step2 },
    { label: "3·PR·AI 리뷰", meta: step3 === "done" ? "리뷰 완료" : step3 === "current" ? "리뷰 중" : "-", state: step3 },
    {
      label: "4·staging 승인",
      meta: isAllFinished ? "완료" : hasDeploying ? "반영 중" : hasApproval ? "승인 대기" : "-",
      state: step4,
    },
  ];
}

function MilestoneStepper({ m, I }: { m: Milestone; I: Index }) {
  const steps = buildMilestoneSteps(m, I);
  return (
    <ol aria-label="마일스톤 진행 단계" className="grid grid-cols-2 gap-2 sm:grid-cols-4">
      {steps.map((step) => (
        <li
          key={step.label}
          aria-current={step.state === "current" ? "step" : undefined}
          className={cn(
            "flex flex-col gap-1 rounded-lg border px-3 py-2",
            step.state === "done" && "border-success-200 bg-success-50",
            step.state === "current" && "border-primary-300 bg-primary-50",
            step.state === "pending" && "border-border bg-grey-50",
          )}
        >
          <span className="flex items-center gap-1.5 text-xs font-semibold">
            {step.state === "done" ? (
              <span className="inline-flex h-4 w-4 shrink-0 items-center justify-center rounded-full bg-success-500 text-white">
                <Check className="h-2.5 w-2.5" aria-hidden />
              </span>
            ) : (
              <span
                aria-hidden
                className={cn(
                  "h-2.5 w-2.5 shrink-0 rounded-full",
                  step.state === "current" ? "bg-primary" : "bg-grey-300",
                )}
              />
            )}
            <span
              className={cn(
                "truncate",
                step.state === "done" && "text-success-800",
                step.state === "current" && "text-primary-700",
                step.state === "pending" && "text-text-muted",
              )}
            >
              {step.label}
            </span>
          </span>
          <span
            className={cn(
              "pl-4 text-xs",
              step.state === "done" && "text-success-700",
              step.state === "current" && "font-medium text-primary-700",
              step.state === "pending" && "text-text-muted",
            )}
          >
            {step.meta}
          </span>
        </li>
      ))}
    </ol>
  );
}

function emptyConditionChips(source: string | undefined, tag: string): string[] {
  if (source === "github") return ["GitHub", `라벨: ${tag}`, "sub-issue 연결"];
  if (source === "asana") return ["Asana", `태그: ${tag}`, "하위 태스크 연결"];
  if (source === "notion") return ["Notion", "마일스톤 DB", "관계형 행 연결"];
  return [`라벨·태그: ${tag}`, "sub-issue·하위작업", "Notion DB"];
}

/** #milestones: milestones with my subtasks or repo milestone tickets. With project (프로젝트 마일스톤 탭, TP-88/TP-91):
 * those with a ticket in that project (same test as 전체 티켓). Completed/closed milestones live in a collapsed section. */
export function List({ s, I, project, projects }: { s: State; I?: Index; project?: Project; projects?: Project[] | null }) {
  const [showFinished, setShowFinished] = useState(false);
  const visible = milestones(s)
    .filter((m) => isMilestoneVisible(m))
    .filter((m) => !project || !I || [...m.ms, ...m.subtasks].some((t) => inProject(s, I, t, project))
      || s.tickets.some((t) => t.gid === m.gid && inProject(s, I, t, project)));
  const active = visible.filter((m) => !isMilestoneFinished(m)).sort((a, b) => a.name.localeCompare(b.name));
  const doneList = visible.filter((m) => isMilestoneFinished(m)).sort((a, b) => a.name.localeCompare(b.name));
  if (!active.length && !doneList.length) {
    const tag = String(s.meta.settings.milestone_tag || "tp-milestone");
    const uniqueSources = projects ? [...new Set(projects.map((p) => p.source).filter((src) => src && src !== "none"))] : [];
    const inferredSource = project?.source ?? (uniqueSources.length === 1 ? uniqueSources[0] : undefined);
    const chips = emptyConditionChips(inferredSource ?? undefined, tag);
    const createHref = project ? projectHref(project.id, "chat") : globalChatHref();
    return (
      <Card className="flex flex-col items-center gap-3 p-6 text-center">
        <p className="text-sm font-medium text-text-main">
          {project ? "이 프로젝트의 마일스톤이 없어요." : "아직 마일스톤이 없어요."}
        </p>
        <div className="flex flex-wrap items-center justify-center gap-1.5">
          {chips.map((label) => (
            <Badge key={label} status="draft">{label}</Badge>
          ))}
        </div>
        <Button
          size="sm"
          title="채팅에서 tp milestone create로 마일스톤을 만들어요"
          onClick={() => {
            location.hash = createHref;
          }}
        >
          <Plus className="h-4 w-4" aria-hidden />
          마일스톤 만들기
        </Button>
      </Card>
    );
  }
  return (
    <>
      {active.length > 0 ? (
        <div className="grid gap-3 md:grid-cols-2 xl:grid-cols-3">
          {active.map((m) => <MilestoneCard key={m.gid} m={m} />)}
        </div>
      ) : (
        <p className="p-4 text-center text-sm text-text-muted">진행 중인 마일스톤이 없어요.</p>
      )}
      {doneList.length > 0 && (
        <section aria-label="완료 · 닫힘 마일스톤" className="mt-6">
          <Card className="overflow-hidden">
            <button
              type="button"
              aria-expanded={showFinished}
              onClick={() => setShowFinished((v) => !v)}
              className="flex w-full cursor-pointer items-center gap-2 px-4 py-3 text-left outline-none transition-colors hover:bg-grey-50 focus-visible:ring-2 focus-visible:ring-primary-200"
            >
              {showFinished ? (
                <ChevronDown className="h-4 w-4 shrink-0 text-text-muted" aria-hidden />
              ) : (
                <ChevronRight className="h-4 w-4 shrink-0 text-text-muted" aria-hidden />
              )}
              <span className="text-sm font-bold text-text-main">완료 · 닫힘 마일스톤</span>
              <Badge status="draft">{doneList.length}</Badge>
              {!showFinished && <span className="ml-auto text-xs text-text-muted">눌러서 펼치기</span>}
            </button>
            {showFinished && (
              <div className="border-t border-border p-4">
                <div className="grid gap-3 md:grid-cols-2 xl:grid-cols-3">
                  {doneList.map((m) => <MilestoneCard key={m.gid} m={m} />)}
                </div>
              </div>
            )}
          </Card>
        </section>
      )}
    </>
  );
}

/** @testonly */
export function OtherSubtasksWarning({
  count,
  subtasks,
  submitting = false,
  onConfirm,
  onCancel,
}: {
  count: number;
  subtasks: readonly ExternalMilestoneSubtask[];
  submitting?: boolean;
  onConfirm: () => void;
  onCancel: () => void;
}) {
  return (
    <div role="alert" className="rounded-lg border border-warning-300 bg-warning-50 p-3">
      <p className="text-xs font-bold text-warning-900 sm:text-sm">다른 담당자 작업 {count}개 진행 중</p>
      <p className="mt-1 text-xs leading-relaxed text-warning-800">
        Notion에 완료되지 않은 다른 담당자(또는 tp 미추적) 하위 작업이 남아 있어요. 그래도 마일스톤 작업 완료를 진행할까요?
      </p>
      {subtasks.length > 0 && (
        <ul className="mt-2 list-disc space-y-1 pl-5 text-xs text-warning-900">
          {subtasks.map((item) => (
            <li key={item.gid}>
              {item.url ? (
                <a href={item.url} target="_blank" rel="noreferrer" className="font-medium underline hover:text-primary">
                  {item.title}
                </a>
              ) : (
                <span className="font-medium">{item.title}</span>
              )}
              {" "}
              <span className="text-warning-800">
                ({item.assignees.length ? item.assignees.join(", ") : "담당자 없음"}
                {item.status ? ` · ${item.status}` : ""})
              </span>
            </li>
          ))}
        </ul>
      )}
      <div className="mt-3 flex flex-wrap gap-2">
        <Button size="sm" loading={submitting} onClick={onConfirm}>
          그래도 작업 완료
        </Button>
        <Button size="sm" variant="secondary" disabled={submitting} onClick={onCancel}>
          취소
        </Button>
      </div>
    </div>
  );
}

/** 마일스톤 작업 완료: until the owner presses it the milestone waits in 대기 (no PR, review or staging approval) */
function DoneButton({ m, I, onMilestoneDone }: { m: Milestone; I: Index; onMilestoneDone: Props["onMilestoneDone"] }) {
  const [otherWarning, setOtherWarning] = useState<OtherSubtasksConflict | null>(null);
  const [submitting, setSubmitting] = useState(false);

  const open = m.ms.filter((t) => !t.completed && t.stage !== "closed");
  if (!open.length) return null;
  const doneAt = open.find((t) => t.ms_done_at)?.ms_done_at;
  const busy = busySubtasks(m, I);

  const submit = async (force: boolean) => {
    setSubmitting(true);
    try {
      const conflict = await onMilestoneDone(m.gid, false, force);
      if (conflict) {
        setOtherWarning(conflict);
      } else {
        setOtherWarning(null);
      }
    } finally {
      setSubmitting(false);
    }
  };

  if (doneAt)
    return (
      <div className="flex flex-wrap items-center gap-2 text-xs text-text-muted">
        <Badge status="success">작업 완료 {ago(doneAt)}</Badge>
        <Badge status="draft">하위작업 재진행 시 자동 취소</Badge>
        <Button size="sm" variant="secondary" disabled={submitting} onClick={() => void onMilestoneDone(m.gid, true)}>
          취소
        </Button>
      </div>
    );
  if (busy.length)
    return (
      <div className="flex flex-wrap items-center gap-2">
        <Button size="sm" disabled>
          마일스톤 작업 완료
        </Button>
        <Badge status="warning">진행 중 하위작업 {busy.length}개</Badge>
      </div>
    );
  if (otherWarning)
    return (
      <OtherSubtasksWarning
        count={otherWarning.count}
        subtasks={otherWarning.subtasks}
        submitting={submitting}
        onConfirm={() => void submit(true)}
        onCancel={() => setOtherWarning(null)}
      />
    );
  return (
    <ConfirmButton
      size="sm"
      loading={submitting}
      message={
        <span className="flex flex-wrap items-center gap-1.5">
          <Badge status="info">PR 오픈</Badge>
          <Badge status="info">AI 리뷰</Badge>
          <Badge status="warning">staging 별도 승인</Badge>
          <Badge status="draft">재진행 시 자동 취소</Badge>
        </span>
      }
      confirmLabel="작업 완료"
      onConfirm={() => void submit(false)}
    >
      마일스톤 작업 완료
    </ConfirmButton>
  );
}

/** @testonly */
export function milestoneBackLabel(canGoBack: boolean): string {
  return canGoBack ? "← 돌아가기" : "← 마일스톤 목록";
}

/** @testonly */
export function navigateMilestoneBack(
  canGoBack: boolean,
  goBack: () => void = () => window.history.back(),
  goToList: () => void = () => {
    location.hash = "#milestones";
  },
): "back" | "list" {
  if (canGoBack) {
    goBack();
    return "back";
  }
  goToList();
  return "list";
}

function Detail({ m, ...p }: Props & { m: Milestone }) {
  const { s, I } = p;
  const hasActiveSubtask = m.subtasks.some((t) => ACTIVE_RUN_STAGES.includes(t.stage));
  const runActivities = useRunsActivity(hasActiveSubtask);
  const canGoBack = Boolean(p.canGoBack);
  const branch = "milestone/" + (m.gid.startsWith("gh:") ? m.gid.replace(/[:/#]/g, "-").replaceAll("..", "+") : m.gid.replace(/^notion:/, ""));
  const card = (t: Milestone["subtasks"][number]) => {
    const r = (I.runBy[t.gid] || []).at(-1);
    return (
      <TicketCard
        key={t.gid}
        t={t}
        s={s}
        I={I}
        projects={p.projects}
        actions={p.actions}
        inMilestoneView
        activity={r ? (runActivities?.[String(r.id)] ?? null) : null}
      />
    );
  };
  return (
    <>
      {canGoBack ? (
        <button
          type="button"
          onClick={() => navigateMilestoneBack(true)}
          className="cursor-pointer text-sm font-medium text-primary hover:text-primary-700 hover:underline"
        >
          {milestoneBackLabel(true)}
        </button>
      ) : (
        <a href="#milestones" className="text-sm font-medium text-primary hover:text-primary-700 hover:underline">
          {milestoneBackLabel(false)}
        </a>
      )}
      <Card className="my-4 p-5">
        <div className="text-xs font-medium text-text-muted">
          {m.project || "-"} · <code>{branch}</code>
        </div>
        <h2 className="my-1.5 text-lg font-bold text-text-main sm:text-xl">
          {m.url ? (
            <a href={m.url} target="_blank" rel="noreferrer" className="hover:text-primary hover:underline">{m.name}</a>
          ) : (
            m.name
          )}
        </h2>
        <div className="mb-4">
          <MilestoneStepper m={m} I={I} />
        </div>
        <div className="mb-4">
          <RepoBadges m={m} />
        </div>
        <Progress m={m} />
        <div className="mt-4">
          <DoneButton key={m.gid} m={m} I={I} onMilestoneDone={p.onMilestoneDone} />
        </div>
      </Card>
      {m.ms.length > 0 && (
        <section className="mb-6">
          <div className="mx-1 mb-3 flex flex-wrap items-center gap-2">
            <h3 className="text-sm font-semibold text-text-main">staging으로 가는 마일스톤 PR</h3>
            <Badge status="draft">{branch} → staging</Badge>
          </div>
          <div className="grid gap-3 md:grid-cols-2 xl:grid-cols-3">{m.ms.map(card)}</div>
        </section>
      )}
      {m.ms.some((t) => !t.completed && t.stage !== "closed") && (
        <section className="mb-6">
          <div className="mx-1 mb-3 flex flex-wrap items-center gap-2">
            <h3 className="text-sm font-semibold text-text-main">dev 서버</h3>
            <Badge status="draft">{branch}</Badge>
          </div>
          <div className="grid gap-3 md:grid-cols-2 xl:grid-cols-3">
            {m.ms.filter((t) => !t.completed && t.stage !== "closed").map((t) => <DevServerPanel key={t.gid} t={t} s={s} onReload={p.onReload} />)}
          </div>
        </section>
      )}
      <div className="flex items-start gap-3 overflow-x-auto pb-2">
        {MILESTONE_COLS.map((col) => {
          const items = m.subtasks.filter((t) => col.stages.includes(t.stage)).sort((a, b) => a.name.localeCompare(b.name) || byDue(a, b));
          return (
            <div key={col.title} className="min-w-[260px] max-w-[320px] flex-1 rounded-xl bg-grey-100 p-3">
              <h3 className="mx-1 mb-3 flex items-center justify-between text-sm font-semibold text-text-main">
                <span>{col.title}</span>
                <span className="text-xs text-text-muted">{items.length}</span>
              </h3>
              <div className="flex flex-col gap-2">
                {items.length ? items.map(card) : <p className="p-5 text-center text-sm text-text-muted">없음</p>}
              </div>
            </div>
          );
        })}
      </div>
    </>
  );
}

export function Milestones(p: Props) {
  if (!p.sub) return <List s={p.s} projects={p.projects} />;
  const m = milestones(p.s).find((x) => x.gid === p.sub);
  if (!m) {
    const canGoBack = Boolean(p.canGoBack);
    return (
      <p className="p-5 text-center text-sm text-text-muted">
        이 마일스톤을 찾지 못했어요.{" "}
        {canGoBack ? (
          <button
            type="button"
            onClick={() => navigateMilestoneBack(true)}
            className="cursor-pointer text-primary hover:underline"
          >
            돌아가기
          </button>
        ) : (
          <a href="#milestones" className="text-primary hover:underline">
            목록으로
          </a>
        )}
      </p>
    );
  }
  return <Detail m={m} {...p} />;
}
