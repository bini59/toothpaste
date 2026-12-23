use crate::board_view::tone_to_pill;
use crate::context_menu::{TextInputTarget, with_text_input_context_menu};
use crate::shell::DesktopShell;
use crate::theme::{TpPalette, TpTheme};
use crate::ui::{
    PillTone, format_relative_time, pill_badge, server_color_badge, text_secondary_size,
};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Textarea, TextareaState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{
    Disableable as _, IconName, Sizable as _, StyledExt as _, h_flex, v_flex,
};
use gpui_kit::{
    AnyElement, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _, rems,
};
use tp_core::{
    DROPPABLE_STAGES, DashboardState, ParsedTicketHistory, Project, RequestSeq, ServerProfile,
    Ticket, TimelineEntry, blocked_tickets_for_scope, pending_reply_record_id,
    resolve_ticket_project_id, stage_meta, ticket_in_project, timeline_kind_label, verdict_meta,
};

#[derive(Debug, Clone, Default)]
pub struct BlockedViewState {
    pub selected_gid: Option<String>,
    pub selected_project_id: Option<String>,
    pub history_req: RequestSeq,
    pub history: Option<ParsedTicketHistory>,
    pub loading: bool,
    pub error: Option<String>,
    pub action_busy: bool,
    pub action_error: Option<String>,
    pub confirm_drop_gid: Option<String>,
    pub expanded_review_entries: std::collections::HashSet<String>,
}

impl BlockedViewState {
    pub fn clear_selection(&mut self) {
        self.selected_gid = None;
        self.selected_project_id = None;
        self.history_req.invalidate();
        self.history = None;
        self.loading = false;
        self.error = None;
        self.action_busy = false;
        self.action_error = None;
        self.confirm_drop_gid = None;
        self.expanded_review_entries.clear();
    }

    pub fn reset_for_profile_switch(&mut self) {
        self.clear_selection();
    }
}

pub(crate) fn is_selected_blocked_ticket_in_scope(
    dashboard: &DashboardState,
    scoped_project: Option<&Project>,
    scoped_tickets: &[Ticket],
    selected_gid: &str,
    selected_project_id: Option<&str>,
) -> bool {
    match scoped_project {
        None => true,
        Some(proj) => {
            scoped_tickets.iter().any(|t| t.gid == selected_gid)
                || (selected_project_id == Some(proj.id.as_str())
                    && dashboard
                        .tickets
                        .iter()
                        .find(|t| t.gid == selected_gid)
                        .is_some_and(|t| ticket_in_project(dashboard, t, proj)))
        }
    }
}

