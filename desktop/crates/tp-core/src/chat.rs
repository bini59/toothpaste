use crate::types::{
    ChatAttachment, ChatBusyProgress, ChatMessagesResponse, ChatStreamDone, ChatStreamEvent,
};
use serde_json::Value;

pub const CHAT_STREAM_TEXT_LIMIT: usize = 200_000;
pub const CHAT_STREAM_LOG_LIMIT: usize = 4_000;
pub const CHAT_STREAM_MAX_TOOLS: usize = 100;
pub const CHAT_RECONNECT_DELAY_MS: u64 = 2_000;
pub const CHAT_FALLBACK_POLL_DELAY_MS: u64 = 2_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChatThreadSyncAction {
    /// Turn is idle: abort any stream/fallback timer and clear `live_turn`.
    ClearLiveTurn,
    /// An SSE stream task is already running: keep listening to it.
    KeepActiveStream,
    /// Start (or reconnect) the SSE stream after `delay_ms` milliseconds.
    StartStream { delay_ms: u64 },
    /// Stay in (or enter) `Fallback` polling mode and poll after `delay_ms` milliseconds.
    ScheduleFallbackPoll { delay_ms: u64 },
}

/// Decide how to synchronize an active chat thread after `GET /api/chat/messages` resolves.
pub fn plan_chat_thread_sync(
    is_busy: bool,
    has_active_stream: bool,
    existing_connection: Option<ChatStreamConnection>,
    supports_fetch_sse: bool,
) -> ChatThreadSyncAction {
    if !is_busy {
        return ChatThreadSyncAction::ClearLiveTurn;
    }
    if has_active_stream {
        return ChatThreadSyncAction::KeepActiveStream;
    }
    if !supports_fetch_sse || existing_connection == Some(ChatStreamConnection::Fallback) {
        return ChatThreadSyncAction::ScheduleFallbackPoll {
            delay_ms: CHAT_FALLBACK_POLL_DELAY_MS,
        };
    }
    let delay_ms = if existing_connection == Some(ChatStreamConnection::Reconnecting) {
        CHAT_RECONNECT_DELAY_MS
    } else {
        0
    };
    ChatThreadSyncAction::StartStream { delay_ms }
}

/// Return the highest message id that should be marked as read for `thread`,
/// matching the web client: only completed `assistant` messages (`text.is_some()`)
/// with an id strictly greater than `thread.conversation.read_id.unwrap_or(0)`.
pub fn latest_readable_assistant_message_id(thread: &ChatMessagesResponse) -> Option<i64> {
    let seen = thread
        .messages
        .iter()
        .filter(|m| m.role == "assistant" && m.text.is_some())
        .map(|m| m.id)
        .max()?;
    if seen <= thread.conversation.read_id.unwrap_or(0) {
        return None;
    }
    Some(seen)
}

