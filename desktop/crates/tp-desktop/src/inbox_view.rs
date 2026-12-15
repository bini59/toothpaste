use crate::shell::DesktopShell;
use crate::theme::TpTheme;
use crate::ui::{
    PillTone, format_relative_time, pill_badge, server_color_badge, text_secondary_size,
};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{
    Disableable as _, IconName, Sizable as _, StyledExt as _, h_flex, v_flex,
};
use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _, rems,
};
use tp_core::{
    InboxFilter, InboxPriorityFilter, InboxScope, InboxTarget, MergedMultiInbox,
    NotificationPriority, ProfileConnectionStatus, UnifiedInboxChatItem, UnifiedInboxNotification,
    merge_scoped_inbox, notification_kind_label,
};

#[derive(Debug, Clone)]
pub struct InboxViewState {
    pub scope: InboxScope,
    pub filter: InboxFilter,
    pub info_expanded: Option<bool>,
    pub confirm_read_all: bool,
    pub busy: bool,
    pub action_error: Option<String>,
}

impl Default for InboxViewState {
    fn default() -> Self {
        Self {
            scope: InboxScope::All,
            filter: InboxFilter::default(),
            info_expanded: None,
            confirm_read_all: false,
            busy: false,
            action_error: None,
        }
    }
}

pub fn render_inbox_view(shell: &DesktopShell, cx: &mut Context<DesktopShell>) -> AnyElement {
    let theme = TpTheme::global(cx).clone();
    let palette = theme.palette;
    let state = &shell.inbox_state;
    let profiles = shell.profile_inputs();
    let active_id = shell.active_profile_id.as_deref();

    let merged: MergedMultiInbox = merge_scoped_inbox(
        state.scope,
        active_id,
        profiles,
        &shell.inbox_snapshot.states,
        &state.filter,
    );

    let scope_all_label = if profiles.len() > 1 {
        format!("전체 서버 ({})", profiles.len())
    } else {
        "전체 서버".to_string()
    };

    let urgent_rows: Vec<&UnifiedInboxNotification> = merged
        .attention_alerts
        .iter()
        .filter(|a| a.resolved_priority == NotificationPriority::Urgent)
        .collect();
    let action_rows: Vec<&UnifiedInboxNotification> = merged
        .attention_alerts
        .iter()
        .filter(|a| a.resolved_priority == NotificationPriority::Action)
        .collect();

    let show_info_body = state.info_expanded.unwrap_or(merged.auto_expand_info);
    let has_visible_rows = !urgent_rows.is_empty()
        || !action_rows.is_empty()
        || !merged.chat_items.is_empty()
        || !merged.info_alerts.is_empty();

    let is_loading = merged.connected_profiles.is_empty() && !merged.loading_profiles.is_empty();
    let all_unavailable = merged.connected_profiles.is_empty()
        && merged.loading_profiles.is_empty()
        && !merged.unavailable_profiles.is_empty();

    let info_only_default = state.filter.priority == InboxPriorityFilter::All
        && state.filter.kind == "all"
        && merged.attention_alerts.is_empty()
        && merged.chat_items.is_empty()
        && !merged.info_alerts.is_empty();

    let scope_total_profiles = match state.scope {
        InboxScope::All => profiles.len(),
        InboxScope::Current => usize::from(!profiles.is_empty()),
    };

    let header = h_flex()
        .w_full()
        .flex_wrap()
        .justify_between()
        .items_center()
        .gap_3()
        .child(
            h_flex()
                .flex_wrap()
                .items_center()
                .gap_3()
                .child(
                    div()
                        .text_xl()
                        .font_bold()
                        .text_color(palette.text_main)
                        .child("수신함"),
                )
                .child(
                    h_flex()
                        .gap_1()
                        .rounded_lg()
                        .border_1()
                        .border_color(palette.border)
                        .bg(palette.grey.s100)
                        .p(rems(0.2))
                        .child(scope_tab_button(
                            "inbox-scope-current",
                            "현재 서버",
                            state.scope == InboxScope::Current,
                            &theme,
                            cx.listener(|this, _, _, cx| {
                                this.set_inbox_scope(InboxScope::Current, cx);
                            }),
                        ))
                        .child(scope_tab_button(
                            "inbox-scope-all",
                            &scope_all_label,
                            state.scope == InboxScope::All,
                            &theme,
                            cx.listener(|this, _, _, cx| {
                                this.set_inbox_scope(InboxScope::All, cx);
                            }),
                        )),
                )
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(
                            div()
                                .text_size(text_secondary_size())
                                .text_color(palette.text_muted)
                                .child(format!(
                                    "연결됨 {}/{}",
                                    merged.connected_profiles.len(),
                                    scope_total_profiles
                                )),
                        )
                        .child(
                            Button::new("inbox-refresh")
                                .ghost()
                                .small()
                                .icon(IconName::RefreshCw)
                                .label("새로고침")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.refresh_scoped_inbox(cx);
                                })),
                        ),
                ),
        )
        .child(
            h_flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(
                    Button::new("inbox-read-info")
                        .secondary()
                        .icon(IconName::Check)
                        .disabled(state.busy || merged.info_alerts_all.is_empty())
                        .label(if merged.info_alerts_all.is_empty() {
                            "참고만 모두 읽음".to_string()
                        } else {
                            format!("참고만 모두 읽음 ({})", merged.info_alerts_all.len())
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.mark_inbox_info_read(cx);
                        })),
                )
                .child(
                    Button::new("inbox-read-all")
                        .secondary()
                        .icon(IconName::CircleCheck)
                        .disabled(state.busy || merged.total_all == 0)
                        .label("모두 읽음")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.trigger_inbox_read_all(cx);
                        })),
                ),
        );

    let unavailable_card = (!merged.unavailable_profiles.is_empty()).then(|| {
        h_flex()
            .w_full()
            .flex_wrap()
            .items_center()
            .gap_2p5()
            .rounded_xl()
            .border_1()
            .border_color(palette.border)
            .bg(palette.grey.s50)
            .p_3p5()
            .child(
                div()
                    .text_size(text_secondary_size())
                    .font_semibold()
                    .text_color(palette.text_main)
                    .child("일부 서버는 제외됐어요:"),
            )
            .children(
                merged
                    .unavailable_profiles
                    .iter()
                    .enumerate()
                    .map(|(idx, entry)| {
                        let profile = entry.profile.clone();
                        let profile_id = entry.profile.id.clone();
                        let status_text = match entry.status {
                            ProfileConnectionStatus::Unauthorized => {
                                if entry.error == "인증 만료" {
                                    "인증 만료"
                                } else {
                                    "로그인 필요"
                                }
                            }
                            _ => "오프라인",
                        };
                        let status_tone = if entry.status == ProfileConnectionStatus::Unauthorized {
                            PillTone::Warning
                        } else {
                            PillTone::Neutral
                        };
                        let action_btn = if entry.status == ProfileConnectionStatus::Unauthorized {
                            Button::new(("unavail-login", idx))
                                .link()
                                .small()
                                .label("로그인")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.open_edit_profile_modal(profile.clone(), window, cx);
                                }))
                        } else {
                            Button::new(("unavail-retry", idx))
                                .link()
                                .small()
                                .label("재시도")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.refresh_single_profile(&profile_id, cx);
                                }))
                        };
                        h_flex()
                            .gap_2()
                            .items_center()
                            .rounded_lg()
                            .border_1()
                            .border_color(palette.border)
                            .bg(palette.surface)
                            .px_2p5()
                            .py_1p5()
                            .child(server_color_badge(
                                entry.profile.display_name(),
                                entry.profile.color,
                                &palette,
                            ))
                            .child(pill_badge(status_text, status_tone, &palette, None))
                            .child(action_btn)
                    }),
            )
    });

    let confirm_card = (state.confirm_read_all && !merged.urgent_alerts.is_empty()).then(|| {
        let has_non_urgent =
            !merged.all_chat_items.is_empty() || !merged.non_urgent_alerts.is_empty();
        h_flex()
            .w_full()
            .flex_wrap()
            .justify_between()
            .items_center()
            .gap_3()
            .rounded_xl()
            .border_1()
            .border_color(palette.warning.s200)
            .bg(palette.warning.s50)
            .p_4()
            .child(
                div()
                    .flex_1()
                    .min_w(rems(16.))
                    .text_size(text_secondary_size())
                    .text_color(palette.warning.s900)
                    .child(format!(
                        "긴급 알림 {}건(답변 필요·실패 등)이 남아 있어요. 실수로 지워지지 않게 긴급 알림을 남기고 나머지만 읽음 처리할 수 있어요.",
                        merged.urgent_alerts.len()
                    )),
            )
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        Button::new("confirm-read-non-urgent")
                            .primary()
                            .small()
                            .disabled(state.busy || !has_non_urgent)
                            .label("긴급 제외하고 읽음")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.confirm_inbox_read_all(false, cx);
                            })),
                    )
                    .child(
                        Button::new("confirm-read-including-urgent")
                            .secondary()
                            .small()
                            .disabled(state.busy)
                            .label("긴급 포함 모두 읽음")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.confirm_inbox_read_all(true, cx);
                            })),
                    )
                    .child(
                        Button::new("confirm-read-cancel")
                            .ghost()
                            .small()
                            .disabled(state.busy)
                            .label("취소")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.cancel_inbox_read_all(cx);
                            })),
                    ),
            )
    });

    let priority_bar = h_flex()
        .flex_wrap()
        .gap_1()
        .rounded_lg()
        .border_1()
        .border_color(palette.border)
        .bg(palette.grey.s100)
        .p(rems(0.25))
        .children(
            [
                (
                    "prio-all",
                    InboxPriorityFilter::All,
                    format!("전체 {}", merged.total_all),
                ),
                (
                    "prio-urgent",
                    InboxPriorityFilter::Urgent,
                    format!("긴급 {}", merged.summary.urgent),
                ),
                (
                    "prio-action",
                    InboxPriorityFilter::Action,
                    format!("조치 필요 {}", merged.summary.action),
                ),
                (
                    "prio-chat",
                    InboxPriorityFilter::Chat,
                    format!("채팅 {}", merged.chat_count),
                ),
                (
                    "prio-info",
                    InboxPriorityFilter::Info,
                    format!("참고 {}", merged.summary.info),
                ),
            ]
            .into_iter()
            .map(|(id, target, label)| {
                let active = state.filter.priority == target;
                scope_tab_button(
                    id,
                    &label,
                    active,
                    &theme,
                    cx.listener(move |this, _, _, cx| {
                        this.set_inbox_priority_filter(target, cx);
                    }),
                )
            }),
        );

    let kind_bar = (!merged.kind_chips.is_empty()).then(|| {
        h_flex()
            .flex_wrap()
            .gap_1p5()
            .items_center()
            .child(kind_chip_button(
                ("kind-chip", 0usize),
                "전체 종류",
                None,
                state.filter.kind == "all",
                &theme,
                cx.listener(|this, _, _, cx| {
                    this.set_inbox_kind_filter("all".to_string(), cx);
                }),
            ))
            .children(merged.kind_chips.iter().enumerate().map(|(idx, chip)| {
                let kind_val = chip.kind.clone();
                let active = state.filter.kind == chip.kind;
                let next_val = if active { "all".to_string() } else { kind_val };
                kind_chip_button(
                    ("kind-chip", idx + 1),
                    &chip.label,
                    Some(chip.count),
                    active,
                    &theme,
                    cx.listener(move |this, _, _, cx| {
                        this.set_inbox_kind_filter(next_val.clone(), cx);
                    }),
                )
            }))
    });

    let body: AnyElement = if profiles.is_empty() {
        empty_card(
            "등록된 서버 프로필이 없어요. 왼쪽 상단에서 서버를 추가해 주세요.",
            &theme,
            None,
        )
    } else if is_loading {
        empty_card("수신함을 불러오는 중…", &theme, None)
    } else if all_unavailable {
        empty_card(
            "연결된 서버가 없어요. 위에서 로그인하거나 재시도해 주세요.",
            &theme,
            None,
        )
    } else if merged.total_all == 0 {
        empty_card("안 읽은 답이나 알림이 없어요", &theme, None)
    } else if !has_visible_rows {
        empty_card(
            "선택한 필터에 맞는 항목이 없어요",
            &theme,
            Some(
                Button::new("inbox-reset-filters")
                    .secondary()
                    .label("필터 초기화")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.reset_inbox_filters(cx);
                    }))
                    .into_any_element(),
            ),
        )
    } else {
        v_flex()
            .gap_4()
            .when(info_only_default, |col| {
                col.child(empty_card(
                    "지금 바로 조치할 알림이나 새 채팅 답장이 없어요. 아래 참고 알림을 펼쳐 보거나 '참고만 모두 읽음'으로 정리할 수 있어요.",
                    &theme,
                    None,
                ))
            })
            .when(!urgent_rows.is_empty(), |col| {
                col.child(render_alert_section(
                    "긴급",
                    PillTone::Danger,
                    &urgent_rows,
                    &theme,
                    cx,
                ))
            })
            .when(!action_rows.is_empty(), |col| {
                col.child(render_alert_section(
                    "조치 필요",
                    PillTone::Warning,
                    &action_rows,
                    &theme,
                    cx,
                ))
            })
            .when(!merged.chat_items.is_empty(), |col| {
                col.child(render_chat_section(&merged.chat_items, &theme, cx))
            })
            .when(!merged.info_alerts.is_empty(), |col| {
                col.child(render_info_section(
                    &merged.info_alerts,
                    show_info_body,
                    &theme,
                    cx,
                ))
            })
            .into_any_element()
    };

    v_flex()
        .id("inbox-main-scroll")
        .flex_1()
        .min_h_0()
        .overflow_y_scrollbar()
        .p_6()
        .child(
            v_flex()
                .w_full()
                .max_w(rems(58.))
                .mx_auto()
                .gap_4()
                .child(header)
                .when_some(unavailable_card, |col, card| col.child(card))
                .when_some(confirm_card, |col, card| col.child(card))
                .when_some(state.action_error.clone(), |col, err| {
                    col.child(
                        div()
                            .rounded_lg()
                            .border_1()
                            .border_color(palette.danger.s200)
                            .bg(palette.danger.s50)
                            .text_color(palette.danger.s700)
                            .px_3p5()
                            .py_2p5()
                            .text_size(text_secondary_size())
                            .child(err),
                    )
                })
                .when(
                    merged.total_all > 0 && !is_loading && !all_unavailable,
                    |col| {
                        col.child(
                            v_flex()
                                .gap_2()
                                .child(priority_bar)
                                .when_some(kind_bar, |bar, chips| bar.child(chips)),
                        )
                    },
                )
                .child(body),
        )
        .into_any_element()
}

