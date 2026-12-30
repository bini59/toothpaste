use crate::settings_view::GlobalSettingsSection;
use crate::shell::{
    DesktopShell, DirectNavRoute, MonitoringSection, OpenCommandPalette, NavigateBack,
    NavigateForward, SwitchProfile1, SwitchProfile2, SwitchProfile3, SwitchProfile4,
    SwitchProfile5, SwitchProfile6, SwitchProfile7, SwitchProfile8, SwitchProfile9, ZoomIn,
    ZoomOut, ZoomReset,
};
use crate::theme::ThemePreference;
use gpui_kit::component::input;
use gpui_kit::{
    AnyWindowHandle, App, Context, Entity, KeyBinding, Menu, MenuItem, OsAction, WeakEntity,
    Window, WindowAppearance,
};
use tp_core::MultiInboxProfileInput;

gpui_kit::actions!(
    tp_desktop,
    [
        CheckForUpdates,
        OpenSettings,
        HideApp,
        HideOtherApps,
        ShowAllApps,
        QuitApp,
        OpenOnboard,
        RefreshApp,
        ToggleTheme,
        SetThemeSystem,
        SetThemeLight,
        SetThemeDark,
        NavigateToGlobalChat,
        NavigateToInbox,
        NavigateToBoard,
        NavigateToTickets,
        NavigateToBlocked,
        NavigateToMilestones,
        NavigateToRelease,
        NavigateToOffice,
        NavigateToMonitoring,
        NavigateToHelp,
        MinimizeWindow,
        ZoomWindow,
        CloseWindow,
    ]
);

