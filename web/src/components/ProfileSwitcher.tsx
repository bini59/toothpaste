import { AlertTriangle, ArrowUpCircle, Check, ChevronsUpDown, Pencil, Plus, Server } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { evaluateServerCapabilities, type CapabilityReport } from "../app/capabilities";
import {
  formatProfileHost,
  PROFILE_COLOR_STYLES,
  type ServerMeta,
  type ServerProfile,
} from "../app/profiles";
import { Badge, cn } from "../ui";

export interface ProfileSwitcherProps {
  profiles: ServerProfile[];
  activeProfile: ServerProfile;
  activeServerMeta?: ServerMeta | null;
  activeMetaLegacy?: boolean;
  appVersion?: string;
  collapsed?: boolean;
  compact?: boolean;
  onSelect: (id: string) => void;
  onAdd: () => void;
  onEdit: (profile: ServerProfile) => void;
}

function profileDisplayName(profile: ServerProfile): string {
  if (profile.isDefault) {
    return profile.meta?.name?.trim() || profile.name;
  }
  return profile.name;
}

function getProfileReport(
  profile: ServerProfile,
  activeProfileId: string,
  activeServerMeta: ServerMeta | null | undefined,
  activeMetaLegacy: boolean | undefined,
  appVersion: string | undefined,
): CapabilityReport {
  const isActive = profile.id === activeProfileId;
  const meta = isActive ? (activeServerMeta ?? profile.meta) : profile.meta;
  const metaLegacy = isActive
    ? Boolean(activeMetaLegacy || profile.metaLegacy)
    : Boolean(profile.metaLegacy);
  return evaluateServerCapabilities(meta, {
    isRemote: Boolean(profile.url),
    metaLegacy,
    appVersion,
  });
}

