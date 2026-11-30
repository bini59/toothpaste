import { useEffect, useState } from "react";
import { getJson, postJson } from "../../api";
import { Select } from "../../components/Select";
import { Button, cn } from "../../ui";
import { Block, Row, Section, areaCls, selectCls } from "./Form";

const endpoint = "/api/config/agent-instruction-file";
type InstructionFile = { path: string; target: string; content: string; exists: boolean; revision: string };
const editorText = (content: string) => content.replace(/\r\n?/g, "\n");

function NativeInstructions({ repo }: { repo?: string }) {
  const [files, setFiles] = useState<string[]>([]);
  const [read, setRead] = useState<{ file: string; keepDraft?: boolean }>();
  const [doc, setDoc] = useState<InstructionFile>();
  const [draft, setDraft] = useState("");
  const [loading, setLoading] = useState(true);
  const [saving, setSaving] = useState(false);
  const [saved, setSaved] = useState(false);
  const [error, setError] = useState("");
  const scope = repo ? `repo=${encodeURIComponent(repo)}` : "";
  const file = read?.file ?? "";
  const dirty = !!doc && draft !== editorText(doc.content);

  useEffect(() => {
    const controller = new AbortController();
    getJson<{ files: string[] }>(scope ? `${endpoint}?${scope}` : endpoint, controller.signal)
      .then(({ files }) => { setFiles(files); setRead({ file: files[0] }); })
      .catch((e) => { if (!controller.signal.aborted) { setError(e.message); setLoading(false); } });
    return () => controller.abort();
  }, [scope]);

  useEffect(() => {
    if (!read?.file) return;
    const controller = new AbortController();
    const query = `${scope ? `${scope}&` : ""}file=${encodeURIComponent(read.file)}`;
    getJson<InstructionFile>(`${endpoint}?${query}`, controller.signal)
      .then((next) => { setDoc(next); if (!read.keepDraft) setDraft(editorText(next.content)); })
      .catch((e) => { if (!controller.signal.aborted) setError(e.message); })
      .finally(() => { if (!controller.signal.aborted) setLoading(false); });
    return () => controller.abort();
  }, [read, scope]);

  const load = (name: string, keepDraft = false) => {
    if (!keepDraft) setDoc(undefined);
    setLoading(true);
    setError("");
    setSaved(false);
    setRead({ file: name, keepDraft });
  };
  const save = async () => {
    if (!doc || !dirty) return;
    setSaving(true);
    setError("");
    try {
      const content = doc.content.includes("\r\n") ? draft.replaceAll("\n", "\r\n") : draft;
      const next = await postJson<InstructionFile>(endpoint, { repo, file, content, revision: doc.revision });
      setDoc(next);
      setDraft(editorText(next.content));
      setSaved(true);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setSaving(false);
    }
  };

  return <Section title="CLI 지침 파일" desc={repo
    ? "등록한 레포의 체크아웃에 저장해요. 티켓 워크트리에서 쓰려면 지침 파일을 해당 Git 브랜치에 반영하세요."
    : "이 컴퓨터에서 사용하는 Codex, Claude, Antigravity의 전역 기본 지침 파일이에요."}>
    {files.length > 0 && <Row label="지침 파일">
      <Select className={selectCls} value={file} disabled={dirty || saving || loading} onChange={(e) => load(e.target.value)}>
        {files.map((name) => <option key={name} value={name}>{name}</option>)}
      </Select>
    </Row>}
    {doc && <Block>
      <label className="block">
        <span className="block text-sm font-semibold text-text-main">파일 내용</span>
        <span className="my-2 block break-all font-mono text-xs text-text-muted">{doc.path}{doc.target !== doc.path && ` → ${doc.target}`}</span>
        <textarea rows={8} className={cn(areaCls, "font-mono")} value={draft} disabled={saving || loading}
          placeholder={doc.exists ? undefined : "내용을 입력하고 저장하면 파일이 생성돼요"}
          onChange={(e) => { setDraft(e.target.value); setSaved(false); }} />
      </label>
      {read?.keepDraft && dirty && !loading && !error && <details className="mt-2 text-sm text-text-muted">
        <summary className="cursor-pointer">다시 읽은 파일 내용</summary>
        <pre className="mt-2 max-h-48 overflow-auto rounded-lg border border-border p-2 whitespace-pre-wrap wrap-break-word">{doc.content}</pre>
      </details>}
      <div className="mt-2 flex flex-wrap items-center gap-2">
        <Button size="sm" loading={saving} disabled={!dirty || loading} onClick={save}>파일 저장</Button>
        <Button size="sm" variant="secondary" disabled={!dirty || saving || loading} onClick={() => setDraft(editorText(doc.content))}>되돌리기</Button>
      </div>
    </Block>}
    {(loading || error || saved) && <Block>
      {loading && <p role="status" className="text-sm text-text-muted">파일을 불러오는 중…</p>}
      {saved && <p role="status" className="text-sm text-text-muted">파일을 저장했어요</p>}
      {error && <p role="alert" className="text-sm text-danger-700">{error}</p>}
      {error && file && <Button size="sm" variant="secondary" className="mt-2" onClick={() => load(file, dirty)}>파일 다시 읽기</Button>}
    </Block>}
  </Section>;
}

export function AgentInstructions({ value, onChange, repo }: { value: string; onChange: (value: string) => void; repo?: string }) {
  return <>
    <Section title="치약 추가 지침" desc={repo
      ? "이 레포의 티켓 작업·채팅과 AI 리뷰·검사에 전역 지침과 함께 적용돼요."
      : "치약에서 시작하는 티켓 작업·채팅과 AI 리뷰·검사에 공통으로 적용돼요."}>
      <Row label="추가 지침">
        <textarea rows={5} className={areaCls} value={value} onChange={(e) => onChange(e.target.value)} />
      </Row>
    </Section>
    <NativeInstructions key={repo ?? ""} repo={repo} />
  </>;
}
