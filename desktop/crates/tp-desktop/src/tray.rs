use crate::shell::ShellAsyncEvent;
use std::collections::HashSet;
use tokio::sync::mpsc;
use tp_core::{
    DashboardState, ONBOARD_UNSORTED_PROJECT_ID, Project, ServerProfile, StagingDiffVerdict,
    TrayBadgeSummary, blocked_tickets_for_scope, build_office_scene, build_release_candidates,
    parse_deploy_rules, sort_projects_with_stars,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayRouteTarget {
    GlobalChat,
    Inbox,
    Board,
    Blocked,
    Milestones,
    Release,
    Office,
    Settings,
}

#[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrayAction {
    Open,
    ToggleWindow,
    Navigate(TrayRouteTarget),
    OpenProject(String),
    SwitchProfile(String),
    RefreshNow,
    CheckUpdate,
    Quit,
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
const TRAY_ID: &str = "toothpaste-tray";

#[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
pub const MENU_SUMMARY_BLOCKED_ID: &str = "tray-summary-blocked";
#[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
pub const MENU_SUMMARY_AGENTS_ID: &str = "tray-summary-agents";
#[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
pub const MENU_SUMMARY_DEPLOY_ID: &str = "tray-summary-deploy";
#[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
pub const MENU_SUMMARY_UNREAD_ID: &str = "tray-summary-unread";

#[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
pub const MENU_NAV_GLOBAL_CHAT_ID: &str = "tray-nav-global-chat";
#[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
pub const MENU_NAV_INBOX_ID: &str = "tray-nav-inbox";
#[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
pub const MENU_NAV_BOARD_ID: &str = "tray-nav-board";
#[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
pub const MENU_NAV_MILESTONES_ID: &str = "tray-nav-milestones";
#[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
pub const MENU_NAV_RELEASE_ID: &str = "tray-nav-release";
#[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
pub const MENU_NAV_OFFICE_ID: &str = "tray-nav-office";
#[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
pub const MENU_NAV_SETTINGS_ID: &str = "tray-nav-settings";

#[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
pub const MENU_PROJECT_PREFIX: &str = "tray-project:";
#[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
pub const MENU_PROFILE_PREFIX: &str = "tray-profile:";

#[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
pub const MENU_REFRESH_ID: &str = "tray-refresh";
#[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
pub const MENU_CHECK_UPDATE_ID: &str = "tray-check-update";
#[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
pub const MENU_TOGGLE_WINDOW_ID: &str = "tray-toggle-window";
#[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
pub const MENU_QUIT_ID: &str = "tray-quit";

#[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
const ICON_SIZE: u32 = 32;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TrayStatusSummary {
    pub blocked_count: usize,
    pub active_agents_count: usize,
    pub deploy_pending_repos: usize,
    pub unread_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayProjectItem {
    pub id: String,
    pub name: String,
    pub unread: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayProfileItem {
    pub id: String,
    pub name: String,
    pub active: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TrayMenuModel {
    pub summary: TrayStatusSummary,
    pub projects: Vec<TrayProjectItem>,
    pub profiles: Vec<TrayProfileItem>,
}

#[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TraySummaryEntry {
    pub id: &'static str,
    pub label: String,
    pub enabled: bool,
}

pub fn effective_tray_visible(
    always_show_tray_icon: bool,
    minimize_to_tray: bool,
    window_hidden_to_tray: bool,
) -> bool {
    always_show_tray_icon || (minimize_to_tray && window_hidden_to_tray)
}

#[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
pub fn encode_tray_project_menu_id(project_id: &str) -> String {
    format!("{MENU_PROJECT_PREFIX}{project_id}")
}

#[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
pub fn encode_tray_profile_menu_id(profile_id: &str) -> String {
    format!("{MENU_PROFILE_PREFIX}{profile_id}")
}

#[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
pub fn parse_tray_menu_action(menu_id: &str) -> Option<TrayAction> {
    match menu_id {
        MENU_SUMMARY_BLOCKED_ID => Some(TrayAction::Navigate(TrayRouteTarget::Blocked)),
        MENU_SUMMARY_AGENTS_ID | MENU_NAV_OFFICE_ID => {
            Some(TrayAction::Navigate(TrayRouteTarget::Office))
        }
        MENU_SUMMARY_DEPLOY_ID | MENU_NAV_RELEASE_ID => {
            Some(TrayAction::Navigate(TrayRouteTarget::Release))
        }
        MENU_SUMMARY_UNREAD_ID | MENU_NAV_INBOX_ID => {
            Some(TrayAction::Navigate(TrayRouteTarget::Inbox))
        }
        MENU_NAV_GLOBAL_CHAT_ID => Some(TrayAction::Navigate(TrayRouteTarget::GlobalChat)),
        MENU_NAV_BOARD_ID => Some(TrayAction::Navigate(TrayRouteTarget::Board)),
        MENU_NAV_MILESTONES_ID => Some(TrayAction::Navigate(TrayRouteTarget::Milestones)),
        MENU_NAV_SETTINGS_ID => Some(TrayAction::Navigate(TrayRouteTarget::Settings)),
        MENU_REFRESH_ID => Some(TrayAction::RefreshNow),
        MENU_CHECK_UPDATE_ID => Some(TrayAction::CheckUpdate),
        MENU_TOGGLE_WINDOW_ID => Some(TrayAction::ToggleWindow),
        MENU_QUIT_ID => Some(TrayAction::Quit),
        _ => {
            if let Some(pid) = menu_id.strip_prefix(MENU_PROJECT_PREFIX)
                && !pid.is_empty()
            {
                return Some(TrayAction::OpenProject(pid.to_string()));
            }
            if let Some(pid) = menu_id.strip_prefix(MENU_PROFILE_PREFIX)
                && !pid.is_empty()
            {
                return Some(TrayAction::SwitchProfile(pid.to_string()));
            }
            None
        }
    }
}

pub fn build_tray_status_summary(
    dashboard: Option<&DashboardState>,
    badge: &TrayBadgeSummary,
) -> TrayStatusSummary {
    let (blocked_count, active_agents_count, deploy_pending_repos) = match dashboard {
        Some(ds) => {
            let blocked = blocked_tickets_for_scope(ds, None).len();
            let active_agents = build_office_scene(ds, None).active_benches.len();
            let rules = parse_deploy_rules(ds);
            let cands = build_release_candidates(ds, &rules);
            let mut pending_repos: HashSet<&str> = ds
                .staging_diffs
                .iter()
                .filter(|d| {
                    d.verdict != StagingDiffVerdict::None.as_str() && !d.repo.trim().is_empty()
                })
                .map(|d| d.repo.as_str())
                .collect();
            for cand in &cands {
                if !cand.pr.repo.trim().is_empty() {
                    pending_repos.insert(cand.pr.repo.as_str());
                }
            }
            (blocked, active_agents, pending_repos.len())
        }
        None => (0, 0, 0),
    };
    let unread_count = badge.total_attention.max(0) as usize;
    TrayStatusSummary {
        blocked_count,
        active_agents_count,
        deploy_pending_repos,
        unread_count,
    }
}

pub fn build_tray_menu_model(
    dashboard: Option<&DashboardState>,
    badge: &TrayBadgeSummary,
    projects: &[Project],
    starred_project_ids: &[String],
    profiles: &[ServerProfile],
    active_profile_id: Option<&str>,
) -> TrayMenuModel {
    let summary = build_tray_status_summary(dashboard, badge);
    let sorted_projects = sort_projects_with_stars(projects, starred_project_ids);
    let project_items: Vec<TrayProjectItem> = sorted_projects
        .into_iter()
        .filter(|p| !p.unsorted && p.id != ONBOARD_UNSORTED_PROJECT_ID && !p.id.trim().is_empty())
        .map(|p| {
            let name = if p.name.trim().is_empty() {
                p.id.clone()
            } else {
                p.name.trim().to_string()
            };
            TrayProjectItem {
                id: p.id,
                name,
                unread: p.unread.max(0),
            }
        })
        .collect();

    let profile_items: Vec<TrayProfileItem> = profiles
        .iter()
        .map(|p| TrayProfileItem {
            id: p.id.clone(),
            name: p.display_name().to_string(),
            active: active_profile_id == Some(p.id.as_str()),
        })
        .collect();

    TrayMenuModel {
        summary,
        projects: project_items,
        profiles: profile_items,
    }
}

#[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
pub fn format_tray_summary_entries(summary: &TrayStatusSummary) -> [TraySummaryEntry; 4] {
    [
        TraySummaryEntry {
            id: MENU_SUMMARY_BLOCKED_ID,
            label: if summary.blocked_count > 0 {
                format!("확인/승인 필요 {}건", summary.blocked_count)
            } else {
                "확인/승인 필요 없음".to_string()
            },
            enabled: summary.blocked_count > 0,
        },
        TraySummaryEntry {
            id: MENU_SUMMARY_AGENTS_ID,
            label: if summary.active_agents_count > 0 {
                format!("진행 중 에이전트 {}개", summary.active_agents_count)
            } else {
                "진행 중 에이전트 없음".to_string()
            },
            enabled: summary.active_agents_count > 0,
        },
        TraySummaryEntry {
            id: MENU_SUMMARY_DEPLOY_ID,
            label: if summary.deploy_pending_repos > 0 {
                format!("배포 대기 {}개 레포", summary.deploy_pending_repos)
            } else {
                "배포 대기 레포 없음".to_string()
            },
            enabled: summary.deploy_pending_repos > 0,
        },
        TraySummaryEntry {
            id: MENU_SUMMARY_UNREAD_ID,
            label: if summary.unread_count > 0 {
                format!("안 읽은 알림/채팅 {}건", summary.unread_count)
            } else {
                "안 읽은 알림/채팅 없음".to_string()
            },
            enabled: summary.unread_count > 0,
        },
    ]
}

#[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
pub fn format_tray_project_label(project: &TrayProjectItem) -> String {
    if project.unread > 0 {
        format!("{} ({})", project.name, project.unread)
    } else {
        project.name.clone()
    }
}

/// Generate a crisp 32x32 RGBA tray/menu-bar icon with an optional urgent notification dot.
#[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
pub fn build_tray_icon_rgba(has_urgent: bool) -> (Vec<u8>, u32, u32) {
    let size = ICON_SIZE as usize;
    let mut rgba = vec![0u8; size * size * 4];

    for y in 0..size {
        for x in 0..size {
            let idx = (y * size + x) * 4;
            let fx = x as f32 + 0.5;
            let fy = y as f32 + 0.5;

            // Rounded square background (margin 2px, radius 7px).
            let dx = (fx - 16.0).abs() - 7.0;
            let dy = (fy - 16.0).abs() - 7.0;
            let outside = (dx.max(0.0).hypot(dy.max(0.0))) - 7.0;

            if outside <= 0.0 {
                // Mint-teal toothpaste brand background.
                rgba[idx] = 20;
                rgba[idx + 1] = 148;
                rgba[idx + 2] = 136;
                rgba[idx + 3] = 255;

                // Crisp white 'T' glyph in the center.
                let in_top_bar = (7..=24).contains(&x) && (8..=12).contains(&y);
                let in_stem = (14..=17).contains(&x) && (12..=24).contains(&y);
                if in_top_bar || in_stem {
                    rgba[idx] = 255;
                    rgba[idx + 1] = 255;
                    rgba[idx + 2] = 255;
                    rgba[idx + 3] = 255;
                }
            }

            // Red urgent dot in the top-right corner when urgent alerts are active.
            if has_urgent {
                let dist = (fx - 25.5).hypot(fy - 6.5);
                if dist <= 5.2 {
                    rgba[idx] = 239;
                    rgba[idx + 1] = 68;
                    rgba[idx + 2] = 68;
                    rgba[idx + 3] = 255;
                } else if dist <= 6.3 {
                    rgba[idx] = 255;
                    rgba[idx + 1] = 255;
                    rgba[idx + 2] = 255;
                    rgba[idx + 3] = 255;
                }
            }
        }
    }

    (rgba, ICON_SIZE, ICON_SIZE)
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
pub struct TrayController {
    tray: Option<tray_icon::TrayIcon>,
    has_urgent_icon: bool,
    visible: bool,
    last_summary: TrayBadgeSummary,
    last_menu: TrayMenuModel,
    menu_dirty: bool,
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
impl TrayController {
    pub fn new(visible: bool, event_tx: mpsc::UnboundedSender<ShellAsyncEvent>) -> Self {
        let menu_tx = event_tx.clone();
        let menu_handler: std::sync::Arc<dyn Fn(tray_icon::menu::MenuEvent) + Send + Sync> =
            std::sync::Arc::new(move |event: tray_icon::menu::MenuEvent| {
                if let Some(action) = parse_tray_menu_action(event.id().as_ref()) {
                    let _ = menu_tx.send(ShellAsyncEvent::TrayAction(action));
                }
            });
        tray_icon::menu::MenuEvent::set_event_handler(Some(menu_handler));

        let click_tx = event_tx;
        tray_icon::TrayIconEvent::set_event_handler(Some(
            move |event: tray_icon::TrayIconEvent| {
                #[cfg(target_os = "windows")]
                match event {
                    tray_icon::TrayIconEvent::Click {
                        button: tray_icon::MouseButton::Left,
                        button_state: tray_icon::MouseButtonState::Up,
                        ..
                    }
                    | tray_icon::TrayIconEvent::DoubleClick {
                        button: tray_icon::MouseButton::Left,
                        ..
                    } => {
                        let _ = click_tx.send(ShellAsyncEvent::TrayAction(TrayAction::Open));
                    }
                    _ => {}
                }
                #[cfg(not(target_os = "windows"))]
                {
                    let _ = (&event, &click_tx);
                }
            },
        ));

        let initial_menu = TrayMenuModel::default();
        let tray = build_tray_icon(false, visible, &initial_menu);
        Self {
            tray,
            has_urgent_icon: false,
            visible,
            last_summary: TrayBadgeSummary {
                tooltip: "toothpaste".to_string(),
                ..TrayBadgeSummary::default()
            },
            last_menu: initial_menu,
            menu_dirty: false,
        }
    }

    pub fn is_supported() -> bool {
        true
    }

    pub fn set_visible(&mut self, visible: bool) {
        if self.visible == visible {
            return;
        }
        self.visible = visible;
        if visible && self.menu_dirty {
            self.apply_menu();
        }
        if let Some(tray) = &self.tray {
            let _ = tray.set_visible(visible);
        }
        if visible {
            self.apply_summary(true);
        }
    }

    pub fn update_badge(&mut self, summary: &TrayBadgeSummary) {
        if self.last_summary == *summary {
            return;
        }
        self.last_summary = summary.clone();
        if self.visible {
            self.apply_summary(false);
        }
    }

    pub fn update_menu(&mut self, model: &TrayMenuModel) -> bool {
        if self.last_menu == *model {
            return false;
        }
        self.last_menu = model.clone();
        if self.visible {
            self.apply_menu();
        } else {
            self.menu_dirty = true;
        }
        true
    }

    pub fn force_refresh_menu(&mut self) {
        if self.visible {
            self.apply_menu();
        } else {
            self.menu_dirty = true;
        }
    }

    fn apply_menu(&mut self) {
        let Some(tray) = &self.tray else {
            return;
        };
        let menu = build_tray_menu(&self.last_menu);
        tray.set_menu(Some(Box::new(menu)));
        self.menu_dirty = false;
    }

    fn apply_summary(&mut self, force: bool) {
        let Some(tray) = &self.tray else {
            return;
        };
        let _ = tray.set_tooltip(Some(self.last_summary.tooltip.as_str()));
        #[cfg(target_os = "macos")]
        {
            let title = self
                .last_summary
                .badge_text
                .as_deref()
                .map(|count| format!(" {count}"));
            tray.set_title(title.as_deref());
        }
        let urgent = self.last_summary.urgent > 0;
        if force || urgent != self.has_urgent_icon {
            let (rgba, w, h) = build_tray_icon_rgba(urgent);
            if let Ok(icon) = tray_icon::Icon::from_rgba(rgba, w, h) {
                let _ = tray.set_icon(Some(icon));
                self.has_urgent_icon = urgent;
            }
        }
    }
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
fn build_tray_menu(model: &TrayMenuModel) -> tray_icon::menu::Menu {
    use tray_icon::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};

    let menu = Menu::new();

    // 1. Live status summary
    for entry in format_tray_summary_entries(&model.summary) {
        let item = MenuItem::with_id(entry.id, entry.label, entry.enabled, None);
        let _ = menu.append(&item);
    }

    let _ = menu.append(&PredefinedMenuItem::separator());

    // 2. Quick navigation
    let nav_items = [
        (MENU_NAV_GLOBAL_CHAT_ID, "전체 대화"),
        (MENU_NAV_INBOX_ID, "수신함"),
        (MENU_NAV_BOARD_ID, "보드"),
        (MENU_NAV_MILESTONES_ID, "마일스톤"),
        (MENU_NAV_RELEASE_ID, "배포"),
        (MENU_NAV_OFFICE_ID, "작업실"),
        (MENU_NAV_SETTINGS_ID, "설정"),
    ];
    for (id, label) in nav_items {
        let item = MenuItem::with_id(id, label, true, None);
        let _ = menu.append(&item);
    }

    // Projects submenu
    let projects_submenu = Submenu::new("프로젝트", true);
    if model.projects.is_empty() {
        let empty = MenuItem::new("등록된 프로젝트 없음", false, None);
        let _ = projects_submenu.append(&empty);
    } else {
        for project in &model.projects {
            let item = MenuItem::with_id(
                encode_tray_project_menu_id(&project.id),
                format_tray_project_label(project),
                true,
                None,
            );
            let _ = projects_submenu.append(&item);
        }
    }
    let _ = menu.append(&projects_submenu);

    // Server profiles submenu
    let profiles_submenu = Submenu::new("서버 프로필", true);
    if model.profiles.is_empty() {
        let empty = MenuItem::new("등록된 서버 없음", false, None);
        let _ = profiles_submenu.append(&empty);
    } else {
        for profile in &model.profiles {
            let item = CheckMenuItem::with_id(
                encode_tray_profile_menu_id(&profile.id),
                &profile.name,
                true,
                profile.active,
                None,
            );
            let _ = profiles_submenu.append(&item);
        }
    }
    let _ = menu.append(&profiles_submenu);

    let _ = menu.append(&PredefinedMenuItem::separator());

    // 3. Quick actions
    let refresh_item = MenuItem::with_id(MENU_REFRESH_ID, "지금 새로고침", true, None);
    let update_item = MenuItem::with_id(MENU_CHECK_UPDATE_ID, "업데이트 확인", true, None);
    let toggle_window_item = MenuItem::with_id(MENU_TOGGLE_WINDOW_ID, "창 열기 / 숨기기", true, None);
    let _ = menu.append(&refresh_item);
    let _ = menu.append(&update_item);
    let _ = menu.append(&toggle_window_item);

    let _ = menu.append(&PredefinedMenuItem::separator());

    let quit_item = MenuItem::with_id(MENU_QUIT_ID, "종료", true, None);
    let _ = menu.append(&quit_item);

    menu
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
fn build_tray_icon(
    has_urgent: bool,
    visible: bool,
    initial_menu: &TrayMenuModel,
) -> Option<tray_icon::TrayIcon> {
    let menu = build_tray_menu(initial_menu);

    let (rgba, w, h) = build_tray_icon_rgba(has_urgent);
    let icon = tray_icon::Icon::from_rgba(rgba, w, h).ok()?;

    let tray = tray_icon::TrayIconBuilder::new()
        .with_id(TRAY_ID)
        .with_menu(Box::new(menu))
        .with_icon(icon)
        .with_tooltip("toothpaste")
        .with_menu_on_left_click(cfg!(target_os = "macos"))
        .build()
        .ok()?;
    let _ = tray.set_visible(visible);
    Some(tray)
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub struct TrayController {
    visible: bool,
    last_summary: TrayBadgeSummary,
    last_menu: TrayMenuModel,
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
impl TrayController {
    pub fn new(visible: bool, _event_tx: mpsc::UnboundedSender<ShellAsyncEvent>) -> Self {
        Self {
            visible,
            last_summary: TrayBadgeSummary {
                tooltip: "toothpaste".to_string(),
                ..TrayBadgeSummary::default()
            },
            last_menu: TrayMenuModel::default(),
        }
    }

    pub fn is_supported() -> bool {
        false
    }

    pub fn set_visible(&mut self, visible: bool) {
        self.visible = visible;
    }

    pub fn update_badge(&mut self, summary: &TrayBadgeSummary) {
        self.last_summary = summary.clone();
    }

    pub fn update_menu(&mut self, model: &TrayMenuModel) -> bool {
        if self.last_menu == *model {
            return false;
        }
        self.last_menu = model.clone();
        true
    }

    pub fn force_refresh_menu(&mut self) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use tokio::sync::mpsc;
    use tp_core::{ProfileColor, PullRequest, Run, StagingDiff, Ticket};

    fn sample_profile(id: &str, name: &str) -> ServerProfile {
        ServerProfile {
            id: id.to_string(),
            name: name.to_string(),
            url: format!("https://{id}.example.com"),
            color: ProfileColor::Primary,
            login: None,
            meta: None,
            meta_legacy: false,
        }
    }

    fn sample_project(id: &str, name: &str, unsorted: bool, unread: i64, last_at: &str) -> Project {
        Project {
            id: id.to_string(),
            name: name.to_string(),
            unsorted,
            unread,
            last_at: Some(last_at.to_string()),
            ..Project::default()
        }
    }

    #[test]
    fn tray_icon_rgba_has_expected_dimensions_and_urgent_dot() {
        let (normal, w, h) = build_tray_icon_rgba(false);
        let (urgent, uw, uh) = build_tray_icon_rgba(true);
        assert_eq!((w, h), (ICON_SIZE, ICON_SIZE));
        assert_eq!((uw, uh), (ICON_SIZE, ICON_SIZE));
        assert_eq!(normal.len(), (ICON_SIZE * ICON_SIZE * 4) as usize);
        assert_eq!(urgent.len(), (ICON_SIZE * ICON_SIZE * 4) as usize);
        assert_ne!(normal, urgent);
    }

    #[test]
    fn tray_menu_id_encoding_and_decoding_round_trip() {
        assert_eq!(
            parse_tray_menu_action(MENU_SUMMARY_BLOCKED_ID),
            Some(TrayAction::Navigate(TrayRouteTarget::Blocked))
        );
        assert_eq!(
            parse_tray_menu_action(MENU_SUMMARY_AGENTS_ID),
            Some(TrayAction::Navigate(TrayRouteTarget::Office))
        );
        assert_eq!(
            parse_tray_menu_action(MENU_SUMMARY_DEPLOY_ID),
            Some(TrayAction::Navigate(TrayRouteTarget::Release))
        );
        assert_eq!(
            parse_tray_menu_action(MENU_SUMMARY_UNREAD_ID),
            Some(TrayAction::Navigate(TrayRouteTarget::Inbox))
        );
        assert_eq!(
            parse_tray_menu_action(MENU_NAV_GLOBAL_CHAT_ID),
            Some(TrayAction::Navigate(TrayRouteTarget::GlobalChat))
        );
        assert_eq!(
            parse_tray_menu_action(MENU_NAV_INBOX_ID),
            Some(TrayAction::Navigate(TrayRouteTarget::Inbox))
        );
        assert_eq!(
            parse_tray_menu_action(MENU_NAV_BOARD_ID),
            Some(TrayAction::Navigate(TrayRouteTarget::Board))
        );
        assert_eq!(
            parse_tray_menu_action(MENU_NAV_MILESTONES_ID),
            Some(TrayAction::Navigate(TrayRouteTarget::Milestones))
        );
        assert_eq!(
            parse_tray_menu_action(MENU_NAV_RELEASE_ID),
            Some(TrayAction::Navigate(TrayRouteTarget::Release))
        );
        assert_eq!(
            parse_tray_menu_action(MENU_NAV_OFFICE_ID),
            Some(TrayAction::Navigate(TrayRouteTarget::Office))
        );
        assert_eq!(
            parse_tray_menu_action(MENU_NAV_SETTINGS_ID),
            Some(TrayAction::Navigate(TrayRouteTarget::Settings))
        );
        assert_eq!(
            parse_tray_menu_action(MENU_REFRESH_ID),
            Some(TrayAction::RefreshNow)
        );
        assert_eq!(
            parse_tray_menu_action(MENU_CHECK_UPDATE_ID),
            Some(TrayAction::CheckUpdate)
        );
        assert_eq!(
            parse_tray_menu_action(MENU_TOGGLE_WINDOW_ID),
            Some(TrayAction::ToggleWindow)
        );
        assert_eq!(parse_tray_menu_action(MENU_QUIT_ID), Some(TrayAction::Quit));

        let proj_id = encode_tray_project_menu_id("proj:alpha/1");
        assert_eq!(proj_id, "tray-project:proj:alpha/1");
        assert_eq!(
            parse_tray_menu_action(&proj_id),
            Some(TrayAction::OpenProject("proj:alpha/1".to_string()))
        );

        let prof_id = encode_tray_profile_menu_id("srv-123");
        assert_eq!(prof_id, "tray-profile:srv-123");
        assert_eq!(
            parse_tray_menu_action(&prof_id),
            Some(TrayAction::SwitchProfile("srv-123".to_string()))
        );

        assert_eq!(parse_tray_menu_action("tray-project:"), None);
        assert_eq!(parse_tray_menu_action("tray-profile:"), None);
        assert_eq!(parse_tray_menu_action("unknown-id"), None);
    }

    #[test]
    fn tray_status_summary_counts_blocked_agents_deploy_repos_and_unread() {
        let mut ds = DashboardState::default();
        ds.meta.rules.insert(
            "repo-a".to_string(),
            json!({ "prod": { "branch": "main" }, "target": "main", "merge": "squash", "modes": ["direct"], "train": false }),
        );
        ds.meta.rules.insert(
            "repo-b".to_string(),
            json!({ "prod": { "branch": "main" }, "target": "main", "merge": "squash", "modes": ["direct"], "train": false }),
        );
        ds.tickets = vec![
            Ticket {
                gid: "t-blocked".to_string(),
                key: "TP-1".to_string(),
                stage: "blocked".to_string(),
                ..Ticket::default()
            },
            Ticket {
                gid: "t-working".to_string(),
                key: "TP-2".to_string(),
                stage: "in_progress".to_string(),
                ..Ticket::default()
            },
            Ticket {
                gid: "t-reviewed".to_string(),
                key: "TP-3".to_string(),
                stage: "reviewed".to_string(),
                ..Ticket::default()
            },
        ];
        ds.runs = vec![Run {
            id: 1,
            ticket_gid: "t-working".to_string(),
            repo: "repo-a".to_string(),
            ..Run::default()
        }];
        ds.prs = vec![PullRequest {
            ticket_gid: "t-reviewed".to_string(),
            repo: "repo-b".to_string(),
            number: 42,
            url: "https://github.com/org/repo-b/pull/42".to_string(),
            state: "OPEN".to_string(),
            head_verdict: Some("approve".to_string()),
            ..PullRequest::default()
        }];
        ds.staging_diffs = vec![
            StagingDiff {
                repo: "repo-a".to_string(),
                verdict: "ready".to_string(),
                ..StagingDiff::default()
            },
            StagingDiff {
                repo: "repo-c".to_string(),
                verdict: "none".to_string(),
                ..StagingDiff::default()
            },
        ];

        let badge = TrayBadgeSummary {
            urgent: 1,
            action: 2,
            chat_unread: 3,
            total_attention: 6,
            badge_text: Some("6".to_string()),
            tooltip: "toothpaste".to_string(),
        };

        let summary = build_tray_status_summary(Some(&ds), &badge);
        assert_eq!(summary.blocked_count, 1);
        assert_eq!(summary.active_agents_count, 1);
        assert_eq!(summary.deploy_pending_repos, 2); // repo-a (staging_diff ready) + repo-b (release candidate)
        assert_eq!(summary.unread_count, 6);

        let entries = format_tray_summary_entries(&summary);
        assert_eq!(entries[0].label, "확인/승인 필요 1건");
        assert!(entries[0].enabled);
        assert_eq!(entries[1].label, "진행 중 에이전트 1개");
        assert!(entries[1].enabled);
        assert_eq!(entries[2].label, "배포 대기 2개 레포");
        assert!(entries[2].enabled);
        assert_eq!(entries[3].label, "안 읽은 알림/채팅 6건");
        assert!(entries[3].enabled);

        let empty_entries = format_tray_summary_entries(&TrayStatusSummary::default());
        assert!(empty_entries.iter().all(|e| !e.enabled));
        assert_eq!(empty_entries[0].label, "확인/승인 필요 없음");
        assert_eq!(empty_entries[1].label, "진행 중 에이전트 없음");
        assert_eq!(empty_entries[2].label, "배포 대기 레포 없음");
        assert_eq!(empty_entries[3].label, "안 읽은 알림/채팅 없음");
    }

    #[test]
    fn tray_menu_model_filters_unsorted_sorts_starred_and_detects_changes() {
        let projects = vec![
            sample_project("unsorted", "미분류", true, 5, "2026-12-23T00:00:00Z"),
            sample_project("p1", "Alpha", false, 0, "2026-12-22T00:00:00Z"),
            sample_project("p2", "Beta", false, 3, "2026-12-21T00:00:00Z"),
        ];
        let profiles = vec![
            sample_profile("srv-1", "회사 서버"),
            sample_profile("srv-2", "맥미니"),
        ];
        let badge = TrayBadgeSummary::default();
        let starred = vec!["p2".to_string()];

        let model = build_tray_menu_model(
            None,
            &badge,
            &projects,
            &starred,
            &profiles,
            Some("srv-2"),
        );

        assert_eq!(model.projects.len(), 2);
        assert_eq!(model.projects[0].id, "p2");
        assert_eq!(format_tray_project_label(&model.projects[0]), "Beta (3)");
        assert_eq!(model.projects[1].id, "p1");
        assert_eq!(format_tray_project_label(&model.projects[1]), "Alpha");

        assert_eq!(model.profiles.len(), 2);
        assert!(!model.profiles[0].active);
        assert!(model.profiles[1].active);

        let (tx, _rx) = mpsc::unbounded_channel();
        let mut ctrl = TrayController::new(true, tx);
        assert!(ctrl.update_menu(&model));
        assert!(!ctrl.update_menu(&model));

        let mut changed = model.clone();
        changed.summary.unread_count = 2;
        assert!(ctrl.update_menu(&changed));
        assert!(!ctrl.update_menu(&changed));
    }

    #[test]
    fn effective_tray_visible_combines_always_show_and_minimize_state() {
        assert!(effective_tray_visible(true, true, false));
        assert!(effective_tray_visible(true, false, false));
        assert!(!effective_tray_visible(false, true, false));
        assert!(effective_tray_visible(false, true, true));
        assert!(!effective_tray_visible(false, false, false));
        assert!(!effective_tray_visible(false, false, true));
    }
}
