import type { ChatConversation } from "./types";

export const PROJECT_MEMORY_MAX_CHARS = 4_000;

export interface ParsedBtwCommand {
  isBtw: boolean;
  question: string;
}

/** Detect whether composer input starts with the /btw slash command and extract the optional question. */
export function parseBtwCommand(raw: string): ParsedBtwCommand {
  const trimmed = raw.trimStart();
  if (!/^\/btw(?=$|\s)/i.test(trimmed)) {
    return { isBtw: false, question: "" };
  }
  return {
    isBtw: true,
    question: trimmed.slice(4).trim(),
  };
}

export interface SnippetPart {
  text: string;
  highlighted: boolean;
}

function decodeHtmlEntities(input: string): string {
  return input
    .replace(/&lt;/g, "<")
    .replace(/&gt;/g, ">")
    .replace(/&quot;/g, '"')
    .replace(/&#39;/g, "'")
    .replace(/&amp;/g, "&");
}

/**
 * Safely parse a server FTS5 snippet containing `<mark>...</mark>` highlights into plain text spans.
 * Never uses dangerouslySetInnerHTML so arbitrary user content stays XSS-safe.
 */
export function parseSearchSnippet(snippet: string): SnippetPart[] {
  if (!snippet) return [];
  const parts: SnippetPart[] = [];
  const re = /<mark>([\s\S]*?)<\/mark>/gi;
  let lastIndex = 0;
  let match: RegExpExecArray | null;
  while ((match = re.exec(snippet)) !== null) {
    if (match.index > lastIndex) {
      const plain = decodeHtmlEntities(snippet.slice(lastIndex, match.index));
      if (plain) parts.push({ text: plain, highlighted: false });
    }
    const marked = decodeHtmlEntities(match[1] ?? "");
    if (marked) parts.push({ text: marked, highlighted: true });
    lastIndex = match.index + match[0].length;
  }
  if (lastIndex < snippet.length) {
    const tail = decodeHtmlEntities(snippet.slice(lastIndex));
    if (tail) parts.push({ text: tail, highlighted: false });
  }
  return parts;
}

export interface MemoryCounterState {
  length: number;
  maxLength: number;
  remaining: number;
  overLimit: boolean;
  ratioLabel: string;
}

/** Compute character usage and limit status for the project memory editor. */
export function memoryCounterState(content: string, maxLength = PROJECT_MEMORY_MAX_CHARS): MemoryCounterState {
  const limit = maxLength > 0 ? maxLength : PROJECT_MEMORY_MAX_CHARS;
  const length = content.length;
  const remaining = limit - length;
  return {
    length,
    maxLength: limit,
    remaining,
    overLimit: remaining < 0,
    ratioLabel: `${length.toLocaleString()} / ${limit.toLocaleString()}자`,
  };
}

/** Separate the single main conversation from legacy read-only archived conversations. */
export function splitMainAndArchive(
  conversations: ChatConversation[] | null,
  mainId?: string | null,
): { main: ChatConversation | null; archives: ChatConversation[] } {
  if (!conversations?.length) return { main: null, archives: [] };
  const main =
    (mainId ? conversations.find((c) => c.id === mainId) : undefined) ??
    conversations.find((c) => c.is_main) ??
    null;
  const resolvedMainId = mainId ?? main?.id ?? null;
  const archives = conversations.filter((c) => !c.is_main && c.id !== resolvedMainId);
  return { main, archives };
}

/** Return true when a drag event carries external files/images rather than plain text or links. */
export function hasDraggedFiles(
  dataTransfer: { types?: ArrayLike<string> | null; files?: ArrayLike<File> | null } | null | undefined,
): boolean {
  if (!dataTransfer) return false;
  if (dataTransfer.types && Array.from(dataTransfer.types).includes("Files")) return true;
  return Boolean(dataTransfer.files && dataTransfer.files.length > 0);
}

/** Return true when a dragleave event actually exits the drop-zone container (avoiding child flicker). */
export function isLeavingDropZone(
  currentTarget: { contains(node: Node | null): boolean },
  relatedTarget: EventTarget | null,
): boolean {
  if (!relatedTarget) return true;
  if (typeof Node !== "undefined" && relatedTarget instanceof Node) {
    return !currentTarget.contains(relatedTarget);
  }
  return true;
}

/** Return true when a native modal `<dialog open>` (e.g. ImageViewer, MemoryModal, ArchiveDrawer) is currently open. */
export function hasOpenModalDialog(doc: Pick<Document, "querySelector"> | undefined = typeof document !== "undefined" ? document : undefined): boolean {
  return Boolean(doc?.querySelector("dialog[open]"));
}
