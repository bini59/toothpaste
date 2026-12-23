#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

extern crate gpui_kit as gpui;

mod automations_view;
mod blocked_view;
mod board_view;
mod chat_view;
mod clarify_card;
mod command_palette;
mod compat_banner;
mod context_menu;
mod gardener_view;
mod global_chat_view;
mod help_view;
mod inbox_view;
mod milestones_view;
mod model_eval_view;
mod monitoring_view;
mod office_view;
mod onboard_modal;
mod profile_modal;
mod project_settings_view;
mod release_view;
mod settings_actions;
mod settings_view;
mod shell;
mod start_update_view;
mod svg_preview;
mod switcher;
mod theme;
mod tickets_view;
mod tray;
mod ui;
mod usage_card;
mod webview_preview;

use crate::shell::{
    DESKTOP_SHELL_KEY_CONTEXT, DesktopShell, NavigateBack, NavigateForward, OpenCommandPalette,
    PasteChatClipboard, SwitchProfile1, SwitchProfile2, SwitchProfile3, SwitchProfile4,
    SwitchProfile5, SwitchProfile6, SwitchProfile7, SwitchProfile8, SwitchProfile9, ZoomIn,
    ZoomOut, ZoomReset,
};
use crate::theme::{ThemePreference, apply_tp_theme};
use gpui_kit::component::TitleBar;
use gpui_kit::*;
use tp_core::DEFAULT_UI_SCALE_PERCENT;

fn main_window_options(bounds: Bounds<Pixels>) -> WindowOptions {
    let mut titlebar = TitleBar::title_bar_options();
    titlebar.title = Some("toothpaste".into());
    #[cfg(target_os = "macos")]
    {
        titlebar.traffic_light_position = Some(point(px(12.0), px(10.0)));
    }
    #[cfg(not(target_os = "macos"))]
    {
        titlebar.traffic_light_position = None;
    }

    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(titlebar),
        window_decorations: Some(WindowDecorations::Client),
        ..TitleBar::window_options()
    }
}

fn zoom_key_bindings() -> Vec<KeyBinding> {
    #[cfg(target_os = "macos")]
    {
        vec![
            KeyBinding::new("cmd-=", ZoomIn, None),
            KeyBinding::new("cmd-+", ZoomIn, None),
            KeyBinding::new("cmd-shift-=", ZoomIn, None),
            KeyBinding::new("cmd--", ZoomOut, None),
            KeyBinding::new("cmd-0", ZoomReset, None),
        ]
    }
    #[cfg(not(target_os = "macos"))]
    {
        vec![
            KeyBinding::new("ctrl-=", ZoomIn, None),
            KeyBinding::new("ctrl-+", ZoomIn, None),
            KeyBinding::new("ctrl-shift-=", ZoomIn, None),
            KeyBinding::new("ctrl--", ZoomOut, None),
            KeyBinding::new("ctrl-0", ZoomReset, None),
        ]
    }
}

fn command_palette_key_bindings() -> Vec<KeyBinding> {
    #[cfg(target_os = "macos")]
    {
        vec![KeyBinding::new("cmd-k", OpenCommandPalette, None)]
    }
    #[cfg(not(target_os = "macos"))]
    {
        vec![KeyBinding::new("ctrl-k", OpenCommandPalette, None)]
    }
}

fn chat_paste_key_bindings() -> Vec<KeyBinding> {
    #[cfg(target_os = "macos")]
    {
        vec![KeyBinding::new(
            "cmd-v",
            PasteChatClipboard,
            Some(DESKTOP_SHELL_KEY_CONTEXT),
        )]
    }
    #[cfg(not(target_os = "macos"))]
    {
        vec![KeyBinding::new(
            "ctrl-v",
            PasteChatClipboard,
            Some(DESKTOP_SHELL_KEY_CONTEXT),
        )]
    }
}

fn navigation_history_key_bindings_for_os(is_macos: bool) -> Vec<KeyBinding> {
    if is_macos {
        vec![
            KeyBinding::new("cmd-[", NavigateBack, None),
            KeyBinding::new("cmd-]", NavigateForward, None),
            KeyBinding::new("cmd-left", NavigateBack, Some("!Input")),
            KeyBinding::new("cmd-right", NavigateForward, Some("!Input")),
        ]
    } else {
        vec![
            KeyBinding::new("alt-left", NavigateBack, None),
            KeyBinding::new("alt-right", NavigateForward, None),
        ]
    }
}

