use crate::board::StageTone;
use crate::types::Project;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const MAX_ROUTINE_NAME_LEN: usize = 120;
pub const MAX_ROUTINE_DESC_LEN: usize = 2_000;
pub const MAX_ROUTINE_PROMPT_LEN: usize = 32_000;
pub const MAX_ROUTINE_INTERVAL_MIN: u32 = 525_600;
pub const DEFAULT_ROUTINE_TIMEZONE: &str = "Asia/Seoul";
pub const DEFAULT_ROUTINE_TIMEOUT_MIN: u32 = 30;

pub const WEEKDAY_LABELS: [&str; 7] = ["일", "월", "화", "수", "목", "금", "토"];

pub const BUILDER_CREATE_EXAMPLES: &[&str] = &[
    "매일 아침 9시에 열려 있는 PR 상태를 요약해서 알려줘",
    "매시간 배포 상태를 확인하고 오류 있을 때만 알림 보내줘",
    "평일 오후 6시에 오늘 머지된 PR과 남은 작업을 정리해 줘",
    "매주 월요일 오전 10시에 3일 이상 멈춘 티켓이 있으면 알려줘",
];

pub const BUILDER_EDIT_EXAMPLES: &[&str] = &[
    "실행 주기를 평일 오전 9시로 바꿔줘",
    "오류나 변경 사항이 있을 때만 알림을 보내도록 바꿔줘",
    "프롬프트에 간결한 체크리스트 요약 형식을 추가해 줘",
];

pub const AGENT_MODE_SINGLE: &str = "single";
pub const AGENT_MODE_POOL: &str = "pool";
pub const AGENT_POOL_ROLES: [&str; 2] = ["work", "review"];

