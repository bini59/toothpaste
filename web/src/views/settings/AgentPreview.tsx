import { useEffect, useState } from "react";
import { Badge } from "../../ui";
import { apiFetch } from "../../api";
import type { AgentConf, AgentPreviewField, AgentPreviewResponse, AgentPreviewSource, GlobalConf } from "../../types";
import { hasAgentOverride } from "./AgentFields";
import { Block, Section } from "./Form";

const ROLES = ["work", "review", "check", "chat"] as const;
type Role = typeof ROLES[number];
const ROLE_LABELS: Record<Role, string> = { work: "투입", review: "리뷰", check: "검사", chat: "대화" };
const FIELDS: readonly (readonly [AgentPreviewField, string])[] = [
  ["tool", "도구"],
  ["model", "모델"],
  ["effort", "추론 강도"],
  ["ultracode", "ultracode"],
];
const SOURCE_LABELS = (role: Role): Record<Exclude<AgentPreviewSource, "cli">, string> => ({
  repo: "레포 설정",
  role: `전역 ${ROLE_LABELS[role]} 카드`,
  global: "기본 도구",
  model: "모델 고정값",
});
type Draft = Pick<GlobalConf, "agent" | "agents"> & { repo_agent?: AgentConf | null };

export function AgentPreviewBody({ preview, draft }: { preview: AgentPreviewResponse; draft: Draft }) {
  const repo = "repo_agent" in draft;
  const globalWorkPool = repo && draft.agents?.work?.mode === "pool" ? draft.agents.work.pool ?? [] : [];
  return (
    <div className="grid gap-3 sm:grid-cols-[repeat(auto-fit,minmax(12rem,1fr))]">
      {ROLES.map((role) => {
        const row = preview[role];
        if (!row) return null;
        const sourceLabels = SOURCE_LABELS(role);
        const poolItems = row.mode === "pool" && Array.isArray(row.pool) ? row.pool : [];
        const isPool = poolItems.length > 0;
        const overriddenWorkPool = repo && role === "work" && !isPool && globalWorkPool.length > 0 && hasAgentOverride(draft.repo_agent);
        const selectHint = role === "review" ? "리뷰마다 균등 랜덤 선택" : "작업마다 균등 랜덤 선택";
        return (
          <div key={role} className="min-w-0 rounded-lg border border-border p-3">
            {(!repo || isPool) && (
              <div className="mb-2 flex flex-wrap items-center gap-2">
                {!repo && <h3 className="text-sm font-semibold text-text-main">{ROLE_LABELS[role]}</h3>}
                {repo && isPool && <Badge status="info">전역 투입 카드 따름</Badge>}
                {isPool && (
                  <Badge status={repo ? "draft" : "info"}>랜덤 풀 · {poolItems.length}개</Badge>
                )}
              </div>
            )}
            {isPool ? (
              <div>
                <p className="mb-2 text-xs text-text-muted">{selectHint}</p>
                <ul className="space-y-1.5 text-sm">
                  {poolItems.map((item, idx) => (
                    <li
                      key={`${item.tool}-${item.model ?? ""}-${item.effort ?? ""}-${item.ultracode ? 1 : 0}-${idx}`}
                      className="rounded-md border border-border bg-grey-50 px-2.5 py-1.5"
                    >
                      <span className="block break-words font-semibold text-text-main">{item.label}</span>
                      {item.effort_source === "model" && (
                        <span className="block text-xs text-text-muted">추론 강도: 모델 고정값</span>
                      )}
                      {item.effort_source === "cli" && (
                        <span className="block text-xs text-text-muted">추론 강도: CLI 설정 따름</span>
                      )}
                    </li>
                  ))}
                </ul>
              </div>
            ) : (
              <>
                {overriddenWorkPool && (
                  <p className="mb-2.5 rounded-md border border-warning-200 bg-warning-50 px-2.5 py-1.5 text-xs leading-relaxed text-warning-800">
                    레포 설정 우선 · 전역 투입 랜덤 풀({globalWorkPool.length}개)을 덮어써요
                  </p>
                )}
                <dl className="grid grid-cols-[auto_minmax(0,1fr)] items-baseline gap-x-3 gap-y-2 text-sm">
                  {FIELDS.filter(([field]) => field !== "ultracode" || row.values.tool === "claude").map(([field, label]) => {
                    const source = row.sources[field], value = row.values[field];
                    return (
                      <div key={field} className="contents">
                        <dt className="text-text-muted">{label}</dt>
                        <dd className="break-words text-text-main">
                          {source === "cli" ? "CLI 설정 따름" : <>
                            <span className="font-semibold">{value === true ? "켬" : value}</span>
                            <span className="block text-xs text-text-muted">{sourceLabels[source]}</span>
                          </>}
                        </dd>
                      </div>
                    );
                  })}
                </dl>
              </>
            )}
          </div>
        );
      })}
    </div>
  );
}

export function AgentPreview({ draft }: { draft: Draft }) {
  const payload = JSON.stringify(draft);
  const repo = "repo_agent" in draft;
  const [result, setResult] = useState<{ payload: string; preview: AgentPreviewResponse } | { payload: string; error: string }>();
  const current = result?.payload === payload ? result : undefined;
  const preview = result && "preview" in result ? result.preview : undefined;
  const error = current && "error" in current ? current.error : undefined;

  useEffect(() => {
    const controller = new AbortController();
    async function load() {
      try {
        const res = await apiFetch("/api/config/agent-preview", {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: payload,
          signal: controller.signal,
        });
        const data = await res.json();
        if (!res.ok) {
          const msg = data.error || (Array.isArray(data.errors) && data.errors.join(" · ")) || "미리보기를 불러오지 못했어요.";
          throw new Error(msg);
        }
        if (!controller.signal.aborted) setResult({ payload, preview: data });
      } catch (err) {
        if (!controller.signal.aborted) {
          setResult({ payload, error: err instanceof Error ? err.message : "미리보기를 불러오지 못했어요." });
        }
      }
    }
    const timer = window.setTimeout(load, 250);
    return () => {
      window.clearTimeout(timer);
      controller.abort();
    };
  }, [payload]);

  return (
    <Section title="적용 설정 미리보기"
      desc={repo ? "이 레포의 티켓 작업에 적용돼요." : "투입은 레포별 설정이 비어 있을 때, 대화는 대화별 설정이 비어 있을 때 적용돼요."}
      aside={!current && preview && <span role="status" className="text-xs text-text-muted">미리보기 갱신 중…</span>}>
      <Block>
        <div aria-live="polite" aria-busy={!current}>
          {error ? <p className="text-sm text-danger-700">{error}</p> : !preview ? (
            <p className="text-sm text-text-muted">미리보기 불러오는 중…</p>
          ) : (
            <AgentPreviewBody preview={preview} draft={draft} />
          )}
        </div>
      </Block>
    </Section>
  );
}
