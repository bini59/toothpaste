import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { CheckCircle2, Copy, ExternalLink, Loader2, Trash2, X } from "lucide-react";
import { classifyLanMeResponse, createApiClient, fetchServerMeta } from "../api";
import { evaluateServerCapabilities } from "../app/capabilities";
import {
  deleteRemoteProfile,
  isSameProfileUrl,
  normalizeProfileUrl,
  PROFILE_COLORS,
  PROFILE_COLOR_STYLES,
  setActiveProfile,
  upsertRemoteProfile,
  type ProfileColor,
  type ServerMeta,
  type ServerProfile,
} from "../app/profiles";
import { profileQueryRegistry } from "../app/query";
import { clearRemoteObjectUrls } from "../app/remoteFiles";
import type { GitHubDevice } from "../types";
import { Badge, Button, cn, Input } from "../ui";

export interface ProfileModalProps {
  open: boolean;
  editing: ServerProfile | null;
  onClose: () => void;
  onSaved?: (profile: ServerProfile) => void;
  onDeleted?: (deletedId: string) => void;
}

type ProbeState =
  | { kind: "idle" }
  | { kind: "checking" }
  | { kind: "ok"; url: string; meta: ServerMeta; localNoAuth: boolean }
  | { kind: "legacy"; url: string; localNoAuth: boolean }
  | { kind: "error"; message: string };

function initialProbeState(editing: ServerProfile | null): ProbeState {
  if (!editing) return { kind: "idle" };
  if (editing.meta) return { kind: "ok", url: editing.url, meta: editing.meta, localNoAuth: false };
  if (editing.metaLegacy) return { kind: "legacy", url: editing.url, localNoAuth: false };
  return { kind: "idle" };
}