fn scope_tab_button(
    id: impl Into<gpui_kit::ElementId>,
    label: &str,
    active: bool,
    theme: &TpTheme,
    on_click: impl Fn(&gpui_kit::ClickEvent, &mut gpui_kit::Window, &mut gpui_kit::App) + 'static,
) -> AnyElement {
    let palette = theme.palette;
    div()
        .id(id.into())
        .cursor_pointer()
        .rounded_md()
        .px_3()
        .py_1p5()
        .text_size(text_secondary_size())
        .font_semibold()
        .bg(if active {
            palette.surface
        } else {
            gpui_kit::transparent_black()
        })
        .text_color(if active {
            palette.text_main
        } else {
            palette.text_muted
        })
        .hover(|s| {
            if active {
                s
            } else {
                s.text_color(palette.text_main)
            }
        })
        .on_click(on_click)
        .child(label.to_string())
        .into_any_element()
}

fn kind_chip_button(
    id: impl Into<gpui_kit::ElementId>,
    label: &str,
    count: Option<usize>,
    active: bool,
    theme: &TpTheme,
    on_click: impl Fn(&gpui_kit::ClickEvent, &mut gpui_kit::Window, &mut gpui_kit::App) + 'static,
) -> AnyElement {
    let palette = theme.palette;
    h_flex()
        .id(id.into())
        .cursor_pointer()
        .gap_1()
        .items_center()
        .rounded_full()
        .border_1()
        .border_color(if active {
            palette.primary_scale.s300
        } else {
            palette.border
        })
        .bg(if active {
            palette.primary_scale.s50
        } else {
            palette.surface
        })
        .text_color(if active {
            palette.primary_scale.s700
        } else {
            palette.text_muted
        })
        .hover(|s| {
            if active {
                s
            } else {
                s.bg(palette.grey.s50).text_color(palette.text_main)
            }
        })
        .px_3()
        .py_1p5()
        .text_size(text_secondary_size())
        .font_medium()
        .on_click(on_click)
        .child(label.to_string())
        .when_some(count, |row, c| row.child(c.to_string()))
        .into_any_element()
}