/** Workspace-style backend server switcher rendered at the top of the sidebar (or in Login/Offline gates). */
export function ProfileSwitcher({
  profiles,
  activeProfile,
  activeServerMeta,
  activeMetaLegacy = false,
  appVersion,
  collapsed = false,
  compact = false,
  onSelect,
  onAdd,
  onEdit,
}: ProfileSwitcherProps) {
  const [open, setOpen] = useState(false);
  const rootRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!open || typeof document === "undefined") return;
    const onPointerDown = (e: PointerEvent) => {
      if (rootRef.current && !rootRef.current.contains(e.target as Node)) {
        setOpen(false);
      }
    };
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") setOpen(false);
    };
    document.addEventListener("pointerdown", onPointerDown);
    document.addEventListener("keydown", onKeyDown);
    return () => {
      document.removeEventListener("pointerdown", onPointerDown);
      document.removeEventListener("keydown", onKeyDown);
    };
  }, [open]);

  const activeStyle = PROFILE_COLOR_STYLES[activeProfile.color] ?? PROFILE_COLOR_STYLES.primary;
  const activeTitle = profileDisplayName(activeProfile);
  const activeHost = formatProfileHost(activeProfile.url);
  const activeReport = getProfileReport(
    activeProfile,
    activeProfile.id,
    activeServerMeta,
    activeMetaLegacy,
    appVersion,
  );
  const activeIsFrontendOutdated = activeReport.status === "frontend_outdated";
  const collapsedTitle = collapsed
    ? activeReport.tooltip
      ? `${activeTitle} (${activeHost}) · ${activeReport.tooltip}`
      : `${activeTitle} (${activeHost})`
    : activeReport.tooltip ?? undefined;

  return (
    <div
      ref={rootRef}
      data-profile-switcher
      className={cn(
        "relative",
        compact ? "inline-block" : "shrink-0 border-b border-border px-2 py-2",
      )}
    >
      <button
        type="button"
        aria-haspopup="menu"
        aria-expanded={open}
        aria-label={`서버 프로필 전환 (${activeTitle})`}
        title={collapsedTitle}
        onClick={() => setOpen((cur) => !cur)}
        className={cn(
          "flex cursor-pointer items-center gap-2.5 rounded-lg border border-border bg-grey-50 px-2.5 py-2 text-left transition-colors hover:bg-grey-100 outline-none focus-visible:ring-2 focus-visible:ring-primary-200",
          compact ? "min-w-56" : "w-full",
          collapsed && "lg:justify-center lg:px-2",
        )}
      >
        <span
          aria-hidden="true"
          className={cn("relative flex h-6 w-6 shrink-0 items-center justify-center rounded-md text-xs font-bold text-white", activeStyle.dot)}
        >
          {activeProfile.isDefault ? (
            <Server className="h-3.5 w-3.5" />
          ) : (
            activeTitle.slice(0, 1).toUpperCase()
          )}
          {activeReport.hasWarning && (
            <span
              className={cn(
                "absolute -top-1 -right-1 hidden h-2.5 w-2.5 rounded-full border border-surface",
                activeIsFrontendOutdated ? "bg-info-500" : "bg-warning-500",
                collapsed && "lg:block",
              )}
            />
          )}
        </span>
        <span className={cn("min-w-0 flex-1", collapsed && "lg:hidden")}>
          <span className="flex items-center gap-1.5">
            <span className="truncate text-xs font-semibold text-text-main">{activeTitle}</span>
            {activeReport.hasWarning && activeReport.shortBadgeLabel && (
              <Badge
                status={activeIsFrontendOutdated ? "info" : "warning"}
                title={activeReport.tooltip ?? undefined}
                data-profile-compat-trigger={activeReport.status}
                className="shrink-0 px-1.5 py-0 text-[10px]"
              >
                {activeIsFrontendOutdated ? (
                  <ArrowUpCircle className="h-2.5 w-2.5 shrink-0" />
                ) : (
                  <AlertTriangle className="h-2.5 w-2.5 shrink-0" />
                )}
                <span>{activeReport.shortBadgeLabel}</span>
              </Badge>
            )}
          </span>
          <span className="block truncate font-mono text-[11px] text-text-muted">{activeHost}</span>
        </span>
        <ChevronsUpDown className={cn("h-4 w-4 shrink-0 text-text-muted", collapsed && "lg:hidden")} />
      </button>

      {open && (
        <div
          role="menu"
          aria-label="서버 프로필 목록"
          className={cn(
            "absolute z-50 mt-1.5 rounded-xl border border-border bg-surface p-1.5 shadow-lg",
            compact ? "right-0 w-72" : collapsed ? "left-2 w-64" : "inset-x-2",
          )}
        >
          <div className="px-2 py-1 text-[11px] font-semibold uppercase tracking-wider text-text-muted">
            연결할 서버
          </div>
          <div className="max-h-64 space-y-0.5 overflow-y-auto">
            {profiles.map((profile) => {
              const style = PROFILE_COLOR_STYLES[profile.color] ?? PROFILE_COLOR_STYLES.primary;
              const selected = profile.id === activeProfile.id;
              const title = profileDisplayName(profile);
              const host = formatProfileHost(profile.url);
              const report = getProfileReport(
                profile,
                activeProfile.id,
                activeServerMeta,
                activeMetaLegacy,
                appVersion,
              );
              const isFrontendOutdated = report.status === "frontend_outdated";
              return (
                <div
                  key={profile.id}
                  className={cn(
                    "flex items-center gap-1.5 rounded-lg px-1.5 py-1",
                    selected ? "bg-primary-50" : "hover:bg-grey-50",
                  )}
                >
                  <button
                    type="button"
                    role="menuitemradio"
                    aria-checked={selected}
                    title={report.tooltip ?? undefined}
                    onClick={() => {
                      setOpen(false);
                      onSelect(profile.id);
                    }}
                    className="flex min-w-0 flex-1 cursor-pointer items-center gap-2 rounded-md px-1 py-1 text-left outline-none focus-visible:ring-2 focus-visible:ring-primary-200"
                  >
                    <span
                      aria-hidden="true"
                      className={cn("h-2.5 w-2.5 shrink-0 rounded-full", style.dot)}
                    />
                    <span className="min-w-0 flex-1">
                      <span className="flex items-center gap-1.5">
                        <span className="truncate text-xs font-semibold text-text-main">
                          {title}
                          {profile.isDefault && (
                            <span className="ml-1 font-normal text-text-muted">(기본)</span>
                          )}
                        </span>
                        {report.hasWarning && report.shortBadgeLabel && (
                          <Badge
                            status={isFrontendOutdated ? "info" : "warning"}
                            title={report.tooltip ?? undefined}
                            data-profile-compat={report.status}
                            className="shrink-0 px-1.5 py-0 text-[10px]"
                          >
                            {isFrontendOutdated ? (
                              <ArrowUpCircle className="h-2.5 w-2.5 shrink-0" />
                            ) : (
                              <AlertTriangle className="h-2.5 w-2.5 shrink-0" />
                            )}
                            <span>{report.shortBadgeLabel}</span>
                          </Badge>
                        )}
                      </span>
                      <span className="block truncate font-mono text-[11px] text-text-muted">
                        {host}
                        {profile.login ? ` · ${profile.login}` : ""}
                      </span>
                    </span>
                    {selected && <Check className="h-3.5 w-3.5 shrink-0 text-primary" />}
                  </button>
                  {!profile.isDefault && (
                    <button
                      type="button"
                      aria-label={`${title} 프로필 편집`}
                      title="프로필 편집"
                      onClick={(e) => {
                        e.stopPropagation();
                        setOpen(false);
                        onEdit(profile);
                      }}
                      className="shrink-0 cursor-pointer rounded-md p-1.5 text-text-muted hover:bg-grey-100 hover:text-text-main outline-none focus-visible:ring-2 focus-visible:ring-primary-200"
                    >
                      <Pencil className="h-3.5 w-3.5" />
                    </button>
                  )}
                </div>
              );
            })}
          </div>
          <div className="mt-1 border-t border-border pt-1">
            <button
              type="button"
              role="menuitem"
              onClick={() => {
                setOpen(false);
                onAdd();
              }}
              className="flex w-full cursor-pointer items-center gap-2 rounded-lg px-2.5 py-2 text-xs font-semibold text-primary hover:bg-primary-50 outline-none focus-visible:ring-2 focus-visible:ring-primary-200"
            >
              <Plus className="h-3.5 w-3.5 shrink-0" />
              <span>서버 추가</span>
            </button>
          </div>
        </div>
      )}
    </div>
  );
}
