import { useMemo, useState } from "react";
import { ArrowDown, ArrowUp, Play, Plus, RefreshCw, Trash2, X } from "lucide-react";
import { Badge, Button, Input, Switch, cn } from "../../ui";
import { apiFetch, ConfigError, postConfig, triggerGardenerProseAudit } from "../../api";
import { Select } from "../../components/Select";
import { Table } from "../../components/Table";
import { ago, type Status } from "../../lib";
import type {
  AgentModel, CheckCmd, CheckStatus, ConfigState, DeployRule, GardenInterval, GardenMode, GardenScope, RepoConf, RepoGardenConf,
  RepoInfo, State, TrialRun,
} from "../../types";
import { AgentFields, hasAgentOverride } from "./AgentFields";
import { AgentInstructions, type InstructionFileEditor } from "./AgentInstructions";
import { AgentPreview } from "./AgentPreview";
import { AgentPriorityTrail, Block, Check, CheckRow, Key, Row, Section, UnitInput, areaCls, inputCls, numCls, selectCls } from "./Form";
import { SaveBar } from "./SaveBar";
import type { SectionDef, SectionGroup } from "./Sectioned";
import { Skills } from "./Skills";
import { useAgentModels, useConfigDraft, useRepoInfo } from "./useConfig";
import { num, same, text } from "./values";

const TRIAL: Record<TrialRun["status"], [string, Status]> = {
  running: ["실행 중", "info"],
  pass: ["통과", "success"],
  fail: ["실패", "danger"],
  error: ["실행 못 함", "warning"],
};
const RESULT: Record<CheckStatus, Status> = {
  running: "info",
  ci_pending: "info",
  pass: "success",
  flaky: "warning",
  fail: "danger",
  timeout: "danger",
  error: "warning",
};

// Project settings own the links. The server omits depends_on when the last dependency is removed.
const toRepoDraft = ({ links: _links, depends_on, garden, ...rest }: RepoConf) => ({
  ...rest,
  depends_on: depends_on ?? null,
  garden: garden ?? null,
});
type RepoDraft = ReturnType<typeof toRepoDraft>;

const DEFAULT_GARDEN: RepoGardenConf = {
  enabled: false,
  mode: "propose",
  interval: "weekly",
  max_prs: 1,
  min_occurrences: 2,
  min_merged_prs: 1,
  scope: ["findings", "checks", "reverts"],
  prose_audit: false,
};
const GARDEN_MODES: { value: GardenMode; label: string }[] = [
  { value: "propose", label: "제안 승인 후 발행 (propose)" },
  { value: "auto_ticket", label: "자동 티켓 발행 (auto_ticket)" },
];
const GARDEN_INTERVALS: { value: GardenInterval; label: string }[] = [
  { value: "daily", label: "매일 (daily)" },
  { value: "weekly", label: "매주 (weekly)" },
  { value: "biweekly", label: "격주 (biweekly)" },
  { value: "monthly", label: "매월 (monthly)" },
];
const GARDEN_SCOPES: { value: GardenScope; label: string }[] = [
  { value: "findings", label: "리뷰 지적 (findings)" },
  { value: "checks", label: "검사 이력 (checks)" },
  { value: "reverts", label: "리버트 커밋 (reverts)" },
];
/** @testonly */
export const gardenOf = (g: Partial<RepoGardenConf> | null | undefined): RepoGardenConf => ({
  enabled: g?.enabled ?? DEFAULT_GARDEN.enabled,
  mode: g?.mode ?? DEFAULT_GARDEN.mode,
  interval: g?.interval ?? DEFAULT_GARDEN.interval,
  max_prs: g && g.max_prs !== undefined ? g.max_prs : DEFAULT_GARDEN.max_prs,
  min_occurrences: g && g.min_occurrences !== undefined ? g.min_occurrences : DEFAULT_GARDEN.min_occurrences,
  min_merged_prs: g && g.min_merged_prs !== undefined ? g.min_merged_prs : DEFAULT_GARDEN.min_merged_prs,
  scope: Array.isArray(g?.scope) ? [...g.scope] : [...DEFAULT_GARDEN.scope],
  prose_audit: g?.prose_audit ?? DEFAULT_GARDEN.prose_audit,
});