pub fn role_supports_agent_pool(role: &str) -> bool {
    AGENT_POOL_ROLES.contains(&role)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct AgentPoolEntry {
    pub tool: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ultracode: Option<bool>,
}

impl AgentPoolEntry {
    /// Return a trimmed copy, or `None` if `tool` is blank.
    /// `ultracode` is only kept when `tool == "claude"` and `true`.
    pub fn normalized(&self) -> Option<Self> {
        let tool = self.tool.trim();
        if tool.is_empty() {
            return None;
        }
        let model = self
            .model
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let effort = self
            .effort
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let ultracode = if tool == "claude" {
            self.ultracode.filter(|&v| v)
        } else {
            None
        };
        Some(Self {
            tool: tool.to_string(),
            model,
            effort,
            ultracode,
        })
    }

    /// Canonical collision-free key for duplicate detection across `(tool, model, effort, ultracode)`.
    /// Treats omitted `ultracode` and `ultracode: false` as equivalent (and ignores `ultracode` on non-claude tools).
    pub fn canonical_key(&self) -> String {
        let tool = self.tool.trim();
        let model = self.model.as_deref().map(str::trim).unwrap_or("");
        let effort = self.effort.as_deref().map(str::trim).unwrap_or("");
        let ultra = if tool == "claude" && self.ultracode.unwrap_or(false) {
            "1"
        } else {
            "0"
        };
        format!("{tool}\0{model}\0{effort}\0{ultra}")
    }

    /// Human-readable summary matching `ChatEffectiveAgent::summary_label`.
    pub fn summary_label(&self) -> String {
        let mut parts = Vec::new();
        let tool = self.tool.trim();
        if !tool.is_empty() {
            parts.push(tool);
        }
        if let Some(m) = self.model.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            parts.push(m);
        }
        if let Some(e) = self.effort.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            parts.push(e);
        }
        if tool == "claude" && self.ultracode.unwrap_or(false) {
            parts.push("ultracode");
        }
        if parts.is_empty() {
            "미지정".to_string()
        } else {
            parts.join(" · ")
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct AgentConf {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ultracode: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub pool: Vec<AgentPoolEntry>,
}

impl AgentConf {
    pub fn is_pool_mode(&self) -> bool {
        self.mode.as_deref().map(str::trim) == Some(AGENT_MODE_POOL)
    }

    pub fn effective_mode(&self) -> &str {
        if self.is_pool_mode() {
            AGENT_MODE_POOL
        } else {
            AGENT_MODE_SINGLE
        }
    }

    pub fn is_empty(&self) -> bool {
        let has_non_single_mode = self
            .mode
            .as_deref()
            .map(str::trim)
            .is_some_and(|m| !m.is_empty() && m != AGENT_MODE_SINGLE);
        self.tool.as_deref().unwrap_or("").trim().is_empty()
            && self.model.as_deref().unwrap_or("").trim().is_empty()
            && self.effort.as_deref().unwrap_or("").trim().is_empty()
            && !self.ultracode.unwrap_or(false)
            && !has_non_single_mode
            && self.pool.is_empty()
    }

    /// Return a trimmed copy, or `None` if no fields are set.
    pub fn normalized(&self) -> Option<Self> {
        let tool = self
            .tool
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let model = self
            .model
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let effort = self
            .effort
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let ultracode = self.ultracode.filter(|&v| v);
        let mode = self
            .mode
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let pool: Vec<AgentPoolEntry> = self
            .pool
            .iter()
            .filter_map(AgentPoolEntry::normalized)
            .collect();
        let out = Self {
            tool,
            model,
            effort,
            ultracode,
            mode,
            pool,
        };
        if out.is_empty() { None } else { Some(out) }
    }

    /// Indices of duplicate pool entries (every occurrence after the first with the same canonical key).
    /// Entries with an empty tool are skipped to match `validate_for_role()`.
    pub fn duplicate_pool_indices(&self) -> Vec<usize> {
        let mut seen = std::collections::HashSet::new();
        let mut dups = Vec::new();
        for (idx, entry) in self.pool.iter().enumerate() {
            if entry.tool.trim().is_empty() {
                continue;
            }
            let key = entry.canonical_key();
            if !seen.insert(key) {
                dups.push(idx);
            }
        }
        dups
    }

    /// Human-readable labels for each entry in `pool`.
    pub fn pool_labels(&self) -> Vec<String> {
        self.pool.iter().map(AgentPoolEntry::summary_label).collect()
    }

    /// Client-side validation errors for `global.agents.<role>` pool configuration
    /// matching the backend `TOOTHPASTE-600` contract.
    pub fn validate_for_role(&self, role: &str, allowed_agents: &[String]) -> Vec<String> {
        let mut errors = Vec::new();
        let prefix = format!("global.agents.{role}");

        if let Some(m) = self.mode.as_deref().map(str::trim).filter(|s| !s.is_empty())
            && m != AGENT_MODE_SINGLE
            && m != AGENT_MODE_POOL
        {
            errors.push(format!("{prefix}.mode: single 또는 pool이어야 해요"));
        }

        if !role_supports_agent_pool(role) {
            if self.is_pool_mode() {
                errors.push(format!("{prefix}.mode: {role} 역할은 랜덤 풀을 지원하지 않아요"));
            }
            if !self.pool.is_empty() {
                errors.push(format!("{prefix}.pool: {role} 역할은 단일 모델만 허용해요"));
            }
            return errors;
        }

        if self.is_pool_mode() && self.pool.is_empty() {
            errors.push(format!(
                "{prefix}.pool: 랜덤 풀에는 최소 1개 이상의 모델을 추가해야 해요"
            ));
            return errors;
        }

        let mut seen = std::collections::HashSet::new();
        for (idx, entry) in self.pool.iter().enumerate() {
            let item_prefix = format!("{prefix}.pool[{idx}]");
            let tool = entry.tool.trim();
            if tool.is_empty() {
                errors.push(format!("{item_prefix}.tool: 도구를 선택해 주세요"));
            } else if !allowed_agents.is_empty() && !allowed_agents.iter().any(|a| a == tool) {
                errors.push(format!(
                    "{item_prefix}.tool: {} 중 하나여야 해요",
                    allowed_agents.join(", ")
                ));
            }
            if entry.ultracode.unwrap_or(false) && tool != "claude" {
                errors.push(format!(
                    "{item_prefix}.ultracode: claude에서만 켤 수 있어요"
                ));
            }
            if !tool.is_empty() && !seen.insert(entry.canonical_key()) {
                errors.push(format!(
                    "{item_prefix}: 중복된 조합이에요 ({})",
                    entry.summary_label()
                ));
            }
        }
        errors
    }

    pub fn summary_label(&self) -> String {
        if self.is_pool_mode() {
            return if self.pool.is_empty() {
                "랜덤 풀 (항목 없음)".to_string()
            } else {
                format!("랜덤 풀 ({}개 · 균등 랜덤)", self.pool.len())
            };
        }
        let mut parts = Vec::new();
        if let Some(t) = self.tool.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            parts.push(t);
        }
        if let Some(m) = self.model.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            parts.push(m);
        }
        if let Some(e) = self.effort.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            parts.push(e);
        }
        if parts.is_empty() {
            "기본 설정".to_string()
        } else {
            parts.join(" / ")
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum RoutineScheduleKind {
    Interval,
    #[default]
    Daily,
    Weekly,
    Cron,
}

impl RoutineScheduleKind {
    pub const ALL: [Self; 4] = [Self::Interval, Self::Daily, Self::Weekly, Self::Cron];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Interval => "interval",
            Self::Daily => "daily",
            Self::Weekly => "weekly",
            Self::Cron => "cron",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Interval => "주기 반복",
            Self::Daily => "매일",
            Self::Weekly => "요일 지정",
            Self::Cron => "Cron",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct RoutineScheduleSpec {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub every_min: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hour: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub minute: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub days: Option<Vec<u8>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expr: Option<String>,
}

impl RoutineScheduleSpec {
    pub fn interval(every_min: u32) -> Self {
        Self {
            every_min: Some(every_min),
            ..Self::default()
        }
    }

    pub fn daily(hour: u8, minute: u8) -> Self {
        Self {
            hour: Some(hour),
            minute: Some(minute),
            ..Self::default()
        }
    }

    pub fn weekly(mut days: Vec<u8>, hour: u8, minute: u8) -> Self {
        days.retain(|d| *d <= 6);
        days.sort_unstable();
        days.dedup();
        Self {
            days: Some(days),
            hour: Some(hour),
            minute: Some(minute),
            ..Self::default()
        }
    }

    pub fn cron(expr: impl Into<String>) -> Self {
        Self {
            expr: Some(expr.into()),
            ..Self::default()
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum RoutineNotifyMode {
    #[default]
    Always,
    OnError,
    OnChange,
    Never,
}

impl RoutineNotifyMode {
    pub const ALL: [Self; 4] = [Self::Always, Self::OnChange, Self::OnError, Self::Never];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Always => "always",
            Self::OnError => "on_error",
            Self::OnChange => "on_change",
            Self::Never => "never",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Always => "항상 알림",
            Self::OnChange => "변경 시 알림",
            Self::OnError => "오류 시 알림",
            Self::Never => "알림 없음",
        }
    }

    pub const fn description(self) -> &'static str {
        match self {
            Self::Always => "실행이 끝날 때마다 수신함·브라우저 알림을 보냅니다.",
            Self::OnChange => "정상 실행 중 이상·변경이 보고된 경우에만 알립니다 ([NO_ALERT] 제외).",
            Self::OnError => "실패하거나 시간 초과될 때만 알립니다.",
            Self::Never => "수신함 알림을 보내지 않고 실행 이력에만 남깁니다.",
        }
    }

    pub const fn tone(self) -> StageTone {
        match self {
            Self::Always => StageTone::Info,
            Self::OnChange => StageTone::Success,
            Self::OnError => StageTone::Warning,
            Self::Never => StageTone::Neutral,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum RoutineRunStatus {
    Running,
    Completed,
    Failed,
    Timeout,
    #[default]
    Stopped,
}

impl RoutineRunStatus {
    pub const ALL: [Self; 5] = [
        Self::Running,
        Self::Completed,
        Self::Failed,
        Self::Timeout,
        Self::Stopped,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Timeout => "timeout",
            Self::Stopped => "stopped",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Running => "실행 중",
            Self::Completed => "완료",
            Self::Failed => "실패",
            Self::Timeout => "시간 초과",
            Self::Stopped => "중지",
        }
    }

    pub const fn tone(self) -> StageTone {
        match self {
            Self::Running => StageTone::Info,
            Self::Completed => StageTone::Success,
            Self::Failed => StageTone::Danger,
            Self::Timeout => StageTone::Warning,
            Self::Stopped => StageTone::Neutral,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum RoutineRunTrigger {
    #[default]
    Schedule,
    Manual,
}

impl RoutineRunTrigger {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Schedule => "정기 실행",
            Self::Manual => "수동 실행",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct RoutineRunTokens {
    pub input: Option<i64>,
    pub cache_read_input: Option<i64>,
    pub cache_creation_input: Option<i64>,
    pub output: Option<i64>,
    pub total: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct RoutineRun {
    pub id: i64,
    pub routine_id: String,
    pub routine_name: Option<String>,
    pub trigger: RoutineRunTrigger,
    pub status: RoutineRunStatus,
    pub handle: Option<String>,
    pub log_path: Option<String>,
    pub started_at: String,
    pub finished_at: Option<String>,
    pub duration_s: Option<f64>,
    pub exit_code: Option<i64>,
    pub summary: Option<String>,
    pub output: Option<String>,
    pub error: Option<String>,
    pub notify_skipped: bool,
    pub input_tokens: Option<i64>,
    pub cache_read_input_tokens: Option<i64>,
    pub cache_creation_input_tokens: Option<i64>,
    pub output_tokens: Option<i64>,
    pub tokens: Option<RoutineRunTokens>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct RoutineRunLogTail {
    pub run_id: i64,
    pub log_path: Option<String>,
    pub stdout: String,
    pub stderr: String,
    pub truncated: bool,
    pub stdout_truncated: bool,
    pub stderr_truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Routine {
    pub id: String,
    pub name: String,
    pub description: String,
    pub enabled: bool,
    pub schedule_kind: RoutineScheduleKind,
    pub schedule_spec: RoutineScheduleSpec,
    pub timezone: String,
    pub prompt: String,
    pub project_id: Option<String>,
    pub repo: Option<String>,
    pub agent: Option<AgentConf>,
    pub timeout_min: u32,
    pub notify_mode: RoutineNotifyMode,
    pub builder_chat_id: Option<String>,
    pub last_run_at: Option<String>,
    pub next_run_at: Option<String>,
    pub last_status: Option<RoutineRunStatus>,
    pub created_at: String,
    pub updated_at: String,
    pub running: bool,
    pub last_run: Option<RoutineRun>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct RoutineStats {
    pub total: usize,
    pub enabled: usize,
    pub running: usize,
    pub recent_24h_completed: usize,
    pub recent_24h_failed: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct RoutinesResponse {
    pub routines: Vec<Routine>,
    pub stats: RoutineStats,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct RoutineDetailResponse {
    pub routine: Routine,
    pub runs: Vec<RoutineRun>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct RoutineRunsResponse {
    pub runs: Vec<RoutineRun>,
    pub total: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct RoutineRunDetailResponse {
    pub run: RoutineRun,
    pub routine: Routine,
    pub log_tail: RoutineRunLogTail,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct RoutineDraft {
    pub name: String,
    pub description: String,
    pub schedule_kind: RoutineScheduleKind,
    pub schedule_spec: RoutineScheduleSpec,
    pub timezone: String,
    pub project_id: Option<String>,
    pub repo: Option<String>,
    pub notify_mode: RoutineNotifyMode,
    pub timeout_min: u32,
    pub prompt: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent: Option<AgentConf>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct RoutineBuilderChat {
    pub id: String,
    pub routine_id: Option<String>,
    pub title: String,
    pub tool: Option<String>,
    pub draft: Option<RoutineDraft>,
    pub running: bool,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct RoutineBuilderMessage {
    pub id: i64,
    pub chat_id: String,
    pub role: String,
    pub text: Option<String>,
    pub ts: String,
    pub failed: bool,
    pub finished_at: Option<String>,
    pub agent: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct RoutineBuilderBusy {
    pub since: String,
    pub log: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct RoutineBuilderMessagesResponse {
    pub chat: RoutineBuilderChat,
    pub messages: Vec<RoutineBuilderMessage>,
    pub draft: Option<RoutineDraft>,
    pub busy: Option<RoutineBuilderBusy>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoutineCreatePayload {
    pub name: String,
    pub prompt: String,
    pub schedule_kind: RoutineScheduleKind,
    pub schedule_spec: RoutineScheduleSpec,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timezone: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project_id: Option<Option<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repo: Option<Option<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent: Option<Option<AgentConf>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timeout_min: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notify_mode: Option<RoutineNotifyMode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub builder_chat_id: Option<Option<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run_now: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoutineUpdatePayload {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub schedule_kind: Option<RoutineScheduleKind>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub schedule_spec: Option<RoutineScheduleSpec>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timezone: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project_id: Option<Option<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repo: Option<Option<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent: Option<Option<AgentConf>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timeout_min: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notify_mode: Option<RoutineNotifyMode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct RoutineCreateResponse {
    pub ok: bool,
    pub routine: Routine,
    pub run: Option<RoutineRun>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct RoutineMutationResponse {
    pub ok: bool,
    pub routine: Routine,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct RoutineDeleteResponse {
    pub ok: bool,
    pub id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct RoutineRunNowResponse {
    pub ok: bool,
    pub run: RoutineRun,
    pub routine: Routine,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct RoutineRunStopResponse {
    pub ok: bool,
    pub run: RoutineRun,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct RoutineBuilderCreateResponse {
    pub ok: bool,
    pub id: String,
    pub chat: RoutineBuilderChat,
    pub draft: Option<RoutineDraft>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct RoutineBuilderSendResponse {
    pub ok: bool,
    pub turn: i64,
    pub chat_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct RoutineBuilderStopResponse {
    pub ok: bool,
    pub chat: RoutineBuilderChat,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct RoutineBuilderApplyResponse {
    pub ok: bool,
    pub routine: Routine,
    pub run: Option<RoutineRun>,
}

// ------------------------------------------------------------ Formatting & Validation

pub fn format_routine_schedule(
    kind: RoutineScheduleKind,
    spec: &RoutineScheduleSpec,
    timezone: Option<&str>,
) -> String {
    let tz_suffix = match timezone.map(str::trim).filter(|s| !s.is_empty()) {
        Some(tz) if tz != DEFAULT_ROUTINE_TIMEZONE => format!(" ({tz})"),
        _ => String::new(),
    };
    match kind {
        RoutineScheduleKind::Interval => {
            let mins = spec.every_min.unwrap_or(0);
            if mins > 0 && mins.is_multiple_of(1440) {
                format!("{}일마다{tz_suffix}", mins / 1440)
            } else if mins > 0 && mins.is_multiple_of(60) {
                format!("{}시간마다{tz_suffix}", mins / 60)
            } else {
                format!("{mins}분마다{tz_suffix}")
            }
        }
        RoutineScheduleKind::Daily => {
            let hour = spec.hour.unwrap_or(0);
            let minute = spec.minute.unwrap_or(0);
            format!("매일 {hour:02}:{minute:02}{tz_suffix}")
        }
        RoutineScheduleKind::Weekly => {
            let hour = spec.hour.unwrap_or(0);
            let minute = spec.minute.unwrap_or(0);
            let mut days: Vec<u8> = spec
                .days
                .as_deref()
                .unwrap_or(&[])
                .iter()
                .copied()
                .filter(|d| *d <= 6)
                .collect();
            days.sort_unstable();
            days.dedup();
            let day_text = match days.as_slice() {
                [1, 2, 3, 4, 5] => "평일".to_string(),
                [0, 6] => "주말".to_string(),
                [0, 1, 2, 3, 4, 5, 6] => "매일".to_string(),
                _ => {
                    let joined = days
                        .iter()
                        .map(|d| WEEKDAY_LABELS[*d as usize])
                        .collect::<Vec<_>>()
                        .join("·");
                    format!("매주 {joined}")
                }
            };
            format!("{day_text} {hour:02}:{minute:02}{tz_suffix}")
        }
        RoutineScheduleKind::Cron => {
            let expr = spec.expr.as_deref().unwrap_or("").trim();
            format!("Cron · {expr}{tz_suffix}")
        }
    }
}

fn parse_cron_dow_field(token: &str) -> Option<Vec<u8>> {
    let mut days = Vec::new();
    for part in token.split(',') {
        if part.is_empty() {
            return None;
        }
        if let Some((a_str, b_str)) = part.split_once('-') {
            let a: u8 = a_str.parse().ok()?;
            let b: u8 = b_str.parse().ok()?;
            if a > 7 || b > 7 || a > b {
                return None;
            }
            for d in a..=b {
                days.push(if d == 7 { 0 } else { d });
            }
        } else {
            let n: u8 = part.parse().ok()?;
            if n > 7 {
                return None;
            }
            days.push(if n == 7 { 0 } else { n });
        }
    }
    if days.is_empty() {
        return None;
    }
    days.sort_unstable();
    days.dedup();
    Some(days)
}

pub fn describe_cron_korean(expr: &str) -> Option<String> {
    let fields: Vec<&str> = expr.split_whitespace().collect();
    if fields.len() != 5 {
        return None;
    }
    let (min_f, hour_f, dom_f, mon_f, dow_f) =
        (fields[0], fields[1], fields[2], fields[3], fields[4]);

    if dom_f == "*" && mon_f == "*" && dow_f == "*" {
        if let Some(step_s) = min_f.strip_prefix("*/")
            && hour_f == "*"
            && let Ok(step) = step_s.parse::<u8>()
            && (1..=59).contains(&step)
        {
            return Some(format!("{step}분마다"));
        }
        if min_f == "0"
            && let Some(step_s) = hour_f.strip_prefix("*/")
            && let Ok(step) = step_s.parse::<u8>()
            && (1..=23).contains(&step)
        {
            return Some(format!("{step}시간마다"));
        }
    }

    if dom_f != "*" || mon_f != "*" {
        return None;
    }
    let minute: u8 = min_f.parse().ok()?;
    let hour: u8 = hour_f.parse().ok()?;
    if minute > 59 || hour > 23 {
        return None;
    }
    let hhmm = format!("{hour:02}:{minute:02}");
    if dow_f == "*" {
        return Some(format!("매일 {hhmm}"));
    }
    let days = parse_cron_dow_field(dow_f)?;
    match days.as_slice() {
        [0, 1, 2, 3, 4, 5, 6] => Some(format!("매일 {hhmm}")),
        [1, 2, 3, 4, 5] => Some(format!("평일 {hhmm}")),
        [0, 6] => Some(format!("주말 {hhmm}")),
        _ => {
            let joined = days
                .iter()
                .map(|d| WEEKDAY_LABELS[*d as usize])
                .collect::<Vec<_>>()
                .join("·");
            Some(format!("매주 {joined} {hhmm}"))
        }
    }
}

pub fn parse_hhmm(raw: &str) -> Option<(u8, u8)> {
    let trimmed = raw.trim();
    let (h_str, m_str) = trimmed.split_once(':')?;
    if h_str.len() != 2 || m_str.len() != 2 {
        return None;
    }
    let hour: u8 = h_str.parse().ok()?;
    let minute: u8 = m_str.parse().ok()?;
    if hour > 23 || minute > 59 {
        return None;
    }
    Some((hour, minute))
}

pub const CRON_PRESETS: [(&str, &str); 6] = [
    ("매 15분", "*/15 * * * *"),
    ("매시간", "0 * * * *"),
    ("매일 09:00", "0 9 * * *"),
    ("평일 09:00", "0 9 * * 1-5"),
    ("매주 월 09:00", "0 9 * * 1"),
    ("매월 1일 09:00", "0 9 1 * *"),
];

pub fn split_cron_fields(expr: &str) -> [String; 5] {
    let raw: Vec<&str> = expr.split(' ').collect();
    if raw.len() == 5 {
        return [
            raw[0].to_string(),
            raw[1].to_string(),
            raw[2].to_string(),
            raw[3].to_string(),
            raw[4].to_string(),
        ];
    }
    let tokens: Vec<&str> = expr.split_whitespace().collect();
    [
        tokens.first().copied().unwrap_or("").to_string(),
        tokens.get(1).copied().unwrap_or("").to_string(),
        tokens.get(2).copied().unwrap_or("").to_string(),
        tokens.get(3).copied().unwrap_or("").to_string(),
        tokens.get(4).copied().unwrap_or("").to_string(),
    ]
}

fn parse_cron_field_values(
    token: &str,
    lo: u8,
    hi: u8,
    is_dow: bool,
) -> Result<(Vec<u8>, bool), String> {
    let clean = token.trim();
    if clean.is_empty() {
        return Err("비어 있는 Cron 필드가 있어요.".to_string());
    }
    let wildcard = clean == "*";
    let mut vals = Vec::new();
    for part in clean.split(',') {
        if part.is_empty() {
            return Err(format!("잘못된 Cron 목록이에요: {clean}"));
        }
        let (base, step, has_slash) = if let Some((b, s)) = part.split_once('/') {
            let step_val: u8 = s
                .parse()
                .map_err(|_| format!("잘못된 Cron 간격 표현이에요: {part}"))?;
            if step_val < 1 {
                return Err(format!("Cron 간격은 1 이상이어야 해요: {part}"));
            }
            (b, step_val, true)
        } else {
            (part, 1u8, false)
        };

        let (r_lo, r_hi) = if base == "*" {
            (lo, if is_dow { 6 } else { hi })
        } else if let Some((a_s, b_s)) = base.split_once('-') {
            let a: u8 = a_s
                .parse()
                .map_err(|_| format!("잘못된 Cron 범위예요: {part}"))?;
            let b: u8 = b_s
                .parse()
                .map_err(|_| format!("잘못된 Cron 범위예요: {part}"))?;
            if a < lo || b > hi || a > b {
                return Err(format!("Cron 범위({lo}~{hi})를 벗어났어요: {part}"));
            }
            (a, b)
        } else {
            let v: u8 = base
                .parse()
                .map_err(|_| format!("지원하지 않는 Cron 표현이에요: {part}"))?;
            if v < lo || v > hi {
                return Err(format!("Cron 값({lo}~{hi})을 벗어났어요: {part}"));
            }
            if has_slash && step != 1 {
                let norm_v = if is_dow && v == 7 { 0 } else { v };
                (norm_v, if is_dow { 6 } else { hi })
            } else {
                vals.push(if is_dow && v == 7 { 0 } else { v });
                continue;
            }
        };

        let mut v = r_lo;
        while v <= r_hi {
            vals.push(if is_dow && v == 7 { 0 } else { v });
            match v.checked_add(step) {
                Some(next) => v = next,
                None => break,
            }
        }
    }
    vals.sort_unstable();
    vals.dedup();
    if vals.is_empty() {
        return Err(format!("빈 Cron 값이에요: {clean}"));
    }
    Ok((vals, wildcard))
}

fn days_in_month_u32(year: i32, month: u32) -> u32 {
    use chrono::NaiveDate;
    let (ny, nm) = if month == 12 {
        (year + 1, 1)
    } else {
        (year, month + 1)
    };
    NaiveDate::from_ymd_opt(ny, nm, 1)
        .and_then(|d| d.pred_opt())
        .map(|d| chrono::Datelike::day(&d))
        .unwrap_or(28)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CronNextRunPreview {
    pub normalized: String,
    pub description: Option<String>,
    pub next_run_label: String,
    pub relative_label: Option<String>,
}

fn describe_cron_extended(expr: &str) -> Option<String> {
    if let Some(desc) = describe_cron_korean(expr) {
        return Some(desc);
    }
    let fields: Vec<&str> = expr.split_whitespace().collect();
    if fields.len() != 5 {
        return None;
    }
    let (min_f, hour_f, dom_f, mon_f, dow_f) =
        (fields[0], fields[1], fields[2], fields[3], fields[4]);
    if dom_f == "*" && mon_f == "*" && dow_f == "*" && hour_f == "*" {
        if min_f == "0" {
            return Some("매시간 정각".to_string());
        }
        if let Ok(m) = min_f.parse::<u8>()
            && m <= 59
        {
            return Some(format!("매시간 {m:02}분"));
        }
    }
    let minute: u8 = min_f.parse().ok()?;
    let hour: u8 = hour_f.parse().ok()?;
    if minute > 59 || hour > 23 {
        return None;
    }
    let hhmm = format!("{hour:02}:{minute:02}");
    if let Ok(dom) = dom_f.parse::<u8>()
        && (1..=31).contains(&dom)
        && dow_f == "*"
    {
        if mon_f == "*" {
            return Some(format!("매월 {dom}일 {hhmm}"));
        }
        if let Ok(mon) = mon_f.parse::<u8>()
            && (1..=12).contains(&mon)
        {
            return Some(format!("매년 {mon}월 {dom}일 {hhmm}"));
        }
    }
    None
}

fn is_valid_iana_timezone_syntax(tz: &str) -> bool {
    if matches!(tz, "UTC" | "GMT" | "Etc/UTC" | "Etc/GMT") {
        return true;
    }
    let mut parts = tz.split('/');
    let Some(area) = parts.next() else {
        return false;
    };
    let Some(loc) = parts.next() else {
        return false;
    };
    let valid_part = |s: &str| {
        !s.is_empty()
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'+'))
    };
    valid_part(area) && valid_part(loc) && parts.all(valid_part)
}

fn resolve_preview_offset(tz: &str) -> Result<(chrono::FixedOffset, bool), String> {
    let trimmed = tz.trim();
    if trimmed.is_empty() {
        return Err("타임존을 입력해 주세요.".to_string());
    }
    if !is_valid_iana_timezone_syntax(trimmed) {
        return Err(format!("알 수 없는 타임존이에요: {trimmed}"));
    }
    let out = match trimmed {
        "Asia/Seoul" | "Asia/Tokyo" => (
            chrono::FixedOffset::east_opt(9 * 3600).expect("valid +09:00"),
            true,
        ),
        "UTC" | "Etc/UTC" | "GMT" | "Etc/GMT" => (
            chrono::FixedOffset::east_opt(0).expect("valid +00:00"),
            true,
        ),
        "Asia/Shanghai" | "Asia/Singapore" | "Asia/Hong_Kong" => (
            chrono::FixedOffset::east_opt(8 * 3600).expect("valid +08:00"),
            true,
        ),
        _ => (*chrono::Local::now().offset(), false),
    };
    Ok(out)
}

fn format_relative_minutes_korean(mins: i64) -> String {
    if mins <= 1 {
        return "곧 실행".to_string();
    }
    if mins < 60 {
        return format!("{mins}분 뒤");
    }
    let hours = mins / 60;
    let rem_mins = mins % 60;
    if hours < 24 {
        return if rem_mins > 0 {
            format!("{hours}시간 {rem_mins}분 뒤")
        } else {
            format!("{hours}시간 뒤")
        };
    }
    let days = hours / 24;
    let rem_hours = hours % 24;
    if rem_hours > 0 {
        format!("{days}일 {rem_hours}시간 뒤")
    } else {
        format!("{days}일 뒤")
    }
}

pub fn preview_cron_next_run(
    raw: &str,
    timezone: &str,
    now_utc: chrono::DateTime<chrono::Utc>,
) -> Result<CronNextRunPreview, String> {
    use chrono::{Datelike as _, NaiveDate, NaiveTime, TimeZone as _, Timelike as _};

    let tz = timezone.trim();
    if tz.is_empty() {
        return Err("타임존을 입력해 주세요.".to_string());
    }
    let normalized = validate_cron_expr(raw)?;
    let fields: Vec<&str> = normalized.split_whitespace().collect();
    let (minutes, _) = parse_cron_field_values(fields[0], 0, 59, false)?;
    let (hours, _) = parse_cron_field_values(fields[1], 0, 23, false)?;
    let (doms, dom_wild) = parse_cron_field_values(fields[2], 1, 31, false)?;
    let (months, _) = parse_cron_field_values(fields[3], 1, 12, false)?;
    let (dows, dow_wild) = parse_cron_field_values(fields[4], 0, 7, true)?;

    if !dom_wild && dow_wild {
        let valid = months
            .iter()
            .any(|&m| doms.iter().any(|&d| u32::from(d) <= days_in_month_u32(2024, u32::from(m))));
        if !valid {
            return Err(format!("존재하지 않는 월/일 조합이에요: {normalized}"));
        }
    }

    let (offset, exact_tz) = resolve_preview_offset(tz)?;
    let local_now = now_utc.with_timezone(&offset);
    let now_naive = local_now.naive_local();
    let start_year = now_naive.year();

    let day_matches = |d: NaiveDate| -> bool {
        if dom_wild && dow_wild {
            return true;
        }
        let dow = d.weekday().num_days_from_sunday() as u8;
        let dom = d.day() as u8;
        if dom_wild {
            dows.contains(&dow)
        } else if dow_wild {
            doms.contains(&dom)
        } else {
            doms.contains(&dom) || dows.contains(&dow)
        }
    };

    for year in start_year..=(start_year + 8) {
        for &m in &months {
            let month = u32::from(m);
            if year == start_year && month < now_naive.month() {
                continue;
            }
            let last_day = days_in_month_u32(year, month);
            let start_day = if year == start_year && month == now_naive.month() {
                now_naive.day()
            } else {
                1
            };
            for day in start_day..=last_day {
                let Some(d) = NaiveDate::from_ymd_opt(year, month, day) else {
                    continue;
                };
                if !day_matches(d) {
                    continue;
                }
                let is_today = year == start_year && month == now_naive.month() && day == now_naive.day();
                for &h in &hours {
                    let hour = u32::from(h);
                    if is_today && hour < now_naive.hour() {
                        continue;
                    }
                    for &min in &minutes {
                        let minute = u32::from(min);
                        if is_today && hour == now_naive.hour() && minute <= now_naive.minute() {
                            continue;
                        }
                        let Some(t) = NaiveTime::from_hms_opt(hour, minute, 0) else {
                            continue;
                        };
                        let cand_naive = d.and_time(t);
                        let Some(cand_dt) = offset.from_local_datetime(&cand_naive).single() else {
                            continue;
                        };
                        let cand_utc = cand_dt.with_timezone(&chrono::Utc);
                        if cand_utc <= now_utc {
                            continue;
                        }
                        let dow_idx = d.weekday().num_days_from_sunday() as usize;
                        let date_prefix = if year != start_year {
                            format!("{year}-{month:02}-{day:02}")
                        } else {
                            format!("{month:02}-{day:02}")
                        };
                        let base_label =
                            format!("{date_prefix} ({}) {hour:02}:{minute:02}", WEEKDAY_LABELS[dow_idx]);
                        let next_run_label = if exact_tz {
                            base_label
                        } else {
                            format!("{base_label} (로컬 기준)")
                        };
                        let diff_min = ((cand_utc - now_utc).num_seconds() + 30) / 60;
                        return Ok(CronNextRunPreview {
                            description: describe_cron_extended(&normalized),
                            normalized,
                            next_run_label,
                            relative_label: exact_tz.then(|| format_relative_minutes_korean(diff_min)),
                        });
                    }
                }
            }
        }
    }

    Err("8년 이내 다음 실행 시각을 찾지 못했어요.".to_string())
}

pub fn validate_cron_expr(raw: &str) -> Result<String, String> {
    let fields: Vec<&str> = raw.split_whitespace().collect();
    if fields.len() != 5 {
        return Err("Cron 표현식은 5개 필드(분 시 일 월 요일)여야 해요.".to_string());
    }
    for f in &fields {
        if !f
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'*' | b',' | b'/' | b'-'))
        {
            return Err("Cron 표현식은 5개 필드(분 시 일 월 요일)여야 해요.".to_string());
        }
    }
    Ok(fields.join(" "))
}

pub fn format_routine_schedule_preview(
    kind: RoutineScheduleKind,
    spec: &RoutineScheduleSpec,
    timezone: &str,
) -> Result<String, String> {
    let tz = timezone.trim();
    if tz.is_empty() {
        return Err("타임존을 입력해 주세요.".to_string());
    }
    match kind {
        RoutineScheduleKind::Interval => {
            let mins = spec.every_min.unwrap_or(0);
            if !(1..=MAX_ROUTINE_INTERVAL_MIN).contains(&mins) {
                return Err("실행 간격은 1~525,600분 사이 정수로 입력해 주세요.".to_string());
            }
        }
        RoutineScheduleKind::Daily => {
            let (Some(h), Some(m)) = (spec.hour, spec.minute) else {
                return Err("실행 시각을 HH:MM 형식으로 입력해 주세요.".to_string());
            };
            if h > 23 || m > 59 {
                return Err("실행 시각을 HH:MM 형식으로 입력해 주세요.".to_string());
            }
        }
        RoutineScheduleKind::Weekly => {
            let (Some(h), Some(m)) = (spec.hour, spec.minute) else {
                return Err("실행 시각을 HH:MM 형식으로 입력해 주세요.".to_string());
            };
            if h > 23 || m > 59 {
                return Err("실행 시각을 HH:MM 형식으로 입력해 주세요.".to_string());
            }
            let days = spec.days.as_deref().unwrap_or(&[]);
            if days.is_empty() || days.iter().any(|d| *d > 6) {
                return Err("실행할 요일을 최소 1개 선택해 주세요.".to_string());
            }
        }
        RoutineScheduleKind::Cron => {
            let expr = spec.expr.as_deref().unwrap_or("");
            let normalized = validate_cron_expr(expr)?;
            let base = format_routine_schedule(
                RoutineScheduleKind::Cron,
                &RoutineScheduleSpec::cron(&normalized),
                Some(tz),
            );
            if let Some(hint) = describe_cron_korean(&normalized) {
                return Ok(format!("{base} ({hint})"));
            }
            return Ok(base);
        }
    }
    Ok(format_routine_schedule(kind, spec, Some(tz)))
}

pub fn validate_routine_draft(draft: &RoutineDraft) -> Result<(), String> {
    let name = draft.name.trim();
    if name.is_empty() {
        return Err("루틴 이름을 입력해 주세요.".to_string());
    }
    if name.chars().count() > MAX_ROUTINE_NAME_LEN {
        return Err(format!(
            "루틴 이름은 {MAX_ROUTINE_NAME_LEN}자 이하로 입력해 주세요."
        ));
    }
    if draft.description.trim().chars().count() > MAX_ROUTINE_DESC_LEN {
        return Err(format!(
            "설명은 {MAX_ROUTINE_DESC_LEN}자 이하로 입력해 주세요."
        ));
    }
    let prompt = draft.prompt.trim();
    if prompt.is_empty() {
        return Err("실행 프롬프트를 입력해 주세요.".to_string());
    }
    if prompt.chars().count() > MAX_ROUTINE_PROMPT_LEN {
        return Err(format!(
            "실행 프롬프트는 {MAX_ROUTINE_PROMPT_LEN}자 이하로 입력해 주세요."
        ));
    }
    if !(1..=120).contains(&draft.timeout_min) {
        return Err("제한 시간은 1~120분 사이 정수로 입력해 주세요.".to_string());
    }
    format_routine_schedule_preview(draft.schedule_kind, &draft.schedule_spec, &draft.timezone)?;
    Ok(())
}

pub fn routine_target_label(
    project_id: Option<&str>,
    repo: Option<&str>,
    projects: &[Project],
) -> String {
    let proj_name = project_id
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|pid| {
            projects
                .iter()
                .find(|p| p.id == pid)
                .map(|p| p.name.as_str())
                .filter(|n| !n.trim().is_empty())
                .unwrap_or(pid)
        });
    let repo_name = repo.map(str::trim).filter(|s| !s.is_empty());
    match (proj_name, repo_name) {
        (Some(p), Some(r)) => format!("{p} · {r}"),
        (Some(p), None) => p.to_string(),
        (None, Some(r)) => r.to_string(),
        (None, None) => "공용 작업공간".to_string(),
    }
}

pub fn format_duration_korean(seconds: Option<f64>) -> String {
    let Some(s) = seconds else {
        return "-".to_string();
    };
    if !s.is_finite() {
        return "-".to_string();
    }
    let rounded = s.max(0.0).round() as u64;
    if rounded < 60 {
        return format!("{rounded}초");
    }
    let mins = rounded / 60;
    let secs = rounded % 60;
    if mins < 60 {
        return if secs > 0 {
            format!("{mins}분 {secs}초")
        } else {
            format!("{mins}분")
        };
    }
    let hours = mins / 60;
    let rem_mins = mins % 60;
    if rem_mins > 0 {
        format!("{hours}시간 {rem_mins}분")
    } else {
        format!("{hours}시간")
    }
}

/// Strip fenced `routine-draft` JSON blocks from builder assistant messages so the chat pane stays readable,
/// returning `(display_text, extracted_drafts)`.
pub fn strip_routine_draft_fences(text: &str) -> (String, Vec<RoutineDraft>) {
    let mut display_lines = Vec::new();
    let mut drafts = Vec::new();
    let mut in_draft_fence: Option<char> = None;
    let mut fence_len: usize = 0;
    let mut buf = String::new();

    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(fence_ch) = in_draft_fence {
            let is_close = trimmed.len() >= fence_len
                && trimmed.chars().all(|c| c == fence_ch);
            if is_close {
                if let Ok(val) = serde_json::from_str::<Value>(buf.trim())
                    && let Ok(draft) = serde_json::from_value::<RoutineDraft>(val)
                    && validate_routine_draft(&draft).is_ok()
                {
                    drafts.push(draft);
                }
                buf.clear();
                in_draft_fence = None;
                fence_len = 0;
            } else {
                if !buf.is_empty() {
                    buf.push('\n');
                }
                buf.push_str(line);
            }
            continue;
        }

        let first = trimmed.chars().next();
        if matches!(first, Some('`' | '~')) {
            let ch = first.unwrap();
            let count = trimmed.chars().take_while(|c| *c == ch).count();
            if count >= 3 {
                let info = trimmed[count..].trim().to_ascii_lowercase();
                if info == "routine-draft" {
                    in_draft_fence = Some(ch);
                    fence_len = count;
                    buf.clear();
                    continue;
                }
            }
        }
        display_lines.push(line);
    }

    if in_draft_fence.is_some() {
        display_lines.push(&buf);
    }

    let cleaned = display_lines.join("\n").trim().to_string();
    (cleaned, drafts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_korean_schedules_and_cron_preview() {
        assert_eq!(
            format_routine_schedule(
                RoutineScheduleKind::Interval,
                &RoutineScheduleSpec::interval(60),
                Some("Asia/Seoul")
            ),
            "1시간마다"
        );
        assert_eq!(
            format_routine_schedule(
                RoutineScheduleKind::Interval,
                &RoutineScheduleSpec::interval(1440),
                Some("UTC")
            ),
            "1일마다 (UTC)"
        );
        assert_eq!(
            format_routine_schedule(
                RoutineScheduleKind::Weekly,
                &RoutineScheduleSpec::weekly(vec![1, 2, 3, 4, 5], 9, 0),
                Some("Asia/Seoul")
            ),
            "평일 09:00"
        );
        assert_eq!(
            format_routine_schedule_preview(
                RoutineScheduleKind::Cron,
                &RoutineScheduleSpec::cron("0 9 * * 1-5"),
                "Asia/Seoul"
            )
            .unwrap(),
            "Cron · 0 9 * * 1-5 (평일 09:00)"
        );
        assert_eq!(describe_cron_korean("*/15 * * * *").as_deref(), Some("15분마다"));
        assert_eq!(describe_cron_korean("0 */2 * * *").as_deref(), Some("2시간마다"));

        assert_eq!(
            split_cron_fields("0 9 * * 1-5"),
            ["0", "9", "*", "*", "1-5"]
        );
        assert_eq!(
            split_cron_fields("0  * * 1-5"),
            ["0", "", "*", "*", "1-5"]
        );
        let fixed_now = chrono::DateTime::parse_from_rfc3339("2026-12-31T00:00:00Z")
            .unwrap()
            .with_timezone(&chrono::Utc);
        let next = preview_cron_next_run("0 9 * * 1-5", "Asia/Seoul", fixed_now).unwrap();
        assert_eq!(next.description.as_deref(), Some("평일 09:00"));
        assert_eq!(next.next_run_label, "2027-01-01 (금) 09:00");
        assert_eq!(next.relative_label.as_deref(), Some("1일 뒤"));

        let monthly = preview_cron_next_run("0 9 1 * *", "Asia/Seoul", fixed_now).unwrap();
        assert_eq!(monthly.description.as_deref(), Some("매월 1일 09:00"));
        assert!(preview_cron_next_run("0 9 31 2 *", "Asia/Seoul", fixed_now).is_err());
        assert!(preview_cron_next_run("60 9 * * *", "Asia/Seoul", fixed_now).is_err());
        assert!(preview_cron_next_run("0 9 * * *", "KST", fixed_now).is_err());
        assert!(preview_cron_next_run("0 9 * * *", "+09:00", fixed_now).is_err());
        assert!(preview_cron_next_run("0 9 * * *", "foo", fixed_now).is_err());
        assert!(preview_cron_next_run("0 9 * * *", "America/New_York", fixed_now).is_ok());
    }

    #[test]
    fn validates_routine_draft_and_strips_builder_fences() {
        let mut draft = RoutineDraft {
            name: "매일 PR 요약".to_string(),
            description: "오픈 PR 요약".to_string(),
            schedule_kind: RoutineScheduleKind::Daily,
            schedule_spec: RoutineScheduleSpec::daily(9, 0),
            timezone: "Asia/Seoul".to_string(),
            project_id: None,
            repo: None,
            notify_mode: RoutineNotifyMode::OnChange,
            timeout_min: 30,
            prompt: "열려 있는 PR을 요약해 줘.".to_string(),
            enabled: Some(true),
            agent: None,
        };
        assert!(validate_routine_draft(&draft).is_ok());
        draft.timeout_min = 0;
        assert!(validate_routine_draft(&draft).is_err());

        let msg = "초안을 만들었어요.\n```routine-draft\n{\"name\":\"매일 PR 요약\",\"description\":\"\",\"schedule_kind\":\"daily\",\"schedule_spec\":{\"hour\":9,\"minute\":0},\"timezone\":\"Asia/Seoul\",\"notify_mode\":\"always\",\"timeout_min\":30,\"prompt\":\"요약해 줘\"}\n```\n확인해 주세요.";
        let (display, extracted) = strip_routine_draft_fences(msg);
        assert_eq!(display, "초안을 만들었어요.\n확인해 주세요.");
        assert_eq!(extracted.len(), 1);
        assert_eq!(extracted[0].name, "매일 PR 요약");
    }
}