fn empty_card(message: &str, theme: &TpTheme, action: Option<AnyElement>) -> AnyElement {
    let palette = theme.palette;
    v_flex()
        .w_full()
        .items_center()
        .justify_center()
        .gap_2p5()
        .rounded_xl()
        .border_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .px_5()
        .py_8()
        .child(
            div()
                .text_sm()
                .text_color(palette.text_muted)
                .child(message.to_string()),
        )
        .when_some(action, |col, btn| col.child(btn))
        .into_any_element()
}

fn render_alert_section(
    title: &str,
    tone: PillTone,
    alerts: &[&UnifiedInboxNotification],
    theme: &TpTheme,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let palette = theme.palette;
    v_flex()
        .gap_2()
        .child(
            h_flex()
                .gap_2()
                .items_center()
                .child(
                    div()
                        .text_base()
                        .font_bold()
                        .text_color(palette.text_main)
                        .child(title.to_string()),
                )
                .child(pill_badge(
                    format!("{title} {}", alerts.len()),
                    tone,
                    &palette,
                    None,
                )),
        )
        .child(
            v_flex()
                .rounded_xl()
                .border_1()
                .border_color(palette.border)
                .bg(palette.surface)
                .overflow_hidden()
                .children(alerts.iter().enumerate().map(|(idx, alert)| {
                    render_alert_row(format!("{title}-{idx}"), alert, idx > 0, theme, cx)
                })),
        )
        .into_any_element()
}

