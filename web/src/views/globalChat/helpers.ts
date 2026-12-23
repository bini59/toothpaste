import type { ProjectDraft, ProjectDraftRepo, ProjectSource } from "../../types";
import { slug } from "../settings/projectFields";
import type { GlobalChatConversation, GlobalChatMessage, GlobalChatThread, ParsedProjectDraftBlock } from "./types";

const FENCE_OPEN_RE = /^[ \t]*(`{3,}|~{3,})[ \t]*([^\s`~]*)[ \t]*$/;
const PROJECT_ID_RE = /^[a-z0-9][a-z0-9-]{0,39}$/;
const REPO_KEY_RE = /^[A-Za-z0-9_.-]+$/;
const GITHUB_FULL_RE = /^([A-Za-z0-9](?:[A-Za-z0-9-]{0,38}))\/([A-Za-z0-9._-]{1,100})$/;
const GITHUB_OWNER_RE = /^[A-Za-z0-9](?:[A-Za-z0-9-]{0,38})$/;
const GITHUB_NAME_RE = /^[A-Za-z0-9._-]{1,100}$/;
const VALID_SOURCES = new Set<ProjectSource>(["github", "asana", "notion", "none"]);

const MAX_NAME = 120;
const MAX_DESC = 2000;
const MAX_ROLE = 40;
const MAX_REPO_DESC = 350;

export const GLOBAL_CHAT_EXAMPLES = [
  "등록된 프로젝트와 각 레포의 구성을 간단히 요약해 줘",
  "새 프로젝트 초안을 만들어 줘. 기존 GitHub 레포를 연결하고 싶어",
  "새 GitHub 레포를 만들어서 새 프로젝트로 시작하고 싶어",
  "최근 진행 중인 티켓이나 마일스톤 현황을 프로젝트별로 알려줘",
] as const;

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function readOptionalString(
  raw: unknown,
  field: string,
  maxLen?: number,
): { ok: true; value: string | null } | { ok: false; error: string } {
  if (raw === undefined || raw === null) return { ok: true, value: null };
  if (typeof raw !== "string") return { ok: false, error: `${field}은(는) 문자열 또는 null이어야 해요` };
  const trimmed = raw.trim();
  if (!trimmed) return { ok: true, value: null };
  if (maxLen !== undefined && trimmed.length > maxLen) {
    return { ok: false, error: `${field}은(는) ${maxLen}자 이내여야 해요` };
  }
  return { ok: true, value: trimmed };
}

function readDescription(
  raw: unknown,
  field: string,
  maxLen: number,
): { ok: true; value: string } | { ok: false; error: string } {
  if (raw === undefined || raw === null) return { ok: true, value: "" };
  if (typeof raw !== "string") return { ok: false, error: `${field}은(는) 문자열이어야 해요` };
  const trimmed = raw.trim();
  if (trimmed.length > maxLen) return { ok: false, error: `${field}은(는) ${maxLen}자 이내여야 해요` };
  return { ok: true, value: trimmed };
}

