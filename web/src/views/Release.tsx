import { Fragment, useEffect, useState } from "react";
import { AlertTriangle, ChevronDown, ChevronRight } from "lucide-react";
import Markdown from "react-markdown";
import remarkGfm from "remark-gfm";
import { Badge, Button, Card, SegmentedControl, Switch, cn, type ButtonProps } from "../ui";
import { ConfirmButton } from "../components/ConfirmButton";
import { StageBadge } from "../components/StageBadge";
import { Table } from "../components/Table";
import { LIVE_RELEASE, ago, latestPr, liveReleaseOf, pendingItems, type Status } from "../lib";
import { md } from "../components/markdown";
import { BUMP_OPTIONS, previewNextVersion, releaseBump, supportsVersionBump } from "./releaseHelpers";
import type { DeployRequest, DiffItem, Mode, PR, Release as Rel, Rule, StagingDiff, State, Ticket, VersionBump } from "../types";

const REL_STATUS: Record<Rel["status"], [string, Status]> = {
  requested: ["요청됨", "info"],
  running: ["진행 중", "info"],
  pending: ["대기", "info"],
  deploying: ["배포 확인 중", "info"],
  done: ["완료", "success"],
  aborted: ["중단", "warning"],
  failed: ["실패", "danger"],
  empty: ["배포할 것 없음", "draft"],
  cancelled: ["취소", "draft"],
};
const MODE_HELP: [Mode, string][] = [
  ["staging", "리뷰 끝난 PR을 staging(테스트 서버)에 머지. staging 브랜치가 없고 preview_label이 있는 저장소는 프리뷰 슬롯"],
  ["direct", "staging을 건너뛰고 티켓을 바로 프로덕션으로"],
  ["promote", "이미 staging에 있는 PR 하나를 프로덕션으로 (커밋 cherry-pick)"],
  ["all", "staging에 쌓인 것 전체를 프로덕션으로"],
];
const DIFF_VERDICT: Record<StagingDiff["verdict"], [string, Status]> = {
  ready: ["배포 가능", "success"],
  building: ["staging 빌드 중", "info"],
  broken: ["staging 빌드 실패", "danger"],
  none: ["차이 없음", "draft"],
  error: ["비교 실패", "danger"],
};
const NOTE_LEVEL: Record<"ok" | "check" | "hold", [string, Status]> = {
  ok: ["AI: 배포 추천", "success"],
  check: ["AI: 확인 필요", "warning"],
  hold: ["AI: 보류", "danger"],
};
const BUMP_STATUS: Record<VersionBump, Status> = {
  patch: "draft",
  minor: "info",
  major: "warning",
};
const fmt = (v: string) =>
  new Date(v).toLocaleString("ko-KR", { month: "numeric", day: "numeric", weekday: "short", hour: "2-digit", minute: "2-digit" });
const link = "text-primary hover:text-primary-700 hover:underline";
const Code = ({ children }: { children: React.ReactNode }) => (
  <code className="rounded bg-grey-100 px-1.5 py-0.5 text-xs font-semibold text-text-main">{children}</code>
);

function DeployConfirmButton({
  rule,
  currentVersion,
  renderMessage,
  confirmLabel = "확인",
  onConfirm,
  className,
  children,
  ...props
}: ButtonProps & {
  rule?: Rule;
  currentVersion?: string | null;
  renderMessage: (bump: VersionBump) => React.ReactNode;
  confirmLabel?: string;
  onConfirm: (bump: VersionBump) => void;
}) {
  const [asking, setAsking] = useState(false);
  const [bump, setBump] = useState<VersionBump>("patch");
  const versionable = supportsVersionBump(rule);

  useEffect(() => {
    if (!asking) return;
    const id = setTimeout(() => {
      setAsking(false);
      setBump("patch");
    }, 30000);
    return () => clearTimeout(id);
  }, [asking]);

  if (!asking) {
    return (
      <Button
        {...props}
        className={className}
        onClick={() => {
          setBump("patch");
          setAsking(true);
        }}
      >
        {children}
      </Button>
    );
  }

  const nextVersion = versionable ? previewNextVersion(currentVersion, bump) : null;
  const bumpHelp = rule?.prod.release
    ? bump === "patch"
      ? "기본값: minor/major 라벨 없이 patch로 릴리즈해요"
      : `배포 PR에 '${bump}' 라벨을 자동으로 붙여요`
    : "package.json 버전을 선택한 단위로 올려요";

  return (
    <div className={cn("rounded-lg border border-primary-200 bg-primary-50 p-2.5", className)}>
      <p className="text-xs leading-relaxed text-text-main">{renderMessage(bump)}</p>
      {versionable && (
        <div className="mt-2 rounded-md border border-primary-200 bg-surface p-2">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <span className="text-xs font-semibold text-text-main">버전 올림</span>
            {currentVersion && nextVersion && (
              <code className="rounded border border-primary-200 bg-primary-50 px-1.5 py-0.5 text-xs font-semibold text-primary-700">
                {currentVersion} → {nextVersion}
              </code>
            )}
          </div>
          <SegmentedControl
            aria-label="버전 올림"
            size="xs"
            className="mt-1.5"
            options={BUMP_OPTIONS}
            value={bump}
            onChange={setBump}
          />
          <p className="mt-1 text-xs text-text-muted">{bumpHelp}</p>
        </div>
      )}
      <div className="mt-2 flex gap-2">
        <Button
          size="sm"
          disabled={props.disabled}
          onClick={() => {
            const chosen = bump;
            setAsking(false);
            setBump("patch");
            onConfirm(chosen);
          }}
        >
          {confirmLabel}
        </Button>
        <Button
          size="sm"
          variant="secondary"
          onClick={() => {
            setAsking(false);
            setBump("patch");
          }}
        >
          취소
        </Button>
      </div>
    </div>
  );
}

