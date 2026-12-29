use crate::board::StageTone;
use crate::settings::AgentModel;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::f64::consts::{FRAC_PI_2, TAU};
use std::fmt;
use std::str::FromStr;

pub const DEFAULT_MODEL_EVAL_DAYS: u32 = 30;
pub const MAX_MODEL_EVAL_DAYS: u32 = 3650;
pub const MODEL_EVAL_LOW_SAMPLE_THRESHOLD: i64 = 15;

/// Fixed 5-axis radar specification emitted by golden-set benchmark aggregation.
pub const MODEL_EVAL_BENCH_RADAR_AXES: &[(&str, &str)] = &[
    ("accuracy", "정확도"),
    ("recall", "Recall"),
    ("specificity", "특이도"),
    ("format", "형식 준수"),
    ("efficiency", "효율"),
];

// ------------------------------------------------------------ Shared Enums

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ModelEvalRole {
    #[default]
    Work,
    Review,
}

impl ModelEvalRole {
    pub const ALL: [Self; 2] = [Self::Work, Self::Review];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Work => "work",
            Self::Review => "review",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "work" => Some(Self::Work),
            "review" => Some(Self::Review),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Work => "작업",
            Self::Review => "리뷰",
        }
    }
}

impl fmt::Display for ModelEvalRole {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for ModelEvalRole {
    type Err = ();

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s).ok_or(())
    }
}

/// Time window accepted by `GET /api/model-eval/live?days=<n|all>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ModelEvalDays {
    Days(u32),
    All,
}

impl Default for ModelEvalDays {
    fn default() -> Self {
        Self::Days(DEFAULT_MODEL_EVAL_DAYS)
    }
}

impl ModelEvalDays {
    pub const PRESETS: [Self; 4] = [Self::Days(7), Self::Days(30), Self::Days(90), Self::All];

    pub fn as_query_param(self) -> String {
        match self {
            Self::Days(n) => n.to_string(),
            Self::All => "all".to_string(),
        }
    }

    pub fn label(self) -> String {
        match self {
            Self::Days(n) => format!("{n}일"),
            Self::All => "전체".to_string(),
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        let trimmed = raw.trim().to_ascii_lowercase();
        if trimmed == "all" {
            return Some(Self::All);
        }
        let n = trimmed.parse::<u32>().ok()?;
        if (1..=MAX_MODEL_EVAL_DAYS).contains(&n) {
            Some(Self::Days(n))
        } else {
            None
        }
    }
}

impl fmt::Display for ModelEvalDays {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.as_query_param())
    }
}

impl FromStr for ModelEvalDays {
    type Err = ();

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s).ok_or(())
    }
}

impl Serialize for ModelEvalDays {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Days(n) => serializer.serialize_u32(*n),
            Self::All => serializer.serialize_str("all"),
        }
    }
}

impl<'de> Deserialize<'de> for ModelEvalDays {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;

        impl serde::de::Visitor<'_> for Visitor {
            type Value = ModelEvalDays;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "a positive integer (1..={MAX_MODEL_EVAL_DAYS}) or \"all\"")
            }

            fn visit_u64<E: serde::de::Error>(self, v: u64) -> Result<Self::Value, E> {
                if v >= 1 && v <= u64::from(MAX_MODEL_EVAL_DAYS) {
                    Ok(ModelEvalDays::Days(v as u32))
                } else {
                    Err(E::custom(format!("days out of range: {v}")))
                }
            }

            fn visit_i64<E: serde::de::Error>(self, v: i64) -> Result<Self::Value, E> {
                if v >= 1 && v <= i64::from(MAX_MODEL_EVAL_DAYS) {
                    Ok(ModelEvalDays::Days(v as u32))
                } else {
                    Err(E::custom(format!("days out of range: {v}")))
                }
            }

            fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Self::Value, E> {
                ModelEvalDays::parse(v)
                    .ok_or_else(|| E::custom(format!("invalid days value: {v}")))
            }
        }

        deserializer.deserialize_any(Visitor)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ModelEvalRunStatus {
    Running,
    Done,
    Stopped,
    Failed,
    #[default]
    #[serde(other)]
    Unknown,
}

