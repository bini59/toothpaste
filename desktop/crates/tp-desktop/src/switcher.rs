use crate::shell::DesktopShell;
use crate::theme::{TpTheme, profile_color_tokens};
use crate::ui::{PillTone, pill_badge, text_secondary_size};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{Icon, IconName, Sizable as _, StyledExt as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, Pixels,
    StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _, px, rems,
};
use tp_core::{
    CompatibilityStatus, ProfileConnectionStatus, ProfileSwitcherEntry, ProfileSwitcherSummary,
};

/// Compact top padding for the sidebar switcher header directly below the custom titlebar.
fn sidebar_header_top_padding() -> Pixels {
    px(12.)
}

fn switcher_dropdown_top_offset(rem_size: Pixels) -> Pixels {
    sidebar_header_top_padding() + rems(4.75).to_pixels(rem_size)
}

pub fn render_switcher_trigger(
    summary: &ProfileSwitcherSummary,
    open: bool,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let theme = TpTheme::global(cx).clone();
    let palette = theme.palette;

    let active_entry = summary
        .entries
        .iter()
        .find(|e| e.is_active)
        .or_else(|| summary.entries.first());

    let Some(active) = active_entry else {
        return div()
            .flex_shrink_0()
            .pt(sidebar_header_top_padding())
            .px_3()
            .pb_3()
            .border_b_1()
            .border_color(palette.border)
            .child(
                Button::new("switcher-add-first")
                    .primary()
                    .icon(IconName::Plus)
                    .label("서버 프로필 추가")
                    .w_full()
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_add_profile_modal(window, cx);
                    })),
            )
            .into_any_element();
    };

    let tokens = profile_color_tokens(&palette, active.profile.color);
    let title = active.profile.display_name().to_string();
    let initial = title
        .chars()
        .next()
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_else(|| "S".to_string());
    let host = active.profile.host_label();
    let compat_label = active
        .compatibility
        .has_warning
        .then(|| active.compatibility.short_badge_label.clone())
        .flatten();
    let compat_tone = if active.compatibility.status == CompatibilityStatus::FrontendOutdated {
        PillTone::Info
    } else {
        PillTone::Warning
    };

    let avatar = div()
        .relative()
        .size(rems(2.0))
        .flex_shrink_0()
        .rounded_lg()
        .bg(tokens.dot)
        .flex()
        .items_center()
        .justify_center()
        .text_sm()
        .font_bold()
        .text_color(palette.white)
        .child(initial)
        .when(summary.any_urgent, |el| {
            el.child(
                div()
                    .absolute()
                    .top(px(-2.))
                    .right(px(-2.))
                    .size(rems(0.6))
                    .rounded_full()
                    .bg(palette.danger.s500)
                    .border_1()
                    .border_color(palette.surface),
            )
        });

    let other_badge = (summary.entries.len() > 1 && summary.other_total > 0).then(|| {
        let tone = if summary.other_urgent > 0 {
            PillTone::Danger
        } else {
            PillTone::Info
        };
        pill_badge(format!("+{}", summary.other_total), tone, &palette, None)
    });

    div()
        .flex_shrink_0()
        .pt(sidebar_header_top_padding())
        .px_3()
        .pb_3()
        .border_b_1()
        .border_color(palette.border)
        .child(
            h_flex()
                .id("profile-switcher-trigger")
                .cursor_pointer()
                .w_full()
                .gap_2p5()
                .items_center()
                .rounded_lg()
                .border_1()
                .border_color(if open {
                    palette.primary_scale.s300
                } else {
                    palette.border
                })
                .bg(palette.grey.s50)
                .hover(|s| s.bg(palette.grey.s100))
                .px_3()
                .py_2p5()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.toggle_switcher(cx);
                }))
                .child(avatar)
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_0p5()
                        .child(
                            h_flex()
                                .gap_1p5()
                                .items_center()
                                .min_w_0()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_semibold()
                                        .text_color(palette.text_main)
                                        .truncate()
                                        .child(title),
                                )
                                .when_some(compat_label, |row, lbl| {
                                    row.child(pill_badge(
                                        lbl,
                                        compat_tone,
                                        &palette,
                                        Some(IconName::TriangleAlert),
                                    ))
                                }),
                        )
                        .child(
                            div()
                                .font_family(theme.typography.mono_family.clone())
                                .text_size(text_secondary_size())
                                .text_color(palette.text_muted)
                                .truncate()
                                .child(host),
                        ),
                )
                .when_some(other_badge, |row, b| row.child(b))
                .child(
                    div()
                        .text_color(palette.text_muted)
                        .child(Icon::new(IconName::ChevronsUpDown).size(rems(1.0))),
                ),
        )
        .into_any_element()
}

