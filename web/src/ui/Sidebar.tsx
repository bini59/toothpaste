import { ChevronDown, Ellipsis } from "lucide-react";
import { useEffect, useId, useState } from "react";
import { cn } from "./cn";

/** active: true on the current page, or "location" on a link to the current section.
 * status: shown only as a tooltip and to screen readers (the icon carries it visually), so the label never changes length.
 * placeholder: an invisible, inert row that holds the place of an item still loading. */
export type SidebarItem = { label: string; icon: React.ComponentType<{ className?: string }>; href: string; active?: boolean | "location"; onClick?: () => void; status?: string; placeholder?: boolean };
const named = (it: SidebarItem) => (it.status ? `${it.label} · ${it.status}` : it.label);
const current = (it: SidebarItem) => it.active === true ? "page" : it.active || undefined;
/** a placeholder gets no href (not focusable) and aria-hidden; the callers add `invisible` */
const inert = (it: SidebarItem) => (it.placeholder ? { "aria-hidden": true } : { href: it.href, onClick: it.onClick });
/** a collapsible category of items */
export type SidebarGroup = { label: string; items: SidebarItem[] };
/** a collapsible secondary menu ("더보기") matching the desktop sidebar */
export type SidebarMore = {
  kind: "more";
  label: string;
  activeLabel?: string | null;
  badge?: string;
  badgeTone?: "warning" | "info";
  tooltip?: string;
  items: SidebarItem[];
};
export type SidebarEntry = SidebarItem | SidebarGroup | SidebarMore;

const isGroup = (e: SidebarEntry): e is SidebarGroup => "items" in e && !("kind" in e);
const isMore = (e: SidebarEntry): e is SidebarMore => "kind" in e && e.kind === "more";
const slide = "transition-[width,transform] duration-300 ease-[cubic-bezier(0.4,0,0.2,1)]";

function NavLink({ item, small, rail }: { item: SidebarItem; small?: boolean; rail?: boolean }) {
  const Icon = item.icon;
  // Keep absolutely positioned screen-reader labels in the same scroll container as their links.
  return (
    <a {...inert(item)} aria-current={current(item)} title={rail ? named(item) : undefined}
      className={cn("relative flex cursor-pointer items-center gap-3 rounded-lg px-3 py-2 text-sm", item.placeholder && "invisible",
        rail && "lg:justify-center lg:py-2.5",
        item.active ? "bg-primary-50 font-semibold text-primary-700" : "font-medium text-text-muted hover:bg-grey-50 hover:text-text-main")}>
      <Icon className={cn("shrink-0", small ? "h-4 w-4" : "h-5 w-5")} />
      <span className={cn("truncate", rail && "lg:sr-only")} title={named(item)}>
        {item.label}{item.status && <span className="sr-only"> · {item.status}</span>}
      </span>
    </a>
  );
}

function Group({ group }: { group: SidebarGroup }) {
  const [open, setOpen] = useState(true);
  return (
    <li>
      <button type="button" onClick={() => setOpen((o) => !o)} aria-expanded={open}
        className="flex w-full cursor-pointer items-center justify-between rounded-md px-3 pb-1 pt-3 text-[11px] font-semibold uppercase tracking-wider text-text-muted transition-colors hover:text-text-main">
        <span className="truncate">{group.label}</span>
        <ChevronDown className={cn("h-3.5 w-3.5 shrink-0 transition-transform", !open && "-rotate-90")} />
      </button>
      {open && (
        <ul className="ml-4 flex flex-col gap-0.5 border-l border-border pl-2">
          {group.items.map((it) => <li key={it.label}><NavLink item={it} small /></li>)}
        </ul>
      )}
    </li>
  );
}

function MoreMenu({ more, open, onToggle }: { more: SidebarMore; open: boolean; onToggle: () => void }) {
  const menuId = useId();
  const active = Boolean(more.activeLabel);
  const displayLabel = more.activeLabel ? `${more.label} · ${more.activeLabel}` : more.label;
  const badgeClass = more.badgeTone === "warning"
    ? "bg-warning-100 text-warning-800"
    : "bg-info-100 text-info-800";
  return (
    <li data-sidebar-more>
      <button
        type="button"
        data-sidebar-more-trigger
        onClick={onToggle}
        aria-expanded={open}
        aria-controls={menuId}
        aria-label={more.tooltip ?? displayLabel}
        title={more.tooltip ?? displayLabel}
        className={cn(
          "flex w-full cursor-pointer items-center justify-between gap-2 rounded-lg px-3 py-2 text-sm transition-colors",
          active
            ? "bg-primary-50 font-semibold text-primary-700"
            : open
              ? "bg-grey-50 font-medium text-text-main"
              : "font-medium text-text-muted hover:bg-grey-50 hover:text-text-main",
        )}
      >
        <span className="flex min-w-0 flex-1 items-center gap-3">
          <Ellipsis className="h-5 w-5 shrink-0" />
          <span className="truncate">{displayLabel}</span>
        </span>
        <span className="flex shrink-0 items-center gap-1.5">
          {more.badge && (
            <span className={cn("rounded-full px-1.5 py-0.5 text-[11px] font-semibold leading-none tabular-nums", badgeClass)}>
              {more.badge}
            </span>
          )}
          <ChevronDown className={cn("h-3.5 w-3.5 shrink-0 transition-transform", !open && "-rotate-90")} />
        </span>
      </button>
      {open && (
        <ul id={menuId} className="ml-4 mt-1 flex flex-col gap-0.5 border-l border-border pl-2">
          {more.items.map((it) => <li key={it.href || it.label}><NavLink item={it} small /></li>)}
        </ul>
      )}
    </li>
  );
}

