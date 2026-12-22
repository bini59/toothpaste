import { Check, ChevronDown, ChevronRight } from "lucide-react";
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

function ModelChipButton({
  opt,
  selected,
  colorIdx,
  onToggle,
}: {
  opt: ModelChipOption;
  selected: boolean;
  colorIdx: number;
  onToggle: (key: string) => void;
}) {
  const style = seriesStyleAt(colorIdx);
  return (
    <button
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
      <span className="max-w-[24rem] truncate">{opt.label}</span>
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
}

export function ModelSelector({
  title,
  description,
  options,
  collapsedOptions,
  collapsedSectionLabel = "표본 적은 모델",
  collapsedSectionHint,
  collapsedExpanded = false,
  onToggleCollapsed,
  collapsedEmptyNotice,
  selectAllLabel = "전체 선택",
  selectAllDisabled,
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
  collapsedOptions?: readonly ModelChipOption[];
  collapsedSectionLabel?: string;
  collapsedSectionHint?: string;
  collapsedExpanded?: boolean;
  onToggleCollapsed?: () => void;
  collapsedEmptyNotice?: string;
  selectAllLabel?: string;
  selectAllDisabled?: boolean;
  selectedKeys: ReadonlySet<string>;
  colorIndexByKey: ReadonlyMap<string, number>;
  onToggle: (key: string) => void;
  onSelectAll: () => void;
  onClearAll: () => void;
  extraAction?: React.ReactNode;
  emptyText?: string;
  groupByTool?: boolean;
}) {
  const hasCollapsedSection = Boolean(collapsedOptions && collapsedOptions.length > 0);
  const allOptions = hasCollapsedSection && collapsedOptions ? [...options, ...collapsedOptions] : options;
  const activeCount = allOptions.filter((o) => selectedKeys.has(o.key)).length;
  const collapsedSelectedCount = hasCollapsedSection && collapsedOptions
    ? collapsedOptions.filter((o) => selectedKeys.has(o.key)).length
    : 0;

  const grouped = groupByTool
    ? options.reduce<Array<{ tool: string; items: ModelChipOption[] }>>((acc, item) => {
        const existing = acc.find((g) => g.tool === item.tool);
        if (existing) existing.items.push(item);
        else acc.push({ tool: item.tool, items: [item] });
        return acc;
      }, [])
    : [{ tool: "", items: [...options] }];

  const isSelectAllDisabled = selectAllDisabled ?? (allOptions.length === 0 || activeCount === allOptions.length);

  return (
    <Card className="p-4">
      <div className="mb-3 flex flex-wrap items-start justify-between gap-2">
        <div className="min-w-0">
          <div className="flex flex-wrap items-center gap-2">
            <h2 className="text-sm font-semibold text-text-main">{title}</h2>
            <Badge status={activeCount > 0 ? "info" : "draft"}>
              {activeCount} / {allOptions.length} 선택
            </Badge>
          </div>
          {description && <p className="mt-0.5 text-xs text-text-muted">{description}</p>}
        </div>
        <div className="flex flex-wrap items-center gap-1.5">
          {extraAction}
          <Button size="sm" variant="secondary" disabled={isSelectAllDisabled} onClick={onSelectAll}>
            {selectAllLabel}
          </Button>
          <Button size="sm" variant="secondary" disabled={activeCount === 0} onClick={onClearAll}>
            선택 해제
          </Button>
        </div>
      </div>

      {allOptions.length === 0 ? (
        <p className="text-xs text-text-muted">{emptyText}</p>
      ) : (
        <div className="space-y-3">
          {options.length > 0 ? (
            grouped.map((group) => (
              <div key={group.tool || "all"} className="flex flex-col gap-1.5">
                {groupByTool && group.tool && (
                  <div className="text-[11px] font-semibold uppercase tracking-wide text-text-muted">
                    {group.tool}
                  </div>
                )}
                <div className="flex flex-wrap gap-2">
                  {group.items.map((opt) => (
                    <ModelChipButton
                      key={opt.key}
                      opt={opt}
                      selected={selectedKeys.has(opt.key)}
                      colorIdx={colorIndexByKey.get(opt.key) ?? 0}
                      onToggle={onToggle}
                    />
                  ))}
                </div>
              </div>
            ))
          ) : collapsedEmptyNotice ? (
            <p className="text-xs text-text-muted">{collapsedEmptyNotice}</p>
          ) : null}

          {hasCollapsedSection && collapsedOptions && (
            <div className={cn("space-y-2", options.length > 0 && "border-t border-border pt-2.5")}>
              <button
                type="button"
                aria-expanded={collapsedExpanded}
                onClick={onToggleCollapsed}
                className="inline-flex cursor-pointer flex-wrap items-center gap-1.5 rounded-lg border border-border bg-grey-50 px-2.5 py-1.5 text-xs font-medium text-text-muted transition-colors outline-none hover:border-grey-300 hover:bg-grey-100 hover:text-text-main focus-visible:ring-2 focus-visible:ring-primary-200"
              >
                {collapsedExpanded ? (
                  <ChevronDown className="h-3.5 w-3.5 shrink-0" aria-hidden />
                ) : (
                  <ChevronRight className="h-3.5 w-3.5 shrink-0" aria-hidden />
                )}
                <span>
                  {collapsedExpanded
                    ? `${collapsedSectionLabel} 접기`
                    : `${collapsedSectionLabel} ${collapsedOptions.length}개 보기`}
                  {collapsedSectionHint ? ` (${collapsedSectionHint})` : ""}
                </span>
                {collapsedSelectedCount > 0 && (
                  <Badge status="info" className="tabular-nums">
                    {collapsedSelectedCount}개 선택됨
                  </Badge>
                )}
              </button>

              {collapsedExpanded && (
                <div className="flex flex-wrap gap-2">
                  {collapsedOptions.map((opt) => (
                    <ModelChipButton
                      key={opt.key}
                      opt={opt}
                      selected={selectedKeys.has(opt.key)}
                      colorIdx={colorIndexByKey.get(opt.key) ?? 0}
                      onToggle={onToggle}
                    />
                  ))}
                </div>
              )}
            </div>
          )}
        </div>
      )}
    </Card>
  );
}
