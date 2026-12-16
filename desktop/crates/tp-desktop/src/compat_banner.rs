use crate::shell::DesktopShell;
use crate::theme::TpTheme;
use crate::ui::{PillTone, pill_badge, text_secondary_size};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{IconName, Sizable as _, StyledExt as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, hsla, prelude::FluentBuilder as _,
    px, rems,
};
use tp_core::{
    CapabilityReport, CompatibilityStatus, DesktopUpdateRelease, ServerProfile,
    format_version_label, profile_web_url,
};

pub fn render_compatibility_banner(
    profile: &ServerProfile,
    report: &CapabilityReport,
    current_hash: Option<&str>,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let theme = TpTheme::global(cx).clone();
    let palette = theme.palette;
    let is_frontend = report.status == CompatibilityStatus::FrontendOutdated;

    let (bg_c, border_c, fg_c, icon_c, badge_tone, badge_label) = if is_frontend {
        (
            palette.info.s50,
            palette.info.s200,
            palette.info.s900,
            palette.info.s600,
            PillTone::Info,
            "앱 업데이트 필요",
        )
    } else if report.status == CompatibilityStatus::MetaUnavailable {
        (
            palette.warning.s50,
            palette.warning.s200,
            palette.warning.s900,
            palette.warning.s600,
            PillTone::Warning,
            "구버전 서버 (/api/meta 없음)",
        )
    } else {
        (
            palette.warning.s50,
            palette.warning.s200,
            palette.warning.s900,
            palette.warning.s600,
            PillTone::Warning,
            "서버 버전 불일치",
        )
    };

    let app_label = format_version_label(Some(&report.app_version), "미확인");
    let server_label = if report.status == CompatibilityStatus::MetaUnavailable {
        "/api/meta 미지원".to_string()
    } else {
        format_version_label(report.server_version.as_deref(), "구버전")
    };
    let api_suffix = match report.server_api_version {
        Some(sv) if sv != report.expected_api_version => {
            format!(" · API v{sv} (기대 v{})", report.expected_api_version)
        }
        _ => String::new(),
    };
    let version_line = format!(
        "앱 {app_label} {} 서버 {server_label}{api_suffix}",
        if is_frontend { "→" } else { "vs" }
    );
    let web_url = profile_web_url(profile, current_hash);
    let restricted_count = report.restricted_features.len();
    let details_label = if restricted_count > 0 {
        format!("제한되는 기능 안내 ({restricted_count})")
    } else {
        "제한되는 기능 안내".to_string()
    };

    h_flex()
        .w_full()
        .items_start()
        .justify_between()
        .gap_3()
        .rounded_lg()
        .border_1()
        .border_color(border_c)
        .bg(bg_c)
        .text_color(fg_c)
        .px_3p5()
        .py_2p5()
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .items_start()
                .gap_2p5()
                .child(
                    div()
                        .mt_0p5()
                        .text_color(icon_c)
                        .child(IconName::TriangleAlert),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_1p5()
                        .child(
                            h_flex()
                                .flex_wrap()
                                .items_center()
                                .gap_1p5()
                                .child(pill_badge(badge_label, badge_tone, &palette, None))
                                .child(
                                    div()
                                        .text_sm()
                                        .font_semibold()
                                        .child(profile.display_name().to_string()),
                                )
                                .child(
                                    div()
                                        .font_family(theme.typography.mono_family.clone())
                                        .text_size(text_secondary_size())
                                        .text_color(fg_c)
                                        .child(version_line),
                                ),
                        )
                        .when_some(report.warning_banner.clone(), |col, msg| {
                            col.child(div().text_size(text_secondary_size()).child(msg))
                        })
                        .child(
                            h_flex()
                                .flex_wrap()
                                .items_center()
                                .gap_2()
                                .pt_1()
                                .when(is_frontend, |row| {
                                    row.child(
                                        Button::new("compat-open-app-update")
                                            .primary()
                                            .small()
                                            .icon(IconName::Settings)
                                            .label("앱 업데이트")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.open_settings(cx);
                                            })),
                                    )
                                })
                                .child(
                                    Button::new("compat-open-details")
                                        .secondary()
                                        .small()
                                        .icon(IconName::Info)
                                        .label(details_label)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.open_compat_modal(cx);
                                        })),
                                )
                                .child(
                                    Button::new("compat-open-web")
                                        .primary()
                                        .small()
                                        .icon(IconName::ExternalLink)
                                        .label("웹에서 열기")
                                        .on_click(move |_, _, cx| {
                                            cx.open_url(&web_url);
                                        }),
                                ),
                        ),
                ),
        )
        .child(
            Button::new("compat-dismiss")
                .ghost()
                .small()
                .icon(IconName::Close)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.dismiss_active_compat_banner(cx);
                })),
        )
        .into_any_element()
}

