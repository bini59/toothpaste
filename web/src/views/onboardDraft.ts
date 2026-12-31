import type {
  CreateRepoRequest,
  GithubRepo,
  NotionFilters,
  ProjectDraft,
  ProjectDraftCreateRepo,
  ProjectDraftRepo,
  RepoConf,
} from "../types";

export const REPO_ROLES = ["fe", "be", "admin", "app"] as const;
export const NAME_RE = /^[A-Za-z0-9_.-]+$/;
const OWNER_RE = /^[A-Za-z0-9](?:[A-Za-z0-9-]{0,37}[A-Za-z0-9])?$/;
const MAX_REPO_NAME_LEN = 100;
const MAX_DESCRIPTION_LEN = 350;

export function joinClonePath(cloneRoot: string | null | undefined, repoName: string): string {
  const root = (cloneRoot ?? "").trim().replace(/[\\/]+$/, "") || "~/tp-work/repos";
  const cleanName = repoName.trim();
  return cleanName ? `${root}/${cleanName}` : `${root}/<레포 이름>`;
}

export type ClonePreviewBadge = { label: string; status: "info" | "success" | "warning" | "draft" } | null;

export function resolveClonePreviewBadge(opts: {
  mode: "existing" | "create";
  previewPath: string;
  canCheck: boolean;
  previewChecking: boolean;
  previewCheck: { path: string; exists: boolean } | null;
  jobStatus?: "running" | "done" | "exists" | "error" | null;
}): ClonePreviewBadge {
  if (opts.mode === "existing" && opts.jobStatus) {
    if (opts.jobStatus === "exists") return { label: "기존 폴더 재사용", status: "info" };
    if (opts.jobStatus === "done") return { label: "신규 클론", status: "success" };
    if (opts.jobStatus === "running") return { label: "클론 중…", status: "info" };
    return null;
  }
  if (!opts.canCheck) return null;
  if (opts.previewChecking) return { label: "확인 중…", status: "draft" };
  if (opts.previewCheck?.path === opts.previewPath) {
    if (opts.previewCheck.exists) {
      return opts.mode === "existing"
        ? { label: "기존 폴더 재사용", status: "info" }
        : { label: "기존 폴더 있음", status: "warning" };
    }
    return { label: "신규 클론", status: "success" };
  }
  return null;
}

export type ProjectDraftFieldKey =
  | "name"
  | "id"
  | "source"
  | "asanaGid"
  | "notion"
  | "repos"
  | "createRepo";

export const PROJECT_DRAFT_FIELD_LABELS: Record<ProjectDraftFieldKey, string> = {
  name: "프로젝트 이름",
  id: "프로젝트 id",
  source: "작업 소스",
  asanaGid: "Asana 프로젝트",
  notion: "Notion 설정",
  repos: "레포 목록",
  createRepo: "새 GitHub 레포",
};

export interface CreateRepoFormState {
  owner: string;
  name: string;
  description: string;
  isPrivate: boolean;
  initReadme: boolean;
}

export function emptyCreateRepoForm(): CreateRepoFormState {
  return {
    owner: "",
    name: "",
    description: "",
    isPrivate: true,
    initReadme: false,
  };
}

export function createRepoSpecToForm(spec: ProjectDraftCreateRepo | null | undefined): CreateRepoFormState {
  if (!spec) return emptyCreateRepoForm();
  return {
    owner: (spec.owner ?? "").trim(),
    name: (spec.name ?? "").trim(),
    description: (spec.description ?? "").trim(),
    isPrivate: spec.private ?? true,
    initReadme: spec.init_readme ?? false,
  };
}

const ROLE_ALIASES: Record<string, string> = {
  backend: "be",
  frontend: "fe",
};

export function normalizeRole(role: string | null | undefined): string {
  const clean = (role ?? "").trim().toLowerCase();
  const mapped = ROLE_ALIASES[clean] ?? clean;
  return (REPO_ROLES as readonly string[]).includes(mapped) ? mapped : "app";
}

export function validateCreateRepoName(rawName: string, taken: string[]): string {
  const name = rawName.trim();
  if (!name) return "레포 이름을 정해 주세요";
  if (
    !NAME_RE.test(name)
    || name.startsWith("-")
    || name === "."
    || name === ".."
    || name.length > MAX_REPO_NAME_LEN
    || name.toLowerCase().endsWith(".git")
  ) {
    return "영문, 숫자, _ . - 만 써요 (최대 100자, 하이픈 시작/.git 끝 불가)";
  }
  if (taken.includes(name)) return "이미 있는 레포 이름이에요";
  return "";
}

