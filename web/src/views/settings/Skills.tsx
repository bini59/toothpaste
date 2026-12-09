import { useEffect, useState } from "react";
import { Plus, RefreshCw } from "lucide-react";
import { getJson, post } from "../../api";
import { ConfirmButton } from "../../components/ConfirmButton";
import { Select } from "../../components/Select";
import { Badge, Button, Input, cn } from "../../ui";
import { areaCls, Block, Row, Section } from "./Form";

const API = "/api/agents/skills";
const AGENTS = [
  ["codex", "Codex"],
  ["claude", "Claude Code"],
  ["agy", "Antigravity"],
] as const;
const MAX_ZIP = 10 * 1024 * 1024;
const MAX_MARKDOWN = 256 * 1024;
const editorCls = cn(areaCls, "min-h-48 resize-y font-mono");

type Scope = { agent: string; repo?: string };
type Location = { id: string; path: string; shared: boolean; error?: string };
type Skill = { location: string; name: string; enabled: boolean; linked?: boolean };
type Inventory = { locations: Location[]; skills: Skill[] };
type Detail = {
  content: string | null;
  content_revision: string;
  revision: string | null;
  path: string;
  linked: boolean;
  content_error: string | null;
};

const skillKey = ({ location, name, enabled }: Skill) => JSON.stringify([location, name, enabled]);

function url(scope: Scope, skill?: Skill) {
  const query = new URLSearchParams({ agent: scope.agent });
  if (scope.repo !== undefined) query.set("repo", scope.repo);
  if (skill) {
    query.set("location", skill.location);
    query.set("name", skill.name);
    query.set("enabled", String(skill.enabled));
  }
  return `${API}?${query}`;
}

function ErrorMessage({ message }: { message: string }) {
  return <p role="alert" className="break-words rounded-lg border border-danger-200 bg-danger-50 p-3 text-sm text-danger-700">{message}</p>;
}

function archiveData(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(String(reader.result).split(",", 2)[1] ?? "");
    reader.onerror = () => reject(new Error("선택한 ZIP 파일을 읽을 수 없어요"));
    reader.readAsDataURL(file);
  });
}

function InstallSkill({ scope, locations, onCancel, onInstalled }: {
  scope: Scope; locations: Location[]; onCancel: () => void; onInstalled: (skill: Skill) => void;
}) {
  const [chosen, setChosen] = useState("");
  const [name, setName] = useState("");
  const [content, setContent] = useState("");
  const [file, setFile] = useState<File>();
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const location = locations.find((item) => item.id === chosen) ?? locations[0];
  if (!location) return null;
  const install = async () => {
    setBusy(true);
    setError("");
    try {
      const isZip = file?.name.toLowerCase().endsWith(".zip");
      if (file && file.size > (isZip ? MAX_ZIP : MAX_MARKDOWN)) {
        throw new Error(isZip ? "ZIP 파일은 10MB까지 설치할 수 있어요" : "SKILL.md는 256KB까지 저장할 수 있어요");
      }
      const payload = !file ? { content } : isZip
        ? { archive: await archiveData(file) }
        : { content: new TextDecoder("utf-8", { fatal: true, ignoreBOM: true }).decode(await file.arrayBuffer()) };
      await post(API, { ...scope, ...payload, action: "install", location: location.id, name });
      onInstalled({ location: location.id, name, enabled: true });
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setBusy(false);
    }
  };
  return (
    <Section title="스킬 설치" desc="SKILL.md를 작성하거나 Markdown·ZIP 파일을 선택하세요. ZIP 하나에는 스킬 폴더 하나를 넣어 주세요.">
      <form onSubmit={(e) => { e.preventDefault(); void install(); }}>
        <fieldset disabled={busy} className="min-w-0 divide-y divide-border">
          <Row label="설치 위치">
            <Select aria-label="설치 위치" className="w-full" value={location.id} onChange={(e) => setChosen(e.target.value)}>
              {locations.map((item) => <option key={item.id} value={item.id}>{item.path}</option>)}
            </Select>
          </Row>
          {location.shared && <p className="py-2 text-xs text-text-muted">이 위치는 Codex와 Antigravity가 함께 사용해요.</p>}
          <Row label="스킬 폴더 이름" desc="영문 소문자·숫자·하이픈, 최대 64자">
            <Input value={name} pattern="[a-z0-9]+(?:-[a-z0-9]+)*" maxLength={64} required
              onChange={(e) => setName(e.target.value)} placeholder="my-skill" />
          </Row>
          <Row label="스킬 파일" desc="SKILL.md 또는 ZIP">
            <Input type="file" accept=".md,.zip" onChange={(e) => setFile(e.target.files?.[0])} />
          </Row>
          {!file && <label className="block space-y-2 py-4 text-sm font-semibold text-text-main">
            <span>SKILL.md 내용</span>
            <textarea className={editorCls} value={content} required onChange={(e) => setContent(e.target.value)} spellCheck={false}
              placeholder={`---\nname: ${name || "my-skill"}\ndescription: 스킬을 사용할 상황\n---\n\n스킬 지침을 적으세요.`} />
          </label>}
        </fieldset>
        <div className="space-y-3 pb-3">
          {error && <ErrorMessage message={error} />}
          <div className="flex flex-wrap gap-2">
            <Button size="sm" type="submit" loading={busy} disabled={!name || (!file && !content.trim())}>설치</Button>
            <Button size="sm" variant="secondary" disabled={busy} onClick={onCancel}>취소</Button>
          </div>
        </div>
      </form>
    </Section>
  );
}

