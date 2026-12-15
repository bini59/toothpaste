import { StrictMode, useCallback, useEffect, useState } from "react";
import { createRoot } from "react-dom/client";
import { QueryClientProvider } from "@tanstack/react-query";
import { Plus, RefreshCw, WifiOff } from "lucide-react";
import "./index.css";
import App from "./App";
import { setRemoteUnauthorizedHandler } from "./api";
import {
  multiInboxStore,
  type ProfileInboxState,
  useMultiProfileInbox,
  useMultiProfileInboxSync,
} from "./app/multiInbox";
import {
  formatProfileHost,
  PROFILE_COLOR_STYLES,
  profileDisplayName,
  setActiveProfile,
  useActiveProfile,
  useProfiles,
  type ServerMeta,
  type ServerProfile,
} from "./app/profiles";
import { profileQueryRegistry } from "./app/query";
import { clearRemoteObjectUrls } from "./app/remoteFiles";
import { ProfileModal } from "./components/ProfileModal";
import { ProfileSwitcher } from "./components/ProfileSwitcher";
import { registerServiceWorker } from "./pwa";
import { applyPushDeepLink, consumePushDeepLinkFromLocation, type PushDeepLinkMessage } from "./app/push";
import { startTheme } from "./theme/theme";
import { Badge, Button, Card, cn } from "./ui";
import { Login, useProfileSession } from "./views/Lan";
import { NotionCallback } from "./views/NotionSource";

registerServiceWorker();
consumePushDeepLinkFromLocation();

function OfflineScreen({
  activeProfile,
  profiles,
  profileInboxes,
  activeServerMeta,
  activeMetaLegacy,
  error,
  onRetry,
  onSelectProfile,
  onAddProfile,
  onEditProfile,
}: {
  activeProfile: ServerProfile;
  profiles: ServerProfile[];
  profileInboxes: Readonly<Record<string, ProfileInboxState>>;
  activeServerMeta?: ServerMeta | null;
  activeMetaLegacy?: boolean;
  error: string;
  onRetry: () => void;
  onSelectProfile: (id: string) => void;
  onAddProfile: () => void;
  onEditProfile: (profile: ServerProfile) => void;
}) {
  const others = profiles.filter((p) => p.id !== activeProfile.id);
  return (
    <main className="safe-top safe-bottom flex min-h-screen flex-col bg-background p-4">
      <div className="flex justify-end">
        <ProfileSwitcher
          compact
          profiles={profiles}
          activeProfile={activeProfile}
          profileInboxes={profileInboxes}
          activeServerMeta={activeServerMeta}
          activeMetaLegacy={activeMetaLegacy}
          onSelect={onSelectProfile}
          onAdd={onAddProfile}
          onEdit={onEditProfile}
        />
      </div>
      <div className="flex flex-1 items-center justify-center">
        <Card className="w-full max-w-md p-6">
          <div className="flex items-center gap-3">
            <span className="flex h-10 w-10 shrink-0 items-center justify-center rounded-xl bg-warning-100 text-warning-700">
              <WifiOff className="h-5 w-5" />
            </span>
            <div className="min-w-0">
              <h1 className="truncate text-lg font-bold text-text-main">
                {profileDisplayName(activeProfile)}에 연결할 수 없어요
              </h1>
              <p className="truncate font-mono text-xs text-text-muted">{formatProfileHost(activeProfile.url)}</p>
            </div>
          </div>

          <p className="mt-3 text-sm text-text-muted">
            백엔드 서버가 꺼져 있거나 네트워크에 닿지 않아요. 서버를 다시 켠 뒤 재시도하거나, 저장된 다른 서버 프로필로 전환할 수 있어요.
          </p>
          {error && (
            <p role="alert" className="mt-3 rounded-lg border border-border bg-grey-50 px-3 py-2 text-xs text-text-muted">
              {error}
            </p>
          )}

          <div className="mt-4 flex flex-wrap gap-2">
            <Button onClick={onRetry}>
              <RefreshCw className="h-4 w-4" />
              다시 연결
            </Button>
            <Button variant="secondary" onClick={onAddProfile}>
              <Plus className="h-4 w-4" />
              새 서버 추가
            </Button>
          </div>

          {others.length > 0 && (
            <div className="mt-5 border-t border-border pt-4">
              <p className="text-xs font-semibold text-text-muted">다른 서버로 바로 전환</p>
              <ul className="mt-2 space-y-1.5">
                {others.map((p) => {
                  const st = PROFILE_COLOR_STYLES[p.color] ?? PROFILE_COLOR_STYLES.primary;
                  const inboxSt = profileInboxes[p.id];
                  return (
                    <li key={p.id}>
                      <button
                        type="button"
                        onClick={() => onSelectProfile(p.id)}
                        className="flex w-full cursor-pointer items-center gap-2.5 rounded-lg border border-border bg-grey-50 px-3 py-2 text-left text-sm transition-colors hover:bg-grey-100"
                      >
                        <span aria-hidden="true" className={cn("h-2.5 w-2.5 shrink-0 rounded-full", st.dot)} />
                        <span className="min-w-0 flex-1 truncate font-medium text-text-main">{profileDisplayName(p)}</span>
                        <span className="truncate font-mono text-xs text-text-muted">{formatProfileHost(p.url)}</span>
                        {inboxSt?.status === "offline" && <Badge status="draft">오프라인</Badge>}
                        {inboxSt?.status === "unauthorized" && (
                          <Badge status="warning">{inboxSt.error === "인증 만료" ? "인증 만료" : "로그인 필요"}</Badge>
                        )}
                        {inboxSt?.status === "online" && inboxSt.badge.totalBadgeCount > 0 && (
                          <Badge status={inboxSt.badge.urgent > 0 ? "danger" : inboxSt.badge.action > 0 ? "warning" : "info"}>
                            {inboxSt.badge.totalBadgeCount}
                          </Badge>
                        )}
                      </button>
                    </li>
                  );
                })}
              </ul>
            </div>
          )}
        </Card>
      </div>
    </main>
  );
}