fn navigation_history_key_bindings() -> Vec<KeyBinding> {
    navigation_history_key_bindings_for_os(cfg!(target_os = "macos"))
}

fn profile_switch_key_bindings() -> Vec<KeyBinding> {
    #[cfg(target_os = "macos")]
    {
        vec![
            KeyBinding::new("cmd-1", SwitchProfile1, None),
            KeyBinding::new("cmd-2", SwitchProfile2, None),
            KeyBinding::new("cmd-3", SwitchProfile3, None),
            KeyBinding::new("cmd-4", SwitchProfile4, None),
            KeyBinding::new("cmd-5", SwitchProfile5, None),
            KeyBinding::new("cmd-6", SwitchProfile6, None),
            KeyBinding::new("cmd-7", SwitchProfile7, None),
            KeyBinding::new("cmd-8", SwitchProfile8, None),
            KeyBinding::new("cmd-9", SwitchProfile9, None),
        ]
    }
    #[cfg(not(target_os = "macos"))]
    {
        vec![
            KeyBinding::new("ctrl-1", SwitchProfile1, None),
            KeyBinding::new("ctrl-2", SwitchProfile2, None),
            KeyBinding::new("ctrl-3", SwitchProfile3, None),
            KeyBinding::new("ctrl-4", SwitchProfile4, None),
            KeyBinding::new("ctrl-5", SwitchProfile5, None),
            KeyBinding::new("ctrl-6", SwitchProfile6, None),
            KeyBinding::new("ctrl-7", SwitchProfile7, None),
            KeyBinding::new("ctrl-8", SwitchProfile8, None),
            KeyBinding::new("ctrl-9", SwitchProfile9, None),
        ]
    }
}

fn main() {
    let app = gpui_kit::application().with_assets(gpui_kit::assets::Assets);
    app.on_reopen(|cx| {
        cx.activate(true);
        if let Some(window) = cx.windows().first().copied() {
            let _ = window.update(cx, |_, window, _| {
                window.activate_window();
            });
        }
    });
    app.run(move |cx| {
        gpui_kit::init(cx);
        cx.set_app_identity("dev.toothpaste.desktop", "toothpaste");
        cx.bind_keys(zoom_key_bindings());
        cx.bind_keys(command_palette_key_bindings());
        cx.bind_keys(chat_paste_key_bindings());
        cx.bind_keys(navigation_history_key_bindings());
        cx.bind_keys(profile_switch_key_bindings());
        apply_tp_theme(ThemePreference::System, DEFAULT_UI_SCALE_PERCENT, None, cx);

        let bounds = Bounds::centered(None, size(px(1280.), px(820.)), cx);
        let options = main_window_options(bounds);

        gpui_kit::open_window(options, cx, |window, cx| {
            apply_tp_theme(
                ThemePreference::System,
                DEFAULT_UI_SCALE_PERCENT,
                Some(window),
                cx,
            );
            let shell = cx.new(|cx| DesktopShell::new(window, cx));
            let back_shell = shell.downgrade();
            cx.on_action(move |_: &NavigateBack, cx| {
                let _ = back_shell.update(cx, |this, cx| {
                    this.navigate_back_from_global_action(cx);
                });
            });
            let forward_shell = shell.downgrade();
            cx.on_action(move |_: &NavigateForward, cx| {
                let _ = forward_shell.update(cx, |this, cx| {
                    this.navigate_forward_from_global_action(cx);
                });
            });
            shell
        })
        .detach_and_log_err(cx);
    });
}

#[cfg(test)]
mod tests {
    use super::{
        DESKTOP_SHELL_KEY_CONTEXT, chat_paste_key_bindings, command_palette_key_bindings,
        main_window_options, navigation_history_key_bindings,
        navigation_history_key_bindings_for_os, profile_switch_key_bindings, zoom_key_bindings,
    };
    use gpui_kit::{Bounds, KeyContext, Keystroke, point, px, size};

