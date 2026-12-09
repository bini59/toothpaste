import { useEffect, useState, type FormEvent } from "react";
import { Plus, RefreshCw } from "lucide-react";
import { Button, Input, cn } from "../../ui";
import { getJson, postJson } from "../../api";
import { Select } from "../../components/Select";
import { Block, Row, Section, areaCls, inputCls, selectCls } from "./Form";

const TOOLS = { codex: "Codex", claude: "Claude Code", agy: "Antigravity" };
type Tool = keyof typeof TOOLS;
type Server = { name: string; transport: string | null; enabled: boolean | null };
type ServerList = { path: string; revision: string; servers: Server[] };
type Editor = { action: "add" | "edit" | "remove"; name: string; json: string };

const example = (tool: Tool, local: boolean) => JSON.stringify(
  local ? { ...(tool === "claude" ? { type: "stdio" } : {}), command: "", args: [] }
    : { ...(tool === "claude" ? { type: "http" } : {}), [tool === "agy" ? "serverUrl" : "url"]: "" },
  null, 2,
);

export function AgentMcp({ repos }: { repos: string[] }) {
  const [tool, setTool] = useState<Tool>("codex");
  const [repo, setRepo] = useState("");
  const [privateScope, setPrivateScope] = useState(true);
  const [busy, setBusy] = useState(false);
  const claudeLocal = !!repo && tool === "claude" && privateScope;
  return (
    <Section title="MCP 서버" desc="CLI 설정 파일에 바로 저장해요. 전역 서버는 다음 티켓 작업, 리뷰, 검사와 채팅 실행에 적용돼요.">
      <Row label="CLI">
        <Select className={selectCls} value={tool} disabled={busy} onChange={(e) => setTool(e.target.value as Tool)}>
          {(Object.keys(TOOLS) as Tool[]).map((t) => <option key={t} value={t}>{TOOLS[t]}</option>)}
        </Select>
      </Row>
      <Row label="설정 범위" desc={repo ? "레포 설정은 선택한 체크아웃의 CLI 세션에 적용돼요." : "이 CLI를 사용하는 모든 레포에 적용돼요."}>
        <Select className={selectCls} value={repo} disabled={busy} onChange={(e) => setRepo(e.target.value)}>
          <option value="">전역</option>
          {repos.map((r) => <option key={r} value={r}>{r}</option>)}
        </Select>
      </Row>
      {repo && tool === "claude" && <Row label="Claude Code 저장 범위">
        <Select className={selectCls} value={privateScope ? "local" : "project"} disabled={busy}
          onChange={(e) => setPrivateScope(e.target.value === "local")}>
          <option value="local">이 컴퓨터에서만 (.claude.json)</option>
          <option value="project">레포에서 공유 (.mcp.json)</option>
        </Select>
      </Row>}
      <Servers key={JSON.stringify([tool, repo, claudeLocal])} tool={tool} repo={repo}
        claudeLocal={claudeLocal} busy={busy} setBusy={setBusy} />
    </Section>
  );
}

