use crate::automations::AgentConf;
use crate::types::{
    ChatAttachment, ChatBtwStreamEvent, ChatBusyProgress, ChatEffectiveAgent, ChatMessage,
    ChatMessagesResponse, ChatSendFile, ChatStreamDone, ChatStreamEvent, Conversation, Project,
};
use chrono::{DateTime, Datelike, Duration, TimeZone};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

pub const CHAT_STREAM_TEXT_LIMIT: usize = 200_000;
pub const CHAT_STREAM_LOG_LIMIT: usize = 4_000;
pub const CHAT_STREAM_MAX_TOOLS: usize = 100;
pub const CHAT_RECONNECT_DELAY_MS: u64 = 2_000;
pub const CHAT_FALLBACK_POLL_DELAY_MS: u64 = 2_000;
pub const PROJECT_MEMORY_MAX_CHARS: usize = 4_000;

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

    pub fn apply_btw_event(&mut self, event: &ChatBtwStreamEvent) -> bool {
        match event {
            ChatBtwStreamEvent::Ready(ready) => {
                self.role = Some("assistant".to_string());
                if ready.turn.or(ready.message_id).is_some() {
                    self.turn = ready.turn.or(ready.message_id);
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
                self.status = None;
                self.connection = ChatStreamConnection::Live;
                self.retry_count = 0;
                true
            }
            ChatBtwStreamEvent::Delta { text, turn, raw } => {
                self.apply_event(&ChatStreamEvent::Delta {
                    text: text.clone(),
                    turn: *turn,
                    raw: raw.clone(),
                })
            }
            ChatBtwStreamEvent::Tool(val) => self.apply_event(&ChatStreamEvent::Tool(val.clone())),
            ChatBtwStreamEvent::Status(st) => {
                self.apply_event(&ChatStreamEvent::Status(st.clone()))
            }
            ChatBtwStreamEvent::Log(val) => self.apply_event(&ChatStreamEvent::Log(val.clone())),
            ChatBtwStreamEvent::Done(_) | ChatBtwStreamEvent::Unknown { .. } => false,
        }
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

pub const COMPOSER_MAX_FILE_BYTES: u64 = 20 * 1024 * 1024;
pub const COMPOSER_MAX_FILES: usize = 10;
pub const COMPOSER_MAX_TOTAL_BYTES: u64 = 45 * 1024 * 1024;
pub const HTML_ARTIFACT_MAX_BYTES: u64 = 5 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DraftAttachment {
    pub name: String,
    pub content_type: String,
    pub bytes: Vec<u8>,
    pub is_image: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ChatDraftTarget {
    Conversation(String),
    NewDraft,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ChatDraftKey {
    pub profile_id: String,
    pub project_id: String,
    pub target: ChatDraftTarget,
}

impl ChatDraftKey {
    pub fn conversation(
        profile_id: impl Into<String>,
        project_id: impl Into<String>,
        conversation_id: impl Into<String>,
    ) -> Self {
        Self {
            profile_id: profile_id.into(),
            project_id: project_id.into(),
            target: ChatDraftTarget::Conversation(conversation_id.into()),
        }
    }

    pub fn new_draft(profile_id: impl Into<String>, project_id: impl Into<String>) -> Self {
        Self {
            profile_id: profile_id.into(),
            project_id: project_id.into(),
            target: ChatDraftTarget::NewDraft,
        }
    }

    pub fn from_selection(
        profile_id: Option<&str>,
        project_id: Option<&str>,
        conversation_id: Option<&str>,
    ) -> Option<Self> {
        let profile_id = profile_id?.trim();
        let project_id = project_id?.trim();
        if profile_id.is_empty() || project_id.is_empty() {
            return None;
        }
        let target = match conversation_id.map(str::trim).filter(|s| !s.is_empty()) {
            Some(cid) => ChatDraftTarget::Conversation(cid.to_string()),
            None => ChatDraftTarget::NewDraft,
        };
        Some(Self {
            profile_id: profile_id.to_string(),
            project_id: project_id.to_string(),
            target,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ChatDraft {
    pub text: String,
    pub attachments: Vec<DraftAttachment>,
    pub selected_repo: Option<String>,
    pub selected_agent: Option<AgentConf>,
}

impl ChatDraft {
    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
            && self.attachments.is_empty()
            && self.selected_repo.is_none()
            && self.selected_agent.as_ref().is_none_or(AgentConf::is_empty)
    }
}

/// Isolated draft and in-flight send tracker keyed by `(profile_id, project_id, conversation | NewDraft)`.
#[derive(Debug, Clone, Default)]
pub struct ChatDraftStore {
    drafts: HashMap<ChatDraftKey, ChatDraft>,
    in_flight_sends: HashSet<ChatDraftKey>,
}

impl ChatDraftStore {
    pub fn get(&self, key: &ChatDraftKey) -> Option<&ChatDraft> {
        self.drafts.get(key)
    }

    pub fn draft_or_default(&self, key: &ChatDraftKey) -> ChatDraft {
        self.drafts.get(key).cloned().unwrap_or_default()
    }

    pub fn set_text(&mut self, key: ChatDraftKey, text: String) {
        let entry = self.drafts.entry(key.clone()).or_default();
        entry.text = text;
        if entry.is_empty() {
            self.drafts.remove(&key);
        }
    }

    pub fn set_attachments(&mut self, key: ChatDraftKey, attachments: Vec<DraftAttachment>) {
        let entry = self.drafts.entry(key.clone()).or_default();
        entry.attachments = attachments;
        if entry.is_empty() {
            self.drafts.remove(&key);
        }
    }

    pub fn set_selected_repo(&mut self, key: ChatDraftKey, repo: Option<String>) {
        let normalized = repo
            .map(|r| r.trim().to_string())
            .filter(|r| !r.is_empty());
        let entry = self.drafts.entry(key.clone()).or_default();
        entry.selected_repo = normalized;
        if entry.is_empty() {
            self.drafts.remove(&key);
        }
    }

    pub fn set_selected_agent(&mut self, key: ChatDraftKey, agent: Option<AgentConf>) {
        let normalized = agent.and_then(|a| a.normalized());
        let entry = self.drafts.entry(key.clone()).or_default();
        entry.selected_agent = normalized;
        if entry.is_empty() {
            self.drafts.remove(&key);
        }
    }

    /// Save composer text and attachments for `key`, preserving `selected_repo` and `selected_agent`.
    pub fn save_composer(
        &mut self,
        key: ChatDraftKey,
        text: String,
        attachments: Vec<DraftAttachment>,
    ) {
        let entry = self.drafts.entry(key.clone()).or_default();
        entry.text = text;
        entry.attachments = attachments;
        if entry.is_empty() {
            self.drafts.remove(&key);
        }
    }

    pub fn clear(&mut self, key: &ChatDraftKey) -> Option<ChatDraft> {
        self.drafts.remove(key)
    }

    /// Move a draft (text + attachments) from `from` to `to`, e.g. when conversation creation
    /// succeeds but the first message send fails.
    pub fn move_composer_draft(&mut self, from: &ChatDraftKey, to: ChatDraftKey) {
        if let Some(mut old) = self.drafts.remove(from) {
            old.selected_repo = None;
            old.selected_agent = None;
            if !old.is_empty() {
                self.drafts.insert(to, old);
            }
        }
    }

    pub fn remove_profile(&mut self, profile_id: &str) {
        self.drafts.retain(|k, _| k.profile_id != profile_id);
        self.in_flight_sends.retain(|k| k.profile_id != profile_id);
    }

    pub fn mark_sending(&mut self, key: ChatDraftKey) {
        self.in_flight_sends.insert(key);
    }

    /// Clear only the in-flight send marker without modifying any saved composer draft.
    pub fn finish_sending(&mut self, key: &ChatDraftKey) {
        self.in_flight_sends.remove(key);
    }

    pub fn is_sending(&self, key: &ChatDraftKey) -> bool {
        self.in_flight_sends.contains(key)
    }

    /// Complete an in-flight send for `sent_key`.
    ///
    /// Returns `true` if and only if the send succeeded AND `active_key` still matches `sent_key`
    /// (meaning the visible composer belongs to `sent_key` and should also be cleared).
    /// When `active_key` has moved to a different conversation/project/profile, `sent_key`'s stored
    /// draft is cleared on success while the active draft is left untouched.
    pub fn complete_send(
        &mut self,
        sent_key: &ChatDraftKey,
        active_key: Option<&ChatDraftKey>,
        succeeded: bool,
    ) -> bool {
        self.in_flight_sends.remove(sent_key);
        if succeeded {
            self.drafts.remove(sent_key);
            active_key == Some(sent_key)
        } else {
            false
        }
    }
}

/// Whether `project` should display the "대화할 레포" picker when composing a new conversation,
/// matching web `NewThread` (`project.unsorted && project.repos.length > 1`).
pub fn project_supports_new_chat_repo_picker(project: &Project) -> bool {
    project.unsorted && project.repos.len() > 1
}

/// Resolve the repo name to pass to `create_conversation` for a new conversation in `project`.
/// Returns `None` when the project does not use the multi-repo picker.
pub fn resolve_new_chat_repo(project: &Project, selected_repo: Option<&str>) -> Option<String> {
    if !project_supports_new_chat_repo_picker(project) {
        return None;
    }
    if let Some(sel) = selected_repo
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .filter(|s| project.repos.iter().any(|r| r.name == *s))
    {
        return Some(sel.to_string());
    }
    if let Some(default_repo) = project
        .repo
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .filter(|s| project.repos.iter().any(|r| r.name == *s))
    {
        return Some(default_repo.to_string());
    }
    project
        .repos
        .iter()
        .find(|r| r.default)
        .or_else(|| project.repos.first())
        .map(|r| r.name.clone())
}

/// Whether the effective repo (or project) has a valid working path (`path_ok`) for sending.
pub fn new_chat_repo_path_ok(project: &Project, selected_repo: Option<&str>) -> bool {
    if let Some(repo_name) = resolve_new_chat_repo(project, selected_repo)
        && let Some(r) = project.repos.iter().find(|r| r.name == repo_name)
    {
        return r.path_ok;
    }
    project.path_ok
}

/// Build the next per-conversation agent override after selecting a provider/tool.
/// Passing `None` or an empty string resets the conversation back to the global chat default.
pub fn chat_agent_select_tool(tool: Option<&str>) -> Option<AgentConf> {
    let clean_tool = tool.map(str::trim).filter(|s| !s.is_empty())?;
    Some(AgentConf {
        tool: Some(clean_tool.to_string()),
        model: None,
        effort: None,
        ultracode: None,
        ..AgentConf::default()
    })
}

/// Build the next per-conversation agent override after selecting a model (or `None` for CLI default).
/// Preserves the current/effective tool, and keeps effort only if it remains valid for the new model.
pub fn chat_agent_select_model(
    current_override: Option<&AgentConf>,
    effective: &ChatEffectiveAgent,
    model: Option<&str>,
    valid_efforts: &[String],
) -> Option<AgentConf> {
    let tool = current_override
        .and_then(|c| c.tool.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            let t = effective.tool.trim();
            (!t.is_empty()).then_some(t)
        })
        .map(str::to_string);
    let clean_model = model
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let prev_effort = current_override
        .and_then(|c| c.effort.as_deref())
        .or(effective.effort.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let effort = prev_effort
        .filter(|ef| valid_efforts.is_empty() || valid_efforts.iter().any(|v| v == ef))
        .map(str::to_string);
    let ultracode = current_override
        .and_then(|c| c.ultracode)
        .or_else(|| effective.ultracode.then_some(true))
        .filter(|&v| v)
        .filter(|_| tool.as_deref() == Some("claude"));

    AgentConf {
        tool,
        model: clean_model,
        effort,
        ultracode,
        ..AgentConf::default()
    }
    .normalized()
}

/// Build the next per-conversation agent override after selecting an effort (or `None` for CLI default).
/// Preserves the current/effective tool and model.
pub fn chat_agent_select_effort(
    current_override: Option<&AgentConf>,
    effective: &ChatEffectiveAgent,
    effort: Option<&str>,
) -> Option<AgentConf> {
    let tool = current_override
        .and_then(|c| c.tool.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            let t = effective.tool.trim();
            (!t.is_empty()).then_some(t)
        })
        .map(str::to_string);
    let model = current_override
        .and_then(|c| c.model.as_deref())
        .or(effective.model.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let clean_effort = effort
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let ultracode = current_override
        .and_then(|c| c.ultracode)
        .or_else(|| effective.ultracode.then_some(true))
        .filter(|&v| v)
        .filter(|_| tool.as_deref() == Some("claude"));

    AgentConf {
        tool,
        model,
        effort: clean_effort,
        ultracode,
        ..AgentConf::default()
    }
    .normalized()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ConversationDateGroup {
    Today,
    Yesterday,
    ThisWeek,
    Older,
}

impl ConversationDateGroup {
    pub const ALL: [Self; 4] = [Self::Today, Self::Yesterday, Self::ThisWeek, Self::Older];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Today => "오늘",
            Self::Yesterday => "어제",
            Self::ThisWeek => "이번 주",
            Self::Older => "이전",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConversationGroupSection<'a> {
    pub group: ConversationDateGroup,
    pub items: Vec<&'a Conversation>,
}

/// Classify a conversation's RFC3339 timestamp (`updated_at`) into
/// 오늘 / 어제 / 이번 주 (from Monday) / 이전 using `now`'s timezone,
/// matching web `ConversationList.tsx`.
/// Empty or unparseable timestamps fall into `ConversationDateGroup::Older`.
pub fn classify_conversation_date_group<Tz: TimeZone>(
    updated_at: &str,
    now: &DateTime<Tz>,
) -> ConversationDateGroup {
    let trimmed = updated_at.trim();
    if trimmed.is_empty() {
        return ConversationDateGroup::Older;
    }
    let Ok(parsed) = DateTime::parse_from_rfc3339(trimmed) else {
        return ConversationDateGroup::Older;
    };
    let conv_date = parsed.with_timezone(&now.timezone()).date_naive();
    let today = now.date_naive();
    if conv_date >= today {
        return ConversationDateGroup::Today;
    }
    if let Some(yesterday) = today.pred_opt()
        && conv_date >= yesterday
    {
        return ConversationDateGroup::Yesterday;
    }
    let days_from_monday = i64::from(today.weekday().num_days_from_monday());
    let monday = today - Duration::days(days_from_monday);
    if conv_date >= monday {
        ConversationDateGroup::ThisWeek
    } else {
        ConversationDateGroup::Older
    }
}

/// Whether `conversation` matches `query` by case-insensitive substring match against
/// `title` or `preview`, matching web `ConversationList.tsx`.
pub fn conversation_matches_query(conversation: &Conversation, query: &str) -> bool {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return true;
    }
    if conversation.title.to_lowercase().contains(&q) {
        return true;
    }
    conversation
        .preview
        .as_deref()
        .is_some_and(|p| p.to_lowercase().contains(&q))
}

/// Filter `conversations` by `query` and group them into non-empty date sections
/// (오늘 / 어제 / 이번 주 / 이전), preserving relative order within each group.
pub fn filter_and_group_conversations<'a, Tz: TimeZone>(
    conversations: &'a [Conversation],
    query: &str,
    now: &DateTime<Tz>,
) -> Vec<ConversationGroupSection<'a>> {
    let mut today = Vec::new();
    let mut yesterday = Vec::new();
    let mut this_week = Vec::new();
    let mut older = Vec::new();

    for conv in conversations {
        if !conversation_matches_query(conv, query) {
            continue;
        }
        match classify_conversation_date_group(&conv.updated_at, now) {
            ConversationDateGroup::Today => today.push(conv),
            ConversationDateGroup::Yesterday => yesterday.push(conv),
            ConversationDateGroup::ThisWeek => this_week.push(conv),
            ConversationDateGroup::Older => older.push(conv),
        }
    }

    [
        (ConversationDateGroup::Today, today),
        (ConversationDateGroup::Yesterday, yesterday),
        (ConversationDateGroup::ThisWeek, this_week),
        (ConversationDateGroup::Older, older),
    ]
    .into_iter()
    .filter(|(_, items)| !items.is_empty())
    .map(|(group, items)| ConversationGroupSection { group, items })
    .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HtmlArtifactKind {
    Html,
    Svg,
}

impl HtmlArtifactKind {
    pub const fn badge(self) -> &'static str {
        match self {
            Self::Html => "HTML",
            Self::Svg => "SVG",
        }
    }
}

pub fn infer_content_type(name: &str) -> &'static str {
    let lower = name.trim().to_ascii_lowercase();
    if lower.ends_with(".png") {
        "image/png"
    } else if lower.ends_with(".jpg") || lower.ends_with(".jpeg") {
        "image/jpeg"
    } else if lower.ends_with(".gif") {
        "image/gif"
    } else if lower.ends_with(".webp") {
        "image/webp"
    } else if lower.ends_with(".bmp") {
        "image/bmp"
    } else if lower.ends_with(".svg") {
        "image/svg+xml"
    } else if lower.ends_with(".html") || lower.ends_with(".htm") {
        "text/html"
    } else if lower.ends_with(".pdf") {
        "application/pdf"
    } else if lower.ends_with(".json") {
        "application/json"
    } else if lower.ends_with(".txt") || lower.ends_with(".md") || lower.ends_with(".log") {
        "text/plain"
    } else {
        "application/octet-stream"
    }
}

pub fn is_image_filename(name: &str) -> bool {
    let mime = infer_content_type(name);
    mime.starts_with("image/") && mime != "image/svg+xml"
}

pub fn validate_draft_attachments(
    current_sizes: &[u64],
    added: &[(&str, u64)],
) -> Result<(), String> {
    for (name, size) in added {
        if *size > COMPOSER_MAX_FILE_BYTES {
            return Err(format!("{name}: 파일이 너무 커요 (파일당 20MB까지)"));
        }
    }
    if current_sizes.len() + added.len() > COMPOSER_MAX_FILES {
        return Err(format!("첨부는 한 번에 {COMPOSER_MAX_FILES}개까지예요"));
    }
    let current_total: u64 = current_sizes.iter().copied().sum();
    let added_total: u64 = added.iter().map(|(_, s)| *s).sum();
    if current_total.saturating_add(added_total) > COMPOSER_MAX_TOTAL_BYTES {
        return Err("첨부가 너무 커요 (한 메시지에 45MB까지)".to_string());
    }
    Ok(())
}

pub fn validate_replace_draft_attachment(
    current_sizes: &[u64],
    index: usize,
    replacement_name: &str,
    replacement_size: u64,
) -> Result<(), String> {
    if index >= current_sizes.len() {
        return Err("대상 첨부를 찾을 수 없어요".to_string());
    }
    if replacement_size > COMPOSER_MAX_FILE_BYTES {
        return Err(format!(
            "{replacement_name}: 파일이 너무 커요 (파일당 20MB까지)"
        ));
    }
    let total_without_index: u64 = current_sizes
        .iter()
        .enumerate()
        .filter_map(|(i, s)| (i != index).then_some(*s))
        .sum();
    if total_without_index.saturating_add(replacement_size) > COMPOSER_MAX_TOTAL_BYTES {
        return Err("첨부가 너무 커요 (한 메시지에 45MB까지)".to_string());
    }
    Ok(())
}

/// Standard RFC 4648 base64 encoder (zero extra dependencies).
pub fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    let (chunks, rem) = input.as_chunks::<3>();
    for chunk in chunks {
        let n = ((chunk[0] as u32) << 16) | ((chunk[1] as u32) << 8) | (chunk[2] as u32);
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 6) & 0x3f) as usize] as char);
        out.push(TABLE[(n & 0x3f) as usize] as char);
    }
    match rem.len() {
        1 => {
            let n = (rem[0] as u32) << 16;
            out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
            out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
            out.push('=');
            out.push('=');
        }
        2 => {
            let n = ((rem[0] as u32) << 16) | ((rem[1] as u32) << 8);
            out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
            out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
            out.push(TABLE[((n >> 6) & 0x3f) as usize] as char);
            out.push('=');
        }
        _ => {}
    }
    out
}