pub fn render_blocked_view(
    shell: &DesktopShell,
    profile: Option<&ServerProfile>,
    scoped_project: Option<&Project>,
    reply_input: &Entity<TextareaState>,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let theme = TpTheme::global(cx).clone();
    let palette = theme.palette;
    let state = &shell.blocked_state;

    let header = scoped_project.is_none().then(|| {
        h_flex()
            .w_full()
            .flex_shrink_0()
            .flex_wrap()
            .justify_between()
            .items_center()
            .gap_3()
            .border_b_1()
            .border_color(palette.border)
            .bg(palette.surface)
            .px_6()
            .py_3p5()
            .child(
                h_flex()
                    .gap_2p5()
                    .items_center()
                    .child(
                        div()
                            .text_xl()
                            .font_bold()
                            .text_color(palette.text_main)
                            .child("막힘 티켓"),
                    )
                    .when_some(profile, |row, p| {
                        row.child(server_color_badge(p.display_name(), p.color, &palette))
                    }),
            )
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        Button::new("blocked-refresh")
                            .secondary()
                            .icon(IconName::RefreshCw)
                            .loading(shell.board_state.refreshing || state.loading)
                            .disabled(shell.board_state.refreshing)
                            .label("새로고침")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.refresh_board_state(cx);
                                this.reload_selected_blocked_history(cx);
                            })),
                    ),
            )
    });

    let Some(dashboard) = shell.dashboard_state.as_ref() else {
        return v_flex()
            .flex_1()
            .min_h_0()
            .when_some(header, |col, h| col.child(h))
            .child(
                div()
                    .p_6()
                    .text_sm()
                    .text_color(palette.text_muted)
                    .child("막힘 티켓 목록을 불러오는 중이에요…"),
            )
            .into_any_element();
    };

    let tickets = blocked_tickets_for_scope(dashboard, scoped_project);
    let selected_gid = state.selected_gid.as_deref();

    // Left list of blocked tickets
    let mut left_list = v_flex()
        .id("blocked-ticket-list")
        .w(rems(18.0))
        .flex_shrink_0()
        .h_full()
        .min_h_0()
        .border_r_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .overflow_y_scrollbar()
        .p_2p5()
        .gap_1();

    if tickets.is_empty() {
        left_list = left_list.child(
            div()
                .px_3()
                .py_6()
                .text_center()
                .text_sm()
                .text_color(palette.text_muted)
                .child("막힌 티켓이 없어요."),
        );
    } else {
        for (idx, t) in tickets.iter().enumerate() {
            let active = selected_gid == Some(t.gid.as_str());
            let (stage_label, stage_tone) = stage_meta(&t.stage);
            let gid_click = t.gid.clone();
            let pid_click = scoped_project
                .map(|p| p.id.clone())
                .or_else(|| resolve_ticket_project_id(dashboard, &shell.chat_state.projects, t));
            left_list = left_list.child(
                v_flex()
                    .id(("blocked-list-item", idx))
                    .cursor_pointer()
                    .w_full()
                    .rounded_lg()
                    .px_3()
                    .py_2()
                    .gap_1()
                    .bg(if active {
                        palette.primary_scale.s50
                    } else {
                        gpui_kit::transparent_black()
                    })
                    .hover(|s| if active { s } else { s.bg(palette.grey.s50) })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.select_blocked_ticket(pid_click.clone(), gid_click.clone(), cx);
                    }))
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .items_center()
                            .flex_wrap()
                            .gap_1p5()
                            .child({
                                let key_tooltip = t.key.clone();
                                div()
                                    .id(("blocked-list-key", idx))
                                    .min_w_0()
                                    .max_w_full()
                                    .truncate()
                                    .text_xs()
                                    .font_semibold()
                                    .text_color(if active {
                                        palette.primary_scale.s700
                                    } else {
                                        palette.text_muted
                                    })
                                    .tooltip(move |window, cx| {
                                        Tooltip::new(key_tooltip.clone()).build(window, cx)
                                    })
                                    .child(t.key.clone())
                            })
                            .child(pill_badge(
                                stage_label,
                                tone_to_pill(stage_tone),
                                &palette,
                                None,
                            )),
                    )
                    .child(
                        div()
                            .text_sm()
                            .font_medium()
                            .text_color(if active {
                                palette.primary_scale.s700
                            } else {
                                palette.text_main
                            })
                            .truncate()
                            .child(t.name.clone()),
                    ),
            );
        }
    }

    // Right pane: ticket history timeline + reply / drop
    let right_pane = render_history_pane(
        shell,
        dashboard,
        scoped_project,
        state,
        &tickets,
        reply_input,
        &palette,
        cx,
    );

    v_flex()
        .flex_1()
        .size_full()
        .min_h_0()
        .min_w_0()
        .overflow_hidden()
        .when_some(header, |col, h| col.child(h))
        .child(
            h_flex()
                .items_stretch()
                .flex_1()
                .size_full()
                .min_h_0()
                .min_w_0()
                .overflow_hidden()
                .child(left_list)
                .child(right_pane),
        )
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_history_pane(
    shell: &DesktopShell,
    dashboard: &DashboardState,
    scoped_project: Option<&Project>,
    state: &BlockedViewState,
    tickets: &[Ticket],
    reply_input: &Entity<TextareaState>,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let Some(sel_gid) = state.selected_gid.as_deref().filter(|gid| {
        is_selected_blocked_ticket_in_scope(
            dashboard,
            scoped_project,
            tickets,
            gid,
            state.selected_project_id.as_deref(),
        )
    }) else {
        return v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .items_center()
            .justify_center()
            .p_6()
            .child(
                div()
                    .text_sm()
                    .text_color(palette.text_muted)
                    .child(if tickets.is_empty() {
                        "현재 막힌 티켓이 없어요."
                    } else {
                        "좌측에서 티켓을 선택해 막힘 이력을 확인하세요."
                    }),
            )
            .into_any_element();
    };

    if state.loading && state.history.is_none() {
        return v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .p_6()
            .child(
                div()
                    .text_sm()
                    .text_color(palette.text_muted)
                    .child("작업 기록을 불러오는 중…"),
            )
            .into_any_element();
    }

    let live_ticket = dashboard.tickets.iter().find(|t| t.gid == sel_gid);
    let can_drop = live_ticket.is_some_and(|t| {
        let has_reply = t.reply.as_deref().is_some_and(|r| !r.trim().is_empty());
        let ms_kind = t.milestone_kind_blocked.unwrap_or(false);
        DROPPABLE_STAGES.contains(&t.stage.as_str())
            && (t.stage != "blocked" || !has_reply || ms_kind)
    });
    let confirming_drop = state.confirm_drop_gid.as_deref() == Some(sel_gid);

    let Some(history) = state.history.as_ref() else {
        return render_fallback_blocked_pane(
            shell,
            dashboard,
            state,
            sel_gid,
            live_ticket,
            can_drop,
            confirming_drop,
            reply_input,
            palette,
            cx,
        );
    };

    let (stage_label, stage_tone) = stage_meta(&history.ticket.stage);
    let ticket_url = history.ticket.url.clone();
    let gid_for_drop = sel_gid.to_string();
    let gid_for_drop_confirm = sel_gid.to_string();

    // Detail header
    let detail_header = v_flex()
        .w_full()
        .flex_shrink_0()
        .border_b_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .px_5()
        .py_3()
        .gap_1p5()
        .child(
            h_flex()
                .w_full()
                .justify_between()
                .items_center()
                .gap_2()
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .items_center()
                        .gap_2()
                        .child({
                            let key_tooltip = history.ticket.key.clone();
                            if let Some(url) = ticket_url {
                                div()
                                    .id("blocked-detail-key-link")
                                    .cursor_pointer()
                                    .min_w_0()
                                    .max_w_full()
                                    .truncate()
                                    .text_xs()
                                    .font_semibold()
                                    .text_color(palette.primary)
                                    .hover(|s| s.underline())
                                    .tooltip(move |window, cx| {
                                        Tooltip::new(key_tooltip.clone()).build(window, cx)
                                    })
                                    .on_click(move |_, _, cx| cx.open_url(&url))
                                    .child(history.ticket.key.clone())
                                    .into_any_element()
                            } else {
                                div()
                                    .id("blocked-detail-key-text")
                                    .min_w_0()
                                    .max_w_full()
                                    .truncate()
                                    .text_xs()
                                    .font_semibold()
                                    .text_color(palette.text_muted)
                                    .tooltip(move |window, cx| {
                                        Tooltip::new(key_tooltip.clone()).build(window, cx)
                                    })
                                    .child(history.ticket.key.clone())
                                    .into_any_element()
                            }
                        })
                        .child(div().flex_shrink_0().child(pill_badge(
                            stage_label,
                            tone_to_pill(stage_tone),
                            palette,
                            None,
                        ))),
                )
                .child(
                    h_flex()
                        .flex_shrink_0()
                        .items_center()
                        .gap_1p5()
                        .when(can_drop && !confirming_drop, |row| {
                            row.child(
                                Button::new("blocked-drop-ask")
                                    .secondary()
                                    .disabled(state.action_busy)
                                    .label("그만두기")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.blocked_state.confirm_drop_gid =
                                            Some(gid_for_drop.clone());
                                        cx.notify();
                                    })),
                            )
                        })
                        .child(
                            Button::new("blocked-detail-reload")
                                .ghost()
                                .small()
                                .icon(IconName::RefreshCw)
                                .loading(state.loading)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.reload_selected_blocked_history(cx);
                                })),
                        ),
                ),
        )
        .child(
            div()
                .text_base()
                .font_bold()
                .text_color(palette.text_main)
                .child(history.ticket.name.clone()),
        )
        .when(confirming_drop, |col| {
            col.child(
                v_flex()
                    .mt_1()
                    .rounded_lg()
                    .border_1()
                    .border_color(palette.danger.s200)
                    .bg(palette.danger.s50)
                    .p_3()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .text_color(palette.danger.s800)
                            .child("이 작업을 그만두고 티켓을 건너뜀으로 옮길까요? 워크트리는 정리되고 원격 브랜치/PR은 유지돼요."),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                Button::new("blocked-drop-confirm")
                                    .danger()
                                    .loading(state.action_busy)
                                    .disabled(state.action_busy)
                                    .label("그만두기 확인")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.submit_blocked_drop(gid_for_drop_confirm.clone(), cx);
                                    })),
                            )
                            .child(
                                Button::new("blocked-drop-cancel")
                                    .secondary()
                                    .label("취소")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.blocked_state.confirm_drop_gid = None;
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
        });

    // Timeline list
    let current_block_id = history
        .current_block
        .as_ref()
        .and_then(|b| b.record_id.as_deref());

    let mut timeline_col = v_flex()
        .id("blocked-timeline-scroll")
        .flex_1()
        .min_h_0()
        .w_full()
        .overflow_y_scrollbar()
        .p_5()
        .gap_3();

    if history.current_block.is_none() {
        timeline_col = timeline_col.child(
            div()
                .rounded_lg()
                .border_1()
                .border_color(palette.success.s200)
                .bg(palette.success.s50)
                .px_3()
                .py_2()
                .text_xs()
                .text_color(palette.success.s800)
                .child("현재 막힘이 해소됐어요."),
        );
    }

    if history.timeline.is_empty() {
        timeline_col = timeline_col.child(
            div()
                .text_sm()
                .text_color(palette.text_muted)
                .child("저장된 작업 기록이 없어요."),
        );
    } else {
        for (idx, entry) in history.timeline.iter().enumerate() {
            let is_current = current_block_id == Some(entry.id.as_str());
            let expanded = state.expanded_review_entries.contains(&entry.id);
            timeline_col = timeline_col.child(render_timeline_entry(
                idx,
                entry,
                is_current,
                expanded,
                palette,
                cx,
            ));
        }
    }

    // Inline reply footer
    let cancel_record = pending_reply_record_id(history);
    let reply_record = history
        .current_block
        .as_ref()
        .filter(|b| b.can_reply && !b.reply_pending)
        .and_then(|b| b.record_id.clone());
    let action_record = cancel_record.clone().or(reply_record);

    let reply_footer = action_record.map(|record_id| {
        let is_pending = cancel_record.is_some();
        let project = history.project.clone();
        let gid = history.ticket.gid.clone();
        let rec_send = record_id.clone();
        let rec_cancel = record_id;
        let proj_cancel = project.clone();
        let gid_cancel = gid.clone();

        v_flex()
            .w_full()
            .flex_shrink_0()
            .border_t_1()
            .border_color(palette.border)
            .bg(palette.surface)
            .px_5()
            .py_3()
            .gap_2()
            .when_some(state.action_error.clone(), |col, err| {
                col.child(
                    div()
                        .text_xs()
                        .text_color(palette.danger.s700)
                        .child(err),
                )
            })
            .child(if is_pending {
                h_flex()
                    .w_full()
                    .justify_between()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_sm()
                            .font_medium()
                            .text_color(palette.text_muted)
                            .child("답장 보냄 · 재실행 대기"),
                    )
                    .child(
                        Button::new("blocked-reply-cancel")
                            .secondary()
                            .loading(state.action_busy)
                            .disabled(state.action_busy)
                            .label("답장 취소")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.submit_blocked_reply(
                                    proj_cancel.clone(),
                                    gid_cancel.clone(),
                                    Some(rec_cancel.clone()),
                                    String::new(),
                                    window,
                                    cx,
                                );
                            })),
                    )
                    .into_any_element()
            } else {
                v_flex()
                    .w_full()
                    .gap_2()
                    .child(with_text_input_context_menu(
                        TextInputTarget::BlockedReply,
                        Textarea::new(reply_input),
                        cx,
                    ))
                    .child(
                        h_flex()
                            .w_full()
                            .justify_end()
                            .child(
                                Button::new("blocked-reply-send")
                                    .primary()
                                    .loading(state.action_busy)
                                    .disabled(state.action_busy)
                                    .label("답장하고 재실행")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        let text = this
                                            .blocked_reply_input
                                            .read(cx)
                                            .value()
                                            .trim()
                                            .to_string();
                                        if text.is_empty() {
                                            this.blocked_state.action_error =
                                                Some("답장 내용을 입력해 주세요.".to_string());
                                            cx.notify();
                                            return;
                                        }
                                        this.submit_blocked_reply(
                                            project.clone(),
                                            gid.clone(),
                                            Some(rec_send.clone()),
                                            text,
                                            window,
                                            cx,
                                        );
                                    })),
                            ),
                    )
                    .into_any_element()
            })
    });

    v_flex()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .h_full()
        .overflow_hidden()
        .child(detail_header)
        .child(timeline_col)
        .when_some(reply_footer, |col, f| col.child(f))
        .into_any_element()
}

