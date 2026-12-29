use crate::automations::AgentConf;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::str::FromStr;

// ------------------------------------------------------------ Shared Domain Enums
// Mirror `ticket_pilot/domain.py` (verified 1:1 by `tests/test_api_contract.py`).

macro_rules! define_domain_enum {
    (
        $(#[$meta:meta])*
        pub enum $name:ident {
            $($variant:ident => $wire:literal),+ $(,)?
        }
    ) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
        pub enum $name {
            $(
                #[serde(rename = $wire)]
                $variant,
            )+
        }

        impl $name {
            pub const ALL: &'static [Self] = &[$(Self::$variant),+];

            pub const fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $wire,)+
                }
            }

            pub fn parse(value: &str) -> Option<Self> {
                match value {
                    $($wire => Some(Self::$variant),)+
                    _ => None,
                }
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(self.as_str())
            }
        }

        impl FromStr for $name {
            type Err = ();

            fn from_str(s: &str) -> Result<Self, Self::Err> {
                Self::parse(s).ok_or(())
            }
        }
    };
}

define_domain_enum! {
    /// Pipeline ticket stages (exact order matches `ticket_pilot/domain.py::Stage`).
    pub enum Stage {
        Conflict => "conflict",
        Rework => "rework",
        Queued => "queued",
        NeedsRepo => "needs_repo",
        Unmapped => "unmapped",
        WaitingDep => "waiting_dep",
        MilestoneError => "milestone_error",
        NeedsStaging => "needs_staging",
        MsHold => "ms_hold",
        Collecting => "collecting",
        Dispatched => "dispatched",
        InProgress => "in_progress",
        Blocked => "blocked",
        AgentDone => "agent_done",
        PrOpen => "pr_open",
        Reviewed => "reviewed",
        Approving => "approving",
        Milestone => "milestone",
        Deploying => "deploying",
        Staged => "staged",
        Merged => "merged",
        Done => "done",
        Closed => "closed",
        Skipped => "skipped",
        Open => "open",
    }
}

define_domain_enum! {
    /// Run lifecycle states (`ticket_pilot/domain.py::RunState`).
    pub enum RunState {
        Active => "active",
        Finished => "finished",
        Abandoned => "abandoned",
    }
}

define_domain_enum! {
    /// Run origins (`ticket_pilot/domain.py::RunOrigin`).
    pub enum RunOrigin {
        Dispatch => "dispatch",
        Adopt => "adopt",
        Milestone => "milestone",
    }
}

define_domain_enum! {
    /// Workspace statuses (`ticket_pilot/domain.py::WorkspaceStatus`).
    pub enum WorkspaceStatus {
        Todo => "todo",
        InProgress => "in-progress",
        InReview => "in-review",
        Completed => "completed",
    }
}

define_domain_enum! {
    /// Blocked run reasons (`ticket_pilot/domain.py::BlockReason`).
    pub enum BlockReason {
        Blocked => "blocked",
        Paused => "paused",
        Violation => "violation",
        AgentExit => "agent_exit",
        AgentTimeout => "agent_timeout",
        AgentLimit => "agent_limit",
        ReworkCap => "rework_cap",
        CheckFail => "check_fail",
    }
}

define_domain_enum! {
    /// Pull request states (`ticket_pilot/domain.py::PRState`).
    pub enum PrState {
        Open => "OPEN",
        Merged => "MERGED",
        Closed => "CLOSED",
    }
}

define_domain_enum! {
    /// Pull request mergeability (`ticket_pilot/domain.py::PRMergeable`).
    pub enum PrMergeable {
        Mergeable => "MERGEABLE",
        Conflicting => "CONFLICTING",
    }
}

define_domain_enum! {
    /// Local/CI check statuses (`ticket_pilot/domain.py::CheckStatus`).
    pub enum CheckStatus {
        Running => "running",
        Pass => "pass",
        Fail => "fail",
        Flaky => "flaky",
        Timeout => "timeout",
        Error => "error",
        CiPending => "ci_pending",
    }
}

define_domain_enum! {
    /// AI review verdicts (`ticket_pilot/domain.py::ReviewVerdict`).
    pub enum ReviewVerdict {
        Approve => "approve",
        Changes => "changes",
        Blocked => "blocked",
    }
}

define_domain_enum! {
    /// Staging diff verdicts (`ticket_pilot/domain.py::StagingDiffVerdict`).
    pub enum StagingDiffVerdict {
        Ready => "ready",
        Building => "building",
        Broken => "broken",
        None => "none",
        Error => "error",
    }
}

