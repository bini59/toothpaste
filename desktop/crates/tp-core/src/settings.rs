use crate::automations::AgentConf;
use crate::gardener::{GardenGlobalConf, RepoGardenConf};
use crate::types::{ChatEffectiveAgent, NotificationPriority};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::HashMap;

// ---------------------------------------------------------------------------
// Config state & scopes (/api/config*)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct CheckCmd {
    pub name: String,
    pub cmd: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dir: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub off: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct RepoDevConf {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cmd: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct RepoReviewConf {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_rework_rounds: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct RepoDeployStaging {
    pub branch: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pipeline: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct RepoDeployEcs {
    pub cluster: String,
    pub service: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct RepoDeployProd {
    pub branch: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pipeline: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workflow: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub release: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ecs: Option<RepoDeployEcs>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub smoke: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct RepoDeployRule {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub modes: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub merge: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub train: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub staging: Option<RepoDeployStaging>,
    pub prod: RepoDeployProd,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub via: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pr_into_staging: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preview_label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub _note: Option<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct RepoConf {
    pub path: Option<String>,
    pub github: Option<String>,
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub setup: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worktree_base: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auto_setup: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dev: Option<RepoDevConf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub depends_on: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent: Option<AgentConf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_instructions: Option<String>,
    pub checks: Vec<CheckCmd>,
    pub ci: bool,
    pub review: RepoReviewConf,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub garden: Option<RepoGardenConf>,
    pub deploy: Option<RepoDeployRule>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub links: Option<Vec<Value>>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct GlobalReviewConf {
    pub max_rework_rounds: u32,
    pub max_parallel: u32,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct GlobalCheckConf {
    pub timeout_min: u32,
    pub max_parallel: u32,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct GlobalReleaseConf {
    pub weekdays: Vec<u8>,
    pub at: String,
    pub window_min: u32,
    pub timezone: String,
    pub staging_branch: String,
    pub main_branch: String,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct GlobalDeployConf {
    pub deploy_timeout_min: u32,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct GlobalUpdateConf {
    pub auto: bool,
    pub check_min: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct NotificationsGlobalConf {
    pub push_min_priority: Option<NotificationPriority>,
}

pub const DEFAULT_AGENT_FALLBACK_ORDER: [&str; 3] = ["claude", "codex", "agy"];
pub const DEFAULT_AGENT_FALLBACK_THRESHOLD: u32 = 98;
pub const DEFAULT_AGENT_FALLBACK_COOLDOWN_MIN: u32 = 30;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentFallbackConf {
    pub enabled: bool,
    pub order: Vec<String>,
    pub utilization_threshold: u32,
    pub cooldown_minutes: u32,
}

impl Default for AgentFallbackConf {
    fn default() -> Self {
        Self {
            enabled: false,
            order: DEFAULT_AGENT_FALLBACK_ORDER
                .iter()
                .map(|s| (*s).to_string())
                .collect(),
            utilization_threshold: DEFAULT_AGENT_FALLBACK_THRESHOLD,
            cooldown_minutes: DEFAULT_AGENT_FALLBACK_COOLDOWN_MIN,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct AgentFallbackCooldown {
    pub provider: String,
    pub until: String,
    pub reason: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct AgentFallbackStatus {
    pub enabled: bool,
    pub order: Vec<String>,
    pub utilization_threshold: u32,
    pub cooldown_minutes: u32,
    pub cooldowns: HashMap<String, AgentFallbackCooldown>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct AgentFallbackClearResponse {
    pub ok: bool,
    pub cleared: Vec<String>,
    pub agent_fallback: AgentFallbackStatus,
}

/// Swap a provider in the fallback order by `delta` (-1 up, +1 down). Returns true if moved.
pub fn move_fallback_provider(order: &mut [String], index: usize, delta: isize) -> bool {
    let Ok(next) = usize::try_from(index as isize + delta) else {
        return false;
    };
    if index >= order.len() || next >= order.len() || index == next {
        return false;
    }
    order.swap(index, next);
    true
}

pub const DEFAULT_STALL_ENABLED: bool = true;
pub const DEFAULT_STALL_IDLE_MIN: u32 = 10;
pub const DEFAULT_STALL_TOOL_MIN: u32 = 8;
pub const DEFAULT_STALL_REPEAT_COUNT: u32 = 4;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GlobalStallConf {
    pub enabled: bool,
    pub idle_min: u32,
    pub tool_min: u32,
    pub repeat_count: u32,
}

impl Default for GlobalStallConf {
    fn default() -> Self {
        Self {
            enabled: DEFAULT_STALL_ENABLED,
            idle_min: DEFAULT_STALL_IDLE_MIN,
            tool_min: DEFAULT_STALL_TOOL_MIN,
            repeat_count: DEFAULT_STALL_REPEAT_COUNT,
        }
    }
}

pub fn normalize_stall_conf(value: Option<&GlobalStallConf>) -> GlobalStallConf {
    value.cloned().unwrap_or_default()
}

fn deserialize_stall_conf<'de, D>(deserializer: D) -> Result<GlobalStallConf, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(Option::<GlobalStallConf>::deserialize(deserializer)?.unwrap_or_default())
}

pub const AGENT_ROLE_CHAT: &str = "chat";
pub const AGENT_ROLES: [&str; 4] = ["work", "review", "check", "chat"];

pub fn agent_role_label(role: &str) -> &'static str {
    match role {
        "work" => "투입",
        "review" => "리뷰",
        "check" => "검사",
        "chat" => "대화",
        _ => "역할",
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AgentPreviewSource {
    Repo,
    Role,
    Global,
    Cli,
    Model,
}

impl AgentPreviewSource {
    pub fn label_for_role(self, role: &str) -> String {
        match self {
            Self::Repo => "레포 설정".to_string(),
            Self::Role => format!("전역 {} 카드", agent_role_label(role)),
            Self::Global => "기본 도구".to_string(),
            Self::Model => "모델 고정값".to_string(),
            Self::Cli => "CLI 설정 따름".to_string(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AgentPreviewPoolEffortSource {
    Pool,
    Model,
    Cli,
}

impl AgentPreviewPoolEffortSource {
    pub fn hint(self) -> Option<&'static str> {
        match self {
            Self::Pool => None,
            Self::Model => Some("추론 강도: 모델 고정값"),
            Self::Cli => Some("추론 강도: CLI 설정 따름"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct AgentPreviewValues {
    pub tool: String,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub ultracode: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentPreviewSources {
    pub tool: AgentPreviewSource,
    pub model: AgentPreviewSource,
    pub effort: AgentPreviewSource,
    pub ultracode: AgentPreviewSource,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct AgentPreviewPoolItem {
    pub tool: String,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub ultracode: bool,
    pub effort_source: Option<AgentPreviewPoolEffortSource>,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentPreviewResolution {
    pub values: AgentPreviewValues,
    pub sources: AgentPreviewSources,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pool: Vec<AgentPreviewPoolItem>,
}

impl AgentPreviewResolution {
    pub fn is_pool(&self) -> bool {
        self.mode.as_deref() == Some(crate::automations::AGENT_MODE_POOL) && !self.pool.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct AgentPreviewResponse {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub work: Option<AgentPreviewResolution>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub review: Option<AgentPreviewResolution>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub check: Option<AgentPreviewResolution>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chat: Option<AgentPreviewResolution>,
}

impl AgentPreviewResponse {
    pub fn role(&self, role: &str) -> Option<&AgentPreviewResolution> {
        match role {
            "work" => self.work.as_ref(),
            "review" => self.review.as_ref(),
            "check" => self.check.as_ref(),
            "chat" => self.chat.as_ref(),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentPreviewRequest {
    pub agent: String,
    pub agents: HashMap<String, AgentConf>,
    /// `None` omits the `repo_agent` key (global preview of all roles).
    /// `Some(None)` sends `"repo_agent": null` (repo preview inheriting global).
    /// `Some(Some(conf))` sends `"repo_agent": { ... }` (repo preview with override).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repo_agent: Option<Option<AgentConf>>,
}

impl AgentPreviewRequest {
    /// Build a global settings preview request covering all `AGENT_ROLES`.
    pub fn global(global: &GlobalConf) -> Self {
        let mut agents = HashMap::new();
        for role in AGENT_ROLES {
            if let Some(conf) = global.agents.get(role) {
                agents.insert(role.to_string(), conf.clone());
            }
        }
        Self {
            agent: global.agent.clone(),
            agents,
            repo_agent: None,
        }
    }

    /// Build a repo-level preview request (presence of `repo_agent` asks backend for `work` only).
    pub fn repo(global: &GlobalConf, repo_agent: Option<&AgentConf>) -> Self {
        let mut agents = HashMap::new();
        if let Some(work) = global.agents.get("work") {
            agents.insert("work".to_string(), work.clone());
        }
        Self {
            agent: global.agent.clone(),
            agents,
            repo_agent: Some(repo_agent.cloned()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct GlobalConf {
    pub max_active_runs: u32,
    pub agent: String,
    pub agents: HashMap<String, AgentConf>,
    pub agent_fallback: AgentFallbackConf,
    pub agent_instructions: String,
    pub git_user: String,
    pub worktree_root: String,
    pub clone_root: String,
    pub branch_prefix: String,
    pub agent_max_min: u32,
    pub agent_max_tool_calls: u32,
    pub agent_max_tokens: u64,
    #[serde(default, deserialize_with = "deserialize_stall_conf")]
    pub stall: GlobalStallConf,
    pub agent_asana_write: bool,
    pub asana_tag: String,
    pub milestone_tag: String,
    pub owner_name: String,
    pub theme: String,
    pub review: GlobalReviewConf,
    pub check: GlobalCheckConf,
    pub release: GlobalReleaseConf,
    pub deploy: GlobalDeployConf,
    pub update: GlobalUpdateConf,
    pub garden: GardenGlobalConf,
    pub notifications: Option<NotificationsGlobalConf>,
    pub github_issues: HashMap<String, String>,
    pub hidden_projects: HashMap<String, String>,
    pub cors_origins: Vec<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl GlobalConf {
    /// Return the configured `global.agents.work` card if non-empty.
    pub fn work_agent_conf(&self) -> Option<&AgentConf> {
        self.agents.get("work").filter(|c| !c.is_empty())
    }

    /// Whether `global.agents.work` is configured in uniform random pool mode.
    pub fn work_is_pool_mode(&self) -> bool {
        self.agents.get("work").is_some_and(AgentConf::is_pool_mode)
    }

    /// Validate all `global.agents.<role>` pool fields against the `TOOTHPASTE-600` contract.
    pub fn validate_agent_pools(&self, allowed_agents: &[String]) -> Vec<String> {
        let mut errors = Vec::new();
        for role in AGENT_ROLES {
            if let Some(conf) = self.agents.get(role) {
                errors.extend(conf.validate_for_role(role, allowed_agents));
            }
        }
        errors
    }

    /// Return a concise preview label for the effective global `work` agent (single or pool).
    pub fn work_agent_preview_label(&self) -> String {
        if let Some(work) = self.agents.get("work").filter(|c| !c.is_empty()) {
            if work.is_pool_mode() {
                return work.summary_label();
            }
            let mut parts = Vec::new();
            let tool = work
                .tool
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| self.agent.trim());
            if !tool.is_empty() {
                parts.push(tool);
            }
            if let Some(m) = work.model.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                parts.push(m);
            }
            if let Some(e) = work.effort.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                parts.push(e);
            }
            if work.ultracode.unwrap_or(false) && tool == "claude" {
                parts.push("ultracode");
            }
            if !parts.is_empty() {
                return parts.join(" · ");
            }
        }
        let g = self.agent.trim();
        if g.is_empty() {
            "기본 설정".to_string()
        } else {
            g.to_string()
        }
    }

    /// Return the configured `global.agents.chat` card if non-empty.
    pub fn chat_agent_conf(&self) -> Option<&AgentConf> {
        self.agents.get(AGENT_ROLE_CHAT).filter(|c| !c.is_empty())
    }

    /// Resolve effective chat agent settings matching backend `resolve_with_sources(conf, "chat", global)`.
    pub fn resolve_chat_agent(&self, override_conf: Option<&AgentConf>) -> ChatEffectiveAgent {
        let card = self.agents.get(AGENT_ROLE_CHAT);
        let active_override = override_conf.filter(|c| !c.is_empty());
        let selected = active_override.or(card);

        let tool = selected
            .and_then(|c| c.tool.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                card.and_then(|c| c.tool.as_deref())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            })
            .or_else(|| {
                let g = self.agent.trim();
                (!g.is_empty()).then_some(g)
            })
            .unwrap_or("")
            .to_string();

        let model = selected
            .and_then(|c| c.model.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let effort = selected
            .and_then(|c| c.effort.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let ultracode = selected.and_then(|c| c.ultracode).unwrap_or(false) && tool == "claude";

        ChatEffectiveAgent {
            tool,
            model,
            effort,
            ultracode,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ProjectRepoEntry {
    pub repo: String,
    pub role: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct NotionFilters {
    pub connection_id: String,
    pub data_source_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_property: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blocked_by_property: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub milestone_data_source_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub milestone_property: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub milestone_kind_property: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub milestone_kind_option: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contains_property: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contains_text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project_data_source_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project_page_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project_property: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub assignee: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub people_property: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub date_property: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tag_property: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tag_option: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status_property: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status_option: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stage_statuses: Option<HashMap<String, String>>,
}

impl NotionFilters {
    pub fn empty() -> Self {
        Self {
            assignee: Some("me".to_string()),
            ..Self::default()
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ProjectConf {
    pub name: String,
    pub source: String,
    pub asana_gid: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notion: Option<NotionFilters>,
    pub repos: Vec<ProjectRepoEntry>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ConfigBundle {
    pub global: GlobalConf,
    pub repo: HashMap<String, RepoConf>,
    pub project: HashMap<String, ProjectConf>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct BackupInfo {
    pub dir: String,
    pub count: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct TrialResult {
    pub name: String,
    pub cmd: String,
    pub status: String,
    pub exit_code: Option<i32>,
    pub duration_s: f64,
    pub log: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct TrialRun {
    pub id: i64,
    pub repo: String,
    #[serde(rename = "ref")]
    pub git_ref: String,
    pub sha: Option<String>,
    pub status: String,
    pub results: Vec<TrialResult>,
    pub error: Option<String>,
    pub started_at: String,
    pub finished_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ConfigState {
    pub config: ConfigBundle,
    pub read_only: Vec<String>,
    pub modes: Vec<String>,
    pub merges: Vec<String>,
    pub versions: Vec<String>,
    pub agents: Vec<String>,
    pub agent_fallback: Option<AgentFallbackStatus>,
    pub agent_efforts: HashMap<String, Vec<String>>,
    pub notification_priorities: Option<Vec<NotificationPriority>>,
    pub check_runs: HashMap<String, TrialRun>,
    pub projects: HashMap<String, String>,
    pub imported_at: Option<String>,
    pub backups: BackupInfo,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ConfigChange {
    pub scope: String,
    pub key: String,
    pub old: Value,
    pub new: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ConfigSaveResponse {
    pub changes: Vec<ConfigChange>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ConfigRepoInfo {
    pub repo: String,
    pub path_ok: bool,
    pub review_md: bool,
    pub base_ref: Option<String>,
    pub workflows: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct AgentModel {
    pub id: String,
    pub name: String,
    pub efforts: Vec<String>,
    pub default_effort: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct AgentModelsState {
    pub agent_models: HashMap<String, Vec<AgentModel>>,
    pub agy_neon_reason: Option<String>,
}

impl AgentModelsState {
    /// Resolve valid effort options for `(tool, model_id)`, preferring per-model efforts over tool defaults.
    pub fn efforts_for(
        &self,
        tool: &str,
        model_id: Option<&str>,
        fallback_efforts: &HashMap<String, Vec<String>>,
    ) -> Vec<String> {
        if let Some(mid) = model_id.map(str::trim).filter(|s| !s.is_empty())
            && let Some(models) = self.agent_models.get(tool)
            && let Some(m) = models.iter().find(|m| m.id == mid)
            && !m.efforts.is_empty()
        {
            return m.efforts.clone();
        }
        fallback_efforts.get(tool).cloned().unwrap_or_default()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct AgentAccount {
    pub installed: bool,
    pub version: Option<String>,
    pub logged_in: bool,
    pub account: Vec<String>,
    pub method: Option<String>,
    pub saved: Option<String>,
    pub models: Option<Vec<AgentModel>>,
    pub neon_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct AgentAccounts {
    pub docker: bool,
    pub admin: bool,
    pub tools: HashMap<String, AgentAccount>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct AgentLoginState {
    pub state: String,
    pub url: Option<String>,
    pub code: Option<String>,
    pub expires_in: Option<u64>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct AgentInstructionFileResponse {
    pub path: String,
    pub exists: bool,
    pub content: String,
    pub revision: Option<String>,
}

// ---------------------------------------------------------------------------
// Skills & MCP (/api/agents/skills, /api/agents/mcp)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct SkillLocation {
    pub id: String,
    pub path: String,
    pub shared: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct SkillEntry {
    pub location: String,
    pub name: String,
    pub enabled: bool,
    pub linked: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct SkillsInventory {
    pub locations: Vec<SkillLocation>,
    pub skills: Vec<SkillEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct SkillDetail {
    pub content: Option<String>,
    pub content_revision: String,
    pub revision: Option<String>,
    pub path: String,
    pub linked: bool,
    pub content_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillActionRequest {
    pub agent: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    pub action: String,
    pub location: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct McpServer {
    pub name: String,
    pub transport: Option<String>,
    pub enabled: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct McpServerList {
    pub path: String,
    pub revision: String,
    pub servers: Vec<McpServer>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct McpMutationRequest {
    pub tool: String,
    pub repo: String,
    pub claude_local: bool,
    pub name: String,
    pub action: String,
    pub patch: Value,
    pub revision: String,
}

// ---------------------------------------------------------------------------
// GitHub / Asana / Notion integrations
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct GitHubStatus {
    pub connected: bool,
    pub login: Option<String>,
    pub scopes: Option<Vec<String>>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct GitHubDevice {
    pub user_code: String,
    pub verification_uri: String,
    pub expires_in: u64,
    pub interval: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct GitHubDevicePollResult {
    pub pending: Option<bool>,
    pub interval: Option<u64>,
    pub connected: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct AsanaWorkspace {
    pub gid: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct AsanaStatus {
    pub enabled: Option<bool>,
    pub connected: bool,
    pub name: Option<String>,
    pub email: Option<String>,
    pub env: Option<bool>,
    pub error: Option<String>,
    pub workspaces: Option<Vec<AsanaWorkspace>>,
    pub workspace: Option<String>,
}

impl AsanaStatus {
    /// Selected Asana workspace GID, ignoring empty/whitespace strings returned by the backend
    /// before a workspace has been chosen.
    pub fn active_workspace(&self) -> Option<&str> {
        self.workspace
            .as_deref()
            .map(str::trim)
            .filter(|w| !w.is_empty())
    }

    /// Whether the onboarding Asana step is complete (disabled, or connected with a chosen workspace).
    pub fn is_ready(&self) -> bool {
        self.enabled == Some(false) || (self.connected && self.active_workspace().is_some())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct NotionConnection {
    pub id: String,
    pub workspace_name: String,
    pub user_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct NotionAccounts {
    pub configured: bool,
    pub admin: bool,
    pub connections: Vec<NotionConnection>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct NotionConnectResponse {
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct NotionChoice {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct NotionProperty {
    pub id: String,
    pub name: String,
    #[serde(rename = "type")]
    pub prop_type: String,
    pub options: Vec<NotionChoice>,
    pub data_source_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct NotionPreviewTicket {
    pub gid: String,
    pub title: String,
    pub auto_start: bool,
    pub stage: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct NotionPreview {
    pub count: usize,
    pub tickets: Vec<NotionPreviewTicket>,
}

// ---------------------------------------------------------------------------
// Server Update (/api/update*), LAN (/api/lan/*), Mode (/api/mode*)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct DockerUpdateState {
    pub id: Option<String>,
    pub tag: Option<String>,
    pub state: Option<String>,
    pub message: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct UpdateReleaseNote {
    pub tag: String,
    pub items: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ServerUpdateInfo {
    pub current: String,
    pub latest: Option<String>,
    pub checked_at: Option<String>,
    pub blocked: Option<String>,
    pub available: bool,
    pub command: Option<String>,
    pub docker_update: Option<DockerUpdateState>,
    pub notes: Vec<UpdateReleaseNote>,
    pub log: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ServerUpdateJobRef {
    pub id: String,
    pub tag: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ServerUpdateStartResponse {
    pub since: Option<u64>,
    pub job: Option<ServerUpdateJobRef>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct LanSession {
    pub id: i64,
    pub login: String,
    pub ip: String,
    pub created_at: String,
    pub last_seen: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct LanStatus {
    pub enabled: bool,
    pub docker: bool,
    pub local: bool,
    pub org: String,
    pub address: Option<String>,
    pub sessions: Vec<LanSession>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct LanShareResponse {
    pub restart: bool,
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct TunnelStatus {
    pub docker: Option<bool>,
    pub running: bool,
    pub connections: u32,
    pub public_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ModeState {
    pub to: String,
    pub done: Vec<String>,
    pub started: String,
    pub finished: Option<String>,
    pub port: Option<u16>,
    pub admins: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ModeCheck {
    pub id: String,
    pub title: String,
    pub ok: bool,
    pub detail: String,
    pub fix: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ModeInfo {
    pub current: String,
    pub state: Option<ModeState>,
    pub command: Option<String>,
    pub checks: Option<Vec<ModeCheck>>,
    pub log: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ModePreviewResponse {
    pub ok: bool,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ModeStartResponse {
    pub since: u64,
}

// ---------------------------------------------------------------------------
// Pure helpers & validation
// ---------------------------------------------------------------------------

pub const DEFAULT_OWNER_NAME: &str = "the user";

/// Extract per-line validation errors from a `/api/config*` 400 response body.
pub fn extract_config_validation_errors(body: &str) -> (String, Vec<String>) {
    if let Ok(value) = serde_json::from_str::<Value>(body) {
        let top_msg = value
            .get("error")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);
        let list: Vec<String> = value
            .get("errors")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        if !list.is_empty() {
            let msg = top_msg.unwrap_or_else(|| list.join("; "));
            return (msg, list);
        }
        if let Some(msg) = top_msg {
            return (msg.clone(), vec![msg]);
        }
    }
    let fallback = if body.trim().is_empty() {
        "설정 값이 올바르지 않아요".to_string()
    } else {
        body.trim().to_string()
    };
    (fallback.clone(), vec![fallback])
}

/// Compute top-level changed keys between `draft` and `orig` JSON objects for `POST /api/config` global scope.
pub fn diff_json_object(draft: &Value, orig: &Value) -> Value {
    let mut out = Map::new();
    let (Some(d_map), Some(o_map)) = (draft.as_object(), orig.as_object()) else {
        return Value::Object(out);
    };
    for (k, v) in d_map {
        if o_map.get(k) != Some(v) {
            out.insert(k.clone(), v.clone());
        }
    }
    Value::Object(out)
}

/// Serialize a `RepoConf` draft for `POST /api/config` (`scope: repo.<name>`), stripping `links` owned by projects.
pub fn serialize_repo_draft(repo: &RepoConf) -> Value {
    let mut val = serde_json::to_value(repo).unwrap_or_else(|_| Value::Object(Map::new()));
    if let Some(obj) = val.as_object_mut() {
        obj.remove("links");
    }
    val
}

/// Validate Notion source filters identically to web `NotionSource.tsx::notionError`.
pub fn validate_notion_filters(value: &NotionFilters) -> Option<&'static str> {
    if value.connection_id.trim().is_empty() {
        return Some("프로젝트에 사용할 Notion 계정이 필요해요");
    }
    if value.data_source_id.trim().is_empty() {
        return Some("데이터베이스를 골라 주세요");
    }
    let assignee = value.assignee.as_deref().unwrap_or("me");
    let people_prop = value
        .people_property
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if assignee != "all" && people_prop.is_none() {
        return Some("담당자 열을 고르거나 담당자를 전체로 바꿔 주세요");
    }
    let has_contains_prop = value
        .contains_property
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty());
    let has_contains_text = value
        .contains_text
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty());
    if has_contains_prop != has_contains_text {
        return Some("문자열을 검사할 열과 포함할 문자열을 함께 입력하세요");
    }
    let has_proj_ds = value
        .project_data_source_id
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty());
    let has_proj_page = value
        .project_page_id
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty());
    if has_proj_ds && !has_proj_page {
        return Some("선택한 DB에서 프로젝트 행을 골라 주세요");
    }
    let milestone_ds = value
        .milestone_data_source_id
        .as_deref()
        .filter(|s| !s.trim().is_empty());
    let parent_prop = value
        .parent_property
        .as_deref()
        .filter(|s| !s.trim().is_empty());
    let milestone_prop = value
        .milestone_property
        .as_deref()
        .filter(|s| !s.trim().is_empty());
    let same_milestone_db = milestone_ds.is_some_and(|ds| ds == value.data_source_id);
    if same_milestone_db {
        if parent_prop.is_none() && milestone_prop.is_none() {
            return Some("작업 DB를 마일스톤 DB로 쓰려면 상위 항목 관계 열을 함께 골라 주세요");
        }
        if let (Some(p), Some(m)) = (parent_prop, milestone_prop)
            && p != m
        {
            return Some(
                "같은 작업 DB에서는 상위 항목 관계 열을 다시 골라 마일스톤 관계 열과 통일해 주세요",
            );
        }
        let kind_prop = value
            .milestone_kind_property
            .as_deref()
            .filter(|s| !s.trim().is_empty());
        let kind_opt = value
            .milestone_kind_option
            .as_deref()
            .filter(|s| !s.trim().is_empty());
        if kind_prop.is_none() || kind_opt.is_none() {
            return Some("작업 DB를 쓰려면 마일스톤 판별 열과 마일스톤 태그를 함께 골라 주세요");
        }
        if kind_prop == value.status_property.as_deref().filter(|s| !s.is_empty())
            && let Some(stages) = &value.stage_statuses
        {
            let has_done = stages.get("done").is_some_and(|s| !s.is_empty());
            let collides = kind_opt.is_some_and(|opt| stages.values().any(|v| v == opt));
            if has_done || collides {
                return Some(
                    "단계별 상태를 쓰면 마일스톤 태그가 바뀌어요. 상태 열과 마일스톤 판별 열을 따로 골라 주세요",
                );
            }
        }
    } else if milestone_ds.is_some() != milestone_prop.is_some() {
        return Some("마일스톤 DB와 작업 DB의 마일스톤 관계 열을 함께 골라 주세요");
    }
    if let Some(blocked_by) = value
        .blocked_by_property
        .as_deref()
        .filter(|s| !s.trim().is_empty())
    {
        let project_prop = value
            .project_property
            .as_deref()
            .filter(|s| !s.trim().is_empty());
        if [parent_prop, project_prop, milestone_prop]
            .into_iter()
            .flatten()
            .any(|p| p == blocked_by)
        {
            return Some(
                "선행 작업 관계 열은 상위 항목, 프로젝트, 마일스톤 관계 열과 따로 골라 주세요",
            );
        }
    }
    None
}

/// Detect terminal status in `update.log` lines (`"<ts> 완료: ..."`, `"<ts> 최신이에요 ..."`, `"<ts> 실패: ..."`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateLogEnd {
    Ok,
    Fail,
}

pub fn parse_update_log_end(lines: &[String]) -> Option<UpdateLogEnd> {
    let mut last = None;
    for line in lines {
        let mut parts = line.split_whitespace();
        let _ts = parts.next()?;
        if let Some(token) = parts.next() {
            if token.starts_with("완료") || token.starts_with("최신이에요") {
                last = Some(UpdateLogEnd::Ok);
            } else if token.starts_with("실패") {
                last = Some(UpdateLogEnd::Fail);
            }
        }
    }
    last
}

/// Detect terminal status in `mode.log` lines (`"끝났어요 ..."`, `"실패: ..."`, `"바꿀 수 없어요 ..."`).
pub fn parse_mode_log_end(lines: &[String]) -> Option<UpdateLogEnd> {
    let mut last = None;
    for line in lines {
        let trimmed = line.trim_start();
        if trimmed.starts_with("끝났어요") {
            last = Some(UpdateLogEnd::Ok);
        } else if trimmed.starts_with("실패:") || trimmed.starts_with("바꿀 수 없어요") {
            last = Some(UpdateLogEnd::Fail);
        }
    }
    last
}

/// Check if a CORS origin string looks like a valid `http(s)://host[:port]` origin.
pub fn normalize_cors_origin_input(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err("Origin을 입력하세요 (예: https://app.example.com)".to_string());
    }
    let parsed = url::Url::parse(trimmed)
        .map_err(|_| format!("올바른 http/https Origin 형식이 아니에요: {trimmed}"))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(format!("http 또는 https Origin만 허용해요: {trimmed}"));
    }
    if parsed.host_str().is_none() {
        return Err(format!("호스트가 없는 Origin이에요: {trimmed}"));
    }
    if parsed.path() != "/" && !parsed.path().is_empty()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
    {
        return Err(format!(
            "Origin에는 경로·쿼리·해시를 넣지 마세요: {trimmed}"
        ));
    }
    let host = parsed.host_str().unwrap_or_default().to_lowercase();
    let origin = match parsed.port() {
        Some(port) => format!("{}://{host}:{port}", parsed.scheme()),
        None => format!("{}://{host}", parsed.scheme()),
    };
    Ok(origin)
}

// ---------------------------------------------------------------------------
// Unified config save flow (validate -> confirm full diff -> commit / cancel)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct PendingConfigSave {
    pub scope: String,
    pub payload: Value,
    pub changes: Vec<ConfigChange>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ConfigSavePhase {
    #[default]
    Idle,
    /// Server dry-run validation and diff calculation in progress.
    Validating,
    /// Dry-run passed; full diff is shown for explicit user confirmation.
    Confirming,
    /// Confirmed diff is being saved (`dry_run: false`).
    Saving,
}

#[derive(Debug, Clone, Default)]
pub struct ConfigSaveFlow {
    pub phase: ConfigSavePhase,
    pub errors: Vec<String>,
    pub notice: Option<String>,
    /// True when `notice` is a dry-run "no changes" message that should remain visible while
    /// `dirty` is still true; false for post-commit success notices that hide once the user edits
    /// again.
    pub notice_while_dirty: bool,
    pub pending: Option<PendingConfigSave>,
    generation: u64,
}

impl ConfigSaveFlow {
    pub fn is_busy(&self) -> bool {
        matches!(
            self.phase,
            ConfigSavePhase::Validating | ConfigSavePhase::Saving
        )
    }

    pub fn is_validating(&self) -> bool {
        self.phase == ConfigSavePhase::Validating
    }

    pub fn is_saving(&self) -> bool {
        self.phase == ConfigSavePhase::Saving
    }

    pub fn is_confirming(&self) -> bool {
        self.phase == ConfigSavePhase::Confirming && self.pending.is_some()
    }

    pub fn has_active_pending(&self) -> bool {
        matches!(
            self.phase,
            ConfigSavePhase::Confirming | ConfigSavePhase::Saving
        ) && self.pending.is_some()
    }

    pub fn is_current(&self, token: u64) -> bool {
        self.generation == token
    }

    pub fn pending_changes(&self) -> Option<&[ConfigChange]> {
        self.pending.as_ref().map(|p| p.changes.as_slice())
    }

    pub fn matches_pending(&self, scope: &str, current_payload: &Value) -> bool {
        self.pending
            .as_ref()
            .is_some_and(|p| p.scope == scope && &p.payload == current_payload)
    }

    /// Returns the validated diff when the confirmation panel is active (either awaiting
    /// confirmation or currently committing) and the current draft still matches the validated
    /// payload.
    pub fn active_pending_changes(
        &self,
        scope: &str,
        current_payload: &Value,
    ) -> Option<&[ConfigChange]> {
        if self.has_active_pending() && self.matches_pending(scope, current_payload) {
            self.pending_changes()
        } else {
            None
        }
    }

    pub fn reset(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.phase = ConfigSavePhase::Idle;
        self.errors.clear();
        self.notice = None;
        self.notice_while_dirty = false;
        self.pending = None;
    }

    pub fn cancel_confirm(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.phase = ConfigSavePhase::Idle;
        self.errors.clear();
        self.pending = None;
    }

    pub fn begin_dry_run(&mut self) -> u64 {
        self.generation = self.generation.wrapping_add(1);
        self.phase = ConfigSavePhase::Validating;
        self.errors.clear();
        self.notice = None;
        self.notice_while_dirty = false;
        self.pending = None;
        self.generation
    }

    pub fn finish_dry_run(
        &mut self,
        scope: impl Into<String>,
        payload: Value,
        changes: Vec<ConfigChange>,
    ) {
        self.errors.clear();
        if changes.is_empty() {
            self.phase = ConfigSavePhase::Idle;
            self.pending = None;
            self.notice = Some("바뀐 값이 없어요.".to_string());
            self.notice_while_dirty = true;
        } else {
            self.phase = ConfigSavePhase::Confirming;
            self.notice = None;
            self.notice_while_dirty = false;
            self.pending = Some(PendingConfigSave {
                scope: scope.into(),
                payload,
                changes,
            });
        }
    }

    pub fn fail_validation(&mut self, errors: Vec<String>) {
        self.phase = ConfigSavePhase::Idle;
        self.pending = None;
        self.notice = None;
        self.notice_while_dirty = false;
        self.errors = if errors.is_empty() {
            vec!["설정을 검증하지 못했어요.".to_string()]
        } else {
            errors
        };
    }

    /// Begin final save (`dry_run: false`) strictly for the previously validated `(scope, payload)`.
    /// Blocks commit if dry-run has not passed, if validation failed, or if the draft changed since
    /// validation.
    pub fn begin_commit(
        &mut self,
        expected_scope: &str,
        current_payload: &Value,
    ) -> Result<(u64, String, Value), &'static str> {
        if self.phase != ConfigSavePhase::Confirming || !self.errors.is_empty() {
            return Err("먼저 변경 내용을 확인해 주세요.");
        }
        let Some(pending) = &self.pending else {
            self.phase = ConfigSavePhase::Idle;
            return Err("먼저 변경 내용을 확인해 주세요.");
        };
        if pending.scope != expected_scope || &pending.payload != current_payload {
            self.pending = None;
            self.phase = ConfigSavePhase::Idle;
            return Err("확인 이후 설정이 바뀌었어요. 다시 변경 내용을 확인해 주세요.");
        }
        let scope = pending.scope.clone();
        let payload = pending.payload.clone();
        self.generation = self.generation.wrapping_add(1);
        self.phase = ConfigSavePhase::Saving;
        self.errors.clear();
        self.notice = None;
        self.notice_while_dirty = false;
        Ok((self.generation, scope, payload))
    }

    pub fn finish_commit_ok(&mut self, notice: impl Into<String>) {
        self.phase = ConfigSavePhase::Idle;
        self.pending = None;
        self.errors.clear();
        self.notice = Some(notice.into());
        self.notice_while_dirty = false;
    }

    pub fn finish_commit_err(&mut self, errors: Vec<String>) {
        self.phase = ConfigSavePhase::Idle;
        self.pending = None;
        self.notice = None;
        self.notice_while_dirty = false;
        self.errors = if errors.is_empty() {
            vec!["설정을 저장하지 못했어요.".to_string()]
        } else {
            errors
        };
    }
}

// ---------------------------------------------------------------------------
// Unbounded, searchable settings candidate helpers
// ---------------------------------------------------------------------------

/// Return all eligible `depends_on` candidate repos for `selected_repo`, sorted deterministically
/// and filtered case-insensitively by `query` without any fixed item cap.
pub fn repo_dependency_candidates<'a>(
    all_repos: impl IntoIterator<Item = &'a str>,
    selected_repo: &str,
    existing_deps: &[String],
    query: &str,
) -> Vec<String> {
    let q = query.trim().to_lowercase();
    let mut out: Vec<String> = all_repos
        .into_iter()
        .filter(|name| {
            *name != selected_repo
                && !existing_deps.iter().any(|d| d == name)
                && (q.is_empty() || name.to_lowercase().contains(&q))
        })
        .map(str::to_string)
        .collect();
    out.sort_by(|a, b| a.to_lowercase().cmp(&b.to_lowercase()).then_with(|| a.cmp(b)));
    out
}

/// Return all registered repos not yet linked to the project, sorted deterministically and
/// filtered case-insensitively by `query` without any fixed item cap.
pub fn project_repo_add_candidates<'a>(
    all_repos: impl IntoIterator<Item = &'a str>,
    linked_repos: &[ProjectRepoEntry],
    query: &str,
) -> Vec<String> {
    let q = query.trim().to_lowercase();
    let mut out: Vec<String> = all_repos
        .into_iter()
        .filter(|name| {
            !linked_repos.iter().any(|r| r.repo == *name)
                && (q.is_empty() || name.to_lowercase().contains(&q))
        })
        .map(str::to_string)
        .collect();
    out.sort_by(|a, b| a.to_lowercase().cmp(&b.to_lowercase()).then_with(|| a.cmp(b)));
    out
}

/// Return all non-hidden Asana projects `(gid, name)` sorted deterministically and filtered
/// case-insensitively by `query` (matching either name or gid) without any fixed item cap.
pub fn hideable_project_candidates(
    all_projects: &HashMap<String, String>,
    hidden_projects: &HashMap<String, String>,
    query: &str,
) -> Vec<(String, String)> {
    let q = query.trim().to_lowercase();
    let mut out: Vec<(String, String)> = all_projects
        .iter()
        .filter(|(gid, name)| {
            !hidden_projects.contains_key(*gid)
                && (q.is_empty()
                    || name.to_lowercase().contains(&q)
                    || gid.to_lowercase().contains(&q))
        })
        .map(|(gid, name)| (gid.clone(), name.clone()))
        .collect();
    out.sort_by(|(ga, na), (gb, nb)| {
        na.to_lowercase()
            .cmp(&nb.to_lowercase())
            .then_with(|| na.cmp(nb))
            .then_with(|| ga.cmp(gb))
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn extract_config_validation_errors_parses_400_payloads() {
        let (msg, list) = extract_config_validation_errors(
            r#"{"error":"잘못된 설정","errors":["global.max_active_runs: 1~10","global.cors_origins: 중복"]}"#,
        );
        assert_eq!(msg, "잘못된 설정");
        assert_eq!(
            list,
            vec![
                "global.max_active_runs: 1~10".to_string(),
                "global.cors_origins: 중복".to_string()
            ]
        );

        let (msg2, list2) = extract_config_validation_errors(r#"{"error":"단일 오류"}"#);
        assert_eq!(msg2, "단일 오류");
        assert_eq!(list2, vec!["단일 오류".to_string()]);
    }

    #[test]
    fn diff_json_object_returns_only_changed_top_level_keys() {
        let orig = json!({"agent": "codex", "max_active_runs": 2, "owner_name": "the user"});
        let draft = json!({"agent": "claude", "max_active_runs": 2, "owner_name": "Alice"});
        let diff = diff_json_object(&draft, &orig);
        assert_eq!(diff, json!({"agent": "claude", "owner_name": "Alice"}));
    }

    #[test]
    fn validate_notion_filters_enforces_required_fields_and_milestone_rules() {
        let mut f = NotionFilters::empty();
        assert!(validate_notion_filters(&f).is_some());

        f.connection_id = "conn-1".into();
        f.data_source_id = "ds-1".into();
        assert!(validate_notion_filters(&f).is_some()); // assignee=me needs people_property

        f.people_property = Some("prop-people".into());
        assert_eq!(validate_notion_filters(&f), None);

        // Same DB as milestone DB requires parent_property + milestone_kind_property/option
        f.milestone_data_source_id = Some("ds-1".into());
        assert!(validate_notion_filters(&f).is_some());
        f.parent_property = Some("prop-parent".into());
        assert!(validate_notion_filters(&f).is_some());
        f.milestone_kind_property = Some("prop-kind".into());
        f.milestone_kind_option = Some("milestone".into());
        assert_eq!(validate_notion_filters(&f), None);

        // Colliding blocked_by_property is rejected
        f.blocked_by_property = Some("prop-parent".into());
        assert!(validate_notion_filters(&f).is_some());
    }

    #[test]
    fn parse_update_and_mode_log_end_markers() {
        let ok_lines = vec![
            "2026-12-15T10:00:00Z fetching...".to_string(),
            "2026-12-15T10:01:00Z 완료: v1.0.0 -> v1.1.0".to_string(),
        ];
        assert_eq!(parse_update_log_end(&ok_lines), Some(UpdateLogEnd::Ok));

        let fail_lines = vec!["2026-12-15T10:01:00Z 실패: dirty tree".to_string()];
        assert_eq!(parse_update_log_end(&fail_lines), Some(UpdateLogEnd::Fail));

        let mode_ok = vec!["step 1".to_string(), "끝났어요 (docker)".to_string()];
        assert_eq!(parse_mode_log_end(&mode_ok), Some(UpdateLogEnd::Ok));
        let mode_fail = vec!["바꿀 수 없어요 (docker not running)".to_string()];
        assert_eq!(parse_mode_log_end(&mode_fail), Some(UpdateLogEnd::Fail));
    }

    #[test]
    fn normalize_cors_origin_input_validates_and_normalizes() {
        assert_eq!(
            normalize_cors_origin_input("https://TP.Example.com/").unwrap(),
            "https://tp.example.com"
        );
        assert_eq!(
            normalize_cors_origin_input("http://localhost:5173").unwrap(),
            "http://localhost:5173"
        );
        assert!(normalize_cors_origin_input("https://example.com/path").is_err());
        assert!(normalize_cors_origin_input("ftp://example.com").is_err());
    }

    #[test]
    fn asana_status_rejects_empty_workspace_as_not_ready() {
        let empty_ws = AsanaStatus {
            enabled: Some(true),
            connected: true,
            workspace: Some(String::new()),
            ..AsanaStatus::default()
        };
        assert_eq!(empty_ws.active_workspace(), None);
        assert!(!empty_ws.is_ready());

        let whitespace_ws = AsanaStatus {
            connected: true,
            workspace: Some("   ".to_string()),
            ..AsanaStatus::default()
        };
        assert_eq!(whitespace_ws.active_workspace(), None);
        assert!(!whitespace_ws.is_ready());

        let chosen_ws = AsanaStatus {
            connected: true,
            workspace: Some("1200001".to_string()),
            ..AsanaStatus::default()
        };
        assert_eq!(chosen_ws.active_workspace(), Some("1200001"));
        assert!(chosen_ws.is_ready());

        let disabled = AsanaStatus {
            enabled: Some(false),
            connected: false,
            workspace: None,
            ..AsanaStatus::default()
        };
        assert!(disabled.is_ready());
    }

    #[test]
    fn config_save_flow_preserves_all_15_plus_diffs_and_blocks_unvalidated_commit() {
        let mut flow = ConfigSaveFlow::default();
        let payload = json!({"max_active_runs": 4, "agent": "claude"});

        // Cannot commit before dry-run validation.
        assert!(flow.begin_commit("global", &payload).is_err());

        // Validation failure blocks commit and clears pending state.
        flow.begin_dry_run();
        assert!(flow.is_busy());
        assert!(flow.is_validating());
        flow.fail_validation(vec!["global.max_active_runs: 1~10".to_string()]);
        assert!(!flow.is_busy());
        assert!(!flow.is_confirming());
        assert_eq!(flow.errors, vec!["global.max_active_runs: 1~10"]);
        assert!(flow.begin_commit("global", &payload).is_err());

        // Successful dry-run with 18 diffs preserves every single change without truncation.
        let changes: Vec<ConfigChange> = (0..18)
            .map(|i| ConfigChange {
                scope: "global".to_string(),
                key: format!("field_{i:02}"),
                old: json!(i),
                new: json!(i + 100),
            })
            .collect();
        flow.begin_dry_run();
        flow.finish_dry_run("global", payload.clone(), changes.clone());
        assert!(flow.is_confirming());
        assert!(flow.errors.is_empty());
        let shown = flow
            .active_pending_changes("global", &payload)
            .expect("all validated diffs should be visible");
        assert_eq!(shown.len(), 18);
        assert_eq!(shown[0].key, "field_00");
        assert_eq!(shown[12].key, "field_12");
        assert_eq!(shown[17].key, "field_17");

        // Editing the draft after validation hides stale diff and blocks commit of unvalidated draft.
        let drifted_payload = json!({"max_active_runs": 5, "agent": "claude"});
        assert!(flow.active_pending_changes("global", &drifted_payload).is_none());
        assert!(flow.begin_commit("global", &drifted_payload).is_err());
        assert!(!flow.is_confirming());

        // Re-validating and committing returns only the exact validated scope & payload,
        // and keeps the diff visible while Saving is in flight.
        let tok_dry = flow.begin_dry_run();
        assert!(flow.is_current(tok_dry));
        flow.finish_dry_run("global", drifted_payload.clone(), changes);
        let (tok_commit, commit_scope, commit_payload) = flow
            .begin_commit("global", &drifted_payload)
            .expect("validated payload should commit");
        assert!(!flow.is_current(tok_dry));
        assert!(flow.is_current(tok_commit));
        assert_eq!(commit_scope, "global");
        assert_eq!(commit_payload, drifted_payload);
        assert!(flow.is_saving());
        assert_eq!(
            flow.active_pending_changes("global", &drifted_payload)
                .map(|c| c.len()),
            Some(18)
        );

        flow.finish_commit_ok("18개 항목을 저장했어요.");
        assert_eq!(flow.phase, ConfigSavePhase::Idle);
        assert!(flow.pending.is_none());
        assert_eq!(flow.notice.as_deref(), Some("18개 항목을 저장했어요."));
        assert!(!flow.notice_while_dirty);

        // Reset invalidates any prior in-flight generation token.
        let stale_tok = flow.begin_dry_run();
        flow.reset();
        assert!(!flow.is_current(stale_tok));
    }

    #[test]
    fn config_save_flow_handles_empty_diff_and_cancel() {
        let mut flow = ConfigSaveFlow::default();
        let payload = json!({});

        flow.begin_dry_run();
        flow.finish_dry_run("project.demo", payload.clone(), Vec::new());
        assert!(!flow.is_confirming());
        assert_eq!(flow.notice.as_deref(), Some("바뀐 값이 없어요."));
        assert!(flow.begin_commit("project.demo", &payload).is_err());

        let one_change = vec![ConfigChange {
            scope: "project.demo".to_string(),
            key: "name".to_string(),
            old: json!("Old"),
            new: json!("New"),
        }];
        flow.begin_dry_run();
        flow.finish_dry_run("project.demo", json!({"name": "New"}), one_change);
        assert!(flow.is_confirming());

        flow.cancel_confirm();
        assert!(!flow.is_confirming());
        assert!(flow.pending.is_none());
        assert!(flow.errors.is_empty());
        assert!(flow.begin_commit("project.demo", &json!({"name": "New"})).is_err());
    }

    #[test]
    fn repo_dependency_candidates_exposes_all_15_plus_and_filters() {
        let mut all_repos: Vec<String> = (1..=16).map(|i| format!("service-{i:02}")).collect();
        all_repos.push("core-self".to_string());
        all_repos.push("already-dep".to_string());
        let existing_deps = vec!["already-dep".to_string()];

        let refs: Vec<&str> = all_repos.iter().map(String::as_str).collect();
        let all = repo_dependency_candidates(refs.iter().copied(), "core-self", &existing_deps, "");
        assert_eq!(all.len(), 16);
        assert_eq!(all.first().map(String::as_str), Some("service-01"));
        assert_eq!(all.last().map(String::as_str), Some("service-16"));
        assert!(!all.iter().any(|r| r == "core-self" || r == "already-dep"));

        let filtered =
            repo_dependency_candidates(refs.iter().copied(), "core-self", &existing_deps, "15");
        assert_eq!(filtered, vec!["service-15".to_string()]);
    }

    #[test]
    fn project_repo_add_candidates_exposes_all_20_plus_and_filters() {
        let mut all_repos: Vec<String> = (1..=20).map(|i| format!("repo-{i:02}")).collect();
        all_repos.push("linked-a".to_string());
        all_repos.push("linked-b".to_string());
        let linked = vec![
            ProjectRepoEntry {
                repo: "linked-a".to_string(),
                role: Some("app".to_string()),
                default: Some(true),
            },
            ProjectRepoEntry {
                repo: "linked-b".to_string(),
                role: Some("lib".to_string()),
                default: None,
            },
        ];

        let refs: Vec<&str> = all_repos.iter().map(String::as_str).collect();
        let all = project_repo_add_candidates(refs.iter().copied(), &linked, "");
        assert_eq!(all.len(), 20);
        assert_eq!(all.first().map(String::as_str), Some("repo-01"));
        assert_eq!(all.last().map(String::as_str), Some("repo-20"));

        let filtered = project_repo_add_candidates(refs.iter().copied(), &linked, "REPO-19");
        assert_eq!(filtered, vec!["repo-19".to_string()]);
    }

    #[test]
    fn hideable_project_candidates_exposes_all_15_plus_and_filters_by_name_or_gid() {
        let mut all_projects = HashMap::new();
        for i in 1..=15 {
            all_projects.insert(format!("gid-{i:02}"), format!("Project {i:02}"));
        }
        all_projects.insert("gid-hidden".to_string(), "Hidden Project".to_string());

        let mut hidden = HashMap::new();
        hidden.insert("gid-hidden".to_string(), "Hidden Project".to_string());

        let all = hideable_project_candidates(&all_projects, &hidden, "");
        assert_eq!(all.len(), 15);
        assert_eq!(all[0], ("gid-01".to_string(), "Project 01".to_string()));
        assert_eq!(all[14], ("gid-15".to_string(), "Project 15".to_string()));

        let by_name = hideable_project_candidates(&all_projects, &hidden, "project 14");
        assert_eq!(by_name, vec![("gid-14".to_string(), "Project 14".to_string())]);

        let by_gid = hideable_project_candidates(&all_projects, &hidden, "GID-13");
        assert_eq!(by_gid, vec![("gid-13".to_string(), "Project 13".to_string())]);
    }

    #[test]
    fn agent_fallback_defaults_and_backward_compat_deserialization() {
        let legacy: GlobalConf = serde_json::from_value(json!({
            "agent": "codex",
            "max_active_runs": 2
        }))
        .expect("legacy GlobalConf without agent_fallback should deserialize");
        assert!(!legacy.agent_fallback.enabled);
        assert_eq!(legacy.agent_fallback.order, vec!["claude", "codex", "agy"]);
        assert_eq!(legacy.agent_fallback.utilization_threshold, 98);
        assert_eq!(legacy.agent_fallback.cooldown_minutes, 30);

        let populated: ConfigState = serde_json::from_value(json!({
            "config": {
                "global": {
                    "agent_fallback": {
                        "enabled": true,
                        "order": ["codex", "claude", "agy"],
                        "utilization_threshold": 90,
                        "cooldown_minutes": 45
                    }
                },
                "repo": {},
                "project": {}
            },
            "agent_fallback": {
                "enabled": true,
                "order": ["codex", "claude", "agy"],
                "utilization_threshold": 90,
                "cooldown_minutes": 45,
                "cooldowns": {
                    "claude": {
                        "provider": "claude",
                        "until": "2026-12-17T03:00:00+00:00",
                        "reason": "rate_limit",
                        "updated_at": "2026-12-17T02:30:00+00:00"
                    }
                }
            }
        }))
        .expect("ConfigState with agent_fallback should deserialize");
        assert!(populated.config.global.agent_fallback.enabled);
        assert_eq!(
            populated.config.global.agent_fallback.order,
            vec!["codex", "claude", "agy"]
        );
        assert_eq!(populated.config.global.agent_fallback.utilization_threshold, 90);
        assert_eq!(populated.config.global.agent_fallback.cooldown_minutes, 45);
        let status = populated
            .agent_fallback
            .expect("agent_fallback status should be present");
        let cd = status.cooldowns.get("claude").expect("claude cooldown");
        assert_eq!(cd.reason, "rate_limit");
        assert_eq!(cd.until, "2026-12-17T03:00:00+00:00");
    }

    #[test]
    fn move_fallback_provider_swaps_and_respects_bounds() {
        let mut order = vec!["claude".to_string(), "codex".to_string(), "agy".to_string()];
        assert!(!move_fallback_provider(&mut order, 0, -1));
        assert!(!move_fallback_provider(&mut order, 2, 1));
        assert!(move_fallback_provider(&mut order, 1, -1));
        assert_eq!(order, vec!["codex", "claude", "agy"]);
        assert!(move_fallback_provider(&mut order, 1, 1));
        assert_eq!(order, vec!["codex", "agy", "claude"]);
    }

    #[test]
    fn agent_conf_pool_serde_roundtrip_and_legacy_compat() {
        use crate::automations::{AGENT_MODE_POOL, AGENT_MODE_SINGLE, AgentPoolEntry};

        // 1. Legacy single-model JSON omits mode/pool on re-serialization and stays clean in diffs.
        let legacy_json = json!({
            "tool": "claude",
            "model": "opus",
            "effort": "high",
            "ultracode": true
        });
        let legacy: AgentConf =
            serde_json::from_value(legacy_json.clone()).expect("legacy AgentConf");
        assert!(!legacy.is_pool_mode());
        assert_eq!(legacy.effective_mode(), AGENT_MODE_SINGLE);
        assert!(legacy.pool.is_empty());
        assert!(!legacy.is_empty());
        let reserialized = serde_json::to_value(&legacy).expect("serialize legacy");
        assert_eq!(reserialized, legacy_json);
        assert!(reserialized.get("mode").is_none());
        assert!(reserialized.get("pool").is_none());
        assert_eq!(diff_json_object(&reserialized, &legacy_json), json!({}));

        // 2. Empty object is still empty.
        let empty: AgentConf = serde_json::from_value(json!({})).expect("empty AgentConf");
        assert!(empty.is_empty());
        assert_eq!(serde_json::to_value(&empty).unwrap(), json!({}));

        // 3. TOOTHPASTE-600 pool payload round-trips faithfully.
        let pool_json = json!({
            "mode": "pool",
            "pool": [
                {"tool": "claude", "model": "opus", "effort": "medium", "ultracode": false},
                {"tool": "codex", "model": "gpt-6.2-sol", "effort": "high"},
                {"tool": "agy", "model": "gemini-helium-high"}
            ]
        });
        let pool_conf: AgentConf =
            serde_json::from_value(pool_json.clone()).expect("pool AgentConf");
        assert!(pool_conf.is_pool_mode());
        assert_eq!(pool_conf.effective_mode(), AGENT_MODE_POOL);
        assert!(!pool_conf.is_empty());
        assert_eq!(pool_conf.pool.len(), 3);
        assert_eq!(pool_conf.summary_label(), "랜덤 풀 (3개 · 균등 랜덤)");
        assert_eq!(
            pool_conf.pool_labels(),
            vec![
                "claude · opus · medium".to_string(),
                "codex · gpt-6.2-sol · high".to_string(),
                "agy · gemini-helium-high".to_string(),
            ]
        );
        assert!(pool_conf.duplicate_pool_indices().is_empty());
        assert_eq!(serde_json::to_value(&pool_conf).unwrap(), pool_json);

        // 4. Single mode with preserved pool keeps pool entries and is non-empty.
        let preserved_json = json!({
            "tool": "codex",
            "model": "gpt-5.4",
            "mode": "single",
            "pool": [
                {"tool": "claude", "model": "opus", "effort": "high", "ultracode": true}
            ]
        });
        let preserved: AgentConf =
            serde_json::from_value(preserved_json.clone()).expect("preserved pool");
        assert!(!preserved.is_pool_mode());
        assert!(!preserved.is_empty());
        assert_eq!(preserved.pool.len(), 1);
        assert_eq!(preserved.pool[0].summary_label(), "claude · opus · high · ultracode");
        assert_eq!(serde_json::to_value(&preserved).unwrap(), preserved_json);

        // 5. Mode "pool" with empty pool is non-empty (so UI stays in pool mode).
        let empty_pool = AgentConf {
            mode: Some(AGENT_MODE_POOL.to_string()),
            pool: Vec::new(),
            ..AgentConf::default()
        };
        assert!(!empty_pool.is_empty());
        assert_eq!(empty_pool.summary_label(), "랜덤 풀 (항목 없음)");

        // 6. Normalization trims strings and drops non-claude/false ultracode.
        let raw_entry = AgentPoolEntry {
            tool: " codex ".to_string(),
            model: Some("  ".to_string()),
            effort: Some(" high ".to_string()),
            ultracode: Some(true),
        };
        let norm = raw_entry.normalized().expect("normalized entry");
        assert_eq!(norm.tool, "codex");
        assert_eq!(norm.model, None);
        assert_eq!(norm.effort.as_deref(), Some("high"));
        assert_eq!(norm.ultracode, None);
        assert!(
            AgentPoolEntry {
                tool: "   ".to_string(),
                ..AgentPoolEntry::default()
            }
            .normalized()
            .is_none()
        );
    }

    #[test]
    fn agent_conf_pool_validation_and_global_preview() {
        use crate::automations::{AGENT_MODE_POOL, AgentPoolEntry};

        let allowed = vec![
            "codex".to_string(),
            "claude".to_string(),
            "agy".to_string(),
        ];

        // Valid work & review pool.
        let valid_pool = AgentConf {
            mode: Some(AGENT_MODE_POOL.to_string()),
            pool: vec![
                AgentPoolEntry {
                    tool: "claude".to_string(),
                    model: Some("opus".to_string()),
                    effort: Some("medium".to_string()),
                    ultracode: Some(true),
                },
                AgentPoolEntry {
                    tool: "codex".to_string(),
                    model: Some("gpt-5.4".to_string()),
                    effort: Some("high".to_string()),
                    ultracode: None,
                },
            ],
            ..AgentConf::default()
        };
        assert!(valid_pool.validate_for_role("work", &allowed).is_empty());
        assert!(valid_pool.validate_for_role("review", &allowed).is_empty());

        // check / chat reject pool mode and non-empty pool.
        assert!(!valid_pool.validate_for_role("check", &allowed).is_empty());
        assert!(!valid_pool.validate_for_role("chat", &allowed).is_empty());

        // Empty pool rejected in pool mode.
        let empty_pool = AgentConf {
            mode: Some(AGENT_MODE_POOL.to_string()),
            pool: Vec::new(),
            ..AgentConf::default()
        };
        assert!(!empty_pool.validate_for_role("work", &allowed).is_empty());

        // Duplicate entries detected (ultracode: false == omitted).
        let dup_pool = AgentConf {
            mode: Some(AGENT_MODE_POOL.to_string()),
            pool: vec![
                AgentPoolEntry {
                    tool: "claude".to_string(),
                    model: Some("opus".to_string()),
                    effort: Some("medium".to_string()),
                    ultracode: Some(false),
                },
                AgentPoolEntry {
                    tool: "claude".to_string(),
                    model: Some("opus".to_string()),
                    effort: Some("medium".to_string()),
                    ultracode: None,
                },
            ],
            ..AgentConf::default()
        };
        assert_eq!(dup_pool.duplicate_pool_indices(), vec![1]);
        assert!(!dup_pool.validate_for_role("review", &allowed).is_empty());

        // Non-claude ultracode, unknown tool, invalid mode rejected.
        let bad_entry = AgentConf {
            mode: Some("weighted".to_string()),
            pool: vec![AgentPoolEntry {
                tool: "unknown".to_string(),
                model: None,
                effort: None,
                ultracode: Some(true),
            }],
            ..AgentConf::default()
        };
        let errs = bad_entry.validate_for_role("work", &allowed);
        assert!(errs.len() >= 3, "expected mode, tool, ultracode errors: {errs:?}");
        assert!(!bad_entry.is_empty(), "unknown mode must not be treated as empty");
        assert!(
            !AgentConf {
                mode: Some("weighted".to_string()),
                ..AgentConf::default()
            }
            .is_empty()
        );

        // Blank-tool entries are skipped by duplicate_pool_indices (matching validate_for_role).
        let blank_entries = AgentConf {
            mode: Some(AGENT_MODE_POOL.to_string()),
            pool: vec![AgentPoolEntry::default(), AgentPoolEntry::default()],
            ..AgentConf::default()
        };
        assert!(blank_entries.duplicate_pool_indices().is_empty());

        // GlobalConf preview label + validate_agent_pools integration.
        let mut global = GlobalConf {
            agent: "codex".to_string(),
            ..GlobalConf::default()
        };
        assert_eq!(global.work_agent_preview_label(), "codex");
        assert!(!global.work_is_pool_mode());

        global.agents.insert("work".to_string(), valid_pool);
        assert!(global.work_is_pool_mode());
        assert_eq!(global.work_agent_preview_label(), "랜덤 풀 (2개 · 균등 랜덤)");
        assert!(global.validate_agent_pools(&allowed).is_empty());

        global.agents.insert("chat".to_string(), empty_pool);
        assert!(!global.validate_agent_pools(&allowed).is_empty());
    }

    #[test]
    fn agent_preview_request_and_response_round_trip() {
        let mut global = GlobalConf {
            agent: "codex".to_string(),
            ..GlobalConf::default()
        };
        global.agents.insert(
            "work".to_string(),
            AgentConf {
                tool: Some("claude".to_string()),
                model: Some("opus".to_string()),
                effort: Some("high".to_string()),
                ultracode: Some(true),
                ..AgentConf::default()
            },
        );
        global.agents.insert(
            "review".to_string(),
            AgentConf {
                model: Some("review-model".to_string()),
                ..AgentConf::default()
            },
        );
        // Unknown role keys must not be forwarded to the backend.
        global
            .agents
            .insert("unknown".to_string(), AgentConf::default());

        let global_req = AgentPreviewRequest::global(&global);
        let global_json = serde_json::to_value(&global_req).unwrap();
        assert_eq!(global_json["agent"], "codex");
        assert!(global_json.get("repo_agent").is_none());
        assert!(global_json["agents"].get("unknown").is_none());
        assert_eq!(global_json["agents"]["work"]["tool"], "claude");

        let repo_inherit_req = AgentPreviewRequest::repo(&global, None);
        let repo_inherit_json = serde_json::to_value(&repo_inherit_req).unwrap();
        assert!(repo_inherit_json.get("repo_agent").is_some());
        assert!(repo_inherit_json["repo_agent"].is_null());
        assert!(repo_inherit_json["agents"].get("review").is_none());

        let override_conf = AgentConf {
            effort: Some("low".to_string()),
            ..AgentConf::default()
        };
        let repo_override_req = AgentPreviewRequest::repo(&global, Some(&override_conf));
        let repo_override_json = serde_json::to_value(&repo_override_req).unwrap();
        assert_eq!(repo_override_json["repo_agent"]["effort"], "low");

        let raw_resp = serde_json::json!({
            "work": {
                "values": { "tool": "claude", "model": "opus", "effort": "high", "ultracode": true },
                "sources": { "tool": "role", "model": "role", "effort": "role", "ultracode": "role" }
            },
            "review": {
                "values": { "tool": "codex", "model": null, "effort": null, "ultracode": false },
                "sources": { "tool": "global", "model": "cli", "effort": "cli", "ultracode": "cli" },
                "mode": "pool",
                "pool": [
                    {
                        "tool": "agy",
                        "model": "gemini-helium-high",
                        "effort": "high",
                        "ultracode": false,
                        "effort_source": "model",
                        "label": "agy gemini-helium-high/high"
                    }
                ]
            }
        });
        let resp: AgentPreviewResponse = serde_json::from_value(raw_resp).unwrap();
        let work = resp.role("work").expect("work role");
        assert!(!work.is_pool());
        assert_eq!(work.values.tool, "claude");
        assert_eq!(work.values.model.as_deref(), Some("opus"));
        assert!(work.values.ultracode);
        assert_eq!(work.sources.tool.label_for_role("work"), "전역 투입 카드");
        assert_eq!(AgentPreviewSource::Repo.label_for_role("work"), "레포 설정");
        assert_eq!(AgentPreviewSource::Global.label_for_role("review"), "기본 도구");
        assert_eq!(AgentPreviewSource::Model.label_for_role("chat"), "모델 고정값");

        let review = resp.role("review").expect("review role");
        assert!(review.is_pool());
        assert_eq!(review.pool.len(), 1);
        assert_eq!(
            review.pool[0].effort_source,
            Some(AgentPreviewPoolEffortSource::Model)
        );
        assert_eq!(
            review.pool[0].effort_source.and_then(|s| s.hint()),
            Some("추론 강도: 모델 고정값")
        );
        assert!(resp.role("check").is_none());
        assert!(resp.role("chat").is_none());
    }
}