fn render_alert_row(
    row_id: String,
    alert: &UnifiedInboxNotification,
    with_top_border: bool,
    theme: &TpTheme,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let palette = theme.palette;
    let priority_tone = match alert.resolved_priority {
        NotificationPriority::Urgent => PillTone::Danger,
        NotificationPriority::Action => PillTone::Warning,
        NotificationPriority::Info => PillTone::Neutral,
    };
    let priority_label = match alert.resolved_priority {
        NotificationPriority::Urgent => "긴급",
        NotificationPriority::Action => "조치 필요",
        NotificationPriority::Info => "참고",
    };
    let kind_label = notification_kind_label(&alert.notification.kind);
    let ts_label = format_relative_time(&alert.notification.ts);
    let target = InboxTarget::Alert {
        profile_id: alert.profile_id.clone(),
        alert_id: alert.notification.id,
        href: alert.notification.href.clone(),
        ticket_gid: alert.notification.ticket_gid.clone(),
        ticket_key: alert.notification.ticket_key.clone(),
    };

    h_flex()
        .id(gpui_kit::SharedString::from(row_id))
        .cursor_pointer()
        .w_full()
        .items_start()
        .justify_between()
        .gap_3()
        .px_4()
        .py_3p5()
        .when(with_top_border, |el| {
            el.border_t_1().border_color(palette.border)
        })
        .hover(|s| s.bg(palette.grey.s50))
        .on_click(cx.listener(move |this, _, window, cx| {
            this.open_inbox_item(target.clone(), window, cx);
        }))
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
                        .child(server_color_badge(
                            &alert.profile_name,
                            alert.profile_color,
                            &palette,
                        ))
                        .child(pill_badge(priority_label, priority_tone, &palette, None))
                        .child(pill_badge(kind_label, PillTone::Neutral, &palette, None))
                        .when_some(alert.notification.ticket_key.clone(), |row, key| {
                            row.child(
                                div()
                                    .font_family(theme.typography.mono_family.clone())
                                    .text_size(text_secondary_size())
                                    .font_semibold()
                                    .text_color(palette.primary)
                                    .child(key),
                            )
                        }),
                )
                .child(
                    div()
                        .text_sm()
                        .font_semibold()
                        .text_color(palette.text_main)
                        .child(alert.notification.title.clone()),
                )
                .when(!alert.notification.body.trim().is_empty(), |col| {
                    col.child(
                        div()
                            .text_size(text_secondary_size())
                            .text_color(palette.text_muted)
                            .truncate()
                            .child(alert.notification.body.clone()),
                    )
                }),
        )
        .child(
            div()
                .flex_shrink_0()
                .text_size(text_secondary_size())
                .text_color(palette.text_muted)
                .child(ts_label),
        )
        .into_any_element()
}