function validateRepoItem(raw: unknown, idx: number): { ok: true; repo: ProjectDraftRepo } | { ok: false; error: string } {
  if (!isRecord(raw)) return { ok: false, error: `repos[${idx}]는 객체여야 해요` };

  const ghRes = readOptionalString(raw.github, `repos[${idx}].github`);
  if (!ghRes.ok) return ghRes;
  const hasGithub = ghRes.value !== null;
  const hasCreate = raw.create_repo !== undefined && raw.create_repo !== null;
  if (hasGithub === hasCreate) {
    return { ok: false, error: `repos[${idx}]에는 github 또는 create_repo 중 정확히 하나가 필요해요` };
  }

  let github: string | undefined;
  let create_repo: ProjectDraftRepo["create_repo"];
  let derivedRepo = "";

  if (hasGithub && ghRes.value !== null) {
    const gh = ghRes.value;
    const m = GITHUB_FULL_RE.exec(gh);
    const owner = m?.[1];
    const repoName = m?.[2];
    if (!owner || !repoName || owner.endsWith("-") || owner.includes("--") || repoName === "." || repoName === "..") {
      return { ok: false, error: `repos[${idx}].github은 owner/name 형식이어야 해요` };
    }
    github = gh;
    derivedRepo = repoName;
  } else {
    if (!isRecord(raw.create_repo)) {
      return { ok: false, error: `repos[${idx}].create_repo는 JSON 객체여야 해요` };
    }
    const cr = raw.create_repo;
    const ownerRes = readOptionalString(cr.owner, `repos[${idx}].create_repo.owner`, 39);
    if (!ownerRes.ok) return ownerRes;
    const owner = ownerRes.value ?? "";
    if (!owner || !GITHUB_OWNER_RE.test(owner) || owner.endsWith("-") || owner.includes("--")) {
      return { ok: false, error: `repos[${idx}].create_repo.owner 형식이 올바르지 않아요` };
    }
    const nameRes = readOptionalString(cr.name, `repos[${idx}].create_repo.name`, 100);
    if (!nameRes.ok) return nameRes;
    const name = nameRes.value ?? "";
    if (!name || name === "." || name === ".." || !GITHUB_NAME_RE.test(name)) {
      return { ok: false, error: `repos[${idx}].create_repo.name 형식이 올바르지 않아요` };
    }
    const descRes = readDescription(cr.description, `repos[${idx}].create_repo.description`, MAX_REPO_DESC);
    if (!descRes.ok) return descRes;
    const isPrivate = cr.private === undefined || cr.private === null ? true : cr.private;
    if (typeof isPrivate !== "boolean") {
      return { ok: false, error: `repos[${idx}].create_repo.private은 true 또는 false여야 해요` };
    }
    create_repo = {
      owner,
      name,
      description: descRes.value,
      private: isPrivate,
    };
    derivedRepo = name;
  }

  const repoKeyRes = readOptionalString(raw.repo, `repos[${idx}].repo`);
  if (!repoKeyRes.ok) return repoKeyRes;
  const repoKey = repoKeyRes.value ?? derivedRepo;
  if (!REPO_KEY_RE.test(repoKey) || repoKey === "." || repoKey === "..") {
    return { ok: false, error: `repos[${idx}].repo 형식이 올바르지 않아요` };
  }

  const roleRes = readOptionalString(raw.role, `repos[${idx}].role`, MAX_ROLE);
  if (!roleRes.ok) return roleRes;
  const role = roleRes.value ?? "app";

  const defaultRaw = raw.default;
  let isDefault = false;
  if (defaultRaw !== undefined && defaultRaw !== null) {
    if (typeof defaultRaw !== "boolean") {
      return { ok: false, error: `repos[${idx}].default는 true 또는 false여야 해요` };
    }
    isDefault = defaultRaw;
  }

  const descRes = readDescription(raw.description, `repos[${idx}].description`, MAX_DESC);
  if (!descRes.ok) return descRes;

  const entry: ProjectDraftRepo = {
    repo: repoKey,
    role,
    default: isDefault,
    description: descRes.value,
    ...(github ? { github } : { create_repo }),
  };
  return { ok: true, repo: entry };
}

/** Validate and normalize a parsed JSON value as a ProjectDraft (matching backend strict=False rules).
 * @testonly */
