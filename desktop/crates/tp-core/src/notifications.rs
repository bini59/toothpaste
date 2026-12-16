use crate::inbox::{
    InboxDestination, InboxTarget, MultiInboxSnapshot, OpenInboxItemPlan, ProfileConnectionStatus,
    notification_kind_label, plan_open_inbox_item, resolve_inbox_destination,
    resolve_notification_priority,
};
use crate::profile::ServerProfile;
use crate::types::{InboxItem, InboxNotification, NotificationPriority};
use std::collections::{HashMap, HashSet, VecDeque};

const MAX_TRACKED_CLICK_TAGS: usize = 256;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingNativeNotification {
    pub tag: String,
    pub title: String,
    pub body: String,
    pub priority: NotificationPriority,
    pub target: InboxTarget,
    pub destination: InboxDestination,
    pub profile_id: String,
    pub profile_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TrayBadgeSummary {
    pub urgent: usize,
    pub action: usize,
    pub chat_unread: i64,
    pub total_attention: i64,
    pub badge_text: Option<String>,
    pub tooltip: String,
}

#[derive(Debug, Default)]
struct ProfileNotificationCursor {
    seeded: bool,
    seen_alert_ids: HashSet<i64>,
    seen_chat_last_ids: HashMap<String, i64>,
}

/// Tracks multi-profile inbox snapshots to emit deduplicated OS native notifications
/// filtered by each server's `push_min_priority`, and resolves clicked notification tags
/// back into deep-link `InboxTarget`s.
#[derive(Debug, Default)]
pub struct NativeNotificationTracker {
    cursors: HashMap<String, ProfileNotificationCursor>,
    target_by_tag: HashMap<String, InboxTarget>,
    tag_order: VecDeque<String>,
}

impl NativeNotificationTracker {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn ingest_snapshot(
        &mut self,
        snapshot: &MultiInboxSnapshot,
        enabled: bool,
    ) -> Vec<PendingNativeNotification> {
        let active_profile_ids: HashSet<&str> = snapshot
            .profiles
            .iter()
            .map(|p| p.profile.id.as_str())
            .collect();
        self.cursors
            .retain(|id, _| active_profile_ids.contains(id.as_str()));

        let mut emitted = Vec::new();

        for input in &snapshot.profiles {
            let profile = &input.profile;
            let Some(state) = snapshot.states.get(&profile.id) else {
                continue;
            };
            if state.status != ProfileConnectionStatus::Online {
                continue;
            }
            let Some(data) = state.data.as_ref() else {
                continue;
            };

            let cursor = self.cursors.entry(profile.id.clone()).or_default();

            if !cursor.seeded {
                for alert in &data.notifications {
                    cursor.seen_alert_ids.insert(alert.id);
                }
                for chat in &data.items {
                    cursor
                        .seen_chat_last_ids
                        .insert(chat.id.clone(), chat.last_id);
                }
                cursor.seeded = true;
                continue;
            }

            let min_priority = data
                .notifications_push_min_priority
                .unwrap_or(NotificationPriority::Action);
            let profile_name = profile.display_name().to_string();

            for alert in &data.notifications {
                if !cursor.seen_alert_ids.insert(alert.id) {
                    continue;
                }
                let priority =
                    resolve_notification_priority(&alert.kind, &alert.title, alert.priority);
                if !enabled || priority < min_priority {
                    continue;
                }
                let target = InboxTarget::Alert {
                    profile_id: profile.id.clone(),
                    alert_id: alert.id,
                    href: alert.href.clone(),
                    ticket_gid: alert.ticket_gid.clone(),
                    ticket_key: alert.ticket_key.clone(),
                };
                let destination = resolve_inbox_destination(&target);
                let tag = format!("tp:alert:{}:{}", profile.id, alert.id);
                let title = format_alert_notification_title(&profile_name, alert);
                let body = format_alert_notification_body(alert);
                emitted.push(PendingNativeNotification {
                    tag,
                    title,
                    body,
                    priority,
                    target,
                    destination,
                    profile_id: profile.id.clone(),
                    profile_name: profile_name.clone(),
                });
            }

            for chat in &data.items {
                let prev_last_id = cursor
                    .seen_chat_last_ids
                    .get(&chat.id)
                    .copied()
                    .unwrap_or(0);
                if chat.last_id <= prev_last_id {
                    continue;
                }
                cursor
                    .seen_chat_last_ids
                    .insert(chat.id.clone(), chat.last_id);
                if !enabled || chat.unread <= 0 || NotificationPriority::Action < min_priority {
                    continue;
                }
                let target = InboxTarget::Chat {
                    profile_id: profile.id.clone(),
                    conversation_id: chat.id.clone(),
                    project_id: chat.project_id.clone(),
                    last_id: chat.last_id,
                };
                let destination = resolve_inbox_destination(&target);
                let tag = format!("tp:chat:{}:{}:{}", profile.id, chat.id, chat.last_id);
                let title = format_chat_notification_title(&profile_name, chat);
                let body = format_chat_notification_body(chat);
                emitted.push(PendingNativeNotification {
                    tag,
                    title,
                    body,
                    priority: NotificationPriority::Action,
                    target,
                    destination,
                    profile_id: profile.id.clone(),
                    profile_name: profile_name.clone(),
                });
            }
        }

        emitted.sort_by(|a, b| b.priority.cmp(&a.priority).then_with(|| a.tag.cmp(&b.tag)));
        for item in &emitted {
            self.record_target(&item.tag, item.target.clone());
        }
        emitted
    }

    pub fn resolve_click_target(&self, tag: &str) -> Option<InboxTarget> {
        self.target_by_tag.get(tag).cloned()
    }

    fn record_target(&mut self, tag: &str, target: InboxTarget) {
        if !self.target_by_tag.contains_key(tag) {
            self.tag_order.push_back(tag.to_string());
        }
        self.target_by_tag.insert(tag.to_string(), target);
        while self.tag_order.len() > MAX_TRACKED_CLICK_TAGS {
            if let Some(oldest) = self.tag_order.pop_front() {
                self.target_by_tag.remove(&oldest);
            }
        }
    }
}

pub fn resolve_notification_deeplink(
    target: &InboxTarget,
    active_profile_id: Option<&str>,
    profiles: &[ServerProfile],
) -> OpenInboxItemPlan {
    plan_open_inbox_item(target, active_profile_id, profiles)
}

pub fn summarize_tray_badge(snapshot: &MultiInboxSnapshot) -> TrayBadgeSummary {
    let mut urgent = 0usize;
    let mut action = 0usize;
    let mut chat_unread = 0i64;

    for input in &snapshot.profiles {
        let Some(state) = snapshot.states.get(&input.profile.id) else {
            continue;
        };
        if state.status != ProfileConnectionStatus::Online {
            continue;
        }
        urgent += state.badge.urgent;
        action += state.badge.action;
        chat_unread += state.badge.chat_unread.max(0);
    }

    let total_attention = (urgent + action) as i64 + chat_unread;
    let badge_text = if total_attention <= 0 {
        None
    } else if total_attention > 99 {
        Some("99+".to_string())
    } else {
        Some(total_attention.to_string())
    };

    let mut parts = Vec::new();
    if urgent > 0 {
        parts.push(format!("긴급 {urgent}"));
    }
    if action > 0 {
        parts.push(format!("조치 {action}"));
    }
    if chat_unread > 0 {
        parts.push(format!("채팅 {chat_unread}"));
    }
    let tooltip = if parts.is_empty() {
        "toothpaste".to_string()
    } else {
        format!("toothpaste — {}", parts.join(" · "))
    };

    TrayBadgeSummary {
        urgent,
        action,
        chat_unread,
        total_attention,
        badge_text,
        tooltip,
    }
}

fn format_alert_notification_title(profile_name: &str, alert: &InboxNotification) -> String {
    let headline = alert.title.trim();
    if headline.is_empty() {
        format!("[{profile_name}] {}", notification_kind_label(&alert.kind))
    } else {
        format!("[{profile_name}] {headline}")
    }
}

fn format_alert_notification_body(alert: &InboxNotification) -> String {
    let body = alert.body.trim();
    if !body.is_empty() {
        return body.to_string();
    }
    if let Some(key) = alert
        .ticket_key
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return format!("{key} · {}", notification_kind_label(&alert.kind));
    }
    notification_kind_label(&alert.kind)
}

fn format_chat_notification_title(profile_name: &str, chat: &InboxItem) -> String {
    let label = chat.title.trim();
    let project = chat.project.trim();
    if !project.is_empty() && !label.is_empty() && project != label {
        format!("[{profile_name}] {project} · {label}")
    } else if !label.is_empty() {
        format!("[{profile_name}] 새 채팅 · {label}")
    } else if !project.is_empty() {
        format!("[{profile_name}] 새 채팅 · {project}")
    } else {
        format!("[{profile_name}] 새 채팅")
    }
}

fn format_chat_notification_body(chat: &InboxItem) -> String {
    let preview = chat.preview.trim();
    if !preview.is_empty() {
        preview.to_string()
    } else {
        format!("읽지 않은 메시지 {}건", chat.unread.max(1))
    }
}