pub fn render_app_update_banner(
    current_version_label: &str,
    release: &DesktopUpdateRelease,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let theme = TpTheme::global(cx).clone();
    let palette = theme.palette;
    let version_line = format!("{current_version_label} → {}", release.tag_name);

    h_flex()
        .w_full()
        .items_center()
        .justify_between()
        .gap_3()
        .rounded_lg()
        .border_1()
        .border_color(palette.info.s200)
        .bg(palette.info.s50)
        .text_color(palette.info.s900)
        .px_3p5()
        .py_2p5()
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(pill_badge("새 버전", PillTone::Info, &palette, None))
                .child(
                    div()
                        .text_sm()
                        .font_semibold()
                        .child(format!("toothpaste {} 업데이트가 있어요", release.tag_name)),
                )
                .child(
                    div()
                        .font_family(theme.typography.mono_family.clone())
                        .text_size(text_secondary_size())
                        .text_color(palette.info.s800)
                        .child(version_line),
                ),
        )
        .child(
            h_flex()
                .flex_shrink_0()
                .items_center()
                .gap_2()
                .child(
                    Button::new("app-update-banner-open")
                        .primary()
                        .small()
                        .icon(IconName::Settings)
                        .label("설정 → 앱 업데이트")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.open_settings(cx);
                        })),
                )
                .child(
                    Button::new("app-update-banner-dismiss")
                        .ghost()
                        .small()
                        .icon(IconName::Close)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.dismiss_update_banner(cx);
                        })),
                ),
        )
        .into_any_element()
}

