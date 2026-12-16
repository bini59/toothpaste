use crate::shell::DesktopShell;
use crate::theme::{TpPalette, TpTheme, profile_color_tokens};
use crate::ui::{PillTone, pill_badge, text_secondary_size};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Icon, IconName, Sizable as _, StyledExt as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, Context, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Pixels,
    StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _, px, rems,
};
use tp_core::{
    CompatibilityStatus, ProfileConnectionStatus, ProfileSwitcherEntry, ProfileSwitcherSummary,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionDotTone {
    /// Green: live SSE connected.
    Connected,
    /// Amber/orange: reconnecting or polling fallback.
    Reconnecting,
    /// Red: disconnected, offline, or auth error.
    Disconnected,
}

impl ConnectionDotTone {
    pub fn color(self, palette: &TpPalette) -> Hsla {
        match self {
            Self::Connected => palette.success.s500,
            Self::Reconnecting => palette.warning.s500,
            Self::Disconnected => palette.danger.s500,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveConnectionIndicator {
    pub tone: ConnectionDotTone,
    pub tooltip: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SidebarMoreIndicator {
    pub active: bool,
    pub open: bool,
    pub gardener_pending: usize,
    pub server_update_version: Option<String>,
    pub active_label: Option<String>,
}

impl SidebarMoreIndicator {
    pub fn badge_tone(&self) -> Option<PillTone> {
        if self.gardener_pending > 0 {
            Some(PillTone::Warning)
        } else if self
            .server_update_version
            .as_deref()
            .is_some_and(|v| !v.trim().is_empty())
        {
            Some(PillTone::Info)
        } else {
            None
        }
    }

    pub fn tooltip(&self) -> String {
        let mut parts = vec!["더보기".to_string()];
        if let Some(label) = self
            .active_label
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            parts.push(label.to_string());
        }
        if self.gardener_pending > 0 {
            parts.push(format!("정원사 제안 {}건", self.gardener_pending));
        }
        if let Some(ver) = self
            .server_update_version
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            parts.push(format!("서버 업데이트 {ver}"));
        }
        parts.join(" · ")
    }
}

/// Compact top padding for the sidebar switcher header directly below the custom titlebar.
fn sidebar_header_top_padding() -> Pixels {
    px(12.)
}

fn switcher_dropdown_top_offset(rem_size: Pixels) -> Pixels {
    sidebar_header_top_padding() + rems(4.75).to_pixels(rem_size)
}

pub fn more_menu_bottom_offset(rem_size: Pixels) -> Pixels {
    rems(3.25).to_pixels(rem_size)
}

pub fn render_switcher_trigger(
    summary: &ProfileSwitcherSummary,
    open: bool,
    connection: Option<&ActiveConnectionIndicator>,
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
                                .when_some(connection.cloned(), |row, conn| {
                                    let dot_color = conn.tone.color(&palette);
                                    let tooltip = conn.tooltip;
                                    row.child(
                                        div()
                                            .id("active-profile-connection-dot")
                                            .size(rems(0.5))
                                            .flex_shrink_0()
                                            .rounded_full()
                                            .bg(dot_color)
                                            .tooltip(move |window, cx| {
                                                Tooltip::new(tooltip.clone()).build(window, cx)
                                            }),
                                    )
                                })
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

pub fn profile_shortcut_hint(index: usize) -> Option<String> {
    let slot = index.checked_add(1)?;
    if !(1..=9).contains(&slot) {
        return None;
    }
    #[cfg(target_os = "macos")]
    {
        Some(format!("⌘{slot}"))
    }
    #[cfg(not(target_os = "macos"))]
    {
        Some(format!("Ctrl+{slot}"))
    }
}

pub fn format_profile_dot_tooltip(entry: &ProfileSwitcherEntry, index: usize) -> String {
    let title = entry.profile.display_name();
    let status_text = match entry.status {
        ProfileConnectionStatus::Offline => "오프라인".to_string(),
        ProfileConnectionStatus::Unauthorized => entry
            .status_label
            .as_deref()
            .unwrap_or("로그인 필요")
            .to_string(),
        ProfileConnectionStatus::Online => {
            let mut parts: Vec<String> = Vec::new();
            if entry.badge.urgent > 0 {
                parts.push(format!("긴급 {}", entry.badge.urgent));
            }
            if entry.badge.action > 0 {
                parts.push(format!("조치 필요 {}", entry.badge.action));
            }
            if entry.badge.chat_unread > 0 {
                parts.push(format!("미읽음 채팅 {}", entry.badge.chat_unread));
            }
            if parts.is_empty() {
                "온라인".to_string()
            } else {
                parts.join(" · ")
            }
        }
        ProfileConnectionStatus::Loading => "연결 중…".to_string(),
        ProfileConnectionStatus::Idle => "대기".to_string(),
    };
    let base = if entry.is_active {
        format!("{title} (현재) · {status_text}")
    } else {
        format!("{title} · {status_text}")
    };
    match profile_shortcut_hint(index) {
        Some(shortcut) => format!("{base} · {shortcut}"),
        None => base,
    }
}

/// Arc-style compact single-row sidebar footer:
/// - Left: Settings icon button + More (`…`) menu button
/// - Center: Server profile switcher dots
/// - Right: Add profile (`+`) icon button
pub fn render_sidebar_footer(
    summary: &ProfileSwitcherSummary,
    settings_active: bool,
    update_available: bool,
    more: &SidebarMoreIndicator,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let theme = TpTheme::global(cx).clone();
    let palette = theme.palette;

    let settings_tooltip = if update_available {
        "설정 · 앱 업데이트 있음".to_string()
    } else {
        "설정".to_string()
    };
    let more_highlighted = more.active || more.open;
    let more_tooltip = more.tooltip();
    let more_dot_color = more.badge_tone().map(|tone| match tone {
        PillTone::Warning => palette.warning.s500,
        _ => palette.info.s500,
    });

    let dots: Vec<AnyElement> = summary
        .entries
        .iter()
        .enumerate()
        .map(|(idx, entry)| {
            let tokens = profile_color_tokens(&palette, entry.profile.color);
            let profile_id = entry.profile.id.clone();
            let tooltip = format_profile_dot_tooltip(entry, idx);
            let is_active = entry.is_active;

            let alert_dot_color: Option<Hsla> = match entry.status {
                ProfileConnectionStatus::Online if entry.badge.urgent > 0 => {
                    Some(palette.danger.s500)
                }
                ProfileConnectionStatus::Online if entry.badge.action > 0 => {
                    Some(palette.warning.s500)
                }
                ProfileConnectionStatus::Online if entry.badge.total_badge_count > 0 => {
                    Some(palette.info.s500)
                }
                _ => None,
            };

            let dot_size = if is_active { px(10.) } else { px(8.) };
            let dot_bg = if is_active {
                tokens.dot
            } else {
                tokens.dot_muted
            };

            div()
                .id(("sidebar-footer-profile-dot", idx))
                .cursor_pointer()
                .relative()
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .p(px(4.))
                .hover(|s| s.bg(palette.grey.s100))
                .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.select_profile(&profile_id, window, cx);
                }))
                .child(
                    div()
                        .size(dot_size)
                        .rounded_full()
                        .bg(dot_bg)
                        .when(is_active, |el| el.border_2().border_color(tokens.ring)),
                )
                .when_some(alert_dot_color, |el, color| {
                    el.child(
                        div()
                            .absolute()
                            .top(px(1.))
                            .right(px(1.))
                            .size(px(5.))
                            .rounded_full()
                            .bg(color)
                            .border_1()
                            .border_color(palette.surface),
                    )
                })
                .into_any_element()
        })
        .collect();

    h_flex()
        .flex_shrink_0()
        .w_full()
        .items_center()
        .justify_between()
        .gap_2()
        .border_t_1()
        .border_color(palette.border)
        .px_3()
        .py_2()
        .child(
            h_flex()
                .flex_shrink_0()
                .items_center()
                .gap_1()
                .child(
                    div()
                        .id("sidebar-footer-settings")
                        .cursor_pointer()
                        .relative()
                        .flex_shrink_0()
                        .rounded_lg()
                        .p_1p5()
                        .bg(if settings_active {
                            palette.primary_scale.s50
                        } else {
                            gpui_kit::transparent_black()
                        })
                        .text_color(if settings_active {
                            palette.primary
                        } else {
                            palette.text_muted
                        })
                        .hover(|s| {
                            if settings_active {
                                s
                            } else {
                                s.bg(palette.grey.s100).text_color(palette.text_main)
                            }
                        })
                        .tooltip(move |window, cx| {
                            Tooltip::new(settings_tooltip.clone()).build(window, cx)
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.open_settings(cx);
                        }))
                        .child(Icon::new(IconName::Settings).size(rems(1.0)))
                        .when(update_available, |el| {
                            el.child(
                                div()
                                    .absolute()
                                    .top(px(2.))
                                    .right(px(2.))
                                    .size(px(6.))
                                    .rounded_full()
                                    .bg(palette.info.s500)
                                    .border_1()
                                    .border_color(palette.surface),
                            )
                        }),
                )
                .child(
                    div()
                        .id("sidebar-footer-more")
                        .cursor_pointer()
                        .relative()
                        .flex_shrink_0()
                        .rounded_lg()
                        .p_1p5()
                        .bg(if more_highlighted {
                            palette.primary_scale.s50
                        } else {
                            gpui_kit::transparent_black()
                        })
                        .text_color(if more_highlighted {
                            palette.primary
                        } else {
                            palette.text_muted
                        })
                        .hover(|s| {
                            if more_highlighted {
                                s
                            } else {
                                s.bg(palette.grey.s100).text_color(palette.text_main)
                            }
                        })
                        .tooltip(move |window, cx| {
                            Tooltip::new(more_tooltip.clone()).build(window, cx)
                        })
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.toggle_more_menu(window, cx);
                        }))
                        .child(Icon::new(IconName::Ellipsis).size(rems(1.0)))
                        .when_some(more_dot_color, |el, color| {
                            el.child(
                                div()
                                    .absolute()
                                    .top(px(2.))
                                    .right(px(2.))
                                    .size(px(6.))
                                    .rounded_full()
                                    .bg(color)
                                    .border_1()
                                    .border_color(palette.surface),
                            )
                        }),
                ),
        )
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .justify_center()
                .gap_1()
                .flex_wrap()
                .children(dots),
        )
        .child(
            div()
                .id("sidebar-footer-add-profile")
                .cursor_pointer()
                .flex_shrink_0()
                .rounded_lg()
                .p_1p5()
                .text_color(palette.text_muted)
                .hover(|s| s.bg(palette.grey.s100).text_color(palette.text_main))
                .tooltip(|window, cx| Tooltip::new("서버 프로필 추가").build(window, cx))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.open_add_profile_modal(window, cx);
                }))
                .child(Icon::new(IconName::Plus).size(rems(0.95))),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tp_core::{
        EvaluateCapabilitiesOptions, ProfileColor, ProfileInboxBadge, ServerProfile,
        evaluate_server_capabilities,
    };

    fn make_entry(
        name: &str,
        is_active: bool,
        status: ProfileConnectionStatus,
        urgent: usize,
        action: usize,
        chat_unread: i64,
    ) -> ProfileSwitcherEntry {
        ProfileSwitcherEntry {
            profile: ServerProfile {
                id: format!("p-{name}"),
                name: name.to_string(),
                url: "https://tp.example.com".to_string(),
                color: ProfileColor::Primary,
                login: None,
                meta: None,
                meta_legacy: false,
            },
            is_active,
            status,
            status_label: None,
            error: String::new(),
            badge: ProfileInboxBadge {
                urgent,
                action,
                info: 0,
                actionable: urgent + action,
                chat_unread,
                chat_threads: usize::from(chat_unread > 0),
                total_badge_count: (urgent + action) as i64 + chat_unread,
            },
            badge_tooltip: String::new(),
            compatibility: evaluate_server_capabilities(
                None,
                &EvaluateCapabilitiesOptions::default(),
            ),
        }
    }

    #[test]
    fn switcher_dropdown_clears_trigger_below_titlebar() {
        let offset = switcher_dropdown_top_offset(px(16.));
        assert_eq!(offset, px(12.) + px(76.));
    }

    #[test]
    fn more_menu_bottom_offset_clears_sidebar_footer() {
        assert_eq!(more_menu_bottom_offset(px(16.)), px(52.));
    }

    #[test]
    fn sidebar_more_indicator_summarizes_badges_and_tooltips() {
        let idle = SidebarMoreIndicator {
            active: false,
            open: false,
            gardener_pending: 0,
            server_update_version: None,
            active_label: None,
        };
        assert_eq!(idle.badge_tone(), None);
        assert_eq!(idle.tooltip(), "더보기");

        let gardener = SidebarMoreIndicator {
            active: true,
            open: false,
            gardener_pending: 3,
            server_update_version: Some("v1.2.3".to_string()),
            active_label: Some("정원사".to_string()),
        };
        assert_eq!(gardener.badge_tone(), Some(PillTone::Warning));
        assert_eq!(
            gardener.tooltip(),
            "더보기 · 정원사 · 정원사 제안 3건 · 서버 업데이트 v1.2.3"
        );

        let update_only = SidebarMoreIndicator {
            active: false,
            open: false,
            gardener_pending: 0,
            server_update_version: Some("v2.0.0".to_string()),
            active_label: None,
        };
        assert_eq!(update_only.badge_tone(), Some(PillTone::Info));
        assert_eq!(update_only.tooltip(), "더보기 · 서버 업데이트 v2.0.0");
    }

    #[test]
    fn profile_shortcut_hint_formats_first_nine_and_omits_tenth() {
        let expected_first = if cfg!(target_os = "macos") {
            "⌘1"
        } else {
            "Ctrl+1"
        };
        let expected_ninth = if cfg!(target_os = "macos") {
            "⌘9"
        } else {
            "Ctrl+9"
        };
        assert_eq!(profile_shortcut_hint(0).as_deref(), Some(expected_first));
        assert_eq!(profile_shortcut_hint(8).as_deref(), Some(expected_ninth));
        assert_eq!(profile_shortcut_hint(9), None);
    }

    #[test]
    fn format_profile_dot_tooltip_covers_statuses_badges_and_shortcuts() {
        let hint = |slot: usize| {
            if cfg!(target_os = "macos") {
                format!("⌘{slot}")
            } else {
                format!("Ctrl+{slot}")
            }
        };

        let active_online = make_entry("프로덕션", true, ProfileConnectionStatus::Online, 0, 0, 0);
        assert_eq!(
            format_profile_dot_tooltip(&active_online, 0),
            format!("프로덕션 (현재) · 온라인 · {}", hint(1))
        );

        let urgent_entry = make_entry("스테이징", false, ProfileConnectionStatus::Online, 2, 1, 3);
        assert_eq!(
            format_profile_dot_tooltip(&urgent_entry, 1),
            format!("스테이징 · 긴급 2 · 조치 필요 1 · 미읽음 채팅 3 · {}", hint(2))
        );

        let offline_entry = make_entry("로컬", false, ProfileConnectionStatus::Offline, 0, 0, 0);
        assert_eq!(
            format_profile_dot_tooltip(&offline_entry, 2),
            format!("로컬 · 오프라인 · {}", hint(3))
        );

        let unauth_entry =
            make_entry("원격", false, ProfileConnectionStatus::Unauthorized, 0, 0, 0);
        assert_eq!(
            format_profile_dot_tooltip(&unauth_entry, 9),
            "원격 · 로그인 필요"
        );
    }
}