fn render_timeline_entry(
    idx: usize,
    entry: &TimelineEntry,
    is_current: bool,
    expanded: bool,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let label = timeline_kind_label(&entry.kind);
    let time_str = entry.at.as_deref().map(format_relative_time);
    let is_reply = entry.category == "message" && entry.kind == "reply";
    let is_agent_msg = entry.category == "message" && !is_reply;

    let bg = if is_reply {
        palette.primary_scale.s50
    } else if is_current {
        palette.danger.s50
    } else {
        palette.surface
    };
    let border = if is_current {
        palette.danger.s300
    } else if is_reply {
        palette.primary_scale.s200
    } else {
        palette.border
    };

    let verdict_badge = entry
        .data
        .verdict
        .as_deref()
        .and_then(verdict_meta)
        .map(|(lbl, tone)| pill_badge(lbl, tone_to_pill(tone), palette, None));

    let worktree_label = (entry.kind == "run")
        .then(|| {
            let parts: Vec<&str> = [entry.data.repo.as_deref(), entry.data.worktree.as_deref()]
                .into_iter()
                .flatten()
                .filter(|s| !s.is_empty())
                .collect();
            (!parts.is_empty()).then(|| parts.join(" / "))
        })
        .flatten();

    let pr_link = entry
        .data
        .url
        .as_ref()
        .or(entry.data.pr_url.as_ref())
        .filter(|u| u.starts_with("http://") || u.starts_with("https://"))
        .cloned();
    let pr_label = match entry.data.number {
        Some(n) => format!("PR #{n}"),
        None => "관련 PR".to_string(),
    };
    let comment_link = entry
        .data
        .comment_url
        .as_ref()
        .filter(|u| u.starts_with("http://") || u.starts_with("https://"))
        .cloned();

    let extra_body = entry
        .data
        .body
        .as_ref()
        .filter(|b| Some(b.as_str()) != entry.text.as_deref())
        .cloned();
    let entry_id_toggle = entry.id.clone();

    let mut card = v_flex()
        .w_full()
        .rounded_lg()
        .border_1()
        .border_color(border)
        .bg(bg)
        .px_3p5()
        .py_2p5()
        .gap_1p5()
        .child(
            h_flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .text_xs()
                .text_color(palette.text_muted)
                .child(
                    div()
                        .font_semibold()
                        .text_color(if is_current {
                            palette.danger.s700
                        } else if is_reply {
                            palette.primary_scale.s700
                        } else {
                            palette.text_main
                        })
                        .child(label),
                )
                .when_some(entry.actor.as_ref(), |row, actor| {
                    row.child(div().child(actor.clone()))
                })
                .when_some(time_str, |row, ts| row.child(div().child(ts)))
                .when(is_current, |row| {
                    row.child(pill_badge("현재 막힘", PillTone::Danger, palette, None))
                }),
        );

    if let Some(text) = entry.text.as_ref() {
        card = card.child(
            div()
                .text_sm()
                .text_color(palette.text_main)
                .child(text.clone()),
        );
    } else if is_reply {
        card = card.child(
            div()
                .text_xs()
                .text_color(palette.text_muted)
                .child("저장된 답장 본문이 없어요."),
        );
    }

    let has_meta_row = worktree_label.is_some()
        || entry.data.tool.is_some()
        || entry.data.exit_code.is_some()
        || entry.data.status.is_some()
        || verdict_badge.is_some()
        || pr_link.is_some()
        || comment_link.is_some();

    if has_meta_row {
        card = card.child(
            h_flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .text_size(text_secondary_size())
                .text_color(palette.text_muted)
                .when_some(worktree_label, |row, wt| row.child(div().child(wt)))
                .when_some(entry.data.tool.clone(), |row, tool| {
                    row.child(div().child(tool))
                })
                .when_some(entry.data.exit_code, |row, code| {
                    row.child(div().child(format!("종료 코드 {code}")))
                })
                .when_some(entry.data.status.clone(), |row, st| {
                    row.child(pill_badge(st, PillTone::Neutral, palette, None))
                })
                .when_some(verdict_badge, |row, badge| row.child(badge))
                .when_some(pr_link, |row, url| {
                    row.child(
                        div()
                            .id(("timeline-pr-link", idx))
                            .cursor_pointer()
                            .font_medium()
                            .text_color(palette.primary)
                            .hover(|s| s.underline())
                            .on_click(move |_, _, cx| cx.open_url(&url))
                            .child(pr_label),
                    )
                })
                .when_some(comment_link, |row, url| {
                    row.child(
                        div()
                            .id(("timeline-comment-link", idx))
                            .cursor_pointer()
                            .font_medium()
                            .text_color(palette.primary)
                            .hover(|s| s.underline())
                            .on_click(move |_, _, cx| cx.open_url(&url))
                            .child("리뷰 코멘트"),
                    )
                }),
        );
    }

    if let Some(body) = extra_body {
        card = card.child(
            v_flex()
                .gap_1()
                .child(
                    div()
                        .id(("timeline-review-toggle", idx))
                        .cursor_pointer()
                        .text_xs()
                        .font_medium()
                        .text_color(palette.primary)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if !this
                                .blocked_state
                                .expanded_review_entries
                                .remove(&entry_id_toggle)
                            {
                                this.blocked_state
                                    .expanded_review_entries
                                    .insert(entry_id_toggle.clone());
                            }
                            cx.notify();
                        }))
                        .child(if expanded {
                            "전체 리뷰 접기 ▴"
                        } else {
                            "전체 리뷰 보기 ▾"
                        }),
                )
                .when(expanded, |col| {
                    col.child(
                        div()
                            .rounded_md()
                            .border_1()
                            .border_color(palette.border)
                            .bg(palette.background)
                            .p_2p5()
                            .text_xs()
                            .text_color(palette.text_main)
                            .child(body),
                    )
                }),
        );
    }

    if is_agent_msg {
        h_flex().w_full().pr_8().child(card).into_any_element()
    } else if is_reply {
        h_flex().w_full().pl_8().child(card).into_any_element()
    } else {
        card.into_any_element()
    }
}