fn render_chat_section(
    chats: &[UnifiedInboxChatItem],
    theme: &TpTheme,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let palette = theme.palette;
    v_flex()
        .gap_2()
        .child(
            h_flex()
                .gap_2()
                .items_center()
                .child(
                    div()
                        .text_base()
                        .font_bold()
                        .text_color(palette.text_main)
                        .child("채팅 답장"),
                )
                .child(pill_badge(
                    chats.len().to_string(),
                    PillTone::Info,
                    &palette,
                    None,
                )),
        )
        .child(
            v_flex()
                .rounded_xl()
                .border_1()
                .border_color(palette.border)
                .bg(palette.surface)
                .overflow_hidden()
                .children(
                    chats
                        .iter()
                        .enumerate()
                        .map(|(idx, item)| render_chat_row(idx, item, idx > 0, theme, cx)),
                ),
        )
        .into_any_element()
}

fn render_chat_row(
    idx: usize,
    chat: &UnifiedInboxChatItem,
    with_top_border: bool,
    theme: &TpTheme,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let palette = theme.palette;
    let ts_label = format_relative_time(&chat.item.at);
    let title = if chat.item.title.trim().is_empty() {
        chat.item.project.clone()
    } else {
        chat.item.title.clone()
    };
    let target = InboxTarget::Chat {
        profile_id: chat.profile_id.clone(),
        conversation_id: chat.item.id.clone(),
        project_id: chat.item.project_id.clone(),
        last_id: chat.item.last_id,
    };

    h_flex()
        .id(("inbox-chat-row", idx))
        .cursor_pointer()
        .w_full()
        .items_start()
        .justify_between()
        .gap_3()
        .px_4()
        .py_3p5()
        .when(with_top_border, |el| {
            el.border_t_1().border_color(palette.border)
        })
        .hover(|s| s.bg(palette.grey.s50))
        .on_click(cx.listener(move |this, _, window, cx| {
            this.open_inbox_item(target.clone(), window, cx);
        }))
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
                        .child(server_color_badge(
                            &chat.profile_name,
                            chat.profile_color,
                            &palette,
                        ))
                        .when(!chat.item.project.trim().is_empty(), |row| {
                            row.child(pill_badge(
                                chat.item.project.clone(),
                                PillTone::Neutral,
                                &palette,
                                None,
                            ))
                        })
                        .when(chat.item.failed, |row| {
                            row.child(pill_badge("실패", PillTone::Danger, &palette, None))
                        }),
                )
                .child(
                    div()
                        .text_sm()
                        .font_semibold()
                        .text_color(palette.text_main)
                        .child(title),
                )
                .when(!chat.item.preview.trim().is_empty(), |col| {
                    col.child(
                        div()
                            .text_size(text_secondary_size())
                            .text_color(palette.text_muted)
                            .truncate()
                            .child(chat.item.preview.clone()),
                    )
                }),
        )
        .child(
            h_flex()
                .flex_shrink_0()
                .items_center()
                .gap_2()
                .when(chat.item.unread > 0, |row| {
                    row.child(pill_badge(
                        chat.item.unread.to_string(),
                        PillTone::Primary,
                        &palette,
                        None,
                    ))
                })
                .child(
                    div()
                        .text_size(text_secondary_size())
                        .text_color(palette.text_muted)
                        .child(ts_label),
                ),
        )
        .into_any_element()
}

