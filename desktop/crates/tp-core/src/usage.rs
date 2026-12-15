use chrono::{DateTime, Local, TimeZone, Utc};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct UsageWindow {
    pub utilization: f64,
    pub resets_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ClaudeUsage {
    pub five_hour: Option<UsageWindow>,
    pub seven_day: Option<UsageWindow>,
    pub fetched_at: Option<String>,
    pub checked_at: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct CodexWindow {
    pub window: String,
    #[serde(rename = "windowDurationMins")]
    pub window_duration_mins: Option<i64>,
    #[serde(rename = "remainingPercent")]
    pub remaining_percent: Option<f64>,
    #[serde(rename = "resetAt")]
    pub reset_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct CodexBucket {
    pub id: String,
    pub name: String,
    pub windows: Vec<CodexWindow>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct CodexUsage {
    pub buckets: Vec<CodexBucket>,
    pub fetched_at: Option<String>,
    pub checked_at: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct AntigravityLimit {
    pub name: String,
    pub used: Option<f64>,
    pub remaining: Option<f64>,
    pub reset_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct AntigravityGroup {
    pub name: String,
    pub limits: Vec<AntigravityLimit>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct AntigravityUsage {
    pub groups: Vec<AntigravityGroup>,
    pub error: Option<String>,
}

/// Response from `GET /api/agents/usage`.
/// Tools without an installed, authenticated CLI are omitted (`None`).
/// When present with JSON `null`, the field is `Some(None)` so the row renders an empty bar
/// just like the web `UsageCard` (`claude !== undefined`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct AgentUsage {
    #[serde(
        default,
        deserialize_with = "deserialize_present_nullable",
        skip_serializing_if = "Option::is_none"
    )]
    pub claude: Option<Option<ClaudeUsage>>,
    #[serde(
        default,
        deserialize_with = "deserialize_present_nullable",
        skip_serializing_if = "Option::is_none"
    )]
    pub codex: Option<Option<CodexUsage>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agy: Option<AntigravityUsage>,
}

fn deserialize_present_nullable<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Ok(Some(Option::<T>::deserialize(deserializer)?))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UsageMeterTone {
    Normal,
    Warning,
    Danger,
}

#[derive(Debug, Clone, PartialEq)]
pub struct UsageMeterView {
    pub id: String,
    pub label: String,
    pub used_percent: Option<f64>,
    pub reset_label: Option<String>,
    pub tone: UsageMeterTone,
}

#[derive(Debug, Clone, PartialEq)]
pub struct UsageRowView {
    pub id: &'static str,
    pub name: &'static str,
    pub short_name: Option<&'static str>,
    pub meters: Vec<UsageMeterView>,
    pub note: String,
    pub tooltip: String,
}

pub fn usage_error_reason(code: &str) -> &str {
    match code {
        "no_token" => "Claude Code 토큰 없음",
        "token_expired" => "Claude Code 토큰 만료",
        "unauthorized" => "토큰 거부(401)",
        "network" => "네트워크 오류",
        "bad_response" => "응답 형식 변경",
        "cli_missing" => "Codex CLI 없음",
        "login_required" => "Codex 로그인 필요",
        "unsupported" => "지원하지 않는 CLI 또는 계정",
        "unsupported_auth" => "현재 인증은 한도 조회 미지원",
        "timeout" => "조회 시간 초과",
        "account_changed" => "계정 변경 · 재조회 대기",
        "invalid_response" => "사용량 응답 확인 불가",
        "unavailable" => "사용량 조회 불가",
        other => other,
    }
}

fn parse_iso_timestamp_ms(raw: Option<&str>) -> Option<i64> {
    let text = raw?.trim();
    if text.is_empty() {
        return None;
    }
    DateTime::parse_from_rfc3339(text)
        .ok()
        .map(|dt| dt.timestamp_millis())
}

fn format_hhmm(raw: Option<&str>) -> String {
    let Some(ms) = parse_iso_timestamp_ms(raw) else {
        return String::new();
    };
    let Some(utc) = Utc.timestamp_millis_opt(ms).single() else {
        return String::new();
    };
    let local = utc.with_timezone(&Local);
    local.format("%H:%M").to_string()
}

fn format_reset_instant(reset_ms: Option<i64>, now_utc: DateTime<Utc>) -> Option<String> {
    let ms = reset_ms?;
    let reset_utc = Utc.timestamp_millis_opt(ms).single()?;
    let reset_local = reset_utc.with_timezone(&Local);
    let now_local = now_utc.with_timezone(&Local);
    if reset_local.date_naive() == now_local.date_naive() {
        Some(reset_local.format("%H:%M").to_string())
    } else {
        Some(format!(
            "{}/{} {}",
            reset_local.format("%-m"),
            reset_local.format("%-d"),
            reset_local.format("%H:%M")
        ))
    }
}

fn window_name(minutes: Option<i64>) -> String {
    let Some(m) = minutes.filter(|&v| v > 0) else {
        return "한도".to_string();
    };
    if m == 10_080 {
        return "주간".to_string();
    }
    if m % 1440 == 0 {
        return format!("{}일", m / 1440);
    }
    if m % 60 == 0 {
        return format!("{}시간", m / 60);
    }
    format!("{m}분")
}

fn is_excluded_agy_group(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.contains("claude") || lower.contains("gpt")
}

fn agy_label(name: &str) -> String {
    let lower = name.to_ascii_lowercase();
    if lower.contains("five hour")
        || lower.contains("5h")
        || lower.contains("5 h")
        || lower.contains("5hour")
    {
        return "5시간".to_string();
    }
    if lower.contains("week")
        || lower.contains("7d")
        || lower.contains("7 d")
        || lower.contains("7day")
    {
        return "7일".to_string();
    }
    if lower.contains("daily")
        || lower.contains("24h")
        || lower.contains("24 h")
        || lower.contains("1d")
        || lower.contains("1 d")
        || lower.contains("1day")
    {
        return "1일".to_string();
    }
    name.to_string()
}

fn agy_order(label: &str) -> u8 {
    match label {
        "5시간" => 0,
        "7일" => 1,
        _ => 2,
    }
}

fn meter_from(
    id: impl Into<String>,
    label: impl Into<String>,
    used: Option<f64>,
    reset_ms: Option<i64>,
    now: DateTime<Utc>,
) -> UsageMeterView {
    let clamped = used
        .filter(|v| v.is_finite())
        .map(|v| v.clamp(0.0, 100.0));
    let tone = match clamped {
        Some(v) if v >= 95.0 => UsageMeterTone::Danger,
        Some(v) if v >= 80.0 => UsageMeterTone::Warning,
        _ => UsageMeterTone::Normal,
    };
    UsageMeterView {
        id: id.into(),
        label: label.into(),
        used_percent: clamped,
        reset_label: format_reset_instant(reset_ms, now),
        tone,
    }
}

fn is_stale(
    fetched_at: Option<&str>,
    error: Option<&str>,
    now: DateTime<Utc>,
) -> bool {
    let Some(fetched_ms) = parse_iso_timestamp_ms(fetched_at) else {
        return false;
    };
    if error.is_some_and(|e| !e.is_empty()) {
        return true;
    }
    now.timestamp_millis().saturating_sub(fetched_ms) > 15 * 60 * 1000
}

fn build_tip(
    label: &str,
    fetched_at: Option<&str>,
    checked_at: Option<&str>,
    error: Option<&str>,
    meters: &[UsageMeterView],
) -> String {
    let meter_desc = meters
        .iter()
        .map(|m| {
            let reset = m.reset_label.as_deref().unwrap_or("?");
            format!("{} {reset} 리셋", m.label)
        })
        .collect::<Vec<_>>()
        .join(" · ");
    let mut parts = vec![format!("{label} {meter_desc}")];
    if fetched_at.is_some_and(|s| !s.is_empty()) {
        parts.push(format!("마지막 확인 {}", format_hhmm(checked_at)));
    } else {
        parts.push("아직 확인 전".to_string());
    }
    if let Some(err) = error.filter(|e| !e.is_empty()) {
        parts.push(usage_error_reason(err).to_string());
    }
    parts.join(" · ")
}

/// Convert `AgentUsage` into display rows matching `web/src/components/UsageCard.tsx`.
pub fn build_usage_card_rows(usage: &AgentUsage, now: DateTime<Utc>) -> Vec<UsageRowView> {
    let mut rows = Vec::new();

    if let Some(claude_opt) = &usage.claude {
        let claude = claude_opt.as_ref();
        let meters = vec![
            meter_from(
                "5h",
                "5시간",
                claude.and_then(|c| c.five_hour.as_ref().map(|w| w.utilization)),
                parse_iso_timestamp_ms(
                    claude.and_then(|c| c.five_hour.as_ref().and_then(|w| w.resets_at.as_deref())),
                ),
                now,
            ),
            meter_from(
                "7d",
                "7일",
                claude.and_then(|c| c.seven_day.as_ref().map(|w| w.utilization)),
                parse_iso_timestamp_ms(
                    claude.and_then(|c| c.seven_day.as_ref().and_then(|w| w.resets_at.as_deref())),
                ),
                now,
            ),
        ];
        let fetched_at = claude.and_then(|c| c.fetched_at.as_deref());
        let checked_at = claude.and_then(|c| c.checked_at.as_deref());
        let error = claude.and_then(|c| c.error.as_deref());
        let note = if is_stale(fetched_at, error, now) {
            format!("확인 {}", format_hhmm(checked_at))
        } else if let Some(err) = error.filter(|e| !e.is_empty()) {
            usage_error_reason(err).to_string()
        } else {
            String::new()
        };
        let tooltip = build_tip("Claude", fetched_at, checked_at, error, &meters);
        rows.push(UsageRowView {
            id: "claude",
            name: "Claude",
            short_name: None,
            meters,
            note,
            tooltip,
        });
    }

    if let Some(codex_opt) = &usage.codex {
        let codex = codex_opt.as_ref();
        let raw_windows: Vec<CodexWindow> = codex
            .map(|c| {
                c.buckets
                    .iter()
                    .flat_map(|b| b.windows.iter().cloned())
                    .collect()
            })
            .unwrap_or_default();
        let windows = if raw_windows.is_empty() {
            vec![
                CodexWindow {
                    window: "primary".to_string(),
                    window_duration_mins: Some(300),
                    remaining_percent: None,
                    reset_at: None,
                },
                CodexWindow {
                    window: "secondary".to_string(),
                    window_duration_mins: Some(10_080),
                    remaining_percent: None,
                    reset_at: None,
                },
            ]
        } else {
            raw_windows
        };
        let meters: Vec<UsageMeterView> = windows
            .into_iter()
            .take(2)
            .map(|w| {
                let used = w.remaining_percent.map(|rem| 100.0 - rem);
                let reset_ms = w.reset_at.map(|secs| secs * 1000);
                meter_from(w.window, window_name(w.window_duration_mins), used, reset_ms, now)
            })
            .collect();
        let fetched_at = codex.and_then(|c| c.fetched_at.as_deref());
        let checked_at = codex.and_then(|c| c.checked_at.as_deref());
        let error = codex.and_then(|c| c.error.as_deref());
        let note = if is_stale(fetched_at, error, now) {
            format!("확인 {}", format_hhmm(checked_at))
        } else if let Some(err) = error.filter(|e| !e.is_empty()) {
            usage_error_reason(err).to_string()
        } else {
            String::new()
        };
        let tooltip = build_tip("Codex", fetched_at, checked_at, error, &meters);
        rows.push(UsageRowView {
            id: "codex",
            name: "Codex",
            short_name: None,
            meters,
            note,
            tooltip,
        });
    }

    if let Some(agy) = &usage.agy {
        struct AgyEntry {
            id: String,
            label: String,
            used: Option<f64>,
            remaining: Option<f64>,
            reset_ms: Option<i64>,
        }
        let mut entries: Vec<AgyEntry> = agy
            .groups
            .iter()
            .filter(|g| !is_excluded_agy_group(&g.name))
            .flat_map(|g| {
                g.limits.iter().enumerate().map(move |(i, lim)| AgyEntry {
                    id: format!("{}:{}:{i}", g.name, lim.name),
                    label: agy_label(&lim.name),
                    used: lim.used,
                    remaining: lim.remaining,
                    reset_ms: parse_iso_timestamp_ms(lim.reset_at.as_deref()),
                })
            })
            .collect();
        entries.sort_by_key(|e| agy_order(&e.label));
        entries.truncate(2);

        let agy_error = agy
            .error
            .as_deref()
            .filter(|e| !e.is_empty())
            .map(|e| {
                let r = usage_error_reason(e);
                if r == e { "사용량 조회 불가" } else { r }.to_string()
            })
            .unwrap_or_default();

        let (meters, tooltip) = if entries.is_empty() {
            let m = vec![meter_from("limit", "한도", None, None, now)];
            let tip = if agy_error.is_empty() {
                "Antigravity · 한도 ? 리셋".to_string()
            } else {
                format!("Antigravity · {agy_error}")
            };
            (m, tip)
        } else {
            let desc = entries
                .iter()
                .map(|e| {
                    let mut segs = vec![e.label.clone()];
                    if let Some(rem) = e.remaining {
                        segs.push(format!("잔여 {}", rem.round() as i64));
                    }
                    let reset = format_reset_instant(e.reset_ms, now).unwrap_or_else(|| "?".to_string());
                    segs.push(format!("{reset} 리셋"));
                    segs.join(" ")
                })
                .collect::<Vec<_>>()
                .join(" · ");
            let mut parts = vec![format!("Antigravity {desc}")];
            if !agy_error.is_empty() {
                parts.push(agy_error.clone());
            }
            let ms = entries
                .into_iter()
                .map(|e| meter_from(e.id, e.label, e.used, e.reset_ms, now))
                .collect();
            (ms, parts.join(" · "))
        };

        rows.push(UsageRowView {
            id: "agy",
            name: "Antigravity",
            short_name: Some("agy"),
            meters,
            note: agy_error,
            tooltip,
        });
    }

    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_claude_codex_and_agy_usage_rows() {
        let json = r#"{
            "claude": {
                "five_hour": { "utilization": 42.4, "resets_at": "2026-12-15T20:00:00Z" },
                "seven_day": { "utilization": 83.2, "resets_at": "2026-12-20T00:00:00Z" },
                "fetched_at": "2026-12-15T17:15:00Z",
                "checked_at": "2026-12-15T17:15:00Z",
                "error": null
            },
            "codex": {
                "buckets": [{
                    "id": "default",
                    "name": "Default",
                    "windows": [
                        { "window": "primary", "windowDurationMins": 300, "remainingPercent": 4.0, "resetAt": 1797364800 },
                        { "window": "secondary", "windowDurationMins": 10080, "remainingPercent": 60.0, "resetAt": 1797897600 }
                    ]
                }],
                "fetched_at": "2026-12-15T17:15:00Z",
                "checked_at": "2026-12-15T17:15:00Z",
                "error": null
            },
            "agy": {
                "groups": [
                    { "name": "Claude Opus", "limits": [{ "name": "5h", "used": 99.0, "remaining": 1.0, "reset_at": null }] },
                    { "name": "Gemini", "limits": [
                        { "name": "Weekly", "used": 25.0, "remaining": 75.0, "reset_at": "2026-12-20T00:00:00Z" },
                        { "name": "Five Hour", "used": 50.0, "remaining": 50.0, "reset_at": "2026-12-15T20:00:00Z" }
                    ]}
                ]
            }
        }"#;
        let usage: AgentUsage = serde_json::from_str(json).expect("parse usage");
        let now = DateTime::parse_from_rfc3339("2026-12-15T17:20:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let rows = build_usage_card_rows(&usage, now);
        assert_eq!(rows.len(), 3);

        assert_eq!(rows[0].name, "Claude");
        assert_eq!(rows[0].meters[0].label, "5시간");
        assert_eq!(rows[0].meters[0].used_percent, Some(42.4));
        assert_eq!(rows[0].meters[0].tone, UsageMeterTone::Normal);
        assert_eq!(rows[0].meters[1].label, "7일");
        assert_eq!(rows[0].meters[1].tone, UsageMeterTone::Warning);

        assert_eq!(rows[1].name, "Codex");
        assert_eq!(rows[1].meters[0].label, "5시간");
        assert_eq!(rows[1].meters[0].used_percent, Some(96.0));
        assert_eq!(rows[1].meters[0].tone, UsageMeterTone::Danger);
        assert_eq!(rows[1].meters[1].label, "주간");
        assert_eq!(rows[1].meters[1].used_percent, Some(40.0));

        assert_eq!(rows[2].name, "Antigravity");
        assert_eq!(rows[2].short_name, Some("agy"));
        assert_eq!(rows[2].meters.len(), 2);
        // Sorted 5시간 before 7일, Claude group excluded
        assert_eq!(rows[2].meters[0].label, "5시간");
        assert_eq!(rows[2].meters[0].used_percent, Some(50.0));
        assert_eq!(rows[2].meters[1].label, "7일");
        assert_eq!(rows[2].meters[1].used_percent, Some(25.0));
    }

    #[test]
    fn handles_null_and_omitted_tools_and_error_reasons() {
        let json = r#"{"claude": null, "codex": {"error": "login_required"}}"#;
        let usage: AgentUsage = serde_json::from_str(json).expect("parse");
        let now = Utc::now();
        let rows = build_usage_card_rows(&usage, now);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].name, "Claude");
        assert_eq!(rows[0].meters[0].used_percent, None);
        assert_eq!(rows[1].name, "Codex");
        assert_eq!(rows[1].note, "Codex 로그인 필요");
    }
}
