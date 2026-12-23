use crate::chat::ChatLiveTurn;
use crate::onboard::{
    OnboardCreateRepoSpec, is_valid_project_id, is_valid_repo_name, normalize_draft_role,
    slugify_project_id,
};
use crate::types::{ChatAttachment, ChatBusyProgress, ChatMessage, ChatStreamStatus};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::HashSet;

pub const GLOBAL_CHAT_MAX_TEXT: usize = 32_000;
const MAX_DRAFT_NAME: usize = 120;
const MAX_DRAFT_DESC: usize = 2_000;
const MAX_DRAFT_ROLE: usize = 40;
const MAX_DRAFT_REPO_DESC: usize = 350;
const VALID_PROJECT_SOURCES: [&str; 4] = ["github", "asana", "notion", "none"];

pub const GLOBAL_CHAT_EXAMPLES: [&str; 4] = [
    "등록된 프로젝트와 각 레포의 구성을 간단히 요약해 줘",
    "새 프로젝트 초안을 만들어 줘. 기존 GitHub 레포를 연결하고 싶어",
    "새 GitHub 레포를 만들어서 새 프로젝트로 시작하고 싶어",
    "최근 진행 중인 티켓이나 마일스톤 현황을 프로젝트별로 알려줘",
];

/// Re-exported alias for `project-draft` create_repo payload specification.
pub type ProjectDraftCreateRepo = OnboardCreateRepoSpec;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ProjectDraftRepo {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub github: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub create_repo: Option<ProjectDraftCreateRepo>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ProjectDraft {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub asana_gid: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notion: Option<Value>,
    #[serde(default)]
    pub repos: Vec<ProjectDraftRepo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub create_repo: Option<ProjectDraftCreateRepo>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct GlobalChatConversation {
    pub id: String,
    pub title: String,
    pub tool: Option<String>,
    pub draft: Option<ProjectDraft>,
    pub running: bool,
    pub is_main: bool,
    pub created_at: String,
    pub updated_at: String,
    pub preview: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct GlobalChatMessage {
    pub id: i64,
    pub conversation_id: String,
    pub role: String,
    pub text: Option<String>,
    pub ts: String,
    pub agent: Option<String>,
    pub failed: bool,
    pub finished_at: Option<String>,
    pub attachments: Vec<ChatAttachment>,
}

impl GlobalChatMessage {
    pub fn to_chat_message(&self) -> ChatMessage {
        ChatMessage {
            id: self.id,
            role: self.role.clone(),
            text: self.text.clone(),
            ts: self.ts.clone(),
            agent: self.agent.clone(),
            failed: self.failed,
            finished_at: self.finished_at.clone(),
            attachments: self.attachments.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct GlobalChatMainResponse {
    pub chat: GlobalChatConversation,
    pub draft: Option<ProjectDraft>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct GlobalChatResetResponse {
    pub ok: bool,
    pub id: String,
    pub message_id: Option<i64>,
    pub chat: GlobalChatConversation,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct GlobalChatConversationsResponse {
    pub conversations: Vec<GlobalChatConversation>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct GlobalChatMessagesResponse {
    pub chat: GlobalChatConversation,
    pub messages: Vec<GlobalChatMessage>,
    pub draft: Option<ProjectDraft>,
    pub busy: Option<ChatBusyProgress>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct GlobalChatNewResponse {
    pub ok: bool,
    pub id: String,
    pub chat: GlobalChatConversation,
    pub draft: Option<ProjectDraft>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct GlobalChatSendResponse {
    pub ok: bool,
    pub turn: i64,
    pub chat_id: String,
    pub add_dirs_mode: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct GlobalChatChatResponse {
    pub ok: bool,
    pub chat: GlobalChatConversation,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct GlobalChatDeleteResponse {
    pub ok: bool,
    pub id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct GlobalChatStreamReady {
    pub conversation_id: String,
    pub turn: Option<i64>,
    pub role: Option<String>,
    pub agent: Option<String>,
    pub running: bool,
    pub since: Option<String>,
    pub draft: Option<ProjectDraft>,
    pub text: String,
    pub tools: Vec<Value>,
    pub log: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct GlobalChatStreamDone {
    pub conversation_id: String,
    pub turn: Option<i64>,
    pub status: String,
    pub failed: bool,
    pub message: Option<GlobalChatMessage>,
    /// True when the JSON payload explicitly included the `"draft"` key (even if null).
    #[serde(skip)]
    pub has_draft: bool,
    pub draft: Option<ProjectDraft>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum GlobalChatStreamEvent {
    Ready(GlobalChatStreamReady),
    Delta {
        text: String,
        turn: Option<i64>,
        raw: Value,
    },
    Tool(Value),
    Status(ChatStreamStatus),
    Log(Value),
    Done(GlobalChatStreamDone),
    Unknown {
        event: String,
        data: String,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct ParsedProjectDraftBlock {
    pub raw_json: String,
    pub valid: bool,
    pub draft: Option<ProjectDraft>,
    pub is_latest: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct ParsedGlobalChatMarkdown {
    pub display_markdown: String,
    pub draft_blocks: Vec<ParsedProjectDraftBlock>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectDraftSummary {
    pub title: String,
    pub repo_count: usize,
    pub create_repo_count: usize,
}

pub fn apply_global_stream_event_to_live_turn(
    live: &mut ChatLiveTurn,
    event: &GlobalChatStreamEvent,
) -> bool {
    match event {
        GlobalChatStreamEvent::Ready(ready) => {
            live.apply_event(&crate::types::ChatStreamEvent::Ready(
                crate::types::ChatStreamReady {
                    conversation_id: ready.conversation_id.clone(),
                    turn: ready.turn,
                    role: ready.role.clone(),
                    agent: ready.agent.clone(),
                    running: ready.running,
                    since: ready.since.clone(),
                    text: ready.text.clone(),
                    tools: ready.tools.clone(),
                    log: ready.log.clone(),
                },
            ))
        }
        GlobalChatStreamEvent::Delta { text, turn, raw } => {
            live.apply_event(&crate::types::ChatStreamEvent::Delta {
                text: text.clone(),
                turn: *turn,
                raw: raw.clone(),
            })
        }
        GlobalChatStreamEvent::Tool(val) => {
            live.apply_event(&crate::types::ChatStreamEvent::Tool(val.clone()))
        }
        GlobalChatStreamEvent::Status(st) => {
            live.apply_event(&crate::types::ChatStreamEvent::Status(st.clone()))
        }
        GlobalChatStreamEvent::Log(val) => {
            live.apply_event(&crate::types::ChatStreamEvent::Log(val.clone()))
        }
        GlobalChatStreamEvent::Done(_) | GlobalChatStreamEvent::Unknown { .. } => false,
    }
}

pub fn apply_done_to_global_thread(
    thread: &mut GlobalChatMessagesResponse,
    done: &GlobalChatStreamDone,
) -> bool {
    if done.conversation_id != thread.chat.id {
        return false;
    }
    if let Some(msg) = &done.message {
        if let Some(existing) = thread.messages.iter_mut().find(|m| m.id == msg.id) {
            *existing = msg.clone();
        } else {
            thread.messages.push(msg.clone());
        }
        if let Some(finished_at) = msg.finished_at.as_deref().filter(|s| !s.is_empty()) {
            thread.chat.updated_at = finished_at.to_string();
        }
    }
    thread.chat.running = false;
    if done.has_draft {
        thread.draft = done.draft.clone();
        thread.chat.draft = done.draft.clone();
    }
    thread.busy = None;
    true
}

pub fn main_global_conversation(
    conversations: &[GlobalChatConversation],
) -> Option<&GlobalChatConversation> {
    conversations.iter().find(|c| c.is_main)
}

pub fn archived_global_conversations(
    conversations: &[GlobalChatConversation],
) -> Vec<&GlobalChatConversation> {
    conversations.iter().filter(|c| !c.is_main).collect()
}

pub fn filter_archived_global_conversations<'a>(
    conversations: &'a [GlobalChatConversation],
    query: &str,
) -> Vec<&'a GlobalChatConversation> {
    let q = query.trim().to_ascii_lowercase();
    conversations
        .iter()
        .filter(|c| !c.is_main)
        .filter(|c| {
            if q.is_empty() {
                return true;
            }
            c.title.to_ascii_lowercase().contains(&q)
                || c.preview
                    .as_deref()
                    .is_some_and(|p| p.to_ascii_lowercase().contains(&q))
        })
        .collect()
}

/// Extract `(conversation_id, stored_name)` from a `/api/global-chat/file?id=...&name=...` URL or path.
pub fn parse_global_chat_file_params(url_or_path: &str) -> Option<(String, String)> {
    let parsed = if url_or_path.starts_with("http://") || url_or_path.starts_with("https://") {
        url::Url::parse(url_or_path).ok()?
    } else {
        url::Url::parse(&format!("http://localhost{url_or_path}")).ok()?
    };
    if parsed.path() != "/api/global-chat/file" {
        return None;
    }
    let mut id: Option<String> = None;
    let mut name: Option<String> = None;
    for (k, v) in parsed.query_pairs() {
        match k.as_ref() {
            "id" if !v.trim().is_empty() => id = Some(v.into_owned()),
            "name" if !v.trim().is_empty() => name = Some(v.into_owned()),
            _ => {}
        }
    }
    Some((id?, name?))
}

pub fn upsert_global_conversation(
    conversations: &[GlobalChatConversation],
    entry: GlobalChatConversation,
) -> Vec<GlobalChatConversation> {
    let mut out = Vec::with_capacity(conversations.len() + 1);
    let entry_id = entry.id.clone();
    out.push(entry);
    for conv in conversations {
        if conv.id != entry_id {
            out.push(conv.clone());
        }
    }
    out
}

pub fn resolve_deleted_global_conversation_fallback(
    conversations: &[GlobalChatConversation],
    selected_id: &str,
) -> Option<String> {
    if selected_id.is_empty() {
        return None;
    }
    if conversations.iter().any(|c| c.id == selected_id) {
        return None;
    }
    Some(
        conversations
            .first()
            .map(|c| c.id.clone())
            .unwrap_or_default(),
    )
}

pub fn summarize_project_draft(draft: &ProjectDraft) -> ProjectDraftSummary {
    let create_repo_count = draft
        .repos
        .iter()
        .filter(|r| {
            r.create_repo
                .as_ref()
                .is_some_and(|c| !c.name.trim().is_empty())
        })
        .count();
    let title = draft
        .name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| draft.id.as_deref().map(str::trim).filter(|s| !s.is_empty()))
        .unwrap_or("새 프로젝트")
        .to_string();
    ProjectDraftSummary {
        title,
        repo_count: draft.repos.len(),
        create_repo_count,
    }
}

pub fn resolve_global_draft(
    server_draft: Option<&ProjectDraft>,
    messages: &[GlobalChatMessage],
) -> Option<ProjectDraft> {
    if let Some(d) = server_draft
        && d.name.as_deref().is_some_and(|s| !s.trim().is_empty())
    {
        return Some(d.clone());
    }
    for msg in messages.iter().rev() {
        if msg.role == "reset" {
            break;
        }
        if msg.role != "assistant" || msg.failed {
            continue;
        }
        if let Some(extracted) = extract_latest_project_draft(msg.text.as_deref()) {
            return Some(extracted);
        }
    }
    None
}

pub fn canonical_draft_key(draft: Option<&ProjectDraft>) -> String {
    let Some(d) = draft else {
        return String::new();
    };
    match serde_json::to_value(d) {
        Ok(val) => stable_json(&val),
        Err(_) => String::new(),
    }
}

fn stable_json(val: &Value) -> String {
    match val {
        Value::Null => "null".to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => serde_json::to_string(s).unwrap_or_default(),
        Value::Array(arr) => {
            let items: Vec<String> = arr.iter().map(stable_json).collect();
            format!("[{}]", items.join(","))
        }
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            let pairs: Vec<String> = keys
                .into_iter()
                .map(|k| {
                    let ks = serde_json::to_string(k).unwrap_or_default();
                    format!("{ks}:{}", stable_json(&map[k]))
                })
                .collect();
            format!("{{{}}}", pairs.join(","))
        }
    }
}

pub fn resolve_draft_create_repo_spec(draft: &ProjectDraft) -> Option<ProjectDraftCreateRepo> {
    if let Some(spec) = &draft.create_repo {
        return Some(spec.clone());
    }
    for entry in &draft.repos {
        if let Some(cr) = &entry.create_repo
            && !cr.name.trim().is_empty()
        {
            return Some(ProjectDraftCreateRepo {
                owner: cr.owner.clone().filter(|s| !s.trim().is_empty()),
                name: cr.name.trim().to_string(),
                description: cr
                    .description
                    .clone()
                    .or_else(|| entry.description.clone())
                    .filter(|s| !s.trim().is_empty()),
                private: cr.private.or(Some(true)),
                init_readme: cr.init_readme.or(Some(false)),
                role: Some(normalize_draft_role(cr.role.as_deref().or(entry.role.as_deref())).to_string()),
                default: Some(cr.default.unwrap_or(entry.default.unwrap_or(false))),
            });
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Project draft validation & markdown fence parsing (mirrors web helpers.ts)
// ---------------------------------------------------------------------------

fn is_valid_github_owner_strict(owner: &str) -> bool {
    if owner.is_empty() || owner.len() > 39 {
        return false;
    }
    if !owner.as_bytes()[0].is_ascii_alphanumeric() {
        return false;
    }
    if owner.ends_with('-') || owner.contains("--") {
        return false;
    }
    owner
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

fn is_valid_github_name_strict(name: &str) -> bool {
    if name.is_empty() || name.len() > 100 || name == "." || name == ".." {
        return false;
    }
    name.bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

fn read_opt_string(
    raw: Option<&Value>,
    field: &str,
    max_len: Option<usize>,
) -> Result<Option<String>, String> {
    match raw {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                return Ok(None);
            }
            if let Some(max) = max_len
                && trimmed.chars().count() > max
            {
                return Err(format!("{field}은(는) {max}자 이내여야 해요"));
            }
            Ok(Some(trimmed.to_string()))
        }
        Some(_) => Err(format!("{field}은(는) 문자열 또는 null이어야 해요")),
    }
}

fn read_description(raw: Option<&Value>, field: &str, max_len: usize) -> Result<String, String> {
    match raw {
        None | Some(Value::Null) => Ok(String::new()),
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            if trimmed.chars().count() > max_len {
                return Err(format!("{field}은(는) {max_len}자 이내여야 해요"));
            }
            Ok(trimmed.to_string())
        }
        Some(_) => Err(format!("{field}은(는) 문자열이어야 해요")),
    }
}

fn validate_repo_item(raw: &Value, idx: usize) -> Result<ProjectDraftRepo, String> {
    let Some(obj) = raw.as_object() else {
        return Err(format!("repos[{idx}]는 객체여야 해요"));
    };

    let github_opt = read_opt_string(obj.get("github"), &format!("repos[{idx}].github"), None)?;
    let has_github = github_opt.is_some();
    let has_create = obj
        .get("create_repo")
        .is_some_and(|v| !v.is_null());

    if has_github == has_create {
        return Err(format!(
            "repos[{idx}]에는 github 또는 create_repo 중 정확히 하나가 필요해요"
        ));
    }

    let (github, create_repo, derived_repo) = if let Some(gh) = github_opt {
        let Some((owner, repo_name)) = gh.split_once('/') else {
            return Err(format!("repos[{idx}].github은 owner/name 형식이어야 해요"));
        };
        if repo_name.contains('/')
            || !is_valid_github_owner_strict(owner)
            || !is_valid_github_name_strict(repo_name)
        {
            return Err(format!("repos[{idx}].github은 owner/name 형식이어야 해요"));
        }
        let derived = repo_name.to_string();
        (Some(gh), None, derived)
    } else {
        let Some(cr) = obj.get("create_repo").and_then(Value::as_object) else {
            return Err(format!("repos[{idx}].create_repo는 JSON 객체여야 해요"));
        };
        let owner = read_opt_string(
            cr.get("owner"),
            &format!("repos[{idx}].create_repo.owner"),
            Some(39),
        )?
        .unwrap_or_default();
        if !is_valid_github_owner_strict(&owner) {
            return Err(format!(
                "repos[{idx}].create_repo.owner 형식이 올바르지 않아요"
            ));
        }
        let name = read_opt_string(
            cr.get("name"),
            &format!("repos[{idx}].create_repo.name"),
            Some(100),
        )?
        .unwrap_or_default();
        if !is_valid_github_name_strict(&name) {
            return Err(format!(
                "repos[{idx}].create_repo.name 형식이 올바르지 않아요"
            ));
        }
        let desc = read_description(
            cr.get("description"),
            &format!("repos[{idx}].create_repo.description"),
            MAX_DRAFT_REPO_DESC,
        )?;
        let is_private = match cr.get("private") {
            None | Some(Value::Null) => true,
            Some(Value::Bool(b)) => *b,
            Some(_) => {
                return Err(format!(
                    "repos[{idx}].create_repo.private은 true 또는 false여야 해요"
                ));
            }
        };
        let derived = name.clone();
        let spec = ProjectDraftCreateRepo {
            owner: Some(owner),
            name,
            description: Some(desc),
            private: Some(is_private),
            init_readme: None,
            role: None,
            default: None,
        };
        (None, Some(spec), derived)
    };

    let repo_key = read_opt_string(obj.get("repo"), &format!("repos[{idx}].repo"), None)?
        .unwrap_or(derived_repo);
    if !is_valid_repo_name(&repo_key) || repo_key == "." || repo_key == ".." {
        return Err(format!("repos[{idx}].repo 형식이 올바르지 않아요"));
    }

    let role = read_opt_string(
        obj.get("role"),
        &format!("repos[{idx}].role"),
        Some(MAX_DRAFT_ROLE),
    )?
    .unwrap_or_else(|| "app".to_string());

    let is_default = match obj.get("default") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => {
            return Err(format!("repos[{idx}].default는 true 또는 false여야 해요"));
        }
    };

    let description = read_description(
        obj.get("description"),
        &format!("repos[{idx}].description"),
        MAX_DRAFT_DESC,
    )?;

    Ok(ProjectDraftRepo {
        repo: Some(repo_key),
        name: None,
        github,
        description: Some(description),
        path: None,
        role: Some(role),
        default: Some(is_default),
        create_repo,
    })
}

/// Validate and normalize a parsed JSON value as a `ProjectDraft` (matching web `parseProjectDraftObject`).
pub fn parse_project_draft_object(raw: &Value) -> Result<ProjectDraft, String> {
    let Some(obj) = raw.as_object() else {
        return Err("프로젝트 초안은 JSON 객체여야 해요".to_string());
    };

    let name = read_opt_string(obj.get("name"), "name", Some(MAX_DRAFT_NAME))?
        .ok_or_else(|| "프로젝트 이름(name)이 필요해요".to_string())?;

    let id = match read_opt_string(obj.get("id"), "id", None)? {
        Some(raw_id) => {
            if !is_valid_project_id(&raw_id) || raw_id == "unsorted" {
                return Err("id 형식이 올바르지 않아요".to_string());
            }
            raw_id
        }
        None => {
            let s = slugify_project_id(&name);
            if s.is_empty() {
                "project".to_string()
            } else {
                s
            }
        }
    };

    let description = read_description(obj.get("description"), "description", MAX_DRAFT_DESC)?;

    let source = read_opt_string(obj.get("source"), "source", None)?
        .unwrap_or_else(|| "none".to_string());
    if !VALID_PROJECT_SOURCES.contains(&source.as_str()) {
        return Err(format!("알 수 없는 source 값이에요: {source}"));
    }

    let asana_gid = match read_opt_string(obj.get("asana_gid"), "asana_gid", None)? {
        Some(gid) => {
            if source != "asana" || !gid.bytes().all(|b| b.is_ascii_digit()) {
                return Err("asana_gid는 source가 asana일 때 숫자만 쓸 수 있어요".to_string());
            }
            Some(gid)
        }
        None => None,
    };

    let mut repos: Vec<ProjectDraftRepo> = Vec::new();
    match obj.get("repos") {
        None | Some(Value::Null) => {}
        Some(Value::Array(arr)) => {
            let mut seen_keys: HashSet<String> = HashSet::new();
            let mut seen_gh: HashSet<String> = HashSet::new();
            for (idx, item) in arr.iter().enumerate() {
                let checked = validate_repo_item(item, idx)?;
                let r_key = checked.repo.clone().unwrap_or_default();
                if !seen_keys.insert(r_key.clone()) {
                    return Err(format!("중복된 repo 이름이에요: {r_key}"));
                }
                let gh_key = if let Some(gh) = &checked.github {
                    gh.to_ascii_lowercase()
                } else if let Some(cr) = &checked.create_repo {
                    format!(
                        "{}/{}",
                        cr.owner.as_deref().unwrap_or(""),
                        cr.name
                    )
                    .to_ascii_lowercase()
                } else {
                    String::new()
                };
                if !gh_key.is_empty() && !seen_gh.insert(gh_key.clone()) {
                    return Err(format!("중복된 GitHub 레포예요: {gh_key}"));
                }
                repos.push(checked);
            }
            let default_count = repos.iter().filter(|r| r.default == Some(true)).count();
            if default_count > 1 {
                return Err("기본 레포는 하나만 지정할 수 있어요".to_string());
            }
            if !repos.is_empty() && default_count == 0 {
                repos[0].default = Some(true);
            }
        }
        Some(_) => return Err("repos는 배열이어야 해요".to_string()),
    }

    Ok(ProjectDraft {
        name: Some(name),
        id: Some(id),
        description: Some(description),
        source: Some(source),
        asana_gid,
        notion: None,
        repos,
        create_repo: None,
    })
}

fn match_fence_open(line: &str) -> Option<(String, String)> {
    let trimmed = line.trim_start_matches([' ', '\t']);
    let first = trimmed.as_bytes().first().copied()?;
    if first != b'`' && first != b'~' {
        return None;
    }
    let marker_len = trimmed.bytes().take_while(|&b| b == first).count();
    if marker_len < 3 {
        return None;
    }
    let marker = trimmed[..marker_len].to_string();
    let rest = trimmed[marker_len..].trim_start_matches([' ', '\t']);
    let lang_end = rest
        .bytes()
        .take_while(|&b| !b.is_ascii_whitespace() && b != b'`' && b != b'~')
        .count();
    let lang = rest[..lang_end].to_string();
    let trailing = &rest[lang_end..];
    if !trailing.bytes().all(|b| b == b' ' || b == b'\t') {
        return None;
    }
    Some((marker, lang.to_ascii_lowercase()))
}

/// Extract fenced ```project-draft JSON blocks from assistant markdown (mirrors web scanner).
pub fn parse_project_draft_blocks(text: &str) -> ParsedGlobalChatMarkdown {
    if text.is_empty() {
        return ParsedGlobalChatMarkdown::default();
    }

    let mut kept_lines: Vec<String> = Vec::new();
    let mut raw_blocks: Vec<String> = Vec::new();

    let mut open_marker: Option<String> = None;
    let mut open_lang: Option<String> = None;
    let mut buf: Vec<String> = Vec::new();
    let mut non_draft_lines: Vec<String> = Vec::new();

    for raw_line in text.split('\n') {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        if let Some((marker, lang)) = match_fence_open(line) {
            if let Some(cur_marker) = open_marker.as_deref() {
                if lang.is_empty()
                    && marker.as_bytes()[0] == cur_marker.as_bytes()[0]
                    && marker.len() >= cur_marker.len()
                {
                    if open_lang.as_deref() == Some("project-draft") {
                        raw_blocks.push(buf.join("\n"));
                    } else {
                        non_draft_lines.push(line.to_string());
                        kept_lines.append(&mut non_draft_lines);
                    }
                    open_marker = None;
                    open_lang = None;
                    buf.clear();
                    non_draft_lines.clear();
                    continue;
                }
                if open_lang.as_deref() == Some("project-draft") && lang == "project-draft" {
                    // Earlier project-draft fence was never closed; restart from new opening fence.
                    buf.clear();
                    open_marker = Some(marker);
                    open_lang = Some(lang);
                    continue;
                }
            } else if lang == "project-draft" {
                open_marker = Some(marker);
                open_lang = Some(lang);
                buf.clear();
                continue;
            } else {
                open_marker = Some(marker);
                open_lang = Some(lang);
                non_draft_lines = vec![line.to_string()];
                continue;
            }
        }

        if open_marker.is_some() {
            if open_lang.as_deref() == Some("project-draft") {
                buf.push(line.to_string());
            } else {
                non_draft_lines.push(line.to_string());
            }
        } else {
            kept_lines.push(line.to_string());
        }
    }

    // Keep unclosed non-draft fences visible; leave unclosed project-draft fences hidden while streaming.
    if open_marker.is_some() && open_lang.as_deref() != Some("project-draft") {
        kept_lines.append(&mut non_draft_lines);
    }

    let mut draft_blocks: Vec<ParsedProjectDraftBlock> = raw_blocks
        .into_iter()
        .map(|raw| {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                return ParsedProjectDraftBlock {
                    raw_json: raw,
                    valid: false,
                    draft: None,
                    is_latest: false,
                    error: Some("초안 내용이 비어 있어요".to_string()),
                };
            }
            let Ok(json_value) = serde_json::from_str::<Value>(trimmed) else {
                return ParsedProjectDraftBlock {
                    raw_json: trimmed.to_string(),
                    valid: false,
                    draft: None,
                    is_latest: false,
                    error: Some("JSON 형식이 올바르지 않아요".to_string()),
                };
            };
            match parse_project_draft_object(&json_value) {
                Ok(draft) => ParsedProjectDraftBlock {
                    raw_json: serde_json::to_string_pretty(&draft)
                        .unwrap_or_else(|_| trimmed.to_string()),
                    valid: true,
                    draft: Some(draft),
                    is_latest: false,
                    error: None,
                },
                Err(error) => ParsedProjectDraftBlock {
                    raw_json: serde_json::to_string_pretty(&json_value)
                        .unwrap_or_else(|_| trimmed.to_string()),
                    valid: false,
                    draft: None,
                    is_latest: false,
                    error: Some(error),
                },
            }
        })
        .collect();

    if let Some(last_valid) = draft_blocks.iter_mut().rev().find(|b| b.valid) {
        last_valid.is_latest = true;
    }

    let joined = kept_lines.join("\n");
    let display_markdown = collapse_blank_lines(&joined).trim().to_string();
    ParsedGlobalChatMarkdown {
        display_markdown,
        draft_blocks,
    }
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

/// Extract the last valid `project-draft` block from assistant markdown, or `None`.
pub fn extract_latest_project_draft(text: Option<&str>) -> Option<ProjectDraft> {
    let parsed = parse_project_draft_blocks(text?);
    parsed
        .draft_blocks
        .into_iter()
        .rev()
        .find(|b| b.valid)
        .and_then(|b| b.draft)
}

/// Helper for parsing a `GlobalChatStreamDone` frame while preserving whether `"draft"` was present.
pub(crate) fn parse_global_done_value(raw: Value) -> Result<GlobalChatStreamDone, serde_json::Error> {
    let has_draft = raw
        .as_object()
        .is_some_and(|m: &Map<String, Value>| m.contains_key("draft"));
    let mut done: GlobalChatStreamDone = serde_json::from_value(raw)?;
    done.has_draft = has_draft;
    Ok(done)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parse_project_draft_validates_and_normalizes_github_and_create_repo() {
        let val = json!({
            "name": "My Demo App",
            "source": "asana",
            "asana_gid": "123456",
            "description": "Demo desc",
            "repos": [
                {
                    "github": "acme/demo-fe",
                    "role": "fe"
                },
                {
                    "create_repo": {
                        "owner": "acme",
                        "name": "demo-be",
                        "description": "Backend API",
                        "private": false
                    },
                    "role": "be"
                }
            ]
        });
        let draft = parse_project_draft_object(&val).expect("valid draft");
        assert_eq!(draft.id.as_deref(), Some("my-demo-app"));
        assert_eq!(draft.name.as_deref(), Some("My Demo App"));
        assert_eq!(draft.source.as_deref(), Some("asana"));
        assert_eq!(draft.asana_gid.as_deref(), Some("123456"));
        assert_eq!(draft.repos.len(), 2);
        assert_eq!(draft.repos[0].default, Some(true));
        assert_eq!(draft.repos[0].repo.as_deref(), Some("demo-fe"));
        assert_eq!(draft.repos[1].default, Some(false));
        assert_eq!(
            draft.repos[1]
                .create_repo
                .as_ref()
                .and_then(|c| c.private),
            Some(false)
        );
    }

    #[test]
    fn parse_project_draft_rejects_invalid_shapes() {
        // missing name
        assert!(parse_project_draft_object(&json!({})).is_err());
        // reserved id
        assert!(parse_project_draft_object(&json!({"name": "X", "id": "unsorted"})).is_err());
        // asana_gid with non-asana source
        assert!(
            parse_project_draft_object(&json!({
                "name": "X",
                "source": "github",
                "asana_gid": "123"
            }))
            .is_err()
        );
        // both github and create_repo
        assert!(
            parse_project_draft_object(&json!({
                "name": "X",
                "repos": [{
                    "github": "a/b",
                    "create_repo": { "owner": "a", "name": "b" }
                }]
            }))
            .is_err()
        );
        // duplicate github (case-insensitive)
        assert!(
            parse_project_draft_object(&json!({
                "name": "X",
                "repos": [
                    { "repo": "r1", "github": "Owner/Repo" },
                    { "repo": "r2", "github": "owner/repo" }
                ]
            }))
            .is_err()
        );
        // multiple defaults
        assert!(
            parse_project_draft_object(&json!({
                "name": "X",
                "repos": [
                    { "github": "a/one", "default": true },
                    { "github": "a/two", "default": true }
                ]
            }))
            .is_err()
        );
    }

    #[test]
    fn parse_project_draft_blocks_extracts_latest_and_hides_unclosed_draft_fence() {
        let md = "안내입니다.\n\n```project-draft\n{\"name\": \"Old App\", \"source\": \"none\"}\n```\n\n수정했습니다.\n\n```project-draft\n{\"name\": \"New App\", \"source\": \"github\", \"repos\": [{\"github\": \"acme/new-app\"}]}\n```\n\n```json\n{\"keep\": true}\n```\n\n```project-draft\n{\"name\": \"Streaming";
        let parsed = parse_project_draft_blocks(md);
        assert!(parsed.display_markdown.contains("안내입니다."));
        assert!(parsed.display_markdown.contains("```json"));
        assert!(!parsed.display_markdown.contains("Old App"));
        assert!(!parsed.display_markdown.contains("Streaming"));
        assert_eq!(parsed.draft_blocks.len(), 2);
        assert!(parsed.draft_blocks[0].valid);
        assert!(!parsed.draft_blocks[0].is_latest);
        assert!(parsed.draft_blocks[1].valid);
        assert!(parsed.draft_blocks[1].is_latest);
        assert_eq!(
            parsed.draft_blocks[1]
                .draft
                .as_ref()
                .and_then(|d| d.name.as_deref()),
            Some("New App")
        );

        let latest = extract_latest_project_draft(Some(md)).expect("latest draft");
        assert_eq!(latest.name.as_deref(), Some("New App"));
        let summary = summarize_project_draft(&latest);
        assert_eq!(summary.title, "New App");
        assert_eq!(summary.repo_count, 1);
        assert_eq!(summary.create_repo_count, 0);
    }

    #[test]
    fn parse_global_done_tracks_explicit_null_draft() {
        let with_null = parse_global_done_value(json!({
            "conversation_id": "gc-1",
            "status": "completed",
            "draft": null
        }))
        .unwrap();
        assert!(with_null.has_draft);
        assert!(with_null.draft.is_none());

        let without_draft = parse_global_done_value(json!({
            "conversation_id": "gc-1",
            "status": "completed"
        }))
        .unwrap();
        assert!(!without_draft.has_draft);
    }

    #[test]
    fn global_chat_conversation_is_main_and_message_attachments() {
        let conv: GlobalChatConversation = serde_json::from_value(json!({
            "id": "gc-main",
            "title": "메인 대화",
            "is_main": true,
            "running": false
        }))
        .expect("conv");
        assert!(conv.is_main);

        let arch: GlobalChatConversation = serde_json::from_value(json!({
            "id": "gc-old",
            "title": "옛날 대화"
        }))
        .expect("arch");
        assert!(!arch.is_main);

        let all = vec![conv.clone(), arch.clone()];
        assert_eq!(main_global_conversation(&all).map(|c| c.id.as_str()), Some("gc-main"));
        let archived = archived_global_conversations(&all);
        assert_eq!(archived.len(), 1);
        assert_eq!(archived[0].id, "gc-old");
        assert_eq!(filter_archived_global_conversations(&all, "옛날").len(), 1);
        assert_eq!(filter_archived_global_conversations(&all, "없음").len(), 0);

        let msg: GlobalChatMessage = serde_json::from_value(json!({
            "id": 7,
            "conversation_id": "gc-main",
            "role": "user",
            "text": "",
            "ts": "2026-12-23T00:00:00Z",
            "attachments": [{
                "name": "shot.png",
                "size": 123,
                "type": "image/png",
                "image": true,
                "url": "/api/global-chat/file?id=gc-main&name=abc-shot.png"
            }]
        }))
        .expect("msg");
        assert_eq!(msg.attachments.len(), 1);
        let chat_msg = msg.to_chat_message();
        assert_eq!(chat_msg.attachments, msg.attachments);
        assert_eq!(
            parse_global_chat_file_params(&msg.attachments[0].url),
            Some(("gc-main".to_string(), "abc-shot.png".to_string()))
        );
        assert_eq!(
            parse_global_chat_file_params(
                "https://tp.example.com/api/global-chat/file?id=gc_1&name=a%20b.txt"
            ),
            Some(("gc_1".to_string(), "a b.txt".to_string()))
        );
        assert_eq!(
            parse_global_chat_file_params("/api/chat/file?id=c1&name=a.png"),
            None
        );

        let before_reset = vec![
            GlobalChatMessage {
                id: 1,
                conversation_id: "gc-main".to_string(),
                role: "assistant".to_string(),
                text: Some("```project-draft\n{\"name\":\"Old App\",\"source\":\"none\"}\n```".to_string()),
                ..GlobalChatMessage::default()
            },
            GlobalChatMessage {
                id: 2,
                conversation_id: "gc-main".to_string(),
                role: "reset".to_string(),
                text: Some("새 세션".to_string()),
                ..GlobalChatMessage::default()
            },
        ];
        assert!(resolve_global_draft(None, &before_reset).is_none());
        let after_reset = vec![
            before_reset[0].clone(),
            before_reset[1].clone(),
            GlobalChatMessage {
                id: 3,
                conversation_id: "gc-main".to_string(),
                role: "assistant".to_string(),
                text: Some("```project-draft\n{\"name\":\"New App\",\"source\":\"none\"}\n```".to_string()),
                ..GlobalChatMessage::default()
            },
        ];
        assert_eq!(
            resolve_global_draft(None, &after_reset).and_then(|d| d.name),
            Some("New App".to_string())
        );
    }
}