pub fn render_compatibility_modal(
    profile: &ServerProfile,
    report: &CapabilityReport,
    current_hash: Option<&str>,
    window: &mut Window,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let theme = TpTheme::global(cx).clone();
    let palette = theme.palette;
    let is_frontend = report.status == CompatibilityStatus::FrontendOutdated;
    let app_label = format_version_label(Some(&report.app_version), "미확인");
    let server_label = if report.status == CompatibilityStatus::MetaUnavailable {
        "/api/meta 미지원 (구버전)".to_string()
    } else {
        format_version_label(report.server_version.as_deref(), "구버전")
    };
    let web_url = profile_web_url(profile, current_hash);

    let (status_tone, status_label) = if is_frontend {
        (PillTone::Info, "앱 업데이트 필요")
    } else if report.status == CompatibilityStatus::MetaUnavailable {
        (PillTone::Warning, "/api/meta 없음")
    } else if report.has_warning {
        (PillTone::Warning, "서버 구버전")
    } else {
        (PillTone::Success, "호환됨")
    };

    let features_list = if report.restricted_features.is_empty() {
        div()
            .rounded_lg()
            .border_1()
            .border_color(palette.border)
            .bg(palette.grey.s50)
            .px_4()
            .py_3p5()
            .text_size(text_secondary_size())
            .text_color(palette.text_muted)
            .child(if is_frontend {
                "연결된 서버가 현재 데스크톱 앱보다 최신 버전입니다. 일부 신규 화면은 '웹에서 열기'를 통해 바로 사용할 수 있습니다."
            } else {
                "누락된 기능 키는 없지만 앱과 서버의 버전이 달라 일부 신규 화면이나 API가 다를 수 있습니다. 서버를 최신 버전으로 업데이트해 주세요."
            })
            .into_any_element()
    } else {
        v_flex()
            .gap_2p5()
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .text_sm()
                    .font_semibold()
                    .text_color(palette.text_main)
                    .child(
                        div()
                            .text_color(palette.warning.s600)
                            .child(IconName::TriangleAlert),
                    )
                    .child(format!(
                        "제한되거나 대체 경로로 동작하는 기능 ({}개)",
                        report.restricted_features.len()
                    )),
            )
            .children(report.restricted_features.iter().map(|feature| {
                v_flex()
                    .gap_2()
                    .rounded_lg()
                    .border_1()
                    .border_color(palette.border)
                    .bg(palette.surface)
                    .p_3p5()
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .gap_2()
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .flex_wrap()
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_semibold()
                                            .text_color(palette.text_main)
                                            .child(feature.name.clone()),
                                    )
                                    .child(
                                        div()
                                            .rounded_md()
                                            .bg(palette.grey.s100)
                                            .px_2()
                                            .py(rems(0.15))
                                            .font_family(theme.typography.mono_family.clone())
                                            .text_size(text_secondary_size())
                                            .text_color(palette.text_muted)
                                            .child(feature.key.clone()),
                                    ),
                            )
                            .child(pill_badge(
                                if feature.required {
                                    "필수 기능"
                                } else {
                                    "선택 기능"
                                },
                                if feature.required {
                                    PillTone::Warning
                                } else {
                                    PillTone::Neutral
                                },
                                &palette,
                                None,
                            )),
                    )
                    .child(
                        div()
                            .text_size(text_secondary_size())
                            .text_color(palette.text_muted)
                            .child(feature.description.clone()),
                    )
                    .child(
                        div()
                            .text_size(text_secondary_size())
                            .text_color(palette.text_main)
                            .child(format!("영향 범위: {}", feature.impact)),
                    )
                    .when(!feature.affected_areas.is_empty(), |col| {
                        col.child(h_flex().flex_wrap().gap_1p5().pt_0p5().children(
                            feature.affected_areas.iter().map(|area| {
                                div()
                                    .rounded_md()
                                    .border_1()
                                    .border_color(palette.border)
                                    .bg(palette.grey.s50)
                                    .px_2p5()
                                    .py(rems(0.15))
                                    .text_size(text_secondary_size())
                                    .text_color(palette.text_muted)
                                    .child(area.clone())
                            }),
                        ))
                    })
            }))
            .into_any_element()
    };

    let viewport_h = window.viewport_size().height;
    let rem_size = window.rem_size();
    let max_h = (viewport_h - rems(3.).to_pixels(rem_size)).max(px(360.));
    let card_h = rems(42.).to_pixels(rem_size).min(max_h);

    div()
        .id("compat-modal-backdrop")
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .bg(hsla(0., 0., 0., 0.55))
        .p_6()
        .on_click(cx.listener(|this, _, window, cx| {
            this.close_compat_modal(window, cx);
        }))
        .child(
            v_flex()
                .id("compat-modal-card")
                .w(rems(39.))
                .max_w_full()
                .h(card_h)
                .max_h(max_h)
                .rounded_xl()
                .border_1()
                .border_color(palette.border)
                .bg(palette.surface)
                .text_color(palette.text_main)
                .shadow_lg()
                .overflow_hidden()
                .on_click(|_, _, cx| {
                    cx.stop_propagation();
                })
                .child(
                    h_flex()
                        .flex_shrink_0()
                        .justify_between()
                        .items_center()
                        .border_b_1()
                        .border_color(palette.border)
                        .px_6()
                        .py_4()
                        .child(
                            h_flex()
                                .gap_2p5()
                                .items_center()
                                .child(
                                    div()
                                        .text_lg()
                                        .font_bold()
                                        .text_color(palette.text_main)
                                        .child("서버 호환성 및 제한되는 기능"),
                                )
                                .child(pill_badge(status_label, status_tone, &palette, None)),
                        )
                        .child(
                            Button::new("compat-modal-close-x")
                                .ghost()
                                .small()
                                .icon(IconName::Close)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.close_compat_modal(window, cx);
                                })),
                        ),
                )
                .child(
                    div().flex_1().min_h_0().w_full().overflow_hidden().child(
                        v_flex()
                            .id("compat-modal-scroll")
                            .size_full()
                            .overflow_y_scrollbar()
                            .gap_3p5()
                            .px_6()
                            .py_5()
                            .child(
                                v_flex()
                                    .gap_2p5()
                                    .rounded_lg()
                                    .border_1()
                                    .border_color(palette.border)
                                    .bg(palette.grey.s50)
                                    .p_4()
                                    .child(
                                        h_flex()
                                            .justify_between()
                                            .items_center()
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .font_semibold()
                                                    .text_color(palette.text_main)
                                                    .child(profile.display_name().to_string()),
                                            )
                                            .child(
                                                div()
                                                    .font_family(
                                                        theme.typography.mono_family.clone(),
                                                    )
                                                    .text_size(text_secondary_size())
                                                    .text_color(palette.text_muted)
                                                    .child(profile.host_label()),
                                            ),
                                    )
                                    .child(
                                        h_flex()
                                            .gap_2p5()
                                            .child(
                                                v_flex()
                                                    .flex_1()
                                                    .gap_1()
                                                    .rounded_md()
                                                    .border_1()
                                                    .border_color(palette.border)
                                                    .bg(palette.surface)
                                                    .px_3p5()
                                                    .py_2p5()
                                                    .child(
                                                        div()
                                                            .text_size(text_secondary_size())
                                                            .text_color(palette.text_muted)
                                                            .child("현재 데스크톱 앱 버전"),
                                                    )
                                                    .child(
                                                        div()
                                                            .font_family(
                                                                theme.typography.mono_family.clone(),
                                                            )
                                                            .text_size(text_secondary_size())
                                                            .font_semibold()
                                                            .text_color(palette.text_main)
                                                            .child(format!(
                                                                "{app_label} (기대 API v{})",
                                                                report.expected_api_version
                                                            )),
                                                    ),
                                            )
                                            .child(
                                                v_flex()
                                                    .flex_1()
                                                    .gap_1()
                                                    .rounded_md()
                                                    .border_1()
                                                    .border_color(palette.border)
                                                    .bg(palette.surface)
                                                    .px_3p5()
                                                    .py_2p5()
                                                    .child(
                                                        div()
                                                            .text_size(text_secondary_size())
                                                            .text_color(palette.text_muted)
                                                            .child("연결된 서버 버전"),
                                                    )
                                                    .child(
                                                        div()
                                                            .font_family(
                                                                theme.typography.mono_family.clone(),
                                                            )
                                                            .text_size(text_secondary_size())
                                                            .font_semibold()
                                                            .text_color(palette.text_main)
                                                            .child(match report.server_api_version {
                                                                Some(v) => {
                                                                    format!(
                                                                        "{server_label} (API v{v})"
                                                                    )
                                                                }
                                                                None => server_label,
                                                            }),
                                                    ),
                                            ),
                                    ),
                            )
                            .when(report.status == CompatibilityStatus::MetaUnavailable, |col| {
                                let msg = if profile.meta_legacy {
                                    "이 서버는 GET /api/meta 엔드포인트가 없는 구버전(404)입니다. 지원 기능을 확인할 수 없어 최신 원격 기능을 제한하고 폴링 등 안전한 대체 경로로 동작합니다."
                                } else {
                                    "서버 버전 정보(/api/meta)를 아직 확인하지 못했거나 지원하지 않습니다. 확인 전까지 실시간 스트림 대신 폴링 등 안전한 대체 경로로 동작합니다."
                                };
                                col.child(
                                    div()
                                        .rounded_lg()
                                        .border_1()
                                        .border_color(palette.warning.s200)
                                        .bg(palette.warning.s50)
                                        .text_color(palette.warning.s900)
                                        .px_3p5()
                                        .py_2p5()
                                        .text_size(text_secondary_size())
                                        .child(msg),
                                )
                            })
                            .child(features_list),
                    ),
                )
                .child(
                    h_flex()
                        .flex_shrink_0()
                        .justify_between()
                        .items_center()
                        .border_t_1()
                        .border_color(palette.border)
                        .bg(palette.grey.s50)
                        .px_6()
                        .py_3p5()
                        .child(
                            div()
                                .text_size(text_secondary_size())
                                .text_color(palette.text_muted)
                                .child("전체 대시보드는 웹에서 바로 열 수 있어요."),
                        )
                        .child(
                            h_flex()
                                .gap_2p5()
                                .items_center()
                                .child(
                                    Button::new("compat-modal-open-web")
                                        .primary()
                                        .icon(IconName::ExternalLink)
                                        .label("웹에서 열기")
                                        .on_click(move |_, _, cx| {
                                            cx.open_url(&web_url);
                                        }),
                                )
                                .child(
                                    Button::new("compat-modal-close")
                                        .secondary()
                                        .label("닫기")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.close_compat_modal(window, cx);
                                        })),
                                ),
                        ),
                ),
        )
        .into_any_element()
}
