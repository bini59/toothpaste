#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

extern crate gpui_kit as gpui;

mod board_view;
mod chat_view;
mod compat_banner;
mod inbox_view;
mod profile_modal;
mod shell;
mod switcher;
mod theme;
mod ui;

use crate::shell::DesktopShell;
use crate::theme::{ThemePreference, apply_tp_theme};
use gpui_kit::*;

fn main() {
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            apply_tp_theme(ThemePreference::System, None, cx);

            let bounds = Bounds::centered(None, size(px(1200.), px(780.)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("toothpaste".into()),
                    ..Default::default()
                }),
                ..Default::default()
            };

            gpui_kit::open_window(options, cx, |window, cx| {
                apply_tp_theme(ThemePreference::System, Some(window), cx);
                cx.new(|cx| DesktopShell::new(window, cx))
            })
            .detach_and_log_err(cx);
        });
}