function Basics({ d, set, info, others }: { d: RepoDraft; set: (f: (d: RepoDraft) => void) => void; info?: RepoInfo | null; others: string[] }) {
  const deps = d.depends_on ?? [];
  const available = others.filter((name) => !deps.includes(name));
  const field = (k: "path" | "github" | "worktree_base" | "description", label: string, desc?: React.ReactNode, tip?: string) => (
    <Row label={label} desc={desc} tip={tip}>
      {(id) => <Input id={id} className={inputCls} value={text(d[k])} onChange={(e) => set((x) => void (x[k] = e.target.value || null))} />}
    </Row>
  );
  return (
    <Section title="기본">
      {field("path", "경로", info && !info.path_ok ? <span className="text-danger-700">이 폴더가 없어요</span> : undefined, "이 Mac의 체크아웃 경로 (~ 사용 가능)")}
      {field("github", "GitHub", "owner/name")}
      {field("description", "설명")}
      {field("worktree_base", "워크트리 시작 브랜치", undefined, "비우면 배포 규칙의 staging(있을 때) 또는 GitHub 기본 브랜치를 사용해요.")}
      <CheckRow
        label="자동 준비"
        checked={d.auto_setup !== false}
        onChange={(v) => set((x) => void (x.auto_setup = v ? null : false))}
        extra={
          <span className="inline-flex flex-wrap items-center gap-1.5">
            <Badge status="draft" className="font-mono">.env* 복사</Badge>
            <Badge status="draft" className="font-mono">pnpm → yarn → npm</Badge>
          </span>
        }
        tip="새 워크트리에 체크아웃의 .env / .env.* 파일을 같은 위치로 복사하고(하위 폴더 포함, 기존 파일 유지), lockfile 기준으로 패키지 매니저를 골라 install 해요."
      />
      <Row label="워크트리 준비 스크립트" tip="자동 준비 다음, 에이전트 실행 전에 셸에서 실행돼요.">
        {(id) => (
          <span className="block space-y-2">
            <textarea id={id} rows={3} value={text(d.setup)} onChange={(e) => set((x) => void (x.setup = e.target.value || null))}
              placeholder={"pnpm install\ncp $TP_ROOT_PATH/.env $TP_WORKTREE_PATH/.env"} className={cn(areaCls, "font-mono")} />
            <span className="flex flex-wrap items-center gap-1.5 text-xs text-text-muted">
              <span className="inline-flex items-center gap-1 rounded-md border border-border bg-grey-50 px-2 py-0.5 font-mono text-text-main">$TP_ROOT_PATH</span>
              <span>체크아웃</span>
              <span className="inline-flex items-center gap-1 rounded-md border border-border bg-grey-50 px-2 py-0.5 font-mono text-text-main">$TP_WORKTREE_PATH</span>
              <span>새 워크트리</span>
            </span>
          </span>
        )}
      </Row>
      <Row label="dev 서버 명령" tip="마일스톤 페이지의 dev 서버예요. 비우면 package.json의 dev / start:dev / start 스크립트를 사용해요.">
        {(id) => (
          <span className="block space-y-2">
            <Input id={id} className={cn(inputCls, "font-mono")} value={text(d.dev?.cmd)} placeholder="pnpm dev --port {port}"
              onChange={(e) => set((x) => void (x.dev = devOf({ ...x.dev, cmd: e.target.value || null })))} />
            <span className="flex flex-wrap items-center gap-1.5 text-xs text-text-muted">
              <span className="inline-flex items-center rounded-md border border-border bg-grey-50 px-2 py-0.5 font-mono text-text-main">{"{port}"}</span>
              <span className="inline-flex items-center rounded-md border border-border bg-grey-50 px-2 py-0.5 font-mono text-text-main">$PORT</span>
              <span>자동 할당 포트</span>
            </span>
          </span>
        )}
      </Row>
      <Row label="dev 서버 포트" tip="비우면 스크립트, .env PORT, 프레임워크 기본값을 사용해요.">
        {(id) => (
          <Input id={id} className={numCls} inputMode="numeric" value={d.dev?.port ? String(d.dev.port) : ""}
            onChange={(e) => set((x) => void (x.dev = devOf({ ...x.dev, port: Number(e.target.value.replace(/\D/g, "")) || null })))} />
        )}
      </Row>
      <Row group label="의존 레포" desc={<Key k="depends_on" />} tip="이 레포의 staging 변경이 나가려면 먼저 프로덕션에 있어야 하는 레포예요. staging 변경 요약이 해당 프로덕션 브랜치를 확인해요.">
        {deps.length > 0 && <ul className="mb-2 flex flex-wrap gap-2">
          {deps.map((name) => (
            <li key={name} className="min-w-0">
              <Button size="sm" variant="secondary" className="max-w-full rounded-full" aria-label={`의존 레포 ${name} 제거`}
                onClick={() => set((x) => {
                  const remaining = (x.depends_on ?? []).filter((repo) => repo !== name);
                  x.depends_on = remaining.length ? remaining : null;
                })}>
                <span className="truncate">{name}</span><X className="h-4 w-4 shrink-0" aria-hidden />
              </Button>
            </li>
          ))}
        </ul>}
        <Select className="h-9 w-full sm:max-w-72" value="" disabled={!available.length} aria-label="의존 레포 추가" onChange={(e) => {
          const name = e.target.value;
          if (name) set((x) => { x.depends_on = [...(x.depends_on ?? []), name]; });
        }}>
          <option value="">{available.length ? "의존 레포 추가…" : "추가할 의존 레포가 없어요"}</option>
          {available.map((name) => <option key={name} value={name}>{name}</option>)}
        </Select>
      </Row>
    </Section>
  );
}

/** null when both fields are empty, so an untouched repo keeps no dev entry */
const devOf = (v: NonNullable<RepoConf["dev"]>): RepoConf["dev"] => {
  const out = { ...(v.cmd ? { cmd: v.cmd } : {}), ...(v.port ? { port: v.port } : {}) };
  return Object.keys(out).length ? out : null;
};