export function validateCreateRepoOwner(rawOwner: string): string {
  const owner = rawOwner.trim();
  if (!owner) return "";
  if (!OWNER_RE.test(owner)) {
    return "owner는 영문, 숫자, - 만 쓸 수 있어요 (1~39자, 시작/끝 하이픈 불가)";
  }
  return "";
}

function hasControlChar(s: string): boolean {
  for (let i = 0; i < s.length; i += 1) {
    const code = s.charCodeAt(i);
    if (code < 32 || code === 127) return true;
  }
  return false;
}

export function validateCreateRepoDescription(rawDescription: string): string {
  const desc = rawDescription.trim();
  if (!desc) return "";
  if (desc.length > MAX_DESCRIPTION_LEN) {
    return `설명은 ${MAX_DESCRIPTION_LEN}자 이내여야 해요`;
  }
  if (hasControlChar(desc)) {
    return "설명에 제어 문자를 넣을 수 없어요";
  }
  return "";
}

export function buildCreateRepoPayload(
  form: CreateRepoFormState,
  taken: string[],
): { ok: true; payload: CreateRepoRequest } | { ok: false; error: string } {
  const nameErr = validateCreateRepoName(form.name, taken);
  if (nameErr) return { ok: false, error: nameErr };
  const ownerErr = validateCreateRepoOwner(form.owner);
  if (ownerErr) return { ok: false, error: ownerErr };
  const descErr = validateCreateRepoDescription(form.description);
  if (descErr) return { ok: false, error: descErr };

  const payload: CreateRepoRequest = {
    name: form.name.trim(),
    private: Boolean(form.isPrivate),
    init_readme: Boolean(form.initReadme),
  };
  const owner = form.owner.trim();
  if (owner) payload.owner = owner;
  const description = form.description.trim();
  if (description) payload.description = description;
  return { ok: true, payload };
}

export function extractOwnerSuggestions(repos: GithubRepo[]): string[] {
  const seen = new Set<string>();
  const out: string[] = [];
  for (const r of repos) {
    const owner = r.full_name.split("/")[0]?.trim();
    if (!owner) continue;
    const key = owner.toLowerCase();
    if (seen.has(key)) continue;
    seen.add(key);
    out.push(owner);
  }
  return out.sort((a, b) => a.localeCompare(b));
}

export function mergeNotionFilters(
  base: NotionFilters,
  patch: Partial<NotionFilters> | null | undefined,
): NotionFilters {
  if (!patch) return base;
  const next: NotionFilters = { ...base, ...patch };
  next.connection_id = typeof patch.connection_id === "string" ? patch.connection_id : base.connection_id;
  next.data_source_id = typeof patch.data_source_id === "string" ? patch.data_source_id : base.data_source_id;
  next.assignee = typeof patch.assignee === "string" && patch.assignee ? patch.assignee : base.assignee;
  if (patch.stage_statuses) {
    next.stage_statuses = { ...base.stage_statuses, ...patch.stage_statuses };
  }
  return next;
}

export interface RegisteredDraftRepo {
  name: string;
  github: string;
  description: string;
  path: string;
  role: string;
  isDefault: boolean;
}

export interface SuggestedDraftRepo {
  github: string;
  name: string;
  description: string;
  role: string;
  isDefault: boolean;
}

export interface SuggestedCreateDraftRepo {
  github: string;
  name: string;
  spec: ProjectDraftCreateRepo;
  role: string;
  isDefault: boolean;
}

function findRegisteredRepoName(
  entry: ProjectDraftRepo,
  configuredRepos: Record<string, RepoConf>,
): string | null {
  const byKey = (entry.repo ?? entry.name ?? "").trim();
  if (byKey && Object.hasOwn(configuredRepos, byKey)) {
    return byKey;
  }
  const gh = (entry.github ?? "").trim().toLowerCase();
  if (gh) {
    for (const [key, conf] of Object.entries(configuredRepos)) {
      if ((conf.github ?? "").trim().toLowerCase() === gh) return key;
    }
  }
  return null;
}