export function ProfileModal({ open, editing, onClose, onSaved, onDeleted }: ProfileModalProps) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const downOnBackdrop = useRef(false);
  const probeAbortRef = useRef<AbortController | null>(null);
  const isOpenRef = useRef(open);
  isOpenRef.current = open;

  const [urlInput, setUrlInput] = useState(() => editing?.url ?? "");
  const [nameInput, setNameInput] = useState(() => editing?.name ?? "");
  const [color, setColor] = useState<ProfileColor>(() => editing?.color ?? "info");
  const [token, setToken] = useState(() => editing?.token ?? "");
  const [tokenUrl, setTokenUrl] = useState(() => (editing?.token ? editing.url : ""));
  const [login, setLogin] = useState<string | undefined>(() => editing?.login);
  const [probe, setProbe] = useState<ProbeState>(() => initialProbeState(editing));
  const [dev, setDev] = useState<(GitHubDevice & { id: string; baseUrl: string }) | null>(null);
  const [copied, setCopied] = useState(false);
  const [authError, setAuthError] = useState("");
  const [saveError, setSaveError] = useState("");
  const [confirmDelete, setConfirmDelete] = useState(false);

  useLayoutEffect(() => {
    const dialog = dialogRef.current;
    if (!dialog) return;
    if (open && !dialog.open) dialog.showModal();
    else if (!open && dialog.open) dialog.close();
  }, [open]);

  useEffect(() => () => {
    if (dialogRef.current?.open) dialogRef.current.close();
  }, []);

  useEffect(() => {
    if (!open) {
      probeAbortRef.current?.abort();
      probeAbortRef.current = null;
      setDev(null);
      setAuthError("");
      setSaveError("");
      setConfirmDelete(false);
      return;
    }
    if (editing) {
      setUrlInput(editing.url);
      setNameInput(editing.name);
      setColor(editing.color);
      setToken(editing.token);
      setTokenUrl(editing.token ? editing.url : "");
      setLogin(editing.login);
      setProbe(initialProbeState(editing));
    } else {
      setUrlInput("");
      setNameInput("");
      setColor("info");
      setToken("");
      setTokenUrl("");
      setLogin(undefined);
      setProbe({ kind: "idle" });
    }
    setDev(null);
    setCopied(false);
    setAuthError("");
    setSaveError("");
    setConfirmDelete(false);
  }, [editing, open]);

  // Device Flow polling when logging into the target server URL
  useEffect(() => {
    if (!open || !dev) return;
    let stopped = false;
    let timer = 0;
    const client = createApiClient({ baseUrl: dev.baseUrl, token: "" });
    const tick = (sec: number) => {
      timer = window.setTimeout(async () => {
        try {
          const r = await client.postJson<{ pending?: boolean; interval?: number; login?: string; token?: string }>(
            "/api/lan/login/poll",
            { id: dev.id, return_token: true },
          );
          if (stopped) return;
          if (r.pending) {
            tick(r.interval ?? sec);
            return;
          }
          if (!r.token) {
            setDev(null);
            setAuthError("이 서버가 원격 토큰 발급(return_token)을 지원하지 않아요. 서버를 최신 버전으로 업데이트하세요.");
            return;
          }
          setDev(null);
          setToken(r.token);
          setTokenUrl(dev.baseUrl);
          setLogin(r.login);
          setAuthError("");
        } catch (e) {
          if (stopped) return;
          setDev(null);
          setAuthError((e as Error).message);
        }
      }, sec * 1000);
    };
    tick(dev.interval);
    return () => {
      stopped = true;
      window.clearTimeout(timer);
    };
  }, [dev, open]);

  const probeServer = async (): Promise<{
    url: string;
    meta?: ServerMeta;
    metaLegacy?: boolean;
    login?: string;
    tokenCleared?: boolean;
  } | null> => {
    setSaveError("");
    setAuthError("");
    let normalized: string;
    try {
      normalized = normalizeProfileUrl(urlInput);
    } catch (e) {
      setProbe({ kind: "error", message: (e as Error).message });
      return null;
    }
    setUrlInput(normalized);
    probeAbortRef.current?.abort();
    const ctrl = new AbortController();
    probeAbortRef.current = ctrl;
    setProbe({ kind: "checking" });
    try {
      const result = await fetchServerMeta(normalized, ctrl.signal);
      if (ctrl.signal.aborted) return null;
      let localNoAuth = false;
      let probedLogin: string | undefined;
      let tokenCleared = false;
      try {
        // Only send a saved token if probing the exact URL it was issued for.
        const probeToken = token && tokenUrl === normalized ? token : "";
        const meRes = await createApiClient(
          { baseUrl: normalized, token: probeToken },
          fetch,
          { notifyUnauthorized: false },
        ).fetch("/api/lan/me", { signal: ctrl.signal });
        if (ctrl.signal.aborted) return null;
        const outcome = await classifyLanMeResponse(meRes);
        if (ctrl.signal.aborted) return null;
        if (outcome.kind === "authenticated") {
          localNoAuth = Boolean(outcome.me.local);
          if (outcome.me.login) {
            probedLogin = outcome.me.login;
            setLogin(outcome.me.login);
          }
        } else if (outcome.kind === "unauthenticated" && probeToken) {
          tokenCleared = true;
          setToken("");
          setTokenUrl("");
          setLogin(undefined);
          setAuthError("저장된 토큰이 만료됐어요. 다시 로그인해 주세요.");
        }
      } catch {
        // Unauthenticated remote servers or network blips on /api/lan/me; continue normally.
      }
      if (ctrl.signal.aborted) return null;
      if (result.status === "legacy") {
        setProbe({ kind: "legacy", url: normalized, localNoAuth });
        return { url: normalized, metaLegacy: true, login: probedLogin, tokenCleared };
      }
      setProbe({ kind: "ok", url: normalized, meta: result.meta, localNoAuth });
      if (!nameInput.trim() && result.meta.name) {
        setNameInput(result.meta.name);
      }
      return { url: normalized, meta: result.meta, login: probedLogin, tokenCleared };
    } catch (e) {
      if (ctrl.signal.aborted) return null;
      const originHint = typeof location !== "undefined" ? location.origin : "";
      const msg = e instanceof Error ? e.message : "서버에 연결하지 못했어요.";
      setProbe({
        kind: "error",
        message: `${msg} · 서버가 실행 중인지, 원격 서버의 TP_CORS_ORIGINS(또는 global.cors_origins)에 현재 주소(${originHint})가 허용돼 있는지 확인하세요.`,
      });
      return null;
    }
  };

  const startDeviceLogin = async () => {
    setAuthError("");
    setSaveError("");
    setCopied(false);
    let normalized: string;
    try {
      normalized = normalizeProfileUrl(urlInput);
    } catch (e) {
      setAuthError((e as Error).message);
      return;
    }
    setUrlInput(normalized);
    try {
      const client = createApiClient({ baseUrl: normalized, token: "" });
      const res = await client.postJson<GitHubDevice & { id: string }>("/api/lan/login", {});
      setDev({ ...res, baseUrl: normalized });
    } catch (e) {
      setAuthError((e as Error).message);
    }
  };

  const handleSave = async () => {
    setSaveError("");
    let normalized: string;
    try {
      normalized = normalizeProfileUrl(urlInput);
    } catch (e) {
      setSaveError((e as Error).message);
      return;
    }

    const hasCheckedUrl =
      (probe.kind === "ok" || probe.kind === "legacy") && probe.url === normalized;
    let probedLogin = hasCheckedUrl ? login : undefined;
    let isLegacy = probe.kind === "legacy" && probe.url === normalized;
    let meta: ServerMeta | undefined =
      probe.kind === "ok" && probe.url === normalized
        ? probe.meta
        : editing?.url === normalized
          ? editing.meta
          : undefined;
    let tokenCleared = false;
    if (!hasCheckedUrl) {
      const checked = await probeServer();
      if (!checked) return;
      meta = checked.meta;
      isLegacy = Boolean(checked.metaLegacy);
      probedLogin = checked.login;
      tokenCleared = Boolean(checked.tokenCleared);
    }

    const effectiveToken = !tokenCleared && token && tokenUrl === normalized ? token : "";
    const effectiveLogin = effectiveToken ? (login ?? "") : (probedLogin ?? "");
    const saved = upsertRemoteProfile({
      id: editing?.id,
      name: nameInput.trim(),
      url: normalized,
      color,
      token: effectiveToken,
      login: effectiveLogin,
      meta,
      metaLegacy: isLegacy ? true : undefined,
    });
    clearRemoteObjectUrls();
    setActiveProfile(saved.id);
    profileQueryRegistry.reset(saved.id);
    onSaved?.(saved);
    onClose();
  };

  const handleDelete = () => {
    if (!editing) return;
    if (!confirmDelete) {
      setConfirmDelete(true);
      return;
    }
    deleteRemoteProfile(editing.id);
    profileQueryRegistry.remove(editing.id);
    clearRemoteObjectUrls();
    onDeleted?.(editing.id);
    onClose();
  };

  const capReport =
    probe.kind === "ok"
      ? evaluateServerCapabilities(probe.meta, { isRemote: true })
      : probe.kind === "legacy"
        ? evaluateServerCapabilities(null, { isRemote: true, metaLegacy: true })
        : null;
  const bearerBlocked = Boolean(capReport && !capReport.supportsBearerAuth);

  return (
    <dialog
      ref={dialogRef}
      aria-label={editing ? "서버 프로필 편집" : "새 서버 프로필 추가"}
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
      className="m-auto w-[calc(100vw-2rem)] max-w-lg overflow-hidden rounded-xl border border-border bg-surface p-0 text-text-main shadow-xl backdrop:bg-grey-900 backdrop:opacity-60"
    >
      <div className="flex max-h-[calc(100dvh-2rem)] flex-col">
        <header className="flex items-center justify-between border-b border-border px-5 py-3.5">
          <h2 className="text-base font-bold text-text-main">
            {editing ? "서버 프로필 편집" : "새 서버 프로필 추가"}
          </h2>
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
          <div>
            <label htmlFor="tp-profile-url" className="block text-xs font-semibold text-text-main">
              서버 주소 (URL)
            </label>
            <div className="mt-1.5 flex gap-2">
              <Input
                id="tp-profile-url"
                value={urlInput}
                placeholder="https://tp.example.com 또는 http://127.0.0.1:43032"
                onChange={(e) => {
                  const nextUrl = e.target.value;
                  setUrlInput(nextUrl);
                  setDev(null);
                  setAuthError("");
                  setProbe({ kind: "idle" });
                  if ((token || login) && !isSameProfileUrl(nextUrl, tokenUrl)) {
                    setToken("");
                    setTokenUrl("");
                    setLogin(undefined);
                  }
                }}
              />
              <Button
                type="button"
                variant="secondary"
                className="shrink-0"
                disabled={probe.kind === "checking"}
                onClick={() => void probeServer()}
              >
                {probe.kind === "checking" ? <Loader2 className="h-4 w-4 animate-spin" /> : null}
                연결 확인
              </Button>
            </div>
            {probe.kind === "ok" && (
              <div className="mt-2 rounded-lg border border-success-200 bg-success-50 px-3 py-2 text-xs text-success-800">
                <div className="flex flex-wrap items-center gap-2 font-semibold">
                  <CheckCircle2 className="h-3.5 w-3.5 shrink-0" />
                  <span>{probe.meta.name}</span>
                  <Badge status="info">{probe.meta.mode}</Badge>
                  {probe.meta.capabilities.includes("web_push") && <Badge status="success">Web Push</Badge>}
                  {probe.meta.version && <span className="font-mono">{probe.meta.version}</span>}
                </div>
                {probe.localNoAuth && (
                  <p className="mt-1 text-success-700">로컬(127.0.0.1) 호스트 모드로 바로 연결돼요.</p>
                )}
              </div>
            )}
            {capReport?.warningBanner && (
              <p
                role="status"
                className={cn(
                  "mt-2 rounded-lg border px-3 py-2 text-xs",
                  capReport.status === "frontend_outdated"
                    ? "border-info-200 bg-info-50 text-info-800"
                    : "border-warning-200 bg-warning-50 text-warning-800",
                )}
              >
                {capReport.warningBanner}
              </p>
            )}
            {probe.kind === "error" && (
              <p role="alert" className="mt-2 rounded-lg border border-danger-200 bg-danger-50 px-3 py-2 text-xs text-danger-700">
                {probe.message}
              </p>
            )}
          </div>

          <div className="grid gap-4 sm:grid-cols-2">
            <div>
              <label htmlFor="tp-profile-name" className="block text-xs font-semibold text-text-main">
                표시 이름
              </label>
              <Input
                id="tp-profile-name"
                className="mt-1.5"
                value={nameInput}
                placeholder="예: 회사 서버 / 맥미니"
                onChange={(e) => setNameInput(e.target.value)}
              />
            </div>

            <div>
              <span className="block text-xs font-semibold text-text-main">식별 색상</span>
              <div className="mt-2 flex flex-wrap items-center gap-2" role="radiogroup" aria-label="프로필 색상">
                {PROFILE_COLORS.map((c) => {
                  const st = PROFILE_COLOR_STYLES[c];
                  const active = color === c;
                  return (
                    <button
                      key={c}
                      type="button"
                      role="radio"
                      aria-checked={active}
                      aria-label={st.label}
                      title={st.label}
                      onClick={() => setColor(c)}
                      className={cn(
                        "h-7 w-7 cursor-pointer rounded-full border border-border transition-transform outline-none focus-visible:ring-2 focus-visible:ring-primary-200",
                        st.dot,
                        active ? "scale-110 ring-2 ring-primary ring-offset-2 ring-offset-surface" : "hover:scale-105",
                      )}
                    />
                  );
                })}
              </div>
            </div>
          </div>

          <div className="rounded-lg border border-border bg-grey-50 p-3.5">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div>
                <p className="text-xs font-semibold text-text-main">원격 서버 인증 (GitHub Device Flow)</p>
                <p className="mt-0.5 text-xs text-text-muted">
                  {token
                    ? `토큰이 저장돼 있어요${login ? ` (${login})` : ""}.`
                    : "원격 Docker/LAN 서버는 GitHub 로그인 토큰(Bearer)이 필요해요. 로컬(127.0.0.1) 호스트는 생략할 수 있어요."}
                </p>
              </div>
              <div className="flex items-center gap-1.5">
                {token && (
                  <Button
                    type="button"
                    size="sm"
                    variant="secondary"
                    onClick={() => {
                      setToken("");
                      setTokenUrl("");
                      setLogin(undefined);
                    }}
                  >
                    토큰 지우기
                  </Button>
                )}
                <Button
                  type="button"
                  size="sm"
                  variant="secondary"
                  disabled={bearerBlocked}
                  data-capability-control="bearer_auth"
                  title={bearerBlocked ? "연결된 서버가 원격 Bearer 인증(bearer_auth)을 지원하지 않아 비활성화됐어요." : undefined}
                  onClick={() => void startDeviceLogin()}
                >
                  {token ? "다시 로그인" : "GitHub로 로그인"}
                </Button>
              </div>
            </div>

            {bearerBlocked && (
              <p role="status" className="mt-2 rounded-lg border border-warning-200 bg-warning-50 px-2.5 py-2 text-xs text-warning-800">
                이 서버는 원격 Bearer 인증(<code className="font-mono">bearer_auth</code>)을 지원하지 않아 원격 로그인을 사용할 수 없어요. 서버를 최신 버전으로 업데이트하세요.
              </p>
            )}

            {dev && (
              <div className="mt-3 rounded-lg border border-border bg-surface p-3">
                <p className="text-xs text-text-main">
                  GitHub에 아래 코드를 입력하면 자동으로 토큰이 저장돼요.
                </p>
                <div className="mt-2 flex flex-wrap items-center gap-2.5">
                  <span className="font-mono text-xl font-bold tracking-widest text-text-main">{dev.user_code}</span>
                  {typeof navigator !== "undefined" && navigator.clipboard && (
                    <Button
                      type="button"
                      size="sm"
                      variant="secondary"
                      onClick={() =>
                        void navigator.clipboard
                          .writeText(dev.user_code)
                          .then(() => setCopied(true), () => setCopied(false))
                      }
                    >
                      <Copy className="h-3.5 w-3.5" />
                      {copied ? "복사됨" : "코드 복사"}
                    </Button>
                  )}
                  <a
                    href={dev.verification_uri}
                    target="_blank"
                    rel="noreferrer"
                    className="inline-flex items-center gap-1 text-xs font-semibold text-primary-700 underline"
                  >
                    GitHub에서 입력
                    <ExternalLink className="h-3 w-3" />
                  </a>
                </div>
                <p className="mt-1.5 text-[11px] text-text-muted" role="status">
                  확인 기다리는 중… ({Math.round(dev.expires_in / 60)}분 유효)
                </p>
              </div>
            )}

            {authError && (
              <p role="alert" className="mt-2 text-xs text-danger-700">
                {authError}
              </p>
            )}
          </div>

          {saveError && (
            <p role="alert" className="rounded-lg border border-danger-200 bg-danger-50 px-3 py-2 text-xs text-danger-700">
              {saveError}
            </p>
          )}
        </div>

        <footer className="flex flex-wrap items-center justify-between gap-2 border-t border-border bg-grey-50 px-5 py-3">
          <div>
            {editing && (
              <Button
                type="button"
                size="sm"
                variant="secondary"
                className="text-danger-700"
                onClick={handleDelete}
              >
                <Trash2 className="h-3.5 w-3.5" />
                {confirmDelete ? "정말 삭제할까요?" : "프로필 삭제"}
              </Button>
            )}
          </div>
          <div className="flex items-center gap-2">
            <Button type="button" size="sm" variant="secondary" onClick={onClose}>
              취소
            </Button>
            <Button type="button" size="sm" onClick={() => void handleSave()}>
              저장 후 전환
            </Button>
          </div>
        </footer>
      </div>
    </dialog>
  );
}