interface Props {
  s: State;
  onHold: (hold: boolean) => void;
  onDeploy: (request: DeployRequest) => void;
  onCancelDeploy: (id: number) => void;
}

function flow(r: Rule) {
  return [r.staging?.branch, r.via, r.prod.branch].filter(Boolean) as string[];
}
function flowLabel(r: Rule) {
  return flow(r).join(" → ");
}
function directFlowLabel(r: Rule, pr: PR, mode: "direct" | "promote") {
  const parts: string[] = [];
  if (mode === "promote" && r.staging?.branch) parts.push(r.staging.branch);
  else parts.push(`PR #${pr.number}`);
  if (r.via) parts.push(r.via);
  parts.push(r.prod.branch);
  return parts.join(" → ");
}
function pipelineStatus(pipeline: string): Status {
  const p = pipeline.toLowerCase();
  if (p === "green" || p === "success" || p === "passed") return "success";
  if (p === "red" || p === "failed" || p === "error" || p === "broken") return "danger";
  if (p === "running" || p === "pending" || p === "building") return "info";
  return "draft";
}
function verifyText(r: Rule) {
  const p = r.prod;
  const parts = [p.pipeline ? `CodePipeline ${p.pipeline}` : p.workflow ? `GitHub Actions ${p.workflow}` : p.release ? "GitHub Release" : "확인 방법 없음"];
  if (p.ecs) parts.push("ECS 롤아웃");
  if (p.smoke?.length) parts.push(`스모크 ${p.smoke.length}개`);
  return parts.join(" + ");
}
type ImpactChip = { label: string; status: Status; icon?: "warning" };
function DeployImpactChips({ chips }: { chips: ImpactChip[] }) {
  return (
    <span className="flex flex-wrap items-center gap-1.5">
      {chips.map((c) => (
        <Badge key={`${c.status}-${c.label}`} status={c.status}>
          {c.icon === "warning" && <AlertTriangle className="h-3 w-3 shrink-0" aria-hidden />}
          {c.label}
        </Badge>
      ))}
    </span>
  );
}

function itemLine(i: DiffItem, github: string) {
  const pr = i.number ? (
    <a href={`https://github.com/${github}/pull/${i.number}`} target="_blank" rel="noreferrer" className={link}>#{i.number}</a>
  ) : (
    <a href={`https://github.com/${github}/commit/${i.sha}`} target="_blank" rel="noreferrer" className={link}>{i.sha.slice(0, 7)}</a>
  );
  return (
    <li key={i.sha} className={`flex gap-2 text-xs ${i.live ? "text-text-muted line-through" : "text-text-main"}`}>
      <span className="shrink-0">{pr}</span>
      {i.kind === "ticket" && i.url ? (
        <a href={i.url} target="_blank" rel="noreferrer" className={`shrink-0 ${link}`}>{i.key}</a>
      ) : (
        <span className="shrink-0 text-text-muted">{i.kind === "pr" ? "PR" : i.kind === "commit" ? "직접 커밋" : "머지"}</span>
      )}
      <span className="min-w-0">{i.title || i.msg}</span>
    </li>
  );
}