pub fn build_chat_send_files(drafts: &[DraftAttachment]) -> Result<Vec<ChatSendFile>, String> {
    let added: Vec<(&str, u64)> = drafts
        .iter()
        .map(|d| (d.name.as_str(), d.bytes.len() as u64))
        .collect();
    validate_draft_attachments(&[], &added)?;
    Ok(drafts
        .iter()
        .map(|d| ChatSendFile {
            name: if d.name.trim().is_empty() {
                "file".to_string()
            } else {
                d.name.clone()
            },
            data: encode_base64(&d.bytes),
        })
        .collect())
}

pub fn html_artifact_kind(att: &ChatAttachment) -> Option<HtmlArtifactKind> {
    if att.image {
        return None;
    }
    let lower = att.name.trim().to_ascii_lowercase();
    if lower.ends_with(".html") || lower.ends_with(".htm") {
        return Some(HtmlArtifactKind::Html);
    }
    if lower.ends_with(".svg") {
        return Some(HtmlArtifactKind::Svg);
    }
    let mime = att
        .content_type
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if mime == "text/html" || mime == "application/xhtml+xml" {
        return Some(HtmlArtifactKind::Html);
    }
    if mime == "image/svg+xml" {
        return Some(HtmlArtifactKind::Svg);
    }
    None
}