function SkillEditor({ scope, skill, onClose, onChanged, onEditing }: {
  scope: Scope; skill: Skill; onClose: () => void; onEditing: (dirty: boolean) => void;
  onChanged: (action: "save" | "toggle" | "delete") => void;
}) {
  const endpoint = url(scope, skill);
  const [detail, setDetail] = useState<Detail>();
  const [content, setContent] = useState("");
  const [error, setError] = useState("");
  const [busy, setBusy] = useState("");
  const [reload, setReload] = useState(0);
  useEffect(() => {
    void reload;
    const controller = new AbortController();
    setError("");
    setDetail(undefined);
    getJson<Detail>(endpoint, controller.signal).then((result) => {
      if (controller.signal.aborted) return;
      setDetail(result);
      setContent(result.content ?? "");
    }, (e: Error) => {
      if (!controller.signal.aborted) setError(e.message);
    });
    return () => controller.abort();
  }, [endpoint, reload]);

  const change = async (action: "save" | "toggle" | "delete") => {
    const revision = action === "save" ? detail?.content_revision : detail?.revision;
    if (!revision) return;
    setBusy(action);
    setError("");
    try {
      await post(API, { ...scope, ...skill, action, revision, ...(action === "save" && { content }) });
      onChanged(action);
      if (action === "save") setReload((r) => r + 1);
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setBusy("");
    }
  };
  const linked = detail?.linked;
  const dirty = !!detail && !linked && content !== (detail.content ?? "");
  const packageUnavailable = detail?.revision === null;
  useEffect(() => {
    onEditing(dirty);
    return () => onEditing(false);
  }, [dirty, onEditing]);

  return (
    <Section title={skill.name} desc={<span className="break-all font-mono">{detail?.path}</span>} aside={
      <Button size="sm" variant="secondary" onClick={onClose} disabled={!!busy || dirty}>닫기</Button>
    }>
      <Block>
        {error && <ErrorMessage message={error} />}
        {!detail && !error && <p role="status" className="text-sm text-text-muted">스킬을 불러오는 중이에요…</p>}
        {detail && <div className="space-y-3">
          {detail.content_error && <ErrorMessage message={detail.content_error} />}
          {linked ? <p className="text-sm text-text-muted">심볼릭 링크로 설치된 스킬이에요. 내용은 원본 폴더에서 관리할 수 있어요.</p> : <label className="block space-y-2 text-sm font-semibold text-text-main">
            <span>SKILL.md 내용</span>
            <textarea value={content} onChange={(e) => setContent(e.target.value)} className={editorCls} disabled={!!busy} spellCheck={false} />
          </label>}
          {packageUnavailable && <ErrorMessage message="스킬 폴더 전체를 읽을 수 없어 활성 상태를 바꾸거나 삭제할 수 없어요." />}
          <fieldset disabled={!!busy} className="flex flex-wrap items-start gap-2">
            {!linked && <Button size="sm" disabled={!dirty || !content.trim()} loading={busy === "save"} onClick={() => void change("save")}>내용 저장</Button>}
            {dirty && <Button size="sm" variant="secondary" onClick={() => setContent(detail.content ?? "")}>편집 취소</Button>}
            <Button size="sm" variant="secondary" disabled={dirty || packageUnavailable} loading={busy === "toggle"} onClick={() => void change("toggle")}>
              {skill.enabled ? "비활성화" : "활성화"}
            </Button>
            <ConfirmButton size="sm" variant="secondary" disabled={dirty || packageUnavailable} confirmLabel="스킬 삭제"
              onConfirm={() => void change("delete")} message={linked
                ? `${skill.name} 스킬을 연결하는 심볼릭 링크를 삭제해요.`
                : `${skill.name} 스킬 폴더와 포함된 파일을 삭제해요.`}>
              삭제
            </ConfirmButton>
          </fieldset>
        </div>}
        {(error || (packageUnavailable && !dirty)) && <Button className="mt-3" size="sm" variant="secondary" disabled={!!busy} onClick={() => setReload((r) => r + 1)}>내용 다시 불러오기</Button>}
      </Block>
    </Section>
  );
}

