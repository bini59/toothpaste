extern crate gpui_kit as gpui;

use gpui_kit::component::button::*;
use gpui_kit::component::label::Label;
use gpui_kit::component::*;
use gpui_kit::*;
use tp_core::{ProfileStore, TP_CORE_VERSION};

pub struct DesktopShell {
    profile_summary: String,
    profile_count: usize,
}

impl DesktopShell {
    fn new() -> Self {
        match ProfileStore::open_native() {
            Ok(store) => {
                let profiles = store.profiles();
                let summary = match store.active_profile() {
                    Some(active) => format!("{} ({})", active.display_name(), active.host_label()),
                    None => "연결된 서버 프로필 없음".to_string(),
                };
                Self {
                    profile_summary: summary,
                    profile_count: profiles.len(),
                }
            }
            Err(_) => Self {
                profile_summary: "프로필 저장소 초기화 대기 중".to_string(),
                profile_count: 0,
            },
        }
    }
}

impl Render for DesktopShell {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .v_flex()
            .gap_3()
            .size_full()
            .items_center()
            .justify_center()
            .child(Label::new("toothpaste"))
            .child(Label::new(format!(
                "tp-core v{TP_CORE_VERSION} · 프로필 {}개 · {}",
                self.profile_count, self.profile_summary
            )))
            .child(
                Button::new("status-ok")
                    .primary()
                    .icon(IconName::Check)
                    .label("GPUI 부트스트랩 준비 완료"),
            )
    }
}

fn main() {
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);

            let bounds = Bounds::centered(None, size(px(960.), px(640.)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("toothpaste".into()),
                    ..Default::default()
                }),
                ..Default::default()
            };

            gpui_kit::open_window(options, cx, |_, cx| cx.new(|_| DesktopShell::new()))
                .detach_and_log_err(cx);
        });
}
