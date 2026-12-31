import { useState } from "react";
import { Plus, Trash2 } from "lucide-react";
import { Badge, Button, Input, SegmentedControl, cn, type SegmentedOption } from "../../ui";
import { Select } from "../../components/Select";
import type { AgentAccounts, AgentConf, AgentMode, AgentModel, AgentPoolItem, ConfigState } from "../../types";
import { Block, Check, CheckRow, Row, inputCls, selectCls } from "./Form";
import { text } from "./values";

const AGENT_MODE_OPTIONS: readonly SegmentedOption<AgentMode>[] = [
  { value: "single", label: "단일 모델" },
  { value: "pool", label: "랜덤 풀" },
];

const DEFAULT_MODEL_LABELS: Record<string, string> = {
  claude: "Claude Code 설정 따름",
  codex: "~/.codex/config.toml 따름",
  agy: "Antigravity CLI 설정 따름",
};

/** True when any single-model override field is set (ignores mode/pool). */
export function hasAgentOverride(a?: AgentConf | null): boolean {
  if (!a) return false;
  return Boolean(a.tool || a.model || a.effort || a.ultracode);
}

/** Normalize a single edited pool item while always keeping its required tool. */
function cleanPoolItem(item: AgentPoolItem): AgentPoolItem {
  const out: AgentPoolItem = { tool: item.tool };
  if (item.model) out.model = item.model;
  if (item.effort) out.effort = item.effort;
  if (item.tool === "claude" && item.ultracode) out.ultracode = true;
  return out;
}

const AGY_EFFORT_SUFFIX = /-(low|medium|high|xhigh|max)$/;

/** Resolve agy pinned effort from model slug suffix (mirrors ticket_pilot/antigravity.py). */
function agyPinnedEffort(model?: string | null): string | null {
  if (!model) return null;
  const match = AGY_EFFORT_SUFFIX.exec(model);
  return match?.[1] ?? null;
}

/** @testonly Resolve the effective effort used for duplicate detection (mirrors backend pinned effort for agy). */
export function effectivePoolEffort(
  item: AgentPoolItem,
  agentModels?: Record<string, AgentModel[]> | null,
  agyModels?: AgentModel[] | null,
): string | null {
  if (item.effort) return item.effort;
  if (item.tool === "agy" && item.model) {
    const list = agyModels ?? agentModels?.agy ?? [];
    const match = list.find((m) => m.id === item.model);
    if (match?.default_effort) return match.default_effort;
    return agyPinnedEffort(item.model);
  }
  return null;
}

/** @testonly Map duplicate candidate index -> first matching candidate index using backend equivalence rules. */
export function findPoolDuplicates(
  pool: AgentPoolItem[],
  agentModels?: Record<string, AgentModel[]> | null,
  agyModels?: AgentModel[] | null,
): Map<number, number> {
  const seen = new Map<string, number>();
  const duplicates = new Map<number, number>();
  pool.forEach((item, idx) => {
    if (!item.tool) return;
    const key = JSON.stringify([
      item.tool,
      item.model || null,
      effectivePoolEffort(item, agentModels, agyModels),
      item.tool === "claude" && !!item.ultracode,
    ]);
    const first = seen.get(key);
    if (first !== undefined) duplicates.set(idx, first);
    else seen.set(key, idx);
  });
  return duplicates;
}