function AgentSection({ d, set, c, agentModels, modelsLoading, modelsError, agyNeonReason, onRefreshModels }: {
  d: RepoDraft; set: (f: (d: RepoDraft) => void) => void; c: ConfigState;
  agentModels: Record<string, AgentModel[]> | null; modelsLoading: boolean; modelsError: string;
  agyNeonReason: string | null; onRefreshModels: () => void;
}) {
  const g = c.config.global;
  const globalWork = g.agents?.work;
  const workPoolCount = globalWork?.mode === "pool" && Array.isArray(globalWork.pool) ? globalWork.pool.length : 0;
  const overridden = hasAgentOverride(d.agent);
  const work = workPoolCount > 0 && !overridden
    ? { label: "전역 투입 카드", tool: globalWork?.tool || String(g.agent || "codex"), poolCount: workPoolCount }
    : globalWork?.tool
      ? { label: "전역 투입 카드", tool: globalWork.tool }
      : { label: "전역 설정", tool: String(g.agent || "codex") };
  return (
    <div className="flex flex-col gap-4">
      <Section
        title="에이전트"
        tip="새로 투입하는 티켓과 수정·충돌·답장 재실행에 적용돼요. 진행 중인 에이전트는 그대로 둬요."
        aside={<Button size="sm" variant="secondary" onClick={onRefreshModels} loading={modelsLoading}><RefreshCw className="h-4 w-4" /> 모델 새로고침</Button>}
      >
        <Block>
          <AgentPriorityTrail
            poolCount={workPoolCount}
            active={overridden ? "repo" : "global"}
            tip={overridden
              ? "레포 오버라이드가 설정돼 전역 설정 대신 아래 단일 설정이 적용돼요. 모두 비우면 전역 설정을 따라요."
              : workPoolCount > 0
                ? "아래 항목을 비워 두면 작업마다 전역 랜덤 풀 후보 중 균등 랜덤으로 선택해요."
                : "아래 항목을 비워 두면 전역 설정의 투입 에이전트를 따라요."}
          />
        </Block>
        <AgentFields a={d.agent || {}} c={c} inherit={work} agentModels={agentModels} modelsLoading={modelsLoading}
          modelsError={modelsError} agyNeonReason={agyNeonReason} onChange={(v) => set((x) => void (x.agent = v))} />
      </Section>
      <AgentPreview draft={{ agent: g.agent, agents: globalWork ? { work: globalWork } : {}, repo_agent: d.agent ?? null }} />
    </div>
  );
}

function TrialPanel({ name, c, info, infoLoading, dirty, onReload }: { name: string; c: ConfigState; info: RepoInfo | null; infoLoading: boolean; dirty: boolean; onReload: () => void }) {
  const run = c.check_runs[name];
  const [err, setErr] = useState("");
  const [log, setLog] = useState<{ title: string; body: string } | null>(null);
  const saved = c.config.repo[name];
  const enabled = (saved?.checks || []).filter((x) => !x.off).length;
  const ref = infoLoading && !info ? "확인하는 중…" : info?.base_ref || "origin/<base>";
  const start = async () => {
    setErr("");
    try {
      await postConfig("/api/config/check-run", { repo: name });
    } catch (e) {
      setErr(e instanceof ConfigError ? e.errors.join(" ") : String(e));
    }
    onReload();
  };
  const openLog = async (title: string, q: string) => {
    const r = await apiFetch(`/api/config/check-log?${q}`);
    const j = await r.json().catch(() => ({}));
    setLog({ title, body: j.log || "(로그 없음)" });
  };
  const why = saved?.ci ? "CI를 쓰는 레포는 GitHub 검사를 읽어요" : !enabled ? "켜진 검사 명령이 없어요" : dirty ? "저장한 명령으로 돌아요. 먼저 저장하세요" : "";
  return (
    <div className="rounded-lg border border-border bg-grey-50 p-3">
      <div className="flex flex-wrap items-center gap-2">
        <Button size="sm" variant="secondary" disabled={!!why || run?.status === "running"} onClick={start}>
          <Play className="h-4 w-4" /> base 브랜치에서 시험 실행
        </Button>
        <span className="text-xs text-text-muted">
          기준 <code className="font-mono">{run?.ref || ref}</code> · 저장된 켜진 검사 {enabled}개 · 백그라운드에서 돌아요
          {why && <> · {why}</>}
        </span>
      </div>
      {err && <p className="mt-2 text-sm text-danger-700">{err}</p>}
      {run ? (
        <div className="mt-3 space-y-2">
          <div className="flex flex-wrap items-center gap-2 text-sm">
            <span className="font-semibold text-text-main">마지막 결과</span>
            <Badge status={TRIAL[run.status][1]}>{TRIAL[run.status][0]}</Badge>
            <span className="text-xs text-text-muted">
              #{run.id} · {run.ref}
              {run.sha ? ` @ ${run.sha}` : ""} · {ago(run.finished_at || run.started_at)}
            </span>
            <button type="button" className="text-xs text-primary hover:underline" onClick={() => openLog(`#${run.id} 실행 로그`, `run=${run.id}`)}>
              실행 로그
            </button>
          </div>
          {run.error && <p className="text-xs text-danger-700">{run.error}</p>}
          {run.results.length > 0 && (
            <Table head={["검사", "명령", "결과", "시간", ""]}>
              {run.results.map((r) => (
                <tr key={r.name}>
                  <td className="font-semibold">{r.name}</td>
                  <td className="font-mono text-xs">{r.cmd}</td>
                  <td>
                    <Badge status={RESULT[r.status]}>{r.status}</Badge>
                  </td>
                  <td className="whitespace-nowrap text-text-muted">{Math.round(r.duration_s)}초</td>
                  <td className="text-right">
                    <button type="button" className="text-xs text-primary hover:underline" onClick={() => openLog(r.name, `run=${run.id}&name=${encodeURIComponent(r.name)}`)}>
                      로그
                    </button>
                  </td>
                </tr>
              ))}
            </Table>
          )}
        </div>
      ) : (
        <p className="mt-2 text-xs text-text-muted">아직 시험 실행한 적이 없어요.</p>
      )}
      {log && (
        <div className="mt-3">
          <div className="mb-1 flex items-center justify-between text-xs font-semibold text-text-main">
            {log.title}
            <button type="button" className="text-primary hover:underline" onClick={() => setLog(null)}>닫기</button>
          </div>
          <pre className="max-h-72 overflow-auto rounded-md border border-border bg-surface p-2 text-xs text-text-main">{log.body}</pre>
        </div>
      )}
    </div>
  );
}

type CheckMode = "none" | "local" | "ci";

