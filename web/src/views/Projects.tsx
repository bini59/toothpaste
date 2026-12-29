import { useEffect, useState } from "react";
import { CircleAlert, FolderGit2, LayoutDashboard, List, MessageSquare, Milestone, Plus, Settings as SettingsIcon, Star } from "lucide-react";
import { Badge, Button, Card, cn } from "../ui";
import { SECTIONS, parseProjectSub, projectHref, projectOfRepo, type ProjectSection } from "../app/navigation";
import { ago, blockedTickets, reposFor, type Index } from "../lib";
import type { Project, State } from "../types";
import { BlockedTickets } from "./BlockedTickets";
import { Board, type BoardActions } from "./Board";
import { List as MilestoneList } from "./Milestones";
import { Onboard } from "./Onboard";
import { ProjectChat } from "./ProjectChat";
import { ProjectSettings } from "./settings/ProjectSettings";
import { SOURCE_LABEL } from "./settings/projectFields";
import { Tickets } from "./Tickets";

export { projectHref } from "../app/navigation";

function Meta({ p }: { p: Project }) {
  return (
    <span className="mt-0.5 flex flex-wrap gap-1 text-[11px] font-normal text-text-muted">
      {p.agent}
      {p.conversations > 0 && <> · 대화 {p.conversations}</>}
      {p.running > 0 && <span className="text-primary-700"> · 답 쓰는 중</span>}
      {p.repo && !p.path_ok && <span className="text-danger-700"> · 경로 없음</span>}
    </span>
  );
}

function SourceBadge({ p }: { p: Project }) {
  if (p.unsorted) return <Badge status="warning">미분류</Badge>;
  return p.source && p.source !== "none" ? <Badge status="draft">{SOURCE_LABEL[p.source]}</Badge> : null;
}

function StarButton({ id, label, on, onStar, className }: { id: string; label: string; on: boolean; onStar: (id: string) => void; className?: string }) {
  return (
    <button type="button" aria-pressed={on} aria-label={on ? `${label} 별표 빼기` : `${label} 별표하기`} title={on ? "별표 빼기" : "별표하면 사이드바에 보여요"}
      onClick={() => onStar(id)}
      className={cn("shrink-0 rounded p-1 transition-colors hover:bg-grey-50", on ? "text-warning-500" : "text-text-muted hover:text-text-main", className)}>
      <Star className={cn("h-4 w-4", on && "fill-current")} />
    </button>
  );
}

type Props = {
  s: State; I: Index; sub: string; onChanged: () => Promise<void>; actions: BoardActions;
  /** /api/projects, loaded by App (the sidebar lists the starred projects too) */
  list: Project[] | null; error: string; onReload: () => Promise<unknown>; starred: string[]; onStar: (id: string) => void;
};

function blockedSettingsHref(project: Project, projects: Project[], s: State, I: Index, gid: string) {
  const ticket = s.tickets.find((t) => t.gid === gid);
  if (ticket?.staging_config_error) {
    const override = s.repos.find((r) => r.name === ticket.repo_override)?.name;
    const mapped = reposFor(s, ticket.project_gid);
    const repo = ticket.stage === "needs_staging"
      ? override ?? (mapped.length === 1 ? mapped[0]?.repo : null)
      : I.runBy[gid]?.at(-1)?.repo;
    if (repo) {
      const owner = project.repos.some((r) => r.name === repo) ? project : projectOfRepo(projects, repo);
      if (owner) return projectHref(owner.id, "settings", repo, "deploy");
    }
  }
  return projectHref(project.id, "settings");
}

