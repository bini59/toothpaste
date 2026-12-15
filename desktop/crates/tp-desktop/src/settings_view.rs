use crate::shell::{DesktopShell, display_app_version};
use crate::theme::TpTheme;
use crate::ui::{
    PillTone, format_relative_time, pill_badge, server_color_badge, text_secondary_size,
};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{Disableable as _, IconName, Sizable as _, StyledExt as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _,
    div, prelude::FluentBuilder as _, relative, rems,
};
use tp_core::{
    DesktopPlatform, DesktopUpdateRelease, DownloadProgress, ServerProfile, profile_web_url,
    summarize_release_notes,
};

const RELEASES_FALLBACK_URL: &str = "https://github.com/bini59/toothpaste/releases";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AppUpdatePhase {
    #[default]
    Idle,
    Checking,
    Downloading,
    Installing,
    Restarting,
}

impl AppUpdatePhase {
    pub fn is_busy(self) -> bool {
        !matches!(self, Self::Idle)
    }
}

#[derive(Debug, Clone)]
pub struct AppUpdateState {
    pub platform: DesktopPlatform,
    pub phase: AppUpdatePhase,
    pub latest: Option<DesktopUpdateRelease>,
    pub update_available: bool,
    pub progress: Option<DownloadProgress>,
    pub last_checked_at: Option<String>,
    pub error: Option<String>,
}

impl AppUpdateState {
    pub fn new() -> Self {
        Self {
            platform: DesktopPlatform::current(),
            phase: AppUpdatePhase::Idle,
            latest: None,
            update_available: false,
            progress: None,
            last_checked_at: None,
            error: None,
        }
    }
}

impl Default for AppUpdateState {
    fn default() -> Self {
        Self::new()
    }
}

fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    if bytes as f64 >= MB {
        format!("{:.1} MB", bytes as f64 / MB)
    } else if bytes as f64 >= KB {
        format!("{:.0} KB", bytes as f64 / KB)
    } else {
        format!("{bytes} B")
    }
}

