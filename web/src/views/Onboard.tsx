import { useCallback, useEffect, useId, useMemo, useRef, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { AlertTriangle, Check, CheckCircle2, FolderGit2, Plus, RefreshCw, Sparkles, Trash2, Undo2 } from "lucide-react";
import { Badge, Button, Card, Input, SegmentedControl, cn } from "../ui";
import { ConfigError, getJson, postConfig, postJson } from "../api";
import { invalidateConfigQueries } from "../app/query";
import { Select } from "../components/Select";
import type {
  CloneJob,
  ConfigChange,
  CreateRepoResult,
  GithubRepo,
  NotionFilters,
  PathCheck,
  ProjectConf,
  ProjectDraft,
  ProjectDraftCreateRepo,
  ProjectDraftRepo,
  ProjectSource,
  RepoConf,
} from "../types";
import { ChangeTable, Errors } from "./settings/ConfigFeedback";
import { ID_RE, SOURCE_LABEL, slug } from "./settings/projectFields";
import { useConfig } from "./settings/useConfig";
import { emptyNotion, notionError, NotionPreview, NotionSource } from "./NotionSource";
import {
  NAME_RE,
  PROJECT_DRAFT_FIELD_LABELS,
  REPO_ROLES,
  buildCreateRepoPayload,
  canonicalDraftKey,
  createRepoSpecKey,
  createRepoSpecToForm,
  diffProjectDrafts,
  emptyCreateRepoForm,
  extractOwnerSuggestions,
  joinClonePath,
  mergeNotionFilters,
  normalizeRole,
  partitionAiDraftFields,
  partitionDraftRepos,
  reconcileDraftAddedRepos,
  resolveClonePreviewBadge,
  resolveDraftCreateRepoSpec,
  resolveDraftDefaultRepo,
  validateCreateRepoDescription,
  validateCreateRepoName,
  validateCreateRepoOwner,
  type CreateRepoFormState,
  type ProjectDraftFieldKey,
  type SuggestedCreateDraftRepo,
  type SuggestedDraftRepo,
} from "./onboardDraft";

const UNSORTED = "unsorted";

type OnboardLayout = "page" | "panel";

const Hint = ({ children }: { children: React.ReactNode }) => (
  <p className="rounded-lg border border-warning-200 bg-warning-50 p-2 text-xs text-warning-700">{children}</p>
);
const Label = ({ children, highlighted }: { children: React.ReactNode; highlighted?: boolean }) => (
  <span className="mb-1 flex items-center gap-1.5 text-xs font-semibold text-text-muted">
    <span>{children}</span>
    {highlighted && <Badge status="info">AI 변경</Badge>}
  </span>
);

/** a repo the wizard puts in the project: a new one (checked local checkout, registered on save) or an already
 * registered one (registered: true, only linked) + its role */
type NewRepo = { name: string; github: string; description: string; path: string; role: string; registered?: boolean };
type RepoAddMeta = { fromCreate?: boolean; role?: string; isDefault?: boolean };
type CreatedRepoInfo = { github: string; name: string; description: string };

type FormSnapshot = {
  name: string;
  newId: string;
  source: ProjectSource | null;
  asanaGid: string;
  notion: NotionFilters;
  added: NewRepo[];
  dflt: string;
  draftReposSource: ProjectDraftRepo[] | null;
  suggestedRepos: SuggestedDraftRepo[];
  suggestedCreateRepos: SuggestedCreateDraftRepo[];
  draftCreateRepo: { key: string; spec: ProjectDraftCreateRepo } | null;
  dirtyFields: ProjectDraftFieldKey[];
};

/** one GitHub repo -> local checkout (path or clone) OR create a new GitHub repo -> clone -> check-path -> onAdd.
 * Stays mounted while other steps show (clone keeps polling). */
function RepoPicker({
  taken,
  picked,
  cloneRoot,
  compact = false,
  draftCreateRepo = null,
  suggestedPick = null,
  createRepoHighlighted = false,
  onCreateRepoDirty,
  onAdd,
  onPending,
}: {
  taken: string[];
  picked: string[];
  cloneRoot: string;
  compact?: boolean;
  draftCreateRepo?: { key: string; spec: ProjectDraftCreateRepo } | null;
  suggestedPick?: { key: string; repo: SuggestedDraftRepo } | null;
  createRepoHighlighted?: boolean;
  onCreateRepoDirty?: () => void;
  onAdd: (r: Omit<NewRepo, "role">, meta?: RepoAddMeta) => void;
  onPending: (pending: boolean) => void;
}) {
  const ownerListId = useId();
  const checkoutRadioName = useId();
  const [pickerMode, setPickerMode] = useState<"existing" | "create">(draftCreateRepo ? "create" : "existing");
  const [repos, setRepos] = useState<{ repos: GithubRepo[]; error?: string } | null>(null);
  const [q, setQ] = useState("");
  const [gh, setGh] = useState<GithubRepo | null>(null);
  const [pickMeta, setPickMeta] = useState<RepoAddMeta>({});
  const [name, setName] = useState("");
  const [description, setDescription] = useState("");
  const [mode, setMode] = useState<"clone" | "path">("clone");
  const [path, setPath] = useState("");
  const [check, setCheck] = useState<(PathCheck & { path: string }) | null>(null);
  const [job, setJob] = useState<CloneJob | null>(null);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);

  // Create-new-GitHub-repo state
  const [createForm, setCreateForm] = useState<CreateRepoFormState>(() =>
    draftCreateRepo ? createRepoSpecToForm(draftCreateRepo.spec) : emptyCreateRepoForm(),
  );
  const [createMeta, setCreateMeta] = useState<RepoAddMeta>(() =>
    draftCreateRepo ? { role: normalizeRole(draftCreateRepo.spec.role), isDefault: Boolean(draftCreateRepo.spec.default) } : {},
  );
  const [creating, setCreating] = useState(false);
  const [createdRepo, setCreatedRepo] = useState<CreatedRepoInfo | null>(null);
  const [createError, setCreateError] = useState("");
  const [previewCheck, setPreviewCheck] = useState<{ path: string; exists: boolean } | null>(null);
  const [previewChecking, setPreviewChecking] = useState(false);
  const autoAddAfterCreateRef = useRef(false);
  const creatingRef = useRef(false);
  const checkSeqRef = useRef(0);
  const previewSeqRef = useRef(0);
  const lastCreateKeyRef = useRef(draftCreateRepo?.key ?? "");
  const lastSuggestedKeyRef = useRef("");

  const cloning = job?.status === "running";
  const isCreatePending = Boolean(
    createdRepo
    || cloning
    || creating
    || createForm.owner.trim()
    || createForm.name.trim()
    || createForm.description.trim(),
  );
  const isPending = pickerMode === "existing" ? Boolean(gh) : isCreatePending;

  useEffect(() => onPending(isPending), [isPending, onPending]);

  const loadRepos = useCallback((refresh = false) => {
    setRepos(null);
    getJson<typeof repos & object>(`/api/onboard/github-repos${refresh ? "?refresh=1" : ""}`)
      .then(setRepos)
      .catch((e) => setRepos({ repos: [], error: String(e) }));
  }, []);
  useEffect(() => { void loadRepos(); }, [loadRepos]);

  const ownerSuggestions = useMemo(() => extractOwnerSuggestions(repos?.repos ?? []), [repos]);

  const shown = useMemo(() => {
    const t = q.trim().toLowerCase();
    return (repos?.repos ?? [])
      .filter((r) => !picked.includes(r.full_name))
      .filter((r) => !t || r.full_name.toLowerCase().includes(t) || (r.description ?? "").toLowerCase().includes(t))
      .slice(0, 50);
  }, [repos, q, picked]);

  const reset = () => {
    checkSeqRef.current += 1;
    setCheck(null);
    setError("");
    setBusy(false);
  };

  const pick = useCallback((r: GithubRepo, meta: RepoAddMeta = {}) => {
    checkSeqRef.current += 1;
    setGh(r);
    setPickMeta(meta);
    setName(r.full_name.split("/")[1] ?? r.full_name);
    setDescription(r.description ?? "");
    setPath("");
    setJob(null);
    setCheck(null);
    setError("");
    setBusy(false);
  }, []);

  // Apply external create_repo draft updates (and handle clearing to null when AI removes it)
  useEffect(() => {
    if (creating || cloning || createdRepo) return;
    if (!draftCreateRepo) {
      if (lastCreateKeyRef.current !== "") {
        lastCreateKeyRef.current = "";
        setPickerMode("existing");
        setCreateForm(emptyCreateRepoForm());
        setCreateMeta({});
        setCreateError("");
        setJob(null);
        setPath("");
        checkSeqRef.current += 1;
        setCheck(null);
        setError("");
        setBusy(false);
      }
      return;
    }
    if (draftCreateRepo.key === lastCreateKeyRef.current) return;
    lastCreateKeyRef.current = draftCreateRepo.key;
    setPickerMode("create");
    setCreateForm(createRepoSpecToForm(draftCreateRepo.spec));
    setCreateMeta({ role: normalizeRole(draftCreateRepo.spec.role), isDefault: Boolean(draftCreateRepo.spec.default) });
    setCreateError("");
    setJob(null);
    setPath("");
    checkSeqRef.current += 1;
    setCheck(null);
    setError("");
    setBusy(false);
  }, [draftCreateRepo, creating, cloning, createdRepo]);

  // Apply external suggested existing repo selection
  useEffect(() => {
    if (!suggestedPick || suggestedPick.key === lastSuggestedKeyRef.current) return;
    if (creating || cloning || createdRepo) return;
    lastSuggestedKeyRef.current = suggestedPick.key;
    setPickerMode("existing");
    const existingHit = repos?.repos.find(
      (r) => r.full_name.toLowerCase() === suggestedPick.repo.github.toLowerCase(),
    );
    const chosen: GithubRepo = existingHit ?? {
      full_name: suggestedPick.repo.github,
      description: suggestedPick.repo.description || null,
      default_branch: "",
    };
    pick(chosen, { role: suggestedPick.repo.role, isDefault: suggestedPick.repo.isDefault });
    if (suggestedPick.repo.name) setName(suggestedPick.repo.name);
    if (suggestedPick.repo.description) setDescription(suggestedPick.repo.description);
  }, [suggestedPick, repos, creating, cloning, createdRepo, pick]);

  const runCheck = useCallback(async (p: string, githubOverride?: string) => {
    const targetGithub = githubOverride ?? createdRepo?.github ?? gh?.full_name;
    if (!targetGithub) return;
    const seq = ++checkSeqRef.current;
    setBusy(true);
    setError("");
    try {
      // remembers which path it checked: a late answer for an edited path or canceled selection never enables 추가
      const result = await postJson<PathCheck>("/api/onboard/check-path", { path: p, github: targetGithub });
      if (seq !== checkSeqRef.current) return;
      setCheck({ ...result, path: p.trim() });
    } catch (e) {
      if (seq !== checkSeqRef.current) return;
      setError(String(e instanceof Error ? e.message : e));
    } finally {
      if (seq === checkSeqRef.current) setBusy(false);
    }
  }, [createdRepo, gh]);

  const startClone = async (githubOverride?: string, nameOverride?: string) => {
    const targetGithub = githubOverride ?? createdRepo?.github ?? gh?.full_name;
    const targetName = nameOverride ?? createdRepo?.name ?? name;
    if (!targetGithub) return;
    reset();
    const seq = checkSeqRef.current;
    setBusy(true);
    try {
      const j = await postJson<CloneJob>("/api/onboard/clone", { github: targetGithub, name: targetName });
      if (seq !== checkSeqRef.current) return;
      setJob(j);
      setPath(j.path);
      if (j.status === "exists" || j.status === "done") await runCheck(j.path, targetGithub);
    } catch (e) {
      if (seq !== checkSeqRef.current) return;
      setError(String(e instanceof Error ? e.message : e));
    } finally {
      if (seq === checkSeqRef.current) setBusy(false);
    }
  };

  const clearCreate = useCallback(() => {
    checkSeqRef.current += 1;
    // Consume any queued draft keys so adding a repo does not immediately re-open the same draft.
    lastCreateKeyRef.current = draftCreateRepo?.key ?? "";
    lastSuggestedKeyRef.current = suggestedPick?.key ?? "";
    setCreateForm(emptyCreateRepoForm());
    setCreateMeta({});
    setCreatedRepo(null);
    setCreateError("");
    setJob(null);
    setPath("");
    setCheck(null);
    setError("");
    setBusy(false);
    autoAddAfterCreateRef.current = false;
  }, [draftCreateRepo, suggestedPick]);

  const handleCreateAndClone = async () => {
    if (creatingRef.current || creating || cloning || createdRepo) return;
    const built = buildCreateRepoPayload(createForm, taken);
    if (!built.ok) {
      setCreateError(built.error);
      return;
    }
    creatingRef.current = true;
    setCreateError("");
    reset();
    setCreating(true);
    try {
      const res = await postJson<CreateRepoResult>("/api/onboard/create-repo", built.payload);
      const info: CreatedRepoInfo = {
        github: res.github,
        name: built.payload.name,
        description: built.payload.description ?? "",
      };
      setCreatedRepo(info);
      setJob(res.clone);
      setPath(res.path);
      autoAddAfterCreateRef.current = true;
      if (res.clone.status === "exists" || res.clone.status === "done") {
        await runCheck(res.path, info.github);
      }
    } catch (e) {
      setCreateError(String(e instanceof Error ? e.message : e));
    } finally {
      creatingRef.current = false;
      setCreating(false);
    }
  };

  useEffect(() => {
    if (job?.status !== "running") return;
    const targetGithub = createdRepo?.github ?? gh?.full_name;
    let live = true; // a poll answering after the job was dropped must not touch state
    const id = setInterval(async () => {
      try {
        const j = await getJson<CloneJob>(`/api/onboard/clone?id=${job.id}`);
        if (!live || j.status === "running") return;
        setJob(j);
        if (j.status === "done") void runCheck(j.path, targetGithub);
      } catch (e) {
        // only an unknown job (dashboard restarted) ends polling; other errors retry on the next tick
        if (live && e instanceof Error && e.message === "not found") {
          setJob({
            ...job,
            status: "error",
            error: "대시보드가 재시작돼서 클론 상태를 잃었어요. 다시 클론하면 받은 폴더를 확인해요.",
          });
        }
      }
    }, 2000);
    return () => { live = false; clearInterval(id); };
  }, [job, createdRepo, gh, runCheck]);

  // Automatically hand off newly created + cloned + verified repos into the project list so dry_run preview follows smoothly.
  useEffect(() => {
    if (!createdRepo || !autoAddAfterCreateRef.current) return;
    if (cloning || creating) return;
    if (!check?.matches || check.path !== path.trim()) return;
    autoAddAfterCreateRef.current = false;
    const meta: RepoAddMeta = { ...createMeta, fromCreate: true };
    const repoToAdd = {
      name: createdRepo.name,
      github: createdRepo.github,
      description: createdRepo.description,
      path: check.path,
    };
    clearCreate();
    onAdd(repoToAdd, meta);
  }, [createdRepo, cloning, creating, check, path, createMeta, clearCreate, onAdd]);

  const updateCreateField = <K extends keyof CreateRepoFormState>(key: K, value: CreateRepoFormState[K]) => {
    setCreateForm((cur) => ({ ...cur, [key]: value }));
    setCreateError("");
    onCreateRepoDirty?.();
  };

  const nameErr = !name ? "이름을 정해 주세요" : !NAME_RE.test(name) ? "영문, 숫자, _ . - 만 써요" : taken.includes(name) ? "이미 있는 레포 이름이에요" : "";
  const createOwnerErr = createdRepo ? "" : validateCreateRepoOwner(createForm.owner);
  const createNameErr = createdRepo ? "" : validateCreateRepoName(createForm.name, taken);
  const createDescErr = createdRepo ? "" : validateCreateRepoDescription(createForm.description);

  const existingPreviewPath = joinClonePath(cloneRoot, name);
  const createPreviewPath = joinClonePath(cloneRoot, createForm.name);
  const canCheckExistingPreview = pickerMode === "existing" && mode === "clone" && !!gh && !nameErr && !cloning && !job;
  const canCheckCreatePreview = pickerMode === "create"
    && !createdRepo
    && !creating
    && !cloning
    && !!createForm.name.trim()
    && !createNameErr;
  const activePreviewSpec = useMemo(() => {
    if (canCheckExistingPreview && gh) {
      return { path: existingPreviewPath, github: gh.full_name };
    }
    if (canCheckCreatePreview) {
      return { path: createPreviewPath, github: `owner/${createForm.name.trim()}` };
    }
    return null;
  }, [
    canCheckExistingPreview,
    canCheckCreatePreview,
    gh,
    existingPreviewPath,
    createPreviewPath,
    createForm.name,
  ]);

  useEffect(() => {
    if (!activePreviewSpec) {
      previewSeqRef.current += 1;
      setPreviewCheck(null);
      setPreviewChecking(false);
      return;
    }
    const seq = ++previewSeqRef.current;
    setPreviewChecking(true);
    const timer = setTimeout(() => {
      postJson<PathCheck>("/api/onboard/check-path", activePreviewSpec)
        .then((res) => {
          if (seq !== previewSeqRef.current) return;
          setPreviewCheck({ path: activePreviewSpec.path, exists: Boolean(res.exists) });
        })
        .catch(() => {
          if (seq !== previewSeqRef.current) return;
          setPreviewCheck(null);
        })
        .finally(() => {
          if (seq === previewSeqRef.current) setPreviewChecking(false);
        });
    }, 200);
    return () => { clearTimeout(timer); };
  }, [activePreviewSpec]);

  const existingPreviewBadge = resolveClonePreviewBadge({
    mode: "existing",
    previewPath: existingPreviewPath,
    canCheck: canCheckExistingPreview,
    previewChecking,
    previewCheck,
    jobStatus: job?.status ?? null,
  });
  const createPreviewBadge = resolveClonePreviewBadge({
    mode: "create",
    previewPath: createPreviewPath,
    canCheck: canCheckCreatePreview,
    previewChecking,
    previewCheck,
  });

  const ready = !!gh && !nameErr && !cloning && !!check?.matches && check.path === path.trim();
  const clearExisting = () => {
    lastSuggestedKeyRef.current = suggestedPick?.key ?? "";
    setGh(null);
    setPickMeta({});
    setName("");
    setDescription("");
    setPath("");
    setJob(null);
    setQ("");
    reset();
  };
  const addExisting = () => {
    if (!gh) return;
    onAdd({ name, github: gh.full_name, description, path: path.trim() }, pickMeta);
    clearExisting();
  };

  const createReady = !createdRepo && !creating && !cloning && !createOwnerErr && !createNameErr && !createDescErr;
  const createTargetLabel = createForm.owner.trim()
    ? `${createForm.owner.trim()}/${createForm.name.trim() || "<레포 이름>"}`
    : `<내 계정>/${createForm.name.trim() || "<레포 이름>"}`;
  const createdReady = !!createdRepo && !cloning && !!check?.matches && check.path === path.trim();
  const addCreatedManual = () => {
    if (!createdRepo || !check || !createdReady) return;
    const meta: RepoAddMeta = { ...createMeta, fromCreate: true };
    const repoToAdd = {
      name: createdRepo.name,
      github: createdRepo.github,
      description: createdRepo.description,
      path: check.path,
    };
    clearCreate();
    onAdd(repoToAdd, meta);
  };

  return (
    <div className="space-y-3 rounded-lg border border-border p-3">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <SegmentedControl
          aria-label="GitHub 레포 추가 방식"
          size="xs"
          value={pickerMode}
          onChange={(next) => {
            if (cloning || creating || createdRepo) return;
            setPickerMode(next);
            reset();
          }}
          options={[
            { value: "existing", label: "기존 레포 선택", disabled: cloning || creating || !!createdRepo },
            { value: "create", label: "새 GitHub 레포 만들기", disabled: cloning || creating },
          ]}
        />
        {pickerMode === "create" && createRepoHighlighted && <Badge status="info">AI 변경</Badge>}
      </div>

      {pickerMode === "existing" ? (
        <>
          <div className="flex gap-2">
            <Input className="h-9 text-sm" placeholder="owner/repo 또는 설명으로 검색" value={q} onChange={(e) => setQ(e.target.value)} aria-label="GitHub 레포 검색" />
            <Button size="sm" variant="secondary" onClick={() => loadRepos(true)} aria-label="레포 목록 새로고침" title="새로고침"><RefreshCw className="h-4 w-4" /></Button>
          </div>
          {repos?.error && <Hint>GitHub 레포 목록을 못 불러왔어요: {repos.error}</Hint>}
          {!repos ? <p className="text-sm text-text-muted">불러오는 중…</p> : (
            <ul className="max-h-56 divide-y divide-border overflow-auto rounded-lg border border-border" role="listbox" aria-label="GitHub 레포">
              {shown.map((r) => (
                <li key={r.full_name}>
                  <button type="button" role="option" aria-selected={gh?.full_name === r.full_name} disabled={cloning} onClick={() => pick(r)}
                    className={cn("block w-full px-3 py-2 text-left text-sm transition-colors hover:bg-grey-50", gh?.full_name === r.full_name && "bg-primary-50")}>
                    <span className="font-semibold text-text-main">{r.full_name}</span>
                    {r.description && <span className="ml-2 text-xs text-text-muted">{r.description}</span>}
                  </button>
                </li>
              ))}
              {!shown.length && <li className="px-3 py-2 text-sm text-text-muted">맞는 레포가 없어요</li>}
            </ul>
          )}
          {gh && (
            <>
              <div className={cn("grid gap-3", !compact && "sm:grid-cols-2")}>
                <label className="block">
                  <Label>레포 이름</Label>
                  <Input className="h-9 text-sm" value={name} disabled={cloning} onChange={(e) => { setName(e.target.value); if (mode === "clone") { setJob(null); setPath(""); reset(); } }} />
                  {nameErr && <span className="mt-1 block text-xs text-danger-700">{nameErr}</span>}
                </label>
                <label className="block">
                  <Label>설명</Label>
                  <Input className="h-9 text-sm" value={description} onChange={(e) => setDescription(e.target.value)} />
                </label>
              </div>
              <div className="space-y-2">
                <Label>로컬 체크아웃</Label>
                <div className="flex flex-wrap gap-4 text-sm">
                  {(["clone", "path"] as const).map((m) => (
                    <label key={m} className="inline-flex cursor-pointer items-center gap-2">
                      <input type="radio" className="accent-primary" name={checkoutRadioName} checked={mode === m} disabled={cloning} onChange={() => { setMode(m); setPath(""); setJob(null); reset(); }} />
                      {m === "clone" ? "자동 클론" : "기존 경로 입력"}
                    </label>
                  ))}
                </div>
                {mode === "clone" ? (
                  <div className="space-y-2">
                    <div className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-border bg-grey-50 px-3 py-2">
                      <span className="min-w-0 break-all font-mono text-xs text-text-main">
                        {job?.path || existingPreviewPath}
                      </span>
                      {existingPreviewBadge && (
                        <Badge status={existingPreviewBadge.status}>{existingPreviewBadge.label}</Badge>
                      )}
                    </div>
                    <Button size="sm" disabled={busy || !!nameErr} loading={cloning} onClick={() => void startClone()}>
                      {`${gh.full_name} 클론`}
                    </Button>
                    {job?.status === "error" && <pre className="max-h-40 overflow-auto whitespace-pre-wrap rounded-lg bg-danger-50 p-2 text-xs text-danger-700">{job.error}</pre>}
                  </div>
                ) : (
                  <form className="flex gap-2" onSubmit={(e) => { e.preventDefault(); void runCheck(path); }}>
                    <Input className="h-9 font-mono text-sm" placeholder="~/tp-work/repos/my-repo" value={path} aria-label="로컬 경로"
                      onChange={(e) => { setPath(e.target.value); reset(); }} />
                    <Button size="sm" type="submit" className="shrink-0" disabled={busy || !path.trim()}>확인</Button>
                  </form>
                )}
                {error && <Errors errors={[error]} />}
                {check && check.path === path.trim() && (
                  check.matches ? <p className="text-sm text-success-700">git 레포이고 origin이 {gh.full_name}이에요.</p>
                    : <p role="alert" className="text-sm text-danger-700">
                      {!check.exists ? "폴더가 없어요." : !check.is_git ? "git 레포의 최상위 폴더가 아니에요." : `origin이 달라요 (${check.origin ?? "없음"}). 이 경로로는 등록할 수 없어요.`}
                    </p>
                )}
              </div>
              <div className="flex flex-wrap gap-2">
                <Button size="sm" disabled={!ready} onClick={addExisting}><Plus className="h-4 w-4" /> 이 레포 추가</Button>
                <Button size="sm" variant="secondary" disabled={cloning} onClick={clearExisting}>선택 취소</Button>
              </div>
            </>
          )}
        </>
      ) : (
        <div className={cn("space-y-3", createRepoHighlighted && !createdRepo && "rounded-lg border border-primary-300 bg-primary-50 p-2.5 transition-colors")}>
          <div className={cn("grid gap-3", !compact && "sm:grid-cols-2")}>
            <label className="block">
              <Label>owner (개인/조직, 비워 두면 개인 계정)</Label>
              <Input
                className="h-9 text-sm"
                list={ownerListId}
                placeholder="비워 두면 로그인한 개인 계정"
                value={createForm.owner}
                disabled={creating || cloning || !!createdRepo}
                aria-label="새 레포 owner"
                onChange={(e) => updateCreateField("owner", e.target.value)}
              />
              <datalist id={ownerListId}>
                {ownerSuggestions.map((o) => <option key={o} value={o} />)}
              </datalist>
              {createOwnerErr && <span className="mt-1 block text-xs text-danger-700">{createOwnerErr}</span>}
            </label>

            <label className="block">
              <Label>레포 이름</Label>
              <Input
                className="h-9 font-mono text-sm"
                placeholder="my-new-repo"
                value={createForm.name}
                disabled={creating || cloning || !!createdRepo}
                aria-label="새 레포 이름"
                onChange={(e) => updateCreateField("name", e.target.value)}
              />
              {createForm.name && createNameErr && <span className="mt-1 block text-xs text-danger-700">{createNameErr}</span>}
            </label>
          </div>

          <label className="block">
            <Label>설명 (선택)</Label>
            <Input
              className="h-9 text-sm"
              placeholder="레포에 대한 간단한 설명"
              value={createForm.description}
              disabled={creating || cloning || !!createdRepo}
              aria-label="새 레포 설명"
              onChange={(e) => updateCreateField("description", e.target.value)}
            />
            {createDescErr && <span className="mt-1 block text-xs text-danger-700">{createDescErr}</span>}
          </label>

          <div className="flex flex-wrap items-center justify-between gap-3">
            <div className="space-y-1">
              <Label>공개 여부</Label>
              <SegmentedControl
                aria-label="새 레포 공개 여부"
                size="xs"
                value={createForm.isPrivate ? "private" : "public"}
                onChange={(v) => {
                  if (creating || cloning || createdRepo) return;
                  updateCreateField("isPrivate", v === "private");
                }}
                options={[
                  { value: "private", label: "비공개 (private)", disabled: creating || cloning || !!createdRepo },
                  { value: "public", label: "공개 (public)", disabled: creating || cloning || !!createdRepo },
                ]}
              />
            </div>

            <label className="inline-flex cursor-pointer items-center gap-2 text-xs text-text-main">
              <input
                type="checkbox"
                className="h-4 w-4 accent-primary"
                checked={createForm.initReadme}
                disabled={creating || cloning || !!createdRepo}
                onChange={(e) => updateCreateField("initReadme", e.target.checked)}
              />
              README.md로 초기화
            </label>
          </div>

          {!createdRepo ? (
            <div className="space-y-2 rounded-lg border border-border bg-grey-50 p-3">
              <div className="flex flex-wrap items-center gap-2 text-xs text-text-main">
                <Badge status={createForm.isPrivate ? "draft" : "warning"}>
                  {createForm.isPrivate ? "private" : "public"}
                </Badge>
                <span className="break-all font-mono font-semibold">{createTargetLabel}</span>
                {createForm.initReadme && <Badge status="info">README 포함</Badge>}
              </div>
              <div className="flex flex-wrap items-center justify-between gap-2 rounded-md border border-border bg-surface px-2.5 py-1.5">
                <span className="min-w-0 break-all font-mono text-xs text-text-muted">{createPreviewPath}</span>
                {createPreviewBadge && (
                  <Badge status={createPreviewBadge.status}>{createPreviewBadge.label}</Badge>
                )}
              </div>
              {!createForm.isPrivate && (
                <p className="text-xs text-warning-700">공개(public) 레포로 생성돼요. 누구나 코드와 이슈를 볼 수 있어요.</p>
              )}
              {createError && <Errors errors={[createError]} />}
              <div className="flex flex-wrap gap-2">
                <Button size="sm" disabled={!createReady} loading={creating} onClick={() => void handleCreateAndClone()}>
                  새 레포 생성 및 클론 확정
                </Button>
                {isCreatePending && (
                  <Button size="sm" variant="secondary" disabled={creating || cloning} onClick={clearCreate}>
                    선택 취소
                  </Button>
                )}
              </div>
            </div>
          ) : (
            <div className="space-y-2 rounded-lg border border-success-200 bg-success-50 p-3">
              <div className="flex flex-wrap items-center gap-2 text-sm text-success-800">
                <Badge status="success">생성됨</Badge>
                <span className="break-all font-mono font-semibold">{createdRepo.github}</span>
              </div>
              {job && <p className="break-all font-mono text-xs text-text-muted">{job.path}</p>}
              {cloning && <p className="text-xs text-text-main">로컬에 클론하는 중… 완료되면 자동으로 확인하고 추가해요.</p>}
              {busy && !cloning && <p className="text-xs text-text-main">클론된 폴더를 확인하는 중…</p>}
              {job?.status === "exists" && <p className="text-xs text-text-muted">폴더가 이미 있어서 클론하지 않고 확인했어요.</p>}
              {job?.status === "error" && (
                <>
                  <pre className="max-h-40 overflow-auto whitespace-pre-wrap rounded-lg bg-danger-50 p-2 text-xs text-danger-700">{job.error}</pre>
                  <p className="text-xs text-text-muted">GitHub 레포는 이미 생성됐어요. 다시 생성하지 않고 클론만 재시도하거나 경로를 직접 확인해 주세요.</p>
                </>
              )}
              {error && <Errors errors={[error]} />}
              {check && check.path === path.trim() && (
                check.matches ? <p className="text-sm text-success-700">git 레포이고 origin이 {createdRepo.github}이에요.</p>
                  : <p role="alert" className="text-sm text-danger-700">
                    {!check.exists ? "폴더가 없어요." : !check.is_git ? "git 레포의 최상위 폴더가 아니에요." : `origin이 달라요 (${check.origin ?? "없음"}). 이 경로로는 등록할 수 없어요.`}
                  </p>
              )}
              {!cloning && (
                <div className="space-y-2 pt-1">
                  {!busy && !createdReady && (
                    <form className="flex gap-2" onSubmit={(e) => { e.preventDefault(); void runCheck(path, createdRepo.github); }}>
                      <Input className="h-9 font-mono text-sm" placeholder="~/tp-work/repos/my-repo" value={path} aria-label="생성된 레포 로컬 경로"
                        onChange={(e) => { setPath(e.target.value); reset(); }} />
                      <Button size="sm" type="submit" variant="secondary" className="shrink-0" disabled={!path.trim()}>경로 확인</Button>
                    </form>
                  )}
                  <div className="flex flex-wrap gap-2">
                    {createdReady && (
                      <Button size="sm" onClick={addCreatedManual}><Plus className="h-4 w-4" /> 이 레포 추가</Button>
                    )}
                    {!createdReady && (
                      <Button size="sm" variant="secondary" disabled={busy} onClick={() => void startClone(createdRepo.github, createdRepo.name)}>
                        <RefreshCw className="h-3.5 w-3.5" /> 다시 클론
                      </Button>
                    )}
                    <Button size="sm" variant="secondary" onClick={clearCreate}>선택 취소</Button>
                  </div>
                </div>
              )}
            </div>
          )}
        </div>
      )}
    </div>
  );
}

