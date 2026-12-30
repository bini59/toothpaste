use crate::board_view::tone_to_pill;
use crate::context_menu::{TextInputTarget, with_text_input_context_menu};
use crate::shell::DesktopShell;
use crate::theme::{TpPalette, TpTheme};
use crate::ui::{
    PendingInputSync, PillTone, format_relative_time, pill_badge, server_color_badge,
    text_secondary_size,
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
    ACTIVE_RUN_STAGES, DROPPABLE_STAGES, DashboardState, ParsedTicketHistory, Project, RequestSeq,
    Run, RunStall, RunStreamConnection, RunStreamState, ServerProfile, Ticket,
    TicketInterventionCapabilities, TimelineEntry, blocked_tickets_for_scope,
    compute_ticket_intervention_capabilities, format_agent_label, format_elapsed_secs,
    format_relative_seconds, is_run_paused, pending_reply_record_id, resolve_ticket_project_id,
    stage_meta, ticket_in_project, timeline_kind_label, verdict_meta,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockedInterventionKind {
    Pause,
    Resume,
    Steer,
    SwitchAgent,
}

#[derive(Debug, Clone)]
pub struct BlockedViewState {
    pub selected_gid: Option<String>,
    pub selected_project_id: Option<String>,
    pub history_req: RequestSeq,
    pub action_req: RequestSeq,
    pub history: Option<ParsedTicketHistory>,
    pub loading: bool,
    pub error: Option<String>,
    pub action_busy: bool,
    pub intervention_busy: Option<BlockedInterventionKind>,
    pub action_error: Option<String>,
    pub action_notice: Option<String>,
    pub confirm_drop_gid: Option<String>,
    pub switch_agent_open: bool,
    pub switch_agent_tool: String,
    pub switch_agent_model: Option<String>,
    pub switch_agent_effort: Option<String>,
    pub intervention_inputs_sync: PendingInputSync,
    pub expanded_review_entries: std::collections::HashSet<String>,
    pub live_run_req: RequestSeq,
    pub live_run_key: Option<String>,
    pub live_run: Option<RunStreamState>,
    pub live_run_tools_expanded: bool,
    pub live_run_log_expanded: bool,
}

impl Default for BlockedViewState {
    fn default() -> Self {
        Self {
            selected_gid: None,
            selected_project_id: None,
            history_req: RequestSeq::default(),
            action_req: RequestSeq::default(),
            history: None,
            loading: false,
            error: None,
            action_busy: false,
            intervention_busy: None,
            action_error: None,
            action_notice: None,
            confirm_drop_gid: None,
            switch_agent_open: false,
            switch_agent_tool: "claude".to_string(),
            switch_agent_model: None,
            switch_agent_effort: None,
            intervention_inputs_sync: PendingInputSync::default(),
            expanded_review_entries: std::collections::HashSet::new(),
            live_run_req: RequestSeq::default(),
            live_run_key: None,
            live_run: None,
            live_run_tools_expanded: true,
            live_run_log_expanded: false,
        }
    }
}

impl BlockedViewState {
    pub fn is_busy(&self) -> bool {
        self.action_busy || self.intervention_busy.is_some()
    }

    pub fn apply_switch_agent_tool_change(&mut self, tool: String) {
        self.switch_agent_tool = tool;
        self.switch_agent_model = None;
        self.switch_agent_effort = None;
    }

    pub fn apply_switch_agent_model_change(
        &mut self,
        model: Option<String>,
        valid_efforts: &[String],
    ) {
        self.switch_agent_model = model;
        if let Some(cur_effort) = self.switch_agent_effort.as_deref()
            && !valid_efforts.iter().any(|e| e == cur_effort)
        {
            self.switch_agent_effort = None;
        }
    }

    pub fn clear_selection(&mut self) {
        self.selected_gid = None;
        self.selected_project_id = None;
        self.history_req.invalidate();
        self.action_req.invalidate();
        self.history = None;
        self.loading = false;
        self.error = None;
        self.action_busy = false;
        self.intervention_busy = None;
        self.action_error = None;
        self.action_notice = None;
        self.confirm_drop_gid = None;
        self.switch_agent_open = false;
        self.switch_agent_tool = "claude".to_string();
        self.switch_agent_model = None;
        self.switch_agent_effort = None;
        self.intervention_inputs_sync.mark_pending();
        self.expanded_review_entries.clear();
        self.live_run_req.invalidate();
        self.live_run_key = None;
        self.live_run = None;
        self.live_run_tools_expanded = true;
        self.live_run_log_expanded = false;
    }

    pub fn reset_for_profile_switch(&mut self) {
        self.clear_selection();
        self.intervention_inputs_sync.reset();
    }
}

fn latest_run_for_ticket<'a>(dashboard: Option<&'a DashboardState>, gid: &str) -> Option<&'a Run> {
    dashboard?
        .runs
        .iter()
        .filter(|r| r.ticket_gid == gid)
        .max_by_key(|r| r.id)
}