export function Projects({ s, I, sub, onChanged, actions, list, error, onReload: load, starred, onStar }: Props) {
  const { id, section, conv, part } = parseProjectSub(sub);
  const [adding, setAdding] = useState<"" | "project" | "repo">("");
  useEffect(() => { void id; void section; setAdding(""); }, [id, section]); // leaving through a project link closes the forms
  const cur = list?.find((p) => p.id === id);
  if (!list) return <p className="text-sm text-text-muted">{error ? `프로젝트를 불러오지 못했어요: ${error}` : "불러오는 중…"}</p>;

  // 프로젝트 추가 wizard (TP-93): a new project, or only its 레포 step for an existing project / 미분류
  const saved = async (pid: string) => {
    await load();
    setAdding("");
    onChanged();
    location.hash = adding === "repo" && cur && !cur.unsorted
      ? projectHref(pid, "settings", conv || cur.repo || "project", "repos")
      : projectHref(pid, "settings");
  };
  if (adding === "repo" || (!cur && (adding === "project" || !list.length))) {
    return (
      <Onboard projectId={adding === "repo" ? cur?.id ?? "unsorted" : undefined}
        onCancel={list.length ? () => setAdding("") : undefined} onSaved={saved} />
    );
  }
  if (!cur) {
    return (
      <div className="space-y-4">
        <div className="flex flex-wrap items-start justify-between gap-2">
          <div>
            <h1 className="text-xl font-bold text-text-main sm:text-2xl">프로젝트</h1>
            <p className="mt-1 text-sm text-text-muted">
              {id ? <span className="text-danger-700">설정에 없는 프로젝트예요: {id}. </span> : null}
              프로젝트마다 에이전트와 채팅하고, 티켓을 보고, 설정을 바꿔요. 프로젝트는 레포 여러 개를 묶어요.
            </p>
          </div>
          <div className="flex gap-2">
            <Button size="sm" variant="secondary" onClick={() => setAdding("repo")}><Plus className="h-4 w-4" /> 레포 추가</Button>
            <Button size="sm" onClick={() => setAdding("project")}><Plus className="h-4 w-4" /> 새 프로젝트</Button>
          </div>
        </div>
        <div className="grid gap-3 sm:grid-cols-2 xl:grid-cols-3">
          {list.map((p) => (
            // the star is a sibling of the link (a button may not sit inside an <a>)
            <div key={p.id} className="relative">
              <a href={projectHref(p.id)} className="block h-full">
                <Card className="h-full p-4 pr-11 transition-colors hover:border-primary">
                  <div className="flex items-center gap-2">
                    <FolderGit2 className="h-4 w-4 shrink-0 text-text-muted" />
                    <span className="truncate text-sm font-bold text-text-main">{p.name}</span>
                    <SourceBadge p={p} />
                    {p.running > 0 && <Badge status="info">답 쓰는 중</Badge>}
                  </div>
                  <p className="mt-1 line-clamp-2 text-xs text-text-muted">{p.description || p.github || "설명 없음"}</p>
                  <p className="mt-1 truncate font-mono text-[11px] text-text-muted" title={p.repos.map((r) => r.name).join(", ")}>
                    {p.repos.length ? p.repos.map((r) => r.name).join(" · ") : "레포 없음"}
                  </p>
                  <Meta p={p} />
                  {p.last_at && <p className="mt-1 text-[11px] text-text-muted">마지막 대화 {ago(p.last_at)}</p>}
                </Card>
              </a>
              <StarButton id={p.id} label={p.name} on={starred.includes(p.id)} onStar={onStar} className="absolute right-3 top-3" />
            </div>
          ))}
        </div>
      </div>
    );
  }

  const blocked = blockedTickets(s, I, cur);
  const selectedRun = conv ? I.runBy[conv]?.at(-1) : undefined;
  const activeRunId = selectedRun && selectedRun.state === "active" ? selectedRun.id : null;
  const activeRunTerminal = activeRunId != null ? (selectedRun?.terminal ?? null) : null;
  const activeRunStall = activeRunId != null ? (selectedRun?.stall ?? null) : null;
  const activeRunBlockReason = activeRunId != null ? (selectedRun?.block_reason ?? null) : null;
  const full = section === "chat" || section === "blocked";
  const tab = (k: ProjectSection, Icon: typeof MessageSquare, label: string = SECTIONS[k]) => (
    <a href={projectHref(cur.id, k)} aria-current={section === k ? "page" : undefined}
      className={cn("-mb-px inline-flex items-center gap-1.5 whitespace-nowrap border-b-2 px-2 pb-2 text-sm transition-colors sm:px-3",
        section === k ? "border-primary font-semibold text-primary-700" : "border-transparent text-text-muted hover:text-text-main")}>
      <Icon className="h-4 w-4" aria-hidden /> {label}
    </a>
  );
  const small = [cur.description, cur.repos.map((r) => r.name).join(", "), cur.path].filter(Boolean);
  return (
    <div className={cn("min-w-0", full ? "flex min-h-0 flex-1 flex-col" : "space-y-4")}>
      {/* one line: name + star + tabs; description and repos stay as small print (full text in the tooltip) */}
      <div className={cn("flex flex-wrap items-end gap-x-4 gap-y-1 border-b border-border", full && "px-4 pt-4 sm:px-6")}>
        <div className="flex min-w-0 items-center gap-1 pb-2">
          <h1 className="truncate text-lg font-bold text-text-main">{cur.name}</h1>
          <SourceBadge p={cur} />
          <StarButton id={cur.id} label={cur.name} on={starred.includes(cur.id)} onStar={onStar} />
        </div>
        <nav aria-label="프로젝트 메뉴" className="flex flex-wrap gap-1">
          {tab("chat", MessageSquare)}
          {blocked.length > 0 && tab("blocked", CircleAlert, `막힘 ${blocked.length}`)}
          {tab("board", LayoutDashboard)}
          {tab("milestones", Milestone)}
          {tab("tickets", List)}
          {tab("settings", SettingsIcon)}
        </nav>
        <p title={small.join("\n")} className="min-w-0 flex-1 truncate pb-2 text-xs text-text-muted sm:text-right">
          {!cur.repo ? <span className="text-danger-700">레포가 없어서 채팅할 수 없어요 · </span>
            : !cur.path_ok && <span className="text-danger-700">기본 레포 체크아웃 경로가 없어서 채팅할 수 없어요 · </span>}
          {small.join(" · ")}
        </p>
      </div>
      {section === "settings" ? (
        <ProjectSettings project={cur} s={s} repoParam={conv} part={part} onRegister={() => setAdding("repo")}
          onChanged={() => { load(); onChanged(); }} onDeleted={() => { location.hash = "#projects"; }} />
      ) : section === "board" ? (
        <Board s={s} I={I} project={cur} projects={list} actions={actions} />
      ) : section === "milestones" ? (
        <MilestoneList s={s} I={I} project={cur} />
      ) : section === "tickets" ? (
        <Tickets s={s} I={I} project={cur} />
      ) : section === "blocked" ? (
        <BlockedTickets
          key={cur.id}
          project={cur}
          tickets={blocked}
          gid={conv}
          settingsHref={blockedSettingsHref(cur, list, s, I, conv)}
          onChanged={onChanged}
          activeRunId={activeRunId}
          activeRunTerminal={activeRunTerminal}
          activeRunStall={activeRunStall}
          activeRunBlockReason={activeRunBlockReason}
        />
      ) : (
        <ProjectChat key={cur.id} project={cur} conv={conv} onChanged={load} />
      )}
    </div>
  );
}