pub fn render_settings_view(
    shell: &DesktopShell,
    profile: Option<&ServerProfile>,
    theme: &TpTheme,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let palette = theme.palette;
    let state = &shell.update_state;
    let is_busy = state.phase.is_busy();
    let current_ver_label = display_app_version();

    let (status_label, status_tone) = match state.phase {
        AppUpdatePhase::Checking => ("업데이트 확인 중…".to_string(), PillTone::Info),
        AppUpdatePhase::Downloading => ("다운로드 중…".to_string(), PillTone::Info),
        AppUpdatePhase::Installing => ("무결성 검증 및 설치 준비 중…".to_string(), PillTone::Info),
        AppUpdatePhase::Restarting => ("앱 재실행 중…".to_string(), PillTone::Info),
        AppUpdatePhase::Idle => {
            if state.update_available {
                let tag = state
                    .latest
                    .as_ref()
                    .map(|r| r.tag_name.as_str())
                    .unwrap_or("새 버전");
                (format!("새 버전 {tag}"), PillTone::Primary)
            } else if state.latest.is_some() {
                ("최신 버전".to_string(), PillTone::Success)
            } else if state.last_checked_at.is_some() {
                ("지원 에셋 없음".to_string(), PillTone::Neutral)
            } else {
                ("미확인".to_string(), PillTone::Neutral)
            }
        }
    };

    let latest_ver_text = match &state.latest {
        Some(rel) => rel.tag_name.clone(),
        None if state.phase == AppUpdatePhase::Checking => "확인 중…".to_string(),
        None if state.last_checked_at.is_some() => "해당 플랫폼 릴리즈 없음".to_string(),
        None => "확인 전".to_string(),
    };
    let latest_sub_text = match &state.latest {
        Some(rel) => {
            let published = rel
                .published_at
                .as_deref()
                .map(format_relative_time)
                .filter(|s| !s.is_empty());
            match published {
                Some(ts) => format!("{} · {}", rel.asset.name, ts),
                None => rel.asset.name.clone(),
            }
        }
        None => state
            .last_checked_at
            .as_deref()
            .map(|ts| format!("마지막 확인: {}", format_relative_time(ts)))
            .unwrap_or_else(|| "GitHub Releases에서 최신 데스크톱 빌드를 확인합니다.".to_string()),
    };

    let notes_summary = state
        .latest
        .as_ref()
        .map(|rel| summarize_release_notes(&rel.notes, 8, 600))
        .filter(|s| !s.is_empty());
    let release_url = state
        .latest
        .as_ref()
        .map(|rel| rel.html_url.clone())
        .filter(|u| !u.trim().is_empty())
        .unwrap_or_else(|| RELEASES_FALLBACK_URL.to_string());

    let platform_hint = match state.platform {
        DesktopPlatform::MacosArm64 => {
            "macOS에서는 .app.tar.gz를 내려받아 SHA-256 검증 후 현재 .app을 원자적으로 교체하고 자동으로 재실행합니다."
        }
        DesktopPlatform::WindowsX64Msi => {
            "Windows MSI 설치판에서는 새 .msi를 검증한 뒤 msiexec(/passive)로 업그레이드합니다."
        }
        DesktopPlatform::WindowsX64Portable => {
            "Windows 포터블 ZIP에서는 압축 해제 및 검증 후 tp-desktop.exe를 자동 교체하고 재실행합니다."
        }
        DesktopPlatform::Unsupported => {
            "현재 플랫폼에서는 인앱 자동 교체가 지원되지 않습니다. GitHub Releases에서 수동으로 설치해 주세요."
        }
    };

    let progress_section = if matches!(
        state.phase,
        AppUpdatePhase::Downloading | AppUpdatePhase::Installing | AppUpdatePhase::Restarting
    ) {
        let (label, fraction) = match state.phase {
            AppUpdatePhase::Downloading => {
                if let Some(p) = state.progress {
                    let frac = p.fraction().unwrap_or(0.0);
                    let desc = match (p.percent(), p.total_bytes) {
                        (Some(pct), Some(total)) => format!(
                            "다운로드 중… {pct}% ({} / {})",
                            format_bytes(p.downloaded_bytes),
                            format_bytes(total)
                        ),
                        _ => format!("다운로드 중… {}", format_bytes(p.downloaded_bytes)),
                    };
                    (desc, frac)
                } else {
                    ("다운로드 준비 중…".to_string(), 0.0)
                }
            }
            AppUpdatePhase::Installing => (
                "SHA-256 무결성 검증 및 교체 헬퍼를 준비하고 있어요…".to_string(),
                1.0,
            ),
            AppUpdatePhase::Restarting => {
                ("업데이트를 적용하고 앱을 다시 실행하고 있어요…".to_string(), 1.0)
            }
            _ => (String::new(), 0.0),
        };

        Some(
            v_flex()
                .gap_2()
                .rounded_lg()
                .border_1()
                .border_color(palette.info.s200)
                .bg(palette.info.s50)
                .px_3p5()
                .py_3()
                .child(
                    div()
                        .text_size(text_secondary_size())
                        .font_medium()
                        .text_color(palette.info.s900)
                        .child(label),
                )
                .child(
                    div()
                        .w_full()
                        .h(rems(0.5))
                        .rounded_full()
                        .bg(palette.info.s200)
                        .overflow_hidden()
                        .child(
                            div()
                                .h_full()
                                .w(relative(fraction.clamp(0.0, 1.0)))
                                .rounded_full()
                                .bg(palette.primary),
                        ),
                ),
        )
    } else {
        None
    };

    let can_install = state.update_available
        && state.latest.is_some()
        && state.platform != DesktopPlatform::Unsupported
        && !is_busy;

    let web_settings_url = profile.map(|p| profile_web_url(p, Some("#settings")));

    v_flex()
        .id("settings-view-scroll")
        .flex_1()
        .min_h_0()
        .overflow_y_scrollbar()
        .p_6()
        .child(
            v_flex()
                .w_full()
                .max_w(rems(48.))
                .mx_auto()
                .gap_5()
                // Card 1: App Update
                .child(
                    v_flex()
                        .gap_4()
                        .rounded_xl()
                        .border_1()
                        .border_color(palette.border)
                        .bg(palette.surface)
                        .p_6()
                        .child(
                            h_flex()
                                .justify_between()
                                .items_center()
                                .gap_3()
                                .child(
                                    h_flex()
                                        .gap_2p5()
                                        .items_center()
                                        .child(
                                            div()
                                                .text_xl()
                                                .font_bold()
                                                .text_color(palette.text_main)
                                                .child("앱 업데이트"),
                                        )
                                        .child(pill_badge(status_label, status_tone, &palette, None)),
                                )
                                .child(
                                    div()
                                        .text_size(text_secondary_size())
                                        .text_color(palette.text_muted)
                                        .child(state.platform.label()),
                                ),
                        )
                        .child(
                            h_flex()
                                .gap_3()
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .gap_1()
                                        .rounded_lg()
                                        .border_1()
                                        .border_color(palette.border)
                                        .bg(palette.grey.s50)
                                        .px_3p5()
                                        .py_3()
                                        .child(
                                            div()
                                                .text_size(text_secondary_size())
                                                .text_color(palette.text_muted)
                                                .child("현재 앱 버전"),
                                        )
                                        .child(
                                            div()
                                                .font_family(theme.typography.mono_family.clone())
                                                .text_sm()
                                                .font_semibold()
                                                .text_color(palette.text_main)
                                                .child(current_ver_label),
                                        ),
                                )
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .gap_1()
                                        .rounded_lg()
                                        .border_1()
                                        .border_color(palette.border)
                                        .bg(palette.grey.s50)
                                        .px_3p5()
                                        .py_3()
                                        .child(
                                            div()
                                                .text_size(text_secondary_size())
                                                .text_color(palette.text_muted)
                                                .child("최신 버전"),
                                        )
                                        .child(
                                            div()
                                                .font_family(theme.typography.mono_family.clone())
                                                .text_sm()
                                                .font_semibold()
                                                .text_color(palette.text_main)
                                                .child(latest_ver_text),
                                        )
                                        .child(
                                            div()
                                                .text_size(text_secondary_size())
                                                .text_color(palette.text_muted)
                                                .truncate()
                                                .child(latest_sub_text),
                                        ),
                                ),
                        )
                        .when_some(notes_summary, |card, summary| {
                            let url = release_url.clone();
                            card.child(
                                v_flex()
                                    .gap_2()
                                    .rounded_lg()
                                    .border_1()
                                    .border_color(palette.border)
                                    .bg(palette.grey.s50)
                                    .p_3p5()
                                    .child(
                                        h_flex()
                                            .justify_between()
                                            .items_center()
                                            .child(
                                                div()
                                                    .text_size(text_secondary_size())
                                                    .font_semibold()
                                                    .text_color(palette.text_main)
                                                    .child("릴리즈 노트 요약"),
                                            )
                                            .child(
                                                Button::new("settings-update-open-notes")
                                                    .ghost()
                                                    .small()
                                                    .icon(IconName::ExternalLink)
                                                    .label("전체 보기")
                                                    .on_click(move |_, _, cx| {
                                                        cx.open_url(&url);
                                                    }),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_size(text_secondary_size())
                                            .text_color(palette.text_muted)
                                            .child(summary),
                                    ),
                            )
                        })
                        .when_some(progress_section, |card, prog| card.child(prog))
                        .when_some(state.error.clone(), |card, err| {
                            let fallback_url = release_url.clone();
                            card.child(
                                v_flex()
                                    .gap_2()
                                    .rounded_lg()
                                    .border_1()
                                    .border_color(palette.danger.s200)
                                    .bg(palette.danger.s50)
                                    .text_color(palette.danger.s900)
                                    .px_3p5()
                                    .py_3()
                                    .child(
                                        h_flex()
                                            .gap_2()
                                            .items_start()
                                            .child(
                                                div()
                                                    .mt_0p5()
                                                    .text_color(palette.danger.s600)
                                                    .child(IconName::TriangleAlert),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .text_size(text_secondary_size())
                                                    .child(err),
                                            ),
                                    )
                                    .child(
                                        h_flex().child(
                                            Button::new("settings-update-manual-download")
                                                .secondary()
                                                .small()
                                                .icon(IconName::ExternalLink)
                                                .label("GitHub Releases 열기")
                                                .on_click(move |_, _, cx| {
                                                    cx.open_url(&fallback_url);
                                                }),
                                        ),
                                    ),
                            )
                        })
                        .child(
                            h_flex()
                                .flex_wrap()
                                .items_center()
                                .gap_2p5()
                                .child(
                                    Button::new("settings-check-update")
                                        .secondary()
                                        .disabled(is_busy)
                                        .icon(IconName::RefreshCw)
                                        .label(if state.phase == AppUpdatePhase::Checking {
                                            "확인 중…"
                                        } else {
                                            "업데이트 확인"
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.check_for_app_update(cx);
                                        })),
                                )
                                .when(state.update_available, |row| {
                                    row.child(
                                        Button::new("settings-install-update")
                                            .primary()
                                            .disabled(!can_install)
                                            .label(match state.phase {
                                                AppUpdatePhase::Downloading => "다운로드 중…",
                                                AppUpdatePhase::Installing => "검증 및 적용 중…",
                                                AppUpdatePhase::Restarting => "재실행 중…",
                                                _ => "다운로드 및 업데이트",
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.start_app_update_download(cx);
                                            })),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .text_size(text_secondary_size())
                                .text_color(palette.text_muted)
                                .child(platform_hint),
                        ),
                )
                // Card 2: Server Settings (Web Dashboard shortcut)
                .child(
                    v_flex()
                        .gap_3()
                        .rounded_xl()
                        .border_1()
                        .border_color(palette.border)
                        .bg(palette.surface)
                        .p_6()
                        .child(
                            h_flex()
                                .gap_2p5()
                                .items_center()
                                .child(
                                    div()
                                        .text_lg()
                                        .font_bold()
                                        .text_color(palette.text_main)
                                        .child("서버 설정 (웹 대시보드)"),
                                )
                                .when_some(profile, |row, p| {
                                    row.child(server_color_badge(p.display_name(), p.color, &palette))
                                }),
                        )
                        .child(
                            div()
                                .text_size(text_secondary_size())
                                .text_color(palette.text_muted)
                                .child(
                                    "프로젝트·자동화·알림·서버 업데이트 등 서버 측 설정은 웹 대시보드(#settings)에서 관리할 수 있어요.",
                                ),
                        )
                        .when_some(web_settings_url, |col, url| {
                            col.child(
                                h_flex().pt_1().child(
                                    Button::new("settings-open-web")
                                        .secondary()
                                        .icon(IconName::ExternalLink)
                                        .label("웹에서 열기")
                                        .on_click(move |_, _, cx| {
                                            cx.open_url(&url);
                                        }),
                                ),
                            )
                        }),
                ),
        )
        .into_any_element()
}
