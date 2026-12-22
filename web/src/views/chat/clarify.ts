interface ClarifyOption {
  label: string;
  description?: string;
  recommended: boolean;
}

export interface ClarifyQuestion {
  id: string;
  question: string;
  multi: boolean;
  allow_custom: boolean;
  options: ClarifyOption[];
}

export interface ClarifyBlock {
  title: string;
  questions: ClarifyQuestion[];
}

export interface ClarifyQuestionAnswer {
  selected: string[];
  custom: string;
}

export type ClarifyAnswerMap = Record<string, ClarifyQuestionAnswer>;

/** @testonly */
export const DEFAULT_CLARIFY_TITLE = "확인이 필요해요";
const MIN_QUESTIONS = 1;
const MAX_QUESTIONS = 4;
const MIN_OPTIONS = 2;
const MAX_OPTIONS = 6;
const FENCE_OPEN_RE = /^[ \t]*(`{3,}|~{3,})[ \t]*([^\s`~]*)[ \t]*$/;

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

/** Validate and normalize a parsed JSON value as a ClarifyBlock.
 * @testonly */
export function parseClarifyObject(
  raw: unknown,
): { ok: true; block: ClarifyBlock } | { ok: false; error: string } {
  if (!isRecord(raw)) {
    return { ok: false, error: "clarify 블록은 JSON 객체여야 해요" };
  }

  let title = DEFAULT_CLARIFY_TITLE;
  if (raw.title !== undefined && raw.title !== null) {
    if (typeof raw.title !== "string") {
      return { ok: false, error: "title은 문자열이어야 해요" };
    }
    const trimmed = raw.title.trim();
    if (trimmed) title = trimmed;
  }

  if (!Array.isArray(raw.questions)) {
    return { ok: false, error: "questions는 배열이어야 해요" };
  }
  if (raw.questions.length < MIN_QUESTIONS || raw.questions.length > MAX_QUESTIONS) {
    return {
      ok: false,
      error: `questions는 ${MIN_QUESTIONS}~${MAX_QUESTIONS}개여야 해요`,
    };
  }

  const questions: ClarifyQuestion[] = [];
  const seenIds = new Set<string>();

  for (let i = 0; i < raw.questions.length; i += 1) {
    const rawQ = raw.questions[i];
    if (!isRecord(rawQ)) {
      return { ok: false, error: `questions[${i}]는 객체여야 해요` };
    }
    if (typeof rawQ.question !== "string" || !rawQ.question.trim()) {
      return { ok: false, error: `questions[${i}].question은 비어있지 않은 문자열이어야 해요` };
    }
    const questionText = rawQ.question.trim();

    let baseId = `q${i + 1}`;
    if (rawQ.id !== undefined && rawQ.id !== null) {
      if (typeof rawQ.id !== "string") {
        return { ok: false, error: `questions[${i}].id는 문자열이어야 해요` };
      }
      const trimmedId = rawQ.id.trim();
      if (trimmedId) baseId = trimmedId;
    }
    let id = baseId;
    let suffix = 2;
    while (seenIds.has(id)) {
      id = `${baseId}_${suffix}`;
      suffix += 1;
    }
    seenIds.add(id);

    let multi = false;
    if (rawQ.multi !== undefined && rawQ.multi !== null) {
      if (typeof rawQ.multi !== "boolean") {
        return { ok: false, error: `questions[${i}].multi는 불리언이어야 해요` };
      }
      multi = rawQ.multi;
    }

    let allowCustom = true;
    if (rawQ.allow_custom !== undefined && rawQ.allow_custom !== null) {
      if (typeof rawQ.allow_custom !== "boolean") {
        return { ok: false, error: `questions[${i}].allow_custom은 불리언이어야 해요` };
      }
      allowCustom = rawQ.allow_custom;
    }

    if (!Array.isArray(rawQ.options)) {
      return { ok: false, error: `questions[${i}].options는 배열이어야 해요` };
    }
    if (rawQ.options.length < MIN_OPTIONS || rawQ.options.length > MAX_OPTIONS) {
      return {
        ok: false,
        error: `questions[${i}].options는 ${MIN_OPTIONS}~${MAX_OPTIONS}개여야 해요`,
      };
    }

    const options: ClarifyOption[] = [];
    const seenLabels = new Set<string>();
    for (let j = 0; j < rawQ.options.length; j += 1) {
      const rawOpt = rawQ.options[j];
      if (!isRecord(rawOpt)) {
        return { ok: false, error: `questions[${i}].options[${j}]는 객체여야 해요` };
      }
      if (typeof rawOpt.label !== "string" || !rawOpt.label.trim()) {
        return { ok: false, error: `questions[${i}].options[${j}].label은 비어있지 않은 문자열이어야 해요` };
      }
      const label = rawOpt.label.trim();
      if (seenLabels.has(label)) {
        return { ok: false, error: `questions[${i}].options에 중복된 label이 있어요: ${label}` };
      }
      seenLabels.add(label);

      let description: string | undefined;
      if (rawOpt.description !== undefined && rawOpt.description !== null) {
        if (typeof rawOpt.description !== "string") {
          return { ok: false, error: `questions[${i}].options[${j}].description은 문자열이어야 해요` };
        }
        const trimmedDesc = rawOpt.description.trim();
        if (trimmedDesc) description = trimmedDesc;
      }

      let recommended = false;
      if (rawOpt.recommended !== undefined && rawOpt.recommended !== null) {
        if (typeof rawOpt.recommended !== "boolean") {
          return { ok: false, error: `questions[${i}].options[${j}].recommended는 불리언이어야 해요` };
        }
        recommended = rawOpt.recommended;
      }

      options.push({
        label,
        ...(description ? { description } : {}),
        recommended,
      });
    }

    questions.push({
      id,
      question: questionText,
      multi,
      allow_custom: allowCustom,
      options,
    });
  }

  return { ok: true, block: { title, questions } };
}

