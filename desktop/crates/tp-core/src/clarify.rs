use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;

pub const DEFAULT_CLARIFY_TITLE: &str = "확인이 필요해요";
pub const MIN_CLARIFY_QUESTIONS: usize = 1;
pub const MAX_CLARIFY_QUESTIONS: usize = 4;
pub const MIN_CLARIFY_OPTIONS: usize = 2;
pub const MAX_CLARIFY_OPTIONS: usize = 6;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClarifyOption {
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub recommended: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClarifyQuestion {
    pub id: String,
    pub question: String,
    pub multi: bool,
    pub allow_custom: bool,
    pub options: Vec<ClarifyOption>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClarifyBlock {
    pub title: String,
    pub questions: Vec<ClarifyQuestion>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ParsedClarifyMarkdown {
    pub display_markdown: String,
    pub blocks: Vec<ClarifyBlock>,
    /// True when streaming mode hid an unclosed trailing `clarify` fence.
    pub has_pending_block: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ClarifyQuestionSelection {
    /// Selected option indices, kept sorted and deduplicated.
    pub selected_options: Vec<usize>,
    /// Whether the "직접 입력" custom answer mode is selected/checked.
    pub use_custom: bool,
    /// Current custom text input value.
    pub custom_text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ClarifySelectionState {
    pub answers: Vec<ClarifyQuestionSelection>,
}

impl ClarifyBlock {
    /// Returns true if every question in this block has at least one `recommended: true` option.
    pub fn has_all_recommended(&self) -> bool {
        !self.questions.is_empty()
            && self
                .questions
                .iter()
                .all(|q| q.options.iter().any(|o| o.recommended))
    }

    /// Build the default selection state for interactive editing, pre-selecting
    /// recommended options (first recommended option for single-select, all recommended
    /// options for multi-select).
    pub fn initial_selection(&self) -> ClarifySelectionState {
        let answers = self
            .questions
            .iter()
            .map(|q| {
                let selected_options = if q.multi {
                    q.options
                        .iter()
                        .enumerate()
                        .filter_map(|(idx, opt)| opt.recommended.then_some(idx))
                        .collect()
                } else {
                    q.options
                        .iter()
                        .position(|opt| opt.recommended)
                        .map(|idx| vec![idx])
                        .unwrap_or_default()
                };
                ClarifyQuestionSelection {
                    selected_options,
                    use_custom: false,
                    custom_text: String::new(),
                }
            })
            .collect();
        ClarifySelectionState { answers }
    }

    /// Build a selection consisting exclusively of recommended options when all
    /// questions have at least one recommended option.
    pub fn recommended_selection(&self) -> Option<ClarifySelectionState> {
        self.has_all_recommended()
            .then(|| self.initial_selection())
    }

    /// Format the one-click "추천대로 진행" user message when every question has a recommended option.
    pub fn format_recommended_answers(&self) -> Option<String> {
        let selection = self.recommended_selection()?;
        format_clarify_answers(self, &selection)
    }
}

impl ClarifySelectionState {
    fn ensure_len(&mut self, len: usize) {
        if self.answers.len() < len {
            self.answers.resize_with(len, Default::default);
        }
    }

    pub fn select_option(&mut self, block: &ClarifyBlock, q_idx: usize, opt_idx: usize) {
        let Some(q) = block.questions.get(q_idx) else {
            return;
        };
        if opt_idx >= q.options.len() {
            return;
        }
        self.ensure_len(block.questions.len());
        let ans = &mut self.answers[q_idx];
        if q.multi {
            if let Some(pos) = ans.selected_options.iter().position(|&i| i == opt_idx) {
                ans.selected_options.remove(pos);
            } else {
                ans.selected_options.push(opt_idx);
                ans.selected_options.sort_unstable();
                ans.selected_options.dedup();
            }
        } else {
            ans.selected_options.clear();
            ans.selected_options.push(opt_idx);
            ans.use_custom = false;
        }
    }

    pub fn toggle_custom(&mut self, block: &ClarifyBlock, q_idx: usize) {
        let Some(q) = block.questions.get(q_idx) else {
            return;
        };
        if !q.allow_custom {
            return;
        }
        self.ensure_len(block.questions.len());
        let ans = &mut self.answers[q_idx];
        if q.multi {
            ans.use_custom = !ans.use_custom;
        } else {
            ans.selected_options.clear();
            ans.use_custom = true;
        }
    }

    pub fn set_custom_text(&mut self, block: &ClarifyBlock, q_idx: usize, text: String) {
        let Some(q) = block.questions.get(q_idx) else {
            return;
        };
        if !q.allow_custom {
            return;
        }
        self.ensure_len(block.questions.len());
        let ans = &mut self.answers[q_idx];
        ans.custom_text = text;
        if !ans.custom_text.trim().is_empty() && !ans.use_custom {
            if !q.multi {
                ans.selected_options.clear();
            }
            ans.use_custom = true;
        }
    }

    pub fn is_question_answered(&self, block: &ClarifyBlock, q_idx: usize) -> bool {
        let Some(q) = block.questions.get(q_idx) else {
            return false;
        };
        let Some(ans) = self.answers.get(q_idx) else {
            return false;
        };
        let valid_option_count = ans
            .selected_options
            .iter()
            .filter(|&&idx| idx < q.options.len())
            .count();
        let custom_non_empty = !ans.custom_text.trim().is_empty();

        if q.multi {
            if ans.use_custom {
                if !q.allow_custom || !custom_non_empty {
                    return false;
                }
                return true;
            }
            valid_option_count > 0
        } else if ans.use_custom {
            q.allow_custom && custom_non_empty
        } else {
            valid_option_count == 1
        }
    }

    pub fn answered_count(&self, block: &ClarifyBlock) -> usize {
        (0..block.questions.len())
            .filter(|&idx| self.is_question_answered(block, idx))
            .count()
    }

    pub fn is_complete(&self, block: &ClarifyBlock) -> bool {
        !block.questions.is_empty()
            && (0..block.questions.len()).all(|idx| self.is_question_answered(block, idx))
    }
}

fn normalize_custom_answer(raw: &str) -> String {
    raw.lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Serialize user selections for a `ClarifyBlock` into a chat message payload,
/// e.g. `- <질문>: <선택 라벨 또는 직접 입력>`.
/// Returns `None` if any question is unanswered.
pub fn format_clarify_answers(
    block: &ClarifyBlock,
    selection: &ClarifySelectionState,
) -> Option<String> {
    if !selection.is_complete(block) {
        return None;
    }
    let mut lines = Vec::with_capacity(block.questions.len());
    for (q_idx, q) in block.questions.iter().enumerate() {
        let ans = selection.answers.get(q_idx)?;
        let mut parts: Vec<String> = Vec::new();
        let mut indices: Vec<usize> = ans
            .selected_options
            .iter()
            .copied()
            .filter(|&idx| idx < q.options.len())
            .collect();
        indices.sort_unstable();
        indices.dedup();
        for idx in indices {
            parts.push(q.options[idx].label.clone());
        }
        if q.allow_custom && ans.use_custom {
            let custom = normalize_custom_answer(&ans.custom_text);
            if !custom.is_empty() {
                parts.push(custom);
            }
        }
        if parts.is_empty() {
            return None;
        }
        lines.push(format!("- {}: {}", q.question, parts.join(", ")));
    }
    Some(lines.join("\n"))
}

// ---------------------------------------------------------------------------
// Schema validation
// ---------------------------------------------------------------------------

fn read_optional_trimmed_string(
    raw: Option<&Value>,
    field: &str,
) -> Result<Option<String>, String> {
    match raw {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                Ok(None)
            } else {
                Ok(Some(trimmed.to_string()))
            }
        }
        Some(_) => Err(format!("{field} must be a string or null")),
    }
}

fn read_required_trimmed_string(raw: Option<&Value>, field: &str) -> Result<String, String> {
    read_optional_trimmed_string(raw, field)?
        .ok_or_else(|| format!("{field} must be a non-empty string"))
}

fn read_optional_bool(raw: Option<&Value>, field: &str, default: bool) -> Result<bool, String> {
    match raw {
        None | Some(Value::Null) => Ok(default),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(format!("{field} must be a boolean")),
    }
}

/// Validate and normalize a parsed JSON value as a `ClarifyBlock`.
pub fn parse_clarify_object(raw: &Value) -> Result<ClarifyBlock, String> {
    let Some(obj) = raw.as_object() else {
        return Err("clarify payload must be a JSON object".to_string());
    };

    let title = read_optional_trimmed_string(obj.get("title"), "title")?
        .unwrap_or_else(|| DEFAULT_CLARIFY_TITLE.to_string());

    let Some(questions_arr) = obj.get("questions").and_then(Value::as_array) else {
        return Err("questions must be an array".to_string());
    };
    if !(MIN_CLARIFY_QUESTIONS..=MAX_CLARIFY_QUESTIONS).contains(&questions_arr.len()) {
        return Err(format!(
            "questions must contain between {MIN_CLARIFY_QUESTIONS} and {MAX_CLARIFY_QUESTIONS} items"
        ));
    }

    let mut questions = Vec::with_capacity(questions_arr.len());
    let mut seen_ids: HashSet<String> = HashSet::new();
    for (q_idx, q_val) in questions_arr.iter().enumerate() {
        let Some(q_obj) = q_val.as_object() else {
            return Err(format!("questions[{q_idx}] must be an object"));
        };
        let base_id =
            read_optional_trimmed_string(q_obj.get("id"), &format!("questions[{q_idx}].id"))?
                .unwrap_or_else(|| format!("q{}", q_idx + 1));
        let mut id = base_id.clone();
        let mut suffix = 2usize;
        while !seen_ids.insert(id.clone()) {
            id = format!("{base_id}_{suffix}");
            suffix += 1;
        }
        let question = read_required_trimmed_string(
            q_obj.get("question"),
            &format!("questions[{q_idx}].question"),
        )?;
        let multi = read_optional_bool(
            q_obj.get("multi"),
            &format!("questions[{q_idx}].multi"),
            false,
        )?;
        let allow_custom = read_optional_bool(
            q_obj.get("allow_custom"),
            &format!("questions[{q_idx}].allow_custom"),
            true,
        )?;

        let Some(opts_arr) = q_obj.get("options").and_then(Value::as_array) else {
            return Err(format!("questions[{q_idx}].options must be an array"));
        };
        if !(MIN_CLARIFY_OPTIONS..=MAX_CLARIFY_OPTIONS).contains(&opts_arr.len()) {
            return Err(format!(
                "questions[{q_idx}].options must contain between {MIN_CLARIFY_OPTIONS} and {MAX_CLARIFY_OPTIONS} items"
            ));
        }

        let mut options = Vec::with_capacity(opts_arr.len());
        let mut seen_labels: HashSet<String> = HashSet::new();
        for (o_idx, o_val) in opts_arr.iter().enumerate() {
            let Some(o_obj) = o_val.as_object() else {
                return Err(format!(
                    "questions[{q_idx}].options[{o_idx}] must be an object"
                ));
            };
            let label = read_required_trimmed_string(
                o_obj.get("label"),
                &format!("questions[{q_idx}].options[{o_idx}].label"),
            )?;
            if !seen_labels.insert(label.clone()) {
                return Err(format!(
                    "questions[{q_idx}].options contains duplicate label: {label}"
                ));
            }
            let description = read_optional_trimmed_string(
                o_obj.get("description"),
                &format!("questions[{q_idx}].options[{o_idx}].description"),
            )?;
            let recommended = read_optional_bool(
                o_obj.get("recommended"),
                &format!("questions[{q_idx}].options[{o_idx}].recommended"),
                false,
            )?;
            options.push(ClarifyOption {
                label,
                description,
                recommended,
            });
        }

        questions.push(ClarifyQuestion {
            id,
            question,
            multi,
            allow_custom,
            options,
        });
    }

    Ok(ClarifyBlock { title, questions })
}

// ---------------------------------------------------------------------------
// Resilient fenced-block scanner
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FenceLine {
    marker_char: u8,
    marker_len: usize,
    is_clarify: bool,
    is_closing: bool,
}

fn parse_fence_line(line: &str) -> Option<FenceLine> {
    let trimmed = line.trim_start_matches([' ', '\t']);
    let first = trimmed.as_bytes().first().copied()?;
    if first != b'`' && first != b'~' {
        return None;
    }
    let marker_len = trimmed.bytes().take_while(|&b| b == first).count();
    if marker_len < 3 {
        return None;
    }
    let rest = trimmed[marker_len..].trim_matches([' ', '\t']);
    if rest.is_empty() {
        return Some(FenceLine {
            marker_char: first,
            marker_len,
            is_clarify: false,
            is_closing: true,
        });
    }
    // CommonMark: backtick fence info strings cannot contain backticks.
    if first == b'`' && rest.as_bytes().contains(&b'`') {
        return None;
    }
    let is_clarify = rest.eq_ignore_ascii_case("clarify");
    Some(FenceLine {
        marker_char: first,
        marker_len,
        is_clarify,
        is_closing: false,
    })
}

fn closes_fence(line: &str, open_char: u8, open_len: usize) -> bool {
    parse_fence_line(line).is_some_and(|f| {
        f.is_closing && f.marker_char == open_char && f.marker_len >= open_len
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ClarifyCloseOutcome {
    Closed(usize),
    InterruptedByClarify(usize),
    Unclosed,
}

fn find_clarify_close(
    lines: &[&str],
    open_idx: usize,
    open_char: u8,
    open_len: usize,
) -> ClarifyCloseOutcome {
    for (idx, &line) in lines.iter().enumerate().skip(open_idx + 1) {
        if let Some(f) = parse_fence_line(line) {
            if f.is_closing && f.marker_char == open_char && f.marker_len >= open_len {
                return ClarifyCloseOutcome::Closed(idx);
            }
            if f.is_clarify {
                return ClarifyCloseOutcome::InterruptedByClarify(idx);
            }
        }
    }
    ClarifyCloseOutcome::Unclosed
}

fn has_closing_fence_after(
    lines: &[&str],
    start_idx: usize,
    open_char: u8,
    open_len: usize,
) -> bool {
    lines
        .iter()
        .skip(start_idx)
        .any(|&line| closes_fence(line, open_char, open_len))
}

fn try_parse_clarify_slice(lines: &[&str]) -> Option<ClarifyBlock> {
    let raw = lines.join("\n");
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let val = serde_json::from_str::<Value>(trimmed).ok()?;
    parse_clarify_object(&val).ok()
}

fn collapse_blank_lines(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut newline_run = 0usize;
    for ch in input.chars() {
        if ch == '\n' {
            newline_run += 1;
            if newline_run <= 2 {
                out.push(ch);
            }
        } else {
            newline_run = 0;
            out.push(ch);
        }
    }
    out
}

/// Extract valid fenced `clarify` JSON blocks from a completed assistant message.
/// Invalid or unclosed blocks remain in `display_markdown` as regular code/text.
pub fn parse_clarify_blocks(text: &str) -> ParsedClarifyMarkdown {
    parse_clarify_blocks_with_streaming(text, false)
}

/// Extract valid fenced `clarify` JSON blocks from assistant markdown.
///
/// When `streaming` is `true`, an unclosed trailing `clarify` fence is hidden from
/// `display_markdown` and `has_pending_block` is set to `true` so raw JSON is not
/// flashed while streaming. Earlier unclosed fences will not swallow a subsequent
/// valid (or streaming) `clarify` block.
pub fn parse_clarify_blocks_with_streaming(text: &str, streaming: bool) -> ParsedClarifyMarkdown {
    if text.is_empty() {
        return ParsedClarifyMarkdown::default();
    }

    let lines: Vec<&str> = text
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .collect();

    let mut kept_lines: Vec<&str> = Vec::with_capacity(lines.len());
    let mut blocks: Vec<ClarifyBlock> = Vec::new();
    let mut has_pending_block = false;

    let mut i = 0usize;
    while i < lines.len() {
        let Some(open) = parse_fence_line(lines[i]) else {
            kept_lines.push(lines[i]);
            i += 1;
            continue;
        };

        if open.is_clarify {
            match find_clarify_close(&lines, i, open.marker_char, open.marker_len) {
                ClarifyCloseOutcome::Closed(close_idx) => {
                    if let Some(block) = try_parse_clarify_slice(&lines[i + 1..close_idx]) {
                        blocks.push(block);
                    } else {
                        kept_lines.extend_from_slice(&lines[i..=close_idx]);
                    }
                    i = close_idx + 1;
                }
                ClarifyCloseOutcome::InterruptedByClarify(next_open_idx) => {
                    // Earlier clarify fence was never closed; keep its lines as fallback and parse from next opener.
                    kept_lines.extend_from_slice(&lines[i..next_open_idx]);
                    i = next_open_idx;
                }
                ClarifyCloseOutcome::Unclosed => {
                    if streaming {
                        has_pending_block = true;
                    } else {
                        kept_lines.extend_from_slice(&lines[i..]);
                    }
                    i = lines.len();
                }
            }
            continue;
        }

        // Non-clarify opening fence (e.g., ```rust, ```json, ```project-draft, ```).
        let mut j = i + 1;
        let mut closed_or_rescued = false;
        while j < lines.len() {
            if closes_fence(lines[j], open.marker_char, open.marker_len) {
                kept_lines.extend_from_slice(&lines[i..=j]);
                i = j + 1;
                closed_or_rescued = true;
                break;
            }
            if let Some(inner) = parse_fence_line(lines[j])
                && inner.is_clarify
            {
                let nested_in_wider_fence = inner.marker_len < open.marker_len;
                let can_be_nested =
                    inner.marker_char != open.marker_char || nested_in_wider_fence;
                match find_clarify_close(&lines, j, inner.marker_char, inner.marker_len) {
                    ClarifyCloseOutcome::Closed(close_c) => {
                        let outer_closes_after = can_be_nested
                            && has_closing_fence_after(
                                &lines,
                                close_c + 1,
                                open.marker_char,
                                open.marker_len,
                            );
                        if !outer_closes_after
                            && try_parse_clarify_slice(&lines[j + 1..close_c]).is_some()
                        {
                            // Earlier non-clarify fence was unclosed; flush it verbatim and rescue clarify block.
                            kept_lines.extend_from_slice(&lines[i..j]);
                            i = j;
                            closed_or_rescued = true;
                            break;
                        }
                    }
                    ClarifyCloseOutcome::Unclosed if streaming && !nested_in_wider_fence => {
                        // Streaming clarify fence after an unclosed earlier fence.
                        kept_lines.extend_from_slice(&lines[i..j]);
                        i = j;
                        closed_or_rescued = true;
                        break;
                    }
                    ClarifyCloseOutcome::InterruptedByClarify(_)
                    | ClarifyCloseOutcome::Unclosed => {}
                }
            }
            j += 1;
        }

        if !closed_or_rescued {
            kept_lines.extend_from_slice(&lines[i..]);
            i = lines.len();
        }
    }

    if blocks.is_empty() && !has_pending_block {
        return ParsedClarifyMarkdown {
            display_markdown: text.to_string(),
            blocks,
            has_pending_block,
        };
    }

    let joined = kept_lines.join("\n");
    let display_markdown = collapse_blank_lines(&joined).trim().to_string();
    ParsedClarifyMarkdown {
        display_markdown,
        blocks,
        has_pending_block,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample_block_json() -> &'static str {
        r#"{
  "title": "진행 전 확인",
  "questions": [
    {
      "id": "q1",
      "question": "배포 방식을 선택해 주세요",
      "multi": false,
      "allow_custom": true,
      "options": [
        { "label": "Docker Compose", "description": "단일 호스트에 바로 띄우기", "recommended": true },
        { "label": "Kubernetes" }
      ]
    },
    {
      "question": "포함할 기능을 골라 주세요",
      "multi": true,
      "allow_custom": true,
      "options": [
        { "label": "알림", "recommended": true },
        { "label": "메트릭", "recommended": true },
        { "label": "감사 로그" }
      ]
    }
  ]
}"#
    }

    #[test]
    fn parses_valid_backtick_and_tilde_clarify_blocks() {
        let md = format!(
            "진행 전 몇 가지 확인할게요.\n\n```clarify\n{}\n```\n\n답변 부탁드려요.",
            sample_block_json()
        );
        let parsed = parse_clarify_blocks(&md);
        assert_eq!(parsed.blocks.len(), 1);
        assert!(!parsed.has_pending_block);
        assert_eq!(
            parsed.display_markdown,
            "진행 전 몇 가지 확인할게요.\n\n답변 부탁드려요."
        );
        let block = &parsed.blocks[0];
        assert_eq!(block.title, "진행 전 확인");
        assert_eq!(block.questions.len(), 2);
        assert_eq!(block.questions[0].id, "q1");
        assert!(!block.questions[0].multi);
        assert!(block.questions[0].allow_custom);
        assert_eq!(
            block.questions[0].options[0].description.as_deref(),
            Some("단일 호스트에 바로 띄우기")
        );
        assert!(block.questions[0].options[0].recommended);
        assert_eq!(block.questions[1].id, "q2");
        assert!(block.questions[1].multi);

        // Tilde fence with default title & CRLF
        let tilde_md = "안내\r\n~~~CLARIFY\r\n{\"questions\":[{\"question\":\"방향?\",\"options\":[{\"label\":\"A\"},{\"label\":\"B\"}]}]}\r\n~~~\r\n";
        let tilde_parsed = parse_clarify_blocks(tilde_md);
        assert_eq!(tilde_parsed.blocks.len(), 1);
        assert_eq!(tilde_parsed.blocks[0].title, DEFAULT_CLARIFY_TITLE);
        assert_eq!(tilde_parsed.display_markdown, "안내");
    }

    #[test]
    fn validates_schema_bounds_and_types() {
        // Missing / empty / too many questions
        assert!(parse_clarify_object(&json!({})).is_err());
        assert!(parse_clarify_object(&json!({"questions": []})).is_err());
        let five_questions: Vec<Value> = (0..5)
            .map(|i| {
                json!({
                    "question": format!("Q{i}"),
                    "options": [{"label": "A"}, {"label": "B"}]
                })
            })
            .collect();
        assert!(parse_clarify_object(&json!({"questions": five_questions})).is_err());

        // Options bounds (<2 or >6)
        assert!(
            parse_clarify_object(&json!({
                "questions": [{"question": "Q", "options": [{"label": "Only"}]}]
            }))
            .is_err()
        );
        let seven_opts: Vec<Value> = (0..7).map(|i| json!({"label": format!("O{i}")})).collect();
        assert!(
            parse_clarify_object(&json!({
                "questions": [{"question": "Q", "options": seven_opts}]
            }))
            .is_err()
        );

        // Blank question / label
        assert!(
            parse_clarify_object(&json!({
                "questions": [{"question": "   ", "options": [{"label": "A"}, {"label": "B"}]}]
            }))
            .is_err()
        );
        assert!(
            parse_clarify_object(&json!({
                "questions": [{"question": "Q", "options": [{"label": "A"}, {"label": "  "}]}]
            }))
            .is_err()
        );

        // Wrong field types
        assert!(
            parse_clarify_object(&json!({
                "title": 123,
                "questions": [{"question": "Q", "options": [{"label": "A"}, {"label": "B"}]}]
            }))
            .is_err()
        );
        assert!(
            parse_clarify_object(&json!({
                "questions": [{"question": "Q", "multi": "yes", "options": [{"label": "A"}, {"label": "B"}]}]
            }))
            .is_err()
        );
        assert!(
            parse_clarify_object(&json!({
                "questions": [{"question": "Q", "allow_custom": 1, "options": [{"label": "A"}, {"label": "B"}]}]
            }))
            .is_err()
        );
    }

    #[test]
    fn falls_back_to_plain_code_block_on_invalid_json_or_schema() {
        let bad_json = "확인해 주세요:\n\n```clarify\n{ invalid json\n```";
        let parsed_bad_json = parse_clarify_blocks(bad_json);
        assert!(parsed_bad_json.blocks.is_empty());
        assert!(parsed_bad_json.display_markdown.contains("```clarify"));
        assert!(parsed_bad_json.display_markdown.contains("{ invalid json"));

        let bad_schema =
            "확인해 주세요:\n\n```clarify\n{\"questions\": [{\"question\": \"Q?\", \"options\": [{\"label\": \"only one\"}]}]}\n```";
        let parsed_bad_schema = parse_clarify_blocks(bad_schema);
        assert!(parsed_bad_schema.blocks.is_empty());
        assert!(parsed_bad_schema.display_markdown.contains("```clarify"));
        assert!(parsed_bad_schema.display_markdown.contains("only one"));
    }

    #[test]
    fn unclosed_preceding_fence_does_not_swallow_valid_clarify_block() {
        // 1. Unclosed ```rust fence before valid ```clarify
        let md_rust = format!(
            "코드 예시:\n```rust\nfn broken() {{\n\n진행 전 확인:\n```clarify\n{}\n```",
            sample_block_json()
        );
        let parsed = parse_clarify_blocks(&md_rust);
        assert_eq!(parsed.blocks.len(), 1);
        assert_eq!(parsed.blocks[0].title, "진행 전 확인");
        assert!(parsed.display_markdown.contains("fn broken()"));
        assert!(!parsed.display_markdown.contains("Docker Compose"));

        // 2. Unclosed ```clarify fence before valid ```clarify
        let md_clarify = format!(
            "```clarify\n{{\"title\": \"broken\"\n\n```clarify\n{}\n```",
            sample_block_json()
        );
        let parsed2 = parse_clarify_blocks(&md_clarify);
        assert_eq!(parsed2.blocks.len(), 1);
        assert_eq!(parsed2.blocks[0].title, "진행 전 확인");
        assert!(parsed2.display_markdown.contains("\"title\": \"broken\""));
    }

    #[test]
    fn nested_clarify_example_inside_closed_wider_markdown_fence_is_preserved() {
        let md = format!(
            "문서 예시입니다:\n\n````markdown\n```clarify\n{}\n```\n````\n",
            sample_block_json()
        );
        let parsed = parse_clarify_blocks(&md);
        assert!(parsed.blocks.is_empty());
        assert!(parsed.display_markdown.contains("````markdown"));
        assert!(parsed.display_markdown.contains("```clarify"));
    }

    #[test]
    fn streaming_hides_unclosed_clarify_block_while_completed_falls_back() {
        let partial = "잠시만요, 질문을 정리하고 있어요.\n\n```clarify\n{\"title\": \"진행 전 확인\", \"questions\": [{\"quest";
        let streaming = parse_clarify_blocks_with_streaming(partial, true);
        assert!(streaming.blocks.is_empty());
        assert!(streaming.has_pending_block);
        assert_eq!(streaming.display_markdown, "잠시만요, 질문을 정리하고 있어요.");
        assert!(!streaming.display_markdown.contains("questions"));

        let completed = parse_clarify_blocks_with_streaming(partial, false);
        assert!(completed.blocks.is_empty());
        assert!(!completed.has_pending_block);
        assert!(completed.display_markdown.contains("```clarify"));

        // Unclosed preceding fence followed by streaming clarify block
        let partial_after_unclosed =
            "```rust\nfn x() {}\n\n```clarify\n{\"title\": \"확인\"";
        let streaming2 = parse_clarify_blocks_with_streaming(partial_after_unclosed, true);
        assert!(streaming2.has_pending_block);
        assert!(streaming2.display_markdown.contains("fn x() {}"));
        assert!(!streaming2.display_markdown.contains("\"title\": \"확인\""));
    }

    #[test]
    fn selection_state_and_answer_serialization_cover_single_multi_custom_and_recommended() {
        let val: Value = serde_json::from_str(sample_block_json()).unwrap();
        let block = parse_clarify_object(&val).unwrap();
        assert!(block.has_all_recommended());
        assert_eq!(
            block.format_recommended_answers().as_deref(),
            Some("- 배포 방식을 선택해 주세요: Docker Compose\n- 포함할 기능을 골라 주세요: 알림, 메트릭")
        );

        let mut sel = block.initial_selection();
        assert!(sel.is_complete(&block));
        assert_eq!(sel.answered_count(&block), 2);

        // Switch Q1 to custom input -> incomplete until text is entered
        sel.toggle_custom(&block, 0);
        assert!(!sel.is_question_answered(&block, 0));
        assert!(!sel.is_complete(&block));
        assert!(format_clarify_answers(&block, &sel).is_none());

        sel.set_custom_text(&block, 0, "  Fly.io\n배포  ".to_string());
        assert!(sel.is_question_answered(&block, 0));
        assert!(sel.is_complete(&block));

        // Toggle Q2: uncheck "메트릭" (idx 1), add "감사 로그" (idx 2), plus custom
        sel.select_option(&block, 1, 1);
        sel.select_option(&block, 1, 2);
        sel.toggle_custom(&block, 1);
        assert!(!sel.is_question_answered(&block, 1));
        sel.set_custom_text(&block, 1, "슬랙 웹훅".to_string());
        assert!(sel.is_complete(&block));

        assert_eq!(
            format_clarify_answers(&block, &sel).as_deref(),
            Some(
                "- 배포 방식을 선택해 주세요: Fly.io 배포\n- 포함할 기능을 골라 주세요: 알림, 감사 로그, 슬랙 웹훅"
            )
        );

        // Unchecking all options in multi-select without custom makes it incomplete
        sel.toggle_custom(&block, 1);
        sel.select_option(&block, 1, 0);
        sel.select_option(&block, 1, 2);
        assert!(!sel.is_question_answered(&block, 1));
        assert!(format_clarify_answers(&block, &sel).is_none());
    }

    #[test]
    fn block_without_all_recommended_returns_none_for_recommended_answers() {
        let block = parse_clarify_object(&json!({
            "questions": [
                {
                    "question": "Q1",
                    "options": [
                        { "label": "A", "recommended": true },
                        { "label": "B" }
                    ]
                },
                {
                    "question": "Q2",
                    "allow_custom": false,
                    "options": [
                        { "label": "X" },
                        { "label": "Y" }
                    ]
                }
            ]
        }))
        .unwrap();
        assert!(!block.has_all_recommended());
        assert!(block.format_recommended_answers().is_none());

        let mut sel = block.initial_selection();
        assert!(sel.is_question_answered(&block, 0));
        assert!(!sel.is_question_answered(&block, 1));
        assert!(!sel.is_complete(&block));

        // allow_custom = false ignores toggle_custom/set_custom_text
        sel.toggle_custom(&block, 1);
        sel.set_custom_text(&block, 1, "ignored".to_string());
        assert!(!sel.is_question_answered(&block, 1));

        sel.select_option(&block, 1, 1);
        assert!(sel.is_complete(&block));
        assert_eq!(
            format_clarify_answers(&block, &sel).as_deref(),
            Some("- Q1: A\n- Q2: Y")
        );
    }

    #[test]
    fn clarify_composes_cleanly_with_project_draft_blocks_in_global_chat() {
        let md = format!(
            "초안을 먼저 정리했어요.\n\n```project-draft\n{{\"name\": \"Demo App\", \"source\": \"none\"}}\n```\n\n추가 확인 부탁드려요.\n\n```clarify\n{}\n```",
            sample_block_json()
        );
        let clarify_parsed = parse_clarify_blocks(&md);
        assert_eq!(clarify_parsed.blocks.len(), 1);
        assert!(clarify_parsed.display_markdown.contains("```project-draft"));
        assert!(!clarify_parsed.display_markdown.contains("Docker Compose"));

        let draft_parsed = crate::global_chat::parse_project_draft_blocks(&clarify_parsed.display_markdown);
        assert_eq!(draft_parsed.draft_blocks.len(), 1);
        assert!(draft_parsed.draft_blocks[0].valid);
        assert_eq!(
            draft_parsed.display_markdown,
            "초안을 먼저 정리했어요.\n\n추가 확인 부탁드려요."
        );
    }

    #[test]
    fn preserves_cross_char_nested_closed_fences_and_unmodified_markdown_without_clarify() {
        // Cross-character closed outer fence wrapping a clarify example must stay literal
        let tilde_outer = format!(
            "예시입니다:\n\n~~~markdown\n```clarify\n{}\n```\n~~~\n",
            sample_block_json()
        );
        let parsed_tilde = parse_clarify_blocks(&tilde_outer);
        assert!(parsed_tilde.blocks.is_empty());
        assert_eq!(parsed_tilde.display_markdown, tilde_outer);

        let backtick_outer = format!(
            "예시입니다:\n\n```markdown\n~~~clarify\n{}\n~~~\n```\n",
            sample_block_json()
        );
        let parsed_backtick = parse_clarify_blocks(&backtick_outer);
        assert!(parsed_backtick.blocks.is_empty());
        assert_eq!(parsed_backtick.display_markdown, backtick_outer);

        // Cross-character UNCLOSED outer fence must NOT swallow valid clarify block
        let unclosed_tilde = format!(
            "~~~rust\nfn broken() {{}}\n\n```clarify\n{}\n```",
            sample_block_json()
        );
        let parsed_unclosed = parse_clarify_blocks(&unclosed_tilde);
        assert_eq!(parsed_unclosed.blocks.len(), 1);
        assert!(parsed_unclosed.display_markdown.contains("fn broken()"));

        // Plain markdown with triple newlines inside code blocks is returned untouched when no clarify exists
        let plain = "  leading\n\n```python\ndef a():\n\n\n    return 1\n```\n";
        let parsed_plain = parse_clarify_blocks(plain);
        assert!(parsed_plain.blocks.is_empty());
        assert_eq!(parsed_plain.display_markdown, plain);
    }

    #[test]
    fn rejects_duplicate_option_labels_and_deduplicates_question_ids() {
        assert!(
            parse_clarify_object(&json!({
                "questions": [{
                    "question": "Q",
                    "options": [{"label": "Same"}, {"label": "Same"}]
                }]
            }))
            .is_err()
        );

        let deduped = parse_clarify_object(&json!({
            "questions": [
                {"id": "dup", "question": "Q1", "options": [{"label": "A"}, {"label": "B"}]},
                {"id": "dup", "question": "Q2", "options": [{"label": "C"}, {"label": "D"}]}
            ]
        }))
        .unwrap();
        assert_eq!(deduped.questions[0].id, "dup");
        assert_eq!(deduped.questions[1].id, "dup_2");
    }
}