const CHECK_MODE_CARDS: readonly { value: CheckMode; title: string; summary: string }[] = [
  { value: "ci", title: "GitHub CI", summary: "PR의 gh pr checks 결과 읽기" },
  { value: "local", title: "로컬 명령", summary: "PR head마다 로컬 명령 실행" },
  { value: "none", title: "검사 없음", summary: "tp 검사 없이 AI 리뷰만 진행" },
];

/** @testonly */
export const deriveCheckMode = (ci: boolean, checks: CheckCmd[]): CheckMode =>
  ci ? "ci" : checks.some((ck) => !ck.off) ? "local" : "none";

function Checks({ name, d, set, c, info, infoLoading, onReload }: { name: string; d: RepoDraft; set: (f: (d: RepoDraft) => void) => void; c: ConfigState; info: RepoInfo | null; infoLoading: boolean; onReload: () => void }) {
  const [preferLocal, setPreferLocal] = useState(false);
  const upd = (i: number, k: keyof CheckCmd, v: string | boolean) =>
    set((x) => {
      const ck = x.checks[i] as unknown as Record<string, unknown>;
      if (v === "" || v === false) delete ck[k];
      else ck[k] = v;
    });
  const move = (i: number, by: number) => set((x) => {
    const [item] = x.checks.splice(i, 1);
    if (item) x.checks.splice(i + by, 0, item);
  });
  const saved = c.config.repo[name];
  const savedChecks = saved?.checks ?? [];
  const savedEnabledCount = savedChecks.filter((ck) => !ck.off).length;
  const savedMode = deriveCheckMode(!!saved?.ci, savedChecks);
  const dirty = !same(d.checks, savedChecks) || d.ci !== !!saved?.ci;
  const mode: CheckMode = d.ci ? "ci" : preferLocal ? "local" : deriveCheckMode(d.ci, d.checks);
  const enabledCount = d.checks.filter((ck) => !ck.off).length;
  const workflows = info?.workflows ?? [];

  const appliedBadge = savedMode === "ci"
    ? { status: "info" as Status, text: "적용 중: GitHub CI" }
    : savedMode === "local"
      ? { status: "success" as Status, text: `적용 중: 로컬 명령 (${savedEnabledCount}개)` }
      : { status: "draft" as Status, text: "적용 중: 검사 없음" };

  const incompleteSavedChecks = d.checks.filter((ck) => !ck.name?.trim() || !ck.cmd?.trim()).length;

  const isBlankCheck = (ck: CheckCmd) =>
    !(ck.name?.trim() || ck.cmd?.trim() || ck.dir?.trim() || ck.reason?.trim());

  const selectMode = (next: CheckMode) => {
    if (next === "ci") {
      setPreferLocal(false);
      set((x) => {
        x.ci = true;
        x.checks = x.checks.filter((ck) => !isBlankCheck(ck));
        for (const ck of x.checks) {
          if (!ck.off) ck.off = true;
        }
      });
    } else if (next === "local") {
      setPreferLocal(true);
      set((x) => {
        x.ci = false;
      });
    } else {
      setPreferLocal(false);
      set((x) => {
        x.ci = false;
        x.checks = x.checks.filter((ck) => !isBlankCheck(ck));
        for (const ck of x.checks) {
          if (!ck.off) ck.off = true;
        }
      });
    }
  };

  return (
    <Section
      title="검사"
      tip="PR head마다 tp check가 실행하거나 읽을 검사 방식이에요. 실패하면 에이전트에게 돌려보내요."
      aside={
        <div className="flex flex-wrap items-center gap-1.5">
          <Badge status={appliedBadge.status}>{appliedBadge.text}</Badge>
          {dirty && <Badge status="warning">미저장 변경</Badge>}
        </div>
      }
    >
      <Block>
        <div className="space-y-3">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <span className="text-sm font-semibold text-text-main">
              검사 모드 <span className="ml-1 font-normal text-xs text-text-muted"><Key k="ci" /> / <Key k="checks" /></span>
            </span>
            {mode !== "local" && d.checks.length > 0 && (
              <Badge status="info">기존 로컬 명령 {d.checks.length}개 자동 보존</Badge>
            )}
          </div>
          <div role="radiogroup" aria-label="검사 모드" className="grid gap-2.5 sm:grid-cols-3">
            {CHECK_MODE_CARDS.map((opt) => {
              const selected = mode === opt.value;
              return (
                <button
                  key={opt.value}
                  type="button"
                  role="radio"
                  aria-checked={selected}
                  onClick={() => selectMode(opt.value)}
                  className={cn(
                    "flex cursor-pointer flex-col items-start gap-1 rounded-lg border p-3 text-left transition-colors",
                    selected
                      ? "border-primary bg-primary-50 text-text-main"
                      : "border-border bg-surface text-text-main hover:border-grey-300 hover:bg-grey-50",
                  )}
                >
                  <span className="flex w-full items-center justify-between gap-2">
                    <span className="text-sm font-semibold">{opt.title}</span>
                    <span
                      aria-hidden
                      className={cn(
                        "inline-flex h-4 w-4 shrink-0 items-center justify-center rounded-full border",
                        selected ? "border-primary bg-primary" : "border-grey-300 bg-surface",
                      )}
                    >
                      {selected && <span className="h-1.5 w-1.5 rounded-full bg-white" />}
                    </span>
                  </span>
                  <span className="text-xs text-text-muted">{opt.summary}</span>
                </button>
              );
            })}
          </div>
          {workflows.length > 0 && (
            <div role="status" className="flex flex-wrap items-center gap-1.5 pt-1">
              <span className="text-xs font-medium text-text-muted">감지된 워크플로</span>
              <Badge status={d.ci ? "info" : "warning"}>{d.ci ? "CI 읽는 중" : "미연동"}</Badge>
              {workflows.map((wf) => (
                <Badge key={wf} status={d.ci ? "info" : "draft"} className="font-mono">{wf}</Badge>
              ))}
            </div>
          )}
          {mode !== "local" && incompleteSavedChecks > 0 && (
            <p role="status" className="text-xs text-warning-800">
              이름 또는 명령이 비어 있는 로컬 명령이 {incompleteSavedChecks}개 있어요. <strong>로컬 명령</strong>에서 채우거나 삭제해 주세요.
            </p>
          )}
        </div>
      </Block>
      {mode === "local" && (
        <>
          <Block>
            <div className="space-y-2">
              {enabledCount === 0 && (
                <p role="status" className="rounded-lg border border-warning-200 bg-warning-50 p-3 text-xs leading-relaxed text-warning-800">
                  명령을 추가하거나 켜야 검사가 동작해요(현재 실질적으로 검사 없음)
                </p>
              )}
              {d.checks.map((ck, i) => (
                <div key={i} className={cn("rounded-lg border border-border p-2.5", ck.off && "bg-grey-50")}>
                  <div className="flex flex-wrap items-center gap-2">
                    <span className="flex flex-col">
                      <button type="button" aria-label="위로" disabled={i === 0} className="text-text-muted hover:text-text-main disabled:opacity-30" onClick={() => move(i, -1)}>
                        <ArrowUp className="h-3.5 w-3.5" />
                      </button>
                      <button type="button" aria-label="아래로" disabled={i === d.checks.length - 1} className="text-text-muted hover:text-text-main disabled:opacity-30" onClick={() => move(i, 1)}>
                        <ArrowDown className="h-3.5 w-3.5" />
                      </button>
                    </span>
                    <Input aria-label="이름" placeholder="이름" className={cn(inputCls, "w-32", ck.off && "opacity-70")} value={ck.name || ""} onChange={(e) => upd(i, "name", e.target.value)} />
                    <Input aria-label="명령" placeholder="명령 (예: pnpm run lint)" className={cn(inputCls, "min-w-[220px] flex-1 font-mono", ck.off && "opacity-70")} value={ck.cmd || ""} onChange={(e) => upd(i, "cmd", e.target.value)} />
                    <Input aria-label="dir" placeholder="dir (선택)" className={cn(inputCls, "w-28", ck.off && "opacity-70")} value={ck.dir || ""} onChange={(e) => upd(i, "dir", e.target.value)} />
                    <Switch
                      checked={!ck.off}
                      label={ck.off ? "꺼짐" : "켜짐"}
                      aria-label={ck.name?.trim() ? `${ck.name.trim()} 켜짐 여부` : `검사 ${i + 1} 켜짐 여부`}
                      onChange={(v) => {
                        setPreferLocal(true);
                        upd(i, "off", !v);
                      }}
                    />
                    <Button size="sm" variant="secondary" aria-label="검사 삭제" onClick={() => set((x) => void x.checks.splice(i, 1))}>
                      <Trash2 className="h-4 w-4" />
                    </Button>
                  </div>
                  {ck.off && (
                    <Input aria-label="꺼둔 이유" placeholder="꺼둔 이유 (예: staging에서도 이미 실패 중)" className={cn(inputCls, "mt-2")} value={ck.reason || ""} onChange={(e) => upd(i, "reason", e.target.value)} />
                  )}
                </div>
              ))}
              {!d.checks.length && <p className="text-sm text-text-muted">등록된 로컬 검사 명령이 없어요.</p>}
            </div>
            <Button size="sm" variant="secondary" className="mt-3" onClick={() => {
              setPreferLocal(true);
              set((x) => void x.checks.push({ name: "", cmd: "" }));
            }}>
              <Plus className="h-4 w-4" /> 검사 추가
            </Button>
          </Block>
          <Block>
            <TrialPanel name={name} c={c} info={info} infoLoading={infoLoading} dirty={dirty} onReload={onReload} />
          </Block>
        </>
      )}
    </Section>
  );
}