/**
 * Fixed sidebar on desktop (the logo button collapses it to an icon rail), overlay drawer on mobile.
 * The rail flattens groups into icons and shows `SidebarMore` as a button that expands the sidebar and opens the menu.
 * The whole sidebar scrolls if the navigation and footer cannot fit.
 */
export function Sidebar({ serviceName, version, logo, topSlot, items, collapsed, onCollapsedChange, mobileOpen, onMobileClose, className, footer, bottomBar }: {
  serviceName: string; version: string; logo: React.ReactNode; topSlot?: React.ReactNode; items: SidebarEntry[];
  collapsed: boolean; onCollapsedChange: (collapsed: boolean) => void;
  mobileOpen: boolean; onMobileClose: () => void; className?: string; footer?: React.ReactNode; bottomBar?: React.ReactNode;
}) {
  const moreEntry = items.find(isMore);
  const moreActive = Boolean(moreEntry?.activeLabel);
  const [moreOpen, setMoreOpen] = useState(moreActive);
  useEffect(() => {
    setMoreOpen(moreActive);
  }, [moreActive]);
  const railEntries = items.flatMap((e) => (isGroup(e) ? e.items : [e]));
  return (
    <>
      <div aria-hidden={!mobileOpen} onClick={onMobileClose}
        className={cn("fixed inset-0 z-50 bg-black/40 backdrop-blur-sm lg:hidden", slide, mobileOpen ? "opacity-100" : "pointer-events-none opacity-0")} />
      <aside className={cn("safe-top safe-bottom fixed inset-y-0 left-0 z-50 flex w-[260px] max-w-[85vw] flex-col overflow-y-auto border-r border-border bg-surface lg:max-w-none",
        // transform, not Tailwind's translate-x (the translate property): `slide` transitions transform
        collapsed ? "lg:w-[72px]" : "lg:w-[260px]", mobileOpen ? "transform-none" : "[transform:translateX(-100%)] lg:transform-none", slide, className)}>
        <div className="flex h-14 shrink-0 items-center gap-2 border-b border-border px-3">
          <button type="button" onClick={() => onCollapsedChange(!collapsed)} aria-label={collapsed ? "Expand sidebar" : "Collapse sidebar"} aria-expanded={!collapsed}
            className={cn("shrink-0 cursor-pointer rounded-lg transition-opacity hover:opacity-70 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-primary-200", collapsed && "lg:mx-auto")}>
            {logo}
          </button>
          <div className={cn("flex min-w-0 flex-1 items-baseline gap-1.5", collapsed && "lg:hidden")}>
            <span className="truncate text-sm font-bold tracking-tight text-text-main">{serviceName}</span>
            <span className="shrink-0 text-[10px] font-semibold text-text-muted">v{version}</span>
          </div>
        </div>
        {topSlot}
        <nav className={cn("min-h-20 flex-1 overflow-y-auto px-2 py-2", collapsed && "lg:hidden")}>
          <ul className="flex flex-col gap-1">
            {items.map((e) => {
              if (isMore(e)) {
                return <MoreMenu key={e.label} more={e} open={moreOpen} onToggle={() => setMoreOpen((o) => !o)} />;
              }
              if (isGroup(e)) {
                return <Group key={e.label} group={e} />;
              }
              return <li key={e.label}><NavLink item={e} /></li>;
            })}
          </ul>
        </nav>
        <nav className={cn("hidden min-h-20 flex-1 overflow-y-auto px-2 py-2", collapsed && "lg:block")}>
          <ul className="flex flex-col gap-1">
            {railEntries.map((e) => {
              if (isMore(e)) {
                const label = e.activeLabel ? `${e.label} · ${e.activeLabel}` : e.label;
                const dotClass = e.badgeTone === "warning" ? "bg-warning-500" : "bg-info-500";
                return (
                  <li key={e.label}>
                    <button
                      type="button"
                      data-sidebar-more-rail
                      onClick={() => { setMoreOpen(true); onCollapsedChange(false); }}
                      aria-label={e.tooltip ?? label}
                      title={e.tooltip ?? label}
                      className={cn(
                        "relative flex w-full cursor-pointer items-center justify-center rounded-lg px-3 py-2.5 text-sm",
                        e.activeLabel
                          ? "bg-primary-50 font-semibold text-primary-700"
                          : "font-medium text-text-muted hover:bg-grey-50 hover:text-text-main",
                      )}
                    >
                      <Ellipsis className="h-5 w-5 shrink-0" />
                      {e.badge && (
                        <span aria-hidden className={cn("absolute right-2.5 top-2 h-2 w-2 rounded-full ring-2 ring-surface", dotClass)} />
                      )}
                    </button>
                  </li>
                );
              }
              return <li key={e.label}><NavLink item={e} rail /></li>;
            })}
          </ul>
        </nav>
        {footer}
        {bottomBar}
      </aside>
    </>
  );
}
