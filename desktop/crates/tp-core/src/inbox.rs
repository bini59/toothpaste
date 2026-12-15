use crate::capabilities::{EvaluateCapabilitiesOptions, evaluate_server_capabilities};
use crate::client::TpClient;
use crate::error::CoreError;
use crate::profile::{ApiClientConfig, ProfileColor, ServerProfile};
use crate::types::{
    DashboardStreamEvent, InboxItem, InboxNotification, InboxResponse, NotificationPriority,
    NotificationSummary,
};
use chrono::DateTime;
use futures_util::future::join_all;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::{Mutex, RwLock, watch};
use tokio::task::JoinHandle;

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

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MergedMultiInbox {
    pub summary: NotificationSummary,
    pub chat_count: usize,
    pub chat_unread: i64,
    pub total_all: usize,
    pub urgent_alerts: Vec<UnifiedInboxNotification>,
    pub action_alerts: Vec<UnifiedInboxNotification>,
    pub info_alerts_all: Vec<UnifiedInboxNotification>,
    pub attention_alerts: Vec<UnifiedInboxNotification>,
    pub chat_items: Vec<UnifiedInboxChatItem>,
    pub all_chat_items: Vec<UnifiedInboxChatItem>,
    pub info_alerts: Vec<UnifiedInboxNotification>,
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
        attention_alerts,
        chat_items,
        all_chat_items: all_chats,
        info_alerts,
        connected_profiles,
        unavailable_profiles,
        loading_profiles,
    }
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
        let next_ids: HashSet<String> = profiles.iter().map(|p| p.profile.id.clone()).collect();
        guard.states.retain(|id, _| next_ids.contains(id));
        for input in &profiles {
            if !guard.states.contains_key(&input.profile.id) {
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