function Review({ d, set, c, info, infoLoading }: { d: RepoDraft; set: (f: (d: RepoDraft) => void) => void; c: ConfigState; info?: RepoInfo | null; infoLoading?: boolean }) {
  const g = c.config.global.review.max_rework_rounds;
  return (
    <Section title="리뷰">
      <Row label="수정 왕복 한도" desc={<Key k="review.max_rework_rounds" />} tip={`비우면 전역 값(${g})을 써요. 0 = 제한 없음.`}>
        {(id) => (
          <UnitInput
            id={id}
            unit="회"
            hint={`기본 전역 ${g} · 0 = 제한 없음`}
            placeholder={`전역 ${g}`}
            value={text(d.review.max_rework_rounds)}
            onChange={(v) => set((x) => { const n = num(v); if (n === null) delete x.review.max_rework_rounds; else x.review.max_rework_rounds = n; })}
          />
        )}
      </Row>
      <Row group label="REVIEW.md" tip="레포에 이 파일이 있으면 AI 리뷰가 따라요.">
        <div className="flex h-9 items-center">
          {infoLoading && !info ? <Badge>확인하는 중…</Badge> : info?.review_md ? <Badge status="success">있음</Badge> : <Badge status="draft">없음</Badge>}
        </div>
      </Row>
    </Section>
  );
}