export function parseProjectDraftObject(raw: unknown): { ok: true; draft: ProjectDraft } | { ok: false; error: string } {
  if (!isRecord(raw)) return { ok: false, error: "프로젝트 초안은 JSON 객체여야 해요" };

  const nameRes = readOptionalString(raw.name, "name", MAX_NAME);
  if (!nameRes.ok) return nameRes;
  if (!nameRes.value) return { ok: false, error: "프로젝트 이름(name)이 필요해요" };
  const name = nameRes.value;

  const idRes = readOptionalString(raw.id, "id");
  if (!idRes.ok) return idRes;
  let id: string;
  if (idRes.value !== null) {
    if (!PROJECT_ID_RE.test(idRes.value) || idRes.value === "unsorted") {
      return { ok: false, error: "id 형식이 올바르지 않아요" };
    }
    id = idRes.value;
  } else {
    // Mirror backend project_slug(name) so inline card active-draft matching stays exact.
    id = slug(name) || "project";
  }

  const descRes = readDescription(raw.description, "description", MAX_DESC);
  if (!descRes.ok) return descRes;

  const sourceRes = readOptionalString(raw.source, "source");
  if (!sourceRes.ok) return sourceRes;
  const sourceRaw = sourceRes.value ?? "none";
  if (!VALID_SOURCES.has(sourceRaw as ProjectSource)) {
    return { ok: false, error: `알 수 없는 source 값이에요: ${sourceRaw}` };
  }
  const source = sourceRaw as ProjectSource;

  const asanaRes = readOptionalString(raw.asana_gid, "asana_gid");
  if (!asanaRes.ok) return asanaRes;
  let asana_gid: string | undefined;
  if (asanaRes.value !== null) {
    if (source !== "asana" || !/^\d+$/.test(asanaRes.value)) {
      return { ok: false, error: "asana_gid는 source가 asana일 때 숫자만 쓸 수 있어요" };
    }
    asana_gid = asanaRes.value;
  }

  const repos: ProjectDraftRepo[] = [];
  if (raw.repos !== undefined && raw.repos !== null) {
    if (!Array.isArray(raw.repos)) return { ok: false, error: "repos는 배열이어야 해요" };
    const seenKeys = new Set<string>();
    const seenGh = new Set<string>();
    for (let i = 0; i < raw.repos.length; i += 1) {
      const checked = validateRepoItem(raw.repos[i], i);
      if (!checked.ok) return checked;
      const r = checked.repo;
      const rKey = r.repo ?? "";
      if (seenKeys.has(rKey)) return { ok: false, error: `중복된 repo 이름이에요: ${rKey}` };
      seenKeys.add(rKey);
      const ghKey = (
        r.github
        ?? (r.create_repo ? `${r.create_repo.owner ?? ""}/${r.create_repo.name}` : "")
      ).toLowerCase();
      if (ghKey && seenGh.has(ghKey)) return { ok: false, error: `중복된 GitHub 레포예요: ${ghKey}` };
      if (ghKey) seenGh.add(ghKey);
      repos.push(r);
    }
    const defaultCount = repos.filter((r) => r.default).length;
    if (defaultCount > 1) return { ok: false, error: "기본 레포는 하나만 지정할 수 있어요" };
    if (repos.length > 0 && defaultCount === 0 && repos[0]) {
      repos[0] = { ...repos[0], default: true };
    }
  }

  const draft: ProjectDraft = {
    id,
    name,
    description: descRes.value,
    source,
    repos,
    ...(asana_gid ? { asana_gid } : {}),
  };
  return { ok: true, draft };
}