/**
 * Extract fenced ```clarify / ~~~clarify JSON blocks from assistant markdown.
 * - Unclosed earlier fences do not swallow later clarify blocks.
 * - Unclosed clarify blocks at EOF (e.g. during streaming) are hidden.
 * - Invalid JSON or schema blocks safely fall back to ordinary markdown code blocks.
 */
export function parseClarifyBlocks(text: string): {
  displayMarkdown: string;
  clarifyBlocks: ClarifyBlock[];
} {
  if (!text) return { displayMarkdown: "", clarifyBlocks: [] };
  const lines = text.split(/\r?\n/);
  const keptLines: string[] = [];
  const clarifyBlocks: ClarifyBlock[] = [];

  let openMarker: string | null = null;
  let openLang: string | null = null;
  let openLine = "";
  let buf: string[] = [];
  let nonClarifyLines: string[] = [];

  for (const line of lines) {
    const m = FENCE_OPEN_RE.exec(line);
    if (m) {
      const marker = m[1] ?? "";
      const lang = (m[2] ?? "").toLowerCase();
      if (!marker) continue;

      if (openMarker === null) {
        if (lang === "clarify") {
          openMarker = marker;
          openLang = "clarify";
          openLine = line;
          buf = [];
          continue;
        }
        openMarker = marker;
        openLang = lang;
        nonClarifyLines = [line];
        continue;
      }

      if (lang === "" && marker[0] === openMarker[0] && marker.length >= openMarker.length) {
        if (openLang === "clarify") {
          const trimmed = buf.join("\n").trim();
          let validBlock: ClarifyBlock | null = null;
          if (trimmed) {
            try {
              const parsed: unknown = JSON.parse(trimmed);
              const checked = parseClarifyObject(parsed);
              if (checked.ok) validBlock = checked.block;
            } catch {
              validBlock = null;
            }
          }
          if (validBlock) {
            clarifyBlocks.push(validBlock);
          } else {
            // Safe fallback: preserve the original fenced code block in markdown.
            keptLines.push(openLine, ...buf, line);
          }
        } else {
          nonClarifyLines.push(line);
          keptLines.push(...nonClarifyLines);
        }
        openMarker = null;
        openLang = null;
        openLine = "";
        buf = [];
        nonClarifyLines = [];
        continue;
      }

      if (openLang === "clarify" && lang === "clarify") {
        // Earlier clarify fence was never closed; restart from the new opening fence.
        openMarker = marker;
        openLang = "clarify";
        openLine = line;
        buf = [];
        continue;
      }

      if (
        openLang !== "clarify"
        && lang === "clarify"
        && marker[0] === openMarker[0]
        && marker.length >= openMarker.length
      ) {
        // Earlier non-clarify fence of same char and <= length was unclosed; flush it so it does not swallow clarify.
        keptLines.push(...nonClarifyLines);
        nonClarifyLines = [];
        openMarker = marker;
        openLang = "clarify";
        openLine = line;
        buf = [];
        continue;
      }
    }

    if (openMarker !== null) {
      if (openLang === "clarify") {
        buf.push(line);
      } else {
        nonClarifyLines.push(line);
      }
    } else {
      keptLines.push(line);
    }
  }

  // Keep unclosed non-clarify fences visible; leave unclosed clarify fences hidden while streaming.
  if (openMarker !== null && openLang !== "clarify") {
    keptLines.push(...nonClarifyLines);
  }

  const displayMarkdown = keptLines.join("\n").replace(/\n{3,}/g, "\n\n").trim();
  return { displayMarkdown, clarifyBlocks };
}