impl ModelEvalRunStatus {
    pub const KNOWN: [Self; 4] = [Self::Running, Self::Done, Self::Stopped, Self::Failed];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Done => "done",
            Self::Stopped => "stopped",
            Self::Failed => "failed",
            Self::Unknown => "unknown",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "running" => Some(Self::Running),
            "done" => Some(Self::Done),
            "stopped" => Some(Self::Stopped),
            "failed" => Some(Self::Failed),
            "unknown" => Some(Self::Unknown),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Running => "실행 중",
            Self::Done => "완료",
            Self::Stopped => "중지됨",
            Self::Failed => "실패",
            Self::Unknown => "알 수 없음",
        }
    }

    pub const fn tone(self) -> StageTone {
        match self {
            Self::Running => StageTone::Info,
            Self::Done => StageTone::Success,
            Self::Stopped => StageTone::Warning,
            Self::Failed => StageTone::Danger,
            Self::Unknown => StageTone::Neutral,
        }
    }

    pub const fn is_running(self) -> bool {
        matches!(self, Self::Running)
    }

    pub const fn is_terminal(self) -> bool {
        matches!(self, Self::Done | Self::Stopped | Self::Failed)
    }
}

impl fmt::Display for ModelEvalRunStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for ModelEvalRunStatus {
    type Err = ();

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s).ok_or(())
    }
}

