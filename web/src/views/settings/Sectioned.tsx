import { cn } from "../../ui";
import { same } from "./values";

/** [address key, label, the top-level setting keys the section edits (for its unsaved mark)] */
export type SectionDef = readonly [string, string, readonly string[]];
export type SectionGroup = {
  label?: string;
  before?: React.ReactNode;
  defs: readonly SectionDef[];
  draft: Record<string, unknown>;
  original: Record<string, unknown>;
};
/** the section an address names, "" when it names none (then wide screens show the first, narrow ones the list) */
export const sectionOf = (defs: readonly SectionDef[], key: string) => (defs.some((x) => x[0] === key) ? key : "");
/**
 * The chat page's layout for settings (TP-125): the section list on the left, the one chosen section on the right.
 * Below lg: only the list, or only the chosen section with a link back to the list.
 */
export function Sectioned({ label, groups, cur, shown, href, children }: {
  label: string; groups: readonly SectionGroup[]; cur: string; shown: string; href: (key: string) => string; children: React.ReactNode;
}) {
  return (
    <div className="lg:flex lg:items-start lg:gap-6">
      <nav aria-label={label} className={cn("space-y-4 lg:sticky lg:top-20 lg:max-h-[calc(100dvh-6rem)] lg:w-52 lg:shrink-0 lg:overflow-y-auto", cur && "hidden lg:block")}>
        {groups.map(({ label, before, defs, draft, original }) => (
          <div key={label ?? ""} className="space-y-0.5">
            {label && <h2 className="px-3 pb-1 text-xs font-semibold text-text-muted">{label}</h2>}
            {before}
            {defs.map(([key, name, keys]) => {
              const dirty = keys.some((k) => !same(draft[k], original[k]));
              return (
                <a key={key} href={href(key)} aria-current={key === cur ? "page" : undefined}
                  className={cn("flex items-center gap-2 rounded-lg px-3 py-2 text-sm font-medium transition-colors",
                    key === cur ? "bg-primary-50 text-primary-700"
                      : key === shown ? "text-text-main hover:bg-grey-50 lg:bg-primary-50 lg:text-primary-700" : "text-text-main hover:bg-grey-50")}>
                  <span className="min-w-0 flex-1 truncate">{name}</span>
                  {dirty && <span className="h-2 w-2 shrink-0 rounded-full bg-warning-500" role="img" aria-label="저장 안 한 변경" title="저장 안 한 변경" />}
                </a>
              );
            })}
          </div>
        ))}
      </nav>
      <div className={cn("min-w-0 flex-1", !cur && "hidden lg:block")}>
        {cur && <a href={href("")} className="mb-3 inline-block text-xs font-semibold text-primary-700 lg:hidden">← {label}</a>}
        {children}
      </div>
    </div>
  );
}
