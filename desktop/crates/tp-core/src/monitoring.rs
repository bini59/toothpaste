use crate::board::{PENDING_STAGES, ticket_repos};
use crate::release::{LIVE_RELEASE_STATUSES, latest_pr_for_ticket};
use crate::types::{CheckRow, DashboardState, ReviewVerdict, RunState, Ticket};
use chrono::{DateTime, Datelike, Duration, NaiveDate, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};

// ------------------------------------------------------------ Metrics API

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct MetricValue {
    pub value: Option<f64>,
    pub n: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct CiStats {
    pub mean: Option<f64>,
    pub p50: Option<f64>,
    pub p75: Option<f64>,
    pub p99: Option<f64>,
    pub n: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct CiWorkflow {
    pub repo: String,
    pub workflow: String,
    pub kinds: Vec<String>,
    pub mean: Option<f64>,
    pub p50: Option<f64>,
    pub p75: Option<f64>,
    pub p99: Option<f64>,
    pub n: i64,
    pub queue: Option<CiStats>,
}

impl CiWorkflow {
    pub fn as_stats(&self) -> CiStats {
        CiStats {
            mean: self.mean,
            p50: self.p50,
            p75: self.p75,
            p99: self.p99,
            n: self.n,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct CiPeriod {
    pub status: String,
    pub message: Option<String>,
    pub failed: Vec<String>,
    pub measures: HashMap<String, CiStats>,
    pub workflows: Vec<CiWorkflow>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct MetricCounts {
    pub token_sources: Vec<String>,
    pub token_runs: i64,
    pub linked_runs: i64,
    pub execution_count: i64,
    pub work_execution_count: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct MetricPeriod {
    pub start: String,
    pub end: String,
    pub observed_until: Option<String>,
    pub values: HashMap<String, MetricValue>,
    pub tools: HashMap<String, MetricCounts>,
    pub ci: Option<CiPeriod>,
    pub token_sources: Vec<String>,
    pub token_runs: i64,
    pub linked_runs: i64,
    pub execution_count: i64,
    pub work_execution_count: i64,
}

impl MetricPeriod {
    pub fn value_of(&self, key: &str) -> Option<f64> {
        self.values.get(key).and_then(|v| v.value)
    }

    pub fn sample_of(&self, key: &str) -> i64 {
        self.values.get(key).map(|v| v.n).unwrap_or(0)
    }

    pub fn is_partial(&self) -> bool {
        self.observed_until
            .as_deref()
            .is_some_and(|obs| obs < self.end.as_str())
    }

    pub fn has_data(&self) -> bool {
        self.execution_count > 0 || self.values.values().any(|m| m.n > 0)
    }

    pub fn counts_for_tool(&self, tool: Option<&str>) -> MetricCounts {
        if let Some(t) = tool
            && let Some(c) = self.tools.get(t)
        {
            return c.clone();
        }
        MetricCounts {
            token_sources: self.token_sources.clone(),
            token_runs: self.token_runs,
            linked_runs: self.linked_runs,
            execution_count: self.execution_count,
            work_execution_count: self.work_execution_count,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct MetricMarker {
    pub id: i64,
    pub at: String,
    pub label: String,
    pub kind: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct MetricComparison {
    pub before: MetricPeriod,
    pub after: MetricPeriod,
    pub complete: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct MetricsReport {
    pub granularity: Option<String>,
    pub period: MetricPeriod,
    pub buckets: Option<Vec<MetricPeriod>>,
    pub weeks: Option<Vec<MetricPeriod>>,
    pub markers: Vec<MetricMarker>,
    pub pending: i64,
    pub initialized: bool,
    pub comparison: Option<MetricComparison>,
}

impl MetricsReport {
    pub fn all_buckets(&self) -> &[MetricPeriod] {
        if let Some(b) = &self.buckets {
            b.as_slice()
        } else if let Some(w) = &self.weeks {
            w.as_slice()
        } else {
            &[]
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MetricMarkRequest {
    pub label: String,
}

// ------------------------------------------------------------ Metrics Helpers

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MetricsToolFilter {
    #[default]
    All,
    Codex,
    Claude,
    Agy,
    Compare,
}

impl MetricsToolFilter {
    pub const ALL: &'static [Self] = &[
        Self::All,
        Self::Codex,
        Self::Claude,
        Self::Agy,
        Self::Compare,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::All => "전체",
            Self::Codex => "Codex",
            Self::Claude => "Claude",
            Self::Agy => "Antigravity",
            Self::Compare => "비교",
        }
    }

    pub const fn tool_suffix(self) -> Option<&'static str> {
        match self {
            Self::Codex => Some("codex"),
            Self::Claude => Some("claude"),
            Self::Agy => Some("agy"),
            Self::All | Self::Compare => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MetricsDayRange {
    Days7,
    Days14,
    #[default]
    Days30,
}

impl MetricsDayRange {
    pub const ALL: &'static [Self] = &[Self::Days7, Self::Days14, Self::Days30];

    pub const fn days(self) -> usize {
        match self {
            Self::Days7 => 7,
            Self::Days14 => 14,
            Self::Days30 => 30,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Days7 => "7일",
            Self::Days14 => "14일",
            Self::Days30 => "30일",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MetricsUnit {
    Percent,
    Tokens,
    Hours,
    Minutes,
    Seconds,
    QueueMinutes,
    Rounds,
    Calls,
    Count,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MetricsBetter {
    Up,
    Down,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MetricsDeltaTone {
    Success,
    Danger,
    Neutral,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetricsDelta {
    pub text: String,
    pub tone: MetricsDeltaTone,
    pub basis: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MetricSeriesSpec {
    pub key: &'static str,
    pub label: &'static str,
    pub unit: MetricsUnit,
    pub sample_label: &'static str,
    pub total_only: bool,
    pub better: Option<MetricsBetter>,
    pub spread: Option<&'static str>,
}

pub const METRICS_COMPARE_TOOLS: &[(&str, &str)] = &[
    ("codex", "Codex"),
    ("claude", "Claude"),
    ("agy", "Antigravity"),
];

pub const REVIEW_VERDICT_FILTERS: &[Option<ReviewVerdict>] = &[
    None,
    Some(ReviewVerdict::Approve),
    Some(ReviewVerdict::Changes),
    Some(ReviewVerdict::Blocked),
];

pub fn pr_number_from_url(url: &str) -> Option<i64> {
    let clean = url.split(['?', '#']).next()?.trim_end_matches('/');
    let mut parts = clean.rsplit('/');
    let num_str = parts.next()?;
    let segment = parts.next()?;
    if segment == "pull" {
        num_str.parse::<i64>().ok()
    } else {
        None
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedMetricSeries {
    pub key: String,
    pub label: &'static str,
    pub tool_suffix: Option<&'static str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CiMeasureRowSpec {
    pub id: String,
    pub label: String,
    pub unit: MetricsUnit,
    pub sample_unit: &'static str,
    pub total_only: bool,
}

pub fn ci_measure_specs_for(tool: MetricsToolFilter) -> Vec<CiMeasureRowSpec> {
    const CI_BASES: &[(&str, &str, MetricsUnit, &str)] = &[
        ("ci_per_ticket", "티켓당 CI 시간", MetricsUnit::Minutes, "티켓"),
        (
            "ci_queue_per_ticket",
            "티켓당 CI 대기열 시간",
            MetricsUnit::QueueMinutes,
            "티켓",
        ),
        (
            "ci_runs_per_ticket",
            "티켓당 CI 실행 횟수",
            MetricsUnit::Rounds,
            "티켓",
        ),
    ];
    const CD_BASES: &[(&str, &str, MetricsUnit, &str)] = &[
        (
            "cd_per_release",
            "릴리스 PR당 CD 시간",
            MetricsUnit::Minutes,
            "릴리스 PR",
        ),
        (
            "cd_queue_per_release",
            "릴리스 PR당 CD 대기열 시간",
            MetricsUnit::QueueMinutes,
            "릴리스 PR",
        ),
    ];

    let mut rows = Vec::new();
    for &(base_key, base_label, unit, sample_unit) in CI_BASES {
        match tool {
            MetricsToolFilter::All => {
                rows.push(CiMeasureRowSpec {
                    id: base_key.to_string(),
                    label: base_label.to_string(),
                    unit,
                    sample_unit,
                    total_only: false,
                });
            }
            MetricsToolFilter::Compare => {
                rows.push(CiMeasureRowSpec {
                    id: base_key.to_string(),
                    label: base_label.to_string(),
                    unit,
                    sample_unit,
                    total_only: false,
                });
                for &(suffix, tool_label) in METRICS_COMPARE_TOOLS {
                    rows.push(CiMeasureRowSpec {
                        id: format!("{base_key}_{suffix}"),
                        label: format!("{base_label} · {tool_label}"),
                        unit,
                        sample_unit,
                        total_only: false,
                    });
                }
            }
            MetricsToolFilter::Codex | MetricsToolFilter::Claude | MetricsToolFilter::Agy => {
                let suffix = tool.tool_suffix().unwrap_or("");
                rows.push(CiMeasureRowSpec {
                    id: format!("{base_key}_{suffix}"),
                    label: format!("{base_label} · {}", tool.label()),
                    unit,
                    sample_unit,
                    total_only: false,
                });
            }
        }
    }

    for &(base_key, base_label, unit, sample_unit) in CD_BASES {
        let label = if matches!(tool, MetricsToolFilter::All | MetricsToolFilter::Compare) {
            base_label.to_string()
        } else {
            format!("{base_label} (전체만)")
        };
        rows.push(CiMeasureRowSpec {
            id: base_key.to_string(),
            label,
            unit,
            sample_unit,
            total_only: true,
        });
    }

    rows
}

impl MetricSeriesSpec {
    pub fn key_for_tool(self, tool: Option<&str>) -> String {
        if self.total_only {
            return self.key.to_string();
        }
        match tool {
            Some(t) => format!("{}_{}", self.key, t),
            None => self.key.to_string(),
        }
    }

    pub fn series_for(self, tool: MetricsToolFilter) -> Vec<ResolvedMetricSeries> {
        if self.total_only {
            return vec![ResolvedMetricSeries {
                key: self.key.to_string(),
                label: "전체",
                tool_suffix: None,
            }];
        }
        match tool {
            MetricsToolFilter::Compare => METRICS_COMPARE_TOOLS
                .iter()
                .map(|&(suffix, label)| ResolvedMetricSeries {
                    key: self.key_for_tool(Some(suffix)),
                    label,
                    tool_suffix: Some(suffix),
                })
                .collect(),
            _ => vec![ResolvedMetricSeries {
                key: self.key_for_tool(tool.tool_suffix()),
                label: tool.label(),
                tool_suffix: tool.tool_suffix(),
            }],
        }
    }
}

pub const CORE_OVERVIEW_SPECS: &[MetricSeriesSpec] = &[
    MetricSeriesSpec {
        key: "intervention_free",
        label: "무개입 프로덕션 도달률",
        unit: MetricsUnit::Percent,
        sample_label: "티켓",
        total_only: false,
        better: Some(MetricsBetter::Up),
        spread: None,
    },
    MetricSeriesSpec {
        key: "tokens_per_ticket",
        label: "프로덕션 티켓당 토큰 (캐시 제외)",
        unit: MetricsUnit::Tokens,
        sample_label: "티켓",
        total_only: false,
        better: Some(MetricsBetter::Down),
        spread: None,
    },
    MetricSeriesSpec {
        key: "work_minutes_ticket_mean",
        label: "티켓당 실질 작업 시간",
        unit: MetricsUnit::Minutes,
        sample_label: "티켓",
        total_only: false,
        better: Some(MetricsBetter::Down),
        spread: Some("work_minutes_ticket"),
    },
    MetricSeriesSpec {
        key: "review_minutes_ticket_mean",
        label: "티켓당 실질 리뷰 시간",
        unit: MetricsUnit::Minutes,
        sample_label: "티켓",
        total_only: false,
        better: Some(MetricsBetter::Down),
        spread: Some("review_minutes_ticket"),
    },
];

pub const WORK_RUN_SPEC: MetricSeriesSpec = MetricSeriesSpec {
    key: "work_minutes_run_mean",
    label: "작업 실행 한 번 시간",
    unit: MetricsUnit::Minutes,
    sample_label: "작업 실행",
    total_only: false,
    better: Some(MetricsBetter::Down),
    spread: Some("work_minutes_run"),
};

pub const REVIEW_RUN_SPEC: MetricSeriesSpec = MetricSeriesSpec {
    key: "review_minutes_run_mean",
    label: "리뷰 한 번 시간",
    unit: MetricsUnit::Minutes,
    sample_label: "리뷰",
    total_only: false,
    better: Some(MetricsBetter::Down),
    spread: Some("review_minutes_run"),
};

pub const WAIT_TOTAL_SPEC: MetricSeriesSpec = MetricSeriesSpec {
    key: "wait_total_mean",
    label: "비프롬프트 시스템 대기시간",
    unit: MetricsUnit::Seconds,
    sample_label: "티켓",
    total_only: false,
    better: Some(MetricsBetter::Down),
    spread: Some("wait_total"),
};

pub const TREND_METRIC_SPECS: &[MetricSeriesSpec] = &[
    CORE_OVERVIEW_SPECS[0],
    CORE_OVERVIEW_SPECS[1],
    MetricSeriesSpec {
        key: "cache_read_per_ticket",
        label: "프로덕션 티켓당 캐시 읽기 토큰",
        unit: MetricsUnit::Tokens,
        sample_label: "티켓",
        total_only: false,
        better: None,
        spread: None,
    },
    MetricSeriesSpec {
        key: "review_token_share",
        label: "검증 토큰 비율",
        unit: MetricsUnit::Percent,
        sample_label: "티켓",
        total_only: false,
        better: Some(MetricsBetter::Down),
        spread: None,
    },
    CORE_OVERVIEW_SPECS[2],
    CORE_OVERVIEW_SPECS[3],
    WORK_RUN_SPEC,
    REVIEW_RUN_SPEC,
    MetricSeriesSpec {
        key: "first_review_approval",
        label: "첫 AI 리뷰 승인율",
        unit: MetricsUnit::Percent,
        sample_label: "PR",
        total_only: false,
        better: Some(MetricsBetter::Up),
        spread: None,
    },
    MetricSeriesSpec {
        key: "rework_rounds",
        label: "PR당 평균 수정 라운드",
        unit: MetricsUnit::Rounds,
        sample_label: "PR",
        total_only: false,
        better: Some(MetricsBetter::Down),
        spread: None,
    },
    MetricSeriesSpec {
        key: "tools_per_run",
        label: "에이전트 실행당 도구 호출",
        unit: MetricsUnit::Calls,
        sample_label: "실행",
        total_only: false,
        better: None,
        spread: None,
    },
    WAIT_TOTAL_SPEC,
    MetricSeriesSpec {
        key: "ci_per_ticket",
        label: "티켓당 CI 시간",
        unit: MetricsUnit::Minutes,
        sample_label: "티켓",
        total_only: false,
        better: Some(MetricsBetter::Down),
        spread: None,
    },
    MetricSeriesSpec {
        key: "ci_queue_per_ticket",
        label: "티켓당 CI 대기열 시간",
        unit: MetricsUnit::QueueMinutes,
        sample_label: "티켓",
        total_only: false,
        better: Some(MetricsBetter::Down),
        spread: None,
    },
    MetricSeriesSpec {
        key: "ci_runs_per_ticket",
        label: "티켓당 CI 실행 횟수",
        unit: MetricsUnit::Rounds,
        sample_label: "티켓",
        total_only: false,
        better: Some(MetricsBetter::Down),
        spread: None,
    },
    MetricSeriesSpec {
        key: "cd_per_release",
        label: "릴리스 PR당 CD 시간",
        unit: MetricsUnit::Minutes,
        sample_label: "릴리스 PR",
        total_only: true,
        better: Some(MetricsBetter::Down),
        spread: None,
    },
    MetricSeriesSpec {
        key: "errors",
        label: "고유 오류",
        unit: MetricsUnit::Count,
        sample_label: "오류 이벤트",
        total_only: true,
        better: Some(MetricsBetter::Down),
        spread: None,
    },
    MetricSeriesSpec {
        key: "missing_ws_set",
        label: "ws-set 없이 종료",
        unit: MetricsUnit::Count,
        sample_label: "실행",
        total_only: false,
        better: Some(MetricsBetter::Down),
        spread: None,
    },
    MetricSeriesSpec {
        key: "conflict_rework",
        label: "충돌 수정 실행",
        unit: MetricsUnit::Count,
        sample_label: "실행",
        total_only: true,
        better: Some(MetricsBetter::Down),
        spread: None,
    },
];

pub fn default_day_range(buckets: &[MetricPeriod]) -> MetricsDayRange {
    let Some(first) = buckets.iter().position(MetricPeriod::has_data) else {
        return MetricsDayRange::Days7;
    };
    let span = buckets.len().saturating_sub(first);
    for range in MetricsDayRange::ALL {
        if span <= range.days() {
            return *range;
        }
    }
    MetricsDayRange::Days30
}

pub fn slice_metric_buckets(report: &MetricsReport, range: MetricsDayRange) -> &[MetricPeriod] {
    let all = report.all_buckets();
    let keep = range.days();
    if all.len() <= keep {
        all
    } else {
        &all[all.len() - keep..]
    }
}

pub fn format_int_commas(n: i64) -> String {
    let negative = n < 0;
    let digits = n.unsigned_abs().to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3 + 1);
    if negative {
        out.push('-');
    }
    let len = digits.len();
    for (idx, ch) in digits.chars().enumerate() {
        if idx > 0 && (len - idx).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

pub fn format_signed_int_commas(n: i64) -> String {
    if n > 0 {
        format!("+{}", format_int_commas(n))
    } else {
        format_int_commas(n)
    }
}

fn format_one_decimal(v: f64) -> String {
    let rounded = (v * 10.0).round() / 10.0;
    if (rounded - rounded.round()).abs() < 1e-9 {
        format_int_commas(rounded.round() as i64)
    } else {
        let sign = if rounded < 0.0 { "-" } else { "" };
        let abs = rounded.abs();
        let whole = abs.trunc() as i64;
        let frac = ((abs - whole as f64) * 10.0).round() as i64;
        if frac >= 10 {
            format!("{sign}{}", format_int_commas(whole + 1))
        } else {
            format!("{sign}{}.{frac}", format_int_commas(whole))
        }
    }
}

fn format_compact_tokens(v: f64) -> String {
    let abs = v.abs();
    let sign = if v < 0.0 { "-" } else { "" };
    if abs >= 1_000_000.0 {
        format!("{sign}{}M", format_one_decimal(abs / 1_000_000.0))
    } else if abs >= 1_000.0 {
        format!("{sign}{}K", format_one_decimal(abs / 1_000.0))
    } else {
        format_int_commas(v.round() as i64)
    }
}

pub fn format_metric_value(value: Option<f64>, unit: MetricsUnit, compact: bool) -> String {
    let Some(v) = value else {
        return "—".to_string();
    };
    match unit {
        MetricsUnit::Percent => format!("{}%", format_one_decimal(v * 100.0)),
        MetricsUnit::Hours => format!("{}시간", format_one_decimal(v)),
        MetricsUnit::Minutes => format!("{}분", format_one_decimal(v)),
        MetricsUnit::Seconds => {
            if v < 60.0 {
                format!("{}초", format_one_decimal(v))
            } else if v < 3600.0 {
                format!("{}분", format_one_decimal(v / 60.0))
            } else {
                format!("{}시간", format_one_decimal(v / 3600.0))
            }
        }
        MetricsUnit::QueueMinutes => {
            if v == 0.0 {
                "0초".to_string()
            } else if v < 1.0 {
                format!("{}초", format_one_decimal(v * 60.0))
            } else if v < 60.0 {
                format!("{}분", format_one_decimal(v))
            } else {
                format!("{}시간", format_one_decimal(v / 60.0))
            }
        }
        MetricsUnit::Tokens => {
            if compact {
                format_compact_tokens(v)
            } else {
                format_int_commas(v.round() as i64)
            }
        }
        MetricsUnit::Rounds => format!("{}회", format_one_decimal(v)),
        MetricsUnit::Calls | MetricsUnit::Count => format_one_decimal(v),
    }
}

pub fn compute_period_delta(
    buckets: &[MetricPeriod],
    key: &str,
    unit: MetricsUnit,
    better: Option<MetricsBetter>,
) -> Option<MetricsDelta> {
    let completed: Vec<&MetricPeriod> = buckets
        .iter()
        .filter(|b| !b.is_partial() && b.observed_until.is_some())
        .collect();
    if completed.len() < 2 {
        return None;
    }
    let prev = completed[completed.len() - 2];
    let curr = completed[completed.len() - 1];
    let prev_val = prev.value_of(key)?;
    let curr_val = curr.value_of(key)?;

    let (rounded, suffix) = if unit == MetricsUnit::Percent {
        (((curr_val - prev_val) * 1000.0).round() / 10.0, "%p")
    } else {
        let pct = if prev_val == 0.0 {
            if curr_val != 0.0 {
                return None;
            }
            0.0
        } else {
            (((curr_val - prev_val) / prev_val) * 1000.0).round() / 10.0
        };
        (pct, "%")
    };

    let direction = if rounded > 0.0 {
        1
    } else if rounded < 0.0 {
        -1
    } else {
        0
    };
    let text = if direction == 0 {
        format!("0{suffix}")
    } else {
        let sign = if direction > 0 { "+" } else { "-" };
        format!("{sign}{}{suffix}", format_one_decimal(rounded.abs()))
    };
    let tone = match (direction, better) {
        (0, _) | (_, None) => MetricsDeltaTone::Neutral,
        (d, Some(MetricsBetter::Up)) if d > 0 => MetricsDeltaTone::Success,
        (d, Some(MetricsBetter::Down)) if d < 0 => MetricsDeltaTone::Success,
        _ => MetricsDeltaTone::Danger,
    };
    let prev_day = short_utc_day(&prev.start);
    let curr_day = short_utc_day(&curr.start);
    Some(MetricsDelta {
        text,
        tone,
        basis: format!("직전 완료 일 대비 ({prev_day} → {curr_day})"),
    })
}

pub fn short_utc_day(iso: &str) -> String {
    if let (Some(mm), Some(dd)) = (iso.get(5..7), iso.get(8..10)) {
        let m = mm.trim_start_matches('0');
        let d = dd.trim_start_matches('0');
        format!("{m}/{d}")
    } else {
        iso.to_string()
    }
}

pub fn spread_summary_line(
    period: &MetricPeriod,
    spread_prefix: &str,
    tool: Option<&str>,
    unit: MetricsUnit,
) -> String {
    let suffix = tool.map(|t| format!("_{t}")).unwrap_or_default();
    let parts: Vec<String> = [("p50", "p50"), ("p75", "p75"), ("p99", "p99")]
        .iter()
        .map(|(stat, label)| {
            let k = format!("{spread_prefix}_{stat}{suffix}");
            format!("{label} {}", format_metric_value(period.value_of(&k), unit, false))
        })
        .collect();
    parts.join(" · ")
}

// ------------------------------------------------------------ Chat Compactions API

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ChatCompactionRow {
    pub id: i64,
    pub title: Option<String>,
    pub finished_at: String,
    pub failed: bool,
    pub continued: bool,
    pub before_context_tokens: Option<i64>,
    pub first_context_tokens: Option<i64>,
    pub first_savings_tokens: Option<i64>,
    pub cost_tokens: Option<i64>,
    pub net_savings_tokens: Option<i64>,
    pub turns: i64,
    pub measured: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ChatResetMetrics {
    pub total: i64,
    pub manual: i64,
    pub auto: i64,
    pub avg_before_context_tokens: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ChatBtwMetrics {
    pub total: i64,
    pub fork: i64,
    pub lightweight: i64,
    pub failed: i64,
    pub fork_ratio: Option<f64>,
    pub lightweight_ratio: Option<f64>,
    pub measured: i64,
    pub total_tokens: Option<i64>,
    pub fork_tokens: Option<i64>,
    pub lightweight_tokens: Option<i64>,
    pub cache_read_tokens: Option<i64>,
    pub fork_cache_read_tokens: Option<i64>,
    pub lightweight_cache_read_tokens: Option<i64>,
    pub non_cache_tokens: Option<i64>,
    pub fork_non_cache_tokens: Option<i64>,
    pub lightweight_non_cache_tokens: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ChatCompactionsResponse {
    pub rows: Vec<ChatCompactionRow>,
    pub resets: Option<ChatResetMetrics>,
    pub btw: Option<ChatBtwMetrics>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CompactionPeriod {
    Days7,
    #[default]
    Days30,
    Days90,
    All,
}

impl CompactionPeriod {
    pub const ALL: &'static [Self] = &[Self::Days7, Self::Days30, Self::Days90, Self::All];

    pub const fn query_value(self) -> &'static str {
        match self {
            Self::Days7 => "7",
            Self::Days30 => "30",
            Self::Days90 => "90",
            Self::All => "all",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Days7 => "7일",
            Self::Days30 => "30일",
            Self::Days90 => "90일",
            Self::All => "전체",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CompactionSummary {
    pub total: usize,
    pub successes: usize,
    pub failures: usize,
    pub no_followup: usize,
    pub missing_cost: usize,
    pub missing_estimate: usize,
    pub cost_tokens: Option<i64>,
    pub net_savings_tokens: Option<i64>,
    pub no_followup_cost_tokens: Option<i64>,
}

pub fn summarize_compactions(rows: &[ChatCompactionRow]) -> CompactionSummary {
    let total = rows.len();
    let failures = rows.iter().filter(|r| r.failed).count();
    let successes = total.saturating_sub(failures);
    let no_followup_rows: Vec<&ChatCompactionRow> =
        rows.iter().filter(|r| !r.failed && !r.continued).collect();
    let missing_cost = rows.iter().filter(|r| r.cost_tokens.is_none()).count();
    let missing_estimate = rows
        .iter()
        .filter(|r| r.net_savings_tokens.is_none())
        .count();
    let cost_tokens = if rows.iter().any(|r| r.cost_tokens.is_some()) {
        Some(rows.iter().filter_map(|r| r.cost_tokens).sum())
    } else {
        None
    };
    let net_savings_tokens = if rows.iter().any(|r| r.net_savings_tokens.is_some()) {
        Some(rows.iter().filter_map(|r| r.net_savings_tokens).sum())
    } else {
        None
    };
    let no_followup_cost_tokens = if no_followup_rows.iter().any(|r| r.cost_tokens.is_some()) {
        Some(no_followup_rows.iter().filter_map(|r| r.cost_tokens).sum())
    } else {
        None
    };
    CompactionSummary {
        total,
        successes,
        failures,
        no_followup: no_followup_rows.len(),
        missing_cost,
        missing_estimate,
        cost_tokens,
        net_savings_tokens,
        no_followup_cost_tokens,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompactionBucket {
    pub label: String,
    pub count: usize,
    pub cost_tokens: i64,
    pub net_savings_tokens: i64,
}

pub fn bucket_compactions(
    rows: &[ChatCompactionRow],
    period: CompactionPeriod,
) -> Vec<CompactionBucket> {
    let mut map: BTreeMap<String, (String, usize, i64, i64)> = BTreeMap::new();
    for r in rows {
        let (sort_key, display_label) = if let Ok(dt) = DateTime::parse_from_rfc3339(&r.finished_at) {
            let utc = dt.with_timezone(&Utc);
            match period {
                CompactionPeriod::All => {
                    let s = format!("{:04}-{:02}", utc.year(), utc.month());
                    (s.clone(), s)
                }
                CompactionPeriod::Days90 => {
                    let weekday_offset = utc.weekday().num_days_from_monday() as i64;
                    let monday = utc.date_naive() - Duration::days(weekday_offset);
                    (
                        monday.format("%Y-%m-%d").to_string(),
                        monday.format("%m-%d").to_string(),
                    )
                }
                CompactionPeriod::Days7 | CompactionPeriod::Days30 => (
                    utc.format("%Y-%m-%d").to_string(),
                    utc.format("%m-%d").to_string(),
                ),
            }
        } else if let (Some(full), Some(short)) = (r.finished_at.get(..10), r.finished_at.get(5..10))
        {
            (full.to_string(), short.to_string())
        } else {
            (r.finished_at.clone(), r.finished_at.clone())
        };
        let entry = map
            .entry(sort_key)
            .or_insert_with(|| (display_label, 0, 0, 0));
        entry.1 += 1;
        entry.2 += r.cost_tokens.unwrap_or(0);
        entry.3 += r.net_savings_tokens.unwrap_or(0);
    }
    map.into_values()
        .map(|(label, count, cost_tokens, net_savings_tokens)| CompactionBucket {
            label,
            count,
            cost_tokens,
            net_savings_tokens,
        })
        .collect()
}

// ------------------------------------------------------------ Events & Tick Automations API

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct EventRow {
    #[serde(deserialize_with = "crate::types::deserialize_null_default")]
    pub id: i64,
    #[serde(deserialize_with = "crate::types::deserialize_null_default")]
    pub ts: String,
    #[serde(deserialize_with = "crate::types::deserialize_null_default")]
    pub kind: String,
    pub ticket_gid: Option<String>,
    pub actor: Option<String>,
    #[serde(deserialize_with = "crate::types::deserialize_null_default")]
    pub message: String,
    pub tick_id: Option<String>,
    pub run_id: Option<i64>,
    pub data_json: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct EventsResponse {
    #[serde(deserialize_with = "crate::types::deserialize_null_default")]
    pub events: Vec<EventRow>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct TickAutomation {
    pub id: String,
    pub name: String,
    pub rrule: String,
    pub enabled: bool,
    pub next_run_at: Option<Value>,
    pub last_run_at: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct TickAutomationUsage {
    pub last_run_status: Option<String>,
    pub known_runs: Option<i64>,
    pub estimated_cost_usd: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct TickAutomationItem {
    pub automation_id: String,
    pub usage_summary: Option<TickAutomationUsage>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct TickAutomationsResponse {
    pub captured_at: Option<String>,
    pub error: Option<String>,
    pub automations: Vec<TickAutomation>,
    pub items: Vec<TickAutomationItem>,
}

pub fn format_timestamp_value(v: Option<&Value>) -> String {
    let Some(val) = v else {
        return "-".to_string();
    };
    if let Some(s) = val.as_str() {
        return s.to_string();
    }
    if let Some(ms) = val.as_i64() {
        let secs = if ms > 10_000_000_000 { ms / 1000 } else { ms };
        if let Some(dt) = Utc.timestamp_opt(secs, 0).single() {
            return dt.to_rfc3339();
        }
    }
    "-".to_string()
}

// ------------------------------------------------------------ System Automations API

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct SystemJobFile {
    pub label: String,
    pub path: String,
    pub size: Option<i64>,
    pub mtime: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct SystemJob {
    pub id: String,
    pub source: String,
    pub name: String,
    pub file: String,
    pub command: String,
    pub schedule: String,
    pub spec: Option<String>,
    pub status: String,
    pub pid: Option<i64>,
    pub last_exit: Option<i64>,
    pub app_item: bool,
    pub logs: Vec<SystemJobFile>,
    pub error: Option<String>,
}

impl SystemJob {
    pub fn last_log_mtime(&self) -> Option<&str> {
        self.logs
            .iter()
            .filter_map(|l| l.mtime.as_deref())
            .filter(|s| !s.is_empty())
            .max()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct SystemJobsResponse {
    pub jobs: Vec<SystemJob>,
    pub errors: Vec<String>,
    pub collected_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct SystemJobLog {
    pub label: String,
    pub path: String,
    pub size: Option<i64>,
    pub mtime: Option<String>,
    pub log: String,
    pub truncated: bool,
    pub error: Option<String>,
}

pub fn system_job_source_label(source: &str) -> &'static str {
    match source {
        "launchd" => "launchd",
        "cron" => "cron",
        "codex" => "Codex 앱",
        _ => "기타",
    }
}

pub fn format_byte_size(bytes: Option<i64>) -> String {
    let Some(n) = bytes else {
        return "없음".to_string();
    };
    if n < 0 {
        return "없음".to_string();
    }
    if n < 1024 {
        format!("{n} B")
    } else if n < 1_048_576 {
        format!("{:.1} KB", n as f64 / 1024.0)
    } else {
        format!("{:.1} MB", n as f64 / 1_048_576.0)
    }
}

pub fn system_job_status_label(job: &SystemJob) -> (String, &'static str) {
    match job.status.as_str() {
        "running" => (
            match job.pid {
                Some(pid) => format!("실행 중 · pid {pid}"),
                None => "실행 중".to_string(),
            },
            "success",
        ),
        "idle" => ("대기 · 마지막 정상".to_string(), "success"),
        "failed" => (
            match job.last_exit {
                Some(code) => format!("마지막 실패 · exit {code}"),
                None => "마지막 실패".to_string(),
            },
            "danger",
        ),
        "disabled" => ("꺼짐".to_string(), "neutral"),
        "not_loaded" => ("로드 안 됨".to_string(), "warning"),
        "scheduled" => ("예약됨".to_string(), "info"),
        "paused" => ("일시정지".to_string(), "neutral"),
        _ => ("읽기 실패".to_string(), "danger"),
    }
}

// ------------------------------------------------------------ Config History API

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ConfigHistoryRow {
    pub id: i64,
    pub ts: String,
    pub actor: String,
    pub scope: String,
    pub key: String,
    pub old: Value,
    pub new: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ConfigHistoryResponse {
    pub rows: Vec<ConfigHistoryRow>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ConfigHistoryKind {
    #[default]
    All,
    Global,
    Repo,
    Project,
}

impl ConfigHistoryKind {
    pub const ALL: &'static [Self] = &[Self::All, Self::Global, Self::Repo, Self::Project];

    pub const fn label(self) -> &'static str {
        match self {
            Self::All => "전체",
            Self::Global => "전역",
            Self::Repo => "저장소",
            Self::Project => "프로젝트",
        }
    }
}

pub fn config_scope_kind(scope: &str) -> ConfigHistoryKind {
    if scope == "global" {
        ConfigHistoryKind::Global
    } else if scope.starts_with("project:") {
        ConfigHistoryKind::Project
    } else {
        ConfigHistoryKind::Repo
    }
}

pub fn config_actor_label(actor: &str) -> &str {
    match actor {
        "dashboard" => "대시보드",
        "cli" => "CLI",
        "import" => "가져오기",
        other => other,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HistoryDateRange {
    #[default]
    All,
    Days7,
    Days30,
    Days90,
}

impl HistoryDateRange {
    pub const ALL: &'static [Self] = &[Self::All, Self::Days7, Self::Days30, Self::Days90];

    pub const fn label(self) -> &'static str {
        match self {
            Self::All => "전체 기간",
            Self::Days7 => "최근 7일",
            Self::Days30 => "최근 30일",
            Self::Days90 => "최근 90일",
        }
    }

    pub const fn days(self) -> Option<i64> {
        match self {
            Self::All => None,
            Self::Days7 => Some(7),
            Self::Days30 => Some(30),
            Self::Days90 => Some(90),
        }
    }
}

pub const CONFIG_HISTORY_PAGE_SIZE: usize = 50;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ConfigHistoryFilter {
    pub kind: ConfigHistoryKind,
    pub scope: String,
    pub actor: String,
    pub date_range: HistoryDateRange,
    /// Inclusive start date (`YYYY-MM-DD`). Empty means unbounded.
    pub date_from: String,
    /// Inclusive end date (`YYYY-MM-DD`). Empty means unbounded.
    pub date_to: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ConfigHistoryPage<'a> {
    pub rows: &'a [&'a ConfigHistoryRow],
    pub page: usize,
    pub page_size: usize,
    pub total_rows: usize,
    pub total_pages: usize,
    pub start_index: usize,
    pub end_index: usize,
}

impl ConfigHistoryPage<'_> {
    pub fn has_prev(&self) -> bool {
        self.page > 0
    }

    pub fn has_next(&self) -> bool {
        self.page + 1 < self.total_pages
    }
}

pub fn parse_history_date_ymd(raw: &str) -> Option<NaiveDate> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    NaiveDate::parse_from_str(trimmed, "%Y-%m-%d").ok()
}

pub fn config_history_row_day(ts: &str) -> Option<NaiveDate> {
    let trimmed = ts.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(trimmed) {
        return Some(dt.with_timezone(&Utc).date_naive());
    }
    if let Some(prefix) = trimmed.get(..10)
        && let Ok(date) = NaiveDate::parse_from_str(prefix, "%Y-%m-%d")
    {
        return Some(date);
    }
    None
}

/// Return all unique scopes for the given `kind` (without artificial truncation),
/// preserving `selected_scope` when non-empty and optionally filtering by `query`.
pub fn available_config_history_scopes(
    rows: &[ConfigHistoryRow],
    kind: ConfigHistoryKind,
    selected_scope: &str,
    query: &str,
) -> Vec<String> {
    let mut set = BTreeSet::new();
    for r in rows {
        if kind == ConfigHistoryKind::All || config_scope_kind(&r.scope) == kind {
            set.insert(r.scope.clone());
        }
    }
    if !selected_scope.trim().is_empty() {
        set.insert(selected_scope.trim().to_string());
    }
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        set.into_iter().collect()
    } else {
        set.into_iter()
            .filter(|s| s.to_lowercase().contains(&q))
            .collect()
    }
}

pub fn available_config_history_actors(rows: &[ConfigHistoryRow]) -> Vec<String> {
    let mut set = BTreeSet::new();
    for r in rows {
        if !r.actor.is_empty() {
            set.insert(r.actor.clone());
        }
    }
    set.into_iter().collect()
}

pub fn filter_config_history<'a>(
    rows: &'a [ConfigHistoryRow],
    filter: &ConfigHistoryFilter,
    now: DateTime<Utc>,
) -> Vec<&'a ConfigHistoryRow> {
    let cutoff = filter.date_range.days().map(|d| now - Duration::days(d));
    let from_date = parse_history_date_ymd(&filter.date_from);
    let to_date = parse_history_date_ymd(&filter.date_to);

    rows.iter()
        .filter(|r| {
            if filter.kind != ConfigHistoryKind::All
                && config_scope_kind(&r.scope) != filter.kind
            {
                return false;
            }
            if !filter.scope.is_empty() && r.scope != filter.scope {
                return false;
            }
            if !filter.actor.is_empty() && r.actor != filter.actor {
                return false;
            }
            if let Some(cut) = cutoff
                && let Ok(dt) = DateTime::parse_from_rfc3339(&r.ts)
                && dt.with_timezone(&Utc) < cut
            {
                return false;
            }
            if from_date.is_some() || to_date.is_some() {
                let Some(row_day) = config_history_row_day(&r.ts) else {
                    return false;
                };
                if let Some(from) = from_date
                    && row_day < from
                {
                    return false;
                }
                if let Some(to) = to_date
                    && row_day > to
                {
                    return false;
                }
            }
            true
        })
        .collect()
}

pub fn paginate_config_history<'a>(
    rows: &'a [&'a ConfigHistoryRow],
    page: usize,
    page_size: usize,
) -> ConfigHistoryPage<'a> {
    let effective_page_size = page_size.max(1);
    let total_rows = rows.len();
    if total_rows == 0 {
        return ConfigHistoryPage {
            rows: &[],
            page: 0,
            page_size: effective_page_size,
            total_rows: 0,
            total_pages: 1,
            start_index: 0,
            end_index: 0,
        };
    }
    let total_pages = total_rows.div_ceil(effective_page_size);
    let clamped_page = page.min(total_pages - 1);
    let start_index = clamped_page * effective_page_size;
    let end_index = (start_index + effective_page_size).min(total_rows);
    ConfigHistoryPage {
        rows: &rows[start_index..end_index],
        page: clamped_page,
        page_size: effective_page_size,
        total_rows,
        total_pages,
        start_index,
        end_index,
    }
}

pub fn format_config_value(val: &Value) -> String {
    match val {
        Value::Null => "(없음)".to_string(),
        Value::Bool(b) => if *b { "true" } else { "false" }.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => {
            if s.is_empty() {
                "\"\"".to_string()
            } else {
                s.clone()
            }
        }
        other => serde_json::to_string(other).unwrap_or_else(|_| "(값)".to_string()),
    }
}

// ------------------------------------------------------------ Guide API

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct GuideResponse {
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuideSection {
    pub slug: String,
    pub title: String,
    pub heading: String,
    pub body: String,
}

pub fn parse_guide_sections(markdown: &str) -> Vec<GuideSection> {
    let mut sections = Vec::new();
    let mut intro_lines: Vec<&str> = Vec::new();
    let mut current_heading: Option<String> = None;
    let mut current_body: Vec<&str> = Vec::new();

    for line in markdown.lines() {
        if let Some(rest) = line.strip_prefix("## ") {
            if let Some(heading) = current_heading.take() {
                sections.push(make_guide_section(&heading, &current_body));
                current_body.clear();
            } else if !intro_lines.is_empty() {
                let intro_text = intro_lines.join("\n").trim().to_string();
                if !intro_text.is_empty() {
                    sections.push(GuideSection {
                        slug: "overview".to_string(),
                        title: "개요".to_string(),
                        heading: "개요".to_string(),
                        body: intro_text,
                    });
                }
                intro_lines.clear();
            }
            current_heading = Some(rest.trim().to_string());
        } else if current_heading.is_some() {
            current_body.push(line);
        } else {
            intro_lines.push(line);
        }
    }

    if let Some(heading) = current_heading {
        sections.push(make_guide_section(&heading, &current_body));
    } else if !intro_lines.is_empty() {
        let intro_text = intro_lines.join("\n").trim().to_string();
        if !intro_text.is_empty() {
            sections.push(GuideSection {
                slug: "overview".to_string(),
                title: "개요".to_string(),
                heading: "개요".to_string(),
                body: intro_text,
            });
        }
    }

    sections
}

fn make_guide_section(heading: &str, body_lines: &[&str]) -> GuideSection {
    let (slug, title) = if let Some((left, right)) = heading.split_once('·') {
        (left.trim().to_string(), right.trim().to_string())
    } else {
        (
            heading
                .to_lowercase()
                .chars()
                .map(|c| if c.is_alphanumeric() { c } else { '-' })
                .collect(),
            heading.trim().to_string(),
        )
    };
    GuideSection {
        slug,
        title,
        heading: heading.trim().to_string(),
        body: body_lines.join("\n").trim().to_string(),
    }
}

// ------------------------------------------------------------ Office Scene

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OfficeStageBucket {
    Pending,
    Working,
    Review,
    Milestone,
    Deploy,
}

impl OfficeStageBucket {
    pub const ALL: &'static [Self] = &[
        Self::Pending,
        Self::Working,
        Self::Review,
        Self::Milestone,
        Self::Deploy,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Pending => "대기",
            Self::Working => "작업 중",
            Self::Review => "리뷰·검수",
            Self::Milestone => "마일스톤",
            Self::Deploy => "배포",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfficeTicketItem {
    pub gid: String,
    pub key: String,
    pub name: String,
    pub stage: String,
    pub repo: Option<String>,
    pub worktree_name: Option<String>,
    pub agent: String,
    pub ws_comment: Option<String>,
    pub pr_number: Option<i64>,
    pub pr_url: Option<String>,
    pub review_summary: Option<String>,
    pub rework_count: i64,
    pub checks_status: &'static str,
    pub started_at: Option<String>,
    pub url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfficeRepoLine {
    pub name: String,
    pub agent: String,
    pub gates: Vec<String>,
    pub train: bool,
    pub max_rework: i64,
    pub working: Vec<OfficeTicketItem>,
    pub review: Vec<OfficeTicketItem>,
    pub milestone: Vec<OfficeTicketItem>,
    pub deploy: Vec<OfficeTicketItem>,
}

impl OfficeRepoLine {
    pub fn total_active(&self) -> usize {
        self.working.len() + self.review.len() + self.milestone.len() + self.deploy.len()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfficeAttentionFlag {
    pub gid: String,
    pub key: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfficeCrewStatus {
    pub key: &'static str,
    pub name: &'static str,
    pub status: &'static str, // "run" | "fail" | "skip" | "off"
    pub note: String,
    pub last_run_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct OfficeScene {
    pub max_runs: usize,
    pub release_hold: bool,
    pub next_release_at: String,
    pub pending: Vec<OfficeTicketItem>,
    pub active_benches: Vec<OfficeTicketItem>,
    pub repo_lines: Vec<OfficeRepoLine>,
    pub stray: Vec<OfficeTicketItem>,
    pub attention: Vec<OfficeAttentionFlag>,
    pub crew: Vec<OfficeCrewStatus>,
}

fn checks_light_status(rows: &[CheckRow]) -> &'static str {
    if rows.is_empty() {
        return "none";
    }
    if rows
        .iter()
        .any(|r| matches!(r.status.as_str(), "fail" | "timeout" | "error"))
    {
        return "fail";
    }
    if rows
        .iter()
        .any(|r| matches!(r.status.as_str(), "running" | "ci_pending"))
    {
        return "run";
    }
    "pass"
}

fn crew_from_automations(
    snap: Option<&TickAutomationsResponse>,
    key: &'static str,
    name: &'static str,
) -> OfficeCrewStatus {
    let auto = snap.and_then(|s| s.automations.iter().find(|a| a.id == key));
    let last_status = snap
        .and_then(|s| s.items.iter().find(|i| i.automation_id == key))
        .and_then(|i| i.usage_summary.as_ref())
        .and_then(|u| u.last_run_status.as_deref())
        .unwrap_or("");
    let last_run_at = auto
        .and_then(|a| a.last_run_at.as_ref())
        .map(|v| format_timestamp_value(Some(v)))
        .filter(|s| s != "-");

    let Some(a) = auto else {
        return OfficeCrewStatus {
            key,
            name,
            status: "off",
            note: "기록 없음".to_string(),
            last_run_at,
        };
    };
    if !a.enabled {
        return OfficeCrewStatus {
            key,
            name,
            status: "off",
            note: "꺼짐".to_string(),
            last_run_at,
        };
    }
    let lower = last_status.to_lowercase();
    if lower.contains("fail") || lower.contains("error") {
        OfficeCrewStatus {
            key,
            name,
            status: "fail",
            note: "실패".to_string(),
            last_run_at,
        }
    } else if last_status == "running" {
        OfficeCrewStatus {
            key,
            name,
            status: "run",
            note: "실행 중".to_string(),
            last_run_at,
        }
    } else {
        let note = match last_status {
            "skipped_precheck" => "할 일 없음".to_string(),
            "completed" => "완료".to_string(),
            "" => "대기".to_string(),
            other => other.to_string(),
        };
        OfficeCrewStatus {
            key,
            name,
            status: "skip",
            note,
            last_run_at,
        }
    }
}

pub fn build_office_scene(
    state: &DashboardState,
    automations: Option<&TickAutomationsResponse>,
) -> OfficeScene {
    let max_runs = state
        .meta
        .settings
        .get("max_active_runs")
        .and_then(Value::as_u64)
        .unwrap_or(0) as usize;

    let mut repo_map: HashMap<&str, usize> = HashMap::new();
    let mut repo_agents: HashMap<&str, String> = HashMap::new();
    let mut repo_lines: Vec<OfficeRepoLine> = state
        .repos
        .iter()
        .enumerate()
        .map(|(idx, r)| {
            repo_map.insert(r.name.as_str(), idx);
            let mut gates = r.checks.clone();
            if r.ci {
                gates.push("CI".to_string());
            }
            let train = r
                .deploy
                .as_ref()
                .and_then(|d| d.get("train"))
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let agent = match r.agent.model.as_deref() {
                Some(m) if !m.is_empty() && !r.agent.tool.is_empty() => {
                    format!("{}·{}", r.agent.tool, m)
                }
                _ => r.agent.tool.clone(),
            };
            repo_agents.insert(r.name.as_str(), agent.clone());
            OfficeRepoLine {
                name: r.name.clone(),
                agent,
                gates,
                train,
                max_rework: r.max_rework,
                working: Vec::new(),
                review: Vec::new(),
                milestone: Vec::new(),
                deploy: Vec::new(),
            }
        })
        .collect();

    let latest_run_for = |gid: &str| {
        let active = state
            .runs
            .iter()
            .rev()
            .find(|r| r.ticket_gid == gid && r.state.as_deref() == Some(RunState::Active.as_str()));
        active.or_else(|| state.runs.iter().rev().find(|r| r.ticket_gid == gid))
    };

    let build_item = |t: &Ticket, repo_name: Option<String>| -> OfficeTicketItem {
        let run = latest_run_for(&t.gid);
        let pr = latest_pr_for_ticket(state, &t.gid);
        let checks_status = pr
            .and_then(|p| p.checks.as_ref())
            .map(|c| checks_light_status(&c.rows))
            .unwrap_or("none");
        let agent = repo_name
            .as_deref()
            .and_then(|rn| repo_agents.get(rn))
            .cloned()
            .unwrap_or_default();
        OfficeTicketItem {
            gid: t.gid.clone(),
            key: t.key.clone(),
            name: t.name.clone(),
            stage: t.stage.clone(),
            repo: repo_name,
            worktree_name: run
                .map(|r| r.worktree_name.clone())
                .filter(|s| !s.is_empty()),
            agent,
            ws_comment: run.and_then(|r| r.ws_comment.clone()),
            pr_number: pr.map(|p| p.number),
            pr_url: pr.map(|p| p.url.clone()),
            review_summary: pr.and_then(|p| p.latest_review_summary.clone()),
            rework_count: pr.map(|p| p.rework_count).unwrap_or(0),
            checks_status,
            started_at: run.map(|r| r.created_at.clone()),
            url: (!t.url.is_empty()).then(|| t.url.clone()),
        }
    };

    let mut pending = Vec::new();
    let mut active_benches = Vec::new();
    let mut stray = Vec::new();
    let mut attention = Vec::new();

    for t in &state.tickets {
        let stage = t.stage.as_str();
        if PENDING_STAGES.contains(&stage) {
            let repo_name = ticket_repos(state, t).into_iter().next();
            pending.push(build_item(t, repo_name));
            continue;
        }

        let run = latest_run_for(&t.gid);
        let pr = latest_pr_for_ticket(state, &t.gid);
        let repo_name = run
            .map(|r| r.repo.clone())
            .filter(|s| !s.is_empty())
            .or_else(|| pr.map(|p| p.repo.clone()).filter(|s| !s.is_empty()))
            .or_else(|| ticket_repos(state, t).into_iter().next());

        let item = build_item(t, repo_name.clone());

        if matches!(stage, "dispatched" | "in_progress" | "blocked") {
            if stage == "blocked" {
                let why = if item
                    .ws_comment
                    .as_deref()
                    .is_some_and(|c| c.contains("고친 뒤에도"))
                {
                    "재작업 상한"
                } else {
                    "막힘"
                };
                attention.push(OfficeAttentionFlag {
                    gid: t.gid.clone(),
                    key: t.key.clone(),
                    reason: why.to_string(),
                });
            }
            if run.is_some() {
                active_benches.push(item.clone());
            }
            if let Some(rn) = repo_name.as_deref()
                && let Some(&idx) = repo_map.get(rn)
            {
                repo_lines[idx].working.push(item);
            } else if run.is_none() {
                stray.push(item);
            }
            continue;
        }

        let bucket = match stage {
            "agent_done" | "pr_open" | "reviewed" | "approving" | "rework" | "conflict" => {
                Some(OfficeStageBucket::Review)
            }
            "milestone" | "ms_hold" => Some(OfficeStageBucket::Milestone),
            "collecting" | "staged" | "merged" | "deploying" => Some(OfficeStageBucket::Deploy),
            _ => None,
        };
        let Some(bucket) = bucket else {
            continue;
        };

        if stage == "conflict" {
            attention.push(OfficeAttentionFlag {
                gid: t.gid.clone(),
                key: t.key.clone(),
                reason: "충돌".to_string(),
            });
        }

        if let Some(rn) = repo_name.as_deref()
            && let Some(&idx) = repo_map.get(rn)
        {
            if stage == "rework"
                && repo_lines[idx].max_rework > 0
                && item.rework_count >= repo_lines[idx].max_rework
            {
                attention.push(OfficeAttentionFlag {
                    gid: t.gid.clone(),
                    key: t.key.clone(),
                    reason: "재작업 상한".to_string(),
                });
            }
            match bucket {
                OfficeStageBucket::Review => repo_lines[idx].review.push(item),
                OfficeStageBucket::Milestone => repo_lines[idx].milestone.push(item),
                OfficeStageBucket::Deploy => repo_lines[idx].deploy.push(item),
                _ => {}
            }
        } else {
            stray.push(item);
        }
    }

    active_benches.sort_by(|a, b| a.started_at.cmp(&b.started_at));

    let live_release = state
        .releases
        .iter()
        .any(|r| LIVE_RELEASE_STATUSES.contains(&r.status.as_str()));
    let latest_rel = state.releases.first();
    let latest_rel_at = latest_rel.and_then(|r| {
        r.finished_at
            .clone()
            .or_else(|| r.started_at.clone())
            .or_else(|| r.requested_at.clone())
    });
    let recent_release_failure = latest_rel
        .filter(|rel| matches!(rel.status.as_str(), "failed" | "aborted"))
        .filter(|_| {
            latest_rel_at
                .as_deref()
                .and_then(|ts| DateTime::parse_from_rfc3339(ts).ok())
                .map(|dt| (Utc::now() - dt.with_timezone(&Utc)).num_seconds() < 86_400)
                .unwrap_or(false)
        });
    let release_crew = if state.meta.release_hold {
        OfficeCrewStatus {
            key: "release",
            name: "출하",
            status: "off",
            note: "보류".to_string(),
            last_run_at: latest_rel_at,
        }
    } else if live_release {
        OfficeCrewStatus {
            key: "release",
            name: "출하",
            status: "run",
            note: "출하 중".to_string(),
            last_run_at: latest_rel_at,
        }
    } else if let Some(rel) = recent_release_failure {
        OfficeCrewStatus {
            key: "release",
            name: "출하",
            status: "fail",
            note: format!("{} 실패", rel.repo),
            last_run_at: latest_rel_at,
        }
    } else {
        OfficeCrewStatus {
            key: "release",
            name: "출하",
            status: "skip",
            note: if state.meta.next_release_at.is_empty() {
                "대기".to_string()
            } else {
                format!("다음 {}", state.meta.next_release_at)
            },
            last_run_at: latest_rel_at,
        }
    };

    let crew = vec![
        crew_from_automations(automations, "dispatch", "배차"),
        crew_from_automations(automations, "review", "리뷰"),
        crew_from_automations(automations, "diff", "staging diff"),
        release_crew,
        crew_from_automations(automations, "cleanup", "정리"),
    ];

    OfficeScene {
        max_runs,
        release_hold: state.meta.release_hold,
        next_release_at: state.meta.next_release_at.clone(),
        pending,
        active_benches,
        repo_lines,
        stray,
        attention,
        crew,
    }
}

// ------------------------------------------------------------ Monitoring Roles

/// Monitoring log role filters matching `web/src/lib.ts` (`ROLES`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MonitoringRole {
    Dispatch,
    Deploy,
    Cleanup,
}

impl MonitoringRole {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Dispatch => "배차 담당",
            Self::Deploy => "배포 담당",
            Self::Cleanup => "청소부",
        }
    }

    pub const fn kinds(self) -> &'static [&'static str] {
        match self {
            Self::Dispatch => &[
                "tagged",
                "assign",
                "dispatch",
                "adopt",
                "rework",
                "rework_cap",
                "conflict_rework",
                "unblock",
                "abandoned",
                "agent_exit",
                "agent_limit",
                "agent_stalled",
                "agent_timeout",
                "violation",
                "asana_write",
            ],
            Self::Deploy => &["approve", "merge", "deploy", "release", "diff"],
            Self::Cleanup => &["cleanup"],
        }
    }
}

fn is_word_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn starts_with_word(s: &str, word: &str) -> bool {
    let Some(rest) = s.strip_prefix(word) else {
        return false;
    };
    rest.bytes().next().is_none_or(|b| !is_word_char(b))
}

fn starts_with_cmd_containing(s: &str, needle: &str) -> bool {
    let Some(rest) = s.strip_prefix("cmd_") else {
        return false;
    };
    let word_len = rest.bytes().take_while(|b| is_word_char(*b)).count();
    rest[..word_len].contains(needle)
}

fn starts_with_cmd_word(s: &str, suffix: &str) -> bool {
    let Some(rest) = s.strip_prefix("cmd_") else {
        return false;
    };
    let word_len = rest.bytes().take_while(|b| is_word_char(*b)).count();
    rest[..word_len].ends_with(suffix)
}

/// Returns true if an event belongs to the given monitoring role (`ofRole` in `web/src/lib.ts`).
pub fn event_matches_role(role: MonitoringRole, event: &EventRow) -> bool {
    if role.kinds().contains(&event.kind.as_str()) {
        return true;
    }
    if event.kind != "error" {
        return false;
    }
    let msg = event.message.as_str();
    match role {
        MonitoringRole::Dispatch => {
            starts_with_cmd_containing(msg, "dispatch")
                || msg.contains("github issues")
                || msg.contains("worktree create failed")
                || msg.contains("launch failed")
        }
        MonitoringRole::Deploy => {
            starts_with_cmd_word(msg, "diff")
                || starts_with_word(msg, "approvals")
                || starts_with_word(msg, "track")
                || starts_with_word(msg, "release")
                || starts_with_word(msg, "deploy")
                || starts_with_word(msg, "deploys")
                || msg.contains("staging merge failed")
        }
        MonitoringRole::Cleanup => {
            starts_with_cmd_word(msg, "cleanup") || starts_with_word(msg, "cleanup")
        }
    }
}

/// Returns true if an automation name matches the given monitoring role (`ROLES[role].re`).
pub fn automation_matches_role(role: MonitoringRole, name: &str) -> bool {
    let lower = name.to_lowercase();
    match role {
        MonitoringRole::Dispatch => lower.contains("dispatch"),
        MonitoringRole::Deploy => {
            lower.contains("staging") || lower.contains("deploy") || lower.contains("release")
        }
        MonitoringRole::Cleanup => lower.contains("cleanup"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn synthetic_history_rows(scope_count: usize, total_rows: usize) -> Vec<ConfigHistoryRow> {
        let base = Utc.with_ymd_and_hms(2026, 12, 15, 12, 0, 0).unwrap();
        let scopes: Vec<String> = (0..scope_count)
            .map(|i| match i {
                0 => "global".to_string(),
                n if n <= 12 => format!("repo-{n:02}"),
                n => format!("project:proj-{n:02}"),
            })
            .collect();
        (0..total_rows)
            .map(|idx| {
                let ts = (base - Duration::days(idx as i64)).to_rfc3339();
                ConfigHistoryRow {
                    id: (total_rows - idx) as i64,
                    ts,
                    actor: if idx % 2 == 0 {
                        "dashboard".to_string()
                    } else {
                        "cli".to_string()
                    },
                    scope: scopes[idx % scope_count].clone(),
                    key: format!("key_{idx:03}"),
                    old: json!(idx),
                    new: json!(idx + 1),
                }
            })
            .collect()
    }

    #[test]
    fn config_history_supports_all_25_scopes_300_rows_pagination_and_custom_date_range() {
        let rows = synthetic_history_rows(25, 300);
        let now = Utc.with_ymd_and_hms(2026, 12, 15, 12, 0, 0).unwrap();

        // 1. All 25 scopes are accessible without the old 12-scope cap.
        let all_scopes = available_config_history_scopes(&rows, ConfigHistoryKind::All, "", "");
        assert_eq!(all_scopes.len(), 25);
        assert!(all_scopes.contains(&"project:proj-24".to_string()));

        // Scope search narrows scopes cleanly while preserving case-insensitive matching.
        let searched =
            available_config_history_scopes(&rows, ConfigHistoryKind::All, "", "PROJ-24");
        assert_eq!(searched, vec!["project:proj-24".to_string()]);

        // Selecting the 25th scope filters rows accurately.
        let scope_filtered = filter_config_history(
            &rows,
            &ConfigHistoryFilter {
                scope: "project:proj-24".to_string(),
                ..Default::default()
            },
            now,
        );
        assert_eq!(scope_filtered.len(), 12);
        assert!(scope_filtered.iter().all(|r| r.scope == "project:proj-24"));

        // 2. All 300 rows (including >200 historical rows) are reachable via pagination.
        let all_shown = filter_config_history(&rows, &ConfigHistoryFilter::default(), now);
        assert_eq!(all_shown.len(), 300);
        let page5 = paginate_config_history(&all_shown, 4, CONFIG_HISTORY_PAGE_SIZE);
        assert_eq!(page5.total_pages, 6);
        assert_eq!(page5.start_index, 200);
        assert_eq!(page5.end_index, 250);
        assert_eq!(page5.rows[0].key, "key_200");
        assert!(page5.has_prev());
        assert!(page5.has_next());

        let last_page = paginate_config_history(&all_shown, 99, CONFIG_HISTORY_PAGE_SIZE);
        assert_eq!(last_page.page, 5);
        assert_eq!(last_page.start_index, 250);
        assert_eq!(last_page.end_index, 300);
        assert_eq!(last_page.rows.last().unwrap().key, "key_299");
        assert!(!last_page.has_next());

        // 3. Inclusive YYYY-MM-DD start/end date range filter.
        // Row idx 10 -> 2026-12-05, idx 20 -> 2026-11-25 (11 rows inclusive: idx 10..=20).
        let date_filtered = filter_config_history(
            &rows,
            &ConfigHistoryFilter {
                date_from: "2026-11-25".to_string(),
                date_to: "2026-12-05".to_string(),
                ..Default::default()
            },
            now,
        );
        assert_eq!(date_filtered.len(), 11);
        assert_eq!(date_filtered.first().unwrap().key, "key_010");
        assert_eq!(date_filtered.last().unwrap().key, "key_020");

        // Partial/invalid date input is ignored gracefully rather than dropping all rows.
        let partial_date = filter_config_history(
            &rows,
            &ConfigHistoryFilter {
                date_from: "2026-11".to_string(),
                ..Default::default()
            },
            now,
        );
        assert_eq!(partial_date.len(), 300);
    }

    #[test]
    fn monitoring_role_filters_events_and_automations() {
        let ev = |kind: &str, message: &str| EventRow {
            id: 1,
            ts: "2026-12-29T00:00:00Z".to_string(),
            kind: kind.to_string(),
            ticket_gid: None,
            actor: None,
            message: message.to_string(),
            data_json: None,
            run_id: None,
            tick_id: None,
        };

        // Dispatch kinds and error patterns
        assert!(event_matches_role(MonitoringRole::Dispatch, &ev("dispatch", "started")));
        assert!(event_matches_role(MonitoringRole::Dispatch, &ev("agent_timeout", "timed out")));
        assert!(event_matches_role(MonitoringRole::Dispatch, &ev("asana_write", "ok")));
        assert!(event_matches_role(MonitoringRole::Dispatch, &ev("error", "cmd_dispatch failed")));
        assert!(event_matches_role(MonitoringRole::Dispatch, &ev("error", "worktree create failed: x")));
        assert!(event_matches_role(MonitoringRole::Dispatch, &ev("error", "launch failed: x")));
        assert!(event_matches_role(MonitoringRole::Dispatch, &ev("error", "github issues 500")));
        assert!(!event_matches_role(MonitoringRole::Dispatch, &ev("stage", "noisy")));
        assert!(!event_matches_role(MonitoringRole::Dispatch, &ev("cleanup", "removed worktree")));

        // Deploy kinds and error patterns (anchored to avoid cleanup mentioning deploy.yml)
        assert!(event_matches_role(MonitoringRole::Deploy, &ev("approve", "approved")));
        assert!(event_matches_role(MonitoringRole::Deploy, &ev("merge", "merged")));
        assert!(event_matches_role(MonitoringRole::Deploy, &ev("deploy", "deployed")));
        assert!(event_matches_role(MonitoringRole::Deploy, &ev("release", "released")));
        assert!(event_matches_role(MonitoringRole::Deploy, &ev("diff", "diff updated")));
        assert!(event_matches_role(MonitoringRole::Deploy, &ev("error", "cmd_diff failed")));
        assert!(event_matches_role(MonitoringRole::Deploy, &ev("error", "staging merge failed: conflict")));
        assert!(event_matches_role(MonitoringRole::Deploy, &ev("error", "deploys failed")));
        assert!(!event_matches_role(MonitoringRole::Deploy, &ev("error", "cleanup touched deploy.yml")));
        assert!(!event_matches_role(MonitoringRole::Deploy, &ev("error", "deployer helper")));

        // Cleanup kinds and error patterns
        assert!(event_matches_role(MonitoringRole::Cleanup, &ev("cleanup", "pruned")));
        assert!(event_matches_role(MonitoringRole::Cleanup, &ev("error", "cmd_cleanup failed")));
        assert!(event_matches_role(MonitoringRole::Cleanup, &ev("error", "cleanup: permission denied")));
        assert!(!event_matches_role(MonitoringRole::Cleanup, &ev("error", "cmd_dispatch failed")));
        assert!(!event_matches_role(MonitoringRole::Cleanup, &ev("error", "cleanupper")));

        // Automation name matching
        assert!(automation_matches_role(MonitoringRole::Dispatch, "ticket-pilot-dispatch"));
        assert!(!automation_matches_role(MonitoringRole::Dispatch, "ticket-pilot-cleanup"));
        assert!(automation_matches_role(MonitoringRole::Deploy, "ticket-pilot-staging"));
        assert!(automation_matches_role(MonitoringRole::Deploy, "ticket-pilot-deploy"));
        assert!(automation_matches_role(MonitoringRole::Deploy, "ticket-pilot-release"));
        assert!(!automation_matches_role(MonitoringRole::Deploy, "ticket-pilot-dispatch"));
        assert!(automation_matches_role(MonitoringRole::Cleanup, "ticket-pilot-cleanup"));
        assert!(!automation_matches_role(MonitoringRole::Cleanup, "ticket-pilot-review"));
    }
}