fn render_info_section(
    info_alerts: &[UnifiedInboxNotification],
    expanded: bool,
    theme: &TpTheme,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let palette = theme.palette;
    v_flex()
        .rounded_xl()
        .border_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .overflow_hidden()
        .child(
            h_flex()
                .id("inbox-info-toggle")
                .cursor_pointer()
                .w_full()
                .items_center()
                .gap_2()
                .px_4()
                .py_3p5()
                .hover(|s| s.bg(palette.grey.s50))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.toggle_inbox_info_expanded(!expanded, cx);
                }))
                .child(div().text_color(palette.text_muted).child(if expanded {
                    IconName::ChevronDown
                } else {
                    IconName::ChevronRight
                }))
                .child(
                    div()
                        .text_base()
                        .font_bold()
                        .text_color(palette.text_main)
                        .child("참고 알림"),
                )
                .child(pill_badge(
                    format!("참고 {}", info_alerts.len()),
                    PillTone::Neutral,
                    &palette,
                    None,
                ))
                .when(!expanded, |row| {
                    row.child(
                        div()
                            .ml_auto()
                            .text_size(text_secondary_size())
                            .text_color(palette.text_muted)
                            .child("기본 접힘 · 눌러서 펼치기"),
                    )
                }),
        )
        .when(expanded, |col| {
            col.children(info_alerts.iter().enumerate().map(|(idx, alert)| {
                render_alert_row(format!("info-{idx}"), alert, true, theme, cx)
            }))
        })
        .into_any_element()
}