// ------------------------------------------------------------ Live Scorecard Models

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ModelEvalLiveWindow {
    pub start: Option<String>,
    pub end: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ModelEvalAxis {
    pub key: String,
    pub label: String,
    pub weight: f64,
    pub direction: String,
    pub metric: String,
    pub method: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ModelEvalLiveCounts {
    // Work role sample denominators
    pub reviewed_tickets: Option<i64>,
    pub rework_tickets: Option<i64>,
    pub ci_heads: Option<i64>,
    pub reviewed_prs: Option<i64>,
    pub token_tickets: Option<i64>,
    pub duration_tickets: Option<i64>,
    // Review role sample denominators
    pub changes_reviews: Option<i64>,
    pub approve_reviews: Option<i64>,
    pub token_reviews: Option<i64>,
    pub duration_reviews: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ModelEvalLiveEntry {
    pub key: String,
    pub label: String,
    pub tool: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub ultracode: Option<bool>,
    pub n: i64,
    pub low_sample: bool,
    pub score: Option<f64>,
    pub radar: BTreeMap<String, Option<f64>>,
    // Work metrics
    pub first_pass_rate: Option<f64>,
    pub avg_rework: Option<f64>,
    pub intervention_rate: Option<f64>,
    pub ci_pass_rate: Option<f64>,
    pub findings_per_pr: Option<f64>,
    // Review metrics
    pub override_rate: Option<f64>,
    pub miss_rate: Option<f64>,
    pub findings_per_review: Option<f64>,
    // Shared metrics
    pub new_tokens_mean: Option<f64>,
    pub duration_s_mean: Option<f64>,
    pub counts: ModelEvalLiveCounts,
}

impl ModelEvalLiveEntry {
    pub fn display_label(&self) -> String {
        if !self.label.trim().is_empty() {
            return self.label.clone();
        }
        format_candidate_label(
            self.tool.as_deref().unwrap_or("unknown"),
            self.model.as_deref().unwrap_or(""),
            self.effort.as_deref().unwrap_or(""),
            self.ultracode.unwrap_or(false),
        )
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ModelEvalUnattributedBucket {
    pub count: i64,
    pub new_tokens: f64,
    pub duration_s: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ModelEvalUnattributedSummary {
    pub shared: ModelEvalUnattributedBucket,
    pub integration: ModelEvalUnattributedBucket,
    pub unknown: ModelEvalUnattributedBucket,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ModelEvalLiveResponse {
    pub role: ModelEvalRole,
    pub days: ModelEvalDays,
    pub window: ModelEvalLiveWindow,
    pub low_sample_threshold: i64,
    pub formula: String,
    pub axes: Vec<ModelEvalAxis>,
    pub models: Vec<ModelEvalLiveEntry>,
    pub unattributed: Option<ModelEvalUnattributedSummary>,
}

// ------------------------------------------------------------ Benchmark Models

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ModelEvalSuiteCaseSummary {
    pub id: String,
    pub prompt: String,
    pub description: String,
    pub expected_verdict: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ModelEvalSuite {
    pub id: String,
    pub label: String,
    pub description: String,
    pub case_count: usize,
    pub verdict_counts: BTreeMap<String, usize>,
    pub cases: Vec<ModelEvalSuiteCaseSummary>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ModelEvalCandidateCatalog {
    pub tools: Vec<String>,
    pub available: HashMap<String, bool>,
    pub models: HashMap<String, Vec<AgentModel>>,
    pub efforts: HashMap<String, Vec<String>>,
    pub agy_neon_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ModelEvalSuitesResponse {
    pub suites: Vec<ModelEvalSuite>,
    pub total_cases: usize,
    pub candidates: ModelEvalCandidateCatalog,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ModelEvalCandidate {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub key: String,
    pub tool: String,
    pub model: String,
    pub effort: String,
    pub ultracode: bool,
}

impl ModelEvalCandidate {
    pub fn new(tool: &str, model: &str, effort: &str, ultracode: bool) -> Self {
        let norm_tool = tool.trim().to_ascii_lowercase();
        let norm_model = model.trim().to_string();
        let norm_effort = effort.trim().to_ascii_lowercase();
        let norm_ultra = ultracode && norm_tool == "claude";
        let key = candidate_key(&norm_tool, &norm_model, &norm_effort, norm_ultra);
        Self {
            key,
            tool: norm_tool,
            model: norm_model,
            effort: norm_effort,
            ultracode: norm_ultra,
        }
    }

    pub fn display_label(&self) -> String {
        format_candidate_label(&self.tool, &self.model, &self.effort, self.ultracode)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ModelEvalRunCandidateSummary {
    pub key: String,
    pub tool: String,
    pub model: String,
    pub effort: String,
    pub ultracode: bool,
    pub score: Option<f64>,
    pub accuracy: Option<f64>,
    pub completed_cases: usize,
}

impl ModelEvalRunCandidateSummary {
    pub fn display_label(&self) -> String {
        format_candidate_label(&self.tool, &self.model, &self.effort, self.ultracode)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ModelEvalRunSummary {
    pub id: i64,
    pub status: ModelEvalRunStatus,
    pub suites: Vec<String>,
    pub candidates: Vec<ModelEvalCandidate>,
    pub total_tasks: usize,
    pub completed_tasks: usize,
    pub started_at: String,
    pub finished_at: Option<String>,
    pub error: Option<String>,
    pub pid: Option<i64>,
    pub created_by: Option<String>,
    pub best_score: Option<f64>,
    pub candidate_summaries: Vec<ModelEvalRunCandidateSummary>,
}

impl ModelEvalRunSummary {
    pub fn progress_ratio(&self) -> f64 {
        if self.total_tasks == 0 {
            return 0.0;
        }
        (self.completed_tasks as f64 / self.total_tasks as f64).clamp(0.0, 1.0)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ModelEvalRunsResponse {
    pub runs: Vec<ModelEvalRunSummary>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ModelEvalBenchModelScore {
    pub key: String,
    pub tool: String,
    pub model: String,
    pub effort: String,
    pub ultracode: bool,
    pub completed_cases: usize,
    pub passed_cases: usize,
    pub error_cases: usize,
    pub score: Option<f64>,
    pub accuracy: Option<f64>,
    pub recall: Option<f64>,
    pub fp_rate: Option<f64>,
    pub format_ok_rate: Option<f64>,
    pub avg_tokens: Option<f64>,
    pub total_tokens: Option<i64>,
    pub avg_input_tokens: Option<f64>,
    pub avg_cache_read_tokens: Option<f64>,
    pub avg_cache_write_tokens: Option<f64>,
    pub avg_output_tokens: Option<f64>,
    pub avg_duration_s: Option<f64>,
    pub radar: BTreeMap<String, f64>,
}

impl ModelEvalBenchModelScore {
    pub fn display_label(&self) -> String {
        format_candidate_label(&self.tool, &self.model, &self.effort, self.ultracode)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ModelEvalCaseResult {
    pub passed: bool,
    pub verdict: Option<String>,
    pub failures: Vec<String>,
    pub findings_count: usize,
    pub output_text: String,
    pub format_ok: bool,
    pub new_tokens: Option<i64>,
    pub input_tokens: Option<i64>,
    pub cache_read_tokens: Option<i64>,
    pub cache_write_tokens: Option<i64>,
    pub output_tokens: Option<i64>,
    pub duration_s: Option<f64>,
    pub error: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ModelEvalCaseRow {
    pub case_id: String,
    pub suite: String,
    pub description: String,
    pub expected_verdict: Option<String>,
    pub results: BTreeMap<String, ModelEvalCaseResult>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ModelEvalResultRow {
    pub id: i64,
    pub run_id: i64,
    pub candidate_key: String,
    pub tool: String,
    pub model: String,
    pub effort: String,
    pub ultracode: bool,
    pub case_id: String,
    pub suite: String,
    pub passed: bool,
    pub verdict: Option<String>,
    pub expected_verdict: Option<String>,
    pub failures: Vec<String>,
    pub findings_count: usize,
    pub output_text: String,
    pub input_tokens: Option<i64>,
    pub cache_read_tokens: Option<i64>,
    pub cache_write_tokens: Option<i64>,
    pub output_tokens: Option<i64>,
    pub new_tokens: Option<i64>,
    pub duration_s: Option<f64>,
    pub error: Option<String>,
    pub format_ok: bool,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ModelEvalRunDetail {
    pub run: ModelEvalRunSummary,
    pub summary: Vec<ModelEvalBenchModelScore>,
    pub cases: Vec<ModelEvalCaseRow>,
    pub results: Vec<ModelEvalResultRow>,
}

// ------------------------------------------------------------ Run Control Requests/Responses

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ModelEvalStartRequest {
    pub suites: Vec<String>,
    pub candidates: Vec<ModelEvalCandidate>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ModelEvalStartResponse {
    pub ok: bool,
    pub run: ModelEvalRunSummary,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelEvalStopRequest {
    pub id: i64,
}

pub type ModelEvalStopResponse = ModelEvalStartResponse;

// ------------------------------------------------------------ Canonical Keys & Formatting

/// Build the canonical candidate key matching `ticket_pilot/model_eval.py::candidate_key`.
pub fn candidate_key(tool: &str, model: &str, effort: &str, ultracode: bool) -> String {
    let t = tool.trim().to_ascii_lowercase();
    let m = model.trim();
    let e = effort.trim().to_ascii_lowercase();
    let mut parts = vec![
        t.as_str(),
        if m.is_empty() { "default" } else { m },
        if e.is_empty() { "default" } else { e.as_str() },
    ];
    if ultracode && t == "claude" {
        parts.push("ultracode");
    }
    parts.join(":")
}

pub fn format_candidate_label(tool: &str, model: &str, effort: &str, ultracode: bool) -> String {
    let head = if tool.trim().is_empty() {
        "unknown"
    } else {
        tool.trim()
    };
    let detail_parts: Vec<&str> = [model.trim(), effort.trim()]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect();
    let mut parts = vec![head.to_string()];
    if detail_parts.is_empty() {
        parts.push("(default)".to_string());
    } else {
        parts.push(detail_parts.join("/"));
    }
    if ultracode {
        parts.push("ultracode".to_string());
    }
    parts.join(" ")
}

pub fn format_eval_percent(rate: Option<f64>) -> String {
    match rate.filter(|v| v.is_finite()) {
        Some(v) => {
            let pct = v * 100.0;
            let normalized = if pct.abs() < 0.05 { 0.0 } else { pct };
            format!("{normalized:.1}%")
        }
        None => "—".to_string(),
    }
}

pub fn format_eval_score(score: Option<f64>) -> String {
    match score.filter(|v| v.is_finite()) {
        Some(v) => {
            let normalized = if v.abs() < 0.05 { 0.0 } else { v };
            format!("{normalized:.1}")
        }
        None => "—".to_string(),
    }
}

pub fn format_eval_tokens(tokens: Option<f64>) -> String {
    match tokens.filter(|v| v.is_finite() && *v >= 0.0) {
        Some(v) if v >= 999_950.0 => format!("{:.1}M", v / 1_000_000.0),
        Some(v) if v >= 999.5 => format!("{:.1}k", v / 1_000.0),
        Some(v) => format!("{v:.0}"),
        None => "—".to_string(),
    }
}

pub fn format_eval_duration(seconds: Option<f64>) -> String {
    match seconds.filter(|v| v.is_finite() && *v >= 0.0) {
        Some(v) if v >= 59.95 => {
            let total = v.round() as u64;
            format!("{}m {:02}s", total / 60, total % 60)
        }
        Some(v) => format!("{v:.1}s"),
        None => "—".to_string(),
    }
}

// ------------------------------------------------------------ Filtering, Sorting & Best Index

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ModelEvalSortDir {
    Asc,
    #[default]
    Desc,
}

impl ModelEvalSortDir {
    pub const fn toggled(self) -> Self {
        match self {
            Self::Asc => Self::Desc,
            Self::Desc => Self::Asc,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ModelEvalLiveSortKey {
    #[default]
    Score,
    SampleCount,
    FirstPassRate,
    AvgRework,
    InterventionRate,
    CiPassRate,
    FindingsPerPr,
    OverrideRate,
    MissRate,
    FindingsPerReview,
    NewTokensMean,
    DurationSMean,
}

impl ModelEvalLiveSortKey {
    pub const fn default_dir(self) -> ModelEvalSortDir {
        match self {
            Self::AvgRework
            | Self::InterventionRate
            | Self::FindingsPerPr
            | Self::OverrideRate
            | Self::MissRate
            | Self::NewTokensMean
            | Self::DurationSMean => ModelEvalSortDir::Asc,
            Self::Score
            | Self::SampleCount
            | Self::FirstPassRate
            | Self::CiPassRate
            | Self::FindingsPerReview => ModelEvalSortDir::Desc,
        }
    }

    pub fn value_of(self, entry: &ModelEvalLiveEntry) -> Option<f64> {
        match self {
            Self::Score => entry.score,
            Self::SampleCount => Some(entry.n as f64),
            Self::FirstPassRate => entry.first_pass_rate,
            Self::AvgRework => entry.avg_rework,
            Self::InterventionRate => entry.intervention_rate,
            Self::CiPassRate => entry.ci_pass_rate,
            Self::FindingsPerPr => entry.findings_per_pr,
            Self::OverrideRate => entry.override_rate,
            Self::MissRate => entry.miss_rate,
            Self::FindingsPerReview => entry.findings_per_review,
            Self::NewTokensMean => entry.new_tokens_mean,
            Self::DurationSMean => entry.duration_s_mean,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ModelEvalBenchSortKey {
    #[default]
    Score,
    Accuracy,
    Recall,
    FpRate,
    FormatOkRate,
    AvgTokens,
    AvgDurationS,
    CompletedCases,
}

impl ModelEvalBenchSortKey {
    pub const fn default_dir(self) -> ModelEvalSortDir {
        match self {
            Self::FpRate | Self::AvgTokens | Self::AvgDurationS => ModelEvalSortDir::Asc,
            Self::Score
            | Self::Accuracy
            | Self::Recall
            | Self::FormatOkRate
            | Self::CompletedCases => ModelEvalSortDir::Desc,
        }
    }

    pub fn value_of(self, entry: &ModelEvalBenchModelScore) -> Option<f64> {
        match self {
            Self::Score => entry.score,
            Self::Accuracy => entry.accuracy,
            Self::Recall => entry.recall,
            Self::FpRate => entry.fp_rate,
            Self::FormatOkRate => entry.format_ok_rate,
            Self::AvgTokens => entry.avg_tokens,
            Self::AvgDurationS => entry.avg_duration_s,
            Self::CompletedCases => Some(entry.completed_cases as f64),
        }
    }
}

fn cmp_opt_f64(a: Option<f64>, b: Option<f64>, dir: ModelEvalSortDir) -> std::cmp::Ordering {
    let a = a.filter(|v| v.is_finite());
    let b = b.filter(|v| v.is_finite());
    match (a, b) {
        (Some(x), Some(y)) => {
            let ord = x.total_cmp(&y);
            match dir {
                ModelEvalSortDir::Asc => ord,
                ModelEvalSortDir::Desc => ord.reverse(),
            }
        }
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => std::cmp::Ordering::Equal,
    }
}

/// Filter items by selected model keys. When `selected_keys` is empty, all items are returned.
pub fn filter_by_selected_keys<'a, T, F>(
    items: &'a [T],
    selected_keys: &HashSet<String>,
    key_fn: F,
) -> Vec<&'a T>
where
    F: Fn(&T) -> &str,
{
    if selected_keys.is_empty() {
        return items.iter().collect();
    }
    items
        .iter()
        .filter(|item| selected_keys.contains(key_fn(item)))
        .collect()
}

pub fn filter_and_sort_live_entries<'a>(
    entries: &'a [ModelEvalLiveEntry],
    selected_keys: &HashSet<String>,
    sort_key: ModelEvalLiveSortKey,
    dir: ModelEvalSortDir,
) -> Vec<&'a ModelEvalLiveEntry> {
    let mut out = filter_by_selected_keys(entries, selected_keys, |e| e.key.as_str());
    out.sort_by(|a, b| {
        cmp_opt_f64(sort_key.value_of(a), sort_key.value_of(b), dir)
            .then_with(|| b.n.cmp(&a.n))
            .then_with(|| a.key.cmp(&b.key))
    });
    out
}

pub fn filter_and_sort_bench_scores<'a>(
    scores: &'a [ModelEvalBenchModelScore],
    selected_keys: &HashSet<String>,
    sort_key: ModelEvalBenchSortKey,
    dir: ModelEvalSortDir,
) -> Vec<&'a ModelEvalBenchModelScore> {
    let mut out = filter_by_selected_keys(scores, selected_keys, |s| s.key.as_str());
    out.sort_by(|a, b| {
        cmp_opt_f64(sort_key.value_of(a), sort_key.value_of(b), dir)
            .then_with(|| b.completed_cases.cmp(&a.completed_cases))
            .then_with(|| a.key.cmp(&b.key))
    });
    out
}

/// Return the index of the best finite metric value (highest when `higher_is_better`, else lowest).
/// Returns `None` if no finite value exists. Ties resolve to the earliest index.
pub fn best_metric_index(values: &[Option<f64>], higher_is_better: bool) -> Option<usize> {
    let mut best: Option<(usize, f64)> = None;
    for (idx, raw) in values.iter().enumerate() {
        let Some(val) = raw.filter(|v| v.is_finite()) else {
            continue;
        };
        let is_better = match best {
            None => true,
            Some((_, cur)) => {
                if higher_is_better {
                    val > cur
                } else {
                    val < cur
                }
            }
        };
        if is_better {
            best = Some((idx, val));
        }
    }
    best.map(|(idx, _)| idx)
}

/// Pick up to `max_count` default keys from ordered model keys.
pub fn default_selected_model_keys(keys: &[String], max_count: usize) -> Vec<String> {
    keys.iter().take(max_count).cloned().collect()
}

/// Toggle a key in a multi-selection set (returns whether the key is now selected).
pub fn toggle_selected_model_key(selected: &mut HashSet<String>, key: &str) -> bool {
    if selected.remove(key) {
        false
    } else {
        selected.insert(key.to_string());
        true
    }
}

// ------------------------------------------------------------ Chart Normalization Helpers

/// 2D point in normalized radar space (`[-1.0, 1.0]` around origin, 0 rad = east, top = `-PI/2`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RadarPoint {
    pub x: f64,
    pub y: f64,
}

impl RadarPoint {
    pub fn to_canvas(self, cx: f64, cy: f64, radius: f64) -> Self {
        Self {
            x: cx + self.x * radius,
            y: cy + self.y * radius,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct RadarPolygon {
    pub key: String,
    pub label: String,
    pub axis_values: Vec<Option<f64>>,
    pub points: Vec<Option<RadarPoint>>,
}

/// Unit-circle endpoints for `axis_count` equally spaced radar axes starting at 12 o'clock.
pub fn radar_axis_endpoints(axis_count: usize) -> Vec<RadarPoint> {
    if axis_count == 0 {
        return Vec::new();
    }
    (0..axis_count)
        .map(|i| {
            let angle = -FRAC_PI_2 + TAU * (i as f64 / axis_count as f64);
            RadarPoint {
                x: angle.cos(),
                y: angle.sin(),
            }
        })
        .collect()
}

/// Normalize 0..=100 axis scores into a radar polygon centered at `(0, 0)` with max radius `1.0`.
pub fn normalize_radar_polygon<F>(
    key: impl Into<String>,
    label: impl Into<String>,
    axis_keys: &[&str],
    value_for: F,
) -> RadarPolygon
where
    F: Fn(&str) -> Option<f64>,
{
    let endpoints = radar_axis_endpoints(axis_keys.len());
    let mut axis_values = Vec::with_capacity(axis_keys.len());
    let mut points = Vec::with_capacity(axis_keys.len());
    for (axis_key, endpoint) in axis_keys.iter().zip(endpoints) {
        let raw = value_for(axis_key).filter(|v| v.is_finite());
        axis_values.push(raw);
        let pt = raw.map(|v| {
            let r = (v / 100.0).clamp(0.0, 1.0);
            RadarPoint {
                x: endpoint.x * r,
                y: endpoint.y * r,
            }
        });
        points.push(pt);
    }
    RadarPolygon {
        key: key.into(),
        label: label.into(),
        axis_values,
        points,
    }
}

pub fn live_entry_radar_polygon(entry: &ModelEvalLiveEntry, axes: &[ModelEvalAxis]) -> RadarPolygon {
    let axis_keys: Vec<&str> = axes.iter().map(|a| a.key.as_str()).collect();
    normalize_radar_polygon(entry.key.clone(), entry.display_label(), &axis_keys, |k| {
        entry.radar.get(k).copied().flatten()
    })
}

pub fn bench_score_radar_polygon(score: &ModelEvalBenchModelScore) -> RadarPolygon {
    let axis_keys: Vec<&str> = MODEL_EVAL_BENCH_RADAR_AXES.iter().map(|(k, _)| *k).collect();
    normalize_radar_polygon(score.key.clone(), score.display_label(), &axis_keys, |k| {
        score.radar.get(k).copied()
    })
}

#[derive(Debug, Clone, PartialEq)]
pub struct ScatterInput {
    pub key: String,
    pub label: String,
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub n: Option<i64>,
    pub low_sample: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ScatterPoint {
    pub key: String,
    pub label: String,
    pub raw_x: f64,
    pub raw_y: f64,
    /// Normalized in `0.0..=1.0` (`0.0` = min_x, `1.0` = max_x, `0.5` if span is zero).
    pub norm_x: f64,
    /// Normalized in `0.0..=1.0` (`0.0` = min_y, `1.0` = max_y, `0.5` if span is zero).
    pub norm_y: f64,
    pub n: Option<i64>,
    pub low_sample: bool,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct ScatterPlotData {
    pub points: Vec<ScatterPoint>,
    pub min_x: f64,
    pub max_x: f64,
    pub min_y: f64,
    pub max_y: f64,
}

/// Normalize scatter coordinates into `[0.0, 1.0] x [0.0, 1.0]`, skipping missing/non-finite entries.
pub fn normalize_scatter_points(inputs: &[ScatterInput]) -> ScatterPlotData {
    let valid: Vec<(&ScatterInput, f64, f64)> = inputs
        .iter()
        .filter_map(|item| {
            let x = item.x.filter(|v| v.is_finite())?;
            let y = item.y.filter(|v| v.is_finite())?;
            Some((item, x, y))
        })
        .collect();
    if valid.is_empty() {
        return ScatterPlotData::default();
    }

    let mut min_x = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for &(_, x, y) in &valid {
        min_x = min_x.min(x);
        max_x = max_x.max(x);
        min_y = min_y.min(y);
        max_y = max_y.max(y);
    }
    let span_x = max_x - min_x;
    let span_y = max_y - min_y;

    let points = valid
        .into_iter()
        .map(|(item, raw_x, raw_y)| {
            let norm_x = if span_x > 0.0 {
                ((raw_x - min_x) / span_x).clamp(0.0, 1.0)
            } else {
                0.5
            };
            let norm_y = if span_y > 0.0 {
                ((raw_y - min_y) / span_y).clamp(0.0, 1.0)
            } else {
                0.5
            };
            ScatterPoint {
                key: item.key.clone(),
                label: item.label.clone(),
                raw_x,
                raw_y,
                norm_x,
                norm_y,
                n: item.n,
                low_sample: item.low_sample,
            }
        })
        .collect();

    ScatterPlotData {
        points,
        min_x,
        max_x,
        min_y,
        max_y,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct BarInput {
    pub key: String,
    pub label: String,
    pub value: Option<f64>,
    pub low_sample: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BarDatum {
    pub key: String,
    pub label: String,
    pub value: Option<f64>,
    /// Fill fraction in `0.0..=1.0`.
    pub ratio: f64,
    pub is_best: bool,
    pub low_sample: bool,
}

/// Normalize bar chart entries to `0.0..=1.0` fill ratios and flag the winning entry.
pub fn normalize_bars(
    inputs: &[BarInput],
    fixed_max: Option<f64>,
    higher_is_better: bool,
) -> Vec<BarDatum> {
    let values: Vec<Option<f64>> = inputs.iter().map(|i| i.value).collect();
    let best_idx = best_metric_index(&values, higher_is_better);
    let max_val = match fixed_max.filter(|m| m.is_finite() && *m > 0.0) {
        Some(m) => m,
        None => inputs
            .iter()
            .filter_map(|i| i.value.filter(|v| v.is_finite() && *v > 0.0))
            .fold(0.0_f64, f64::max),
    };

    inputs
        .iter()
        .enumerate()
        .map(|(idx, item)| {
            let clean = item.value.filter(|v| v.is_finite());
            let ratio = match clean {
                Some(v) if max_val > 0.0 => (v / max_val).clamp(0.0, 1.0),
                _ => 0.0,
            };
            BarDatum {
                key: item.key.clone(),
                label: item.label.clone(),
                value: clean,
                ratio,
                is_best: best_idx == Some(idx),
                low_sample: item.low_sample,
            }
        })
        .collect()
}
