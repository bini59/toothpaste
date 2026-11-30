import { useCallback, useEffect, useState } from "react";
import { getJson, postJson } from "../../api";
import { Select } from "../../components/Select";
import { Button, cn } from "../../ui";
import { Block, Row, Section, areaCls, selectCls } from "./Form";

const endpoint = "/api/config/agent-instruction-file";
type InstructionFile = { path: string; target: string; content: string; exists: boolean; revision: string };
const editorText = (content: string) => content.replace(/\r\n?/g, "\n");
type FileEditor = {
  files?: string[];
  file: string;
  read?: { file: string; keepDraft: boolean };
  doc?: InstructionFile;
  draft: string;
  compared: boolean;
  saving: boolean;
  saved: boolean;
  error: string;
};
const emptyEditor: FileEditor = { file: "", draft: "", compared: false, saving: false, saved: false, error: "" };
const isDirty = ({ doc, draft }: FileEditor) => !!doc && draft !== editorText(doc.content);

export function useInstructionFileEditor(active: boolean, repo?: string) {
  const [editors, setEditors] = useState(() => new Map<string | undefined, FileEditor>());
  const editor = editors.get(repo) ?? emptyEditor;
  const { files, file, read, doc, draft, saving, error } = editor;
  const scope = repo ? `repo=${encodeURIComponent(repo)}` : "";
  const dirty = isDirty(editor);
  const loading = !!read || (!files && !error);
  const update = useCallback((changes: Partial<FileEditor>) => {
    setEditors((current) => new Map(current).set(repo, { ...(current.get(repo) ?? emptyEditor), ...changes }));
  }, [repo]);

  useEffect(() => {
    if (!active) return;
    return () => setEditors((current) => {
      // Reopen a clean editor from disk. Drafts keep the revision they were edited against.
      const previous = current.get(repo);
      if (!previous || previous.saving || isDirty(previous)) return current;
      const next = new Map(current);
      next.delete(repo);
      return next;
    });
  }, [active, repo]);

  useEffect(() => {
    if (!active || files) return;
    const controller = new AbortController();
    getJson<{ files: string[] }>(scope ? `${endpoint}?${scope}` : endpoint, controller.signal)
      .then(({ files }) => {
        if (controller.signal.aborted) return;
        const file = files[0] ?? "";
        update({ files, file, read: file ? { file, keepDraft: false } : undefined });
      })
      .catch((e) => { if (!controller.signal.aborted) update({ error: e.message }); });
    return () => controller.abort();
  }, [active, files, scope, update]);

  useEffect(() => {
    if (!active || !read) return;
    const controller = new AbortController();
    const query = `${scope ? `${scope}&` : ""}file=${encodeURIComponent(read.file)}`;
    getJson<InstructionFile>(`${endpoint}?${query}`, controller.signal)
      .then((next) => {
        if (controller.signal.aborted) return;
        update({ doc: next, read: undefined, compared: read.keepDraft,
          ...(read.keepDraft ? {} : { draft: editorText(next.content) }) });
      })
      .catch((e) => { if (!controller.signal.aborted) update({ error: e.message, read: undefined }); });
    return () => controller.abort();
  }, [active, read, scope, update]);

  const load = (name: string, keepDraft = false) => {
    update({ file: name, read: { file: name, keepDraft }, error: "", saved: false, compared: false,
      ...(keepDraft ? {} : { doc: undefined, draft: "" }) });
  };
  const save = async () => {
    if (!doc || !dirty) return;
    update({ saving: true, error: "" });
    try {
      const content = doc.content.includes("\r\n") ? draft.replaceAll("\n", "\r\n") : draft;
      const next = await postJson<InstructionFile>(endpoint, { repo, file, content, revision: doc.revision });
      update({ doc: next, draft: editorText(next.content), saved: true, saving: false });
    } catch (e) {
      update({ error: e instanceof Error ? e.message : String(e), saving: false });
    }
  };
  const edit = (draft: string) => update({ draft, saved: false });
  return { ...editor, dirty, loading, load, save, edit };
}

export type InstructionFileEditor = ReturnType<typeof useInstructionFileEditor>;

function NativeInstructions({ repo, editor }: { repo?: string; editor: InstructionFileEditor }) {
  const { files, file, doc, draft, loading, saving, saved, error, dirty, compared, load, save, edit } = editor;
  return <Section title="CLI 지침 파일" desc={repo
    ? "등록한 레포의 체크아웃에 저장해요. 티켓 워크트리에서 쓰려면 지침 파일을 해당 Git 브랜치에 반영하세요."
    : "이 컴퓨터에서 사용하는 Codex, Claude, Antigravity의 전역 기본 지침 파일이에요."}>
    {files && files.length > 0 && <Row label="지침 파일">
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
          onChange={(e) => edit(e.target.value)} />
      </label>
      {compared && dirty && !loading && !error && <details className="mt-2 text-sm text-text-muted">
        <summary className="cursor-pointer">다시 읽은 파일 내용</summary>
        <pre className="mt-2 max-h-48 overflow-auto rounded-lg border border-border p-2 whitespace-pre-wrap wrap-break-word">{doc.content}</pre>
      </details>}
      <div className="mt-2 flex flex-wrap items-center gap-2">
        <Button size="sm" loading={saving} disabled={!dirty || loading} onClick={save}>파일 저장</Button>
        <Button size="sm" variant="secondary" disabled={!dirty || saving || loading} onClick={() => edit(editorText(doc.content))}>되돌리기</Button>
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

export function AgentInstructions({ value, onChange, repo, editor }: {
  value: string; onChange: (value: string) => void; repo?: string; editor: InstructionFileEditor;
}) {
  return <>
    <Section title="치약 추가 지침" desc={repo
      ? "이 레포의 티켓 작업·채팅과 AI 리뷰·검사에 전역 지침과 함께 적용돼요."
      : "치약에서 시작하는 티켓 작업·채팅과 AI 리뷰·검사에 공통으로 적용돼요."}>
      <Row label="추가 지침">
        <textarea rows={5} className={areaCls} value={value} onChange={(e) => onChange(e.target.value)} />
      </Row>
    </Section>
    <NativeInstructions repo={repo} editor={editor} />
  </>;
}
