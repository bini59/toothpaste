use crate::board::StageTone;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum GardenMode {
    #[default]
    Propose,
    AutoTicket,
}

impl GardenMode {
    pub const ALL: [Self; 2] = [Self::Propose, Self::AutoTicket];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Propose => "propose",
            Self::AutoTicket => "auto_ticket",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Propose => "제안 승인 후 발행",
            Self::AutoTicket => "자동 티켓 발행",
        }
    }

    pub const fn tone(self) -> StageTone {
        match self {
            Self::Propose => StageTone::Info,
            Self::AutoTicket => StageTone::Success,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum GardenInterval {
    Daily,
    #[default]
    Weekly,
    Biweekly,
    Monthly,
}

impl GardenInterval {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Daily => "매일",
            Self::Weekly => "매주",
            Self::Biweekly => "격주",
            Self::Monthly => "매월",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct GardenGlobalConf {
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RepoGardenConf {
    pub enabled: bool,
    pub mode: GardenMode,
    pub interval: GardenInterval,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_prs: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_occurrences: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_merged_prs: Option<Value>,
    pub scope: Vec<String>,
    pub prose_audit: bool,
}

impl Default for RepoGardenConf {
    fn default() -> Self {
        Self {
            enabled: false,
            mode: GardenMode::Propose,
            interval: GardenInterval::Weekly,
            max_prs: Some(json!(1)),
            min_occurrences: Some(json!(2)),
            min_merged_prs: Some(json!(1)),
            scope: vec![
                "findings".to_string(),
                "checks".to_string(),
                "reverts".to_string(),
            ],
            prose_audit: false,
        }
    }
}

impl RepoGardenConf {
    pub fn max_prs_num(&self) -> i64 {
        value_to_i64(self.max_prs.as_ref()).unwrap_or(1)
    }

    pub fn min_occurrences_num(&self) -> i64 {
        value_to_i64(self.min_occurrences.as_ref()).unwrap_or(2)
    }

    pub fn min_merged_prs_num(&self) -> i64 {
        value_to_i64(self.min_merged_prs.as_ref()).unwrap_or(1)
    }
}

fn value_to_i64(val: Option<&Value>) -> Option<i64> {
    match val? {
        Value::Number(n) => n.as_i64(),
        Value::String(s) => s.trim().parse::<i64>().ok(),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum GardenerRunTrigger {
    #[default]
    Schedule,
    Manual,
}

impl GardenerRunTrigger {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Schedule => "정기",
            Self::Manual => "수동",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum GardenerRunStatus {
    Running,
    Proposed,
    Created,
    #[default]
    Noop,
    Skipped,
    Failed,
}

impl GardenerRunStatus {
    pub const ALL: [Self; 6] = [
        Self::Running,
        Self::Proposed,
        Self::Created,
        Self::Noop,
        Self::Skipped,
        Self::Failed,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Proposed => "proposed",
            Self::Created => "created",
            Self::Noop => "noop",
            Self::Skipped => "skipped",
            Self::Failed => "failed",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Running => "실행 중",
            Self::Proposed => "제안 생성",
            Self::Created => "티켓 발행",
            Self::Noop => "반복 실수 없음",
            Self::Skipped => "건너뜀",
            Self::Failed => "실패",
        }
    }

    pub const fn tone(self) -> StageTone {
        match self {
            Self::Running => StageTone::Info,
            Self::Proposed => StageTone::Warning,
            Self::Created => StageTone::Success,
            Self::Noop | Self::Skipped => StageTone::Neutral,
            Self::Failed => StageTone::Danger,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum GardenerProposalStatus {
    #[default]
    Pending,
    Approved,
    Dismissed,
}

impl GardenerProposalStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Approved => "approved",
            Self::Dismissed => "dismissed",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Pending => "승인 대기",
            Self::Approved => "티켓 발행됨",
            Self::Dismissed => "기각됨",
        }
    }

    pub const fn tone(self) -> StageTone {
        match self {
            Self::Pending => StageTone::Warning,
            Self::Approved => StageTone::Success,
            Self::Dismissed => StageTone::Neutral,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ReviewFindingStatus {
    #[default]
    Open,
    Encoded,
    Wontfix,
}

impl ReviewFindingStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Encoded => "encoded",
            Self::Wontfix => "wontfix",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Open => "열림",
            Self::Encoded => "강제됨",
            Self::Wontfix => "무시",
        }
    }

    pub const fn tone(self) -> StageTone {
        match self {
            Self::Open => StageTone::Warning,
            Self::Encoded => StageTone::Success,
            Self::Wontfix => StageTone::Neutral,
        }
    }
}

pub const FINDING_CATEGORIES: &[(&str, &str)] = &[
    ("type-safety", "타입 안전성"),
    ("dead-code", "불필요 코드"),
    ("test-missing", "테스트 누락"),
    ("boundary", "경계/검증"),
    ("naming", "네이밍"),
    ("comment", "주석"),
    ("security", "보안"),
    ("other", "기타"),
];

pub fn finding_category_label(category: &str) -> &str {
    FINDING_CATEGORIES
        .iter()
        .find(|(k, _)| *k == category)
        .map(|(_, v)| *v)
        .unwrap_or(category)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum GardenerRecurrenceStatus {
    #[default]
    Observing,
    NoRecurrence,
    Improved,
    Unchanged,
    Recurred,
}

impl GardenerRecurrenceStatus {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Observing => "관찰 중",
            Self::NoRecurrence => "재발 없음",
            Self::Improved => "개선됨",
            Self::Unchanged => "변화 없음",
            Self::Recurred => "재발 증가",
        }
    }

    pub const fn tone(self) -> StageTone {
        match self {
            Self::Observing => StageTone::Info,
            Self::NoRecurrence | Self::Improved => StageTone::Success,
            Self::Unchanged => StageTone::Warning,
            Self::Recurred => StageTone::Danger,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct GardenerRun {
    pub id: i64,
    pub repo: String,
    pub trigger: GardenerRunTrigger,
    pub status: GardenerRunStatus,
    pub summary: String,
    pub note: String,
    pub tickets: Vec<String>,
    pub proposal_ids: Vec<i64>,
    pub handle: Option<String>,
    pub log_path: Option<String>,
    pub error: Option<String>,
    pub started_at: String,
    pub finished_at: Option<String>,
    pub duration_s: Option<f64>,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct GardenerProposal {
    pub id: i64,
    pub run_id: Option<i64>,
    pub repo: String,
    pub title: String,
    pub body: String,
    pub category: String,
    pub path: String,
    pub symbol: String,
    pub pr_count: usize,
    pub finding_ids: Vec<i64>,
    pub evidence: Value,
    pub status: GardenerProposalStatus,
    pub ticket_key: Option<String>,
    pub ticket_gid: Option<String>,
    pub ticket_url: Option<String>,
    pub decided_at: Option<String>,
    pub decided_by: Option<String>,
    pub dismiss_reason: Option<String>,
    pub created_at: String,
}

fn null_to_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de> + Default,
{
    Option::<T>::deserialize(deserializer).map(Option::unwrap_or_default)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct GardenerOpenTicket {
    pub gid: String,
    #[serde(deserialize_with = "null_to_default")]
    pub key: String,
    #[serde(deserialize_with = "null_to_default")]
    pub name: String,
    pub url: Option<String>,
    pub stage: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct GardenerOpenPr {
    pub url: String,
    #[serde(deserialize_with = "null_to_default")]
    pub number: i64,
    pub title: Option<String>,
    pub ticket_gid: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct GardenerRepoStatus {
    pub repo: String,
    pub eligible: bool,
    pub reasons: Vec<String>,
    pub garden: RepoGardenConf,
    pub last_run_at: Option<String>,
    pub last_result: Option<GardenerRunStatus>,
    pub last_tickets: Vec<String>,
    pub last_run: Option<GardenerRun>,
    pub running_run: Option<GardenerRun>,
    pub merged_prs_since: usize,
    pub open_findings_count: usize,
    pub new_open_findings: usize,
    pub open_gardener_tickets: Vec<GardenerOpenTicket>,
    pub open_gardener_prs: Vec<GardenerOpenPr>,
    pub pending_proposals: Vec<GardenerProposal>,
    pub pending_proposals_count: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct GardenerRecurrenceTicket {
    pub proposal_id: Option<i64>,
    pub repo: String,
    pub title: String,
    pub category: String,
    pub path: String,
    pub symbol: String,
    pub ticket_key: Option<String>,
    pub ticket_gid: Option<String>,
    pub ticket_url: Option<String>,
    pub decided_at: Option<String>,
    pub completed_at: String,
    pub window_days: u32,
    pub observed_after_days: f64,
    pub before_findings: usize,
    pub after_findings: usize,
    pub before_prs: usize,
    pub after_prs: usize,
    pub before_reviewed_prs: usize,
    pub after_reviewed_prs: usize,
    pub before_rate: Option<f64>,
    pub after_rate: Option<f64>,
    pub rate_delta: Option<f64>,
    pub change_pct: Option<f64>,
    pub status: GardenerRecurrenceStatus,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct GardenerRecurrenceCategory {
    pub category: String,
    pub ticket_count: usize,
    pub before_findings: usize,
    pub after_findings: usize,
    pub before_prs: usize,
    pub after_prs: usize,
    pub change_pct: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct GardenerRecurrenceSummary {
    pub completed_tickets: usize,
    pub before_findings: usize,
    pub after_findings: usize,
    pub before_prs: usize,
    pub after_prs: usize,
    pub no_recurrence_count: usize,
    pub improved_count: usize,
    pub recurred_count: usize,
    pub change_pct: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct GardenerRecurrenceMetrics {
    pub window_days: u32,
    pub summary: GardenerRecurrenceSummary,
    pub categories: Vec<GardenerRecurrenceCategory>,
    pub tickets: Vec<GardenerRecurrenceTicket>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct GardenerOverviewResponse {
    pub global_enabled: bool,
    pub garden: GardenGlobalConf,
    pub eligible_count: usize,
    pub pending_proposals_count: usize,
    pub repos: Vec<GardenerRepoStatus>,
    pub proposals: Vec<GardenerProposal>,
    pub runs: Vec<GardenerRun>,
    pub recurrence: Option<GardenerRecurrenceMetrics>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct GardenerRunsResponse {
    pub runs: Vec<GardenerRun>,
    pub total: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct GardenerRunLogTail {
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
pub struct GardenerRunLogResponse {
    pub run: GardenerRun,
    pub log_tail: GardenerRunLogTail,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ReviewFinding {
    pub id: i64,
    pub review_id: i64,
    pub repo: String,
    pub pr_url: String,
    pub head_sha: String,
    pub category: String,
    pub path: String,
    pub symbol: String,
    pub summary: String,
    pub rule_candidate: String,
    pub status: ReviewFindingStatus,
    pub encoded_by: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ReviewFindingSummary {
    pub category: String,
    pub path: String,
    pub symbol: String,
    pub pr_urls: Vec<String>,
    pub pr_count: usize,
    pub finding_ids: Vec<i64>,
    pub finding_count: usize,
    pub summaries: Vec<String>,
    pub rule_candidates: Vec<String>,
    pub first_seen: String,
    pub last_seen: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct GardenerFindingsCounts {
    pub open: usize,
    pub encoded: usize,
    pub wontfix: usize,
    pub total: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct GardenerFindingsResponse {
    pub findings: Vec<ReviewFinding>,
    pub summary: Vec<ReviewFindingSummary>,
    pub counts: GardenerFindingsCounts,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct GardenerTicketRef {
    pub key: String,
    pub gid: String,
    #[serde(deserialize_with = "null_to_default")]
    pub url: String,
    pub source: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct GardenerRunTriggerResponse {
    pub ok: bool,
    pub run: GardenerRun,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct GardenerProposalApproveResponse {
    pub ok: bool,
    pub proposal: GardenerProposal,
    pub ticket: GardenerTicketRef,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct GardenerProposalDismissResponse {
    pub ok: bool,
    pub proposal: GardenerProposal,
    pub wontfix_finding_ids: Vec<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct GardenerFindingsUpdateResponse {
    pub ok: bool,
    pub findings: Vec<ReviewFinding>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct GardenerProseAuditResponse {
    pub ok: bool,
    pub repo: String,
    pub project_id: String,
    pub ticket: GardenerTicketRef,
}

// ------------------------------------------------------------ Helpers

pub fn format_gardener_target(path: &str, symbol: &str) -> String {
    let p = path.trim();
    let s = symbol.trim();
    match (!p.is_empty(), !s.is_empty()) {
        (true, true) => format!("{p} · {s}"),
        (true, false) => p.to_string(),
        (false, true) => s.to_string(),
        (false, false) => "-".to_string(),
    }
}

pub fn format_pr_label(pr_url: &str) -> String {
    if let Some((_, rest)) = pr_url.rsplit_once("/pull/") {
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        if !digits.is_empty() {
            return format!("#{digits}");
        }
    }
    pr_url.to_string()
}

pub fn format_recurrence_change(pct: Option<f64>) -> String {
    let Some(v) = pct else {
        return "-".to_string();
    };
    if !v.is_finite() {
        return "-".to_string();
    }
    let rounded = (v * 10.0).round() / 10.0;
    if rounded == 0.0 {
        return "0%".to_string();
    }
    if rounded > 0.0 {
        format!("+{rounded}%")
    } else {
        format!("{rounded}%")
    }
}

pub fn format_recurrence_rate(rate: Option<f64>) -> String {
    let Some(r) = rate else {
        return "-".to_string();
    };
    if !r.is_finite() {
        return "-".to_string();
    }
    format!("{}%", (r * 100.0).round() as i64)
}

pub fn format_observed_days(days: f64) -> String {
    if !days.is_finite() || days <= 0.0 {
        return "0일".to_string();
    }
    let rounded = (days * 10.0).round() / 10.0;
    if rounded.fract().abs() < f64::EPSILON {
        format!("{}일", rounded as i64)
    } else {
        format!("{rounded:.1}일")
    }
}

fn pct_change(before: usize, after: usize) -> Option<f64> {
    if before == 0 {
        return None;
    }
    let delta = after as f64 - before as f64;
    Some(((delta / before as f64) * 1000.0).round() / 10.0)
}

pub fn summarize_recurrence(
    tickets: Vec<GardenerRecurrenceTicket>,
    window_days: u32,
) -> GardenerRecurrenceMetrics {
    let mut cat_map: BTreeMap<String, GardenerRecurrenceCategory> = BTreeMap::new();
    let mut before_findings = 0usize;
    let mut after_findings = 0usize;
    let mut before_prs = 0usize;
    let mut after_prs = 0usize;
    let mut no_recurrence_count = 0usize;
    let mut improved_count = 0usize;
    let mut recurred_count = 0usize;

    for t in &tickets {
        before_findings += t.before_findings;
        after_findings += t.after_findings;
        before_prs += t.before_prs;
        after_prs += t.after_prs;
        if t.status == GardenerRecurrenceStatus::NoRecurrence {
            no_recurrence_count += 1;
        }
        if matches!(
            t.status,
            GardenerRecurrenceStatus::NoRecurrence | GardenerRecurrenceStatus::Improved
        ) {
            improved_count += 1;
        }
        if t.after_findings > 0 {
            recurred_count += 1;
        }

        let entry = cat_map
            .entry(t.category.clone())
            .or_insert_with(|| GardenerRecurrenceCategory {
                category: t.category.clone(),
                ..Default::default()
            });
        entry.ticket_count += 1;
        entry.before_findings += t.before_findings;
        entry.after_findings += t.after_findings;
        entry.before_prs += t.before_prs;
        entry.after_prs += t.after_prs;
    }

    let mut categories: Vec<GardenerRecurrenceCategory> = cat_map
        .into_values()
        .map(|mut c| {
            c.change_pct = pct_change(c.before_findings, c.after_findings);
            c
        })
        .collect();
    categories.sort_by(|a, b| {
        b.before_findings
            .cmp(&a.before_findings)
            .then_with(|| b.after_findings.cmp(&a.after_findings))
            .then_with(|| a.category.cmp(&b.category))
    });

    GardenerRecurrenceMetrics {
        window_days,
        summary: GardenerRecurrenceSummary {
            completed_tickets: tickets.len(),
            before_findings,
            after_findings,
            before_prs,
            after_prs,
            no_recurrence_count,
            improved_count,
            recurred_count,
            change_pct: pct_change(before_findings, after_findings),
        },
        categories,
        tickets,
    }
}

/// Build a full `repo.<name>` payload for `POST /api/config` without dropping existing repo fields
/// or overwriting project links (mirrors `buildRepoGardenPatch` in `web/src/views/gardener/format.ts`).
pub fn build_repo_garden_patch(
    repo_conf: &Value,
    enabled: Option<bool>,
    mode: Option<GardenMode>,
) -> Value {
    let mut obj = repo_conf.as_object().cloned().unwrap_or_default();
    obj.remove("links");
    if !obj.contains_key("depends_on") {
        obj.insert("depends_on".to_string(), Value::Null);
    }

    let existing_garden: RepoGardenConf = obj
        .get("garden")
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default();
    let mut garden = existing_garden;
    if let Some(en) = enabled {
        garden.enabled = en;
    }
    if let Some(m) = mode {
        garden.mode = m;
    }
    if garden.scope.is_empty() {
        garden.scope = RepoGardenConf::default().scope;
    }

    let mut garden_map = Map::new();
    garden_map.insert("enabled".to_string(), json!(garden.enabled));
    garden_map.insert("mode".to_string(), json!(garden.mode));
    garden_map.insert("interval".to_string(), json!(garden.interval));
    garden_map.insert("max_prs".to_string(), json!(garden.max_prs_num()));
    garden_map.insert(
        "min_occurrences".to_string(),
        json!(garden.min_occurrences_num()),
    );
    garden_map.insert(
        "min_merged_prs".to_string(),
        json!(garden.min_merged_prs_num()),
    );
    garden_map.insert("scope".to_string(), json!(garden.scope));
    garden_map.insert("prose_audit".to_string(), json!(garden.prose_audit));

    obj.insert("garden".to_string(), Value::Object(garden_map));
    Value::Object(obj)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summarizes_recurrence_and_formats_labels() {
        let tickets = vec![
            GardenerRecurrenceTicket {
                proposal_id: Some(1),
                repo: "bini59/toothpaste".to_string(),
                title: "Add strict lint".to_string(),
                category: "dead-code".to_string(),
                before_findings: 4,
                after_findings: 0,
                before_prs: 2,
                after_prs: 0,
                status: GardenerRecurrenceStatus::NoRecurrence,
                ..Default::default()
            },
            GardenerRecurrenceTicket {
                proposal_id: Some(2),
                repo: "bini59/toothpaste".to_string(),
                title: "Guard null path".to_string(),
                category: "boundary".to_string(),
                before_findings: 2,
                after_findings: 1,
                before_prs: 2,
                after_prs: 1,
                status: GardenerRecurrenceStatus::Improved,
                ..Default::default()
            },
        ];
        let metrics = summarize_recurrence(tickets, 30);
        assert_eq!(metrics.summary.completed_tickets, 2);
        assert_eq!(metrics.summary.before_findings, 6);
        assert_eq!(metrics.summary.after_findings, 1);
        assert_eq!(metrics.summary.no_recurrence_count, 1);
        assert_eq!(metrics.summary.improved_count, 2);
        assert_eq!(metrics.summary.recurred_count, 1);
        assert_eq!(format_recurrence_change(metrics.summary.change_pct), "-83.3%");
        assert_eq!(format_pr_label("https://github.com/bini59/toothpaste/pull/416"), "#416");
        assert_eq!(format_gardener_target("src/a.rs", "foo"), "src/a.rs · foo");
    }

    #[test]
    fn build_repo_garden_patch_preserves_other_fields_and_strips_links() {
        let conf = json!({
            "path": "/repo/app",
            "github": "acme/app",
            "links": [{"project_id": "p1"}],
            "garden": {"enabled": false, "mode": "propose", "interval": "daily", "prose_audit": true}
        });
        let patched = build_repo_garden_patch(&conf, Some(true), Some(GardenMode::AutoTicket));
        assert!(patched.get("links").is_none());
        assert_eq!(patched["path"], "/repo/app");
        assert_eq!(patched["garden"]["enabled"], true);
        assert_eq!(patched["garden"]["mode"], "auto_ticket");
        assert_eq!(patched["garden"]["interval"], "daily");
        assert_eq!(patched["garden"]["prose_audit"], true);
    }

    #[test]
    fn format_observed_days_strips_trailing_zero_and_clamps_invalid() {
        assert_eq!(format_observed_days(0.0), "0일");
        assert_eq!(format_observed_days(-2.5), "0일");
        assert_eq!(format_observed_days(f64::NAN), "0일");
        assert_eq!(format_observed_days(3.0), "3일");
        assert_eq!(format_observed_days(30.0), "30일");
        assert_eq!(format_observed_days(3.2), "3.2일");
        assert_eq!(format_observed_days(3.26), "3.3일");
    }

    #[test]
    fn deserializes_recurrence_float_days_and_nullable_fields() {
        let overview: GardenerOverviewResponse = serde_json::from_value(json!({
            "global_enabled": true,
            "repos": [{
                "repo": "bini59/toothpaste",
                "open_gardener_tickets": [{
                    "gid": "gh:bini59/toothpaste#1",
                    "key": null,
                    "name": null,
                    "url": null,
                    "stage": "in-progress"
                }],
                "open_gardener_prs": [{
                    "url": "https://github.com/bini59/toothpaste/pull/42",
                    "number": null,
                    "title": null,
                    "ticket_gid": null
                }]
            }],
            "recurrence": {
                "window_days": 30,
                "tickets": [
                    {
                        "proposal_id": null,
                        "repo": "bini59/toothpaste",
                        "title": "Auto ticket rule",
                        "category": "dead-code",
                        "observed_after_days": 3.2,
                        "window_days": 30,
                        "status": "observing"
                    },
                    {
                        "proposal_id": 7,
                        "repo": "bini59/toothpaste",
                        "title": "Proposal rule",
                        "category": "boundary",
                        "observed_after_days": 0.0,
                        "window_days": 30,
                        "status": "observing"
                    }
                ]
            }
        }))
        .expect("GardenerOverviewResponse with float observed_after_days and nulls");

        let repo = &overview.repos[0];
        assert_eq!(repo.open_gardener_tickets[0].key, "");
        assert_eq!(repo.open_gardener_tickets[0].name, "");
        assert_eq!(repo.open_gardener_prs[0].number, 0);

        let rec = overview.recurrence.as_ref().expect("recurrence");
        assert_eq!(rec.tickets[0].proposal_id, None);
        assert_eq!(rec.tickets[0].observed_after_days, 3.2);
        assert_eq!(rec.tickets[1].proposal_id, Some(7));
        assert_eq!(rec.tickets[1].observed_after_days, 0.0);

        let ticket_ref: GardenerTicketRef = serde_json::from_value(json!({
            "key": "TOOTHPASTE-1",
            "gid": "gh:bini59/toothpaste#1",
            "url": null,
            "source": "github"
        }))
        .expect("GardenerTicketRef with null url");
        assert_eq!(ticket_ref.url, "");
    }
}