export function partitionDraftRepos(
  draftRepos: ProjectDraftRepo[] | null | undefined,
  configuredRepos: Record<string, RepoConf>,
): { registered: RegisteredDraftRepo[]; suggested: SuggestedDraftRepo[]; createRepos: SuggestedCreateDraftRepo[] } {
  const registered: RegisteredDraftRepo[] = [];
  const suggested: SuggestedDraftRepo[] = [];
  const createRepos: SuggestedCreateDraftRepo[] = [];
  const seenRegistered = new Set<string>();
  const seenSuggested = new Set<string>();
  const seenCreate = new Set<string>();

  for (const entry of draftRepos ?? []) {
    const cr = entry.create_repo;
    if (cr?.name?.trim()) {
      const crName = cr.name.trim();
      const crOwner = (cr.owner ?? "").trim();
      const crGithub = crOwner ? `${crOwner}/${crName}` : crName;
      const crKey = crGithub.toLowerCase();
      if (seenCreate.has(crKey)) continue;
      seenCreate.add(crKey);
      const localName = (entry.repo ?? entry.name ?? crName).trim();
      createRepos.push({
        github: crGithub,
        name: localName,
        spec: {
          owner: crOwner || null,
          name: crName,
          description: (cr.description ?? entry.description ?? null) || null,
          private: cr.private ?? true,
          init_readme: cr.init_readme ?? false,
          role: normalizeRole(cr.role ?? entry.role),
          default: Boolean(cr.default ?? entry.default),
        },
        role: normalizeRole(cr.role ?? entry.role),
        isDefault: Boolean(cr.default ?? entry.default),
      });
      continue;
    }

    const matched = findRegisteredRepoName(entry, configuredRepos);
    if (matched) {
      if (seenRegistered.has(matched)) continue;
      seenRegistered.add(matched);
      const conf = configuredRepos[matched];
      registered.push({
        name: matched,
        github: conf?.github ?? entry.github ?? "",
        description: (conf?.description ?? entry.description ?? "") || "",
        path: conf?.path ?? entry.path ?? "",
        role: normalizeRole(entry.role),
        isDefault: Boolean(entry.default),
      });
      continue;
    }
    const gh = (entry.github ?? "").trim();
    if (!gh) continue;
    const ghKey = gh.toLowerCase();
    if (seenSuggested.has(ghKey)) continue;
    seenSuggested.add(ghKey);
    const derivedName = (entry.name ?? entry.repo ?? gh.split("/")[1] ?? gh).trim();
    suggested.push({
      github: gh,
      name: derivedName,
      description: (entry.description ?? "") || "",
      role: normalizeRole(entry.role),
      isDefault: Boolean(entry.default),
    });
  }

  return { registered, suggested, createRepos };
}

export function resolveDraftCreateRepoSpec(
  draft: ProjectDraft | null | undefined,
  configuredRepos?: Record<string, RepoConf>,
): ProjectDraftCreateRepo | null {
  if (!draft) return null;
  if (draft.create_repo) return draft.create_repo;
  if (!draft.repos?.length) return null;
  const { createRepos } = partitionDraftRepos(draft.repos, configuredRepos ?? {});
  return createRepos[0]?.spec ?? null;
}

export function createRepoSpecKey(spec: ProjectDraftCreateRepo | null | undefined): string {
  if (!spec) return "null";
  return stableJson({
    ...createRepoSpecToForm(spec),
    role: normalizeRole(spec.role),
    default: Boolean(spec.default),
  });
}

export function reconcileDraftAddedRepos<
  T extends { name: string; github: string; description: string; path: string; role: string; registered?: boolean },
>(
  currentAdded: T[],
  registered: RegisteredDraftRepo[],
  existingRepoNames: ReadonlySet<string>,
  replaceRegistered: boolean,
): T[] {
  const base = replaceRegistered ? currentAdded.filter((r) => !r.registered) : [...currentAdded];
  if (!replaceRegistered && registered.length === 0) return currentAdded;
  const have = new Set(base.map((r) => r.name));
  const next: T[] = [...base];
  for (const r of registered) {
    if (have.has(r.name) || existingRepoNames.has(r.name)) continue;
    next.push({
      name: r.name,
      github: r.github,
      description: r.description,
      path: r.path,
      role: r.role,
      registered: true,
    } as T);
    have.add(r.name);
  }
  return next;
}

