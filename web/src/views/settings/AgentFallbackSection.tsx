import { useState } from "react";
import { ArrowDown, ArrowUp, RotateCcw } from "lucide-react";
import { clearAgentFallbackCooldown } from "../../api";
import type { AgentAccounts, AgentFallbackConf, AgentFallbackCooldown, AgentFallbackStatus } from "../../types";
import { Badge, Button, Input } from "../../ui";
import { CheckRow, Key, Row, Section, numCls } from "./Form";
import { fmt, num, text } from "./values";

const DEFAULT_FALLBACK_ORDER = ["claude", "codex", "agy"];

function normalizeFallbackConf(value: AgentFallbackConf | undefined, agents: string[]): AgentFallbackConf {
  const fallbackOrder = agents.length ? agents : DEFAULT_FALLBACK_ORDER;
  return {
    enabled: value?.enabled ?? false,
    order: value?.order?.length ? [...value.order] : [...fallbackOrder],
    utilization_threshold: value?.utilization_threshold === undefined ? 98 : value.utilization_threshold,
    cooldown_minutes: value?.cooldown_minutes === undefined ? 30 : value.cooldown_minutes,
  };
}

function providerLabel(provider: string): string {
  return provider === "agy" ? "Antigravity (agy)" : provider;
}

function swapOrder(order: string[], index: number, delta: -1 | 1): string[] {
  const nextIndex = index + delta;
  if (nextIndex < 0 || nextIndex >= order.length) return order;
  const next = [...order];
  const current = next[index];
  const target = next[nextIndex];
  if (current === undefined || target === undefined) return order;
  next[index] = target;
  next[nextIndex] = current;
  return next;
}

