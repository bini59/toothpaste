import { Check } from "lucide-react";
import { Badge, Button, Card, cn } from "../../ui";
import { seriesStyleAt } from "./helpers";

export interface ModelChipOption {
  key: string;
  label: string;
  tool: string;
  sublabel?: string;
  badge?: string;
  unavailable?: boolean;
  mutedNote?: string;
}

export function ModelSelector({
  title,
  description,
  options,
  selectedKeys,
  colorIndexByKey,
  onToggle,
  onSelectAll,
  onClearAll,
  extraAction,
  emptyText = "선택할 수 있는 모델이 아직 없어요.",
  groupByTool = false,
}: {
  title: string;
  description?: string;
  options: readonly ModelChipOption[];
  selectedKeys: ReadonlySet<string>;
  colorIndexByKey: ReadonlyMap<string, number>;
  onToggle: (key: string) => void;
  onSelectAll: () => void;
  onClearAll: () => void;
  extraAction?: React.ReactNode;
  emptyText?: string;
  groupByTool?: boolean;
}) {
  const activeCount = options.filter((o) => selectedKeys.has(o.key)).length;

  const grouped = groupByTool
    ? options.reduce<Array<{ tool: string; items: ModelChipOption[] }>>((acc, item) => {
        const existing = acc.find((g) => g.tool === item.tool);
        if (existing) existing.items.push(item);
        else acc.push({ tool: item.tool, items: [item] });
        return acc;
      }, [])
    : [{ tool: "", items: [...options] }];

  return (
    <Card className="p-4">
      <div className="mb-3 flex flex-wrap items-start justify-between gap-2">
        <div className="min-w-0">
          <div className="flex flex-wrap items-center gap-2">
            <h2 className="text-sm font-semibold text-text-main">{title}</h2>
            <Badge status={activeCount > 0 ? "info" : "draft"}>
              {activeCount} / {options.length} 선택
            </Badge>
          </div>
          {description && <p className="mt-0.5 text-xs text-text-muted">{description}</p>}
        </div>
        <div className="flex flex-wrap items-center gap-1.5">
          {extraAction}
          <Button size="sm" variant="secondary" disabled={options.length === 0 || activeCount === options.length} onClick={onSelectAll}>
            전체 선택
          </Button>
          <Button size="sm" variant="secondary" disabled={activeCount === 0} onClick={onClearAll}>
            선택 해제
          </Button>
        </div>
      </div>

      {options.length === 0 ? (
        <p className="text-xs text-text-muted">{emptyText}</p>
      ) : (
        <div className="space-y-3">
          {grouped.map((group) => (
            <div key={group.tool || "all"} className="flex flex-col gap-1.5">
              {groupByTool && group.tool && (
                <div className="text-[11px] font-semibold uppercase tracking-wide text-text-muted">
                  {group.tool}
                </div>
              )}
              <div className="flex flex-wrap gap-2">
                {group.items.map((opt) => {
                  const selected = selectedKeys.has(opt.key);
                  const colorIdx = colorIndexByKey.get(opt.key) ?? 0;
                  const style = seriesStyleAt(colorIdx);
                  return (
                    <button
                      key={opt.key}
                      type="button"
                      aria-pressed={selected}
                      onClick={() => onToggle(opt.key)}
                      title={opt.mutedNote || opt.label}
                      className={cn(
                        "inline-flex cursor-pointer items-center gap-1.5 rounded-full border px-3 py-1 text-xs font-medium transition-colors outline-none focus-visible:ring-2 focus-visible:ring-primary-200",
                        selected ? style.chipActive : "border-border bg-surface text-text-muted hover:border-grey-300 hover:bg-grey-50 hover:text-text-main",
                        opt.unavailable && !selected && "border-dashed",
                      )}
                    >
                      <span
                        className={cn(
                          "h-2 w-2 shrink-0 rounded-full",
                          selected ? style.swatch : "bg-grey-300",
                        )}
                        aria-hidden
                      />
                      <span className="max-w-[16rem] truncate">{opt.label}</span>
                      {opt.sublabel && (
                        <span className="tabular-nums text-[11px] opacity-80">{opt.sublabel}</span>
                      )}
                      {opt.badge && (
                        <span className="rounded bg-surface px-1 py-0 text-[10px] font-semibold text-text-muted">
                          {opt.badge}
                        </span>
                      )}
                      {selected && <Check className="h-3 w-3 shrink-0" aria-hidden />}
                    </button>
                  );
                })}
              </div>
            </div>
          ))}
        </div>
      )}
    </Card>
  );
}