export function resolveDraftDefaultRepo(
  currentDflt: string,
  nextAdded: readonly { name: string }[],
  registered: readonly RegisteredDraftRepo[],
  existing: { repos: readonly { repo: string }[]; oldDflt: string } | null,
  replaceRegistered: boolean,
): string {
  const explicitDefault = registered.find((r) => r.isDefault)?.name ?? "";
  if (replaceRegistered) {
    if (explicitDefault && nextAdded.some((r) => r.name === explicitDefault)) {
      return explicitDefault;
    }
    if (existing) {
      if (
        currentDflt
        && (existing.repos.some((er) => er.repo === currentDflt) || nextAdded.some((r) => r.name === currentDflt))
      ) {
        return currentDflt;
      }
      return existing.oldDflt;
    }
    if (currentDflt && nextAdded.some((r) => r.name === currentDflt && !registered.some((reg) => reg.name === currentDflt))) {
      return currentDflt;
    }
    return registered[0]?.name ?? nextAdded[0]?.name ?? "";
  }
  const fallback = explicitDefault || (!existing ? registered[0]?.name ?? "" : "");
  return currentDflt || fallback;
}

function stableJson(value: unknown): string {
  if (value === null || value === undefined) return "null";
  if (typeof value !== "object") return JSON.stringify(value);
  if (Array.isArray(value)) return `[${value.map((v) => stableJson(v)).join(",")}]`;
  const rec = value as Record<string, unknown>;
  const keys = Object.keys(rec).filter((k) => rec[k] !== undefined).sort();
  return `{${keys.map((k) => `${JSON.stringify(k)}:${stableJson(rec[k])}`).join(",")}}`;
}

export function canonicalDraftKey(draft: ProjectDraft | null | undefined): string {
  if (!draft) return "";
  return stableJson(draft);
}

function hasField(draft: ProjectDraft | null | undefined, key: keyof ProjectDraft): boolean {
  return Boolean(draft && Object.hasOwn(draft, key) && draft[key] !== undefined);
}

function fieldValueKey(draft: ProjectDraft | null | undefined, field: ProjectDraftFieldKey): string {
  if (!draft) return "__absent__";
  switch (field) {
    case "name":
      return hasField(draft, "name") ? stableJson((draft.name ?? "").trim()) : "__absent__";
    case "id":
      return hasField(draft, "id") ? stableJson((draft.id ?? "").trim()) : "__absent__";
    case "source":
      return hasField(draft, "source") ? stableJson(draft.source ?? null) : "__absent__";
    case "asanaGid":
      return hasField(draft, "asana_gid") ? stableJson((draft.asana_gid ?? "").trim()) : "__absent__";
    case "notion":
      return hasField(draft, "notion") ? stableJson(draft.notion ?? null) : "__absent__";
    case "repos":
      return hasField(draft, "repos") ? stableJson(draft.repos ?? []) : "__absent__";
    case "createRepo":
      return hasField(draft, "create_repo") ? createRepoSpecKey(draft.create_repo) : "__absent__";
  }
}

const ALL_DRAFT_FIELDS: ProjectDraftFieldKey[] = [
  "name",
  "id",
  "source",
  "asanaGid",
  "notion",
  "repos",
  "createRepo",
];

/** Returns the draft fields that were added or changed between prevDraft and nextDraft. */
export function diffProjectDrafts(
  prevDraft: ProjectDraft | null | undefined,
  nextDraft: ProjectDraft | null | undefined,
): ProjectDraftFieldKey[] {
  if (!nextDraft) return [];
  const changed: ProjectDraftFieldKey[] = [];
  for (const field of ALL_DRAFT_FIELDS) {
    const nextKey = fieldValueKey(nextDraft, field);
    if (nextKey === "__absent__") continue;
    if (!prevDraft) {
      if (nextKey !== "null" && nextKey !== '""' && nextKey !== "[]") {
        changed.push(field);
      }
      continue;
    }
    const prevKey = fieldValueKey(prevDraft, field);
    if (prevKey !== nextKey) changed.push(field);
  }
  return changed;
}

/** Splits AI-changed fields into safe (untouched by user) and conflict (already edited by user). */
export function partitionAiDraftFields(
  aiChanged: ProjectDraftFieldKey[],
  dirtyFields: ReadonlySet<ProjectDraftFieldKey>,
): { safe: ProjectDraftFieldKey[]; conflicts: ProjectDraftFieldKey[] } {
  const safe: ProjectDraftFieldKey[] = [];
  const conflicts: ProjectDraftFieldKey[] = [];
  for (const field of aiChanged) {
    if (dirtyFields.has(field)) conflicts.push(field);
    else safe.push(field);
  }
  return { safe, conflicts };
}