/** Extract fenced ```project-draft JSON blocks from assistant markdown (mirrors backend scanner). */
export function parseProjectDraftBlocks(text: string): {
  displayMarkdown: string;
  draftBlocks: ParsedProjectDraftBlock[];
} {
  if (!text) return { displayMarkdown: "", draftBlocks: [] };
  const lines = text.split(/\r?\n/);
  const keptLines: string[] = [];
  const rawBlocks: string[] = [];

  let openMarker: string | null = null;
  let openLang: string | null = null;
  let buf: string[] = [];
  let nonDraftLines: string[] = [];

  for (const line of lines) {
    const m = FENCE_OPEN_RE.exec(line);
    if (m) {
      const marker = m[1] ?? "";
      const lang = (m[2] ?? "").toLowerCase();
      if (!marker) continue;
      if (openMarker === null) {
        if (lang === "project-draft") {
          openMarker = marker;
          openLang = lang;
          buf = [];
          continue;
        }
        openMarker = marker;
        openLang = lang;
        nonDraftLines = [line];
        continue;
      }
      if (lang === "" && marker[0] === openMarker[0] && marker.length >= openMarker.length) {
        if (openLang === "project-draft") {
          rawBlocks.push(buf.join("\n"));
        } else {
          nonDraftLines.push(line);
          keptLines.push(...nonDraftLines);
        }
        openMarker = null;
        openLang = null;
        buf = [];
        nonDraftLines = [];
        continue;
      }
      if (openLang === "project-draft" && lang === "project-draft") {
        // Earlier project-draft fence was never closed; restart from the new opening fence.
        buf = [];
        openMarker = marker;
        openLang = lang;
        continue;
      }
    }

    if (openMarker !== null) {
      if (openLang === "project-draft") {
        buf.push(line);
      } else {
        nonDraftLines.push(line);
      }
    } else {
      keptLines.push(line);
    }
  }

  // Keep unclosed non-draft fences visible; leave unclosed project-draft fences hidden while streaming.
  if (openMarker !== null && openLang !== "project-draft") {
    keptLines.push(...nonDraftLines);
  }

  const parsed: ParsedProjectDraftBlock[] = rawBlocks.map((raw) => {
    const trimmed = raw.trim();
    if (!trimmed) {
      return { rawJson: raw, valid: false, draft: null, isLatest: false, error: "초안 내용이 비어 있어요" };
    }
    let jsonValue: unknown;
    try {
      jsonValue = JSON.parse(trimmed);
    } catch {
      return { rawJson: trimmed, valid: false, draft: null, isLatest: false, error: "JSON 형식이 올바르지 않아요" };
    }
    const checked = parseProjectDraftObject(jsonValue);
    if (!checked.ok) {
      return { rawJson: JSON.stringify(jsonValue, null, 2), valid: false, draft: null, isLatest: false, error: checked.error };
    }
    return {
      rawJson: JSON.stringify(checked.draft, null, 2),
      valid: true,
      draft: checked.draft,
      isLatest: false,
      error: null,
    };
  });

  for (let i = parsed.length - 1; i >= 0; i -= 1) {
    const item = parsed[i];
    if (item?.valid) {
      parsed[i] = { ...item, isLatest: true };
      break;
    }
  }

  const displayMarkdown = keptLines.join("\n").replace(/\n{3,}/g, "\n\n").trim();
  return { displayMarkdown, draftBlocks: parsed };
}

/** Extract the last valid project-draft block from assistant markdown, or null.
 * @testonly */
export function extractLatestProjectDraft(text: string | null | undefined): ProjectDraft | null {
  if (!text) return null;
  const { draftBlocks } = parseProjectDraftBlocks(text);
  for (let i = draftBlocks.length - 1; i >= 0; i -= 1) {
    const item = draftBlocks[i];
    if (item?.valid && item.draft) {
      return item.draft;
    }
  }
  return null;
}

/** Resolve the latest draft key from server draft or message list. */
export function resolveGlobalDraft(
  serverDraft: ProjectDraft | null | undefined,
  messages: readonly GlobalChatMessage[],
): ProjectDraft | null {
  if (serverDraft && typeof serverDraft === "object" && serverDraft.name) {
    return serverDraft;
  }
  for (let i = messages.length - 1; i >= 0; i -= 1) {
    const m = messages[i];
    if (m?.role === "reset") break;
    if (m?.role !== "assistant" || m.failed || !m.text) continue;
    const extracted = extractLatestProjectDraft(m.text);
    if (extracted) return extracted;
  }
  return null;
}

