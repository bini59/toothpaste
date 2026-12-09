import { useMemo, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { Plus, Trash2 } from "lucide-react";
import { Button, Input, cn } from "../../ui";
import { ConfigError, postConfig } from "../../api";
import { projectHref } from "../../app/navigation";
import { invalidateConfigQueries } from "../../app/query";
import { ConfirmButton } from "../../components/ConfirmButton";
import { Select } from "../../components/Select";
import { Table } from "../../components/Table";
import type { ConfigState, Project, ProjectConf, ProjectSource, State } from "../../types";
import { emptyNotion, notionError, NotionSource } from "../NotionSource";
import { useInstructionFileEditor } from "./AgentInstructions";
import { Errors } from "./ConfigFeedback";
import { Block, Check, Key, Row, Section, inputCls, selectCls } from "./Form";
import { History } from "./History";
import { SOURCE_LABEL } from "./projectFields";
import { REPO_SECTIONS, RepoSettings } from "./RepoSettings";
import { SaveBar } from "./SaveBar";
import { Sectioned, sectionOf, type SectionDef, type SectionGroup } from "./Sectioned";
import { ConfigLoading, useConfig, useConfigDraft, useProjectHistory } from "./useConfig";
import { same, text } from "./values";

const EMPTY: ProjectConf = { name: "", source: "none", asana_gid: null, repos: [] };

const PROJECT_SECTIONS: SectionDef[] = [
  ["general", "일반", ["name"]],
  ["repos", "레포", ["repos"]],
  ["source", "티켓 출처", ["source", "asana_gid", "notion"]],
  ["history", "이력", []],
];
const DANGER_SECTIONS: SectionDef[] = [
  ["delete", "프로젝트 삭제", []],
];

type Props = {
  project: Project; s: State; repoParam: string; part: string;
  onChanged: () => void; onRegister: () => void; onDeleted: () => void;
};

function ProjectEditor({ project, c, s, repoParam, part, onReload, onRegister, onDeleted }: Omit<Props, "onChanged"> & {
  c: ConfigState; onReload: () => void;
}) {
  const { id, unsorted } = project;
  const orig = (unsorted ? EMPTY : c.config.project[id]) ?? EMPTY;
  const { draft: d, edit: set, reset } = useConfigDraft(orig);
  const [add, setAdd] = useState("");
  const [delErr, setDelErr] = useState("");
  const repos = project.repos.filter(({ name }) => c.config.repo[name]);
  const requestedRepo = repos.find(({ name }) => name === repoParam)?.name;
  const repo = requestedRepo ?? repos[0]?.name;
  const defaultRepo = repos.find((r) => r.default)?.name;
  const repoSection = repo ? sectionOf(REPO_SECTIONS, part) : "";
  const projectSection = unsorted ? "" : sectionOf(PROJECT_SECTIONS, part) || sectionOf(DANGER_SECTIONS, part);
  const cur = projectSection || repoSection;
  const shown = cur || (repo && (requestedRepo || unsorted) ? "basics" : unsorted ? "" : "general");
  const instructionFile = useInstructionFileEditor(!!repo && shown === "agent", repo);
  const href = (key: string) => projectHref(id, "settings", key ? repo ?? "project" : requestedRepo, key);
  const saveError = d.source === "notion" ? notionError(d.notion ?? emptyNotion) : "";
  // Asana projects another tp project already links are not offered again
  const usedGids = new Set(Object.entries(c.config.project).filter(([k]) => k !== id).map(([, p]) => p.asana_gid).filter(Boolean));
  const free = Object.keys(c.config.repo).filter((n) => !d.repos.some((r) => r.repo === n));
  // before TP-91 a project's history was recorded under its Asana gid
  const historyScopes = useMemo(
    () => [`project:${id}`, ...(orig.asana_gid ? [`project:${orig.asana_gid}`] : [])],
    [id, orig.asana_gid],
  );
  const { rows: hist, loading: histLoading, error: histErr } = useProjectHistory(historyScopes, !unsorted && shown === "history");
  const remove = async () => {
    setDelErr("");
    try { await postConfig("/api/config", { scope: `project.${id}`, value: null }); onDeleted(); onReload(); } catch (e) { setDelErr(e instanceof ConfigError ? e.errors.join("; ") : String(e)); }
  };
  const projectContent = <>
    {shown === "general" && (
      <Section title="일반">
        <Row label="이름">
          <Input className={inputCls} value={d.name} onChange={(e) => set((x) => void (x.name = e.target.value))} />
        </Row>
        <Row label="id" desc="주소(#projects/<id>)에 쓰여요. 만든 뒤에는 바꿀 수 없어요">
          <Input className={cn(inputCls, "font-mono")} value={id} disabled />
        </Row>
      </Section>
    )}
    {shown === "repos" && (
      <Section title="레포" desc="한 레포를 여러 프로젝트에 넣을 수 있어요.">
        <Block>
          {d.repos.length ? (
            <Table head={["레포", "role", "기본 레포", ""]}>
              {d.repos.map((r, i) => (
                <tr key={r.repo}>
                  <td className="font-mono text-xs">{r.repo}</td>
                  <td>
                    <Input aria-label="role" className={cn(inputCls, "w-28")} value={text(r.role)} onChange={(e) => set((x) => { const repoItem = x.repos[i]; if (repoItem) repoItem.role = e.target.value; })} />
                  </td>
                  <td>
                    {/* one default per project: the chat runs in its checkout, the others are opened with it */}
                    <Check label="기본" checked={!!r.default} onChange={(v) => set((x) => x.repos.forEach((rr, j) => { if (j === i && v) rr.default = true; else delete rr.default; }))} />
                  </td>
                  <td className="text-right">
                    <Button size="sm" variant="secondary" aria-label={`${r.repo} 빼기`} onClick={() => set((x) => void x.repos.splice(i, 1))}>
                      <Trash2 className="h-4 w-4" />
                    </Button>
                  </td>
                </tr>
              ))}
            </Table>
          ) : (
            <p className="text-sm text-text-muted">아직 레포가 없어요.</p>
          )}
        </Block>
        <Row group label="등록된 레포 추가" desc="이미 등록된 레포를 이 프로젝트에 연결해요. 처음 넣는 레포가 기본 레포가 돼요.">
          <div className="flex items-center gap-2">
            <Select className="h-9 min-w-0 flex-1 sm:max-w-72" value={free.includes(add) ? add : ""} disabled={!free.length}
              onChange={(e) => setAdd(e.target.value)} aria-label="등록된 레포 고르기">
              <option value="">{free.length ? "레포 고르기…" : "추가할 등록 레포가 없어요"}</option>
              {free.map((n) => <option key={n} value={n}>{n}</option>)}
            </Select>
            <Button size="sm" variant="secondary" disabled={!free.includes(add)}
              onClick={() => { set((x) => void x.repos.push({ repo: add, role: "app", ...(x.repos.some((r) => r.default) ? {} : { default: true }) })); setAdd(""); }}>
              <Plus className="h-4 w-4" /> 추가
            </Button>
          </div>
        </Row>
        <Row group label="새 레포 등록" desc="GitHub에서 레포를 골라 등록하고 이 프로젝트에 연결해요.">
          <Button size="sm" variant="secondary" onClick={onRegister}><Plus className="h-4 w-4" /> GitHub에서 새 레포 등록</Button>
        </Row>
      </Section>
    )}
    {shown === "source" && (
      <Section title="티켓 출처">
        <Row label="티켓 출처">
          <Select className={selectCls} value={d.source} onChange={(e) => set((x) => {
            x.source = e.target.value as ProjectSource;
            if (x.source !== "asana") x.asana_gid = null;
            if (x.source !== "notion") delete x.notion;
          })}>
            {Object.entries(SOURCE_LABEL).map(([k, l]) => <option key={k} value={k}>{l}</option>)}
          </Select>
        </Row>
        {d.source === "asana" && (
          <Row label="Asana 프로젝트">
            <Select className={selectCls} value={d.asana_gid ?? ""} onChange={(e) => set((x) => void (x.asana_gid = e.target.value || null))}>
              <option value="">고르세요…</option>
              {Object.entries(c.projects).filter(([g]) => g === d.asana_gid || !usedGids.has(g)).map(([g, n]) => <option key={g} value={g}>{n} ({g})</option>)}
            </Select>
          </Row>
        )}
        {d.source === "github" && <Block>
          <p className="text-sm text-text-muted">이 프로젝트에 연결된 레포의 열린 이슈 중 <Key k="tp" /> 라벨이 붙은 이슈를 가져와요.</p>
        </Block>}
        {d.source === "notion" && <NotionSource projectId={id} value={d.notion ?? emptyNotion} repos={d.repos.map((r) => r.repo)}
          workTag={c.config.global.asana_tag} onChange={(v) => set((x) => { x.notion = v; })} />}
      </Section>
    )}
    {shown === "history" && (
      <Section title="이력">
        <Block>
          {histErr ? <p className="text-sm text-text-muted">이력을 불러오지 못했어요: {histErr}</p>
            : histLoading && !hist ? <p className="text-sm text-text-muted">불러오는 중…</p>
            : <History rows={hist ?? []} />}
        </Block>
      </Section>
    )}
    {shown === "delete" && (
      <Section title="프로젝트 삭제" desc="레포와 레포별 설정, 티켓은 그대로예요. 다른 프로젝트에 없는 레포는 미분류로 가요.">
        <Block>
          {delErr && <div className="mb-2"><Errors errors={[delErr]} /></div>}
          <ConfirmButton size="sm" variant="secondary" className="text-danger-700" confirmLabel="삭제" onConfirm={remove}
            message="이 프로젝트를 지울까요? 레포와 레포별 설정, 티켓은 그대로예요. 다른 프로젝트에 없는 레포는 미분류로 가요.">
            <Trash2 className="h-4 w-4" /> 프로젝트 삭제
          </ConfirmButton>
        </Block>
      </Section>
    )}
  </>;
  const render = (repoValues?: Pick<SectionGroup, "draft" | "original">, repoContent?: React.ReactNode) => {
    const groups: SectionGroup[] = [];
    if (!unsorted) groups.push({ label: "프로젝트", defs: PROJECT_SECTIONS, draft: d, original: orig });
    if (repoValues) groups.push({
      label: "레포별 설정", defs: REPO_SECTIONS, ...repoValues,
      before: <div className="px-3 pb-2">
        <Select size="sm" className="w-full" aria-label="설정할 레포" title={repo} value={repo} onChange={(e) => {
          location.hash = projectHref(id, "settings", e.target.value, repoSection || "basics");
        }}>
          {repos.map(({ name }) => <option key={name} value={name}>{name === defaultRepo ? "기본 · " : ""}{name}</option>)}
        </Select>
      </div>,
    });
    if (!unsorted) groups.push({ label: "위험", defs: DANGER_SECTIONS, draft: d, original: orig });
    return (
      <Sectioned label="설정 목록" groups={groups} cur={cur} shown={shown} href={href}>
        {projectContent}
        {repoContent}
        {["general", "repos", "source"].includes(shown) && (
          <SaveBar dirty={!same(d, orig)} onReset={reset} onSaved={onReload}
            run={(dry) => saveError ? Promise.reject(new ConfigError(saveError, [saveError])) : postConfig("/api/config", { scope: `project.${id}`, value: d, dry_run: dry })} />
        )}
      </Sectioned>
    );
  };
  return (
    <div className="space-y-4">
      {unsorted && <p className="text-sm text-text-muted">어느 프로젝트에도 속하지 않은 레포예요. 새 프로젝트를 만들거나 기존 프로젝트 설정에서 레포를 추가하면 여기서 빠져요.</p>}
      {repo ? (
        <RepoSettings key={repo} name={repo} c={c} s={s} shown={shown} isDefault={repo === defaultRepo}
          instructionFile={instructionFile} onReload={onReload}>
          {render}
        </RepoSettings>
      ) : render()}
    </div>
  );
}

/** 프로젝트 > <id> > 설정 */
export function ProjectSettings({ onChanged, ...props }: Props) {
  const queryClient = useQueryClient();
  const { c, error } = useConfig();
  const { id, unsorted } = props.project;
  if (!c) return <ConfigLoading error={error} />;
  if (!unsorted && !c.config.project[id]) return <p className="text-sm text-text-muted">설정에 없는 프로젝트예요: {id}</p>;
  return (
    <ProjectEditor
      key={id}
      {...props}
      c={c}
      onReload={() => {
        void invalidateConfigQueries(queryClient, { projects: true, state: true });
        onChanged();
      }}
    />
  );
}