#[allow(clippy::too_many_arguments)]
fn render_fallback_blocked_pane(
    shell: &DesktopShell,
    dashboard: &DashboardState,
    state: &BlockedViewState,
    sel_gid: &str,
    live_ticket: Option<&Ticket>,
    can_drop: bool,
    confirming_drop: bool,
    reply_input: &Entity<TextareaState>,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let Some(ticket) = live_ticket else {
        return v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .p_6()
            .gap_3()
            .child(
                div()
                    .text_sm()
                    .text_color(if state.error.is_some() {
                        palette.danger.s700
                    } else {
                        palette.text_muted
                    })
                    .child(match state.error.as_deref() {
                        Some(err) => format!("작업 기록을 불러오지 못했어요: {err}"),
                        None => "선택한 티켓 정보를 찾을 수 없어요.".to_string(),
                    }),
            )
            .when(state.selected_project_id.is_some(), |col| {
                col.child(
                    Button::new("blocked-history-retry")
                        .secondary()
                        .label("다시 시도")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.reload_selected_blocked_history(cx);
                        })),
                )
            })
            .into_any_element();
    };

    let (stage_label, stage_tone) = stage_meta(&ticket.stage);
    let ticket_url = (!ticket.url.is_empty()).then(|| ticket.url.clone());
    let gid_for_drop = sel_gid.to_string();
    let gid_for_drop_confirm = sel_gid.to_string();
    let has_project = state.selected_project_id.is_some();

    let detail_header = v_flex()
        .w_full()
        .flex_shrink_0()
        .border_b_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .px_5()
        .py_3()
        .gap_1p5()
        .child(
            h_flex()
                .w_full()
                .justify_between()
                .items_center()
                .gap_2()
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .items_center()
                        .gap_2()
                        .child({
                            let key_tooltip = ticket.key.clone();
                            if let Some(url) = ticket_url {
                                div()
                                    .id("blocked-fallback-key-link")
                                    .cursor_pointer()
                                    .min_w_0()
                                    .max_w_full()
                                    .truncate()
                                    .text_xs()
                                    .font_semibold()
                                    .text_color(palette.primary)
                                    .hover(|s| s.underline())
                                    .tooltip(move |window, cx| {
                                        Tooltip::new(key_tooltip.clone()).build(window, cx)
                                    })
                                    .on_click(move |_, _, cx| cx.open_url(&url))
                                    .child(ticket.key.clone())
                                    .into_any_element()
                            } else {
                                div()
                                    .id("blocked-fallback-key-text")
                                    .min_w_0()
                                    .max_w_full()
                                    .truncate()
                                    .text_xs()
                                    .font_semibold()
                                    .text_color(palette.text_muted)
                                    .tooltip(move |window, cx| {
                                        Tooltip::new(key_tooltip.clone()).build(window, cx)
                                    })
                                    .child(ticket.key.clone())
                                    .into_any_element()
                            }
                        })
                        .child(div().flex_shrink_0().child(pill_badge(
                            stage_label,
                            tone_to_pill(stage_tone),
                            palette,
                            None,
                        ))),
                )
                .child(
                    h_flex()
                        .flex_shrink_0()
                        .items_center()
                        .gap_1p5()
                        .when(can_drop && !confirming_drop, |row| {
                            row.child(
                                Button::new("blocked-fallback-drop-ask")
                                    .secondary()
                                    .disabled(state.action_busy)
                                    .label("그만두기")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.blocked_state.confirm_drop_gid =
                                            Some(gid_for_drop.clone());
                                        cx.notify();
                                    })),
                            )
                        })
                        .when(has_project, |row| {
                            row.child(
                                Button::new("blocked-fallback-reload")
                                    .ghost()
                                    .small()
                                    .icon(IconName::RefreshCw)
                                    .loading(state.loading)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.reload_selected_blocked_history(cx);
                                    })),
                            )
                        }),
                ),
        )
        .child(
            div()
                .text_base()
                .font_bold()
                .text_color(palette.text_main)
                .child(ticket.name.clone()),
        )
        .when(confirming_drop, |col| {
            col.child(
                v_flex()
                    .mt_1()
                    .rounded_lg()
                    .border_1()
                    .border_color(palette.danger.s200)
                    .bg(palette.danger.s50)
                    .p_3()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .text_color(palette.danger.s800)
                            .child("이 작업을 그만두고 티켓을 건너뜀으로 옮길까요? 워크트리는 정리되고 원격 브랜치/PR은 유지돼요."),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                Button::new("blocked-fallback-drop-confirm")
                                    .danger()
                                    .loading(state.action_busy)
                                    .disabled(state.action_busy)
                                    .label("그만두기 확인")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.submit_blocked_drop(gid_for_drop_confirm.clone(), cx);
                                    })),
                            )
                            .child(
                                Button::new("blocked-fallback-drop-cancel")
                                    .secondary()
                                    .label("취소")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.blocked_state.confirm_drop_gid = None;
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
        });

    let block_reason = ticket
        .staging_config_error
        .as_deref()
        .or(ticket.milestone_error.as_deref())
        .or(ticket.approve_error.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| {
            dashboard
                .runs
                .iter()
                .filter(|r| r.ticket_gid == ticket.gid)
                .max_by_key(|r| r.id)
                .and_then(|r| r.ws_comment.as_deref())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        });

    let mut body = v_flex()
        .id("blocked-fallback-scroll")
        .flex_1()
        .min_h_0()
        .w_full()
        .overflow_y_scrollbar()
        .p_5()
        .gap_3();

    if let Some(err) = state.error.as_ref() {
        body = body.child(
            v_flex()
                .rounded_lg()
                .border_1()
                .border_color(palette.danger.s200)
                .bg(palette.danger.s50)
                .p_3()
                .gap_2()
                .child(
                    div()
                        .text_xs()
                        .text_color(palette.danger.s700)
                        .child(format!("작업 기록을 불러오지 못했어요: {err}")),
                )
                .child(
                    h_flex().child(
                        Button::new("blocked-history-retry")
                            .secondary()
                            .label("다시 시도")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.reload_selected_blocked_history(cx);
                            })),
                    ),
                ),
        );
    } else if !has_project {
        let msg = if shell.chat_state.projects_loading {
            "프로젝트 정보를 불러오는 중…"
        } else {
            "프로젝트에 매핑되지 않은 티켓이라 전체 작업 기록을 불러올 수 없어요."
        };
        body = body.child(
            div()
                .rounded_lg()
                .border_1()
                .border_color(palette.border)
                .bg(palette.surface)
                .px_3()
                .py_2p5()
                .text_xs()
                .text_color(palette.text_muted)
                .child(msg),
        );
    }

    if let Some(reason) = block_reason {
        body = body.child(
            v_flex()
                .rounded_lg()
                .border_1()
                .border_color(palette.danger.s300)
                .bg(palette.danger.s50)
                .px_3p5()
                .py_2p5()
                .gap_1()
                .child(
                    div()
                        .text_xs()
                        .font_semibold()
                        .text_color(palette.danger.s700)
                        .child("막힘 사유"),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(palette.text_main)
                        .child(reason),
                ),
        );
    }

    let can_reply_fallback =
        ticket.stage == "blocked" && !ticket.milestone_kind_blocked.unwrap_or(false);
    let reply_footer = can_reply_fallback.then(|| {
        let is_pending = ticket.reply.as_deref().is_some_and(|r| !r.trim().is_empty());
        let gid_send = ticket.gid.clone();
        let gid_cancel = ticket.gid.clone();

        v_flex()
            .w_full()
            .flex_shrink_0()
            .border_t_1()
            .border_color(palette.border)
            .bg(palette.surface)
            .px_5()
            .py_3()
            .gap_2()
            .when_some(state.action_error.clone(), |col, err| {
                col.child(
                    div()
                        .text_xs()
                        .text_color(palette.danger.s700)
                        .child(err),
                )
            })
            .child(if is_pending {
                h_flex()
                    .w_full()
                    .justify_between()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_sm()
                            .font_medium()
                            .text_color(palette.text_muted)
                            .child("답장 보냄 · 재실행 대기"),
                    )
                    .child(
                        Button::new("blocked-fallback-reply-cancel")
                            .secondary()
                            .loading(state.action_busy)
                            .disabled(state.action_busy)
                            .label("답장 취소")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.submit_blocked_reply(
                                    String::new(),
                                    gid_cancel.clone(),
                                    None,
                                    String::new(),
                                    window,
                                    cx,
                                );
                            })),
                    )
                    .into_any_element()
            } else {
                v_flex()
                    .w_full()
                    .gap_2()
                    .child(with_text_input_context_menu(
                        TextInputTarget::BlockedReply,
                        Textarea::new(reply_input),
                        cx,
                    ))
                    .child(
                        h_flex()
                            .w_full()
                            .justify_end()
                            .child(
                                Button::new("blocked-fallback-reply-send")
                                    .primary()
                                    .loading(state.action_busy)
                                    .disabled(state.action_busy)
                                    .label("답장하고 재실행")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        let text = this
                                            .blocked_reply_input
                                            .read(cx)
                                            .value()
                                            .trim()
                                            .to_string();
                                        if text.is_empty() {
                                            this.blocked_state.action_error =
                                                Some("답장 내용을 입력해 주세요.".to_string());
                                            cx.notify();
                                            return;
                                        }
                                        this.submit_blocked_reply(
                                            String::new(),
                                            gid_send.clone(),
                                            None,
                                            text,
                                            window,
                                            cx,
                                        );
                                    })),
                            ),
                    )
                    .into_any_element()
            })
    });

    v_flex()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .h_full()
        .overflow_hidden()
        .child(detail_header)
        .child(body)
        .when_some(reply_footer, |col, f| col.child(f))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_ticket(gid: &str, project_gid: Option<&str>, stage: &str) -> Ticket {
        Ticket {
            gid: gid.to_string(),
            key: format!("TP-{gid}"),
            name: format!("Ticket {gid}"),
            stage: stage.to_string(),
            project_gid: project_gid.map(str::to_string),
            ..Default::default()
        }
    }

    fn sample_project(id: &str, asana_gid: &str) -> Project {
        Project {
            id: id.to_string(),
            name: id.to_string(),
            asana_gid: Some(asana_gid.to_string()),
            ..Default::default()
        }
    }

    fn sample_dashboard(tickets: Vec<Ticket>) -> DashboardState {
        DashboardState {
            tickets,
            project_map: vec![
                tp_core::ProjectMapRow {
                    project_gid: Some("gid-a".to_string()),
                    project_id: "proj-a".to_string(),
                    ..Default::default()
                },
                tp_core::ProjectMapRow {
                    project_gid: Some("gid-b".to_string()),
                    project_id: "proj-b".to_string(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        }
    }

    #[test]
    fn selected_blocked_ticket_is_rejected_for_other_project_scope() {
        let proj_a = sample_project("proj-a", "gid-a");
        let proj_b = sample_project("proj-b", "gid-b");
        let ticket_a = sample_ticket("1", Some("gid-a"), "blocked");
        let dashboard = sample_dashboard(vec![ticket_a.clone()]);
        let tickets_a = blocked_tickets_for_scope(&dashboard, Some(&proj_a));
        let tickets_b = blocked_tickets_for_scope(&dashboard, Some(&proj_b));

        assert!(is_selected_blocked_ticket_in_scope(
            &dashboard,
            Some(&proj_a),
            &tickets_a,
            "1",
            Some("proj-a"),
        ));
        assert!(!is_selected_blocked_ticket_in_scope(
            &dashboard,
            Some(&proj_b),
            &tickets_b,
            "1",
            Some("proj-a"),
        ));
        assert!(is_selected_blocked_ticket_in_scope(
            &dashboard,
            None,
            &[ticket_a],
            "1",
            Some("proj-a"),
        ));
    }

    #[test]
    fn selected_ticket_remains_in_scope_after_unblocking_in_same_project() {
        let proj_a = sample_project("proj-a", "gid-a");
        let ticket_unblocked = sample_ticket("1", Some("gid-a"), "in_progress");
        let dashboard = sample_dashboard(vec![ticket_unblocked]);
        let tickets_a = blocked_tickets_for_scope(&dashboard, Some(&proj_a));
        assert!(tickets_a.is_empty());

        assert!(is_selected_blocked_ticket_in_scope(
            &dashboard,
            Some(&proj_a),
            &tickets_a,
            "1",
            Some("proj-a"),
        ));
    }

    #[test]
    fn clear_selection_resets_state_and_bumps_seq() {
        let mut state = BlockedViewState {
            selected_gid: Some("1".to_string()),
            selected_project_id: Some("proj-a".to_string()),
            loading: true,
            error: Some("err".to_string()),
            confirm_drop_gid: Some("1".to_string()),
            ..Default::default()
        };
        let token = state.history_req.begin();
        state.expanded_review_entries.insert("e1".to_string());
        state.clear_selection();

        assert!(state.selected_gid.is_none());
        assert!(state.selected_project_id.is_none());
        assert!(!state.history_req.is_current(token));
        assert!(!state.loading);
        assert!(state.error.is_none());
        assert!(state.confirm_drop_gid.is_none());
        assert!(state.expanded_review_entries.is_empty());
    }
}
