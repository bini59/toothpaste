import {
  Activity, Armchair, ArrowUpCircle, Brush, ChartNoAxesCombined, CircleHelp, ClipboardList, Flag,
  FolderGit2, GitPullRequest, History as HistoryIcon, Inbox as InboxIcon, LayoutDashboard, ListChecks,
  MessageSquare, Milestone, Minimize2, Package, Plus, Rocket, Scale, ScrollText, Settings as SettingsIcon, Sprout, Timer,
} from "lucide-react";
import { ROLES } from "../lib";
import type { Project } from "../types";

const COMPACTIONS_ROUTE = "metrics/chat-compactions";
export const MONITORING = "모니터링";
export const TABS = {
  inbox: { label: "수신함", icon: InboxIcon, group: null },
  chat: { label: "전체 대화", icon: MessageSquare, group: null },
  board: { label: "보드", icon: LayoutDashboard, group: null },
  milestones: { label: "마일스톤", icon: Milestone, group: null },
  office: { label: "작업실", icon: Armchair, group: null },
  release: { label: "배포", icon: Rocket, group: null },
  automations: { label: "자동화", icon: Timer, group: null },
  gardener: { label: ROLES.gardener.label, icon: Sprout, group: null },
  projects: { label: "프로젝트", icon: FolderGit2, group: null },
  tickets: { label: "전체 티켓", icon: ListChecks, group: null },
  monitoring: { label: MONITORING, icon: Activity, group: null },
  metrics: { label: "지표", icon: ChartNoAxesCombined, group: MONITORING },
  "model-eval": { label: "모델 평가", icon: Scale, group: MONITORING },
  dispatch: { label: ROLES.dispatch.label, icon: ClipboardList, group: MONITORING },
  reviews: { label: ROLES.reviews.label, icon: GitPullRequest, group: MONITORING },
  deploy: { label: ROLES.deploy.label, icon: Package, group: MONITORING },
  cleanup: { label: ROLES.cleanup.label, icon: Brush, group: MONITORING },
  log: { label: "전체 로그", icon: ScrollText, group: MONITORING },
  jobs: { label: "시스템 자동화", icon: Timer, group: MONITORING },
  history: { label: "설정 이력", icon: HistoryIcon, group: MONITORING },
  settings: { label: "설정", icon: SettingsIcon, group: null },
  update: { label: "업데이트", icon: ArrowUpCircle, group: null },
  start: { label: "시작하기", icon: Flag, group: null },
  help: { label: "도움말", icon: CircleHelp, group: null },
} as const;
export type Tab = keyof typeof TABS;

export const PALETTE_TABS = [
  ...Object.entries(TABS).map(([key, t]) => ({ key, ...t })),
  { key: COMPACTIONS_ROUTE, label: "채팅 압축", icon: Minimize2, group: `${MONITORING} → ${TABS.metrics.label}` },
  { key: "automations/runs", label: "자동화 실행 모니터링", icon: Activity, group: TABS.automations.label },
  { key: "automations/new", label: "새 자동화 만들기", icon: Plus, group: TABS.automations.label },
];
export const MONITORING_TABS = PALETTE_TABS.filter((t) => t.group === MONITORING);

const MORE_MENU_TABS = new Set<Tab>([
  "milestones", "gardener", "office", "monitoring", "help", "start", "update",
]);

/** Active item label shown on the sidebar "더보기" trigger (matches desktop `more_menu_active_label`). */
export function moreMenuActiveLabel(tab: Tab): string | null {
  if (tab === "model-eval") return null;
  if (MORE_MENU_TABS.has(tab)) return TABS[tab].label;
  if (TABS[tab].group === MONITORING) return MONITORING;
  return null;
}

/** #tab or #tab/<sub>. Keep the original hash for bookmarks and browser history. */
export function parseHash(hash: string) {
  const route = hash === "#chat-compactions" ? COMPACTIONS_ROUTE : hash.slice(1);
  const [key = "", ...segments] = route.split("/");
  const tab = Object.hasOwn(TABS, key) ? (key as Tab) : "board";
  const view = key === tab && segments[0] ? `${tab}/${segments[0]}` : tab;
  const rawSub = segments.join("/");
  const sub = tab === "projects" || tab === "automations" ? rawSub : decodeSegment(rawSub);
  return { hash, tab, sub, view };
}