export function Release({ s, onHold, onDeploy, onCancelDeploy }: Props) {
  const [openDiffNotes, setOpenDiffNotes] = useState<Record<string, boolean>>({});
  const [openDiffItems, setOpenDiffItems] = useState<Record<string, boolean>>({});
  const [openDiffHotfixes, setOpenDiffHotfixes] = useState<Record<string, boolean>>({});
  const [confirmHold, setConfirmHold] = useState<boolean | null>(null);
  const toggleDiffNote = (repo: string) => setOpenDiffNotes((prev) => ({ ...prev, [repo]: !prev[repo] }));
  const toggleDiffItems = (repo: string) => setOpenDiffItems((prev) => ({ ...prev, [repo]: !prev[repo] }));
  const toggleDiffHotfixes = (repo: string) => setOpenDiffHotfixes((prev) => ({ ...prev, [repo]: !prev[repo] }));
  const rules = s.meta.rules ?? {};
  const modes = s.meta.modes ?? ({} as Record<Mode, string>);
  const rel = s.meta.settings.release as { at: string } | undefined;
  const releaseAt = rel?.at ?? "10:00";
  const hold = s.meta.release_hold;
  useEffect(() => {
    if (confirmHold === null) return;
    if (confirmHold === hold) {
      setConfirmHold(null);
      return;
    }
    const id = setTimeout(() => setConfirmHold(null), 15000);
    return () => clearTimeout(id);
  }, [confirmHold, hold]);
  const live = s.releases.filter((r) => LIVE_RELEASE.includes(r.status));
  const history = s.releases.filter((r) => !LIVE_RELEASE.includes(r.status));
  const trainRepos = Object.entries(rules).filter(([, r]) => r.train).map(([n]) => n);
  const trainFlows = [...new Set(
    trainRepos
      .map((name) => rules[name])
      .filter((r): r is Rule => Boolean(r))
      .map((r) => flowLabel(r))
      .filter(Boolean),
  )];
  const stagedCount = (name: string) => s.staged_pr_urls[name]?.length ?? 0;
  const tickets = new Map(s.tickets.map((t) => [t.gid, t]));
  const prsByUrl = new Map(s.prs.map((pr) => [pr.url, pr]));
  const diffs = (s.staging_diffs ?? []).filter((d) => d.verdict !== "none");
  const diffsByRepo = new Map((s.staging_diffs ?? []).map((d) => [d.repo, d]));
  const repoVersions = s.meta.repo_versions ?? {};
  const allButton = (name: string, r: Rule, label = "staging 전체 → prod") => {
    if (!r.modes.includes("all") || !r.staging) return null;
    const busyAll = s.releases.some((x) => x.repo === name && x.mode === "all" && LIVE_RELEASE.includes(x.status));
    const repoDiff = diffsByRepo.get(name);
    const directCommitCount = repoDiff && repoDiff.verdict !== "error"
      ? pendingItems(repoDiff).filter((i) => i.kind === "commit").length
      : null;
    const chips: ImpactChip[] = [
      { label: flowLabel(r), status: "info" },
      { label: `PR ${stagedCount(name)}건`, status: "draft" },
      directCommitCount !== null
        ? { label: `직접 커밋 ${directCommitCount}건`, status: directCommitCount > 0 ? "warning" : "draft" }
        : { label: "직접 커밋 포함 가능", status: "warning" },
    ];
    if (r.staging.pipeline) chips.push({ label: `CI ${r.staging.pipeline} 통과 시 시작`, status: "draft" });
    if (r.version || r.prod.release) chips.push({ label: "버전 태그", status: "info" });
    chips.push({ label: "자동 롤백 없음", status: "warning", icon: "warning" });
    const msg = <DeployImpactChips chips={chips} />;
    if (supportsVersionBump(r)) {
      return (
        <DeployConfirmButton
          size="sm"
          variant="secondary"
          disabled={busyAll}
          rule={r}
          currentVersion={repoVersions[name]}
          renderMessage={() => msg}
          confirmLabel="전체 배포"
          onConfirm={(bump) => onDeploy({ mode: "all", repo: name, bump })}
        >
          {label}
        </DeployConfirmButton>
      );
    }
    return (
      <ConfirmButton
        size="sm"
        variant="secondary"
        disabled={busyAll}
        message={msg}
        confirmLabel="전체 배포"
        onConfirm={() => onDeploy({ mode: "all", repo: name })}
      >
        {label}
      </ConfirmButton>
    );
  };

  const reviewed = s.tickets.flatMap((t) => {
    if (t.completed || t.milestone_error || t.stage !== "reviewed") return [];
    const pr = latestPr(s, t.gid);
    const approved = pr?.state === "OPEN" && (rules[pr.repo] || pr.staging_deploy_error)
      && pr.head_verdict === "approve";
    return approved ? [{ t, pr, staged: false }] : [];
  });
  const staged = Object.values(s.staged_pr_urls).flat().flatMap((url) => {
    const pr = prsByUrl.get(url);
    const t = pr && tickets.get(pr.ticket_gid);
    return pr && t ? [{ t, pr, staged: true }] : [];
  });
  const cands = [...reviewed, ...staged].sort((a, b) =>
    Number(a.staged) - Number(b.staged) || a.pr.repo.localeCompare(b.pr.repo) || b.pr.number - a.pr.number);

  const ticketButtons = (t: Ticket, pr: PR, staged: boolean) => {
    if (!staged && pr.staging_deploy_error)
      return <span className="text-xs text-danger-700">{pr.staging_deploy_error}</span>;
    const r = rules[pr.repo];
    if (!r) return <span className="text-xs text-text-muted">{pr.direct_deploy_error ?? "이 레포 규칙이 없어요"}</span>;
    const busy = !!liveReleaseOf(s, t.gid);
    const out: React.ReactNode[] = [];
    if (!staged) {
      if (r.modes.includes("staging") && r.staging && pr.base === r.staging.branch)
        out.push(
          <ConfirmButton key="stg" size="sm" variant="secondary" disabled={busy}
            message={
              <DeployImpactChips
                chips={[
                  { label: `PR #${pr.number} → ${r.staging.branch}`, status: "info" },
                  { label: "5분 내 머지", status: "draft" },
                ]}
              />
            }
            confirmLabel="staging 머지" onConfirm={() => onDeploy({ mode: "staging", ticket: t.gid })}>
            {r.staging.branch} 머지
          </ConfirmButton>,
        );
      else if (r.modes.includes("staging") && r.preview_label)
        out.push(
          <ConfirmButton key="pv" size="sm" variant="secondary" disabled={busy}
            message={
              <DeployImpactChips
                chips={[
                  { label: `PR #${pr.number}`, status: "info" },
                  { label: `라벨: ${r.preview_label}`, status: "draft" },
                  { label: "이전 프리뷰 대체", status: "warning", icon: "warning" },
                ]}
              />
            }
            confirmLabel="프리뷰 배포" onConfirm={() => onDeploy({ mode: "staging", ticket: t.gid })}>
            프리뷰
          </ConfirmButton>,
        );
      if (r.modes.includes("direct") && !pr.direct_deploy_error) {
        const plain = pr.base === r.target && !r.version;
        const directChips: ImpactChip[] = [
          { label: directFlowLabel(r, pr, "direct"), status: "info" },
          { label: "PR 1건", status: "draft" },
          ...(plain ? [] : [{ label: "cherry-pick", status: "draft" as Status }]),
          ...(r.version || r.prod.release ? [{ label: "버전 태그", status: "info" as Status }] : []),
          { label: "자동 롤백 없음", status: "warning", icon: "warning" },
        ];
        const directMsg = <DeployImpactChips chips={directChips} />;
        if (supportsVersionBump(r)) {
          out.push(
            <DeployConfirmButton
              key="dir"
              size="sm"
              disabled={busy}
              rule={r}
              currentVersion={repoVersions[pr.repo]}
              renderMessage={() => directMsg}
              confirmLabel="prod 배포"
              onConfirm={(bump) => onDeploy({ mode: "direct", ticket: t.gid, bump })}
            >
              prod 직행
            </DeployConfirmButton>,
          );
        } else {
          out.push(
            <ConfirmButton key="dir" size="sm" disabled={busy}
              message={directMsg}
              confirmLabel="prod 배포" onConfirm={() => onDeploy({ mode: "direct", ticket: t.gid })}>
              prod 직행
            </ConfirmButton>,
          );
        }
      }
    }
    if (staged && r.modes.includes("promote")) {
      if (pr.awaiting_milestone_round)
        return <span className="text-xs text-text-muted">다음 마일스톤 PR 머지 대기</span>;
      const promoteChips: ImpactChip[] = [
        { label: directFlowLabel(r, pr, "promote"), status: "info" },
        { label: `PR #${pr.number}`, status: "draft" },
        { label: "cherry-pick", status: "draft" },
        ...(r.version || r.prod.release ? [{ label: "버전 태그", status: "info" as Status }] : []),
        { label: "자동 롤백 없음", status: "warning", icon: "warning" },
      ];
      const promoteMsg = <DeployImpactChips chips={promoteChips} />;
      if (supportsVersionBump(r)) {
        out.push(
          <DeployConfirmButton
            key="pro"
            size="sm"
            disabled={busy}
            rule={r}
            currentVersion={repoVersions[pr.repo]}
            renderMessage={() => promoteMsg}
            confirmLabel="prod 반영"
            onConfirm={(bump) => onDeploy({ mode: "promote", ticket: t.gid, pr_url: pr.url, bump })}
          >
            prod 반영
          </DeployConfirmButton>,
        );
      } else {
        out.push(
          <ConfirmButton key="pro" size="sm" disabled={busy}
            message={promoteMsg}
            confirmLabel="prod 반영" onConfirm={() => onDeploy({ mode: "promote", ticket: t.gid, pr_url: pr.url })}>
            prod 반영
          </ConfirmButton>,
        );
      }
    }
    if (out.length) return <div className="flex flex-wrap gap-1.5">{out}</div>;
    return <span className="text-xs text-text-muted">{pr.direct_deploy_error ?? "이 레포 규칙에 없는 방식"}</span>;
  };

  return (
    <>
      <div className="mb-6">
        <div className="flex flex-wrap items-center gap-2">
          <h1 className="text-xl font-bold text-text-main sm:text-2xl">배포</h1>
          <Badge status="draft">요청 → 5분 내 실행</Badge>
          <Badge status="info">반영 확인 시 자동 완료</Badge>
          <Badge status="warning">
            <AlertTriangle className="h-3 w-3 shrink-0" aria-hidden />
            자동 롤백 없음
          </Badge>
        </div>
        <div className="mt-2.5 flex flex-wrap items-center gap-1.5">
          {MODE_HELP.map(([m, help]) => (
            <span
              key={m}
              title={help}
              className="inline-flex items-center gap-1 rounded-full border border-border bg-surface px-2.5 py-0.5 text-xs font-medium text-text-muted"
            >
              <span className="font-semibold text-text-main">{modes[m] ?? m}</span>
            </span>
          ))}
        </div>
      </div>

      <section className="mb-8">
        <div className="mb-3 flex flex-wrap items-baseline justify-between gap-2">
          <h2 className="text-base font-bold text-text-main sm:text-lg">staging에 있고 프로덕션에 없는 것</h2>
          <span className="text-xs text-text-muted">마지막 비교 {ago(s.meta.last_diff_scan)} · 10분마다 (tp tick "ticket-pilot: staging diff")</span>
        </div>
        {diffs.length ? (
          <Table head={["레포", "상태", "변경 요약", "상세", "배포"]}>
            {diffs.map((d) => {
              const r = rules[d.repo];
              const items = JSON.parse(d.items_json || "[]") as DiffItem[];
              const pending = pendingItems(d);
              const liveN = items.filter((i) => i.live).length;
              const kinds = (k: string) => pending.filter((i) => i.kind === k).length;
              const [vl, vs] = DIFF_VERDICT[d.verdict];
              const noteFresh = !!d.note_md && d.note_head === d.staging_head;
              const noteOpen = !!openDiffNotes[d.repo] && !!d.note_md;
              const itemsOpen = !!openDiffItems[d.repo] && items.length > 0;
              const hasHotfixes = !!d.hotfixes && d.hotfixes > 0;
              const hotfixOpen = !!openDiffHotfixes[d.repo] && hasHotfixes;
              const expanded = noteOpen || itemsOpen || hotfixOpen;
              const ticketN = kinds("ticket");
              const prN = kinds("pr");
              const commitN = kinds("commit");
              return (
                <Fragment key={d.repo}>
                  <tr>
                    <td className="whitespace-nowrap font-bold text-text-main">{d.repo}</td>
                    <td className="min-w-[10rem]">
                      <div className="flex flex-wrap items-center gap-1.5">
                        <Badge status={pending.length || d.verdict === "error" ? vs : "draft"}>
                          {pending.length || d.verdict === "error" ? vl : "새로 나갈 것 없음"}
                        </Badge>
                        {d.note_level && noteFresh && <Badge status={NOTE_LEVEL[d.note_level][1]}>{NOTE_LEVEL[d.note_level][0]}</Badge>}
                        {d.note_md && !noteFresh && <Badge status="draft">AI 메모는 이전 staging 기준</Badge>}
                      </div>
                    </td>
                    <td className="min-w-[18rem]">
                      <div className="flex flex-wrap items-center gap-1.5">
                        {d.verdict === "error" ? (
                          <span className="text-xs font-medium text-danger-700">{d.error}</span>
                        ) : (
                          <>
                            <a
                              href={`https://github.com/${d.github}/compare/${d.prod_branch}...${d.staging_branch}`}
                              target="_blank"
                              rel="noreferrer"
                              className="inline-flex items-center rounded-full bg-grey-100 px-2.5 py-0.5 text-xs font-semibold text-primary hover:bg-primary-50 hover:underline"
                            >
                              {d.prod_branch}...{d.staging_branch}
                            </a>
                            <Badge status="draft">커밋 {d.ahead ?? 0}</Badge>
                            <Badge status={ticketN > 0 ? "info" : "draft"}>티켓 {ticketN}</Badge>
                            <Badge status="draft">PR {prN}</Badge>
                            {commitN > 0 && <Badge status="warning">직접 커밋 {commitN}</Badge>}
                            {liveN > 0 && <Badge status="success">반영됨 {liveN}</Badge>}
                            {d.oldest_at && <Badge status="draft">가장 오래됨 {ago(d.oldest_at)}</Badge>}
                            {d.pipeline && <Badge status={pipelineStatus(d.pipeline)}>CI {d.pipeline}</Badge>}
                          </>
                        )}
                        {hasHotfixes && (
                          <button
                            type="button"
                            aria-expanded={hotfixOpen}
                            onClick={() => toggleDiffHotfixes(d.repo)}
                            className="inline-flex cursor-pointer items-center gap-1 rounded-full border border-warning-300 bg-warning-100 px-2.5 py-0.5 text-xs font-semibold text-warning-800 transition-colors hover:bg-warning-200 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-warning-400"
                          >
                            <AlertTriangle className="h-3 w-3 shrink-0" aria-hidden />
                            <span>{d.prod_branch} 전용 +{d.hotfixes}</span>
                            {hotfixOpen ? <ChevronDown className="h-3 w-3 shrink-0" aria-hidden /> : <ChevronRight className="h-3 w-3 shrink-0" aria-hidden />}
                          </button>
                        )}
                        {!!d.via_ahead && (
                          <Badge status="warning">
                            <AlertTriangle className="h-3 w-3 shrink-0" aria-hidden />
                            {r?.via ?? "via"} 미반영 +{d.via_ahead}
                          </Badge>
                        )}
                      </div>
                    </td>
                    <td className="whitespace-nowrap">
                      {d.note_md || items.length > 0 ? (
                        <div className="flex flex-wrap items-center gap-1.5">
                          {d.note_md && (
                            <Button
                              size="sm"
                              variant="secondary"
                              aria-expanded={noteOpen}
                              onClick={() => toggleDiffNote(d.repo)}
                              className="gap-1"
                            >
                              {noteOpen ? <ChevronDown className="h-3.5 w-3.5" aria-hidden /> : <ChevronRight className="h-3.5 w-3.5" aria-hidden />}
                              <span>AI 메모 ({ago(d.note_at)})</span>
                            </Button>
                          )}
                          {items.length > 0 && (
                            <Button
                              size="sm"
                              variant="secondary"
                              aria-expanded={itemsOpen}
                              onClick={() => toggleDiffItems(d.repo)}
                              className="gap-1"
                            >
                              {itemsOpen ? <ChevronDown className="h-3.5 w-3.5" aria-hidden /> : <ChevronRight className="h-3.5 w-3.5" aria-hidden />}
                              <span>포함 항목 {items.length}</span>
                            </Button>
                          )}
                        </div>
                      ) : (
                        <span className="text-xs text-text-muted">-</span>
                      )}
                    </td>
                    <td className="min-w-[12rem]">
                      {pending.length > 0 && r ? (
                        <div className="flex flex-col items-start gap-1.5">
                          <span className="text-xs text-text-muted">{r.train ? `평일 ${rel?.at} 자동 배포 대상` : "자동 배포 없음"}</span>
                          {allButton(d.repo, r)}
                        </div>
                      ) : (
                        <span className="text-xs text-text-muted">-</span>
                      )}
                    </td>
                  </tr>
                  {expanded && (
                    <tr>
                      <td colSpan={5} className="bg-grey-50">
                        <div className="flex flex-col gap-3">
                          {hotfixOpen && hasHotfixes && (
                            <div className="rounded-lg border border-warning-200 bg-warning-50 px-3.5 py-2.5">
                              <div className="flex flex-wrap items-center justify-between gap-2">
                                <div className="flex flex-wrap items-center gap-1.5">
                                  <span className="inline-flex items-center gap-1 text-xs font-semibold text-warning-800">
                                    <AlertTriangle className="h-3.5 w-3.5 shrink-0" aria-hidden />
                                    {d.prod_branch} 전용 커밋 +{d.hotfixes}개
                                  </span>
                                  <Badge status="warning">staging 미반영</Badge>
                                  <Badge status="draft">배포 전 충돌 확인</Badge>
                                </div>
                                <a
                                  href={`https://github.com/${d.github}/compare/${d.staging_branch}...${d.prod_branch}`}
                                  target="_blank"
                                  rel="noreferrer"
                                  className={`text-xs font-semibold ${link}`}
                                >
                                  GitHub에서 핫픽스 커밋 비교 ↗
                                </a>
                              </div>
                            </div>
                          )}
                          {noteOpen && d.note_md && (
                            <div className="rounded-lg border border-border bg-surface px-3.5 py-2.5">
                              <p className="mb-1.5 text-xs font-semibold text-text-main">AI 메모 ({ago(d.note_at)})</p>
                              <div data-md className="text-xs leading-relaxed text-text-main wrap-anywhere [&>:first-child]:mt-0 [&>:last-child]:mb-0">
                                <Markdown remarkPlugins={[remarkGfm]} components={md}>{d.note_md}</Markdown>
                              </div>
                            </div>
                          )}
                          {itemsOpen && items.length > 0 && (
                            <div className="rounded-lg border border-border bg-surface px-3.5 py-2.5">
                              <p className="mb-1.5 text-xs font-semibold text-text-main">포함 항목 {items.length}</p>
                              <ul className="flex flex-col gap-1">{items.map((i) => itemLine(i, d.github))}</ul>
                            </div>
                          )}
                        </div>
                      </td>
                    </tr>
                  )}
                </Fragment>
              );
            })}
          </Table>
        ) : (
          <Card className="p-5 text-center text-sm text-text-muted">
            {s.meta.last_diff_scan ? "모든 레포의 staging이 프로덕션과 같아요." : "아직 비교 전이에요. 자동화(tp tick)가 10분마다 비교해요."}
          </Card>
        )}
      </section>

      {live.length > 0 && (
        <section className="mb-8">
          <h2 className="mb-3 text-base font-bold text-text-main sm:text-lg">진행 중</h2>
          <Table head={["#", "방식", "레포", "대상", "단계", "요청", ""]}>
            {live.map((r) => {
              const prs = JSON.parse(r.prs_json || "[]") as { url: string; number: number; key: string; title: string }[];
              const [label, status] = REL_STATUS[r.status];
              const relBump = releaseBump(r);
              const showBump = relBump && (relBump !== "patch" || supportsVersionBump(rules[r.repo]) || Boolean(r.version));
              return (
                <tr key={r.id}>
                  <td className="whitespace-nowrap text-text-muted">{r.id}</td>
                  <td className="whitespace-nowrap">
                    {r.mode ? modes[r.mode] ?? r.mode : "평일 자동 배포"}
                    {r.version ? ` v${r.version}` : ""}
                    {showBump && <Badge status={BUMP_STATUS[relBump]} className="ml-1.5">{relBump}</Badge>}
                  </td>
                  <td className="whitespace-nowrap">{r.repo}</td>
                  <td>
                    {r.ticket_gid && (
                      <a href={tickets.get(r.ticket_gid)?.url} target="_blank" rel="noreferrer" className={`mr-2 ${link}`}>
                        {tickets.get(r.ticket_gid)?.key ?? r.ticket_gid}
                      </a>
                    )}
                    {(!r.ticket_gid || r.mode === "promote") && prs.map((p) => (
                      <a key={p.url} href={p.url} target="_blank" rel="noreferrer" className={`mr-2 whitespace-nowrap ${link}`} title={`${p.key} ${p.title}`}>
                        #{p.number}
                      </a>
                    ))}
                    {r.release_pr_url && (
                      <a href={r.release_pr_url} target="_blank" rel="noreferrer" className={`ml-2 ${link}`}>#{r.release_pr_url.split("/").pop()}</a>
                    )}
                  </td>
                  <td>
                    <Badge status={status} className="mr-1.5 whitespace-nowrap">{label}</Badge>
                    <span className="text-xs text-text-muted">{r.step}</span>
                  </td>
                  <td className="whitespace-nowrap text-text-muted">{ago(r.requested_at || r.started_at)}</td>
                  <td>
                    {(r.status === "requested" || (r.status === "pending" && !r.mode)) && (
                      <ConfirmButton
                        size="sm"
                        variant="secondary"
                        message={
                          <DeployImpactChips
                            chips={
                              r.mode
                                ? [
                                    { label: "배포 요청 취소", status: "warning", icon: "warning" },
                                    { label: r.repo, status: "draft" },
                                  ]
                                : [
                                    { label: "오늘 자동 배포 취소", status: "warning", icon: "warning" },
                                    { label: "PR은 staging 유지", status: "draft" },
                                  ]
                            }
                          />
                        }
                        confirmLabel={r.mode ? "요청 취소" : "배포 취소"}
                        onConfirm={() => onCancelDeploy(r.id)}
                      >
                        취소
                      </ConfirmButton>
                    )}
                  </td>
                </tr>
              );
            })}
          </Table>
        </section>
      )}

      <section className="mb-8">
        <h2 className="mb-3 text-base font-bold text-text-main sm:text-lg">티켓 배포</h2>
        {cands.length ? (
          <Table head={["티켓", "제목", "레포", "PR", "배포"]}>
            {cands.map(({ t, pr, staged }) => (
              <tr key={pr.url}>
                <td className="whitespace-nowrap">
                  <a href={t.url} target="_blank" rel="noreferrer" className={link}>{t.key}</a>
                  <div className="mt-1"><StageBadge stage={t.stage} /></div>
                </td>
                <td className="min-w-[220px]">{t.name}</td>
                <td className="whitespace-nowrap text-text-muted">{pr.repo}</td>
                <td className="whitespace-nowrap">
                  <a href={pr.url} target="_blank" rel="noreferrer" className={link}>#{pr.number}</a>
                  <span className="ml-1 text-xs text-text-muted">→ {pr.base}</span>
                </td>
                <td className="min-w-[220px]">{ticketButtons(t, pr, staged)}</td>
              </tr>
            ))}
          </Table>
        ) : (
          <Card className="p-5 text-center text-sm text-text-muted">AI 리뷰 "괜찮음"을 받았거나 배포를 기다리는 staging PR이 여기에 나와요.</Card>
        )}
      </section>

      <section className="mb-8">
        <h2 className="mb-3 text-base font-bold text-text-main sm:text-lg">레포별 규칙</h2>
        <div className="grid grid-cols-1 gap-3 md:grid-cols-2 2xl:grid-cols-3">
          {Object.entries(rules).map(([name, r]) => {
            const chain = flow(r);
            return (
              <Card key={name} className="flex flex-col gap-2.5 px-5 py-4">
                <div className="flex flex-wrap items-center gap-1.5">
                  <p className="mr-1 text-sm font-bold text-text-main">{name}</p>
                  {chain.length > 1 && <Badge status="draft">{chain.join(" → ")}</Badge>}
                  {r.train && <Badge status="info">평일 {releaseAt}</Badge>}
                  {r.prod.release && <Badge>GitHub Release</Badge>}
                  {r.version && <Badge>버전 태그</Badge>}
                  <Badge status="draft">{r.merge}</Badge>
                </div>
                <div className="flex flex-wrap items-center gap-1.5 text-xs text-text-muted">
                  {chain.map((b, i) => (
                    <span key={b} className="flex items-center gap-1.5">
                      {i > 0 && <span>→</span>}
                      <Code>{b}</Code>
                      {b === r.prod.branch && <span>(prod)</span>}
                      {r.staging && b === r.staging.branch && <span>(테스트)</span>}
                    </span>
                  ))}
                  {!r.staging && r.preview_label && <span>· 테스트: PR 라벨 <Code>{r.preview_label}</Code></span>}
                </div>
                <p className="text-xs text-text-muted">반영 확인: {verifyText(r)}</p>
                <div className="flex flex-wrap gap-1">
                  {r.modes.map((m) => <Badge key={m} status="success">{modes[m] ?? m}</Badge>)}
                </div>
                {r._note && <p className="text-xs text-text-muted">{r._note}</p>}
                {r.modes.includes("all") && r.staging && (
                  <div className="mt-auto flex items-center justify-between gap-2 pt-1">
                    <span className="text-xs text-text-muted">{r.staging.branch} 대기 PR {stagedCount(name)}</span>
                    {allButton(name, r)}
                  </div>
                )}
              </Card>
            );
          })}
        </div>
      </section>

      <section className="mb-8">
        <div className="mb-3 flex flex-wrap items-center justify-between gap-2">
          <div className="flex flex-wrap items-center gap-2">
            <h2 className="text-base font-bold text-text-main sm:text-lg">평일 자동 배포</h2>
            {trainRepos.length > 0 ? (
              <>
                {trainFlows.map((label) => (
                  <Badge key={label} status="draft">{label}</Badge>
                ))}
                <Badge status="info">평일 {releaseAt}</Badge>
                <Badge status="warning">미승인 커밋 시 중단</Badge>
                {trainRepos.map((repo) => (
                  <Badge key={repo} status="draft">{repo}</Badge>
                ))}
              </>
            ) : (
              <Badge status="draft">대상 레포 없음</Badge>
            )}
          </div>
          <Switch
            checked={hold}
            label={hold ? "배포 보류 중" : "배포 보류"}
            aria-label="평일 자동 배포 보류"
            onChange={(next) => setConfirmHold((prev) => (prev !== null ? null : next))}
          />
        </div>
        {confirmHold !== null && confirmHold !== hold && (
          <div className="mb-3 flex flex-wrap items-center justify-between gap-2 rounded-lg border border-primary-200 bg-primary-50 px-3.5 py-2.5">
            <DeployImpactChips
              chips={[
                ...trainFlows.map((label) => ({ label, status: "draft" as Status })),
                ...(trainRepos.length > 0 ? [{ label: `평일 ${releaseAt}`, status: "info" as Status }] : []),
                confirmHold
                  ? { label: "자동 배포 보류", status: "warning", icon: "warning" }
                  : { label: "자동 배포 재개", status: "success" },
              ]}
            />
            <div className="flex gap-2">
              <Button
                size="sm"
                onClick={() => {
                  const next = confirmHold;
                  setConfirmHold(null);
                  onHold(next);
                }}
              >
                {confirmHold ? "보류" : "보류 해제"}
              </Button>
              <Button size="sm" variant="secondary" onClick={() => setConfirmHold(null)}>
                취소
              </Button>
            </div>
          </div>
        )}
        <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
          <Card className="px-5 py-4">
            <p className="text-xs font-medium text-text-muted">다음 배포</p>
            <p className={`mt-1 text-2xl font-extrabold tracking-tight ${hold ? "text-text-muted line-through" : "text-text-main"}`}>{fmt(s.meta.next_release_at)}</p>
            <p className="mt-1 text-xs text-text-muted">{hold ? "보류 중 · 해제 시 재개" : `${releaseAt} 기준 5분 주기 실행`}</p>
          </Card>
          <Card className="px-5 py-4">
            <p className="text-xs font-medium text-text-muted">자동 배포 레포의 staging 대기 PR</p>
            <p className="mt-1 text-2xl font-extrabold tracking-tight text-primary">
              {trainRepos.reduce((total, name) => total + stagedCount(name), 0)}
            </p>
            <p className="mt-1 text-xs text-text-muted">머지 진행 중 {s.tickets.filter((t) => t.stage === "approving").length} · 진행·대기 PR 포함</p>
          </Card>
        </div>
      </section>

      <section>
        <h2 className="mb-3 text-base font-bold text-text-main sm:text-lg">배포 이력</h2>
        {history.length ? (
          <Table head={["날짜", "방식", "레포", "상태", "포함 PR", "배포 PR", "사유", "완료"]}>
            {history.map((r) => {
              const prs = JSON.parse(r.prs_json || "[]") as { url: string; number: number; key: string; title: string }[];
              const [label, status] = REL_STATUS[r.status];
              const relBump = releaseBump(r);
              const showBump = relBump && (relBump !== "patch" || supportsVersionBump(rules[r.repo]) || Boolean(r.version));
              return (
                <tr key={r.id}>
                  <td className="whitespace-nowrap">{r.day}</td>
                  <td className="whitespace-nowrap">
                    {r.mode ? modes[r.mode] ?? r.mode : "평일 자동"}
                    {r.version ? ` v${r.version}` : ""}
                    {showBump && <Badge status={BUMP_STATUS[relBump]} className="ml-1.5">{relBump}</Badge>}
                  </td>
                  <td className="whitespace-nowrap">{r.repo || "-"}</td>
                  <td><Badge status={status} className="whitespace-nowrap">{label}</Badge></td>
                  <td>
                    {prs.map((p) => (
                      <a key={p.url} href={p.url} target="_blank" rel="noreferrer" className={`mr-2 whitespace-nowrap ${link}`} title={`${p.key} ${p.title}`}>
                        #{p.number}
                      </a>
                    ))}
                  </td>
                  <td className="whitespace-nowrap">
                    {r.release_pr_url ? <a href={r.release_pr_url} target="_blank" rel="noreferrer" className={link}>#{r.release_pr_url.split("/").pop()}</a> : "-"}
                  </td>
                  <td className="text-text-muted">{r.reason || ""}</td>
                  <td className="whitespace-nowrap text-text-muted">{r.finished_at ? ago(r.finished_at) : "-"}</td>
                </tr>
              );
            })}
          </Table>
        ) : (
          <Card className="p-5 text-center text-sm text-text-muted">아직 배포 이력이 없어요.</Card>
        )}
      </section>
    </>
  );
}
