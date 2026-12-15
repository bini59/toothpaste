use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ServerMeta {
    pub name: String,
    pub version: String,
    pub api_version: u32,
    pub mode: String,
    pub capabilities: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServerMetaProbe {
    Ok(ServerMeta),
    Legacy,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct LanMe {
    pub local: bool,
    pub login: Option<String>,
    pub actor: Option<String>,
    pub docker: Option<bool>,
    pub admin: Option<bool>,
    pub public_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LanMeOutcome {
    Authenticated(LanMe),
    Unauthenticated,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceLoginStart {
    pub id: String,
    pub user_code: String,
    pub verification_uri: String,
    pub expires_in: u64,
    pub interval: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeviceLoginPollResult {
    Pending {
        interval: u64,
    },
    Authenticated {
        login: String,
        token: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct VersionInfo {
    pub current: String,
    pub update: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct StateMeta {
    pub last_sync: Option<String>,
    pub last_scan: Option<String>,
    pub settings: Value,
    pub release_hold: bool,
    pub next_release_at: String,
    pub rules: HashMap<String, Value>,
    pub modes: HashMap<String, String>,
    pub last_diff_scan: Option<String>,
    pub repo_versions: HashMap<String, String>,
    pub version: VersionInfo,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Ticket {
    pub gid: String,
    pub key: String,
    pub name: String,
    pub url: String,
    pub project_gid: Option<String>,
    pub project_name: Option<String>,
    pub section: Option<String>,
    pub parent_gid: Option<String>,
    pub parent_name: Option<String>,
    pub parent_url: Option<String>,
    pub milestone_error: Option<String>,
    pub milestone_kind_blocked: Option<bool>,
    pub staging_config_error: Option<String>,
    pub due_on: Option<String>,
    pub tags: Option<String>,
    pub has_tag: i64,
    pub deps_json: Option<String>,
    pub open_deps: i64,
    pub completed: i64,
    pub assigned: i64,
    pub stage: String,
    pub repo_override: Option<String>,
    pub skip: i64,
    pub approve_requested_at: Option<String>,
    pub approve_error: Option<String>,
    pub reply: Option<String>,
    pub check_override: Option<String>,
    pub check_override_sha: Option<String>,
    pub review_override: Option<String>,
    pub review_override_sha: Option<String>,
    pub in_milestone: Option<i64>,
    pub ms_done_at: Option<String>,
    pub done_at: Option<String>,
    pub asana_modified_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Run {
    pub id: i64,
    pub ticket_gid: String,
    pub repo: String,
    pub worktree_name: String,
    pub worktree_path: Option<String>,
    pub branch: Option<String>,
    pub terminal: Option<String>,
    pub ws_status: Option<String>,
    pub ws_comment: Option<String>,
    pub block_reason: Option<String>,
    pub state: Option<String>,
    pub origin: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct CheckRow {
    pub id: i64,
    pub name: String,
    pub cmd: String,
    pub status: String,
    pub exit_code: Option<i64>,
    pub duration_s: Option<f64>,
    pub log_path: Option<String>,
    pub created_at: String,
    pub finished_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct PrChecks {
    pub state: String,
    pub rows: Vec<CheckRow>,
    pub gate: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct PullRequest {
    pub ticket_gid: String,
    pub repo: String,
    pub url: String,
    pub number: i64,
    pub title: Option<String>,
    pub state: String,
    pub is_draft: i64,
    pub head_sha: Option<String>,
    pub head_verdict: Option<String>,
    pub head_ai_verdict: Option<String>,
    pub latest_review_summary: Option<String>,
    pub rework_count: i64,
    pub base: Option<String>,
    pub updated_at: Option<String>,
    pub merged_at: Option<String>,
    pub release_id: Option<i64>,
    pub prod_at: Option<String>,
    pub prod_note: Option<String>,
    pub mergeable: Option<String>,
    pub checks: Option<PrChecks>,
    pub direct_deploy_error: Option<String>,
    pub staging_deploy_error: Option<String>,
    pub awaiting_milestone_round: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Review {
    pub id: i64,
    pub ticket_gid: Option<String>,
    pub pr_url: String,
    pub verdict: String,
    pub summary: String,
    pub body: String,
    pub comment_url: Option<String>,
    pub head_sha: Option<String>,
    pub created_at: String,
    pub source: Option<String>,
    pub rework_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ReviewsResponse {
    pub reviews: Vec<Review>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct RepoAgent {
    pub tool: String,
    pub model: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct RepoInfo {
    pub name: String,
    pub path: Option<String>,
    pub github: Option<String>,
    pub description: Option<String>,
    pub agent: RepoAgent,
    pub checks: Vec<String>,
    pub ci: bool,
    pub deploy: Option<Value>,
    pub max_rework: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ProjectMapRow {
    pub project_id: String,
    pub project_gid: Option<String>,
    pub project_name: String,
    pub repo: Option<String>,
    pub role: Option<String>,
    pub is_default: i64,
    pub confidence: Option<String>,
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct StagingDiff {
    pub repo: String,
    pub github: String,
    pub prod_branch: String,
    pub staging_branch: String,
    pub staging_head: Option<String>,
    pub ahead: Option<i64>,
    pub hotfixes: Option<i64>,
    pub via_ahead: Option<i64>,
    pub pipeline: Option<String>,
    pub verdict: String,
    pub oldest_at: Option<String>,
    pub items_json: Option<String>,
    pub error: Option<String>,
    pub checked_at: Option<String>,
    pub note_md: Option<String>,
    pub note_level: Option<String>,
    pub note_head: Option<String>,
    pub note_at: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum VersionBump {
    #[default]
    Patch,
    Minor,
    Major,
}

impl VersionBump {
    pub const ALL: [Self; 3] = [Self::Patch, Self::Minor, Self::Major];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Patch => "patch",
            Self::Minor => "minor",
            Self::Major => "major",
        }
    }
}

impl std::fmt::Display for VersionBump {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Release {
    pub id: i64,
    pub day: String,
    pub repo: String,
    pub github: Option<String>,
    pub status: String,
    pub mode: Option<String>,
    pub ticket_gid: Option<String>,
    pub step: Option<String>,
    pub version: Option<String>,
    pub bump: Option<VersionBump>,
    pub state_json: Option<String>,
    pub requested_at: Option<String>,
    pub reason: Option<String>,
    pub prs_json: Option<String>,
    pub release_pr_url: Option<String>,
    pub merge_sha: Option<String>,
    pub started_at: Option<String>,
    pub merged_at: Option<String>,
    pub finished_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct DevServer {
    pub gid: String,
    pub repo: String,
    pub path: String,
    pub port: u16,
    pub pid: i64,
    pub log: String,
    pub cmd: String,
    pub started: String,
    pub alive: bool,
    pub listening: bool,
    pub tail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct DevProc {
    pub pid: Option<i64>,
    pub cmd: String,
    pub cwd: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct DevConflict {
    pub port: u16,
    pub busy: Vec<DevProc>,
    pub free: u16,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct DevEnvCheck {
    pub files: Vec<String>,
    pub copied: Vec<String>,
    pub missing: HashMap<String, Vec<String>>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct DevCheck {
    pub running: Option<DevServer>,
    pub path: String,
    pub repo: String,
    pub notes: Vec<String>,
    pub env: DevEnvCheck,
    pub cmd: String,
    pub how: String,
    pub port: u16,
    pub fixed: bool,
    pub busy: Vec<DevProc>,
    pub ours: bool,
    pub free: Option<u16>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DevStartRequest {
    pub gid: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    pub kill: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct DevStartResponse {
    pub ok: bool,
    pub server: DevServer,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct DiffItem {
    pub kind: String,
    pub sha: String,
    pub date: String,
    pub author: String,
    pub number: Option<i64>,
    pub key: Option<String>,
    pub title: Option<String>,
    pub url: Option<String>,
    pub stage: Option<String>,
    pub msg: Option<String>,
    pub live: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ReleasePrSummary {
    pub url: String,
    pub number: i64,
    pub key: String,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct DashboardState {
    pub meta: StateMeta,
    pub staging_diffs: Vec<StagingDiff>,
    pub tickets: Vec<Ticket>,
    pub runs: Vec<Run>,
    pub prs: Vec<PullRequest>,
    pub staged_pr_urls: HashMap<String, Vec<String>>,
    pub repos: Vec<RepoInfo>,
    pub project_map: Vec<ProjectMapRow>,
    pub releases: Vec<Release>,
    pub dev_servers: Vec<DevServer>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ExternalMilestoneSubtask {
    pub gid: String,
    pub key: String,
    pub title: String,
    pub url: Option<String>,
    pub status: Option<String>,
    pub assignees: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct TicketHistoryDetail {
    pub project: String,
    pub ticket: Value,
    pub current_block: Option<Value>,
    pub timeline: Vec<Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApproveRequest {
    pub ticket: String,
    pub cancel: bool,
    #[serde(rename = "override", skip_serializing_if = "Option::is_none")]
    pub override_checks: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub override_review: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplyRequest {
    pub ticket: String,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub record_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssignRequest {
    pub ticket: String,
    pub repo: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkipRequest {
    pub ticket: String,
    pub skip: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DropRequest {
    pub ticket: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckOverrideRequest {
    pub ticket: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MilestoneDoneRequest {
    pub parent: String,
    pub cancel: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub force: bool,
}

fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeployRequest {
    pub mode: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ticket: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pr_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bump: Option<VersionBump>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct OkResponse {
    pub ok: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ProjectRepo {
    pub name: String,
    pub role: Option<String>,
    pub default: bool,
    pub description: String,
    pub github: String,
    pub path: String,
    pub path_ok: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Project {
    pub id: String,
    pub name: String,
    pub source: Option<String>,
    pub asana_gid: Option<String>,
    pub unsorted: bool,
    pub repos: Vec<ProjectRepo>,
    pub repo: Option<String>,
    pub description: String,
    pub github: String,
    pub path: String,
    pub path_ok: bool,
    pub agent: String,
    pub conversations: i64,
    pub running: i64,
    pub unread: i64,
    pub last_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ProjectsResponse {
    pub projects: Vec<Project>,
    pub notifications_unread: i64,
    pub notifications_summary: Option<NotificationSummary>,
    pub notifications_push_min_priority: Option<NotificationPriority>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Conversation {
    pub id: String,
    pub repo: String,
    pub project_id: Option<String>,
    pub title: String,
    pub tool: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    pub running: Option<i64>,
    pub unread: Option<i64>,
    pub read_id: Option<i64>,
    pub preview: Option<String>,
    pub session: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ConversationsResponse {
    pub conversations: Vec<Conversation>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ChatAttachment {
    pub name: String,
    pub size: u64,
    #[serde(rename = "type")]
    pub content_type: String,
    pub image: bool,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ChatMessage {
    pub id: i64,
    pub role: String,
    pub text: Option<String>,
    pub ts: String,
    pub failed: bool,
    pub finished_at: Option<String>,
    pub agent: Option<String>,
    pub attachments: Vec<ChatAttachment>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ChatBusyProgress {
    pub since: String,
    pub log: String,
    pub turn: Option<i64>,
    pub text: Option<String>,
    pub tools: Vec<Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ChatMessagesResponse {
    pub conversation: Conversation,
    pub messages: Vec<ChatMessage>,
    pub busy: Option<ChatBusyProgress>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatSendFile {
    pub name: String,
    pub data: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ChatNewResponse {
    pub ok: bool,
    pub id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ChatSendResponse {
    pub ok: bool,
    pub turn: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct FileTokenResponse {
    pub token: String,
    pub expires_in: u64,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatReadAllItem {
    pub id: String,
    pub upto: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ChatReadAllRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub items: Option<Vec<ChatReadAllItem>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notifications_upto: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notifications_priority: Option<Vec<NotificationPriority>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum NotificationPriority {
    Urgent,
    #[default]
    Action,
    Info,
}

impl NotificationPriority {
    pub const fn rank(self) -> u8 {
        match self {
            Self::Info => 0,
            Self::Action => 1,
            Self::Urgent => 2,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Urgent => "urgent",
            Self::Action => "action",
            Self::Info => "info",
        }
    }
}

impl Ord for NotificationPriority {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.rank().cmp(&other.rank())
    }
}

impl PartialOrd for NotificationPriority {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct NotificationSummary {
    pub total: usize,
    pub urgent: usize,
    pub action: usize,
    pub info: usize,
    pub actionable: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct InboxItem {
    pub id: String,
    pub title: String,
    pub project_id: String,
    pub project: String,
    pub unread: i64,
    pub last_id: i64,
    pub preview: String,
    pub failed: bool,
    pub at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct InboxNotification {
    pub id: i64,
    pub ts: String,
    pub kind: String,
    pub priority: Option<NotificationPriority>,
    pub ticket_gid: Option<String>,
    pub title: String,
    pub body: String,
    pub href: String,
    pub pr_url: Option<String>,
    pub ticket_key: Option<String>,
    pub ticket_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct InboxResponse {
    pub items: Vec<InboxItem>,
    pub notifications: Vec<InboxNotification>,
    pub notifications_summary: Option<NotificationSummary>,
    pub notifications_push_min_priority: Option<NotificationPriority>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SseFrame {
    pub event: String,
    pub data: String,
    pub id: Option<String>,
    pub retry: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DashboardStreamPayload {
    #[serde(default)]
    pub topics: Vec<String>,
    #[serde(default)]
    pub version: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DashboardStreamEvent {
    Ready { topics: Vec<String>, version: u64 },
    Update { topics: Vec<String>, version: u64 },
    Unknown { event: String, data: String },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ChatStreamReady {
    pub conversation_id: String,
    pub turn: Option<i64>,
    pub role: Option<String>,
    pub agent: Option<String>,
    pub running: bool,
    pub since: Option<String>,
    pub text: String,
    pub tools: Vec<Value>,
    pub log: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ChatStreamStatus {
    pub turn: Option<i64>,
    pub phase: String,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ChatStreamDone {
    pub conversation_id: String,
    pub turn: Option<i64>,
    pub status: String,
    pub failed: bool,
    pub message: Option<ChatMessage>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ChatStreamEvent {
    Ready(ChatStreamReady),
    Delta {
        text: String,
        turn: Option<i64>,
        raw: Value,
    },
    Tool(Value),
    Status(ChatStreamStatus),
    Log(Value),
    Done(ChatStreamDone),
    Unknown {
        event: String,
        data: String,
    },
}
