use crate::capabilities::{
    CapabilityReport, EvaluateCapabilitiesOptions, evaluate_server_capabilities,
};
use crate::client::TpClient;
use crate::error::CoreError;
use crate::profile::{ApiClientConfig, ProfileColor, ServerProfile};
use crate::types::{
    ChatReadAllItem, ChatReadAllRequest, DashboardStreamEvent, InboxItem, InboxNotification,
    InboxResponse, NotificationPriority, NotificationSummary,
};
use chrono::DateTime;
use futures_util::future::join_all;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::{Mutex, RwLock, watch};
use tokio::task::JoinHandle;
use url::Url;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProfileConnectionStatus {
    Idle,
    Loading,
    Online,
    Offline,
    Unauthorized,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProfileInboxBadge {
    pub urgent: usize,
    pub action: usize,
    pub info: usize,
    pub actionable: usize,
    pub chat_unread: i64,
    pub chat_threads: usize,
    pub total_badge_count: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileInboxState {
    pub profile_id: String,
    pub status: ProfileConnectionStatus,
    pub data: Option<InboxResponse>,
    pub badge: ProfileInboxBadge,
    pub error: String,
    pub updated_at_ms: Option<u64>,
    pub stream_connected: bool,
}

impl ProfileInboxState {
    pub fn empty(
        profile_id: impl Into<String>,
        status: ProfileConnectionStatus,
        error: impl Into<String>,
    ) -> Self {
        Self {
            profile_id: profile_id.into(),
            status,
            data: None,
            badge: ProfileInboxBadge::default(),
            error: error.into(),
            updated_at_ms: None,
            stream_connected: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InboxPriorityFilter {
    #[default]
    All,
    Urgent,
    Action,
    Info,
    Chat,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InboxFilter {
    pub priority: InboxPriorityFilter,
    pub kind: String,
}

impl Default for InboxFilter {
    fn default() -> Self {
        Self {
            priority: InboxPriorityFilter::All,
            kind: "all".to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnifiedInboxNotification {
    pub notification: InboxNotification,
    pub resolved_priority: NotificationPriority,
    pub profile_id: String,
    pub profile_name: String,
    pub profile_color: ProfileColor,
    pub profile_host: String,
    pub composite_key: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnifiedInboxChatItem {
    pub item: InboxItem,
    pub profile_id: String,
    pub profile_name: String,
    pub profile_color: ProfileColor,
    pub profile_host: String,
    pub composite_key: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnifiedProfileStatusSummary {
    pub profile: ServerProfile,
    pub status: ProfileConnectionStatus,
    pub error: String,
    pub badge: ProfileInboxBadge,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InboxKindChip {
    pub kind: String,
    pub label: String,
    pub count: usize,
    pub priority: NotificationPriority,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InboxScope {
    Current,
    #[default]
    All,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InboxTarget {
    Alert {
        profile_id: String,
        alert_id: i64,
        href: String,
        ticket_gid: Option<String>,
        ticket_key: Option<String>,
    },
    Chat {
        profile_id: String,
        conversation_id: String,
        project_id: String,
        last_id: i64,
    },
}

impl InboxTarget {
    pub fn profile_id(&self) -> &str {
        match self {
            Self::Alert { profile_id, .. } | Self::Chat { profile_id, .. } => profile_id,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InboxDestination {
    BoardTicket {
        ticket_gid: Option<String>,
        ticket_key: Option<String>,
        project_id: Option<String>,
        hash: String,
    },
    Chat {
        project_id: String,
        conversation_id: Option<String>,
        hash: String,
    },
    WebRoute {
        tab: String,
        sub: String,
        hash: String,
    },
    ExternalUrl(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenInboxItemPlan {
    pub switched_profile: bool,
    pub target_profile_id: String,
    pub destination: InboxDestination,
    pub external: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MultiProfileBatchReadError {
    pub profile_id: String,
    pub profile_name: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MultiProfileBatchReadResult {
    pub succeeded_profile_ids: Vec<String>,
    pub errors: Vec<MultiProfileBatchReadError>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileSwitcherEntry {
    pub profile: ServerProfile,
    pub status: ProfileConnectionStatus,
    pub error: String,
    pub status_label: Option<String>,
    pub badge: ProfileInboxBadge,
    pub badge_tooltip: String,
    pub compatibility: CapabilityReport,
    pub is_active: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProfileSwitcherSummary {
    pub active_id: Option<String>,
    pub entries: Vec<ProfileSwitcherEntry>,
    pub any_urgent: bool,
    pub other_total: i64,
    pub other_urgent: usize,
    pub active_report: Option<CapabilityReport>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MergedMultiInbox {
    pub summary: NotificationSummary,
    pub chat_count: usize,
    pub chat_unread: i64,
    pub total_all: usize,
    pub urgent_alerts: Vec<UnifiedInboxNotification>,
    pub action_alerts: Vec<UnifiedInboxNotification>,
    pub info_alerts_all: Vec<UnifiedInboxNotification>,
    pub non_urgent_alerts: Vec<UnifiedInboxNotification>,
    pub kind_chips: Vec<InboxKindChip>,
    pub attention_alerts: Vec<UnifiedInboxNotification>,
    pub chat_items: Vec<UnifiedInboxChatItem>,
    pub all_chat_items: Vec<UnifiedInboxChatItem>,
    pub info_alerts: Vec<UnifiedInboxNotification>,
    pub auto_expand_info: bool,
    pub connected_profiles: Vec<UnifiedProfileStatusSummary>,
    pub unavailable_profiles: Vec<UnifiedProfileStatusSummary>,
    pub loading_profiles: Vec<UnifiedProfileStatusSummary>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MultiInboxProfileInput {
    pub profile: ServerProfile,
    pub token: Option<String>,
}

impl MultiInboxProfileInput {
    pub fn new(profile: ServerProfile, token: Option<String>) -> Self {
        Self {
            profile,
            token: token.and_then(|t| {
                let trimmed = t.trim();
                if trimmed.is_empty() {
                    None
                } else {
                    Some(trimmed.to_string())
                }
            }),
        }
    }

    pub fn has_token(&self) -> bool {
        self.token.is_some()
    }
}

const NOTIFICATION_KIND_ORDER: &[&str] = &[
    "blocked",
    "deploy_failed",
    "routine_failed",
    "update_failed",
    "ms_ready",
    "review_approved",
    "gardener_proposal",
    "deploy_done",
    "ms_status_skipped",
    "review_changes",
    "gardener_ticket",
    "routine_done",
    "update_skipped",
    "review",
    "deploy",
    "routine",
    "gardener",
];

pub fn notification_kind_label(kind: &str) -> String {
    let label = match kind.trim() {
        "blocked" => "답변 필요",
        "deploy_failed" => "배포 실패",
        "update_failed" => "업데이트 실패",
        "routine_failed" => "자동화 실패",
        "ms_ready" => "마일스톤",
        "review_approved" => "리뷰 승인",
        "gardener_proposal" => "정원사 제안",
        "deploy_done" => "배포 완료",
        "ms_status_skipped" => "마일스톤 상태 보류",
        "review_changes" => "리뷰 수정",
        "gardener_ticket" => "정원사 티켓",
        "routine_done" => "자동화 완료",
        "update_skipped" => "업데이트 건너뜀",
        "review" => "AI 리뷰",
        "deploy" => "배포",
        "routine" => "자동화",
        "gardener" => "정원사",
        "" => "알림",
        other => other,
    };
    label.to_string()
}

pub fn format_profile_badge_tooltip(badge: &ProfileInboxBadge) -> String {
    let mut parts = Vec::new();
    if badge.urgent > 0 {
        parts.push(format!("긴급 {}", badge.urgent));
    }
    if badge.action > 0 {
        parts.push(format!("조치 {}", badge.action));
    }
    if badge.chat_unread > 0 {
        parts.push(format!("채팅 {}", badge.chat_unread));
    }
    if parts.is_empty() && badge.info > 0 {
        parts.push(format!("참고 {}", badge.info));
    }
    parts.join(" · ")
}

pub fn is_external_http_url(href: &str) -> bool {
    let trimmed = href.trim().to_ascii_lowercase();
    trimmed.starts_with("http://") || trimmed.starts_with("https://")
}

pub fn sanitize_inbox_href(href: &str, fallback: &str) -> String {
    let trimmed = href.trim();
    if trimmed.is_empty() {
        return fallback.to_string();
    }
    if trimmed.starts_with('#') || is_external_http_url(trimmed) {
        return trimmed.to_string();
    }
    fallback.to_string()
}

fn decode_url_segment(segment: &str) -> String {
    Url::parse(&format!("http://placeholder.invalid/{segment}"))
        .ok()
        .and_then(|u| {
            u.path_segments()
                .and_then(|mut s| s.next().map(str::to_string))
        })
        .unwrap_or_else(|| segment.to_string())
}

pub fn resolve_inbox_destination(target: &InboxTarget) -> InboxDestination {
    match target {
        InboxTarget::Chat {
            project_id,
            conversation_id,
            ..
        } => InboxDestination::Chat {
            project_id: project_id.clone(),
            conversation_id: Some(conversation_id.clone()),
            hash: format!("#projects/{project_id}/chat/{conversation_id}"),
        },
        InboxTarget::Alert {
            href,
            ticket_gid,
            ticket_key,
            ..
        } => {
            let safe_href = sanitize_inbox_href(href, "#board");
            if is_external_http_url(&safe_href) {
                return InboxDestination::ExternalUrl(safe_href);
            }
            let route = safe_href.strip_prefix('#').unwrap_or(&safe_href);
            let mut parts = route.split('/');
            let tab = parts.next().unwrap_or("board");
            let segments: Vec<&str> = parts.collect();
            let sub = segments.join("/");

            if tab == "board" || tab == "tickets" {
                let key_from_sub = segments
                    .first()
                    .map(|s| decode_url_segment(s))
                    .filter(|s| !s.is_empty());
                return InboxDestination::BoardTicket {
                    ticket_gid: ticket_gid.clone(),
                    ticket_key: ticket_key.clone().or(key_from_sub),
                    project_id: None,
                    hash: safe_href,
                };
            }

            if tab == "projects" {
                let proj = segments
                    .first()
                    .map(|s| decode_url_segment(s))
                    .unwrap_or_default();
                let section = segments.get(1).copied().unwrap_or("");
                let item = segments
                    .get(2)
                    .map(|s| decode_url_segment(s))
                    .filter(|s| !s.is_empty());
                if section == "blocked" {
                    return InboxDestination::BoardTicket {
                        ticket_gid: item.or_else(|| ticket_gid.clone()),
                        ticket_key: ticket_key.clone(),
                        project_id: if proj.is_empty() { None } else { Some(proj) },
                        hash: safe_href,
                    };
                }
                if !proj.is_empty() && (section.is_empty() || section == "chat") {
                    return InboxDestination::Chat {
                        project_id: proj,
                        conversation_id: item,
                        hash: safe_href,
                    };
                }
            }

            InboxDestination::WebRoute {
                tab: tab.to_string(),
                sub,
                hash: safe_href,
            }
        }
    }
}

pub fn plan_open_inbox_item(
    target: &InboxTarget,
    active_profile_id: Option<&str>,
    profiles: &[ServerProfile],
) -> OpenInboxItemPlan {
    let destination = resolve_inbox_destination(target);
    let external = matches!(destination, InboxDestination::ExternalUrl(_));
    let target_profile_id = target.profile_id().to_string();
    let profile_exists = profiles.iter().any(|p| p.id == target_profile_id);
    let switched_profile =
        !external && profile_exists && active_profile_id != Some(target_profile_id.as_str());
    OpenInboxItemPlan {
        switched_profile,
        target_profile_id,
        destination,
        external,
    }
}

pub fn profile_web_url(profile: &ServerProfile, hash: Option<&str>) -> String {
    let base = profile.url.trim_end_matches('/');
    match hash.map(str::trim).filter(|s| !s.is_empty()) {
        Some(h) if h.starts_with('#') => format!("{base}/{h}"),
        Some(h) => format!("{base}/#{h}"),
        None => base.to_string(),
    }
}

pub fn summarize_profile_switcher(
    profiles: &[MultiInboxProfileInput],
    active_profile_id: Option<&str>,
    states: &HashMap<String, ProfileInboxState>,
    app_version: &str,
) -> ProfileSwitcherSummary {
    let resolved_active = active_profile_id
        .filter(|id| profiles.iter().any(|p| p.profile.id == *id))
        .or_else(|| profiles.first().map(|p| p.profile.id.as_str()))
        .map(str::to_string);

    let mut entries = Vec::with_capacity(profiles.len());
    let mut any_urgent = false;
    let mut other_total = 0i64;
    let mut other_urgent = 0usize;
    let mut active_report = None;

    for input in profiles {
        let profile = &input.profile;
        let is_active = resolved_active.as_deref() == Some(profile.id.as_str());
        let state = states.get(&profile.id);
        let status = state.map(|s| s.status).unwrap_or_else(|| {
            if is_profile_subscribable(profile, input.has_token()) {
                ProfileConnectionStatus::Idle
            } else {
                ProfileConnectionStatus::Unauthorized
            }
        });
        let error = state.map(|s| s.error.clone()).unwrap_or_else(|| {
            if status == ProfileConnectionStatus::Unauthorized {
                "로그인 필요".to_string()
            } else {
                String::new()
            }
        });
        let badge = state.map(|s| s.badge.clone()).unwrap_or_default();
        let badge_tooltip = format_profile_badge_tooltip(&badge);
        let status_label = match status {
            ProfileConnectionStatus::Offline => Some("오프라인".to_string()),
            ProfileConnectionStatus::Unauthorized => Some(if error == "인증 만료" {
                "인증 만료".to_string()
            } else {
                "로그인 필요".to_string()
            }),
            _ => None,
        };
        let compatibility = evaluate_server_capabilities(
            profile.meta.as_ref(),
            &EvaluateCapabilitiesOptions {
                is_remote: !profile.is_loopback(),
                meta_legacy: profile.meta_legacy,
                app_version: app_version.to_string(),
                ..EvaluateCapabilitiesOptions::default()
            },
        );
        if is_active {
            active_report = Some(compatibility.clone());
        }
        if status == ProfileConnectionStatus::Online {
            if badge.urgent > 0 {
                any_urgent = true;
            }
            if !is_active {
                other_total += badge.total_badge_count;
                other_urgent += badge.urgent;
            }
        }
        entries.push(ProfileSwitcherEntry {
            profile: profile.clone(),
            status,
            error,
            status_label,
            badge,
            badge_tooltip,
            compatibility,
            is_active,
        });
    }

    ProfileSwitcherSummary {
        active_id: resolved_active,
        entries,
        any_urgent,
        other_total,
        other_urgent,
        active_report,
    }
}

pub fn merge_scoped_inbox(
    scope: InboxScope,
    active_profile_id: Option<&str>,
    profiles: &[MultiInboxProfileInput],
    states: &HashMap<String, ProfileInboxState>,
    filter: &InboxFilter,
) -> MergedMultiInbox {
    match scope {
        InboxScope::All => merge_multi_profile_inbox(profiles, states, filter),
        InboxScope::Current => {
            let target: Vec<MultiInboxProfileInput> = active_profile_id
                .and_then(|id| profiles.iter().find(|p| p.profile.id == id))
                .or_else(|| profiles.first())
                .cloned()
                .into_iter()
                .collect();
            merge_multi_profile_inbox(&target, states, filter)
        }
    }
}

pub fn is_profile_subscribable(profile: &ServerProfile, has_token: bool) -> bool {
    has_token || profile.is_loopback()
}

/// Mirror backend `infer_notification_priority` when explicit priority is missing.
pub fn resolve_notification_priority(
    kind: &str,
    title: &str,
    explicit: Option<NotificationPriority>,
) -> NotificationPriority {
    if let Some(p) = explicit {
        return p;
    }
    let k = kind.trim();
    let tl = title.to_lowercase();
    if (k == "review" || k == "review_changes")
        && (title.contains("막힘") || tl.contains("blocked"))
    {
        return NotificationPriority::Urgent;
    }
    match k {
        "blocked" | "deploy_failed" | "update_failed" | "routine_failed" => {
            NotificationPriority::Urgent
        }
        "ms_ready" | "review_approved" | "gardener_proposal" => NotificationPriority::Action,
        "deploy_done" | "ms_status_skipped" | "review_changes" | "gardener_ticket"
        | "routine_done" | "update_skipped" => NotificationPriority::Info,
        "deploy" => {
            if title.contains("실패") || tl.contains("failed") || tl.contains("error") {
                NotificationPriority::Urgent
            } else {
                NotificationPriority::Info
            }
        }
        "routine" => {
            if title.contains("실패")
                || title.contains("시간 초과")
                || tl.contains("failed")
                || tl.contains("timeout")
            {
                NotificationPriority::Urgent
            } else {
                NotificationPriority::Info
            }
        }
        "review" => {
            if title.contains("승인") || tl.contains("approve") {
                NotificationPriority::Action
            } else {
                NotificationPriority::Info
            }
        }
        "gardener" => {
            if title.contains("제안") || title.contains("승인 대기") || tl.contains("proposal")
            {
                NotificationPriority::Action
            } else {
                NotificationPriority::Info
            }
        }
        _ => NotificationPriority::Info,
    }
}

pub fn summarize_profile_inbox(data: Option<&InboxResponse>) -> ProfileInboxBadge {
    let Some(data) = data else {
        return ProfileInboxBadge::default();
    };
    let mut urgent = 0usize;
    let mut action = 0usize;
    let mut info = 0usize;
    for alert in &data.notifications {
        match resolve_notification_priority(&alert.kind, &alert.title, alert.priority) {
            NotificationPriority::Urgent => urgent += 1,
            NotificationPriority::Action => action += 1,
            NotificationPriority::Info => info += 1,
        }
    }
    let chat_unread: i64 = data.items.iter().map(|i| i.unread.max(0)).sum();
    let chat_threads = data.items.len();
    let actionable = urgent + action;
    ProfileInboxBadge {
        urgent,
        action,
        info,
        actionable,
        chat_unread,
        chat_threads,
        total_badge_count: actionable as i64 + chat_unread,
    }
}

fn parse_ts_ms(raw: &str) -> i64 {
    DateTime::parse_from_rfc3339(raw)
        .map(|dt| dt.timestamp_millis())
        .unwrap_or(0)
}

fn compare_alerts_newest(
    a: &UnifiedInboxNotification,
    b: &UnifiedInboxNotification,
) -> std::cmp::Ordering {
    parse_ts_ms(&b.notification.ts)
        .cmp(&parse_ts_ms(&a.notification.ts))
        .then_with(|| b.notification.id.cmp(&a.notification.id))
        .then_with(|| a.composite_key.cmp(&b.composite_key))
}

fn compare_attention_alerts(
    a: &UnifiedInboxNotification,
    b: &UnifiedInboxNotification,
) -> std::cmp::Ordering {
    b.resolved_priority
        .rank()
        .cmp(&a.resolved_priority.rank())
        .then_with(|| compare_alerts_newest(a, b))
}

/// Merge online profiles' inbox data in priority & recency order while isolating offline/401 profiles.
pub fn merge_multi_profile_inbox(
    profiles: &[MultiInboxProfileInput],
    states: &HashMap<String, ProfileInboxState>,
    filter: &InboxFilter,
) -> MergedMultiInbox {
    let mut all_alerts: Vec<UnifiedInboxNotification> = Vec::new();
    let mut all_chats: Vec<UnifiedInboxChatItem> = Vec::new();
    let mut connected_profiles = Vec::new();
    let mut unavailable_profiles = Vec::new();
    let mut loading_profiles = Vec::new();
    let mut chat_unread: i64 = 0;

    for input in profiles {
        let profile = &input.profile;
        let state = states.get(&profile.id);
        let status = state.map(|s| s.status).unwrap_or_else(|| {
            if is_profile_subscribable(profile, input.has_token()) {
                ProfileConnectionStatus::Idle
            } else {
                ProfileConnectionStatus::Unauthorized
            }
        });
        let error = state.map(|s| s.error.clone()).unwrap_or_else(|| {
            if status == ProfileConnectionStatus::Unauthorized {
                "로그인 필요".to_string()
            } else {
                String::new()
            }
        });
        let badge = state.map(|s| s.badge.clone()).unwrap_or_default();

        let summary_entry = UnifiedProfileStatusSummary {
            profile: profile.clone(),
            status,
            error,
            badge,
        };

        if status == ProfileConnectionStatus::Offline
            || status == ProfileConnectionStatus::Unauthorized
        {
            unavailable_profiles.push(summary_entry);
            continue;
        }
        let Some(data) = state.and_then(|s| s.data.as_ref()) else {
            loading_profiles.push(summary_entry);
            continue;
        };
        if status != ProfileConnectionStatus::Online {
            loading_profiles.push(summary_entry);
            continue;
        }

        connected_profiles.push(summary_entry);
        let profile_name = profile.display_name().to_string();
        let profile_host = profile.host_label();

        for alert in &data.notifications {
            let resolved_priority =
                resolve_notification_priority(&alert.kind, &alert.title, alert.priority);
            all_alerts.push(UnifiedInboxNotification {
                notification: alert.clone(),
                resolved_priority,
                profile_id: profile.id.clone(),
                profile_name: profile_name.clone(),
                profile_color: profile.color,
                profile_host: profile_host.clone(),
                composite_key: format!("{}:n:{}", profile.id, alert.id),
            });
        }

        for item in &data.items {
            chat_unread += item.unread.max(0);
            all_chats.push(UnifiedInboxChatItem {
                item: item.clone(),
                profile_id: profile.id.clone(),
                profile_name: profile_name.clone(),
                profile_color: profile.color,
                profile_host: profile_host.clone(),
                composite_key: format!("{}:c:{}", profile.id, item.id),
            });
        }
    }

    let mut summary = NotificationSummary::default();
    for alert in &all_alerts {
        summary.total += 1;
        match alert.resolved_priority {
            NotificationPriority::Urgent => summary.urgent += 1,
            NotificationPriority::Action => summary.action += 1,
            NotificationPriority::Info => summary.info += 1,
        }
    }
    summary.actionable = summary.urgent + summary.action;

    let mut urgent_alerts: Vec<UnifiedInboxNotification> = all_alerts
        .iter()
        .filter(|a| a.resolved_priority == NotificationPriority::Urgent)
        .cloned()
        .collect();
    urgent_alerts.sort_by(compare_attention_alerts);

    let mut action_alerts: Vec<UnifiedInboxNotification> = all_alerts
        .iter()
        .filter(|a| a.resolved_priority == NotificationPriority::Action)
        .cloned()
        .collect();
    action_alerts.sort_by(compare_attention_alerts);

    let mut info_alerts_all: Vec<UnifiedInboxNotification> = all_alerts
        .iter()
        .filter(|a| a.resolved_priority == NotificationPriority::Info)
        .cloned()
        .collect();
    info_alerts_all.sort_by(compare_alerts_newest);

    let mut non_urgent_alerts: Vec<UnifiedInboxNotification> = all_alerts
        .iter()
        .filter(|a| a.resolved_priority != NotificationPriority::Urgent)
        .cloned()
        .collect();
    non_urgent_alerts.sort_by(compare_alerts_newest);

    let mut kind_map: HashMap<String, InboxKindChip> = HashMap::new();
    if filter.priority != InboxPriorityFilter::Chat {
        for alert in &all_alerts {
            let matches_priority = match filter.priority {
                InboxPriorityFilter::All => true,
                InboxPriorityFilter::Urgent => {
                    alert.resolved_priority == NotificationPriority::Urgent
                }
                InboxPriorityFilter::Action => {
                    alert.resolved_priority == NotificationPriority::Action
                }
                InboxPriorityFilter::Info => alert.resolved_priority == NotificationPriority::Info,
                InboxPriorityFilter::Chat => false,
            };
            if !matches_priority {
                continue;
            }
            kind_map
                .entry(alert.notification.kind.clone())
                .and_modify(|chip| {
                    chip.count += 1;
                    if alert.resolved_priority > chip.priority {
                        chip.priority = alert.resolved_priority;
                    }
                })
                .or_insert_with(|| InboxKindChip {
                    kind: alert.notification.kind.clone(),
                    label: notification_kind_label(&alert.notification.kind),
                    count: 1,
                    priority: alert.resolved_priority,
                });
        }
    }
    let mut kind_chips: Vec<InboxKindChip> = kind_map.into_values().collect();
    kind_chips.sort_by(|a, b| {
        let ai = NOTIFICATION_KIND_ORDER.iter().position(|k| *k == a.kind);
        let bi = NOTIFICATION_KIND_ORDER.iter().position(|k| *k == b.kind);
        match (ai, bi) {
            (Some(a_idx), Some(b_idx)) => a_idx.cmp(&b_idx),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => a.kind.cmp(&b.kind),
        }
    });

    let kind_filter = filter.kind.as_str();
    let matches_kind =
        |a: &UnifiedInboxNotification| kind_filter == "all" || a.notification.kind == kind_filter;

    let mut attention_alerts: Vec<UnifiedInboxNotification> = match filter.priority {
        InboxPriorityFilter::All | InboxPriorityFilter::Urgent | InboxPriorityFilter::Action => {
            all_alerts
                .iter()
                .filter(|a| {
                    (a.resolved_priority == NotificationPriority::Urgent
                        || a.resolved_priority == NotificationPriority::Action)
                        && (filter.priority == InboxPriorityFilter::All
                            || (filter.priority == InboxPriorityFilter::Urgent
                                && a.resolved_priority == NotificationPriority::Urgent)
                            || (filter.priority == InboxPriorityFilter::Action
                                && a.resolved_priority == NotificationPriority::Action))
                        && matches_kind(a)
                })
                .cloned()
                .collect()
        }
        InboxPriorityFilter::Info | InboxPriorityFilter::Chat => Vec::new(),
    };
    attention_alerts.sort_by(compare_attention_alerts);

    let mut chat_items: Vec<UnifiedInboxChatItem> = if (filter.priority == InboxPriorityFilter::All
        || filter.priority == InboxPriorityFilter::Chat)
        && kind_filter == "all"
    {
        all_chats.clone()
    } else {
        Vec::new()
    };
    chat_items.sort_by(|a, b| {
        parse_ts_ms(&b.item.at)
            .cmp(&parse_ts_ms(&a.item.at))
            .then_with(|| a.composite_key.cmp(&b.composite_key))
    });

    let info_alerts: Vec<UnifiedInboxNotification> = if filter.priority == InboxPriorityFilter::All
        || filter.priority == InboxPriorityFilter::Info
    {
        info_alerts_all
            .iter()
            .filter(|a| matches_kind(a))
            .cloned()
            .collect()
    } else {
        Vec::new()
    };

    let auto_expand_info = filter.priority == InboxPriorityFilter::Info
        || (kind_filter != "all" && !info_alerts.is_empty() && attention_alerts.is_empty());

    let chat_count = all_chats.len();
    let total_all = chat_count + all_alerts.len();

    MergedMultiInbox {
        summary,
        chat_count,
        chat_unread,
        total_all,
        urgent_alerts,
        action_alerts,
        info_alerts_all,
        non_urgent_alerts,
        kind_chips,
        attention_alerts,
        chat_items,
        all_chat_items: all_chats,
        info_alerts,
        auto_expand_info,
        connected_profiles,
        unavailable_profiles,
        loading_profiles,
    }
}

pub async fn mark_inbox_target_read(
    http: &reqwest::Client,
    target: &InboxTarget,
    config: ApiClientConfig,
) -> Result<(), CoreError> {
    let client = TpClient::with_http_client(config, http.clone())?;
    match target {
        InboxTarget::Alert { alert_id, .. } => {
            client.mark_notification_read(*alert_id).await?;
        }
        InboxTarget::Chat {
            conversation_id,
            last_id,
            ..
        } => {
            client
                .mark_chat_read(conversation_id, (*last_id > 0).then_some(*last_id))
                .await?;
        }
    }
    Ok(())
}

pub async fn mark_multi_profile_info_read(
    http: &reqwest::Client,
    alerts: &[UnifiedInboxNotification],
    profiles: &[MultiInboxProfileInput],
) -> MultiProfileBatchReadResult {
    let profile_map: HashMap<&str, &MultiInboxProfileInput> = profiles
        .iter()
        .map(|p| (p.profile.id.as_str(), p))
        .collect();
    let mut max_by_profile: HashMap<String, i64> = HashMap::new();
    for alert in alerts {
        max_by_profile
            .entry(alert.profile_id.clone())
            .and_modify(|prev| {
                if alert.notification.id > *prev {
                    *prev = alert.notification.id;
                }
            })
            .or_insert(alert.notification.id);
    }

    let entries: Vec<(String, i64)> = max_by_profile.into_iter().collect();
    let futures = entries.iter().map(|(profile_id, upto)| {
        let maybe_input = profile_map.get(profile_id.as_str()).copied().cloned();
        let profile_id = profile_id.clone();
        let upto = *upto;
        let http = http.clone();
        async move {
            let input = maybe_input.ok_or_else(|| {
                (
                    profile_id.clone(),
                    profile_id.clone(),
                    "서버 프로필을 찾을 수 없어요.".to_string(),
                )
            })?;
            let profile_name = input.profile.display_name().to_string();
            let client = TpClient::with_http_client(
                ApiClientConfig::new(input.profile.url.clone(), input.token.clone()),
                http,
            )
            .map_err(|e| (profile_id.clone(), profile_name.clone(), e.to_string()))?;
            client
                .mark_notifications_read_all(Some(upto), &[NotificationPriority::Info])
                .await
                .map_err(|e| (profile_id.clone(), profile_name, e.to_string()))?;
            Ok::<String, (String, String, String)>(profile_id)
        }
    });

    collect_batch_read_results(join_all(futures).await)
}

pub async fn mark_multi_profile_all_read(
    http: &reqwest::Client,
    items: &[UnifiedInboxChatItem],
    alerts: &[UnifiedInboxNotification],
    include_urgent: bool,
    profiles: &[MultiInboxProfileInput],
) -> MultiProfileBatchReadResult {
    let profile_map: HashMap<&str, &MultiInboxProfileInput> = profiles
        .iter()
        .map(|p| (p.profile.id.as_str(), p))
        .collect();

    #[derive(Default)]
    struct ProfileReadGroup {
        chats: Vec<ChatReadAllItem>,
        max_alert_id: Option<i64>,
    }

    let mut grouped: HashMap<String, ProfileReadGroup> = HashMap::new();
    for item in items {
        grouped
            .entry(item.profile_id.clone())
            .or_default()
            .chats
            .push(ChatReadAllItem {
                id: item.item.id.clone(),
                upto: item.item.last_id,
            });
    }
    for alert in alerts {
        if !include_urgent && alert.resolved_priority == NotificationPriority::Urgent {
            continue;
        }
        let g = grouped.entry(alert.profile_id.clone()).or_default();
        if g.max_alert_id
            .is_none_or(|prev| alert.notification.id > prev)
        {
            g.max_alert_id = Some(alert.notification.id);
        }
    }

    let entries: Vec<(String, ProfileReadGroup)> = grouped
        .into_iter()
        .filter(|(_, g)| !g.chats.is_empty() || g.max_alert_id.is_some())
        .collect();

    let futures = entries.into_iter().map(|(profile_id, g)| {
        let maybe_input = profile_map.get(profile_id.as_str()).copied().cloned();
        let http = http.clone();
        async move {
            let input = maybe_input.ok_or_else(|| {
                (
                    profile_id.clone(),
                    profile_id.clone(),
                    "서버 프로필을 찾을 수 없어요.".to_string(),
                )
            })?;
            let profile_name = input.profile.display_name().to_string();
            let client = TpClient::with_http_client(
                ApiClientConfig::new(input.profile.url.clone(), input.token.clone()),
                http,
            )
            .map_err(|e| (profile_id.clone(), profile_name.clone(), e.to_string()))?;
            let req = ChatReadAllRequest {
                items: Some(g.chats),
                notifications_upto: g.max_alert_id,
                notifications_priority: if g.max_alert_id.is_some() && !include_urgent {
                    Some(vec![
                        NotificationPriority::Action,
                        NotificationPriority::Info,
                    ])
                } else {
                    None
                },
            };
            client
                .mark_chat_read_all(&req)
                .await
                .map_err(|e| (profile_id.clone(), profile_name, e.to_string()))?;
            Ok::<String, (String, String, String)>(profile_id)
        }
    });

    collect_batch_read_results(join_all(futures).await)
}

fn collect_batch_read_results(
    results: Vec<Result<String, (String, String, String)>>,
) -> MultiProfileBatchReadResult {
    let mut out = MultiProfileBatchReadResult::default();
    for res in results {
        match res {
            Ok(id) => out.succeeded_profile_ids.push(id),
            Err((profile_id, profile_name, message)) => {
                out.errors.push(MultiProfileBatchReadError {
                    profile_id,
                    profile_name,
                    message,
                });
            }
        }
    }
    out
}

#[derive(Debug, Clone, Default)]
pub struct MultiInboxSnapshot {
    pub profiles: Vec<MultiInboxProfileInput>,
    pub states: HashMap<String, ProfileInboxState>,
}

impl MultiInboxSnapshot {
    pub fn merged(&self, filter: &InboxFilter) -> MergedMultiInbox {
        merge_multi_profile_inbox(&self.profiles, &self.states, filter)
    }
}

pub struct MultiInboxHub {
    http: reqwest::Client,
    inner: Arc<RwLock<MultiInboxSnapshot>>,
    tx: watch::Sender<MultiInboxSnapshot>,
    workers: Mutex<HashMap<String, JoinHandle<()>>>,
    streams_active: AtomicBool,
}

impl MultiInboxHub {
    pub fn new(profiles: Vec<MultiInboxProfileInput>) -> Result<Self, CoreError> {
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .build()?;
        Ok(Self::with_http_client(profiles, http))
    }

    pub fn with_http_client(profiles: Vec<MultiInboxProfileInput>, http: reqwest::Client) -> Self {
        let initial = build_initial_snapshot(profiles);
        let (tx, _) = watch::channel(initial.clone());
        Self {
            http,
            inner: Arc::new(RwLock::new(initial)),
            tx,
            workers: Mutex::new(HashMap::new()),
            streams_active: AtomicBool::new(false),
        }
    }

    pub fn subscribe(&self) -> watch::Receiver<MultiInboxSnapshot> {
        self.tx.subscribe()
    }

    pub async fn snapshot(&self) -> MultiInboxSnapshot {
        self.inner.read().await.clone()
    }

    pub async fn merged(&self, filter: &InboxFilter) -> MergedMultiInbox {
        let guard = self.inner.read().await;
        guard.merged(filter)
    }

    pub async fn sync_profiles(&self, profiles: Vec<MultiInboxProfileInput>) {
        let mut guard = self.inner.write().await;
        let prev_inputs: HashMap<String, MultiInboxProfileInput> = guard
            .profiles
            .iter()
            .map(|p| (p.profile.id.clone(), p.clone()))
            .collect();
        let next_ids: HashSet<String> = profiles.iter().map(|p| p.profile.id.clone()).collect();
        guard.states.retain(|id, _| next_ids.contains(id));
        for input in &profiles {
            let credentials_changed = prev_inputs.get(&input.profile.id).is_some_and(|prev| {
                prev.profile.url != input.profile.url || prev.token != input.token
            });
            if credentials_changed || !guard.states.contains_key(&input.profile.id) {
                let state = initial_state_for(input);
                guard.states.insert(input.profile.id.clone(), state);
            }
        }
        guard.profiles = profiles;
        let snap = guard.clone();
        drop(guard);
        let _ = self.tx.send(snap);
        if self.streams_active.load(Ordering::Acquire) {
            self.start_streams().await;
        }
    }

    pub async fn refresh_all(&self) {
        let profiles = {
            let guard = self.inner.read().await;
            guard.profiles.clone()
        };
        let futures = profiles
            .iter()
            .map(|input| self.refresh_input(input.clone()));
        join_all(futures).await;
    }

    pub async fn refresh_profile(&self, profile_id: &str) {
        let maybe_input = {
            let guard = self.inner.read().await;
            guard
                .profiles
                .iter()
                .find(|p| p.profile.id == profile_id)
                .cloned()
        };
        if let Some(input) = maybe_input {
            self.refresh_input(input).await;
        }
    }

    async fn refresh_input(&self, input: MultiInboxProfileInput) {
        let id = input.profile.id.clone();
        if !is_profile_subscribable(&input.profile, input.has_token()) {
            let state =
                ProfileInboxState::empty(&id, ProfileConnectionStatus::Unauthorized, "로그인 필요");
            self.set_state(state).await;
            return;
        }

        let client = match TpClient::with_http_client(
            ApiClientConfig::new(input.profile.url.clone(), input.token.clone()),
            self.http.clone(),
        ) {
            Ok(c) => c,
            Err(err) => {
                self.set_state(ProfileInboxState::empty(
                    &id,
                    ProfileConnectionStatus::Offline,
                    err.to_string(),
                ))
                .await;
                return;
            }
        };

        match client.fetch_inbox(&[], &[]).await {
            Ok(data) => {
                let prev_stream = self
                    .inner
                    .read()
                    .await
                    .states
                    .get(&id)
                    .is_some_and(|s| s.stream_connected);
                let badge = summarize_profile_inbox(Some(&data));
                let state = ProfileInboxState {
                    profile_id: id,
                    status: ProfileConnectionStatus::Online,
                    data: Some(data),
                    badge,
                    error: String::new(),
                    updated_at_ms: Some(now_ms()),
                    stream_connected: prev_stream,
                };
                self.set_state(state).await;
            }
            Err(CoreError::Unauthorized { .. }) => {
                let msg = if input.has_token() {
                    "인증 만료"
                } else {
                    "로그인 필요"
                };
                self.set_state(ProfileInboxState::empty(
                    &id,
                    ProfileConnectionStatus::Unauthorized,
                    msg,
                ))
                .await;
            }
            Err(err) => {
                self.set_state(ProfileInboxState::empty(
                    &id,
                    ProfileConnectionStatus::Offline,
                    err.to_string(),
                ))
                .await;
            }
        }
    }

    async fn set_state(&self, next: ProfileInboxState) {
        let mut guard = self.inner.write().await;
        if !guard
            .profiles
            .iter()
            .any(|p| p.profile.id == next.profile_id)
        {
            return;
        }
        guard.states.insert(next.profile_id.clone(), next);
        let snap = guard.clone();
        drop(guard);
        let _ = self.tx.send(snap);
    }

    /// Spawn isolated background SSE + fallback refresh loops for every subscribable profile.
    pub async fn start_streams(&self) {
        self.stop_workers().await;
        self.streams_active.store(true, Ordering::Release);
        let profiles = {
            let guard = self.inner.read().await;
            guard.profiles.clone()
        };

        let mut workers = self.workers.lock().await;
        for input in profiles {
            if !is_profile_subscribable(&input.profile, input.has_token()) {
                continue;
            }
            let caps = evaluate_server_capabilities(
                input.profile.meta.as_ref(),
                &EvaluateCapabilitiesOptions {
                    is_remote: !input.profile.is_loopback(),
                    meta_legacy: input.profile.meta_legacy,
                    ..EvaluateCapabilitiesOptions::default()
                },
            );
            let id = input.profile.id.clone();
            let http = self.http.clone();
            let inner = self.inner.clone();
            let tx = self.tx.clone();
            let supports_sse = caps.supports_fetch_sse;
            let handle = tokio::spawn(async move {
                run_profile_stream_worker(input, http, inner, tx, supports_sse).await;
            });
            workers.insert(id, handle);
        }
    }

    async fn stop_workers(&self) {
        let mut workers = self.workers.lock().await;
        for (_, handle) in workers.drain() {
            handle.abort();
        }
    }

    pub async fn shutdown(&self) {
        self.streams_active.store(false, Ordering::Release);
        self.stop_workers().await;
    }
}

impl Drop for MultiInboxHub {
    fn drop(&mut self) {
        if let Ok(mut workers) = self.workers.try_lock() {
            for (_, handle) in workers.drain() {
                handle.abort();
            }
        }
    }
}

async fn run_profile_stream_worker(
    input: MultiInboxProfileInput,
    http: reqwest::Client,
    inner: Arc<RwLock<MultiInboxSnapshot>>,
    tx: watch::Sender<MultiInboxSnapshot>,
    supports_sse: bool,
) {
    let id = input.profile.id.clone();
    let Ok(client) = TpClient::with_http_client(
        ApiClientConfig::new(input.profile.url.clone(), input.token.clone()),
        http,
    ) else {
        return;
    };

    let mut backoff = Duration::from_secs(2);
    loop {
        match fetch_once(&client, &input, &inner, &tx).await {
            Ok(()) => {}
            Err(CoreError::Unauthorized { .. }) => return,
            Err(_) => {
                tokio::time::sleep(backoff).await;
                backoff = (backoff * 2).min(Duration::from_secs(60));
                continue;
            }
        }

        if !supports_sse {
            tokio::time::sleep(Duration::from_secs(30)).await;
            continue;
        }

        match client.connect_dashboard_stream().await {
            Ok(mut stream) => {
                backoff = Duration::from_secs(2);
                update_stream_flag(&inner, &tx, &id, true).await;
                while let Some(item) = stream.next_event().await {
                    match item {
                        Ok(DashboardStreamEvent::Ready { .. }) => {}
                        Ok(DashboardStreamEvent::Update { topics, .. }) => {
                            if topics.iter().any(|t| t == "chat" || t == "projects")
                                && let Err(CoreError::Unauthorized { .. }) =
                                    fetch_once(&client, &input, &inner, &tx).await
                            {
                                update_stream_flag(&inner, &tx, &id, false).await;
                                return;
                            }
                        }
                        Ok(DashboardStreamEvent::Unknown { .. }) => {}
                        Err(CoreError::Unauthorized { .. }) => {
                            update_stream_flag(&inner, &tx, &id, false).await;
                            return;
                        }
                        Err(_) => break,
                    }
                }
                update_stream_flag(&inner, &tx, &id, false).await;
            }
            Err(CoreError::Unauthorized { .. }) => {
                let msg = if input.has_token() {
                    "인증 만료"
                } else {
                    "로그인 필요"
                };
                publish_state(
                    &inner,
                    &tx,
                    ProfileInboxState::empty(&id, ProfileConnectionStatus::Unauthorized, msg),
                )
                .await;
                return;
            }
            Err(_) => {
                // Keep the already-fetched Online inbox snapshot and fall back to polling retry.
                update_stream_flag(&inner, &tx, &id, false).await;
            }
        }

        tokio::time::sleep(backoff).await;
        backoff = (backoff * 2).min(Duration::from_secs(60));
    }
}

async fn fetch_once(
    client: &TpClient,
    input: &MultiInboxProfileInput,
    inner: &Arc<RwLock<MultiInboxSnapshot>>,
    tx: &watch::Sender<MultiInboxSnapshot>,
) -> Result<(), CoreError> {
    let id = &input.profile.id;
    match client.fetch_inbox(&[], &[]).await {
        Ok(data) => {
            let prev_stream = inner
                .read()
                .await
                .states
                .get(id)
                .is_some_and(|s| s.stream_connected);
            let badge = summarize_profile_inbox(Some(&data));
            publish_state(
                inner,
                tx,
                ProfileInboxState {
                    profile_id: id.clone(),
                    status: ProfileConnectionStatus::Online,
                    data: Some(data),
                    badge,
                    error: String::new(),
                    updated_at_ms: Some(now_ms()),
                    stream_connected: prev_stream,
                },
            )
            .await;
            Ok(())
        }
        Err(CoreError::Unauthorized { message }) => {
            let msg = if input.has_token() {
                "인증 만료"
            } else {
                "로그인 필요"
            };
            publish_state(
                inner,
                tx,
                ProfileInboxState::empty(id, ProfileConnectionStatus::Unauthorized, msg),
            )
            .await;
            Err(CoreError::Unauthorized { message })
        }
        Err(err) => {
            publish_state(
                inner,
                tx,
                ProfileInboxState::empty(id, ProfileConnectionStatus::Offline, err.to_string()),
            )
            .await;
            Err(err)
        }
    }
}

async fn publish_state(
    inner: &Arc<RwLock<MultiInboxSnapshot>>,
    tx: &watch::Sender<MultiInboxSnapshot>,
    state: ProfileInboxState,
) {
    let mut guard = inner.write().await;
    if !guard
        .profiles
        .iter()
        .any(|p| p.profile.id == state.profile_id)
    {
        return;
    }
    guard.states.insert(state.profile_id.clone(), state);
    let snap = guard.clone();
    drop(guard);
    let _ = tx.send(snap);
}

async fn update_stream_flag(
    inner: &Arc<RwLock<MultiInboxSnapshot>>,
    tx: &watch::Sender<MultiInboxSnapshot>,
    profile_id: &str,
    connected: bool,
) {
    let mut guard = inner.write().await;
    if let Some(state) = guard.states.get_mut(profile_id)
        && state.stream_connected != connected
    {
        state.stream_connected = connected;
        let snap = guard.clone();
        drop(guard);
        let _ = tx.send(snap);
    }
}

fn build_initial_snapshot(profiles: Vec<MultiInboxProfileInput>) -> MultiInboxSnapshot {
    let mut states = HashMap::with_capacity(profiles.len());
    for input in &profiles {
        states.insert(input.profile.id.clone(), initial_state_for(input));
    }
    MultiInboxSnapshot { profiles, states }
}

fn initial_state_for(input: &MultiInboxProfileInput) -> ProfileInboxState {
    if is_profile_subscribable(&input.profile, input.has_token()) {
        ProfileInboxState::empty(&input.profile.id, ProfileConnectionStatus::Idle, "")
    } else {
        ProfileInboxState::empty(
            &input.profile.id,
            ProfileConnectionStatus::Unauthorized,
            "로그인 필요",
        )
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}