/** @testonly Pick a default candidate for "+ 모델 추가" that avoids duplicating existing entries when possible. */
export function pickNextPoolItem(
  existing: AgentPoolItem[],
  defaultTool: string,
  agents: string[],
  accounts?: AgentAccounts | null,
  agentModels?: Record<string, AgentModel[]> | null,
): AgentPoolItem {
  const agyModels = accounts?.tools.agy?.models;
  const isLoggedIn = (t: string) => !accounts?.tools[t] || accounts.tools[t].logged_in;
  const loggedInAgents = agents.filter(isLoggedIn);
  const orderedLoggedIn = [
    ...(loggedInAgents.includes(defaultTool) ? [defaultTool] : []),
    ...loggedInAgents.filter((t) => t !== defaultTool),
  ];
  const fallbackTool = orderedLoggedIn[0] || defaultTool || agents[0] || "codex";

  const existingKeys = new Set(
    existing.map((item) =>
      JSON.stringify([
        item.tool,
        item.model || null,
        effectivePoolEffort(item, agentModels, agyModels),
        item.tool === "claude" && !!item.ultracode,
      ]),
    ),
  );
  const hasKey = (item: AgentPoolItem) =>
    existingKeys.has(
      JSON.stringify([
        item.tool,
        item.model || null,
        effectivePoolEffort(item, agentModels, agyModels),
        item.tool === "claude" && !!item.ultracode,
      ]),
    );

  // 1. Prefer a tool whose default model isn't used yet (defaultTool first)
  for (const tool of orderedLoggedIn) {
    const candidate: AgentPoolItem = { tool };
    if (!hasKey(candidate)) return candidate;
  }
  // 2. Otherwise pick the first unused model from a logged-in tool's catalog
  for (const tool of orderedLoggedIn) {
    const list = (tool === "agy" ? agyModels : undefined) ?? agentModels?.[tool] ?? [];
    for (const model of list) {
      const candidate: AgentPoolItem = { tool, model: model.id };
      if (!hasKey(candidate)) return candidate;
    }
  }
  return { tool: fallbackTool };
}

/** @testonly An empty card inherits the next level up; pool mode and non-empty saved pools are preserved. */
export const agentOf = (n: AgentConf, allowPool = false): AgentConf | null => {
  const out: AgentConf = {};
  if (n.tool) out.tool = n.tool;
  if (n.model) out.model = n.model;
  if (n.effort) out.effort = n.effort;
  if (n.ultracode) out.ultracode = true;
  if (allowPool) {
    if (n.mode === "pool") {
      out.mode = "pool";
      out.pool = Array.isArray(n.pool) ? n.pool : [];
    } else if (Array.isArray(n.pool) && n.pool.length > 0) {
      out.mode = "single";
      out.pool = n.pool;
    }
  }
  return Object.keys(out).length ? out : null;
};

function modelHintFor(
  tool: string,
  models: AgentModel[],
  waitingModels: boolean,
  modelsError?: string,
  accounts?: AgentAccounts | null,
  agyNeonReason?: string | null,
): string | undefined {
  return {
    claude: waitingModels ? "모델 목록 불러오는 중…" : "별칭은 그 계열의 최신 모델 · 전체 이름은 직접 입력",
    codex: waitingModels ? "모델 목록 불러오는 중…"
      : modelsError ? "모델 목록을 못 불러왔어요 · 직접 입력"
        : models.length ? "codex에 로그인한 계정이 쓸 수 있는 모델 (codex debug models)" : "모델 목록을 못 불러왔어요 · 직접 입력",
    agy: waitingModels ? "모델 목록 불러오는 중…"
      : accounts?.tools.agy?.neon_reason || agyNeonReason || "연결된 Antigravity 계정의 모델 (agy models)",
  }[tool];
}

