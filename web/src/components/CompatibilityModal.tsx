import { useEffect, useLayoutEffect, useRef } from "react";
import { AlertTriangle, ArrowUpCircle, CheckCircle2, RefreshCw, ShieldAlert, X } from "lucide-react";
import { formatVersionLabel, type CapabilityReport } from "../app/capabilities";
import { formatProfileHost, type ServerProfile } from "../app/profiles";
import { Badge, Button } from "../ui";

export interface CompatibilityModalProps {
  open: boolean;
  profile: ServerProfile;
  report: CapabilityReport;
  updatingApp?: boolean;
  onClose: () => void;
  onOpenServerUpdate: () => void;
  onApplyAppUpdate: () => void;
}

/** Modal explaining app vs server versions and restricted capabilities in Korean. */
export function CompatibilityModal({
  open,
  profile,
  report,
  updatingApp = false,
  onClose,
  onOpenServerUpdate,
  onApplyAppUpdate,
}: CompatibilityModalProps) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const downOnBackdrop = useRef(false);
  const isOpenRef = useRef(open);
  isOpenRef.current = open;

  useLayoutEffect(() => {
    const dialog = dialogRef.current;
    if (!dialog) return;
    if (open && !dialog.open) dialog.showModal();
    else if (!open && dialog.open) dialog.close();
  }, [open]);

  useEffect(() => () => {
    if (dialogRef.current?.open) dialogRef.current.close();
  }, []);

  const serverName = profile.isDefault ? (profile.meta?.name?.trim() || profile.name) : profile.name;
  const host = formatProfileHost(profile.url);
  const appLabel = formatVersionLabel(report.appVersion);
  const serverLabel =
    report.status === "meta_unavailable"
      ? "/api/meta 미지원 (구버전)"
      : formatVersionLabel(report.serverVersion, "구버전");
  const isFrontendOutdated = report.status === "frontend_outdated";

  return (
    <dialog
      ref={dialogRef}
      aria-label="서버 호환성 및 제한되는 기능"
      onCancel={(e) => {
        e.preventDefault();
        onClose();
      }}
      onClose={(e) => {
        if (!isOpenRef.current || e.currentTarget.open) return;
        onClose();
        queueMicrotask(() => {
          if (isOpenRef.current && dialogRef.current && !dialogRef.current.open) {
            dialogRef.current.showModal();
          }
        });
      }}
      onPointerDown={(e) => {
        downOnBackdrop.current = e.target === dialogRef.current;
      }}
      onClick={(e) => {
        if (downOnBackdrop.current && e.target === dialogRef.current) onClose();
      }}
      className="m-auto w-[calc(100vw-2rem)] max-w-xl overflow-hidden rounded-xl border border-border bg-surface p-0 text-text-main shadow-xl backdrop:bg-grey-900 backdrop:opacity-60"
    >
      <div className="flex max-h-[calc(100dvh-2rem)] flex-col">
        <header className="flex items-center justify-between gap-2 border-b border-border px-5 py-3.5">
          <div className="flex min-w-0 items-center gap-2">
            {isFrontendOutdated ? (
              <ArrowUpCircle className="h-4 w-4 shrink-0 text-info-600" />
            ) : report.hasWarning ? (
              <AlertTriangle className="h-4 w-4 shrink-0 text-warning-600" />
            ) : (
              <CheckCircle2 className="h-4 w-4 shrink-0 text-success-600" />
            )}
            <h2 className="truncate text-base font-bold text-text-main">서버 호환성 및 제한되는 기능</h2>
            <Badge status={isFrontendOutdated ? "info" : report.hasWarning ? "warning" : "success"}>
              {isFrontendOutdated
                ? "앱 업데이트 필요"
                : report.status === "meta_unavailable"
                  ? "/api/meta 없음"
                  : report.hasWarning
                    ? "서버 구버전"
                    : "호환됨"}
            </Badge>
          </div>
          <button
            type="button"
            aria-label="닫기"
            onClick={onClose}
            className="cursor-pointer rounded-lg p-1.5 text-text-muted hover:bg-grey-100 hover:text-text-main"
          >
            <X className="h-4 w-4" />
          </button>
        </header>

        <div className="space-y-4 overflow-y-auto px-5 py-4 text-sm">
          <div className="rounded-lg border border-border bg-grey-50 p-3.5">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <span className="font-semibold text-text-main">{serverName}</span>
              <span className="font-mono text-xs text-text-muted">{host}</span>
            </div>
            <dl className="mt-2.5 grid gap-2 text-xs sm:grid-cols-2">
              <div className="rounded-md border border-border bg-surface px-3 py-2">
                <dt className="text-text-muted">현재 PWA 앱 버전</dt>
                <dd className="mt-0.5 font-mono font-semibold text-text-main">
                  {appLabel} <span className="font-normal text-text-muted">(기대 API v{report.expectedApiVersion})</span>
                </dd>
              </div>
              <div className="rounded-md border border-border bg-surface px-3 py-2">
                <dt className="text-text-muted">연결된 서버 버전</dt>
                <dd className="mt-0.5 font-mono font-semibold text-text-main">
                  {serverLabel}
                  {report.serverApiVersion !== null && (
                    <span className="font-normal text-text-muted"> (API v{report.serverApiVersion})</span>
                  )}
                </dd>
              </div>
            </dl>
          </div>

          {report.status === "meta_unavailable" && (
            <p className="rounded-lg border border-warning-200 bg-warning-50 px-3.5 py-2.5 text-xs leading-relaxed text-warning-900">
              이 서버는 <code className="font-mono">GET /api/meta</code> 엔드포인트가 없는 구버전(404)입니다.
              지원 기능을 확인할 수 없어 최신 원격 기능을 제한하고 폴링·임시 Blob URL 등 안전한 대체 경로로 동작합니다.
            </p>
          )}

          {report.restrictedFeatures.length > 0 ? (
            <div className="space-y-2.5">
              <div className="flex items-center gap-1.5 text-xs font-semibold text-text-main">
                <ShieldAlert className="h-4 w-4 text-warning-600" />
                <span>제한되거나 대체 경로로 동작하는 기능 ({report.restrictedFeatures.length}개)</span>
              </div>
              <ul className="space-y-2">
                {report.restrictedFeatures.map((feature) => (
                  <li key={feature.key} className="rounded-lg border border-border bg-surface p-3">
                    <div className="flex flex-wrap items-center justify-between gap-2">
                      <div className="flex flex-wrap items-center gap-2">
                        <span className="text-sm font-semibold text-text-main">{feature.name}</span>
                        <code className="rounded bg-grey-100 px-1.5 py-0.5 font-mono text-[11px] text-text-muted">
                          {feature.key}
                        </code>
                      </div>
                      <Badge status={feature.required ? "warning" : "draft"}>
                        {feature.required ? "필수 기능" : "선택 기능"}
                      </Badge>
                    </div>
                    <p className="mt-1.5 text-xs leading-relaxed text-text-muted">{feature.description}</p>
                    <p className="mt-1.5 text-xs leading-relaxed text-text-main">
                      <span className="font-semibold">영향 범위:</span> {feature.impact}
                    </p>
                    {feature.affectedAreas.length > 0 && (
                      <div className="mt-2 flex flex-wrap gap-1.5">
                        {feature.affectedAreas.map((area) => (
                          <span
                            key={area}
                            className="rounded-md border border-border bg-grey-50 px-2 py-0.5 text-[11px] text-text-muted"
                          >
                            {area}
                          </span>
                        ))}
                      </div>
                    )}
                  </li>
                ))}
              </ul>
            </div>
          ) : (
            <div className="rounded-lg border border-border bg-grey-50 px-3.5 py-3 text-xs leading-relaxed text-text-muted">
              {isFrontendOutdated
                ? "연결된 서버가 현재 브라우저에 캐시된 PWA 앱 셸보다 최신 버전입니다. 아래 버튼을 눌러 앱 새 버전을 적용하고 새로고침하세요."
                : "누락된 기능 키는 없지만 앱과 서버의 버전이 달라 일부 신규 화면이나 API가 다를 수 있습니다. 서버를 최신 버전으로 업데이트해 주세요."}
            </div>
          )}
        </div>

        <footer className="flex flex-wrap items-center justify-between gap-2 border-t border-border bg-grey-50 px-5 py-3">
          <div className="text-xs text-text-muted">
            {isFrontendOutdated
              ? "Service Worker 캐시를 갱신한 뒤 새로고침합니다."
              : "서버 업데이트는 연결된 서버의 설정 → 업데이트에서 진행할 수 있어요."}
          </div>
          <div className="flex items-center gap-2">
            {isFrontendOutdated ? (
              <Button type="button" size="sm" variant="primary" loading={updatingApp} onClick={onApplyAppUpdate}>
                <RefreshCw className="h-3.5 w-3.5" />
                앱 새 버전 적용(새로고침)
              </Button>
            ) : report.hasWarning ? (
              <Button type="button" size="sm" variant="secondary" onClick={onOpenServerUpdate}>
                설정 → 업데이트로 이동
              </Button>
            ) : null}
            <Button type="button" size="sm" variant="secondary" onClick={onClose}>
              닫기
            </Button>
          </div>
        </footer>
      </div>
    </dialog>
  );
}