/// Infer the role of the currently running turn from `thread.messages` (`"compaction"` or `"assistant"`).
pub fn active_turn_role(thread: &ChatMessagesResponse) -> &'static str {
    if thread
        .messages
        .iter()
        .rev()
        .find(|m| m.text.is_none())
        .is_some_and(|m| m.role == "compaction")
    {
        "compaction"
    } else {
        "assistant"
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChatToolStatus {
    Running,
    Completed,
    Failed,
}

impl ChatToolStatus {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "running" => Some(Self::Running),
            "completed" => Some(Self::Completed),
            "failed" => Some(Self::Failed),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Running => "실행 중",
            Self::Completed => "완료",
            Self::Failed => "실패",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatStreamTool {
    pub id: String,
    pub name: String,
    pub status: ChatToolStatus,
    pub summary: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChatStreamPhase {
    Thinking,
    Working,
    Compacting,
    Error,
}

impl ChatStreamPhase {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "thinking" => Some(Self::Thinking),
            "working" => Some(Self::Working),
            "compacting" => Some(Self::Compacting),
            "error" => Some(Self::Error),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Thinking => "생각 중…",
            Self::Working => "작업 중…",
            Self::Compacting => "대화 요약 중…",
            Self::Error => "오류 발생",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatLiveStatus {
    pub phase: ChatStreamPhase,
    pub detail: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ChatStreamConnection {
    #[default]
    Connecting,
    Live,
    Reconnecting,
    Fallback,
}

impl ChatStreamConnection {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Connecting => "스트림 연결 중…",
            Self::Live => "실시간 응답 중",
            Self::Reconnecting => "스트림 재연결 중…",
            Self::Fallback => "폴링으로 동기화 중",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ChatLiveTurn {
    pub turn: Option<i64>,
    pub role: Option<String>,
    pub agent: Option<String>,
    pub since: Option<String>,
    pub text: String,
    pub tools: Vec<ChatStreamTool>,
    pub log: String,
    pub status: Option<ChatLiveStatus>,
    pub connection: ChatStreamConnection,
    pub retry_count: u32,
}

fn trim_tail_chars(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_string();
    }
    let mut start = text.len() - max_bytes;
    while start < text.len() && !text.is_char_boundary(start) {
        start += 1;
    }
    text[start..].to_string()
}

fn parse_tool_value(val: &Value) -> Option<ChatStreamTool> {
    let obj = val.as_object()?;
    let id = obj.get("id")?.as_str()?.trim();
    if id.is_empty() {
        return None;
    }
    let status = ChatToolStatus::parse(obj.get("status")?.as_str()?)?;
    let name = obj
        .get("name")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("tool")
        .to_string();
    let summary = obj
        .get("summary")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    Some(ChatStreamTool {
        id: id.to_string(),
        name,
        status,
        summary,
    })
}

fn upsert_tool(tools: &mut Vec<ChatStreamTool>, incoming: ChatStreamTool) -> bool {
    if let Some(existing) = tools.iter_mut().find(|t| t.id == incoming.id) {
        let next_name = if incoming.name.is_empty() {
            existing.name.clone()
        } else {
            incoming.name
        };
        let next_summary = if incoming.summary.is_empty() {
            existing.summary.clone()
        } else {
            incoming.summary
        };
        if existing.name == next_name
            && existing.status == incoming.status
            && existing.summary == next_summary
        {
            return false;
        }
        existing.name = next_name;
        existing.status = incoming.status;
        existing.summary = next_summary;
        return true;
    }
    tools.push(incoming);
    if tools.len() > CHAT_STREAM_MAX_TOOLS {
        let excess = tools.len() - CHAT_STREAM_MAX_TOOLS;
        tools.drain(..excess);
    }
    true
}

impl ChatLiveTurn {
    pub fn from_busy(busy: Option<&ChatBusyProgress>, role: Option<&str>) -> Self {
        let mut tools = Vec::new();
        if let Some(b) = busy {
            for raw in &b.tools {
                if let Some(tool) = parse_tool_value(raw) {
                    upsert_tool(&mut tools, tool);
                }
            }
        }
        let role_owned = role.map(str::to_string);
        let status = if role == Some("compaction") {
            Some(ChatLiveStatus {
                phase: ChatStreamPhase::Compacting,
                detail: String::new(),
            })
        } else {
            None
        };
        Self {
            turn: busy.and_then(|b| b.turn),
            role: role_owned,
            agent: None,
            since: busy.map(|b| b.since.clone()).filter(|s| !s.is_empty()),
            text: busy
                .and_then(|b| b.text.as_deref())
                .map(|t| trim_tail_chars(t, CHAT_STREAM_TEXT_LIMIT))
                .unwrap_or_default(),
            tools,
            log: busy
                .map(|b| trim_tail_chars(&b.log, CHAT_STREAM_LOG_LIMIT))
                .unwrap_or_default(),
            status,
            connection: ChatStreamConnection::Connecting,
            retry_count: 0,
        }
    }

    pub fn apply_event(&mut self, event: &ChatStreamEvent) -> bool {
        match event {
            ChatStreamEvent::Ready(ready) => {
                if let Some(r) = ready.role.as_deref()
                    && (r == "assistant" || r == "compaction")
                {
                    self.role = Some(r.to_string());
                }
                if ready.turn.is_some() {
                    self.turn = ready.turn;
                }
                if ready.agent.is_some() {
                    self.agent = ready.agent.clone();
                }
                if ready.since.is_some() {
                    self.since = ready.since.clone();
                }
                self.text = trim_tail_chars(&ready.text, CHAT_STREAM_TEXT_LIMIT);
                self.tools.clear();
                for raw in &ready.tools {
                    if let Some(tool) = parse_tool_value(raw) {
                        upsert_tool(&mut self.tools, tool);
                    }
                }
                self.log = trim_tail_chars(&ready.log, CHAT_STREAM_LOG_LIMIT);
                self.status = if self.role.as_deref() == Some("compaction") {
                    Some(ChatLiveStatus {
                        phase: ChatStreamPhase::Compacting,
                        detail: String::new(),
                    })
                } else {
                    None
                };
                self.connection = ChatStreamConnection::Live;
                self.retry_count = 0;
                true
            }
            ChatStreamEvent::Delta { text, turn, .. } => {
                if let (Some(cur), Some(ev_turn)) = (self.turn, *turn)
                    && cur != ev_turn
                {
                    return false;
                }
                if text.is_empty() {
                    return false;
                }
                let mut next = String::with_capacity(self.text.len() + text.len());
                next.push_str(&self.text);
                next.push_str(text);
                self.text = trim_tail_chars(&next, CHAT_STREAM_TEXT_LIMIT);
                if matches!(
                    self.status.as_ref().map(|s| s.phase),
                    Some(ChatStreamPhase::Thinking | ChatStreamPhase::Working)
                ) {
                    self.status = None;
                }
                true
            }
            ChatStreamEvent::Tool(val) => {
                if let (Some(cur), Some(ev_turn)) =
                    (self.turn, val.get("turn").and_then(Value::as_i64))
                    && cur != ev_turn
                {
                    return false;
                }
                let Some(tool) = parse_tool_value(val) else {
                    return false;
                };
                let is_running = tool.status == ChatToolStatus::Running;
                let changed = upsert_tool(&mut self.tools, tool);
                let cleared = if is_running
                    && self.status.as_ref().map(|s| s.phase) == Some(ChatStreamPhase::Thinking)
                {
                    self.status = None;
                    true
                } else {
                    false
                };
                changed || cleared
            }
            ChatStreamEvent::Status(st) => {
                if let (Some(cur), Some(ev_turn)) = (self.turn, st.turn)
                    && cur != ev_turn
                {
                    return false;
                }
                let Some(phase) = ChatStreamPhase::parse(&st.phase) else {
                    return false;
                };
                let next = ChatLiveStatus {
                    phase,
                    detail: st.detail.clone(),
                };
                if self.status.as_ref() == Some(&next) {
                    return false;
                }
                self.status = Some(next);
                true
            }
            ChatStreamEvent::Log(val) => {
                if let (Some(cur), Some(ev_turn)) =
                    (self.turn, val.get("turn").and_then(Value::as_i64))
                    && cur != ev_turn
                {
                    return false;
                }
                let chunk = val.get("text").and_then(Value::as_str).unwrap_or("");
                if chunk.is_empty() {
                    return false;
                }
                let mut next = String::with_capacity(self.log.len() + chunk.len());
                next.push_str(&self.log);
                next.push_str(chunk);
                self.log = trim_tail_chars(&next, CHAT_STREAM_LOG_LIMIT);
                true
            }
            ChatStreamEvent::Done(_) | ChatStreamEvent::Unknown { .. } => false,
        }
    }

    pub fn apply_busy_snapshot(
        &mut self,
        busy: Option<&ChatBusyProgress>,
        role: Option<&str>,
    ) -> bool {
        let Some(busy) = busy else {
            return false;
        };
        if self.connection == ChatStreamConnection::Live {
            return false;
        }
        if let (Some(cur), Some(b_turn)) = (self.turn, busy.turn)
            && cur != b_turn
        {
            return false;
        }
        let mut changed = false;
        if self.turn.is_none() && busy.turn.is_some() {
            self.turn = busy.turn;
            changed = true;
        }
        if let Some(r) = role
            && self.role.as_deref() != Some(r)
        {
            self.role = Some(r.to_string());
            changed = true;
        }
        if !busy.since.is_empty() && self.since.as_deref() != Some(busy.since.as_str()) {
            self.since = Some(busy.since.clone());
            changed = true;
        }
        if let Some(text) = busy.text.as_deref()
            && text.len() >= self.text.len()
        {
            let trimmed = trim_tail_chars(text, CHAT_STREAM_TEXT_LIMIT);
            if trimmed != self.text {
                self.text = trimmed;
                changed = true;
            }
        }
        for raw in &busy.tools {
            if let Some(tool) = parse_tool_value(raw)
                && upsert_tool(&mut self.tools, tool)
            {
                changed = true;
            }
        }
        if busy.log.len() >= self.log.len() {
            let trimmed = trim_tail_chars(&busy.log, CHAT_STREAM_LOG_LIMIT);
            if trimmed != self.log {
                self.log = trimmed;
                changed = true;
            }
        }
        if self.role.as_deref() == Some("compaction") && self.status.is_none() {
            self.status = Some(ChatLiveStatus {
                phase: ChatStreamPhase::Compacting,
                detail: String::new(),
            });
            changed = true;
        }
        changed
    }

    pub fn record_disconnect(&mut self) {
        self.retry_count = self.retry_count.saturating_add(1);
        self.connection = if self.retry_count >= 2 {
            ChatStreamConnection::Fallback
        } else {
            ChatStreamConnection::Reconnecting
        };
    }
}

pub fn apply_done_to_thread(thread: &mut ChatMessagesResponse, done: &ChatStreamDone) -> bool {
    if done.conversation_id != thread.conversation.id {
        return false;
    }
    if let Some(msg) = &done.message {
        if let Some(existing) = thread.messages.iter_mut().find(|m| m.id == msg.id) {
            *existing = msg.clone();
        } else {
            thread.messages.push(msg.clone());
        }
        if let Some(finished_at) = msg.finished_at.as_deref().filter(|s| !s.is_empty()) {
            thread.conversation.updated_at = finished_at.to_string();
        }
        thread.busy = None;
        return true;
    }
    if matches!(
        done.status.as_str(),
        "idle" | "completed" | "failed" | "stopped" | "deleted"
    ) && thread.busy.is_some()
    {
        thread.busy = None;
        return true;
    }
    false
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MarkdownSegment {
    Text(String),
    CodeBlock {
        language: Option<String>,
        code: String,
        is_html_artifact: bool,
    },
}

pub fn is_html_artifact_code(language: Option<&str>, code: &str) -> bool {
    let lang = language.map(str::trim).unwrap_or("").to_ascii_lowercase();
    if lang != "html" && lang != "htm" {
        return false;
    }
    let lower = code.to_ascii_lowercase();
    lower.contains("<!doctype") || lower.contains("<html") || lower.contains("<body")
}

/// Split markdown text into prose segments and fenced code blocks so GPUI can render
/// prose with markdown formatting and code blocks with explicit monospace cards.
pub fn parse_markdown_segments(source: &str) -> Vec<MarkdownSegment> {
    let mut segments = Vec::new();
    let mut prose = String::new();
    let mut in_fence = false;
    let mut fence_lang: Option<String> = None;
    let mut fence_code = String::new();

    for line in source.split_inclusive('\n') {
        let trimmed = line.trim_start();
        if !in_fence {
            if let Some(rest) = trimmed.strip_prefix("```") {
                if !prose.trim().is_empty() {
                    segments.push(MarkdownSegment::Text(prose.trim_end().to_string()));
                }
                prose.clear();
                let lang = rest.trim();
                fence_lang = (!lang.is_empty()).then(|| lang.to_string());
                fence_code.clear();
                in_fence = true;
            } else {
                prose.push_str(line);
            }
        } else if trimmed.starts_with("```") {
            let code = fence_code.trim_end_matches('\n').to_string();
            let is_html = is_html_artifact_code(fence_lang.as_deref(), &code);
            segments.push(MarkdownSegment::CodeBlock {
                language: fence_lang.take(),
                code,
                is_html_artifact: is_html,
            });
            fence_code.clear();
            in_fence = false;
        } else {
            fence_code.push_str(line);
        }
    }

    if in_fence {
        let code = fence_code.trim_end_matches('\n').to_string();
        let is_html = is_html_artifact_code(fence_lang.as_deref(), &code);
        segments.push(MarkdownSegment::CodeBlock {
            language: fence_lang.take(),
            code,
            is_html_artifact: is_html,
        });
    } else if !prose.trim().is_empty() {
        segments.push(MarkdownSegment::Text(prose.trim_end().to_string()));
    }

    segments
}

pub fn has_web_only_features(text: Option<&str>, attachments: &[ChatAttachment]) -> bool {
    if attachments.iter().any(|a| {
        a.image
            || a.content_type.starts_with("image/")
            || a.name.to_ascii_lowercase().ends_with(".html")
            || a.name.to_ascii_lowercase().ends_with(".htm")
    }) {
        return true;
    }
    let Some(raw) = text else {
        return false;
    };
    parse_markdown_segments(raw).iter().any(|seg| {
        matches!(
            seg,
            MarkdownSegment::CodeBlock {
                is_html_artifact: true,
                ..
            }
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{ChatMessage, ChatStreamReady, ChatStreamStatus, Conversation};
    use serde_json::json;

    #[test]
    fn live_turn_applies_ready_delta_tool_status_log_and_ignores_stale_turn() {
        let mut live = ChatLiveTurn::from_busy(None, Some("assistant"));
        assert_eq!(live.connection, ChatStreamConnection::Connecting);

        let ready = ChatStreamEvent::Ready(ChatStreamReady {
            conversation_id: "c1".to_string(),
            turn: Some(7),
            role: Some("assistant".to_string()),
            agent: Some("claude".to_string()),
            running: true,
            since: Some("2026-12-15T00:00:00Z".to_string()),
            text: "Hello ".to_string(),
            tools: vec![json!({
                "id": "tool-1",
                "name": "read_file",
                "status": "running",
                "summary": "README.md"
            })],
            log: "init\n".to_string(),
        });
        assert!(live.apply_event(&ready));
        assert_eq!(live.connection, ChatStreamConnection::Live);
        assert_eq!(live.turn, Some(7));
        assert_eq!(live.text, "Hello ");
        assert_eq!(live.tools.len(), 1);
        assert_eq!(live.tools[0].status, ChatToolStatus::Running);

        // Status thinking -> cleared when delta arrives
        assert!(live.apply_event(&ChatStreamEvent::Status(ChatStreamStatus {
            turn: Some(7),
            phase: "thinking".to_string(),
            detail: "analyzing".to_string(),
        })));
        assert_eq!(
            live.status.as_ref().map(|s| s.phase),
            Some(ChatStreamPhase::Thinking)
        );

        // Mismatched turn is ignored
        assert!(!live.apply_event(&ChatStreamEvent::Delta {
            text: "WRONG".to_string(),
            turn: Some(6),
            raw: json!({}),
        }));
        assert_eq!(live.text, "Hello ");

        // Matching turn delta appends and clears thinking status
        assert!(live.apply_event(&ChatStreamEvent::Delta {
            text: "world!".to_string(),
            turn: Some(7),
            raw: json!({}),
        }));
        assert_eq!(live.text, "Hello world!");
        assert_eq!(live.status, None);

        // Tool update merges in place
        assert!(live.apply_event(&ChatStreamEvent::Tool(json!({
            "turn": 7,
            "id": "tool-1",
            "name": "read_file",
            "status": "completed",
            "summary": "README.md (40 lines)"
        }))));
        assert_eq!(live.tools.len(), 1);
        assert_eq!(live.tools[0].status, ChatToolStatus::Completed);
        assert_eq!(live.tools[0].summary, "README.md (40 lines)");

        // Log appends
        assert!(live.apply_event(&ChatStreamEvent::Log(json!({
            "turn": 7,
            "text": "done\n"
        }))));
        assert_eq!(live.log, "init\ndone\n");
    }

    #[test]
    fn live_turn_transitions_to_reconnecting_then_fallback_and_accepts_busy_poll() {
        let mut live = ChatLiveTurn::from_busy(None, Some("assistant"));
        live.record_disconnect();
        assert_eq!(live.connection, ChatStreamConnection::Reconnecting);
        live.record_disconnect();
        assert_eq!(live.connection, ChatStreamConnection::Fallback);

        let busy = ChatBusyProgress {
            since: "2026-12-15T00:00:00Z".to_string(),
            log: "step 1".to_string(),
            turn: Some(3),
            text: Some("Partial response".to_string()),
            tools: vec![
                json!({ "id": "t1", "name": "bash", "status": "running", "summary": "ls" }),
            ],
        };
        assert!(live.apply_busy_snapshot(Some(&busy), Some("assistant")));
        assert_eq!(live.text, "Partial response");
        assert_eq!(live.tools.len(), 1);
    }

    #[test]
    fn apply_done_to_thread_appends_message_and_clears_busy() {
        let mut thread = ChatMessagesResponse {
            conversation: Conversation {
                id: "c1".to_string(),
                updated_at: "2026-12-15T00:00:00Z".to_string(),
                ..Conversation::default()
            },
            messages: vec![ChatMessage {
                id: 1,
                role: "user".to_string(),
                text: Some("hi".to_string()),
                ..ChatMessage::default()
            }],
            busy: Some(ChatBusyProgress::default()),
        };

        let done = ChatStreamDone {
            conversation_id: "c1".to_string(),
            turn: Some(2),
            status: "completed".to_string(),
            failed: false,
            message: Some(ChatMessage {
                id: 2,
                role: "assistant".to_string(),
                text: Some("hello back".to_string()),
                finished_at: Some("2026-12-15T00:01:00Z".to_string()),
                ..ChatMessage::default()
            }),
        };

        assert!(apply_done_to_thread(&mut thread, &done));
        assert!(thread.busy.is_none());
        assert_eq!(thread.messages.len(), 2);
        assert_eq!(thread.conversation.updated_at, "2026-12-15T00:01:00Z");
    }

    #[test]
    fn parses_markdown_code_blocks_and_detects_web_only_features() {
        let md = "Intro text\n\n```rust\nfn main() {}\n```\n\n```html\n<!DOCTYPE html><html><body>Hi</body></html>\n```\n";
        let segs = parse_markdown_segments(md);
        assert_eq!(segs.len(), 3);
        assert_eq!(segs[0], MarkdownSegment::Text("Intro text".to_string()));
        assert_eq!(
            segs[1],
            MarkdownSegment::CodeBlock {
                language: Some("rust".to_string()),
                code: "fn main() {}".to_string(),
                is_html_artifact: false,
            }
        );
        assert_eq!(
            segs[2],
            MarkdownSegment::CodeBlock {
                language: Some("html".to_string()),
                code: "<!DOCTYPE html><html><body>Hi</body></html>".to_string(),
                is_html_artifact: true,
            }
        );
        assert!(has_web_only_features(Some(md), &[]));
        assert!(!has_web_only_features(Some("plain text"), &[]));
        assert!(has_web_only_features(
            Some("see image"),
            &[ChatAttachment {
                name: "shot.png".to_string(),
                size: 100,
                content_type: "image/png".to_string(),
                image: true,
                url: "/api/chat/file/shot.png".to_string(),
            }]
        ));
    }

    #[test]
    fn latest_readable_assistant_message_id_ignores_in_progress_and_non_assistant() {
        let mut thread = ChatMessagesResponse {
            conversation: Conversation {
                id: "c1".to_string(),
                read_id: Some(10),
                ..Conversation::default()
            },
            messages: vec![
                ChatMessage {
                    id: 10,
                    role: "assistant".to_string(),
                    text: Some("older reply".to_string()),
                    ..ChatMessage::default()
                },
                ChatMessage {
                    id: 11,
                    role: "user".to_string(),
                    text: Some("follow up".to_string()),
                    ..ChatMessage::default()
                },
                ChatMessage {
                    id: 12,
                    role: "assistant".to_string(),
                    text: None,
                    ..ChatMessage::default()
                },
                ChatMessage {
                    id: 13,
                    role: "compaction".to_string(),
                    text: Some("summary".to_string()),
                    ..ChatMessage::default()
                },
            ],
            busy: Some(ChatBusyProgress::default()),
        };

        // In-progress assistant (id 12, text None), user (11), and compaction (13) must not advance read_id.
        assert_eq!(latest_readable_assistant_message_id(&thread), None);

        // Once the assistant turn finishes with text, it becomes readable.
        thread.messages[2].text = Some("done!".to_string());
        assert_eq!(latest_readable_assistant_message_id(&thread), Some(12));

        // Already marked read at 12 -> no redundant mark_read needed.
        thread.conversation.read_id = Some(12);
        assert_eq!(latest_readable_assistant_message_id(&thread), None);
    }

    #[test]
    fn plan_chat_thread_sync_schedules_fallback_polling_and_sse_reconnects() {
        assert_eq!(
            plan_chat_thread_sync(false, false, Some(ChatStreamConnection::Fallback), true),
            ChatThreadSyncAction::ClearLiveTurn
        );
        assert_eq!(
            plan_chat_thread_sync(true, true, Some(ChatStreamConnection::Live), true),
            ChatThreadSyncAction::KeepActiveStream
        );
        assert_eq!(
            plan_chat_thread_sync(true, false, None, true),
            ChatThreadSyncAction::StartStream { delay_ms: 0 }
        );
        assert_eq!(
            plan_chat_thread_sync(true, false, Some(ChatStreamConnection::Reconnecting), true),
            ChatThreadSyncAction::StartStream {
                delay_ms: CHAT_RECONNECT_DELAY_MS
            }
        );
        assert_eq!(
            plan_chat_thread_sync(true, false, Some(ChatStreamConnection::Fallback), true),
            ChatThreadSyncAction::ScheduleFallbackPoll {
                delay_ms: CHAT_FALLBACK_POLL_DELAY_MS
            }
        );
        assert_eq!(
            plan_chat_thread_sync(true, false, None, false),
            ChatThreadSyncAction::ScheduleFallbackPoll {
                delay_ms: CHAT_FALLBACK_POLL_DELAY_MS
            }
        );
    }

    #[test]
    fn active_turn_role_detects_compaction_placeholder() {
        let thread = ChatMessagesResponse {
            messages: vec![
                ChatMessage {
                    id: 1,
                    role: "user".to_string(),
                    text: Some("hi".to_string()),
                    ..ChatMessage::default()
                },
                ChatMessage {
                    id: 2,
                    role: "compaction".to_string(),
                    text: None,
                    ..ChatMessage::default()
                },
            ],
            ..ChatMessagesResponse::default()
        };
        assert_eq!(active_turn_role(&thread), "compaction");
    }
}