pub fn is_html_artifact_attachment(att: &ChatAttachment) -> bool {
    html_artifact_kind(att).is_some()
}

pub fn format_artifact_size(bytes: u64) -> String {
    if bytes == 0 {
        return "0B".to_string();
    }
    if bytes < 1024 {
        return format!("{bytes}B");
    }
    if bytes < 1024 * 1024 {
        let kb = ((bytes as f64) / 1024.0).round().max(1.0) as u64;
        return format!("{kb}KB");
    }
    format!("{:.1}MB", (bytes as f64) / (1024.0 * 1024.0))
}

pub fn build_artifact_preview_html(source: &str, kind: HtmlArtifactKind) -> String {
    match kind {
        HtmlArtifactKind::Html => source.to_string(),
        HtmlArtifactKind::Svg => format!(
            "<!DOCTYPE html><html><head><meta charset=\"utf-8\"><style>html,body{{margin:0;padding:12px;box-sizing:border-box;width:100%;height:100%;display:flex;align-items:center;justify-content:center;background:white;overflow:auto;}}svg{{max-width:100%;max-height:100%;height:auto;}}</style></head><body>{source}</body></html>"
        ),
    }
}

/// Maximum bubble width relative to the timeline viewport, matching web `Messages.tsx` (`max-w-[85%]`).
pub const CHAT_BUBBLE_MAX_WIDTH_RATIO: f32 = 0.85;

/// Distance from the bottom (in logical pixels) within which the timeline stays pinned
/// to the latest message during streaming, matching web `Messages.tsx` (`< 64`).
pub const CHAT_SCROLL_PIN_THRESHOLD_PX: f32 = 64.0;

/// Horizontal alignment of a chat message row in the timeline, matching web `Messages.tsx`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChatBubbleAlignment {
    /// Right-aligned (`justify-end`): user messages.
    End,
    /// Left-aligned (`justify-start`): assistant and live streaming messages.
    Start,
    /// Centered full-width divider: compaction status messages.
    Center,
}

pub fn chat_bubble_alignment(role: &str) -> ChatBubbleAlignment {
    match role {
        "user" => ChatBubbleAlignment::End,
        "compaction" | "reset" => ChatBubbleAlignment::Center,
        _ => ChatBubbleAlignment::Start,
    }
}