function PoolItemRow({
  index,
  item,
  duplicateOf,
  c,
  accounts,
  agentModels,
  modelsLoading,
  modelsError,
  agyNeonReason,
  onChange,
  onRemove,
}: {
  index: number;
  item: AgentPoolItem;
  duplicateOf?: number;
  c: ConfigState;
  accounts?: AgentAccounts | null;
  agentModels?: Record<string, AgentModel[]> | null;
  modelsLoading?: boolean;
  modelsError?: string;
  agyNeonReason?: string | null;
  onChange: (next: AgentPoolItem) => void;
  onRemove: () => void;
}) {
  const tool = item.tool;
  const models = (tool === "agy" ? accounts?.tools.agy?.models : undefined) ?? agentModels?.[tool] ?? [];
  const waitingModels = !!modelsLoading && !models.length;
  const listed = models.find((m) => m.id === item.model);
  const [typingTool, setTypingTool] = useState<string | null>(null);
  const customModel = typingTool === tool || (!waitingModels && !!item.model && !listed);
  const efforts = listed?.efforts?.length ? listed.efforts : c.agent_efforts[tool] || [];
  const out = (x: string) => !!accounts?.tools[x] && !accounts.tools[x].logged_in;
  const isLoggedOut = out(tool);
  const pinnedEffort = tool === "agy" ? listed?.default_effort || agyPinnedEffort(item.model) : null;
  const hasPinnedEffort = !!pinnedEffort;
  const defaultHint = pinnedEffort ? `이 모델 기본값 ${pinnedEffort}` : undefined;
  const hint = modelHintFor(tool, models, waitingModels, modelsError, accounts, agyNeonReason);

  const pickTool = (nextTool: string) => {
    setTypingTool(null);
    onChange(cleanPoolItem({ tool: nextTool }));
  };
  const pickModel = (v: string) => {
    if (v === "__typed") { setTypingTool(tool); return; }
    setTypingTool(null);
    const m = models.find((x) => x.id === v);
    const ok = m?.efforts?.length ? m.efforts : c.agent_efforts[tool] || [];
    const nextEffort = item.effort && (!ok.includes(item.effort) || (tool === "agy" && m?.default_effort))
      ? null
      : item.effort;
    onChange(cleanPoolItem({ ...item, model: v || null, effort: nextEffort }));
  };

  return (
    <div
      className={cn(
        "rounded-lg border p-3",
        duplicateOf !== undefined ? "border-danger-300 bg-danger-50" : "border-border bg-surface",
      )}
    >
      <div className="mb-2.5 flex flex-wrap items-center justify-between gap-2">
        <div className="flex flex-wrap items-center gap-2">
          <span className="text-xs font-semibold text-text-main">후보 {index + 1}</span>
          {isLoggedOut && <Badge status="warning">로그인 안 됨</Badge>}
          {duplicateOf !== undefined && <Badge status="danger">중복 조합</Badge>}
        </div>
        <Button
          size="sm"
          variant="secondary"
          aria-label={`후보 ${index + 1} 삭제`}
          onClick={onRemove}
        >
          <Trash2 className="h-4 w-4" />
        </Button>
      </div>
      <div className={cn("grid gap-3", hasPinnedEffort ? "sm:grid-cols-2" : "sm:grid-cols-3")}>
        <label className="block min-w-0">
          <span className="mb-1 block text-xs font-medium text-text-muted">도구</span>
          <Select
            className="h-9 w-full"
            aria-label={`후보 ${index + 1} 도구`}
            value={tool}
            onChange={(e) => pickTool(e.target.value)}
          >
            {c.agents.map((x) => (
              <option key={x} value={x} disabled={out(x) && tool !== x}>
                {x}{out(x) ? " (로그인 안 됨)" : ""}
              </option>
            ))}
          </Select>
        </label>
        <div className="block min-w-0">
          <label className="block">
            <span className="mb-1 block text-xs font-medium text-text-muted">모델</span>
            <Select
              className="h-9 w-full"
              aria-label={`후보 ${index + 1} 모델`}
              value={tool !== "agy" && customModel ? "__typed" : item.model || ""}
              onChange={(e) => pickModel(e.target.value)}
            >
              <option value="">{DEFAULT_MODEL_LABELS[tool] ?? "CLI 설정 따름"}</option>
              {models.map((m) => (
                <option key={m.id} value={m.id}>
                  {m.name === m.id ? m.id : `${m.name} (${m.id})`}
                </option>
              ))}
              {waitingModels && item.model && !listed && <option value={item.model}>{item.model}</option>}
              {tool === "agy"
                ? (!waitingModels && item.model && !listed && <option value={item.model} disabled>{item.model} (현재 목록에 없음)</option>)
                : <option value="__typed">직접 입력…</option>}
            </Select>
          </label>
          {tool !== "agy" && customModel && (
            <Input
              className={cn(inputCls, "mt-2 w-full")}
              value={text(item.model)}
              placeholder={tool === "claude" ? "claude-opus-5-5" : "gpt-6.1-sol"}
              aria-label={`후보 ${index + 1} 모델 이름`}
              onChange={(e) => onChange(cleanPoolItem({ ...item, model: e.target.value.trim() || null }))}
            />
          )}
        </div>
        {!hasPinnedEffort && (
          <label className="block min-w-0">
            <span className="mb-1 block text-xs font-medium text-text-muted">추론 강도</span>
            <Select
              className="h-9 w-full"
              aria-label={`후보 ${index + 1} 추론 강도`}
              value={item.effort || ""}
              onChange={(e) => onChange(cleanPoolItem({ ...item, effort: e.target.value || null }))}
            >
              <option value="">CLI 설정 따름</option>
              {efforts.map((x) => <option key={x} value={x}>{x}</option>)}
            </Select>
          </label>
        )}
      </div>
      {(hint || defaultHint) && (
        <p className="mt-2 text-xs text-text-muted">
          {hint}{hint && defaultHint ? " · " : ""}{defaultHint}
        </p>
      )}
      {tool === "claude" && (
        <div className="mt-2.5">
          <Check
            label={<span className="text-xs font-medium">ultracode (병렬 하위 에이전트 · 사용량 증가)</span>}
            checked={!!item.ultracode}
            onChange={(v) => onChange(cleanPoolItem({ ...item, ultracode: v || null }))}
          />
        </div>
      )}
      {duplicateOf !== undefined && (
        <p role="alert" className="mt-2 text-xs font-medium text-danger-700">
          후보 {duplicateOf + 1}과 동일한 (도구, 모델, 추론 강도, ultracode) 조합이에요. 다른 설정으로 바꿔 주세요.
        </p>
      )}
    </div>
  );
}