fn render_stall_banner(stall: &RunStall, palette: &TpPalette) -> AnyElement {
    let label = if stall.reason.trim().is_empty() {
        "정체 의심".to_string()
    } else {
        format!("정체 의심 · {}", stall.reason)
    };
    h_flex()
        .w_full()
        .flex_shrink_0()
        .flex_wrap()
        .items_start()
        .gap_2()
        .rounded_lg()
        .border_1()
        .border_color(palette.warning.s200)
        .bg(palette.warning.s50)
        .px_3p5()
        .py_2()
        .child(pill_badge(label, PillTone::Warning, palette, None))
        .when(!stall.detail.trim().is_empty(), |row| {
            row.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_xs()
                    .text_color(palette.warning.s800)
                    .child(stall.detail.clone()),
            )
        })
        .into_any_element()
}

fn render_live_run_panel(
    live: &RunStreamState,
    tools_expanded: bool,
    log_expanded: bool,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let now_sec = chrono::Utc::now().timestamp() as f64;
    let agent_label = format_agent_label(
        Some(live.agent.as_str()).filter(|s| !s.is_empty()),
        live.model.as_deref(),
    );
    let elapsed = format_elapsed_secs(live.started_at, now_sec);
    let last_activity = format_relative_seconds(live.last_event_at, now_sec);
    let (status_label, status_tone) = if live.running {
        ("실행 중".to_string(), PillTone::Info)
    } else if live.exit_code == Some(0) || live.state.as_deref() == Some("finished") {
        ("종료됨".to_string(), PillTone::Success)
    } else {
        let label = match live.exit_code {
            Some(code) => format!("종료 (코드 {code})"),
            None => "종료됨".to_string(),
        };
        (label, PillTone::Danger)
    };
    let show_reconnect = live.connection == RunStreamConnection::Reconnecting
        || (live.running && live.connection == RunStreamConnection::Closed);

    let running_tool = live.running_tool();
    let phase_line = live.running.then(|| {
        if live.phase.as_deref() == Some("error") {
            if live.phase_detail.trim().is_empty() {
                "실행 중 오류가 발생했어요.".to_string()
            } else {
                live.phase_detail.clone()
            }
        } else if let Some(tool) = running_tool {
            if tool.summary.trim().is_empty() {
                format!("도구 실행 중: {}", tool.name)
            } else {
                format!("도구 실행 중: {} — {}", tool.name, tool.summary)
            }
        } else if live.phase.as_deref() == Some("thinking") {
            if live.phase_detail.trim().is_empty() {
                "생각하는 중…".to_string()
            } else {
                live.phase_detail.clone()
            }
        } else {
            "에이전트 응답을 기다리는 중…".to_string()
        }
    });

    let mut meta_row = h_flex()
        .flex_wrap()
        .items_center()
        .gap_2()
        .text_xs()
        .text_color(palette.text_muted)
        .child(pill_badge(status_label, status_tone, palette, None))
        .child(
            div()
                .font_semibold()
                .text_color(palette.text_main)
                .child(agent_label),
        );
    if !elapsed.is_empty() {
        meta_row = meta_row.child(format!("· {elapsed}"));
    }
    meta_row = meta_row
        .child(format!("· 최근 활동 {last_activity}"))
        .child(format!("· {} tool calls", live.total_tool_calls));

    v_flex()
        .w_full()
        .flex_shrink_0()
        .rounded_lg()
        .border_1()
        .border_color(palette.border)
        .bg(palette.grey.s50)
        .px_4()
        .py_3()
        .gap_2()
        .child(
            h_flex()
                .w_full()
                .flex_wrap()
                .justify_between()
                .items_center()
                .gap_2()
                .child(meta_row)
                .when(show_reconnect, |row| {
                    row.child(
                        Button::new("live-run-reconnect")
                            .secondary()
                            .small()
                            .icon(IconName::RefreshCw)
                            .label("다시 연결")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.reconnect_blocked_run_stream(cx);
                            })),
                    )
                }),
        )
        .when(
            live.connection == RunStreamConnection::Reconnecting,
            |col| {
                col.child(
                    div()
                        .rounded_md()
                        .border_1()
                        .border_color(palette.warning.s200)
                        .bg(palette.warning.s50)
                        .px_2p5()
                        .py_1p5()
                        .text_xs()
                        .text_color(palette.warning.s800)
                        .child("실시간 스트림 연결이 끊겨 재연결 중이에요."),
                )
            },
        )
        .when_some(phase_line, |col, line| {
            col.child(div().text_xs().text_color(palette.text_muted).child(line))
        })
        .when(!live.tools.is_empty(), |col| {
            let mut tools_list = v_flex()
                .id("live-run-tools-scroll")
                .max_h(gpui_kit::px(200.0))
                .overflow_y_scrollbar()
                .gap_1()
                .mt_1p5();
            for (idx, tool) in live.tools.iter().enumerate() {
                let (t_label, t_tone) = match tool.status.as_str() {
                    "running" => ("실행 중", PillTone::Info),
                    "completed" => ("완료", PillTone::Success),
                    _ => ("실패", PillTone::Danger),
                };
                tools_list = tools_list.child(
                    h_flex()
                        .id(("live-run-tool", idx))
                        .w_full()
                        .min_w_0()
                        .items_center()
                        .gap_2()
                        .rounded_md()
                        .border_1()
                        .border_color(palette.border)
                        .bg(palette.grey.s50)
                        .px_2()
                        .py_1()
                        .text_xs()
                        .child(pill_badge(t_label, t_tone, palette, None))
                        .child(
                            div()
                                .flex_shrink_0()
                                .font_semibold()
                                .text_color(palette.text_main)
                                .child(tool.name.clone()),
                        )
                        .when(!tool.summary.trim().is_empty(), |row| {
                            row.child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_color(palette.text_muted)
                                    .child(tool.summary.clone()),
                            )
                        }),
                );
            }
            col.child(
                v_flex()
                    .rounded_md()
                    .border_1()
                    .border_color(palette.border)
                    .bg(palette.surface)
                    .px_2p5()
                    .py_2()
                    .child(
                        div()
                            .id("live-run-tools-toggle")
                            .cursor_pointer()
                            .text_xs()
                            .font_semibold()
                            .text_color(palette.text_main)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.blocked_state.live_run_tools_expanded =
                                    !this.blocked_state.live_run_tools_expanded;
                                cx.notify();
                            }))
                            .child(format!(
                                "{} 도구 호출 타임라인 ({})",
                                if tools_expanded { "▾" } else { "▸" },
                                live.total_tool_calls
                            )),
                    )
                    .when(tools_expanded, |box_col| box_col.child(tools_list)),
            )
        })
        .when(!live.text.is_empty(), |col| {
            col.child(
                div()
                    .id("live-run-text-scroll")
                    .max_h(gpui_kit::px(220.0))
                    .overflow_y_scrollbar()
                    .rounded_md()
                    .border_1()
                    .border_color(palette.border)
                    .bg(palette.surface)
                    .p_2p5()
                    .text_xs()
                    .text_color(palette.text_main)
                    .child(live.text.clone()),
            )
        })
        .when(!live.log.is_empty(), |col| {
            col.child(
                v_flex()
                    .rounded_md()
                    .border_1()
                    .border_color(palette.border)
                    .bg(palette.surface)
                    .px_2p5()
                    .py_2()
                    .child(
                        div()
                            .id("live-run-log-toggle")
                            .cursor_pointer()
                            .text_xs()
                            .font_semibold()
                            .text_color(palette.text_muted)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.blocked_state.live_run_log_expanded =
                                    !this.blocked_state.live_run_log_expanded;
                                cx.notify();
                            }))
                            .child(format!(
                                "{} stderr / 로그",
                                if log_expanded { "▾" } else { "▸" }
                            )),
                    )
                    .when(log_expanded, |box_col| {
                        box_col.child(
                            div()
                                .id("live-run-log-scroll")
                                .mt_1p5()
                                .max_h(gpui_kit::px(160.0))
                                .overflow_y_scrollbar()
                                .text_xs()
                                .text_color(palette.text_muted)
                                .child(live.log.clone()),
                        )
                    }),
            )
        })
        .into_any_element()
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

