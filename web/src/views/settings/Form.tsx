import { useEffect, useId, useRef, useState } from "react";
import { Check as CheckIcon, ChevronRight, Copy, HelpCircle } from "lucide-react";
import { Badge, Card, Input, cn } from "../../ui";

/** Compact `?` tooltip trigger that reveals supplementary copy on hover or keyboard focus. */
export function HelpTooltip({ text, label = "도움말" }: { text: string; label?: string }) {
  return (
    <span className="group/tip relative inline-flex align-middle">
      <button
        type="button"
        aria-label={label}
        title={text}
        onClick={(e) => { e.preventDefault(); e.stopPropagation(); }}
        className="inline-flex h-4 w-4 items-center justify-center rounded-full text-text-muted transition-colors hover:bg-grey-100 hover:text-text-main focus:outline-none focus:ring-2 focus:ring-primary-200"
      >
        <HelpCircle className="h-3.5 w-3.5" aria-hidden />
      </button>
      <span
        role="tooltip"
        className="pointer-events-none invisible absolute top-full left-0 z-30 mt-1.5 w-60 max-w-[calc(100vw-2rem)] rounded-lg border border-border bg-surface px-2.5 py-2 text-xs font-normal leading-relaxed text-text-main shadow-md opacity-0 transition-opacity group-hover/tip:visible group-hover/tip:opacity-100 group-focus-within/tip:visible group-focus-within/tip:opacity-100"
      >
        {text}
      </span>
    </span>
  );
}

/** Monospace command chip that copies its command text on click. */
export function CopyCommandChip({ cmd, label }: { cmd: string; label?: string }) {
  const [copied, setCopied] = useState(false);
  const timerRef = useRef<number | null>(null);
  useEffect(() => () => { if (timerRef.current !== null) window.clearTimeout(timerRef.current); }, []);
  const copy = () => {
    const clipboard = navigator.clipboard;
    if (!clipboard) return;
    void clipboard.writeText(cmd).then(() => {
      setCopied(true);
      if (timerRef.current !== null) window.clearTimeout(timerRef.current);
      timerRef.current = window.setTimeout(() => setCopied(false), 1800);
    }, () => setCopied(false));
  };
  return (
    <button
      type="button"
      onClick={copy}
      title={`${cmd} 복사`}
      aria-label={label ?? `${cmd} 복사`}
      className="inline-flex items-center gap-1.5 rounded-md border border-border bg-grey-50 px-2 py-0.5 font-mono text-xs text-text-main transition-colors hover:border-grey-300 hover:bg-grey-100"
    >
      <span>{cmd}</span>
      {copied ? (
        <span className="inline-flex items-center gap-0.5 font-sans text-success-700">
          <CheckIcon className="h-3 w-3" aria-hidden /> 복사됨
        </span>
      ) : (
        <Copy className="h-3 w-3 text-text-muted" aria-hidden />
      )}
    </button>
  );
}

/** Numeric input paired with a unit suffix (`%`, `분`, `개`, …) and optional range/default hint. */
export function UnitInput({
  value,
  onChange,
  unit,
  hint,
  placeholder,
  ariaLabel,
  className,
}: {
  value: string;
  onChange: (value: string) => void;
  unit?: string;
  hint?: string;
  placeholder?: string;
  ariaLabel?: string;
  className?: string;
}) {
  return (
    <span className="inline-flex flex-wrap items-center gap-2">
      <span className="inline-flex items-center">
        <Input
          className={cn(numCls, unit && "rounded-r-none border-r-0", className)}
          inputMode="numeric"
          aria-label={ariaLabel}
          placeholder={placeholder}
          value={value}
          onChange={(e) => onChange(e.target.value)}
        />
        {unit && (
          <span className="inline-flex h-9 items-center rounded-r-lg border border-border bg-grey-50 px-2.5 text-xs font-medium text-text-muted">
            {unit}
          </span>
        )}
      </span>
      {hint && <span className="text-xs text-text-muted">{hint}</span>}
    </span>
  );
}

export type AgentPriorityTier = "global" | "repo" | "chat";

/** Breadcrumb chip hierarchy: `전역 풀(N개) → 레포 단일 → 대화별 선택` with active-tier highlight. */
export function AgentPriorityTrail({
  poolCount,
  active,
  tip,
}: {
  poolCount: number;
  active: AgentPriorityTier;
  tip?: string;
}) {
  const tiers: { key: AgentPriorityTier; label: string }[] = [
    { key: "global", label: poolCount > 0 ? `전역 풀(${poolCount}개)` : "전역 기본" },
    { key: "repo", label: "레포 단일" },
    { key: "chat", label: "대화별 선택" },
  ];
  return (
    <div role="status" className="flex flex-wrap items-center gap-1.5">
      {tiers.map((tier, idx) => {
        const isActive = tier.key === active;
        return (
          <span key={tier.key} className="inline-flex items-center gap-1.5">
            {idx > 0 && <ChevronRight className="h-3.5 w-3.5 text-text-muted" aria-hidden />}
            <span
              className={cn(
                "inline-flex items-center gap-1.5 rounded-lg border px-2.5 py-1 text-xs font-medium",
                isActive
                  ? "border-primary-300 bg-primary-50 text-primary-800"
                  : "border-border bg-grey-50 text-text-muted",
              )}
            >
              <span>{tier.label}</span>
              {isActive && <Badge status="info">적용 중</Badge>}
            </span>
          </span>
        );
      })}
      {tip && <HelpTooltip text={tip} label="적용 우선순위 도움말" />}
    </div>
  );
}