/** 프로젝트 추가 (TP-93): 이름 -> 소스 -> 소스 설정 -> 레포 (여러 개) -> 확인, one step at a time. With projectId only the
 * 레포 step opens: new repos go into that project ("unsorted": registered without a project, 미분류).
 * Every step stays mounted (hidden), so going back keeps what was typed. Saved as one change (/api/config updates).
 *
 * Also supports `initialDraft` (from the global chat `project-draft` block) and `layout="panel"` for side-panel use. */
export function Onboard({
  projectId,
  initialDraft = null,
  layout = "page",
  onCancel,
  onSaved,
}: {
  projectId?: string;
  initialDraft?: ProjectDraft | null;
  layout?: OnboardLayout;
  onCancel?: () => void;
  onSaved: (projectId: string) => void;
}) {
  const queryClient = useQueryClient();
  const { c, error: cErr } = useConfig();
  const isPanel = layout === "panel";
  const sourceRadioName = useId();
  const defaultRepoRadioName = useId();

  const [asana, setAsana] = useState<{ projects: { gid: string; name: string }[]; error?: string } | null>(null);
  const [step, setStep] = useState(0);
  const [name, setName] = useState(() => initialDraft?.name?.trim() ?? "");
  const [newId, setNewId] = useState(() => initialDraft?.id?.trim() ?? "");
  const [source, setSource] = useState<ProjectSource | null>(() => initialDraft?.source ?? null);
  const [asanaGid, setAsanaGid] = useState(() => initialDraft?.asana_gid?.trim() ?? "");
  const [notion, setNotion] = useState<NotionFilters>(() => mergeNotionFilters(emptyNotion, initialDraft?.notion));
  const [added, setAdded] = useState<NewRepo[]>([]);
  const [dflt, setDflt] = useState("");
  const [pending, setPending] = useState(false);
  const [link, setLink] = useState("");
  const [changes, setChanges] = useState<ConfigChange[] | null>(null);
  const [errors, setErrors] = useState<string[]>([]);
  const [busy, setBusy] = useState(false);

  // Draft hydration & AI update protection state (mirrors useRoutineBuilder.ts)
  const [draftReposSource, setDraftReposSource] = useState<ProjectDraftRepo[] | null>(() =>
    initialDraft?.repos ? initialDraft.repos : null,
  );
  const [suggestedRepos, setSuggestedRepos] = useState<SuggestedDraftRepo[]>([]);
  const [suggestedCreateRepos, setSuggestedCreateRepos] = useState<SuggestedCreateDraftRepo[]>([]);
  const [suggestedPick, setSuggestedPick] = useState<{ key: string; repo: SuggestedDraftRepo } | null>(null);
  const [draftCreateRepo, setDraftCreateRepo] = useState<{ key: string; spec: ProjectDraftCreateRepo } | null>(() => {
    const spec = resolveDraftCreateRepoSpec(initialDraft);
    return spec ? { key: "init", spec } : null;
  });
  const [changedFields, setChangedFields] = useState<ProjectDraftFieldKey[]>(() =>
    initialDraft ? diffProjectDrafts(null, initialDraft) : [],
  );
  const [prevFormBeforeAi, setPrevFormBeforeAi] = useState<FormSnapshot | null>(null);
  const [aiNotice, setAiNotice] = useState(() =>
    initialDraft ? "대화에서 가져온 초안을 채웠어요. 값을 확인한 뒤 저장해 주세요." : "",
  );
  const [pendingAiUpdate, setPendingAiUpdate] = useState<{
    draft: ProjectDraft;
    fields: ProjectDraftFieldKey[];
  } | null>(null);
  const [repoActionNotice, setRepoActionNotice] = useState("");

  const dirtyFieldsRef = useRef<Set<ProjectDraftFieldKey>>(new Set());
  const lastAppliedDraftRef = useRef<ProjectDraft | null>(initialDraft ?? null);
  const lastDraftKeyRef = useRef<string>(canonicalDraftKey(initialDraft));
  const draftVersionRef = useRef(0);
  const pickSeqRef = useRef(0);
  const dryRunSeqRef = useRef(0);
  const hydratedReposKeyRef = useRef("");
  const formRef = useRef<FormSnapshot>({
    name,
    newId,
    source,
    asanaGid,
    notion,
    added,
    dflt,
    draftReposSource,
    suggestedRepos,
    suggestedCreateRepos,
    draftCreateRepo,
    dirtyFields: [],
  });
  formRef.current = {
    name,
    newId,
    source,
    asanaGid,
    notion,
    added,
    dflt,
    draftReposSource,
    suggestedRepos,
    suggestedCreateRepos,
    draftCreateRepo,
    dirtyFields: [...dirtyFieldsRef.current],
  };

  const markDirty = useCallback((field: ProjectDraftFieldKey) => {
    dirtyFieldsRef.current.add(field);
    setChangedFields((cur) => (cur.includes(field) ? cur.filter((k) => k !== field) : cur));
  }, []);

  const loadAsana = useCallback((refresh = false) => {
    setAsana(null);
    getJson<typeof asana & object>(`/api/onboard/asana-projects${refresh ? "?refresh=1" : ""}`)
      .then(setAsana)
      .catch((e) => setAsana({ projects: [], error: String(e) }));
  }, []);
  useEffect(() => {
    if (!projectId) loadAsana();
  }, [projectId, loadAsana]);

  const unsorted = projectId === UNSORTED;
  const existing: ProjectConf | null = projectId && !unsorted ? c?.config.project[projectId] ?? null : null;
  // an existing project's default stays unless the owner picks another one here (a project without one keeps none)
  const oldDflt = existing?.repos.find((r) => r.default)?.repo ?? "";
  useEffect(() => { if (oldDflt) setDflt((cur) => cur || oldDflt); }, [oldDflt]);

  const syncDraftRepos = useCallback((
    reposSource: ProjectDraftRepo[],
    configuredRepos: Record<string, RepoConf>,
    options: {
      replaceRegistered: boolean;
      syncCreateRepo: boolean;
      topLevelCreateRepo?: ProjectDraftCreateRepo | null;
    },
  ) => {
    const { registered, suggested, createRepos } = partitionDraftRepos(reposSource, configuredRepos);
    const existingRepoNames = new Set(existing?.repos.map((er) => er.repo) ?? []);
    const nextAdded = reconcileDraftAddedRepos(
      formRef.current.added,
      registered,
      existingRepoNames,
      options.replaceRegistered,
    );
    setSuggestedRepos(suggested);
    setSuggestedCreateRepos(createRepos);
    setAdded(nextAdded);
    setDflt(
      resolveDraftDefaultRepo(
        formRef.current.dflt,
        nextAdded,
        registered,
        existing ? { repos: existing.repos, oldDflt } : null,
        options.replaceRegistered,
      ),
    );
    if (options.syncCreateRepo && !options.topLevelCreateRepo && !dirtyFieldsRef.current.has("createRepo")) {
      const nextSpec = createRepos[0]?.spec ?? null;
      if (createRepoSpecKey(formRef.current.draftCreateRepo?.spec) !== createRepoSpecKey(nextSpec)) {
        if (nextSpec) {
          draftVersionRef.current += 1;
          setDraftCreateRepo({ key: `nested-${draftVersionRef.current}`, spec: nextSpec });
        } else {
          setDraftCreateRepo(null);
        }
      }
    }
  }, [existing, oldDflt]);

  // Hydrate registered repos, suggested existing repos, and nested create_repo entries (TOOTHPASTE-544 schema) once config loads.
  useEffect(() => {
    if (!c || !draftReposSource) return;
    const key = canonicalDraftKey({ repos: draftReposSource });
    if (key === hydratedReposKeyRef.current) return;
    hydratedReposKeyRef.current = key;
    syncDraftRepos(draftReposSource, c.config.repo, {
      replaceRegistered: !dirtyFieldsRef.current.has("repos"),
      syncCreateRepo: true,
      topLevelCreateRepo: lastAppliedDraftRef.current?.create_repo ?? null,
    });
  }, [c, draftReposSource, syncDraftRepos]);

  const applyDraftFields = useCallback((draft: ProjectDraft, fields: ProjectDraftFieldKey[], recordUndo: boolean) => {
    if (!fields.length) return;
    if (recordUndo) setPrevFormBeforeAi(formRef.current);
    const fieldSet = new Set(fields);
    if (fieldSet.has("name")) setName((draft.name ?? "").trim());
    if (fieldSet.has("id")) setNewId((draft.id ?? "").trim());
    if (fieldSet.has("source")) setSource(draft.source ?? null);
    if (fieldSet.has("asanaGid")) setAsanaGid((draft.asana_gid ?? "").trim());
    if (fieldSet.has("notion")) setNotion(mergeNotionFilters(emptyNotion, draft.notion));
    if (fieldSet.has("repos")) {
      const nextRepos = draft.repos ?? [];
      setDraftReposSource(nextRepos);
      if (c) {
        hydratedReposKeyRef.current = canonicalDraftKey({ repos: nextRepos });
        syncDraftRepos(nextRepos, c.config.repo, {
          replaceRegistered: true,
          syncCreateRepo: !fieldSet.has("createRepo"),
          topLevelCreateRepo: draft.create_repo ?? null,
        });
      } else {
        hydratedReposKeyRef.current = "";
      }
    }
    if (fieldSet.has("createRepo")) {
      const nextSpec = resolveDraftCreateRepoSpec(draft, c?.config.repo);
      draftVersionRef.current += 1;
      setDraftCreateRepo(nextSpec ? { key: `ai-${draftVersionRef.current}`, spec: nextSpec } : null);
    }
  }, [c, syncDraftRepos]);

  // Protect user-edited fields when AI sends an updated project-draft.
  useEffect(() => {
    const key = canonicalDraftKey(initialDraft);
    if (!initialDraft || !key || key === lastDraftKeyRef.current) return;
    lastDraftKeyRef.current = key;
    const prevDraft = lastAppliedDraftRef.current;
    const aiChanged = diffProjectDrafts(prevDraft, initialDraft);
    if (!aiChanged.length) {
      lastAppliedDraftRef.current = initialDraft;
      return;
    }
    const { safe, conflicts } = partitionAiDraftFields(aiChanged, dirtyFieldsRef.current);
    // TOOTHPASTE-544 schema uses nested repos[].create_repo (no top-level create_repo).
    if (!prevDraft?.create_repo && !initialDraft.create_repo && dirtyFieldsRef.current.has("createRepo")) {
      const prevCreateKey = createRepoSpecKey(resolveDraftCreateRepoSpec(prevDraft, c?.config.repo));
      const nextCreateKey = createRepoSpecKey(resolveDraftCreateRepoSpec(initialDraft, c?.config.repo));
      if (prevCreateKey !== nextCreateKey && !conflicts.includes("createRepo")) {
        conflicts.push("createRepo");
      }
    }
    lastAppliedDraftRef.current = initialDraft;

    if (safe.length > 0) {
      applyDraftFields(initialDraft, safe, true);
      setChangedFields(safe);
      setAiNotice(`AI가 ${safe.map((k) => PROJECT_DRAFT_FIELD_LABELS[k]).join(", ")} 항목을 초안에 반영했어요.`);
    }
    if (conflicts.length > 0) {
      setPendingAiUpdate((cur) => ({
        draft: initialDraft,
        fields: cur ? [...new Set([...cur.fields, ...conflicts])] : conflicts,
      }));
    }
  }, [initialDraft, c, applyDraftFields]);

  const handleApplyPendingAi = () => {
    if (!pendingAiUpdate) return;
    const { draft, fields } = pendingAiUpdate;
    applyDraftFields(draft, fields, true);
    for (const f of fields) dirtyFieldsRef.current.delete(f);
    setChangedFields((cur) => [...new Set([...cur, ...fields])]);
    setAiNotice(`AI가 제안한 ${fields.map((k) => PROJECT_DRAFT_FIELD_LABELS[k]).join(", ")} 항목을 적용했어요.`);
    setPendingAiUpdate(null);
  };

  const handleDismissPendingAi = () => {
    setPendingAiUpdate(null);
  };

  const handleUndoAi = () => {
    if (!prevFormBeforeAi) return;
    hydratedReposKeyRef.current = prevFormBeforeAi.draftReposSource
      ? canonicalDraftKey({ repos: prevFormBeforeAi.draftReposSource })
      : "";
    dirtyFieldsRef.current = new Set(prevFormBeforeAi.dirtyFields);
    setName(prevFormBeforeAi.name);
    setNewId(prevFormBeforeAi.newId);
    setSource(prevFormBeforeAi.source);
    setAsanaGid(prevFormBeforeAi.asanaGid);
    setNotion(prevFormBeforeAi.notion);
    setAdded(prevFormBeforeAi.added);
    setDflt(prevFormBeforeAi.dflt);
    setDraftReposSource(prevFormBeforeAi.draftReposSource);
    setSuggestedRepos(prevFormBeforeAi.suggestedRepos);
    setSuggestedCreateRepos(prevFormBeforeAi.suggestedCreateRepos);
    setDraftCreateRepo(prevFormBeforeAi.draftCreateRepo);
    setPrevFormBeforeAi(null);
    setChangedFields([]);
    setAiNotice("");
  };

  const pid = projectId ?? (newId || slug(name));
  const idErr = !pid ? "id를 정해 주세요 (영문 소문자, 숫자, -)" : !ID_RE.test(pid) ? "영문 소문자, 숫자, - 로 40자 이내" : pid === UNSORTED || (c && pid in c.config.project) ? "이미 있는 id예요" : "";
  const usedGids = new Set(Object.values(c?.config.project ?? {}).map((p) => p.asana_gid).filter(Boolean));
  const takenRepos = [...Object.keys(c?.config.repo ?? {}), ...added.map((r) => r.name)];
  const rows = [...(existing?.repos.map((r) => ({ repo: r.repo, role: r.role ?? "", old: true })) ?? []), ...added.map((r) => ({ repo: r.name, role: r.role, old: false }))];
  const repoNames = rows.map((r) => r.repo);
  const linkable = Object.keys(c?.config.repo ?? {}).filter((n) => !repoNames.includes(n));
  const repoErr = pending ? "고른 레포를 추가하거나 선택을 취소해 주세요" : !added.length ? "레포를 하나 이상 추가해 주세요" : "";
  const visibleSuggested = suggestedRepos.filter(
    (s) => !added.some((a) => a.github.toLowerCase() === s.github.toLowerCase()),
  );
  const visibleSuggestedCreate = suggestedCreateRepos.filter(
    (s) => !added.some((a) => a.github.toLowerCase() === s.github.toLowerCase() || a.name === s.name),
  );

  const sourceStep = { title: "소스 설정", err: source === "notion" ? notionError(notion) : source === "asana" && !asanaGid ? "Asana 프로젝트를 골라 주세요" : "" };
  const repoStep = { title: "레포", err: repoErr || (!rows.some((r) => r.repo === dflt) ? "기본 레포를 골라 주세요" : "") };
  const steps = projectId
    ? [{ title: "레포", err: repoErr }, { title: "확인", err: "" }]
    : [
      { title: "이름", err: !name.trim() ? "이름을 정해 주세요" : idErr },
      { title: "작업 소스", err: source ? "" : "소스를 골라 주세요" },
      sourceStep, repoStep,
      { title: "확인", err: "" },
    ];
  const last = step === steps.length - 1;
  const confirmBlockers = steps.slice(0, -1).map((s) => s.err).filter(Boolean);

  const updates = () => [
    ...added.filter((r) => !r.registered).map((r) => ({ scope: `repo.${r.name}`, create: true, value: { path: r.path, github: r.github, description: r.description || null } })),
    ...(unsorted ? [] : [{
      scope: `project.${pid}`, create: !existing,
      value: {
        ...(existing ?? {
          name: name.trim(),
          source,
          asana_gid: source === "asana" ? asanaGid : null,
          ...(source === "notion" ? { notion } : {}),
        }),
        repos: rows.map((r) => ({ repo: r.repo, role: r.role, ...(r.repo === dflt ? { default: true } : {}) })),
      },
    }]),
  ];
  const currentUpdates = updates();
  const updatesKey = JSON.stringify(currentUpdates);

  const run = async (dry: boolean) => {
    const seq = ++dryRunSeqRef.current;
    setBusy(true);
    setErrors([]);
    try {
      const r = await postConfig("/api/config", { updates: updates(), dry_run: dry });
      if (dry && seq !== dryRunSeqRef.current) return;
      if (dry) setChanges(r.changes);
      else {
        await invalidateConfigQueries(queryClient, { projects: true, state: true, allRepos: true });
        onSaved(unsorted ? (added[0]?.name ?? "") : pid);
      }
    } catch (e) {
      if (dry && seq !== dryRunSeqRef.current) return;
      setChanges(null);
      setErrors(e instanceof ConfigError ? e.errors : [String(e)]);
    } finally {
      if (!dry || seq === dryRunSeqRef.current) setBusy(false);
    }
  };
  const runRef = useRef(run);
  runRef.current = run;

  const confirmBlockedCount = confirmBlockers.length;
  // the confirm step always shows a fresh dry run of what the other steps hold now (including AI updates while on confirm)
  useEffect(() => {
    void step;
    void updatesKey;
    if (last && confirmBlockedCount === 0) void runRef.current(true);
    else {
      dryRunSeqRef.current += 1;
      setChanges(null);
      setErrors([]);
    }
  }, [step, last, confirmBlockedCount, updatesKey]);

  const addRepo = useCallback((r: NewRepo, meta?: RepoAddMeta) => {
    markDirty("repos");
    setAdded((a) => {
      if (a.some((cur) => cur.name === r.name)) return a;
      return [...a, r];
    });
    if (meta?.isDefault || (!dflt && !existing)) setDflt(r.name);
    if (meta?.fromCreate) {
      setRepoActionNotice(`${r.github} 레포를 생성·클론하고 프로젝트에 추가했어요.`);
      const priorNonRepoErrors = projectId
        ? []
        : steps.slice(0, steps.length - 2).map((s) => s.err).filter(Boolean);
      if (priorNonRepoErrors.length === 0) {
        setStep(steps.length - 1);
      }
    }
  }, [dflt, existing, projectId, steps, markDirty]);

  const setRole = (repo: string, role: string) => {
    markDirty("repos");
    setAdded((a) => a.map((r) => (r.name === repo ? { ...r, role } : r)));
  };
  const remove = (repo: string) => {
    markDirty("repos");
    const next = added.filter((r) => r.name !== repo);
    setAdded(next);
    if (dflt === repo) setDflt(existing ? oldDflt : next[0]?.name ?? "");
  };

  if (!c) return <p className="text-sm text-text-muted">{cErr ? `설정을 불러오지 못했어요: ${cErr}` : "불러오는 중…"}</p>;
  if (projectId && !unsorted && !existing) return <p className="text-sm text-text-muted">설정에 없는 프로젝트예요: {projectId}</p>;

  const isHighlighted = (field: ProjectDraftFieldKey) => changedFields.includes(field);
  const fieldWrap = (field: ProjectDraftFieldKey) =>
    isHighlighted(field) ? "rounded-lg border border-primary-300 bg-primary-50 p-2.5 transition-colors" : "";

  const currentStep = steps[step];
  const pane = (title: string, children: React.ReactNode) => (
    <div hidden={currentStep?.title !== title} className="space-y-3">{children}</div>
  );
  const allowStepJump = isPanel || Boolean(initialDraft);
  const Heading = isPanel ? "h2" : "h1";

  return (
    <div className={cn(isPanel ? "w-full min-w-0 space-y-3" : "max-w-3xl space-y-4")}>
      <div className="flex flex-wrap items-start justify-between gap-2">
        <div className="min-w-0">
          <div className="flex flex-wrap items-center gap-2">
            <Heading className={cn("font-bold text-text-main", isPanel ? "text-base" : "text-xl sm:text-2xl")}>
              {unsorted ? "레포 추가 (미분류)" : existing ? `${existing.name}에 레포 추가` : "새 프로젝트"}
            </Heading>
            {initialDraft && <Badge status="info">AI 초안</Badge>}
          </div>
          <p className={cn("mt-1 text-text-muted", isPanel ? "text-xs" : "text-sm")}>
            {projectId
              ? "레포 선택·생성 후 로컬 경로 확인"
              : "검사·배포·에이전트는 등록 후 설정에서 변경"}
          </p>
        </div>
        {onCancel && <Button size="sm" variant="secondary" onClick={onCancel}>{isPanel ? "닫기" : "취소"}</Button>}
      </div>

      {aiNotice && (
        <div className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-primary-200 bg-primary-50 px-3 py-2 text-xs text-primary-900">
          <div className="flex min-w-0 items-center gap-2 font-medium">
            <CheckCircle2 className="h-4 w-4 shrink-0 text-primary" aria-hidden />
            <span>{aiNotice}</span>
          </div>
          <div className="flex items-center gap-2">
            {prevFormBeforeAi && (
              <Button size="sm" variant="secondary" onClick={handleUndoAi}>
                <Undo2 className="h-3.5 w-3.5" aria-hidden />
                이전 값으로 되돌리기
              </Button>
            )}
            <Button size="sm" variant="secondary" onClick={() => setAiNotice("")}>확인</Button>
          </div>
        </div>
      )}

      {pendingAiUpdate && (
        <div role="alert" className="space-y-2 rounded-lg border border-warning-200 bg-warning-50 px-3 py-2.5 text-xs text-warning-800">
          <div className="flex items-start gap-2">
            <AlertTriangle className="mt-0.5 h-4 w-4 shrink-0 text-warning-600" aria-hidden />
            <p>
              직접 수정한 항목(<strong>{pendingAiUpdate.fields.map((k) => PROJECT_DRAFT_FIELD_LABELS[k]).join(", ")}</strong>)에
              새 AI 초안 제안이 있어요. 내 입력을 유지할까요, 새 제안으로 덮어쓸까요?
            </p>
          </div>
          <div className="flex flex-wrap gap-2">
            <Button size="sm" onClick={handleApplyPendingAi}>AI 제안 적용</Button>
            <Button size="sm" variant="secondary" onClick={handleDismissPendingAi}>내 입력 유지</Button>
          </div>
        </div>
      )}

      <ol className="flex flex-wrap gap-2" aria-label="진행 단계">
        {steps.map((s, i) => {
          const pillClass = cn(
            "inline-flex items-center gap-1.5 rounded-full border px-3 py-1 text-xs",
            i === step ? "border-primary bg-primary-50 font-semibold text-primary-700" : i < step ? "border-border text-text-main" : "border-border text-text-muted",
          );
          const content = (
            <>
              {i < step && !s.err ? <Check className="h-3.5 w-3.5 text-success-700" /> : <span>{i + 1}</span>} {s.title}
            </>
          );
          return (
            <li key={s.title} aria-current={i === step ? "step" : undefined}>
              {allowStepJump ? (
                <button type="button" onClick={() => setStep(i)} className={cn(pillClass, "cursor-pointer transition-colors hover:bg-grey-50")}>
                  {content}
                </button>
              ) : (
                <span className={pillClass}>{content}</span>
              )}
            </li>
          );
        })}
      </ol>

      <Card className={cn("space-y-4", isPanel ? "p-3 sm:p-4" : "p-4 sm:p-5")}>
        {!projectId && pane("이름", (
          <div className={cn("grid gap-3", !isPanel && "sm:grid-cols-2")}>
            <label className={cn("block", fieldWrap("name"))}>
              <Label highlighted={isHighlighted("name")}>프로젝트 이름</Label>
              <Input
                className="h-9 text-sm"
                value={name}
                onChange={(e) => { markDirty("name"); setName(e.target.value); }}
                autoFocus={!isPanel}
              />
            </label>
            <label className={cn("block", fieldWrap("id"))}>
              <Label highlighted={isHighlighted("id")}>id (주소 #projects/&lt;id&gt;, 만든 뒤에는 못 바꿔요)</Label>
              <Input
                className="h-9 font-mono text-sm"
                value={pid}
                onChange={(e) => { markDirty("id"); setNewId(e.target.value); }}
              />
              {name.trim() && idErr && <span className="mt-1 block text-xs text-danger-700">{idErr}</span>}
            </label>
          </div>
        ))}

        {!projectId && pane("작업 소스", (
          <fieldset className={cn("space-y-2", fieldWrap("source"))}>
            <legend className="mb-1 flex items-center gap-1.5 text-sm text-text-muted">
              <span>티켓을 어디서 가져올까요?</span>
              {isHighlighted("source") && <Badge status="info">AI 변경</Badge>}
            </legend>
            {(["asana", "github", "notion", "none"] as const).map((k) => (
              <label key={k} className="flex cursor-pointer items-start gap-2 text-sm">
                <input
                  type="radio"
                  className="mt-1 accent-primary"
                  name={sourceRadioName}
                  checked={source === k}
                  onChange={() => { markDirty("source"); setSource(k); }}
                />
                <span>
                  <span className="font-semibold text-text-main">{k === "github" ? "GitHub 이슈 (tp 라벨)" : SOURCE_LABEL[k]}</span>
                  <span className="block text-xs text-text-muted">
                    {k === "asana" ? "Asana 프로젝트에서 나에게 배정된 작업" : k === "github" ? "프로젝트 레포의 열린 이슈 중 tp 라벨이 붙은 것" : k === "notion" ? "공유한 DB에서 담당자·태그·상태 조건에 맞는 페이지" : "티켓 없이 채팅과 레포 설정만 써요"}
                  </span>
                </span>
              </label>
            ))}
          </fieldset>
        ))}

        {!projectId && pane("소스 설정", source === "asana" ? (
          <div className={cn("space-y-2", fieldWrap("asanaGid"))}>
            {isHighlighted("asanaGid") && <Badge status="info">AI 변경</Badge>}
            {asana?.error && <Hint>Asana 프로젝트 목록을 못 불러왔어요: {asana.error}</Hint>}
            <div className="flex gap-2">
              <Select
                size="sm"
                className="min-w-0 flex-1"
                aria-label="Asana 프로젝트"
                value={asanaGid}
                onChange={(e) => { markDirty("asanaGid"); setAsanaGid(e.target.value); }}
                disabled={!asana}
              >
                <option value="">{asana ? "Asana 프로젝트 고르기" : "불러오는 중…"}</option>
                {(asana?.projects ?? []).filter((p) => p.gid === asanaGid || !usedGids.has(p.gid)).map((p) => <option key={p.gid} value={p.gid}>{p.name}</option>)}
              </Select>
              <Button size="sm" variant="secondary" onClick={() => loadAsana(true)} aria-label="Asana 목록 새로고침" title="새로고침"><RefreshCw className="h-4 w-4" /></Button>
            </div>
            <p className="text-xs text-text-muted">다른 프로젝트에 이미 연결된 Asana 프로젝트는 빠져 있어요.</p>
          </div>
        ) : source === "notion" ? (
          <div className={cn(fieldWrap("notion"))}>
            {isHighlighted("notion") && <div className="mb-1"><Badge status="info">AI 변경</Badge></div>}
            <NotionSource
              projectId={pid}
              value={notion}
              repos={repoNames.length ? repoNames : undefined}
              workTag={c.config.global.asana_tag}
              onChange={(next) => { markDirty("notion"); setNotion(next); }}
            />
          </div>
        ) : source === "github" ? (
          <div className="rounded-lg border border-border bg-grey-50 p-3">
            <div className="flex flex-wrap items-center gap-1.5 text-xs">
              <Badge status="info">라벨: tp</Badge>
              <span className="font-semibold text-text-muted" aria-hidden>+</span>
              <Badge status="draft">열린 이슈</Badge>
              <span className="font-semibold text-text-muted" aria-hidden>→</span>
              <Badge status="info">보드 동기화</Badge>
              <span className="font-semibold text-text-muted" aria-hidden>→</span>
              <Badge status="success">배포 시 자동 닫기</Badge>
            </div>
          </div>
        ) : (
          <p className="text-sm text-text-muted">소스가 없어서 설정할 게 없어요. 다음으로 넘어가요.</p>
        ))}

        {pane("레포", (
          <>
            {repoActionNotice && (
              <div className="flex items-center justify-between gap-2 rounded-lg border border-success-200 bg-success-50 px-3 py-2 text-xs text-success-800">
                <span>{repoActionNotice}</span>
                <Button size="sm" variant="secondary" onClick={() => setRepoActionNotice("")}>확인</Button>
              </div>
            )}

            {(visibleSuggested.length > 0 || visibleSuggestedCreate.length > 0) && (
              <div className={cn("space-y-2 rounded-lg border border-primary-200 bg-primary-50 p-3", isHighlighted("repos") && "border-primary-300")}>
                <div className="flex items-center gap-1.5 text-xs font-semibold text-primary-900">
                  <Sparkles className="h-3.5 w-3.5 text-primary" aria-hidden />
                  <span>AI가 제안한 레포</span>
                  {isHighlighted("repos") && <Badge status="info">AI 변경</Badge>}
                </div>
                <ul className="space-y-1.5">
                  {visibleSuggested.map((s) => (
                    <li key={s.github} className="flex flex-wrap items-center justify-between gap-2 text-xs">
                      <span className="flex min-w-0 items-center gap-1.5">
                        <FolderGit2 className="h-3.5 w-3.5 shrink-0 text-primary-700" aria-hidden />
                        <span className="truncate font-mono font-semibold text-text-main">{s.github}</span>
                        <Badge status="draft">{s.role}</Badge>
                        {s.isDefault && <Badge status="info">기본</Badge>}
                      </span>
                      <Button
                        size="sm"
                        variant="secondary"
                        onClick={() => {
                          pickSeqRef.current += 1;
                          setSuggestedPick({ key: `pick-${pickSeqRef.current}`, repo: s });
                        }}
                      >
                        선택에 채우기
                      </Button>
                    </li>
                  ))}
                  {visibleSuggestedCreate.map((s) => (
                    <li key={`create-${s.github}`} className="flex flex-wrap items-center justify-between gap-2 text-xs">
                      <span className="flex min-w-0 items-center gap-1.5">
                        <Plus className="h-3.5 w-3.5 shrink-0 text-primary-700" aria-hidden />
                        <span className="truncate font-mono font-semibold text-text-main">{s.github}</span>
                        <Badge status="warning">신규 생성</Badge>
                        <Badge status="draft">{s.role}</Badge>
                        {s.isDefault && <Badge status="info">기본</Badge>}
                      </span>
                      <Button
                        size="sm"
                        variant="secondary"
                        onClick={() => {
                          draftVersionRef.current += 1;
                          setDraftCreateRepo({ key: `nested-${draftVersionRef.current}`, spec: s.spec });
                        }}
                      >
                        생성 폼에 채우기
                      </Button>
                    </li>
                  ))}
                </ul>
              </div>
            )}

            {rows.length > 0 && (
              <ul className={cn("divide-y divide-border rounded-lg border border-border", isHighlighted("repos") && "border-primary-300")} aria-label="프로젝트 레포">
                {rows.map((r) => (
                  <li key={r.repo} className="flex flex-wrap items-center gap-2 px-3 py-2 text-sm">
                    <span className="min-w-0 flex-1 truncate font-mono text-text-main">{r.repo}{r.old && <span className="ml-1 font-sans text-xs text-text-muted">(프로젝트에 있음)</span>}</span>
                    {!unsorted && (
                      <>
                        {r.old ? <span className="text-xs text-text-muted">{r.role}</span> : (
                          <Select size="sm" aria-label={`${r.repo} role`} value={r.role} onChange={(e) => setRole(r.repo, e.target.value)}>
                            {REPO_ROLES.map((x) => <option key={x}>{x}</option>)}
                          </Select>
                        )}
                        <label className="inline-flex items-center gap-1 text-xs text-text-muted">
                          <input type="radio" className="accent-primary" name={defaultRepoRadioName} checked={dflt === r.repo} onChange={() => { markDirty("repos"); setDflt(r.repo); }} />
                          기본 레포
                        </label>
                      </>
                    )}
                    {!r.old && (
                      <button type="button" aria-label={`${r.repo} 빼기`} className="rounded p-1 text-text-muted hover:bg-grey-50 hover:text-danger-700" onClick={() => remove(r.repo)}>
                        <Trash2 className="h-4 w-4" />
                      </button>
                    )}
                  </li>
                ))}
              </ul>
            )}
            {!unsorted && <p className="text-xs text-text-muted">기본 레포의 체크아웃에서 채팅이 돌고, 나머지 레포는 함께 열려요.</p>}
            {!unsorted && linkable.length > 0 && (
              <div className="flex flex-wrap items-center gap-2">
                <Select size="sm" aria-label="등록된 레포" value={link} onChange={(e) => setLink(e.target.value)}>
                  <option value="">이미 등록된 레포 넣기…</option>
                  {linkable.map((n) => <option key={n} value={n}>{n}</option>)}
                </Select>
                <Button size="sm" variant="secondary" disabled={!link}
                  onClick={() => {
                    markDirty("repos");
                    addRepo({ name: link, github: c.config.repo[link]?.github ?? "", description: "", path: "", role: "app", registered: true });
                    setLink("");
                  }}>
                  <Plus className="h-4 w-4" /> 넣기
                </Button>
              </div>
            )}
            <RepoPicker
              taken={takenRepos}
              picked={added.map((r) => r.github)}
              cloneRoot={c.config.global.clone_root}
              compact={isPanel}
              draftCreateRepo={draftCreateRepo}
              suggestedPick={suggestedPick}
              createRepoHighlighted={isHighlighted("createRepo")}
              onCreateRepoDirty={() => markDirty("createRepo")}
              onPending={setPending}
              onAdd={(r, meta) => addRepo({ ...r, role: normalizeRole(meta?.role) }, meta)}
            />
          </>
        ))}

        {pane("확인", (
          <>
            {repoActionNotice && (
              <div className="flex items-center justify-between gap-2 rounded-lg border border-success-200 bg-success-50 px-3 py-2 text-xs text-success-800">
                <span>{repoActionNotice}</span>
                <Button size="sm" variant="secondary" onClick={() => setRepoActionNotice("")}>확인</Button>
              </div>
            )}
            {!projectId && (
              <dl className="grid grid-cols-[auto_1fr] gap-x-4 gap-y-1 text-sm">
                <dt className="text-text-muted">이름</dt><dd className="min-w-0 break-all text-text-main">{name || "—"} <span className="font-mono text-xs text-text-muted">({pid || "—"})</span></dd>
                <dt className="text-text-muted">소스</dt><dd className="min-w-0 break-all text-text-main">{source ? SOURCE_LABEL[source] : "—"}{source === "asana" && ` · ${asana?.projects.find((p) => p.gid === asanaGid)?.name ?? asanaGid}`}</dd>
                <dt className="text-text-muted">레포</dt><dd className="min-w-0 break-all font-mono text-text-main">{rows.length ? rows.map((r) => `${r.repo}${r.repo === dflt ? " (기본)" : ""}`).join(", ") : "—"}</dd>
              </dl>
            )}
            {confirmBlockers.length > 0 && (
              <div role="alert" className="space-y-1 rounded-lg border border-warning-200 bg-warning-50 p-3 text-xs text-warning-800">
                <p className="font-semibold">저장하기 전에 아래 항목을 마쳐 주세요.</p>
                <ul className="list-disc pl-4">
                  {confirmBlockers.map((msg) => <li key={msg}>{msg}</li>)}
                </ul>
              </div>
            )}
            {last && !projectId && source === "notion" && confirmBlockers.length === 0 && (
              <NotionPreview projectId={pid} value={notion} repos={repoNames} />
            )}
            <Errors errors={errors} />
            {busy && !changes && confirmBlockers.length === 0 && <p className="text-sm text-text-muted">확인 중…</p>}
            {changes && (
              <>
                <p className="text-sm font-semibold text-text-main">이 {changes.length}개 항목을 저장할까요?</p>
                <ChangeTable changes={changes} />
              </>
            )}
          </>
        ))}

        <div className="flex flex-wrap items-center gap-2 border-t border-border pt-3">
          {step > 0 && <Button size="sm" variant="secondary" disabled={busy} onClick={() => setStep(step - 1)}>이전</Button>}
          {last ? (
            <Button size="sm" disabled={busy || !changes || confirmBlockers.length > 0} onClick={() => run(false)}>저장</Button>
          ) : (
            <Button size="sm" disabled={!!currentStep?.err} onClick={() => setStep(step + 1)}>다음</Button>
          )}
          {!last && currentStep?.err && <span className="text-xs text-text-muted">{currentStep.err}</span>}
          {!projectId && currentStep?.title === "레포" && <span className="text-xs text-text-muted">레포는 몇 개든 추가할 수 있어요.</span>}
        </div>
      </Card>
    </div>
  );
}