function Garden({ name, d, set, c, onReload }: {
  name: string; d: RepoDraft; set: (f: (d: RepoDraft) => void) => void; c: ConfigState; onReload: () => void;
}) {
  const g = gardenOf(d.garden);
  const saved = gardenOf(c.config.repo[name]?.garden);
  const globalEnabled = !!c.config.global.garden?.enabled;
  const dirty = !same(d.garden ?? null, c.config.repo[name]?.garden ?? null);
  const [running, setRunning] = useState(false);
  const [auditErr, setAuditErr] = useState("");
  const [auditTicket, setAuditTicket] = useState<{ key: string; url: string } | null>(null);
  const setGarden = (fn: (next: RepoGardenConf) => void) =>
    set((x) => {
      const next = gardenOf(x.garden);
      fn(next);
      x.garden = next;
    });
  const toggleScope = (item: GardenScope, checked: boolean) =>
    setGarden((next) => {
      const cur = next.scope ?? [];
      next.scope = checked
        ? GARDEN_SCOPES.map((s) => s.value).filter((v) => v === item || cur.includes(v))
        : cur.filter((v) => v !== item);
    });
  const auditWhy = !saved.prose_audit
    ? "수동 /no-prose 감사 허용을 켜고 저장한 뒤 실행할 수 있어요"
    : dirty
      ? "저장한 설정으로 실행돼요. 먼저 저장하세요"
      : "";
  const runProseAudit = async () => {
    setRunning(true);
    setAuditErr("");
    setAuditTicket(null);
    try {
      const res = await triggerGardenerProseAudit(name);
      setAuditTicket({ key: res.ticket.key, url: res.ticket.url });
      onReload();
    } catch (e) {
      setAuditErr(e instanceof Error ? e.message : String(e));
    } finally {
      setRunning(false);
    }
  };
  return (
    <Section title="정원사 (Gardener)"
      desc={<>반복 실수를 주기적으로 분석해 구조적 강제 장치 도입 제안을 등록하거나 티켓을 발행해요 · <Key k="garden" /></>}
      aside={<a href={`#gardener/${encodeURIComponent(name)}`} className="text-xs font-semibold text-primary-700 hover:underline">정원사 화면에서 보기</a>}>
      {!globalEnabled && (
        <Block>
          <p role="status" className="rounded-lg border border-warning-200 bg-warning-50 p-3 text-xs leading-relaxed text-warning-800">
            전역 설정(<a href="#settings/garden" className="font-semibold underline">설정 → 정원사</a>)이 꺼져 있어서 이 레포의 정원사를 켜도 자동 실행되지 않아요.
          </p>
        </Block>
      )}
      <CheckRow label="정원사 사용" desc="이 레포에서 주기적 반복 실수 분석과 제안/티켓 발행을 허용해요"
        checked={!!g.enabled} onChange={(v) => setGarden((next) => { next.enabled = v; })} />
      <Row label="발행 모드" desc="제안 승인 후 발행(기본)은 정원사 화면에서 사람이 승인한 뒤 티켓을 발행해요. 자동 티켓 발행은 분석 직후 바로 티켓을 발행해요.">
        <Select className={selectCls} value={g.mode}
          onChange={(e) => setGarden((next) => { next.mode = e.target.value as GardenMode; })}>
          {GARDEN_MODES.map((opt) => <option key={opt.value} value={opt.value}>{opt.label}</option>)}
        </Select>
      </Row>
      <Row label="분석 주기" desc="마지막 정원사 실행 이후 이 기간이 지나야 다시 실행해요">
        <Select className={selectCls} value={g.interval}
          onChange={(e) => setGarden((next) => { next.interval = e.target.value as GardenInterval; })}>
          {GARDEN_INTERVALS.map((opt) => <option key={opt.value} value={opt.value}>{opt.label}</option>)}
        </Select>
      </Row>
      <Row label="회당 최대 발행 티켓 수" tip="한 번의 정원사 실행에서 발행할 최대 티켓 수예요.">
        {(id) => (
          <UnitInput
            id={id}
            unit="개"
            hint="1–10"
            value={text(g.max_prs)}
            onChange={(v) => setGarden((next) => { next.max_prs = num(v); })}
          />
        )}
      </Row>
      <Row label="최소 반복 PR 수" tip="서로 다른 PR에서 이 횟수 이상 반복된 실수만 티켓으로 만들어요.">
        {(id) => (
          <UnitInput
            id={id}
            unit="회"
            hint="1–20"
            value={text(g.min_occurrences)}
            onChange={(v) => setGarden((next) => { next.min_occurrences = num(v); })}
          />
        )}
      </Row>
      <Row label="최소 머지 PR 수" tip="지난 실행 이후 머지된 PR이 이 수 이상이거나 새 열린 지적이 있어야 실행해요.">
        {(id) => (
          <UnitInput
            id={id}
            unit="개"
            hint="0–100"
            value={text(g.min_merged_prs)}
            onChange={(v) => setGarden((next) => { next.min_merged_prs = num(v); })}
          />
        )}
      </Row>
      <Row group label="분석 대상" desc="하나 이상 고르세요">
        <div className="flex flex-wrap gap-x-4 gap-y-2">
          {GARDEN_SCOPES.map((item) => (
            <Check key={item.value} label={item.label} checked={g.scope.includes(item.value)}
              onChange={(checked) => toggleScope(item.value, checked)} />
          ))}
        </div>
      </Row>
      <CheckRow label="수동 /no-prose 감사 허용"
        desc="정기 실행에는 넣지 않고, 아래 버튼이나 CLI(tp gardener prose-audit)로 수동 실행할 때만 사용해요"
        checked={!!g.prose_audit} onChange={(v) => setGarden((next) => { next.prose_audit = v; })} />
      <Block>
        <div className="rounded-lg border border-border bg-grey-50 p-3">
          <div className="flex flex-wrap items-center gap-2">
            <Button size="sm" variant="secondary" disabled={!!auditWhy || running} loading={running} onClick={runProseAudit}>
              <Play className="h-4 w-4" /> /no-prose 감사 티켓 발행
            </Button>
            <span className="text-xs text-text-muted">
              {auditWhy || "AGENTS.md와 문서의 산문 규칙을 코드·체크로 승격하고 중복 문장을 정리하는 티켓을 1건 발행해요."}
            </span>
          </div>
          {auditErr && <p role="alert" className="mt-2 text-xs text-danger-700">{auditErr}</p>}
          {auditTicket && (
            <p className="mt-2 text-xs text-success-700">
              티켓 발행 완료: <a href={auditTicket.url} target="_blank" rel="noreferrer" className="font-semibold underline">{auditTicket.key}</a>
            </p>
          )}
        </div>
      </Block>
    </Section>
  );
}