/** Returns true if every question in the block has at least one recommended option. */
export function hasAllRecommendations(block: ClarifyBlock): boolean {
  return block.questions.length > 0 && block.questions.every((q) => q.options.some((opt) => opt.recommended));
}

/** Build an answer map picking the recommended option(s) for each question. */
export function buildRecommendedAnswers(block: ClarifyBlock): ClarifyAnswerMap {
  const answers: ClarifyAnswerMap = {};
  for (const q of block.questions) {
    const recs = q.options.filter((opt) => opt.recommended).map((opt) => opt.label);
    answers[q.id] = {
      selected: q.multi ? recs : recs.slice(0, 1),
      custom: "",
    };
  }
  return answers;
}

/** Check whether a single question has a non-empty answer. */
function isQuestionAnswered(question: ClarifyQuestion, answer: ClarifyQuestionAnswer | undefined): boolean {
  if (!answer) return false;
  const hasSelected = answer.selected.length > 0;
  const hasCustom = question.allow_custom && answer.custom.trim().length > 0;
  return hasSelected || hasCustom;
}

/** Check whether every question in the block has been answered. */
export function areAllQuestionsAnswered(block: ClarifyBlock, answers: ClarifyAnswerMap): boolean {
  return block.questions.length > 0 && block.questions.every((q) => isQuestionAnswered(q, answers[q.id]));
}

/** Format selected clarify answers as a user chat message. */
export function formatClarifyAnswers(block: ClarifyBlock, answers: ClarifyAnswerMap): string {
  const lines: string[] = [];
  for (const q of block.questions) {
    const ans = answers[q.id];
    if (!ans) continue;
    const validLabels = new Set(q.options.map((o) => o.label));
    const selectedSet = new Set(ans.selected.filter((label) => validLabels.has(label)));
    const orderedSelected = q.options
      .map((o) => o.label)
      .filter((label) => selectedSet.has(label));
    const customText = q.allow_custom ? ans.custom.trim() : "";

    let value = "";
    if (q.multi) {
      const parts = [...orderedSelected];
      if (customText) parts.push(customText);
      value = parts.join(", ");
    } else {
      value = customText || orderedSelected[0] || "";
    }

    if (value) {
      lines.push(`- ${q.question}: ${value}`);
    }
  }
  return lines.join("\n");
}
