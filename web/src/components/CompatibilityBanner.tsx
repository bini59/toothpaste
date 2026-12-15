import { AlertTriangle, ArrowUpCircle, RefreshCw, X } from "lucide-react";
import { formatVersionLabel, type CapabilityReport } from "../app/capabilities";
import { Badge, Button, cn } from "../ui";

export interface CompatibilityBannerProps {
  report: CapabilityReport;
  serverName: string;
  dismissed: boolean;
  updatingApp?: boolean;
  className?: string;
  onOpenDetails: () => void;
  onOpenServerUpdate: () => void;
  onApplyAppUpdate: () => void;
  onDismiss: () => void;
}

/** Top compatibility warning / PWA update banner rendered inside the main dashboard shell. */
export function CompatibilityBanner({
  report,
  serverName,
  dismissed,
  updatingApp = false,
  className,
  onOpenDetails,
  onOpenServerUpdate,
  onApplyAppUpdate,
  onDismiss,
}: CompatibilityBannerProps) {
  if (!report.hasWarning || dismissed) return null;

  const isFrontendOutdated = report.status === "frontend_outdated";
  const appLabel = formatVersionLabel(report.appVersion);
  const serverLabel =
    report.status === "meta_unavailable"
      ? "/api/meta 미지원"
      : formatVersionLabel(report.serverVersion, "구버전");
  const showApiMismatch =
    report.serverApiVersion !== null && report.serverApiVersion !== report.expectedApiVersion;

  return (
    <div
      role="status"
      data-compat-banner={report.status}
      className={cn(
        "flex items-start justify-between gap-3 rounded-lg border px-3.5 py-2.5 text-xs",
        isFrontendOutdated
          ? "border-info-200 bg-info-50 text-info-900"
          : "border-warning-200 bg-warning-50 text-warning-900",
        className,
      )}
    >
      <div className="flex min-w-0 flex-1 items-start gap-2.5">
        {isFrontendOutdated ? (
          <ArrowUpCircle className="mt-0.5 h-4 w-4 shrink-0 text-info-600" />
        ) : (
          <AlertTriangle className="mt-0.5 h-4 w-4 shrink-0 text-warning-600" />
        )}
        <div className="min-w-0 flex-1 space-y-1.5">
          <div className="flex flex-wrap items-center gap-1.5">
            <Badge status={isFrontendOutdated ? "info" : "warning"}>
              {isFrontendOutdated
                ? "앱 업데이트 필요"
                : report.status === "meta_unavailable"
                  ? "구버전 서버 (/api/meta 없음)"
                  : "서버 버전 불일치"}
            </Badge>
            <span className="font-semibold">{serverName}</span>
            <span className="font-mono text-[11px]">
              앱 {appLabel} {isFrontendOutdated ? "→" : "vs"} 서버 {serverLabel}
              {showApiMismatch ? ` · API v${report.serverApiVersion} (기대 v${report.expectedApiVersion})` : ""}
            </span>
          </div>
          {report.warningBanner && <p className="leading-relaxed">{report.warningBanner}</p>}
          <div className="flex flex-wrap items-center gap-2 pt-0.5">
            {isFrontendOutdated ? (
              <>
                <Button
                  type="button"
                  size="sm"
                  variant="primary"
                  loading={updatingApp}
                  onClick={onApplyAppUpdate}
                >
                  <RefreshCw className="h-3.5 w-3.5" />
                  앱 새 버전 적용(새로고침)
                </Button>
                {report.restrictedFeatures.length > 0 && (
                  <Button type="button" size="sm" variant="secondary" onClick={onOpenDetails}>
                    제한되는 기능 보기
                  </Button>
                )}
              </>
            ) : (
              <>
                <Button type="button" size="sm" variant="secondary" onClick={onOpenDetails}>
                  제한되는 기능 보기
                </Button>
                <Button type="button" size="sm" variant="secondary" onClick={onOpenServerUpdate}>
                  설정 → 업데이트로 이동
                </Button>
              </>
            )}
          </div>
        </div>
      </div>

      <button
        type="button"
        aria-label={isFrontendOutdated ? "앱 업데이트 안내 배너 닫기" : "호환성 경고 배너 닫기"}
        title="이 버전 조합에서 배너 숨기기"
        onClick={onDismiss}
        className={cn(
          "shrink-0 cursor-pointer rounded p-1 transition-colors outline-none focus-visible:ring-2 focus-visible:ring-primary-200",
          isFrontendOutdated ? "text-info-700 hover:bg-info-100" : "text-warning-700 hover:bg-warning-100",
        )}
      >
        <X className="h-3.5 w-3.5" />
      </button>
    </div>
  );
}
