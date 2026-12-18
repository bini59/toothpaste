import { useEffect, useState } from "react";
import { apiFetch } from "../../api";
import type { AgentConf, GlobalConf } from "../../types";
import { Block, Section } from "./Form";

const ROLES = ["work", "review", "check", "chat"] as const;
type Role = typeof ROLES[number];
const ROLE_LABELS: Record<Role, string> = { work: "투입", review: "리뷰", check: "검사", chat: "대화" };
const FIELDS = [
  ["tool", "도구"],
  ["model", "모델"],
  ["effort", "추론 강도"],
  ["ultracode", "ultracode"],
] as const;
type Field = typeof FIELDS[number][0];
type Resolution = {
  values: Record<Field, string | boolean | null>;
  sources: Record<Field, "repo" | "role" | "global" | "cli" | "model">;
};
type Preview = Partial<Record<Role, Resolution>>;
type Draft = Pick<GlobalConf, "agent" | "agents"> & { repo_agent?: AgentConf | null };

export function AgentPreview({ draft }: { draft: Draft }) {
  const payload = JSON.stringify(draft);
  const repo = "repo_agent" in draft;
  const [result, setResult] = useState<{ payload: string; preview: Preview } | { payload: string; error: string }>();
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
        if (!res.ok) throw new Error(data.error || "미리보기를 불러오지 못했어요.");
        if (!controller.signal.aborted) setResult({ payload, preview: data });
      } catch (error) {
        if (!controller.signal.aborted) {
          setResult({ payload, error: error instanceof Error ? error.message : "미리보기를 불러오지 못했어요." });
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
            <div className="grid gap-3 sm:grid-cols-[repeat(auto-fit,minmax(12rem,1fr))]">
              {ROLES.map((role) => {
                const row = preview[role];
                if (!row) return null;
                const sourceLabels = { repo: "레포 설정", role: `전역 ${ROLE_LABELS[role]} 카드`, global: "기본 도구", model: "모델 고정값" };
                return (
                  <div key={role} className="min-w-0 rounded-lg border border-border p-3">
                    {!repo && <h3 className="mb-2 text-sm font-semibold text-text-main">{ROLE_LABELS[role]}</h3>}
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
                  </div>
                );
              })}
            </div>
          )}
        </div>
      </Block>
    </Section>
  );
}