/**
 * tool / model / effort / ultracode rows for one agent setting: a repo's (repo.<name>.agent) or a role card's
 * (global.agents.<role>, TP-168). `inherit` = what an empty tool follows; a tool the account check (설정 > 에이전트)
 * found logged out is disabled, unless it is the saved value. When `allowPool` is true (global work/review cards),
 * adds a `단일 모델` / `랜덤 풀` toggle and preserves the pool list when switching back to `단일 모델`.
 */
export function AgentFields({
  a,
  onChange,
  c,
  inherit,
  accounts,
  agentModels,
  modelsLoading,
  modelsError,
  agyNeonReason,
  allowPool = false,
  poolRoleLabel = "작업",
}: {
  a: AgentConf;
  onChange: (v: AgentConf | null) => void;
  c: ConfigState;
  inherit: { label: string; tool: string; poolCount?: number };
  accounts?: AgentAccounts | null;
  agentModels?: Record<string, AgentModel[]> | null;
  modelsLoading?: boolean;
  modelsError?: string;
  agyNeonReason?: string | null;
  allowPool?: boolean;
  poolRoleLabel?: string;
}) {
  const mode: AgentMode = allowPool && a.mode === "pool" ? "pool" : "single";
  const pool = Array.isArray(a.pool) ? a.pool : [];
  const tool = a.tool || inherit.tool;
  const models = (tool === "agy" ? accounts?.tools.agy?.models : undefined) ?? agentModels?.[tool] ?? [];
  const waitingModels = !!modelsLoading && !models.length;
  const listed = models.find((m) => m.id === a.model);
  // a saved model the list does not have (hidden in the catalog, a full claude name) stays editable as typed text
  const [typingTool, setTypingTool] = useState<string | null>(null);
  const customModel = typingTool === tool || (!waitingModels && !!a.model && !listed);
  const efforts = listed?.efforts?.length ? listed.efforts : c.agent_efforts[tool] || [];
  const save = (f: (n: AgentConf) => void) => {
    const n: AgentConf = { ...a };
    f(n);
    onChange(agentOf(n, allowPool));
  };
  const pickMode = (next: AgentMode) => {
    save((n) => {
      if (next === "pool") {
        n.mode = "pool";
        n.pool = Array.isArray(n.pool) ? n.pool : [];
      } else if (Array.isArray(n.pool) && n.pool.length > 0) {
        n.mode = "single";
      } else {
        delete n.mode;
        delete n.pool;
      }
    });
  };
  const pickTool = (v: string) => {
    setTypingTool(null);
    // model names and effort levels differ per CLI: start the rest over for the new tool
    save((n) => { n.tool = v || null; n.model = null; n.effort = null; n.ultracode = null; });
  };
  const pickModel = (v: string) => {
    if (v === "__typed") { setTypingTool(tool); return; }
    setTypingTool(null);
    const m = models.find((x) => x.id === v);
    save((n) => {
      n.model = v || null;
      const ok = m?.efforts?.length ? m.efforts : c.agent_efforts[tool] || [];
      if (n.effort && (!ok.includes(n.effort) || (tool === "agy" && m?.default_effort))) n.effort = null;
    });
  };
  const out = (x: string) => accounts?.tools[x] && !accounts.tools[x].logged_in;
  const defaultHint = listed?.default_effort ? " · 이 모델 기본값 " + listed.default_effort : "";
  const modelHint = modelHintFor(tool, models, waitingModels, modelsError, accounts, agyNeonReason);
  const defaultModel = DEFAULT_MODEL_LABELS[tool];
  const inheritSummary = inherit.poolCount && !hasAgentOverride(a) ? `랜덤 풀 ${inherit.poolCount}개` : inherit.tool;
  const duplicates = mode === "pool" ? findPoolDuplicates(pool, agentModels, accounts?.tools.agy?.models) : new Map<number, number>();
  const addPoolItem = () => {
    const nextItem = pickNextPoolItem(pool, tool, c.agents, accounts, agentModels);
    save((n) => {
      n.mode = "pool";
      n.pool = [...(Array.isArray(n.pool) ? n.pool : []), nextItem];
    });
  };
  const updatePoolItem = (idx: number, nextItem: AgentPoolItem) => {
    save((n) => {
      const next = [...(Array.isArray(n.pool) ? n.pool : [])];
      next[idx] = nextItem;
      n.mode = "pool";
      n.pool = next;
    });
  };
  const removePoolItem = (idx: number) => {
    save((n) => {
      const next = [...(Array.isArray(n.pool) ? n.pool : [])];
      next.splice(idx, 1);
      n.mode = "pool";
      n.pool = next;
    });
  };

  return (
    <>
      {allowPool && (
        <Row
          group
          label="실행 방식"
          desc={`단일 모델 또는 후보 풀에서 ${poolRoleLabel}마다 균등 랜덤으로 골라요 (가중치 미지원)`}
        >
          <SegmentedControl
            aria-label={`${poolRoleLabel} 실행 방식`}
            options={AGENT_MODE_OPTIONS}
            value={mode}
            onChange={pickMode}
          />
        </Row>
      )}
      {mode === "pool" ? (
        <Block>
          <div className="space-y-3">
            <p className="text-xs leading-relaxed text-text-muted">
              {poolRoleLabel}마다 아래 후보 중 하나를 균등 랜덤으로 선택해요. 중복 조합은 허용되지 않고, 최소 1개 이상 필요해요.
            </p>
            {pool.length === 0 ? (
              <p
                role="alert"
                className="rounded-lg border border-danger-200 bg-danger-50 p-3 text-xs font-medium text-danger-700"
              >
                랜덤 풀 모드에서는 최소 1개 이상의 모델을 추가해야 저장할 수 있어요.
              </p>
            ) : (
              <div className="space-y-2.5">
                {pool.map((item, idx) => (
                  <PoolItemRow
                    key={idx}
                    index={idx}
                    item={item}
                    duplicateOf={duplicates.get(idx)}
                    c={c}
                    accounts={accounts}
                    agentModels={agentModels}
                    modelsLoading={modelsLoading}
                    modelsError={modelsError}
                    agyNeonReason={agyNeonReason}
                    onChange={(next) => updatePoolItem(idx, next)}
                    onRemove={() => removePoolItem(idx)}
                  />
                ))}
              </div>
            )}
            <div className="flex flex-wrap items-center gap-2">
              <Button size="sm" variant="secondary" onClick={addPoolItem}>
                <Plus className="h-4 w-4" /> 모델 추가
              </Button>
              {pool.length > 0 && duplicates.size === 0 && (
                <span className="text-xs text-text-muted">후보 {pool.length}개 · 균등 확률 (각 {Math.round((1000 / pool.length)) / 10}%)</span>
              )}
            </div>
          </div>
        </Block>
      ) : (
        <>
          {allowPool && pool.length > 0 && (
            <Block>
              <p role="status" className="rounded-lg border border-info-200 bg-info-50 p-3 text-xs leading-relaxed text-info-800">
                저장해 둔 랜덤 풀 후보 {pool.length}개는 유지돼요. <strong>랜덤 풀</strong>로 전환하면 다시 편집할 수 있어요.
              </p>
            </Block>
          )}
          <Row label="도구" desc={`비우면 ${inherit.label} (${inheritSummary})`}>
            <Select className={selectCls} value={a.tool || ""} onChange={(e) => pickTool(e.target.value)}>
              <option value="">{inherit.label} 따름 ({inheritSummary})</option>
              {c.agents.map((x) => <option key={x} value={x} disabled={out(x) && a.tool !== x}>{x}{out(x) ? " (로그인 안 됨)" : ""}</option>)}
            </Select>
          </Row>
          <Row group label="모델" desc={modelHint}>
            <Select className={selectCls} value={tool !== "agy" && customModel ? "__typed" : a.model || ""} onChange={(e) => pickModel(e.target.value)} aria-label="모델">
              <option value="">{defaultModel}</option>
              {models.map((m) => <option key={m.id} value={m.id}>{m.name === m.id ? m.id : m.name + " (" + m.id + ")"}</option>)}
              {waitingModels && a.model && !listed && <option value={a.model}>{a.model}</option>}
              {tool === "agy" ? (!waitingModels && a.model && !listed && <option value={a.model} disabled>{a.model} (현재 목록에 없음)</option>)
                : <option value="__typed">직접 입력…</option>}
            </Select>
            {tool !== "agy" && customModel && (
              <Input className={cn(inputCls, "mt-2 sm:w-72")} value={text(a.model)} placeholder={tool === "claude" ? "claude-opus-5-5" : "gpt-6.1-sol"} aria-label="모델 이름"
                onChange={(e) => { const v = e.target.value.trim(); save((n) => { n.model = v || null; }); }} />
            )}
          </Row>
          {!(tool === "agy" && listed?.default_effort) && <Row label="추론 강도" desc={"비우면 CLI 설정 그대로" + defaultHint}>
            <Select className={selectCls} value={a.effort || ""} onChange={(e) => { const v = e.target.value; save((n) => { n.effort = v || null; }); }}>
              <option value="">CLI 설정 따름</option>
              {efforts.map((x) => <option key={x} value={x}>{x}</option>)}
            </Select>
          </Row>}
          {tool === "claude" && (
            <CheckRow
              label="ultracode"
              checked={!!a.ultracode}
              onChange={(v) => save((n) => { n.ultracode = v || null; })}
              extra={<Badge status="draft">병렬 하위 에이전트 · 사용량 증가</Badge>}
              tip="Claude가 큰 작업을 여러 하위 에이전트로 나눠 병렬로 처리해요. dynamic workflows가 켜진 계정에서 xhigh를 지원하는 모델일 때만 실제로 켜져요."
            />
          )}
        </>
      )}
    </>
  );
}