pub fn render_switcher_dropdown(
    summary: &ProfileSwitcherSummary,
    rem_size: Pixels,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let theme = TpTheme::global(cx).clone();
    let palette = theme.palette;

    let rows: Vec<AnyElement> = summary
        .entries
        .iter()
        .enumerate()
        .map(|(idx, entry)| render_switcher_row(idx, entry, &theme, cx))
        .collect();

    div()
        .id("profile-switcher-backdrop")
        .absolute()
        .inset_0()
        .on_click(cx.listener(|this, _, _, cx| {
            this.close_switcher(cx);
        }))
        .child(
            v_flex()
                .id("profile-switcher-menu")
                .absolute()
                .top(switcher_dropdown_top_offset(rem_size))
                .left(rems(0.75))
                .w(rems(21.0))
                .rounded_xl()
                .border_1()
                .border_color(palette.border)
                .bg(palette.surface)
                .shadow_lg()
                .p_2()
                .gap_1p5()
                .on_click(|_, _, cx| {
                    cx.stop_propagation();
                })
                .child(
                    div()
                        .px_2p5()
                        .py_1()
                        .text_size(text_secondary_size())
                        .font_semibold()
                        .text_color(palette.text_muted)
                        .child("연결할 서버"),
                )
                .child(
                    v_flex()
                        .id("profile-switcher-scroll")
                        .max_h(rems(22.0))
                        .overflow_y_scrollbar()
                        .gap_1()
                        .children(rows),
                )
                .child(
                    div()
                        .pt_1p5()
                        .mt_0p5()
                        .border_t_1()
                        .border_color(palette.border)
                        .child(
                            Button::new("switcher-add-server")
                                .ghost()
                                .icon(IconName::Plus)
                                .label("서버 추가")
                                .w_full()
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.open_add_profile_modal(window, cx);
                                })),
                        ),
                ),
        )
        .into_any_element()
}

fn render_switcher_row(
    idx: usize,
    entry: &ProfileSwitcherEntry,
    theme: &TpTheme,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let palette = theme.palette;
    let tokens = profile_color_tokens(&palette, entry.profile.color);
    let profile_id = entry.profile.id.clone();
    let edit_profile = entry.profile.clone();
    let title = entry.profile.display_name().to_string();
    let host_line = match &entry.profile.login {
        Some(login) if !login.trim().is_empty() => {
            format!("{} · {}", entry.profile.host_label(), login)
        }
        _ => entry.profile.host_label(),
    };
    let compat_badge = entry
        .compatibility
        .has_warning
        .then(|| entry.compatibility.short_badge_label.clone())
        .flatten();
    let compat_tone = if entry.compatibility.status == CompatibilityStatus::FrontendOutdated {
        PillTone::Info
    } else {
        PillTone::Warning
    };

    let status_el: Option<AnyElement> = match entry.status {
        ProfileConnectionStatus::Offline => {
            Some(pill_badge("오프라인", PillTone::Neutral, &palette, None))
        }
        ProfileConnectionStatus::Unauthorized => {
            let lbl = entry
                .status_label
                .as_deref()
                .unwrap_or("로그인 필요")
                .to_string();
            Some(pill_badge(lbl, PillTone::Warning, &palette, None))
        }
        ProfileConnectionStatus::Online
            if entry.badge.urgent > 0 || entry.badge.total_badge_count > 0 =>
        {
            let count_tone = if entry.badge.urgent > 0 {
                PillTone::Danger
            } else if entry.badge.action > 0 {
                PillTone::Warning
            } else {
                PillTone::Info
            };
            Some(
                h_flex()
                    .gap_1()
                    .items_center()
                    .when(entry.badge.urgent > 0, |row| {
                        row.child(div().size(px(8.)).rounded_full().bg(palette.danger.s500))
                    })
                    .when(entry.badge.total_badge_count > 0, |row| {
                        row.child(pill_badge(
                            entry.badge.total_badge_count.to_string(),
                            count_tone,
                            &palette,
                            None,
                        ))
                    })
                    .into_any_element(),
            )
        }
        _ => None,
    };

    h_flex()
        .gap_1()
        .items_center()
        .rounded_lg()
        .px_1p5()
        .py_1()
        .bg(if entry.is_active {
            palette.primary_scale.s50
        } else {
            gpui_kit::transparent_black()
        })
        .hover(|s| {
            if entry.is_active {
                s
            } else {
                s.bg(palette.grey.s50)
            }
        })
        .child(
            h_flex()
                .id(("switcher-select", idx))
                .flex_1()
                .min_w_0()
                .cursor_pointer()
                .gap_2p5()
                .items_center()
                .px_1p5()
                .py_1()
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.select_profile(&profile_id, window, cx);
                }))
                .child(
                    div()
                        .size(rems(0.6))
                        .flex_shrink_0()
                        .rounded_full()
                        .bg(tokens.dot),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_0p5()
                        .child(
                            h_flex()
                                .gap_1p5()
                                .items_center()
                                .min_w_0()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_semibold()
                                        .text_color(palette.text_main)
                                        .truncate()
                                        .child(title),
                                )
                                .when_some(compat_badge, |row, lbl| {
                                    row.child(pill_badge(lbl, compat_tone, &palette, None))
                                }),
                        )
                        .child(
                            div()
                                .font_family(theme.typography.mono_family.clone())
                                .text_size(text_secondary_size())
                                .text_color(palette.text_muted)
                                .truncate()
                                .child(host_line),
                        ),
                )
                .when_some(status_el, |row, st| row.child(st))
                .when(entry.is_active, |row| {
                    row.child(
                        div()
                            .text_color(palette.primary)
                            .child(Icon::new(IconName::Check).size(rems(1.0))),
                    )
                }),
        )
        .child(
            Button::new(("switcher-edit", idx))
                .ghost()
                .small()
                .icon(IconName::Settings2)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.open_edit_profile_modal(edit_profile.clone(), window, cx);
                })),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switcher_dropdown_clears_trigger_below_titlebar() {
        let offset = switcher_dropdown_top_offset(px(16.));
        assert_eq!(offset, px(12.) + px(76.));
    }
}