#[allow(clippy::too_many_arguments)]
pub fn render_blocked_view(
    shell: &DesktopShell,
    profile: Option<&ServerProfile>,
    scoped_project: Option<&Project>,
    reply_input: &Entity<TextareaState>,
    steer_input: &Entity<TextareaState>,
    switch_note_input: &Entity<TextareaState>,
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
            let is_paused = is_run_paused(&t.stage, latest_run_for_ticket(Some(dashboard), &t.gid));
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
                            ))
                            .when(is_paused, |row| {
                                row.child(pill_badge(
                                    "일시정지됨",
                                    PillTone::Warning,
                                    &palette,
                                    None,
                                ))
                            }),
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

    // Right pane: ticket history timeline + reply / intervention / drop
    let right_pane = render_history_pane(
        shell,
        dashboard,
        scoped_project,
        state,
        &tickets,
        reply_input,
        steer_input,
        switch_note_input,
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
    steer_input: &Entity<TextareaState>,
    switch_note_input: &Entity<TextareaState>,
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
            steer_input,
            switch_note_input,
            palette,
            cx,
        );
    };

    let (stage_label, stage_tone) = stage_meta(&history.ticket.stage);
    let latest_run = latest_run_for_ticket(Some(dashboard), &history.ticket.gid);
    let is_paused = is_run_paused(&history.ticket.stage, latest_run);
    let is_busy = state.is_busy();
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
                        )))
                        .when(is_paused, |row| {
                            row.child(div().flex_shrink_0().child(pill_badge(
                                "일시정지됨",
                                PillTone::Warning,
                                palette,
                                None,
                            )))
                        }),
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
                                    .disabled(is_busy)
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
                                    .disabled(is_busy)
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

    let is_active_stage = ACTIVE_RUN_STAGES.contains(&history.ticket.stage.as_str());
    let stall_banner = latest_run
        .and_then(|r| r.stall.as_ref())
        .map(|s| render_stall_banner(s, palette));
    let live_run_panel = state.live_run.as_ref().map(|live| {
        render_live_run_panel(
            live,
            state.live_run_tools_expanded,
            state.live_run_log_expanded,
            palette,
            cx,
        )
    });

    if let Some(banner) = stall_banner {
        timeline_col = timeline_col.child(banner);
    }
    if let Some(panel) = live_run_panel {
        timeline_col = timeline_col.child(panel);
    }

    if history.current_block.is_none() && !is_active_stage && state.live_run.is_none() {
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

    // Inline reply footer + intervention bar
    let cancel_record = pending_reply_record_id(history);
    let reply_record = history
        .current_block
        .as_ref()
        .filter(|b| b.can_reply && !b.reply_pending)
        .and_then(|b| b.record_id.clone());
    let action_record = cancel_record.clone().or(reply_record);
    let intervention_caps = compute_ticket_intervention_capabilities(
        &history.ticket.stage,
        latest_run,
        cancel_record.is_some(),
        action_record.is_some(),
    );

    let feedback_banner = render_action_feedback_banners(state, palette, cx);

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
                            .disabled(is_busy)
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
                                    .disabled(is_busy)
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
                                            this.blocked_state.action_notice = None;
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

    let intervention_bar = intervention_caps.can_intervene.then(|| {
        render_intervention_bar(
            shell,
            state,
            &history.ticket.gid,
            intervention_caps,
            steer_input,
            switch_note_input,
            palette,
            cx,
        )
    });

    v_flex()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .h_full()
        .overflow_hidden()
        .child(detail_header)
        .child(timeline_col)
        .when_some(feedback_banner, |col, b| col.child(b))
        .when_some(reply_footer, |col, f| col.child(f))
        .when_some(intervention_bar, |col, bar| col.child(bar))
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
fn render_action_feedback_banners(
    state: &BlockedViewState,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> Option<AnyElement> {
    if state.action_error.is_none() && state.action_notice.is_none() {
        return None;
    }
    let mut box_col = v_flex()
        .w_full()
        .flex_shrink_0()
        .border_t_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .px_5()
        .py_2()
        .gap_1p5();
    if let Some(err) = state.action_error.clone() {
        box_col = box_col.child(
            h_flex()
                .w_full()
                .justify_between()
                .items_center()
                .gap_2()
                .rounded_md()
                .border_1()
                .border_color(palette.danger.s200)
                .bg(palette.danger.s50)
                .px_3()
                .py_1p5()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_xs()
                        .text_color(palette.danger.s800)
                        .child(err),
                )
                .child(
                    Button::new("blocked-error-dismiss")
                        .ghost()
                        .small()
                        .label("닫기")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.blocked_state.action_error = None;
                            cx.notify();
                        })),
                ),
        );
    }
    if let Some(notice) = state.action_notice.clone() {
        box_col = box_col.child(
            h_flex()
                .w_full()
                .justify_between()
                .items_center()
                .gap_2()
                .rounded_md()
                .border_1()
                .border_color(palette.success.s200)
                .bg(palette.success.s50)
                .px_3()
                .py_1p5()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_xs()
                        .text_color(palette.success.s800)
                        .child(notice),
                )
                .child(
                    Button::new("blocked-notice-dismiss")
                        .ghost()
                        .small()
                        .label("닫기")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.blocked_state.action_notice = None;
                            cx.notify();
                        })),
                ),
        );
    }
    Some(box_col.into_any_element())
}