function Deploy({ d, set, c, s }: { d: RepoDraft; set: (f: (d: RepoDraft) => void) => void; c: ConfigState; s: State }) {
  const r = d.deploy;
  if (!r)
    return (
      <Section title="배포">
        <Block>
        <p className="text-sm text-text-muted">배포 규칙이 없어요. 머지된 PR이 배포 대기에 머물고 Asana 완료 처리가 안 돼요.</p>
        <Button size="sm" variant="secondary" className="mt-3" onClick={() => set((x) => void (x.deploy = { merge: "merge", modes: ["direct"], prod: { branch: "main" } }))}>
          <Plus className="h-4 w-4" /> 배포 규칙 추가
        </Button>
        </Block>
      </Section>
    );
  const up = (f: (r: DeployRule) => void) => set((x) => f(x.deploy!));
  /** optional text keys: "" removes the key */
  const opt = (o: Record<string, unknown>, k: string, v: string) => (v === "" ? delete o[k] : (o[k] = v));
  const verify = r.prod.pipeline !== undefined ? "pipeline" : r.prod.workflow !== undefined ? "workflow" : r.prod.release ? "release" : "";
  const modes = r.modes ?? ["direct"];
  return (
    <Section title="배포" desc={<>이 레포의 변경이 프로덕션까지 가는 길이에요 · <Key k="deploy" /></>}>
      <Row group label="배포 방식" desc={<>배포 페이지에서 요청할 수 있는 방식 · <Key k="modes" /></>}>
        <div className="flex flex-col gap-2">
          {c.modes.map((m) => (
            <Check key={m} label={<>{m} <span className="text-text-muted">· {s.meta.modes?.[m as keyof typeof s.meta.modes] ?? ""}</span></>} checked={modes.includes(m)}
              onChange={(v) => up((x) => void (x.modes = v ? c.modes.filter((k) => k === m || modes.includes(k)) : modes.filter((k) => k !== m)))} />
          ))}
        </div>
      </Row>
      <CheckRow label="평일 배포 열차" desc={<>전역 설정의 배포 열차에 이 레포를 태워요 · <Key k="train" /></>} checked={!!r.train} onChange={(v) => up((x) => (v ? (x.train = true) : delete x.train))} />
      <CheckRow label="티켓 PR을 staging 브랜치로" desc={<Key k="pr_into_staging" />} checked={!!r.pr_into_staging} onChange={(v) => up((x) => (v ? (x.pr_into_staging = true) : delete x.pr_into_staging))} />
      <CheckRow label="staging 브랜치 사용" checked={!!r.staging} onChange={(v) => up((x) => (v ? (x.staging = { branch: "staging" }) : delete x.staging))} />
      {r.staging && (
        <>
          <Row label="staging 브랜치">
            <Input className={inputCls} value={r.staging.branch} onChange={(e) => up((x) => void (x.staging!.branch = e.target.value))} />
          </Row>
          <Row label="staging 파이프라인" desc="선택 · CodePipeline 이름">
            <Input className={inputCls} value={r.staging.pipeline ?? ""} onChange={(e) => up((x) => void opt(x.staging!, "pipeline", e.target.value))} />
          </Row>
        </>
      )}
      <Row label="중간 브랜치" desc={<>선택 · staging과 prod 사이 브랜치 (예: main) · <Key k="via" /></>}>
        <Input className={inputCls} value={r.via ?? ""} onChange={(e) => up((x) => void opt(x, "via", e.target.value))} />
      </Row>
      <Row label="prod 브랜치" desc="프로덕션이 도는 브랜치">
        <Input className={inputCls} value={r.prod.branch} onChange={(e) => up((x) => void (x.prod.branch = e.target.value))} />
      </Row>
      <Row label="반영 확인" desc="머지한 커밋이 프로덕션에 올라갔는지 무엇으로 확인할지">
        <Select className={selectCls} value={verify}
          onChange={(e) => up((x) => {
            const v = e.target.value, old = x.prod.pipeline ?? x.prod.workflow ?? "";
            delete x.prod.pipeline; delete x.prod.workflow; delete x.prod.release;
            if (v) (x.prod as Record<string, unknown>)[v] = v === "release" ? true : old;
          })}>
          <option value="pipeline">CodePipeline</option>
          <option value="workflow">GitHub Actions workflow</option>
          <option value="release">최신 GitHub Release에 포함</option>
          <option value="">확인 안 함</option>
        </Select>
      </Row>
      {(verify === "pipeline" || verify === "workflow") && (
        <Row label={verify === "pipeline" ? "prod 파이프라인" : "prod workflow 파일"}>
          <Input className={inputCls} value={text(r.prod[verify])} onChange={(e) => up((x) => void ((x.prod as Record<string, unknown>)[verify] = e.target.value))} />
        </Row>
      )}
      <Row label="머지 방식">
        <Select className={selectCls} value={r.merge ?? "merge"} onChange={(e) => up((x) => void (x.merge = e.target.value))}>
          {c.merges.map((m) => <option key={m}>{m}</option>)}
        </Select>
      </Row>
      <Row label="버전">
        <Select className={selectCls} value={r.version ?? ""} onChange={(e) => up((x) => void opt(x, "version", e.target.value))}>
          <option value="">없음</option>
          {c.versions.map((m) => <option key={m}>{m}</option>)}
        </Select>
      </Row>
      <Row label="프리뷰 라벨" desc="선택">
        <Input className={inputCls} value={r.preview_label ?? ""} onChange={(e) => up((x) => void opt(x, "preview_label", e.target.value))} />
      </Row>
      {!!(r.prod.ecs || r.prod.smoke?.length) && (
        <Block>
          <p className="text-xs text-text-muted">
            {r.prod.ecs && <>ECS 롤아웃 확인: {r.prod.ecs.cluster} / {r.prod.ecs.service}. </>}
            {r.prod.smoke?.length ? <>스모크 {r.prod.smoke.length}개: {r.prod.smoke.join(", ")}. </> : null}
            (CLI: <code className="font-mono">tp config set repo.&lt;이름&gt;.deploy.prod.ecs …</code>)
          </p>
        </Block>
      )}
      <Row label="메모">
        <textarea rows={2} value={r._note ?? ""} onChange={(e) => up((x) => void opt(x, "_note", e.target.value))} className={areaCls} />
      </Row>
      <Row group label="배포 규칙 삭제" desc="규칙이 없으면 머지된 PR이 배포 대기에 머물고 완료 처리가 안 돼요. 저장해야 지워져요.">
        <Button size="sm" variant="secondary" className="text-danger-700" onClick={() => set((x) => void (x.deploy = null))}><Trash2 className="h-4 w-4" /> 배포 규칙 삭제</Button>
      </Row>
    </Section>
  );
}