define_domain_enum! {
    /// Release statuses (`ticket_pilot/domain.py::ReleaseStatus`).
    pub enum ReleaseStatus {
        Requested => "requested",
        Pending => "pending",
        Running => "running",
        Deploying => "deploying",
        Done => "done",
        Aborted => "aborted",
        Failed => "failed",
        Cancelled => "cancelled",
        Empty => "empty",
    }
}

pub(crate) fn deserialize_null_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    T: Default + Deserialize<'de>,
    D: Deserializer<'de>,
{
    let opt = Option::deserialize(deserializer)?;
    Ok(opt.unwrap_or_default())
}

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
    #[serde(deserialize_with = "deserialize_null_default")]
    pub current: String,
    pub update: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct StateMeta {
    pub last_sync: Option<String>,
    pub last_scan: Option<String>,
    pub settings: Value,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub release_hold: bool,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub next_release_at: String,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub rules: HashMap<String, Value>,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub modes: HashMap<String, String>,
    pub last_diff_scan: Option<String>,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub repo_versions: HashMap<String, String>,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub version: VersionInfo,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Ticket {
    #[serde(deserialize_with = "deserialize_null_default")]
    pub gid: String,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub key: String,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub name: String,
    #[serde(deserialize_with = "deserialize_null_default")]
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
    #[serde(deserialize_with = "deserialize_null_default")]
    pub has_tag: i64,
    pub deps_json: Option<String>,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub open_deps: i64,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub completed: i64,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub assigned: i64,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub stage: String,
    pub repo_override: Option<String>,
    #[serde(deserialize_with = "deserialize_null_default")]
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
pub struct RunStall {
    #[serde(deserialize_with = "deserialize_null_default")]
    pub kind: String,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub reason: String,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub detail: String,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub detected_at: String,
    pub terminal: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Run {
    #[serde(deserialize_with = "deserialize_null_default")]
    pub id: i64,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub ticket_gid: String,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub repo: String,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub worktree_name: String,
    pub worktree_path: Option<String>,
    pub branch: Option<String>,
    pub terminal: Option<String>,
    pub ws_status: Option<String>,
    pub ws_comment: Option<String>,
    pub block_reason: Option<String>,
    pub state: Option<String>,
    pub origin: Option<String>,
    pub stall: Option<RunStall>,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub created_at: String,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub updated_at: String,
}

pub const ACTIVE_RUN_STAGES: &[&str] = &["dispatched", "in_progress"];
pub const RUN_STREAM_TEXT_LIMIT: usize = 200_000;
pub const RUN_STREAM_LOG_LIMIT: usize = 4_000;
pub const RUN_STREAM_MAX_TOOLS: usize = 100;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct RunTool {
    #[serde(deserialize_with = "deserialize_null_default")]
    pub id: String,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub name: String,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub status: String,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub summary: String,
    pub started_at: Option<f64>,
    pub finished_at: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct RunActivitySummary {
    #[serde(deserialize_with = "deserialize_null_default")]
    pub running: bool,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub agent: String,
    pub model: Option<String>,
    pub started_at: Option<f64>,
    pub last_event_at: Option<f64>,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub tool_count: u64,
    pub current_tool: Option<RunTool>,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub recent_tools: Vec<RunTool>,
}

pub type RunsActivityMap = HashMap<String, RunActivitySummary>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RunStreamConnection {
    #[default]
    Connecting,
    Live,
    Reconnecting,
    Closed,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct RunStreamSnapshot {
    pub run_id: Option<i64>,
    pub ticket_gid: Option<String>,
    pub running: Option<bool>,
    pub agent: Option<String>,
    pub model: Option<String>,
    pub started_at: Option<f64>,
    pub last_event_at: Option<f64>,
    pub total_tool_calls: Option<u64>,
    pub text: Option<String>,
    pub tools: Vec<RunTool>,
    pub log: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct RunStreamDelta {
    pub run_id: Option<i64>,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub text: String,
    pub last_event_at: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct RunStreamToolEvent {
    pub run_id: Option<i64>,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub id: String,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub name: String,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub status: String,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub summary: String,
    pub started_at: Option<f64>,
    pub finished_at: Option<f64>,
    pub total_tool_calls: Option<u64>,
    pub last_event_at: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct RunStreamLogEvent {
    pub run_id: Option<i64>,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub text: String,
    pub last_event_at: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct RunStreamStatusEvent {
    pub run_id: Option<i64>,
    pub phase: Option<String>,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub detail: String,
    pub last_event_at: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct RunStreamDoneEvent {
    pub run_id: Option<i64>,
    pub state: Option<String>,
    pub exit_code: Option<i64>,
    pub last_event_at: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum RunStreamEvent {
    Snapshot(RunStreamSnapshot),
    Delta(RunStreamDelta),
    Tool(RunStreamToolEvent),
    Log(RunStreamLogEvent),
    Status(RunStreamStatusEvent),
    Done(RunStreamDoneEvent),
    Unknown { event: String, data: String },
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct RunStreamState {
    pub run_id: i64,
    pub running: bool,
    pub state: Option<String>,
    pub exit_code: Option<i64>,
    pub agent: String,
    pub model: Option<String>,
    pub started_at: Option<f64>,
    pub last_event_at: Option<f64>,
    pub total_tool_calls: u64,
    pub text: String,
    pub tools: Vec<RunTool>,
    pub log: String,
    pub phase: Option<String>,
    pub phase_detail: String,
    pub connection: RunStreamConnection,
}

fn is_valid_run_tool_status(status: &str) -> bool {
    matches!(status, "running" | "completed" | "failed")
}

fn trim_utf8_tail(s: &str, max_chars: usize) -> String {
    let char_count = s.chars().count();
    if char_count <= max_chars {
        return s.to_string();
    }
    let skip = char_count - max_chars;
    s.chars().skip(skip).collect()
}

fn upsert_run_tool(tools: &mut Vec<RunTool>, incoming: RunTool) -> bool {
    if let Some(existing) = tools.iter_mut().find(|t| t.id == incoming.id) {
        if !incoming.name.is_empty() {
            existing.name = incoming.name;
        }
        existing.status = incoming.status;
        if !incoming.summary.is_empty() {
            existing.summary = incoming.summary;
        }
        if incoming.started_at.is_some() {
            existing.started_at = incoming.started_at;
        }
        if incoming.finished_at.is_some() {
            existing.finished_at = incoming.finished_at;
        }
        false
    } else {
        tools.push(incoming);
        if tools.len() > RUN_STREAM_MAX_TOOLS {
            let overflow = tools.len() - RUN_STREAM_MAX_TOOLS;
            tools.drain(0..overflow);
        }
        true
    }
}

impl RunStreamState {
    pub fn new(run_id: i64) -> Self {
        Self {
            run_id,
            running: true,
            connection: RunStreamConnection::Connecting,
            ..Self::default()
        }
    }

    pub fn apply_event(&mut self, event: RunStreamEvent) {
        match event {
            RunStreamEvent::Snapshot(snap) => {
                if let Some(rid) = snap.run_id
                    && rid != self.run_id
                {
                    return;
                }
                let mut tools = Vec::new();
                for t in snap.tools {
                    if t.id.is_empty() || !is_valid_run_tool_status(&t.status) {
                        continue;
                    }
                    let name = if t.name.is_empty() {
                        "tool".to_string()
                    } else {
                        t.name
                    };
                    upsert_run_tool(
                        &mut tools,
                        RunTool {
                            id: t.id,
                            name,
                            status: t.status,
                            summary: t.summary,
                            started_at: t.started_at,
                            finished_at: t.finished_at,
                        },
                    );
                }
                self.total_tool_calls = snap.total_tool_calls.unwrap_or(tools.len() as u64);
                self.tools = tools;
                if let Some(running) = snap.running {
                    self.running = running;
                }
                if let Some(agent) = snap.agent {
                    self.agent = agent;
                }
                if snap.model.is_some() {
                    self.model = snap.model;
                }
                if snap.started_at.is_some() {
                    self.started_at = snap.started_at;
                }
                self.last_event_at = snap.last_event_at;
                self.text = snap
                    .text
                    .map(|t| trim_utf8_tail(&t, RUN_STREAM_TEXT_LIMIT))
                    .unwrap_or_default();
                self.log = snap
                    .log
                    .map(|l| trim_utf8_tail(&l, RUN_STREAM_LOG_LIMIT))
                    .unwrap_or_default();
                self.phase = None;
                self.phase_detail.clear();
                self.connection = RunStreamConnection::Live;
            }
            RunStreamEvent::Delta(delta) => {
                if let Some(rid) = delta.run_id
                    && rid != self.run_id
                {
                    return;
                }
                if delta.text.is_empty() {
                    return;
                }
                let mut combined = self.text.clone();
                combined.push_str(&delta.text);
                self.text = trim_utf8_tail(&combined, RUN_STREAM_TEXT_LIMIT);
                if delta.last_event_at.is_some() {
                    self.last_event_at = delta.last_event_at;
                }
                if matches!(self.phase.as_deref(), Some("thinking") | Some("working")) {
                    self.phase = None;
                }
            }
            RunStreamEvent::Tool(ev) => {
                if let Some(rid) = ev.run_id
                    && rid != self.run_id
                {
                    return;
                }
                if ev.id.is_empty() || !is_valid_run_tool_status(&ev.status) {
                    return;
                }
                let name = if ev.name.is_empty() {
                    "tool".to_string()
                } else {
                    ev.name
                };
                let added = upsert_run_tool(
                    &mut self.tools,
                    RunTool {
                        id: ev.id,
                        name,
                        status: ev.status,
                        summary: ev.summary,
                        started_at: ev.started_at,
                        finished_at: ev.finished_at,
                    },
                );
                if let Some(total) = ev.total_tool_calls {
                    self.total_tool_calls = self.total_tool_calls.max(total);
                } else if added {
                    self.total_tool_calls = self.total_tool_calls.saturating_add(1);
                }
                if ev.last_event_at.is_some() {
                    self.last_event_at = ev.last_event_at;
                }
            }
            RunStreamEvent::Log(ev) => {
                if let Some(rid) = ev.run_id
                    && rid != self.run_id
                {
                    return;
                }
                if ev.text.is_empty() {
                    return;
                }
                let mut combined = self.log.clone();
                combined.push_str(&ev.text);
                self.log = trim_utf8_tail(&combined, RUN_STREAM_LOG_LIMIT);
                if ev.last_event_at.is_some() {
                    self.last_event_at = ev.last_event_at;
                }
            }
            RunStreamEvent::Status(ev) => {
                if let Some(rid) = ev.run_id
                    && rid != self.run_id
                {
                    return;
                }
                self.phase = ev.phase;
                self.phase_detail = ev.detail;
                if ev.last_event_at.is_some() {
                    self.last_event_at = ev.last_event_at;
                }
            }
            RunStreamEvent::Done(ev) => {
                if let Some(rid) = ev.run_id
                    && rid != self.run_id
                {
                    return;
                }
                self.running = false;
                if ev.state.is_some() {
                    self.state = ev.state;
                }
                self.exit_code = ev.exit_code;
                self.connection = RunStreamConnection::Closed;
            }
            RunStreamEvent::Unknown { .. } => {}
        }
    }

    pub fn running_tool(&self) -> Option<&RunTool> {
        self.tools.iter().rev().find(|t| t.status == "running")
    }
}

pub fn format_agent_label(agent: Option<&str>, model: Option<&str>) -> String {
    let mut parts = Vec::new();
    if let Some(a) = agent.map(str::trim).filter(|s| !s.is_empty()) {
        parts.push(a);
    }
    if let Some(m) = model.map(str::trim).filter(|s| !s.is_empty()) {
        parts.push(m);
    }
    if parts.is_empty() {
        "에이전트".to_string()
    } else {
        parts.join(" · ")
    }
}

pub fn format_elapsed_secs(started_at_sec: Option<f64>, now_sec: f64) -> String {
    let Some(start) = started_at_sec.filter(|v| v.is_finite()) else {
        return String::new();
    };
    let total_sec = (now_sec - start).max(0.0).floor() as u64;
    let h = total_sec / 3600;
    let m = (total_sec % 3600) / 60;
    let s = total_sec % 60;
    if h > 0 {
        format!("{h}시간 {m}분")
    } else if m > 0 {
        format!("{m}분 {s}초")
    } else {
        format!("{s}초")
    }
}

pub fn format_relative_seconds(ts_sec: Option<f64>, now_sec: f64) -> String {
    let Some(ts) = ts_sec.filter(|v| v.is_finite()) else {
        return "대기 중".to_string();
    };
    let diff_sec = (now_sec - ts).max(0.0).floor() as u64;
    if diff_sec < 60 {
        format!("{diff_sec}초 전")
    } else {
        let diff_min = diff_sec / 60;
        if diff_min < 60 {
            format!("{diff_min}분 전")
        } else {
            format!("{}시간 전", diff_min / 60)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct CheckRow {
    #[serde(deserialize_with = "deserialize_null_default")]
    pub id: i64,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub name: String,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub cmd: String,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub status: String,
    pub exit_code: Option<i64>,
    pub duration_s: Option<f64>,
    pub log_path: Option<String>,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub created_at: String,
    pub finished_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct PrChecks {
    #[serde(deserialize_with = "deserialize_null_default")]
    pub state: String,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub rows: Vec<CheckRow>,
    pub gate: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct PullRequest {
    #[serde(deserialize_with = "deserialize_null_default")]
    pub ticket_gid: String,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub repo: String,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub url: String,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub number: i64,
    pub title: Option<String>,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub state: String,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub is_draft: i64,
    pub head_sha: Option<String>,
    pub head_verdict: Option<String>,
    pub head_ai_verdict: Option<String>,
    pub latest_review_summary: Option<String>,
    #[serde(deserialize_with = "deserialize_null_default")]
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
    #[serde(deserialize_with = "deserialize_null_default")]
    pub id: i64,
    pub ticket_gid: Option<String>,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub pr_url: String,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub verdict: String,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub summary: String,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub body: String,
    pub comment_url: Option<String>,
    pub head_sha: Option<String>,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub created_at: String,
    pub source: Option<String>,
    pub rework_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ReviewsResponse {
    #[serde(deserialize_with = "deserialize_null_default")]
    pub reviews: Vec<Review>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct RepoAgent {
    #[serde(deserialize_with = "deserialize_null_default")]
    pub tool: String,
    pub model: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct RepoInfo {
    #[serde(deserialize_with = "deserialize_null_default")]
    pub name: String,
    pub path: Option<String>,
    pub github: Option<String>,
    pub description: Option<String>,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub agent: RepoAgent,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub checks: Vec<String>,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub ci: bool,
    pub deploy: Option<Value>,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub max_rework: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ProjectMapRow {
    #[serde(deserialize_with = "deserialize_null_default")]
    pub project_id: String,
    pub project_gid: Option<String>,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub project_name: String,
    pub repo: Option<String>,
    pub role: Option<String>,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub is_default: i64,
    pub confidence: Option<String>,
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct StagingDiff {
    #[serde(deserialize_with = "deserialize_null_default")]
    pub repo: String,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub github: String,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub prod_branch: String,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub staging_branch: String,
    pub staging_head: Option<String>,
    pub ahead: Option<i64>,
    pub hotfixes: Option<i64>,
    pub via_ahead: Option<i64>,
    pub pipeline: Option<String>,
    #[serde(deserialize_with = "deserialize_null_default")]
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
    #[serde(deserialize_with = "deserialize_null_default")]
    pub id: i64,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub day: String,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub repo: String,
    pub github: Option<String>,
    #[serde(deserialize_with = "deserialize_null_default")]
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
    #[serde(deserialize_with = "deserialize_null_default")]
    pub gid: String,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub repo: String,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub path: String,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub port: u16,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub pid: i64,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub log: String,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub cmd: String,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub started: String,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub alive: bool,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub listening: bool,
    #[serde(deserialize_with = "deserialize_null_default")]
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
    #[serde(deserialize_with = "deserialize_null_default")]
    pub kind: String,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub sha: String,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub date: String,
    #[serde(deserialize_with = "deserialize_null_default")]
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
    #[serde(deserialize_with = "deserialize_null_default")]
    pub url: String,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub number: i64,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub key: String,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct DashboardState {
    #[serde(deserialize_with = "deserialize_null_default")]
    pub meta: StateMeta,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub staging_diffs: Vec<StagingDiff>,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub tickets: Vec<Ticket>,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub runs: Vec<Run>,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub prs: Vec<PullRequest>,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub staged_pr_urls: HashMap<String, Vec<String>>,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub repos: Vec<RepoInfo>,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub project_map: Vec<ProjectMapRow>,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub releases: Vec<Release>,
    #[serde(deserialize_with = "deserialize_null_default")]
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
pub struct TicketPauseRequest {
    pub ticket: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct TicketPauseResponse {
    pub ok: bool,
    pub run_id: Option<i64>,
    pub stopped: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TicketResumeRequest {
    pub ticket: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

impl TicketResumeRequest {
    pub fn new(ticket: impl Into<String>, text: Option<&str>) -> Self {
        let cleaned = text
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        Self {
            ticket: ticket.into(),
            text: cleaned,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct TicketResumeResponse {
    pub ok: bool,
    pub run_id: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TicketSteerRequest {
    pub ticket: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct TicketSteerResponse {
    pub ok: bool,
    pub run_id: Option<i64>,
    pub mode: Option<String>,
    pub terminal: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TicketSwitchAgentRequest {
    pub ticket: String,
    pub agent: crate::automations::AgentPoolEntry,
    #[serde(default)]
    pub note: String,
}

impl TicketSwitchAgentRequest {
    pub fn new(
        ticket: impl Into<String>,
        tool: impl Into<String>,
        model: Option<&str>,
        effort: Option<&str>,
        note: Option<&str>,
    ) -> Self {
        let raw = crate::automations::AgentPoolEntry {
            tool: tool.into(),
            model: model.map(str::to_string),
            effort: effort.map(str::to_string),
            ultracode: None,
        };
        let agent = raw
            .normalized()
            .unwrap_or(crate::automations::AgentPoolEntry {
                tool: raw.tool.trim().to_string(),
                model: None,
                effort: None,
                ultracode: None,
            });
        Self {
            ticket: ticket.into(),
            agent,
            note: note.map(str::trim).unwrap_or("").to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct TicketSwitchAgentResponse {
    pub ok: bool,
    pub run_id: Option<i64>,
    pub agent: Option<Value>,
    pub terminal: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TicketInterventionCapabilities {
    pub active_run_id: Option<i64>,
    pub is_active_stage: bool,
    pub is_paused: bool,
    pub can_intervene: bool,
    pub can_pause: bool,
    pub can_resume: bool,
    pub can_steer: bool,
    pub can_switch_agent: bool,
}

pub fn is_run_paused(stage: &str, latest_run: Option<&Run>) -> bool {
    Stage::parse(stage) == Some(Stage::Blocked)
        && latest_run.is_some_and(|r| {
            r.state.as_deref().and_then(RunState::parse) == Some(RunState::Active)
                && r.block_reason.as_deref().and_then(BlockReason::parse)
                    == Some(BlockReason::Paused)
        })
}

pub fn compute_ticket_intervention_capabilities(
    stage: &str,
    latest_run: Option<&Run>,
    pending_reply: bool,
    hide_steer_form: bool,
) -> TicketInterventionCapabilities {
    let active_run_id = latest_run
        .filter(|r| r.state.as_deref().and_then(RunState::parse) == Some(RunState::Active))
        .map(|r| r.id);
    let is_active_stage = ACTIVE_RUN_STAGES.contains(&stage);
    let is_paused = is_run_paused(stage, latest_run);
    let can_intervene =
        active_run_id.is_some() && (is_active_stage || Stage::parse(stage) == Some(Stage::Blocked));
    TicketInterventionCapabilities {
        active_run_id,
        is_active_stage,
        is_paused,
        can_intervene,
        can_pause: can_intervene && is_active_stage,
        can_resume: can_intervene && is_paused && !pending_reply,
        can_steer: can_intervene && !pending_reply && !hide_steer_form,
        can_switch_agent: can_intervene,
    }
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
pub struct ChatEffectiveAgent {
    pub tool: String,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub ultracode: bool,
}

impl ChatEffectiveAgent {
    pub fn summary_label(&self) -> String {
        let mut parts: Vec<&str> = Vec::new();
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
        if self.ultracode && tool == "claude" {
            parts.push("ultracode");
        }
        if parts.is_empty() {
            "기본 에이전트".to_string()
        } else {
            parts.join(" · ")
        }
    }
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
    pub is_main: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent: Option<AgentConf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effective_agent: Option<ChatEffectiveAgent>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ChatSetAgentResponse {
    pub ok: bool,
    pub id: String,
    pub conversation: Conversation,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ChatMainResponse {
    pub conversation: Conversation,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ProjectMemory {
    pub project_id: String,
    pub content: String,
    pub updated_at: Option<String>,
    pub updated_by: Option<String>,
    pub max_length: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ProjectMemorySaveResponse {
    pub ok: bool,
    pub project_id: String,
    pub content: String,
    pub updated_at: Option<String>,
    pub updated_by: Option<String>,
    pub max_length: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ChatSearchResult {
    pub message_id: i64,
    pub conversation_id: String,
    pub conversation_title: String,
    pub project_id: String,
    pub role: String,
    pub snippet: String,
    pub ts: Option<String>,
    pub is_main: bool,
    pub is_archive: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ChatSearchResponse {
    pub project_id: String,
    pub query: String,
    pub results: Vec<ChatSearchResult>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ChatResetResponse {
    pub ok: bool,
    pub id: String,
    pub message_id: i64,
    pub conversation: Conversation,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ChatBtwSendResponse {
    pub ok: bool,
    pub thread_id: String,
    pub message_id: i64,
    pub mode: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ChatBtwStopResponse {
    pub ok: bool,
    pub thread_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ChatBtwDeleteResponse {
    pub ok: bool,
    pub thread_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ChatBtwPromoteRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thread_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message_id: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ChatBtwPromoteResponse {
    pub ok: bool,
    pub project_id: String,
    pub content: String,
    pub updated_at: Option<String>,
    pub updated_by: Option<String>,
    pub max_length: usize,
    pub truncated: bool,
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
    pub has_more: bool,
    pub next_before: Option<i64>,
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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ChatBtwStreamReady {
    pub thread_id: String,
    pub project_id: String,
    pub mode: String,
    pub message_id: Option<i64>,
    pub turn: Option<i64>,
    pub agent: Option<String>,
    pub running: bool,
    pub since: Option<String>,
    pub messages: Vec<ChatMessage>,
    pub text: String,
    pub tools: Vec<Value>,
    pub log: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ChatBtwStreamDone {
    pub thread_id: String,
    pub message_id: Option<i64>,
    pub turn: Option<i64>,
    pub status: String,
    pub failed: bool,
    pub message: Option<ChatMessage>,
    pub messages: Vec<ChatMessage>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ChatBtwStreamEvent {
    Ready(ChatBtwStreamReady),
    Delta {
        text: String,
        turn: Option<i64>,
        raw: Value,
    },
    Tool(Value),
    Status(ChatStreamStatus),
    Log(Value),
    Done(ChatBtwStreamDone),
    Unknown {
        event: String,
        data: String,
    },
}

// ------------------------------------------------------------ Themes (GET /api/themes)

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ThemeEntry {
    pub id: String,
    pub file: String,
    pub name: String,
    pub base: String,
    pub builtin: bool,
    #[serde(default)]
    pub tokens: HashMap<String, String>,
    #[serde(default)]
    pub warnings: Vec<String>,
    pub ok: bool,
}

impl ThemeEntry {
    pub fn is_dark_base(&self) -> bool {
        self.base.eq_ignore_ascii_case("dark")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ThemeList {
    #[serde(default)]
    pub themes: Vec<ThemeEntry>,
    pub selected: String,
    pub user_dir: String,
}

impl ThemeList {
    pub fn find_usable(&self, id: &str) -> Option<&ThemeEntry> {
        self.themes.iter().find(|t| t.id == id && t.ok)
    }

    pub fn custom_themes(&self) -> impl Iterator<Item = &ThemeEntry> {
        self.themes.iter().filter(|t| !t.builtin && t.ok)
    }

    pub fn warning_themes(&self) -> impl Iterator<Item = &ThemeEntry> {
        self.themes.iter().filter(|t| !t.warnings.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::monitoring::{EventRow, EventsResponse};
    use serde_json::json;

    #[test]
    fn dashboard_state_deserializes_explicit_null_fields_to_defaults() {
        let payload = json!({
            "meta": {
                "last_sync": null,
                "last_scan": null,
                "settings": {},
                "release_hold": null,
                "next_release_at": null,
                "rules": null,
                "modes": null,
                "last_diff_scan": null,
                "repo_versions": null,
                "version": {
                    "current": null,
                    "update": null
                }
            },
            "tickets": [
                {
                    "gid": "ms:448",
                    "key": null,
                    "name": null,
                    "url": null,
                    "has_tag": null,
                    "open_deps": null,
                    "completed": null,
                    "assigned": null,
                    "stage": null,
                    "skip": null
                },
                {
                    "gid": "449",
                    "key": "TOOTHPASTE-449",
                    "name": "Fix null parsing",
                    "url": "https://github.com/bini59/toothpaste/issues/449",
                    "has_tag": 1,
                    "open_deps": 0,
                    "completed": 0,
                    "assigned": 1,
                    "stage": "in_progress",
                    "skip": 0
                }
            ],
            "runs": [
                {
                    "id": null,
                    "ticket_gid": null,
                    "repo": null,
                    "worktree_name": null,
                    "created_at": null,
                    "updated_at": null
                }
            ],
            "prs": [
                {
                    "ticket_gid": null,
                    "repo": null,
                    "url": null,
                    "number": null,
                    "state": null,
                    "is_draft": null,
                    "rework_count": null,
                    "checks": {
                        "state": null,
                        "rows": [
                            {
                                "id": null,
                                "name": null,
                                "cmd": null,
                                "status": null,
                                "created_at": null
                            }
                        ],
                        "gate": null
                    }
                }
            ],
            "staged_pr_urls": null,
            "repos": [
                {
                    "name": null,
                    "agent": {
                        "tool": null,
                        "model": null
                    },
                    "checks": null,
                    "ci": null,
                    "max_rework": null
                }
            ],
            "project_map": [
                {
                    "project_id": null,
                    "project_name": null,
                    "is_default": null
                }
            ],
            "staging_diffs": [
                {
                    "repo": null,
                    "github": null,
                    "prod_branch": null,
                    "staging_branch": null,
                    "verdict": null
                }
            ],
            "releases": [
                {
                    "id": null,
                    "day": null,
                    "repo": null,
                    "status": null
                }
            ],
            "dev_servers": [
                {
                    "gid": null,
                    "repo": null,
                    "path": null,
                    "port": null,
                    "pid": null,
                    "log": null,
                    "cmd": null,
                    "started": null,
                    "alive": null,
                    "listening": null,
                    "tail": null
                }
            ]
        });

        let state: DashboardState =
            serde_json::from_value(payload).expect("DashboardState should deserialize with nulls");

        assert_eq!(state.tickets.len(), 2);
        let ms_ticket = &state.tickets[0];
        assert_eq!(ms_ticket.gid, "ms:448");
        assert_eq!(ms_ticket.key, "");
        assert_eq!(ms_ticket.name, "");
        assert_eq!(ms_ticket.url, "");
        assert_eq!(ms_ticket.has_tag, 0);
        assert_eq!(ms_ticket.open_deps, 0);
        assert_eq!(ms_ticket.completed, 0);
        assert_eq!(ms_ticket.assigned, 0);
        assert_eq!(ms_ticket.stage, "");
        assert_eq!(ms_ticket.skip, 0);

        let normal_ticket = &state.tickets[1];
        assert_eq!(normal_ticket.key, "TOOTHPASTE-449");
        assert_eq!(
            normal_ticket.url,
            "https://github.com/bini59/toothpaste/issues/449"
        );
        assert_eq!(normal_ticket.has_tag, 1);

        assert_eq!(state.runs.len(), 1);
        assert_eq!(state.runs[0].id, 0);
        assert_eq!(state.runs[0].repo, "");
        assert_eq!(state.runs[0].worktree_name, "");
        assert_eq!(state.runs[0].created_at, "");
        assert_eq!(state.runs[0].updated_at, "");

        assert_eq!(state.prs.len(), 1);
        assert_eq!(state.prs[0].repo, "");
        assert_eq!(state.prs[0].state, "");
        assert_eq!(state.prs[0].is_draft, 0);
        assert_eq!(state.prs[0].number, 0);
        assert_eq!(state.prs[0].rework_count, 0);
        let checks = state.prs[0].checks.as_ref().expect("checks should exist");
        assert_eq!(checks.state, "");
        assert_eq!(checks.rows.len(), 1);
        assert_eq!(checks.rows[0].name, "");

        assert_eq!(state.project_map.len(), 1);
        assert_eq!(state.project_map[0].project_id, "");
        assert_eq!(state.project_map[0].project_name, "");
        assert_eq!(state.project_map[0].is_default, 0);

        assert_eq!(state.staging_diffs.len(), 1);
        assert_eq!(state.staging_diffs[0].repo, "");
        assert_eq!(state.staging_diffs[0].verdict, "");

        assert_eq!(state.releases.len(), 1);
        assert_eq!(state.releases[0].id, 0);
        assert_eq!(state.releases[0].day, "");
        assert_eq!(state.releases[0].repo, "");
        assert_eq!(state.releases[0].status, "");

        assert_eq!(state.dev_servers.len(), 1);
        assert_eq!(state.dev_servers[0].port, 0);
        assert!(!state.dev_servers[0].alive);

        assert!(!state.meta.release_hold);
        assert_eq!(state.meta.next_release_at, "");
        assert_eq!(state.meta.version.current, "");
    }

    #[test]
    fn reviews_events_and_nested_items_deserialize_null_and_omitted_fields() {
        let reviews_resp: ReviewsResponse = serde_json::from_value(json!({
            "reviews": [
                {
                    "id": null,
                    "pr_url": null,
                    "verdict": null,
                    "summary": null,
                    "body": null,
                    "created_at": null
                },
                {}
            ]
        }))
        .expect("ReviewsResponse should deserialize with nulls and omitted fields");
        assert_eq!(reviews_resp.reviews.len(), 2);
        assert_eq!(reviews_resp.reviews[0], Review::default());
        assert_eq!(reviews_resp.reviews[1], Review::default());

        let events_resp: EventsResponse = serde_json::from_value(json!({
            "events": [
                {
                    "id": null,
                    "ts": null,
                    "kind": null,
                    "message": null
                },
                {}
            ]
        }))
        .expect("EventsResponse should deserialize with nulls and omitted fields");
        assert_eq!(events_resp.events.len(), 2);
        assert_eq!(events_resp.events[0], EventRow::default());
        assert_eq!(events_resp.events[1], EventRow::default());

        let diff_item: DiffItem = serde_json::from_value(json!({
            "kind": null,
            "sha": null,
            "date": null,
            "author": null
        }))
        .expect("DiffItem should deserialize with nulls");
        assert_eq!(diff_item, DiffItem::default());

        let rel_pr: ReleasePrSummary = serde_json::from_value(json!({
            "url": null,
            "number": null,
            "key": null,
            "title": null
        }))
        .expect("ReleasePrSummary should deserialize with nulls");
        assert_eq!(rel_pr, ReleasePrSummary::default());

        let empty_state: DashboardState = serde_json::from_value(json!({
            "meta": null,
            "tickets": null,
            "runs": null,
            "prs": null
        }))
        .expect("DashboardState should deserialize with top-level nulls");
        assert!(empty_state.tickets.is_empty());
        assert!(empty_state.runs.is_empty());
        assert!(empty_state.prs.is_empty());
    }
}