/** one setting as a row: title and description on the left, the control on the right (stacked on narrow screens).
 * Uses `<label>` when wrapping a single control without a nested `<button>` tooltip; otherwise renders a `<div>`
 * (optionally linking the label text via `htmlFor`) so nested tooltip buttons never hijack `<label>` clicks. */
export function Row({
  label,
  desc,
  tip,
  htmlFor,
  children,
  group,
}: {
  label: string;
  desc?: React.ReactNode;
  tip?: string;
  htmlFor?: string;
  children: React.ReactNode;
  group?: boolean;
}) {
  const useDiv = Boolean(group || tip || htmlFor);
  const Tag = useDiv ? "div" : "label";
  const Box = useDiv ? "div" : "span";
  return (
    <Tag role={group ? "group" : undefined} aria-label={group ? label : undefined}
      className="grid gap-x-6 gap-y-2 py-4 sm:grid-cols-[minmax(0,2fr)_minmax(0,3fr)]">
      <Box className="block min-w-0 sm:pt-2">
        <span className="inline-flex items-center gap-1.5 text-sm font-semibold text-text-main">
          {htmlFor ? (
            <label htmlFor={htmlFor} className="cursor-pointer">{label}</label>
          ) : (
            <span>{label}</span>
          )}
          {tip && <HelpTooltip text={tip} label={`${label} 도움말`} />}
        </span>
        {desc && <span className="mt-1 block text-xs leading-relaxed text-text-muted">{desc}</span>}
      </Box>
      <Box className="block min-w-0">{children}</Box>
    </Tag>
  );
}
/** content of a section that is not a setting row (a list, a table, a note) */
export function Block({ children }: { children: React.ReactNode }) {
  return <div className="py-4">{children}</div>;
}
/** the settings key, small, for looking a value up with `tp config` */
export function Key({ k }: { k: string }) {
  return <code className="font-mono">{k}</code>;
}
const boxCls = "h-4 w-4 accent-primary";
export function Check({ label, checked, onChange, disabled }: { label: React.ReactNode; checked: boolean; onChange: (v: boolean) => void; disabled?: boolean }) {
  return (
    <label className={cn("inline-flex items-center gap-2 text-sm text-text-main", disabled ? "cursor-not-allowed opacity-60" : "cursor-pointer")}>
      <input type="checkbox" className={boxCls} checked={checked} disabled={disabled} onChange={(e) => onChange(e.target.checked)} />
      {label}
    </label>
  );
}
/** an on/off setting: links label text to the checkbox via `htmlFor` so tooltip buttons stay independent */
export function CheckRow({
  label,
  desc,
  tip,
  checked,
  onChange,
  extra,
}: {
  label: string;
  desc?: React.ReactNode;
  tip?: string;
  checked: boolean;
  onChange: (v: boolean) => void;
  extra?: React.ReactNode;
}) {
  const id = useId();
  return (
    <Row label={label} desc={desc} tip={tip} htmlFor={id}>
      <span className="flex min-h-9 flex-wrap items-center gap-2">
        <input id={id} type="checkbox" className={cn(boxCls, "cursor-pointer")} checked={checked} onChange={(e) => onChange(e.target.checked)} />
        {extra}
      </span>
    </Row>
  );
}
export function Section({
  title,
  desc,
  tip,
  aside,
  children,
}: {
  title: string;
  desc?: React.ReactNode;
  tip?: string;
  aside?: React.ReactNode;
  children: React.ReactNode;
}) {
  return (
    <Card className="p-4 sm:p-5">
      <div className="flex flex-wrap items-start justify-between gap-2">
        <div className="min-w-0">
          <h2 className="inline-flex items-center gap-1.5 text-base font-bold text-text-main">
            <span>{title}</span>
            {tip && <HelpTooltip text={tip} label={`${title} 도움말`} />}
          </h2>
          {desc && <p className="mt-1 text-xs leading-relaxed text-text-muted">{desc}</p>}
        </div>
        {aside}
      </div>
      <div className="mt-3 divide-y divide-border border-t border-border">{children}</div>
    </Card>
  );
}

export const inputCls = "h-9 text-sm";
export const numCls = "h-9 w-28 text-sm";
export const selectCls = "h-9 w-full sm:w-72";
export const areaCls = "w-full rounded-lg border border-border bg-surface px-3 py-2 text-sm text-text-main outline-none hover:border-grey-300 focus:border-primary focus:ring-2 focus:ring-primary-200";