/** Summarize a ProjectDraft for compact inline message cards. */
export function summarizeProjectDraft(draft: ProjectDraft): {
  title: string;
  repoCount: number;
  createRepoCount: number;
} {
  const repos = draft.repos ?? [];
  const createRepoCount = repos.filter((r) => Boolean(r.create_repo?.name?.trim())).length;
  return {
    title: draft.name?.trim() || draft.id?.trim() || "새 프로젝트",
    repoCount: repos.length,
    createRepoCount,
  };
}

/** Separate the single main global conversation from read-only archived conversations. */
export function splitGlobalMainAndArchive(
  conversations: readonly GlobalChatConversation[] | null,
  mainId?: string | null,
): { main: GlobalChatConversation | null; archives: GlobalChatConversation[] } {
  if (!conversations?.length) return { main: null, archives: [] };
  const main =
    (mainId ? conversations.find((c) => c.id === mainId) : undefined) ??
    conversations.find((c) => c.is_main) ??
    null;
  const resolvedMainId = mainId ?? main?.id ?? null;
  const archives = conversations.filter((c) => !c.is_main && c.id !== resolvedMainId);
  return { main, archives };
}

/** Determine whether a draft update should auto-open the desktop panel / mark mobile unread. */
export function evaluateDraftAutoOpen(params: {
  prevConvId: string | null;
  nextConvId: string | null;
  prevDraftKey: string;
  nextDraftKey: string;
}): { shouldOpenDesktop: boolean; shouldMarkMobileUnread: boolean } {
  const { prevConvId, nextConvId, prevDraftKey, nextDraftKey } = params;
  if (!nextConvId || !nextDraftKey) {
    return { shouldOpenDesktop: false, shouldMarkMobileUnread: false };
  }
  // Only auto-open when a draft is newly produced or changed in the active conversation.
  if (prevConvId === nextConvId && nextDraftKey !== prevDraftKey) {
    return { shouldOpenDesktop: true, shouldMarkMobileUnread: true };
  }
  return { shouldOpenDesktop: false, shouldMarkMobileUnread: false };
}

/** Apply a terminal SSE done event onto a cached GlobalChatThread. */
export function applyDoneToGlobalThread(
  thread: GlobalChatThread | null,
  done: {
    conversation_id: string;
    message: {
      id: number;
      role: string;
      text: string | null;
      ts: string;
      agent: string | null;
      failed: boolean;
      finished_at: string | null;
    } | null;
    draft?: unknown;
  },
): GlobalChatThread | null {
  if (!thread || done.conversation_id !== thread.chat.id) return thread;
  let nextMessages = thread.messages;
  let nextChat = thread.chat;
  if (done.message && (done.message.role === "assistant" || done.message.role === "user" || done.message.role === "reset")) {
    const idx = nextMessages.findIndex((m) => m.id === done.message?.id);
    const prevAttachments = idx >= 0 ? (nextMessages[idx]?.attachments ?? []) : [];
    const incoming: GlobalChatMessage = {
      id: done.message.id,
      conversation_id: thread.chat.id,
      role: done.message.role,
      text: done.message.text,
      ts: done.message.ts,
      agent: done.message.agent,
      failed: done.message.failed,
      finished_at: done.message.finished_at,
      attachments: prevAttachments,
    };
    nextMessages = idx >= 0
      ? nextMessages.map((m, i) => (i === idx ? incoming : m))
      : [...nextMessages, incoming];
    if (incoming.finished_at) {
      nextChat = { ...nextChat, updated_at: incoming.finished_at, running: false };
    }
  } else {
    nextChat = { ...nextChat, running: false };
  }
  const hasDraft = Object.hasOwn(done, "draft");
  const nextDraft = hasDraft
    ? (done.draft && typeof done.draft === "object" && !Array.isArray(done.draft)
        ? (done.draft as ProjectDraft)
        : null)
    : thread.draft;
  return {
    ...thread,
    chat: { ...nextChat, draft: nextDraft },
    messages: nextMessages,
    draft: nextDraft,
    busy: null,
  };
}
