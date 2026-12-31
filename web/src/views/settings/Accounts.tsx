import { useCallback, useEffect, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { RefreshCw } from "lucide-react";
import { Badge, Button, HelpTip, Input, cn } from "../../ui";
import { fetchAgentAccounts, fetchAgentModels, getJson, post, postJson } from "../../api";
import { invalidateAgentQueries, queryErrorMessage, queryKeys } from "../../app/query";
import { ConfirmButton } from "../../components/ConfirmButton";
import type { AgentAccount, AgentAccounts, CodexLogin } from "../../types";
import { Block, CopyCommandChip, Row, Section, inputCls } from "./Form";

export function useAgentAccounts(enabled = true) {
  const queryClient = useQueryClient();
  const query = useQuery<AgentAccounts>({
    queryKey: queryKeys.agentAccounts(),
    queryFn: ({ signal }) => fetchAgentAccounts(false, signal),
    enabled,
    staleTime: 30_000,
  });

  const reload = useCallback((refresh = true) => {
    if (refresh) {
      // Cancel any in-flight cached read so ?refresh=1 always executes against the server.
      void (async () => {
        await queryClient.cancelQueries({ queryKey: queryKeys.agentAccounts() });
        await queryClient
          .fetchQuery({
            queryKey: queryKeys.agentAccounts(),
            queryFn: ({ signal }) => fetchAgentAccounts(true, signal),
            staleTime: 0,
          })
          .catch(() => {});
      })();
      const modelsQuery = queryClient.getQueryCache().find({ queryKey: queryKeys.agentModels() });
      if (modelsQuery && modelsQuery.getObserversCount() > 0) {
        void (async () => {
          await queryClient.cancelQueries({ queryKey: queryKeys.agentModels() });
          await queryClient
            .fetchQuery({
              queryKey: queryKeys.agentModels(),
              queryFn: ({ signal }) => fetchAgentModels(true, signal),
              staleTime: 0,
            })
            .catch(() => {});
        })();
      } else {
        void queryClient.invalidateQueries({ queryKey: queryKeys.agentModels() });
      }
      void queryClient.invalidateQueries({ queryKey: queryKeys.agentUsage() });
    } else {
      void invalidateAgentQueries(queryClient);
    }
  }, [queryClient]);

  return {
    accounts: query.data ?? null,
    error: query.error ? queryErrorMessage(query.error) : "",
    reload,
  };
}

const METHOD: Record<string, string> = { cli: "CLI 로그인", oauth_token: "OAuth", api_key: "API 키" };
const errBox = "mt-3 rounded-lg border border-danger-200 bg-danger-50 p-3 text-sm text-danger-700";

function formatCountdown(sec: number): string {
  const clamped = Math.max(0, Math.floor(sec));
  const m = Math.floor(clamped / 60);
  const s = clamped % 60;
  return `${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")}`;
}

function CodeExpiryBar({ totalSec, startedAt }: { totalSec: number; startedAt: number }) {
  const safeTotal = Math.max(1, totalSec);
  const [remaining, setRemaining] = useState(() => Math.max(0, safeTotal - Math.floor((Date.now() - startedAt) / 1000)));
  useEffect(() => {
    const tick = () => setRemaining(Math.max(0, safeTotal - Math.floor((Date.now() - startedAt) / 1000)));
    tick();
    const id = window.setInterval(tick, 1000);
    return () => clearInterval(id);
  }, [safeTotal, startedAt]);
  const pct = Math.max(0, Math.min(100, (remaining / safeTotal) * 100));
  const urgent = remaining <= 60;
  return (
    <div className="mt-3 space-y-1.5" role="status">
      <div className="flex items-center justify-between text-xs text-text-muted">
        <span>{remaining > 0 ? "인증 대기 중" : "코드 만료됨"}</span>
        <span className={cn("font-mono font-medium", urgent ? "text-warning-700" : "text-text-main")}>
          {formatCountdown(remaining)} 남음
        </span>
      </div>
      <div className="h-1.5 w-full overflow-hidden rounded-full bg-grey-200">
        <div
          className={cn("h-full rounded-full transition-[width] duration-500", urgent ? "bg-warning-500" : "bg-primary")}
          style={{ width: `${pct}%` }}
        />
      </div>
    </div>
  );
}

function AuthSourceBadges({ tool, t }: { tool: string; t: AgentAccount }) {
  if (!t.method) return null;
  const cliOk = t.method === "cli";
  if (tool === "claude" && cliOk) {
    return (
      <>
        <Badge status="info">CLI 로그인 우선</Badge>
        {t.saved && <Badge status="draft">{t.saved === "api_key" ? "API 키 미사용" : "tp 토큰 미사용"}</Badge>}
      </>
    );
  }
  if (tool === "agy" && cliOk) {
    return <Badge status="info">OAuth</Badge>;
  }
  if (tool === "agy" && t.method === "api_key" && !t.saved) {
    return (
      <>
        <Badge status="info">API 키</Badge>
        <Badge status="draft" className="font-mono">GEMINI_API_KEY</Badge>
      </>
    );
  }
  return <Badge status="info">{METHOD[t.method] ?? t.method}</Badge>;
}

/** 에이전트 로그인 buttons of one tool (TP-179): codex Device Flow; claude setup-token, a pasted token or an API key.
 * Codes, tokens and keys go to the server and are never shown again. */
function ToolLogin({ tool, t, onChanged }: { tool: string; t: AgentAccount; onChanged: () => void }) {
  const [codex, setCodex] = useState<{ login: CodexLogin; startedAt: number } | null>(null);
  const [oauthUrl, setOAuthUrl] = useState("");
  const [form, setForm] = useState<"" | "token" | "apikey">("");
  const [val, setVal] = useState("");
  const [busy, setBusy] = useState("");
  const [err, setErr] = useState("");
  const [copied, setCopied] = useState(false);
  const base = `/api/agents/${tool}`;
  const run = async (what: string, f: () => Promise<unknown>) => {
    setBusy(what);
    setErr("");
    try {
      await f();
    } catch (e) {
      setErr((e as Error).message);
    } finally {
      setBusy("");
    }
  };
  // codex: poll until codex login status says done, or the code expires / the login fails
  useEffect(() => {
    if (codex?.login.state !== "pending") return;
    const id = window.setInterval(() => {
      getJson<CodexLogin>(`${base}/login`).then((r) => {
        if (r.state === "pending") return;
        setCodex(null);
        // idle: another tab or poll already took the result; the refreshed status shows it
        if (r.state === "done" || r.state === "idle") onChanged();
        else setErr(r.error || "로그인하지 못했어요. 다시 해 주세요");
      }, (e: Error) => { setCodex(null); setErr(e.message); });
    }, 3000);
    return () => clearInterval(id);
  }, [codex, base, onChanged]);
  const start = () => run("login", async () => {
    setCopied(false);
    const r = await postJson<CodexLogin>(`${base}/login`, {});
    if (tool === "codex") setCodex({ login: r, startedAt: Date.now() });
    else if (r.state === "done") onChanged();
    else setOAuthUrl(r.url || "");
  });
  const cancel = () => run("cancel", async () => {
    await post(`${base}/login/cancel`, {});
    setCodex(null);
    setOAuthUrl("");
    setVal("");
  });
  const submit = (path: string, body: unknown) => run("submit", async () => {
    try {
      await post(`${base}/${path}`, body);
    } finally {
      // a wrong code ends the server's setup-token too: the form goes with it (log in again)
      if (path === "login/code") { setOAuthUrl(""); setVal(""); }
    }
    setVal("");
    setForm("");
    setOAuthUrl("");
    onChanged();
  });
  const logout = () => run("logout", async () => { await post(`${base}/logout`, {}); onChanged(); });
  const cliOk = t.method === "cli";
  const pending = !!codex || !!oauthUrl;
  const secretForm = (label: string, ph: string, path: string, key: string) => (
    <form className="flex flex-wrap items-center gap-2" onSubmit={(e) => { e.preventDefault(); void submit(path, { [key]: val }); }}>
      <Input type="password" autoComplete="off" aria-label={label} placeholder={ph} className={cn(inputCls, "w-72 font-mono")}
        value={val} onChange={(e) => setVal(e.target.value)} />
      <Button size="sm" type="submit" disabled={!val.trim()} loading={busy === "submit"}>{path === "login/code" ? "확인" : "저장"}</Button>
      <Button size="sm" variant="secondary" type="button" onClick={() => (path === "login/code" ? void cancel() : (setForm(""), setVal("")))}>취소</Button>
    </form>
  );
  return (
    <div className="space-y-2">
      {!pending && !form && (
        <div className="flex flex-wrap items-center gap-2">
          {(tool === "codex" ? t.logged_in : !!t.saved) ? (
            <ConfirmButton size="sm" variant="secondary" confirmLabel="로그아웃" onConfirm={() => void logout()} loading={busy === "logout"}
              message={tool === "codex" ? "codex logout을 실행해요. 다시 로그인할 때까지 codex 에이전트가 멈춰요."
                : tool === "agy" ? "tp에 저장한 Gemini API 키 연결을 해제해요."
                  : "tp에 저장한 토큰·키만 지워요. claude CLI 자체 로그인(~/.claude, 키체인)은 그대로예요."}>
              로그아웃
            </ConfirmButton>
          ) : (!t.logged_in || tool === "agy" && cliOk) && (
            <>
              {!t.logged_in && <Button size="sm" onClick={() => void start()} loading={busy === "login"}>
                {tool === "agy" ? "Google 계정 로그인" : "로그인"}
              </Button>}
              {tool === "agy" && <Button size="sm" variant="secondary" onClick={() => setForm("apikey")}>Gemini API 키</Button>}
              {tool === "claude" && <>
                <Button size="sm" variant="secondary" onClick={() => setForm("token")}>토큰 붙여넣기</Button>
                <Button size="sm" variant="secondary" onClick={() => setForm("apikey")}>API 키</Button>
              </>}
            </>
          )}
          {tool === "agy" && cliOk && (
            <span className="inline-flex items-center gap-1.5 text-xs text-text-muted">
              <span>로그아웃:</span>
              <CopyCommandChip cmd="agy /logout" label="agy /logout 복사" />
            </span>
          )}
          {tool === "agy" && t.method === "api_key" && !t.saved && (
            <HelpTip content="실행 환경의 GEMINI_API_KEY를 사용 중이에요. 해제하려면 agy 설정에서 modelProvider를 지우세요." label="API 키 해제 방법" />
          )}
        </div>
      )}
      {codex?.login.code && (
        <div className="rounded-lg border border-border bg-grey-50 p-4">
          <div className="flex flex-wrap items-center gap-3">
            <span className="font-mono text-2xl font-bold tracking-widest text-text-main">{codex.login.code}</span>
            <Button size="sm" variant="secondary" onClick={() => navigator.clipboard.writeText(codex.login.code ?? "").then(() => setCopied(true), () => setCopied(false))}>
              {copied ? "복사됨" : "복사"}
            </Button>
            <a href={codex.login.url} target="_blank" rel="noreferrer" className="text-sm font-semibold text-primary-700 underline">인증 페이지 열기</a>
            <Button size="sm" variant="secondary" onClick={() => void cancel()} loading={busy === "cancel"}>취소</Button>
          </div>
          <CodeExpiryBar totalSec={codex.login.expires_in ?? 900} startedAt={codex.startedAt} />
        </div>
      )}
      {oauthUrl && (
        <div className="space-y-2.5 rounded-lg border border-border bg-grey-50 p-4 text-sm text-text-main">
          <div className="flex flex-wrap items-center gap-2">
            <a href={oauthUrl} target="_blank" rel="noreferrer" className="font-semibold text-primary-700 underline">
              {tool === "agy" ? "Google 로그인 열기" : "Claude 로그인 열기"}
            </a>
            <HelpTip
              label={tool === "agy" ? "Google 로그인 도움말" : "Claude 로그인 도움말"}
              content={tool === "agy"
                ? "Google에서 받은 인증 코드를 붙여넣으면 CLI가 로그인을 저장해요."
                : "Claude 구독 계정으로 로그인하고 코드를 붙여넣으면 1년짜리 토큰을 tp에 저장해요."}
            />
          </div>
          {secretForm(tool === "agy" ? "Google 로그인 코드" : "Claude 로그인 코드", "인증 코드 붙여넣기", "login/code", "code")}
        </div>
      )}
      {form === "token" && (
        <div className="space-y-2 text-sm text-text-main">
          <div className="flex flex-wrap items-center gap-1.5 text-xs text-text-muted">
            <span>터미널 실행:</span>
            <CopyCommandChip cmd="claude setup-token" label="claude setup-token 복사" />
          </div>
          {secretForm("Claude 토큰", "sk-ant-oat…", "token", "token")}
        </div>
      )}
      {form === "apikey" && (
        <div className="space-y-2 text-sm text-text-main">
          <div className="flex flex-wrap items-center gap-1.5 text-xs text-text-muted">
            <span>{tool === "agy" ? "Google AI Studio API 키" : "Anthropic API 키 (ANTHROPIC_API_KEY)"}</span>
            <HelpTip
              label={tool === "agy" ? "Google AI Studio API 키 도움말" : "Anthropic API 키 도움말"}
              content={tool === "agy"
                ? "결제가 활성화된 Google AI Studio 프로젝트의 키를 사용하세요. 실행 비용은 해당 프로젝트에 청구돼요."
                : "Claude 구독이 없을 때 사용해요. Anthropic에 검증한 뒤 저장해요."}
            />
          </div>
          {secretForm(tool === "agy" ? "Gemini API 키" : "Anthropic API 키",
            tool === "agy" ? "키 붙여넣기" : "sk-ant-…", "apikey", "key")}
        </div>
      )}
      {err && <p role="alert" className={errBox}>{err}</p>}
    </div>
  );
}

/** Shared by 에이전트 settings and 시작하기. */
export function Accounts({ a, error, onRefresh, children }: { a: AgentAccounts | null; error: string; onRefresh: () => void; children?: React.ReactNode }) {
  return (
    <Section
      title="활성 계정"
      tip="이 컴퓨터의 Claude, Codex, Antigravity CLI 로그인 상태를 확인해요. 하나만 로그인해도 사용할 수 있고, 로그인하지 않은 도구는 아래 카드에서 고를 수 없어요."
      aside={<Button size="sm" variant="secondary" onClick={onRefresh}><RefreshCw className="h-4 w-4" /> 다시 확인</Button>}
    >
      {!a && error ? (
        <Block><p className="text-sm text-text-muted">확인하지 못했어요: {error}</p></Block>
      ) : !a ? (
        // the rows' frame while checking, so the cards below do not move when the answer arrives (TP-174)
        ["claude", "codex", "agy"].map((tool) => (
          <Row key={tool} group label={tool === "agy" ? "Antigravity (agy)" : tool} desc={"\u00a0"}>
            <div className="space-y-1 text-sm">
              <Badge>확인하는 중…</Badge>
              <p aria-hidden>&nbsp;</p>
            </div>
          </Row>
        ))
      ) : Object.entries(a.tools).map(([tool, t]) => (
        <Row key={tool} group label={tool === "agy" ? "Antigravity (agy)" : tool} desc={t.version ?? undefined}>
          <div className="space-y-2 text-sm">
            <div className="flex flex-wrap items-center gap-1.5">
              <Badge status={t.logged_in ? "success" : t.installed ? "warning" : "danger"}>
                {t.logged_in ? "로그인됨" : t.installed ? "로그인 안 됨" : "설치 안 됨"}
              </Badge>
              <AuthSourceBadges tool={tool} t={t} />
            </div>
            {t.logged_in && t.account.length > 0 && <p className="text-text-main">{t.account.join(" · ")}</p>}
            {!t.installed && <p className="text-text-muted">PATH에서 {tool} 명령을 찾지 못했어요{a.docker && tool !== "agy" ? " (Docker 이미지를 다시 빌드해요)" : ""}.</p>}
            {t.neon_reason && <p className="text-text-muted">{t.neon_reason}</p>}
            {!t.installed && tool === "agy" && <a href="https://antigravity.google/docs/getting-started/"
              target="_blank" rel="noreferrer" className="font-semibold text-primary-700 underline">Antigravity CLI 설치 안내</a>}
            {t.installed && (a.admin ? <ToolLogin tool={tool} t={t} onChanged={onRefresh} />
              : <p className="text-xs text-text-muted">로그인은 이 컴퓨터(127.0.0.1){a.docker ? "나 TP_ADMINS의 사람" : ""}만 할 수 있어요.</p>)}
          </div>
        </Row>
      ))}
      {a && error && (
        <Block><p role="alert" className="text-sm text-danger-700">다시 확인하지 못했어요: {error}</p></Block>
      )}
      {children}
    </Section>
  );
}
