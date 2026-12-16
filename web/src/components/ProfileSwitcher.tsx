import { AlertTriangle, ArrowUpCircle, Check, ChevronsUpDown, Pencil, Plus, Server, Settings } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { formatProfileBadgeTooltip, type ProfileInboxState } from "../app/multiInbox";
import { evaluateServerCapabilities, type CapabilityReport } from "../app/capabilities";
import {
  formatProfileHost,
  PROFILE_COLOR_STYLES,
  profileDisplayName,
  type ServerMeta,
  type ServerProfile,
} from "../app/profiles";
import { Badge, cn } from "../ui";

type ConnectionDotState = "connected" | "reconnecting" | "disconnected";

export interface ActiveConnectionStatus {
  state: ConnectionDotState;
  tooltip: string;
}

export interface ProfileSwitcherProps {
  profiles: ServerProfile[];
  activeProfile: ServerProfile;
  profileInboxes?: Readonly<Record<string, ProfileInboxState>>;
  activeServerMeta?: ServerMeta | null;
  activeMetaLegacy?: boolean;
  appVersion?: string;
  connectionStatus?: ActiveConnectionStatus;
  collapsed?: boolean;
  compact?: boolean;
  defaultOpen?: boolean;
  onSelect: (id: string) => void;
  onAdd: () => void;
  onEdit: (profile: ServerProfile) => void;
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
  profileInboxes,
  activeServerMeta,
  activeMetaLegacy = false,
  appVersion,
  connectionStatus,
  collapsed = false,
  compact = false,
  defaultOpen = false,
  onSelect,
  onAdd,
  onEdit,
}: ProfileSwitcherProps) {
  const [open, setOpen] = useState(defaultOpen);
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
  const collapsedTitleParts = [
    collapsed ? `${activeTitle} (${activeHost})` : null,
    connectionStatus?.tooltip ?? null,
    activeReport.tooltip ?? null,
  ].filter(Boolean);
  const collapsedTitle = collapsedTitleParts.length > 0 ? collapsedTitleParts.join(" · ") : undefined;
  const connectionDotColor =
    connectionStatus?.state === "connected"
      ? "bg-success-500"
      : connectionStatus?.state === "reconnecting"
        ? "bg-warning-500"
        : "bg-danger-500";

  let anyUrgent = false;
  let otherTotal = 0;
  let otherUrgent = 0;
  for (const profile of profiles) {
    const st = profileInboxes?.[profile.id];
    if (st?.status !== "online") continue;
    if (st.badge.urgent > 0) anyUrgent = true;
    if (profile.id !== activeProfile.id) {
      otherTotal += st.badge.totalBadgeCount;
      otherUrgent += st.badge.urgent;
    }
  }
  const showTriggerDot = anyUrgent || (collapsed && otherTotal > 0);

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
        <span className="relative shrink-0">
          <span
            aria-hidden="true"
            className={cn("flex h-6 w-6 items-center justify-center rounded-md text-xs font-bold text-white", activeStyle.dot)}
          >
            {activeProfile.isDefault ? (
              <Server className="h-3.5 w-3.5" />
            ) : (
              activeTitle.slice(0, 1).toUpperCase()
            )}
          </span>
          {showTriggerDot && (
            <span
              aria-hidden="true"
              className={cn(
                "absolute -right-0.5 -top-0.5 h-2.5 w-2.5 rounded-full ring-2 ring-surface",
                anyUrgent ? "bg-danger-500" : "bg-info-500",
              )}
            />
          )}
          {activeReport.hasWarning && (
            <span
              aria-hidden="true"
              className={cn(
                "absolute hidden h-2.5 w-2.5 rounded-full border border-surface",
                showTriggerDot ? "-bottom-0.5 -right-0.5" : "-top-1 -right-1",
                activeIsFrontendOutdated ? "bg-info-500" : "bg-warning-500",
                collapsed && "lg:block",
              )}
            />
          )}
        </span>
        <span className={cn("min-w-0 flex-1", collapsed && "lg:hidden")}>
          <span className="flex items-center gap-1.5">
            <span className="truncate text-xs font-semibold text-text-main">{activeTitle}</span>
            {connectionStatus && (
              <span
                data-connection-status={connectionStatus.state}
                role="img"
                aria-label={connectionStatus.tooltip}
                title={connectionStatus.tooltip}
                className={cn("h-2 w-2 shrink-0 rounded-full", connectionDotColor)}
              />
            )}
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
        {profiles.length > 1 && otherTotal > 0 && (
          <span
            data-profile-other-unread
            title={`다른 서버 알림·미읽음 채팅 ${otherTotal}건`}
            className={cn(
              "inline-flex shrink-0 items-center justify-center rounded-full px-1.5 py-0.5 text-[11px] font-semibold tabular-nums",
              otherUrgent > 0 ? "bg-danger-100 text-danger-800" : "bg-info-100 text-info-800",
              collapsed && "lg:hidden",
            )}
          >
            +{otherTotal}
          </span>
        )}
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
              const inboxState = profileInboxes?.[profile.id];
              const badge = inboxState?.badge;
              const badgeTooltip = badge ? formatProfileBadgeTooltip(badge) : "";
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
                    {inboxState?.status === "offline" && (
                      <Badge status="draft" className="shrink-0">오프라인</Badge>
                    )}
                    {inboxState?.status === "unauthorized" && (
                      <Badge status="warning" className="shrink-0">
                        {inboxState.error === "인증 만료" ? "인증 만료" : "로그인 필요"}
                      </Badge>
                    )}
                    {inboxState?.status === "online" && badge && (badge.urgent > 0 || badge.totalBadgeCount > 0) && (
                      <span
                        className="flex shrink-0 items-center gap-1"
                        title={badgeTooltip || undefined}
                        aria-label={badgeTooltip || undefined}
                      >
                        {badge.urgent > 0 && (
                          <span
                            data-profile-urgent-dot={profile.id}
                            aria-hidden="true"
                            className="h-2 w-2 shrink-0 rounded-full bg-danger-500"
                          />
                        )}
                        {badge.totalBadgeCount > 0 && (
                          <span
                            data-profile-badge-count={profile.id}
                            className={cn(
                              "inline-flex min-w-5 items-center justify-center rounded-full px-1.5 py-0.5 text-[11px] font-semibold tabular-nums",
                              badge.urgent > 0
                                ? "bg-danger-100 text-danger-800"
                                : badge.action > 0
                                  ? "bg-warning-100 text-warning-800"
                                  : "bg-info-100 text-info-800",
                            )}
                          >
                            {badge.totalBadgeCount}
                          </span>
                        )}
                      </span>
                    )}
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

/** Build hover tooltip text for a profile switcher dot in the compact sidebar footer.
 * @testonly */
export function formatProfileDotTooltip(
  profile: ServerProfile,
  activeProfileId: string,
  inboxState?: ProfileInboxState,
): string {
  const title = profileDisplayName(profile);
  const isActive = profile.id === activeProfileId;
  let statusText = "온라인";
  if (inboxState?.status === "offline") {
    statusText = "오프라인";
  } else if (inboxState?.status === "unauthorized") {
    statusText = inboxState.error === "인증 만료" ? "인증 만료" : "로그인 필요";
  } else if (inboxState?.status === "online" && inboxState.badge) {
    const badgeTooltip = formatProfileBadgeTooltip(inboxState.badge);
    if (badgeTooltip) statusText = badgeTooltip;
  } else if (inboxState?.status === "loading") {
    statusText = "연결 중…";
  } else if (inboxState?.status === "idle") {
    statusText = "대기";
  }
  return isActive ? `${title} (현재) · ${statusText}` : `${title} · ${statusText}`;
}

export interface SidebarCompactFooterProps {
  profiles: ServerProfile[];
  activeProfile: ServerProfile;
  profileInboxes?: Readonly<Record<string, ProfileInboxState>>;
  settingsActive: boolean;
  collapsed?: boolean;
  onSelect: (id: string) => void;
  onAdd: () => void;
  onOpenSettings?: () => void;
}

/**
 * Arc-style compact single-row sidebar footer:
 * - Left: Settings icon button
 * - Center: Server profile switcher dots (vivid active, muted inactive, alert indicators)
 * - Right: Minimal `+` add profile icon button
 */
export function SidebarCompactFooter({
  profiles,
  activeProfile,
  profileInboxes,
  settingsActive,
  collapsed = false,
  onSelect,
  onAdd,
  onOpenSettings,
}: SidebarCompactFooterProps) {
  return (
    <div
      data-sidebar-compact-footer
      className={cn(
        "flex shrink-0 items-center justify-between gap-2 border-t border-border px-3 py-2",
        collapsed && "lg:flex-col lg:gap-1.5 lg:px-1.5",
      )}
    >
      <button
        type="button"
        aria-label="설정"
        aria-current={settingsActive ? "page" : undefined}
        title="설정"
        onClick={() => {
          if (typeof location !== "undefined") location.hash = "#settings";
          onOpenSettings?.();
        }}
        data-footer-settings
        className={cn(
          "flex h-7 w-7 shrink-0 cursor-pointer items-center justify-center rounded-lg transition-colors outline-none focus-visible:ring-2 focus-visible:ring-primary-200",
          settingsActive
            ? "bg-primary-50 text-primary-700"
            : "text-text-muted hover:bg-grey-100 hover:text-text-main",
        )}
      >
        <Settings className="h-4 w-4" aria-hidden="true" />
      </button>

      <div
        role="group"
        aria-label="서버 프로필 전환"
        className={cn(
          "flex min-w-0 flex-1 flex-wrap items-center justify-center gap-1",
          collapsed && "lg:flex-col",
        )}
      >
        {profiles.map((profile) => {
          const style = PROFILE_COLOR_STYLES[profile.color] ?? PROFILE_COLOR_STYLES.primary;
          const selected = profile.id === activeProfile.id;
          const inboxState = profileInboxes?.[profile.id];
          const badge = inboxState?.badge;
          const tooltip = formatProfileDotTooltip(profile, activeProfile.id, inboxState);
          const alertKind =
            inboxState?.status === "online" && badge
              ? badge.urgent > 0
                ? "urgent"
                : badge.action > 0
                  ? "action"
                  : badge.totalBadgeCount > 0
                    ? "info"
                    : null
              : null;
          return (
            <button
              key={profile.id}
              type="button"
              data-profile-dot={profile.id}
              aria-pressed={selected}
              aria-label={tooltip}
              title={tooltip}
              onClick={() => {
                if (!selected) onSelect(profile.id);
              }}
              className="relative flex h-5 w-5 shrink-0 cursor-pointer items-center justify-center rounded-full transition-colors hover:bg-grey-100 outline-none focus-visible:ring-2 focus-visible:ring-primary-200"
            >
              <span
                aria-hidden="true"
                className={cn(
                  "rounded-full transition-all",
                  selected
                    ? cn("h-2.5 w-2.5 ring-2", style.dot, style.ring)
                    : cn("h-2 w-2", style.dotMuted),
                )}
              />
              {alertKind && (
                <span
                  data-profile-dot-alert={alertKind}
                  aria-hidden="true"
                  className={cn(
                    "absolute right-0.5 top-0.5 h-1.5 w-1.5 rounded-full ring-1 ring-surface",
                    alertKind === "urgent"
                      ? "bg-danger-500"
                      : alertKind === "action"
                        ? "bg-warning-500"
                        : "bg-info-500",
                  )}
                />
              )}
            </button>
          );
        })}
      </div>

      <button
        type="button"
        aria-label="서버 프로필 추가"
        title="서버 프로필 추가"
        onClick={onAdd}
        data-footer-add-profile
        className="flex h-7 w-7 shrink-0 cursor-pointer items-center justify-center rounded-lg text-text-muted transition-colors hover:bg-grey-100 hover:text-text-main outline-none focus-visible:ring-2 focus-visible:ring-primary-200"
      >
        <Plus className="h-4 w-4" aria-hidden="true" />
      </button>
    </div>
  );
}
