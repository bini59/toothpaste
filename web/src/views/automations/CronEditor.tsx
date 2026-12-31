import { useEffect, useMemo, useState } from "react";
import { Badge, Button, Input } from "../../ui";
import {
  CRON_FIELDS,
  CRON_PRESETS,
  computeNextCronRun,
  normalizeCronExpr,
  splitCronFields,
  type CronTuple,
} from "./cronHelpers";

export function CronEditor({
  idPrefix,
  value,
  timezone,
  onChange,
}: {
  idPrefix: string;
  value: string;
  timezone: string;
  onChange: (nextExpr: string) => void;
}) {
  const [slots, setSlots] = useState<CronTuple>(() => splitCronFields(value));
  const [clockTick, setClockTick] = useState(0);

  useEffect(() => {
    setSlots((cur) => (cur.join(" ") === value ? cur : splitCronFields(value)));
  }, [value]);

  useEffect(() => {
    const id = setInterval(() => setClockTick((t) => t + 1), 30_000);
    return () => clearInterval(id);
  }, []);

  const normalized = normalizeCronExpr(value);
  const preview = useMemo(() => {
    void clockTick;
    return computeNextCronRun(value, timezone);
  }, [value, timezone, clockTick]);

  const updateSlot = (index: number, raw: string) => {
    const trimmed = raw.trim();
    const pastedTokens = trimmed ? trimmed.split(/\s+/) : [];
    if (pastedTokens.length === 5) {
      const next: CronTuple = [
        pastedTokens[0] ?? "",
        pastedTokens[1] ?? "",
        pastedTokens[2] ?? "",
        pastedTokens[3] ?? "",
        pastedTokens[4] ?? "",
      ];
      setSlots(next);
      onChange(next.join(" "));
      return;
    }
    const next: CronTuple = [...slots];
    next[index] = raw.replace(/\s+/g, "");
    setSlots(next);
    onChange(next.join(" "));
  };

  const applyPreset = (expr: string) => {
    const next = splitCronFields(expr);
    setSlots(next);
    onChange(expr);
  };

  return (
    <div className="space-y-2.5">
      <div className="flex flex-wrap gap-1.5" role="group" aria-label="Cron 빠른 프리셋">
        {CRON_PRESETS.map((preset) => (
          <Button
            key={preset.expr}
            size="sm"
            variant={normalized === preset.expr ? "primary" : "secondary"}
            onClick={() => applyPreset(preset.expr)}
          >
            {preset.label}
          </Button>
        ))}
      </div>

      <div className="grid grid-cols-2 gap-2 sm:grid-cols-5">
        {CRON_FIELDS.map((field, idx) => {
          const inputId = `${idPrefix}-${field.key}`;
          return (
            <div key={field.key} className="space-y-1">
              <label htmlFor={inputId} className="flex items-baseline justify-between gap-1 text-xs">
                <span className="font-semibold text-text-main">{field.label}</span>
                <span className="text-[11px] text-text-muted">{field.range}</span>
              </label>
              <Input
                id={inputId}
                value={slots[idx]}
                onChange={(e) => updateSlot(idx, e.target.value)}
                placeholder={field.placeholder}
                className="h-9 text-center font-mono text-sm"
                aria-label={`Cron ${field.label} (${field.range})`}
              />
            </div>
          );
        })}
      </div>

      <div className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-border bg-surface px-3 py-2 text-xs">
        {preview.ok ? (
          <>
            <div className="flex flex-wrap items-center gap-2">
              <Badge status="info">다음 실행</Badge>
              <span className="font-semibold tabular-nums text-text-main">{preview.formatted}</span>
              <span className="text-text-muted">({preview.relative})</span>
            </div>
            <div className="flex flex-wrap items-center gap-2">
              {preview.description && (
                <span className="font-semibold text-primary">{preview.description}</span>
              )}
              <code className="rounded bg-grey-50 px-1.5 py-0.5 font-mono text-[11px] text-text-muted">
                {preview.normalized}
              </code>
            </div>
          </>
        ) : (
          <span role="alert" className="font-medium text-danger-700">{preview.error}</span>
        )}
      </div>
    </div>
  );
}
