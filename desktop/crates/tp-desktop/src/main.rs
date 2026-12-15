#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

extern crate gpui_kit as gpui;

mod board_view;
mod chat_view;
mod compat_banner;
mod inbox_view;
mod profile_modal;
mod settings_view;
mod shell;
mod switcher;
mod theme;
mod ui;

use crate::shell::{DesktopShell, ZoomIn, ZoomOut, ZoomReset};
use crate::theme::{ThemePreference, apply_tp_theme};
use gpui_kit::*;
use tp_core::DEFAULT_UI_SCALE_PERCENT;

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

fn main() {
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            cx.bind_keys(zoom_key_bindings());
            apply_tp_theme(ThemePreference::System, DEFAULT_UI_SCALE_PERCENT, None, cx);

            let bounds = Bounds::centered(None, size(px(1280.), px(820.)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("toothpaste".into()),
                    ..Default::default()
                }),
                ..Default::default()
            };

            gpui_kit::open_window(options, cx, |window, cx| {
                apply_tp_theme(
                    ThemePreference::System,
                    DEFAULT_UI_SCALE_PERCENT,
                    Some(window),
                    cx,
                );
                cx.new(|cx| DesktopShell::new(window, cx))
            })
            .detach_and_log_err(cx);
        });
}

#[cfg(test)]
mod tests {
    use super::zoom_key_bindings;

    #[test]
    fn zoom_key_bindings_parse_without_panicking() {
        let bindings = zoom_key_bindings();
        assert_eq!(bindings.len(), 5);
    }
}