function decodeSegment(segment: string) {
  try { return decodeURIComponent(segment); } catch { return segment; }
}

export type AutomationRoute =
  | { section: "list" }
  | { section: "new" }
  | { section: "runs" }
  | { section: "system"; jobId: string }
  | { section: "edit"; routineId: string }
  | { section: "detail"; routineId: string }
  | { section: "run"; routineId: string; runId: number | null; rawRunId: string };

export function parseAutomationSub(sub: string): AutomationRoute {
  if (!sub) return { section: "list" };
  const parts = sub.split("/").map(decodeSegment);
  const [first = "", second = "", third = ""] = parts;
  if (!first) return { section: "list" };
  if (first === "new" && parts.length === 1) return { section: "new" };
  if (first === "runs" && parts.length === 1) return { section: "runs" };
  if (first === "system") return { section: "system", jobId: parts.slice(1).join("/") };
  if (second === "edit" && parts.length === 2) {
    return { section: "edit", routineId: first };
  }
  if (second === "runs" && third) {
    const valid = /^\d+$/.test(third) && Number.isSafeInteger(Number(third)) && Number(third) >= 1;
    return { section: "run", routineId: first, runId: valid ? Number(third) : null, rawRunId: third };
  }
  return { section: "detail", routineId: first };
}

export const routineHref = (id: string) => `#automations/${encodeURIComponent(id)}`;
export const routineEditHref = (id: string) => `#automations/${encodeURIComponent(id)}/edit`;
export const routineRunHref = (routineId: string, runId: number) =>
  `#automations/${encodeURIComponent(routineId)}/runs/${runId}`;

export const globalChatHref = (id?: string) => (id ? `#chat/${encodeURIComponent(id)}` : "#chat");
export function parseGlobalChatSub(sub: string) {
  return { id: sub.trim() };
}

export const gardenerHref = (repo?: string) => (repo ? `#gardener/${encodeURIComponent(repo)}` : "#gardener");
export function parseGardenerSub(sub: string) {
  return { repo: sub.trim() };
}

/** Project subroutes can select a conversation, a blocked ticket, or a repo's settings. */
export const SECTIONS = { chat: "채팅", blocked: "막힘", board: "보드", milestones: "마일스톤", tickets: "전체 티켓", settings: "설정" } as const;
export type ProjectSection = keyof typeof SECTIONS;
export const parseProjectSub = (sub: string) => {
  const [id = "", section = "", conv = "", part = ""] = sub.split("/").map(decodeSegment);
  return { id, section: Object.hasOwn(SECTIONS, section) ? (section as ProjectSection) : ("chat" as const), conv, part };
};
export const projectHref = (id: string, section: ProjectSection = "chat", conv = "", part = "") =>
  `#projects/${encodeURIComponent(id)}/${section}${conv ? `/${encodeURIComponent(conv)}${part ? `/${part}` : ""}` : ""}`;
export const blockedTicketHref = (id: string, gid: string) => projectHref(id, "blocked", gid);
/** before TP-91 the address held a repo name: the project with that repo (a real one before 미분류) */
export const projectOfRepo = (list: Project[], repo: string) =>
  [...list].sort((a, b) => +a.unsorted - +b.unsorted).find((p) => p.repos.some((r) => r.name === repo));

export function routeReplacement({ hash, tab, sub }: ReturnType<typeof parseHash>, projects: Project[] | null) {
  if (tab === "settings" && sub === "history") return "#history"; // TP-168
  if (!hash && projects?.length === 0) return "#start"; // TP-144
  if (tab !== "projects" || !projects) return;
  const { id, section, conv } = parseProjectSub(sub);
  if (!id || projects.some((p) => p.id === id)) return;
  const project = projectOfRepo(projects, id);
  if (project) return projectHref(project.id, section, section === "settings" ? id : conv);
}