export function AgentFallbackSection({
  value,
  status,
  agents,
  accounts,
  onChange,
  onReload,
}: {
  value: AgentFallbackConf | undefined;
  status: AgentFallbackStatus | undefined;
  agents: string[];
  accounts: AgentAccounts | null;
  onChange: (next: AgentFallbackConf) => void;
  onReload: () => void;
}) {
  const fb = normalizeFallbackConf(value, agents);
  const [busyProvider, setBusyProvider] = useState<string | null>(null);
  const [clearError, setClearError] = useState("");
  const [clearNotice, setClearNotice] = useState("");
  const [localCooldowns, setLocalCooldowns] = useState<{
    base: Record<string, AgentFallbackCooldown> | undefined;
    value: Record<string, AgentFallbackCooldown>;
  } | null>(null);

  const cooldownMap =
    localCooldowns && localCooldowns.base === status?.cooldowns
      ? localCooldowns.value
      : (status?.cooldowns ?? {});
  const activeCooldowns = Object.values(cooldownMap).sort((a, b) => a.provider.localeCompare(b.provider));

  const patch = (partial: Partial<AgentFallbackConf>) => {
    onChange({ ...fb, ...partial });
  };

  const handleClear = async (provider?: string) => {
    const key = provider ?? "__all__";
    setBusyProvider(key);
    setClearError("");
    setClearNotice("");
    try {
      const res = await clearAgentFallbackCooldown(provider);
      setLocalCooldowns({ base: status?.cooldowns, value: res.agent_fallback.cooldowns });
      setClearNotice(
        res.cleared.length > 0
          ? `${res.cleared.map(providerLabel).join(", ")} 쿨다운을 해제했어요.`
          : "해제할 활성 쿨다운이 없어요.",
      );
      onReload();
    } catch (e) {
      setClearError((e as Error).message || "쿨다운을 해제하지 못했어요.");
    } finally {
      setBusyProvider(null);
    }
  };

  return (
    <Section
      title="한도 도달 시 다른 제공사로 자동 폴백"
      desc={
        <>
          주 에이전트가 사용량 한도(rate limit / quota)에 도달하면 로그인된 다른 제공사로 자동 전환해요. 기본값은 꺼짐이에요 ·{" "}
          <Key k="agent_fallback" />
        </>
      }
    >
      <CheckRow
        label="자동 폴백 활성화"
        desc="켜면 주 제공사가 쿨다운 중이거나 사용량이 임계치에 도달했을 때 아래 우선순위의 다음 제공사로 자동 전환해요."
        checked={fb.enabled}
        onChange={(checked) => patch({ enabled: checked })}
      />
      <Row
        group
        label="폴백 우선순위 순서"
        desc={
          <>
            위에서 아래 순서대로 로그인된 제공사를 선택해요 · <Key k="agent_fallback.order" />
          </>
        }
      >
        <div className="space-y-2">
          {fb.order.map((provider, idx) => {
            const acc = accounts?.tools[provider];
            return (
              <div
                key={provider}
                className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-border bg-grey-50 px-3 py-2"
              >
                <div className="flex min-w-0 items-center gap-2">
                  <span className="inline-flex h-5 w-5 shrink-0 items-center justify-center rounded-full bg-surface text-xs font-semibold text-text-muted">
                    {idx + 1}
                  </span>
                  <span className="text-sm font-medium text-text-main">{providerLabel(provider)}</span>
                  {!accounts ? (
                    <Badge>확인 중…</Badge>
                  ) : acc?.logged_in ? (
                    <Badge status="success">로그인됨</Badge>
                  ) : acc?.installed ? (
                    <Badge status="warning">로그인 안 됨</Badge>
                  ) : (
                    <Badge status="danger">설치 안 됨</Badge>
                  )}
                </div>
                <div className="flex items-center gap-1">
                  <Button
                    size="sm"
                    variant="secondary"
                    type="button"
                    disabled={idx === 0}
                    aria-label={`${provider} 위로 이동`}
                    onClick={() => patch({ order: swapOrder(fb.order, idx, -1) })}
                  >
                    <ArrowUp className="h-3.5 w-3.5" />
                  </Button>
                  <Button
                    size="sm"
                    variant="secondary"
                    type="button"
                    disabled={idx === fb.order.length - 1}
                    aria-label={`${provider} 아래로 이동`}
                    onClick={() => patch({ order: swapOrder(fb.order, idx, 1) })}
                  >
                    <ArrowDown className="h-3.5 w-3.5" />
                  </Button>
                </div>
              </div>
            );
          })}
        </div>
      </Row>
      <Row
        label="사전 회피 임계치 (%)"
        desc={
          <>
            캐시된 5시간·7일 사용량이 이 값 이상이면 실행 전 미리 다음 제공사로 전환해요 · 50~100 (기본 98) ·{" "}
            <Key k="agent_fallback.utilization_threshold" />
          </>
        }
      >
        <Input
          className={numCls}
          inputMode="numeric"
          value={text(fb.utilization_threshold)}
          onChange={(e) => patch({ utilization_threshold: num(e.target.value) })}
        />
      </Row>
      <Row
        label="기본 쿨다운 (분)"
        desc={
          <>
            한도 초과 시 리셋 시각을 알 수 없을 때 이 시간 동안 해당 제공사를 건너뛰어요 · 5~720 (기본 30) ·{" "}
            <Key k="agent_fallback.cooldown_minutes" />
          </>
        }
      >
        <Input
          className={numCls}
          inputMode="numeric"
          value={text(fb.cooldown_minutes)}
          onChange={(e) => patch({ cooldown_minutes: num(e.target.value) })}
        />
      </Row>
      <Row
        group
        label="활성 쿨다운 상태"
        desc="한도 도달로 건너뛰고 있는 제공사와 해제 예정 시각이에요. 필요하면 수동으로 바로 해제할 수 있어요."
      >
        <div className="space-y-2">
          {activeCooldowns.length === 0 ? (
            <p className="flex h-9 items-center text-sm text-text-muted">현재 쿨다운 중인 제공사가 없어요.</p>
          ) : (
            <>
              <div className="space-y-2">
                {activeCooldowns.map((cd) => (
                  <div
                    key={cd.provider}
                    className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-warning-200 bg-warning-50 px-3 py-2"
                  >
                    <div className="min-w-0 space-y-0.5">
                      <div className="flex flex-wrap items-center gap-2">
                        <span className="text-sm font-semibold text-text-main">{providerLabel(cd.provider)}</span>
                        <Badge status="warning">쿨다운 중</Badge>
                      </div>
                      <p className="text-xs text-text-muted">
                        해제 예정: <span className="font-mono text-text-main">{fmt(cd.until)}</span> · 사유:{" "}
                        <span className="font-mono text-text-main">{cd.reason}</span>
                      </p>
                    </div>
                    <Button
                      size="sm"
                      variant="secondary"
                      type="button"
                      disabled={busyProvider !== null}
                      loading={busyProvider === cd.provider}
                      onClick={() => void handleClear(cd.provider)}
                    >
                      해제
                    </Button>
                  </div>
                ))}
              </div>
              <div className="flex justify-end">
                <Button
                  size="sm"
                  variant="secondary"
                  type="button"
                  disabled={busyProvider !== null}
                  loading={busyProvider === "__all__"}
                  onClick={() => void handleClear()}
                >
                  <RotateCcw className="h-3.5 w-3.5" /> 전체 해제
                </Button>
              </div>
            </>
          )}
          {clearError && (
            <p role="alert" className="rounded-lg border border-danger-200 bg-danger-50 p-2.5 text-xs text-danger-700">
              {clearError}
            </p>
          )}
          {clearNotice && (
            <p role="status" className="text-xs text-success-700">
              {clearNotice}
            </p>
          )}
        </div>
      </Row>
    </Section>
  );
}