export const REPO_SECTIONS: SectionDef[] = [
  ["basics", "기본", ["path", "github", "description", "worktree_base", "auto_setup", "setup", "dev", "depends_on"]],
  ["agent", "에이전트", ["agent", "agent_instructions"]],
  ["skills", "스킬", []],
  ["checks", "검사", ["checks", "ci"]],
  ["review", "리뷰", ["review"]],
  ["garden", "정원사", ["garden"]],
  ["deploy", "배포", ["deploy"]],
];

const EMPTY_REPO: RepoConf = {
  path: null, github: null, description: null, checks: [], ci: false, review: {}, deploy: null, links: [],
};

/** Provides the selected repo's draft and one section to the project settings layout. */
export function RepoSettings({ name, c, s, shown, isDefault, instructionFile, onReload, children }: {
  name: string; c: ConfigState; s: State; shown: string; isDefault: boolean; onReload: () => void;
  instructionFile: InstructionFileEditor;
  children: (values: Pick<SectionGroup, "draft" | "original">, content: React.ReactNode) => React.ReactNode;
}) {
  const saved = c.config.repo[name] ?? EMPTY_REPO;
  const orig = useMemo(() => toRepoDraft(saved), [saved]);
  const { draft: d, edit: set, reset } = useConfigDraft(orig);
  const [checksResetCount, setChecksResetCount] = useState(0);
  const { info, loading: infoLoading, reload: reloadRepoInfo } = useRepoInfo(name, shown === "basics" || shown === "checks" || shown === "review");
  const { models: agentModels, neonReason: agyNeonReason, loading: modelsLoading, error: modelsErr, reload: reloadModels } = useAgentModels(shown === "agent");
  const handleReload = () => { onReload(); reloadRepoInfo(); };
  const content = REPO_SECTIONS.some(([key]) => key === shown) && (
    <>
      <div className="mb-3 flex flex-wrap items-center justify-between gap-x-4 gap-y-1 text-xs">
        <div className="flex min-w-0 items-center gap-2">
          <span className="truncate font-mono text-text-main" title={name}>{name}</span>
          {isDefault && <Badge className="shrink-0">기본 레포</Badge>}
        </div>
        <a href={`#history/${encodeURIComponent(name)}`} className="font-semibold text-primary-700 hover:underline">이 저장소의 변경 이력 보기</a>
      </div>
      {shown === "basics" && <Basics d={d} set={set} info={info} others={Object.keys(c.config.repo).filter((n) => n !== name)} />}
      {shown === "agent" && <div className="flex flex-col gap-4">
        <AgentSection d={d} set={set} c={c} agentModels={agentModels} modelsLoading={modelsLoading}
          modelsError={modelsErr} agyNeonReason={agyNeonReason} onRefreshModels={() => reloadModels(true)} />
        <AgentInstructions repo={name} editor={instructionFile} value={d.agent_instructions ?? ""}
          onChange={(v) => set((x) => void (x.agent_instructions = v || null))} />
      </div>}
      {shown === "skills" && <Skills repo={name} />}
      {shown === "checks" && <Checks key={`${name}:${checksResetCount}`} name={name} d={d} set={set} c={c} info={info} infoLoading={infoLoading} onReload={handleReload} />}
      {shown === "review" && <Review d={d} set={set} c={c} info={info} infoLoading={infoLoading} />}
      {shown === "garden" && <Garden name={name} d={d} set={set} c={c} onReload={handleReload} />}
      {shown === "deploy" && <Deploy d={d} set={set} c={c} s={s} />}
      <SaveBar dirty={!same(d, orig)} onReset={() => { reset(); setChecksResetCount((n) => n + 1); }} onSaved={() => { setChecksResetCount((n) => n + 1); handleReload(); }}
        run={(dry) => postConfig("/api/config", { scope: `repo.${name}`, value: d, dry_run: dry })} />
    </>
  );
  return children({ draft: d, original: orig }, content);
}
