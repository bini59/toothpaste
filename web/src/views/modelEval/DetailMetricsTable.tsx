import { ArrowDown, ArrowUp, AlertTriangle } from "lucide-react";
import { useMemo, useState } from "react";
import { Badge, Card, cn } from "../../ui";
import { findBestMetricKeys, seriesStyleAt, sortByMetric } from "./helpers";

export interface DetailTableColumn<T> {
  id: string;
  label: string;
  align?: "left" | "right";
  direction?: "higher" | "lower";
  getSortValue: (row: T) => number | string | null | undefined;
  getBestValue?: (row: T) => number | null | undefined;
  render: (row: T, isBest: boolean) => React.ReactNode;
}

export interface DetailTableRowBase {
  key: string;
  label: string;
  rank: number | null;
  colorIndex: number;
  lowSample?: boolean;
}

export function DetailMetricsTable<T extends DetailTableRowBase>({
  title,
  subtitle,
  rows,
  columns,
  defaultSortId,
}: {
  title: string;
  subtitle?: string;
  rows: readonly T[];
  columns: readonly DetailTableColumn<T>[];
  defaultSortId: string;
}) {
  const [sortId, setSortId] = useState(defaultSortId);
  const [sortDir, setSortDir] = useState<"asc" | "desc">("desc");

  const matchedCol = columns.find((c) => c.id === sortId);
  const activeCol = matchedCol ?? columns[0];
  const effectiveSortDir: "asc" | "desc" = matchedCol ? sortDir : "desc";

  const sortedRows = useMemo(() => {
    if (!activeCol) return [...rows];
    return sortByMetric(rows, activeCol.getSortValue, effectiveSortDir);
  }, [rows, activeCol, effectiveSortDir]);

  const bestMap = useMemo(() => {
    const specs = columns
      .filter((c): c is DetailTableColumn<T> & { direction: "higher" | "lower"; getBestValue: (row: T) => number | null | undefined } =>
        Boolean(c.direction && c.getBestValue),
      )
      .map((c) => ({ id: c.id, direction: c.direction, getValue: c.getBestValue }));
    return findBestMetricKeys(rows, specs);
  }, [rows, columns]);

  const toggleSort = (col: DetailTableColumn<T>) => {
    if (col.id === sortId) {
      setSortDir((prev) => (prev === "desc" ? "asc" : "desc"));
    } else {
      setSortId(col.id);
      setSortDir(col.direction === "lower" ? "asc" : "desc");
    }
  };

  if (rows.length === 0) return null;

  return (
    <Card className="overflow-hidden">
      <div className="flex flex-wrap items-center justify-between gap-2 border-b border-border px-4 py-3">
        <div>
          <h3 className="text-sm font-semibold text-text-main">{title}</h3>
          {subtitle && <p className="mt-0.5 text-xs text-text-muted">{subtitle}</p>}
        </div>
        <Badge status="success">항목별 최고값 강조</Badge>
      </div>
      <div className="overflow-x-auto">
        <table className="w-full min-w-[680px] border-collapse text-left">
          <thead>
            <tr>
              <th
                scope="col"
                className="whitespace-nowrap border-b border-border bg-grey-50 px-3 py-2.5 text-xs font-semibold text-text-muted"
              >
                순위 / 모델
              </th>
              {columns.map((col) => {
                const active = col.id === activeCol?.id;
                const ariaSort = active ? (effectiveSortDir === "asc" ? "ascending" : "descending") : "none";
                return (
                  <th
                    key={col.id}
                    scope="col"
                    aria-sort={ariaSort}
                    className={cn(
                      "whitespace-nowrap border-b border-border bg-grey-50 px-3 py-2.5 text-xs font-semibold text-text-muted",
                      col.align === "left" ? "text-left" : "text-right",
                    )}
                  >
                    <button
                      type="button"
                      onClick={() => toggleSort(col)}
                      className={cn(
                        "inline-flex cursor-pointer items-center gap-1 hover:text-text-main",
                        active && "text-primary",
                      )}
                    >
                      <span>{col.label}</span>
                      {active && (effectiveSortDir === "desc" ? <ArrowDown className="h-3 w-3" /> : <ArrowUp className="h-3 w-3" />)}
                    </button>
                  </th>
                );
              })}
            </tr>
          </thead>
          <tbody className="[&_tr:last-child_td]:border-b-0">
            {sortedRows.map((row) => {
              const style = seriesStyleAt(row.colorIndex);
              return (
                <tr key={row.key} className="hover:bg-grey-50">
                  <td className="border-b border-border px-3 py-2.5 text-sm">
                    <div className="flex items-center gap-2">
                      <span className="w-7 shrink-0 tabular-nums text-xs font-semibold text-text-muted">
                        {row.rank !== null ? `#${row.rank}` : "-"}
                      </span>
                      <span className={cn("h-2 w-2 shrink-0 rounded-full", style.swatch)} aria-hidden />
                      <span className="font-medium text-text-main">{row.label}</span>
                      {row.lowSample && (
                        <AlertTriangle
                          className="h-3.5 w-3.5 shrink-0 text-warning-600"
                          aria-label="표본 부족"
                        />
                      )}
                    </div>
                  </td>
                  {columns.map((col) => {
                    const isBest = Boolean(bestMap[col.id]?.has(row.key));
                    return (
                      <td
                        key={col.id}
                        className={cn(
                          "whitespace-nowrap border-b border-border px-3 py-2.5 text-sm tabular-nums",
                          col.align === "left" ? "text-left" : "text-right",
                          isBest ? "bg-success-50 font-semibold text-success-800" : "text-text-main",
                        )}
                      >
                        {col.render(row, isBest)}
                      </td>
                    );
                  })}
                </tr>
              );
            })}
          </tbody>
        </table>
      </div>
    </Card>
  );
}