/// Parse a `/btw` or `/btw <question>` slash command from composer text.
/// Returns `Some(question)` (empty string if bare `/btw`) when matched, or `None` otherwise.
pub fn parse_btw_command(input: &str) -> Option<&str> {
    let trimmed = input.trim();
    if trimmed == "/btw" {
        return Some("");
    }
    let rest = trimmed.strip_prefix("/btw")?;
    let first = rest.chars().next()?;
    if !first.is_whitespace() {
        return None;
    }
    Some(rest.trim())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchSnippetPart {
    pub text: String,
    pub highlighted: bool,
}

fn unescape_html_basic(input: &str) -> String {
    input
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

/// Parse an FTS5 HTML-escaped snippet containing `<mark>...</mark>` into plain + highlighted parts.
pub fn parse_search_snippet_highlights(snippet: &str) -> Vec<SearchSnippetPart> {
    let mut parts = Vec::new();
    let mut rest = snippet;
    while let Some(start) = rest.find("<mark>") {
        let before = &rest[..start];
        if !before.is_empty() {
            parts.push(SearchSnippetPart {
                text: unescape_html_basic(before),
                highlighted: false,
            });
        }
        let after_open = &rest[start + "<mark>".len()..];
        if let Some(end) = after_open.find("</mark>") {
            let inner = &after_open[..end];
            if !inner.is_empty() {
                parts.push(SearchSnippetPart {
                    text: unescape_html_basic(inner),
                    highlighted: true,
                });
            }
            rest = &after_open[end + "</mark>".len()..];
        } else {
            parts.push(SearchSnippetPart {
                text: unescape_html_basic(after_open),
                highlighted: true,
            });
            rest = "";
            break;
        }
    }
    if !rest.is_empty() {
        parts.push(SearchSnippetPart {
            text: unescape_html_basic(rest),
            highlighted: false,
        });
    }
    parts
}

/// Filter conversations to non-main read-only archives.
pub fn archived_conversations(conversations: &[Conversation]) -> Vec<&Conversation> {
    conversations.iter().filter(|c| !c.is_main).collect()
}

const SCROLL_METRIC_EPSILON_PX: f32 = 1.0;

/// Return whether the GPUI scroll container (`offset_y <= 0`, `max_offset_y >= 0`) is
/// within [`CHAT_SCROLL_PIN_THRESHOLD_PX`] of the bottom.
pub fn is_timeline_near_bottom(offset_y: f32, max_offset_y: f32) -> bool {
    if !offset_y.is_finite() || !max_offset_y.is_finite() || max_offset_y <= 0.0 {
        return true;
    }
    let distance_from_bottom = (max_offset_y + offset_y).max(0.0);
    distance_from_bottom < CHAT_SCROLL_PIN_THRESHOLD_PX
}

pub const DEFAULT_CHAT_PAGE_LIMIT: usize = 50;
pub const CHAT_LOAD_OLDER_THRESHOLD_PX: f32 = 200.0;

#[derive(Debug, Clone, Copy, PartialEq)]
struct PrependAnchor {
    prev_offset_y: f32,
    prev_max_offset_y: f32,
}

/// Merge a newly fetched latest page into the currently loaded thread without
/// discarding older history already scrolled into view.
pub fn merge_latest_thread(
    current: Option<&ChatMessagesResponse>,
    incoming: ChatMessagesResponse,
) -> ChatMessagesResponse {
    let Some(cur) = current else {
        return incoming;
    };
    if cur.conversation.id != incoming.conversation.id
        || cur.messages.is_empty()
        || incoming.messages.is_empty()
    {
        return incoming;
    }
    let cur_min_id = cur.messages.iter().map(|m| m.id).min();
    let inc_min_id = incoming.messages.iter().map(|m| m.id).min();
    let keep_older_cursor = match (cur_min_id, inc_min_id) {
        (Some(c), Some(i)) => c < i,
        _ => false,
    };

    // Keep already-loaded older history strictly before the incoming window;
    // treat the incoming latest page as authoritative for ids >= inc_min_id
    // so omitted rows (e.g. a failed compaction) are dropped cleanly.
    let mut messages: Vec<ChatMessage> = if let Some(min_id) = inc_min_id {
        cur.messages
            .iter()
            .filter(|m| m.id < min_id)
            .cloned()
            .collect()
    } else {
        Vec::new()
    };
    messages.extend(incoming.messages);
    messages.sort_by_key(|m| m.id);

    ChatMessagesResponse {
        conversation: incoming.conversation,
        messages,
        busy: incoming.busy,
        has_more: if keep_older_cursor {
            cur.has_more
        } else {
            incoming.has_more
        },
        next_before: if keep_older_cursor {
            cur.next_before
        } else {
            incoming.next_before
        },
    }
}

/// Prepend an older cursor page onto `current`, deduplicating by message `id`
/// while preserving newer live/conversation state on `current`.
/// Returns the number of newly inserted messages.
pub fn merge_older_thread_page(
    current: &mut ChatMessagesResponse,
    older: ChatMessagesResponse,
) -> usize {
    if current.conversation.id != older.conversation.id {
        return 0;
    }
    let existing_ids: HashSet<i64> = current.messages.iter().map(|m| m.id).collect();
    let mut added = 0usize;
    for msg in older.messages {
        if !existing_ids.contains(&msg.id) {
            current.messages.push(msg);
            added += 1;
        }
    }
    if added > 0 {
        current.messages.sort_by_key(|m| m.id);
    }
    current.has_more = older.has_more;
    current.next_before = older.next_before;
    added
}

/// Scroll action emitted by [`ChatScrollTracker`] for the desktop timeline container.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ChatScrollAction {
    /// Leave the current scroll offset untouched (e.g. user scrolled up to read).
    KeepPosition,
    /// Reset scroll offset to `(0, 0)` when switching or clearing conversations.
    ResetToTop,
    /// Scroll to the bottom of the timeline on the next prepaint.
    ScrollToBottom,
    /// Preserve the visible viewport anchor after prepending older messages.
    PreserveOffset { offset_y: f32 },
}

/// Tracks auto-scroll pinning for the project chat timeline across initial loads,
/// live streaming updates, fallback polling, async layout expansion, and
/// short↔long conversation switches.
#[derive(Debug, Clone, PartialEq)]
pub struct ChatScrollTracker {
    conversation_id: Option<String>,
    pinned_to_bottom: bool,
    awaiting_initial_load: bool,
    pending_scroll_to_bottom: bool,
    pending_prepend_anchor: Option<PrependAnchor>,
    last_message_count: usize,
    last_live_active: bool,
    last_offset_y: Option<f32>,
    last_max_offset_y: Option<f32>,
}

impl Default for ChatScrollTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl ChatScrollTracker {
    pub fn new() -> Self {
        Self {
            conversation_id: None,
            pinned_to_bottom: true,
            awaiting_initial_load: false,
            pending_scroll_to_bottom: false,
            pending_prepend_anchor: None,
            last_message_count: 0,
            last_live_active: false,
            last_offset_y: None,
            last_max_offset_y: None,
        }
    }

    pub fn is_pinned_to_bottom(&self) -> bool {
        self.pinned_to_bottom
    }

    pub fn has_pending_scroll_to_bottom(&self) -> bool {
        self.pending_scroll_to_bottom
    }

    /// Consume the pending bottom-scroll flag when scheduling `ScrollHandle::scroll_to_bottom()`
    /// during render.
    pub fn take_pending_scroll_to_bottom(&mut self) -> bool {
        std::mem::take(&mut self.pending_scroll_to_bottom)
    }

    /// Return whether scrolling near the top should trigger an automatic older-page fetch.
    pub fn should_load_older(
        &self,
        offset_y: f32,
        max_offset_y: f32,
        has_more: bool,
        loading_older: bool,
        has_error: bool,
    ) -> bool {
        if !has_more
            || loading_older
            || has_error
            || self.awaiting_initial_load
            || self.pending_scroll_to_bottom
            || self.pending_prepend_anchor.is_some()
            || self.pinned_to_bottom
        {
            return false;
        }
        if !offset_y.is_finite() || !max_offset_y.is_finite() {
            return false;
        }
        max_offset_y > SCROLL_METRIC_EPSILON_PX
            && (-offset_y).max(0.0) <= CHAT_LOAD_OLDER_THRESHOLD_PX
    }

    /// Record that older messages were prepended above the current viewport.
    /// Stores the pre-prepend scroll metrics so the next layout pass preserves the visible message.
    pub fn on_older_prepended(
        &mut self,
        offset_y: f32,
        max_offset_y: f32,
        message_count: usize,
    ) {
        self.pinned_to_bottom = false;
        self.pending_scroll_to_bottom = false;
        self.last_message_count = message_count;
        if offset_y.is_finite() && max_offset_y.is_finite() {
            self.pending_prepend_anchor = Some(PrependAnchor {
                prev_offset_y: offset_y,
                prev_max_offset_y: max_offset_y,
            });
        }
    }

    fn sync_pin_from_scroll(&mut self, offset_y: f32, max_offset_y: f32) {
        if self.pending_scroll_to_bottom || self.awaiting_initial_load {
            return;
        }
        if !offset_y.is_finite() || !max_offset_y.is_finite() {
            return;
        }
        if is_timeline_near_bottom(offset_y, max_offset_y) {
            self.pinned_to_bottom = true;
            return;
        }
        let content_grew_without_user_scroll_up = self.pinned_to_bottom
            && self
                .last_max_offset_y
                .is_some_and(|prev_max| max_offset_y > prev_max + SCROLL_METRIC_EPSILON_PX)
            && self
                .last_offset_y
                .is_some_and(|prev_off| offset_y <= prev_off + SCROLL_METRIC_EPSILON_PX);
        if !content_grew_without_user_scroll_up {
            self.pinned_to_bottom = false;
        }
    }

    /// Record that the user entered the project chat view from another route/tab.
    /// Re-pins to bottom and resets cached layout metrics because the scroll container
    /// is mounting fresh.
    pub fn on_chat_entered(&mut self, has_loaded_thread: bool) -> ChatScrollAction {
        self.pinned_to_bottom = true;
        self.pending_prepend_anchor = None;
        self.last_offset_y = None;
        self.last_max_offset_y = None;
        if has_loaded_thread {
            self.awaiting_initial_load = false;
            self.pending_scroll_to_bottom = true;
            ChatScrollAction::ScrollToBottom
        } else {
            self.awaiting_initial_load = true;
            self.pending_scroll_to_bottom = false;
            ChatScrollAction::ResetToTop
        }
    }

    /// Record that a conversation was selected. If the conversation changed, reset
    /// scroll position to top and arm initial bottom-scroll once its thread loads.
    pub fn on_conversation_selected(&mut self, conversation_id: &str) -> ChatScrollAction {
        if self.conversation_id.as_deref() == Some(conversation_id) {
            return ChatScrollAction::KeepPosition;
        }
        self.conversation_id = Some(conversation_id.to_string());
        self.pinned_to_bottom = true;
        self.awaiting_initial_load = true;
        self.pending_scroll_to_bottom = false;
        self.pending_prepend_anchor = None;
        self.last_message_count = 0;
        self.last_live_active = false;
        self.last_offset_y = None;
        self.last_max_offset_y = None;
        ChatScrollAction::ResetToTop
    }

    /// Record that `GET /api/chat/messages` resolved for `conversation_id`.
    pub fn on_thread_loaded(
        &mut self,
        conversation_id: &str,
        message_count: usize,
        is_busy: bool,
        offset_y: f32,
        max_offset_y: f32,
    ) -> ChatScrollAction {
        let switched = self.conversation_id.as_deref() != Some(conversation_id);
        if switched || self.awaiting_initial_load {
            self.conversation_id = Some(conversation_id.to_string());
            self.awaiting_initial_load = false;
            self.pinned_to_bottom = true;
            self.pending_scroll_to_bottom = true;
            self.last_message_count = message_count;
            self.last_live_active = is_busy;
            self.last_offset_y = None;
            self.last_max_offset_y = None;
            return ChatScrollAction::ScrollToBottom;
        }

        self.sync_pin_from_scroll(offset_y, max_offset_y);
        let content_changed = message_count != self.last_message_count
            || is_busy
            || self.last_live_active != is_busy;
        self.last_message_count = message_count;
        self.last_live_active = is_busy;

        if self.pinned_to_bottom && content_changed {
            self.pending_scroll_to_bottom = true;
            ChatScrollAction::ScrollToBottom
        } else {
            ChatScrollAction::KeepPosition
        }
    }

    /// Observe the timeline container's post-layout scroll metrics after prepaint.
    ///
    /// In GPUI, markdown `TextView` blocks (long prose, tables, code blocks, inline code)
    /// and async attachments can increase `max_offset_y` on frames *after* the initial
    /// `ScrollHandle::scroll_to_bottom()` was consumed. When `pinned_to_bottom` is true
    /// and content grew without the user scrolling upward, this re-arms bottom-scrolling;
    /// when the user scrolls up, it unpins and preserves reading position.
    pub fn on_layout_metrics(&mut self, offset_y: f32, max_offset_y: f32) -> ChatScrollAction {
        if !offset_y.is_finite() || !max_offset_y.is_finite() {
            return ChatScrollAction::KeepPosition;
        }
        if self.awaiting_initial_load {
            return ChatScrollAction::KeepPosition;
        }

        if let Some(anchor) = self.pending_prepend_anchor {
            if max_offset_y > anchor.prev_max_offset_y + SCROLL_METRIC_EPSILON_PX {
                let delta = max_offset_y - anchor.prev_max_offset_y;
                let target_offset_y = (anchor.prev_offset_y - delta).clamp(-max_offset_y, 0.0);
                self.pending_prepend_anchor = None;
                self.pinned_to_bottom = false;
                self.last_offset_y = Some(target_offset_y);
                self.last_max_offset_y = Some(max_offset_y);
                return ChatScrollAction::PreserveOffset {
                    offset_y: target_offset_y,
                };
            }
            self.last_offset_y = Some(offset_y);
            self.last_max_offset_y = Some(max_offset_y);
            return ChatScrollAction::KeepPosition;
        }

        let prev_offset = self.last_offset_y;
        let prev_max = self.last_max_offset_y;
        let distance_from_bottom = if max_offset_y <= 0.0 {
            0.0
        } else {
            (max_offset_y + offset_y).max(0.0)
        };
        let near_bottom = is_timeline_near_bottom(offset_y, max_offset_y);
        let user_scrolled_up =
            prev_offset.is_some_and(|prev| offset_y > prev + SCROLL_METRIC_EPSILON_PX);
        let content_grew =
            prev_max.is_some_and(|prev| max_offset_y > prev + SCROLL_METRIC_EPSILON_PX);
        let initial_overflow_observation =
            prev_max.is_none() && max_offset_y > SCROLL_METRIC_EPSILON_PX;

        self.last_offset_y = Some(offset_y);
        self.last_max_offset_y = Some(max_offset_y);

        if self.pending_scroll_to_bottom {
            self.pinned_to_bottom = true;
            if distance_from_bottom <= SCROLL_METRIC_EPSILON_PX {
                return ChatScrollAction::KeepPosition;
            }
            return ChatScrollAction::ScrollToBottom;
        }

        if self.pinned_to_bottom
            && !user_scrolled_up
            && (content_grew || initial_overflow_observation)
        {
            if distance_from_bottom > SCROLL_METRIC_EPSILON_PX {
                self.pending_scroll_to_bottom = true;
                return ChatScrollAction::ScrollToBottom;
            }
            return ChatScrollAction::KeepPosition;
        }

        self.pinned_to_bottom = near_bottom;
        ChatScrollAction::KeepPosition
    }

    /// Record that the user sent a new message; always re-pin and scroll to bottom.
    pub fn on_message_sent(&mut self) -> ChatScrollAction {
        self.pinned_to_bottom = true;
        self.pending_scroll_to_bottom = true;
        self.pending_prepend_anchor = None;
        ChatScrollAction::ScrollToBottom
    }

    /// Record an incremental streaming event (delta, tool status, status phase, log).
    /// Keeps position if the user scrolled up; follows tail if near the bottom.
    pub fn on_stream_update(&mut self, offset_y: f32, max_offset_y: f32) -> ChatScrollAction {
        self.sync_pin_from_scroll(offset_y, max_offset_y);
        self.last_live_active = true;
        if self.pinned_to_bottom {
            self.pending_scroll_to_bottom = true;
            ChatScrollAction::ScrollToBottom
        } else {
            ChatScrollAction::KeepPosition
        }
    }

    /// Record an async content height change (e.g. an inline image attachment finishing load).
    /// Keeps the timeline anchored to the bottom only if already pinned.
    pub fn on_content_resized(&mut self, offset_y: f32, max_offset_y: f32) -> ChatScrollAction {
        self.sync_pin_from_scroll(offset_y, max_offset_y);
        if self.pinned_to_bottom {
            self.pending_scroll_to_bottom = true;
            ChatScrollAction::ScrollToBottom
        } else {
            ChatScrollAction::KeepPosition
        }
    }

    /// Record that the active stream finished (`ChatStreamEvent::Done`).
    pub fn on_stream_done(
        &mut self,
        message_count: usize,
        offset_y: f32,
        max_offset_y: f32,
    ) -> ChatScrollAction {
        self.sync_pin_from_scroll(offset_y, max_offset_y);
        self.last_message_count = message_count;
        self.last_live_active = false;
        if self.pinned_to_bottom {
            self.pending_scroll_to_bottom = true;
            ChatScrollAction::ScrollToBottom
        } else {
            ChatScrollAction::KeepPosition
        }
    }

    /// Reset scroll tracking state (profile switch or conversation cleared).
    pub fn reset(&mut self) -> ChatScrollAction {
        *self = Self::new();
        ChatScrollAction::ResetToTop
    }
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
            ..ChatMessagesResponse::default()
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
            ..ChatMessagesResponse::default()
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

    #[test]
    fn encodes_base64_and_validates_draft_attachments() {
        assert_eq!(encode_base64(b""), "");
        assert_eq!(encode_base64(b"f"), "Zg==");
        assert_eq!(encode_base64(b"fo"), "Zm8=");
        assert_eq!(encode_base64(b"foo"), "Zm9v");
        assert_eq!(encode_base64(b"hello world"), "aGVsbG8gd29ybGQ=");

        let drafts = vec![DraftAttachment {
            name: "screenshot.png".to_string(),
            content_type: "image/png".to_string(),
            bytes: vec![0x89, b'P', b'N', b'G'],
            is_image: true,
        }];
        let files = build_chat_send_files(&drafts).expect("valid payload");
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].name, "screenshot.png");
        assert_eq!(files[0].data, "iVBORw==");

        // Oversized single file
        let err = validate_draft_attachments(&[], &[("huge.bin", COMPOSER_MAX_FILE_BYTES + 1)])
            .expect_err("should reject oversized file");
        assert!(err.contains("20MB"));

        // Too many files
        let existing = vec![100u64; COMPOSER_MAX_FILES];
        let err = validate_draft_attachments(&existing, &[("extra.txt", 10)])
            .expect_err("should reject too many files");
        assert!(err.contains("10개"));

        // Total size exceeded
        let err = validate_draft_attachments(
            &[COMPOSER_MAX_FILE_BYTES, COMPOSER_MAX_FILE_BYTES],
            &[("third.bin", 10 * 1024 * 1024)],
        )
        .expect_err("should reject oversized total");
        assert!(err.contains("45MB"));

        // Replacement subtracts replaced attachment's existing size before checking total cap.
        assert!(validate_replace_draft_attachment(
            &[15 * 1024 * 1024, 15 * 1024 * 1024, 14 * 1024 * 1024],
            2,
            "edited-annotated.png",
            15 * 1024 * 1024,
        )
        .is_ok());
        assert!(validate_replace_draft_attachment(
            &[20 * 1024 * 1024, 20 * 1024 * 1024, 1024 * 1024],
            2,
            "over.png",
            6 * 1024 * 1024,
        )
        .unwrap_err()
        .contains("45MB"));
        assert!(validate_replace_draft_attachment(
            &[1024],
            0,
            "huge.png",
            COMPOSER_MAX_FILE_BYTES + 1,
        )
        .unwrap_err()
        .contains("20MB"));
        assert!(validate_replace_draft_attachment(&[1024], 3, "x.png", 10)
            .unwrap_err()
            .contains("대상 첨부"));
    }

    #[test]
    fn detects_html_and_svg_artifacts_and_wraps_svg_preview() {
        let html_att = ChatAttachment {
            name: "report.html".to_string(),
            size: 2048,
            content_type: "text/html".to_string(),
            image: false,
            url: "/api/chat/file?id=c1&name=report.html".to_string(),
        };
        assert_eq!(html_artifact_kind(&html_att), Some(HtmlArtifactKind::Html));
        assert!(is_html_artifact_attachment(&html_att));
        assert_eq!(format_artifact_size(2048), "2KB");

        let svg_att = ChatAttachment {
            name: "diagram.svg".to_string(),
            size: 512,
            content_type: "image/svg+xml".to_string(),
            image: false,
            url: "/api/chat/file?id=c1&name=diagram.svg".to_string(),
        };
        assert_eq!(html_artifact_kind(&svg_att), Some(HtmlArtifactKind::Svg));
        let wrapped = build_artifact_preview_html("<svg></svg>", HtmlArtifactKind::Svg);
        assert!(wrapped.contains("<!DOCTYPE html>"));
        assert!(wrapped.contains("<svg></svg>"));

        let png_att = ChatAttachment {
            name: "photo.png".to_string(),
            size: 1024,
            content_type: "image/png".to_string(),
            image: true,
            url: "/api/chat/file?id=c1&name=photo.png".to_string(),
        };
        assert_eq!(html_artifact_kind(&png_att), None);
    }

    #[test]
    fn bubble_alignment_matches_web_layout_rules() {
        assert_eq!(chat_bubble_alignment("user"), ChatBubbleAlignment::End);
        assert_eq!(chat_bubble_alignment("assistant"), ChatBubbleAlignment::Start);
        assert_eq!(
            chat_bubble_alignment("compaction"),
            ChatBubbleAlignment::Center
        );
        assert_eq!(chat_bubble_alignment("system"), ChatBubbleAlignment::Start);
        assert!((CHAT_BUBBLE_MAX_WIDTH_RATIO - 0.85).abs() < f32::EPSILON);
    }

    #[test]
    fn timeline_near_bottom_threshold_handles_overflow_and_overscroll() {
        // Short conversation without overflow
        assert!(is_timeline_near_bottom(0.0, 0.0));
        // Long conversation (~18,000px content, ~1,050px viewport -> max_offset ~16,950px)
        assert!(is_timeline_near_bottom(-16_950.0, 16_950.0));
        assert!(is_timeline_near_bottom(-16_887.0, 16_950.0)); // 63px above bottom
        assert!(!is_timeline_near_bottom(-16_886.0, 16_950.0)); // 64px above bottom
        assert!(!is_timeline_near_bottom(-10_000.0, 16_950.0)); // reading mid-thread
        assert!(!is_timeline_near_bottom(0.0, 16_950.0)); // scrolled to very top
        // macOS rubber-band overscroll past bottom
        assert!(is_timeline_near_bottom(-16_980.0, 16_950.0));
        // Non-finite fallback
        assert!(is_timeline_near_bottom(f32::NAN, 16_950.0));
    }

    #[test]
    fn scroll_tracker_follows_tail_when_pinned_and_holds_position_when_reading_up() {
        let mut tracker = ChatScrollTracker::new();

        // 1. Open long conversation -> reset to top while loading, then scroll to bottom on load.
        assert_eq!(
            tracker.on_conversation_selected("conv-long"),
            ChatScrollAction::ResetToTop
        );
        assert_eq!(
            tracker.on_thread_loaded("conv-long", 40, true, 0.0, 0.0),
            ChatScrollAction::ScrollToBottom
        );
        assert!(tracker.take_pending_scroll_to_bottom());
        assert!(!tracker.take_pending_scroll_to_bottom());

        // 2. Streaming chunk arrives while pinned at bottom -> keeps auto-following.
        assert_eq!(
            tracker.on_stream_update(-16_940.0, 16_950.0),
            ChatScrollAction::ScrollToBottom
        );
        assert!(tracker.is_pinned_to_bottom());
        assert!(tracker.take_pending_scroll_to_bottom());

        // 3. User scrolls up to read earlier table/answer -> streaming MUST NOT jump to bottom.
        assert_eq!(
            tracker.on_stream_update(-8_000.0, 16_950.0),
            ChatScrollAction::KeepPosition
        );
        assert!(!tracker.is_pinned_to_bottom());
        assert!(!tracker.take_pending_scroll_to_bottom());

        // 4. Fallback poll (`ChatThreadLoaded`) while user is still scrolled up -> keep position.
        assert_eq!(
            tracker.on_thread_loaded("conv-long", 40, true, -8_000.0, 17_400.0),
            ChatScrollAction::KeepPosition
        );
        assert!(!tracker.is_pinned_to_bottom());

        // 5. Stream finishes while user is still scrolled up -> keep position.
        assert_eq!(
            tracker.on_stream_done(41, -8_000.0, 17_800.0),
            ChatScrollAction::KeepPosition
        );

        // 6. User scrolls back down near bottom -> next stream update resumes auto-tracking.
        assert_eq!(
            tracker.on_stream_update(-17_770.0, 17_800.0),
            ChatScrollAction::ScrollToBottom
        );
        assert!(tracker.is_pinned_to_bottom());
        assert!(tracker.take_pending_scroll_to_bottom());

        // 7. Async image attachment load while pinned -> keeps anchored to bottom;
        //    while scrolled up -> holds reading position.
        assert_eq!(
            tracker.on_content_resized(-17_790.0, 17_800.0),
            ChatScrollAction::ScrollToBottom
        );
        assert!(tracker.take_pending_scroll_to_bottom());
        assert_eq!(
            tracker.on_content_resized(-5_000.0, 17_950.0),
            ChatScrollAction::KeepPosition
        );
        assert!(!tracker.is_pinned_to_bottom());
    }

    #[test]
    fn scroll_tracker_handles_short_and_long_conversation_switching_and_send() {
        let mut tracker = ChatScrollTracker::new();

        // Start in a long conversation and scroll up.
        assert_eq!(
            tracker.on_conversation_selected("conv-long"),
            ChatScrollAction::ResetToTop
        );
        assert_eq!(
            tracker.on_thread_loaded("conv-long", 30, false, 0.0, 0.0),
            ChatScrollAction::ScrollToBottom
        );
        assert!(tracker.take_pending_scroll_to_bottom());
        assert_eq!(
            tracker.on_stream_update(-2_000.0, 15_000.0),
            ChatScrollAction::KeepPosition
        );
        assert!(!tracker.is_pinned_to_bottom());

        // Switch to a short conversation -> resets to top, then scrolls to bottom on load.
        assert_eq!(
            tracker.on_conversation_selected("conv-short"),
            ChatScrollAction::ResetToTop
        );
        assert!(tracker.is_pinned_to_bottom());
        assert_eq!(
            tracker.on_thread_loaded("conv-short", 2, false, 0.0, 0.0),
            ChatScrollAction::ScrollToBottom
        );
        assert!(tracker.take_pending_scroll_to_bottom());

        // Switch back to the long conversation -> resets and jumps to latest message on load.
        assert_eq!(
            tracker.on_conversation_selected("conv-long"),
            ChatScrollAction::ResetToTop
        );
        assert_eq!(
            tracker.on_thread_loaded("conv-long", 30, false, 0.0, 0.0),
            ChatScrollAction::ScrollToBottom
        );
        assert!(tracker.take_pending_scroll_to_bottom());

        // Scroll up, then send a new message -> forces scroll-to-bottom and stays pinned
        // even if a stream event arrives before the next frame consumes pending_scroll_to_bottom.
        assert_eq!(
            tracker.on_stream_update(-1_000.0, 15_000.0),
            ChatScrollAction::KeepPosition
        );
        assert_eq!(tracker.on_message_sent(), ChatScrollAction::ScrollToBottom);
        assert!(tracker.has_pending_scroll_to_bottom());
        assert_eq!(
            tracker.on_stream_update(-1_000.0, 15_000.0),
            ChatScrollAction::ScrollToBottom
        );
        assert!(tracker.take_pending_scroll_to_bottom());

        // Reset on profile switch.
        assert_eq!(tracker.reset(), ChatScrollAction::ResetToTop);
        assert!(tracker.is_pinned_to_bottom());
        assert!(!tracker.has_pending_scroll_to_bottom());
    }

    #[test]
    fn scroll_tracker_follows_async_layout_expansion_and_reentry_without_yanking_scrolled_up_user()
    {
        let mut tracker = ChatScrollTracker::new();

        // 1. Enter chat and load a long conversation whose TextView markdown/tables
        //    initially measure smaller on Frame 1, then expand asynchronously on Frame 2 & 3.
        assert_eq!(tracker.on_chat_entered(false), ChatScrollAction::ResetToTop);
        assert_eq!(
            tracker.on_conversation_selected("conv-rich"),
            ChatScrollAction::ResetToTop
        );
        // Prepaint while still loading must not disturb initial-load arming.
        assert_eq!(
            tracker.on_layout_metrics(0.0, 0.0),
            ChatScrollAction::KeepPosition
        );
        assert_eq!(
            tracker.on_thread_loaded("conv-rich", 25, false, 0.0, 0.0),
            ChatScrollAction::ScrollToBottom
        );
        assert!(tracker.take_pending_scroll_to_bottom());

        // Frame 1: initial scroll_to_bottom lands at partial height (300px).
        assert_eq!(
            tracker.on_layout_metrics(-300.0, 300.0),
            ChatScrollAction::KeepPosition
        );
        assert!(tracker.is_pinned_to_bottom());

        // Frame 2: TextView async markdown/table parsing expands max_offset_y to 3200px
        // while offset_y stays at -300px -> must re-arm ScrollToBottom.
        assert_eq!(
            tracker.on_layout_metrics(-300.0, 3_200.0),
            ChatScrollAction::ScrollToBottom
        );
        assert!(tracker.is_pinned_to_bottom());
        assert!(tracker.take_pending_scroll_to_bottom());

        // Frame 3: scroll_to_bottom lands at -3200px -> settles with KeepPosition.
        assert_eq!(
            tracker.on_layout_metrics(-3_200.0, 3_200.0),
            ChatScrollAction::KeepPosition
        );
        assert!(!tracker.has_pending_scroll_to_bottom());

        // Frame 4: small incremental growth (< 64px) while pinned still snaps cleanly to bottom.
        assert_eq!(
            tracker.on_layout_metrics(-3_200.0, 3_240.0),
            ChatScrollAction::ScrollToBottom
        );
        assert!(tracker.take_pending_scroll_to_bottom());
        assert_eq!(
            tracker.on_layout_metrics(-3_240.0, 3_240.0),
            ChatScrollAction::KeepPosition
        );

        // 2. User scrolls up to read earlier messages -> unpins and holds position even when
        //    streaming/images grow max_offset_y further.
        assert_eq!(
            tracker.on_layout_metrics(-1_500.0, 3_240.0),
            ChatScrollAction::KeepPosition
        );
        assert!(!tracker.is_pinned_to_bottom());
        assert_eq!(
            tracker.on_layout_metrics(-1_500.0, 3_800.0),
            ChatScrollAction::KeepPosition
        );
        assert_eq!(
            tracker.on_stream_update(-1_500.0, 3_900.0),
            ChatScrollAction::KeepPosition
        );
        assert!(!tracker.is_pinned_to_bottom());

        // 3. Leave chat tab (e.g. Board) and re-enter chat with cached thread -> must re-pin
        //    and scroll to bottom even if previously scrolled up.
        assert_eq!(
            tracker.on_chat_entered(true),
            ChatScrollAction::ScrollToBottom
        );
        assert!(tracker.is_pinned_to_bottom());
        assert!(tracker.take_pending_scroll_to_bottom());
        // If Frame 1 mounts with a retained non-zero scrolled-up offset (-1500, 3900)
        // before scroll_to_bottom takes effect, layout metrics must re-trigger
        // ScrollToBottom and then terminate once landed.
        assert_eq!(
            tracker.on_layout_metrics(-1_500.0, 3_900.0),
            ChatScrollAction::ScrollToBottom
        );
        assert!(tracker.take_pending_scroll_to_bottom());
        assert_eq!(
            tracker.on_layout_metrics(-3_900.0, 3_900.0),
            ChatScrollAction::KeepPosition
        );
    }

    fn sample_attachment(name: &str, bytes: &[u8]) -> DraftAttachment {
        DraftAttachment {
            name: name.to_string(),
            content_type: infer_content_type(name).to_string(),
            bytes: bytes.to_vec(),
            is_image: is_image_filename(name),
        }
    }

    #[test]
    fn draft_store_isolates_text_and_attachments_across_conversations_and_profiles() {
        let mut store = ChatDraftStore::default();
        let key_a = ChatDraftKey::conversation("prof-1", "proj-1", "conv-a");
        let key_b = ChatDraftKey::conversation("prof-1", "proj-1", "conv-b");
        let key_other_profile = ChatDraftKey::conversation("prof-2", "proj-1", "conv-a");
        let key_new = ChatDraftKey::new_draft("prof-1", "proj-1");

        store.save_composer(
            key_a.clone(),
            "draft for A".to_string(),
            vec![sample_attachment("a.txt", b"hello-a")],
        );
        store.save_composer(
            key_new.clone(),
            "new thread draft".to_string(),
            vec![sample_attachment("shot.png", b"\x89PNG")],
        );

        // Switching to conv B must not expose conv A's draft text or attachments.
        let draft_b = store.draft_or_default(&key_b);
        assert!(draft_b.text.is_empty());
        assert!(draft_b.attachments.is_empty());

        // Switching to another server profile with the same project/conv ids must stay isolated.
        let draft_prof2 = store.draft_or_default(&key_other_profile);
        assert!(draft_prof2.text.is_empty());
        assert!(draft_prof2.attachments.is_empty());

        // Returning to conv A or NewDraft restores each exact draft.
        let restored_a = store.draft_or_default(&key_a);
        assert_eq!(restored_a.text, "draft for A");
        assert_eq!(restored_a.attachments.len(), 1);
        assert_eq!(restored_a.attachments[0].name, "a.txt");

        let restored_new = store.draft_or_default(&key_new);
        assert_eq!(restored_new.text, "new thread draft");
        assert_eq!(restored_new.attachments.len(), 1);
        assert_eq!(restored_new.attachments[0].name, "shot.png");
    }

    #[test]
    fn delayed_send_completion_preserves_other_conversation_draft() {
        let mut store = ChatDraftStore::default();
        let key_a = ChatDraftKey::conversation("prof-1", "proj-1", "conv-a");
        let key_b = ChatDraftKey::conversation("prof-1", "proj-1", "conv-b");

        store.save_composer(
            key_a.clone(),
            "sending A".to_string(),
            vec![sample_attachment("a.txt", b"payload-a")],
        );
        store.mark_sending(key_a.clone());
        assert!(store.is_sending(&key_a));
        assert!(!store.is_sending(&key_b));

        // While A is in-flight, user switches to B and composes a draft.
        store.save_composer(
            key_b.clone(),
            "draft for B".to_string(),
            vec![sample_attachment("b.txt", b"payload-b")],
        );

        // A's delayed send finishes while B is active -> do NOT clear active composer,
        // only clear A's stored draft.
        let should_clear_active = store.complete_send(&key_a, Some(&key_b), true);
        assert!(!should_clear_active);
        assert!(!store.is_sending(&key_a));
        assert!(store.get(&key_a).is_none());

        let draft_b = store.draft_or_default(&key_b);
        assert_eq!(draft_b.text, "draft for B");
        assert_eq!(draft_b.attachments.len(), 1);
        assert_eq!(draft_b.attachments[0].name, "b.txt");

        // When B sends and stays active, complete_send returns true and clears B.
        store.mark_sending(key_b.clone());
        assert!(store.complete_send(&key_b, Some(&key_b), true));
        assert!(store.get(&key_b).is_none());
    }

    #[test]
    fn failed_send_keeps_draft_and_move_composer_draft_transfers_new_draft() {
        let mut store = ChatDraftStore::default();
        let key_new = ChatDraftKey::new_draft("prof-1", "proj-1");
        let key_created = ChatDraftKey::conversation("prof-1", "proj-1", "conv-new");

        store.save_composer(
            key_new.clone(),
            "first message".to_string(),
            vec![sample_attachment("doc.txt", b"abc")],
        );
        store.set_selected_repo(key_new.clone(), Some("repo-b".to_string()));
        store.mark_sending(key_new.clone());

        assert!(!store.complete_send(&key_new, Some(&key_new), false));
        assert_eq!(store.draft_or_default(&key_new).text, "first message");

        store.move_composer_draft(&key_new, key_created.clone());
        assert!(store.get(&key_new).is_none());
        let moved = store.draft_or_default(&key_created);
        assert_eq!(moved.text, "first message");
        assert_eq!(moved.attachments.len(), 1);
        assert_eq!(moved.selected_repo, None);
    }

    #[test]
    fn new_chat_repo_picker_matches_web_unsorted_multi_repo_rules() {
        use crate::types::ProjectRepo;

        let unsorted_multi = Project {
            id: "unsorted".to_string(),
            unsorted: true,
            repo: Some("repo-a".to_string()),
            path_ok: true,
            repos: vec![
                ProjectRepo {
                    name: "repo-a".to_string(),
                    path_ok: true,
                    ..ProjectRepo::default()
                },
                ProjectRepo {
                    name: "repo-b".to_string(),
                    path_ok: false,
                    ..ProjectRepo::default()
                },
            ],
            ..Project::default()
        };
        assert!(project_supports_new_chat_repo_picker(&unsorted_multi));
        assert_eq!(
            resolve_new_chat_repo(&unsorted_multi, None).as_deref(),
            Some("repo-a")
        );
        assert_eq!(
            resolve_new_chat_repo(&unsorted_multi, Some("repo-b")).as_deref(),
            Some("repo-b")
        );
        assert_eq!(
            resolve_new_chat_repo(&unsorted_multi, Some("unknown")).as_deref(),
            Some("repo-a")
        );
        assert!(new_chat_repo_path_ok(&unsorted_multi, Some("repo-a")));
        assert!(!new_chat_repo_path_ok(&unsorted_multi, Some("repo-b")));

        let sorted_multi = Project {
            unsorted: false,
            ..unsorted_multi.clone()
        };
        assert!(!project_supports_new_chat_repo_picker(&sorted_multi));
        assert_eq!(resolve_new_chat_repo(&sorted_multi, Some("repo-b")), None);

        let unsorted_single = Project {
            repos: vec![ProjectRepo {
                name: "only-repo".to_string(),
                path_ok: true,
                ..ProjectRepo::default()
            }],
            ..unsorted_multi
        };
        assert!(!project_supports_new_chat_repo_picker(&unsorted_single));
        assert_eq!(resolve_new_chat_repo(&unsorted_single, None), None);
    }

    fn sample_conversation(
        id: &str,
        title: &str,
        preview: Option<&str>,
        updated_at: &str,
    ) -> Conversation {
        Conversation {
            id: id.to_string(),
            repo: "toothpaste".to_string(),
            project_id: Some("proj-1".to_string()),
            title: title.to_string(),
            created_at: updated_at.to_string(),
            updated_at: updated_at.to_string(),
            preview: preview.map(str::to_string),
            ..Conversation::default()
        }
    }

    #[test]
    fn classifies_conversation_date_groups_by_local_calendar_and_monday_week_start() {
        use chrono::FixedOffset;

        // 2026-12-17 is Thursday in KST (+09:00):
        // Today:     2026-12-17
        // Yesterday: 2026-12-16 (Wed)
        // ThisWeek:  2026-12-14 (Mon) .. 2026-12-15 (Tue)
        // Older:     <= 2026-12-13 (Sun)
        let kst = FixedOffset::east_opt(9 * 3600).unwrap();
        let now_thu = kst.with_ymd_and_hms(2026, 12, 17, 10, 30, 0).unwrap();

        // 2026-12-16T15:30:00Z == 2026-12-17T00:30:00+09:00 -> Today in KST
        assert_eq!(
            classify_conversation_date_group("2026-12-16T15:30:00Z", &now_thu),
            ConversationDateGroup::Today
        );
        // Future timestamp (clock skew) -> Today
        assert_eq!(
            classify_conversation_date_group("2026-12-18T00:00:00+09:00", &now_thu),
            ConversationDateGroup::Today
        );
        // 2026-12-16T14:59:59Z == 2026-12-16T23:59:59+09:00 -> Yesterday in KST
        assert_eq!(
            classify_conversation_date_group("2026-12-16T14:59:59Z", &now_thu),
            ConversationDateGroup::Yesterday
        );
        // Monday of the same week -> ThisWeek
        assert_eq!(
            classify_conversation_date_group("2026-12-14T00:00:00+09:00", &now_thu),
            ConversationDateGroup::ThisWeek
        );
        // Sunday before Monday -> Older
        assert_eq!(
            classify_conversation_date_group("2026-12-13T23:59:59+09:00", &now_thu),
            ConversationDateGroup::Older
        );
        // Empty / invalid -> Older
        assert_eq!(
            classify_conversation_date_group("", &now_thu),
            ConversationDateGroup::Older
        );
        assert_eq!(
            classify_conversation_date_group("not-a-timestamp", &now_thu),
            ConversationDateGroup::Older
        );

        // On Monday 2026-12-14, Sunday 2026-12-13 is Yesterday (not Older), and Saturday is Older.
        let now_mon = kst.with_ymd_and_hms(2026, 12, 14, 9, 0, 0).unwrap();
        assert_eq!(
            classify_conversation_date_group("2026-12-13T20:00:00+09:00", &now_mon),
            ConversationDateGroup::Yesterday
        );
        assert_eq!(
            classify_conversation_date_group("2026-12-12T20:00:00+09:00", &now_mon),
            ConversationDateGroup::Older
        );
    }

    #[test]
    fn filters_by_title_and_preview_case_insensitively_and_groups_non_empty_sections() {
        use chrono::Utc;

        // 2026-12-17 (Thursday)
        let now = Utc.with_ymd_and_hms(2026, 12, 17, 12, 0, 0).unwrap();
        let conversations = vec![
            sample_conversation(
                "c-today-1",
                "Release Checklist",
                Some("배포 전 확인 사항 정리"),
                "2026-12-17T11:00:00Z",
            ),
            sample_conversation(
                "c-today-2",
                "Desktop Sidebar Polish",
                Some("Add search input"),
                "2026-12-17T08:00:00Z",
            ),
            sample_conversation(
                "c-yesterday",
                "API Latency Spike",
                Some("Check Redis cache hit rate"),
                "2026-12-16T18:00:00Z",
            ),
            sample_conversation(
                "c-week",
                "주간 회고",
                Some("GPUI scroll performance notes"),
                "2026-12-14T10:00:00Z",
            ),
            sample_conversation(
                "c-older",
                "Legacy Migration",
                None,
                "2026-12-01T09:00:00Z",
            ),
        ];

        // Empty query returns all 4 groups in order and preserves item order within each group.
        let all = filter_and_group_conversations(&conversations, "   ", &now);
        let group_labels: Vec<&str> = all.iter().map(|s| s.group.label()).collect();
        assert_eq!(group_labels, vec!["오늘", "어제", "이번 주", "이전"]);
        assert_eq!(
            all[0].items.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(),
            vec!["c-today-1", "c-today-2"]
        );
        assert_eq!(all[1].items[0].id, "c-yesterday");
        assert_eq!(all[2].items[0].id, "c-week");
        assert_eq!(all[3].items[0].id, "c-older");

        // Case-insensitive match against title only -> hides empty groups.
        let title_match = filter_and_group_conversations(&conversations, "  RELEASE ", &now);
        assert_eq!(title_match.len(), 1);
        assert_eq!(title_match[0].group, ConversationDateGroup::Today);
        assert_eq!(title_match[0].items.len(), 1);
        assert_eq!(title_match[0].items[0].id, "c-today-1");

        // Case-insensitive match against preview only -> keeps its date group header.
        let preview_match = filter_and_group_conversations(&conversations, "gpui scroll", &now);
        assert_eq!(preview_match.len(), 1);
        assert_eq!(preview_match[0].group, ConversationDateGroup::ThisWeek);
        assert_eq!(preview_match[0].items.len(), 1);
        assert_eq!(preview_match[0].items[0].id, "c-week");

        // Match across multiple groups (title in Today + preview in Yesterday).
        let multi_match = filter_and_group_conversations(&conversations, "check", &now);
        assert_eq!(multi_match.len(), 2);
        assert_eq!(multi_match[0].group, ConversationDateGroup::Today);
        assert_eq!(multi_match[0].items[0].id, "c-today-1");
        assert_eq!(multi_match[1].group, ConversationDateGroup::Yesterday);
        assert_eq!(multi_match[1].items[0].id, "c-yesterday");

        // Non-matching query returns empty list.
        let none = filter_and_group_conversations(&conversations, "does-not-exist", &now);
        assert!(none.is_empty());
    }

    #[test]
    fn merge_latest_and_older_thread_pages_preserve_history_and_deduplicate() {
        let msg = |id: i64, text: &str| ChatMessage {
            id,
            role: "user".to_string(),
            text: Some(text.to_string()),
            ..ChatMessage::default()
        };
        let conv = Conversation {
            id: "c1".to_string(),
            ..Conversation::default()
        };
        let mut current = ChatMessagesResponse {
            conversation: conv.clone(),
            messages: vec![msg(10, "m10"), msg(11, "stale-11")],
            busy: Some(ChatBusyProgress::default()),
            has_more: true,
            next_before: Some(10),
        };
        let older = ChatMessagesResponse {
            conversation: conv.clone(),
            messages: vec![msg(8, "m8"), msg(9, "m9"), msg(10, "older-10")],
            busy: None,
            has_more: false,
            next_before: None,
        };
        let added = merge_older_thread_page(&mut current, older);
        assert_eq!(added, 2);
        assert_eq!(
            current.messages.iter().map(|m| m.id).collect::<Vec<_>>(),
            vec![8, 9, 10, 11]
        );
        assert_eq!(current.messages[2].text.as_deref(), Some("m10"));
        assert!(!current.has_more);
        assert_eq!(current.next_before, None);
        assert!(current.busy.is_some());

        // Polling latest page must keep prepended messages 8..9 and cursor.
        let incoming = ChatMessagesResponse {
            conversation: conv,
            messages: vec![msg(11, "fresh-11"), msg(12, "m12")],
            busy: None,
            has_more: true,
            next_before: Some(11),
        };
        let merged = merge_latest_thread(Some(&current), incoming);
        assert_eq!(
            merged.messages.iter().map(|m| m.id).collect::<Vec<_>>(),
            vec![8, 9, 10, 11, 12]
        );
        assert_eq!(merged.messages[3].text.as_deref(), Some("fresh-11"));
        assert!(!merged.has_more);
        assert_eq!(merged.next_before, None);
        assert!(merged.busy.is_none());
    }

    #[test]
    fn scroll_tracker_loads_older_near_top_and_preserves_anchor_offset() {
        let mut tracker = ChatScrollTracker::new();
        tracker.on_conversation_selected("c-long");
        tracker.on_thread_loaded("c-long", 50, false, 0.0, 0.0);
        tracker.take_pending_scroll_to_bottom();
        tracker.on_layout_metrics(-1400.0, 1400.0);

        // At bottom -> pinned, must NOT trigger older load.
        assert!(!tracker.should_load_older(-1400.0, 1400.0, true, false, false));

        // Scroll near top (-100px from top) -> unpinned, triggers older load.
        tracker.on_layout_metrics(-100.0, 1400.0);
        assert!(!tracker.is_pinned_to_bottom());
        assert!(tracker.should_load_older(-100.0, 1400.0, true, false, false));
        assert!(!tracker.should_load_older(-100.0, 1400.0, false, false, false));
        assert!(!tracker.should_load_older(-100.0, 1400.0, true, true, false));
        assert!(!tracker.should_load_older(-100.0, 1400.0, true, false, true));

        // Prepend expands max_offset_y by 800 (1400 -> 2200) -> shift offset_y -100 -> -900.
        tracker.on_older_prepended(-100.0, 1400.0, 100);
        assert_eq!(
            tracker.on_layout_metrics(-100.0, 2200.0),
            ChatScrollAction::PreserveOffset { offset_y: -900.0 }
        );
        assert!(!tracker.is_pinned_to_bottom());
    }

    #[test]
    fn chat_messages_response_defaults_missing_pagination_fields() {
        let parsed: ChatMessagesResponse = serde_json::from_value(json!({
            "conversation": { "id": "c-legacy" },
            "messages": [],
            "busy": null
        }))
        .expect("deserialize legacy response");
        assert!(!parsed.has_more);
        assert_eq!(parsed.next_before, None);
    }
}
