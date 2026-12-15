import { useCallback, useEffect, useRef, useState } from "react";
import { Bell, BellOff, Loader2, Smartphone } from "lucide-react";
import { evaluateServerCapabilities } from "../../app/capabilities";
import {
  formatProfileHost,
  PROFILE_COLOR_STYLES,
  useActiveProfile,
} from "../../app/profiles";
import {
  detectPushSupport,
  loadWebPushState,
  subscribeWebPush,
  unsubscribeWebPush,
  type WebPushState,
} from "../../app/push";
import { Badge, Button, cn } from "../../ui";
import { Row } from "./Form";

/** Settings -> 알림 row to enable/disable background Web Push (VAPID) for the active server profile. */
export function WebPushRow() {
  const activeProfile = useActiveProfile();
  const profileColor = PROFILE_COLOR_STYLES[activeProfile.color] ?? PROFILE_COLOR_STYLES.primary;
  const profileLabel = activeProfile.isDefault
    ? activeProfile.meta?.name?.trim() || activeProfile.name
    : activeProfile.name;
  const cap = evaluateServerCapabilities(activeProfile.meta, {
    isRemote: Boolean(activeProfile.url),
    metaLegacy: Boolean(activeProfile.metaLegacy),
  });
  const serverSupportsWebPush = cap.supportsWebPush;

  const [state, setState] = useState<WebPushState>(() => ({
    support: detectPushSupport(),
    serverStatus: null,
    subscribed: false,
    mismatchedServer: false,
    endpoint: "",
  }));
  const [loading, setLoading] = useState(serverSupportsWebPush);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const reqSeqRef = useRef(0);

  const refresh = useCallback(async () => {
    const seq = ++reqSeqRef.current;
    if (!serverSupportsWebPush) {
      setState({
        support: detectPushSupport(),
        serverStatus: null,
        subscribed: false,
        mismatchedServer: false,
        endpoint: "",
      });
      setLoading(false);
      setError("");
      return;
    }
    setLoading(true);
    setError("");
    try {
      const next = await loadWebPushState({
        baseUrl: activeProfile.url,
        token: activeProfile.token,
      });
      if (seq !== reqSeqRef.current) return;
      setState(next);
    } catch (e) {
      if (seq !== reqSeqRef.current) return;
      setState({
        support: detectPushSupport(),
        serverStatus: null,
        subscribed: false,
        mismatchedServer: false,
        endpoint: "",
      });
      setError(e instanceof Error ? e.message : "푸시 상태를 불러오지 못했어요.");
    } finally {
      if (seq === reqSeqRef.current) {
        setLoading(false);
      }
    }
  }, [activeProfile.url, activeProfile.token, serverSupportsWebPush]);

  useEffect(() => {
    void refresh();
  }, [refresh]);

  const handleToggle = async () => {
    const targetProfile = activeProfile;
    const seq = ++reqSeqRef.current;
    setBusy(true);
    setError("");
    try {
      const next = state.subscribed
        ? await unsubscribeWebPush(targetProfile)
        : await subscribeWebPush(targetProfile);
      if (seq !== reqSeqRef.current) return;
      setState(next);
    } catch (e) {
      if (seq !== reqSeqRef.current) return;
      setError(e instanceof Error ? e.message : "푸시 설정을 변경하지 못했어요.");
      try {
        const refreshed = await loadWebPushState({
          baseUrl: targetProfile.url,
          token: targetProfile.token,
        });
        if (seq === reqSeqRef.current) setState(refreshed);
      } catch {
        // Keep the primary error message visible.
      }
    } finally {
      if (seq === reqSeqRef.current) {
        setBusy(false);
      }
    }
  };

  const count = state.serverStatus?.subscriptions_count ?? 0;

  return (
    <Row
      group
      label="백그라운드 푸시 (Web Push)"
      desc={
        <>
          앱을 닫아 두어도 선택한 서버에서 중요도 기준을 넘는 새 알림이 오면 이 기기로 푸시를 받아요. 푸시를 누르면 해당 서버 프로필로 전환해 바로 열립니다.
          <span className="mt-1.5 block">
            iOS / iPadOS Safari(16.4+)에서는 공유 → <strong>홈 화면에 추가</strong>로 설치한 PWA에서 켜야 동작해요.
          </span>
        </>
      }
    >
      <div className="space-y-2.5">
        <div className="flex flex-wrap items-center gap-2">
          <span className="inline-flex items-center gap-1.5 rounded-full border border-border bg-grey-50 px-2.5 py-1 text-xs font-medium text-text-main">
            <span aria-hidden="true" className={cn("h-2 w-2 rounded-full", profileColor.dot)} />
            <span>{profileLabel}</span>
            <span className="font-mono text-[11px] text-text-muted">{formatProfileHost(activeProfile.url)}</span>
          </span>

          {!serverSupportsWebPush ? (
            <Badge status="draft">미지원</Badge>
          ) : state.subscribed ? (
            <Badge status="success">이 기기 구독 중</Badge>
          ) : (
            <Badge status="draft">꺼짐</Badge>
          )}

          {state.serverStatus && (
            <span className="text-xs text-text-muted">등록된 기기 {count}대</span>
          )}
        </div>

        {!serverSupportsWebPush ? (
          <div className="space-y-1.5">
            <div className="flex flex-wrap items-center gap-2">
              <Button
                type="button"
                size="sm"
                variant="secondary"
                disabled
                data-capability-control="web_push"
                title="연결된 서버가 백그라운드 웹 푸시(web_push)를 지원하지 않아 비활성화됐어요."
              >
                <BellOff className="h-4 w-4" /> 백그라운드 푸시 구독
              </Button>
            </div>
            <p className="text-xs text-text-muted">
              이 서버({activeProfile.meta?.version || "구버전"})는 <code className="font-mono">web_push</code> 백그라운드 푸시 기능을 지원하지 않아 비활성화됐어요. 앱이 열려 있을 때의 브라우저 알림만 동작해요.
              {cap.legacyServer && (
                <>
                  {" "}
                  <a href="#settings/update" className="font-semibold text-primary hover:underline">
                    설정 → 업데이트
                  </a>
                </>
              )}
            </p>
          </div>
        ) : state.support.needsIosHomeScreen ? (
          <div
            role="status"
            className="flex items-start gap-2 rounded-lg border border-warning-200 bg-warning-50 px-3 py-2 text-xs text-warning-800"
          >
            <Smartphone className="mt-0.5 h-4 w-4 shrink-0" />
            <span>{state.support.reason}</span>
          </div>
        ) : !state.support.supported ? (
          <p className="text-xs text-text-muted">{state.support.reason}</p>
        ) : state.support.permission === "denied" ? (
          <p className="text-xs text-text-muted">
            브라우저 알림이 차단돼 있어요. 사이트 설정에서 알림 권한을 허용한 뒤 다시 시도해 주세요.
          </p>
        ) : (
          <div className="flex flex-wrap items-center gap-2">
            <Button
              type="button"
              size="sm"
              variant={state.subscribed ? "secondary" : "primary"}
              disabled={loading || busy}
              onClick={() => void handleToggle()}
            >
              {busy || loading ? (
                <Loader2 className="h-4 w-4 animate-spin" />
              ) : state.subscribed ? (
                <BellOff className="h-4 w-4" />
              ) : (
                <Bell className="h-4 w-4" />
              )}
              {state.subscribed ? "백그라운드 푸시 끄기" : "백그라운드 푸시 켜기"}
            </Button>
          </div>
        )}

        {state.mismatchedServer && (
          <p className="text-xs text-warning-800">
            이 브라우저는 현재 다른 서버 프로필의 푸시 키로 구독돼 있어요. <strong>백그라운드 푸시 켜기</strong>를 누르면 현재 서버({profileLabel})로 전환해 등록해요.
          </p>
        )}

        {error && (
          <p role="alert" className="text-xs text-danger-700">
            {error}
          </p>
        )}
      </div>
    </Row>
  );
}