pub const MAX_PROFILE_MENU_ITEMS: usize = 9;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppMenuProfileEntry {
    pub name: String,
    pub active: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppMenuState {
    pub theme_preference: ThemePreference,
    pub can_go_back: bool,
    pub can_go_forward: bool,
    pub profiles: Vec<AppMenuProfileEntry>,
}

impl AppMenuState {
    pub fn from_inputs(
        theme_preference: ThemePreference,
        can_go_back: bool,
        can_go_forward: bool,
        profile_inputs: &[MultiInboxProfileInput],
        active_profile_id: Option<&str>,
    ) -> Self {
        let profiles = profile_inputs
            .iter()
            .take(MAX_PROFILE_MENU_ITEMS)
            .enumerate()
            .map(|(idx, input)| {
                let raw_name = input.profile.display_name().trim();
                let name = if raw_name.is_empty() {
                    format!("서버 {}", idx + 1)
                } else {
                    raw_name.to_string()
                };
                AppMenuProfileEntry {
                    name,
                    active: active_profile_id == Some(input.profile.id.as_str()),
                }
            })
            .collect();
        Self {
            theme_preference,
            can_go_back,
            can_go_forward,
            profiles,
        }
    }

    pub fn from_shell(shell: &DesktopShell) -> Self {
        Self::from_inputs(
            shell.theme_preference,
            shell.can_navigate_back(),
            shell.can_navigate_forward(),
            shell.profile_inputs(),
            shell.active_profile_id.as_deref(),
        )
    }
}

pub fn next_toggled_theme(
    current: ThemePreference,
    appearance: WindowAppearance,
) -> ThemePreference {
    if current.is_dark(appearance) {
        ThemePreference::Light
    } else {
        ThemePreference::Dark
    }
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn switch_profile_menu_item(index: usize, entry: &AppMenuProfileEntry) -> MenuItem {
    let label = entry.name.clone();
    let item = match index {
        0 => MenuItem::action(label, SwitchProfile1),
        1 => MenuItem::action(label, SwitchProfile2),
        2 => MenuItem::action(label, SwitchProfile3),
        3 => MenuItem::action(label, SwitchProfile4),
        4 => MenuItem::action(label, SwitchProfile5),
        5 => MenuItem::action(label, SwitchProfile6),
        6 => MenuItem::action(label, SwitchProfile7),
        7 => MenuItem::action(label, SwitchProfile8),
        _ => MenuItem::action(label, SwitchProfile9),
    };
    item.checked(entry.active)
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn build_app_menus(state: &AppMenuState) -> Vec<Menu> {
    let app_menu = Menu::new("toothpaste").items([
        MenuItem::action("업데이트 확인", CheckForUpdates),
        MenuItem::action("설정", OpenSettings),
        MenuItem::separator(),
        MenuItem::action("숨기기", HideApp),
        MenuItem::action("다른 앱 숨기기", HideOtherApps),
        MenuItem::action("모두 보기", ShowAllApps),
        MenuItem::separator(),
        MenuItem::action("종료", QuitApp),
    ]);

    let file_menu = Menu::new("파일").items([
        MenuItem::action("새 프로젝트 온보딩", OpenOnboard),
        MenuItem::action("명령 팔레트 열기", OpenCommandPalette),
        MenuItem::action("새로고침", RefreshApp),
    ]);

    let edit_menu = Menu::new("편집").items([
        MenuItem::os_action("실행 취소", input::Undo, OsAction::Undo),
        MenuItem::os_action("다시 실행", input::Redo, OsAction::Redo),
        MenuItem::separator(),
        MenuItem::os_action("잘라내기", input::Cut, OsAction::Cut),
        MenuItem::os_action("복사", input::Copy, OsAction::Copy),
        MenuItem::os_action("붙여넣기", input::Paste, OsAction::Paste),
        MenuItem::os_action("모두 선택", input::SelectAll, OsAction::SelectAll),
    ]);

    let view_menu = Menu::new("보기").items([
        MenuItem::action("확대", ZoomIn),
        MenuItem::action("축소", ZoomOut),
        MenuItem::action("기본 크기", ZoomReset),
        MenuItem::separator(),
        MenuItem::action("테마 전환", ToggleTheme),
        MenuItem::submenu(Menu::new("테마").items([
            MenuItem::action("시스템", SetThemeSystem)
                .checked(state.theme_preference == ThemePreference::System),
            MenuItem::action("라이트", SetThemeLight)
                .checked(state.theme_preference == ThemePreference::Light),
            MenuItem::action("다크", SetThemeDark)
                .checked(state.theme_preference == ThemePreference::Dark),
        ])),
    ]);

    let profile_submenu = if state.profiles.is_empty() {
        Menu::new("서버 프로필 전환")
            .disabled(true)
            .items([MenuItem::action("등록된 서버 프로필 없음", gpui_kit::NoAction).disabled(true)])
    } else {
        Menu::new("서버 프로필 전환").items(
            state
                .profiles
                .iter()
                .take(MAX_PROFILE_MENU_ITEMS)
                .enumerate()
                .map(|(idx, entry)| switch_profile_menu_item(idx, entry)),
        )
    };

    let go_menu = Menu::new("이동").items([
        MenuItem::action("뒤로", NavigateBack).disabled(!state.can_go_back),
        MenuItem::action("앞으로", NavigateForward).disabled(!state.can_go_forward),
        MenuItem::separator(),
        MenuItem::action("전체 대화", NavigateToGlobalChat),
        MenuItem::action("인박스", NavigateToInbox),
        MenuItem::action("보드", NavigateToBoard),
        MenuItem::action("티켓", NavigateToTickets),
        MenuItem::action("확인 필요", NavigateToBlocked),
        MenuItem::action("마일스톤", NavigateToMilestones),
        MenuItem::action("배포", NavigateToRelease),
        MenuItem::action("오피스", NavigateToOffice),
        MenuItem::action("모니터링", NavigateToMonitoring),
        MenuItem::action("도움말", NavigateToHelp),
        MenuItem::separator(),
        MenuItem::submenu(profile_submenu),
    ]);

    let window_menu = Menu::new("창").items([
        MenuItem::action("최소화", MinimizeWindow),
        MenuItem::action("확대/축소", ZoomWindow),
        MenuItem::separator(),
        MenuItem::action("창 닫기", CloseWindow),
    ]);

    vec![
        app_menu,
        file_menu,
        edit_menu,
        view_menu,
        go_menu,
        window_menu,
    ]
}

pub fn app_menu_key_bindings_for_os(is_macos: bool) -> Vec<KeyBinding> {
    if is_macos {
        vec![
            KeyBinding::new("cmd-,", OpenSettings, None),
            KeyBinding::new("cmd-h", HideApp, None),
            KeyBinding::new("cmd-alt-h", HideOtherApps, None),
            KeyBinding::new("cmd-q", QuitApp, None),
            KeyBinding::new("cmd-r", RefreshApp, None),
            KeyBinding::new("cmd-m", MinimizeWindow, None),
            KeyBinding::new("cmd-w", CloseWindow, None),
        ]
    } else {
        vec![
            KeyBinding::new("ctrl-,", OpenSettings, None),
            KeyBinding::new("ctrl-q", QuitApp, None),
            KeyBinding::new("ctrl-r", RefreshApp, None),
            KeyBinding::new("ctrl-w", CloseWindow, None),
        ]
    }
}

pub fn app_menu_key_bindings() -> Vec<KeyBinding> {
    app_menu_key_bindings_for_os(cfg!(target_os = "macos"))
}

pub fn install_app_menus(state: &AppMenuState, cx: &App) {
    #[cfg(target_os = "macos")]
    {
        cx.set_menus(build_app_menus(state));
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (state, cx);
    }
}

fn with_shell_window(
    shell: &WeakEntity<DesktopShell>,
    main_window: AnyWindowHandle,
    activate: bool,
    cx: &mut App,
    f: impl FnOnce(&mut DesktopShell, &mut Window, &mut Context<DesktopShell>),
) {
    if activate {
        cx.activate(true);
    }
    let shell = shell.clone();
    let _ = main_window.update(cx, |_, window, cx| {
        if activate {
            window.activate_window();
        }
        let _ = shell.update(cx, |this, cx| {
            f(this, window, cx);
        });
    });
}

fn with_shell(
    shell: &WeakEntity<DesktopShell>,
    main_window: AnyWindowHandle,
    activate: bool,
    cx: &mut App,
    f: impl FnOnce(&mut DesktopShell, &mut Context<DesktopShell>),
) {
    with_shell_window(shell, main_window, activate, cx, |this, _, cx| {
        f(this, cx);
    });
}

pub fn register_global_menu_actions(
    shell: &Entity<DesktopShell>,
    main_window: AnyWindowHandle,
    cx: &mut App,
) {
    macro_rules! on_shell_action {
        ($action:ty, activate: $activate:expr, |$this:ident, $cx:ident| $body:block) => {{
            let s = shell.downgrade();
            cx.on_action(move |_: &$action, cx| {
                with_shell(&s, main_window, $activate, cx, |$this, $cx| $body);
            });
        }};
    }

    macro_rules! on_shell_window_action {
        ($action:ty, activate: $activate:expr, |$this:ident, $window:ident, $cx:ident| $body:block) => {{
            let s = shell.downgrade();
            cx.on_action(move |_: &$action, cx| {
                with_shell_window(&s, main_window, $activate, cx, |$this, $window, $cx| $body);
            });
        }};
    }

    // App menu
    on_shell_window_action!(CheckForUpdates, activate: true, |this, window, cx| {
        if this.guard_unsaved_image_viewer_navigation(window, cx) {
            return;
        }
        this.open_global_settings_section(GlobalSettingsSection::Advanced, cx);
        this.check_for_app_update(cx);
    });
    on_shell_window_action!(OpenSettings, activate: true, |this, window, cx| {
        if this.guard_unsaved_image_viewer_navigation(window, cx) {
            return;
        }
        this.open_settings(cx);
    });
    cx.on_action(|_: &HideApp, cx| {
        #[cfg(target_os = "macos")]
        cx.hide();
        #[cfg(not(target_os = "macos"))]
        let _ = cx;
    });
    cx.on_action(|_: &HideOtherApps, cx| {
        #[cfg(target_os = "macos")]
        cx.hide_other_apps();
        #[cfg(not(target_os = "macos"))]
        let _ = cx;
    });
    cx.on_action(|_: &ShowAllApps, cx| {
        #[cfg(target_os = "macos")]
        cx.unhide_other_apps();
        #[cfg(not(target_os = "macos"))]
        let _ = cx;
    });
    {
        let s = shell.downgrade();
        cx.on_action(move |_: &QuitApp, cx| {
            if s.update(cx, |this, cx| this.quit_app(cx)).is_err() {
                cx.quit();
            }
        });
    }

    // File menu
    on_shell_window_action!(OpenOnboard, activate: true, |this, window, cx| {
        this.open_onboard_modal(window, cx);
    });
    on_shell_window_action!(OpenCommandPalette, activate: true, |this, window, cx| {
        this.open_command_palette(window, cx);
    });
    on_shell_action!(RefreshApp, activate: false, |this, cx| {
        this.refresh_active_view(cx);
    });

    // View menu
    on_shell_window_action!(ZoomIn, activate: false, |this, window, cx| {
        this.zoom_in(window, cx);
    });
    on_shell_window_action!(ZoomOut, activate: false, |this, window, cx| {
        this.zoom_out(window, cx);
    });
    on_shell_window_action!(ZoomReset, activate: false, |this, window, cx| {
        this.zoom_reset(window, cx);
    });
    on_shell_window_action!(ToggleTheme, activate: false, |this, window, cx| {
        let next = next_toggled_theme(this.theme_preference, window.appearance());
        this.set_theme_preference(next, window, cx);
    });
    on_shell_window_action!(SetThemeSystem, activate: false, |this, window, cx| {
        this.set_theme_preference(ThemePreference::System, window, cx);
    });
    on_shell_window_action!(SetThemeLight, activate: false, |this, window, cx| {
        this.set_theme_preference(ThemePreference::Light, window, cx);
    });
    on_shell_window_action!(SetThemeDark, activate: false, |this, window, cx| {
        this.set_theme_preference(ThemePreference::Dark, window, cx);
    });

    // Go menu
    on_shell_window_action!(NavigateBack, activate: false, |this, window, cx| {
        if this.can_navigate_back() && this.guard_unsaved_image_viewer_navigation(window, cx) {
            return;
        }
        this.navigate_back_from_global_action(cx);
    });
    on_shell_window_action!(NavigateForward, activate: false, |this, window, cx| {
        if this.can_navigate_forward() && this.guard_unsaved_image_viewer_navigation(window, cx) {
            return;
        }
        this.navigate_forward_from_global_action(cx);
    });
    on_shell_window_action!(NavigateToGlobalChat, activate: true, |this, window, cx| {
        if this.guard_unsaved_image_viewer_navigation(window, cx) {
            return;
        }
        this.set_route(
            DirectNavRoute::GlobalChat {
                conversation_id: None,
            },
            cx,
        );
    });
    on_shell_window_action!(NavigateToInbox, activate: true, |this, window, cx| {
        if this.guard_unsaved_image_viewer_navigation(window, cx) {
            return;
        }
        this.set_route(DirectNavRoute::Inbox, cx);
    });
    on_shell_window_action!(NavigateToBoard, activate: true, |this, window, cx| {
        if this.guard_unsaved_image_viewer_navigation(window, cx) {
            return;
        }
        this.set_route(
            DirectNavRoute::Board {
                ticket_key: None,
                ticket_gid: None,
                project_id: None,
            },
            cx,
        );
    });
    on_shell_window_action!(NavigateToTickets, activate: true, |this, window, cx| {
        if this.guard_unsaved_image_viewer_navigation(window, cx) {
            return;
        }
        this.set_route(DirectNavRoute::Tickets, cx);
    });
    on_shell_window_action!(NavigateToBlocked, activate: true, |this, window, cx| {
        if this.guard_unsaved_image_viewer_navigation(window, cx) {
            return;
        }
        this.open_blocked_ticket(None, None, cx);
    });
    on_shell_window_action!(NavigateToMilestones, activate: true, |this, window, cx| {
        if this.guard_unsaved_image_viewer_navigation(window, cx) {
            return;
        }
        this.set_route(
            DirectNavRoute::Milestones {
                milestone_gid: None,
            },
            cx,
        );
    });
    on_shell_window_action!(NavigateToRelease, activate: true, |this, window, cx| {
        if this.guard_unsaved_image_viewer_navigation(window, cx) {
            return;
        }
        this.set_route(DirectNavRoute::Release, cx);
    });
    on_shell_window_action!(NavigateToOffice, activate: true, |this, window, cx| {
        if this.guard_unsaved_image_viewer_navigation(window, cx) {
            return;
        }
        this.open_office(cx);
    });
    on_shell_window_action!(NavigateToMonitoring, activate: true, |this, window, cx| {
        if this.guard_unsaved_image_viewer_navigation(window, cx) {
            return;
        }
        this.open_monitoring(MonitoringSection::Hub, cx);
    });
    on_shell_window_action!(NavigateToHelp, activate: true, |this, window, cx| {
        if this.guard_unsaved_image_viewer_navigation(window, cx) {
            return;
        }
        this.open_help(cx);
    });

    // Server profile switch slots (1..=9)
    on_shell_window_action!(SwitchProfile1, activate: true, |this, window, cx| {
        this.switch_profile_by_shortcut(1, window, cx);
    });
    on_shell_window_action!(SwitchProfile2, activate: true, |this, window, cx| {
        this.switch_profile_by_shortcut(2, window, cx);
    });
    on_shell_window_action!(SwitchProfile3, activate: true, |this, window, cx| {
        this.switch_profile_by_shortcut(3, window, cx);
    });
    on_shell_window_action!(SwitchProfile4, activate: true, |this, window, cx| {
        this.switch_profile_by_shortcut(4, window, cx);
    });
    on_shell_window_action!(SwitchProfile5, activate: true, |this, window, cx| {
        this.switch_profile_by_shortcut(5, window, cx);
    });
    on_shell_window_action!(SwitchProfile6, activate: true, |this, window, cx| {
        this.switch_profile_by_shortcut(6, window, cx);
    });
    on_shell_window_action!(SwitchProfile7, activate: true, |this, window, cx| {
        this.switch_profile_by_shortcut(7, window, cx);
    });
    on_shell_window_action!(SwitchProfile8, activate: true, |this, window, cx| {
        this.switch_profile_by_shortcut(8, window, cx);
    });
    on_shell_window_action!(SwitchProfile9, activate: true, |this, window, cx| {
        this.switch_profile_by_shortcut(9, window, cx);
    });

    // Window menu
    cx.on_action(move |_: &MinimizeWindow, cx| {
        let target = cx.active_window().unwrap_or(main_window);
        let _ = target.update(cx, |_, window, _| {
            window.minimize_window();
        });
    });
    cx.on_action(move |_: &ZoomWindow, cx| {
        let target = cx.active_window().unwrap_or(main_window);
        let _ = target.update(cx, |_, window, _| {
            window.zoom_window();
        });
    });
    {
        let s = shell.downgrade();
        cx.on_action(move |_: &CloseWindow, cx| {
            let target = cx.active_window().unwrap_or(main_window);
            if target == main_window {
                let s = s.clone();
                let _ = main_window.update(cx, |_, window, cx| {
                    let _ = s.update(cx, |this, cx| {
                        this.close_or_hide_main_window(window, cx);
                    });
                });
            } else {
                let _ = s.update(cx, |this, cx| {
                    this.close_webview_preview(cx);
                });
                let _ = target.update(cx, |_, window, _| {
                    window.remove_window();
                });
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{
        AppMenuProfileEntry, AppMenuState, CheckForUpdates, CloseWindow, HideApp, HideOtherApps,
        MAX_PROFILE_MENU_ITEMS, MinimizeWindow, NavigateToBlocked, NavigateToBoard,
        NavigateToGlobalChat, NavigateToHelp, NavigateToInbox, NavigateToMilestones,
        NavigateToMonitoring, NavigateToOffice, NavigateToRelease, NavigateToTickets,
        OpenOnboard, OpenSettings, QuitApp, RefreshApp, SetThemeDark, SetThemeLight,
        SetThemeSystem, ShowAllApps, ToggleTheme, ZoomWindow, app_menu_key_bindings,
        app_menu_key_bindings_for_os, build_app_menus, next_toggled_theme,
    };
    use crate::shell::{
        NavigateBack, NavigateForward, OpenCommandPalette, SwitchProfile1, SwitchProfile2,
        SwitchProfile9, ZoomIn, ZoomOut, ZoomReset,
    };
    use crate::theme::ThemePreference;
    use gpui_kit::component::input;
    use gpui_kit::{Action, Keystroke, Menu, MenuItem, OsAction, WindowAppearance};
    use std::any::TypeId;

    fn sample_state() -> AppMenuState {
        AppMenuState {
            theme_preference: ThemePreference::System,
            can_go_back: true,
            can_go_forward: false,
            profiles: vec![
                AppMenuProfileEntry {
                    name: "로컬".to_string(),
                    active: true,
                },
                AppMenuProfileEntry {
                    name: "회사 서버".to_string(),
                    active: false,
                },
            ],
        }
    }

    fn item_labels(menu: &Menu) -> Vec<Option<&str>> {
        menu.items
            .iter()
            .map(|item| match item {
                MenuItem::Separator => None,
                MenuItem::Action { name, .. } => Some(name.as_ref()),
                MenuItem::Submenu(sub) => Some(sub.name.as_ref()),
                MenuItem::SystemMenu(sys) => Some(sys.name.as_ref()),
            })
            .collect()
    }

    fn action_type_at(menu: &Menu, idx: usize) -> TypeId {
        match &menu.items[idx] {
            MenuItem::Action { action, .. } => action.as_any().type_id(),
            _ => panic!("expected Action item at index {idx} in menu {}", menu.name),
        }
    }

    fn os_action_at(menu: &Menu, idx: usize) -> Option<OsAction> {
        match &menu.items[idx] {
            MenuItem::Action { os_action, .. } => *os_action,
            _ => panic!("expected Action item at index {idx} in menu {}", menu.name),
        }
    }

    #[test]
    fn build_app_menus_contains_expected_top_level_structure() {
        let menus = build_app_menus(&sample_state());
        let titles: Vec<&str> = menus.iter().map(|m| m.name.as_ref()).collect();
        assert_eq!(titles, vec!["toothpaste", "파일", "편집", "보기", "이동", "창"]);

        // toothpaste
        assert_eq!(
            item_labels(&menus[0]),
            vec![
                Some("업데이트 확인"),
                Some("설정"),
                None,
                Some("숨기기"),
                Some("다른 앱 숨기기"),
                Some("모두 보기"),
                None,
                Some("종료"),
            ]
        );
        assert_eq!(action_type_at(&menus[0], 0), TypeId::of::<CheckForUpdates>());
        assert_eq!(action_type_at(&menus[0], 1), TypeId::of::<OpenSettings>());
        assert_eq!(action_type_at(&menus[0], 3), TypeId::of::<HideApp>());
        assert_eq!(action_type_at(&menus[0], 4), TypeId::of::<HideOtherApps>());
        assert_eq!(action_type_at(&menus[0], 5), TypeId::of::<ShowAllApps>());
        assert_eq!(action_type_at(&menus[0], 7), TypeId::of::<QuitApp>());

        // 파일
        assert_eq!(
            item_labels(&menus[1]),
            vec![
                Some("새 프로젝트 온보딩"),
                Some("명령 팔레트 열기"),
                Some("새로고침"),
            ]
        );
        assert_eq!(action_type_at(&menus[1], 0), TypeId::of::<OpenOnboard>());
        assert_eq!(
            action_type_at(&menus[1], 1),
            TypeId::of::<OpenCommandPalette>()
        );
        assert_eq!(action_type_at(&menus[1], 2), TypeId::of::<RefreshApp>());

        // 편집 (linked with OsAction and gpui-component input actions)
        assert_eq!(
            item_labels(&menus[2]),
            vec![
                Some("실행 취소"),
                Some("다시 실행"),
                None,
                Some("잘라내기"),
                Some("복사"),
                Some("붙여넣기"),
                Some("모두 선택"),
            ]
        );
        assert_eq!(action_type_at(&menus[2], 0), TypeId::of::<input::Undo>());
        assert!(matches!(os_action_at(&menus[2], 0), Some(OsAction::Undo)));
        assert_eq!(action_type_at(&menus[2], 1), TypeId::of::<input::Redo>());
        assert!(matches!(os_action_at(&menus[2], 1), Some(OsAction::Redo)));
        assert_eq!(action_type_at(&menus[2], 3), TypeId::of::<input::Cut>());
        assert!(matches!(os_action_at(&menus[2], 3), Some(OsAction::Cut)));
        assert_eq!(action_type_at(&menus[2], 4), TypeId::of::<input::Copy>());
        assert!(matches!(os_action_at(&menus[2], 4), Some(OsAction::Copy)));
        assert_eq!(action_type_at(&menus[2], 5), TypeId::of::<input::Paste>());
        assert!(matches!(os_action_at(&menus[2], 5), Some(OsAction::Paste)));
        assert_eq!(
            action_type_at(&menus[2], 6),
            TypeId::of::<input::SelectAll>()
        );
        assert!(matches!(
            os_action_at(&menus[2], 6),
            Some(OsAction::SelectAll)
        ));

        // 보기
        assert_eq!(
            item_labels(&menus[3]),
            vec![
                Some("확대"),
                Some("축소"),
                Some("기본 크기"),
                None,
                Some("테마 전환"),
                Some("테마"),
            ]
        );
        assert_eq!(action_type_at(&menus[3], 0), TypeId::of::<ZoomIn>());
        assert_eq!(action_type_at(&menus[3], 1), TypeId::of::<ZoomOut>());
        assert_eq!(action_type_at(&menus[3], 2), TypeId::of::<ZoomReset>());
        assert_eq!(action_type_at(&menus[3], 4), TypeId::of::<ToggleTheme>());
        let theme_sub = match &menus[3].items[5] {
            MenuItem::Submenu(sub) => sub,
            _ => panic!("expected 테마 submenu"),
        };
        assert_eq!(
            item_labels(theme_sub),
            vec![Some("시스템"), Some("라이트"), Some("다크")]
        );
        assert_eq!(action_type_at(theme_sub, 0), TypeId::of::<SetThemeSystem>());
        assert_eq!(action_type_at(theme_sub, 1), TypeId::of::<SetThemeLight>());
        assert_eq!(action_type_at(theme_sub, 2), TypeId::of::<SetThemeDark>());
        assert!(theme_sub.items[0].is_checked());
        assert!(!theme_sub.items[1].is_checked());
        assert!(!theme_sub.items[2].is_checked());

        // 이동
        assert_eq!(
            item_labels(&menus[4]),
            vec![
                Some("뒤로"),
                Some("앞으로"),
                None,
                Some("전체 대화"),
                Some("인박스"),
                Some("보드"),
                Some("티켓"),
                Some("확인 필요"),
                Some("마일스톤"),
                Some("배포"),
                Some("오피스"),
                Some("모니터링"),
                Some("도움말"),
                None,
                Some("서버 프로필 전환"),
            ]
        );
        assert_eq!(action_type_at(&menus[4], 0), TypeId::of::<NavigateBack>());
        assert!(!menus[4].items[0].is_disabled());
        assert_eq!(action_type_at(&menus[4], 1), TypeId::of::<NavigateForward>());
        assert!(menus[4].items[1].is_disabled());
        assert_eq!(
            action_type_at(&menus[4], 3),
            TypeId::of::<NavigateToGlobalChat>()
        );
        assert_eq!(action_type_at(&menus[4], 4), TypeId::of::<NavigateToInbox>());
        assert_eq!(action_type_at(&menus[4], 5), TypeId::of::<NavigateToBoard>());
        assert_eq!(
            action_type_at(&menus[4], 6),
            TypeId::of::<NavigateToTickets>()
        );
        assert_eq!(
            action_type_at(&menus[4], 7),
            TypeId::of::<NavigateToBlocked>()
        );
        assert_eq!(
            action_type_at(&menus[4], 8),
            TypeId::of::<NavigateToMilestones>()
        );
        assert_eq!(
            action_type_at(&menus[4], 9),
            TypeId::of::<NavigateToRelease>()
        );
        assert_eq!(
            action_type_at(&menus[4], 10),
            TypeId::of::<NavigateToOffice>()
        );
        assert_eq!(
            action_type_at(&menus[4], 11),
            TypeId::of::<NavigateToMonitoring>()
        );
        assert_eq!(action_type_at(&menus[4], 12), TypeId::of::<NavigateToHelp>());

        let profile_sub = match &menus[4].items[14] {
            MenuItem::Submenu(sub) => sub,
            _ => panic!("expected 서버 프로필 전환 submenu"),
        };
        assert!(!profile_sub.disabled);
        assert_eq!(item_labels(profile_sub), vec![Some("로컬"), Some("회사 서버")]);
        assert_eq!(action_type_at(profile_sub, 0), TypeId::of::<SwitchProfile1>());
        assert!(profile_sub.items[0].is_checked());
        assert_eq!(action_type_at(profile_sub, 1), TypeId::of::<SwitchProfile2>());
        assert!(!profile_sub.items[1].is_checked());

        // 창
        assert_eq!(
            item_labels(&menus[5]),
            vec![Some("최소화"), Some("확대/축소"), None, Some("창 닫기")]
        );
        assert_eq!(action_type_at(&menus[5], 0), TypeId::of::<MinimizeWindow>());
        assert_eq!(action_type_at(&menus[5], 1), TypeId::of::<ZoomWindow>());
        assert_eq!(action_type_at(&menus[5], 3), TypeId::of::<CloseWindow>());
    }

    #[test]
    fn profile_submenu_disables_when_empty_and_caps_at_nine() {
        let empty = build_app_menus(&AppMenuState {
            theme_preference: ThemePreference::Dark,
            can_go_back: false,
            can_go_forward: false,
            profiles: vec![],
        });
        let empty_profile_sub = match &empty[4].items[14] {
            MenuItem::Submenu(sub) => sub,
            _ => panic!("expected 서버 프로필 전환 submenu"),
        };
        assert!(empty_profile_sub.disabled);
        assert!(empty_profile_sub.items[0].is_disabled());

        let theme_sub = match &empty[3].items[5] {
            MenuItem::Submenu(sub) => sub,
            _ => panic!("expected 테마 submenu"),
        };
        assert!(!theme_sub.items[0].is_checked());
        assert!(!theme_sub.items[1].is_checked());
        assert!(theme_sub.items[2].is_checked());

        let many_profiles: Vec<AppMenuProfileEntry> = (1..=12)
            .map(|n| AppMenuProfileEntry {
                name: format!("서버 {n}"),
                active: n == 9,
            })
            .collect();
        let capped = build_app_menus(&AppMenuState {
            theme_preference: ThemePreference::Light,
            can_go_back: false,
            can_go_forward: true,
            profiles: many_profiles,
        });
        let capped_sub = match &capped[4].items[14] {
            MenuItem::Submenu(sub) => sub,
            _ => panic!("expected 서버 프로필 전환 submenu"),
        };
        assert_eq!(capped_sub.items.len(), MAX_PROFILE_MENU_ITEMS);
        assert_eq!(action_type_at(capped_sub, 8), TypeId::of::<SwitchProfile9>());
        assert!(capped_sub.items[8].is_checked());
    }

    #[test]
    fn app_menu_key_bindings_parse_for_macos_and_other_os() {
        let mac = app_menu_key_bindings_for_os(true);
        let mac_expected: Vec<(&str, TypeId)> = vec![
            ("cmd-,", TypeId::of::<OpenSettings>()),
            ("cmd-h", TypeId::of::<HideApp>()),
            ("cmd-alt-h", TypeId::of::<HideOtherApps>()),
            ("cmd-q", TypeId::of::<QuitApp>()),
            ("cmd-r", TypeId::of::<RefreshApp>()),
            ("cmd-m", TypeId::of::<MinimizeWindow>()),
            ("cmd-w", TypeId::of::<CloseWindow>()),
        ];
        assert_eq!(mac.len(), mac_expected.len());
        for (binding, (spec, action_id)) in mac.iter().zip(mac_expected) {
            assert_eq!(binding.keystrokes().len(), 1);
            assert!(
                Keystroke::parse(spec)
                    .unwrap()
                    .should_match(&binding.keystrokes()[0]),
                "expected {spec} to match"
            );
            assert_eq!(binding.action().as_any().type_id(), action_id);
        }

        let other = app_menu_key_bindings_for_os(false);
        let other_expected: Vec<(&str, TypeId)> = vec![
            ("ctrl-,", TypeId::of::<OpenSettings>()),
            ("ctrl-q", TypeId::of::<QuitApp>()),
            ("ctrl-r", TypeId::of::<RefreshApp>()),
            ("ctrl-w", TypeId::of::<CloseWindow>()),
        ];
        assert_eq!(other.len(), other_expected.len());
        for (binding, (spec, action_id)) in other.iter().zip(other_expected) {
            assert_eq!(binding.keystrokes().len(), 1);
            assert!(
                Keystroke::parse(spec)
                    .unwrap()
                    .should_match(&binding.keystrokes()[0]),
                "expected {spec} to match"
            );
            assert_eq!(binding.action().as_any().type_id(), action_id);
        }

        // Current OS helper matches target_os branch.
        assert_eq!(
            app_menu_key_bindings().len(),
            if cfg!(target_os = "macos") { 7 } else { 4 }
        );
    }

    #[test]
    fn next_toggled_theme_switches_based_on_effective_appearance() {
        assert_eq!(
            next_toggled_theme(ThemePreference::System, WindowAppearance::Light),
            ThemePreference::Dark
        );
        assert_eq!(
            next_toggled_theme(ThemePreference::System, WindowAppearance::Dark),
            ThemePreference::Light
        );
        assert_eq!(
            next_toggled_theme(ThemePreference::Light, WindowAppearance::Dark),
            ThemePreference::Dark
        );
        assert_eq!(
            next_toggled_theme(ThemePreference::Dark, WindowAppearance::Light),
            ThemePreference::Light
        );
        // Ensure Action trait import stays used on all targets.
        assert_eq!(OpenSettings.name(), "tp_desktop::OpenSettings");
    }
}