#[allow(clippy::too_many_arguments)]
fn render_intervention_bar(
    shell: &DesktopShell,
    state: &BlockedViewState,
    gid: &str,
    caps: TicketInterventionCapabilities,
    steer_input: &Entity<TextareaState>,
    switch_note_input: &Entity<TextareaState>,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let is_busy = state.is_busy();
    let busy_kind = state.intervention_busy;
    let gid_pause = gid.to_string();
    let gid_resume = gid.to_string();
    let gid_steer = gid.to_string();
    let gid_switch = gid.to_string();

    let mut action_row = h_flex().w_full().flex_wrap().items_center().gap_2();
    if caps.can_pause {
        action_row = action_row.child(
            Button::new("blocked-intervention-pause")
                .secondary()
                .small()
                .loading(busy_kind == Some(BlockedInterventionKind::Pause))
                .disabled(is_busy)
                .label("일시정지")
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.submit_blocked_pause(gid_pause.clone(), cx);
                })),
        );
    }
    if caps.can_resume {
        let read_steer_text = caps.can_steer;
        action_row = action_row.child(
            Button::new("blocked-intervention-resume")
                .primary()
                .small()
                .loading(busy_kind == Some(BlockedInterventionKind::Resume))
                .disabled(is_busy)
                .label("이어서 실행")
                .on_click(cx.listener(move |this, _, window, cx| {
                    let text = if read_steer_text {
                        let v = this.blocked_steer_input.read(cx).value().trim().to_string();
                        (!v.is_empty()).then_some(v)
                    } else {
                        None
                    };
                    this.submit_blocked_resume(gid_resume.clone(), text, window, cx);
                })),
        );
    }
    if caps.can_switch_agent {
        let btn = Button::new("blocked-intervention-switch-toggle")
            .small()
            .icon(IconName::RefreshCw)
            .disabled(is_busy)
            .label("에이전트 교체");
        let btn = if state.switch_agent_open {
            btn.primary()
        } else {
            btn.secondary()
        };
        action_row = action_row.child(btn.on_click(cx.listener(|this, _, _, cx| {
            this.toggle_blocked_switch_agent(cx);
        })));
    }

    let steer_form = caps.can_steer.then(|| {
        v_flex()
            .w_full()
            .gap_2()
            .child(with_text_input_context_menu(
                TextInputTarget::BlockedSteer,
                Textarea::new(steer_input).h(rems(4.0)),
                cx,
            ))
            .child(
                h_flex().w_full().justify_end().child(
                    Button::new("blocked-intervention-steer-send")
                        .primary()
                        .small()
                        .loading(busy_kind == Some(BlockedInterventionKind::Steer))
                        .disabled(is_busy)
                        .label("추가 지시 보내기")
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let text = this.blocked_steer_input.read(cx).value().to_string();
                            this.submit_blocked_steer(gid_steer.clone(), text, window, cx);
                        })),
                ),
            )
    });

    let switch_panel = state.switch_agent_open.then(|| {
        let config = shell.global_settings_state.config.as_ref();
        let agent_models = shell.global_settings_state.agent_models.as_ref();
        let available_tools: Vec<String> = config
            .map(|c| c.agents.clone())
            .filter(|list| !list.is_empty())
            .unwrap_or_else(|| {
                vec![
                    "claude".to_string(),
                    "codex".to_string(),
                    "agy".to_string(),
                ]
            });
        let selected_tool = state.switch_agent_tool.clone();
        let models_for_tool = agent_models
            .and_then(|m| m.agent_models.get(&selected_tool))
            .cloned()
            .unwrap_or_default();
        let fallback_efforts = config
            .map(|c| c.agent_efforts.clone())
            .unwrap_or_default();
        let efforts_for_tool = agent_models
            .map(|m| {
                m.efforts_for(
                    &selected_tool,
                    state.switch_agent_model.as_deref(),
                    &fallback_efforts,
                )
            })
            .unwrap_or_else(|| {
                fallback_efforts
                    .get(&selected_tool)
                    .cloned()
                    .unwrap_or_default()
            });
        let default_efforts_for_tool = fallback_efforts
            .get(&selected_tool)
            .cloned()
            .unwrap_or_default();

        let tool_row = h_flex()
            .w_full()
            .flex_wrap()
            .items_center()
            .gap_1p5()
            .child(
                div()
                    .w(rems(4.5))
                    .text_xs()
                    .font_medium()
                    .text_color(palette.text_muted)
                    .child("도구"),
            )
            .children(available_tools.iter().map(|tool| {
                let selected = selected_tool == *tool;
                let tool_val = tool.clone();
                let btn = Button::new(format!("blocked-switch-tool-{tool}"))
                    .small()
                    .disabled(is_busy)
                    .label(tool.clone());
                let btn = if selected {
                    btn.primary()
                } else {
                    btn.secondary()
                };
                btn.on_click(cx.listener(move |this, _, _, cx| {
                    this.select_blocked_switch_tool(tool_val.clone(), cx);
                }))
            }));

        let cur_model = state.switch_agent_model.clone().unwrap_or_default();
        let default_efforts_for_none = default_efforts_for_tool.clone();
        let model_row = h_flex()
            .w_full()
            .flex_wrap()
            .items_center()
            .gap_1p5()
            .child(
                div()
                    .w(rems(4.5))
                    .text_xs()
                    .font_medium()
                    .text_color(palette.text_muted)
                    .child("모델 (선택)"),
            )
            .child({
                let btn = Button::new("blocked-switch-model-default")
                    .small()
                    .disabled(is_busy)
                    .label("기본값");
                let btn = if cur_model.is_empty() {
                    btn.primary()
                } else {
                    btn.secondary()
                };
                btn.on_click(cx.listener(move |this, _, _, cx| {
                    this.select_blocked_switch_model(None, &default_efforts_for_none, cx);
                }))
            })
            .children(models_for_tool.iter().enumerate().map(|(idx, m)| {
                let selected = cur_model == m.id;
                let mid = m.id.clone();
                let valid_efforts = if m.efforts.is_empty() {
                    default_efforts_for_tool.clone()
                } else {
                    m.efforts.clone()
                };
                let btn = Button::new(("blocked-switch-model-opt", idx))
                    .small()
                    .disabled(is_busy)
                    .label(m.name.clone());
                let btn = if selected {
                    btn.primary()
                } else {
                    btn.secondary()
                };
                btn.on_click(cx.listener(move |this, _, _, cx| {
                    this.select_blocked_switch_model(Some(mid.clone()), &valid_efforts, cx);
                }))
            }))
            .when(
                models_for_tool.is_empty() && shell.global_settings_state.agent_models_loading,
                |row| {
                    row.child(
                        div()
                            .text_xs()
                            .text_color(palette.text_muted)
                            .child("모델 목록 불러오는 중…"),
                    )
                },
            );

        let effort_row = (!efforts_for_tool.is_empty()).then(|| {
            let cur_effort = state.switch_agent_effort.clone().unwrap_or_default();
            h_flex()
                .w_full()
                .flex_wrap()
                .items_center()
                .gap_1p5()
                .child(
                    div()
                        .w(rems(4.5))
                        .text_xs()
                        .font_medium()
                        .text_color(palette.text_muted)
                        .child("effort (선택)"),
                )
                .child({
                    let btn = Button::new("blocked-switch-effort-default")
                        .small()
                        .disabled(is_busy)
                        .label("기본값");
                    let btn = if cur_effort.is_empty() {
                        btn.primary()
                    } else {
                        btn.secondary()
                    };
                    btn.on_click(cx.listener(|this, _, _, cx| {
                        this.select_blocked_switch_effort(None, cx);
                    }))
                })
                .children(efforts_for_tool.iter().enumerate().map(|(idx, ef)| {
                    let selected = cur_effort == *ef;
                    let ef_val = ef.clone();
                    let btn = Button::new(("blocked-switch-effort-opt", idx))
                        .small()
                        .disabled(is_busy)
                        .label(ef.clone());
                    let btn = if selected {
                        btn.primary()
                    } else {
                        btn.secondary()
                    };
                    btn.on_click(cx.listener(move |this, _, _, cx| {
                        this.select_blocked_switch_effort(Some(ef_val.clone()), cx);
                    }))
                }))
        });

        v_flex()
            .w_full()
            .gap_2()
            .rounded_lg()
            .border_1()
            .border_color(palette.border)
            .bg(palette.grey.s50)
            .p_3()
            .child(tool_row)
            .child(model_row)
            .when_some(effort_row, |col, row| col.child(row))
            .child(with_text_input_context_menu(
                TextInputTarget::BlockedSwitchNote,
                Textarea::new(switch_note_input).h(rems(3.5)),
                cx,
            ))
            .child(
                h_flex()
                    .w_full()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("blocked-switch-cancel")
                            .secondary()
                            .small()
                            .disabled(is_busy)
                            .label("취소")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.blocked_state.switch_agent_open = false;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("blocked-switch-submit")
                            .primary()
                            .small()
                            .loading(busy_kind == Some(BlockedInterventionKind::SwitchAgent))
                            .disabled(is_busy)
                            .label("에이전트 교체 실행")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.submit_blocked_switch_agent(gid_switch.clone(), window, cx);
                            })),
                    ),
            )
    });

    v_flex()
        .w_full()
        .flex_shrink_0()
        .border_t_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .px_5()
        .py_3()
        .gap_2()
        .child(action_row)
        .when_some(steer_form, |col, f| col.child(f))
        .when_some(switch_panel, |col, p| col.child(p))
        .into_any_element()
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
    steer_input: &Entity<TextareaState>,
    switch_note_input: &Entity<TextareaState>,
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
    let latest_run = latest_run_for_ticket(Some(dashboard), &ticket.gid);
    let is_paused = is_run_paused(&ticket.stage, latest_run);
    let is_busy = state.is_busy();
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
                        )))
                        .when(is_paused, |row| {
                            row.child(div().flex_shrink_0().child(pill_badge(
                                "일시정지됨",
                                PillTone::Warning,
                                palette,
                                None,
                            )))
                        }),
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
                                    .disabled(is_busy)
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
                                    .disabled(is_busy)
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

    let block_reason = tp_core::BLOCKED_STAGES
        .contains(&ticket.stage.as_str())
        .then(|| {
            ticket
                .staging_config_error
                .as_deref()
                .or(ticket.milestone_error.as_deref())
                .or(ticket.approve_error.as_deref())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .or_else(|| {
                    latest_run
                        .and_then(|r| r.ws_comment.as_deref())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                })
        })
        .flatten();

    let mut body = v_flex()
        .id("blocked-fallback-scroll")
        .flex_1()
        .min_h_0()
        .w_full()
        .overflow_y_scrollbar()
        .p_5()
        .gap_3();

    if let Some(stall) = latest_run.and_then(|r| r.stall.as_ref()) {
        body = body.child(render_stall_banner(stall, palette));
    }
    if let Some(live) = state.live_run.as_ref() {
        body = body.child(render_live_run_panel(
            live,
            state.live_run_tools_expanded,
            state.live_run_log_expanded,
            palette,
            cx,
        ));
    }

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
        let (border_c, bg_c, title_c, heading) = if is_paused {
            (
                palette.warning.s300,
                palette.warning.s50,
                palette.warning.s800,
                "일시정지 상태",
            )
        } else {
            (
                palette.danger.s300,
                palette.danger.s50,
                palette.danger.s700,
                "막힘 사유",
            )
        };
        body = body.child(
            v_flex()
                .rounded_lg()
                .border_1()
                .border_color(border_c)
                .bg(bg_c)
                .px_3p5()
                .py_2p5()
                .gap_1()
                .child(
                    div()
                        .text_xs()
                        .font_semibold()
                        .text_color(title_c)
                        .child(heading),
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
    let is_pending_fallback = ticket.reply.as_deref().is_some_and(|r| !r.trim().is_empty());
    let intervention_caps = compute_ticket_intervention_capabilities(
        &ticket.stage,
        latest_run,
        is_pending_fallback,
        can_reply_fallback,
    );
    let feedback_banner = render_action_feedback_banners(state, palette, cx);
    let reply_footer = can_reply_fallback.then(|| {
        let is_pending = is_pending_fallback;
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
                            .disabled(is_busy)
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
                                    .disabled(is_busy)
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
                                            this.blocked_state.action_notice = None;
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

    let intervention_bar = intervention_caps.can_intervene.then(|| {
        render_intervention_bar(
            shell,
            state,
            &ticket.gid,
            intervention_caps,
            steer_input,
            switch_note_input,
            palette,
            cx,
        )
    });

    v_flex()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .h_full()
        .overflow_hidden()
        .child(detail_header)
        .child(body)
        .when_some(feedback_banner, |col, b| col.child(b))
        .when_some(reply_footer, |col, f| col.child(f))
        .when_some(intervention_bar, |col, bar| col.child(bar))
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
        let action_token = state.action_req.begin();
        state.expanded_review_entries.insert("e1".to_string());
        state.clear_selection();

        assert!(state.selected_gid.is_none());
        assert!(state.selected_project_id.is_none());
        assert!(!state.history_req.is_current(token));
        assert!(!state.action_req.is_current(action_token));
        assert!(!state.loading);
        assert!(state.error.is_none());
        assert!(state.confirm_drop_gid.is_none());
        assert!(state.expanded_review_entries.is_empty());
        assert!(state.intervention_busy.is_none());
        assert!(state.action_notice.is_none());
        assert!(!state.switch_agent_open);
        assert_eq!(state.switch_agent_tool, "claude");
        assert!(state.switch_agent_model.is_none());
        assert!(state.switch_agent_effort.is_none());
        assert!(state.intervention_inputs_sync.is_pending());
    }

    #[test]
    fn switch_agent_selection_and_busy_helpers_behave_consistently() {
        let mut state = BlockedViewState::default();
        assert!(!state.is_busy());

        state.intervention_busy = Some(BlockedInterventionKind::Steer);
        assert!(state.is_busy());
        state.intervention_busy = None;
        state.action_busy = true;
        assert!(state.is_busy());
        state.action_busy = false;
        assert!(!state.is_busy());

        state.switch_agent_model = Some("opus".to_string());
        state.switch_agent_effort = Some("high".to_string());
        state.apply_switch_agent_tool_change("codex".to_string());
        assert_eq!(state.switch_agent_tool, "codex");
        assert!(state.switch_agent_model.is_none());
        assert!(state.switch_agent_effort.is_none());

        state.switch_agent_effort = Some("high".to_string());
        state.apply_switch_agent_model_change(
            Some("gpt-5.4".to_string()),
            &["low".to_string(), "high".to_string()],
        );
        assert_eq!(state.switch_agent_model.as_deref(), Some("gpt-5.4"));
        assert_eq!(state.switch_agent_effort.as_deref(), Some("high"));

        state.apply_switch_agent_model_change(
            Some("gpt-5.4-mini".to_string()),
            &["low".to_string(), "medium".to_string()],
        );
        assert_eq!(state.switch_agent_model.as_deref(), Some("gpt-5.4-mini"));
        assert!(state.switch_agent_effort.is_none());
    }
}