function SkillInventory({ scope, editing, onEditing }: {
  scope: Scope; editing: boolean; onEditing: (dirty: boolean) => void;
}) {
  const endpoint = url(scope);
  const [inventory, setInventory] = useState<Inventory>();
  const [selected, setSelected] = useState<Skill>();
  const [installing, setInstalling] = useState(false);
  const [reload, setReload] = useState(0);
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");
  useEffect(() => {
    void reload;
    const controller = new AbortController();
    setError("");
    getJson<Inventory>(endpoint, controller.signal).then((result) => {
      if (!controller.signal.aborted) setInventory(result);
    }, (e: Error) => {
      if (!controller.signal.aborted) setError(e.message);
    });
    return () => controller.abort();
  }, [endpoint, reload]);

  const locations = inventory?.locations.filter((location) => !location.error) ?? [];
  const showSkill = (skill: Skill) => { setNotice(""); setInstalling(false); setSelected(skill); };
  const onInstalled = (skill: Skill) => {
    showSkill(skill);
    setNotice("스킬을 설치했어요.");
    setReload((r) => r + 1);
  };
  return (
    <>
      <div className="flex flex-wrap gap-2">
        <Button size="sm" disabled={editing || !locations.length} onClick={() => { setSelected(undefined); setNotice(""); setInstalling(true); }}>
          <Plus className="h-4 w-4" aria-hidden /> 스킬 설치
        </Button>
        <Button size="sm" variant="secondary" onClick={() => setReload((r) => r + 1)}>
          <RefreshCw className="h-4 w-4" aria-hidden /> 목록 새로고침
        </Button>
      </div>
      {notice && <p role="status" className="text-sm text-text-muted">{notice}</p>}
      {error && <ErrorMessage message={error} />}
      {!inventory && !error && <p role="status" className="text-sm text-text-muted">스킬 목록을 불러오는 중이에요…</p>}
      {inventory?.locations.map((location) => location.error && <ErrorMessage key={location.id} message={location.error} />)}
      {installing && !!locations.length && <InstallSkill scope={scope} locations={locations} onCancel={() => setInstalling(false)} onInstalled={onInstalled} />}
      {!!inventory?.skills.length && (
        <Section title="설치된 스킬" desc="활성 상태는 설치 위치를 기준으로 표시해요.">
          <ul className="divide-y divide-border">
            {inventory.skills.map((skill) => {
              const location = inventory.locations.find((item) => item.id === skill.location);
              return <li key={skillKey(skill)}>
                <button type="button" aria-pressed={!!selected && skillKey(skill) === skillKey(selected)} disabled={editing}
                  className="flex w-full items-center justify-between gap-3 rounded-lg px-2 py-3 text-left enabled:hover:bg-primary-50 aria-pressed:bg-primary-50 disabled:cursor-not-allowed"
                  onClick={() => showSkill(skill)}>
                  <span className="min-w-0">
                    <span className="block truncate text-sm font-semibold text-text-main" title={skill.name}>{skill.name}</span>
                    <span className="block break-all text-xs text-text-muted">{location?.path}{location?.shared ? " · Codex와 Antigravity 공용" : ""}{skill.linked ? " · 심볼릭 링크" : ""}</span>
                  </span>
                  <Badge className="shrink-0" status={skill.enabled ? "success" : "draft"}>{skill.enabled ? "활성" : "비활성"}</Badge>
                </button>
              </li>;
            })}
          </ul>
        </Section>
      )}
      {inventory?.skills.length === 0 && !installing && <p className="text-sm text-text-muted">설치된 스킬이 없어요.</p>}
      {selected && <SkillEditor key={skillKey(selected)} scope={scope} skill={selected} onClose={() => setSelected(undefined)} onEditing={onEditing}
        onChanged={(action) => {
          if (action === "save") {
            setNotice("스킬 내용을 저장했어요.");
          } else {
            setNotice(action === "delete" ? "스킬을 삭제했어요." : selected.enabled ? "스킬을 비활성화했어요." : "스킬을 활성화했어요.");
            setSelected((current) => current !== selected ? current : action === "delete" ? undefined : { ...selected, enabled: !selected.enabled });
            setReload((r) => r + 1);
          }
        }} />}
    </>
  );
}

export function Skills({ repo }: { repo?: string }) {
  const [agent, setAgent] = useState<string>(AGENTS[0][0]);
  const [editing, setEditing] = useState(false);
  return (
    <div className="space-y-4">
      <Section title={repo ? "저장소 스킬" : "전역 스킬"} desc={repo
        ? "등록된 체크아웃의 스킬을 관리해요. 새 티켓 워크트리에는 기준 브랜치에 반영된 스킬이 들어가요."
        : "대시보드가 실행되는 환경에서 여러 저장소에 걸쳐 사용하는 스킬을 관리해요."}>
        <Row label="에이전트">
          <Select aria-label="에이전트" className="w-full sm:w-60" value={agent} disabled={editing} onChange={(e) => setAgent(e.target.value)}>
            {AGENTS.map(([id, label]) => <option key={id} value={id}>{label}</option>)}
          </Select>
        </Row>
      </Section>
      <SkillInventory key={agent} scope={{ agent, repo }} editing={editing} onEditing={setEditing} />
    </div>
  );
}