function Servers({ tool, repo, claudeLocal, busy, setBusy }: {
  tool: Tool; repo: string; claudeLocal: boolean; busy: boolean; setBusy: (value: boolean) => void;
}) {
  const [list, setList] = useState<ServerList | null>(null);
  const [editor, setEditor] = useState<Editor | null>(null);
  const [message, setMessage] = useState("");
  const [error, setError] = useState("");
  const [reload, setReload] = useState(0);
  useEffect(() => {
    void reload;
    const controller = new AbortController();
    const url = "/api/agents/mcp?" + new URLSearchParams({ tool, repo, claude_local: claudeLocal ? "1" : "0" });
    getJson<ServerList>(url, controller.signal).then(
      (data) => { if (!controller.signal.aborted) setList(data); },
      (e) => { if (!controller.signal.aborted) setError(e.message); },
    );
    return () => controller.abort();
  }, [tool, repo, claudeLocal, reload]);

  const start = (next: Editor) => {
    setEditor(next);
    setError("");
    setMessage("");
  };
  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (!list || !editor || busy) return;
    let patch: unknown = {};
    if (editor.action !== "remove") {
      try {
        patch = JSON.parse(editor.json);
      } catch {
        setError("올바른 JSON을 입력해 주세요.");
        return;
      }
    }
    setBusy(true);
    setError("");
    try {
      const { name, action } = editor;
      const next = await postJson<ServerList>("/api/agents/mcp", {
        tool, repo, claude_local: claudeLocal, name, action, patch, revision: list.revision,
      });
      setList(next);
      setEditor(null);
      setMessage(action === "remove" ? `${name} 서버를 삭제했어요.` : `${name} 서버를 저장했어요.`);
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setBusy(false);
    }
  };
  return (
    <>
      <Block>
        <div className="flex flex-wrap items-center justify-between gap-2">
          <p className="min-w-0 break-all font-mono text-xs text-text-muted">{list?.path}</p>
          <div className="flex gap-2">
            <Button size="sm" variant="secondary" disabled={busy} onClick={() => {
              setList(null); setError(""); setMessage(""); setReload((n) => n + 1);
            }}><RefreshCw className="h-4 w-4" /> 다시 불러오기</Button>
            <Button size="sm" disabled={!list || !!editor || busy}
              onClick={() => start({ action: "add", name: "", json: example(tool, false) })}>
              <Plus className="h-4 w-4" /> 서버 추가
            </Button>
          </div>
        </div>
        {!list && !error && <p role="status" className="mt-3 text-sm text-text-muted">MCP 서버를 불러오는 중이에요.</p>}
        {list && (list.servers.length === 0
          ? <p className="mt-3 text-sm text-text-muted">이 파일에 등록된 서버가 없어요.</p>
          : <ul className="mt-3 divide-y divide-border rounded-lg border border-border">
            {list.servers.map(({ name, transport, enabled }) => (
              <li key={name} className="flex flex-wrap items-center justify-between gap-2 px-3 py-2">
                <div className="min-w-0 break-all">
                  <p className="text-sm font-semibold text-text-main">{name}</p>
                  <p className="text-xs text-text-muted">
                    {[transport === "stdio" ? "명령 (stdio)" : transport?.toUpperCase(), enabled === false && "꺼짐"].filter(Boolean).join(" · ")}
                  </p>
                </div>
                <div className="flex gap-2">
                  <Button size="sm" variant="secondary" disabled={!!editor || busy} aria-label={`${name} 수정`}
                    onClick={() => start({ action: "edit", name, json: "{}" })}>수정</Button>
                  <Button size="sm" variant="secondary" disabled={!!editor || busy} aria-label={`${name} 삭제`}
                    onClick={() => start({ action: "remove", name, json: "" })}>삭제</Button>
                </div>
              </li>
            ))}
          </ul>)}
        {message && <p role="status" className="mt-3 text-sm text-text-main">{message}</p>}
        {error && <p role="alert" className="mt-3 rounded-lg border border-warning-200 bg-warning-50 px-3 py-2 text-sm text-warning-800">{error}</p>}
      </Block>
      {editor && (
        <form className="py-3" onSubmit={submit}>
          {editor.action === "add" && <>
            <Row label="서버 이름">
              <Input autoFocus className={inputCls} required pattern="[a-zA-Z0-9_\-]+" maxLength={200} value={editor.name} disabled={busy}
                onChange={(e) => setEditor({ ...editor, name: e.target.value })} />
            </Row>
            <Row group label="설정 예시">
              <div className="flex flex-wrap gap-2">
                <Button size="sm" variant="secondary" disabled={busy} onClick={() => setEditor({ ...editor, json: example(tool, false) })}>URL (HTTP)</Button>
                <Button size="sm" variant="secondary" disabled={busy} onClick={() => setEditor({ ...editor, json: example(tool, true) })}>명령 (stdio)</Button>
              </div>
            </Row>
          </>}
          {editor.action === "edit" && <p className="break-all text-sm font-semibold text-text-main">{editor.name} 수정</p>}
          {editor.action === "remove"
            ? <p className="mb-3 break-all text-sm text-text-main"><strong>{editor.name}</strong> 서버를 이 파일에서 삭제할까요?</p>
            : <Row label="서버 설정 (JSON)" desc={editor.action === "edit"
              ? "기존 값은 파일에 남아 있어요. 바꿀 속성만 입력하세요. 값을 null로 입력하면 해당 속성을 지워요."
              : "선택한 CLI에서 사용하는 MCP 서버 속성을 입력하세요."}>
              <textarea className={cn(areaCls, "font-mono")} rows={6} required spellCheck={false} disabled={busy} value={editor.json}
                onChange={(e) => setEditor({ ...editor, json: e.target.value })} />
            </Row>}
          <div className="flex flex-wrap gap-2">
            <Button type="submit" size="sm" loading={busy} disabled={!list}>{editor.action === "remove" ? "서버 삭제" : "서버 저장"}</Button>
            <Button size="sm" variant="secondary" disabled={busy} onClick={() => { setEditor(null); setError(""); }}>취소</Button>
          </div>
        </form>
      )}
    </>
  );
}