/** 로컬망 공유 (TP-152) + 멀티 백엔드 프로필 게이트 */
function Gate() {
  const activeProfile = useActiveProfile();
  const profiles = useProfiles();
  useMultiProfileInboxSync(profiles, activeProfile.id);
  const profileInboxes = useMultiProfileInbox();
  const session = useProfileSession(activeProfile);
  const queryClient = profileQueryRegistry.get(activeProfile.id);

  const [modalState, setModalState] = useState<{ open: boolean; editing: ServerProfile | null }>({
    open: false,
    editing: null,
  });

  useEffect(() => {
    setRemoteUnauthorizedHandler(() => session.reload());
    return () => setRemoteUnauthorizedHandler(null);
  }, [session.reload]);

  useEffect(() => {
    if (typeof navigator === "undefined" || !("serviceWorker" in navigator)) return;
    const onMessage = (event: MessageEvent) => {
      const data = event.data as ({ type?: string } & PushDeepLinkMessage) | null;
      if (data?.type !== "TP_PUSH_NAVIGATE") return;
      applyPushDeepLink(data);
    };
    navigator.serviceWorker.addEventListener("message", onMessage);
    return () => navigator.serviceWorker.removeEventListener("message", onMessage);
  }, []);

  useEffect(() => {
    if (session.status === "ready") {
      void startTheme({ baseUrl: activeProfile.url, token: activeProfile.token }); // /api/themes needs the session on a LAN/remote visit
      void multiInboxStore.refreshProfile(activeProfile.id);
    }
  }, [activeProfile.id, activeProfile.token, activeProfile.url, session.status]);

  const handleSelectProfile = useCallback((id: string) => {
    clearRemoteObjectUrls();
    setActiveProfile(id);
  }, []);

  const openAddModal = useCallback(() => setModalState({ open: true, editing: null }), []);
  const openEditModal = useCallback((p: ServerProfile) => setModalState({ open: true, editing: p }), []);
  const openModalFromApp = useCallback(
    (editing?: ServerProfile | null) => setModalState({ open: true, editing: editing ?? null }),
    [],
  );

  const switcher = (
    <ProfileSwitcher
      compact
      profiles={profiles}
      activeProfile={activeProfile}
      profileInboxes={profileInboxes}
      activeServerMeta={session.meta}
      activeMetaLegacy={session.metaLegacy}
      onSelect={handleSelectProfile}
      onAdd={openAddModal}
      onEdit={openEditModal}
    />
  );

  return (
    <QueryClientProvider key={activeProfile.id} client={queryClient}>
      {session.status === "loading" ? null : session.status === "offline" ? (
        <OfflineScreen
          activeProfile={activeProfile}
          profiles={profiles}
          profileInboxes={profileInboxes}
          activeServerMeta={session.meta}
          activeMetaLegacy={session.metaLegacy}
          error={session.error}
          onRetry={session.reload}
          onSelectProfile={handleSelectProfile}
          onAddProfile={openAddModal}
          onEditProfile={openEditModal}
        />
      ) : session.status === "login" || !session.me ? (
        <Login
          profile={activeProfile}
          serverMeta={session.meta}
          metaLegacy={session.metaLegacy}
          profileSwitcher={switcher}
          onDone={session.reload}
        />
      ) : location.pathname === "/notion/callback" ? (
        <NotionCallback />
      ) : (
        <App
          key={activeProfile.id}
          me={session.me}
          serverMeta={session.meta}
          metaLegacy={session.metaLegacy}
          onOpenProfileModal={openModalFromApp}
          onSelectProfile={handleSelectProfile}
          onAuthLost={session.reload}
        />
      )}

      <ProfileModal
        open={modalState.open}
        editing={modalState.editing}
        onClose={() => setModalState({ open: false, editing: null })}
      />
    </QueryClientProvider>
  );
}

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <Gate />
  </StrictMode>,
);