    #[test]
    fn zoom_key_bindings_parse_without_panicking() {
        let bindings = zoom_key_bindings();
        assert_eq!(bindings.len(), 5);
        let palette_bindings = command_palette_key_bindings();
        assert_eq!(palette_bindings.len(), 1);
        let paste_bindings = chat_paste_key_bindings();
        assert_eq!(paste_bindings.len(), 1);
    }

    #[test]
    fn profile_switch_key_bindings_parse_all_nine_slots_without_panicking() {
        let bindings = profile_switch_key_bindings();
        assert_eq!(bindings.len(), 9);
    }

    #[test]
    fn navigation_history_key_bindings_parse_without_panicking() {
        let bindings = navigation_history_key_bindings();
        let expected_len = if cfg!(target_os = "macos") { 4 } else { 2 };
        assert_eq!(bindings.len(), expected_len);

        let macos_bindings = navigation_history_key_bindings_for_os(true);
        assert_eq!(macos_bindings.len(), 4);
        assert_eq!(macos_bindings[0].keystrokes().len(), 1);
        assert!(
            Keystroke::parse("cmd-[")
                .unwrap()
                .should_match(&macos_bindings[0].keystrokes()[0])
        );
        assert_eq!(macos_bindings[1].keystrokes().len(), 1);
        assert!(
            Keystroke::parse("cmd-]")
                .unwrap()
                .should_match(&macos_bindings[1].keystrokes()[0])
        );
        assert_eq!(macos_bindings[2].keystrokes().len(), 1);
        assert!(
            Keystroke::parse("cmd-left")
                .unwrap()
                .should_match(&macos_bindings[2].keystrokes()[0])
        );
        assert_eq!(macos_bindings[3].keystrokes().len(), 1);
        assert!(
            Keystroke::parse("cmd-right")
                .unwrap()
                .should_match(&macos_bindings[3].keystrokes()[0])
        );

        let root_ctx = KeyContext::parse("Root").unwrap();
        let shell_ctx = KeyContext::parse(DESKTOP_SHELL_KEY_CONTEXT).unwrap();
        let input_ctx = KeyContext::parse("Input").unwrap();
        let editor_ctx = KeyContext::parse("Input mode=editor").unwrap();

        for binding in &macos_bindings[2..] {
            let predicate = binding
                .predicate()
                .expect("cmd-left/cmd-right must exclude Input context");
            assert!(predicate.eval(std::slice::from_ref(&root_ctx)));
            assert!(predicate.eval(&[root_ctx.clone(), shell_ctx.clone()]));
            assert!(!predicate.eval(&[root_ctx.clone(), shell_ctx.clone(), input_ctx.clone()]));
            assert!(!predicate.eval(&[root_ctx.clone(), shell_ctx.clone(), editor_ctx.clone()]));
        }

        let non_macos_bindings = navigation_history_key_bindings_for_os(false);
        assert_eq!(non_macos_bindings.len(), 2);
        assert_eq!(non_macos_bindings[0].keystrokes().len(), 1);
        assert!(
            Keystroke::parse("alt-left")
                .unwrap()
                .should_match(&non_macos_bindings[0].keystrokes()[0])
        );
        assert_eq!(non_macos_bindings[1].keystrokes().len(), 1);
        assert!(
            Keystroke::parse("alt-right")
                .unwrap()
                .should_match(&non_macos_bindings[1].keystrokes()[0])
        );
    }

    #[test]
    fn main_window_options_enables_custom_transparent_titlebar() {
        let bounds = Bounds::new(point(px(0.), px(0.)), size(px(1280.), px(820.)));
        let options = main_window_options(bounds);
        assert!(options.app_owns_titlebar_drag);
        assert_eq!(options.window_decorations, Some(gpui_kit::WindowDecorations::Client));

        let titlebar = options.titlebar.expect("titlebar options");
        assert!(titlebar.appears_transparent);
        assert_eq!(titlebar.title.as_deref(), Some("toothpaste"));
        if cfg!(target_os = "macos") {
            assert_eq!(
                titlebar.traffic_light_position,
                Some(point(px(12.0), px(10.0)))
            );
        } else {
            assert_eq!(titlebar.traffic_light_position, None);
        }
    }
}
